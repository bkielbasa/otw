//! NTDLL's comparisons without regard to case (#2489): the letters A to Z
//! alone are folded, in any locale ("É" is not "é"). The answer is the
//! difference of the two characters where they part, but for a 32-bit
//! program's narrow functions, which give -1 or 1.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::win32::{ucrt, GuestMemory};

pub(super) fn arg_count(name: &str) -> Option<usize> {
    match name {
        "_stricmp" | "_strcmpi" | "_wcsicmp" => Some(2),
        "_strnicmp" | "_wcsnicmp" | "_memicmp" => Some(3),
        _ => None,
    }
}

fn folded(unit: u16) -> i32 {
    match u8::try_from(unit) {
        Ok(byte) => byte.to_ascii_lowercase().into(),
        Err(_) => unit.into(),
    }
}

/// The first difference of two texts, the shorter one's end counting as 0.
fn difference(a: &[u16], b: &[u16]) -> i32 {
    let at = |text: &[u16], i: usize| text.get(i).map_or(0, |&unit| folded(unit));
    (0..a.len().max(b.len())).map(|i| at(a, i) - at(b, i)).find(|&d| d != 0).unwrap_or(0)
}

pub(super) fn call(memory: &mut dyn GuestMemory, name: &str, a: &[u64]) -> Option<u64> {
    let count = arg_count(name)?;
    let arg = |i: usize| a.get(i).copied().unwrap_or(0);
    let most = if count == 3 { arg(2) } else { u64::MAX };
    if most == 0 {
        return Some(0);
    }
    if arg(0) == 0 || arg(1) == 0 {
        return Some(i32::MAX as u64);
    }
    let wide = name.starts_with("_wcs");
    let mut text = |at: u64| match name {
        "_memicmp" => {
            let bytes = memory.read_bytes_at(at, usize::try_from(most).unwrap_or(usize::MAX)).unwrap_or_default();
            bytes.into_iter().map(u16::from).collect()
        }
        _ => ucrt::counted_units(memory, at, most, wide),
    };
    let (x, y) = (text(arg(0)), text(arg(1)));
    let answer = difference(&x, &y);
    let answer = if !wide && memory.ptr_size() == 4 { answer.signum() } else { answer };
    Some(answer as i64 as u64)
}
