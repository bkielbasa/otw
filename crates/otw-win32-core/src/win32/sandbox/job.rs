//! Job objects: processes grouped to be limited, watched and ended
//! together (the objects are in `kobj`). What is enforced:
//!
//! - JOB_OBJECT_LIMIT_ACTIVE_PROCESS: a job holds at most that many live
//!   processes. A process the job would take beyond it is refused:
//!   `CreateProcess` by a member (whose children join its jobs) or with
//!   the job in PROC_THREAD_ATTRIBUTE_JOB_LIST fails, as does
//!   `AssignProcessToJobObject`, with ERROR_NOT_ENOUGH_QUOTA.
//! - Children of a member are put in its jobs, unless they break away
//!   (CREATE_BREAKAWAY_FROM_JOB with JOB_OBJECT_LIMIT_BREAKAWAY_OK, or
//!   JOB_OBJECT_LIMIT_SILENT_BREAKAWAY_OK); asking to break away from a
//!   job that does not allow it fails with ERROR_ACCESS_DENIED.
//! - JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE: when the last handle to the job
//!   is closed (also when its last holder ends), its live processes end
//!   (exit code 0) and their handles close.
//! - UI restrictions (JOB_OBJECT_UILIMIT_*), for member processes ([`gate`]):
//!   READCLIPBOARD: GetClipboardData and OleGetClipboard fail, the
//!   clipboard shows no formats; WRITECLIPBOARD: EmptyClipboard,
//!   SetClipboardData, OleSetClipboard and OleFlushClipboard fail; with
//!   both, OpenClipboard fails. SYSTEMPARAMETERS: SystemParametersInfo's
//!   SPI_SET* actions, SetSysColors, SetDoubleClickTime and
//!   SetCaretBlinkTime fail. DISPLAYSETTINGS: ChangeDisplaySettings(Ex)
//!   answers DISP_CHANGE_FAILED. DESKTOP: CreateDesktop(Ex), SwitchDesktop
//!   and SetThreadDesktop to another desktop fail. EXITWINDOWS:
//!   ExitWindowsEx fails. HANDLES: windows of processes outside the job
//!   are no windows to a member (messages to them, GetWindowText...,
//!   fail with ERROR_INVALID_WINDOW_HANDLE; its broadcasts do not reach
//!   them; FindWindow and EnumWindows only ever list a process's own
//!   windows in OTW). GLOBALATOMS: OTW's global atom table is each
//!   process's own, so a member's atoms are never shared outside it.
//!   Refused calls set ERROR_ACCESS_DENIED.
//! - Stored and reported (QueryInformationJobObject) but not enforced:
//!   time, working set, affinity, priority and memory limits,
//!   DIE_ON_UNHANDLED_EXCEPTION (an unhandled exception ends a process in
//!   OTW anyway, without the error report).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::{
    pid, refuse, set_error, ERROR_ACCESS_DENIED, ERROR_ALREADY_EXISTS, ERROR_BAD_LENGTH, ERROR_FILE_NOT_FOUND, ERROR_INSUFFICIENT_BUFFER,
    ERROR_INVALID_HANDLE, ERROR_INVALID_PARAMETER, ERROR_MORE_DATA, ERROR_NOACCESS, ERROR_NOT_ENOUGH_QUOTA,
};
use crate::win32::{
    kobj::{self, Kernel, Object},
    ApiContext, ApiOutcome, GuestMemory, GuestMemoryAt,
};

pub const LIMIT_ACTIVE_PROCESS: u32 = 0x8;
pub const LIMIT_AFFINITY: u32 = 0x10;
pub const LIMIT_PROCESS_MEMORY: u32 = 0x100;
pub const LIMIT_JOB_MEMORY: u32 = 0x200;
pub const LIMIT_DIE_ON_UNHANDLED_EXCEPTION: u32 = 0x400;
pub const LIMIT_BREAKAWAY_OK: u32 = 0x800;
pub const LIMIT_SILENT_BREAKAWAY_OK: u32 = 0x1000;
pub const LIMIT_KILL_ON_JOB_CLOSE: u32 = 0x2000;
/// The flags JobObjectBasicLimitInformation may set (JOB_OBJECT_LIMIT_VALID_FLAGS
/// of the basic class), and the extended class.
const BASIC_FLAGS: u32 = 0xFF;
const EXTENDED_FLAGS: u32 = 0x7FFF;

