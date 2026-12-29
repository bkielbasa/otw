//! WaitForInputIdle: wait until a GUI process has looked for input once
//! (#1786).
//!
//! Measured on Windows Server 2025 and 2022 (scripts/windows-oracle/
//! idle1786.c, run 51817081048; testdata/idle1786-windows.txt):
//!
//! - A console program's process is no GUI process, whatever it does
//!   (a window, a message loop): WAIT_FAILED with ERROR_NOT_GUI_PROCESS
//!   at once; so is the caller's own console process.
//! - A GUI program's process: 0 once one of its threads waited for input
//!   (GetMessage, MsgWaitForMultipleObjects) or looked for it
//!   (PeekMessage), not when it only made a window; WAIT_TIMEOUT when the
//!   time is up first (a process still suspended, one that never calls
//!   USER). A process that ends while the call waits: 0. One that had
//!   ended before the call: WAIT_FAILED, the last error left alone.
//! - NULL, a handle that is no process (a thread's): WAIT_FAILED with
//!   ERROR_INVALID_HANDLE.
//! - 0 and WAIT_TIMEOUT leave the last error alone.
//!
//! Firefox's launcher process starts the browser and waits so (10 s at
//! most) before it exits; the browser looks for its parent at once
//! (`IsSameBinaryAsParentProcess`) to know its launcher started it.
//! Answered 0 at once, the launcher had exited, the browser could not
//! open it, took its launcher for failed and turned the launcher process
//! off for good (`HKCU\Software\Mozilla\Firefox\Launcher`, `|Browser`
//! 0): from its second start on, the browser was the program the user
//! started.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::win32::{ApiContext, GuestMemory};

pub const WAIT_TIMEOUT: u32 = 258;
pub const WAIT_FAILED: u32 = u32::MAX;
pub const ERROR_INVALID_HANDLE: u32 = 6;
pub const ERROR_NOT_GUI_PROCESS: u32 = 1471;
/// How often a waiting call looks again.
const LOOK_EVERY_MS: u32 = 10;

/// What one look at the process found.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Look {
    /// It went input idle (or OTW cannot tell: answered at once, as
    /// before).
    Idle,
    /// No process handle: WAIT_FAILED, ERROR_INVALID_HANDLE.
    BadHandle,
    /// A console program's: WAIT_FAILED, ERROR_NOT_GUI_PROCESS.
    NotGui,
    /// It has ended.
    Ended,
    /// Not yet.
    Waiting,
}

/// What is known of the process a handle names.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Target {
    /// Its program's subsystem (`kobj::Process::gui`): None when not known
    /// (the headless runner's process 1, a program the desktop started,
    /// OTW's built-in ones).
    pub gui: Option<bool>,
    pub ended: bool,
    /// One of its threads looked for input or waited for it.
    pub idle: bool,
}

/// One look at `target` (None: the handle names no process).
pub fn look(target: Option<Target>) -> Look {
    let Some(target) = target else { return Look::BadHandle };
    match target.gui {
        None => Look::Idle,
        Some(false) => Look::NotGui,
        Some(true) if target.ended => Look::Ended,
        Some(true) if target.idle => Look::Idle,
        Some(true) => Look::Waiting,
    }
}

/// The first look's answer, if it ends the call: (return value, the last
/// error to set).
pub fn first_answer(look: Look) -> Option<(u32, Option<u32>)> {
    match look {
        Look::Idle => Some((0, None)),
        Look::BadHandle => Some((WAIT_FAILED, Some(ERROR_INVALID_HANDLE))),
        Look::NotGui => Some((WAIT_FAILED, Some(ERROR_NOT_GUI_PROCESS))),
        Look::Ended => Some((WAIT_FAILED, None)),
        Look::Waiting => None,
    }
}

/// A later look's, while the call waits: a process that ended meanwhile
/// ends it with 0.
pub fn later_answer(look: Look) -> Option<u32> {
    match look {
        Look::Idle | Look::Ended => Some(0),
        Look::BadHandle | Look::NotGui => Some(WAIT_FAILED),
        Look::Waiting => None,
    }
}

