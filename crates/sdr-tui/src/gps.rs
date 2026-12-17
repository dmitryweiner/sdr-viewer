//! Where the receiver is, as `gpsd` tells: the status line's word of the
//! GPS, and the place the mesh's card and the decoders' rows measure
//! their distances from.

use sdr_gps::{Fix, GpsUpdate, Mode, Place, Sky};

/// A fix older than this is no longer where the receiver is: a GPS tells
/// one a second, and stops when its power or `gpsd` goes.
pub const STALE_S: u64 = 5;

/// The GPS as `gpsd` told it.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct GpsView {
    /// The latest fix, and when it came: Unix seconds of the wall clock.
    fix: Option<(Fix, u64)>,
    sky: Option<Sky>,
    now: u64,
}

/// What the status line tells of the GPS, once `gpsd` has told a fix.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GpsState {
    /// Where it is (`Mode::TwoD` or `ThreeD`), of how many satellites.
    Fix { mode: Mode, used: Option<u32> },
    /// It tells, but knows no place yet.
    NoFix,
    /// It has told nothing for `STALE_S`.
    Silent,
}

impl GpsView {
    pub fn on_update(&mut self, update: GpsUpdate) {
        match update {
            GpsUpdate::Fix(fix) => self.fix = Some((fix, self.now)),
            GpsUpdate::Sky(sky) => self.sky = Some(sky),
            // A connection that goes is told by the fix's age.
            GpsUpdate::Connecting(_) | GpsUpdate::Lost(_) => {}
        }
    }

    /// The wall clock, Unix seconds.
    pub fn set_now(&mut self, now: u64) {
        self.now = now;
    }

    /// The latest fix, while it is fresh.
    fn fresh(&self) -> Option<&Fix> {
        let (fix, at) = self.fix.as_ref()?;
        (self.now.saturating_sub(*at) <= STALE_S).then_some(fix)
    }

    /// Where the receiver is: the place of a fix of the last `STALE_S`.
    pub fn here(&self) -> Option<Place> {
        self.fresh()?.place
    }

    /// None before `gpsd` has told a fix: there is no GPS to speak of.
    pub fn state(&self) -> Option<GpsState> {
        self.fix.as_ref()?;
        Some(match self.fresh() {
            None => GpsState::Silent,
            Some(Fix {
                mode: Mode::NoFix, ..
            }) => GpsState::NoFix,
            Some(fix) => GpsState::Fix {
                mode: fix.mode,
                used: self.sky.map(|sky| sky.used),
            },
        })
    }
}

/// "850 m", "1.1 km", "23 km".
pub fn format_metres(metres: f64) -> String {
    if metres < 1_000.0 {
        format!("{metres:.0} m")
    } else if metres < 10_000.0 {
        format!("{:.1} km", metres / 1_000.0)
    } else {
        format!("{:.0} km", metres / 1_000.0)
    }
}

