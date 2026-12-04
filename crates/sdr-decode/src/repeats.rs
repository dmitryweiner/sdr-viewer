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
}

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
        if !copy {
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
    fn a_copy_is_held_against_the_first_not_the_last_copy() {
        let mut repeats = Repeats::default();
        assert!(!repeats.is_copy(&message("1", "97", 0)));
        assert!(repeats.is_copy(&message("1", "97", 900)));
        assert!(!repeats.is_copy(&message("1", "97", 1_800)));
    }
}
