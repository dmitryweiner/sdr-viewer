//! The decoders' bridge. The reader hands it the samples it reads
//! (`Feed`), never waiting: what the bridge has no room for is left out
//! and counted. A thread of its own hands them to the decoder the band
//! is for: ADS-B, in the thread itself, while the band is centred on 1090
//! MHz; otherwise `rtl_433` — it narrows them to the window and writes
//! them to `rtl_433`'s input, and a thread for each `rtl_433` reads its
//! lines into messages, placed in the stream by the `Timeline`. A new
//! window, or a new band, starts `rtl_433` afresh there: it is told the
//! window's frequency once, when it starts. In the FM broadcast band the
//! window goes round the stations (`rds::Tour`), each heard by a redsea
//! of its own.

use std::fs::File;
use std::io::{self, BufRead, BufReader, Read, Write};
use std::net::{Ipv4Addr, Shutdown, SocketAddr, TcpListener, TcpStream, UdpSocket};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStderr, ChildStdin, ChildStdout};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, SyncSender, TrySendError, sync_channel};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use sdr_core::{Iq, SourceInfo, System};
use sdr_dsp::Downconverter;
use sdr_dsp::resample::Resampler;

use crate::Message;
use crate::acars::{self, Loudest};
use crate::adsb::{self, Adsb};
use crate::ais;
use crate::aprs;
use crate::fm::Fm;
use crate::pocsag;
use crate::rds::{self, Heard, Told, Tour, Visit};
use crate::repeats::Repeats;
use crate::rtl433;
use crate::sonde;
use crate::timeline::Timeline;
use crate::vdl2;
use crate::window;

/// Which decoder hears.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Decoder {
    Rtl433,
    Adsb,
    Ais,
    Aprs,
    Pocsag,
    Rds,
    Sonde,
    Acars,
    Vdl2,
}

impl Decoder {
    pub const ALL: [Decoder; 9] = [
        Decoder::Rtl433,
        Decoder::Adsb,
        Decoder::Ais,
        Decoder::Aprs,
        Decoder::Pocsag,
        Decoder::Rds,
        Decoder::Sonde,
        Decoder::Acars,
        Decoder::Vdl2,
    ];

    /// The decoder of a `name`, as its messages are kept.
    pub fn named(name: &str) -> Option<Decoder> {
        Decoder::ALL
            .into_iter()
            .find(|decoder| decoder.name() == name)
    }

    /// Its name on the screen, and in the database: never changed.
    pub fn name(self) -> &'static str {
        match self {
            Decoder::Rtl433 => "rtl_433",
            Decoder::Adsb => "ADS-B",
            Decoder::Ais => "AIS",
            Decoder::Aprs => "APRS",
            Decoder::Pocsag => "POCSAG",
            Decoder::Rds => "RDS",
            Decoder::Sonde => "Radiosonde",
            Decoder::Acars => "ACARS",
            Decoder::Vdl2 => "VDL2",
        }
    }

    /// Its place among the processes that may be missing; none for
    /// ADS-B, the bridge's own.
    fn slot(self) -> Option<usize> {
        match self {
            Decoder::Rtl433 => Some(0),
            Decoder::Ais => Some(1),
            Decoder::Aprs => Some(2),
            Decoder::Rds => Some(3),
            Decoder::Pocsag => Some(4),
            Decoder::Sonde => Some(5),
            Decoder::Acars => Some(6),
            Decoder::Vdl2 => Some(7),
            Decoder::Adsb => None,
        }
    }

    /// The program that decodes, as its errors are told.
    pub fn program(self) -> &'static str {
        match self {
            Decoder::Ais => ais::PROGRAM,
            Decoder::Aprs => aprs::PROGRAM,
            Decoder::Rds => rds::PROGRAM,
            Decoder::Pocsag => pocsag::PROGRAM,
            Decoder::Sonde => sonde::PROGRAM,
            Decoder::Acars => acars::PROGRAM,
            Decoder::Vdl2 => vdl2::PROGRAM,
            _ => self.name(),
        }
    }

    /// What is told when its program is not installed: how to get it.
    /// ADS-B's is the app itself.
    pub fn missing(self, system: System) -> &'static str {
        match (self, system) {
            (Decoder::Rtl433, System::Mac) => "rtl_433 is not installed: brew install rtl_433",
            (Decoder::Rtl433, System::Linux) => {
                "rtl_433 is not installed: sudo apt install rtl-433"
            }
            (Decoder::Aprs, System::Mac) => "direwolf is not installed: brew install direwolf",
            (Decoder::Aprs, System::Linux) => {
                "direwolf is not installed: sudo apt install direwolf"
            }
            (Decoder::Pocsag, System::Mac) => {
                "multimon-ng is not installed: the app's decoders.sh builds it"
            }
            (Decoder::Pocsag, System::Linux) => {
                "multimon-ng is not installed: sudo apt install multimon-ng"
            }
            (Decoder::Rtl433, System::Windows) => {
                "rtl_433 is not installed: the app's decoders.ps1 fetches it"
            }
            (Decoder::Aprs, System::Windows) => {
                "direwolf is not installed: the app's decoders.ps1 fetches it"
            }
            (Decoder::Pocsag, System::Windows) => {
                "multimon-ng is not installed: the app's decoders.ps1 fetches it"
            }
            (Decoder::Ais, System::Windows) => {
                "AIS-catcher is not installed: the app's decoders.ps1 fetches it"
            }
            (Decoder::Rds, System::Windows) => {
                "redsea is not installed: it has no build for Windows"
            }
            (Decoder::Sonde, System::Windows) => {
                "rs41mod is not installed: it has no build for Windows"
            }
            (Decoder::Acars, System::Windows) => {
                "acarsdec is not installed: it has no build for Windows"
            }
            (Decoder::Vdl2, System::Windows) => {
                "dumpvdl2 is not installed: it has no build for Windows"
            }
            (Decoder::Vdl2, _) => "dumpvdl2 is not installed: the app's decoders.sh builds it",
            (Decoder::Acars, _) => "acarsdec is not installed: the app's decoders.sh builds it",
            (Decoder::Sonde, _) => "rs41mod is not installed: the app's decoders.sh builds it",
            (Decoder::Rds, _) => "redsea is not installed: the app's decoders.sh builds it",
            (Decoder::Ais, _) => "AIS-catcher is not installed: the app's decoders.sh builds it",
            (Decoder::Adsb, _) => "ADS-B is decoded by the app",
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
    /// Whether `rtl_433`, AIS-catcher, direwolf, redsea, multimon-ng,
    /// rs41mod, acarsdec and dumpvdl2 hear: a band of a decoder that does not is not handed over.
    heard: Arc<[AtomicBool; DECODERS]>,
    /// The decoder of the last piece's band: coming to a band nobody
    /// hears is told with an empty piece, so the screen learns why.
    last: Option<Decoder>,
    frequencies: Frequencies,
}

/// The bridge's end.
pub struct Inlet {
    pieces: Receiver<Piece>,
    spare: Sender<Vec<Iq>>,
    heard: Arc<[AtomicBool; DECODERS]>,
    frequencies: Frequencies,
}

/// The decoders run as processes, which may be missing.
const DECODERS: usize = 8;

/// Where the decoders of one channel hear, and where `rtl_433`'s window
/// is while the band holds it: their region's, or what the user named
/// (`--aprs`, `--pocsag`, `--sonde`, `--rtl433`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Frequencies {
    pub aprs_hz: f64,
    pub pager_hz: f64,
    pub sonde_hz: f64,
    pub window_hz: f64,
}

impl Default for Frequencies {
    fn default() -> Self {
        Frequencies {
            aprs_hz: aprs::FREQ_HZ,
            pager_hz: pocsag::FREQ_HZ,
            sonde_hz: sonde::FREQ_HZ,
            window_hz: window::DEFAULT_HZ,
        }
    }
}

