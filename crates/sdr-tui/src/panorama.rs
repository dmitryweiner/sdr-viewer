//! The panorama's state (the plan's 5.7): a range wider than the
//! receiver's band, swept piece by piece again and again; the strongest
//! level each frequency reached, how often it was above the floor, and
//! the passes, newest first. Only this run's: `m` starts it afresh.

use std::collections::VecDeque;
use std::time::Duration;

use sdr_core::Hop;
use sdr_core::bands::BANDS;
use sdr_core::units::parse_hz;

/// The range is kept in this many bins, whatever its width: more than
/// any terminal's columns.
pub const BINS: usize = 4096;

/// The passes kept for the waterfall.
pub const PASSES: usize = 200;

/// A frequency is busy in a pass when it stood this far above its piece's
/// floor: the level from which the log shows events.
pub const ABOVE_DB: f32 = sdr_detect::channel::MIN_ABOVE_DB;

/// The range at first: the narrowest named band around the frequency
/// that is at least two pieces wide and no wider than a pass of a couple
/// of seconds, or this much around it.
const DEFAULT_SPAN_HZ: f64 = 10e6;
const MIN_BAND_HZ: f64 = 4e6;
const MAX_BAND_HZ: f64 = 40e6;

/// The lowest and the highest frequency an RTL-SDR's tuner reaches.
const LOWEST_HZ: f64 = 24e6;
const HIGHEST_HZ: f64 = 1766e6;

/// `[` and `]` step through the bands of the table at least this wide:
/// narrower ones are a part of one piece.
const MIN_STEP_BAND_HZ: f64 = 1e6;

/// Bands whose edges are this close, in hertz, are one.
const SAME_HZ: f64 = 1.0;

/// One pass over the range: the strongest level per bin, none where it
/// has not been measured yet.
#[derive(Debug, Clone, PartialEq)]
pub struct Pass {
    pub number: u64,
    pub levels: Vec<Option<f32>>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct PanoramaView {
    low_hz: f64,
    high_hz: f64,
    /// A sweep of the range goes on.
    sweeping: bool,
    max_hold: Vec<Option<f32>>,
    /// Per bin, in how many pieces measured it was above the floor, and in
    /// how many it was measured.
    above: Vec<u32>,
    seen: Vec<u32>,
    passes: VecDeque<Pass>,
    /// The latest pass's first piece: its number and when it ended.
    pass_began: Option<(u64, Duration)>,
    /// How long the latest whole pass took.
    pass_time: Option<Duration>,
    /// The cursor, as a share of the range.
    cursor: Option<f64>,
}

impl PanoramaView {
    pub fn new(low_hz: f64, high_hz: f64) -> Self {
        PanoramaView {
            low_hz,
            high_hz,
            sweeping: false,
            max_hold: vec![None; BINS],
            above: vec![0; BINS],
            seen: vec![0; BINS],
            passes: VecDeque::new(),
            pass_began: None,
            pass_time: None,
            cursor: None,
        }
    }

    /// The range around `center_hz` at first.
    pub fn around(center_hz: f64) -> Self {
        let (low_hz, high_hz) = default_range(center_hz);
        PanoramaView::new(low_hz, high_hz)
    }

    pub fn range(&self) -> (f64, f64) {
        (self.low_hz, self.high_hz)
    }

    /// Another range: what was gathered of the old one goes.
    pub fn set_range(&mut self, low_hz: f64, high_hz: f64) {
        let sweeping = self.sweeping;
        *self = PanoramaView::new(low_hz, high_hz);
        self.sweeping = sweeping;
    }

    pub fn sweeping(&self) -> bool {
        self.sweeping
    }

    pub fn set_sweeping(&mut self, sweeping: bool) {
        self.sweeping = sweeping;
    }

    /// Forgets what was gathered: `m`.
    pub fn clear(&mut self) {
        self.set_range(self.low_hz, self.high_hz);
    }

