//! The floating-point control and status functions of an ARM64 program
//! (#2426), as Windows on ARM answered `fp2426.c`
//! (testdata/fp2426-windows-arm64.txt). `fpenv` has an x86 or x64
//! program's.
//!
//! A system call has the calling thread's registers, FPCR and FPSR among
//! them, and gives them back as the call left them, on both kernels. So
//! the functions here read and change those, with no machine code of
//! their own in the program: the rounding set is the rounding the
//! program's next instruction has.
//!
//! What Windows does:
//!
//! - A thread starts with both registers 0, whatever its maker has: the
//!   control word 0x8001F.
//! - The control word: rounding 0x300 (FPCR's RMode, whose values are in
//!   another order), denormals 0x03000000 (FPCR has the one bit FZ: any of
//!   the three sets it, and it reads as 0x01000000) and the masks 0x1F and
//!   0x80000.
//! - The processor measured has no trapped exceptions, as FPCR's enable
//!   bits read 0 there. An exception unmasked is so in that one call's
//!   answer, and masked again in the next. OTW never sets the enable
//!   bits, so it is the same on every processor.
//! - A call that changes nothing in the word leaves FPCR as it is. One that
//!   changes something writes FPCR anew, and what the word has no bit for
//!   (default NaN, the half-precision bits) is then clear.
//! - `fesetround` changes the rounding alone; `fesetenv` the rounding and
//!   FZ, and it and `feholdexcept` turn default NaN off.
//! - FPSR's other bits (the saturation bit, the flags of 32-bit code)
//!   stay, but for the UCRT's `_fpreset`, which clears both registers.
//!   MSVCRT's clears FPCR alone.
//! - fenv.h's block is { control, status } with only the low halves
//!   used: masks 0x3F, rounding 0x300 and FZ 0x400; the exceptions 0x3F.
//!   The functions that take exceptions know the standard's five, not the
//!   denormal one.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::fpenv::{arg_count, from_six, six, DENORMAL, DENORMALS, EXCEPTIONS, ROUNDING, SSE_BITS, X87_BITS};
use super::*;

/// FPCR's rounding mode, flush-to-zero and default-NaN bits.
const RMODE: u32 = 0x00C0_0000;
const FZ: u32 = 0x0100_0000;
const DN: u32 = 0x0200_0000;
/// FZ as the control word says it, and as fenv.h's block does.
const FLUSH: u32 = 0x0100_0000;
const BLOCK_FLUSH: u32 = 0x400;
/// All of FPSR's exception bits.
const RAISED: u32 = 0x9F;

/// The functions' exception bits and FPSR's.
const FLAGS: [(u32, u32); 6] = [(0x10, 0x01), (0x08, 0x02), (0x04, 0x04), (0x02, 0x08), (0x01, 0x10), (DENORMAL, 0x80)];

/// FPSR's exceptions as the functions' words have them.
pub(super) fn raised(fpsr: u32) -> u32 {
    FLAGS.iter().filter(|&&(_, flag)| fpsr & flag != 0).map(|&(bit, _)| bit).sum()
}

/// The functions' exception bits as FPSR has them.
pub(super) fn flags(word: u32) -> u32 {
    FLAGS.iter().filter(|&&(bit, _)| word & bit != 0).map(|&(_, flag)| flag).sum()
}

/// FPCR's rounding as the functions' (1 is up in FPCR and down in the
/// functions' words, 2 the other way about), and back.
fn rounding(fpcr: u32) -> u32 {
    swapped(fpcr >> 22 & 3) << 8
}

fn mode(word: u32) -> u32 {
    swapped(word >> 8 & 3) << 22
}

fn swapped(two: u32) -> u32 {
    two >> 1 | (two & 1) << 1
}

/// FPCR as the control word.
pub(super) fn control_word(fpcr: u32) -> u32 {
    EXCEPTIONS | DENORMAL | rounding(fpcr) | if fpcr & FZ != 0 { FLUSH } else { 0 }
}

/// The control word as FPCR.
pub(super) fn control_register(word: u32) -> u32 {
    mode(word) | if word & DENORMALS != 0 { FZ } else { 0 }
}

/// A thread's two registers.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct Words {
    pub fpcr: u32,
    pub fpsr: u32,
}

impl Words {
    /// `_control87(new, mask)`: the word it answers.
    fn control(&mut self, new: u32, mask: u32) -> u32 {
        let mask = mask & SSE_BITS;
        let before = control_word(self.fpcr);
        let word = before & !mask | new & mask;
        if word != before {
            self.fpcr = control_register(word);
        }
        word & !DENORMALS | if word & DENORMALS != 0 { FLUSH } else { 0 }
    }

