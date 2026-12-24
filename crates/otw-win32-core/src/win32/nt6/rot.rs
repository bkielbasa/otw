//! The running object table (#1794): one for the session, as measured on
//! Windows (`scripts/windows-oracle/com1622.c` round `rot`, the `rot`
//! lines of `testdata/com1793-windows.txt`):
//!
//! - Register(flags, object, moniker, &cookie): S_OK and a cookie; for a
//!   moniker equal to one registered already MK_S_MONIKERALREADYREGISTERED
//!   and another cookie; ROTFLAGS_ALLOWANYCLIENT CO_E_WRONG_SERVER_IDENTITY
//!   (a program with no AppID of its own to run as), a cookie of 0; no
//!   object E_INVALIDARG. The table holds one reference of an object
//!   however often it is registered (with ROTFLAGS_REGISTRATIONKEEPSALIVE
//!   or not), let go with its last registration.
//! - Monikers are equal by their comparison data: a file moniker's path
//!   whatever its case, an item's item, a class moniker's class, a
//!   composite's parts. IsRunning S_OK or S_FALSE; GetObject the object
//!   itself in its own apartment, a proxy elsewhere (its calls run in the
//!   registering process), MK_E_UNAVAILABLE for none; NoteChangeTime and
//!   GetTimeOfLastChange the time given (MK_E_UNAVAILABLE for none);
//!   Revoke and NoteChangeTime of a cookie not the process's own (another
//!   process's, revoked, never handed out) E_INVALIDARG.
//! - EnumRunning gives every process's entries, each moniker of its kind
//!   (IsSystemMoniker) with its display name as registered. (Windows' order
//!   is its table's: neither the order of registration nor its reverse, the
//!   older of two equal monikers first; OTW gives the order of
//!   registration.)
//! - A process that ends takes its entries with it at once.
//! - RegisterActiveObject (oleaut32) registers the object under the item
//!   moniker `!{CLSID}`, GetActiveObject gets it (MK_E_UNAVAILABLE once
//!   RevokeActiveObject took it away).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::collections::BTreeMap;
use std::sync::{Mutex, MutexGuard, OnceLock};

use super::marshal;
use super::moniker::{self, Kind};
use super::psreg::IID_IUNKNOWN;
use super::typeinfo::{call_method, write_ptr};
use crate::win32::{kobj, ApiContext, GuestMemory};

const S_OK: u64 = 0;
const S_FALSE: u64 = 1;
const E_INVALIDARG: u64 = 0x8007_0057;
pub const MK_E_UNAVAILABLE: u64 = 0x8004_01E3;
pub const MK_S_MONIKERALREADYREGISTERED: u64 = 0x0004_01E7;
pub const CO_E_WRONG_SERVER_IDENTITY: u64 = 0x8000_4015;
pub const ROTFLAGS_REGISTRATIONKEEPSALIVE: u64 = 1;
pub const ROTFLAGS_ALLOWANYCLIENT: u64 = 2;

/// A moniker as another process makes it again: OTW's system monikers;
/// `Local` for one only its own process has (a pointer moniker, the
/// program's own).
#[derive(Debug, Clone, PartialEq)]
enum Saved {
    Plain(Kind),
    Composite(Vec<Saved>),
    Local,
}

#[derive(Debug, Clone)]
struct Running {
    pid: u32,
    cookie: u32,
    /// The moniker's comparison data.
    key: Vec<u8>,
    saved: Saved,
    /// A table-strong OBJREF of the object's IUnknown in its process.
    objref: Vec<u8>,
    time: u64,
}

#[derive(Debug, Default)]
struct Table {
    entries: Vec<Running>,
    next: u32,
}

fn table() -> MutexGuard<'static, Table> {
    static TABLE: OnceLock<Mutex<Table>> = OnceLock::new();
    let mut table = TABLE.get_or_init(|| Mutex::new(Table::default())).lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    table.entries.retain(|e| kobj::with(|k| k.running(e.pid)));
    table
}

/// What the process holds for its entries: each object's table entry (by
/// identity) and how many registrations share it, each cookie's moniker
/// (held) and object.
#[derive(Debug, Default)]
pub struct Held {
    objects: BTreeMap<u64, (u64, Vec<u8>, u32)>,
    cookies: BTreeMap<u32, (u64, u64)>,
}

