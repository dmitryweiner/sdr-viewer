//! From samples to everything made of them: one pass of FFTs feeds the
//! event detector with fast frames and the screen with their averages.

use sdr_core::{Iq, SourceInfo, SpectrumFrame};
use sdr_detect::{
    Alert, Alerts, Density, DensityConfig, DensityMap, Detector, DetectorConfig, Event, Levels,
    Rule, Squelch,
};
use sdr_dsp::{Analyzer, AnalyzerConfig, FrameAverager};

/// Bins per spectrum frame: ~1.2 kHz each at 2.4 MS/s, and more than twice
/// the columns of the widest terminal we design for.
pub const FFT_SIZE: usize = 2048;

/// Spectrum frames per second for the screen: one waterfall row each, and
/// as often as a terminal is worth redrawing.
pub const FRAMES_PER_SECOND: f64 = 10.0;

/// Frames per second for the detector: a 10 ms burst fills a frame instead
/// of reading 10 dB low in a screen frame.
pub const DETECTOR_FRAMES_PER_SECOND: f64 = 100.0;

#[derive(Debug, PartialEq)]
pub enum Output {
    /// A frame for the screen, and what the detector held its last part
    /// against.
    Frame(SpectrumFrame, Levels),
    /// An event that has ended.
    Event(Event),
    /// How often each frequency was at each level, as of the frame just
    /// given; only while it is watched.
    Density(DensityMap),
    /// An event going on has met a rule, in the frame just taken in.
    Alert(Alert),
}

pub struct Pipeline {
    analyzer: Analyzer,
    averager: FrameAverager,
    detector: Detector,
    /// Gathered from every detector frame, watched or not: the screen
    /// that shows it opens on what happened before.
    density: Density,
    density_watched: bool,
    /// The events going on are held against the rules with every
    /// detector frame, so an alert comes the moment a rule is met.
    alerts: Alerts,
    /// The channel listened to holds its sound by the detector's frames.
    squelch: Option<Squelch>,
}

impl Pipeline {
    pub fn new(sample_rate: u32) -> Self {
        let fast = AnalyzerConfig::for_rate(sample_rate, FFT_SIZE, DETECTOR_FRAMES_PER_SECOND);
        let slow = AnalyzerConfig::for_rate(sample_rate, FFT_SIZE, FRAMES_PER_SECOND);
        // A whole number of detector frames to a screen frame.
        let group = (slow.average as f64 / fast.average as f64).round().max(1.0) as usize;
        Pipeline {
            analyzer: Analyzer::new(fast),
            averager: FrameAverager::new(group),
            detector: Detector::new(DetectorConfig::default()),
            density: Density::new(DensityConfig::default()),
            density_watched: false,
            alerts: Alerts::default(),
            squelch: None,
        }
    }

    /// Holds the detector's frames against the channel `low..=high`
    /// listened to, from the next frame on; with none, nothing holds the
    /// sound.
    pub fn listen(&mut self, band: Option<(f64, f64)>) {
        if self.squelch.as_ref().map(Squelch::band) != band {
            self.squelch = band.map(|(low_hz, high_hz)| Squelch::new(low_hz, high_hz));
        }
    }

    /// Whether the sound of the channel listened to is on: always without
    /// a squelch.
    pub fn squelch_open(&self) -> bool {
        self.squelch.as_ref().is_none_or(Squelch::is_open)
    }

    /// Holds the events against `rule` too, from the next frame on.
    pub fn add_rule(&mut self, rule: Rule) {
        self.alerts.add(rule);
    }

    /// Lets go of the rules of `band`'s band.
    pub fn remove_rules(&mut self, band: &Rule) {
        self.alerts.remove(band);
    }

    /// The rules of `band`'s band record as it does, or not, from their
    /// next alerts on.
    pub fn set_record(&mut self, band: &Rule) {
        self.alerts.set_record(band);
    }

    /// Whether the density goes out with every screen frame.
    pub fn watch_density(&mut self, watched: bool) {
        self.density_watched = watched;
    }

    /// Starts the density afresh.
    pub fn reset_density(&mut self) {
        self.density.reset();
    }

    pub fn push(&mut self, samples: &[Iq], info: &SourceInfo, mut out: impl FnMut(Output)) {
        let Pipeline {
            analyzer,
            averager,
            detector,
            density,
            density_watched,
            alerts,
            squelch,
        } = self;
        analyzer.push(samples, info, |frame| {
            detector.push(&frame, |event| out(Output::Event(event)));
            if let Some(squelch) = squelch {
                squelch.push(&frame, detector);
            }
            if !alerts.rules().is_empty() {
                let open = detector.open_numbered();
                alerts.check(&open, |alert| out(Output::Alert(alert)));
            }
            density.push(&frame);
            if let Some(frame) = averager.push(&frame) {
                out(Output::Frame(frame, detector.levels()));
                if *density_watched {
                    out(Output::Density(density.map().clone()));
                }
            }
        });
    }

