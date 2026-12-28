//! Down-conversion: one signal of the received band moved to zero and the
//! band narrowed around it, so that it takes a fiftieth of the samples.
//!
//! Two stages, each a low-pass filter worked out only for the samples it
//! keeps: first a cheap one (three moving sums, the response of a
//! third-order CIC filter) that takes the rate down to about four times
//! the output's, then a windowed sinc for the last factor of up to four,
//! which sets the edge of the band.

use sdr_core::Iq;

/// The narrowest output rate: a narrow signal keeps room around it for
/// its drift and its neighbours' edges.
pub const MIN_OUTPUT_RATE: f64 = 50_000.0;

/// The output rate is at least this many times the signal's width.
const RATE_PER_WIDTH: f64 = 2.5;

/// The second stage's share of the decimation: the first stage's
/// filter is good only far from the band, so it leaves this much room.
const LAST_FACTOR: usize = 4;

/// Of the output rate, the band kept flat on either side of zero, and
/// where the stopband begins.
const PASS: f64 = 0.4;
const STOP: f64 = 0.6;

/// The phasor is set back to unit length this often, against rounding:
/// in 32 bits it drifts by less than 0.1 Hz.
const RENORMALISE_EVERY: usize = 1024;

/// A low-pass filter worked out once every `factor` samples.
#[derive(Debug, Clone)]
struct Decimator {
    taps: Vec<f32>,
    factor: usize,
    /// The samples not yet used up, oldest first: the filter's history
    /// and what came since.
    held: Vec<Iq>,
}

impl Decimator {
    fn new(taps: Vec<f32>, factor: usize) -> Self {
        // History of zeros: the first outputs rise from nothing.
        let held = vec![Iq::new(0.0, 0.0); taps.len() - 1];
        Decimator { taps, factor, held }
    }

    fn push(&mut self, input: &[Iq], out: &mut Vec<Iq>) {
        self.held.extend_from_slice(input);
        let taps = self.taps.len();
        let mut at = 0;
        while at + taps <= self.held.len() {
            out.push(filtered(&self.held[at..at + taps], &self.taps));
            at += self.factor;
        }
        self.held.drain(..at);
    }
}

/// How many sums a filter's output is gathered in: one sum must wait for
/// each addition before the next, so the CPU's lanes stood idle. With
/// these a 200 kHz band took 58 ns a sample on the CM4 instead of 86, 10
/// on the Mac instead of 21.6. Not taken (2026-12-03), as they gained
/// nothing on the CM4: the parts of the samples apart in vectors with
/// fused multiply-adds, four phasors turning the samples, both parts
/// summed in one pass — the CM4's A72 spends some 10 ns a sample on any
/// step (`bench_downconverter` built for it with `rust-lld`, AGENTS.md).
const LANES: usize = 8;

/// The sum of `window` weighted by `taps`, as long as it.
fn filtered(window: &[Iq], taps: &[f32]) -> Iq {
    let (mut re, mut im) = ([0.0f32; LANES], [0.0f32; LANES]);
    let (samples, samples_left) = window.as_chunks::<LANES>();
    let (weights, weights_left) = taps.as_chunks::<LANES>();
    for (samples, weights) in samples.iter().zip(weights) {
        for lane in 0..LANES {
            re[lane] += samples[lane].re * weights[lane];
            im[lane] += samples[lane].im * weights[lane];
        }
    }
    for (lane, (sample, tap)) in samples_left.iter().zip(weights_left).enumerate() {
        re[lane] += sample.re * tap;
        im[lane] += sample.im * tap;
    }
    Iq::new(re.iter().sum(), im.iter().sum())
}

/// Taps of a third-order CIC filter decimating by `factor`: three moving
/// sums of `factor` in a row, gain 1 at zero. Its nulls sit on the
/// frequencies that fold onto zero.
fn cic_taps(factor: usize) -> Vec<f32> {
    let boxcar = vec![1.0f64; factor];
    let twice = convolve(&boxcar, &boxcar);
    let thrice = convolve(&twice, &boxcar);
    let sum: f64 = thrice.iter().sum();
    thrice.iter().map(|tap| (tap / sum) as f32).collect()
}

