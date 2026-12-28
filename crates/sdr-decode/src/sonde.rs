//! Radiosondes: a weather balloon's RS41, read by rs41mod of
//! github.com/rs1729/RS. While the sonde's channel is in the band —
//! 405.3 MHz, or another named with `--sonde` — the bridge narrows it to
//! 48 kS/s and writes it to rs41mod's standard input as 16-bit samples;
//! rs41mod writes a line of JSON a frame, at once. A frame comes every
//! second of a flight of two hours: one of each ten is told
//! (`Frames::read`). It has no place in the samples: it is of when it
//! came.

use serde_json::{Map, Number, Value};

use crate::bridge::Decoder;
use crate::{Message, rtl433};

/// The program, found on the `PATH`.
pub const PROGRAM: &str = "rs41mod";

/// The model its messages are of.
pub const MODEL: &str = "RS41";

/// Where a sonde is heard unless another frequency is named: they fly on
/// 400.15–406 MHz, each station's on its own.
pub const FREQ_HZ: f64 = 405.3e6;

/// The rate the channel is narrowed to: rs41mod works at 48 kS/s.
pub const RATE: u32 = 48_000;

/// Room on either side of the channel's middle the band needs, and the
/// share of the band either side of its middle heard well.
const HALF_WIDTH_HZ: f64 = 15e3;
const HEARD: f64 = 0.4;

/// A frame told is followed by the one this many later.
const EVERY: u64 = 10;

/// Whether a band holds the sonde's channel at `freq_hz` at a rate the
/// channel's is a part of.
pub fn hears(center_hz: f64, rate: u32, freq_hz: f64) -> bool {
    rate >= RATE
        && rate.is_multiple_of(RATE)
        && (freq_hz - center_hz).abs() + HALF_WIDTH_HZ <= HEARD * f64::from(rate)
}

/// How many of the band's samples make one of the channel's.
pub fn decimation(rate: u32) -> usize {
    (rate / RATE) as usize
}

/// Its arguments: 16-bit pairs from its standard input, the channel in
/// their middle; its own filter, the transmitter's offset followed; what
/// the check corrects, the sensors' readings, JSON.
pub fn args() -> Vec<String> {
    let args = [
        "--IQ", "0.0", "--lpIQ", "--dc", "--ecc2", "--crc", "--ptu2", "--json", "-", "48000", "16",
    ];
    args.map(String::from).into()
}

/// rs41mod's lines as messages: the frame told last, and whose.
#[derive(Debug, Default)]
pub struct Frames {
    told: Option<(String, u64)>,
}

