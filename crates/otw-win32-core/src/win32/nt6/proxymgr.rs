//! The proxy manager's own interfaces on a proxy (#1670) and the blanket
//! functions, as measured on Windows (`scripts/windows-oracle/com1622.c`,
//! the `sec` lines of `testdata/com1622-windows.txt`).
//!
//! QueryInterface of a proxy answers IClientSecurity, IMultiQI,
//! IRpcOptions, ICallFactory, IMarshal and IProxyManager: one pointer each
//! for all of the object's proxies (asked twice: the same), of the
//! object's identity (their IUnknown is the proxies'), their
//! QueryInterface the proxies' (IPersist of IClientSecurity: the IPersist
//! proxy). A proxy's blanket in the process: RPC_C_AUTHN_WINNT, no
//! authorization, no principal, RPC_C_AUTHN_LEVEL_PKT_PRIVACY whatever is
//! asked, the impersonation level asked (RPC_C_IMP_LEVEL_IDENTIFY by
//! default), no identity, no capabilities; a level, impersonation level or
//! authentication service that is none: E_INVALIDARG. Of an object that is
//! no proxy CoSetProxyBlanket, CoQueryProxyBlanket and CoCopyProxy ask it
//! for IClientSecurity (E_NOINTERFACE, nothing written); NULL:
//! E_INVALIDARG. CoCopyProxy makes a new proxy of the same object (its
//! calls in the object's apartment, its own blanket, its QueryInterface of
//! its IID the proxy it was copied from). IMultiQI::QueryMultipleInterfaces
//! passes over the entries whose pItf is set and asks for the others (an
//! IID with no marshaller: REGDB_E_IIDNOTREG): S_OK when it had all,
//! S_FALSE some, E_NOINTERFACE (each entry's too) none. IRpcOptions answers only
//! COMBND_SERVER_LOCALITY (SERVER_LOCALITY_PROCESS_LOCAL); ICallFactory
//! has no asynchronous interfaces (REGDB_E_READREGDB); IMarshal names the
//! standard marshaler and its size.
//!
//! Not done: IMarshal's MarshalInterface, UnmarshalInterface and
//! ReleaseMarshalData (E_NOTIMPL; CoMarshalInterface of a proxy is
//! `marshal`'s), IProxyManager's own methods (E_NOTIMPL).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::proxy::{self, Proxy};
use super::typeinfo::{call_method, write_ptr};
use crate::win32::{ApiContext, GuestMemory};

const S_OK: u64 = 0;
const S_FALSE: u64 = 1;
const E_NOTIMPL: u64 = 0x8000_4001;
const E_NOINTERFACE: u64 = 0x8000_4002;
const E_INVALIDARG: u64 = 0x8007_0057;
const REGDB_E_READREGDB: u64 = 0x8004_0150;

/// RPC_C_IMP_LEVEL_IDENTIFY: a proxy's impersonation level until it is
/// set.
pub const IMP_DEFAULT: u32 = 2;
const AUTHN_WINNT: u32 = 10;
const LEVEL_PKT_PRIVACY: u32 = 6;
/// What IClientSecurity::QueryBlanket writes for an object that is no
/// proxy (with E_NOINTERFACE).
const IMP_OTHER: u32 = 3;
/// IMarshal::GetMarshalSizeMax of a proxy (Server 2025; Server 2022: 218).
const MARSHAL_SIZE: u32 = 190;

/// {xxxxxxxx-0000-0000-C000-000000000046}
const fn ole(first: u32) -> [u8; 16] {
    let b = first.to_le_bytes();
    [b[0], b[1], b[2], b[3], 0, 0, 0, 0, 0xC0, 0, 0, 0, 0, 0, 0, 0x46]
}
const IID_ICLIENTSECURITY: [u8; 16] = ole(0x13D);
const CLSID_STDMARSHAL: [u8; 16] = ole(0x17);

/// One of the proxy manager's interfaces.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Face {
    ClientSecurity,
    MultiQi,
    RpcOptions,
    CallFactory,
    Marshal,
    ProxyManager,
}

/// The manager's interface `iid` names.
pub fn face_of(iid: &[u8; 16]) -> Option<Face> {
    const CALL_FACTORY: [u8; 16] = [0x30, 0x3a, 0x73, 0x1c, 0x1c, 0x2a, 0xce, 0x11, 0xad, 0xe5, 0x00, 0xaa, 0x00, 0x44, 0x77, 0x3d];
    Some(match *iid {
        IID_ICLIENTSECURITY => Face::ClientSecurity,
        x if x == ole(0x20) => Face::MultiQi,
        x if x == ole(0x144) => Face::RpcOptions,
        CALL_FACTORY => Face::CallFactory,
        x if x == ole(3) => Face::Marshal,
        x if x == ole(8) => Face::ProxyManager,
        _ => return None,
    })
}

