//! Binding monikers (#1623): IMoniker::BindToObject, BindToStorage,
//! IsRunning, GetTimeOfLastChange and ParseDisplayName, BindMoniker,
//! CoGetObject, and the display names MkParseDisplayName makes into
//! class, new and ProgID monikers, as measured on Windows (`ole1624.c`,
//! the `mkbind`, `mkparse`, `cogetobject` and `bindmoniker` lines):
//!
//! - a class moniker binds to its class object (CoGetClassObject with the
//!   IID asked), 0x8007007E (ERROR_MOD_NOT_FOUND) where there is none or
//!   it lacks the interface; with a moniker to its left, to the left's
//!   IClassActivator;
//! - a new moniker makes an object of its class (the class object's
//!   IClassFactory::CreateInstance);
//! - an item moniker asks the IOleItemContainer its left binds to:
//!   LockContainer(TRUE), then GetObject(item, BINDSPEED_INDEFINITE, bind
//!   context, IID) (GetObjectStorage for BindToStorage, IsRunning(item)),
//!   E_INVALIDARG with nothing to its left;
//! - a pointer moniker is its object's QueryInterface; a composite binds
//!   its last part with the others to its left; an anti moniker E_NOTIMPL;
//!   a file moniker of no file MK_E_CANTOPENFILE.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::moniker::*;
use super::typeinfo::{call_method, read_ptr, write_ptr};
use crate::win32::{ApiContext, GuestMemory};

const MK_E_CANTOPENFILE: u64 = 0x8004_01EA;
const MK_E_UNAVAILABLE: u64 = 0x8004_01E3;
const MK_E_NOOBJECT: u64 = 0x8004_01E5;
const MK_E_SYNTAX: u64 = 0x8004_01E4;
/// What binding a class with no class object answers.
const ERROR_MOD_NOT_FOUND: u64 = 0x8007_007E;
const REGDB_E_CLASSNOTREG: u64 = 0x8004_0154;

const IID_ICLASSFACTORY: [u8; 16] = [1, 0, 0, 0, 0, 0, 0, 0, 0xC0, 0, 0, 0, 0, 0, 0, 0x46];
const IID_IOLEITEMCONTAINER: [u8; 16] = [0x1C, 1, 0, 0, 0, 0, 0, 0, 0xC0, 0, 0, 0, 0, 0, 0, 0x46];
const IID_ICLASSACTIVATOR: [u8; 16] = [0x40, 1, 0, 0, 0, 0, 0, 0, 0xC0, 0, 0, 0, 0, 0, 0, 0x46];
const IID_IPARSEDISPLAYNAME: [u8; 16] = [0x1A, 1, 0, 0, 0, 0, 0, 0, 0xC0, 0, 0, 0, 0, 0, 0, 0x46];
/// What a new moniker asks of the moniker to its left first.
const IID_0000015E: [u8; 16] = [0x5E, 1, 0, 0, 0, 0, 0, 0, 0xC0, 0, 0, 0, 0, 0, 0, 0x46];
/// BINDSPEED_INDEFINITE.
const BINDSPEED_INDEFINITE: u64 = 1;
const CLSCTX_ALL: u64 = 0x17;

/// A guest copy of an IID and a pointer slot after it: (iid, slot).
fn iid_slot(ctx: &ApiContext, memory: &mut dyn GuestMemory, iid: &[u8; 16]) -> Option<(u64, u64)> {
    let at = u64::from(ctx.shared.borrow_mut().heap.alloc(24)?);
    let _ = memory.write_bytes_at(at, iid);
    write_ptr(memory, at + 16, 0);
    Some((at, at + 16))
}

/// `moniker.BindToObject(bind, left, iid)`: (hr, object).
fn bind_for(ctx: &ApiContext, memory: &mut dyn GuestMemory, moniker: u64, bind: u64, left: u64, iid: &[u8; 16]) -> (u64, u64) {
    let Some((at, slot)) = iid_slot(ctx, memory, iid) else { return (E_OUTOFMEMORY, 0) };
    let hr = method_or_ours(ctx, memory, moniker, 8, &[bind, left, at, slot]);
    let object = read_ptr(memory, slot);
    free(ctx, at);
    (hr, if hr == S_OK { object } else { 0 })
}

