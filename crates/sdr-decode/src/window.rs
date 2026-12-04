//! The window of the band `rtl_433` hears: 250 kHz, the width it takes
//! by itself, cut out of the band the app receives and narrowed.

/// The window's width.
pub const WIDTH_HZ: f64 = 250_000.0;

/// Where the window is when the band holds it and nothing else was
/// chosen: the ISM sensors' frequency.
pub const DEFAULT_HZ: f64 = 433.92e6;

/// Of the rate, the band's share on either side of its centre that is
/// heard well: a receiver's filters roll its edges off (the sweep keeps
/// 0.8 of the rate too).
const HEARD: f64 = 0.4;

/// Whether a band centred on `center_hz` and received at `rate` holds a
/// window around `hz`.
pub fn holds(center_hz: f64, rate: u32, hz: f64) -> bool {
    (hz - center_hz).abs() + WIDTH_HZ / 2.0 <= HEARD * f64::from(rate)
}

/// The middle of the window in such a band: `chosen` when the band holds
/// a window there, otherwise 433.92 MHz when it holds that, otherwise its
/// own middle — the whole band, when it is no wider than a window.
pub fn center(center_hz: f64, rate: u32, chosen: Option<f64>) -> f64 {
    [chosen, Some(DEFAULT_HZ)]
        .into_iter()
        .flatten()
        .find(|&hz| holds(center_hz, rate, hz))
        .unwrap_or(center_hz)
}

#[cfg(test)]
mod tests {
    use super::*;

    const RATE: u32 = 2_400_000;

    #[test]
    fn the_window_is_on_the_sensors_frequency_while_the_band_holds_it() {
        assert_eq!(center(433.92e6, RATE, None), 433.92e6);
        assert_eq!(center(434.5e6, RATE, None), 433.92e6);
        // 960 kHz either side are heard well: 433.92 with its 125 kHz is
        // not, beyond 835 kHz from the centre.
        assert!(holds(434.755e6, RATE, 433.92e6));
        assert!(!holds(434.756e6, RATE, 433.92e6));
        assert_eq!(center(434.8e6, RATE, None), 434.8e6);
        assert_eq!(center(868.3e6, RATE, None), 868.3e6);
    }

    #[test]
    fn a_window_chosen_is_kept_while_the_band_holds_it() {
        assert_eq!(center(433.92e6, RATE, Some(434.4e6)), 434.4e6);
        // Too near the band's edge: back to where it would be.
        assert_eq!(center(433.92e6, RATE, Some(434.8e6)), 433.92e6);
        assert_eq!(center(868.3e6, RATE, Some(434.4e6)), 868.3e6);
    }

    #[test]
    fn a_band_no_wider_than_a_window_is_heard_whole() {
        assert_eq!(center(433.9e6, 250_000, None), 433.9e6);
        assert_eq!(center(433.9e6, 250_000, Some(433.92e6)), 433.9e6);
    }
}
