//! xHCI transfer request blocks (TRBs): the 16-byte entries of the command,
//! transfer and event rings, and the rings themselves (who writes where,
//! and the cycle bit that tells the controller and the kernel which entries
//! are new).
//!
//! Pure logic, no hardware: the rings work on any `TrbMemory`, which the
//! driver backs with device memory and the tests with a vector.

/// One TRB: a 64-bit parameter, a status word and a control word (bit 0 is
/// the cycle bit, bits 10-15 the type).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Trb {
    pub parameter: u64,
    pub status: u32,
    pub control: u32,
}

// TRB types.
pub const NORMAL: u8 = 1;
pub const SETUP_STAGE: u8 = 2;
pub const DATA_STAGE: u8 = 3;
pub const STATUS_STAGE: u8 = 4;
pub const LINK: u8 = 6;
pub const ENABLE_SLOT: u8 = 9;
pub const DISABLE_SLOT: u8 = 10;
pub const ADDRESS_DEVICE: u8 = 11;
pub const CONFIGURE_ENDPOINT: u8 = 12;
pub const EVALUATE_CONTEXT: u8 = 13;
pub const RESET_ENDPOINT: u8 = 14;
pub const STOP_ENDPOINT: u8 = 15;
pub const SET_TR_DEQUEUE: u8 = 16;
pub const NO_OP_COMMAND: u8 = 23;
pub const TRANSFER_EVENT: u8 = 32;
pub const COMMAND_COMPLETION: u8 = 33;
pub const PORT_STATUS_CHANGE: u8 = 34;

// Completion codes.
pub const SUCCESS: u8 = 1;
pub const STALL: u8 = 6;
pub const SLOT_NOT_ENABLED: u8 = 11;
pub const SHORT_PACKET: u8 = 13;
pub const COMMAND_RING_STOPPED: u8 = 24;
pub const COMMAND_ABORTED: u8 = 25;

const CYCLE: u32 = 1 << 0;
/// Link TRB: the cycle bit toggles when the controller follows it.
const TOGGLE_CYCLE: u32 = 1 << 1;
/// Interrupt (an event) on a short packet.
const ISP: u32 = 1 << 2;
/// Chained: the transfer goes on in the next TRB.
const CHAIN: u32 = 1 << 4;
/// Interrupt (an event) on completion.
const IOC: u32 = 1 << 5;
/// Immediate data: the parameter holds the data itself (setup packets).
const IDT: u32 = 1 << 6;

impl Trb {
    fn of_type(kind: u8) -> Self {
        Self { parameter: 0, status: 0, control: (kind as u32) << 10 }
    }

    pub fn kind(&self) -> u8 {
        ((self.control >> 10) & 0x3F) as u8
    }

    pub fn cycle(&self) -> bool {
        self.control & CYCLE != 0
    }

    pub fn with_cycle(mut self, cycle: bool) -> Self {
        self.control = (self.control & !CYCLE) | cycle as u32;
        self
    }

    /// Go back to `target` (the ring's start), toggling the cycle bit.
    pub fn link(target: u64) -> Self {
        Self { parameter: target, control: (LINK as u32) << 10 | TOGGLE_CYCLE, ..Self::default() }
    }

    // ── Commands ──

    pub fn enable_slot() -> Self {
        Self::of_type(ENABLE_SLOT)
    }

    pub fn disable_slot(slot: u8) -> Self {
        Self::of_type(DISABLE_SLOT).slot(slot)
    }

    pub fn address_device(input_context: u64, slot: u8) -> Self {
        Self { parameter: input_context, ..Self::of_type(ADDRESS_DEVICE).slot(slot) }
    }

    pub fn configure_endpoint(input_context: u64, slot: u8) -> Self {
        Self { parameter: input_context, ..Self::of_type(CONFIGURE_ENDPOINT).slot(slot) }
    }

    pub fn evaluate_context(input_context: u64, slot: u8) -> Self {
        Self { parameter: input_context, ..Self::of_type(EVALUATE_CONTEXT).slot(slot) }
    }

    /// Take a halted endpoint (after a stall or error) back to stopped.
    pub fn reset_endpoint(slot: u8, dci: u8) -> Self {
        let mut trb = Self::of_type(RESET_ENDPOINT).slot(slot);
        trb.control |= (dci as u32) << 16;
        trb
    }

