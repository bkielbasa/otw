//! `_mbstok`, `_mbstok_l`, `_mbstok_s` and `_mbstok_s_l` (#2401): strtok
//! for text of the multibyte code page `_setmbcp` set (or a locale's), as
//! Windows answered `fp2385.c` (testdata/mbstok2401-windows.txt), for
//! the UCRT and MSVCRT in both widths.
//!
//! What Windows does:
//!
//! - With a single-byte page they are strtok. With a double-byte one
//!   (932, 936, 949, 950) a lead byte and the byte after it are one
//!   character, in the text and in the delimiters: a two-byte delimiter
//!   that ends a token is replaced by two NULs, and a trail byte that
//!   equals a single-byte delimiter does not end one.
//! - A lead byte followed by the NUL ends the text where it stands and
//!   is itself made NUL (also when it is met while the delimiters before
//!   a token are skipped); in the delimiters it ends the list.
//! - The place to go on from is the thread's (`_mbstok`, `_mbstok_l`:
//!   not strtok's in the UCRT and a 64-bit MSVCRT) or the caller's
//!   (`_mbstok_s`): past the delimiter that ended the token, or the end.
//! - `_mbstok_l` and `_mbstok_s_l` take the page of the locale given;
//!   NULL is the current page.
//! - No delimiters, no context, or no text and no place kept: NULL,
//!   errno EINVAL.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

pub(super) fn is(name: &str) -> bool {
    matches!(name, "_mbstok" | "_mbstok_l" | "_mbstok_s" | "_mbstok_s_l")
}

pub(super) fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "_mbstok" => 2,
        "_mbstok_l" | "_mbstok_s" => 3,
        "_mbstok_s_l" => 4,
        _ => return None,
    })
}

/// What stands at a place in the text.
enum At {
    End,
    /// A lead byte with the NUL after it.
    Lone,
    /// A character: its bytes (the second 0 for a single-byte one) and
    /// how many they are.
    Character((u8, u8), usize),
}

fn at(page: u32, text: &[u8], index: usize) -> At {
    match text.get(index) {
        None => At::End,
        Some(&byte) if mbcs::lead(page, byte) => match text.get(index + 1) {
            None => At::Lone,
            Some(&trail) => At::Character((byte, trail), 2),
        },
        Some(&byte) => At::Character((byte, 0), 1),
    }
}

/// The next token of the text at `start`: its address (0 for none) and
/// the place to go on from.
fn token(memory: &mut dyn GuestMemory, page: u32, start: u64, delimiters: &[u8]) -> (u64, u64) {
    let text = cstr(memory, start);
    let mut set = Vec::new();
    let mut index = 0;
    while let At::Character(character, length) = at(page, delimiters, index) {
        set.push(character);
        index += length;
    }
    let mut zero = |index: usize, length: usize| {
        let _ = memory.write_bytes_at(start + index as u64, &[0u8; 2][..length]);
    };
    let mut index = 0;
    loop {
        match at(page, &text, index) {
            At::End => return (0, start + index as u64),
            At::Lone => {
                zero(index, 1);
                return (0, start + index as u64);
            }
            At::Character(character, length) if set.contains(&character) => index += length,
            At::Character(..) => break,
        }
    }
    let begin = start + index as u64;
    loop {
        match at(page, &text, index) {
            At::End => return (begin, start + index as u64),
            At::Lone => {
                zero(index, 1);
                return (begin, start + index as u64);
            }
            At::Character(character, length) if set.contains(&character) => {
                zero(index, length);
                return (begin, start + (index + length) as u64);
            }
            At::Character(_, length) => index += length,
        }
    }
}

pub(super) fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &[u64]) -> Option<ApiOutcome> {
    let count = arg_count(name)?;
    let arg = |i: usize| a.get(i).copied().unwrap_or(0);
    let locale = match name {
        "_mbstok_l" => arg(2),
        "_mbstok_s_l" => arg(3),
        _ => 0,
    };
    let page = match state(ctx, |s| s.created.get(&(locale as u32)).copied()).filter(|_| locale != 0) {
        Some(locale::Ctype::CodePage(page)) => page,
        Some(_) => 0,
        None => mbcs::current(ctx),
    };
    let context = if name.starts_with("_mbstok_s") {
        arg(2)
    } else {
        // (The thread's own.)
        let key = format!("_mbstok:{}", memory.current_thread());
        u64::from(static_block(ctx, memory, &key, 8))
    };
    let start = match (context, arg(1)) {
        (0, _) | (_, 0) => 0,
        _ if arg(0) != 0 => arg(0),
        _ => memory.read_ptr_at(context).unwrap_or(0),
    };
    if start == 0 {
        invalid::parameter(ctx, memory, EINVAL);
        return Some(ApiOutcome::wide(0, count));
    }
    let delimiters = cstr(memory, arg(1));
    let (found, place) = token(memory, page, start, &delimiters);
    let _ = memory.write_ptr_at(context, place);
    Some(ApiOutcome::wide(found, count))
}