pub const UILIMIT_HANDLES: u32 = 0x1;
pub const UILIMIT_READCLIPBOARD: u32 = 0x2;
pub const UILIMIT_WRITECLIPBOARD: u32 = 0x4;
pub const UILIMIT_SYSTEMPARAMETERS: u32 = 0x8;
pub const UILIMIT_DISPLAYSETTINGS: u32 = 0x10;
pub const UILIMIT_GLOBALATOMS: u32 = 0x20;
pub const UILIMIT_DESKTOP: u32 = 0x40;
pub const UILIMIT_EXITWINDOWS: u32 = 0x80;

/// CreateProcess's flag to start the child outside its parent's jobs.
pub const CREATE_BREAKAWAY_FROM_JOB: u32 = 0x0100_0000;

/// JOBOBJECTINFOCLASS.
pub const BASIC_ACCOUNTING: u32 = 1;
pub const BASIC_LIMIT: u32 = 2;
pub const BASIC_PROCESS_ID_LIST: u32 = 3;
pub const BASIC_UI_RESTRICTIONS: u32 = 4;
pub const ASSOCIATE_COMPLETION_PORT: u32 = 7;
pub const BASIC_AND_IO_ACCOUNTING: u32 = 8;
pub const EXTENDED_LIMIT: u32 = 9;
pub const GROUP: u32 = 11;
pub const GROUP_EX: u32 = 14;

pub fn known_query_class(class: u32) -> bool {
    matches!(
        class,
        BASIC_ACCOUNTING | BASIC_LIMIT | BASIC_PROCESS_ID_LIST | BASIC_UI_RESTRICTIONS | BASIC_AND_IO_ACCOUNTING | EXTENDED_LIMIT | GROUP | GROUP_EX
    )
}

/// A job's limits (JOBOBJECT_EXTENDED_LIMIT_INFORMATION) and UI
/// restrictions, as set.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Limits {
    pub flags: u32,
    pub per_process_user_time: u64,
    pub per_job_user_time: u64,
    pub minimum_working_set: u64,
    pub maximum_working_set: u64,
    pub active_processes: u32,
    pub affinity: u64,
    pub priority_class: u32,
    pub scheduling_class: u32,
    pub process_memory: u64,
    pub job_memory: u64,
    /// JOB_OBJECT_UILIMIT_*.
    pub ui: u32,
}

/// Where JOBOBJECT_BASIC_LIMIT_INFORMATION's fields are: (minimum working
/// set, maximum, active processes, affinity, priority class, scheduling
/// class, size); the times and flags are at 0, 8 and 16 in both layouts.
fn basic_layout(x64: bool) -> [u32; 7] {
    if x64 {
        [24, 32, 40, 48, 56, 60, 64]
    } else {
        [20, 24, 28, 32, 36, 40, 48]
    }
}

/// JOBOBJECT_EXTENDED_LIMIT_INFORMATION: where ProcessMemoryLimit is (the
/// job's, and the peaks, follow), and its size.
fn extended_layout(x64: bool) -> (u32, u32) {
    if x64 {
        (112, 144)
    } else {
        (96, 112)
    }
}

/// (`at` whole, here and in [`write_limits`]: a 64-bit program's
/// structure above 4 GiB was read and written at its low half, #2028.)
pub fn read_limits(memory: &mut dyn GuestMemory, at: u64, extended: bool) -> Limits {
    let x64 = memory.ptr_size() == 8;
    let [min_ws, max_ws, active, affinity, priority, scheduling, _] = basic_layout(x64).map(u64::from);
    let mut limits = Limits {
        per_process_user_time: memory.read_u64_at(at).unwrap_or(0),
        per_job_user_time: memory.read_u64_at(at + 8).unwrap_or(0),
        flags: memory.read_u32_at(at + 16).unwrap_or(0),
        minimum_working_set: memory.read_ptr_at(at + min_ws).unwrap_or(0),
        maximum_working_set: memory.read_ptr_at(at + max_ws).unwrap_or(0),
        active_processes: memory.read_u32_at(at + active).unwrap_or(0),
        affinity: memory.read_ptr_at(at + affinity).unwrap_or(0),
        priority_class: memory.read_u32_at(at + priority).unwrap_or(0),
        scheduling_class: memory.read_u32_at(at + scheduling).unwrap_or(0),
        ..Limits::default()
    };
    if extended {
        let memory_at = u64::from(extended_layout(x64).0);
        let width = u64::from(memory.ptr_size());
        limits.process_memory = memory.read_ptr_at(at + memory_at).unwrap_or(0);
        limits.job_memory = memory.read_ptr_at(at + memory_at + width).unwrap_or(0);
    }
    limits
}

