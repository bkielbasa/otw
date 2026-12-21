//! Where x87, MMX and SSE come in (#1321): their state and their opcodes.
//!
//! The decoder sends them here with the prefixes read and EIP still at
//! the instruction; each answers [`Exit::Unsupported`] until it is
//! implemented, so the embedder sees exactly which instruction a program
//! needed. `fwait` (`9B`) runs as a no-op: with no x87 there is nothing
//! pending.

use crate::decode::Exec;
use crate::memory::Memory;
use crate::state::Exit;

/// The x87, MMX and SSE registers (#1321): empty for now.
#[derive(Clone, Default, Debug)]
pub struct Extended {}

impl<M: Memory> Exec<'_, M> {
    /// `D8`-`DF`: an x87 instruction.
    pub(crate) fn x87(&mut self, _opcode: u8) -> Result<(), Exit> {
        Err(Exit::Unsupported)
    }

    /// A two-byte (`0F xx`) or three-byte (`0F 38 xx`, `0F 3A xx`)
    /// MMX/SSE opcode, with its mandatory prefix in `self.i` (66, F2, F3).
    pub(crate) fn simd(&mut self, _opcode: u8) -> Result<(), Exit> {
        Err(Exit::Unsupported)
    }
}
