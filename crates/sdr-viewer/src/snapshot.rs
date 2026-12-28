//! A screen without a terminal: read the start of a stream as fast as it
//! comes, print the spectrum screen (or the density) as text and list the strongest
//! signals and the detector's events. For looking at a recording from a script or over SSH.

use std::collections::BTreeMap;
use std::fmt::Write;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver};
use std::thread::JoinHandle;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use sdr_core::units::format_hz;
use sdr_core::{Iq, IqRing, Source, SourceInfo, SpectrumFrame};
use sdr_decode::Message;
use sdr_decode::bridge::{self, DecoderUpdate, Feed, Frequencies, Spawn};
use sdr_detect::{Alert, Channel, Event, Rule};
use sdr_gps::GpsUpdate;
use sdr_gps::client::{self as gps_client, Timing};
use sdr_tui::alerts::AlertsView;
use sdr_tui::channels::ChannelsView;
use sdr_tui::decoders;
use sdr_tui::kind::{Answer, Kind};
use sdr_tui::log::{decoded_in, format_duration};
use sdr_tui::panorama::{self, PanoramaView};
use sdr_tui::{App, Screen, SourceState, ui};

use crate::classify;
use crate::pipeline::{FFT_SIZE, Output, Pipeline};
use crate::sweep::{Sweep, SweepClock};

/// A peak must stand this far above the noise floor to be listed.
const MIN_ABOVE_FLOOR_DB: f32 = 10.0;
const MAX_PEAKS: usize = 8;
/// The panorama's peaks listed, and how many of its bins apart two are.
const MAX_PANORAMA_PEAKS: usize = 40;
const PANORAMA_APART: usize = 8;
const MAX_EVENTS: usize = 40;
/// Seconds of samples kept for judging the channels.
const JUDGED_S: f64 = 3.0;
const MAX_MESSAGES: usize = 40;

/// Pieces of samples between the snapshot and the decoders' bridge.
const DECODER_DEPTH: usize = 64;

/// How long from its start a snapshot waits for `gpsd`'s fix and
/// satellites: it tells them once a second.
const GPS_WAIT: Duration = Duration::from_secs(3);

