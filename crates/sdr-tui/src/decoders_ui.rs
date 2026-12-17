//! Drawing the decoders' screen, like the pulse's: one row per device,
//! its model and id on the left, a tick for each message from it in the
//! middle — all rows on one time axis of the wall clock, now at the
//! right — and on the right how long ago it was heard, how many messages
//! of the last day, and what its last one said. On top where `rtl_433`
//! hears, or why it does not; under the rows the latest messages, of the
//! selected device alone while one is.

use std::time::Duration;

use ratatui::Frame;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Color, Modifier, Style, Stylize};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Paragraph, Wrap};
use sdr_core::units::{format_hz, format_rate};
use sdr_decode::Message;
use sdr_decode::bridge::Decoder;
use sdr_decode::window::WIDTH_HZ;

use crate::axis_ui;
use crate::channels::format_ago;
use crate::decoders::{DecodersView, DeviceRow, Link, id_of, summary_from};
use crate::spectrum::BARS;

/// Columns for the model and the id: "LaCrosse-TX141THBv2 636021575" and
/// a space — an MMSI is nine digits, a tyre's sensor eight.
const LABEL: u16 = 30;
const MODEL: usize = 19;

/// Columns right of the ticks before the values: "  16 m    96 ".
const FIGURES: u16 = 13;

/// The values' columns: a third of what is left, within these.
const VALUES: (u16, u16) = (14, 34);

const HEARD: Color = Color::Rgb(90, 200, 120);

/// The most messages under the list; fewer on a small screen.
const FEED_LINES: usize = 5;

pub(crate) fn draw(frame: &mut Frame, view: &DecodersView, area: Rect) {
    let rows = view.rows();
    let selected = view.selected();
    // The list keeps two thirds of what is left at least.
    let room = usize::from(area.height).saturating_sub(3) / 3;
    let lines = FEED_LINES.min(room);
    let mut feed: Vec<Line> = view
        .feed(lines)
        .into_iter()
        .map(|(at, message)| {
            // All of them, by name; a car's tyres by their own ids.
            let name = match selected {
                None => Some(format!(
                    "{} {}",
                    message.device.model,
                    id_of(&message.device)
                )),
                Some(row) if row.sensors.len() > 1 => Some(id_of(&message.device)),
                Some(_) => None,
            };
            feed_line(view, *at, message, name)
        })
        .collect();
    if let (Some(row), false) = (selected, feed.is_empty()) {
        let title = format!(
            " ── {} {}{} ",
            row.device.model,
            row.name(),
            tyres(row).trim_end()
        );
        feed.insert(0, Line::from(title).bold());
    }
    let [header, axis, list, feed_area] = Layout::vertical([
        Constraint::Length(1),
        Constraint::Length(1),
        Constraint::Fill(1),
        Constraint::Length(feed.len() as u16),
    ])
    .areas(area);
    frame.render_widget(header_line(view), header);
    frame.render_widget(Paragraph::new(feed), feed_area);
    if rows.is_empty() {
        let text = Paragraph::new(empty_text(&view.link))
            .centered()
            .wrap(Wrap { trim: true })
            .dark_gray();
        frame.render_widget(text, list);
        return;
    }
    let values = values_width(area.width);
    let columns = usize::from(area.width.saturating_sub(LABEL + FIGURES + values));
    axis_ui::draw(frame, view.axis(), LABEL, columns, axis);
    let names = Line::from(vec![
        Span::raw(format!(" {:>6} {:>5} ", "heard", "n")),
        Span::raw(format!("{:<width$}", "last", width = usize::from(values))),
    ])
    .dark_gray();
    let figures = Rect {
        x: area.x + area.width - FIGURES - values,
        width: FIGURES + values,
        ..axis
    };
    frame.render_widget(names, figures);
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
        let cells = view.cells(row, columns);
        draw_row(frame, view, row, selected == Some(y), &cells, area);
    }
}

