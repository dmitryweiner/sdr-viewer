//! The channel strip's state: the channels, how busy each was in every
//! second of the last hours, and the selection. Fed with the detector's
//! events; all times are stream time.

use std::collections::VecDeque;
use std::ops::Range;
use std::time::Duration;

use sdr_detect::{Channel, Channels, Event};

use crate::kind::{Answer, Carried, Kind, Question};
use crate::log::is_new;
use crate::period::{Analysis, Bursts, Period};

/// Seconds of occupancy kept per channel: what the coarsest scale shows
/// on the widest screen.
pub const HISTORY_S: u64 = 4 * 3600;

/// Seconds a column of the strip can stand for.
pub const SCALES: [u64; 4] = [1, 10, 60, 300];

/// An event still going on makes a channel once it has lasted this long:
/// by then its band is what it will be. A carrier that never ends would
/// otherwise never get one.
pub const OPEN_LONG_ENOUGH: Duration = Duration::from_secs(1);

/// Channels judged at a time, and how often at most: each costs the
/// worker the narrowing of a whole second of the band.
const JUDGED_AT_ONCE: usize = 4;
const JUDGED_EVERY: Duration = Duration::from_secs(1);

/// How busy one channel was, second by second.
#[derive(Debug, Clone, Default)]
struct Occupancy {
    /// Milliseconds of signal in each second, the oldest first.
    busy_ms: VecDeque<u16>,
    /// Whether a signal judged new was on in each of those seconds.
    new: VecDeque<bool>,
    /// How many of them are.
    new_seconds: usize,
    /// The second of the stream the first of them is.
    first: u64,
    /// When its latest event ended.
    last_end: Option<Duration>,
    /// When it had a signal, to the detector's step: what its period is
    /// read from.
    bursts: Bursts,
    /// Its period as last worked out.
    period: Option<Period>,
    /// What it carries, as far as it is told.
    carried: Carried,
}

impl Occupancy {
    /// A signal from `start` to `end`, judged `new` or not.
    fn add(&mut self, start: Duration, end: Duration, new: bool) {
        self.last_end = Some(self.last_end.map_or(end, |last| last.max(end)));
        let (start_ms, end_ms) = (start.as_millis() as u64, end.as_millis() as u64);
        self.bursts.add(start_ms, end_ms);
        if self.busy_ms.is_empty() {
            self.first = start_ms / 1000;
        }
        let last_second = end_ms.saturating_sub(1) / 1000;
        while self.first + (self.busy_ms.len() as u64) <= last_second {
            self.busy_ms.push_back(0);
            self.new.push_back(false);
        }
        while self.busy_ms.len() as u64 > HISTORY_S {
            self.busy_ms.pop_front();
            if self.new.pop_front() == Some(true) {
                self.new_seconds -= 1;
            }
            self.first += 1;
        }
        for second in (start_ms / 1000).max(self.first)..=last_second {
            let from = start_ms.max(second * 1000);
            let to = end_ms.min((second + 1) * 1000);
            let slot = &mut self.busy_ms[(second - self.first) as usize];
            // Two events of one channel may overlap; a second is no
            // busier than full.
            *slot = (u64::from(*slot) + to.saturating_sub(from)).min(1000) as u16;
            let was_new = &mut self.new[(second - self.first) as usize];
            if new && !*was_new {
                *was_new = true;
                self.new_seconds += 1;
            }
        }
    }

    /// Whether a new signal was on in any of these seconds.
    fn new_in(&self, seconds: Range<u64>) -> bool {
        let from = seconds.start.max(self.first) - self.first;
        let to = (seconds.end.max(self.first) - self.first).min(self.new.len() as u64);
        (from..to).any(|slot| self.new[slot as usize])
    }

    /// Milliseconds of signal in these seconds of the stream.
    fn busy_ms(&self, seconds: Range<u64>) -> u64 {
        let from = seconds.start.max(self.first) - self.first;
        let to = (seconds.end.max(self.first) - self.first).min(self.busy_ms.len() as u64);
        (from..to)
            .map(|slot| u64::from(self.busy_ms[slot as usize]))
            .sum()
    }
}

/// What the file of channels is to be told.
#[derive(Debug, Clone, PartialEq)]
pub enum Change {
    /// A channel was made here: add it.
    Made(Channel),
    /// The channels made by the app are let go: remove them, but for
    /// these, which have a signal on.
    ForgetMade { keep: Vec<Channel> },
}

/// A receiver's band: where its own spike is.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Band {
    center_hz: f64,
    sample_rate: u32,
    /// The stream time of the first frame seen of it.
    since: Duration,
}

/// A row of the strip.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Row<'a> {
    pub channel: &'a Channel,
    /// Its number among all channels: what the other questions take.
    pub index: usize,
}

#[derive(Default)]
pub struct ChannelsView {
    channels: Channels,
    /// One per channel, in the channels' order.
    history: Vec<Occupancy>,
    /// The events going on now: the channel and when it began.
    open: Vec<(usize, Duration)>,
    /// The stream time of the latest frame: the right edge of the strip.
    now: Duration,
    scale: usize,
    /// The selected channel, by its number.
    selected: Option<usize>,
    /// What has changed here and is not yet handed over to the file.
    changes: Vec<Change>,
    /// The band being received, and the one before it: events come a
    /// moment after the frames, the last of a band after a retune.
    band: Option<Band>,
    band_before: Option<Band>,
    /// The channel whose period is worked out next: one a frame.
    period_next: usize,
    /// Only the channels with something new have rows.
    only_new: bool,
    /// Questions are on their way to the worker, and when they went.
    asking: bool,
    asked: Option<Duration>,
}

