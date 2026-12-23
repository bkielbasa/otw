//! How often the network stack is polled and how much each poll finds
//! (#1757): every network card here is polled, none interrupts, so a
//! download's speed on real hardware comes down to how often the ring is
//! drained and how full it is then. Shown on Settings' About page, for a
//! computer without a serial port. Tested on the host
//! (`tests/baremetal_net_stats.rs`).

use alloc::string::String;

/// A poll later than this after the one before counts as late.
pub const LATE_US: u64 = 5_000;

#[derive(Default, Debug, Clone, PartialEq)]
pub struct PollStats {
    pub polls: u64,
    /// Polls that found frames, and the frames they found.
    pub busy_polls: u64,
    pub frames: u64,
    pub most_frames: u64,
    /// When the last poll was, the longest time between two, and how
    /// many came later than `LATE_US`.
    last_us: Option<u64>,
    pub longest_gap_us: u64,
    pub late: u64,
    /// Times receiving stopped for want of room to send (the send ring
    /// full: frames wait in the receive ring).
    pub send_full: u64,
}

impl PollStats {
    /// A poll at `now_us` that took `frames` from the card.
    pub fn polled(&mut self, now_us: u64, frames: u64, send_full: u64) {
        self.polls += 1;
        if frames > 0 {
            self.busy_polls += 1;
            self.frames += frames;
            self.most_frames = self.most_frames.max(frames);
        }
        if let Some(last) = self.last_us {
            let gap = now_us.saturating_sub(last);
            self.longest_gap_us = self.longest_gap_us.max(gap);
            if gap > LATE_US {
                self.late += 1;
            }
        }
        self.last_us = Some(now_us);
        self.send_full += send_full;
    }

    /// Frames per poll that found any, in tenths.
    pub fn average_tenths(&self) -> u64 {
        (self.frames * 10).checked_div(self.busy_polls).unwrap_or(0)
    }

    pub fn describe(&self) -> String {
        let average = self.average_tenths();
        alloc::format!(
            "polls {} ({} with frames, {}.{} frames each on average, most {}), longest gap {} ms, {} later than {} ms, send ring full {} times",
            self.polls,
            self.busy_polls,
            average / 10,
            average % 10,
            self.most_frames,
            self.longest_gap_us / 1000,
            self.late,
            LATE_US / 1000,
            self.send_full
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frames_per_poll_count_only_polls_that_found_some() {
        let mut stats = PollStats::default();
        stats.polled(1_000, 0, 0);
        stats.polled(2_000, 3, 0);
        stats.polled(3_000, 0, 0);
        stats.polled(4_000, 4, 1);
        assert_eq!((stats.polls, stats.busy_polls, stats.frames, stats.most_frames), (4, 2, 7, 4));
        assert_eq!(stats.average_tenths(), 35);
        assert_eq!(stats.send_full, 1);
        assert_eq!(PollStats::default().average_tenths(), 0);
    }

    #[test]
    fn the_longest_gap_and_late_polls_are_kept() {
        let mut stats = PollStats::default();
        stats.polled(10_000, 0, 0);
        stats.polled(11_000, 0, 0);
        stats.polled(31_000, 0, 0);
        stats.polled(36_000, 0, 0);
        stats.polled(36_100, 0, 0);
        assert_eq!(stats.longest_gap_us, 20_000);
        assert_eq!(stats.late, 1, "5 ms exactly is not late");
    }

    #[test]
    fn the_description_reads_as_one_line() {
        let mut stats = PollStats::default();
        stats.polled(0, 2, 0);
        stats.polled(25_000, 1, 2);
        let text = stats.describe();
        assert_eq!(
            text,
            "polls 2 (2 with frames, 1.5 frames each on average, most 2), longest gap 25 ms, 1 later than 5 ms, send ring full 2 times"
        );
    }
}
