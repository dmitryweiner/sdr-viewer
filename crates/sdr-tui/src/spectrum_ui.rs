//! Drawing the spectrum screen: bars with max hold and the detector's
//! threshold behind them, the waterfall below, two waterfall rows per
//! character cell.

use std::time::Duration;

use ratatui::Frame;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Color, Style, Stylize};
use ratatui::text::{Line, Span};
use ratatui::widgets::Paragraph;
use sdr_core::SpectrumFrame;
use sdr_core::bands::band_at;
use sdr_core::units::{format_exact, format_hz};
use sdr_decode::listen::Listen;

use crate::spectrum::{
    BARS, LINE, SpectrumView, bar_eighths, columns, cursor_column, heat, level, line_cell,
};
use crate::style::{DIM, FAINT};
use crate::ticks;

/// Columns left of the plot for the dB labels: "-100 ".
pub(crate) const GUTTER: u16 = 5;

const HELD: Color = Color::Rgb(70, 70, 80);

/// The detector's threshold: unlike anything the palette gives a bar.
const THRESHOLD: Color = Color::Rgb(160, 100, 50);

/// The channel listened to, under the spectrum and on the status line.
pub(crate) const LISTENED: Color = Color::Rgb(110, 200, 120);

pub(crate) fn draw(
    frame: &mut Frame,
    view: &SpectrumView,
    input: Option<&str>,
    listened: Option<Listen>,
    area: Rect,
) {
    let (Some(latest), Some(range)) = (view.latest(), view.range()) else {
        frame.render_widget(
            Paragraph::new("Waiting for samples…").centered().fg(DIM),
            area,
        );
        return;
    };
    let bars_height = (area.height * 2 / 5).max(4);
    let [header, bars, axis, waterfall] = Layout::vertical([
        Constraint::Length(1),
        Constraint::Length(bars_height),
        Constraint::Length(1),
        Constraint::Fill(1),
    ])
    .areas(area);
    let plot = |rect: Rect| Rect {
        x: rect.x + GUTTER,
        width: rect.width - GUTTER,
        ..rect
    };
    let width = usize::from(plot(bars).width);
    let cursor = view.cursor.map(|at| cursor_column(at, width));

    match input {
        Some(typed) => draw_input(frame, typed, plot(header)),
        None => {
            draw_band(frame, view, latest, plot(header));
            draw_header(frame, view, latest, cursor, width, plot(header));
        }
    }
    draw_scale(frame, range, bars);
    draw_bars(frame, view, latest, range, cursor, plot(bars));
    draw_axis(frame, view, latest, (cursor, listened), plot(axis));
    draw_waterfall(frame, view, range, plot(waterfall));
    draw_ages(frame, view, waterfall);
}

fn draw_header(
    frame: &mut Frame,
    view: &SpectrumView,
    latest: &SpectrumFrame,
    cursor: Option<usize>,
    width: usize,
    area: Rect,
) {
    let floor = view.floor().map(|floor| view.visible(floor));
    let (label, hz, db, floor) = match cursor.zip(view.cursor) {
        // The level is its column's; the frequency its own, as it is tuned
        // to and listened at: a step of `,` or `.` moves it by 50 Hz.
        Some((column, at)) => {
            let hz = view.hz(latest, at);
            let db = columns(view.visible(&latest.power_db), width)[column];
            let floor = floor.map(|floor| columns(floor, width)[column]);
            ("cursor", hz, db, floor)
        }
        None => {
            let visible = view.visible(&latest.power_db);
            let (bin, db) = strongest(visible);
            (
                "peak",
                view.hz(latest, bin as f64 / visible.len() as f64),
                db,
                floor.map(|floor| floor[bin]),
            )
        }
    };
    let mut spans = vec![
        Span::raw(format!("{label} ")).fg(DIM),
        Span::raw(match cursor {
            Some(_) => format_exact(hz),
            None => format_hz(hz),
        })
        .bold(),
    ];
    if let Some(band) = cursor.and_then(|_| other_band(view, latest, hz)) {
        spans.push(Span::raw(format!("  {band}")).fg(BAND));
    }
    spans.push(Span::raw(format!("  {db:.1} dBFS")));
    if let Some(floor) = floor {
        spans.push(Span::raw(format!("  {:+.0} dB above floor", db - floor)).fg(DIM));
    }
    if view.magnification() > 1 {
        spans.push(Span::raw(format!("  ×{}", view.magnification())).cyan());
    }
    if view.paused {
        spans.push(Span::raw("  paused").yellow());
    }
    frame.render_widget(Line::from(spans), area);
}