    /// Takes in a piece of the range.
    pub fn on_hop(&mut self, hop: &Hop) {
        if hop.max_db.len() < 2 {
            return;
        }
        if hop.index == 0 {
            if let Some((pass, began)) = self.pass_began
                && pass + 1 == hop.pass
            {
                self.pass_time = Some(hop.time.saturating_sub(began));
            }
            self.pass_began = Some((hop.pass, hop.time));
        }
        if self
            .passes
            .front()
            .is_none_or(|pass| pass.number != hop.pass)
        {
            self.passes.push_front(Pass {
                number: hop.pass,
                levels: vec![None; BINS],
            });
            self.passes.truncate(PASSES);
        }
        let bin_hz = (hop.high_hz - hop.low_hz) / (hop.max_db.len() - 1) as f64;
        // The strongest of the piece's bins in each of ours.
        let mut levels: Vec<Option<f32>> = vec![None; BINS];
        for (index, &db) in hop.max_db.iter().enumerate() {
            let hz = hop.low_hz + index as f64 * bin_hz;
            let (from_hz, to_hz) = (hz - bin_hz / 2.0, hz + bin_hz / 2.0);
            if to_hz < self.low_hz || from_hz > self.high_hz {
                continue;
            }
            let (from, to) = (self.bin(from_hz), self.bin(to_hz));
            for level in &mut levels[from..=to] {
                *level = Some(level.map_or(db, |level| level.max(db)));
            }
        }
        let pass = &mut self.passes[0].levels;
        for (bin, level) in levels.into_iter().enumerate() {
            let Some(db) = level else { continue };
            let most = |was: Option<f32>| Some(was.map_or(db, |was| was.max(db)));
            self.max_hold[bin] = most(self.max_hold[bin]);
            pass[bin] = most(pass[bin]);
            self.seen[bin] += 1;
            if db >= hop.floor_db + ABOVE_DB {
                self.above[bin] += 1;
            }
        }
    }

    /// The bin `hz` is in, the first or the last beyond the range.
    fn bin(&self, hz: f64) -> usize {
        let share = (hz - self.low_hz) / (self.high_hz - self.low_hz);
        ((share.max(0.0) * BINS as f64) as usize).min(BINS - 1)
    }

    pub fn max_hold(&self) -> &[Option<f32>] {
        &self.max_hold
    }

    /// The share of the pieces that measured a bin in which it was above
    /// the floor; none before one did.
    pub fn busy(&self, bin: usize) -> Option<f32> {
        (self.seen[bin] > 0).then(|| self.above[bin] as f32 / self.seen[bin] as f32)
    }

    /// The passes, newest first.
    pub fn passes(&self) -> impl Iterator<Item = &Pass> {
        self.passes.iter()
    }

    /// The number of the pass going on, and how long the last whole one
    /// took.
    pub fn pass(&self) -> Option<(u64, Option<Duration>)> {
        self.passes
            .front()
            .map(|pass| (pass.number, self.pass_time))
    }

    /// The frequency at `share` of the range.
    pub fn hz(&self, share: f64) -> f64 {
        self.low_hz + share * (self.high_hz - self.low_hz)
    }

    pub fn cursor(&self) -> Option<f64> {
        self.cursor
    }

    /// Moves the cursor by a share of the range; the first move puts it
    /// in the middle.
    pub fn move_cursor(&mut self, by: f64) {
        self.cursor = Some(self.cursor.map_or(0.5, |at| (at + by).clamp(0.0, 1.0)));
    }

    pub fn release_cursor(&mut self) {
        self.cursor = None;
    }
}

/// A range typed: "430-440" in megahertz, or with units as a frequency
/// is typed ("430M-440M", "1.2G-1.3G"); the lower first.
pub fn parse_range(text: &str) -> Option<(f64, f64)> {
    let hz = |part: &str| {
        let part = part.trim();
        match part.chars().last()?.is_ascii_digit() {
            true => part
                .parse::<f64>()
                .ok()
                .filter(|mhz| mhz.is_finite())
                .map(|mhz| mhz * 1e6),
            false => parse_hz(part),
        }
    };
    let (low, high) = text.split_once('-')?;
    let (low, high) = (hz(low)?, hz(high)?);
    (0.0 <= low && low < high).then_some((low, high))
}

/// The ranges `[` and `]` step through, from the lowest: the bands of the
/// table at least `MIN_STEP_BAND_HZ` wide, as far as the tuner reaches,
/// then the tuner's whole.
pub fn ranges() -> Vec<(f64, f64, &'static str)> {
    let mut ranges: Vec<(f64, f64, &'static str)> = BANDS
        .iter()
        .filter(|band| band.high_hz - band.low_hz >= MIN_STEP_BAND_HZ)
        .filter(|band| band.low_hz < HIGHEST_HZ)
        .map(|band| (band.low_hz, band.high_hz.min(HIGHEST_HZ), band.name))
        .collect();
    ranges.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.total_cmp(&b.1)));
    ranges.push((LOWEST_HZ, HIGHEST_HZ, "the whole tuner"));
    ranges
}

