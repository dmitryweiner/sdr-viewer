//! Listening: a channel of the band demodulated into sound for the
//! headphones or the speaker — AM, narrow FM, broadcast FM, a single
//! sideband or Morse.

use sdr_core::Iq;
use sdr_dsp::ddc::{self, Downconverter};
use sdr_dsp::modulation::Modulation;

use crate::fm::Fm;

/// The sound's rate, whatever the mode.
pub const SOUND_RATE: u32 = 48_000;

/// Of full scale, the sound of a full deviation, or of AM's full depth:
/// room above it for what goes further.
const GAIN: f32 = 0.7;

/// AM's and narrow FM's channel is narrowed to this rate at least: flat
/// to some ±10 kHz, so a channel a few kHz off the cursor is heard whole,
/// and the neighbours 25 kHz away are not.
const NARROW_RATE: f64 = 24_000.0;

/// Narrow FM's full deviation.
const NFM_DEVIATION_HZ: f32 = 5_000.0;

/// Voice's band: AM and narrow FM keep it, and less of the hiss above.
const VOICE_HZ: f64 = 3_000.0;

/// Broadcast FM's channel is narrowed to this rate at least: flat to
/// ±80 kHz, the neighbours 200 kHz away out.
const WFM_RATE: f64 = 200_000.0;

/// Broadcast FM's full deviation.
const WFM_DEVIATION_HZ: f32 = 75_000.0;

/// Broadcast FM's de-emphasis: 50 µs in most of the world (75 µs in the
/// Americas, where the treble is then a little bright).
const DEEMPHASIS_S: f64 = 50e-6;

/// The programme is narrowed to this rate at least before the sound's
/// rate: its stereo and its data, 23 kHz and up, are left out.
const PROGRAMME_RATE: f64 = 40_000.0;

/// How fast narrow FM's offset — a channel off the cursor — and AM's
/// carrier are followed.
const FOLLOW_S: f64 = 0.1;

/// A sideband's voice, from its carrier's place: the middle of 300 to
/// 2 800 Hz, and the half of it kept whole.
const SIDEBAND_MIDDLE_HZ: f64 = 1_550.0;
const SIDEBAND_HALF_HZ: f64 = 1_250.0;

/// A Morse signal's half: its keying, and a frequency not quite its own.
const CW_HALF_HZ: f64 = 200.0;

/// The tone a Morse signal is heard as when tuned to exactly.
const CW_TONE_HZ: f64 = 700.0;

/// How far beyond the half kept whole nothing is heard: the other
/// sideband begins 300 Hz below voice's.
const EDGE_HZ: f64 = 300.0;

/// A sideband has no carrier to level the sound by: its strength is
/// followed, up at once and down through the pauses of speech.
const RISE_S: f64 = 0.002;
const FALL_S: f64 = 0.5;

/// How a channel is demodulated.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    /// Narrow FM: radios, PMR, LPD, the amateurs' channels.
    Nfm,
    /// AM: the airband.
    Am,
    /// Broadcast FM.
    Wfm,
    /// The upper sideband: the amateurs above 10 MHz.
    Usb,
    /// The lower sideband.
    Lsb,
    /// Morse: a carrier keyed, heard as a tone.
    Cw,
}

impl Mode {
    /// The band's: broadcast FM in 87.5–108 MHz, AM in the airband
    /// (118–137 MHz), narrow FM elsewhere.
    pub fn of(hz: f64) -> Mode {
        if (87.5e6..108e6).contains(&hz) {
            Mode::Wfm
        } else if (118e6..137e6).contains(&hz) {
            Mode::Am
        } else {
            Mode::Nfm
        }
    }

    /// The one that makes a signal so modulated heard; none for data, a
    /// rattle in any, nor for a carrier, which may be a radio before its
    /// first word.
    pub fn for_modulation(modulation: Modulation) -> Option<Mode> {
        match modulation {
            Modulation::Am => Some(Mode::Am),
            Modulation::Fm => Some(Mode::Nfm),
            Modulation::Usb => Some(Mode::Usb),
            Modulation::Lsb => Some(Mode::Lsb),
            Modulation::Morse => Some(Mode::Cw),
            Modulation::Carrier | Modulation::Fsk | Modulation::Ook => None,
        }
    }

