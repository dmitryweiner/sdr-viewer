//! Channels: the pieces of the band events are sorted into. A channel is
//! the user's, from their file, or made where an event had none.

use sdr_dsp::mode::Mode;

use crate::detector::Event;

#[derive(Debug, Clone, PartialEq)]
pub struct Channel {
    /// The user's name for it; without one it goes by its frequency.
    pub name: Option<String>,
    pub center_hz: f64,
    pub width_hz: f64,
    /// Not shown, and no channel is made in its place: for what the user
    /// has seen enough of.
    pub hidden: bool,
    /// How it is listened to, once that is told of its signals; none for
    /// data too.
    pub mode: Option<Mode>,
}

impl Channel {
    /// Whether `hz` is in it. Nothing is in a channel the app made of what
    /// filled the band: it would take every signal of the band for itself.
    pub fn contains(&self, hz: f64) -> bool {
        !self.fills_the_band() && (hz - self.center_hz).abs() <= self.width_hz / 2.0
    }
}

impl Channel {
    /// Made for a signal, and nobody has said a word of it yet: neither the
    /// user, nor what its signals carry.
    pub fn unsettled(&self) -> bool {
        self.name.is_none() && !self.hidden && self.mode.is_none()
    }

    /// Made by an earlier build, wider than any is made now.
    fn fills_the_band(&self) -> bool {
        self.name.is_none() && !self.hidden && self.width_hz > MAX_WIDTH_HZ
    }
}

/// An event this far above the noise makes a channel where there is
/// none: the level from which the log shows events by default. Weaker
/// ones are mostly one bin of noise for one frame.
pub const MIN_ABOVE_DB: f32 = 10.0;

/// The narrowest channel made for an event: a carrier is a bin or two
/// wide, and the next burst of the same transmitter is never exactly
/// there.
pub const MIN_WIDTH_HZ: f64 = 10_000.0;

/// An event wider than this makes no channel: it is the whole band's noise
/// jumping up, or a transmitter too near. The widest signals worth a row,
/// LoRa's, are 500 kHz.
pub const MAX_WIDTH_HZ: f64 = 600_000.0;

/// A broadcast station's: they stand 100 kHz apart at the least, and none is
/// in another's.
pub const STATION_WIDTH_HZ: f64 = 180_000.0;

/// Channels made for events, at most: a band of noise bursts must not
/// grow the list for ever.
pub const MAX_MADE: usize = 500;

/// The channels in the order they came: first the user's file, then
/// those made here.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Channels {
    list: Vec<Channel>,
    made: usize,
}

impl Channels {
    /// Those of the user's file, without what filled the band once.
    pub fn new(mut list: Vec<Channel>) -> Self {
        list.retain(|channel| !channel.fills_the_band());
        Channels { list, made: 0 }
    }

    pub fn list(&self) -> &[Channel] {
        &self.list
    }

    /// The channel `hz` is in; of several, the one whose centre is
    /// nearest, but one that is settled before one that is not: the
    /// signals of a voice's channel are all its own.
    pub fn find(&self, hz: f64) -> Option<usize> {
        let rank = |index: usize| {
            let channel = &self.list[index];
            (channel.unsettled(), (channel.center_hz - hz).abs())
        };
        (0..self.list.len())
            .filter(|&index| self.list[index].contains(hz))
            .min_by(|&a, &b| {
                let ((loose_a, far_a), (loose_b, far_b)) = (rank(a), rank(b));
                loose_a.cmp(&loose_b).then(far_a.total_cmp(&far_b))
            })
    }

    /// Whether another channel for an event wants the place of one here.
    pub fn is_full(&self) -> bool {
        self.made >= MAX_MADE
    }

    /// Makes a channel of `event`, which is in none, in the place of
    /// channel `index`; whether it did: not every event makes one.
    pub fn replace(&mut self, index: usize, event: &Event) -> bool {
        let made = Self::made_of(event);
        let replaced = made.is_some();
        if let Some(made) = made {
            self.list[index] = made;
        }
        replaced
    }

    /// Channel `index` is heard in `mode` tuned to `hz`: that is what it
    /// is from now on.
    pub fn settle(&mut self, index: usize, mode: Mode, hz: f64) {
        let channel = &mut self.list[index];
        channel.mode = Some(mode);
        // The user's own stays where they put it.
        if channel.name.is_none() {
            let step = if mode.finely_tuned() { 10.0 } else { 1e3 };
            channel.center_hz = (hz / step).round() * step;
            channel.width_hz = match mode {
                Mode::Wfm => STATION_WIDTH_HZ,
                _ => mode.width_hz().max(MIN_WIDTH_HZ),
            };
        }
    }