pub fn run(
    mut source: impl Source,
    (width, height): (u16, u16),
    secs: f64,
    screen: Screen,
    (channels, rules): (Vec<Channel>, Vec<Rule>),
    sweep: Option<(f64, f64)>,
    (spawn, frequencies, gps): (Spawn, Frequencies, Option<String>),
) -> Result<String, String> {
    let decoders = (spawn, frequencies);
    // gpsd, when asked for, all the while the samples are read.
    let watching = gps.map(Watching::start);
    let info = source.info();
    let mut app = App::new(info.clone());
    app.screen = screen;
    if screen == Screen::Panorama {
        let range = sweep.unwrap_or_else(|| app.panorama.range());
        return panorama(source, app, (width, height), secs, range, Instant::now);
    }
    app.channels = ChannelsView::new(channels);
    app.channels.set_telling(screen == Screen::Channels);
    // No key can be pressed here to see those with nothing to hear.
    app.channels.toggle_all();
    // The strip marks the channels that have one.
    app.alerts = AlertsView::new(rules.clone(), false);
    let mut pipeline = Pipeline::new(info.sample_rate);
    pipeline.watch_density(screen == Screen::Density);
    let ruled = !rules.is_empty();
    rules.into_iter().for_each(|rule| pipeline.add_rule(rule));
    // The decoders' screen: rtl_433 decodes what is read, waited for.
    let started = SystemTime::now();
    // ADS-B whenever the decoders' screen is asked for, the others as
    // the decoders' spawn starts them, the pager on its channel.
    let mut decoding = (screen == Screen::Decoders).then(|| Decoding::start(decoders));
    let mut events = Vec::new();
    let mut alerts = Vec::new();
    let wanted = (secs * f64::from(info.sample_rate)) as u64;
    let mut buf = vec![Iq::new(0.0, 0.0); 16 * 1024];
    let mut seen = 0u64;
    let mut clipped = 0u64;
    let mut frames = 0;
    // The strip's channels are judged as they come, twice a second.
    let judges = screen == Screen::Channels;
    let mut ring = IqRing::for_seconds(if judges { JUDGED_S } else { 0.0 }, info.sample_rate);
    let mut judged = 0u64;
    let mut answers: Vec<Answer> = Vec::new();
    while seen < wanted {
        let n = source.read(&mut buf).map_err(|err| err.to_string())?;
        if n == 0 {
            break;
        }
        seen += n as u64;
        clipped += sdr_core::clip::clipped(&buf[..n]) as u64;
        if let Some(decoding) = &mut decoding {
            decoding.hand(&buf[..n], seen - n as u64, &info);
        }
        pipeline.push(&buf[..n], &info, |output| match output {
            Output::Frame(frame, levels) => {
                app.on_frame(frame, levels);
                frames += 1;
            }
            Output::Event(event) => {
                app.channels.on_events(std::slice::from_ref(&event));
                events.push(event);
            }
            Output::Density(map) => app.on_density(map),
            Output::Alert(alert) => {
                app.on_alerts(std::slice::from_ref(&alert));
                alerts.push(alert);
            }
        });
        ring.push(&buf[..n]);
        if judges && seen - judged >= u64::from(info.sample_rate / 2) {
            judged = seen;
            app.channels.set_open(&pipeline.open_events());
            let questions = app.channels.questions();
            if let Some(seconds) = classify::cut(&ring, info.clone(), &questions) {
                let told = classify::answers(&seconds);
                app.channels.on_answers(&told);
                answers.extend(told);
            }
        }
    }
    // The stream's time to the sample, not to the last frame's start.
    app.channels.set_now(Duration::from_secs_f64(
        seen as f64 / f64::from(info.sample_rate),
    ));
    app.channels.set_open(&pipeline.open_events());
    app.channels.refresh_periods();
    if screen == Screen::Periodicity {
        select_most_periodic(&mut app.channels);
    }
    app.status.state = SourceState::Ended;
    app.status.clipped = clipped as f64 / seen.max(1) as f64;
    app.status.lost = source.lost_samples();
    let decoded = decoding.map(Decoding::finish);
    // The decoders' screen's wall clock, Unix seconds.
    let mut wall = None;
    if let Some(updates) = &decoded {
        app.set_frequencies(frequencies);
        app.begin_decoding(decoders::Link::Starting);
        app.decoders
            .set_utc_offset(chrono::Local::now().offset().local_minus_utc());
        app.decoders.set_stream_start(started);
        let start_s = started.duration_since(UNIX_EPOCH).unwrap_or_default();
        let seconds = seen as f64 / f64::from(info.sample_rate);
        wall = Some((start_s.as_secs_f64() + seconds) as u64);
        app.set_wall_clock(wall.unwrap_or_default());
        updates
            .iter()
            .for_each(|update| app.on_decoder(update.clone()));
    }
    // After the clock the decoders' screen is on: the fix is of now.
    if let Some(watching) = watching {
        let now_ms = crate::mesh::unix_now_ms();
        watching.finish().into_iter().for_each(|update| {
            app.on_gps(update, now_ms);
        });
        // As the GPS's time may have put it right.
        if let Some(wall) = wall {
            app.set_wall_clock(wall);
        }
    }

    let mut text = ui::render_text(&app, width, height);
    let seconds = seen as f64 / f64::from(info.sample_rate);
    let _ = writeln!(text, "\n{frames} frames from {seconds:.1} s.");
    let _ = writeln!(
        text,
        "{:.2}% of the samples at full scale; {} lost.",
        app.status.clipped * 100.0,
        app.status.lost
    );
    let (Some(latest), Some((bottom, _))) = (app.spectrum.latest(), app.spectrum.range()) else {
        return Ok(text);
    };
    let latest = latest.clone();
    // The scale starts 2 dB under the floor.
    let floor = bottom + 2.0;
    let peaks = peaks(
        app.spectrum.max_hold(),
        floor + MIN_ABOVE_FLOOR_DB,
        FFT_SIZE / 100,
    );
    let _ = writeln!(
        text,
        "Noise floor {floor:.1} dBFS per bin. Max hold peaks above floor + 10 dB:"
    );
    if peaks.is_empty() {
        let _ = writeln!(text, "  none");
    }
    for (bin, db) in peaks.into_iter().take(MAX_PEAKS) {
        let hz = frame_hz(&latest, bin);
        let _ = writeln!(
            text,
            "  {:>13}  {db:6.1} dBFS  +{:.1} dB",
            format_hz(hz),
            db - floor
        );
    }
    let open = pipeline.open_events();
    write_events(&mut text, &events, &open);
    if ruled {
        write_alerts(&mut text, &alerts);
    }
    if judges {
        write_kinds(&mut text, &app.channels, &answers);
    }
    if let Some(updates) = &decoded {
        let all: Vec<&Event> = events.iter().chain(&open).collect();
        write_messages(&mut text, updates, &all);
    }
    Ok(text)
}

/// `gpsd`'s client for a snapshot: what it tells, kept until the end.
struct Watching {
    told: Receiver<GpsUpdate>,
    stop: Arc<AtomicBool>,
    thread: JoinHandle<()>,
    started: Instant,
}

impl Watching {
    fn start(addr: String) -> Self {
        let (tell, told) = mpsc::channel();
        let stop = Arc::new(AtomicBool::new(false));
        let thread = {
            let stop = Arc::clone(&stop);
            std::thread::spawn(move || {
                let sink = |update| tell.send(update).is_ok();
                gps_client::run(&addr, gps_client::tcp, sink, &stop, &Timing::default());
            })
        };
        Watching {
            told,
            stop,
            thread,
            started: Instant::now(),
        }
    }

