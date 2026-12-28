//! Listening as the app runs it: the reader hands the samples of the band
//! to a thread of its own, which demodulates the channel listened to and
//! writes the sound to a player — `aplay`, or sox's `play` where there is
//! none; on Windows the sound card itself — started when the sound begins
//! and ended when it stops.

#[cfg(any(not(windows), test))]
use std::io;
use std::io::Write;
#[cfg(not(windows))]
use std::process::{Child, ChildStdin, Stdio};
use std::sync::mpsc::{
    Receiver, RecvTimeoutError, Sender, SyncSender, TrySendError, channel, sync_channel,
};
use std::thread::JoinHandle;
use std::time::Duration;

#[cfg(not(windows))]
use sdr_core::System;
use sdr_core::{Iq, SourceInfo};
use sdr_decode::auto::Auto;
use sdr_decode::listen::{Listen, Listener, Mode, SOUND_RATE};

#[cfg(not(windows))]
use crate::player;
use crate::reader::Update;

/// Reads waiting for the thread: some 1 s at 2.4 MS/s. On a slow machine
/// with another program busy the reads come in bursts and the thread waits
/// its turn; of 0.2 s, as it was, a sixth of the sound was left out. The
/// buffers are made only as they are needed.
const DEPTH: usize = 150;

/// What the player holds before it begins, and plays while no sound comes:
/// the sound is that much late. With 0.2 s an Atom netbook with another
/// program busy broke off ten times in 18 s, with 0.5 s once or twice.
#[cfg(not(windows))]
const PLAYER_BUFFER: &str = "--buffer-time=500000";

/// Without samples for this long the player is ended: listening stopped,
/// the panorama sweeps, or the stream is over.
const QUIET: Duration = Duration::from_millis(500);

/// Samples the reader read, with what to make of them.
#[derive(Debug, Clone, PartialEq)]
pub struct Piece {
    /// The band they are of.
    pub center_hz: f64,
    pub rate: u32,
    pub listen: Listen,
    /// Whether the squelch lets the sound through.
    pub open: bool,
    pub samples: Vec<Iq>,
}

/// The reader's end: hands samples over without waiting.
pub struct SoundFeed {
    pieces: SyncSender<Piece>,
    /// Buffers the thread is done with.
    spare: Receiver<Vec<Iq>>,
    /// And the one of a piece there was no room for.
    kept: Option<Vec<Iq>>,
}

/// The thread's end.
pub struct Inlet {
    pieces: Receiver<Piece>,
    spare: Sender<Vec<Iq>>,
}

/// A feed and its inlet, room for `depth` pieces between them.
pub fn channel_of(depth: usize) -> (SoundFeed, Inlet) {
    let (pieces_tx, pieces) = sync_channel(depth);
    let (spare, spare_rx) = channel();
    let feed = SoundFeed {
        pieces: pieces_tx,
        spare: spare_rx,
        kept: None,
    };
    (feed, Inlet { pieces, spare })
}

impl SoundFeed {
    /// Hands over `samples` of the band `info` for the channel `listen`,
    /// the squelch `open` or not; or leaves them out when the thread has
    /// no room. False once the thread is gone.
    pub fn hand(&mut self, samples: &[Iq], info: &SourceInfo, listen: Listen, open: bool) -> bool {
        let mut buffer = (self.kept.take())
            .or_else(|| self.spare.try_recv().ok())
            .unwrap_or_default();
        buffer.clear();
        buffer.extend_from_slice(samples);
        let piece = Piece {
            center_hz: info.center_hz,
            rate: info.sample_rate,
            listen,
            open,
            samples: buffer,
        };
        match self.pieces.try_send(piece) {
            Ok(()) => true,
            Err(TrySendError::Full(piece)) => {
                self.kept = Some(piece.samples);
                true
            }
            Err(TrySendError::Disconnected(_)) => false,
        }
    }
}

#[cfg(test)]
impl Inlet {
    /// The pieces handed over and not taken yet.
    pub fn waiting(&self) -> std::sync::mpsc::TryIter<'_, Piece> {
        self.pieces.try_iter()
    }
}

/// What the thread writes the sound to: 16-bit little-endian, mono, at
/// [`SOUND_RATE`].
pub type Player = Box<dyn Write + Send>;

