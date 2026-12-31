//! The floating-point control and status functions (#2385): `_controlfp`,
//! `_control87`, `_controlfp_s`, `__control87_2`, `_statusfp`,
//! `_statusfp2`, `_clearfp`, `_fpreset` and fenv.h's `fegetround`,
//! `fesetround`, `fegetenv`, `fesetenv`, `feholdexcept`, `feclearexcept`,
//! `fetestexcept`, `fegetexceptflag` and `fesetexceptflag`, as Windows
//! answered `fp2385.c` (testdata/fp2385-windows-x64.txt and -x86).
//!
//! They read and change the processor's own state: the x87 control and
//! status words and MXCSR of the thread that calls. The import of each is
//! machine code in the program ([`STUB_X64`], [`STUB_X86`]) that stores
//! the x87 environment (`fnstenv`) and MXCSR on its stack, calls the
//! function here with the block's address after its own arguments, and
//! loads both back (`fldenv`, `ldmxcsr`) as the function left them. So
//! the rounding a program sets is the rounding its own arithmetic has,
//! on every processor OTW runs programs on (the runner's, the bare-metal
//! kernel's and the x86 interpreter of the ARM64 kernel), and it is the
//! thread's, kept as its other registers are. A call that does not come
//! through that code keeps the words here, a thread's own. An ARM64
//! program's functions are `fpenv_arm64`'s: they set its FPCR and FPSR.
//!
//! What Windows does:
//!
//! - A thread starts with the x87 control word 0x027F and MXCSR 0x1F80,
//!   whatever the thread that made it has.
//! - A 64-bit program's functions read and change MXCSR alone (the x87
//!   words stay); a 32-bit program's both, and `_controlfp(0, 0)` says
//!   with 0x80000000 that the two differ in the masks or the rounding.
//! - The control word: the exception masks 0x1F and 0x80000 (denormal,
//!   which `_controlfp` and `_controlfp_s` never change), the rounding
//!   0x300, and denormals 0x03000000 (MXCSR's FZ and DAZ); a 32-bit
//!   program's x87 has the precision 0x30000 and the infinity bit
//!   0x40000 too. Other bits of the mask are not looked at, but
//!   `_controlfp_s` refuses a new bit outside all of these (EINVAL).
//! - fenv.h's block is { control, status }: the low 16 bits the two
//!   units' words merged, the third byte the x87's masks and rounding
//!   and the fourth MXCSR's; `fesetenv` sets each unit from its byte and
//!   answers 1 when the block is not what `fegetenv` would then give.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::kernel::syscall::Native;

/// The exception masks (and status flags) of the functions' words.
pub(super) const EXCEPTIONS: u32 = 0x1F;
pub(super) const DENORMAL: u32 = 0x8_0000;
pub(super) const ROUNDING: u32 = 0x300;
const PRECISION: u32 = 0x3_0000;
const INFINITY: u32 = 0x4_0000;
pub(super) const DENORMALS: u32 = 0x0300_0000;
/// What of a control word is the x87's, and what is MXCSR's.
pub(super) const X87_BITS: u32 = EXCEPTIONS | DENORMAL | ROUNDING | PRECISION | INFINITY;
pub(super) const SSE_BITS: u32 = EXCEPTIONS | DENORMAL | ROUNDING | DENORMALS;
/// The x87 and MXCSR words differ in what both have.
const AMBIGUOUS: u32 = 0x8000_0000;

/// What marks the block the machine code made.
pub(super) const MARK: u32 = 0x4F54_5746;
/// The block: the x87 environment (`fnstenv`: control, status and tag
/// words at 0, 4 and 8), MXCSR at 0x1C and [`MARK`] at 0x20.
pub(super) const BLOCK_MXCSR: u64 = 0x1C;
pub(super) const BLOCK_MARK: u64 = 0x20;

/// A thread's floating-point control and status.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Words {
    /// The x87 control, status and tag words.
    pub control: u16,
    pub status: u16,
    pub tags: u16,
    pub mxcsr: u32,
}

impl Default for Words {
    /// As a Windows thread starts.
    fn default() -> Self {
        Words { control: 0x027F, status: 0, tags: 0xFFFF, mxcsr: 0x1F80 }
    }
}

/// The functions here.
pub(crate) fn is(name: &str) -> bool {
    matches!(
        name,
        "_controlfp" | "_control87" | "_controlfp_s" | "__control87_2" | "_statusfp" | "_statusfp2" | "_clearfp" | "_fpreset"
            | "fegetround" | "fesetround" | "fegetenv" | "fesetenv" | "feholdexcept" | "feclearexcept" | "fetestexcept"
            | "fegetexceptflag" | "fesetexceptflag" | "_set_controlfp"
    )
}