    /// What `gpsd` told, after a fix and the satellites came, or
    /// `GPS_WAIT` from the start passed.
    fn finish(self) -> Vec<GpsUpdate> {
        let deadline = self.started + GPS_WAIT;
        let mut told = Vec::new();
        let (mut fix, mut sky) = (false, false);
        while !(fix && sky) {
            let left = deadline.saturating_duration_since(Instant::now());
            let Ok(update) = self.told.recv_timeout(left) else {
                break;
            };
            fix |= matches!(update, GpsUpdate::Fix(_));
            sky |= matches!(update, GpsUpdate::Sky(_));
            told.push(update);
        }
        self.stop.store(true, Ordering::Relaxed);
        drop(self.told);
        let _ = self.thread.join();
        told
    }
}

/// The decoders' bridge for a snapshot: every sample handed over.
struct Decoding {
    feed: Feed,
    thread: JoinHandle<()>,
    told: Receiver<DecoderUpdate>,
}

impl Decoding {
    /// The bridge, with the decoders `spawn` starts, and ADS-B, hearing
    /// at `frequencies`.
    fn start((spawn, frequencies): (Spawn, Frequencies)) -> Self {
        let (feed, inlet) = bridge::channel(DECODER_DEPTH, frequencies);
        let (tell, told) = mpsc::channel();
        let thread = std::thread::spawn(move || {
            bridge::run(inlet, spawn, move |update| {
                let _ = tell.send(update);
            });
        });
        Decoding { feed, thread, told }
    }

    fn hand(&mut self, samples: &[Iq], first: u64, info: &SourceInfo) {
        let window_hz = self.feed.window(info, None);
        self.feed.hand_waiting(samples, first, info, window_hz);
    }

    /// What it told, once the decoder has decoded all it was given.
    fn finish(self) -> Vec<DecoderUpdate> {
        drop(self.feed);
        let _ = self.thread.join();
        self.told.try_iter().collect()
    }
}

/// What `rtl_433` decoded, in the stream's time, or why it did not.
/// And the detector's event each was of, as the log marks it.
fn no_event(message: &Message) -> &'static str {
    if message.placed {
        "no event"
    } else {
        "not placed"
    }
}

fn write_messages(text: &mut String, updates: &[DecoderUpdate], events: &[&Event]) {
    let messages: Vec<&sdr_decode::Message> = updates
        .iter()
        .filter_map(|update| match update {
            DecoderUpdate::Message(message) => Some(message),
            _ => None,
        })
        .collect();
    let stopped = updates.iter().rev().find_map(|update| match update {
        DecoderUpdate::Stopped(why) => Some(why),
        _ => None,
    });
    if let Some(why) = stopped {
        let _ = writeln!(text, "rtl_433 stopped: {why}.");
    }
    let _ = writeln!(
        text,
        "Decoded {} message{}.",
        messages.len(),
        if messages.len() == 1 { "" } else { "s" }
    );
    for message in messages.iter().take(MAX_MESSAGES) {
        let said: Vec<String> = (message.fields.iter())
            .map(|(name, value)| format!("{name} {value}"))
            .collect();
        let of = message.freq_hz.and_then(|hz| {
            let of_it = |event: &&&Event| decoded_in(event, event.start, message.start, hz);
            events.iter().find(of_it)
        });
        // A message not placed in the samples is of when it came.
        let of = of.filter(|_| message.placed);
        let of = of.map_or(no_event(message).to_string(), |event| {
            format!(
                "event {:.3} s, {}",
                event.start.as_secs_f64(),
                format_duration(event.duration)
            )
        });
        let _ = writeln!(
            text,
            "  {:>7.3} s  {:>13}  {:>9}  [{of}]  {} {}  {}",
            message.start.as_secs_f64(),
            message.freq_hz.map_or(String::new(), format_hz),
            message
                .rssi_db
                .map_or(String::new(), |db| format!("{db:.1} dB")),
            message.device.model,
            decoders::id_of(&message.device),
            said.join("  ")
        );
    }
}

/// The panorama after `secs` of sweeping `range`: the screen, then how
/// many passes and pieces it took.
fn panorama(
    mut source: impl Source,
    mut app: App,
    (width, height): (u16, u16),
    secs: f64,
    (low_hz, high_hz): (f64, f64),
    now: impl Fn() -> Instant,
) -> Result<String, String> {
    let info = source.info();
    let mut sweep = Sweep::new(low_hz, high_hz, info.sample_rate);
    source.tune(sweep.center()).map_err(|err| err.to_string())?;
    app.on_sweep(Some((low_hz, high_hz)));
    let rate = f64::from(info.sample_rate);
    let wanted = (secs * rate) as u64;
    let mut buf = vec![Iq::new(0.0, 0.0); 16 * 1024];
    let (mut seen, mut hops) = (0u64, 0usize);
    // A piece's time is the clock's when samples lag it: a receiver's
    // retunes take time in which none come.
    let clock = SweepClock::new(0, info.sample_rate, now());
    while seen < wanted {
        let n = source.read(&mut buf).map_err(|err| err.to_string())?;
        if n == 0 {
            break;
        }
        seen += n as u64;
        let at = clock.samples(seen, now());
        let end = Duration::from_secs_f64(at as f64 / rate);
        if let Some(hop) = sweep.push(&buf[..n], &source.info(), end) {
            app.on_hops(vec![hop]);
            hops += 1;
            source.tune(sweep.center()).map_err(|err| err.to_string())?;
        }
    }
    app.status.state = SourceState::Ended;
    app.status.lost = source.lost_samples();
    let mut text = ui::render_text(&app, width, height);
    let took = clock.samples(seen, now()) as f64 / rate;
    let _ = writeln!(
        text,
        "\n{hops} pieces of {} a pass: {:.1} s of samples in {took:.1} s; {} lost.",
        sweep.hops(),
        seen as f64 / rate,
        app.status.lost
    );
    write_panorama_peaks(&mut text, &app.panorama);
    Ok(text)
}