/// Starts the thread, which opens a player with `open` when the sound
/// begins: the reader's end of it, and the thread. What goes wrong is told
/// to `updates`. Not waited for at the end: a player that stands still
/// may hold it in a write, and ends with the app.
pub fn start(
    open: impl FnMut() -> Result<Player, String> + Send + 'static,
    updates: SyncSender<Update>,
) -> (SoundFeed, JoinHandle<()>) {
    let (feed, inlet) = channel_of(DEPTH);
    let thread = std::thread::spawn(move || {
        run(inlet, open, QUIET, |update| {
            let _ = updates.send(update);
        });
    });
    (feed, thread)
}

/// Demodulates each piece and writes its sound to a player opened with
/// `open` at the first; ends the player after `quiet` without pieces, and
/// when the feed is gone. A player that does not open, or stops, is told
/// once, and not tried again before a quiet. A channel whose mode is to be
/// chosen is judged by the way.
fn run(
    inlet: Inlet,
    mut open: impl FnMut() -> Result<Player, String>,
    quiet: Duration,
    mut tell: impl FnMut(Update),
) {
    let mut listener: Option<((f64, u32, Mode), f64, Listener)> = None;
    let mut auto: Option<Choosing> = None;
    let mut player: Option<Player> = None;
    let mut failed = false;
    let mut sound = Vec::new();
    loop {
        let piece = match inlet.pieces.recv_timeout(quiet) {
            Ok(piece) => piece,
            Err(RecvTimeoutError::Timeout) => {
                (player, listener, failed) = (None, None, false);
                continue;
            }
            Err(RecvTimeoutError::Disconnected) => return,
        };
        if !piece.listen.auto || piece.listen.mode == Mode::Wfm {
            auto = None;
        } else {
            let choosing = match auto.take() {
                Some(choosing) if choosing.is_of(&piece) => auto.insert(choosing),
                _ => auto.insert(Choosing::new(&piece)),
            };
            if let Some(better) = choosing.push(&piece) {
                let heard = piece.listen;
                tell(Update::Better { heard, better });
            }
        }
        let Listen { hz, mode, .. } = piece.listen;
        let (key, offset_hz) = ((piece.center_hz, piece.rate, mode), hz - piece.center_hz);
        let (_, at_hz, heard) = match &mut listener {
            Some(made) if made.0 == key => made,
            _ => {
                let made = Listener::new(piece.rate, offset_hz, mode);
                listener.insert((key, hz, made))
            }
        };
        // Another channel in the same band: the sound goes on.
        if *at_hz != hz {
            *at_hz = hz;
            heard.tune(offset_hz);
        }
        sound.clear();
        heard.push(&piece.samples, piece.open, &mut sound);
        let _ = inlet.spare.send(piece.samples);
        if failed {
            continue;
        }
        let playing = match &mut player {
            Some(playing) => playing,
            None => match open() {
                Ok(opened) => player.insert(opened),
                Err(why) => {
                    failed = true;
                    tell(Update::Notice(why));
                    continue;
                }
            },
        };
        if let Err(err) = playing.write_all(&sound) {
            (player, failed) = (None, true);
            tell(Update::Notice(format!("the sound stopped: {err}")));
        }
    }
}

/// The channel whose mode is being chosen.
struct Choosing {
    center_hz: f64,
    rate: u32,
    hz: f64,
    auto: Auto,
}

/// Moved by less, the channel is the same signal's, tuned by hand.
const SAME_SIGNAL_HZ: f64 = 3_000.0;

impl Choosing {
    fn new(piece: &Piece) -> Self {
        let hz = piece.listen.hz;
        Choosing {
            center_hz: piece.center_hz,
            rate: piece.rate,
            hz,
            auto: Auto::new(piece.rate, hz - piece.center_hz),
        }
    }

    fn is_of(&self, piece: &Piece) -> bool {
        (self.center_hz, self.rate) == (piece.center_hz, piece.rate)
            && (self.hz - piece.listen.hz).abs() < SAME_SIGNAL_HZ
    }

    /// How the channel is better heard, once that is known.
    fn push(&mut self, piece: &Piece) -> Option<Listen> {
        let better = self.auto.push(&piece.samples, piece.open)?;
        let hz = self.hz + better.offset_hz;
        if hz != self.hz {
            self.hz = hz;
            self.auto.tune(hz - self.center_hz);
        }
        Some(Listen {
            hz,
            mode: better.mode,
            auto: true,
        })
    }
}

/// The sound card, which Windows lets the app play to by itself.
#[cfg(windows)]
pub fn open_player() -> Result<Player, String> {
    let speaker = crate::speaker::Speaker::open(SOUND_RATE);
    Ok(Box::new(speaker.map_err(|why| format!("no sound: {why}"))?))
}

