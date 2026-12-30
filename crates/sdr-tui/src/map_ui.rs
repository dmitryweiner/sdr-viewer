//! Drawing a map: two pixels a cell (`▀`, its colour the upper pixel's
//! and its background the lower's), the land a dim colour and the sea
//! dark; cities as a dot and a name, the larger first and further out,
//! no name over another; the sources on top, the selected one first and
//! always named, what flies in the colour of its altitude; under them, in
//! Braille, a dim line where each was and a light blue one where it goes,
//! an arrowhead at its end; the scale at the bottom left, and the
//! altitudes' colours.

use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier, Style, Stylize};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Paragraph, Wrap};
use sdr_gps::Place;
use sdr_map::{View, world};

use crate::gps::format_metres;
use crate::lines::Lines;
use crate::map::{Kind, MapView, Marker, scale_m};

const SEA: Color = Color::Rgb(12, 24, 44);
const LAND: Color = Color::Rgb(44, 52, 42);
const CITY: Color = Color::Rgb(190, 185, 150);
const HERE: Color = Color::Rgb(250, 210, 80);

/// A city shows while a pixel is at most this many metres a person
/// lives there: the larger, the further out.
const PEOPLE_A_METRE: f64 = 50.0;

/// Below this, every city of the map's data shows.
const FEWEST_PEOPLE: f64 = 50_000.0;

/// A capital counts as so many times its people.
const CAPITAL: f64 = 3.0;

/// A vector's, whatever its source's colour is.
const VECTOR: Color = Color::Rgb(110, 210, 255);

/// Its end by where it points: to the right, then an eighth of a turn
/// clockwise each.
const ARROWHEADS: [&str; 8] = ["►", "◢", "▼", "◣", "◄", "◤", "▲", "◥"];

/// The colours of altitudes from the sea to `HIGH_M`, evenly apart.
const ALTITUDES: [(u8, u8, u8); 3] = [(240, 70, 60), (240, 210, 70), (70, 220, 90)];
const HIGH_M: f64 = 10_000.0;

/// How many cells show them.
const ALTITUDE_CELLS: usize = 10;

/// A trail's colour is so much of its source's.
const TRAIL_LIGHT: f64 = 0.65;

/// The scale bar is at most this many cells.
const SCALE_CELLS: f64 = 20.0;

/// A cell of the map: its column and its row.
type Cell = (usize, usize);

