//! Drawing the decoders' screen, like the pulse's: one row per device,
//! its model and id on the left, a tick for each message from it in the
//! middle — all rows on one time axis of the wall clock, now at the
//! right — and on the right how long ago it was heard, how many messages
//! of the last day, and what its last one said. On top where `rtl_433`
//! hears, or why it does not; under the rows the latest messages, of the
//! selected device alone while one is, each whole: a long one (a page)
//! wrapped under its text.

use std::time::Duration;

use ratatui::Frame;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Color, Modifier, Style, Stylize};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Paragraph, Wrap};
use sdr_core::units::format_hz;
use sdr_decode::Message;
use sdr_decode::bridge::Decoder;
use sdr_decode::window::WIDTH_HZ;

use crate::axis_ui;
use crate::channels::format_ago;
use crate::decoders::{DecodersView, DeviceRow, Link, id_of, summary_from};
use crate::map_ui;
use crate::spectrum::BARS;
use crate::style::DIM;

/// Columns for the model and the id of what `rtl_433` reads:
/// "LaCrosse-TX141THBv2 636021575" and a space; a tyre's sensor is eight
/// digits.
const LABEL: u16 = 30;
const MODEL: usize = 19;

/// Columns for the name alone: every row of another decoder is of the one
/// model. An MMSI, a station's callsign are nine.
const NAME: u16 = 12;

/// Columns right of the ticks before the values: "   16 m    96 ".
const FIGURES: u16 = 14;

/// The values' columns: three fifths of what is left — they are what the
/// screen is for —, within these.
const VALUES: (u16, u16) = (14, 90);

const HEARD: Color = Color::Rgb(90, 200, 120);

/// The most messages under the list; fewer when long ones fill it.
const FEED_MESSAGES: usize = 5;

/// Lines under the map for the feed, its title among them, whatever it
/// holds, so the map does not change its size as messages come: a
/// quarter of the screen, within these.
const MAP_FEED: (usize, usize) = (3, 10);

/// A wrapped message's lines go on under its text, not under its name,
/// when that leaves them as many columns.
const UNDER_TEXT: usize = 30;

