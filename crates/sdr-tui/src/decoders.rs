//! The decoders' state: the devices decoded, each with the
//! times of its messages of the last day on the wall clock's axis and
//! its last message; the feed of the latest messages; where the bridge
//! hears, or why it does not; the selection and the time scale. A
//! message's time is the stream's start by the wall clock plus its time
//! in the stream; earlier runs' messages come with theirs. Every
//! decoder's messages are held, and what is shown, counted and erased is
//! the current one's alone: the decoder of the band. No drawing here.

use std::collections::VecDeque;
use std::time::{SystemTime, UNIX_EPOCH};

use sdr_decode::bridge::{Decoder, DecoderUpdate};
use sdr_decode::{Device, Message, rds};
use sdr_gps::Place;

use crate::axis::TimeAxis;
use crate::gps::format_metres;
use crate::map::{Kind, MapView, Marker, Motion, Spot};
use crate::trail::Trail;

/// How far back each device's messages are kept.
pub const HISTORY_S: u64 = 24 * 3600;

/// And at most so many of them.
const MAX_TICKS: usize = 10_000;

/// The messages of a decoder the feed keeps, the newest.
pub const MAX_FEED: usize = 200;

/// A tyre's sensor joins a car of its model heard within this long of it
/// whose sensors' ids are its own but for their last `CAR_TAIL` digits:
/// a car's four or five come with ids close (413468be, …e2, …da, …c0 on
/// the air), and one passing is heard within a minute.
pub const CAR_WITHIN_S: u64 = 60;
const CAR_TAIL: usize = 3;

/// The scale the screen opens with, of `axis::SCALES`: a sensor tells
/// its reading every minute or so.
const FIRST_SCALE: usize = 2;

/// Whether a decoder hears, which and where.
#[derive(Debug, Clone, PartialEq)]
pub enum Link {
    /// `rtl_433` is not run (`--no-rtl433`), and the band is not ADS-B's.
    Off,
    /// Started; it has not said where it hears yet.
    Starting,
    Listening {
        decoder: Decoder,
        center_hz: f64,
        rate: f64,
    },
    Stopped(String),
}

/// A device and what was heard of it.
#[derive(Debug, Clone, PartialEq)]
pub struct DeviceRow {
    /// The device, or a car's first tyre's: what the row is known by.
    pub device: Device,
    /// A car's tyres' sensors, by their ids; none for another device.
    pub sensors: Vec<String>,
    /// When its messages began, Unix seconds, the oldest first.
    times: VecDeque<u64>,
    pub last: Message,
    pub last_heard: u64,
    /// What its messages said, each field as last told: an aircraft
    /// tells its callsign, its altitude and its speed in frames apart.
    pub said: Vec<(String, String)>,
    /// Where it was, of what flies and of ships.
    trail: Trail,
}

#[derive(Debug, Clone)]
pub struct DecodersView {
    pub link: Link,
    /// The band's decoder: whose devices and messages are shown.
    decoder: Decoder,
    /// Seconds of samples the bridge could not keep up with, in all.
    pub behind_s: u64,
    devices: Vec<DeviceRow>,
    /// The messages and when they began, Unix seconds, the oldest first.
    feed: VecDeque<(u64, Message)>,
    /// The stream's time zero by the wall clock, Unix seconds.
    stream_start_s: f64,
    axis: TimeAxis,
    selected: Option<Device>,
    /// The messages are kept in the database: erasing deletes them there
    /// too.
    pub kept: bool,
    /// When the user erased a decoder's devices, Unix seconds: what began
    /// before and is told only now is let go.
    erased_at: Vec<(Decoder, u64)>,
    /// Where we are, by the GPS: the distances are from here.
    here: Option<Place>,
    /// The devices on a map (`v`) in place of the list.
    pub map: MapView,
    /// Where the other decoders' maps were left.
    spots: Vec<(Decoder, Spot)>,
}

/// A device's position this recent is bright on the map: a ship under
/// way calls every few seconds, at anchor every 3 minutes.
const FRESH_S: u64 = 5 * 60;

/// An aircraft heard again after a longer silence is on another flight:
/// what it said before — its callsign, its speed — is of the last one.
const ANOTHER_FLIGHT_S: u64 = 30 * 60;

impl Default for DecodersView {
    fn default() -> Self {
        DecodersView::new(Link::Off)
    }
}

impl DecodersView {
    pub fn new(link: Link) -> Self {
        DecodersView {
            link,
            decoder: Decoder::Rtl433,
            behind_s: 0,
            devices: Vec::new(),
            feed: VecDeque::new(),
            stream_start_s: 0.0,
            axis: TimeAxis::new(FIRST_SCALE),
            selected: None,
            kept: false,
            erased_at: Vec::new(),
            here: None,
            map: MapView::default(),
            spots: Vec::new(),
        }
    }

    pub fn decoder(&self) -> Decoder {
        self.decoder
    }

    /// Shows this decoder's devices from now on, their map where it was
    /// left; another's is selected no more. Whether it is another.
    pub fn set_decoder(&mut self, decoder: Decoder) -> bool {
        let changed = self.decoder != decoder;
        if changed {
            let left = (self.spots.iter()).position(|(of, _)| *of == decoder);
            let its = left.map_or_else(Spot::default, |at| self.spots.swap_remove(at).1);
            self.spots.push((self.decoder, self.map.swap_spot(its)));
            self.decoder = decoder;
            self.selected = None;
        }
        changed
    }

    /// When the stream's time was zero by the wall clock.
    pub fn set_stream_start(&mut self, start: SystemTime) {
        let since = start.duration_since(UNIX_EPOCH).unwrap_or_default();
        self.stream_start_s = since.as_secs_f64();
    }

    pub fn on_update(&mut self, update: DecoderUpdate) {
        match update {
            DecoderUpdate::Listening {
                decoder,
                center_hz,
                rate,
            } => {
                self.link = Link::Listening {
                    decoder,
                    center_hz,
                    rate,
                };
            }
            DecoderUpdate::Off => self.link = Link::Off,
            DecoderUpdate::Behind { lost_s } => self.behind_s = lost_s,
            DecoderUpdate::Stopped(why) => self.link = Link::Stopped(why),
            DecoderUpdate::Message(message) => self.on_message(message),
        }
    }

    /// Takes in messages of earlier runs, each with when it began, in any
    /// order: what a device said is what it said last.
    pub fn load_history(&mut self, history: impl IntoIterator<Item = (SystemTime, Message)>) {
        let mut history: Vec<_> = history.into_iter().collect();
        history.sort_by_key(|(start, _)| *start);
        for (start, message) in history {
            let at = start.duration_since(UNIX_EPOCH).unwrap_or_default();
            self.add(at.as_secs(), message);
        }
    }

    fn on_message(&mut self, message: Message) {
        let at = (self.stream_start_s + message.start.as_secs_f64()) as u64;
        self.add(at, message);
    }

    /// Forgets every device and message of the current decoder: `X`
    /// twice. Returns how many devices went.
    pub fn erase(&mut self) -> usize {
        let gone = self.known();
        let (decoder, now) = (self.decoder, self.now());
        self.devices.retain(|row| row.decoder() != decoder);
        self.feed.retain(|(_, message)| message.decoder != decoder);
        self.selected = None;
        self.erased_at.retain(|(erased, _)| *erased != decoder);
        self.erased_at.push((decoder, now));
        gone
    }

