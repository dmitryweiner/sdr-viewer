//! What the channels carry, told of a second of each: the reader cuts
//! the samples out of its ring, the worker narrows them to each channel
//! and judges.

use std::ops::Range;
use std::time::Duration;

use sdr_core::file::SampleFormat;
use sdr_core::{Iq, IqRing, SourceInfo, SpectrumFrame};
use sdr_dsp::ddc::Downconverter;
use sdr_dsp::modulation::{Modulation, Told, tell};
use sdr_dsp::{Analyzer, AnalyzerConfig};
use sdr_tui::kind::{Answer, Question};

use crate::pipeline::FFT_SIZE;

/// A channel is narrowed to this rate at least, as to be listened to.
const RATE: f64 = 24_000.0;

/// The channel of a voice: what is judged of a signal.
const CHANNEL_HZ: f64 = 12_500.0;

/// Of a wider signal's power, the least part one such channel must hold
/// for it to be a voice's, with a strong signal's skirts, and not a wide
/// one, of which 12.5 kHz may look like anything.
const HELD: f32 = 0.8;

/// With this part of the samples at full scale the receiver is overloaded:
/// the strongest signal's harmonics are all over the band, and the third
/// speaks as it does (16 dB below a handheld radio in the same room).
const OVERLOADED: f32 = 0.001;

/// Spectra a signal is looked at by, spread over its second.
const SPECTRA: usize = 64;

/// A line this near the band's middle is the receiver's own spike: a
/// station is that near only when it was tuned to within a few hertz.
const SPIKE_HZ: f64 = 5.0;

/// Samples narrowed at a time.
const CHUNK: usize = 16 * 1024;

/// The samples all the questions are about, and the questions.
#[derive(Debug, Clone, PartialEq)]
pub struct Seconds {
    pub samples: Vec<[u8; 2]>,
    /// The number of the first of them in the stream.
    pub first_sample: u64,
    /// The source as it received them.
    pub source: SourceInfo,
    pub questions: Vec<Question>,
}

/// The samples of the stream between two moments.
fn range(from: Duration, to: Duration, source: &SourceInfo) -> Range<u64> {
    let sample =
        |time: Duration| (time.as_secs_f64() * f64::from(source.sample_rate)).round() as u64;
    sample(from)..sample(to)
}

/// Cuts what the questions are about out of the ring, in one piece; none
/// when nothing of it is held.
pub fn cut(ring: &IqRing, source: SourceInfo, questions: &[Question]) -> Option<Seconds> {
    let from = questions.iter().map(|question| question.from).min()?;
    let to = questions.iter().map(|question| question.to).max()?;
    let (asked, held) = (range(from, to, &source), ring.held());
    let part = asked.start.max(held.start)..asked.end.min(held.end);
    (part.start < part.end).then(|| Seconds {
        samples: ring.copy(part.clone()),
        first_sample: part.start,
        source,
        questions: questions.to_vec(),
    })
}

/// The answers when there are no samples to tell anything of.
pub fn untold(questions: &[Question]) -> Vec<Answer> {
    let untold = |&question| Answer {
        question,
        told: None,
    };
    questions.iter().map(untold).collect()
}

/// Judges each question's second of the samples.
pub fn answers(seconds: &Seconds) -> Vec<Answer> {
    let answer = |&question| Answer {
        question,
        told: judge(seconds, &question),
    };
    seconds.questions.iter().map(answer).collect()
}

