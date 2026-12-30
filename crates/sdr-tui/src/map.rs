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

use crate::trail::Leg;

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

impl Kind {
    pub fn flies(self) -> bool {
        matches!(self, Kind::Aircraft | Kind::Balloon)
    }

    /// How many minutes ahead its vector tells it: an aircraft is out of
    /// sight in five, a ship has not moved in half of one.
    fn minutes_ahead(self) -> f64 {
        if self.flies() { 0.5 } else { 5.0 }
    }
}

/// Slower than this a source stands: a ship at anchor tells a speed and a
/// course all the same.
const STANDS_KM_H: f64 = 1.0;

/// How fast a source moves, and where to.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Motion {
    km_h: f64,
    course_deg: f64,
}

impl Motion {
    /// None for a source that stands.
    pub fn new(km_h: f64, course_deg: f64) -> Option<Motion> {
        let moves = km_h.is_finite() && km_h >= STANDS_KM_H && course_deg.is_finite();
        moves.then_some(Motion { km_h, course_deg })
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Marker {
    pub place: Place,
    pub label: String,
    pub kind: Kind,
    /// Its position is recent: an old one is dimmed.
    pub fresh: bool,
    pub selected: bool,
    pub motion: Option<Motion>,
    /// Metres above the sea, of what flies.
    pub altitude_m: Option<f64>,
    /// Where it was before.
    pub trail: Vec<Leg>,
}

/// A vector is at least so many pixels: its direction shows from far out.
const LEAST_VECTOR: f64 = 3.0;

impl Marker {
    /// Its vector's end on the map, in pixels: where it will be at its
    /// speed (`Kind::minutes_ahead`). None when it stands, or was where it
    /// is told too long ago.
    pub(crate) fn heads_to(&self, view: &View) -> Option<(f64, f64)> {
        let motion = self.motion.filter(|_| self.fresh)?;
        let metres = motion.km_h / 60.0 * 1_000.0 * self.kind.minutes_ahead();
        let from = view.pixel(self.place);
        let to = view.pixel(sdr_gps::ahead(self.place, motion.course_deg, metres));
        let (across, down) = (to.0 - from.0, to.1 - from.1);
        let longer = (LEAST_VECTOR / across.hypot(down)).max(1.0);
        Some((from.0 + across * longer, from.1 + down * longer))
    }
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
    /// The user wants no trails.
    no_trails: bool,
    spot: Mutex<Spot>,
    cache: LandCache,
}

impl Clone for MapView {
    fn clone(&self) -> Self {
        MapView {
            shown: self.shown,
            auto: self.auto,
            no_trails: self.no_trails,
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

    /// `t`: where the sources were before, or no more.
    pub fn toggle_trails(&mut self) {
        self.no_trails = !self.no_trails;
    }

    pub fn trails(&self) -> bool {
        !self.no_trails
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
                let flies = |marker: &Marker| marker.kind.flies();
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
            motion: None,
            altitude_m: None,
            trail: Vec::new(),
        }
    }

    /// How far `kind`'s vector goes at `km_h`, in pixels right and down,
    /// with so many metres to a pixel.
    fn vector(kind: Kind, km_h: f64, course: f64, metres: f64) -> Option<(f64, f64)> {
        let mut one = marker(32.0, 34.0, false);
        one.kind = kind;
        one.motion = Motion::new(km_h, course);
        let view = View {
            center: one.place,
            metres_per_pixel: metres,
            width: 100,
            height: 50,
        };
        let (x, y) = one.heads_to(&view)?;
        let tenth = |value: f64| (value * 10.0).round() / 10.0 + 0.0;
        Some((tenth(x - 50.0), tenth(y - 25.0)))
    }

    #[test]
    fn a_vector_ends_where_the_source_will_be() {
        // 900 km/h is 7.5 km in half a minute.
        let east = vector(Kind::Aircraft, 900.0, 90.0, 1_000.0);
        assert_eq!(east, Some((7.5, 0.0)));
        let north = vector(Kind::Aircraft, 480.0, 0.0, 1_000.0);
        assert_eq!(north, Some((0.0, -4.0)));
        // 24 km/h is 2 km in 5 minutes.
        assert_eq!(vector(Kind::Ship, 24.0, 180.0, 100.0), Some((0.0, 20.0)));
        assert_eq!(vector(Kind::Ship, 24.0, 270.0, 200.0), Some((-10.0, 0.0)));
        // From far out: a dash in its direction.
        let far = vector(Kind::Aircraft, 900.0, 90.0, 100_000.0);
        assert_eq!(far, Some((3.0, 0.0)));
    }

    #[test]
    fn what_stands_or_was_heard_long_ago_has_no_vector() {
        assert_eq!(vector(Kind::Ship, 0.4, 90.0, 100.0), None);
        assert_eq!(vector(Kind::Ship, 0.0, 90.0, 100.0), None);
        assert_eq!(Motion::new(f64::NAN, 90.0), None);
        let mut old = marker(32.0, 34.0, false);
        old.motion = Motion::new(900.0, 90.0);
        let view = fit(&[old.place]).unwrap();
        assert!(old.heads_to(&view).is_some());
        old.fresh = false;
        assert_eq!(old.heads_to(&view), None);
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