/// Each takes its own arguments in the first four places and the block
/// of the machine code in the fifth.
pub(super) fn arg_count(name: &str) -> Option<usize> {
    is(name).then_some(5)
}

/// The machine code a 64-bit program's import of one of the functions is:
/// the x87 environment and MXCSR stored in its frame, the function called
/// with the block as its fifth argument, both loaded back. Its frame is
/// described (UNWIND_INFO at 0x34, RUNTIME_FUNCTION at 0x3C).
pub(crate) static STUB_X64: [u8; 0x4D] = [
    0x48, 0x83, 0xEC, 0x58, // 0x00: sub rsp, 0x58
    0xD9, 0x74, 0x24, 0x30, // fnstenv [rsp+0x30]
    0x0F, 0xAE, 0x5C, 0x24, 0x4C, // stmxcsr [rsp+0x4C]
    0xC7, 0x44, 0x24, 0x50, 0x46, 0x57, 0x54, 0x4F, // mov dword [rsp+0x50], MARK
    0x48, 0x8D, 0x44, 0x24, 0x30, // lea rax, [rsp+0x30]
    0x48, 0x89, 0x44, 0x24, 0x20, // mov [rsp+0x20], rax
    0xE8, 0x24, 0x00, 0x00, 0x00, // 0x1F: call the system call (the jmp at 0x48)
    0xD9, 0x64, 0x24, 0x30, // 0x24: fldenv [rsp+0x30]
    0x0F, 0xAE, 0x54, 0x24, 0x4C, // ldmxcsr [rsp+0x4C]
    0x48, 0x83, 0xC4, 0x58, // add rsp, 0x58
    0xC3, // 0x31: ret
    0xCC, 0xCC, // (to 4)
    // 0x34 UNWIND_INFO: version 1, a prologue of 4 bytes, one code.
    0x01, 0x04, 0x01, 0x00,
    0x04, 0xA2, // sub rsp, 0x58: UWOP_ALLOC_SMALL (0x58 / 8 - 1 = 10)
    0x00, 0x00,
    // 0x3C RUNTIME_FUNCTION: the code to past its ret, its UNWIND_INFO.
    0x00, 0x00, 0x00, 0x00, 0x32, 0x00, 0x00, 0x00, 0x34, 0x00, 0x00, 0x00,
    0xE9, 0x00, 0x00, 0x00, 0x00, // 0x48: jmp the system call
];

/// Where [`STUB_X64`]'s RUNTIME_FUNCTION is.
pub(crate) const STUB_X64_TABLE: u32 = 0x3C;

/// [`STUB_X64`] for a 32-bit program: the caller's first four stack slots
/// copied (more than any of the functions takes), then the block.
pub(crate) static STUB_X86: [u8; 0x3F] = [
    0x83, 0xEC, 0x24, // 0x00: sub esp, 0x24
    0xD9, 0x34, 0x24, // fnstenv [esp]
    0x0F, 0xAE, 0x5C, 0x24, 0x1C, // stmxcsr [esp+0x1C]
    0xC7, 0x44, 0x24, 0x20, 0x46, 0x57, 0x54, 0x4F, // mov dword [esp+0x20], MARK
    0x89, 0xE0, // mov eax, esp
    0x50, // push eax
    0xFF, 0x74, 0x24, 0x38, // push dword [esp+0x38]   (four times: slots 4..1)
    0xFF, 0x74, 0x24, 0x38,
    0xFF, 0x74, 0x24, 0x38,
    0xFF, 0x74, 0x24, 0x38,
    0xE8, 0x0F, 0x00, 0x00, 0x00, // 0x26: call the system call (the jmp at 0x3A)
    0x83, 0xC4, 0x14, // 0x2B: add esp, 0x14
    0xD9, 0x24, 0x24, // fldenv [esp]
    0x0F, 0xAE, 0x54, 0x24, 0x1C, // ldmxcsr [esp+0x1C]
    0x83, 0xC4, 0x24, // add esp, 0x24
    0xC3, // ret
    0xE9, 0x00, 0x00, 0x00, 0x00, // 0x3A: jmp the system call
];

/// The machine code a 32-bit program's import of `name` runs as.
pub(crate) fn native_x86(name: &str) -> Option<Native> {
    is(name).then_some(Native { code: &STUB_X86, slow: true })
}

