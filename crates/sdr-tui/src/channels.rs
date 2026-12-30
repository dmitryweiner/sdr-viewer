//! The channel strip's state: the channels, how busy each was in every
//! second of the last hours, and the selection. Fed with the detector's
//! events; all times are stream time.

use std::collections::VecDeque;
use std::ops::Range;
use std::time::Duration;

use sdr_core::SpectrumFrame;
use sdr_decode::listen::Mode;
use sdr_decode::rds;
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
const JUDGED_AT_ONCE: usize = 2;
const JUDGED_EVERY: Duration = Duration::from_millis(500);

/// The band's spectrum is looked at for broadcast stations so often, and a
/// station not found for so long is off.
const STATIONS_EVERY: Duration = Duration::from_secs(1);
const STATION_GONE: Duration = Duration::from_millis(3_500);

/// A station has a channel once it was found by so many looks in a row: an
/// overloaded receiver shows one for a second or two that is none.
const STATION_LOOKS: u32 = 3;

/// A station this near a channel is that channel's: they stand 100 kHz
/// apart at least, and are found on a raster of 50.
const STATION_HZ: f64 = 75_000.0;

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
    /// Its centre in the file, when it is there: here it moves to where it
    /// is heard.
    filed_hz: Option<f64>,
    /// The name its station told by RDS in this run.
    station: Option<String>,
}

/// A broadcast station on the air: they are found by the spectrum, not by
/// the detector, which breaks one into pieces.
#[derive(Debug, Clone, Copy)]
struct OnAir {
    index: usize,
    since: Duration,
    seen: Duration,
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
    /// A channel made here is told to be one to listen to: add it.
    Made(Channel),
    /// So is one of the file, made by the app, at this centre there.
    Told { center_hz: f64, mode: Mode },
    /// The channels of this band made by the app are let go: remove them,
    /// but for these, which have a signal on.
    ForgetMade {
        band: (f64, f64),
        keep: Vec<Channel>,
    },
}

/// A receiver's band: where its own spike is.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Band {
    center_hz: f64,
    sample_rate: u32,
    /// The stream time of the first frame seen of it.
    since: Duration,
}

impl Band {
    fn edges(&self) -> (f64, f64) {
        let half = f64::from(self.sample_rate) / 2.0;
        (self.center_hz - half, self.center_hz + half)
    }
}

/// The channels of the band without a row: how many carry data, and how
/// many are not told.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Unshown {
    pub data: usize,
    pub untold: usize,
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
    /// The broadcast stations on; what the last look found and how many in
    /// a row did, and when it was.
    on_air: Vec<OnAir>,
    found: Vec<(f64, u32)>,
    looked: Option<Duration>,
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
    /// What the channels carry is being told, so those with nothing to
    /// hear have no rows; without samples all have.
    telling: bool,
    /// All have rows, asked for.
    all: bool,
    /// The bands of the alerts' rules: a channel with a rule of its own has
    /// a row whatever it carries.
    ruled: Vec<(f64, f64)>,
    /// Questions are on their way to the worker, and when they went.
    asking: bool,
    asked: Option<Duration>,
}

impl ChannelsView {
    /// Starts from the channels of the user's file.
    pub fn new(channels: Vec<Channel>) -> Self {
        // Not every one of the file is taken: a history for each that is.
        let channels = Channels::new(channels);
        let history = channels.list().iter().map(|channel| {
            let kind = channel.mode.map(Kind::Heard);
            Occupancy {
                carried: kind.map_or(Carried::default(), |kind| {
                    Carried::known(kind, channel.center_hz)
                }),
                filed_hz: Some(channel.center_hz),
                ..Occupancy::default()
            }
        });
        ChannelsView {
            history: history.collect(),
            channels,
            ..ChannelsView::default()
        }
    }

    /// The samples to tell by are held, or not (`--iq-buffer 0`).
    pub fn set_telling(&mut self, telling: bool) {
        self.telling = telling;
    }

    pub fn telling(&self) -> bool {
        self.telling
    }

    /// Takes the bands of the alerts' rules as they are now.
    pub fn watch(&mut self, ruled: Vec<(f64, f64)>) {
        self.ruled = ruled;
    }

