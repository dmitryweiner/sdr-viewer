//! Command line: which source to open and how.

use std::fs::File;
use std::io::BufReader;
use std::path::{Path, PathBuf};

use clap::Parser;
use sdr_core::file::{FileSource, SampleFormat};
use sdr_core::generator::{Generator, GeneratorConfig};
use sdr_core::pace::{Paced, SystemClock};
use sdr_core::units::parse_hz;
use sdr_core::{Source, SourceInfo, System};
use sdr_decode::bridge::Frequencies;
use sdr_rtl::{RtlConfig, RtlSource};
use sdr_tui::Screen;

use crate::platform::no_receiver;

#[derive(Debug, Parser)]
#[command(version, about)]
pub struct Args {
    /// An IQ recording to play (.cu8, .cs8, .cs16, .cf32; .raw and .bin are
    /// read as cu8). Without one the first RTL-SDR is opened.
    pub file: Option<PathBuf>,

    /// Sample rate, e.g. 2.4M or 2048k.
    #[arg(long, value_parser = parse_hz_arg, default_value = "2.4M")]
    pub rate: f64,

    /// Centre frequency, e.g. 433.92M.
    #[arg(long, value_parser = parse_hz_arg, default_value = "433.92M")]
    pub center: f64,

    /// Sample format of the file when its extension does not say it.
    #[arg(long, value_parser = parse_format_arg)]
    pub format: Option<SampleFormat>,

    /// Start the recording over when it ends.
    #[arg(long = "loop")]
    pub looping: bool,

    /// Receive from the first RTL-SDR: what runs without a recording or
    /// --demo anyway; beside --mesh it is to be asked for.
    #[arg(long, conflicts_with_all = ["file", "format", "looping"])]
    pub rtlsdr: bool,

    /// Run the built-in signal generator, no receiver: made-up signals,
    /// an aircraft, stations and a pager among them, to try the app on.
    #[arg(long, conflicts_with_all = ["file", "format", "looping", "rtlsdr"])]
    pub demo: bool,

    /// The receiver's tuner gain in dB, set to the tuner's nearest step;
    /// automatic without it.
    #[arg(long, conflicts_with_all = ["file", "demo"])]
    pub gain: Option<f32>,