/// CoGetClassObject(clsid, iid): (hr, object), a class moniker's mapping
/// of none to ERROR_MOD_NOT_FOUND.
fn class_object(ctx: &ApiContext, memory: &mut dyn GuestMemory, clsid: &[u8; 16], iid: u64, out: u64) -> u64 {
    let hr = u64::from(crate::win32::com::get_class_object(ctx, memory, clsid, iid, out));
    if hr == REGDB_E_CLASSNOTREG || hr == E_NOINTERFACE {
        write_ptr(memory, out, 0);
        ERROR_MOD_NOT_FOUND
    } else {
        hr
    }
}

/// The moniker to the left of a composite's last part: the composite's
/// other parts after `left`.
fn left_of(ctx: &ApiContext, memory: &mut dyn GuestMemory, left: u64, parts: &[u64]) -> Result<u64, u64> {
    let mut whole = left;
    add_ref(ctx, memory, whole);
    for &part in parts {
        let next = super::moniker_compose::generic(ctx, memory, whole, part);
        release(ctx, memory, whole);
        whole = next?;
    }
    Ok(whole)
}

/// An item moniker's item as a guest string (freed by the caller).
fn item_text(ctx: &ApiContext, memory: &mut dyn GuestMemory, item: &Option<Vec<u16>>) -> u64 {
    task_string(ctx, memory, item.as_deref().unwrap_or(&[]))
}

/// The left's IOleItemContainer: (hr, container).
fn container_of(ctx: &ApiContext, memory: &mut dyn GuestMemory, bind: u64, left: u64) -> (u64, u64) {
    bind_for(ctx, memory, left, bind, 0, &IID_IOLEITEMCONTAINER)
}

/// IMoniker::BindToObject(bind context, left, iid, &object).
pub(super) fn bind_to_object(ctx: &ApiContext, memory: &mut dyn GuestMemory, this: u64, bind: u64, left: u64, iid: u64, out: u64) -> u64 {
    if out == 0 {
        return E_INVALIDARG;
    }
    write_ptr(memory, out, 0);
    let Some(kind) = kind_of(ctx, this) else { return E_UNEXPECTED };
    match kind {
        Kind::Class(clsid) if left != 0 => {
            let (hr, activator) = bind_for(ctx, memory, left, bind, 0, &IID_ICLASSACTIVATOR);
            if hr != S_OK {
                return hr;
            }
            // IClassActivator::GetClassObject(clsid, context, locale, iid, out)
            let at = guest_bytes(ctx, memory, &clsid);
            let hr = call_method(memory, activator, 3, &[at, CLSCTX_ALL, 0, iid, out]).map_or(E_NOTIMPL, |hr| hr & 0xFFFF_FFFF);
            free(ctx, at);
            release(ctx, memory, activator);
            hr
        }
        Kind::Class(clsid) => {
            // The class object, asked for twice (as Windows' class moniker
            // asks: the class object's QueryInterface called twice).
            let hr = class_object(ctx, memory, &clsid, iid, out);
            let object = read_ptr(memory, out);
            if hr != S_OK || object == 0 {
                return hr;
            }
            let _ = call_method(memory, object, 2, &[]);
            class_object(ctx, memory, &clsid, iid, out)
        }
        Kind::New { clsid, .. } => {
            let factory = if left != 0 {
                // The left's (its own IIDs first), measured only failing.
                let mut found = 0;
                for asked in [IID_0000015E, IID_ICLASSACTIVATOR, IID_ICLASSFACTORY] {
                    let (hr, object) = bind_for(ctx, memory, left, bind, 0, &asked);
                    if hr == S_OK && asked == IID_ICLASSFACTORY {
                        found = object;
                    } else if hr == S_OK {
                        release(ctx, memory, object);
                    }
                }
                if found == 0 {
                    return E_NOINTERFACE;
                }
                found
            } else {
                let Some((at, slot)) = iid_slot(ctx, memory, &IID_ICLASSFACTORY) else { return E_OUTOFMEMORY };
                let hr = u64::from(crate::win32::com::get_class_object(ctx, memory, &clsid, at, slot));
                let factory = read_ptr(memory, slot);
                free(ctx, at);
                if hr != S_OK || factory == 0 {
                    return if hr == S_OK { E_NOINTERFACE } else { hr };
                }
                factory
            };
            // IClassFactory::CreateInstance(outer, iid, out)
            let hr = call_method(memory, factory, 3, &[0, iid, out]).map_or(E_NOTIMPL, |hr| hr & 0xFFFF_FFFF);
            let _ = call_method(memory, factory, 2, &[]);
            hr
        }
        Kind::Item { item, .. } => {
            if left == 0 {
                return E_INVALIDARG;
            }
            let (hr, container) = container_of(ctx, memory, bind, left);
            if hr != S_OK {
                return hr;
            }
            let _ = call_method(memory, container, 5, &[1]);
            let text = item_text(ctx, memory, &item);
            let hr = call_method(memory, container, 6, &[text, BINDSPEED_INDEFINITE, bind, iid, out]).map_or(E_NOTIMPL, |hr| hr & 0xFFFF_FFFF);
            free(ctx, text);
            release(ctx, memory, container);
            hr
        }
        Kind::Pointer(target) => {
            if target == 0 {
                return E_UNEXPECTED;
            }
            call_method(memory, target, 0, &[iid, out]).map_or(E_NOINTERFACE, |hr| hr & 0xFFFF_FFFF)
        }
        Kind::Composite(parts) => {
            let Some((&last, rest)) = parts.split_last() else { return E_INVALIDARG };
            let whole = match left_of(ctx, memory, left, rest) {
                Ok(whole) => whole,
                Err(hr) => return hr,
            };
            let hr = method_or_ours(ctx, memory, last, 8, &[bind, whole, iid, out]);
            release(ctx, memory, whole);
            hr
        }
        Kind::File { path, .. } => {
            // The running object first, wherever it was registered (#1794).
            if let Some(found) = super::rot::bind_running(ctx, memory, this, iid, out) {
                return found.unwrap_or(0);
            }
            if !file_exists(ctx, &path) {
                return MK_E_CANTOPENFILE;
            }
            E_NOTIMPL
        }
        Kind::Anti(_) => E_NOTIMPL,
    }
}

