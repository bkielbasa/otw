//! What Firefox's sandbox broker does to a content process, and what the
//! content process may then do: each check of `sandbox` on its own, with
//! processes made in the kernel objects (no programs run).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::desktop::{DEFAULT_DESKTOP, DEFAULT_DESKTOP_HANDLE, DEFAULT_STATION_HANDLE};
use super::job::{self, Limits};
use super::mitigation::{self, Policies};
use super::*;
use crate::win32::nt6::testing::{read_wide, wide, Sparse};

/// A process of its own, a child of `parent` (made as CreateProcess
/// makes one: what its parent staged is taken then).
fn process(parent: u32, x64: bool) -> (ApiContext, Sparse) {
    let ctx = ApiContext::default();
    let pid = kobj::with(|k| k.new_pid(parent, false));
    {
        let mut shared = ctx.shared.borrow_mut();
        shared.pid = pid;
        shared.x64 = x64;
    }
    (ctx, Sparse::new(if x64 { 8 } else { 4 }))
}

/// A process with no parent among these.
fn top(x64: bool) -> (ApiContext, Sparse) {
    process(0, x64)
}

fn pid_of(ctx: &ApiContext) -> u32 {
    ctx.shared.borrow().pid
}

/// CreateProcess by `parent` with `launch` (and `flags`): the child, or
/// the error it failed with.
fn spawn(parent: &ApiContext, launch: &Launch, flags: u32) -> Result<(ApiContext, Sparse), u32> {
    launching(parent, launch, flags)?;
    let child = process(pid_of(parent), true);
    launched(parent);
    Ok(child)
}

/// A call made to `dll`: None when it goes on to the rest of OTW.
fn call_in(ctx: &ApiContext, memory: &mut Sparse, dll: &str, name: &str, args: &[u64]) -> Option<u64> {
    super::call(ctx, memory, dll, name, args).map(|o| o.wide.unwrap_or(o.value as u64))
}

fn call(ctx: &ApiContext, memory: &mut Sparse, name: &str, args: &[u64]) -> u64 {
    call_in(ctx, memory, "KERNEL32.dll", name, args).unwrap_or_else(|| panic!("{name} not answered"))
}

fn user32(ctx: &ApiContext, memory: &mut Sparse, name: &str, args: &[u64]) -> Option<u64> {
    call_in(ctx, memory, "USER32.dll", name, args)
}

fn error(ctx: &ApiContext) -> u32 {
    ctx.shared.borrow().last_error
}

/// A new job of `ctx`'s process with `limits` (extended) and UI
/// restrictions `ui`.
fn job_with(ctx: &ApiContext, memory: &mut Sparse, limits: Limits, ui: u32) -> u32 {
    let handle = call(ctx, memory, "CreateJobObjectW", &[0, 0]) as u32;
    job::write_limits(memory, 0x8000, &limits, true);
    let size = if memory.ptr_size() == 8 { 144 } else { 112 };
    assert_eq!(call(ctx, memory, "SetInformationJobObject", &[handle as u64, 9, 0x8000, size]), 1);
    if ui != 0 {
        let _ = memory.write_u32(0x8200, ui);
        assert_eq!(call(ctx, memory, "SetInformationJobObject", &[handle as u64, 4, 0x8200, 4]), 1);
    }
    handle
}

/// Chromium's job for a content process (sandbox/win/src/job.cc).
fn chromium_limits(active: u32) -> Limits {
    Limits {
        flags: job::LIMIT_DIE_ON_UNHANDLED_EXCEPTION | job::LIMIT_ACTIVE_PROCESS | job::LIMIT_KILL_ON_JOB_CLOSE,
        active_processes: active,
        ..Limits::default()
    }
}

const ALL_UI: u32 = 0xFF;

fn in_job(job: u32, owner: &ApiContext) -> Launch {
    let _ = owner;
    Launch { jobs: vec![job], ..Launch::default() }
}

// ── Jobs ──

#[test]
fn a_jobs_limits_are_reported_as_they_were_set() {
    for x64 in [true, false] {
        let (ctx, mut memory) = top(x64);
        let limits = Limits {
            flags: job::LIMIT_DIE_ON_UNHANDLED_EXCEPTION | job::LIMIT_ACTIVE_PROCESS | job::LIMIT_KILL_ON_JOB_CLOSE | job::LIMIT_PROCESS_MEMORY,
            active_processes: 1,
            process_memory: 0x4000_0000,
            ..Limits::default()
        };
        let handle = job_with(&ctx, &mut memory, limits, job::UILIMIT_HANDLES | job::UILIMIT_DESKTOP) as u64;
        let size = if x64 { 144 } else { 112 };
        assert_eq!(call(&ctx, &mut memory, "QueryInformationJobObject", &[handle, 9, 0x9000, size, 0x9800]), 1);
        assert_eq!(job::read_limits(&mut memory, 0x9000, true), limits);
        assert_eq!(memory.read_u32(0x9800), Some(size as u32));
        // Job::SetActiveProcessLimit reads the basic limits, then writes them.
        let basic = if x64 { 64 } else { 48 };
        assert_eq!(call(&ctx, &mut memory, "QueryInformationJobObject", &[handle, 2, 0x9000, basic, 0]), 1);
        assert_eq!(memory.read_u32(0x9000 + 16), Some(limits.flags));
        assert_eq!(call(&ctx, &mut memory, "QueryInformationJobObject", &[handle, 4, 0x9000, 4, 0]), 1);
        assert_eq!(memory.read_u32(0x9000), Some(job::UILIMIT_HANDLES | job::UILIMIT_DESKTOP));
        // Too short, or flags there are not.
        assert_eq!(call(&ctx, &mut memory, "SetInformationJobObject", &[handle, 9, 0x8000, size - 8]), 0);
        assert_eq!(error(&ctx), ERROR_BAD_LENGTH);
        job::write_limits(&mut memory, 0x8000, &Limits { flags: 0x8000, ..Limits::default() }, true);
        assert_eq!(call(&ctx, &mut memory, "SetInformationJobObject", &[handle, 9, 0x8000, size]), 0);
        assert_eq!(error(&ctx), ERROR_INVALID_PARAMETER);
        let _ = memory.write_u32(0x8200, 0x100);
        assert_eq!(call(&ctx, &mut memory, "SetInformationJobObject", &[handle, 4, 0x8200, 4]), 0);
        assert_eq!(call(&ctx, &mut memory, "QueryInformationJobObject", &[0x1234, 4, 0x9000, 4, 0]), 0);
        assert_eq!(error(&ctx), ERROR_INVALID_HANDLE);
    }
}

#[test]
fn a_job_takes_no_more_live_processes_than_its_limit() {
    let (broker, mut memory) = top(true);
    let handle = job_with(&broker, &mut memory, chromium_limits(1), 0);
    let (first, _) = spawn(&broker, &in_job(handle, &broker), 0).unwrap();
    assert_eq!(spawn(&broker, &in_job(handle, &broker), 0).err(), Some(ERROR_NOT_ENOUGH_QUOTA));
    // AssignProcessToJobObject too.
    let (other, _) = top(true);
    let other_handle = kobj::with(|k| k.process_handle(pid_of(&broker), pid_of(&other)).unwrap());
    assert_eq!(call(&broker, &mut memory, "AssignProcessToJobObject", &[handle as u64, other_handle as u64]), 0);
    assert_eq!(error(&broker), ERROR_NOT_ENOUGH_QUOTA);
    // Once the first ended, there is room.
    kobj::end(pid_of(&first), 0);
    assert!(spawn(&broker, &in_job(handle, &broker), 0).is_ok());
    // Accounting: two processes were put in it, one is alive.
    assert_eq!(call(&broker, &mut memory, "QueryInformationJobObject", &[handle as u64, 1, 0x9000, 48, 0]), 1);
    assert_eq!(memory.read_u32(0x9000 + 36), Some(2));
    assert_eq!(memory.read_u32(0x9000 + 40), Some(1));
}

