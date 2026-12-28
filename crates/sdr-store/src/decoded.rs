//! What the decoders read (layout 5): each message with its session, its
//! time, the decoder (layout 6), who sent it and the decoder's line as it wrote it, which is what
//! the message said is read from again (`sdr_decode::rtl433::parse`).

use std::time::{Duration, SystemTime, UNIX_EPOCH};

use rusqlite::params;
use sdr_decode::bridge::Decoder;
use sdr_decode::{Device, Message, rtl433};

use crate::{SessionId, Store, StoreError, micros, unix_ms, unsigned};

/// What layout 5 adds. Times are Unix milliseconds.
pub(crate) const TABLES: &str = "
CREATE TABLE decoded (
    id INTEGER PRIMARY KEY,
    session_id INTEGER NOT NULL REFERENCES sessions(id),
    -- The session's start plus the message's time in the stream.
    start_unix_ms INTEGER NOT NULL,
    stream_start_us INTEGER NOT NULL,
    model TEXT NOT NULL,
    channel TEXT,
    device_id TEXT,
    freq_hz REAL,
    rssi_db REAL,
    snr_db REAL,
    -- The decoder's line, as it wrote it.
    json TEXT NOT NULL
);
CREATE INDEX decoded_by_start ON decoded(start_unix_ms);
";

/// What layout 6 adds: the decoder, by its name (`Decoder::name`). Of the
/// messages kept before, `rtl_433`'s have the device's model, the other
/// decoders' their own name for one.
pub(crate) const DECODER: &str = "
ALTER TABLE decoded ADD COLUMN decoder TEXT NOT NULL DEFAULT 'rtl_433';
UPDATE decoded SET decoder = model
 WHERE model IN ('ADS-B', 'AIS', 'APRS', 'POCSAG', 'RDS');
";

/// A message as it lies in the database.
#[derive(Debug, Clone, PartialEq)]
pub struct StoredMessage {
    pub session: SessionId,
    /// When it began by the wall clock.
    pub start: SystemTime,
    /// The message; its `start` is the time in the session's stream.
    pub message: Message,
}

