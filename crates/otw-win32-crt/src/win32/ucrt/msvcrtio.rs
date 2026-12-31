//! The rest of MSVCRT.DLL's printf and scanf functions (#2256): the `_s`,
//! `_p` and `_c` forms, those that take a `_locale_t`, the console's and
//! the counted scanf ones, as documented and as Windows answered
//! `crt2256.c` (testdata/crt2256-windows.txt). MSVCRT exports one for each
//! place, width and form (`_vfwprintf_s_l`), read here by its parts; the
//! UCRT's headers make them all of the few `__stdio_common_*` and
//! `__conio_common_*` functions, and so does this.
//!
//! - `sprintf_s(buffer, size, format, ...)`: text that does not fit is
//!   ERANGE and -1, what fitted behind an emptied first unit.
//!   `_snprintf_s(buffer, size, most, format, ...)` cuts at `most`
//!   characters or, for `_TRUNCATE`, at the size: -1, with ERANGE from
//!   the narrow form alone.
//! - `_snprintf_c` and `_swprintf_c`: as `sprintf_s`, the last unit of
//!   the buffer used too.
//! - `_printf_p`: the values by number (`%2$s`).
//! - `scanf_s`: a buffer of `%s`, `%c` and `%[` is followed by its size.
//! - `_snscanf(text, most, format, ...)` reads `most` characters.
//! - `_cprintf` and its kin write to the console.
//!
//! A NULL format, buffer, text or stream is EINVAL and -1.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::runtime::{LocaleForm, LocalePrintf};
use super::*;

/// Where the text goes to or comes from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Place {
    /// Standard output or input.
    Standard,
    Console,
    /// The stream given first.
    Stream,
    /// The buffer given first, its size next.
    Sized,
    /// The same with the most characters to write after the size.
    SizedMost,
    /// Nowhere: the length only.
    Count,
    /// The string given first.
    Text,
    /// The same with its length next.
    TextCounted,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum How {
    Plain,
    Secure,
    Positional,
    Limited,
}

/// One of the functions.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Form {
    wide: bool,
    scans: bool,
    place: Place,
    how: How,
    /// A `_locale_t` follows the format.
    locale: bool,
}

impl Form {
    /// The arguments before the format.
    fn before(self) -> usize {
        match self.place {
            Place::Standard | Place::Console | Place::Count => 0,
            Place::Stream | Place::Text => 1,
            Place::Sized | Place::TextCounted => 2,
            Place::SizedMost => 3,
        }
    }

    /// The arguments before the values (or the `va_list`).
    pub(crate) fn fixed(self) -> usize {
        self.before() + if self.locale { 2 } else { 1 }
    }
}

/// The function `name` is by its parts: the place, the width, `_s`, `_p`
/// or `_c`, `_l`, and a `v` in front for one that takes a `va_list`.
pub(crate) fn form(name: &str) -> Option<LocalePrintf> {
    let whole = name.strip_suffix("_l").unwrap_or(name);
    let locale = whole.len() < name.len();
    let bare = whole.strip_prefix('_').unwrap_or(whole);
    let (stem, how) = match bare.rsplit_once('_') {
        Some((stem, "s")) => (stem, How::Secure),
        Some((stem, "p")) => (stem, How::Positional),
        Some((stem, "c")) => (stem, How::Limited),
        Some(_) => return None,
        None => (bare, How::Plain),
    };
    let (stem, variadic) = stem.strip_prefix('v').map_or((stem, true), |rest| (rest, false));
    let (place, wide, scans) = match stem {
        "printf" => (Place::Standard, false, false),
        "wprintf" => (Place::Standard, true, false),
        "cprintf" => (Place::Console, false, false),
        "cwprintf" => (Place::Console, true, false),
        "fprintf" => (Place::Stream, false, false),
        "fwprintf" => (Place::Stream, true, false),
        "sprintf" => (Place::Sized, false, false),
        "swprintf" => (Place::Sized, true, false),
        "snprintf" if how == How::Limited => (Place::Sized, false, false),
        "snprintf" => (Place::SizedMost, false, false),
        "snwprintf" => (Place::SizedMost, true, false),
        "scprintf" => (Place::Count, false, false),
        "scwprintf" => (Place::Count, true, false),
        "scanf" => (Place::Standard, false, true),
        "wscanf" => (Place::Standard, true, true),
        "fscanf" => (Place::Stream, false, true),
        "fwscanf" => (Place::Stream, true, true),
        "sscanf" => (Place::Text, false, true),
        "swscanf" => (Place::Text, true, true),
        "snscanf" => (Place::TextCounted, false, true),
        "snwscanf" => (Place::TextCounted, true, true),
        _ => return None,
    };
    // Which there are.
    let there = match how {
        How::Plain => match place {
            Place::Console | Place::TextCounted => true,
            Place::Standard | Place::Stream | Place::Text => locale,
            _ => false,
        },
        How::Secure => place != Place::Count,
        How::Positional => !scans && place != Place::SizedMost,
        How::Limited => matches!(stem, "snprintf" | "swprintf"),
    };
    // (The standard's own names have no underscore in front.)
    let standard = how == How::Secure && !locale && !matches!(place, Place::Console | Place::SizedMost | Place::TextCounted);
    if !there || (scans && !variadic) || standard == name.starts_with('_') {
        return None;
    }
    Some(LocalePrintf { wide, form: LocaleForm::Own(Form { wide, scans, place, how, locale }), variadic })
}

