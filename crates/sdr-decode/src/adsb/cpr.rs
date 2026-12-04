//! Compact position reporting: an aircraft tells where it is in 17 bits
//! of latitude and of longitude within a zone, in even and odd frames of
//! two sizes of zone; an even and an odd frame close in time tell the
//! zone, so the position, anywhere on the Earth.

/// Of 2^17: a CPR coordinate.
const SCALE: f64 = 131_072.0;

/// An even and an odd frame further apart than this may be of places
/// too far apart to be paired.
pub const PAIR_WITHIN_S: f64 = 10.0;

/// One half of a pair: the coordinates of an even (`odd` false) or odd
/// frame as sent.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Cpr {
    pub odd: bool,
    pub lat: u32,
    pub lon: u32,
}

/// The number of longitude zones at a latitude.
fn zones(lat: f64) -> i64 {
    if lat == 0.0 {
        return 59;
    }
    if lat.abs() == 87.0 {
        return 2;
    }
    if lat.abs() > 87.0 {
        return 1;
    }
    let a = 1.0 - (std::f64::consts::PI / 30.0).cos();
    let b = (std::f64::consts::PI / 180.0 * lat).cos().powi(2);
    (std::f64::consts::TAU / (1.0 - a / b).acos()).floor() as i64
}

/// The position, degrees north and east, of an even and an odd frame,
/// the one of `latest` the newer: none when they are of different zones
/// of longitude (the aircraft crossed one between them).
pub fn position(even: Cpr, odd: Cpr, latest_odd: bool) -> Option<(f64, f64)> {
    let (lat_e, lat_o) = (f64::from(even.lat) / SCALE, f64::from(odd.lat) / SCALE);
    let (lon_e, lon_o) = (f64::from(even.lon) / SCALE, f64::from(odd.lon) / SCALE);
    let j = (59.0 * lat_e - 60.0 * lat_o + 0.5).floor();
    let wrap = |lat: f64| if lat >= 270.0 { lat - 360.0 } else { lat };
    let lat_even = wrap(360.0 / 60.0 * (j.rem_euclid(60.0) + lat_e));
    let lat_odd = wrap(360.0 / 59.0 * (j.rem_euclid(59.0) + lat_o));
    if zones(lat_even) != zones(lat_odd) {
        return None;
    }
    let (lat, nl, own_lon) = if latest_odd {
        (lat_odd, zones(lat_odd), lon_o)
    } else {
        (lat_even, zones(lat_even), lon_e)
    };
    let ni = if latest_odd {
        (nl - 1).max(1)
    } else {
        nl.max(1)
    } as f64;
    let m = (lon_e * (nl - 1) as f64 - lon_o * nl as f64 + 0.5).floor();
    let mut lon = 360.0 / ni * (m.rem_euclid(ni) + own_lon);
    if lon >= 180.0 {
        lon -= 360.0;
    }
    Some((lat, lon))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// "The 1090 Megahertz Riddle": 8D40621D58C382D690C8AC2863A7 (even)
    /// and 8D40621D58C386435CC412692AD6 (odd).
    const EVEN: Cpr = Cpr {
        odd: false,
        lat: 93_000,
        lon: 51_372,
    };
    const ODD: Cpr = Cpr {
        odd: true,
        lat: 74_158,
        lon: 50_194,
    };

    #[test]
    fn an_even_and_an_odd_frame_tell_where_the_aircraft_is() {
        let (lat, lon) = position(EVEN, ODD, false).unwrap();
        assert!((lat - 52.257_20).abs() < 1e-5, "{lat}");
        assert!((lon - 3.919_37).abs() < 1e-5, "{lon}");
        // The odd one the newer: its own place, a few hundred metres on.
        let (lat, lon) = position(EVEN, ODD, true).unwrap();
        assert!((lat - 52.265_78).abs() < 1e-5, "{lat}");
        assert!((lon - 3.938_91).abs() < 1e-5, "{lon}");
    }

    #[test]
    fn the_zones_narrow_towards_the_poles() {
        assert_eq!(zones(0.0), 59);
        assert_eq!(zones(52.0), 36);
        // Haifa: between 31.772 and 33.540, 50.
        assert_eq!(zones(32.8), 50);
        assert_eq!(zones(87.0), 2);
        assert_eq!(zones(-88.0), 1);
    }
}