fn judge(seconds: &Seconds, question: &Question) -> Option<Told> {
    let source = &seconds.source;
    let asked = range(question.from, question.to, source);
    let place = |number: u64| {
        let place = number.saturating_sub(seconds.first_sample) as usize;
        place.min(seconds.samples.len())
    };
    let samples = &seconds.samples[place(asked.start)..place(asked.end)];
    let full = |sample: &&[u8; 2]| sample.iter().any(|&part| part == 0 || part == 255);
    let clipped = samples.iter().filter(full).count() as f32;
    let overloaded = clipped > OVERLOADED * samples.len() as f32;
    let hz = if overloaded || question.width_hz > CHANNEL_HZ {
        let spectrum = spectrum(samples, source)?;
        if overloaded && !is_strongest(&spectrum, question) {
            return None;
        }
        middle_of_power(&spectrum, question)?
    } else {
        question.hz
    };
    let offset_hz = hz - source.center_hz;
    let mut narrow = Downconverter::to_rate(source.sample_rate, offset_hz, RATE);
    let mut channel = Vec::new();
    let mut block = vec![Iq::new(0.0, 0.0); CHUNK];
    for bytes in samples.chunks(CHUNK) {
        let block = &mut block[..bytes.len()];
        SampleFormat::Cu8.decode(bytes.as_flattened(), block);
        narrow.push(block, &mut channel);
    }
    let told = tell(&channel, narrow.output_rate())?;
    let lined = matches!(
        told.modulation,
        Modulation::Carrier | Modulation::Am | Modulation::Ook | Modulation::Morse
    );
    if lined && (hz + told.offset_hz - source.center_hz).abs() < SPIKE_HZ {
        return None;
    }
    Some(Told {
        offset_hz: told.offset_hz + hz - question.hz,
        ..told
    })
}

/// The band's mean spectrum over these samples, of some of them.
fn spectrum(samples: &[[u8; 2]], source: &SourceInfo) -> Option<SpectrumFrame> {
    let blocks = (samples.len() / FFT_SIZE).min(SPECTRA);
    let apart = samples.len().checked_div(blocks)?;
    let mut analyzer = Analyzer::new(AnalyzerConfig {
        fft_size: FFT_SIZE,
        average: blocks,
    });
    let mut block = vec![Iq::new(0.0, 0.0); FFT_SIZE];
    let mut spectrum = None;
    for bytes in samples.chunks(apart).take(blocks) {
        SampleFormat::Cu8.decode(bytes[..FFT_SIZE].as_flattened(), &mut block);
        analyzer.push(&block, source, |frame| spectrum = Some(frame));
    }
    spectrum
}

/// Whether the band's strongest bin is the signal's asked about.
fn is_strongest(spectrum: &SpectrumFrame, question: &Question) -> bool {
    let strongest = (0..spectrum.power_db.len())
        .max_by(|&a, &b| spectrum.power_db[a].total_cmp(&spectrum.power_db[b]));
    let half = question.width_hz.max(CHANNEL_HZ) / 2.0;
    strongest.is_some_and(|bin| (spectrum.bin_hz(bin) - question.hz).abs() <= half)
}