    /// NFM → AM → WFM → USB → LSB → CW → NFM.
    pub fn next(self) -> Mode {
        match self {
            Mode::Nfm => Mode::Am,
            Mode::Am => Mode::Wfm,
            Mode::Wfm => Mode::Usb,
            Mode::Usb => Mode::Lsb,
            Mode::Lsb => Mode::Cw,
            Mode::Cw => Mode::Nfm,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Mode::Nfm => "NFM",
            Mode::Am => "AM",
            Mode::Wfm => "WFM",
            Mode::Usb => "USB",
            Mode::Lsb => "LSB",
            Mode::Cw => "CW",
        }
    }

    /// The channel's width: what the squelch looks at, and the spectrum
    /// marks.
    pub fn width_hz(self) -> f64 {
        match self {
            Mode::Nfm => 12_500.0,
            Mode::Am => 10_000.0,
            Mode::Wfm => 200_000.0,
            Mode::Usb | Mode::Lsb => 3_000.0,
            Mode::Cw => 1_000.0,
        }
    }

    /// Where the channel's middle is from the frequency tuned to: a
    /// sideband is all on one side of it.
    fn middle_hz(self) -> f64 {
        match self {
            Mode::Usb => self.width_hz() / 2.0,
            Mode::Lsb => -self.width_hz() / 2.0,
            _ => 0.0,
        }
    }

    /// Whether a squelch holds the sound. Broadcast FM has none: a station
    /// is on all the time. Nor have a sideband and Morse: they are weak and
    /// full of pauses, and the squelch leaves out the receiver's spike on
    /// the band's centre, which is most of so narrow a channel there.
    pub fn squelched(self) -> bool {
        matches!(self, Mode::Nfm | Mode::Am)
    }

    /// Whether tens of hertz are heard: a sideband off its frequency is
    /// another voice.
    pub fn finely_tuned(self) -> bool {
        matches!(self, Mode::Usb | Mode::Lsb | Mode::Cw)
    }
}

/// What is listened to: a channel and its mode.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Listen {
    pub hz: f64,
    pub mode: Mode,
    /// The mode is to be chosen by what is heard; this one until it is.
    pub auto: bool,
}

impl Listen {
    /// The channel's edges, low and high.
    pub fn band(&self) -> (f64, f64) {
        let half = self.mode.width_hz() / 2.0;
        let middle = self.hz + self.mode.middle_hz();
        (middle - half, middle + half)
    }

    /// The band whose signals open the squelch, when the sound has one.
    /// While the mode is chosen by what is heard it is a channel's around
    /// it, whatever the mode is by now: without a signal there is nothing
    /// to choose by, and between two the noise is not worth hearing.
    pub fn squelch(&self) -> Option<(f64, f64)> {
        match self.auto && self.mode != Mode::Wfm {
            true => {
                let middle = self.hz + self.mode.middle_hz();
                let half = Mode::Nfm.width_hz() / 2.0;
                Some((middle - half, middle + half))
            }
            false => self.mode.squelched().then(|| self.band()),
        }
    }

    /// Whether a band received at `rate` around `center_hz` holds the
    /// channel whole.
    pub fn heard_in(&self, center_hz: f64, rate: u32) -> bool {
        let (low_hz, high_hz) = self.band();
        let half = f64::from(rate) / 2.0;
        low_hz >= center_hz - half && high_hz <= center_hz + half
    }
}

/// A channel of a band received at some rate, demodulated into sound at
/// [`SOUND_RATE`].
#[derive(Debug, Clone)]
pub struct Listener {
    /// Where the channel narrowed to is from the frequency tuned to.
    beside_hz: f64,
    narrow: Downconverter,
    narrowed: Vec<Iq>,
    demod: Demod,
    /// From the demodulated rate to the sound's.
    resampler: Resampler,
    sound: Vec<f32>,
}

