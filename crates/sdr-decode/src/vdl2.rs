//! VDL Mode 2: the digital link airliners go over to from ACARS's old
//! channels, 31.5 kbit/s on 136.650 to 136.975 MHz, read by dumpvdl2
//! (github.com/szpajder/dumpvdl2). While the band holds those channels
//! the bridge narrows it to 600 kS/s around them and resamples it to 420
//! (`Resampler`), as dumpvdl2 takes multiples of 105 kS/s alone, and
//! writes it to its standard input as 16-bit samples; dumpvdl2 writes a
//! line of JSON a frame. Told are those that say something (`parse`): an
//! ACARS message, a controller's or a pilot's, an aircraft coming to a
//! station or leaving it, a ground station's own. A frame has no place in
//! the samples: it is of when it came.

use sdr_dsp::resample::Resampler;
use serde_json::{Map, Number, Value};

use crate::acars::{self, Parts};
use crate::bridge::Decoder;
use crate::{Message, rtl433};

/// The program, found on the `PATH`.
pub const PROGRAM: &str = "dumpvdl2";

/// The model its messages are of.
pub const MODEL: &str = "VDL2";

/// The channels, hertz: 136.975 MHz is the world's, where every aircraft
/// begins; the others Europe's and North America's.
pub const CHANNELS: [f64; 10] = [
    136.650e6, 136.700e6, 136.725e6, 136.750e6, 136.775e6, 136.800e6, 136.825e6, 136.850e6,
    136.875e6, 136.975e6,
];

/// Their middle, and how far from it the band is needed: the outermost
/// channel's edge.
pub const CENTER_HZ: f64 = 136.8125e6;
const REACH_HZ: f64 = 175e3;

/// The share of the band either side of its middle heard well.
const HEARD: f64 = 0.4;

/// What the band is narrowed to, and what of that dumpvdl2 is given: four
/// times its 105 kS/s.
const NARROWED: u32 = 600_000;
const UP: usize = 7;
const DOWN: usize = 10;
pub const RATE: u32 = 420_000;
const OVERSAMPLE: u32 = RATE / 105_000;

/// Whether a band holds the channels at a multiple of 600 kS/s.
pub fn hears(center_hz: f64, rate: u32) -> bool {
    rate >= NARROWED
        && rate.is_multiple_of(NARROWED)
        && (CENTER_HZ - center_hz).abs() + REACH_HZ <= HEARD * f64::from(rate)
}

/// How many of the band's samples make one of the narrowed.
pub fn decimation(rate: u32) -> usize {
    (rate / NARROWED) as usize
}

/// From the narrowed band to dumpvdl2's rate.
pub fn resampler() -> Resampler {
    Resampler::new(UP, DOWN, REACH_HZ / f64::from(NARROWED))
}

/// Its arguments: 16-bit pairs from its standard input, JSON to its
/// standard output, every channel.
pub fn args() -> Vec<String> {
    let options = [
        "--iq-file",
        "-",
        "--sample-format",
        "S16_LE",
        "--oversample",
        &OVERSAMPLE.to_string(),
        "--centerfreq",
        &format!("{CENTER_HZ:.0}"),
        "--output",
        "decoded:json:file:path=-",
    ]
    .map(String::from);
    (options.into_iter())
        .chain(CHANNELS.map(|hz| format!("{hz:.0}")))
        .collect()
}

/// The first value named `name` in `value`, however deep: an object's
/// own, or that of a parameter told as its name and its value apart.
fn find<'a>(value: &'a Value, name: &str) -> Option<&'a Value> {
    match value {
        Value::Object(fields) => {
            if fields.get("name").and_then(Value::as_str) == Some(name) {
                return fields.get("value");
            }
            (fields.get(name)).or_else(|| fields.values().find_map(|value| find(value, name)))
        }
        Value::Array(items) => items.iter().find_map(|value| find(value, name)),
        _ => None,
    }
}

/// What the elements of a controller's or a pilot's message are called
/// ("CLIMB TO [level]"), in their order.
fn elements(value: &Value, found: &mut Vec<String>) {
    match value {
        Value::Object(fields) => {
            if let Some(label) = fields.get("choice_label").and_then(Value::as_str)
                && !label.is_empty()
            {
                found.push(label.to_string());
            }
            fields.values().for_each(|value| elements(value, found));
        }
        Value::Array(items) => items.iter().for_each(|value| elements(value, found)),
        _ => {}
    }
}