fn convolve(a: &[f64], b: &[f64]) -> Vec<f64> {
    let mut out = vec![0.0; a.len() + b.len() - 1];
    for (i, x) in a.iter().enumerate() {
        for (j, y) in b.iter().enumerate() {
            out[i + j] += x * y;
        }
    }
    out
}

/// A Blackman-windowed sinc decimating by `factor`: flat to `PASS` of
/// the output rate, down from `STOP` on, gain 1 at zero.
fn sinc_taps(factor: usize) -> Vec<f32> {
    blackman_sinc(PASS / factor as f64, STOP / factor as f64)
}

/// A Blackman-windowed sinc, flat to `pass` and down from `stop` on, both
/// shares of the rate, gain 1 at zero.
fn blackman_sinc(pass: f64, stop: f64) -> Vec<f32> {
    // A Blackman window needs about 5.5 over the transition taps.
    let count = ((5.5 / (stop - pass)).ceil() as usize) | 1;
    let cutoff = (pass + stop) / 2.0;
    let middle = (count - 1) as f64 / 2.0;
    let taps: Vec<f64> = (0..count)
        .map(|index| {
            let t = index as f64 - middle;
            let sinc = if t == 0.0 {
                2.0 * cutoff
            } else {
                (std::f64::consts::TAU * cutoff * t).sin() / (std::f64::consts::PI * t)
            };
            let phase = std::f64::consts::TAU * index as f64 / (count - 1) as f64;
            let blackman = 0.42 - 0.5 * phase.cos() + 0.08 * (2.0 * phase).cos();
            sinc * blackman
        })
        .collect();
    let sum: f64 = taps.iter().sum();
    taps.iter().map(|tap| (tap / sum) as f32).collect()
}

/// The decimation for a signal `width_hz` wide out of `input_rate`: as
/// much as keeps the output at [`MIN_OUTPUT_RATE`] and at
/// `RATE_PER_WIDTH` widths; above `LAST_FACTOR` × 2 a multiple of
/// `LAST_FACTOR`, so that the second stage has its share.
pub fn decimation_for(input_rate: u32, width_hz: f64) -> usize {
    decimation_to(input_rate, (RATE_PER_WIDTH * width_hz).max(MIN_OUTPUT_RATE))
}

/// The decimation that keeps the output at `least_rate` at least, out of
/// `input_rate`; above `LAST_FACTOR` × 2 a multiple of `LAST_FACTOR`.
pub fn decimation_to(input_rate: u32, least_rate: f64) -> usize {
    let most = (f64::from(input_rate) / least_rate).floor().max(1.0) as usize;
    if most >= 2 * LAST_FACTOR {
        most / LAST_FACTOR * LAST_FACTOR
    } else {
        most
    }
}

/// What turns a sample to the next one's phase, `offset_hz` moved to zero.
fn rotation(input_rate: u32, offset_hz: f64) -> Iq {
    let turn = -std::f64::consts::TAU * offset_hz / f64::from(input_rate);
    Iq::new(turn.cos() as f32, turn.sin() as f32)
}

/// A low-pass filter that keeps the rate, for an edge steeper than a
/// downconverter's: a sideband from the other, a Morse signal from its
/// neighbour.
#[derive(Debug, Clone)]
pub struct LowPass(Decimator);

impl LowPass {
    /// At `rate`: flat to `pass_hz` on either side of zero, down from
    /// `stop_hz` on.
    pub fn new(rate: f64, pass_hz: f64, stop_hz: f64) -> Self {
        LowPass(Decimator::new(
            blackman_sinc(pass_hz / rate, stop_hz / rate),
            1,
        ))
    }

    /// Takes the next samples; `out` gets as many.
    pub fn push(&mut self, input: &[Iq], out: &mut Vec<Iq>) {
        self.0.push(input, out);
    }
}

/// Moves the signal at `offset_hz` from the band's centre to zero and
/// narrows the band to it.
#[derive(Debug, Clone)]
pub struct Downconverter {
    input_rate: u32,
    decimation: usize,
    phasor: Iq,
    rotation: Iq,
    since_renormalised: usize,
    first: Decimator,
    last: Decimator,
    mixed: Vec<Iq>,
    between: Vec<Iq>,
}

