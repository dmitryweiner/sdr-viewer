//! Drawing the channel strip: one row per channel, its name or frequency
//! on the left — after `!` when an alert watches its band, `!R` when the
//! alert records, `✦` when it had something new —, what it carries (`?`
//! until that is told), how busy it was through
//! time in the middle, yellow where it was new — all rows on one time
//! axis, now at the right — and on the right its share of that time and
//! how long it has been quiet.

use ratatui::Frame;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Color, Modifier, Style, Stylize};
use ratatui::text::{Line, Span};
use ratatui::widgets::Paragraph;
use sdr_core::units::format_hz;

use crate::alerts::AlertsView;
use crate::channels::{ChannelsView, Row, Unshown, format_ago};
use crate::density_ui::percent;
use crate::kind::Kind;
use crate::period::format_period;
use crate::spectrum::BARS;

/// Columns for the marks: the alert's "!R", "✦" and a space.
const MARK: u16 = 4;

/// Columns for the channel's name: "1090.000 MHz" and a space.
const NAME: u16 = 13;

/// Columns for what it carries: "data" and a space.
const KIND: u16 = 5;

/// Columns left of the strip.
const LABEL: u16 = MARK + NAME + KIND;

/// Columns right of the strip: "  2.04 s 12.3%  now".
const FIGURES: u16 = 20;

pub(crate) const BUSY: Color = Color::Rgb(90, 200, 120);

/// What was new, in the marks and the columns.
const NEW: Color = Color::Yellow;

/// The strip; `judged` when there is a database, so events are judged new
/// or not.
pub(crate) fn draw(
    frame: &mut Frame,
    (view, alerts): (&ChannelsView, &AlertsView),
    judged: bool,
    area: Rect,
) {
    let [header, list, axis] = Layout::vertical([
        Constraint::Length(1),
        Constraint::Fill(1),
        Constraint::Length(1),
    ])
    .areas(area);
    let rows = view.rows();
    let columns = usize::from(area.width - LABEL - FIGURES);
    let mut line = header_line(view, rows.len(), columns, judged);
    // The first to go where there is no room.
    let hint = " · l listens";
    if !rows.is_empty() && line.width() + hint.chars().count() <= usize::from(header.width) {
        line.push_span(Span::raw(hint).dark_gray());
    }
    frame.render_widget(line, header);
    if rows.is_empty() {
        let unshown = view.unshown();
        let text = if view.only_new() {
            "No channel of this band has had anything new yet."
        } else if unshown != Unshown::default() {
            "Nothing to listen to in this band yet: a shows the other channels."
        } else {
            "No channels in this band yet: one is made where a signal is found."
        };
        frame.render_widget(Paragraph::new(text).centered().dark_gray(), list);
        return;
    }
    // The selection is kept in view, in the middle when it can be.
    let height = usize::from(list.height);
    let selected = view.selected_row();
    let first = selected
        .map_or(0, |row| row.saturating_sub(height / 2))
        .min(rows.len().saturating_sub(height));
    for (y, row) in rows.iter().enumerate().skip(first).take(height) {
        let area = Rect {
            y: list.y + (y - first) as u16,
            height: 1,
            ..list
        };
        draw_row(
            frame,
            (view, alerts),
            *row,
            selected == Some(y),
            columns,
            area,
        );
    }
    draw_axis(frame, view, columns, axis);
}

fn header_line(view: &ChannelsView, rows: usize, columns: usize, judged: bool) -> Line<'static> {
    let dim = |text: String| Span::raw(text).dark_gray();
    let mut spans = vec![
        Span::raw(format!(" {rows}")).bold(),
        dim(format!(" channel{}", if rows == 1 { "" } else { "s" })),
    ];
    // What is not shown, or why nothing is told.
    if !view.telling() {
        spans.push(dim(" · none told: no samples are held".into()));
    } else if view.only_new() {
        // The words after say which these are.
    } else if view.shows_all() {
        spans.push(dim(", all of the band (a)".into()));
    } else {
        let Unshown { data, untold } = view.unshown();
        spans.extend([
            dim(" · ".into()),
            Span::raw(data.to_string()),
            dim(" data, ".into()),
            Span::raw(untold.to_string()),
            dim(" not told (a)".into()),
        ]);
    }
    if judged {
        let new = view.with_new();
        spans.push(dim(" · ".into()));
        spans.push(match (view.only_new(), new) {
            (true, _) => Span::raw(format!("only the {new} with new")).fg(NEW).bold(),
            (false, 0) => Span::raw("0 with new"),
            (false, _) => Span::raw(format!("{new} with new")).fg(NEW),
        });
    }
    spans.extend([
        dim(" · ".into()),
        Span::raw(format!("{} s", view.seconds_per_column())),
        dim(" a column · the last ".into()),
        Span::raw(format_ago(view.window(columns))),
    ]);
    Line::from(spans)
}