/// A span of time as long as it matters, rounded to its smaller unit:
/// "8 d 2 h", "3 h 12 min", "4 min 10 s", "45 s".
pub fn format_span(ms: u64) -> String {
    let units = [
        (86_400_000, "d"),
        (3_600_000, "h"),
        (60_000, "min"),
        (1_000, "s"),
    ];
    let largest = units.iter().position(|&(unit, _)| ms >= unit).unwrap_or(3);
    let (unit, name) = units[largest];
    let Some(&(next, next_name)) = units.get(largest + 1) else {
        return format!("{} {name}", (ms + unit / 2) / unit);
    };
    let rounded = (ms + next / 2) / next;
    let (whole, more) = (rounded / (unit / next), rounded % (unit / next));
    match more {
        0 => format!("{whole} {name}"),
        more => format!("{whole} {name} {more} {next_name}"),
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// 2026-12-06 14:23:20 UTC.
    pub(crate) const NOW: u64 = 1_796_567_000;

    /// The satellites' time of a `fix`, Unix milliseconds: a clock read
    /// as it came that is right.
    pub(crate) const GPS_MS: i64 = 1_796_567_000_000;

    pub(crate) const HERE: Place = Place {
        latitude: 32.81,
        longitude: 34.99,
    };

    pub(crate) fn fix(mode: Mode) -> GpsUpdate {
        GpsUpdate::Fix(Fix {
            mode,
            place: (mode != Mode::NoFix).then_some(HERE),
            altitude_m: (mode == Mode::ThreeD).then_some(107.8),
            time_unix_ms: Some(1_796_567_000_000),
        })
    }

    /// A view that has had a fix of `mode` at `NOW`.
    pub(crate) fn view(mode: Mode) -> GpsView {
        let mut view = GpsView::default();
        view.set_now(NOW);
        view.on_update(fix(mode));
        view
    }

    #[test]
    fn nothing_is_told_before_a_fix_comes() {
        let mut view = GpsView::default();
        view.set_now(NOW);
        assert_eq!((view.state(), view.here()), (None, None));
        // gpsd answers, the module is not powered.
        view.on_update(GpsUpdate::Connecting("localhost:2947".into()));
        view.on_update(GpsUpdate::Sky(Sky { used: 0, seen: 0 }));
        assert_eq!((view.state(), view.here()), (None, None));
    }

    #[test]
    fn a_fix_tells_where_and_of_how_many_satellites() {
        let mut view = view(Mode::ThreeD);
        let used = |view: &GpsView| match view.state() {
            Some(GpsState::Fix { used, .. }) => used,
            state => panic!("{state:?}"),
        };
        assert_eq!(used(&view), None);
        view.on_update(GpsUpdate::Sky(Sky { used: 7, seen: 11 }));
        assert_eq!(
            view.state(),
            Some(GpsState::Fix {
                mode: Mode::ThreeD,
                used: Some(7)
            })
        );
        assert_eq!(view.here(), Some(HERE));
        let view = super::tests::view(Mode::TwoD);
        assert!(matches!(
            view.state(),
            Some(GpsState::Fix {
                mode: Mode::TwoD,
                ..
            })
        ));
        assert_eq!(view.here(), Some(HERE));
    }

    #[test]
    fn without_a_fix_there_is_no_place() {
        let mut view = view(Mode::ThreeD);
        view.on_update(fix(Mode::NoFix));
        assert_eq!((view.state(), view.here()), (Some(GpsState::NoFix), None));
    }

    #[test]
    fn a_fix_goes_stale_when_the_gps_falls_silent() {
        let mut view = view(Mode::ThreeD);
        view.set_now(NOW + STALE_S);
        assert_eq!(view.here(), Some(HERE));
        view.set_now(NOW + STALE_S + 1);
        assert_eq!((view.state(), view.here()), (Some(GpsState::Silent), None));
        // The connection's going changes nothing of it; a new fix does.
        view.on_update(GpsUpdate::Lost("gpsd closed the connection".into()));
        assert_eq!(view.state(), Some(GpsState::Silent));
        view.on_update(fix(Mode::TwoD));
        assert_eq!(view.here(), Some(HERE));
    }

    #[test]
    fn a_span_is_told_in_its_two_largest_units() {
        let (minute, hour, day) = (60_000, 3_600_000, 86_400_000);
        assert_eq!(format_span(8 * day + 2 * hour + 5 * minute), "8 d 2 h");
        assert_eq!(format_span(2 * day), "2 d");
        assert_eq!(format_span(3 * hour + 12 * minute + 9_000), "3 h 12 min");
        assert_eq!(format_span(4 * minute + 10_400), "4 min 10 s");
        assert_eq!(format_span(45_900), "46 s");
        // gpsd's lag is no part of it: rounded to what is told.
        assert_eq!(format_span(8 * day - 300), "8 d");
        assert_eq!(format_span(2 * hour - 25_000), "2 h");
    }

    #[test]
    fn metres_are_told_as_closely_as_they_matter() {
        assert_eq!(format_metres(849.6), "850 m");
        assert_eq!(format_metres(1_112.0), "1.1 km");
        assert_eq!(format_metres(23_456.0), "23 km");
    }
}
