//! AIS: the ships' reports of 161.975 and 162.025 MHz, read by
//! AIS-catcher from a window of the band around 162 MHz that the app
//! narrows for it, as `rtl_433`'s: 16-bit pairs at 96 kS/s. Not on its
//! standard input, which it reads in blocks of 16 s of them, nor out of
//! its standard output, which a pipe holds back: the app serves the
//! samples as an rtl_tcp server (blocks of 1.4 s), and it sends each
//! message as a datagram of JSON. It tells no place in the samples: a
//! message's time is when it came.

use serde_json::{Map, Number, Value};

use crate::{Message, rtl433};

/// The program, found on the `PATH`.
pub const PROGRAM: &str = "AIS-catcher";

/// What is told when it is not installed: its project's package.
pub const MISSING: &str =
    "AIS-catcher is not installed: its .deb from github.com/jvde-github/AIS-catcher/releases";

/// The model its messages are of.
pub const MODEL: &str = "AIS";

/// The middle of its two channels, 161.975 and 162.025 MHz.
pub const CENTER_HZ: f64 = 162.0e6;

/// The rate it is handed: one of those it takes as they are.
pub const RATE: u32 = 96_000;

/// Room on either side of the middle the window needs: a channel and a
/// half.
const HALF_WIDTH_HZ: f64 = 40e3;

/// Of the rate, the band's share on either side of its centre that is
/// heard well (as `rtl_433`'s window).
const HEARD: f64 = 0.4;

/// Whether a band centred on `center_hz` and received at `rate` hears
/// AIS: both channels well inside it, and a rate a whole number of times
/// AIS-catcher's.
pub fn hears(center_hz: f64, rate: u32) -> bool {
    rate.is_multiple_of(RATE)
        && (CENTER_HZ - center_hz).abs() + HALF_WIDTH_HZ <= HEARD * f64::from(rate)
}

/// How many of the band's samples make one of AIS-catcher's.
pub fn decimation(rate: u32) -> usize {
    (rate / RATE) as usize
}

/// Its arguments: the samples from the rtl_tcp server on `samples_port`
/// of this machine, 16-bit pairs at `RATE`, none let go when they come
/// faster than the air (a file's); every message as JSON with its level
/// in a datagram to `messages_port`; nothing on the screen; and nothing
/// shared with aiscatcher.org, which a network output otherwise turns
/// on.
pub fn args(samples_port: u16, messages_port: u16) -> Vec<String> {
    let (samples, messages, rate) = (
        samples_port.to_string(),
        messages_port.to_string(),
        RATE.to_string(),
    );
    [
        "-t",
        "127.0.0.1",
        &samples,
        "PROTOCOL",
        "RTLTCP",
        "FORMAT",
        "CS16",
        "PERSIST",
        "off",
        "LOSSLESS",
        "on",
        "-s",
        &rate,
        "-o",
        "0",
        "-u",
        "127.0.0.1",
        &messages,
        "MSGFORMAT",
        "JSON_FULL",
        "-X",
        "off",
    ]
    .map(String::from)
    .into()
}

/// What an rtl_tcp server says first: "RTL0", its tuner (an R820T) and
/// the tuner's number of gains. AIS-catcher's commands after it are not
/// carried out: the band is the app's.
pub const HEADER: [u8; 12] = [b'R', b'T', b'L', b'0', 0, 0, 0, 5, 0, 0, 0, 29];