    /// `message`, which began at `at`, Unix seconds.
    fn add(&mut self, at: u64, message: Message) {
        let decoder = message.decoder;
        if (self.erased_at.iter()).any(|&(erased, moment)| erased == decoder && at < moment) {
            return;
        }
        let index = self.row_of(at, &message);
        let row = &mut self.devices[index];
        // In the order they began, whatever order they came in.
        let place = row.times.partition_point(|&time| time <= at);
        row.times.insert(place, at);
        let newest = row.times.back().copied().unwrap_or(at);
        while row.times.len() > MAX_TICKS
            || row.times.front().is_some_and(|&t| t + HISTORY_S < newest)
        {
            row.times.pop_front();
        }
        if let Some(place) = place_of(&message.fields) {
            let altitude_m = altitude_of(&message.fields);
            row.trail.add(kind_of(decoder), at, place, altitude_m);
        }
        if at >= row.last_heard {
            if kind_of(decoder).flies() && at - row.last_heard > ANOTHER_FLIGHT_S {
                row.said.clear();
            }
            row.last = message.clone();
            row.last_heard = at;
            for (name, value) in &message.fields {
                match row.said.iter_mut().find(|(told, _)| told == name) {
                    Some((_, kept)) => kept.clone_from(value),
                    None => row.said.push((name.clone(), value.clone())),
                }
            }
        }
        // In the order they began, whatever order they came in.
        let place = self.feed.partition_point(|(time, _)| *time <= at);
        self.feed.insert(place, (at, message));
        // Another decoder's messages do not push this one's out.
        let of_it = |(_, message): &(u64, Message)| message.decoder == decoder;
        if self.feed.iter().filter(|told| of_it(told)).count() > MAX_FEED
            && let Some(oldest) = self.feed.iter().position(of_it)
        {
            self.feed.remove(oldest);
        }
    }

    /// The row a message goes to: its device's, its car's — a car of its
    /// sensor, or one heard within `CAR_WITHIN_S` with a sibling's id —
    /// or a new one.
    fn row_of(&mut self, at: u64, message: &Message) -> usize {
        let device = &message.device;
        let tyre = tyre_of(message);
        let known = self.devices.iter().position(|row| match tyre {
            Some(id) => row.device.model == device.model && row.sensors.iter().any(|s| s == id),
            None => row.device == *device,
        });
        if let Some(index) = known {
            return index;
        }
        let sibling = |sensor: &String| {
            tyre.is_some_and(|id| {
                sensor.len() == id.len()
                    && sensor[..sensor.len() - CAR_TAIL] == id[..id.len() - CAR_TAIL]
            })
        };
        let car = self.devices.iter().position(|row| {
            row.device.model == device.model
                && row.sensors.iter().any(sibling)
                && row
                    .times
                    .iter()
                    .any(|time| time.abs_diff(at) <= CAR_WITHIN_S)
        });
        if let (Some(index), Some(id)) = (car, tyre) {
            self.devices[index].sensors.push(id.to_string());
            return index;
        }
        self.devices.push(DeviceRow {
            device: device.clone(),
            sensors: tyre.map(|id| vec![id.to_string()]).unwrap_or_default(),
            times: VecDeque::new(),
            last: message.clone(),
            last_heard: at,
            said: Vec::new(),
            trail: Trail::default(),
        });
        self.devices.len() - 1
    }

    /// The wall clock, Unix seconds: where the right end of the ticks is.
    pub fn set_now(&mut self, now: u64) {
        self.axis.set_now(now);
    }

    /// The stream's start was `delta_ms` off by the wall clock: it is
    /// put right, and so are the times of this run's messages — those
    /// from its start on, by the clock it began with; earlier runs' were
    /// kept before it.
    pub fn shift_clock(&mut self, delta_ms: i64) {
        let from = self.stream_start_s as u64;
        let moved = |at: u64| match at >= from {
            true => at.saturating_add_signed(delta_ms / 1_000),
            false => at,
        };
        for row in &mut self.devices {
            row.times.iter_mut().for_each(|time| *time = moved(*time));
            row.times.make_contiguous().sort_unstable();
            let newest = row.times.back().copied().unwrap_or(0);
            row.last_heard = moved(row.last_heard).max(newest);
            row.trail.shift(moved);
        }
        self.feed.iter_mut().for_each(|(at, _)| *at = moved(*at));
        (self.feed.make_contiguous()).sort_by_key(|(at, _)| *at);
        (self.erased_at.iter_mut()).for_each(|(_, moment)| *moment = moved(*moment));
        self.stream_start_s += delta_ms as f64 / 1_000.0;
    }

    /// Where we are, by the GPS, while it has a fix.
    pub fn set_here(&mut self, here: Option<Place>) {
        self.here = here;
    }

    /// The devices that told where they are, as the map shows them, in
    /// the list's order; and how many of the list told no place.
    pub fn markers(&self) -> (Vec<Marker>, usize) {
        let rows = self.rows();
        let selected = self.selected_row();
        let markers: Vec<Marker> = (rows.iter().enumerate())
            .filter_map(|(at, row)| {
                let named = |name: &str| {
                    (row.said.iter())
                        .find_map(|(field, value)| (field == name).then(|| value.clone()))
                };
                let place = place_of(&row.said)?;
                let kind = kind_of(row.decoder());
                Some(Marker {
                    place,
                    label: NAMES
                        .iter()
                        .find_map(|name| named(name))
                        .unwrap_or_else(|| row.name()),
                    kind,
                    fresh: self.now().saturating_sub(row.last_heard) <= FRESH_S,
                    selected: selected == Some(at),
                    motion: motion_of(&row.said),
                    altitude_m: altitude_of(&row.said).filter(|_| kind.flies()),
                    trail: match self.map.trails() {
                        true => row.trail.legs(kind, self.now(), place),
                        false => Vec::new(),
                    },
                })
            })
            .collect();
        let unplaced = rows.len() - markers.len();
        (markers, unplaced)
    }

    pub fn here(&self) -> Option<Place> {
        self.here
    }

    pub fn now(&self) -> u64 {
        self.axis.now()
    }

    /// The offset of the local time from UTC, for the clock's marks.
    pub fn set_utc_offset(&mut self, seconds: i32) {
        self.axis.set_utc_offset(seconds);
    }

    pub fn axis(&self) -> &TimeAxis {
        &self.axis
    }

    /// "14:30:05": the local time of day at `unix_s`, to the second.
    pub fn time_of_day(&self, unix_s: u64) -> String {
        let seconds = unix_s % 60;
        format!("{}:{seconds:02}", self.axis.time_of_day(unix_s))
    }

    /// The current decoder's devices, in no order.
    fn shown(&self) -> impl Iterator<Item = &DeviceRow> {
        (self.devices.iter()).filter(|row| row.decoder() == self.decoder)
    }

    /// The current decoder's devices, the last heard first.
    pub fn rows(&self) -> Vec<&DeviceRow> {
        let mut rows: Vec<&DeviceRow> = self.shown().collect();
        rows.sort_by(|a, b| {
            b.last_heard
                .cmp(&a.last_heard)
                .then_with(|| a.device.cmp(&b.device))
        });
        rows
    }

