//! The code of an import thunk: what a program finds at the address of a
//! function OTW has (#2530).
//!
//! On Windows that is a function, and programs and hook libraries detour
//! it: they decode whole instructions from its start until there is room
//! for a jump, copy those elsewhere with a jump back behind them, and
//! write a jump to their own function over them. So a thunk begins with a
//! prologue, whole instructions that do nothing, mean the same wherever
//! they are run and that every such library decodes, and has its system
//! call after it:
//!
//! | | prologue | then |
//! |---|---|---|
//! | x86 | `mov edi, edi` three times, 6 bytes: a `jmp rel32` is 5 | `int 0x80; ret` |
//! | x64 | three long `nop`s, 16 bytes: `jmp [rip]` with its address is 14, `mov r11, address; jmp r11` 13 | `int 0x80; ret` |
//! | ARM64 | four `nop`s, 16 bytes: `ldr x16, #8; br x16` with its address | `svc #0; ret` |
//!
//! `int3`s fill the rest of its [`THUNK_STRIDE`] bytes, as between a
//! compiler's functions: room for the jump of a library that writes it
//! above the function, and no neighbour's code in reach of a detour.
//!
//! Once it is detoured, a call goes through the copy of the prologue and
//! back to the system call: the kernel knows the import by the address of
//! its system call instruction ([`Width::thunk_of`]), and a call it makes
//! again starts there too, not at the detour.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::iat::THUNK_STRIDE;

/// The code a process's thunks are written in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Width {
    X86,
    X64,
    Arm64,
}

/// `mov edi, edi` three times. (Mozilla's x86 patcher decodes `mov`s and
/// no `nop` or `lea`; older libraries know this one as the hot-patch
/// prologue.)
const PROLOGUE_X86: [u8; 6] = [0x8B, 0xFF, 0x8B, 0xFF, 0x8B, 0xFF];
/// `nop dword [rax + rax + 0]` twice, `nop word [rax + rax + 0]`. (The one
/// long form Mozilla's x64 patcher decodes, #2522.)
const PROLOGUE_X64: [u8; 16] = [0x0F, 0x1F, 0x44, 0, 0, 0x0F, 0x1F, 0x44, 0, 0, 0x66, 0x0F, 0x1F, 0x44, 0, 0];
/// `nop` four times.
const PROLOGUE_ARM64: [u8; 16] = [0x1F, 0x20, 0x03, 0xD5, 0x1F, 0x20, 0x03, 0xD5, 0x1F, 0x20, 0x03, 0xD5, 0x1F, 0x20, 0x03, 0xD5];

/// `int 0x80; ret`.
const CALL_X86: [u8; 3] = [0xCD, crate::abi32::SYSTEM_CALL, 0xC3];
/// `svc #0; ret`.
const CALL_ARM64: [u8; 8] = [0x01, 0x00, 0x00, 0xD4, 0xC0, 0x03, 0x5F, 0xD6];

const PAGE: usize = 0x1000;

impl Width {
    /// A process's: `arm64` before `x64` (an ARM64 process is a 64-bit one).
    pub fn of(x64: bool, arm64: bool) -> Self {
        match (arm64, x64) {
            (true, _) => Self::Arm64,
            (false, true) => Self::X64,
            (false, false) => Self::X86,
        }
    }

    /// The instructions a system function begins with, for a detour to copy.
    pub fn prologue(self) -> &'static [u8] {
        match self {
            Self::X86 => &PROLOGUE_X86,
            Self::X64 => &PROLOGUE_X64,
            Self::Arm64 => &PROLOGUE_ARM64,
        }
    }

    /// Where a thunk has its system call instruction.
    pub fn call(self) -> u32 {
        self.prologue().len() as u32
    }

    /// One thunk.
    pub fn thunk(self) -> [u8; THUNK_STRIDE as usize] {
        let mut code = [0xCC; THUNK_STRIDE as usize];
        let prologue = self.prologue();
        let call: &[u8] = if self == Self::Arm64 { &CALL_ARM64 } else { &CALL_X86 };
        code[..prologue.len()].copy_from_slice(prologue);
        code[prologue.len()..prologue.len() + call.len()].copy_from_slice(call);
        if self == Self::Arm64 {
            // brk #0xF000, whole instructions there.
            for word in code[prologue.len() + call.len()..].chunks_exact_mut(4) {
                word.copy_from_slice(&0xD43E_0000u32.to_le_bytes());
            }
        }
        code
    }

    /// A page of thunks: every page of a process's thunks is this one.
    pub fn page(self) -> Vec<u8> {
        self.thunk().repeat(PAGE / THUNK_STRIDE as usize)
    }

    /// The thunk whose system call instruction is at `at`.
    pub fn thunk_of(self, at: u64) -> u64 {
        at.wrapping_sub(u64::from(self.call()))
    }

    /// The system call instruction of the thunk at `thunk`: where a
    /// `syscall` goes, which is no call of the function a detour is to see.
    pub fn call_of(self, thunk: u64) -> u64 {
        thunk + u64::from(self.call())
    }
}

/// The bytes a process with `count` imports has thunks for, whole pages.
pub fn region_size(count: usize) -> u64 {
    (count as u64 * u64::from(THUNK_STRIDE)).next_multiple_of(PAGE as u64)
}

#[cfg(any(test, feature = "testing"))]
#[path = "thunk_testing.rs"]
pub mod testing;

#[cfg(test)]
#[path = "thunk_tests.rs"]
mod tests;