    /// Stop an endpoint's transfers (one that never ended is given up).
    pub fn stop_endpoint(slot: u8, dci: u8) -> Self {
        let mut trb = Self::of_type(STOP_ENDPOINT).slot(slot);
        trb.control |= (dci as u32) << 16;
        trb
    }

    /// Point a stopped endpoint at `dequeue` (with its cycle bit in bit 0).
    pub fn set_tr_dequeue(dequeue: u64, slot: u8, dci: u8) -> Self {
        let mut trb = Self { parameter: dequeue, ..Self::of_type(SET_TR_DEQUEUE).slot(slot) };
        trb.control |= (dci as u32) << 16;
        trb
    }

    pub fn no_op_command() -> Self {
        Self::of_type(NO_OP_COMMAND)
    }

    fn slot(mut self, slot: u8) -> Self {
        self.control |= (slot as u32) << 24;
        self
    }

    // ── Transfers ──

    /// The setup stage of a control transfer: the 8-byte request itself.
    /// `data_in`: None without a data stage, else its direction.
    pub fn setup(packet: [u8; 8], data_in: Option<bool>) -> Self {
        let transfer_type = match data_in {
            None => 0,
            Some(false) => 2,
            Some(true) => 3,
        };
        Self {
            parameter: u64::from_le_bytes(packet),
            status: 8,
            control: (SETUP_STAGE as u32) << 10 | IDT | transfer_type << 16,
        }
    }

    /// The data stage; coming in, a short packet gives an event (saying
    /// how much came) before the status stage's.
    pub fn data(buffer: u64, length: u32, data_in: bool) -> Self {
        let short = if data_in { ISP } else { 0 };
        Self { parameter: buffer, status: length & 0x1_FFFF, control: (DATA_STAGE as u32) << 10 | (data_in as u32) << 16 | short }
    }

    /// The status stage goes the other way from the data (in when there is
    /// none); it ends the transfer with an event.
    pub fn status_stage(data_in: Option<bool>) -> Self {
        let status_in = !matches!(data_in, Some(true));
        Self { control: (STATUS_STAGE as u32) << 10 | IOC | (status_in as u32) << 16, ..Self::default() }
    }

    /// A buffer to fill (or send) on an interrupt or bulk endpoint, with an
    /// event when done or short.
    pub fn normal(buffer: u64, length: u32) -> Self {
        Self { parameter: buffer, status: length & 0x1_FFFF, control: (NORMAL as u32) << 10 | IOC | ISP }
    }

    /// A piece of a transfer over several TRBs (more than one takes):
    /// chained to the next but the last, which gives the event; a short
    /// packet ends the transfer in any piece, with an event naming it.
    /// `td_size`: the packets still to come after this piece.
    pub fn normal_piece(buffer: u64, length: u32, last: bool, td_size: u32) -> Self {
        let ends = if last { IOC } else { CHAIN };
        Self { parameter: buffer, status: length & 0x1_FFFF | td_size.min(31) << 17, control: (NORMAL as u32) << 10 | ISP | ends }
    }

    /// Point a stopped endpoint's stream `stream` at `dequeue` (its cycle
    /// bit in bit 0), a primary ring.
    pub fn set_tr_dequeue_stream(dequeue: u64, slot: u8, dci: u8, stream: u16) -> Self {
        const PRIMARY_RING: u64 = 1 << 1;
        let mut trb = Self::set_tr_dequeue(dequeue & !0xE | PRIMARY_RING, slot, dci);
        trb.status = (stream as u32) << 16;
        trb
    }
}

/// The most one TRB's buffer holds without crossing a 64 KiB boundary.
pub const TRB_MOST: u64 = 64 * 1024;

/// The pieces of a transfer of `length` bytes from `buffer`: each up to
/// the next 64 KiB boundary (which a TRB's buffer must not cross), as
/// (address, length, packets still to come after it) for packets of
/// `max_packet` bytes. Allocates nothing.
pub fn pieces(buffer: u64, length: usize, max_packet: usize) -> impl Iterator<Item = (u64, u32, u32)> {
    let end = buffer + length as u64;
    let packets = length.div_ceil(max_packet.max(1)) as u64;
    let mut at = buffer;
    core::iter::from_fn(move || {
        if at >= end {
            return None;
        }
        let next = ((at / TRB_MOST + 1) * TRB_MOST).min(end);
        let piece = (at, (next - at) as u32, if next == end { 0 } else { (packets - (next - buffer) / max_packet.max(1) as u64) as u32 });
        at = next;
        Some(piece)
    })
}

