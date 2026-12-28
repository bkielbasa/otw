//! The user interface languages (MUI) of Vista and later: the thread's
//! and the process's preferred languages a program sets, the lists the
//! resource loader goes by, and the thread's first language. The Delphi
//! run-time (Inno Setup's installers) looks up GetThreadPreferredUILanguages,
//! SetThreadPreferredUILanguages and GetThreadUILanguage at start and
//! calls them without checking for NULL (#1850).
//!
//! What each answers is what Windows answered on an English (United
//! States) system (testdata/mui1850-windows.txt, scripts/windows-oracle
//! crtlocale.c's `mui` round): the user's and the system's language is
//! en-US; a list the resource loader goes by is the thread's languages,
//! the process's, en-US and the system's last fallback "en", each once;
//! with the system fallback each is followed by its neutral language
//! ("pl-PL", "pl"). Lists are double-NUL terminated, in names ("en-US")
//! or in hexadecimal LANGIDs ("0409").

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::collections::BTreeMap;

use super::set_error;
use crate::win32::{ApiContext, GuestMemory, GuestMemoryAt};

const MUI_LANGUAGE_ID: u32 = 0x4;
const MUI_LANGUAGE_NAME: u32 = 0x8;
const MUI_MERGE_SYSTEM_FALLBACK: u32 = 0x10;
const MUI_MERGE_USER_FALLBACK: u32 = 0x20;
const MUI_THREAD_LANGUAGES: u32 = 0x40;
/// The filters SetThreadPreferredUILanguages takes with no list.
const MUI_RESET_FILTERS: u32 = 0x1;
const MUI_CONSOLE_FILTER: u32 = 0x100;
const MUI_COMPLEX_SCRIPT_FILTER: u32 = 0x200;

const ERROR_FILE_NOT_FOUND: u32 = 2;
const ERROR_GEN_FAILURE: u32 = 31;
const ERROR_NOT_SUPPORTED: u32 = 50;
const ERROR_INVALID_PARAMETER: u32 = 87;
const ERROR_INSUFFICIENT_BUFFER: u32 = 122;

/// The user's language, the system's, and the system's last fallback.
const USER_LANGUAGE: &str = "en-US";
const LAST_FALLBACK: &str = "en";
/// A thread's or a process's list keeps the first five.
const MOST: usize = 5;
/// LOCALE_CUSTOM_UNSPECIFIED: the ID of a language that has none.
const NO_ID: u16 = 0x1000;

/// The languages OTW knows the LANGID of, each a country's ("pl-PL");
/// a neutral language ("pl", 0x0015) is the primary language of one
/// (Windows' own IDs, as it gave them: testdata/mui1850-windows.txt and
/// the C run-time's `ucrt::locale`).
const IDS: &[(u16, &str)] = &[
    (0x0405, "cs-CZ"),
    (0x0407, "de-DE"),
    (0x0408, "el-GR"),
    (0x0409, "en-US"),
    (0x040C, "fr-FR"),
    (0x0411, "ja-JP"),
    (0x0415, "pl-PL"),
    (0x0419, "ru-RU"),
    (0x0422, "uk-UA"),
    (0x0C0C, "fr-CA"),
];

/// The IDs no language has (LOCALE_USER_DEFAULT, LOCALE_SYSTEM_DEFAULT,
/// LOCALE_CUSTOM_DEFAULT, LOCALE_CUSTOM_UNSPECIFIED,
/// LOCALE_CUSTOM_UI_DEFAULT): refused with ERROR_NOT_SUPPORTED.
const NOT_LANGUAGES: &[u16] = &[0x0400, 0x0800, 0x0C00, 0x1000, 0x1400];

/// The process's preferred languages and each thread's (by thread ID), by
/// name as Windows spells them.
#[derive(Debug, Default)]
pub struct Preferred {
    process: Vec<&'static str>,
    threads: BTreeMap<u32, Vec<&'static str>>,
    /// The locale each thread set itself (SetThreadLocale), by thread ID.
    locales: BTreeMap<u32, u32>,
}

/// The user's locale: a thread's until it sets its own.
const USER_LOCALE: u32 = 0x0409;

/// GetThreadLocale: the locale the thread set, else the user's (a new
/// thread starts with the user's, not its maker's).
pub fn thread_locale(ctx: &ApiContext, thread: u32) -> u32 {
    state(ctx, |preferred| preferred.locales.get(&thread).copied().unwrap_or(USER_LOCALE))
}