fn file_exists(ctx: &ApiContext, path: &[u16]) -> bool {
    let path = crate::win32::crt::wide_path(path);
    crate::win32::crt::host_path_in(ctx, &path).is_some_and(|host| host.exists())
}

/// IMoniker::BindToStorage(bind context, left, iid, &object).
pub(super) fn bind_to_storage(ctx: &ApiContext, memory: &mut dyn GuestMemory, this: u64, bind: u64, left: u64, iid: u64, out: u64) -> u64 {
    if out == 0 {
        return E_INVALIDARG;
    }
    write_ptr(memory, out, 0);
    let Some(kind) = kind_of(ctx, this) else { return E_UNEXPECTED };
    match kind {
        Kind::Class(clsid) if left == 0 => class_object(ctx, memory, &clsid, iid, out),
        Kind::Item { item, .. } => {
            if left == 0 {
                return E_INVALIDARG;
            }
            let (hr, container) = container_of(ctx, memory, bind, left);
            if hr != S_OK {
                return hr;
            }
            let _ = call_method(memory, container, 5, &[1]);
            let text = item_text(ctx, memory, &item);
            let hr = call_method(memory, container, 7, &[text, bind, iid, out]).map_or(E_NOTIMPL, |hr| hr & 0xFFFF_FFFF);
            free(ctx, text);
            release(ctx, memory, container);
            hr
        }
        Kind::Pointer(target) if target != 0 => call_method(memory, target, 0, &[iid, out]).map_or(E_NOINTERFACE, |hr| hr & 0xFFFF_FFFF),
        Kind::Composite(parts) => {
            let Some((&last, rest)) = parts.split_last() else { return E_INVALIDARG };
            let whole = match left_of(ctx, memory, left, rest) {
                Ok(whole) => whole,
                Err(hr) => return hr,
            };
            let hr = method_or_ours(ctx, memory, last, 9, &[bind, whole, iid, out]);
            release(ctx, memory, whole);
            hr
        }
        _ => E_NOTIMPL,
    }
}

