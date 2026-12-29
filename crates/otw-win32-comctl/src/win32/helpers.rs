//! COMCTL32's helpers that are no controls (#2263, #2241): its memory
//! functions, the string pointers (Str_SetPtr), the pointer and structure
//! arrays (DPA_*, DSA_*), the most recently used lists, the drag image,
//! DllGetVersion and RegisterClassNameW, and the controls' language
//! (InitMUILanguage, #2911). As Windows answered
//! `scripts/windows-oracle/cc2263.c` (notes/cc2263.md), in both versions of
//! the DLL.
//!
//! Many have no name on Windows and are found by ordinal alone; which
//! version has which function is `win32::comctl32_versions`. A 32-bit
//! program's call runs the same code as a 64-bit one's, its arguments
//! widened: every pointer is whole.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::kernel::pe::ImportName;
use crate::win32::{ApiContext, ApiOutcome, GuestMemory};

mod drag;
mod dpa;
mod dsa;
mod language;
mod memory;
mod mru;
mod stream;
mod versions;

#[cfg(test)]
mod tests;

/// The exports that have an ordinal as well as a name, or an ordinal alone,
/// and the same one in both versions of the DLL.
pub fn comctl32_ordinal(ordinal: u16) -> Option<&'static str> {
    Some(match ordinal {
        9 => "DPA_LoadStream",
        10 => "DPA_SaveStream",
        11 => "DPA_Merge",
        71 => "Alloc",
        72 => "ReAlloc",
        73 => "Free",
        74 => "GetSize",
        151 => "CreateMRUListA",
        152 => "FreeMRUList",
        153 => "AddMRUStringA",
        154 => "EnumMRUListA",
        155 => "FindMRUStringA",
        156 => "DelMRUString",
        157 => "CreateMRUListLazyA",
        167 => "AddMRUData",
        169 => "FindMRUData",
        233 => "Str_GetPtrA",
        234 => "Str_SetPtrA",
        235 => "Str_GetPtrW",
        236 => "Str_SetPtrW",
        320 => "DSA_Create",
        321 => "DSA_Destroy",
        322 => "DSA_GetItem",
        323 => "DSA_GetItemPtr",
        324 => "DSA_InsertItem",
        325 => "DSA_SetItem",
        326 => "DSA_DeleteItem",
        327 => "DSA_DeleteAllItems",
        328 => "DPA_Create",
        329 => "DPA_Destroy",
        330 => "DPA_Grow",
        331 => "DPA_Clone",
        332 => "DPA_GetPtr",
        333 => "DPA_GetPtrIndex",
        334 => "DPA_InsertPtr",
        335 => "DPA_SetPtr",
        336 => "DPA_DeletePtr",
        337 => "DPA_DeleteAllPtrs",
        338 => "DPA_Sort",
        339 => "DPA_Search",
        340 => "DPA_CreateEx",
        343 => "DSA_Clone",
        346 => "DSA_Sort",
        347 => "DPA_GetSize",
        348 => "DSA_GetSize",
        385 => "DPA_EnumCallback",
        386 => "DPA_DestroyCallback",
        387 => "DSA_EnumCallback",
        388 => "DSA_DestroyCallback",
        // (OTW's name: it has none on Windows.)
        390 => "ImageList_SetColorTable",
        400 => "CreateMRUListW",
        401 => "AddMRUStringW",
        402 => "FindMRUStringW",
        403 => "EnumMRUListW",
        404 => "CreateMRUListLazyW",
        _ => return None,
    })
}

/// The functions no version exports by name: a program that asks for one so
/// gets none, as on Windows.
const NAMELESS: &[&str] = &[
    "Alloc",
    "ReAlloc",
    "Free",
    "GetSize",
    "CreateMRUListA",
    "AddMRUStringA",
    "EnumMRUListA",
    "FindMRUStringA",
    "DelMRUString",
    "CreateMRUListLazyA",
    "AddMRUData",
    "FindMRUData",
    "Str_GetPtrA",
    "Str_SetPtrA",
    "Str_GetPtrW",
    "FindMRUStringW",
    "CreateMRUListLazyW",
    "ImageList_SetColorTable",
];