impl ChannelsView {
    /// Starts from the channels of the user's file.
    pub fn new(channels: Vec<Channel>) -> Self {
        // Not every one of the file is taken: a history for each that is.
        let channels = Channels::new(channels);
        ChannelsView {
            history: vec![Occupancy::default(); channels.list().len()],
            channels,
            ..ChannelsView::default()
        }
    }

    fn admit(&mut self, event: &Event) -> Option<usize> {
        let (index, made) = self.channels.admit(event)?;
        if made {
            self.history.push(Occupancy::default());
            let made = self.channels.list()[index].clone();
            self.changes.push(Change::Made(made));
        }
        Some(index)
    }

    /// Whether `event` is the receiver's own spike (`Event::is_spike_of`)
    /// of the band it began in.
    fn is_spike(&self, event: &Event) -> bool {
        let band = match (self.band, self.band_before) {
            (Some(band), _) if event.start >= band.since => band,
            (Some(_), Some(before)) => before,
            _ => return false,
        };
        event.is_spike_of(band.center_hz, band.sample_rate)
    }

    /// Takes the band and the stream time of a frame.
    pub fn on_frame(&mut self, time: Duration, center_hz: f64, sample_rate: u32) {
        let same = |band: &Band| band.center_hz == center_hz && band.sample_rate == sample_rate;
        if !self.band.as_ref().is_some_and(same) {
            self.band_before = self.band;
            self.band = Some(Band {
                center_hz,
                sample_rate,
                since: time,
            });
        }
        self.set_now(time);
        // A period costs a few FFTs: the channels take turns.
        if !self.history.is_empty() {
            self.period_next = (self.period_next + 1) % self.history.len();
            self.refresh_period(self.period_next);
        }
    }

    /// The starts, in milliseconds, of the events going on in a channel.
    fn going(&self, index: usize) -> Vec<u64> {
        let open = self.open.iter().filter(|(of, _)| *of == index);
        open.map(|(_, start)| start.as_millis() as u64).collect()
    }

    fn refresh_period(&mut self, index: usize) {
        let period = if self.channels.list()[index].hidden {
            None
        } else {
            let now_ms = self.now.as_millis() as u64;
            self.history[index]
                .bursts
                .period(&self.going(index), now_ms)
        };
        self.history[index].period = period;
    }

    /// Works out every channel's period as of now; frames do it for one
    /// channel each.
    pub fn refresh_periods(&mut self) {
        for index in 0..self.history.len() {
            self.refresh_period(index);
        }
    }

    /// Works out the selected channel's period as of now.
    pub fn refresh_selected_period(&mut self) {
        if let Some(index) = self.selected {
            self.refresh_period(index);
        }
    }

    /// The period of channel `index` as last worked out, if it has one
    /// for sure.
    pub fn period(&self, index: usize) -> Option<Period> {
        self.history[index].period
    }

    /// What repeats in channel `index` in range `scale` of the delays,
    /// as of now.
    pub fn analysis(&self, index: usize, scale: usize) -> Analysis {
        let now_ms = self.now.as_millis() as u64;
        self.history[index]
            .bursts
            .analyse(&self.going(index), now_ms, scale)
    }

    /// Whether `X` would let the channel go: made by the app (no name,
    /// not hidden) and silent now.
    fn idle_made(&self, index: usize) -> bool {
        let channel = &self.channels.list()[index];
        channel.name.is_none() && !channel.hidden && !self.active(index)
    }

    /// Lets go of the channels the app made that are silent now, with
    /// what was counted on them; the user's — named or hidden — stay, and
    /// so do those with a signal on. Says how many went.
    pub fn forget_made(&mut self) -> usize {
        let list = self.channels.list().to_vec();
        let stays: Vec<bool> = (0..list.len())
            .map(|index| !self.idle_made(index))
            .collect();
        // The channels' numbers change: where each one goes.
        let mut next = 0;
        let moved: Vec<Option<usize>> = stays
            .iter()
            .map(|&stays| {
                stays.then(|| {
                    next += 1;
                    next - 1
                })
            })
            .collect();
        let mut keep = stays.iter();
        self.history.retain(|_| *keep.next().unwrap_or(&true));
        let kept = list.iter().zip(&stays).filter(|(_, stays)| **stays);
        let channels: Vec<Channel> = kept.map(|(channel, _)| channel.clone()).collect();
        let gone = list.len() - channels.len();
        let open = std::mem::take(&mut self.open).into_iter();
        self.open = open
            .filter_map(|(index, start)| Some((moved[index]?, start)))
            .collect();
        self.selected = None;
        // Those that stay without a name: the file is told, or it would
        // take them for let go too.
        let unnamed = |channel: &&Channel| channel.name.is_none() && !channel.hidden;
        let keep: Vec<Channel> = channels.iter().filter(unnamed).cloned().collect();
        let stays_made = |change: &Change| match change {
            Change::Made(made) => keep.contains(made),
            Change::ForgetMade { .. } => true,
        };
        self.changes.retain(stays_made);
        self.changes.push(Change::ForgetMade { keep });
        self.channels = Channels::new(channels);
        gone
    }

    /// Counts events that have ended. The stream has come at least as
    /// far as their ends.
    pub fn on_events(&mut self, events: &[Event]) {
        for event in events {
            self.set_now(event.start + event.duration);
            if self.is_spike(event) {
                continue;
            }
            let Some(index) = self.admit(event) else {
                continue;
            };
            let end = event.start + event.duration;
            self.history[index].add(event.start, end, is_new(event));
            self.history[index].carried.on_signal(event);
            // It is no longer going on, whatever the last word was.
            self.open.retain(|&open| open != (index, event.start));
        }
    }

