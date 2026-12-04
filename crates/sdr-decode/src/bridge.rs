//! The decoders' bridge. The reader hands it the samples it reads
//! (`Feed`), never waiting: what the bridge has no room for is left out
//! and counted. A thread of its own hands them to the decoder the band
//! is for: ADS-B, in the thread itself, while the band is centred on 1090
//! MHz; otherwise `rtl_433` — it narrows them to the window and writes
//! them to `rtl_433`'s input, and a thread for each `rtl_433` reads its
//! lines into messages, placed in the stream by the `Timeline`. A new
//! window, or a new band, starts `rtl_433` afresh there: it is told the
//! window's frequency once, when it starts.

use std::io::{self, BufRead, BufReader, Read, Write};
use std::process::{Child, ChildStdin};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender, SyncSender, TrySendError, sync_channel};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;

use sdr_core::{Iq, SourceInfo};
use sdr_dsp::Downconverter;

use crate::Message;
use crate::adsb::{self, Adsb};
use crate::repeats::Repeats;
use crate::rtl433;
use crate::timeline::Timeline;
use crate::window;

/// Which decoder hears.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Decoder {
    Rtl433,
    Adsb,
}

impl Decoder {
    pub fn name(self) -> &'static str {
        match self {
            Decoder::Rtl433 => "rtl_433",
            Decoder::Adsb => "ADS-B",
        }
    }
}

/// What the bridge tells the interface.
#[derive(Debug, Clone, PartialEq)]
pub enum DecoderUpdate {
    /// A decoder hears around this frequency, at this rate: `rtl_433` its
    /// window, ADS-B the whole band.
    Listening {
        decoder: Decoder,
        center_hz: f64,
        rate: f64,
    },
    /// `rtl_433` is not run, and the band is not ADS-B's: nothing hears.
    Off,
    /// It could not keep up: this many seconds of samples were left out
    /// in all.
    Behind {
        lost_s: u64,
    },
    /// It stopped, and why; it starts again only for another window.
    Stopped(String),
    Message(Message),
}

/// Samples the reader read, with where they belong.
#[derive(Debug, Clone, PartialEq)]
pub struct Piece {
    /// The stream's number of the first of them.
    pub first: u64,
    /// The band they are of.
    pub center_hz: f64,
    pub rate: u32,
    /// The middle of the window to hear.
    pub window_hz: f64,
    /// How many the reader left out since the piece before.
    pub dropped: u64,
    pub samples: Vec<Iq>,
}

/// The reader's end: hands samples over without waiting.
pub struct Feed {
    pieces: SyncSender<Piece>,
    /// Buffers the bridge is done with.
    spare: Receiver<Vec<Iq>>,
    /// And those of pieces there was no room for.
    kept: Vec<Vec<Iq>>,
    dropped: u64,
    /// Whether `rtl_433` hears a window: when it does not, only a band
    /// ADS-B hears is handed over.
    window: Arc<AtomicBool>,
    /// The last piece was of a band ADS-B hears: leaving it is told with
    /// an empty piece, so the screen learns that nothing hears now.
    was_adsb: bool,
}

/// The bridge's end.
pub struct Inlet {
    pieces: Receiver<Piece>,
    spare: Sender<Vec<Iq>>,
    window: Arc<AtomicBool>,
}

/// A feed and its inlet, room for `depth` pieces between them.
pub fn channel(depth: usize) -> (Feed, Inlet) {
    let (pieces_tx, pieces) = sync_channel(depth);
    let (spare, spare_rx) = std::sync::mpsc::channel();
    let window = Arc::new(AtomicBool::new(true));
    let feed = Feed {
        pieces: pieces_tx,
        spare: spare_rx,
        kept: Vec::new(),
        dropped: 0,
        window: Arc::clone(&window),
        was_adsb: false,
    };
    (
        feed,
        Inlet {
            pieces,
            spare,
            window,
        },
    )
}

impl Inlet {
    /// The pieces handed over and not taken yet.
    pub fn waiting(&self) -> std::sync::mpsc::TryIter<'_, Piece> {
        self.pieces.try_iter()
    }
}

impl Feed {
    /// Hands over `samples`, the first of them the stream's number
    /// `first`, of the band `info`, for the window around `window_hz`;
    /// or leaves them out when the bridge has no room. False once the
    /// bridge is gone.
    pub fn hand(&mut self, samples: &[Iq], first: u64, info: &SourceInfo, window_hz: f64) -> bool {
        let Some(piece) = self.piece(samples, first, info, window_hz) else {
            return true;
        };
        match self.pieces.try_send(piece) {
            Ok(()) => {
                self.dropped = 0;
                true
            }
            Err(TrySendError::Full(piece)) => {
                self.dropped += piece.samples.len() as u64;
                self.kept.push(piece.samples);
                true
            }
            Err(TrySendError::Disconnected(_)) => false,
        }
    }

