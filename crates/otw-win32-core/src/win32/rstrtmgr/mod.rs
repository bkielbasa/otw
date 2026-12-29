//! RSTRTMGR: the Restart Manager (#1866). An installer registers the files
//! it is to replace, is told which programs have them open or loaded, and
//! may have those closed (Inno Setup's CloseApplications, MSI's files in
//! use); calibre names who keeps a book's file. As measured on Windows
//! Server 2025 and 2022, 32- and 64-bit
//! (`scripts/windows-oracle/rm1866.c`, `testdata/rm1866-windows.txt`):
//!
//! - RmStartSession: handles from 0 up, not used again; a key of 32
//!   lowercase hexadecimal digits; 64 sessions, then
//!   ERROR_MAX_SESSIONS_REACHED. RmJoinSession by the key: a handle that
//!   may only register resources, the rest is
//!   ERROR_SESSION_CREDENTIAL_CONFLICT.
//! - RmRegisterResources takes any name, a file not there too; a folder is
//!   ERROR_ACCESS_DENIED and a name no file can have ERROR_INVALID_HANDLE,
//!   once, at the next RmGetList. After RmShutdown it is
//!   ERROR_REQUEST_OUT_OF_SEQUENCE, as RmShutdown is after RmRestart and
//!   RmRestart before RmShutdown.
//! - RmGetList: the programs with a handle that reads, writes or deletes a
//!   file, by any of its names, or with it loaded as a DLL or run
//!   (`shares::holders`). One listed once stays in the session's list,
//!   its status telling how it is now. Its name is the program's
//!   FileDescription, else its file name without `.exe`.
//! - RmShutdown asks the programs and waits ([`closing`]). The caller
//!   itself, a system process, or one the caller may not end:
//!   ERROR_FAIL_NOACTION_REBOOT, with why in the list's reasons. One that
//!   did not end: ERROR_FAIL_SHUTDOWN.
//!
//! What OTW does not do: stop a service (it is listed, and a shutdown it
//! would take part in fails with nobody asked), start programs again
//! (RegisterApplicationRestart is not kept, so no program is listed as
//! restartable and RmRestart has none to start) and filters.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, Weak};

use crate::win32::{kobj, procs, services, shares, ApiContext, ApiOutcome, GuestMemory, GuestMemoryAt};

mod apps;
mod closing;
mod shutdown;

use apps::App;

pub const DLL: &str = "rstrtmgr.dll";

const ERROR_ACCESS_DENIED: u32 = 5;
const ERROR_INVALID_HANDLE: u32 = 6;
const ERROR_BAD_ARGUMENTS: u32 = 160;
const ERROR_MORE_DATA: u32 = 234;
const ERROR_FAIL_NOACTION_REBOOT: u32 = 350;
const ERROR_FAIL_SHUTDOWN: u32 = 351;
const ERROR_MAX_SESSIONS_REACHED: u32 = 353;
/// ERROR_REQUEST_OUT_OF_SEQUENCE.
const OUT_OF_SEQUENCE: u32 = 776;
const ERROR_SESSION_CREDENTIAL_CONFLICT: u32 = 1219;
const ERROR_CANCELLED: u32 = 1223;

const MAX_SESSIONS: usize = 64;

/// A file registered: its host path, asked who has it each time.
type File = String;

#[derive(Debug, Default)]
struct Session {
    files: Vec<File>,
    /// Processes by their ids and when they started (a FILETIME).
    processes: Vec<(u32, u64)>,
    services: Vec<String>,
    /// What a name registered is refused for, at the next list.
    refused: Option<u32>,
    /// The programs listed so far.
    apps: Vec<App>,
    /// RmShutdown was called; and RmRestart after it.
    shut: bool,
    restarted: bool,
    /// The programs being closed, while RmShutdown's thread is off the CPU.
    closing: Option<shutdown::Task>,
    /// RmCancelCurrentTask: the RmShutdown on its way is to stop (the next
    /// one forgets it).
    cancelled: bool,
}

type Shared = Arc<Mutex<Session>>;

fn lock(session: &Shared) -> MutexGuard<'_, Session> {
    session.lock().unwrap_or_else(PoisonError::into_inner)
}

#[derive(Clone, Debug)]
struct Handle {
    session: Shared,
    /// Of RmJoinSession: it only registers.
    joined: bool,
}

/// A process's session handles.
#[derive(Debug, Default)]
struct Handles {
    next: u32,
    open: BTreeMap<u32, Handle>,
}

