//! RDS: what broadcast stations send beside their programme — their
//! identification (PI), name, programme type and RadioText — on 57 kHz
//! of their MPX, read by redsea. While the band is in the FM broadcast
//! band the bridge goes round its stations (`Tour`): a spectrum of the
//! band shows where they are, and each is heard in turn — narrowed to
//! 171 kS/s, FM-demodulated, its MPX written to a redsea of its own —
//! until what it sends is read (`Visit`). A visit is one message, told
//! when it says something new or a minute after its station's last
//! (`Told`); it has no place in the samples: it is of when it ended.

use std::collections::HashMap;
use std::time::Duration;

use serde_json::{Map, Value};

use sdr_core::{Iq, SourceInfo, SpectrumFrame};
use sdr_dsp::analyzer::{Analyzer, AnalyzerConfig};

use crate::bridge::Decoder;
use crate::{Device, Message, rtl433};

/// The program, found on the `PATH`.
pub const PROGRAM: &str = "redsea";

/// The model its messages are of.
pub const MODEL: &str = "RDS";

/// The FM broadcast band.
const LOW_HZ: f64 = 87.5e6;
const HIGH_HZ: f64 = 108e6;

/// redsea's own rate: at another it resamples, and on the air it read
/// 76 groups of a station at 240 kS/s where it read 306 at this one.
pub const RATE: f64 = 171_000.0;

/// The deviation that is full scale in the MPX written: a station's
/// ±75 kHz, and room over it.
pub const DEVIATION_HZ: f32 = 100_000.0;

/// Stations are looked for on this raster, each the mean power within
/// `HALF_WIDTH_HZ` of a point — an FM carrier's power, whatever its
/// programme: in a pause a station shrinks to its carrier — that stands
/// `ABOVE_DB` over the band's median, the strongest within `APART_HZ`;
/// then its middle is where its power is, within `HALF_WIDTH_HZ`, on
/// the raster: a carrier alone is in two points' windows. On the air a
/// station 7.6 dB over the median was read whole.
const RASTER_HZ: f64 = 50e3;
const HALF_WIDTH_HZ: f64 = 50e3;
const APART_HZ: f64 = 100e3;
const ABOVE_DB: f32 = 6.0;

/// Of the rate, the share either side of the band's middle heard well.
const HEARD: f64 = 0.4;

/// The bins around the middle left out of a station's power: the
/// receiver's spike.
const SPIKE_BINS: usize = 2;

/// The spectrum the stations are found in: 64 blocks of 2048, 55 ms at
/// 2.4 MS/s.
const FFT_SIZE: usize = 2048;
const BLOCKS: usize = 64;

/// A band without stations is looked at again after this long.
const AGAIN_S: f64 = 5.0;

/// A visit ends at the latest after `LONGEST_S`; after `SILENT_S` with
/// nothing read; after `NO_TEXT_S` with the name read and no RadioText
/// begun; and as soon as both are read. On the air (2026-12-04) the
/// name came within 1.8 s of redsea's first group, the RadioText within
/// 7.5 s, once 9.5; a weak station's first group within 2.5 s five
/// times of six, within 4 s always.
const LONGEST_S: f64 = 12.0;
const SILENT_S: f64 = 4.0;
const NO_TEXT_S: f64 = 3.0;

/// A station's visits that say nothing new are told this long apart.
pub const AGAIN_AFTER: Duration = Duration::from_secs(60);

/// Whether a band is in the FM broadcast band, at a rate that holds a
/// station.
pub fn hears(center_hz: f64, rate: u32) -> bool {
    (LOW_HZ..=HIGH_HZ).contains(&center_hz) && f64::from(rate) >= RATE
}

/// How many of the band's samples make one of the MPX's: 14 at 2.4 MS/s,
/// 171.4 kS/s.
pub fn decimation(rate: u32) -> usize {
    ((f64::from(rate) / RATE) as usize).max(1)
}

/// Its arguments: MPX at `rate` from its standard input, and the name
/// and the text before they are whole (`partial_ps`), as the visit may
/// end first.
pub fn args(rate: f64) -> Vec<String> {
    vec!["-r".into(), rate.round().to_string(), "-p".into()]
}

