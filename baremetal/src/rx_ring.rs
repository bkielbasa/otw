//! A network card's receive ring as a poll drains it, whatever the card
//! (#1757, #1767): the Realtek and the Intel drivers pass their rings in as
//! `RxSlots`; this takes each filled descriptor, gives it straight back,
//! and counts what it saw (rings found full, the longest drain). No
//! registers or DMA here, so the host tests run it on mock rings
//! (`tests/baremetal_realtek_ring.rs`, `tests/baremetal_intel_ring.rs`).

use alloc::string::String;
use alloc::vec::Vec;

/// Receive descriptors in a ring: 256, as Linux's r8169 and e1000e use. A
/// whole 256 KiB TCP receive window is about 180 full frames, so a window
/// sent back to back at line rate fits in the ring between two polls; 64
/// did not, and the frames past it were dropped (#1757, #1767).
pub const RX_RING: usize = 256;

/// The receive ring as the drain sees it.
pub trait RxSlots {
    /// Descriptor `i`'s frame length, if the card is done with it (read
    /// after the card wrote it): Some(0) for a frame in error or in pieces.
    fn done(&self, i: usize) -> Option<usize>;
    /// Buffer `i`'s first `length` bytes.
    fn frame(&self, i: usize, length: usize) -> Vec<u8>;
    /// Give descriptor `i` back to the card (`last`: the ring's end).
    fn refill(&mut self, i: usize, last: bool);
}

/// Where the drain is in the ring, and what it saw.
#[derive(Default)]
pub struct RxRing {
    pub next: usize,
    /// Descriptors taken since the last one still the card's.
    run: usize,
    /// The most descriptors the card can have filled at once (0: the
    /// whole ring). An Intel card stops one short of its tail, so 255 of
    /// 256 filled is a full ring there.
    usable: usize,
    pub stats: RingStats,
}

#[derive(Default, Debug, Clone, PartialEq)]
pub struct RingStats {
    pub frames: u64,
    /// Descriptors with an error or a frame in pieces (given back).
    pub bad: u64,
    /// Drains that found every descriptor filled: the card had nowhere
    /// to put what came next (dropped, unless its FIFO held it).
    pub ring_full: u64,
    /// The most descriptors one drain took in a row.
    pub longest_run: usize,
}

impl RxRing {
    /// A ring the card fills at most `usable` descriptors of at once.
    pub fn holding(usable: usize) -> Self {
        Self { usable, ..Default::default() }
    }

    /// The next whole frame (at most `max` bytes of it), each descriptor
    /// taken given straight back (frames in error skipped). None once the
    /// card owns the next one: one call per frame drains the ring.
    pub fn take(&mut self, slots: &mut impl RxSlots, ring: usize, max: usize) -> Option<Vec<u8>> {
        loop {
            let i = self.next;
            let Some(length) = slots.done(i) else {
                self.run = 0;
                return None;
            };
            let frame = (length > 0).then(|| slots.frame(i, length.min(max)));
            slots.refill(i, i == ring - 1);
            self.next = (i + 1) % ring;
            self.run += 1;
            if self.run == if self.usable == 0 { ring } else { self.usable } {
                self.stats.ring_full += 1;
            }
            self.stats.longest_run = self.stats.longest_run.max(self.run);
            match frame {
                Some(frame) => {
                    self.stats.frames += 1;
                    return Some(frame);
                }
                None => self.stats.bad += 1,
            }
        }
    }
}