/// The arguments of each (measured on x86 by the stack each pops, but for
/// those version 6 alone has).
pub fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "ImageList_EndDrag" | "GetMUILanguage" => 0,
        "Alloc" | "Free" | "GetSize" | "DPA_Create" | "DPA_Destroy" | "DPA_DeleteAllPtrs" | "DPA_GetSize" | "DSA_Destroy" | "DSA_DeleteAllItems"
        | "DSA_Clone" | "DSA_GetSize" | "CreateMRUListA" | "CreateMRUListW" | "FreeMRUList" | "DllGetVersion" | "RegisterClassNameW" | "ImageList_GetFlags"
        | "ImageList_DragLeave" | "InitMUILanguage" => 1,
        "ReAlloc" | "Str_SetPtrA" | "Str_SetPtrW" | "DPA_Grow" | "DPA_Clone" | "DPA_GetPtr" | "DPA_GetPtrIndex" | "DPA_DeletePtr" | "DPA_CreateEx"
        | "DSA_Create" | "DSA_GetItemPtr" | "DSA_DeleteItem" | "AddMRUStringA" | "AddMRUStringW" | "DelMRUString" | "ImageList_GetDragImage"
        | "ImageList_DragMove" => 2,
        "Str_GetPtrA" | "Str_GetPtrW" | "DPA_InsertPtr" | "DPA_SetPtr" | "DPA_Sort" | "DPA_EnumCallback" | "DPA_DestroyCallback" | "DSA_GetItem"
        | "DSA_InsertItem" | "DSA_SetItem" | "DSA_Sort" | "DSA_EnumCallback" | "DSA_DestroyCallback" | "FindMRUStringA" | "FindMRUStringW" | "AddMRUData"
        | "ImageList_DragEnter" => 3,
        "DPA_LoadStream" | "DPA_SaveStream" | "EnumMRUListA" | "EnumMRUListW" | "FindMRUData" | "CreateMRUListLazyA" | "CreateMRUListLazyW"
        | "ImageList_BeginDrag" | "ImageList_SetDragCursorImage" | "ImageList_SetColorTable" => 4,
        "DPA_Search" | "DPA_Merge" => 6,
        _ => return None,
    })
}

/// The function an import of COMCTL32's names, if it is one of these.
fn imported<'a>(dll: &str, name: &'a ImportName) -> Option<&'a str> {
    /// How its API sets' names start.
    const SETS: &str = "ext-ms-win-shell-comctl32";
    if !dll.eq_ignore_ascii_case("comctl32.dll") && !dll.get(..SETS.len()).is_some_and(|set| set.eq_ignore_ascii_case(SETS)) {
        return None;
    }
    match name {
        ImportName::Ordinal(ordinal) => comctl32_ordinal(*ordinal),
        ImportName::ByName(name) => Some(name.as_str()).filter(|name| arg_count(name).is_some() && !NAMELESS.contains(name)),
    }
}

/// The arguments of `dll`'s `name`, if it is one of these functions.
pub fn count(dll: &str, name: &ImportName) -> Option<usize> {
    imported(dll, name).and_then(arg_count)
}

/// A program's call of one of these, its arguments whole.
pub fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, dll: &str, name: &ImportName, a: &[u64]) -> Option<ApiOutcome> {
    let name = imported(dll, name)?;
    let count = arg_count(name)?;
    let a = a.get(..count)?;
    let value = memory::call(ctx, memory, name, a)
        .or_else(|| dpa::call(ctx, memory, name, a))
        .or_else(|| stream::call(ctx, memory, name, a))
        .or_else(|| dsa::call(ctx, memory, name, a))
        .or_else(|| mru::call(ctx, memory, name, a))
        .or_else(|| drag::call(ctx, memory, name, a))
        .or_else(|| versions::call(ctx, memory, name, a))
        .or_else(|| language::call(ctx, name, a))?;
    Some(ApiOutcome::wide(value, count))
}

/// A new program in the process's place: its lists and drag are gone with
/// the heap they were on, and it has named no language.
pub fn reset_for_process(shared: &mut crate::win32::SharedState) {
    shared.ext.reset::<language::Language>();
    shared.ext.reset::<mru::Lists>();
    shared.ext.reset::<drag::Drag>();
}

/// An `int` argument.
fn int(value: u64) -> i32 {
    value as u32 as i32
}

/// An `int` (or HRESULT) result.
fn result(value: i32) -> u64 {
    i64::from(value) as u64
}

/// COMCTL32's version 6 is the process's.
fn version_6(ctx: &ApiContext) -> bool {
    crate::win32::uxtheme::themed(ctx)
}

/// A function of OTW's, called with values and OTW's own blocks.
fn api(ctx: &ApiContext, memory: &mut dyn GuestMemory, dll: &str, name: &str, args: &[u32]) -> u32 {
    crate::win32::dispatch_with_memory(ctx, memory, dll, &ImportName::ByName(name.into()), args, 0).map_or(0, |outcome| outcome.value)
}