    /// By how many millionths the receiver's crystal is fast, or slow with
    /// a minus: a cheap one's may be 100 off, and a signal of 446 MHz is
    /// then seen 45 kHz too low. What `rtl_test -p` tells in some minutes
    /// as "cumulative PPM"; or the true frequency of a station less the one
    /// it is seen at, over the true one, times a million.
    #[arg(
        long,
        value_name = "PPM",
        value_parser = parse_ppm_arg,
        default_value = "0",
        hide_default_value = true,
        allow_negative_numbers = true,
        conflicts_with_all = ["file", "demo"]
    )]
    pub ppm: f64,

    /// Sweep this range from the start, on the panorama (screen 7): the
    /// receiver goes over it a piece at a time, again and again, and the
    /// detector waits. With a receiver or --demo; a recording cannot
    /// be retuned.
    #[arg(long, value_name = "LOW-HIGH", value_parser = parse_range_arg, conflicts_with = "file")]
    pub sweep: Option<(f64, f64)>,

    /// Do not open the interface: analyse the start of the stream as fast
    /// as it reads and print the spectrum screen as text, COLSxROWS.
    #[arg(long, value_name = "COLSxROWS", value_parser = parse_size_arg)]
    pub snapshot: Option<(u16, u16)>,

    /// The screen a snapshot prints, by its digit: 1 the spectrum, 2 the
    /// channel strip, 3 the periodicity of the channel that repeats most
    /// surely, 4 the density, 6 the Meshtastic pulse (with --mesh), 7 the
    /// panorama (of --sweep, or of the band around --center), 8 what
    /// the decoders read (rtl_433, ADS-B at --center 1090M).
    #[arg(long, value_name = "DIGIT", default_value = "1", requires = "snapshot", value_parser = parse_screen_arg)]
    pub screen: Screen,

    /// Seconds of the stream a snapshot looks at.
    #[arg(long, default_value_t = 5.0)]
    pub secs: f64,

    /// Keep the detected events in this SQLite file, and the mesh's
    /// packets. With a receiver and with --mesh they are kept anyway, in
    /// sdr-viewer/events.db under $XDG_DATA_HOME or ~/.local/share
    /// (Windows: %LOCALAPPDATA%); a recording or the generator is kept
    /// only when this names a file.
    #[arg(long, value_name = "FILE", conflicts_with = "snapshot")]
    pub db: Option<PathBuf>,

    /// Keep no events and no packets, not even with a receiver or --mesh.
    #[arg(long, conflicts_with = "db")]
    pub no_db: bool,

    /// The channels of the channel strip: a TOML file read at the start,
    /// to which the channels made for new signals are added. With
    /// a receiver it is sdr-viewer/channels.toml under $XDG_CONFIG_HOME or
    /// ~/.config (Windows: %APPDATA%) anyway; a recording or the generator
    /// has a file only when this names one. A snapshot reads it and adds
    /// nothing.
    #[arg(long, value_name = "FILE")]
    pub channels: Option<PathBuf>,

    /// Read and write no channels file, not even with a receiver.
    #[arg(long, conflicts_with = "channels")]
    pub no_channels: bool,

    /// The alerts' rules: a TOML file read at the start, made with an
    /// example if it is not there. With a receiver it is
    /// sdr-viewer/alerts.toml under $XDG_CONFIG_HOME or ~/.config
    /// (Windows: %APPDATA%) anyway; a recording or the generator has rules
    /// only when this names a file. A snapshot reads it and makes nothing.
    #[arg(long, value_name = "FILE")]
    pub alerts: Option<PathBuf>,

    /// Read no alerts file, not even with a receiver.
    #[arg(long, conflicts_with = "alerts")]
    pub no_alerts: bool,

    /// Seconds of samples held in memory, so that an event's samples can
    /// be saved after it was seen: 2 bytes a sample, 144 MB for 30 s at
    /// 2.4 MS/s. 0 holds none.
    #[arg(long, value_name = "SECS", default_value_t = 30.0, value_parser = parse_buffer_arg)]
    pub iq_buffer: f64,

    /// Where the log's `r` saves an event's samples, as a SigMF pair of
    /// files. Without it: sdr-viewer/iq under $XDG_DATA_HOME or
    /// ~/.local/share (Windows: %LOCALAPPDATA%).
    #[arg(long, value_name = "DIR")]
    pub iq_dir: Option<PathBuf>,

    /// Listen to meshtasticd's API (port 4403) too: on this machine, or
    /// at --mesh=HOST[:PORT]. Without a recording or --rtlsdr there is no
    /// receiver at all, only the mesh.
    #[arg(
        long,
        value_name = "HOST[:PORT]",
        num_args = 0..=1,
        require_equals = true,
        default_missing_value = "localhost"
    )]
    pub mesh: Option<String>,

    /// Where gpsd is: this machine's by default. While the GPS has a fix
    /// the status line tells it, and the Meshtastic card and the
    /// decoders' screen the distances from it; without gpsd or a fix the
    /// app goes on as it is. A snapshot asks it only when given --gps,
    /// and waits up to 3 s for its fix.
    #[arg(long, value_name = "HOST[:PORT]", conflicts_with = "no_gps")]
    pub gps: Option<String>,

    /// Ask no gpsd.
    #[arg(long)]
    pub no_gps: bool,

    /// Run no rtl_433: without it, rtl_433 (when installed) decodes a
    /// 250 kHz window of the band received, for the decoders' screen.
    /// ADS-B is decoded anyway, tuned to 1090 MHz.
    #[arg(long)]
    pub no_rtl433: bool,

    /// The pager's channel: while the band holds it, multimon-ng (when
    /// installed) decodes POCSAG there. A network's channel is local: the
    /// panorama (screen 7) shows what comes and goes.
    #[arg(long, value_name = "FREQ", value_parser = parse_hz_arg, default_value = "166.35M")]
    pub pocsag: f64,

    /// The APRS channel: while the band holds it, direwolf (when
    /// installed) decodes APRS there. 144.8M in Europe, Africa and the
    /// Middle East; 144.39M in North America.
    #[arg(long, value_name = "FREQ", value_parser = parse_hz_arg, default_value = "144.8M")]
    pub aprs: f64,

    /// The radiosonde's channel: while the band holds it, rs41mod (when
    /// installed) decodes an RS41 there. Each weather station's sondes
    /// have a frequency of their own in 400.15–406 MHz.
    #[arg(long, value_name = "FREQ", value_parser = parse_hz_arg, default_value = "405.3M")]
    pub sonde: f64,

    /// Where rtl_433's window is while the band holds it, until d moves
    /// it; elsewhere in the band's middle. 433.92M in Europe; 315M or
    /// 915M for North America's sensors.
    #[arg(
        long,
        value_name = "FREQ",
        value_parser = parse_hz_arg,
        default_value = "433.92M",
        conflicts_with = "no_rtl433"
    )]
    pub rtl433: f64,
}

/// Where the decoders of one channel hear, and rtl_433's window.
pub fn frequencies(args: &Args) -> Frequencies {
    Frequencies {
        aprs_hz: args.aprs,
        pager_hz: args.pocsag,
        sonde_hz: args.sonde,
        window_hz: args.rtl433,
    }
}