#[derive(Debug, Clone)]
enum Demod {
    /// The channel's frequency, its offset let go, through voice's band.
    Nfm {
        fm: Fm,
        offset: Follow,
        voice: LowPass,
    },
    /// The envelope over the carrier's level, through voice's band.
    Am {
        carrier: Option<Follow>,
        voice: LowPass,
    },
    /// The frequency is the programme: de-emphasised, and narrowed to the
    /// sound's band.
    Wfm {
        fm: Fm,
        deemphasis: LowPass,
        programme: Box<Downconverter>,
        mpx: Vec<Iq>,
        narrowed: Vec<Iq>,
    },
    /// The channel narrowed around its middle and moved to where it is
    /// heard: what was on one side of the frequency alone.
    Sideband {
        filter: ddc::LowPass,
        filtered: Vec<Iq>,
        /// The turn a sample from the middle to where it is heard, and
        /// how far it has come.
        turn: f64,
        phase: f64,
        level: Level,
    },
}

impl Listener {
    /// For the channel at `offset_hz` from the centre of a band received
    /// at `input_rate`.
    pub fn new(input_rate: u32, offset_hz: f64, mode: Mode) -> Self {
        let least = match mode {
            Mode::Wfm => WFM_RATE,
            _ => NARROW_RATE,
        };
        let beside_hz = match mode {
            Mode::Usb => SIDEBAND_MIDDLE_HZ,
            Mode::Lsb => -SIDEBAND_MIDDLE_HZ,
            _ => 0.0,
        };
        let narrow = Downconverter::to_rate(input_rate, offset_hz + beside_hz, least);
        let rate = narrow.output_rate();
        let (demod, sound_from) = match mode {
            Mode::Nfm => (
                Demod::Nfm {
                    fm: Fm::new(rate, NFM_DEVIATION_HZ),
                    offset: Follow::new(FOLLOW_S, rate, 0.0),
                    voice: LowPass::new(VOICE_HZ, rate),
                },
                rate,
            ),
            Mode::Am => (
                Demod::Am {
                    carrier: None,
                    voice: LowPass::new(VOICE_HZ, rate),
                },
                rate,
            ),
            Mode::Wfm => {
                let programme = Downconverter::to_rate(rate.round() as u32, 0.0, PROGRAMME_RATE);
                let sound_from = rate / programme.decimation() as f64;
                let corner_hz = 1.0 / (std::f64::consts::TAU * DEEMPHASIS_S);
                let demod = Demod::Wfm {
                    fm: Fm::new(rate, WFM_DEVIATION_HZ),
                    deemphasis: LowPass::new(corner_hz, rate),
                    programme: Box::new(programme),
                    mpx: Vec::new(),
                    narrowed: Vec::new(),
                };
                (demod, sound_from)
            }
            Mode::Usb | Mode::Lsb | Mode::Cw => {
                let (half_hz, heard_at_hz) = match mode {
                    Mode::Cw => (CW_HALF_HZ, CW_TONE_HZ),
                    _ => (SIDEBAND_HALF_HZ, beside_hz),
                };
                let demod = Demod::Sideband {
                    filter: ddc::LowPass::new(rate, half_hz, half_hz + EDGE_HZ),
                    filtered: Vec::new(),
                    turn: std::f64::consts::TAU * heard_at_hz / rate,
                    phase: 0.0,
                    level: Level::new(rate),
                };
                (demod, rate)
            }
        };
        Listener {
            beside_hz,
            narrow,
            narrowed: Vec::new(),
            demod,
            resampler: Resampler::new(sound_from),
            sound: Vec::new(),
        }
    }

    /// Moves to the channel at `offset_hz`, in the same mode, the sound
    /// going on.
    pub fn tune(&mut self, offset_hz: f64) {
        self.narrow.tune(offset_hz + self.beside_hz);
    }

