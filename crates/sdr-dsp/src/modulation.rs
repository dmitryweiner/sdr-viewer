//! The modulation of a signal, told by simple measures of it — no
//! learning: how much its envelope varies, how much of its power is one
//! line, how even the sides of that line are, how its frequency is spread.
//!
//! Told of a second of signal without its pauses; what is not sure is not
//! told. AM and FM are told of a sound that comes and goes, as a voice
//! does: a computer's spurs hum on and on, and are carriers here.

use rustfft::FftPlanner;
use sdr_core::Iq;

use crate::ddc::LowPass;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Modulation {
    /// A line alone: a carrier nobody speaks on, or a radio's before a word.
    Carrier,
    Am,
    /// Frequency-modulated by a sound.
    Fm,
    /// Keyed between two frequencies, or four: data, or digital voice.
    Fsk,
    /// A carrier keyed on and off fast: data.
    Ook,
    /// The same by hand: narrow.
    Morse,
    Usb,
    Lsb,
}

/// What was told of a signal.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Told {
    pub modulation: Modulation,
    /// Where to tune to hear it, from the middle of the samples: the
    /// carrier, the place of the one a sideband lacks, or the middle.
    pub offset_hz: f64,
}

/// The least of a signal that is judged: AM and FM are often taken for one
/// another, or for a carrier, in the shorter stretches between words.
pub const LEAST_S: f64 = 0.9;

/// The spectrum's segment, at 24 kS/s 23 Hz a bin.
const SEGMENT: usize = 1024;

/// Of the rate, the part on either side of the middle a downconverter
/// keeps flat.
const FLAT: f64 = 0.4;

/// A bin this many times the noise is the signal's.
const OVER_NOISE: f32 = 4.0;

/// The signal over the noise of its own band, below which nothing is told.
const LEAST_SNR: f32 = 6.0;

/// The modulation of `samples` received at `rate`, their middle within a
/// few kilohertz of the signal's and nothing else as strong among them.
pub fn tell(samples: &[Iq], rate: f64) -> Option<Told> {
    if samples.len() < (LEAST_S * rate) as usize || samples.len() < 2 * SEGMENT {
        return None;
    }
    let band = Band::of(samples, rate)?;
    let middle = (band.low_hz + band.high_hz) / 2.0;
    let width = band.high_hz - band.low_hz;
    let signal = channel(samples, rate, middle);
    let noise = band.noise_per_hz * CHANNEL_HZ as f32;
    let measures = Measures::of(&signal, rate, noise)?;
    let modulation = measures.judge(width, &band)?;
    let offset_hz = match modulation {
        Modulation::Usb => band.low_hz - VOICE_FROM_HZ,
        Modulation::Lsb => band.high_hz + VOICE_FROM_HZ,
        Modulation::Fm | Modulation::Fsk => middle,
        _ => middle + measures.line_hz,
    };
    Some(Told {
        modulation,
        offset_hz,
    })
}

/// Where a voice begins above its sideband's carrier.
const VOICE_FROM_HZ: f64 = 250.0;

/// What is measured is the channel, not the band most of the power is in:
/// without the faint edges of its spectrum FM varies like AM, and AM with
/// hardly a voice on it is a carrier.
const CHANNEL_HZ: f64 = 12_500.0;

/// The part of the spectrum the signal takes.
#[derive(Debug)]
struct Band {
    low_hz: f64,
    high_hz: f64,
    noise_per_hz: f32,
    /// Where the middle of its power is between the edges, 0 to 1: a
    /// voice has most of its power at its low end.
    lean: f64,
}

impl Band {
    fn of(samples: &[Iq], rate: f64) -> Option<Band> {
        let density = density(samples);
        let bin_hz = rate / SEGMENT as f64;
        let flat = (FLAT * SEGMENT as f64) as usize;
        let density = &density[SEGMENT / 2 - flat..SEGMENT / 2 + flat];
        // The quietest eighth of the window is noise, whatever is in it:
        // its median, a little below the mean as the bins scatter.
        let mut sorted = density.to_vec();
        sorted.sort_by(f32::total_cmp);
        let noise = sorted[sorted.len() / 16] * 1.2;
        let over = |power: &f32| match *power > OVER_NOISE * noise {
            true => *power - noise,
            false => 0.0,
        };
        let total: f32 = density.iter().map(over).sum();
        if total <= 0.0 {
            return None;
        }
        let (mut sum, mut low, mut high, mut half) = (0.0, None, 0, None);
        for (index, power) in density.iter().map(over).enumerate() {
            sum += power;
            low = low.or((sum > 0.01 * total).then_some(index));
            half = half.or((sum > 0.5 * total).then_some(index));
            if power > 0.0 && sum - power < 0.99 * total {
                high = index;
            }
        }
        let (low, half) = (low?, half?);
        let bins = high + 1 - low;
        if total / bins as f32 <= noise * LEAST_SNR {
            return None;
        }
        let hz = |index: usize| (index as f64 - flat as f64) * bin_hz;
        Some(Band {
            low_hz: hz(low) - bin_hz / 2.0,
            high_hz: hz(high) + bin_hz / 2.0,
            noise_per_hz: noise / bin_hz as f32,
            lean: (half - low) as f64 / bins as f64,
        })
    }
}