    /// Messages of `row` per column, `columns` of them up to the one now
    /// is in, the oldest first.
    pub fn cells(&self, row: &DeviceRow, columns: usize) -> Vec<u32> {
        self.axis.count(&row.times, 0, columns)
    }

    /// How many messages were heard from `row` in the last day.
    pub fn messages(&self, row: &DeviceRow) -> usize {
        let from = self.day_ago();
        let now = self.axis.now();
        row.times
            .iter()
            .filter(|&&time| (from..=now).contains(&time))
            .count()
    }

    /// How many messages the current decoder heard in the last day.
    pub fn heard(&self) -> usize {
        self.shown().map(|row| self.messages(row)).sum()
    }

    fn day_ago(&self) -> u64 {
        self.axis.now().saturating_sub(HISTORY_S)
    }

    /// The latest `count` messages of the current decoder, the newest
    /// first, with when they began: of the selected device alone while one
    /// is.
    pub fn feed(&self, count: usize) -> Vec<&(u64, Message)> {
        let selected = self.selected();
        let of_it = |(_, message): &&(u64, Message)| {
            message.decoder == self.decoder && selected.is_none_or(|row| row.holds(message))
        };
        self.feed.iter().rev().filter(of_it).take(count).collect()
    }

    /// How many devices the current decoder heard.
    pub fn known(&self) -> usize {
        self.shown().count()
    }

    pub fn seconds_per_column(&self) -> u64 {
        self.axis.seconds_per_column()
    }

    pub fn zoom_in(&mut self) {
        self.axis.zoom_in();
    }

    pub fn zoom_out(&mut self) {
        self.axis.zoom_out();
    }

    pub fn selected(&self) -> Option<&DeviceRow> {
        let selected = self.selected.as_ref()?;
        self.shown().find(|row| row.device == *selected)
    }

    pub fn selected_row(&self) -> Option<usize> {
        let selected = self.selected.as_ref()?;
        self.rows().iter().position(|row| row.device == *selected)
    }

    /// Moves the selection by rows; it appears on the first row.
    pub fn move_selection(&mut self, by: isize) {
        let rows = self.rows();
        let Some(last) = rows.len().checked_sub(1) else {
            return;
        };
        let row = match self.selected_row() {
            Some(row) => row.saturating_add_signed(by).min(last),
            None => 0,
        };
        self.selected = Some(rows[row].device.clone());
    }

    pub fn release(&mut self) {
        self.selected = None;
    }
}

impl DeviceRow {
    /// Which decoder reads it.
    pub fn decoder(&self) -> Decoder {
        self.last.decoder
    }

    /// Whether `message` is of this row: of its device, or of one of its
    /// car's tyres.
    pub fn holds(&self, message: &Message) -> bool {
        match tyre_of(message) {
            Some(id) if !self.sensors.is_empty() => {
                self.device.model == message.device.model && self.sensors.iter().any(|s| s == id)
            }
            _ => self.device == message.device,
        }
    }

    /// Its id as the row shows it: a car of more than one tyre as what
    /// its sensors' ids share, a dot for each digit after ("413468··");
    /// a broadcast station by its frequency, as people know it, not its
    /// PI.
    pub fn name(&self) -> String {
        if let (rds::MODEL, Some(channel)) = (self.device.model.as_str(), &self.device.channel) {
            return channel.clone();
        }
        if self.sensors.len() < 2 {
            return id_of(&self.device);
        }
        let first = &self.sensors[0];
        let shared = (0..first.len())
            .take_while(|&at| {
                let digit = first.as_bytes()[at];
                self.sensors
                    .iter()
                    .all(|s| s.as_bytes().get(at) == Some(&digit))
            })
            .count();
        let longest = self.sensors.iter().map(String::len).max().unwrap_or(0);
        format!("{}{}", &first[..shared], "·".repeat(longest - shared))
    }
}

/// A tyre's sensor's id, when the message is of one: TPMS, with an id
/// long enough to have siblings.
fn tyre_of(message: &Message) -> Option<&str> {
    let tpms = message
        .fields
        .iter()
        .any(|(name, value)| name == "type" && value == "TPMS");
    let id = message.device.id.as_deref()?;
    (tpms && message.device.channel.is_none() && id.len() > CAR_TAIL + 2 && id.is_ascii())
        .then_some(id)
}

/// A device's name in a row: its model, its channel and id after it.
pub fn id_of(device: &Device) -> String {
    match (&device.channel, &device.id) {
        (Some(channel), Some(id)) => format!("{channel}/{id}"),
        (Some(channel), None) => channel.clone(),
        (None, Some(id)) => id.clone(),
        (None, None) => String::new(),
    }
}

/// What a message said, short: a reading with its unit ("23.4°C",
/// "61%", "230 kPa", "batt ok"), anything else as its name and value;
/// the check of its integrity left out. An aircraft's callsign, altitude
/// and speed first, its place last.
pub fn summary(fields: &[(String, String)]) -> String {
    summary_from(fields, None)
}

/// The same, and with `here`, where the GPS puts us, how far the device
/// is ("1.1 km away"), when it told a whole place: after its name, before
/// all else, which the row may cut short.
pub fn summary_from(fields: &[(String, String)], here: Option<Place>) -> String {
    let mut distance = here.zip(place_of(fields)).map(|(here, there)| {
        let metres = sdr_gps::distance_m(here, there);
        format!("{} away", format_metres(metres))
    });
    let mut fields: Vec<&(String, String)> = fields.iter().collect();
    fields.sort_by_key(|(name, _)| {
        FIRST
            .iter()
            .position(|first| first == name)
            .unwrap_or(FIRST.len())
            + usize::from(PLACE.contains(&name.as_str())) * (FIRST.len() + 1)
    });
    let mut parts = Vec::new();
    for (name, value) in fields {
        if !NAMES.contains(&name.as_str())
            && let Some(distance) = distance.take()
        {
            parts.push(distance);
        }
        parts.extend(part(name, value));
    }
    parts.extend(distance);
    parts.join("  ")
}

/// What sort of source a decoder reads.
fn kind_of(decoder: Decoder) -> Kind {
    match decoder {
        Decoder::Adsb | Decoder::Acars | Decoder::Vdl2 => Kind::Aircraft,
        Decoder::Ais => Kind::Ship,
        Decoder::Aprs => Kind::Station,
        Decoder::Sonde => Kind::Balloon,
        _ => Kind::Other,
    }
}

fn number(fields: &[(String, String)], wanted: &str) -> Option<f64> {
    let (_, value) = fields.iter().find(|(name, _)| name == wanted)?;
    value.parse().ok()
}

/// Where a device's fields put it: both a latitude and a longitude.
fn place_of(fields: &[(String, String)]) -> Option<Place> {
    Some(Place {
        latitude: number(fields, "latitude")?,
        longitude: number(fields, "longitude")?,
    })
}

const KM_H_A_KNOT: f64 = 1.852;
const METRES_A_FOOT: f64 = 0.3048;

