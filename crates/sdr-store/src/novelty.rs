//! What the novelty detector learns from: the bands the app listened to
//! and when, beside the events with their verdicts (`sdr_detect::novelty`).

use std::time::SystemTime;

use rusqlite::{Transaction, params};
use sdr_detect::Event;
use sdr_detect::novelty::{BUCKET_MS, Listening, Novelty, bucket, cell};

use crate::{SessionId, Store, StoreError, micros, unix_ms, unsigned};

/// What layout 4 adds: an event's verdict (`Verdict::code`; NULL when it
/// was not judged), where and when the judged events were, and the bands
/// listened to. Times are Unix milliseconds.
pub(crate) const TABLES: &str = "
ALTER TABLE events ADD COLUMN novelty INTEGER;
-- The judged events as the novelty detector keeps them: the bucket each
-- began in (BUCKET_MS) and the cells of its band (CELL_HZ). A week of a
-- busy band is millions of events and some thousands of these, read in a
-- moment at the start.
CREATE TABLE heard (
    bucket INTEGER NOT NULL,
    low_cell INTEGER NOT NULL,
    high_cell INTEGER NOT NULL,
    PRIMARY KEY (bucket, low_cell, high_cell)
) WITHOUT ROWID;
CREATE TABLE listened (
    id INTEGER PRIMARY KEY,
    session_id INTEGER NOT NULL REFERENCES sessions(id),
    from_unix_ms INTEGER NOT NULL,
    -- Moved on while the app listens.
    until_unix_ms INTEGER NOT NULL,
    low_hz REAL NOT NULL,
    high_hz REAL NOT NULL
);
CREATE INDEX listened_by_until ON listened(until_unix_ms);
";

/// One band the app listened to, from a start or a retune to the next.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BandId(i64);

impl Store {
    /// Notes that in `session` the app began listening to
    /// `low_hz..=high_hz` at `from`.
    pub fn begin_band(
        &mut self,
        session: SessionId,
        from: SystemTime,
        low_hz: f64,
        high_hz: f64,
    ) -> Result<BandId, StoreError> {
        self.connection.execute(
            "INSERT INTO listened (session_id, from_unix_ms, until_unix_ms, low_hz, high_hz)
             VALUES (?1, ?2, ?2, ?3, ?4)",
            params![session.0, unix_ms(from), low_hz, high_hz],
        )?;
        Ok(BandId(self.connection.last_insert_rowid()))
    }

    /// The app listened to `band` until `until`, or still does.
    pub fn band_until(&mut self, band: BandId, until: SystemTime) -> Result<(), StoreError> {
        self.connection.execute(
            "UPDATE listened SET until_unix_ms = MAX(until_unix_ms, ?2) WHERE id = ?1",
            params![band.0, unix_ms(until)],
        )?;
        Ok(())
    }

    /// What is usual, as kept from `since` on: the events that were judged
    /// (those that count, and only since the database has had this layout)
    /// and the bands listened to.
    pub fn usual(&self, since: SystemTime) -> Result<Novelty, StoreError> {
        let mut usual = Novelty::default();
        let mut heard = self
            .connection
            .prepare("SELECT bucket, low_cell, high_cell FROM heard WHERE bucket >= ?1")?;
        let from = bucket_of(since);
        let rows = heard.query_map([from], |row| {
            Ok((unsigned(row.get(0)?), row.get::<_, i64>(1)?, row.get(2)?))
        })?;
        for row in rows {
            let (bucket, low, high) = row?;
            usual.hear_cells(bucket, low..=high);
        }
        let mut bands = self.connection.prepare(
            "SELECT from_unix_ms, until_unix_ms, low_hz, high_hz FROM listened
             WHERE until_unix_ms >= ?1 ORDER BY from_unix_ms, id",
        )?;
        let rows = bands.query_map([unix_ms(since)], |row| {
            Ok(Listening {
                from_ms: unsigned(row.get(0)?),
                until_ms: unsigned(row.get(1)?),
                low_hz: row.get(2)?,
                high_hz: row.get(3)?,
            })
        })?;
        for band in rows {
            usual.listen(band?);
        }
        Ok(usual)
    }
}

/// Keeps where and when a judged event of `session` was, beside it.
pub(crate) fn hear(
    transaction: &Transaction,
    session: SessionId,
    event: &Event,
) -> Result<(), StoreError> {
    if event.novelty.is_none() {
        return Ok(());
    }
    let mut insert = transaction.prepare_cached(
        "INSERT OR IGNORE INTO heard (bucket, low_cell, high_cell)
         SELECT (started_unix_ms + ?2 / 1000) / ?3, ?4, ?5 FROM sessions WHERE id = ?1",
    )?;
    insert.execute(params![
        session.0,
        micros(event.start),
        signed(BUCKET_MS),
        cell(event.low_hz),
        cell(event.high_hz),
    ])?;
    Ok(())
}

/// The bucket `time` is in.
pub(crate) fn bucket_of(time: SystemTime) -> i64 {
    signed(bucket(unsigned(unix_ms(time))))
}

