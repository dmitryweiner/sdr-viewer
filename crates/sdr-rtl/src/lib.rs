//! The RTL-SDR as a [`Source`].
//!
//! The driver (`rtl-sdr-rs` on `nusb`) talks to the device through the
//! system's own USB interface. On a Mac nothing else wants the receiver;
//! on Linux the kernel's DVB driver takes it as a TV tuner, and the app
//! detaches that driver first (`kernel`); on Windows the user gives it the
//! WinUSB driver once, with Zadig.

#[cfg(any(target_os = "linux", all(test, unix)))]
mod kernel;

use std::fmt;
use std::ops::RangeInclusive;

use nusb::{DeviceInfo, MaybeFuture, Speed};
use rtl_sdr_rs::error::{RtlsdrError, UsbErrorKind};
use rtl_sdr_rs::{AsyncReadEvent, AsyncReadHandle, DeviceId, RtlSdr, TunerGain};
use sdr_core::file::SampleFormat;
use sdr_core::{GainChange, Iq, Source, SourceError, SourceInfo};

/// The tuner's range; outside it the PLL does not lock.
pub const MIN_HZ: f64 = 24e6;
pub const MAX_HZ: f64 = 1766e6;

/// Bytes per USB transfer, a multiple of the 512-byte packet: 14 ms at
/// 2.4 MS/s. Several transfers stay queued in the driver's worker thread;
/// reading them one at a time instead lost about 10% of the samples at
/// 2.4 MS/s on the CM4 (`docs/hardware.md`).
const TRANSFER_BYTES: usize = 64 * 1024;

/// Transfers kept queued; 0 lets the driver choose (15).
const TRANSFERS: usize = 0;

#[derive(Debug, Clone, PartialEq)]
pub struct RtlConfig {
    pub sample_rate: u32,
    pub center_hz: f64,
    /// Tuner gain in dB, set to the nearest step the tuner has; `None`
    /// leaves it to the tuner's automatic gain.
    pub gain_db: Option<f32>,
    /// By how many millionths the receiver's crystal is fast (below 0:
    /// slow): everything it is asked for comes out so much higher.
    pub ppm: f64,
}

/// Why the receiver did not open.
#[derive(Debug)]
pub enum OpenError {
    /// No RTL-SDR is on the bus.
    Absent,
    /// Another program has it.
    Busy,
    /// The user may not open it.
    Denied,
    /// It has not the driver through which a program opens it: Windows'
    /// WinUSB.
    Driver,
    /// It is on a port of 12 Mbit/s or less.
    Slow,
    Other(SourceError),
}

impl fmt::Display for OpenError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            OpenError::Absent => f.write_str("none is connected"),
            OpenError::Busy => f.write_str("it is in use"),
            OpenError::Denied => f.write_str("permission denied"),
            OpenError::Driver => f.write_str("it has not the WinUSB driver"),
            OpenError::Slow => {
                f.write_str("it is on a port of 12 Mbit/s or less, too slow for its samples")
            }
            OpenError::Other(err) => err.fmt(f),
        }
    }
}

impl std::error::Error for OpenError {}

impl From<SourceError> for OpenError {
    fn from(err: SourceError) -> Self {
        OpenError::Other(err)
    }
}

impl From<RtlsdrError> for OpenError {
    fn from(err: RtlsdrError) -> Self {
        let kind = match &err {
            RtlsdrError::Usb(usb) => Some(usb.kind()),
            _ => None,
        };
        named(kind).unwrap_or_else(|| OpenError::Other(device_error(err)))
    }
}

/// Whether a port cannot carry the receiver's samples: at 2.4 MS/s they
/// are 38 Mbit/s. One whose speed the system does not tell is tried.
fn too_slow(speed: Option<Speed>) -> bool {
    matches!(speed, Some(Speed::Low | Speed::Full))
}

/// The first receiver as the USB library tells it: the port's speed and
/// who holds it are not the driver's to tell.
fn on_the_bus(vendor: u16, product: u16) -> Option<DeviceInfo> {
    let mut devices = nusb::list_devices().wait().ok()?;
    devices.find(|device| device.vendor_id() == vendor && device.product_id() == product)
}

