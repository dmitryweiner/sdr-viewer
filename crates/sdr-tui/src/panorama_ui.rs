//! Drawing the panorama: a line of what it is, the max hold over the
//! whole range as bars, a row of how busy each frequency was, the passes
//! as a waterfall, the newest on top, and the frequency axis.

use ratatui::Frame;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Color, Style, Stylize};
use ratatui::text::{Line, Span};
use ratatui::widgets::Paragraph;
use sdr_core::units::format_hz;

use crate::channels_ui::BUSY;
use crate::density_ui::percent;
use crate::panorama::{BINS, PanoramaView, format_range as span, range_name};
use crate::spectrum::{BARS, bar_eighths, cursor_column, heat, level};
use crate::spectrum_ui::{BAND, GUTTER, draw_scale};

/// How busy a column was, from never to always.
const SHADES: [&str; 5] = ["·", "░", "▒", "▓", "█"];

/// The scale reaches at least this far above its bottom.
const MIN_SPAN_DB: f32 = 30.0;

/// The panorama; `input`, a range being typed, takes the header's place.
pub(crate) fn draw(frame: &mut Frame, view: &PanoramaView, input: Option<&str>, area: Rect) {
    let [header, body, axis] = Layout::vertical([
        Constraint::Length(1),
        Constraint::Fill(1),
        Constraint::Length(1),
    ])
    .areas(area);
    let width = usize::from(area.width.saturating_sub(GUTTER));
    let cursor = view.cursor().map(|at| cursor_column(at, width));
    let held = columns(view.max_hold(), width);
    match input {
        Some(typed) => frame.render_widget(input_line(typed), header),
        None => frame.render_widget(header_line(view, &held, cursor, width), header),
    }
    draw_axis(frame, view, cursor, axis);
    let Some(range) = scale(&held) else {
        let (low, high) = view.range();
        let text = match view.sweeping() {
            true => format!("Sweeping {}: the first pieces are coming.", span(low, high)),
            false => format!("Not swept yet: s sweeps {}.", span(low, high)),
        };
        frame.render_widget(Paragraph::new(text).centered().dark_gray(), body);
        return;
    };
    let bars_height = (body.height.saturating_sub(1) * 2 / 5).max(3);
    let [bars, busy, passes] = Layout::vertical([
        Constraint::Length(bars_height),
        Constraint::Length(1),
        Constraint::Fill(1),
    ])
    .areas(body);
    let plot = |rect: Rect| Rect {
        x: rect.x + GUTTER,
        width: rect.width.saturating_sub(GUTTER),
        ..rect
    };
    draw_scale(frame, range, bars);
    draw_bars(frame, &held, range, plot(bars));
    frame.render_widget(Line::from(" busy").dark_gray(), busy);
    draw_busy(frame, view, plot(busy));
    if passes.height > 0 {
        frame.render_widget(Line::from(" pass").dark_gray(), passes);
        draw_passes(frame, view, range, plot(passes));
    }
}

fn header_line(
    view: &PanoramaView,
    held: &[Option<f32>],
    cursor: Option<usize>,
    width: usize,
) -> Line<'static> {
    let dim = |text: &str| Span::raw(text.to_string()).dark_gray();
    let (low, high) = view.range();
    let mut spans = Vec::new();
    if let Some(name) = range_name(low, high) {
        spans.push(Span::raw(format!(" {name}")).fg(BAND));
        spans.push(dim(" ·"));
    }
    spans.push(Span::raw(format!(" {}", span(low, high))).bold());
    if let Some((pass, took)) = view.pass() {
        spans.push(dim(" · pass "));
        spans.push(Span::raw(pass.to_string()));
        if let Some(took) = took {
            spans.push(dim(" · "));
            spans.push(Span::raw(format!("{:.1} s", took.as_secs_f64())));
            spans.push(dim(" a pass"));
        }
    }
    spans.push(dim(" · "));
    spans.push(match view.sweeping() {
        true => Span::raw("sweeping").yellow(),
        false => Span::raw("s sweeps").dark_gray(),
    });
    if let Some(column) = cursor {
        let hz = view.hz((column as f64 + 0.5) / width.max(1) as f64);
        spans.push(dim(" · ▲ "));
        spans.push(Span::raw(format_hz(hz)));
        if let Some(db) = held.get(column).copied().flatten() {
            spans.push(Span::raw(format!(" {db:.1} dBFS")));
        }
        if let Some(busy) = busy_columns(view, width).get(column).copied().flatten() {
            spans.push(dim(" busy "));
            spans.push(Span::raw(percent(busy)));
        }
    }
    Line::from(spans)
}