/// IMoniker::IsRunning(bind context, left, newly running).
pub(super) fn is_running(ctx: &ApiContext, memory: &mut dyn GuestMemory, this: u64, bind: u64, left: u64, newly: u64) -> u64 {
    let Some(kind) = kind_of(ctx, this) else { return E_UNEXPECTED };
    match kind {
        Kind::Class(_) => E_NOTIMPL,
        Kind::Pointer(_) => S_OK,
        Kind::Item { item: None, .. } => E_INVALIDARG,
        Kind::Item { item, .. } => {
            // Running if its container is: asked only of a running left.
            if left == 0 || method_or_ours(ctx, memory, left, 15, &[bind, 0, 0]) != S_OK {
                return S_FALSE;
            }
            let (hr, container) = container_of(ctx, memory, bind, left);
            if hr != S_OK {
                return S_FALSE;
            }
            let text = item_text(ctx, memory, &item);
            let hr = call_method(memory, container, 8, &[text]).map_or(E_NOTIMPL, |hr| hr & 0xFFFF_FFFF);
            free(ctx, text);
            release(ctx, memory, container);
            hr
        }
        Kind::Composite(parts) => {
            let Some((&last, rest)) = parts.split_last() else { return E_INVALIDARG };
            let whole = match left_of(ctx, memory, left, rest) {
                Ok(whole) => whole,
                Err(hr) => return hr,
            };
            let hr = method_or_ours(ctx, memory, last, 15, &[bind, whole, newly]);
            release(ctx, memory, whole);
            hr
        }
        // In the running object table or not (#1794).
        Kind::File { .. } => super::rot::is_running(ctx, memory, this),
        Kind::Anti(_) | Kind::New { .. } => S_FALSE,
    }
}

/// IMoniker::GetTimeOfLastChange(bind context, left, &time).
pub(super) fn time_of_last_change(ctx: &ApiContext, memory: &mut dyn GuestMemory, this: u64, bind: u64, left: u64, out: u64) -> u64 {
    let Some(kind) = kind_of(ctx, this) else { return E_UNEXPECTED };
    match kind {
        Kind::Class(_) | Kind::New { .. } => MK_E_UNAVAILABLE,
        // Its container's (a missing file's MK_E_NOOBJECT after one).
        Kind::Item { .. } if left != 0 => method_or_ours(ctx, memory, left, 16, &[bind, 0, out]),
        Kind::Item { .. } => MK_E_NOTBINDABLE,
        Kind::Anti(_) | Kind::Pointer(_) => E_NOTIMPL,
        Kind::File { path, .. } => {
            if !file_exists(ctx, &path) {
                return MK_E_NOOBJECT;
            }
            if out != 0 {
                let _ = memory.write_bytes_at(out, &crate::win32::clock::now_filetime().to_le_bytes());
            }
            S_OK
        }
        Kind::Composite(parts) => {
            let Some((&last, rest)) = parts.split_last() else { return E_INVALIDARG };
            let whole = match left_of(ctx, memory, left, rest) {
                Ok(whole) => whole,
                Err(hr) => return hr,
            };
            let hr = method_or_ours(ctx, memory, last, 16, &[bind, whole, out]);
            release(ctx, memory, whole);
            hr
        }
    }
}

/// IMoniker::ParseDisplayName(bind context, left, name, &eaten, &out): a
/// class moniker's class object's IParseDisplayName parses it.
#[allow(clippy::too_many_arguments)]
pub(super) fn parse_display_name(ctx: &ApiContext, memory: &mut dyn GuestMemory, this: u64, bind: u64, left: u64, name: u64, eaten: u64, out: u64) -> u64 {
    if out == 0 || eaten == 0 {
        return E_INVALIDARG;
    }
    write_ptr(memory, out, 0);
    let Some(Kind::Class(_)) = kind_of(ctx, this) else { return E_NOTIMPL };
    // What it binds to (the class object) as an IParseDisplayName.
    let (hr, parser) = bind_for(ctx, memory, this, bind, left, &IID_IPARSEDISPLAYNAME);
    if hr != S_OK || parser == 0 {
        return hr;
    }
    let hr = call_method(memory, parser, 3, &[bind, name, eaten, out]).map_or(E_NOTIMPL, |hr| hr & 0xFFFF_FFFF);
    let _ = call_method(memory, parser, 2, &[]);
    hr
}

