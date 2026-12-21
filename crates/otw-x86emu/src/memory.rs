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

    /// The read of a read-modify-write destination (`add [m], r`,
    /// `xchg`, `cmpxchg`, ...): the CPU accesses it with write intent, so
    /// a fault here is a write fault (Windows' access violation says
    /// "write" for such an instruction on an unmapped page).
    fn read_for_write(&mut self, address: u64, buf: &mut [u8]) -> Result<(), Fault> {
        self.read(address, buf).map_err(|fault| Fault { access: Access::Write, ..fault })
    }

    /// Around a `lock`ed instruction (and `xchg` with memory, locked
    /// always): an embedder whose guest threads run on several CPUs makes
    /// the read and the write between these one atomic step (#1323).
    fn lock_begin(&mut self) {}
    fn lock_end(&mut self) {}
}