fn values_width(width: u16) -> u16 {
    (width.saturating_sub(LABEL + FIGURES) / 3).clamp(VALUES.0, VALUES.1)
}

/// " rtl_433 · 433.920 MHz ± 125 kHz · 300.000 kS/s · 2 devices, 14
/// messages in 24 h", or why it does not hear.
fn header_line(view: &DecodersView) -> Line<'static> {
    let dim = |text: String| Span::raw(text).dark_gray();
    // Why a decoder stopped names it.
    let decoder = match &view.link {
        Link::Listening { decoder, .. } => Some(decoder.name()),
        Link::Stopped(_) => None,
        _ => Some(Decoder::Rtl433.name()),
    };
    let mut spans = match decoder {
        Some(decoder) => vec![Span::raw(format!(" {decoder}")).bold(), dim(" · ".into())],
        None => vec![Span::raw(" ")],
    };
    match &view.link {
        Link::Off => spans.push(Span::raw("off").yellow()),
        Link::Starting => spans.push(Span::raw("starting…").yellow()),
        Link::Stopped(why) => spans.push(Span::raw(why.clone()).red()),
        Link::Listening {
            decoder: Decoder::Rtl433,
            center_hz,
            rate,
        } => {
            spans.push(Span::raw(format_hz(*center_hz)));
            spans.push(dim(format!(
                " ± {} · {}",
                format_hz(WIDTH_HZ / 2.0),
                format_rate(*rate)
            )));
        }
        Link::Listening {
            decoder: Decoder::Adsb | Decoder::Ais | Decoder::Aprs | Decoder::Pocsag | Decoder::Rds,
            center_hz,
            rate,
        } => {
            spans.push(Span::raw(format_hz(*center_hz)));
            spans.push(dim(format!(" · {}", format_rate(*rate))));
        }
    }
    let devices = view.known();
    let messages = view.heard();
    spans.extend([
        dim(" · ".into()),
        Span::raw(devices.to_string()).bold(),
        dim(format!(" device{}, ", if devices == 1 { "" } else { "s" })),
        Span::raw(messages.to_string()).bold(),
        dim(format!(
            " message{} in 24 h",
            if messages == 1 { "" } else { "s" }
        )),
    ]);
    if view.behind_s > 0 {
        let behind = format!(" · behind: {} s of samples left out", view.behind_s);
        spans.push(Span::raw(behind).yellow());
    }
    Line::from(spans)
}

fn empty_text(link: &Link) -> String {
    let moves = "d on the spectrum (at the cursor) or the channel strip (the selected channel) \
                 moves its window.";
    let adsb = "Tuned to 1090 MHz, ADS-B hears aircraft; to 162 MHz, AIS-catcher hears ships; \
                to the APRS channel (--aprs, 144.8 MHz), direwolf hears APRS; to the pager's \
                channel (--pocsag, 166.35 MHz), multimon-ng hears its pages; to 87.5–108 MHz, \
                redsea hears the stations' RDS.";
    match link {
        Link::Off => format!("rtl_433 is off: started with --no-rtl433. {adsb}"),
        Link::Starting => "Starting rtl_433…".into(),
        Link::Listening {
            decoder: Decoder::Rtl433,
            center_hz,
            ..
        } => format!(
            "Nothing decoded yet. rtl_433 hears {} ± {}; {moves} {adsb}",
            format_hz(*center_hz),
            format_hz(WIDTH_HZ / 2.0)
        ),
        Link::Listening {
            decoder: Decoder::Adsb,
            ..
        } => "No aircraft heard yet. ADS-B wants an antenna for 1090 MHz and a sky the walls \
              do not hide."
            .into(),
        Link::Listening {
            decoder: Decoder::Aprs,
            center_hz,
            ..
        } => format!(
            "No station heard yet. direwolf hears {}: a station beacons every 10 to 30 \
             minutes, a car on the move more often.",
            format_hz(*center_hz)
        ),
        Link::Listening {
            decoder: Decoder::Pocsag,
            center_hz,
            ..
        } => format!(
            "No page heard yet. multimon-ng hears {}; --pocsag names another channel: a \
             network's channel is local, and the panorama (7) shows what comes and goes.",
            format_hz(*center_hz)
        ),
        Link::Listening {
            decoder: Decoder::Rds,
            ..
        } => "No station heard yet. redsea hears the band's stations in turn, a few seconds \
              each: one that sends RDS tells its name within a second or two."
            .into(),
        Link::Listening {
            decoder: Decoder::Ais,
            ..
        } => "No ship heard yet. AIS-catcher hears 161.975 and 162.025 MHz: a ship under way \
              calls every few seconds, at anchor every 3 minutes; the sea must be in reach."
            .into(),
        Link::Stopped(why) => format!("{why}. {adsb}"),
    }
}