/// The panorama's peaks, strongest first: the max hold's highest bins
/// where a piece stood above its floor at least once, each with how busy
/// it was — a station always, a pager now and then.
fn write_panorama_peaks(text: &mut String, view: &PanoramaView) {
    let levels: Vec<f32> = (0..panorama::BINS)
        .map(|bin| match (view.max_hold()[bin], view.busy(bin)) {
            (Some(db), Some(busy)) if busy > 0.0 => db,
            _ => f32::NEG_INFINITY,
        })
        .collect();
    let mut listed: Vec<usize> = Vec::new();
    // A level held over neighbouring bins is one peak.
    for (bin, _) in peaks(&levels, f32::MIN, PANORAMA_APART) {
        if listed
            .iter()
            .all(|&other| other.abs_diff(bin) > PANORAMA_APART)
        {
            listed.push(bin);
        }
    }
    let _ = writeln!(
        text,
        "Max hold peaks above the floor ({} found), busy: the share of pieces above it:",
        listed.len()
    );
    for &bin in listed.iter().take(MAX_PANORAMA_PEAKS) {
        let share = (bin as f64 + 0.5) / panorama::BINS as f64;
        let _ = writeln!(
            text,
            "  {:>13}  {:6.1} dBFS  busy {:3.0}%",
            format_hz(view.hz(share)),
            levels[bin],
            view.busy(bin).unwrap_or(0.0) * 100.0
        );
    }
}

fn write_alerts(text: &mut String, alerts: &[Alert]) {
    let _ = writeln!(text, "Alerts: {}.", alerts.len());
    for alert in alerts.iter().take(MAX_EVENTS) {
        let event = &alert.event;
        let _ = writeln!(
            text,
            "  {:>7.3} s  {:>13}  +{:.1} dB  {}",
            alert.time().as_secs_f64(),
            format_hz(event.center_hz()),
            event.above_floor_db,
            alert.rule
        );
    }
    if alerts.len() > MAX_EVENTS {
        let _ = writeln!(text, "  … and {} more", alerts.len() - MAX_EVENTS);
    }
}

/// Selects the channel that repeats most surely, or the first row when
/// none does: what the periodicity screen is printed for.
fn select_most_periodic(channels: &mut ChannelsView) {
    let strength = |index: usize| channels.period(index).map_or(0.0, |period| period.strength);
    let rows = channels.band_rows();
    let indices = rows.iter().map(|row| row.index);
    // Of equals the first row, not the last.
    let best = indices
        .rev()
        .max_by(|&a, &b| strength(a).total_cmp(&strength(b)));
    if let Some(index) = best {
        channels.select(index);
    }
}

/// The detector's events in the order they began; those still going on at
/// the end have a `+` after their duration.
/// How many channels carry what, and those that were judged, with what
/// was told of each and how many times.
fn write_kinds(text: &mut String, view: &ChannelsView, answers: &[Answer]) {
    let rows = view.band_rows();
    let word = |index: usize| view.kind(index).map_or("not told", Kind::word);
    let mut counts: BTreeMap<&str, usize> = BTreeMap::new();
    for row in &rows {
        *counts.entry(word(row.index)).or_default() += 1;
    }
    let counts: Vec<String> = (counts.iter())
        .map(|(word, count)| format!("{count} {word}"))
        .collect();
    let judged: Vec<_> = rows.iter().filter(|row| view.judged(row.index)).collect();
    let _ = writeln!(
        text,
        "Channels: {}; {} judged{}",
        if counts.is_empty() {
            "none".to_string()
        } else {
            counts.join(", ")
        },
        judged.len(),
        if judged.is_empty() { "." } else { ":" }
    );
    for row in judged {
        let hear = view.heard_hz(row.index);
        let mut tally: BTreeMap<String, usize> = BTreeMap::new();
        for answer in answers {
            if row.channel.contains(answer.question.hz) {
                let told = (answer.told).map(|told| format!("{:?}", told.modulation));
                *tally.entry(told.unwrap_or("nothing".into())).or_default() += 1;
            }
        }
        let tally: Vec<String> = (tally.iter())
            .map(|(told, times)| format!("{told} ×{times}"))
            .collect();
        let _ = writeln!(
            text,
            "  {:>13}  {:<8}  {:<16}  {}",
            format_hz(row.channel.center_hz),
            word(row.index),
            hear.map_or(String::new(), |hz| format!("at {:.5} MHz", hz / 1e6)),
            tally.join(", ").to_lowercase()
        );
    }
}

