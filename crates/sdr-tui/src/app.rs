//! Interface state and what the keys do to it; no drawing here.

use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use std::time::Duration;

use sdr_core::units::{format_exact, format_hz, parse_mhz};
use sdr_core::{GainChange, SourceInfo, SpectrumFrame};
use sdr_decode::bridge::{Decoder, DecoderUpdate, Frequencies, decoder_of};
use sdr_decode::listen::{Listen, Mode};
use sdr_decode::window;
use sdr_detect::alert::DEFAULT_MIN_ABOVE_DB;
use sdr_detect::channel::MIN_WIDTH_HZ;
use sdr_detect::{Alert, DensityMap, Event, Levels, Rule};
use sdr_gps::{GpsUpdate, clock};
use sdr_mesh::update::MeshUpdate;

use crate::alerts::AlertsView;
use crate::channels::ChannelsView;
use crate::decoders::{self, DecodersView};
use crate::fragment::{Fragment, Picture};
use crate::gps::{GpsView, format_span};
use crate::kind::{Answer, Question};
use crate::layout::latin;
use crate::log::LogView;
use crate::map::MapView;
use crate::mesh::{Link, MeshView};
use crate::panorama::{HIGHEST_HZ, LOWEST_HZ, PanoramaView, parse_range, step_range};
use crate::period::{DELAYS, USUAL};
use crate::spectrum::SpectrumView;
use crate::stops;

/// The screens of the plan (section 5), in the order of their digit keys.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Screen {
    Spectrum,
    Channels,
    Periodicity,
    Density,
    Log,
    Mesh,
    Panorama,
    Decoders,
}

impl Screen {
    pub const ALL: [Screen; 8] = [
        Screen::Spectrum,
        Screen::Channels,
        Screen::Periodicity,
        Screen::Density,
        Screen::Log,
        Screen::Mesh,
        Screen::Panorama,
        Screen::Decoders,
    ];

    /// The digit that opens it, 1-based.
    pub fn key(self) -> u8 {
        Screen::ALL
            .iter()
            .position(|&s| s == self)
            .map_or(0, |i| i as u8 + 1)
    }

    /// One word for the tab bar.
    pub fn tab(self) -> &'static str {
        match self {
            Screen::Spectrum => "Spectrum",
            Screen::Channels => "Channels",
            Screen::Periodicity => "Period",
            Screen::Density => "Density",
            Screen::Log => "Log",
            Screen::Mesh => "Mesh",
            Screen::Panorama => "Panorama",
            Screen::Decoders => "Decoders",
        }
    }

    pub fn title(self) -> &'static str {
        match self {
            Screen::Spectrum => "Spectrum and waterfall",
            Screen::Channels => "Channel strip",
            Screen::Periodicity => "Periodicity",
            Screen::Density => "Spectral density",
            Screen::Log => "Signal log",
            Screen::Mesh => "Meshtastic pulse",
            Screen::Panorama => "Panorama",
            Screen::Decoders => "Decoders",
        }
    }

    /// The user's question this screen answers (the plan's section 1).
    pub fn question(self) -> &'static str {
        match self {
            Screen::Spectrum => "What is on the air right now?",
            Screen::Channels | Screen::Log => "What happened while I wasn't looking?",
            Screen::Density | Screen::Panorama => "Which frequencies are busy at all?",
            Screen::Periodicity => "Does this signal repeat? With what period?",
            Screen::Mesh => "Is my mesh network alive?",
            Screen::Decoders => "What exactly is being sent?",
        }
    }
}

/// How the source thread is doing.
#[derive(Debug, Clone, PartialEq)]
pub enum SourceState {
    Running,
    /// A recording played to its end.
    Ended,
    Failed(String),
    /// No source in this run: only the mesh was asked for.
    Off,
}

#[derive(Debug, Clone, PartialEq)]
pub struct SourceStatus {
    /// Samples per second actually received.
    pub rate: f64,
    pub state: SourceState,
    /// The share of the latest samples that were at full scale, 0 to 1:
    /// the receiver is overloaded.
    pub clipped: f64,
    /// Samples lost since the start because nobody took them in time.
    pub lost: u64,
}

impl SourceStatus {
    /// A source in `state` with nothing clipped and nothing lost.
    pub fn new(state: SourceState, rate: f64) -> Self {
        SourceStatus {
            rate,
            state,
            clipped: 0.0,
            lost: 0,
        }
    }
}

/// What the interface asks of the source; the reader thread carries it out.
#[derive(Debug, Clone, PartialEq)]
pub enum Command {
    Tune(f64),
    Gain(GainChange),
    /// Save the samples of this event, while they are still held.
    SaveIq(Event),
    /// Make the picture of this event from its samples.
    Picture(Event),
    /// Send the density with every frame, or stop: it is a megabyte, and
    /// only its screen needs it.
    WatchDensity(bool),
    /// Forget the density gathered so far.
    ResetDensity,
    /// Forget the events that have ended: those not yet shown, and those
    /// in the database.
    EraseEvents,
    /// Forget what the mesh told, in the database: the nodes were erased.
    EraseMesh,
    /// Forget this decoder's messages, in the database: its devices were
    /// erased.
    EraseDecoded(Decoder),
    /// Hold the events going on against this rule too: one of the
    /// alerts file's, at the start, or one made with `!`.
    AddRule(Rule),
    /// Let go of the rules of this one's band: `!` again.
    RemoveRule(Rule),
    /// The rules of this one's band record as it does, or not: `R`.
    RecordRule(Rule),
    /// Sweep this range, lowest and highest hertz, again and again; or,
    /// with none, stop and listen where the receiver was before.
    Sweep(Option<(f64, f64)>),
    /// `rtl_433` hears the window around this frequency, while the band
    /// holds it.
    DecodeAt(f64),
    /// Listen to this channel, while the band holds it; with none, stop.
    Listen(Option<Listen>),
    /// Tell what these seconds of the channels' signals carry.
    Classify(Vec<Question>),
    /// The session's start was this many milliseconds off by the GPS's
    /// time: what is timed by the wall clock from now on — the store's,
    /// the novelty detector's, the saved samples' — is timed from it put
    /// right, and what the store kept of the session is moved.
    Clock(i64),
}

pub struct App {
    pub screen: Screen,
    pub help: bool,
    pub quit: bool,
    pub source: SourceInfo,
    pub status: SourceStatus,
    pub spectrum: SpectrumView,
    pub log: LogView,
    pub channels: ChannelsView,
    /// The Meshtastic pulse, `Link::Off` without `--mesh`.
    pub mesh: MeshView,
    /// What `rtl_433` decoded; `Link::Off` without it.
    pub decoders: DecodersView,
    /// Where we are, as `gpsd` told.
    pub gps: GpsView,
    /// The alerts the rules gave, for the status line.
    pub alerts: AlertsView,
    /// The range of delays chosen on the periodicity screen, of
    /// `period::DELAYS`; until one is, the range follows the channel.
    pub delays: Option<usize>,
    /// How often each frequency was at each level; comes only while its
    /// screen is open.
    pub density: Option<DensityMap>,
    /// The sweep's range and what it showed.
    pub panorama: PanoramaView,
    /// Asked of the source and not yet sent; the main loop drains it.
    pub commands: Vec<Command>,
    /// The frequency being typed after `f`.
    pub input: Option<String>,
    /// The last thing that went wrong, until the next key.
    pub notice: Option<String>,
    /// The last thing done that was asked for, until the next key.
    pub done: Option<String>,
    /// The event selected in the log and what there is of its picture.
    picture: Option<(Event, Picture)>,
    /// `X` (or `R` on the strip) was pressed once on this screen: the
    /// next one there does what was asked about.
    armed: Option<(Screen, char)>,
    /// What `l` listens to, while it does.
    listening: Option<Listening>,
    /// The band asked for, to put the cursor in once it is there.
    entering: Option<Entering>,
    /// How far this session's times were put right by the GPS's time,
    /// milliseconds, after its first fix: 0 when they were not.
    clock: Option<i64>,
    /// The region's frequencies of the decoders: where `[` and `]` on
    /// screen 8 tune to.
    frequencies: Frequencies,
}

/// The channel listened to: where the spectrum's cursor was put, or where
/// the receiver was tuned to since — a frequency, not a place on the
/// screen, so the frames of the band before a retune do not move it.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Listening {
    hz: f64,
    /// The mode `M` chose; until it does, the one told of the signal, and
    /// until one is, the band's.
    chosen: Option<Mode>,
    told: Option<Mode>,
}

impl Listening {
    fn listen(&self) -> Listen {
        Listen {
            hz: self.hz,
            mode: (self.chosen.or(self.told)).unwrap_or(Mode::of(self.hz)),
            auto: self.chosen.is_none(),
        }
    }
}

/// A band on its way: the view and the cursor move there with its first
/// frame, so a source that cannot be retuned leaves them where they are.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Entering {
    center_hz: f64,
    cursor: Entry,
}

/// Where the cursor enters a band.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Entry {
    /// Over the edge from the band beside, going up or down.
    Edge { up: bool },
    /// On this frequency.
    At(f64),
}

/// Cursor steps as shares of the width: fine, and coarse with Shift.
const CURSOR_STEP: f64 = 0.005;
const CURSOR_LEAP: f64 = 0.05;

/// A step of `,` and `.`: a voice of a sideband so far off its frequency
/// still sounds its own.
const FINE_STEP_HZ: f64 = 50.0;

/// Rows a page key moves the log's selection.
const LOG_PAGE: isize = 10;

/// What the panorama says to a key that wants its cursor.
const NO_CURSOR: &str = "put the cursor where to listen first: ← →";

/// What the keys of the receiver say in a run without one.
const NO_RECEIVER: &str = "no receiver in this run";

/// How near the edge of the band, as a share of it, `Enter` still shows a
/// signal without a retune: nearer, the receiver's filter takes it away.
const EDGE: f64 = 0.02;

/// What `n` says without the database: what is new is told by what it
/// kept as usual (the reader judges only with it).
const NOT_JUDGED: &str = "nothing is judged new without the event database (--db)";

impl App {
    pub fn new(source: SourceInfo) -> Self {
        let mut app = App {
            screen: Screen::Spectrum,
            help: false,
            quit: false,
            status: SourceStatus::new(SourceState::Running, 0.0),
            spectrum: SpectrumView::default(),
            log: LogView::default(),
            channels: ChannelsView::default(),
            mesh: MeshView::new(Link::Off),
            decoders: DecodersView::default(),
            gps: GpsView::default(),
            alerts: AlertsView::default(),
            delays: None,
            density: None,
            panorama: PanoramaView::around(source.center_hz),
            commands: Vec::new(),
            input: None,
            notice: None,
            done: None,
            picture: None,
            armed: None,
            listening: None,
            entering: None,
            clock: None,
            frequencies: Frequencies::default(),
            source,
        };
        app.follow_band();
        app
    }

    /// The decoders' screen of a run that begins, empty.
    pub fn begin_decoding(&mut self, link: decoders::Link) {
        self.decoders = DecodersView::new(link);
        self.follow_band();
    }

    /// What is listened to, if anything is.
    pub fn listening(&self) -> Option<Listen> {
        self.listening.as_ref().map(Listening::listen)
    }

    /// It in words, its frequency as the spectrum's header tells the
    /// cursor's: "NFM 433.92000 MHz".
    pub fn listened(&self) -> Option<String> {
        let Listen { hz, mode, auto } = self.listening()?;
        let auto = if auto { "auto " } else { "" };
        Some(format!("{auto}{} {}", mode.name(), format_exact(hz)))
    }

    /// Pieces of the sweep's range, as they were measured.
    pub fn on_hops(&mut self, hops: Vec<sdr_core::Hop>) {
        for hop in &hops {
            self.panorama.on_hop(hop);
        }
    }

    /// The source as it is now: after a retune, or a new gain.
    pub fn set_source(&mut self, source: SourceInfo) {
        self.source = source;
        self.follow_band();
    }

    /// The region's frequencies of the decoders.
    pub fn set_frequencies(&mut self, frequencies: Frequencies) {
        self.frequencies = frequencies;
        self.follow_band();
    }

    /// The decoders' screen shows the band's decoder's devices. What was
    /// asked about another's is not to be answered for these.
    fn follow_band(&mut self) {
        let (center_hz, rate) = (self.source.center_hz, self.source.sample_rate);
        let changed = (self.decoders).set_decoder(decoder_of(center_hz, rate, &self.frequencies));
        if changed && matches!(self.armed, Some((Screen::Decoders, _))) {
            self.armed = None;
            self.notice = None;
        }
    }

    /// The sweep of a range has begun, or, with none, it has stopped.
    pub fn on_sweep(&mut self, range: Option<(f64, f64)>) {
        if let Some((low_hz, high_hz)) = range
            && self.panorama.range() != (low_hz, high_hz)
        {
            self.panorama.set_range(low_hz, high_hz);
        }
        self.panorama.set_sweeping(range.is_some());
    }

    /// Whether a key was asked for again, to do what is not to be undone.
    pub fn asking(&self) -> bool {
        self.armed.is_some()
    }

    pub fn on_key(&mut self, mut key: KeyEvent) {
        if key.kind == KeyEventKind::Release {
            return;
        }
        if let KeyCode::Char(typed) = key.code {
            key.code = KeyCode::Char(latin(typed));
        }
        let watched = self.screen == Screen::Density;
        self.handle_key(key);
        self.follow_selection();
        if self.screen == Screen::Periodicity {
            // The channel in sight is not to wait for its turn.
            self.channels.refresh_selected_period();
        }
        let watch = self.screen == Screen::Density;
        if watch != watched {
            self.commands.push(Command::WatchDensity(watch));
        }
    }

    /// A frame for the screen, and the stream's time with it.
    pub fn on_frame(&mut self, frame: SpectrumFrame, levels: Levels) {
        self.channels
            .on_frame(frame.time, frame.center_hz, frame.sample_rate);
        self.channels.on_spectrum(&frame);
        let rules = self.alerts.rules().iter();
        self.channels
            .watch(rules.map(|rule| (rule.low_hz, rule.high_hz)).collect());
        self.alerts.set_now(frame.time);
        let cursor_hz = self.cursor_hz();
        self.spectrum.on_frame(frame, levels);
        // A paused picture enters it once it goes on.
        let shown = self.spectrum.latest().map(|latest| latest.center_hz);
        if let Some(entering) = self.entering
            && shown == Some(entering.center_hz)
        {
            self.entering = None;
            match entering.cursor {
                Entry::Edge { up } => self.spectrum.enter(up, cursor_hz),
                Entry::At(hz) => self.spectrum.show(hz),
            }
        }
    }

    /// What the source refused or a file could not do, for the status
    /// line. The band beside, if one was asked for, may be asked for
    /// again.
    pub fn on_notice(&mut self, notice: String) {
        self.notice = Some(notice);
        self.entering = None;
    }

    /// Rules met by events: told on the status line. Says whether the
    /// tone is to sound.
    pub fn on_alerts(&mut self, alerts: &[Alert]) -> bool {
        self.alerts.on_alerts(alerts)
    }

    /// Events that have ended: rows of the log, and the channels' time.
    pub fn on_events(&mut self, events: Vec<Event>) {
        self.channels.on_events(&events);
        self.log.on_events(events);
    }

    /// The events going on now.
    pub fn on_open_events(&mut self, open: Vec<Event>) {
        self.channels.set_open(&open);
        let questions = self.channels.questions();
        if !questions.is_empty() {
            self.commands.push(Command::Classify(questions));
        }
        self.log.set_open(open);
    }

    /// What the seconds of the channels asked about carry.
    pub fn on_answers(&mut self, answers: &[Answer]) {
        self.channels.on_answers(answers);
    }

    pub fn on_mesh(&mut self, update: MeshUpdate) {
        self.mesh.on_update(update);
    }

    /// What the decoders' bridge told: a message marks the log's event
    /// too.
    pub fn on_decoder(&mut self, update: DecoderUpdate) {
        if let DecoderUpdate::Message(message) = &update {
            self.log.on_decoded(message);
            // A station's name goes to its row of the strip.
            let name = message.fields.iter().find(|(field, _)| field == "ps");
            if let (Decoder::Rds, Some(hz), Some((_, name))) =
                (message.decoder, message.freq_hz, name)
            {
                self.channels.name_station(hz, name);
            }
        }
        self.decoders.on_update(update);
    }

    /// The time of day, Unix seconds: the mesh's packets are on it, and
    /// the decoders' messages.
    /// This machine's clock, Unix seconds. The decoders' screen is on it
    /// as the GPS put it right; the pulse is on the node's.
    pub fn set_wall_clock(&mut self, unix_s: u64) {
        self.mesh.set_now(unix_s);
        let put_right = self.clock.unwrap_or(0) / 1_000;
        self.decoders
            .set_now(unix_s.saturating_add_signed(put_right));
        self.gps.set_now(unix_s);
        self.spread_here();
    }

    /// What `gpsd` told, read when this machine's clock said `system_ms`:
    /// where we are, for the distances, and the satellites' time, which
    /// the session's first fix holds the clock against. Whether it
    /// changed what is shown: `gpsd` tells the same fix several times a
    /// second.
    pub fn on_gps(&mut self, update: GpsUpdate, system_ms: i64) -> bool {
        let before = (self.gps.state(), self.gps.here());
        let mut told = false;
        if let (None, GpsUpdate::Fix(fix)) = (self.clock, &update)
            && let Some(offset_ms) = clock::offset_ms(fix, system_ms)
        {
            told = self.hold_clock(offset_ms);
        }
        self.gps.on_update(update);
        self.spread_here();
        told || (self.gps.state(), self.gps.here()) != before
    }

    /// The session's first fix found this machine's clock `offset_ms`
    /// behind the GPS's time (ahead when it is less than 0): beyond the
    /// tolerance it is told, and with a receiver the session's times are
    /// put right — the reader's, the store's, the log's and the decoders'.
    /// Whether anything was told.
    fn hold_clock(&mut self, offset_ms: i64) -> bool {
        if offset_ms.abs() <= clock::TOLERANCE_MS {
            self.clock = Some(0);
            return false;
        }
        let span = format_span(offset_ms.unsigned_abs());
        let way = if offset_ms > 0 { "behind" } else { "ahead of" };
        let mut notice = format!("this machine's clock is {span} {way} the GPS");
        if self.status.state == SourceState::Off {
            self.clock = Some(0);
        } else {
            self.clock = Some(offset_ms);
            self.commands.push(Command::Clock(offset_ms));
            self.log.shift_clock(offset_ms);
            self.decoders.shift_clock(offset_ms);
            notice.push_str(": the session's times are the GPS's");
        }
        self.notice = Some(notice);
        true
    }

