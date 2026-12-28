//! A sweep: a range wider than the receiver's band, measured a piece at
//! a time — tuned to one piece after another, each heard for a moment —
//! and the whole range again and again (the plan's section 12).

use std::time::{Duration, Instant};

use sdr_core::{Hop, Iq, SourceInfo, SpectrumFrame};
use sdr_dsp::{Analyzer, AnalyzerConfig};

use crate::pipeline::{DETECTOR_FRAMES_PER_SECOND, FFT_SIZE};

/// The share of the receiver's band a piece takes: its edges roll off.
pub const USABLE: f64 = 0.8;

/// Let go after a retune: the tuner's loop settles.
pub const SETTLE: Duration = Duration::from_millis(5);

/// Frames a piece is measured for: 10 ms each, as the detector's, so a
/// short burst is not averaged away.
pub const FRAMES: usize = 5;

pub struct Sweep {
    centers: Vec<f64>,
    /// The piece being measured.
    index: usize,
    pass: u64,
    /// Samples still to let go before measuring.
    settle: u64,
    settle_samples: u64,
    analyzer: Analyzer,
    /// This piece's frames so far: their strongest and their sum, per
    /// bin, linear power.
    max: Vec<f32>,
    sum: Vec<f32>,
    frames: usize,
}

impl Sweep {
    /// A sweep of `low_hz..high_hz` with a receiver of `sample_rate`; it
    /// begins at the lowest piece, where the caller tunes first.
    pub fn new(low_hz: f64, high_hz: f64, sample_rate: u32) -> Self {
        let step = USABLE * f64::from(sample_rate);
        let hops = (((high_hz - low_hz) / step).ceil() as usize).max(1);
        let centers = (0..hops)
            .map(|hop| low_hz + step * (hop as f64 + 0.5))
            .collect();
        let config = AnalyzerConfig::for_rate(sample_rate, FFT_SIZE, DETECTOR_FRAMES_PER_SECOND);
        let settle_samples = (SETTLE.as_secs_f64() * f64::from(sample_rate)).round() as u64;
        Sweep {
            centers,
            index: 0,
            pass: 0,
            settle: settle_samples,
            settle_samples,
            analyzer: Analyzer::new(config),
            max: vec![0.0; FFT_SIZE],
            sum: vec![0.0; FFT_SIZE],
            frames: 0,
        }
    }

    /// Where the receiver is to be tuned now.
    pub fn center(&self) -> f64 {
        self.centers[self.index]
    }

    pub fn hops(&self) -> usize {
        self.centers.len()
    }

    /// Takes samples received at `center`, the last of them at stream
    /// time `end`. When they finish a piece, it is returned and the sweep
    /// moves on: the caller tunes to the new `center`, and the rest of
    /// these samples, of the old piece, are let go.
    pub fn push(&mut self, mut samples: &[Iq], info: &SourceInfo, end: Duration) -> Option<Hop> {
        let settling = (self.settle as usize).min(samples.len());
        self.settle -= settling as u64;
        samples = &samples[settling..];
        let (max, sum, frames) = (&mut self.max, &mut self.sum, &mut self.frames);
        let mut done = false;
        // A frame at a time: once a piece has its frames, what follows is
        // not looked at.
        let block = FFT_SIZE;
        while !done && !samples.is_empty() {
            let take = block.min(samples.len());
            self.analyzer.push(&samples[..take], info, |frame| {
                add_frame(&frame, max, sum);
                *frames += 1;
                done |= *frames == FRAMES;
            });
            samples = &samples[take..];
        }
        if !done {
            return None;
        }
        let hop = self.hop(info, end);
        self.next();
        Some(hop)
    }

    fn hop(&self, info: &SourceInfo, end: Duration) -> Hop {
        let rate = f64::from(info.sample_rate);
        let bin_hz = rate / FFT_SIZE as f64;
        let half = USABLE * rate / 2.0;
        // The bins whose centres lie in the usable middle.
        let first = ((FFT_SIZE as f64 / 2.0) - half / bin_hz).ceil() as usize;
        let last = ((FFT_SIZE as f64 / 2.0) + half / bin_hz).floor() as usize;
        let db = |power: f32| 10.0 * (power + 1e-20).log10();
        let mut max_db: Vec<f32> = self.max[first..=last].iter().map(|&p| db(p)).collect();
        let mut mean_db: Vec<f32> = (self.sum[first..=last].iter())
            .map(|&p| db(p / self.frames as f32))
            .collect();
        // The receiver's spike: a few bins on the centre, as
        // `Event::is_spike_of` has it.
        let spike = (rate / 1000.0 / bin_hz).ceil() as usize;
        let middle = FFT_SIZE / 2 - first;
        for levels in [&mut max_db, &mut mean_db] {
            fill(levels, middle.saturating_sub(spike), middle + spike);
        }
        let floor_db = median(&mut mean_db);
        Hop {
            pass: self.pass,
            index: self.index,
            hops: self.centers.len(),
            low_hz: info.center_hz + (first as f64 - FFT_SIZE as f64 / 2.0) * bin_hz,
            high_hz: info.center_hz + (last as f64 - FFT_SIZE as f64 / 2.0) * bin_hz,
            max_db,
            floor_db,
            time: end,
        }
    }