impl Downconverter {
    /// For a signal `width_hz` wide at `offset_hz` from the centre of a
    /// band received at `input_rate`.
    pub fn new(input_rate: u32, offset_hz: f64, width_hz: f64) -> Self {
        Self::with_decimation(input_rate, offset_hz, decimation_for(input_rate, width_hz))
    }

    /// For a band at `offset_hz` from the centre, at `least_rate` at least.
    pub fn to_rate(input_rate: u32, offset_hz: f64, least_rate: f64) -> Self {
        Self::with_decimation(input_rate, offset_hz, decimation_to(input_rate, least_rate))
    }

    /// For a band at `offset_hz` from the centre, at exactly the input's
    /// rate over `decimation`: a decoder may take some rates only (2.4
    /// MS/s over 25 is AIS-catcher's 96 kS/s).
    pub fn exactly(input_rate: u32, offset_hz: f64, decimation: usize) -> Self {
        Self::with_decimation(input_rate, offset_hz, decimation.max(1))
    }

    fn with_decimation(input_rate: u32, offset_hz: f64, decimation: usize) -> Self {
        // The second stage's share: four when it divides the decimation,
        // else the largest factor up to five that does.
        let last = [LAST_FACTOR, 5, 3, 2]
            .into_iter()
            .find(|factor| decimation.is_multiple_of(*factor))
            .unwrap_or(1)
            .min(decimation);
        let first = decimation / last;
        Downconverter {
            input_rate,
            decimation,
            phasor: Iq::new(1.0, 0.0),
            rotation: rotation(input_rate, offset_hz),
            since_renormalised: 0,
            first: Decimator::new(cic_taps(first), first),
            last: Decimator::new(sinc_taps(last), last),
            mixed: Vec::new(),
            between: Vec::new(),
        }
    }

    /// How many input samples make one output sample.
    pub fn decimation(&self) -> usize {
        self.decimation
    }

    pub fn output_rate(&self) -> f64 {
        f64::from(self.input_rate) / self.decimation as f64
    }

    /// Moves to the signal at `offset_hz` from the next sample on: the
    /// phase goes on from where it is, and what the filters hold stays.
    pub fn tune(&mut self, offset_hz: f64) {
        self.rotation = rotation(self.input_rate, offset_hz);
    }

