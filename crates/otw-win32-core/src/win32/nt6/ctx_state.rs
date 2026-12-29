//! A CONTEXT's x87, SSE and debug registers, as GetThreadContext gives
//! and SetThreadContext takes them (#1106).
//!
//! Windows (scripts/windows-oracle/ctx1108.c round 1105, x64 and x86,
//! Server 2025 and 2022, notes/ctx1108.md):
//!
//! - x64's FltSave is the thread's FXSAVE image; SetThreadContext of
//!   CONTEXT_FLOATING_POINT takes it whole but its MxCsr (the CONTEXT's
//!   own MxCsr wins);
//! - an x86 thread's ExtendedRegisters is its FXSAVE image, and its
//!   FloatSave the x87's state as `fnsave` lays it: the control and status
//!   words, the full tag word (each register classified from its contents:
//!   valid, zero, special or empty), ErrorOffset the last instruction's
//!   address, ErrorSelector, DataOffset, DataSelector and Cr0NpxState 0,
//!   ST0-ST7 packed in 10 bytes each. CONTEXT_FLOATING_POINT and
//!   CONTEXT_EXTENDED_REGISTERS each change the state both show; given
//!   both FloatSave wins; its tag word marks each register empty (3) or
//!   full (anything else). A thread that has not used the x87: control
//!   word 0x27F, every register empty;
//! - the debug registers are kept by thread ([`crate::kernel::debugregs`]:
//!   what is kept, and how they read once the thread has run).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::kernel::context32;
use crate::kernel::debugregs::{self, DebugRegisters};
use crate::kernel::memory::FullRegisters;

pub use crate::kernel::context32::{apply_float_save, float_save, full_tag_word, x87_of, FRESH_FCW};

/// x64's FltSave and x86's FloatSave and ExtendedRegisters, and both
/// widths' debug registers, in a CONTEXT.
const X64_FLTSAVE: usize = 0x100;
const X86_FLOATSAVE: usize = context32::FLOATSAVE;
const X86_EXTENDED: usize = context32::EXTENDED;
const X64_DR: usize = 0x48;
const X86_DR: usize = 0x4;

/// `full`'s x87 state and debug registers into the CONTEXT `bytes` (its
/// other parts already there: x64's MxCsr and XMM registers).
pub fn put_state(bytes: &mut [u8], full: &FullRegisters, x64: bool, arm64: bool) {
    if arm64 {
        return;
    }
    if x64 {
        let image = x87_of(full);
        bytes[X64_FLTSAVE..X64_FLTSAVE + 24].copy_from_slice(&image[..24]);
        bytes[X64_FLTSAVE + 32..X64_FLTSAVE + 160].copy_from_slice(&image[32..]);
        for (i, value) in full.dr.iter().enumerate() {
            bytes[X64_DR + 8 * i..X64_DR + 8 * i + 8].copy_from_slice(&value.to_le_bytes());
        }
        return;
    }
    context32::put_fp(bytes, full);
    for (i, value) in full.dr.iter().enumerate() {
        bytes[X86_DR + 4 * i..X86_DR + 4 * i + 4].copy_from_slice(&(*value as u32).to_le_bytes());
    }
}

/// The x87 and SSE state the CONTEXT `bytes` (the thread's own with the
/// parts `parts` set) gives `merged`, the thread's registers before being
/// `registers`.
pub fn take_state(merged: &mut FullRegisters, registers: &FullRegisters, bytes: &[u8], parts: &[(usize, usize)], x64: bool, arm64: bool) {
    let set = |at: usize| parts.iter().any(|&(from, to)| (from..to).contains(&at));
    merged.x87 = registers.x87;
    if arm64 {
        return;
    }
    if x64 {
        if set(X64_FLTSAVE) {
            let mut image = [0u8; 160];
            image[..24].copy_from_slice(&bytes[X64_FLTSAVE..X64_FLTSAVE + 24]);
            image[32..].copy_from_slice(&bytes[X64_FLTSAVE + 32..X64_FLTSAVE + 160]);
            merged.set_x87_image(&image);
        }
        return;
    }
    merged.mxcsr = registers.mxcsr;
    merged.xmm = registers.xmm;
    let (floating, extended) = (set(X86_FLOATSAVE), set(X86_EXTENDED));
    if !floating && !extended {
        return;
    }
    let mut image = x87_of(registers);
    if extended {
        let area = &bytes[X86_EXTENDED..X86_EXTENDED + 512];
        image.copy_from_slice(&area[..160]);
        image[24..32].fill(0);
        merged.mxcsr = u32::from_le_bytes(area[24..28].try_into().unwrap()) & 0xFFFF;
        for (i, xmm) in merged.xmm.iter_mut().take(8).enumerate() {
            xmm.copy_from_slice(&area[160 + 16 * i..176 + 16 * i]);
        }
    }
    if floating {
        apply_float_save(&mut image, &bytes[X86_FLOATSAVE..X86_FLOATSAVE + 112]);
    }
    // (An image all zero, FCW 0 and every register empty, is taken by the
    // runners as none given: the thread's x87 stays.)
    merged.set_x87_image(&image);
}

/// Thread `id`'s debug registers into `full` for GetThreadContext: as kept,
/// and as loaded (Dr6's bits that read 1, x64's Dr7 bit 10) when read by
/// the thread itself (`own`) or once it has run since they were set.
pub fn load_debug(full: &mut FullRegisters, id: u32, wide: bool, own: bool) {
    let (registers, ran) = debugregs::get(id);
    let registers = if own || ran { registers.as_loaded(wide) } else { registers };
    full.dr = [registers.dr[0], registers.dr[1], registers.dr[2], registers.dr[3], registers.dr6, registers.dr7];
}

/// SetThreadContext of thread `id` with CONTEXT_DEBUG_REGISTERS in its
/// flags: the debug registers of the CONTEXT `given` (`x64`'s layout or
/// x86's), kept as Windows keeps them for a thread of that width;
/// `goes_on`: the thread runs from them at once (the caller itself, one
/// not suspended).
pub fn store_debug(id: u32, given: &[u8], x64: bool, goes_on: bool) {
    let value = |i: usize| {
        if x64 {
            u64::from_le_bytes(given[X64_DR + 8 * i..X64_DR + 8 * i + 8].try_into().unwrap())
        } else {
            u64::from(u32::from_le_bytes(given[X86_DR + 4 * i..X86_DR + 4 * i + 4].try_into().unwrap()))
        }
    };
    let registers = DebugRegisters { dr: [value(0), value(1), value(2), value(3)], dr6: value(4), dr7: value(5) };
    debugregs::set(id, registers.kept(x64), goes_on);
}

/// CONTEXT_DEBUG_REGISTERS' bit of ContextFlags (x64's and x86's).
pub const CONTEXT_DEBUG_REGISTERS: u32 = 0x10;

#[cfg(test)]
#[path = "ctx_state_tests.rs"]
mod tests;
