//! The reader's side of the novelty detector: every ended event that
//! counts is judged against what is usual where and when it began, then
//! learnt; where and when the app listens is learnt as it goes, for the
//! store to keep too.

use std::time::{Duration, SystemTime, UNIX_EPOCH};

use sdr_core::SourceInfo;
use sdr_detect::Event;
use sdr_detect::novelty::{self, Listening, Novelty};

/// A band received, from when.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Band {
    center_hz: f64,
    sample_rate: u32,
    /// Stream time.
    since: Duration,
}

pub struct Judge {
    usual: Novelty,
    /// The wall-clock time of the stream's time zero, Unix milliseconds:
    /// the session's start, as the store has it.
    stream_start_ms: u64,
    /// The band being received, and the one before it: an event is
    /// told after the samples it began in, the last of a band after a
    /// retune.
    band: Band,
    band_before: Option<Band>,
    /// It listens to the band; not while a sweep goes over others.
    listening: bool,
    /// `usual`'s listenings from this one on are this run's.
    own: usize,
}

impl Judge {
    /// Starts with what earlier runs kept, listening to `source` from the
    /// stream's time zero, which was `stream_start` by the wall clock.
    pub fn new(usual: Novelty, stream_start: SystemTime, source: &SourceInfo) -> Self {
        let since = stream_start.duration_since(UNIX_EPOCH).unwrap_or_default();
        let own = usual.listenings();
        let mut judge = Judge {
            usual,
            stream_start_ms: since.as_millis() as u64,
            band: band(source, Duration::ZERO),
            band_before: None,
            listening: true,
            own,
        };
        judge.usual.listen(judge.listening());
        judge
    }

    /// The band being listened to, from when, as the store keeps it.
    pub fn listening(&self) -> Listening {
        let half = f64::from(self.band.sample_rate) / 2.0;
        let from_ms = self.wall_ms(self.band.since);
        Listening {
            from_ms,
            until_ms: from_ms,
            low_hz: self.band.center_hz - half,
            high_hz: self.band.center_hz + half,
        }
    }

    /// The source was retuned at stream time `at`: from then on the app
    /// listens to its new band, which is returned.
    pub fn tuned(&mut self, at: Duration, source: &SourceInfo) -> Listening {
        if self.listening {
            self.usual.listened_until(self.wall_ms(at));
        }
        self.listening = true;
        self.band_before = Some(self.band);
        self.band = band(source, at);
        let listening = self.listening();
        self.usual.listen(listening);
        listening
    }

    /// The app has listened until stream time `at`: when that was by the
    /// wall clock.
    pub fn until(&mut self, at: Duration) -> u64 {
        let until = self.wall_ms(at);
        if self.listening {
            self.usual.listened_until(until);
        }
        until
    }

    /// The app stops listening to its band at stream time `at` — a sweep
    /// goes over others — until it is `tuned` again; when that was by
    /// the wall clock.
    pub fn stop(&mut self, at: Duration) -> u64 {
        let until = self.until(at);
        self.listening = false;
        until
    }

    /// Judges the events that count, then learns them. The others — weak,
    /// one frame long, the receiver's own spike — keep no verdict.
    pub fn judge(&mut self, events: &mut [Event]) {
        for event in events {
            if !novelty::counts(event) || self.is_spike(event) {
                continue;
            }
            let at = self.wall_ms(event.start);
            event.novelty = Some(self.usual.judge(at, event.low_hz, event.high_hz));
            self.usual.hear(at, event.low_hz, event.high_hz);
        }
    }

    /// The user erased what was kept at stream time `at`: what was usual
    /// goes with it, and the app listens afresh from then.
    pub fn erase(&mut self, at: Duration) -> Listening {
        self.usual.clear();
        self.own = 0;
        self.band.since = at;
        self.band_before = None;
        let listening = self.listening();
        self.usual.listen(listening);
        listening
    }

    fn is_spike(&self, event: &Event) -> bool {
        let band = match self.band_before {
            Some(before) if event.start < self.band.since => before,
            _ => self.band,
        };
        event.is_spike_of(band.center_hz, band.sample_rate)
    }