/// What SetThreadLocale keeps of `lcid`, None for one it refuses with
/// ERROR_INVALID_PARAMETER (#2482, measured: `resuse2483.c`). A default
/// (0, LOCALE_USER_DEFAULT, LOCALE_SYSTEM_DEFAULT, LOCALE_CUSTOM_DEFAULT,
/// LOCALE_CUSTOM_UNSPECIFIED) is the user's locale;
/// LOCALE_CUSTOM_UI_DEFAULT is refused. A language is kept as given, a
/// neutral one (0x15) and the invariant one (0x7F) too. Refused: a
/// primary language Windows has none of (0x1234, 0x3FF), and a sort the
/// language has not (0x20409, 0x10415; German's phone book sort 0x10407
/// is kept, the one measured: any other is refused here).
pub fn locale_kept(lcid: u32) -> Option<u32> {
    let (language, sort) = (lcid as u16, lcid >> 16);
    match (language, sort) {
        (0 | 0x0400 | 0x0800 | 0x0C00 | 0x1000, 0) => Some(USER_LOCALE),
        (0x1400, _) => None,
        (0x0407, 1) => Some(lcid),
        (_, 0) if language & 0x3FF < 0x200 => Some(lcid),
        _ => None,
    }
}

pub fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "GetThreadUILanguage" | "GetThreadLocale" => 0,
        "SetThreadUILanguage" | "SetThreadLocale" => 1,
        "SetThreadPreferredUILanguages" | "SetProcessPreferredUILanguages" => 3,
        "GetThreadPreferredUILanguages" | "GetProcessPreferredUILanguages" | "GetUserPreferredUILanguages"
        | "GetSystemPreferredUILanguages" | "GetUserDefaultPreferredUILanguages" => 4,
        _ => return None,
    })
}

/// A language's name as Windows spells it, if Windows knows it.
fn known(name: &str) -> Option<&'static str> {
    super::nls::known_locale_name(name)
}

/// The neutral language of `name` ("pl" of "pl-PL"), if it is not one.
fn neutral(name: &'static str) -> Option<&'static str> {
    let (language, _) = name.split_once('-')?;
    known(language)
}

/// A language's LANGID: its own, its country's primary language's for a
/// neutral one, or LOCALE_CUSTOM_UNSPECIFIED when OTW knows none.
pub fn language_id(name: &str) -> u16 {
    if let Some(&(id, _)) = IDS.iter().find(|(_, known)| known.eq_ignore_ascii_case(name)) {
        return id;
    }
    IDS.iter()
        .find(|(_, known)| known.split('-').next().is_some_and(|language| language.eq_ignore_ascii_case(name)))
        .map_or(NO_ID, |&(id, _)| id & 0x3FF)
}

/// The language of a LANGID: a country's, or a neutral one by its primary
/// language.
pub fn language_of_id(id: u16) -> Option<&'static str> {
    if let Some(&(_, name)) = IDS.iter().find(|&&(known, _)| known == id) {
        return Some(name);
    }
    IDS.iter().find(|&&(known, _)| id != 0 && known & 0x3FF == id).and_then(|&(_, name)| neutral(name))
}

/// One entry of a list a program gives: the language, or the error it is
/// (ERROR_NOT_SUPPORTED for an ID no language has, else
/// ERROR_GEN_FAILURE).
fn parse(entry: &str, by_id: bool) -> Result<&'static str, u32> {
    if !by_id {
        return known(entry).ok_or(ERROR_GEN_FAILURE);
    }
    let id = (entry.len() == 4).then(|| u16::from_str_radix(entry, 16).ok()).flatten().ok_or(ERROR_GEN_FAILURE)?;
    if NOT_LANGUAGES.contains(&id) {
        return Err(ERROR_NOT_SUPPORTED);
    }
    language_of_id(id).ok_or(ERROR_GEN_FAILURE)
}

/// The entries of a double-NUL terminated list.
/// (Every address in this file is whole: a 64-bit program's lists, outs
/// and buffers above 4 GiB were read and written at their low halves,
/// #2028.)
fn entries(memory: &mut dyn GuestMemory, mut va: u64) -> Vec<String> {
    let mut list = Vec::new();
    loop {
        let units = crate::win32::unicode::read_wstr_at(memory, va);
        if units.is_empty() || list.len() >= 64 {
            return list;
        }
        va = va.wrapping_add(units.len() as u64 * 2 + 2);
        list.push(String::from_utf16_lossy(&units));
    }
}

/// The languages of a list a program sets: the known ones, each once, the
/// first five; or the error when none is a language.
pub fn languages(list: &[String], by_id: bool) -> Result<Vec<&'static str>, u32> {
    let mut set: Vec<&'static str> = Vec::new();
    let mut error = ERROR_GEN_FAILURE;
    for entry in list {
        match parse(entry, by_id) {
            Ok(name) if !set.contains(&name) => set.push(name),
            Ok(_) => {}
            Err(code) => error = code,
        }
    }
    set.truncate(MOST);
    if set.is_empty() { Err(error) } else { Ok(set) }
}

fn push(list: &mut Vec<&'static str>, name: &'static str) {
    if !list.contains(&name) {
        list.push(name);
    }
}