impl Store {
    /// Adds messages a decoder read in `session`, all or none.
    pub fn add_decoded(
        &mut self,
        session: SessionId,
        messages: &[Message],
    ) -> Result<(), StoreError> {
        let transaction = self.connection.transaction()?;
        {
            let mut insert = transaction.prepare_cached(
                "INSERT INTO decoded (session_id, start_unix_ms, stream_start_us, model,
                                      channel, device_id, freq_hz, rssi_db, snr_db, json,
                                      decoder)
                 SELECT ?1, started_unix_ms + ?2 / 1000, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10
                 FROM sessions WHERE id = ?1",
            )?;
            for message in messages {
                insert.execute(params![
                    session.0,
                    micros(message.start),
                    message.device.model,
                    message.device.channel,
                    message.device.id,
                    message.freq_hz,
                    message.rssi_db.map(f64::from),
                    message.snr_db.map(f64::from),
                    message.json,
                    message.decoder.name(),
                ])?;
            }
        }
        transaction.commit()?;
        Ok(())
    }

    /// The latest `limit` messages that began at `since` or later, the
    /// newest first.
    pub fn decoded_since(
        &self,
        since: SystemTime,
        limit: usize,
    ) -> Result<Vec<StoredMessage>, StoreError> {
        let mut select = self.connection.prepare_cached(
            "SELECT session_id, start_unix_ms, stream_start_us, model, channel, device_id,
                    freq_hz, rssi_db, snr_db, json, decoder
             FROM decoded WHERE start_unix_ms >= ?1
             ORDER BY start_unix_ms DESC, id DESC LIMIT ?2",
        )?;
        let limit = i64::try_from(limit).unwrap_or(i64::MAX);
        let rows = select.query_map(params![unix_ms(since), limit], |row| {
            let json: String = row.get(9)?;
            let decoder: String = row.get(10)?;
            // What it said is read from the line as the decoder wrote it.
            let (placed, fields) = rtl433::parse(&json)
                .map_or((false, Vec::new()), |(_, said)| (said.placed, said.fields));
            Ok(StoredMessage {
                session: SessionId(row.get(0)?),
                start: UNIX_EPOCH + Duration::from_millis(unsigned(row.get(1)?)),
                message: Message {
                    start: Duration::from_micros(unsigned(row.get(2)?)),
                    placed,
                    // A later build's decoder this one does not know.
                    decoder: Decoder::named(&decoder).unwrap_or(Decoder::Rtl433),
                    device: Device {
                        model: row.get(3)?,
                        channel: row.get(4)?,
                        id: row.get(5)?,
                    },
                    fields,
                    freq_hz: row.get(6)?,
                    rssi_db: row.get::<_, Option<f64>>(7)?.map(|db| db as f32),
                    snr_db: row.get::<_, Option<f64>>(8)?.map(|db| db as f32),
                    json,
                },
            })
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// Deletes every message `decoder` read: `X` twice on the decoders'
    /// screen. The other decoders', the events and the sessions stay.
    /// Returns how many went.
    pub fn erase_decoded(&mut self, decoder: Decoder) -> Result<u64, StoreError> {
        let removed = self
            .connection
            .execute("DELETE FROM decoded WHERE decoder = ?1", [decoder.name()])?;
        Ok(removed as u64)
    }

    /// How many messages there are in all.
    pub fn decoded_count(&self) -> Result<u64, StoreError> {
        let count: i64 = self
            .connection
            .query_row("SELECT COUNT(*) FROM decoded", [], |row| row.get(0))?;
        Ok(unsigned(count))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests::{event, noon, source};

    /// The tyre heard on the air (testdata/tpms433.cu8), `start_ms` into
    /// the stream.
    pub(crate) fn tyre(start_ms: u64) -> Message {
        let json = r#"{"time" : "@0.030000s", "model" : "Toyota", "type" : "TPMS", "id" : "d78481b0", "status" : 128, "pressure_PSI" : 32.500, "temperature_C" : 19.000, "mic" : "CRC", "mod" : "FSK", "freq1" : 433.935, "freq2" : 433.885, "rssi" : -32.700, "snr" : 20.100, "noise" : -52.800}"#;
        let (_, mut message) = rtl433::parse(json).unwrap();
        message.start = Duration::from_millis(start_ms);
        message
    }

    /// A ship, `start_ms` into the stream.
    pub(crate) fn ship(start_ms: u64) -> Message {
        let json = r#"{"model":"AIS","id":"211000001","shipname":"SEA STAR","freq":162.025}"#;
        let (_, mut message) = rtl433::parse(json).unwrap();
        message.start = Duration::from_millis(start_ms);
        message.decoder = Decoder::Ais;
        message
    }

    #[test]
    fn a_message_comes_back_as_it_was_with_its_wall_clock_time() {
        let mut store = Store::in_memory().unwrap();
        let session = store.begin_session(noon(), &source()).unwrap();
        store.add_decoded(session, &[tyre(94_426)]).unwrap();
        let got = store.decoded_since(UNIX_EPOCH, 10).unwrap();
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].session, session);
        assert_eq!(got[0].start, noon() + Duration::from_millis(94_426));
        assert_eq!(got[0].message, tyre(94_426));
        assert_eq!(store.decoded_count().unwrap(), 1);
    }

    #[test]
    fn the_latest_since_a_time_come_the_newest_first() {
        let mut store = Store::in_memory().unwrap();
        let session = store.begin_session(noon(), &source()).unwrap();
        let tyres: Vec<Message> = [1_000, 2_000, 3_000].map(tyre).into();
        store.add_decoded(session, &tyres).unwrap();
        let since = noon() + Duration::from_millis(1_500);
        let got = store.decoded_since(since, 10).unwrap();
        let starts: Vec<u128> = got
            .iter()
            .map(|kept| kept.message.start.as_millis())
            .collect();
        assert_eq!(starts, [3_000, 2_000]);
        assert_eq!(store.decoded_since(UNIX_EPOCH, 1).unwrap().len(), 1);
    }

    #[test]
    fn erasing_deletes_a_decoder_s_messages_and_none_of_the_others_nor_the_events() {
        let mut store = Store::in_memory().unwrap();
        let earlier = store.begin_session(noon(), &source()).unwrap();
        store.add_decoded(earlier, &[tyre(1_000)]).unwrap();
        let session = store
            .begin_session(noon() + Duration::from_secs(60), &source())
            .unwrap();
        store
            .add_decoded(session, &[tyre(1_000), ship(1_500), tyre(2_000)])
            .unwrap();
        store.add_events(session, &[event(500, 12.0)]).unwrap();
        assert_eq!(store.erase_decoded(Decoder::Rtl433).unwrap(), 3);
        let left = store.decoded_since(UNIX_EPOCH, 10).unwrap();
        assert_eq!(left.len(), 1);
        assert_eq!(left[0].message, ship(1_500));
        assert_eq!(store.erase_decoded(Decoder::Ais).unwrap(), 1);
        assert_eq!(store.decoded_count().unwrap(), 0);
        assert_eq!(store.count().unwrap(), 1);
    }

    #[test]
    fn messages_of_an_unknown_session_are_not_stored() {
        let mut store = Store::in_memory().unwrap();
        store.add_decoded(SessionId(42), &[tyre(0)]).unwrap();
        assert_eq!(store.decoded_count().unwrap(), 0);
    }

    #[test]
    fn pruning_deletes_old_messages_and_keeps_the_sessions_of_those_left() {
        let mut store = Store::in_memory().unwrap();
        let hour = Duration::from_secs(3600);
        let old = store.begin_session(noon() - 3 * hour, &source()).unwrap();
        let straddling = store.begin_session(noon() - hour, &source()).unwrap();
        store.add_decoded(old, &[tyre(0)]).unwrap();
        // One before noon, one after, and no event in that session.
        store
            .add_decoded(straddling, &[tyre(60_000), tyre(5_400_000)])
            .unwrap();
        store.prune(noon()).unwrap();
        let got = store.decoded_since(UNIX_EPOCH, 10).unwrap();
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].session, straddling);
        assert_eq!(got[0].message.start, Duration::from_millis(5_400_000));
    }

    #[test]
    fn erasing_the_log_leaves_what_the_decoders_read() {
        let mut store = Store::in_memory().unwrap();
        let hour = Duration::from_secs(3600);
        let old = store.begin_session(noon() - hour, &source()).unwrap();
        let current = store.begin_session(noon(), &source()).unwrap();
        store.add_events(old, &[event(0, 10.0)]).unwrap();
        store.add_decoded(old, &[tyre(1_000)]).unwrap();
        assert_eq!(store.erase(current).unwrap(), 1);
        assert_eq!(store.count().unwrap(), 0);
        let got = store.decoded_since(UNIX_EPOCH, 10).unwrap();
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].session, old);
    }
}