    /// On to the next piece, the first after the last.
    fn next(&mut self) {
        self.index += 1;
        if self.index == self.centers.len() {
            self.index = 0;
            self.pass += 1;
        }
        self.settle = self.settle_samples;
        self.analyzer.skip(0);
        self.max.fill(0.0);
        self.sum.fill(0.0);
        self.frames = 0;
    }
}

/// The stream's time while it sweeps, in samples: those read, or the
/// clock's when it is ahead. A retune takes an RTL-SDR some 75 ms in which
/// no samples come (measured on the device: 135 ms a piece, 62 of them
/// samples), and the stream's time after the sweep — the wall clock of
/// the events found then — must not lose them.
pub struct SweepClock {
    began: Instant,
    /// The stream's samples when the sweep began.
    at: u64,
    rate: f64,
}

impl SweepClock {
    pub fn new(samples: u64, sample_rate: u32, now: Instant) -> Self {
        SweepClock {
            began: now,
            at: samples,
            rate: f64::from(sample_rate),
        }
    }

    /// The stream's samples as of `now`, `read` having been read.
    pub fn samples(&self, read: u64, now: Instant) -> u64 {
        let elapsed = now.saturating_duration_since(self.began).as_secs_f64();
        read.max(self.at + (elapsed * self.rate) as u64)
    }
}

fn add_frame(frame: &SpectrumFrame, max: &mut [f32], sum: &mut [f32]) {
    for ((max, sum), db) in max.iter_mut().zip(sum.iter_mut()).zip(&frame.power_db) {
        let power = 10f32.powf(db / 10.0);
        *max = max.max(power);
        *sum += power;
    }
}

/// Bins `from..=to` replaced by a line between the bins either side.
fn fill(levels: &mut [f32], from: usize, to: usize) {
    let to = to.min(levels.len() - 1);
    let (Some(&before), Some(&after)) = (
        from.checked_sub(1).and_then(|bin| levels.get(bin)),
        levels.get(to + 1),
    ) else {
        return;
    };
    let span = (to + 2 - from) as f32;
    for (step, level) in levels[from..=to].iter_mut().enumerate() {
        *level = before + (after - before) * (step + 1) as f32 / span;
    }
}

fn median(levels: &mut [f32]) -> f32 {
    levels.sort_by(f32::total_cmp);
    levels[levels.len() / 2]
}

#[cfg(test)]
mod tests {
    use super::*;
    use sdr_core::Source;
    use sdr_core::generator::{Generator, GeneratorConfig, Tone};

    const RATE: u32 = 2_400_000;

    fn generator(tones: Vec<Tone>) -> Generator {
        Generator::new(GeneratorConfig {
            sample_rate: RATE,
            center_hz: 430e6,
            noise_dbfs: Some(-60.0),
            tones,
            codes: vec![],
            fm: vec![],
            baseband: vec![],
            seed: 7,
        })
    }

    fn tone(freq_hz: f64, level_dbfs: f32) -> Tone {
        Tone {
            freq_hz,
            level_dbfs,
            gate: None,
        }
    }

    /// Sweeps as the reader does — read, push, tune when a piece is done —
    /// until `count` pieces are measured.
    fn hops(sweep: &mut Sweep, source: &mut Generator, count: usize) -> Vec<Hop> {
        let mut buf = vec![Iq::new(0.0, 0.0); 16 * 1024];
        let mut samples = 0u64;
        let mut out = Vec::new();
        source.tune(sweep.center()).unwrap();
        while out.len() < count {
            let n = source.read(&mut buf).unwrap();
            samples += n as u64;
            let end = Duration::from_secs_f64(samples as f64 / f64::from(RATE));
            if let Some(hop) = sweep.push(&buf[..n], &source.info(), end) {
                out.push(hop);
                source.tune(sweep.center()).unwrap();
            }
        }
        out
    }

