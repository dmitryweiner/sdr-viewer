//! The map of a screen's sources (`v` on the pulse and on the decoders):
//! what is shown there, and which part of the world. It is fitted to
//! every source and our fix once, the first time there is a source, and
//! stands still from then on, closed and opened again too; `c` fits it
//! once more. `F` turns the automatic scale on: fitted at every drawing,
//! until `F` again, an arrow, `+` or `-`. The arrows move the map; `+`
//! and `-` zoom around the selected source, or around us, and once the
//! arrows have moved it around its middle. No state of the sources is
//! its own: each screen hands it its `Marker`s.

use std::sync::{Mutex, MutexGuard};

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

/// A map that will stand still shows at least this much across around
/// what flies: an airliner alone would leave the closest fit, 2 km, in
/// seconds.
const FLYING_ACROSS_M: f64 = 200_000.0;

/// Which part of the world a map shows, and what holds it there.
#[derive(Debug, Clone, Default)]
pub struct Spot {
    /// The view last drawn, which the keys move from.
    view: Option<View>,
    /// It stands still; otherwise the next drawing fits it.
    held: bool,
    /// The arrows moved it: `+` and `-` are around its middle.
    moved: bool,
}

#[derive(Debug, Default)]
pub struct MapView {
    /// The map is shown in place of the list.
    pub shown: bool,
    /// The automatic scale: fitted at every drawing.
    auto: bool,
    spot: Mutex<Spot>,
    cache: LandCache,
}

impl Clone for MapView {
    fn clone(&self) -> Self {
        MapView {
            shown: self.shown,
            auto: self.auto,
            spot: Mutex::new(self.spot().clone()),
            cache: LandCache::default(),
        }
    }
}

impl MapView {
    fn spot(&self) -> MutexGuard<'_, Spot> {
        self.spot
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// `v`: the map or the list; the map is where it was left.
    pub fn toggle(&mut self) {
        self.shown = !self.shown;
    }

    /// `c`: every source in sight again, once.
    pub fn fit_again(&mut self) {
        *self.spot() = Spot::default();
    }

    /// `F`: the automatic scale, or the map still where it is now.
    pub fn toggle_auto(&mut self) {
        self.auto = !self.auto;
        self.spot().moved = false;
    }

    pub fn auto(&self) -> bool {
        self.auto
    }

    /// `+`, among these markers and with our fix `here`.
    pub fn zoom_in(&mut self, markers: &[Marker], here: Option<Place>) {
        self.zoom(STEP, markers, here);
    }

    pub fn zoom_out(&mut self, markers: &[Marker], here: Option<Place>) {
        self.zoom(1.0 / STEP, markers, here);
    }

    /// Around the selected marker, else `here`, else the middle; around
    /// the middle once the arrows have moved the map.
    fn zoom(&mut self, times: f64, markers: &[Marker], here: Option<Place>) {
        let selected = markers.iter().find(|marker| marker.selected);
        let around = selected.map(|marker| marker.place).or(here);
        self.put(|view, moved| {
            let around = around.filter(|_| !*moved).unwrap_or(view.center);
            view.zoomed(times, around)
        });
    }

    /// The arrows: the map moved by shares of its width and height
    /// (right and down above 0) from where it was last drawn.
    pub fn pan(&mut self, across: f64, down: f64) {
        self.put(|view, moved| {
            *moved = true;
            view.moved(across * view.width as f64, down * view.height as f64)
        });
    }

    /// Puts the map somewhere else by hand, where it stands still: the
    /// automatic scale is off. Nothing drawn yet is nothing to move.
    fn put(&mut self, change: impl FnOnce(View, &mut bool) -> View) {
        let mut spot = self.spot();
        let Some(view) = spot.view else { return };
        spot.view = Some(change(view, &mut spot.moved));
        spot.held = true;
        drop(spot);
        self.auto = false;
    }

    /// Shows another spot from now on; the one it showed until now.
    pub fn swap_spot(&mut self, other: Spot) -> Spot {
        std::mem::replace(&mut *self.spot(), other)
    }

    pub(crate) fn cache(&self) -> &LandCache {
        &self.cache
    }