pub fn write_limits(memory: &mut dyn GuestMemory, at: u64, limits: &Limits, extended: bool) {
    let x64 = memory.ptr_size() == 8;
    let [min_ws, max_ws, active, affinity, priority, scheduling, size] = basic_layout(x64).map(u64::from);
    let size = if extended { u64::from(extended_layout(x64).1) } else { size };
    let _ = memory.write_bytes_at(at, &vec![0u8; size as usize]);
    let _ = memory.write_u64_at(at, limits.per_process_user_time);
    let _ = memory.write_u64_at(at + 8, limits.per_job_user_time);
    let _ = memory.write_u32_at(at + 16, limits.flags);
    let _ = memory.write_ptr_at(at + min_ws, limits.minimum_working_set);
    let _ = memory.write_ptr_at(at + max_ws, limits.maximum_working_set);
    let _ = memory.write_u32_at(at + active, limits.active_processes);
    let _ = memory.write_ptr_at(at + affinity, limits.affinity);
    let _ = memory.write_u32_at(at + priority, limits.priority_class);
    let _ = memory.write_u32_at(at + scheduling, limits.scheduling_class);
    if extended {
        let memory_at = u64::from(extended_layout(x64).0);
        let width = u64::from(memory.ptr_size());
        let _ = memory.write_ptr_at(at + memory_at, limits.process_memory);
        let _ = memory.write_ptr_at(at + memory_at + width, limits.job_memory);
    }
}

/// The job behind `pid`'s handle.
pub fn job_id(k: &Kernel, pid: u32, handle: u32) -> Option<u64> {
    match k.get(pid, handle)? {
        Object::Job { job } => Some(*job),
        _ => None,
    }
}

/// The jobs process `pid` is in.
pub fn jobs_of(k: &Kernel, pid: u32) -> Vec<u64> {
    let mut jobs: Vec<u64> = k.jobs.iter().filter(|(_, job)| job.members.contains(&pid)).map(|(&id, _)| id).collect();
    jobs.sort_unstable();
    jobs
}

/// The UI restrictions of the jobs `pid` is in.
pub fn ui_restrictions(k: &Kernel, pid: u32) -> u32 {
    k.jobs.values().filter(|job| job.members.contains(&pid)).fold(0, |ui, job| ui | job.limits.ui)
}

/// Whether `me` may use USER handles (windows) of `other`: every job of
/// `me` that restricts them has `other` in it too.
pub fn shares_handles(k: &Kernel, me: u32, other: u32) -> bool {
    k.jobs.values().filter(|job| job.limits.ui & UILIMIT_HANDLES != 0 && job.members.contains(&me)).all(|job| job.members.contains(&other))
}

/// The live processes of job `job`.
pub fn live(k: &Kernel, job: u64) -> u32 {
    k.jobs.get(&job).map_or(0, |job| job.members.iter().filter(|&&m| k.running(m)).count() as u32)
}

/// Whether job `job` may take one more process.
fn has_room(k: &Kernel, job: u64) -> bool {
    match k.jobs.get(&job) {
        Some(entry) if entry.limits.flags & LIMIT_ACTIVE_PROCESS != 0 => live(k, job) < entry.limits.active_processes,
        _ => true,
    }
}

/// The jobs of `parent` a child it makes is put in (`breakaway`: it asked
/// to start outside them).
pub fn inherited(k: &Kernel, parent: u32, breakaway: bool) -> Vec<u64> {
    jobs_of(k, parent)
        .into_iter()
        .filter(|job| {
            let flags = k.jobs.get(job).map_or(0, |j| j.limits.flags);
            flags & LIMIT_SILENT_BREAKAWAY_OK == 0 && !(breakaway && flags & LIMIT_BREAKAWAY_OK != 0)
        })
        .collect()
}