/// How it moves, by the first pair its decoder tells: over the ground,
/// else through the air, where the wind is not known.
fn motion_of(fields: &[(String, String)]) -> Option<Motion> {
    let (speed, course, km_h) = [
        ("speed_kt", "track_deg", KM_H_A_KNOT),
        ("speed_kt", "course_deg", KM_H_A_KNOT),
        ("speed_km_h", "course_deg", 1.0),
        ("drift_km_h", "drift_deg", 1.0),
        ("airspeed_kt", "heading_deg", KM_H_A_KNOT),
    ]
    .into_iter()
    .find_map(|(speed, course, km_h)| {
        Some((number(fields, speed)?, number(fields, course)?, km_h))
    })?;
    Motion::new(speed * km_h, course)
}

fn altitude_of(fields: &[(String, String)]) -> Option<f64> {
    let feet = number(fields, "altitude_ft").map(|feet| feet * METRES_A_FOOT);
    feet.or_else(|| number(fields, "altitude_m"))
}

/// A field as a summary tells it; None for one it leaves out.
fn part(name: &str, value: &str) -> Option<String> {
    // In the feed alone: how it came, and what sent it.
    if [
        "mic",
        "path",
        "system",
        "function",
        "baud",
        "satellites",
        "frame",
    ]
    .contains(&name)
    {
        return None;
    }
    if name == "battery_ok" {
        let state = if value == "0" { "low" } else { "ok" };
        return Some(format!("batt {state}"));
    }
    if name == "humidity" {
        return Some(format!("{value}%"));
    }
    if [
        "flight",
        "tail",
        "shipname",
        "comment",
        "ps",
        "prog_type",
        "radiotext",
        "message",
    ]
    .contains(&name)
    {
        return Some(value.to_string());
    }
    if PLACE.contains(&name) {
        return Some(format!("{value}°"));
    }
    let unit = UNITS
        .iter()
        .find(|(suffix, _)| name.ends_with(suffix))
        .map(|(_, unit)| *unit);
    Some(match unit {
        Some(unit) => format!("{value}{unit}"),
        None => format!("{name} {value}"),
    })
}

/// An aircraft's, a ship's and an APRS station's fields that lead a
/// summary, in this order.
const FIRST: [&str; 10] = [
    "flight",
    "shipname",
    "altitude_ft",
    "speed_kt",
    "speed_km_h",
    "track_deg",
    "course_deg",
    "airspeed_kt",
    "heading_deg",
    "altitude_m",
];

/// Of those, the names, which the distance follows.
const NAMES: [&str; 2] = ["flight", "shipname"];

/// And where it is, which ends one.
const PLACE: [&str; 2] = ["latitude", "longitude"];

