//! The client thread's loop: connect to `gpsd`, ask for its reports, tell
//! them, and connect again when the connection goes or was not made
//! (`gpsd` may be started later, or not at all).

use std::io::{self, ErrorKind, Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use crate::report::{self, GpsUpdate};

/// `gpsd`'s port.
pub const PORT: u16 = 2947;

/// Asks `gpsd` for its reports as JSON, each as it comes.
pub const WATCH: &[u8] = b"?WATCH={\"enable\":true,\"json\":true};\n";

/// A line longer than this is no report of `gpsd`'s: what was read of it
/// is let go.
const LONGEST_LINE: usize = 64 * 1024;

/// How long to wait before connecting again.
#[derive(Debug, Clone)]
pub struct Timing {
    pub retry: Duration,
}

impl Default for Timing {
    fn default() -> Self {
        Timing {
            retry: Duration::from_secs(5),
        }
    }
}

/// "localhost" → "localhost:2947"; an address with a port stays.
pub fn with_port(addr: &str) -> String {
    if addr.contains(':') {
        addr.to_string()
    } else {
        format!("{addr}:{PORT}")
    }
}

/// A TCP connection to `addr` that gives up on a read now and then, so
/// that the loop can look at the stop flag. Every address of the name is
/// tried.
pub fn tcp(addr: &str) -> io::Result<TcpStream> {
    let mut failed = io::Error::new(ErrorKind::NotFound, "no such host");
    for target in addr.to_socket_addrs()? {
        match TcpStream::connect_timeout(&target, Duration::from_secs(3)) {
            Ok(stream) => {
                stream.set_read_timeout(Some(Duration::from_millis(200)))?;
                return Ok(stream);
            }
            Err(err) => failed = err,
        }
    }
    Err(failed)
}

/// Tells `gpsd`'s reports at `addr` until `stop` is set or `sink` says no
/// one listens any more (returns false). `connect` opens a connection.
pub fn run<S: Read + Write>(
    addr: &str,
    mut connect: impl FnMut(&str) -> io::Result<S>,
    mut sink: impl FnMut(GpsUpdate) -> bool,
    stop: &AtomicBool,
    timing: &Timing,
) {
    while !stop.load(Ordering::Relaxed) {
        if !sink(GpsUpdate::Connecting(addr.to_string())) {
            return;
        }
        let why = match connect(addr) {
            Ok(stream) => match watch(stream, &mut sink, stop) {
                Some(why) => why,
                None => return,
            },
            Err(err) => err.to_string(),
        };
        if !sink(GpsUpdate::Lost(why)) {
            return;
        }
        wait(timing.retry, stop);
    }
}

/// One connection, from the request to its end: why it was lost, or None
/// when asked to stop.
fn watch<S: Read + Write>(
    mut stream: S,
    sink: &mut impl FnMut(GpsUpdate) -> bool,
    stop: &AtomicBool,
) -> Option<String> {
    if let Err(err) = stream.write_all(WATCH) {
        return Some(err.to_string());
    }
    let mut pending = Vec::new();
    // Within a line too long to be a report, up to its end.
    let mut skipping = false;
    let mut buf = [0_u8; 4096];
    while !stop.load(Ordering::Relaxed) {
        let n = match stream.read(&mut buf) {
            Ok(0) => return Some("gpsd closed the connection".into()),
            Ok(n) => n,
            Err(err) if is_quiet(&err) => continue,
            Err(err) => return Some(err.to_string()),
        };
        pending.extend_from_slice(&buf[..n]);
        while let Some(end) = pending.iter().position(|&byte| byte == b'\n') {
            let line: Vec<u8> = pending.drain(..=end).collect();
            if std::mem::take(&mut skipping) || line.len() > LONGEST_LINE {
                continue;
            }
            let update = report::parse(String::from_utf8_lossy(&line).trim_end());
            if let Some(update) = update
                && !sink(update)
            {
                return None;
            }
        }
        if pending.len() > LONGEST_LINE {
            pending.clear();
            skipping = true;
        }
    }
    None
}

/// A read that only found nothing yet.
fn is_quiet(err: &io::Error) -> bool {
    matches!(
        err.kind(),
        ErrorKind::WouldBlock | ErrorKind::TimedOut | ErrorKind::Interrupted
    )
}

/// Sleeps `how_long`, looking at `stop` every tenth of a second.
fn wait(how_long: Duration, stop: &AtomicBool) {
    let step = Duration::from_millis(100);
    let mut left = how_long;
    while !left.is_zero() && !stop.load(Ordering::Relaxed) {
        let nap = left.min(step);
        std::thread::sleep(nap);
        left -= nap;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::report::{Fix, Mode, Sky};
    use std::collections::VecDeque;
    use std::sync::{Arc, Mutex};

    /// A connection that reads what it was given, then ends; what is
    /// written to it is kept.
    struct Fake {
        reads: VecDeque<io::Result<Vec<u8>>>,
        written: Arc<Mutex<Vec<u8>>>,
    }

    impl Read for Fake {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            match self.reads.pop_front() {
                None => Ok(0),
                Some(Err(err)) => Err(err),
                Some(Ok(mut bytes)) => {
                    // What does not fit is the next read's.
                    let n = bytes.len().min(buf.len());
                    buf[..n].copy_from_slice(&bytes[..n]);
                    if n < bytes.len() {
                        self.reads.push_front(Ok(bytes.split_off(n)));
                    }
                    Ok(n)
                }
            }
        }
    }

    impl Write for Fake {
        fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
            self.written.lock().unwrap().extend_from_slice(buf);
            Ok(buf.len())
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    const NOW: Timing = Timing {
        retry: Duration::ZERO,
    };

    const VERSION: &str =
        r#"{"class":"VERSION","release":"3.25","rev":"3.25","proto_major":3,"proto_minor":15}"#;
    const TPV: &str =
        r#"{"class":"TPV","device":"/dev/ttyS0","mode":1,"time":"2026-12-06T14:21:07.000Z"}"#;
    const SKY: &str = r#"{"class":"SKY","device":"/dev/ttyS0","nSat":11,"uSat":7}"#;

    #[test]
    fn it_asks_tells_whole_lines_and_connects_again_when_gpsd_goes() {
        let written = Arc::new(Mutex::new(Vec::new()));
        // The reports in pieces that do not end with their lines.
        let stream = format!("{VERSION}\n{TPV}\n{SKY}\n").into_bytes();
        let (first, rest) = stream.split_at(VERSION.len() + 20);
        let (second, third) = rest.split_at(rest.len() - 5);
        let mut connections = VecDeque::from([Ok(Fake {
            reads: VecDeque::from([
                Ok(first.to_vec()),
                Err(io::Error::from(ErrorKind::WouldBlock)),
                Ok(second.to_vec()),
                Ok(third.to_vec()),
            ]),
            written: Arc::clone(&written),
        })]);
        let mut updates = Vec::new();
        run(
            "localhost:2947",
            |addr| {
                assert_eq!(addr, "localhost:2947");
                connections
                    .pop_front()
                    .unwrap_or_else(|| Err(io::Error::from(ErrorKind::ConnectionRefused)))
            },
            |update| {
                updates.push(update);
                updates.len() < 6
            },
            &AtomicBool::new(false),
            &NOW,
        );
        assert_eq!(updates[0], GpsUpdate::Connecting("localhost:2947".into()));
        assert_eq!(
            updates[1],
            GpsUpdate::Fix(Fix {
                mode: Mode::NoFix,
                place: None,
                altitude_m: None,
                time_unix_ms: Some(1_796_566_867_000),
            })
        );
        assert_eq!(updates[2], GpsUpdate::Sky(Sky { used: 7, seen: 11 }));
        assert_eq!(
            updates[3],
            GpsUpdate::Lost("gpsd closed the connection".into())
        );
        assert_eq!(updates[4], GpsUpdate::Connecting("localhost:2947".into()));
        assert!(matches!(&updates[5], GpsUpdate::Lost(why) if why.contains("refused")));
        assert_eq!(&written.lock().unwrap()[..], WATCH);
    }

    #[test]
    fn a_line_too_long_to_be_a_report_is_let_go() {
        let mut long = vec![b'x'; LONGEST_LINE + 1];
        long.extend_from_slice(format!("{TPV}\n{SKY}\n").as_bytes());
        let mut connection = Some(Fake {
            reads: VecDeque::from([Ok(long)]),
            written: Arc::new(Mutex::new(Vec::new())),
        });
        let mut updates = Vec::new();
        run(
            "gps:2947",
            |_| {
                connection
                    .take()
                    .ok_or_else(|| io::Error::from(ErrorKind::ConnectionRefused))
            },
            |update| {
                let lost = matches!(update, GpsUpdate::Lost(_));
                updates.push(update);
                !lost
            },
            &AtomicBool::new(false),
            &NOW,
        );
        // The rest of that line, up to its end, is not one either.
        assert_eq!(
            updates[1..],
            [
                GpsUpdate::Sky(Sky { used: 7, seen: 11 }),
                GpsUpdate::Lost("gpsd closed the connection".into())
            ]
        );
    }

    #[test]
    fn the_stop_flag_ends_it_without_a_word() {
        let stop = AtomicBool::new(true);
        let mut updates = Vec::new();
        run(
            "localhost:2947",
            |_| -> io::Result<Fake> { panic!("no connection once stopped") },
            |update| {
                updates.push(update);
                true
            },
            &stop,
            &NOW,
        );
        assert!(updates.is_empty());
    }

    #[test]
    fn localhost_reaches_a_daemon_on_either_address() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let stream = tcp(&format!("localhost:{port}")).unwrap();
        assert!(stream.peer_addr().unwrap().is_ipv4());
    }

    #[test]
    fn an_address_without_a_port_gets_gpsds() {
        assert_eq!(with_port("localhost"), "localhost:2947");
        assert_eq!(with_port("192.168.1.246:2948"), "192.168.1.246:2948");
    }

    /// A real gpsd: `SDR_GPS_ADDR=localhost cargo test -p sdr-gps --
    /// --ignored --nocapture live_` prints what 10 s of it bring.
    #[test]
    #[ignore = "needs a gpsd"]
    fn live_gpsd() {
        let addr = with_port(&std::env::var("SDR_GPS_ADDR").unwrap_or("localhost".into()));
        let stop = AtomicBool::new(false);
        std::thread::scope(|scope| {
            scope.spawn(|| {
                std::thread::sleep(Duration::from_secs(10));
                stop.store(true, Ordering::Relaxed);
            });
            let print = |update| {
                println!("{update:?}");
                true
            };
            run(&addr, tcp, print, &stop, &Timing::default());
        });
    }
}
