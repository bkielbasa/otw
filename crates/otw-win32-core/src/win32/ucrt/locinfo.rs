//! What a `_locale_t` of MSVCRT.DLL points at (#2329): programs built
//! against its headers read the locale's fields themselves
//! (`locale->locinfo->lc_codepage`, `->mb_cur_max`, `->pctype`), and a
//! locale that was an empty block sent them to address 0.
//!
//! As Windows answered `cxx2327.c` (testdata/crt2329-windows-x64.txt and
//! -x86, `locale` and `tnames`):
//!
//! - A locale is two pointers, `locinfo` and `mbcinfo`.
//! - `locinfo` (216 bytes in a 32-bit program, 352 in a 64-bit one): a
//!   count of its users, the code page and the collation's, a handle and
//!   an id (language, country, code page) per category, the categories'
//!   names with their own counts, `lc_clike`, `mb_cur_max`, the counts
//!   of the lconv's parts, the lconv, the character-type table with its
//!   count and the pointer one entry into it (`pctype`), the lower- and
//!   upper-case maps, and the time names.
//! - The "C" locale: code pages 0, handles and ids 0, categories 1 to 5
//!   named "C" with no counts, `lc_clike` 1, `mb_cur_max` 1, no counts
//!   of the lconv's parts, `localeconv`'s lconv, no table of its own
//!   (`pctype` is `__pctype_func`'s), maps that change the ASCII letters
//!   alone, and the time names `_Gettnames` gives.
//! - `_get_current_locale` gives a new object each time and the same
//!   `locinfo`, whose count goes up by one (3 at the first, 4 at the
//!   second; `_free_locale` takes it back to 3), a named locale's too
//!   (`loc2390.c`); `_create_locale`'s has its own with a count of 1.
//! - A named locale ("English_United States.1252", "Japanese_Japan.932"):
//!   the code page in both, the LANGID as each category's handle and as
//!   its id's language and country, the name with a count, `lc_clike` 1,
//!   `mb_cur_max` 1 or 2, counts of the lconv's parts, an lconv of its
//!   own, a table of its own (`pctype` one entry in; 'A' is 0x381 and a
//!   space 0x248: 0x200 for every character there is, 0x100 for a
//!   letter), maps for the code page's letters (0xC0 and 0xE0 in 1252; a
//!   space for a lead byte), and "h:mm:ss tt" as English's time format.
//! - `mbcinfo` (544 bytes): a count, the multibyte code page (the
//!   process's, 1252, in the current locale; 0 in a created "C"; the
//!   locale's otherwise), whether it has lead bytes, 932's LCID (0x411)
//!   and its full-width letter ranges (0x8260, 0x8279, 0x21), the
//!   `_mbctype` table at 28 and the case map at 285 ('A' gives 'a').
//! - `_Gettnames` gives one malloc block each time (619 bytes, 967 in a
//!   64-bit program): 43 pointers to the names (the days short and long
//!   by turns, the months likewise, AM, PM, "MM/dd/yy",
//!   "dddd, MMMM dd, yyyy", "HH:mm:ss"), 0x409, 1, 1, 43 more pointers,
//!   to the same texts in UTF-16, then the names themselves. In a named
//!   LC_TIME it is the language's: its LANGID, 1, 2, and for English
//!   "M/d/yyyy", "dddd, MMMM d, yyyy" and "h:mm:ss tt" (`loc2390.c`).
//!
//! Not Windows': another language's day and month names and formats are
//! English's and "C"'s here (#2604). Not measured: the third number in a
//! named locale's `locinfo`, and whether its lconv is localeconv's.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use super::chars;

/// The keys (`statics`) of the `locinfo`s that every
/// `_get_current_locale` shares (with the categories' names after it: one
/// for each choice of locales, kept) and of the `mbcinfo`.
const CURRENT: &str = "msvcrt locinfo";
const CURRENT_MBC: &str = "msvcrt mbcinfo";
/// English's LANGID.
const ENGLISH: u32 = 0x409;
/// A `locinfo`'s count of users before any locale object has it.
const USERS_AT_REST: u32 = 2;