    /// The distances are from where the GPS last put us, while it is fresh.
    fn spread_here(&mut self) {
        let here = self.gps.here();
        self.mesh.set_here(here);
        self.decoders.set_here(here);
    }

    /// Takes the density as of the latest frame; like the spectrum, the
    /// picture stands still while paused.
    pub fn on_density(&mut self, map: DensityMap) {
        if !self.spectrum.paused {
            self.density = (map.bins > 0).then_some(map);
        }
    }

    /// The picture of the event selected in the log, if one is.
    pub fn picture(&self) -> Option<&Picture> {
        self.picture.as_ref().map(|(_, picture)| picture)
    }

    /// Takes the picture made of `event`, or the word that its samples
    /// are gone; one that was asked for before the selection moved on is
    /// dropped.
    pub fn on_picture(&mut self, event: &Event, fragment: Option<Fragment>) {
        if let Some((_, picture)) = self.picture.as_mut().filter(|(of, _)| of == event) {
            *picture = fragment.map_or(Picture::Gone, Picture::Ready);
        }
    }

    /// Asks for the picture of the event the log's selection has come to.
    fn follow_selection(&mut self) {
        let selected = self.log.selected_row();
        let event = selected.map(|row| row.event);
        if event == self.picture.as_ref().map(|(of, _)| of) {
            return;
        }
        self.picture = selected.map(|row| {
            let picture = if row.this_run {
                self.commands.push(Command::Picture(row.event.clone()));
                Picture::Waiting
            } else {
                // An earlier run's samples went with it.
                Picture::Gone
            };
            (row.event.clone(), picture)
        });
    }

    fn handle_key(&mut self, key: KeyEvent) {
        self.notice = None;
        self.done = None;
        let armed = self.armed.take();
        if let (Some((screen, armed)), KeyCode::Char(key)) = (armed, key.code)
            && (screen, armed) == (self.screen, key)
        {
            match key {
                'X' => self.clean_slate(),
                '!' => self.alert_on_selected(true),
                _ => self.record_on_selected_channel(true),
            }
            return;
        }
        if armed.is_some() && key.code == KeyCode::Esc {
            // No, and nothing else.
            return;
        }
        if key.code == KeyCode::Char('c') && key.modifiers.contains(KeyModifiers::CONTROL) {
            self.quit = true;
            return;
        }
        if self.input.is_some() {
            self.on_input_key(key);
            return;
        }
        match key.code {
            KeyCode::Char('q') => self.quit = true,
            KeyCode::Esc => self.put_away(),
            KeyCode::Char('?') => self.help = !self.help,
            KeyCode::Tab => self.step_screen(1),
            KeyCode::BackTab => self.step_screen(Screen::ALL.len() - 1),
            KeyCode::Char(c @ '1'..='8') => {
                self.screen = Screen::ALL[usize::from(c as u8 - b'1')];
            }
            KeyCode::Char('l' | 'g' | 'G' | 'A' | 'f') if self.status.state == SourceState::Off => {
                self.notice = Some(NO_RECEIVER.into());
            }
            KeyCode::Char('l') => self.on_listen_key(),
            KeyCode::Char('g') => self.commands.push(Command::Gain(GainChange::Step(1))),
            KeyCode::Char('G') => self.commands.push(Command::Gain(GainChange::Step(-1))),
            KeyCode::Char('A') => self.commands.push(Command::Gain(GainChange::Auto)),
            KeyCode::Char('f') => self.input = Some(String::new()),
            _ if self.screen == Screen::Spectrum => self.on_spectrum_key(key),
            _ if self.screen == Screen::Channels => self.on_channels_key(key),
            _ if self.screen == Screen::Periodicity => self.on_period_key(key),
            _ if self.screen == Screen::Density => self.on_density_key(key),
            _ if self.screen == Screen::Log => self.on_log_key(key),
            _ if self.screen == Screen::Mesh => self.on_mesh_key(key),
            _ if self.screen == Screen::Panorama => self.on_panorama_key(key),
            _ if self.screen == Screen::Decoders => self.on_decoders_key(key),
            _ => {}
        }
    }

    /// `Esc`: the help, or else what is selected on the screen open. It
    /// never quits: `q` does.
    fn put_away(&mut self) {
        if self.help {
            self.help = false;
            return;
        }
        match self.screen {
            Screen::Spectrum | Screen::Density => self.spectrum.cursor = None,
            Screen::Channels | Screen::Periodicity => self.channels.release(),
            Screen::Log => self.log.release(),
            Screen::Mesh => self.mesh.release(),
            Screen::Panorama => self.panorama.release_cursor(),
            Screen::Decoders => self.decoders.release(),
        }
    }

    fn on_decoders_key(&mut self, key: KeyEvent) {
        if self.decoders.map.shown
            && let Some(by) = map_key(&mut self.decoders.map, key)
        {
            if by != 0 {
                self.decoders.move_selection(by);
            }
            return;
        }
        match key.code {
            KeyCode::Up => self.decoders.move_selection(-1),
            KeyCode::Down => self.decoders.move_selection(1),
            KeyCode::PageUp => self.decoders.move_selection(-LOG_PAGE),
            KeyCode::PageDown => self.decoders.move_selection(LOG_PAGE),
            KeyCode::Home => self.decoders.move_selection(isize::MIN),
            KeyCode::End => self.decoders.move_selection(isize::MAX),
            KeyCode::Char('v') => self.decoders.map.toggle(),
            KeyCode::Char('t') if self.decoders.map.shown => self.decoders.map.toggle_trails(),
            KeyCode::Char('+' | '=') if self.decoders.map.shown => {
                let (markers, here) = (self.decoders.markers().0, self.decoders.here());
                self.decoders.map.zoom_in(&markers, here);
            }
            KeyCode::Char('-') if self.decoders.map.shown => {
                let (markers, here) = (self.decoders.markers().0, self.decoders.here());
                self.decoders.map.zoom_out(&markers, here);
            }
            KeyCode::Char('+' | '=') => self.decoders.zoom_in(),
            KeyCode::Char('-') => self.decoders.zoom_out(),
            KeyCode::Char('[') => self.tune_to_stop(false),
            KeyCode::Char(']') => self.tune_to_stop(true),
            // Not to be undone: asked twice.
            KeyCode::Char('X') => match (self.decoders.known(), self.decoders.heard()) {
                (0, _) => {
                    let decoder = self.decoders.decoder().name();
                    self.notice = Some(format!("nothing decoded by {decoder}: nothing to erase"));
                }
                (known, heard) => {
                    self.armed = Some((Screen::Decoders, 'X'));
                    let (devices, their) = match known {
                        1 => ("1 device".to_string(), "its"),
                        known => (format!("{known} devices"), "their"),
                    };
                    let kept = if self.decoders.kept {
                        ", in the database too"
                    } else {
                        ""
                    };
                    self.notice = Some(format!(
                        "X again erases the {devices} of {} and {their} {heard} message{}{kept}; what comes after is caught afresh",
                        self.decoders.decoder().name(),
                        if heard == 1 { "" } else { "s" }
                    ));
                }
            },
            _ => {}
        }
    }

    /// `[` `]` on screen 8: the decoders' next band down or up, from
    /// the last tune asked for while the reader has not yet answered.
    fn tune_to_stop(&mut self, up: bool) {
        let center_hz = (self.commands.iter().rev())
            .find_map(|command| match command {
                Command::Tune(hz) => Some(*hz),
                _ => None,
            })
            .unwrap_or(self.source.center_hz);
        let stop = stops::next(&self.frequencies, center_hz, up);
        self.tune(stop.center_hz);
        let at = format!("{} at {}", stop.decoder.name(), format_hz(stop.center_hz));
        self.done = Some(match stop.window_hz {
            Some(window_hz) => {
                self.commands.push(Command::DecodeAt(window_hz));
                format!(
                    "{at}: its window {} ± {}",
                    format_hz(window_hz),
                    format_hz(window::WIDTH_HZ / 2.0)
                )
            }
            None => at,
        });
    }

    /// `d`: `rtl_433` hears the window around `hz` from now on.
    fn decode_at(&mut self, hz: f64) {
        let (center_hz, rate) = (self.source.center_hz, self.source.sample_rate);
        if self.decoders.link == decoders::Link::Off {
            self.notice = Some("rtl_433 is off: started with --no-rtl433".into());
        } else if !window::holds(center_hz, rate, hz) {
            self.notice = Some(format!(
                "{} is too near the band's edge for rtl_433's window of {}",
                format_hz(hz),
                format_hz(window::WIDTH_HZ)
            ));
        } else {
            self.commands.push(Command::DecodeAt(hz));
            self.done = Some(format!(
                "rtl_433 hears {} ± {}",
                format_hz(hz),
                format_hz(window::WIDTH_HZ / 2.0)
            ));
        }
    }

    fn on_panorama_key(&mut self, key: KeyEvent) {
        let step = if key.modifiers.contains(KeyModifiers::SHIFT) {
            CURSOR_LEAP
        } else {
            CURSOR_STEP
        };
        match key.code {
            KeyCode::Left => self.panorama.move_cursor(-step),
            KeyCode::Right => self.panorama.move_cursor(step),
            // The reader says when it has begun or stopped.
            KeyCode::Char(' ') => {
                let range = self.panorama.range();
                let sweep = (!self.panorama.sweeping()).then_some(range);
                self.commands.push(Command::Sweep(sweep));
            }
            KeyCode::Char('m') => self.panorama.clear(),
            KeyCode::Char('[') => self.set_panorama_range(step_range(self.panorama.range(), -1)),
            KeyCode::Char(']') => self.set_panorama_range(step_range(self.panorama.range(), 1)),
            KeyCode::Enter => match self.panorama.cursor() {
                Some(at) => {
                    self.show(self.panorama.hz(at));
                }
                None => self.notice = Some(NO_CURSOR.into()),
            },
            _ => {}
        }
    }

    /// The range of delays the periodicity screen shows: the one chosen
    /// there, or else the one the selected channel's period is in.
    pub fn delay_scale(&self) -> usize {
        let selected = self.channels.selected_index();
        let found = selected.and_then(|index| self.channels.period(index));
        self.delays
            .or(found.map(|period| period.scale))
            .unwrap_or(USUAL)
    }

    /// The keys that select a channel, on the strip and on the
    /// periodicity screen alike. Another channel has its own delays.
    fn on_channel_selection_key(&mut self, key: KeyEvent) -> bool {
        let by = match key.code {
            KeyCode::Up => -1,
            KeyCode::Down => 1,
            KeyCode::PageUp => -LOG_PAGE,
            KeyCode::PageDown => LOG_PAGE,
            KeyCode::Home => isize::MIN,
            KeyCode::End => isize::MAX,
            _ => return false,
        };
        match self.screen {
            Screen::Periodicity => self.channels.move_through_band(by),
            _ => self.channels.move_selection(by),
        }
        self.delays = None;
        true
    }

    fn show_selected_channel(&mut self) {
        if let Some(center_hz) = self.channels.selected().map(|channel| channel.center_hz) {
            self.show(center_hz);
        }
    }

    fn on_period_key(&mut self, key: KeyEvent) {
        if self.on_channel_selection_key(key) {
            return;
        }
        match key.code {
            KeyCode::Char('+' | '=') => self.delays = Some(self.delay_scale().saturating_sub(1)),
            KeyCode::Char('-') => {
                self.delays = Some((self.delay_scale() + 1).min(DELAYS.len() - 1));
            }
            KeyCode::Enter => self.show_selected_channel(),
            _ => {}
        }
    }

    fn on_channels_key(&mut self, key: KeyEvent) {
        if self.on_channel_selection_key(key) {
            return;
        }
        match key.code {
            KeyCode::Char('+' | '=') => self.channels.zoom_in(),
            KeyCode::Char('-') => self.channels.zoom_out(),
            KeyCode::Char('a') if self.channels.telling() => self.channels.toggle_all(),
            KeyCode::Char('a') => {
                self.notice = Some(
                    "every channel is shown: without samples (--iq-buffer 0) none is told".into(),
                );
            }
            KeyCode::Char('n') => match self.log.clock() {
                Some(_) => self.channels.toggle_only_new(),
                None => self.notice = Some(NOT_JUDGED.into()),
            },
            // Not to be undone: asked twice.
            KeyCode::Char('X') => match self.channels.made() {
                (0, _) => {
                    self.notice = Some(
                        "no silent channel made by the app in this band: nothing to go".into(),
                    );
                }
                (made, unshown) => {
                    self.armed = Some((Screen::Channels, 'X'));
                    self.notice = Some(format!(
                        "X again lets go of this band's {} the app made{}; named and those on now stay",
                        count_channels(made),
                        match unshown {
                            0 => String::new(),
                            _ => format!(" ({unshown} not shown)"),
                        }
                    ));
                }
            },
            KeyCode::Enter => self.show_selected_channel(),
            KeyCode::Char('!') => self.alert_on_selected(false),
            KeyCode::Char('R') => self.record_on_selected_channel(false),
            KeyCode::Char('d') => {
                if let Some(center_hz) = self.channels.selected().map(|channel| channel.center_hz) {
                    self.decode_at(center_hz);
                }
            }
            _ => {}
        }
    }

    /// `R` on the strip: the selected channel's alert stops recording at
    /// once, or records once `confirmed` — a recording takes the disk.
    fn record_on_selected_channel(&mut self, confirmed: bool) {
        let Some(channel) = self.channels.selected() else {
            self.notice = Some("select a channel first: ↑ ↓".into());
            return;
        };
        let (rules, _) = self.rules_at(channel.center_hz);
        if rules.is_empty() {
            self.notice = Some("no alert on this channel: ! makes one".into());
            return;
        }
        let recording = rules.iter().any(|rule| rule.record);
        if !recording && !confirmed {
            self.armed = Some((Screen::Channels, 'R'));
            self.notice = Some(format!(
                "R again records the signals of {}: their own band, from 1 s before to 1 s after",
                names(&rules)
            ));
            return;
        }
        let mut done = Vec::new();
        for rule in rules {
            let band = Rule {
                record: !recording,
                ..rule
            };
            done.push(self.alerts.set_record(&band));
            self.commands.push(Command::RecordRule(band));
        }
        self.done = Some(done.join("; "));
    }

    /// The band `!` acts on, with the name a rule made of it gets: the
    /// selected channel's on the strip; in the log the selected event's,
    /// its centre to the kilohertz and no narrower than a made channel.
    fn selected_band(&self) -> Option<(String, f64, f64)> {
        if self.screen == Screen::Log {
            let event = self.log.selected_event()?;
            let center_hz = (event.center_hz() / 1e3).round() * 1e3;
            let width_hz = (event.width_hz().max(MIN_WIDTH_HZ) / 100.0).round() * 100.0;
            return Some((format_hz(center_hz), center_hz, width_hz));
        }
        let channel = self.channels.selected()?;
        let name = (channel.name.clone()).unwrap_or_else(|| format_hz(channel.center_hz));
        Some((name, channel.center_hz, channel.width_hz))
    }

    /// The rules `!` and `R` act on at `center_hz`, of those whose band
    /// holds it: the narrow ones, which hold the centre of no channel
    /// that `center_hz` is not in; only when there are none, the wide
    /// ones, with how many other channels they watch (the most of them).
    fn rules_at(&self, center_hz: f64) -> (Vec<Rule>, usize) {
        let shown = self
            .channels
            .list()
            .iter()
            .filter(|channel| !channel.hidden);
        let others: Vec<f64> = shown
            .filter(|channel| !channel.contains(center_hz))
            .map(|channel| channel.center_hz)
            .collect();
        let watched = |rule: &Rule| others.iter().filter(|&&hz| rule.covers(hz)).count();
        let (narrow, wide): (Vec<&Rule>, Vec<&Rule>) = self
            .alerts
            .covering(center_hz)
            .partition(|rule| watched(rule) == 0);
        match narrow.is_empty() {
            false => (narrow.into_iter().cloned().collect(), 0),
            true => {
                let most = wide.iter().map(|rule| watched(rule)).max().unwrap_or(0);
                (wide.into_iter().cloned().collect(), most)
            }
        }
    }

    /// Makes a rule for the band — an alert on what comes there from now
    /// on, kept in the alerts file when there is one — or, when the band
    /// has one, lets go of it.
    /// `!` on the strip or in the log: the rules found at the selected
    /// band's centre go — a wide one only once `confirmed` — or, when
    /// there are none, a rule of the band is made.
    fn alert_on_selected(&mut self, confirmed: bool) {
        let Some((name, center_hz, width_hz)) = self.selected_band() else {
            let what = match self.screen {
                Screen::Log => "an event",
                _ => "a channel",
            };
            self.notice = Some(format!("select {what} first: ↑ ↓"));
            return;
        };
        let (rules, others) = self.rules_at(center_hz);
        if others > 0 && !confirmed {
            self.armed = Some((self.screen, '!'));
            let s = if others == 1 { "" } else { "s" };
            self.notice = Some(format!(
                "! again removes the alert on {}: it watches {others} other channel{s} too",
                names(&rules)
            ));
            return;
        }
        if !rules.is_empty() {
            let mut done = Vec::new();
            for rule in rules {
                done.push(self.alerts.remove(&rule));
                self.commands.push(Command::RemoveRule(rule));
            }
            self.done = Some(done.join("; "));
            return;
        }
        let rule = Rule {
            name,
            low_hz: center_hz - width_hz / 2.0,
            high_hz: center_hz + width_hz / 2.0,
            min_duration: Duration::ZERO,
            min_above_db: DEFAULT_MIN_ABOVE_DB,
            record: false,
        };
        match self.alerts.add(rule.clone()) {
            Ok(done) => {
                self.commands.push(Command::AddRule(rule));
                self.done = Some(done);
            }
            Err(why) => self.notice = Some(why),
        }
    }

