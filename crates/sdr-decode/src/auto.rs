//! The mode of the sound chosen by itself: the first second of what a
//! channel sends is judged, and the mode that makes it heard is told.

use sdr_core::Iq;
use sdr_dsp::ddc::Downconverter;
use sdr_dsp::modulation::{Modulation, tell};

use crate::listen::Mode;

/// The channel is narrowed to this rate at least, as the listener's.
const RATE: f64 = 24_000.0;

/// How much of a transmission is judged at a time.
const JUDGED_S: f64 = 1.0;

/// How long a transmission judged is let be: one that never ends must not
/// stay with a mistake of its first second.
const REST_S: f64 = 4.0;

/// The judge of one channel.
pub struct Auto {
    input_rate: u32,
    narrow: Downconverter,
    gathered: Vec<Iq>,
    /// The mode told, and one that differs from it, judged once: it is
    /// told when the next second says the same.
    told: Option<Mode>,
    doubted: Option<Mode>,
    /// This transmission is judged: so many of the band's samples to let
    /// by before it is looked at again. The next one is judged at once.
    rest: usize,
}

/// A mode to listen in, and how far from the channel to tune for it: 0
/// where the mode does not ask for more than the channel.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Better {
    pub mode: Mode,
    pub offset_hz: f64,
}

impl Auto {
    /// For the channel at `offset_hz` from the centre of a band received
    /// at `input_rate`.
    pub fn new(input_rate: u32, offset_hz: f64) -> Self {
        Auto {
            input_rate,
            narrow: Downconverter::to_rate(input_rate, offset_hz, RATE),
            gathered: Vec::new(),
            told: None,
            doubted: None,
            rest: 0,
        }
    }

    /// Moves to the channel at `offset_hz`: the same signal, tuned better.
    pub fn tune(&mut self, offset_hz: f64) {
        self.narrow = Downconverter::to_rate(self.input_rate, offset_hz, RATE);
        self.gathered.clear();
    }