    /// Takes the next input samples; `out` gets the output samples they
    /// complete.
    pub fn push(&mut self, input: &[Iq], out: &mut Vec<Iq>) {
        self.between.clear();
        // A band in the middle needs no turning: on the CM4 turning took
        // 10 ns a sample of the window's 36.
        let still = Iq::new(1.0, 0.0);
        if self.rotation == still && self.phasor == still {
            self.first.push(input, &mut self.between);
            self.last.push(&self.between, out);
            return;
        }
        self.mixed.clear();
        for sample in input {
            self.mixed.push(sample * self.phasor);
            self.phasor *= self.rotation;
            self.since_renormalised += 1;
            if self.since_renormalised == RENORMALISE_EVERY {
                self.phasor /= self.phasor.norm();
                self.since_renormalised = 0;
            }
        }
        self.first.push(&self.mixed, &mut self.between);
        self.last.push(&self.between, out);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RATE: u32 = 2_400_000;

    /// `seconds` of a tone at `hz` from the centre, amplitude `level`.
    fn tone(hz: f64, level: f32, seconds: f64) -> Vec<Iq> {
        let count = (seconds * f64::from(RATE)) as usize;
        (0..count)
            .map(|index| {
                let phase = std::f64::consts::TAU * hz * index as f64 / f64::from(RATE);
                Iq::new(phase.cos() as f32, phase.sin() as f32) * level
            })
            .collect()
    }

    /// The output of `input` given in pieces of `piece` samples.
    fn narrowed(ddc: &mut Downconverter, input: &[Iq], piece: usize) -> Vec<Iq> {
        let mut out = Vec::new();
        for part in input.chunks(piece) {
            ddc.push(part, &mut out);
        }
        out
    }

    /// The mean power of the output after its filters have filled.
    fn power(out: &[Iq]) -> f32 {
        let settled = &out[out.len() / 4..];
        settled.iter().map(|s| s.norm_sqr()).sum::<f32>() / settled.len() as f32
    }

    #[test]
    fn a_narrow_signal_goes_to_fifty_thousand_samples_a_second() {
        assert_eq!(decimation_for(RATE, 10e3), 48);
        assert_eq!(Downconverter::new(RATE, 0.0, 10e3).output_rate(), 50_000.0);
        // A wider one keeps two and a half widths; the widest, everything.
        assert_eq!(decimation_for(RATE, 100e3), 8);
        assert_eq!(decimation_for(RATE, 200e3), 4);
        assert_eq!(decimation_for(RATE, 2e6), 1);
        // A slow source keeps what it has.
        assert_eq!(decimation_for(250_000, 10e3), 5);
    }

    #[test]
    fn a_band_keeps_at_least_the_rate_asked_for() {
        assert_eq!(decimation_to(RATE, 250e3), 8);
        let ddc = Downconverter::to_rate(RATE, 0.0, 250e3);
        assert_eq!(ddc.output_rate(), 300_000.0);
        assert_eq!(decimation_to(1_024_000, 250e3), 4);
        assert_eq!(decimation_to(2_048_000, 250e3), 8);
        // A source no faster than that keeps what it has.
        assert_eq!(decimation_to(250_000, 250e3), 1);
        assert_eq!(decimation_to(200_000, 250e3), 1);
    }

    #[test]
    fn a_band_in_the_middle_comes_out_as_it_is() {
        let mut ddc = Downconverter::new(RATE, 0.0, 10e3);
        let out = narrowed(&mut ddc, &tone(1e3, 0.5, 0.1), 16_384);
        assert!((power(&out) - 0.25).abs() < 0.01, "{}", power(&out));
        let settled = &out[2_000..];
        let turn: f64 = settled
            .windows(2)
            .map(|pair| f64::from((pair[1] * pair[0].conj()).arg()))
            .sum::<f64>()
            / (settled.len() - 1) as f64;
        let hz = turn / std::f64::consts::TAU * 50_000.0;
        assert!((hz - 1_000.0).abs() < 1.0, "{hz}");
    }

    #[test]
    fn a_decimation_asked_for_is_kept_exactly() {
        let ddc = Downconverter::exactly(RATE, 0.0, 25);
        assert_eq!((ddc.decimation(), ddc.output_rate()), (25, 96_000.0));
        // A tone 10 kHz off comes out at its level, 2.4 MS/s over 25.
        let mut ddc = Downconverter::exactly(RATE, 300e3, 25);
        let out = narrowed(&mut ddc, &tone(310e3, 0.5, 0.1), 16_384);
        assert_eq!(out.len(), 9_600);
        assert!((power(&out) - 0.25).abs() < 0.01, "{}", power(&out));
        // And what was decided by the rate goes on as it was.
        assert_eq!(Downconverter::to_rate(RATE, 0.0, 250e3).decimation(), 8);
        assert_eq!(Downconverter::exactly(RATE, 0.0, 48).decimation(), 48);
        assert_eq!(Downconverter::exactly(RATE, 0.0, 3).decimation(), 3);
    }

    #[test]
    fn the_signal_comes_out_at_zero_at_its_own_level() {
        // A tone 1 kHz above the signal's place at +300 kHz.
        let mut ddc = Downconverter::new(RATE, 300e3, 10e3);
        let out = narrowed(&mut ddc, &tone(301e3, 0.5, 0.1), 16_384);
        assert_eq!(out.len(), 5_000);
        assert!((power(&out) - 0.25).abs() < 0.01, "{}", power(&out));
        // At 1 kHz: a turn every 50 samples.
        let settled = &out[2_000..];
        let turn: f64 = settled
            .windows(2)
            .map(|pair| f64::from((pair[1] * pair[0].conj()).arg()))
            .sum::<f64>()
            / (settled.len() - 1) as f64;
        let hz = turn / std::f64::consts::TAU * 50_000.0;
        assert!((hz - 1_000.0).abs() < 1.0, "{hz}");
    }

    #[test]
    fn what_is_outside_the_band_is_left_out() {
        let mut ddc = Downconverter::new(RATE, 300e3, 10e3);
        let inside = power(&narrowed(&mut ddc, &tone(310e3, 1.0, 0.1), 16_384));
        // Next to the band, and where the output rate would fold onto
        // the signal (+50 kHz from it).
        for (hz, at_most_db) in [(335e3, -60.0), (350e3, -60.0), (500e3, -80.0)] {
            let mut ddc = Downconverter::new(RATE, 300e3, 10e3);
            let outside = power(&narrowed(&mut ddc, &tone(hz, 1.0, 0.1), 16_384));
            let db = 10.0 * (outside / inside).log10();
            assert!(db < at_most_db, "{hz} Hz: {db:.1} dB");
        }
    }

    #[test]
    #[ignore = "a measurement, not a check"]
    fn bench_downconverter() {
        // A narrow signal, a wide one, and rtl_433's window (to 300 kS/s).
        let made: [(f64, fn() -> Downconverter); 4] = [
            (10e3, || Downconverter::new(RATE, 300e3, 10e3)),
            (200e3, || Downconverter::new(RATE, 300e3, 200e3)),
            (250e3, || Downconverter::to_rate(RATE, 300e3, 250e3)),
            // The window in the middle of the band: nothing to turn.
            (250e3, || Downconverter::to_rate(RATE, 0.0, 250e3)),
        ];
        for (width_hz, make) in made {
            let input = tone(305e3, 0.3, 0.5);
            let mut ddc = make();
            let mut out = Vec::new();
            let started = std::time::Instant::now();
            for part in input.chunks(16 * 1024) {
                out.clear();
                ddc.push(std::hint::black_box(part), &mut out);
            }
            let per_sample = started.elapsed().as_secs_f64() / input.len() as f64;
            println!(
                "downconverter, {:.0} kHz wide, ÷{}: {:.2} ns/sample = {:.2}% of a core at 2.4 MS/s",
                width_hz / 1e3,
                ddc.decimation(),
                per_sample * 1e9,
                per_sample * 2.4e6 * 100.0
            );
        }
    }

    #[test]
    fn a_new_offset_goes_on_without_a_step_in_the_phase() {
        // Through the middle too, where nothing is turned.
        for (hz, offsets) in [(301e3, [300e3, 300.05e3, 301e3]), (1e3, [0.0, 500.0, 0.0])] {
            let input = tone(hz, 0.5, 0.15);
            let mut ddc = Downconverter::new(RATE, offsets[0], 10e3);
            let mut out = Vec::new();
            for (part, offset_hz) in input.chunks(input.len() / 3).zip(offsets) {
                ddc.tune(offset_hz);
                ddc.push(part, &mut out);
            }
            let settled = &out[100..];
            // At 50 kS/s 1 kHz turns by an eighth of a radian a sample.
            for pair in settled.windows(2) {
                assert!((pair[0].norm() - 0.5).abs() < 0.01, "{hz}: {}", pair[0]);
                let turn = (pair[1] * pair[0].conj()).arg();
                assert!((-0.01..0.14).contains(&turn), "{hz}: {turn}");
            }
            let last = settled[settled.len() - 1] * settled[settled.len() - 2].conj();
            let expected = std::f64::consts::TAU * (hz - offsets[2]) / 50e3;
            assert!((f64::from(last.arg()) - expected).abs() < 1e-3);
        }
    }

    #[test]
    fn a_low_pass_keeps_its_band_at_the_same_rate() {
        for (hz, least, most) in [(0.0, 0.99, 1.01), (900.0, 0.98, 1.02), (1_600.0, 0.0, 1e-3)] {
            let mut filter = LowPass::new(24_000.0, 1_000.0, 1_500.0);
            let input: Vec<Iq> = (0..24_000)
                .map(|n| {
                    Iq::from_polar(
                        1.0,
                        (std::f64::consts::TAU * hz * f64::from(n) / 24e3) as f32,
                    )
                })
                .collect();
            let mut out = Vec::new();
            filter.push(&input, &mut out);
            assert_eq!(out.len(), input.len());
            let level = power(&out).sqrt();
            assert!((least..=most).contains(&level), "{hz}: {level}");
        }
    }

    #[test]
    fn pieces_of_any_size_give_the_same_output() {
        let input = tone(305e3, 0.3, 0.02);
        let whole = narrowed(
            &mut Downconverter::new(RATE, 300e3, 10e3),
            &input,
            input.len(),
        );
        let pieces = narrowed(&mut Downconverter::new(RATE, 300e3, 10e3), &input, 7_777);
        assert_eq!(whole, pieces);
    }
}
