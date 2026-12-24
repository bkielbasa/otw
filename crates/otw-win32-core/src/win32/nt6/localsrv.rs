//! Out-of-process activation (#1793), as measured on Windows
//! (`scripts/windows-oracle/com1622.c` round `ls`, the `ls` lines of
//! `testdata/com1793-windows.txt`):
//!
//! - A class object registered with CoRegisterClassObject for
//!   CLSCTX_LOCAL_SERVER is in the session's class table, for every
//!   process to have: REGCLS_MULTIPLEUSE and REGCLS_MULTI_SEPARATE for any
//!   number of activations, REGCLS_SINGLEUSE for one; REGCLS_SUSPENDED
//!   until CoResumeClassObjects; gone with CoRevokeClassObject (S_OK, for a
//!   cookie revoked or never handed out too) and with its process. The
//!   process's own CLSCTX_LOCAL_SERVER activation of it gives the object
//!   itself; its in-process activation finds it only when it was
//!   registered with REGCLS_MULTIPLEUSE (or for CLSCTX_INPROC_SERVER).
//! - CoCreateInstance and CoGetClassObject with CLSCTX_LOCAL_SERVER (or
//!   with in-process contexts too, when there is no in-process server) use
//!   a class object in the table (any process's, started by COM or not),
//!   else start the class's `LocalServer32` (its command line with
//!   ` -Embedding` after it, quoted or not as written, with the client's
//!   own token: an elevated client's server is elevated, at its integrity
//!   level; in C:\Windows\system32) and wait for it to register: 90 s for
//!   a server that runs on without registering, 30 s for one that ended;
//!   then CO_E_SERVER_EXEC_FAILURE. A class with no LocalServer32, none of
//!   a program that is there, or an empty one: REGDB_E_CLASSNOTREG,
//!   nothing started; one whose AppID names a LocalService that is not
//!   there: 0x80070424 (ERROR_SERVICE_DOES_NOT_EXIST), its LocalServer32
//!   not tried.
//! - CoCreateInstance's object is made in the server (its class object's
//!   IClassFactory::CreateInstance there) and the client gets a proxy of
//!   it; CoGetClassObject's client a proxy of the class object.
//! - CoAddRefServerProcess and CoReleaseServerProcess count up and down;
//!   once the count is back at 0 the process's class objects are
//!   stopping: an activation that finds them fails with
//!   CO_E_SERVER_EXEC_FAILURE at once, a later one starts another server.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::collections::BTreeMap;
use std::sync::{Mutex, MutexGuard, OnceLock};

use super::marshal::{self, Named};
use super::psreg::IID_IUNKNOWN;
use super::typeinfo::{call_method, read_ptr, write_ptr};
use crate::win32::{kobj, ApiContext, GuestMemory};

const S_OK: u64 = 0;
const E_NOINTERFACE: u64 = 0x8000_4002;
const E_OUTOFMEMORY: u64 = 0x8007_000E;
pub const REGDB_E_CLASSNOTREG: u64 = 0x8004_0154;
pub const CO_E_SERVER_EXEC_FAILURE: u64 = 0x8008_0005;
const CLASS_E_NOAGGREGATION: u64 = 0x8004_0110;

pub const CLSCTX_INPROC_SERVER: u32 = 0x1;
pub const CLSCTX_INPROC_HANDLER: u32 = 0x2;
pub const CLSCTX_LOCAL_SERVER: u32 = 0x4;

pub const REGCLS_SINGLEUSE: u32 = 0;
pub const REGCLS_MULTIPLEUSE: u32 = 1;
pub const REGCLS_MULTI_SEPARATE: u32 = 2;
pub const REGCLS_SUSPENDED: u32 = 4;

/// How long an activation waits for the server it started to register
/// (measured: 90 s for a server that runs on and never registers, 30 s
/// for one that ended at once).
pub const WAIT_MS: u64 = 90_000;
pub const WAIT_ENDED_MS: u64 = 30_000;
/// ERROR_SERVICE_DOES_NOT_EXIST as an HRESULT: a class whose AppID names
/// a LocalService that is not there (its LocalServer32 not tried).
pub const NO_SERVICE: u64 = 0x8007_0424;

const IID_ICLASSFACTORY: [u8; 16] = [1, 0, 0, 0, 0, 0, 0, 0, 0xC0, 0, 0, 0, 0, 0, 0, 0x46];

