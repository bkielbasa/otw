//! What a `_locale_t` of the UCRT points at (#2390): ctype.h's inline
//! functions (`_isalpha_l`, `__acrt_locale_get_ctype_array_value`), a C++
//! library's own and a program that reads the locale itself take the
//! type table, the longest character and the code page from there.
//!
//! As Windows answered `loc2390.c` (testdata/loc2390-windows.txt), read
//! through what corecrt.h declares and no further:
//!
//! - A locale is two pointers, `locinfo` and `mbcinfo`. `locinfo` starts
//!   with `_locale_pctype` (a pointer to the type table's entry 0),
//!   `_locale_mb_cur_max` and `_locale_lc_codepage` (0 in "C").
//! - `_get_current_locale` gives a new object each time and the same
//!   `locinfo`; its table is `__pctype_func()`'s.
//! - `_create_locale` gives a `locinfo` of its own, and a type table of
//!   its own but for "C", which has the one `__pctype_func()` gives there.
//! - An object keeps its values over any setlocale and over
//!   `_free_locale` of another object.
//!
//! What Windows has after these three fields and at `mbcinfo` no header
//! says and nobody measured: zeros here. The current locales' blocks are
//! made once for each code page and stay, so that a program may keep
//! their pointers longer than on Windows, never shorter; a created
//! locale's go with it.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

/// The room for `locinfo`: the three fields and zeros.
const DATA: u32 = 64;
/// The room for `mbcinfo` (MSVCRT's size of it).
const MULTIBYTE: u32 = 544;

/// A locale object a program was given and has not freed.
#[derive(Clone, Debug, Default)]
pub(super) struct Made {
    ctype: locale::Ctype,
    numeric: locale::Numeric,
    time: String,
    /// The blocks that go with it.
    own: Vec<u32>,
    /// MSVCRT's shared blocks that count it among their users (their
    /// first field).
    counted: Vec<u32>,
}

/// How the locale at `at` converts; None: it is no locale (any more), or
/// NULL.
pub(super) fn ctype_at(ctx: &ApiContext, at: u64) -> Option<locale::Ctype> {
    let block = heap_block(at)?;
    state(ctx, |s| s.created.get(&block).map(|made| made.ctype))
}

/// How the locale at `at` writes its numbers, as `ctype_at`.
pub(super) fn numeric_at(ctx: &ApiContext, at: u64) -> Option<locale::Numeric> {
    let block = heap_block(at)?;
    state(ctx, |s| s.created.get(&block).map(|made| made.numeric))
}

/// LC_TIME's name in the locale at `at`, as `ctype_at`.
pub(super) fn time_at(ctx: &ApiContext, at: u64) -> Option<String> {
    let block = heap_block(at)?;
    state(ctx, |s| s.created.get(&block).map(|made| made.time.clone()))
}

/// The three fields of a `locinfo`.
fn data(ptr_size: u32, types: u64, ctype: locale::Ctype) -> Vec<u8> {
    let mut bytes = types.to_le_bytes()[..ptr_size as usize].to_vec();
    bytes.extend(ctype.max_bytes().to_le_bytes());
    bytes.extend(crtdata::page(ctype).to_le_bytes());
    bytes.resize(DATA as usize, 0);
    bytes
}

/// `_get_current_locale()` (`current`) and `_create_locale`: an object of
/// a locale that converts as `ctype`, writes numbers as `numeric` and
/// formats times in `time`; 0 when there is no memory for it.
/// (MSVCRT's points where `locinfo` makes it.)
pub(super) fn make(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    ctype: locale::Ctype,
    numeric: locale::Numeric,
    time: String,
    current: bool,
) -> u32 {
    let object = alloc(ctx, 64);
    if object == 0 {
        return 0;
    }
    let _ = memory.write_bytes(object, &[0u8; 64]);
    let mut own = Vec::new();
    if !invalid::is_msvcrt(ctx, memory) {
        let (size, page) = (memory.ptr_size(), crtdata::page(ctype));
        let info = if current {
            let types = crtdata::types_in(ctx, memory, page);
            let info = static_block(ctx, memory, &format!("ucrt locinfo:{page}"), DATA);
            let _ = memory.write_bytes(info, &data(size, types, ctype));
            info
        } else {
            // (The table and its entry for EOF after the fields.)
            let table = if page == 0 { Vec::new() } else { locinfo::type_table(page) };
            let info = alloc(ctx, u64::from(DATA) + table.len() as u64);
            if info == 0 {
                release(ctx, object);
                return 0;
            }
            own.push(info);
            let types = if page == 0 { crtdata::types_in(ctx, memory, 0) } else { u64::from(info + DATA + 2) };
            let _ = memory.write_bytes(info, &[data(size, types, ctype), table].concat());
            info
        };
        let multibyte = static_block(ctx, memory, "ucrt mbcinfo", MULTIBYTE);
        let _ = memory.write_ptr(object, u64::from(info));
        let _ = memory.write_ptr(object + size, u64::from(multibyte));
    }
    state(ctx, |s| s.created.insert(object, Made { ctype, numeric, time, own, counted: Vec::new() }));
    object
}

/// The blocks MSVCRT's `object` has of its own, and the shared ones it is
/// a user of.
pub(super) fn adopt(ctx: &ApiContext, object: u32, own: Vec<u32>, counted: Vec<u32>) {
    state(ctx, |s| {
        if let Some(made) = s.created.get_mut(&object) {
            made.own.extend(own);
            made.counted.extend(counted);
        }
    });
}

/// `_free_locale(at)`. NULL and what is no locale (one freed before) are
/// left alone; nothing is read through the object, which the program may
/// have written over.
pub(super) fn free(ctx: &ApiContext, memory: &mut dyn GuestMemory, at: u64) {
    // (A pointer above 4 GiB is no locale, and frees none at its low
    // half, #2247.)
    let Some(object) = heap_block(at) else { return };
    let Some(made) = state(ctx, |s| s.created.remove(&object)) else { return };
    for shared in made.counted {
        let users = memory.read_u32(shared).unwrap_or(0);
        let _ = memory.write_u32(shared, users.saturating_sub(1));
    }
    for block in made.own {
        release(ctx, block);
    }
    release(ctx, object);
}
