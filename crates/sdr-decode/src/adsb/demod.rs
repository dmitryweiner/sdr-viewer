//! Finding extended squitters in the samples: pulse-position modulation,
//! a 0.5 us pulse in the first half of a microsecond for a one, in the
//! second for a zero, after a preamble of four pulses in 8 us. At 2.4
//! MS/s a half microsecond is 1.2 samples, so a frame is looked for on
//! whole samples first, cheaply, then read at fractions of one.

use sdr_core::Iq;

use super::frame::Frame;

/// The preamble's half microseconds with a pulse, of its sixteen.
const PULSES: [usize; 4] = [0, 2, 7, 9];
const QUIET: [usize; 12] = [1, 3, 4, 5, 6, 8, 10, 11, 12, 13, 14, 15];

/// Half microseconds in a long frame: the preamble's 16, 112 bits of 2.
const CHIPS: usize = 16 + 2 * 112;

/// Where a frame may begin between whole samples, in samples.
const PHASES: [f32; 7] = [-0.6, -0.4, -0.2, 0.0, 0.2, 0.4, 0.6];

/// A preamble's pulses stand this many times over the noise's median
/// power at least: as three times its mean magnitude did.
const OVER_NOISE: f32 = 10.0;

/// The noise's power is the median of every so many samples' of a piece:
/// a mean, in power, was raised by the frames themselves, and a frame in
/// a short piece raised it over its own pulses.
const NOISE_EVERY: usize = 16;

/// And over the quiet between them (one and a half times in magnitude).
const OVER_QUIET: f32 = 2.25;

/// The noise follows each piece's mean magnitude this fast.
const NOISE_FOLLOWS: f32 = 0.1;

/// A frame found: where it began (the stream's sample number), and the
/// magnitude of its pulses and of the noise.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Found {
    pub sample: u64,
    pub frame: Frame,
    pub level: f32,
    pub noise: f32,
}

pub struct Demodulator {
    /// Samples to a half microsecond.
    chip: f32,
    /// Samples a frame takes, with room for its phase.
    span: usize,
    /// Powers not searched through yet, and the stream's number of the
    /// first.
    held: Vec<f32>,
    first: u64,
    noise: Option<f32>,
    /// The powers the noise's median is taken of.
    every: Vec<f32>,
}

impl Demodulator {
    /// For samples at `rate`, 2 MS/s at least.
    pub fn new(rate: u32) -> Self {
        let chip = rate as f32 * 0.5e-6;
        Demodulator {
            chip,
            span: (chip * CHIPS as f32).ceil() as usize + 4,
            held: Vec::new(),
            first: 0,
            noise: None,
            every: Vec::new(),
        }
    }

    /// Takes samples, the first of them the stream's number `first`;
    /// `out` gets the frames found. What a gap in the numbers broke is
    /// let go.
    pub fn push(&mut self, samples: &[Iq], first: u64, out: &mut Vec<Found>) {
        if self.first + self.held.len() as u64 != first {
            self.held.clear();
            self.first = first;
        }
        let at = self.held.len();
        // Powers: a square root a sample was half of what the search took.
        self.held
            .extend(samples.iter().map(|sample| sample.norm_sqr()));
        self.every.clear();
        self.every
            .extend(self.held[at..].iter().step_by(NOISE_EVERY).copied());
        if !self.every.is_empty() {
            let middle = self.every.len() / 2;
            let (_, &mut median, _) = self.every.select_nth_unstable_by(middle, f32::total_cmp);
            let noise = self.noise.get_or_insert(median);
            *noise += NOISE_FOLLOWS * (median - *noise);
        }
        let noise = self.noise.unwrap_or(0.0);
        let end = self.held.len().saturating_sub(self.span);
        let mut start = 1;
        while start < end {
            match self.frame_at(start, noise) {
                Some((frame, level)) => {
                    let sample = self.first + start as u64;
                    out.push(Found {
                        sample,
                        frame,
                        level,
                        // The noise's mean magnitude, as its median power
                        // over ln 2 is its mean power.
                        noise: (noise / std::f32::consts::LN_2).sqrt(),
                    });
                    start += (self.chip * CHIPS as f32) as usize;
                }
                None => start += 1,
            }
        }
        // What is left may hold the start of a frame.
        let used = start.min(end).saturating_sub(1);
        self.held.drain(..used);
        self.first += used as u64;
    }

