//! `rtl_433`: how it is run on the samples handed to it, and what its
//! JSON lines say.

use serde_json::{Map, Value};

use crate::bridge::Decoder;
use crate::{Device, Message};

/// The program, found on the `PATH`.
pub const PROGRAM: &str = "rtl_433";

/// What a line tells besides the message's fields: when, where, who.
const NOT_FIELDS: [&str; 12] = [
    "time", "model", "channel", "id", "mod", "freq", "freq1", "freq2", "rssi", "snr", "noise",
    "protocol",
];

/// Its arguments: 16-bit samples from its standard input, of a window
/// centred on `center_hz` at `rate`, given as a file's name — its `-f`
/// is a receiver's, and with it a file decodes nothing — and every
/// message as a line of JSON with its level. For input it does not read
/// live, each message's time is its position in the samples.
///
/// Its least level for a pulse is lowered to −50 dB: by default it is
/// set for a receiver's own 8-bit samples, whose noise fills their low
/// bits, and the generator's window, far quieter, decoded nothing below
/// −25 dBFS. Over a receiver's noise, its height above the noise decides,
/// and the level costs nothing.
pub fn args(center_hz: f64, rate: f64) -> Vec<String> {
    let mhz = center_hz.round() / 1e6;
    let rate = if rate.fract() == 0.0 && rate % 1000.0 == 0.0 {
        format!("{}k", rate / 1000.0)
    } else {
        format!("{rate}sps")
    };
    let input = format!("cs16:{mhz}M:{rate}:-");
    let args = [
        "-r",
        &input,
        "-F",
        "json",
        "-M",
        "level",
        "-Y",
        "minlevel=-50",
    ];
    args.map(String::from).into()
}

/// Moves the 16-bit samples of `bytes` that hold a byte Windows' text mode
/// eats to the nearest that holds none: `rtl_433` leaves its standard
/// input in that mode there, in which 0x1A is the end of the file and a
/// 0x0D before a 0x0A is dropped. A sample moves by 1/256 of full scale
/// at most, and only those whose upper byte is one of the two do by more
/// than a step.
pub fn keep_clear_of_text_mode(bytes: &mut [u8]) {
    const EATEN: [u8; 2] = [0x0D, 0x1A];
    for sample in bytes.as_chunks_mut::<2>().0 {
        let [low, high] = *sample;
        if EATEN.contains(&high) {
            *sample = if low < 0x80 {
                [0xFF, high - 1]
            } else {
                [0x00, high + 1]
            };
        } else if EATEN.contains(&low) {
            sample[0] = low - 1;
        }
    }
}

/// A message of a line, and its position in the samples, seconds, when
/// the line has one; not a message without a model.
pub fn parse(line: &str) -> Option<(Option<f64>, Message)> {
    let Ok(Value::Object(fields)) = serde_json::from_str::<Value>(line) else {
        return None;
    };
    let model = fields.get("model")?.as_str()?.to_string();
    let position_s = fields
        .get("time")
        .and_then(Value::as_str)
        .and_then(|time| time.strip_prefix('@')?.strip_suffix('s')?.parse().ok());
    let number = |name: &str| fields.get(name).and_then(Value::as_f64);
    let freq_mhz = number("freq").or_else(|| match (number("freq1"), number("freq2")) {
        (Some(one), Some(two)) => Some((one + two) / 2.0),
        (one, _) => one,
    });
    let message = Message {
        start: std::time::Duration::ZERO,
        placed: position_s.is_some(),
        decoder: Decoder::Rtl433,
        device: Device {
            model,
            channel: fields.get("channel").map(text),
            id: fields.get("id").map(text),
        },
        fields: told(&fields),
        freq_hz: freq_mhz.map(|mhz| mhz * 1e6),
        rssi_db: number("rssi").map(|db| db as f32),
        snr_db: number("snr").map(|db| db as f32),
        json: line.to_string(),
    };
    Some((position_s, message))
}

/// The fields that are what was said, in their order.
fn told(fields: &Map<String, Value>) -> Vec<(String, String)> {
    fields
        .iter()
        .filter(|(name, _)| !NOT_FIELDS.contains(&name.as_str()))
        .map(|(name, value)| (name.clone(), text(value)))
        .collect()
}

