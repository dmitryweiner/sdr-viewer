//! A time axis of the wall clock (Unix seconds), now at its right end,
//! whose columns begin on round times — whole minutes at a minute a
//! column — so that all its rows step at once; the clock's marks along
//! it. The Meshtastic pulse's and the decoders'. No drawing here.

/// Seconds to a column.
pub const SCALES: [u64; 6] = [10, 30, 60, 300, 900, 3600];

/// The clock's marks are this far apart, the first of these that is a
/// whole number of columns, and enough of them.
const MARK_STEPS: [u64; 12] = [
    60, 120, 300, 600, 900, 1800, 3600, 7200, 10_800, 21_600, 43_200, 86_400,
];
const MARK_COLUMNS: u64 = 12;

#[derive(Debug, Clone)]
pub struct TimeAxis {
    /// Of `SCALES`.
    scale: usize,
    now: u64,
    utc_offset_s: i32,
}

impl TimeAxis {
    /// An axis at `SCALES[scale]` a column.
    pub fn new(scale: usize) -> Self {
        TimeAxis {
            scale: scale.min(SCALES.len() - 1),
            now: 0,
            utc_offset_s: 0,
        }
    }

    /// The wall clock, Unix seconds: where the right end is.
    pub fn set_now(&mut self, now: u64) {
        self.now = now;
    }

    pub fn now(&self) -> u64 {
        self.now
    }

    /// The offset of the local time from UTC, for the clock's marks.
    pub fn set_utc_offset(&mut self, seconds: i32) {
        self.utc_offset_s = seconds;
    }

    /// "14:30": the local time of day at `unix_s`.
    pub fn time_of_day(&self, unix_s: u64) -> String {
        let local = unix_s as i64 + i64::from(self.utc_offset_s);
        let of_day = local.rem_euclid(86_400);
        format!("{:02}:{:02}", of_day / 3600, of_day % 3600 / 60)
    }

    /// How many of `times` fall in each of `columns`, up to the one now
    /// is in, the oldest first; none before `from`, or after now.
    pub fn count<'a>(
        &self,
        times: impl IntoIterator<Item = &'a u64>,
        from: u64,
        columns: usize,
    ) -> Vec<u32> {
        let scale = self.seconds_per_column();
        let mut cells = vec![0; columns];
        for &time in times
            .into_iter()
            .filter(|&&time| (from..=self.now).contains(&time))
        {
            let back = usize::try_from(self.now / scale - time / scale).unwrap_or(usize::MAX);
            if let Some(cell) = columns
                .checked_sub(back.saturating_add(1))
                .and_then(|c| cells.get_mut(c))
            {
                *cell += 1;
            }
        }
        cells
    }

    /// The seconds `column` of `columns` stands for, the last one holding
    /// now: [start, end).
    pub fn column_span(&self, column: usize, columns: usize) -> (u64, u64) {
        let scale = self.seconds_per_column();
        let back = (columns - 1 - column) as u64;
        let start = (self.now / scale).saturating_sub(back) * scale;
        (start, start + scale)
    }

    /// The clock on the axis: the columns of `columns` that begin on a
    /// round time of day, and that time.
    pub fn marks(&self, columns: usize) -> Vec<(usize, String)> {
        let scale = self.seconds_per_column();
        let step = MARK_STEPS
            .into_iter()
            .find(|step| step % scale == 0 && step / scale >= MARK_COLUMNS);
        let Some(step) = step else {
            return Vec::new();
        };
        (0..columns)
            .filter_map(|column| {
                let (start, _) = self.column_span(column, columns);
                let local = start as i64 + i64::from(self.utc_offset_s);
                (local.rem_euclid(step as i64) == 0).then(|| (column, self.time_of_day(start)))
            })
            .collect()
    }

    pub fn seconds_per_column(&self) -> u64 {
        SCALES[self.scale]
    }

    /// "10 s", "5 m", "1 h": what a column stands for.
    pub fn scale_name(&self) -> String {
        match self.seconds_per_column() {
            s if s < 60 => format!("{s} s"),
            s if s < 3600 => format!("{} m", s / 60),
            s => format!("{} h", s / 3600),
        }
    }

    pub fn zoom_in(&mut self) {
        self.scale = self.scale.saturating_sub(1);
    }

    pub fn zoom_out(&mut self) {
        self.scale = (self.scale + 1).min(SCALES.len() - 1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 2026-11-15 14:30:00 UTC.
    const NOON: u64 = 1_763_217_000;

    #[test]
    fn times_are_counted_in_the_columns_that_begin_on_round_times() {
        let mut axis = TimeAxis::new(2);
        axis.set_now(NOON + 30);
        let times = [NOON - 61, NOON - 1, NOON, NOON + 29, NOON + 31];
        // 14:28 · 14:29 · 14:30 (now); the one after now is not.
        assert_eq!(axis.count(&times, 0, 3), [1, 1, 2]);
        assert_eq!(axis.count(&times, NOON, 3), [0, 0, 2]);
        assert_eq!(axis.column_span(2, 3), (NOON, NOON + 60));
    }

    #[test]
    fn the_clock_marks_round_times_of_the_local_day() {
        let mut axis = TimeAxis::new(2);
        axis.set_now(NOON + 30);
        axis.set_utc_offset(7200);
        assert_eq!(axis.time_of_day(NOON), "16:30");
        // A minute a column: a mark every 15 minutes.
        let marks = axis.marks(40);
        assert_eq!(
            marks,
            [
                (9, "16:00".to_string()),
                (24, "16:15".to_string()),
                (39, "16:30".to_string())
            ]
        );
        axis.zoom_out();
        assert_eq!(axis.scale_name(), "5 m");
        axis.zoom_in();
        axis.zoom_in();
        axis.zoom_in();
        axis.zoom_in();
        assert_eq!(axis.scale_name(), "10 s");
    }
}