/// The manager's interface `face` (IID `iid`) of `proxy`'s object, new
/// (QueryInterface found none): it holds a reference of the object, as a
/// proxy does.
pub fn make_face(ctx: &ApiContext, memory: &mut dyn GuestMemory, proxy: Proxy, face: Face, iid: &[u8; 16]) -> u64 {
    // (Another process's object: its entry there is the proxy's, #1673.)
    if proxy.remote.is_none() {
        proxy::add_ref_direct(memory, proxy.real);
    }
    let mut made = Proxy::new(proxy.real, *iid, proxy.owner, proxy.identity);
    made.face = Some(face);
    made.remote = proxy.remote;
    proxy::add(ctx, memory, made)
}

/// The stack slots a 32-bit call of the manager's method takes.
pub fn slots(face: Face, slot: usize) -> usize {
    match (face, slot) {
        (_, 0) => 3,
        (_, 1 | 2) => 1,
        (Face::ClientSecurity, 3 | 4) => 9,
        (Face::ClientSecurity, 5) => 3,
        (Face::MultiQi, 3) => 3,
        (Face::RpcOptions, 3 | 4) => 4,
        (Face::CallFactory, 3) => 5,
        (Face::Marshal, 3..=5) => 7,
        (Face::Marshal, 6) => 4,
        (Face::Marshal, 7 | 8) => 2,
        _ => 1,
    }
}

/// A proxy (not one of the manager's interfaces) at `p`.
fn target(ctx: &ApiContext, p: u64) -> Option<Proxy> {
    proxy::get(ctx, p).filter(|found| found.face.is_none())
}

fn put_u32(memory: &mut dyn GuestMemory, at: u64, value: u32) {
    if at != 0 {
        let _ = memory.write_bytes_at(at, &value.to_le_bytes());
    }
}

fn put_ptr(memory: &mut dyn GuestMemory, at: u64, value: u64) {
    if at != 0 {
        write_ptr(memory, at, value);
    }
}

/// A blanket written at the out pointers (authentication, authorization,
/// principal, level, impersonation, identity, capabilities).
fn write_blanket(memory: &mut dyn GuestMemory, outs: &[u64], imp: u32) {
    let out = |i: usize| outs.get(i).copied().unwrap_or(0);
    put_u32(memory, out(0), AUTHN_WINNT);
    put_u32(memory, out(1), 0);
    put_ptr(memory, out(2), 0);
    put_u32(memory, out(3), LEVEL_PKT_PRIVACY);
    put_u32(memory, out(4), imp);
    put_ptr(memory, out(5), 0);
    put_u32(memory, out(6), 0);
}

/// The RPC_C_AUTHN_ services Microsoft's headers name.
fn authn_ok(authn: u32) -> bool {
    matches!(authn, 0 | 1 | 2 | 4 | 9 | 10 | 14 | 16 | 17 | 18 | 20 | 21 | 30 | 31 | 32 | 35 | 36 | 82 | 100 | u32::MAX)
}

/// SetBlanket of the proxy at `at`: its impersonation level kept.
fn set_blanket(ctx: &ApiContext, at: u64, authn: u32, level: u32, imp: u32) -> u64 {
    if !authn_ok(authn) || level > LEVEL_PKT_PRIVACY || imp > 4 {
        return E_INVALIDARG;
    }
    proxy::update(ctx, at, |p| p.imp = if imp == 0 { IMP_DEFAULT } else { imp });
    S_OK
}

/// CoCopyProxy's copy of the proxy `of`.
fn copy_of(ctx: &ApiContext, memory: &mut dyn GuestMemory, of: Proxy) -> u64 {
    if of.remote.is_none() {
        proxy::add_ref_direct(memory, of.real);
    }
    let mut made = Proxy::new(of.real, of.iid, of.owner, of.identity);
    made.copy = true;
    made.remote = of.remote;
    proxy::add(ctx, memory, made)
}

