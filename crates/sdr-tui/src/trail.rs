//! Where a source was before: its positions of the last hour, of what
//! flies, or of the last day, of a ship, as the pieces of a line.

use std::collections::VecDeque;

use sdr_gps::Place;

use crate::map::Kind;

/// How a kind of source is followed.
#[derive(Debug, Clone, Copy)]
struct Pace {
    /// How far back its positions are shown.
    kept_s: u64,
    /// Positions closer in time than this are one.
    step_s: u64,
    /// A silence longer than this breaks the line.
    gap_s: u64,
}

fn pace(kind: Kind) -> Option<Pace> {
    match kind {
        Kind::Aircraft | Kind::Balloon => Some(Pace {
            kept_s: 3_600,
            step_s: 5,
            gap_s: 5 * 60,
        }),
        Kind::Ship => Some(Pace {
            kept_s: 24 * 3_600,
            step_s: 30,
            gap_s: 30 * 60,
        }),
        Kind::Node | Kind::Own | Kind::Station | Kind::Other => None,
    }
}

/// A piece of a trail; where nothing joins a position to another, its
/// ends are the same place.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Leg {
    pub from: Place,
    pub to: Place,
    /// How high it flew there.
    pub altitude_m: Option<f64>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct Past {
    /// Unix seconds.
    at: u64,
    place: Place,
    altitude_m: Option<f64>,
}

/// The positions of one source, the oldest first.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Trail {
    past: VecDeque<Past>,
}

impl Trail {
    /// A position told at `at`, Unix seconds, in whatever order they come.
    pub fn add(&mut self, kind: Kind, at: u64, place: Place, altitude_m: Option<f64>) {
        let Some(pace) = pace(kind) else { return };
        let newest = self.past.back().map_or(at, |last| last.at.max(at));
        if at + pace.kept_s < newest {
            return;
        }
        let index = self.past.partition_point(|past| past.at <= at);
        let near = |past: Option<&Past>| past.is_some_and(|p| p.at.abs_diff(at) < pace.step_s);
        if near(self.past.get(index)) || near(index.checked_sub(1).and_then(|i| self.past.get(i))) {
            return;
        }
        let past = Past {
            at,
            place,
            altitude_m,
        };
        self.past.insert(index, past);
        while self
            .past
            .front()
            .is_some_and(|p| p.at + pace.kept_s < newest)
        {
            self.past.pop_front();
        }
    }

    /// The line up to `last`, where the source is; none of what was too
    /// long before `now`.
    pub fn legs(&self, kind: Kind, now: u64, last: Place) -> Vec<Leg> {
        let Some(pace) = pace(kind) else {
            return Vec::new();
        };
        let from = now.saturating_sub(pace.kept_s);
        let past: Vec<&Past> = self.past.iter().filter(|past| past.at >= from).collect();
        let mut legs: Vec<Leg> = (past.iter().enumerate())
            .map(|(index, one)| {
                let next = (past.get(index + 1)).filter(|next| next.at - one.at <= pace.gap_s);
                Leg {
                    from: one.place,
                    to: next.map_or(one.place, |next| next.place),
                    altitude_m: one.altitude_m,
                }
            })
            .collect();
        // The latest position may be too close in time to be of the past.
        if let Some(leg) = legs.last_mut() {
            leg.to = last;
        }
        legs
    }

    /// The clock was put right: each time is `moved`.
    pub fn shift(&mut self, moved: impl Fn(u64) -> u64) {
        self.past
            .iter_mut()
            .for_each(|past| past.at = moved(past.at));
        self.past.make_contiguous().sort_by_key(|past| past.at);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const LAST: Place = at(9.0);

    const fn at(latitude: f64) -> Place {
        Place {
            latitude,
            longitude: 34.0,
        }
    }

    /// Positions at these seconds, each at as many degrees north.
    fn trail(kind: Kind, seconds: &[u64]) -> Trail {
        let mut trail = Trail::default();
        for &second in seconds {
            trail.add(kind, second, at(second as f64), Some(second as f64));
        }
        trail
    }

    fn legs(trail: &Trail, kind: Kind, now: u64) -> Vec<(f64, f64)> {
        (trail.legs(kind, now, LAST).iter())
            .map(|leg| (leg.from.latitude, leg.to.latitude))
            .collect()
    }

    #[test]
    fn the_positions_are_joined_in_time_order_up_to_where_it_is() {
        let past = trail(Kind::Aircraft, &[120, 100, 110]);
        let expected = [(100.0, 110.0), (110.0, 120.0), (120.0, 9.0)];
        assert_eq!(legs(&past, Kind::Aircraft, 130), expected);
        let altitudes: Vec<_> = (past.legs(Kind::Aircraft, 130, LAST).iter())
            .map(|leg| leg.altitude_m)
            .collect();
        assert_eq!(altitudes, [Some(100.0), Some(110.0), Some(120.0)]);
        assert_eq!(legs(&Trail::default(), Kind::Aircraft, 130), []);
    }

    #[test]
    fn a_long_silence_breaks_the_line_and_leaves_a_dot() {
        let past = trail(Kind::Aircraft, &[100, 401, 701]);
        let expected = [(100.0, 100.0), (401.0, 701.0), (701.0, 9.0)];
        assert_eq!(legs(&past, Kind::Aircraft, 701), expected);
        // A ship calls seldom: half an hour.
        let past = trail(Kind::Ship, &[100, 1_900, 3_701]);
        let expected = [(100.0, 1_900.0), (1_900.0, 1_900.0), (3_701.0, 9.0)];
        assert_eq!(legs(&past, Kind::Ship, 3_701), expected);
    }

    #[test]
    fn positions_close_in_time_are_one() {
        let past = trail(Kind::Aircraft, &[100, 104, 105, 101, 109, 110]);
        let expected = [(100.0, 105.0), (105.0, 110.0), (110.0, 9.0)];
        assert_eq!(legs(&past, Kind::Aircraft, 110), expected);
    }

    #[test]
    fn what_flies_is_followed_an_hour_and_a_ship_a_day() {
        let past = trail(Kind::Aircraft, &[100, 200, 3_750]);
        assert_eq!(past.past.len(), 2);
        assert_eq!(legs(&past, Kind::Aircraft, 3_750).len(), 2);
        // Gone since, it leaves nothing an hour later.
        assert_eq!(legs(&past, Kind::Aircraft, 3_900).len(), 1);
        assert_eq!(legs(&past, Kind::Aircraft, 8_000), []);
        // What is told late and is too old is not kept.
        let past = trail(Kind::Aircraft, &[4_000, 100]);
        assert_eq!(past.past.len(), 1);
        let past = trail(Kind::Ship, &[100, 1_000, 86_400]);
        assert_eq!(legs(&past, Kind::Ship, 86_400).len(), 3);
    }

    #[test]
    fn what_stands_on_the_ground_leaves_none() {
        for kind in [Kind::Node, Kind::Own, Kind::Station, Kind::Other] {
            let past = trail(kind, &[100, 200]);
            assert_eq!(legs(&past, kind, 200), []);
        }
    }

    #[test]
    fn its_times_move_with_the_clock() {
        let mut past = trail(Kind::Aircraft, &[100, 200]);
        past.shift(|at| at + 10_000);
        assert_eq!(legs(&past, Kind::Aircraft, 10_200).len(), 2);
    }
}