/// The jobs a child of `parent` starts in besides its parent's: the ones
/// `handles` (PROC_THREAD_ATTRIBUTE_JOB_LIST) name. Refused when one is
/// no job, when it asks to break away from a job that does not allow it,
/// or when a job it would be in is full.
pub fn jobs_for_child(k: &Kernel, parent: u32, handles: &[u32], breakaway: bool) -> Result<Vec<u64>, u32> {
    let named = handles.iter().map(|&h| job_id(k, parent, h).ok_or(ERROR_INVALID_HANDLE)).collect::<Result<Vec<u64>, u32>>()?;
    if breakaway {
        let refuses = jobs_of(k, parent).into_iter().any(|job| k.jobs.get(&job).is_some_and(|j| j.limits.flags & (LIMIT_BREAKAWAY_OK | LIMIT_SILENT_BREAKAWAY_OK) == 0));
        if refuses {
            return Err(ERROR_ACCESS_DENIED);
        }
    }
    let inherited = inherited(k, parent, breakaway);
    if inherited.iter().chain(&named).any(|&job| !has_room(k, job)) {
        return Err(ERROR_NOT_ENOUGH_QUOTA);
    }
    Ok(named)
}

/// The last handle to a job was closed (`job` is gone from the kernel's
/// jobs): with JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE its processes end.
pub fn closed(k: &mut Kernel, job: kobj::Job) {
    if job.limits.flags & LIMIT_KILL_ON_JOB_CLOSE == 0 {
        return;
    }
    for member in job.members {
        let alive = k.processes.get(&member).is_some_and(|p| p.exit.is_none());
        if !alive {
            continue;
        }
        if let Some(process) = k.processes.get_mut(&member) {
            process.terminated = true;
        }
        if k.end(member, 0) {
            k.close_all(member);
        }
    }
}

pub fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "CreateJobObjectW" | "CreateJobObjectA" | "AssignProcessToJobObject" | "TerminateJobObject" => 2,
        "OpenJobObjectW" | "OpenJobObjectA" | "IsProcessInJob" => 3,
        "SetInformationJobObject" => 4,
        "QueryInformationJobObject" => 5,
        _ => return None,
    })
}

/// A job's name at `at`, a whole address (#2019).
fn read_name(ctx: &ApiContext, memory: &mut dyn GuestMemory, at: u64, wide: bool) -> Option<String> {
    if at == 0 {
        return None;
    }
    // (An A call's in the ANSI code page, not UTF-8, #1506.)
    let name = crate::win32::ipc::name_in(memory, at, wide);
    (!name.is_empty()).then(|| crate::win32::kobj::object_name_for(ctx, &name))
}

/// The process a process handle of this process names.
pub fn process_of(ctx: &ApiContext, handle: u32) -> Option<u32> {
    if handle == u32::MAX {
        return Some(pid(ctx));
    }
    crate::win32::sync::process_id(ctx, handle)
}