/// The mean power of `samples` in each of [`SEGMENT`] bins, the lowest
/// frequency first: their sum is the mean power of the samples.
fn density(samples: &[Iq]) -> Vec<f32> {
    let fft = FftPlanner::new().plan_fft_forward(SEGMENT);
    let window: Vec<f32> = (0..SEGMENT)
        .map(|n| 0.5 - 0.5 * (std::f32::consts::TAU * n as f32 / SEGMENT as f32).cos())
        .collect();
    let gain: f32 = window.iter().map(|w| w * w).sum::<f32>() * SEGMENT as f32;
    let mut power = vec![0.0f32; SEGMENT];
    let mut segment = vec![Iq::new(0.0, 0.0); SEGMENT];
    let starts = (0..=samples.len() - SEGMENT).step_by(SEGMENT / 2);
    let count = starts.clone().count() as f32;
    for start in starts {
        for (held, (sample, w)) in segment.iter_mut().zip(samples[start..].iter().zip(&window)) {
            *held = sample * w;
        }
        fft.process(&mut segment);
        for (index, value) in segment.iter().enumerate() {
            power[(index + SEGMENT / 2) % SEGMENT] += value.norm_sqr() / gain / count;
        }
    }
    power
}

/// The channel around `middle_hz`, moved to zero, the rest left out.
fn channel(samples: &[Iq], rate: f64, middle_hz: f64) -> Vec<Iq> {
    let turn = -std::f64::consts::TAU * middle_hz / rate;
    let turned: Vec<Iq> = (samples.iter().enumerate())
        .map(|(n, sample)| {
            let phase = (turn * n as f64) % std::f64::consts::TAU;
            sample * Iq::from_polar(1.0, phase as f32)
        })
        .collect();
    let half = CHANNEL_HZ / 2.0;
    let mut out = Vec::with_capacity(turned.len());
    LowPass::new(rate, half - EDGE_HZ, half + EDGE_HZ).push(&turned, &mut out);
    // The filter fills from nothing.
    out.drain(..((5.5 * rate / (2.0 * EDGE_HZ)) as usize).min(turned.len() / 4));
    out
}

/// Half the channel's edge, from whole to nothing.
const EDGE_HZ: f64 = 250.0;

/// What a signal is told by.
#[derive(Debug)]
struct Measures {
    /// The variance of its power over the square of its mean, the noise's
    /// share taken out: 0 for a constant envelope.
    envelope: f32,
    /// The same of the time it is on.
    envelope_on: f32,
    /// The share of time it is off, and how often it goes off.
    off: f32,
    gaps: usize,
    /// Of its power, the strongest line's share, and where that is.
    line: f32,
    line_hz: f64,
    /// How uneven the line's two sides are: 0 even, 1 one side alone.
    uneven: f32,
    /// Half the spread of the middle two thirds of its frequencies.
    deviation_hz: f32,
    /// How far a sound within voice's band moves its frequency, rms, and
    /// how far noise alone would.
    voiced_hz: f32,
    noisy_hz: f32,
    /// How unevenly loud the sound on its level is, and the one on its
    /// frequency: a voice comes and goes, a hum and noise never change.
    level_varies: f32,
    frequency_varies: f32,
    /// The same of its power: a sideband is its voice.
    power_varies: f32,
    /// How loud the sound on its level is, of that level.
    level_moves: f32,
    /// The noise over the power.
    noise: f32,
    /// The kurtosis of its frequencies: 1 for two of them, 1.6 for four, 3
    /// and more for a voice, which is mostly near its middle.
    peaked: f32,
}