    /// The frame that begins at sample `start`, if one does, and its
    /// pulses' magnitude.
    fn frame_at(&self, start: usize, noise: f32) -> Option<(Frame, f32)> {
        // A pulse covers one or two samples, depending on where it began:
        // the larger of the two where it may be.
        let pulse_at = |chip: usize| {
            let at = start + (self.chip * chip as f32) as usize;
            self.held[at].max(self.held[at + 1])
        };
        // And the quiet well inside its stretches, wherever it began.
        let quiet_at = |chip: f32| self.held[start + (self.chip * chip) as usize];
        // Most samples are noise: the first pulse alone tells them.
        let threshold = OVER_NOISE * noise;
        if pulse_at(PULSES[0]) <= threshold {
            return None;
        }
        let pulse = PULSES.map(pulse_at).into_iter().fold(f32::MAX, f32::min);
        let quiet = [4.5, 5.5, 12.0, 13.5]
            .map(quiet_at)
            .into_iter()
            .fold(0.0, f32::max);
        if pulse <= threshold || pulse <= OVER_QUIET * quiet {
            return None;
        }
        PHASES
            .iter()
            .find_map(|&phase| self.read(start as f32 + phase))
    }

    /// The frame read from `start`, a fraction of a sample, when its
    /// preamble holds and its parity does, and its preamble's magnitude.
    fn read(&self, start: f32) -> Option<(Frame, f32)> {
        // Read in magnitudes, between samples as a line: the few samples
        // of a frame looked at pay for their square roots.
        let chip = |k: usize| {
            let t = start + self.chip * (k as f32 + 0.5);
            let i = t.floor() as usize;
            let f = t - i as f32;
            self.held[i].sqrt() * (1.0 - f) + self.held[i + 1].sqrt() * f
        };
        let low = PULSES.map(chip).into_iter().fold(f32::MAX, f32::min);
        let high = QUIET.map(chip).into_iter().fold(0.0, f32::max);
        if low <= high {
            return None;
        }
        let mut bytes = [0u8; 14];
        for bit in 0..112 {
            if chip(16 + 2 * bit) > chip(17 + 2 * bit) {
                bytes[bit / 8] |= 0x80 >> (bit % 8);
            }
            // Not an extended squitter: no need to read on.
            if bit == 4 && !matches!(bytes[0] >> 3, 17 | 18) {
                return None;
            }
        }
        let level = PULSES.map(chip).iter().sum::<f32>() / PULSES.len() as f32;
        Frame::squitter(bytes).map(|frame| (frame, level))
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// Gaussian noise of a seed, repeatable (xorshift and Box-Muller).
    struct Noise(u64);

    impl Noise {
        fn unit(&mut self) -> f64 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            ((self.0 >> 11) + 1) as f64 / (1u64 << 53) as f64
        }

        fn pair(&mut self) -> (f64, f64) {
            let radius = (-2.0 * self.unit().ln()).sqrt();
            let angle = std::f64::consts::TAU * self.unit();
            (radius * angle.cos(), radius * angle.sin())
        }
    }

    pub(crate) const RATE: u32 = 2_400_000;

    pub(crate) const FRAMES: [&str; 4] = [
        "8D4840D6202CC371C32CE0576098",
        "8D40621D58C382D690C8AC2863A7",
        "8D40621D58C386435CC412692AD6",
        "8D485020994409940838175B284F",
    ];

    /// `frames` sent at `starts` (seconds) into `seconds` of samples:
    /// each pulse on the samples it covers, at `level`, over complex
    /// noise of `noise` a part, as a receiver's 8 bits would have it.
    pub(crate) fn sent(frames: &[(&str, f64)], seconds: f64, level: f32, noise: f32) -> Vec<Iq> {
        let count = (seconds * f64::from(RATE)) as usize;
        let mut on = vec![false; count];
        for &(hex, start) in frames {
            let bits = Frame::from_hex(hex).unwrap().0;
            let mut chips = vec![1, 0, 1, 0, 0, 0, 0, 1, 0, 1, 0, 0, 0, 0, 0, 0];
            for bit in 0..112 {
                let one = bits[bit / 8] & (0x80 >> (bit % 8)) != 0;
                chips.extend(if one { [1, 0] } else { [0, 1] });
            }
            for (k, &chip) in chips.iter().enumerate() {
                if chip == 1 {
                    let from = ((start + k as f64 * 0.5e-6) * f64::from(RATE)).ceil() as usize;
                    let to = ((start + (k + 1) as f64 * 0.5e-6) * f64::from(RATE)).ceil() as usize;
                    on[from..to].iter_mut().for_each(|sample| *sample = true);
                }
            }
        }
        let mut rng = Noise(0x9E37_79B9_7F4A_7C15);
        (0..count)
            .map(|at| {
                let (i, q) = rng.pair();
                // A carrier 20 kHz off: the phase turns, the magnitude does not.
                let turn = std::f64::consts::TAU * 20e3 * at as f64 / f64::from(RATE);
                let signal = if on[at] { level } else { 0.0 };
                Iq::new(
                    signal * turn.cos() as f32 + noise * i as f32,
                    signal * turn.sin() as f32 + noise * q as f32,
                )
            })
            .collect()
    }

