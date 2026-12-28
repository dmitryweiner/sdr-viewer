//! SDR Viewer: watches the air and shows what a person would miss.

mod alerts;
mod channels;
mod classify;
mod cli;
mod decode;
mod fragment;
mod gps;
mod jobs;
mod judge;
mod keep;
mod mesh;
mod pipeline;
mod platform;
#[cfg(any(not(windows), test))]
mod player;
mod reader;
mod record;
mod recordings;
mod save;
mod snapshot;
mod sound;
#[cfg(any(windows, test))]
mod speaker;
mod sweep;
mod writer;

use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender, SyncSender, channel, sync_channel};
use std::thread::JoinHandle;
use std::time::{Duration, SystemTime};

use clap::Parser;
use ratatui::crossterm::event::{self, Event};
use sdr_core::{IqRing, Source, SourceInfo};
use sdr_decode::bridge;
use sdr_detect::Channel;
use sdr_mesh::update::MeshUpdate;
use sdr_store::alerts::AlertsFile;
use sdr_tui::alerts::AlertsView;
use sdr_tui::channels::ChannelsView;
use sdr_tui::decoders;
use sdr_tui::log::WallClock;
use sdr_tui::{App, Command, Screen, SourceState, ui};

use crate::judge::Judge;
use crate::keep::MeshKept;
use crate::reader::{Sinks, Update};

/// How long the interface waits for a key before looking for new frames.
const TICK: Duration = Duration::from_millis(25);

/// Pieces of samples the decoders' bridge may be behind before the
/// reader leaves some out: some 0.4 s at 2.4 MS/s.
const DECODER_DEPTH: usize = 64;

fn main() -> ExitCode {
    let args = cli::Args::parse();
    match run(&args) {
        Ok(code) => code,
        Err(message) => {
            eprintln!("sdr-viewer: {message}");
            ExitCode::FAILURE
        }
    }
}