impl Measures {
    /// Of a signal with `noise`, a power, in it.
    fn of(signal: &[Iq], rate: f64, noise: f32) -> Option<Measures> {
        let mean = |values: &mut dyn Iterator<Item = f32>, count: usize| {
            values.map(f64::from).sum::<f64>() as f32 / count as f32
        };
        let powers: Vec<f32> = signal.iter().map(|sample| sample.norm_sqr()).collect();
        let total = mean(&mut powers.iter().copied(), powers.len());
        let power = total - noise;
        if power <= 0.0 {
            return None;
        }
        let spread = |powers: &[f32]| {
            let all = mean(&mut powers.iter().copied(), powers.len());
            let variance = mean(&mut powers.iter().map(|p| (p - all).powi(2)), powers.len());
            let own = (all - noise).max(f32::MIN_POSITIVE);
            ((variance - 2.0 * own * noise - noise * noise) / (own * own)).max(0.0)
        };
        // On and off: over 5 ms, against the strongest tenth.
        let block = (rate * 0.005) as usize;
        let blocks: Vec<f32> = powers
            .chunks_exact(block)
            .map(|block| mean(&mut block.iter().copied(), block.len()))
            .collect();
        let mut sorted = blocks.clone();
        sorted.sort_by(f32::total_cmp);
        let strong = sorted[sorted.len() * 9 / 10] - noise;
        let is_off = |power: &f32| *power - noise < 0.1 * strong;
        let is_on = |power: &f32| *power - noise > 0.5 * strong;
        let off = blocks.iter().filter(|p| is_off(p)).count() as f32 / blocks.len() as f32;
        let gaps = (blocks.windows(2))
            .filter(|pair| !is_off(&pair[0]) && is_off(&pair[1]))
            .count();
        // Within the time it is on, its edges left out.
        let mut on = Vec::new();
        for index in 1..blocks.len() - 1 {
            if blocks[index - 1..=index + 1].iter().all(is_on) {
                on.extend_from_slice(&powers[index * block..(index + 1) * block]);
            }
        }
        let (line, line_hz, uneven) = line(signal, rate, power);
        let mut frequencies: Vec<f32> = Vec::with_capacity(signal.len());
        for (pair, powers) in signal.windows(2).zip(powers.windows(2)) {
            // Off, there is no frequency but the noise's.
            if powers[0] - noise > 0.1 * power {
                let turn = (pair[1] * pair[0].conj()).arg();
                frequencies.push(turn * rate as f32 / std::f32::consts::TAU);
            }
        }
        if frequencies.len() < signal.len() / 10 {
            return None;
        }
        let mut sorted = frequencies.clone();
        sorted.sort_by(f32::total_cmp);
        let at = |share: f64| sorted[((sorted.len() - 1) as f64 * share) as usize];
        let (low, high) = (at(0.01), at(0.99));
        let count = frequencies.len();
        let held: Vec<f32> = frequencies.iter().map(|hz| hz.clamp(low, high)).collect();
        let middle = mean(&mut held.iter().copied(), count);
        let second = mean(&mut held.iter().map(|hz| (hz - middle).powi(2)), count);
        let fourth = mean(&mut held.iter().map(|hz| (hz - middle).powi(4)), count);
        let levels = signal.iter().map(|sample| sample.norm()).collect();
        let moves = (signal.windows(2))
            .map(|pair| (pair[1] * pair[0].conj()).arg() * rate as f32 / std::f32::consts::TAU);
        let (on_level, on_frequency) = (sound(levels, rate), sound(moves.collect(), rate));
        // How strong each piece of the second is, and whether the signal is
        // on in it: a key pressed in its middle leaves noise beside it.
        let piece = (rate * LOUDNESS_S) as usize;
        let strengths: Vec<f32> = (powers.chunks_exact(piece))
            .map(|piece| mean(&mut piece.iter().copied(), piece.len()))
            .collect();
        let mut sorted = strengths.clone();
        sorted.sort_by(f32::total_cmp);
        let on_from = 0.25 * sorted[sorted.len() * 9 / 10];
        let on_at = |at: usize| strengths.get(at).is_none_or(|power| *power > on_from);
        // Not the pieces beside those either: the key is in them.
        let is_on: Vec<bool> = (0..strengths.len())
            .map(|at| on_at(at) && on_at(at + 1) && (at == 0 || on_at(at - 1)))
            .collect();
        let (level_varies, loudness) = unevenness(&on_level, &is_on, piece);
        let (frequency_varies, _) = unevenness(&on_frequency, &is_on, piece);
        // A soft voice is a syllable or two: its loudest are not left out.
        let spoken: Vec<f32> = (on_frequency.chunks_exact(piece).zip(&is_on))
            .filter(|(_, on)| **on)
            .flat_map(|(piece, _)| piece.iter().map(|hz| hz * hz))
            .collect();
        let voiced_hz = spread_of(&spoken).1.sqrt();
        Some(Measures {
            envelope: spread(&powers),
            envelope_on: match on.is_empty() {
                true => f32::INFINITY,
                false => spread(&on),
            },
            off,
            gaps,
            line,
            line_hz,
            uneven,
            deviation_hz: (at(0.84) - at(0.16)) / 2.0,
            voiced_hz,
            noisy_hz: noisy(noise / power),
            level_varies,
            frequency_varies,
            power_varies: spread_of(&strengths).0,
            level_moves: loudness / total.sqrt(),
            noise: noise / power,
            peaked: fourth / (second * second).max(f32::MIN_POSITIVE),
        })
    }