/// A player: `aplay` where there is one, else sox's `play` (a Mac has no
/// `aplay`), reading raw sound from its standard input.
#[cfg(not(windows))]
pub fn open_player() -> Result<Player, String> {
    let rate = SOUND_RATE.to_string();
    let aplay = [
        "-q",
        "-t",
        "raw",
        "-f",
        "S16_LE",
        "-c",
        "1",
        "-r",
        &rate,
        PLAYER_BUFFER,
        "-",
    ];
    let play = [
        "-q",
        "-t",
        "raw",
        "-e",
        "signed-integer",
        "-b",
        "16",
        "--endian",
        "little",
        "-c",
        "1",
        "-r",
        &rate,
        "-",
    ];
    let players = [("aplay", &aplay[..]), ("play", &play[..])];
    // Its underruns are no news; why it stopped is its exit.
    let (program, mut child) = player::start(&players, Stdio::null, System::here())
        .map_err(|why| format!("no sound: {why}"))?;
    let stdin = child.stdin.take();
    Ok(Box::new(Process {
        program,
        child,
        stdin,
    }))
}

/// A player's process, ended when it is let go.
#[cfg(not(windows))]
struct Process {
    program: &'static str,
    child: Child,
    stdin: Option<ChildStdin>,
}

#[cfg(not(windows))]
impl Write for Process {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        let Some(stdin) = &mut self.stdin else {
            return Err(io::ErrorKind::BrokenPipe.into());
        };
        stdin.write(buf).map_err(|err| match self.child.try_wait() {
            Ok(Some(status)) => io::Error::other(format!("{} ended ({status})", self.program)),
            _ => err,
        })
    }

    fn flush(&mut self) -> io::Result<()> {
        self.stdin.as_mut().map_or(Ok(()), Write::flush)
    }
}