/// The UCRT's functions for the console: (options, format, locale, list).
pub(super) fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "__conio_common_vcprintf" | "__conio_common_vcprintf_s" | "__conio_common_vcprintf_p" | "__conio_common_vcwprintf"
        | "__conio_common_vcwprintf_s" | "__conio_common_vcwprintf_p" => 4,
        "__stdio_common_vfwprintf_p" => 5,
        _ => return None,
    })
}

/// The text of a format in a block of its own, ended by a NUL: where it
/// is and how long. None: the format is refused.
fn text_of(ctx: &ApiContext, memory: &mut dyn GuestMemory, wide: bool, positional: bool, rest: [u64; 4]) -> Option<(u32, u64)> {
    let function = match (wide, positional) {
        (false, false) => "__stdio_common_vsprintf",
        (true, false) => "__stdio_common_vswprintf",
        (false, true) => "__stdio_common_vsprintf_p",
        (true, true) => "__stdio_common_vswprintf_p",
    };
    let [options, format, locale, list] = rest;
    let length = answer(ctx, memory, function, &[options, 0, 0, format, locale, list]);
    if (length as i32) < 0 {
        return None;
    }
    let block = scratch(ctx, (length + 1) * if wide { 2 } else { 1 });
    answer(ctx, memory, function, &[options, block.into(), length + 1, format, locale, list]);
    Some((block, length))
}

pub(super) fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &[u64]) -> Option<ApiOutcome> {
    let count = arg_count(name)?;
    let arg = |i: usize| a.get(i).copied().unwrap_or(0);
    let stream = if count == 5 { arg(1) } else { 0 };
    let at = count - 3;
    let wide = name.contains("wprintf");
    if arg(at) == 0 || (count == 5 && stream == 0) {
        invalid::parameter(ctx, memory, EINVAL);
        return Some(ApiOutcome::wide(u64::MAX, count));
    }
    let Some((text, length)) = text_of(ctx, memory, wide, name.ends_with("_p"), [arg(0), arg(at), arg(at + 1), arg(at + 2)]) else {
        return Some(ApiOutcome::wide(u64::MAX, count));
    };
    let written = if count == 5 {
        answer(ctx, memory, "fputws", &[text.into(), stream]) as i32
    } else {
        answer(ctx, memory, if wide { "_cputws" } else { "_cputs" }, &[text.into()]) as i32
    };
    release_scratch(ctx, text);
    Some(ApiOutcome::wide(if written < 0 { u64::MAX } else { length }, count))
}

