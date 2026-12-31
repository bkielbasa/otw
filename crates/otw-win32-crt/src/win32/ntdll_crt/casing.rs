//! NTDLL's functions that raise and lower a string in place (#2489): the
//! letters A to Z alone, in any locale. The `_s` ones refuse a text that
//! does not end within the size (EINVAL, the text emptied) and set no
//! `errno`.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::win32::{ucrt, GuestMemory};

pub(super) fn arg_count(name: &str) -> Option<usize> {
    match name {
        "_strlwr" | "_strupr" | "_wcslwr" | "_wcsupr" => Some(1),
        "_strlwr_s" | "_strupr_s" | "_wcslwr_s" | "_wcsupr_s" => Some(2),
        _ => None,
    }
}

pub(super) fn call(memory: &mut dyn GuestMemory, name: &str, a: &[u64]) -> Option<u64> {
    let secure = arg_count(name)? == 2;
    let arg = |i: usize| a.get(i).copied().unwrap_or(0);
    let refused = |value: u64| if secure { u64::from(ucrt::EINVAL) } else { value };
    let (at, size) = (arg(0), if secure { arg(1) } else { u64::MAX });
    if at == 0 {
        return Some(refused(0));
    }
    let (wide, lower) = (name.starts_with("_wcs"), name.contains("lwr"));
    let mut units = ucrt::counted_units(memory, at, size, wide);
    let answer = if units.len() as u64 >= size {
        units = vec![0];
        refused(at)
    } else {
        for unit in &mut units {
            if let Ok(byte) = u8::try_from(*unit) {
                *unit = if lower { byte.to_ascii_lowercase() } else { byte.to_ascii_uppercase() }.into();
            }
        }
        if secure { 0 } else { at }
    };
    let bytes: Vec<u8> = units.iter().flat_map(|unit| unit.to_le_bytes().into_iter().take(if wide { 2 } else { 1 })).collect();
    let _ = memory.write_bytes_at(at, &bytes);
    Some(answer)
}
