//! Drawing the interface: the tabs, the screen that is open, the status
//! line and the help.

use ratatui::Frame;
use ratatui::layout::{Constraint, Flex, Layout, Rect};
use ratatui::style::{Color, Modifier, Style, Stylize};
use ratatui::text::{Line, Span, Text};
use ratatui::widgets::{Block, Clear, Paragraph, Wrap};
use sdr_core::units::{format_hz, format_rate};
use sdr_gps::Mode as GpsMode;

use crate::app::{App, Screen, SourceState};
use crate::decoders_ui::wrap;
use crate::gps::GpsState;
use crate::mesh::Link;
use crate::spectrum_ui::{LISTENED, draw_input};
use crate::style::DIM;

/// The smallest terminal: what the uConsole's opens with by default. A
/// smaller font there gives about 160×45.
pub const MIN_WIDTH: u16 = 79;
pub const MIN_HEIGHT: u16 = 20;

/// Keys that work on every screen.
const KEYS: [(&str, &str); 6] = [
    ("l", "listen: the cursor, or what is selected; or silence"),
    ("f", "type a frequency, in MHz"),
    ("g, G, A", "the receiver's gain: up, down, automatic"),
    ("1–8, Tab", "switch screens; the next (Shift: the previous)"),
    ("Esc", "put away: the help, the cursor, the selection"),
    ("?, q", "this help; quit"),
];

/// The spectrum's keys but the last; the density has them too.
const BAND_KEYS: [(&str, &str); 8] = [
    ("←, →", "move the cursor, on over the edge (Shift: faster)"),
    ("Enter", "tune to the cursor"),
    ("d", "rtl_433 hears around the cursor"),
    ("[, ]", "tune down, up by half the view"),
    ("+, -", "zoom in, out"),
    ("M", "the sound's: auto, NFM, AM, WFM, USB, LSB, CW"),
    (",, .", "tune the sound by 50 Hz down, up"),
    ("Space", "pause"),
];

const CHANNEL_KEYS: [(&str, &str); 9] = [
    ("↑, ↓", "select a channel (PgUp, PgDn, Home, End)"),
    ("+, -", "fewer, more seconds to a column"),
    ("a", "every channel of the band, or only those to hear"),
    ("n", "only the channels with something new (✦), or not"),
    ("Enter", "show the selected channel on the spectrum"),
    ("d", "rtl_433 hears around the selected channel"),
    ("!", "alert on the selected channel (!), or no more"),
    ("R, R", "its alert records (!R); R once: no more"),
    ("X, X", "let go of the band's silent channels the app made"),
];

const PERIOD_KEYS: [(&str, &str); 3] = [
    ("↑, ↓", "select a channel (PgUp, PgDn, Home, End)"),
    ("+, -", "shorter, longer delays"),
    ("Enter", "show the selected channel on the spectrum"),
];

const MESH_KEYS: [(&str, &str); 9] = [
    ("↑, ↓", "select a node (PgUp, PgDn, Home, End)"),
    ("v", "the nodes on a map, or the list"),
    ("map: ←→↑↓", "move it (Shift: a view); PgUp, PgDn select"),
    (
        "map: c, F",
        "every source in sight once, always (or no more)",
    ),
    (
        "+, -",
        "less, more time to a column; on the map, closer, further",
    ),
    ("s", "sort by the last heard, by the fewest hops"),
    ("a", "only the nodes heard in the last 15 m, or all"),
    ("m", "start the list afresh: only what is heard from now"),
    ("X, X", "erase every node: those heard again come back"),
];

const DECODER_KEYS: [(&str, &str); 8] = [
    ("↑, ↓", "select a device (PgUp, PgDn, Home, End)"),
    ("[, ]", "tune to the decoders' next band, from RDS to ADS-B"),
    ("v", "the devices on a map, or the list"),
    ("map: ←→↑↓", "move it (Shift: a view); PgUp, PgDn select"),
    (
        "map: c, F",
        "every source in sight once, always (or no more)",
    ),
    (
        "+, -",
        "less, more time to a column; on the map, closer, further",
    ),
    ("map: t", "where what flies and sails was, or no more"),
    ("X, X", "erase these devices: catch afresh from now"),
];

const PANORAMA_KEYS: [(&str, &str); 5] = [
    (
        "Space",
        "sweep the range; again, back where it listened before",
    ),
    ("f", "a range too: 430-440"),
    (
        "[, ]",
        "the band before, after (of the table; the whole tuner)",
    ),
    ("←, →", "move the cursor (Shift: faster)"),
    ("Enter", "stop, and show the cursor's place on the spectrum"),
];

const LOG_KEYS: [(&str, &str); 8] = [
    ("↑, ↓", "select an event (PgUp, PgDn, Home, End)"),
    ("+, -", "raise, lower the level that hides weak events"),
    ("s", "sort by time, level, duration, frequency"),
    ("n", "only the new events (✦), or all"),
    ("Enter", "show the selected event on the spectrum"),
    ("w", "save the selected event's IQ samples"),
    ("!", "alert on the selected event's band, or no more"),
    ("X, X", "erase the ended events, in the database too"),
];

/// The keys of the open screen, then those of every screen: all of them
/// at once no longer fit the smallest terminal.
fn keys(screen: Screen) -> Vec<(&'static str, &'static str)> {
    let own: &[(&str, &str)] = match screen {
        Screen::Spectrum | Screen::Density => &BAND_KEYS,
        Screen::Channels => &CHANNEL_KEYS,
        Screen::Periodicity => &PERIOD_KEYS,
        Screen::Log => &LOG_KEYS,
        Screen::Mesh => &MESH_KEYS,
        Screen::Panorama => &PANORAMA_KEYS,
        Screen::Decoders => &DECODER_KEYS,
    };
    let m = match screen {
        Screen::Spectrum => Some(("m", "reset max hold")),
        Screen::Density | Screen::Panorama => Some(("m", "start the picture afresh")),
        _ => None,
    };
    own.iter().copied().chain(m).chain(KEYS).collect()
}

pub fn draw(frame: &mut Frame, app: &App) {
    let area = frame.area();
    if area.width < MIN_WIDTH || area.height < MIN_HEIGHT {
        draw_too_small(frame, area);
        return;
    }
    let [tabs, body, status] = Layout::vertical([
        Constraint::Length(1),
        Constraint::Fill(1),
        Constraint::Length(1),
    ])
    .areas(area);
    frame.render_widget(tab_bar(app.screen), tabs);
    let sdr_screen = app.screen != Screen::Mesh;
    match app.screen {
        screen if sdr_screen && app.status.state == SourceState::Off => {
            frame.render_widget(no_receiver(screen), body);
        }
        Screen::Spectrum => {
            let listened = app.listening();
            crate::spectrum_ui::draw(frame, &app.spectrum, app.input.as_deref(), listened, body);
        }
        Screen::Channels => {
            let judged = app.log.clock().is_some();
            let views = (&app.channels, &app.alerts);
            crate::channels_ui::draw(frame, views, judged, body)
        }
        Screen::Density => {
            let (view, map) = (&app.spectrum, app.density.as_ref());
            let (input, listened) = (app.input.as_deref(), app.listening());
            crate::density_ui::draw(frame, view, map, input, listened, body);
        }
        Screen::Periodicity => {
            crate::period_ui::draw(frame, &app.channels, app.delay_scale(), body);
        }
        Screen::Log => crate::log_ui::draw(frame, &app.log, app.picture(), body),
        Screen::Mesh => crate::mesh_ui::draw(frame, &app.mesh, body),
        Screen::Panorama => {
            crate::panorama_ui::draw(frame, &app.panorama, app.input.as_deref(), body);
        }
        Screen::Decoders => crate::decoders_ui::draw(frame, &app.decoders, body),
    }
    draw_status(frame, app, status);
    if app.help {
        draw_help(frame, app.screen, body);
    }
    draw_message(frame, app, body);
    draw_input_over(frame, app, body);
}

/// The screen as plain text, one line per row, without colours: for
/// snapshots outside a terminal.
pub fn render_text(app: &App, width: u16, height: u16) -> String {
    let mut terminal = ratatui::Terminal::new(ratatui::backend::TestBackend::new(width, height))
        .expect("a test backend cannot fail");
    terminal
        .draw(|frame| draw(frame, app))
        .expect("a test backend cannot fail");
    let buffer = terminal.backend().buffer();
    let mut text = String::new();
    for y in 0..height {
        let row: String = (0..width).map(|x| buffer[(x, y)].symbol()).collect();
        text.push_str(row.trim_end());
        text.push('\n');
    }
    text
}

fn draw_too_small(frame: &mut Frame, area: Rect) {
    let text = format!(
        "The terminal is {}×{}; SDR Viewer needs at least {MIN_WIDTH}×{MIN_HEIGHT}.",
        area.width, area.height
    );
    frame.render_widget(Paragraph::new(text).wrap(Wrap { trim: true }), area);
}

fn tab_bar(current: Screen) -> Line<'static> {
    let mut spans = Vec::new();
    for screen in Screen::ALL {
        if !spans.is_empty() {
            spans.push(Span::raw(" "));
        }
        let selected = screen == current;
        let base = if selected {
            Style::new()
                // Not the palette's black, which bold makes gray.
                .fg(Color::Rgb(0, 0, 0))
                .bg(Color::Cyan)
                .add_modifier(Modifier::BOLD)
        } else {
            Style::new()
        };
        let digit = if selected {
            base
        } else {
            base.fg(Color::Yellow)
        };
        spans.push(Span::styled(screen.key().to_string(), digit));
        spans.push(Span::styled(format!(" {}", screen.tab()), base));
    }
    Line::from(spans)
}

/// A screen of the receiver in a run that has none.
fn no_receiver(screen: Screen) -> Paragraph<'static> {
    let text = Text::from(vec![
        Line::from(screen.question()).bold(),
        Line::default(),
        Line::from("No receiver in this run: it was started with --mesh alone.").fg(DIM),
        Line::from("A recording or --rtlsdr beside --mesh fills this screen.").fg(DIM),
    ]);
    Paragraph::new(text)
        .centered()
        .block(Block::bordered().title(format!(" {} ", screen.title())))
}

/// A part of the status line, and how much it matters: where there is no
/// room the least is let go of first.
struct Part {
    matters: u8,
    /// Goes on after the part before it with a dot, not a line.
    joined: bool,
    span: Span<'static>,
}

impl Part {
    fn new(matters: u8, span: Span<'static>) -> Self {
        Part {
            matters,
            joined: false,
            span,
        }
    }
}

/// The parts in one line of at most `width`, as far as it goes by letting
/// go of some. The first stays whatever it is.
fn fitted(mut parts: Vec<Part>, width: usize) -> Line<'static> {
    loop {
        let mut line = Line::default();
        for part in &parts {
            let between = if part.joined { " · " } else { " │ " };
            if !line.spans.is_empty() {
                line.spans.push(Span::raw(between).fg(DIM));
            }
            line.spans.push(part.span.clone());
        }
        let least = (parts.iter().enumerate().skip(1)).min_by_key(|(_, part)| part.matters);
        match least {
            Some((at, _)) if line.width() > width => parts.remove(at),
            _ => return line,
        };
    }
}

fn draw_status(frame: &mut Frame, app: &App, area: Rect) {
    let right = if app.status.state == SourceState::Off {
        help_and_quit()
    } else {
        alert_and_help(app)
    };
    let right_width = u16::try_from(right.width()).unwrap_or(u16::MAX);
    let [left_area, _, right_area] = Layout::horizontal([
        Constraint::Fill(1),
        Constraint::Length(1),
        Constraint::Length(right_width),
    ])
    .areas(area);
    let left = fitted(status_parts(app), usize::from(left_area.width));
    frame.render_widget(left, left_area);
    frame.render_widget(right, right_area);
}

