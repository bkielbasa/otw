//! What a hook library does to a function, for the tests: whole
//! instructions read from its start until there is room for a jump, those
//! copied to a trampoline with a jump back behind them, the jump to the
//! hook written over them. Written from the instruction encoding in the
//! Intel 64 and IA-32 manual's volume 2 (chapter 2 and appendix A) and the
//! A64 encoding in the Arm Architecture Reference Manual.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::Width;

/// The bytes after the opcode that a ModRM byte says: itself, a SIB byte,
/// a displacement. None: an address relative to the instruction (x64).
fn modrm(code: &[u8], x64: bool) -> Option<usize> {
    let byte = *code.first()?;
    let (mode, rm) = (byte >> 6, byte & 7);
    if mode == 3 {
        return Some(1);
    }
    let sib = usize::from(rm == 4);
    let displacement = match mode {
        0 if rm == 5 => {
            if x64 {
                return None;
            }
            4
        }
        0 if sib == 1 && code.get(1)? & 7 == 5 => 4,
        0 => 0,
        1 => 1,
        _ => 4,
    };
    Some(1 + sib + displacement)
}

/// The length of the x86 instruction `code` begins with, if it does the
/// same wherever it is run and goes on to the next one: None for a jump, a
/// call, a return, an `int3` and all that this does not know.
pub fn length_x86(code: &[u8], x64: bool) -> Option<usize> {
    let small = usize::from(code.first() == Some(&0x66));
    let rex = usize::from(x64 && code.get(small)? & 0xF0 == 0x40);
    let wide = rex == 1 && code[small] & 8 != 0;
    let immediate = if wide { 8 } else { 4 - 2 * small };
    let start = small + rex;
    let rest = &code[start..];
    let operand = |skip: usize| modrm(&rest[skip..], x64);
    let length = match *rest.first()? {
        0x90 | 0x50..=0x5F => 1,
        0x6A => 2,
        0x68 => 5 - 2 * small,
        // mov r, imm
        0xB8..=0xBF => 1 + immediate,
        // add, or, and, sub, xor, cmp, test, mov, lea with a ModRM operand
        0x01 | 0x03 | 0x09 | 0x0B | 0x21 | 0x23 | 0x29 | 0x2B | 0x31 | 0x33 | 0x39 | 0x3B | 0x85 | 0x89 | 0x8B | 0x8D => 1 + operand(1)?,
        0x83 => 2 + operand(1)?,
        0x81 | 0xC7 => 1 + operand(1)? + 4 - 2 * small,
        // int n: the system call.
        0xCD => 2,
        0x0F => match *rest.get(1)? {
            0x05 => 2,
            // The long nop.
            0x1F => 2 + operand(2)?,
            _ => return None,
        },
        _ => return None,
    };
    Some(start + length)
}

/// The same of an A64 instruction: not a branch, nor one that names an
/// address by its distance.
pub fn length_arm64(code: &[u8]) -> Option<usize> {
    let word = u32::from_le_bytes(code.get(..4)?.try_into().ok()?);
    let branch = word >> 26 & 0x1F == 0b00101 || word >> 26 & 0x1F == 0b01101 || word >> 25 == 0b1101011 || word >> 24 == 0x54;
    let relative = word >> 24 & 0x1F == 0b10000 || word >> 24 & 0x3B == 0b011000;
    let breakpoint = word >> 21 == 0b1101_0100_001;
    (!branch && !relative && !breakpoint).then_some(4)
}

fn length(width: Width, code: &[u8]) -> Option<usize> {
    match width {
        Width::X86 => length_x86(code, false),
        Width::X64 => length_x86(code, true),
        Width::Arm64 => length_arm64(code),
    }
}

/// The whole instructions at the start of `code` with room for `room`
/// bytes; None: there is no such room.
pub fn room(width: Width, code: &[u8], room: usize) -> Option<usize> {
    let mut taken = 0;
    while taken < room {
        taken += length(width, &code[taken..])?;
    }
    (taken <= code.len()).then_some(taken)
}

/// A jump at `from` to `to`, wherever that is: `jmp rel32` in a 32-bit
/// process, `jmp [rip+0]` with the address in a 64-bit one, `ldr x16, #8;
/// br x16` with it on ARM64.
pub fn jump(width: Width, from: u64, to: u64) -> Vec<u8> {
    let start: &[u8] = match width {
        Width::X86 => return [&[0xE9][..], &(to as u32).wrapping_sub(from as u32 + 5).to_le_bytes()].concat(),
        Width::X64 => &[0xFF, 0x25, 0, 0, 0, 0],
        Width::Arm64 => &[0x50, 0, 0, 0x58, 0, 0x02, 0x1F, 0xD6],
    };
    [start, &to.to_le_bytes()].concat()
}

/// A function detoured.
#[derive(Debug, PartialEq, Eq)]
pub struct Detour {
    /// Written over the function's start.
    pub patch: Vec<u8>,
    /// What calls the function past its detour.
    pub trampoline: Vec<u8>,
}

/// The detour of the function at `at`, which begins with `code`, to
/// `hook`, its trampoline at `trampoline`. None: it cannot be made.
pub fn detour(width: Width, code: &[u8], at: u64, hook: u64, trampoline: u64) -> Option<Detour> {
    let patch = jump(width, at, hook);
    let taken = room(width, code, patch.len())?;
    let mut copied = code[..taken].to_vec();
    copied.extend(jump(width, trampoline + taken as u64, at + taken as u64));
    Some(Detour { patch, trampoline: copied })
}
