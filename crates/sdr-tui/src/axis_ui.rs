//! Drawing a time axis over rows of ticks: what a column stands for on
//! the left, the clock's marks along it, "now" at its right end.

use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::Stylize;
use ratatui::text::{Line, Span};

use crate::axis::TimeAxis;
use crate::style::DIM;

/// The axis over `columns` that begin `label` columns into `area`.
pub(crate) fn draw(frame: &mut Frame, axis: &TimeAxis, label: u16, columns: usize, area: Rect) {
    let scale = Line::from(vec![
        Span::raw(format!(" {}", axis.scale_name())),
        Span::raw(" a column").fg(DIM),
    ]);
    frame.render_widget(scale, area);
    let strip = Rect {
        x: area.x + label,
        width: columns as u16,
        ..area
    };
    frame.render_widget(Line::from("now").fg(DIM).right_aligned(), strip);
    // A mark begins at its column, apart from the next and short of "now".
    let mut free = 0;
    for (column, time) in axis.marks(columns) {
        if column < free || column + time.len() + 1 > columns.saturating_sub(3) {
            continue;
        }
        let at = Rect {
            x: strip.x + column as u16,
            width: time.len() as u16,
            ..strip
        };
        frame.render_widget(Line::from(time.clone()).fg(DIM), at);
        free = column + time.len() + 1;
    }
}
