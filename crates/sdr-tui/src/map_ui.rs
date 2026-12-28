//! Drawing a map: two pixels a cell (`▀`, its colour the upper pixel's
//! and its background the lower's), the land a dim colour and the sea
//! dark; cities as a dot and a name, the larger first and further out,
//! no name over another; the sources on top, the selected one first and
//! always named; the scale at the bottom left.

use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier, Style, Stylize};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Paragraph, Wrap};
use sdr_gps::Place;
use sdr_map::{View, world};

use crate::gps::format_metres;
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

/// The scale bar is at most this many cells.
const SCALE_CELLS: f64 = 20.0;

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
    let cell = |place: Place| {
        let (x, y) = view.pixel(place);
        let (x, y) = (x.floor(), (y / 2.0).floor());
        ((0.0..width as f64).contains(&x) && (0.0..height as f64).contains(&y))
            .then_some((x as usize, y as usize))
    };
    let mut taken = vec![false; width * height];
    // The scale's corner is no city's.
    let unseen = (markers.iter())
        .filter(|marker| cell(marker.place).is_none())
        .count();
    let scale = scale_line(&view, map.auto(), unseen, unplaced);
    let scale_width = (scale.width()).min(width);
    let bottom = (height - 1) * width;
    taken[bottom..bottom + scale_width].fill(true);
    // The sources' places and names first, so no city takes them.
    let mut order: Vec<&Marker> = markers.iter().collect();
    order.sort_by_key(|marker| (!marker.selected, !marker.fresh));
    let mut placed = Vec::new();
    let here_marker = here.and_then(cell).map(|at| (at, "here".to_string()));
    for marker in &order {
        let Some(at) = cell(marker.place) else {
            continue;
        };
        taken[at.1 * width + at.0] = true;
        let label = room_for(&mut taken, width, at, &marker.label, marker.selected);
        placed.push((*marker, at, label));
    }
    let here_label = here_marker.map(|(at, text)| {
        taken[at.1 * width + at.0] = true;
        (at, room_for(&mut taken, width, at, &text, false))
    });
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
        let (symbol, colour) = look(marker.kind);
        let colour = if marker.fresh {
            colour
        } else {
            Color::DarkGray
        };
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
/// the cells there are free (or `anyway`, for the selected); marks them.
fn room_for(
    taken: &mut [bool],
    width: usize,
    at: (usize, usize),
    label: &str,
    anyway: bool,
) -> Option<(usize, usize)> {
    let len = label.chars().count();
    let row = at.1 * width;
    let right = (at.0 + 2, at.0 + 2 + len);
    let left = (at.0.checked_sub(len + 1), at.0.saturating_sub(1));
    let free = |taken: &[bool], (from, to): (usize, usize)| {
        to <= width && taken[row + from..row + to].iter().all(|&on| !on)
    };
    let from = if free(taken, right) || (anyway && right.1 <= width) {
        Some(right.0)
    } else if let (Some(from), to) = left
        && (free(taken, (from, to)) || anyway)
    {
        Some(from)
    } else {
        None
    }?;
    taken[row + from..row + from + len].fill(true);
    Some((from, at.1))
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