/// The map in `area`; `unplaced` sources tell no position.
pub(crate) fn draw(
    frame: &mut Frame,
    map: &MapView,
    markers: &[Marker],
    here: Option<Place>,
    unplaced: usize,
    area: Rect,
) {
    let (width, height) = (usize::from(area.width), usize::from(area.height));
    let Some(view) = map.view(markers, here, width, height * 2) else {
        let text = "Nothing here has told where it is yet: a node's position, an aircraft's, \
                    a ship's or an APRS station's shows on the map. v: the list.";
        let text = Paragraph::new(text)
            .centered()
            .wrap(Wrap { trim: true })
            .dark_gray();
        frame.render_widget(text, area);
        return;
    };
    let land = map.cache().land(world(), &view);
    let buffer = frame.buffer_mut();
    let colour = |on: bool| if on { LAND } else { SEA };
    for y in 0..height {
        for x in 0..width {
            let upper = land[2 * y * width + x];
            let lower = land[(2 * y + 1) * width + x];
            buffer[(area.x + x as u16, area.y + y as u16)]
                .set_symbol("▀")
                .set_style(Style::new().fg(colour(upper)).bg(colour(lower)));
        }
    }
    let cell_at = |(x, y): (f64, f64)| {
        let (x, y) = (x.floor(), (y / 2.0).floor());
        ((0.0..width as f64).contains(&x) && (0.0..height as f64).contains(&y))
            .then_some((x as usize, y as usize))
    };
    let cell = |place: Place| cell_at(view.pixel(place));
    let mut taken = vec![false; width * height];
    // The scale's corner is no city's.
    let unseen = (markers.iter())
        .filter(|marker| cell(marker.place).is_none())
        .count();
    let mut scale = scale_line(&view, map.auto(), unseen, unplaced);
    let flying = |marker: &Marker| marker.altitude_m.is_some() && cell(marker.place).is_some();
    if markers.iter().any(flying) {
        let altitudes = altitude_spans();
        if scale.width() + altitudes.iter().map(Span::width).sum::<usize>() <= width {
            scale.spans.extend(altitudes);
        }
    }
    let scale_width = (scale.width()).min(width);
    let bottom = (height - 1) * width;
    taken[bottom..bottom + scale_width].fill(true);
    // The sources' places and names first, so no city takes them.
    let mut order: Vec<&Marker> = markers.iter().collect();
    order.sort_by_key(|marker| (!marker.selected, !marker.fresh));
    // Where they were, and over that where they go, the selected's last.
    let mut lines = Lines::new(width, height);
    for marker in order.iter().rev() {
        for leg in &marker.trail {
            let color = dimmed(color_at(marker, leg.altitude_m));
            lines.add(view.pixel(leg.from), view.pixel(leg.to), color);
        }
    }
    let mut vectors = Lines::new(width, height);
    let mut arrowheads = Vec::new();
    for marker in order.iter().rev().filter(|m| cell(m.place).is_some()) {
        if let Some(to) = marker.heads_to(&view) {
            let from = view.pixel(marker.place);
            lines.add(from, to, VECTOR);
            vectors.add(from, to, VECTOR);
            arrowheads.extend(cell_at(to).map(|at| (at, arrowhead(from, to))));
        }
    }
    lines.draw(frame.buffer_mut(), area);
    for (at, symbol) in arrowheads {
        put(frame, area, at, symbol, Style::new().fg(VECTOR));
    }
    let mut placed: Vec<(&Marker, Cell, Option<Cell>)> = Vec::new();
    for marker in &order {
        let Some(at) = cell(marker.place) else {
            continue;
        };
        taken[at.1 * width + at.0] = true;
        placed.push((*marker, at, None));
    }
    let here_marker = here.and_then(cell);
    if let Some(at) = here_marker {
        taken[at.1 * width + at.0] = true;
    }
    // A name goes beside the vectors rather than over them, if it can.
    let vectors: Vec<bool> = vectors.taken().collect();
    let mut name = |at, text: &str, anyway| {
        let from = room_for(|cell| taken[cell] || vectors[cell], width, at, text, false)
            .or_else(|| room_for(|cell| taken[cell], width, at, text, anyway))?;
        let first = from.1 * width + from.0;
        taken[first..first + text.chars().count()].fill(true);
        Some(from)
    };
    for (marker, at, label) in &mut placed {
        *label = name(*at, &marker.label, marker.selected);
    }
    let here_label = here_marker.map(|at| (at, name(at, "here", false)));
    // No city's name hides where a source goes.
    (taken.iter_mut().zip(&vectors)).for_each(|(taken, vector)| *taken |= vector);
    // Cities, the most people first, where they fit.
    let fewest = (view.metres_per_pixel * PEOPLE_A_METRE).max(FEWEST_PEOPLE);
    for city in &world().cities {
        let weight = f64::from(city.people) * if city.capital { CAPITAL } else { 1.0 };
        if weight < fewest {
            continue;
        }
        let place = Place {
            latitude: city.latitude,
            longitude: city.longitude,
        };
        let Some(at) = cell(place) else { continue };
        let text = format!("·{}", city.name);
        let len = text.chars().count();
        let cells = at.1 * width + at.0..at.1 * width + at.0 + len;
        if at.0 + len > width || taken[cells.clone()].iter().any(|&on| on) {
            continue;
        }
        taken[cells].fill(true);
        let style = Style::new().fg(CITY);
        let style = if city.capital { style.bold() } else { style };
        put(frame, area, at, &text, style);
    }
    for (marker, at, label) in placed {
        // What flies with a vector is a dot: the triangle is at its end.
        let heads = marker.kind.flies() && marker.heads_to(&view).is_some();
        let symbol = if heads { "●" } else { look(marker.kind).0 };
        let colour = color_at(marker, marker.altitude_m);
        let style = Style::new().fg(colour).add_modifier(Modifier::BOLD);
        put(frame, area, at, symbol, style);
        if let Some(from) = label {
            let style = if marker.selected {
                Style::new().fg(Color::Black).bg(colour).bold()
            } else {
                Style::new().fg(colour)
            };
            put(frame, area, from, &marker.label, style);
        }
    }
    if let Some((at, label)) = here_label {
        put(frame, area, at, "⊕", Style::new().fg(HERE).bold());
        if let Some(from) = label {
            put(frame, area, from, "here", Style::new().fg(HERE));
        }
    }
    let at = Rect {
        y: area.y + area.height.saturating_sub(1),
        height: 1,
        width: scale_width as u16,
        ..area
    };
    frame.render_widget(scale, at);
}