#[test]
fn a_process_in_a_full_job_cannot_start_programs() {
    // The content process's job holds only itself (ActiveProcessLimit 1).
    let (broker, mut memory) = top(true);
    let handle = job_with(&broker, &mut memory, chromium_limits(1), 0);
    let (content, _) = spawn(&broker, &in_job(handle, &broker), 0).unwrap();
    assert_eq!(spawn(&content, &Launch::default(), 0).err(), Some(ERROR_NOT_ENOUGH_QUOTA));
    // With room for two, its child is put in the job too.
    let (broker, mut memory) = top(true);
    let handle = job_with(&broker, &mut memory, chromium_limits(2), 0);
    let (content, _) = spawn(&broker, &in_job(handle, &broker), 0).unwrap();
    let (grandchild, _) = spawn(&content, &Launch::default(), 0).unwrap();
    let job = kobj::with(|k| job::job_id(k, pid_of(&broker), handle)).unwrap();
    assert_eq!(kobj::with(|k| job::jobs_of(k, pid_of(&grandchild))), vec![job]);
    let grandchild_handle = kobj::with(|k| k.process_handle(pid_of(&broker), pid_of(&grandchild)).unwrap());
    let _ = memory.write_u32(0x9000, 0);
    assert_eq!(call(&broker, &mut memory, "IsProcessInJob", &[grandchild_handle as u64, handle as u64, 0x9000]), 1);
    assert_eq!(memory.read_u32(0x9000), Some(1));
    // The process ids it lists: the two alive.
    assert_eq!(call(&broker, &mut memory, "QueryInformationJobObject", &[handle as u64, 3, 0x9000, 8 + 16, 0]), 1);
    assert_eq!(memory.read_u32(0x9000), Some(2));
    assert_eq!(memory.read_u64(0x9008), Some(pid_of(&content) as u64));
    assert_eq!(memory.read_u64(0x9010), Some(pid_of(&grandchild) as u64));
    assert_eq!(call(&broker, &mut memory, "QueryInformationJobObject", &[handle as u64, 3, 0x9000, 8 + 8, 0]), 0);
    assert_eq!(error(&broker), ERROR_MORE_DATA);
}

#[test]
fn a_child_leaves_its_parents_job_only_when_the_job_lets_it() {
    for (flags, asked, result) in [
        (0, true, Err(ERROR_ACCESS_DENIED)),
        (job::LIMIT_BREAKAWAY_OK, true, Ok(false)),
        (job::LIMIT_BREAKAWAY_OK, false, Ok(true)),
        (job::LIMIT_SILENT_BREAKAWAY_OK, false, Ok(false)),
    ] {
        let (broker, mut memory) = top(true);
        let handle = job_with(&broker, &mut memory, Limits { flags, ..Limits::default() }, 0);
        let (member, _) = spawn(&broker, &in_job(handle, &broker), 0).unwrap();
        let breakaway = if asked { job::CREATE_BREAKAWAY_FROM_JOB } else { 0 };
        let child = spawn(&member, &Launch::default(), breakaway).map(|(child, _)| kobj::with(|k| !job::jobs_of(k, pid_of(&child)).is_empty()));
        assert_eq!(child, result, "flags {flags:#x}, breakaway {asked}");
    }
}

#[test]
fn closing_a_kill_on_close_job_ends_its_processes() {
    let (broker, mut memory) = top(true);
    let me = pid_of(&broker);
    let handle = job_with(&broker, &mut memory, chromium_limits(1), 0);
    let (content, _) = spawn(&broker, &in_job(handle, &broker), 0).unwrap();
    // A second handle keeps it.
    let copy = kobj::with(|k| k.duplicate(me, handle, me, None)).unwrap();
    kobj::with(|k| k.close(me, handle));
    assert_eq!(kobj::exit_code(pid_of(&content)), None);
    kobj::with(|k| k.close(me, copy));
    assert_eq!(kobj::exit_code(pid_of(&content)), Some(0));
    assert!(kobj::terminated(pid_of(&content)));
    // Without the flag, its processes go on.
    let (broker, mut memory) = top(true);
    let handle = job_with(&broker, &mut memory, Limits::default(), 0);
    let (child, _) = spawn(&broker, &in_job(handle, &broker), 0).unwrap();
    kobj::with(|k| k.close(pid_of(&broker), handle));
    assert_eq!(kobj::exit_code(pid_of(&child)), None);
}

#[test]
fn the_brokers_end_ends_its_sandboxed_processes() {
    // Its handles close as it ends: the content process goes with it.
    let (broker, mut memory) = top(true);
    let handle = job_with(&broker, &mut memory, chromium_limits(1), 0);
    let (content, _) = spawn(&broker, &in_job(handle, &broker), 0).unwrap();
    kobj::with(|k| {
        k.end(pid_of(&broker), 0);
        k.close_all(pid_of(&broker));
    });
    assert_eq!(kobj::exit_code(pid_of(&content)), Some(0));
}

#[test]
fn named_jobs_are_opened_by_name() {
    let (ctx, mut memory) = top(true);
    let name = format!("sandbox-test-{}", pid_of(&ctx));
    let _ = memory.write_bytes(0x1000, &wide(&name));
    let first = call(&ctx, &mut memory, "CreateJobObjectW", &[0, 0x1000]);
    assert_eq!(error(&ctx), 0);
    let again = call(&ctx, &mut memory, "CreateJobObjectW", &[0, 0x1000]);
    assert_eq!(error(&ctx), ERROR_ALREADY_EXISTS);
    let opened = call(&ctx, &mut memory, "OpenJobObjectW", &[0x1F_001F, 0, 0x1000]);
    let job = |h: u64| kobj::with(|k| job::job_id(k, pid_of(&ctx), h as u32));
    assert!(job(first).is_some());
    assert_eq!(job(first), job(again));
    assert_eq!(job(first), job(opened));
    let _ = memory.write_bytes(0x1000, &wide("no-such-job"));
    assert_eq!(call(&ctx, &mut memory, "OpenJobObjectW", &[0x1F_001F, 0, 0x1000]), 0);
    assert_eq!(error(&ctx), ERROR_FILE_NOT_FOUND);
}

/// A content process in Chromium's job with UI restrictions `ui`.
fn restricted(ui: u32) -> (ApiContext, Sparse, ApiContext) {
    let (broker, mut memory) = top(true);
    let handle = job_with(&broker, &mut memory, chromium_limits(2), ui);
    let (content, memory) = spawn(&broker, &in_job(handle, &broker), 0).unwrap();
    (content, memory, broker)
}

#[test]
fn the_clipboard_is_closed_to_a_job_that_may_not_use_it() {
    let (content, mut memory, _broker) = restricted(job::UILIMIT_READCLIPBOARD | job::UILIMIT_WRITECLIPBOARD);
    for (name, args) in [("OpenClipboard", vec![0u64]), ("GetClipboardData", vec![13]), ("SetClipboardData", vec![13, 0x40]), ("EmptyClipboard", vec![])] {
        assert_eq!(user32(&content, &mut memory, name, &args), Some(0), "{name}");
        assert_eq!(error(&content), ERROR_ACCESS_DENIED);
    }
    assert_eq!(call_in(&content, &mut memory, "ole32.dll", "OleSetClipboard", &[0x1000]), Some(0x8007_0005));
    // Reading only: it may open the clipboard and write, not read.
    let (content, mut memory, _broker) = restricted(job::UILIMIT_READCLIPBOARD);
    assert_eq!(user32(&content, &mut memory, "OpenClipboard", &[0]), None);
    assert_eq!(user32(&content, &mut memory, "SetClipboardData", &[13, 0x40]), None);
    assert_eq!(user32(&content, &mut memory, "IsClipboardFormatAvailable", &[13]), Some(0));
    assert_eq!(user32(&content, &mut memory, "GetClipboardData", &[13]), Some(0));
}