/// Takes the receiver from the kernel's DVB driver, if that has it.
#[cfg(target_os = "linux")]
fn make_ready(device: &DeviceInfo) -> Result<(), OpenError> {
    if !kernel::is_tv_tuner(device.sysfs_path()) {
        return Ok(());
    }
    let freed = device
        .open()
        .wait()
        .and_then(|open| open.detach_kernel_driver(0));
    freed.map_err(|err| match err.kind() {
        nusb::ErrorKind::PermissionDenied => OpenError::Denied,
        _ => OpenError::Other(SourceError::Device(format!(
            "the kernel's DVB driver holds it and does not let go: {err}"
        ))),
    })
}

/// Tries whether the receiver can be had, for the driver does not tell why
/// not in a way to be told apart; it is let go again at once.
#[cfg(windows)]
fn make_ready(device: &DeviceInfo) -> Result<(), OpenError> {
    let claimed = device
        .open()
        .wait()
        .and_then(|open| open.claim_interface(0).wait());
    claimed.map(drop).map_err(|err| {
        why_not_on_windows(err.kind(), err.os_error())
            .unwrap_or_else(|| OpenError::Other(SourceError::Device(err.to_string())))
    })
}

/// A failure to claim the receiver on Windows that has a name here: the
/// USB library knows no driver but WinUSB, and a receiver another program
/// holds is an access denied (5) or a sharing violation (32).
#[cfg(any(windows, test))]
fn why_not_on_windows(kind: nusb::ErrorKind, os_error: Option<u32>) -> Option<OpenError> {
    match (kind, os_error) {
        (nusb::ErrorKind::Unsupported, _) => Some(OpenError::Driver),
        (nusb::ErrorKind::Busy, _) | (_, Some(5 | 32)) => Some(OpenError::Busy),
        (nusb::ErrorKind::Disconnected, _) => Some(OpenError::Absent),
        _ => None,
    }
}

/// On a Mac no driver of the system's wants it.
#[cfg(not(any(target_os = "linux", windows)))]
fn make_ready(_: &DeviceInfo) -> Result<(), OpenError> {
    Ok(())
}

/// The USB failures that have a name of their own here.
fn named(kind: Option<UsbErrorKind>) -> Option<OpenError> {
    match kind? {
        UsbErrorKind::Busy => Some(OpenError::Busy),
        UsbErrorKind::PermissionDenied => Some(OpenError::Denied),
        // Pulled out between being listed and being opened.
        UsbErrorKind::Disconnected => Some(OpenError::Absent),
        _ => None,
    }
}

pub struct RtlSource {
    stream: AsyncReadHandle,
    info: SourceInfo,
    tuner: String,
    /// The tuner's gain steps in tenths of a dB, ascending.
    steps: Vec<i32>,
    /// The step in force; `None` is the tuner's automatic gain.
    gain: Option<i32>,
    /// The transfer being handed out and how much of it is already gone.
    bytes: Vec<u8>,
    taken: usize,
    /// The driver's count of changes made: samples of an earlier one,
    /// received before the latest retune or gain took effect, are let go.
    generation: u64,
    /// The crystal's error, as configured.
    ppm: f64,
}

