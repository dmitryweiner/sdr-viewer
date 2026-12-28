//! The thread that pulls samples from the source, so the interface never
//! waits for the radio.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender, SyncSender, TrySendError};
use std::time::{Duration, Instant};

use sdr_core::rate::RateMeter;
use sdr_core::{Hop, Iq, IqRing, Source, SourceInfo, SpectrumFrame};
use sdr_decode::bridge::{DecoderUpdate, Feed};
use sdr_decode::listen::Listen;
use sdr_detect::novelty::Listening;
use sdr_detect::{Alert, DensityMap, Event, Levels};
use sdr_tui::fragment::Fragment;
use sdr_tui::kind::Answer;
use sdr_tui::{Command, SourceState, SourceStatus};

use crate::classify::{self, Seconds};
use crate::judge::Judge;
use crate::pipeline::{Output, Pipeline};
use crate::record::{self, Recorder, Step};
use crate::sound::SoundFeed;
use crate::sweep::{Sweep, SweepClock};

/// Samples per read: ~7 ms at 2.4 MS/s.
pub const CHUNK: usize = 16 * 1024;

/// How often the measured rate is reported.
const REPORT_EVERY: Duration = Duration::from_millis(500);

/// Ended events, and alerts, kept for an interface that is not taking
/// them; beyond this the oldest are lost.
const MAX_WAITING_EVENTS: usize = 10_000;

/// The same for a sweep's pieces: some 6 kB each.
const MAX_WAITING_HOPS: usize = 1_000;

/// What the reader tells the interface.
#[derive(Debug, PartialEq)]
pub enum Update {
    Status(SourceStatus),
    /// A frame for the screen with the detector's floor under it.
    Frame(SpectrumFrame, Levels),
    /// Events that have ended, in the order they ended.
    Events(Vec<Event>),
    /// The events going on now, as far as they have got.
    OpenEvents(Vec<Event>),
    /// Rules met by events going on, in the order they were met.
    Alerts(Vec<Alert>),
    /// The source after a command changed it.
    Source(SourceInfo),
    /// A command that could not be carried out, and why.
    Notice(String),
    /// What was asked for and took a while is done.
    Done(String),
    /// From the sound's thread: `heard` is better heard as `better`.
    Better {
        heard: Listen,
        better: Listen,
    },
    /// The picture of this event, or none: its samples are not held.
    Picture(Event, Option<Fragment>),
    /// What the seconds of the channels asked about carry, as far as it
    /// could be told.
    Classified(Vec<Answer>),
    /// How often each frequency was at each level, with every frame
    /// while the interface watches it.
    Density(DensityMap),
    /// From the mesh's thread, not the reader's.
    Mesh(sdr_mesh::update::MeshUpdate),
    /// From the GPS's thread, not the reader's.
    Gps(sdr_gps::GpsUpdate),
    /// The alerts' recordings have reached their limit: no more are made.
    RecordingsFull,
    /// Pieces of the sweep's range, in the order they were measured.
    Hops(Vec<Hop>),
    /// From the decoders' bridge, not the reader.
    Decoder(DecoderUpdate),
    /// The sweep of this range has begun; with none, it has stopped.
    Sweep(Option<(f64, f64)>),
}

/// What the store is told, in the order it happened.
#[derive(Debug, Clone, PartialEq)]
pub enum Kept {
    /// An event has ended: keep it.
    Event(Event),
    /// The user erased the log: delete what is kept.
    EraseAll,
    /// The app began listening to a band: at the start, after a retune,
    /// after the log was erased.
    Band(Listening),
    /// It listened to it until then, Unix milliseconds.
    Until(u64),
    /// A decoder read a message: from the decoders' bridge, not the
    /// reader.
    Decoded(sdr_decode::Message),
    /// The user erased a decoder's messages: delete those kept.
    EraseDecoded(sdr_decode::bridge::Decoder),
    /// The session's start was this many milliseconds off by the GPS's
    /// time: move what was kept of it, and time what comes from it put
    /// right.
    Clock(i64),
}

/// Work on an event's samples that is not the reader's to do.
#[derive(Debug, Clone, PartialEq)]
pub enum Job {
    /// Write them to the disk.
    Save(Cut),
    /// Make the event's picture of them.
    Picture(Cut),
    /// Tell what the channels of these samples carry.
    Classify(Seconds),
    /// A step of recording on an alert.
    Record(Record),
    /// The stream's start was this many milliseconds off by the GPS's
    /// time: what is saved or recorded after is timed from it put right.
    Clock(i64),
}

/// A step of recording on an alert (see `record::Step`), with the
/// samples cut from the ring.
#[derive(Debug, Clone, PartialEq)]
pub enum Record {
    Start {
        id: u64,
        first: u64,
        center_hz: f64,
        width_hz: f64,
        alert: Alert,
        source: SourceInfo,
    },
    Mark {
        id: u64,
        alert: Alert,
    },
    Samples {
        id: u64,
        samples: Vec<[u8; 2]>,
    },
    End {
        id: u64,
    },
}

/// Samples around an event, cut from the ring.
#[derive(Debug, Clone, PartialEq)]
pub struct Cut {
    pub samples: Vec<[u8; 2]>,
    /// The number of the first of them in the stream.
    pub first_sample: u64,
    /// The source as it received them.
    pub source: SourceInfo,
    pub event: Event,
}

/// Kept before and after an event that is saved: how it began and ended
/// is a part of it.
const AROUND_EVENT: Duration = Duration::from_millis(50);

/// The most of an event its picture is made of: its beginning. Copying
/// all 30 s of a carrier out of the ring for every row the selection
/// passes would hold the reader up.
const PICTURE_LIMIT: Duration = Duration::from_secs(3);

/// Where the reader puts what is to be kept; each may be missing.
#[derive(Default)]
pub struct Sinks {
    /// Gets every ended event, and when reading stops — however it
    /// stops — the events still on, ended there.
    pub events: Option<Sender<Vec<Kept>>>,
    /// Holds the latest samples, for an event's picture and for saving.
    pub ring: IqRing,
    /// Gets the samples cut out for an event, with what to do with them.
    pub jobs: Option<Sender<Job>>,
    /// Judges the ended events before they go anywhere: whether each was
    /// new. Only with a database, which keeps what is usual.
    pub judge: Option<Judge>,
    /// Gets the samples read, for `rtl_433`: not while sweeping.
    pub decode: Option<Feed>,
    /// Gets the samples read while a channel is listened to, and whether
    /// its squelch is open: not while sweeping.
    pub sound: Option<SoundFeed>,
}