    /// The stream went on elsewhere for `count` samples — a sweep: the
    /// frames after them are at their time in the stream, and none is
    /// made of samples from both sides. The events going on are the
    /// caller's to end first (`finish`).
    pub fn skip(&mut self, count: u64) {
        self.analyzer.skip(count);
        self.averager.clear();
    }

    /// Ends the events still going on and returns them: reading is over.
    pub fn finish(&mut self) -> Vec<Event> {
        let mut events = Vec::new();
        self.detector.finish(|event| events.push(event));
        events
    }

    /// The events still going on, as far as they have got.
    pub fn open_events(&self) -> Vec<Event> {
        self.detector.open()
    }

    /// Whether the detector's event of this number is still going on.
    pub fn is_on(&self, number: u64) -> bool {
        self.detector.is_open(number)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sdr_core::Source;
    use sdr_core::generator::{Generator, GeneratorConfig};
    use std::time::Duration;

    #[test]
    fn after_a_skip_the_frames_are_at_their_time_in_the_stream() {
        let mut generator = Generator::new(GeneratorConfig::demo());
        let info = generator.info();
        let mut pipeline = Pipeline::new(info.sample_rate);
        let mut buf = vec![Iq::new(0.0, 0.0); 300_000];
        generator.read(&mut buf).unwrap();
        let mut times = Vec::new();
        let mut frame_times = |output| {
            if let Output::Frame(frame, _) = output {
                times.push(frame.time);
            }
        };
        pipeline.push(&buf, &info, &mut frame_times);
        // A second elsewhere.
        pipeline.skip(2_400_000);
        pipeline.push(&buf, &info, &mut frame_times);
        // One screen frame each side: 245 760 samples to a screen frame;
        // the second begins after the first's leftover and the second.
        let after = Duration::from_secs_f64((300_000.0 + 2_400_000.0) / 2_400_000.0);
        assert_eq!(times.len(), 2);
        assert_eq!(times[0], Duration::ZERO);
        assert_eq!(times[1], after);
    }

    #[test]
    fn the_squelch_is_open_while_the_channel_listened_to_has_a_signal() {
        let mut generator = Generator::new(GeneratorConfig::demo());
        let info = generator.info();
        let mut pipeline = Pipeline::new(info.sample_rate);
        // Without a channel nothing holds the sound.
        assert!(pipeline.squelch_open());
        // The demo's burst at 434.2 MHz is on for its first 0.3 s.
        pipeline.listen(Some((434.2e6 - 6_250.0, 434.2e6 + 6_250.0)));
        let mut beside = Pipeline::new(info.sample_rate);
        beside.listen(Some((434.25e6 - 6_250.0, 434.25e6 + 6_250.0)));
        let mut buf = vec![Iq::new(0.0, 0.0); 24_000];
        let mut open = Vec::new();
        for _ in 0..70 {
            generator.read(&mut buf).unwrap();
            pipeline.push(&buf, &info, |_| {});
            beside.push(&buf, &info, |_| {});
            open.push(pipeline.squelch_open());
            assert!(!beside.squelch_open());
        }
        // Each read is 10 ms: closed until the first frame, open through
        // the burst and the hang after it, then closed.
        assert!(!open[0]);
        assert!(open[2..50].iter().all(|&open| open), "{open:?}");
        assert!(open[58..].iter().all(|&open| !open), "{open:?}");
        pipeline.listen(None);
        assert!(pipeline.squelch_open());
    }

    #[test]
    fn the_demo_scene_gives_screen_frames_ended_events_and_an_open_one() {
        let mut generator = Generator::new(GeneratorConfig::demo());
        let info = generator.info();
        let mut pipeline = Pipeline::new(info.sample_rate);
        let mut frames = Vec::new();
        let mut floors = Vec::new();
        let mut events = Vec::new();
        let mut buf = vec![Iq::new(0.0, 0.0); 2_400_000];
        generator.read(&mut buf).unwrap();
        pipeline.push(&buf, &info, |output| match output {
            Output::Frame(frame, levels) => {
                frames.push(frame);
                floors.push(levels);
            }
            Output::Event(event) => events.push(event),
            Output::Density(_) => panic!("nobody watches the density"),
            Output::Alert(alert) => panic!("there are no rules: {alert:?}"),
        });
        // Every screen frame comes with the detector's floor under it:
        // where the band is quiet, the frame's own level.
        assert_eq!(floors.len(), frames.len());
        for (frame, levels) in frames.iter().zip(&floors) {
            assert_eq!(levels.floor_db.len(), FFT_SIZE);
            assert_eq!(levels.threshold_db, 8.0);
            let quiet = &frame.power_db[80..120];
            let mean = quiet.iter().sum::<f32>() / quiet.len() as f32;
            assert!((levels.floor_db[100] - mean).abs() < 1.0, "{mean}");
        }
        // 12 FFTs to a detector frame, 10 of those to a screen frame:
        // 102.4 ms.
        assert_eq!(frames.len(), 9);
        assert_eq!(frames[1].time, Duration::from_secs_f64(0.1024));
        assert_eq!(frames[0].power_db.len(), FFT_SIZE);
        // The burst of the first 0.3 s has ended, the carrier goes on.
        assert_eq!(events.len(), 1, "{events:?}");
        assert!((events[0].peak_hz - 434.2e6).abs() < 1_200.0);
        let open = pipeline.open_events();
        assert_eq!(open.len(), 1, "{open:?}");
        assert!((open[0].peak_hz - 433.5e6).abs() < 1_200.0);
        assert_eq!(pipeline.finish(), open);
        assert!(pipeline.open_events().is_empty());
    }

    /// Everything the pipeline finds in `testdata/lpd433.cu8`, the events
    /// still on at its end included, in the order they began.
    fn events_of_the_reference_recording() -> Vec<Event> {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../testdata/lpd433.cu8");
        let bytes = std::fs::read(path).unwrap();
        let mut samples = vec![Iq::new(0.0, 0.0); bytes.len() / 2];
        sdr_core::file::SampleFormat::Cu8.decode(&bytes, &mut samples);
        let info = SourceInfo {
            sample_rate: 2_400_000,
            center_hz: 433.92e6,
            description: "lpd433.cu8".into(),
        };
        let mut pipeline = Pipeline::new(info.sample_rate);
        let mut events = Vec::new();
        pipeline.push(&samples, &info, |output| {
            if let Output::Event(event) = output {
                events.push(event);
            }
        });
        events.append(&mut pipeline.finish());
        events.sort_by_key(|event| event.start);
        events
    }

    #[test]
    fn the_reference_recording_gives_the_bursts_that_are_in_it() {
        let events = events_of_the_reference_recording();
        assert_eq!(events.len(), 24, "{events:#?}");
        let at = |hz: f64, start_ms: f64| {
            let found = events.iter().find(|event| {
                (event.center_hz() - hz).abs() < 3_000.0
                    && (event.start.as_secs_f64() * 1e3 - start_ms).abs() < 1.0
            });
            found.unwrap_or_else(|| panic!("nothing at {hz} from {start_ms} ms: {events:#?}"))
        };
        // The strongest burst: six detector frames from the fifth.
        let strongest = at(434.225e6, 51.2);
        assert_eq!(strongest.duration, Duration::from_micros(61_440));
        assert!(
            (strongest.width_hz() - 14_062.5).abs() < 1.0,
            "{strongest:?}"
        );
        assert!((strongest.peak_dbfs + 44.9).abs() < 0.2, "{strongest:?}");
        assert!(
            (strongest.above_floor_db - 25.3).abs() < 0.3,
            "{strongest:?}"
        );
        // One that begins at the very start, and one cut off by the end.
        assert_eq!(at(435.025e6, 0.0).duration, Duration::from_micros(20_480));
        let last = at(433.625e6, 133.12);
        assert_eq!(last.duration, Duration::from_micros(20_480));
        assert!((last.above_floor_db - 15.9).abs() < 0.3, "{last:?}");
        // The receiver's own spike at the centre is on all the time.
        let spike = at(433.92e6, 0.0);
        assert_eq!(spike.duration, Duration::from_micros(153_600));
    }

    #[test]
    fn the_clear_events_of_the_reference_recording_sit_on_the_lpd_grid() {
        // 433.075 MHz + n × 25 kHz; the weak one-bin events and the
        // centre spike are not channels.
        let off_grid: Vec<Event> = events_of_the_reference_recording()
            .into_iter()
            .filter(|event| event.above_floor_db >= 10.0)
            .filter(|event| (event.center_hz() - 433.92e6).abs() > 2_000.0)
            .filter(|event| {
                let channels = (event.center_hz() - 433.075e6) / 25e3;
                (channels - channels.round()).abs() * 25e3 > 3_500.0
            })
            .collect();
        assert!(off_grid.is_empty(), "{off_grid:#?}");
    }

    #[test]
    fn the_density_is_gathered_always_and_given_out_while_watched() {
        let mut generator = Generator::new(GeneratorConfig::demo());
        let info = generator.info();
        let mut pipeline = Pipeline::new(info.sample_rate);
        let mut buf = vec![Iq::new(0.0, 0.0); 1_200_000];
        generator.read(&mut buf).unwrap();
        pipeline.push(&buf, &info, |output| {
            assert!(!matches!(output, Output::Density(_)));
        });
        pipeline.watch_density(true);
        generator.read(&mut buf).unwrap();
        let (mut frames, mut maps) = (0, Vec::new());
        pipeline.push(&buf, &info, |output| match output {
            Output::Frame(..) => frames += 1,
            Output::Density(map) => maps.push(map),
            Output::Event(_) | Output::Alert(_) => {}
        });
        assert_eq!(maps.len(), frames);
        let map = maps.last().unwrap();
        assert_eq!(map.bins, FFT_SIZE);
        // The carrier at 433.5 MHz, -30 dBFS, was there all of the second;
        // the burst at 434.2 MHz, -25 dBFS, for 0.3 s of it — and the
        // first half second, not watched, is remembered too.
        let bin = |hz: f64| (1024.0 + (hz - 433.92e6) / 2.4e6 * FFT_SIZE as f64).round() as usize;
        let carrier = map.above(bin(433.5e6), -35.0);
        assert!(carrier > 0.99, "{carrier}");
        let burst = map.above(bin(434.2e6), -30.0);
        assert!((burst - 0.3).abs() < 0.02, "{burst}");
        assert!(map.above(bin(434.0e6), -60.0) < 0.001);
        pipeline.reset_density();
        generator.read(&mut buf[..240_000]).unwrap();
        pipeline.push(&buf[..240_000], &info, |output| {
            if let Output::Density(map) = output {
                maps.push(map);
            }
        });
        // The burst is off now, and what it left is forgotten.
        assert_eq!(maps.last().unwrap().above(bin(434.2e6), -30.0), 0.0);
    }

    #[test]
    fn a_rule_gives_its_alert_in_the_frame_an_event_meets_it() {
        let mut generator = Generator::new(GeneratorConfig::demo());
        let info = generator.info();
        let mut pipeline = Pipeline::new(info.sample_rate);
        let rule = |name: &str, center_hz: f64, min_ms: u64| Rule {
            name: name.into(),
            low_hz: center_hz - 10e3,
            high_hz: center_hz + 10e3,
            min_duration: Duration::from_millis(min_ms),
            min_above_db: 20.0,
            record: false,
        };
        for rule in [
            rule("carrier", 433.5e6, 500),
            rule("burst", 434.2e6, 100),
            rule("nothing there", 434.0e6, 0),
            // The burst is on for 0.3 s.
            rule("longer than the burst", 434.2e6, 400),
        ] {
            pipeline.add_rule(rule);
        }
        let mut alerts = Vec::new();
        let mut buf = vec![Iq::new(0.0, 0.0); 2_400_000];
        generator.read(&mut buf).unwrap();
        pipeline.push(&buf, &info, |output| {
            if let Output::Alert(alert) = output {
                alerts.push((alert.rule.clone(), alert.time().as_secs_f64()));
            }
        });
        // With the end of the detector's frame that met the rule: 10.24 ms each.
        assert_eq!(alerts.len(), 2, "{alerts:?}");
        assert_eq!(alerts[0].0, "burst");
        assert!((0.1..0.1 + 0.0103).contains(&alerts[0].1), "{alerts:?}");
        assert_eq!(alerts[1].0, "carrier");
        assert!((0.5..0.5 + 0.0103).contains(&alerts[1].1), "{alerts:?}");
    }

    #[test]
    fn a_slow_source_still_gets_about_ten_screen_frames_a_second() {
        // 49 FFTs a second: each is a detector frame, 5 make a screen frame.
        let info = SourceInfo {
            sample_rate: 100_000,
            center_hz: 1e6,
            description: "test".into(),
        };
        let mut pipeline = Pipeline::new(info.sample_rate);
        let mut frames = 0;
        let silence = vec![Iq::new(0.0, 0.0); 300_000];
        pipeline.push(&silence, &info, |output| {
            if matches!(output, Output::Frame(..)) {
                frames += 1;
            }
        });
        assert_eq!(frames, 300_000 / (FFT_SIZE * 5));
    }
}
