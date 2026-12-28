//! ACARS: the short messages airliners and their companies exchange on
//! the airband, 2400 baud in the sound of an AM carrier, read by acarsdec
//! (github.com/f00b4r0/acarsdec). While the band holds the channel the
//! whole world uses, 131.550 MHz, acarsdec is given the whole band on its
//! standard input as 16-bit samples, and hears every channel known of
//! those the band holds at once; it writes a line of JSON a message, as it
//! ends. A message has no place in the samples: it is of when it came.

use std::time::Duration;

use serde_json::{Map, Number, Value};

use crate::bridge::Decoder;
use crate::{Message, rtl433};

/// The program, found on the `PATH`.
pub const PROGRAM: &str = "acarsdec";

/// The model its messages are of.
pub const MODEL: &str = "ACARS";

/// The channels, hertz: 131.550 MHz the world's, 131.525, 131.725, 131.825
/// and 131.850 Europe's too, 131.450 Japan's, 130.025, 130.425, 130.450
/// and 131.125 North America's too, 131.475 a company's.
pub const CHANNELS: [f64; 11] = [
    130.025e6, 130.425e6, 130.450e6, 131.125e6, 131.450e6, 131.475e6, 131.525e6, 131.550e6,
    131.725e6, 131.825e6, 131.850e6,
];

/// The channel that makes a band ACARS's.
const PRIMARY_HZ: f64 = 131.550e6;

/// A centre whose band at 2.4 MS/s holds them all, on none of them.
pub const CENTER_HZ: f64 = 130.94e6;

/// The rate acarsdec works at: it takes a multiple of it best.
const RATE: u32 = 12_000;

/// Room on either side of a channel's middle the band needs, and the
/// share of the band either side of its middle heard well.
const HALF_WIDTH_HZ: f64 = 5e3;
const HEARD: f64 = 0.4;

fn holds(center_hz: f64, rate: u32, freq_hz: f64) -> bool {
    (freq_hz - center_hz).abs() + HALF_WIDTH_HZ <= HEARD * f64::from(rate)
}

/// Whether a band holds the world's channel, at a rate acarsdec takes.
pub fn hears(center_hz: f64, rate: u32) -> bool {
    rate.is_multiple_of(RATE) && holds(center_hz, rate, PRIMARY_HZ)
}

/// Its arguments for a band: no name for the station — it would tell the
/// machine's — JSON to its standard output, 16-bit pairs from its
/// standard input, and the channels the band holds.
pub fn args(center_hz: f64, rate: u32) -> Vec<String> {
    let mhz = |hz: f64| format!("{:.6}", hz / 1e6);
    let input = format!("file=/dev/stdin,sr={rate},format=S16");
    let options = ["-i", "", "--output", "json:file", "-c", &mhz(center_hz)];
    let channels = CHANNELS.iter().filter(|&&hz| holds(center_hz, rate, hz));
    (options.into_iter().map(String::from))
        .chain(["--iqfile".into(), input])
        .chain(channels.map(|&hz| mhz(hz)))
        .collect()
}

/// The parts of an ACARS message, as acarsdec and dumpvdl2 both tell them.
#[derive(Debug, Default, Clone, Copy)]
pub struct Parts<'a> {
    pub flight: Option<&'a str>,
    pub label: Option<&'a str>,
    /// A digit in an aircraft's block, a letter in the ground's.
    pub block: Option<&'a str>,
    pub text: Option<&'a str>,
    /// What libacars read of the text, where a position may be.
    pub read: Option<&'a Value>,
}

/// What an ACARS message says, as fields in the order they are shown:
/// the flight, the text on one line, the label, whether the ground sent
/// it, and the altitude and place an ADS-C report in it tells.
pub fn told(parts: Parts) -> Vec<(&'static str, Value)> {
    let some = |text: Option<&str>| {
        let line = text?.split_whitespace().collect::<Vec<_>>().join(" ");
        (!line.is_empty()).then(|| Value::from(line))
    };
    let ground = (parts.block)
        .and_then(|block| block.chars().next())
        .is_some_and(|block| block.is_ascii_alphabetic());
    let report = parts.read.and_then(report);
    let number = |name: &str| report?.get(name)?.as_f64();
    let degrees = |name: &str| {
        let rounded = (number(name)? * 1e5).round() / 1e5;
        Number::from_f64(rounded).map(Value::Number)
    };
    let all = [
        ("flight", some(parts.flight)),
        (
            "altitude_ft",
            number("alt").map(|feet| Value::from(feet as i64)),
        ),
        ("message", some(parts.text)),
        ("label", some(parts.label)),
        ("from", ground.then(|| Value::from("ground"))),
        ("latitude", degrees("lat")),
        ("longitude", degrees("lon")),
    ];
    all.into_iter()
        .filter_map(|(name, value)| Some((name, value?)))
        .collect()
}

