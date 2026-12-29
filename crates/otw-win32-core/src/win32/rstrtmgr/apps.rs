//! The programs a Restart Manager session lists: who they are, whether
//! they may be closed, and RM_PROCESS_INFO.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::{kobj, lock, procs, services, shares, ApiContext, GuestMemory, Shared};
use crate::win32::clock::filetime_of_us;
use crate::win32::security::elevation::Program;

/// RM_PROCESS_INFO, alike in both widths: the id and start time (12
/// bytes), the name (256 characters), the service's (64), then the type,
/// status, session and whether it can be started again.
pub const INFO_SIZE: usize = 668;
const NAME_CHARS: usize = 256;
const SERVICE_CHARS: usize = 64;

/// RM_APP_TYPE.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// It shows no window (nor is there a console to close), or is gone.
    Unknown = 0,
    /// A program with a window that shows.
    MainWindow = 1,
    /// One whose windows are all hidden.
    OtherWindow = 2,
    Service = 3,
    /// A console program, with windows or without.
    Console = 5,
    /// It cannot be closed: the caller itself, or the system's.
    Critical = 1000,
}

/// RM_APP_STATUS.
pub const RUNNING: u32 = 1;
pub const STOPPED: u32 = 2;
/// It ended, not by the Restart Manager.
pub const STOPPED_OTHER: u32 = 4;
pub const ERROR_ON_STOP: u32 = 0x10;

/// RM_REBOOT_REASON.
const PERMISSION_DENIED: u32 = 1;
const CRITICAL_PROCESS: u32 = 4;
const DETECTED_SELF: u32 = 0x10;

/// The session number of a process that was not there.
const NO_SESSION: u32 = u32::MAX;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct App {
    pub pid: u32,
    /// When it started (a FILETIME).
    pub start: u64,
    pub name: String,
    pub service: String,
    pub kind: Kind,
    pub status: u32,
    pub session: u32,
    /// Why closing it would not do (RM_REBOOT_REASON's bits).
    pub reason: u32,
}

impl App {
    /// As RM_PROCESS_INFO.
    pub fn info(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(INFO_SIZE);
        out.extend(self.pid.to_le_bytes());
        out.extend(self.start.to_le_bytes());
        for (text, chars) in [(&self.name, NAME_CHARS), (&self.service, SERVICE_CHARS)] {
            let end = out.len() + 2 * chars;
            out.extend(text.encode_utf16().take(chars - 1).flat_map(u16::to_le_bytes));
            out.resize(end, 0);
        }
        // (Windows restarts a service by itself; a program asks for it.)
        let restartable = u32::from(self.kind == Kind::Service);
        for word in [self.kind as u32, self.status, self.session, restartable] {
            out.extend(word.to_le_bytes());
        }
        out
    }

    /// A process registered that is not there.
    fn gone(pid: u32, start: u64) -> Self {
        Self { pid, start, name: String::new(), service: String::new(), kind: Kind::Unknown, status: STOPPED_OTHER, session: NO_SESSION, reason: 0 }
    }
}

/// Every app's reasons together (RmGetList's last answer).
pub fn reasons(apps: &[App]) -> u32 {
    apps.iter().filter(|app| app.status & RUNNING != 0).fold(0, |all, app| all | app.reason)
}

/// What the program at `path` is called: its version resource's
/// description, else its file name without `.exe`.
pub fn called(path: &str, program: Option<Program>) -> String {
    let file = path.rsplit(['\\', '/']).next().unwrap_or(path);
    let stem = file.len().checked_sub(4).filter(|&at| file.is_char_boundary(at) && file[at..].eq_ignore_ascii_case(".exe")).map_or(file, |at| &file[..at]);
    program.map(|program| program.display_name()).filter(|name| *name != file).unwrap_or_else(|| stem.to_owned())
}

fn name_of(ctx: &ApiContext, path: &str) -> String {
    let host = crate::win32::crt::resolve(ctx, path.as_bytes(), crate::win32::security::FileOp::Read).ok();
    called(path, host.and_then(|host| Program::read(path, &host)))
}

