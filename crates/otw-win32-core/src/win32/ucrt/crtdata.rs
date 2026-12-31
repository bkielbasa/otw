//! The rest of the variables MSVCRT.DLL exports (#2256), as Windows
//! answered `crt2256.c` (testdata/crt2256-windows.txt, `data`):
//!
//! - `_iob` is the array `__iob_func()` gives: a program that imports it
//!   by name passes `&_iob[1]` for `stdout`.
//! - `_timezone`, `_daylight`, `_dstbias` and `_tzname` hold the zone.
//!   (Windows starts with the Pacific zone and has the system's from the
//!   first `_tzset`; OTW has the system's from the start.)
//! - `_ctype` is the "C" locale's table of character types, one entry for
//!   EOF first, whatever the locale. `_pctype` points at entry 0 of the
//!   table of the locale setlocale chose, and so does `__pctype_func()`.
//!   `_wctype` and `_pwctype` are the same for wide characters, the same
//!   in every locale.
//! - `__lc_codepage`, `__lc_collate_cp` and `__mb_cur_max` follow
//!   setlocale (0, 0 and 1 in "C"), `__lc_handle` has the language of
//!   each category, the first (LC_ALL) always 0.
//! - `_mbcasemap` has each letter of code page 1252 in its other case,
//!   a lowercase letter with no other as itself, and 0 for the rest.
//! - `_HUGE` is infinity, `_fileinfo` -1 until `_set_fileinfo`,
//!   `_aexit_rtn` the address of `_exit`; `__setlc_active` and
//!   `__unguarded_readlc_active` are 0.
//!
//! A program that imports one by name has its room from the loader
//! (`msvcrt::data_import`), [`adopt`]ed at its first call; else it is
//! made when first asked for (GetProcAddress, `__p__timezone`).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

/// The room variable `name` needs; `None`: not one of these.
pub(crate) fn size(name: &str) -> Option<u32> {
    Some(match name {
        // (20 `FILE`s of a 64-bit program.)
        "_iob" => 960,
        "_ctype" | "_wctype" => 514,
        "_mbcasemap" => 256,
        "__lc_handle" => 24,
        "_tzname" => 16,
        "_HUGE" | "_pctype" | "_pwctype" | "_aexit_rtn" => 8,
        "_timezone" | "_daylight" | "_dstbias" | "_fileinfo" | "__lc_codepage" | "__lc_collate_cp" | "__setlc_active"
        | "__unguarded_readlc_active" => 4,
        _ => return None,
    })
}

/// Every one of them.
pub(crate) const NAMES: [&str; 18] = [
    "_iob", "_ctype", "_wctype", "_mbcasemap", "__lc_handle", "_tzname", "_HUGE", "_pctype", "_pwctype", "_aexit_rtn",
    "_timezone", "_daylight", "_dstbias", "_fileinfo", "__lc_codepage", "__lc_collate_cp", "__setlc_active",
    "__unguarded_readlc_active",
];

/// The key its address is kept under (the zone's are `time`'s).
fn key(name: &str) -> String {
    match name {
        "_iob" => "msvcrt_iob".into(),
        "_tzname" => "tzname".into(),
        "_timezone" | "_daylight" | "_dstbias" => format!("_{name}"),
        _ => format!("data:{name}"),
    }
}

/// The block at `at` is variable `name` from now on.
pub(crate) fn adopt(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, at: u32) {
    if name == "_iob" {
        return io::adopt_iob(ctx, memory, at);
    }
    state(ctx, |s| s.statics.insert(key(name), at));
    fill(ctx, memory, name, at);
}

/// The address of variable `name`. (32-bit MSVCRT's `__p__amblksiz()`
/// gives one of `_amblksiz`, 0, which itself is not exported.)
pub(crate) fn address(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str) -> Option<u32> {
    if let Some(at) = state(ctx, |s| s.statics.get(&key(name)).copied()) {
        return Some(at);
    }
    if name == "_iob" {
        return Some(msvcrt_iob(ctx, memory));
    }
    let size = if name == "_amblksiz" { 4 } else { size(name)? };
    let at = static_block(ctx, memory, &key(name), size);
    fill(ctx, memory, name, at);
    Some(at)
}