/// Where gpsd is asked, if anywhere: for a snapshot only when named.
pub fn gps_addr(args: &Args) -> Option<String> {
    if args.no_gps || (args.snapshot.is_some() && args.gps.is_none()) {
        return None;
    }
    Some(sdr_gps::client::with_port(
        args.gps.as_deref().unwrap_or("localhost"),
    ))
}

/// Where the samples come from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Origin {
    Receiver,
    Recording,
    Generator,
}

/// What the arguments ask for: the receiver when they say nothing; no
/// source at all for the mesh alone.
pub fn origin(args: &Args) -> Option<Origin> {
    if args.file.is_some() {
        Some(Origin::Recording)
    } else if args.demo {
        Some(Origin::Generator)
    } else if args.rtlsdr || args.mesh.is_none() {
        Some(Origin::Receiver)
    } else {
        None
    }
}

/// Whether the samples are of the air, now: what is heard is kept.
pub fn receives(args: &Args) -> bool {
    origin(args) == Some(Origin::Receiver)
}

/// Whether there is to be a source of samples: not for the mesh alone.
pub fn wants_source(args: &Args) -> bool {
    origin(args).is_some()
}

/// The longest --iq-buffer: 10 minutes are 2.9 GB at 2.4 MS/s.
const MAX_IQ_BUFFER_S: f64 = 600.0;

/// Where the events go, if anywhere; `env` looks up an environment
/// variable.
pub fn db_path(args: &Args, env: impl Fn(&str) -> Option<String>) -> Option<PathBuf> {
    if args.no_db || args.snapshot.is_some() {
        return None;
    }
    if args.db.is_some() || !receives(args) {
        return args.db.clone();
    }
    Some(data_dir(env)?.join("events.db"))
}

/// Where the mesh's packets go, if anywhere: the file of the events.
pub fn mesh_db_path(args: &Args, env: impl Fn(&str) -> Option<String>) -> Option<PathBuf> {
    if args.mesh.is_none() || args.no_db || args.snapshot.is_some() {
        return None;
    }
    if args.db.is_some() {
        return args.db.clone();
    }
    Some(data_dir(env)?.join("events.db"))
}

/// The channels file, if there is to be one.
pub fn channels_path(args: &Args, env: impl Fn(&str) -> Option<String>) -> Option<PathBuf> {
    config_file(
        args,
        (&args.channels, args.no_channels),
        "channels.toml",
        env,
    )
}

/// The alerts file, if there is to be one.
pub fn alerts_path(args: &Args, env: impl Fn(&str) -> Option<String>) -> Option<PathBuf> {
    config_file(args, (&args.alerts, args.no_alerts), "alerts.toml", env)
}

/// A file of the user's that the app reads at the start: the one named,
/// or — for a receiver, outside a snapshot — `name` in the app's
/// directory of the user's config; none when told so.
fn config_file(
    args: &Args,
    (named, none): (&Option<PathBuf>, bool),
    name: &str,
    env: impl Fn(&str) -> Option<String>,
) -> Option<PathBuf> {
    if none {
        return None;
    }
    if named.is_some() || !receives(args) || args.snapshot.is_some() {
        return named.clone();
    }
    let set = |name: &str| {
        env(name)
            .filter(|value| !value.is_empty())
            .map(PathBuf::from)
    };
    // Windows' own is set there alone, and there a HOME is some tool's.
    let config = set("XDG_CONFIG_HOME")
        .or_else(|| set("APPDATA"))
        .or_else(|| Some(set("HOME")?.join(".config")))?;
    Some(config.join("sdr-viewer").join(name))
}

/// Where saved samples go, if anywhere.
pub fn iq_dir(args: &Args, env: impl Fn(&str) -> Option<String>) -> Option<PathBuf> {
    args.iq_dir
        .clone()
        .or_else(|| Some(data_dir(env)?.join("iq")))
}

/// The app's own directory among the user's data.
fn data_dir(env: impl Fn(&str) -> Option<String>) -> Option<PathBuf> {
    let set = |name: &str| {
        env(name)
            .filter(|value| !value.is_empty())
            .map(PathBuf::from)
    };
    let data = set("XDG_DATA_HOME")
        .or_else(|| set("LOCALAPPDATA"))
        .or_else(|| Some(set("HOME")?.join(".local/share")))?;
    Some(data.join("sdr-viewer"))
}

fn parse_buffer_arg(text: &str) -> Result<f64, String> {
    let seconds = text.parse().ok();
    seconds
        .filter(|seconds| (0.0..=MAX_IQ_BUFFER_S).contains(seconds))
        .ok_or_else(|| format!("not a number of seconds from 0 to {MAX_IQ_BUFFER_S}: {text:?}"))
}