/// What an event TRB says.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Event {
    /// A transfer TRB (at `trb`) completed; `remaining` bytes were not
    /// transferred.
    Transfer { trb: u64, code: u8, remaining: u32, slot: u8, dci: u8 },
    /// A command (at `trb`) completed; Enable Slot's gives the slot.
    Command { trb: u64, code: u8, slot: u8 },
    /// A root hub port's status changed (ports count from 1).
    Port { port: u8 },
    Other { kind: u8 },
}

impl Event {
    pub fn decode(trb: &Trb) -> Self {
        let code = (trb.status >> 24) as u8;
        let slot = (trb.control >> 24) as u8;
        match trb.kind() {
            TRANSFER_EVENT => Event::Transfer {
                trb: trb.parameter,
                code,
                remaining: trb.status & 0xFF_FFFF,
                slot,
                dci: ((trb.control >> 16) & 0x1F) as u8,
            },
            COMMAND_COMPLETION => Event::Command { trb: trb.parameter, code, slot },
            PORT_STATUS_CHANGE => Event::Port { port: (trb.parameter >> 24) as u8 },
            kind => Event::Other { kind },
        }
    }
}

/// Where a ring's TRBs are: `len` of them at device address `base`.
pub trait TrbMemory {
    fn len(&self) -> usize;
    fn base(&self) -> u64;
    fn read(&self, index: usize) -> Trb;
    /// Write the entry; the control word (with the cycle bit, which hands
    /// the entry over) last.
    fn write(&mut self, index: usize, trb: Trb);
}

/// A ring the kernel fills and the controller reads (commands, an
/// endpoint's transfers). Its last entry links back to the first.
#[derive(Clone, Copy, Debug)]
pub struct ProducerRing {
    enqueue: usize,
    cycle: bool,
}

impl Default for ProducerRing {
    fn default() -> Self {
        Self::new()
    }
}

impl ProducerRing {
    pub const fn new() -> Self {
        Self { enqueue: 0, cycle: true }
    }

    /// Add `trb` (with the ring's cycle bit); returns its device address,
    /// which events about it name.
    pub fn push(&mut self, memory: &mut impl TrbMemory, trb: Trb) -> u64 {
        let index = self.enqueue;
        memory.write(index, trb.with_cycle(self.cycle));
        self.enqueue += 1;
        if self.enqueue == memory.len() - 1 {
            // A transfer that goes on past the link goes on through it.
            let mut link = Trb::link(memory.base());
            link.control |= trb.control & CHAIN;
            memory.write(self.enqueue, link.with_cycle(self.cycle));
            self.enqueue = 0;
            self.cycle = !self.cycle;
        }
        memory.base() + index as u64 * 16
    }

    /// Where the next TRB goes, with the cycle bit in bit 0 (for the ring's
    /// registers, or Set TR Dequeue after an endpoint halted).
    pub fn dequeue_pointer(&self, base: u64) -> u64 {
        base + self.enqueue as u64 * 16 | self.cycle as u64
    }
}

/// The ring the controller fills with events and the kernel reads.
#[derive(Clone, Copy, Debug)]
pub struct EventRing {
    dequeue: usize,
    cycle: bool,
}

impl Default for EventRing {
    fn default() -> Self {
        Self::new()
    }
}

impl EventRing {
    pub const fn new() -> Self {
        Self { dequeue: 0, cycle: true }
    }

    /// The next event, if the controller wrote one.
    pub fn pop(&mut self, memory: &impl TrbMemory) -> Option<Trb> {
        let trb = memory.read(self.dequeue);
        if trb.cycle() != self.cycle {
            return None;
        }
        self.dequeue += 1;
        if self.dequeue == memory.len() {
            self.dequeue = 0;
            self.cycle = !self.cycle;
        }
        Some(trb)
    }