    /// The part of the world shown in `width` × `height` pixels: where
    /// it stands; else, and always with the automatic scale, every
    /// marker and `here` fitted — which holds it from then on, if there
    /// is a marker: our fix alone does not. None with nothing to show
    /// and no place to stand.
    pub fn view(
        &self,
        markers: &[Marker],
        here: Option<Place>,
        width: usize,
        height: usize,
    ) -> Option<View> {
        let mut spot = self.spot();
        let still = spot.view.filter(|_| spot.held && !self.auto);
        spot.view = match still {
            Some(view) => Some(
                View {
                    width,
                    height,
                    ..view
                }
                .zoomed(1.0, view.center),
            ),
            None => {
                let places: Vec<Place> = (markers.iter().map(|marker| marker.place))
                    .chain(here)
                    .collect();
                spot.held = !markers.is_empty();
                let flies = |marker: &Marker| matches!(marker.kind, Kind::Aircraft | Kind::Balloon);
                let least = if !self.auto && markers.iter().any(flies) {
                    FLYING_ACROSS_M / width.max(1) as f64
                } else {
                    0.0
                };
                View::fit(&places, width, height).map(|fit| View {
                    metres_per_pixel: fit.metres_per_pixel.max(least),
                    ..fit
                })
            }
        };
        spot.view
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

    fn at(latitude: f64, longitude: f64) -> Place {
        Place {
            latitude,
            longitude,
        }
    }

    fn fit(places: &[Place]) -> Option<View> {
        View::fit(places, 100, 50)
    }

    const TWO: [(f64, f64); 2] = [(32.0, 34.0), (33.0, 35.0)];

    /// Two sources, the first moved by `north` degrees.
    fn two(north: f64) -> [Marker; 2] {
        [
            marker(TWO[0].0 + north, TWO[0].1, false),
            marker(TWO[1].0, TWO[1].1, false),
        ]
    }

    fn view(map: &MapView, markers: &[Marker]) -> View {
        map.view(markers, None, 100, 50).unwrap()
    }

    #[test]
    fn the_map_is_fitted_once_and_stands_still_as_the_sources_move() {
        let mut map = MapView::default();
        assert_eq!(map.view(&[], None, 100, 50), None);
        let fitted = view(&map, &two(0.0));
        assert_eq!(fitted.center, at(32.5, 34.5));
        assert_eq!(view(&map, &two(-9.0)), fitted);
        // Closed and opened again, it is where it was left; so it is
        // with every source gone.
        map.toggle();
        map.toggle();
        assert_eq!(view(&map, &two(-9.0)), fitted);
        assert_eq!(view(&map, &[]), fitted);
        // Another size of the window: the same middle and scale.
        let wider = map.view(&two(0.0), None, 200, 60).unwrap();
        assert_eq!(wider.center, fitted.center);
        assert_eq!(wider.metres_per_pixel, fitted.metres_per_pixel);
        // c: every source in sight, once.
        map.fit_again();
        let again = view(&map, &two(-9.0));
        assert_eq!(Some(again), fit(&[at(23.0, 34.0), at(33.0, 35.0)]));
        assert_eq!(view(&map, &two(0.0)), again);
    }

    #[test]
    fn our_fix_alone_does_not_hold_the_map_from_the_first_source() {
        let map = MapView::default();
        let here = at(32.2, 34.3);
        assert_eq!(map.view(&[], Some(here), 100, 50), fit(&[here]));
        let with_us = fit(&[at(32.0, 34.0), at(33.0, 35.0), here]);
        assert_eq!(map.view(&two(0.0), Some(here), 100, 50), with_us);
        assert_eq!(map.view(&two(5.0), Some(here), 100, 50), with_us);
    }

    #[test]
    fn the_automatic_scale_follows_the_sources_until_it_is_off() {
        let mut map = MapView::default();
        view(&map, &two(0.0));
        map.toggle_auto();
        assert!(map.auto());
        assert_eq!(
            Some(view(&map, &two(-9.0))),
            fit(&[at(23.0, 34.0), at(33.0, 35.0)])
        );
        let last = view(&map, &two(-5.0));
        assert_eq!(Some(last), fit(&[at(27.0, 34.0), at(33.0, 35.0)]));
        // Off, it stays as it was.
        map.toggle_auto();
        assert_eq!(view(&map, &two(0.0)), last);
        // The arrows and + - turn it off too.
        map.toggle_auto();
        view(&map, &two(0.0));
        map.pan(0.1, 0.0);
        assert!(!map.auto());
        map.toggle_auto();
        view(&map, &two(0.0));
        map.zoom_in(&two(0.0), None);
        assert!(!map.auto());
    }

    #[test]
    fn zoom_is_around_the_selection_or_us_until_the_arrows_move_the_map() {
        let mut map = MapView::default();
        // Nothing drawn yet: nothing to move.
        map.pan(0.25, 0.0);
        map.zoom_in(&[], None);
        let fitted = view(&map, &two(0.0));
        let here = at(32.2, 34.3);
        map.zoom_in(&two(0.0), Some(here));
        let closer = view(&map, &two(0.0));
        assert_eq!(closer.center, here);
        assert_eq!(closer.metres_per_pixel, fitted.metres_per_pixel / 2.0);
        let mut selected = two(0.0);
        selected[0].selected = true;
        map.zoom_out(&selected, Some(here));
        let further = view(&map, &selected);
        assert_eq!(further.center, selected[0].place);
        assert_eq!(further.metres_per_pixel, fitted.metres_per_pixel);
        map.pan(0.25, 0.0);
        let put = view(&map, &selected);
        assert_eq!(put, further.moved(25.0, 0.0));
        map.zoom_in(&selected, Some(here));
        assert_eq!(view(&map, &selected).center, put.center);
    }

    #[test]
    fn a_still_map_leaves_what_flies_room_to_fly() {
        let mut map = MapView::default();
        let mut one = [marker(32.0, 34.0, false)];
        one[0].kind = Kind::Aircraft;
        let still = view(&map, &one);
        assert_eq!(still.center, one[0].place);
        assert_eq!(still.across_m().round(), 200_000.0);
        // Sources further apart than that are fitted as they are.
        map.fit_again();
        let mut far = two(-9.0);
        far[0].kind = Kind::Aircraft;
        let fitted = fit(&[far[0].place, far[1].place]);
        assert_eq!(Some(view(&map, &far)), fitted);
        // The automatic scale follows it: as close as it goes.
        map.toggle_auto();
        assert_eq!(Some(view(&map, &one)), fit(&[one[0].place]));
    }

    #[test]
    fn a_spot_taken_away_and_put_back_is_the_same_place() {
        let mut map = MapView::default();
        let fitted = view(&map, &two(0.0));
        let kept = map.swap_spot(Spot::default());
        let other = view(&map, &two(-9.0));
        assert_ne!(other, fitted);
        let its = map.swap_spot(kept);
        assert_eq!(view(&map, &two(-9.0)), fitted);
        map.swap_spot(its);
        assert_eq!(view(&map, &two(0.0)), other);
    }

    #[test]
    fn the_scale_bar_is_a_round_length() {
        assert_eq!(scale_m(1234.0), 1000.0);
        assert_eq!(scale_m(2600.0), 2000.0);
        assert_eq!(scale_m(74_000.0), 50_000.0);
        assert_eq!(scale_m(9.0), 5.0);
    }
}