#[test]
fn a_restricted_job_changes_no_system_settings() {
    let (content, mut memory, _broker) = restricted(ALL_UI);
    // SPI_SETDESKWALLPAPER, SPI_SETWORKAREA, SPI_SETFONTSMOOTHING, SPI_SETCLEARTYPE.
    for action in [0x14u64, 0x2F, 0x4B, 0x1049] {
        assert_eq!(user32(&content, &mut memory, "SystemParametersInfoW", &[action, 0, 0x1000, 0]), Some(0), "{action:#x}");
        assert_eq!(error(&content), ERROR_ACCESS_DENIED);
    }
    // SPI_GETWORKAREA, SPI_GETNONCLIENTMETRICS, SPI_GETCLEARTYPE are asked.
    for action in [0x30u64, 0x29, 0x1048] {
        assert_eq!(user32(&content, &mut memory, "SystemParametersInfoW", &[action, 0, 0x1000, 0]), None, "{action:#x}");
    }
    assert_eq!(user32(&content, &mut memory, "ChangeDisplaySettingsW", &[0x1000, 0]), Some(u64::MAX), "DISP_CHANGE_FAILED");
    assert_eq!(user32(&content, &mut memory, "ChangeDisplaySettingsExW", &[0, 0x1000, 0, 0, 0]), Some(u64::MAX));
    assert_eq!(user32(&content, &mut memory, "ExitWindowsEx", &[2, 0]), Some(0));
    let _ = memory.write_bytes(0x1000, &wide("mine"));
    assert_eq!(user32(&content, &mut memory, "CreateDesktopW", &[0x1000, 0, 0, 0, 0x1FF, 0]), Some(0));
    assert_eq!(user32(&content, &mut memory, "SwitchDesktop", &[DEFAULT_DESKTOP_HANDLE as u64]), Some(0));
    // Its own desktop is no other desktop.
    assert_eq!(user32(&content, &mut memory, "SetThreadDesktop", &[DEFAULT_DESKTOP_HANDLE as u64]), Some(1));
    // A process outside the job may.
    let (outsider, mut memory) = top(true);
    assert_eq!(user32(&outsider, &mut memory, "ExitWindowsEx", &[2, 0]), None);
    assert_eq!(user32(&outsider, &mut memory, "SystemParametersInfoW", &[0x14, 0, 0x1000, 0]), None);
}

#[test]
fn spi_set_actions_are_told_from_get_ones() {
    for set in [0x02, 0x0F, 0x11, 0x14, 0x15, 0x2A, 0x2F, 0x33, 0x43, 0x57, 0x61, 0x69, 0x71, 0x1001, 0x100B, 0x2001] {
        assert!(job::spi_sets(set, 0x1000), "{set:#x}");
    }
    for get in [0x01, 0x0E, 0x10, 0x29, 0x30, 0x32, 0x42, 0x68, 0x70, 0x72, 0x73, 0x1000, 0x100A, 0x2000] {
        assert!(!job::spi_sets(get, 0x1000), "{get:#x}");
    }
    // ICONHORIZONTALSPACING sets without a buffer.
    assert!(job::spi_sets(0x0D, 0));
    assert!(!job::spi_sets(0x0D, 0x1000));
}

/// A window of process `ctx`, known to the others.
fn window_of(ctx: &ApiContext) -> u64 {
    let pid = pid_of(ctx);
    let hwnd = kobj::window_slot(pid) << kobj::HWND_SLOT_SHIFT | 0x1234;
    kobj::with(|k| k.add_window(hwnd, pid));
    hwnd as u64
}

#[test]
fn a_job_member_cannot_use_windows_outside_its_job() {
    let (content, mut memory, broker) = restricted(job::UILIMIT_HANDLES);
    let outside = window_of(&broker);
    for name in ["SendMessageW", "PostMessageW", "GetWindowTextW", "GetWindowThreadProcessId", "SetForegroundWindow"] {
        assert_eq!(user32(&content, &mut memory, name, &[outside, 0x10, 0, 0]), Some(0), "{name}");
        assert_eq!(error(&content), ERROR_INVALID_WINDOW_HANDLE);
    }
    assert!(!may_reach(pid_of(&content), pid_of(&broker)), "its broadcasts do not reach them");
    // A window of another process in the job is one.
    let (inside, _) = spawn(&content, &Launch::default(), 0).unwrap();
    let inside_window = window_of(&inside);
    assert_eq!(user32(&content, &mut memory, "SendMessageW", &[inside_window, 0x10, 0, 0]), None);
    assert!(may_reach(pid_of(&content), pid_of(&inside)));
    // The restriction is the member's: others may use its windows.
    let mut broker_memory = Sparse::new(8);
    assert_eq!(user32(&broker, &mut broker_memory, "SendMessageW", &[window_of(&content), 0x10, 0, 0]), None);
    assert!(may_reach(pid_of(&broker), pid_of(&content)));
}

#[test]
fn global_atoms_of_a_member_stay_its_own() {
    // OTW's global atom table is each process's: the job's restriction
    // holds by itself.
    let (content, mut memory, broker) = restricted(job::UILIMIT_GLOBALATOMS);
    let _ = memory.write_bytes(0x2_0000, b"SandboxAtom\0");
    let atom = crate::win32::dispatch_with_memory(&content, &mut memory, "KERNEL32.dll", &crate::kernel::pe::ImportName::ByName("GlobalAddAtomA".into()), &[0x2_0000], 0).unwrap().value;
    assert!(atom >= 0xC000);
    let mut broker_memory = Sparse::new(8);
    let _ = broker_memory.write_bytes(0x2_0000, b"SandboxAtom\0");
    let found = crate::win32::dispatch_with_memory(&broker, &mut broker_memory, "KERNEL32.dll", &crate::kernel::pe::ImportName::ByName("GlobalFindAtomA".into()), &[0x2_0000], 0).unwrap().value;
    assert_eq!(found, 0);
}

// ── Window stations and desktops ──

fn object_name(ctx: &ApiContext, memory: &mut Sparse, handle: u64) -> String {
    assert_eq!(user32(ctx, memory, "GetUserObjectInformationW", &[handle, 2, 0, 0, 0x7000]), Some(0));
    assert_eq!(error(ctx), ERROR_INSUFFICIENT_BUFFER);
    let needed = memory.read_u32(0x7000).unwrap() as u64;
    assert_eq!(user32(ctx, memory, "GetUserObjectInformationW", &[handle, 2, 0x7100, needed, 0x7000]), Some(1));
    read_wide(memory, 0x7100)
}