impl Handles {
    fn add(&mut self, handle: Handle) -> Result<u32, u32> {
        if self.open.len() >= MAX_SESSIONS {
            return Err(ERROR_MAX_SESSIONS_REACHED);
        }
        let number = self.next;
        self.next += 1;
        self.open.insert(number, handle);
        Ok(number)
    }
}

/// Every session there is, by its key, for RmJoinSession of any process.
static KEYS: Mutex<Vec<(String, Weak<Mutex<Session>>)>> = Mutex::new(Vec::new());

fn keys() -> MutexGuard<'static, Vec<(String, Weak<Mutex<Session>>)>> {
    let mut keys = KEYS.lock().unwrap_or_else(PoisonError::into_inner);
    keys.retain(|(_, session)| session.strong_count() != 0);
    keys
}

pub fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "RmEndSession" | "RmCancelCurrentTask" => 1,
        "RmJoinSession" => 2,
        "RmStartSession" | "RmShutdown" | "RmRestart" => 3,
        "RmGetList" => 5,
        "RmRegisterResources" => 7,
        _ => return None,
    })
}

/// Whether no file can have the name `path`.
fn bad_name(path: &str) -> bool {
    path.chars().any(|c| matches!(c, '|' | '<' | '>' | '"' | '*') || c < ' ') || path.trim_start_matches("\\\\?\\").contains('?')
}

fn start_session(ctx: &ApiContext, memory: &mut dyn GuestMemory, out: u64, key_at: u64) -> u32 {
    if out == 0 || key_at == 0 {
        return ERROR_BAD_ARGUMENTS;
    }
    let session = Shared::default();
    let added = ctx.shared.borrow_mut().ext.get_mut::<Handles>().add(Handle { session: session.clone(), joined: false });
    let number = match added {
        Ok(number) => number,
        Err(code) => return code,
    };
    let key: String = crate::win32::security::store::random(16).iter().map(|byte| format!("{byte:02x}")).collect();
    let _ = memory.write_u32_at(out, number);
    crate::win32::nt6::write_text_at(memory, key_at, &key, true);
    keys().push((key, Arc::downgrade(&session)));
    0
}

fn join_session(ctx: &ApiContext, memory: &mut dyn GuestMemory, out: u64, key_at: u64) -> u32 {
    if out == 0 || key_at == 0 {
        return ERROR_BAD_ARGUMENTS;
    }
    let key = crate::win32::nt6::read_text_at(memory, key_at, true);
    let found = keys().iter().find(|(k, _)| *k == key).and_then(|(_, session)| session.upgrade());
    let Some(session) = found else { return ERROR_SESSION_CREDENTIAL_CONFLICT };
    let added = ctx.shared.borrow_mut().ext.get_mut::<Handles>().add(Handle { session, joined: true });
    match added {
        Ok(number) => {
            let _ = memory.write_u32_at(out, number);
            0
        }
        Err(code) => code,
    }
}

/// (session, files, names, processes, RM_UNIQUE_PROCESSes, services,
/// names).
fn register(ctx: &ApiContext, memory: &mut dyn GuestMemory, session: &Shared, w: &dyn Fn(usize) -> u64) -> u32 {
    let list = |i: usize| (w(i) as u32, w(i + 1));
    let (files, processes, services) = (list(1), list(3), list(5));
    if [files, processes, services].iter().any(|&(count, at)| count != 0 && at == 0) {
        return ERROR_BAD_ARGUMENTS;
    }
    if lock(session).shut {
        return OUT_OF_SEQUENCE;
    }
    let pointer = u64::from(memory.ptr_size());
    let mut names = |(count, at): (u32, u64)| -> Vec<String> {
        let mut names = Vec::new();
        for i in 0..u64::from(count) {
            // (A count beyond the array: what is not there is not read on.)
            let Some(name) = memory.read_ptr_at(at + i * pointer) else { break };
            let name = crate::win32::nt6::read_text_at(memory, name, true);
            if !name.is_empty() {
                names.push(name);
            }
        }
        names
    };
    let (files, services) = (names(files), names(services));
    let mut paths = Vec::new();
    let mut refused = None;
    for file in files {
        if bad_name(&file) {
            refused = Some(ERROR_INVALID_HANDLE);
            continue;
        }
        // (A file not there has nobody, now or later: it is kept by its
        // path all the same.)
        let Ok(host) = crate::win32::crt::resolve(ctx, file.as_bytes(), crate::win32::security::FileOp::Read) else { continue };
        if host.is_dir() {
            refused = Some(ERROR_ACCESS_DENIED);
            continue;
        }
        paths.push(host.to_string_lossy().into_owned());
    }
    let mut unique = Vec::new();
    for i in 0..u64::from(processes.0) {
        let at = processes.1 + i * 12;
        let (Some(pid), Some(low), Some(high)) = (memory.read_u32_at(at), memory.read_u32_at(at + 4), memory.read_u32_at(at + 8)) else { break };
        unique.push((pid, u64::from(high) << 32 | u64::from(low)));
    }
    let mut session = lock(session);
    session.refused = refused.or(session.refused);
    for path in paths {
        if !session.files.contains(&path) {
            session.files.push(path);
        }
    }
    session.processes.extend(unique);
    session.services.extend(services);
    0
}

