//! What follows a CONTEXT whose ContextFlags have CONTEXT_XSTATE: a
//! CONTEXT_EX naming it and an XSAVE area. An exception's context has the
//! flag on Windows (#2618), and SetThreadContext refuses a CONTEXT with it
//! and no CONTEXT_EX (`ctx1108.c`, #1105), so a handler giving it the
//! context it was given needs one there.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

/// ContextFlags' bit, in every processor's CONTEXT.
pub const CONTEXT_XSTATE: u32 = 0x40;
/// CONTEXT_EX: All, Legacy and XState, each an offset from it and a length.
const EX_SIZE: u64 = 0x18;
/// The XSAVE area: its header alone, no feature past the legacy state.
const XSAVE_SIZE: u64 = 0x40;
/// The most [`after`] takes, whatever the CONTEXT's address.
pub const ROOM: u32 = 0x98;

/// The bytes after a CONTEXT of `size` bytes at `context`: the CONTEXT_EX,
/// laid out as InitializeContext does it (`nt6::thread_ctx`), and the
/// XSAVE header, aligned to 64, as GetThreadContext writes it: Mask 0, the
/// compacted form of the legacy features.
pub fn after(context: u64, size: u32) -> Vec<u8> {
    let ex = context.wrapping_add(size.into());
    let xstate = (ex.wrapping_add(EX_SIZE + 63) & !63).wrapping_sub(ex);
    let mut bytes = vec![0u8; (xstate + XSAVE_SIZE) as usize];
    let back = size.wrapping_neg();
    let words = [back, size + (xstate + XSAVE_SIZE) as u32, back, size, xstate as u32, XSAVE_SIZE as u32];
    for (slot, word) in bytes.chunks_mut(4).zip(words) {
        slot.copy_from_slice(&word.to_le_bytes());
    }
    let header = xstate as usize;
    bytes[header + 8..header + 16].copy_from_slice(&0x8000_0000_0000_0003u64.to_le_bytes());
    bytes
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_header_is_aligned_and_named_and_all_fits_the_room() {
        for size in [crate::context32::CONTEXT_SIZE, crate::context64::CONTEXT_SIZE] {
            for low in (0..64u64).step_by(4) {
                let context = 0x7_0000_1000 + low;
                let bytes = after(context, size);
                let word = |i: usize| u32::from_le_bytes(bytes[4 * i..4 * i + 4].try_into().unwrap());
                assert!(bytes.len() <= ROOM as usize, "{low}: {:#x}", bytes.len());
                assert_eq!((word(0) as i32, word(2) as i32, word(3)), (-(size as i32), -(size as i32), size));
                assert_eq!(word(1), size + bytes.len() as u32, "All: to the end");
                assert_eq!((context + u64::from(size + word(4))) % 64, 0);
                assert_eq!((word(4) + word(5)) as usize, bytes.len());
                assert!(word(4) >= 0x18);
            }
        }
    }
}
