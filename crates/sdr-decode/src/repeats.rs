//! A transmitter repeats what it sends — a remote its frame five times a
//! press, a sensor its reading two or three times — and `rtl_433` tells
//! each copy it decodes, often of one package, at one time, some with
//! the frame's number. One transmission is one message: a copy is let go.

use std::collections::HashMap;
use std::time::Duration;

use crate::{Device, Message};

/// A message the same as its device's last within this long of it is a
/// copy of it.
pub const WITHIN: Duration = Duration::from_secs(1);

/// Fields that number a transmission's frames: no difference between
/// copies (a tyre's sensor on the air told `repeat` 9, 10, 11 and 8 of
/// one transmission).
const COUNTERS: [&str; 1] = ["repeat"];

/// What a message said, its frame's number left out.
fn said(message: &Message) -> Vec<(String, String)> {
    let fields = message.fields.iter();
    let said = fields.filter(|(name, _)| !COUNTERS.contains(&name.as_str()));
    said.cloned().collect()
}

/// What each device sent last, and when.
#[derive(Debug, Default)]
pub struct Repeats {
    last: HashMap<Device, (Vec<(String, String)>, Duration)>,
    /// The last message let through: when it began, where, and of which
    /// model.
    latest: Option<(Duration, Option<f64>, String)>,
}

/// Two decoders reading one transmission tell it as two models within
/// this long of each other and this near in frequency: one message, the
/// first's (a tyre's sensor at once Abarth-124Spider and Renault-0435R on
/// the air). Of one model they are two transmitters: aircraft's frames
/// at 1090 MHz come within a few milliseconds of each other.
const SAME_TIME: Duration = Duration::from_millis(5);
const SAME_HZ: f64 = 5_000.0;

impl Repeats {
    /// Whether `message` is a copy of its device's last; it becomes the
    /// last when it is not.
    pub fn is_copy(&mut self, message: &Message) -> bool {
        let said = said(message);
        let copy = self
            .last
            .get(&message.device)
            .is_some_and(|(fields, start)| {
                *fields == said && message.start.saturating_sub(*start) < WITHIN
            });
        let read_twice = self.latest.as_ref().is_some_and(|(start, freq_hz, model)| {
            let near = match (freq_hz, message.freq_hz) {
                (Some(a), Some(b)) => (a - b).abs() <= SAME_HZ,
                _ => false,
            };
            near && start.abs_diff(message.start) <= SAME_TIME && *model != message.device.model
        });
        if read_twice {
            return true;
        }
        if !copy {
            let model = message.device.model.clone();
            self.latest = Some((message.start, message.freq_hz, model));
            // Those that cannot be copied any more are let go.
            self.last
                .retain(|_, (_, start)| message.start.saturating_sub(*start) < WITHIN);
            let last = (said, message.start);
            self.last.insert(message.device.clone(), last);
        }
        copy
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn message(id: &str, cmd: &str, start_ms: u64) -> Message {
        Message {
            start: Duration::from_millis(start_ms),
            placed: true,
            decoder: crate::bridge::Decoder::Rtl433,
            device: Device {
                model: "Generic-Remote".into(),
                channel: None,
                id: Some(id.into()),
            },
            fields: vec![("cmd".into(), cmd.into())],
            freq_hz: None,
            rssi_db: None,
            snr_db: None,
            json: String::new(),
        }
    }

    #[test]
    fn the_same_from_the_same_device_within_a_second_is_a_copy() {
        let mut repeats = Repeats::default();
        assert!(!repeats.is_copy(&message("1", "97", 3_500)));
        assert!(repeats.is_copy(&message("1", "97", 3_500)));
        assert!(repeats.is_copy(&message("1", "97", 3_559)));
        // Another key, another device, or a second later: new.
        assert!(!repeats.is_copy(&message("1", "98", 3_600)));
        assert!(!repeats.is_copy(&message("2", "98", 3_600)));
        assert!(!repeats.is_copy(&message("1", "98", 4_600)));
    }

    /// A tyre's sensor as the air brought it (2026-12-04): its frames
    /// count themselves.
    fn tyre(repeat: &str, start_ms: u64) -> Message {
        let fields = [
            ("type", "TPMS"),
            ("state", "32"),
            ("flags", "0"),
            ("repeat", repeat),
            ("pressure_kPa", "257.125"),
            ("temperature_C", "19"),
        ];
        Message {
            fields: fields
                .iter()
                .map(|(name, value)| (name.to_string(), value.to_string()))
                .collect(),
            device: Device {
                model: "Hyundai-VDO".into(),
                channel: None,
                id: Some("85136fa3".into()),
            },
            ..message("x", "x", start_ms)
        }
    }

    #[test]
    fn frames_that_differ_only_in_their_count_are_copies() {
        let mut repeats = Repeats::default();
        assert!(!repeats.is_copy(&tyre("9", 140_564)));
        assert!(repeats.is_copy(&tyre("10", 140_670)));
        assert!(repeats.is_copy(&tyre("8", 140_919)));
        // What it said is another matter.
        let mut warmer = tyre("12", 141_000);
        warmer.fields[5].1 = "20".into();
        assert!(!repeats.is_copy(&warmer));
    }

    #[test]
    fn one_transmission_two_decoders_read_is_one_message() {
        let mut repeats = Repeats::default();
        let mut abarth = message("bc0263cd", "1", 1_000);
        abarth.device.model = "Abarth-124Spider".into();
        abarth.freq_hz = Some(433.933e6);
        let mut renault = message("bc0263", "2", 1_000);
        renault.device.model = "Renault-0435R".into();
        renault.freq_hz = Some(433.933e6);
        assert!(!repeats.is_copy(&abarth));
        assert!(repeats.is_copy(&renault));
        // Another frequency, or a little later: another transmission.
        renault.freq_hz = Some(433.9e6);
        assert!(!repeats.is_copy(&renault));
        let mut later = message("1", "3", 1_020);
        later.device.model = "Other".into();
        later.freq_hz = Some(433.9e6);
        assert!(!repeats.is_copy(&later));
        // Two aircraft's frames at once: two messages.
        let mut aircraft = message("738de0", "4", 2_000);
        aircraft.device.model = "ADS-B".into();
        aircraft.freq_hz = Some(1090e6);
        let mut another = message("4b1814", "5", 2_001);
        another.device.model = "ADS-B".into();
        another.freq_hz = Some(1090e6);
        assert!(!repeats.is_copy(&aircraft));
        assert!(!repeats.is_copy(&another));
    }

    #[test]
    fn a_copy_is_held_against_the_first_not_the_last_copy() {
        let mut repeats = Repeats::default();
        assert!(!repeats.is_copy(&message("1", "97", 0)));
        assert!(repeats.is_copy(&message("1", "97", 900)));
        assert!(!repeats.is_copy(&message("1", "97", 1_800)));
    }
}