fn status_parts(app: &App) -> Vec<Part> {
    let gps = gps(app).map(|gps| Part::new(3, gps));
    if app.status.state == SourceState::Off {
        let link = match &app.mesh.link {
            Link::Off => Span::raw("no meshtasticd").yellow(),
            Link::Connecting(addr) => Span::raw(format!("connecting to {addr}")).yellow(),
            Link::Connected => Span::raw("meshtasticd connected"),
            Link::Lost(why) => Span::raw(format!("meshtasticd: {why}")).red(),
        };
        let mut parts = vec![
            Part::new(9, Span::raw("mesh only").bold()),
            Part::new(8, link),
        ];
        parts.extend(gps);
        return parts;
    }
    // While it sweeps, the receiver is all over the range.
    let tuned = match app.panorama.sweeping() {
        true => {
            let (low, high) = app.panorama.range();
            Span::raw(format!(
                "sweeping {}",
                crate::panorama::format_range(low, high)
            ))
            .yellow()
        }
        false => Span::raw(format_hz(app.source.center_hz)),
    };
    let mut parts = vec![
        Part::new(9, Span::raw(app.source.description.clone()).bold()),
        Part::new(5, tuned),
    ];
    if let Some(listened) = app.listened() {
        parts.push(Part::new(
            6,
            Span::raw(format!("♪ {listened}")).fg(LISTENED),
        ));
    }
    parts.push(match &app.status.state {
        SourceState::Running => Part::new(2, received(app)),
        SourceState::Ended => Part::new(7, Span::raw("ended").yellow()),
        SourceState::Failed(message) => Part::new(8, Span::raw(format!("error: {message}")).red()),
        SourceState::Off => Part::new(7, Span::raw("no receiver").yellow()),
    });
    parts.extend(health(app).into_iter().map(|span| Part {
        joined: true,
        ..Part::new(7, span)
    }));
    parts.extend(gps);
    parts
}

/// The rate samples come at; beside it the one they should, when that is
/// more: samples are lost, or the machine is too slow for the source. A
/// sweep's retunes take time of their own.
fn received(app: &App) -> Span<'static> {
    let (rate, full) = (app.status.rate, f64::from(app.source.sample_rate));
    let short = rate > 0.0 && rate < full * ENOUGH_RATE && !app.panorama.sweeping();
    match short {
        true => Span::raw(format!("rx {} of {}", format_rate(rate), format_rate(full))).yellow(),
        false => Span::raw(format!("rx {}", format_rate(rate))),
    }
}

/// The frequency being typed, on a screen whose header has no place for it:
/// where a message stands.
fn draw_input_over(frame: &mut Frame, app: &App, body: Rect) {
    let Some(typed) = &app.input else { return };
    if matches!(
        app.screen,
        Screen::Spectrum | Screen::Density | Screen::Panorama
    ) {
        return;
    }
    let area = Rect {
        y: body.bottom().saturating_sub(1),
        height: 1,
        ..body
    };
    frame.render_widget(Clear, area);
    let inside = Rect {
        x: area.x + 1,
        width: area.width.saturating_sub(1),
        ..area
    };
    draw_input(frame, typed, inside);
}

/// What went wrong, was asked or was done, until the next key: whole,
/// over the last rows of the screen, as many as it takes.
fn draw_message(frame: &mut Frame, app: &App, body: Rect) {
    let (mut text, style) = match (&app.notice, &app.done) {
        (Some(notice), _) => (
            notice.clone(),
            Style::new()
                .fg(Color::Rgb(255, 225, 220))
                .bg(Color::Rgb(95, 25, 25)),
        ),
        (None, Some(done)) => (
            done.clone(),
            Style::new()
                .fg(Color::Rgb(215, 250, 220))
                .bg(Color::Rgb(20, 70, 35)),
        ),
        (None, None) => return,
    };
    if app.asking() {
        text.push_str(" · Esc: no");
    }
    // A column free on each side.
    let inside = usize::from(body.width.saturating_sub(2)).max(1);
    let lines = wrap(&[text], inside, inside);
    let height = u16::try_from(lines.len())
        .unwrap_or(u16::MAX)
        .min(body.height);
    let area = Rect {
        y: body.bottom() - height,
        height,
        ..body
    };
    let lines: Vec<Line> = (lines.into_iter())
        .map(|line| Line::from(format!(" {line}")))
        .collect();
    frame.render_widget(Clear, area);
    frame.render_widget(Paragraph::new(lines).style(style), area);
}

/// The GPS, once `gpsd` has told a fix: "GPS 3D·7" — the fix and the
/// satellites it used —, "GPS no fix", "GPS silent".
fn gps(app: &App) -> Option<Span<'static>> {
    Some(match app.gps.state()? {
        GpsState::Fix { mode, used } => {
            let mode = if mode == GpsMode::ThreeD { "3D" } else { "2D" };
            let used = used.map_or(String::new(), |used| format!("·{used}"));
            Span::raw(format!("GPS {mode}{used}"))
        }
        GpsState::NoFix => Span::raw("GPS no fix").yellow(),
        GpsState::Silent => Span::raw("GPS silent").yellow(),
    })
}

/// The latest alert, if there was one, before the keys of help and quit.
fn alert_and_help(app: &App) -> Line<'static> {
    let mut line = help_and_quit();
    if let Some(told) = app.alerts.told() {
        let alert = Span::raw(told.text);
        let alert = if told.bright {
            alert.white().on_red().bold()
        } else {
            alert.red()
        };
        line.spans.splice(0..0, [alert, Span::raw("  ")]);
    }
    line
}

fn help_and_quit() -> Line<'static> {
    Line::from(vec![
        Span::raw("?").yellow(),
        Span::raw(" help  "),
        Span::raw("q").yellow(),
        Span::raw(" quit"),
    ])
}

fn draw_help(frame: &mut Frame, screen: Screen, body: Rect) {
    let keys = keys(screen);
    let key_width = keys
        .iter()
        .map(|(key, _)| key.chars().count())
        .max()
        .unwrap_or(0);
    let lines: Vec<Line> = keys
        .iter()
        .map(|(key, what)| {
            Line::from(vec![
                Span::raw(format!(" {key:key_width$}  ")).yellow(),
                Span::raw(format!("{what} ")),
            ])
        })
        .collect();
    let width = lines.iter().map(Line::width).max().unwrap_or(0) + 2;
    let height = lines.len() + 2;
    let [area] = Layout::horizontal([Constraint::Length(width.try_into().unwrap_or(u16::MAX))])
        .flex(Flex::Center)
        .areas(body);
    let [area] = Layout::vertical([Constraint::Length(height.try_into().unwrap_or(u16::MAX))])
        .flex(Flex::Center)
        .areas(area);
    frame.render_widget(Clear, area);
    frame.render_widget(
        Paragraph::new(lines).block(Block::bordered().title(format!(" Keys: {} ", screen.title()))),
        area,
    );
}

/// Less than this share of the source's rate is told beside it.
const ENOUGH_RATE: f64 = 0.95;

/// Clipped samples from this share on are told; from `OVERLOAD` in red.
const CLIP_WORTH_TELLING: f64 = 0.001;
const OVERLOAD: f64 = 0.01;

