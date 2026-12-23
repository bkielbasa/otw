//! Realtek's PCI Express network cards: RTL8169, RTL8168/8111 (most
//! desktop boards with a Realtek port), RTL8101/8102 (fast Ethernet) and
//! RTL8125 (2.5 Gb/s). One receive and one send ring of descriptors,
//! polled, the poll woken by the chip's interrupt where it signals one
//! (`nic_irq`). The PHY is left as the firmware set it up. The ring's logic,
//! the counters and the settings by chip version are in `realtek_ring`.

use alloc::vec::Vec;

use crate::nic::{wait_for, Buffers, Nic, Registers};
use crate::pci;
use crate::realtek_ring::{self as ring, ChipStatus, Tally, BUFFER};
use crate::rx_ring::{RxRing, RxSlots, RX_RING};

const TX_RING: usize = 64;

const COUNTER_ADDR: u32 = 0x10;
const TNPDS: u32 = 0x20;
const CHIP_CMD: u32 = 0x37;
const TX_POLL: u32 = 0x38;
const INTR_MASK: u32 = 0x3C;
const INTR_STATUS: u32 = 0x3E;
const TX_CONFIG: u32 = 0x40;
const RX_CONFIG: u32 = 0x44;
const CFG9346: u32 = 0x50;
const PHY_STATUS: u32 = 0x6C;
const RX_MAX_SIZE: u32 = 0xDA;
const INTR_MITIGATE: u32 = 0xE2;
const RDSAR: u32 = 0xE4;
const MAX_TX_PACKET: u32 = 0xEC;
const MISC: u32 = 0xF0;
/// RTL8125's interrupt mask and status (32 bits), and send poll.
const INTR_MASK_8125: u32 = 0x38;
const INTR_STATUS_8125: u32 = 0x3C;
const TX_POLL_8125: u32 = 0x90;
/// CounterAddrLow's "dump the tally now" bit (clear again when done).
const COUNTER_DUMP: u32 = 0x8;
/// Receive and send done: with interrupts on, left for the handler to
/// clear (cleared by the poll, a frame that came meanwhile would raise
/// no interrupt once the chip is unmasked).
const RX_TX_OK: u16 = 0x0001 | 0x0004;
/// What the chip interrupts for (#1768): r8169's set (RxOK, RxErr, TxOK,
/// TxErr, LinkChg) and the ring found full (RxOverflow: no descriptor;
/// RxFIFOOver).
const INTERRUPTS: u16 = RX_TX_OK | ring::RX_ERR | ring::TX_ERR | ring::LINK_CHANGE | ring::RX_OVERFLOW | ring::RX_FIFO_OVER;

/// The interrupt handler's part (`nic_irq`): mask the chip, clear and
/// return its status bits.
fn irq_ack(regs: Registers) -> u32 {
    regs.w16(INTR_MASK, 0);
    let bits = regs.r16(INTR_STATUS);
    if bits == 0xFFFF {
        return 0;
    }
    regs.w16(INTR_STATUS, bits);
    bits as u32
}

