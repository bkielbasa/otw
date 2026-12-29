//! RaiseException in an ARM64 process's KERNELBASE image.
//!
//! On Windows on ARM the record and the context of RaiseException are at
//! an address inside KERNELBASE's RaiseException, past its call of
//! RtlRaiseException: Pc and Lr both, Sp [`RAISE_FRAME_ARM64`] below the
//! caller's, Fp at a frame record of the caller's {Fp, return address}
//! right under the caller's Sp. A function table entry there unwinds to the
//! call (`raise1703.c`, #1703). (An x64 process's has a leaf's `ret`
//! instead, [`super::RAISE_SITE64`]; on ARM64 a leaf's return address would
//! be in Lr, which Windows has at the address itself.)
//!
//! The image has a function of that frame, its function table and unwind
//! codes, so that the subsystem's walk, a program's RtlVirtualUnwind and a
//! handler continuing the exception (the function's end runs) all go by
//! what is in the process's memory.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::RAISE_RETURN64;

/// How far under the caller's stack pointer RaiseException's is
/// (`raise1703.c`: 176 with and without arguments).
pub const RAISE_FRAME_ARM64: u64 = 176;

/// The function: `stp x29, x30, [sp, #-16]!; mov x29, sp; sub sp, sp,
/// #160; nop` (Windows' call), then, at [`RAISE_RETURN64`], `add sp, sp,
/// #160; ldp x29, x30, [sp], #16; ret`.
const CODE: [u32; 7] = [0xA9BF_7BFD, 0x9100_03FD, 0xD102_83FF, 0xD503_201F, 0x9102_83FF, 0xA8C1_7BFD, 0xD65F_03C0];
/// Where the function starts.
pub const RAISE_ENTRY_ARM64: u32 = RAISE_RETURN64 - 0x10;
/// Its unwind information: 7 instructions, no handler, one epilog at the
/// end whose codes start at 4 (the E bit), two words of codes.
const XDATA: u32 = 0x7FC0;
const XDATA_HEADER: u32 = 7 | 1 << 21 | 4 << 22 | 2 << 27;
/// alloc_s 160, set_fp, save_fplr_x 16, end; the epilog's alloc_s 160,
/// save_fplr_x 16, end; padding.
const UNWIND_CODES: [u8; 8] = [0x0A, 0xE1, 0x81, 0xE4, 0x0A, 0x81, 0xE4, 0xE3];
/// The function table: this one entry.
const PDATA: u32 = 0x7FB8;
/// The exception directory's place in the image's PE32+ headers.
const EXCEPTION_DIRECTORY: usize = 0x98 + 112 + 3 * 8;

/// KERNELBASE's image (its `headers`) with the function in it.
pub(super) fn kernelbase_image(headers: Vec<u8>) -> Vec<u8> {
    let mut image = headers;
    let end = RAISE_ENTRY_ARM64 as usize + 4 * CODE.len();
    image.resize(end, 0);
    let mut put = |at: usize, words: &[u32]| {
        for (i, word) in words.iter().enumerate() {
            image[at + 4 * i..at + 4 * i + 4].copy_from_slice(&word.to_le_bytes());
        }
    };
    put(RAISE_ENTRY_ARM64 as usize, &CODE);
    put(PDATA as usize, &[RAISE_ENTRY_ARM64, XDATA]);
    put(XDATA as usize, &[XDATA_HEADER]);
    put(EXCEPTION_DIRECTORY, &[PDATA, 8]);
    image[XDATA as usize + 4..][..UNWIND_CODES.len()].copy_from_slice(&UNWIND_CODES);
    image
}