fn run(args: &cli::Args) -> Result<ExitCode, String> {
    if args.screen == Screen::Mesh {
        let Some(addr) = &args.mesh else {
            return Err("the Meshtastic pulse (--screen 6) needs --mesh".into());
        };
        let size = args.snapshot.unwrap_or((160, 45));
        print!("{}", mesh::snapshot(addr, size, args.secs)?);
        return Ok(ExitCode::SUCCESS);
    }
    let source = if cli::wants_source(args) {
        Some(cli::open_source(args, args.snapshot.is_none())?)
    } else {
        None
    };
    // The user's channels, before anything is shown: a file that does
    // not read is theirs to mend.
    let channels_path = cli::channels_path(args, |name| std::env::var(name).ok());
    let listed = match (&source, channels_path.as_deref()) {
        (Some(_), Some(path)) => channels::load(path)?,
        _ => Vec::new(),
    };
    // And the rules of their alerts: a snapshot makes no file.
    let alerts_path = cli::alerts_path(args, |name| std::env::var(name).ok());
    let alerts_file = match (&source, alerts_path.as_deref()) {
        (Some(_), Some(path)) => alerts::load(path, args.snapshot.is_none())?,
        _ => AlertsFile::default(),
    };
    if let Some(size) = args.snapshot {
        let Some(source) = source else {
            return Err("a snapshot of this screen needs a recording or --rtlsdr".into());
        };
        let text = snapshot::run(
            source,
            size,
            args.secs,
            args.screen,
            (listed, alerts_file.rules),
            args.sweep,
            (
                bridge::spawn_decoders(!args.no_rtl433),
                cli::frequencies(args),
                cli::gps_addr(args),
            ),
        )
        .map_err(|err| err.to_string())?;
        print!("{text}");
        return Ok(ExitCode::SUCCESS);
    }

    let (updates_tx, updates_rx) = sync_channel(64);
    let stop = Arc::new(AtomicBool::new(false));
    // The only place the time zone is asked for: the log's time of day
    // and the pulse's clock.
    let utc_offset_s = chrono::Local::now().offset().local_minus_utc();
    let mut app = match &source {
        Some(source) => App::new(source.info()),
        None => {
            let mut app = App::new(SourceInfo {
                sample_rate: 0,
                center_hz: 0.0,
                description: "mesh only".into(),
            });
            app.status.state = SourceState::Off;
            app.screen = Screen::Mesh;
            app
        }
    };
    app.set_frequencies(cli::frequencies(args));
    let reception = match source {
        Some(source) => {
            let files = UserFiles {
                channels: listed,
                channels_path,
                alerts: alerts_file,
                alerts_path,
            };
            Some(Reception::start(
                source,
                args,
                &mut app,
                files,
                (&updates_tx, &stop),
                utc_offset_s,
            )?)
        }
        None => None,
    };
    let mut kept_mesh = None;
    if let Some(addr) = &args.mesh {
        app.mesh = mesh::view(addr, utc_offset_s);
        // What earlier runs kept, before the node answers.
        if let Some(path) = cli::mesh_db_path(args, |name| std::env::var(name).ok()) {
            let kept = keep::keep_mesh(&path, mesh::unix_now(), updates_tx.clone())?;
            app.mesh
                .load_history(mesh::for_the_pulse(kept.history, kept.texts));
            app.mesh.kept = true;
            kept_mesh = Some((kept.told, kept.writer));
        }
        // The client keeps nothing itself: it is not waited for at the end.
        mesh::start(addr, updates_tx.clone(), Arc::clone(&stop));
    }
    // Where we are, for the distances; nor is the GPS's client.
    if let Some(addr) = cli::gps_addr(args) {
        gps::start(addr, updates_tx.clone(), Arc::clone(&stop));
    }
    drop(updates_tx);

    let result = interface(
        &mut app,
        &updates_rx,
        reception.as_ref(),
        args.mesh.is_some(),
        kept_mesh.as_ref().map(|(told, _)| told),
    );

    stop.store(true, Ordering::Relaxed);
    // The reader may be waiting for room to answer a command: let it go.
    drop(updates_rx);
    if let Some((told, writer)) = kept_mesh {
        // The app listened until now.
        let quit = MeshUpdate::Lost("the app quit".into());
        let _ = told.send(vec![MeshKept::told(mesh::unix_now(), quit)]);
        drop(told);
        let _ = writer.join();
    }
    if let Some(reception) = reception {
        reception.finish();
    }
    match result {
        Ok(()) => Ok(ExitCode::SUCCESS),
        Err(err) => Err(err.to_string()),
    }
}

/// The terminal's loop, until the user quits. What the mesh's client tells
/// is handed on to `kept_mesh` too, with the time, and so is the erasing
/// of the nodes.
fn interface(
    app: &mut App,
    updates: &Receiver<Update>,
    reception: Option<&Reception>,
    mesh: bool,
    kept_mesh: Option<&Sender<Vec<MeshKept>>>,
) -> std::io::Result<()> {
    let commands = reception.map(|reception| &reception.commands);
    let tone = reception.map(|reception| &reception.tone);
    let mut terminal = ratatui::init();
    let result = (|| -> std::io::Result<()> {
        // Draw only when something changed: a terminal emulator pays for
        // every frame.
        let mut dirty = true;
        let mut second = 0;
        while !app.quit {
            dirty |= take_updates(app, updates, (commands, tone), kept_mesh);
            if let Some(reception) = reception {
                reception.save_channels(app);
                reception.save_rules(app);
            }
            // The pulse moves with the wall clock, a second at a time, and
            // so do the decoders' ticks.
            let now = mesh::unix_now();
            if now != second {
                second = now;
                app.set_wall_clock(now);
                dirty |= (mesh && app.screen == Screen::Mesh) || app.screen == Screen::Decoders;
            }
            if dirty {
                terminal.draw(|frame| ui::draw(frame, app))?;
                dirty = false;
            }
            if event::poll(TICK)? {
                match event::read()? {
                    Event::Key(key) => {
                        app.on_key(key);
                        hand_commands(app, commands, kept_mesh);
                    }
                    Event::Resize(..) => {}
                    _ => continue,
                }
                dirty = true;
            }
        }
        Ok(())
    })();
    ratatui::restore();
    result
}

