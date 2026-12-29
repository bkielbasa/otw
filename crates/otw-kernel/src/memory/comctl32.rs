//! COMCTL32's image: headers with tables of imports a program can walk.
//!
//! Programs with a dark mode of their own take COMCTL32's handle for the
//! address of its image and walk its delay-load table from there, looking
//! for its import of UXTHEME ordinal 49, whose slot they point at a
//! function of their own (Notepad3, #2911). They follow the directory
//! without asking whether there is one.
//!
//! The tables are there and empty: one descriptor of zeros, their end. The
//! subsystem's controls are drawn by the subsystem and call no import, so
//! a slot a program could fill would never be called: a program that finds
//! none knows that it changed nothing.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::{USER32_HANDLE64, USER_IMAGE_SIZE64};

/// COMCTL32's handle in a 32-bit process (moved down with the other
/// system DLLs' for a large-address-aware one, `system_handle32`).
pub const COMCTL32_HANDLE32: u32 = 0xBFA0_0000;
/// COMCTL32's handle in a 64-bit process, above USER32's image (the 32-bit
/// one is in its memory pool).
pub const COMCTL32_HANDLE64: u32 = USER32_HANDLE64 + USER_IMAGE_SIZE64;
/// The size of COMCTL32's image in a 64-bit process.
pub const COMCTL32_SIZE64: u32 = 0x1_0000;

/// The data directories of the imports and of the delay-loaded imports:
/// each its number, its table's place and its one descriptor's size. (In
/// the headers, past the data directories of both widths.)
const EMPTY_TABLES: [(usize, u32, u32); 2] = [(1, 0x1A0, 20), (13, 0x1C0, 32)];

/// COMCTL32's image from its `headers` of either width.
pub(super) fn image(mut headers: Vec<u8>) -> Vec<u8> {
    const OPTIONAL: usize = 0x98;
    let wide = headers[OPTIONAL..OPTIONAL + 2] == [0x0B, 0x02];
    let directories = OPTIONAL + if wide { 112 } else { 96 };
    for (index, rva, size) in EMPTY_TABLES {
        let at = directories + 8 * index;
        headers[at..at + 4].copy_from_slice(&rva.to_le_bytes());
        headers[at + 4..at + 8].copy_from_slice(&size.to_le_bytes());
    }
    headers
}

#[cfg(test)]
#[path = "comctl32_tests.rs"]
mod tests;
