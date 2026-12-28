//! ADS-B: the extended squitters of Mode S that aircraft send on 1090
//! MHz — who they are, where, how high and how fast — read from the
//! whole band while the receiver is tuned there.

pub mod cpr;
pub mod demod;
pub mod frame;
pub mod me;

use std::collections::HashMap;
use std::time::Duration;

use sdr_core::Iq;
use serde_json::{Map, Number, Value};

use crate::bridge::Decoder;
use crate::{Message, rtl433};
use cpr::Cpr;
use demod::{Demodulator, Found};
use me::Report;

/// Where ADS-B is sent.
pub const FREQ_HZ: f64 = 1090e6;

/// The model its messages are of, beside `rtl_433`'s.
pub const MODEL: &str = "ADS-B";

/// An aircraft not heard for this long is forgotten: its next position
/// pairs anew.
const FORGET_S: f64 = 60.0;

/// Whether a band centred on `center_hz` and received at `rate` hears
/// ADS-B: 1090 MHz in its middle — a frame's pulses take some 2 MHz — and
/// samples of a half microsecond at least.
pub fn hears(center_hz: f64, rate: u32) -> bool {
    rate >= 2_000_000 && (FREQ_HZ - center_hz).abs() <= 0.1 * f64::from(rate)
}

/// What was heard of an aircraft: the halves of its last positions, with
/// when, and when it was last heard; seconds of the stream.
#[derive(Debug, Default)]
struct Aircraft {
    even: Option<(Cpr, f64)>,
    odd: Option<(Cpr, f64)>,
    heard: f64,
}

/// The decoder: samples in, messages out, as `rtl_433`'s are.
pub struct Adsb {
    demod: Demodulator,
    rate: f64,
    aircraft: HashMap<u32, Aircraft>,
    found: Vec<Found>,
}

impl Adsb {
    pub fn new(rate: u32) -> Self {
        Adsb {
            demod: Demodulator::new(rate),
            rate: f64::from(rate),
            aircraft: HashMap::new(),
            found: Vec::new(),
        }
    }

    /// Takes samples, the first of them the stream's number `first`;
    /// `out` gets a message for each frame that says something it shows:
    /// a callsign, a position or an altitude, a velocity.
    pub fn push(&mut self, samples: &[Iq], first: u64, out: &mut Vec<Message>) {
        self.found.clear();
        self.demod.push(samples, first, &mut self.found);
        let found = std::mem::take(&mut self.found);
        for frame in &found {
            if let Some(message) = self.message(frame) {
                out.push(message);
            }
        }
        self.found = found;
        let now = (first + samples.len() as u64) as f64 / self.rate;
        self.aircraft
            .retain(|_, aircraft| now - aircraft.heard < FORGET_S);
    }