fn irq_ack_8125(regs: Registers) -> u32 {
    regs.w32(INTR_MASK_8125, 0);
    let bits = regs.r32(INTR_STATUS_8125);
    if bits == u32::MAX {
        return 0;
    }
    regs.w32(INTR_STATUS_8125, bits);
    bits
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Chip {
    Rtl8169,
    /// RTL8168/8111 and RTL8101/8102: the PCI Express ones.
    Rtl8168,
    Rtl8125,
}

/// Which of Realtek's cards (or ones built on them) a device is.
pub fn chip(vendor: u16, device: u16) -> Option<Chip> {
    match (vendor, device) {
        (0x10EC, 0x8169 | 0x8167) | (0x1186, 0x4300 | 0x4302) | (0x1259, 0xC107) | (0x16EC, 0x0116) | (0x1737, 0x1032) => {
            Some(Chip::Rtl8169)
        }
        (0x10EC, 0x8168 | 0x8161 | 0x8136 | 0x2502 | 0x2600) | (0x1186, 0x4B10) => Some(Chip::Rtl8168),
        (0x10EC, 0x8125 | 0x8126 | 0x3000 | 0x5000) => Some(Chip::Rtl8125),
        _ => None,
    }
}

/// A receive descriptor the card may fill.
fn rx_descriptor(descriptor: &mut [u8], buffer: u64, last: bool) {
    descriptor[4..8].fill(0);
    descriptor[8..16].copy_from_slice(&buffer.to_le_bytes());
    crate::arch::dma_wmb();
    descriptor[0..4].copy_from_slice(&ring::rx_opts(last).to_le_bytes());
}

/// A send descriptor for one whole frame.
fn tx_descriptor(descriptor: &mut [u8], buffer: u64, length: usize, last: bool) {
    descriptor[4..8].fill(0);
    descriptor[8..16].copy_from_slice(&buffer.to_le_bytes());
    crate::arch::dma_wmb();
    descriptor[0..4].copy_from_slice(&ring::tx_opts(length, last).to_le_bytes());
}

fn tx_done(descriptor: &[u8]) -> bool {
    if u32::from_le_bytes(descriptor[0..4].try_into().unwrap()) & ring::OWN == 0 {
        crate::arch::dma_rmb();
        true
    } else {
        false
    }
}

/// The receive ring in DMA memory, as `RxRing` drains it.
struct Slots<'a> {
    ring: &'a Buffers,
    buffers: &'a Buffers,
}

impl RxSlots for Slots<'_> {
    fn done(&self, i: usize) -> Option<usize> {
        let opts = u32::from_le_bytes(self.ring.get(i)[0..4].try_into().unwrap());
        // The frame is read only after its descriptor said it is there.
        crate::arch::dma_rmb();
        ring::rx_status(opts)
    }

    fn frame(&self, i: usize, length: usize) -> Vec<u8> {
        self.buffers.get(i)[..length].to_vec()
    }

    fn refill(&mut self, i: usize, last: bool) {
        rx_descriptor(self.ring.get(i), self.buffers.address(i), last);
    }
}

pub struct RealtekNet {
    chip: Chip,
    regs: Registers,
    mac: [u8; 6],
    receive: Buffers,
    receive_ring: Buffers,
    send: Buffers,
    send_ring: Buffers,
    rx: RxRing,
    /// The chip's interrupt status bits seen.
    status: ChipStatus,
    tx_next: usize,
    tx_clean: usize,
    sent: u64,
    /// The chip's version (TxConfig's XID bits).
    version: u32,
    /// Where the chip dumps its tally counters.
    tally: crate::disk::DmaBuffer,
    /// PCI Express Link Control's ASPM bits as the firmware left them and
    /// as set here.
    aspm: Option<(u16, u16)>,
    /// It interrupts (`nic_irq`): unmasked after each poll.
    interrupts: bool,
}

unsafe impl Send for RealtekNet {}

pub fn probe(device: &pci::Device) -> Option<RealtekNet> {
    let chip = chip(device.vendor, device.device)?;
    let regs = Registers::of(device)?;
    device.enable();
    let aspm = aspm_l1_off(device);
    let mut card = RealtekNet::start(chip, regs);
    card.aspm = aspm;
    crate::nic::note(
        alloc::format!(
            "Realtek network card {} ({:?}, version {:#x}), link {}",
            crate::nic::place(device),
            chip,
            card.version,
            if regs.r8(PHY_STATUS) & 2 != 0 { "up" } else { "down (yet)" }
        ),
        0,
    );
    // Polling stays the fallback: a chip whose interrupt never comes is
    // still served every millisecond while frames come (`nic_irq`).
    let ack: crate::nic_irq::Ack = if chip == Chip::Rtl8125 { irq_ack_8125 } else { irq_ack };
    card.interrupts = crate::nic_irq::setup(device, Ok((regs, ack)));
    card.interrupts_on();
    Some(card)
}