pub fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u64]) -> Option<ApiOutcome> {
    let count = arg_count(name)?;
    let whole = |i: usize| args.get(i).copied().unwrap_or(0);
    let p = |i: usize| whole(i) as u32;
    let ok = |value: u64| Some(ApiOutcome::wide(value, count));
    let fail = |code: u32| refuse(ctx, code, 0, count);
    let me = pid(ctx);
    match name {
        "CreateJobObjectW" | "CreateJobObjectA" => {
            // (security attributes, name)
            let name = read_name(ctx, memory, args.get(1).copied().unwrap_or(0), name.ends_with('W'));
            let made = kobj::with(|k| {
                if let Some(name) = &name {
                    if let Some(handle) = k.named(me, name) {
                        if job_id(k, me, handle).is_none() {
                            k.close(me, handle);
                            return Err(ERROR_INVALID_HANDLE);
                        }
                        return Ok((handle, ERROR_ALREADY_EXISTS));
                    }
                }
                // (No value left, #1479.)
                let handle = k.new_job(me).ok_or(crate::win32::handle_values::ERROR_NO_SYSTEM_RESOURCES)?;
                if let Some(name) = &name {
                    k.name(me, handle, name);
                }
                Ok((handle, 0))
            });
            match made {
                Ok((handle, error)) => {
                    set_error(ctx, error);
                    ok(handle as u64)
                }
                Err(code) => fail(code),
            }
        }
        "OpenJobObjectW" | "OpenJobObjectA" => {
            // (access, inherit, name)
            let Some(name) = read_name(ctx, memory, args.get(2).copied().unwrap_or(0), name.ends_with('W')) else {
                return fail(ERROR_INVALID_PARAMETER);
            };
            // A name another kind of object holds: ERROR_INVALID_HANDLE, as
            // on Windows (sec1504 clash lines, #1510).
            let opened = kobj::with(|k| {
                let Some(handle) = k.named(me, &name) else {
                    return Err(ERROR_FILE_NOT_FOUND);
                };
                if job_id(k, me, handle).is_none() {
                    k.close(me, handle);
                    return Err(ERROR_INVALID_HANDLE);
                }
                Ok(handle)
            });
            match opened {
                Ok(handle) => ok(handle as u64),
                Err(code) => fail(code),
            }
        }
        // (The information and the length's out whole, #2028.)
        "SetInformationJobObject" => match set_information(ctx, memory, p(0), p(1), whole(2), p(3)) {
            Ok(()) => ok(1),
            Err(code) => fail(code),
        },
        "QueryInformationJobObject" => match query_information(ctx, memory, p(0), p(1), whole(2), p(3), whole(4)) {
            Ok(()) => ok(1),
            Err(code) => fail(code),
        },
        "AssignProcessToJobObject" => {
            // (job, process)
            let Some(member) = process_of(ctx, p(1)) else {
                return fail(ERROR_INVALID_HANDLE);
            };
            let assigned = kobj::with(|k| {
                let job = job_id(k, me, p(0)).ok_or(ERROR_INVALID_HANDLE)?;
                let already = k.jobs.get(&job).is_some_and(|j| j.members.contains(&member));
                if !already && !has_room(k, job) {
                    return Err(ERROR_NOT_ENOUGH_QUOTA);
                }
                let ui = k.jobs.get(&job).map_or(0, |j| j.limits.ui);
                k.join(job, member);
                Ok(ui)
            });
            match assigned {
                Ok(ui) => {
                    if ui != 0 {
                        super::changed();
                    }
                    ok(1)
                }
                Err(code) => fail(code),
            }
        }
        "TerminateJobObject" => {
            // (job, exit code)
            match kobj::with(|k| k.terminate_job(me, p(0), p(1))) {
                Some(ended) => {
                    if std::env::var_os("OTW_TRACE_IPC").is_some() {
                        eprintln!("[ipc {me}] TerminateJobObject {:#x}: ended {ended:x?}", p(0));
                    }
                    kobj::notify();
                    ok(1)
                }
                None => fail(ERROR_INVALID_HANDLE),
            }
        }
        "IsProcessInJob" => {
            // (process, job or NULL for any, &result)
            let Some(process) = process_of(ctx, p(0)) else {
                return fail(ERROR_INVALID_HANDLE);
            };
            let inside = kobj::with(|k| {
                if p(1) == 0 {
                    return Ok(!jobs_of(k, process).is_empty());
                }
                let job = job_id(k, me, p(1)).ok_or(ERROR_INVALID_HANDLE)?;
                Ok(k.jobs.get(&job).is_some_and(|j| j.members.contains(&process)))
            });
            match inside {
                Ok(inside) => {
                    // The out whole (#1963).
                    let _ = memory.write_u32_at(args.get(2).copied().unwrap_or(0), u32::from(inside));
                    ok(1)
                }
                Err(code) => fail(code),
            }
        }
        _ => None,
    }
}