#[test]
fn a_process_is_on_winsta0_default() {
    let (ctx, mut memory) = top(true);
    let station = user32(&ctx, &mut memory, "GetProcessWindowStation", &[]).unwrap();
    assert_eq!(station, DEFAULT_STATION_HANDLE as u64);
    assert_eq!(object_name(&ctx, &mut memory, station), "WinSta0");
    let desktop = user32(&ctx, &mut memory, "GetThreadDesktop", &[1]).unwrap();
    assert_eq!(object_name(&ctx, &mut memory, desktop), "Default");
    assert_eq!(user32(&ctx, &mut memory, "GetUserObjectInformationW", &[desktop, 3, 0x7100, 64, 0x7000]), Some(1));
    assert_eq!(read_wide(&mut memory, 0x7100), "Desktop");
    assert_eq!(user32(&ctx, &mut memory, "GetUserObjectInformationW", &[0x4321, 2, 0x7100, 64, 0x7000]), Some(0));
    assert_eq!(error(&ctx), ERROR_INVALID_HANDLE);
    assert!(desktop::shown(pid_of(&ctx)));
}

/// What Chromium's broker does (sandbox/win/src/window.cc): an invisible
/// window station, a desktop on it, and their full name for lpDesktop.
fn alternate_desktop(broker: &ApiContext, memory: &mut Sparse) -> (u64, u64, String) {
    // Its security, for the new ones.
    assert_eq!(user32(broker, memory, "GetProcessWindowStation", &[]), Some(DEFAULT_STATION_HANDLE as u64));
    let _ = memory.write_u32(0x6000, 4); // DACL_SECURITY_INFORMATION
    assert_eq!(user32(broker, memory, "GetUserObjectSecurity", &[DEFAULT_STATION_HANDLE as u64, 0x6000, 0, 0, 0x6010]), Some(0));
    let needed = memory.read_u32(0x6010).unwrap() as u64;
    assert_eq!(user32(broker, memory, "GetUserObjectSecurity", &[DEFAULT_STATION_HANDLE as u64, 0x6000, 0x6100, needed, 0x6010]), Some(1));
    assert_eq!(memory.read_bytes(0x6102, 2).unwrap(), (0x8004u16).to_le_bytes(), "self-relative, DACL present");
    // GENERIC_READ | WINSTA_CREATEDESKTOP
    let station = user32(broker, memory, "CreateWindowStationW", &[0, 0, 0x8000_0008, 0x6200]).unwrap();
    assert_ne!(station, 0);
    let desktop = user32(broker, memory, "GetThreadDesktop", &[1]).unwrap();
    assert_eq!(call_in(broker, memory, "ADVAPI32.dll", "GetKernelObjectSecurity", &[desktop, 4, 0x6100, 256, 0x6010]), Some(1));
    assert_eq!(user32(broker, memory, "SetProcessWindowStation", &[station]), Some(1));
    let name = format!("sbox_alternate_desktop_0x{:X}", pid_of(broker));
    let _ = memory.write_bytes(0x6300, &wide(&name));
    // DESKTOP_CREATEWINDOW | DESKTOP_READOBJECTS | READ_CONTROL | WRITE_DAC | WRITE_OWNER
    let alternate = user32(broker, memory, "CreateDesktopW", &[0x6300, 0, 0, 0, 0xE_0003, 0x6200]).unwrap();
    assert_ne!(alternate, 0);
    assert_eq!(user32(broker, memory, "SetProcessWindowStation", &[DEFAULT_STATION_HANDLE as u64]), Some(1));
    let full = format!("{}\\{}", object_name(broker, memory, station), object_name(broker, memory, alternate));
    (station, alternate, full)
}

#[test]
fn chromium_puts_its_content_processes_on_a_desktop_of_their_own() {
    let (broker, mut memory) = top(true);
    let (station, alternate, full) = alternate_desktop(&broker, &mut memory);
    let station_name = object_name(&broker, &mut memory, station);
    assert!(station_name.starts_with("Service-0x0-") && station_name.ends_with('$'), "{station_name}");
    assert_eq!(full, format!("{station_name}\\sbox_alternate_desktop_0x{:X}", pid_of(&broker)));
    // The broker stays on the user's desktop.
    assert_eq!(user32(&broker, &mut memory, "GetProcessWindowStation", &[]), Some(DEFAULT_STATION_HANDLE as u64));
    // The content process starts on the new desktop.
    let (content, mut content_memory) = spawn(&broker, &Launch { desktop: Some(full.clone()), ..Launch::default() }, 0).unwrap();
    let its_station = user32(&content, &mut content_memory, "GetProcessWindowStation", &[]).unwrap();
    assert_eq!(object_name(&content, &mut content_memory, its_station), station_name);
    let its_desktop = user32(&content, &mut content_memory, "GetThreadDesktop", &[1]).unwrap();
    assert_eq!(object_name(&content, &mut content_memory, its_desktop), format!("sbox_alternate_desktop_0x{:X}", pid_of(&broker)));
    // Its windows are not on the screen; the broker's are.
    assert!(!desktop::shown(pid_of(&content)));
    assert!(desktop::shown(pid_of(&broker)));
    // Neither sees the other's windows.
    assert_eq!(user32(&broker, &mut memory, "SendMessageW", &[window_of(&content), 0x10, 0, 0]), Some(0));
    assert_eq!(error(&broker), ERROR_INVALID_WINDOW_HANDLE);
    assert_eq!(user32(&content, &mut content_memory, "PostMessageW", &[window_of(&broker), 0x10, 0, 0]), Some(0));
    assert!(!may_reach(pid_of(&broker), pid_of(&content)));
    assert!(!may_reach(pid_of(&content), pid_of(&broker)));
    // What it starts is on its desktop too.
    let (grandchild, _) = spawn(&content, &Launch::default(), 0).unwrap();
    assert_eq!(desktop::desktop_of(pid_of(&grandchild)), desktop::desktop_of(pid_of(&content)));
    assert!(may_reach(pid_of(&content), pid_of(&grandchild)));
    // An invisible window station's desktop cannot be shown.
    assert_eq!(user32(&broker, &mut memory, "SwitchDesktop", &[alternate]), Some(0));
    assert_eq!(error(&broker), ERROR_ACCESS_DENIED);
    assert_eq!(user32(&broker, &mut memory, "CloseDesktop", &[alternate]), Some(1));
    assert_eq!(user32(&broker, &mut memory, "CloseWindowStation", &[station]), Some(1));
    assert_eq!(user32(&broker, &mut memory, "CloseWindowStation", &[station]), Some(0));
    assert_eq!(error(&broker), ERROR_INVALID_HANDLE);
}

#[test]
fn a_desktop_named_for_a_child_must_exist() {
    let (parent, _) = top(true);
    assert_eq!(spawn(&parent, &Launch { desktop: Some("WinSta0\\Nowhere".into()), ..Launch::default() }, 0).err(), Some(ERROR_FILE_NOT_FOUND));
    let (child, _) = spawn(&parent, &Launch { desktop: Some("winsta0\\default".into()), ..Launch::default() }, 0).unwrap();
    assert_eq!(desktop::desktop_of(pid_of(&child)), DEFAULT_DESKTOP);
    let (child, _) = spawn(&parent, &Launch { desktop: Some("Default".into()), ..Launch::default() }, 0).unwrap();
    assert!(desktop::shown(pid_of(&child)));
}

#[test]
fn the_window_station_in_use_is_not_closed() {
    let (ctx, mut memory) = top(true);
    let station = user32(&ctx, &mut memory, "CreateWindowStationW", &[0, 0, 0x8000_0008, 0]).unwrap();
    assert_eq!(user32(&ctx, &mut memory, "SetProcessWindowStation", &[station]), Some(1));
    assert_eq!(user32(&ctx, &mut memory, "CloseWindowStation", &[station]), Some(0));
    assert_eq!(error(&ctx), ERROR_BUSY);
    let _ = memory.write_bytes(0x1000, &wide("Default"));
    // Its desktops are its own: "Default" is WinSta0's.
    assert_eq!(user32(&ctx, &mut memory, "OpenDesktopW", &[0x1000, 0, 0, 0x1FF]), Some(0));
    assert_eq!(error(&ctx), ERROR_FILE_NOT_FOUND);
    assert_eq!(user32(&ctx, &mut memory, "SetProcessWindowStation", &[DEFAULT_STATION_HANDLE as u64]), Some(1));
    assert_eq!(user32(&ctx, &mut memory, "OpenDesktopW", &[0x1000, 0, 0, 0x1FF]), Some(DEFAULT_DESKTOP_HANDLE as u64));
    assert_eq!(user32(&ctx, &mut memory, "CloseWindowStation", &[station]), Some(1));
}