    /// A broadcast station's channel, at `hz`; its number. Stations are
    /// few, and not counted among those made for events.
    pub fn add_station(&mut self, hz: f64) -> usize {
        self.list.push(Channel {
            name: None,
            center_hz: hz.round(),
            width_hz: STATION_WIDTH_HZ,
            hidden: false,
            mode: None,
        });
        self.list.len() - 1
    }

    fn made_of(event: &Event) -> Option<Channel> {
        let narrow = event.width_hz() <= MAX_WIDTH_HZ;
        (event.above_floor_db >= MIN_ABOVE_DB && narrow).then(|| Channel {
            name: None,
            // Whole kilohertz and tenths of one: what a person would
            // write into the file.
            center_hz: (event.center_hz() / 1e3).round() * 1e3,
            width_hz: (event.width_hz().max(MIN_WIDTH_HZ) / 100.0).round() * 100.0,
            hidden: false,
            mode: None,
        })
    }

    /// The channel of `event`, made now if it has none and is strong
    /// enough; the second part says whether it was made.
    pub fn admit(&mut self, event: &Event) -> Option<(usize, bool)> {
        if let Some(index) = self.find(event.center_hz()) {
            return Some((index, false));
        }
        if self.is_full() {
            return None;
        }
        self.list.push(Self::made_of(event)?);
        self.made += 1;
        Some((self.list.len() - 1, true))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    fn event(center_hz: f64, width_hz: f64, above_floor_db: f32) -> Event {
        Event {
            start: Duration::ZERO,
            duration: Duration::from_millis(40),
            low_hz: center_hz - width_hz / 2.0,
            high_hz: center_hz + width_hz / 2.0,
            peak_hz: center_hz,
            peak_dbfs: -40.0,
            above_floor_db,
            novelty: None,
        }
    }

    fn named(name: &str, center_hz: f64, width_hz: f64) -> Channel {
        Channel {
            name: Some(name.into()),
            center_hz,
            width_hz,
            hidden: false,
            mode: None,
        }
    }

    #[test]
    fn an_event_goes_to_the_channel_its_centre_is_in() {
        let mut channels = Channels::new(vec![
            named("LPD 1", 433.075e6, 25e3),
            named("LPD 2", 433.100e6, 25e3),
        ]);
        assert_eq!(
            channels.admit(&event(433.080e6, 9e3, 20.0)),
            Some((0, false))
        );
        assert_eq!(
            channels.admit(&event(433.105e6, 9e3, 20.0)),
            Some((1, false))
        );
        // On the edge both hold it; the nearer centre wins.
        assert_eq!(channels.find(433.0876e6), Some(1));
        assert_eq!(channels.find(433.0874e6), Some(0));
        assert_eq!(channels.find(433.2e6), None);
        // A weak event is counted where there is a channel.
        assert_eq!(
            channels.admit(&event(433.075e6, 1e3, 8.5)),
            Some((0, false))
        );
        assert_eq!(channels.list().len(), 2);
    }

    #[test]
    fn a_strong_event_without_a_channel_makes_one() {
        let mut channels = Channels::default();
        assert_eq!(channels.admit(&event(433.4752e6, 9_375.0, 9.9)), None);
        assert_eq!(
            channels.admit(&event(433.4752e6, 9_375.0, 15.0)),
            Some((0, true))
        );
        assert_eq!(
            channels.list(),
            [Channel {
                name: None,
                center_hz: 433.475e6,
                width_hz: 10_000.0,
                hidden: false,
                mode: None,
            }]
        );
        // The next burst, a little off, is the same channel.
        assert_eq!(
            channels.admit(&event(433.4775e6, 9_375.0, 15.0)),
            Some((0, false))
        );
        // The next channel of the grid is another.
        assert_eq!(
            channels.admit(&event(433.5e6, 9_375.0, 15.0)),
            Some((1, true))
        );
        // A wide signal gets a channel of its width.
        assert_eq!(
            channels.admit(&event(434.5e6, 180_468.75, 30.0)),
            Some((2, true))
        );
        assert_eq!(channels.list()[2].width_hz, 180_500.0);
    }

    #[test]
    fn what_fills_the_band_makes_no_channel_and_takes_nothing() {
        let mut channels = Channels::default();
        assert_eq!(channels.admit(&event(446.149e6, 2_400e3, 15.0)), None);
        // One that an earlier build wrote into the file is let be.
        let wide = Channel {
            name: None,
            ..named("", 446.149e6, 2_400e3)
        };
        assert!(!wide.contains(445.962e6));
        let mut channels = Channels::new(vec![wide.clone()]);
        assert!(channels.list().is_empty());
        assert_eq!(
            channels.admit(&event(445.962e6, 13e3, 60.0)),
            Some((0, true))
        );
        // The user's own gathers what is in it.
        let mut channels = Channels::new(vec![named("PMR", 446.1e6, 2_400e3)]);
        assert_eq!(
            channels.admit(&event(445.962e6, 13e3, 60.0)),
            Some((0, false))
        );
    }

    #[test]
    fn a_hidden_channel_takes_its_events_and_nothing_is_made_there() {
        let mut channels = Channels::new(vec![Channel {
            hidden: true,
            ..named("spike", 433.92e6, 10e3)
        }]);
        assert_eq!(
            channels.admit(&event(433.921e6, 2e3, 40.0)),
            Some((0, false))
        );
        assert_eq!(channels.list().len(), 1);
    }

    #[test]
    fn a_channel_told_is_where_it_is_heard_and_takes_its_signals_first() {
        let mut channels = Channels::default();
        channels.admit(&event(445.958e6, 9e3, 60.0));
        channels.admit(&event(445.967e6, 9e3, 60.0));
        assert_eq!(channels.find(445.966e6), Some(1));
        channels.settle(0, Mode::Nfm, 445.962_10e6);
        let told = &channels.list()[0];
        assert_eq!((told.center_hz, told.width_hz), (445.962e6, 12_500.0));
        assert_eq!(told.mode, Some(Mode::Nfm));
        // The one beside it, not told, is nearer: it was a piece of this.
        assert_eq!(channels.find(445.966e6), Some(0));
        assert_eq!(channels.find(445.970e6), Some(1));
        // A sideband's to ten hertz, wide enough for all of its voice.
        channels.admit(&event(144.302e6, 2e3, 20.0));
        channels.settle(2, Mode::Usb, 144.300_123e6);
        assert_eq!(channels.list()[2].center_hz, 144.300_12e6);
        assert!(channels.list()[2].contains(144.302_9e6));
        // The user's stays where they put it.
        let mut channels = Channels::new(vec![named("LPD 17", 433.475e6, 25e3)]);
        channels.settle(0, Mode::Nfm, 433.477e6);
        let mine = &channels.list()[0];
        assert_eq!((mine.center_hz, mine.width_hz), (433.475e6, 25e3));
        assert_eq!(mine.mode, Some(Mode::Nfm));
    }

    #[test]
    fn stations_on_neighbouring_channels_are_not_in_one_another() {
        let mut channels = Channels::default();
        for hz in [100.3e6, 100.4e6] {
            let index = channels.add_station(hz);
            channels.settle(index, Mode::Wfm, hz);
        }
        let list = channels.list();
        assert!(!list[0].contains(100.4e6) && !list[1].contains(100.3e6));
        // A piece of the first, and one of the second.
        assert_eq!(channels.find(100.33e6), Some(0));
        assert_eq!(channels.find(100.36e6), Some(1));
    }

    #[test]
    fn a_new_channel_may_take_the_place_of_another() {
        let mut channels = Channels::default();
        channels.admit(&event(433.1e6, 9e3, 20.0));
        assert!(!channels.is_full());
        assert!(!channels.replace(0, &event(433.5e6, 9e3, 5.0)));
        assert_eq!(channels.list()[0].center_hz, 433.1e6);
        assert!(channels.replace(0, &event(433.5e6, 9e3, 20.0)));
        assert_eq!(channels.list().len(), 1);
        assert_eq!(channels.list()[0].center_hz, 433.5e6);
    }

    #[test]
    fn only_so_many_channels_are_made() {
        let mut channels = Channels::new(vec![named("mine", 100e6, 10e3)]);
        for i in 0..MAX_MADE {
            let made = channels.admit(&event(200e6 + i as f64 * 20e3, 9e3, 20.0));
            assert_eq!(made, Some((i + 1, true)));
        }
        assert_eq!(channels.admit(&event(300e6, 9e3, 20.0)), None);
        // Those there keep taking events.
        assert_eq!(channels.admit(&event(200e6, 9e3, 20.0)), Some((1, false)));
    }
}
