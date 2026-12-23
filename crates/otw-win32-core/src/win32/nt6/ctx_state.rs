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

use crate::kernel::debugregs::{self, DebugRegisters};
use crate::kernel::memory::FullRegisters;

/// The x87's control word as a thread starts with it.
pub const FRESH_FCW: u16 = 0x27F;
/// MXCSR_MASK as an FXSAVE image of OTW's processor gives it.
const MXCSR_MASK: u32 = 0xFFFF;

/// x64's FltSave and x86's FloatSave and ExtendedRegisters, and both
/// widths' debug registers, in a CONTEXT.
const X64_FLTSAVE: usize = 0x100;
const X86_FLOATSAVE: usize = 0x1C;
const X86_EXTENDED: usize = 0xCC;
const X64_DR: usize = 0x48;
const X86_DR: usize = 0x4;

/// `full`'s x87 image, or a fresh thread's where its runner gave none.
pub fn x87_of(full: &FullRegisters) -> [u8; 160] {
    if full.has_x87() {
        return full.x87_image();
    }
    let mut image = [0u8; 160];
    image[0..2].copy_from_slice(&FRESH_FCW.to_le_bytes());
    image
}

/// The full tag word of an x87 image: for each physical register (bits
/// 2i, 2i+1) empty (3) where the abridged tags say so, else classified
/// from its contents: zero (1), special (2: NaN, infinity, denormal,
/// unnormal) or valid (0).
pub fn full_tag_word(image: &[u8; 160]) -> u16 {
    let top = (u16::from_le_bytes([image[2], image[3]]) >> 11) & 7;
    (0..8u16).fold(0, |tags, physical| {
        let tag = if image[4] & (1 << physical) == 0 {
            3
        } else {
            let slot = 32 + 16 * ((physical + 8 - top) & 7) as usize;
            let mantissa = u64::from_le_bytes(image[slot..slot + 8].try_into().unwrap());
            let exponent = u16::from_le_bytes([image[slot + 8], image[slot + 9]]) & 0x7FFF;
            match (exponent, mantissa) {
                (0x7FFF, _) => 2,
                (0, 0) => 1,
                (0, _) => 2,
                _ if mantissa >> 63 == 0 => 2,
                _ => 0,
            }
        };
        tags | tag << (2 * physical)
    })
}

/// An x86 CONTEXT's FloatSave (FLOATING_SAVE_AREA, 112 bytes) of an x87
/// image, as Windows fills it.
pub fn float_save(image: &[u8; 160]) -> [u8; 112] {
    let mut area = [0u8; 112];
    let word = |at: usize| u32::from(u16::from_le_bytes([image[at], image[at + 1]]));
    area[0..4].copy_from_slice(&word(0).to_le_bytes());
    area[4..8].copy_from_slice(&word(2).to_le_bytes());
    area[8..12].copy_from_slice(&u32::from(full_tag_word(image)).to_le_bytes());
    area[12..16].copy_from_slice(&image[8..12]);
    for st in 0..8 {
        area[28 + 10 * st..38 + 10 * st].copy_from_slice(&image[32 + 16 * st..42 + 16 * st]);
    }
    area
}

/// The x87 image with a FloatSave put in: the control and status words,
/// the tags (empty where its tag word says so, full elsewhere), the last
/// instruction and operand, ST0-ST7.
pub fn apply_float_save(image: &mut [u8; 160], area: &[u8]) {
    let dword = |at: usize| u32::from_le_bytes(area[at..at + 4].try_into().unwrap());
    image[0..2].copy_from_slice(&area[0..2]);
    image[2..4].copy_from_slice(&area[4..6]);
    let tags = dword(8);
    image[4] = (0..8).filter(|i| (tags >> (2 * i)) & 3 != 3).fold(0u8, |bits, i| bits | 1 << i);
    let selector = dword(16);
    image[6..8].copy_from_slice(&(((selector >> 16) & 0x7FF) as u16).to_le_bytes());
    image[8..12].copy_from_slice(&area[12..16]);
    image[12..14].copy_from_slice(&(selector as u16).to_le_bytes());
    image[16..20].copy_from_slice(&area[20..24]);
    image[20..22].copy_from_slice(&area[24..26]);
    for st in 0..8 {
        image[32 + 16 * st..42 + 16 * st].copy_from_slice(&area[28 + 10 * st..38 + 10 * st]);
    }
}

/// `full`'s x87 state and debug registers into the CONTEXT `bytes` (its
/// other parts already there: x64's MxCsr and XMM registers).
pub fn put_state(bytes: &mut [u8], full: &FullRegisters, x64: bool, arm64: bool) {
    if arm64 {
        return;
    }
    let image = x87_of(full);
    if x64 {
        bytes[X64_FLTSAVE..X64_FLTSAVE + 24].copy_from_slice(&image[..24]);
        bytes[X64_FLTSAVE + 32..X64_FLTSAVE + 160].copy_from_slice(&image[32..]);
        for (i, value) in full.dr.iter().enumerate() {
            bytes[X64_DR + 8 * i..X64_DR + 8 * i + 8].copy_from_slice(&value.to_le_bytes());
        }
        return;
    }
    bytes[X86_FLOATSAVE..X86_FLOATSAVE + 112].copy_from_slice(&float_save(&image));
    let extended = &mut bytes[X86_EXTENDED..X86_EXTENDED + 512];
    extended[..160].copy_from_slice(&image);
    let mxcsr = if full.mxcsr == 0 { 0x1F80 } else { full.mxcsr };
    extended[24..28].copy_from_slice(&mxcsr.to_le_bytes());
    extended[28..32].copy_from_slice(&MXCSR_MASK.to_le_bytes());
    for (i, xmm) in full.xmm.iter().take(8).enumerate() {
        extended[160 + 16 * i..176 + 16 * i].copy_from_slice(xmm);
    }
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