/// Turn ASPM L1 off on the card's PCI Express link, as Linux's r8169
/// does for these chips (their L1 exits stall DMA, and some hang): the
/// Link Control bits as found and as left. None: no PCI Express
/// capability.
fn aspm_l1_off(device: &pci::Device) -> Option<(u16, u16)> {
    if device.read(0x04) >> 16 & 0x10 == 0 {
        return None;
    }
    let mut at = (device.read(0x34) & 0xFC) as u8;
    for _ in 0..48 {
        if at == 0 {
            return None;
        }
        let header = device.read(at);
        if header & 0xFF == 0x10 {
            let control = device.read(at + 0x10) as u16;
            let wanted = ring::without_l1(control);
            if wanted != control {
                // The upper half (Link Status) is written as 0: its
                // write-one-to-clear bits stay.
                device.write(at + 0x10, wanted as u32);
            }
            return Some((control, device.read(at + 0x10) as u16));
        }
        at = (header >> 8 & 0xFC) as u8;
    }
    None
}

impl RealtekNet {
    fn start(chip: Chip, regs: Registers) -> Self {
        let mask_all = || {
            if chip == Chip::Rtl8125 {
                regs.w32(INTR_MASK_8125, 0);
                regs.w32(INTR_STATUS_8125, u32::MAX);
            } else {
                regs.w16(INTR_MASK, 0);
                regs.w16(INTR_STATUS, 0xFFFF);
            }
        };
        let version = regs.r32(TX_CONFIG) >> 20 & 0x7CF;
        mask_all();
        regs.w8(CHIP_CMD, 0x10);
        wait_for(100_000, || regs.r8(CHIP_CMD) & 0x10 == 0);
        mask_all();
        let mut mac = [0u8; 6];
        for (i, byte) in mac.iter_mut().enumerate() {
            *byte = regs.r8(i as u32);
        }
        let card = Self {
            chip,
            regs,
            mac,
            receive: Buffers::new(RX_RING, BUFFER),
            receive_ring: Buffers::new(RX_RING, 16),
            send: Buffers::new(TX_RING, BUFFER),
            send_ring: Buffers::new(TX_RING, 16),
            rx: RxRing::default(),
            status: ChipStatus::default(),
            tx_next: 0,
            tx_clean: 0,
            sent: 0,
            version,
            tally: crate::disk::DmaBuffer::new(ring::TALLY_SIZE),
            aspm: None,
            interrupts: false,
        };
        for i in 0..RX_RING {
            rx_descriptor(card.receive_ring.get(i), card.receive.address(i), i == RX_RING - 1);
        }
        for i in 0..TX_RING {
            card.send_ring.get(i).fill(0);
        }
        regs.w8(CFG9346, 0xC0); // configuration writable
        if chip != Chip::Rtl8169 {
            // Newer chips come out of reset with receiving gated off.
            regs.w32(MISC, regs.r32(MISC) & !(1 << 19));
        }
        regs.w16(RX_MAX_SIZE, BUFFER as u16);
        regs.w8(MAX_TX_PACKET, 0x3F);
        if chip == Chip::Rtl8168 {
            // No interrupt coalescing (Linux's choice; the handler masks
            // the chip until the next poll anyway).
            regs.w16(INTR_MITIGATE, 0);
        }
        let ring = card.send_ring.address(0);
        regs.w32(TNPDS, ring as u32);
        regs.w32(TNPDS + 4, (ring >> 32) as u32);
        let ring = card.receive_ring.address(0);
        regs.w32(RDSAR, ring as u32);
        regs.w32(RDSAR + 4, (ring >> 32) as u32);
        crate::arch::dma_wmb();
        regs.w8(CHIP_CMD, 0x0C); // receive and send
        // Gap between frames (96 bits), any size of DMA burst.
        regs.w32(TX_CONFIG, 3 << 24 | 7 << 8);
        // The receive settings the chip's version wants; broadcasts,
        // multicasts and frames for this address.
        regs.w32(RX_CONFIG, ring::rx_config(chip == Chip::Rtl8125, version) | 0x0E);
        regs.w32(0x08, u32::MAX);
        regs.w32(0x0C, u32::MAX);
        regs.w8(CFG9346, 0);
        regs.w8(CHIP_CMD, 0x0C);
        card
    }

    fn reclaim(&mut self) {
        while self.tx_clean != self.tx_next && tx_done(self.send_ring.get(self.tx_clean)) {
            self.tx_clean = (self.tx_clean + 1) % TX_RING;
        }
    }