/// A station's frequency as its channel: "101.3", "101.25" (MHz).
pub fn channel(freq_hz: f64) -> String {
    let tenths = freq_hz / 1e5;
    if (tenths - tenths.round()).abs() < 1e-6 {
        format!("{:.1}", freq_hz / 1e6)
    } else {
        format!("{:.2}", freq_hz / 1e6)
    }
}

/// The stations of a spectrum, the lowest first.
pub fn stations(frame: &SpectrumFrame) -> Vec<f64> {
    let bins = frame.power_db.len();
    let middle = bins / 2;
    let bin_hz = f64::from(frame.sample_rate) / bins as f64;
    let mut sorted = frame.power_db.clone();
    sorted.sort_by(f32::total_cmp);
    let floor = sorted[bins / 2];
    let half = (HALF_WIDTH_HZ / bin_hz).round() as usize;
    let linear = |bin: usize| 10f64.powf(f64::from(frame.power_db[bin]) / 10.0);
    let window = |at: usize| {
        let near = at.saturating_sub(half)..(at + half + 1).min(bins);
        near.filter(|bin| bin.abs_diff(middle) > SPIKE_BINS)
    };
    let power = |at: usize| {
        let (sum, count) =
            window(at).fold((0.0, 0), |(sum, count), bin| (sum + linear(bin), count + 1));
        (10.0 * (sum / f64::from(count.max(1))).log10()) as f32 - floor
    };
    let bin_of = |hz: f64| {
        let offset = ((hz - frame.center_hz) / bin_hz).round() as i64;
        (middle as i64 + offset) as usize
    };
    let centred = |hz: f64| {
        let (moment, sum) = window(bin_of(hz)).fold((0.0, 0.0), |(moment, sum), bin| {
            (moment + bin as f64 * linear(bin), sum + linear(bin))
        });
        let at_hz = frame.center_hz + (moment / sum - middle as f64) * bin_hz;
        (at_hz / RASTER_HZ).round() * RASTER_HZ
    };
    let reach = HEARD * f64::from(frame.sample_rate) - 2.0 * HALF_WIDTH_HZ;
    let first = ((frame.center_hz - reach) / RASTER_HZ).ceil() as i64;
    let last = ((frame.center_hz + reach) / RASTER_HZ).floor() as i64;
    let levels: Vec<(f64, f32)> = (first..=last)
        .map(|point| {
            let hz = point as f64 * RASTER_HZ;
            (hz, power(bin_of(hz)))
        })
        .collect();
    let strongest = |&(hz, level): &(f64, f32)| {
        levels.iter().all(|&(other, other_level)| {
            let near = other != hz && (other - hz).abs() <= APART_HZ + 1.0;
            !near || other_level < level || (other_level == level && other > hz)
        })
    };
    let mut found: Vec<f64> = levels
        .iter()
        .filter(|&&(_, level)| level >= ABOVE_DB)
        .filter(|station| strongest(station))
        .map(|&(hz, _)| centred(hz))
        .collect();
    found.dedup();
    found
}

/// What a visit has read so far.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Heard {
    /// Groups read whole.
    pub groups: u32,
    /// The name whole.
    pub name: bool,
    /// A RadioText group seen, and the text whole.
    pub text_begun: bool,
    pub text: bool,
}

impl Heard {
    /// Whether a visit that has heard its station for `heard_s` is over.
    pub fn done(&self, heard_s: f64) -> bool {
        heard_s >= LONGEST_S
            || (self.groups == 0 && heard_s >= SILENT_S)
            || (self.name && self.text)
            || (self.name && !self.text_begun && heard_s >= NO_TEXT_S)
    }
}

/// How the bridge goes round a band's stations: the band's spectrum
/// first, then each station it shows, each for its visit; then the
/// spectrum again.
#[derive(Default)]
pub struct Tour {
    band: Option<(f64, u32)>,
    /// While the spectrum is gathered.
    analyzer: Option<Analyzer>,
    stations: Vec<f64>,
    /// The station heard, by its place in `stations`, and the stream's
    /// number of the first sample it was given.
    visit: Option<(usize, u64)>,
    /// A band without stations is looked at again from this sample on.
    again_from: u64,
}

