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
//!   second; `_free_locale` takes it back to 3); `_create_locale`'s has
//!   its own with a count of 1.
//! - A named locale ("English_United States.1252", "Japanese_Japan.932"):
//!   the code page in both, the LANGID as each category's handle and as
//!   its id's language and country, the name with a count, `lc_clike` 1,
//!   `mb_cur_max` 1 or 2, counts of the lconv's parts, an lconv of its
//!   own, a table of its own (`pctype` one entry in; 'A' is 0x381 and a
//!   space 0x248: 0x200 for every character there is, 0x100 for a
//!   letter), maps for the code page's letters (0xC0 and 0xE0 in 1252),
//!   and "h:mm:ss tt" as English's time format.
//! - `mbcinfo` (544 bytes): a count, the multibyte code page (the
//!   process's, 1252, in the current locale; 0 in a created "C"; the
//!   locale's otherwise), whether it has lead bytes, 932's LCID (0x411)
//!   and its full-width letter ranges (0x8260, 0x8279, 0x21), the
//!   `_mbctype` table at 28 and the case map at 285 ('A' gives 'a').
//! - `_Gettnames` gives one malloc block each time (619 bytes, 967 in a
//!   64-bit program): 43 pointers to the names (the days short and long
//!   by turns, the months likewise, AM, PM, "MM/dd/yy",
//!   "dddd, MMMM dd, yyyy", "HH:mm:ss"), 0x409, 1, 1, 43 more pointers,
//!   then the names themselves.
//!
//! Not measured, and so not Windows' for sure: what the 43 pointers
//! after the numbers point at (wide forms of the names here), the
//! tables' entries above 0x7F, and another language's own day and month
//! names (English's here).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use super::chars;

/// The key (`statics`) of the "C" locale's `locinfo`, which every
/// `_get_current_locale` of it shares, and of its `mbcinfo`.
const CURRENT: &str = "msvcrt locinfo";
const CURRENT_MBC: &str = "msvcrt mbcinfo";
/// A `locinfo`'s count of users before any locale object has it.
const USERS_AT_REST: u32 = 2;

