//! The map of a screen's sources (`v` on the pulse and on the decoders):
//! what is shown there, and which part of the world. It opens fitted to
//! every source and our fix; `+` and `-` zoom around the selected
//! source, or around us. No state of the sources is its own: each screen
//! hands it its `Marker`s.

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

#[derive(Debug, Clone, Default)]
pub struct MapView {
    /// The map is shown in place of the list.
    pub shown: bool,
    /// Steps closer (above 0) or further (below) than the fit.
    zoom: i32,
    cache: LandCache,
}

impl MapView {
    /// `v`: the map or the list; the map opens fitted again.
    pub fn toggle(&mut self) {
        self.shown = !self.shown;
        self.zoom = 0;
    }

    pub fn zoom_in(&mut self) {
        self.zoom = (self.zoom + 1).min(STEPS);
    }

    pub fn zoom_out(&mut self) {
        self.zoom = (self.zoom - 1).max(-STEPS);
    }

    pub fn zoom(&self) -> i32 {
        self.zoom
    }

    pub(crate) fn cache(&self) -> &LandCache {
        &self.cache
    }

    /// The part of the world shown in `width` × `height` pixels: every
    /// marker and `here` fitted, then zoomed around the selected marker,
    /// else `here`, else the fit's middle. None with nothing to show.
    pub fn view(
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
    fn the_scale_bar_is_a_round_length() {
        assert_eq!(scale_m(1234.0), 1000.0);
        assert_eq!(scale_m(2600.0), 2000.0);
        assert_eq!(scale_m(74_000.0), 50_000.0);
        assert_eq!(scale_m(9.0), 5.0);
    }
}
