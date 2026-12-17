//! `gpsd`'s reports, a JSON object a line, as the client tells them: a
//! TPV (time, position, velocity) is a [`Fix`], a SKY that counts the
//! satellites a [`Sky`]; the rest is not needed.

use serde_json::Value;

use crate::place::Place;

/// What the client tells.
#[derive(Debug, Clone, PartialEq)]
pub enum GpsUpdate {
    /// Connecting to `gpsd` at this address.
    Connecting(String),
    /// What the GPS last worked out.
    Fix(Fix),
    /// The satellites it used for that, and those it sees.
    Sky(Sky),
    /// The connection went, or was not made: why.
    Lost(String),
}

/// How much of where it is the GPS knows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    NoFix,
    /// Latitude and longitude.
    TwoD,
    /// And the altitude.
    ThreeD,
}

/// A TPV report.
#[derive(Debug, Clone, PartialEq)]
pub struct Fix {
    pub mode: Mode,
    /// Where, with a fix.
    pub place: Option<Place>,
    /// Metres above mean sea level, with a 3D fix.
    pub altitude_m: Option<f64>,
    /// The satellites' time of it, milliseconds since 1970 UTC: a GPS
    /// tells it before it has a fix.
    pub time_unix_ms: Option<i64>,
}

/// A SKY report that counts the satellites.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Sky {
    pub used: u32,
    pub seen: u32,
}

/// One of `gpsd`'s lines: a TPV, or a SKY that counts the satellites;
/// None for anything else.
pub fn parse(line: &str) -> Option<GpsUpdate> {
    if !line.starts_with('{') {
        return None;
    }
    let report: Value = serde_json::from_str(line).ok()?;
    let number = |name: &str| report.get(name).and_then(Value::as_f64);
    match report.get("class")?.as_str()? {
        "TPV" => {
            let mode = match report.get("mode")?.as_u64()? {
                3 => Mode::ThreeD,
                2 => Mode::TwoD,
                _ => Mode::NoFix,
            };
            let place = match (mode, number("lat"), number("lon")) {
                (Mode::NoFix, ..) | (_, None, _) | (_, _, None) => None,
                (_, Some(latitude), Some(longitude)) => Some(Place {
                    latitude,
                    longitude,
                }),
            };
            let altitude_m = (mode == Mode::ThreeD)
                .then(|| number("altMSL").or_else(|| number("alt")))
                .flatten();
            let time_unix_ms = report.get("time").and_then(Value::as_str).and_then(unix_ms);
            Some(GpsUpdate::Fix(Fix {
                mode,
                place,
                altitude_m,
                time_unix_ms,
            }))
        }
        "SKY" => {
            let count = |name| report.get(name)?.as_u64()?.try_into().ok();
            Some(GpsUpdate::Sky(Sky {
                used: count("uSat")?,
                seen: count("nSat")?,
            }))
        }
        _ => None,
    }
}

/// "2026-12-06T14:21:07.000Z" → milliseconds since 1970: `gpsd`'s times
/// are UTC, to the millisecond at most.
pub fn unix_ms(text: &str) -> Option<i64> {
    let text = text.strip_suffix('Z')?;
    let (date, time) = text.split_once('T')?;
    let mut date = date.splitn(3, '-').map(str::parse::<i64>);
    let (year, month, day) = (date.next()?.ok()?, date.next()?.ok()?, date.next()?.ok()?);
    let (whole, fraction) = time.split_once('.').unwrap_or((time, ""));
    let mut time = whole.splitn(3, ':').map(str::parse::<i64>);
    let (hour, minute, second) = (time.next()?.ok()?, time.next()?.ok()?, time.next()?.ok()?);
    if !(1..=12).contains(&month) || !(1..=31).contains(&day) || hour > 23 || minute > 59 {
        return None;
    }
    // Milliseconds of the fraction: its first three digits.
    let digits: String = fraction.chars().chain("000".chars()).take(3).collect();
    let millis: i64 = digits.parse().ok()?;
    let seconds = days_from_civil(year, month, day) * 86_400 + hour * 3_600 + minute * 60 + second;
    Some(seconds * 1_000 + millis)
}

/// Days from 1970-01-01 to a date of the proleptic Gregorian calendar
/// (Howard Hinnant's `days_from_civil`).
fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let year = if month <= 2 { year - 1 } else { year };
    let era = year.div_euclid(400);
    let of_era = year - era * 400;
    let day_of_year = (153 * ((month + 9) % 12) + 2) / 5 + day - 1;
    let day_of_era = of_era * 365 + of_era / 4 - of_era / 100 + day_of_year;
    era * 146_097 + day_of_era - 719_468
}

#[cfg(test)]
mod tests {
    use super::*;