/// Where a name goes beside the cell `at`: right of it, else left, when
/// none of the cells there is `taken` (or `anyway`, for the selected).
fn room_for(
    taken: impl Fn(usize) -> bool,
    width: usize,
    at: Cell,
    label: &str,
    anyway: bool,
) -> Option<Cell> {
    let len = label.chars().count();
    let row = at.1 * width;
    let right = (at.0 + 2, at.0 + 2 + len);
    let left = (at.0.checked_sub(len + 1), at.0.saturating_sub(1));
    let free = |(from, to): (usize, usize)| to <= width && !(row + from..row + to).any(&taken);
    let from = if free(right) || (anyway && right.1 <= width) {
        Some(right.0)
    } else if let (Some(from), to) = left
        && (free((from, to)) || anyway)
    {
        Some(from)
    } else {
        None
    }?;
    Some((from, at.1))
}

/// The arrowhead of a vector between two of the map's pixels.
fn arrowhead(from: (f64, f64), to: (f64, f64)) -> &'static str {
    let eighths = (to.1 - from.1).atan2(to.0 - from.0) / std::f64::consts::FRAC_PI_4;
    ARROWHEADS[(eighths.round() as i64).rem_euclid(8) as usize]
}

/// A source's colour: of its altitude when it tells one, else its kind's;
/// dark when its position is old.
fn color_at(marker: &Marker, altitude_m: Option<f64>) -> Color {
    match altitude_m.filter(|_| marker.kind.flies()) {
        _ if !marker.fresh => Color::DarkGray,
        Some(metres) => altitude_color(metres),
        None => look(marker.kind).1,
    }
}

/// Red at the sea, yellow half way, green from `HIGH_M` up.
fn altitude_color(metres: f64) -> Color {
    let steps = (ALTITUDES.len() - 1) as f64;
    let at = (metres / HIGH_M).clamp(0.0, 1.0) * steps;
    let below = (at as usize).min(ALTITUDES.len() - 2);
    let share = at - below as f64;
    let (low, high) = (ALTITUDES[below], ALTITUDES[below + 1]);
    let mix = |low: u8, high: u8| {
        (f64::from(low) + share * (f64::from(high) - f64::from(low))).round() as u8
    };
    Color::Rgb(mix(low.0, high.0), mix(low.1, high.1), mix(low.2, high.2))
}

fn dimmed(color: Color) -> Color {
    let dim = |part: u8| (f64::from(part) * TRAIL_LIGHT) as u8;
    match color {
        Color::Rgb(r, g, b) => Color::Rgb(dim(r), dim(g), dim(b)),
        other => other,
    }
}