impl RtlSource {
    /// Opens the first RTL-SDR and sets it up.
    pub fn open(config: &RtlConfig) -> Result<Self, OpenError> {
        let center = asked_center(config.center_hz, config.ppm)?;
        let first = RtlSdr::list_devices()?.into_iter().next();
        let first = first.ok_or(OpenError::Absent)?;
        // Opened there it gives nothing, and on the uConsole it resets the
        // hub the keyboard is on.
        if let Some(device) = on_the_bus(first.vendor_id, first.product_id) {
            if too_slow(device.speed()) {
                return Err(OpenError::Slow);
            }
            make_ready(&device)?;
        }
        let mut sdr = RtlSdr::open(DeviceId::Index(0))?;
        sdr.set_sample_rate(asked_rate(config.sample_rate, config.ppm))?;
        sdr.set_center_freq(center)?;
        let mut steps = sdr.get_tuner_gains()?;
        steps.sort_unstable();
        let gain = match config.gain_db {
            None => None,
            Some(wanted) => Some(
                nearest_gain(&steps, wanted)
                    .ok_or_else(|| SourceError::Device("the tuner reports no gain steps".into()))?,
            ),
        };
        sdr.set_tuner_gain(tuner_gain(gain))?;
        sdr.reset_buffer()?;
        let tuner = sdr.get_tuner_id()?.to_string();
        let info = SourceInfo {
            sample_rate: config.sample_rate,
            center_hz: config.center_hz,
            description: describe(&tuner, gain),
        };
        let stream = sdr.into_async_reader(TRANSFERS, TRANSFER_BYTES)?;
        Ok(RtlSource {
            stream,
            info,
            tuner,
            steps,
            gain,
            bytes: Vec::new(),
            taken: 0,
            generation: 0,
            ppm: config.ppm,
        })
    }
}

fn tuner_gain(tenths: Option<i32>) -> TunerGain {
    tenths.map_or(TunerGain::Auto, TunerGain::Manual)
}

fn describe(tuner: &str, gain: Option<i32>) -> String {
    match gain {
        None => format!("rtl-sdr {tuner}, auto gain"),
        Some(tenths) => format!("rtl-sdr {tuner}, {:.1} dB", f64::from(tenths) / 10.0),
    }
}

impl Source for RtlSource {
    fn info(&self) -> SourceInfo {
        self.info.clone()
    }

    fn read(&mut self, buf: &mut [Iq]) -> Result<usize, SourceError> {
        // Transfers are whole packets, so even; a stray byte would otherwise
        // read as the end of the stream.
        while self.bytes.len() - self.taken < 2 {
            match self.stream.recv() {
                Some(Ok(AsyncReadEvent::Samples { generation, data }))
                    if generation >= self.generation =>
                {
                    self.bytes = data;
                    self.taken = 0;
                }
                // Received before the change: a sweep must not take
                // another band's samples for its piece's.
                Some(Ok(AsyncReadEvent::Samples { .. })) => {}
                // A retune took effect; the samples after it follow.
                Some(Ok(_)) => {}
                Some(Err(err)) => return Err(device_error(err)),
                None => return Ok(0),
            }
        }
        let samples = buf.len().min((self.bytes.len() - self.taken) / 2);
        let bytes = &self.bytes[self.taken..self.taken + samples * 2];
        SampleFormat::Cu8.decode(bytes, &mut buf[..samples]);
        self.taken += samples * 2;
        Ok(samples)
    }

    fn tune(&mut self, center_hz: f64) -> Result<(), SourceError> {
        let center = asked_center(center_hz, self.ppm)?;
        self.generation = self
            .stream
            .control_handle()
            .set_center_freq(center)
            .map_err(device_error)?;
        self.drop_held();
        self.info.center_hz = center_hz;
        Ok(())
    }

    fn set_gain(&mut self, change: GainChange) -> Result<(), SourceError> {
        let gain = match change {
            GainChange::Auto => None,
            GainChange::Step(by) => stepped_gain(&self.steps, self.gain, by),
        };
        self.generation = self
            .stream
            .control_handle()
            .set_tuner_gain(tuner_gain(gain))
            .map_err(device_error)?;
        self.drop_held();
        self.gain = gain;
        self.info.description = describe(&self.tuner, gain);
        Ok(())
    }

    fn lost_samples(&self) -> u64 {
        // The driver's worker drops a whole transfer when its queue to
        // us is full.
        self.stream.dropped_chunks() * (TRANSFER_BYTES / 2) as u64
    }
}

impl RtlSource {
    /// Lets go of what is left of a transfer received before a change.
    fn drop_held(&mut self) {
        self.bytes.clear();
        self.taken = 0;
    }
}