/// The ring's line on the About page.
pub fn describe(stats: &RingStats, ring: usize) -> String {
    alloc::format!("rx ring {ring}: full {} times, longest drain {}, bad {}", stats.ring_full, stats.longest_run, stats.bad)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A ring in memory: each descriptor's state (None: the card's) and
    /// buffer, and the order descriptors came back in.
    struct Mock {
        done: Vec<Option<usize>>,
        data: Vec<Vec<u8>>,
        refilled: Vec<(usize, bool)>,
    }

    impl Mock {
        fn new(ring: usize) -> Self {
            Self { done: alloc::vec![None; ring], data: alloc::vec![Vec::new(); ring], refilled: Vec::new() }
        }
        fn fill(&mut self, i: usize, length: usize) {
            self.done[i] = Some(length);
            self.data[i] = (0..length).map(|b| (i + b) as u8).collect();
        }
    }

    impl RxSlots for Mock {
        fn done(&self, i: usize) -> Option<usize> {
            self.done[i]
        }
        fn frame(&self, i: usize, length: usize) -> Vec<u8> {
            self.data[i][..length].to_vec()
        }
        fn refill(&mut self, i: usize, last: bool) {
            self.done[i] = None;
            self.refilled.push((i, last));
        }
    }

    #[test]
    fn a_drain_takes_every_filled_descriptor_in_order_and_gives_each_back() {
        let mut ring = Mock::new(8);
        for i in 0..5 {
            ring.fill(i, 64);
        }
        let mut rx = RxRing::default();
        let got: Vec<_> = core::iter::from_fn(|| rx.take(&mut ring, 8, 2048)).collect();
        assert_eq!(got.len(), 5);
        assert_eq!(got[3][0], 3);
        assert_eq!(ring.refilled.iter().map(|r| r.0).collect::<Vec<_>>(), [0, 1, 2, 3, 4]);
        assert!(ring.done.iter().all(|d| d.is_none()), "every descriptor the card's again");
        assert_eq!((rx.next, rx.stats.frames, rx.stats.longest_run, rx.stats.ring_full), (5, 5, 5, 0));
    }

    #[test]
    fn the_drain_wraps_and_marks_the_last_descriptor() {
        let mut ring = Mock::new(4);
        let mut rx = RxRing { next: 2, ..Default::default() };
        for i in [2, 3, 0] {
            ring.fill(i, 100);
        }
        assert_eq!(core::iter::from_fn(|| rx.take(&mut ring, 4, 2048)).count(), 3);
        assert_eq!(ring.refilled, [(2, false), (3, true), (0, false)]);
        assert_eq!(rx.next, 1);
    }

    #[test]
    fn bad_descriptors_are_skipped_and_frames_cut_to_the_buffer() {
        let mut ring = Mock::new(4);
        ring.fill(0, 0);
        ring.fill(1, 3000);
        let mut rx = RxRing::default();
        assert_eq!(rx.take(&mut ring, 4, 2048).map(|f| f.len()), Some(2048));
        assert_eq!(rx.take(&mut ring, 4, 2048), None);
        assert_eq!((rx.stats.bad, rx.stats.frames), (1, 1));
    }

    #[test]
    fn a_ring_found_all_filled_is_counted_once_per_drain() {
        let mut ring = Mock::new(4);
        let mut rx = RxRing::default();
        for round in 0..2 {
            for i in 0..4 {
                ring.fill(i, 64);
            }
            // The card fills one more behind the drain, in the one it
            // just got back.
            assert!(rx.take(&mut ring, 4, 2048).is_some());
            ring.fill((rx.next + 3) % 4, 64);
            assert_eq!(core::iter::from_fn(|| rx.take(&mut ring, 4, 2048)).count(), 4);
            assert_eq!(rx.stats.ring_full, round + 1);
        }
        assert_eq!(rx.stats.longest_run, 5);
    }

    #[test]
    fn a_ring_the_card_fills_one_short_of_is_full_one_short() {
        let mut ring = Mock::new(4);
        for i in 0..3 {
            ring.fill(i, 64);
        }
        let mut rx = RxRing::holding(3);
        assert_eq!(core::iter::from_fn(|| rx.take(&mut ring, 4, 2048)).count(), 3);
        assert_eq!(rx.stats.ring_full, 1);
        let mut whole = RxRing::default();
        for i in 0..3 {
            ring.fill(i, 64);
        }
        assert_eq!(core::iter::from_fn(|| whole.take(&mut ring, 4, 2048)).count(), 3);
        assert_eq!(whole.stats.ring_full, 0);
    }

    #[test]
    fn an_empty_ring_gives_nothing_and_ends_the_run() {
        let mut ring = Mock::new(4);
        let mut rx = RxRing::default();
        ring.fill(0, 64);
        assert!(rx.take(&mut ring, 4, 2048).is_some());
        assert!(rx.take(&mut ring, 4, 2048).is_none());
        ring.fill(1, 64);
        assert!(rx.take(&mut ring, 4, 2048).is_some());
        assert_eq!(rx.stats.longest_run, 1);
    }

    #[test]
    fn the_ring_reads_as_one_line() {
        let stats = RingStats { ring_full: 3, longest_run: 256, bad: 1, frames: 9 };
        assert_eq!(describe(&stats, 256), "rx ring 256: full 3 times, longest drain 256, bad 1");
    }
}