/// A class object of the session's table.
#[derive(Debug, Clone)]
struct Class {
    clsid: [u8; 16],
    pid: u32,
    cookie: u32,
    /// The table-strong OBJREF of its IUnknown in its process.
    objref: Vec<u8>,
    flags: u32,
    suspended: bool,
    stopping: bool,
    /// A REGCLS_SINGLEUSE one had.
    used: bool,
}

/// A server an activation started and waits for.
#[derive(Debug, Clone)]
struct Starting {
    clsid: [u8; 16],
    client: (u32, u32),
    server: u32,
    /// When it was started (`clock::uptime_ms`).
    at: u64,
}

/// The class object an activation took (its call into the server made
/// again after the thread came off the CPU).
#[derive(Debug, Clone)]
struct Chosen {
    clsid: [u8; 16],
    client: (u32, u32),
    objref: Vec<u8>,
}

#[derive(Debug, Default)]
struct Table {
    classes: Vec<Class>,
    starting: Vec<Starting>,
    chosen: Vec<Chosen>,
}

fn table() -> MutexGuard<'static, Table> {
    static TABLE: OnceLock<Mutex<Table>> = OnceLock::new();
    let mut table = TABLE.get_or_init(|| Mutex::new(Table::default())).lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    // (A process gone: its class objects and activations with it.)
    let running = |pid: u32| kobj::with(|k| k.running(pid));
    table.classes.retain(|c| running(c.pid));
    table.starting.retain(|s| running(s.client.0));
    table.chosen.retain(|c| running(c.client.0));
    table
}

/// The process's own registrations, by cookie: their context and flags,
/// and the table entry of a CLSCTX_LOCAL_SERVER one.
#[derive(Debug, Default)]
pub struct Registrations {
    by_cookie: BTreeMap<u32, Registration>,
    /// CoAddRefServerProcess's count.
    server_refs: u32,
}

#[derive(Debug, Clone, Copy)]
struct Registration {
    context: u32,
    flags: u32,
    entry: Option<u64>,
}

fn pid(ctx: &ApiContext) -> u32 {
    ctx.shared.borrow().pid
}

/// CoRegisterClassObject's work beyond the process's list (`com`): the
/// registration's context and flags kept; a CLSCTX_LOCAL_SERVER one in
/// the session's table (a table-strong entry of the object's IUnknown).
pub fn registered(ctx: &ApiContext, memory: &mut dyn GuestMemory, cookie: u32, clsid: &[u8; 16], object: u64, context: u32, flags: u32) {
    let mut registration = Registration { context, flags, entry: None };
    if context & CLSCTX_LOCAL_SERVER != 0 {
        if let Ok((entry, objref)) = marshal::table_entry(ctx, memory, object, &IID_IUNKNOWN) {
            registration.entry = Some(entry);
            let class = Class { clsid: *clsid, pid: pid(ctx), cookie, objref, flags, suspended: flags & REGCLS_SUSPENDED != 0, stopping: false, used: false };
            table().classes.push(class);
            kobj::notify();
        }
    }
    ctx.shared.borrow_mut().ext.get_mut::<Registrations>().by_cookie.insert(cookie, registration);
}

/// CoRevokeClassObject's work beyond the process's list: out of the
/// session's table, its entry let go.
pub fn revoked(ctx: &ApiContext, memory: &mut dyn GuestMemory, cookie: u32) {
    let me = pid(ctx);
    let registration = ctx.shared.borrow_mut().ext.get_mut::<Registrations>().by_cookie.remove(&cookie);
    table().classes.retain(|c| !(c.pid == me && c.cookie == cookie));
    if let Some(entry) = registration.and_then(|r| r.entry) {
        marshal::let_go(ctx, memory, entry, true);
    }
}