fn pid(ctx: &ApiContext) -> u32 {
    ctx.shared.borrow().pid
}

fn upper(text: &[u16]) -> Vec<u8> {
    text.iter().flat_map(|&unit| moniker::upper_unit(unit).to_le_bytes()).collect()
}

/// A moniker's comparison data: its kind and what makes two of it equal.
fn key(ctx: &ApiContext, memory: &mut dyn GuestMemory, object: u64) -> Result<Vec<u8>, u64> {
    let Some(kind) = moniker::kind_of(ctx, object) else {
        // The program's own: its class and display name, else itself.
        let mut bytes = b"X".to_vec();
        match moniker::display_name(ctx, memory, object, 0) {
            Ok(name) => bytes.extend(upper(&name)),
            Err(_) => {
                bytes.extend_from_slice(&pid(ctx).to_le_bytes());
                bytes.extend_from_slice(&object.to_le_bytes());
            }
        }
        return Ok(bytes);
    };
    Ok(match kind {
        Kind::File { path, .. } => [b"F".to_vec(), upper(&path)].concat(),
        Kind::Item { item, .. } => [b"I".to_vec(), upper(item.as_deref().unwrap_or(&[]))].concat(),
        Kind::Class(clsid) => [b"K".as_slice(), &clsid].concat(),
        Kind::New { clsid, .. } => [b"N".as_slice(), &clsid].concat(),
        Kind::Anti(count) => [b"A".as_slice(), &count.to_le_bytes()].concat(),
        Kind::Pointer(target) => [b"P".as_slice(), &pid(ctx).to_le_bytes(), &target.to_le_bytes()].concat(),
        Kind::Composite(parts) => {
            let mut bytes = b"C".to_vec();
            for part in parts {
                let inner = key(ctx, memory, part)?;
                bytes.extend_from_slice(&(inner.len() as u32).to_le_bytes());
                bytes.extend(inner);
            }
            bytes
        }
    })
}

fn save(ctx: &ApiContext, object: u64) -> Saved {
    match moniker::kind_of(ctx, object) {
        Some(Kind::Composite(parts)) => Saved::Composite(parts.iter().map(|&part| save(ctx, part)).collect()),
        Some(Kind::Pointer(_)) | None => Saved::Local,
        Some(kind) => Saved::Plain(kind),
    }
}

/// `saved` made again in this process: a new moniker (one reference), or
/// 0.
fn rebuild(ctx: &ApiContext, memory: &mut dyn GuestMemory, saved: &Saved) -> u64 {
    match saved {
        Saved::Plain(kind) => moniker::new(ctx, memory, kind.clone()),
        Saved::Composite(parts) => {
            let mut made = Vec::new();
            for part in parts {
                let at = rebuild(ctx, memory, part);
                if at == 0 {
                    for at in made {
                        moniker::release(ctx, memory, at);
                    }
                    return 0;
                }
                made.push(at);
            }
            moniker::new(ctx, memory, Kind::Composite(made))
        }
        Saved::Local => 0,
    }
}

