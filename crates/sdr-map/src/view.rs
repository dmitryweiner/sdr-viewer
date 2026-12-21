//! What part of the world a map shows, and where a place is on it: an
//! equirectangular projection around the centre, its pixels square — a
//! terminal's cell is one wide and two high, half blocks.

use sdr_gps::Place;

/// Metres a degree of latitude, and of longitude on the equator.
pub const METRES_PER_DEGREE: f64 = 111_195.0;

/// The least a fitted map shows across: one place alone is in a town.
pub const LEAST_ACROSS_M: f64 = 2_000.0;

/// The most a map shows across: the world.
pub const MOST_ACROSS_M: f64 = 40_000_000.0;

/// The share of a fitted map its places take, so none is on an edge.
const FILLED: f64 = 0.8;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct View {
    pub center: Place,
    pub metres_per_pixel: f64,
    pub width: usize,
    pub height: usize,
}

impl View {
    /// The view that holds every place, or None without any.
    pub fn fit(places: &[Place], width: usize, height: usize) -> Option<View> {
        let first = places.first()?;
        let (mut south, mut north) = (first.latitude, first.latitude);
        let (mut west, mut east) = (first.longitude, first.longitude);
        for place in places {
            south = south.min(place.latitude);
            north = north.max(place.latitude);
            west = west.min(place.longitude);
            east = east.max(place.longitude);
        }
        let center = Place {
            latitude: (south + north) / 2.0,
            longitude: (west + east) / 2.0,
        };
        let across = (east - west) * shrink(center.latitude) * METRES_PER_DEGREE;
        let down = (north - south) * METRES_PER_DEGREE;
        let (width_f, height_f) = (width.max(1) as f64, height.max(1) as f64);
        let metres_per_pixel = (across / (width_f * FILLED))
            .max(down / (height_f * FILLED))
            .max(LEAST_ACROSS_M / width_f);
        Some(
            View {
                center,
                metres_per_pixel,
                width,
                height,
            }
            .clamped(),
        )
    }

    /// `times` closer (more than 1) or further (less), around `around`.
    pub fn zoomed(self, times: f64, around: Place) -> View {
        View {
            center: around,
            metres_per_pixel: self.metres_per_pixel / times,
            ..self
        }
        .clamped()
    }

    fn clamped(self) -> View {
        let most = MOST_ACROSS_M / self.width.max(1) as f64;
        View {
            metres_per_pixel: self.metres_per_pixel.clamp(0.5, most),
            ..self
        }
    }

    /// Where a place is, in pixels from the top left; a pixel's middle
    /// is at its index + 0.5.
    pub fn pixel(&self, place: Place) -> (f64, f64) {
        self.pixel_of(place.longitude, place.latitude)
    }

    pub(crate) fn pixel_of(&self, longitude: f64, latitude: f64) -> (f64, f64) {
        let per_degree = METRES_PER_DEGREE / self.metres_per_pixel;
        let x = (longitude - self.center.longitude) * shrink(self.center.latitude) * per_degree;
        let y = (self.center.latitude - latitude) * per_degree;
        (x + self.width as f64 / 2.0, y + self.height as f64 / 2.0)
    }

    /// The place at a pixel: `pixel` the other way.
    pub fn place(&self, x: f64, y: f64) -> Place {
        let per_degree = METRES_PER_DEGREE / self.metres_per_pixel;
        let longitude = (x - self.width as f64 / 2.0) / per_degree / shrink(self.center.latitude);
        let latitude = (self.height as f64 / 2.0 - y) / per_degree;
        Place {
            latitude: (self.center.latitude + latitude).clamp(-MOST_LATITUDE, MOST_LATITUDE),
            longitude: wrap(self.center.longitude + longitude),
        }
    }

    /// The same scale with its middle `x`, `y` pixels right and down.
    pub fn moved(self, x: f64, y: f64) -> View {
        View {
            center: self.place(self.width as f64 / 2.0 + x, self.height as f64 / 2.0 + y),
            ..self
        }
    }

    /// The degrees it shows: west, south, east, north.
    pub fn bounds(&self) -> (f64, f64, f64, f64) {
        let per_pixel = self.metres_per_pixel / METRES_PER_DEGREE;
        let half_down = self.height as f64 / 2.0 * per_pixel;
        let half_across = self.width as f64 / 2.0 * per_pixel / shrink(self.center.latitude);
        (
            self.center.longitude - half_across,
            self.center.latitude - half_down,
            self.center.longitude + half_across,
            self.center.latitude + half_down,
        )
    }