#[test]
fn only_the_input_desktops_processes_are_shown() {
    // A desktop of WinSta0 made the input one (SwitchDesktop): its
    // processes are shown, the others' not.
    let mut r = Registry::default();
    let other = r.objects.new_desktop(desktop::DEFAULT_STATION, "Other");
    r.entry(7).desktop = Some(other);
    let shown = |r: &Registry, pid: u32| desktop::process_desktop(r, pid) == r.objects.input;
    assert!(shown(&r, 8) && !shown(&r, 7));
    r.objects.input = other;
    assert!(!shown(&r, 8) && shown(&r, 7));
    assert_eq!(r.objects.full_name(other), "WinSta0\\Other");
    assert_eq!(desktop::find(&r, 8, "Other"), Some(other));
    assert_eq!(desktop::find(&r, 8, "WinSta0\\Other"), Some(other));
}

// ── Mitigations ──

const BOTTOM_UP_ASLR: u64 = 1 << 16;
const HEAP_TERMINATE: u64 = 1 << 12;
const SEHOP: u64 = 0x4;
const STRICT_HANDLE_CHECKS: u64 = 1 << 24;
const WIN32K_DISABLE: u64 = 1 << 28;
const EXTENSION_POINT_DISABLE: u64 = 1 << 32;
const PROHIBIT_DYNAMIC_CODE: u64 = 1 << 36;
const FONT_DISABLE: u64 = 1 << 48;
const IMAGE_LOAD_NO_REMOTE: u64 = 1 << 52;
const IMAGE_LOAD_NO_LOW_LABEL: u64 = 1 << 56;
const FSCTL_DISABLE: u64 = 1 << 56;

fn mitigated(words: [u64; 2], child_policy: u32) -> (ApiContext, Sparse) {
    let (broker, _) = top(true);
    spawn(&broker, &Launch { mitigations: words, child_policy, ..Launch::default() }, 0).unwrap()
}

fn report(ctx: &ApiContext, memory: &mut Sparse, class: u64) -> u32 {
    assert_eq!(call(ctx, memory, "GetProcessMitigationPolicy", &[u64::MAX, class, 0x5000, 4]), 1, "class {class}");
    memory.read_u32(0x5000).unwrap()
}

#[test]
fn create_process_attributes_are_read() {
    let (ctx, mut memory) = top(true);
    // STARTUPINFOEXW: cb, lpReserved, lpDesktop at 16, ..., the attribute
    // list at 104 (as UpdateProcThreadAttribute keeps it).
    let info = 0x1000;
    let _ = memory.write_u32(info, 112);
    let _ = memory.write_bytes(0x3000, &wide("Service-0x0-3e5$\\sbox_alternate_desktop_0x10"));
    let _ = memory.write_u64(info + 16, 0x3000);
    let list = 0x2000;
    let _ = memory.write_u64(info + 104, list as u64);
    let _ = memory.write_u32(list, 0x4C57_544F);
    let _ = memory.write_u32(list + 4, 3);
    let entry = |memory: &mut Sparse, index: u32, attribute: u64, value: u64, size: u64| {
        let at = list + 8 + index * 24;
        let _ = memory.write_u64(at, attribute);
        let _ = memory.write_u64(at + 8, value);
        let _ = memory.write_u64(at + 16, size);
    };
    let words = [BOTTOM_UP_ASLR | SEHOP | IMAGE_LOAD_NO_REMOTE, FSCTL_DISABLE];
    let _ = memory.write_u64(0x4000, words[0]);
    let _ = memory.write_u64(0x4008, words[1]);
    entry(&mut memory, 0, PROC_THREAD_ATTRIBUTE_MITIGATION_POLICY, 0x4000, 16);
    let _ = memory.write_u32(0x4100, 1);
    entry(&mut memory, 1, PROC_THREAD_ATTRIBUTE_CHILD_PROCESS_POLICY, 0x4100, 4);
    let _ = memory.write_u64(0x4200, 0xA0_0010);
    let _ = memory.write_u64(0x4208, 0xA0_0014);
    entry(&mut memory, 2, PROC_THREAD_ATTRIBUTE_JOB_LIST, 0x4200, 16);
    // CreateProcessW(..., EXTENDED_STARTUPINFO_PRESENT | CREATE_SUSPENDED, ..., &info, ...)
    let args = [0, 0, 0, 0, 0, 0x8_0004, 0, 0, info, 0];
    let options = crate::win32::sync::launch_options(&ctx, &mut memory, &args, true);
    assert_eq!(
        options.sandbox,
        Launch { jobs: vec![0xA0_0010, 0xA0_0014], mitigations: words, child_policy: 1, desktop: Some("Service-0x0-3e5$\\sbox_alternate_desktop_0x10".into()), ..Launch::default() }
    );
    assert!(options.suspended);
    // One word only (Windows 7's).
    let mut launch = Launch::default();
    attribute(&mut memory, PROC_THREAD_ATTRIBUTE_MITIGATION_POLICY, 0x4000, 8, &mut launch);
    assert_eq!(launch.mitigations, [words[0], 0]);
}

#[test]
fn a_content_process_has_the_mitigations_it_was_started_with() {
    let first = BOTTOM_UP_ASLR | HEAP_TERMINATE | SEHOP | EXTENSION_POINT_DISABLE | IMAGE_LOAD_NO_REMOTE | IMAGE_LOAD_NO_LOW_LABEL | STRICT_HANDLE_CHECKS;
    let (ctx, mut memory) = mitigated([first, FSCTL_DISABLE], 1);
    assert_eq!(report(&ctx, &mut memory, mitigation::ASLR as u64), 1, "EnableBottomUpRandomization");
    assert_eq!(report(&ctx, &mut memory, mitigation::SEHOP as u64), 1);
    assert_eq!(report(&ctx, &mut memory, mitigation::EXTENSION_POINT_DISABLE as u64), 1);
    assert_eq!(report(&ctx, &mut memory, mitigation::IMAGE_LOAD as u64), 3, "NoRemoteImages, NoLowMandatoryLabelImages");
    assert_eq!(report(&ctx, &mut memory, mitigation::STRICT_HANDLE_CHECK as u64), 3);
    assert_eq!(report(&ctx, &mut memory, mitigation::SYSTEM_CALL_DISABLE as u64), 4, "DisallowFsctlSystemCalls");
    assert_eq!(report(&ctx, &mut memory, mitigation::CHILD_PROCESS as u64), 1);
    assert_eq!(report(&ctx, &mut memory, mitigation::DYNAMIC_CODE as u64), 0);
    // A 64-bit process has DEP, for good.
    assert_eq!(call(&ctx, &mut memory, "GetProcessMitigationPolicy", &[u64::MAX, 0, 0x5000, 8]), 1);
    assert_eq!(memory.read_bytes(0x5000, 5).unwrap(), [1, 0, 0, 0, 1]);
    // Too short a buffer, a policy there is not.
    assert_eq!(call(&ctx, &mut memory, "GetProcessMitigationPolicy", &[u64::MAX, 0, 0x5000, 4]), 0);
    assert_eq!(call(&ctx, &mut memory, "GetProcessMitigationPolicy", &[u64::MAX, 40, 0x5000, 4]), 0);
    assert_eq!(error(&ctx), ERROR_INVALID_PARAMETER);
    // Another process asks through a handle.
    let (other, mut other_memory) = top(true);
    let handle = kobj::with(|k| k.process_handle(pid_of(&other), pid_of(&ctx)).unwrap());
    assert_eq!(call(&other, &mut other_memory, "GetProcessMitigationPolicy", &[handle as u64, mitigation::IMAGE_LOAD as u64, 0x5000, 4]), 1);
    assert_eq!(other_memory.read_u32(0x5000), Some(3));
}