    fn found(samples: &[Iq], piece: usize) -> Vec<(u64, String)> {
        let mut demod = Demodulator::new(RATE);
        let mut out = Vec::new();
        for (at, part) in samples.chunks(piece).enumerate() {
            demod.push(part, (at * piece) as u64, &mut out);
        }
        out.into_iter()
            .map(|found| (found.sample, found.frame.hex()))
            .collect()
    }

    fn at(seconds: f64) -> u64 {
        (seconds * f64::from(RATE)).round() as u64
    }

    #[test]
    fn frames_are_found_wherever_they_begin_between_samples() {
        let starts = [0.001_000_1, 0.003_000_33, 0.005_000_6, 0.007_000_9];
        let frames: Vec<(&str, f64)> = FRAMES.into_iter().zip(starts).collect();
        // 8 units of a receiver's 127.5 over noise of 1.2 a part.
        let samples = sent(&frames, 0.01, 8.0 / 127.5, 1.2 / 127.5);
        let got = found(&samples, 16 * 1024);
        let hexes: Vec<&str> = got.iter().map(|(_, hex)| hex.as_str()).collect();
        assert_eq!(hexes, FRAMES);
        for ((sample, _), start) in got.iter().zip(starts) {
            assert!(sample.abs_diff(at(start)) <= 1, "{sample} {}", at(start));
        }
    }

    #[test]
    fn every_fraction_of_a_sample_a_frame_may_begin_at_is_read() {
        // Twenty frames 1 ms apart, each a twentieth of a sample later.
        let starts: Vec<f64> = (0..20)
            .map(|k| 0.001 * (k + 1) as f64 + k as f64 / 20.0 / f64::from(RATE))
            .collect();
        let frames: Vec<(&str, f64)> = starts.iter().map(|&start| (FRAMES[3], start)).collect();
        let clean = sent(&frames, 0.022, 0.1, 0.002);
        assert_eq!(found(&clean, 16 * 1024).len(), 20);
        let noisy = sent(&frames, 0.022, 8.0 / 127.5, 1.2 / 127.5);
        let read = found(&noisy, 16 * 1024).len();
        assert!(read >= 18, "{read} of 20");
    }

    #[test]
    fn the_demo_s_frames_are_read_when_sent() {
        let demo = [
            "8D738DE02010534FC60820DB7F95",
            "8D738DE0584181DDDFB8E48527D5",
            "8D738DE09900FB00200400F1C52D",
            "8D738DE05841858093871CBFE48C",
        ];
        let frames: Vec<(&str, f64)> = demo
            .iter()
            .enumerate()
            .map(|(k, &hex)| (hex, 0.001 * (k + 1) as f64))
            .collect();
        let samples = sent(&frames, 0.006, 0.1, 0.004);
        let got: Vec<String> = found(&samples, 16 * 1024)
            .into_iter()
            .map(|(_, hex)| hex)
            .collect();
        assert_eq!(got, demo);
    }

    #[test]
    fn a_frame_across_two_pieces_is_found_once() {
        let frames: Vec<(&str, f64)> = FRAMES.iter().map(|&hex| (hex, 0.000_2)).take(1).collect();
        let samples = sent(&frames, 0.001, 0.1, 0.005);
        // A piece ends in the middle of the frame (at 0.2 ms + 60 us).
        for piece in [624, 1000, 2400] {
            let got = found(&samples, piece);
            assert_eq!(got.len(), 1, "pieces of {piece}");
            assert_eq!(got[0].1, FRAMES[0]);
        }
    }

    #[test]
    fn noise_alone_gives_no_frames() {
        let samples = sent(&[], 2.0, 0.0, 1.2 / 127.5);
        assert_eq!(found(&samples, 16 * 1024), []);
    }

    #[test]
    fn after_a_gap_the_samples_before_it_are_let_go() {
        let frames = [(FRAMES[0], 0.000_5)];
        let samples = sent(&frames, 0.001, 0.1, 0.005);
        let mut demod = Demodulator::new(RATE);
        let mut out = Vec::new();
        // The frame's first half, then the stream a second on.
        demod.push(&samples[..1300], 0, &mut out);
        demod.push(&samples[1300..], 2_401_300, &mut out);
        assert_eq!(out, []);
    }
}
