//! The colours of text that is not the main thing on a screen.

use ratatui::style::Color;

/// Words beside what they explain: axes, units, hints. Not the terminal's
/// own dark gray, which is as good as unread on a small screen.
pub(crate) const DIM: Color = Color::Rgb(145, 145, 155);

/// What is there to be looked through: a dot where nothing was, the line of
/// the cursor.
pub(crate) const FAINT: Color = Color::Rgb(85, 85, 95);

#[cfg(test)]
mod tests {
    use super::*;

    /// The contrast of two colours as WCAG counts it, 1 to 21.
    fn contrast(one: Color, other: Color) -> f64 {
        let luminance = |colour| {
            let Color::Rgb(r, g, b) = colour else {
                panic!("{colour:?}")
            };
            let part = |value: u8| match f64::from(value) / 255.0 {
                low if low <= 0.03928 => low / 12.92,
                high => ((high + 0.055) / 1.055).powf(2.4),
            };
            0.2126 * part(r) + 0.7152 * part(g) + 0.0722 * part(b)
        };
        let (one, other) = (luminance(one), luminance(other));
        (one.max(other) + 0.05) / (one.min(other) + 0.05)
    }

    #[test]
    fn dim_words_can_be_read_on_a_dark_terminal() {
        for background in [Color::Rgb(0, 0, 0), Color::Rgb(40, 40, 40)] {
            assert!(contrast(DIM, background) >= 4.5, "{background:?}");
        }
    }
}
