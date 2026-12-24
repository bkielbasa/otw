//! HSTRINGs: the Windows Runtime's strings in guest memory.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

/// Where an HSTRING's header keeps the address of its characters.
pub(super) const HSTRING_TEXT: u32 = 16;

/// A new HSTRING of `text` (an empty one is null), as
/// `WindowsCreateString` makes them: for a WinRT method's result.
pub fn new_hstring(ctx: &ApiContext, memory: &mut dyn GuestMemory, text: &str) -> u32 {
    let units: Vec<u8> = text.encode_utf16().flat_map(u16::to_le_bytes).collect();
    if units.is_empty() {
        return 0;
    }
    let length = units.len() as u32 / 2;
    let block = alloc(ctx, 32 + length * 2 + 2);
    if block == 0 {
        return 0;
    }
    let _ = memory.write_bytes(block + 32, &units);
    let _ = memory.write_bytes(block + 32 + length * 2, &[0, 0]);
    let _ = memory.write_u32(block, 0);
    let _ = memory.write_u32(block + 4, length);
    let _ = memory.write_ptr(block + HSTRING_TEXT, (block + 32) as u64);
    block
}

/// The text of an HSTRING (null: empty). The header and the text whole:
/// a 64-bit program's own (C++/WinRT's references) may be above 4 GiB
/// (#2007).
pub fn hstring_text(memory: &mut dyn GuestMemory, string: impl Into<u64>) -> String {
    let string = string.into();
    if string == 0 {
        return String::new();
    }
    let length = memory.read_u32_at(string + 4).unwrap_or(0).min(1 << 20);
    let buffer = memory.read_ptr_at(string + u64::from(HSTRING_TEXT)).unwrap_or(0);
    let units: Vec<u16> = memory.read_bytes_at(buffer, length as usize * 2).unwrap_or_default().chunks(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
    String::from_utf16_lossy(&units)
}

pub(super) fn static_empty(ctx: &ApiContext, memory: &mut dyn GuestMemory) -> u32 {
    let block = alloc(ctx, 4);
    let _ = memory.write_u32(block, 0);
    block
}