/// "0 ██████████ 10 km", each cell the colour of its altitude.
fn altitude_spans() -> Vec<Span<'static>> {
    let cells = (0..ALTITUDE_CELLS).map(|cell| {
        let share = cell as f64 / (ALTITUDE_CELLS - 1) as f64;
        Span::raw("█").fg(altitude_color(share * HIGH_M))
    });
    let mut spans = vec![Span::raw(" 0 ").white()];
    spans.extend(cells);
    spans.push(Span::raw(format!(" {} up ", format_metres(HIGH_M))).white());
    spans
}

fn look(kind: Kind) -> (&'static str, Color) {
    match kind {
        Kind::Node => ("●", Color::Rgb(90, 200, 120)),
        Kind::Own => ("◉", Color::Rgb(90, 200, 120)),
        Kind::Aircraft => ("▲", Color::Rgb(110, 210, 230)),
        Kind::Ship => ("◆", Color::Rgb(100, 160, 255)),
        Kind::Station => ("■", Color::Rgb(220, 130, 220)),
        Kind::Balloon => ("○", Color::Rgb(250, 200, 90)),
        Kind::Other => ("●", Color::White),
    }
}

/// Text from the cell `at`, over the map's colours.
fn put(frame: &mut Frame, area: Rect, (x, y): (usize, usize), text: &str, style: Style) {
    let buffer = frame.buffer_mut();
    for (at, symbol) in text.chars().enumerate() {
        let x = x + at;
        if x >= usize::from(area.width) {
            return;
        }
        let cell = &mut buffer[(area.x + x as u16, area.y + y as u16)];
        // A style without a background keeps the lower pixel's colour.
        cell.set_char(symbol).set_style(style);
    }
}

/// "━━━━━━━━ 5 km", for the bottom left, the automatic scale while it is
/// on, and how many sources are out of sight and tell no position.
fn scale_line(view: &View, auto: bool, unseen: usize, unplaced: usize) -> Line<'static> {
    let length = scale_m(view.metres_per_pixel * SCALE_CELLS);
    let cells = (length / view.metres_per_pixel).round().max(1.0) as usize;
    let mut spans = vec![
        Span::raw(" "),
        Span::raw("━".repeat(cells)).white(),
        Span::raw(format!(" {} ", format_metres(length))).white(),
    ];
    if auto {
        spans.push(Span::raw(" auto ").fg(HERE));
    }
    if unseen > 0 {
        spans.push(Span::raw(format!(" {unseen} out of sight ")).gray());
    }
    if unplaced > 0 {
        let tell = if unplaced == 1 { "tells" } else { "tell" };
        spans.push(Span::raw(format!(" {unplaced} more {tell} no position ")).gray());
    }
    Line::from(spans).bg(Color::Black)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_arrowhead_points_where_its_vector_does() {
        // Down is more on a screen.
        for (to, symbol) in [
            ((9.0, 0.0), "►"),
            ((9.0, 3.0), "►"),
            ((9.0, 8.0), "◢"),
            ((0.0, 9.0), "▼"),
            ((-9.0, 9.0), "◣"),
            ((-9.0, 0.0), "◄"),
            ((-9.0, -0.1), "◄"),
            ((-9.0, -9.0), "◤"),
            ((0.0, -9.0), "▲"),
            ((9.0, -9.0), "◥"),
        ] {
            let to = (50.0 + to.0, 50.0 + to.1);
            assert_eq!(arrowhead((50.0, 50.0), to), symbol, "{to:?}");
        }
    }

    #[test]
    fn altitudes_go_from_red_at_the_sea_over_yellow_to_green_at_ten_kilometres() {
        assert_eq!(altitude_color(0.0), Color::Rgb(240, 70, 60));
        assert_eq!(altitude_color(2_500.0), Color::Rgb(240, 140, 65));
        assert_eq!(altitude_color(5_000.0), Color::Rgb(240, 210, 70));
        assert_eq!(altitude_color(10_000.0), Color::Rgb(70, 220, 90));
        // Below the sea by its pressure, and above the scale.
        assert_eq!(altitude_color(-50.0), altitude_color(0.0));
        assert_eq!(altitude_color(14_000.0), altitude_color(10_000.0));
    }
}