    /// The modulation, when they are sure of one.
    fn judge(&self, width_hz: f64, band: &Band) -> Option<Modulation> {
        if self.off > 0.15 && self.gaps >= 3 && self.envelope_on < 0.1 {
            // Two keyings a second are a hand's, and a narrow line's.
            return Some(match width_hz < 400.0 {
                true => Modulation::Morse,
                false => Modulation::Ook,
            });
        }
        // The noise's share of the envelope is known only so well.
        let varies = self.envelope > 0.02 + 0.3 * self.noise;
        if self.line > 0.9 && !varies {
            // A voice spoken softly hardly spreads the line.
            let voice = self.voiced_hz > VOICED_HZ
                && self.voiced_hz > 1.5 * self.noisy_hz
                && self.frequency_varies > FREQUENCY_VARIES;
            return Some(match voice {
                true => Modulation::Fm,
                false => Modulation::Carrier,
            });
        }
        if self.line > 0.35 && varies && self.uneven < 0.35 {
            return Some(match self.envelope > 0.6 {
                true if self.level_moves > KEYED_MOVES => Modulation::Ook,
                // Its level changed once: a key pressed, the receiver's gain.
                true => Modulation::Carrier,
                false if self.level_varies > LEVEL_VARIES && self.level_moves > SPOKEN_MOVES => {
                    Modulation::Am
                }
                false => Modulation::Carrier,
            });
        }
        if self.envelope < 0.1 {
            let keyed = self.peaked < 2.2 && self.deviation_hz > 700.0;
            return match (keyed, self.frequency_varies > FREQUENCY_VARIES) {
                (true, _) => Some(Modulation::Fsk),
                (false, true) => Some(Modulation::Fm),
                // A weak carrier the noise turns, or one that hums.
                (false, false) if self.line > 0.35 => Some(Modulation::Carrier),
                (false, false) => None,
            };
        }
        let voice = self.power_varies > POWER_VARIES;
        if voice && self.envelope > 0.5 && self.line < 0.5 && (600.0..3_600.0).contains(&width_hz) {
            return match band.lean {
                lean if lean < 0.42 => Some(Modulation::Usb),
                lean if lean > 0.58 => Some(Modulation::Lsb),
                _ => None,
            };
        }
        None
    }
}

/// Voice's band, and the least a voice there moves a carrier: a handheld
/// radio's silence moves it by some 5 to 10 Hz, a soft voice by 40 and
/// more, a plain one by 400 to 1 300.
const VOICE_HZ: (f64, f64) = (300.0, 3_000.0);
const VOICED_HZ: f32 = 40.0;

/// How uneven the sound of a voice is at least. A second of speech on a
/// signal's level is 0.16 and more at 8 dB over the noise (one in twenty
/// less), 0.32 at 12, 0.57 at 20; on its frequency 0.44 and more at 8.
/// What a computer sends out at 120 to 450 MHz was 0.12 at most, and 0.28;
/// bare carriers in noise 0.11, and 0.18.
const LEVEL_VARIES: f32 = 0.16;
const FREQUENCY_VARIES: f32 = 0.35;

/// The same for a sideband's power: a second of speech 0.56 and more, a
/// power supply's spur told USB 0.03 (0.53 with a step of the gain in it).
const POWER_VARIES: f32 = 0.54;

/// What the loudness of a sound is taken over: a syllable is longer.
const LOUDNESS_S: f64 = 0.05;

/// The loudest pieces are let go: a step of the level — a key pressed, the
/// receiver's gain — is a click, louder than any voice, in one or two.
const CLICKS: usize = 2;

/// Of its level, how much fast keying moves it at least: a clean one 0.7,
/// noise alone 0.2 at 8 dB.
const KEYED_MOVES: f32 = 0.3;

/// The same for AM's voice, a tenth deep and more: a key pressed within the
/// second rings on through the filter, 0.01.
const SPOKEN_MOVES: f32 = 0.03;

/// What of `values`, taken at `rate`, is within voice's band.
fn sound(values: Vec<f32>, rate: f64) -> Vec<f32> {
    let count = values.len();
    let mut spectrum: Vec<Iq> = (values.into_iter())
        .map(|value| Iq::new(value, 0.0))
        .collect();
    let mut planner = FftPlanner::new();
    planner.plan_fft_forward(count).process(&mut spectrum);
    let voice = VOICE_HZ.0..VOICE_HZ.1;
    for (index, value) in spectrum.iter_mut().enumerate() {
        let hz = index.min(count - index) as f64 * rate / count as f64;
        if !voice.contains(&hz) {
            *value = Iq::new(0.0, 0.0);
        }
    }
    planner.plan_fft_inverse(count).process(&mut spectrum);
    let scale = count as f32;
    spectrum.iter().map(|value| value.re / scale).collect()
}

