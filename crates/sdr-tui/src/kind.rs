//! What a channel carries — something one can listen to, or data — as far
//! as it has been told: which second of it to judge next, and what the
//! judgements come to. Told of its samples by the worker
//! (`sdr_dsp::modulation::tell`); all times are stream time.

use std::time::Duration;

use sdr_decode::listen::Mode;
use sdr_detect::Event;
use sdr_dsp::modulation::{Modulation, Told};

/// How much of a transmission is judged.
pub const JUDGED: Duration = Duration::from_secs(1);

/// Signals no further apart are one transmission: a sideband's syllables
/// are events of their own. As the squelch holds.
const GAP: Duration = sdr_detect::squelch::HANG;

/// A transmission that ended longer ago is let be: what is judged at a
/// time is cut out as one piece.
const LATE: Duration = Duration::from_millis(1500);

/// A channel told is judged again so much later: one second may mislead.
const TOLD_REST: Duration = Duration::from_secs(10);

/// One not told is judged again half a second later: a radio is keyed for a
/// second or two, with a word in it somewhere. After `PATIENT` judgements
/// of one transmission in vain it waits a second, then twice as long each
/// time, up to `UNTOLD_REST_MOST`: a carrier that never ends must not keep
/// the worker from the others.
const UNTOLD_REST: Duration = Duration::from_millis(500);
const PATIENT: u32 = 6;
const UNTOLD_REST_MOST: Duration = Duration::from_secs(8);

/// What a channel carries.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// It can be listened to, in this mode.
    Heard(Mode),
    /// Data, or digital voice: nothing here plays it.
    Data,
}

impl Kind {
    /// What `modulation` tells of a channel; nothing for a carrier alone:
    /// it may be a radio before its first word.
    pub fn of(modulation: Modulation) -> Option<Kind> {
        match modulation {
            Modulation::Carrier => None,
            Modulation::Fsk | Modulation::Ook => Some(Kind::Data),
            _ => Mode::for_modulation(modulation).map(Kind::Heard),
        }
    }

    /// The word on the channel's row.
    pub fn word(self) -> &'static str {
        match self {
            Kind::Heard(mode) => mode.name(),
            Kind::Data => "data",
        }
    }
}

/// A second of a signal to be judged.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Question {
    /// The signal's middle and width, as the detector saw it: the
    /// stronger a signal, the wider its skirts over the floor.
    pub hz: f64,
    pub width_hz: f64,
    pub from: Duration,
    pub to: Duration,
}

/// What was told of it: nothing when it is not sure, or its samples are
/// gone.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Answer {
    pub question: Question,
    pub told: Option<Told>,
}

/// The latest transmission of a channel: its signals with gaps up to
/// `GAP`.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Transmission {
    from: Duration,
    until: Duration,
    /// Its strongest signal's middle, width and level.
    hz: f64,
    width_hz: f64,
    above_db: f32,
}

/// What a channel carries and how that is being told.
#[derive(Debug, Clone, Default)]
pub struct Carried {
    latest: Option<Transmission>,
    told: Option<Kind>,
    /// Where to tune to hear it.
    hz: Option<f64>,
    /// Something to hear judged for the first time, or another kind than
    /// the one told, and the end of the second it was: it is told when
    /// another second says the same.
    doubted: Option<(Kind, Duration)>,
    /// The end of the second last asked about.
    asked: Option<Duration>,
    /// Judgements of this transmission in a row that told nothing.
    in_vain: u32,
}

impl Carried {
    /// Told in an earlier run, tuned to `hz`.
    pub fn known(kind: Kind, hz: f64) -> Self {
        Carried {
            told: Some(kind),
            hz: Some(hz),
            ..Carried::default()
        }
    }

    pub fn told(&self) -> Option<Kind> {
        self.told
    }

    /// Something to hear that one second alone told of: not to be relied on,
    /// but worth showing at once.
    pub fn guessed(&self) -> Option<Mode> {
        match (self.told, self.doubted) {
            (None, Some((Kind::Heard(mode), _))) => Some(mode),
            _ => None,
        }
    }

    /// Whether it was ever asked about.
    pub fn judged(&self) -> bool {
        self.asked.is_some()
    }

    /// Where to tune to hear it, once it is told.
    pub fn hz(&self) -> Option<f64> {
        self.hz
    }