fn parse_size_arg(text: &str) -> Result<(u16, u16), String> {
    let size = text
        .split_once('x')
        .and_then(|(cols, rows)| Some((cols.parse().ok()?, rows.parse().ok()?)));
    size.ok_or_else(|| format!("not a size: {text:?} (try 160x45)"))
}

/// The screens a snapshot can fill.
fn parse_screen_arg(text: &str) -> Result<Screen, String> {
    match text {
        "1" => Ok(Screen::Spectrum),
        "2" => Ok(Screen::Channels),
        "3" => Ok(Screen::Periodicity),
        "4" => Ok(Screen::Density),
        "6" => Ok(Screen::Mesh),
        "7" => Ok(Screen::Panorama),
        "8" => Ok(Screen::Decoders),
        _ => Err(format!(
            "no snapshot of screen {text:?}: 1 (spectrum), 2 (channels), 3 (periodicity), 4 (density), 6 (mesh), 7 (panorama) or 8 (decoders)"
        )),
    }
}

fn parse_hz_arg(text: &str) -> Result<f64, String> {
    parse_hz(text).ok_or_else(|| format!("not a frequency: {text:?} (try 433.92M or 2400k)"))
}

/// The most a crystal is taken to be off: no receiver's is, but a
/// frequency typed there by mistake is far more.
const MAX_PPM: f64 = 1000.0;

fn parse_ppm_arg(text: &str) -> Result<f64, String> {
    let ppm = text.parse().ok();
    ppm.filter(|ppm| (-MAX_PPM..=MAX_PPM).contains(ppm))
        .ok_or_else(|| format!("not a number from -{MAX_PPM} to {MAX_PPM}: {text:?}"))
}

/// "430M-440M": the lowest and the highest frequency of a range.
fn parse_range_arg(text: &str) -> Result<(f64, f64), String> {
    let wrong = || format!("not a range: {text:?} (try 430M-440M)");
    let (low, high) = text.split_once('-').ok_or_else(wrong)?;
    match (parse_hz(low), parse_hz(high)) {
        (Some(low), Some(high)) if low < high => Ok((low, high)),
        _ => Err(wrong()),
    }
}

fn parse_format_arg(text: &str) -> Result<SampleFormat, String> {
    SampleFormat::from_name(text).ok_or_else(|| {
        let names: Vec<_> = SampleFormat::ALL.iter().map(|f| f.name()).collect();
        format!("unknown format {text:?}; one of {}", names.join(", "))
    })
}

/// Opens what the arguments ask for; `paced` holds it to real time.
pub fn open_source(args: &Args, paced: bool) -> Result<Box<dyn Source>, String> {
    let sample_rate = args.rate.round() as u32;
    if sample_rate == 0 {
        return Err("the sample rate must be above zero".into());
    }
    if receives(args) {
        let config = RtlConfig {
            sample_rate,
            center_hz: args.center,
            gain_db: args.gain,
            ppm: args.ppm,
        };
        // The hardware paces itself.
        return match RtlSource::open(&config) {
            Ok(source) => Ok(Box::new(source)),
            Err(err) => Err(no_receiver(System::here(), &err)),
        };
    }
    let source: Box<dyn Source> = match &args.file {
        None => {
            let mut generator = Generator::new(GeneratorConfig {
                sample_rate,
                ..GeneratorConfig::demo()
            });
            generator.tune(args.center).map_err(|err| err.to_string())?;
            Box::new(generator)
        }
        Some(path) => Box::new(open_file(path, args, sample_rate)?),
    };
    if paced {
        Ok(Box::new(Paced::new(source, SystemClock::new())))
    } else {
        Ok(source)
    }
}

