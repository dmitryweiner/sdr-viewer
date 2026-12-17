//! This machine's clock held against the GPS's time.

use std::time::{Duration, SystemTime};

use crate::report::{Fix, Mode};

/// With a fix, the GPS's time and this machine's clock that differ by
/// more than this are the clock's error: past what `gpsd`'s sentences lag
/// (under a second) and a receiver's error in the leap seconds.
pub const TOLERANCE_MS: i64 = 10_000;

/// How far the GPS's time of `fix` is ahead of this machine's clock, read
/// as the fix came (`system_ms`, Unix milliseconds): with a fix's time
/// only — before one, a receiver may tell a time of its own.
pub fn offset_ms(fix: &Fix, system_ms: i64) -> Option<i64> {
    if fix.mode == Mode::NoFix {
        return None;
    }
    Some(fix.time_unix_ms? - system_ms)
}

/// `time` moved by `delta_ms`, either way.
pub fn shifted(time: SystemTime, delta_ms: i64) -> SystemTime {
    let by = Duration::from_millis(delta_ms.unsigned_abs());
    if delta_ms >= 0 { time + by } else { time - by }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::place::Place;
    use std::time::UNIX_EPOCH;

    fn fix(mode: Mode, time_unix_ms: Option<i64>) -> Fix {
        Fix {
            mode,
            place: (mode != Mode::NoFix).then_some(Place {
                latitude: 32.81,
                longitude: 34.99,
            }),
            altitude_m: None,
            time_unix_ms,
        }
    }

    #[test]
    fn only_a_fix_s_time_is_held_against_the_clock() {
        let gps = 1_796_567_000_000;
        let behind = 8 * 86_400_000;
        assert_eq!(
            offset_ms(&fix(Mode::ThreeD, Some(gps)), gps - behind),
            Some(behind)
        );
        assert_eq!(
            offset_ms(&fix(Mode::TwoD, Some(gps)), gps + 500),
            Some(-500)
        );
        assert_eq!(offset_ms(&fix(Mode::NoFix, Some(gps)), gps - behind), None);
        assert_eq!(offset_ms(&fix(Mode::ThreeD, None), gps), None);
    }

    #[test]
    fn a_time_moves_either_way() {
        let noon = UNIX_EPOCH + Duration::from_secs(1_794_484_800);
        assert_eq!(shifted(noon, 1_500), noon + Duration::from_millis(1_500));
        assert_eq!(shifted(noon, -1_500), noon - Duration::from_millis(1_500));
        assert_eq!(shifted(noon, 0), noon);
    }
}