/// The name of a band: what the frequencies are for.
pub(crate) const BAND: Color = Color::Rgb(120, 170, 210);

/// The band the middle of the view is in — where one is — at the right
/// end of the header. Drawn first: the header's own words go over it on a
/// narrow screen.
pub(crate) fn draw_band(
    frame: &mut Frame,
    view: &SpectrumView,
    latest: &SpectrumFrame,
    area: Rect,
) {
    if let Some(band) = band_at(view.hz(latest, 0.5)) {
        frame.render_widget(Line::from(band.name).fg(BAND).right_aligned(), area);
    }
}

/// The band `hz` is in when it is another than the view's: for a cursor
/// that has crossed into the next one.
pub(crate) fn other_band(
    view: &SpectrumView,
    latest: &SpectrumFrame,
    hz: f64,
) -> Option<&'static str> {
    let here = band_at(view.hz(latest, 0.5));
    let there = band_at(hz)?;
    (Some(there) != here).then_some(there.name)
}

/// The frequency being typed, in place of the header.
pub(crate) fn draw_input(frame: &mut Frame, typed: &str, area: Rect) {
    // Megahertz, unless another unit is typed.
    let unit = match typed.ends_with(|last: char| last.is_ascii_alphabetic()) {
        true => "",
        false => " MHz",
    };
    let line = Line::from(vec![
        Span::raw("frequency ").fg(DIM),
        Span::raw(format!("{typed}▏")).bold(),
        Span::raw(unit),
        Span::raw(" · Enter tunes · Esc cancels").fg(DIM),
    ]);
    frame.render_widget(line, area);
}

fn strongest(power_db: &[f32]) -> (usize, f32) {
    power_db
        .iter()
        .copied()
        .enumerate()
        .max_by(|a, b| a.1.total_cmp(&b.1))
        .unwrap_or((0, f32::MIN))
}

/// The dB at the top, the middle and the bottom of the bars.
pub(crate) fn draw_scale(frame: &mut Frame, (bottom, top): (f32, f32), bars: Rect) {
    let rows = bars.height;
    for (row, db) in [
        (0, top),
        (rows / 2, (top + bottom) / 2.0),
        (rows - 1, bottom),
    ] {
        let label = Line::from(format!("{db:>4.0}")).fg(DIM);
        frame.render_widget(
            label,
            Rect {
                y: bars.y + row,
                height: 1,
                width: GUTTER,
                ..bars
            },
        );
    }
}

fn draw_bars(
    frame: &mut Frame,
    view: &SpectrumView,
    latest: &SpectrumFrame,
    range: (f32, f32),
    cursor: Option<usize>,
    area: Rect,
) {
    let width = usize::from(area.width);
    let rows = usize::from(area.height);
    let now = columns(view.visible(&latest.power_db), width);
    let held = columns(view.visible(view.max_hold()), width);
    let threshold = view
        .threshold()
        .map(|threshold| columns(view.visible(&threshold), width));
    let buffer = frame.buffer_mut();
    for (column, (&now, &held)) in now.iter().zip(&held).enumerate() {
        let (now, held) = (level(now, range), level(held, range));
        let line = threshold
            .as_ref()
            .map(|threshold| line_cell(level(threshold[column], range), rows));
        for row in 0..rows {
            let x = area.x + column as u16;
            let y = area.y + (rows - 1 - row) as u16;
            let fill = bar_eighths(now, rows, row);
            let held_fill = bar_eighths(held, rows, row);
            let cell = &mut buffer[(x, y)];
            // The threshold's line runs behind the bars and over what
            // max hold fills.
            let line = line
                .filter(|&(line_row, _)| line_row == row)
                .map(|(_, quarter)| LINE[quarter]);
            if fill > 0 {
                // What max hold reached shows behind the top of the bar.
                let behind = if held_fill == 8 && fill < 8 {
                    HELD
                } else {
                    Color::Reset
                };
                cell.set_symbol(BARS[fill])
                    .set_style(Style::new().fg(heat(now)).bg(behind));
            } else if let Some(line) = line.filter(|_| held_fill == 0 || held_fill == 8) {
                let behind = if held_fill == 8 { HELD } else { Color::Reset };
                cell.set_symbol(line)
                    .set_style(Style::new().fg(THRESHOLD).bg(behind));
            } else if held_fill > 0 {
                cell.set_symbol(BARS[held_fill])
                    .set_style(Style::new().fg(HELD));
            } else if cursor == Some(column) {
                cell.set_symbol("│").set_style(Style::new().fg(FAINT));
            }
        }
    }
}