#[test]
fn mitigations_are_added_never_taken_away() {
    let (ctx, mut memory) = top(true);
    let set = |memory: &mut Sparse, class: u64, flags: u32| {
        let _ = memory.write_u32(0x5100, flags);
        call(&ctx, memory, "SetProcessMitigationPolicy", &[class, 0x5100, 4])
    };
    // What the content process asks for itself (STRICT_HANDLE_CHECKS,
    // IMAGE_LOAD_PREFER_SYS32).
    assert_eq!(set(&mut memory, mitigation::STRICT_HANDLE_CHECK as u64, 3), 1);
    assert_eq!(report(&ctx, &mut memory, mitigation::STRICT_HANDLE_CHECK as u64), 3);
    assert_eq!(set(&mut memory, mitigation::IMAGE_LOAD as u64, 4), 1);
    assert_eq!(set(&mut memory, mitigation::IMAGE_LOAD as u64, 5), 1);
    assert_eq!(report(&ctx, &mut memory, mitigation::IMAGE_LOAD as u64), 5);
    // Turning one off is refused.
    assert_eq!(set(&mut memory, mitigation::STRICT_HANDLE_CHECK as u64, 1), 0);
    assert_eq!(error(&ctx), ERROR_ACCESS_DENIED);
    assert_eq!(set(&mut memory, mitigation::IMAGE_LOAD as u64, 1), 0);
    assert_eq!(report(&ctx, &mut memory, mitigation::IMAGE_LOAD as u64), 5);
    let _ = memory.write_u64(0x5100, 0);
    assert_eq!(call(&ctx, &mut memory, "SetProcessMitigationPolicy", &[0, 0x5100, 8]), 0, "DEP stays on");
    assert_eq!(error(&ctx), ERROR_ACCESS_DENIED);
    // Policies that cannot be set, flags there are not.
    assert_eq!(set(&mut memory, mitigation::CONTROL_FLOW_GUARD as u64, 1), 0);
    assert_eq!(error(&ctx), ERROR_INVALID_PARAMETER);
    assert_eq!(set(&mut memory, mitigation::EXTENSION_POINT_DISABLE as u64, 2), 0);
    assert_eq!(set(&mut memory, 99, 1), 0);
    assert_eq!(Policies::default().enforced(), 0);
}

#[test]
fn a_process_without_dynamic_code_makes_no_memory_executable() {
    let (ctx, mut memory) = top(true);
    // PAGE_EXECUTE_READWRITE is fine before.
    assert_eq!(call_in(&ctx, &mut memory, "KERNEL32.dll", "VirtualAlloc", &[0, 0x1000, 0x3000, 0x40]), None);
    let _ = memory.write_u32(0x5100, 1);
    assert_eq!(call(&ctx, &mut memory, "SetProcessMitigationPolicy", &[mitigation::DYNAMIC_CODE as u64, 0x5100, 4]), 1);
    for (name, args) in [
        ("VirtualAlloc", vec![0u64, 0x1000, 0x3000, 0x40]),
        ("VirtualAlloc", vec![0, 0x1000, 0x2000, 0x20]),
        ("VirtualProtect", vec![0x10_0000, 0x1000, 0x20, 0x5200]),
        ("VirtualAllocEx", vec![u64::MAX, 0, 0x1000, 0x3000, 0x10]),
        ("VirtualProtectEx", vec![u64::MAX, 0x10_0000, 0x1000, 0x80, 0x5200]),
        ("MapViewOfFile", vec![0x44, 0x24, 0, 0, 0]),
    ] {
        assert_eq!(call_in(&ctx, &mut memory, "KERNEL32.dll", name, &args), Some(0), "{name} {args:x?}");
        assert_eq!(error(&ctx), ERROR_DYNAMIC_CODE_BLOCKED);
    }
    assert_eq!(call_in(&ctx, &mut memory, "ntdll.dll", "NtAllocateVirtualMemory", &[u64::MAX, 0x5300, 0, 0x5308, 0x3000, 0x40]), Some(0xC000_0604));
    // Data is fine; so is code in another process.
    assert_eq!(call_in(&ctx, &mut memory, "KERNEL32.dll", "VirtualAlloc", &[0, 0x1000, 0x3000, 0x04]), None);
    assert_eq!(call_in(&ctx, &mut memory, "KERNEL32.dll", "VirtualProtect", &[0x10_0000, 0x1000, 0x02, 0x5200]), None);
    let (other, _) = top(true);
    let handle = kobj::with(|k| k.process_handle(pid_of(&ctx), pid_of(&other)).unwrap());
    assert_eq!(call_in(&ctx, &mut memory, "KERNEL32.dll", "VirtualAllocEx", &[handle as u64, 0, 0x1000, 0x3000, 0x40]), None);
    // And the policy is reported.
    assert_eq!(report(&ctx, &mut memory, mitigation::DYNAMIC_CODE as u64), 1);
    // Started with it (PROHIBIT_DYNAMIC_CODE_ALWAYS_ON).
    let (started, mut memory) = mitigated([PROHIBIT_DYNAMIC_CODE, 0], 0);
    assert_eq!(call_in(&started, &mut memory, "KERNEL32.dll", "VirtualAlloc", &[0, 0x1000, 0x3000, 0x40]), Some(0));
}

#[test]
fn a_process_restricted_from_children_starts_none() {
    let (ctx, mut memory) = mitigated([0, 0], 1);
    for (name, value) in [("CreateProcessW", 0), ("CreateProcessAsUserW", 0), ("ShellExecuteExW", 0), ("ShellExecuteW", 5), ("WinExec", 5)] {
        assert_eq!(call_in(&ctx, &mut memory, "KERNEL32.dll", name, &[0; 11]), Some(value), "{name}");
        assert_eq!(error(&ctx), ERROR_ACCESS_DENIED);
    }
    assert_eq!(spawn(&ctx, &Launch::default(), 0).err(), Some(ERROR_ACCESS_DENIED));
    // Its parent may.
    let (parent, mut memory) = top(true);
    assert_eq!(call_in(&parent, &mut memory, "KERNEL32.dll", "CreateProcessW", &[0; 10]), None);
}

#[test]
fn win32k_lockdown_refuses_user32_and_gdi32() {
    let (ctx, mut memory) = mitigated([WIN32K_DISABLE, 0], 0);
    assert_eq!(report(&ctx, &mut memory, mitigation::SYSTEM_CALL_DISABLE as u64), 1);
    assert_eq!(user32(&ctx, &mut memory, "GetDC", &[0]), Some(0));
    assert_eq!(error(&ctx), ERROR_ACCESS_DENIED);
    assert_eq!(call_in(&ctx, &mut memory, "GDI32.dll", "CreateCompatibleDC", &[0]), Some(0));
    assert_eq!(user32(&ctx, &mut memory, "CreateWindowExW", &[0; 12]), Some(0));
    // What Windows answers in user mode still works, and the rest of
    // the system.
    assert_eq!(user32(&ctx, &mut memory, "GetSystemMetrics", &[0]), None);
    assert_eq!(user32(&ctx, &mut memory, "CharUpperW", &[0x1000]), None);
    assert_eq!(call_in(&ctx, &mut memory, "KERNEL32.dll", "GetTickCount", &[]), None);
    assert!(!mitigation::is_win32k("kernel32.dll", "GetDC"));
    assert!(mitigation::is_win32k("user32", "GetDC"));
}