/// The names `_Gettnames` gives with an LC_TIME of `langid` (None: "C"),
/// in its order.
fn names(langid: Option<u32>) -> Vec<String> {
    let formats = match langid {
        Some(ENGLISH) => ["M/d/yyyy", "dddd, MMMM d, yyyy", "h:mm:ss tt"],
        _ => ["MM/dd/yy", "dddd, MMMM dd, yyyy", "HH:mm:ss"],
    };
    let mut all: Vec<String> = Vec::new();
    all.extend(time::DAYS.iter().map(|d| d[..3].to_string()));
    all.extend(time::DAYS.iter().map(|d| d.to_string()));
    all.extend(time::MONTHS.iter().map(|m| m[..3].to_string()));
    all.extend(time::MONTHS.iter().map(|m| m.to_string()));
    all.extend(["AM", "PM"].into_iter().chain(formats).map(String::from));
    all
}

/// The order the names lie in after the pointers: a day's short name,
/// then its long one; the months likewise; then the rest.
fn stored() -> Vec<usize> {
    let mut order = Vec::new();
    for day in 0..7 {
        order.extend([day, 7 + day]);
    }
    for month in 0..12 {
        order.extend([14 + month, 26 + month]);
    }
    order.extend(38..43);
    order
}

/// The bytes of a `_Gettnames` block that will lie at `at`, with LC_TIME
/// `time` and `third` as the last of its numbers.
pub(super) fn tnames_bytes(ctx: &ApiContext, memory: &mut dyn GuestMemory, at: u32, time: &str, third: u32) -> Vec<u8> {
    let p = memory.ptr_size() as usize;
    let langid = locale::langid_of(time);
    let all = names(langid);
    let header = 43 * p + 12 + (if p == 8 { 4 } else { 0 }) + 43 * p;
    let mut places = vec![0u32; 43];
    let mut text = Vec::new();
    for index in stored() {
        places[index] = at + (header + text.len()) as u32;
        text.extend(all[index].bytes().chain([0]));
    }
    let word = |value: u32| if p == 8 { u64::from(value).to_le_bytes().to_vec() } else { value.to_le_bytes().to_vec() };
    let mut bytes = Vec::new();
    for place in &places {
        bytes.extend(word(*place));
    }
    for number in [langid.unwrap_or(ENGLISH), 1, third] {
        bytes.extend(number.to_le_bytes());
    }
    bytes.resize(43 * p + 12 + (if p == 8 { 4 } else { 0 }), 0);
    for name in &all {
        let units: Vec<u16> = name.encode_utf16().collect();
        bytes.extend(word(static_wstr(ctx, memory, &units)));
    }
    bytes.extend(text);
    bytes
}

/// MSVCRT's `_Gettnames()`: a block of the heap, the caller's to free.
pub(crate) fn msvcrt_gettnames(ctx: &ApiContext, memory: &mut dyn GuestMemory) -> u32 {
    let thread = memory.current_thread();
    let time = state(ctx, |s| s.locales.of(thread).names()[4].clone());
    let third = if time == "C" { 1 } else { 2 };
    let size = tnames_bytes(ctx, memory, 0, &time, third).len();
    let block = alloc_grow(ctx, memory, size as u64);
    if block != 0 {
        let bytes = tnames_bytes(ctx, memory, block, &time, third);
        let _ = memory.write_bytes(block, &bytes);
    }
    block
}

/// A block of the heap holding `bytes`, one of a locale's `own`.
fn put(ctx: &ApiContext, memory: &mut dyn GuestMemory, own: &mut Vec<u32>, bytes: &[u8]) -> u32 {
    let block = alloc(ctx, bytes.len() as u64);
    let _ = memory.write_bytes(block, bytes);
    own.push(block);
    block
}