/// Whether the process's registration `cookie` serves an activation of
/// its own with `clsctx`: an in-process one when it was registered for
/// CLSCTX_INPROC_SERVER, or for CLSCTX_LOCAL_SERVER with
/// REGCLS_MULTIPLEUSE; a CLSCTX_LOCAL_SERVER one when it was registered
/// for that (and is not a REGCLS_SINGLEUSE one had). (A registration of
/// OTW's own, with nothing kept: in-process.)
pub fn serves(ctx: &ApiContext, cookie: u32, clsctx: u32) -> bool {
    let Some(registration) = ctx.shared.borrow().ext.find::<Registrations>().and_then(|r| r.by_cookie.get(&cookie).copied()) else {
        return clsctx & (CLSCTX_INPROC_SERVER | CLSCTX_INPROC_HANDLER) != 0;
    };
    let inproc = clsctx & (CLSCTX_INPROC_SERVER | CLSCTX_INPROC_HANDLER) != 0
        && (registration.context & CLSCTX_INPROC_SERVER != 0 || (registration.context & CLSCTX_LOCAL_SERVER != 0 && registration.flags & 3 == REGCLS_MULTIPLEUSE));
    let local = clsctx & CLSCTX_LOCAL_SERVER != 0 && registration.context & CLSCTX_LOCAL_SERVER != 0 && !used(ctx, cookie);
    inproc || local
}

fn used(ctx: &ApiContext, cookie: u32) -> bool {
    let me = pid(ctx);
    !table().classes.iter().any(|c| c.pid == me && c.cookie == cookie && !c.used)
}

/// The process's own CLSCTX_LOCAL_SERVER registration `cookie` had by an
/// activation of its own: a REGCLS_SINGLEUSE one is used up.
pub fn had(ctx: &ApiContext, cookie: u32) {
    let me = pid(ctx);
    if let Some(class) = table().classes.iter_mut().find(|c| c.pid == me && c.cookie == cookie && c.flags & 3 == REGCLS_SINGLEUSE) {
        class.used = true;
    }
}

/// CoResumeClassObjects (`suspend`: CoSuspendClassObjects): the process's
/// class objects taken by activations again (or not).
pub fn resume(ctx: &ApiContext, suspend: bool) -> u64 {
    let me = pid(ctx);
    for class in table().classes.iter_mut().filter(|c| c.pid == me) {
        class.suspended = suspend;
    }
    kobj::notify();
    S_OK
}

/// CoAddRefServerProcess (`up`) and CoReleaseServerProcess: the count
/// after; at 0 the process's class objects are stopping.
pub fn server_process(ctx: &ApiContext, up: bool) -> u64 {
    let count = {
        let mut shared = ctx.shared.borrow_mut();
        let registrations = shared.ext.get_mut::<Registrations>();
        registrations.server_refs = if up { registrations.server_refs.saturating_add(1) } else { registrations.server_refs.saturating_sub(1) };
        registrations.server_refs
    };
    if count == 0 && !up {
        let me = pid(ctx);
        for class in table().classes.iter_mut().filter(|c| c.pid == me) {
            class.stopping = true;
        }
    }
    u64::from(count)
}

/// What an activation is for.
#[derive(Debug, Clone, Copy)]
pub enum Want {
    /// CoCreateInstance: an object of the class, as `iid`.
    Instance([u8; 16]),
    /// CoGetClassObject: the class object, as `iid`.
    ClassObject([u8; 16]),
}

/// A string value of the registry, from the process's view, else the
/// other one.
fn string_value(ctx: &ApiContext, key: &str, value: &str) -> Option<String> {
    let x86 = crate::win32::wow64(ctx);
    let (kind, data) = crate::win32::registry::query_view(key, value, x86).or_else(|| crate::win32::registry::query_view(key, value, !x86))?;
    let text = String::from_utf8_lossy(&data).trim_end_matches('\0').trim().to_string();
    Some(if kind == 2 { crate::win32::env::expand(ctx, &text) } else { text })
}

/// How `clsid`'s server is started: Ok(the program and command line of
/// its `LocalServer32`, environment variables expanded) when there is one
/// whose program is there; Err(REGDB_E_CLASSNOTREG) when not;
/// Err(NO_SERVICE) for a class whose AppID names a LocalService that is
/// not there (measured: before LocalServer32). A service that is there is
/// not started (#1840): CO_E_SERVER_EXEC_FAILURE.
fn local_server(ctx: &ApiContext, clsid: &[u8; 16]) -> Result<(String, String), u64> {
    let class = format!("HKEY_CLASSES_ROOT\\CLSID\\{}", crate::win32::shell::guid_text(clsid));
    if let Some(appid) = string_value(ctx, &class, "AppID").filter(|a| !a.is_empty()) {
        if let Some(service) = string_value(ctx, &format!("HKEY_CLASSES_ROOT\\AppID\\{appid}"), "LocalService").filter(|s| !s.is_empty()) {
            let there = crate::win32::registry::key_exists(&format!("{}\\{service}", crate::win32::services::SERVICES));
            return Err(if there { CO_E_SERVER_EXEC_FAILURE } else { NO_SERVICE });
        }
    }
    let text = string_value(ctx, &format!("{class}\\LocalServer32"), "").ok_or(REGDB_E_CLASSNOTREG)?;
    if text.is_empty() {
        return Err(REGDB_E_CLASSNOTREG);
    }
    let (program, line) = crate::win32::services::program_of(&text);
    let there = crate::win32::crt::host_path_in(ctx, program.as_bytes()).is_some_and(|host| host.is_file());
    if there {
        Ok((program, line))
    } else {
        Err(REGDB_E_CLASSNOTREG)
    }
}

