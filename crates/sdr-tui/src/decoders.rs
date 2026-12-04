//! The decoders' state: the devices `rtl_433` decoded, each with the
//! times of its messages of the last day on the wall clock's axis and
//! its last message; the feed of the latest messages; where the bridge
//! hears, or why it does not; the selection and the time scale. A
//! message's time is the stream's start by the wall clock plus its time
//! in the stream; earlier runs' messages come with theirs. No drawing
//! here.

use std::collections::VecDeque;
use std::time::{SystemTime, UNIX_EPOCH};

use sdr_decode::bridge::DecoderUpdate;
use sdr_decode::{Device, Message};

use crate::axis::TimeAxis;

/// How far back each device's messages are kept.
pub const HISTORY_S: u64 = 24 * 3600;

/// And at most so many of them.
const MAX_TICKS: usize = 10_000;

/// The messages the feed keeps, the newest.
pub const MAX_FEED: usize = 200;

/// The scale the screen opens with, of `axis::SCALES`: a sensor tells
/// its reading every minute or so.
const FIRST_SCALE: usize = 2;

/// Whether the bridge hears, and where.
#[derive(Debug, Clone, PartialEq)]
pub enum Link {
    /// No bridge: `--no-rtl433`.
    Off,
    /// Started; it has not said where it hears yet.
    Starting,
    Listening {
        center_hz: f64,
        rate: f64,
    },
    Stopped(String),
}

/// A device and what was heard of it.
#[derive(Debug, Clone, PartialEq)]
pub struct DeviceRow {
    pub device: Device,
    /// When its messages began, Unix seconds, the oldest first.
    times: VecDeque<u64>,
    pub last: Message,
    pub last_heard: u64,
}

#[derive(Debug, Clone)]
pub struct DecodersView {
    pub link: Link,
    /// Seconds of samples the bridge could not keep up with, in all.
    pub behind_s: u64,
    devices: Vec<DeviceRow>,
    /// The messages and when they began, Unix seconds, the oldest first.
    feed: VecDeque<(u64, Message)>,
    /// The stream's time zero by the wall clock, Unix seconds.
    stream_start_s: f64,
    axis: TimeAxis,
    selected: Option<Device>,
}

impl Default for DecodersView {
    fn default() -> Self {
        DecodersView::new(Link::Off)
    }
}

impl DecodersView {
    pub fn new(link: Link) -> Self {
        DecodersView {
            link,
            behind_s: 0,
            devices: Vec::new(),
            feed: VecDeque::new(),
            stream_start_s: 0.0,
            axis: TimeAxis::new(FIRST_SCALE),
            selected: None,
        }
    }

    /// When the stream's time was zero by the wall clock.
    pub fn set_stream_start(&mut self, start: SystemTime) {
        let since = start.duration_since(UNIX_EPOCH).unwrap_or_default();
        self.stream_start_s = since.as_secs_f64();
    }

    pub fn on_update(&mut self, update: DecoderUpdate) {
        match update {
            DecoderUpdate::Listening { center_hz, rate } => {
                self.link = Link::Listening { center_hz, rate };
            }
            DecoderUpdate::Behind { lost_s } => self.behind_s = lost_s,
            DecoderUpdate::Stopped(why) => self.link = Link::Stopped(why),
            DecoderUpdate::Message(message) => self.on_message(message),
        }
    }

    /// Takes in messages of earlier runs, each with when it began.
    pub fn load_history(&mut self, history: impl IntoIterator<Item = (SystemTime, Message)>) {
        for (start, message) in history {
            let at = start.duration_since(UNIX_EPOCH).unwrap_or_default();
            self.add(at.as_secs(), message);
        }
    }

    fn on_message(&mut self, message: Message) {
        let at = (self.stream_start_s + message.start.as_secs_f64()) as u64;
        self.add(at, message);
    }