/// A GUID's text (36 characters, or 38 in braces) at the start of `text`:
/// the GUID and how many units it took.
fn guid_prefix(text: &[u16]) -> Option<([u8; 16], usize)> {
    let braced = text.first() == Some(&u16::from(b'{'));
    let length = if braced { 38 } else { 36 };
    let part = String::from_utf16(text.get(..length)?).ok()?;
    let inner = if braced { part.strip_prefix('{')?.strip_suffix('}')? } else { &part };
    let shape = inner.char_indices().all(|(i, c)| if [8, 13, 18, 23].contains(&i) { c == '-' } else { c.is_ascii_hexdigit() });
    (shape && inner.len() == 36).then(|| (crate::win32::com::guid(inner), length))
}

fn starts_with_ci(text: &[u16], prefix: &str) -> bool {
    text.len() >= prefix.len() && String::from_utf16_lossy(&text[..prefix.len()]).eq_ignore_ascii_case(prefix)
}

/// MkParseDisplayName of what is not a path: `clsid:GUID[:]` (a class
/// moniker, the rest parsed by its class object), `new:ProgID` or
/// `new:GUID` (a new moniker, all of it eaten), `@ProgID` or `ProgID:...`
/// (the class object's IParseDisplayName, else a new object's, parses all
/// of it). None: not one of these.
pub(super) fn parse_name(ctx: &ApiContext, memory: &mut dyn GuestMemory, bind: u64, name: u64, text: &[u16]) -> Option<(u64, u32, u64)> {
    if starts_with_ci(text, "clsid:") {
        let Some((clsid, length)) = guid_prefix(&text[6..]) else { return Some((MK_E_SYNTAX, 0, 0)) };
        let mut used = 6 + length;
        if text.get(used) == Some(&u16::from(b':')) {
            used += 1;
        }
        let class = new(ctx, memory, Kind::Class(clsid));
        if class == 0 || used == text.len() {
            return Some((if class == 0 { E_OUTOFMEMORY } else { S_OK }, used as u32, class));
        }
        // The rest: the class moniker's ParseDisplayName.
        let Some(at) = ctx.shared.borrow_mut().heap.alloc(16) else { return Some((E_OUTOFMEMORY, used as u32, class)) };
        let at = u64::from(at);
        let _ = memory.write_bytes_at(at, &[0; 16]);
        let hr = parse_display_name(ctx, memory, class, bind, 0, name + 2 * used as u64, at, at + 8);
        let more = memory.read_u32(at as u32).unwrap_or(0);
        let parsed = read_ptr(memory, at + 8);
        free(ctx, at);
        if hr != S_OK {
            return Some((hr, used as u32, class));
        }
        let whole = super::moniker_compose::generic(ctx, memory, class, parsed);
        release(ctx, memory, class);
        release(ctx, memory, parsed);
        return Some(match whole {
            Ok(whole) => (S_OK, used as u32 + more, whole),
            Err(hr) => (hr, 0, 0),
        });
    }
    if starts_with_ci(text, "new:") {
        let rest = &text[4..];
        let clsid = match guid_prefix(rest) {
            Some((clsid, length)) if length == rest.len() => Some(clsid),
            _ => crate::win32::com::class_of_progid(&String::from_utf16_lossy(rest)),
        };
        let Some(clsid) = clsid else { return Some((MK_E_SYNTAX, 0, 0)) };
        let moniker = new(ctx, memory, Kind::New { clsid, name: rest.to_vec() });
        return Some(if moniker == 0 { (E_OUTOFMEMORY, 0, 0) } else { (S_OK, text.len() as u32, moniker) });
    }
    // A ProgID: after '@', or before ':'.
    let colon = text.iter().position(|&c| c == u16::from(b':'));
    let progid = match (text.first() == Some(&u16::from(b'@')), colon) {
        (true, _) => &text[1..colon.unwrap_or(text.len())],
        (false, Some(colon)) => &text[..colon],
        (false, None) => return None,
    };
    let clsid = crate::win32::com::class_of_progid(&String::from_utf16_lossy(progid))?;
    Some(progid_parse(ctx, memory, &clsid, bind, name))
}