    /// Takes the band's next samples, the squelch `open` on the channel or
    /// not; the mode to listen in once it is known, and when it changes.
    pub fn push(&mut self, samples: &[Iq], open: bool) -> Option<Better> {
        if !open {
            self.gathered.clear();
            self.rest = 0;
            return None;
        }
        if self.rest > 0 {
            self.rest = self.rest.saturating_sub(samples.len());
            return None;
        }
        self.narrow.push(samples, &mut self.gathered);
        let rate = self.narrow.output_rate();
        if self.gathered.len() < (JUDGED_S * rate) as usize {
            return None;
        }
        let told = tell(&self.gathered, rate);
        self.gathered.clear();
        let told = told?;
        let mode = match told.modulation {
            Modulation::Am => Mode::Am,
            Modulation::Fm => Mode::Nfm,
            Modulation::Usb => Mode::Usb,
            Modulation::Lsb => Mode::Lsb,
            Modulation::Morse => Mode::Cw,
            // Nothing to hear better in another mode: a carrier may be a
            // radio before its first word, and data is a rattle in any.
            Modulation::Carrier | Modulation::Fsk | Modulation::Ook => return None,
        };
        let rest = (REST_S * f64::from(self.input_rate)) as usize;
        if self.told == Some(mode) {
            (self.doubted, self.rest) = (None, rest);
            return None;
        }
        if self.told.is_some() && self.doubted != Some(mode) {
            self.doubted = Some(mode);
            return None;
        }
        (self.told, self.doubted, self.rest) = (Some(mode), None, rest);
        Some(Better {
            mode,
            offset_hz: match mode.finely_tuned() {
                true => told.offset_hz,
                false => 0.0,
            },
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f64::consts::TAU;

    const INPUT: u32 = 240_000;

    /// `seconds` at 20 kHz from the centre of what `at` makes of the time
    /// and of a sound: a few tones, coming and going.
    fn sent(seconds: f64, at: impl Fn(f64, Iq) -> Iq) -> Vec<Iq> {
        (0..(seconds * f64::from(INPUT)) as usize)
            .map(|n| {
                let t = n as f64 / f64::from(INPUT);
                let level = (TAU * 2.0 * t).sin().max(0.0);
                let tones = [(400.0, 0.4), (530.0, 0.35), (700.0, 0.3), (1_900.0, 0.12)];
                let sound: Iq = (tones.iter())
                    .map(|(hz, share)| {
                        Iq::from_polar((share * level) as f32, (TAU * hz * t % TAU) as f32)
                    })
                    .sum();
                at(t, sound) * Iq::from_polar(0.3, (TAU * 20e3 * t % TAU) as f32)
                    // A little noise, or there is no floor to be over.
                    + Iq::from_polar(1e-3, (n as f32 * 1.7).sin() * 99.0 * (n % 89) as f32)
            })
            .collect()
    }

    fn am(seconds: f64) -> Vec<Iq> {
        sent(seconds, |_, sound| Iq::new(1.0 + 0.9 * sound.re, 0.0))
    }

    fn usb(seconds: f64) -> Vec<Iq> {
        sent(seconds, |_, sound| sound)
    }

    /// What `auto` told of `samples`, 10 ms a read.
    fn told(auto: &mut Auto, samples: &[Iq], open: bool) -> Vec<Better> {
        (samples.chunks(INPUT as usize / 100))
            .filter_map(|read| auto.push(read, open))
            .collect()
    }

    fn modes(told: &[Better]) -> Vec<Mode> {
        told.iter().map(|better| better.mode).collect()
    }

    #[test]
    fn a_second_of_a_transmission_tells_its_mode_once() {
        let mut auto = Auto::new(INPUT, 20e3);
        assert_eq!(told(&mut auto, &am(0.9), true), []);
        let better = told(&mut auto, &am(3.0), true);
        assert_eq!(modes(&better), [Mode::Am]);
        assert_eq!(better[0].offset_hz, 0.0);
        // The next transmission the same: nothing new.
        assert_eq!(told(&mut auto, &am(0.1), false), []);
        assert_eq!(told(&mut auto, &am(2.5), true), []);
    }

    #[test]
    fn a_sideband_is_told_with_where_to_tune_and_heard_on_from_there() {
        // Tuned 2 kHz below the sideband's own frequency.
        let mut auto = Auto::new(INPUT, 18e3);
        let better = told(&mut auto, &usb(2.0), true);
        assert_eq!(modes(&better), [Mode::Usb]);
        let off = better[0].offset_hz;
        assert!((off - 2_000.0).abs() < 250.0, "{off}");
        auto.tune(18e3 + off);
        told(&mut auto, &usb(0.1), false);
        assert_eq!(told(&mut auto, &usb(2.5), true), []);
    }

    #[test]
    fn another_mode_wants_two_seconds_that_agree() {
        let mut auto = Auto::new(INPUT, 20e3);
        assert_eq!(modes(&told(&mut auto, &am(1.5), true)), [Mode::Am]);
        told(&mut auto, &am(0.1), false);
        assert_eq!(told(&mut auto, &usb(1.5), true), []);
        assert_eq!(modes(&told(&mut auto, &usb(1.0), true)), [Mode::Usb]);
    }

    #[test]
    fn a_transmission_that_goes_on_is_judged_again() {
        let mut auto = Auto::new(INPUT, 20e3);
        assert_eq!(modes(&told(&mut auto, &am(1.5), true)), [Mode::Am]);
        // Without a pause it is another by now: 4 s of rest from the first,
        // then two that agree.
        assert_eq!(told(&mut auto, &usb(4.5), true), []);
        assert_eq!(modes(&told(&mut auto, &usb(2.5), true)), [Mode::Usb]);
    }

    #[test]
    fn what_is_shorter_than_a_second_or_nothing_to_hear_tells_nothing() {
        let mut auto = Auto::new(INPUT, 20e3);
        for _ in 0..4 {
            assert_eq!(told(&mut auto, &am(0.6), true), []);
            assert_eq!(told(&mut auto, &am(0.1), false), []);
        }
        let carrier = sent(3.0, |_, _| Iq::new(1.0, 0.0));
        assert_eq!(told(&mut auto, &carrier, true), []);
    }
}