/// SetInformationJobObject(job, class, information, length).
fn set_information(ctx: &ApiContext, memory: &mut dyn GuestMemory, handle: u32, class: u32, info: u64, length: u32) -> Result<(), u32> {
    let me = pid(ctx);
    let job = kobj::with(|k| job_id(k, me, handle)).ok_or(ERROR_INVALID_HANDLE)?;
    let x64 = memory.ptr_size() == 8;
    match class {
        BASIC_LIMIT | EXTENDED_LIMIT => {
            let extended = class == EXTENDED_LIMIT;
            let size = if extended { extended_layout(x64).1 } else { basic_layout(x64)[6] };
            if length < size {
                return Err(ERROR_BAD_LENGTH);
            }
            let limits = read_limits(memory, info, extended);
            if limits.flags & !(if extended { EXTENDED_FLAGS } else { BASIC_FLAGS }) != 0 {
                return Err(ERROR_INVALID_PARAMETER);
            }
            kobj::with(|k| {
                if let Some(entry) = k.jobs.get_mut(&job) {
                    let old = entry.limits;
                    entry.limits = Limits { ui: old.ui, ..limits };
                    if limits.flags & LIMIT_AFFINITY != 0 {
                        entry.has_group = true;
                    } else if limits.affinity == 0 {
                        entry.limits.affinity = old.affinity;
                    }
                    if !extended {
                        // The basic class leaves the extended limits.
                        entry.limits.flags |= old.flags & !BASIC_FLAGS;
                        entry.limits.process_memory = old.process_memory;
                        entry.limits.job_memory = old.job_memory;
                    }
                }
            });
            Ok(())
        }
        GROUP => {
            if length == 0 || !length.is_multiple_of(2) {
                return Err(ERROR_BAD_LENGTH);
            }
            if info == 0 {
                return Err(ERROR_NOACCESS);
            }
            if length > 2 {
                return Err(ERROR_INVALID_PARAMETER);
            }
            let group = memory.read_u16_at(info).ok_or(ERROR_NOACCESS)?;
            if group != 0 {
                return Err(ERROR_INVALID_PARAMETER);
            }
            let sys = crate::win32::processor_mask(crate::win32::processor_count(ctx, x64));
            kobj::with(|k| {
                if let Some(entry) = k.jobs.get_mut(&job) {
                    entry.has_group = true;
                    if entry.limits.flags & LIMIT_AFFINITY == 0 {
                        entry.limits.flags |= LIMIT_AFFINITY;
                        entry.limits.affinity = sys;
                    }
                }
            });
            Ok(())
        }
        GROUP_EX => {
            let elem = if x64 { 16 } else { 12 };
            if x64 && !length.is_multiple_of(elem) {
                return Err(ERROR_BAD_LENGTH);
            }
            let count = length / elem;
            if count == 0 {
                return Ok(());
            }
            if info == 0 {
                return Err(ERROR_NOACCESS);
            }
            if count > 1 {
                return Err(ERROR_INVALID_PARAMETER);
            }
            let mask = memory.read_ptr_at(info).ok_or(ERROR_NOACCESS)?;
            let group = memory.read_u16_at(info + u64::from(memory.ptr_size())).ok_or(ERROR_NOACCESS)?;
            let sys = crate::win32::processor_mask(crate::win32::processor_count(ctx, x64));
            if group != 0 || mask & !sys != 0 {
                return Err(ERROR_INVALID_PARAMETER);
            }
            kobj::with(|k| {
                if let Some(entry) = k.jobs.get_mut(&job) {
                    if mask == 0 {
                        entry.limits.flags &= !LIMIT_AFFINITY;
                    } else {
                        entry.has_group = true;
                        entry.limits.flags |= LIMIT_AFFINITY;
                        entry.limits.affinity = mask;
                    }
                }
            });
            Ok(())
        }
        BASIC_UI_RESTRICTIONS => {
            if length < 4 {
                return Err(ERROR_BAD_LENGTH);
            }
            let ui = memory.read_u32_at(info).unwrap_or(0);
            if ui & !0xFF != 0 {
                return Err(ERROR_INVALID_PARAMETER);
            }
            kobj::with(|k| {
                if let Some(entry) = k.jobs.get_mut(&job) {
                    entry.limits.ui = ui;
                }
            });
            super::changed();
            Ok(())
        }
        ASSOCIATE_COMPLETION_PORT => {
            // The key, then the port.
            let size = u64::from(memory.ptr_size());
            let key = memory.read_ptr_at(info).unwrap_or(0);
            let port = memory.read_ptr_at(info + size).unwrap_or(0) as u32;
            kobj::with(|k| {
                if let Some(entry) = k.jobs.get_mut(&job) {
                    entry.port = Some((me, port, key));
                }
            });
            Ok(())
        }
        // What can only be asked.
        BASIC_ACCOUNTING | BASIC_PROCESS_ID_LIST | BASIC_AND_IO_ACCOUNTING => Err(ERROR_INVALID_PARAMETER),
        // Security limits, end-of-job time, CPU rates, notifications...:
        // taken, not enforced.
        _ => Ok(()),
    }
}

