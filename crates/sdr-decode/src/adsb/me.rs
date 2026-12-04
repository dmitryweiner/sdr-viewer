//! What an extended squitter says: its 56-bit message, by its type code.

use super::cpr::Cpr;

/// What a message said.
#[derive(Debug, Clone, PartialEq)]
pub enum Report {
    /// Type 1-4: its flight's callsign.
    Identification { callsign: String },
    /// Type 9-18 (barometric altitude) and 20-22 (GNSS height): where it
    /// is, in half a pair, and how high when told.
    Position { altitude_ft: Option<i32>, cpr: Cpr },
    /// Type 19: over the ground (speed and track) or through the air
    /// (airspeed and heading), and climbing or sinking.
    Velocity {
        speed_kt: Option<f64>,
        track_deg: Option<f64>,
        airspeed_kt: Option<f64>,
        heading_deg: Option<f64>,
        vertical_rate_fpm: Option<i32>,
    },
    /// Another type: surface positions, status, intent.
    Other { tc: u8 },
}

/// `len` bits of `me` from bit `from`, the first bit 0.
fn bits(me: u64, from: u32, len: u32) -> u64 {
    (me >> (56 - from - len)) & ((1 << len) - 1)
}

/// The characters of a callsign, 6 bits each.
const CHARS: &[u8; 64] = b"#ABCDEFGHIJKLMNOPQRSTUVWXYZ##### ###############0123456789######";

pub fn report(me: u64) -> Report {
    let tc = bits(me, 0, 5) as u8;
    match tc {
        1..=4 => {
            let callsign: String = (0..8)
                .map(|at| char::from(CHARS[bits(me, 8 + 6 * at, 6) as usize]))
                .collect();
            Report::Identification {
                callsign: callsign.trim_end_matches([' ', '#']).to_string(),
            }
        }
        9..=18 | 20..=22 => {
            let cpr = Cpr {
                odd: bits(me, 21, 1) == 1,
                lat: bits(me, 22, 17) as u32,
                lon: bits(me, 39, 17) as u32,
            };
            let code = bits(me, 8, 12);
            let altitude_ft = if tc >= 20 {
                // GNSS height in metres.
                (code > 0).then(|| (code as f64 * 3.2808).round() as i32)
            } else {
                altitude(code)
            };
            Report::Position { altitude_ft, cpr }
        }
        19 => velocity(me),
        _ => Report::Other { tc },
    }
}

/// A barometric altitude's 12 bits: with its Q bit, in 25 ft from -1000;
/// without (Gillham's code, above 50 175 ft) left untold.
fn altitude(code: u64) -> Option<i32> {
    if code == 0 || code & 0x10 == 0 {
        return None;
    }
    let n = ((code & 0xFE0) >> 1) | (code & 0xF);
    Some(n as i32 * 25 - 1000)
}

fn velocity(me: u64) -> Report {
    let subtype = bits(me, 5, 3);
    let vertical = bits(me, 37, 9);
    let vertical_rate_fpm = (vertical != 0).then(|| {
        let rate = (vertical as i32 - 1) * 64;
        if bits(me, 36, 1) == 1 { -rate } else { rate }
    });
    let mut report = Report::Velocity {
        speed_kt: None,
        track_deg: None,
        airspeed_kt: None,
        heading_deg: None,
        vertical_rate_fpm,
    };
    let Report::Velocity {
        speed_kt,
        track_deg,
        airspeed_kt,
        heading_deg,
        ..
    } = &mut report
    else {
        unreachable!("made just above");
    };
    // Supersonic subtypes count in fours.
    let unit = if subtype == 2 || subtype == 4 {
        4.0
    } else {
        1.0
    };
    match subtype {
        1 | 2 => {
            let (ew, ns) = (bits(me, 14, 10), bits(me, 25, 10));
            if ew != 0 && ns != 0 {
                let sign = |bit: u32| if bits(me, bit, 1) == 1 { -1.0 } else { 1.0 };
                let east = sign(13) * (ew - 1) as f64 * unit;
                let north = sign(24) * (ns - 1) as f64 * unit;
                *speed_kt = Some(east.hypot(north));
                *track_deg = Some(east.atan2(north).to_degrees().rem_euclid(360.0));
            }
        }
        3 | 4 => {
            if bits(me, 13, 1) == 1 {
                *heading_deg = Some(bits(me, 14, 10) as f64 * 360.0 / 1024.0);
            }
            let speed = bits(me, 25, 10);
            if speed != 0 {
                *airspeed_kt = Some((speed - 1) as f64 * unit);
            }
        }
        _ => {}
    }
    report
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::adsb::frame::Frame;

    fn of(hex: &str) -> Report {
        report(Frame::from_hex(hex).unwrap().me())
    }

    #[test]
    fn an_identification_tells_the_flight() {
        let callsign = "KLM1023".to_string();
        assert_eq!(
            of("8D4840D6202CC371C32CE0576098"),
            Report::Identification { callsign }
        );
    }

    #[test]
    fn a_position_tells_half_a_pair_and_the_altitude() {
        let even = Cpr {
            odd: false,
            lat: 93_000,
            lon: 51_372,
        };
        let odd = Cpr {
            odd: true,
            lat: 74_158,
            lon: 50_194,
        };
        let altitude_ft = Some(38_000);
        assert_eq!(
            of("8D40621D58C382D690C8AC2863A7"),
            Report::Position {
                altitude_ft,
                cpr: even
            }
        );
        assert_eq!(
            of("8D40621D58C386435CC412692AD6"),
            Report::Position {
                altitude_ft,
                cpr: odd
            }
        );
    }

    #[test]
    fn a_velocity_over_the_ground_tells_speed_track_and_climb() {
        let Report::Velocity {
            speed_kt: Some(speed),
            track_deg: Some(track),
            vertical_rate_fpm,
            ..
        } = of("8D485020994409940838175B284F")
        else {
            panic!("not a velocity over the ground");
        };
        assert!((speed - 159.20).abs() < 0.01, "{speed}");
        assert!((track - 182.88).abs() < 0.01, "{track}");
        assert_eq!(vertical_rate_fpm, Some(-832));
    }

    #[test]
    fn a_velocity_through_the_air_tells_airspeed_and_heading() {
        let Report::Velocity {
            airspeed_kt: Some(airspeed),
            heading_deg: Some(heading),
            vertical_rate_fpm,
            ..
        } = of("8DA05F219B06B6AF189400CBC33F")
        else {
            panic!("not a velocity through the air");
        };
        assert_eq!(airspeed, 375.0);
        assert!((heading - 243.98).abs() < 0.01, "{heading}");
        assert_eq!(vertical_rate_fpm, Some(-2304));
    }
}