    fn on_mesh_key(&mut self, key: KeyEvent) {
        if self.mesh.map.shown
            && let Some(by) = map_key(&mut self.mesh.map, key)
        {
            if by != 0 {
                self.mesh.move_selection(by);
            }
            return;
        }
        match key.code {
            KeyCode::Up => self.mesh.move_selection(-1),
            KeyCode::Down => self.mesh.move_selection(1),
            KeyCode::PageUp => self.mesh.move_selection(-LOG_PAGE),
            KeyCode::PageDown => self.mesh.move_selection(LOG_PAGE),
            KeyCode::Home => self.mesh.move_selection(isize::MIN),
            KeyCode::End => self.mesh.move_selection(isize::MAX),
            KeyCode::Char('v') => self.mesh.map.toggle(),
            KeyCode::Char('+' | '=') if self.mesh.map.shown => {
                let (markers, here) = (self.mesh.markers().0, self.mesh.here());
                self.mesh.map.zoom_in(&markers, here);
            }
            KeyCode::Char('-') if self.mesh.map.shown => {
                let (markers, here) = (self.mesh.markers().0, self.mesh.here());
                self.mesh.map.zoom_out(&markers, here);
            }
            KeyCode::Char('+' | '=') => self.mesh.zoom_in(),
            KeyCode::Char('-') => self.mesh.zoom_out(),
            KeyCode::Char('s') => self.mesh.next_order(),
            KeyCode::Char('a') => self.mesh.toggle_active(),
            KeyCode::Char('m') => self.mesh.start_afresh(),
            // Not to be undone: asked twice.
            KeyCode::Char('X') => match self.mesh.known() {
                0 => self.notice = Some("no nodes: nothing to erase".into()),
                known => {
                    self.armed = Some((Screen::Mesh, 'X'));
                    let kept = if self.mesh.kept {
                        ", in the database too"
                    } else {
                        ""
                    };
                    self.notice = Some(format!(
                        "X again erases the {known} node{} and what was heard of them{kept}; those heard again come back",
                        if known == 1 { "" } else { "s" }
                    ));
                }
            },
            _ => {}
        }
    }

    fn on_log_key(&mut self, key: KeyEvent) {
        match key.code {
            KeyCode::Up => self.log.move_selection(-1),
            KeyCode::Down => self.log.move_selection(1),
            KeyCode::PageUp => self.log.move_selection(-LOG_PAGE),
            KeyCode::PageDown => self.log.move_selection(LOG_PAGE),
            KeyCode::Home => self.log.move_selection(isize::MIN),
            KeyCode::End => self.log.move_selection(isize::MAX),
            KeyCode::Char('+' | '=') => self.log.raise_filter(),
            KeyCode::Char('-') => self.log.lower_filter(),
            KeyCode::Char('s') => self.log.next_sort(),
            // What is new is told by what the database kept as usual.
            KeyCode::Char('n') => match self.log.clock() {
                Some(_) => self.log.toggle_only_new(),
                None => self.notice = Some(NOT_JUDGED.into()),
            },
            KeyCode::Char('w') => self.save_selected(),
            // The event's band as a channel made for it would have it.
            KeyCode::Char('!') => self.alert_on_selected(false),
            // Not to be undone: asked twice.
            KeyCode::Char('X') => match self.log.ended() {
                0 => self.notice = Some("the log has no ended events: nothing to erase".into()),
                ended => {
                    self.armed = Some((Screen::Log, 'X'));
                    let kept = match self.log.clock() {
                        Some(_) => ", in the database too",
                        None => "",
                    };
                    self.notice = Some(format!(
                        "X again erases the {ended} ended events of the log{kept}; those on now stay"
                    ));
                }
            },
            KeyCode::Enter => {
                if let Some(center_hz) = self.log.selected_event().map(|event| event.center_hz()) {
                    self.show(center_hz);
                }
            }
            _ => {}
        }
    }

    /// Asks for the selected event's samples to be saved.
    fn save_selected(&mut self) {
        match self.log.selected_row() {
            Some(row) if row.this_run => self.commands.push(Command::SaveIq(row.event.clone())),
            Some(_) => self.notice = Some("an earlier run's samples are gone".into()),
            None => self.notice = Some("select an event first: ↑ ↓".into()),
        }
    }

    /// What the second `X` on a screen does.
    fn clean_slate(&mut self) {
        match self.screen {
            Screen::Channels => {
                let gone = self.channels.forget_made();
                self.done = Some(format!(
                    "{} let go; new signals make new ones",
                    count_channels(gone)
                ));
            }
            Screen::Log => {
                let gone = self.log.clear();
                self.commands.push(Command::EraseEvents);
                self.done = Some(format!("{gone} events erased"));
            }
            Screen::Decoders => {
                let gone = self.decoders.erase();
                let decoder = self.decoders.decoder();
                self.commands.push(Command::EraseDecoded(decoder));
                self.done = Some(format!(
                    "{gone} device{} of {} erased; caught afresh from now",
                    if gone == 1 { "" } else { "s" },
                    decoder.name()
                ));
            }
            Screen::Mesh => {
                let gone = self.mesh.erase();
                self.commands.push(Command::EraseMesh);
                self.done = Some(format!(
                    "{gone} node{} erased; those heard again come back",
                    if gone == 1 { "" } else { "s" }
                ));
            }
            _ => {}
        }
    }

    /// The density shows the band the spectrum shows: the same cursor,
    /// zoom and tuning. Only `m` is its own.
    fn on_density_key(&mut self, key: KeyEvent) {
        match key.code {
            KeyCode::Char('m') => {
                self.density = None;
                self.commands.push(Command::ResetDensity);
            }
            _ => self.on_spectrum_key(key),
        }
    }

    fn on_spectrum_key(&mut self, key: KeyEvent) {
        let step = if key.modifiers.contains(KeyModifiers::SHIFT) {
            CURSOR_LEAP
        } else {
            CURSOR_STEP
        };
        match key.code {
            KeyCode::Left => self.step_cursor(-step),
            KeyCode::Right => self.step_cursor(step),
            KeyCode::Char('M') => self.step_mode(),
            KeyCode::Char(',') => self.tune_finely(-FINE_STEP_HZ),
            KeyCode::Char('.') => self.tune_finely(FINE_STEP_HZ),
            KeyCode::Char(' ') => self.spectrum.paused = !self.spectrum.paused,
            KeyCode::Char('m') => self.spectrum.reset_max_hold(),
            KeyCode::Char('+' | '=') => self.spectrum.zoom_in(),
            KeyCode::Char('-') => self.spectrum.zoom_out(),
            KeyCode::Char('[') => self.tune_by_view(-0.5),
            KeyCode::Char(']') => self.tune_by_view(0.5),
            KeyCode::Enter => self.tune_to_cursor(),
            KeyCode::Char('d') => {
                if let Some(hz) = self.cursor_hz() {
                    self.decode_at(hz);
                }
            }
            _ => {}
        }
    }

    /// Typing a frequency: digits, a point and, for another unit than
    /// megahertz, a k/M/G suffix.
    fn on_input_key(&mut self, key: KeyEvent) {
        // On the panorama a range may be typed too.
        let range = self.screen == Screen::Panorama;
        let Some(typed) = &mut self.input else { return };
        match key.code {
            KeyCode::Char(c) if c.is_ascii_digit() || ".kKmMgG".contains(c) => typed.push(c),
            KeyCode::Char(',') => typed.push('.'),
            KeyCode::Char('-') if range => typed.push('-'),
            KeyCode::Backspace => {
                typed.pop();
            }
            KeyCode::Esc => self.input = None,
            KeyCode::Enter if range && typed.contains('-') => {
                let typed = self.input.take().unwrap_or_default();
                match parse_range(&typed) {
                    Some((low_hz, high_hz)) => {
                        if self.within_reach(low_hz) && self.within_reach(high_hz) {
                            self.set_panorama_range((low_hz, high_hz));
                        }
                    }
                    None => self.notice = Some(format!("not a range: {typed} (try 430-440)")),
                }
            }
            KeyCode::Enter => {
                let typed = self.input.take().unwrap_or_default();
                match parse_mhz(&typed) {
                    Some(hz) => {
                        if self.within_reach(hz) {
                            self.tune(hz);
                            if range {
                                // The sweep ends there.
                                self.screen = Screen::Spectrum;
                            }
                        }
                    }
                    None if typed.is_empty() => {}
                    None => self.notice = Some(format!("not a frequency: {typed}")),
                }
            }
            _ => {}
        }
    }

    /// Whether a receiver's tuner reaches the frequency typed; says so when
    /// it does not, in megahertz, as what was typed was read.
    fn within_reach(&mut self, hz: f64) -> bool {
        let reached = (LOWEST_HZ..=HIGHEST_HZ).contains(&hz);
        if !reached {
            self.notice = Some(format!(
                "{:.3} MHz is beyond the receiver's {:.0}–{:.0} MHz: type megahertz, as 433.92",
                hz / 1e6,
                LOWEST_HZ / 1e6,
                HIGHEST_HZ / 1e6
            ));
        }
        reached
    }

    /// The panorama's range: a sweep going on goes on over the new one at
    /// once; otherwise `s` sweeps it.
    fn set_panorama_range(&mut self, (low_hz, high_hz): (f64, f64)) {
        self.panorama.set_range(low_hz, high_hz);
        if self.panorama.sweeping() {
            self.commands.push(Command::Sweep(Some((low_hz, high_hz))));
        }
    }

    fn tune(&mut self, center_hz: f64) {
        self.commands.push(Command::Tune(center_hz));
        self.entering = None;
        self.spectrum.recenter();
        // The sound goes where the cursor does: to the middle.
        self.listen_at(center_hz);
    }

    /// `l` on the screen open: silence, or what is chosen there — the
    /// selected channel or event, the panorama's cursor —, elsewhere at the
    /// spectrum's cursor.
    fn on_listen_key(&mut self) {
        let listening = self.listening.is_some();
        match self.screen {
            Screen::Channels | Screen::Periodicity
                if !listening || self.channels.selected().is_some() =>
            {
                self.listen_to_selected_channel();
            }
            Screen::Log if self.log.selected_event().is_some() => self.listen_to_selected_event(),
            Screen::Panorama if !listening => match self.panorama.cursor() {
                Some(at) => self.listen_on_spectrum(self.panorama.hz(at), None),
                None => self.notice = Some(NO_CURSOR.into()),
            },
            _ => self.toggle_listening(),
        }
    }

    /// `l` in the log: the selected event's frequency on the spectrum, and
    /// its sound; on the one listened to, silence.
    fn listen_to_selected_event(&mut self) {
        let Some(event) = self.log.selected_event() else {
            return;
        };
        let hz = event.center_hz();
        let same = |listening: &Listening| (event.low_hz..=event.high_hz).contains(&listening.hz);
        if self.listening.as_ref().is_some_and(same) {
            self.toggle_listening();
        } else {
            self.listen_on_spectrum(hz, None);
        }
    }

    /// `l`: listen at the cursor — in the middle of the view when there
    /// is none — or stop. Before the first frame, in the band the source
    /// was tuned to: a receiver takes a second to open.
    fn toggle_listening(&mut self) {
        if self.listening.take().is_some() {
            self.commands.push(Command::Listen(None));
            return;
        }
        let cursor = *self.spectrum.cursor.get_or_insert(0.5);
        let hz = match self.spectrum.latest() {
            Some(latest) => self.spectrum.hz(latest, cursor),
            None => (self.spectrum).hz_in(self.source.center_hz, self.source.sample_rate, cursor),
        };
        let listening = Listening {
            hz,
            chosen: None,
            told: None,
        };
        self.listening = Some(listening);
        self.commands
            .push(Command::Listen(Some(listening.listen())));
    }

    /// `l` on the strip: the spectrum, its cursor on the selected channel,
    /// and its sound, in the mode it was told to be heard in; on the channel
    /// listened to, silence.
    fn listen_to_selected_channel(&mut self) {
        let Some(index) = self.channels.selected_index() else {
            self.notice = Some("select a channel first: ↑ ↓".into());
            return;
        };
        let list = self.channels.list();
        if let Some(listening) = &self.listening
            && self.channels.find(listening.hz) == Some(index)
        {
            self.listening = None;
            self.commands.push(Command::Listen(None));
            return;
        }
        let hz = (self.channels.heard_hz(index)).unwrap_or(list[index].center_hz);
        self.listen_on_spectrum(hz, self.channels.heard_mode(index));
    }

    /// Listens at `hz`, in the mode `told` of the signal there if it was,
    /// and shows it on the spectrum.
    fn listen_on_spectrum(&mut self, hz: f64, told: Option<Mode>) {
        let listening = Listening {
            hz,
            chosen: None,
            told,
        };
        let listen = listening.listen();
        self.go_to(hz, |center_hz, rate| listen.heard_in(center_hz, rate));
        self.listening = Some(listening);
        self.commands.push(Command::Listen(Some(listen)));
    }

    /// `Enter` on a row, or on the panorama: the spectrum with the cursor
    /// on `hz`, and the sound there, when something is listened to.
    fn show(&mut self, hz: f64) {
        let heard = self.listening.map(|listening| {
            let there = Listening {
                hz,
                told: None,
                ..listening
            };
            there.listen()
        });
        self.go_to(hz, |center_hz, rate| {
            let half = f64::from(rate) * (0.5 - EDGE);
            (hz - center_hz).abs() <= half
                && heard.is_none_or(|listen| listen.heard_in(center_hz, rate))
        });
        self.listen_at(hz);
    }

    /// The spectrum, its cursor on `hz`. The receiver is retuned only when
    /// its band does not hold what is there.
    fn go_to(&mut self, hz: f64, holds: impl Fn(f64, u32) -> bool) {
        if self.panorama.sweeping() {
            // Back to the band received before.
            self.commands.push(Command::Sweep(None));
        }
        let (mut center_hz, rate) = (self.source.center_hz, self.source.sample_rate);
        if !holds(center_hz, rate) {
            // Not onto the signal: the receiver's spike is there.
            let aside = f64::from(rate) / 4.0;
            center_hz = match hz > center_hz {
                true => hz - aside,
                false => hz + aside,
            };
            self.commands.push(Command::Tune(center_hz));
        }
        self.screen = Screen::Spectrum;
        self.entering = None;
        if (self.spectrum.latest()).is_some_and(|latest| latest.center_hz == center_hz) {
            self.spectrum.show(hz);
        } else {
            self.entering = Some(Entering {
                center_hz,
                cursor: Entry::At(hz),
            });
        }
    }

    /// `M`: the next mode.
    fn step_mode(&mut self) {
        let Some(listening) = &mut self.listening else {
            self.notice = Some("nothing is listened to: l listens at the cursor".into());
            return;
        };
        // From auto to the first, and after the last to auto again.
        (listening.chosen, listening.told) = match listening.chosen {
            None => (Some(Mode::Nfm), None),
            Some(Mode::Cw) => (None, None),
            Some(mode) => (Some(mode.next()), None),
        };
        self.commands
            .push(Command::Listen(Some(listening.listen())));
    }

    /// The arrows: the cursor, and the sound with it. From the edge of the
    /// view it goes on in the next part of the band, and from the band's
    /// own edge in the band beside, on the same frequency.
    fn step_cursor(&mut self, by: f64) {
        let up = by > 0.0;
        let edge = if up { 1.0 } else { 0.0 };
        if self.spectrum.cursor == Some(edge) {
            if !self.spectrum.slide(up) {
                self.tune_beside(up);
            }
            return;
        }
        self.spectrum.move_cursor(by);
        if let Some(hz) = self.cursor_hz() {
            self.listen_at(hz);
        }
    }

    /// `,` and `.`: what is listened to, or else the cursor's frequency,
    /// by a step a sideband is tuned by, the cursor with it. Not over the
    /// edge of the view: the arrows go there.
    fn tune_finely(&mut self, by_hz: f64) {
        let at_hz = match &self.listening {
            Some(listening) => Some(listening.hz),
            None => self.cursor_hz(),
        };
        let (Some(at_hz), Some(latest)) = (at_hz, self.spectrum.latest()) else {
            return;
        };
        let hz = at_hz + by_hz;
        let across = self.spectrum.across_view(latest, hz);
        if !(0.0..=1.0).contains(&across) {
            return;
        }
        self.spectrum.cursor = Some(across);
        if let Some(listening) = &mut self.listening {
            listening.hz = hz;
            self.commands
                .push(Command::Listen(Some(listening.listen())));
        }
    }

    /// The sound's thread has judged the channel `heard`: it is better
    /// heard as `better`. Of a channel no longer listened to so, nothing.
    pub fn on_better(&mut self, heard: Listen, better: Listen) {
        let Some(listening) = &mut self.listening else {
            return;
        };
        if listening.listen() != heard || listening.chosen.is_some() {
            return;
        }
        (listening.hz, listening.told) = (better.hz, Some(better.mode));
        self.commands
            .push(Command::Listen(Some(listening.listen())));
        // The cursor goes with it, when it stood there.
        if let (Some(latest), Some(cursor)) = (self.spectrum.latest(), self.spectrum.cursor) {
            let at = self.spectrum.across_view(latest, better.hz);
            let stood = self.spectrum.across_view(latest, heard.hz);
            if (cursor - stood).abs() < 1e-6 && (0.0..=1.0).contains(&at) {
                self.spectrum.cursor = Some(at);
            }
        }
    }

    /// Asks for the band whose edge is this one's: once, however long the
    /// key is held. A paused picture is of its band alone.
    fn tune_beside(&mut self, up: bool) {
        let Some(latest) = self.spectrum.latest() else {
            return;
        };
        if self.spectrum.paused || self.entering.is_some() {
            return;
        }
        let rate = f64::from(latest.sample_rate);
        let center_hz = latest.center_hz + if up { rate } else { -rate };
        self.commands.push(Command::Tune(center_hz));
        self.entering = Some(Entering {
            center_hz,
            cursor: Entry::Edge { up },
        });
    }

    /// The cursor's frequency in the band shown.
    fn cursor_hz(&self) -> Option<f64> {
        let (latest, cursor) = (self.spectrum.latest()?, self.spectrum.cursor?);
        Some(self.spectrum.hz(latest, cursor))
    }

