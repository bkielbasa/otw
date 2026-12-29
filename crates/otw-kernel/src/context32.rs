//! The i386 `CONTEXT` (0x2CC bytes) as Windows gives it to a 32-bit
//! program's exception handlers (`trap2301.c`, `ctx1108.c`, #1106, #2618):
//! `FloatSave` (`fnsave`'s 112 bytes), the segment, integer and control
//! registers, and `ExtendedRegisters` (`fxsave`'s 512 bytes: x87, MXCSR
//! and XMM0-XMM7).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::eh;
use crate::memory::FullRegisters;

pub const CONTEXT_SIZE: u32 = 0x2CC;
/// `CONTEXT_i386 | CONTROL | INTEGER | SEGMENTS`.
pub const CONTEXT_FULL: u32 = 0x0001_0007;
/// What a 32-bit exception's `CONTEXT` has before `debugregs::into_context`
/// adds `CONTEXT_DEBUG_REGISTERS` (`0x10` -> `0x1007F`): `CONTEXT_FULL |
/// FLOATING_POINT | EXTENDED_REGISTERS | XSTATE` (#2618).
pub const CONTEXT_EXCEPTION: u32 = 0x0001_006F;

/// The x87's control word as a thread starts with it.
pub const FRESH_FCW: u16 = 0x27F;
/// MXCSR_MASK as an FXSAVE image of OTW's processor gives it.
pub const MXCSR_MASK: u32 = 0xFFFF;

pub const FLOATSAVE: usize = 0x1C;
pub const EXTENDED: usize = 0xCC;

/// `full`'s x87 image, or a fresh thread's where its runner gave none.
pub fn x87_of(full: &FullRegisters) -> [u8; 160] {
    if full.has_x87() {
        return full.x87_image();
    }
    let mut image = [0u8; 160];
    image[0..2].copy_from_slice(&FRESH_FCW.to_le_bytes());
    image
}

/// `full`'s MXCSR, or a fresh thread's where its runner gave no
/// floating-point state. (0 with one is the program's own: every SSE
/// exception unmasked, `_controlfp(0, _MCW_EM)`.)
pub fn mxcsr_of(full: &FullRegisters) -> u32 {
    if full.mxcsr == 0 && !full.has_x87() { 0x1F80 } else { full.mxcsr }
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

/// `full`'s FloatSave and ExtendedRegisters into a 32-bit CONTEXT `bytes`
/// (`0x2CC` bytes).
pub fn put_fp(bytes: &mut [u8], full: &FullRegisters) {
    let image = x87_of(full);
    bytes[FLOATSAVE..FLOATSAVE + 112].copy_from_slice(&float_save(&image));
    let extended = &mut bytes[EXTENDED..EXTENDED + 512];
    extended[..160].copy_from_slice(&image);
    let mxcsr = mxcsr_of(full);
    extended[24..28].copy_from_slice(&mxcsr.to_le_bytes());
    extended[28..32].copy_from_slice(&MXCSR_MASK.to_le_bytes());
    for (i, xmm) in full.xmm.iter().take(8).enumerate() {
        extended[160 + 16 * i..176 + 16 * i].copy_from_slice(xmm);
    }
}

/// A 32-bit exception's CONTEXT (`0x2CC` bytes, `CONTEXT_EXCEPTION`) from
/// `full` and code/stack selectors `cs` and `ss`.
pub fn encode_exception(full: &FullRegisters, cs: u16, ss: u16) -> Vec<u8> {
    let mut bytes = vec![0u8; CONTEXT_SIZE as usize];
    put_fp(&mut bytes, full);
    let mut put = |offset: u32, value: u32| bytes[offset as usize..offset as usize + 4].copy_from_slice(&value.to_le_bytes());
    put(0, CONTEXT_EXCEPTION);
    for (offset, selector) in [
        (0x8C, crate::abi32::DATA_SELECTOR),
        (0x90, crate::abi32::FS_SELECTOR),
        (0x94, crate::abi32::DATA_SELECTOR),
        (0x98, crate::abi32::DATA_SELECTOR),
        (0xBC, cs),
        (0xC8, ss),
    ] {
        put(offset, u32::from(selector));
    }
    for (offset, value) in [
        (eh::CTX_EDI, full.gpr[7] as u32),
        (eh::CTX_ESI, full.gpr[6] as u32),
        (eh::CTX_EBX, full.gpr[3] as u32),
        (eh::CTX_EDX, full.gpr[2] as u32),
        (eh::CTX_ECX, full.gpr[1] as u32),
        (eh::CTX_EAX, full.gpr[0] as u32),
        (eh::CTX_EBP, full.gpr[5] as u32),
        (eh::CTX_EIP, full.rip as u32),
        (eh::CTX_EFLAGS, full.eflags as u32),
        (eh::CTX_ESP, full.gpr[4] as u32),
    ] {
        put(offset, value);
    }
    bytes
}

/// Put `bytes`'s `ExtendedRegisters` (`0x20`) and `FloatSave` (`0x08`,
/// winning over `ExtendedRegisters`'s x87 when both are set, `ctx1108.c`)
/// back into `full` as a 32-bit thread resumes from a CONTEXT.
pub fn apply_fp_to_full(full: &mut FullRegisters, bytes: &[u8], flags: u32) {
    let floating = flags & 0x08 != 0
        && bytes.get(FLOATSAVE..FLOATSAVE + 112).is_some_and(|save| save.iter().any(|&b| b != 0));
    let extended = flags & 0x20 != 0
        && bytes.get(EXTENDED..EXTENDED + 512).is_some_and(|area| area.iter().any(|&b| b != 0));
    if !floating && !extended {
        return;
    }
    let mut image = x87_of(full);
    if extended {
        let area = &bytes[EXTENDED..EXTENDED + 512];
        image.copy_from_slice(&area[..160]);
        image[24..32].fill(0);
        full.mxcsr = u32::from_le_bytes(area[24..28].try_into().unwrap()) & 0xFFFF;
        for (i, xmm) in full.xmm.iter_mut().take(8).enumerate() {
            xmm.copy_from_slice(&area[160 + 16 * i..176 + 16 * i]);
        }
    }
    if floating {
        apply_float_save(&mut image, &bytes[FLOATSAVE..FLOATSAVE + 112]);
    }
    full.set_x87_image(&image);
}

#[cfg(test)]
#[path = "context32_tests.rs"]
mod tests;