/// Hands the interface what has come for it; whether there is something to
/// draw. The mesh's updates go on to `kept_mesh`, and what the interface
/// answers with to `commands`: it must not wait for the next key.
fn take_updates(
    app: &mut App,
    updates: &Receiver<Update>,
    (commands, tone): (Option<&Sender<Command>>, Option<&Sender<()>>),
    kept_mesh: Option<&Sender<Vec<MeshKept>>>,
) -> bool {
    let mut told = Vec::new();
    let mut dirty = false;
    for update in updates.try_iter() {
        match update {
            Update::Status(status) => app.status = status,
            Update::Frame(frame, levels) => app.on_frame(frame, levels),
            // Events come many times a second; they are drawn
            // with the next frame or status, soon enough.
            Update::Events(events) => {
                app.on_events(events);
                continue;
            }
            Update::OpenEvents(open) => {
                app.on_open_events(open);
                continue;
            }
            Update::Alerts(alerts) => {
                if let (true, Some(tone)) = (app.on_alerts(&alerts), tone) {
                    let _ = tone.send(());
                }
            }
            Update::Source(info) => app.set_source(info),
            Update::Notice(notice) => app.on_notice(notice),
            Update::Done(done) => app.done = Some(done),
            Update::Better { heard, better } => app.on_better(heard, better),
            Update::Picture(event, fragment) => app.on_picture(&event, fragment),
            // On the rows with the next frame, as the events are.
            Update::Classified(answers) => {
                app.on_answers(&answers);
                continue;
            }
            Update::Density(map) => app.on_density(map),
            Update::RecordingsFull => app.alerts.set_full(),
            Update::Hops(hops) => app.on_hops(hops),
            Update::Sweep(range) => app.on_sweep(range),
            Update::Decoder(update) => app.on_decoder(update),
            Update::Gps(update) => {
                if !app.on_gps(update, mesh::unix_now_ms()) {
                    continue;
                }
            }
            Update::Mesh(update) => {
                if kept_mesh.is_some() {
                    told.push(MeshKept::told(mesh::unix_now(), update.clone()));
                }
                app.on_mesh(update);
            }
        }
        dirty = true;
    }
    if let (Some(kept_mesh), false) = (kept_mesh, told.is_empty()) {
        let _ = kept_mesh.send(told);
    }
    hand_commands(app, commands, kept_mesh);
    dirty
}

/// Hands on what the interface asks of the reader and of the mesh's
/// writer.
fn hand_commands(
    app: &mut App,
    commands: Option<&Sender<Command>>,
    kept_mesh: Option<&Sender<Vec<MeshKept>>>,
) {
    for command in app.commands.drain(..) {
        if command == Command::EraseMesh {
            if let Some(kept_mesh) = kept_mesh {
                let _ = kept_mesh.send(vec![MeshKept::EraseAll(mesh::unix_now())]);
            }
        } else if let Some(commands) = commands {
            let _ = commands.send(command);
        }
    }
}

/// What the user's files gave at the start, and where they are: the
/// channels and the alerts' rules.
struct UserFiles {
    channels: Vec<Channel>,
    channels_path: Option<PathBuf>,
    alerts: AlertsFile,
    alerts_path: Option<PathBuf>,
}