    /// Listens at `hz` from now, if anything is listened to.
    fn listen_at(&mut self, hz: f64) {
        if let Some(listening) = &mut self.listening {
            let before = listening.listen();
            listening.hz = hz;
            listening.told = None;
            if listening.listen() != before {
                self.commands
                    .push(Command::Listen(Some(listening.listen())));
            }
        }
    }

    /// Moves the centre by a share of what is visible.
    fn tune_by_view(&mut self, share: f64) {
        if let Some(latest) = self.spectrum.latest() {
            let center = latest.center_hz + share * self.spectrum.span_hz(latest);
            self.tune(center);
        }
    }

    fn tune_to_cursor(&mut self) {
        if let Some(center) = self.cursor_hz() {
            self.tune(center);
        }
    }

    fn step_screen(&mut self, by: usize) {
        let index = usize::from(self.screen.key() - 1);
        self.screen = Screen::ALL[(index + by) % Screen::ALL.len()];
    }
}

/// A share of the map an arrow moves it, and with Shift.
const MAP_STEP: f64 = 0.1;
const MAP_LEAP: f64 = 1.0;

/// The map's own keys while it is shown: the arrows move it, PgUp and
/// PgDn select the source before or after, `c` fits it once, `F` always
/// or no more. Some with
/// how far the selection moves (0: not at all — a move of 0 would select
/// the first); None for a key that is not the map's.
fn map_key(map: &mut MapView, key: KeyEvent) -> Option<isize> {
    let step = if key.modifiers.contains(KeyModifiers::SHIFT) {
        MAP_LEAP
    } else {
        MAP_STEP
    };
    match key.code {
        KeyCode::Left => map.pan(-step, 0.0),
        KeyCode::Right => map.pan(step, 0.0),
        KeyCode::Up => map.pan(0.0, -step),
        KeyCode::Down => map.pan(0.0, step),
        KeyCode::Char('c') => map.fit_again(),
        KeyCode::Char('F') => map.toggle_auto(),
        KeyCode::PageUp => return Some(-1),
        KeyCode::PageDown => return Some(1),
        _ => return None,
    }
    Some(0)
}

/// The rules' names, for a word to the user.
fn names(rules: &[Rule]) -> String {
    let names: Vec<&str> = rules.iter().map(|rule| rule.name.as_str()).collect();
    names.join(", ")
}

