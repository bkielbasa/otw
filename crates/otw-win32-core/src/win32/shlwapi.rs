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
    _ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    name: &ImportName,
    args: &[u32],
) -> Option<ApiOutcome> {
    let name = name_of(name)?;
    let count = arg_count(name)?;
    if args.len() < count {
        return None;
    }

    let outcome = match name {
        "SHRegGetBoolUSValueA" => {
            // IE only reads optional UI flags here. The caller supplies the
            // default, which is the honest result when no registry exists.
            ApiOutcome::new(args[3], count)
        }
        "StrStrIA" => {
            let haystack = read_cstr(memory, args[0]);
            let needle = read_cstr(memory, args[1]);
            if needle.is_empty() {
                return Some(ApiOutcome::new(args[0], count));
            }
            let found = haystack.windows(needle.len()).position(|window| {
                window
                    .iter()
                    .zip(needle.iter())
                    .all(|(left, right)| left.eq_ignore_ascii_case(right))
            });
            match found {
                Some(index) => ApiOutcome::new(args[0].wrapping_add(index as u32), count),
                None => ApiOutcome::new(0, count),
            }
        }
        // (string, search): where the search first is, or NULL (also for
        // an empty search); StrStrIW ignoring case.
        "StrStrW" | "StrStrIW" => {
            if args[0] == 0 || args[1] == 0 {
                return Some(ApiOutcome::new(0, count));
            }
            let haystack = crate::win32::unicode::read_wstr(memory, args[0]);
            let needle = crate::win32::unicode::read_wstr(memory, args[1]);
            match find_wide(&haystack, &needle, name == "StrStrIW") {
                Some(index) => ApiOutcome::new(args[0].wrapping_add(2 * index as u32), count),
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