    /// The same, waiting for room: for a stream that is not live, of
    /// which nothing need be left out.
    pub fn hand_waiting(
        &mut self,
        samples: &[Iq],
        first: u64,
        info: &SourceInfo,
        window_hz: f64,
    ) -> bool {
        match self.piece(samples, first, info, window_hz) {
            Some(piece) => self.pieces.send(piece).is_ok(),
            None => true,
        }
    }

    /// The piece to hand over, if the bridge has a decoder for its band.
    fn piece(
        &mut self,
        samples: &[Iq],
        first: u64,
        info: &SourceInfo,
        window_hz: f64,
    ) -> Option<Piece> {
        let adsb = adsb::hears(info.center_hz, info.sample_rate);
        let wanted = adsb || self.window.load(Ordering::Relaxed);
        if !wanted && !self.was_adsb {
            return None;
        }
        self.was_adsb = adsb;
        let samples = if wanted { samples } else { &[] };
        let mut buffer = self
            .kept
            .pop()
            .or_else(|| self.spare.try_recv().ok())
            .unwrap_or_default();
        buffer.clear();
        buffer.extend_from_slice(samples);
        Some(Piece {
            first,
            center_hz: info.center_hz,
            rate: info.sample_rate,
            window_hz,
            dropped: self.dropped,
            samples: buffer,
        })
    }
}

/// What `rtl_433` is started for: the band and the window in it.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Setup {
    center_hz: f64,
    rate: u32,
    window_hz: f64,
}

impl Setup {
    fn of(piece: &Piece) -> Self {
        Setup {
            center_hz: piece.center_hz,
            rate: piece.rate,
            window_hz: piece.window_hz,
        }
    }
}

/// What starts a decoder for a window's middle and a rate, its input,
/// output and errors piped: `spawn_rtl433`, or a test's own.
pub type Spawn = Box<dyn FnMut(f64, f64) -> io::Result<Child> + Send>;

/// Starts `rtl_433` for the window around `center_hz` at `rate`: its
/// input, output and errors piped.
pub fn spawn_rtl433(center_hz: f64, rate: f64) -> io::Result<Child> {
    use std::process::{Command, Stdio};
    Command::new(rtl433::PROGRAM)
        .args(rtl433::args(center_hz, rate))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
}