/// The lower- and upper-case maps of `page` (0: the "C" locale's, the
/// ASCII letters alone). A letter whose other case the page has not is
/// that one's best fit, or '?' ("ù" is 'U' in 437, "Γ" '?'), and a lead
/// byte a space (`loc2390.c`).
pub(super) fn case_maps(page: u32) -> (Vec<u8>, Vec<u8>) {
    (0..=255u8).map(|b| case_of(page, b)).unzip()
}

/// Byte `b`'s entries of [`case_maps`].
pub(super) fn case_of(page: u32, b: u8) -> (u8, u8) {
    // Letters Windows' C runtimes know no uppercase of: ƒ, µ, ı and ς.
    const NO_UPPER: [u16; 4] = [0x192, 0xB5, 0x131, 0x3C2];
    if b < 0x80 || page == 0 {
        return (b.to_ascii_lowercase(), b.to_ascii_uppercase());
    }
    if mbcs::lead(page, b) {
        return (b' ', b' ');
    }
    // (No other byte above ASCII has a case in a multibyte page.)
    if page == 65001 || unicode::dbcs(page).is_some() {
        return (b, b);
    }
    let [unit] = unicode::cp_to_wide(page, &[b])[..] else { return (b, b) };
    let other = |mapped: u16| if mapped == unit { b } else { unicode::wide_to_cp(page, &[mapped]).first().copied().unwrap_or(b) };
    (other(lower_unit(unit)), if NO_UPPER.contains(&unit) { b } else { other(upper_unit(unit)) })
}

/// Whether byte 0xFF is a character of single-byte code page `page` (1253
/// has none there).
pub(super) fn has_top_character(page: u32) -> bool {
    page != 0 && page != 65001 && unicode::dbcs(page).is_none() && !unicode::cp_refuses(page, 0xFF)
}

/// Entry 0 of the "C" locale's character-type table, made once.
pub(super) fn plain_types(ctx: &ApiContext, memory: &mut dyn GuestMemory) -> u64 {
    let made = state(ctx, |s| s.statics.contains_key("pctype"));
    let table = static_block(ctx, memory, "pctype", 258 * 2);
    if !made {
        // (Letters are upper or lower only: _ALPHA's 0x100 is a named
        // locale's, #2388.)
        let classes = (0..256).map(|c| chars::isctype(c, 0xFFFF) as u16);
        let bytes: Vec<u8> = [0].into_iter().chain(classes).flat_map(u16::to_le_bytes).collect();
        let _ = memory.write_bytes(table, &bytes);
    }
    u64::from(table) + 2
}

/// A named locale's character-type table: 257 entries, the one before
/// the first for EOF. (A lead byte is 0x8000 alone: `crt2256.c`, .932.)
pub(super) fn type_table(page: u32) -> Vec<u8> {
    [0u8; 2].into_iter().chain((0..=255u8).flat_map(|byte| type_of(page, byte).to_le_bytes())).collect()
}

/// The entry of `byte` in it: the classes of the character it is in
/// `page` ("²" is a digit in 1252), and that there is one. (UTF-8's bytes
/// above ASCII are no characters: those that start one are 0x8000, the
/// others 0, `loc2390.c`.)
pub(super) fn type_of(page: u32, byte: u8) -> u16 {
    const DEFINED: u16 = 0x200;
    const LEAD: u16 = 0x8000;
    if page == 65001 && byte >= 0x80 {
        return if matches!(byte, 0xC2..=0xF4) { LEAD } else { 0 };
    }
    if mbcs::lead(page, byte) {
        return LEAD;
    }
    let unit = unicode::dbcs(page).map_or_else(|| unicode::cp_unit(page, byte), |table| table.single[usize::from(byte)]);
    // (Tab and the no-break space are blanks to print here.)
    let blank = if matches!(unit, 9 | 0xA0) { wctype::BLANK } else { 0 };
    DEFINED | wctype::classes(unit) | blank
}