/// QueryInformationJobObject(job or NULL for the caller's, class,
/// information, length, &returned).
fn query_information(ctx: &ApiContext, memory: &mut dyn GuestMemory, handle: u32, class: u32, info: u64, length: u32, returned: u64) -> Result<(), u32> {
    let me = pid(ctx);
    let x64 = memory.ptr_size() == 8;
    let size = match class {
        BASIC_ACCOUNTING => 48,
        BASIC_AND_IO_ACCOUNTING => 96,
        BASIC_LIMIT => basic_layout(x64)[6],
        EXTENDED_LIMIT => extended_layout(x64).1,
        BASIC_UI_RESTRICTIONS => 4,
        BASIC_PROCESS_ID_LIST => 8,
        GROUP => 2,
        GROUP_EX => 0,
        _ => return Err(ERROR_INVALID_PARAMETER),
    };
    if length < size {
        return Err(ERROR_BAD_LENGTH);
    }
    let (limits, has_group, total, alive, terminated) = kobj::with(|k| {
        // NULL asks for the caller's job; outside any job Windows answers
        // ERROR_ACCESS_DENIED (job2945, #2945).
        let job = if handle == 0 {
            jobs_of(k, me).first().copied().ok_or(ERROR_ACCESS_DENIED)?
        } else {
            job_id(k, me, handle).ok_or(ERROR_INVALID_HANDLE)?
        };
        let entry = k.jobs.get(&job).ok_or(ERROR_INVALID_HANDLE)?;
        let terminated = entry.members.iter().filter(|&&m| k.processes.get(&m).is_some_and(|p| p.terminated)).count() as u32;
        let alive: Vec<u32> = entry.members.iter().copied().filter(|&m| k.running(m)).collect();
        Ok::<_, u32>((entry.limits, entry.has_group, entry.members.len() as u32, alive, terminated))
    })?;
    if class == GROUP {
        if returned == 0 {
            return Err(ERROR_INVALID_PARAMETER);
        }
        if !length.is_multiple_of(2) {
            let _ = memory.write_u32_at(returned, length);
            return Err(ERROR_INVALID_PARAMETER);
        }
        let written = if has_group { 2 } else { 0 };
        if written != 0 && (info == 0 || memory.write_bytes_at(info, &0u16.to_le_bytes()).is_none()) {
            return Err(ERROR_NOACCESS);
        }
        let _ = memory.write_u32_at(returned, written);
        return Ok(());
    }
    if class == GROUP_EX {
        // One GROUP_AFFINITY (KAFFINITY Mask; WORD Group, Reserved[3]):
        // 16 bytes on x64, 12 on x86 (job2945, #2945).
        let elem = if x64 { 16 } else { 12 };
        let sys = crate::win32::processor_mask(crate::win32::processor_count(ctx, x64));
        let mask = if limits.flags & LIMIT_AFFINITY != 0 && limits.affinity & sys != 0 {
            limits.affinity & sys
        } else {
            sys
        };
        if x64 {
            if returned == 0 {
                return Err(ERROR_INVALID_PARAMETER);
            }
            if !length.is_multiple_of(elem) {
                let _ = memory.write_u32_at(returned, length);
                return Err(ERROR_INVALID_PARAMETER);
            }
            let _ = memory.write_u32_at(returned, elem);
            if length < elem {
                return Err(ERROR_INSUFFICIENT_BUFFER);
            }
            if info == 0 || memory.write_ptr_at(info, mask).is_none() || memory.write_bytes_at(info + 8, &[0; 8]).is_none() {
                return Err(ERROR_NOACCESS);
            }
        } else {
            if length < elem {
                if returned != 0 {
                    let _ = memory.write_u32_at(returned, elem);
                }
                return Err(ERROR_INSUFFICIENT_BUFFER);
            }
            if info == 0 || memory.write_ptr_at(info, mask).is_none() || memory.write_bytes_at(info + 4, &[0; 8]).is_none() {
                return Err(ERROR_NOACCESS);
            }
            if returned != 0 {
                let _ = memory.write_u32_at(returned, elem);
            }
        }
        return Ok(());
    }
    let mut written = size;
    let mut result = Ok(());
    match class {
        BASIC_ACCOUNTING | BASIC_AND_IO_ACCOUNTING => {
            let _ = memory.write_bytes_at(info, &vec![0u8; size as usize]);
            let _ = memory.write_u32_at(info + 36, total);
            let _ = memory.write_u32_at(info + 40, alive.len() as u32);
            let _ = memory.write_u32_at(info + 44, terminated);
        }
        BASIC_LIMIT | EXTENDED_LIMIT => write_limits(memory, info, &limits, class == EXTENDED_LIMIT),
        BASIC_UI_RESTRICTIONS => {
            let _ = memory.write_u32_at(info, limits.ui);
        }
        _ => {
            // JOBOBJECT_BASIC_PROCESS_ID_LIST: how many there are, how
            // many are listed, then the ids.
            let width = memory.ptr_size();
            let fits = ((length - 8) / width).min(alive.len() as u32);
            let _ = memory.write_u32_at(info, alive.len() as u32);
            let _ = memory.write_u32_at(info + 4, fits);
            for (index, &pid) in alive.iter().take(fits as usize).enumerate() {
                let _ = memory.write_ptr_at(info + 8 + index as u64 * u64::from(width), pid as u64);
            }
            written = 8 + fits * width;
            if fits < alive.len() as u32 {
                result = Err(ERROR_MORE_DATA);
            }
        }
    }
    if returned != 0 {
        let _ = memory.write_u32_at(returned, written);
    }
    result
}