/// Hands the pieces the inlet brings to their decoder, telling `tell`
/// what it decoded, until the feed is dropped; then waits for the
/// decoders to finish. ADS-B while the band is centred on 1090 MHz;
/// otherwise the window, narrowed, to a decoder that `spawn` starts — for
/// a window's middle and a rate, its input, output and errors piped —
/// when there is one: without, or when `rtl_433` is not installed, the
/// feed hands only what ADS-B hears.
pub fn run<S, T>(inlet: Inlet, mut spawn: Option<S>, tell: T)
where
    S: FnMut(f64, f64) -> io::Result<Child>,
    T: Fn(DecoderUpdate) + Clone + Send + 'static,
{
    let mut session: Option<Session> = None;
    // A window whose decoder would not start, or stopped: not again.
    let mut failed: Option<Setup> = None;
    let mut ending: Vec<JoinHandle<()>> = Vec::new();
    let (mut out, mut bytes) = (Vec::new(), Vec::new());
    let (mut dropped, mut told_lost_s) = (0u64, 0u64);
    let mut adsb: Option<(Adsb, u32)> = None;
    let (mut adsb_repeats, mut decoded) = (Repeats::default(), Vec::new());
    // Why the window is not heard, told once each time the band comes
    // back to it; none while it is.
    let mut quiet = spawn.is_none().then_some(DecoderUpdate::Off);
    let mut told_quiet = false;
    if quiet.is_some() {
        inlet.window.store(false, Ordering::Relaxed);
    }
    for piece in inlet.pieces.iter() {
        dropped += piece.dropped;
        let lost_s = dropped / u64::from(piece.rate.max(1));
        if lost_s > told_lost_s {
            told_lost_s = lost_s;
            tell(DecoderUpdate::Behind { lost_s });
        }
        if adsb::hears(piece.center_hz, piece.rate) {
            ending.extend(session.take().map(Session::end));
            told_quiet = false;
            if adsb.as_ref().is_none_or(|(_, rate)| *rate != piece.rate) {
                tell(DecoderUpdate::Listening {
                    decoder: Decoder::Adsb,
                    center_hz: adsb::FREQ_HZ,
                    rate: f64::from(piece.rate),
                });
                adsb = Some((Adsb::new(piece.rate), piece.rate));
            }
            if let Some((decoder, _)) = &mut adsb {
                decoder.push(&piece.samples, piece.first, &mut decoded);
            }
            for message in decoded.drain(..) {
                if !adsb_repeats.is_copy(&message) {
                    tell(DecoderUpdate::Message(message));
                }
            }
            let _ = inlet.spare.send(piece.samples);
            continue;
        }
        adsb = None;
        let setup = Setup::of(&piece);
        if session
            .as_ref()
            .is_some_and(|session| session.setup != setup)
        {
            ending.extend(session.take().map(Session::end));
        }
        if let (None, Some(spawn), None) = (&session, &mut spawn, &quiet)
            && failed != Some(setup)
        {
            match Session::start(setup, spawn, tell.clone()) {
                Ok(started) => {
                    tell(DecoderUpdate::Listening {
                        decoder: Decoder::Rtl433,
                        center_hz: setup.window_hz,
                        rate: started.ddc.output_rate(),
                    });
                    session = Some(started);
                    failed = None;
                }
                Err(NotStarted::Failed(why)) => {
                    tell(DecoderUpdate::Stopped(why));
                    failed = Some(setup);
                }
                // Not for another window either: the feed hands only what
                // ADS-B hears from now on.
                Err(NotStarted::Missing) => {
                    quiet = Some(DecoderUpdate::Stopped(MISSING.into()));
                    inlet.window.store(false, Ordering::Relaxed);
                }
            }
        }
        if let (Some(why), false) = (&quiet, told_quiet) {
            tell(why.clone());
            told_quiet = true;
        }
        if let Some(active) = &mut session {
            // Its reader tells why it stopped.
            if active.write(&piece, &mut out, &mut bytes).is_err() {
                ending.extend(session.take().map(Session::end));
                failed = Some(setup);
            }
        }
        let _ = inlet.spare.send(piece.samples);
    }
    ending.extend(session.map(Session::end));
    for reader in ending {
        let _ = reader.join();
    }
}

/// What is told when `rtl_433` is not installed.
pub const MISSING: &str = "rtl_433 is not installed: sudo apt install rtl-433";

/// Why a decoder did not start.
enum NotStarted {
    Missing,
    Failed(String),
}

/// A decoder running for one setup.
struct Session {
    setup: Setup,
    ddc: Downconverter,
    input: ChildStdin,
    timeline: Arc<Mutex<Timeline>>,
    /// The decoder's samples written so far: the position of the next.
    written: u64,
    /// The stream's number the next piece has when nothing was left out.
    next: Option<u64>,
    reader: JoinHandle<()>,
}

impl Session {
    fn start<S, T>(setup: Setup, spawn: &mut S, tell: T) -> Result<Self, NotStarted>
    where
        S: FnMut(f64, f64) -> io::Result<Child>,
        T: Fn(DecoderUpdate) + Send + 'static,
    {
        let offset = setup.window_hz - setup.center_hz;
        let ddc = Downconverter::to_rate(setup.rate, offset, window::WIDTH_HZ);
        let rate = ddc.output_rate();
        let mut child = spawn(setup.window_hz, rate).map_err(|err| match err.kind() {
            io::ErrorKind::NotFound => NotStarted::Missing,
            _ => NotStarted::Failed(format!("rtl_433 did not start: {err}")),
        })?;
        let (Some(input), Some(output), Some(errors)) =
            (child.stdin.take(), child.stdout.take(), child.stderr.take())
        else {
            let _ = child.kill();
            let _ = child.wait();
            let why = "rtl_433 was started without its pipes".into();
            return Err(NotStarted::Failed(why));
        };
        let timeline = Arc::new(Mutex::new(Timeline::new(ddc.decimation())));
        let place = Place {
            timeline: Arc::clone(&timeline),
            rate,
            stream_rate: f64::from(setup.rate),
        };
        let reader = std::thread::spawn(move || read(child, output, errors, place, tell));
        Ok(Session {
            setup,
            ddc,
            input,
            timeline,
            written: 0,
            next: None,
            reader,
        })
    }