#[test]
fn images_from_the_network_or_low_folders_are_not_loaded() {
    let (ctx, mut memory) = mitigated([IMAGE_LOAD_NO_REMOTE | IMAGE_LOAD_NO_LOW_LABEL, 0], 0);
    for path in ["\\\\server\\share\\evil.dll", "\\\\?\\UNC\\server\\share\\evil.dll", "C:\\Users\\ann\\AppData\\LocalLow\\evil.dll"] {
        let _ = memory.write_bytes(0x1000, &wide(path));
        assert_eq!(call_in(&ctx, &mut memory, "KERNEL32.dll", "LoadLibraryW", &[0x1000]), Some(0), "{path}");
        assert_eq!(error(&ctx), ERROR_ACCESS_DENIED);
        assert_eq!(call_in(&ctx, &mut memory, "KERNEL32.dll", "LoadLibraryExW", &[0x1000, 0, 0x800]), Some(0), "{path}");
        // As data, no code is loaded.
        assert_eq!(call_in(&ctx, &mut memory, "KERNEL32.dll", "LoadLibraryExW", &[0x1000, 0, 0x2]), None, "{path}");
    }
    // LdrLoadDll(path, flags, UNICODE_STRING*, &module)
    let name = wide("\\??\\UNC\\server\\share\\evil.dll");
    let _ = memory.write_bytes(0x2000, &name);
    let _ = memory.write_bytes(0x1F00, &((name.len() - 2) as u16).to_le_bytes());
    let _ = memory.write_u64(0x1F08, 0x2000);
    assert_eq!(call_in(&ctx, &mut memory, "ntdll.dll", "LdrLoadDll", &[0, 0, 0x1F00, 0x1F80]), Some(0xC000_0022));
    for path in ["C:\\Program Files\\Mozilla Firefox\\xul.dll", "\\\\?\\C:\\Windows\\System32\\d3d11.dll", "user32.dll"] {
        let _ = memory.write_bytes(0x1000, &wide(path));
        assert_eq!(call_in(&ctx, &mut memory, "KERNEL32.dll", "LoadLibraryW", &[0x1000]), None, "{path}");
    }
    let _ = memory.write_bytes(0x1000, b"\\\\server\\evil.dll\0");
    assert_eq!(call_in(&ctx, &mut memory, "KERNEL32.dll", "LoadLibraryA", &[0x1000]), Some(0));
}

#[test]
fn only_system_fonts_are_loaded_with_fonts_disabled() {
    let (ctx, mut memory) = mitigated([FONT_DISABLE, 0], 0);
    let _ = memory.write_bytes(0x1000, &wide("C:\\Users\\ann\\Downloads\\odd.ttf"));
    assert_eq!(call_in(&ctx, &mut memory, "GDI32.dll", "AddFontResourceW", &[0x1000]), Some(0));
    assert_eq!(call_in(&ctx, &mut memory, "GDI32.dll", "AddFontMemResourceEx", &[0x2000, 100, 0, 0x3000]), Some(0));
    let _ = memory.write_bytes(0x1000, &wide("C:\\Windows\\Fonts\\arial.ttf"));
    assert_eq!(call_in(&ctx, &mut memory, "GDI32.dll", "AddFontResourceExW", &[0x1000, 0x10, 0]), None);
}

#[test]
fn an_unconfined_process_is_not_checked() {
    let (ctx, mut memory) = top(true);
    assert_eq!(policy(&ctx), Policy::default());
    assert_eq!(user32(&ctx, &mut memory, "OpenClipboard", &[0]), None);
    assert_eq!(call_in(&ctx, &mut memory, "KERNEL32.dll", "CreateProcessW", &[0; 10]), None);
    let _ = memory.write_bytes(0x1000, &wide("\\\\server\\share\\x.dll"));
    assert_eq!(call_in(&ctx, &mut memory, "KERNEL32.dll", "LoadLibraryW", &[0x1000]), None);
}

#[test]
fn security_capabilities_make_the_child_an_app_container() {
    // #76: PROC_THREAD_ATTRIBUTE_SECURITY_CAPABILITIES (the package's SID,
    // its capabilities, their count) and, for a less privileged one,
    // PROC_THREAD_ATTRIBUTE_ALL_APPLICATION_PACKAGES_POLICY opting out.
    use crate::win32::security::sid;
    let mut memory = Sparse::new(8);
    let package = sid::app_container("fx.sb.cdm.Test");
    let (capability, _) = sid::capability("lpacCom");
    let _ = memory.write_bytes(0x3000, &package.to_bytes());
    let _ = memory.write_bytes(0x3100, &capability.to_bytes());
    // SID_AND_ATTRIBUTES (8-byte pointer, attributes, padding).
    let _ = memory.write_u64(0x3200, 0x3100);
    let _ = memory.write_u32(0x3208, 4);
    // SECURITY_CAPABILITIES.
    let _ = memory.write_u64(0x4000, 0x3000);
    let _ = memory.write_u64(0x4008, 0x3200);
    let _ = memory.write_u32(0x4010, 1);
    let _ = memory.write_u32(0x4100, 1);
    let mut launch = Launch::default();
    attribute(&mut memory, PROC_THREAD_ATTRIBUTE_SECURITY_CAPABILITIES, 0x4000, 24, &mut launch);
    let app_container = launch.app_container.clone().expect("an AppContainer");
    assert_eq!((&app_container.package, &app_container.capabilities, app_container.lpac), (&package, &vec![capability], false));
    attribute(&mut memory, PROC_THREAD_ATTRIBUTE_ALL_APPLICATION_PACKAGES_POLICY, 0x4100, 4, &mut launch);
    assert!(launch.app_container.as_ref().unwrap().lpac, "opted out of ALL APPLICATION PACKAGES");
}