/// Whether SystemParametersInfo's `action` changes a setting (an SPI_SET*
/// one; ICONHORIZONTALSPACING and ICONVERTICALSPACING set when given no
/// buffer).
pub fn spi_sets(action: u32, buffer: u64) -> bool {
    match action {
        0x0D | 0x18 => buffer == 0,
        0x02 | 0x04 | 0x06 | 0x0B | 0x0C | 0x0F | 0x11 | 0x13 | 0x14 | 0x15 | 0x17 | 0x1A | 0x1C | 0x1D | 0x1E | 0x20 | 0x21 | 0x22 | 0x24
        | 0x25 | 0x2A | 0x2C | 0x2E | 0x2F | 0x31 | 0x4C | 0x4D | 0x4E | 0x51 | 0x52 | 0x55 | 0x56 | 0x57 | 0x58 | 0x5A | 0x5B | 0x5D
        | 0x60 | 0x61 => true,
        // FILTERKEYS to SOUNDSENTRY, then HIGHCONTRAST to FONTSMOOTHING:
        // odd ones set.
        0x33..=0x41 | 0x43..=0x4B => action & 1 == 1,
        // MOUSEHOVERWIDTH up: odd ones set (GETDESKWALLPAPER is 0x73).
        0x63..=0x9F => action & 1 == 1 && action != 0x73,
        // The 0x1000 and 0x2000 ranges: SPI_GET* even, SPI_SET* odd.
        0x1000..=0x10FF | 0x2000..=0x20FF => action & 1 == 1,
        _ => false,
    }
}

/// A call of a process in a job with UI restrictions `ui`: refused when
/// they forbid it (None: it goes on).
pub fn gate(ctx: &ApiContext, memory: &mut dyn GuestMemory, ui: u32, name: &str, args: &[u64]) -> Option<ApiOutcome> {
    let count = args.len();
    let arg = |i: usize| args.get(i).copied().unwrap_or(0);
    let denied = |value: u64| refuse(ctx, ERROR_ACCESS_DENIED, value, count);
    const E_ACCESSDENIED: u64 = 0x8007_0005;
    let read = ui & UILIMIT_READCLIPBOARD != 0;
    let write = ui & UILIMIT_WRITECLIPBOARD != 0;
    match name {
        "OpenClipboard" if read && write => denied(0),
        "GetClipboardData" | "EnumClipboardFormats" | "CountClipboardFormats" | "IsClipboardFormatAvailable" | "GetPriorityClipboardFormat"
            if read =>
        {
            denied(0)
        }
        "OleGetClipboard" if read => {
            // (The out whole, #2028.)
            let _ = memory.write_ptr_at(arg(0), 0);
            refuse(ctx, 0, E_ACCESSDENIED, count)
        }
        "EmptyClipboard" | "SetClipboardData" if write => denied(0),
        "OleSetClipboard" | "OleFlushClipboard" if write => refuse(ctx, 0, E_ACCESSDENIED, count),
        "SystemParametersInfoA" | "SystemParametersInfoW" | "SystemParametersInfoForDpi"
            if ui & UILIMIT_SYSTEMPARAMETERS != 0 && spi_sets(arg(0) as u32, arg(2)) =>
        {
            denied(0)
        }
        "SetSysColors" | "SetDoubleClickTime" | "SetCaretBlinkTime" if ui & UILIMIT_SYSTEMPARAMETERS != 0 => denied(0),
        "ChangeDisplaySettingsA" | "ChangeDisplaySettingsW" | "ChangeDisplaySettingsExA" | "ChangeDisplaySettingsExW"
            if ui & UILIMIT_DISPLAYSETTINGS != 0 =>
        {
            // DISP_CHANGE_FAILED.
            Some(ApiOutcome::signed(-1, count))
        }
        "CreateDesktopA" | "CreateDesktopW" | "CreateDesktopExA" | "CreateDesktopExW" | "SwitchDesktop" if ui & UILIMIT_DESKTOP != 0 => denied(0),
        "SetThreadDesktop" if ui & UILIMIT_DESKTOP != 0 && super::desktop::changes_desktop(ctx, memory.current_thread(), arg(0) as u32) => denied(0),
        "ExitWindowsEx" if ui & UILIMIT_EXITWINDOWS != 0 => denied(0),
        _ => None,
    }
}

#[cfg(test)]
#[path = "job_high_tests.rs"]
mod high_tests;