fn signed(value: u64) -> i64 {
    i64::try_from(value).unwrap_or(i64::MAX)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests::{event, noon, source};
    use sdr_detect::Verdict;
    use sdr_detect::novelty::{DAY_MS, bucket, cell};
    use std::time::{Duration, UNIX_EPOCH};

    const MINUTE: Duration = Duration::from_secs(60);
    const HOUR: Duration = Duration::from_secs(3600);
    const DAY: Duration = Duration::from_millis(DAY_MS);

    fn ms(time: SystemTime) -> u64 {
        time.duration_since(UNIX_EPOCH).unwrap().as_millis() as u64
    }

    fn judged(start_ms: u64, verdict: Verdict) -> sdr_detect::Event {
        sdr_detect::Event {
            novelty: Some(verdict),
            ..event(start_ms, 20.0)
        }
    }

    #[test]
    fn a_verdict_comes_back_with_its_event() {
        let mut store = Store::in_memory().unwrap();
        let session = store.begin_session(noon(), &source()).unwrap();
        let events = [judged(1_000, Verdict::New), event(2_000, 9.0)];
        store.add_events(session, &events).unwrap();
        let got = store.recent(UNIX_EPOCH, 10).unwrap();
        assert_eq!(got[0].event, events[1]);
        assert_eq!(got[1].event, events[0]);
    }

    #[test]
    fn the_usual_is_made_of_the_judged_events_and_the_bands_listened_to() {
        let mut store = Store::in_memory().unwrap();
        let yesterday = store.begin_session(noon() - DAY, &source()).unwrap();
        let band = store
            .begin_band(yesterday, noon() - DAY, 432.72e6, 435.12e6)
            .unwrap();
        store.band_until(band, noon() - DAY + 40 * MINUTE).unwrap();
        // Never back.
        store.band_until(band, noon() - DAY + MINUTE).unwrap();
        // Two in one bucket and cells, one judged later, one not judged:
        // weak, or from before this layout.
        let events = [
            judged(60_000, Verdict::Learning),
            judged(120_000, Verdict::Usual),
            judged(1_800_000, Verdict::New),
            event(240_000, 9.0),
        ];
        store.add_events(yesterday, &events).unwrap();
        let mut expected = Novelty::default();
        expected.listen(Listening {
            from_ms: ms(noon() - DAY),
            until_ms: ms(noon() - DAY + 40 * MINUTE),
            low_hz: 432.72e6,
            high_hz: 435.12e6,
        });
        for event in &events[..3] {
            let at = ms(noon() - DAY) + event.start.as_millis() as u64;
            expected.hear(at, event.low_hz, event.high_hz);
        }
        let usual = store.usual(noon() - 2 * DAY).unwrap();
        assert_eq!(usual, expected);
        // Judged as the detector would: the app listened 40 minutes
        // yesterday around this time, and heard this.
        let at = ms(noon()) + 10 * 60_000;
        assert_eq!(usual.judge(at, 433.42e6, 433.43e6), Verdict::Usual);
        assert_eq!(usual.judge(at, 434.42e6, 434.43e6), Verdict::New);
        // From `since` on only: a band that ended before is not there.
        let later = store.usual(noon() - DAY + HOUR).unwrap();
        assert_eq!(later, Novelty::default());
        assert_eq!(bucket(ms(noon())), ms(noon()) / 600_000);
        assert_eq!(cell(433.42e6), 86_684);
    }

    #[test]
    fn pruning_deletes_what_was_heard_and_listened_to_before_and_the_sessions_left_empty() {
        let mut store = Store::in_memory().unwrap();
        let old = store.begin_session(noon() - 3 * HOUR, &source()).unwrap();
        let band = store
            .begin_band(old, noon() - 3 * HOUR, 432.72e6, 435.12e6)
            .unwrap();
        store.band_until(band, noon() - 2 * HOUR).unwrap();
        store
            .add_events(old, &[judged(1_000, Verdict::New)])
            .unwrap();
        // Silent, and still listening at noon.
        let going_on = store.begin_session(noon() - 2 * HOUR, &source()).unwrap();
        let band = store
            .begin_band(going_on, noon() - 2 * HOUR, 432.72e6, 435.12e6)
            .unwrap();
        store.band_until(band, noon()).unwrap();
        store.prune(noon() - HOUR).unwrap();
        // What was heard went with the old session's band.
        let mut expected = Novelty::default();
        expected.listen(Listening {
            from_ms: ms(noon() - 2 * HOUR),
            until_ms: ms(noon()),
            low_hz: 432.72e6,
            high_hz: 435.12e6,
        });
        assert_eq!(store.usual(UNIX_EPOCH).unwrap(), expected);
        let sessions: i64 = store
            .connection
            .query_row("SELECT COUNT(*) FROM sessions", [], |row| row.get(0))
            .unwrap();
        assert_eq!(sessions, 1);
    }

    #[test]
    fn erasing_deletes_every_band_with_the_events() {
        let mut store = Store::in_memory().unwrap();
        let old = store.begin_session(noon() - HOUR, &source()).unwrap();
        store
            .begin_band(old, noon() - HOUR, 432.72e6, 435.12e6)
            .unwrap();
        let current = store.begin_session(noon(), &source()).unwrap();
        store
            .begin_band(current, noon(), 432.72e6, 435.12e6)
            .unwrap();
        store
            .add_events(current, &[judged(1_000, Verdict::New)])
            .unwrap();
        store.erase(current).unwrap();
        assert_eq!(store.usual(UNIX_EPOCH).unwrap(), Novelty::default());
        // What is listened to after that is kept as before.
        let band = store
            .begin_band(current, noon() + MINUTE, 432.72e6, 435.12e6)
            .unwrap();
        store.band_until(band, noon() + 2 * MINUTE).unwrap();
        let usual = store.usual(UNIX_EPOCH).unwrap();
        assert_eq!(
            usual.listened_ms(433.92e6, ms(noon()) + DAY_MS),
            MINUTE.as_millis() as u64
        );
    }
}