impl Frames {
    /// The message of a line, heard at `freq_hz`: none of a line that is
    /// no frame, nor within `EVERY` frames of the last one told of its
    /// sonde.
    pub fn read(&mut self, line: &str, freq_hz: f64) -> Option<Message> {
        let Ok(Value::Object(frame)) = serde_json::from_str::<Value>(line.trim()) else {
            return None;
        };
        let id = frame.get("id")?.as_str()?;
        let number = frame.get("frame")?.as_u64()?;
        // Frames go on by one; fewer than told is a sonde begun anew.
        let near = |last: u64| (last..last + EVERY).contains(&number);
        if (self.told.as_ref()).is_some_and(|(told, last)| told == id && near(*last)) {
            return None;
        }
        self.told = Some((id.to_string(), number));
        let rounded = |name: &str, factor: f64, places: i32| {
            let scale = 10f64.powi(places);
            let value = frame.get(name)?.as_f64()? * factor;
            Number::from_f64((value * scale).round() / scale).map(Value::Number)
        };
        // Without satellites, and of an encrypted sonde, the place is none.
        let encrypted = frame.get("encrypted").and_then(Value::as_bool) == Some(true);
        let placed = frame.get("sats").and_then(Value::as_u64) > Some(0) && !encrypted;
        let of_fix = |value: Option<Value>| value.filter(|_| placed);
        let kind = frame.get("subtype").and_then(Value::as_str);
        let told = [
            ("altitude_m", of_fix(rounded("alt", 1.0, 0))),
            ("climb_m_s", of_fix(rounded("vel_v", 1.0, 1))),
            ("drift_km_h", of_fix(rounded("vel_h", 3.6, 0))),
            ("drift_deg", of_fix(rounded("heading", 1.0, 0))),
            ("temperature_C", rounded("temp", 1.0, 1)),
            ("humidity", rounded("humidity", 1.0, 0)),
            ("pressure_hPa", rounded("pressure", 1.0, 1)),
            ("latitude", of_fix(rounded("lat", 1.0, 5))),
            ("longitude", of_fix(rounded("lon", 1.0, 5))),
            ("type", kind.filter(|kind| *kind != MODEL).map(Value::from)),
            ("battery_V", rounded("batt", 1.0, 1)),
            ("satellites", frame.get("sats").cloned()),
            ("frame", Some(Value::from(number))),
            ("encrypted", encrypted.then_some(Value::Bool(true))),
        ];
        let mut said = Map::new();
        said.insert("model".into(), Value::from(MODEL));
        said.insert("id".into(), Value::from(id));
        for (name, value) in told {
            if let Some(value) = value {
                said.insert(name.into(), value);
            }
        }
        said.insert("freq".into(), Value::from(freq_hz / 1e6));
        rtl433::parse(&Value::Object(said).to_string()).map(|(_, message)| Message {
            decoder: Decoder::Sonde,
            ..message
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// As rs41mod wrote it of a sonde heard on 2015-08-02
    /// (rs41pre_20150802.wav of github.com/rs1729/RS).
    const LINE: &str = r#"{ "type": "RS41", "frame": 3231, "id": "L1830070", "datetime": "2015-08-02T12:00:25.000Z", "lat": 46.02156, "lon": 16.35506, "alt": 14373.29968, "vel_h": 10.38366, "heading": 48.80394, "vel_v": 5.97697, "sats": 8, "bt": 65535, "batt": 2.80, "temp": -51.5, "humidity": 1.1, "subtype": "RS41-SG", "rs41_mainboard": "RSM412", "rs41_mainboard_fw": 20210, "tx_frequency": 402000, "ref_datetime": "GPS", "ref_position": "GPS" }"#;

    fn frame(number: u64) -> String {
        LINE.replace("3231", &number.to_string())
    }

    #[test]
    fn a_band_hears_the_channel_with_room_at_a_multiple_of_its_rate() {
        assert!(hears(405.6e6, 2_400_000, FREQ_HZ));
        assert!(hears(406.2e6, 2_400_000, FREQ_HZ));
        assert!(!hears(406.3e6, 2_400_000, FREQ_HZ));
        assert!(!hears(405.3e6, 2_048_000, FREQ_HZ));
        assert!(!hears(405.6e6, 2_400_000, 402e6));
        assert_eq!(decimation(2_400_000), 50);
    }

    #[test]
    fn a_frame_tells_where_the_sonde_is_and_what_it_measures() {
        let message = Frames::default().read(LINE, FREQ_HZ).unwrap();
        assert_eq!(message.decoder, Decoder::Sonde);
        assert_eq!(message.device.model, "RS41");
        assert_eq!(message.device.id.as_deref(), Some("L1830070"));
        assert_eq!(message.freq_hz, Some(405.3e6));
        assert!(!message.placed);
        let fields: Vec<(&str, &str)> = (message.fields.iter())
            .map(|(name, value)| (name.as_str(), value.as_str()))
            .collect();
        assert_eq!(
            fields,
            [
                ("altitude_m", "14373"),
                ("climb_m_s", "6"),
                ("drift_km_h", "37"),
                ("drift_deg", "49"),
                ("temperature_C", "-51.5"),
                ("humidity", "1"),
                ("latitude", "46.02156"),
                ("longitude", "16.35506"),
                ("type", "RS41-SG"),
                ("battery_V", "2.8"),
                ("satellites", "8"),
                ("frame", "3231"),
            ]
        );
    }

    #[test]
    fn one_frame_of_ten_is_told_and_another_sonde_s_at_once() {
        let mut frames = Frames::default();
        let mut told = |line: &str| {
            let message = frames.read(line, FREQ_HZ)?;
            let (_, number) = message.fields.iter().find(|(name, _)| name == "frame")?;
            number.parse::<u64>().ok()
        };
        let all: Vec<u64> = (100..125)
            .filter_map(|number| told(&frame(number)))
            .collect();
        assert_eq!(all, [100, 110, 120]);
        // The next after a gap; one begun anew; another sonde.
        assert_eq!(told(&frame(160)), Some(160));
        assert_eq!(told(&frame(3)), Some(3));
        let other = frame(4).replace("L1830070", "W4764151");
        assert_eq!(told(&other), Some(4));
        assert_eq!(told(&frame(5)), Some(5));
    }

    #[test]
    fn without_satellites_or_encrypted_no_place_is_told() {
        let lost = LINE.replace(r#""sats": 8"#, r#""sats": 0"#);
        let secret = LINE.replace(
            r#""subtype": "RS41-SG""#,
            r#""subtype": "RS41-SGM", "encrypted": true"#,
        );
        for line in [lost, secret] {
            let message = Frames::default().read(&line, FREQ_HZ).unwrap();
            for name in ["altitude_m", "latitude", "longitude", "drift_km_h"] {
                assert!(!message.fields.iter().any(|(field, _)| field == name));
            }
        }
        for line in ["", "sample_rate: 48000", "{ \"type\": \"RS41\" }"] {
            assert!(Frames::default().read(line, FREQ_HZ).is_none());
        }
    }
}