/// Where in the signal asked about the channel with nearly all its power
/// is, and in it the middle of that power; none when no channel has it.
fn middle_of_power(spectrum: &SpectrumFrame, question: &Question) -> Option<f64> {
    let half = question.width_hz.max(CHANNEL_HZ) / 2.0;
    let power: Vec<(f64, f32)> = (0..FFT_SIZE)
        .map(|bin| (spectrum.bin_hz(bin), spectrum.power_db[bin]))
        .filter(|(hz, _)| (hz - question.hz).abs() <= half)
        .map(|(hz, db)| (hz, 10f32.powf(db / 10.0)))
        .collect();
    let bin_hz = f64::from(spectrum.sample_rate) / FFT_SIZE as f64;
    let bins = ((CHANNEL_HZ / bin_hz).round() as usize).clamp(1, power.len().max(1));
    let sum = |bins: &[(f64, f32)]| bins.iter().map(|(_, power)| power).sum::<f32>();
    let channel = (power.windows(bins)).max_by(|a, b| sum(a).total_cmp(&sum(b)))?;
    let held = sum(channel);
    let moment: f64 = (channel.iter())
        .map(|(hz, power)| hz * f64::from(*power))
        .sum();
    (held >= HELD * sum(&power)).then(|| moment / f64::from(held))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f64::consts::TAU;

    const RATE: u32 = 240_000;

    fn source() -> SourceInfo {
        SourceInfo {
            sample_rate: RATE,
            center_hz: 144.3e6,
            description: "test".into(),
        }
    }

    fn question(hz: f64, from_ms: u64, to_ms: u64) -> Question {
        Question {
            hz,
            width_hz: 10e3,
            from: Duration::from_millis(from_ms),
            to: Duration::from_millis(to_ms),
        }
    }

    /// Two seconds of an AM station 40 kHz up, and of one keyed between
    /// two frequencies 50 kHz down, a kilohertz off where it is asked.
    fn ring() -> IqRing {
        let mut noise = 1u32;
        let mut random = || {
            noise = noise.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            noise as f32 / u32::MAX as f32 - 0.5
        };
        let mut phase = 0.0;
        let samples: Vec<Iq> = (0..2 * RATE as usize)
            .map(|n| {
                let t = n as f64 / f64::from(RATE);
                let sound = 0.4 * (TAU * 430.0 * t).sin() + 0.4 * (TAU * 1_100.0 * t).sin();
                let am = Iq::from_polar(
                    (0.2 * (1.0 + sound * (TAU * 1.5 * t).sin().abs())) as f32,
                    (TAU * 40_000.0 * t % TAU) as f32,
                );
                let bit = (n / 200).wrapping_mul(2_654_435_761) >> 13 & 1;
                phase +=
                    TAU * (-49_000.0 + if bit == 1 { 2_400.0 } else { -2_400.0 }) / f64::from(RATE);
                let fsk = Iq::from_polar(0.2, (phase % TAU) as f32);
                am + fsk + Iq::new(random(), random()) * 0.02
            })
            .collect();
        let mut ring = IqRing::new(samples.len());
        ring.push(&samples);
        ring
    }

    #[test]
    fn each_channel_is_told_of_its_own_second() {
        let questions = [
            question(144.34e6, 200, 1_200),
            question(144.25e6, 700, 1_700),
        ];
        let seconds = cut(&ring(), source(), &questions).unwrap();
        // One piece holds both.
        assert_eq!(seconds.first_sample, 48_000);
        assert_eq!(seconds.samples.len(), 360_000);
        let told: Vec<Answer> = answers(&seconds);
        assert_eq!(told[0].question, questions[0]);
        let modulation = |answer: &Answer| answer.told.unwrap().modulation;
        assert_eq!(modulation(&told[0]), Modulation::Am);
        assert_eq!(modulation(&told[1]), Modulation::Fsk);
        let off = told[1].told.unwrap().offset_hz;
        assert!((off - 1_000.0).abs() < 300.0, "{off}");
    }

    #[test]
    fn a_strong_signals_skirts_are_let_go_and_a_wide_signal_is_not_told() {
        // Seen 60 kHz wide, its middle 15 kHz off.
        let skirts = Question {
            width_hz: 60e3,
            ..question(144.355e6, 200, 1_200)
        };
        let told = |question| answers(&cut(&ring(), source(), &[question]).unwrap())[0].told;
        let am = told(skirts).unwrap();
        assert_eq!(am.modulation, Modulation::Am);
        assert!((am.offset_hz + 15_000.0).abs() < 100.0, "{am:?}");
        // Both stations and all between: no channel has most of it.
        let wide = Question {
            width_hz: 110e3,
            ..question(144.295e6, 200, 1_200)
        };
        assert_eq!(told(wide), None);
    }

    #[test]
    fn of_an_overloaded_receiver_only_the_strongest_signal_is_told() {
        // A voice's FM far over full scale, seen at three times its offset
        // too, on the other side.
        let samples: Vec<Iq> = (0..RATE as usize + 4_800)
            .map(|n| {
                let t = n as f64 / f64::from(RATE);
                let syllable = (TAU * 2.0 * t).sin().max(0.0);
                let moved = 2_500.0 / 700.0 * syllable * (TAU * 700.0 * t).sin();
                Iq::from_polar(3.0, ((TAU * 20_000.0 * t + moved) % TAU) as f32)
            })
            .collect();
        let mut ring = IqRing::new(samples.len());
        ring.push(&samples);
        let questions = [question(144.32e6, 0, 1_000), question(144.24e6, 0, 1_000)];
        let told = answers(&cut(&ring, source(), &questions).unwrap());
        assert_eq!(told[0].told.unwrap().modulation, Modulation::Fm);
        assert_eq!(told[1].told, None);
    }

    /// What is told of every second of a `cu8` recording of 2.4 MS/s at one
    /// frequency, a tenth apart: `SDR_RECORDING=FILE,CENTRE,HZ`, in MHz. A
    /// letter each: F a voice's FM, A AM, U and L the sidebands, M Morse, c a
    /// carrier, d data, a point nothing.
    #[test]
    #[ignore = "a look at a recording, not a check"]
    fn seconds_of_a_recording() {
        let asked = std::env::var("SDR_RECORDING").expect("SDR_RECORDING");
        let parts: Vec<&str> = asked.split(',').collect();
        let hz = |at: usize| parts[at].parse::<f64>().expect("MHz") * 1e6;
        let source = SourceInfo {
            sample_rate: 2_400_000,
            center_hz: hz(1),
            description: String::new(),
        };
        let bytes = std::fs::read(parts[0]).expect("the recording");
        let (samples, _) = bytes.as_chunks::<2>();
        for tenth in 0..(samples.len() / 240_000).saturating_sub(9) {
            let from = tenth * 240_000;
            let second = Seconds {
                samples: samples[from..from + 2_400_000].to_vec(),
                first_sample: from as u64,
                source: source.clone(),
                questions: vec![question(
                    hz(2),
                    tenth as u64 * 100,
                    tenth as u64 * 100 + 1_000,
                )],
            };
            let told = answers(&second)[0].told.map(|told| told.modulation);
            if tenth % 50 == 0 {
                print!("\n{:>4} s ", tenth / 10);
            }
            print!(
                "{}",
                match told {
                    Some(Modulation::Fm) => 'F',
                    Some(Modulation::Am) => 'A',
                    Some(Modulation::Usb) => 'U',
                    Some(Modulation::Lsb) => 'L',
                    Some(Modulation::Morse) => 'M',
                    Some(Modulation::Carrier) => 'c',
                    Some(Modulation::Fsk | Modulation::Ook) => 'd',
                    None => '.',
                }
            );
        }
        println!();
    }

    #[test]
    fn a_line_on_the_bands_middle_is_the_receivers() {
        let seconds = cut(&ring(), source(), &[question(144.341e6, 200, 1_200)]).unwrap();
        let am = answers(&seconds)[0].told.map(|told| told.modulation);
        assert_eq!(am, Some(Modulation::Am));
        // The same, were the receiver tuned to it.
        let mut on_it = seconds;
        for (n, sample) in on_it.samples.iter_mut().enumerate() {
            let turn = -TAU * 40_000.0 * n as f64 / f64::from(RATE) % TAU;
            let part = |byte: u8| (f32::from(byte) - 127.5) / 127.5;
            let turned =
                Iq::new(part(sample[0]), part(sample[1])) * Iq::from_polar(1.0, turn as f32);
            *sample = [turned.re, turned.im].map(|part| (part * 127.5 + 127.5).round() as u8);
        }
        on_it.questions = vec![question(144.301e6, 200, 1_200)];
        assert_eq!(answers(&on_it)[0].told, None);
    }

    #[test]
    fn what_is_not_held_is_not_told() {
        let mut ring = ring();
        // Of the second asked about only half is held yet: not enough.
        let late = [question(144.34e6, 1_500, 2_500)];
        let seconds = cut(&ring, source(), &late).unwrap();
        assert_eq!(answers(&seconds), untold(&late));
        assert_eq!(
            cut(&ring, source(), &[question(144.34e6, 2_500, 3_500)]),
            None
        );
        // A retune: it was another band.
        ring.clear();
        assert_eq!(
            cut(&ring, source(), &[question(144.34e6, 200, 1_200)]),
            None
        );
        assert_eq!(cut(&ring, source(), &[]), None);
    }
}
