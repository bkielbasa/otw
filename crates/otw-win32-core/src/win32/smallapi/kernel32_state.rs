//! KERNEL32's setters that keep a value for the process, and their
//! queries: the safe search mode (SetSearchPathMode), the DLL directory
//! (SetDllDirectory, GetDllDirectory), a thread's error mode
//! (SetThreadErrorMode, GetThreadErrorMode) and the priority boosts
//! (Set/GetProcessPriorityBoost, Set/GetThreadPriorityBoost). As Windows
//! answered `api1941.c` (testdata/api1941-windows.txt):
//!
//! - SetSearchPathMode takes ENABLE (1) or DISABLE (0x10000), not both,
//!   ENABLE with PERMANENT (0x8000); anything else (0, PERMANENT alone or
//!   with DISABLE, another bit) is ERROR_INVALID_PARAMETER, before a
//!   permanent mode's ERROR_ACCESS_DENIED for every later change.
//! - GetDllDirectoryW gives the length without the NUL, or with too small
//!   a buffer the size needed (an empty directory or none: 0 and an empty
//!   string, and with no buffer 1), and sets the last error to 0; the A
//!   form leaves the last error, gives one less than the length once the
//!   directory fits, and with too small a buffer writes what fits, then a
//!   NUL over its first byte.
//! - SetThreadErrorMode keeps SEM_FAILCRITICALERRORS,
//!   SEM_NOGPFAULTERRORBOX and SEM_NOOPENFILEERRORBOX for the thread and
//!   gives the old mode; another bit fails.
//! - The boosts: a process's is on (FALSE: not disabled) until set; a
//!   thread's is its process's until set for it; setting the process's
//!   sets its threads'; any nonzero value is TRUE.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::collections::BTreeMap;

use crate::win32::{ApiContext, GuestMemory, GuestMemoryAt};

use super::{read_text_at, set_error, whole_all, write_text_at};

const ERROR_ACCESS_DENIED: u32 = 5;
const ERROR_INVALID_HANDLE: u32 = 6;
const ERROR_INVALID_PARAMETER: u32 = 87;

const SEARCH_ENABLE: u32 = 0x1;
const SEARCH_DISABLE: u32 = 0x10000;
const SEARCH_PERMANENT: u32 = 0x8000;

/// SEM_FAILCRITICALERRORS, SEM_NOGPFAULTERRORBOX, SEM_NOOPENFILEERRORBOX.
const THREAD_ERROR_MODES: u32 = 0x1 | 0x2 | 0x8000;

/// What a process keeps of these calls.
#[derive(Debug, Default)]
pub struct State {
    /// SetSearchPathMode's last mode, and whether it was made permanent.
    search_mode: u32,
    search_permanent: bool,
    /// SetDllDirectory's directory (None: none, or the default order).
    dll_directory: Option<Vec<u16>>,
    /// Each thread's error mode, by thread id.
    thread_error_modes: BTreeMap<u32, u32>,
    /// Whether the process's priority boost is disabled.
    process_boost_disabled: bool,
    /// A thread's own setting, by thread id, where it has one.
    thread_boost_disabled: BTreeMap<u32, bool>,
}

fn with<R>(ctx: &ApiContext, f: impl FnOnce(&mut State) -> R) -> R {
    f(ctx.shared.borrow_mut().ext.get_mut::<State>())
}

pub fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "GetThreadErrorMode" => 0,
        "SetSearchPathMode" => 1,
        "GetDllDirectoryA" | "GetDllDirectoryW" | "GetProcessPriorityBoost"
        | "SetProcessPriorityBoost" | "GetThreadPriorityBoost" | "SetThreadPriorityBoost" => 2,
        _ => return None,
    })
}

/// SetThreadErrorMode(mode, &old) for the calling thread `thread`
/// (`nt6::clr` serves the call).
pub fn set_thread_error_mode(ctx: &ApiContext, memory: &mut dyn GuestMemory, thread: u32, mode: u32, old: u64) -> u32 {
    if mode & !THREAD_ERROR_MODES != 0 {
        return 0;
    }
    let previous = with(ctx, |s| s.thread_error_modes.insert(thread, mode)).unwrap_or(0);
    // (The old mode's out whole: a 64-bit program's may be above 4 GiB,
    // #2028.)
    if old != 0 {
        let _ = memory.write_u32_at(old, previous);
    }
    1
}

/// SetDllDirectoryA or W(path): the directory kept (NULL or "": none;
/// `xp` serves the call).
pub fn set_dll_directory(ctx: &ApiContext, memory: &mut dyn GuestMemory, path: u64, wide: bool) -> u32 {
    let units = if path == 0 { Vec::new() } else { read_text_at(memory, path, wide) };
    with(ctx, |s| s.dll_directory = (!units.is_empty()).then_some(units));
    1
}