    /// Takes the events going on now in place of those before.
    pub fn set_open(&mut self, open: &[Event]) {
        self.open.clear();
        for event in open {
            if self.is_spike(event) {
                continue;
            }
            let index = if event.duration >= OPEN_LONG_ENOUGH {
                self.admit(event)
            } else {
                self.channels.find(event.center_hz())
            };
            if let Some(index) = index {
                self.open.push((index, event.start));
                self.history[index].carried.on_signal(event);
            }
        }
    }

    /// The seconds of the channels' signals to be judged now, if any:
    /// what each carries is told of them. No more are asked for before
    /// they are answered.
    pub fn questions(&mut self) -> Vec<Question> {
        let now = self.now;
        if self.asking || self.asked.is_some_and(|asked| now < asked + JUDGED_EVERY) {
            return Vec::new();
        }
        let list = self.channels.list().iter().zip(&mut self.history);
        let mut asked: Vec<(&mut Carried, Question)> = list
            .filter(|(channel, _)| !channel.hidden)
            .filter_map(|(_, history)| {
                let question = history.carried.question(now)?;
                Some((&mut history.carried, question))
            })
            .collect();
        // The most urgent first.
        asked.sort_by(|(a, _), (b, _)| {
            let ((tries_a, level_a), (tries_b, level_b)) = (a.urgency(), b.urgency());
            tries_b.cmp(&tries_a).then(level_b.total_cmp(&level_a))
        });
        asked.truncate(JUDGED_AT_ONCE);
        for (carried, question) in &mut asked {
            carried.ask(question);
        }
        let questions: Vec<Question> = asked.into_iter().map(|(_, question)| question).collect();
        if !questions.is_empty() {
            (self.asking, self.asked) = (true, Some(now));
        }
        questions
    }

    /// What was told of the seconds asked about.
    pub fn on_answers(&mut self, answers: &[Answer]) {
        self.asking = false;
        for answer in answers {
            if let Some(index) = self.channels.find(answer.question.hz) {
                self.history[index].carried.on_answer(answer);
            }
        }
    }

    /// What channel `index` carries, once it is told.
    pub fn kind(&self, index: usize) -> Option<Kind> {
        self.history[index].carried.told()
    }

    /// Whether channel `index` was judged, told or not.
    pub fn judged(&self, index: usize) -> bool {
        self.history[index].carried.judged()
    }

    /// Where to tune to hear channel `index`, once it is told.
    pub fn heard_hz(&self, index: usize) -> Option<f64> {
        self.history[index].carried.hz()
    }

    /// The stream time the strip ends at: of the latest frame, or later
    /// if an event is known to have ended later. Never goes back.
    pub fn set_now(&mut self, now: Duration) {
        self.now = self.now.max(now);
    }

    /// What has changed since the last call: for the file.
    pub fn take_changes(&mut self) -> Vec<Change> {
        std::mem::take(&mut self.changes)
    }

    /// Every channel, hidden ones too, by its number.
    pub fn list(&self) -> &[Channel] {
        self.channels.list()
    }

    /// How many channels `X` would let go.
    pub fn made(&self) -> usize {
        let all = 0..self.channels.list().len();
        all.filter(|&index| self.idle_made(index)).count()
    }

    /// Whether a signal judged new was on channel `index` in the hours
    /// the strip keeps.
    pub fn has_new(&self, index: usize) -> bool {
        self.history[index].new_seconds > 0
    }

    /// The channels with a row that have something new.
    pub fn with_new(&self) -> usize {
        let list = self.channels.list().iter().enumerate();
        let shown = list.filter(|(_, channel)| !channel.hidden);
        shown.filter(|(index, _)| self.has_new(*index)).count()
    }

    pub fn only_new(&self) -> bool {
        self.only_new
    }

    /// Only the channels with something new have rows, or all again. A
    /// selected channel left without a row gives way to the first row.
    pub fn toggle_only_new(&mut self) {
        self.only_new = !self.only_new;
        if self.selected.is_some() && self.selected_row().is_none() {
            self.selected = self.rows().first().map(|row| row.index);
        }
    }