/// A value as text: a number in its shortest form ("230" for 230.000).
fn text(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        Value::Number(number) => match number.as_f64() {
            Some(float) if !number.is_i64() && !number.is_u64() => float.to_string(),
            _ => number.to_string(),
        },
        other => other.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_sample_holds_a_byte_that_windows_text_mode_eats_and_none_moves_far() {
        for value in i16::MIN..=i16::MAX {
            let mut bytes = value.to_le_bytes();
            keep_clear_of_text_mode(&mut bytes);
            assert!(!bytes.contains(&0x0D) && !bytes.contains(&0x1A), "{value}");
            let moved = i16::from_le_bytes(bytes).abs_diff(value);
            let eaten = |byte: u8| byte == 0x0D || byte == 0x1A;
            let [low, high] = value.to_le_bytes();
            let most = match (eaten(low), eaten(high)) {
                (_, true) => 128,
                (true, false) => 1,
                (false, false) => 0,
            };
            assert!(moved <= most, "{value} moved by {moved}");
        }
    }

    /// What `rtl_433` 25.12 wrote for the generator's remote.
    const REMOTE: &str = r#"{"time" : "@0.050007s", "model" : "Generic-Remote", "id" : 42435, "cmd" : 182, "tristate" : "XXZZ1001X1ZX", "mod" : "ASK", "freq" : 433.945, "rssi" : -6.302, "snr" : 25.337, "noise" : -31.639}"#;

    /// A weather sensor, as `rtl_433` writes one.
    const TOWER: &str = r#"{"time" : "@12.262144s", "model" : "Acurite-Tower", "id" : 3821, "channel" : "A", "battery_ok" : 1, "temperature_C" : 23.400, "humidity" : 61, "mic" : "CHECKSUM", "mod" : "ASK", "freq" : 433.920, "rssi" : -0.104, "snr" : 22.100, "noise" : -22.204}"#;

    /// A tyre's pressure sensor, keyed by frequency.
    const TPMS: &str = r#"{"time" : "@1.500000s", "model" : "Schrader", "type" : "TPMS", "flags" : "0", "id" : "1F2C9A", "pressure_kPa" : 230.000, "temperature_C" : 19.000, "mic" : "CRC", "mod" : "FSK", "freq1" : 433.905, "freq2" : 433.857, "rssi" : -12.300, "snr" : 20.100, "noise" : -32.400}"#;

    fn field<'a>(message: &'a Message, key: &str) -> Option<&'a str> {
        let mut fields = message.fields.iter();
        fields
            .find(|(name, _)| name == key)
            .map(|(_, value)| value.as_str())
    }

    #[test]
    fn a_line_tells_who_sent_what_and_where_it_was_in_the_samples() {
        let (position_s, message) = parse(REMOTE).unwrap();
        assert_eq!(position_s, Some(0.050007));
        let device = Device {
            model: "Generic-Remote".into(),
            channel: None,
            id: Some("42435".into()),
        };
        assert_eq!(message.device, device);
        let fields = [("cmd", "182"), ("tristate", "XXZZ1001X1ZX")];
        let fields = fields.map(|(name, value)| (name.to_string(), value.to_string()));
        assert_eq!(message.fields, fields);
        assert_eq!(message.freq_hz, Some(433.945e6));
        assert_eq!(message.rssi_db, Some(-6.302));
        assert_eq!(message.snr_db, Some(25.337));
        assert_eq!(message.json, REMOTE);
    }

    #[test]
    fn numbers_are_written_short_and_the_fields_keep_their_order() {
        let (_, message) = parse(TOWER).unwrap();
        assert_eq!(message.device.channel.as_deref(), Some("A"));
        let names: Vec<&str> = message
            .fields
            .iter()
            .map(|(name, _)| name.as_str())
            .collect();
        assert_eq!(names, ["battery_ok", "temperature_C", "humidity", "mic"]);
        assert_eq!(field(&message, "temperature_C"), Some("23.4"));
        assert_eq!(field(&message, "humidity"), Some("61"));
        let (_, tyre) = parse(TPMS).unwrap();
        assert_eq!(field(&tyre, "pressure_kPa"), Some("230"));
    }

    #[test]
    fn a_device_keyed_by_frequency_is_heard_between_its_two() {
        let (_, message) = parse(TPMS).unwrap();
        assert_eq!(message.device.id.as_deref(), Some("1F2C9A"));
        assert_eq!(field(&message, "type"), Some("TPMS"));
        assert_eq!(field(&message, "flags"), Some("0"));
        let freq_hz = message.freq_hz.unwrap();
        assert!((freq_hz - 433.881e6).abs() < 1.0, "{freq_hz}");
    }

    #[test]
    fn what_is_not_a_message_is_nothing() {
        for line in [
            "",
            "rtl_433 version 25.12",
            "{\"time\" : \"@1s\"}",
            "[1, 2]",
            "{",
        ] {
            assert_eq!(parse(line), None, "{line}");
        }
    }

    #[test]
    fn a_time_of_the_wall_clock_is_no_position() {
        let line = REMOTE.replace("@0.050007s", "2026-12-03 17:41:03");
        let (position_s, message) = parse(&line).unwrap();
        assert_eq!(position_s, None);
        assert_eq!(message.device.model, "Generic-Remote");
    }

    #[test]
    fn it_reads_samples_of_a_window_from_its_input_at_their_rate() {
        assert_eq!(
            args(433.92e6, 300_000.0),
            [
                "-r",
                "cs16:433.92M:300k:-",
                "-F",
                "json",
                "-M",
                "level",
                "-Y",
                "minlevel=-50"
            ]
        );
        // Where the window is not on a whole kilohertz, nor the rate.
        let spec = &args(868.3005e6, 240_000.5)[1];
        assert_eq!(spec, "cs16:868.3005M:240000.5sps:-");
    }
}