/// The six exception bits as the processor has them (invalid, denormal,
/// division by zero, overflow, underflow, inexact from bit 0) as the
/// functions' words have them.
fn from_hardware(bits: u32) -> u32 {
    [0x10, DENORMAL, 0x08, 0x04, 0x02, 0x01].iter().enumerate().filter(|&(i, _)| bits & 1 << i != 0).map(|(_, &bit)| bit).sum()
}

fn to_hardware(word: u32) -> u32 {
    [0x10, DENORMAL, 0x08, 0x04, 0x02, 0x01].iter().enumerate().filter(|&(_, &bit)| word & bit != 0).map(|(i, _)| 1 << i).sum()
}

/// The x87 control word as the functions' word.
fn x87_word(control: u16) -> u32 {
    let control = u32::from(control);
    let precision = match control >> 8 & 3 {
        0 => 0x2_0000,
        2 => 0x1_0000,
        _ => 0,
    };
    from_hardware(control & 0x3F) | (control >> 10 & 3) << 8 | precision | if control & 0x1000 != 0 { INFINITY } else { 0 }
}

/// The x87 control word set from the functions' word.
fn set_x87(control: u16, word: u32) -> u16 {
    let precision = match word & PRECISION {
        0 => 0x300,
        0x1_0000 => 0x200,
        _ => 0,
    };
    let infinity = if word & INFINITY != 0 { 0x1000 } else { 0 };
    (u32::from(control) & !0x1F3F | to_hardware(word) | (word & ROUNDING) << 2 | precision | infinity) as u16
}

/// MXCSR's control bits as the functions' word.
fn sse_word(mxcsr: u32) -> u32 {
    let denormals = match (mxcsr & 0x8000 != 0, mxcsr & 0x40 != 0) {
        (true, true) => 0x0100_0000,
        (false, true) => 0x0200_0000,
        (true, false) => 0x0300_0000,
        (false, false) => 0,
    };
    from_hardware(mxcsr >> 7 & 0x3F) | (mxcsr >> 13 & 3) << 8 | denormals
}

/// MXCSR with its control bits set from the functions' word.
fn set_sse(mxcsr: u32, word: u32) -> u32 {
    let denormals = match word & DENORMALS {
        0x0100_0000 => 0x8040,
        0x0200_0000 => 0x0040,
        0x0300_0000 => 0x8000,
        _ => 0,
    };
    mxcsr & 0x3F | to_hardware(word) << 7 | (word & ROUNDING) << 5 | denormals
}

/// What `_controlfp(0, 0)` answers for the two units' words.
fn merged(x87: u32, sse: u32) -> u32 {
    x87 | sse | if (x87 ^ sse) & (EXCEPTIONS | DENORMAL | ROUNDING) != 0 { AMBIGUOUS } else { 0 }
}

impl Words {
    /// The control word `_controlfp(0, 0)` answers.
    fn word(&self, wide: bool) -> u32 {
        if wide { sse_word(self.mxcsr) } else { merged(x87_word(self.control), sse_word(self.mxcsr)) }
    }

    /// `new`'s bits of `mask` set in the units asked for; the word after.
    fn change(&mut self, new: u32, mask: u32, x87: bool, sse: bool) -> (u32, u32) {
        if x87 {
            let mask = mask & X87_BITS;
            self.control = set_x87(self.control, x87_word(self.control) & !mask | new & mask);
        }
        if sse {
            let mask = mask & SSE_BITS;
            self.mxcsr = set_sse(self.mxcsr, sse_word(self.mxcsr) & !mask | new & mask);
        }
        (x87_word(self.control), sse_word(self.mxcsr))
    }

    /// `_control87(new, mask)`.
    fn control(&mut self, new: u32, mask: u32, wide: bool) -> u32 {
        self.change(new, mask, !wide, true);
        self.word(wide)
    }

    /// The exceptions raised, of the x87 and of MXCSR.
    fn raised(&self, wide: bool) -> (u32, u32) {
        (if wide { 0 } else { from_hardware(u32::from(self.status) & 0x3F) }, from_hardware(self.mxcsr & 0x3F))
    }

    /// The exceptions of `which` (the functions' bits) no longer raised.
    fn clear(&mut self, which: u32, wide: bool) {
        let bits = to_hardware(which);
        self.mxcsr &= !bits;
        if !wide {
            self.status &= !(bits as u16);
            if self.status & 0x3F == 0 {
                // (The summary and busy bits with the last of them.)
                self.status &= !0x8080;
            }
        }
    }

