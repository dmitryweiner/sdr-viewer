//! The GPS's thread: `sdr_gps`'s client, its updates handed to the
//! interface.

use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::sync::mpsc::SyncSender;
use std::thread::JoinHandle;

use sdr_gps::client::{self, Timing};

use crate::reader::Update;

/// Asks the `gpsd` at `addr` until `stop`, again and again while there is
/// none: it may be started later.
pub fn start(addr: String, updates: SyncSender<Update>, stop: Arc<AtomicBool>) -> JoinHandle<()> {
    std::thread::spawn(move || {
        let sink = |update| updates.send(Update::Gps(update)).is_ok();
        client::run(&addr, client::tcp, sink, &stop, &Timing::default());
    })
}