fn draw_row(
    frame: &mut Frame,
    (view, alerts): (&ChannelsView, &AlertsView),
    row: Row,
    selected: bool,
    columns: usize,
    area: Rect,
) {
    let width = usize::from(NAME) - 1;
    let name = (row.channel.name.as_deref()).or(view.station_name(row.index));
    let label = match name {
        Some(name) => name.chars().take(width).collect(),
        None => format_hz(row.channel.center_hz),
    };
    let active = view.active(row.index);
    let mut style = match active {
        true => Style::new().fg(BUSY).add_modifier(Modifier::BOLD),
        false => Style::new(),
    };
    let mut plain = Style::new();
    if selected {
        style = style.add_modifier(Modifier::REVERSED);
        plain = plain.add_modifier(Modifier::REVERSED);
    }
    // Any rule whose band holds the channel's centre, its own or wider.
    let rules: Vec<_> = alerts.covering(row.channel.center_hz).collect();
    let mark = match (rules.is_empty(), rules.iter().any(|rule| rule.record)) {
        (true, _) => "",
        (false, true) => "!R",
        (false, false) => "!",
    };
    let alert = plain.fg(Color::Red).add_modifier(Modifier::BOLD);
    let new = if view.has_new(row.index) { "✦" } else { " " };
    let mark = Line::from(vec![
        Span::styled(mark, alert),
        Span::styled(" ".repeat(2 - mark.len()), plain),
        Span::styled(new, plain.fg(NEW)),
        Span::styled(" ", plain),
    ]);
    let quiet = match (active, view.quiet_for(row.index)) {
        (true, _) => "now".to_string(),
        (false, Some(quiet)) => format_ago(quiet),
        (false, None) => "—".to_string(),
    };
    let share = percent(view.share(row.index, columns));
    // Its period, when it has one for sure.
    let period = view.period(row.index);
    let period = period.map_or(String::new(), |period| format_period(period.seconds));
    let figures = format!(" {period:>7} {share:>5} {quiet:>5}");
    frame.render_widget(mark, area);
    let name = Rect {
        x: area.x + MARK,
        width: area.width - MARK,
        ..area
    };
    frame.render_widget(Span::styled(format!("{label:<width$}"), style), name);
    let kind = match (view.kind(row.index), view.guessed(row.index)) {
        (Some(Kind::Heard(mode)), _) => Span::raw(mode.name()).fg(BUSY),
        (Some(Kind::Data), _) => Span::raw(Kind::Data.word()),
        (None, Some(mode)) => Span::raw(format!("{}?", mode.name())),
        (None, None) => Span::raw("?").dark_gray(),
    };
    let place = Rect {
        x: area.x + MARK + NAME,
        width: KIND,
        ..area
    };
    frame.render_widget(kind, place);
    frame.render_widget(
        Line::from(figures).right_aligned(),
        Rect {
            x: area.x + area.width - FIGURES,
            width: FIGURES,
            ..area
        },
    );
    let cells = view.cells(row.index, columns).into_iter();
    let news = view.news(row.index, columns).into_iter();
    for (column, (cell, new)) in cells.zip(news).enumerate() {
        if let Some(share) = cell {
            let colour = if new { NEW } else { BUSY };
            draw_bar(frame, share, colour, area.x + LABEL + column as u16, area.y);
        }
    }
}

/// One column of a channel's time: a bar in `colour` for the share of it
/// the channel was on, a dot for none.
pub(crate) fn draw_bar(frame: &mut Frame, share: f32, colour: Color, x: u16, y: u16) {
    let at = &mut frame.buffer_mut()[(x, y)];
    if share > 0.0 {
        // The shortest burst still shows as the lowest bar.
        let eighths = ((share * 8.0).round() as usize).clamp(1, 8);
        at.set_symbol(BARS[eighths])
            .set_style(Style::new().fg(colour));
    } else {
        at.set_symbol("·")
            .set_style(Style::new().fg(Color::DarkGray));
    }
}

/// The time axis under the strip: how long ago its left edge and its
/// middle were.
fn draw_axis(frame: &mut Frame, view: &ChannelsView, columns: usize, area: Rect) {
    let strip = Rect {
        x: area.x + LABEL,
        width: columns as u16,
        ..area
    };
    let scale = view.seconds_per_column();
    let ago = |columns: usize| {
        let time = std::time::Duration::from_secs(columns as u64 * scale);
        format!("−{}", format_ago(time))
    };
    frame.render_widget(Line::from(ago(columns)).dark_gray(), strip);
    frame.render_widget(Line::from(ago(columns / 2)).dark_gray().centered(), strip);
    frame.render_widget(Line::from("now").dark_gray().right_aligned(), strip);
}
