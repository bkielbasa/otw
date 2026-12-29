//! SHLWAPI's sizes as text (#2909): StrFormatByteSizeA (a DWORD),
//! StrFormatByteSizeW and StrFormatByteSize64A (a LONGLONG, two slots).
//!
//! What Windows does, measured by `strbyte2909.c`
//! (`testdata/strbyte2909-windows.txt`): up to 1023 (and any negative
//! number) is "N bytes", ungrouped; larger ones are in the unit that keeps
//! the whole part below 1000 (1000 KB is "0.97 MB"), in three digits cut
//! off, not rounded, with the user's decimal separator and grouping. A
//! buffer too small gets what fits; only the A functions then set
//! ERROR_INSUFFICIENT_BUFFER. All return the buffer.

use super::*;

const ERROR_INSUFFICIENT_BUFFER: u32 = 122;
const LOCALE_SDECIMAL: u32 = 0x0E;
const LOCALE_STHOUSAND: u32 = 0x0F;
const LOCALE_SGROUPING: u32 = 0x10;

pub fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "StrFormatByteSizeA" => 3,
        "StrFormatByteSizeW" | "StrFormatByteSize64A" => 4,
        _ => return None,
    })
}

/// The user's separators, as GetLocaleInfo gives them.
struct Separators {
    decimal: String,
    thousand: String,
    grouping: String,
}

fn separators(ctx: &ApiContext) -> Separators {
    let hkcu = ctx.shared.borrow().token.hkcu().join("\\");
    let value = |lctype| {
        crate::win32::clock::format::user_locale_value(&hkcu, lctype)
            .or_else(|| crate::win32::modern::locale_value(lctype))
            .unwrap_or_default()
    };
    Separators { decimal: value(LOCALE_SDECIMAL), thousand: value(LOCALE_STHOUSAND), grouping: value(LOCALE_SGROUPING) }
}

/// `whole` (three digits at most) with the thousands separator between its
/// groups.
fn grouped(whole: u64, s: &Separators) -> String {
    let digits = whole.to_string();
    let (sizes, repeat) = crate::win32::nt6::currency::grouping_of_text(&s.grouping);
    let mut groups = Vec::new();
    let mut end = digits.len();
    let mut sizes = sizes.into_iter();
    let mut last = 0;
    loop {
        let size = sizes.next().inspect(|&size| last = size).unwrap_or(if repeat { last } else { 0 }) as usize;
        if size == 0 || size >= end {
            groups.push(&digits[..end]);
            break;
        }
        groups.push(&digits[end - size..end]);
        end -= size;
    }
    groups.reverse();
    groups.join(&s.thousand)
}

fn size_text(size: i64, s: &Separators) -> String {
    // (The one number without a positive of its own reads as none.)
    if size < 1024 {
        return format!("{} bytes", if size == i64::MIN { 0 } else { size });
    }
    let size = size as u64;
    let names = ["KB", "MB", "GB", "TB", "PB", "EB"];
    let mut index = 0;
    while index + 1 < names.len() && size >> (10 * (index + 1)) >= 1000 {
        index += 1;
    }
    let shift = 10 * (index + 1);
    let whole = size >> shift;
    let fraction = |scale: u128| (u128::from(size & ((1u64 << shift) - 1)) * scale) >> shift;
    let number = if whole < 10 {
        format!("{}{}{:02}", grouped(whole, s), s.decimal, fraction(100))
    } else if whole < 100 {
        format!("{}{}{}", grouped(whole, s), s.decimal, fraction(10))
    } else {
        grouped(whole, s)
    };
    format!("{number} {}", names[index])
}

pub fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u32]) -> Option<u32> {
    let count = arg_count(name)?;
    let wide = is_wide(name);
    // (size, buffer, its characters)
    let size = if count == 3 { i64::from(args[0]) } else { (u64::from(args[0]) | u64::from(args[1]) << 32) as i64 };
    let (buffer, room) = (whole(ctx, args, count - 2), args[count - 1] as usize);
    if buffer != 0 && room != 0 {
        let mut text: Vec<u16> = size_text(size, &separators(ctx)).encode_utf16().collect();
        if text.len() >= room {
            text.truncate(room - 1);
            if !wide {
                set_error(ctx, ERROR_INSUFFICIENT_BUFFER);
            }
        }
        write_text_at(memory, buffer, &text, wide, true);
    }
    Some(crate::win32::x64::give_back(ctx, buffer))
}

#[cfg(test)]
#[path = "shlwapi_size_tests.rs"]
mod tests;
