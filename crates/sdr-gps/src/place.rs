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

#[cfg(test)]
mod tests {
    use super::*;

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
