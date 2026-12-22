//! The guest's memory as the interpreter sees it: the embedder's.

/// What an access was doing when it faulted.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Access {
    Read,
    Write,
    /// An instruction fetch.
    Execute,
}

/// A failed access: the first address that could not be accessed (for an
/// access that crosses into a page it may not touch, the first byte of
/// that page) and the kind of access.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Fault {
    pub address: u64,
    pub access: Access,
}

/// The guest's linear address space. Addresses are linear (the segment
/// base added). Each access is all or nothing: a write that faults writes
/// no byte, so an instruction that faults leaves memory as it was (but
/// for writes of earlier iterations of a `rep` instruction).
pub trait Memory {
    /// Reads `buf.len()` bytes at `address`.
    fn read(&mut self, address: u64, buf: &mut [u8]) -> Result<(), Fault>;

    /// Writes `data` at `address`, all of it or nothing.
    fn write(&mut self, address: u64, data: &[u8]) -> Result<(), Fault>;

    /// Instruction bytes: as many of `buf` as can be fetched from
    /// `address` on (at least one; the decoder asks again for the rest,
    /// e.g. past the end of a page), or the fault of the first byte
    /// ([`Access::Execute`]: not mapped or not executable).
    fn fetch(&mut self, address: u64, buf: &mut [u8]) -> Result<usize, Fault>;

    /// An instruction's first bytes: [`Memory::fetch`] into the first 15
    /// of `buf` (the longest instruction); how many it fetched. Anything
    /// may be left in the others: they are not looked at. An embedder
    /// whose memory is a pointer away overrides it with a copy of a fixed
    /// size (#1340: every instruction starts with it).
    fn fetch_window(&mut self, address: u64, buf: &mut [u8; 16]) -> Result<usize, Fault> {
        self.fetch(address, &mut buf[..15])
    }

    /// The read of a read-modify-write destination (`add [m], r`,
    /// `xchg`, `cmpxchg`, ...): the CPU accesses it with write intent, so
    /// a fault here is a write fault (Windows' access violation says
    /// "write" for such an instruction on an unmapped page).
    fn read_for_write(&mut self, address: u64, buf: &mut [u8]) -> Result<(), Fault> {
        self.read(address, buf).map_err(|fault| Fault { access: Access::Write, ..fault })
    }

    /// Around a `lock`ed instruction (and `xchg` with memory, locked
    /// always): an embedder whose guest threads run on several CPUs makes
    /// the read ([`Memory::read_for_write`]) and the write between these
    /// one atomic step (#1323, #1337).
    fn lock_begin(&mut self) {}

    /// The end of a locked instruction: false when its step did not take
    /// place, nothing of it written (another CPU changed the operand
    /// between the read and the write, so the embedder's compare and swap
    /// failed). The interpreter then puts the registers back and runs the
    /// instruction again, as if it had not started (#1337).
    fn lock_end(&mut self) -> bool {
        true
    }

    /// `mfence`: every access before it is seen by other CPUs before any
    /// after it (the one reordering x86 itself makes, a store passing a
    /// later load, is undone). Nothing for an embedder whose guest runs
    /// on one CPU at a time.
    fn fence(&mut self) {}
}