fn words(units: impl Iterator<Item = u16>) -> Vec<u8> {
    units.flat_map(u16::to_le_bytes).collect()
}

fn fill(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, at: u32) {
    match name {
        "_timezone" | "_daylight" | "_dstbias" | "_tzname" => set_zone_variables(ctx, memory),
        "_HUGE" => {
            let _ = memory.write_bytes(at, &f64::INFINITY.to_le_bytes());
        }
        "_fileinfo" => {
            let _ = memory.write_u32(at, u32::MAX);
        }
        "_ctype" => {
            // (The letters without 0x100, which only a named locale's has.)
            let table = words([0].into_iter().chain((0..256).map(|c| chars::isctype(c, 0xFFFF) as u16)));
            let _ = memory.write_bytes(at, &table);
        }
        "_wctype" => {
            let _ = memory.write_bytes(at, &wide_table(true));
        }
        "_pwctype" => {
            if let Some(table) = address(ctx, memory, "_wctype") {
                let _ = memory.write_ptr(at, u64::from(table) + 2);
            }
        }
        "_mbcasemap" => {
            let _ = memory.write_bytes(at, &case_map());
        }
        "_aexit_rtn" => {
            let name = scratch(ctx, 16);
            let _ = memory.write_bytes(name, b"msvcrt.dll\0");
            let module = win32(ctx, memory, "KERNEL32.dll", "GetModuleHandleA", &[name]);
            let _ = memory.write_bytes(name, b"_exit\0");
            let exit = if module == 0 { 0 } else { win32(ctx, memory, "KERNEL32.dll", "GetProcAddress", &[module, name]) };
            release_scratch(ctx, name);
            let _ = memory.write_ptr(at, exit.into());
        }
        _ => locale_variables(ctx, memory),
    }
}

/// `_wctype`: the entry for EOF, then U+0000 to U+00FF.
fn wide_table(msvcrt: bool) -> Vec<u8> {
    let classes = if msvcrt { msvcrt_classes } else { wctype::classes };
    words([0].into_iter().chain((0..=255).map(classes)))
}

/// The classes of `unit` to MSVCRT.DLL, whose table is an older one than
/// the UCRT's: the tab and the no-break space are blanks, U+0085 no
/// space, the soft hyphen no control character, and "ª", "º" and "µ"
/// signs, not letters.
pub(crate) fn msvcrt_classes(unit: u16) -> u16 {
    match unit {
        0x09 => wctype::CONTROL | wctype::SPACE | wctype::BLANK,
        0x85 => wctype::CONTROL,
        0xA0 => wctype::SPACE | wctype::BLANK,
        0xAA | 0xAD | 0xB5 | 0xBA => wctype::PUNCT,
        _ => wctype::classes(unit),
    }
}

/// `_mbcasemap`.
fn case_map() -> Vec<u8> {
    let (lower, upper) = locinfo::case_maps(1252);
    (0..=255u8)
        .map(|b| {
            let (low, up) = (lower[usize::from(b)], upper[usize::from(b)]);
            let unit = unicode::cp_to_wide(1252, &[b]).first().copied().unwrap_or(0);
            match () {
                () if low != b => low,
                () if up != b => up,
                // ("ª", "º", "µ", "ß", "ƒ".)
                () if wctype::classes(unit) & wctype::LOWER != 0 => b,
                () => 0,
            }
        })
        .collect()
}

/// `__pwctype_func()`: entry 0 of the wide table.
pub(super) fn wide_types(ctx: &ApiContext, memory: &mut dyn GuestMemory) -> u64 {
    if invalid::is_msvcrt(ctx, memory) {
        return address(ctx, memory, "_wctype").map_or(0, |at| u64::from(at) + 2);
    }
    let made = state(ctx, |s| s.statics.contains_key("pwctype"));
    let at = static_block(ctx, memory, "pwctype", 514);
    if !made {
        let _ = memory.write_bytes(at, &wide_table(false));
    }
    u64::from(at) + 2
}

