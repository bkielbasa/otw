//! `CLSID_SeekingPassThru`: a renderer aggregates it for its IMediaSeeking
//! and IMediaPosition, each call of which goes to the output pin its input
//! pin is connected to at that moment.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::iface::{self, Iface};
use super::{Body, E_FAIL, E_NOTIMPL, E_POINTER, S_OK};
use crate::win32::oleaut::abi::Mem;

#[derive(Debug, Default)]
pub struct PassThru {
    /// The renderer's input pin, which is not held: the pin's filter holds
    /// this object (0: Init was not called).
    pub pin: u64,
}

/// ISeekingPassThru::Init(renderer, pin), once.
fn init(mem: &mut Mem, id: u32, pin: u64) -> u32 {
    if pin == 0 {
        return E_POINTER;
    }
    let first = mem.with_body(id, |body| match body {
        Body::PassThru(pass) if pass.pin == 0 => {
            pass.pin = pin;
            true
        }
        _ => false,
    });
    if first == Some(true) { S_OK } else { E_FAIL }
}

pub(super) fn call(mem: &mut Mem, id: u32, iface: Iface, method: &str, a: &[u64]) -> u32 {
    if iface == Iface::PassThru {
        return init(mem, id, a[1]);
    }
    let pin = mem
        .with_body(id, |body| match body {
            Body::PassThru(pass) => pass.pin,
            _ => 0,
        })
        .unwrap_or(0);
    let Some(peer) = mem.connected_to(pin) else { return E_NOTIMPL };
    let wanted = if iface == Iface::Seeking { iface::IID_IMEDIA_SEEKING } else { iface::IID_IMEDIA_POSITION };
    let target = mem.query(peer, wanted);
    mem.release(peer);
    let Some(target) = target else { return E_NOTIMPL };
    let found = iface.methods().enumerate().find(|(_, (name, _))| *name == method);
    let hr = found.map_or(E_NOTIMPL, |(slot, (_, spec))| mem.method(target, slot as u32, spec, a));
    mem.release(target);
    hr
}

#[cfg(test)]
#[path = "pass_tests.rs"]
mod tests;