/// The object's own IClientSecurity's method `slot` called with `args`
/// (an object that is no proxy): E_NOINTERFACE when it has none.
fn objects_own(ctx: &ApiContext, memory: &mut dyn GuestMemory, object: u64, slot: u32, args: &[u64]) -> u64 {
    if proxy::get(ctx, object).is_some() {
        return E_NOINTERFACE;
    }
    let (_, security) = proxy::query_direct(ctx, memory, object, &IID_ICLIENTSECURITY);
    if security == 0 {
        return E_NOINTERFACE;
    }
    let hr = call_method(memory, security, slot, args).map_or(E_NOINTERFACE, |v| v & 0xFFFF_FFFF);
    proxy::release_direct(memory, security);
    hr
}

pub fn arg_count(name: &str) -> Option<usize> {
    match name {
        "CoSetProxyBlanket" | "CoQueryProxyBlanket" => Some(8),
        "CoCopyProxy" => Some(2),
        _ => None,
    }
}

pub fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &[u64]) -> Option<u64> {
    Some(match name {
        // CoSetProxyBlanket(proxy, authn, authz, principal, level, imp,
        // identity, capabilities).
        "CoSetProxyBlanket" => match (a[0], target(ctx, a[0])) {
            (0, _) => E_INVALIDARG,
            (at, Some(_)) => set_blanket(ctx, at, a[1] as u32, a[4] as u32, a[5] as u32),
            (object, None) => objects_own(ctx, memory, object, 4, &a[..8]),
        },
        // CoQueryProxyBlanket(proxy, &authn, &authz, &principal, &level,
        // &imp, &identity, &capabilities).
        "CoQueryProxyBlanket" => match (a[0], target(ctx, a[0])) {
            (0, _) => E_INVALIDARG,
            (_, Some(found)) => {
                write_blanket(memory, &a[1..8], found.imp);
                S_OK
            }
            (object, None) => objects_own(ctx, memory, object, 3, &a[..8]),
        },
        // CoCopyProxy(proxy, &copy).
        "CoCopyProxy" => match (a[0], a[1], target(ctx, a[0])) {
            (0, _, _) | (_, 0, _) => E_INVALIDARG,
            (_, out, Some(found)) => {
                let made = copy_of(ctx, memory, found);
                write_ptr(memory, out, made);
                if made == 0 {
                    0x8007_000E
                } else {
                    S_OK
                }
            }
            (object, out, None) => objects_own(ctx, memory, object, 5, &[object, out]),
        },
        _ => return None,
    })
}

/// Method `slot` of the manager's interface `face` at `this`, called with
/// the arguments `a` (`this` first).
pub fn method(ctx: &ApiContext, memory: &mut dyn GuestMemory, face: Face, this: u64, slot: usize, a: &[u64]) -> u64 {
    let arg = |i: usize| a.get(i).copied().unwrap_or(0);
    match (face, slot) {
        // QueryBlanket(proxy, &authn, &authz, &principal, &level, &imp,
        // &identity, &capabilities).
        (Face::ClientSecurity, 3) => {
            let outs: Vec<u64> = (2..9).map(arg).collect();
            match target(ctx, arg(1)) {
                Some(found) => {
                    write_blanket(memory, &outs, found.imp);
                    S_OK
                }
                None => {
                    write_blanket(memory, &outs, IMP_OTHER);
                    E_NOINTERFACE
                }
            }
        }
        // SetBlanket(proxy, authn, authz, principal, level, imp, identity,
        // capabilities).
        (Face::ClientSecurity, 4) => match target(ctx, arg(1)) {
            Some(_) => set_blanket(ctx, arg(1), arg(2) as u32, arg(5) as u32, arg(6) as u32),
            None => E_NOINTERFACE,
        },
        // CopyProxy(proxy, &copy).
        (Face::ClientSecurity, 5) => match (arg(2), target(ctx, arg(1))) {
            (0, _) => E_INVALIDARG,
            (out, Some(found)) => {
                let made = copy_of(ctx, memory, found);
                write_ptr(memory, out, made);
                S_OK
            }
            (out, None) => {
                write_ptr(memory, out, 0);
                E_NOINTERFACE
            }
        },
        (Face::MultiQi, 3) => multi_query(ctx, memory, this, arg(1) as u32, arg(2)),
        // Set(proxy, property, value), Query(proxy, property, &value).
        (Face::RpcOptions, 3) => {
            if target(ctx, arg(1)).is_some() {
                E_INVALIDARG
            } else {
                E_NOINTERFACE
            }
        }
        (Face::RpcOptions, 4) => match (target(ctx, arg(1)), arg(2)) {
            (None, _) => E_NOINTERFACE,
            // COMBND_SERVER_LOCALITY: SERVER_LOCALITY_PROCESS_LOCAL.
            (Some(_), 2) => {
                put_ptr(memory, arg(3), 0);
                S_OK
            }
            _ => E_INVALIDARG,
        },
        // CreateCall(riid, outer, riid2, &call).
        (Face::CallFactory, 3) => {
            put_ptr(memory, arg(4), 0);
            REGDB_E_READREGDB
        }
        // GetUnmarshalClass(riid, object, context, data, flags, &clsid).
        (Face::Marshal, 3) => {
            if arg(6) == 0 {
                return E_INVALIDARG;
            }
            let _ = memory.write_bytes_at(arg(6), &CLSID_STDMARSHAL);
            S_OK
        }
        // GetMarshalSizeMax(riid, object, context, data, flags, &size).
        (Face::Marshal, 4) => {
            if arg(6) == 0 {
                return E_INVALIDARG;
            }
            put_u32(memory, arg(6), MARSHAL_SIZE);
            S_OK
        }
        // DisconnectObject(reserved).
        (Face::Marshal, 8) => S_OK,
        _ => E_NOTIMPL,
    }
}

