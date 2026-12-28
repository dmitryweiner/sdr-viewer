//! The sound card itself, where the app plays without a program to do it:
//! on Windows. The thread that has the sound writes it to a [`Sink`],
//! which holds it back as a player's pipe does; the sound card's own
//! thread takes it from the queue's other end ([`Queue::take`]).

use std::collections::VecDeque;
use std::io::{self, Write};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::Duration;

/// The part of a second that waits before the sound begins, and again
/// after it broke off: what `aplay` is given elsewhere.
const BEFORE_IT_BEGINS_S: f64 = 0.5;

/// Seconds the queue holds at most; a write waits for room.
const HELD_S: f64 = 1.0;

/// A sound card that took nothing for this long has stopped.
const STANDS_STILL: Duration = Duration::from_secs(3);

struct State {
    /// 16-bit samples, mono.
    samples: VecDeque<i16>,
    /// Whether they go out, or gather first.
    going: bool,
    /// No more will come: the rest goes out however short.
    whole: bool,
    /// Why the sound card stopped, if it did.
    stopped: Option<String>,
}

/// Samples between the thread that has them and the sound card's.
#[derive(Clone)]
pub struct Queue {
    state: Arc<(Mutex<State>, Condvar)>,
    begin: usize,
    held: usize,
}

impl Queue {
    /// For sound of `rate` samples a second.
    pub fn new(rate: u32) -> Self {
        let state = State {
            samples: VecDeque::new(),
            going: false,
            whole: false,
            stopped: None,
        };
        Queue {
            state: Arc::new((Mutex::new(state), Condvar::new())),
            begin: (BEFORE_IT_BEGINS_S * f64::from(rate)) as usize,
            held: (HELD_S * f64::from(rate)) as usize,
        }
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.0.lock().unwrap_or_else(|err| err.into_inner())
    }

    /// Fills `out` with what is next, silence where there is nothing.
    pub fn take(&self, out: &mut [i16]) {
        let mut state = self.lock();
        if !state.going {
            state.going = state.whole || state.samples.len() >= self.begin;
        }
        for sample in out.iter_mut() {
            let next = if state.going {
                state.samples.pop_front()
            } else {
                None
            };
            *sample = next.unwrap_or_else(|| {
                state.going = false;
                0
            });
        }
        drop(state);
        self.state.1.notify_all();
    }

    /// The sound card stopped, and why.
    pub fn stop(&self, why: String) {
        self.lock().stopped = Some(why);
        self.state.1.notify_all();
    }

    /// Waits while `wait` holds; an error when the sound card stopped, or
    /// takes nothing for `patience`.
    fn wait_while(
        &self,
        patience: Duration,
        wait: impl Fn(&State) -> bool,
    ) -> io::Result<MutexGuard<'_, State>> {
        let mut state = self.lock();
        loop {
            if let Some(why) = &state.stopped {
                return Err(io::Error::other(why.clone()));
            }
            if !wait(&state) {
                return Ok(state);
            }
            let (back, timeout) = (self.state.1)
                .wait_timeout(state, patience)
                .unwrap_or_else(|err| err.into_inner());
            state = back;
            if timeout.timed_out() && state.stopped.is_none() && wait(&state) {
                return Err(io::Error::other("the sound card takes nothing"));
            }
        }
    }
}

/// The writer's end: takes little-endian bytes of 16-bit samples.
pub struct Sink {
    queue: Queue,
    /// The first byte of a sample whose second is not here yet.
    half: Option<u8>,
    patience: Duration,
}

impl Sink {
    pub fn new(queue: Queue) -> Self {
        Sink {
            queue,
            half: None,
            patience: STANDS_STILL,
        }
    }

    /// Waits until all of it was taken: nothing comes after it.
    pub fn finish(&mut self) -> io::Result<()> {
        self.queue.lock().whole = true;
        let empty = |state: &State| !state.samples.is_empty();
        self.queue.wait_while(self.patience, empty).map(drop)
    }
}

impl Write for Sink {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        let held = self.queue.held;
        let full = |state: &State| state.samples.len() >= held;
        let mut state = self.queue.wait_while(self.patience, full)?;
        let mut taken = 0;
        for &byte in bytes {
            match self.half.take() {
                None => self.half = Some(byte),
                Some(low) => state.samples.push_back(i16::from_le_bytes([low, byte])),
            }
            taken += 1;
            if state.samples.len() >= held {
                break;
            }
        }
        Ok(taken)
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// The sound card playing what is written to it, until it is let go.
#[cfg(windows)]
pub struct Speaker {
    sink: Sink,
    _stream: cpal::Stream,
}

#[cfg(windows)]
impl Speaker {
    /// The system's own output, for 16-bit mono sound of `rate`: Windows
    /// makes of it what the card takes, and follows the user to another.
    pub fn open(rate: u32) -> Result<Self, String> {
        use cpal::ErrorKind;
        use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
        let device = cpal::default_host()
            .default_output_device()
            .ok_or("there is no sound output")?;
        let config = cpal::StreamConfig {
            channels: 1,
            sample_rate: rate,
            buffer_size: cpal::BufferSize::Default,
        };
        let queue = Queue::new(rate);
        let (from, told) = (queue.clone(), queue.clone());
        let stream = device
            .build_output_stream(
                config,
                move |out: &mut [i16], _: &cpal::OutputCallbackInfo| from.take(out),
                move |err: cpal::Error| match err.kind() {
                    // It plays on.
                    ErrorKind::DeviceChanged | ErrorKind::RealtimeDenied | ErrorKind::Xrun => {}
                    _ => told.stop(err.to_string()),
                },
                None,
            )
            .map_err(|err| err.to_string())?;
        stream.play().map_err(|err| err.to_string())?;
        Ok(Speaker {
            sink: Sink::new(queue),
            _stream: stream,
        })
    }

