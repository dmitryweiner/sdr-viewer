//! The decoders' bridge as the app runs it: `rtl_433`, told what it
//! decoded as `Update::Decoder`.

use std::sync::mpsc::SyncSender;
use std::thread::JoinHandle;

use sdr_decode::bridge::{self, Feed};

use crate::reader::Update;

/// Starts the bridge's thread, with room for `depth` pieces of samples:
/// the reader's end of it, and the thread.
pub fn start(depth: usize, updates: SyncSender<Update>) -> (Feed, JoinHandle<()>) {
    let (feed, inlet) = bridge::channel(depth);
    let thread = std::thread::spawn(move || {
        bridge::run(inlet, bridge::spawn_rtl433, move |update| {
            let _ = updates.send(Update::Decoder(update));
        });
    });
    (feed, thread)
}