    /// What the kernel has read up to (for the dequeue pointer register).
    pub fn dequeue_pointer(&self, base: u64) -> u64 {
        base + self.dequeue as u64 * 16
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec;
    use alloc::vec::Vec;

    struct Memory(Vec<Trb>, u64);

    impl TrbMemory for Memory {
        fn len(&self) -> usize {
            self.0.len()
        }
        fn base(&self) -> u64 {
            self.1
        }
        fn read(&self, index: usize) -> Trb {
            self.0[index]
        }
        fn write(&mut self, index: usize, trb: Trb) {
            self.0[index] = trb;
        }
    }

    #[test]
    fn a_producer_ring_links_back_and_toggles_its_cycle() {
        let mut memory = Memory(vec![Trb::default(); 4], 0x1000);
        let mut ring = ProducerRing::new();
        assert_eq!(ring.push(&mut memory, Trb::no_op_command()), 0x1000);
        assert_eq!(ring.push(&mut memory, Trb::no_op_command()), 0x1010);
        assert_eq!(ring.dequeue_pointer(0x1000), 0x1021);
        // The third fills the last usable slot: the link follows, with the
        // same cycle, and the ring starts over with the other one.
        assert_eq!(ring.push(&mut memory, Trb::no_op_command()), 0x1020);
        let link = memory.0[3];
        assert_eq!(link.kind(), LINK);
        assert_eq!(link.parameter, 0x1000);
        assert!(link.cycle());
        assert_ne!(link.control & TOGGLE_CYCLE, 0);
        assert_eq!(ring.dequeue_pointer(0x1000), 0x1000);
        assert_eq!(ring.push(&mut memory, Trb::no_op_command()), 0x1000);
        assert!(!memory.0[0].cycle());
        assert!(memory.0[1].cycle(), "the old entry stays as it was");
        assert_eq!(link.control & CHAIN, 0);
        // A chained piece before the link: the link is chained too (the
        // transfer goes on through it).
        ring.push(&mut memory, Trb::no_op_command());
        ring.push(&mut memory, Trb::normal_piece(0x8000, 512, false, 1));
        assert_ne!(memory.0[3].control & CHAIN, 0);
    }

    #[test]
    fn an_event_ring_stops_at_the_controllers_cycle_and_wraps() {
        let event = |n: u64, cycle| Trb { parameter: n, status: 0, control: (COMMAND_COMPLETION as u32) << 10 }.with_cycle(cycle);
        let mut memory = Memory(vec![Trb::default(); 3], 0x2000);
        let mut ring = EventRing::new();
        assert!(ring.pop(&memory).is_none(), "zeroed memory holds no events");
        memory.0[0] = event(1, true);
        memory.0[1] = event(2, true);
        assert_eq!(ring.pop(&memory).unwrap().parameter, 1);
        assert_eq!(ring.pop(&memory).unwrap().parameter, 2);
        assert!(ring.pop(&memory).is_none());
        assert_eq!(ring.dequeue_pointer(0x2000), 0x2020);
        memory.0[2] = event(3, true);
        memory.0[0] = event(4, false);
        assert_eq!(ring.pop(&memory).unwrap().parameter, 3);
        // Wrapped: entries from the first lap (cycle 1) are old now.
        assert_eq!(ring.pop(&memory).unwrap().parameter, 4);
        assert!(ring.pop(&memory).is_none(), "entry 1 is still from the first lap");
    }

    #[test]
    fn control_transfer_stages() {
        let setup = Trb::setup([0x80, 6, 0, 1, 0, 0, 18, 0], Some(true));
        assert_eq!(setup.kind(), SETUP_STAGE);
        assert_eq!(setup.parameter, 0x0012_0000_0100_0680);
        assert_eq!(setup.status, 8);
        assert_eq!(setup.control >> 16 & 3, 3, "IN data stage");
        assert_ne!(setup.control & IDT, 0);
        let data = Trb::data(0x5000, 18, true);
        assert_eq!((data.kind(), data.status, data.control >> 16 & 1), (DATA_STAGE, 18, 1));
        assert_ne!(data.control & ISP, 0, "a short answer is told");
        assert_eq!(Trb::data(0x5000, 1, false).control & ISP, 0);
        // Status goes out after IN data, in otherwise.
        assert_eq!(Trb::status_stage(Some(true)).control >> 16 & 1, 0);
        assert_eq!(Trb::status_stage(None).control >> 16 & 1, 1);
        assert_eq!(Trb::status_stage(Some(false)).control >> 16 & 1, 1);
        assert_ne!(Trb::status_stage(None).control & IOC, 0);
        assert_eq!(Trb::setup([0; 8], None).control >> 16 & 3, 0);
        assert_eq!(Trb::setup([0; 8], Some(false)).control >> 16 & 3, 2);
    }

    #[test]
    fn a_transfer_past_64_kib_is_chained_pieces_none_across_a_boundary() {
        // 192 KiB from a 64 KiB boundary, packets of 1024: three pieces.
        let all: Vec<(u64, u32, u32)> = pieces(0x10_0000, 192 * 1024, 1024).collect();
        assert_eq!(all, [(0x10_0000, 0x1_0000, 128), (0x11_0000, 0x1_0000, 64), (0x12_0000, 0x1_0000, 0)]);
        // Not from a boundary: cut at each.
        let all: Vec<(u64, u32, u32)> = pieces(0x1_F000, 0x2000, 512).collect();
        assert_eq!(all, [(0x1_F000, 0x1000, 8), (0x2_0000, 0x1000, 0)]);
        // One page: one piece, as `normal` makes it.
        assert_eq!(pieces(0x5000, 4096, 512).collect::<Vec<_>>(), [(0x5000, 4096, 0)]);
        assert_eq!(pieces(0x5000, 0, 512).count(), 0);
        let first = Trb::normal_piece(0x10_0000, 0x1_0000, false, 128);
        assert_eq!((first.kind(), first.status, first.control & (CHAIN | IOC | ISP)), (NORMAL, 0x1_0000 | 31 << 17, CHAIN | ISP));
        let last = Trb::normal_piece(0x12_0000, 0x1_0000, true, 0);
        assert_eq!((last.status, last.control & (CHAIN | IOC | ISP)), (0x1_0000, IOC | ISP));
    }

    #[test]
    fn commands_name_their_slot_and_endpoint() {
        let trb = Trb::address_device(0x7000, 3);
        assert_eq!((trb.kind(), trb.parameter, trb.control >> 24), (ADDRESS_DEVICE, 0x7000, 3));
        let trb = Trb::reset_endpoint(2, 3);
        assert_eq!((trb.kind(), trb.control >> 24, trb.control >> 16 & 0x1F), (RESET_ENDPOINT, 2, 3));
        let trb = Trb::set_tr_dequeue(0x9001, 2, 3);
        assert_eq!((trb.kind(), trb.parameter, trb.control >> 16 & 0x1F), (SET_TR_DEQUEUE, 0x9001, 3));
        // A stream's: a primary ring (SCT 1), the stream in the status.
        let trb = Trb::set_tr_dequeue_stream(0x9001, 2, 3, 2);
        assert_eq!((trb.kind(), trb.parameter, trb.status, trb.control >> 16 & 0x1F), (SET_TR_DEQUEUE, 0x9003, 2 << 16, 3));
        let trb = Trb::stop_endpoint(4, 5);
        assert_eq!((trb.kind(), trb.control >> 24, trb.control >> 16 & 0x1F), (STOP_ENDPOINT, 4, 5));
        assert_eq!(Trb::disable_slot(5).control >> 24, 5);
        assert_eq!(Trb::configure_endpoint(1, 1).kind(), CONFIGURE_ENDPOINT);
        assert_eq!(Trb::evaluate_context(1, 1).kind(), EVALUATE_CONTEXT);
        assert_eq!(Trb::enable_slot().kind(), ENABLE_SLOT);
        let normal = Trb::normal(0x8000, 8);
        assert_eq!((normal.kind(), normal.status), (NORMAL, 8));
        assert_eq!(normal.control & (IOC | ISP), IOC | ISP);
    }

    #[test]
    fn events_decode() {
        let transfer = Trb { parameter: 0x1230, status: (SHORT_PACKET as u32) << 24 | 5, control: (TRANSFER_EVENT as u32) << 10 | 3 << 16 | 2 << 24 | 1 };
        assert_eq!(Event::decode(&transfer), Event::Transfer { trb: 0x1230, code: SHORT_PACKET, remaining: 5, slot: 2, dci: 3 });
        let command = Trb { parameter: 0x40, status: (SUCCESS as u32) << 24, control: (COMMAND_COMPLETION as u32) << 10 | 7 << 24 };
        assert_eq!(Event::decode(&command), Event::Command { trb: 0x40, code: SUCCESS, slot: 7 });
        let port = Trb { parameter: 4 << 24, status: 0, control: (PORT_STATUS_CHANGE as u32) << 10 };
        assert_eq!(Event::decode(&port), Event::Port { port: 4 });
        assert_eq!(Event::decode(&Trb { control: 37 << 10, ..Trb::default() }), Event::Other { kind: 37 });
    }
}