    /// Appends the sound of `samples` to `out`, 16-bit little-endian;
    /// silence of as long while the squelch is not `open`.
    pub fn push(&mut self, samples: &[Iq], open: bool, out: &mut Vec<u8>) {
        let Listener {
            narrow,
            narrowed,
            demod,
            resampler,
            sound,
            ..
        } = self;
        narrowed.clear();
        narrow.push(samples, narrowed);
        sound.clear();
        match demod {
            Demod::Nfm { fm, offset, voice } => {
                for &sample in narrowed.iter() {
                    let frequency = fm.frequency(sample);
                    let heard = frequency - offset.push(frequency);
                    resampler.push(voice.push(heard), sound);
                }
            }
            Demod::Am { carrier, voice } => {
                for &sample in narrowed.iter() {
                    let envelope = sample.norm();
                    let rate = resampler.from;
                    let level = carrier
                        .get_or_insert_with(|| Follow::new(FOLLOW_S, rate, envelope))
                        .push(envelope);
                    let heard = if level > 0.0 {
                        envelope / level - 1.0
                    } else {
                        0.0
                    };
                    resampler.push(voice.push(heard), sound);
                }
            }
            Demod::Wfm {
                fm,
                deemphasis,
                programme,
                mpx,
                narrowed: heard,
            } => {
                mpx.clear();
                for &sample in narrowed.iter() {
                    let frequency = deemphasis.push(fm.frequency(sample));
                    mpx.push(Iq::new(frequency, 0.0));
                }
                heard.clear();
                programme.push(mpx, heard);
                for sample in heard.iter() {
                    resampler.push(sample.re, sound);
                }
            }
            Demod::Sideband {
                filter,
                filtered,
                turn,
                phase,
                level,
            } => {
                filtered.clear();
                filter.push(narrowed, filtered);
                for sample in filtered.iter() {
                    *phase = (*phase + *turn) % std::f64::consts::TAU;
                    let level = level.push(sample.norm());
                    // The real part, moved to where it is heard.
                    let (sin, cos) = phase.sin_cos();
                    let heard = sample.re * cos as f32 - sample.im * sin as f32;
                    resampler.push(if level > 0.0 { heard / level } else { 0.0 }, sound);
                }
            }
        }
        for &value in sound.iter() {
            let value = if open {
                ((value * GAIN).clamp(-1.0, 1.0) * 32767.0).round() as i16
            } else {
                0
            };
            out.extend_from_slice(&value.to_le_bytes());
        }
    }
}

/// A value followed slowly: its mean of the last while.
#[derive(Debug, Clone, Copy)]
struct Follow {
    share: f32,
    value: f32,
}

impl Follow {
    /// Over `seconds` at `rate`, from `value`.
    fn new(seconds: f64, rate: f64, value: f32) -> Self {
        Follow {
            share: (1.0 / (seconds * rate)) as f32,
            value,
        }
    }

    /// Takes the next value; the mean as of it.
    fn push(&mut self, value: f32) -> f32 {
        self.value += (value - self.value) * self.share;
        self.value
    }
}

/// The strength of a signal without a carrier: up with it at once, down
/// slowly.
#[derive(Debug, Clone, Copy)]
struct Level {
    rise: f32,
    fall: f32,
    value: f32,
}

impl Level {
    fn new(rate: f64) -> Self {
        Level {
            rise: (1.0 / (RISE_S * rate)) as f32,
            fall: (1.0 / (FALL_S * rate)) as f32,
            value: 0.0,
        }
    }

    /// Takes the next envelope; the level as of it.
    fn push(&mut self, envelope: f32) -> f32 {
        let share = if envelope > self.value {
            self.rise
        } else {
            self.fall
        };
        self.value += (envelope - self.value) * share;
        self.value
    }
}

/// A one-pole low-pass filter: down 3 dB at its corner.
#[derive(Debug, Clone, Copy)]
struct LowPass {
    share: f32,
    value: f32,
}

impl LowPass {
    fn new(corner_hz: f64, rate: f64) -> Self {
        let share = 1.0 - (-std::f64::consts::TAU * corner_hz / rate).exp();
        LowPass {
            share: share as f32,
            value: 0.0,
        }
    }

    fn push(&mut self, value: f32) -> f32 {
        self.value += (value - self.value) * self.share;
        self.value
    }
}