/// The fields of a link message: what it is, the airport the aircraft
/// goes to or the station is at, and where the aircraft is.
fn link(xid: &Value) -> Vec<(&'static str, Value)> {
    let text = |name: &str| {
        let text = find(xid, name)?.as_str()?.trim();
        (!text.is_empty()).then(|| Value::from(text))
    };
    let place = find(xid, "ac_location");
    let number = |name: &str| find(place?, name)?.as_f64();
    let degrees = |name: &str| {
        let rounded = (number(name)? * 1e5).round() / 1e5;
        Number::from_f64(rounded).map(Value::Number)
    };
    let all = [
        (
            "altitude_ft",
            number("alt").map(|feet| Value::from(feet as i64)),
        ),
        ("link", text("type_descr")),
        ("destination", text("dst_airport")),
        (
            "airport",
            text("airport_coverage").or_else(|| text("nearest_airport_id")),
        ),
        ("latitude", degrees("lat")),
        ("longitude", degrees("lon")),
    ];
    all.into_iter()
        .filter_map(|(name, value)| Some((name, value?)))
        .collect()
}

/// The message of a line dumpvdl2 wrote: of the aircraft it is from or to,
/// by its address, or of the ground station that calls all. None of a
/// line that is no frame, and of a frame that says no more than that the
/// link is up.
pub fn parse(line: &str) -> Option<Message> {
    let line: Value = serde_json::from_str(line.trim()).ok()?;
    let frame = line.get("vdl2")?;
    let avlc = frame.get("avlc")?;
    let station = |end: &str| {
        let end = avlc.get(end)?;
        Some((end.get("addr")?.as_str()?, end.get("type")?.as_str()?))
    };
    let ((from, sender), (to, receiver)) = (station("src")?, station("dst")?);
    let ground = sender != "Aircraft";
    let id = match (ground, receiver) {
        (false, _) => from,
        (true, "Aircraft") => to,
        (true, _) => from,
    };
    let mut tail = None;
    let mut told = if let Some(message) = avlc.get("acars") {
        let text = |name: &str| message.get(name).and_then(Value::as_str);
        tail = text("reg").and_then(acars::registration);
        acars::told(Parts {
            flight: text("flight"),
            label: text("label"),
            block: text("blk_id"),
            text: text("msg_text"),
            read: Some(message),
        })
    } else if let Some(message) = find(avlc, "cpdlc") {
        let mut said = Vec::new();
        elements(message, &mut said);
        vec![("message", Value::from(said.join("; ")))]
    } else {
        link(avlc.get("xid")?)
    };
    told.retain(|(_, value)| value.as_str() != Some(""));
    if told.is_empty() {
        return None;
    }
    if ground && !told.iter().any(|(name, _)| *name == "from") {
        told.push(("from", Value::from("ground")));
    }
    let mut said = Map::new();
    said.insert("model".into(), Value::from(MODEL));
    said.insert("id".into(), Value::from(id.to_lowercase()));
    if let Some(tail) = tail {
        said.insert("tail".into(), Value::from(tail));
    }
    for (name, value) in told {
        said.insert(name.into(), value);
    }
    let number = |name: &str| frame.get(name).and_then(Value::as_f64);
    if let Some(hz) = number("freq") {
        said.insert("freq".into(), Value::from(hz / 1e6));
    }
    let tenths = |value: f64| Value::from((value * 10.0).round() / 10.0);
    if let (Some(level), Some(noise)) = (number("sig_level"), number("noise_level")) {
        said.insert("rssi".into(), tenths(level));
        said.insert("snr".into(), tenths(level - noise));
    }
    rtl433::parse(&Value::Object(said).to_string()).map(|(_, message)| Message {
        decoder: Decoder::Vdl2,
        ..message
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fields(message: &Message) -> Vec<(&str, &str)> {
        (message.fields.iter())
            .map(|(name, value)| (name.as_str(), value.as_str()))
            .collect()
    }

    /// A frame between an aircraft and a ground station.
    fn frame(from: (&str, &str), to: (&str, &str), said: &str) -> String {
        format!(
            r#"{{"vdl2":{{"app":{{"name":"dumpvdl2","ver":"2.7.0"}},"freq":136975000,"idx":0,"sig_level":-40.189476,"noise_level":-55.005421,"avlc":{{"src":{{"addr":"{}","type":"{}","status":"Airborne"}},"dst":{{"addr":"{}","type":"{}"}},"cr":"Command","frame_type":"I"{said}}}}}}}"#,
            from.0, from.1, to.0, to.1
        )
    }

    const AIRCRAFT: (&str, &str) = ("738DE0", "Aircraft");
    const GROUND: (&str, &str) = ("104DE0", "Ground station");

    #[test]
    fn a_band_with_the_channels_is_heard_at_a_rate_that_gives_dumpvdl2_s() {
        assert!(hears(CENTER_HZ + 300e3, 2_400_000));
        assert!(hears(136.1e6, 2_400_000));
        assert!(!hears(135.9e6, 2_400_000));
        assert!(!hears(CENTER_HZ, 2_048_000));
        assert_eq!(decimation(2_400_000), 4);
        assert_eq!(NARROWED as usize * UP / DOWN, RATE as usize);
        for hz in CHANNELS {
            assert!((hz - CENTER_HZ).abs() + 12.5e3 <= REACH_HZ);
        }
        let args = args().join(" ");
        assert!(args.starts_with("--iq-file - --sample-format S16_LE --oversample 4 "));
        assert!(args.contains(" --centerfreq 136812500 "));
        assert!(args.ends_with(" 136875000 136975000"));
    }

    #[test]
    fn an_aircraft_s_acars_is_of_its_address_with_its_registration() {
        // As dumpvdl2 2.7.0 wrote it of the generator's aircraft.
        let said = r#","acars":{"err":false,"crc_ok":true,"more":false,"reassembly":"skipped","reg":".N738DE","mode":"2","label":"5Z","blk_id":"1","ack":"!","flight":"ZZ0001","msg_num":"M02","msg_num_seq":"A","msg_text":"GATE 7\r\nPLEASE"}"#;
        let message = parse(&frame(AIRCRAFT, GROUND, said)).unwrap();
        assert_eq!(message.decoder, Decoder::Vdl2);
        assert_eq!(message.device.model, "VDL2");
        assert_eq!(message.device.id.as_deref(), Some("738de0"));
        assert_eq!(message.freq_hz, Some(136.975e6));
        assert_eq!((message.rssi_db, message.snr_db), (Some(-40.2), Some(14.8)));
        assert_eq!(
            fields(&message),
            [
                ("tail", "N738DE"),
                ("flight", "ZZ0001"),
                ("message", "GATE 7 PLEASE"),
                ("label", "5Z"),
            ]
        );
        // To it, it is of the aircraft too.
        let said = said.replace(r#""blk_id":"1""#, r#""blk_id":"C""#);
        let message = parse(&frame(GROUND, AIRCRAFT, &said)).unwrap();
        assert_eq!(message.device.id.as_deref(), Some("738de0"));
        assert!(fields(&message).contains(&("from", "ground")));
    }

    #[test]
    fn an_aircraft_coming_to_a_station_tells_where_it_is_and_goes() {
        let said = r#","xid":{"err":false,"type":"XID_CMD_LE","type_descr":"Link Establishment","vdl_params":[{"name":"dst_airport","value":"KJFK"},{"name":"ac_location","value":{"loc":{"lat":40.8,"lon":-73.9},"alt":12000}}]}"#;
        let message = parse(&frame(AIRCRAFT, GROUND, said)).unwrap();
        assert_eq!(
            fields(&message),
            [
                ("altitude_ft", "12000"),
                ("link", "Link Establishment"),
                ("destination", "KJFK"),
                ("latitude", "40.8"),
                ("longitude", "-73.9"),
            ]
        );
    }

    #[test]
    fn a_ground_station_calling_all_is_a_row_of_its_own() {
        let said = r#","xid":{"err":false,"type":"GSIF","type_descr":"Ground Station Information Frame","vdl_params":[{"name":"airport_coverage","value":"KJFKKLGA"}]}"#;
        let message = parse(&frame(GROUND, ("FFFFFF", "All stations"), said)).unwrap();
        assert_eq!(message.device.id.as_deref(), Some("104de0"));
        assert_eq!(
            fields(&message),
            [
                ("link", "Ground Station Information Frame"),
                ("airport", "KJFKKLGA"),
                ("from", "ground"),
            ]
        );
    }

    #[test]
    fn a_controller_s_message_is_told_by_its_elements() {
        let said = r#","x25":{"clnp":{"cotp":{"cpdlc":{"err":false,"atc_uplink_message":{"msg_data":{"msg_elements":[{"msg_element":{"choice_label":"CLIMB TO [level]","choice":"uM20Level","data":{"level":{"choice_label":"Flight level"}}}},{"msg_element":{"choice_label":"REPORT LEAVING [level]"}}]}}}}}}"#;
        let message = parse(&frame(GROUND, AIRCRAFT, said)).unwrap();
        assert_eq!(
            fields(&message),
            [
                (
                    "message",
                    "CLIMB TO [level]; Flight level; REPORT LEAVING [level]"
                ),
                ("from", "ground"),
            ]
        );
    }

    #[test]
    fn a_frame_that_only_keeps_the_link_is_not_told() {
        let ready = r#","cmd":"Receive Ready","rseq":1"#;
        let data = r#","x25":{"err":false,"pkt_type":0}"#;
        let refused = r#","xid":{"err":true}"#;
        for said in [ready, data, refused] {
            assert!(parse(&frame(AIRCRAFT, GROUND, said)).is_none());
        }
        for line in ["", "{}", "dumpvdl2 2.7.0"] {
            assert!(parse(line).is_none());
        }
    }
}