/// The name of a range that is one of `ranges`.
pub fn range_name(low_hz: f64, high_hz: f64) -> Option<&'static str> {
    let same = |a: f64, b: f64| (a - b).abs() < SAME_HZ;
    ranges()
        .into_iter()
        .find(|&(low, high, _)| same(low, low_hz) && same(high, high_hz))
        .map(|(_, _, name)| name)
}

/// The range after `current` among `ranges` (`by` 1), or before it (-1),
/// round from the end to the start; one not among them is placed by its
/// lowest frequency.
pub fn step_range((low_hz, high_hz): (f64, f64), by: isize) -> (f64, f64) {
    let ranges = ranges();
    let count = ranges.len() as isize;
    let at = |index: isize| {
        let (low, high, _) = ranges[index.rem_euclid(count) as usize];
        (low, high)
    };
    let same = |a: f64, b: f64| (a - b).abs() < SAME_HZ;
    if let Some(index) = ranges
        .iter()
        .position(|&(low, high, _)| same(low, low_hz) && same(high, high_hz))
    {
        return at(index as isize + by);
    }
    // Among the bands, in order; the whole tuner comes after them all.
    let bands = &ranges[..ranges.len() - 1];
    let after = bands.iter().position(|&(low, _, _)| low > low_hz);
    let after = after.map_or(count - 1, |index| index as isize);
    match by {
        by if by > 0 => at(after + by - 1),
        by => at(after + by),
    }
}

/// "430.000–440.000 MHz": a range, its unit once.
pub fn format_range(low_hz: f64, high_hz: f64) -> String {
    let low = sdr_core::units::format_hz(low_hz);
    let high = sdr_core::units::format_hz(high_hz);
    match (low.rsplit_once(' '), high.rsplit_once(' ')) {
        (Some((low, unit)), Some((_, same))) if unit == same => format!("{low}–{high}"),
        _ => format!("{low}–{high}"),
    }
}