/// A message of one of its lines, when it says something shown: a name,
/// a course, a place. Its JSON is written again as `rtl_433`'s, so the
/// database keeps and reads it alike.
pub fn parse(line: &str) -> Option<Message> {
    let Ok(Value::Object(said)) = serde_json::from_str::<Value>(line) else {
        return None;
    };
    let mmsi = said.get("mmsi")?.as_u64()?;
    let number = |name: &str| said.get(name).and_then(Value::as_f64);
    let text = |name: &str| {
        let text = said
            .get(name)?
            .as_str()?
            .trim()
            .trim_end_matches('@')
            .trim();
        (!text.is_empty()).then(|| Value::from(text))
    };
    // What is not available is sent as a value of its own.
    let known = |name: &str, unknown: f64| number(name).filter(|value| *value != unknown);
    let degrees = |value: f64| {
        let rounded = (value * 1e5).round() / 1e5;
        Number::from_f64(rounded).map(Value::Number)
    };
    let tenths = |value: f64| Number::from_f64((value * 10.0).round() / 10.0).map(Value::Number);
    let mut fields = Map::new();
    let told = [
        ("shipname", text("shipname")),
        ("callsign", text("callsign")),
        ("shiptype", text("shiptype_text")),
        ("destination", text("destination")),
        ("status", text("status_text")),
        ("speed_kt", known("speed", 102.3).and_then(tenths)),
        ("course_deg", known("course", 360.0).and_then(tenths)),
        (
            "heading_deg",
            known("heading", 511.0).map(|deg| Value::from(deg as i64)),
        ),
        ("latitude", known("lat", 91.0).and_then(degrees)),
        ("longitude", known("lon", 181.0).and_then(degrees)),
    ];
    for (name, value) in told {
        if let Some(value) = value {
            fields.insert(name.into(), value);
        }
    }
    if fields.is_empty() {
        return None;
    }
    let mut line = Map::new();
    line.insert("model".into(), Value::from(MODEL));
    line.insert("id".into(), Value::from(mmsi.to_string()));
    line.extend(fields);
    let mhz = match said.get("channel").and_then(Value::as_str) {
        Some("B") => 162.025,
        _ => 161.975,
    };
    line.insert("freq".into(), Value::from(mhz));
    if let Some(power) = number("signalpower").and_then(tenths) {
        line.insert("rssi".into(), power);
    }
    rtl433::parse(&Value::Object(line).to_string()).map(|(_, message)| message)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// As AIS-catcher wrote them on the air of Haifa's port (2026-12-04).
    const POSITION: &str = r#"{"class":"AIS","device":"AIS-catcher","version":70,"driver":7,"hardware":"File (RAW)","scaled":true,"channel":"A","nmea":["!AIVDM,1,1,,A,19sE:t5032RP=IPBj<J2bTBB2@6t,0*1E"],"signalpower":-33.380764,"ppm":-2.893518,"type":1,"repeat":0,"mmsi":666192624,"status":5,"status_text":"Moored","turn_unscaled":0,"turn":0,"speed":19.4,"accuracy":true,"lon":34.998268,"lat":32.827908,"course":68.200005,"heading":137,"second":9,"maneuver":0,"power":false,"raim":true,"radio":65980,"sync_state":0,"slot_timeout":4,"slot_number":444}"#;
    const STATIC: &str = r#"{"class":"AIS","channel":"B","signalpower":-2.702176,"type":5,"mmsi":428043000,"imo":9605217,"callsign":"4XJA","shipname":"ILAN I","shiptype":52,"shiptype_text":"Tug","to_bow":14,"to_stern":16,"to_port":5,"to_starboard":5,"eta":"00-00T00:00Z","hour":0,"minute":0,"draught":0,"destination":""}"#;
    const MOORED: &str = r#"{"class":"AIS","channel":"A","signalpower":-20.320415,"type":3,"mmsi":636021575,"status":5,"status_text":"Moored","turn_unscaled":-128,"turn":-128,"speed":0,"lon":35.013367,"lat":32.817898,"course":99.599998,"heading":511,"power":false}"#;

    fn fields(message: &Message) -> Vec<(&str, &str)> {
        let fields = message.fields.iter();
        fields
            .map(|(name, value)| (name.as_str(), value.as_str()))
            .collect()
    }

    #[test]
    fn a_position_report_tells_where_and_how_a_ship_goes() {
        let ship = parse(POSITION).unwrap();
        assert_eq!(ship.device.model, "AIS");
        assert_eq!(ship.device.id.as_deref(), Some("666192624"));
        assert_eq!(
            fields(&ship),
            [
                ("status", "Moored"),
                ("speed_kt", "19.4"),
                ("course_deg", "68.2"),
                ("heading_deg", "137"),
                ("latitude", "32.82791"),
                ("longitude", "34.99827")
            ]
        );
        assert_eq!(ship.freq_hz, Some(161.975e6));
        assert_eq!(ship.rssi_db, Some(-33.4));
        // AIS-catcher tells no place in the samples.
        assert!(!ship.placed);
    }

    #[test]
    fn a_static_report_tells_its_name_and_what_it_is() {
        let tug = parse(STATIC).unwrap();
        let said = [
            ("shipname", "ILAN I"),
            ("callsign", "4XJA"),
            ("shiptype", "Tug"),
        ];
        assert_eq!(fields(&tug), said);
        assert_eq!(tug.freq_hz, Some(162.025e6));
    }

    #[test]
    fn what_is_not_available_is_not_told() {
        let moored = parse(MOORED).unwrap();
        let names: Vec<&str> = fields(&moored).into_iter().map(|(name, _)| name).collect();
        assert_eq!(
            names,
            ["status", "speed_kt", "course_deg", "latitude", "longitude"]
        );
        assert_eq!(parse(r#"{"class":"AIS","type":20,"mmsi":4280001}"#), None);
        assert_eq!(parse("AIS-catcher v0.70"), None);
    }

    #[test]
    fn the_band_hears_it_on_162_mhz_at_a_rate_of_whole_96_ks() {
        assert!(hears(162e6, 2_400_000));
        assert!(hears(162.8e6, 2_400_000));
        assert!(!hears(162.95e6, 2_400_000));
        assert!(!hears(162e6, 2_048_000));
        assert!(hears(162e6, 1_536_000));
        assert_eq!(decimation(2_400_000), 25);
    }

    #[test]
    fn it_takes_samples_as_an_rtl_tcp_client_and_sends_messages_as_datagrams() {
        let args = args(1234, 5678);
        assert_eq!(
            args.join(" "),
            "-t 127.0.0.1 1234 PROTOCOL RTLTCP FORMAT CS16 PERSIST off LOSSLESS on \
             -s 96000 -o 0 -u 127.0.0.1 5678 MSGFORMAT JSON_FULL -X off"
        );
        // "RTL0", an R820T, its 29 gains.
        assert_eq!(HEADER, [b'R', b'T', b'L', b'0', 0, 0, 0, 5, 0, 0, 0, 29]);
    }
}