    /// Metres across the whole view.
    pub fn across_m(&self) -> f64 {
        self.metres_per_pixel * self.width as f64
    }
}

/// The furthest north or south a map's middle goes.
const MOST_LATITUDE: f64 = 85.0;

/// A longitude within ±180°.
fn wrap(longitude: f64) -> f64 {
    (longitude + 180.0).rem_euclid(360.0) - 180.0
}

/// How much shorter a degree of longitude is at a latitude: never
/// nothing, near a pole.
fn shrink(latitude: f64) -> f64 {
    latitude.to_radians().cos().max(0.01)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(latitude: f64, longitude: f64) -> Place {
        Place {
            latitude,
            longitude,
        }
    }

    #[test]
    fn the_centre_is_the_middle_north_is_up_east_is_right() {
        let view = View {
            center: at(0.0, 0.0),
            metres_per_pixel: METRES_PER_DEGREE / 10.0,
            width: 100,
            height: 40,
        };
        assert_eq!(view.pixel(at(0.0, 0.0)), (50.0, 20.0));
        assert_eq!(view.pixel(at(1.0, 2.0)), (70.0, 10.0));
        assert_eq!(view.bounds(), (-5.0, -2.0, 5.0, 2.0));
    }

    #[test]
    fn a_pixel_s_place_is_where_the_place_s_pixel_is_and_a_view_moves() {
        let view = View {
            center: at(40.75, -73.98),
            metres_per_pixel: 50.0,
            width: 160,
            height: 80,
        };
        let place = view.place(130.0, 12.5);
        let (x, y) = view.pixel(place);
        assert!(
            (x - 130.0).abs() < 1e-9 && (y - 12.5).abs() < 1e-9,
            "{x} {y}"
        );
        // A quarter of the view right: the middle is where the pixel 120
        // of the row was; the scale stays.
        let moved = view.moved(40.0, -20.0);
        assert_eq!(moved.center, view.place(120.0, 20.0));
        assert_eq!(moved.metres_per_pixel, 50.0);
        // Round the antimeridian, and never beyond 85° to a pole.
        let far = View {
            center: at(84.0, 179.9),
            metres_per_pixel: 10_000.0,
            width: 160,
            height: 80,
        };
        let moved = far.moved(40.0, -40.0);
        assert!(
            (-180.0..0.0).contains(&moved.center.longitude),
            "{:?}",
            moved.center
        );
        assert_eq!(moved.center.latitude, 85.0);
    }

    #[test]
    fn a_degree_of_longitude_shrinks_away_from_the_equator() {
        let view = View {
            center: at(60.0, 10.0),
            metres_per_pixel: METRES_PER_DEGREE / 10.0,
            width: 100,
            height: 40,
        };
        let (x, _) = view.pixel(at(60.0, 12.0));
        assert!((x - 60.0).abs() < 1e-9, "{x}");
    }

    #[test]
    fn a_fit_holds_every_place_away_from_the_edges() {
        let places = [at(32.0, 34.0), at(33.0, 35.0), at(32.5, 34.2)];
        let view = View::fit(&places, 160, 80).unwrap();
        assert_eq!(view.center, at(32.5, 34.5));
        for place in places {
            let (x, y) = view.pixel(place);
            assert!((16.0..=144.0).contains(&x), "{x}");
            assert!((8.0..=72.0).contains(&y), "{y}");
        }
        assert_eq!(View::fit(&[], 160, 80), None);
    }

    #[test]
    fn one_place_alone_is_shown_in_a_town_s_width_and_the_world_is_the_most() {
        let view = View::fit(&[at(10.0, 10.0)], 200, 80).unwrap();
        assert!((view.across_m() - LEAST_ACROSS_M).abs() < 1e-6);
        let far = View::fit(&[at(-80.0, -179.0), at(80.0, 179.0)], 200, 80).unwrap();
        assert!((far.across_m() - MOST_ACROSS_M).abs() < 1e-3);
        // Closer and further around another place.
        let closer = view.zoomed(2.0, at(11.0, 11.0));
        assert_eq!(closer.center, at(11.0, 11.0));
        assert!((closer.across_m() - LEAST_ACROSS_M / 2.0).abs() < 1e-6);
    }
}