    /// fenv.h's block: (control, status).
    fn environment(&self, wide: bool) -> (u32, u32) {
        let (x87, sse) = (if wide { 0 } else { x87_word(self.control) }, sse_word(self.mxcsr));
        let both = x87 | sse;
        let low = six(both) | both & ROUNDING | (both & DENORMALS) >> 14 | (both & (PRECISION | INFINITY)) >> 4;
        let control = low | if wide { 0 } else { packed(x87) << 16 } | packed(sse) << 24;
        let (raised_x87, raised_sse) = self.raised(wide);
        (control, six(raised_x87 | raised_sse) | six(raised_x87) << 16 | six(raised_sse) << 24)
    }

    /// The units set from fenv.h's block.
    fn set_environment(&mut self, control: u32, status: u32, wide: bool) {
        let sse = unpacked(control >> 24) | (control & 0xC00) << 14;
        self.mxcsr = set_sse(0, sse) | to_hardware(from_six(status >> 24));
        if !wide {
            let x87 = unpacked(control >> 16) | (control & 0x7000) << 4;
            self.control = set_x87(self.control, x87);
            self.status = self.status & !0x80BF | to_hardware(from_six(status >> 16)) as u16;
        }
    }
}

/// The functions' exception bits in six: the denormal one at 0x20.
pub(super) fn six(word: u32) -> u32 {
    word & EXCEPTIONS | if word & DENORMAL != 0 { 0x20 } else { 0 }
}

pub(super) fn from_six(bits: u32) -> u32 {
    bits & EXCEPTIONS | if bits & 0x20 != 0 { DENORMAL } else { 0 }
}

/// A unit's byte of fenv.h's control: its masks and its rounding.
fn packed(word: u32) -> u32 {
    six(word) | (word & ROUNDING) >> 2
}

fn unpacked(byte: u32) -> u32 {
    from_six(byte) | (byte & 0xC0) << 2
}

/// Exception bits in each place fenv.h's status has them: merged, the
/// x87's and MXCSR's.
fn spread(bits: u32) -> u32 {
    (bits & 0x3F) * 0x0101_0001
}

/// The block of the machine code a call came through, if it did.
fn block(memory: &mut dyn GuestMemory, a: &[u64]) -> Option<(u64, Words)> {
    let at = a.get(4).copied().filter(|&at| at != 0)?;
    if memory.read_u32_at(at + BLOCK_MARK)? != MARK {
        return None;
    }
    let word = |memory: &mut dyn GuestMemory, offset: u64| memory.read_u16_at(at + offset);
    let words = Words { control: word(memory, 0)?, status: word(memory, 4)?, tags: word(memory, 8)?, mxcsr: memory.read_u32_at(at + BLOCK_MXCSR)? };
    Some((at, words))
}

/// The UCRT's functions.
pub(super) fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &[u64]) -> Option<ApiOutcome> {
    call_of(ctx, memory, name, a, false)
}

/// MSVCRT.DLL's: a 32-bit program's `_clearfp` answers the x87's
/// exceptions alone.
pub(crate) fn msvcrt_call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &[u64]) -> Option<ApiOutcome> {
    call_of(ctx, memory, name, a, true)
}

