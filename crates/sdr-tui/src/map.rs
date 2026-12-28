//! The map of a screen's sources (`v` on the pulse and on the decoders):
//! what is shown there, and which part of the world. It opens fitted to
//! every source and our fix; `+` and `-` zoom around the selected
//! source, or around us. The arrows move it: from then on it stays where
//! it was put, `+` and `-` around its middle, until `c` fits it again.
//! No state of the sources is its own: each screen hands it its
//! `Marker`s.

use std::sync::Mutex;

use sdr_gps::Place;
use sdr_map::{LandCache, View};

/// What sort of source a marker is: its symbol and colour.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// A Meshtastic node; the one the app talks to is `Own`.
    Node,
    Own,
    Aircraft,
    Ship,
    /// An APRS station.
    Station,
    /// A radiosonde.
    Balloon,
    Other,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Marker {
    pub place: Place,
    pub label: String,
    pub kind: Kind,
    /// Its position is recent: an old one is dimmed.
    pub fresh: bool,
    pub selected: bool,
}

/// How many times closer each `+` is.
const STEP: f64 = 2.0;

/// The most steps either way.
const STEPS: i32 = 16;

#[derive(Debug, Default)]
pub struct MapView {
    /// The map is shown in place of the list.
    pub shown: bool,
    /// Steps closer (above 0) or further (below) than the fit.
    zoom: i32,
    /// Where the arrows put it: its middle and its metres a pixel, which
    /// the sources no longer move.
    put: Option<(Place, f64)>,
    /// The view last drawn, which the arrows move from.
    drawn: Mutex<Option<View>>,
    cache: LandCache,
}

/// A copy forgets what was drawn: the next drawing tells it again.
impl Clone for MapView {
    fn clone(&self) -> Self {
        MapView {
            shown: self.shown,
            zoom: self.zoom,
            put: self.put,
            drawn: Mutex::default(),
            cache: LandCache::default(),
        }
    }
}

impl MapView {
    /// `v`: the map or the list; the map opens fitted again.
    pub fn toggle(&mut self) {
        self.shown = !self.shown;
        self.fit_again();
    }

    /// `c`: every source in sight again, as the map opened.
    pub fn fit_again(&mut self) {
        self.zoom = 0;
        self.put = None;
    }

    pub fn zoom_in(&mut self) {
        match &mut self.put {
            Some((_, metres)) => *metres /= STEP,
            None => self.zoom = (self.zoom + 1).min(STEPS),
        }
    }

    pub fn zoom_out(&mut self) {
        match &mut self.put {
            Some((_, metres)) => *metres *= STEP,
            None => self.zoom = (self.zoom - 1).max(-STEPS),
        }
    }

    /// The arrows: the map moved by shares of its width and height
    /// (right and down above 0) from where it was last drawn.
    pub fn pan(&mut self, across: f64, down: f64) {
        let drawn = *self
            .drawn
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some(view) = drawn {
            let moved = view.moved(across * view.width as f64, down * view.height as f64);
            self.put = Some((moved.center, moved.metres_per_pixel));
        }
    }

    /// Whether the arrows have put it somewhere.
    pub fn is_put(&self) -> bool {
        self.put.is_some()
    }

    pub fn zoom(&self) -> i32 {
        self.zoom
    }

    pub(crate) fn cache(&self) -> &LandCache {
        &self.cache
    }

    /// The part of the world shown in `width` × `height` pixels: where
    /// the arrows put it; else every marker and `here` fitted, then
    /// zoomed around the selected marker, else `here`, else the fit's
    /// middle. None with nothing to show and nowhere put.
    pub fn view(
        &self,
        markers: &[Marker],
        here: Option<Place>,
        width: usize,
        height: usize,
    ) -> Option<View> {
        let view = match self.put {
            Some((center, metres_per_pixel)) => Some(
                View {
                    center,
                    metres_per_pixel,
                    width,
                    height,
                }
                .zoomed(1.0, center),
            ),
            None => self.fitted(markers, here, width, height),
        };
        *self
            .drawn
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) = view;
        view
    }

    fn fitted(
        &self,
        markers: &[Marker],
        here: Option<Place>,
        width: usize,
        height: usize,
    ) -> Option<View> {
        let places: Vec<Place> = (markers.iter().map(|marker| marker.place))
            .chain(here)
            .collect();
        let fit = View::fit(&places, width, height)?;
        if self.zoom == 0 {
            return Some(fit);
        }
        let selected = markers.iter().find(|marker| marker.selected);
        let around = selected
            .map(|marker| marker.place)
            .or(here)
            .unwrap_or(fit.center);
        Some(fit.zoomed(STEP.powi(self.zoom), around))
    }
}

