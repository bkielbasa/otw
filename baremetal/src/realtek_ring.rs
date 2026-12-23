//! The pure part of the Realtek driver (`realtek_net`): its receive ring's
//! descriptors and how a poll drains them, the chip's latched interrupt
//! status and tally counters read back as diagnostics, and the settings
//! that depend on the chip's version (#1757). No registers or DMA here:
//! the driver passes the ring in as `RxSlots`, so the host tests run it on
//! a mock ring (`tests/baremetal_realtek_ring.rs`).
//!
//! Facts about the hardware (bit positions, the tally block's layout,
//! which versions want which receive configuration, that the RTL8411b and
//! the rest of the 8168G family keep ASPM L1 off) are from the public
//! Linux r8169 driver (`drivers/net/ethernet/realtek/r8169_main.c`).

use alloc::string::String;
use alloc::vec::Vec;

/// Receive descriptors: Linux uses 256 (`NUM_RX_DESC`). A whole 256 KiB
/// TCP receive window is about 180 full frames, so a window sent back to
/// back at line rate fits in the ring between two polls; 64 did not, and
/// the frames past it were dropped (#1757).
pub const RX_RING: usize = 256;
pub const BUFFER: usize = 2048;

pub const OWN: u32 = 1 << 31;
pub const END_OF_RING: u32 = 1 << 30;
pub const FIRST: u32 = 1 << 29;
pub const LAST: u32 = 1 << 28;
pub const RX_ERROR: u32 = 1 << 21;

/// Interrupt status bits (latched with the interrupts masked too; a 1
/// written back clears one).
pub const RX_ERR: u16 = 0x0002;
pub const TX_ERR: u16 = 0x0008;
/// "Rx descriptor unavailable": a frame came with no descriptor free.
pub const RX_OVERFLOW: u16 = 0x0010;
pub const LINK_CHANGE: u16 = 0x0020;
pub const RX_FIFO_OVER: u16 = 0x0040;
pub const TX_DESC_UNAVAIL: u16 = 0x0080;
pub const SYS_ERR: u16 = 0x8000;

/// A receive descriptor's first word, handed to the card.
pub fn rx_opts(last: bool) -> u32 {
    OWN | if last { END_OF_RING } else { 0 } | BUFFER as u32
}

/// A send descriptor's first word for one whole frame.
pub fn tx_opts(length: usize, last: bool) -> u32 {
    OWN | FIRST | LAST | if last { END_OF_RING } else { 0 } | length as u32
}

/// A filled receive descriptor's frame length without its checksum, if
/// the card is done with it (Some(0) for a frame in error or in pieces).
pub fn rx_status(opts: u32) -> Option<usize> {
    if opts & OWN != 0 {
        return None;
    }
    let whole = opts & (FIRST | LAST) == FIRST | LAST && opts & RX_ERROR == 0;
    let length = (opts & 0x3FFF) as usize;
    Some(if whole && length > 4 { length - 4 } else { 0 })
}

/// The receive ring as the drain sees it.
pub trait RxSlots {
    /// Descriptor `i`'s first word (read after the card wrote it).
    fn opts(&self, i: usize) -> u32;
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
    pub stats: RxStats,
}

#[derive(Default, Debug, Clone, PartialEq)]
pub struct RxStats {
    pub frames: u64,
    /// Descriptors with an error or a frame in pieces (given back).
    pub bad: u64,
    /// Drains that found every descriptor filled: the card had nowhere
    /// to put what came next (dropped, unless its FIFO held it).
    pub ring_full: u64,
    /// The most descriptors one drain took in a row.
    pub longest_run: usize,
    /// Status checks that found each bit set (one per drain at most).
    pub rx_overflow: u64,
    pub fifo_over: u64,
    pub rx_err: u64,
    pub tx_err: u64,
    pub tx_unavail: u64,
    pub sys_err: u64,
    pub link_change: u64,
}