/// The spread of a sound's loudness over its mean, 0 for a hum, and its
/// rms: in the pieces of `piece` samples the signal `is_on` in, the clicks
/// left out.
fn unevenness(sound: &[f32], is_on: &[bool], piece: usize) -> (f32, f32) {
    let last = is_on.len().saturating_sub(1);
    let mut loudness: Vec<f32> = (sound.chunks_exact(piece).zip(is_on).enumerate())
        // The filter runs round the ends: they are not the signal's own.
        .filter(|(at, (_, on))| **on && *at > 0 && *at < last)
        .map(|(_, (piece, _))| piece.iter().map(|value| value * value).sum())
        .collect();
    if loudness.len() < CLICKS + 4 {
        return (0.0, 0.0);
    }
    loudness.sort_by(f32::total_cmp);
    loudness.truncate(loudness.len() - CLICKS);
    let (spread, mean) = spread_of(&loudness);
    (spread, (mean / piece as f32).sqrt())
}

/// The spread of some values over their mean, and the mean.
fn spread_of(values: &[f32]) -> (f32, f32) {
    let count = values.len().max(1) as f32;
    let mean = values.iter().sum::<f32>() / count;
    let variance = values
        .iter()
        .map(|value| (value - mean).powi(2))
        .sum::<f32>()
        / count;
    match mean > 0.0 {
        true => (variance.sqrt() / mean, mean),
        false => (0.0, 0.0),
    }
}

/// The same of a bare carrier with `noise` over its power in the channel:
/// the noise turns it the more, the faster.
fn noisy(noise: f32) -> f32 {
    let (low, high) = VOICE_HZ;
    let cubes = (high.powi(3) - low.powi(3)) / 3.0;
    (f64::from(noise) / CHANNEL_HZ * cubes).sqrt() as f32
}