/// The list the resource loader goes by: the thread's, the process's, the
/// user's, the system's last fallback, each once; with `fallbacks`, each
/// followed by its neutral language.
pub fn merged(thread: &[&'static str], process: &[&'static str], fallbacks: bool) -> Vec<&'static str> {
    let mut list = Vec::new();
    let system: Vec<&'static str> = [USER_LANGUAGE, LAST_FALLBACK].into_iter().filter_map(known).collect();
    for &name in thread.iter().chain(process).chain(&system) {
        push(&mut list, name);
        if fallbacks {
            if let Some(parent) = neutral(name) {
                push(&mut list, parent);
            }
        }
    }
    list
}

/// A list as the Get functions write it: each entry and its NUL, then
/// one more NUL (an empty list is two).
pub fn units(list: &[&'static str], by_id: bool) -> Vec<u16> {
    let mut units = Vec::new();
    for name in list {
        if by_id {
            units.extend(format!("{:04X}", language_id(name)).encode_utf16());
        } else {
            units.extend(name.encode_utf16());
        }
        units.push(0);
    }
    if list.is_empty() {
        units.push(0);
    }
    units.push(0);
    units
}

/// The format flags: by ID or by name (the default); both is no format.
fn format(flags: u32) -> Option<bool> {
    match (flags & MUI_LANGUAGE_ID != 0, flags & MUI_LANGUAGE_NAME != 0) {
        (true, true) => None,
        (by_id, _) => Some(by_id),
    }
}

/// A Get function's answer: (flags, &count, buffer, &size) with the list
/// in both formats. An empty process list leaves the count as it was.
fn give(ctx: &ApiContext, memory: &mut dyn GuestMemory, a: [u64; 4], list: Option<Vec<&'static str>>, count_empty: bool) -> u64 {
    let [flags, count_at, buffer, size_at] = a;
    let fail = |memory: &mut dyn GuestMemory, code: u32, capacity: u32| {
        // A buffer given starts with an empty list (two NULs, as far as
        // it reaches).
        if buffer != 0 {
            let _ = memory.write_bytes_at(buffer, &[0u8; 4][..(capacity.min(2) * 2) as usize]);
        }
        set_error(ctx, code);
        0
    };
    let capacity = if size_at == 0 { 0 } else { memory.read_u32_at(size_at).unwrap_or(0) };
    let (Some(list), Some(by_id)) = (list, format(flags as u32)) else {
        return fail(memory, ERROR_INVALID_PARAMETER, capacity);
    };
    if buffer == 0 && capacity != 0 {
        return fail(memory, ERROR_INVALID_PARAMETER, capacity);
    }
    let units = units(&list, by_id);
    if count_at != 0 && (!list.is_empty() || count_empty) {
        let _ = memory.write_u32_at(count_at, list.len() as u32);
    }
    if size_at != 0 {
        let _ = memory.write_u32_at(size_at, units.len() as u32);
    }
    if buffer == 0 {
        return 1;
    }
    if capacity < units.len() as u32 {
        // The entries that fit with a NUL after them were copied before
        // the list was found too long (Windows' own order).
        let mut at = 0;
        for entry in units.split_inclusive(|&unit| unit == 0) {
            if at + entry.len() as u32 + 1 > capacity || entry.len() < 2 {
                break;
            }
            crate::win32::unicode::write_wide_at(memory, buffer + u64::from(at) * 2, entry, false);
            at += entry.len() as u32;
        }
        return fail(memory, ERROR_INSUFFICIENT_BUFFER, capacity);
    }
    crate::win32::unicode::write_wide_at(memory, buffer, &units, false);
    1
}

fn state<R>(ctx: &ApiContext, f: impl FnOnce(&mut Preferred) -> R) -> R {
    f(ctx.shared.borrow_mut().ext.get_mut::<Preferred>())
}

/// The calling thread's preferred languages and the process's.
fn lists(ctx: &ApiContext, thread: u32) -> (Vec<&'static str>, Vec<&'static str>) {
    state(ctx, |preferred| (preferred.threads.get(&thread).cloned().unwrap_or_default(), preferred.process.clone()))
}

/// The languages the resource loader goes by for `thread`, in order: its
/// own, the process's and the user's, each followed by its neutral
/// language (`resfind`, #2450).
pub fn resource_languages(ctx: &ApiContext, thread: u32) -> Vec<&'static str> {
    let (own, process) = lists(ctx, thread);
    merged(&own, &process, true)
}

/// The languages OTW knows the LANGID of.
pub fn known_languages() -> impl Iterator<Item = &'static str> {
    IDS.iter().map(|&(_, name)| name)
}