    /// The rows from the lowest frequency up; hidden channels have none,
    /// nor those without anything new while only those are asked for.
    pub fn rows(&self) -> Vec<Row<'_>> {
        let list = self.channels.list().iter().enumerate();
        let mut rows: Vec<Row> = list
            .filter(|(index, channel)| !channel.hidden && (!self.only_new || self.has_new(*index)))
            .map(|(index, channel)| Row { channel, index })
            .collect();
        rows.sort_by(|a, b| a.channel.center_hz.total_cmp(&b.channel.center_hz));
        rows
    }

    pub fn seconds_per_column(&self) -> u64 {
        SCALES[self.scale]
    }

    /// Fewer seconds to a column.
    pub fn zoom_in(&mut self) {
        self.scale = self.scale.saturating_sub(1);
    }

    pub fn zoom_out(&mut self) {
        self.scale = (self.scale + 1).min(SCALES.len() - 1);
    }

    /// Milliseconds channel `index` was busy between two moments, the
    /// first a whole second: what has ended, and what is still going on.
    fn busy_ms(&self, index: usize, from_s: u64, to: Duration) -> u64 {
        let to_ms = to.as_millis() as u64;
        let ended = self.history[index].busy_ms(from_s..to_ms.div_ceil(1000));
        let open = self.open.iter().filter(|(of, _)| *of == index);
        let going: u64 = open
            .map(|(_, start)| to_ms.saturating_sub((start.as_millis() as u64).max(from_s * 1000)))
            .sum();
        ended + going
    }

    /// The column, counted from the stream's start, that the latest
    /// moment before now falls in: at a whole second the newest column
    /// is the one just filled, not an empty one.
    fn newest_column(&self) -> u64 {
        (self.now.as_millis() as u64).saturating_sub(1) / 1000 / self.seconds_per_column()
    }

    /// The share of each of `columns` columns channel `index` was busy,
    /// the oldest first and the one still filling last; nothing for a
    /// column from before the stream began. Columns begin at whole
    /// multiples of the scale, so a bar never changes once its column is
    /// full.
    pub fn cells(&self, index: usize, columns: usize) -> Vec<Option<f32>> {
        self.spans(columns)
            .into_iter()
            .map(|span| {
                let (from, to) = span?;
                let span_ms = (to.as_millis() as u64 - from * 1000).max(1);
                let busy = self.busy_ms(index, from, to);
                Some((busy as f32 / span_ms as f32).min(1.0))
            })
            .collect()
    }

    /// Whether a signal judged new was on channel `index` in each of
    /// `columns` columns, as `cells` has them. One still going on is not
    /// judged yet.
    pub fn news(&self, index: usize, columns: usize) -> Vec<bool> {
        let spans = self.spans(columns).into_iter();
        spans
            .map(|span| {
                span.is_some_and(|(from, to)| {
                    let to_s = (to.as_millis() as u64).div_ceil(1000);
                    self.history[index].new_in(from..to_s)
                })
            })
            .collect()
    }

    /// The time of each of `columns` columns, the oldest first: from a
    /// whole second, to a moment no later than now; nothing for a column
    /// from before the stream began.
    fn spans(&self, columns: usize) -> Vec<Option<(u64, Duration)>> {
        let scale = self.seconds_per_column();
        let newest = self.newest_column();
        (0..columns as u64)
            .map(|column| {
                let column = (newest + 1 + column).checked_sub(columns as u64)?;
                let from = column * scale;
                Some((from, Duration::from_secs(from + scale).min(self.now)))
            })
            .collect()
    }

    /// How far back `columns` columns reach from now, at most to the
    /// stream's start.
    pub fn window(&self, columns: usize) -> Duration {
        let scale = self.seconds_per_column();
        let first = (self.newest_column() + 1).saturating_sub(columns as u64) * scale;
        self.now.saturating_sub(Duration::from_secs(first))
    }

    /// The share of the last `columns` columns' time the channel was busy.
    pub fn share(&self, index: usize, columns: usize) -> f32 {
        let window = self.window(columns);
        let from = self.now.saturating_sub(window).as_secs();
        let busy = self.busy_ms(index, from, self.now);
        (busy as f32 / window.as_millis().max(1) as f32).min(1.0)
    }

    /// Whether a signal is on the channel now.
    pub fn active(&self, index: usize) -> bool {
        self.open.iter().any(|(of, _)| *of == index)
    }

    /// How long ago the channel's latest signal ended; nothing if it
    /// never had one.
    pub fn quiet_for(&self, index: usize) -> Option<Duration> {
        let end = self.history[index].last_end?;
        Some(self.now.saturating_sub(end))
    }

    /// The selected channel.
    pub fn selected(&self) -> Option<&Channel> {
        self.selected.map(|index| &self.channels.list()[index])
    }

    /// The selected channel's number.
    pub fn selected_index(&self) -> Option<usize> {
        self.selected
    }

    /// Selects channel `index`, if it has a row.
    pub fn select(&mut self, index: usize) {
        if self.rows().iter().any(|row| row.index == index) {
            self.selected = Some(index);
        }
    }

    /// The row the selection is on.
    pub fn selected_row(&self) -> Option<usize> {
        let selected = self.selected?;
        self.rows().iter().position(|row| row.index == selected)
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
        self.selected = Some(rows[row].index);
    }

    pub fn release(&mut self) {
        self.selected = None;
    }
}