    /// Plays `sound` to its end.
    pub fn play(mut self, sound: &[u8]) -> io::Result<()> {
        self.sink.write_all(sound)?;
        self.sink.finish()?;
        // What the card has taken and not played yet.
        std::thread::sleep(Duration::from_millis(150));
        Ok(())
    }
}

#[cfg(windows)]
impl Write for Speaker {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.sink.write(bytes)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.sink.flush()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bytes(samples: &[i16]) -> Vec<u8> {
        samples.iter().flat_map(|s| s.to_le_bytes()).collect()
    }

    fn taken(queue: &Queue, count: usize) -> Vec<i16> {
        let mut out = vec![-1; count];
        queue.take(&mut out);
        out
    }

    #[test]
    fn the_sound_begins_once_half_a_second_waits_and_gathers_again_after_a_break() {
        let queue = Queue::new(8);
        let mut sink = Sink::new(queue.clone());
        sink.write_all(&bytes(&[1, 2, 3])).unwrap();
        assert_eq!(taken(&queue, 2), [0, 0]);
        sink.write_all(&bytes(&[4])).unwrap();
        assert_eq!(taken(&queue, 3), [1, 2, 3]);
        // It ran out: silence, until there is half a second again.
        assert_eq!(taken(&queue, 3), [4, 0, 0]);
        sink.write_all(&bytes(&[5, 6, 7])).unwrap();
        assert_eq!(taken(&queue, 1), [0]);
        sink.write_all(&bytes(&[8])).unwrap();
        assert_eq!(taken(&queue, 4), [5, 6, 7, 8]);
    }

    /// `cargo test -p sdr-viewer -- --ignored live_`: two beeps.
    #[cfg(windows)]
    #[test]
    #[ignore = "needs a sound output"]
    fn live_the_sound_card_plays_the_tone_to_its_end() {
        let began = std::time::Instant::now();
        crate::alerts::play_tone(&crate::alerts::wav()).unwrap();
        let took = began.elapsed().as_secs_f64();
        assert!((0.32..3.0).contains(&took), "{took}");
    }

    #[test]
    fn a_sample_may_come_in_two_writes() {
        let queue = Queue::new(2);
        let mut sink = Sink::new(queue.clone());
        let sound = bytes(&[0x1234]);
        sink.write_all(&sound[..1]).unwrap();
        assert_eq!(taken(&queue, 1), [0]);
        sink.write_all(&sound[1..]).unwrap();
        assert_eq!(taken(&queue, 1), [0x1234]);
    }

    #[test]
    fn a_write_waits_for_room_and_the_end_for_the_last_sample() {
        let queue = Queue::new(8);
        let mut sink = Sink::new(queue.clone());
        let writer = std::thread::spawn(move || {
            let sound: Vec<i16> = (1..=30).collect();
            sink.write_all(&bytes(&sound)).unwrap();
            // Shorter than what a beginning waits for, it goes out too.
            sink.finish().unwrap();
        });
        let mut heard = Vec::new();
        while heard.len() < 30 {
            let waiting = queue.lock().samples.len();
            assert!(waiting <= 8, "{waiting}");
            heard.extend(taken(&queue, 1).into_iter().filter(|&s| s != 0));
            std::thread::yield_now();
        }
        writer.join().unwrap();
        assert_eq!(heard, (1..=30).collect::<Vec<i16>>());
    }

    #[test]
    fn a_sound_card_that_stopped_or_stands_still_fails_the_write() {
        let queue = Queue::new(2);
        let mut sink = Sink::new(queue.clone());
        sink.patience = Duration::from_millis(1);
        let told = sink.write_all(&bytes(&[1; 10])).unwrap_err();
        assert_eq!(told.to_string(), "the sound card takes nothing");
        queue.stop("unplugged".into());
        let told = sink.write_all(&bytes(&[1])).unwrap_err();
        assert_eq!(told.to_string(), "unplugged");
        assert_eq!(sink.finish().unwrap_err().to_string(), "unplugged");
    }
}