    /// The interrupt status the chip latched (masked, so only read here):
    /// counted, and cleared.
    fn check_status(&mut self) {
        // What the interrupt handler found and cleared.
        let seen = crate::nic_irq::take_seen();
        if seen != 0 {
            self.status.status(seen as u16);
        }
        let keep = if self.interrupts { RX_TX_OK } else { 0 };
        if self.chip == Chip::Rtl8125 {
            let read = self.regs.r32(INTR_STATUS_8125);
            let bits = read & !(keep as u32);
            if bits != 0 && read != u32::MAX {
                self.status.status(bits as u16);
                self.regs.w32(INTR_STATUS_8125, bits);
            }
        } else {
            let read = self.regs.r16(INTR_STATUS);
            let bits = read & !keep;
            if bits != 0 && read != 0xFFFF {
                let clear = self.status.status(bits);
                self.regs.w16(INTR_STATUS, clear);
            }
        }
    }

    /// The chip's tally counters, dumped into memory (while receiving
    /// is on: some chips cannot otherwise).
    fn read_tally(&mut self) -> Option<Tally> {
        if self.regs.r8(CHIP_CMD) & 0x08 == 0 {
            return None;
        }
        let address = self.tally.address();
        self.regs.w32(COUNTER_ADDR + 4, (address >> 32) as u32);
        self.regs.w32(COUNTER_ADDR, address as u32);
        self.regs.w32(COUNTER_ADDR, address as u32 | COUNTER_DUMP);
        if !wait_for(10_000, || self.regs.r32(COUNTER_ADDR) & COUNTER_DUMP == 0) {
            return None;
        }
        crate::arch::dma_rmb();
        Tally::parse(self.tally.slice())
    }
}

impl Nic for RealtekNet {
    fn name(&self) -> &'static str {
        "Realtek"
    }

    fn mac(&self) -> [u8; 6] {
        self.mac
    }

    fn receive(&mut self) -> Option<Vec<u8>> {
        let mut slots = Slots { ring: &self.receive_ring, buffers: &self.receive };
        let frame = self.rx.take(&mut slots, RX_RING, BUFFER);
        if frame.is_none() {
            // The ring drained: what the chip saw meanwhile.
            self.check_status();
        }
        frame
    }

    fn can_send(&mut self) -> bool {
        self.reclaim();
        (self.tx_next + 1) % TX_RING != self.tx_clean
    }

    fn send(&mut self, frame: &[u8]) {
        if !self.can_send() {
            return;
        }
        let i = self.tx_next;
        // Short frames padded here (not every chip does it).
        let length = frame.len().clamp(60, BUFFER);
        let buffer = self.send.get(i);
        buffer[..frame.len().min(BUFFER)].copy_from_slice(&frame[..frame.len().min(BUFFER)]);
        buffer[frame.len().min(length)..length].fill(0);
        let address = self.send.address(i);
        tx_descriptor(self.send_ring.get(i), address, length, i == TX_RING - 1);
        self.tx_next = (i + 1) % TX_RING;
        crate::arch::dma_wmb();
        if self.chip == Chip::Rtl8125 {
            self.regs.w16(TX_POLL_8125, 1);
        } else {
            self.regs.w8(TX_POLL, 0x40);
        }
        self.sent += 1;
    }

    fn link_up(&mut self) -> bool {
        self.regs.r8(PHY_STATUS) & 2 != 0
    }

    fn counters(&self) -> (u64, u64) {
        (self.rx.stats.frames, self.sent)
    }

    fn detail(&self) -> Option<alloc::string::String> {
        Some(alloc::format!("{:?}, chip version {:#x}", self.chip, self.version))
    }

    fn diagnostics(&mut self) -> Option<alloc::string::String> {
        self.check_status();
        let tally = self.read_tally();
        Some(ring::describe(&self.rx.stats, &self.status, tally.as_ref(), RX_RING, self.aspm))
    }

    fn interrupts_on(&mut self) {
        if !self.interrupts {
            return;
        }
        if self.chip == Chip::Rtl8125 {
            self.regs.w32(INTR_MASK_8125, INTERRUPTS as u32);
        } else {
            self.regs.w16(INTR_MASK, INTERRUPTS);
        }
    }
}