/// The call of MSVCRT's function `f`: `fixed` its arguments up to the
/// values, `list` those as a `va_list`.
pub(crate) fn msvcrt_call(ctx: &ApiContext, memory: &mut dyn GuestMemory, f: Form, fixed: &[u64], list: u64) -> u64 {
    // The options of MSVCRT's wide functions (what `%s` is there).
    const PRINTF_LEGACY_WIDE: u64 = 4;
    const SCANF_LEGACY_WIDE: u64 = 2;
    const SCANF_SECURE: u64 = 1;
    let arg = |i: usize| fixed.get(i).copied().unwrap_or(0);
    let format = arg(f.before());
    let locale = if f.locale && f.wide { arg(f.before() + 1) } else { 0 };
    let refused = |memory: &mut dyn GuestMemory, error: u32| {
        invalid::parameter(ctx, memory, error);
        u64::MAX
    };
    let nothing = f.place == Place::SizedMost && fixed[..3] == [0, 0, 0];
    let missing = match f.place {
        Place::Standard | Place::Console | Place::Count => false,
        Place::Stream | Place::Text | Place::TextCounted => arg(0) == 0,
        Place::Sized | Place::SizedMost => !nothing && (arg(0) == 0 || arg(1) == 0),
    };
    if format == 0 || missing {
        return refused(memory, EINVAL);
    }
    if nothing {
        return 0;
    }
    let w = |narrow: &'static str, wide: &'static str| if f.wide { wide } else { narrow };
    if f.scans {
        let options = if f.wide { SCANF_LEGACY_WIDE } else { 0 } | if f.how == How::Secure { SCANF_SECURE } else { 0 };
        return match f.place {
            Place::Text | Place::TextCounted => {
                let most = if f.place == Place::Text { u64::MAX } else { arg(1) };
                answer(ctx, memory, w("__stdio_common_vsscanf", "__stdio_common_vswscanf"), &[options, arg(0), most, format, locale, list])
            }
            _ => {
                let stream = if f.place == Place::Stream { arg(0) } else { answer(ctx, memory, "__acrt_iob_func", &[0]) };
                answer(ctx, memory, w("__stdio_common_vfscanf", "__stdio_common_vfwscanf"), &[options, stream, format, locale, list])
            }
        };
    }
    let options = if f.wide { PRINTF_LEGACY_WIDE } else { 0 };
    let rest = [format, locale, list];
    let print = |memory: &mut dyn GuestMemory, function: &str, before: &[u64]| answer(ctx, memory, function, &[before, &rest].concat());
    match (f.place, f.how) {
        (Place::Standard | Place::Stream, how) => {
            let stream = if f.place == Place::Stream { arg(0) } else { answer(ctx, memory, "__acrt_iob_func", &[1]) };
            let function = match how {
                How::Secure => w("__stdio_common_vfprintf_s", "__stdio_common_vfwprintf_s"),
                How::Positional => w("__stdio_common_vfprintf_p", "__stdio_common_vfwprintf_p"),
                _ => w("__stdio_common_vfprintf", "__stdio_common_vfwprintf"),
            };
            print(memory, function, &[options | if how == How::Positional { 0 } else { MSVCRT_STREAM }, stream])
        }
        (Place::Console, how) => {
            let function = match how {
                How::Positional => w("__conio_common_vcprintf_p", "__conio_common_vcwprintf_p"),
                _ => w("__conio_common_vcprintf", "__conio_common_vcwprintf"),
            };
            print(memory, function, &[options])
        }
        (Place::Count, _) => print(memory, w("__stdio_common_vsprintf_p", "__stdio_common_vswprintf_p"), &[options, 0, 0]),
        (Place::SizedMost, _) => {
            let result = print(memory, w("__stdio_common_vsnprintf_s", "__stdio_common_vsnwprintf_s"), &[options, arg(0), arg(1), arg(2)]);
            if (result as i32) < 0 && !f.wide {
                set_errno(ctx, memory, ERANGE);
            }
            result
        }
        (_, How::Limited) => {
            let function = w("__stdio_common_vsprintf", "__stdio_common_vswprintf");
            let length = print(memory, function, &[options, 0, 0]);
            let result = print(memory, function, &[options | 1, arg(0), arg(1)]);
            if (length as i32) < 0 || length < arg(1) {
                return result;
            }
            // (The buffer full, its first unit then emptied.)
            write_units(memory, arg(0), &[0], f.wide, false);
            refused(memory, ERANGE)
        }
        (_, How::Positional) => {
            let result = print(memory, w("__stdio_common_vsprintf_p", "__stdio_common_vswprintf_p"), &[options, arg(0), arg(1)]);
            if (result as i32) < 0 { u64::MAX } else { result }
        }
        _ => print(memory, w("__stdio_common_vsprintf_s", "__stdio_common_vswprintf_s"), &[options, arg(0), arg(1)]),
    }
}