fn device_error(err: RtlsdrError) -> SourceError {
    SourceError::Device(err.to_string())
}

/// What to ask of a crystal `ppm` fast to get `wanted`. The driver has a
/// correction of its own, in whole ppm, up to 127 of them, and without the
/// tuner's intermediate frequency: hundreds of hertz off. This is exact.
fn asked(wanted: f64, ppm: f64) -> f64 {
    wanted / (1.0 + ppm / 1e6)
}

/// The rates the receiver's resampler has.
const RATES: [RangeInclusive<u32>; 2] = [225_001..=300_000, 900_001..=3_200_000];

/// The rate to ask for, so that the samples come at `rate`; at the edge of
/// what the resampler has, that edge.
fn asked_rate(rate: u32, ppm: f64) -> u32 {
    let asked = asked(f64::from(rate), ppm).round() as u32;
    let range = RATES.iter().find(|range| range.contains(&rate));
    range.map_or(asked, |range| asked.clamp(*range.start(), *range.end()))
}

/// The frequency to ask for, to receive around `center_hz`.
fn asked_center(center_hz: f64, ppm: f64) -> Result<u32, SourceError> {
    if (MIN_HZ..=MAX_HZ).contains(&center_hz) {
        Ok(asked(center_hz, ppm).round() as u32)
    } else {
        Err(SourceError::Unsupported(
            "a frequency outside the tuner's 24–1766 MHz",
        ))
    }
}

/// The gain `by` steps away from `current`, stopping at the ends. From
/// automatic gain the walk starts in the middle of the tuner's range.
fn stepped_gain(steps: &[i32], current: Option<i32>, by: i32) -> Option<i32> {
    let last = steps.len().checked_sub(1)?;
    let index = match current {
        None => return Some(steps[last / 2]),
        Some(tenths) => steps
            .iter()
            .position(|&step| step >= tenths)
            .unwrap_or(last),
    };
    let moved = (index as i64 + i64::from(by)).clamp(0, last as i64);
    Some(steps[moved as usize])
}