/// From a rate to the sound's, by straight lines between the samples:
/// what is resampled has been narrowed well below both.
#[derive(Debug, Clone, Copy)]
struct Resampler {
    from: f64,
    /// Where the next output is, in input samples after the one before
    /// the latest: in (0, 1] it is between those two.
    at: f64,
    last: f32,
}

impl Resampler {
    fn new(from: f64) -> Self {
        Resampler {
            from,
            at: 1.0,
            last: 0.0,
        }
    }

    fn push(&mut self, value: f32, out: &mut Vec<f32>) {
        let step = self.from / f64::from(SOUND_RATE);
        while self.at <= 1.0 {
            out.push(self.last + (value - self.last) * self.at as f32);
            self.at += step;
        }
        self.at -= 1.0;
        self.last = value;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f64::consts::TAU;

    const RATE: u32 = 2_400_000;

    /// `seconds` of a carrier at `offset_hz`, of amplitude `level`,
    /// frequency-modulated by a tone of `tone_hz` deviating `deviation_hz`.
    fn fm(offset_hz: f64, deviation_hz: f64, tone_hz: f64, seconds: f64, level: f32) -> Vec<Iq> {
        let mut phase = 0.0f64;
        (0..(seconds * f64::from(RATE)) as usize)
            .map(|n| {
                let t = n as f64 / f64::from(RATE);
                let hz = offset_hz + deviation_hz * (TAU * tone_hz * t).sin();
                phase = (phase + TAU * hz / f64::from(RATE)) % TAU;
                Iq::from_polar(level, phase as f32)
            })
            .collect()
    }

    /// The same, amplitude-modulated `depth` deep.
    fn am(offset_hz: f64, depth: f64, tone_hz: f64, seconds: f64, level: f32) -> Vec<Iq> {
        (0..(seconds * f64::from(RATE)) as usize)
            .map(|n| {
                let t = n as f64 / f64::from(RATE);
                let envelope = 1.0 + depth * (TAU * tone_hz * t).sin();
                Iq::from_polar(level * envelope as f32, (TAU * offset_hz * t % TAU) as f32)
            })
            .collect()
    }

    /// The sound of `samples`, as shares of full scale.
    fn listen(samples: &[Iq], offset_hz: f64, mode: Mode, open: bool) -> Vec<f32> {
        let mut listener = Listener::new(RATE, offset_hz, mode);
        let mut sound = Vec::new();
        // In reads as the reader's.
        for read in samples.chunks(16 * 1024) {
            listener.push(read, open, &mut sound);
        }
        let (pairs, _) = sound.as_chunks::<2>();
        (pairs.iter())
            .map(|&pair| f32::from(i16::from_le_bytes(pair)) / 32767.0)
            .collect()
    }

    /// The second half of a sound: what it settled to.
    fn settled(sound: &[f32]) -> &[f32] {
        &sound[sound.len() / 2..]
    }

    /// The amplitude of the tone of `hz` in `sound`.
    fn amplitude(sound: &[f32], hz: f64) -> f32 {
        let (mut re, mut im) = (0.0f64, 0.0f64);
        for (n, &value) in sound.iter().enumerate() {
            let phase = TAU * hz * n as f64 / f64::from(SOUND_RATE);
            re += f64::from(value) * phase.cos();
            im += f64::from(value) * phase.sin();
        }
        (2.0 * re.hypot(im) / sound.len() as f64) as f32
    }

    fn mean(sound: &[f32]) -> f32 {
        sound.iter().sum::<f32>() / sound.len() as f32
    }

    fn mean_square(sound: &[f32]) -> f32 {
        sound.iter().map(|value| value * value).sum::<f32>() / sound.len() as f32
    }

    /// A one-pole low-pass's gain at `hz`, its corner at `corner_hz`.
    fn pole(hz: f64, corner_hz: f64) -> f32 {
        (1.0 / (1.0 + (hz / corner_hz).powi(2)).sqrt()) as f32
    }

    #[test]
    fn the_mode_is_the_bands_and_the_key_steps_through_them() {
        assert_eq!(Mode::of(87.5e6), Mode::Wfm);
        assert_eq!(Mode::of(101.3e6), Mode::Wfm);
        assert_eq!(Mode::of(108e6), Mode::Nfm);
        assert_eq!(Mode::of(118e6), Mode::Am);
        assert_eq!(Mode::of(136.975e6), Mode::Am);
        assert_eq!(Mode::of(137e6), Mode::Nfm);
        assert_eq!(Mode::of(433.92e6), Mode::Nfm);
        assert_eq!(Mode::Nfm.next(), Mode::Am);
        assert_eq!(Mode::Am.next(), Mode::Wfm);
        assert_eq!(Mode::Wfm.next(), Mode::Usb);
        assert_eq!(Mode::Usb.next(), Mode::Lsb);
        assert_eq!(Mode::Lsb.next(), Mode::Cw);
        assert_eq!(Mode::Cw.next(), Mode::Nfm);
        let all = [
            Mode::Nfm,
            Mode::Am,
            Mode::Wfm,
            Mode::Usb,
            Mode::Lsb,
            Mode::Cw,
        ];
        assert_eq!(
            all.map(Mode::name),
            ["NFM", "AM", "WFM", "USB", "LSB", "CW"]
        );
        assert_eq!(
            all.map(Mode::squelched),
            [true, true, false, false, false, false]
        );
        assert_eq!(
            all.map(Mode::finely_tuned),
            [false, false, false, true, true, true]
        );
    }

    #[test]
    fn a_sideband_is_on_its_side_of_the_frequency() {
        let listen = |mode| Listen {
            hz: 144.3e6,
            mode,
            auto: false,
        };
        let band = |mode| listen(mode).band();
        assert_eq!(band(Mode::Usb), (144.3e6, 144.303e6));
        assert_eq!(band(Mode::Lsb), (144.297e6, 144.3e6));
        assert_eq!(band(Mode::Cw), (144.2995e6, 144.3005e6));
        // Chosen by hand it has no squelch; by what is heard, a channel's.
        assert_eq!(listen(Mode::Usb).squelch(), None);
        let auto = |mode| Listen {
            auto: true,
            ..listen(mode)
        };
        assert_eq!(auto(Mode::Usb).squelch(), Some((144.29525e6, 144.30775e6)));
        assert_eq!(auto(Mode::Nfm).squelch(), listen(Mode::Nfm).squelch());
        assert_eq!(auto(Mode::Wfm).squelch(), None);
    }

    /// `seconds` of bare carriers, (Hz from the centre, amplitude).
    fn carriers(of: &[(f64, f32)], seconds: f64) -> Vec<Iq> {
        (0..(seconds * f64::from(RATE)) as usize)
            .map(|n| {
                let t = n as f64 / f64::from(RATE);
                (of.iter())
                    .map(|&(hz, level)| Iq::from_polar(level, (TAU * hz * t % TAU) as f32))
                    .sum()
            })
            .collect()
    }

    #[test]
    fn a_sideband_is_heard_as_far_from_the_frequency_as_it_is_and_the_other_is_not() {
        for (mode, side) in [(Mode::Usb, 1.0), (Mode::Lsb, -1.0)] {
            // A tone of 1 kHz on the side listened to, one of 1.7 kHz as
            // strong on the other.
            let both = [(100e3 + side * 1e3, 0.2), (100e3 - side * 1.7e3, 0.2)];
            let sound = listen(&carriers(&both, 1.0), 100e3, mode, true);
            assert!(sound.len().abs_diff(48_000) <= 48, "{}", sound.len());
            let sound = settled(&sound);
            let (wanted, other) = (amplitude(sound, 1_000.0), amplitude(sound, 1_700.0));
            assert!(wanted > 0.2, "{mode:?}: {wanted}");
            assert!(other < wanted / 1_000.0, "{mode:?}: {other} of {wanted}");
            assert!(wanted * wanted / 2.0 > 0.98 * mean_square(sound));
        }
    }

    #[test]
    fn a_sideband_s_edges_are_voice_s() {
        let heard = |hz: f64| {
            // Beside a tone in the middle, which the level is set by.
            let both = [(100e3 + 1_500.0, 0.2), (100e3 + hz, 0.05)];
            let sound = listen(&carriers(&both, 1.0), 100e3, Mode::Usb, true);
            let sound = settled(&sound);
            amplitude(sound, hz) / amplitude(sound, 1_500.0) / 0.25
        };
        for hz in [400.0, 2_600.0] {
            assert!((heard(hz) - 1.0).abs() < 0.1, "{hz}: {}", heard(hz));
        }
        for hz in [10.0, 3_300.0] {
            assert!(heard(hz) < 0.01, "{hz}: {}", heard(hz));
        }
    }

    #[test]
    fn morse_on_the_frequency_is_a_tone_and_its_neighbour_is_not_heard() {
        let both = [(100e3, 0.1), (101e3, 0.1)];
        let sound = listen(&carriers(&both, 1.0), 100e3, Mode::Cw, true);
        let sound = settled(&sound);
        let tone = amplitude(sound, CW_TONE_HZ);
        assert!(tone > 0.2, "{tone}");
        assert!(tone * tone / 2.0 > 0.99 * mean_square(sound));
    }

    #[test]
    fn a_sideband_is_levelled_whatever_its_strength() {
        let loud = |level: f32| {
            let sound = listen(&carriers(&[(101e3, level)], 1.0), 100e3, Mode::Usb, true);
            amplitude(settled(&sound), 1_000.0)
        };
        let (weak, strong) = (loud(0.001), loud(0.5));
        assert!((weak - strong).abs() < 0.01, "{weak} {strong}");
        // A strong one after a pause does not go over full scale for long.
        let mut samples = carriers(&[(101e3, 0.001)], 0.5);
        samples.extend(carriers(&[(101e3, 0.5)], 0.5));
        let sound = listen(&samples, 100e3, Mode::Usb, true);
        let clipped = sound.iter().filter(|value| value.abs() > 0.99).count();
        assert!(clipped < 48 * 20, "{clipped} samples");
    }

    #[test]
    fn tuned_finely_the_sound_goes_on_and_the_tone_moves() {
        let samples = carriers(&[(101e3, 0.2)], 2.0);
        let (before, after) = samples.split_at(samples.len() / 2);
        let mut listener = Listener::new(RATE, 100e3, Mode::Usb);
        let mut sound = Vec::new();
        listener.push(before, true, &mut sound);
        let settled_at = sound.len();
        listener.tune(100.05e3);
        listener.push(after, true, &mut sound);
        let (pairs, _) = sound.as_chunks::<2>();
        let sound: Vec<f32> = (pairs.iter())
            .map(|&pair| f32::from(i16::from_le_bytes(pair)) / 32767.0)
            .collect();
        // No gap and no click: the level holds through the step.
        let around = &sound[settled_at / 2 - 480..settled_at / 2 + 4_800];
        for part in around.chunks(480) {
            let peak = part
                .iter()
                .fold(0.0f32, |peak, value| peak.max(value.abs()));
            assert!((0.2..0.95).contains(&peak), "{peak}");
        }
        let last = &sound[sound.len() - 24_000..];
        assert!(amplitude(last, 950.0) > 0.2);
        assert!(amplitude(last, 1_000.0) < 0.01);
    }

    #[test]
    fn a_channel_is_heard_only_in_a_band_that_holds_it_whole() {
        let nfm = Listen {
            hz: 433.92e6,
            mode: Mode::Nfm,
            auto: false,
        };
        assert_eq!(nfm.band(), (433.91375e6, 433.92625e6));
        assert!(nfm.heard_in(433.92e6, RATE));
        assert!(nfm.heard_in(433.92e6 - 1.19375e6, RATE));
        assert!(!nfm.heard_in(433.92e6 - 1.195e6, RATE));
        assert!(!nfm.heard_in(436e6, RATE));
    }

    #[test]
    fn narrow_fm_off_the_centre_is_its_tone_at_the_sounds_rate() {
        let samples = fm(100e3, 2_500.0, 1_000.0, 1.0, 0.3);
        let sound = listen(&samples, 100e3, Mode::Nfm, true);
        assert!(sound.len().abs_diff(48_000) <= 48, "{}", sound.len());
        let sound = settled(&sound);
        // Half the full deviation, through the voice's band.
        let expected = GAIN * 0.5 * pole(1_000.0, VOICE_HZ);
        let tone = amplitude(sound, 1_000.0);
        assert!((tone - expected).abs() < 0.01, "{tone} against {expected}");
        assert!(tone * tone / 2.0 > 0.95 * mean_square(sound));
    }

    #[test]
    fn narrow_fm_a_few_khz_off_the_cursor_is_heard_without_an_offset() {
        let samples = fm(103e3, 2_500.0, 1_000.0, 1.0, 0.3);
        let sound = listen(&samples, 100e3, Mode::Nfm, true);
        let sound = settled(&sound);
        assert!(mean(sound).abs() < 0.02, "{}", mean(sound));
        let expected = GAIN * 0.5 * pole(1_000.0, VOICE_HZ);
        let tone = amplitude(sound, 1_000.0);
        assert!((tone - expected).abs() < 0.01, "{tone} against {expected}");
    }

    #[test]
    fn am_is_levelled_whatever_the_carriers_level() {
        let expected = GAIN * 0.5 * pole(1_000.0, VOICE_HZ);
        for level in [0.01, 0.5] {
            let samples = am(-50e3, 0.5, 1_000.0, 1.0, level);
            let sound = listen(&samples, -50e3, Mode::Am, true);
            let sound = settled(&sound);
            let tone = amplitude(sound, 1_000.0);
            assert!(
                (tone - expected).abs() < 0.01,
                "{level}: {tone} against {expected}"
            );
            assert!(mean(sound).abs() < 0.02, "{level}: {}", mean(sound));
        }
    }

    #[test]
    fn broadcast_fm_is_its_programme_de_emphasised() {
        let corner_hz = 1.0 / (TAU * DEEMPHASIS_S);
        for tone_hz in [1_000.0, 5_000.0] {
            let samples = fm(300e3, 37_500.0, tone_hz, 1.0, 0.3);
            let sound = listen(&samples, 300e3, Mode::Wfm, true);
            assert!(sound.len().abs_diff(48_000) <= 48, "{}", sound.len());
            let sound = settled(&sound);
            let expected = GAIN * 0.5 * pole(tone_hz, corner_hz);
            let tone = amplitude(sound, tone_hz);
            assert!(
                (tone - expected).abs() < 0.01,
                "{tone_hz}: {tone} against {expected}"
            );
        }
    }

    #[test]
    #[ignore = "a benchmark: cargo test --release -p sdr-decode -- --ignored --nocapture bench_"]
    fn bench_listener() {
        let samples = fm(300e3, 37_500.0, 1_000.0, 2.0, 0.3);
        for mode in [Mode::Nfm, Mode::Am, Mode::Wfm, Mode::Usb, Mode::Cw] {
            let mut listener = Listener::new(RATE, 300e3, mode);
            let mut sound = Vec::new();
            let started = std::time::Instant::now();
            for read in samples.chunks(16 * 1024) {
                sound.clear();
                listener.push(std::hint::black_box(read), true, &mut sound);
            }
            let per_sample = started.elapsed().as_secs_f64() / samples.len() as f64;
            println!(
                "listening, {}: {:.2} ns/sample = {:.2}% of a core at 2.4 MS/s",
                mode.name(),
                per_sample * 1e9,
                per_sample * 2.4e6 * 100.0
            );
        }
    }

    #[test]
    fn a_closed_squelch_is_silence_as_long_as_the_sound() {
        let samples = fm(100e3, 2_500.0, 1_000.0, 0.2, 0.3);
        let open = listen(&samples, 100e3, Mode::Nfm, true);
        let closed = listen(&samples, 100e3, Mode::Nfm, false);
        assert_eq!(closed.len(), open.len());
        assert!(closed.iter().all(|&value| value == 0.0));
    }
}