/// The server of `clsid` started with ` -Embedding`, as the client (its
/// token): its process.
fn start(ctx: &ApiContext, program: &str, line: &str) -> Option<u32> {
    let launcher = ctx.shared.borrow().launcher.0.clone()?;
    let options = crate::win32::LaunchOptions { standalone: true, ..Default::default() };
    let line = format!("{line} -Embedding");
    match launcher.start(ctx, program.as_bytes(), line.as_bytes(), b"C:\\WINDOWS\\SYSTEM32", options) {
        Ok(child) => Some(child),
        Err(error) => {
            if std::env::var_os("OTW_TRACE_COM").is_some() {
                eprintln!("[com] {program} did not start: {error}");
            }
            None
        }
    }
}

/// What an activation of `clsid` by this thread found: the class object it
/// took before, one of the table's now, or None.
fn take(clsid: &[u8; 16], client: (u32, u32)) -> Option<Vec<u8>> {
    let mut table = table();
    if let Some(chosen) = table.chosen.iter().find(|c| c.clsid == *clsid && c.client == client) {
        return Some(chosen.objref.clone());
    }
    let class = table.classes.iter_mut().find(|c| c.clsid == *clsid && c.pid != client.0 && !c.suspended && !c.stopping && !c.used)?;
    if class.flags & 3 == REGCLS_SINGLEUSE {
        class.used = true;
    }
    let objref = class.objref.clone();
    table.starting.retain(|s| !(s.clsid == *clsid && s.client == client));
    table.chosen.push(Chosen { clsid: *clsid, client, objref: objref.clone() });
    Some(objref)
}

fn done(clsid: &[u8; 16], client: (u32, u32)) {
    let mut table = table();
    table.chosen.retain(|c| !(c.clsid == *clsid && c.client == client));
    table.starting.retain(|s| !(s.clsid == *clsid && s.client == client));
}

/// Where this thread's activation of `clsid` stands without a class
/// object: Err(hr) when it failed, Ok to wait, after its server was
/// started if none was.
fn waiting(ctx: &ApiContext, clsid: &[u8; 16], client: (u32, u32)) -> Result<(), u64> {
    let now = crate::win32::clock::uptime_ms();
    let started = table().starting.iter().find(|s| s.clsid == *clsid && s.client == client).cloned();
    match started {
        Some(started) => {
            // (Its class objects stopping already: CoReleaseServerProcess
            // was at 0.)
            let stopping = table().classes.iter().any(|c| c.clsid == *clsid && c.pid == started.server && c.stopping);
            let ended = !kobj::with(|k| k.running(started.server));
            let waited = now.saturating_sub(started.at);
            if stopping || waited >= WAIT_MS || (ended && waited >= WAIT_ENDED_MS) {
                return Err(CO_E_SERVER_EXEC_FAILURE);
            }
            Ok(())
        }
        None => {
            let (program, line) = local_server(ctx, clsid)?;
            let Some(server) = start(ctx, &program, &line) else {
                return Err(CO_E_SERVER_EXEC_FAILURE);
            };
            table().starting.push(Starting { clsid: *clsid, client, server, at: now });
            Ok(())
        }
    }
}