fn write_events(text: &mut String, ended: &[Event], open: &[Event]) {
    let _ = writeln!(
        text,
        "Events: {} ended, {} still on at the end.",
        ended.len(),
        open.len()
    );
    let mut rows: Vec<(&Event, char)> = ended
        .iter()
        .map(|event| (event, ' '))
        .chain(open.iter().map(|event| (event, '+')))
        .collect();
    rows.sort_by_key(|(event, _)| event.start);
    if !rows.is_empty() {
        let _ = writeln!(
            text,
            "  {:>9}  {:>9}   {:>13}  {:>11}  {:>11}  above floor",
            "start", "duration", "centre", "width", "peak"
        );
    }
    for (event, mark) in rows.iter().take(MAX_EVENTS) {
        let _ = writeln!(
            text,
            "  {:>7.3} s  {:>7.3} s{mark}  {:>13}  {:>11}  {:>6.1} dBFS  +{:.1} dB",
            event.start.as_secs_f64(),
            event.duration.as_secs_f64(),
            format_hz(event.center_hz()),
            format_hz(event.width_hz()),
            event.peak_dbfs,
            event.above_floor_db
        );
    }
    if rows.len() > MAX_EVENTS {
        let _ = writeln!(text, "  … and {} more", rows.len() - MAX_EVENTS);
    }
}

fn frame_hz(frame: &SpectrumFrame, bin: usize) -> f64 {
    frame.bin_hz(bin)
}

/// Bins above `threshold` that are the strongest within `apart` bins on
/// either side, strongest first.
fn peaks(power_db: &[f32], threshold: f32, apart: usize) -> Vec<(usize, f32)> {
    let mut found: Vec<(usize, f32)> = power_db
        .iter()
        .copied()
        .enumerate()
        .filter(|&(bin, db)| {
            let from = bin.saturating_sub(apart);
            let to = (bin + apart + 1).min(power_db.len());
            db > threshold && power_db[from..to].iter().all(|&other| other <= db)
        })
        .collect();
    found.sort_by(|a, b| b.1.total_cmp(&a.1));
    found
}

#[cfg(test)]
mod tests {
    use super::*;
    use sdr_core::generator::{Generator, GeneratorConfig};

    #[test]
    fn peaks_are_local_maxima_above_the_threshold_strongest_first() {
        let mut power = vec![-90.0; 100];
        power[10] = -40.0;
        power[11] = -45.0; // the skirt of the peak at 10
        power[50] = -20.0;
        power[80] = -85.0; // below the threshold
        assert_eq!(peaks(&power, -80.0, 3), [(50, -20.0), (10, -40.0)]);
    }

    #[test]
    fn a_snapshot_s_pieces_are_timed_by_the_clock_when_samples_lag_it() {
        let generator = Generator::new(GeneratorConfig::demo());
        let mut app = App::new(generator.info());
        app.screen = Screen::Panorama;
        // Each look at the clock a tenth of a second later than the one
        // before: the clock runs ahead of the samples, as a receiver's
        // retunes make it.
        let began = Instant::now();
        let looks = std::cell::Cell::new(0u32);
        let now = || {
            looks.set(looks.get() + 1);
            began + Duration::from_millis(100) * looks.get()
        };
        let text = panorama(generator, app, (100, 30), 1.0, (430e6, 440e6), now).unwrap();
        // 1 s of samples is 147 reads of 16k: 148 looks after the
        // first, 14.8 s; the passes are timed by the clock too.
        assert!(text.contains("1.0 s of samples in 14.8 s"), "{text}");
        assert!(text.contains("5.4 s a pass"), "{text}");
    }

    #[test]
    fn a_snapshot_of_the_panorama_sweeps_its_range() {
        let generator = Generator::new(GeneratorConfig::demo());
        let screen = Screen::Panorama;
        let mut app = App::new(generator.info());
        app.screen = screen;
        // The clock stands still: the samples' time is the stream's.
        let frozen = Instant::now();
        let range = (430e6, 440e6);
        let text = panorama(generator, app, (100, 30), 3.0, range, || frozen).unwrap();
        let lines: Vec<&str> = text.lines().collect();
        // Six pieces of 55 ms and the reads' rounding: 0.4 s a pass.
        assert!(
            lines[1].starts_with(
                " amateur 70 cm · 430.000–440.000 MHz · pass 7 · 0.4 s a pass · sweeping"
            ),
            "{text}"
        );
        // The carrier at 433.5 MHz stands out of the max hold.
        assert!(lines[2].contains('█'), "{text}");
        assert!(
            text.contains("pieces of 6 a pass: 3.0 s of samples in 3.0 s; 0 lost."),
            "{text}"
        );
        // Its peaks, with how busy each was: the carrier always, the
        // burst (0.3 s every 2.04 s) now and then.
        let busy = |mhz: f64| {
            let line = text.lines().find(|line| {
                let hz = line.split_whitespace().next().and_then(|f| f.parse().ok());
                line.contains(" MHz ") && hz.is_some_and(|hz: f64| (hz - mhz).abs() < 0.005)
            });
            let line = line.unwrap_or_else(|| panic!("no peak at {mhz} MHz: {text}"));
            let share = line.split("busy").nth(1).and_then(|rest| {
                let percent = rest.trim().trim_end_matches('%');
                percent.parse::<f32>().ok()
            });
            share.unwrap_or_else(|| panic!("{line}"))
        };
        assert!(text.contains("Max hold peaks"), "{text}");
        assert_eq!(busy(433.5), 100.0);
        let burst = busy(434.2);
        assert!(burst > 0.0 && burst < 50.0, "{text}");
        // Without a range: the band around the centre.
        let generator = Generator::new(GeneratorConfig::demo());
        let text = run(
            generator,
            (100, 30),
            0.1,
            screen,
            (Vec::new(), Vec::new()),
            None,
            no_decoders(),
        )
        .unwrap();
        assert!(
            text.lines()
                .nth(1)
                .unwrap()
                .starts_with(" amateur 70 cm · 430.000–440.000 MHz"),
            "{text}"
        );
    }