    /// The channel of `event`, made if it has none; when no more can be
    /// made, in the place of one that is worth nothing.
    fn admit(&mut self, event: &Event) -> Option<usize> {
        if let Some((index, made)) = self.channels.admit(event) {
            if made {
                self.history.push(Occupancy::default());
            }
            return Some(index);
        }
        let index = self.channels.is_full().then(|| self.spare()).flatten()?;
        self.channels.replace(index, event).then(|| {
            self.history[index] = Occupancy::default();
            index
        })
    }

    /// The channel to give up for a new one: not told, or data, silent
    /// now, and for the longest time. Its number is the new one's then.
    fn spare(&self) -> Option<usize> {
        let list = self.channels.list().iter().enumerate();
        let loose = list.filter(|(index, channel)| {
            channel.unsettled() && self.selected != Some(*index) && !self.active(*index)
        });
        let worth = |index: usize| {
            let told = self.kind(index).is_some() || self.guessed(index).is_some();
            (told, self.history[index].last_end)
        };
        loose
            .map(|(index, _)| index)
            .min_by_key(|&index| worth(index))
    }

    /// Channel `index` is told to be heard in `mode`: it moves there, and
    /// the file is told. A piece of a channel already told — a signal wider
    /// than a channel made for its first moment — stays as it is, silent
    /// from now on: the signals are the other's.
    fn settle(&mut self, index: usize, mode: Mode) {
        let channel = &self.channels.list()[index];
        let Some(hz) = self.history[index].carried.hz() else {
            return;
        };
        if channel.mode == Some(mode) || channel.hidden {
            return;
        }
        let other = self.channels.find(hz).filter(|&other| other != index);
        if channel.unsettled()
            && other.is_some_and(|other| !self.channels.list()[other].unsettled())
        {
            self.history[index].carried = Carried::default();
            return;
        }
        self.channels.settle(index, mode, hz);
        let channel = &self.channels.list()[index];
        // The user's own table is theirs.
        if channel.name.is_some() {
            return;
        }
        let change = match self.history[index].filed_hz {
            Some(center_hz) => Change::Told { center_hz, mode },
            None => Change::Made(channel.clone()),
        };
        self.history[index]
            .filed_hz
            .get_or_insert(channel.center_hz);
        self.changes.push(change);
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
            self.end_stations(|_| true);
            self.found.clear();
            // A channel of the band before is none of this one's.
            self.selected = self.selected.filter(|&index| self.in_band(index));
        }
        self.set_now(time);
        // A period costs a few FFTs: the band's channels take turns.
        let count = self.history.len();
        let turns = (1..=count).map(|turn| (self.period_next + turn) % count);
        if let Some(next) = { turns }.find(|&index| self.in_band(index)) {
            self.period_next = next;
            self.refresh_period(next);
        }
    }

    /// Looks for broadcast stations in a frame of the broadcast band, once
    /// a second: one found by three in a row has a channel, and a row.
    pub fn on_spectrum(&mut self, frame: &SpectrumFrame) {
        let due = (self.looked).is_none_or(|looked| frame.time >= looked + STATIONS_EVERY);
        if !due || !rds::hears(frame.center_hz, frame.sample_rate) {
            return;
        }
        self.looked = Some(frame.time);
        let looks = |hz: f64| {
            let before = (self.found.iter()).find(|(before, _)| (before - hz).abs() < STATION_HZ);
            before.map_or(1, |(_, looks)| looks + 1)
        };
        let found: Vec<(f64, u32)> = rds::stations(frame)
            .into_iter()
            .map(|hz| (hz, looks(hz)))
            .collect();
        for &(hz, looks) in &found {
            let index = match self.station_at(hz) {
                Some(index) => index,
                None if looks >= STATION_LOOKS => self.channels.add_station(hz),
                None => continue,
            };
            if index == self.history.len() {
                self.history.push(Occupancy::default());
            }
            if self.channels.list()[index].hidden {
                continue;
            }
            if self.kind(index) != Some(Kind::Heard(Mode::Wfm)) {
                self.history[index].carried = Carried::known(Kind::Heard(Mode::Wfm), hz);
                self.settle(index, Mode::Wfm);
            }
            match self.on_air.iter_mut().find(|on| on.index == index) {
                Some(on) => on.seen = frame.time,
                None => self.on_air.push(OnAir {
                    index,
                    since: frame.time,
                    seen: frame.time,
                }),
            }
        }
        self.found = found;
        self.end_stations(|on| frame.time > on.seen + STATION_GONE);
    }

    /// The channel of the station at `hz`: one told so, or the user's.
    fn station_at(&self, hz: f64) -> Option<usize> {
        let list = self.channels.list().iter().enumerate();
        let near = list.filter(|(_, channel)| {
            let own = channel.name.is_some() || channel.hidden;
            (own || channel.mode == Some(Mode::Wfm)) && (channel.center_hz - hz).abs() < STATION_HZ
        });
        let far = |channel: &Channel| (channel.center_hz - hz).abs();
        near.min_by(|(_, a), (_, b)| far(a).total_cmp(&far(b)))
            .map(|(index, _)| index)
    }

    /// Those of the stations on that `ended` says are off, counted.
    fn end_stations(&mut self, ended: impl Fn(&OnAir) -> bool) {
        let (off, on) = self.on_air.drain(..).partition(|on| ended(on));
        self.on_air = on;
        for OnAir { index, since, seen } in off {
            self.history[index].add(since, seen, false);
        }
    }

    /// The station at `hz` told its name by RDS.
    pub fn name_station(&mut self, hz: f64, name: &str) {
        let name = name.trim();
        if let (Some(index), false) = (self.station_at(hz), name.is_empty()) {
            self.history[index].station = Some(name.to_string());
        }
    }

    /// The name channel `index` told of itself by RDS in this run.
    pub fn station_name(&self, index: usize) -> Option<&str> {
        self.history[index].station.as_deref()
    }

    /// The signals going on: each one's channel, and when it began.
    fn going_on(&self) -> impl Iterator<Item = (usize, Duration)> {
        let stations = self.on_air.iter().map(|on| (on.index, on.since));
        self.open.iter().copied().chain(stations)
    }

    /// Whether the detector's events are not what channel `index` is told
    /// by: a station's pieces.
    fn is_station(&self, index: usize) -> bool {
        self.channels.list()[index].mode == Some(Mode::Wfm)
    }

    /// The edges of the band received; before a frame has come, of all.
    fn edges(&self) -> (f64, f64) {
        (self.band.as_ref()).map_or((0.0, f64::INFINITY), Band::edges)
    }

    /// Whether channel `index` is of the band received and not the user's
    /// to hide.
    fn in_band(&self, index: usize) -> bool {
        let (low_hz, high_hz) = self.edges();
        let channel = &self.channels.list()[index];
        !channel.hidden && (low_hz..=high_hz).contains(&channel.center_hz)
    }

    /// The starts, in milliseconds, of the events going on in a channel.
    fn going(&self, index: usize) -> Vec<u64> {
        let going = self.going_on().filter(|(of, _)| *of == index);
        going.map(|(_, start)| start.as_millis() as u64).collect()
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

    /// Whether `X` would let the channel go: of this band, made by the app
    /// (no name, not hidden) and silent now.
    fn idle_made(&self, index: usize) -> bool {
        let channel = &self.channels.list()[index];
        channel.name.is_none() && self.in_band(index) && !self.active(index)
    }

    /// Lets go of the band's channels the app made that are silent now,
    /// with what was counted on them; the user's — named or hidden — stay,
    /// and so do those with a signal on, and other bands'. Says how many
    /// went.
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
        // Those of the band that stay without a name: the file is told, or
        // it would take them for let go too.
        let unnamed = |index: &usize| list[*index].name.is_none() && self.in_band(*index);
        let keep: Vec<Channel> = (0..list.len())
            .filter(|&index| stays[index])
            .filter(unnamed)
            .map(|index| {
                let channel = list[index].clone();
                Channel {
                    center_hz: self.history[index].filed_hz.unwrap_or(channel.center_hz),
                    ..channel
                }
            })
            .collect();
        let mut staying = stays.iter();
        self.history.retain(|_| *staying.next().unwrap_or(&true));
        let kept = list.iter().zip(&stays).filter(|(_, stays)| **stays);
        let channels: Vec<Channel> = kept.map(|(channel, _)| channel.clone()).collect();
        let gone = list.len() - channels.len();
        let open = std::mem::take(&mut self.open).into_iter();
        self.open = open
            .filter_map(|(index, start)| Some((moved[index]?, start)))
            .collect();
        let on_air = std::mem::take(&mut self.on_air).into_iter();
        self.on_air = on_air
            .filter_map(|on| {
                let index = moved[on.index]?;
                Some(OnAir { index, ..on })
            })
            .collect();
        self.selected = None;
        let band = self.edges();
        self.changes.push(Change::ForgetMade { band, keep });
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
            if self.is_station(index) {
                continue;
            }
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
            if let Some(index) = index
                && !self.is_station(index)
            {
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
            let ((first_a, level_a), (first_b, level_b)) = (a.urgency(), b.urgency());
            first_b.cmp(&first_a).then(level_b.total_cmp(&level_a))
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
                if let Some(Kind::Heard(mode)) = self.kind(index) {
                    self.settle(index, mode);
                }
            }
        }
    }

    /// What channel `index` carries, once it is told.
    pub fn kind(&self, index: usize) -> Option<Kind> {
        self.history[index].carried.told()
    }

    /// The mode one second of channel `index` was told to be heard in, until
    /// another agrees.
    pub fn guessed(&self, index: usize) -> Option<Mode> {
        self.history[index].carried.guessed()
    }

    /// Whether channel `index` was judged, told or not.
    pub fn judged(&self, index: usize) -> bool {
        self.history[index].carried.judged()
    }

    /// The mode channel `index` is heard in, told or guessed.
    pub fn heard_mode(&self, index: usize) -> Option<Mode> {
        match self.kind(index) {
            Some(Kind::Heard(mode)) => Some(mode),
            Some(Kind::Data) => None,
            None => self.guessed(index),
        }
    }

    /// The channel `hz` is in.
    pub fn find(&self, hz: f64) -> Option<usize> {
        self.channels.find(hz)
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

    /// How many channels `X` would let go, and how many of them have no
    /// row.
    pub fn made(&self) -> (usize, usize) {
        let shown = self.shown();
        let all = (0..shown.len()).filter(|&index| self.idle_made(index));
        let (with, without): (Vec<usize>, Vec<usize>) = all.partition(|&index| shown[index]);
        (with.len() + without.len(), without.len())
    }

    /// Whether a signal judged new was on channel `index` in the hours
    /// the strip keeps.
    pub fn has_new(&self, index: usize) -> bool {
        self.history[index].new_seconds > 0
    }

    /// The band's channels that have something new, with a row or without:
    /// what is new and not known is what one looks for.
    pub fn with_new(&self) -> usize {
        let band = self.band_rows().into_iter();
        band.filter(|row| self.has_new(row.index)).count()
    }

    /// Whether every channel of the band has a row.
    pub fn shows_all(&self) -> bool {
        self.all
    }

    /// Every channel of the band has a row, or only those to listen to
    /// again.
    pub fn toggle_all(&mut self) {
        self.all = !self.all;
    }

    /// The channels of the band that have no row.
    pub fn unshown(&self) -> Unshown {
        let shown = self.shown();
        let mut unshown = Unshown::default();
        for index in (0..shown.len()).filter(|&index| self.in_band(index) && !shown[index]) {
            match self.kind(index) {
                Some(Kind::Data) => unshown.data += 1,
                // Something to hear always has one, but under `n`.
                Some(Kind::Heard(_)) => {}
                None => unshown.untold += 1,
            }
        }
        unshown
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

    /// Which channels have a row: of the band received those that can be
    /// listened to, the user's own — named, or with an alert's rule for
    /// it — and the selected one; or all of the band; or, while only those
    /// are asked for, what has something new, whatever it carries.
    fn shown(&self) -> Vec<bool> {
        let list = self.channels.list();
        let ruled = self.with_a_rule();
        let shown = |index: usize| match self.only_new {
            true => self.has_new(index),
            false => {
                !self.telling
                    || self.all
                    || ruled[index]
                    || list[index].name.is_some()
                    || matches!(self.kind(index), Some(Kind::Heard(_)))
                    || self.guessed(index).is_some()
                    || self.selected == Some(index)
            }
        };
        (0..list.len())
            .map(|index| self.in_band(index) && shown(index))
            .collect()
    }

    /// Which channels have an alert's rule of their own: one that holds the
    /// centre of no channel this one is not in. A rule over a whole band is
    /// none's.
    fn with_a_rule(&self) -> Vec<bool> {
        let list = self.channels.list();
        let mut ruled = vec![false; list.len()];
        for &(low_hz, high_hz) in &self.ruled {
            let covers = |channel: &Channel| {
                !channel.hidden && (low_hz..=high_hz).contains(&channel.center_hz)
            };
            let covered: Vec<usize> = (0..list.len())
                .filter(|&index| covers(&list[index]))
                .collect();
            for &index in &covered {
                let center_hz = list[index].center_hz;
                ruled[index] |= covered.iter().all(|&other| list[other].contains(center_hz));
            }
        }
        ruled
    }

    /// The rows from the lowest frequency up.
    pub fn rows(&self) -> Vec<Row<'_>> {
        self.rows_of(&self.shown())
    }

    /// Every channel of the band, with a row or without: the periodicity
    /// is of sensors and remotes too.
    pub fn band_rows(&self) -> Vec<Row<'_>> {
        let count = self.channels.list().len();
        let of_band: Vec<bool> = (0..count).map(|index| self.in_band(index)).collect();
        self.rows_of(&of_band)
    }

    fn rows_of(&self, chosen: &[bool]) -> Vec<Row<'_>> {
        let list = self.channels.list().iter().enumerate();
        let mut rows: Vec<Row> = list
            .filter(|(index, _)| chosen[*index])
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
        let going = self.going_on().filter(|(of, _)| *of == index);
        let going: u64 = going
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
        self.going_on().any(|(of, _)| of == index)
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

    /// Selects channel `index`, if it is of the band.
    pub fn select(&mut self, index: usize) {
        if self.band_rows().iter().any(|row| row.index == index) {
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
        self.selected = moved(self.selected, &self.rows(), by);
    }

    /// The same through every channel of the band.
    pub fn move_through_band(&mut self, by: isize) {
        self.selected = moved(self.selected, &self.band_rows(), by);
    }

    pub fn release(&mut self) {
        self.selected = None;
    }
}

