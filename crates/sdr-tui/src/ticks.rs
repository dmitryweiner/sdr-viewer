//! Round marks along an axis: frequencies under a spectrum, ages beside a
//! waterfall. No drawing here.

use std::time::Duration;

/// Columns kept free between two labels.
const BETWEEN: f64 = 3.0;

/// Rows from one age to the next, at least.
const AGE_ROWS: usize = 4;

/// The ages told are whole numbers of one of these, seconds.
const AGE_STEPS: [u64; 11] = [1, 2, 5, 10, 20, 30, 60, 120, 300, 600, 1800];

/// The round frequencies between `low_hz` and `high_hz`, each with its
/// place, 0 to 1, and its name in megahertz with no more decimals than it
/// takes: as close as their names allow in `width` columns.
pub(crate) fn frequencies(low_hz: f64, high_hz: f64, width: usize) -> Vec<(f64, String)> {
    let span = high_hz - low_hz;
    if span <= 0.0 || width == 0 {
        return Vec::new();
    }
    let steps = (1..10).flat_map(|power| [1.0, 2.0, 5.0].map(|first| (power, first)));
    for (power, first) in steps {
        let step = first * 10f64.powi(power);
        let decimals = usize::try_from(6 - power).unwrap_or(0);
        let name = |hz: f64| format!("{:.decimals$}", hz / 1e6);
        let room = (name(high_hz).len() + 1) as f64 + BETWEEN;
        if step / span * (width as f64) < room {
            continue;
        }
        let first = (low_hz / step).ceil() as i64;
        let last = (high_hz / step).floor() as i64;
        return (first..=last)
            .map(|at| at as f64 * step)
            .map(|hz| ((hz - low_hz) / span, name(hz)))
            .collect();
    }
    Vec::new()
}

/// How long ago each row was, for the rows that are the first of a round
/// age: `times` are the rows', the newest first.
pub(crate) fn ages(times: &[Duration]) -> Vec<(usize, String)> {
    let (Some(&newest), Some(&oldest)) = (times.first(), times.last()) else {
        return Vec::new();
    };
    // A millisecond over: a frame's time is a count of samples, rounded.
    let age = |time: Duration| newest.saturating_sub(time) + Duration::from_millis(1);
    let whole = age(oldest).as_secs();
    let Some(step) = AGE_STEPS
        .into_iter()
        .find(|step| times.len() as u64 >= whole / step * AGE_ROWS as u64)
    else {
        return Vec::new();
    };
    let mut told = 0;
    let mut marks = Vec::new();
    for (row, &time) in times.iter().enumerate() {
        let count = age(time).as_secs() / step;
        if count > told {
            told = count;
            let seconds = count * step;
            marks.push((
                row,
                match seconds % 60 {
                    0 => format!("{} m", seconds / 60),
                    _ => format!("{seconds} s"),
                },
            ));
        }
    }
    marks
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(low_hz: f64, high_hz: f64, width: usize) -> Vec<String> {
        let marks = frequencies(low_hz, high_hz, width);
        marks.into_iter().map(|(_, name)| name).collect()
    }

    #[test]
    fn a_band_is_marked_at_round_frequencies_as_close_as_their_names_allow() {
        let low = 432.72e6;
        assert_eq!(
            names(low, low + 2.4e6, 74),
            ["433.0", "433.5", "434.0", "434.5", "435.0"]
        );
        assert_eq!(names(low, low + 2.4e6, 155).len(), 12, "every 200 kHz");
        // Zoomed in 16 times: 150 kHz.
        assert_eq!(
            names(433.9e6, 434.05e6, 74),
            ["433.90", "433.95", "434.00", "434.05"]
        );
        assert_eq!(
            names(1088.8e6, 1091.2e6, 74),
            ["1089.0", "1089.5", "1090.0", "1090.5", "1091.0"]
        );
        // The whole tuner.
        assert_eq!(names(24e6, 1766e6, 74).first().unwrap(), "200");
        assert!(names(1.0, 1.0, 74).is_empty() && names(1e6, 2e6, 0).is_empty());
    }

    #[test]
    fn a_mark_stands_at_its_frequency() {
        let marks = frequencies(433e6, 435e6, 40);
        assert_eq!(marks[0], (0.0, "433.0".into()));
        assert_eq!(marks[1].1, "433.5");
        assert!((marks[1].0 - 0.25).abs() < 1e-9);
    }

    #[test]
    fn rows_are_marked_where_a_round_age_begins() {
        let rows = |count: u64, ms: u64| -> Vec<Duration> {
            let newest = 1_000_000;
            (0..count)
                .map(|row| Duration::from_millis(newest - row * ms))
                .collect()
        };
        let marks = |count, ms| {
            let marks = ages(&rows(count, ms));
            (marks.into_iter())
                .map(|(row, name)| format!("{row}: {name}"))
                .collect::<Vec<_>>()
        };
        assert_eq!(marks(11, 200), ["5: 1 s", "10: 2 s"]);
        assert_eq!(marks(3, 200), Vec::<String>::new());
        // A second a row: a mark every 5 rows.
        assert_eq!(marks(12, 1000), ["5: 5 s", "10: 10 s"]);
        assert_eq!(marks(13, 10_000), ["6: 1 m", "12: 2 m"]);
        assert!(ages(&[]).is_empty());
        // After a gap the row tells the age it has come to.
        let gap = [100, 99, 60, 59, 58, 57, 56, 55].map(Duration::from_secs);
        assert_eq!(ages(&gap), [(2, "40 s".to_string())]);
    }
}
