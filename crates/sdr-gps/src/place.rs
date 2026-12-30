//! A place on the Earth, and how far apart two are.

/// The Earth's mean radius.
const EARTH_M: f64 = 6_371_000.0;

/// Degrees, north and east positive.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Place {
    pub latitude: f64,
    pub longitude: f64,
}

/// Metres between two places along the Earth's surface (the haversine).
pub fn distance_m(a: Place, b: Place) -> f64 {
    let (lat_a, lat_b) = (a.latitude.to_radians(), b.latitude.to_radians());
    let half_lat = (lat_b - lat_a) / 2.0;
    let half_lon = (b.longitude - a.longitude).to_radians() / 2.0;
    let h = half_lat.sin().powi(2) + lat_a.cos() * lat_b.cos() * half_lon.sin().powi(2);
    2.0 * EARTH_M * h.sqrt().asin()
}

/// The place `metres` from `from` in the direction `course_deg` (0 north,
/// 90 east). Past the 180th meridian its longitude goes on beyond 180, so
/// that a line drawn there does not go round the world.
pub fn ahead(from: Place, course_deg: f64, metres: f64) -> Place {
    let (latitude, course) = (from.latitude.to_radians(), course_deg.to_radians());
    let arc = metres / EARTH_M;
    let sine = latitude.sin() * arc.cos() + latitude.cos() * arc.sin() * course.cos();
    let east = (course.sin() * arc.sin() * latitude.cos()).atan2(arc.cos() - latitude.sin() * sine);
    Place {
        latitude: sine.clamp(-1.0, 1.0).asin().to_degrees(),
        longitude: from.longitude + east.to_degrees(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_place_ahead_is_as_far_as_told_in_that_direction() {
        let from = Place {
            latitude: 40.75,
            longitude: -73.98,
        };
        for (course, north, east) in [
            (0.0, 1.0, 0.0),
            (90.0, 0.0, 1.0),
            (180.0, -1.0, 0.0),
            (225.0, -1.0, -1.0),
        ] {
            let to = ahead(from, course, 7_700.0);
            assert!((distance_m(from, to) - 7_700.0).abs() < 0.01, "{course}");
            let sign = |value: f64| (value * 1e3).round().clamp(-1.0, 1.0);
            let moved = (
                sign(to.latitude - from.latitude),
                sign(to.longitude - from.longitude),
            );
            assert_eq!(moved, (north, east), "{course}");
        }
        let line = Place {
            latitude: 0.0,
            longitude: 179.99,
        };
        assert!(ahead(line, 90.0, 11_119.5).longitude > 180.0);
    }

    #[test]
    fn a_degree_along_the_equator_and_along_a_meridian() {
        let at = |latitude, longitude| Place {
            latitude,
            longitude,
        };
        assert!((distance_m(at(0.0, 34.99), at(0.0, 35.99)) - 111_195.0).abs() < 1.0);
        assert!((distance_m(at(32.81, 34.99), at(32.82, 34.99)) - 1_112.0).abs() < 1.0);
        assert_eq!(distance_m(at(32.81, 34.99), at(32.81, 34.99)), 0.0);
    }
}