fn draw_row(
    frame: &mut Frame,
    view: &DecodersView,
    row: &DeviceRow,
    selected: bool,
    cells: &[u32],
    area: Rect,
) {
    let mut style = match view.messages(row) {
        0 => Style::new().fg(Color::DarkGray),
        _ => Style::new(),
    };
    if selected {
        style = style.add_modifier(Modifier::REVERSED);
    }
    let width = usize::from(LABEL) - 1;
    let model: String = row.device.model.chars().take(MODEL).collect();
    let label = format!("{model:<MODEL$} {}", row.name());
    let label: String = label.chars().take(width).collect();
    frame.render_widget(Span::styled(format!("{label:<width$}"), style), area);
    let values = values_width(area.width);
    let ago = format_ago(Duration::from_secs(
        view.now().saturating_sub(row.last_heard),
    ));
    let said: String = format!(
        "{}{}",
        tyres(row).trim_start(),
        summary_from(&row.said, view.here())
    )
    .trim_start()
    .chars()
    .take(usize::from(values))
    .collect();
    let figures = Line::from(vec![
        Span::raw(format!(" {ago:>6} {:>5} ", view.messages(row))),
        Span::raw(said),
    ]);
    frame.render_widget(
        figures,
        Rect {
            x: area.x + area.width - FIGURES - values,
            width: FIGURES + values,
            ..area
        },
    );
    for (column, &count) in cells.iter().enumerate() {
        let at = &mut frame.buffer_mut()[(area.x + LABEL + column as u16, area.y)];
        if count > 0 {
            // One message is half a cell; three or more fill it.
            let eighths = (2 + 2 * count as usize).min(8);
            at.set_symbol(BARS[eighths])
                .set_style(Style::new().fg(HEARD));
        }
    }
}

/// " 14:31:05  433.951 MHz  -48.3 dB  Generic-Remote 23100  cmd 97 …":
/// the device's name only when the feed is of all of them.
/// " ×4  " for a car of four tyres heard, nothing for another device.
fn tyres(row: &DeviceRow) -> String {
    match row.sensors.len() {
        0 | 1 => String::new(),
        count => format!(" ×{count}  "),
    }
}

fn feed_line(
    view: &DecodersView,
    at: u64,
    message: &Message,
    name: Option<String>,
) -> Line<'static> {
    let freq = message.freq_hz.map_or(String::new(), format_hz);
    let rssi = message
        .rssi_db
        .map_or(String::new(), |db| format!("{db:.1} dB"));
    let mut spans = vec![
        Span::raw(format!(
            " {}  {freq:>13}  {rssi:>8}  ",
            view.time_of_day(at)
        ))
        .dark_gray(),
    ];
    if let Some(name) = name {
        spans.push(Span::raw(format!("{name}  ")).bold());
    }
    let said: Vec<String> = message
        .fields
        .iter()
        .map(|(name, value)| format!("{name} {value}"))
        .collect();
    spans.push(Span::raw(said.join("  ")));
    Line::from(spans)
}