/// The range a panorama begins with around `center_hz`: the narrowest
/// band of the table around it from `MIN_BAND_HZ` to `MAX_BAND_HZ` wide,
/// or `DEFAULT_SPAN_HZ` around it, no lower than the tuner reaches.
pub fn default_range(center_hz: f64) -> (f64, f64) {
    let width = |band: &&sdr_core::bands::Band| band.high_hz - band.low_hz;
    let band = BANDS
        .iter()
        .filter(|band| (band.low_hz..=band.high_hz).contains(&center_hz))
        .filter(|band| (MIN_BAND_HZ..=MAX_BAND_HZ).contains(&width(band)))
        .min_by(|a, b| width(a).total_cmp(&width(b)));
    match band {
        Some(band) => (band.low_hz, band.high_hz),
        None => {
            let low_hz = (center_hz - DEFAULT_SPAN_HZ / 2.0).max(LOWEST_HZ);
            (low_hz, low_hz + DEFAULT_SPAN_HZ)
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// A piece of 430–440 MHz: 2 MHz from `low_mhz`, 2001 bins of 1 kHz
    /// at `floor_db` but for a signal at `signal_mhz`.
    pub(crate) fn hop(
        pass: u64,
        index: usize,
        low_mhz: f64,
        signal: Option<(f64, f32)>,
        secs: f64,
    ) -> Hop {
        let low_hz = low_mhz * 1e6;
        let max_db = (0..2001)
            .map(|bin| match signal {
                Some((mhz, db)) if (low_hz + bin as f64 * 1e3 - mhz * 1e6).abs() < 500.0 => db,
                _ => -90.0,
            })
            .collect();
        Hop {
            pass,
            index,
            hops: 5,
            low_hz,
            high_hz: low_hz + 2e6,
            max_db,
            floor_db: -90.0,
            time: Duration::from_secs_f64(secs),
        }
    }

    fn bin_of(view: &PanoramaView, mhz: f64) -> usize {
        view.bin(mhz * 1e6)
    }

    #[test]
    fn a_range_begins_with_the_band_the_frequency_is_in_or_around_it() {
        // 433.92 MHz: the ISM band is too narrow, the 70 cm one is not.
        assert_eq!(default_range(433.92e6), (430e6, 440e6));
        assert_eq!(default_range(919.375e6), (915e6, 921e6));
        // In no band of the table, or only in one wider than 40 MHz (the
        // military airband): 10 MHz around it.
        assert_eq!(default_range(700e6), (695e6, 705e6));
        assert_eq!(default_range(300e6), (295e6, 305e6));
        assert_eq!(default_range(100e6), (87.5e6, 108e6));
        // Not below the tuner.
        assert_eq!(default_range(25e6), (24e6, 34e6));
        assert_eq!(PanoramaView::around(433.92e6).range(), (430e6, 440e6));
    }

    #[test]
    fn pieces_fill_the_max_hold_and_the_pass_they_belong_to() {
        let mut view = PanoramaView::new(430e6, 440e6);
        view.on_hop(&hop(0, 0, 430.0, Some((431.0, -40.0)), 0.1));
        view.on_hop(&hop(0, 1, 432.0, None, 0.2));
        let bin = bin_of(&view, 431.0);
        assert_eq!(view.max_hold()[bin], Some(-40.0));
        assert_eq!(view.max_hold()[bin_of(&view, 433.0)], Some(-90.0));
        // Not measured yet.
        assert_eq!(view.max_hold()[bin_of(&view, 437.0)], None);
        assert_eq!(view.pass(), Some((0, None)));
        // The next pass: the signal is gone from it, kept in the max hold.
        view.on_hop(&hop(1, 0, 430.0, None, 0.6));
        assert_eq!(view.pass(), Some((1, Some(Duration::from_millis(500)))));
        let passes: Vec<&Pass> = view.passes().collect();
        assert_eq!(passes.len(), 2);
        assert_eq!(passes[0].levels[bin], Some(-90.0));
        assert_eq!(passes[1].levels[bin], Some(-40.0));
        assert_eq!(view.max_hold()[bin], Some(-40.0));
    }

    #[test]
    fn busy_is_the_share_of_the_pieces_a_frequency_was_above_the_floor() {
        let mut view = PanoramaView::new(430e6, 440e6);
        for pass in 0..4 {
            let signal = (pass % 2 == 0).then_some((431.0, -75.0));
            view.on_hop(&hop(pass, 0, 430.0, signal, pass as f64));
        }
        assert_eq!(view.busy(bin_of(&view, 431.0)), Some(0.5));
        assert_eq!(view.busy(bin_of(&view, 431.5)), Some(0.0));
        assert_eq!(view.busy(bin_of(&view, 435.0)), None);
        // 9 dB over the floor is not busy.
        view.on_hop(&hop(4, 0, 430.0, Some((431.5, -81.0)), 4.0));
        assert_eq!(view.busy(bin_of(&view, 431.5)), Some(0.0));
    }

    #[test]
    fn only_the_newest_passes_are_kept_and_another_range_starts_afresh() {
        let mut view = PanoramaView::new(430e6, 440e6);
        for pass in 0..PASSES as u64 + 5 {
            view.on_hop(&hop(pass, 0, 430.0, None, pass as f64));
        }
        assert_eq!(view.passes().count(), PASSES);
        assert_eq!(view.passes().next().unwrap().number, PASSES as u64 + 4);
        view.set_sweeping(true);
        view.set_range(915e6, 921e6);
        assert_eq!(view.range(), (915e6, 921e6));
        assert_eq!(view.passes().count(), 0);
        assert!(view.max_hold().iter().all(Option::is_none));
        assert!(view.sweeping());
        // A piece outside the range leaves nothing.
        view.on_hop(&hop(0, 0, 430.0, None, 0.0));
        assert!(view.max_hold().iter().all(Option::is_none));
    }

    #[test]
    fn a_range_is_typed_in_megahertz_or_with_units() {
        assert_eq!(parse_range("430-440"), Some((430e6, 440e6)));
        assert_eq!(parse_range("433.05-434.79"), Some((433.05e6, 434.79e6)));
        assert_eq!(parse_range("430M-440M"), Some((430e6, 440e6)));
        assert_eq!(parse_range("1.2G-1300"), Some((1.2e9, 1.3e9)));
        for wrong in ["440-430", "430", "430-", "-440", "a-b", ""] {
            assert_eq!(parse_range(wrong), None, "{wrong}");
        }
    }

    #[test]
    fn the_bands_a_megahertz_wide_and_the_whole_tuner_are_stepped_through() {
        let ranges = ranges();
        let names: Vec<&str> = ranges.iter().map(|range| range.2).collect();
        assert!(names.contains(&"ISM 433 / LPD") && names.contains(&"ISM 915"));
        // Narrower than a megahertz: inside a piece.
        assert!(!names.contains(&"PMR446") && !names.contains(&"AIS"));
        assert_eq!(names.last(), Some(&"the whole tuner"));
        assert!(
            ranges
                .windows(2)
                .take(ranges.len() - 2)
                .all(|pair| pair[0].0 <= pair[1].0)
        );
        assert_eq!(range_name(915e6, 921e6), Some("ISM 915"));
        assert_eq!(range_name(24e6, 1766e6), Some("the whole tuner"));
        assert_eq!(range_name(915e6, 920e6), None);
    }

    #[test]
    fn stepping_goes_to_the_band_before_or_after_and_round() {
        // From a band of the table: its neighbours.
        assert_eq!(step_range((430e6, 440e6), 1), (433.05e6, 434.79e6));
        assert_eq!(step_range((433.05e6, 434.79e6), -1), (430e6, 440e6));
        // From a range typed: by its lowest frequency.
        assert_eq!(step_range((431e6, 432e6), 1), (433.05e6, 434.79e6));
        assert_eq!(step_range((431e6, 432e6), -1), (430e6, 440e6));
        // Round: after the whole tuner the lowest band, and back.
        let first = ranges()[0];
        assert_eq!(step_range((24e6, 1766e6), 1), (first.0, first.1));
        assert_eq!(step_range((first.0, first.1), -1), (24e6, 1766e6));
        // A band reaching beyond the tuner ends where it does; above every
        // band the next is the whole tuner.
        assert_eq!(step_range((1700e6, 1705e6), 1), (1710e6, 1766e6));
        assert_eq!(step_range((1750e6, 1755e6), 1), (24e6, 1766e6));
    }

    #[test]
    fn a_range_is_written_with_its_unit_once() {
        assert_eq!(format_range(430e6, 440e6), "430.000–440.000 MHz");
        assert_eq!(format_range(900e6, 1.2e9), "900.000 MHz–1.200 GHz");
    }

    #[test]
    fn the_cursor_starts_in_the_middle_and_stays_in_the_range() {
        let mut view = PanoramaView::new(430e6, 440e6);
        assert_eq!(view.cursor(), None);
        view.move_cursor(0.1);
        assert_eq!(view.cursor(), Some(0.5));
        view.move_cursor(-0.25);
        assert_eq!(view.hz(view.cursor().unwrap()), 432.5e6);
        view.move_cursor(-1.0);
        assert_eq!(view.cursor(), Some(0.0));
        view.release_cursor();
        assert_eq!(view.cursor(), None);
    }

    #[test]
    fn a_narrow_range_finer_than_a_piece_s_bins_has_no_holes() {
        let mut view = PanoramaView::new(433.05e6, 434.79e6);
        let mut piece = hop(0, 0, 432.9, None, 0.0);
        piece.high_hz = piece.low_hz + 2000.0 * 1e3;
        view.on_hop(&piece);
        assert!(view.max_hold().iter().all(Option::is_some));
    }
}
