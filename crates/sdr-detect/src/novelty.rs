//! The novelty detector: what is usual on a frequency at a time of day,
//! learnt from the signals heard and from where and when the app
//! listened, and whether an event is new against it (the plan's section
//! 12). Times are Unix milliseconds: the same time of day is a whole
//! number of days back, whatever the time zone.

use std::collections::{BTreeSet, HashMap};
use std::ops::RangeInclusive;
use std::time::Duration;

use crate::channel::MIN_ABOVE_DB;
use crate::detector::Event;

/// Frequencies are kept in cells this wide.
pub const CELL_HZ: f64 = 5_000.0;

/// Times of signals are kept in buckets this long.
pub const BUCKET_MS: u64 = 600_000;

/// The same time of day: this far either side of it.
pub const WINDOW_MS: u64 = 3_600_000;

pub const DAY_MS: u64 = 86_400_000;

/// The days before looked at: the week the database keeps.
pub const DAYS: u64 = 7;

/// Listened this long in all at a frequency, at the time of day, on the
/// days before: from then on its usual picture is known.
pub const ENOUGH_LISTENED_MS: u64 = 1_800_000;

/// A signal this close to one heard before is on its frequency: a
/// transmitter drifts, and the detector's width of a burst varies.
pub const NEAR_HZ: f64 = 5_000.0;

/// What counts as a signal is longer than this: one detector frame
/// (10 ms) above the threshold is mostly noise — on the device's LPD433
/// recording some 15 of those are 10 dB above the floor in 10 s, all
/// over the band, and in a few hours they would make every frequency
/// usual.
pub const MIN_DURATION: Duration = Duration::from_millis(15);

/// An event against what is usual on its frequency at its time of day.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict {
    /// The app has not listened there at that time of day long enough.
    Learning,
    /// Something was heard there at that time on a day before.
    Usual,
    /// The app listened there at that time on the days before, long
    /// enough, and heard nothing.
    New,
}

impl Verdict {
    /// As the database keeps it.
    pub fn code(self) -> i64 {
        match self {
            Verdict::Learning => 0,
            Verdict::Usual => 1,
            Verdict::New => 2,
        }
    }

    pub fn from_code(code: i64) -> Option<Verdict> {
        match code {
            0 => Some(Verdict::Learning),
            1 => Some(Verdict::Usual),
            2 => Some(Verdict::New),
            _ => None,
        }
    }
}

/// The app listened to this band over this time.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Listening {
    pub from_ms: u64,
    pub until_ms: u64,
    pub low_hz: f64,
    pub high_hz: f64,
}

impl Listening {
    fn covers(&self, hz: f64) -> bool {
        (self.low_hz..=self.high_hz).contains(&hz)
    }

    /// How long of `from..until` the app listened here.
    fn overlap_ms(&self, from: u64, until: u64) -> u64 {
        self.until_ms
            .min(until)
            .saturating_sub(self.from_ms.max(from))
    }
}

/// The cell `hz` is in.
pub fn cell(hz: f64) -> i64 {
    (hz / CELL_HZ).floor() as i64
}

/// The bucket `at_ms` is in.
pub fn bucket(at_ms: u64) -> u64 {
    at_ms / BUCKET_MS
}

/// Whether `event` takes part: strong enough, and longer than a frame.
/// The receiver's own spike is the caller's to leave out: only it knows
/// the band.
pub fn counts(event: &Event) -> bool {
    event.above_floor_db >= MIN_ABOVE_DB && event.duration > MIN_DURATION
}

/// What was heard where and when, and where and when the app listened.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Novelty {
    /// Per cell, the buckets a signal began in.
    heard: HashMap<i64, BTreeSet<u64>>,
    listened: Vec<Listening>,
}

impl Novelty {
    /// A signal in `low_hz..=high_hz` began at `at_ms`.
    pub fn hear(&mut self, at_ms: u64, low_hz: f64, high_hz: f64) {
        self.hear_cells(bucket(at_ms), cell(low_hz)..=cell(high_hz));
    }

    /// A signal over `cells` began in `bucket`: what the database hands
    /// over, made into cells and buckets already.
    pub fn hear_cells(&mut self, bucket: u64, cells: RangeInclusive<i64>) {
        for cell in cells {
            self.heard.entry(cell).or_default().insert(bucket);
        }
    }

    /// The app listened to a band, from then on.
    pub fn listen(&mut self, listening: Listening) {
        self.listened.push(listening);
    }

    /// The latest listening went on until `until_ms`.
    pub fn listened_until(&mut self, until_ms: u64) {
        if let Some(latest) = self.listened.last_mut() {
            latest.until_ms = latest.until_ms.max(until_ms);
        }
    }

