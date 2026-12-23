//! The pure part of the Intel driver (`intel_net`): its descriptors, the
//! receive ring's length, and the card's missed-frame counters read back
//! as diagnostics (#1767). No registers or DMA here, so the host tests run
//! it on mock rings (`tests/baremetal_intel_ring.rs`).
//!
//! Facts about the hardware (descriptor layouts, the counters' offsets
//! and that reading them clears them) are from Intel's 8254x/82574
//! datasheets as the public Linux drivers spell them out
//! (`drivers/net/ethernet/intel/e1000e/regs.h`, `igb/e1000_regs.h`,
//! `igc/igc_regs.h`).

use alloc::string::String;

use crate::rx_ring::{RingStats, RX_RING};

pub const BUFFER: usize = 2048;
/// Send descriptors (a send waits for room; 64 is plenty).
pub const TX_RING: usize = 64;
pub const DESCRIPTOR: usize = 16;

/// The receive ring's length in bytes, as RDLEN takes it: a multiple of
/// 128 bytes (eight descriptors).
pub const RX_RING_BYTES: u32 = (RX_RING * DESCRIPTOR) as u32;
const _: () = assert!(RX_RING_BYTES % 128 == 0);

/// Missed Packets Count: frames dropped for want of room (the FIFO full
/// because the ring was). Reading it clears it.
pub const MPC: u32 = 0x4010;
/// Receive No Buffers Count: frames that came with no descriptor free
/// (some still made it, held in the FIFO). Reading it clears it.
pub const RNBC: u32 = 0x40A0;

fn put64(bytes: &mut [u8], at: usize, value: u64) {
    bytes[at..at + 8].copy_from_slice(&value.to_le_bytes());
}

/// A receive descriptor where the frame goes, the legacy or the advanced
/// (one buffer) kind: the same for the card (the buffer's address, the
/// rest 0, status included).
pub fn rx_descriptor(descriptor: &mut [u8], buffer: u64) {
    descriptor.fill(0);
    put64(descriptor, 0, buffer);
}

/// A received descriptor's frame length, if the card is done with it (and
/// it holds a whole frame without errors; Some(0) otherwise). The caller
/// reads the frame only after a barrier.
pub fn rx_length(descriptor: &[u8], advanced: bool) -> Option<usize> {
    if advanced {
        let status = u32::from_le_bytes(descriptor[8..12].try_into().unwrap());
        if status & 1 == 0 {
            return None;
        }
        // End of packet; errors in the top byte.
        let good = status & 2 != 0 && status >> 20 == 0;
        Some(if good { u16::from_le_bytes([descriptor[12], descriptor[13]]) as usize } else { 0 })
    } else {
        let status = descriptor[12];
        if status & 1 == 0 {
            return None;
        }
        let good = status & 2 != 0 && descriptor[13] == 0;
        Some(if good { u16::from_le_bytes([descriptor[8], descriptor[9]]) as usize } else { 0 })
    }
}

/// A send descriptor for one whole frame, reported back when sent.
pub fn tx_descriptor(descriptor: &mut [u8], buffer: u64, length: usize, advanced: bool) {
    descriptor.fill(0);
    put64(descriptor, 0, buffer);
    if advanced {
        // Data descriptor (3), extended; end of packet, insert checksum,
        // report status.
        let command = length as u32 | 3 << 20 | 1 << 29 | 1 << 24 | 1 << 25 | 1 << 27;
        descriptor[8..12].copy_from_slice(&command.to_le_bytes());
        descriptor[12..16].copy_from_slice(&((length as u32) << 14).to_le_bytes());
    } else {
        descriptor[8..10].copy_from_slice(&(length as u16).to_le_bytes());
        descriptor[11] = 1 | 2 | 8; // end of packet, insert checksum, report status
    }
}

/// The card's missed-frame counters, added up (each read clears them).
#[derive(Default, Debug, Clone, PartialEq)]
pub struct Missed {
    pub missed: u64,
    pub no_buffer: u64,
}

impl Missed {
    /// What MPC and RNBC read now.
    pub fn add(&mut self, mpc: u32, rnbc: u32) {
        // A card gone (surprise removal) reads all ones.
        if mpc == u32::MAX && rnbc == u32::MAX {
            return;
        }
        self.missed += mpc as u64;
        self.no_buffer += rnbc as u64;
    }
}

