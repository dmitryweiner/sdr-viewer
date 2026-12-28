//! A rate changed by a ratio of small whole numbers, for a decoder that
//! takes multiples of a rate no whole decimation gives: 600 kS/s times 7/8
//! is dumpvdl2's 525.

use sdr_core::Iq;

/// Each output sample is the input around its moment weighed by a sinc
/// under a Blackman window, moved by the part of a sample the moment is
/// past one: one of `up` such rows of taps.
#[derive(Debug, Clone)]
pub struct Resampler {
    up: usize,
    down: usize,
    rows: Vec<Vec<f32>>,
    /// The input not yet past, and where in it, in `up`ths of a sample,
    /// the first tap of the next output sample is.
    waiting: Vec<Iq>,
    at: usize,
}

impl Resampler {
    /// `up` samples out for `down` in. What is within `pass` of the input's
    /// rate from its middle stays whole, and nothing of what is beyond
    /// `up / down - pass` of it folds onto that.
    pub fn new(up: usize, down: usize, pass: f64) -> Self {
        let ratio = up as f64 / down as f64;
        let stop = ratio.min(1.0) - pass;
        // As the downconverter's: a Blackman window needs some 5.5 over
        // the transition.
        let taps = (5.5 / (stop - pass)).ceil() as usize;
        let cutoff = (pass + stop) / 2.0;
        let rows = (0..up)
            .map(|row| {
                let moment = row as f64 / up as f64 + (taps / 2) as f64;
                let row: Vec<f64> = (0..taps)
                    .map(|tap| {
                        let t = tap as f64 - moment;
                        let sinc = match t == 0.0 {
                            true => 2.0 * cutoff,
                            false => {
                                (std::f64::consts::TAU * cutoff * t).sin()
                                    / (std::f64::consts::PI * t)
                            }
                        };
                        let phase = std::f64::consts::TAU * t / taps as f64;
                        let window = 0.42 + 0.5 * phase.cos() + 0.08 * (2.0 * phase).cos();
                        sinc * if t.abs() < taps as f64 / 2.0 {
                            window
                        } else {
                            0.0
                        }
                    })
                    .collect();
                let sum: f64 = row.iter().sum();
                row.iter().map(|tap| (tap / sum) as f32).collect()
            })
            .collect();
        Resampler {
            up,
            down,
            rows,
            waiting: Vec::new(),
            at: 0,
        }
    }

    /// Takes the next input samples; `out` gets the output samples they
    /// complete.
    pub fn push(&mut self, input: &[Iq], out: &mut Vec<Iq>) {
        self.waiting.extend_from_slice(input);
        loop {
            let (first, row) = (self.at / self.up, &self.rows[self.at % self.up]);
            let Some(around) = self.waiting.get(first..first + row.len()) else {
                break;
            };
            let sum = (around.iter().zip(row))
                .fold(Iq::new(0.0, 0.0), |sum, (sample, tap)| sum + sample * tap);
            out.push(sum);
            self.at += self.down;
        }
        let past = (self.at / self.up).min(self.waiting.len());
        self.waiting.drain(..past);
        self.at -= past * self.up;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A second at 48 kS/s of a tone at `hz`, through 7/8, in pieces.
    fn through(hz: f64) -> Vec<Iq> {
        let tone: Vec<Iq> = (0..48_000)
            .map(|at| {
                let turn = std::f64::consts::TAU * hz * f64::from(at) / 48_000.0;
                Iq::new(turn.cos() as f32, turn.sin() as f32)
            })
            .collect();
        let mut resampler = Resampler::new(7, 8, 0.3);
        let mut out = Vec::new();
        for piece in tone.chunks(1_001) {
            resampler.push(piece, &mut out);
        }
        out
    }

    #[test]
    fn a_tone_within_the_band_stays_as_it_was_at_the_new_rate() {
        for hz in [0.0, 1_000.0, -14_000.0] {
            let out = through(hz);
            assert!(out.len().abs_diff(42_000) < 50, "{}", out.len());
            let turn = (std::f64::consts::TAU * hz / 42_000.0) as f32;
            for pair in out.windows(2) {
                let expected = pair[0] * Iq::from_polar(1.0, turn);
                assert!((pair[1] - expected).norm() < 3e-3, "{hz}: {pair:?}");
                assert!((pair[1].norm() - 1.0).abs() < 3e-3);
            }
        }
    }

    #[test]
    fn what_would_fold_onto_the_band_is_let_go() {
        // 42 - 14 kHz and beyond.
        for hz in [23_500.0, -23_900.0] {
            let loudest = through(hz).iter().fold(0f32, |loud, s| loud.max(s.norm()));
            assert!(loudest < 0.6, "{hz}: {loudest}");
        }
        let mut resampler = Resampler::new(1, 2, 0.1);
        let mut out = Vec::new();
        let tone: Vec<Iq> = (0..4_000)
            .map(|at| Iq::from_polar(1.0, std::f32::consts::TAU * 0.45 * (at % 20) as f32))
            .collect();
        resampler.push(&tone, &mut out);
        let loudest = out.iter().fold(0f32, |loud, s| loud.max(s.norm()));
        assert!(loudest < 2e-3, "{loudest}");
    }
}