pub(crate) fn draw(frame: &mut Frame, view: &DecodersView, area: Rect) {
    let rows = view.rows();
    let selected = view.selected();
    // The list keeps half of what is left at least; the newest message
    // is shown as far as that goes, the others whole or not at all.
    let title = usize::from(selected.is_some());
    let half = usize::from(area.height).saturating_sub(3) / 2;
    let quarter = usize::from(area.height) / 4;
    let fixed = (view.map.shown).then(|| quarter.clamp(MAP_FEED.0, MAP_FEED.1).min(half + title));
    let room = fixed.unwrap_or(half).saturating_sub(title);
    let mut feed: Vec<Line> = Vec::new();
    for (at, message) in view.feed(FEED_MESSAGES) {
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
        let lines = feed_lines(view, *at, message, name, usize::from(area.width));
        if !feed.is_empty() && feed.len() + lines.len() > room {
            break;
        }
        feed.extend(lines);
    }
    feed.truncate(room);
    if let (Some(row), false) = (selected, feed.is_empty()) {
        let title = format!(
            " ── {} {}{} ",
            row.device.model,
            row.name(),
            tyres(row).trim_end()
        );
        feed.insert(0, Line::from(title).bold());
    }
    if let Some(fixed) = fixed {
        feed.resize(fixed, Line::default());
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
    if view.map.shown {
        let (markers, unplaced) = view.markers();
        let area = Rect {
            height: axis.height + list.height,
            ..axis
        };
        map_ui::draw(frame, &view.map, &markers, view.here(), unplaced, area);
        return;
    }
    if rows.is_empty() {
        let text = Paragraph::new(empty_text(&view.link))
            .centered()
            .wrap(Wrap { trim: true })
            .fg(DIM);
        frame.render_widget(text, list);
        return;
    }
    let label = label_width(view.decoder());
    let values = values_width(area.width, label);
    let columns = usize::from(area.width.saturating_sub(label + FIGURES + values));
    axis_ui::draw(frame, view.axis(), label, columns, axis);
    let names = Line::from(vec![
        Span::raw(format!(" {:>6} {:>5} ", "heard", "n")),
        Span::raw(format!("{:<width$}", "last", width = usize::from(values))),
    ])
    .fg(DIM);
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

fn label_width(decoder: Decoder) -> u16 {
    match decoder {
        Decoder::Rtl433 => LABEL,
        _ => NAME,
    }
}

fn values_width(width: u16, label: u16) -> u16 {
    (width.saturating_sub(label + FIGURES) * 3 / 5).clamp(VALUES.0, VALUES.1)
}

/// `text` in `width` columns, "…" at the end when that is not all of it.
fn cut(text: &str, width: usize) -> String {
    if text.chars().count() <= width {
        return text.to_string();
    }
    let kept: String = text.chars().take(width.saturating_sub(1)).collect();
    format!("{}…", kept.trim_end())
}

/// " rtl_433 · 433.920 MHz ± 125 kHz · 2 devices, 14 messages in 24 h", or
/// why it does not hear.
fn header_line(view: &DecodersView) -> Line<'static> {
    let dim = |text: String| Span::raw(text).fg(DIM);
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
            decoder, center_hz, ..
        } => {
            spans.push(Span::raw(format_hz(*center_hz)));
            if *decoder == Decoder::Rtl433 {
                spans.push(dim(format!(" ± {:.0} kHz", WIDTH_HZ / 2e3)));
            }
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
                channel (--pocsag, 166.35 MHz), multimon-ng hears its pages; to the radiosonde's \
                (--sonde, 405.3 MHz), rs41mod hears it; to 131.550 MHz, acarsdec hears \
                airliners' messages, to 136.975 MHz dumpvdl2; to 87.5–108 MHz, \
                redsea hears the stations' RDS.";
    match link {
        Link::Off => format!("rtl_433 is off: started with --no-rtl433. {adsb}"),
        Link::Starting => "Starting rtl_433…".into(),
        Link::Listening {
            decoder: Decoder::Rtl433,
            center_hz,
            ..
        } => format!(
            "Nothing decoded yet. rtl_433 hears {} ± {:.0} kHz; {moves} {adsb}",
            format_hz(*center_hz),
            WIDTH_HZ / 2e3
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
            decoder: Decoder::Vdl2,
            ..
        } => "No aircraft heard yet. dumpvdl2 hears VDL Mode 2 from 136.650 to 136.975 MHz: \
              an airliner in sight of the antenna sends every minute or so, a ground \
              station near by every two."
            .into(),
        Link::Listening {
            decoder: Decoder::Acars,
            ..
        } => "No aircraft's message heard yet. acarsdec hears the ACARS channels the band \
              holds, from 130.025 to 131.850 MHz: an airliner in sight of the antenna sends \
              one every few minutes, where its company has not left them for VDL Mode 2."
            .into(),
        Link::Listening {
            decoder: Decoder::Sonde,
            center_hz,
            ..
        } => format!(
            "No radiosonde heard yet. rs41mod hears {}; --sonde names another frequency: a \
             weather station's balloons fly some two hours, most twice a day, from about \
             an hour before 00 and 12 UTC.",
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
        0 => Style::new().fg(DIM),
        _ => Style::new(),
    };
    if selected {
        style = style.add_modifier(Modifier::REVERSED);
    }
    let column = label_width(view.decoder());
    let width = usize::from(column) - 1;
    let label = match view.decoder() {
        Decoder::Rtl433 => {
            let model: String = row.device.model.chars().take(MODEL).collect();
            format!("{model:<MODEL$} {}", row.name())
        }
        _ => row.name(),
    };
    let label: String = label.chars().take(width).collect();
    frame.render_widget(Span::styled(format!("{label:<width$}"), style), area);
    let values = values_width(area.width, column);
    let ago = format_ago(Duration::from_secs(
        view.now().saturating_sub(row.last_heard),
    ));
    let said = format!(
        "{}{}",
        tyres(row).trim_start(),
        summary_from(&row.said, view.here())
    );
    let said = cut(said.trim_start(), usize::from(values));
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
    for (at, &count) in cells.iter().enumerate() {
        let at = &mut frame.buffer_mut()[(area.x + column + at as u16, area.y)];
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

/// A message's lines in `width` columns: the first as before, the rest
/// of its text under its text (or under its name, when the text would
/// have too few columns there).
fn feed_lines(
    view: &DecodersView,
    at: u64,
    message: &Message,
    name: Option<String>,
    width: usize,
) -> Vec<Line<'static>> {
    let freq = message.freq_hz.map_or(String::new(), format_hz);
    let rssi = message
        .rssi_db
        .map_or(String::new(), |db| format!("{db:.1} dB"));
    let head = format!(" {}  {freq:>13}  {rssi:>8}  ", view.time_of_day(at));
    let name = name.map(|name| format!("{name}  "));
    let head_len = head.chars().count();
    let name_len = name.as_deref().map_or(0, |name| name.chars().count());
    let said: Vec<String> = message
        .fields
        .iter()
        .map(|(name, value)| format!("{name} {value}"))
        .collect();
    let first = width.saturating_sub(head_len + name_len);
    let indent = if first >= UNDER_TEXT {
        head_len + name_len
    } else {
        head_len
    };
    let mut lines = wrap(&said, first, width.saturating_sub(indent)).into_iter();
    let mut spans = vec![Span::raw(head).fg(DIM)];
    spans.extend(name.map(|name| Span::raw(name).bold()));
    spans.extend(lines.next().map(Span::raw));
    let mut shown = vec![Line::from(spans)];
    shown.extend(lines.map(|line| Line::raw(format!("{:indent$}{line}", ""))));
    shown
}

/// Fields two spaces apart in lines of `first` characters, then of
/// `rest`: a field is kept on one line when it fits one, else it fills
/// the line and goes on, broken at spaces — inside a word longer than a
/// line.
pub(crate) fn wrap(fields: &[String], first: usize, rest: usize) -> Vec<String> {
    let mut lines = Lines {
        done: Vec::new(),
        line: String::new(),
        len: 0,
        width: first,
        rest: rest.max(1),
    };
    for field in fields {
        let len = field.chars().count();
        if lines.len > 0 && lines.len + 2 + len > lines.width && len <= lines.rest {
            lines.next();
        }
        let gap = if lines.len > 0 { 2 } else { 0 };
        if lines.len + gap + len <= lines.width {
            lines.word(field, 2);
        } else {
            for (at, word) in field.split(' ').filter(|word| !word.is_empty()).enumerate() {
                lines.word(word, if at == 0 { 2 } else { 1 });
            }
        }
    }
    if lines.len > 0 || lines.done.is_empty() {
        lines.next();
    }
    lines.done
}

struct Lines {
    done: Vec<String>,
    line: String,
    len: usize,
    width: usize,
    rest: usize,
}

impl Lines {
    fn next(&mut self) {
        self.done.push(std::mem::take(&mut self.line));
        (self.len, self.width) = (0, self.rest);
    }

    /// A word, `gap` spaces after what the line holds.
    fn word(&mut self, word: &str, gap: usize) {
        let mut word: Vec<char> = word.chars().collect();
        if self.len > 0 && self.len + gap + word.len() > self.width {
            self.next();
        }
        if self.len > 0 {
            self.line.extend(std::iter::repeat_n(' ', gap));
            self.len += gap;
        }
        while self.len + word.len() > self.width {
            // Not even a character fits after the name: the next line.
            let cut = self.width - self.len;
            self.line.extend(word.drain(..cut));
            self.next();
        }
        self.len += word.len();
        self.line.extend(word);
    }
}

#[cfg(test)]
mod tests {
    use super::wrap;

    fn fields(fields: &[&str]) -> Vec<String> {
        fields.iter().map(|field| field.to_string()).collect()
    }

    #[test]
    fn a_field_stays_on_one_line_when_it_fits_one() {
        let said = fields(&["cmd 97", "tristate ZZX"]);
        assert_eq!(wrap(&said, 40, 40), ["cmd 97  tristate ZZX"]);
        assert_eq!(wrap(&said, 16, 16), ["cmd 97", "tristate ZZX"]);
        let said = fields(&["battery_ok 1", "humidity 61", "mic CHECKSUM"]);
        assert_eq!(
            wrap(&said, 30, 30),
            ["battery_ok 1  humidity 61", "mic CHECKSUM"]
        );
    }

    #[test]
    fn a_field_longer_than_a_line_fills_it_and_goes_on() {
        let said = fields(&["id 7", "message the pump stops now", "function 3"]);
        assert_eq!(
            wrap(&said, 16, 12),
            ["id 7  message", "the pump", "stops now", "function 3"]
        );
        // A word longer than a line is cut where the line ends.
        assert_eq!(
            wrap(&fields(&["id ABCDEFGHIJ"]), 6, 4),
            ["id", "ABCD", "EFGH", "IJ"]
        );
        // No room on the first line: the text begins on the next.
        assert_eq!(wrap(&fields(&["cmd 97"]), 0, 10), ["", "cmd 97"]);
        assert_eq!(wrap(&[], 10, 10), [""]);
    }
}
