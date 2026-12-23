//! The references a program adds to a SAFEARRAY and to a BSTR so that
//! they outlive their owner's Destroy or free (sa1609.c round ms1636,
//! runs 51330809049 and 51332636442):
//!
//! - SafeArrayAddRef(sa, &data) pins the descriptor and, when the data is
//!   a block of its own (SafeArrayCreate's, not a vector's made with the
//!   descriptor, not FADF_STATIC, FADF_AUTO or FADF_EMBEDDED data), the
//!   data too, handing it out (else NULL). SafeArrayDestroy of a pinned
//!   array lets go of its elements (strings freed, interfaces released),
//!   zeroes the data and answers S_OK, but frees nothing: the separate
//!   data (its pvData set to NULL) goes with its last
//!   SafeArrayReleaseData, the descriptor (and a vector's data) with its
//!   last SafeArrayReleaseDescriptor. Released before the Destroy, the
//!   array is destroyed as any other. Both Release functions are void.
//! - SysAddRefString(bstr) adds a reference (S_OK, also for NULL);
//!   SysReleaseString takes one away and frees the string with the last
//!   (a string never added to is freed at once).
//!
//! Windows keeps the counts out of the descriptor's and string's hidden
//! bytes (they do not change); OTW keeps them here. A NULL array, or a
//! NULL out pointer, crashes Windows' SafeArrayAddRef: E_INVALIDARG here.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::collections::HashMap;

use super::abi::Mem;
use super::value::*;

#[derive(Default)]
struct Pin {
    count: u32,
    /// Destroyed while pinned: the blocks to free with the last release.
    dead: Option<Vec<u64>>,
}

#[derive(Default)]
pub struct State {
    descriptors: HashMap<u64, Pin>,
    data: HashMap<u64, Pin>,
    strings: HashMap<u64, u32>,
}

pub fn signature(name: &str) -> Option<&'static str> {
    Some(match name {
        "SafeArrayAddRef" => "pp",
        "SafeArrayReleaseData" | "SafeArrayReleaseDescriptor" | "SysAddRefString" | "SysReleaseString" => "p",
        _ => return None,
    })
}

fn with<T>(mem: &Mem, f: impl FnOnce(&mut State) -> T) -> T {
    f(mem.ctx.shared.borrow_mut().ext.get_mut::<State>())
}

/// Whether the descriptor at `sa` is pinned.
pub fn descriptor_pinned(mem: &Mem, sa: u64) -> bool {
    mem.ctx.shared.borrow().ext.find::<State>().and_then(|s| s.descriptors.get(&sa)).is_some_and(|p| p.count > 0)
}

/// Whether the data block at `at` is pinned.
pub fn data_pinned(mem: &Mem, at: u64) -> bool {
    mem.ctx.shared.borrow().ext.find::<State>().and_then(|s| s.data.get(&at)).is_some_and(|p| p.count > 0)
}

/// The pinned data block at `at` destroyed: freed with its last release.
pub fn data_destroyed(mem: &Mem, at: u64) {
    with(mem, |s| s.data.entry(at).or_default().dead = Some(vec![at]));
}

/// The pinned descriptor at `sa` destroyed: `blocks` freed with its last
/// release (each once, however often it is destroyed).
pub fn descriptor_destroyed(mem: &Mem, sa: u64, blocks: Vec<u64>) {
    with(mem, |s| {
        let pin = s.descriptors.entry(sa).or_default();
        let dead = pin.dead.get_or_insert_with(Vec::new);
        for block in blocks {
            if !dead.contains(&block) {
                dead.push(block);
            }
        }
    });
}

/// Whether `block` is to be freed with the pinned descriptor at `sa`.
pub fn freed_with_descriptor(mem: &Mem, sa: u64, block: u64) -> bool {
    mem.ctx.shared.borrow().ext.find::<State>().and_then(|s| s.descriptors.get(&sa)).and_then(|p| p.dead.as_ref()).is_some_and(|d| d.contains(&block))
}

/// More blocks to free with a pinned descriptor (a vector's data).
pub fn free_with_descriptor(mem: &Mem, sa: u64, block: u64) {
    descriptor_destroyed(mem, sa, vec![block]);
}

/// One reference fewer to `key` in `map`: the blocks to free if it was
/// the last of a destroyed one.
fn release(pins: &mut HashMap<u64, Pin>, key: u64) -> Vec<u64> {
    let Some(pin) = pins.get_mut(&key) else { return Vec::new() };
    pin.count = pin.count.saturating_sub(1);
    if pin.count > 0 {
        return Vec::new();
    }
    pins.remove(&key).and_then(|p| p.dead).unwrap_or_default()
}

/// SafeArrayAddRef(sa, &data).
fn add_ref(mem: &mut Mem, sa: u64, out: u64) -> u32 {
    use super::safearray::{FADF_AUTO, FADF_CREATEVECTOR, FADF_EMBEDDED, FADF_STATIC};
    if sa == 0 || out == 0 {
        return E_INVALIDARG;
    }
    let data = super::safearray::data_of(mem, sa);
    let own = super::safearray::features(mem, sa) & (FADF_CREATEVECTOR | FADF_STATIC | FADF_AUTO | FADF_EMBEDDED) == 0;
    with(mem, |s| s.descriptors.entry(sa).or_default().count += 1);
    if data != 0 && own {
        with(mem, |s| s.data.entry(data).or_default().count += 1);
        mem.put_ptr(out, data);
    } else {
        mem.put_ptr(out, 0);
    }
    S_OK
}

fn free_all(mem: &mut Mem, blocks: Vec<u64>) {
    for block in blocks {
        mem.free(block);
    }
}

/// SafeArrayAddRef, SafeArrayReleaseData, SafeArrayReleaseDescriptor,
/// SysAddRefString and SysReleaseString.
pub fn call(mem: &mut Mem, name: &str, a: &[u64]) -> Option<u64> {
    Some(match name {
        "SafeArrayAddRef" => u64::from(add_ref(mem, a[0], a[1])),
        "SafeArrayReleaseData" => {
            let blocks = with(mem, |s| release(&mut s.data, a[0]));
            free_all(mem, blocks);
            0
        }
        "SafeArrayReleaseDescriptor" => {
            let blocks = with(mem, |s| release(&mut s.descriptors, a[0]));
            free_all(mem, blocks);
            0
        }
        "SysAddRefString" => {
            if a[0] != 0 {
                with(mem, |s| *s.strings.entry(a[0]).or_default() += 1);
            }
            u64::from(S_OK)
        }
        "SysReleaseString" => {
            let added = with(mem, |s| match s.strings.get_mut(&a[0]) {
                Some(n) if *n > 1 => {
                    *n -= 1;
                    true
                }
                Some(_) => {
                    s.strings.remove(&a[0]);
                    true
                }
                None => false,
            });
            if !added {
                mem.free_bstr(a[0]);
            }
            0
        }
        _ => return None,
    })
}

#[cfg(test)]
#[path = "pinning_tests.rs"]
mod tests;