/// The threads of a source: the reader, the store's writer, the worker
/// that saves and pictures samples, the channels' saver, the alerts'
/// tone and the sound listened to (not waited for at the end).
struct Reception {
    commands: Sender<Command>,
    /// Asks for the tone.
    tone: Sender<()>,
    reader: JoinHandle<()>,
    writer: Option<JoinHandle<()>>,
    worker: JoinHandle<()>,
    /// The decoders' bridge, with its `rtl_433`.
    decoder: Option<JoinHandle<()>>,
    new_channels: Option<Sender<Vec<sdr_tui::channels::Change>>>,
    saver: Option<JoinHandle<()>>,
    /// What `!` and `R` changed of the rules, to their file, by a thread
    /// of their own.
    new_rules: Option<Sender<Vec<sdr_tui::alerts::Change>>>,
    rules_saver: Option<JoinHandle<()>>,
}

impl Reception {
    fn start(
        source: Box<dyn Source>,
        args: &cli::Args,
        app: &mut App,
        files: UserFiles,
        (updates_tx, stop): (&SyncSender<Update>, &Arc<AtomicBool>),
        utc_offset_s: i32,
    ) -> Result<Self, String> {
        let UserFiles {
            channels: listed,
            channels_path,
            alerts: AlertsFile {
                rules,
                record_limit,
            },
            alerts_path,
        } = files;
        app.channels = ChannelsView::new(listed);
        // What they carry is told of the samples held.
        app.channels.set_telling(args.iq_buffer > 0.0);
        app.alerts = AlertsView::new(rules.clone(), alerts_path.is_some());
        let (new_rules, rules_saver) = alerts_path
            .map(|path| alerts::save(path, updates_tx.clone()))
            .unzip();
        let (commands_tx, commands_rx) = channel();
        // The rules hold from the first samples on.
        for rule in rules {
            let _ = commands_tx.send(Command::AddRule(rule));
        }
        // And the sweep asked for begins at once, on its screen.
        if let Some((low_hz, high_hz)) = args.sweep {
            let _ = commands_tx.send(Command::Sweep(Some((low_hz, high_hz))));
            app.panorama.set_range(low_hz, high_hz);
            app.screen = Screen::Panorama;
        }
        let (tone, _) = alerts::start_tone(alerts::play_tone, updates_tx.clone());
        let db = cli::db_path(args, |name| std::env::var(name).ok());
        let started = SystemTime::now();
        let kept =
            db.map(|path| keep::keep_events(&path, &source.info(), started, updates_tx.clone()));
        // The decoders' screen: earlier runs' messages, kept with the events.
        app.begin_decoding(match args.no_rtl433 {
            true => decoders::Link::Off,
            false => decoders::Link::Starting,
        });
        app.decoders.set_utc_offset(utc_offset_s);
        app.decoders.set_stream_start(started);
        let (store_tx, writer, judge) = match kept.transpose()? {
            Some(kept) => {
                let decoded: Vec<_> = (kept.decoded.into_iter())
                    .map(|stored| (stored.start, stored.message))
                    .collect();
                // With a database the log speaks in the time of day, and
                // starts with what earlier runs found.
                app.log.set_clock(WallClock {
                    stream_start: started,
                    utc_offset_s,
                });
                let history = kept.history.into_iter();
                app.log
                    .load_history(history.map(|stored| (stored.start, stored.event)));
                // The decoders' messages, on their screen and as the marks
                // of the log's events, after the clock they are on.
                app.log.load_decoded(decoded.iter().cloned());
                app.decoders.load_history(decoded);
                app.decoders.kept = true;
                // And what is new is told by what was usual.
                let judge = Judge::new(kept.usual, started, &source.info());
                (Some(kept.events), Some(kept.writer), Some(judge))
            }
            None => (None, None, None),
        };
        // The channels made for new signals go to the file by a thread of
        // their own.
        let (new_channels, saver) = channels_path
            .map(|path| channels::save(path, updates_tx.clone()))
            .unzip();
        // Samples are saved and pictured by a thread of their own; only a
        // receiver's stream runs by the wall clock.
        let (jobs_tx, jobs_rx) = channel();
        let worker = {
            let dir = cli::iq_dir(args, |name| std::env::var(name).ok());
            let updates = updates_tx.clone();
            let clock = cli::receives(args).then_some(started);
            std::thread::spawn(move || {
                jobs::run(jobs_rx, (dir.as_deref(), record_limit), clock, |update| {
                    let _ = updates.send(update);
                });
            })
        };
        // The decoders by a thread of their own: rtl_433 hears a window of
        // the band, ADS-B the band of 1090 MHz, direwolf and multimon-ng
        // their channels.
        let store = store_tx.clone();
        let decoders = (!args.no_rtl433, cli::frequencies(args));
        let (feed, decoder) = decode::start(DECODER_DEPTH, decoders, updates_tx.clone(), store);
        let (decode, decoder) = (Some(feed), Some(decoder));
        // The sound of the channel listened to, by a thread of its own,
        // not waited for at the end, like the tone's.
        let (sound, _) = sound::start(sound::open_player, updates_tx.clone());
        let sinks = Sinks {
            events: store_tx,
            ring: IqRing::for_seconds(args.iq_buffer, source.info().sample_rate),
            jobs: Some(jobs_tx),
            judge,
            decode,
            sound: Some(sound),
        };
        let reader = {
            let stop = Arc::clone(stop);
            let updates = updates_tx.clone();
            std::thread::spawn(move || reader::run(source, updates, commands_rx, stop, sinks))
        };
        Ok(Reception {
            commands: commands_tx,
            tone,
            reader,
            writer,
            worker,
            decoder,
            new_channels,
            saver,
            new_rules,
            rules_saver,
        })
    }

