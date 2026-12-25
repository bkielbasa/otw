//! SHLWAPI's first functions.

#[allow(unused_imports)]

use crate::platform as std;

#[allow(unused_imports)]

use crate::platform::prelude::*;
use super::*;

pub(super) fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "SHRegGetBoolUSValueA" => 4,
        "StrStrIA" | "StrStrIW" | "StrStrW" => 2,
        _ => return None,
    })
}

pub(super) fn dispatch(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    name: &ImportName,
    args: &[u32],
) -> Option<ApiOutcome> {
    let name = name_of(name)?;
    let count = arg_count(name)?;
    if args.len() < count {
        return None;
    }

    // A 64-bit program's strings whole, and the place found in them given
    // back whole (#2080).
    let whole = |i: usize| crate::win32::x64::whole_arg(ctx, args, i);
    let give_back = |at: u64| crate::win32::x64::give_back(ctx, at);
    let outcome = match name {
        "SHRegGetBoolUSValueA" => {
            // IE only reads optional UI flags here. The caller supplies the
            // default, which is the honest result when no registry exists.
            ApiOutcome::new(args[3], count)
        }
        // As StrStrIW, on the code page's characters: an empty search
        // finds nothing, é finds É (conf2229.c, #2229).
        "StrStrIA" => {
            if whole(0) == 0 || whole(1) == 0 {
                return Some(ApiOutcome::new(0, count));
            }
            let units = |bytes: Vec<u8>| -> Vec<u16> { bytes.into_iter().map(|b| crate::win32::unicode::cp_unit(crate::win32::unicode::ACP, b)).collect() };
            let haystack = units(crate::win32::read_cstr_at(memory, whole(0)));
            let needle = units(crate::win32::read_cstr_at(memory, whole(1)));
            match find_wide(&haystack, &needle, true) {
                Some(index) => ApiOutcome::new(give_back(whole(0) + index as u64), count),
                None => ApiOutcome::new(0, count),
            }
        }
        // (string, search): where the search first is, or NULL (also for
        // an empty search); StrStrIW ignoring case.
        "StrStrW" | "StrStrIW" => {
            if whole(0) == 0 || whole(1) == 0 {
                return Some(ApiOutcome::new(0, count));
            }
            let haystack = crate::win32::unicode::read_wstr_at(memory, whole(0));
            let needle = crate::win32::unicode::read_wstr_at(memory, whole(1));
            match find_wide(&haystack, &needle, name == "StrStrIW") {
                Some(index) => ApiOutcome::new(give_back(whole(0) + 2 * index as u64), count),
                None => ApiOutcome::new(0, count),
            }
        }
        _ => return None,
    };
    Some(outcome)
}

/// Where `needle` first is in `haystack` (UTF-16 units), comparing each
/// character's case-folded form when `ignore_case`; never for an empty
/// needle.
pub(super) fn find_wide(haystack: &[u16], needle: &[u16], ignore_case: bool) -> Option<usize> {
    if needle.is_empty() || needle.len() > haystack.len() {
        return None;
    }
    let fold = |unit: u16| {
        if !ignore_case {
            return unit;
        }
        char::from_u32(unit as u32)
            .map(|c| {
                let mut lower = c.to_lowercase();
                match (lower.next(), lower.next()) {
                    (Some(l), None) if (l as u32) < 0x1_0000 => l as u32 as u16,
                    _ => unit,
                }
            })
            .unwrap_or(unit)
    };
    haystack.windows(needle.len()).position(|window| window.iter().zip(needle).all(|(&a, &b)| fold(a) == fold(b)))
}