impl RxRing {
    /// The next whole frame, each descriptor taken given straight back
    /// (frames in error skipped). None once the card owns the next one:
    /// one call per frame drains the ring.
    pub fn take(&mut self, slots: &mut impl RxSlots, ring: usize) -> Option<Vec<u8>> {
        loop {
            let i = self.next;
            let Some(length) = rx_status(slots.opts(i)) else {
                self.run = 0;
                return None;
            };
            let frame = (length > 0).then(|| slots.frame(i, length.min(BUFFER)));
            slots.refill(i, i == ring - 1);
            self.next = (i + 1) % ring;
            self.run += 1;
            if self.run == ring {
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

impl RxStats {
    /// The interrupt status read back; returns the bits to write back
    /// (all those set: clearing them).
    pub fn status(&mut self, bits: u16) -> u16 {
        let count = |bit: u16, counter: &mut u64| {
            if bits & bit != 0 {
                *counter += 1;
            }
        };
        count(RX_OVERFLOW, &mut self.rx_overflow);
        count(RX_FIFO_OVER, &mut self.fifo_over);
        count(RX_ERR, &mut self.rx_err);
        count(TX_ERR, &mut self.tx_err);
        count(TX_DESC_UNAVAIL, &mut self.tx_unavail);
        count(SYS_ERR, &mut self.sys_err);
        count(LINK_CHANGE, &mut self.link_change);
        bits
    }
}

/// The chip's own counters (its tally block, dumped by DMA: 64 bytes).
#[derive(Default, Debug, Clone, PartialEq)]
pub struct Tally {
    pub tx_packets: u64,
    pub rx_packets: u64,
    pub tx_errors: u64,
    pub rx_errors: u32,
    pub rx_missed: u16,
    pub align_errors: u16,
    pub tx_aborted: u16,
    pub tx_underrun: u16,
}

pub const TALLY_SIZE: usize = 64;

impl Tally {
    pub fn parse(block: &[u8]) -> Option<Self> {
        let b = block.get(..TALLY_SIZE)?;
        let u64_at = |o: usize| u64::from_le_bytes(b[o..o + 8].try_into().unwrap());
        let u32_at = |o: usize| u32::from_le_bytes(b[o..o + 4].try_into().unwrap());
        let u16_at = |o: usize| u16::from_le_bytes(b[o..o + 2].try_into().unwrap());
        Some(Self {
            tx_packets: u64_at(0),
            rx_packets: u64_at(8),
            tx_errors: u64_at(16),
            rx_errors: u32_at(24),
            rx_missed: u16_at(28),
            align_errors: u16_at(30),
            tx_aborted: u16_at(60),
            tx_underrun: u16_at(62),
        })
    }
}

/// RxConfig's receive part (FIFO threshold, DMA burst and such) for a
/// chip version (TxConfig's XID bits & 0x7CF), before the accept flags.
/// RTL8168g and later (Linux's versions 40 to 52: 8168g, 8168gu, 8411b,
/// 8168h, 8168ep, 8168fp) want 128-byte interrupts, multiple reads, any
/// DMA burst and early receive off. The rest keep what this driver has
/// always set (bits 13 to 15 and any DMA burst; the RTL8125 its receive
/// fetch number besides), which they work with.
pub fn rx_config(rtl8125: bool, version: u32) -> u32 {
    const RX128_INT_EN: u32 = 1 << 15;
    const RX_MULTI_EN: u32 = 1 << 14;
    const RX_FIFO_THRESH: u32 = 7 << 13;
    const RX_EARLY_OFF: u32 = 1 << 11;
    const RX_DMA_BURST: u32 = 7 << 8;
    if rtl8125 {
        return 8 << 27 | RX_FIFO_THRESH | RX_DMA_BURST;
    }
    match version {
        0x4C0 | 0x509 | 0x5C8 | 0x541 | 0x6C0 | 0x502 | 0x54A | 0x54B => RX128_INT_EN | RX_MULTI_EN | RX_DMA_BURST | RX_EARLY_OFF,
        _ => RX_FIFO_THRESH | RX_DMA_BURST,
    }
}

/// PCI Express Link Control's ASPM states, as words.
pub fn aspm_text(link_control: u16) -> &'static str {
    match link_control & 3 {
        0 => "off",
        1 => "L0s",
        2 => "L1",
        _ => "L0s+L1",
    }
}

/// Link Control without ASPM L1 (Linux keeps it off on these chips,
/// unless the vendor marked it safe on 8168h and later: its exits cost
/// latency on every DMA after an idle moment).
pub fn without_l1(link_control: u16) -> u16 {
    link_control & !2
}

/// What the About page shows of the driver's counters: one line for the
/// ring, one for the chip's status bits, one for its tally.
pub fn describe(stats: &RxStats, tally: Option<&Tally>, ring: usize, aspm: Option<(u16, u16)>) -> String {
    let mut text = alloc::format!(
        "rx ring {ring}: full {} times, longest drain {}, bad {}",
        stats.ring_full, stats.longest_run, stats.bad
    );
    text.push_str(&alloc::format!(
        "\nchip status: rx no descriptor {}, rx FIFO overflow {}, rx error {}, tx error {}, tx no descriptor {}, system error {}, link changes {}",
        stats.rx_overflow, stats.fifo_over, stats.rx_err, stats.tx_err, stats.tx_unavail, stats.sys_err, stats.link_change
    ));
    match tally {
        Some(t) => text.push_str(&alloc::format!(
            "\nchip tally: rx {} missed {} errors {} align {}; tx {} errors {} aborted {} underrun {}",
            t.rx_packets, t.rx_missed, t.rx_errors, t.align_errors, t.tx_packets, t.tx_errors, t.tx_aborted, t.tx_underrun
        )),
        None => text.push_str("\nchip tally: not read"),
    }
    if let Some((found, now)) = aspm {
        text.push_str(&alloc::format!("\nASPM: {} as found, {} now", aspm_text(found), aspm_text(now)));
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A ring in memory: each descriptor's word and buffer.
    struct Mock {
        opts: Vec<u32>,
        data: Vec<Vec<u8>>,
        refilled: Vec<usize>,
    }

    impl Mock {
        fn new(ring: usize) -> Self {
            Self { opts: (0..ring).map(|i| rx_opts(i == ring - 1)).collect(), data: alloc::vec![Vec::new(); ring], refilled: Vec::new() }
        }
        /// The card writes a frame (`length` bytes with its 4-byte checksum).
        fn fill(&mut self, i: usize, length: usize, flags: u32) {
            self.opts[i] = flags | length as u32;
            self.data[i] = (0..length).map(|b| (i + b) as u8).collect();
        }
    }

    impl RxSlots for Mock {
        fn opts(&self, i: usize) -> u32 {
            self.opts[i]
        }
        fn frame(&self, i: usize, length: usize) -> Vec<u8> {
            self.data[i][..length].to_vec()
        }
        fn refill(&mut self, i: usize, last: bool) {
            self.opts[i] = rx_opts(last);
            self.refilled.push(i);
        }
    }

    #[test]
    fn a_drain_takes_every_frame_the_card_filled_and_gives_each_back() {
        let mut ring = Mock::new(8);
        for i in 0..5 {
            ring.fill(i, 64, FIRST | LAST);
        }
        let mut rx = RxRing::default();
        let mut got = Vec::new();
        while let Some(frame) = rx.take(&mut ring, 8) {
            got.push(frame);
        }
        assert_eq!(got.len(), 5);
        assert!(got.iter().all(|f| f.len() == 60), "checksum taken off");
        assert_eq!(got[2][0], 2);
        assert_eq!(ring.refilled, [0, 1, 2, 3, 4]);
        assert!(ring.opts.iter().all(|&o| o & OWN != 0), "every descriptor the card's again");
        assert_eq!(rx.next, 5);
        assert_eq!(rx.stats.frames, 5);
        assert_eq!(rx.stats.longest_run, 5);
        assert_eq!(rx.stats.ring_full, 0);
    }

    #[test]
    fn the_last_descriptor_goes_back_with_the_end_of_ring_mark_and_the_drain_wraps() {
        let mut ring = Mock::new(4);
        let mut rx = RxRing { next: 2, ..Default::default() };
        for i in [2, 3, 0] {
            ring.fill(i, 100, FIRST | LAST);
        }
        assert_eq!(core::iter::from_fn(|| rx.take(&mut ring, 4)).count(), 3);
        assert_eq!(ring.opts[3], OWN | END_OF_RING | BUFFER as u32);
        assert_eq!(ring.opts[2], OWN | BUFFER as u32);
        assert_eq!(rx.next, 1);
    }

    #[test]
    fn frames_in_error_or_in_pieces_are_skipped_and_their_descriptors_returned() {
        let mut ring = Mock::new(8);
        ring.fill(0, 64, FIRST | LAST | RX_ERROR);
        ring.fill(1, 64, FIRST);
        ring.fill(2, 70, FIRST | LAST);
        let mut rx = RxRing::default();
        assert_eq!(rx.take(&mut ring, 8).map(|f| f.len()), Some(66));
        assert_eq!(rx.take(&mut ring, 8), None);
        assert_eq!(ring.refilled, [0, 1, 2]);
        assert_eq!(rx.stats.bad, 2);
        assert_eq!(rx.stats.frames, 1);
    }

    #[test]
    fn a_ring_found_all_filled_is_counted_once_per_drain() {
        let mut ring = Mock::new(4);
        let mut rx = RxRing::default();
        for round in 0..2 {
            for i in 0..4 {
                ring.fill(i, 64, FIRST | LAST);
            }
            // The card fills one more behind the drain, in the one it
            // just got back.
            assert!(rx.take(&mut ring, 4).is_some());
            ring.fill((rx.next + 3) % 4, 64, FIRST | LAST);
            assert_eq!(core::iter::from_fn(|| rx.take(&mut ring, 4)).count(), 4);
            assert_eq!(rx.stats.ring_full, round + 1);
        }
        assert_eq!(rx.stats.longest_run, 5);
    }

    #[test]
    fn an_empty_ring_gives_nothing_and_ends_the_run() {
        let mut ring = Mock::new(4);
        let mut rx = RxRing::default();
        ring.fill(0, 64, FIRST | LAST);
        assert!(rx.take(&mut ring, 4).is_some());
        assert!(rx.take(&mut ring, 4).is_none());
        ring.fill(1, 64, FIRST | LAST);
        assert!(rx.take(&mut ring, 4).is_some());
        assert_eq!(rx.stats.longest_run, 1);
    }

    #[test]
    fn status_bits_are_counted_and_all_written_back() {
        let mut stats = RxStats::default();
        // Receive and send done (bits 0 and 2) are written back too.
        assert_eq!(stats.status(0x0001 | RX_OVERFLOW | RX_FIFO_OVER | 0x0004), 0x0005 | RX_OVERFLOW | RX_FIFO_OVER);
        stats.status(RX_OVERFLOW | SYS_ERR | LINK_CHANGE | TX_DESC_UNAVAIL | TX_ERR | RX_ERR);
        stats.status(0);
        assert_eq!(stats.rx_overflow, 2);
        assert_eq!(stats.fifo_over, 1);
        assert_eq!(stats.sys_err, 1);
        assert_eq!(stats.link_change, 1);
        assert_eq!(stats.tx_unavail, 1);
        assert_eq!(stats.tx_err, 1);
        assert_eq!(stats.rx_err, 1);
    }

    #[test]
    fn the_tally_block_is_read_at_r8169s_offsets() {
        let mut block = [0u8; TALLY_SIZE];
        block[0..8].copy_from_slice(&7u64.to_le_bytes());
        block[8..16].copy_from_slice(&123_456u64.to_le_bytes());
        block[16..24].copy_from_slice(&2u64.to_le_bytes());
        block[24..28].copy_from_slice(&9u32.to_le_bytes());
        block[28..30].copy_from_slice(&4321u16.to_le_bytes());
        block[30..32].copy_from_slice(&3u16.to_le_bytes());
        block[60..62].copy_from_slice(&5u16.to_le_bytes());
        block[62..64].copy_from_slice(&6u16.to_le_bytes());
        let t = Tally::parse(&block).unwrap();
        assert_eq!(t, Tally { tx_packets: 7, rx_packets: 123_456, tx_errors: 2, rx_errors: 9, rx_missed: 4321, align_errors: 3, tx_aborted: 5, tx_underrun: 6 });
        assert_eq!(Tally::parse(&block[..32]), None);
    }

    #[test]
    fn receive_configuration_by_chip_version() {
        // RTL8411b (XID 5c8) and the rest of the 8168G family and later.
        assert_eq!(rx_config(false, 0x5C8), 1 << 15 | 1 << 14 | 1 << 11 | 7 << 8);
        assert_eq!(rx_config(false, 0x4C0), rx_config(false, 0x541));
        // Older 8168s, the 8169 and the 8125: as this driver always set.
        assert_eq!(rx_config(false, 0x2C8), 7 << 13 | 7 << 8);
        assert_eq!(rx_config(true, 0x641), 8 << 27 | 7 << 13 | 7 << 8);
    }

    #[test]
    fn aspm_l1_is_turned_off_and_l0s_left() {
        assert_eq!(without_l1(0x0043), 0x0041);
        assert_eq!(without_l1(0x0040), 0x0040);
        assert_eq!(aspm_text(0x0043), "L0s+L1");
        assert_eq!(aspm_text(0x0042), "L1");
        assert_eq!(aspm_text(0x0041), "L0s");
        assert_eq!(aspm_text(0x0040), "off");
    }

    #[test]
    fn the_description_names_each_counter() {
        let stats = RxStats { ring_full: 3, longest_run: 256, rx_overflow: 12, fifo_over: 1, ..Default::default() };
        let tally = Tally { rx_missed: 77, rx_packets: 1000, ..Default::default() };
        let text = describe(&stats, Some(&tally), 256, Some((2, 0)));
        assert_eq!(text.lines().count(), 4);
        assert!(text.contains("rx ring 256: full 3 times, longest drain 256"), "{text}");
        assert!(text.contains("rx no descriptor 12, rx FIFO overflow 1"), "{text}");
        assert!(text.contains("rx 1000 missed 77"), "{text}");
        assert!(text.ends_with("ASPM: L1 as found, off now"), "{text}");
        assert!(describe(&stats, None, 256, None).ends_with("chip tally: not read"));
    }
}
