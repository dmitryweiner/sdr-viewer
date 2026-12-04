//! A transmitter repeats what it sends — a remote its frame five times a
//! press, a sensor its reading two or three times — and `rtl_433` tells
//! each copy it decodes, often of one package, at one time. One
//! transmission is one message: a copy is let go.

use std::collections::HashMap;
use std::time::Duration;

use crate::{Device, Message};

/// A message the same as its device's last within this long of it is a
/// copy of it.
pub const WITHIN: Duration = Duration::from_secs(1);

/// What each device sent last, and when.
#[derive(Debug, Default)]
pub struct Repeats {
    last: HashMap<Device, (Vec<(String, String)>, Duration)>,
}

impl Repeats {
    /// Whether `message` is a copy of its device's last; it becomes the
    /// last when it is not.
    pub fn is_copy(&mut self, message: &Message) -> bool {
        let copy = self
            .last
            .get(&message.device)
            .is_some_and(|(fields, start)| {
                *fields == message.fields && message.start.saturating_sub(*start) < WITHIN
            });
        if !copy {
            // Those that cannot be copied any more are let go.
            self.last
                .retain(|_, (_, start)| message.start.saturating_sub(*start) < WITHIN);
            let last = (message.fields.clone(), message.start);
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

    #[test]
    fn a_copy_is_held_against_the_first_not_the_last_copy() {
        let mut repeats = Repeats::default();
        assert!(!repeats.is_copy(&message("1", "97", 0)));
        assert!(repeats.is_copy(&message("1", "97", 900)));
        assert!(!repeats.is_copy(&message("1", "97", 1_800)));
    }
}