impl Tour {
    /// Takes the next piece of the band `info`, the first of its samples
    /// the stream's number `first`, while the visit going on has read
    /// `heard`: the station the piece is for, if one.
    pub fn push(
        &mut self,
        samples: &[Iq],
        first: u64,
        info: &SourceInfo,
        heard: Heard,
    ) -> Option<f64> {
        let band = (info.center_hz, info.sample_rate);
        if self.band != Some(band) {
            *self = Tour {
                band: Some(band),
                ..Tour::default()
            };
        }
        let rate = f64::from(info.sample_rate);
        if let Some((at, since)) = self.visit {
            let heard_s = first.saturating_sub(since) as f64 / rate;
            if !heard.done(heard_s) {
                return Some(self.stations[at]);
            }
            if at + 1 < self.stations.len() {
                self.visit = Some((at + 1, first));
                return Some(self.stations[at + 1]);
            }
            self.visit = None;
            self.stations.clear();
        }
        if first < self.again_from {
            return None;
        }
        let analyzer = self.analyzer.get_or_insert_with(|| {
            Analyzer::new(AnalyzerConfig {
                fft_size: FFT_SIZE,
                average: BLOCKS,
            })
        });
        let mut found = None;
        analyzer.push(samples, info, |frame| found = Some(stations(&frame)));
        let found = found?;
        self.analyzer = None;
        let next = first + samples.len() as u64;
        if found.is_empty() {
            self.again_from = next + (AGAIN_S * rate) as u64;
            return None;
        }
        // From the next piece on: this one was looked at.
        self.stations = found;
        self.visit = Some((0, next));
        None
    }

    /// The stations of the round going on.
    pub fn stations(&self) -> &[f64] {
        &self.stations
    }
}

/// What a visit has read of redsea's lines: one a group, JSON.
#[derive(Debug, Clone, Default)]
pub struct Visit {
    heard: Heard,
    pi: Option<String>,
    name: Option<String>,
    partial_name: Option<String>,
    prog_type: Option<String>,
    text: Option<String>,
    partial_text: Option<String>,
}

impl Visit {
    pub fn read(&mut self, line: &str) {
        let Ok(Value::Object(group)) = serde_json::from_str::<Value>(line) else {
            return;
        };
        let said = |name: &str| {
            let value = group.get(name).and_then(Value::as_str)?.trim();
            (!value.is_empty()).then(|| value.to_string())
        };
        // A line of a block A alone has the PI and no group.
        let Some(kind) = said("group") else {
            return;
        };
        self.heard.groups += 1;
        self.heard.text_begun |= kind.starts_with('2');
        if let Some(pi) = said("pi") {
            self.pi = Some(pi.trim_start_matches("0x").to_string());
        }
        let keep = |kept: &mut Option<String>, name: &str| {
            if let Some(value) = said(name) {
                *kept = Some(value);
            }
        };
        keep(&mut self.name, "ps");
        keep(&mut self.partial_name, "partial_ps");
        keep(&mut self.prog_type, "prog_type");
        keep(&mut self.text, "radiotext");
        keep(&mut self.partial_text, "partial_radiotext");
        self.heard.name = self.name.is_some();
        self.heard.text = self.text.is_some();
    }

    pub fn heard(&self) -> Heard {
        self.heard
    }

    /// The visit to the station at `freq_hz` as a message, once a group
    /// was read: its PI, its name and type, its RadioText — each whole,
    /// or as far as it came (a text with "…").
    pub fn message(&self, freq_hz: f64) -> Option<Message> {
        let pi = self.pi.as_ref()?;
        let name = self.name.as_ref().or(self.partial_name.as_ref());
        let text = (self.text.clone())
            .or_else(|| (self.partial_text.as_ref()).map(|text| format!("{text}…")));
        let mut said = Map::new();
        said.insert("model".into(), Value::from(MODEL));
        said.insert("channel".into(), Value::from(channel(freq_hz)));
        said.insert("id".into(), Value::from(pi.as_str()));
        let told = [
            ("ps", name.cloned()),
            ("prog_type", self.prog_type.clone()),
            ("radiotext", text),
        ];
        for (field, value) in told {
            if let Some(value) = value {
                said.insert(field.into(), Value::from(value));
            }
        }
        said.insert("freq".into(), Value::from(freq_hz / 1e6));
        rtl433::parse(&Value::Object(said).to_string()).map(|(_, message)| Message {
            decoder: Decoder::Rds,
            ..message
        })
    }
}