/// An ADS-C report of where the aircraft is, wherever in what libacars
/// read: the object with a place, an altitude and the seconds of the hour.
fn report(value: &Value) -> Option<&Map<String, Value>> {
    match value {
        Value::Object(fields) => {
            let whole = ["lat", "lon", "alt", "ts_sec"]
                .iter()
                .all(|name| fields.contains_key(*name));
            if whole {
                return Some(fields);
            }
            fields.values().find_map(report)
        }
        Value::Array(items) => items.iter().find_map(report),
        _ => None,
    }
}

/// A registration without the dots before it.
pub fn registration(tail: &str) -> Option<&str> {
    let tail = tail.trim_start_matches('.').trim();
    (!tail.is_empty()).then_some(tail)
}

/// The message of a line acarsdec wrote: none of a line that is none, nor
/// of one that names no aircraft.
pub fn parse(line: &str) -> Option<Message> {
    let Ok(Value::Object(fields)) = serde_json::from_str::<Value>(line.trim()) else {
        return None;
    };
    let text = |name: &str| fields.get(name).and_then(Value::as_str);
    let number = |name: &str| fields.get(name).and_then(Value::as_f64);
    let tail = registration(text("tail")?)?;
    let mut said = Map::new();
    said.insert("model".into(), Value::from(MODEL));
    said.insert("id".into(), Value::from(tail));
    let parts = Parts {
        flight: text("flight"),
        label: text("label"),
        block: text("block_id"),
        text: text("text"),
        read: fields.get("libacars"),
    };
    for (name, value) in told(parts) {
        said.insert(name.into(), value);
    }
    // Where it is going, when the message is one that tells it.
    for (name, told) in [
        ("depa", "departure"),
        ("dsta", "destination"),
        ("eta", "eta"),
    ] {
        if let Some(value) = text(name).filter(|value| !value.trim().is_empty()) {
            said.insert(told.into(), Value::from(value.trim()));
        }
    }
    if let Some(freq) = number("freq").filter(|freq| *freq > 0.0) {
        said.insert("freq".into(), Value::from(freq));
    }
    if let (Some(level), Some(noise)) = (number("level"), number("noise")) {
        said.insert("rssi".into(), Value::from(level));
        said.insert(
            "snr".into(),
            Value::from(((level - noise) * 10.0).round() / 10.0),
        );
    }
    rtl433::parse(&Value::Object(said).to_string()).map(|(_, message)| Message {
        decoder: Decoder::Acars,
        ..message
    })
}

/// How long after a message another channel's copy of it may come.
pub const SETTLES: Duration = Duration::from_millis(200);

/// acarsdec's channels are filtered little: a near aircraft is read on
/// several of them at once, each a line. Of such copies the loudest is of
/// the channel it was sent on: the others are let go.
#[derive(Debug, Default)]
pub struct Loudest {
    held: Option<Message>,
}

impl Loudest {
    /// Holds `message`, or the louder of it and its copy held; a message
    /// held that it is no copy of has no more to come and is given back.
    pub fn push(&mut self, message: Message) -> Option<Message> {
        match &mut self.held {
            Some(held) if held.device == message.device && held.fields == message.fields => {
                if message.rssi_db > held.rssi_db {
                    *held = message;
                }
                None
            }
            held => held.replace(message),
        }
    }