    /// Narrows a piece and writes it as 16-bit samples.
    fn write(&mut self, piece: &Piece, out: &mut Vec<Iq>, bytes: &mut Vec<u8>) -> io::Result<()> {
        if self.next != Some(piece.first) {
            let mut timeline = self.timeline.lock().unwrap_or_else(|err| err.into_inner());
            timeline.mark(self.written, piece.first);
        }
        out.clear();
        self.ddc.push(&piece.samples, out);
        bytes.clear();
        for sample in out.iter() {
            for part in [sample.re, sample.im] {
                let value = (part * 32767.0).round().clamp(-32768.0, 32767.0) as i16;
                bytes.extend_from_slice(&value.to_le_bytes());
            }
        }
        self.input.write_all(bytes)?;
        self.written += out.len() as u64;
        self.next = Some(piece.first + piece.samples.len() as u64);
        Ok(())
    }

    /// Closes its input: it decodes what it has and ends, and its reader
    /// with it.
    fn end(self) -> JoinHandle<()> {
        drop(self.input);
        self.reader
    }
}

/// How a decoder's positions become the stream's time.
struct Place {
    timeline: Arc<Mutex<Timeline>>,
    /// Of the decoder's samples, and of the stream's.
    rate: f64,
    stream_rate: f64,
}

impl Place {
    fn start(&self, position_s: f64) -> Option<Duration> {
        let position = (position_s * self.rate).round() as u64;
        let mut timeline = self.timeline.lock().unwrap_or_else(|err| err.into_inner());
        let sample = timeline.stream_at(position)?;
        Some(Duration::from_secs_f64(sample as f64 / self.stream_rate))
    }
}

