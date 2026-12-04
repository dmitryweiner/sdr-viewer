//! Where the samples handed to a decoder came from: it tells a message's
//! place as its position in what it was given, which runs on through the
//! gaps where the app handed nothing — a sweep, or samples it could not
//! keep up with.

use std::collections::VecDeque;

/// Positions in the decoder's samples against the stream's sample numbers.
#[derive(Debug, Clone, PartialEq)]
pub struct Timeline {
    /// How many of the stream's samples make one of the decoder's.
    decimation: u64,
    /// From each position on, the samples follow on from this stream
    /// sample: (position, stream sample), in order.
    marks: VecDeque<(u64, u64)>,
}

impl Timeline {
    pub fn new(decimation: usize) -> Self {
        Timeline {
            decimation: decimation as u64,
            marks: VecDeque::new(),
        }
    }

    /// The decoder's samples from `position` on are of the stream from
    /// sample `stream` on.
    pub fn mark(&mut self, position: u64, stream: u64) {
        self.marks.push_back((position, stream));
    }

    /// The stream's sample at `position`, none before the first mark.
    /// Positions come in order: what is before it is let go.
    pub fn stream_at(&mut self, position: u64) -> Option<u64> {
        while self.marks.get(1).is_some_and(|&(next, _)| next <= position) {
            self.marks.pop_front();
        }
        let &(from, stream) = self.marks.front()?;
        let since = position.checked_sub(from)?;
        Some(stream + since * self.decimation)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_position_is_as_far_into_the_stream_as_its_decimation_says() {
        let mut timeline = Timeline::new(8);
        assert_eq!(timeline.stream_at(10), None);
        timeline.mark(0, 1_000);
        assert_eq!(timeline.stream_at(0), Some(1_000));
        assert_eq!(timeline.stream_at(10), Some(1_080));
    }

    #[test]
    fn after_a_gap_positions_are_of_the_stream_after_it() {
        let mut timeline = Timeline::new(8);
        timeline.mark(0, 1_000);
        // 100 positions on, the stream skipped to sample 50 000.
        timeline.mark(100, 50_000);
        assert_eq!(timeline.stream_at(99), Some(1_792));
        assert_eq!(timeline.stream_at(100), Some(50_000));
        assert_eq!(timeline.stream_at(101), Some(50_008));
        // What is before the gap is let go.
        assert_eq!(timeline.stream_at(50), None);
    }
}
