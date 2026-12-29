//! `CLSID_FilterMapper2`, the registry of filters. OTW registers none: a
//! search finds nothing, as on Windows one that nothing matches, and a
//! player falls back on the filters it brought.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::iface::Iface;
use super::{Body, E_NOTIMPL, E_OUTOFMEMORY, E_POINTER, S_FALSE, S_OK};
use crate::win32::oleaut::abi::Mem;

/// IFilterMapper2's methods, and those of the empty enumerator it gives.
pub(super) fn call(mem: &mut Mem, method: &str, a: &[u64]) -> u32 {
    match method {
        "EnumMatchingFilters" => {
            if a[0] == 0 {
                return E_POINTER;
            }
            let list = mem.new_object(Body::Monikers, 0);
            let face = mem.face(list, Iface::EnumMoniker);
            mem.put_ptr(a[0], face);
            if list == 0 { E_OUTOFMEMORY } else { S_OK }
        }
        "UnregisterFilter" | "Reset" => S_OK,
        // (count, monikers, &fetched): the monikers are left as they are.
        "Next" => {
            if a[2] != 0 {
                mem.put_u32(a[2], 0);
            }
            S_FALSE
        }
        "Clone" => {
            if a[0] != 0 {
                mem.put_ptr(a[0], 0);
            }
            E_NOTIMPL
        }
        _ => E_NOTIMPL, // CreateCategory, RegisterFilter, GetICreateDevEnum, Skip
    }
}

#[cfg(test)]
#[path = "mapper_tests.rs"]
mod tests;