fn call_of(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &[u64], msvcrt: bool) -> Option<ApiOutcome> {
    let count = arg_count(name)?;
    if memory.is_arm64() {
        // The thread's own FPCR and FPSR (#2426).
        if let Some(outcome) = super::fpenv_arm64::call(ctx, memory, name, a) {
            return Some(outcome);
        }
    }
    let arg = |i: usize| a.get(i).copied().unwrap_or(0);
    let wide = memory.ptr_size() == 8;
    let thread = memory.current_thread();
    let from = block(memory, a);
    let before = match from {
        Some((_, words)) => words,
        None => state(ctx, |s| s.fp_words.get(&thread).copied().unwrap_or_default()),
    };
    let mut words = before;
    let (new, mask) = (arg(0) as u32, arg(1) as u32);
    let value: u32 = match name {
        // (`_set_controlfp` is `_controlfp` with no answer, #2256.)
        "_controlfp" | "_set_controlfp" => words.control(new, mask & !DENORMAL, wide),
        "_control87" => words.control(new, mask, wide),
        // (&current, new, mask): a new bit that is none of the word's is
        // refused, the word written all the same.
        "_controlfp_s" => {
            let (new, mask) = (arg(1) as u32, arg(2) as u32);
            let refused = new & mask & !(X87_BITS | SSE_BITS) != 0;
            let word = if refused { words.word(wide) } else { words.control(new, mask & !DENORMAL, wide) };
            if arg(0) != 0 {
                let _ = memory.write_u32_at(arg(0), word);
            }
            if refused {
                invalid::parameter(ctx, memory, EINVAL);
                EINVAL
            } else {
                0
            }
        }
        // (new, mask, &x87 word, &SSE word): each unit whose word is asked for.
        "__control87_2" => {
            let (x87, sse) = words.change(new, mask, arg(2) != 0, arg(3) != 0);
            if arg(2) != 0 {
                let _ = memory.write_u32_at(arg(2), x87);
            }
            if arg(3) != 0 {
                let _ = memory.write_u32_at(arg(3), sse);
            }
            1
        }
        "_statusfp" => {
            let (x87, sse) = words.raised(wide);
            x87 | sse
        }
        "_statusfp2" => {
            let (x87, sse) = words.raised(false);
            if arg(0) != 0 {
                let _ = memory.write_u32_at(arg(0), x87);
            }
            if arg(1) != 0 {
                let _ = memory.write_u32_at(arg(1), sse);
            }
            0
        }
        "_clearfp" => {
            let (x87, sse) = words.raised(wide);
            words.clear(EXCEPTIONS | DENORMAL, wide);
            if msvcrt && !wide { x87 } else { x87 | sse }
        }
        "_fpreset" => {
            words.mxcsr = 0x1F80;
            if !wide {
                (words.control, words.status, words.tags) = (0x027F, 0, 0xFFFF);
            }
            0
        }
        // -1 when a 32-bit program's two units round differently.
        "fegetround" => {
            let (x87, sse) = (x87_word(words.control) & ROUNDING, sse_word(words.mxcsr) & ROUNDING);
            if wide || x87 == sse { sse } else { u32::MAX }
        }
        "fesetround" => {
            if new & !ROUNDING != 0 {
                1
            } else {
                words.change(new, ROUNDING, !wide, true);
                0
            }
        }
        "fegetenv" => {
            let (control, status) = words.environment(wide);
            let _ = memory.write_u32_at(arg(0), control);
            let _ = memory.write_u32_at(arg(0) + 4, status);
            0
        }
        // 1 when the block is not one `fegetenv` gives for what it set.
        "fesetenv" => {
            let given = (memory.read_u32_at(arg(0)).unwrap_or(0), memory.read_u32_at(arg(0) + 4).unwrap_or(0));
            words.set_environment(given.0, given.1, wide);
            u32::from(words.environment(wide) != given)
        }
        // The state saved; then, when every exception of the standard is
        // masked, none raised any more. With one unmasked: 1, nothing done.
        "feholdexcept" => {
            let (control, status) = words.environment(wide);
            let _ = memory.write_u32_at(arg(0), control);
            let _ = memory.write_u32_at(arg(0) + 4, status);
            if control & EXCEPTIONS != EXCEPTIONS {
                1
            } else {
                words.clear(EXCEPTIONS | DENORMAL, wide);
                0
            }
        }
        "feclearexcept" => {
            words.clear(from_six(new), wide);
            0
        }
        "fetestexcept" => {
            let (x87, sse) = words.raised(wide);
            six(x87 | sse) & new
        }
        // (&flags, which): as the status of fenv.h's block.
        "fegetexceptflag" => {
            let _ = memory.write_u32_at(arg(0), words.environment(wide).1 & spread(mask));
            0
        }
        // Each unit's from its byte; 1 when they are not then as given.
        "fesetexceptflag" => {
            let given = memory.read_u32_at(arg(0)).unwrap_or(0) & spread(mask);
            let which = from_six(mask);
            let (x87, sse) = (to_hardware(from_six(given >> 16)), to_hardware(from_six(given >> 24)));
            words.mxcsr = words.mxcsr & !to_hardware(which) | sse;
            if !wide {
                words.status = words.status & !(to_hardware(which) as u16) | x87 as u16;
            }
            u32::from(words.environment(wide).1 & spread(mask) != given)
        }
        _ => return None,
    };
    match from {
        Some((at, _)) if words != before => {
            let _ = memory.write_bytes_at(at, &words.control.to_le_bytes());
            let _ = memory.write_bytes_at(at + 4, &words.status.to_le_bytes());
            let _ = memory.write_bytes_at(at + 8, &words.tags.to_le_bytes());
            let _ = memory.write_u32_at(at + BLOCK_MXCSR, words.mxcsr);
        }
        Some(_) => {}
        None => state(ctx, |s| {
            s.fp_words.insert(thread, words);
        }),
    }
    Some(ApiOutcome::wide(u64::from(value), count))
}