/// Whether the program at guest path `path` is for the GUI subsystem
/// (Some(true)) or a console one (Some(false)); None for a built-in
/// program or a file that is no PE program. Only its headers are read.
pub fn program_is_gui(path: &[u8]) -> Option<bool> {
    use std::io::Read;
    let file = path.rsplit(|&b| b == b'\\').next().unwrap_or(path);
    if crate::win32::spawn::builtin_program(&String::from_utf8_lossy(file)).is_some() {
        return None;
    }
    let host = crate::win32::crt::host_path(path)?;
    let mut head = vec![0u8; 1024];
    let mut file = std::fs::File::open(&host).ok()?;
    let mut read = 0;
    while read < head.len() {
        match file.read(&mut head[read..]) {
            Ok(0) | Err(_) => break,
            Ok(n) => read += n,
        }
    }
    head.truncate(read);
    headers_say_gui(&head)
}

/// What a program's headers say of its subsystem: Some(true) for
/// IMAGE_SUBSYSTEM_WINDOWS_GUI (2), Some(false) for
/// IMAGE_SUBSYSTEM_WINDOWS_CUI (3), None otherwise.
pub fn headers_say_gui(bytes: &[u8]) -> Option<bool> {
    if bytes.get(..2)? != b"MZ" {
        return None;
    }
    let pe = u32::from_le_bytes(bytes.get(0x3C..0x40)?.try_into().ok()?) as usize;
    if bytes.get(pe..pe.checked_add(4)?)? != b"PE\0\0" {
        return None;
    }
    // The optional header (after the 20-byte file header) has the
    // subsystem at 68, in PE32 and PE32+ alike.
    let at = pe.checked_add(24 + 68)?;
    match u16::from_le_bytes(bytes.get(at..at + 2)?.try_into().ok()?) {
        2 => Some(true),
        3 => Some(false),
        _ => None,
    }
}

/// What is known of the process `handle` names, for `me`.
fn target_of(ctx: &ApiContext, handle: u32) -> Option<Target> {
    let me = ctx.shared.borrow().pid;
    let pid = if handle == u32::MAX { me } else { crate::win32::sync::process_id(ctx, handle)? };
    let (gui, ended) = crate::win32::kobj::with(|k| match k.processes.get(&pid) {
        Some(process) => (process.gui, process.exit.is_some()),
        None => (None, false),
    });
    let idle = super::heartbeat_of(pid).is_some_and(|beat| beat.went_idle());
    Some(Target { gui, ended, idle })
}

/// WaitForInputIdle(`handle`, `timeout` ms).
pub fn wait_for_input_idle(ctx: &ApiContext, memory: &mut dyn GuestMemory, handle: u32, timeout: u32) -> u32 {
    let args = [u64::from(handle), u64::from(timeout)];
    crate::win32::sync::limits::limited(ctx, memory, "WaitForInputIdle", &args, |_| timeout, |memory, limit| {
        // (Made again, its thread back on the CPU, the call waits already.)
        if limit.again() {
            if let Some(value) = later_answer(look(target_of(ctx, handle))) {
                return value;
            }
        } else if let Some((value, error)) = first_answer(look(target_of(ctx, handle))) {
            if let Some(error) = error {
                ctx.shared.borrow_mut().last_error = error;
            }
            return value;
        }
        loop {
            if limit.over() {
                return WAIT_TIMEOUT;
            }
            if crate::win32::sync::ending(ctx, memory) {
                return WAIT_FAILED;
            }
            // (Its lock given up meanwhile: the other threads go on. Never
            // Sleep(0): the thread comes off the CPU in that without a wait,
            // and the call made again would be a new one.)
            let ms = limit.left().clamp(1, LOOK_EVERY_MS);
            crate::win32::dispatch_with_memory(ctx, memory, "KERNEL32.dll", crate::kernel::pe::ImportName::named("Sleep"), &[ms], 0);
            if ctx.shared.borrow().sync.waits_for_thread(memory.current_thread()) {
                return WAIT_TIMEOUT; // (Off the CPU: the call is made again.)
            }
            if let Some(value) = later_answer(look(target_of(ctx, handle))) {
                return value;
            }
        }
    })
}

#[cfg(test)]
#[path = "input_idle_tests.rs"]
mod tests;