/// Register(flags, object, moniker): its HRESULT and cookie.
pub fn register(ctx: &ApiContext, memory: &mut dyn GuestMemory, flags: u64, object: u64, moniker_at: u64) -> (u64, u32) {
    if object == 0 || moniker_at == 0 {
        return (E_INVALIDARG, 0);
    }
    if flags & ROTFLAGS_ALLOWANYCLIENT != 0 {
        return (CO_E_WRONG_SERVER_IDENTITY, 0);
    }
    let key = match key(ctx, memory, moniker_at) {
        Ok(key) => key,
        Err(hr) => return (hr, 0),
    };
    let identity = super::proxy::identity_of(ctx, memory, object);
    let shared = ctx.shared.borrow().ext.find::<Held>().and_then(|h| h.objects.get(&identity).map(|(_, objref, _)| objref.clone()));
    let objref = match shared {
        Some(objref) => {
            if let Some(held) = ctx.shared.borrow_mut().ext.get_mut::<Held>().objects.get_mut(&identity) {
                held.2 += 1;
            }
            objref
        }
        None => match marshal::table_entry(ctx, memory, object, &IID_IUNKNOWN) {
            Ok((entry, objref)) => {
                ctx.shared.borrow_mut().ext.get_mut::<Held>().objects.insert(identity, (entry, objref.clone(), 1));
                objref
            }
            Err(hr) => return (hr, 0),
        },
    };
    let saved = save(ctx, moniker_at);
    let time = crate::win32::clock::now_filetime();
    let me = pid(ctx);
    let (cookie, again) = {
        let mut table = table();
        let again = table.entries.iter().any(|e| e.key == key);
        table.next = table.next.wrapping_add(1).max(1);
        let cookie = table.next;
        table.entries.push(Running { pid: me, cookie, key, saved, objref, time });
        (cookie, again)
    };
    moniker::add_ref(ctx, memory, moniker_at);
    ctx.shared.borrow_mut().ext.get_mut::<Held>().cookies.insert(cookie, (moniker_at, identity));
    (if again { MK_S_MONIKERALREADYREGISTERED } else { S_OK }, cookie)
}

/// Revoke(cookie): the process's own entry out of the table.
pub fn revoke(ctx: &ApiContext, memory: &mut dyn GuestMemory, cookie: u32) -> u64 {
    let me = pid(ctx);
    let found = {
        let mut table = table();
        let at = table.entries.iter().position(|e| e.pid == me && e.cookie == cookie);
        at.map(|at| table.entries.remove(at)).is_some()
    };
    if !found {
        return E_INVALIDARG;
    }
    let held = ctx.shared.borrow_mut().ext.get_mut::<Held>().cookies.remove(&cookie);
    if let Some((moniker_at, identity)) = held {
        moniker::release(ctx, memory, moniker_at);
        let gone = {
            let mut shared = ctx.shared.borrow_mut();
            let objects = &mut shared.ext.get_mut::<Held>().objects;
            match objects.get_mut(&identity) {
                Some(object) if object.2 > 1 => {
                    object.2 -= 1;
                    None
                }
                Some(_) => objects.remove(&identity).map(|(entry, ..)| entry),
                None => None,
            }
        };
        if let Some(entry) = gone {
            marshal::let_go(ctx, memory, entry, true);
        }
    }
    S_OK
}

/// The entry of a moniker equal to `moniker_at` (the oldest), if any.
fn find(ctx: &ApiContext, memory: &mut dyn GuestMemory, moniker_at: u64) -> Result<Option<Running>, u64> {
    let key = key(ctx, memory, moniker_at)?;
    Ok(table().entries.iter().find(|e| e.key == key).cloned())
}

/// IsRunning(moniker).
pub fn is_running(ctx: &ApiContext, memory: &mut dyn GuestMemory, moniker_at: u64) -> u64 {
    if moniker_at == 0 {
        return E_INVALIDARG;
    }
    match find(ctx, memory, moniker_at) {
        Ok(Some(_)) => S_OK,
        Ok(None) => S_FALSE,
        Err(hr) => hr,
    }
}

/// GetObject(moniker): its HRESULT and the object (the object itself in
/// its own process, a proxy in another), or None when the thread came off
/// the CPU asking that process (the call is made again).
pub fn get_object(ctx: &ApiContext, memory: &mut dyn GuestMemory, moniker_at: u64) -> Option<(u64, u64)> {
    if moniker_at == 0 {
        return Some((E_INVALIDARG, 0));
    }
    let running = match find(ctx, memory, moniker_at) {
        Ok(Some(running)) => running,
        Ok(None) => return Some((MK_E_UNAVAILABLE, 0)),
        Err(hr) => return Some((hr, 0)),
    };
    let Some((iid, named)) = marshal::named_of(&running.objref) else { return Some((MK_E_UNAVAILABLE, 0)) };
    if running.pid != pid(ctx) {
        return super::xcall::unmarshal(ctx, memory, &named, &iid, &iid);
    }
    Some(match marshal::import(ctx, memory, &running.objref) {
        Ok(0) => (MK_E_UNAVAILABLE, 0),
        Ok(object) => (S_OK, object),
        Err(hr) => (hr, 0),
    })
}