    /// Takes a signal of the channel, one still going on again and again.
    pub fn on_signal(&mut self, event: &Event) {
        let (start, end) = (event.start, event.start + event.duration);
        let signal = Transmission {
            from: start,
            until: end,
            hz: event.center_hz(),
            width_hz: event.width_hz(),
            above_db: event.above_floor_db,
        };
        match &mut self.latest {
            Some(latest) if start <= latest.until + GAP && latest.from <= end + GAP => {
                latest.from = latest.from.min(start);
                latest.until = latest.until.max(end);
                if signal.above_db >= latest.above_db {
                    (latest.hz, latest.width_hz) = (signal.hz, signal.width_hz);
                    latest.above_db = signal.above_db;
                }
            }
            // The end of one before the latest: come late.
            Some(latest) if end < latest.from => {}
            _ => {
                self.latest = Some(signal);
                self.in_vain = 0;
            }
        }
    }

    /// The second of the channel worth judging as of `now`, if there is
    /// one.
    pub fn question(&self, now: Duration) -> Option<Question> {
        let latest = self.latest?;
        let long_enough = latest.until.saturating_sub(latest.from) >= JUDGED;
        let rest = match (self.told, self.doubted) {
            (Some(_), None) => TOLD_REST,
            _ if self.in_vain < PATIENT => UNTOLD_REST,
            _ => (JUDGED * (1 << (self.in_vain - PATIENT).min(10))).min(UNTOLD_REST_MOST),
        };
        let rested = self.asked.is_none_or(|asked| latest.until >= asked + rest);
        // The classifier knows nothing of broadcast stations.
        let narrow = Mode::of(latest.hz) != Mode::Wfm;
        (long_enough && latest.until + LATE >= now && rested && narrow).then(|| Question {
            hz: latest.hz,
            width_hz: latest.width_hz,
            from: latest.until - JUDGED,
            to: latest.until,
        })
    }

    /// Who is judged first: the strongest, those judged in vain too many
    /// times after the others. A radio beside the receiver comes with
    /// dozens of its own harmonics.
    pub fn urgency(&self) -> (bool, f32) {
        let above_db = self.latest.map_or(0.0, |latest| latest.above_db);
        (self.in_vain < PATIENT, above_db)
    }

    /// `question` is on its way.
    pub fn ask(&mut self, question: &Question) {
        self.asked = Some(question.to);
    }