    #[test]
    fn a_snapshot_of_the_demo_scene_shows_and_lists_both_signals() {
        let generator = Generator::new(GeneratorConfig::demo());
        let text = run(
            generator,
            (100, 30),
            3.0,
            Screen::Spectrum,
            (Vec::new(), Vec::new()),
            None,
            no_decoders(),
        )
        .unwrap();
        assert_eq!(text.lines().take(30).count(), 30);
        assert!(
            text.contains("peak 434.200 MHz") || text.contains("peak 433.500 MHz"),
            "{text}"
        );
        assert!(text.contains("29 frames from 3.0 s."), "{text}");
        assert!(
            text.contains("0.00% of the samples at full scale; 0 lost."),
            "{text}"
        );
        // The burst sits on a bin; the carrier falls between two and reads
        // 0.9 dB low, as a Hann window does.
        let listed: Vec<&str> = text
            .lines()
            .skip(30)
            .take_while(|line| !line.starts_with("Events:"))
            .filter(|line| line.contains("dBFS  +"))
            .collect();
        assert_eq!(listed.len(), 2, "{text}");
        assert!(
            listed[0].contains("434.200 MHz") && listed[0].contains("-25.0 dBFS"),
            "{text}"
        );
        assert!(
            listed[1].contains("433.500 MHz") && listed[1].contains("-30.9 dBFS"),
            "{text}"
        );
    }

    #[test]
    fn a_snapshot_lists_the_alerts_of_the_rules_it_is_given() {
        let generator = Generator::new(GeneratorConfig::demo());
        let burst = Rule {
            name: "burst".into(),
            low_hz: 434.19e6,
            high_hz: 434.21e6,
            min_duration: Duration::from_millis(100),
            min_above_db: 20.0,
            record: false,
        };
        let text = run(
            generator,
            (100, 30),
            3.0,
            Screen::Spectrum,
            (Vec::new(), vec![burst]),
            None,
            no_decoders(),
        )
        .unwrap();
        // The status line tells it, and the list after the events: the
        // burst of 0.3 s every 2.04 s, a tenth of a second on.
        let status = text.lines().nth(29).unwrap();
        assert!(status.ends_with("! burst ×2  ? help  q quit"), "{text}");
        let alerts = text.split("Alerts: ").nth(1).unwrap();
        let lines: Vec<&str> = alerts.lines().collect();
        assert_eq!(lines.len(), 3, "{text}");
        assert_eq!(lines[0], "2.");
        // At the end of the tenth frame of 10.24 ms, where the burst was
        // as its first frames had it.
        assert!(
            lines[1].starts_with("    0.102 s    434.199 MHz  +66.2 dB  burst"),
            "{text}"
        );
        assert!(lines[2].starts_with("    2.140 s    434.200 MHz"), "{text}");
        // Without rules there is no such list.
        let generator = Generator::new(GeneratorConfig::demo());
        let text = run(
            generator,
            (100, 30),
            1.0,
            Screen::Spectrum,
            (Vec::new(), Vec::new()),
            None,
            no_decoders(),
        )
        .unwrap();
        assert!(!text.contains("Alerts"), "{text}");
    }

    #[test]
    fn a_snapshot_of_the_density_screen_shows_what_was_gathered() {
        let generator = Generator::new(GeneratorConfig::demo());
        let text = run(
            generator,
            (100, 30),
            3.0,
            Screen::Density,
            (Vec::new(), Vec::new()),
            None,
            no_decoders(),
        )
        .unwrap();
        let screen: Vec<&str> = text.lines().take(30).collect();
        assert!(screen[1].contains("half-life 30 s"), "{text}");
        // Half blocks from the noise at the bottom up to the carrier.
        let marks = |line: &str| line.chars().filter(|&c| c == '▀' || c == '▄').count();
        assert!(marks(screen[26]) > 90, "{text}");
        assert!((1..=4).contains(&marks(screen[10])), "{text}");
        // The lists under the screen are the same.
        assert!(text.contains("Events: 2 ended, 1 still on"), "{text}");
    }