    fn message(&mut self, found: &Found) -> Option<Message> {
        let seconds = found.sample as f64 / self.rate;
        let icao = found.frame.icao();
        let aircraft = self.aircraft.entry(icao).or_default();
        aircraft.heard = seconds;
        let mut fields = Map::new();
        let int = |value: f64| Value::from(value.round() as i64);
        match me::report(found.frame.me()) {
            Report::Identification { callsign } => {
                fields.insert("flight".into(), Value::from(callsign));
            }
            Report::Position { altitude_ft, cpr } => {
                if let Some(altitude) = altitude_ft {
                    fields.insert("altitude_ft".into(), Value::from(altitude));
                }
                let half = Some((cpr, seconds));
                let (even, odd) = if cpr.odd {
                    aircraft.odd = half;
                    (aircraft.even, half)
                } else {
                    aircraft.even = half;
                    (half, aircraft.odd)
                };
                if let (Some((even, at_even)), Some((odd, at_odd))) = (even, odd)
                    && (at_even - at_odd).abs() <= cpr::PAIR_WITHIN_S
                    && let Some((lat, lon)) = cpr::position(even, odd, cpr.odd)
                {
                    let degrees = |value: f64| {
                        let rounded = (value * 1e5).round() / 1e5;
                        Number::from_f64(rounded).map_or(Value::Null, Value::Number)
                    };
                    fields.insert("latitude".into(), degrees(lat));
                    fields.insert("longitude".into(), degrees(lon));
                }
            }
            Report::Velocity {
                speed_kt,
                track_deg,
                airspeed_kt,
                heading_deg,
                vertical_rate_fpm,
            } => {
                let told = [
                    ("speed_kt", speed_kt),
                    ("track_deg", track_deg),
                    ("airspeed_kt", airspeed_kt),
                    ("heading_deg", heading_deg),
                    ("vertical_rate_fpm", vertical_rate_fpm.map(f64::from)),
                ];
                for (name, value) in told {
                    if let Some(value) = value {
                        fields.insert(name.into(), int(value));
                    }
                }
            }
            Report::Other { .. } => {}
        }
        if fields.is_empty() {
            return None;
        }
        let db =
            |magnitude: f32| (20.0 * f64::from(magnitude.max(1e-9)).log10() * 10.0).round() / 10.0;
        let mut line = Map::new();
        line.insert("time".into(), Value::from(format!("@{seconds:.6}s")));
        line.insert("model".into(), Value::from(MODEL));
        line.insert("id".into(), Value::from(format!("{icao:06x}")));
        line.extend(fields);
        line.insert("freq".into(), Value::from(FREQ_HZ / 1e6));
        let snr = db(found.level) - db(found.noise);
        line.insert("rssi".into(), Value::from(db(found.level)));
        line.insert("snr".into(), Value::from((snr * 10.0).round() / 10.0));
        let json = Value::Object(line).to_string();
        // As rtl_433's are read, and read again from the database.
        let (_, mut message) = rtl433::parse(&json)?;
        message.start = Duration::from_secs_f64(seconds);
        message.decoder = Decoder::Adsb;
        Some(message)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use demod::tests::{FRAMES, RATE, sent};

    fn field<'a>(message: &'a Message, name: &str) -> Option<&'a str> {
        let mut fields = message.fields.iter();
        fields
            .find(|(field, _)| field == name)
            .map(|(_, value)| value.as_str())
    }

    #[test]
    fn frames_become_messages_of_their_aircraft() {
        let frames: Vec<(&str, f64)> = FRAMES
            .iter()
            .enumerate()
            .map(|(k, &hex)| (hex, 0.001 * (k + 1) as f64))
            .collect();
        let samples = sent(&frames, 0.006, 0.1, 0.004);
        let mut adsb = Adsb::new(RATE);
        let mut messages = Vec::new();
        for (at, piece) in samples.chunks(4096).enumerate() {
            adsb.push(piece, (at * 4096) as u64, &mut messages);
        }
        assert_eq!(messages.len(), 4);
        let klm = &messages[0];
        assert_eq!(klm.device.model, "ADS-B");
        assert_eq!(klm.device.id.as_deref(), Some("4840d6"));
        assert_eq!(field(klm, "flight"), Some("KLM1023"));
        assert!((klm.start.as_secs_f64() - 0.001).abs() < 1e-6);
        assert_eq!(klm.freq_hz, Some(1090e6));
        // The even half alone has no place; with the odd one it has.
        assert_eq!(field(&messages[1], "altitude_ft"), Some("38000"));
        assert_eq!(field(&messages[1], "latitude"), None);
        assert_eq!(field(&messages[2], "latitude"), Some("52.26578"));
        assert_eq!(field(&messages[2], "longitude"), Some("3.93891"));
        let velocity = &messages[3];
        let said: Vec<(&str, &str)> = velocity
            .fields
            .iter()
            .map(|(n, v)| (n.as_str(), v.as_str()))
            .collect();
        assert_eq!(
            said,
            [
                ("speed_kt", "159"),
                ("track_deg", "183"),
                ("vertical_rate_fpm", "-832")
            ]
        );
        // The noise is the piece's mean magnitude, the frames' with it.
        assert!(velocity.snr_db.unwrap() > 15.0, "{:?}", velocity.snr_db);
    }

    #[test]
    fn halves_too_far_apart_make_no_position() {
        let frames = [(FRAMES[1], 0.001), (FRAMES[2], 0.002)];
        let samples = sent(&frames, 0.003, 0.1, 0.004);
        let mut adsb = Adsb::new(RATE);
        let mut messages = Vec::new();
        adsb.push(&samples[..4000], 0, &mut messages);
        // The odd half 11 s after the even one.
        adsb.push(&samples[4000..], 11 * u64::from(RATE) + 4000, &mut messages);
        assert_eq!(messages.len(), 2);
        assert!(
            messages
                .iter()
                .all(|message| field(message, "latitude").is_none())
        );
    }

    #[test]
    fn the_generator_s_demo_aircraft_is_read_at_1090_mhz() {
        use sdr_core::Source;
        use sdr_core::generator::{Generator, GeneratorConfig};
        let mut generator = Generator::new(GeneratorConfig::demo());
        generator.tune(FREQ_HZ).unwrap();
        let mut adsb = Adsb::new(generator.info().sample_rate);
        let (mut buf, mut first, mut messages) =
            (vec![Iq::new(0.0, 0.0); 16 * 1024], 0, Vec::new());
        // Its four frames from 0.6 s on.
        while first < 2 * u64::from(RATE) {
            let n = generator.read(&mut buf).unwrap();
            adsb.push(&buf[..n], first, &mut messages);
            first += n as u64;
        }
        let said = |name: &str| {
            let mut fields = messages.iter().flat_map(|message| &message.fields);
            fields
                .find(|(field, _)| field == name)
                .map(|(_, value)| value.as_str())
        };
        assert_eq!(said("flight"), Some("DEMO1"));
        assert_eq!(said("altitude_ft"), Some("12000"));
        assert_eq!(said("speed_kt"), Some("250"));
        assert_eq!(said("track_deg"), Some("90"));
        assert_eq!(said("vertical_rate_fpm"), Some("0"));
        let lat: f64 = said("latitude").unwrap().parse().unwrap();
        let lon: f64 = said("longitude").unwrap().parse().unwrap();
        assert!(
            (lat - 40.75).abs() < 1e-3 && (lon + 73.98).abs() < 1e-3,
            "{lat} {lon}"
        );
        assert!(
            messages
                .iter()
                .all(|message| message.device.id.as_deref() == Some("738de0"))
        );
        // Its velocity first, 0.1 s into the stream.
        assert!((messages[0].start.as_secs_f64() - 0.1).abs() < 1e-5);
        // Two seconds: four frames twice, every one read.
        assert_eq!(messages.len(), 8);
    }

    /// The decoder's cost a sample, over the demo at 1090 MHz:
    /// `cargo test --release -p sdr-decode -- --ignored --nocapture bench_`
    #[test]
    #[ignore = "a measurement, not a check"]
    fn bench_adsb() {
        use sdr_core::Source;
        use sdr_core::generator::{Generator, GeneratorConfig};
        let mut generator = Generator::new(GeneratorConfig::demo());
        generator.tune(FREQ_HZ).unwrap();
        let mut buf = vec![Iq::new(0.0, 0.0); 16 * 1024];
        let pieces: Vec<Vec<Iq>> = (0..10 * RATE as usize / buf.len())
            .map(|_| {
                generator.read(&mut buf).unwrap();
                buf.clone()
            })
            .collect();
        let mut adsb = Adsb::new(RATE);
        let mut messages = Vec::new();
        let started = std::time::Instant::now();
        let mut first = 0;
        for piece in &pieces {
            adsb.push(piece, first, &mut messages);
            first += piece.len() as u64;
        }
        let per_sample = started.elapsed().as_secs_f64() / first as f64;
        println!(
            "ADS-B: {:.1} ns/sample = {:.1}% of a core at 2.4 MS/s, {} messages",
            per_sample * 1e9,
            per_sample * 2.4e6 * 100.0,
            messages.len()
        );
    }

    #[test]
    fn the_band_hears_it_when_1090_is_in_its_middle() {
        assert!(hears(1090e6, 2_400_000));
        assert!(hears(1090.2e6, 2_400_000));
        assert!(!hears(1090.3e6, 2_400_000));
        assert!(!hears(1090e6, 1_024_000));
        assert!(!hears(433.92e6, 2_400_000));
    }
}