/// The code page a locale converts in, 0 for "C".
pub(super) fn page(ctype: locale::Ctype) -> u32 {
    match ctype {
        locale::Ctype::C => 0,
        locale::Ctype::CodePage(page) => page,
        locale::Ctype::Utf8 => 65001,
    }
}

/// The code page of LC_COLLATE in `locales`, 0 for "C".
pub(super) fn collation_page(locales: &locale::Locales) -> u32 {
    locale::create(0, &locales.names()[0]).map_or(0, page)
}

/// What `_pctype` holds in the locale setlocale chose.
pub(super) fn types(ctx: &ApiContext, memory: &mut dyn GuestMemory) -> u64 {
    let page = page(crt_ctype(ctx, memory));
    types_in(ctx, memory, page)
}

/// Entry 0 of the character-type table of code page `page` (0: "C"'s).
/// It stays where it is: a program may hold it over a setlocale.
pub(super) fn types_in(ctx: &ApiContext, memory: &mut dyn GuestMemory, page: u32) -> u64 {
    if page == 0 {
        return locinfo::plain_types(ctx, memory);
    }
    let key = format!("pctype:{page}");
    if let Some(at) = state(ctx, |s| s.statics.get(&key).copied()) {
        return u64::from(at) + 2;
    }
    let table = locinfo::type_table(page);
    let at = static_block(ctx, memory, &key, table.len() as u32);
    let _ = memory.write_bytes(at, &table);
    u64::from(at) + 2
}

/// Write the variables that follow setlocale, those the program has
/// asked for: the process's locale, whatever a thread has of its own.
pub(crate) fn locale_variables(ctx: &ApiContext, memory: &mut dyn GuestMemory) {
    let at = |name: &str| state(ctx, |s| s.statics.get(&key(name)).copied());
    let shared = state(ctx, |s| s.locales.shared().clone());
    let (names, ctype) = (shared.names(), shared.ctype());
    if let Some(at) = at("__lc_codepage") {
        let _ = memory.write_u32(at, page(ctype));
    }
    if let Some(at) = at("__lc_collate_cp") {
        let _ = memory.write_u32(at, collation_page(&shared));
    }
    if let Some(at) = at("__lc_handle") {
        for (index, name) in names.iter().enumerate() {
            let _ = memory.write_u32(at + 4 * (index as u32 + 1), locale::langid_of(name).unwrap_or(0));
        }
    }
    if let Some(at) = at("_pctype") {
        let table = types_in(ctx, memory, page(ctype));
        let _ = memory.write_ptr(at, table);
    }
    // (The loader's, or the one GetProcAddress gave.)
    let native = ctx.shared.borrow().native_thunks.get("MSVCRT.dll!__mb_cur_max").copied();
    for at in [ctx.builtin.get("__variable___mb_cur_max").copied(), native].into_iter().flatten() {
        let _ = memory.write_u32(at, ctype.max_bytes());
    }
}

pub(super) fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "__pwctype_func" => 0,
        "_get_fileinfo" | "_set_fileinfo" => 1,
        _ => return None,
    })
}

pub(super) fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &[u64]) -> Option<ApiOutcome> {
    let count = arg_count(name)?;
    let value = a.first().copied().unwrap_or(0);
    let ok = |value: u64| Some(ApiOutcome::wide(value, count));
    if name == "__pwctype_func" {
        return ok(wide_types(ctx, memory));
    }
    let at = address(ctx, memory, "_fileinfo")?;
    if name == "_get_fileinfo" {
        if value == 0 {
            return ok(EINVAL.into());
        }
        let now = memory.read_u32(at).unwrap_or(0);
        let _ = memory.write_bytes_at(value, &now.to_le_bytes());
    } else {
        let _ = memory.write_u32(at, value as u32);
    }
    ok(0)
}
