//! The decoders' bridge as the app runs it: `rtl_433` and ADS-B, told
//! what they decoded as `Update::Decoder`, their messages kept with the
//! events.

use std::sync::mpsc::{Sender, SyncSender};
use std::thread::JoinHandle;

use sdr_decode::bridge::{self, DecoderUpdate, Feed, Frequencies};

use crate::reader::{Kept, Update};

/// Starts the bridge's thread, with room for `depth` pieces of samples,
/// `rtl_433` too or not, the decoders hearing at `frequencies`: the
/// reader's end of it, and the thread. With a database, every message
/// goes to its writer too.
pub fn start(
    depth: usize,
    (rtl433, frequencies): (bool, Frequencies),
    updates: SyncSender<Update>,
    store: Option<Sender<Vec<Kept>>>,
) -> (Feed, JoinHandle<()>) {
    let (feed, inlet) = bridge::channel(depth, frequencies);
    let spawn = bridge::spawn_decoders(rtl433);
    let thread = std::thread::spawn(move || {
        bridge::run(inlet, spawn, move |update| {
            pass(update, &updates, store.as_ref());
        });
    });
    (feed, thread)
}

/// Hands what the bridge told to the store, when it is a message and
/// there is one, and to the interface. The interface may have gone at
/// the end: what is kept is kept first.
fn pass(update: DecoderUpdate, updates: &SyncSender<Update>, store: Option<&Sender<Vec<Kept>>>) {
    if let (DecoderUpdate::Message(message), Some(store)) = (&update, store) {
        let _ = store.send(vec![Kept::Decoded(message.clone())]);
    }
    let _ = updates.send(Update::Decoder(update));
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc::{channel, sync_channel};

    fn message() -> sdr_decode::Message {
        let line = r#"{"time" : "@0.03s", "model" : "Toyota", "id" : "d78481b0"}"#;
        sdr_decode::rtl433::parse(line).unwrap().1
    }

    #[test]
    fn a_message_is_kept_and_shown_and_the_rest_only_shown() {
        let (updates, shown) = sync_channel(8);
        let (store, kept) = channel();
        let stopped = DecoderUpdate::Stopped("gone".into());
        pass(DecoderUpdate::Message(message()), &updates, Some(&store));
        pass(stopped.clone(), &updates, Some(&store));
        let kept: Vec<Vec<Kept>> = kept.try_iter().collect();
        assert_eq!(kept, [vec![Kept::Decoded(message())]]);
        let shown: Vec<Update> = shown.try_iter().collect();
        let expected = [
            Update::Decoder(DecoderUpdate::Message(message())),
            Update::Decoder(stopped),
        ];
        assert_eq!(shown, expected);
        // Without a database, only shown.
        pass(DecoderUpdate::Message(message()), &updates, None);
        assert_eq!(updates.try_send(Update::Done(String::new())), Ok(()));
    }
}