/// A decoder's reader: its lines into messages, a transmission's copies
/// let go, to its end; then, if it failed, why — the last line of its
/// errors.
fn read<T>(
    mut child: Child,
    output: impl Read,
    errors: impl Read + Send + 'static,
    place: Place,
    tell: T,
) where
    T: Fn(DecoderUpdate),
{
    let last_error = std::thread::spawn(move || {
        let lines = BufReader::new(errors).lines().map_while(Result::ok);
        lines.filter(|line| !line.trim().is_empty()).last()
    });
    let mut repeats = Repeats::default();
    for line in BufReader::new(output).lines().map_while(Result::ok) {
        let Some((position_s, mut message)) = rtl433::parse(&line) else {
            continue;
        };
        if let Some(start) = position_s.and_then(|position_s| place.start(position_s)) {
            message.start = start;
        }
        if !repeats.is_copy(&message) {
            tell(DecoderUpdate::Message(message));
        }
    }
    let status = child.wait();
    let last_error = last_error.join().ok().flatten();
    match status {
        Ok(status) if status.success() => {}
        Ok(status) => {
            let why = last_error.map_or(String::new(), |line| format!(": {}", line.trim()));
            tell(DecoderUpdate::Stopped(format!(
                "rtl_433 ended ({status}){why}"
            )));
        }
        Err(err) => tell(DecoderUpdate::Stopped(format!("rtl_433: {err}"))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::{Command, Stdio};
    use std::sync::mpsc;

    const RATE: u32 = 2_400_000;

    fn band(center_hz: f64) -> SourceInfo {
        SourceInfo {
            sample_rate: RATE,
            center_hz,
            description: "test".into(),
        }
    }

    fn samples(count: usize) -> Vec<Iq> {
        (0..count)
            .map(|at| Iq::new((at as f32 * 0.01).cos(), 0.0) * 0.1)
            .collect()
    }

    /// A decoder of its own: `sh` running `script`; the windows it was
    /// started for are counted.
    fn fake(
        script: &str,
        started: Sender<(f64, f64)>,
    ) -> impl FnMut(f64, f64) -> io::Result<Child> {
        let script = script.to_string();
        move |center_hz, rate| {
            let _ = started.send((center_hz, rate));
            Command::new("sh")
                .args(["-c", &script])
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .spawn()
        }
    }

    /// Runs the bridge over `pieces`, handed as the reader would, with a
    /// decoder running `script`: what it told, and the windows it started.
    fn bridge(script: &str, pieces: &[(u64, f64, usize)]) -> (Vec<DecoderUpdate>, Vec<(f64, f64)>) {
        let (mut feed, inlet) = channel(pieces.len());
        for &(first, window_hz, count) in pieces {
            assert!(feed.hand(&samples(count), first, &band(433.92e6), window_hz));
        }
        drop(feed);
        let (told, updates) = mpsc::channel();
        let (started, windows) = mpsc::channel();
        run(inlet, Some(fake(script, started)), move |update| {
            let _ = told.send(update);
        });
        (updates.try_iter().collect(), windows.try_iter().collect())
    }

    /// The decoder's samples written for `count` of the stream's.
    fn narrowed(count: usize) -> usize {
        let mut ddc = Downconverter::to_rate(RATE, 0.0, window::WIDTH_HZ);
        let mut out = Vec::new();
        ddc.push(&samples(count), &mut out);
        out.len()
    }

    fn messages(updates: &[DecoderUpdate]) -> Vec<&Message> {
        let messages = updates.iter().filter_map(|update| match update {
            DecoderUpdate::Message(message) => Some(message),
            _ => None,
        });
        messages.collect()
    }

    /// A line as `rtl_433` writes one, at `position`, telling how many
    /// bytes it read.
    const COUNTS: &str = r#"n=$(wc -c | tr -d ' '); echo "{\"time\" : \"@0.015s\", \"model\" : \"Fake\", \"bytes\" : $n}""#;

    #[test]
    fn the_window_is_written_narrowed_as_16_bit_pairs_and_what_was_decoded_told() {
        let (updates, windows) =
            bridge(COUNTS, &[(0, 433.92e6, 24_000), (24_000, 433.92e6, 24_000)]);
        assert_eq!(windows, [(433.92e6, 300_000.0)]);
        let listening = DecoderUpdate::Listening {
            decoder: Decoder::Rtl433,
            center_hz: 433.92e6,
            rate: 300_000.0,
        };
        assert_eq!(updates[0], listening);
        let messages = messages(&updates);
        assert_eq!(messages.len(), 1, "{updates:?}");
        let bytes = 4 * (narrowed(48_000));
        assert_eq!(
            messages[0].fields,
            [("bytes".to_string(), bytes.to_string())]
        );
        // 15 ms into what it was given: as far into the stream.
        assert_eq!(messages[0].start, Duration::from_millis(15));
    }

    #[test]
    fn after_samples_left_out_a_message_is_placed_where_its_samples_were() {
        // 10 ms (3000 of the decoder's), then the stream 100 ms on.
        let pieces = [(0, 433.92e6, 24_000), (240_000, 433.92e6, 24_000)];
        let (updates, _) = bridge(COUNTS, &pieces);
        let start = messages(&updates)[0].start;
        // At 15 ms of its samples: 5 into those after the gap.
        let written = narrowed(24_000) as f64 / 300_000.0;
        let expected = 0.1 + 0.015 - written;
        assert!((start.as_secs_f64() - expected).abs() < 1e-5, "{start:?}");
    }

    #[test]
    fn copies_of_a_transmission_are_one_message() {
        let line = r#"{\"time\" : \"@0.01s\", \"model\" : \"Fake\", \"id\" : 1, \"cmd\" : 2}"#;
        let other = line.replace("2}", "3}");
        let script = format!("cat > /dev/null; echo \"{line}\"; echo \"{line}\"; echo \"{other}\"");
        let (updates, _) = bridge(&script, &[(0, 433.92e6, 24_000)]);
        let said: Vec<&str> = messages(&updates)
            .iter()
            .map(|message| message.fields[0].1.as_str())
            .collect();
        assert_eq!(said, ["2", "3"]);
    }

    #[test]
    fn another_window_starts_the_decoder_afresh_there() {
        let pieces = [
            (0, 433.92e6, 2_400),
            (2_400, 434.2e6, 2_400),
            (4_800, 434.2e6, 2_400),
        ];
        let (updates, windows) = bridge("cat > /dev/null", &pieces);
        assert_eq!(windows, [(433.92e6, 300_000.0), (434.2e6, 300_000.0)]);
        let listening = updates
            .iter()
            .filter(|update| matches!(update, DecoderUpdate::Listening { .. }));
        assert_eq!(listening.count(), 2);
    }

    #[test]
    fn a_decoder_that_fails_says_why_and_is_not_started_again_for_its_window() {
        let script = "echo 'rtl_433 version 25.12' >&2; echo 'Unknown option -x' >&2; exit 1";
        // Written to after it ended, or not: either way it says why once.
        let pieces = [(0, 433.92e6, 2_400), (2_400, 433.92e6, 2_400)];
        let (updates, windows) = bridge(script, &pieces);
        assert_eq!(windows.len(), 1);
        let stopped: Vec<&DecoderUpdate> = updates
            .iter()
            .filter(|update| matches!(update, DecoderUpdate::Stopped(_)))
            .collect();
        let why =
            DecoderUpdate::Stopped("rtl_433 ended (exit status: 1): Unknown option -x".into());
        assert_eq!(stopped, [&why]);
    }

    /// The bridge in a thread of its own, `rtl_433` started by `spawn`
    /// if any: the feed, where it tells, and the thread.
    fn running<S>(spawn: Option<S>) -> (Feed, Receiver<DecoderUpdate>, JoinHandle<()>)
    where
        S: FnMut(f64, f64) -> io::Result<Child> + Send + 'static,
    {
        let (feed, inlet) = channel(64);
        let (told, updates) = mpsc::channel();
        let thread = std::thread::spawn(move || {
            run(inlet, spawn, move |update| {
                let _ = told.send(update);
            });
        });
        (feed, updates, thread)
    }

    fn next(updates: &Receiver<DecoderUpdate>) -> DecoderUpdate {
        updates.recv_timeout(Duration::from_secs(5)).unwrap()
    }

    /// The ADS-B band: 1090 MHz in the middle.
    fn adsb_band() -> SourceInfo {
        band(1090e6)
    }

    #[test]
    fn a_decoder_not_installed_is_named_with_how_to_install_it_and_not_tried_again() {
        use std::sync::atomic::AtomicUsize;
        let tries = Arc::new(AtomicUsize::new(0));
        let counted = Arc::clone(&tries);
        let missing = move |_: f64, _: f64| {
            counted.fetch_add(1, Ordering::Relaxed);
            Err(io::Error::from(io::ErrorKind::NotFound))
        };
        let (mut feed, updates, thread) = running(Some(missing));
        let info = band(433.92e6);
        assert!(feed.hand(&samples(100), 0, &info, 433.92e6));
        let why = "rtl_433 is not installed: sudo apt install rtl-433";
        assert_eq!(next(&updates), DecoderUpdate::Stopped(why.into()));
        // ADS-B goes on; back on the window it is said again.
        assert!(feed.hand(&samples(100), 100, &adsb_band(), 433.92e6));
        assert!(matches!(
            next(&updates),
            DecoderUpdate::Listening {
                decoder: Decoder::Adsb,
                ..
            }
        ));
        assert!(feed.hand(&samples(100), 200, &info, 433.92e6));
        assert_eq!(next(&updates), DecoderUpdate::Stopped(why.into()));
        // And then nothing more is handed over for the window.
        assert!(feed.hand(&samples(100), 300, &info, 433.92e6));
        drop(feed);
        thread.join().unwrap();
        assert_eq!(updates.try_iter().count(), 0);
        assert_eq!(tries.load(Ordering::Relaxed), 1);
    }

    #[test]
    fn the_band_of_1090_mhz_goes_to_ads_b_and_another_to_rtl_433_s_window() {
        use crate::adsb::demod::tests::{FRAMES, RATE, sent};
        let (started, windows) = mpsc::channel();
        let (mut feed, updates, thread) = running(Some(fake("cat > /dev/null", started)));
        let rtl433 = |update: &DecoderUpdate| {
            matches!(
                update,
                DecoderUpdate::Listening {
                    decoder: Decoder::Rtl433,
                    ..
                }
            )
        };
        assert!(feed.hand(&samples(2_400), 0, &band(433.92e6), 433.92e6));
        assert!(rtl433(&next(&updates)));
        let frames = [(FRAMES[0], 0.001)];
        let air = sent(&frames, 0.002, 0.1, 0.004);
        assert_eq!(RATE, 2_400_000);
        assert!(feed.hand(&air, 2_400, &adsb_band(), 433.92e6));
        let listening = DecoderUpdate::Listening {
            decoder: Decoder::Adsb,
            center_hz: 1090e6,
            rate: 2.4e6,
        };
        assert_eq!(next(&updates), listening);
        let DecoderUpdate::Message(klm) = next(&updates) else {
            panic!("no message");
        };
        assert_eq!(klm.device.model, "ADS-B");
        assert_eq!(klm.fields, [("flight".to_string(), "KLM1023".to_string())]);
        // Back: rtl_433 starts afresh.
        assert!(feed.hand(&samples(2_400), 7_200, &band(433.92e6), 433.92e6));
        assert!(rtl433(&next(&updates)));
        drop(feed);
        thread.join().unwrap();
        assert_eq!(windows.try_iter().count(), 2);
    }

    #[test]
    fn without_rtl_433_the_window_is_off_and_ads_b_is_heard() {
        let (mut feed, updates, thread) = running(None::<Spawn>);
        let info = band(433.92e6);
        // The first piece of the window tells it is off; the rest are not
        // handed over at all.
        assert!(feed.hand(&samples(100), 0, &info, 433.92e6));
        assert_eq!(next(&updates), DecoderUpdate::Off);
        assert!(feed.hand(&samples(100), 100, &info, 433.92e6));
        assert!(feed.hand(&samples(100), 200, &adsb_band(), 433.92e6));
        assert!(matches!(
            next(&updates),
            DecoderUpdate::Listening {
                decoder: Decoder::Adsb,
                ..
            }
        ));
        assert!(feed.hand(&samples(100), 300, &info, 433.92e6));
        assert_eq!(next(&updates), DecoderUpdate::Off);
        drop(feed);
        thread.join().unwrap();
        assert_eq!(updates.try_iter().count(), 0);
    }

    #[test]
    fn with_no_room_the_feed_leaves_samples_out_and_the_next_piece_says_how_many() {
        let (mut feed, inlet) = channel(1);
        let info = band(433.92e6);
        assert!(feed.hand(&samples(100), 0, &info, 433.92e6));
        assert!(feed.hand(&samples(50), 100, &info, 433.92e6));
        let first = inlet.pieces.recv().unwrap();
        assert_eq!(
            (first.first, first.dropped, first.samples.len()),
            (0, 0, 100)
        );
        assert!(feed.hand(&samples(70), 150, &info, 433.92e6));
        let next = inlet.pieces.recv().unwrap();
        assert_eq!(
            (next.first, next.dropped, next.samples.len()),
            (150, 50, 70)
        );
        assert_eq!(
            (next.center_hz, next.rate, next.window_hz),
            (433.92e6, RATE, 433.92e6)
        );
        // A buffer given back is used again.
        let _ = inlet.spare.send(next.samples);
        drop(first);
        assert!(feed.hand(&samples(10), 220, &info, 433.92e6));
        assert!(inlet.pieces.recv().unwrap().samples.capacity() >= 70);
        drop(inlet);
        assert!(!feed.hand(&samples(10), 230, &info, 433.92e6));
    }

    /// The generator's demo through the bridge to the `rtl_433` installed:
    /// `cargo test -p sdr-decode -- --ignored --nocapture live_`
    #[test]
    #[ignore = "needs rtl_433 installed"]
    fn live_rtl433_reads_the_demo_s_remote_where_and_when_it_was_pressed() {
        use sdr_core::Source;
        use sdr_core::generator::{Generator, GeneratorConfig};

        let mut generator = Generator::new(GeneratorConfig::demo());
        let info = generator.info();
        let window_hz = window::center(info.center_hz, info.sample_rate, None);
        let (mut feed, inlet) = channel(1_000);
        let mut buf = vec![Iq::new(0.0, 0.0); 16 * 1024];
        let mut first = 0;
        // Pressed at 3.5 s for 0.3 s.
        while first < 4 * u64::from(info.sample_rate) {
            let n = generator.read(&mut buf).unwrap();
            assert!(feed.hand(&buf[..n], first, &info, window_hz));
            first += n as u64;
        }
        drop(feed);
        let (told, updates) = mpsc::channel();
        run(inlet, Some(spawn_rtl433), move |update| {
            let _ = told.send(update);
        });
        let updates: Vec<DecoderUpdate> = updates.try_iter().collect();
        for update in &updates {
            println!("{update:?}");
        }
        // Five frames a press: one message, when it was pressed.
        let messages = messages(&updates);
        assert_eq!(messages.len(), 1, "{updates:?}");
        let message = messages[0];
        assert_eq!(message.device.model, "Generic-Remote");
        let start = message.start.as_secs_f64();
        assert!((start - 3.5).abs() < 0.002, "{start}");
        let freq_hz = message.freq_hz.unwrap();
        assert!((freq_hz - 433.95e6).abs() < 5e3, "{freq_hz}");
    }

    #[test]
    fn a_feed_that_waits_leaves_nothing_out() {
        let (mut feed, inlet) = channel(1);
        let info = band(433.92e6);
        let taker = std::thread::spawn(move || {
            let pieces: Vec<Piece> = inlet.pieces.iter().collect();
            pieces
        });
        for at in 0..5 {
            assert!(feed.hand_waiting(&samples(10), at * 10, &info, 433.92e6));
        }
        drop(feed);
        let pieces = taker.join().unwrap();
        let firsts: Vec<(u64, u64)> = pieces
            .iter()
            .map(|piece| (piece.first, piece.dropped))
            .collect();
        assert_eq!(firsts, [(0, 0), (10, 0), (20, 0), (30, 0), (40, 0)]);
    }

    /// A tyre's sensor heard on the air at the user's place, through the
    /// bridge to the `rtl_433` installed (`testdata/tpms433.cu8`).
    #[test]
    #[ignore = "needs rtl_433 installed"]
    fn live_rtl433_reads_a_tyre_heard_on_the_air() {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../testdata/tpms433.cu8");
        let bytes = std::fs::read(path).unwrap();
        let mut samples = vec![Iq::new(0.0, 0.0); bytes.len() / 2];
        sdr_core::file::SampleFormat::Cu8.decode(&bytes, &mut samples);
        let info = band(433.92e6);
        let (mut feed, inlet) = channel(samples.len() / (16 * 1024) + 1);
        for (at, piece) in samples.chunks(16 * 1024).enumerate() {
            let first = (at * 16 * 1024) as u64;
            assert!(feed.hand(piece, first, &info, 433.92e6));
        }
        drop(feed);
        let (told, updates) = mpsc::channel();
        run(inlet, Some(spawn_rtl433), move |update| {
            let _ = told.send(update);
        });
        let updates: Vec<DecoderUpdate> = updates.try_iter().collect();
        let messages = messages(&updates);
        assert_eq!(messages.len(), 1, "{updates:?}");
        let tyre = messages[0];
        assert_eq!(tyre.device.model, "Toyota");
        assert_eq!(tyre.device.id.as_deref(), Some("d78481b0"));
        let pressure = tyre.fields.iter().find(|(name, _)| name == "pressure_PSI");
        assert_eq!(pressure.map(|(_, psi)| psi.as_str()), Some("32.5"));
        // 30 ms into the recording, at 433.910 MHz.
        let start = tyre.start.as_secs_f64();
        assert!((start - 0.030).abs() < 0.002, "{start}");
        let freq_hz = tyre.freq_hz.unwrap();
        assert!((freq_hz - 433.91e6).abs() < 5e3, "{freq_hz}");
    }

    /// The bridge's own cost per sample, the decoder only reading:
    /// `cargo test --release -p sdr-decode -- --ignored --nocapture bench_`
    #[test]
    #[ignore = "a measurement, not a check"]
    fn bench_bridge() {
        use sdr_core::Source;
        use sdr_core::generator::{Generator, GeneratorConfig};

        let mut generator = Generator::new(GeneratorConfig::demo());
        let info = generator.info();
        let seconds = 10;
        let reads = seconds * info.sample_rate as usize / (16 * 1024);
        let (mut feed, inlet) = channel(reads);
        let mut buf = vec![Iq::new(0.0, 0.0); 16 * 1024];
        let mut first = 0;
        for _ in 0..reads {
            let n = generator.read(&mut buf).unwrap();
            assert!(feed.hand(&buf[..n], first, &info, 433.95e6));
            first += n as u64;
        }
        drop(feed);
        let (started_tx, _) = mpsc::channel();
        let started = std::time::Instant::now();
        run(inlet, Some(fake("cat > /dev/null", started_tx)), |_| {});
        let per_sample = started.elapsed().as_secs_f64() / first as f64;
        println!(
            "bridge: {:.1} ns/sample = {:.1}% of a core at 2.4 MS/s",
            per_sample * 1e9,
            per_sample * 2.4e6 * 100.0
        );
    }

    #[test]
    fn a_bridge_behind_tells_each_whole_second_left_out() {
        let (feed, inlet) = channel(4);
        let piece = |first: u64, dropped: u64| Piece {
            first,
            center_hz: 433.92e6,
            rate: RATE,
            window_hz: 433.92e6,
            dropped,
            samples: samples(10),
        };
        let pieces = [
            piece(0, 0),
            piece(10, 2_000_000),
            piece(20, 500_000),
            piece(30, 100),
        ];
        let sender = feed.pieces.clone();
        for piece in pieces {
            sender.send(piece).unwrap();
        }
        drop((feed, sender));
        let (told, updates) = mpsc::channel();
        let (started, _) = mpsc::channel();
        run(
            inlet,
            Some(fake("cat > /dev/null", started)),
            move |update| {
                let _ = told.send(update);
            },
        );
        let behind: Vec<DecoderUpdate> = updates
            .try_iter()
            .filter(|update| matches!(update, DecoderUpdate::Behind { .. }))
            .collect();
        assert_eq!(behind, [DecoderUpdate::Behind { lost_s: 1 }]);
    }
}