/// The out slots of a QueryMultipleInterfaces whose thread came off the
/// CPU, for the call made again (thread, interface, list, slots).
#[derive(Default)]
struct MultiPending {
    lists: Vec<(u32, u64, u64, u32)>,
}

/// IMultiQI::QueryMultipleInterfaces(count, list): each MULTI_QI {pIID,
/// pItf, hr} whose pItf is NULL asked for.
fn multi_query(ctx: &ApiContext, memory: &mut dyn GuestMemory, this: u64, count: u32, list: u64) -> u64 {
    let size = u64::from(memory.ptr_size());
    let entry = 2 * size + if size == 8 { 8 } else { 4 };
    let count = count.min(4096);
    let me = memory.current_thread();
    // The object's answers go to slots of OLE32's (the call made again
    // finds them), then to the entries.
    let found = ctx.shared.borrow().ext.find::<MultiPending>().and_then(|m| m.lists.iter().find(|l| l.0 == me && l.1 == this && l.2 == list).map(|l| l.3));
    let slots = match found {
        Some(slots) => slots,
        None => {
            let Some(slots) = ctx.shared.borrow_mut().heap.alloc((8 * count).max(8)) else { return 0x8007_000E };
            let _ = memory.write_bytes_at(u64::from(slots), &vec![0; (8 * count).max(8) as usize]);
            ctx.shared.borrow_mut().ext.get_mut::<MultiPending>().lists.push((me, this, list, slots));
            slots
        }
    };
    let (mut had, mut missed) = (0u32, 0u32);
    for index in 0..u64::from(count) {
        let at = list + index * entry;
        if super::typeinfo::read_ptr(memory, at + size) != 0 {
            had += 1;
            continue;
        }
        let riid = super::typeinfo::read_ptr(memory, at);
        let mut iid = [0u8; 16];
        if let Some(bytes) = memory.read_bytes_at(riid, 16) {
            iid.copy_from_slice(&bytes);
        }
        let slot = u64::from(slots) + 8 * index;
        let hr = if riid != 0 && !super::psreg::has_marshaller(ctx, &iid) && face_of(&iid).is_none() {
            write_ptr(memory, slot, 0);
            super::psreg::REGDB_E_IIDNOTREG
        } else {
            match proxy::query_interface(ctx, memory, this, riid, slot) {
                Some(hr) => hr & 0xFFFF_FFFF,
                None => return 0,
            }
        };
        let got = super::typeinfo::read_ptr(memory, slot);
        write_ptr(memory, at + size, if hr == S_OK { got } else { 0 });
        put_u32(memory, at + 2 * size, hr as u32);
        if hr == S_OK {
            had += 1;
        } else {
            missed += 1;
        }
    }
    ctx.shared.borrow_mut().ext.get_mut::<MultiPending>().lists.retain(|l| l.3 != slots);
    ctx.shared.borrow_mut().heap.free(slots);
    // (Had none: each one asked E_NOINTERFACE, as on Windows.)
    if had == 0 {
        for index in 0..u64::from(count) {
            put_u32(memory, list + index * entry + 2 * size, E_NOINTERFACE as u32);
        }
    }
    match (had, missed) {
        (_, 0) => S_OK,
        (0, _) => E_NOINTERFACE,
        _ => S_FALSE,
    }
}

#[cfg(test)]
#[path = "proxymgr_tests.rs"]
mod tests;