    const NO_FIX: &str = r#"{"class":"TPV","device":"/dev/ttyS0","mode":1,"time":"2026-12-06T14:21:07.000Z","ept":0.005}"#;
    const FIX_3D: &str = r#"{"class":"TPV","device":"/dev/ttyS0","status":1,"mode":3,"time":"2026-12-06T14:23:20.000Z","leapseconds":18,"ept":0.005,"lat":32.812340000,"lon":35.012340000,"altHAE":125.6000,"altMSL":107.8000,"alt":107.8000,"epx":7.123,"epy":9.456,"epv":21.850,"track":0.0000,"speed":0.000,"climb":0.000,"eph":14.300,"sep":26.010}"#;
    const SKY: &str = r#"{"class":"SKY","device":"/dev/ttyS0","hdop":1.40,"pdop":2.20,"vdop":1.71,"nSat":11,"uSat":7,"satellites":[{"PRN":4,"el":31.0,"az":60.0,"ss":23.0,"used":true}]}"#;
    const DOPS_ALONE: &str =
        r#"{"class":"SKY","device":"/dev/ttyS0","hdop":25.50,"pdop":25.50,"vdop":25.50}"#;

    #[test]
    fn a_tpv_without_a_fix_tells_the_time_alone() {
        assert_eq!(
            parse(NO_FIX),
            Some(GpsUpdate::Fix(Fix {
                mode: Mode::NoFix,
                place: None,
                altitude_m: None,
                time_unix_ms: Some(1_796_566_867_000),
            }))
        );
    }

    #[test]
    fn a_tpv_with_a_fix_tells_where_and_how_high() {
        assert_eq!(
            parse(FIX_3D),
            Some(GpsUpdate::Fix(Fix {
                mode: Mode::ThreeD,
                place: Some(Place {
                    latitude: 32.81234,
                    longitude: 35.01234,
                }),
                altitude_m: Some(107.8),
                time_unix_ms: Some(1_796_567_000_000),
            }))
        );
        // A 2D one has no altitude; an older gpsd's is "alt".
        let flat = FIX_3D.replace(r#""mode":3"#, r#""mode":2"#);
        let Some(GpsUpdate::Fix(fix)) = parse(&flat) else {
            panic!("{flat}");
        };
        assert_eq!((fix.mode, fix.altitude_m), (Mode::TwoD, None));
        let older = FIX_3D.replace(r#""altMSL":107.8000,"#, "");
        let Some(GpsUpdate::Fix(fix)) = parse(&older) else {
            panic!("{older}");
        };
        assert_eq!(fix.altitude_m, Some(107.8));
    }

    #[test]
    fn a_tpv_tells_no_place_without_a_fix_whatever_it_holds() {
        // gpsd's modes 0 and 1: unknown, none.
        for mode in ["0", "1"] {
            let line = FIX_3D.replace(r#""mode":3"#, &format!(r#""mode":{mode}"#));
            let Some(GpsUpdate::Fix(fix)) = parse(&line) else {
                panic!("{line}");
            };
            assert_eq!(
                (fix.mode, fix.place, fix.altitude_m),
                (Mode::NoFix, None, None)
            );
        }
    }

    #[test]
    fn a_sky_counts_the_satellites_when_it_lists_them() {
        assert_eq!(parse(SKY), Some(GpsUpdate::Sky(Sky { used: 7, seen: 11 })));
        // Of the module's GSA alone, before it knows where any is.
        assert_eq!(parse(DOPS_ALONE), None);
    }

    #[test]
    fn other_reports_and_other_lines_are_left_out() {
        for line in [
            r#"{"class":"VERSION","release":"3.25","rev":"3.25","proto_major":3,"proto_minor":15}"#,
            r#"{"class":"WATCH","enable":true,"json":true}"#,
            "$GPTXT,01,01,01,ANTENNA OK*35",
            "",
            r#"{"class":"TPV"}"#,
        ] {
            assert_eq!(parse(line), None, "{line}");
        }
    }

    #[test]
    fn times_are_utc_to_the_millisecond() {
        assert_eq!(unix_ms("1970-01-01T00:00:00Z"), Some(0));
        assert_eq!(unix_ms("2026-12-06T14:21:07.000Z"), Some(1_796_566_867_000));
        assert_eq!(unix_ms("2026-12-06T14:21:07.25Z"), Some(1_796_566_867_250));
        // A leap year's last day, and the century's rule.
        assert_eq!(unix_ms("2024-12-31T23:59:59.999Z"), Some(1_735_689_599_999));
        assert_eq!(unix_ms("2000-03-01T00:00:00Z"), Some(951_868_800_000));
        for wrong in [
            "",
            "2026-12-06",
            "2026-13-06T14:21:07Z",
            "2026-12-06T14:21:07",
        ] {
            assert_eq!(unix_ms(wrong), None, "{wrong}");
        }
    }
}
