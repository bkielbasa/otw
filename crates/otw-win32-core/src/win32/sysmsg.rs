//! FormatMessage's FORMAT_MESSAGE_FROM_SYSTEM: which languages and which
//! numbers the system has a message in (#2501).
//!
//! As measured on Windows Server 2025 and 2022 with en-US the only
//! language installed, 32- and 64-bit (`scripts/windows-oracle/
//! fmtsys2501.c`, `testdata/fmtsys2501-windows.txt`):
//!
//! - An ID with no primary language (0, 0x400, ... 0xFC00) and the
//!   system's own language give the text, whatever the thread's languages
//!   and locale are.
//! - Another language is ERROR_MUI_FILE_NOT_FOUND the first time its
//!   primary language is asked for in the process and
//!   ERROR_MUI_FILE_NOT_LOADED after (0x9 and 0x809 too: only 0x409 is
//!   the system's).
//! - An ID of no language is ERROR_INVALID_PARAMETER for the first two
//!   calls with it and ERROR_MUI_FILE_NOT_LOADED after.
//! - Then the number: ERROR_MR_MID_NOT_FOUND for one the system has no
//!   message of. 0x8007NNNN is the message NNNN.
//!
//! The numbers Windows has a message of are `system_messages.txt`. OTW has
//! the texts programs show most (`misc::system_message`); for another
//! number Windows has a message of it says "Error N.".

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::win32::resfind::{is_default, ERROR_MUI_FILE_NOT_FOUND, ERROR_MUI_FILE_NOT_LOADED};
use crate::win32::ApiContext;

const ERROR_INVALID_PARAMETER: u32 = 87;
const ERROR_MR_MID_NOT_FOUND: u32 = 317;
/// The one language the system's messages are in.
const SYSTEM_LANGUAGE: u16 = 0x0409;
/// HRESULT_FROM_WIN32's high word.
const HRESULT_WIN32: u32 = 0x8007;

const NUMBERS: &str = include_str!("system_messages.txt");

/// What the process asked for so far in languages the system is not in.
#[derive(Debug, Default)]
pub struct Asked {
    /// The primary languages.
    primaries: Vec<u16>,
    /// Each ID of no language, once per call that was refused for it.
    invalid: Vec<u16>,
}

/// Whether `ranges` ("0-22 24 26-27", hexadecimal, as the probe prints
/// them) has `number`.
fn within(ranges: &str, number: u32) -> bool {
    ranges.split(' ').any(|range| {
        let (first, last) = range.split_once('-').unwrap_or((range, range));
        let at = |text: &str| u32::from_str_radix(text, 16).ok();
        at(first).zip(at(last)).is_some_and(|(first, last)| (first..=last).contains(&number))
    })
}

/// Whether Windows has a message of the number `id`.
pub fn exists(id: u32) -> bool {
    // (A Win32 error as an HRESULT: there where the error is.)
    let high = if id >> 16 == HRESULT_WIN32 { 0 } else { id >> 16 };
    let label = format!("codes 0x{high:04X}: ");
    NUMBERS.lines().find_map(|line| line.strip_prefix(label.as_str())).is_some_and(|ranges| within(ranges, id & 0xFFFF))
}

/// Whether Windows knows a language with the ID `lang`. Measured: every
/// primary language alone and with the sublanguage 1, every sublanguage
/// of German, English and Polish; another sublanguage of a language there
/// is counts as one.
pub fn is_language(lang: u16) -> bool {
    let (primary, sublanguage) = (lang & 0x3FF, lang >> 10);
    if sublanguage == 0 {
        return within("1-7A 7C 7E-88 8C 91-92", u32::from(primary));
    }
    let last = match primary {
        0x07 => 5,
        0x09 => 0x13,
        0x15 => 1,
        _ => 0x3F,
    };
    sublanguage <= last && within("1-3B 3D-45 47-57 5A-5E 60-70 72-7A 7C 7E 80-88 8C 91-92 101 1FE", u32::from(primary))
}

/// Whether the system's messages are there in `lang`, or the error.
fn language(ctx: &ApiContext, lang: u16) -> Result<(), u32> {
    if is_default(lang) || lang == SYSTEM_LANGUAGE {
        return Ok(());
    }
    let mut shared = ctx.shared.borrow_mut();
    let asked = shared.ext.get_mut::<Asked>();
    if !is_language(lang) {
        if asked.invalid.iter().filter(|&&id| id == lang).count() >= 2 {
            return Err(ERROR_MUI_FILE_NOT_LOADED);
        }
        asked.invalid.push(lang);
        return Err(ERROR_INVALID_PARAMETER);
    }
    let primary = lang & 0x3FF;
    if asked.primaries.contains(&primary) {
        return Err(ERROR_MUI_FILE_NOT_LOADED);
    }
    asked.primaries.push(primary);
    Err(ERROR_MUI_FILE_NOT_FOUND)
}

/// The system's message `id` in `lang`, with its line break, or the error
/// FormatMessage gives.
pub fn message(ctx: &ApiContext, id: u32, lang: u16) -> Result<String, u32> {
    language(ctx, lang)?;
    if !exists(id) {
        return Err(ERROR_MR_MID_NOT_FOUND);
    }
    let code = if id >> 16 == HRESULT_WIN32 { id & 0xFFFF } else { id };
    Ok(match crate::win32::misc::system_message(code) {
        Some(text) => format!("{text}\r\n"),
        None => format!("Error {id}.\r\n"),
    })
}

/// What FormatMessage with `flags` goes on to where it has neither a
/// string nor the module's message: the system's message, or the error
/// (`module`: the module's, `resfind::message`).
pub fn after_module(ctx: &ApiContext, flags: u32, module: Option<u32>, id: u32, lang: u16) -> Result<String, u32> {
    const FROM_SYSTEM: u32 = 0x1000;
    let system = flags & FROM_SYSTEM != 0;
    match module {
        Some(error) if !system || !crate::win32::resfind::message_falls_to_system(error) => Err(error),
        // (None of the FROM flags.)
        None if !system => Err(ERROR_INVALID_PARAMETER),
        _ => message(ctx, id, lang),
    }
}