fn open_file(
    path: &Path,
    args: &Args,
    sample_rate: u32,
) -> Result<FileSource<BufReader<File>>, String> {
    let format = args
        .format
        .or_else(|| SampleFormat::from_path(path))
        .ok_or_else(|| {
            format!(
                "{}: unknown sample format; name it with --format",
                path.display()
            )
        })?;
    let file = File::open(path).map_err(|err| format!("{}: {err}", path.display()))?;
    let name = path.file_name().map_or_else(
        || path.display().to_string(),
        |n| n.to_string_lossy().into(),
    );
    let info = SourceInfo {
        sample_rate,
        center_hz: args.center,
        description: name,
    };
    Ok(FileSource::new(
        BufReader::new(file),
        format,
        info,
        args.looping,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use sdr_core::Iq;

    fn args(list: &[&str]) -> Args {
        Args::try_parse_from(std::iter::once("sdr-viewer").chain(list.iter().copied())).unwrap()
    }

    /// A scratch file of its own per test, removed when dropped.
    struct TempFile(PathBuf);

    impl TempFile {
        fn new(name: &str, bytes: &[u8]) -> Self {
            let dir = std::env::temp_dir().join(format!("sdr-viewer-test-{}", std::process::id()));
            std::fs::create_dir_all(&dir).unwrap();
            let path = dir.join(name);
            std::fs::write(&path, bytes).unwrap();
            TempFile(path)
        }
    }

    impl Drop for TempFile {
        fn drop(&mut self) {
            let _ = std::fs::remove_file(&self.0);
        }
    }

    fn env<'a>(vars: &'a [(&str, &str)]) -> impl Fn(&str) -> Option<String> + 'a {
        |name| {
            let found = vars.iter().find(|(key, _)| *key == name);
            found.map(|(_, value)| (*value).to_string())
        }
    }

    #[test]
    fn a_sweep_is_a_range_of_two_frequencies_and_not_of_a_recording() {
        assert_eq!(args(&["--sweep", "430M-440M"]).sweep, Some((430e6, 440e6)));
        assert_eq!(args(&["--sweep", "24M-1.766G"]).sweep, Some((24e6, 1766e6)));
        for wrong in ["440M-430M", "430M", "a-b"] {
            assert!(Args::try_parse_from(["sdr-viewer", "--sweep", wrong]).is_err());
        }
        let recording = Args::try_parse_from(["sdr-viewer", "x.cu8", "--sweep", "430M-440M"]);
        assert!(recording.is_err());
        let snapshot = ["--snapshot", "80x24", "--screen", "7"];
        assert_eq!(args(&snapshot).screen, Screen::Panorama);
    }

    #[test]
    fn events_of_the_receiver_go_to_the_user_s_data_directory() {
        let home = [("HOME", "/home/dmw")];
        assert_eq!(
            db_path(&args(&["--rtlsdr"]), env(&home)),
            Some("/home/dmw/.local/share/sdr-viewer/events.db".into())
        );
        let xdg = [("HOME", "/home/dmw"), ("XDG_DATA_HOME", "/data")];
        assert_eq!(
            db_path(&args(&["--rtlsdr"]), env(&xdg)),
            Some("/data/sdr-viewer/events.db".into())
        );
        let empty = [("HOME", "/home/dmw"), ("XDG_DATA_HOME", "")];
        assert_eq!(
            db_path(&args(&["--rtlsdr"]), env(&empty)),
            Some("/home/dmw/.local/share/sdr-viewer/events.db".into())
        );
        assert_eq!(db_path(&args(&["--rtlsdr"]), env(&[])), None);
    }

    #[test]
    fn on_windows_the_files_are_where_it_keeps_a_users() {
        let windows = [
            ("APPDATA", "C:/Users/u/Roaming"),
            ("LOCALAPPDATA", "C:/Users/u/Local"),
            // Git Bash sets one.
            ("HOME", "/c/Users/u"),
        ];
        let live = args(&["--rtlsdr"]);
        let local = |name: &str| Some(format!("C:/Users/u/Local/sdr-viewer/{name}").into());
        let roaming = |name: &str| Some(format!("C:/Users/u/Roaming/sdr-viewer/{name}").into());
        assert_eq!(db_path(&live, env(&windows)), local("events.db"));
        assert_eq!(iq_dir(&live, env(&windows)), local("iq"));
        assert_eq!(
            channels_path(&live, env(&windows)),
            roaming("channels.toml")
        );
        assert_eq!(alerts_path(&live, env(&windows)), roaming("alerts.toml"));
    }

    #[test]
    fn a_recording_or_the_generator_is_kept_only_when_asked() {
        let home = [("HOME", "/home/dmw")];
        assert_eq!(db_path(&args(&["--demo"]), env(&home)), None);
        assert_eq!(db_path(&args(&["capture.cu8"]), env(&home)), None);
        assert_eq!(
            db_path(&args(&["capture.cu8", "--db", "x.db"]), env(&home)),
            Some("x.db".into())
        );
        assert_eq!(
            db_path(&args(&["--rtlsdr", "--db", "x.db"]), env(&home)),
            Some("x.db".into())
        );
    }

    #[test]
    fn the_channels_file_is_the_users_config_for_a_receiver_or_the_one_named() {
        let home = [("HOME", "/home/u")];
        let path = |list: &[&str]| channels_path(&args(list), env(&home));
        assert_eq!(path(&["--demo"]), None);
        assert_eq!(path(&[]), path(&["--rtlsdr"]));
        assert_eq!(path(&["x.cu8"]), None);
        assert_eq!(
            path(&["--rtlsdr"]),
            Some("/home/u/.config/sdr-viewer/channels.toml".into())
        );
        let xdg = [("HOME", "/home/u"), ("XDG_CONFIG_HOME", "/cfg")];
        assert_eq!(
            channels_path(&args(&["--rtlsdr"]), env(&xdg)),
            Some("/cfg/sdr-viewer/channels.toml".into())
        );
        assert_eq!(
            path(&["--rtlsdr", "--channels", "c.toml"]),
            Some("c.toml".into())
        );
        assert_eq!(
            path(&["x.cu8", "--channels", "c.toml"]),
            Some("c.toml".into())
        );
        assert_eq!(path(&["--rtlsdr", "--no-channels"]), None);
        // A snapshot reads only a file it is given.
        assert_eq!(path(&["--rtlsdr", "--snapshot", "80x24"]), None);
        let named = ["--snapshot", "80x24", "--channels", "c.toml"];
        assert_eq!(path(&named), Some("c.toml".into()));
        assert_eq!(channels_path(&args(&["--rtlsdr"]), env(&[])), None);
    }

    #[test]
    fn the_alerts_file_is_the_users_config_for_a_receiver_or_the_one_named() {
        let home = [("HOME", "/home/u")];
        let path = |list: &[&str]| alerts_path(&args(list), env(&home));
        assert_eq!(path(&["--demo"]), None);
        assert_eq!(path(&[]), path(&["--rtlsdr"]));
        assert_eq!(path(&["x.cu8"]), None);
        assert_eq!(
            path(&["--rtlsdr"]),
            Some("/home/u/.config/sdr-viewer/alerts.toml".into())
        );
        let xdg = [("HOME", "/home/u"), ("XDG_CONFIG_HOME", "/cfg")];
        assert_eq!(
            alerts_path(&args(&["--rtlsdr"]), env(&xdg)),
            Some("/cfg/sdr-viewer/alerts.toml".into())
        );
        assert_eq!(
            path(&["x.cu8", "--alerts", "a.toml"]),
            Some("a.toml".into())
        );
        assert_eq!(path(&["--rtlsdr", "--no-alerts"]), None);
        // The channels file is another matter.
        assert_eq!(path(&["--rtlsdr", "--no-channels"]), path(&["--rtlsdr"]));
        assert_eq!(path(&["--rtlsdr", "--snapshot", "80x24"]), None);
        let named = ["--snapshot", "80x24", "--alerts", "a.toml"];
        assert_eq!(path(&named), Some("a.toml".into()));
    }

    #[test]
    fn the_mesh_is_kept_in_the_users_database_unless_told_otherwise() {
        let home = [("HOME", "/home/dmw")];
        let path = |list: &[&str]| mesh_db_path(&args(list), env(&home));
        let users = Some("/home/dmw/.local/share/sdr-viewer/events.db".into());
        assert_eq!(path(&["--mesh"]), users);
        assert_eq!(path(&["--mesh=192.168.1.246"]), users);
        // Beside a recording too: the packets are of the air, the
        // recording's events are not kept.
        assert_eq!(path(&["--mesh", "capture.cu8"]), users);
        assert_eq!(db_path(&args(&["--mesh", "capture.cu8"]), env(&home)), None);
        assert_eq!(path(&["--mesh", "--db", "x.db"]), Some("x.db".into()));
        assert_eq!(path(&["--mesh", "--no-db"]), None);
        assert_eq!(path(&["--rtlsdr"]), None);
        assert_eq!(
            path(&["--mesh", "--snapshot", "80x24", "--screen", "6"]),
            None
        );
        assert_eq!(mesh_db_path(&args(&["--mesh"]), env(&[])), None);
    }

    #[test]
    fn no_db_and_snapshots_keep_nothing() {
        let home = [("HOME", "/home/dmw")];
        assert_eq!(db_path(&args(&["--rtlsdr", "--no-db"]), env(&home)), None);
        let snapshot = args(&["--rtlsdr", "--snapshot", "160x45"]);
        assert_eq!(db_path(&snapshot, env(&home)), None);
        let parse = |list: &[&str]| {
            Args::try_parse_from(std::iter::once("sdr-viewer").chain(list.iter().copied()))
        };
        assert!(parse(&["--db", "x.db", "--no-db"]).is_err());
        assert!(parse(&["--db", "x.db", "--snapshot", "160x45"]).is_err());
    }

    #[test]
    fn samples_are_saved_beside_the_events_or_where_asked() {
        let home = [("HOME", "/home/dmw")];
        assert_eq!(
            iq_dir(&args(&[]), env(&home)),
            Some("/home/dmw/.local/share/sdr-viewer/iq".into())
        );
        let xdg = [("HOME", "/home/dmw"), ("XDG_DATA_HOME", "/data")];
        assert_eq!(
            iq_dir(&args(&["--rtlsdr"]), env(&xdg)),
            Some("/data/sdr-viewer/iq".into())
        );
        assert_eq!(
            iq_dir(&args(&["--iq-dir", "cuts"]), env(&home)),
            Some("cuts".into())
        );
        assert_eq!(iq_dir(&args(&[]), env(&[])), None);
    }

    #[test]
    fn the_iq_buffer_is_thirty_seconds_unless_told() {
        assert_eq!(args(&[]).iq_buffer, 30.0);
        assert_eq!(args(&["--iq-buffer", "0"]).iq_buffer, 0.0);
        assert_eq!(args(&["--iq-buffer", "2.5"]).iq_buffer, 2.5);
        let parse = |list: &[&str]| {
            Args::try_parse_from(std::iter::once("sdr-viewer").chain(list.iter().copied()))
        };
        assert!(parse(&["--iq-buffer", "-1"]).is_err());
        assert!(parse(&["--iq-buffer", "601"]).is_err());
        assert!(parse(&["--iq-buffer", "nan"]).is_err());
        assert!(parse(&["--iq-buffer", "long"]).is_err());
    }

    #[test]
    fn without_arguments_the_receiver_is_opened_as_with_rtlsdr() {
        let from = |list: &[&str]| origin(&args(list));
        assert_eq!(from(&[]), Some(Origin::Receiver));
        assert_eq!(from(&["--rtlsdr"]), Some(Origin::Receiver));
        assert_eq!(
            from(&["--center", "100M", "--gain", "1"]),
            Some(Origin::Receiver)
        );
        assert_eq!(from(&["--demo"]), Some(Origin::Generator));
        assert_eq!(from(&["x.cu8"]), Some(Origin::Recording));
        // The mesh alone opens none.
        assert_eq!(from(&["--mesh"]), None);
        assert_eq!(from(&["--mesh", "--rtlsdr"]), Some(Origin::Receiver));
        assert_eq!(from(&["--mesh", "--demo"]), Some(Origin::Generator));
        assert_eq!(from(&["--mesh", "x.cu8"]), Some(Origin::Recording));
        // Its events are kept like those of --rtlsdr.
        let home = [("HOME", "/home/dmw")];
        assert_eq!(
            db_path(&args(&[]), env(&home)),
            db_path(&args(&["--rtlsdr"]), env(&home))
        );
        let refused = |list: &[&str]| {
            Args::try_parse_from(std::iter::once("sdr-viewer").chain(list.iter().copied())).is_err()
        };
        assert!(refused(&["--demo", "x.cu8"]));
        assert!(refused(&["--demo", "--rtlsdr"]));
        assert!(refused(&["--demo", "--gain", "30"]));
        assert!(refused(&["x.cu8", "--gain", "30"]));
        assert!(refused(&["--demo", "--ppm", "100"]));
        assert!(refused(&["x.cu8", "--ppm", "100"]));
    }

    #[test]
    fn the_demo_runs_the_generator_with_the_defaults() {
        let source = open_source(&args(&["--demo"]), true).unwrap();
        let info = source.info();
        assert_eq!(info.description, "generator");
        assert_eq!(info.sample_rate, 2_400_000);
        assert_eq!(info.center_hz, 433_920_000.0);
    }

    #[test]
    fn rate_and_centre_accept_suffixes() {
        let source = open_source(
            &args(&["--demo", "--rate", "1M", "--center", "144.8M"]),
            true,
        )
        .unwrap();
        assert_eq!(source.info().sample_rate, 1_000_000);
        assert_eq!(source.info().center_hz, 144_800_000.0);
    }

    #[test]
    fn gpsd_is_this_machine_s_unless_told_otherwise_and_a_snapshot_s_when_named() {
        let addr = |list: &[&str]| gps_addr(&args(list));
        assert_eq!(addr(&[]).as_deref(), Some("localhost:2947"));
        assert_eq!(addr(&["--mesh"]).as_deref(), Some("localhost:2947"));
        assert_eq!(
            addr(&["--gps", "192.168.1.246"]).as_deref(),
            Some("192.168.1.246:2947")
        );
        assert_eq!(addr(&["--gps", "gps:2948"]).as_deref(), Some("gps:2948"));
        assert_eq!(addr(&["--no-gps"]), None);
        assert_eq!(addr(&["--snapshot", "80x24"]), None);
        assert_eq!(
            addr(&["--snapshot", "80x24", "--gps", "localhost"]).as_deref(),
            Some("localhost:2947")
        );
        let parse = |list: &[&str]| {
            Args::try_parse_from(std::iter::once("sdr-viewer").chain(list.iter().copied()))
        };
        assert!(parse(&["--gps", "gps", "--no-gps"]).is_err());
    }

    #[test]
    fn the_mesh_alone_wants_no_source() {
        assert_eq!(args(&["--mesh"]).mesh.as_deref(), Some("localhost"));
        assert!(!wants_source(&args(&["--mesh"])));
        // The address takes an equals sign: a file after --mesh is a file.
        let both = args(&["--mesh", "capture.cu8"]);
        assert_eq!(both.mesh.as_deref(), Some("localhost"));
        assert!(wants_source(&both));
        let remote = args(&["--mesh=192.168.1.246", "--rtlsdr"]);
        assert_eq!(remote.mesh.as_deref(), Some("192.168.1.246"));
        assert!(wants_source(&remote));
        assert!(wants_source(&args(&[])));
        let pulse = args(&["--mesh", "--snapshot", "80x24", "--screen", "6"]);
        assert_eq!(pulse.screen, Screen::Mesh);
    }

    #[test]
    fn bad_values_are_refused_by_the_parser() {
        let parse = |list: &[&str]| {
            Args::try_parse_from(std::iter::once("sdr-viewer").chain(list.iter().copied()))
        };
        assert!(parse(&["--rate", "fast"]).is_err());
        assert!(parse(&["--format", "wav"]).is_err());
        assert!(parse(&["--snapshot", "big"]).is_err());
        assert!(parse(&["--screen", "3"]).is_err());
        assert!(parse(&["--snapshot", "80x24", "--screen", "5"]).is_err());
        let period = args(&["--snapshot", "80x24", "--screen", "3"]);
        assert_eq!(period.screen, Screen::Periodicity);
        assert!(parse(&["--channels", "x.toml", "--no-channels"]).is_err());
        assert!(parse(&["--alerts", "x.toml", "--no-alerts"]).is_err());
        assert_eq!(args(&[]).screen, Screen::Spectrum);
        let density = args(&["--snapshot", "80x24", "--screen", "4"]);
        assert_eq!(density.screen, Screen::Density);
        let decoders = args(&["--snapshot", "80x24", "--screen", "8", "--no-rtl433"]);
        assert_eq!(decoders.screen, Screen::Decoders);
        assert!(decoders.no_rtl433);
        assert_eq!(decoders.pocsag, 166.35e6);
        assert_eq!(args(&["--pocsag", "153.275M"]).pocsag, 153.275e6);
        assert!(parse(&["--pocsag", "x"]).is_err());
        assert_eq!(frequencies(&args(&[])), Frequencies::default());
        let american = args(&["--aprs", "144.39M", "--rtl433", "315M"]);
        let named = frequencies(&american);
        assert_eq!(args(&["--sonde", "402.7M"]).sonde, 402.7e6);
        assert_eq!((named.aprs_hz, named.window_hz), (144.39e6, 315e6));
        assert!(parse(&["--rtl433", "315M", "--no-rtl433"]).is_err());
        assert!(parse(&["--rtlsdr", "x.cu8"]).is_err());
        assert!(parse(&["--gain", "loud"]).is_err());
        assert_eq!(args(&[]).ppm, 0.0);
        assert_eq!(args(&["--ppm", "101.5"]).ppm, 101.5);
        assert_eq!(args(&["--ppm", "-30"]).ppm, -30.0);
        for wrong in ["fast", "1001", "-1001", "NaN"] {
            assert!(parse(&["--ppm", wrong]).is_err(), "{wrong}");
        }
        assert_eq!(args(&["--rtlsdr", "--gain", "29.7"]).gain, Some(29.7));
        assert_eq!(args(&["--snapshot", "160x45"]).snapshot, Some((160, 45)));
        assert!(open_source(&args(&["--rate", "0"]), true).is_err());
    }

    #[test]
    fn a_file_is_read_in_the_format_of_its_extension() {
        let file = TempFile::new("capture.cs8", &[64, 0, 0, 64]);
        let path = file.0.to_str().unwrap();
        let mut source = open_source(&args(&[path, "--rate", "1k"]), true).unwrap();
        assert_eq!(source.info().description, "capture.cs8");
        let mut buf = [Iq::new(0.0, 0.0); 4];
        assert_eq!(source.read(&mut buf).unwrap(), 2);
        assert_eq!(buf[..2], [Iq::new(0.5, 0.0), Iq::new(0.0, 0.5)]);
    }

    #[test]
    fn format_overrides_the_extension_and_is_required_without_one() {
        let file = TempFile::new("capture.dat", &[64, 0]);
        let path = file.0.to_str().unwrap();
        let err = open_source(&args(&[path]), true).err().unwrap();
        assert!(err.contains("--format"), "{err}");
        assert!(open_source(&args(&[path, "--format", "cs8"]), true).is_ok());
    }

    #[test]
    fn a_missing_file_names_itself_in_the_error() {
        let err = open_source(&args(&["/nonexistent/x.cu8"]), true)
            .err()
            .unwrap();
        assert!(err.contains("/nonexistent/x.cu8"), "{err}");
    }
}