    /// Hands what was changed of the rules since the last look to their
    /// saver.
    fn save_rules(&self, app: &mut App) {
        let changes = app.alerts.take_changes();
        if let (Some(new_rules), false) = (&self.new_rules, changes.is_empty()) {
            let _ = new_rules.send(changes);
        }
    }

    /// Hands the channels made since the last look to their saver.
    fn save_channels(&self, app: &mut App) {
        let changes = app.channels.take_changes();
        if let (Some(new_channels), false) = (&self.new_channels, changes.is_empty()) {
            let _ = new_channels.send(changes);
        }
    }

    /// Waits for what must reach the disk.
    fn finish(self) {
        let _ = self.reader.join();
        // The reader's samples have ended: so does rtl_433, at once.
        if let Some(decoder) = self.decoder {
            let _ = decoder.join();
        }
        // The reader has handed over its last events; let them reach the disk.
        if let Some(writer) = self.writer {
            let _ = writer.join();
        }
        // And a recording asked for a moment ago be written to its end.
        let _ = self.worker.join();
        // And the channels made a moment ago be added to their file.
        drop(self.new_channels);
        if let Some(saver) = self.saver {
            let _ = saver.join();
        }
        // And what `!` and `R` changed of the rules.
        drop(self.new_rules);
        if let Some(saver) = self.rules_saver {
            let _ = saver.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ratatui::crossterm::event::{KeyCode, KeyEvent};
    use sdr_core::SourceInfo;
    use sdr_decode::listen::{Listen, Mode};

    #[test]
    fn what_an_update_is_answered_with_does_not_wait_for_a_key() {
        let mut app = App::new(SourceInfo {
            sample_rate: 2_400_000,
            center_hz: 433.92e6,
            description: "test".into(),
        });
        let (updates_tx, updates) = std::sync::mpsc::channel();
        let (commands_tx, commands) = channel();
        app.on_key(KeyEvent::from(KeyCode::Char('l')));
        hand_commands(&mut app, Some(&commands_tx), None);
        let heard = app.listening().expect("listening");
        assert_eq!(commands.try_recv(), Ok(Command::Listen(Some(heard))));
        let better = Listen {
            mode: Mode::Am,
            ..heard
        };
        updates_tx.send(Update::Better { heard, better }).unwrap();
        assert!(take_updates(
            &mut app,
            &updates,
            (Some(&commands_tx), None),
            None
        ));
        assert_eq!(commands.try_recv(), Ok(Command::Listen(Some(better))));
    }
}