    /// `message`, which began at `at`, Unix seconds.
    fn add(&mut self, at: u64, message: Message) {
        let row = match self
            .devices
            .iter_mut()
            .find(|row| row.device == message.device)
        {
            Some(row) => row,
            None => {
                self.devices.push(DeviceRow {
                    device: message.device.clone(),
                    times: VecDeque::new(),
                    last: message.clone(),
                    last_heard: at,
                });
                self.devices.last_mut().expect("just pushed")
            }
        };
        // In the order they began, whatever order they came in.
        let place = row.times.partition_point(|&time| time <= at);
        row.times.insert(place, at);
        let newest = row.times.back().copied().unwrap_or(at);
        while row.times.len() > MAX_TICKS
            || row.times.front().is_some_and(|&t| t + HISTORY_S < newest)
        {
            row.times.pop_front();
        }
        if at >= row.last_heard {
            row.last = message.clone();
            row.last_heard = at;
        }
        // In the order they began, whatever order they came in.
        let place = self.feed.partition_point(|(time, _)| *time <= at);
        self.feed.insert(place, (at, message));
        if self.feed.len() > MAX_FEED {
            self.feed.pop_front();
        }
    }

    /// The wall clock, Unix seconds: where the right end of the ticks is.
    pub fn set_now(&mut self, now: u64) {
        self.axis.set_now(now);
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

    /// The devices, the last heard first.
    pub fn rows(&self) -> Vec<&DeviceRow> {
        let mut rows: Vec<&DeviceRow> = self.devices.iter().collect();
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

    /// How many messages were heard in the last day, from every device.
    pub fn heard(&self) -> usize {
        self.devices.iter().map(|row| self.messages(row)).sum()
    }

    fn day_ago(&self) -> u64 {
        self.axis.now().saturating_sub(HISTORY_S)
    }

    /// The latest `count` messages, the newest first, with when they
    /// began: of the selected device alone while one is.
    pub fn feed(&self, count: usize) -> Vec<&(u64, Message)> {
        let selected = self.selected.as_ref();
        let of_it = |(_, message): &&(u64, Message)| {
            selected.is_none_or(|device| *device == message.device)
        };
        self.feed.iter().rev().filter(of_it).take(count).collect()
    }

    pub fn known(&self) -> usize {
        self.devices.len()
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
        self.devices.iter().find(|row| row.device == *selected)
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
/// the check of its integrity left out.
pub fn summary(fields: &[(String, String)]) -> String {
    let parts = fields.iter().filter_map(|(name, value)| {
        if name == "mic" {
            return None;
        }
        if name == "battery_ok" {
            let state = if value == "0" { "low" } else { "ok" };
            return Some(format!("batt {state}"));
        }
        if name == "humidity" {
            return Some(format!("{value}%"));
        }
        let unit = UNITS
            .iter()
            .find(|(suffix, _)| name.ends_with(suffix))
            .map(|(_, unit)| *unit);
        Some(match unit {
            Some(unit) => format!("{value}{unit}"),
            None => format!("{name} {value}"),
        })
    });
    parts.collect::<Vec<_>>().join("  ")
}

/// `rtl_433`'s units, as the ends of its fields' names.
const UNITS: [(&str, &str); 20] = [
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
            center_hz: 433.92e6,
            rate: 300e3,
        };
        view.on_update(DecoderUpdate::Listening {
            center_hz: 433.92e6,
            rate: 300e3,
        });
        assert_eq!(view.link, listening);
        view.on_update(DecoderUpdate::Behind { lost_s: 2 });
        assert_eq!(view.behind_s, 2);
        view.on_update(DecoderUpdate::Stopped("gone".into()));
        assert_eq!(view.link, Link::Stopped("gone".into()));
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
    fn a_device_is_named_by_its_channel_and_id() {
        let mut device = message("Acurite-Tower", "3821", 0.0, &[]).device;
        assert_eq!(id_of(&device), "3821");
        device.channel = Some("A".into());
        assert_eq!(id_of(&device), "A/3821");
        device.id = None;
        assert_eq!(id_of(&device), "A");
    }
}