/// `rtl_433`'s units, as the ends of its fields' names, and ADS-B's.
const UNITS: [(&str, &str); 24] = [
    ("_fpm", " ft/min"),
    ("_ft", " ft"),
    ("_kt", " kt"),
    ("_C", "°C"),
    ("_F", "°F"),
    ("_kPa", " kPa"),
    ("_hPa", " hPa"),
    ("_PSI", " psi"),
    ("_psi", " psi"),
    ("_bar", " bar"),
    ("_km_h", " km/h"),
    ("_m_s", " m/s"),
    ("_mph", " mph"),
    ("_mm", " mm"),
    ("_m", " m"),
    ("_in", " in"),
    ("_deg", "°"),
    ("_mV", " mV"),
    ("_V", " V"),
    ("_kWh", " kWh"),
    ("_W", " W"),
    ("_lux", " lux"),
    ("_dB", " dB"),
    ("_pct", "%"),
];

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::time::Duration;

    /// 2026-11-15 14:30:00 UTC.
    pub(crate) const NOON: u64 = 1_763_217_000;

    pub(crate) fn message(model: &str, id: &str, start_s: f64, fields: &[(&str, &str)]) -> Message {
        Message {
            start: Duration::from_secs_f64(start_s),
            placed: true,
            // The decoders but rtl_433 name their devices' model as
            // themselves.
            decoder: Decoder::named(model).unwrap_or(Decoder::Rtl433),
            device: Device {
                model: model.into(),
                channel: None,
                id: Some(id.into()),
            },
            fields: fields
                .iter()
                .map(|(name, value)| (name.to_string(), value.to_string()))
                .collect(),
            freq_hz: Some(433.92e6),
            rssi_db: Some(-12.0),
            snr_db: Some(20.0),
            json: String::new(),
        }
    }

    /// A view whose stream began at `NOON`, now `now_s` after it.
    pub(crate) fn view(now_s: u64) -> DecodersView {
        let mut view = DecodersView::new(Link::Starting);
        view.set_stream_start(UNIX_EPOCH + Duration::from_secs(NOON));
        view.set_now(NOON + now_s);
        view
    }

    fn told(view: &mut DecodersView, message: Message) {
        view.on_update(DecoderUpdate::Message(message));
    }

    #[test]
    fn the_devices_that_told_where_they_are_are_markers_for_the_map() {
        use crate::map::Kind;
        let mut view = view(1_000);
        let here = [("latitude", "32.85"), ("longitude", "35.01")];
        let flight = [&here[..], &[("flight", "DEMO1")]].concat();
        told(&mut view, message("ADS-B", "738de0", 990.0, &flight));
        let ship = [&here[..], &[("shipname", "SEA STAR")]].concat();
        told(&mut view, message("AIS", "211000001", 500.0, &ship));
        told(&mut view, message("APRS", "N0CALL-9", 995.0, &here));
        told(&mut view, message("Generic-Remote", "23100", 998.0, &[]));
        // The current decoder's alone; the ship was heard more than 5
        // minutes ago.
        for (decoder, label, kind, fresh) in [
            (Decoder::Adsb, "DEMO1", Kind::Aircraft, true),
            (Decoder::Ais, "SEA STAR", Kind::Ship, false),
            (Decoder::Aprs, "N0CALL-9", Kind::Station, true),
        ] {
            view.set_decoder(decoder);
            let (markers, unplaced) = view.markers();
            let found: Vec<_> = (markers.iter())
                .map(|marker| (marker.label.as_str(), marker.kind, marker.fresh))
                .collect();
            assert_eq!((found, unplaced), (vec![(label, kind, fresh)], 0));
            assert_eq!(markers[0].place.longitude, 35.01);
        }
        told(&mut view, message("APRS", "N0CALL-1", 996.0, &[]));
        told(&mut view, message("APRS", "N0CALL-2", 990.0, &here));
        view.move_selection(1);
        view.move_selection(1);
        let (markers, unplaced) = view.markers();
        let selected: Vec<bool> = markers.iter().map(|marker| marker.selected).collect();
        assert_eq!((selected, unplaced), (vec![true, false], 1));
    }

    /// The marker of a device that told these fields, by its decoder.
    fn marker(decoder: Decoder, model: &str, fields: &[(&str, &str)]) -> Marker {
        let here = [("latitude", "32.85"), ("longitude", "35.01")];
        let mut view = view(1_000);
        view.set_decoder(decoder);
        let fields = [&here[..], fields].concat();
        let message = Message {
            decoder,
            ..message(model, "1", 990.0, &fields)
        };
        told(&mut view, message);
        view.markers().0.remove(0)
    }

    #[test]
    fn a_marker_tells_how_its_device_moves_and_how_high_it_flies() {
        use Decoder::{Adsb, Ais, Aprs, Sonde};
        for (decoder, model, fields, km_h, course, altitude) in [
            (
                Adsb,
                "ADS-B",
                &[
                    ("speed_kt", "100"),
                    ("track_deg", "90"),
                    ("altitude_ft", "10000"),
                ][..],
                100.0 * 1.852,
                90.0,
                Some(3_048.0),
            ),
            (
                Adsb,
                "ADS-B",
                &[("airspeed_kt", "100"), ("heading_deg", "45")][..],
                100.0 * 1.852,
                45.0,
                None,
            ),
            (
                Ais,
                "AIS",
                // Where its bow points is not where it goes.
                &[
                    ("speed_kt", "10"),
                    ("course_deg", "68.2"),
                    ("heading_deg", "137"),
                ][..],
                10.0 * 1.852,
                68.2,
                None,
            ),
            // A station on the ground is not coloured by its altitude.
            (
                Aprs,
                "APRS",
                &[
                    ("speed_km_h", "66.7"),
                    ("course_deg", "88"),
                    ("altitude_m", "37"),
                ][..],
                66.7,
                88.0,
                None,
            ),
            (
                Sonde,
                "RS41",
                &[
                    ("drift_km_h", "72"),
                    ("drift_deg", "270"),
                    ("altitude_m", "14373"),
                ][..],
                72.0,
                270.0,
                Some(14_373.0),
            ),
        ] {
            let marker = marker(decoder, model, fields);
            assert_eq!(marker.motion, Motion::new(km_h, course), "{fields:?}");
            assert_eq!(marker.altitude_m, altitude, "{fields:?}");
        }
        // A speed without a direction is no vector.
        assert_eq!(marker(Ais, "AIS", &[("speed_kt", "10")]).motion, None);
    }

    #[test]
    fn a_device_of_earlier_runs_is_told_by_all_its_messages_said() {
        let mut view = view(100);
        view.set_decoder(Decoder::Adsb);
        let place = |latitude| [("latitude", latitude), ("longitude", "34.0")];
        // The database gives the newest first; the callsign and the speed
        // come in messages of their own, some within one second.
        let history = [
            (4_000, message("ADS-B", "1", 0.0, &place("32.3"))),
            (3_500, message("ADS-B", "1", 0.0, &place("32.2"))),
            (
                3_200,
                message("ADS-B", "1", 0.0, &[("altitude_ft", "9000")]),
            ),
            (
                3_100,
                message("ADS-B", "1", 0.0, &[("altitude_ft", "8000")]),
            ),
            (2_000, message("ADS-B", "1", 0.0, &[("flight", "DEMO1")])),
            (1_000, message("ADS-B", "1", 0.0, &[("flight", "OLD")])),
        ];
        let from = UNIX_EPOCH + Duration::from_secs(NOON);
        view.load_history(history.map(|(ms, told)| (from + Duration::from_millis(ms), told)));
        let marker = view.markers().0.remove(0);
        assert_eq!(
            (marker.label.as_str(), marker.place.latitude),
            ("DEMO1", 32.3)
        );
        assert_eq!(marker.altitude_m, Some(9_000.0 * 0.3048));
    }

    #[test]
    fn an_aircraft_back_after_a_long_silence_is_on_another_flight() {
        let place = [("latitude", "32.85"), ("longitude", "35.01")];
        let named = |model: &str, name: &str, silence_s: f64| {
            let mut view = view(20_000);
            view.set_decoder(Decoder::named(model).unwrap());
            let first = [&place[..], &[(name, "FIRST")]].concat();
            told(&mut view, message(model, "1", 100.0, &first));
            told(&mut view, message(model, "1", 100.0 + silence_s, &place));
            view.markers().0.remove(0).label
        };
        assert_eq!(named("ADS-B", "flight", 1_800.0), "FIRST");
        assert_eq!(named("ADS-B", "flight", 1_801.0), "1");
        // A ship's name stays hers.
        assert_eq!(named("AIS", "shipname", 10_000.0), "FIRST");
    }

    #[test]
    fn where_a_device_was_before_is_its_marker_s_trail_until_t() {
        let mut view = view(100);
        view.set_decoder(Decoder::Adsb);
        let at = |latitude, altitude| {
            [
                ("latitude", latitude),
                ("longitude", "34.0"),
                ("altitude_ft", altitude),
            ]
        };
        // An earlier run's, and this one's.
        let earlier = UNIX_EPOCH + Duration::from_secs(NOON - 60);
        let first = message("ADS-B", "1", 0.0, &at("32.0", "10000"));
        view.load_history([(earlier, first)]);
        told(&mut view, message("ADS-B", "1", 20.0, &at("32.1", "20000")));
        told(&mut view, message("ADS-B", "1", 30.0, &[("flight", "X")]));
        told(&mut view, message("ADS-B", "1", 40.0, &at("32.2", "30000")));
        let trail = |view: &DecodersView| -> Vec<_> {
            (view.markers().0[0].trail.iter())
                .map(|leg| (leg.from.latitude, leg.to.latitude, leg.altitude_m))
                .collect()
        };
        let whole = [
            (32.0, 32.1, Some(3_048.0)),
            (32.1, 32.2, Some(6_096.0)),
            (32.2, 32.2, Some(9_144.0)),
        ];
        assert_eq!(trail(&view), whole);
        view.map.toggle_trails();
        assert_eq!(trail(&view), []);
        view.map.toggle_trails();
        // The clock put right moves this run's alone: 32 minutes on, the
        // earlier position is no longer joined to them.
        view.shift_clock(32 * 60 * 1_000);
        view.set_now(NOON + 33 * 60);
        assert_eq!(trail(&view)[0], (32.0, 32.0, Some(3_048.0)));
        // Erased with the device.
        view.erase();
        assert!(view.markers().0.is_empty());
    }

    #[test]
    fn this_run_s_messages_move_with_the_clock_and_earlier_runs_stay() {
        let mut view = view(0);
        // This run began by a clock an hour behind.
        view.set_stream_start(UNIX_EPOCH + Duration::from_secs(NOON - 3_600));
        let earlier = UNIX_EPOCH + Duration::from_secs(NOON - 7_200);
        view.load_history([(earlier, message("Toyota", "d7ee1819", 0.0, &[]))]);
        told(&mut view, message("Acurite-Tower", "3821", 10.0, &[]));
        told(&mut view, message("Toyota", "d7ee1819", 30.0, &[]));
        view.shift_clock(3_600_000);
        view.set_now(NOON + 60);
        let feed = view.feed(5);
        let times: Vec<i64> = feed
            .iter()
            .map(|(at, _)| *at as i64 - NOON as i64)
            .collect();
        assert_eq!(times, [30, 10, -7_200]);
        let heard: Vec<u64> = view.rows().iter().map(|row| row.last_heard).collect();
        assert_eq!(heard, [NOON + 30, NOON + 10]);
        // What comes is on the clock put right.
        told(&mut view, message("Acurite-Tower", "3821", 40.0, &[]));
        assert_eq!(view.feed(1)[0].0, NOON + 40);
    }

    #[test]
    fn erasing_forgets_every_device_and_what_began_before_it() {
        let mut view = view(200);
        told(&mut view, message("Acurite-Tower", "3821", 10.0, &[]));
        told(&mut view, message("Toyota", "d7ee1819", 20.0, &[]));
        view.move_selection(1);
        assert_eq!(view.erase(), 2);
        assert_eq!((view.known(), view.heard()), (0, 0));
        assert!(view.feed(5).is_empty());
        assert!(view.selected().is_none());
        // Told after it, one that began before it is let go; one that
        // began at it or after is caught afresh.
        told(&mut view, message("Toyota", "d7ee1819", 199.0, &[]));
        assert_eq!(view.known(), 0);
        told(&mut view, message("Toyota", "d7ee1819", 200.0, &[]));
        assert_eq!((view.known(), view.heard()), (1, 1));
    }

    /// The models of the rows and the ids of the feed.
    fn shown(view: &DecodersView) -> (Vec<&str>, Vec<&str>) {
        let rows = view.rows().into_iter();
        let feed = view.feed(MAX_FEED).into_iter();
        (
            rows.map(|row| row.device.model.as_str()).collect(),
            feed.map(|(_, message)| message.device.id.as_deref().unwrap_or_default())
                .collect(),
        )
    }

    #[test]
    fn the_current_decoder_s_devices_and_messages_alone_are_shown() {
        let mut view = view(200);
        told(&mut view, message("Toyota", "d7ee1819", 10.0, &[]));
        told(&mut view, message("AIS", "211000001", 20.0, &[]));
        told(&mut view, message("AIS", "211000002", 30.0, &[]));
        assert_eq!(shown(&view), (vec!["Toyota"], vec!["d7ee1819"]));
        assert_eq!((view.known(), view.heard()), (1, 1));
        view.move_selection(1);
        assert!(!view.set_decoder(Decoder::Rtl433));
        assert!(view.selected().is_some());
        assert!(view.set_decoder(Decoder::Ais));
        assert!(view.selected().is_none());
        let ships = vec!["211000002", "211000001"];
        assert_eq!(shown(&view), (vec!["AIS", "AIS"], ships));
        assert_eq!((view.known(), view.heard()), (2, 2));
        // What another decoder's bridge still tells is held, not shown.
        told(&mut view, message("Toyota", "d7ee1819", 40.0, &[]));
        assert_eq!(view.heard(), 2);
        view.set_decoder(Decoder::Rtl433);
        assert_eq!((view.known(), view.heard()), (1, 2));
    }

    #[test]
    fn every_decoder_has_a_map_of_its_own() {
        let mut view = DecodersView::default();
        let place = |latitude| [("latitude", latitude), ("longitude", "-74.0")];
        for (model, id, latitude) in [("ADS-B", "A", "40.7"), ("AIS", "S", "51.0")] {
            let message = message(model, id, 1.0, &place(latitude));
            view.on_update(DecoderUpdate::Message(message));
        }
        let middle = |view: &DecodersView| {
            let (markers, _) = view.markers();
            let shown = view.map.view(&markers, None, 100, 50);
            shown.map(|shown| shown.center.latitude)
        };
        view.set_decoder(Decoder::Adsb);
        view.map.toggle();
        assert_eq!(middle(&view), Some(40.7));
        view.map.pan(0.0, 1.0);
        let put = middle(&view);
        assert_ne!(put, Some(40.7));
        view.set_decoder(Decoder::Ais);
        assert!(view.map.shown);
        assert_eq!(middle(&view), Some(51.0));
        view.set_decoder(Decoder::Adsb);
        assert_eq!(middle(&view), put);
        view.set_decoder(Decoder::Ais);
        assert_eq!(middle(&view), Some(51.0));
    }

    #[test]
    fn erasing_leaves_the_other_decoders_devices() {
        let mut view = view(200);
        told(&mut view, message("Toyota", "d7ee1819", 10.0, &[]));
        told(&mut view, message("AIS", "211000001", 20.0, &[]));
        view.set_decoder(Decoder::Ais);
        assert_eq!(view.erase(), 1);
        assert_eq!((view.known(), view.heard()), (0, 0));
        // Begun before it: a ship's is let go, a tyre's is not.
        told(&mut view, message("AIS", "211000001", 150.0, &[]));
        told(&mut view, message("Toyota", "d7ee1819", 150.0, &[]));
        assert_eq!(view.known(), 0);
        view.set_decoder(Decoder::Rtl433);
        assert_eq!((view.known(), view.heard()), (1, 2));
    }

    #[test]
    fn a_busy_decoder_does_not_push_another_s_messages_out_of_the_feed() {
        let mut view = view(1_000);
        told(&mut view, message("POCSAG", "2000043", 1.0, &[]));
        for at in 0..=MAX_FEED {
            told(&mut view, message("AIS", "211000001", 2.0 + at as f64, &[]));
        }
        view.set_decoder(Decoder::Ais);
        assert_eq!(view.feed(usize::MAX).len(), MAX_FEED);
        view.set_decoder(Decoder::Pocsag);
        assert_eq!(view.feed(usize::MAX).len(), 1);
    }

    #[test]
    fn each_device_is_a_row_the_last_heard_first_with_its_last_message() {
        let mut view = view(200);
        told(
            &mut view,
            message("Acurite-Tower", "3821", 10.0, &[("temperature_C", "23.4")]),
        );
        told(
            &mut view,
            message("Generic-Remote", "23100", 70.0, &[("cmd", "97")]),
        );
        told(
            &mut view,
            message("Acurite-Tower", "3821", 130.0, &[("temperature_C", "23.5")]),
        );
        let rows = view.rows();
        let models: Vec<&str> = rows.iter().map(|row| row.device.model.as_str()).collect();
        assert_eq!(models, ["Acurite-Tower", "Generic-Remote"]);
        assert_eq!(rows[0].last.fields[0].1, "23.5");
        assert_eq!(rows[0].last_heard, NOON + 130);
        assert_eq!(view.messages(rows[0]), 2);
        assert_eq!((view.known(), view.heard()), (2, 3));
    }

    #[test]
    fn a_device_s_messages_are_ticks_in_the_minutes_they_began() {
        let mut view = view(200);
        for start_s in [10.0, 50.0, 130.0] {
            told(&mut view, message("Acurite-Tower", "3821", start_s, &[]));
        }
        // 14:30, 14:31, 14:32, 14:33 (now): a minute a column.
        let row = view.rows()[0].clone();
        assert_eq!(view.cells(&row, 4), [2, 0, 1, 0]);
        view.zoom_out();
        assert_eq!(view.seconds_per_column(), 300);
        assert_eq!(view.cells(&row, 2), [0, 3]);
    }

    #[test]
    fn the_feed_is_the_newest_first_and_the_selected_device_s_alone() {
        let mut view = view(200);
        told(&mut view, message("Acurite-Tower", "3821", 10.0, &[]));
        told(&mut view, message("Generic-Remote", "23100", 70.0, &[]));
        told(&mut view, message("Acurite-Tower", "3821", 130.0, &[]));
        let times = |view: &DecodersView| -> Vec<u64> {
            view.feed(5).iter().map(|(at, _)| at - NOON).collect()
        };
        assert_eq!(times(&view), [130, 70, 10]);
        assert_eq!(view.feed(2).len(), 2);
        // One that began earlier and came later is in its place.
        told(&mut view, message("Schrader", "1F2C9A", 20.0, &[]));
        assert_eq!(times(&view), [130, 70, 20, 10]);
        // The selection appears on the first row, then goes down one.
        view.move_selection(1);
        view.move_selection(1);
        assert_eq!(view.selected().unwrap().device.model, "Generic-Remote");
        assert_eq!(times(&view), [70]);
        view.release();
        assert_eq!(times(&view), [130, 70, 20, 10]);
    }

    #[test]
    fn earlier_runs_messages_are_where_they_began_beside_this_run_s() {
        let mut view = view(200);
        let earlier = |seconds: u64| UNIX_EPOCH + Duration::from_secs(NOON - seconds);
        // Kept newest first, as the database hands them.
        view.load_history([
            (
                earlier(30),
                message("Toyota", "d78481b0", 0.0, &[("pressure_PSI", "32.5")]),
            ),
            (
                earlier(3_000),
                message("Toyota", "d78481b0", 0.0, &[("pressure_PSI", "32")]),
            ),
            (earlier(90_000), message("Citroen", "8f1f31f6", 0.0, &[])),
        ]);
        told(
            &mut view,
            message("Toyota", "d78481b0", 10.0, &[("pressure_PSI", "33")]),
        );
        let rows = view.rows();
        let models: Vec<&str> = rows.iter().map(|row| row.device.model.as_str()).collect();
        assert_eq!(models, ["Toyota", "Citroen"]);
        // This run's is the last; the day before is not counted.
        assert_eq!(rows[0].last.fields[0].1, "33");
        assert_eq!(view.messages(rows[0]), 3);
        assert_eq!(view.messages(rows[1]), 0);
        assert_eq!(view.heard(), 3);
        // 13:40, 14:29:30, 14:30:10; a minute a column, now 14:33.
        let row = rows[0].clone();
        let cells = view.cells(&row, 60);
        assert_eq!((cells[6], cells[55], cells[56]), (1, 1, 1));
        assert_eq!(cells.iter().sum::<u32>(), 3);
        let times: Vec<u64> = view.feed(5).iter().map(|(at, _)| *at).collect();
        assert_eq!(times, [NOON + 10, NOON - 30, NOON - 3_000, NOON - 90_000]);
    }

    #[test]
    fn the_selection_stays_on_its_device_as_the_rows_move() {
        let mut view = view(200);
        told(&mut view, message("Acurite-Tower", "3821", 10.0, &[]));
        told(&mut view, message("Generic-Remote", "23100", 70.0, &[]));
        view.move_selection(1);
        assert_eq!(view.selected_row(), Some(0));
        told(&mut view, message("Acurite-Tower", "3821", 130.0, &[]));
        assert_eq!(view.selected_row(), Some(1));
        assert_eq!(view.selected().unwrap().device.model, "Generic-Remote");
        view.move_selection(isize::MIN);
        assert_eq!(view.selected().unwrap().device.model, "Acurite-Tower");
    }

    #[test]
    fn the_bridge_says_where_it_hears_or_why_not() {
        let mut view = view(0);
        assert_eq!(view.link, Link::Starting);
        let listening = Link::Listening {
            decoder: Decoder::Rtl433,
            center_hz: 433.92e6,
            rate: 300e3,
        };
        view.on_update(DecoderUpdate::Listening {
            decoder: Decoder::Rtl433,
            center_hz: 433.92e6,
            rate: 300e3,
        });
        assert_eq!(view.link, listening);
        view.on_update(DecoderUpdate::Behind { lost_s: 2 });
        assert_eq!(view.behind_s, 2);
        view.on_update(DecoderUpdate::Stopped("gone".into()));
        assert_eq!(view.link, Link::Stopped("gone".into()));
        view.on_update(DecoderUpdate::Off);
        assert_eq!(view.link, Link::Off);
    }

    #[test]
    fn a_reading_is_told_with_its_unit_and_anything_else_by_name() {
        let fields = |pairs: &[(&str, &str)]| -> Vec<(String, String)> {
            pairs
                .iter()
                .map(|(name, value)| (name.to_string(), value.to_string()))
                .collect()
        };
        let tower = fields(&[
            ("battery_ok", "1"),
            ("temperature_C", "23.4"),
            ("humidity", "61"),
            ("mic", "CHECKSUM"),
        ]);
        assert_eq!(summary(&tower), "batt ok  23.4°C  61%");
        let tyre = fields(&[
            ("type", "TPMS"),
            ("pressure_kPa", "230"),
            ("battery_ok", "0"),
        ]);
        assert_eq!(summary(&tyre), "type TPMS  230 kPa  batt low");
        let remote = fields(&[("cmd", "97"), ("tristate", "ZZXX0110ZX0Z")]);
        assert_eq!(summary(&remote), "cmd 97  tristate ZZXX0110ZX0Z");
    }

    #[test]
    fn an_aircraft_s_row_says_what_its_frames_told_apart() {
        let mut view = view(200);
        view.set_decoder(Decoder::Adsb);
        let frames = [
            (10.0, vec![("flight", "ELY027")]),
            (
                10.5,
                vec![
                    ("altitude_ft", "35000"),
                    ("latitude", "32.81234"),
                    ("longitude", "35.01234"),
                ],
            ),
            (
                11.0,
                vec![
                    ("speed_kt", "452"),
                    ("track_deg", "287"),
                    ("vertical_rate_fpm", "0"),
                ],
            ),
            (11.5, vec![("altitude_ft", "35025")]),
        ];
        for (start_s, fields) in &frames {
            told(&mut view, message("ADS-B", "738065", *start_s, fields));
        }
        let row = view.rows()[0].clone();
        assert_eq!(
            summary(&row.said),
            "ELY027  35025 ft  452 kt  287°  0 ft/min  32.81234°  35.01234°"
        );
        // The last message alone said only its altitude.
        assert_eq!(summary(&row.last.fields), "35025 ft");
    }

    fn tyre(model: &str, id: &str, start_s: f64, kpa: &str) -> Message {
        message(
            model,
            id,
            start_s,
            &[("type", "TPMS"), ("pressure_kPa", kpa)],
        )
    }

    #[test]
    fn a_car_s_tyres_are_one_row() {
        let mut view = view(200);
        // Four tyres of one car within 28 s, a fifth of another car of
        // the same model, and a tyre of another model.
        for (id, start_s) in [
            ("413468be", 10.0),
            ("413468e2", 13.0),
            ("413468da", 30.0),
            ("413468c0", 38.0),
        ] {
            told(&mut view, tyre("Hyundai-VDO", id, start_s, "250"));
        }
        told(&mut view, tyre("Hyundai-VDO", "cf2aeb98", 45.0, "240"));
        told(&mut view, tyre("Toyota", "413468bf", 46.0, "230"));
        let rows = view.rows();
        let names: Vec<(String, usize)> = rows
            .iter()
            .map(|row| {
                (
                    format!("{} {}", row.device.model, row.name()),
                    row.sensors.len(),
                )
            })
            .collect();
        assert_eq!(
            names,
            [
                ("Toyota 413468bf".to_string(), 1),
                ("Hyundai-VDO cf2aeb98".to_string(), 1),
                ("Hyundai-VDO 413468··".to_string(), 4)
            ]
        );
        assert_eq!(view.messages(rows[2]), 4);
    }

    #[test]
    fn a_sensor_stays_with_its_car_and_a_late_sibling_is_another() {
        let mut view = view(1_000);
        told(&mut view, tyre("Toyota", "d7ee1819", 10.0, "230"));
        told(&mut view, tyre("Toyota", "d7ee198f", 17.0, "231"));
        // The same sensor 95 s on: its car's still.
        told(&mut view, tyre("Toyota", "d7ee1819", 105.0, "232"));
        // A sibling id two minutes after the car was last heard: another.
        told(&mut view, tyre("Toyota", "d7ee1392", 300.0, "233"));
        let rows = view.rows();
        let names: Vec<String> = rows.iter().map(|row| row.name()).collect();
        assert_eq!(names, ["d7ee1392", "d7ee1···"]);
        assert_eq!(view.messages(rows[1]), 3);
    }

    #[test]
    fn the_feed_of_a_car_is_of_every_tyre_of_it() {
        let mut view = view(200);
        told(&mut view, tyre("Hyundai-VDO", "413468be", 10.0, "250"));
        told(&mut view, tyre("Hyundai-VDO", "cf2aeb98", 12.0, "240"));
        told(&mut view, tyre("Hyundai-VDO", "413468e2", 13.0, "251"));
        // The car, heard last, is the first row.
        view.move_selection(1);
        assert_eq!(view.selected().unwrap().name(), "413468··");
        let ids: Vec<&str> = view
            .feed(5)
            .iter()
            .map(|(_, message)| message.device.id.as_deref().unwrap())
            .collect();
        assert_eq!(ids, ["413468e2", "413468be"]);
    }

    #[test]
    fn an_aprs_station_is_summed_up_by_its_motion_and_its_comment() {
        let said: Vec<(String, String)> = [
            ("speed_km_h", "66.7"),
            ("course_deg", "88"),
            ("altitude_m", "37"),
            ("comment", "test car"),
            ("system", "Generic"),
            ("path", "WIDE1-1,WIDE2-1"),
            ("latitude", "32.81667"),
            ("longitude", "34.98333"),
        ]
        .iter()
        .map(|(name, value)| (name.to_string(), value.to_string()))
        .collect();
        assert_eq!(
            summary(&said),
            "66.7 km/h  88°  37 m  test car  32.81667°  34.98333°"
        );
    }

    #[test]
    fn a_radiosonde_is_summed_up_by_its_height_climb_drift_and_weather() {
        let fields = [
            ("altitude_m", "14373"),
            ("climb_m_s", "6"),
            ("drift_km_h", "37"),
            ("drift_deg", "49"),
            ("temperature_C", "-51.5"),
            ("humidity", "1"),
            ("latitude", "46.02"),
            ("longitude", "16.36"),
            ("satellites", "8"),
            ("frame", "3231"),
        ];
        let sonde = message("RS41", "L1830070", 1.0, &fields);
        assert_eq!(
            summary(&sonde.fields),
            "14373 m  6 m/s  37 km/h  49°  -51.5°C  1%  46.02°  16.36°"
        );
    }

    #[test]
    fn a_ship_is_summed_up_by_its_name_speed_and_course() {
        let said: Vec<(String, String)> = [
            ("callsign", "4XJA"),
            ("status", "Under way using engine"),
            ("speed_kt", "12.5"),
            ("course_deg", "68.2"),
            ("heading_deg", "70"),
            ("latitude", "32.82791"),
            ("longitude", "34.99827"),
            ("shipname", "ILAN I"),
        ]
        .iter()
        .map(|(name, value)| (name.to_string(), value.to_string()))
        .collect();
        assert_eq!(
            summary(&said),
            "ILAN I  12.5 kt  68.2°  70°  callsign 4XJA  status Under way using engine  32.82791°  34.99827°"
        );
    }

    #[test]
    fn with_a_fix_of_our_own_a_summary_tells_how_far_after_the_name() {
        let fields = |list: &[(&str, &str)]| -> Vec<(String, String)> {
            (list.iter())
                .map(|(name, value)| (name.to_string(), value.to_string()))
                .collect()
        };
        let here = Place {
            latitude: 32.81,
            longitude: 34.99,
        };
        let ship = fields(&[
            ("latitude", "32.82"),
            ("shipname", "ILAN I"),
            ("longitude", "34.99"),
            ("speed_kt", "12.5"),
        ]);
        assert_eq!(
            summary_from(&ship, Some(here)),
            "ILAN I  1.1 km away  12.5 kt  32.82°  34.99°"
        );
        // Without a name it leads.
        let nameless = &ship[..1]
            .iter()
            .chain(&ship[2..])
            .cloned()
            .collect::<Vec<_>>();
        assert_eq!(
            summary_from(nameless, Some(here)),
            "1.1 km away  12.5 kt  32.82°  34.99°"
        );
        assert_eq!(summary_from(&ship, None), summary(&ship));
        assert_eq!(summary(&ship), "ILAN I  12.5 kt  32.82°  34.99°");
        // Half a place, or none, is nowhere to measure to.
        let half = fields(&[("altitude_ft", "35000"), ("latitude", "32.82")]);
        assert_eq!(summary_from(&half, Some(here)), "35000 ft  32.82°");
        let remote = fields(&[("cmd", "97")]);
        assert_eq!(summary_from(&remote, Some(here)), "cmd 97");
    }

    #[test]
    fn a_station_is_summed_up_by_its_name_type_and_text() {
        let fields = [
            ("ps", "SDR DEMO"),
            ("prog_type", "Pop music"),
            ("radiotext", "sdr-viewer demo station"),
        ];
        let mut station = message("RDS", "4DE0", 1.0, &fields);
        assert_eq!(
            summary(&station.fields),
            "SDR DEMO  Pop music  sdr-viewer demo station"
        );
        // Its row by its frequency.
        station.device.channel = Some("101.25".into());
        let mut view = view(NOON);
        view.set_decoder(Decoder::Rds);
        told(&mut view, station);
        assert_eq!(view.rows()[0].name(), "101.25");
    }

    #[test]
    fn a_page_is_summed_up_by_its_text() {
        let fields = [
            ("message", "test page"),
            ("function", "3"),
            ("baud", "1200"),
        ];
        let page = message("POCSAG", "1234567", 1.0, &fields);
        assert_eq!(summary(&page.fields), "test page");
        let tone = message(
            "POCSAG",
            "1234567",
            1.0,
            &[("kind", "tone"), ("function", "2")],
        );
        assert_eq!(summary(&tone.fields), "kind tone");
    }

    #[test]
    fn a_device_is_named_by_its_channel_and_id() {
        let mut device = message("Acurite-Tower", "3821", 0.0, &[]).device;
        assert_eq!(id_of(&device), "3821");
        device.channel = Some("A".into());
        assert_eq!(id_of(&device), "A/3821");
        device.id = None;
        assert_eq!(id_of(&device), "A");
    }
}