/// (session, &needed, &count, RM_PROCESS_INFOs, &reasons).
fn get_list(ctx: &ApiContext, memory: &mut dyn GuestMemory, session: &Shared, w: &dyn Fn(usize) -> u64) -> u32 {
    let (needed, count, infos, reasons) = (w(1), w(2), w(3), w(4));
    let room = if count == 0 { 0 } else { memory.read_u32_at(count).unwrap_or(0) };
    if needed == 0 || count == 0 || reasons == 0 || (room != 0 && infos == 0) {
        return ERROR_BAD_ARGUMENTS;
    }
    if let Err(code) = apps::refresh(ctx, memory, session) {
        return code;
    }
    let apps = lock(session).apps.clone();
    let _ = memory.write_u32_at(needed, apps.len() as u32);
    let _ = memory.write_u32_at(reasons, apps::reasons(&apps));
    if apps.len() > room as usize {
        return ERROR_MORE_DATA;
    }
    for (i, app) in apps.iter().enumerate() {
        let _ = memory.write_bytes_at(infos + (i * apps::INFO_SIZE) as u64, &app.info());
    }
    let _ = memory.write_u32_at(count, apps.len() as u32);
    0
}

pub fn dispatch(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u32]) -> Option<ApiOutcome> {
    let count = arg_count(name)?;
    if args.len() < count {
        return None;
    }
    // The pointers whole: a 64-bit program's may be above 4 GiB.
    let whole: Vec<u64> = (0..count).map(|i| crate::win32::x64::whole_arg(ctx, args, i)).collect();
    let w = |i: usize| whole.get(i).copied().unwrap_or(0);
    let done = |status: u32| Some(ApiOutcome::new(status, count));
    match name {
        // (&session, flags, the key).
        "RmStartSession" => return done(start_session(ctx, memory, w(0), w(2))),
        // (&session, the key).
        "RmJoinSession" => return done(join_session(ctx, memory, w(0), w(1))),
        // (session).
        "RmEndSession" => {
            let ended = ctx.shared.borrow_mut().ext.get_mut::<Handles>().open.remove(&args[0]);
            return done(if ended.is_some() { 0 } else { ERROR_INVALID_HANDLE });
        }
        _ => {}
    }
    let handle = ctx.shared.borrow_mut().ext.get_mut::<Handles>().open.get(&args[0]).cloned();
    let Some(Handle { session, joined }) = handle else { return done(ERROR_INVALID_HANDLE) };
    if joined && name != "RmRegisterResources" {
        return done(ERROR_SESSION_CREDENTIAL_CONFLICT);
    }
    done(match name {
        "RmRegisterResources" => register(ctx, memory, &session, &w),
        "RmGetList" => get_list(ctx, memory, &session, &w),
        // (session, flags, the status callback).
        "RmShutdown" => shutdown::shutdown(ctx, memory, &session, args[1], w(2)),
        "RmRestart" => {
            {
                let mut session = lock(&session);
                if !session.shut {
                    return done(OUT_OF_SEQUENCE);
                }
                session.restarted = true;
            }
            // (No program asked to be started again: see the module.)
            for step in 1..=4u64 {
                shutdown::tell(memory, w(2), step * 100 / 4);
            }
            0
        }
        // (Nothing on its way: nothing to stop, no error.)
        "RmCancelCurrentTask" => {
            lock(&session).cancelled = true;
            0
        }
        _ => return None,
    })
}

#[cfg(test)]
mod tests;