    #[test]
    fn the_stream_s_time_follows_the_clock_when_samples_do_not_come() {
        let began = Instant::now();
        let clock = SweepClock::new(1_000, 1_000, began);
        // Five seconds on, three of samples read: the clock's.
        assert_eq!(clock.samples(3_000, began + Duration::from_secs(5)), 6_000);
        // Read faster than the clock (a recording, unpaced): the samples'.
        assert_eq!(clock.samples(9_000, began + Duration::from_secs(5)), 9_000);
    }

    #[test]
    fn the_range_is_cut_into_pieces_of_the_usable_band() {
        let sweep = Sweep::new(430e6, 440e6, RATE);
        // 1.92 MHz each: six pieces, the last beyond the range.
        assert_eq!(sweep.hops(), 6);
        assert_eq!(sweep.center(), 430.96e6);
        // Narrower than a piece: one.
        assert_eq!(Sweep::new(433.05e6, 434.79e6, RATE).hops(), 1);
    }

    #[test]
    fn each_piece_shows_its_signals_at_their_level_over_its_floor() {
        let mut sweep = Sweep::new(430e6, 440e6, RATE);
        let mut source = generator(vec![tone(433.92e6, -20.0), tone(438.0e6, -30.0)]);
        let got = hops(&mut sweep, &mut source, 7);
        let indices: Vec<(u64, usize)> = got.iter().map(|hop| (hop.pass, hop.index)).collect();
        assert_eq!(
            indices,
            [(0, 0), (0, 1), (0, 2), (0, 3), (0, 4), (0, 5), (1, 0)]
        );
        let peak = |hop: &Hop| {
            let (bin, db) = (hop.max_db.iter().enumerate())
                .max_by(|a, b| a.1.total_cmp(b.1))
                .unwrap();
            let bin_hz = (hop.high_hz - hop.low_hz) / (hop.max_db.len() - 1) as f64;
            (hop.low_hz + bin as f64 * bin_hz, *db)
        };
        // 433.92 MHz is in the third piece (433.84–435.76), 438 in the
        // fifth.
        let (hz, db) = peak(&got[2]);
        assert!((hz - 433.92e6).abs() < 1_200.0, "{hz}");
        assert!((db + 20.0).abs() < 1.5, "{db}");
        let (hz, db) = peak(&got[4]);
        assert!((hz - 438.0e6).abs() < 1_200.0, "{hz}");
        assert!((db + 30.0).abs() < 1.5, "{db}");
        for hop in &got {
            assert!((hop.high_hz - hop.low_hz - 1.92e6).abs() < 2_400.0);
            // White noise of -60 dBFS over 2048 bins, a Hann window's 1.5
            // bins of noise each: -91.3 dBFS a bin.
            assert!((hop.floor_db + 91.3).abs() < 0.5, "{}", hop.floor_db);
        }
        // The pieces abut: each begins where the one before ended.
        for pair in got[..6].windows(2) {
            assert!((pair[1].low_hz - pair[0].high_hz).abs() < 2_400.0);
        }
    }

    #[test]
    fn the_receivers_spike_on_a_piece_s_centre_is_filled_from_beside_it() {
        let mut sweep = Sweep::new(430e6, 440e6, RATE);
        // Exactly on the first piece's centre, as an RTL-SDR's own is.
        let mut source = generator(vec![tone(430.96e6, -30.0)]);
        let got = hops(&mut sweep, &mut source, 1);
        let strongest = got[0].max_db.iter().copied().fold(f32::MIN, f32::max);
        assert!(strongest < -80.0, "{strongest}");
    }

    #[test]
    fn a_piece_is_measured_after_the_tuner_settles_for_its_frames() {
        let mut sweep = Sweep::new(430e6, 440e6, RATE);
        let info = generator(Vec::new()).info();
        let settle = (SETTLE.as_secs_f64() * f64::from(RATE)) as usize;
        let frame = AnalyzerConfig::for_rate(RATE, FFT_SIZE, DETECTOR_FRAMES_PER_SECOND);
        let needed = settle + FRAMES * frame.average * FFT_SIZE;
        let samples = vec![Iq::new(0.0, 0.0); needed - 1];
        assert_eq!(sweep.push(&samples, &info, Duration::ZERO), None);
        let hop = sweep.push(&[Iq::new(0.0, 0.0); 100], &info, Duration::from_secs(1));
        assert_eq!(
            hop.map(|hop| (hop.index, hop.time)),
            Some((0, Duration::from_secs(1)))
        );
        // The next piece lets the tuner settle again.
        assert_eq!(sweep.center(), 432.88e6);
        assert_eq!(
            sweep.push(&vec![Iq::new(0.0, 0.0); settle], &info, Duration::ZERO),
            None
        );
    }
}