/// The `mbcinfo` of multibyte code page `page`, with `users`.
fn mbcinfo(page: u32, users: u32) -> Vec<u8> {
    let mut bytes = vec![0u8; 544];
    bytes[0..4].copy_from_slice(&users.to_le_bytes());
    bytes[4..8].copy_from_slice(&page.to_le_bytes());
    let double = (0x80..=0xFFu8).any(|b| mbcs::lead(page, b));
    bytes[8..12].copy_from_slice(&u32::from(double).to_le_bytes());
    if page == 932 {
        bytes[12..16].copy_from_slice(&0x411u32.to_le_bytes());
        for (index, value) in [0x8260u16, 0x8279, 0x21].into_iter().enumerate() {
            bytes[16 + 2 * index..18 + 2 * index].copy_from_slice(&value.to_le_bytes());
        }
    }
    bytes[28..285].copy_from_slice(&mbcs::table(page));
    for b in 0..=255u8 {
        bytes[285 + b as usize] = match b {
            b'A'..=b'Z' => b.to_ascii_lowercase(),
            b'a'..=b'z' => b.to_ascii_uppercase(),
            _ => 0,
        };
    }
    bytes
}

/// The `locinfo` of `locales`, its blocks added to `own`. (`current`: the
/// one the current locale's objects share, whose type table is
/// `__pctype_func()`'s.)
fn locinfo(ctx: &ApiContext, memory: &mut dyn GuestMemory, locales: &locale::Locales, current: bool, own: &mut Vec<u32>) -> u32 {
    let p = memory.ptr_size();
    let (names, ctype) = (locales.names(), locales.ctype());
    let size = 72 + 24 * p + 8 + 10 * p;
    let block = put(ctx, memory, own, &vec![0; size as usize]);
    let page = crtdata::page(ctype);
    let _ = memory.write_u32(block, if current { USERS_AT_REST } else { 1 });
    let _ = memory.write_u32(block + 4, page);
    let _ = memory.write_u32(block + 8, crtdata::collation_page(locales));
    for (index, name) in names.iter().enumerate() {
        let category = index as u32 + 1;
        let entry = block + 72 + category * 4 * p;
        let text = put(ctx, memory, own, &name.bytes().chain([0]).collect::<Vec<u8>>());
        let _ = memory.write_ptr(entry, u64::from(text));
        let Some(langid) = locale::langid_of(name) else { continue };
        let _ = memory.write_u32(block + 12 + category * 4, langid);
        let id = block + 36 + category * 6;
        let page = locale::create(0, name).map_or(page, crtdata::page);
        let _ = memory.write_bytes(id, &[(langid as u16).to_le_bytes(), (langid as u16).to_le_bytes(), (page as u16).to_le_bytes()].concat());
        let count = put(ctx, memory, own, &1u32.to_le_bytes());
        let _ = memory.write_ptr(entry + 2 * p, u64::from(count));
    }
    let rest = block + 72 + 24 * p;
    let _ = memory.write_u32(rest, 1);
    let _ = memory.write_u32(rest + 4, ctype.max_bytes());
    let pointers = rest + 8;
    let lconv = call(ctx, memory, "localeconv", &[]).and_then(|o| o.wide).unwrap_or(0) as u32;
    let (lower, upper) = case_maps(page);
    let named = ctype != locale::Ctype::C;
    if named {
        for slot in 0..3 {
            let count = put(ctx, memory, own, &1u32.to_le_bytes());
            let _ = memory.write_ptr(pointers + slot * p, u64::from(count));
        }
        // An lconv of its own: localeconv's, copied.
        let bytes = memory.read_bytes(lconv, (p * 18 + 16) as usize).unwrap_or_default();
        let copy = put(ctx, memory, own, &bytes);
        let _ = memory.write_ptr(pointers + 3 * p, u64::from(copy));
        let count = put(ctx, memory, own, &1u32.to_le_bytes());
        let _ = memory.write_ptr(pointers + 4 * p, u64::from(count));
        let types = if current { crtdata::types_in(ctx, memory, page) } else { u64::from(put(ctx, memory, own, &type_table(page))) + 2 };
        let _ = memory.write_ptr(pointers + 5 * p, types - 2);
        let _ = memory.write_ptr(pointers + 6 * p, types);
    } else {
        let _ = memory.write_ptr(pointers + 3 * p, u64::from(lconv));
        let pctype = plain_types(ctx, memory);
        let _ = memory.write_ptr(pointers + 6 * p, pctype);
    }
    let lower = put(ctx, memory, own, &lower);
    let upper = put(ctx, memory, own, &upper);
    let _ = memory.write_ptr(pointers + 7 * p, u64::from(lower));
    let _ = memory.write_ptr(pointers + 8 * p, u64::from(upper));
    let size = tnames_bytes(ctx, memory, 0, &names[4], 1).len();
    let names_at = put(ctx, memory, own, &vec![0; size]);
    let bytes = tnames_bytes(ctx, memory, names_at, &names[4], 1);
    let _ = memory.write_bytes(names_at, &bytes);
    let _ = memory.write_ptr(pointers + 9 * p, u64::from(names_at));
    block
}