#[cfg(not(windows))]
impl Drop for Process {
    fn drop(&mut self) {
        drop(self.stdin.take());
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sdr_core::Source;
    use sdr_core::generator::{Generator, GeneratorConfig};
    use std::sync::{Arc, Mutex};

    /// A player that keeps what it was given, and says when it is let go.
    struct Kept {
        sound: Arc<Mutex<Vec<u8>>>,
        gone: Sender<()>,
    }

    impl Write for Kept {
        fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
            self.sound.lock().unwrap().extend_from_slice(buf);
            Ok(buf.len())
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    impl Drop for Kept {
        fn drop(&mut self) {
            let _ = self.gone.send(());
        }
    }

    /// The demo's burst at 434.2 MHz.
    const BURST: Listen = Listen {
        hz: 434.2e6,
        mode: Mode::Nfm,
        auto: false,
    };

    /// The notices among `updates`.
    fn notices(updates: Vec<Update>) -> Vec<String> {
        (updates.into_iter())
            .filter_map(|update| match update {
                Update::Notice(why) => Some(why),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn a_channel_on_auto_is_judged_and_how_it_is_better_heard_told() {
        // An airband voice where narrow FM is the mode at first: a second
        // and a half of AM by a few tones in syllables, noise under it.
        let info = SourceInfo {
            sample_rate: 240_000,
            center_hz: 433.92e6,
            description: String::new(),
        };
        let samples: Vec<Iq> = (0..360_000)
            .map(|n| {
                let turn = |hz: f64| (std::f64::consts::TAU * hz * f64::from(n) / 240e3) as f32;
                let syllable = turn(2.0).sin().max(0.0);
                let voice = syllable * (0.4 * turn(400.0).cos() + 0.3 * turn(1_000.0).cos());
                Iq::from_polar(0.2 + 0.2 * voice, turn(20e3))
                    + Iq::from_polar(1e-3, (n as f32 * 1.7).sin() * 99.0 * (n % 89) as f32)
            })
            .collect();
        let told = |listen: Listen| {
            let (mut feed, inlet) = channel_of(200);
            for read in samples.chunks(2_400) {
                assert!(feed.hand(read, &info, listen, true));
            }
            drop(feed);
            let mut told = Vec::new();
            let open = || Ok(Box::new(std::io::sink()) as Player);
            run(inlet, open, Duration::from_secs(3600), |update| {
                if let Update::Better { heard, better } = update {
                    told.push((heard, better));
                }
            });
            told
        };
        let heard = Listen {
            hz: 433.94e6,
            mode: Mode::Nfm,
            auto: true,
        };
        let better = Listen {
            mode: Mode::Am,
            ..heard
        };
        assert_eq!(told(heard), [(heard, better)]);
        // A mode chosen by hand is let be.
        assert_eq!(
            told(Listen {
                auto: false,
                ..heard
            }),
            []
        );
    }

    /// `reads` of the demo, each 10 ms.
    fn reads(reads: usize) -> (Vec<Vec<Iq>>, SourceInfo) {
        let mut generator = Generator::new(GeneratorConfig::demo());
        let reads = (0..reads)
            .map(|_| {
                let mut buf = vec![Iq::new(0.0, 0.0); 24_000];
                generator.read(&mut buf).unwrap();
                buf
            })
            .collect();
        (reads, generator.info())
    }

    #[test]
    fn a_second_of_the_band_waits_for_a_thread_that_got_no_processor() {
        let info = SourceInfo {
            sample_rate: 2_400_000,
            center_hz: 433.92e6,
            description: String::new(),
        };
        let (mut feed, inlet) = channel_of(DEPTH);
        let read = vec![Iq::new(0.0, 0.0); crate::reader::CHUNK];
        let mut handed = 0;
        while handed < 2_400_000 {
            assert!(feed.hand(&read, &info, BURST, true));
            handed += read.len();
        }
        let waiting: usize = inlet.waiting().map(|piece| piece.samples.len()).sum();
        assert_eq!(waiting, handed);
    }

    #[test]
    fn every_piece_is_heard_through_one_player_let_go_at_the_end() {
        let (feed_reads, info) = reads(3);
        let (mut feed, inlet) = channel_of(8);
        for (index, read) in feed_reads.iter().enumerate() {
            assert!(feed.hand(read, &info, BURST, index > 0));
        }
        drop(feed);
        let sound = Arc::new(Mutex::new(Vec::new()));
        let (gone, went) = channel();
        let mut opened = 0;
        let mut told = Vec::new();
        let open = || {
            opened += 1;
            let player: Player = Box::new(Kept {
                sound: Arc::clone(&sound),
                gone: gone.clone(),
            });
            Ok(player)
        };
        run(inlet, open, Duration::from_secs(3600), |why| told.push(why));
        assert_eq!(opened, 1);
        assert!(told.is_empty());
        assert_eq!(went.try_iter().count(), 1);
        // 30 ms at 48 kS/s, 16 bits; the first 10 ms, squelched, silent.
        let sound = sound.lock().unwrap();
        assert!(sound.len().abs_diff(2 * 1440) <= 4, "{}", sound.len());
        assert!(sound[..2 * 470].iter().all(|&byte| byte == 0));
        assert!(sound[2 * 490..].iter().any(|&byte| byte != 0));
    }

    #[test]
    fn a_player_that_does_not_open_is_told_once() {
        let (feed_reads, info) = reads(3);
        let (mut feed, inlet) = channel_of(8);
        for read in &feed_reads {
            feed.hand(read, &info, BURST, true);
        }
        drop(feed);
        let mut told = Vec::new();
        let open = || Err("no sound: neither aplay nor play".to_string());
        run(inlet, open, Duration::from_secs(3600), |why| told.push(why));
        assert_eq!(notices(told), ["no sound: neither aplay nor play"]);
    }

    #[test]
    fn a_quiet_lets_the_player_go_and_the_next_sound_opens_another() {
        let (feed_reads, info) = reads(2);
        let (mut feed, inlet) = channel_of(8);
        let (gone, went) = channel();
        let (opens, opened) = channel();
        let thread = std::thread::spawn(move || {
            let open = || {
                let _ = opens.send(());
                let player: Player = Box::new(Kept {
                    sound: Arc::default(),
                    gone: gone.clone(),
                });
                Ok(player)
            };
            run(inlet, open, Duration::ZERO, |_| {});
        });
        feed.hand(&feed_reads[0], &info, BURST, true);
        // Nothing more: the player is let go at once.
        went.recv().unwrap();
        feed.hand(&feed_reads[1], &info, BURST, true);
        went.recv().unwrap();
        drop(feed);
        thread.join().unwrap();
        assert_eq!(opened.try_iter().count(), 2);
    }

    #[test]
    fn a_feed_without_room_leaves_pieces_out_and_one_without_a_thread_says_so() {
        let (feed_reads, info) = reads(3);
        let (mut feed, inlet) = channel_of(1);
        for read in &feed_reads {
            assert!(feed.hand(read, &info, BURST, true));
        }
        assert_eq!(inlet.waiting().count(), 1);
        drop(inlet);
        assert!(!feed.hand(&feed_reads[0], &info, BURST, true));
    }
}