    /// The message held, `SETTLES` after the last.
    pub fn take(&mut self) -> Option<Message> {
        self.held.take()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fields(message: &Message) -> Vec<(&str, &str)> {
        (message.fields.iter())
            .map(|(name, value)| (name.as_str(), value.as_str()))
            .collect()
    }

    #[test]
    fn a_band_with_the_world_s_channel_is_acars_and_all_it_holds_are_heard() {
        assert!(hears(CENTER_HZ, 2_400_000));
        assert!(hears(132.4e6, 2_400_000));
        assert!(!hears(132.6e6, 2_400_000));
        assert!(!hears(CENTER_HZ, 2_048_000));
        assert!(!hears(136.8e6, 2_400_000));
        let args = args(CENTER_HZ, 2_400_000);
        assert_eq!(args[..5], ["-i", "", "--output", "json:file", "-c"]);
        assert_eq!(args[5], "130.940000");
        assert_eq!(args[7], "file=/dev/stdin,sr=2400000,format=S16");
        assert_eq!(args.len(), 8 + CHANNELS.len());
        // None of them on the receiver's spike.
        let nearest = CHANNELS.iter().map(|hz| (hz - CENTER_HZ).abs());
        assert!(nearest.fold(f64::MAX, f64::min) > 100e3);
        let narrow = super::args(131.7e6, 1_200_000);
        assert_eq!(narrow[8], "131.450000");
        assert_eq!(narrow.len(), 8 + 7);
    }

    #[test]
    fn an_aircraft_s_message_is_of_its_registration() {
        // As acarsdec 4.7 wrote it of its own recording (test.wav), the
        // frequency put in.
        let line = r#"{"channel":0,"freq":131.725,"level":-9.8,"noise":-77.1,"error":0,"mode":"G","label":"H1","block_id":"3","ack":false,"tail":"F-GTAE","flight":"AF7728","msgno":"D65C","text":"00000/V206,05,124\r\n00000/V3XX","sublabel":"DF","assstat":"out of sequence","app":{"name":"acarsdec","ver":"5226ab9"}}"#;
        let message = parse(line).unwrap();
        assert_eq!(message.decoder, Decoder::Acars);
        assert_eq!(message.device.model, "ACARS");
        assert_eq!(message.device.id.as_deref(), Some("F-GTAE"));
        assert_eq!(message.freq_hz, Some(131.725e6));
        assert_eq!((message.rssi_db, message.snr_db), (Some(-9.8), Some(67.3)));
        assert!(!message.placed);
        assert_eq!(
            fields(&message),
            [
                ("flight", "AF7728"),
                ("message", "00000/V206,05,124 00000/V3XX"),
                ("label", "H1"),
            ]
        );
    }

    #[test]
    fn the_ground_s_message_says_so_and_an_empty_text_is_none() {
        let line = r#"{"channel":0,"freq":131.550,"level":-19.1,"noise":-74.6,"error":0,"mode":"x","label":"_d","block_id":"A","ack":"5","tail":".LN-DYY","text":""}"#;
        let message = parse(line).unwrap();
        assert_eq!(message.device.id.as_deref(), Some("LN-DYY"));
        assert_eq!(fields(&message), [("label", "_d"), ("from", "ground")]);
        for line in ["", "exiting ...", "{}", r#"{"tail":"...."}"#] {
            assert!(parse(line).is_none());
        }
    }

    #[test]
    fn of_a_message_read_on_several_channels_the_loudest_is_told() {
        let heard = |freq: f64, level: f64, text: &str| {
            let line = format!(
                r#"{{"freq":{freq},"level":{level},"noise":-80,"label":"H1","block_id":"1","tail":"N738DE","text":"{text}"}}"#
            );
            parse(&line).unwrap()
        };
        let mut loudest = Loudest::default();
        assert_eq!(loudest.push(heard(131.525, -44.0, "A")), None);
        assert_eq!(loudest.push(heard(131.725, -10.0, "A")), None);
        assert_eq!(loudest.push(heard(131.825, -40.0, "A")), None);
        let first = loudest.push(heard(131.550, -30.0, "B")).unwrap();
        assert_eq!(first.freq_hz, Some(131.725e6));
        let second = loudest.take().unwrap();
        assert_eq!(second.rssi_db, Some(-30.0));
        assert_eq!(loudest.take(), None);
    }

    #[test]
    fn a_report_of_where_it_is_and_its_route_are_told() {
        let line = r#"{"freq":131.550,"label":"B6","block_id":"1","tail":"N738DE","flight":"ZZ0001","text":"/X.ADS","depa":"KJFK","dsta":"EGLL","eta":"0710","libacars":{"arinc622":{"msg_type":"adsc_msg","adsc":{"tags":[{"ack":{"contract_num":1}},{"basic_report":{"lat":40.7512345,"lon":-73.98,"alt":12004,"ts_sec":130.5,"pos_accuracy_nm":0.05}}]}}}}"#;
        let message = parse(line).unwrap();
        assert_eq!(
            fields(&message),
            [
                ("flight", "ZZ0001"),
                ("altitude_ft", "12004"),
                ("message", "/X.ADS"),
                ("label", "B6"),
                ("latitude", "40.75123"),
                ("longitude", "-73.98"),
                ("departure", "KJFK"),
                ("destination", "EGLL"),
                ("eta", "0710"),
            ]
        );
    }
}