/// Reads until the source ends or fails, or `stop` is set, sending spectrum
/// frames and the source's status to `updates`, and carrying out `commands`
/// between reads. Frames and status the interface has no room for are
/// dropped: reception never waits for drawing. Ended events wait for room
/// instead, and the last of them go out before the end is reported.
pub fn run(
    mut source: impl Source,
    updates: SyncSender<Update>,
    commands: Receiver<Command>,
    stop: Arc<AtomicBool>,
    sinks: Sinks,
) {
    let Sinks {
        events: store,
        mut ring,
        jobs,
        mut judge,
        mut decode,
        mut sound,
    } = sinks;
    // Where `rtl_433` hears, when not where it would by itself.
    let mut chosen: Option<f64> = None;
    // The channel listened to.
    let mut listening: Option<Listen> = None;
    let started = Instant::now();
    let mut meter = RateMeter::new(REPORT_EVERY);
    let mut buf = vec![Iq::new(0.0, 0.0); CHUNK];
    let mut pipeline = Pipeline::new(source.info().sample_rate);
    // Ended events: those of the latest read, and those the interface has
    // not taken yet.
    let mut fresh: Vec<Event> = Vec::new();
    let mut events: Vec<Event> = Vec::new();
    // Alerts the interface has not taken yet, and those of the latest read.
    let mut alerts: Vec<Alert> = Vec::new();
    let mut fresh_alerts: Vec<Alert> = Vec::new();
    // Recording on an alert needs the ring, from which it takes its
    // samples, and the worker, which writes them.
    let mut recorder = Recorder::new(source.info().sample_rate);
    let mut steps: Vec<Step> = Vec::new();
    let (mut unrecorded_told, mut crowded_told) = (false, false);
    // Samples at full scale and all samples since the last report.
    let (mut clipped, mut seen) = (0u64, 0u64);
    let status = |state, rate, clipped: f64, lost| {
        Update::Status(SourceStatus {
            rate,
            state,
            clipped,
            lost,
        })
    };
    let share = |clipped: u64, seen: u64| clipped as f64 / seen.max(1) as f64;
    let tell = |told: Vec<Kept>| {
        if let (Some(store), false) = (&store, told.is_empty()) {
            let _ = store.send(told);
        }
    };
    let keep = |events: Vec<Event>| tell(events.into_iter().map(Kept::Event).collect());
    // Samples read: the stream's time.
    let mut samples = 0u64;
    let rate = f64::from(source.info().sample_rate);
    let stream_time = |samples: u64| Duration::from_secs_f64(samples as f64 / rate);
    if let Some(judge) = &judge {
        tell(vec![Kept::Band(judge.listening())]);
    }
    // The sweep going on, the pieces the interface has not taken, and
    // the centre the sweep began from: where stopping it returns.
    let mut sweep: Option<(Sweep, SweepClock)> = None;
    let mut hops: Vec<Hop> = Vec::new();
    let mut before_sweep = source.info().center_hz;
    while !stop.load(Ordering::Relaxed) {
        for command in commands.try_iter() {
            let done = match command {
                Command::Tune(center_hz) => match source.tune(center_hz) {
                    Ok(()) => {
                        // A sweep ends: the receiver listens there.
                        if sweep.take().is_some() {
                            let _ = updates.send(Update::Sweep(None));
                        }
                        if let Some(judge) = &mut judge {
                            let band = judge.tuned(stream_time(samples), &source.info());
                            tell(vec![Kept::Band(band)]);
                        }
                        // What is held was another band; so is what is
                        // being recorded.
                        recorder.end_all(&mut steps);
                        hand_steps(&mut steps, &ring, &source.info(), jobs.as_ref());
                        ring.clear();
                        Ok(Some(Update::Source(source.info())))
                    }
                    Err(err) => Err(err.to_string()),
                },
                Command::Gain(change) => match source.set_gain(change) {
                    Ok(()) => Ok(Some(Update::Source(source.info()))),
                    Err(err) => Err(err.to_string()),
                },
                // Whoever writes the file says when it is done.
                Command::SaveIq(event) => {
                    hand_over(&ring, event, source.info(), jobs.as_ref(), None, Job::Save)
                        .map(|()| None)
                }
                // No picture is an answer, not a complaint: the selection
                // just went over an event whose samples are gone.
                Command::Picture(event) => {
                    let asked = event.clone();
                    let limit = Some(PICTURE_LIMIT);
                    let handed = hand_over(
                        &ring,
                        event,
                        source.info(),
                        jobs.as_ref(),
                        limit,
                        Job::Picture,
                    );
                    Ok(handed.err().map(|_| Update::Picture(asked, None)))
                }
                // Without samples nothing is told, and that is said: the
                // interface waits for the answer before it asks again.
                Command::Classify(questions) => {
                    let seconds = classify::cut(&ring, source.info(), &questions);
                    let handed = seconds
                        .zip(jobs.as_ref())
                        .is_some_and(|(cut, jobs)| jobs.send(Job::Classify(cut)).is_ok());
                    let untold = || Update::Classified(classify::untold(&questions));
                    Ok((!handed).then(untold))
                }
                Command::WatchDensity(watched) => {
                    pipeline.watch_density(watched);
                    Ok(None)
                }
                Command::ResetDensity => {
                    pipeline.reset_density();
                    Ok(None)
                }
                Command::EraseEvents => {
                    // Those the interface has not taken are erased too;
                    // the store has had them already, before this word.
                    events.clear();
                    let mut told = vec![Kept::EraseAll];
                    // What was usual goes with what was heard.
                    if let Some(judge) = &mut judge {
                        told.push(Kept::Band(judge.erase(stream_time(samples))));
                    }
                    tell(told);
                    Ok(None)
                }
                // The mesh's writer's, not the source's.
                Command::EraseMesh => Ok(None),
                // In order with the bridge's messages: those it handed
                // the store before go, those after stay.
                Command::EraseDecoded(decoder) => {
                    tell(vec![Kept::EraseDecoded(decoder)]);
                    Ok(None)
                }
                // In order with the events: the store moves what it kept
                // of the session before what comes after.
                Command::Clock(delta_ms) => {
                    if let Some(judge) = &mut judge {
                        judge.shift(delta_ms);
                    }
                    tell(vec![Kept::Clock(delta_ms)]);
                    if let Some(jobs) = &jobs {
                        let _ = jobs.send(Job::Clock(delta_ms));
                    }
                    Ok(None)
                }
                Command::AddRule(rule) => {
                    pipeline.add_rule(rule);
                    Ok(None)
                }
                // A recording going on goes on to its end.
                Command::RemoveRule(band) => {
                    pipeline.remove_rules(&band);
                    Ok(None)
                }
                Command::RecordRule(band) => {
                    pipeline.set_record(&band);
                    Ok(None)
                }
                // The bridge says where it hears.
                Command::DecodeAt(hz) => {
                    chosen = Some(hz);
                    Ok(None)
                }
                Command::Listen(listen) => {
                    listening = listen;
                    pipeline.listen(listen.and_then(|listen| listen.squelch()));
                    Ok(None)
                }
                Command::Sweep(Some((low_hz, high_hz))) => {
                    let next_rate = source.info().sample_rate;
                    let next = Sweep::new(low_hz, high_hz, next_rate);
                    let from = source.info().center_hz;
                    match source.tune(next.center()) {
                        Ok(()) => {
                            if sweep.is_none() {
                                before_sweep = from;
                                // What was going on ends where the sweep
                                // begins, and so does listening there.
                                let mut ended = pipeline.finish();
                                if let Some(judge) = &mut judge {
                                    judge.judge(&mut ended);
                                    tell(vec![Kept::Until(judge.stop(stream_time(samples)))]);
                                }
                                keep(ended.clone());
                                events.extend(ended);
                                recorder.end_all(&mut steps);
                                hand_steps(&mut steps, &ring, &source.info(), jobs.as_ref());
                            }
                            ring.clear();
                            // Another range goes on with the same clock.
                            let clock = match sweep.take() {
                                Some((_, clock)) => clock,
                                None => SweepClock::new(samples, next_rate, Instant::now()),
                            };
                            sweep = Some((next, clock));
                            Ok(Some(Update::Sweep(Some((low_hz, high_hz)))))
                        }
                        Err(err) => Err(err.to_string()),
                    }
                }
                // Back where the receiver was before the sweep.
                Command::Sweep(None) => match sweep.take() {
                    None => Ok(None),
                    Some(_) => {
                        let _ = updates.send(Update::Sweep(None));
                        match source.tune(before_sweep) {
                            Ok(()) => {
                                if let Some(judge) = &mut judge {
                                    let band = judge.tuned(stream_time(samples), &source.info());
                                    tell(vec![Kept::Band(band)]);
                                }
                                ring.clear();
                                Ok(Some(Update::Source(source.info())))
                            }
                            Err(err) => Err(err.to_string()),
                        }
                    }
                },
            };
            // The answer to a key press must not get lost: wait for room.
            let _ = match done {
                Ok(Some(update)) => updates.send(update),
                Ok(None) => Ok(()),
                Err(why) => updates.send(Update::Notice(why)),
            };
        }
        match source.read(&mut buf) {
            Ok(0) => {
                if !alerts.is_empty() {
                    let _ = updates.send(Update::Alerts(alerts));
                }
                if !events.is_empty() {
                    let _ = updates.send(Update::Events(events));
                }
                if !hops.is_empty() {
                    let _ = updates.send(Update::Hops(hops));
                }
                let _ = updates.send(Update::OpenEvents(pipeline.open_events()));
                // The end must not get lost either: wait for room.
                let state = status(
                    SourceState::Ended,
                    0.0,
                    share(clipped, seen),
                    source.lost_samples(),
                );
                let _ = updates.send(state);
                break;
            }
            Ok(n) => {
                samples += n as u64;
                clipped += sdr_core::clip::clipped(&buf[..n]) as u64;
                seen += n as u64;
                if let Some((active, clock)) = &mut sweep {
                    // The detector and all that follows it stand still;
                    // the stream's time goes on, with the clock's.
                    let caught_up = clock.samples(samples, Instant::now());
                    let skipped = n as u64 + (caught_up - samples);
                    samples = caught_up;
                    ring.skip(skipped);
                    pipeline.skip(skipped);
                    if let Some(hop) = active.push(&buf[..n], &source.info(), stream_time(samples))
                    {
                        hops.push(hop);
                        if let Err(err) = source.tune(active.center()) {
                            sweep = None;
                            let _ =
                                updates.send(Update::Notice(format!("the sweep stopped: {err}")));
                            let _ = updates.send(Update::Sweep(None));
                        }
                    }
                    if !hops.is_empty() {
                        let batch = Update::Hops(std::mem::take(&mut hops));
                        if let Err(TrySendError::Full(Update::Hops(waiting))) =
                            updates.try_send(batch)
                        {
                            hops = waiting;
                            let extra = hops.len().saturating_sub(MAX_WAITING_HOPS);
                            hops.drain(..extra);
                        }
                    }
                } else {
                    ring.push(&buf[..n]);
                    let info = source.info();
                    if let Some(feed) = &mut decode {
                        let window_hz = feed.window(&info, chosen);
                        let first = samples - n as u64;
                        if !feed.hand(&buf[..n], first, &info, window_hz) {
                            decode = None;
                        }
                    }
                    pipeline.push(&buf[..n], &info, |output| match output {
                        Output::Frame(frame, levels) => {
                            let _ = updates.try_send(Update::Frame(frame, levels));
                        }
                        Output::Event(event) => fresh.push(event),
                        Output::Density(map) => {
                            let _ = updates.try_send(Update::Density(map));
                        }
                        Output::Alert(alert) => fresh_alerts.push(alert),
                    });
                    if let (Some(feed), Some(listen)) = (&mut sound, listening)
                        && listen.heard_in(info.center_hz, info.sample_rate)
                        && !feed.hand(&buf[..n], &info, listen, pipeline.squelch_open())
                    {
                        sound = None;
                    }
                    let recording = ring.capacity() > 0 && jobs.is_some();
                    for alert in &fresh_alerts {
                        if recording {
                            let recorded = recorder.on_alert(alert, ring.held(), &mut steps);
                            if !recorded && !crowded_told {
                                crowded_told = true;
                                let why = format!(
                                    "alert on {} not recorded: {} recordings run already (told once)",
                                    alert.rule,
                                    record::AT_ONCE
                                );
                                let _ = updates.send(Update::Notice(why));
                            }
                        } else if alert.record && !unrecorded_told {
                            unrecorded_told = true;
                            let why =
                                "alerts are not recorded: no samples are held (--iq-buffer is 0)";
                            let _ = updates.send(Update::Notice(why.into()));
                        }
                    }
                    alerts.append(&mut fresh_alerts);
                    if recorder.is_recording() {
                        recorder.on_read(ring.held(), |number| pipeline.is_on(number), &mut steps);
                    }
                    hand_steps(&mut steps, &ring, &source.info(), jobs.as_ref());
                    if !alerts.is_empty() {
                        let batch = Update::Alerts(std::mem::take(&mut alerts));
                        if let Err(TrySendError::Full(Update::Alerts(waiting))) =
                            updates.try_send(batch)
                        {
                            alerts = waiting;
                            let extra = alerts.len().saturating_sub(MAX_WAITING_EVENTS);
                            alerts.drain(..extra);
                        }
                    }
                    if let Some(judge) = &mut judge {
                        judge.judge(&mut fresh);
                    }
                    keep(fresh.clone());
                    events.append(&mut fresh);
                    if !events.is_empty() {
                        let batch = Update::Events(std::mem::take(&mut events));
                        if let Err(TrySendError::Full(Update::Events(waiting))) =
                            updates.try_send(batch)
                        {
                            events = waiting;
                            let extra = events.len().saturating_sub(MAX_WAITING_EVENTS);
                            events.drain(..extra);
                        }
                    }
                }
                if meter.record(started.elapsed(), n as u64) {
                    if let (Some(judge), None) = (&mut judge, &sweep) {
                        tell(vec![Kept::Until(judge.until(stream_time(samples)))]);
                    }
                    let _ = updates.try_send(Update::OpenEvents(pipeline.open_events()));
                    let state = status(
                        SourceState::Running,
                        meter.rate(),
                        share(clipped, seen),
                        source.lost_samples(),
                    );
                    let _ = updates.try_send(state);
                    (clipped, seen) = (0, 0);
                }
            }
            Err(err) => {
                let state = status(
                    SourceState::Failed(err.to_string()),
                    0.0,
                    share(clipped, seen),
                    source.lost_samples(),
                );
                let _ = updates.send(state);
                break;
            }
        }
    }
    let mut last = pipeline.finish();
    // A sweep's last band was not listened to.
    let until = judge
        .as_mut()
        .map(|judge| {
            judge.judge(&mut last);
            judge.until(stream_time(samples))
        })
        .filter(|_| sweep.is_none());
    keep(last);
    tell(until.map(Kept::Until).into_iter().collect());
    // What is being recorded ends with the reading.
    recorder.end_all(&mut steps);
    hand_steps(&mut steps, &ring, &source.info(), jobs.as_ref());
}

