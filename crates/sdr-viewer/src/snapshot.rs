//! A screen without a terminal: read the start of a stream as fast as it
//! comes, print the spectrum screen (or the density) as text and list the strongest
//! signals and the detector's events. For looking at a recording from a script or over SSH.

use std::fmt::Write;
use std::time::{Duration, Instant};

use sdr_core::units::format_hz;
use sdr_core::{Iq, Source, SpectrumFrame};
use sdr_detect::{Alert, Channel, Event, Rule};
use sdr_tui::alerts::AlertsView;
use sdr_tui::channels::ChannelsView;
use sdr_tui::{App, Screen, SourceState, ui};

use crate::pipeline::{FFT_SIZE, Output, Pipeline};
use crate::sweep::{Sweep, SweepClock};

/// A peak must stand this far above the noise floor to be listed.
const MIN_ABOVE_FLOOR_DB: f32 = 10.0;
const MAX_PEAKS: usize = 8;
const MAX_EVENTS: usize = 40;

pub fn run(
    mut source: impl Source,
    (width, height): (u16, u16),
    secs: f64,
    screen: Screen,
    channels: Vec<Channel>,
    rules: Vec<Rule>,
    sweep: Option<(f64, f64)>,
) -> Result<String, String> {
    let info = source.info();
    let mut app = App::new(info.clone());
    app.screen = screen;
    if screen == Screen::Panorama {
        let range = sweep.unwrap_or_else(|| app.panorama.range());
        return panorama(source, app, (width, height), secs, range, Instant::now);
    }
    app.channels = ChannelsView::new(channels);
    // The strip marks the channels that have one.
    app.alerts = AlertsView::new(rules.clone(), false);
    let mut pipeline = Pipeline::new(info.sample_rate);
    pipeline.watch_density(screen == Screen::Density);
    let ruled = !rules.is_empty();
    rules.into_iter().for_each(|rule| pipeline.add_rule(rule));
    let mut events = Vec::new();
    let mut alerts = Vec::new();
    let wanted = (secs * f64::from(info.sample_rate)) as u64;
    let mut buf = vec![Iq::new(0.0, 0.0); 16 * 1024];
    let mut seen = 0u64;
    let mut clipped = 0u64;
    let mut frames = 0;
    while seen < wanted {
        let n = source.read(&mut buf).map_err(|err| err.to_string())?;
        if n == 0 {
            break;
        }
        seen += n as u64;
        clipped += sdr_core::clip::clipped(&buf[..n]) as u64;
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
    write_events(&mut text, &events, &pipeline.open_events());
    if ruled {
        write_alerts(&mut text, &alerts);
    }
    Ok(text)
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
    Ok(text)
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
    let rows = channels.rows();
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
        // Without a range: the band around the centre.
        let generator = Generator::new(GeneratorConfig::demo());
        let text = run(
            generator,
            (100, 30),
            0.1,
            screen,
            Vec::new(),
            Vec::new(),
            None,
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
            Vec::new(),
            Vec::new(),
            None,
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
            Vec::new(),
            vec![burst],
            None,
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
            Vec::new(),
            Vec::new(),
            None,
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
            Vec::new(),
            Vec::new(),
            None,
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
            mine,
            vec![alert],
            None,
        )
        .unwrap();
        let screen: Vec<&str> = text.lines().take(30).collect();
        assert!(
            screen[1].contains("3 channels · 1 s a column · the last 5 s"),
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
    }

    #[test]
    fn a_snapshot_of_the_periodicity_screen_is_of_the_channel_that_repeats() {
        let generator = Generator::new(GeneratorConfig::demo());
        let text = run(
            generator,
            (100, 30),
            20.0,
            Screen::Periodicity,
            Vec::new(),
            Vec::new(),
            None,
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
            Vec::new(),
            Vec::new(),
            None,
        )
        .unwrap();
        // The remote pressed every 7 s, the burst every 2.04.
        assert!(text.lines().nth(3).unwrap().contains("  7.00 s "), "{text}");
        assert!(text.lines().nth(4).unwrap().contains("  2.04 s "), "{text}");
        assert!(!text.lines().nth(2).unwrap().contains(" s "), "{text}");
    }

    #[test]
    fn a_snapshot_lists_the_events_in_the_order_they_began() {
        let generator = Generator::new(GeneratorConfig::demo());
        let text = run(
            generator,
            (100, 30),
            3.0,
            Screen::Spectrum,
            Vec::new(),
            Vec::new(),
            None,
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