    #[test]
    fn a_snapshot_of_the_channel_strip_has_a_row_for_each_signal() {
        let generator = Generator::new(GeneratorConfig::demo());
        let mine = vec![Channel {
            name: Some("the carrier".into()),
            center_hz: 433.5e6,
            width_hz: 25e3,
            hidden: false,
            mode: None,
        }];
        // An alert on it, which records.
        let alert = Rule {
            name: "carrier".into(),
            low_hz: 433.4875e6,
            high_hz: 433.5125e6,
            min_duration: Duration::ZERO,
            min_above_db: 10.0,
            record: true,
        };
        let text = run(
            generator,
            (100, 30),
            5.0,
            Screen::Channels,
            (mine, vec![alert]),
            None,
            no_decoders(),
        )
        .unwrap();
        let screen: Vec<&str> = text.lines().take(30).collect();
        assert!(
            screen[1].contains("3 channels, all of the band (a) · 1 s a column · the last 5 s"),
            "{text}"
        );
        // On all the time, and on at the end.
        assert!(screen[2].starts_with("!R  the carrier"), "{text}");
        assert!(screen[2].contains("█████"), "{text}");
        assert!(screen[2].ends_with("100%   now"), "{text}");
        // The remote, pressed at 3.5 s.
        assert!(screen[3].starts_with("    433.950 MHz"), "{text}");
        assert!(screen[3].contains("···▂··"), "{text}");
        // 0.3 s of every 2.04: at 0, 2.04 and 4.08 s.
        assert!(screen[4].starts_with("    434.200 MHz"), "{text}");
        assert!(screen[4].contains("▂·▂·▂"), "{text}");
        // The carrier alone is on long enough to be judged, and a carrier
        // is nothing to hear.
        assert!(screen[2].contains("the carrier  ?  "), "{text}");
        assert!(text.contains("Channels: 3 not told; 1 judged:\n"), "{text}");
        assert!(text.contains("433.500 MHz  not told  "), "{text}");
        assert!(text.contains("carrier ×"), "{text}");
    }

    #[test]
    fn a_snapshot_of_the_strip_tells_what_a_long_signal_carries() {
        // The pager's page: 1.7 s of data from 1.5 s.
        let generator = Generator::new(GeneratorConfig {
            center_hz: 166.5e6,
            ..GeneratorConfig::demo()
        });
        let text = run(
            generator,
            (100, 30),
            4.0,
            Screen::Channels,
            (Vec::new(), Vec::new()),
            None,
            no_decoders(),
        )
        .unwrap();
        assert!(text.contains("Channels: 1 data; 1 judged:\n"), "{text}");
        assert!(text.contains("166.350 MHz  data      at 166.35"), "{text}");
        assert!(text.contains("    166.350 MHz  data   "), "{text}");
    }

    #[test]
    fn a_snapshot_of_the_periodicity_screen_is_of_the_channel_that_repeats() {
        let generator = Generator::new(GeneratorConfig::demo());
        let text = run(
            generator,
            (100, 30),
            20.0,
            Screen::Periodicity,
            (Vec::new(), Vec::new()),
            None,
            no_decoders(),
        )
        .unwrap();
        let screen: Vec<&str> = text.lines().take(30).collect();
        // The carrier is the first row; the bursts are what repeats.
        assert_eq!(
            screen[1], " 434.200 MHz · delays to 10 s in 10 ms steps",
            "{text}"
        );
        assert!(screen[2].starts_with(" Repeats every 2.04 s "), "{text}");
        // 2.04 s of 10 across 100 columns.
        assert!(screen[5].contains("│ 2.04 s"), "{text}");
        assert_eq!(screen[5].chars().position(|c| c == '│'), Some(20), "{text}");
        // And the strip says so in the row.
        let generator = Generator::new(GeneratorConfig::demo());
        let text = run(
            generator,
            (100, 30),
            20.0,
            Screen::Channels,
            (Vec::new(), Vec::new()),
            None,
            no_decoders(),
        )
        .unwrap();
        // The remote pressed every 7 s, the burst every 2.04.
        assert!(text.lines().nth(3).unwrap().contains("  7.00 s "), "{text}");
        assert!(text.lines().nth(4).unwrap().contains("  2.04 s "), "{text}");
        assert!(!text.lines().nth(2).unwrap().contains(" s "), "{text}");
    }

    /// No `rtl_433`, no AIS-catcher: ADS-B alone.
    fn no_decoders() -> (Spawn, Frequencies, Option<String>) {
        (Box::new(|_| None), Frequencies::default(), None)
    }

    /// A decoder of its own: reads what it is given and tells one
    /// message, half a second into it.
    fn fake_rtl433() -> (Spawn, Frequencies, Option<String>) {
        let line = r#"{\"time\" : \"@0.5s\", \"model\" : \"Generic-Remote\", \"id\" : 23100, \"cmd\" : 97, \"freq\" : 433.951, \"rssi\" : -48.3}"#;
        (fake_decoder(line), Frequencies::default(), None)
    }

    /// The same telling `line`, quoted for `sh`.
    fn fake_decoder(line: &str) -> Spawn {
        use std::process::{Command, Stdio};
        let script = format!("cat > /dev/null; echo \"{line}\"");
        Box::new(move |_| {
            let child = Command::new("sh")
                .args(["-c", &script])
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .spawn();
            Some(child)
        })
    }