fn input_line(typed: &str) -> Line<'static> {
    Line::from(vec![
        Span::raw(" range ").dark_gray(),
        Span::raw(format!("{typed}▏")).bold(),
        Span::raw("  e.g. 430-440 (MHz) · Enter takes it · Esc cancels").dark_gray(),
    ])
}

/// The scale of the bars and the waterfall: from a little under the
/// usual max hold — the noise's — to the strongest.
fn scale(held: &[Option<f32>]) -> Option<(f32, f32)> {
    let mut levels: Vec<f32> = held.iter().flatten().copied().collect();
    if levels.is_empty() {
        return None;
    }
    levels.sort_by(f32::total_cmp);
    let bottom = levels[levels.len() / 2] - 3.0;
    let top = levels[levels.len() - 1].max(bottom + MIN_SPAN_DB);
    Some((bottom, top))
}

/// The bins squeezed into `width` columns, the strongest of each; none
/// for a column of bins not measured.
fn columns(levels: &[Option<f32>], width: usize) -> Vec<Option<f32>> {
    (0..width)
        .map(|column| {
            let start = column * BINS / width;
            let end = ((column + 1) * BINS / width).max(start + 1).min(BINS);
            levels[start.min(BINS - 1)..end]
                .iter()
                .flatten()
                .copied()
                .reduce(f32::max)
        })
        .collect()
}

fn busy_columns(view: &PanoramaView, width: usize) -> Vec<Option<f32>> {
    let busy: Vec<Option<f32>> = (0..BINS).map(|bin| view.busy(bin)).collect();
    columns(&busy, width)
}

fn draw_bars(frame: &mut Frame, held: &[Option<f32>], range: (f32, f32), area: Rect) {
    let rows = usize::from(area.height);
    let buffer = frame.buffer_mut();
    for (column, db) in held.iter().enumerate() {
        let Some(db) = db else { continue };
        let height = level(*db, range);
        for row in 0..rows {
            let fill = bar_eighths(height, rows, row);
            if fill == 0 {
                break;
            }
            let at = (area.x + column as u16, area.y + (rows - 1 - row) as u16);
            buffer[at]
                .set_symbol(BARS[fill])
                .set_style(Style::new().fg(heat(height)));
        }
    }
}

fn draw_busy(frame: &mut Frame, view: &PanoramaView, area: Rect) {
    let buffer = frame.buffer_mut();
    for (column, busy) in busy_columns(view, usize::from(area.width))
        .iter()
        .enumerate()
    {
        let Some(busy) = busy else { continue };
        let shade = if *busy > 0.0 {
            ((busy * 4.0).ceil() as usize).clamp(1, 4)
        } else {
            0
        };
        let colour = if shade == 0 { Color::DarkGray } else { BUSY };
        buffer[(area.x + column as u16, area.y)]
            .set_symbol(SHADES[shade])
            .set_style(Style::new().fg(colour));
    }
}

/// Two passes to a row: the newer in the upper half of a cell.
fn draw_passes(frame: &mut Frame, view: &PanoramaView, range: (f32, f32), area: Rect) {
    let width = usize::from(area.width);
    let mut passes = view
        .passes()
        .take(usize::from(area.height) * 2)
        .map(|pass| columns(&pass.levels, width));
    let colour = |db: Option<f32>| db.map_or(Color::Reset, |db| heat(level(db, range)));
    let buffer = frame.buffer_mut();
    for y in 0..area.height {
        let Some(newer) = passes.next() else { break };
        let older = passes.next();
        for (column, &db) in newer.iter().enumerate() {
            let below = older.as_ref().and_then(|row| row[column]);
            if db.is_none() && below.is_none() {
                continue;
            }
            buffer[(area.x + column as u16, area.y + y)]
                .set_symbol("▀")
                .set_style(Style::new().fg(colour(db)).bg(colour(below)));
        }
    }
}

fn draw_axis(frame: &mut Frame, view: &PanoramaView, cursor: Option<usize>, area: Rect) {
    let strip = Rect {
        x: area.x + GUTTER,
        width: area.width.saturating_sub(GUTTER),
        ..area
    };
    let [left, center, right] = [0.0, 0.5, 1.0].map(|at| format_hz(view.hz(at)));
    frame.render_widget(Line::from(left).dark_gray(), strip);
    frame.render_widget(Line::from(center).dark_gray().centered(), strip);
    frame.render_widget(Line::from(right).dark_gray().right_aligned(), strip);
    if let Some(column) = cursor {
        frame.buffer_mut()[(strip.x + column as u16, strip.y)]
            .set_symbol("▲")
            .set_style(Style::new().fg(Color::White));
    }
}