#[test]
fn get_kernel_object_security_on_a_file_gives_its_dacl_as_windows_shows_it() {
    // #452: GetKernelObjectSecurity with a file's handle (Chromium's
    // sandbox asks it so of handles it brokers) gives the file's DACL as
    // GetSecurityInfo does, what its folder hands down marked inherited,
    // not the window station's open-to-all one.
    let drive = crate::win32::crt::TestDir::drive("kernel-object-security-452");
    ::std::fs::write(drive.join("Otw452K.txt"), b"x").unwrap();
    let (ctx, mut memory) = crate::win32::nt6::testing::x64();
    let _ = memory.write_bytes(0x11000, &wide("C:\\Otw452K.txt"));
    // GENERIC_READ | READ_CONTROL | WRITE_DAC, OPEN_EXISTING.
    let file = u64::from(crate::win32::nt6::win32(&ctx, &mut memory, "KERNEL32.dll", "CreateFileW", &[0x11000, 0x8006_0000, 1, 0, 3, 0x80, 0]));
    assert!(file != 0 && file != u64::from(u32::MAX), "CreateFileW: {file:#x}, error {}", ctx.shared.borrow().last_error);
    assert_eq!(call_in(&ctx, &mut memory, "ADVAPI32.dll", "GetKernelObjectSecurity", &[file, 4, 0x12000, 0, 0x11F00]), Some(0));
    let needed = memory.read_u32(0x11F00).unwrap();
    assert!(needed > 20, "a DACL with entries: {needed}");
    assert_eq!(call_in(&ctx, &mut memory, "ADVAPI32.dll", "GetKernelObjectSecurity", &[file, 4, 0x12000, needed as u64, 0x11F00]), Some(1));
    let bytes = memory.read_bytes(0x12000, needed as usize).unwrap();
    let shown = crate::win32::security::descriptor::to_sddl(&bytes, 4).unwrap();
    assert!(shown.starts_with("D:AI(") && shown.contains("(A;ID;FA;;;BA)"), "{shown}");
    // SetKernelObjectSecurity with the handle keeps the DACL on the file,
    // as it was given (a low-level call: nothing inherited). The window
    // stations' part passes it on; the rest of OTW keeps it.
    let given = crate::win32::security::descriptor::from_sddl("D:P(A;;FA;;;BA)").unwrap();
    let _ = memory.write_bytes(0x13000, &given);
    assert_eq!(call_in(&ctx, &mut memory, "ADVAPI32.dll", "SetKernelObjectSecurity", &[file, 4, 0x13000]), None);
    assert_eq!(crate::win32::nt6::win32(&ctx, &mut memory, "ADVAPI32.dll", "SetKernelObjectSecurity", &[file as u32, 4, 0x13000]), 1);
    assert_eq!(call_in(&ctx, &mut memory, "ADVAPI32.dll", "GetKernelObjectSecurity", &[file, 4, 0x12000, 0x200, 0x11F00]), Some(1));
    let needed = memory.read_u32(0x11F00).unwrap() as usize;
    let shown = crate::win32::security::descriptor::to_sddl(&memory.read_bytes(0x12000, needed).unwrap(), 4).unwrap();
    assert_eq!(shown, "D:P(A;;FA;;;BA)");
    let object = crate::win32::security::object_acl::file("C:\\Otw452K.txt").unwrap();
    crate::win32::security::object_acl::forget_tree(&object);
}

/// A 64-bit program's font path above 4 GiB is read whole (#1710): the
/// low half holds the other kind of path, which a cut read would see.
#[test]
fn a_64_bit_programs_font_path_above_4_gib_is_checked_whole() {
    let (ctx, _) = mitigated([FONT_DISABLE, 0], 0);
    let mut m = crate::win32::nt6::testing::High::new();
    let at = 0x2_0000_1000u64;
    let _ = m.write_bytes_at(at, &wide("C:\\Users\\ann\\Downloads\\odd.ttf"));
    let _ = m.write_bytes(0x1000, &wide("C:\\Windows\\Fonts\\arial.ttf"));
    assert_eq!(super::call(&ctx, &mut m, "GDI32.dll", "AddFontResourceW", &[at]).map(|o| o.value), Some(0));
    let _ = m.write_bytes_at(at, &wide("C:\\Windows\\Fonts\\arial.ttf"));
    let _ = m.write_bytes(0x1000, &wide("C:\\Users\\ann\\Downloads\\odd.ttf"));
    assert!(super::call(&ctx, &mut m, "GDI32.dll", "AddFontResourceExW", &[at, 0x10, 0]).is_none());
}

#[test]
fn a_64_bit_program_s_attributes_above_4_gib_are_read_whole() {
    // #1998: Chromium keeps its STARTUPINFOEX, attribute list and the
    // values (job list, mitigation words, child policy, SECURITY_CAPABILITIES
    // and the SIDs it points to) in its heap above 4 GiB.
    use crate::win32::nt6::testing::High;
    use crate::win32::security::sid;
    let (ctx, _) = top(true);
    let mut memory = High::new();
    let high = 0x1984_0000_0000u64;
    let (info, list) = (high + 0x1000, high + 0x2000);
    let _ = memory.write_bytes_at(info, &112u32.to_le_bytes());
    let _ = memory.write_bytes_at(info + 104, &list.to_le_bytes());
    let _ = memory.write_bytes_at(list, &0x4C57_544Fu32.to_le_bytes());
    let _ = memory.write_bytes_at(list + 4, &5u32.to_le_bytes());
    let words = [BOTTOM_UP_ASLR | SEHOP, FSCTL_DISABLE];
    let (package, (capability, _)) = (sid::app_container("chromium.gpu.Test"), sid::capability("lpacCom"));
    let values: [(u64, u64, &[u8]); 4] = [
        (high + 0x4000, 16, &[words[0].to_le_bytes(), words[1].to_le_bytes()].concat()),
        (high + 0x4100, 4, &1u32.to_le_bytes()),
        (high + 0x4200, 16, &[0xA0_0010u64.to_le_bytes(), 0xA0_0014u64.to_le_bytes()].concat()),
        // SECURITY_CAPABILITIES: the package SID, SID_AND_ATTRIBUTES, a count.
        (high + 0x4300, 24, &[(high + 0x5000).to_le_bytes(), (high + 0x5200).to_le_bytes(), 1u64.to_le_bytes()].concat()),
    ];
    let attributes = [PROC_THREAD_ATTRIBUTE_MITIGATION_POLICY, PROC_THREAD_ATTRIBUTE_CHILD_PROCESS_POLICY, PROC_THREAD_ATTRIBUTE_JOB_LIST, PROC_THREAD_ATTRIBUTE_SECURITY_CAPABILITIES];
    for (index, (&attribute, &(value, size, bytes))) in attributes.iter().zip(values.iter()).enumerate() {
        let _ = memory.write_bytes_at(value, bytes);
        let entry = list + 8 + 24 * index as u64;
        let _ = memory.write_bytes_at(entry, &attribute.to_le_bytes());
        let _ = memory.write_bytes_at(entry + 8, &value.to_le_bytes());
        let _ = memory.write_bytes_at(entry + 16, &size.to_le_bytes());
    }
    let _ = memory.write_bytes_at(high + 0x5000, &package.to_bytes());
    let _ = memory.write_bytes_at(high + 0x5100, &capability.to_bytes());
    let _ = memory.write_bytes_at(high + 0x5200, &(high + 0x5100).to_le_bytes());
    let _ = memory.write_bytes_at(high + 0x5208, &4u32.to_le_bytes());
    // PROC_THREAD_ATTRIBUTE_ALL_APPLICATION_PACKAGES_POLICY last.
    let _ = memory.write_bytes_at(high + 0x4400, &1u32.to_le_bytes());
    for (offset, value) in [(0, PROC_THREAD_ATTRIBUTE_ALL_APPLICATION_PACKAGES_POLICY), (8, high + 0x4400), (16, 4)] {
        let _ = memory.write_bytes_at(list + 8 + 24 * 4 + offset, &value.to_le_bytes());
    }
    // The low halves hold something else: nothing may be read there.
    let _ = memory.write_bytes(0x4000, &[0xEE; 0x2000]);
    let wide = [0, 0, 0, 0, 0, 0x8_0004, 0, 0, info, 0];
    let narrow: Vec<u32> = wide.iter().map(|&a| a as u32).collect();
    let options = crate::win32::x64::as_call(&ctx, &wide, || crate::win32::sync::launch_options(&ctx, &mut memory, &narrow, true));
    let app_container = options.sandbox.app_container.clone().expect("an AppContainer");
    assert_eq!((&app_container.package, &app_container.capabilities, app_container.lpac), (&package, &vec![capability], true));
    assert_eq!(
        options.sandbox,
        Launch { jobs: vec![0xA0_0010, 0xA0_0014], mitigations: words, child_policy: 1, app_container: Some(app_container), all_app_packages_policy: 1, ..Launch::default() }
    );
}