    /// fenv.h's block: (control, status).
    fn environment(&self) -> (u32, u32) {
        let control = six(EXCEPTIONS | DENORMAL) | rounding(self.fpcr) | if self.fpcr & FZ != 0 { BLOCK_FLUSH } else { 0 };
        (control, six(raised(self.fpsr)))
    }

    /// The registers set from fenv.h's block (0x800, the other bit of the
    /// denormals', sets FZ too).
    fn set_environment(&mut self, (control, status): (u32, u32)) {
        self.fpcr = self.fpcr & !(RMODE | FZ | DN) | mode(control) | if control & 0xC00 != 0 { FZ } else { 0 };
        self.fpsr = self.fpsr & !RAISED | flags(from_six(status));
    }
}

/// The function `name`, if Windows on ARM has it (not `__control87_2` and
/// `_statusfp2`, a 32-bit x86 runtime's).
pub(super) fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &[u64]) -> Option<ApiOutcome> {
    let count = arg_count(name)?;
    let arg = |i: usize| a.get(i).copied().unwrap_or(0);
    let mut registers = memory.full_registers()?;
    let before = Words { fpcr: registers.fpcr, fpsr: registers.fpsr };
    let mut words = before;
    let mut refused = false;
    let (new, mask) = (arg(0) as u32, arg(1) as u32);
    let store = |memory: &mut dyn GuestMemory, (control, status): (u32, u32)| {
        let _ = memory.write_u32_at(arg(0), control);
        let _ = memory.write_u32_at(arg(0) + 4, status);
    };
    let value: u32 = match name {
        "_controlfp" | "_set_controlfp" => words.control(new, mask & !DENORMAL),
        "_control87" => words.control(new, mask),
        // (&current, new, mask), a new bit that is no runtime's refused.
        "_controlfp_s" => {
            let (new, mask) = (arg(1) as u32, arg(2) as u32);
            refused = new & mask & !(X87_BITS | SSE_BITS) != 0;
            let word = if refused { control_word(words.fpcr) } else { words.control(new, mask & !DENORMAL) };
            if arg(0) != 0 {
                let _ = memory.write_u32_at(arg(0), word);
            }
            if refused { EINVAL } else { 0 }
        }
        "_statusfp" => raised(words.fpsr),
        "_clearfp" => {
            words.fpsr &= !RAISED;
            raised(before.fpsr)
        }
        "_fpreset" => {
            // (MSVCRT's leaves what was raised.)
            words = Words { fpcr: 0, fpsr: if invalid::is_msvcrt(ctx, memory) { words.fpsr } else { 0 } };
            0
        }
        "fegetround" => rounding(words.fpcr),
        "fesetround" => {
            let refused = new & !ROUNDING != 0;
            if !refused {
                words.fpcr = words.fpcr & !RMODE | mode(new);
            }
            u32::from(refused)
        }
        "fegetenv" => {
            store(memory, words.environment());
            0
        }
        // 1 when the block is not what `fegetenv` then gives.
        "fesetenv" => {
            let given = (memory.read_u32_at(arg(0)).unwrap_or(0), memory.read_u32_at(arg(0) + 4).unwrap_or(0));
            words.set_environment(given);
            u32::from(words.environment() != given)
        }
        "feholdexcept" => {
            store(memory, words.environment());
            words.fpcr &= !DN;
            words.fpsr &= !RAISED;
            0
        }
        "feclearexcept" => {
            words.fpsr &= !flags(new & EXCEPTIONS);
            0
        }
        "fetestexcept" => raised(words.fpsr) & new & EXCEPTIONS,
        // (&flags, which)
        "fegetexceptflag" => {
            let _ = memory.write_u32_at(arg(0), raised(words.fpsr) & mask & EXCEPTIONS);
            0
        }
        "fesetexceptflag" => {
            let which = mask & EXCEPTIONS;
            let given = memory.read_u32_at(arg(0)).unwrap_or(0);
            words.fpsr = words.fpsr & !flags(which) | flags(given & which);
            0
        }
        _ => return None,
    };
    if words != before {
        (registers.fpcr, registers.fpsr) = (words.fpcr, words.fpsr);
        memory.set_full_registers(&registers);
    }
    // (Last: it may call the program's handler.)
    if refused {
        invalid::parameter(ctx, memory, EINVAL);
    }
    Some(ApiOutcome::wide(u64::from(value), count))
}