/// The tuner's step (in tenths of a dB, as the driver counts) nearest to
/// `wanted_db`.
fn nearest_gain(steps: &[i32], wanted_db: f32) -> Option<i32> {
    let wanted = (wanted_db * 10.0).round() as i32;
    steps
        .iter()
        .copied()
        .min_by_key(|step| (step - wanted).abs())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The R820T's steps, as `rtl_test` listed them on the device.
    const R820T: [i32; 29] = [
        0, 9, 14, 27, 37, 77, 87, 125, 144, 157, 166, 197, 207, 229, 254, 280, 297, 328, 338, 364,
        372, 386, 402, 421, 434, 439, 445, 480, 496,
    ];

    #[test]
    fn gain_goes_to_the_nearest_step_the_tuner_has() {
        assert_eq!(nearest_gain(&R820T, 30.0), Some(297));
        assert_eq!(nearest_gain(&R820T, 0.0), Some(0));
        assert_eq!(nearest_gain(&R820T, 100.0), Some(496));
        assert_eq!(nearest_gain(&R820T, -5.0), Some(0));
        assert_eq!(nearest_gain(&R820T, 20.2), Some(197));
        assert_eq!(nearest_gain(&[], 20.0), None);
    }

    #[test]
    fn gain_walks_the_tuners_steps_and_stops_at_the_ends() {
        assert_eq!(stepped_gain(&R820T, Some(297), 1), Some(328));
        assert_eq!(stepped_gain(&R820T, Some(297), -2), Some(254));
        assert_eq!(stepped_gain(&R820T, Some(496), 1), Some(496));
        assert_eq!(stepped_gain(&R820T, Some(0), -1), Some(0));
        // From automatic gain: the middle of the range, whichever way.
        assert_eq!(stepped_gain(&R820T, None, 1), Some(254));
        assert_eq!(stepped_gain(&R820T, None, -1), Some(254));
        assert_eq!(stepped_gain(&[], Some(100), 1), None);
    }

    #[test]
    fn a_receiver_in_use_forbidden_or_gone_is_told_apart() {
        let told = |kind| named(Some(kind)).map(|err| err.to_string());
        assert_eq!(told(UsbErrorKind::Busy).as_deref(), Some("it is in use"));
        assert_eq!(
            told(UsbErrorKind::PermissionDenied).as_deref(),
            Some("permission denied")
        );
        assert_eq!(
            told(UsbErrorKind::Disconnected).as_deref(),
            Some("none is connected")
        );
        // The rest in the driver's own words.
        assert!(named(Some(UsbErrorKind::Stall)).is_none());
        let other = OpenError::from(RtlsdrError::RtlsdrErr("no tuner".into()));
        assert_eq!(other.to_string(), "receiver: no tuner");
    }

    #[test]
    fn on_windows_another_driver_and_another_program_are_told_apart() {
        use nusb::ErrorKind;
        let told = |kind, os| why_not_on_windows(kind, os).map(|err| err.to_string());
        assert_eq!(
            told(ErrorKind::Unsupported, None).as_deref(),
            Some("it has not the WinUSB driver")
        );
        for denied in [5, 32] {
            assert_eq!(
                told(ErrorKind::Other, Some(denied)).as_deref(),
                Some("it is in use")
            );
        }
        assert_eq!(told(ErrorKind::Other, Some(31)), None);
        assert_eq!(
            told(ErrorKind::Disconnected, Some(1167)).as_deref(),
            Some("none is connected")
        );
    }

    #[test]
    fn a_port_of_12_mbit_is_too_slow_and_an_unknown_one_is_tried() {
        assert!(too_slow(Some(Speed::Full)) && too_slow(Some(Speed::Low)));
        assert!(!too_slow(Some(Speed::High)) && !too_slow(Some(Speed::Super)));
        assert!(!too_slow(None));
        assert!(OpenError::Slow.to_string().contains("12 Mbit/s"));
    }

    #[test]
    fn the_description_names_the_tuner_and_the_gain() {
        assert_eq!(describe("r820t", Some(297)), "rtl-sdr r820t, 29.7 dB");
        assert_eq!(describe("r820t", None), "rtl-sdr r820t, auto gain");
    }

    #[test]
    fn frequencies_outside_the_tuner_are_refused() {
        assert_eq!(asked_center(433.92e6, 0.0).unwrap(), 433_920_000);
        assert!(asked_center(10e6, 0.0).is_err());
        assert!(asked_center(2.4e9, 0.0).is_err());
    }

    #[test]
    fn a_fast_crystal_is_asked_for_less_so_that_it_is_where_it_should_be() {
        for (hz, ppm) in [(446.00625e6, 101.0), (1090e6, 137.5), (100e6, -30.0)] {
            let asked = asked_center(hz, ppm).unwrap();
            let received = f64::from(asked) * (1.0 + ppm / 1e6);
            assert!((received - hz).abs() < 1.0, "{hz} at {ppm}: {received}");
        }
        assert!(asked_center(446e6, 101.0).unwrap() < 446_000_000);
        // The tuner's range is that of the frequencies shown.
        assert!(asked_center(MIN_HZ, 100.0).is_ok());
        assert!(asked_center(MAX_HZ, -100.0).is_ok());
    }

    #[test]
    fn a_fast_crystals_samples_are_asked_for_more_slowly() {
        assert_eq!(asked_rate(2_400_000, 0.0), 2_400_000);
        assert_eq!(asked_rate(2_400_000, 100.0), 2_399_760);
        assert_eq!(asked_rate(2_400_000, -100.0), 2_400_240);
        // The resampler has no rate past these.
        assert_eq!(asked_rate(3_200_000, -100.0), 3_200_000);
        assert_eq!(asked_rate(300_000, -100.0), 300_000);
        assert_eq!(asked_rate(900_001, 100.0), 900_001);
        assert_eq!(asked_rate(225_001, 100.0), 225_001);
        // One it does not take is left for the driver to refuse.
        assert_eq!(asked_rate(500_000, 100.0), 499_950);
    }
}