/// The channel `by` rows from the selected one; the first when none of the
/// rows is.
fn moved(selected: Option<usize>, rows: &[Row], by: isize) -> Option<usize> {
    let last = rows.len().checked_sub(1)?;
    let at = rows.iter().position(|row| Some(row.index) == selected);
    let row = at.map_or(0, |row| row.saturating_add_signed(by).min(last));
    Some(rows[row].index)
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
            mode: None,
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
        // The file gets none before it is told to be one to listen to.
        assert!(view.take_changes().is_empty());
    }

    #[test]
    fn a_channel_of_the_file_that_filled_the_band_leaves_nothing_behind() {
        let of = |center_hz: f64, width_hz: f64| Channel {
            name: None,
            center_hz,
            width_hz,
            hidden: false,
            mode: None,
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
            mode: None,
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
            mode: None,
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
            mode: None,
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
        // Nothing is told of them: the file gets none.
        assert!(view.take_changes().is_empty());
        view.on_events(&[event(0, 500, 433.9e6), event(0, 500, 434.0e6)]);
        view.set_open(&[event(600, 400, 433.7e6), event(700, 300, 434.0e6)]);
        assert_eq!(view.made(), (3, 0));
        assert_eq!(view.forget_made(), 3);
        let on_now = |view: &ChannelsView| -> Vec<Channel> {
            let rows = view.rows().into_iter();
            let unnamed = rows.filter(|row| row.channel.name.is_none());
            unnamed.map(|row| row.channel.clone()).collect()
        };
        let stay = on_now(&view);
        assert_eq!(stay.len(), 2);
        assert_eq!(stay[1].center_hz, 434.0e6);
        assert_eq!(
            view.take_changes(),
            [Change::ForgetMade {
                band: (0.0, f64::INFINITY),
                keep: stay.clone()
            }]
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
        assert_eq!(view.made(), (0, 0));
        // The hidden one still takes its events; a signal makes its
        // channel again.
        view.on_events(&[event(1000, 500, 433.92e6), event(1000, 500, 433.8e6)]);
        assert_eq!(view.rows().len(), 4);
        // When the signals stop, those channels can go too.
        view.set_open(&[]);
        assert_eq!(view.made(), (3, 0));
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
            mode: None,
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
        // A guess has a row, and is not written to the file.
        assert_eq!((view.kind(1), view.guessed(1)), (None, Some(Mode::Nfm)));
        view.set_telling(true);
        assert_eq!(view.rows().len(), 1);
        assert!(view.take_changes().is_empty());
        view.set_now(secs(3));
        view.set_open(&[event(500, 2_500, 433.5e6)]);
        let questions = view.questions();
        view.on_answers(&[answer(questions[0], Modulation::Fm)]);
        assert_eq!(view.kind(1), Some(Kind::Heard(Mode::Nfm)));
        assert_eq!(view.heard_hz(1), Some(433.5e6));
        assert_eq!(view.kind(0), None);
    }

    /// The strip telling what its channels carry, in the band around
    /// 433.92 MHz.
    fn telling(file: Vec<Channel>) -> ChannelsView {
        let mut view = ChannelsView::new(file);
        view.set_telling(true);
        view.on_frame(Duration::ZERO, 433.92e6, 2_400_000);
        view
    }

    fn of(name: Option<&str>, center_hz: f64, mode: Option<Mode>) -> Channel {
        Channel {
            name: name.map(String::from),
            center_hz,
            width_hz: 10e3,
            hidden: false,
            mode,
        }
    }

    /// The channel at `hz` is judged twice to be `modulation`, `off_hz`
    /// from there.
    fn told(view: &mut ChannelsView, hz: f64, modulation: Modulation, off_hz: f64) {
        let answer = |second: u64| Answer {
            question: Question {
                hz,
                width_hz: 10e3,
                from: secs(second),
                to: secs(second + 1),
            },
            told: Some(Told {
                modulation,
                offset_hz: off_hz,
            }),
        };
        view.on_answers(&[answer(0), answer(1)]);
    }

    fn centers(rows: &[Row]) -> Vec<f64> {
        rows.iter().map(|row| row.channel.center_hz).collect()
    }

    #[test]
    fn of_the_band_only_what_can_be_heard_has_a_row() {
        let mut view = telling(vec![
            of(None, 433.2e6, None),
            of(Some("gate"), 433.3e6, None),
            // Told in an earlier run, here and in another band.
            of(None, 433.4e6, Some(Mode::Nfm)),
            of(None, 124.8e6, Some(Mode::Am)),
            of(Some("tower"), 118.1e6, None),
        ]);
        view.on_events(&[
            event(0, 1_500, 433.5e6),
            event(0, 1_500, 433.6e6),
            event(0, 40, 433.7e6),
        ]);
        assert_eq!(centers(&view.rows()), [433.3e6, 433.4e6]);
        assert_eq!(view.kind(2), Some(Kind::Heard(Mode::Nfm)));
        told(&mut view, 433.5e6, Modulation::Usb, 0.0);
        told(&mut view, 433.6e6, Modulation::Fsk, 0.0);
        assert_eq!(centers(&view.rows()), [433.3e6, 433.4e6, 433.5e6]);
        let unshown = Unshown { data: 1, untold: 2 };
        assert_eq!(view.unshown(), unshown);
        view.toggle_all();
        assert_eq!(view.rows().len(), 6);
        assert_eq!(view.unshown(), Unshown::default());
        view.toggle_all();
        assert_eq!(view.rows().len(), 3);
        // A rule of the channel's own gives it a row, one over the band
        // none.
        view.watch(vec![(433.05e6, 434.79e6), (433.695e6, 433.705e6)]);
        assert_eq!(centers(&view.rows()), [433.3e6, 433.4e6, 433.5e6, 433.7e6]);
        // Another band: its channels, and nothing selected of this one's.
        view.move_selection(0);
        assert!(view.selected().is_some());
        view.on_frame(secs(5), 124.0e6, 2_400_000);
        assert_eq!(centers(&view.rows()), [124.8e6]);
        assert!(view.selected().is_none());
    }

    #[test]
    fn what_is_new_has_a_row_whatever_it_carries() {
        let mut view = telling(Vec::new());
        view.on_events(&[
            Event {
                novelty: Some(sdr_detect::Verdict::New),
                ..event(0, 40, 433.5e6)
            },
            event(0, 40, 433.7e6),
        ]);
        assert!(view.rows().is_empty());
        assert_eq!(view.with_new(), 1);
        view.toggle_only_new();
        assert_eq!(centers(&view.rows()), [433.5e6]);
    }

    #[test]
    fn the_file_gets_a_channel_when_it_is_told_where_it_is_heard() {
        // One an earlier build made too wide, off its frequency.
        let old = Channel {
            width_hz: 65e3,
            ..of(None, 433.95e6, None)
        };
        let mut view = telling(vec![old, of(Some("gate"), 433.3e6, None)]);
        view.on_events(&[
            event(0, 1_500, 433.502e6),
            event(0, 1_500, 433.94e6),
            event(0, 1_500, 433.3e6),
        ]);
        assert!(view.take_changes().is_empty());
        told(&mut view, 433.502e6, Modulation::Fm, 1_100.0);
        told(&mut view, 433.94e6, Modulation::Fm, 0.0);
        told(&mut view, 433.3e6, Modulation::Fm, 0.0);
        let made = Channel {
            width_hz: 12_500.0,
            ..of(None, 433.503e6, Some(Mode::Nfm))
        };
        let changes = view.take_changes();
        assert_eq!(
            changes,
            [
                Change::Made(made.clone()),
                Change::Told {
                    center_hz: 433.95e6,
                    mode: Mode::Nfm
                },
            ]
        );
        // The old one is as wide as it is here, and leaves its neighbours
        // their signals.
        assert_eq!(view.list()[0].center_hz, 433.94e6);
        view.on_events(&[event(2_000, 40, 433.965e6)]);
        assert_eq!(view.list().len(), 4);
        // Told the same again, there is nothing to write; X names it by
        // where it is in the file.
        told(&mut view, 433.94e6, Modulation::Fm, 0.0);
        assert!(view.take_changes().is_empty());
        view.set_open(&[event(3_000, 100, 433.94e6)]);
        assert_eq!(view.forget_made(), 2);
        match &view.take_changes()[..] {
            [Change::ForgetMade { band, keep }] => {
                assert_eq!(*band, (432.72e6, 435.12e6));
                assert_eq!(keep.len(), 1);
                assert_eq!(keep[0].center_hz, 433.95e6);
            }
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn a_piece_of_a_channel_told_is_not_told_again() {
        let mut view = telling(Vec::new());
        view.on_events(&[event(0, 1_500, 433.500e6), event(0, 1_500, 433.507e6)]);
        assert_eq!(view.list().len(), 2);
        told(&mut view, 433.500e6, Modulation::Fm, 2_000.0);
        view.take_changes();
        // Judged before the first was told: the same voice.
        told(&mut view, 433.511e6, Modulation::Fm, -8_000.0);
        assert_eq!(centers(&view.rows()), [433.502e6]);
        assert!(view.take_changes().is_empty());
    }

    #[test]
    fn letting_go_is_of_this_band_alone() {
        let mut view = telling(vec![of(None, 433.2e6, None), of(None, 124.8e6, None)]);
        assert_eq!(view.made(), (1, 1));
        assert_eq!(view.forget_made(), 1);
        assert_eq!(view.list().len(), 1);
        assert_eq!(view.list()[0].center_hz, 124.8e6);
    }

    #[test]
    fn when_all_places_are_taken_a_voice_gets_that_of_a_silent_burst() {
        let mut view = telling(Vec::new());
        let burst = |n: u64| event(n * 10, 5, 432.8e6 + 20e3 * (n % 110) as f64);
        for n in 0..110 {
            view.on_events(&[burst(n)]);
        }
        // The rest in bands around: the count is of the run.
        for n in 110..sdr_detect::channel::MAX_MADE as u64 {
            view.on_events(&[event(n * 10, 5, 440e6 + 20e3 * n as f64)]);
        }
        told(&mut view, 432.8e6, Modulation::Fm, 0.0);
        let count = view.list().len();
        assert_eq!(count, sdr_detect::channel::MAX_MADE);
        // The first is told, so the second, silent for the longest, goes.
        view.on_events(&[event(9_000, 1_500, 434.99e6 + 40e3)]);
        assert_eq!(view.list().len(), count);
        assert_eq!(view.list()[1].center_hz, 435.03e6);
        assert_eq!(view.quiet_for(1), Some(Duration::ZERO));
        assert_eq!(view.list()[0].mode, Some(Mode::Nfm));
    }

    /// A frame of the broadcast band around 101 MHz at `at_s`, stations of
    /// 100 kHz 30 dB over the noise at these frequencies.
    fn broadcast(at_s: u64, stations: &[f64]) -> SpectrumFrame {
        let (bins, rate) = (2048usize, 2_400_000u32);
        let hz =
            |bin: usize| 101e6 + (bin as f64 - bins as f64 / 2.0) * f64::from(rate) / bins as f64;
        let near = |bin: usize| stations.iter().any(|at| (hz(bin) - at).abs() < 50e3);
        SpectrumFrame {
            time: secs(at_s),
            center_hz: 101e6,
            sample_rate: rate,
            power_db: (0..bins)
                .map(|bin| if near(bin) { -50.0 } else { -80.0 })
                .collect(),
        }
    }

    #[test]
    fn a_broadcast_station_is_one_channel_on_while_the_spectrum_has_it() {
        let mut view = ChannelsView::new(vec![of(Some("mine"), 101.7e6, None)]);
        view.set_telling(true);
        let frame = |view: &mut ChannelsView, at_s: u64, stations: &[f64]| {
            view.on_frame(secs(at_s), 101e6, 2_400_000);
            view.on_spectrum(&broadcast(at_s, stations));
        };
        let both = [100.3e6, 101.7e6];
        frame(&mut view, 1, &both);
        // The user's is known; another is found three times first.
        frame(&mut view, 2, &both);
        assert_eq!(centers(&view.rows()), [101.7e6]);
        frame(&mut view, 3, &both);
        assert_eq!(centers(&view.rows()), [100.3e6, 101.7e6]);
        let made = Channel {
            width_hz: 180e3,
            ..of(None, 100.3e6, Some(Mode::Wfm))
        };
        assert_eq!(view.take_changes(), [Change::Made(made)]);
        // The pieces the detector breaks it into are neither channels nor
        // time of their own.
        view.on_events(&[event(2_000, 40, 100.26e6), event(2_100, 40, 100.33e6)]);
        assert_eq!(view.list().len(), 2);
        for at_s in 4..=10 {
            frame(&mut view, at_s, &both);
        }
        let index = view.rows()[0].index;
        assert!(view.active(index));
        assert_eq!(shares(&view, index, 3), [Some(1.0); 3]);
        // Its name, by RDS; the file has none.
        view.name_station(100.3e6, "SDR DEMO ");
        assert_eq!(view.station_name(index), Some("SDR DEMO"));
        assert!(view.take_changes().is_empty());
        // Off the air, and then another band.
        for at_s in 11..=20 {
            frame(&mut view, at_s, &both[1..]);
        }
        assert!(!view.active(index));
        assert_eq!(view.quiet_for(index), Some(secs(10)));
        assert!(view.active(0));
        view.on_frame(secs(21), 433.92e6, 2_400_000);
        assert!(!view.active(0));
        // Another comes on.
        for at_s in 22..=24 {
            frame(&mut view, at_s, &[100.3e6, 100.5e6]);
        }
        assert_eq!(centers(&view.rows()), [100.3e6, 100.5e6, 101.7e6]);
    }

    #[test]
    fn two_are_judged_at_a_time_the_strongest_first_and_not_for_ever() {
        let mut view = ChannelsView::new(Vec::new());
        // Four carriers that never end.
        let on = |until: Duration| -> Vec<Event> {
            (0..4)
                .map(|n| Event {
                    above_floor_db: 20.0 + n as f32,
                    ..event(0, until.as_millis() as u64, 433.0e6 + 100e3 * n as f64)
                })
                .collect()
        };
        let mut asked: Vec<Vec<u64>> = Vec::new();
        for half in 4..20 {
            let now = Duration::from_millis(half * 500);
            view.set_now(now);
            view.set_open(&on(now));
            let questions = view.questions();
            // None more until those are answered, nor within half a second.
            assert!(view.questions().is_empty());
            let answers: Vec<Answer> = (questions.iter())
                .map(|&question| answer(question, Modulation::Carrier))
                .collect();
            if !answers.is_empty() {
                view.on_answers(&answers);
            }
            assert!(view.questions().is_empty());
            let place = |question: &Question| ((question.hz - 433.0e6) / 100e3).round() as u64;
            asked.push(questions.iter().map(place).collect());
        }
        // The two strongest six times, then the others have their turn.
        assert_eq!(asked[..6], vec![vec![3, 2]; 6]);
        assert_eq!(asked[6..12], vec![vec![1, 0]; 6]);
    }

    #[test]
    fn a_channel_the_user_hid_is_not_judged() {
        let mut view = ChannelsView::new(vec![Channel {
            name: None,
            center_hz: 433.5e6,
            width_hz: 10e3,
            hidden: true,
            mode: None,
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