/// NoteChangeTime(cookie, time) of the process's own entry.
pub fn note_change_time(ctx: &ApiContext, cookie: u32, time: u64) -> u64 {
    let me = pid(ctx);
    match table().entries.iter_mut().find(|e| e.pid == me && e.cookie == cookie) {
        Some(entry) => {
            entry.time = time;
            S_OK
        }
        None => E_INVALIDARG,
    }
}

/// GetTimeOfLastChange(moniker): its HRESULT and the time.
pub fn time_of_last_change(ctx: &ApiContext, memory: &mut dyn GuestMemory, moniker_at: u64) -> (u64, u64) {
    if moniker_at == 0 {
        return (E_INVALIDARG, 0);
    }
    match find(ctx, memory, moniker_at) {
        Ok(Some(running)) => (S_OK, running.time),
        Ok(None) => (MK_E_UNAVAILABLE, 0),
        Err(hr) => (hr, 0),
    }
}

/// The monikers of the table's entries, in order, as this process has
/// them (each with a reference of the caller's): its own entries'
/// monikers themselves, the others' made again.
fn monikers(ctx: &ApiContext, memory: &mut dyn GuestMemory) -> Vec<u64> {
    let me = pid(ctx);
    let entries: Vec<Running> = table().entries.clone();
    let mut out = Vec::new();
    for entry in entries {
        if entry.pid == me {
            let held = ctx.shared.borrow().ext.find::<Held>().and_then(|h| h.cookies.get(&entry.cookie).map(|&(m, _)| m));
            if let Some(at) = held {
                moniker::add_ref(ctx, memory, at);
                out.push(at);
            }
            continue;
        }
        let at = rebuild(ctx, memory, &entry.saved);
        if at != 0 {
            out.push(at);
        }
    }
    out
}

/// IRunningObjectTable's method `name` (`Rot_...`) of the process's table
/// object, `a` its whole arguments (`this` first).
pub fn method(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &[u64]) -> Option<u64> {
    let arg = |i: usize| a.get(i).copied().unwrap_or(0);
    Some(match name {
        "Rot_Register" => {
            if arg(4) == 0 {
                return Some(E_INVALIDARG);
            }
            let (hr, cookie) = register(ctx, memory, arg(1), arg(2), arg(3));
            let _ = memory.write_bytes_at(arg(4), &cookie.to_le_bytes());
            hr
        }
        "Rot_Revoke" => revoke(ctx, memory, arg(1) as u32),
        "Rot_IsRunning" => is_running(ctx, memory, arg(1)),
        "Rot_GetObject" => {
            if arg(2) == 0 {
                return Some(E_INVALIDARG);
            }
            write_ptr(memory, arg(2), 0);
            // (0: the thread came off the CPU, the call is made again.)
            let Some((hr, object)) = get_object(ctx, memory, arg(1)) else { return Some(0) };
            write_ptr(memory, arg(2), object);
            hr
        }
        "Rot_NoteChangeTime" => {
            let time = memory.read_bytes_at(arg(2), 8).map(|b| u64::from_le_bytes(b.try_into().unwrap_or_default()));
            match time {
                Some(time) if arg(2) != 0 => note_change_time(ctx, arg(1) as u32, time),
                _ => E_INVALIDARG,
            }
        }
        "Rot_GetTimeOfLastChange" => {
            if arg(2) == 0 {
                return Some(E_INVALIDARG);
            }
            let (hr, time) = time_of_last_change(ctx, memory, arg(1));
            if hr == S_OK {
                let _ = memory.write_bytes_at(arg(2), &time.to_le_bytes());
            }
            hr
        }
        "Rot_EnumRunning" => {
            if arg(1) == 0 {
                return Some(E_INVALIDARG);
            }
            let parts = monikers(ctx, memory);
            let enumerator = moniker::new_enum(ctx, memory, parts.clone(), 0);
            // (The enumerator holds its own references.)
            for part in parts {
                moniker::release(ctx, memory, part);
            }
            write_ptr(memory, arg(1), enumerator);
            if enumerator == 0 {
                0x8007_000E
            } else {
                S_OK
            }
        }
        _ => return None,
    })
}