    /// How long the app listened at `hz` around the time of day of
    /// `at_ms` on the days before.
    pub fn listened_ms(&self, hz: f64, at_ms: u64) -> u64 {
        windows(at_ms)
            .map(|(from, until)| {
                let spans = self.listened.iter().filter(|span| span.covers(hz));
                spans.map(|span| span.overlap_ms(from, until)).sum::<u64>()
            })
            .sum()
    }

    /// A signal in `low_hz..=high_hz` that began at `at_ms`, against
    /// what was heard near it at that time of day on the days before.
    pub fn judge(&self, at_ms: u64, low_hz: f64, high_hz: f64) -> Verdict {
        if self.listened_ms((low_hz + high_hz) / 2.0, at_ms) < ENOUGH_LISTENED_MS {
            return Verdict::Learning;
        }
        let cells = cell(low_hz - NEAR_HZ)..=cell(high_hz + NEAR_HZ);
        let heard = cells.filter_map(|cell| self.heard.get(&cell));
        let usual = heard.into_iter().any(|buckets| {
            windows(at_ms).any(|(from, until)| {
                let mut there = buckets.range(bucket(from)..=bucket(until));
                there.next().is_some()
            })
        });
        if usual { Verdict::Usual } else { Verdict::New }
    }

    /// How many times it was told of listening: those told after this
    /// many are told later.
    pub fn listenings(&self) -> usize {
        self.listened.len()
    }

    /// The listenings told from the `from`th on were timed by a clock
    /// `delta_ms` off: moves them.
    pub fn shift_listenings(&mut self, from: usize, delta_ms: i64) {
        for span in self.listened.iter_mut().skip(from) {
            span.from_ms = span.from_ms.saturating_add_signed(delta_ms);
            span.until_ms = span.until_ms.saturating_add_signed(delta_ms);
        }
    }

    /// Forgets everything.
    pub fn clear(&mut self) {
        *self = Novelty::default();
    }
}