/// "45 s", "12 m", "3.5 h": a stretch of time at a glance.
pub fn format_ago(time: Duration) -> String {
    let seconds = time.as_secs();
    if seconds < 100 {
        format!("{seconds} s")
    } else if seconds < 6000 {
        format!("{} m", seconds / 60)
    } else {
        format!("{:.1} h", seconds as f64 / 3600.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sdr_decode::listen::Mode;
    use sdr_dsp::modulation::{Modulation, Told};

    fn event(start_ms: u64, duration_ms: u64, center_hz: f64) -> Event {
        Event {
            start: Duration::from_millis(start_ms),
            duration: Duration::from_millis(duration_ms),
            low_hz: center_hz - 4_500.0,
            high_hz: center_hz + 4_500.0,
            peak_hz: center_hz,
            peak_dbfs: -40.0,
            above_floor_db: 20.0,
            novelty: None,
        }
    }

    fn secs(seconds: u64) -> Duration {
        Duration::from_secs(seconds)
    }

    fn shares(view: &ChannelsView, index: usize, columns: usize) -> Vec<Option<f32>> {
        let round = |share: f32| (share * 1000.0).round() / 1000.0;
        let cells = view.cells(index, columns).into_iter();
        cells.map(|cell| cell.map(round)).collect()
    }

    #[test]
    fn events_make_channels_and_rows_run_up_the_band() {
        let mut view = ChannelsView::new(vec![Channel {
            name: Some("mine".into()),
            center_hz: 433.3e6,
            width_hz: 25e3,
            hidden: false,
        }]);
        view.on_events(&[
            event(0, 40, 433.5e6),
            event(100, 40, 433.1e6),
            event(200, 40, 433.5e6),
            event(300, 40, 433.305e6),
        ]);
        let rows = view.rows();
        let centers: Vec<f64> = rows.iter().map(|row| row.channel.center_hz).collect();
        assert_eq!(centers, [433.1e6, 433.3e6, 433.5e6]);
        assert_eq!(rows[1].index, 0);
        assert_eq!(rows[1].channel.name.as_deref(), Some("mine"));
        // Only what was made here is to be saved, and once.
        let changes = view.take_changes();
        assert_eq!(changes.len(), 2);
        assert!(matches!(&changes[0], Change::Made(made) if made.center_hz == 433.5e6));
        assert!(view.take_changes().is_empty());
    }

    #[test]
    fn a_channel_of_the_file_that_filled_the_band_leaves_nothing_behind() {
        let of = |center_hz: f64, width_hz: f64| Channel {
            name: None,
            center_hz,
            width_hz,
            hidden: false,
        };
        let mut view = ChannelsView::new(vec![
            of(445.794e6, 30.5e3),
            of(446.149e6, 2_400e3),
            of(444.914e6, 10e3),
        ]);
        view.on_events(&[event(0, 1_500, 445.962e6)]);
        // Every channel's period has its turn.
        for frame in 0..10 {
            view.on_frame(secs(2 + frame), 446.1e6, 2_400_000);
        }
        view.refresh_periods();
        assert_eq!(view.rows().len(), 3);
        // What was heard is counted where it was.
        assert!(view.quiet_for(2).is_some() && view.quiet_for(1).is_none());
        assert_eq!(view.list()[2].center_hz, 445.962e6);
    }

    #[test]
    fn a_hidden_channel_has_no_row() {
        let mut view = ChannelsView::new(vec![Channel {
            name: None,
            center_hz: 433.92e6,
            width_hz: 10e3,
            hidden: true,
        }]);
        view.on_events(&[event(0, 5000, 433.92e6)]);
        assert!(view.rows().is_empty());
        assert!(view.take_changes().is_empty());
        view.move_selection(1);
        assert_eq!(view.selected(), None);
    }

    #[test]
    fn a_column_is_the_share_of_its_time_the_channel_was_busy() {
        let mut view = ChannelsView::default();
        // 40 ms in second 0; 1.5 s across seconds 2 and 3.
        view.on_events(&[event(500, 40, 433.5e6), event(2250, 1500, 433.5e6)]);
        view.set_now(secs(5));
        assert_eq!(
            shares(&view, 0, 8),
            [
                None,
                None,
                None,
                Some(0.04),
                Some(0.0),
                Some(0.75),
                Some(0.75),
                // Second 4, the latest.
                Some(0.0),
            ]
        );
        assert_eq!(view.window(8), secs(5));
        assert!((view.share(0, 8) - 1.54 / 5.0).abs() < 1e-3);
        assert_eq!(view.window(3), secs(3));
        assert!((view.share(0, 3) - 1.5 / 3.0).abs() < 1e-3);
        assert_eq!(view.quiet_for(0), Some(Duration::from_millis(1250)));
    }

    #[test]
    fn an_ended_event_moves_now_to_its_end() {
        let mut view = ChannelsView::default();
        view.set_now(secs(1));
        view.on_events(&[event(900, 400, 433.5e6)]);
        assert_eq!(view.window(10), Duration::from_millis(1300));
        assert_eq!(shares(&view, 0, 2), [Some(0.1), Some(1.0)]);
        view.set_now(secs(1));
        assert_eq!(view.window(10), Duration::from_millis(1300));
    }

    #[test]
    fn coarser_columns_begin_at_multiples_of_the_scale() {
        let mut view = ChannelsView::default();
        view.on_events(&[event(8_000, 4_000, 433.5e6)]);
        view.set_now(Duration::from_millis(25_000));
        view.zoom_out();
        assert_eq!(view.seconds_per_column(), 10);
        // 0–10 s, 10–20 s, and 5 s of 20–30 s.
        assert_eq!(shares(&view, 0, 4), [None, Some(0.2), Some(0.2), Some(0.0)]);
        assert_eq!(view.window(4), secs(25));
        assert_eq!(view.window(2), secs(15));
        for _ in 0..10 {
            view.zoom_out();
        }
        assert_eq!(view.seconds_per_column(), 300);
        for _ in 0..10 {
            view.zoom_in();
        }
        assert_eq!(view.seconds_per_column(), 1);
    }

    #[test]
    fn an_event_still_on_fills_its_channel_up_to_now() {
        let mut view = ChannelsView::default();
        view.on_events(&[event(0, 40, 433.5e6)]);
        view.set_now(Duration::from_millis(3500));
        assert!(!view.active(0));
        view.set_open(&[event(1500, 1900, 433.5e6)]);
        assert!(view.active(0));
        assert_eq!(
            shares(&view, 0, 4),
            [Some(0.04), Some(0.5), Some(1.0), Some(1.0)]
        );
        assert!((view.share(0, 4) - 2.04 / 3.5).abs() < 1e-3);
        // When it ends it is counted once.
        view.on_events(&[event(1500, 2000, 433.5e6)]);
        assert!(!view.active(0));
        view.set_now(secs(4));
        assert_eq!(shares(&view, 0, 2), [Some(1.0), Some(0.5)]);
        assert_eq!(view.quiet_for(0), Some(Duration::from_millis(500)));
    }

    #[test]
    fn an_event_that_lasts_makes_its_channel_before_it_ends() {
        let mut view = ChannelsView::default();
        view.set_now(secs(2));
        view.set_open(&[event(0, 900, 433.5e6)]);
        assert!(view.rows().is_empty());
        view.set_open(&[event(0, 1000, 433.5e6)]);
        assert_eq!(view.rows().len(), 1);
        assert_eq!(view.take_changes().len(), 1);
        assert_eq!(shares(&view, 0, 2), [Some(1.0), Some(1.0)]);
        assert_eq!(view.quiet_for(0), None);
    }

    #[test]
    fn only_the_last_hours_are_kept() {
        let mut view = ChannelsView::default();
        view.on_events(&[event(0, 500, 433.5e6)]);
        let late = (HISTORY_S + 100) * 1000;
        view.on_events(&[event(late, 500, 433.5e6)]);
        assert_eq!(view.history[0].busy_ms.len() as u64, HISTORY_S);
        assert_eq!(view.history[0].busy_ms(0..u64::MAX), 500);
        // An event from before what is kept changes nothing.
        view.on_events(&[event(10_000, 500, 433.5e6)]);
        assert_eq!(view.history[0].busy_ms(0..u64::MAX), 500);
    }

    fn new(event: Event) -> Event {
        Event {
            novelty: Some(sdr_detect::Verdict::New),
            ..event
        }
    }

    #[test]
    fn a_new_event_marks_its_channel_and_the_columns_it_was_in() {
        let mut view = ChannelsView::default();
        view.on_events(&[
            event(500, 40, 433.5e6),
            new(event(2_250, 1_500, 433.5e6)),
            event(300, 40, 434.2e6),
            Event {
                novelty: Some(sdr_detect::Verdict::Usual),
                ..event(1_300, 40, 434.2e6)
            },
        ]);
        view.set_now(secs(5));
        assert!(view.has_new(0));
        assert!(!view.has_new(1));
        assert_eq!(view.with_new(), 1);
        // The first column is from before the stream began.
        assert_eq!(view.news(0, 6), [false, false, false, true, true, false]);
        assert_eq!(view.news(1, 6), [false; 6]);
        // Ten seconds a column: the one that holds it.
        view.zoom_out();
        assert_eq!(view.news(0, 3), [false, false, true]);
    }

    #[test]
    fn n_leaves_only_the_channels_with_something_new() {
        let mut view = ChannelsView::default();
        view.on_events(&[
            event(0, 40, 433.5e6),
            new(event(100, 40, 433.6e6)),
            event(200, 40, 433.7e6),
            new(event(300, 40, 433.8e6)),
        ]);
        view.move_selection(1);
        view.move_selection(1);
        assert_eq!(view.selected_index(), Some(1));
        assert!(!view.only_new());
        view.toggle_only_new();
        assert!(view.only_new());
        let rows: Vec<usize> = view.rows().iter().map(|row| row.index).collect();
        assert_eq!(rows, [1, 3]);
        assert_eq!(view.with_new(), 2);
        // The selected channel is still shown and stays selected.
        assert_eq!(view.selected_row(), Some(0));
        view.toggle_only_new();
        view.move_selection(1);
        assert_eq!(view.selected_index(), Some(2));
        // One that is not shown gives way to the first that is.
        view.toggle_only_new();
        assert_eq!(view.selected_index(), Some(1));
    }

    #[test]
    fn the_mark_goes_with_the_hours_the_strip_keeps() {
        let mut view = ChannelsView::default();
        view.on_events(&[new(event(0, 500, 433.5e6))]);
        assert!(view.has_new(0));
        let late = (HISTORY_S + 100) * 1000;
        view.on_events(&[event(late, 500, 433.5e6)]);
        assert!(!view.has_new(0));
        assert_eq!(view.with_new(), 0);
    }

    #[test]
    fn overlapping_events_do_not_make_a_second_busier_than_full() {
        let mut view = ChannelsView::default();
        view.on_events(&[event(0, 1000, 433.5e6), event(200, 600, 433.502e6)]);
        view.set_now(secs(1));
        assert_eq!(shares(&view, 0, 2), [None, Some(1.0)]);
    }

    #[test]
    fn the_selection_stays_on_its_channel_when_rows_come_in_before_it() {
        let mut view = ChannelsView::default();
        view.move_selection(1);
        assert_eq!(view.selected_row(), None);
        view.on_events(&[event(0, 40, 433.5e6), event(0, 40, 433.7e6)]);
        view.move_selection(1);
        assert_eq!(view.selected_row(), Some(0));
        view.move_selection(5);
        assert_eq!(view.selected_row(), Some(1));
        view.on_events(&[event(0, 40, 433.1e6)]);
        assert_eq!(view.selected_row(), Some(2));
        assert_eq!(view.selected().unwrap().center_hz, 433.7e6);
        view.move_selection(isize::MIN);
        assert_eq!(view.selected().unwrap().center_hz, 433.1e6);
        view.release();
        assert_eq!(view.selected(), None);
    }

    /// The receiver's spike as the user's device has it: 3 bins on the
    /// centre.
    fn spike(start_ms: u64, duration_ms: u64, center_hz: f64) -> Event {
        Event {
            low_hz: center_hz - 1_758.0,
            high_hz: center_hz + 1_758.0,
            ..event(start_ms, duration_ms, center_hz)
        }
    }

    #[test]
    fn the_receivers_own_spike_is_not_a_signal() {
        let mut view = ChannelsView::default();
        view.on_frame(Duration::ZERO, 446.0e6, 2_400_000);
        view.on_events(&[spike(0, 500, 446.0e6)]);
        view.set_open(&[spike(600, 5000, 446.0e6)]);
        assert!(view.rows().is_empty());
        // A signal as wide as a voice there is one, and so is as narrow
        // a one anywhere else.
        view.on_events(&[event(1000, 500, 446.0e6), spike(1000, 500, 446.1e6)]);
        assert_eq!(view.rows().len(), 2);
        assert_eq!(view.share(0, 10), 0.5 / 1.5);
    }

    #[test]
    fn after_a_retune_the_spike_is_where_the_band_was_when_the_event_began() {
        let mut view = ChannelsView::new(vec![Channel {
            name: Some("mine".into()),
            center_hz: 446.1e6,
            width_hz: 12.5e3,
            hidden: false,
        }]);
        view.on_frame(Duration::ZERO, 446.0e6, 2_400_000);
        // Enter on the channel: from 2 s the spike is on it. The frame
        // of the new band comes before the old spike's end is told.
        view.on_frame(secs(2), 446.1e6, 2_400_000);
        view.on_events(&[spike(0, 2000, 446.0e6)]);
        view.set_open(&[spike(2000, 3000, 446.1e6)]);
        view.set_now(secs(5));
        assert_eq!(view.rows().len(), 1);
        assert!(!view.active(0));
        assert_eq!(view.share(0, 10), 0.0);
        // What was a spike is a signal when the centre has moved away...
        view.on_events(&[spike(4000, 500, 446.0e6)]);
        assert_eq!(view.rows().len(), 2);
        // ...and before any frame nothing is known of a centre.
        let mut early = ChannelsView::default();
        early.on_events(&[spike(0, 500, 446.0e6)]);
        assert_eq!(early.rows().len(), 1);
    }

    #[test]
    fn letting_go_of_the_made_channels_keeps_the_users_and_those_on_now() {
        let mine = |name: Option<&str>, center_hz: f64, hidden: bool| Channel {
            name: name.map(String::from),
            center_hz,
            width_hz: 12.5e3,
            hidden,
        };
        let mut view = ChannelsView::new(vec![
            // Without a name and not hidden: as good as made here.
            mine(None, 433.2e6, false),
            mine(Some("gate"), 433.5e6, false),
            mine(None, 433.92e6, true),
        ]);
        view.on_events(&[
            event(0, 500, 433.5e6),
            event(0, 500, 433.7e6),
            event(0, 500, 433.8e6),
            event(0, 500, 433.92e6),
        ]);
        view.set_now(secs(1));
        view.move_selection(isize::MAX);
        assert_eq!(view.take_changes().len(), 2);
        // Two more, not yet told to the file; one of them is on now,
        // and so is one the file has.
        view.on_events(&[event(0, 500, 433.9e6), event(0, 500, 434.0e6)]);
        view.set_open(&[event(600, 400, 433.7e6), event(700, 300, 434.0e6)]);
        assert_eq!(view.made(), 3);
        assert_eq!(view.forget_made(), 3);
        let on_now = |view: &ChannelsView| -> Vec<Channel> {
            let rows = view.rows().into_iter();
            let unnamed = rows.filter(|row| row.channel.name.is_none());
            unnamed.map(|row| row.channel.clone()).collect()
        };
        let stay = on_now(&view);
        assert_eq!(stay.len(), 2);
        assert_eq!(stay[1].center_hz, 434.0e6);
        // The one on now that the file has not seen is still to be
        // added; the silent one never gets there.
        assert_eq!(
            view.take_changes(),
            [
                Change::Made(stay[1].clone()),
                Change::ForgetMade { keep: stay.clone() }
            ]
        );
        let rows = view.rows();
        let centers: Vec<f64> = rows.iter().map(|row| row.channel.center_hz).collect();
        assert_eq!(centers, [433.5e6, 433.7e6, 434.0e6]);
        // What stays keeps what was counted on it and is still on.
        assert_eq!(view.share(rows[0].index, 10), 0.5);
        assert_eq!(view.share(rows[1].index, 10), 0.9);
        assert!(view.active(rows[1].index) && view.active(rows[2].index));
        assert!(!view.active(rows[0].index));
        assert_eq!(view.selected(), None);
        assert_eq!(view.made(), 0);
        // The hidden one still takes its events; a signal makes its
        // channel again.
        view.on_events(&[event(1000, 500, 433.92e6), event(1000, 500, 433.8e6)]);
        assert_eq!(view.rows().len(), 4);
        // When the signals stop, those channels can go too.
        view.set_open(&[]);
        assert_eq!(view.made(), 3);
    }

    #[test]
    fn a_channels_period_is_worked_out_a_channel_a_frame() {
        let mut view = ChannelsView::default();
        let every = |period_ms: u64, khz: f64| -> Vec<Event> {
            let starts = (0..60_000 / period_ms).map(|turn| turn * period_ms);
            starts
                .map(|start| event(start, 300, 433e6 + khz * 1e3))
                .collect()
        };
        view.on_events(&every(2040, 100.0));
        view.on_events(&every(5000, 300.0));
        // A carrier, still on.
        view.on_events(&[event(0, 40, 433.5e6)]);
        view.set_open(&[event(1000, 59_000, 433.5e6)]);
        assert_eq!(view.period(0), None);
        for frame in 0..3 {
            let time = Duration::from_millis(60_000 + frame * 100);
            view.on_frame(time, 433.92e6, 2_400_000);
        }
        let seconds = |index: usize| view.period(index).map(|period| period.seconds);
        assert!((seconds(0).unwrap() - 2.04).abs() < 0.005);
        assert!((seconds(1).unwrap() - 5.0).abs() < 0.005);
        assert_eq!(seconds(2), None);
        // The screen's own look at a channel is as of now, with what is
        // still on.
        let analysis = view.analysis(2, 1);
        assert_eq!(analysis.envelope.len(), 6000);
        assert_eq!(analysis.envelope[5999], 1.0);
        assert!((view.analysis(0, 1).period().unwrap().seconds - 2.04).abs() < 0.005);
    }

    #[test]
    fn all_periods_can_be_worked_out_at_once_and_a_hidden_channel_has_none() {
        let mut view = ChannelsView::new(vec![Channel {
            name: None,
            center_hz: 433.1e6,
            width_hz: 10e3,
            hidden: true,
        }]);
        for turn in 0..30 {
            view.on_events(&[
                event(turn * 2000, 300, 433.1e6),
                event(turn * 2000, 300, 433.3e6),
            ]);
        }
        view.refresh_periods();
        assert_eq!(view.period(0), None);
        assert!(view.period(1).is_some());
        // A channel is selected by its number; a hidden one cannot be.
        view.select(0);
        assert_eq!(view.selected_index(), None);
        view.select(1);
        assert_eq!(view.selected().unwrap().center_hz, 433.3e6);
        // Letting the made channels go takes their periods with them.
        view.forget_made();
        assert_eq!(view.rows().len(), 0);
    }

    fn answer(question: Question, modulation: Modulation) -> Answer {
        let told = Told {
            modulation,
            offset_hz: 0.0,
        };
        Answer {
            question,
            told: Some(told),
        }
    }

    #[test]
    fn a_channel_that_sends_long_enough_is_judged_and_told() {
        let mut view = ChannelsView::new(Vec::new());
        view.on_events(&[event(0, 40, 433.1e6)]);
        assert!(view.questions().is_empty());
        view.set_now(secs(2));
        view.set_open(&[event(500, 1_500, 433.5e6)]);
        let questions = view.questions();
        assert_eq!(questions.len(), 1);
        assert_eq!((questions[0].hz, questions[0].to), (433.5e6, secs(2)));
        assert_eq!(view.kind(1), None);
        view.on_answers(&[answer(questions[0], Modulation::Fm)]);
        view.on_answers(&[answer(questions[0], Modulation::Fm)]);
        assert_eq!(view.kind(1), Some(Kind::Heard(Mode::Nfm)));
        assert_eq!(view.heard_hz(1), Some(433.5e6));
        assert_eq!(view.kind(0), None);
    }

    #[test]
    fn four_are_judged_at_a_time_the_strongest_first_and_then_the_others() {
        let mut view = ChannelsView::new(Vec::new());
        let on = |until_s: u64| -> Vec<Event> {
            (0..6)
                .map(|n| Event {
                    above_floor_db: 20.0 + n as f32,
                    ..event(0, until_s * 1_000, 433.0e6 + 100e3 * n as f64)
                })
                .collect()
        };
        let asked = |questions: &[Question]| -> Vec<u64> {
            let place = |question: &Question| ((question.hz - 433.0e6) / 100e3).round() as u64;
            questions.iter().map(place).collect()
        };
        view.set_now(secs(2));
        view.set_open(&on(2));
        let first = view.questions();
        assert_eq!(asked(&first), [5, 4, 3, 2]);
        // None until those are answered, nor within a second.
        view.set_now(secs(3));
        view.set_open(&on(3));
        assert!(view.questions().is_empty());
        let answers: Vec<Answer> = (first.iter())
            .map(|&question| answer(question, Modulation::Carrier))
            .collect();
        view.on_answers(&answers);
        // The two never judged, before those judged in vain.
        assert_eq!(asked(&view.questions()), [1, 0]);
        view.on_answers(&[]);
        view.set_open(&on(4));
        assert!(view.questions().is_empty());
        view.set_now(secs(4));
        assert_eq!(asked(&view.questions()), [1, 0, 5, 4]);
    }

    #[test]
    fn a_channel_the_user_hid_is_not_judged() {
        let mut view = ChannelsView::new(vec![Channel {
            name: None,
            center_hz: 433.5e6,
            width_hz: 10e3,
            hidden: true,
        }]);
        view.on_events(&[event(0, 3_000, 433.5e6)]);
        assert!(view.questions().is_empty());
    }

    #[test]
    fn what_a_channel_carries_goes_with_it_when_others_are_let_go() {
        let mut view = ChannelsView::new(Vec::new());
        view.on_events(&[event(0, 40, 433.1e6)]);
        view.set_now(secs(2));
        view.set_open(&[event(0, 2_000, 433.5e6)]);
        let questions = view.questions();
        assert_eq!(view.forget_made(), 1);
        view.on_answers(&[answer(questions[0], Modulation::Fsk)]);
        assert_eq!(view.kind(0), Some(Kind::Data));
    }

    #[test]
    fn a_stretch_of_time_at_a_glance() {
        assert_eq!(format_ago(Duration::from_millis(900)), "0 s");
        assert_eq!(format_ago(secs(99)), "99 s");
        assert_eq!(format_ago(secs(100)), "1 m");
        assert_eq!(format_ago(secs(5999)), "99 m");
        assert_eq!(format_ago(secs(6300)), "1.8 h");
    }
}