/// The item moniker `!{CLSID}` an active object is registered under.
fn active_moniker(ctx: &ApiContext, memory: &mut dyn GuestMemory, clsid: &[u8; 16]) -> u64 {
    let item: Vec<u16> = crate::win32::shell::guid_text(clsid).encode_utf16().collect();
    moniker::new(ctx, memory, Kind::Item { delim: Some(vec![u16::from(b'!')]), item: Some(item) })
}

fn guid_at(memory: &mut dyn GuestMemory, at: u64) -> [u8; 16] {
    let mut guid = [0u8; 16];
    if let Some(bytes) = memory.read_bytes_at(at, 16) {
        guid.copy_from_slice(&bytes);
    }
    guid
}

/// RegisterActiveObject(object, clsid, flags, &cookie): ACTIVEOBJECT_STRONG
/// (0) registers with ROTFLAGS_REGISTRATIONKEEPSALIVE.
pub fn register_active(ctx: &ApiContext, memory: &mut dyn GuestMemory, object: u64, clsid_at: u64, flags: u64, out: u64) -> u64 {
    if clsid_at == 0 || out == 0 {
        return E_INVALIDARG;
    }
    let clsid = guid_at(memory, clsid_at);
    let moniker_at = active_moniker(ctx, memory, &clsid);
    let keep = if flags & 1 == 0 { ROTFLAGS_REGISTRATIONKEEPSALIVE } else { 0 };
    let (hr, cookie) = register(ctx, memory, keep, object, moniker_at);
    moniker::release(ctx, memory, moniker_at);
    let _ = memory.write_bytes_at(out, &cookie.to_le_bytes());
    hr
}

/// GetActiveObject(clsid, reserved, &object); None when the thread came
/// off the CPU.
pub fn get_active(ctx: &ApiContext, memory: &mut dyn GuestMemory, clsid_at: u64, out: u64) -> Option<u64> {
    if clsid_at == 0 || out == 0 {
        return Some(E_INVALIDARG);
    }
    write_ptr(memory, out, 0);
    let clsid = guid_at(memory, clsid_at);
    let moniker_at = active_moniker(ctx, memory, &clsid);
    let got = get_object(ctx, memory, moniker_at);
    moniker::release(ctx, memory, moniker_at);
    let (hr, object) = got?;
    write_ptr(memory, out, object);
    Some(hr)
}

/// RevokeActiveObject(cookie, reserved).
pub fn revoke_active(ctx: &ApiContext, memory: &mut dyn GuestMemory, cookie: u32) -> u64 {
    revoke(ctx, memory, cookie)
}

/// IMoniker::BindToObject of a moniker in the table: the running object's
/// interface `iid` (at `iid_at`), written at `out`. None when it is not in
/// the table; Some(None) when the thread came off the CPU.
pub fn bind_running(ctx: &ApiContext, memory: &mut dyn GuestMemory, moniker_at: u64, iid_at: u64, out: u64) -> Option<Option<u64>> {
    if !matches!(find(ctx, memory, moniker_at), Ok(Some(_))) {
        return None;
    }
    let Some((hr, object)) = get_object(ctx, memory, moniker_at) else { return Some(None) };
    if hr != S_OK || object == 0 {
        return Some(Some(hr));
    }
    let hr = object_call(ctx, memory, object, 0, &[iid_at, out]);
    object_call(ctx, memory, object, 2, &[]);
    Some(Some(hr))
}

/// Method `slot` of `object`: a proxy's called here (its call into
/// another process may wait), any other through its vtable.
fn object_call(ctx: &ApiContext, memory: &mut dyn GuestMemory, object: u64, slot: u32, args: &[u64]) -> u64 {
    if super::proxy::get(ctx, object).is_some() {
        let all: Vec<u64> = core::iter::once(object).chain(args.iter().copied()).collect();
        return super::proxy::call(ctx, memory, &format!("OleProxy_{slot}"), &all).map_or(0x8000_4002, |o| o.value.into());
    }
    call_method(memory, object, slot, args).map_or(0x8000_4002, |hr| hr & 0xFFFF_FFFF)
}

#[cfg(test)]
#[path = "rot_tests.rs"]
mod tests;