/// A ProgID's class parses the whole name: its class object's
/// IParseDisplayName, else (an object made for it) the new object's.
fn progid_parse(ctx: &ApiContext, memory: &mut dyn GuestMemory, clsid: &[u8; 16], bind: u64, name: u64) -> (u64, u32, u64) {
    let Some((at, slot)) = iid_slot(ctx, memory, &IID_IPARSEDISPLAYNAME) else { return (E_OUTOFMEMORY, 0, 0) };
    let mut hr = u64::from(crate::win32::com::get_class_object(ctx, memory, clsid, at, slot));
    if hr != S_OK {
        write_ptr(memory, slot, 0);
        hr = u64::from(crate::win32::com::create_instance(ctx, memory, clsid, 0, at, slot));
    }
    let parser = read_ptr(memory, slot);
    if hr != S_OK || parser == 0 {
        free(ctx, at);
        return (if hr == S_OK { E_NOINTERFACE } else { hr }, 0, 0);
    }
    let _ = memory.write_bytes_at(at, &[0; 16]);
    let hr = call_method(memory, parser, 3, &[bind, name, at, at + 8]).map_or(E_NOTIMPL, |hr| hr & 0xFFFF_FFFF);
    let eaten = memory.read_u32(at as u32).unwrap_or(0);
    let moniker = read_ptr(memory, at + 8);
    let _ = call_method(memory, parser, 2, &[]);
    free(ctx, at);
    (hr, eaten, if hr == S_OK { moniker } else { 0 })
}

/// A new bind context (`CreateBindCtx`, the leaf's), or 0.
fn bind_context(ctx: &ApiContext, memory: &mut dyn GuestMemory) -> u64 {
    let Some(at) = ctx.shared.borrow_mut().heap.alloc(8) else { return 0 };
    let _ = memory.write_bytes(at, &[0; 8]);
    let hr = super::win32(ctx, memory, "ole32.dll", "CreateBindCtx", &[0, at]);
    let bind = if hr == 0 { read_ptr(memory, u64::from(at)) } else { 0 };
    ctx.shared.borrow_mut().heap.free(at);
    bind
}

/// BindMoniker(moniker, options, iid, &object): with a bind context of
/// its own; options other than 0 E_INVALIDARG.
pub(super) fn bind_moniker(ctx: &ApiContext, memory: &mut dyn GuestMemory, moniker: u64, options: u32, iid: u64, out: u64) -> u64 {
    if out == 0 {
        return E_INVALIDARG;
    }
    write_ptr(memory, out, 0);
    if moniker == 0 || options != 0 {
        return E_INVALIDARG;
    }
    let bind = bind_context(ctx, memory);
    let hr = method_or_ours(ctx, memory, moniker, 8, &[bind, 0, iid, out]);
    if bind != 0 {
        let _ = call_method(memory, bind, 2, &[]);
    }
    hr
}

/// CoGetObject(name, bind options, iid, &object): the name parsed
/// (MkParseDisplayName) and bound.
pub(super) fn co_get_object(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: u64, options: u64, iid: u64, out: u64) -> u64 {
    if out == 0 {
        return E_INVALIDARG;
    }
    write_ptr(memory, out, 0);
    if name == 0 {
        return E_INVALIDARG;
    }
    let bind = bind_context(ctx, memory);
    if bind != 0 && options != 0 {
        // (Whatever its size: Windows takes a BIND_OPTS of 4 bytes too.)
        let _ = call_method(memory, bind, 6, &[options]);
    }
    let text = super::guidstr::read_wide(memory, name);
    let (hr, _, moniker) = super::mkparse::parse_text(ctx, memory, bind, name, &text);
    let hr = if hr == S_OK && moniker != 0 {
        method_or_ours(ctx, memory, moniker, 8, &[bind, 0, iid, out])
    } else {
        hr
    };
    release(ctx, memory, moniker);
    if bind != 0 {
        let _ = call_method(memory, bind, 2, &[]);
    }
    hr
}