    #[test]
    fn a_message_without_its_place_in_the_samples_is_of_no_event() {
        // The remote's press at 3.5 s, told without its time: placed when
        // it came, at the end of the 4 s.
        let line = r#"{\"model\" : \"Generic-Remote\", \"id\" : 23100, \"cmd\" : 97, \"freq\" : 433.951, \"rssi\" : -48.3}"#;
        let generator = Generator::new(GeneratorConfig::demo());
        let text = run(
            generator,
            (100, 30),
            4.0,
            Screen::Decoders,
            (Vec::new(), Vec::new()),
            None,
            (fake_decoder(line), Frequencies::default(), None),
        )
        .unwrap();
        assert!(
            text.contains("[not placed]  Generic-Remote 23100"),
            "{text}"
        );
    }

    #[test]
    fn a_snapshot_of_the_decoders_shows_what_rtl_433_decoded() {
        let generator = Generator::new(GeneratorConfig::demo());
        let text = run(
            generator,
            (100, 30),
            1.0,
            Screen::Decoders,
            (Vec::new(), Vec::new()),
            None,
            fake_rtl433(),
        )
        .unwrap();
        let screen: Vec<&str> = text.lines().take(30).collect();
        assert!(
            screen[1].starts_with(
                " rtl_433 · 433.920 MHz ± 125.000 kHz · 300.000 kS/s · 1 device, 1 message in 24 h"
            ),
            "{text}"
        );
        assert!(screen[3].starts_with("Generic-Remote      23100"), "{text}");
        assert!(screen[3].contains("cmd 97"), "{text}");
        let listed =
            "    0.500 s    433.951 MHz   -48.3 dB  [no event]  Generic-Remote 23100  cmd 97";
        assert!(
            text.contains(&format!("Decoded 1 message.\n{listed}\n")),
            "{text}"
        );
        // Not run: off, and nothing decoded on 433.92 MHz.
        let generator = Generator::new(GeneratorConfig::demo());
        let screen = Screen::Decoders;
        let text = run(
            generator,
            (100, 30),
            0.1,
            screen,
            (Vec::new(), Vec::new()),
            None,
            no_decoders(),
        )
        .unwrap();
        assert!(text.contains("rtl_433 is off"), "{text}");
        assert!(text.contains("Decoded 0 messages."), "{text}");
    }

    #[test]
    fn a_snapshot_asked_for_the_gps_tells_it_and_the_distances() {
        use std::io::Write as _;
        // A gpsd of its own, at a fix some 1.1 km from the generator's
        // aircraft; each connection gets the reports and is closed.
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap().to_string();
        std::thread::spawn(move || {
            for mut client in listener.incoming().flatten() {
                let reports = concat!(
                    r#"{"class":"TPV","mode":3,"lat":40.74,"lon":-73.98,"altMSL":100.0}"#,
                    "\n",
                    r#"{"class":"SKY","nSat":11,"uSat":7}"#,
                    "\n"
                );
                let _ = client.write_all(reports.as_bytes());
            }
        });
        let mut generator = Generator::new(GeneratorConfig::demo());
        generator.tune(1090e6).unwrap();
        let (spawn, frequencies, _) = no_decoders();
        let text = run(
            generator,
            (160, 30),
            5.0,
            Screen::Decoders,
            (Vec::new(), Vec::new()),
            None,
            (spawn, frequencies, Some(addr)),
        )
        .unwrap();
        let screen: Vec<&str> = text.lines().take(30).collect();
        let row = screen
            .iter()
            .find(|line| line.starts_with("ADS-B"))
            .unwrap();
        assert!(row.contains("DEMO1  1.1 km away  12000 ft"), "{text}");
        assert!(screen[29].contains("│ GPS 3D·7"), "{text}");
    }

    #[test]
    fn a_snapshot_lists_the_events_in_the_order_they_began() {
        let generator = Generator::new(GeneratorConfig::demo());
        let text = run(
            generator,
            (100, 30),
            3.0,
            Screen::Spectrum,
            (Vec::new(), Vec::new()),
            None,
            no_decoders(),
        )
        .unwrap();
        let from = text.find("Events:").expect(&text);
        let lines: Vec<&str> = text[from..].lines().collect();
        assert_eq!(lines[0], "Events: 2 ended, 1 still on at the end.");
        assert_eq!(lines.len(), 5, "{text}");
        // The burst: 0.3 s every 2.04 s.
        assert!(lines[2].contains("0.000 s    0.307 s "), "{text}");
        assert!(lines[2].contains("434.200 MHz"), "{text}");
        // The carrier, on from the start to the end.
        assert!(lines[3].contains("0.000 s    3.000 s+ "), "{text}");
        assert!(lines[3].contains("433.500 MHz"), "{text}");
        assert!(lines[4].contains("2.038 s    0.307 s "), "{text}");
        assert!(lines[4].contains("-25.0 dBFS  +66"), "{text}");
    }
}