/// "1 channel", "2 channels".
fn count_channels(count: usize) -> String {
    format!("{count} channel{}", if count == 1 { "" } else { "s" })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::alerts::Change;

    fn app() -> App {
        App::new(SourceInfo {
            sample_rate: 2_400_000,
            center_hz: 433.92e6,
            description: "test".into(),
        })
    }

    fn press(app: &mut App, code: KeyCode) {
        app.on_key(KeyEvent::from(code));
    }

    #[test]
    fn a_clock_far_from_the_gps_s_is_put_right_once_a_session() {
        use crate::gps::tests::{GPS_MS, NOW, fix};
        use sdr_gps::Mode;
        let mut app = app();
        app.set_wall_clock(NOW);
        let behind = 8 * 86_400_000 + 2 * 3_600_000;
        // Without a fix, the time is not the satellites' for sure.
        app.on_gps(fix(Mode::NoFix), GPS_MS - behind);
        assert!(app.commands.is_empty());
        assert!(app.on_gps(fix(Mode::ThreeD), GPS_MS - behind));
        assert_eq!(app.commands, [Command::Clock(behind)]);
        assert_eq!(
            app.notice.as_deref(),
            Some(
                "this machine's clock is 8 d 2 h behind the GPS: the session's times are the GPS's"
            )
        );
        // The decoders' screen is on the clock put right; the pulse, on
        // the node's, is not.
        app.set_wall_clock(NOW);
        let behind_s = (behind / 1_000) as u64;
        assert_eq!(app.decoders.now(), NOW + behind_s);
        assert_eq!(app.mesh.now(), NOW);
        // Once a session.
        app.commands.clear();
        app.on_gps(fix(Mode::ThreeD), GPS_MS - 2 * behind);
        assert!(app.commands.is_empty());
    }

    #[test]
    fn a_clock_near_the_gps_s_is_left_as_it_is_for_the_session() {
        use crate::gps::tests::{GPS_MS, fix};
        use sdr_gps::Mode;
        let mut app = app();
        // gpsd's sentences come late.
        app.on_gps(fix(Mode::ThreeD), GPS_MS + 900);
        let far = sdr_gps::clock::TOLERANCE_MS + 1;
        app.on_gps(fix(Mode::ThreeD), GPS_MS + far);
        assert!(app.commands.is_empty());
        assert_eq!(app.notice, None);
    }

    #[test]
    fn without_a_receiver_the_clock_is_told_not_put_right() {
        use crate::gps::tests::{GPS_MS, fix};
        use sdr_gps::Mode;
        let mut app = app();
        app.status.state = SourceState::Off;
        app.on_gps(fix(Mode::TwoD), GPS_MS + 3 * 60_000);
        assert!(app.commands.is_empty());
        assert_eq!(
            app.notice.as_deref(),
            Some("this machine's clock is 3 min ahead of the GPS")
        );
    }

    #[test]
    fn a_report_of_the_gps_that_changes_nothing_shown_asks_for_no_drawing() {
        use crate::gps::tests::{GPS_MS, NOW, fix};
        use sdr_gps::{GpsUpdate, Mode, Place, Sky};
        let mut app = app();
        app.set_wall_clock(NOW);
        assert!(app.on_gps(fix(Mode::ThreeD), GPS_MS));
        // gpsd tells a fix several times a second.
        assert!(!app.on_gps(fix(Mode::ThreeD), GPS_MS));
        assert!(app.on_gps(GpsUpdate::Sky(Sky { used: 7, seen: 11 }), GPS_MS));
        assert!(!app.on_gps(GpsUpdate::Sky(Sky { used: 7, seen: 12 }), GPS_MS));
        assert!(!app.on_gps(GpsUpdate::Connecting("localhost:2947".into()), GPS_MS));
        // Moved: the distances change.
        let moved = GpsUpdate::Fix(sdr_gps::Fix {
            mode: Mode::ThreeD,
            place: Some(Place {
                latitude: 32.82,
                longitude: 34.99,
            }),
            altitude_m: Some(107.8),
            time_unix_ms: None,
        });
        assert!(app.on_gps(moved, GPS_MS));
        assert!(app.on_gps(fix(Mode::NoFix), GPS_MS));
    }

    fn app_on_the_log() -> App {
        use crate::log::tests::event;
        let mut app = app();
        app.screen = Screen::Log;
        app.log.on_events([
            event(100, 50, 100.0, 20.0),
            event(200, 10, 300.0, 9.0),
            event(300, 400, 50.0, 30.0),
        ]);
        app
    }

    fn density_map(bins: usize) -> DensityMap {
        use sdr_detect::{Density, DensityConfig};
        let mut density = Density::new(DensityConfig::default());
        if bins > 0 {
            density.push(&sdr_core::SpectrumFrame {
                time: std::time::Duration::ZERO,
                center_hz: 433.92e6,
                sample_rate: 2_400_000,
                power_db: vec![-70.0; bins],
            });
        }
        density.map().clone()
    }

    #[test]
    fn the_density_is_asked_for_while_its_screen_is_open() {
        let mut app = app();
        press(&mut app, KeyCode::Char('4'));
        assert_eq!(app.commands, [Command::WatchDensity(true)]);
        press(&mut app, KeyCode::Char('4'));
        press(&mut app, KeyCode::Right);
        assert_eq!(app.commands.len(), 1);
        press(&mut app, KeyCode::Tab);
        assert_eq!(app.commands[1..], [Command::WatchDensity(false)]);
        press(&mut app, KeyCode::BackTab);
        assert_eq!(app.commands[2..], [Command::WatchDensity(true)]);
    }

    #[test]
    fn the_density_screen_has_the_spectrums_keys_and_m_starts_it_afresh() {
        let mut app = app();
        press(&mut app, KeyCode::Char('4'));
        app.commands.clear();
        press(&mut app, KeyCode::Right);
        press(&mut app, KeyCode::Char('+'));
        assert!(app.spectrum.cursor.is_some());
        assert_eq!(app.spectrum.magnification(), 2);
        press(&mut app, KeyCode::Esc);
        assert!(app.spectrum.cursor.is_none() && !app.quit);
        app.on_density(density_map(8));
        assert!(app.density.is_some());
        press(&mut app, KeyCode::Char('m'));
        assert_eq!(app.density, None);
        assert_eq!(app.commands, [Command::ResetDensity]);
        // A map of nothing, on its way when the reset came, is no map.
        app.on_density(density_map(0));
        assert_eq!(app.density, None);
    }

    #[test]
    fn a_paused_picture_keeps_its_density() {
        let mut app = app();
        press(&mut app, KeyCode::Char('4'));
        app.on_density(density_map(8));
        press(&mut app, KeyCode::Char(' '));
        app.on_density(density_map(16));
        assert_eq!(app.density.as_ref().map(|map| map.bins), Some(8));
        press(&mut app, KeyCode::Char(' '));
        app.on_density(density_map(16));
        assert_eq!(app.density.as_ref().map(|map| map.bins), Some(16));
    }

    #[test]
    fn channel_keys_select_change_the_time_scale_and_tune() {
        use crate::log::tests::event;
        let mut app = app();
        app.on_events(vec![
            event(100, 50, 100.0, 20.0),
            event(200, 10, 300.0, 20.0),
        ]);
        // The log has them too.
        assert_eq!(app.log.rows().len(), 2);
        press(&mut app, KeyCode::Char('2'));
        press(&mut app, KeyCode::Enter);
        assert!(app.commands.is_empty());
        press(&mut app, KeyCode::Down);
        press(&mut app, KeyCode::End);
        assert_eq!(app.channels.selected_row(), Some(1));
        press(&mut app, KeyCode::Char('-'));
        assert_eq!(app.channels.seconds_per_column(), 10);
        press(&mut app, KeyCode::Char('+'));
        assert_eq!(app.channels.seconds_per_column(), 1);
        // Neither the spectrum's zoom nor the log's filter moved.
        assert_eq!(app.spectrum.magnification(), 1);
        assert_eq!(app.log.min_above_db(), 10.0);
        press(&mut app, KeyCode::Esc);
        assert!(app.channels.selected().is_none() && !app.quit);
        press(&mut app, KeyCode::Home);
        press(&mut app, KeyCode::Enter);
        // In the band already: shown there, not tuned to.
        assert!(app.commands.is_empty());
        assert_eq!(app.screen, Screen::Spectrum);
    }

    /// Two channels: a burst every 2.04 s at +100 kHz, one every 34 s at
    /// +300 kHz, ten minutes of both.
    fn app_with_rhythms() -> App {
        use crate::log::tests::event;
        let mut app = app();
        let every = |period_ms: u64, khz: f64| {
            let starts = (0..600_000 / period_ms).map(move |turn| turn * period_ms);
            starts.map(move |start| event(start, 300, khz, 20.0))
        };
        app.on_events(every(2040, 100.0).chain(every(34_000, 300.0)).collect());
        app
    }

    #[test]
    fn the_periodicity_screen_shares_the_strips_selection_and_follows_the_period() {
        let mut app = app_with_rhythms();
        press(&mut app, KeyCode::Char('3'));
        assert_eq!(app.delay_scale(), USUAL);
        press(&mut app, KeyCode::Enter);
        assert!(app.commands.is_empty());
        // The first channel repeats within 10 s, the second within 60:
        // each is shown in its own range at once, without a frame.
        press(&mut app, KeyCode::Down);
        assert_eq!(app.channels.selected_row(), Some(0));
        assert_eq!(app.delay_scale(), 1);
        press(&mut app, KeyCode::Down);
        assert_eq!(app.delay_scale(), 2);
        // The selection is the strip's.
        press(&mut app, KeyCode::Char('2'));
        assert_eq!(app.channels.selected_row(), Some(1));
        press(&mut app, KeyCode::Up);
        press(&mut app, KeyCode::Char('3'));
        assert_eq!(app.channels.selected_row(), Some(0));
        assert_eq!(app.delay_scale(), 1);
    }

    #[test]
    fn a_shows_what_cannot_be_heard_and_the_periodicity_walks_through_it() {
        let mut app = app_with_rhythms();
        press(&mut app, KeyCode::Char('2'));
        press(&mut app, KeyCode::Char('a'));
        let notice = app.notice.clone().unwrap();
        assert!(notice.contains("--iq-buffer 0"), "{notice}");
        app.channels.set_telling(true);
        assert_eq!(app.channels.rows().len(), 0);
        press(&mut app, KeyCode::Down);
        assert!(app.channels.selected().is_none());
        press(&mut app, KeyCode::Char('a'));
        assert_eq!(app.channels.rows().len(), 2);
        press(&mut app, KeyCode::Char('a'));
        // Sensors and remotes are what the periodicity is for.
        press(&mut app, KeyCode::Char('3'));
        press(&mut app, KeyCode::Down);
        press(&mut app, KeyCode::Down);
        assert_eq!(app.channels.selected().unwrap().center_hz, 433.3e6);
        // The one selected there has a row here, while it is.
        press(&mut app, KeyCode::Char('2'));
        assert_eq!(app.channels.rows().len(), 1);
        press(&mut app, KeyCode::Esc);
        assert_eq!(app.channels.rows().len(), 0);
        // What X would let go is told of, seen or not.
        press(&mut app, KeyCode::Char('X'));
        let asked = app.notice.clone().unwrap();
        assert!(
            asked.contains("2 channels the app made (2 not shown);"),
            "{asked}"
        );
    }

    #[test]
    fn plus_and_minus_choose_the_delays_until_another_channel_is_selected() {
        let mut app = app_with_rhythms();
        press(&mut app, KeyCode::Char('3'));
        press(&mut app, KeyCode::Down);
        press(&mut app, KeyCode::Char('-'));
        assert_eq!(app.delay_scale(), 2);
        for _ in 0..5 {
            press(&mut app, KeyCode::Char('-'));
        }
        assert_eq!(app.delay_scale(), DELAYS.len() - 1);
        for _ in 0..5 {
            press(&mut app, KeyCode::Char('+'));
        }
        assert_eq!(app.delay_scale(), 0);
        // Neither the strip's scale nor the spectrum's zoom moved.
        assert_eq!(app.channels.seconds_per_column(), 1);
        assert_eq!(app.spectrum.magnification(), 1);
        press(&mut app, KeyCode::Down);
        assert_eq!(app.delay_scale(), 2);
        // Enter shows the channel; Esc lets it go.
        press(&mut app, KeyCode::Char('3'));
        press(&mut app, KeyCode::Esc);
        assert!(app.channels.selected().is_none() && !app.quit);
        press(&mut app, KeyCode::Home);
        press(&mut app, KeyCode::Enter);
        // In the band already: shown there, not tuned to.
        assert!(app.commands.is_empty());
        assert_eq!(app.screen, Screen::Spectrum);
    }

    #[test]
    fn mesh_keys_select_a_node_and_change_the_time_scale() {
        use crate::mesh::tests::{GATE, ME, view};
        let mut app = app();
        app.mesh = view();
        press(&mut app, KeyCode::Char('6'));
        press(&mut app, KeyCode::Down);
        assert_eq!(app.mesh.selected().map(|row| row.num), Some(ME));
        press(&mut app, KeyCode::Down);
        assert_eq!(app.mesh.selected().map(|row| row.num), Some(GATE));
        press(&mut app, KeyCode::End);
        press(&mut app, KeyCode::Home);
        assert_eq!(app.mesh.selected_row(), Some(0));
        press(&mut app, KeyCode::Char('-'));
        assert_eq!(app.mesh.seconds_per_column(), 300);
        press(&mut app, KeyCode::Char('+'));
        assert_eq!(app.mesh.seconds_per_column(), 60);
        // Neither the strip's scale nor the spectrum's zoom moved.
        assert_eq!(app.channels.seconds_per_column(), 1);
        assert_eq!(app.spectrum.magnification(), 1);
        press(&mut app, KeyCode::Esc);
        assert!(app.mesh.selected().is_none() && !app.quit);
        press(&mut app, KeyCode::Char('s'));
        assert_eq!(app.mesh.order(), crate::mesh::Order::Hops);
        press(&mut app, KeyCode::Char('a'));
        assert!(app.mesh.active_only());
        press(&mut app, KeyCode::Char('m'));
        assert_eq!(app.mesh.since(), Some(app.mesh.now()));
        // None of them asked anything of the receiver: no gain, no tuning.
        assert!(app.commands.is_empty());
        // The wall clock moves the pulse along.
        app.set_wall_clock(40_000);
        assert_eq!(app.mesh.now(), 40_000);
        app.on_mesh(MeshUpdate::Lost("refused".into()));
        assert_eq!(app.mesh.link, Link::Lost("refused".into()));
        assert!(app.commands.is_empty());
    }

    #[test]
    fn x_twice_lets_go_of_the_made_channels() {
        use crate::channels::Change;
        use crate::log::tests::event;
        let mut app = app();
        press(&mut app, KeyCode::Char('2'));
        press(&mut app, KeyCode::Char('X'));
        assert!(
            app.notice
                .as_deref()
                .unwrap()
                .starts_with("no silent channel made")
        );
        app.on_events(vec![
            event(100, 50, 100.0, 20.0),
            event(200, 10, 300.0, 20.0),
        ]);
        app.channels.take_changes();
        press(&mut app, KeyCode::Char('X'));
        let asked = app.notice.clone().unwrap();
        assert!(
            asked.starts_with("X again lets go of this band's 2 channels the app made;"),
            "{asked}"
        );
        assert_eq!(app.channels.rows().len(), 2);
        // Any other key calls it off.
        press(&mut app, KeyCode::Down);
        assert_eq!(app.notice, None);
        press(&mut app, KeyCode::Char('X'));
        assert_eq!(app.channels.rows().len(), 2);
        press(&mut app, KeyCode::Char('X'));
        assert!(app.channels.rows().is_empty());
        assert_eq!(
            app.channels.take_changes(),
            [Change::ForgetMade {
                band: (0.0, f64::INFINITY),
                keep: Vec::new()
            }]
        );
        assert_eq!(
            app.done.as_deref(),
            Some("2 channels let go; new signals make new ones")
        );
        // On another screen X is nothing.
        app.on_events(vec![event(100, 50, 100.0, 20.0)]);
        press(&mut app, KeyCode::Char('X'));
        let asked = app.notice.clone().unwrap();
        assert!(
            asked.starts_with("X again lets go of this band's 1 channel the"),
            "{asked}"
        );
        press(&mut app, KeyCode::Char('5'));
        press(&mut app, KeyCode::Char('X'));
        assert_eq!(app.channels.rows().len(), 1);
    }

    #[test]
    fn x_twice_on_the_decoders_erases_the_current_decoder_s_devices() {
        use sdr_decode::bridge::DecoderUpdate;
        let mut app = app();
        app.screen = Screen::Decoders;
        press(&mut app, KeyCode::Char('X'));
        assert_eq!(
            app.notice.as_deref(),
            Some("nothing decoded by rtl_433: nothing to erase")
        );
        app.decoders = crate::decoders::tests::view(200);
        for (id, start_s) in [("3821", 10.0), ("3821", 70.0), ("d7ee1819", 20.0)] {
            let message = crate::decoders::tests::message("Acurite-Tower", id, start_s, &[]);
            app.decoders.on_update(DecoderUpdate::Message(message));
        }
        press(&mut app, KeyCode::Char('X'));
        assert_eq!(
            app.notice.as_deref(),
            Some(
                "X again erases the 2 devices of rtl_433 and their 3 messages; what comes after is caught afresh"
            )
        );
        assert!(app.commands.is_empty());
        press(&mut app, KeyCode::Char('X'));
        assert_eq!(app.decoders.known(), 0);
        assert_eq!(app.commands, [Command::EraseDecoded(Decoder::Rtl433)]);
        assert_eq!(
            app.done.as_deref(),
            Some("2 devices of rtl_433 erased; caught afresh from now")
        );
        // With a database it says so; another key disarms it.
        let message = crate::decoders::tests::message("Acurite-Tower", "3821", 200.0, &[]);
        app.decoders.on_update(DecoderUpdate::Message(message));
        app.decoders.kept = true;
        press(&mut app, KeyCode::Char('X'));
        assert_eq!(
            app.notice.as_deref(),
            Some(
                "X again erases the 1 device of rtl_433 and its 1 message, in the database too; what comes after is caught afresh"
            )
        );
        press(&mut app, KeyCode::Down);
        press(&mut app, KeyCode::Char('X'));
        assert_eq!(app.decoders.known(), 1);
    }

    #[test]
    fn screen_8_shows_the_band_s_decoder_and_a_retune_takes_the_question_back() {
        use crate::decoders::tests::message;
        use sdr_decode::bridge::DecoderUpdate;
        let mut app = app();
        app.screen = Screen::Decoders;
        app.decoders = crate::decoders::tests::view(200);
        for model in ["Toyota", "AIS"] {
            app.on_decoder(DecoderUpdate::Message(message(model, "1", 10.0, &[])));
        }
        let tuned = |app: &mut App, center_hz: f64| {
            let source = SourceInfo {
                center_hz,
                sample_rate: 2_400_000,
                ..app.source.clone()
            };
            app.set_source(source);
        };
        tuned(&mut app, 162e6);
        assert_eq!(app.decoders.decoder(), Decoder::Ais);
        press(&mut app, KeyCode::Char('X'));
        assert!(
            app.notice
                .as_deref()
                .is_some_and(|asked| asked.contains("of AIS"))
        );
        // The band asked for before comes between the two presses: the
        // tyre's rows are in sight now, and it was not asked about them.
        tuned(&mut app, 433.92e6);
        assert_eq!(
            (app.decoders.decoder(), &app.notice),
            (Decoder::Rtl433, &None)
        );
        press(&mut app, KeyCode::Char('X'));
        assert_eq!(app.decoders.known(), 1);
        assert!(app.commands.is_empty());
        press(&mut app, KeyCode::Char('X'));
        assert_eq!(app.commands, [Command::EraseDecoded(Decoder::Rtl433)]);
        tuned(&mut app, 162e6);
        assert_eq!(app.decoders.known(), 1);
        // A channel the user names is that decoder's.
        app.set_frequencies(Frequencies {
            aprs_hz: 144.39e6,
            ..Frequencies::default()
        });
        tuned(&mut app, 144.69e6);
        assert_eq!(app.decoders.decoder(), Decoder::Aprs);
    }

    #[test]
    fn x_twice_on_the_pulse_erases_every_node() {
        let mut app = app();
        app.screen = Screen::Mesh;
        press(&mut app, KeyCode::Char('X'));
        assert_eq!(app.notice.as_deref(), Some("no nodes: nothing to erase"));
        app.mesh = crate::mesh::tests::view();
        press(&mut app, KeyCode::Char('X'));
        assert_eq!(
            app.notice.as_deref(),
            Some(
                "X again erases the 3 nodes and what was heard of them; those heard again come back"
            )
        );
        assert!(app.commands.is_empty());
        press(&mut app, KeyCode::Char('X'));
        assert_eq!(app.mesh.known(), 1);
        assert_eq!(app.commands, [Command::EraseMesh]);
        assert_eq!(
            app.done.as_deref(),
            Some("3 nodes erased; those heard again come back")
        );
        // With a database it says so.
        app.mesh = crate::mesh::tests::view();
        app.mesh.kept = true;
        press(&mut app, KeyCode::Char('X'));
        assert_eq!(
            app.notice.as_deref(),
            Some(
                "X again erases the 3 nodes and what was heard of them, in the database too; those heard again come back"
            )
        );
    }

    #[test]
    fn x_twice_on_the_log_erases_what_has_ended() {
        let mut app = app_on_the_log();
        app.on_open_events(vec![crate::log::tests::event(900, 400, 50.0, 30.0)]);
        press(&mut app, KeyCode::Down);
        app.commands.clear();
        press(&mut app, KeyCode::Char('X'));
        assert_eq!(
            app.notice.as_deref(),
            Some("X again erases the 3 ended events of the log; those on now stay")
        );
        assert!(app.commands.is_empty());
        // The question asked on one screen is not answered on another.
        press(&mut app, KeyCode::Char('2'));
        press(&mut app, KeyCode::Char('5'));
        press(&mut app, KeyCode::Char('X'));
        assert_eq!(app.log.ended(), 3);
        press(&mut app, KeyCode::Char('X'));
        assert_eq!(app.log.ended(), 0);
        assert_eq!(app.log.rows().len(), 1);
        assert_eq!(app.commands, [Command::EraseEvents]);
        assert_eq!(app.done.as_deref(), Some("3 events erased"));
        // The picture of the row that was selected went with it.
        assert!(app.picture().is_none());
        press(&mut app, KeyCode::Char('X'));
        assert_eq!(
            app.notice.as_deref(),
            Some("the log has no ended events: nothing to erase")
        );
        // With a database it says so.
        app.log.set_clock(crate::log::WallClock {
            stream_start: crate::log::tests::noon(),
            utc_offset_s: 0,
        });
        app.on_events(vec![crate::log::tests::event(100, 50, 100.0, 20.0)]);
        press(&mut app, KeyCode::Char('X'));
        let asked = app.notice.clone().unwrap();
        assert!(
            asked.contains("1 ended events of the log, in the database too;"),
            "{asked}"
        );
    }

    #[test]
    fn log_keys_select_filter_and_sort() {
        let mut app = app_on_the_log();
        press(&mut app, KeyCode::Down);
        assert_eq!(app.log.selected(), Some(0));
        press(&mut app, KeyCode::Down);
        press(&mut app, KeyCode::Down);
        assert_eq!(app.log.selected(), Some(1));
        press(&mut app, KeyCode::Home);
        assert_eq!(app.log.selected(), Some(0));
        press(&mut app, KeyCode::End);
        assert_eq!(app.log.selected(), Some(1));
        press(&mut app, KeyCode::PageUp);
        assert_eq!(app.log.selected(), Some(0));
        press(&mut app, KeyCode::Char('-'));
        assert_eq!(app.log.min_above_db(), 9.0);
        assert_eq!(app.log.rows().len(), 3);
        press(&mut app, KeyCode::Char('+'));
        press(&mut app, KeyCode::Char('='));
        assert_eq!(app.log.min_above_db(), 11.0);
        press(&mut app, KeyCode::Char('s'));
        assert_eq!(app.log.sort(), crate::log::Sort::Level);
        // The spectrum's zoom did not move.
        assert_eq!(app.spectrum.magnification(), 1);
    }

    #[test]
    fn n_on_the_log_shows_only_the_new_events_with_a_database() {
        use crate::log::WallClock;
        use crate::log::tests::event;
        let mut app = app_on_the_log();
        // Without the database nothing is judged: no filter, a word why.
        press(&mut app, KeyCode::Char('n'));
        assert!(!app.log.only_new());
        let notice = app.notice.take().unwrap();
        assert!(notice.contains("event database"), "{notice}");
        app.log.set_clock(WallClock {
            stream_start: std::time::UNIX_EPOCH,
            utc_offset_s: 0,
        });
        app.log.on_events([Event {
            novelty: Some(sdr_detect::Verdict::New),
            ..event(400, 40, 200.0, 20.0)
        }]);
        press(&mut app, KeyCode::Char('n'));
        assert!(app.log.only_new());
        assert_eq!(app.log.rows().len(), 1);
        assert_eq!(app.notice, None);
        press(&mut app, KeyCode::Char('n'));
        assert_eq!(app.log.rows().len(), 3);
    }

    #[test]
    fn space_on_the_panorama_sweeps_its_range_and_again_stops_it() {
        let mut app = app();
        press(&mut app, KeyCode::Char('7'));
        press(&mut app, KeyCode::Char(' '));
        assert_eq!(app.commands, [Command::Sweep(Some((430e6, 440e6)))]);
        // Sweeping is what the reader says.
        assert!(!app.panorama.sweeping());
        app.on_sweep(Some((430e6, 440e6)));
        assert!(app.panorama.sweeping());
        app.commands.clear();
        press(&mut app, KeyCode::Char(' '));
        assert_eq!(app.commands, [Command::Sweep(None)]);
        app.on_sweep(None);
        assert!(!app.panorama.sweeping());
        // A sweep begun elsewhere (`--sweep`) brings its range.
        app.on_sweep(Some((915e6, 921e6)));
        assert_eq!(app.panorama.range(), (915e6, 921e6));
    }

    #[test]
    fn f_on_the_panorama_takes_a_range_typed_in_megahertz() {
        let mut app = app();
        press(&mut app, KeyCode::Char('7'));
        press(&mut app, KeyCode::Char('f'));
        for key in "902-928".chars() {
            press(&mut app, KeyCode::Char(key));
        }
        assert_eq!(app.input.as_deref(), Some("902-928"));
        press(&mut app, KeyCode::Enter);
        assert_eq!(app.panorama.range(), (902e6, 928e6));
        // Not sweeping: `s` sweeps it.
        assert!(app.commands.is_empty());
        // Sweeping: the new range at once.
        app.on_sweep(Some((902e6, 928e6)));
        press(&mut app, KeyCode::Char('f'));
        for key in "430M-440M".chars() {
            press(&mut app, KeyCode::Char(key));
        }
        press(&mut app, KeyCode::Enter);
        assert_eq!(app.commands, [Command::Sweep(Some((430e6, 440e6)))]);
        // What is not a range is said so.
        press(&mut app, KeyCode::Char('f'));
        type_keys(&mut app, "440-430");
        press(&mut app, KeyCode::Enter);
        assert_eq!(
            app.notice.as_deref(),
            Some("not a range: 440-430 (try 430-440)")
        );
        assert_eq!(app.panorama.range(), (430e6, 440e6));
        // A frequency on the spectrum takes no dash.
        press(&mut app, KeyCode::Char('1'));
        press(&mut app, KeyCode::Char('f'));
        press(&mut app, KeyCode::Char('-'));
        assert_eq!(app.input.as_deref(), Some(""));
    }

    #[test]
    fn a_frequency_typed_on_the_panorama_ends_the_sweep_there() {
        let mut app = app();
        press(&mut app, KeyCode::Char('7'));
        app.on_sweep(Some((430e6, 440e6)));
        type_keys(&mut app, "f162");
        press(&mut app, KeyCode::Enter);
        assert_eq!(app.commands, [Command::Tune(162e6)]);
        assert_eq!(app.screen, Screen::Spectrum);
    }

    #[test]
    fn brackets_on_the_panorama_step_through_the_bands() {
        let mut app = app();
        press(&mut app, KeyCode::Char('7'));
        assert_eq!(app.panorama.range(), (430e6, 440e6));
        press(&mut app, KeyCode::Char(']'));
        assert_eq!(app.panorama.range(), (433.05e6, 434.79e6));
        press(&mut app, KeyCode::Char('['));
        press(&mut app, KeyCode::Char('['));
        assert_eq!(app.panorama.range(), (406.1e6, 470e6));
        assert!(app.commands.is_empty());
        app.on_sweep(Some((406.1e6, 470e6)));
        press(&mut app, KeyCode::Char(']'));
        assert_eq!(app.commands, [Command::Sweep(Some((430e6, 440e6)))]);
    }

    #[test]
    fn enter_on_the_panorama_listens_at_the_cursor() {
        let mut app = app();
        press(&mut app, KeyCode::Char('7'));
        press(&mut app, KeyCode::Enter);
        assert!(app.commands.is_empty());
        assert_eq!(
            app.notice.as_deref(),
            Some("put the cursor where to listen first: ← →")
        );
        press(&mut app, KeyCode::Right);
        app.on_key(KeyEvent::new(KeyCode::Left, KeyModifiers::SHIFT));
        press(&mut app, KeyCode::Enter);
        // In the receiver's band: nothing to tune.
        assert!(app.commands.is_empty());
        assert_eq!(app.screen, Screen::Spectrum);
        // Esc puts the cursor away.
        press(&mut app, KeyCode::Char('7'));
        press(&mut app, KeyCode::Esc);
        assert_eq!(app.panorama.cursor(), None);
        assert!(!app.quit);
    }

    #[test]
    fn pieces_fill_the_panorama_and_m_starts_it_afresh() {
        use crate::panorama::tests::hop;
        let mut app = app();
        app.on_hops(vec![hop(0, 0, 430.0, Some((431.0, -40.0)), 0.1)]);
        assert!(app.panorama.max_hold().iter().any(Option::is_some));
        press(&mut app, KeyCode::Char('7'));
        press(&mut app, KeyCode::Char('m'));
        assert!(app.panorama.max_hold().iter().all(Option::is_none));
    }

    #[test]
    fn escape_on_the_log_lets_the_list_go_and_never_quits() {
        let mut app = app_on_the_log();
        press(&mut app, KeyCode::Down);
        press(&mut app, KeyCode::Esc);
        assert_eq!(app.log.selected(), None);
        press(&mut app, KeyCode::Esc);
        assert!(!app.quit);
    }

    #[test]
    fn enter_on_a_log_row_tunes_to_the_event_and_shows_the_spectrum() {
        let mut app = app_on_the_log();
        press(&mut app, KeyCode::Enter);
        assert!(app.commands.is_empty());
        assert_eq!(app.screen, Screen::Log);
        press(&mut app, KeyCode::Down);
        press(&mut app, KeyCode::Down);
        app.commands.clear();
        press(&mut app, KeyCode::Enter);
        assert!(app.commands.is_empty(), "in the band already");
        assert_eq!(app.screen, Screen::Spectrum);
        app.on_frame(frame(), Levels::default());
        let cursor = app.spectrum.cursor.expect("a cursor");
        let at = (433.1e6 - 433.92e6) / 2.4e6 + 0.5;
        assert!((cursor - at).abs() < 1e-6, "{cursor}");
    }

    #[test]
    fn w_on_a_log_row_asks_for_the_events_samples() {
        use crate::log::tests::{event, noon};
        let mut app = app();
        app.screen = Screen::Log;
        app.log.set_clock(crate::log::WallClock {
            stream_start: noon(),
            utc_offset_s: 0,
        });
        app.log.on_events([event(300, 400, 50.0, 30.0)]);
        let hour = std::time::Duration::from_secs(3600);
        app.log
            .load_history([(noon() - hour, event(50, 10, 700.0, 40.0))]);
        press(&mut app, KeyCode::Char('w'));
        assert!(app.commands.is_empty());
        assert_eq!(app.notice.as_deref(), Some("select an event first: ↑ ↓"));
        press(&mut app, KeyCode::Down);
        assert_eq!(app.notice, None);
        app.commands.clear();
        press(&mut app, KeyCode::Char('w'));
        assert_eq!(app.commands, [Command::SaveIq(event(300, 400, 50.0, 30.0))]);
        // The list stays held, for the next one.
        assert_eq!(app.log.selected(), Some(0));
        // What the database remembers of an earlier run has no samples.
        app.commands.clear();
        press(&mut app, KeyCode::End);
        press(&mut app, KeyCode::Char('w'));
        assert!(app.commands.is_empty());
        assert_eq!(
            app.notice.as_deref(),
            Some("an earlier run's samples are gone")
        );
    }

    #[test]
    fn exclamation_on_the_strip_alerts_on_the_selected_channel() {
        use crate::log::tests::event;
        let mut app = app();
        app.channels = ChannelsView::new(vec![sdr_detect::Channel {
            name: Some("LPD 17".into()),
            center_hz: 433.475e6,
            width_hz: 12.5e3,
            hidden: false,
            mode: None,
        }]);
        app.on_events(vec![event(100, 50, 100.0, 20.0)]);
        press(&mut app, KeyCode::Char('2'));
        press(&mut app, KeyCode::Char('!'));
        assert!(app.commands.is_empty());
        assert_eq!(app.notice.as_deref(), Some("select a channel first: ↑ ↓"));
        // The made channel, 433.100 MHz and 10 kHz: by its frequency.
        press(&mut app, KeyCode::Home);
        press(&mut app, KeyCode::Char('!'));
        let made = Rule {
            name: "433.100 MHz".into(),
            low_hz: 433.095e6,
            high_hz: 433.105e6,
            min_duration: Duration::ZERO,
            min_above_db: 10.0,
            record: false,
        };
        assert_eq!(app.commands, [Command::AddRule(made.clone())]);
        assert_eq!(
            app.done.as_deref(),
            Some("alert on 433.100 MHz for this run: there is no alerts file")
        );
        // Again: it goes.
        app.commands.clear();
        press(&mut app, KeyCode::Char('!'));
        assert_eq!(app.commands, [Command::RemoveRule(made)]);
        assert_eq!(
            app.done.as_deref(),
            Some("alert on 433.100 MHz removed for this run: there is no alerts file")
        );
        assert!(app.alerts.rules().is_empty());
        // A named one by its name.
        app.commands.clear();
        press(&mut app, KeyCode::End);
        press(&mut app, KeyCode::Char('!'));
        press(&mut app, KeyCode::Home);
        press(&mut app, KeyCode::Char('!'));
        match &app.commands[0] {
            Command::AddRule(rule) => {
                assert_eq!(rule.name, "LPD 17");
                assert_eq!((rule.low_hz, rule.high_hz), (433.46875e6, 433.48125e6));
            }
            other => panic!("{other:?}"),
        }
        assert_eq!(app.alerts.rules().len(), 2);
    }

    #[test]
    fn exclamation_in_the_log_alerts_on_the_selected_events_band() {
        let mut app = app_on_the_log();
        app.alerts = AlertsView::new(Vec::new(), true);
        press(&mut app, KeyCode::Char('!'));
        assert_eq!(app.notice.as_deref(), Some("select an event first: ↑ ↓"));
        // The newest first: 433.050 MHz, 5 kHz wide; a rule is 10 at least.
        press(&mut app, KeyCode::Down);
        // Selecting it asked for its picture.
        app.commands.clear();
        press(&mut app, KeyCode::Char('!'));
        let rule = Rule {
            name: "433.050 MHz".into(),
            low_hz: 433.045e6,
            high_hz: 433.055e6,
            min_duration: Duration::ZERO,
            min_above_db: 10.0,
            record: false,
        };
        assert_eq!(app.commands, [Command::AddRule(rule.clone())]);
        assert_eq!(
            app.done.as_deref(),
            Some("alert on 433.050 MHz added to the alerts file")
        );
        // Again: it goes.
        press(&mut app, KeyCode::Char('!'));
        assert_eq!(
            app.done.as_deref(),
            Some("alert on 433.050 MHz removed from the alerts file")
        );
        assert_eq!(
            app.alerts.take_changes(),
            [Change::Made(rule.clone()), Change::Removed(rule)]
        );
    }

    /// The strip with its one channel, "LPD 17", selected, and a file for
    /// rules.
    fn app_on_the_strip() -> App {
        let mut app = app();
        app.channels = ChannelsView::new(vec![sdr_detect::Channel {
            name: Some("LPD 17".into()),
            center_hz: 433.475e6,
            width_hz: 12.5e3,
            hidden: false,
            mode: None,
        }]);
        app.alerts = AlertsView::new(Vec::new(), true);
        press(&mut app, KeyCode::Char('2'));
        press(&mut app, KeyCode::End);
        app
    }

    /// The case found on the device: a rule made with `!` in the log, of
    /// an event 18.8 kHz wide, and the channel beside it 11.7 kHz wide; a
    /// rule over a whole band written by hand; a channel inside both.
    fn app_with_rules_not_of_a_channel_s_band() -> (App, Rule, Rule) {
        let mut app = app();
        let channel = |center_hz: f64, width_hz| sdr_detect::Channel {
            name: None,
            center_hz,
            width_hz,
            hidden: false,
            mode: None,
        };
        app.channels = ChannelsView::new(vec![
            channel(913.836e6, 11.7e3),
            channel(913.849e6, 10e3),
            channel(915.0e6, 10e3),
        ]);
        let rule = |name: &str, low_hz, high_hz| Rule {
            name: name.into(),
            low_hz,
            high_hz,
            min_duration: Duration::ZERO,
            min_above_db: 10.0,
            record: false,
        };
        let logged = rule("913.835 MHz", 913.8256e6, 913.8444e6);
        let band = rule("US 915", 902e6, 928e6);
        app.alerts = AlertsView::new(vec![logged.clone(), band.clone()], true);
        press(&mut app, KeyCode::Char('2'));
        press(&mut app, KeyCode::Home);
        (app, logged, band)
    }

    #[test]
    fn exclamation_on_a_channel_inside_a_rule_s_band_removes_the_narrow_rule_first() {
        let (mut app, logged, band) = app_with_rules_not_of_a_channel_s_band();
        assert_eq!(app.channels.selected().unwrap().center_hz, 913.836e6);
        press(&mut app, KeyCode::Char('!'));
        assert_eq!(app.commands, [Command::RemoveRule(logged.clone())]);
        assert_eq!(
            app.done.as_deref(),
            Some("alert on 913.835 MHz removed from the alerts file")
        );
        assert_eq!(app.alerts.rules(), std::slice::from_ref(&band));
        // The channel is still in the wide band's rule: asked first, as it
        // watches the other channels too.
        app.commands.clear();
        press(&mut app, KeyCode::Char('!'));
        assert!(app.commands.is_empty());
        assert_eq!(
            app.notice.as_deref(),
            Some("! again removes the alert on US 915: it watches 2 other channels too")
        );
        press(&mut app, KeyCode::Char('!'));
        assert_eq!(app.commands, [Command::RemoveRule(band.clone())]);
        assert!(app.alerts.rules().is_empty());
        assert_eq!(
            app.alerts.take_changes(),
            [Change::Removed(logged), Change::Removed(band)]
        );
        // Then `!` makes the channel's own.
        app.commands.clear();
        press(&mut app, KeyCode::Char('!'));
        assert!(
            matches!(&app.commands[..], [Command::AddRule(rule)] if rule.name == "913.836 MHz")
        );
    }

    #[test]
    fn r_on_a_channel_inside_a_rule_s_band_records_with_the_narrow_rule() {
        let (mut app, logged, _) = app_with_rules_not_of_a_channel_s_band();
        press(&mut app, KeyCode::Char('R'));
        press(&mut app, KeyCode::Char('R'));
        let recording = Rule {
            record: true,
            ..logged
        };
        assert_eq!(app.commands, [Command::RecordRule(recording)]);
        // On the channel beside it only the wide band's rule is found.
        app.commands.clear();
        press(&mut app, KeyCode::Down);
        press(&mut app, KeyCode::Char('R'));
        let notice = app.notice.clone().unwrap();
        assert!(
            notice.starts_with("R again records the signals of US 915"),
            "{notice}"
        );
    }

    #[test]
    fn exclamation_in_the_log_finds_a_rule_by_the_event_s_centre() {
        use crate::log::tests::event;
        let (mut app, logged, _) = app_with_rules_not_of_a_channel_s_band();
        // 433 MHz + 480.835 MHz: the event the rule was made of, 5 kHz wide now.
        app.log.on_events([event(100, 50, 480_835.0, 20.0)]);
        press(&mut app, KeyCode::Char('5'));
        press(&mut app, KeyCode::Down);
        press(&mut app, KeyCode::Char('!'));
        // After the selection's picture.
        assert_eq!(app.commands.last(), Some(&Command::RemoveRule(logged)));
    }

    #[test]
    fn n_on_the_strip_shows_only_the_channels_with_something_new_with_a_database() {
        use crate::log::WallClock;
        use crate::log::tests::event;
        let mut app = app_on_the_strip();
        app.on_events(vec![Event {
            novelty: Some(sdr_detect::Verdict::New),
            ..event(100, 40, 600.0, 20.0)
        }]);
        assert_eq!(app.channels.rows().len(), 2);
        press(&mut app, KeyCode::Char('n'));
        assert!(!app.channels.only_new());
        let notice = app.notice.take().unwrap();
        assert!(notice.contains("event database"), "{notice}");
        app.log.set_clock(WallClock {
            stream_start: std::time::UNIX_EPOCH,
            utc_offset_s: 0,
        });
        press(&mut app, KeyCode::Char('n'));
        assert!(app.channels.only_new());
        assert_eq!(app.channels.rows().len(), 1);
        press(&mut app, KeyCode::Char('n'));
        assert_eq!(app.channels.rows().len(), 2);
    }

    #[test]
    fn r_twice_makes_a_channel_s_alert_record_and_once_stops_it() {
        let mut app = app_on_the_strip();
        press(&mut app, KeyCode::Char('R'));
        assert_eq!(
            app.notice.as_deref(),
            Some("no alert on this channel: ! makes one")
        );
        press(&mut app, KeyCode::Char('!'));
        app.commands.clear();
        press(&mut app, KeyCode::Char('R'));
        assert!(app.commands.is_empty());
        assert_eq!(
            app.notice.as_deref(),
            Some(
                "R again records the signals of LPD 17: their own band, from 1 s before to 1 s after"
            )
        );
        // Another key in between: asked again.
        press(&mut app, KeyCode::Char('+'));
        press(&mut app, KeyCode::Char('R'));
        assert!(app.commands.is_empty());
        press(&mut app, KeyCode::Char('R'));
        let rule = app.alerts.rules()[0].clone();
        assert!(rule.record);
        assert_eq!(app.commands, [Command::RecordRule(rule.clone())]);
        assert_eq!(
            app.done.as_deref(),
            Some("alert on LPD 17 records: record = true in the alerts file")
        );
        // Once stops it, at once.
        app.commands.clear();
        press(&mut app, KeyCode::Char('R'));
        let quiet = Rule {
            record: false,
            ..rule.clone()
        };
        assert_eq!(app.commands, [Command::RecordRule(quiet.clone())]);
        assert_eq!(app.alerts.rules(), std::slice::from_ref(&quiet));
        assert_eq!(
            app.alerts.take_changes(),
            [
                Change::Made(quiet.clone()),
                Change::Record(rule),
                Change::Record(quiet)
            ]
        );
    }

    #[test]
    fn r_without_a_selected_channel_asks_for_one() {
        let mut app = app();
        press(&mut app, KeyCode::Char('2'));
        press(&mut app, KeyCode::Char('R'));
        assert_eq!(app.notice.as_deref(), Some("select a channel first: ↑ ↓"));
    }

    #[test]
    fn selecting_a_log_row_asks_for_its_picture_once() {
        use crate::fragment::tests::fragment;
        use crate::log::tests::event;
        let mut app = app_on_the_log();
        assert_eq!(app.picture(), None);
        press(&mut app, KeyCode::Down);
        // The newest row is selected first.
        let newest = event(300, 400, 50.0, 30.0);
        assert_eq!(app.commands, [Command::Picture(newest.clone())]);
        assert_eq!(app.picture(), Some(&Picture::Waiting));
        // A key that leaves the selection where it is asks for nothing.
        press(&mut app, KeyCode::Home);
        assert_eq!(app.commands.len(), 1);
        app.on_picture(&newest, Some(fragment()));
        assert_eq!(app.picture(), Some(&Picture::Ready(fragment())));
        // The next row: its own picture, and the old one is put away.
        press(&mut app, KeyCode::Down);
        let older = event(100, 50, 100.0, 20.0);
        assert_eq!(app.commands[1], Command::Picture(older.clone()));
        assert_eq!(app.picture(), Some(&Picture::Waiting));
        // A picture that comes late, for a row already left, is dropped.
        app.on_picture(&newest, Some(fragment()));
        assert_eq!(app.picture(), Some(&Picture::Waiting));
        app.on_picture(&older, None);
        assert_eq!(app.picture(), Some(&Picture::Gone));
        press(&mut app, KeyCode::Esc);
        assert_eq!(app.picture(), None);
        assert_eq!(app.commands.len(), 2);
    }

    #[test]
    fn a_row_of_an_earlier_run_has_no_picture_to_ask_for() {
        use crate::log::tests::{event, noon};
        let mut app = app();
        app.screen = Screen::Log;
        app.log.load_history([(noon(), event(50, 10, 700.0, 40.0))]);
        press(&mut app, KeyCode::Down);
        assert!(app.commands.is_empty());
        assert_eq!(app.picture(), Some(&Picture::Gone));
    }

    #[test]
    fn a_key_puts_away_what_was_done_as_it_does_a_notice() {
        let mut app = app();
        app.done = Some("IQ saved".into());
        press(&mut app, KeyCode::Char('5'));
        assert_eq!(app.done, None);
    }

    #[test]
    fn starts_on_the_spectrum() {
        let app = app();
        assert_eq!(app.screen, Screen::Spectrum);
        assert!(!app.help && !app.quit);
    }

    #[test]
    fn digits_open_their_screens() {
        let mut app = app();
        for screen in Screen::ALL {
            press(&mut app, KeyCode::Char(char::from(b'0' + screen.key())));
            assert_eq!(app.screen, screen);
        }
        press(&mut app, KeyCode::Char('9'));
        press(&mut app, KeyCode::Char('0'));
        assert_eq!(app.screen, Screen::Decoders);
    }

    #[test]
    fn tab_walks_forward_and_back_around_the_ends() {
        let mut app = app();
        press(&mut app, KeyCode::Tab);
        assert_eq!(app.screen, Screen::Channels);
        press(&mut app, KeyCode::BackTab);
        press(&mut app, KeyCode::BackTab);
        assert_eq!(app.screen, Screen::Decoders);
        press(&mut app, KeyCode::Tab);
        assert_eq!(app.screen, Screen::Spectrum);
    }

    #[test]
    fn question_mark_toggles_help_and_escape_closes_it_first() {
        let mut app = app();
        press(&mut app, KeyCode::Char('?'));
        assert!(app.help);
        press(&mut app, KeyCode::Char('?'));
        assert!(!app.help);
        press(&mut app, KeyCode::Char('?'));
        press(&mut app, KeyCode::Esc);
        assert!(!app.help && !app.quit);
        press(&mut app, KeyCode::Esc);
        assert!(!app.quit);
        press(&mut app, KeyCode::Char('q'));
        assert!(app.quit);
    }

    #[test]
    fn spectrum_keys_move_the_cursor_pause_and_reset() {
        let mut app = app();
        press(&mut app, KeyCode::Right);
        assert_eq!(app.spectrum.cursor, Some(0.5));
        press(&mut app, KeyCode::Right);
        assert_eq!(app.spectrum.cursor, Some(0.505));
        app.on_key(KeyEvent::new(KeyCode::Left, KeyModifiers::SHIFT));
        assert_eq!(app.spectrum.cursor, Some(0.455));
        press(&mut app, KeyCode::Char(' '));
        assert!(app.spectrum.paused);
        press(&mut app, KeyCode::Char(' '));
        assert!(!app.spectrum.paused);
        // Escape puts the cursor away.
        press(&mut app, KeyCode::Esc);
        assert_eq!(app.spectrum.cursor, None);
        assert!(!app.quit);
    }

    fn frame() -> sdr_core::SpectrumFrame {
        sdr_core::SpectrumFrame {
            time: std::time::Duration::ZERO,
            center_hz: 433.92e6,
            sample_rate: 2_400_000,
            power_db: vec![-90.0; 2048],
        }
    }

    fn type_keys(app: &mut App, keys: &str) {
        for c in keys.chars() {
            press(app, KeyCode::Char(c));
        }
    }

    #[test]
    fn f_takes_a_frequency_and_enter_tunes_to_it() {
        let mut app = app();
        type_keys(&mut app, "f144.8M");
        assert_eq!(app.input.as_deref(), Some("144.8M"));
        // While typing, the digits do not switch screens and q does not quit.
        press(&mut app, KeyCode::Char('q'));
        assert_eq!(app.screen, Screen::Spectrum);
        assert!(!app.quit);
        press(&mut app, KeyCode::Backspace);
        press(&mut app, KeyCode::Char('M'));
        press(&mut app, KeyCode::Enter);
        assert_eq!(app.input, None);
        assert_eq!(app.commands, [Command::Tune(144.8e6)]);
    }

    #[test]
    fn a_frequency_typed_without_a_unit_is_in_megahertz() {
        let mut app = app();
        type_keys(&mut app, "f433.92");
        press(&mut app, KeyCode::Enter);
        assert_eq!(app.commands, [Command::Tune(433.92e6)]);
    }

    #[test]
    fn escape_cancels_typing_and_nonsense_is_reported_until_the_next_key() {
        let mut app = app();
        type_keys(&mut app, "f100M");
        press(&mut app, KeyCode::Esc);
        assert_eq!(app.input, None);
        assert!(app.commands.is_empty() && !app.quit);

        type_keys(&mut app, "f1.2.3");
        press(&mut app, KeyCode::Enter);
        assert!(app.commands.is_empty());
        assert_eq!(app.notice.as_deref(), Some("not a frequency: 1.2.3"));
        press(&mut app, KeyCode::Left);
        assert_eq!(app.notice, None);

        type_keys(&mut app, "f");
        press(&mut app, KeyCode::Enter);
        assert!(app.commands.is_empty());
        assert_eq!(app.notice, None);
    }

    #[test]
    fn brackets_move_the_centre_by_half_of_what_is_visible() {
        let mut app = app();
        press(&mut app, KeyCode::Char(']'));
        assert!(
            app.commands.is_empty(),
            "nothing to move before the first frame"
        );
        app.spectrum
            .on_frame(frame(), sdr_detect::Levels::default());
        press(&mut app, KeyCode::Char(']'));
        press(&mut app, KeyCode::Char('+'));
        press(&mut app, KeyCode::Char('['));
        assert_eq!(
            app.commands,
            [Command::Tune(435.12e6), Command::Tune(433.32e6)]
        );
    }

    fn frame_at(center_hz: f64) -> sdr_core::SpectrumFrame {
        sdr_core::SpectrumFrame {
            center_hz,
            ..frame()
        }
    }

    /// An app whose spectrum shows the band, its cursor at `cursor`.
    fn app_with_cursor(cursor: f64) -> App {
        let mut app = app();
        app.on_frame(frame(), sdr_detect::Levels::default());
        app.spectrum.cursor = Some(cursor);
        app
    }

    #[test]
    fn past_the_edge_the_cursor_goes_on_in_the_next_band() {
        let mut app = app_with_cursor(0.998);
        // The press that reaches the edge stops there.
        press(&mut app, KeyCode::Right);
        assert_eq!(app.spectrum.cursor, Some(1.0));
        assert!(app.commands.is_empty());
        press(&mut app, KeyCode::Right);
        assert_eq!(app.commands, [Command::Tune(436.32e6)]);
        // Until the new band is seen nothing moves, and no key held down
        // asks again.
        press(&mut app, KeyCode::Right);
        app.on_frame(frame(), sdr_detect::Levels::default());
        assert_eq!(app.commands.len(), 1);
        assert_eq!(app.spectrum.cursor, Some(1.0));
        app.on_frame(frame_at(436.32e6), sdr_detect::Levels::default());
        assert_eq!(app.spectrum.cursor, Some(0.0));
        press(&mut app, KeyCode::Right);
        assert_eq!(app.spectrum.cursor, Some(0.005));
        // And back.
        app.commands.clear();
        press(&mut app, KeyCode::Left);
        press(&mut app, KeyCode::Left);
        assert_eq!(app.commands, [Command::Tune(433.92e6)]);
        app.on_frame(frame(), sdr_detect::Levels::default());
        assert_eq!(app.spectrum.cursor, Some(1.0));
    }

    #[test]
    fn zoomed_in_the_view_slides_before_the_receiver_is_retuned() {
        let mut app = app_with_cursor(0.5);
        press(&mut app, KeyCode::Char('+'));
        app.spectrum.cursor = Some(1.0);
        press(&mut app, KeyCode::Right);
        assert!(app.commands.is_empty());
        assert_eq!(app.spectrum.cursor, Some(0.5));
        app.spectrum.cursor = Some(1.0);
        press(&mut app, KeyCode::Right);
        // By the whole band: its edge is the next one's.
        assert_eq!(app.commands, [Command::Tune(436.32e6)]);
        app.on_frame(frame_at(436.32e6), sdr_detect::Levels::default());
        assert_eq!(app.spectrum.cursor, Some(0.0));
        let latest = app.spectrum.latest().unwrap();
        assert_eq!(app.spectrum.hz(latest, 0.0), 435.12e6);
    }

    #[test]
    fn a_band_refused_leaves_the_cursor_at_the_edge_to_ask_again() {
        let mut app = app_with_cursor(1.0);
        press(&mut app, KeyCode::Right);
        app.on_notice("not supported: a recording cannot be retuned".into());
        assert!(app.notice.is_some());
        app.on_frame(frame(), sdr_detect::Levels::default());
        assert_eq!(app.spectrum.cursor, Some(1.0));
        press(&mut app, KeyCode::Right);
        assert_eq!(app.commands.len(), 2);
    }

    #[test]
    fn a_tune_elsewhere_is_not_taken_for_the_next_band() {
        let mut app = app_with_cursor(1.0);
        press(&mut app, KeyCode::Right);
        press(&mut app, KeyCode::Char('['));
        app.on_frame(frame_at(436.32e6), sdr_detect::Levels::default());
        assert_eq!(app.spectrum.cursor, Some(0.5));
    }

    #[test]
    fn a_paused_spectrum_ends_at_its_edge() {
        let mut app = app_with_cursor(1.0);
        press(&mut app, KeyCode::Char(' '));
        press(&mut app, KeyCode::Right);
        assert!(app.commands.is_empty());
        assert_eq!(app.spectrum.cursor, Some(1.0));
    }

    #[test]
    fn the_sound_stays_on_its_frequency_over_the_edge() {
        let mut app = app_with_cursor(1.0);
        press(&mut app, KeyCode::Char('l'));
        app.commands.clear();
        press(&mut app, KeyCode::Right);
        app.on_frame(frame_at(436.32e6), sdr_detect::Levels::default());
        assert_eq!(app.commands, [Command::Tune(436.32e6)]);
        assert_eq!(app.listening().map(|listen| listen.hz), Some(435.12e6));
        press(&mut app, KeyCode::Right);
        assert_eq!(listens(&app), [Some((435.132e6, Mode::Nfm))]);
    }

    fn app_decoding() -> App {
        let mut app = app();
        app.decoders.link = decoders::Link::Starting;
        app
    }

    #[test]
    fn d_on_the_spectrum_has_rtl_433_hear_around_the_cursor() {
        let mut app = app_decoding();
        app.spectrum
            .on_frame(frame(), sdr_detect::Levels::default());
        press(&mut app, KeyCode::Char('d'));
        assert!(app.commands.is_empty(), "no cursor, nowhere to hear");
        app.spectrum.cursor = Some(0.75);
        press(&mut app, KeyCode::Char('d'));
        assert_eq!(app.commands, [Command::DecodeAt(434.52e6)]);
        assert_eq!(
            app.done.as_deref(),
            Some("rtl_433 hears 434.520 MHz ± 125.000 kHz")
        );
        // The density has the spectrum's cursor and the key.
        app.commands.clear();
        press(&mut app, KeyCode::Char('4'));
        app.commands.clear();
        press(&mut app, KeyCode::Char('d'));
        assert_eq!(app.commands, [Command::DecodeAt(434.52e6)]);
    }

    #[test]
    fn on_the_map_the_arrows_move_it_and_pgup_pgdn_select() {
        use crate::decoders::tests::message;
        use crate::map::{Kind, Marker};
        let mut app = app();
        app.screen = Screen::Decoders;
        for (id, start_s) in [("A", 1.0), ("B", 2.0), ("C", 3.0)] {
            let fields = [("latitude", "40.7"), ("longitude", "-74.0")];
            let message = message("APRS", id, start_s, &fields);
            app.decoders.on_update(DecoderUpdate::Message(message));
        }
        app.decoders.set_decoder(Decoder::Aprs);
        press(&mut app, KeyCode::Char('v'));
        // Drawn once, as the screen does.
        let marker = Marker {
            place: sdr_gps::Place {
                latitude: 40.7,
                longitude: -74.0,
            },
            label: "A".into(),
            kind: Kind::Station,
            fresh: true,
            selected: false,
            motion: None,
            altitude_m: None,
            trail: Vec::new(),
        };
        let drawn = app
            .decoders
            .map
            .view(std::slice::from_ref(&marker), None, 100, 50)
            .unwrap();
        press(&mut app, KeyCode::Right);
        // A tenth of the view a press.
        let put = app
            .decoders
            .map
            .view(std::slice::from_ref(&marker), None, 100, 50)
            .unwrap();
        assert_eq!(put, drawn.moved(10.0, 0.0));
        press(&mut app, KeyCode::Down);
        assert_eq!(app.decoders.selected(), None);
        press(&mut app, KeyCode::PageDown);
        press(&mut app, KeyCode::PageDown);
        let selected = app.decoders.selected().map(|row| row.name());
        assert_eq!(selected.as_deref(), Some("B"));
        press(&mut app, KeyCode::PageUp);
        let selected = app.decoders.selected().map(|row| row.name());
        assert_eq!(selected.as_deref(), Some("C"));
        press(&mut app, KeyCode::Char('c'));
        let view = |app: &App| {
            let markers = std::slice::from_ref(&marker);
            app.decoders.map.view(markers, None, 100, 50).unwrap()
        };
        assert_eq!(view(&app), drawn);
        // F: the automatic scale, which the arrows turn off.
        assert!(!app.decoders.map.auto());
        press(&mut app, KeyCode::Char('F'));
        assert!(app.decoders.map.auto());
        press(&mut app, KeyCode::Left);
        assert!(!app.decoders.map.auto());
        // + is around the selected source.
        press(&mut app, KeyCode::Char('c'));
        view(&app);
        press(&mut app, KeyCode::Char('+'));
        assert_eq!(view(&app).metres_per_pixel, drawn.metres_per_pixel / 2.0);
        // On the list, the arrows select again and PgDn jumps by a page.
        press(&mut app, KeyCode::Char('v'));
        press(&mut app, KeyCode::Down);
        let selected = app.decoders.selected().map(|row| row.name());
        assert_eq!(selected.as_deref(), Some("B"));
        // The pulse's map is the same.
        app.screen = Screen::Mesh;
        press(&mut app, KeyCode::Char('v'));
        assert!(app.mesh.map.shown && !app.decoders.map.shown);
    }

    /// The tunes the commands asked for.
    fn tunes(app: &App) -> Vec<f64> {
        (app.commands.iter())
            .filter_map(|command| match command {
                Command::Tune(hz) => Some(*hz),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn brackets_on_screen_8_tune_to_the_decoders_bands_in_turn() {
        let mut app = app_decoding();
        app.screen = Screen::Decoders;
        // From 433.92 MHz, off every stop: rtl_433's, beside it, is the
        // next up, its window put back on its frequency.
        press(&mut app, KeyCode::Char(']'));
        assert_eq!(tunes(&app), [434.22e6]);
        assert!(app.commands.contains(&Command::DecodeAt(433.92e6)));
        assert_eq!(app.screen, Screen::Decoders);
        assert_eq!(
            app.done.as_deref(),
            Some("rtl_433 at 434.220 MHz: its window 433.920 MHz ± 125.000 kHz")
        );
        // A second press before the reader has answered goes on from the
        // tune asked for, not from where the band still is.
        press(&mut app, KeyCode::Char(']'));
        assert_eq!(tunes(&app), [434.22e6, 1090e6]);
        assert_eq!(app.done.as_deref(), Some("ADS-B at 1090.000 MHz"));
        app.commands.clear();
        app.source.center_hz = 1090e6;
        press(&mut app, KeyCode::Char(']'));
        press(&mut app, KeyCode::Char('['));
        press(&mut app, KeyCode::Char('['));
        assert_eq!(tunes(&app), [100e6, 1090e6, 434.22e6]);
        // The region's frequencies are the user's.
        app.commands.clear();
        app.frequencies.aprs_hz = 144.39e6;
        app.source.center_hz = 100e6;
        for _ in 0..3 {
            press(&mut app, KeyCode::Char(']'));
        }
        assert_eq!(tunes(&app), [130.94e6, 137.1125e6, 144.69e6]);
    }

    /// What the commands asked to listen to, to the hertz.
    fn listens(app: &App) -> Vec<Option<(f64, Mode)>> {
        (app.commands.iter())
            .filter_map(|command| match command {
                Command::Listen(listen) => {
                    Some(listen.map(|listen| (listen.hz.round(), listen.mode)))
                }
                _ => None,
            })
            .collect()
    }

    #[test]
    fn l_listens_at_the_cursor_which_the_sound_follows_and_again_is_silence() {
        // Before the first frame, the band the source was tuned to.
        let mut early = app();
        early.spectrum.cursor = Some(0.75);
        press(&mut early, KeyCode::Char('l'));
        assert_eq!(listens(&early), [Some((434.52e6, Mode::Nfm))]);
        let mut app = app();
        app.spectrum
            .on_frame(frame(), sdr_detect::Levels::default());
        // Without a cursor it appears in the middle.
        press(&mut app, KeyCode::Char('l'));
        assert_eq!(app.spectrum.cursor, Some(0.5));
        assert_eq!(listens(&app), [Some((433.92e6, Mode::Nfm))]);
        let listen = Listen {
            hz: 433.92e6,
            mode: Mode::Nfm,
            auto: true,
        };
        assert_eq!(app.listening(), Some(listen));
        app.commands.clear();
        press(&mut app, KeyCode::Right);
        assert_eq!(listens(&app), [Some((433.932e6, Mode::Nfm))]);
        // The cursor put away, the sound stays where it was.
        app.commands.clear();
        press(&mut app, KeyCode::Esc);
        assert_eq!(app.spectrum.cursor, None);
        assert!(app.commands.is_empty());
        assert!(app.listening().is_some());
        press(&mut app, KeyCode::Char('l'));
        assert_eq!(listens(&app), [None]);
        assert_eq!(app.listening(), None);
        // The density has the spectrum's cursor and the keys.
        press(&mut app, KeyCode::Char('4'));
        app.commands.clear();
        press(&mut app, KeyCode::Char('l'));
        assert_eq!(listens(&app), [Some((433.92e6, Mode::Nfm))]);
    }

    #[test]
    fn the_mode_is_the_bands_until_m_steps_it_and_auto_again_after_the_last() {
        let mut app = app();
        let broadcast = sdr_core::SpectrumFrame {
            center_hz: 100e6,
            ..frame()
        };
        app.spectrum
            .on_frame(broadcast, sdr_detect::Levels::default());
        press(&mut app, KeyCode::Char('M'));
        assert!(app.commands.is_empty());
        assert_eq!(
            app.notice.as_deref(),
            Some("nothing is listened to: l listens at the cursor")
        );
        type_keys(&mut app, "lM");
        assert_eq!(
            listens(&app),
            [Some((100e6, Mode::Wfm)), Some((100e6, Mode::Nfm))]
        );
        // The mode chosen stays with the cursor.
        app.commands.clear();
        press(&mut app, KeyCode::Right);
        assert_eq!(listens(&app), [Some((100.012e6, Mode::Nfm))]);
        assert_eq!(app.listening().map(|listen| listen.auto), Some(false));
        // Round the modes to auto, the band's again.
        type_keys(&mut app, "MMMMMM");
        assert_eq!(app.listened().as_deref(), Some("auto WFM 100.01200 MHz"));
        press(&mut app, KeyCode::Char('M'));
        // Listening afresh, the band's again.
        app.commands.clear();
        type_keys(&mut app, "ll");
        assert_eq!(listens(&app), [None, Some((100.012e6, Mode::Wfm))]);
    }

    #[test]
    fn a_mode_told_of_the_signal_is_taken_until_the_channel_or_the_mode_changes() {
        let mut app = app();
        app.spectrum
            .on_frame(frame(), sdr_detect::Levels::default());
        type_keys(&mut app, "l");
        let heard = app.listening().unwrap();
        let better = Listen {
            hz: heard.hz + 1_250.0,
            mode: Mode::Usb,
            auto: true,
        };
        app.commands.clear();
        app.on_better(heard, better);
        assert_eq!(app.commands, [Command::Listen(Some(better))]);
        assert_eq!(app.listened().as_deref(), Some("auto USB 433.92125 MHz"));
        assert!((app.cursor_hz().unwrap() - better.hz).abs() < 1.0);
        // Tuned by hand from there, the mode stays.
        type_keys(&mut app, ".");
        assert_eq!(app.listened().as_deref(), Some("auto USB 433.92130 MHz"));
        // Late word of the channel before is let go.
        app.commands.clear();
        app.on_better(heard, better);
        assert!(app.commands.is_empty());
        // Another channel is the band's again, and by hand nothing is told.
        press(&mut app, KeyCode::Right);
        assert_eq!(app.listening().map(|listen| listen.mode), Some(Mode::Nfm));
        type_keys(&mut app, "M");
        let by_hand = app.listening().unwrap();
        app.commands.clear();
        app.on_better(by_hand, better);
        type_keys(&mut app, "l");
        app.on_better(heard, better);
        assert_eq!(app.commands, [Command::Listen(None)]);
    }

    #[test]
    fn comma_and_point_tune_the_sound_finely_and_the_cursor_with_it() {
        let mut app = app();
        // Without a frame there is nothing to tune.
        type_keys(&mut app, ".");
        assert!(app.commands.is_empty());
        app.spectrum
            .on_frame(frame(), sdr_detect::Levels::default());
        type_keys(&mut app, "l");
        app.commands.clear();
        type_keys(&mut app, ".");
        assert_eq!(listens(&app), [Some((433.92005e6, Mode::Nfm))]);
        assert_eq!(app.listened().as_deref(), Some("auto NFM 433.92005 MHz"));
        type_keys(&mut app, ",,,");
        let hz = app.listening().unwrap().hz;
        assert!((hz - 433.9199e6).abs() < 0.01, "{hz}");
        assert!((app.cursor_hz().unwrap() - hz).abs() < 1.0);
        // An arrow goes on from there, a whole step.
        press(&mut app, KeyCode::Right);
        let hz = app.listening().unwrap().hz;
        assert!((hz - 433.9319e6).abs() < 1.0, "{hz}");
        assert_eq!(app.listened().as_deref(), Some("auto NFM 433.93190 MHz"));
        // Told alike in every mode.
        type_keys(&mut app, "MMMM");
        assert_eq!(app.listened().as_deref(), Some("USB 433.93190 MHz"));
        // With nothing listened to, the cursor alone; at the edge it stays.
        type_keys(&mut app, "l");
        app.commands.clear();
        app.spectrum.cursor = Some(1.0);
        type_keys(&mut app, ".");
        assert_eq!(app.spectrum.cursor, Some(1.0));
        assert!(app.commands.is_empty());
        assert_eq!(app.listened(), None);
    }

    #[test]
    fn tuning_takes_the_sound_to_the_middle_where_the_cursor_goes() {
        let mut app = app();
        app.spectrum
            .on_frame(frame(), sdr_detect::Levels::default());
        app.spectrum.cursor = Some(0.75);
        press(&mut app, KeyCode::Char('l'));
        assert_eq!(listens(&app), [Some((434.52e6, Mode::Nfm))]);
        // Tuned to the cursor: the same frequency, nothing to tell.
        app.commands.clear();
        press(&mut app, KeyCode::Enter);
        assert_eq!(app.commands, [Command::Tune(434.52e6)]);
        app.commands.clear();
        press(&mut app, KeyCode::Char(']'));
        assert_eq!(listens(&app), [Some((435.12e6, Mode::Nfm))]);
        // A frequency typed, and its band's mode.
        app.commands.clear();
        type_keys(&mut app, "f100M");
        press(&mut app, KeyCode::Enter);
        assert_eq!(app.commands[0], Command::Tune(100e6));
        assert_eq!(listens(&app), [Some((100e6, Mode::Wfm))]);
    }

    /// The strip in the band of 433.92 MHz: a channel told AM, one told a
    /// sideband, one not told, one across the band's upper edge.
    fn app_to_listen_on_the_strip() -> App {
        let mut app = app();
        let channel = |center_hz: f64, mode| sdr_detect::Channel {
            name: Some(format!("{:.3}", center_hz / 1e6)),
            center_hz,
            width_hz: 10e3,
            hidden: false,
            mode,
        };
        app.channels = ChannelsView::new(vec![
            channel(433.2e6, Some(Mode::Am)),
            channel(433.6e6, Some(Mode::Usb)),
            channel(434.4e6, None),
            channel(435.119e6, Some(Mode::Nfm)),
        ]);
        app.channels.set_telling(true);
        app.on_frame(frame_at(433.92e6), Levels::default());
        press(&mut app, KeyCode::Char('2'));
        app
    }

    #[test]
    fn l_on_the_strip_shows_the_channel_on_the_spectrum_and_listens_as_told() {
        let mut app = app_to_listen_on_the_strip();
        press(&mut app, KeyCode::Char('l'));
        assert_eq!(
            app.notice.as_deref(),
            Some("select a channel first: ↑ ↓"),
            "nothing is selected"
        );
        assert_eq!(app.screen, Screen::Channels);

        press(&mut app, KeyCode::Home);
        app.commands.clear();
        press(&mut app, KeyCode::Char('l'));
        assert_eq!(app.screen, Screen::Spectrum);
        let heard = Listen {
            hz: 433.2e6,
            mode: Mode::Am,
            auto: true,
        };
        assert_eq!(app.commands, [Command::Listen(Some(heard))], "no retune");
        assert_eq!(app.spectrum.cursor, Some(0.2));

        // Another channel: the sound goes there; one not told begins with
        // the band's mode.
        press(&mut app, KeyCode::Char('2'));
        press(&mut app, KeyCode::Down);
        press(&mut app, KeyCode::Down);
        app.commands.clear();
        press(&mut app, KeyCode::Char('l'));
        assert_eq!(listens(&app), [Some((434.4e6, Mode::Nfm))]);
        assert_eq!(app.screen, Screen::Spectrum);
    }

    #[test]
    fn l_on_the_channel_listened_to_is_silence_and_the_strip_stays() {
        let mut app = app_to_listen_on_the_strip();
        press(&mut app, KeyCode::Home);
        press(&mut app, KeyCode::Down);
        press(&mut app, KeyCode::Char('l'));
        // Tuned finely since: it is that channel all the same.
        press(&mut app, KeyCode::Char('.'));
        press(&mut app, KeyCode::Char('2'));
        app.commands.clear();
        press(&mut app, KeyCode::Char('l'));
        assert_eq!(app.commands, [Command::Listen(None)]);
        assert_eq!(app.listening(), None);
        assert_eq!(app.screen, Screen::Channels);
    }

    #[test]
    fn l_on_a_channel_over_the_band_s_edge_moves_the_band_to_hold_it() {
        let mut app = app_to_listen_on_the_strip();
        press(&mut app, KeyCode::Home);
        press(&mut app, KeyCode::End);
        app.commands.clear();
        press(&mut app, KeyCode::Char('l'));
        let center_hz = 435.119e6 - 0.6e6;
        assert_eq!(tunes(&app), [center_hz], "a quarter of the band aside");
        assert_eq!(listens(&app), [Some((435.119e6, Mode::Nfm))]);
        // The cursor goes there with the new band, not before.
        assert_eq!(app.spectrum.cursor, None);
        app.on_frame(frame_at(433.92e6), Levels::default());
        assert_eq!(app.spectrum.cursor, None);
        app.on_frame(frame_at(center_hz), Levels::default());
        let cursor = app.spectrum.cursor.expect("a cursor");
        assert!((cursor - 0.75).abs() < 1e-6, "{cursor}");
        assert_eq!(app.listening().map(|listen| listen.hz), Some(435.119e6));
    }

    #[test]
    fn l_on_the_strip_stops_a_sweep_first() {
        let mut app = app_to_listen_on_the_strip();
        app.on_sweep(Some((430e6, 440e6)));
        press(&mut app, KeyCode::Home);
        app.commands.clear();
        press(&mut app, KeyCode::Char('l'));
        assert_eq!(app.commands[0], Command::Sweep(None));
        assert_eq!(listens(&app), [Some((433.2e6, Mode::Am))]);
    }

    #[test]
    fn d_near_the_band_s_edge_or_without_rtl_433_says_why_not() {
        let mut app = app_decoding();
        app.spectrum
            .on_frame(frame(), sdr_detect::Levels::default());
        app.spectrum.cursor = Some(0.99);
        press(&mut app, KeyCode::Char('d'));
        assert!(app.commands.is_empty());
        assert_eq!(
            app.notice.as_deref(),
            Some("435.096 MHz is too near the band's edge for rtl_433's window of 250.000 kHz")
        );
        app.decoders.link = decoders::Link::Off;
        app.spectrum.cursor = Some(0.5);
        press(&mut app, KeyCode::Char('d'));
        assert!(app.commands.is_empty());
        assert_eq!(
            app.notice.as_deref(),
            Some("rtl_433 is off: started with --no-rtl433")
        );
    }

    #[test]
    fn d_on_the_strip_has_rtl_433_hear_around_the_selected_channel() {
        let mut app = app_decoding();
        app.channels = ChannelsView::new(vec![sdr_detect::Channel {
            name: Some("LPD 17".into()),
            center_hz: 433.475e6,
            width_hz: 12.5e3,
            hidden: false,
            mode: None,
        }]);
        press(&mut app, KeyCode::Char('2'));
        press(&mut app, KeyCode::Char('d'));
        assert!(app.commands.is_empty());
        press(&mut app, KeyCode::Down);
        press(&mut app, KeyCode::Char('d'));
        assert_eq!(app.commands, [Command::DecodeAt(433.475e6)]);
    }

    #[test]
    fn a_decoded_message_marks_the_log_s_event_too() {
        use crate::decoders::tests::message;
        use sdr_decode::bridge::DecoderUpdate;
        let mut app = app_on_the_log();
        let mut tyre = message("Toyota", "d78481b0", 0.31, &[]);
        tyre.freq_hz = Some(433.05e6);
        app.on_decoder(DecoderUpdate::Message(tyre));
        let rows = app.log.rows();
        let marked: Vec<Option<&str>> = rows.iter().map(|row| app.log.decoded_of(row)).collect();
        // The weak one is hidden.
        assert_eq!(marked, [Some("Toyota d78481b0"), None]);
        assert_eq!(app.decoders.known(), 1);
    }

    #[test]
    fn the_decoders_keys_select_a_device_and_scale_the_ticks() {
        use crate::decoders::tests::{message, view};
        use sdr_decode::bridge::DecoderUpdate;
        let mut app = app();
        app.decoders = view(200);
        for (model, start_s) in [("Acurite-Tower", 10.0), ("Generic-Remote", 70.0)] {
            let message = message(model, "1", start_s, &[]);
            app.on_decoder(DecoderUpdate::Message(message));
        }
        press(&mut app, KeyCode::Char('8'));
        press(&mut app, KeyCode::Down);
        press(&mut app, KeyCode::Down);
        let selected = app.decoders.selected().map(|row| row.device.model.as_str());
        assert_eq!(selected, Some("Acurite-Tower"));
        press(&mut app, KeyCode::Char('-'));
        assert_eq!(app.decoders.seconds_per_column(), 300);
        press(&mut app, KeyCode::Char('+'));
        press(&mut app, KeyCode::Char('+'));
        assert_eq!(app.decoders.seconds_per_column(), 30);
        press(&mut app, KeyCode::Esc);
        assert!(app.decoders.selected().is_none() && !app.quit);
        app.set_wall_clock(12_345);
        assert_eq!(app.decoders.now(), 12_345);
    }

    #[test]
    fn enter_tunes_to_the_cursor_and_brings_it_to_the_middle() {
        let mut app = app();
        app.spectrum
            .on_frame(frame(), sdr_detect::Levels::default());
        press(&mut app, KeyCode::Enter);
        assert!(app.commands.is_empty(), "no cursor, nowhere to go");
        app.spectrum.cursor = Some(0.75);
        press(&mut app, KeyCode::Enter);
        assert_eq!(app.commands, [Command::Tune(434.52e6)]);
        assert_eq!(app.spectrum.cursor, Some(0.5));
    }

    #[test]
    fn gain_keys_ask_the_source() {
        let mut app = app();
        type_keys(&mut app, "gGA");
        assert_eq!(
            app.commands,
            [
                Command::Gain(GainChange::Step(1)),
                Command::Gain(GainChange::Step(-1)),
                Command::Gain(GainChange::Auto),
            ]
        );
    }

    #[test]
    fn plus_and_minus_zoom() {
        let mut app = app();
        type_keys(&mut app, "++");
        assert_eq!(app.spectrum.magnification(), 4);
        type_keys(&mut app, "-");
        assert_eq!(app.spectrum.magnification(), 2);
    }

    #[test]
    fn spectrum_keys_do_nothing_on_other_screens() {
        let mut app = app();
        press(&mut app, KeyCode::Char('5'));
        press(&mut app, KeyCode::Right);
        press(&mut app, KeyCode::Char(' '));
        assert_eq!(app.spectrum.cursor, None);
        assert!(!app.spectrum.paused);
    }

    #[test]
    fn q_and_ctrl_c_quit() {
        let mut app = app();
        press(&mut app, KeyCode::Char('q'));
        assert!(app.quit);

        let mut app = self::app();
        app.on_key(KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL));
        assert!(app.quit);
    }

    #[test]
    fn key_releases_are_ignored() {
        // Terminals with the kitty protocol report releases too.
        let mut app = app();
        let mut release = KeyEvent::from(KeyCode::Char('2'));
        release.kind = KeyEventKind::Release;
        app.on_key(release);
        assert_eq!(app.screen, Screen::Spectrum);
    }

    #[test]
    fn every_screen_has_a_distinct_key_from_one_to_eight() {
        let keys: Vec<u8> = Screen::ALL.iter().map(|s| s.key()).collect();
        assert_eq!(keys, [1, 2, 3, 4, 5, 6, 7, 8]);
    }

    #[test]
    fn the_periodicity_comes_right_after_the_channels_it_reads() {
        assert_eq!(Screen::Periodicity.key(), Screen::Channels.key() + 1);
        assert_eq!(Screen::Density.key(), Screen::Periodicity.key() + 1);
    }

    #[test]
    fn escape_never_quits_whatever_the_screen() {
        for screen in Screen::ALL {
            let mut app = app();
            app.screen = screen;
            press(&mut app, KeyCode::Esc);
            assert!(!app.quit, "{screen:?}");
            app.mesh.map.shown = true;
            app.decoders.map.shown = true;
            press(&mut app, KeyCode::Esc);
            assert!(!app.quit, "{screen:?}, its map");
        }
        // Nor does it put away the cursor of a screen not seen.
        let mut app = app();
        app.spectrum.cursor = Some(0.3);
        press(&mut app, KeyCode::Char('5'));
        press(&mut app, KeyCode::Esc);
        assert_eq!(app.spectrum.cursor, Some(0.3));
    }

    #[test]
    fn escape_answers_a_question_with_no_and_does_nothing_else() {
        let mut app = app_on_the_log();
        press(&mut app, KeyCode::Down);
        app.commands.clear();
        press(&mut app, KeyCode::Char('X'));
        assert!(app.asking());
        press(&mut app, KeyCode::Esc);
        assert!(!app.asking() && app.notice.is_none() && !app.quit);
        assert!(app.log.selected().is_some(), "the selection stays");
        // And the next X asks again.
        press(&mut app, KeyCode::Char('X'));
        assert!(app.asking() && app.commands.is_empty());
    }

    #[test]
    fn the_gain_and_silence_are_at_hand_on_every_screen() {
        for screen in Screen::ALL {
            let mut app = app();
            app.on_frame(frame(), Levels::default());
            press(&mut app, KeyCode::Char('l'));
            app.screen = screen;
            app.commands.clear();
            press(&mut app, KeyCode::Char('l'));
            assert_eq!(app.commands, [Command::Listen(None)], "{screen:?}");
            assert_eq!(app.listening(), None);
            app.commands.clear();
            press(&mut app, KeyCode::Char('g'));
            press(&mut app, KeyCode::Char('G'));
            assert_eq!(
                app.commands,
                [
                    Command::Gain(GainChange::Step(1)),
                    Command::Gain(GainChange::Step(-1))
                ],
                "{screen:?}"
            );
            assert_eq!(app.screen, screen);
        }
    }

    #[test]
    fn a_frequency_and_the_automatic_gain_are_asked_for_on_every_screen() {
        for screen in Screen::ALL {
            let mut app = app();
            app.screen = screen;
            press(&mut app, KeyCode::Char('A'));
            assert_eq!(app.commands, [Command::Gain(GainChange::Auto)]);
            app.commands.clear();
            type_keys(&mut app, "f145.5");
            assert_eq!(app.input.as_deref(), Some("145.5"), "{screen:?}");
            press(&mut app, KeyCode::Enter);
            assert_eq!(app.commands, [Command::Tune(145.5e6)], "{screen:?}");
            // The screen stays, for the new band.
            if screen != Screen::Panorama {
                assert_eq!(app.screen, screen);
            }
        }
    }

    #[test]
    fn a_key_given_to_another_does_nothing_where_it_was() {
        for (screen, key) in [
            (Screen::Spectrum, 'a'),
            (Screen::Density, 'a'),
            (Screen::Panorama, 's'),
            (Screen::Log, 'r'),
        ] {
            let mut app = app_on_the_log();
            app.screen = screen;
            press(&mut app, KeyCode::Char(key));
            assert!(app.commands.is_empty() && app.notice.is_none());
        }
    }

    #[test]
    fn without_a_receiver_the_common_keys_say_so() {
        for key in ['l', 'g', 'G', 'A', 'f'] {
            let mut app = app();
            app.status.state = SourceState::Off;
            app.screen = Screen::Mesh;
            press(&mut app, KeyCode::Char(key));
            assert!(app.commands.is_empty() && app.listening().is_none());
            assert_eq!(app.input, None);
            assert_eq!(app.notice.as_deref(), Some("no receiver in this run"));
        }
    }

    #[test]
    fn l_in_the_log_listens_to_the_selected_event_on_the_spectrum() {
        let mut app = app_on_the_log();
        app.on_frame(frame(), Levels::default());
        press(&mut app, KeyCode::Down);
        let hz = app.log.selected_event().unwrap().center_hz();
        app.commands.clear();
        press(&mut app, KeyCode::Char('l'));
        assert_eq!(listens(&app), [Some((hz, Mode::Nfm))]);
        assert!(tunes(&app).is_empty());
        assert_eq!(app.screen, Screen::Spectrum);
    }

    #[test]
    fn l_on_the_panorama_listens_at_its_cursor() {
        let mut app = app();
        app.on_frame(frame(), Levels::default());
        app.screen = Screen::Panorama;
        press(&mut app, KeyCode::Char('l'));
        assert!(app.commands.is_empty());
        assert!(app.notice.is_some());
        press(&mut app, KeyCode::Right);
        app.on_sweep(Some((430e6, 440e6)));
        press(&mut app, KeyCode::Char('l'));
        // 435 MHz, the middle: in the receiver's band.
        assert_eq!(app.commands[0], Command::Sweep(None));
        assert_eq!(listens(&app), [Some((435e6, Mode::Nfm))]);
        assert_eq!(app.screen, Screen::Spectrum);
    }

    #[test]
    fn enter_on_a_row_out_of_the_band_tunes_beside_it_and_the_sound_goes_there() {
        let mut app = app_on_the_log();
        app.on_frame(frame_at(100e6), Levels::default());
        app.set_source(SourceInfo {
            sample_rate: 2_400_000,
            center_hz: 100e6,
            description: "test".into(),
        });
        press(&mut app, KeyCode::Char('1'));
        press(&mut app, KeyCode::Char('l'));
        press(&mut app, KeyCode::Char('5'));
        press(&mut app, KeyCode::Down);
        let hz = app.log.selected_event().unwrap().center_hz();
        app.commands.clear();
        press(&mut app, KeyCode::Enter);
        // Not onto the event: the receiver's spike is there.
        assert_eq!(tunes(&app), [hz - 0.6e6]);
        assert_eq!(listens(&app), [Some((hz, Mode::Nfm))]);
        app.on_frame(frame_at(hz - 0.6e6), Levels::default());
        let cursor = app.spectrum.cursor.expect("a cursor");
        assert!((cursor - 0.75).abs() < 1e-6, "{cursor}");
    }

    #[test]
    fn a_comma_is_a_point_in_a_typed_frequency() {
        let mut app = app();
        type_keys(&mut app, "f433,92");
        assert_eq!(app.input.as_deref(), Some("433.92"));
        press(&mut app, KeyCode::Enter);
        assert_eq!(app.commands, [Command::Tune(433.92e6)]);
    }

    #[test]
    fn a_frequency_no_receiver_reaches_is_refused_with_what_it_was_read_as() {
        for (typed, read) in [("433920", "433920.000 MHz"), ("5", "5.000 MHz")] {
            let mut app = app();
            type_keys(&mut app, &format!("f{typed}"));
            press(&mut app, KeyCode::Enter);
            assert!(app.commands.is_empty());
            let notice = app.notice.clone().unwrap();
            assert_eq!(
                notice,
                format!("{read} is beyond the receiver's 24–1766 MHz: type megahertz, as 433.92")
            );
        }
        // The panorama's range too.
        let mut app = app();
        app.screen = Screen::Panorama;
        let before = app.panorama.range();
        type_keys(&mut app, "f430-440000");
        press(&mut app, KeyCode::Enter);
        assert_eq!(app.panorama.range(), before);
        assert!(app.notice.unwrap().starts_with("440000.000 MHz is beyond"));
    }

    #[test]
    fn the_keys_work_in_another_layout_by_their_place() {
        let mut app = app();
        // f 1 4 4 . 8 on a Russian keyboard, the point by its own key.
        for key in ['а', '1', '4', '4', 'ю', '8'] {
            press(&mut app, KeyCode::Char(key));
        }
        assert_eq!(app.input.as_deref(), Some("144.8"));
        press(&mut app, KeyCode::Esc);
        // l and G, M; and q in Hebrew is not reached by a slash.
        press(&mut app, KeyCode::Char('П'));
        assert_eq!(app.commands, [Command::Gain(GainChange::Step(-1))]);
        press(&mut app, KeyCode::Char('ך'));
        assert!(app.listening().is_some());
        press(&mut app, KeyCode::Char('/'));
        assert!(!app.quit);
        press(&mut app, KeyCode::Char('й'));
        assert!(app.quit);
    }
}