/// What the About page shows of the driver's counters.
pub fn describe(ring: &RingStats, missed: &Missed) -> String {
    let mut text = crate::rx_ring::describe(ring, RX_RING);
    text.push_str(&alloc::format!("\ncard counters: missed {}, no descriptor {}", missed.missed, missed.no_buffer));
    text
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rx_ring::{RxRing, RxSlots};
    use alloc::vec::Vec;

    /// A ring of 16-byte descriptors in memory, as the card writes them.
    struct Mock {
        advanced: bool,
        descriptors: Vec<[u8; 16]>,
        refilled: Vec<usize>,
    }

    impl Mock {
        fn new(ring: usize, advanced: bool) -> Self {
            Self { advanced, descriptors: alloc::vec![[0u8; 16]; ring], refilled: Vec::new() }
        }
        /// The card writes back a frame of `length` bytes (`errors`: the
        /// error byte or bits).
        fn fill(&mut self, i: usize, length: u16, end: bool, errors: u8) {
            let d = &mut self.descriptors[i];
            if self.advanced {
                let status = 1 | if end { 2 } else { 0 } | (errors as u32) << 20;
                d[8..12].copy_from_slice(&status.to_le_bytes());
                d[12..14].copy_from_slice(&length.to_le_bytes());
            } else {
                d[8..10].copy_from_slice(&length.to_le_bytes());
                d[12] = 1 | if end { 2 } else { 0 };
                d[13] = errors;
            }
        }
    }

    impl RxSlots for Mock {
        fn done(&self, i: usize) -> Option<usize> {
            rx_length(&self.descriptors[i], self.advanced)
        }
        fn frame(&self, _i: usize, length: usize) -> Vec<u8> {
            alloc::vec![0; length]
        }
        fn refill(&mut self, i: usize, _last: bool) {
            rx_descriptor(&mut self.descriptors[i], 0x1000 + i as u64 * BUFFER as u64);
            self.refilled.push(i);
        }
    }

    #[test]
    fn the_receive_ring_holds_a_whole_tcp_window_and_rdlen_takes_it() {
        // 256 KiB of window in full frames (1460 bytes of data each).
        assert!(RX_RING >= 256 * 1024 / 1460, "{RX_RING}");
        assert_eq!(RX_RING_BYTES, 4096);
    }

    #[test]
    fn legacy_and_advanced_descriptors_drain_through_the_shared_ring() {
        for advanced in [false, true] {
            let mut ring = Mock::new(8, advanced);
            ring.fill(0, 60, true, 0);
            ring.fill(1, 1514, true, 0);
            ring.fill(2, 100, true, if advanced { 0x80 } else { 0x01 });
            ring.fill(3, 100, false, 0);
            ring.fill(4, 70, true, 0);
            let mut rx = RxRing::default();
            let lengths: Vec<usize> = core::iter::from_fn(|| rx.take(&mut ring, 8, BUFFER)).map(|f| f.len()).collect();
            assert_eq!(lengths, [60, 1514, 70], "advanced {advanced}");
            assert_eq!(rx.stats.bad, 2, "an error and a frame in pieces");
            assert_eq!(ring.refilled, [0, 1, 2, 3, 4]);
            assert!(ring.descriptors[..5].iter().all(|d| rx_length(d, advanced).is_none()), "given back");
            assert_eq!(&ring.descriptors[2][0..8], &(0x1000u64 + 2 * 2048).to_le_bytes());
        }
    }

    #[test]
    fn send_descriptors_carry_the_length_and_report_status() {
        let mut d = [0xFFu8; 16];
        tx_descriptor(&mut d, 0xABCD_0000, 1514, false);
        assert_eq!(u16::from_le_bytes([d[8], d[9]]), 1514);
        assert_eq!(d[11], 0x0B);
        assert_eq!(d[12], 0, "status cleared");
        tx_descriptor(&mut d, 0xABCD_0000, 1514, true);
        assert_eq!(u32::from_le_bytes(d[8..12].try_into().unwrap()), 1514 | 3 << 20 | 1 << 29 | 1 << 24 | 1 << 25 | 1 << 27);
        assert_eq!(u32::from_le_bytes(d[12..16].try_into().unwrap()), 1514 << 14);
    }

    #[test]
    fn missed_counters_add_up_reads_and_ignore_a_card_gone() {
        let mut missed = Missed::default();
        missed.add(3, 10);
        missed.add(0, 0);
        missed.add(u32::MAX, u32::MAX);
        missed.add(1, 2);
        assert_eq!(missed, Missed { missed: 4, no_buffer: 12 });
    }

    #[test]
    fn the_description_has_the_ring_and_the_card_counters() {
        let ring = RingStats { ring_full: 2, longest_run: 256, ..Default::default() };
        let text = describe(&ring, &Missed { missed: 5, no_buffer: 9 });
        assert_eq!(text, "rx ring 256: full 2 times, longest drain 256, bad 0\ncard counters: missed 5, no descriptor 9");
    }
}