    /// Takes what was told. What can be heard is told by two seconds that
    /// agree, no part of one in the other: one second of data in twenty
    /// passes for a voice, and a channel once told stays on the list. A kind told stays until two
    /// say another. A carrier between them is a pause and says nothing.
    pub fn on_answer(&mut self, answer: &Answer) {
        let Some(told) = answer.told else {
            self.in_vain += 1;
            self.doubted = None;
            return;
        };
        let Some(kind) = Kind::of(told.modulation) else {
            self.in_vain += 1;
            return;
        };
        self.in_vain = 0;
        let at_once = match self.told {
            Some(before) => before == kind,
            None => kind == Kind::Data,
        };
        if !at_once {
            match self.doubted {
                Some((doubted, _)) if doubted != kind => {}
                Some((_, to)) if answer.question.from >= to => {}
                Some(_) => return,
                None => {}
            }
            let agreed = self.doubted.is_some_and(|(doubted, _)| doubted == kind);
            if !agreed {
                self.doubted = Some((kind, answer.question.to));
                self.hz = Some(answer.question.hz + told.offset_hz);
                return;
            }
        }
        self.told = Some(kind);
        self.doubted = None;
        self.hz = Some(answer.question.hz + told.offset_hz);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ms(ms: u64) -> Duration {
        Duration::from_millis(ms)
    }

    fn signal(start_ms: u64, duration_ms: u64) -> Event {
        Event {
            start: ms(start_ms),
            duration: ms(duration_ms),
            low_hz: 144.296e6,
            high_hz: 144.304e6,
            peak_hz: 144.3e6,
            peak_dbfs: -40.0,
            above_floor_db: 20.0,
            novelty: None,
        }
    }

    fn carried(signals: &[(u64, u64)]) -> Carried {
        let mut carried = Carried::default();
        for &(start, duration) in signals {
            carried.on_signal(&signal(start, duration));
        }
        carried
    }

    /// Asks, and answers with `modulation` 100 Hz up.
    fn judge(carried: &mut Carried, now_ms: u64, modulation: Option<Modulation>) {
        let question = carried.question(ms(now_ms)).expect("a question");
        carried.ask(&question);
        let told = modulation.map(|modulation| Told {
            modulation,
            offset_hz: 100.0,
        });
        carried.on_answer(&Answer { question, told });
    }

    #[test]
    fn the_last_second_of_a_transmission_is_asked_about() {
        assert_eq!(carried(&[]).question(ms(0)), None);
        assert_eq!(carried(&[(500, 990)]).question(ms(1_500)), None);
        let asked = Question {
            hz: 144.3e6,
            width_hz: 8e3,
            from: ms(1_500),
            to: ms(2_500),
        };
        assert_eq!(carried(&[(500, 2_000)]).question(ms(2_600)), Some(asked));
        // One that ended a while ago is not cut out any more.
        assert_eq!(carried(&[(500, 2_000)]).question(ms(4_100)), None);
    }

    #[test]
    fn a_sidebands_syllables_are_one_transmission_and_a_hoppers_bursts_are_not() {
        let syllables = carried(&[(0, 400), (600, 300), (1_100, 300)]);
        let question = syllables.question(ms(1_400)).unwrap();
        assert_eq!((question.from, question.to), (ms(400), ms(1_400)));
        assert_eq!(carried(&[(0, 400), (700, 700)]).question(ms(1_400)), None);
        let hops: Vec<(u64, u64)> = (0..10).map(|n| (n * 2_920, 50)).collect();
        assert_eq!(carried(&hops).question(ms(26_330)), None);
    }

    #[test]
    fn a_long_signal_that_ends_after_shorter_ones_joins_them() {
        let one = carried(&[(0, 100), (1_000, 100), (50, 1_200)]);
        assert_eq!(one.question(ms(1_250)).unwrap().to, ms(1_250));
    }

    #[test]
    fn it_is_asked_where_its_strongest_signal_is() {
        let mut one = carried(&[(0, 900)]);
        let mut strong = signal(1_000, 500);
        strong.above_floor_db = 30.0;
        (strong.low_hz, strong.high_hz) = (144.300e6, 144.306e6);
        one.on_signal(&strong);
        one.on_signal(&signal(1_600, 100));
        assert_eq!(one.question(ms(1_700)).unwrap().hz, 144.303e6);
    }

    #[test]
    fn a_piece_of_a_broadcast_station_is_not_asked_about() {
        let mut station = signal(0, 2_000);
        (station.low_hz, station.high_hz) = (101.29e6, 101.3e6);
        let mut one = Carried::default();
        one.on_signal(&station);
        assert_eq!(one.question(ms(2_000)), None);
    }

    #[test]
    fn what_is_told_once_stands_until_two_judgements_say_another() {
        let mut one = carried(&[(0, 59_000)]);
        judge(&mut one, 59_000, Some(Modulation::Fm));
        assert_eq!(one.told(), None);
        one.on_signal(&signal(0, 60_000));
        judge(&mut one, 60_000, Some(Modulation::Fm));
        assert_eq!(one.told(), Some(Kind::Heard(Mode::Nfm)));
        assert_eq!(one.hz(), Some(144.3e6 + 100.0));
        // It rests, then is judged again: doubted, then told anew.
        one.on_signal(&signal(0, 69_000));
        assert_eq!(one.question(ms(69_000)), None);
        one.on_signal(&signal(0, 70_000));
        judge(&mut one, 70_000, Some(Modulation::Am));
        assert_eq!(one.told(), Some(Kind::Heard(Mode::Nfm)));
        // A pause between words is no judgement against either.
        one.on_signal(&signal(0, 71_000));
        judge(&mut one, 71_000, Some(Modulation::Carrier));
        assert_eq!(one.told(), Some(Kind::Heard(Mode::Nfm)));
        one.on_signal(&signal(0, 73_000));
        judge(&mut one, 73_000, Some(Modulation::Am));
        assert_eq!(one.told(), Some(Kind::Heard(Mode::Am)));
    }

    #[test]
    fn one_doubt_does_not_outlive_a_judgement_that_agrees_with_what_was_told() {
        let mut one = carried(&[(0, 9_000)]);
        for (until, modulation) in [
            (9_000, Modulation::Fm),
            (10_000, Modulation::Fm),
            (20_000, Modulation::Fsk),
            (21_000, Modulation::Fm),
            (31_000, Modulation::Fsk),
        ] {
            one.on_signal(&signal(0, until));
            judge(&mut one, until, Some(modulation));
        }
        assert_eq!(one.told(), Some(Kind::Heard(Mode::Nfm)));
    }

    #[test]
    fn a_voice_is_told_by_two_seconds_in_a_row_and_data_by_one() {
        let told = |judgements: &[Option<Modulation>]| {
            let mut one = Carried::default();
            for (second, &modulation) in (1..).zip(judgements) {
                // Each a transmission of its own.
                one.on_signal(&signal(second * 5_000, 1_500));
                judge(&mut one, second * 5_000 + 1_500, modulation);
            }
            one.told()
        };
        let nfm = Some(Kind::Heard(Mode::Nfm));
        let (fm, carrier) = (Some(Modulation::Fm), Some(Modulation::Carrier));
        assert_eq!(told(&[fm]), None);
        assert_eq!(told(&[fm, fm]), nfm);
        assert_eq!(told(&[fm, carrier, fm]), nfm);
        assert_eq!(told(&[fm, None, fm]), None);
        assert_eq!(told(&[Some(Modulation::Fsk)]), Some(Kind::Data));
    }

    #[test]
    fn one_second_of_a_voice_is_a_guess_until_another_agrees() {
        // On for 2.2 s, as a radio is keyed for a word, looked at twice a
        // second.
        let mut one = Carried::default();
        one.on_signal(&signal(0, 1_100));
        judge(&mut one, 1_100, Some(Modulation::Fm));
        assert_eq!((one.guessed(), one.told()), (Some(Mode::Nfm), None));
        assert_eq!(one.hz(), Some(144.3e6 + 100.0));
        // Half of this second was judged already.
        one.on_signal(&signal(0, 1_600));
        judge(&mut one, 1_600, Some(Modulation::Fm));
        assert_eq!((one.guessed(), one.told()), (Some(Mode::Nfm), None));
        one.on_signal(&signal(0, 2_200));
        judge(&mut one, 2_200, Some(Modulation::Fm));
        assert_eq!(one.guessed(), None);
        assert_eq!(one.told(), Some(Kind::Heard(Mode::Nfm)));
        // What was no voice after all is no guess any more, and data none.
        let mut one = carried(&[(0, 1_100)]);
        judge(&mut one, 1_100, Some(Modulation::Fm));
        one.on_signal(&signal(0, 1_600));
        judge(&mut one, 1_600, None);
        assert_eq!(one.guessed(), None);
    }

    #[test]
    fn one_not_told_is_asked_about_ever_more_rarely_until_it_sends_anew() {
        let mut one = carried(&[(0, 1_000)]);
        let mut asked = Vec::new();
        for until in 1..40 {
            one.on_signal(&signal(0, until * 1_000));
            if one.question(ms(until * 1_000)).is_some() {
                asked.push(until);
                judge(&mut one, until * 1_000, None);
            }
        }
        // Six times at once, here a second apart, then ever more rarely.
        assert_eq!(asked, [1, 2, 3, 4, 5, 6, 7, 9, 13, 21, 29, 37]);
        one.on_signal(&signal(40_000, 1_000));
        assert!(one.question(ms(41_000)).is_some());
    }

    #[test]
    fn each_modulation_is_heard_or_data_and_a_carrier_neither() {
        let word = |modulation| Kind::of(modulation).map(Kind::word);
        assert_eq!(word(Modulation::Fm), Some("NFM"));
        assert_eq!(word(Modulation::Am), Some("AM"));
        assert_eq!(word(Modulation::Usb), Some("USB"));
        assert_eq!(word(Modulation::Lsb), Some("LSB"));
        assert_eq!(word(Modulation::Morse), Some("CW"));
        assert_eq!(word(Modulation::Fsk), Some("data"));
        assert_eq!(word(Modulation::Ook), Some("data"));
        assert_eq!(word(Modulation::Carrier), None);
    }
}