/// The same time of day as `at_ms` on each of the days before:
/// `from..until` in Unix milliseconds.
fn windows(at_ms: u64) -> impl Iterator<Item = (u64, u64)> {
    (1..=DAYS).filter_map(move |days| {
        let then = at_ms.checked_sub(days * DAY_MS)?;
        Some((then.saturating_sub(WINDOW_MS), then + WINDOW_MS))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 2026-11-12 14:00:00 UTC.
    const AT: u64 = 1_794_492_000_000;
    const MINUTE: u64 = 60_000;
    const HOUR: u64 = 60 * MINUTE;

    fn band(from_ms: u64, until_ms: u64) -> Listening {
        Listening {
            from_ms,
            until_ms,
            low_hz: 432.72e6,
            high_hz: 435.12e6,
        }
    }

    /// The app listened at 433.92 MHz for an hour around 14:00 yesterday.
    fn listened_yesterday() -> Novelty {
        let mut novelty = Novelty::default();
        novelty.listen(band(AT - DAY_MS - 30 * MINUTE, AT - DAY_MS + 30 * MINUTE));
        novelty
    }

    #[test]
    fn listenings_timed_by_a_wrong_clock_are_moved_and_those_before_are_not() {
        let mut novelty = listened_yesterday();
        assert_eq!(novelty.listenings(), 1);
        // Today's hour, told by a clock a day behind: yesterday's again.
        novelty.listen(band(AT - DAY_MS - 30 * MINUTE, AT - DAY_MS + 30 * MINUTE));
        novelty.shift_listenings(1, DAY_MS as i64);
        // Both hours are before tomorrow; only yesterday's before today.
        assert_eq!(novelty.listened_ms(433.92e6, AT + DAY_MS), 2 * HOUR);
        assert_eq!(novelty.listened_ms(433.92e6, AT), HOUR);
    }

    #[test]
    fn a_frequency_nobody_listened_to_is_learning() {
        let novelty = Novelty::default();
        assert_eq!(novelty.judge(AT, 433.42e6, 433.43e6), Verdict::Learning);
    }

    #[test]
    fn silence_where_the_app_listened_long_enough_makes_a_signal_new() {
        let novelty = listened_yesterday();
        assert_eq!(novelty.judge(AT, 433.42e6, 433.43e6), Verdict::New);
    }

    #[test]
    fn a_signal_heard_there_at_that_time_on_a_day_before_is_usual() {
        let mut novelty = listened_yesterday();
        // Yesterday at 14:20, 3 kHz lower and narrower.
        novelty.hear(AT - DAY_MS + 20 * MINUTE, 433.419e6, 433.425e6);
        assert_eq!(novelty.judge(AT, 433.42e6, 433.43e6), Verdict::Usual);
        // A week ago is a day before too.
        let mut novelty = listened_yesterday();
        novelty.hear(AT - 7 * DAY_MS + 50 * MINUTE, 433.42e6, 433.43e6);
        assert_eq!(novelty.judge(AT, 433.42e6, 433.43e6), Verdict::Usual);
    }

    #[test]
    fn a_signal_heard_elsewhere_or_at_another_time_of_day_leaves_it_new() {
        let mut novelty = listened_yesterday();
        // 30 kHz away.
        novelty.hear(AT - DAY_MS, 433.45e6, 433.46e6);
        // Yesterday at 16:30, and today at 13:00: neither the time of day
        // nor a day before.
        novelty.hear(AT - DAY_MS + 2 * HOUR + 30 * MINUTE, 433.42e6, 433.43e6);
        novelty.hear(AT - HOUR, 433.42e6, 433.43e6);
        // Eight days ago: older than the week.
        novelty.hear(AT - 8 * DAY_MS, 433.42e6, 433.43e6);
        assert_eq!(novelty.judge(AT, 433.42e6, 433.43e6), Verdict::New);
    }

    #[test]
    fn learning_takes_half_an_hour_listened_at_that_time_on_the_days_before() {
        let mut novelty = Novelty::default();
        // 20 minutes the day before yesterday, 9 today an hour ago: not
        // enough, today is no day before.
        novelty.listen(band(AT - 2 * DAY_MS, AT - 2 * DAY_MS + 20 * MINUTE));
        novelty.listen(band(AT - HOUR, AT - 51 * MINUTE));
        assert_eq!(novelty.listened_ms(433.92e6, AT), 20 * MINUTE);
        assert_eq!(novelty.judge(AT, 433.42e6, 433.43e6), Verdict::Learning);
        // 10 more yesterday, of 20 that end 50 minutes before the time of day.
        novelty.listen(band(AT - DAY_MS - 70 * MINUTE, AT - DAY_MS - 50 * MINUTE));
        assert_eq!(novelty.listened_ms(433.92e6, AT), 30 * MINUTE);
        assert_eq!(novelty.judge(AT, 433.42e6, 433.43e6), Verdict::New);
    }

    #[test]
    fn only_listening_that_covered_the_frequency_counts() {
        let mut novelty = Novelty::default();
        novelty.listen(Listening {
            low_hz: 445.0e6,
            high_hz: 447.4e6,
            ..band(AT - DAY_MS - HOUR, AT - DAY_MS + HOUR)
        });
        assert_eq!(novelty.listened_ms(433.92e6, AT), 0);
        assert_eq!(novelty.listened_ms(446.0e6, AT), 2 * HOUR);
        assert_eq!(novelty.judge(AT, 433.42e6, 433.43e6), Verdict::Learning);
    }

    #[test]
    fn the_latest_listening_goes_on() {
        let mut novelty = Novelty::default();
        novelty.listen(band(AT - DAY_MS - HOUR, AT - DAY_MS - HOUR));
        novelty.listened_until(AT - DAY_MS - 20 * MINUTE);
        assert_eq!(novelty.listened_ms(433.92e6, AT), 40 * MINUTE);
        // Never back.
        novelty.listened_until(AT - DAY_MS - 50 * MINUTE);
        assert_eq!(novelty.listened_ms(433.92e6, AT), 40 * MINUTE);
    }

    #[test]
    fn what_the_database_hands_over_as_cells_is_heard_as_signals_are() {
        let mut heard = listened_yesterday();
        heard.hear(AT - DAY_MS, 433.42e6, 433.43e6);
        let mut handed = listened_yesterday();
        let cells = cell(433.42e6)..=cell(433.43e6);
        handed.hear_cells(bucket(AT - DAY_MS), cells);
        assert_eq!(handed, heard);
    }

    #[test]
    fn clearing_forgets_both() {
        let mut novelty = listened_yesterday();
        novelty.hear(AT - DAY_MS, 433.42e6, 433.43e6);
        novelty.clear();
        assert_eq!(novelty, Novelty::default());
    }

    #[test]
    fn a_signal_counts_from_10_db_and_longer_than_a_frame() {
        let event = |above_floor_db: f32, ms: u64| Event {
            start: Duration::ZERO,
            duration: Duration::from_millis(ms),
            low_hz: 433.42e6,
            high_hz: 433.43e6,
            peak_hz: 433.425e6,
            peak_dbfs: -50.0,
            above_floor_db,
            novelty: None,
        };
        assert!(counts(&event(10.0, 20)));
        assert!(!counts(&event(9.9, 20)));
        // One detector frame: 10.24 ms at 2.4 MS/s.
        assert!(!counts(&event(30.0, 10)));
    }

    #[test]
    fn verdicts_keep_their_codes() {
        for verdict in [Verdict::Learning, Verdict::Usual, Verdict::New] {
            assert_eq!(Verdict::from_code(verdict.code()), Some(verdict));
        }
        assert_eq!(Verdict::from_code(7), None);
    }
}
