//! IBasicAudio, IBasicVideo2 and IVideoWindow of the graph: each call goes
//! to the first filter in it that has the interface (a sound renderer, a
//! video renderer). Without one the graph refuses, and leaves what it was
//! given untouched.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::iface::{self, Iface};
use super::{E_NOINTERFACE, E_NOTIMPL, S_OK};
use crate::win32::oleaut::abi::Mem;

pub(super) fn call(mem: &mut Mem, id: u32, iface: Iface, method: &str, a: &[u64]) -> u32 {
    let wanted = match iface {
        Iface::Audio => iface::IID_IBASIC_AUDIO,
        // (The one method IBasicVideo has not.)
        Iface::Video if method == "GetPreferredAspectRatio" => iface::IID_IBASIC_VIDEO2,
        Iface::Video => iface::IID_IBASIC_VIDEO,
        _ => iface::IID_IVIDEO_WINDOW,
    };
    let filters = mem.held_filters(id);
    let target = filters.iter().find_map(|&filter| mem.query(filter, wanted));
    mem.release_all(filters);
    let Some(target) = target else {
        return match (iface, method) {
            (Iface::Audio, _) => E_NOTIMPL,
            // (A program hands every message on, video or not.)
            (_, "NotifyOwnerMessage") => S_OK,
            _ => E_NOINTERFACE,
        };
    };
    let found = iface.methods().enumerate().find(|(_, (name, _))| *name == method);
    let hr = found.map_or(E_NOTIMPL, |(slot, (_, spec))| mem.method(target, slot as u32, spec, a));
    mem.release(target);
    hr
}

#[cfg(test)]
#[path = "forward_tests.rs"]
mod tests;