/// Hands the recording's steps to the worker, with their samples cut
/// from the ring.
fn hand_steps(
    steps: &mut Vec<Step>,
    ring: &IqRing,
    source: &SourceInfo,
    jobs: Option<&Sender<Job>>,
) {
    for step in steps.drain(..) {
        let record = match step {
            Step::Start {
                id,
                first,
                center_hz,
                width_hz,
                alert,
            } => Record::Start {
                id,
                first,
                center_hz,
                width_hz,
                alert,
                source: source.clone(),
            },
            Step::Mark { id, alert } => Record::Mark { id, alert },
            Step::Samples { id, range } => Record::Samples {
                id,
                samples: ring.copy(range),
            },
            Step::End { id } => Record::End { id },
        };
        if let Some(jobs) = jobs {
            let _ = jobs.send(Job::Record(record));
        }
    }
}

/// Cuts the samples of `event` out of the ring and hands them over as a
/// job: the copy is quick, the disk and the FFTs are not the reader's to
/// wait for.
fn hand_over(
    ring: &IqRing,
    event: Event,
    source: SourceInfo,
    jobs: Option<&Sender<Job>>,
    limit: Option<Duration>,
    job: impl FnOnce(Cut) -> Job,
) -> Result<(), String> {
    let Some(jobs) = jobs else {
        return Err("nothing here works on samples".into());
    };
    if ring.capacity() == 0 {
        return Err("no samples are held: --iq-buffer is 0".into());
    }
    let rate = f64::from(source.sample_rate);
    let sample = |time: Duration| (time.as_secs_f64() * rate).round() as u64;
    let held = ring.held();
    let (start, end) = (sample(event.start), sample(event.start + event.duration));
    if end <= held.start || start >= held.end {
        return Err(format!(
            "this event's samples are gone: the last {} s on this frequency are held",
            ring.capacity() as f64 / rate
        ));
    }
    let around = sample(AROUND_EVENT);
    let first_sample = start.saturating_sub(around).max(held.start);
    let end = (end + around).min(limit.map_or(u64::MAX, |limit| first_sample + sample(limit)));
    let cut = Cut {
        samples: ring.copy(first_sample..end),
        first_sample,
        source,
        event,
    };
    jobs.send(job(cut))
        .map_err(|_| "the thread that works on samples has stopped".into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pipeline::FFT_SIZE;
    use sdr_core::Hop;
    use sdr_core::file::{FileSource, SampleFormat};
    use sdr_core::generator::{Generator, GeneratorConfig};
    use sdr_core::{GainChange, SourceError};
    use sdr_detect::{Rule, Verdict};
    use sdr_tui::kind::Question;
    use std::io::Cursor;
    use std::sync::mpsc::{Sender, channel, sync_channel};

    fn info() -> SourceInfo {
        SourceInfo {
            sample_rate: 1000,
            center_hz: 1e6,
            description: "test".into(),
        }
    }

    fn events_to(store: Sender<Vec<Kept>>) -> Sinks {
        Sinks {
            events: Some(store),
            ..Sinks::default()
        }
    }

    fn updates(source: impl Source) -> Vec<Update> {
        updates_after(source, &[])
    }

    /// Everything the reader sends when `commands` are waiting at its start.
    fn updates_after(source: impl Source, commands: &[Command]) -> Vec<Update> {
        let (tx, rx) = sync_channel(64);
        let (command_tx, command_rx) = channel();
        for command in commands {
            command_tx.send(command.clone()).unwrap();
        }
        run(
            source,
            tx,
            command_rx,
            Arc::new(AtomicBool::new(false)),
            Sinks::default(),
        );
        rx.try_iter().collect()
    }

    /// A generator that ends after a number of reads.
    struct Brief(Generator, usize);

    impl Source for Brief {
        fn info(&self) -> SourceInfo {
            self.0.info()
        }
        fn read(&mut self, buf: &mut [Iq]) -> Result<usize, SourceError> {
            if self.1 == 0 {
                return Ok(0);
            }
            self.1 -= 1;
            self.0.read(buf)
        }
        fn tune(&mut self, center_hz: f64) -> Result<(), SourceError> {
            self.0.tune(center_hz)
        }
    }

    /// Two passes of 430–440 MHz over the demo scene, and some.
    fn sweeping() -> Brief {
        Brief(Generator::new(GeneratorConfig::demo()), 110)
    }

    fn hops_of(got: &[Update]) -> Vec<&Hop> {
        got.iter()
            .filter_map(|update| match update {
                Update::Hops(hops) => Some(hops),
                _ => None,
            })
            .flatten()
            .collect()
    }

    #[test]
    fn a_sweep_measures_piece_after_piece_while_the_detector_stands_still() {
        let range = (430e6, 440e6);
        let (tx, rx) = sync_channel(1024);
        let (command_tx, command_rx) = channel();
        command_tx.send(Command::Sweep(Some(range))).unwrap();
        run(
            sweeping(),
            tx,
            command_rx,
            Arc::new(AtomicBool::new(false)),
            Sinks::default(),
        );
        let got: Vec<Update> = rx.try_iter().collect();
        assert_eq!(got[0], Update::Sweep(Some(range)));
        let hops = hops_of(&got);
        let order: Vec<(u64, usize)> = hops.iter().map(|hop| (hop.pass, hop.index)).collect();
        assert_eq!(
            order[..8],
            [
                (0, 0),
                (0, 1),
                (0, 2),
                (0, 3),
                (0, 4),
                (0, 5),
                (1, 0),
                (1, 1)
            ]
        );
        // The carrier at 433.5 MHz in the second piece, 30 dB over the floor.
        let carrier = hops[1].max_db.iter().copied().fold(f32::MIN, f32::max);
        assert!(
            carrier - hops[1].floor_db > 30.0,
            "{carrier} over {}",
            hops[1].floor_db
        );
        // Nothing of the detector's: no frames, no events.
        assert!(!got.iter().any(|update| matches!(
            update,
            Update::Frame(..) | Update::Events(_) | Update::Alerts(_)
        )));
        // Each piece later in the stream than the one before.
        assert!(hops.windows(2).all(|pair| pair[0].time < pair[1].time));
    }

    #[test]
    fn stopping_a_sweep_returns_to_the_band_before_and_the_detector_goes_on() {
        let commands = [Command::Sweep(Some((430e6, 440e6))), Command::Sweep(None)];
        let got = updates_after(demo(), &commands);
        assert_eq!(got[0], Update::Sweep(Some((430e6, 440e6))));
        assert_eq!(got[1], Update::Sweep(None));
        match &got[2] {
            Update::Source(info) => assert_eq!(info.center_hz, 433.92e6),
            other => panic!("{other:?}"),
        }
        assert!(got.iter().any(|update| matches!(update, Update::Frame(..))));
        assert!(hops_of(&got).is_empty());
    }

    #[test]
    fn tuning_ends_a_sweep_there() {
        let commands = [Command::Sweep(Some((430e6, 440e6))), Command::Tune(434.0e6)];
        let got = updates_after(demo(), &commands);
        assert_eq!(got[1], Update::Sweep(None));
        match &got[2] {
            Update::Source(info) => assert_eq!(info.center_hz, 434.0e6),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn a_recording_cannot_sweep() {
        let source = FileSource::new(
            Cursor::new(vec![127u8; 100]),
            SampleFormat::Cu8,
            info(),
            false,
        );
        let got = updates_after(source, &[Command::Sweep(Some((430e6, 440e6)))]);
        assert_eq!(
            got[0],
            Update::Notice("not supported: a recording cannot be retuned".into())
        );
    }

    #[test]
    fn while_it_sweeps_nothing_is_listened_to_and_the_band_after_is() {
        let (tx, _rx) = sync_channel(1024);
        let (command_tx, command_rx) = channel();
        let (store_tx, store_rx) = channel();
        command_tx
            .send(Command::Sweep(Some((430e6, 440e6))))
            .unwrap();
        let sinks = Sinks {
            judge: Some(judge()),
            ..events_to(store_tx)
        };
        run(
            sweeping(),
            tx,
            command_rx,
            Arc::new(AtomicBool::new(false)),
            sinks,
        );
        let stored: Vec<Kept> = store_rx.iter().flatten().collect();
        let listening = Listening {
            from_ms: AT_MS,
            until_ms: AT_MS,
            low_hz: 432.72e6,
            high_hz: 435.12e6,
        };
        // The band from the start, listened to until the sweep began at
        // once; nothing after: the sweep's bands were not listened to.
        assert_eq!(stored, [Kept::Band(listening), Kept::Until(AT_MS)]);
        // Stopped, the band before is listened to again.
        let (tx, _rx) = sync_channel(1024);
        let (command_tx, command_rx) = channel();
        let (store_tx, store_rx) = channel();
        command_tx
            .send(Command::Sweep(Some((430e6, 440e6))))
            .unwrap();
        command_tx.send(Command::Sweep(None)).unwrap();
        let sinks = Sinks {
            judge: Some(judge()),
            ..events_to(store_tx)
        };
        run(
            Brief(demo().0, 2),
            tx,
            command_rx,
            Arc::new(AtomicBool::new(false)),
            sinks,
        );
        let stored: Vec<Kept> = store_rx.iter().flatten().collect();
        assert_eq!(
            stored[..3],
            [
                Kept::Band(listening),
                Kept::Until(AT_MS),
                Kept::Band(listening)
            ]
        );
        assert!(matches!(stored.last(), Some(Kept::Until(_))));
    }

    /// What the bridge was handed when `commands` were waiting at the start.
    fn handed(reads: usize, commands: &[Command]) -> Vec<sdr_decode::bridge::Piece> {
        let (tx, _rx) = sync_channel(1024);
        let (command_tx, command_rx) = channel();
        for command in commands {
            command_tx.send(command.clone()).unwrap();
        }
        let frequencies = sdr_decode::bridge::Frequencies::default();
        let (feed, inlet) = sdr_decode::bridge::channel(reads, frequencies);
        let sinks = Sinks {
            decode: Some(feed),
            ..Sinks::default()
        };
        let source = Brief(Generator::new(GeneratorConfig::demo()), reads);
        run(
            source,
            tx,
            command_rx,
            Arc::new(AtomicBool::new(false)),
            sinks,
        );
        inlet.waiting().collect()
    }

    #[test]
    fn the_bridge_is_handed_every_read_with_its_place_and_its_window() {
        let pieces = handed(5, &[]);
        assert_eq!(pieces.len(), 5);
        let mut next = 0;
        for piece in &pieces {
            assert_eq!(piece.first, next);
            assert_eq!((piece.center_hz, piece.rate), (433.92e6, 2_400_000));
            assert_eq!((piece.window_hz, piece.dropped), (433.92e6, 0));
            next += piece.samples.len() as u64;
        }
        assert_eq!(next, 5 * CHUNK as u64);
    }

    #[test]
    fn the_window_chosen_is_where_the_bridge_hears_while_the_band_holds_it() {
        let pieces = handed(2, &[Command::DecodeAt(434.2e6)]);
        assert!(pieces.iter().all(|piece| piece.window_hz == 434.2e6));
        // Beyond what the band hears well: where it would by itself.
        let pieces = handed(2, &[Command::DecodeAt(435.0e6)]);
        assert!(pieces.iter().all(|piece| piece.window_hz == 433.92e6));
    }

    #[test]
    fn while_it_sweeps_the_bridge_is_handed_nothing() {
        let pieces = handed(5, &[Command::Sweep(Some((430e6, 440e6)))]);
        assert_eq!(pieces, []);
    }

    /// What the sound's thread was handed when `commands` were waiting at
    /// the start, `reads` of the demo later.
    fn heard(reads: usize, commands: &[Command]) -> Vec<crate::sound::Piece> {
        let (tx, _rx) = sync_channel(1024);
        let (command_tx, command_rx) = channel();
        for command in commands {
            command_tx.send(command.clone()).unwrap();
        }
        let (feed, inlet) = crate::sound::channel_of(reads);
        let sinks = Sinks {
            sound: Some(feed),
            ..Sinks::default()
        };
        let source = Brief(Generator::new(GeneratorConfig::demo()), reads);
        run(
            source,
            tx,
            command_rx,
            Arc::new(AtomicBool::new(false)),
            sinks,
        );
        inlet.waiting().collect()
    }

    fn listen(hz: f64, mode: sdr_decode::listen::Mode) -> Command {
        Command::Listen(Some(sdr_decode::listen::Listen {
            hz,
            mode,
            auto: false,
        }))
    }

    #[test]
    fn listening_hands_every_read_with_its_channel_and_the_squelch_s_word() {
        use sdr_decode::listen::Mode;
        assert_eq!(heard(5, &[]), []);
        // The demo's burst at 434.2 MHz: on from the start for 0.3 s.
        let pieces = heard(10, &[listen(434.2e6, Mode::Nfm)]);
        assert_eq!(pieces.len(), 10);
        for piece in &pieces {
            assert_eq!((piece.center_hz, piece.rate), (433.92e6, 2_400_000));
            assert_eq!(piece.listen.hz, 434.2e6);
            assert_eq!(piece.samples.len(), CHUNK);
        }
        // Closed until the detector's first frame, then open.
        let open: Vec<bool> = pieces.iter().map(|piece| piece.open).collect();
        assert_eq!(open[..3], [false, true, true]);
        assert!(open.iter().skip(1).all(|&open| open));
        // Nothing beside it.
        let pieces = heard(10, &[listen(434.25e6, Mode::Nfm)]);
        assert!(pieces.iter().all(|piece| !piece.open));
        // Broadcast FM has no squelch.
        let pieces = heard(2, &[listen(434.25e6, Mode::Wfm)]);
        assert!(pieces.iter().all(|piece| piece.open));
        // And silence is nothing handed.
        let stop = Command::Listen(None);
        assert_eq!(heard(5, &[listen(434.2e6, Mode::Nfm), stop]), []);
    }

    #[test]
    fn a_channel_beyond_the_band_or_a_sweep_is_handed_nothing() {
        use sdr_decode::listen::Mode;
        assert_eq!(heard(5, &[listen(436e6, Mode::Nfm)]), []);
        let sweep = Command::Sweep(Some((430e6, 440e6)));
        assert_eq!(heard(5, &[listen(434.2e6, Mode::Nfm), sweep]), []);
    }

    #[test]
    fn a_tune_command_moves_the_source_and_the_frames_that_follow() {
        let source = Brief(Generator::new(GeneratorConfig::demo()), 40);
        let got = updates_after(source, &[Command::Tune(100e6)]);
        match &got[0] {
            Update::Source(info) => assert_eq!(info.center_hz, 100e6),
            other => panic!("{other:?}"),
        }
        let centers: Vec<f64> = got
            .iter()
            .filter_map(|update| match update {
                Update::Frame(frame, _) => Some(frame.center_hz),
                _ => None,
            })
            .collect();
        assert!(!centers.is_empty());
        assert!(centers.iter().all(|&center| center == 100e6));
    }

    #[test]
    fn the_density_comes_with_every_frame_only_while_it_is_watched() {
        let frames_and_maps = |commands: &[Command]| {
            let source = Brief(Generator::new(GeneratorConfig::demo()), 40);
            let got = updates_after(source, commands);
            let frames = got
                .iter()
                .filter(|update| matches!(update, Update::Frame(..)));
            let maps = got
                .iter()
                .filter(|update| matches!(update, Update::Density(_)));
            (frames.count(), maps.count())
        };
        // 40 reads of 16 384 samples: two screen frames.
        assert_eq!(frames_and_maps(&[]), (2, 0));
        assert_eq!(frames_and_maps(&[Command::WatchDensity(true)]), (2, 2));
        let off = [Command::WatchDensity(true), Command::WatchDensity(false)];
        assert_eq!(frames_and_maps(&off), (2, 0));
        // Starting afresh says nothing by itself.
        let afresh = [Command::WatchDensity(true), Command::ResetDensity];
        assert_eq!(frames_and_maps(&afresh), (2, 2));
    }

    #[test]
    fn a_refused_command_comes_back_as_a_notice_and_reading_goes_on() {
        let source = FileSource::new(
            Cursor::new(vec![127u8; 100]),
            SampleFormat::Cu8,
            info(),
            false,
        );
        let commands = [Command::Tune(100e6), Command::Gain(GainChange::Step(1))];
        let got = updates_after(source, &commands);
        assert_eq!(
            got,
            [
                Update::Notice("not supported: a recording cannot be retuned".into()),
                Update::Notice("not supported: this source has no gain".into()),
                Update::OpenEvents(Vec::new()),
                Update::Status(SourceStatus::new(SourceState::Ended, 0.0)),
            ]
        );
    }

    /// 1.4 s of the demo scene: its burst fills the first 0.3 s.
    fn demo() -> Brief {
        Brief(Generator::new(GeneratorConfig::demo()), 200)
    }

    #[test]
    fn sends_ended_events_and_at_the_end_those_still_on() {
        let got = updates(demo());
        let ended: Vec<&Event> = got
            .iter()
            .filter_map(|update| match update {
                Update::Events(events) => Some(events),
                _ => None,
            })
            .flatten()
            .collect();
        assert_eq!(ended.len(), 1, "{ended:?}");
        assert!((ended[0].peak_hz - 434.2e6).abs() < 1_200.0);
        match &got[got.len() - 2..] {
            [Update::OpenEvents(open), Update::Status(status)] => {
                assert_eq!(open.len(), 1);
                assert!((open[0].peak_hz - 433.5e6).abs() < 1_200.0);
                assert_eq!(status.state, SourceState::Ended);
            }
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn the_store_gets_ended_events_and_at_the_end_those_still_on() {
        let (tx, _rx) = sync_channel(1024);
        let (_command_tx, command_rx) = channel();
        let (store_tx, store_rx) = channel();
        let stop = Arc::new(AtomicBool::new(false));
        run(demo(), tx, command_rx, stop, events_to(store_tx));
        let stored: Vec<Event> = store_rx.iter().flatten().map(event_of).collect();
        // The burst, then the carrier, ended where reading stopped.
        assert_eq!(stored.len(), 2, "{stored:?}");
        assert!((stored[0].peak_hz - 434.2e6).abs() < 1_200.0);
        assert!((stored[1].peak_hz - 433.5e6).abs() < 1_200.0);
        assert!((stored[1].duration.as_secs_f64() - 1.36).abs() < 0.02);
    }

    fn event_of(kept: Kept) -> Event {
        match kept {
            Kept::Event(event) => event,
            other => panic!("not an event: {other:?}"),
        }
    }

    /// 2026-11-12 14:00:00 UTC.
    const AT_MS: u64 = 1_794_492_000_000;

    /// Judges the demo scene's stream as begun at `AT_MS`, the app having
    /// listened to its band for an hour yesterday at that time, and heard
    /// its carrier then.
    fn judge() -> Judge {
        use sdr_detect::Novelty;
        use sdr_detect::novelty::DAY_MS;
        let mut usual = Novelty::default();
        let yesterday = AT_MS - DAY_MS;
        usual.listen(Listening {
            from_ms: yesterday - 1_800_000,
            until_ms: yesterday + 1_800_000,
            low_hz: 432.72e6,
            high_hz: 435.12e6,
        });
        usual.hear(yesterday, 433.495e6, 433.505e6);
        let start = std::time::UNIX_EPOCH + Duration::from_millis(AT_MS);
        Judge::new(usual, start, &demo().info())
    }

    #[test]
    fn with_a_judge_events_go_out_judged_and_the_store_learns_where_the_app_listened() {
        let (tx, rx) = sync_channel(1024);
        let (_command_tx, command_rx) = channel();
        let (store_tx, store_rx) = channel();
        let stop = Arc::new(AtomicBool::new(false));
        let sinks = Sinks {
            judge: Some(judge()),
            ..events_to(store_tx)
        };
        run(demo(), tx, command_rx, stop, sinks);
        let stored: Vec<Kept> = store_rx.iter().flatten().collect();
        let listening = Listening {
            from_ms: AT_MS,
            until_ms: AT_MS,
            low_hz: 432.72e6,
            high_hz: 435.12e6,
        };
        assert_eq!(stored[0], Kept::Band(listening));
        // The burst was not there yesterday; the carrier was.
        let events: Vec<&Event> = stored
            .iter()
            .filter_map(|kept| match kept {
                Kept::Event(event) => Some(event),
                _ => None,
            })
            .collect();
        let verdicts: Vec<_> = events.iter().map(|event| event.novelty).collect();
        assert_eq!(verdicts, [Some(Verdict::New), Some(Verdict::Usual)]);
        // Listened to the end of the stream, 200 reads of 16k samples.
        let end = AT_MS + 200 * CHUNK as u64 * 1000 / 2_400_000;
        assert_eq!(stored.last(), Some(&Kept::Until(end)));
        // The interface gets the verdicts too.
        let ended: Vec<Event> = rx
            .try_iter()
            .filter_map(|update| match update {
                Update::Events(events) => Some(events),
                _ => None,
            })
            .flatten()
            .collect();
        assert_eq!(ended[0].novelty, Some(Verdict::New));
    }

    #[test]
    fn with_a_judge_a_retune_and_erasing_are_bands_listened_to_anew() {
        let (tx, _rx) = sync_channel(1024);
        let (command_tx, command_rx) = channel();
        let (store_tx, store_rx) = channel();
        command_tx.send(Command::Tune(434.0e6)).unwrap();
        command_tx.send(Command::EraseEvents).unwrap();
        let stop = Arc::new(AtomicBool::new(false));
        let sinks = Sinks {
            judge: Some(judge()),
            ..events_to(store_tx)
        };
        run(Brief(demo().0, 1), tx, command_rx, stop, sinks);
        let stored: Vec<Kept> = store_rx.iter().flatten().collect();
        let band = |low_hz, high_hz| {
            Kept::Band(Listening {
                from_ms: AT_MS,
                until_ms: AT_MS,
                low_hz,
                high_hz,
            })
        };
        assert_eq!(stored[0], band(432.72e6, 435.12e6));
        assert_eq!(stored[1], band(432.8e6, 435.2e6));
        assert_eq!(stored[2], Kept::EraseAll);
        assert_eq!(stored[3], band(432.8e6, 435.2e6));
    }

    #[test]
    fn a_clock_put_right_reaches_the_store_and_the_worker_in_order() {
        const DAY: i64 = 86_400_000;
        let (tx, _rx) = sync_channel(1024);
        let (command_tx, command_rx) = channel();
        let (store_tx, store_rx) = channel();
        let (job_tx, job_rx) = channel();
        command_tx.send(Command::Clock(DAY)).unwrap();
        command_tx.send(Command::Tune(434.0e6)).unwrap();
        let stop = Arc::new(AtomicBool::new(false));
        let sinks = Sinks {
            judge: Some(judge()),
            jobs: Some(job_tx),
            ..events_to(store_tx)
        };
        run(Brief(demo().0, 1), tx, command_rx, stop, sinks);
        let stored: Vec<Kept> = store_rx.iter().flatten().collect();
        let band = |from_ms, low_hz, high_hz| {
            Kept::Band(Listening {
                from_ms,
                until_ms: from_ms,
                low_hz,
                high_hz,
            })
        };
        assert_eq!(stored[0], band(AT_MS, 432.72e6, 435.12e6));
        assert_eq!(stored[1], Kept::Clock(DAY));
        // The band after the retune is listened to by the clock put right.
        let after = AT_MS + DAY as u64;
        assert_eq!(stored[2], band(after, 432.8e6, 435.2e6));
        assert_eq!(job_rx.try_iter().collect::<Vec<_>>(), [Job::Clock(DAY)]);
    }

    #[test]
    fn erasing_reaches_the_store_before_the_events_that_end_after_it() {
        let (tx, rx) = sync_channel(1024);
        let (command_tx, command_rx) = channel();
        let (store_tx, store_rx) = channel();
        command_tx.send(Command::EraseEvents).unwrap();
        let stop = Arc::new(AtomicBool::new(false));
        run(demo(), tx, command_rx, stop, events_to(store_tx));
        let stored: Vec<Kept> = store_rx.iter().flatten().collect();
        assert_eq!(stored.len(), 3, "{stored:?}");
        assert_eq!(stored[0], Kept::EraseAll);
        assert!(matches!(stored[1], Kept::Event(_)));
        // Nothing is said to the interface: it has cleared its list.
        assert!(
            !rx.try_iter()
                .any(|update| matches!(update, Update::Notice(_) | Update::Done(_)))
        );
        // Without a store it is no trouble either.
        let (tx, _rx) = sync_channel(1024);
        let (command_tx, command_rx) = channel();
        command_tx.send(Command::EraseEvents).unwrap();
        let stop = Arc::new(AtomicBool::new(false));
        run(demo(), tx, command_rx, stop, Sinks::default());
    }

    #[test]
    fn erasing_the_decoders_reaches_the_store_and_nothing_else() {
        let (tx, rx) = sync_channel(1024);
        let (command_tx, command_rx) = channel();
        let (store_tx, store_rx) = channel();
        let ais = sdr_decode::bridge::Decoder::Ais;
        command_tx.send(Command::EraseDecoded(ais)).unwrap();
        let stop = Arc::new(AtomicBool::new(false));
        run(demo(), tx, command_rx, stop, events_to(store_tx));
        let stored: Vec<Kept> = store_rx.iter().flatten().collect();
        assert_eq!(stored[0], Kept::EraseDecoded(ais));
        // The log's events are not the decoders'.
        assert!(!stored.contains(&Kept::EraseAll));
        assert!(
            !rx.try_iter()
                .any(|update| matches!(update, Update::Notice(_) | Update::Done(_)))
        );
    }

    #[test]
    fn the_store_gets_its_events_even_when_the_interface_takes_none() {
        // Nobody reads the updates and there is room for one.
        let (tx, rx) = sync_channel(1);
        let (_command_tx, command_rx) = channel();
        let (store_tx, store_rx) = channel();
        let (over_tx, over_rx) = channel();
        let source = Announced(demo(), over_tx);
        let reader = std::thread::spawn(move || {
            let stop = Arc::new(AtomicBool::new(false));
            run(source, tx, command_rx, stop, events_to(store_tx));
        });
        over_rx.recv().unwrap();
        // The burst is stored before the interface has taken anything.
        assert_eq!(store_rx.recv().unwrap().len(), 1);
        drop(rx);
        reader.join().unwrap();
        assert_eq!(store_rx.iter().flatten().count(), 1);
    }

    /// Tells when the stream has been read to its end.
    struct Announced(Brief, std::sync::mpsc::Sender<()>);

    impl Source for Announced {
        fn info(&self) -> SourceInfo {
            self.0.info()
        }
        fn read(&mut self, buf: &mut [Iq]) -> Result<usize, SourceError> {
            let n = self.0.read(buf)?;
            if n == 0 {
                let _ = self.1.send(());
            }
            Ok(n)
        }
        fn tune(&mut self, center_hz: f64) -> Result<(), SourceError> {
            self.0.tune(center_hz)
        }
    }

    #[test]
    fn events_and_the_end_wait_for_an_interface_that_has_no_room() {
        // Room for one update, and nobody takes any until the stream is
        // over: the first frame fills it, the rest are dropped; the event
        // and the end are not.
        let (tx, rx) = sync_channel(1);
        let (_command_tx, command_rx) = channel();
        let (over_tx, over_rx) = channel();
        let source = Announced(demo(), over_tx);
        let reader = std::thread::spawn(move || {
            run(
                source,
                tx,
                command_rx,
                Arc::new(AtomicBool::new(false)),
                Sinks::default(),
            );
        });
        over_rx.recv().unwrap();
        let got: Vec<Update> = rx.iter().collect();
        reader.join().unwrap();
        match &got[..] {
            [
                Update::Frame(..),
                Update::Events(ended),
                Update::OpenEvents(open),
                Update::Status(status),
            ] => {
                assert_eq!((ended.len(), open.len()), (1, 1));
                assert_eq!(status.state, SourceState::Ended);
            }
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn alerts_of_the_rules_given_wait_for_an_interface_that_has_no_room() {
        let (tx, rx) = sync_channel(1);
        let (command_tx, command_rx) = channel();
        let (over_tx, over_rx) = channel();
        // The demo's burst at 434.2 MHz, longer than 0.1 s.
        let rule = Rule {
            name: "burst".into(),
            low_hz: 434.19e6,
            high_hz: 434.21e6,
            min_duration: Duration::from_millis(100),
            min_above_db: 20.0,
            record: false,
        };
        command_tx.send(Command::AddRule(rule)).unwrap();
        let source = Announced(demo(), over_tx);
        let reader = std::thread::spawn(move || {
            let stop = Arc::new(AtomicBool::new(false));
            run(source, tx, command_rx, stop, Sinks::default());
        });
        over_rx.recv().unwrap();
        let got: Vec<Update> = rx.iter().collect();
        reader.join().unwrap();
        match &got[..] {
            [
                Update::Frame(..),
                Update::Alerts(alerts),
                Update::Events(ended),
                Update::OpenEvents(_),
                Update::Status(_),
            ] => {
                assert_eq!(alerts.len(), 1, "{alerts:?}");
                assert_eq!(alerts[0].rule, "burst");
                assert!((alerts[0].event.peak_hz - 434.2e6).abs() < 1_200.0);
                assert_eq!(ended.len(), 1);
            }
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn a_band_s_rules_removed_give_no_alerts() {
        let (tx, rx) = sync_channel(1);
        let (command_tx, command_rx) = channel();
        let (over_tx, over_rx) = channel();
        let rule = Rule {
            name: "burst".into(),
            low_hz: 434.19e6,
            high_hz: 434.21e6,
            min_duration: Duration::from_millis(100),
            min_above_db: 20.0,
            record: false,
        };
        let band = Rule {
            name: "434.200 MHz".into(),
            record: true,
            ..rule.clone()
        };
        command_tx.send(Command::AddRule(rule)).unwrap();
        command_tx.send(Command::RecordRule(band.clone())).unwrap();
        command_tx.send(Command::RemoveRule(band)).unwrap();
        let source = Announced(demo(), over_tx);
        let reader = std::thread::spawn(move || {
            let stop = Arc::new(AtomicBool::new(false));
            run(source, tx, command_rx, stop, Sinks::default());
        });
        over_rx.recv().unwrap();
        let got: Vec<Update> = rx.iter().collect();
        reader.join().unwrap();
        assert!(
            !got.iter().any(|update| matches!(update, Update::Alerts(_))),
            "{got:?}"
        );
    }

    fn last_status(source: impl Source) -> SourceStatus {
        match updates(source).pop() {
            Some(Update::Status(status)) => status,
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn sends_spectrum_frames_at_about_ten_a_second() {
        // 3 s of silence at 100 kS/s: 49 FFTs a second, 5 to a frame.
        let info = SourceInfo {
            sample_rate: 100_000,
            ..info()
        };
        let bytes = vec![127u8; 600_000];
        let source = FileSource::new(Cursor::new(bytes), SampleFormat::Cu8, info, false);
        let frames: Vec<SpectrumFrame> = updates(source)
            .into_iter()
            .filter_map(|update| match update {
                Update::Frame(frame, _) => Some(frame),
                _ => None,
            })
            .collect();
        assert_eq!(frames.len(), 300_000 / (FFT_SIZE * 5));
        assert_eq!(frames[0].power_db.len(), FFT_SIZE);
        assert_eq!(frames[0].center_hz, 1e6);
        assert_eq!(frames[1].time, Duration::from_secs_f64(0.1024));
    }

    #[test]
    fn the_status_tells_the_share_of_clipped_samples_and_those_lost() {
        // Every fourth sample has a part at full scale.
        let bytes: Vec<u8> = (0..4000u32)
            .flat_map(|i| if i % 4 == 0 { [255, 127] } else { [127, 128] })
            .collect();
        let source = FileSource::new(Cursor::new(bytes), SampleFormat::Cu8, info(), false);
        let status = last_status(source);
        assert_eq!(status.clipped, 0.25);
        assert_eq!(status.lost, 0);

        /// A receiver that has dropped two transfers.
        struct Leaky(Brief);
        impl Source for Leaky {
            fn info(&self) -> SourceInfo {
                self.0.info()
            }
            fn read(&mut self, buf: &mut [Iq]) -> Result<usize, SourceError> {
                self.0.read(buf)
            }
            fn tune(&mut self, center_hz: f64) -> Result<(), SourceError> {
                self.0.tune(center_hz)
            }
            fn lost_samples(&self) -> u64 {
                65_536
            }
        }
        let status = last_status(Leaky(Brief(Generator::new(GeneratorConfig::demo()), 3)));
        assert_eq!(status.lost, 65_536);
        assert_eq!(status.clipped, 0.0);
    }

    #[test]
    fn reports_the_end_of_a_recording() {
        let source = FileSource::new(
            Cursor::new(vec![0u8; 100]),
            SampleFormat::Cu8,
            info(),
            false,
        );
        assert_eq!(last_status(source).state, SourceState::Ended);
    }

    struct Broken;

    impl Source for Broken {
        fn info(&self) -> SourceInfo {
            info()
        }
        fn read(&mut self, _: &mut [Iq]) -> Result<usize, SourceError> {
            Err(SourceError::Unsupported("reading"))
        }
        fn tune(&mut self, _: f64) -> Result<(), SourceError> {
            Ok(())
        }
    }

    /// Sends each command when the read of its number is asked for.
    struct Asking(Brief, usize, Vec<(usize, Command)>, Sender<Command>);

    impl Source for Asking {
        fn info(&self) -> SourceInfo {
            self.0.info()
        }
        fn read(&mut self, buf: &mut [Iq]) -> Result<usize, SourceError> {
            for (_, command) in self.2.iter().filter(|(at, _)| *at == self.1) {
                self.3.send(command.clone()).unwrap();
            }
            self.1 += 1;
            self.0.read(buf)
        }
        fn tune(&mut self, center_hz: f64) -> Result<(), SourceError> {
            self.0.tune(center_hz)
        }
    }

    /// An event of the demo's stream from `start_ms`, `ms` long.
    fn event(start_ms: u64, ms: u64) -> Event {
        Event {
            start: Duration::from_millis(start_ms),
            duration: Duration::from_millis(ms),
            low_hz: 434.19e6,
            high_hz: 434.21e6,
            peak_hz: 434.2e6,
            peak_dbfs: -25.0,
            above_floor_db: 66.0,
            novelty: None,
        }
    }

    /// What the reader cuts and says when 1.4 s of the demo are read with
    /// a ring of `ring_s` seconds and `asks` are made at their reads (a
    /// read is 16 384 samples: 6.8 ms).
    fn cuts(ring_s: f64, asks: &[(usize, Command)]) -> (Vec<Cut>, Vec<String>) {
        let (jobs, updates) = jobs(ring_s, asks);
        let cuts = jobs.into_iter().map(|job| match job {
            Job::Save(cut) => cut,
            other => panic!("{other:?}"),
        });
        let notices = updates.into_iter().filter_map(|update| match update {
            Update::Notice(notice) => Some(notice),
            _ => None,
        });
        (cuts.collect(), notices.collect())
    }

    /// The same, as the jobs handed over and everything said.
    fn jobs(ring_s: f64, asks: &[(usize, Command)]) -> (Vec<Job>, Vec<Update>) {
        let (tx, rx) = sync_channel(1024);
        let (command_tx, command_rx) = channel();
        let (job_tx, job_rx) = channel();
        let source = Asking(demo(), 0, asks.to_vec(), command_tx);
        let sinks = Sinks {
            ring: IqRing::for_seconds(ring_s, 2_400_000),
            jobs: Some(job_tx),
            ..Sinks::default()
        };
        let stop = Arc::new(AtomicBool::new(false));
        run(source, tx, command_rx, stop, sinks);
        (job_rx.try_iter().collect(), rx.try_iter().collect())
    }

    /// A rule on the demo's burst at 434.2 MHz.
    fn burst_rule(record: bool) -> Rule {
        Rule {
            name: "burst".into(),
            low_hz: 434.19e6,
            high_hz: 434.21e6,
            min_duration: Duration::from_millis(100),
            min_above_db: 20.0,
            record,
        }
    }

    #[test]
    fn a_rule_that_records_hands_its_events_band_to_the_worker_from_the_ring() {
        let (jobs, _) = jobs(2.0, &[(0, Command::AddRule(burst_rule(true)))]);
        let steps: Vec<&Record> = jobs
            .iter()
            .map(|job| match job {
                Job::Record(record) => record,
                other => panic!("{other:?}"),
            })
            .collect();
        match steps[0] {
            Record::Start {
                id: 0,
                first: 0,
                center_hz,
                width_hz: 10_000.0,
                alert,
                source,
            } => {
                assert!((center_hz - 434.2e6).abs() < 2_000.0, "{center_hz}");
                assert_eq!(alert.rule, "burst");
                assert_eq!(source.sample_rate, 2_400_000);
            }
            other => panic!("{other:?}"),
        }
        // Every sample of the stream once, in order, to the end of it: the
        // burst ended at 0.3 s, and its second after is beyond the 1.37 s.
        let mut next = 0;
        for step in &steps[1..steps.len() - 1] {
            match step {
                Record::Samples { id: 0, samples } => next += samples.len(),
                other => panic!("{other:?}"),
            }
        }
        assert_eq!(next, 200 * CHUNK);
        assert_eq!(steps.last(), Some(&&Record::End { id: 0 }));
    }

    #[test]
    fn a_rule_that_does_not_record_or_a_ring_that_holds_nothing_records_nothing() {
        let (jobs, _) = jobs(2.0, &[(0, Command::AddRule(burst_rule(false)))]);
        assert!(jobs.is_empty(), "{jobs:?}");
        let (jobs, updates) = jobs_without_a_ring(Command::AddRule(burst_rule(true)));
        assert!(jobs.is_empty(), "{jobs:?}");
        let notices: Vec<&Update> = (updates.iter())
            .filter(|update| matches!(update, Update::Notice(_)))
            .collect();
        assert_eq!(
            notices,
            [&Update::Notice(
                "alerts are not recorded: no samples are held (--iq-buffer is 0)".into()
            )]
        );
    }

    fn jobs_without_a_ring(command: Command) -> (Vec<Job>, Vec<Update>) {
        let (tx, rx) = sync_channel(1024);
        let (command_tx, command_rx) = channel();
        let (job_tx, job_rx) = channel();
        command_tx.send(command).unwrap();
        let sinks = Sinks {
            jobs: Some(job_tx),
            ..Sinks::default()
        };
        run(
            demo(),
            tx,
            command_rx,
            Arc::new(AtomicBool::new(false)),
            sinks,
        );
        (job_rx.try_iter().collect(), rx.try_iter().collect())
    }

    #[test]
    fn a_picture_is_asked_of_the_same_cut_and_none_is_an_answer() {
        let asks = [
            (150, Command::Picture(event(500, 100))),
            (150, Command::Picture(event(100, 50))),
        ];
        // The ring holds 0.6 s of the 1.03 read: the second event is gone.
        let (jobs, updates) = jobs(0.6, &asks);
        match &jobs[..] {
            [Job::Picture(cut)] => {
                assert_eq!(cut.event, event(500, 100));
                assert_eq!(cut.first_sample, 1_080_000);
                assert_eq!(cut.samples.len(), 480_000);
            }
            other => panic!("{other:?}"),
        }
        assert!(updates.contains(&Update::Picture(event(100, 50), None)));
        let notice = |update: &Update| matches!(update, Update::Notice(_));
        assert!(!updates.iter().any(notice));
    }

    #[test]
    fn the_seconds_asked_about_are_cut_for_the_worker_or_answered_untold() {
        let question = Question {
            hz: 433.5e6,
            width_hz: 10e3,
            from: Duration::from_millis(500),
            to: Duration::from_millis(1_000),
        };
        let gone = Question {
            from: Duration::from_millis(100),
            to: Duration::from_millis(200),
            ..question
        };
        let asks = [
            (150, Command::Classify(vec![question])),
            (150, Command::Classify(vec![gone])),
        ];
        let (jobs, updates) = jobs(0.6, &asks);
        match &jobs[..] {
            [Job::Classify(seconds)] => {
                assert_eq!(seconds.first_sample, 1_200_000);
                assert_eq!(seconds.samples.len(), 1_200_000);
                assert_eq!(seconds.questions, [question]);
            }
            other => panic!("{other:?}"),
        }
        let untold = Update::Classified(classify::untold(&[gone]));
        assert!(updates.contains(&untold));
        // And with no ring at all.
        let (jobs, updates) = jobs_without_a_ring(Command::Classify(vec![question]));
        assert!(jobs.is_empty(), "{jobs:?}");
        assert!(updates.contains(&Update::Classified(classify::untold(&[question]))));
    }

    #[test]
    fn a_picture_is_made_of_no_more_than_the_first_seconds_of_an_event() {
        // A ring of 10 s at 10 samples a second, full.
        let mut ring = IqRing::new(100);
        ring.push(&[Iq::new(0.0, 0.0); 100]);
        let (tx, rx) = channel();
        let info = SourceInfo {
            sample_rate: 10,
            ..info()
        };
        // An event from 1 to 9 s; the 50 ms around it are a sample here.
        let long = event(1_000, 8_000);
        let limit = Some(Duration::from_secs(3));
        hand_over(
            &ring,
            long.clone(),
            info.clone(),
            Some(&tx),
            limit,
            Job::Picture,
        )
        .unwrap();
        hand_over(&ring, long, info, Some(&tx), None, Job::Save).unwrap();
        let lengths: Vec<(u64, usize)> = rx
            .try_iter()
            .map(|job| match job {
                Job::Picture(cut) | Job::Save(cut) => (cut.first_sample, cut.samples.len()),
                Job::Classify(_) | Job::Record(_) | Job::Clock(_) => panic!("{job:?}"),
            })
            .collect();
        assert_eq!(lengths, [(9, 30), (9, 82)]);
    }

    #[test]
    fn an_events_samples_are_cut_from_the_ring_with_some_before_and_after() {
        // Asked 1.02 s into the stream for an event of 0.5 to 0.6 s.
        let (cuts, notices) = cuts(2.0, &[(150, Command::SaveIq(event(500, 100)))]);
        assert_eq!(notices, [] as [String; 0]);
        assert_eq!(cuts.len(), 1);
        let cut = &cuts[0];
        // 50 ms on each side: 0.45 to 0.65 s at 2.4 MS/s.
        assert_eq!(cut.first_sample, 1_080_000);
        assert_eq!(cut.samples.len(), 480_000);
        assert_eq!(cut.event, event(500, 100));
        assert_eq!(cut.source.center_hz, 433.92e6);
        // They are the samples the source gave then.
        let mut generator = Generator::new(GeneratorConfig::demo());
        let mut buf = vec![Iq::new(0.0, 0.0); 1_560_000];
        generator.read(&mut buf).unwrap();
        let mut ring = IqRing::new(480_000);
        ring.push(&buf);
        assert_eq!(cut.samples, ring.copy(1_080_000..1_560_000));
    }

    #[test]
    fn an_event_is_cut_as_far_as_the_ring_and_the_stream_reach() {
        // The ring holds 0.5 s; the commands sent in read 150 are carried
        // out after it, 151 reads into the stream.
        let read = 151 * 16_384;
        let asks = [
            (150, Command::SaveIq(event(400, 200))),
            (150, Command::SaveIq(event(1_000, 500))),
        ];
        let (cuts, notices) = cuts(0.5, &asks);
        assert_eq!(notices, [] as [String; 0]);
        let held_from = read - 1_200_000;
        assert_eq!(cuts[0].first_sample, held_from);
        assert_eq!(cuts[0].samples.len() as u64, 1_560_000 - held_from);
        // An event still on is cut up to now.
        assert_eq!(cuts[1].first_sample, 2_280_000);
        assert_eq!(cuts[1].samples.len() as u64, read - 2_280_000);
    }

    #[test]
    fn an_event_that_left_the_ring_cannot_be_saved() {
        let (cuts, notices) = cuts(0.5, &[(150, Command::SaveIq(event(100, 50)))]);
        assert!(cuts.is_empty());
        assert_eq!(
            notices,
            ["this event's samples are gone: the last 0.5 s on this frequency are held"]
        );
    }

    #[test]
    fn retuning_empties_the_ring() {
        let asks = [
            (100, Command::Tune(100e6)),
            (150, Command::SaveIq(event(500, 100))),
            (150, Command::SaveIq(event(900, 50))),
        ];
        let (cuts, notices) = cuts(2.0, &asks);
        assert_eq!(notices.len(), 1, "{notices:?}");
        assert!(notices[0].contains("samples are gone"), "{notices:?}");
        assert_eq!(cuts.len(), 1);
        assert_eq!(cuts[0].event, event(900, 50));
        assert_eq!(cuts[0].source.center_hz, 100e6);
    }

    #[test]
    fn without_a_ring_or_someone_to_take_the_samples_the_reader_says_so() {
        let (cuts, notices) = cuts(0.0, &[(150, Command::SaveIq(event(500, 100)))]);
        assert!(cuts.is_empty());
        assert_eq!(notices, ["no samples are held: --iq-buffer is 0"]);

        let save = [Command::SaveIq(event(0, 100))];
        let got = updates_after(Brief(Generator::new(GeneratorConfig::demo()), 2), &save);
        assert_eq!(
            got[0],
            Update::Notice("nothing here works on samples".into())
        );
    }

    #[test]
    fn reports_a_failure_with_its_message() {
        assert_eq!(
            last_status(Broken).state,
            SourceState::Failed("not supported: reading".into())
        );
    }

    #[test]
    fn stops_when_asked() {
        let (tx, rx) = sync_channel(4);
        let (_command_tx, command_rx) = channel();
        let source = FileSource::new(Cursor::new(vec![0u8; 8]), SampleFormat::Cu8, info(), true);
        run(
            source,
            tx,
            command_rx,
            Arc::new(AtomicBool::new(true)),
            Sinks::default(),
        );
        assert!(rx.try_recv().is_err());
    }
}