    /// The session's start was `delta_ms` off by the GPS's time: from now
    /// on the wall clock is the one put right, and so is what this run
    /// listened to. What it judged and learnt before stays as it was.
    pub fn shift(&mut self, delta_ms: i64) {
        self.stream_start_ms = self.stream_start_ms.saturating_add_signed(delta_ms);
        self.usual.shift_listenings(self.own, delta_ms);
    }

    fn wall_ms(&self, stream: Duration) -> u64 {
        self.stream_start_ms + stream.as_millis() as u64
    }
}

fn band(source: &SourceInfo, since: Duration) -> Band {
    Band {
        center_hz: source.center_hz,
        sample_rate: source.sample_rate,
        since,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sdr_detect::Verdict;
    use sdr_detect::novelty::DAY_MS;

    /// 2026-11-12 14:00:00 UTC.
    const AT_MS: u64 = 1_794_492_000_000;

    fn at() -> SystemTime {
        UNIX_EPOCH + Duration::from_millis(AT_MS)
    }

    fn source(center_hz: f64) -> SourceInfo {
        SourceInfo {
            sample_rate: 2_400_000,
            center_hz,
            description: "test".into(),
        }
    }

    fn ms(ms: u64) -> Duration {
        Duration::from_millis(ms)
    }

    fn event(start_ms: u64, center_hz: f64, width_hz: f64) -> Event {
        Event {
            start: ms(start_ms),
            duration: ms(40),
            low_hz: center_hz - width_hz / 2.0,
            high_hz: center_hz + width_hz / 2.0,
            peak_hz: center_hz,
            peak_dbfs: -50.0,
            above_floor_db: 20.0,
            novelty: None,
        }
    }

    /// The app listened to 433.92 MHz for an hour yesterday at this time,
    /// and heard a burst on 433.425 MHz.
    fn yesterday() -> Novelty {
        let mut usual = Novelty::default();
        let from_ms = AT_MS - DAY_MS - 1_800_000;
        usual.listen(Listening {
            from_ms,
            until_ms: from_ms + 3_600_000,
            low_hz: 432.72e6,
            high_hz: 435.12e6,
        });
        usual.hear(AT_MS - DAY_MS, 433.42e6, 433.43e6);
        usual
    }

    #[test]
    fn events_that_count_are_judged_by_their_wall_clock_time() {
        let mut judge = Judge::new(yesterday(), at(), &source(433.92e6));
        let mut events = [
            event(1_000, 433.425e6, 9e3),
            event(1_000, 434.2e6, 9e3),
            // Weak, and one frame long.
            Event {
                above_floor_db: 9.0,
                ..event(1_000, 434.3e6, 9e3)
            },
            Event {
                duration: ms(10),
                ..event(1_000, 434.4e6, 9e3)
            },
        ];
        judge.judge(&mut events);
        let verdicts: Vec<_> = events.iter().map(|event| event.novelty).collect();
        assert_eq!(
            verdicts,
            [Some(Verdict::Usual), Some(Verdict::New), None, None]
        );
    }

    #[test]
    fn what_is_heard_is_learnt_after_it_is_judged() {
        let mut judge = Judge::new(yesterday(), at(), &source(433.92e6));
        let mut first = [event(1_000, 434.2e6, 9e3)];
        judge.judge(&mut first);
        assert_eq!(first[0].novelty, Some(Verdict::New));
        // Heard today is no day before: the same signal again is new too.
        let mut again = [event(60_000, 434.2e6, 9e3)];
        judge.judge(&mut again);
        assert_eq!(again[0].novelty, Some(Verdict::New));
        let tomorrow = AT_MS + DAY_MS;
        judge.until(ms(3_600_000));
        let usual = &judge.usual;
        assert_eq!(usual.judge(tomorrow, 434.195e6, 434.205e6), Verdict::Usual);
        assert_eq!(usual.judge(tomorrow, 434.5e6, 434.51e6), Verdict::New);
    }

    #[test]
    fn the_receivers_spike_is_left_out_by_the_band_the_event_began_in() {
        let mut judge = Judge::new(yesterday(), at(), &source(433.92e6));
        let tuned = judge.tuned(ms(2_000), &source(434.2e6));
        assert_eq!(tuned.from_ms, AT_MS + 2_000);
        assert_eq!((tuned.low_hz, tuned.high_hz), (433.0e6, 435.4e6));
        // The old band's spike told after the retune, the new band's, and a
        // spike-like carrier on the old centre in the new band.
        let mut events = [
            event(1_000, 433.92e6, 3e3),
            event(2_500, 434.2e6, 3e3),
            event(3_000, 433.92e6, 3e3),
        ];
        judge.judge(&mut events);
        let verdicts: Vec<_> = events.iter().map(|event| event.novelty).collect();
        assert_eq!(verdicts, [None, None, Some(Verdict::New)]);
    }

    #[test]
    fn listening_goes_on_until_told_and_moves_with_a_retune() {
        let mut judge = Judge::new(Novelty::default(), at(), &source(433.92e6));
        assert_eq!(
            judge.listening(),
            Listening {
                from_ms: AT_MS,
                until_ms: AT_MS,
                low_hz: 432.72e6,
                high_hz: 435.12e6,
            }
        );
        assert_eq!(judge.until(ms(1_200_000)), AT_MS + 1_200_000);
        judge.tuned(ms(1_800_000), &source(446.0e6));
        judge.until(ms(3_600_000));
        let tomorrow = AT_MS + DAY_MS;
        assert_eq!(judge.usual.listened_ms(433.92e6, tomorrow), 1_800_000);
        assert_eq!(judge.usual.listened_ms(446.0e6, tomorrow), 1_800_000);
    }

    #[test]
    fn a_sweep_is_no_listening_and_the_band_after_it_is_listened_to_from_then() {
        let mut judge = Judge::new(Novelty::default(), at(), &source(433.92e6));
        assert_eq!(judge.stop(ms(600_000)), AT_MS + 600_000);
        // While it sweeps, the band before goes on no longer.
        judge.until(ms(1_800_000));
        let back = judge.tuned(ms(2_400_000), &source(433.92e6));
        assert_eq!(back.from_ms, AT_MS + 2_400_000);
        judge.until(ms(3_000_000));
        let tomorrow = AT_MS + 40 * 60_000 + DAY_MS;
        // 10 minutes before the sweep, 10 after it, within the hour around.
        assert_eq!(judge.usual.listened_ms(433.92e6, tomorrow), 1_200_000);
    }

    #[test]
    fn with_its_clock_put_right_it_judges_by_the_right_time() {
        // The session began by a clock a day behind.
        let day = Duration::from_millis(DAY_MS);
        let mut judge = Judge::new(yesterday(), at() - day, &source(433.92e6));
        let mut before = [event(1_000, 433.425e6, 9e3)];
        judge.judge(&mut before);
        assert_eq!(before[0].novelty, Some(Verdict::Learning));
        judge.shift(i64::try_from(DAY_MS).unwrap());
        assert_eq!(judge.listening().from_ms, AT_MS);
        // Heard yesterday at this time: usual.
        let mut after = [event(2_000, 433.425e6, 9e3)];
        judge.judge(&mut after);
        assert_eq!(after[0].novelty, Some(Verdict::Usual));
    }

    #[test]
    fn this_run_s_listening_moves_with_the_clock_and_no_more() {
        let day = Duration::from_millis(DAY_MS);
        let mut judge = Judge::new(yesterday(), at() - day, &source(433.92e6));
        judge.until(ms(600_000));
        judge.shift(i64::try_from(DAY_MS).unwrap());
        judge.until(ms(1_200_000));
        // From the time put right on for 20 minutes, not from a day
        // before: before tomorrow, yesterday's hour and today's 20
        // minutes (stretched over the day, 200 minutes would count).
        let tomorrow = AT_MS + DAY_MS;
        assert_eq!(judge.usual.listened_ms(433.92e6, tomorrow), 4_800_000);
        assert_eq!(judge.usual.listened_ms(433.92e6, AT_MS), 3_600_000);
    }

    #[test]
    fn erasing_forgets_what_was_usual_and_listens_afresh() {
        let mut judge = Judge::new(yesterday(), at(), &source(433.92e6));
        judge.tuned(ms(1_000), &source(434.2e6));
        let fresh = judge.erase(ms(5_000));
        assert_eq!(fresh.from_ms, AT_MS + 5_000);
        assert_eq!((fresh.low_hz, fresh.high_hz), (433.0e6, 435.4e6));
        let mut events = [event(6_000, 433.425e6, 9e3)];
        judge.judge(&mut events);
        assert_eq!(events[0].novelty, Some(Verdict::Learning));
    }
}
