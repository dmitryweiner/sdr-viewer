//! The squelch of the sound listened to: open while the detector sees a
//! signal in the channel, so that the noise between transmissions is
//! silence.

use std::time::Duration;

use sdr_core::SpectrumFrame;

use crate::Detector;

/// How long the sound stays on after the channel's signal is gone: the
/// pauses between words are not cut.
pub const HANG: Duration = Duration::from_millis(250);

/// Whether a channel has a signal, as the detector sees it.
#[derive(Debug, Clone, PartialEq)]
pub struct Squelch {
    low_hz: f64,
    high_hz: f64,
    /// The latest frame with a signal in the channel.
    heard: Option<Duration>,
    /// The latest frame of all.
    latest: Option<Duration>,
}

impl Squelch {
    /// For the channel `low_hz..=high_hz`.
    pub fn new(low_hz: f64, high_hz: f64) -> Self {
        Squelch {
            low_hz,
            high_hz,
            heard: None,
            latest: None,
        }
    }

    /// The channel's edges.
    pub fn band(&self) -> (f64, f64) {
        (self.low_hz, self.high_hz)
    }

    /// Takes the detector's latest frame, `detector` as of it.
    pub fn push(&mut self, frame: &SpectrumFrame, detector: &Detector) {
        self.latest = Some(frame.time);
        if detector.hears(frame, self.low_hz, self.high_hz) {
            self.heard = Some(frame.time);
        }
    }

    /// Whether the sound is on: a signal in the channel in the latest
    /// frame, or no longer than [`HANG`] before it.
    pub fn is_open(&self) -> bool {
        match (self.heard, self.latest) {
            (Some(heard), Some(latest)) => latest.saturating_sub(heard) <= HANG,
            _ => false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::DetectorConfig;

    const CENTER: f64 = 100e6;
    const RATE: u32 = 2_048_000;
    const BINS: usize = 2048;
    const FLOOR: f32 = -100.0;

    /// A frame at `ms` of the floor alone but for `signals`, (bin, dBFS);
    /// a bin is 1 kHz.
    fn frame(ms: u64, signals: &[(usize, f32)]) -> SpectrumFrame {
        let mut power_db = vec![FLOOR; BINS];
        for &(bin, db) in signals {
            power_db[bin] = db;
        }
        SpectrumFrame {
            time: Duration::from_millis(ms),
            center_hz: CENTER,
            sample_rate: RATE,
            power_db,
        }
    }

    /// A squelch of 12.5 kHz around bin `bin`, and a detector whose floor
    /// is the quiet band's.
    fn around(bin: usize) -> (Squelch, Detector) {
        let hz = CENTER + (bin as f64 - BINS as f64 / 2.0) * 1000.0;
        let mut detector = Detector::new(DetectorConfig::default());
        detector.push(&frame(0, &[]), |_| {});
        (Squelch::new(hz - 6_250.0, hz + 6_250.0), detector)
    }

    fn push(squelch: &mut Squelch, detector: &mut Detector, ms: u64, signals: &[(usize, f32)]) {
        let frame = frame(ms, signals);
        detector.push(&frame, |_| {});
        squelch.push(&frame, detector);
    }

    #[test]
    fn a_signal_in_the_channel_opens_it_and_one_beside_does_not() {
        let (mut squelch, mut detector) = around(1500);
        assert!(!squelch.is_open());
        push(&mut squelch, &mut detector, 10, &[]);
        assert!(!squelch.is_open());
        // 6 kHz off its middle: in it.
        push(&mut squelch, &mut detector, 20, &[(1506, -91.0)]);
        assert!(squelch.is_open());
        // A signal 8 kHz off is the neighbour's; one at the threshold is
        // none (the detector's own rule).
        let (mut squelch, mut detector) = around(1500);
        push(
            &mut squelch,
            &mut detector,
            10,
            &[(1492, -80.0), (1508, -80.0)],
        );
        push(&mut squelch, &mut detector, 20, &[(1500, -92.0)]);
        assert!(!squelch.is_open());
        assert_eq!(squelch.band(), (100.476e6 - 6_250.0, 100.476e6 + 6_250.0));
    }

    #[test]
    fn it_stays_open_for_the_hang_after_the_signal() {
        let (mut squelch, mut detector) = around(1500);
        push(&mut squelch, &mut detector, 1000, &[(1500, -60.0)]);
        push(&mut squelch, &mut detector, 1250, &[]);
        assert!(squelch.is_open());
        push(&mut squelch, &mut detector, 1260, &[]);
        assert!(!squelch.is_open());
    }

    #[test]
    fn the_splash_of_a_strong_signal_beside_does_not_open_it() {
        // 50 kHz from a carrier keyed on 80 dB over the floor: what its
        // keying splashes there is not a signal of the channel, alone or
        // joined to the carrier by the splash between.
        let (mut squelch, mut detector) = around(1050);
        push(
            &mut squelch,
            &mut detector,
            10,
            &[(1000, -20.0), (1050, -80.0)],
        );
        assert!(!squelch.is_open());
        let splash: Vec<(usize, f32)> = (1001..1060).map(|bin| (bin, -80.0)).collect();
        push(
            &mut squelch,
            &mut detector,
            20,
            &[&[(1000, -20.0)], &splash[..]].concat(),
        );
        assert!(!squelch.is_open());
        // A signal of its own there, as strong as the splash's fall
        // allows, is heard.
        push(
            &mut squelch,
            &mut detector,
            30,
            &[(1000, -20.0), (1050, -60.0)],
        );
        assert!(squelch.is_open());
    }

    #[test]
    fn the_receivers_spike_does_not_open_it_but_a_signal_beside_it_does() {
        let middle = BINS / 2;
        let (mut squelch, mut detector) = around(middle);
        // The spike: 3 kHz wide on the centre.
        let spike = [(middle - 1, -80.0), (middle, -70.0), (middle + 1, -80.0)];
        push(&mut squelch, &mut detector, 10, &spike);
        assert!(!squelch.is_open());
        // A signal beside it joins it, wider than a spike can be.
        push(
            &mut squelch,
            &mut detector,
            20,
            &[spike[1], (middle + 6, -70.0)],
        );
        assert!(squelch.is_open());
    }

    #[test]
    fn before_the_first_frame_it_is_closed() {
        let detector = Detector::new(DetectorConfig::default());
        let mut squelch = Squelch::new(100e6, 100.0125e6);
        squelch.push(&frame(0, &[(1000, -60.0)]), &detector);
        assert!(!squelch.is_open());
    }
}
