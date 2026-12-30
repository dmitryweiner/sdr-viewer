//! Thin lines over a map, in Braille: two dots across and four down a
//! cell, so a map's pixel (two a cell, one over the other) is 2 × 2 dots.
//! A cell has one colour, the last line's through it.

use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Color, Style};

/// The dot of a Braille cell, two across and four down.
pub(crate) fn dot(x: usize, y: usize) -> u8 {
    const DOTS: [[u8; 4]; 2] = [[0x01, 0x02, 0x04, 0x40], [0x08, 0x10, 0x20, 0x80]];
    DOTS[x][y]
}

pub(crate) fn symbol(dots: u8) -> char {
    char::from_u32(0x2800 + u32::from(dots)).unwrap_or(' ')
}

pub(crate) struct Lines {
    width: usize,
    height: usize,
    cells: Vec<Option<(u8, Color)>>,
}

impl Lines {
    /// Over `width` × `height` cells.
    pub fn new(width: usize, height: usize) -> Lines {
        Lines {
            width,
            height,
            cells: vec![None; width * height],
        }
    }

    /// A line between two of the map's pixels, as far as it is in sight,
    /// one dot wide.
    pub fn add(&mut self, from: (f64, f64), to: (f64, f64), color: Color) {
        self.line(from, to, color, false);
    }

    /// The same, two dots wide.
    pub fn add_bold(&mut self, from: (f64, f64), to: (f64, f64), color: Color) {
        self.line(from, to, color, true);
    }

    fn line(&mut self, from: (f64, f64), to: (f64, f64), color: Color, bold: bool) {
        let (across, down) = (self.width as f64 * 2.0, self.height as f64 * 4.0);
        let from = (from.0 * 2.0, from.1 * 2.0);
        let to = (to.0 * 2.0, to.1 * 2.0);
        let Some((from, to)) = clip(from, to, across, down) else {
            return;
        };
        let (dx, dy) = (to.0 - from.0, to.1 - from.1);
        // The second dot is beside the line, not further along it.
        let beside = match dx.abs() > dy.abs() {
            true => (0.0, 1.0),
            false => (1.0, 0.0),
        };
        let steps = dx.abs().max(dy.abs()).ceil().max(1.0);
        for step in 0..=steps as usize {
            let share = step as f64 / steps;
            let (x, y) = (from.0 + dx * share, from.1 + dy * share);
            self.dot(x, y, color);
            if bold {
                self.dot(x + beside.0, y + beside.1, color);
            }
        }
    }

    fn dot(&mut self, x: f64, y: f64, color: Color) {
        // The far edges are the next cell's.
        let x = (x as usize).min(self.width * 2 - 1);
        let y = (y as usize).min(self.height * 4 - 1);
        let cell = &mut self.cells[y / 4 * self.width + x / 2];
        let dots = cell.map_or(0, |(dots, _)| dots);
        *cell = Some((dots | dot(x % 2, y % 4), color));
    }

    /// Whether a line goes through each cell, row by row.
    pub fn taken(&self) -> impl Iterator<Item = bool> {
        self.cells.iter().map(Option::is_some)
    }

    /// Over what `area` shows, whose lower pixels' colour stays.
    pub fn draw(&self, buffer: &mut Buffer, area: Rect) {
        for (at, cell) in self.cells.iter().enumerate() {
            let Some((dots, color)) = *cell else { continue };
            let (x, y) = (at % self.width, at / self.width);
            buffer[(area.x + x as u16, area.y + y as u16)]
                .set_char(symbol(dots))
                .set_style(Style::new().fg(color));
        }
    }
}

/// The piece of a line inside 0..`across` × 0..`down` (Liang–Barsky).
fn clip(
    from: (f64, f64),
    to: (f64, f64),
    across: f64,
    down: f64,
) -> Option<((f64, f64), (f64, f64))> {
    let (dx, dy) = (to.0 - from.0, to.1 - from.1);
    let (mut first, mut last) = (0.0f64, 1.0f64);
    for (step, room) in [
        (-dx, from.0),
        (dx, across - from.0),
        (-dy, from.1),
        (dy, down - from.1),
    ] {
        if step == 0.0 {
            if room < 0.0 {
                return None;
            }
        } else if step < 0.0 {
            first = first.max(room / step);
        } else {
            last = last.min(room / step);
        }
    }
    let at = |share: f64| (from.0 + dx * share, from.1 + dy * share);
    (first <= last).then(|| (at(first), at(last)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rows(lines: &Lines) -> Vec<String> {
        let area = Rect::new(0, 0, lines.width as u16, lines.height as u16);
        let mut buffer = Buffer::empty(area);
        lines.draw(&mut buffer, area);
        (0..area.height)
            .map(|y| (0..area.width).map(|x| buffer[(x, y)].symbol()).collect())
            .collect()
    }

    #[test]
    fn a_line_is_dots_two_across_and_four_down_a_cell() {
        let mut lines = Lines::new(4, 2);
        // Along the first pixels, and down the third column's left dots.
        lines.add((0.0, 0.0), (1.9, 0.0), Color::Red);
        lines.add((2.0, 0.0), (2.0, 3.9), Color::Blue);
        assert_eq!(rows(&lines), ["⠉⠉⡇ ", "  ⡇ "]);
        let taken: Vec<bool> = lines.taken().collect();
        assert_eq!(taken, [true, true, true, false, false, false, true, false]);
    }

    #[test]
    fn a_bold_line_is_two_dots_wide() {
        let mut lines = Lines::new(4, 2);
        lines.add_bold((0.0, 0.0), (1.9, 0.0), Color::Red);
        lines.add_bold((2.0, 0.0), (2.0, 3.9), Color::Blue);
        // The last row and column have no room for the second.
        lines.add_bold((0.0, 3.9), (0.9, 3.9), Color::Red);
        assert_eq!(rows(&lines), ["⠛⠛⣿ ", "⣀ ⣿ "]);
    }

    #[test]
    fn a_line_from_far_away_to_far_away_shows_where_it_crosses() {
        let mut lines = Lines::new(3, 1);
        lines.add((-1e9, 0.0), (1e9, 0.0), Color::Red);
        assert_eq!(rows(&lines), ["⠉⠉⠉"]);
        let mut lines = Lines::new(3, 1);
        lines.add((-5.0, -5.0), (9.0, -5.0), Color::Red);
        lines.add((-5.0, 1.0), (-1.0, 1.0), Color::Red);
        lines.add((4.0, 0.0), (9.0, 0.0), Color::Red);
        assert_eq!(rows(&lines), ["   "]);
    }

    #[test]
    fn a_line_of_no_length_is_a_dot() {
        let mut lines = Lines::new(1, 1);
        lines.add((0.6, 1.6), (0.6, 1.6), Color::Red);
        assert_eq!(rows(&lines), ["⢀"]);
    }
}