/// What is wrong with reception, if anything: the receiver overloaded,
/// samples lost.
fn health(app: &App) -> Vec<Span<'static>> {
    let status = &app.status;
    let mut spans = Vec::new();
    if status.clipped >= CLIP_WORTH_TELLING {
        let percent = status.clipped * 100.0;
        let text = if percent < 10.0 {
            format!("clip {percent:.1}%")
        } else {
            format!("clip {percent:.0}%")
        };
        spans.push(if status.clipped >= OVERLOAD {
            Span::raw(text).red()
        } else {
            Span::raw(text).yellow()
        });
    }
    if status.lost > 0 {
        let seconds = status.lost as f64 / f64::from(app.source.sample_rate.max(1));
        spans.push(Span::raw(format!("lost {seconds:.2} s")).red());
    }
    spans
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::SourceStatus;
    use ratatui::Terminal;
    use ratatui::backend::TestBackend;
    use sdr_core::SourceInfo;
    use sdr_detect::{Alert, Event};
    use sdr_mesh::update::MeshUpdate;
    use std::time::Duration;

    fn app() -> App {
        let mut app = App::new(SourceInfo {
            sample_rate: 2_400_000,
            center_hz: 433.92e6,
            description: "generator".into(),
        });
        app.status = SourceStatus::new(SourceState::Running, 2_398_000.0);
        app
    }

    fn render(app: &App, width: u16, height: u16) -> Terminal<TestBackend> {
        let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
        terminal.draw(|frame| draw(frame, app)).unwrap();
        terminal
    }

    /// The app after two seconds of a quiet band with one carrier and one
    /// burst that has just ended (it stays in max hold).
    fn app_with_signal() -> App {
        use sdr_core::generator::{Gate, Generator, GeneratorConfig, Tone};
        use sdr_core::{Iq, Source};
        use sdr_detect::{Density, DensityConfig, Detector, DetectorConfig};
        use sdr_dsp::{Analyzer, AnalyzerConfig};

        let mut app = app();
        let mut generator = Generator::new(GeneratorConfig {
            sample_rate: 1_024_000,
            center_hz: 433.92e6,
            noise_dbfs: Some(-50.0),
            tones: vec![
                Tone {
                    freq_hz: 433.72e6,
                    level_dbfs: -30.0,
                    gate: None,
                },
                Tone {
                    freq_hz: 434.22e6,
                    level_dbfs: -20.0,
                    gate: Some(Gate {
                        period_s: 5.0,
                        on_s: 1.0,
                    }),
                },
            ],
            codes: vec![],
            fm: vec![],
            baseband: vec![],
            seed: 5,
        });
        app.source = generator.info();
        let mut analyzer = Analyzer::new(AnalyzerConfig {
            fft_size: 1024,
            average: 100,
        });
        let mut detector = Detector::new(DetectorConfig::default());
        let mut density = Density::new(DensityConfig::default());
        let mut buf = vec![Iq::new(0.0, 0.0); 1_024_000];
        for _ in 0..2 {
            generator.read(&mut buf).unwrap();
            analyzer.push(&buf, &generator.info(), |frame| {
                detector.push(&frame, |_| {});
                density.push(&frame);
                app.spectrum.on_frame(frame, detector.levels());
            });
        }
        app.on_density(density.map().clone());
        app
    }

    #[test]
    fn spectrum_waits_for_samples() {
        insta::assert_snapshot!(render(&app(), 80, 24).backend());
    }

    #[test]
    fn spectrum_and_waterfall_at_the_minimum_size() {
        insta::assert_snapshot!(render(&app_with_signal(), MIN_WIDTH, MIN_HEIGHT).backend());
    }

    #[test]
    fn spectrum_with_a_cursor_on_the_uconsole_screen() {
        let mut app = app_with_signal();
        app.spectrum.cursor = Some(0.305);
        app.spectrum.paused = true;
        insta::assert_snapshot!(render(&app, 160, 45).backend());
    }

    #[test]
    fn the_channel_listened_to_is_marked_under_the_spectrum_and_told_below() {
        use ratatui::crossterm::event::{KeyCode, KeyEvent};
        let mut app = app_with_signal();
        app.spectrum.cursor = Some(0.305);
        app.spectrum.paused = true;
        app.on_key(KeyEvent::from(KeyCode::Char('l')));
        let text = render_text(&app, 80, 24);
        assert!(
            text.contains("433.920 MHz │ ♪ auto NFM 433.72032 MHz"),
            "{text}"
        );
        insta::assert_snapshot!(render(&app, 160, 45).backend());
        // On the density too, and the sound goes on elsewhere.
        app.on_key(KeyEvent::from(KeyCode::Char('4')));
        let text = render_text(&app, 160, 45);
        assert!(text.contains('━'), "{text}");
        app.on_key(KeyEvent::from(KeyCode::Char('5')));
        let text = render_text(&app, 80, 24);
        assert!(text.contains("♪ auto NFM 433.72032 MHz"), "{text}");
    }

    #[test]
    fn a_fine_step_of_the_cursor_shows_over_the_spectrum() {
        use ratatui::crossterm::event::{KeyCode, KeyEvent};
        let mut app = app_with_signal();
        app.spectrum.cursor = Some(0.5);
        // Listened to or not, and on the density as well.
        for (key, tuned) in [('.', "433.92005"), ('l', "433.92005"), ('.', "433.92010")] {
            app.on_key(KeyEvent::from(KeyCode::Char(key)));
            let text = render_text(&app, 80, 24);
            assert!(text.contains(&format!("cursor {tuned} MHz  ")), "{text}");
        }
        let mut app = app_on_the_density();
        app.spectrum.cursor = Some(0.5);
        app.on_key(KeyEvent::from(KeyCode::Char('.')));
        let text = render_text(&app, 80, 24);
        assert!(text.contains("cursor 433.92005 MHz  "), "{text}");
    }

    #[test]
    fn zoomed_in_on_the_carrier_while_typing_a_frequency() {
        let mut app = app_with_signal();
        app.spectrum.cursor = Some(0.305);
        app.spectrum.zoom_in();
        app.spectrum.zoom_in();
        app.input = Some("433.5".into());
        insta::assert_snapshot!(render(&app, 80, 24).backend());
    }

    /// A minute of a band: a named channel with a burst every 5 s, one
    /// made for a carrier that is still on, one made for a signal that
    /// stopped half a minute ago, and one of the user's without a signal:
    /// every channel of the band, asked for.
    fn app_on_the_channels() -> App {
        use crate::channels::ChannelsView;
        use crate::log::tests::event;
        use sdr_detect::Channel;
        use std::time::Duration;

        let mut app = app();
        app.screen = Screen::Channels;
        let mine = |name: &str, center_hz: f64| Channel {
            name: Some(name.into()),
            center_hz,
            width_hz: 25e3,
            hidden: false,
            mode: None,
        };
        app.channels = ChannelsView::new(vec![
            mine("LPD 17", 433.475e6),
            mine("a name too long for its column", 432.9e6),
            Channel {
                hidden: true,
                ..mine("spike", 433.92e6)
            },
        ]);
        let mut events: Vec<_> = (0..12)
            .map(|i| event(i * 5000 + 200, 300, 475.0, 20.0))
            .collect();
        events.push(event(10_000, 20_000, 700.0, 30.0));
        events.push(event(0, 60_000, 920.0, 12.0));
        app.on_events(events);
        app.on_frame(
            sdr_core::SpectrumFrame {
                time: Duration::from_secs(60),
                center_hz: 433.92e6,
                sample_rate: 2_400_000,
                power_db: vec![-70.0; 16],
            },
            sdr_detect::Levels::default(),
        );
        // The one still on is long enough to be told: a voice's.
        app.on_open_events(vec![event(48_500, 11_500, 1100.0, 25.0)]);
        let Some(crate::app::Command::Classify(questions)) = app.commands.pop() else {
            panic!("nothing asked about");
        };
        let answer = crate::kind::Answer {
            question: questions[0],
            told: Some(sdr_dsp::modulation::Told {
                modulation: sdr_dsp::modulation::Modulation::Fm,
                offset_hz: 0.0,
            }),
        };
        // By two seconds of it.
        let mut later = answer;
        later.question.from = later.question.to;
        app.on_answers(&[answer, later]);
        app.channels.set_telling(true);
        app.channels.toggle_all();
        app
    }

    /// The channels' minute with the named channel — a burst every 5 s
    /// — on the periodicity screen.
    fn app_on_the_periodicity() -> App {
        let mut app = app_on_the_channels();
        app.screen = Screen::Periodicity;
        app.channels.move_selection(1);
        app.channels.move_selection(1);
        app.channels.refresh_periods();
        app
    }

    #[test]
    fn periodicity_at_the_minimum_size() {
        insta::assert_snapshot!(render(&app_on_the_periodicity(), MIN_WIDTH, MIN_HEIGHT).backend());
    }

    #[test]
    fn periodicity_on_the_uconsole_screen() {
        insta::assert_snapshot!(render(&app_on_the_periodicity(), 160, 45).backend());
    }

    #[test]
    fn the_cursor_stands_on_the_main_period_and_names_it() {
        let app = app_on_the_periodicity();
        let terminal = render(&app, 80, 24);
        let buffer = terminal.backend().buffer();
        let text = render_text(&app, 80, 24);
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(
            lines[1],
            " LPD 17 · 433.475 MHz · delays to 10 s in 10 ms steps"
        );
        assert_eq!(lines[2], " Repeats every 5.00 s 92%");
        assert!(lines[4].starts_with("−60 s") && lines[4].ends_with("now"));
        assert!(lines[22].starts_with('0') && lines[22].ends_with("10 s"));
        // 5 s of 10 is the middle of the 80 columns; the plot is rows
        // 5 to 21.
        for y in 5..22 {
            assert_eq!(buffer[(40, y)].style().fg, Some(Color::Yellow), "row {y}");
            assert_ne!(buffer[(30, y)].style().fg, Some(Color::Yellow), "row {y}");
        }
        assert!(lines[5].contains(" 5.00 s"), "{text}");
        // The envelope: the minute in 80 columns, 0.3 s of signal in
        // the first 0.75 s.
        assert_eq!(lines[3].chars().count(), 80);
        assert!(lines[3].starts_with("▃·····"), "{text}");
    }

    #[test]
    fn the_periodicity_screen_says_what_it_waits_for() {
        let mut app = app();
        app.screen = Screen::Periodicity;
        let text = render_text(&app, 80, 24);
        assert!(text.contains("No channels yet"), "{text}");
        let mut app = app_on_the_channels();
        app.screen = Screen::Periodicity;
        let text = render_text(&app, 80, 24);
        assert!(text.contains("Select a channel: ↑ ↓"), "{text}");
        // A minute is too little for delays up to ten: 120 steps.
        let mut app = app_on_the_periodicity();
        app.delays = Some(3);
        let text = render_text(&app, 80, 24);
        assert!(
            text.contains("Too little yet for these delays: 60.0 s of the 300 s it takes"),
            "{text}"
        );
        // The carrier repeats nothing.
        let mut app = app_on_the_periodicity();
        app.channels.move_selection(2);
        let text = render_text(&app, 80, 24);
        assert!(text.contains("No period within 10 s: + and -"), "{text}");
    }

    #[test]
    fn the_strip_tells_the_period_of_a_channel_that_has_one() {
        let mut app = app_on_the_channels();
        app.channels.refresh_periods();
        let text = render_text(&app, 80, 24);
        let lines: Vec<&str> = text.lines().collect();
        assert!(lines[3].starts_with("    LPD 17"), "{text}");
        assert!(lines[3].ends_with("▂····  5.00 s  5.5%   4 s"), "{text}");
        // What is on without a rhythm has none.
        assert!(lines[5].ends_with("█           30%   now"), "{text}");
    }

    #[test]
    fn the_strip_marks_a_channel_with_an_alert_and_one_that_records() {
        use crate::alerts::AlertsView;
        use sdr_detect::Rule;
        let mut app = app_on_the_channels();
        let rule = |name: &str, center_hz: f64, width_hz: f64, record| Rule {
            name: name.into(),
            low_hz: center_hz - width_hz / 2.0,
            high_hz: center_hz + width_hz / 2.0,
            min_duration: std::time::Duration::ZERO,
            min_above_db: 10.0,
            record,
        };
        app.alerts = AlertsView::new(
            vec![
                rule("gate", 433.475e6, 25e3, true),
                rule("edge", 432.9e6, 25e3, false),
                // A rule over a whole band marks every channel in it.
                rule("ISM", 433.92e6, 1.74e6, true),
            ],
            true,
        );
        let terminal = render(&app, 80, 24);
        let text = render_text(&app, 80, 24);
        let lines: Vec<&str> = text.lines().collect();
        assert!(lines[2].starts_with("!   a name too"), "{text}");
        assert!(lines[3].starts_with("!R  LPD 17"), "{text}");
        assert!(lines[4].starts_with("!R  433.700 MHz"), "{text}");
        let buffer = terminal.backend().buffer();
        for (x, y) in [(0, 2), (0, 3), (1, 3), (1, 4)] {
            assert_eq!(buffer[(x, y)].style().fg, Some(Color::Red), "({x}, {y})");
        }
    }

    #[test]
    fn the_help_of_every_screen_fits_the_smallest_terminal() {
        for screen in Screen::ALL {
            let mut app = app();
            app.screen = screen;
            app.help = true;
            let text = render_text(&app, MIN_WIDTH, MIN_HEIGHT);
            assert!(
                text.contains(&format!("┌ Keys: {} ", screen.title())),
                "{text}"
            );
            assert!(text.contains("│ ?, q ") && text.contains("┘"), "{text}");
            let has = |what: &str| text.contains(what);
            assert_eq!(
                has("zoom in, out"),
                screen == Screen::Spectrum || screen == Screen::Density
            );
            assert_eq!(has("reset max hold"), screen == Screen::Spectrum);
            assert_eq!(
                has("start the picture afresh"),
                screen == Screen::Density || screen == Screen::Panorama
            );
            assert_eq!(has("sweep the range"), screen == Screen::Panorama);
            assert_eq!(has("seconds to a column"), screen == Screen::Channels);
            assert_eq!(has("shorter, longer delays"), screen == Screen::Periodicity);
            assert_eq!(has("sort by time"), screen == Screen::Log);
            assert_eq!(has("select a device"), screen == Screen::Decoders);
            assert_eq!(has("erase these devices"), screen == Screen::Decoders);
            let decode = matches!(
                screen,
                Screen::Spectrum | Screen::Density | Screen::Channels
            );
            assert_eq!(has("rtl_433 hears around"), decode, "{text}");
        }
    }

    #[test]
    fn the_channel_strip_before_any_signal() {
        let mut app = app();
        app.screen = Screen::Channels;
        let text = render_text(&app, 80, 24);
        assert!(
            text.contains(" 0 channels · none told: no samples are held"),
            "{text}"
        );
        assert!(
            text.contains("No channels in this band yet: one is made where a signal is found."),
            "{text}"
        );
    }

    #[test]
    fn the_strip_s_header_tells_of_l_where_it_has_room() {
        let mut app = app_on_the_channels();
        let header =
            |app: &App, width| render_text(app, width, 24).lines().nth(1).map(String::from);
        let told = |line: Option<String>| line.unwrap().ends_with(" · l listens");
        assert!(told(header(&app, 120)));
        // Judged for what is new, the header is longer.
        app.log.set_clock(crate::log::WallClock {
            stream_start: crate::log::tests::noon(),
            utc_offset_s: 0,
        });
        app.channels.set_telling(true);
        app.channels.toggle_all();
        assert!(told(header(&app, 120)));
        let narrow = header(&app, 80).unwrap();
        assert!(!narrow.contains("l lis"), "{narrow}");
        // With no row there is nothing to listen to.
        app.channels = crate::channels::ChannelsView::default();
        assert!(!told(header(&app, 120)));
    }

    #[test]
    fn the_strip_shows_what_can_be_heard_and_counts_the_rest() {
        let mut app = app_on_the_channels();
        app.channels.toggle_all();
        insta::assert_snapshot!(render(&app, 80, 24).backend());
        // What one second told of has a row at once, and a question mark.
        let on = crate::log::tests::event(58_000, 2_000, 700.0, 30.0);
        app.channels.set_now(std::time::Duration::from_secs(61));
        app.on_open_events(vec![on]);
        let Some(crate::app::Command::Classify(questions)) = app.commands.pop() else {
            panic!("nothing asked about");
        };
        app.on_answers(&[crate::kind::Answer {
            question: questions[0],
            told: Some(sdr_dsp::modulation::Told {
                modulation: sdr_dsp::modulation::Modulation::Am,
                offset_hz: 0.0,
            }),
        }]);
        let text = render_text(&app, 80, 24);
        assert!(text.contains("    433.700 MHz  AM?  "), "{text}");
        // A band with nothing to hear in it says where the others are.
        app.channels = crate::channels::ChannelsView::default();
        app.channels.set_telling(true);
        app.on_events(vec![crate::log::tests::event(0, 40, 475.0, 20.0)]);
        let text = render_text(&app, 80, 24);
        assert!(
            text.contains(" 0 channels · 0 data, 1 not told (a) ·"),
            "{text}"
        );
        assert!(
            text.contains("Nothing to listen to in this band yet: a shows the other channels."),
            "{text}"
        );
    }

    #[test]
    fn the_channel_strip_at_the_minimum_size() {
        insta::assert_snapshot!(render(&app_on_the_channels(), MIN_WIDTH, MIN_HEIGHT).backend());
    }

    #[test]
    fn the_channel_strip_with_a_selection_and_ten_seconds_to_a_column() {
        let mut app = app_on_the_channels();
        app.channels.zoom_out();
        app.channels.move_selection(2);
        app.channels.move_selection(1);
        let terminal = render(&app, 160, 45);
        insta::assert_snapshot!(terminal.backend());
        let buffer = terminal.backend().buffer();
        // The second row is selected; the fourth is on now. The names begin after the alerts'
        // marks, which the selection takes in.
        assert!(
            buffer[(0, 3)]
                .style()
                .add_modifier
                .contains(Modifier::REVERSED)
        );
        let style = |y: u16| buffer[(4, y)].style();
        assert!(style(3).add_modifier.contains(Modifier::REVERSED));
        assert!(!style(4).add_modifier.contains(Modifier::REVERSED));
        assert!(style(5).add_modifier.contains(Modifier::BOLD));
    }

    #[test]
    fn the_strip_marks_what_was_new_and_n_shows_only_those_channels() {
        use crate::log::WallClock;
        use crate::log::tests::event;
        use ratatui::crossterm::event::{KeyCode, KeyEvent};
        let mut app = app_on_the_channels();
        app.log.set_clock(WallClock {
            stream_start: crate::log::tests::noon(),
            utc_offset_s: 0,
        });
        // LPD 17's bursts are usual; a new one at 57 s, between them.
        app.on_events(vec![Event {
            novelty: Some(sdr_detect::Verdict::New),
            ..event(57_000, 400, 475.0, 22.0)
        }]);
        let terminal = render(&app, 80, 24);
        let buffer = terminal.backend().buffer();
        // The mark after the alerts' place, and the column it was in.
        assert_eq!(buffer[(2, 3)].symbol(), "✦");
        assert_eq!(buffer[(2, 3)].fg, Color::Yellow);
        assert_eq!(buffer[(2, 4)].symbol(), " ");
        let yellow: Vec<u16> = (17..60)
            .filter(|&x| buffer[(x, 3)].fg == Color::Yellow)
            .collect();
        assert_eq!(yellow, [57]);
        insta::assert_snapshot!(terminal.backend());
        app.on_key(KeyEvent::from(KeyCode::Char('n')));
        insta::assert_snapshot!(render(&app, 80, 24).backend());
    }

    /// Two passes and a piece of 430–440 MHz: a carrier at 431 MHz in
    /// every one, a burst at 436.5 MHz in the first.
    fn app_on_the_panorama() -> App {
        use crate::panorama::tests::hop;
        let mut app = app();
        app.screen = Screen::Panorama;
        app.on_sweep(Some((430e6, 440e6)));
        for pass in 0..2u64 {
            for index in 0..5 {
                let low = 430.0 + 2.0 * index as f64;
                let signal = match index {
                    0 => Some((431.0, -40.0)),
                    3 if pass == 0 => Some((436.5, -55.0)),
                    _ => None,
                };
                let secs = pass as f64 * 0.6 + index as f64 * 0.1;
                app.on_hops(vec![hop(pass, index, low, signal, secs)]);
            }
        }
        app.on_hops(vec![hop(2, 0, 430.0, Some((431.0, -41.0)), 1.2)]);
        app
    }

    #[test]
    fn the_panorama_before_a_sweep_says_what_s_does() {
        let mut app = app();
        app.screen = Screen::Panorama;
        let text = render_text(&app, 80, 24);
        assert!(
            text.contains("Not swept yet: Space sweeps 430.000–440.000 MHz."),
            "{text}"
        );
        app.on_sweep(Some((430e6, 440e6)));
        let text = render_text(&app, 80, 24);
        assert!(
            text.contains("Sweeping 430.000–440.000 MHz: the first pieces"),
            "{text}"
        );
        // The status line tells the sweep in place of the frequency.
        let status = text.lines().last().unwrap();
        assert!(status.contains("sweeping 430.000–440.000 MHz"), "{status}");
    }

    #[test]
    fn the_panorama_names_a_band_of_the_table_and_takes_a_range_typed() {
        use ratatui::crossterm::event::{KeyCode, KeyEvent};
        let mut app = app_on_the_panorama();
        // 430–440 MHz is the 70 cm band.
        let text = render_text(&app, 80, 24);
        let header = text.lines().nth(1).unwrap();
        assert!(
            header.starts_with(" amateur 70 cm · 430.000–440.000 MHz · pass 2"),
            "{header}"
        );
        for key in ['f', '9', '0', '2', '-', '9'] {
            app.on_key(KeyEvent::from(KeyCode::Char(key)));
        }
        let text = render_text(&app, 80, 24);
        let header = text.lines().nth(1).unwrap();
        assert!(
            header.starts_with(" range or frequency 902-9▏  e.g. 430-440, MHz"),
            "{header}"
        );
    }

    #[test]
    fn the_panorama_shows_max_hold_busy_and_the_passes() {
        let app = app_on_the_panorama();
        insta::assert_snapshot!(render(&app, 80, 24).backend());
    }

    #[test]
    fn the_panorama_s_cursor_tells_its_frequency_level_and_how_busy() {
        use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
        let mut app = app_on_the_panorama();
        app.on_key(KeyEvent::from(KeyCode::Right));
        for _ in 0..10 {
            app.on_key(KeyEvent::new(KeyCode::Left, KeyModifiers::SHIFT));
        }
        for _ in 0..20 {
            app.on_key(KeyEvent::from(KeyCode::Right));
        }
        let text = render_text(&app, 160, 45);
        let header = text.lines().nth(1).unwrap();
        assert!(
            header.contains("pass 2 · 0.6 s a pass · sweeping"),
            "{header}"
        );
        assert!(header.contains("▲ 431.0"), "{header}");
        assert!(header.contains("-40.0 dBFS busy 100%"), "{header}");
        insta::assert_snapshot!(render(&app, 160, 45).backend());
    }

    #[test]
    fn rows_are_aligned_in_time_and_tell_share_and_silence() {
        let text = render_text(&app_on_the_channels(), 80, 24);
        let rows: Vec<&str> = text.lines().collect();
        assert_eq!(
            rows[1],
            " 4 channels, all of the band (a) · 1 s a column · the last 38 s · l listens"
        );
        // 38 columns: seconds 22 to 59, after the marks and what each
        // carries, told of one alone.
        // A 0.3 s burst every 5 s, the last at 55.2 s.
        assert!(
            rows[3].starts_with("    LPD 17       ?    ···▂····▂····▂····"),
            "{text}"
        );
        // No period is told before one is worked out.
        assert!(rows[3].ends_with("▂····          5.5%   4 s"), "{text}");
        // On from 10 s to 30 s.
        assert!(
            rows[4].starts_with("    433.700 MHz  ?    ████████····"),
            "{text}"
        );
        assert!(rows[4].ends_with("  21%  30 s"), "{text}");
        // On since 48.5 s and still.
        assert!(
            rows[5].ends_with("·▄███████████           30%   now"),
            "{text}"
        );
        assert!(rows[5].starts_with("    434.100 MHz  NFM  ···"), "{text}");
        // Never heard here.
        assert!(rows[2].starts_with("    a name too l ?    ·····"), "{text}");
        assert!(rows[2].ends_with("····            0%     —"), "{text}");
        assert!(
            rows[22].contains("−38 s") && rows[22].ends_with("now"),
            "{text}"
        );
        // The hidden channel took its event and has no row.
        assert!(
            !text.contains("spike") && !text.contains("433.920 MHz  "),
            "{text}"
        );
    }

    #[test]
    fn a_long_list_scrolls_to_keep_the_selection_in_view() {
        use crate::log::tests::event;
        let mut app = app();
        app.screen = Screen::Channels;
        app.on_events(
            (0..40)
                .map(|i| event(0, 40, f64::from(i) * 25.0, 20.0))
                .collect(),
        );
        let shown = |app: &App, khz: u32| {
            let label = format!("{:.3} MHz  ", 433.0 + f64::from(khz) / 1000.0);
            render_text(app, 80, 24).contains(&label)
        };
        // 20 rows of the 40.
        assert!(shown(&app, 0) && shown(&app, 475) && !shown(&app, 500));
        app.channels.move_selection(1);
        app.channels.move_selection(30);
        assert!(!shown(&app, 475) && shown(&app, 500) && shown(&app, 750));
        app.channels.move_selection(isize::MAX);
        assert!(shown(&app, 975) && shown(&app, 500) && !shown(&app, 475));
    }

    fn app_on_the_density() -> App {
        let mut app = app_with_signal();
        app.screen = Screen::Density;
        app
    }

    #[test]
    fn density_waits_for_samples() {
        let mut app = app();
        app.screen = Screen::Density;
        assert!(render_text(&app, 80, 24).contains("Waiting for samples…"));
        // A spectrum alone is not enough, nor a map of another one.
        let mut app = app_on_the_density();
        app.density = None;
        assert!(render_text(&app, 80, 24).contains("Waiting for samples…"));
    }

    #[test]
    fn density_at_the_minimum_size() {
        insta::assert_snapshot!(render(&app_on_the_density(), MIN_WIDTH, MIN_HEIGHT).backend());
    }

    #[test]
    fn density_with_a_cursor_on_the_burst_on_the_uconsole_screen() {
        let mut app = app_on_the_density();
        // 300 kHz above the centre of 1.024 MHz; on for the first of the
        // 2 s, which by now weighs a little less than the second.
        app.spectrum.cursor = Some(0.793);
        let terminal = render(&app, 160, 45);
        let text = render_text(&app, 160, 45);
        assert!(
            text.contains("cursor 434.22003 MHz  busy 49% of the time  half-life 30 s"),
            "{text}"
        );
        insta::assert_snapshot!(terminal.backend());
    }

    #[test]
    fn the_density_is_brightest_where_the_signal_always_is() {
        let app = app_on_the_density();
        let terminal = render(&app, 80, 24);
        let buffer = terminal.backend().buffer();
        // The carrier, as in the waterfall's test: always there, at the
        // top of the scale, on one level or two.
        let carrier = 5 + 22;
        let top = &buffer[(carrier, 2)];
        assert_eq!(top.symbol(), "▀");
        assert!(
            matches!(top.fg, Color::Rgb(255, g, _) if g > 235),
            "{top:?}"
        );
        // Between its level and the noise it never was: nothing is drawn.
        assert_eq!(buffer[(carrier + 6, 10)].symbol(), " ");
        // The noise is there all the time too.
        let noise = &buffer[(carrier + 6, 21)];
        assert_eq!(noise.symbol(), "▀");
        assert!(
            matches!(noise.fg, Color::Rgb(r, _, _) if r > 200),
            "{noise:?}"
        );
    }

    #[test]
    fn the_densitys_zoom_and_typing_are_the_spectrums() {
        let mut app = app_on_the_density();
        app.spectrum.zoom_in();
        app.spectrum.paused = true;
        let text = render_text(&app, 80, 24);
        assert!(text.contains("half-life 30 s  ×2  paused"), "{text}");
        assert!(
            text.contains("╵433.7 ") && !text.contains("╵433.6") && !text.contains("╵434.2"),
            "{text}"
        );
        app.input = Some("433.5".into());
        assert!(render_text(&app, 80, 24).contains("frequency 433.5▏ MHz · Enter tunes"));
        // A unit typed is the one it is in.
        app.input = Some("433500k".into());
        assert!(render_text(&app, 80, 24).contains("frequency 433500k▏ · Enter tunes"));
    }

    #[test]
    fn the_header_names_the_band_one_is_in() {
        // 433.92 MHz: the 433 MHz ISM band inside the amateurs' 70 cm.
        let mut app = app_with_signal();
        let text = render_text(&app, 80, 24);
        assert!(
            text.lines().nth(1).unwrap().ends_with("ISM 433 / LPD"),
            "{text}"
        );
        // The density shows the same piece of the air.
        app.screen = Screen::Density;
        let text = render_text(&app, 80, 24);
        assert!(
            text.lines().nth(1).unwrap().ends_with("ISM 433 / LPD"),
            "{text}"
        );
        // Not while a frequency is typed over the header.
        app.input = Some("433.5".into());
        assert!(!render_text(&app, 80, 24).contains("ISM 433"));
    }

    #[test]
    fn a_cursor_in_another_band_names_it() {
        // 1.024 MHz around 435 MHz: the middle is the amateurs' 70 cm,
        // the left edge is still ISM 433.
        let mut app = app_with_signal();
        let mut frame = app.spectrum.latest().unwrap().clone();
        frame.center_hz = 435e6;
        app.on_frame(frame, sdr_detect::Levels::default());
        app.spectrum.cursor = Some(0.5);
        let header = |app: &App| {
            render_text(app, 100, 24)
                .lines()
                .nth(1)
                .unwrap()
                .to_string()
        };
        assert!(header(&app).ends_with("amateur 70 cm"), "{}", header(&app));
        assert!(header(&app).contains(" MHz  -"), "{}", header(&app));
        app.spectrum.cursor = Some(0.1);
        assert!(
            header(&app).contains(" MHz  ISM 433 / LPD  -"),
            "{}",
            header(&app)
        );
        app.screen = Screen::Density;
        assert!(header(&app).ends_with("amateur 70 cm"), "{}", header(&app));
        // Between the bands there is nothing to say.
        let mut frame = app.spectrum.latest().unwrap().clone();
        frame.center_hz = 700e6;
        app.on_frame(frame, sdr_detect::Levels::default());
        app.screen = Screen::Spectrum;
        assert!(header(&app).ends_with("dBFS"), "{}", header(&app));
    }

    #[test]
    fn a_zoomed_view_names_its_magnification_and_marks_its_own_band() {
        let mut app = app_with_signal();
        app.spectrum.zoom_in();
        let text = render_text(&app, 80, 24);
        assert!(text.contains("×2"), "{text}");
        // Half of 1.024 MHz around 433.92.
        assert!(
            text.contains("╵433.7 ") && !text.contains("╵433.6") && !text.contains("╵434.2"),
            "{text}"
        );
    }

    /// The rows of the screen as text, without the last, the status line.
    fn above_the_status(text: &str) -> String {
        let rows: Vec<&str> = text.lines().collect();
        let words = rows[..rows.len() - 1].iter().map(|row| row.trim());
        words.collect::<Vec<_>>().join(" ")
    }

    #[test]
    fn a_message_is_told_whole_above_the_status_line_which_stays() {
        let mut app = app_with_signal();
        app.screen = Screen::Log;
        let words = "X again erases the 444 messages of ADS-B and its 4 devices, in the \
                     database too; what comes after is caught afresh";
        app.notice = Some(words.into());
        for (width, height) in [(80, 24), (100, 24), (160, 45)] {
            let text = render_text(&app, width, height);
            assert!(above_the_status(&text).contains(words), "{text}");
            let status = text.lines().last().unwrap();
            assert!(status.contains("│ rx 2.398 MS/s"), "{text}");
            assert!(status.ends_with("q quit"), "{text}");
        }
        // What went wrong comes before what was done.
        app.done = Some("IQ saved: burst (0.14 s)".into());
        assert!(!render_text(&app, 80, 24).contains("IQ saved"));
        app.notice = None;
        let text = render_text(&app, 80, 24);
        assert!(text.contains("\n IQ saved: burst (0.14 s)\n"), "{text}");
    }

    #[test]
    fn a_message_is_seen_while_listening_to_a_receiver_with_a_long_name() {
        use ratatui::crossterm::event::{KeyCode, KeyEvent};
        let mut app = app_with_signal();
        app.source.description = "rtl-sdr r820t, 29.7 dB".into();
        app.on_key(KeyEvent::from(KeyCode::Char('l')));
        app.on_key(KeyEvent::from(KeyCode::Char('5')));
        app.on_key(KeyEvent::from(KeyCode::Char('w')));
        let text = render_text(&app, 80, 24);
        assert!(text.contains("\n select an event first: ↑ ↓\n"), "{text}");
        // A question says how to say no.
        app.on_events(vec![crate::log::tests::event(0, 50, 100.0, 20.0)]);
        app.on_key(KeyEvent::from(KeyCode::Char('X')));
        let text = render_text(&app, 80, 24);
        assert!(text.contains("Esc: no"), "{text}");
    }

    #[test]
    fn every_screen_is_drawn_in_the_smallest_terminal_and_none_below_it() {
        for screen in Screen::ALL {
            let mut app = app_with_signal();
            app.screen = screen;
            app.input = (screen == Screen::Spectrum).then(|| "433.9".into());
            let text = render_text(&app, MIN_WIDTH, MIN_HEIGHT);
            assert!(text.starts_with("1 Spectrum"), "{text}");
            assert!(text.contains("8 Decoders"), "{text}");
            for (width, height) in [(MIN_WIDTH - 1, MIN_HEIGHT), (MIN_WIDTH, MIN_HEIGHT - 1)] {
                let text = render_text(&app, width, height);
                assert!(text.contains("needs at least 79×20"), "{text}");
            }
        }
    }

    #[test]
    fn the_open_screens_tab_is_black_on_its_colour_in_any_palette() {
        let terminal = render(&app(), 80, 24);
        let cell = &terminal.backend().buffer()[(2, 0)];
        assert_eq!((cell.fg, cell.bg), (Color::Rgb(0, 0, 0), Color::Cyan));
    }

    #[test]
    fn a_frequency_being_typed_is_seen_on_every_screen() {
        for screen in Screen::ALL {
            let mut app = app_with_signal();
            app.screen = screen;
            app.input = Some("145.5".into());
            let text = render_text(&app, MIN_WIDTH, MIN_HEIGHT);
            assert!(text.contains("frequency 145.5▏"), "{text}");
        }
    }

    #[test]
    fn a_rate_short_of_the_source_s_is_told_beside_it() {
        let mut app = app();
        app.status.rate = 1_920_000.0;
        let text = render_text(&app, 80, 24);
        assert!(text.contains("rx 1.920 MS/s of 2.400 MS/s"), "{text}");
        // A sweep's retunes take time in which nothing comes.
        app.on_sweep(Some((430e6, 440e6)));
        assert!(!render_text(&app, 80, 24).contains(" of 2.400"));
        // Before the first samples there is nothing to be short of.
        app.on_sweep(None);
        app.status.rate = 0.0;
        assert!(!render_text(&app, 80, 24).contains(" of 2.400"));
    }

    #[test]
    fn a_device_s_words_cut_short_end_in_dots_and_an_aircraft_has_room_for_all() {
        use crate::decoders::tests::{message, view};
        use sdr_decode::bridge::DecoderUpdate;
        let mut app = app();
        app.screen = Screen::Decoders;
        app.decoders = view(200);
        let fields = [
            ("flight", "CRUISE2"),
            ("altitude_ft", "36089"),
            ("speed_kt", "480"),
            ("track_deg", "65"),
            ("vertical_rate_fpm", "-1200"),
        ];
        let plane = message("ADS-B", "a00002", 150.0, &fields);
        app.decoders.on_update(DecoderUpdate::Message(plane));
        app.decoders.set_decoder(sdr_decode::bridge::Decoder::Adsb);
        let row = |width| {
            let text = render_text(&app, width, 24);
            let row = text.lines().find(|line| line.starts_with("a00002 "));
            row.unwrap().to_string()
        };
        assert!(row(160).ends_with("65°  -1200 ft/min"), "{}", row(160));
        let narrow = row(79);
        assert!(narrow.ends_with('…'), "{narrow}");
        assert!(narrow.contains("CRUISE2  36089 ft  480 kt"), "{narrow}");
    }

    #[test]
    fn a_narrow_status_line_lets_go_of_the_rate_before_what_matters() {
        use ratatui::crossterm::event::{KeyCode, KeyEvent};
        let mut app = app_with_signal();
        app.source.description = "rtl-sdr r820t, 29.7 dB".into();
        app.on_key(KeyEvent::from(KeyCode::Char('l')));
        app.status.clipped = 0.127;
        let status = |app: &App, width| {
            let text = render_text(app, width, 24);
            text.lines().last().unwrap().to_string()
        };
        let wide = status(&app, 160);
        assert!(wide.contains("│ rx 2.398 MS/s · clip 13%"), "{wide}");
        let narrow = status(&app, 80);
        assert!(narrow.contains("♪ auto NFM 433.92000 MHz"), "{narrow}");
        assert!(narrow.contains("clip 13%"), "{narrow}");
        assert!(!narrow.contains("MS/s"), "{narrow}");
        assert!(narrow.ends_with("? help  q quit"), "{narrow}");
        // An error is told before everything.
        app.status.state = SourceState::Failed("usb device not found".into());
        let narrow = status(&app, 80);
        assert!(narrow.contains("error: usb device not found"), "{narrow}");
    }

    #[test]
    fn overload_and_lost_samples_are_told_beside_the_rate() {
        let mut app = app();
        let text = render_text(&app, 100, 24);
        assert!(!text.contains("clip") && !text.contains("lost"), "{text}");
        // A few clipped peaks are not worth a word.
        app.status.clipped = 0.0004;
        assert!(!render_text(&app, 100, 24).contains("clip"));
        app.status.clipped = 0.004;
        app.status.lost = 1_200_000;
        let text = render_text(&app, 100, 24);
        assert!(
            text.contains("rx 2.398 MS/s · clip 0.4% · lost 0.50 s"),
            "{text}"
        );
        app.status.clipped = 0.127;
        assert!(render_text(&app, 100, 24).contains("· clip 13% ·"));
        let terminal = render(&app, 100, 24);
        let buffer = terminal.backend().buffer();
        let x = (0..100)
            .find(|&x| buffer[(x, 23)].symbol() == "c" && buffer[(x + 1, 23)].symbol() == "l")
            .unwrap();
        assert_eq!(buffer[(x, 23)].fg, Color::Red);
        // They stay when the stream has ended.
        app.status.state = SourceState::Ended;
        assert!(render_text(&app, 100, 24).contains("ended · clip 13% · lost 0.50 s"));
    }

    #[test]
    fn an_alert_is_told_before_the_help_brightly_then_dimly() {
        let mut app = app();
        let alert = |secs: f64| Alert {
            rule: "gate".into(),
            record: false,
            band: (433.9e6, 434.0e6),
            number: 1,
            event: Event {
                start: Duration::from_secs_f64(secs - 0.5),
                duration: Duration::from_millis(500),
                low_hz: 433.9e6,
                high_hz: 433.91e6,
                peak_hz: 433.905e6,
                peak_dbfs: -40.0,
                above_floor_db: 30.0,
                novelty: None,
            },
        };
        assert!(app.on_alerts(&[alert(1.0), alert(2.0)]));
        let text = render_text(&app, 80, 24);
        let status = text.lines().last().unwrap();
        assert!(status.ends_with(" ! gate ×2  ? help  q quit"), "{status}");
        let colours = |app: &App| {
            let terminal = render(app, 80, 24);
            let buffer = terminal.backend().buffer();
            let x = (0..80).find(|&x| buffer[(x, 23)].symbol() == "!").unwrap();
            (buffer[(x, 23)].fg, buffer[(x, 23)].bg)
        };
        assert_eq!(colours(&app), (Color::White, Color::Red));
        app.alerts.set_now(Duration::from_secs(12));
        assert_eq!(colours(&app), (Color::Red, Color::Reset));
    }

    #[test]
    fn the_waterfall_is_brighter_where_the_carrier_is() {
        let app = app_with_signal();
        let terminal = render(&app, 80, 24);
        let buffer = terminal.backend().buffer();
        let luma = |x: u16, y: u16| match buffer[(x, y)].fg {
            Color::Rgb(r, g, b) => u32::from(r) + u32::from(g) + u32::from(b),
            other => panic!("{other:?} at {x},{y}"),
        };
        // The carrier is 200 kHz below the centre of 1.024 MHz: 30.5% of
        // the 75 plot columns after the 5 of the gutter.
        let carrier = 5 + 22;
        let y = 20;
        assert_eq!(buffer[(carrier, y)].symbol(), "▀");
        assert!(luma(carrier, y) > luma(carrier - 6, y) + 150);
        assert!(luma(carrier, y) > luma(carrier + 6, y) + 150);
        // The noise itself stays dark, so weak signals stand out.
        assert!(luma(carrier - 6, y) < 100, "{}", luma(carrier - 6, y));
    }

    #[test]
    fn the_detectors_threshold_is_a_dotted_line_behind_the_bars() {
        let app = app_with_signal();
        let terminal = render(&app, 80, 24);
        let buffer = terminal.backend().buffer();
        // Noise at -78 dBFS a bin under a scale from -80: the threshold,
        // 8 dB over the floor, is 10 dB up the 50 dB of 8 rows — in the
        // second row from the bottom, past its middle.
        let y = 8;
        let quiet = 5 + 10;
        assert_eq!(buffer[(quiet, y)].symbol(), "⠒");
        assert_eq!(buffer[(quiet, y)].fg, Color::Rgb(160, 100, 50));
        // The carrier's bar stands in front of it.
        let carrier = 5 + 22;
        assert_eq!(buffer[(carrier, y)].symbol(), "█");
        // The line goes on over what max hold kept of the burst.
        let burst = 5 + 59;
        assert_eq!(buffer[(burst, y)].symbol(), "⠒");
        assert_eq!(buffer[(burst, y)].bg, Color::Rgb(70, 70, 80));
    }

    #[test]
    fn the_header_says_how_far_over_the_floor_the_peak_is() {
        let text = render_text(&app_with_signal(), 80, 24);
        assert!(
            text.contains("peak 433.720 MHz  -30.0 dBFS  +48 dB above floor"),
            "{text}"
        );
        let mut app = app_with_signal();
        app.spectrum.cursor = Some(0.9);
        let text = render_text(&app, 80, 24);
        assert!(text.contains("dBFS  +"), "{text}");
        assert!(text.contains(" dB above floor"), "{text}");
    }

    fn app_with_events() -> App {
        use crate::log::tests::event;
        let mut app = app();
        app.screen = Screen::Log;
        app.log.on_events([
            event(2_040, 307, 1_200.0, 46.2),
            event(4_080, 45, 425.0, 13.4),
            event(4_130, 10, 602.0, 8.7),
            event(4_180, 41, 350.0, 11.9),
            event(64_500, 2_300, 924.5, 21.0),
        ]);
        app.log.set_open(vec![event(0, 3_725_000, 500.0, 40.3)]);
        app
    }

    #[test]
    fn the_log_lists_events_newest_first_under_their_counts() {
        insta::assert_snapshot!(render(&app_with_events(), 80, 24).backend());
    }

    #[test]
    fn a_log_with_a_clock_shows_the_date_and_time_of_day_at_the_minimum_size() {
        use crate::log::WallClock;
        use crate::log::tests::{event, noon};
        use std::time::Duration;
        let mut app = app();
        app.screen = Screen::Log;
        app.log.set_clock(WallClock {
            stream_start: noon(),
            utc_offset_s: 7200,
        });
        app.log.on_events([event(64_500, 2_300, 924.5, 21.0)]);
        app.log.set_open(vec![event(0, 3_725_000, 500.0, 40.3)]);
        app.log.load_history([(
            noon() - Duration::from_secs(86_400),
            event(2_040, 307, 1_200.0, 46.2),
        )]);
        insta::assert_snapshot!(render(&app, MIN_WIDTH, MIN_HEIGHT).backend());
    }

    #[test]
    fn an_event_a_decoder_read_is_marked_with_its_device_on_the_uconsole_screen() {
        use crate::decoders::tests::message;
        use crate::log::tests::event;
        use sdr_decode::bridge::DecoderUpdate;
        let mut app = app();
        app.screen = Screen::Log;
        app.log.on_events([
            event(18_300, 120, 905.0, 24.0),
            event(18_310, 45, 225.0, 31.0),
            event(22_420, 110, 910.0, 26.0),
        ]);
        for (start_s, khz) in [(18.316, 905.0), (22.436, 910.0)] {
            let mut tyre = message("Toyota", "d78481b0", start_s, &[]);
            tyre.freq_hz = Some(433e6 + khz * 1e3);
            app.on_decoder(DecoderUpdate::Message(tyre));
        }
        let text = render_text(&app, 160, 45);
        let rows: Vec<&str> = text
            .lines()
            .filter(|line| line.contains(" dBFS "))
            .collect();
        assert_eq!(rows.len(), 3, "{text}");
        assert!(rows[0].ends_with("+26.0 dB  Toyota d78481b0"), "{text}");
        assert!(rows[1].ends_with("+31.0 dB"), "{text}");
        assert!(rows[2].ends_with("+24.0 dB  Toyota d78481b0"), "{text}");
    }

    #[test]
    fn new_events_are_marked_and_counted_and_n_shows_only_them() {
        use crate::log::WallClock;
        use crate::log::tests::{event, noon};
        use ratatui::crossterm::event::{KeyCode, KeyEvent};
        use sdr_detect::Verdict;
        use std::time::Duration;
        let judged = |verdict, event: Event| Event {
            novelty: Some(verdict),
            ..event
        };
        let mut app = app();
        app.screen = Screen::Log;
        app.log.set_clock(WallClock {
            stream_start: noon(),
            utc_offset_s: 7200,
        });
        app.log.load_history([(
            noon() - Duration::from_secs(86_400),
            judged(Verdict::New, event(2_040, 307, 1_200.0, 46.2)),
        )]);
        app.log.on_events([
            judged(Verdict::Usual, event(51_000, 48, 475.0, 18.0)),
            judged(Verdict::New, event(52_700, 307, 1_200.0, 44.8)),
            judged(Verdict::Learning, event(60_300, 46, 925.0, 21.0)),
            event(64_500, 10, 924.5, 11.0),
        ]);
        app.log.set_open(vec![event(0, 3_725_000, 500.0, 40.3)]);
        let terminal = render(&app, 80, 24);
        // The mark is yellow, as is the count of the new.
        let buffer = terminal.backend().buffer();
        assert_eq!(buffer[(0, 5)].symbol(), "✦");
        assert_eq!(buffer[(0, 5)].fg, Color::Yellow);
        assert_eq!(buffer[(36, 1)].fg, Color::Yellow);
        insta::assert_snapshot!(terminal.backend());
        app.on_key(KeyEvent::from(KeyCode::Char('n')));
        insta::assert_snapshot!(render(&app, 80, 24).backend());
    }

    /// The log with its newest row selected and that event's picture: a
    /// burst in the middle of 80 ms, low in a band of 4 kHz.
    fn app_with_a_picture() -> App {
        use crate::fragment::tests::fragment;
        use crate::log::tests::event;
        use ratatui::crossterm::event::{KeyCode, KeyEvent};
        let mut app = app();
        app.screen = Screen::Log;
        app.log
            .on_events([event(500, 50, 100.0, 20.0), event(1_020, 40, 102.0, 48.0)]);
        app.on_key(KeyEvent::from(KeyCode::Down));
        app.on_picture(&event(1_020, 40, 102.0, 48.0), Some(fragment()));
        app
    }

    #[test]
    fn the_selected_event_has_its_picture_under_the_list() {
        insta::assert_snapshot!(render(&app_with_a_picture(), 80, 24).backend());
    }

    #[test]
    fn the_picture_is_bright_where_and_when_the_event_was() {
        let terminal = render(&app_with_a_picture(), 80, 24);
        let buffer = terminal.backend().buffer();
        let luma = |color| match color {
            Color::Rgb(r, g, b) => u32::from(r) + u32::from(g) + u32::from(b),
            other => panic!("{other:?}"),
        };
        // 68 columns after the gutter of 12, and 6 rows from row 16 — 12
        // pixels up the band. The burst fills the middle half of the
        // time and the third quarter of the band from the top: pixels 6
        // to 8, the fourth row and the upper half of the fifth.
        let (middle, early) = (12 + 34, 12 + 5);
        assert!(luma(buffer[(middle, 19)].fg) > 300);
        assert!(luma(buffer[(middle, 19)].bg) > 300);
        assert!(luma(buffer[(middle, 20)].fg) > 300);
        assert!(luma(buffer[(middle, 20)].bg) < 100);
        assert!(luma(buffer[(middle, 16)].fg) < 100);
        assert!(luma(buffer[(early, 19)].fg) < 100);
        // The event's start and end are marked under it.
        assert_eq!(buffer[(12 + 17, 22)].symbol(), "▲");
        assert_eq!(buffer[(12 + 51, 22)].symbol(), "▲");
    }

    #[test]
    fn a_picture_that_is_gone_or_on_its_way_says_so() {
        use crate::log::tests::event;
        let mut app = app_with_a_picture();
        app.on_picture(&event(1_020, 40, 102.0, 48.0), None);
        let text = render_text(&app, 80, 24);
        assert!(
            text.contains("The samples of this event are no longer held."),
            "{text}"
        );
    }

    #[test]
    fn a_held_log_marks_the_selected_row_and_says_how_to_let_go() {
        let mut app = app_with_events();
        app.log.move_selection(1);
        app.log.move_selection(1);
        let terminal = render(&app, 100, 24);
        let buffer = terminal.backend().buffer();
        let reversed = |y: u16| buffer[(10, y)].modifier.contains(Modifier::REVERSED);
        // Tabs, counts, column names, then the rows.
        assert!(!reversed(3) && reversed(4) && !reversed(5));
        let text = render_text(&app, 100, 24);
        assert!(text.contains("held, 0 more — Esc follows again"), "{text}");
    }

    #[test]
    fn a_long_log_scrolls_to_keep_the_selection_in_sight() {
        use crate::log::tests::event;
        let mut app = app();
        app.screen = Screen::Log;
        app.log
            .on_events((0..100).map(|i| event(i * 1000, 50, 100.0, 20.0)));
        app.log.move_selection(1);
        let text = render_text(&app, 80, 24);
        // 20 rows fit: the newest, 1:39, down to 1:20.
        assert!(
            text.contains("1:39.00") && text.contains("1:20.00"),
            "{text}"
        );
        assert!(!text.contains("1:19.00"), "{text}");
        app.log.move_selection(25);
        let text = render_text(&app, 80, 24);
        assert!(
            text.contains("1:14.00") && text.contains("1:33.00"),
            "{text}"
        );
        assert!(
            !text.contains("1:34.00") && !text.contains("1:13.00"),
            "{text}"
        );
    }

    #[test]
    fn an_empty_log_says_what_it_waits_for() {
        let mut app = app();
        app.screen = Screen::Log;
        app.log.raise_filter();
        let text = render_text(&app, 80, 24);
        assert!(text.contains("No events above +11 dB yet."), "{text}");
        assert!(text.contains("0 events · 0 hidden below +11 dB"), "{text}");
    }

    #[test]
    fn help_over_the_log_screen() {
        let mut app = app();
        app.screen = Screen::Log;
        app.help = true;
        insta::assert_snapshot!(render(&app, 80, 24).backend());
    }

    #[test]
    fn a_failed_source_on_the_uconsole_screen() {
        let mut app = app();
        app.screen = Screen::Panorama;
        app.status.state = SourceState::Failed("usb device not found".into());
        insta::assert_snapshot!(render(&app, 160, 45).backend());
    }

    /// The decoders' screen with a remote, a weather sensor and a tyre
    /// heard over the last hour, now 14:30 + 3600 s.
    fn decoders_app() -> App {
        use crate::decoders::tests::{NOON, message, view};
        use sdr_decode::bridge::DecoderUpdate;
        let mut app = app();
        app.screen = Screen::Decoders;
        app.decoders = view(3600);
        app.decoders.on_update(DecoderUpdate::Listening {
            decoder: sdr_decode::bridge::Decoder::Rtl433,
            center_hz: 433.92e6,
            rate: 300e3,
        });
        let tower = [
            ("battery_ok", "1"),
            ("temperature_C", "23.4"),
            ("humidity", "61"),
            ("mic", "CHECKSUM"),
        ];
        for minute in (0..60).step_by(2) {
            let start_s = f64::from(minute) * 60.0 + 17.0;
            let message = message("Acurite-Tower", "3821", start_s, &tower);
            app.decoders.on_update(DecoderUpdate::Message(message));
        }
        let remote = [("cmd", "97"), ("tristate", "ZZXX0110ZX0Z")];
        for start_s in [1_000.0, 1_007.0, 3_500.0] {
            let message = message("Generic-Remote", "23100", start_s, &remote);
            app.decoders.on_update(DecoderUpdate::Message(message));
        }
        let tyre = [
            ("type", "TPMS"),
            ("pressure_kPa", "230"),
            ("temperature_C", "19"),
        ];
        let mut message = message("Schrader", "1F2C9A", 2_200.0, &tyre);
        message.freq_hz = Some(433.881e6);
        app.decoders.on_update(DecoderUpdate::Message(message));
        assert_eq!(app.decoders.now(), NOON + 3600);
        app
    }

    #[test]
    fn the_decoders_on_the_uconsole_screen() {
        let app = decoders_app();
        insta::assert_snapshot!(render(&app, 160, 45).backend());
    }

    #[test]
    fn the_decoders_with_a_device_selected_at_the_minimum_size() {
        let mut app = decoders_app();
        app.decoders.move_selection(1);
        app.decoders.move_selection(1);
        insta::assert_snapshot!(render(&app, MIN_WIDTH, MIN_HEIGHT).backend());
    }

    #[test]
    fn a_long_page_is_shown_whole_in_the_feed_wrapped_under_its_text() {
        use crate::decoders::tests::message;
        use sdr_decode::bridge::DecoderUpdate;
        let mut app = decoders_app();
        let text = "the pump of the second floor stops at 14:00 for an hour; \
                    the water of the building is off meanwhile, call 0123 for \
                    anything urgent and the caretaker for the rest";
        let page = message("POCSAG", "2000043", 3_550.0, &[("message", text)]);
        app.decoders.on_update(DecoderUpdate::Message(page));
        app.decoders
            .set_decoder(sdr_decode::bridge::Decoder::Pocsag);
        let shown = render(&app, 80, 24);
        let screen: String = (shown.backend().buffer().content.chunks(80))
            .map(|row| row.iter().map(|cell| cell.symbol()).collect::<String>())
            .collect::<Vec<_>>()
            .join("\n");
        for word in ["pump", "urgent", "caretaker", "rest"] {
            assert!(screen.contains(word), "{word} not on the screen");
        }
        insta::assert_snapshot!(shown.backend());
    }

    #[test]
    fn with_a_fix_a_ship_s_row_tells_how_far_it_is() {
        use crate::decoders::tests::{NOON, message, view};
        use crate::gps::tests::{GPS_MS, fix};
        use sdr_decode::bridge::DecoderUpdate;
        use sdr_gps::Mode;
        let mut app = app();
        app.screen = Screen::Decoders;
        app.decoders = view(200);
        let fields = [
            ("shipname", "ILAN I"),
            ("speed_kt", "12.5"),
            ("latitude", "32.82"),
            ("longitude", "34.99"),
        ];
        let ship = message("AIS", "636021575", 150.0, &fields);
        app.decoders.on_update(DecoderUpdate::Message(ship));
        app.decoders.set_decoder(sdr_decode::bridge::Decoder::Ais);
        let row = |app: &App| {
            let text = render_text(app, 160, 24);
            let row = text
                .lines()
                .find(|line| line.starts_with("636021575 "))
                .unwrap();
            row.to_string()
        };
        assert!(
            row(&app).ends_with("ILAN I  12.5 kt  32.82°  34.99°"),
            "{}",
            row(&app)
        );
        app.set_wall_clock(NOON + 200);
        app.on_gps(fix(Mode::ThreeD), GPS_MS);
        assert!(
            row(&app).ends_with("ILAN I  1.1 km away  12.5 kt  32.82°  34.99°"),
            "{}",
            row(&app)
        );
        // The place is the first to be cut short, not the distance.
        let text = render_text(&app, MIN_WIDTH, MIN_HEIGHT);
        assert!(text.contains("ILAN I  1.1 km away  12.5 kt"), "{text}");
        // A fix gone stale measures nothing.
        app.set_wall_clock(NOON + 206);
        assert!(
            row(&app).ends_with("ILAN I  12.5 kt  32.82°  34.99°"),
            "{}",
            row(&app)
        );
    }

    #[test]
    fn a_car_s_tyres_are_one_row_and_its_feed_names_each() {
        use crate::decoders::tests::{message, view};
        use sdr_decode::bridge::DecoderUpdate;
        let mut app = app();
        app.screen = Screen::Decoders;
        app.decoders = view(200);
        for (id, start_s, kpa) in [
            ("413468be", 10.0, "249.5"),
            ("413468e2", 13.0, "251.25"),
            ("413468da", 30.0, "250"),
            ("413468c0", 38.0, "248.75"),
        ] {
            let fields = [("type", "TPMS"), ("pressure_kPa", kpa)];
            let tyre = message("Hyundai-VDO", id, start_s, &fields);
            app.decoders.on_update(DecoderUpdate::Message(tyre));
        }
        app.decoders.move_selection(1);
        let text = render_text(&app, 160, 24);
        let row = text
            .lines()
            .find(|line| line.contains("Hyundai-VDO  "))
            .unwrap();
        assert!(row.starts_with("Hyundai-VDO         413468··"), "{text}");
        assert!(row.ends_with("×4  type TPMS  248.75 kPa"), "{text}");
        assert!(text.contains("\n ── Hyundai-VDO 413468·· ×4\n"), "{text}");
        assert!(
            text.contains("413468c0  type TPMS  pressure_kPa 248.75"),
            "{text}"
        );
        assert!(
            text.contains("413468be  type TPMS  pressure_kPa 249.5"),
            "{text}"
        );
    }

    #[test]
    fn on_144_8_mhz_the_decoders_say_direwolf_hears() {
        use crate::decoders::{DecodersView, Link};
        let mut app = app();
        app.screen = Screen::Decoders;
        app.decoders = DecodersView::new(Link::Listening {
            decoder: sdr_decode::bridge::Decoder::Aprs,
            center_hz: 144.8e6,
            rate: 24e3,
        });
        let text = render_text(&app, 100, 24);
        assert!(text.contains(" APRS · 144.800 MHz · 0 devices"), "{text}");
        assert!(
            text.contains("No station heard yet. direwolf hears 144.800 MHz"),
            "{text}"
        );
    }

    #[test]
    fn on_162_mhz_the_decoders_say_ais_catcher_hears() {
        use crate::decoders::{DecodersView, Link};
        let mut app = app();
        app.screen = Screen::Decoders;
        app.decoders = DecodersView::new(Link::Listening {
            decoder: sdr_decode::bridge::Decoder::Ais,
            center_hz: 162e6,
            rate: 96e3,
        });
        let text = render_text(&app, 100, 24);
        assert!(text.contains(" AIS · 162.000 MHz · 0 devices"), "{text}");
        assert!(
            text.contains("No ship heard yet. AIS-catcher hears 161.975 and 162.025 MHz"),
            "{text}"
        );
    }

    #[test]
    fn the_decoders_say_where_rtl_433_hears_or_why_not() {
        use crate::decoders::{DecodersView, Link};
        let mut app = app();
        app.screen = Screen::Decoders;
        app.decoders = DecodersView::new(Link::Listening {
            decoder: sdr_decode::bridge::Decoder::Rtl433,
            center_hz: 433.92e6,
            rate: 300e3,
        });
        let text = render_text(&app, 100, 24);
        assert!(
            text.contains(" rtl_433 · 433.920 MHz ± 125 kHz · 0 devices, 0 messages in 24 h"),
            "{text}"
        );
        assert!(
            text.contains("Nothing decoded yet. rtl_433 hears 433.920 MHz ± 125 kHz"),
            "{text}"
        );
        let why = "rtl_433 is not installed: sudo apt install rtl-433";
        app.decoders.link = Link::Stopped(why.into());
        app.decoders.behind_s = 3;
        let text = render_text(&app, 160, 24);
        assert!(text.contains(&format!("\n {why} · 0 devices")), "{text}");
        assert!(text.contains("behind: 3 s of samples left out"), "{text}");
        assert!(
            text.contains(&format!(" {why}. Tuned to 1090 MHz")),
            "{text}"
        );
        // AIS-catcher's why is its own.
        let missing = sdr_decode::bridge::Decoder::Ais.missing(sdr_core::System::here());
        app.decoders.link = Link::Stopped(missing.into());
        let text = render_text(&app, 160, 24);
        assert!(text.contains("\n AIS-catcher is not installed"), "{text}");
        app.decoders.link = Link::Off;
        let text = render_text(&app, 100, 24);
        assert!(
            text.contains("rtl_433 is off: started with --no-rtl433."),
            "{text}"
        );
        // Without a receiver there is nothing to decode.
        app.status.state = SourceState::Off;
        let text = render_text(&app, 100, 24);
        assert!(!text.contains("rtl_433 is off"), "{text}");
    }

    #[test]
    fn v_shows_the_devices_on_a_map_with_the_cities_and_the_scale() {
        use crate::decoders::tests::message;
        use sdr_decode::bridge::DecoderUpdate;
        let mut app = decoders_app();
        for (id, name, latitude, longitude) in [
            ("738de0", "DEMO1", "48.95", "2.45"),
            ("738de1", "DEMO2", "49.60", "0.05"),
        ] {
            let fields = [
                ("latitude", latitude),
                ("longitude", longitude),
                ("flight", name),
            ];
            let message = message("ADS-B", id, 3_590.0, &fields);
            app.decoders.on_update(DecoderUpdate::Message(message));
        }
        for id in ["738de2", "738de3", "738de4"] {
            let message = message("ADS-B", id, 3_580.0, &[("altitude_ft", "35000")]);
            app.decoders.on_update(DecoderUpdate::Message(message));
        }
        app.decoders.set_decoder(sdr_decode::bridge::Decoder::Adsb);
        press_key(&mut app, 'v');
        let text = render_text(&app, 80, 24);
        // A source's name is a cell right of it: the map shows between.
        for shown in [
            "▲▀DEMO1",
            "▲▀DEMO2",
            "·Rouen",
            "50 km",
            "3 more tell no position",
        ] {
            assert!(text.contains(shown), "{shown} not in\n{text}");
        }
        // Closer, around the selected: the time axis's scale stays, the
        // map's changes.
        app.decoders.move_selection(1);
        press_key(&mut app, '+');
        let text = render_text(&app, 80, 24);
        assert!(text.contains("20 km"), "{text}");
        assert_eq!(app.decoders.seconds_per_column(), 60);
        insta::assert_snapshot!(render(&app, 80, 24).backend());
        press_key(&mut app, 'v');
        assert!(render_text(&app, 80, 24).contains("738de4"));
    }

    #[test]
    fn the_map_tells_where_an_aircraft_goes_how_high_it_is_and_where_it_was() {
        use crate::decoders::tests::message;
        use ratatui::buffer::Buffer;
        use sdr_decode::bridge::DecoderUpdate;
        let mut app = decoders_app();
        app.decoders.set_decoder(sdr_decode::bridge::Decoder::Adsb);
        // West of where it is now, and lower.
        for (start_s, longitude, altitude) in [(3_500.0, "2.05", "0"), (3_590.0, "2.45", "32809")] {
            let fields = [
                ("latitude", "48.95"),
                ("longitude", longitude),
                ("altitude_ft", altitude),
                ("speed_kt", "486"),
                ("track_deg", "0"),
                ("flight", "DEMO1"),
            ];
            let message = message("ADS-B", "738de0", start_s, &fields);
            app.decoders.on_update(DecoderUpdate::Message(message));
        }
        press_key(&mut app, 'v');
        let color = |buffer: &Buffer, (x, y): (u16, u16)| match buffer[(x, y)].fg {
            Color::Rgb(r, g, _) => (r, g),
            other => panic!("{other:?}"),
        };
        let braille = |buffer: &Buffer, (x, y): (u16, u16)| {
            let symbol = buffer[(x, y)].symbol().chars().next().unwrap();
            ('\u{2801}'..='\u{28ff}').contains(&symbol)
        };
        let find = |buffer: &Buffer, symbol: &str| {
            (0..24)
                .flat_map(|y| (0..80).map(move |x| (x, y)))
                .find(|&at| buffer[at].symbol() == symbol)
                .unwrap()
        };
        let buffer = render(&app, 80, 24).backend().buffer().clone();
        let (x, y) = find(&buffer, "▲");
        // Ten kilometres up: green. North of it its vector, light blue.
        assert_eq!(color(&buffer, (x, y)), (70, 220));
        assert!(braille(&buffer, (x, y - 1)));
        assert_eq!(color(&buffer, (x, y - 1)), (110, 210));
        // West of it where it came from, red and dimmer.
        assert!(braille(&buffer, (x - 3, y)));
        assert_eq!(color(&buffer, (x - 3, y)), (156, 45));
        assert!(render_text(&app, 80, 24).contains(" 0 ██████████ 10 km up"));
        // t: no trail, the vector stays.
        press_key(&mut app, 't');
        let buffer = render(&app, 80, 24).backend().buffer().clone();
        assert!(!braille(&buffer, (x - 3, y)) && braille(&buffer, (x, y - 1)));
    }

    #[test]
    fn a_name_goes_beside_a_vector_not_over_it() {
        use crate::decoders::tests::message;
        use sdr_decode::bridge::DecoderUpdate;
        let mut app = decoders_app();
        app.decoders.set_decoder(sdr_decode::bridge::Decoder::Ais);
        let fields = [
            ("latitude", "32.85"),
            ("longitude", "34.9"),
            ("speed_kt", "20"),
            ("course_deg", "90"),
            ("shipname", "SEA STAR"),
        ];
        let message = message("AIS", "211000001", 3_590.0, &fields);
        app.decoders.on_update(DecoderUpdate::Message(message));
        press_key(&mut app, 'v');
        let text = render_text(&app, 80, 24);
        assert!(text.contains("SEA STAR▀◆"), "{text}");
        // A ship tells no altitude: no scale of them.
        assert!(!text.contains("10 km up"), "{text}");
    }

    #[test]
    fn the_map_tells_its_mode_and_the_sources_out_of_sight() {
        use crate::decoders::tests::message;
        use sdr_decode::bridge::DecoderUpdate;
        let mut app = decoders_app();
        app.decoders.set_decoder(sdr_decode::bridge::Decoder::Adsb);
        press_key(&mut app, 'v');
        let heard = |app: &mut App, id: &str, latitude: &str| {
            let fields = [("latitude", latitude), ("longitude", "2.45")];
            let message = message("ADS-B", id, 3_590.0, &fields);
            app.decoders.on_update(DecoderUpdate::Message(message));
            render_text(app, 80, 24)
        };
        let text = heard(&mut app, "738de0", "48.95");
        assert!(!text.contains("out of sight"), "{text}");
        assert!(!text.contains(" auto "), "{text}");
        let text = heard(&mut app, "738de1", "44.0");
        assert!(text.contains(" 1 out of sight "), "{text}");
        press_key(&mut app, 'F');
        let text = render_text(&app, 80, 24);
        assert!(text.contains(" auto "), "{text}");
        assert!(!text.contains("out of sight"), "{text}");
    }

    #[test]
    fn under_the_map_the_feed_keeps_its_size_as_messages_come() {
        use crate::decoders::tests::message;
        use sdr_decode::bridge::DecoderUpdate;
        let mut app = decoders_app();
        let fields = [("latitude", "40.75"), ("longitude", "-73.98")];
        let aircraft = message("ADS-B", "738de0", 3_590.0, &fields);
        app.decoders.on_update(DecoderUpdate::Message(aircraft));
        press_key(&mut app, 'v');
        let map_rows = |app: &App| {
            let text = render_text(app, 120, 40);
            text.lines().filter(|line| line.starts_with('▀')).count()
        };
        let before = map_rows(&app);
        // A long page: five lines more of feed, were it not fixed.
        let text = "a page long enough to take several lines of the feed ".repeat(6);
        let page = message("POCSAG", "2000043", 3_595.0, &[("message", &text)]);
        app.decoders.on_update(DecoderUpdate::Message(page));
        assert_eq!(map_rows(&app), before);
        // And with a device selected, its title among the lines.
        app.decoders.move_selection(1);
        assert_eq!(map_rows(&app), before);
    }

    #[test]
    fn v_on_the_pulse_shows_the_nodes_that_told_where_they_are() {
        use crate::mesh::tests::{GATE, packet, place};
        use sdr_mesh::update::{Content, MeshUpdate};
        let mut app = mesh_app();
        let told = packet(GATE, 35_400, Content::Position(place(32.82)));
        app.mesh.on_update(MeshUpdate::Packet(told));
        press_key(&mut app, 'v');
        let text = render_text(&app, 80, 24);
        assert!(text.contains("●▀HG1"), "{text}");
        assert!(text.contains("more tell no position"), "{text}");
        app.mesh.set_here(None);
        app.mesh.map.toggle();
        assert!(!render_text(&app, 80, 24).contains("●▀HG1"));
    }

    fn press_key(app: &mut App, key: char) {
        use ratatui::crossterm::event::{KeyCode, KeyEvent};
        app.on_key(KeyEvent::from(KeyCode::Char(key)));
    }

    fn mesh_app() -> App {
        let mut app = app();
        app.mesh = crate::mesh::tests::view();
        app.mesh.link = Link::Connected;
        app.screen = Screen::Mesh;
        app
    }

    #[test]
    fn the_mesh_pulse_with_a_node_selected_on_the_uconsole_screen() {
        let mut app = mesh_app();
        app.mesh.move_selection(1);
        app.mesh.move_selection(1);
        insta::assert_snapshot!(render(&app, 160, 45).backend());
    }

    #[test]
    fn the_card_and_the_feed_tell_texts_positions_and_batteries() {
        use crate::mesh::tests::{FAR, GATE, ME, packet, place};
        use sdr_mesh::update::{Content, DeviceMetrics, Position};
        let mut app = mesh_app();
        let rounded = Position {
            within_m: Some(364.8),
            ..place(32.82)
        };
        let metrics = DeviceMetrics {
            battery: Some(80),
            voltage: Some(3.95),
            channel_utilization: Some(12.5),
            air_util_tx: Some(1.5),
        };
        let mut to_me = packet(GATE, 35_940, Content::Text("the gate is open".into()));
        to_me.to = ME;
        // What the node itself sent of where it is.
        let mut own = packet(ME, 35_300, Content::Position(place(32.81)));
        own.hops = Some(0);
        for packet in [
            own,
            packet(GATE, 35_400, Content::Position(rounded)),
            packet(GATE, 35_880, Content::Device(metrics)),
            packet(FAR, 35_700, Content::Text("shalom\nall".into())),
            to_me,
        ] {
            app.on_mesh(MeshUpdate::Packet(packet));
        }
        app.mesh.move_selection(1);
        app.mesh.move_selection(1);
        insta::assert_snapshot!(render(&app, 160, 45).backend());
        let text = render_text(&app, 160, 45);
        for line in [
            " battery 80% 3.95 V · channel 12.5% · air 1.5% · 2 m ago",
            " at 32.82000, 34.99000 ±365 m · 1.1 km away · 10 m ago",
        ] {
            assert!(text.contains(line), "{line:?} in\n{text}");
        }
        let feed = |text: &str| -> Vec<String> {
            text.lines()
                .filter(|line| line.starts_with(" 09:5"))
                .map(String::from)
                .collect()
        };
        // The feed under the list has the selected node's texts alone.
        let selected = feed(&text);
        assert_eq!(selected.len(), 1, "{text}");
        assert!(
            selected[0].starts_with(" 09:59  HG1 → this node · MediumFast  the gate is open"),
            "{text}"
        );
        // It all fits the smallest screen.
        let small = render_text(&app, MIN_WIDTH, MIN_HEIGHT);
        assert!(small.contains(" 09:59  HG1 → this node"), "{small}");
        assert!(small.contains(" at 32.82000"), "{small}");
        // A node that sent none says so.
        app.mesh.move_selection(-1);
        let text = render_text(&app, 160, 45);
        assert!(feed(&text).is_empty(), "{text}");
        assert!(text.contains(" No text heard from 8900."), "{text}");
        // None selected: every channel's, the newest last.
        app.mesh.release();
        let all = feed(&render_text(&app, 160, 45));
        assert_eq!(all.len(), 2);
        assert!(all[0].starts_with(" 09:55  !43396f6c → all · MediumFast  shalom all"));
        assert!(all[1].starts_with(" 09:59  HG1 → this node"));
    }

    #[test]
    fn the_nodes_own_row_tells_what_it_sent_and_what_it_handed_the_app_alone() {
        use crate::mesh::tests::app_only;
        use sdr_mesh::update::{Content, LocalStats, Sent};
        let mut app = mesh_app();
        // Its device telemetry of every minute since 9:30:10.
        for at in (34_210..36_000).step_by(60) {
            app.on_mesh(MeshUpdate::Packet(app_only(at)));
        }
        // Its counts: up since 9:30, one sent by 9:31:15, three by 9:46:15.
        for (at, sent, uptime_s) in [(34_275, 1, 75), (35_175, 3, 975)] {
            let mut stats = app_only(at);
            stats.content = Content::LocalStats(LocalStats { sent, uptime_s });
            app.on_mesh(MeshUpdate::Packet(stats));
        }
        // Packets of its own queued for the air at 9:40 and 9:59:30.
        for (at, id) in [(34_800, 0x10), (35_970, 0x11)] {
            app.on_mesh(MeshUpdate::Sent(Sent { at, id }));
        }
        app.mesh.move_selection(1);
        insta::assert_snapshot!(render(&app, 160, 45).backend());
        let text = render_text(&app, 160, 45);
        let own = text.lines().find(|line| line.starts_with("8900")).unwrap();
        assert!(own.contains("••••"), "{own}");
        assert!(
            text.contains(" · 2 sent in 24 h · 32 to this app only"),
            "{text}"
        );
        assert!(
            text.contains(
                "sent by its own count: 2 from 09:31 to 09:46, 3 since it started at 09:30"
            ),
            "{text}"
        );
        assert!(
            text.contains("last: one of its own, queued for the air · 30 s ago"),
            "{text}"
        );
        // Once it handed the app something newer, that is the last.
        app.on_mesh(MeshUpdate::Packet(app_only(35_990)));
        let text = render_text(&app, 160, 45);
        assert!(
            text.contains("last: telemetry to this app only, not on the air · 10 s ago"),
            "{text}"
        );
    }

    #[test]
    fn the_status_line_tells_the_gps_once_gpsd_has_told_a_fix() {
        use crate::gps::tests::{GPS_MS, NOW, fix};
        use sdr_gps::{GpsUpdate, Mode, Sky};
        let mut app = app();
        app.set_wall_clock(NOW);
        let text = render_text(&app, 160, 45);
        assert!(!text.contains("GPS"), "{text}");
        app.on_gps(fix(Mode::ThreeD), GPS_MS);
        app.on_gps(GpsUpdate::Sky(Sky { used: 7, seen: 11 }), GPS_MS);
        let text = render_text(&app, 160, 45);
        assert!(text.contains("rx 2.398 MS/s │ GPS 3D·7"), "{text}");
        app.on_gps(fix(Mode::NoFix), GPS_MS);
        let text = render_text(&app, 160, 45);
        assert!(text.contains("│ GPS no fix"), "{text}");
        app.set_wall_clock(NOW + 6);
        let text = render_text(&app, 160, 45);
        assert!(text.contains("│ GPS silent"), "{text}");
        // With the mesh alone too.
        let mut app = mesh_app();
        app.status.state = SourceState::Off;
        app.set_wall_clock(NOW);
        app.on_gps(fix(Mode::TwoD), GPS_MS);
        let text = render_text(&app, 160, 45);
        assert!(text.contains("meshtasticd connected │ GPS 2D"), "{text}");
    }

    #[test]
    fn the_mesh_pulse_at_the_minimum_size() {
        insta::assert_snapshot!(render_text(&mesh_app(), MIN_WIDTH, MIN_HEIGHT));
    }

    #[test]
    fn without_a_receiver_its_screens_say_so_and_the_status_tells_the_mesh() {
        let mut app = mesh_app();
        app.status.state = SourceState::Off;
        app.screen = Screen::Spectrum;
        let text = render_text(&app, MIN_WIDTH, MIN_HEIGHT);
        assert!(text.contains("No receiver in this run"), "{text}");
        assert!(text.contains("mesh only │ meshtasticd connected"), "{text}");
        app.screen = Screen::Mesh;
        let text = render_text(&app, MIN_WIDTH, MIN_HEIGHT);
        assert!(text.contains("Meshtastic 8900"), "{text}");
        app.mesh.link = Link::Lost("connection refused".into());
        let text = render_text(&app, MIN_WIDTH, MIN_HEIGHT);
        assert!(text.contains("meshtasticd: connection refused"), "{text}");
    }

    #[test]
    fn while_meshtasticd_does_not_answer_the_pulse_tells_how_to_start_it() {
        let mut app = mesh_app();
        app.mesh =
            crate::mesh::MeshView::new(Link::Lost("Connection refused (os error 111)".into()));
        app.mesh.starter = Some("sudo /home/dmw/sdr-viewer-check/lora.sh on".into());
        let text = render_text(&app, MIN_WIDTH, MIN_HEIGHT);
        assert!(
            text.contains("No answer from meshtasticd: Connection refused"),
            "{text}"
        );
        assert!(
            text.contains("Start it: sudo /home/dmw/sdr-viewer-check/lora.sh on"),
            "{text}"
        );
        // Another machine's: no command to give.
        app.mesh.starter = None;
        let text = render_text(&app, 160, 45);
        assert!(text.contains("Is meshtasticd running there?"), "{text}");
        // Once it answers, the hint goes.
        app.mesh = mesh_app().mesh;
        assert!(!render_text(&app, 160, 45).contains("Is meshtasticd running"));
    }

    #[test]
    fn the_pulse_tells_what_its_list_shows_and_how_it_is_sorted() {
        let mut app = mesh_app();
        let text = render_text(&app, 160, 45);
        assert!(!text.contains("nodes, heard"), "{text}");
        app.mesh.toggle_active();
        app.mesh.next_order();
        insta::assert_snapshot!(render_text(&app, MIN_WIDTH, MIN_HEIGHT));
        app.mesh.start_afresh();
        let text = render_text(&app, 160, 45);
        assert!(
            text.contains("1 of 3 nodes, heard in the last 15 m (a) and since 10:00 (m)"),
            "{text}"
        );
    }

    #[test]
    fn too_small_says_how_big_it_must_be() {
        insta::assert_snapshot!(render(&app(), 40, 10).backend());
    }

    #[test]
    fn the_current_tab_is_highlighted_and_the_others_are_not() {
        let mut app = app();
        app.screen = Screen::Channels;
        let terminal = render(&app, 80, 24);
        let buffer = terminal.backend().buffer();
        let x_of = |digit: char| {
            (0..80)
                .find(|&x| buffer[(x, 0)].symbol() == digit.to_string())
                .unwrap()
        };
        assert_eq!(buffer[(x_of('2'), 0)].bg, Color::Cyan);
        assert_eq!(buffer[(x_of('1'), 0)].bg, Color::Reset);
        assert_eq!(buffer[(x_of('1'), 0)].fg, Color::Yellow);
    }

    #[test]
    fn text_rendering_has_a_line_per_row_without_trailing_spaces() {
        let text = render_text(&app(), 80, 24);
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(lines.len(), 24);
        assert!(lines[0].starts_with("1 Spectrum 2 Channels"));
        assert!(lines[23].ends_with("q quit"));
        assert!(lines.iter().all(|line| !line.ends_with(' ')));
    }

    #[test]
    fn the_tab_bar_fits_the_minimum_width() {
        assert!(tab_bar(Screen::Spectrum).width() <= usize::from(MIN_WIDTH));
    }
}
