//! GetCPInfoExW and GetCPInfoExA: a code page's CPINFOEX, its name
//! included, for the code pages OTW converts (IsValidCodePage's). The
//! Delphi run-time imports them (#1850).
//!
//! As Windows answered (testdata/mui1850-windows.txt): CP_ACP and
//! CP_THREAD_ACP are 1252, CP_OEMCP 437; the name is the number
//! left-aligned in five columns, a space and the description in
//! parentheses ("1252  (ANSI - Latin I)"), written with its NUL and
//! nothing after it; DefaultChar is '?', UnicodeDefaultChar '?' (U+30FB
//! in 932, U+FFFD in UTF-8); a code page there is none of fails with
//! ERROR_INVALID_PARAMETER, flags with ERROR_INVALID_FLAGS.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::fail;
use crate::win32::{ApiContext, GuestMemory};

const ERROR_INVALID_PARAMETER: u32 = 87;
const ERROR_INVALID_FLAGS: u32 = 1004;
/// Where CPINFOEX's CodePageName starts (after MaxCharSize, DefaultChar,
/// LeadByte, UnicodeDefaultChar and CodePage).
pub const NAME_OFFSET: u32 = 24;

/// The code pages OTW has and Windows' descriptions of them.
const DESCRIPTIONS: &[(u32, &str)] = &[
    (437, "OEM - United States"),
    (850, "OEM - Multilingual Latin I"),
    (852, "OEM - Latin II"),
    (866, "OEM - Russian"),
    (932, "ANSI/OEM - Japanese Shift-JIS"),
    (936, "ANSI/OEM - Simplified Chinese GBK"),
    (949, "ANSI/OEM - Korean"),
    (950, "ANSI/OEM - Traditional Chinese Big5"),
    (1250, "ANSI - Central Europe"),
    (1251, "ANSI - Cyrillic"),
    (1252, "ANSI - Latin I"),
    (1253, "ANSI - Greek"),
    (20127, "US-ASCII"),
    (28591, "ISO 8859-1 Latin I"),
    (65001, "UTF-8"),
];

pub fn arg_count(name: &str) -> Option<usize> {
    matches!(name, "GetCPInfoExW" | "GetCPInfoExA").then_some(3)
}

/// The code page a CodePage argument names: CP_ACP (0) and CP_THREAD_ACP
/// (3) the ANSI one, CP_OEMCP (1) the OEM one.
fn resolve(code_page: u32) -> u32 {
    match code_page {
        0 | 3 => 1252,
        1 => crate::win32::unicode::OEMCP,
        other => other,
    }
}

/// CPINFOEX of `code_page` without its name (the first 24 bytes) and its
/// name, if OTW has the code page.
pub fn info(code_page: u32) -> Option<([u8; NAME_OFFSET as usize], String)> {
    let code_page = resolve(code_page);
    let &(_, description) = DESCRIPTIONS.iter().find(|&&(known, _)| known == code_page)?;
    let mut head = [0u8; NAME_OFFSET as usize];
    let (max, unicode_default): (u32, u16) = match code_page {
        65001 => (4, 0xFFFD),
        _ => (1, u16::from(b'?')),
    };
    head[0..4].copy_from_slice(&max.to_le_bytes());
    head[4] = b'?';
    head[18..20].copy_from_slice(&unicode_default.to_le_bytes());
    if let Some(table) = crate::win32::unicode::dbcs(code_page) {
        head[0] = 2;
        for (index, &(first, last)) in table.leads.iter().take(5).enumerate() {
            head[6 + 2 * index] = first;
            head[7 + 2 * index] = last;
        }
        head[18..20].copy_from_slice(&table.default_unit.to_le_bytes());
    }
    head[20..24].copy_from_slice(&code_page.to_le_bytes());
    Some((head, format!("{code_page:<5} ({description})")))
}

pub fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &[u64]) -> Option<u64> {
    let wide = match name {
        "GetCPInfoExW" => true,
        "GetCPInfoExA" => false,
        _ => return None,
    };
    // (code page, flags, &CPINFOEX)
    let (code_page, flags, out) = (a[0] as u32, a[1] as u32, a[2] as u32);
    if flags != 0 {
        return Some(fail(ctx, ERROR_INVALID_FLAGS));
    }
    let Some((head, text)) = info(code_page).filter(|_| out != 0) else {
        return Some(fail(ctx, ERROR_INVALID_PARAMETER));
    };
    let _ = memory.write_bytes(out, &head);
    super::write_text(memory, out + NAME_OFFSET, &text, wide);
    Some(1)
}

#[cfg(test)]
#[path = "cpinfo_tests.rs"]
mod tests;