/// A process that runs, as the list has it; None: it does not (any more).
fn app_of(ctx: &ApiContext, memory: &mut dyn GuestMemory, pid: u32) -> Option<App> {
    let me = ctx.shared.borrow().pid;
    if pid != me && !kobj::with(|k| k.running(pid)) {
        return None;
    }
    let (image, started, gui) = kobj::with(|k| k.processes.get(&pid).map_or((String::new(), 0, None), |p| (p.image.clone(), p.started, p.gui)));
    let info = procs::api::info_of(ctx, memory, pid);
    let path = info.as_ref().map_or(image, |info| info.path.clone());
    let start = filetime_of_us(info.as_ref().map_or(started, |info| info.created));
    let service = services::services_of(pid).into_iter().next();
    let windows = kobj::with(|k| k.top_levels_of(pid));
    let shows = info.as_ref().is_some_and(|info| info.windows.iter().any(|window| window.visible));
    let actor = crate::win32::security::handles::effective(ctx);
    let system = info.as_ref().is_some_and(|info| info.token.user.sid == crate::win32::security::Sid::new(5, &[18]));
    let may = info.as_ref().is_none_or(|info| procs::may_end(&actor, &info.token)) && crate::win32::sandbox::may_reach(me, pid);
    let reason = if pid == me {
        DETECTED_SELF
    } else if service.is_some() {
        0
    } else if system || matches!(pid, procs::api::IDLE_PID | procs::api::SYSTEM_PID) {
        CRITICAL_PROCESS
    } else if !may {
        PERMISSION_DENIED
    } else {
        0
    };
    let kind = if service.is_some() {
        Kind::Service
    } else if reason & (DETECTED_SELF | CRITICAL_PROCESS) != 0 {
        Kind::Critical
    } else if gui == Some(false) {
        Kind::Console
    } else if shows {
        Kind::MainWindow
    } else if !windows.is_empty() {
        Kind::OtherWindow
    } else {
        Kind::Unknown
    };
    let name = match service.as_deref().and_then(services::config) {
        Some(config) => config.display_name,
        None => name_of(ctx, &path),
    };
    let session = if service.is_some() { 0 } else { kobj::SESSION };
    Some(App { pid, start, name, service: service.unwrap_or_default(), kind, status: RUNNING, session, reason })
}

/// The process `pid` that started at `start`, as registered: a start a
/// second off is another process that had its id. (Windows takes one that
/// is off by the last digit for the same.)
fn registered(ctx: &ApiContext, memory: &mut dyn GuestMemory, pid: u32, start: u64) -> App {
    const SECOND: u64 = 10_000_000;
    app_of(ctx, memory, pid).filter(|app| app.start.abs_diff(start) < SECOND).unwrap_or_else(|| App::gone(pid, start))
}

/// The service `name`, as registered.
fn service(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str) -> App {
    let status = services::status(name);
    let running = if status.pid == 0 { None } else { app_of(ctx, memory, status.pid) };
    let display = services::config(name).map_or_else(|| name.to_owned(), |config| config.display_name);
    let base = running.unwrap_or_else(|| App { session: 0, ..App::gone(0, 0) });
    App { name: display, service: name.to_owned(), kind: Kind::Service, reason: 0, ..base }
}

/// Bring the session's list up to date: who has its files now, and which
/// of those listed before have ended. What a name registered is refused
/// for is told once, instead.
pub fn refresh(ctx: &ApiContext, memory: &mut dyn GuestMemory, session: &Shared) -> Result<(), u32> {
    // (Nothing is asked with the session locked.)
    let (files, processes, services, known) = {
        let mut session = lock(session);
        if let Some(code) = session.refused.take() {
            return Err(code);
        }
        let known: Vec<(u32, String)> = session.apps.iter().map(|app| (app.pid, app.service.clone())).collect();
        (session.files.clone(), session.processes.clone(), session.services.clone(), known)
    };
    let mut holders = Vec::new();
    for file in &files {
        for pid in shares::with(|s| s.holders(file)) {
            if !holders.contains(&pid) {
                holders.push(pid);
            }
        }
    }
    let new = |pid: u32| !known.iter().any(|(known, _)| *known == pid);
    let mut found: Vec<App> = Vec::new();
    for pid in holders {
        if new(pid) {
            found.extend(app_of(ctx, memory, pid));
        }
    }
    for (pid, start) in processes {
        if new(pid) && !found.iter().any(|app| app.pid == pid) {
            found.push(registered(ctx, memory, pid, start));
        }
    }
    for name in services {
        let same = |service: &str| service.eq_ignore_ascii_case(&name);
        if !known.iter().any(|(_, service)| same(service)) && !found.iter().any(|app| same(&app.service)) {
            found.push(service(ctx, memory, &name));
        }
    }
    let me = ctx.shared.borrow().pid;
    let mut session = lock(session);
    for app in &mut session.apps {
        if app.status & RUNNING != 0 && app.pid != me && !kobj::with(|k| k.running(app.pid)) {
            app.status = if app.status & ERROR_ON_STOP != 0 { STOPPED } else { STOPPED_OTHER };
        }
    }
    session.apps.extend(found);
    Ok(())
}