/// The strongest line of `signal`, of `power`: its share, where it is, and
/// how uneven its sides are up to 4 kHz.
fn line(signal: &[Iq], rate: f64, power: f32) -> (f32, f64, f32) {
    let count = signal.len();
    let mut spectrum = signal.to_vec();
    FftPlanner::new()
        .plan_fft_forward(count)
        .process(&mut spectrum);
    let powers: Vec<f32> = (0..count)
        .map(|index| spectrum[(index + count.div_ceil(2)) % count].norm_sqr())
        .collect();
    let zero = count / 2;
    let bins = |hz: f64| (hz * count as f64 / rate) as usize;
    // A carrier drifts, and hums: a line is what is within 20 Hz of it.
    let half = bins(20.0).max(1);
    let mut sums = vec![0.0f64];
    for power in &powers {
        sums.push(sums[sums.len() - 1] + f64::from(*power));
    }
    let sum = |from: usize, to: usize| sums[to.min(count)] - sums[from.min(count)];
    let at = (half..count - half)
        .max_by(|a, b| {
            let around = |at: usize| sum(at - half, at + half + 1);
            around(*a).total_cmp(&around(*b))
        })
        .unwrap_or(zero);
    let own = sum(at - half, at + half + 1) / (count as f64 * count as f64);
    let (near, far) = (bins(80.0), bins(4_000.0));
    let above = sum(at + near, at + far);
    let below = sum((at + 1).saturating_sub(far), (at + 1).saturating_sub(near));
    let uneven = (above - below).abs() / (above + below).max(f64::MIN_POSITIVE);
    (
        (own as f32 / power).min(1.0),
        (at as f64 - zero as f64) * rate / count as f64,
        uneven as f32,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f64::consts::TAU;

    const RATE: f64 = 24_000.0;

    /// Noise that is the same every time: uniform pairs made normal.
    struct Noise(u64);

    impl Noise {
        fn uniform(&mut self) -> f64 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            (self.0 >> 11) as f64 / (1u64 << 53) as f64
        }

        /// Of mean power 1.
        fn next(&mut self) -> Iq {
            let radius = (-self.uniform().max(1e-12).ln()).sqrt();
            Iq::from_polar(radius as f32, (TAU * self.uniform()) as f32)
        }
    }

    /// Something like a voice, its analytic signal, peaks near 1:
    /// harmonics of a pitch that wanders, louder at the low end, in
    /// syllables with pauses.
    fn voice(seconds: f64, noise: &mut Noise) -> Vec<Iq> {
        let mut phase = noise.uniform();
        let start = noise.uniform() * 10.0;
        (0..(seconds * RATE) as usize)
            .map(|n| {
                let t = start + n as f64 / RATE;
                let pitch = 125.0 + 20.0 * (TAU * 0.7 * t).sin() + 8.0 * (TAU * 3.1 * t).sin();
                phase += pitch / RATE;
                let syllable = (TAU * 2.3 * t).sin() + 0.6 * (TAU * 0.9 * t).sin();
                let level = syllable.clamp(0.0, 1.0);
                let formant = 500.0 + 250.0 * (TAU * 1.3 * t).sin();
                let sum: Iq = (3..22)
                    .map(|harmonic| {
                        let hz = f64::from(harmonic) * pitch;
                        let near = |at: f64, width: f64| (-((hz - at) / width).powi(2)).exp();
                        let gain = near(formant, 200.0) + 0.25 * near(3.0 * formant, 350.0);
                        let turn = TAU * (phase * f64::from(harmonic)) % TAU;
                        Iq::from_polar((0.4 * gain * level) as f32, turn as f32)
                    })
                    .sum();
                sum
            })
            .collect()
    }

    /// Turned by a frequency that is `hz` of each sample.
    fn turned(hz: impl Iterator<Item = f64>) -> Vec<Iq> {
        let mut phase = 0.0;
        hz.map(|hz| {
            phase = (phase + TAU * hz / RATE) % TAU;
            Iq::from_polar(1.0, phase as f32)
        })
        .collect()
    }

    const ALL: [Modulation; 8] = [
        Modulation::Carrier,
        Modulation::Am,
        Modulation::Fm,
        Modulation::Fsk,
        Modulation::Ook,
        Modulation::Morse,
        Modulation::Usb,
        Modulation::Lsb,
    ];

    /// A signal of `modulation`, by a voice where one speaks.
    fn made(modulation: Modulation, voice: &[Iq], noise: &mut Noise) -> Vec<Iq> {
        let count = voice.len();
        // Data: one of `of` a symbol, `baud` a second, its edges rounded.
        let data = |baud: f64, of: &[f64], noise: &mut Noise| {
            let symbols: Vec<f64> = (0..=(count as f64 * baud / RATE) as usize + 1)
                .map(|_| of[(noise.uniform() * of.len() as f64) as usize])
                .collect();
            let mut held = symbols[0];
            (0..count)
                .map(|n| {
                    held += (symbols[(n as f64 * baud / RATE) as usize] - held) * 0.6;
                    held
                })
                .collect::<Vec<f64>>()
        };
        match modulation {
            Modulation::Carrier => turned((0..count).map(|_| 0.0)),
            Modulation::Am => (voice.iter())
                .map(|v| Iq::new(1.0 + 0.8 * v.re.clamp(-1.0, 1.0), 0.0))
                .collect(),
            Modulation::Fm => turned(voice.iter().map(|v| 3_500.0 * f64::from(v.re))),
            Modulation::Fsk => {
                turned((data(2_400.0, &[-1.0, 1.0], noise).iter()).map(|x| 2_400.0 * x))
            }
            Modulation::Ook => (data(1_000.0, &[0.0, 1.0], noise).iter())
                .map(|x| Iq::new(*x as f32, 0.0))
                .collect(),
            Modulation::Morse => (0..count)
                .map(|n| {
                    // Dots of 80 ms, their edges of 5 ms.
                    let t = n as f64 / RATE % 0.16;
                    let edge = (t / 0.005).min((0.08 - t) / 0.005).clamp(0.0, 1.0);
                    Iq::new(edge as f32, 0.0)
                })
                .collect(),
            Modulation::Usb => voice.to_vec(),
            Modulation::Lsb => voice.iter().map(|v| v.conj()).collect(),
        }
    }

    /// The signal at `offset_hz`, `snr_db` over the noise in 12.5 kHz.
    fn received(signal: &[Iq], offset_hz: f64, snr_db: f64, noise: &mut Noise) -> Vec<Iq> {
        let power = signal.iter().map(|s| s.norm_sqr()).sum::<f32>() / signal.len() as f32;
        let in_all = f64::from(power) / 10f64.powf(snr_db / 10.0) * RATE / 12_500.0;
        (signal.iter().enumerate())
            .map(|(n, sample)| {
                let phase = TAU * offset_hz * n as f64 / RATE % TAU;
                sample * Iq::from_polar(1.0, phase as f32) + noise.next() * in_all.sqrt() as f32
            })
            .collect()
    }

    #[test]
    fn each_modulation_is_told_and_where_to_tune_for_it() {
        let mut noise = Noise(88_172_645_463_325_252);
        for modulation in ALL {
            for (snr_db, offset_hz) in [(12.0, 0.0), (20.0, -1_300.0), (30.0, 900.0)] {
                let voice = voice(1.0, &mut noise);
                let signal = made(modulation, &voice, &mut noise);
                let samples = received(&signal, offset_hz, snr_db, &mut noise);
                let told = tell(&samples, RATE);
                let Some(told) = told else {
                    panic!("{modulation:?} at {snr_db} dB: nothing told");
                };
                assert_eq!(told.modulation, modulation, "at {snr_db} dB");
                let within = match modulation {
                    Modulation::Fm | Modulation::Fsk => 700.0,
                    Modulation::Usb | Modulation::Lsb => 250.0,
                    _ => 25.0,
                };
                assert!(
                    (told.offset_hz - offset_hz).abs() < within,
                    "{modulation:?} at {snr_db} dB: {} for {offset_hz}",
                    told.offset_hz
                );
            }
        }
    }

    #[test]
    fn a_soft_voice_on_a_carrier_is_fm_and_silence_is_not() {
        let mut noise = Noise(88_172_645_463_325_252);
        let voice = voice(1.0, &mut noise);
        let loud: f32 = voice.iter().map(|v| v.re * v.re).sum::<f32>() / voice.len() as f32;
        for (rms_hz, modulation) in [(8.0, Modulation::Carrier), (100.0, Modulation::Fm)] {
            let scale = rms_hz / f64::from(loud).sqrt();
            let signal = turned(voice.iter().map(|v| scale * f64::from(v.re)));
            let samples = received(&signal, 200.0, 25.0, &mut noise);
            let told = tell(&samples, RATE).map(|told| told.modulation);
            assert_eq!(told, Some(modulation), "{rms_hz} Hz");
        }
    }

    #[test]
    fn a_hum_and_a_weak_carrier_are_no_voice() {
        let mut noise = Noise(88_172_645_463_325_252);
        // A computer's spur, as heard at 124.987 MHz: tones that never
        // change, on its level or on its frequency.
        let hum = |n: usize| {
            let tone = |hz: f64| (TAU * hz * n as f64 / RATE).sin();
            tone(1_081.0) + tone(1_266.0) + tone(1_768.0)
        };
        let count = RATE as usize;
        let level: Vec<Iq> = (0..count)
            .map(|n| Iq::new(1.0 + 0.15 * hum(n) as f32, 0.0))
            .collect();
        let frequency = turned((0..count).map(|n| 300.0 * hum(n)));
        let bare = turned((0..count).map(|_| 0.0));
        // The receiver's gain going down in the middle of the second, and a
        // radio's key pressed there.
        let step = |to: f32| -> Vec<Iq> {
            let level = |n: usize| if n < count / 2 { to } else { 1.0 };
            (0..count).map(|n| Iq::new(level(n), 0.0)).collect()
        };
        for (signal, snr_db) in [
            (level, 25.0),
            (frequency, 25.0),
            (bare, 7.0),
            (step(3.0), 25.0),
            (step(0.0), 25.0),
        ] {
            for _ in 0..4 {
                let samples = received(&signal, 200.0, snr_db, &mut noise);
                let told = tell(&samples, RATE).map(|told| told.modulation);
                assert!(
                    matches!(told, None | Some(Modulation::Carrier)),
                    "{told:?} at {snr_db} dB"
                );
            }
        }
    }

    #[test]
    fn a_key_pressed_within_the_second_is_no_voice() {
        // A bare carrier from every tenth of the second on, and until it,
        // the noise before and after 15 dB up as the gain is.
        let mut noise = Noise(88_172_645_463_325_252);
        let count = RATE as usize;
        for tenth in 1..10 {
            for keyed_first in [true, false] {
                let samples: Vec<Iq> = (0..count)
                    .map(|n| match (n * 10 < tenth * count) == keyed_first {
                        true => Iq::new(1.0, 0.0) + noise.next() * 0.003,
                        false => noise.next() * 0.02,
                    })
                    .collect();
                let told = tell(&samples, RATE).map(|told| told.modulation);
                assert!(
                    matches!(told, None | Some(Modulation::Carrier)),
                    "{told:?}: {tenth} tenths, keyed first: {keyed_first}"
                );
            }
        }
    }

    #[test]
    fn a_spur_as_wide_as_a_voice_is_no_sideband() {
        // Noise 1 to 2 kHz over its middle, as a power supply's: as told
        // at 445.453 MHz.
        let mut noise = Noise(88_172_645_463_325_252);
        for _ in 0..5 {
            let lines: Vec<(f64, f64)> = (0..60)
                .map(|n| (600.0 + 20.0 * f64::from(n), TAU * noise.uniform()))
                .collect();
            let signal: Vec<Iq> = (0..RATE as usize)
                .map(|n| {
                    let t = n as f64 / RATE;
                    (lines.iter())
                        .map(|(hz, phase)| {
                            let weight = if *hz < 1_000.0 { 1.0 } else { 0.4 };
                            Iq::from_polar(weight, ((TAU * hz * t + phase) % TAU) as f32)
                        })
                        .sum()
                })
                .collect();
            let told = tell(&received(&signal, 0.0, 20.0, &mut noise), RATE);
            let told = told.map(|told| told.modulation);
            assert!(
                !matches!(told, Some(Modulation::Usb | Modulation::Lsb)),
                "{told:?}"
            );
        }
    }

    #[test]
    fn noise_and_a_moment_of_signal_are_nothing() {
        let mut noise = Noise(362_436_069);
        let samples: Vec<Iq> = (0..24_000).map(|_| noise.next()).collect();
        assert_eq!(tell(&samples, RATE), None);
        assert_eq!(tell(&[], RATE), None);
        assert_eq!(tell(&[Iq::new(0.0, 0.0); 24_000], RATE), None);
        let short = turned((0..12_000).map(|_| 0.0));
        assert_eq!(tell(&short, RATE), None);
    }

    /// How often each modulation is told for what: of the voice here, or of
    /// the 16-bit 24 kS/s raw sound of the file `SDR_SPEECH` names (a Mac:
    /// `say -o x.wav --data-format=LEI16@24000 "…"`, its header is let be),
    /// then of the recordings of the directory `SDR_RECORDINGS` names, one
    /// signal a file of 32-bit pairs at 24 kS/s, with noise put in.
    #[test]
    #[ignore = "a measurement, not a check"]
    fn table_of_what_is_told() {
        let mut noise = Noise(88_172_645_463_325_252);
        let speech = std::env::var("SDR_SPEECH").ok().map(|path| {
            let bytes = std::fs::read(path).expect("SDR_SPEECH");
            let (pairs, _) = bytes[44..].as_chunks::<2>();
            analytic(
                pairs
                    .iter()
                    .map(|pair| f32::from(i16::from_le_bytes(*pair)) / 32768.0),
            )
        });
        let tries = 40;
        for snr_db in [8.0, 12.0, 20.0, 30.0] {
            for modulation in ALL {
                let told = (0..tries).map(|_| {
                    let voice = match &speech {
                        Some(speech) => {
                            let from = noise.uniform() * (speech.len() - 24_000) as f64;
                            speech[from as usize..][..24_000].to_vec()
                        }
                        None => voice(1.0, &mut noise),
                    };
                    let signal = made(modulation, &voice, &mut noise);
                    let offset_hz = 2_000.0 * noise.uniform() - 1_000.0;
                    tell(&received(&signal, offset_hz, snr_db, &mut noise), RATE)
                });
                print_told(&format!("{snr_db} dB {modulation:?}"), told.collect());
            }
        }
        let Ok(recordings) = std::env::var("SDR_RECORDINGS") else {
            return;
        };
        let mut paths: Vec<_> = (std::fs::read_dir(recordings).expect("SDR_RECORDINGS"))
            .filter_map(|entry| Some(entry.ok()?.path()))
            .collect();
        paths.sort();
        for path in paths {
            let bytes = std::fs::read(&path).expect("a recording");
            let (pairs, _) = bytes.as_chunks::<8>();
            let samples: Vec<Iq> = (pairs.iter())
                .map(|&[a, b, c, d, e, f, g, h]| {
                    Iq::new(
                        f32::from_le_bytes([a, b, c, d]),
                        f32::from_le_bytes([e, f, g, h]),
                    )
                })
                .collect();
            for snr_db in [12.0, 25.0] {
                let told = (samples.windows(24_000).step_by(6_000))
                    .map(|part| tell(&received(part, 0.0, snr_db, &mut noise), RATE));
                let name = path.file_name().map(|name| name.display().to_string());
                print_told(&format!("{snr_db} dB {name:?}"), told.collect());
            }
        }
    }

    fn print_told(of: &str, told: Vec<Option<Told>>) {
        let mut counts: Vec<(String, usize)> = Vec::new();
        for told in &told {
            let name = told.map_or("-".into(), |told| format!("{:?}", told.modulation));
            match counts.iter_mut().find(|(of, _)| *of == name) {
                Some((_, count)) => *count += 1,
                None => counts.push((name, 1)),
            }
        }
        counts.sort_by_key(|(_, count)| std::cmp::Reverse(*count));
        let shares = counts.iter().map(|(name, count)| {
            let share = 100 * count / told.len().max(1);
            format!("{name} {share}%")
        });
        println!("{of:>24}: {}", shares.collect::<Vec<_>>().join(", "));
    }

    /// The analytic signal of a sound, 300 to 2 800 Hz of it, its peaks at 1.
    fn analytic(sound: impl Iterator<Item = f32>) -> Vec<Iq> {
        let mut spectrum: Vec<Iq> = sound.map(|value| Iq::new(value, 0.0)).collect();
        let count = spectrum.len();
        let mut planner = FftPlanner::new();
        planner.plan_fft_forward(count).process(&mut spectrum);
        for (index, value) in spectrum.iter_mut().enumerate() {
            let hz = index as f64 * RATE / count as f64;
            if !(300.0..2_800.0).contains(&hz) {
                *value = Iq::new(0.0, 0.0);
            }
        }
        planner.plan_fft_inverse(count).process(&mut spectrum);
        let peak = spectrum
            .iter()
            .fold(0.0f32, |peak, value| peak.max(value.norm()));
        spectrum.iter().map(|value| value / peak).collect()
    }
}