/// The round frequencies of the view, the channel listened to and the
/// cursor's mark.
pub(crate) fn draw_axis(
    frame: &mut Frame,
    view: &SpectrumView,
    latest: &SpectrumFrame,
    (cursor, listened): (Option<usize>, Option<Listen>),
    area: Rect,
) {
    let width = usize::from(area.width);
    let listened = listened.and_then(|listen| columns_of(view, latest, listen, width));
    let taken: Vec<(usize, usize)> = (cursor.map(|at| (at, at)).into_iter())
        .chain(listened)
        .collect();
    let ends = (view.hz(latest, 0.0), view.hz(latest, 1.0));
    draw_frequencies(frame, ends, &taken, area);
    if let Some((first, last)) = listened {
        for column in first..=last {
            frame.buffer_mut()[(area.x + column as u16, area.y)]
                .set_symbol("━")
                .set_style(Style::new().fg(LISTENED));
        }
    }
    if let Some(column) = cursor {
        let cell = &mut frame.buffer_mut()[(area.x + column as u16, area.y)];
        cell.set_symbol("▲")
            .set_style(Style::new().fg(Color::White));
    }
}

/// The round frequencies between `ends`, each name right of the tick at its
/// place; none over the columns `taken`, which are for other marks.
pub(crate) fn draw_frequencies(
    frame: &mut Frame,
    (low_hz, high_hz): (f64, f64),
    taken: &[(usize, usize)],
    area: Rect,
) {
    let width = usize::from(area.width);
    const UNIT: &str = " MHz";
    let free = width.saturating_sub(UNIT.len());
    for (at, name) in ticks::frequencies(low_hz, high_hz, width) {
        let first = cursor_column(at, width);
        let last = first + name.len();
        if last >= free || (taken.iter()).any(|&(from, to)| from <= last && first <= to) {
            continue;
        }
        let label = Rect {
            x: area.x + first as u16,
            width: name.len() as u16 + 1,
            ..area
        };
        frame.render_widget(Line::from(format!("╵{name}")).fg(DIM), label);
    }
    frame.render_widget(Line::from(UNIT).fg(DIM).right_aligned(), area);
}

/// How long ago the waterfall's rows were, left of it.
fn draw_ages(frame: &mut Frame, view: &SpectrumView, area: Rect) {
    let times: Vec<Duration> = (view.frames().step_by(2))
        .take(usize::from(area.height))
        .map(|frame| frame.time)
        .collect();
    let now = (!times.is_empty()).then(|| (0, "now".to_string()));
    for (row, age) in now.into_iter().chain(ticks::ages(&times)) {
        let label = Rect {
            y: area.y + row as u16,
            height: 1,
            width: GUTTER,
            ..area
        };
        frame.render_widget(Line::from(format!("{age:>4}")).fg(DIM), label);
    }
}

/// The columns of the channel listened to, when it is in sight: one at
/// least, however narrow.
fn columns_of(
    view: &SpectrumView,
    latest: &SpectrumFrame,
    listen: Listen,
    width: usize,
) -> Option<(usize, usize)> {
    let (low_hz, high_hz) = listen.band();
    let (low, high) = (
        view.across_view(latest, low_hz),
        view.across_view(latest, high_hz),
    );
    if high < 0.0 || low > 1.0 {
        return None;
    }
    let first = cursor_column(low.max(0.0), width);
    Some((first, cursor_column(high.min(1.0), width).max(first)))
}

/// Newest at the top. A cell is "▀": its foreground is the newer of two
/// frames, its background the older one.
fn draw_waterfall(frame: &mut Frame, view: &SpectrumView, range: (f32, f32), area: Rect) {
    let width = usize::from(area.width);
    let mut rows = view
        .frames()
        .take(usize::from(area.height) * 2)
        .map(|frame| columns(view.visible(&frame.power_db), width));
    let buffer = frame.buffer_mut();
    for y in 0..area.height {
        let Some(upper) = rows.next() else { break };
        let lower = rows.next();
        for (column, &db) in upper.iter().enumerate() {
            let below = lower
                .as_ref()
                .map_or(Color::Reset, |row| heat(level(row[column], range)));
            buffer[(area.x + column as u16, area.y + y)]
                .set_symbol("▀")
                .set_style(Style::new().fg(heat(level(db, range))).bg(below));
        }
    }
}