/// GetThreadUILanguage: the first language of the thread's list.
pub fn thread_ui_language(ctx: &ApiContext, thread: u32) -> u16 {
    let (own, process) = lists(ctx, thread);
    merged(&own, &process, false).first().map_or(0x0409, |name| language_id(name))
}

/// Set*PreferredUILanguages(flags, list, &count) of the thread (Some) or
/// the process (None).
fn set(ctx: &ApiContext, memory: &mut dyn GuestMemory, thread: Option<u32>, a: [u64; 3]) -> u64 {
    let [flags, buffer, count_at] = a;
    let flags = flags as u32;
    let filters = flags & (MUI_RESET_FILTERS | MUI_CONSOLE_FILTER | MUI_COMPLEX_SCRIPT_FILTER);
    if filters != 0 {
        // A thread's filters (for the console) leave its list; a list
        // with them, or a process's filter, is wrong.
        if thread.is_none() || buffer != 0 {
            set_error(ctx, ERROR_INVALID_PARAMETER);
            return 0;
        }
        return 1;
    }
    let Some(by_id) = format(flags) else {
        set_error(ctx, ERROR_INVALID_PARAMETER);
        return 0;
    };
    let list = if buffer == 0 { Vec::new() } else { entries(memory, buffer) };
    let chosen = if list.is_empty() {
        // No list (or an empty one) clears it; the count stays.
        Vec::new()
    } else {
        match languages(&list, by_id) {
            Ok(chosen) => {
                if count_at != 0 {
                    let _ = memory.write_u32_at(count_at, chosen.len() as u32);
                }
                chosen
            }
            Err(code) => {
                set_error(ctx, code);
                return 0;
            }
        }
    };
    state(ctx, |preferred| match thread {
        Some(thread) if chosen.is_empty() => {
            preferred.threads.remove(&thread);
        }
        Some(thread) => {
            preferred.threads.insert(thread, chosen);
        }
        None => preferred.process = chosen,
    });
    1
}

pub fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &[u64]) -> Option<u64> {
    let p = |i: usize| a[i] as u32;
    let thread = memory.current_thread();
    Some(match name {
        "GetThreadLocale" => u64::from(thread_locale(ctx, thread)),
        // (LCID): the thread's own from now on; its UI language is not
        // changed by it.
        "SetThreadLocale" => match locale_kept(p(0)) {
            Some(lcid) => {
                state(ctx, |preferred| preferred.locales.insert(thread, lcid));
                1
            }
            None => {
                set_error(ctx, ERROR_INVALID_PARAMETER);
                0
            }
        },
        "GetThreadUILanguage" => u64::from(thread_ui_language(ctx, thread)),
        // (LANGID): the thread's one language, its ID back; 0 picks the
        // console's (the thread's first, on an English system); what is
        // no language leaves the list and gives the thread's first back.
        "SetThreadUILanguage" => {
            let id = p(0) as u16;
            if id != 0 {
                match language_of_id(id) {
                    Some(name) if !NOT_LANGUAGES.contains(&id) => {
                        state(ctx, |preferred| preferred.threads.insert(thread, vec![name]));
                        return Some(u64::from(id));
                    }
                    _ => set_error(ctx, if NOT_LANGUAGES.contains(&id) { ERROR_NOT_SUPPORTED } else { ERROR_FILE_NOT_FOUND }),
                }
            }
            u64::from(thread_ui_language(ctx, thread))
        }
        "SetThreadPreferredUILanguages" => set(ctx, memory, Some(thread), [a[0], a[1], a[2]]),
        "SetProcessPreferredUILanguages" => set(ctx, memory, None, [a[0], a[1], a[2]]),
        // (flags, &count, buffer, &size)
        "GetThreadPreferredUILanguages" => {
            let flags = p(0);
            let (own, process) = lists(ctx, thread);
            let fallbacks = flags & (MUI_MERGE_SYSTEM_FALLBACK | MUI_MERGE_USER_FALLBACK);
            let list = if flags & MUI_THREAD_LANGUAGES != 0 {
                (fallbacks == 0).then_some(own)
            } else {
                Some(merged(&own, &process, flags & MUI_MERGE_SYSTEM_FALLBACK != 0))
            };
            give(ctx, memory, [u64::from(flags), a[1], a[2], a[3]], list, true)
        }
        "GetProcessPreferredUILanguages" => {
            let (_, process) = lists(ctx, thread);
            give(ctx, memory, [a[0], a[1], a[2], a[3]], Some(process), false)
        }
        "GetUserPreferredUILanguages" | "GetSystemPreferredUILanguages" | "GetUserDefaultPreferredUILanguages" => {
            let user = known(USER_LANGUAGE).into_iter().collect();
            give(ctx, memory, [a[0], a[1], a[2], a[3]], Some(user), true)
        }
        _ => return None,
    })
}

#[cfg(test)]
#[path = "mui_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "mui_high_tests.rs"]
mod high_tests;