/// What each station's told visits said, and when the last was: a
/// visit is told when it says something new, a minute after its
/// station's last, or as its station's first.
#[derive(Debug, Default)]
pub struct Told {
    stations: HashMap<Device, (Vec<(String, String)>, Duration)>,
}

impl Told {
    /// Whether `message` is told; it is kept if it is. A value that came
    /// in part ("…") is no news.
    pub fn news(&mut self, message: &Message) -> bool {
        let whole = message
            .fields
            .iter()
            .filter(|(_, value)| !value.ends_with('…'));
        let (said, at) = self
            .stations
            .entry(message.device.clone())
            .or_insert_with(|| (Vec::new(), message.start));
        let first = said.is_empty();
        let new = whole.clone().any(|field| !said.contains(field));
        if !(first || new || message.start >= *at + AGAIN_AFTER) {
            return false;
        }
        for (name, value) in whole {
            match said.iter_mut().find(|(kept, _)| kept == name) {
                Some((_, kept)) => kept.clone_from(value),
                None => said.push((name.clone(), value.clone())),
            }
        }
        *at = message.start;
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sdr_core::Source;
    use sdr_core::file::SampleFormat;
    use sdr_core::generator::{Generator, GeneratorConfig};

    const RATE_2M4: u32 = 2_400_000;

    fn field<'a>(message: &'a Message, name: &str) -> Option<&'a str> {
        let found = message.fields.iter().find(|(field, _)| field == name);
        found.map(|(_, value)| value.as_str())
    }

    /// The stations of the first 55 ms of `samples`.
    fn found(samples: &[Iq], info: &SourceInfo) -> Vec<f64> {
        let mut analyzer = Analyzer::new(AnalyzerConfig {
            fft_size: FFT_SIZE,
            average: BLOCKS,
        });
        let mut found = Vec::new();
        analyzer.push(samples, info, |frame| found = stations(&frame));
        found
    }

    #[test]
    fn the_fm_broadcast_band_is_heard_at_redsea_s_rate() {
        assert!(hears(101e6, RATE_2M4));
        assert!(hears(87.6e6, RATE_2M4));
        assert!(!hears(108.5e6, RATE_2M4));
        assert!(!hears(101e6, 150_000));
        assert_eq!(decimation(RATE_2M4), 14);
        assert_eq!(decimation(2_048_000), 11);
        assert_eq!(args(2.4e6 / 14.0), ["-r", "171429", "-p"]);
        assert_eq!(channel(101.3e6), "101.3");
        assert_eq!(channel(101.25e6), "101.25");
        assert_eq!(channel(100e6), "100.0");
    }

    #[test]
    fn the_generator_s_two_stations_are_found() {
        let mut generator = Generator::new(GeneratorConfig::demo());
        generator.tune(100e6).unwrap();
        let mut samples = vec![Iq::new(0.0, 0.0); FFT_SIZE * BLOCKS];
        generator.read(&mut samples).unwrap();
        assert_eq!(found(&samples, &generator.info()), [99.6e6, 100.4e6]);
    }

    #[test]
    fn the_stations_of_the_air_are_found_quiet_ones_too() {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../testdata/fm101.cu8");
        let bytes = std::fs::read(path).unwrap();
        let mut samples = vec![Iq::new(0.0, 0.0); bytes.len() / 2];
        SampleFormat::Cu8.decode(&bytes, &mut samples);
        let info = SourceInfo {
            sample_rate: RATE_2M4,
            center_hz: 101e6,
            description: "fm101.cu8".into(),
        };
        let mhz: Vec<f64> = found(&samples, &info).iter().map(|hz| hz / 1e6).collect();
        assert_eq!(mhz, [100.3, 100.5, 100.7, 101.0, 101.3, 101.5, 101.8]);
    }

    #[test]
    fn a_quiet_station_is_where_its_carrier_is() {
        use sdr_core::generator::Tone;
        // Classical music in a pause: the carrier alone, a little off
        // the raster, 100 kHz under the band's middle.
        for (carrier_hz, expected) in [(98.5e6, 98.5e6), (98.51e6, 98.5e6), (98.488e6, 98.5e6)] {
            let mut generator = Generator::new(GeneratorConfig {
                center_hz: 98.6e6,
                tones: vec![Tone {
                    freq_hz: carrier_hz,
                    level_dbfs: -20.0,
                    gate: None,
                }],
                codes: vec![],
                fm: vec![],
                baseband: vec![],
                ..GeneratorConfig::demo()
            });
            let mut samples = vec![Iq::new(0.0, 0.0); FFT_SIZE * BLOCKS];
            generator.read(&mut samples).unwrap();
            assert_eq!(
                found(&samples, &generator.info()),
                [expected],
                "{carrier_hz}"
            );
        }
    }

    /// Pieces of a band at 100 MHz with the generator's two stations,
    /// handed to a tour while its visits read `heard`: the station each
    /// piece was for.
    fn toured(pieces: usize, heard: impl Fn(Option<f64>, f64) -> Heard) -> Vec<Option<f64>> {
        let mut generator = Generator::new(GeneratorConfig::demo());
        generator.tune(100e6).unwrap();
        let info = generator.info();
        let mut tour = Tour::default();
        let mut buf = vec![Iq::new(0.0, 0.0); 24_000];
        let (mut first, mut was, mut since) = (0u64, None, 0u64);
        (0..pieces)
            .map(|_| {
                let n = generator.read(&mut buf).unwrap();
                let heard_s = (first - since) as f64 / f64::from(RATE_2M4);
                let station = tour.push(&buf[..n], first, &info, heard(was, heard_s));
                if station != was {
                    since = first;
                }
                was = station;
                first += n as u64;
                station
            })
            .collect()
    }

    /// When each station was first given a piece, seconds, and which.
    fn visits(stations: &[Option<f64>]) -> Vec<(f64, Option<f64>)> {
        let mut changes = Vec::new();
        for (at, station) in stations.iter().enumerate() {
            if at == 0 || stations[at - 1] != *station {
                changes.push((at as f64 / 100.0, *station));
            }
        }
        changes
    }

    #[test]
    fn a_tour_looks_then_hears_each_station_until_its_visit_is_over() {
        // Nothing read: each station for 4 s, then the band again.
        let silent = toured(900, |_, _| Heard::default());
        assert_eq!(
            visits(&silent),
            [
                (0.0, None),
                (0.06, Some(99.6e6)),
                (4.06, Some(100.4e6)),
                (8.06, None),
                (8.12, Some(99.6e6)),
            ]
        );
        // The name and the text read at once: the next straight after.
        let quick = toured(30, |station, heard_s| match station {
            Some(_) => Heard {
                groups: 1,
                name: true,
                text_begun: true,
                text: heard_s > 0.05,
            },
            None => Heard::default(),
        });
        let changes: Vec<f64> = visits(&quick).iter().map(|(at, _)| *at).collect();
        assert_eq!(changes, [0.0, 0.06, 0.12, 0.18, 0.24]);
        // The name and no text: 3 s.
        let name = toured(400, |station, _| match station {
            Some(_) => Heard {
                groups: 5,
                name: true,
                ..Heard::default()
            },
            None => Heard::default(),
        });
        assert_eq!(visits(&name)[2], (3.06, Some(100.4e6)));
    }

    #[test]
    fn a_visit_ends_at_the_latest_after_twelve_seconds() {
        let reading = Heard {
            groups: 50,
            name: true,
            text_begun: true,
            text: false,
        };
        assert!(!reading.done(11.99));
        assert!(reading.done(12.0));
        assert!(!Heard::default().done(3.9));
        assert!(Heard::default().done(4.0));
    }

    #[test]
    fn another_band_is_looked_at_afresh() {
        let mut tour = Tour::default();
        let mut generator = Generator::new(GeneratorConfig::demo());
        generator.tune(100e6).unwrap();
        let mut buf = vec![Iq::new(0.0, 0.0); FFT_SIZE * BLOCKS];
        let n = generator.read(&mut buf).unwrap();
        let info = generator.info();
        assert_eq!(tour.push(&buf[..n], 0, &info, Heard::default()), None);
        assert_eq!(tour.stations(), [99.6e6, 100.4e6]);
        let elsewhere = SourceInfo {
            center_hz: 104e6,
            ..info
        };
        assert_eq!(tour.push(&buf[..10], 0, &elsewhere, Heard::default()), None);
        assert!(tour.stations().is_empty());
    }

    /// As redsea 1.3.1 wrote them for stations of Haifa (2026-12-04),
    /// with `-p`.
    const REKA: [&str; 3] = [
        r#"{"pi":"0x42E7","group":"0A","tp":true,"prog_type":"Current affairs","di":{"stereo":true},"ta":false,"is_music":true,"partial_ps":"RE      "}"#,
        r#"{"pi":"0x42E7"}"#,
        r#"{"pi":"0x42E7","group":"0A","tp":true,"prog_type":"Current affairs","di":{"dynamic_pty":false},"ta":false,"is_music":true,"ps":"REKA X  "}"#,
    ];
    const GIMEL: [&str; 2] = [
        r#"{"pi":"0x42E3","group":"2A","tp":false,"prog_type":"Pop music","partial_radiotext":"Rika Zarai - Gan Has                                            "}"#,
        r#"{"pi":"0x42E3","group":"2A","tp":false,"prog_type":"Pop music","radiotext":"Rika Zarai - Gan Hashikmim"}"#,
    ];

    #[test]
    fn a_visit_reads_the_name_type_and_text() {
        let mut visit = Visit::default();
        assert_eq!(visit.message(101.3e6), None);
        visit.read(REKA[1]);
        assert_eq!(visit.heard(), Heard::default());
        visit.read(REKA[0]);
        let message = visit.message(101.3e6).unwrap();
        assert_eq!(field(&message, "ps"), Some("RE"));
        visit.read(REKA[2]);
        let heard = visit.heard();
        assert_eq!(
            (heard.groups, heard.name, heard.text_begun),
            (2, true, false)
        );
        let message = visit.message(101.3e6).unwrap();
        assert_eq!(message.device.model, "RDS");
        assert_eq!(message.decoder, Decoder::Rds);
        assert_eq!(message.device.channel.as_deref(), Some("101.3"));
        assert_eq!(message.device.id.as_deref(), Some("42E7"));
        assert_eq!(field(&message, "ps"), Some("REKA X"));
        assert_eq!(field(&message, "prog_type"), Some("Current affairs"));
        assert_eq!(field(&message, "radiotext"), None);
        assert!((message.freq_hz.unwrap() - 101.3e6).abs() < 1.0);
        assert!(!message.placed);
    }

    #[test]
    fn a_text_not_whole_is_told_as_far_as_it_came() {
        let mut visit = Visit::default();
        visit.read(GIMEL[0]);
        assert!(visit.heard().text_begun && !visit.heard().text);
        let message = visit.message(97.8e6).unwrap();
        assert_eq!(field(&message, "radiotext"), Some("Rika Zarai - Gan Has…"));
        visit.read(GIMEL[1]);
        assert!(visit.heard().text);
        let message = visit.message(97.8e6).unwrap();
        assert_eq!(
            field(&message, "radiotext"),
            Some("Rika Zarai - Gan Hashikmim")
        );
    }

    fn visit_at(lines: &[&str], start_s: u64) -> Message {
        let mut visit = Visit::default();
        lines.iter().for_each(|line| visit.read(line));
        let mut message = visit.message(97.8e6).unwrap();
        message.start = Duration::from_secs(start_s);
        message
    }

    #[test]
    fn a_visit_is_told_when_it_says_something_new_or_a_minute_on() {
        let mut told = Told::default();
        let partial = visit_at(&GIMEL[..1], 0);
        let whole = visit_at(&GIMEL, 10);
        assert!(told.news(&partial));
        assert!(told.news(&whole));
        // The same again, or less of it: not before a minute.
        assert!(!told.news(&visit_at(&GIMEL, 20)));
        assert!(!told.news(&visit_at(&GIMEL[..1], 30)));
        assert!(told.news(&visit_at(&GIMEL, 70)));
        // Another station is its own.
        let mut other = visit_at(&GIMEL, 71);
        other.device.channel = Some("98.1".into());
        assert!(told.news(&other));
    }
}