/// A round length for the scale bar no longer than `most_m`: 1, 2 or 5
/// times a power of ten metres.
pub fn scale_m(most_m: f64) -> f64 {
    let power = 10f64.powf(most_m.max(1.0).log10().floor());
    [5.0, 2.0, 1.0]
        .into_iter()
        .map(|times| times * power)
        .find(|&length| length <= most_m)
        .unwrap_or(power)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn marker(latitude: f64, longitude: f64, selected: bool) -> Marker {
        Marker {
            place: Place {
                latitude,
                longitude,
            },
            label: "x".into(),
            kind: Kind::Other,
            fresh: true,
            selected,
        }
    }

    #[test]
    fn the_map_opens_fitted_and_zooms_around_the_selection_or_us() {
        let mut map = MapView::default();
        assert_eq!(map.view(&[], None, 100, 50), None);
        let markers = [marker(32.0, 34.0, false), marker(33.0, 35.0, false)];
        let fit = map.view(&markers, None, 100, 50).unwrap();
        assert_eq!(
            fit.center,
            Place {
                latitude: 32.5,
                longitude: 34.5
            }
        );
        map.zoom_in();
        let here = Place {
            latitude: 32.2,
            longitude: 34.3,
        };
        let closer = map.view(&markers, Some(here), 100, 50).unwrap();
        assert_eq!(closer.center, here);
        let selected = [marker(32.0, 34.0, true), marker(33.0, 35.0, false)];
        let closer = map.view(&selected, Some(here), 100, 50).unwrap();
        assert_eq!(closer.center, selected[0].place);
        // `v` twice: the fit again.
        map.toggle();
        map.toggle();
        assert_eq!(map.zoom(), 0);
    }

    #[test]
    fn the_arrows_put_the_map_where_the_sources_no_longer_move_it() {
        let mut map = MapView::default();
        let markers = [marker(32.0, 34.0, false), marker(33.0, 35.0, false)];
        // Nothing drawn yet: nothing to move.
        map.pan(0.25, 0.0);
        assert!(!map.is_put());
        let fit = map.view(&markers, None, 100, 50).unwrap();
        map.pan(0.25, 0.0);
        let put = map.view(&markers, None, 100, 50).unwrap();
        assert_eq!(put, fit.moved(25.0, 0.0));
        // A source that moves does not move the map, + is around its
        // middle, and c fits it again.
        let moved = [marker(30.0, 34.0, false), marker(33.0, 35.0, false)];
        assert_eq!(map.view(&moved, None, 100, 50).unwrap(), put);
        map.zoom_in();
        let closer = map.view(&moved, None, 100, 50).unwrap();
        assert_eq!(closer.center, put.center);
        assert_eq!(closer.metres_per_pixel, put.metres_per_pixel / 2.0);
        map.fit_again();
        assert_eq!(
            map.view(&markers, None, 100, 50),
            View::fit(&[markers[0].place, markers[1].place], 100, 50)
        );
        // v twice opens it fitted too.
        map.pan(0.0, -1.0);
        map.toggle();
        map.toggle();
        assert!(!map.is_put());
    }

    #[test]
    fn the_scale_bar_is_a_round_length() {
        assert_eq!(scale_m(1234.0), 1000.0);
        assert_eq!(scale_m(2600.0), 2000.0);
        assert_eq!(scale_m(74_000.0), 50_000.0);
        assert_eq!(scale_m(9.0), 5.0);
    }
}