/// SetDllDirectory's directory: a folder the loader searches after the
/// program's (`module::find_dll`). A child gets its parent's as the
/// parent has it when it is started, and hands it on in turn: its
/// GetDllDirectory answers it, and the DLLs it imports and loads are
/// found there (`crt2145.c`, #2145: GIMP's plug-ins find libgimp in
/// GIMP's `bin`). AddDllDirectory's folders are not handed on.
pub fn dll_directory(ctx: &ApiContext) -> Option<Vec<u16>> {
    with(ctx, |s| s.dll_directory.clone())
}

/// A new process's DLL directory: its parent's ([`dll_directory`]).
pub fn inherit_dll_directory(shared: &mut crate::win32::SharedState, directory: Option<Vec<u16>>) {
    shared.ext.get_mut::<State>().dll_directory = directory;
}

/// Whether SearchPath looks in the current folder after the system folders
/// (SetSearchPathMode's safe search mode; off until a program asks for it).
pub(super) fn safe_search(ctx: &ApiContext) -> bool {
    with(ctx, |s| s.search_mode & SEARCH_ENABLE != 0)
}

/// The process a process handle names: Some(true) for this one.
fn is_this_process(ctx: &ApiContext, handle: u32) -> Option<bool> {
    let me = ctx.shared.borrow().pid;
    if handle == u32::MAX {
        return Some(true);
    }
    crate::win32::sync::process_id(ctx, handle).map(|pid| pid == me)
}

pub fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u32]) -> Option<u32> {
    let thread = memory.current_thread();
    Some(match name {
        "SetSearchPathMode" => {
            let mode = args[0];
            let valid = mode & !(SEARCH_ENABLE | SEARCH_DISABLE | SEARCH_PERMANENT) == 0
                && (mode & SEARCH_ENABLE != 0) != (mode & SEARCH_DISABLE != 0)
                && (mode & SEARCH_PERMANENT == 0 || mode & SEARCH_ENABLE != 0);
            if !valid {
                set_error(ctx, ERROR_INVALID_PARAMETER);
                return Some(0);
            }
            if with(ctx, |s| s.search_permanent) {
                set_error(ctx, ERROR_ACCESS_DENIED);
                return Some(0);
            }
            with(ctx, |s| {
                s.search_mode = mode & !SEARCH_PERMANENT;
                s.search_permanent = mode & SEARCH_PERMANENT != 0;
            });
            1
        }
        // (size in characters, buffer)
        "GetDllDirectoryA" | "GetDllDirectoryW" => {
            let wide = name.ends_with('W');
            // (The buffer whole: a 64-bit program's above 4 GiB was
            // written at its low half, one whose low half is 0 was none,
            // #2028.)
            let (size, buffer) = (args[0], whole_all(ctx, args)[1]);
            let directory = with(ctx, |s| s.dll_directory.clone()).unwrap_or_default();
            if wide {
                set_error(ctx, 0);
            }
            let length = directory.len() as u32;
            if size <= length || buffer == 0 {
                if buffer != 0 && size != 0 {
                    if wide {
                        write_text_at(memory, buffer, &[], true, true);
                    } else {
                        let kept = (size as usize - 1).min(directory.len());
                        write_text_at(memory, buffer, &directory[..kept], false, true);
                        let _ = memory.write_bytes_at(buffer, &[0]);
                    }
                }
                return Some(length + 1);
            }
            write_text_at(memory, buffer, &directory, wide, true);
            if wide || length == 0 {
                length
            } else {
                length - 1
            }
        }
        "GetThreadErrorMode" => with(ctx, |s| s.thread_error_modes.get(&thread).copied()).unwrap_or(0),
        // (process, &disabled), (process, disable)
        "GetProcessPriorityBoost" | "SetProcessPriorityBoost" => {
            let Some(mine) = is_this_process(ctx, args[0]) else {
                set_error(ctx, ERROR_INVALID_HANDLE);
                return Some(0);
            };
            if name.starts_with("Set") {
                if mine {
                    with(ctx, |s| {
                        s.process_boost_disabled = args[1] != 0;
                        s.thread_boost_disabled.clear();
                    });
                }
            } else {
                // (The out whole_all, #2028.)
                let disabled = mine && with(ctx, |s| s.process_boost_disabled);
                let _ = memory.write_u32_at(whole_all(ctx, args)[1], u32::from(disabled));
            }
            1
        }
        "GetThreadPriorityBoost" | "SetThreadPriorityBoost" => {
            let Some(id) = crate::win32::sync::thread_id_of(ctx, memory, args[0]) else {
                set_error(ctx, ERROR_INVALID_HANDLE);
                return Some(0);
            };
            if name.starts_with("Set") {
                with(ctx, |s| s.thread_boost_disabled.insert(id, args[1] != 0));
            } else {
                let disabled = with(ctx, |s| s.thread_boost_disabled.get(&id).copied().unwrap_or(s.process_boost_disabled));
                let _ = memory.write_u32_at(whole_all(ctx, args)[1], u32::from(disabled));
            }
            1
        }
        _ => return None,
    })
}

#[cfg(test)]
#[path = "kernel32_state_tests.rs"]
mod tests;