/// The names `_Gettnames` gives, in its order.
fn names(time: &str) -> Vec<String> {
    let mut all: Vec<String> = Vec::new();
    all.extend(time::DAYS.iter().map(|d| d[..3].to_string()));
    all.extend(time::DAYS.iter().map(|d| d.to_string()));
    all.extend(time::MONTHS.iter().map(|m| m[..3].to_string()));
    all.extend(time::MONTHS.iter().map(|m| m.to_string()));
    all.extend(["AM", "PM", "MM/dd/yy", "dddd, MMMM dd, yyyy", time].map(String::from));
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

/// The bytes of a `_Gettnames` block that will lie at `at`.
pub(super) fn tnames_bytes(ctx: &ApiContext, memory: &mut dyn GuestMemory, at: u32, time: &str) -> Vec<u8> {
    let p = memory.ptr_size() as usize;
    let all = names(time);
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
    for number in [0x409u32, 1, 1] {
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
    let size = tnames_bytes(ctx, memory, 0, "HH:mm:ss").len();
    let block = alloc_grow(ctx, memory, size as u64);
    if block != 0 {
        let bytes = tnames_bytes(ctx, memory, block, "HH:mm:ss");
        let _ = memory.write_bytes(block, &bytes);
    }
    block
}

/// A block of the heap holding `bytes`.
fn put(ctx: &ApiContext, memory: &mut dyn GuestMemory, bytes: &[u8]) -> u32 {
    let block = alloc(ctx, bytes.len() as u64);
    let _ = memory.write_bytes(block, bytes);
    block
}

/// The lower- and upper-case maps of `page` (0: the "C" locale's, the
/// ASCII letters alone).
pub(super) fn case_maps(page: u32) -> (Vec<u8>, Vec<u8>) {
    let mut lower: Vec<u8> = (0..=255u8).collect();
    let mut upper = lower.clone();
    for b in 0..=255u8 {
        if b < 0x80 || page == 0 {
            lower[b as usize] = b.to_ascii_lowercase();
            upper[b as usize] = b.to_ascii_uppercase();
            continue;
        }
        // (No byte above ASCII has a case in a multibyte page.)
        if unicode::dbcs(page).is_some() {
            continue;
        }
        let Some(c) = char::decode_utf16(unicode::cp_to_wide(page, &[b])).next().and_then(Result::ok) else { continue };
        let other = |mapped: String| -> Option<u8> {
            let units: Vec<u16> = mapped.encode_utf16().collect();
            match unicode::wide_to_cp(page, &units)[..] {
                [byte] if units.len() == 1 && unicode::cp_to_wide(page, &[byte]) == units => Some(byte),
                _ => None,
            }
        };
        if let Some(byte) = other(c.to_lowercase().collect()) {
            lower[b as usize] = byte;
        }
        if let Some(byte) = other(c.to_uppercase().collect()) {
            upper[b as usize] = byte;
        }
    }
    (lower, upper)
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

/// The `locinfo` of a locale whose categories are `names` and whose
/// LC_CTYPE converts as `ctype`, with `users`.
fn locinfo(ctx: &ApiContext, memory: &mut dyn GuestMemory, names: &[String; 5], ctype: locale::Ctype, users: u32) -> u32 {
    let p = memory.ptr_size();
    let size = 72 + 24 * p + 8 + 10 * p;
    let block = alloc(ctx, u64::from(size));
    let _ = memory.write_bytes(block, &vec![0; size as usize]);
    let page = match ctype {
        locale::Ctype::C => 0,
        locale::Ctype::CodePage(page) => page,
        locale::Ctype::Utf8 => 65001,
    };
    let _ = memory.write_u32(block, users);
    let _ = memory.write_u32(block + 4, page);
    let _ = memory.write_u32(block + 8, page);
    let mut english_time = false;
    for (index, name) in names.iter().enumerate() {
        let category = index as u32 + 1;
        let entry = block + 72 + category * 4 * p;
        let text = put(ctx, memory, &name.bytes().chain([0]).collect::<Vec<u8>>());
        let _ = memory.write_ptr(entry, u64::from(text));
        let Some(langid) = locale::langid_of(name) else { continue };
        english_time |= category == 5 && langid == 0x409;
        let _ = memory.write_u32(block + 12 + category * 4, langid);
        let id = block + 36 + category * 6;
        let _ = memory.write_bytes(id, &[(langid as u16).to_le_bytes(), (langid as u16).to_le_bytes(), (page as u16).to_le_bytes()].concat());
        let count = put(ctx, memory, &1u32.to_le_bytes());
        let _ = memory.write_ptr(entry + 2 * p, u64::from(count));
    }
    let rest = block + 72 + 24 * p;
    let _ = memory.write_u32(rest, 1);
    let _ = memory.write_u32(rest + 4, ctype.max_bytes());
    let pointers = rest + 8;
    let lconv = call(ctx, memory, "localeconv", &[]).and_then(|o| o.wide).unwrap_or(0) as u32;
    let (lower, upper) = case_maps(page);
    let time = if english_time { "h:mm:ss tt" } else { "HH:mm:ss" };
    let named = ctype != locale::Ctype::C;
    if named {
        for slot in 0..3 {
            let count = put(ctx, memory, &1u32.to_le_bytes());
            let _ = memory.write_ptr(pointers + slot * p, u64::from(count));
        }
        // An lconv of its own: localeconv's, copied.
        let bytes = memory.read_bytes(lconv, (p * 18 + 16) as usize).unwrap_or_default();
        let own = put(ctx, memory, &bytes);
        let _ = memory.write_ptr(pointers + 3 * p, u64::from(own));
        let count = put(ctx, memory, &1u32.to_le_bytes());
        let _ = memory.write_ptr(pointers + 4 * p, u64::from(count));
        let table = put(ctx, memory, &type_table(page));
        let _ = memory.write_ptr(pointers + 5 * p, u64::from(table));
        let _ = memory.write_ptr(pointers + 6 * p, u64::from(table + 2));
    } else {
        let _ = memory.write_ptr(pointers + 3 * p, u64::from(lconv));
        let pctype = plain_types(ctx, memory);
        let _ = memory.write_ptr(pointers + 6 * p, pctype);
    }
    let lower = put(ctx, memory, &lower);
    let upper = put(ctx, memory, &upper);
    let _ = memory.write_ptr(pointers + 7 * p, u64::from(lower));
    let _ = memory.write_ptr(pointers + 8 * p, u64::from(upper));
    let size = tnames_bytes(ctx, memory, 0, time).len();
    let names_at = alloc(ctx, size as u64);
    let bytes = tnames_bytes(ctx, memory, names_at, time);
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
    msvcrt_locale(ctx, memory, object, locales.names(), locales.ctype(), made.is_none());
}

/// Make `object` point at its `locinfo` and `mbcinfo` (`current`: the
/// thread's own locale, whose "C" one is shared).
fn msvcrt_locale(ctx: &ApiContext, memory: &mut dyn GuestMemory, object: u32, names: &[String; 5], ctype: locale::Ctype, current: bool) {
    let p = memory.ptr_size();
    let plain = ctype == locale::Ctype::C && names.iter().all(|n| n == "C");
    let (info, multibyte) = if current && plain {
        // The one every current locale shares.
        let made = state(ctx, |s| s.statics.get(CURRENT).copied().zip(s.statics.get(CURRENT_MBC).copied()));
        let (info, multibyte) = match made {
            Some(both) => both,
            None => {
                let info = locinfo(ctx, memory, names, ctype, USERS_AT_REST);
                let page = mbcs::current(ctx);
                let multibyte = put(ctx, memory, &mbcinfo(page, USERS_AT_REST));
                state(ctx, |s| {
                    s.statics.insert(CURRENT.into(), info);
                    s.statics.insert(CURRENT_MBC.into(), multibyte);
                });
                (info, multibyte)
            }
        };
        for block in [info, multibyte] {
            let users = memory.read_u32(block).unwrap_or(0);
            let _ = memory.write_u32(block, users + 1);
        }
        (info, multibyte)
    } else {
        let info = locinfo(ctx, memory, names, ctype, 1);
        let page = match ctype {
            locale::Ctype::C => 0,
            locale::Ctype::CodePage(page) => page,
            locale::Ctype::Utf8 => 65001,
        };
        (info, put(ctx, memory, &mbcinfo(page, 1)))
    };
    let _ = memory.write_ptr(object, u64::from(info));
    let _ = memory.write_ptr(object + p, u64::from(multibyte));
}

/// `_free_locale(object)`: the shared `locinfo` has one user fewer.
pub(super) fn freed(ctx: &ApiContext, memory: &mut dyn GuestMemory, object: u32) {
    let Some(shared) = state(ctx, |s| s.statics.get(CURRENT).copied()) else { return };
    let p = memory.ptr_size();
    if memory.read_ptr(object) != Some(u64::from(shared)) {
        return;
    }
    for at in [object, object + p] {
        let block = memory.read_ptr(at).unwrap_or(0) as u32;
        let users = memory.read_u32(block).unwrap_or(0);
        if block != 0 && users > USERS_AT_REST {
            let _ = memory.write_u32(block, users - 1);
        }
    }
}
