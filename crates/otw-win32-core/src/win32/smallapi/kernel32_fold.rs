//! FoldStringA and W: digits, full-width letters, ligatures and accents
//! made one form (#2260; the folding is `unicode::fold_string`). As
//! Windows did in `conf2255.c`:
//!
//! - A source or a count of 0 characters, a negative room and folding in
//!   place are ERROR_INVALID_PARAMETER; any negative count is a text with
//!   its NUL, which is folded and counted too.
//! - No room gives the characters needed, too little
//!   ERROR_INSUFFICIENT_BUFFER, with nothing written.
//! - The A function's text goes through the code page and back.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::{is_wide, read_text_at, set_error, whole_all, write_text_at};
use crate::win32::{unicode, ApiContext, GuestMemory};

const ERROR_INVALID_PARAMETER: u32 = 87;
const ERROR_INSUFFICIENT_BUFFER: u32 = 122;

pub fn arg_count(name: &str) -> Option<usize> {
    matches!(name, "FoldStringA" | "FoldStringW").then_some(5)
}

pub fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u32]) -> Option<u32> {
    arg_count(name)?;
    Some(fold(memory,&whole_all(ctx, args), is_wide(name)).unwrap_or_else(|error| {
        set_error(ctx, error);
        0
    }))
}

/// (flags, source, count, destination, room)
fn fold(memory: &mut dyn GuestMemory, args: &[u64], wide: bool) -> Result<u32, u32> {
    let (flags, source, count, to, room) = (args[0] as u32, args[1], args[2] as i32, args[3], args[4] as i32);
    if source == 0 || count == 0 || room < 0 || (room != 0 && (to == 0 || to == source)) {
        return Err(ERROR_INVALID_PARAMETER);
    }
    let text = if count < 0 {
        let mut text = read_text_at(memory, source, wide);
        text.push(0);
        text
    } else if wide {
        let bytes = memory.read_bytes_at(source, count as usize * 2).ok_or(ERROR_INVALID_PARAMETER)?;
        bytes.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect()
    } else {
        unicode::cp_to_wide(unicode::ACP, &memory.read_bytes_at(source, count as usize).ok_or(ERROR_INVALID_PARAMETER)?)
    };
    let folded = unicode::fold_string(&text, flags)?;
    let length = if wide { folded.len() } else { unicode::wide_to_cp(unicode::ACP, &folded).len() };
    if room != 0 {
        if length > room as usize {
            return Err(ERROR_INSUFFICIENT_BUFFER);
        }
        write_text_at(memory, to, &folded, wide, false);
    }
    Ok(length as u32)
}

#[cfg(test)]
#[path = "kernel32_fold_tests.rs"]
mod tests;