/// An activation of `clsid` out of the process (`want`): its HRESULT and
/// the interface had (a proxy), or None when the thread came off the CPU
/// (the call is made again, and goes on from where it was).
pub fn activate(ctx: &ApiContext, memory: &mut dyn GuestMemory, clsid: &[u8; 16], want: Want) -> Option<(u64, u64)> {
    let client = (pid(ctx), memory.current_thread());
    let objref = loop {
        if let Some(objref) = take(clsid, client) {
            break objref;
        }
        if let Err(hr) = waiting(ctx, clsid, client) {
            done(clsid, client);
            return Some((hr, 0));
        }
        if super::apartment::here(ctx, memory) == memory.current_thread() {
            super::apartment::run_incoming(ctx, memory);
        }
        if !crate::win32::sync::pause(ctx, memory, 20) {
            return None;
        }
    };
    let Some((_, named)) = marshal::named_of(&objref) else {
        done(clsid, client);
        return Some((CO_E_SERVER_EXEC_FAILURE, 0));
    };
    let outcome = match want {
        Want::Instance(iid) => super::xcall::create(ctx, memory, &named, &iid),
        Want::ClassObject(iid) => super::xcall::unmarshal(ctx, memory, &Named { normal: false, ..named }, &IID_IUNKNOWN, &iid),
    }?;
    done(clsid, client);
    Some(outcome)
}

/// The class object `object` of this process (a registration that serves
/// the activation) had as `want` asks: CoCreateInstance's object of its
/// IClassFactory, CoGetClassObject's interface.
pub fn from_object(ctx: &ApiContext, memory: &mut dyn GuestMemory, object: u64, outer: u64, want: Want, out: u64) -> u64 {
    let Some(scratch) = ctx.shared.borrow_mut().heap.alloc(24) else { return E_OUTOFMEMORY };
    let (iid_at, slot) = (u64::from(scratch), u64::from(scratch) + 16);
    write_ptr(memory, slot, 0);
    let hr = match want {
        Want::ClassObject(iid) => {
            let _ = memory.write_bytes_at(iid_at, &iid);
            call_method(memory, object, 0, &[iid_at, out]).map_or(E_NOINTERFACE, |hr| hr & 0xFFFF_FFFF)
        }
        Want::Instance(iid) => {
            let _ = memory.write_bytes_at(iid_at, &IID_ICLASSFACTORY);
            let hr = call_method(memory, object, 0, &[iid_at, slot]).map_or(E_NOINTERFACE, |hr| hr & 0xFFFF_FFFF);
            let factory = read_ptr(memory, slot);
            if hr != S_OK || factory == 0 {
                if hr == S_OK { E_NOINTERFACE } else { hr }
            } else {
                let _ = memory.write_bytes_at(iid_at, &iid);
                let hr = call_method(memory, factory, 3, &[outer, iid_at, out]).map_or(E_NOINTERFACE, |hr| hr & 0xFFFF_FFFF);
                let _ = call_method(memory, factory, 2, &[]);
                hr
            }
        }
    };
    ctx.shared.borrow_mut().heap.free(scratch);
    hr
}

/// The process's registered class object for `clsid` that serves an
/// activation with `clsctx`: its cookie and object.
pub fn own(ctx: &ApiContext, clsid: &[u8; 16], clsctx: u32) -> Option<(u32, u64)> {
    let registered: Vec<(u32, u64)> = ctx.shared.borrow().class_objects.iter().filter(|c| c.clsid == *clsid).map(|c| (c.cookie, c.object)).collect();
    registered.into_iter().find(|&(cookie, _)| serves(ctx, cookie, clsctx))
}

/// CoCreateInstance (`want`: Instance) or CoGetClassObject (ClassObject)
/// out of the process, for `clsctx` with CLSCTX_LOCAL_SERVER: the process's
/// own registration's object itself, else another process's (a server
/// started for it if need be). The interface written at `out`; None when
/// the thread came off the CPU.
pub fn local(ctx: &ApiContext, memory: &mut dyn GuestMemory, clsid: &[u8; 16], outer: u64, want: Want, out: u64) -> Option<u64> {
    if let Some((cookie, object)) = own(ctx, clsid, CLSCTX_LOCAL_SERVER) {
        had(ctx, cookie);
        return Some(from_object(ctx, memory, object, outer, want, out));
    }
    if outer != 0 && matches!(want, Want::Instance(_)) {
        // (An outer object cannot hold one of another process.)
        return Some(CLASS_E_NOAGGREGATION);
    }
    let (hr, interface) = activate(ctx, memory, clsid, want)?;
    write_ptr(memory, out, if hr == S_OK { interface } else { 0 });
    Some(hr)
}

#[cfg(test)]
#[path = "localsrv_tests.rs"]
mod tests;