/// A feed and its inlet, room for `depth` pieces between them, the
/// decoders hearing at `frequencies`.
pub fn channel(depth: usize, frequencies: Frequencies) -> (Feed, Inlet) {
    let (pieces_tx, pieces) = sync_channel(depth);
    let (spare, spare_rx) = std::sync::mpsc::channel();
    let heard = Arc::new([const { AtomicBool::new(true) }; DECODERS]);
    let feed = Feed {
        pieces: pieces_tx,
        spare: spare_rx,
        kept: Vec::new(),
        dropped: 0,
        heard: Arc::clone(&heard),
        last: None,
        frequencies,
    };
    (
        feed,
        Inlet {
            pieces,
            spare,
            heard,
            frequencies,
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
    /// Where `rtl_433`'s window is in the band `info`: `chosen` when the
    /// band holds it, otherwise the window named, otherwise the band's
    /// middle.
    pub fn window(&self, info: &SourceInfo, chosen: Option<f64>) -> f64 {
        let named = self.frequencies.window_hz;
        window::center(info.center_hz, info.sample_rate, chosen, named)
    }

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
        let decoder = decoder_of(info.center_hz, info.sample_rate, &self.frequencies);
        let wanted = match decoder.slot() {
            Some(slot) => self.heard[slot].load(Ordering::Relaxed),
            None => true,
        };
        let arrived = self.last.replace(decoder) != Some(decoder);
        if !wanted && !arrived {
            return None;
        }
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

/// Which decoder a band is for: ADS-B while it is centred on 1090 MHz,
/// AIS on 162 MHz, APRS, POCSAG and radiosondes on their channels at
/// `frequencies`, ACARS and VDL Mode 2 in the bands of
/// their channels,
/// RDS in the FM broadcast band, otherwise `rtl_433`'s window.
pub fn decoder_of(center_hz: f64, rate: u32, frequencies: &Frequencies) -> Decoder {
    if adsb::hears(center_hz, rate) {
        Decoder::Adsb
    } else if ais::hears(center_hz, rate) {
        Decoder::Ais
    } else if aprs::hears(center_hz, rate, frequencies.aprs_hz) {
        Decoder::Aprs
    } else if pocsag::hears(center_hz, rate, frequencies.pager_hz) {
        Decoder::Pocsag
    } else if sonde::hears(center_hz, rate, frequencies.sonde_hz) {
        Decoder::Sonde
    } else if acars::hears(center_hz, rate) {
        Decoder::Acars
    } else if vdl2::hears(center_hz, rate) {
        Decoder::Vdl2
    } else if rds::hears(center_hz, rate) {
        Decoder::Rds
    } else {
        Decoder::Rtl433
    }
}

/// What a decoder's process is started for: the decoder, the band and
/// the window in it.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Setup {
    decoder: Decoder,
    center_hz: f64,
    rate: u32,
    window_hz: f64,
}

impl Setup {
    fn of(piece: &Piece, frequencies: &Frequencies) -> Self {
        let decoder = decoder_of(piece.center_hz, piece.rate, frequencies);
        Setup {
            decoder,
            center_hz: piece.center_hz,
            rate: piece.rate,
            window_hz: match decoder {
                Decoder::Ais => ais::CENTER_HZ,
                Decoder::Aprs => frequencies.aprs_hz,
                Decoder::Pocsag => frequencies.pager_hz,
                Decoder::Sonde => frequencies.sonde_hz,
                Decoder::Vdl2 => vdl2::CENTER_HZ,
                // The whole band.
                Decoder::Acars => piece.center_hz,
                _ => piece.window_hz,
            },
        }
    }

    /// Its window narrowed for its decoder: 250 kHz for `rtl_433`,
    /// exactly AIS-catcher's rate for it, a station at redsea's; none for
    /// acarsdec, which takes the band as it is.
    fn downconverter(&self) -> Option<Downconverter> {
        let offset = self.window_hz - self.center_hz;
        Some(match self.decoder {
            Decoder::Acars => return None,
            Decoder::Ais => Downconverter::exactly(self.rate, offset, ais::decimation(self.rate)),
            Decoder::Aprs => Downconverter::exactly(self.rate, offset, aprs::decimation(self.rate)),
            Decoder::Rds => Downconverter::exactly(self.rate, offset, rds::decimation(self.rate)),
            Decoder::Pocsag => {
                Downconverter::exactly(self.rate, offset, pocsag::decimation(self.rate))
            }
            Decoder::Sonde => {
                Downconverter::exactly(self.rate, offset, sonde::decimation(self.rate))
            }
            Decoder::Vdl2 => Downconverter::exactly(self.rate, offset, vdl2::decimation(self.rate)),
            _ => Downconverter::to_rate(self.rate, offset, window::WIDTH_HZ),
        })
    }
}

/// What a decoder's process is started with: the decoder, the middle of
/// the window it hears, its rate, its arguments, and the directory it
/// is started in, if one.
#[derive(Debug, Clone, PartialEq)]
pub struct Launch {
    pub decoder: Decoder,
    pub center_hz: f64,
    pub rate: f64,
    pub args: Vec<String>,
    pub dir: Option<PathBuf>,
}

/// What starts a decoder's process, its errors piped, and `rtl_433`'s
/// input and output — none for a decoder not to be run:
/// `spawn_decoders`, or a test's own.
pub type Spawn = Box<dyn FnMut(&Launch) -> Option<io::Result<Child>> + Send>;

/// Where a decoder's `program` is on Windows: in the directory
/// `decoders` beside the app `exe`, where `decoders.ps1` puts it, if it
/// `exists` there; else by its name, on the `PATH`.
#[cfg(any(windows, test))]
fn beside(program: &str, exe: Option<&Path>, exists: impl Fn(&Path) -> bool) -> PathBuf {
    exe.and_then(Path::parent)
        .map(|dir| dir.join("decoders").join(format!("{program}.exe")))
        .filter(|path| exists(path))
        .unwrap_or_else(|| program.into())
}

#[cfg(windows)]
fn command(program: &str) -> std::process::Command {
    let exe = std::env::current_exe().ok();
    std::process::Command::new(beside(program, exe.as_deref(), Path::is_file))
}

#[cfg(not(windows))]
fn command(program: &str) -> std::process::Command {
    std::process::Command::new(program)
}

/// Starts `rtl_433` (unless not `rtl433`) and the others.
pub fn spawn_decoders(rtl433: bool) -> Spawn {
    Box::new(move |launch| {
        use std::process::Stdio;
        let (program, piped) = match launch.decoder {
            Decoder::Rtl433 if rtl433 => (rtl433::PROGRAM, true),
            // Its samples and messages go through sockets.
            Decoder::Ais => (ais::PROGRAM, false),
            Decoder::Aprs => (aprs::PROGRAM, true),
            Decoder::Rds => (rds::PROGRAM, true),
            Decoder::Pocsag => (pocsag::PROGRAM, true),
            Decoder::Sonde => (sonde::PROGRAM, true),
            Decoder::Acars => (acars::PROGRAM, true),
            Decoder::Vdl2 => (vdl2::PROGRAM, true),
            Decoder::Rtl433 | Decoder::Adsb => return None,
        };
        let pipe = || if piped { Stdio::piped() } else { Stdio::null() };
        let mut command = command(program);
        if let Some(dir) = &launch.dir {
            command.current_dir(dir);
        }
        let child = command
            .args(&launch.args)
            .stdin(pipe())
            .stdout(pipe())
            .stderr(Stdio::piped())
            .spawn();
        Some(child)
    })
}

/// Hands the pieces the inlet brings to their decoder, telling `tell`
/// what it decoded, until the feed is dropped; then waits for the
/// decoders to finish. ADS-B while the band is centred on 1090 MHz; a
/// window of it, narrowed, to a process `spawn` starts otherwise —
/// AIS-catcher's on 162 MHz, direwolf's on 144.800 MHz, a redsea for
/// each station in turn in the FM broadcast band, `rtl_433`'s
/// elsewhere. A decoder not run or
/// not installed is said once each time the band comes to it, and the
/// feed hands nothing for it from then on.
pub fn run<S, T>(inlet: Inlet, mut spawn: S, tell: T)
where
    S: FnMut(&Launch) -> Option<io::Result<Child>>,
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
    let (mut tour, told) = (Tour::default(), Arc::new(Mutex::new(Told::default())));
    // Why each process is not run, said once each time the band comes to
    // it.
    let mut quiet: [Option<DecoderUpdate>; DECODERS] = Default::default();
    let (mut current, mut told_quiet) = (None, false);
    for piece in inlet.pieces.iter() {
        dropped += piece.dropped;
        let lost_s = dropped / u64::from(piece.rate.max(1));
        if lost_s > told_lost_s {
            told_lost_s = lost_s;
            tell(DecoderUpdate::Behind { lost_s });
        }
        let mut setup = Setup::of(&piece, &inlet.frequencies);
        if current != Some(setup.decoder) {
            current = Some(setup.decoder);
            told_quiet = false;
        }
        if setup.decoder == Decoder::Adsb {
            ending.extend(session.take().map(Session::end));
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
        let slot = setup.decoder.slot().unwrap_or(0);
        if setup.decoder == Decoder::Rds && quiet[slot].is_none() {
            let heard = session.as_ref().map_or(Heard::default(), Session::heard);
            let band = SourceInfo {
                sample_rate: piece.rate,
                center_hz: piece.center_hz,
                description: String::new(),
            };
            match tour.push(&piece.samples, piece.first, &band, heard) {
                Some(station) => setup.window_hz = station,
                // Looking at the band: no station is heard.
                None => {
                    ending.extend(session.take().map(Session::end));
                    let _ = inlet.spare.send(piece.samples);
                    continue;
                }
            }
        }
        if session
            .as_ref()
            .is_some_and(|session| session.setup != setup)
        {
            ending.extend(session.take().map(Session::end));
        }
        if session.is_none() && quiet[slot].is_none() && failed != Some(setup) {
            match Session::start(setup, &mut spawn, tell.clone(), &told) {
                Ok(started) => {
                    tell(DecoderUpdate::Listening {
                        decoder: setup.decoder,
                        center_hz: setup.window_hz,
                        rate: started.rate(),
                    });
                    session = Some(started);
                    failed = None;
                }
                Err(NotStarted::Failed(why)) => {
                    tell(DecoderUpdate::Stopped(why));
                    failed = Some(setup);
                }
                // Not for another window either: the feed hands nothing
                // for it from now on.
                Err(not) => {
                    quiet[slot] = Some(match not {
                        NotStarted::Missing => {
                            let why = setup.decoder.missing(System::here());
                            DecoderUpdate::Stopped(why.into())
                        }
                        _ => DecoderUpdate::Off,
                    });
                    inlet.heard[slot].store(false, Ordering::Relaxed);
                }
            }
        }
        if let (Some(why), false) = (&quiet[slot], told_quiet) {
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

/// Why a decoder did not start.
enum NotStarted {
    /// It is not to be run.
    Off,
    Missing,
    Failed(String),
}

/// The direwolf configurations written by this process: each session's
/// file is its own.
static CONFIGS: AtomicU64 = AtomicU64::new(0);

/// How long AIS-catcher is given to connect for its samples.
const CONNECT_WITHIN: Duration = Duration::from_secs(5);

/// A decoder running for one setup.
struct Session {
    setup: Setup,
    /// None when the decoder takes the whole band.
    ddc: Option<Downconverter>,
    /// For dumpvdl2, whose rate no decimation gives; and the narrowed
    /// samples on their way to it.
    resampler: Option<Resampler>,
    narrowed: Vec<Iq>,
    /// The rate its decoder is given.
    rate: f64,
    /// For direwolf, redsea and multimon-ng, which take sound: the
    /// channel demodulated.
    sound: Option<Sound>,
    /// For redsea: what its station's visit has read.
    visit: Option<Arc<Mutex<Visit>>>,
    input: Input,
    timeline: Arc<Mutex<Timeline>>,
    /// The stream's number of the sample after the last one written.
    written_to: Arc<AtomicU64>,
    /// The decoder's samples written so far: the position of the next.
    written: u64,
    /// The stream's number the next piece has when nothing was left out.
    next: Option<u64>,
    /// Set when the app ends it: then its end is no failure.
    ended: Arc<AtomicBool>,
    reader: JoinHandle<()>,
}

/// The sound a decoder takes: FM, or a pager's at multimon-ng's rate.
enum Sound {
    Fm(Fm),
    Pager(pocsag::Sound),
}

/// Where a decoder's samples go: `rtl_433`'s standard input, or the
/// connection AIS-catcher made to the app's rtl_tcp server.
enum Input {
    Pipe(ChildStdin),
    Tcp(TcpStream),
}

/// Where its messages come from: `rtl_433`'s lines, direwolf's log on
/// Windows (and what else it writes), AIS-catcher's datagrams.
enum Output {
    Lines(ChildStdout),
    Log(PathBuf, ChildStdout),
    Datagrams(UdpSocket),
}

impl Session {
    fn start<S, T>(
        setup: Setup,
        spawn: &mut S,
        tell: T,
        told: &Arc<Mutex<Told>>,
    ) -> Result<Self, NotStarted>
    where
        S: FnMut(&Launch) -> Option<io::Result<Child>>,
        T: Fn(DecoderUpdate) + Send + 'static,
    {
        let ddc = setup.downconverter();
        let rate = match setup.decoder {
            Decoder::Vdl2 => f64::from(vdl2::RATE),
            _ => (ddc.as_ref()).map_or(f64::from(setup.rate), Downconverter::output_rate),
        };
        let name = setup.decoder.program();
        let failed =
            |what: &str, err: io::Error| NotStarted::Failed(format!("{name}: {what}: {err}"));
        let sockets = match setup.decoder {
            Decoder::Ais => {
                let local = (Ipv4Addr::LOCALHOST, 0);
                let samples = TcpListener::bind(local).map_err(|err| failed("no port", err))?;
                let messages = UdpSocket::bind(local).map_err(|err| failed("no port", err))?;
                Some((samples, messages))
            }
            _ => None,
        };
        let (mut dir, mut config, mut log) = (None, None, None);
        let args = match &sockets {
            Some((samples, messages)) => {
                let port = |addr: io::Result<SocketAddr>| addr.map_or(0, |addr| addr.port());
                ais::args(port(samples.local_addr()), port(messages.local_addr()))
            }
            None if setup.decoder == Decoder::Aprs => {
                // direwolf takes its configuration from a file only, and
                // keeps 99 characters of its name: it is started where
                // the file is.
                let temp = std::env::temp_dir();
                let count = CONFIGS.fetch_add(1, Ordering::Relaxed);
                let name = format!("sdr-viewer-direwolf-{}-{count}.conf", std::process::id());
                let logged = match System::here() {
                    System::Windows => {
                        let logged = format!("{name}.log");
                        log = Some(temp.join(&logged));
                        logged
                    }
                    System::Mac | System::Linux => aprs::STDOUT.into(),
                };
                std::fs::write(temp.join(&name), aprs::config(&logged))
                    .map_err(|err| failed("its configuration not written", err))?;
                config = Some(temp.join(&name));
                dir = Some(temp);
                aprs::args(&name)
            }
            None if setup.decoder == Decoder::Rds => rds::args(rate),
            None if setup.decoder == Decoder::Pocsag => pocsag::args(),
            None if setup.decoder == Decoder::Sonde => sonde::args(),
            None if setup.decoder == Decoder::Vdl2 => vdl2::args(),
            None if setup.decoder == Decoder::Acars => acars::args(setup.center_hz, setup.rate),
            None => rtl433::args(setup.window_hz, rate),
        };
        let launch = Launch {
            decoder: setup.decoder,
            center_hz: setup.window_hz,
            rate,
            args,
            dir,
        };
        let started = spawn(&launch).ok_or(NotStarted::Off)?;
        let mut child = started.map_err(|err| match err.kind() {
            io::ErrorKind::NotFound => NotStarted::Missing,
            _ => NotStarted::Failed(format!("{name} did not start: {err}")),
        })?;
        let stop = |mut child: Child, why: String| {
            let _ = child.kill();
            let _ = child.wait();
            let last = child.stderr.take().and_then(last_line);
            let last = last.map_or(String::new(), |line| format!(": {line}"));
            NotStarted::Failed(format!("{name} {why}{last}"))
        };
        let (input, output) = match sockets {
            Some((samples, messages)) => match connected(&samples, &mut child) {
                Ok(mut stream) => match stream.write_all(&ais::HEADER) {
                    Ok(()) => (Input::Tcp(stream), Output::Datagrams(messages)),
                    Err(err) => {
                        return Err(stop(child, format!("did not take its samples ({err})")));
                    }
                },
                Err(why) => return Err(stop(child, why)),
            },
            None => match (child.stdin.take(), child.stdout.take()) {
                (Some(input), Some(output)) => {
                    let output = match log.clone() {
                        Some(log) => Output::Log(log, output),
                        None => Output::Lines(output),
                    };
                    (Input::Pipe(input), output)
                }
                _ => return Err(stop(child, "was started without its pipes".into())),
            },
        };
        let Some(errors) = child.stderr.take() else {
            return Err(stop(child, "was started without its pipes".into()));
        };
        let timeline = Arc::new(Mutex::new(Timeline::new(
            ddc.as_ref().map_or(1, Downconverter::decimation),
        )));
        let written_to = Arc::new(AtomicU64::new(0));
        let ended = Arc::new(AtomicBool::new(false));
        let place = Place {
            timeline: Arc::clone(&timeline),
            written_to: Arc::clone(&written_to),
            rate,
            stream_rate: f64::from(setup.rate),
        };
        let decoder = setup.decoder;
        let told_to_end = Arc::clone(&ended);
        let visit = (decoder == Decoder::Rds).then(|| Arc::new(Mutex::new(Visit::default())));
        let station = visit.as_ref().map(|visit| Station {
            visit: Arc::clone(visit),
            told: Arc::clone(told),
            freq_hz: setup.window_hz,
        });
        let reader = std::thread::spawn(move || {
            let output = (output, errors);
            let heard = (decoder, setup.window_hz, station);
            read(child, output, told_to_end, heard, place, tell);
            // Read as it started; its own, since none is shared.
            for file in [config, log].into_iter().flatten() {
                let _ = std::fs::remove_file(file);
            }
        });
        Ok(Session {
            setup,
            ddc,
            resampler: (decoder == Decoder::Vdl2).then(vdl2::resampler),
            narrowed: Vec::new(),
            rate,
            sound: match decoder {
                Decoder::Aprs => Some(Sound::Fm(Fm::new(rate, aprs::DEVIATION_HZ))),
                Decoder::Rds => Some(Sound::Fm(Fm::new(rate, rds::DEVIATION_HZ))),
                Decoder::Pocsag => Some(Sound::Pager(pocsag::Sound::default())),
                _ => None,
            },
            visit,
            input,
            timeline,
            written_to,
            written: 0,
            next: None,
            ended,
            reader,
        })
    }

    /// The rate its decoder is given.
    fn rate(&self) -> f64 {
        self.rate
    }

    /// What its station's visit has read: nothing for another decoder.
    fn heard(&self) -> Heard {
        let visit = self.visit.as_ref().map(|visit| lock(visit).heard());
        visit.unwrap_or_default()
    }

    /// Narrows a piece and writes it as 16-bit samples — or, for
    /// direwolf and redsea, as the sound of its FM.
    fn write(&mut self, piece: &Piece, out: &mut Vec<Iq>, bytes: &mut Vec<u8>) -> io::Result<()> {
        if self.next != Some(piece.first) {
            let mut timeline = self.timeline.lock().unwrap_or_else(|err| err.into_inner());
            timeline.mark(self.written, piece.first);
        }
        out.clear();
        match (&mut self.ddc, &mut self.resampler) {
            (Some(ddc), Some(resampler)) => {
                self.narrowed.clear();
                ddc.push(&piece.samples, &mut self.narrowed);
                resampler.push(&self.narrowed, out);
            }
            (Some(ddc), None) => ddc.push(&piece.samples, out),
            (None, _) => out.extend_from_slice(&piece.samples),
        }
        bytes.clear();
        match &mut self.sound {
            Some(Sound::Fm(fm)) => fm.push(out, bytes),
            Some(Sound::Pager(sound)) => sound.push(out, bytes),
            None => {
                for sample in out.iter() {
                    for part in [sample.re, sample.im] {
                        let value = (part * 32767.0).round().clamp(-32768.0, 32767.0) as i16;
                        bytes.extend_from_slice(&value.to_le_bytes());
                    }
                }
            }
        }
        if self.setup.decoder == Decoder::Rtl433 && System::here() == System::Windows {
            rtl433::keep_clear_of_text_mode(bytes);
        }
        // Before they are written: a message of them may come back before
        // the write returns.
        let next = piece.first + piece.samples.len() as u64;
        self.written_to.store(next, Ordering::Release);
        match &mut self.input {
            Input::Pipe(input) => input.write_all(bytes)?,
            Input::Tcp(stream) => stream.write_all(bytes)?,
        }
        self.written += out.len() as u64;
        self.next = Some(next);
        Ok(())
    }

    /// Closes its input: `rtl_433` decodes what it has and ends, and its
    /// reader with it; AIS-catcher, which would wait for its samples
    /// again, its reader ends.
    fn end(self) -> JoinHandle<()> {
        self.ended.store(true, Ordering::Relaxed);
        match self.input {
            Input::Pipe(input) => drop(input),
            Input::Tcp(stream) => {
                let _ = stream.shutdown(Shutdown::Both);
            }
        }
        self.reader
    }
}

/// AIS-catcher's connection for its samples, once it makes it: within
/// `CONNECT_WITHIN`, and while it runs; or why not.
fn connected(listener: &TcpListener, child: &mut Child) -> Result<TcpStream, String> {
    listener
        .set_nonblocking(true)
        .map_err(|err| err.to_string())?;
    let since = Instant::now();
    loop {
        match listener.accept() {
            Ok((stream, _)) => {
                stream
                    .set_nonblocking(false)
                    .map_err(|err| err.to_string())?;
                return Ok(stream);
            }
            Err(err) if err.kind() == io::ErrorKind::WouldBlock => {}
            Err(err) => return Err(format!("could not be served its samples ({err})")),
        }
        if let Ok(Some(status)) = child.try_wait() {
            return Err(format!("ended ({status})"));
        }
        if since.elapsed() > CONNECT_WITHIN {
            return Err("did not connect for its samples".into());
        }
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// The last line of a decoder's errors that says something.
fn last_line(errors: impl Read) -> Option<String> {
    let lines = BufReader::new(errors).lines().map_while(Result::ok);
    let last = lines.filter(|line| !line.trim().is_empty()).last();
    last.map(|line| line.trim().to_string())
}

/// How often a log that grows is looked at.
const LOOK: Duration = Duration::from_millis(100);

/// Tells `said` each line of the file at `path` as it is written — the
/// file may not be there yet — until its writer has `ended`.
fn follow(path: &Path, mut ended: impl FnMut() -> bool, mut said: impl FnMut(&str)) {
    let (mut file, mut waiting) = (None, Vec::new());
    loop {
        // Asked before the file is read: what it wrote last is not missed.
        let last = ended();
        if file.is_none() {
            file = File::open(path).ok();
        }
        if let Some(file) = &mut file {
            let _ = file.read_to_end(&mut waiting);
        }
        while let Some(end) = waiting.iter().position(|&byte| byte == b'\n') {
            let line: Vec<u8> = waiting.drain(..=end).collect();
            said(String::from_utf8_lossy(&line).trim_end());
        }
        if last {
            return;
        }
        std::thread::sleep(LOOK);
    }
}

/// How a decoder's positions become the stream's time.
struct Place {
    timeline: Arc<Mutex<Timeline>>,
    written_to: Arc<AtomicU64>,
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

    /// The stream's time written to: for a message without a place.
    fn now(&self) -> Duration {
        let sample = self.written_to.load(Ordering::Acquire);
        Duration::from_secs_f64(sample as f64 / self.stream_rate)
    }
}

/// A station redsea hears: its visit, read by the tour too, and what its
/// visits and the others' told.
struct Station {
    visit: Arc<Mutex<Visit>>,
    told: Arc<Mutex<Told>>,
    freq_hz: f64,
}

fn lock<T>(shared: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    shared.lock().unwrap_or_else(|err| err.into_inner())
}

/// A decoder's reader: its lines or datagrams into messages, a
/// transmission's copies let go, to its end; then, if it failed, why —
/// the last line of its errors. AIS-catcher, which does not end by
/// itself, is ended once the app has `ended` the session and nothing
/// more came for `QUIET`. redsea's lines are its station's visit, one
/// message when it ends, if it tells something.
fn read<T>(
    mut child: Child,
    (output, errors): (Output, ChildStderr),
    ended: Arc<AtomicBool>,
    (decoder, freq_hz, station): (Decoder, f64, Option<Station>),
    place: Place,
    tell: T,
) where
    T: Fn(DecoderUpdate),
{
    let last_error = std::thread::spawn(move || last_line(errors));
    let mut repeats = Repeats::default();
    let mut packets = aprs::Lines::default();
    let mut frames = sonde::Frames::default();
    let mut said = |line: &str| {
        if let Some(station) = &station {
            lock(&station.visit).read(line);
            return;
        }
        let parsed = match decoder {
            Decoder::Ais => ais::parse(line).map(|message| (None, message)),
            Decoder::Aprs => packets.read(line, freq_hz).map(|message| (None, message)),
            Decoder::Pocsag => pocsag::parse(line, freq_hz).map(|message| (None, message)),
            Decoder::Sonde => frames.read(line, freq_hz).map(|message| (None, message)),
            Decoder::Vdl2 => vdl2::parse(line).map(|message| (None, message)),
            _ => rtl433::parse(line),
        };
        let Some((position_s, mut message)) = parsed else {
            return;
        };
        message.start = position_s
            .and_then(|position_s| place.start(position_s))
            .unwrap_or_else(|| place.now());
        if !repeats.is_copy(&message) {
            tell(DecoderUpdate::Message(message));
        }
    };
    let mut last_said = None;
    let status = match output {
        // Its lines may be copies of one message: told once no more come.
        Output::Lines(output) if decoder == Decoder::Acars => {
            let (line, lines) = std::sync::mpsc::channel();
            let reader = std::thread::spawn(move || {
                let mut all = BufReader::new(output).lines().map_while(Result::ok);
                all.try_for_each(|text| line.send(text))
            });
            let mut loudest = Loudest::default();
            loop {
                let told = match lines.recv_timeout(acars::SETTLES) {
                    Ok(line) => acars::parse(&line).and_then(|mut message| {
                        message.start = place.now();
                        loudest.push(message)
                    }),
                    Err(RecvTimeoutError::Timeout) => loudest.take(),
                    Err(RecvTimeoutError::Disconnected) => break,
                };
                if let Some(message) = told {
                    tell(DecoderUpdate::Message(message));
                }
            }
            if let Some(message) = loudest.take() {
                tell(DecoderUpdate::Message(message));
            }
            let _ = reader.join();
            Some(child.wait())
        }
        Output::Lines(output) => {
            for line in BufReader::new(output).lines().map_while(Result::ok) {
                said(&line);
            }
            if let Some(station) = &station {
                let visit = lock(&station.visit).message(station.freq_hz);
                if let Some(mut message) = visit {
                    message.start = place.now();
                    if lock(&station.told).news(&message) {
                        tell(DecoderUpdate::Message(message));
                    }
                }
            }
            Some(child.wait())
        }
        Output::Log(path, rest) => {
            // Read, or it would stand still with a full pipe; why it
            // fails is there too, with its whole usage after it.
            let rest = std::thread::spawn(move || {
                let lines = BufReader::new(rest).lines().map_while(Result::ok);
                lines.filter(|line| line.starts_with("Could not")).last()
            });
            follow(&path, || !matches!(child.try_wait(), Ok(None)), &mut said);
            last_said = rest.join().ok().flatten();
            Some(child.wait())
        }
        Output::Datagrams(socket) => {
            let mut buffer = vec![0; 65_536];
            let _ = socket.set_read_timeout(Some(QUIET));
            // Whether a wait of `QUIET` began after the session ended.
            let mut ending = false;
            let status = loop {
                if let Ok(len) = socket.recv(&mut buffer) {
                    String::from_utf8_lossy(&buffer[..len])
                        .lines()
                        .for_each(&mut said);
                    continue;
                }
                if ending {
                    let _ = child.kill();
                    let _ = child.wait();
                    break None;
                }
                ending = ended.load(Ordering::Relaxed);
                if let Some(status) = child.try_wait().transpose() {
                    break Some(status);
                }
            };
            if socket.set_nonblocking(true).is_ok() {
                while let Ok(len) = socket.recv(&mut buffer) {
                    String::from_utf8_lossy(&buffer[..len])
                        .lines()
                        .for_each(&mut said);
                }
            }
            status
        }
    };
    // Ended by the app: what it says is nobody's, and what it started may
    // hold its errors open long after.
    let Some(status) = status else {
        return;
    };
    let last_error = last_error.join().ok().flatten().or(last_said);
    let name = decoder.program();
    match status {
        Ok(status) if status.success() => {}
        Ok(status) => {
            let why = last_error.map_or(String::new(), |line| format!(": {line}"));
            tell(DecoderUpdate::Stopped(format!(
                "{name} ended ({status}){why}"
            )));
        }
        Err(err) => tell(DecoderUpdate::Stopped(format!("{name}: {err}"))),
    }
}

/// How long AIS-catcher's reader waits for a datagram before it looks
/// whether its process ended or is to be.
const QUIET: Duration = Duration::from_millis(100);

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::{Command, Stdio};
    use std::sync::mpsc;

    const RATE: u32 = 2_400_000;

    /// A failed process's status, as the system's library tells it.
    const EXIT_1: &str = if cfg!(windows) {
        "exit code: 1"
    } else {
        "exit status: 1"
    };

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
    ) -> impl FnMut(&Launch) -> Option<io::Result<Child>> {
        let script = script.to_string();
        move |launch| {
            let _ = started.send((launch.center_hz, launch.rate));
            let child = Command::new("sh")
                .args(["-c", &script])
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .spawn();
            Some(child)
        }
    }

    /// Runs the bridge over `pieces`, handed as the reader would, with a
    /// decoder running `script`: what it told, and the windows it started.
    fn bridge(script: &str, pieces: &[(u64, f64, usize)]) -> (Vec<DecoderUpdate>, Vec<(f64, f64)>) {
        let (mut feed, inlet) = channel(pieces.len(), Frequencies::default());
        for &(first, window_hz, count) in pieces {
            assert!(feed.hand(&samples(count), first, &band(433.92e6), window_hz));
        }
        drop(feed);
        let (told, updates) = mpsc::channel();
        let (started, windows) = mpsc::channel();
        run(inlet, fake(script, started), move |update| {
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
        let why = DecoderUpdate::Stopped(format!("rtl_433 ended ({EXIT_1}): Unknown option -x"));
        assert_eq!(stopped, [&why]);
    }

    /// The bridge in a thread of its own, `rtl_433` started by `spawn`
    /// if any: the feed, where it tells, and the thread.
    fn running<S>(spawn: S) -> (Feed, Receiver<DecoderUpdate>, JoinHandle<()>)
    where
        S: FnMut(&Launch) -> Option<io::Result<Child>> + Send + 'static,
    {
        let (feed, inlet) = channel(64, Frequencies::default());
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
    fn the_band_chooses_the_decoder() {
        assert_eq!(
            decoder_of(1090e6, RATE, &Frequencies::default()),
            Decoder::Adsb
        );
        assert_eq!(
            decoder_of(162e6, RATE, &Frequencies::default()),
            Decoder::Ais
        );
        assert_eq!(
            decoder_of(161.5e6, RATE, &Frequencies::default()),
            Decoder::Ais
        );
        assert_eq!(
            decoder_of(144.8e6, RATE, &Frequencies::default()),
            Decoder::Aprs
        );
        assert_eq!(
            decoder_of(145.5e6, RATE, &Frequencies::default()),
            Decoder::Aprs
        );
        assert_eq!(
            decoder_of(433.92e6, RATE, &Frequencies::default()),
            Decoder::Rtl433
        );
        assert_eq!(
            decoder_of(101e6, RATE, &Frequencies::default()),
            Decoder::Rds
        );
        assert_eq!(
            decoder_of(87.5e6, RATE, &Frequencies::default()),
            Decoder::Rds
        );
        assert_eq!(
            decoder_of(166.35e6, RATE, &Frequencies::default()),
            Decoder::Pocsag
        );
        // A pager or an APRS channel named elsewhere is heard there.
        let named = Frequencies {
            aprs_hz: 144.39e6,
            pager_hz: 153e6,
            sonde_hz: 402e6,
            window_hz: 315e6,
        };
        assert_eq!(decoder_of(402.3e6, RATE, &named), Decoder::Sonde);
        assert_eq!(decoder_of(405.6e6, RATE, &named), Decoder::Rtl433);
        let usual = Frequencies::default();
        assert_eq!(decoder_of(405.6e6, RATE, &usual), Decoder::Sonde);
        assert_eq!(decoder_of(acars::CENTER_HZ, RATE, &usual), Decoder::Acars);
        assert_eq!(decoder_of(125e6, RATE, &usual), Decoder::Rtl433);
        assert_eq!(decoder_of(136.975e6, RATE, &usual), Decoder::Vdl2);
        assert_eq!(decoder_of(166.35e6, RATE, &named), Decoder::Rtl433);
        assert_eq!(decoder_of(153e6, RATE, &named), Decoder::Pocsag);
        assert_eq!(decoder_of(144.39e6, RATE, &named), Decoder::Aprs);
        assert_eq!(decoder_of(145.5e6, RATE, &named), Decoder::Rtl433);
        // And rtl_433's window, while the band holds it.
        let (feed, _inlet) = channel(1, named);
        assert_eq!(feed.window(&band(315.2e6), None), 315e6);
        assert_eq!(feed.window(&band(315.2e6), Some(315.5e6)), 315.5e6);
        assert_eq!(feed.window(&band(433.92e6), None), 433.92e6);
        // AIS-catcher takes a multiple of its 96 kS/s.
        assert_eq!(
            decoder_of(162e6, 2_048_000, &Frequencies::default()),
            Decoder::Rtl433
        );
    }

    /// AIS-catcher of its own: a thread that takes its samples from the
    /// port its arguments name, and once it has `expected` bytes of them
    /// sends their count as a ship's MMSI to the port for its messages;
    /// its process, which waits to be ended, is `sh`'s, with a `sleep` of
    /// its own that keeps its errors open after `sh` is killed — as
    /// Ubuntu's `sh` does even with `sleep` alone.
    fn fake_ais(
        expected: usize,
        started: Sender<Launch>,
    ) -> impl FnMut(&Launch) -> Option<io::Result<Child>> {
        move |launch| {
            let _ = started.send(launch.clone());
            let port = |flag: &str| {
                let at = launch.args.iter().position(|arg| arg == flag).unwrap();
                launch.args[at + 2].parse::<u16>().unwrap()
            };
            let (samples, messages) = (port("-t"), port("-u"));
            std::thread::spawn(move || {
                let mut stream = TcpStream::connect((Ipv4Addr::LOCALHOST, samples)).unwrap();
                let mut header = [0; 12];
                stream.read_exact(&mut header).unwrap();
                assert_eq!(header, ais::HEADER);
                let mut taken = vec![0; expected];
                stream.read_exact(&mut taken).unwrap();
                let line = format!(
                    r#"{{"class":"AIS","channel":"B","mmsi":{},"speed":12.5}}"#,
                    taken.len()
                );
                let socket = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
                socket
                    .send_to(line.as_bytes(), (Ipv4Addr::LOCALHOST, messages))
                    .unwrap();
            });
            let child = Command::new("sh")
                .args(["-c", "sleep 60; true"])
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::piped())
                .spawn();
            Some(child)
        }
    }

    #[test]
    fn on_162_mhz_ais_catcher_hears_the_band_narrowed_to_its_rate() {
        let began = std::time::Instant::now();
        let (started, launches) = mpsc::channel();
        // 0.1 s at 96 kS/s, four bytes a sample.
        let spawn = fake_ais(38_400, started);
        let (mut feed, inlet) = channel(4, Frequencies::default());
        // The window asked for is `rtl_433`'s: AIS-catcher's is 162 MHz.
        assert!(feed.hand(&samples(240_000), 0, &band(162e6), 433.92e6));
        drop(feed);
        let (told, updates) = mpsc::channel();
        run(inlet, spawn, move |update| {
            let _ = told.send(update);
        });
        let launches: Vec<Launch> = launches.try_iter().collect();
        assert_eq!(launches.len(), 1);
        assert_eq!(launches[0].decoder, Decoder::Ais);
        assert_eq!((launches[0].center_hz, launches[0].rate), (162e6, 96_000.0));
        let updates: Vec<DecoderUpdate> = updates.try_iter().collect();
        assert_eq!(
            updates[0],
            DecoderUpdate::Listening {
                decoder: Decoder::Ais,
                center_hz: 162e6,
                rate: 96_000.0
            }
        );
        let messages = messages(&updates);
        assert_eq!(messages.len(), 1, "{updates:?}");
        assert_eq!(messages[0].device.id.as_deref(), Some("38400"));
        assert_eq!(messages[0].freq_hz, Some(162.025e6));
        // Placed at the end of what it was given, not where it began.
        assert_eq!(messages[0].start, Duration::from_millis(100));
        assert!(!messages[0].placed);
        // Ended by the app, it is no failure, and nothing of it is waited
        // for: not what it left running.
        assert_eq!(updates.len(), 2, "{updates:?}");
        assert!(began.elapsed() < Duration::from_secs(20));
    }

    #[test]
    fn on_144_8_mhz_direwolf_hears_the_channel_as_sound() {
        let (started, launches) = mpsc::channel();
        // It tells, as the packet's comment, the bytes it was given.
        let script = r#"n=$(wc -c | tr -d ' ')
echo "[0.3] N0CALL-9>APDW17,WIDE1-1:!4043.50N/07400.00W>demo<0x0a>"
echo "0,1796392400,2026-12-04T13:53:20Z,N0CALL-9,N0CALL-9,50(14/14),0,!,N0CALL-9,/>,40.725000,-74.000000,,,,,,,,,,$n" >> "$LOG""#;
        let spawn = move |launch: &Launch| {
            let config = launch.dir.as_ref().unwrap().join(&launch.args[1]);
            let written = std::fs::read_to_string(&config).ok();
            // Its log is where the configuration tells.
            let told = written.as_deref().and_then(|text| text.lines().last());
            let log = told.and_then(|line| line.strip_prefix("LOGFILE "));
            let child = Command::new("sh")
                .args(["-c", script])
                .env("LOG", log.unwrap_or_default())
                .current_dir(launch.dir.as_ref().unwrap())
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .spawn();
            let _ = started.send((launch.clone(), config, written));
            Some(child)
        };
        let (mut feed, inlet) = channel(4, Frequencies::default());
        assert!(feed.hand(&samples(240_000), 0, &band(144.8e6), 433.92e6));
        drop(feed);
        let (told, updates) = mpsc::channel();
        run(inlet, spawn, move |update| {
            let _ = told.send(update);
        });
        let launches: Vec<_> = launches.try_iter().collect();
        assert_eq!(launches.len(), 1);
        let (launch, config, written) = &launches[0];
        assert_eq!(launch.decoder, Decoder::Aprs);
        assert_eq!((launch.center_hz, launch.rate), (144.8e6, 24_000.0));
        // Its configuration is written where it is started, named by its
        // arguments, and removed when it has ended.
        let log = match System::here() {
            System::Windows => format!("{}.log", launch.args[1]),
            System::Mac | System::Linux => aprs::STDOUT.into(),
        };
        assert_eq!(written.as_deref(), Some(aprs::config(&log).as_str()));
        assert!(!config.exists());
        assert!(System::here() != System::Windows || !config.with_file_name(log).exists());
        let updates: Vec<DecoderUpdate> = updates.try_iter().collect();
        assert_eq!(
            updates[0],
            DecoderUpdate::Listening {
                decoder: Decoder::Aprs,
                center_hz: 144.8e6,
                rate: 24_000.0
            }
        );
        let messages = messages(&updates);
        assert_eq!(messages.len(), 1, "{updates:?}");
        let station = messages[0];
        assert_eq!(station.device.id.as_deref(), Some("N0CALL-9"));
        // 0.1 s of sound at 24 kS/s, two bytes a sample.
        let comment = station.fields.iter().find(|(name, _)| name == "comment");
        assert_eq!(comment.map(|(_, said)| said.as_str()), Some("4800"));
        assert_eq!(station.start, Duration::from_millis(100));
        assert!(!station.placed);
    }

    #[test]
    fn on_the_pager_s_channel_multimon_ng_hears_it_as_its_sound() {
        let (started, launches) = mpsc::channel();
        // It tells, as the page's text, the bytes it was given.
        let script = r#"n=$(wc -c | tr -d ' ')
echo "POCSAG1200: Address: 1234567  Function: 3  Alpha:   bytes $n<EOT>""#;
        let spawn = move |launch: &Launch| {
            let _ = started.send(launch.clone());
            let child = Command::new("sh")
                .args(["-c", script])
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .spawn();
            Some(child)
        };
        let pager = Frequencies {
            pager_hz: 166.4e6,
            ..Frequencies::default()
        };
        let (mut feed, inlet) = channel(4, pager);
        assert!(feed.hand(&samples(240_000), 0, &band(166e6), 433.92e6));
        drop(feed);
        let (told, updates) = mpsc::channel();
        run(inlet, spawn, move |update| {
            let _ = told.send(update);
        });
        let launches: Vec<Launch> = launches.try_iter().collect();
        assert_eq!(launches.len(), 1);
        assert_eq!(launches[0].decoder, Decoder::Pocsag);
        assert_eq!(
            (launches[0].center_hz, launches[0].rate),
            (166.4e6, 24_000.0)
        );
        assert_eq!(launches[0].args, pocsag::args());
        let updates: Vec<DecoderUpdate> = updates.try_iter().collect();
        let messages = messages(&updates);
        assert_eq!(messages.len(), 1, "{updates:?}");
        let page = messages[0];
        assert_eq!(page.device.id.as_deref(), Some("1234567"));
        // 0.1 s: 2400 of the channel's samples, 2205 of sound at 22 050
        // S/s, two bytes each, without the 5 past a whole step and with the
        // one before them all.
        assert_eq!(page.fields[0], ("message".into(), "bytes 4402".into()));
        assert!((page.freq_hz.unwrap() - 166.4e6).abs() < 1.0);
        assert!(!page.placed);
    }

    #[test]
    fn ais_catcher_that_never_connects_is_told_and_ended() {
        let quits = |_: &Launch| {
            let child = Command::new("sh")
                .args(["-c", "echo 'RTLTCP: cannot open connection' >&2; exit 1"])
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::piped())
                .spawn();
            Some(child)
        };
        let (mut feed, updates, thread) = running(quits);
        assert!(feed.hand(&samples(100), 0, &band(162e6), 433.92e6));
        let why = format!("AIS-catcher ended ({EXIT_1}): RTLTCP: cannot open connection");
        assert_eq!(next(&updates), DecoderUpdate::Stopped(why));
        drop(feed);
        thread.join().unwrap();
    }

    #[test]
    fn without_ais_catcher_162_mhz_says_how_to_install_it_and_the_window_goes_on() {
        let missing = |launch: &Launch| match launch.decoder {
            Decoder::Ais => Some(Err(io::Error::from(io::ErrorKind::NotFound))),
            _ => None,
        };
        let (mut feed, updates, thread) = running(missing);
        assert!(feed.hand(&samples(100), 0, &band(162e6), 433.92e6));
        assert_eq!(
            next(&updates),
            DecoderUpdate::Stopped(Decoder::Ais.missing(System::here()).into())
        );
        // Nothing more is handed for it.
        assert!(
            feed.piece(&samples(100), 100, &band(162e6), 433.92e6)
                .is_none()
        );
        // Elsewhere `rtl_433`, not run here, is off; back on 162 MHz it
        // is said again.
        assert!(feed.hand(&samples(100), 200, &band(433.92e6), 433.92e6));
        assert_eq!(next(&updates), DecoderUpdate::Off);
        assert!(feed.hand(&samples(100), 300, &band(162e6), 433.92e6));
        assert_eq!(
            next(&updates),
            DecoderUpdate::Stopped(Decoder::Ais.missing(System::here()).into())
        );
        drop(feed);
        thread.join().unwrap();
    }

    /// The generator tuned to 100 MHz, its two broadcast stations
    /// sending RDS: `secs` of it, as the reader hands them over.
    fn broadcast(secs: f64) -> (Vec<Vec<Iq>>, SourceInfo) {
        use sdr_core::Source;
        use sdr_core::generator::{Generator, GeneratorConfig};
        let mut generator = Generator::new(GeneratorConfig::demo());
        generator.tune(100e6).unwrap();
        let mut buf = vec![Iq::new(0.0, 0.0); 16 * 1024];
        let mut pieces = Vec::new();
        while (pieces.len() * buf.len()) as f64 / f64::from(RATE) < secs {
            let n = generator.read(&mut buf).unwrap();
            pieces.push(buf[..n].to_vec());
        }
        (pieces, generator.info())
    }

    /// Runs the bridge over `pieces` of `info`, decoders started by
    /// `spawn`: what it told.
    fn heard<S>(pieces: &[Vec<Iq>], info: &SourceInfo, spawn: S) -> Vec<DecoderUpdate>
    where
        S: FnMut(&Launch) -> Option<io::Result<Child>>,
    {
        let (mut feed, inlet) = channel(pieces.len(), Frequencies::default());
        let mut first = 0;
        for piece in pieces {
            assert!(feed.hand(piece, first, info, 433.92e6));
            first += piece.len() as u64;
        }
        drop(feed);
        let (told, updates) = mpsc::channel();
        run(inlet, spawn, move |update| {
            let _ = told.send(update);
        });
        updates.try_iter().collect()
    }

    #[test]
    fn in_the_fm_band_each_station_is_heard_in_turn_by_a_redsea_of_its_own() {
        let (pieces, info) = broadcast(6.0);
        let (started, launches) = mpsc::channel();
        // It tells at once the station's name and text, from where it was
        // started: the tour goes on to the next station.
        let spawn = move |launch: &Launch| {
            let _ = started.send(launch.clone());
            let pi = if launch.center_hz < 100e6 {
                "4DE0"
            } else {
                "4DE1"
            };
            let group = format!(
                r#"{{"pi":"0x{pi}","group":"2A","ps":"FAKE {pi}","radiotext":"rate {}"}}"#,
                launch.args[1]
            );
            let script = format!("echo '{group}'; cat > /dev/null");
            let child = Command::new("sh")
                .args(["-c", &script])
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .spawn();
            Some(child)
        };
        let updates = heard(&pieces, &info, spawn);
        let launches: Vec<Launch> = launches.try_iter().collect();
        // In turn, from the lowest, again and again.
        let stations: Vec<f64> = launches.iter().map(|launch| launch.center_hz).collect();
        assert!(stations.len() >= 2, "{updates:?}");
        for (at, station) in stations.iter().enumerate() {
            assert_eq!(*station, [99.6e6, 100.4e6][at % 2]);
        }
        assert!(launches.iter().all(|launch| launch.decoder == Decoder::Rds));
        assert_eq!(launches[0].args, ["-r", "171429", "-p"]);
        let listening = DecoderUpdate::Listening {
            decoder: Decoder::Rds,
            center_hz: 99.6e6,
            rate: 2.4e6 / 14.0,
        };
        assert_eq!(updates[0], listening);
        // One message a station: its visits after the first say the same.
        let messages = messages(&updates);
        let said: Vec<(Option<&str>, Option<&str>, &str)> = messages
            .iter()
            .map(|message| {
                let device = &message.device;
                let ps = &message.fields[0].1;
                (device.channel.as_deref(), device.id.as_deref(), ps.as_str())
            })
            .collect();
        assert_eq!(
            said,
            [
                (Some("99.6"), Some("4DE0"), "FAKE 4DE0"),
                (Some("100.4"), Some("4DE1"), "FAKE 4DE1")
            ]
        );
        assert!(messages.iter().all(|message| !message.placed));
        // Of when its visit ended: after the band was looked at.
        assert!(messages[0].start > Duration::from_millis(55));
    }

    #[test]
    fn how_to_install_a_decoder_is_the_system_s_own() {
        let programs = [
            Decoder::Rtl433,
            Decoder::Ais,
            Decoder::Aprs,
            Decoder::Pocsag,
            Decoder::Rds,
        ];
        for decoder in programs {
            let told = format!("{} is not installed: ", decoder.program());
            for system in [System::Mac, System::Linux, System::Windows] {
                assert!(decoder.missing(system).starts_with(&told), "{decoder:?}");
            }
            let mac = decoder.missing(System::Mac);
            assert!(!mac.contains("apt") && !mac.contains(".deb"), "{mac}");
            assert!(!decoder.missing(System::Linux).contains("brew"));
            let windows = decoder.missing(System::Windows);
            for other in ["brew", "apt", "decoders.sh"] {
                assert!(!windows.contains(other), "{windows}");
            }
        }
        assert_eq!(
            Decoder::Rtl433.missing(System::Mac),
            "rtl_433 is not installed: brew install rtl_433"
        );
    }

    #[test]
    fn on_windows_a_decoder_is_taken_from_beside_the_app_first() {
        let exe = Path::new("apps/sdr-viewer.exe");
        let there = Path::new("apps/decoders/rtl_433.exe");
        assert_eq!(beside("rtl_433", Some(exe), |path| path == there), there);
        let none = beside("direwolf", Some(exe), |path| path == there);
        assert_eq!(none, Path::new("direwolf"));
        assert_eq!(beside("rtl_433", None, |_| true), Path::new("rtl_433"));
    }

    #[test]
    fn a_log_is_read_as_it_grows_to_its_writers_last_line() {
        let name = format!("sdr-viewer-follow-{}.log", std::process::id());
        let path = std::env::temp_dir().join(name);
        let _ = std::fs::remove_file(&path);
        let mut looks = 0;
        let mut lines = Vec::new();
        // Nothing yet; a line and a half; the rest, and it ended.
        let ended = || {
            looks += 1;
            match looks {
                1 => {}
                2 => std::fs::write(&path, "one\r\ntw").unwrap(),
                _ => std::fs::write(&path, "one\r\ntwo\n").unwrap(),
            }
            looks == 3
        };
        follow(&path, ended, |line| lines.push(line.to_string()));
        assert_eq!(lines, ["one", "two"]);
        std::fs::remove_file(&path).unwrap();
    }

    #[test]
    fn without_redsea_the_fm_band_says_how_to_install_it() {
        let (pieces, info) = broadcast(0.2);
        let missing = |_: &Launch| Some(Err(io::Error::from(io::ErrorKind::NotFound)));
        let updates = heard(&pieces, &info, missing);
        assert_eq!(
            updates,
            [DecoderUpdate::Stopped(
                Decoder::Rds.missing(System::here()).into()
            )]
        );
    }

    #[test]
    fn a_decoder_not_installed_is_named_with_how_to_install_it_and_not_tried_again() {
        use std::sync::atomic::AtomicUsize;
        let tries = Arc::new(AtomicUsize::new(0));
        let counted = Arc::clone(&tries);
        let missing = move |_: &Launch| {
            counted.fetch_add(1, Ordering::Relaxed);
            Some(Err(io::Error::from(io::ErrorKind::NotFound)))
        };
        let (mut feed, updates, thread) = running(missing);
        let info = band(433.92e6);
        assert!(feed.hand(&samples(100), 0, &info, 433.92e6));
        let why = Decoder::Rtl433.missing(System::here());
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
        let (mut feed, updates, thread) = running(fake("cat > /dev/null", started));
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
        let (mut feed, updates, thread) = running(|_: &Launch| None);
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
        let (mut feed, inlet) = channel(1, Frequencies::default());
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
        let (mut feed, inlet) = channel(1_000, Frequencies::default());
        let window_hz = feed.window(&info, None);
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
        run(inlet, spawn_decoders(true), move |update| {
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

    /// The demo's APRS station through the bridge to the direwolf
    /// installed.
    #[test]
    #[ignore = "needs direwolf installed"]
    fn live_direwolf_reads_the_demo_s_aprs_beacon() {
        use sdr_core::Source;
        use sdr_core::generator::{Generator, GeneratorConfig};

        let mut generator = Generator::new(GeneratorConfig::demo());
        generator.tune(144.8e6).unwrap();
        let info = generator.info();
        let (mut feed, inlet) = channel(1_000, Frequencies::default());
        let mut buf = vec![Iq::new(0.0, 0.0); 16 * 1024];
        let mut first = 0;
        // From 2.5 s for 0.79 s, its sound's length.
        while first < 4 * u64::from(info.sample_rate) {
            let n = generator.read(&mut buf).unwrap();
            assert!(feed.hand(&buf[..n], first, &info, 433.92e6));
            first += n as u64;
        }
        drop(feed);
        let (told, updates) = mpsc::channel();
        run(inlet, spawn_decoders(false), move |update| {
            let _ = told.send(update);
        });
        let updates: Vec<DecoderUpdate> = updates.try_iter().collect();
        let messages = messages(&updates);
        assert_eq!(messages.len(), 1, "{updates:?}");
        let station = messages[0];
        assert_eq!(station.device.model, "APRS");
        assert_eq!(station.device.id.as_deref(), Some("N0CALL-9"));
        let comment = station.fields.iter().find(|(name, _)| name == "comment");
        assert_eq!(
            comment.map(|(_, said)| said.as_str()),
            Some("sdr-viewer demo")
        );
    }

    /// The demo's pager through the bridge to the multimon-ng installed.
    #[test]
    #[ignore = "needs multimon-ng installed"]
    fn live_multimon_ng_reads_the_demo_s_page() {
        use sdr_core::Source;
        use sdr_core::generator::{DEMO_PAGER, Generator, GeneratorConfig};

        let mut generator = Generator::new(GeneratorConfig::demo());
        generator.tune(166.35e6).unwrap();
        let info = generator.info();
        let (mut feed, inlet) = channel(1_000, Frequencies::default());
        let mut buf = vec![Iq::new(0.0, 0.0); 16 * 1024];
        let mut first = 0;
        // From 1.5 s for 0.94 s.
        while first < 3 * u64::from(info.sample_rate) {
            let n = generator.read(&mut buf).unwrap();
            assert!(feed.hand(&buf[..n], first, &info, 433.92e6));
            first += n as u64;
        }
        drop(feed);
        let (told, updates) = mpsc::channel();
        run(inlet, spawn_decoders(false), move |update| {
            let _ = told.send(update);
        });
        let updates: Vec<DecoderUpdate> = updates.try_iter().collect();
        let messages = messages(&updates);
        assert_eq!(messages.len(), 1, "{updates:?}");
        let page = messages[0];
        assert_eq!(page.device.model, "POCSAG");
        assert_eq!(page.device.id, Some(DEMO_PAGER.0.to_string()));
        let text = page.fields.iter().find(|(name, _)| name == "message");
        assert_eq!(text.map(|(_, said)| said.as_str()), Some(DEMO_PAGER.1));
    }

    /// The demo's aircraft through the bridge to the dumpvdl2 installed.
    #[test]
    #[ignore = "needs dumpvdl2 installed"]
    fn live_dumpvdl2_reads_the_demo_s_aircraft() {
        use sdr_core::Source;
        use sdr_core::generator::{DEMO_VDL2, Generator, GeneratorConfig};

        let mut generator = Generator::new(GeneratorConfig::demo());
        generator.tune(vdl2::CENTER_HZ + 300e3).unwrap();
        let info = generator.info();
        let (mut feed, inlet) = channel(1_000, Frequencies::default());
        let mut buf = vec![Iq::new(0.0, 0.0); 16 * 1024];
        let mut first = 0;
        // At 1 s, for 30 ms.
        while first < 2 * u64::from(info.sample_rate) {
            let n = generator.read(&mut buf).unwrap();
            assert!(feed.hand(&buf[..n], first, &info, 433.92e6));
            first += n as u64;
        }
        drop(feed);
        let (told, updates) = mpsc::channel();
        run(inlet, spawn_decoders(false), move |update| {
            let _ = told.send(update);
        });
        let updates: Vec<DecoderUpdate> = updates.try_iter().collect();
        let messages = messages(&updates);
        assert_eq!(messages.len(), 1, "{updates:?}");
        let told = messages[0];
        assert_eq!(told.decoder, Decoder::Vdl2);
        assert_eq!(told.device.id.as_deref(), Some("738de0"));
        assert_eq!(told.freq_hz, Some(136.975e6));
        let field = |name: &str| {
            let found = told.fields.iter().find(|(field, _)| field == name);
            found.map(|(_, said)| said.as_str())
        };
        let (_, _, block) = DEMO_VDL2;
        assert_eq!(field("tail"), Some(block.tail));
        assert_eq!(field("message"), Some(block.text));
    }

    /// The demo's aircraft through the bridge to the acarsdec installed.
    #[test]
    #[ignore = "needs acarsdec installed"]
    fn live_acarsdec_reads_the_demo_s_aircraft() {
        use sdr_core::Source;
        use sdr_core::generator::{DEMO_ACARS, Generator, GeneratorConfig};

        let mut generator = Generator::new(GeneratorConfig::demo());
        generator.tune(acars::CENTER_HZ).unwrap();
        let info = generator.info();
        let (mut feed, inlet) = channel(1_000, Frequencies::default());
        let mut buf = vec![Iq::new(0.0, 0.0); 16 * 1024];
        let mut first = 0;
        // From 2 s for some 0.3 s.
        while first < 3 * u64::from(info.sample_rate) {
            let n = generator.read(&mut buf).unwrap();
            assert!(feed.hand(&buf[..n], first, &info, 433.92e6));
            first += n as u64;
        }
        drop(feed);
        let (told, updates) = mpsc::channel();
        run(inlet, spawn_decoders(false), move |update| {
            let _ = told.send(update);
        });
        let updates: Vec<DecoderUpdate> = updates.try_iter().collect();
        let messages = messages(&updates);
        assert_eq!(messages.len(), 1, "{updates:?}");
        let told = messages[0];
        assert_eq!(told.decoder, Decoder::Acars);
        assert_eq!(told.device.id.as_deref(), Some(DEMO_ACARS.tail));
        assert_eq!(told.freq_hz, Some(131.725e6));
        let field = |name: &str| {
            let found = told.fields.iter().find(|(field, _)| field == name);
            found.map(|(_, said)| said.as_str())
        };
        assert_eq!(field("flight"), Some(DEMO_ACARS.flight));
        assert_eq!(field("message"), Some(DEMO_ACARS.text));
    }

    /// The demo's radiosonde through the bridge to the rs41mod
    /// installed, a receiver's error off its frequency too.
    #[test]
    #[ignore = "needs rs41mod installed"]
    fn live_rs41mod_reads_the_demo_s_sonde() {
        use sdr_core::Source;
        use sdr_core::generator::{DEMO_SONDE, Generator, GeneratorConfig};

        for off_hz in [0.0, 2_000.0] {
            let mut generator = Generator::new(GeneratorConfig::demo());
            generator.tune(405.6e6).unwrap();
            let info = generator.info();
            let named = Frequencies {
                sonde_hz: 405.3e6 + off_hz,
                ..Frequencies::default()
            };
            let (mut feed, inlet) = channel(4_000, named);
            let mut buf = vec![Iq::new(0.0, 0.0); 16 * 1024];
            let mut first = 0;
            while first < 14 * u64::from(info.sample_rate) {
                let n = generator.read(&mut buf).unwrap();
                assert!(feed.hand(&buf[..n], first, &info, 433.92e6));
                first += n as u64;
            }
            drop(feed);
            let (told, updates) = mpsc::channel();
            run(inlet, spawn_decoders(false), move |update| {
                let _ = told.send(update);
            });
            let updates: Vec<DecoderUpdate> = updates.try_iter().collect();
            let messages = messages(&updates);
            // The first frame read and the tenth after it.
            assert_eq!(messages.len(), 2, "{off_hz} Hz off: {updates:?}");
            let sonde = messages[0];
            assert_eq!(sonde.decoder, Decoder::Sonde);
            assert_eq!(sonde.device.id.as_deref(), Some(DEMO_SONDE.serial));
            let field = |name: &str| {
                let found = sonde.fields.iter().find(|(field, _)| field == name);
                found.map(|(_, said)| said.as_str())
            };
            assert_eq!(field("latitude"), Some("40.78"));
            assert_eq!(field("drift_km_h"), Some("72"));
            assert_eq!(field("climb_m_s"), Some("5"));
            assert_eq!(field("drift_deg"), Some("90"));
        }
    }

    /// The demo's two broadcast stations through the bridge to the
    /// redsea installed: each one's name, type and text.
    #[test]
    #[ignore = "needs redsea installed"]
    fn live_redsea_reads_the_demo_s_stations() {
        let (pieces, info) = broadcast(8.0);
        let updates = heard(&pieces, &info, spawn_decoders(false));
        let messages = messages(&updates);
        assert_eq!(messages.len(), 2, "{updates:?}");
        let field = |at: usize, name: &str| {
            let found = messages[at].fields.iter().find(|(field, _)| field == name);
            found.map(|(_, said)| said.as_str())
        };
        assert_eq!(messages[0].device.channel.as_deref(), Some("99.6"));
        assert_eq!(messages[0].device.id.as_deref(), Some("4DE0"));
        assert_eq!(field(0, "ps"), Some("SDR DEMO"));
        assert_eq!(field(0, "prog_type"), Some("Pop music"));
        assert_eq!(field(0, "radiotext"), Some("sdr-viewer demo station"));
        assert_eq!(messages[1].device.id.as_deref(), Some("4DE1"));
        assert_eq!(field(1, "ps"), Some("SDR NEWS"));
        assert_eq!(field(1, "prog_type"), Some("Information"));
        assert_eq!(field(1, "radiotext"), None);
        // The first visit ends with its text, the second 3 s on.
        let ended: Vec<f64> = messages.iter().map(|m| m.start.as_secs_f64()).collect();
        assert!(ended[0] < 3.0 && ended[1] - ended[0] > 2.9, "{ended:?}");
    }

    #[test]
    fn a_feed_that_waits_leaves_nothing_out() {
        let (mut feed, inlet) = channel(1, Frequencies::default());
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

    /// Ships heard at 162 MHz, through the bridge to the AIS-catcher
    /// installed (`testdata/ais162.cu8`).
    #[test]
    #[ignore = "needs AIS-catcher installed"]
    fn live_ais_catcher_reads_ships_heard_on_the_air() {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../testdata/ais162.cu8");
        let bytes = std::fs::read(path).unwrap();
        let mut samples = vec![Iq::new(0.0, 0.0); bytes.len() / 2];
        sdr_core::file::SampleFormat::Cu8.decode(&bytes, &mut samples);
        // AIS-catcher decodes whole blocks of 1.4 s: silence after it
        // fills one.
        samples.resize(samples.len() + 36 * 100_000, Iq::new(0.0, 0.0));
        let info = band(162e6);
        let (mut feed, inlet) = channel(samples.len() / (16 * 1024) + 1, Frequencies::default());
        for (at, piece) in samples.chunks(16 * 1024).enumerate() {
            let first = (at * 16 * 1024) as u64;
            assert!(feed.hand(piece, first, &info, 433.92e6));
        }
        drop(feed);
        let (told, updates) = mpsc::channel();
        run(inlet, spawn_decoders(false), move |update| {
            let _ = told.send(update);
        });
        let updates: Vec<DecoderUpdate> = updates.try_iter().collect();
        let messages = messages(&updates);
        let ids: Vec<&str> = messages
            .iter()
            .map(|message| message.device.id.as_deref().unwrap())
            .collect();
        assert_eq!(
            ids,
            ["240544000", "428009088", "312678000", "428043000"],
            "{updates:?}"
        );
        let ilan = messages[3];
        assert_eq!(ilan.device.model, "AIS");
        let name = ilan.fields.iter().find(|(name, _)| name == "shipname");
        assert_eq!(name.map(|(_, name)| name.as_str()), Some("ILAN I"));
        assert!(messages.iter().all(|message| !message.placed));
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
        let (mut feed, inlet) = channel(samples.len() / (16 * 1024) + 1, Frequencies::default());
        for (at, piece) in samples.chunks(16 * 1024).enumerate() {
            let first = (at * 16 * 1024) as u64;
            assert!(feed.hand(piece, first, &info, 433.92e6));
        }
        drop(feed);
        let (told, updates) = mpsc::channel();
        run(inlet, spawn_decoders(true), move |update| {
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
        let (mut feed, inlet) = channel(reads, Frequencies::default());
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
        run(inlet, fake("cat > /dev/null", started_tx), |_| {});
        let per_sample = started.elapsed().as_secs_f64() / first as f64;
        println!(
            "bridge: {:.1} ns/sample = {:.1}% of a core at 2.4 MS/s",
            per_sample * 1e9,
            per_sample * 2.4e6 * 100.0
        );
    }

    #[test]
    fn a_bridge_behind_tells_each_whole_second_left_out() {
        let (feed, inlet) = channel(4, Frequencies::default());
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
        run(inlet, fake("cat > /dev/null", started), move |update| {
            let _ = told.send(update);
        });
        let behind: Vec<DecoderUpdate> = updates
            .try_iter()
            .filter(|update| matches!(update, DecoderUpdate::Behind { .. }))
            .collect();
        assert_eq!(behind, [DecoderUpdate::Behind { lost_s: 1 }]);
    }
}