/// Fill in the locale object MSVCRT's `_get_current_locale` (no `made`)
/// or `_create_locale(category, name)` gave a program.
pub(crate) fn msvcrt_object(ctx: &ApiContext, memory: &mut dyn GuestMemory, object: u64, made: Option<(u32, String)>) {
    let Some(object) = heap_block(object).filter(|&object| object != 0) else { return };
    let locales = match &made {
        None => {
            let thread = memory.current_thread();
            state(ctx, |s| s.locales.of(thread).clone())
        }
        Some((category, name)) => {
            let mut locales = locale::Locales::default();
            if locales.set(*category, Some(name)).is_none() {
                return;
            }
            locales
        }
    };
    // `own` goes with the object; the shared blocks count it.
    let (mut own, mut counted) = (Vec::new(), Vec::new());
    let (info, multibyte) = if made.is_none() {
        let both = shared(ctx, memory, &locales);
        counted.extend([both.0, both.1]);
        both
    } else {
        let info = locinfo(ctx, memory, &locales, false, &mut own);
        let bytes = mbcinfo(crtdata::page(locales.ctype()), 1);
        (info, put(ctx, memory, &mut own, &bytes))
    };
    for &block in &counted {
        let users = memory.read_u32(block).unwrap_or(0);
        let _ = memory.write_u32(block, users + 1);
    }
    let _ = memory.write_ptr(object, u64::from(info));
    let _ = memory.write_ptr(object + memory.ptr_size(), u64::from(multibyte));
    localedata::adopt(ctx, object, own, counted);
}

/// The `locinfo` and `mbcinfo` every current locale of `locales` shares,
/// made once and kept.
fn shared(ctx: &ApiContext, memory: &mut dyn GuestMemory, locales: &locale::Locales) -> (u32, u32) {
    let kept = |key: &str| state(ctx, |s| s.statics.get(key).copied());
    let key = format!("{CURRENT}:{}", locales.names().join(";"));
    let info = kept(&key).unwrap_or_else(|| {
        let info = locinfo(ctx, memory, locales, true, &mut Vec::new());
        state(ctx, |s| s.statics.insert(key.clone(), info));
        info
    });
    let multibyte = kept(CURRENT_MBC).unwrap_or_else(|| {
        let bytes = mbcinfo(mbcs::current(ctx), USERS_AT_REST);
        let block = put(ctx, memory, &mut Vec::new(), &bytes);
        state(ctx, |s| s.statics.insert(CURRENT_MBC.into(), block));
        block
    });
    (info, multibyte)
}
