//! The access a process or thread handle was granted (#1336), as measured
//! on Windows (`scripts/windows-oracle/access1336.c`, Server 2025 and 2022,
//! 64-bit and 32-bit alike; kept as `testdata/access1336-windows.txt`):
//!
//! - OpenThread and OpenProcess grant what was asked, the generic rights
//!   mapped (thread: GENERIC_READ 0x20848, GENERIC_WRITE 0x21437,
//!   GENERIC_EXECUTE 0x121800; process: 0x21410, 0x23BEA, 0x121001;
//!   GENERIC_ALL all), MAXIMUM_ALLOWED all (OTW checks no security
//!   descriptor here), and the *_QUERY_INFORMATION right brings
//!   *_QUERY_LIMITED_INFORMATION along (a thread's SET_INFORMATION its
//!   SET_LIMITED_INFORMATION and SUSPEND_RESUME THREAD_RESUME). Asking
//!   for nothing fails with ERROR_ACCESS_DENIED.
//! - DuplicateHandle with DUPLICATE_SAME_ACCESS keeps the source's; else
//!   the access asked for, mapped the same, even more than the source
//!   had, and nothing at all for MAXIMUM_ALLOWED or 0 (a handle that may
//!   do nothing). The pseudo handles, CreateThread's and CreateProcess's
//!   have every right.
//! - GetThreadId, GetProcessIdOfThread, GetExitCodeThread and
//!   NtQueryInformationThread's ThreadBasicInformation need
//!   THREAD_QUERY_LIMITED_INFORMATION; its ThreadQuerySetWin32StartAddress
//!   and ThreadIsIoPending THREAD_QUERY_INFORMATION. GetProcessId,
//!   GetExitCodeProcess and NtQueryInformationProcess's
//!   ProcessBasicInformation need PROCESS_QUERY_LIMITED_INFORMATION;
//!   WaitForSingleObject SYNCHRONIZE (else WAIT_FAILED). Without: 0 (or
//!   WAIT_FAILED) with ERROR_ACCESS_DENIED, STATUS_ACCESS_DENIED from the
//!   Nt calls; a handle of the wrong kind still fails with
//!   ERROR_INVALID_HANDLE first.
//!
//! A file mapping (section) handle keeps its access too (#1368), as
//! measured on Windows (`scripts/windows-oracle/map1368.c`, the same on
//! Server 2025 and 2022, 64-bit and 32-bit, for paging-file and file
//! mappings alike; kept as `testdata/map1368-windows.txt`):
//!
//! - CreateFileMapping grants the standard rights, SECTION_QUERY and
//!   SECTION_MAP_READ, with SECTION_MAP_WRITE for PAGE_READWRITE and
//!   PAGE_EXECUTE_READWRITE and SECTION_MAP_EXECUTE for the executable
//!   protections (0xF0007, 0xF0005, 0xF000F, 0xF000D), never
//!   SECTION_EXTEND_SIZE.
//! - OpenFileMapping grants what was asked as the others do (generic
//!   read 0x20005, write 0x20002, execute 0x20008, all and
//!   MAXIMUM_ALLOWED 0xF001F; nothing: ERROR_ACCESS_DENIED), after
//!   KERNELBASE turns FILE_MAP_COPY alone into FILE_MAP_READ and
//!   FILE_MAP_EXECUTE (0x20) into SECTION_MAP_EXECUTE (8).
//!   DuplicateHandle does not: there 0x20 is no right and is dropped.
//! - MapViewOfFile asks for a page protection (`view_protect`), which
//!   NtMapViewOfSection checks first against the handle (`view_right`;
//!   STATUS_ACCESS_DENIED, ERROR_ACCESS_DENIED), then against the
//!   mapping's protection (STATUS_SECTION_PROTECTION,
//!   ERROR_INVALID_PARAMETER).
//! - CreateDIBSection needs SECTION_MAP_READ and SECTION_MAP_WRITE
//!   (`gdi::dib_view`).
//!
//! The mask goes with the handle into another process (#1380), as
//! measured on Windows (`scripts/windows-oracle/xproc1380.c`, the same on
//! Server 2025 and 2022, 64-bit and 32-bit; kept as
//! `testdata/xproc1380-windows.txt`): a handle DuplicateHandle puts into
//! another process, or one that process duplicates out of this one, is
//! granted by the same rules as a copy within one process (the source's
//! for DUPLICATE_SAME_ACCESS, else what was asked, even more than the
//! source had; nothing for 0 and MAXIMUM_ALLOWED), and an inherited one
//! (bInheritHandles, PROC_THREAD_ATTRIBUTE_HANDLE_LIST) has its parent's.
//! A process may duplicate its handle to itself with every right whatever
//! the handle was granted. An event, mutex or semaphore duplicated with
//! GENERIC_READ gets STANDARD_RIGHTS_READ and the QUERY_STATE right
//! (0x20001), which neither waits nor sets; SetEvent and ReleaseSemaphore
//! need EVENT_MODIFY_STATE and SEMAPHORE_MODIFY_STATE (ERROR_ACCESS_DENIED),
//! ReleaseMutex no right at all.
//!
//! What the other calls on a process or thread handle need (#1364), as
//! measured on Windows with a handle put into another process or
//! inherited (`scripts/windows-oracle/access1364.c`, the same on Server
//! 2025 and 2022, 64-bit and 32-bit; kept as
//! `testdata/access1364-windows.txt`): see `CALLS`. Each fails with
//! ERROR_ACCESS_DENIED, returning what it returns on any failure (0;
//! SuspendThread and ResumeThread -1; GetThreadPriority
//! THREAD_PRIORITY_ERROR_RETURN). ResumeThread needs THREAD_RESUME alone,
//! which THREAD_SUSPEND_RESUME brings; PROCESS_SET_INFORMATION brings
//! PROCESS_SET_LIMITED_INFORMATION, PROCESS_VM_WRITE with
//! PROCESS_VM_OPERATION PROCESS_QUERY_LIMITED_INFORMATION. The three
//! waits need SYNCHRONIZE (`refuse`).
//!
//! A handle to an object of `kobj` (a paging-file section, a process
//! another process was given, a shared event, mutex, semaphore or timer)
//! keeps its mask there (`kobj::Kernel::access`), where another process
//! reads it when it duplicates the handle out or inherits it; this
//! process's own objects' handles keep theirs here.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::win32::ApiContext;

/// Every right of a process or thread (PROCESS_ALL_ACCESS,
/// THREAD_ALL_ACCESS).
pub const ALL_ACCESS: u32 = 0x001F_FFFF;
pub const SYNCHRONIZE: u32 = 0x0010_0000;
pub const THREAD_QUERY_INFORMATION: u32 = 0x40;
pub const THREAD_QUERY_LIMITED_INFORMATION: u32 = 0x800;
pub const PROCESS_QUERY_LIMITED_INFORMATION: u32 = 0x1000;
const MAXIMUM_ALLOWED: u32 = 0x0200_0000;
const GENERIC_ALL: u32 = 0x1000_0000;
const GENERIC_EXECUTE: u32 = 0x2000_0000;
const GENERIC_WRITE: u32 = 0x4000_0000;
const GENERIC_READ: u32 = 0x8000_0000;
const DUPLICATE_SAME_ACCESS: u32 = 2;
/// Every right of a section (SECTION_ALL_ACCESS).
pub const SECTION_ALL_ACCESS: u32 = 0x000F_001F;
pub const SECTION_MAP_WRITE: u32 = 0x2;
pub const SECTION_MAP_READ: u32 = 0x4;
pub const SECTION_MAP_EXECUTE: u32 = 0x8;
pub const STATUS_ACCESS_DENIED: u32 = 0xC000_0022;
pub const STATUS_SECTION_PROTECTION: u32 = 0xC000_004E;
const FILE_MAP_COPY: u32 = 0x1;
const FILE_MAP_WRITE: u32 = 0x2;
const FILE_MAP_READ: u32 = 0x4;
const FILE_MAP_EXECUTE: u32 = 0x20;

/// What kind of object a handle's rights are of.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Thread,
    Process,
    /// A file mapping: a section in the paging file (`ipc`) or a file's
    /// mapping (`xp`).
    Section,
    /// An event, a mutex, a semaphore or a waitable timer (#1373: their
    /// rights are `on_duplicate_object`'s).
    Object,
}

/// Every right of an object of `kind`.
fn all(kind: Kind) -> u32 {
    match kind {
        Kind::Section => SECTION_ALL_ACCESS,
        Kind::Thread | Kind::Process | Kind::Object => ALL_ACCESS,
    }
}

/// The rights `desired` grants on an object of `kind`: the generic ones
/// mapped and the ones a right brings along added. `MAXIMUM_ALLOWED` is
/// left to the caller.
fn mapped(kind: Kind, desired: u32) -> u32 {
    let (read, write, execute, implied): (u32, u32, u32, &[(u32, u32)]) = match kind {
        // Standard read with SECTION_QUERY | SECTION_MAP_READ, standard
        // write with SECTION_MAP_WRITE, standard execute with
        // SECTION_MAP_EXECUTE.
        Kind::Section => (0x0002_0005, 0x0002_0002, 0x0002_0008, &[]),
        // THREAD_QUERY_INFORMATION, THREAD_SET_INFORMATION,
        // THREAD_SUSPEND_RESUME bring THREAD_QUERY_LIMITED_INFORMATION,
        // THREAD_SET_LIMITED_INFORMATION and THREAD_RESUME.
        Kind::Thread => (0x0002_0848, 0x0002_1437, 0x0012_1800, &[(0x40, 0x800), (0x20, 0x400), (0x2, 0x1000)]),
        // PROCESS_QUERY_INFORMATION brings PROCESS_QUERY_LIMITED_INFORMATION,
        // PROCESS_SET_INFORMATION PROCESS_SET_LIMITED_INFORMATION, and
        // PROCESS_VM_WRITE with PROCESS_VM_OPERATION (both)
        // PROCESS_QUERY_LIMITED_INFORMATION too (#1364).
        Kind::Process => (0x0002_1410, 0x0002_3BEA, 0x0012_1001, &[(0x400, 0x1000), (0x200, 0x2000), (0x28, 0x1000)]),
        // Standard read with the QUERY_STATE right (#1380); write with
        // MODIFY_STATE, execute with SYNCHRONIZE (`objaccess`, #2332).
        Kind::Object => (0x0002_0001, 0x0002_0002, 0x0012_0000, &[]),
    };
    // (A section takes SYNCHRONIZE asked for, though its every right has
    // it not: `dacl2045.c`, #2045.)
    let valid = if kind == Kind::Section { SECTION_ALL_ACCESS | SYNCHRONIZE } else { all(kind) };
    let mut granted = desired & valid;
    for (bit, rights) in [(GENERIC_READ, read), (GENERIC_WRITE, write), (GENERIC_EXECUTE, execute), (GENERIC_ALL, all(kind))] {
        if desired & bit != 0 {
            granted |= rights;
        }
    }
    for &(rights, brings) in implied {
        if granted & rights == rights {
            granted |= brings;
        }
    }
    granted
}

/// OpenThread's or OpenProcess's grant for `desired`; None when it asks
/// for nothing (ERROR_ACCESS_DENIED on Windows).
pub fn on_open(kind: Kind, desired: u32) -> Option<u32> {
    if desired & MAXIMUM_ALLOWED != 0 {
        return Some(all(kind));
    }
    Some(mapped(kind, desired)).filter(|&granted| granted != 0)
}

/// DuplicateHandle's grant: the source's for DUPLICATE_SAME_ACCESS, else
/// `desired` mapped (MAXIMUM_ALLOWED gives nothing there).
pub fn on_duplicate(kind: Kind, source: u32, desired: u32, options: u32) -> u32 {
    if options & DUPLICATE_SAME_ACCESS != 0 {
        source
    } else {
        mapped(kind, desired & !MAXIMUM_ALLOWED)
    }
}

/// DuplicateHandle's grant for an event, mutex, semaphore or timer
/// (#1373): the source's for DUPLICATE_SAME_ACCESS, else the specific and
/// standard rights asked for (an event duplicated with EVENT_MODIFY_STATE
/// alone cannot be waited on: ERROR_ACCESS_DENIED), GENERIC_READ
/// 0x20001, MAXIMUM_ALLOWED and 0 nothing (#1380). Generic write and
/// execute were not measured for these: every right.
pub fn on_duplicate_object(source: u32, desired: u32, options: u32) -> u32 {
    on_duplicate(Kind::Object, source, desired, options)
}

/// READ_CONTROL and WRITE_DAC: what an object's owner may have whatever
/// its DACL says.
const OWNER_RIGHTS: u32 = 0x0006_0000;

/// The rights DuplicateHandle checks against a section's DACL (#2045):
/// none (None) for DUPLICATE_SAME_ACCESS or when what is asked, mapped,
/// is within the source's `source` access; else all of it, less what its
/// owner may always have. Measured on Windows (`dacl2045.c`, kept as
/// `testdata/dacl2045-windows.txt`): a section made with an empty DACL,
/// named or not, duplicated from a FILE_MAP_READ | SECTION_QUERY handle
/// to FILE_MAP_WRITE fails with ERROR_ACCESS_DENIED (Chromium's read-only
/// shared memory is that, and checked so), to GENERIC_READ (0x20005, more
/// than 5) too, to READ_CONTROL or WRITE_DAC alone it works.
pub fn checked_on_duplicate(source: u32, desired: u32, options: u32) -> Option<u32> {
    if options & DUPLICATE_SAME_ACCESS != 0 {
        return None;
    }
    let wanted = mapped(Kind::Section, desired & !MAXIMUM_ALLOWED);
    (wanted & !source != 0).then_some(wanted & !OWNER_RIGHTS)
}

/// Whether DuplicateHandle of `source`'s `handle` to a section, of access
/// `access`, may give `desired` with `options` in `ctx`'s process: what
/// [`checked_on_duplicate`] leaves to check, against the section's DACL
/// (`object_acl::kernel_access`). One made without a descriptor, or with
/// a NULL DACL, grants all (#1368's "even more than the source had").
pub fn may_duplicate_section(ctx: &ApiContext, source: u32, handle: u32, access: u32, desired: u32, options: u32) -> bool {
    use crate::win32::security::object_acl;
    let Some(checked) = checked_on_duplicate(access, desired, options) else {
        return true;
    };
    let Some(id) = crate::win32::kobj::with(|k| k.object_id(source, handle)) else {
        return true;
    };
    let token = crate::win32::security::handles::effective(ctx);
    object_acl::kernel_access(&token, &object_acl::Object::Kernel(id), checked, object_acl::SECTION_MAPPING)
}

/// Whether this process's `handle` is a thread's or a process's (a
/// started program's PROCESS_INFORMATION.hThread a thread's) or a file
/// mapping's; None for other handles.
pub fn kind_of(ctx: &ApiContext, handle: u32) -> Option<Kind> {
    use super::Object;
    match handle {
        u32::MAX => return Some(Kind::Process),
        0xFFFF_FFFE => return Some(Kind::Thread),
        _ => {}
    }
    match ctx.shared.borrow().sync.objects.get(&handle) {
        Some(Object::Thread { .. } | Object::RemoteThread { .. } | Object::Process { thread: Some(_), .. }) => return Some(Kind::Thread),
        Some(Object::Process { thread: None, .. }) => return Some(Kind::Process),
        Some(_) => return None,
        None => {}
    }
    if crate::win32::ipc::mapping_of(ctx, handle).is_some() {
        return Some(Kind::Section);
    }
    // (A thread another process gave this one, not taken in yet: #1400.)
    let me = ctx.shared.borrow().pid;
    if crate::win32::kobj::with(|k| matches!(k.get(me, handle), Some(crate::win32::kobj::Object::Thread { .. }))) {
        return Some(Kind::Thread);
    }
    super::process_id(ctx, handle).map(|_| Kind::Process)
}

/// Keep `granted` as the access of this process's handle `handle` to an
/// object of `kind`. (A section's are kept apart from a process's or a
/// thread's, which `denies` looks at for any handle.)
pub fn set_of(ctx: &ApiContext, kind: Kind, handle: u32, granted: u32) {
    if kind != Kind::Section {
        return set(ctx, handle, granted);
    }
    let every = granted & SECTION_ALL_ACCESS == SECTION_ALL_ACCESS;
    if set_kept(ctx, handle, (!every).then_some((true, granted))) {
        return;
    }
    {
        let mut shared = ctx.shared.borrow_mut();
        if every {
            shared.sync.section_access.remove(&handle);
        } else {
            shared.sync.section_access.insert(handle, granted);
        }
    }
    crate::win32::ipc::export(ctx, handle);
}

/// The access of this process's handle `handle` to an object of `kind`:
/// every right unless it was made, opened or duplicated with less.
pub fn of_kind(ctx: &ApiContext, kind: Kind, handle: u32) -> u32 {
    if kind != Kind::Section {
        return of(ctx, handle);
    }
    if let Some(&granted) = ctx.shared.borrow().sync.section_access.get(&handle) {
        return granted;
    }
    kept(ctx, handle, true).unwrap_or(SECTION_ALL_ACCESS)
}

/// Keep `access` (None: every right) in `kobj` when this process's
/// `handle` is a handle to an object there; whether it is.
fn set_kept(ctx: &ApiContext, handle: u32, access: Option<(bool, u32)>) -> bool {
    // (A shared event, mutex, semaphore or timer keeps this process's own
    // number there: any handle may be one.)
    let me = ctx.shared.borrow().pid;
    crate::win32::kobj::with(|k| {
        let ours = k.owns(me, handle);
        if ours {
            k.set_access(me, handle, access);
        }
        ours
    })
}

/// The access `kobj` keeps of this process's `handle` (a section's when
/// `section`), if less than every right.
fn kept(ctx: &ApiContext, handle: u32, section: bool) -> Option<u32> {
    if !crate::win32::kobj::any_access() {
        return None;
    }
    let me = ctx.shared.borrow().pid;
    crate::win32::kobj::with(|k| k.access(me, handle)).filter(|&(is_section, _)| is_section == section).map(|(_, granted)| granted)
}

/// The access process `pid`'s `handle` (to an object of `kobj`) has, for
/// one of `kind`: the source's of a duplicate another process makes of it
/// (#1380).
fn kept_in(pid: u32, handle: u32, kind: Kind) -> u32 {
    crate::win32::kobj::with(|k| k.access(pid, handle)).filter(|&(section, _)| section == (kind == Kind::Section)).map_or(all(kind), |(_, granted)| granted)
}

/// The kind of the object behind process `pid`'s handle `handle` to an
/// object of `kobj`, for its rights; None for one without (a pipe, a
/// file, a job, a token).
pub fn kept_kind(pid: u32, handle: u32) -> Option<Kind> {
    use crate::win32::kobj::Object;
    crate::win32::kobj::with(|k| match k.get(pid, handle)? {
        Object::Section { .. } | Object::ReservedSection { .. } | Object::FileMapping { .. } => Some(Kind::Section),
        Object::Process { .. } => Some(Kind::Process),
        Object::Thread { .. } => Some(Kind::Thread),
        Object::Event { .. } | Object::Mutex { .. } | Object::Semaphore { .. } | Object::Timer { .. } => Some(Kind::Object),
        _ => None,
    })
}

/// The access of `source`'s handle `handle` to an object of `kind`, as a
/// DuplicateHandle out of it reads it: this process's own (`of_kind`), or
/// another's kept in `kobj` (#1380).
pub fn source_access(ctx: &ApiContext, source: u32, handle: u32, kind: Kind) -> u32 {
    if source == ctx.shared.borrow().pid {
        of_kind(ctx, kind, handle)
    } else {
        kept_in(source, handle, kind)
    }
}

/// DuplicateHandle made `new` in process `target` (another, or this one)
/// to an object of `kind` of `kobj`, from a source of access `source`
/// asking for `desired` with `options`: it keeps what that grants, in
/// `kobj`, where `target` finds it (#1380).
pub fn grant_in(target: u32, new: u32, kind: Kind, source: u32, desired: u32, options: u32) {
    let granted = on_duplicate(kind, source, desired, options);
    let every = granted & all(kind) == all(kind);
    crate::win32::kobj::with(|k| k.set_access(target, new, (!every).then_some((kind == Kind::Section, granted))));
}

/// This process's `handle` became a handle to an object of `kobj` (`share`):
/// its access goes there with it (#1380).
pub fn move_to_kept(ctx: &ApiContext, handle: u32) {
    let granted = ctx.shared.borrow_mut().sync.access.remove(&handle);
    if let Some(granted) = granted {
        set_kept(ctx, handle, Some((false, granted)));
    }
}

/// What NtQueryObject tells of this process's `handle`'s access to an
/// event, a mutex, a semaphore or a timer: its mask within the kind's
/// every right (EVENT_ALL_ACCESS 0x1F0003, MUTEX_ALL_ACCESS 0x1F0001,
/// SEMAPHORE_ALL_ACCESS 0x1F0003, TIMER_ALL_ACCESS 0x1F0003). None for
/// other handles.
pub fn object_granted(ctx: &ApiContext, handle: u32) -> Option<u32> {
    use super::ObjectKind;
    // (One another process gave, not used here yet, is only in `kobj`.)
    let me = ctx.shared.borrow().pid;
    let kind = super::object_kind(ctx, handle).or_else(|| crate::win32::kobj::with(|k| k.sync_kind(me, handle)));
    let every = match kind? {
        ObjectKind::Mutex => 0x001F_0001,
        ObjectKind::Event | ObjectKind::Semaphore | ObjectKind::Timer => 0x001F_0003,
        _ => return None,
    };
    Some(of(ctx, handle) & every)
}

/// CreateFileMapping's grant for a mapping of page protection `protect`;
/// None (every right) for a protection Windows was not measured with.
pub fn on_create_mapping(protect: u32) -> Option<u32> {
    Some(match protect & 0xFF {
        0x02 | 0x08 => 0x000F_0005,
        0x04 => 0x000F_0007,
        0x20 | 0x80 => 0x000F_000D,
        0x40 => 0x000F_000F,
        _ => return None,
    })
}

/// OpenFileMapping's desired access as KERNELBASE asks for it: FILE_MAP_COPY
/// alone is FILE_MAP_READ, FILE_MAP_EXECUTE is SECTION_MAP_EXECUTE.
pub fn file_map_open(desired: u32) -> u32 {
    let desired = if desired == FILE_MAP_COPY { FILE_MAP_READ } else { desired };
    if desired & FILE_MAP_EXECUTE != 0 {
        desired & !FILE_MAP_EXECUTE | SECTION_MAP_EXECUTE
    } else {
        desired
    }
}

/// MapViewOfFile's page protection for its desired access: FILE_MAP_COPY
/// (with FILE_MAP_EXECUTE or not) copy-on-write, else FILE_MAP_WRITE
/// read/write, else FILE_MAP_READ read-only, each executable with
/// FILE_MAP_EXECUTE; anything else PAGE_NOACCESS.
pub fn view_protect(desired: u32) -> u32 {
    let protect = if desired & !FILE_MAP_EXECUTE == FILE_MAP_COPY {
        0x08
    } else if desired & FILE_MAP_WRITE != 0 {
        0x04
    } else if desired & FILE_MAP_READ != 0 {
        0x02
    } else {
        return 0x01;
    };
    if desired & FILE_MAP_EXECUTE != 0 { protect << 4 } else { protect }
}

/// The rights a view of page protection `protect` needs of its section's
/// handle; None for a protection that is none of the eight.
fn view_right(protect: u32) -> Option<u32> {
    Some(match protect & 0xFF {
        0x01 | 0x02 | 0x08 => SECTION_MAP_READ,
        0x04 => SECTION_MAP_WRITE,
        0x10 => SECTION_MAP_EXECUTE,
        0x20 | 0x80 => SECTION_MAP_EXECUTE | SECTION_MAP_READ,
        0x40 => SECTION_MAP_EXECUTE | SECTION_MAP_WRITE,
        _ => return None,
    })
}

/// NtMapViewOfSection's verdict on a view of page protection `protect`
/// through a handle granted `granted` to a mapping made with `mapping`:
/// STATUS_ACCESS_DENIED without the rights, then STATUS_SECTION_PROTECTION
/// for a writable view of a mapping that is not (PAGE_READWRITE or
/// PAGE_EXECUTE_READWRITE) or an executable one of a mapping that is not.
pub fn may_map(granted: u32, mapping: u32, protect: u32) -> Result<(), u32> {
    let Some(right) = view_right(protect) else { return Ok(()) };
    if granted & right != right {
        return Err(STATUS_ACCESS_DENIED);
    }
    let (writable, executable) = (|p: u32| matches!(p, 0x04 | 0x40), |p: u32| matches!(p, 0x10 | 0x20 | 0x40 | 0x80));
    let mapping = mapping & 0xFF;
    if on_create_mapping(mapping).is_none() {
        // (A protection not measured: the view is left to be made.)
        return Ok(());
    }
    let protect = protect & 0xFF;
    if writable(protect) && !writable(mapping) || executable(protect) && !executable(mapping) {
        return Err(STATUS_SECTION_PROTECTION);
    }
    Ok(())
}

/// `may_map` for this process's mapping handle `handle`; a handle that is
/// no mapping is left to the caller. An executable's (SEC_IMAGE) needs
/// the handle's rights alone (`xmap2406.c`, #2406: a PAGE_READONLY or
/// PAGE_WRITECOPY image section maps no-access, read-only and
/// copy-on-write views, any other is STATUS_ACCESS_DENIED).
pub fn check_view(ctx: &ApiContext, handle: u32, protect: u32) -> Result<(), u32> {
    let Some((_, mapping)) = crate::win32::ipc::mapping_of(ctx, handle) else { return Ok(()) };
    if ctx.shared.borrow().image_mappings.contains(&handle) {
        let denied = view_right(protect).is_some_and(|right| of_kind(ctx, Kind::Section, handle) & right != right);
        return if denied { Err(STATUS_ACCESS_DENIED) } else { Ok(()) };
    }
    may_map(of_kind(ctx, Kind::Section, handle), mapping, protect)
}

/// MapViewOfFile's error for `may_map`'s status: ERROR_ACCESS_DENIED or
/// ERROR_INVALID_PARAMETER.
pub fn view_error(status: u32) -> u32 {
    if status == STATUS_ACCESS_DENIED { 5 } else { 87 }
}

/// The page protection the view being mapped asks for: the one
/// NtMapViewOfSection passed on (`pass_protect`, as MapViewOfFile's desired
/// access says less), else MapViewOfFile's for `desired`.
pub fn requested_protect(ctx: &ApiContext, desired: u32) -> u32 {
    ctx.shared.borrow_mut().sync.view_protect.take().unwrap_or_else(|| view_protect(desired))
}

/// Make the next view's protection `protect` (None: MapViewOfFile's own
/// again).
pub fn pass_protect(ctx: &ApiContext, protect: Option<u32>) {
    ctx.shared.borrow_mut().sync.view_protect = protect;
}

/// Keep `granted` as the access of this process's handle `handle`.
pub fn set(ctx: &ApiContext, handle: u32, granted: u32) {
    if granted & THREAD_TERMINATE == 0 {
        // A thread handle without THREAD_TERMINATE ends no thread of this
        // process's before the call is checked (#595, #1364).
        crate::kernel::terminate::forget_handle(ctx.shared.borrow().pid, handle);
    }
    let every = granted & ALL_ACCESS == ALL_ACCESS;
    if set_kept(ctx, handle, (!every).then_some((false, granted))) {
        ctx.shared.borrow_mut().sync.access.remove(&handle);
        return;
    }
    {
        let mut shared = ctx.shared.borrow_mut();
        if every {
            shared.sync.access.remove(&handle);
        } else {
            shared.sync.access.insert(handle, granted);
        }
    }
    // (What another process duplicating it out of this one reads, #1429.)
    crate::win32::ipc::export(ctx, handle);
}

/// The access of this process's handle `handle`: every right unless it
/// was opened or duplicated with less (here or, for a handle to an object
/// of `kobj`, by the process that gave it, #1380).
pub fn of(ctx: &ApiContext, handle: u32) -> u32 {
    if let Some(&granted) = ctx.shared.borrow().sync.access.get(&handle) {
        return granted;
    }
    kept(ctx, handle, false).unwrap_or(ALL_ACCESS)
}

/// Whether `handle` lacks `right` (any of its bits gives it).
pub fn denies(ctx: &ApiContext, handle: u32, right: u32) -> bool {
    of(ctx, handle) & right == 0
}

/// THREAD_TERMINATE (and PROCESS_TERMINATE).
pub const THREAD_TERMINATE: u32 = 0x1;

/// A KERNEL32 or NTDLL call on a process or thread handle and what it needs of it
/// (#1364, `access1364.c`).
pub struct CallRight {
    pub name: &'static str,
    /// Which argument the handle is.
    pub handle: usize,
    pub kind: Kind,
    /// The rights it needs, all of them.
    pub rights: u32,
    /// What it returns refused.
    pub refused: u32,
    /// Its number of arguments.
    pub args: usize,
    /// For a call of many information classes, which argument is the class
    /// and the classes measured to need the right (the others are left to
    /// the call).
    pub classes: Option<(usize, &'static [u32])>,
}

const fn right(name: &'static str, handle: usize, kind: Kind, rights: u32, refused: u32, args: usize) -> CallRight {
    CallRight { name, handle, kind, rights, refused, args, classes: None }
}

const fn right_for(name: &'static str, handle: usize, kind: Kind, rights: u32, args: usize, class: usize, classes: &'static [u32]) -> CallRight {
    CallRight { name, handle, kind, rights, refused: STATUS_ACCESS_DENIED, args, classes: Some((class, classes)) }
}

const fn nt(name: &'static str, handle: usize, kind: Kind, rights: u32, args: usize) -> CallRight {
    right(name, handle, kind, rights, STATUS_ACCESS_DENIED, args)
}

/// The calls whose rights `refused_call` checks, as measured on Windows
/// (`access1364.c`). (GetProcessId, GetExitCodeProcess, GetThreadId,
/// GetProcessIdOfThread, GetExitCodeThread and the waits are checked
/// where they are made, #1336, #1373.)
pub const CALLS: &[CallRight] = &[
    right("GetProcessTimes", 0, Kind::Process, PROCESS_QUERY_LIMITED_INFORMATION, 0, 5),
    right("GetPriorityClass", 0, Kind::Process, PROCESS_QUERY_LIMITED_INFORMATION, 0, 1),
    right("SetPriorityClass", 0, Kind::Process, 0x200, 0, 2), // PROCESS_SET_INFORMATION
    // (`nana2588.cpp`, #2588; a thread's as documented:
    // THREAD_SET_LIMITED_INFORMATION and THREAD_QUERY_LIMITED_INFORMATION.)
    right("GetProcessAffinityMask", 0, Kind::Process, PROCESS_QUERY_LIMITED_INFORMATION, 0, 3),
    right("SetProcessAffinityMask", 0, Kind::Process, 0x200, 0, 2),
    right("SetThreadAffinityMask", 0, Kind::Thread, 0xC00, 0, 2),
    right("IsWow64Process", 0, Kind::Process, PROCESS_QUERY_LIMITED_INFORMATION, 0, 2),
    right("QueryFullProcessImageNameW", 0, Kind::Process, PROCESS_QUERY_LIMITED_INFORMATION, 0, 4),
    right("ReadProcessMemory", 0, Kind::Process, 0x10, 0, 5), // PROCESS_VM_READ
    // PROCESS_VM_WRITE and PROCESS_VM_OPERATION.
    right("WriteProcessMemory", 0, Kind::Process, 0x28, 0, 5),
    right("VirtualQueryEx", 0, Kind::Process, PROCESS_QUERY_LIMITED_INFORMATION, 0, 4),
    right("VirtualProtectEx", 0, Kind::Process, 0x8, 0, 5), // PROCESS_VM_OPERATION
    right("VirtualAllocEx", 0, Kind::Process, 0x8, 0, 5),
    right("TerminateProcess", 0, Kind::Process, THREAD_TERMINATE, 0, 2),
    right("GetThreadTimes", 0, Kind::Thread, THREAD_QUERY_LIMITED_INFORMATION, 0, 5),
    right("GetThreadPriority", 0, Kind::Thread, THREAD_QUERY_LIMITED_INFORMATION, 0x7FFF_FFFF, 1),
    right("SetThreadPriority", 0, Kind::Thread, 0x400, 0, 2), // THREAD_SET_LIMITED_INFORMATION
    right("SuspendThread", 0, Kind::Thread, 0x2, u32::MAX, 1), // THREAD_SUSPEND_RESUME
    right("ResumeThread", 0, Kind::Thread, 0x1000, u32::MAX, 1), // THREAD_RESUME
    right("GetThreadContext", 0, Kind::Thread, 0x8, 0, 2), // THREAD_GET_CONTEXT
    right("SetThreadContext", 0, Kind::Thread, 0x10, 0, 2), // THREAD_SET_CONTEXT
    right("QueueUserAPC", 1, Kind::Thread, 0x10, 0, 3),
    right("TerminateThread", 0, Kind::Thread, THREAD_TERMINATE, 0, 2),
    // The NTDLL forms, refused with STATUS_ACCESS_DENIED, and VirtualFreeEx
    // (#1521, `access1364.c`'s second round). NtWriteVirtualMemory needs
    // PROCESS_VM_WRITE alone, not the pair WriteProcessMemory does.
    nt("NtReadVirtualMemory", 0, Kind::Process, 0x10, 5),
    nt("NtWriteVirtualMemory", 0, Kind::Process, 0x20, 5), // PROCESS_VM_WRITE
    // (MemoryBasicInformation; the mapped file name, class 2, is refused
    // where it is made, and sets its returned length, #1336.)
    right_for("NtQueryVirtualMemory", 0, Kind::Process, PROCESS_QUERY_LIMITED_INFORMATION, 6, 2, &[0]),
    nt("NtAllocateVirtualMemory", 0, Kind::Process, 0x8, 6),
    nt("NtProtectVirtualMemory", 0, Kind::Process, 0x8, 5),
    nt("NtFreeVirtualMemory", 0, Kind::Process, 0x8, 4),
    right("VirtualFreeEx", 0, Kind::Process, 0x8, 0, 4),
    nt("NtTerminateProcess", 0, Kind::Process, THREAD_TERMINATE, 2),
    // (ProcessBasicInformation, ProcessTimes, ProcessWow64Information,
    // ProcessImageFileName.)
    right_for("NtQueryInformationProcess", 0, Kind::Process, PROCESS_QUERY_LIMITED_INFORMATION, 5, 1, &[0, 4, 26, 27]),
    // The source process's handle and the target's each need
    // PROCESS_DUP_HANDLE.
    nt("NtDuplicateObject", 0, Kind::Process, 0x40, 7),
    nt("NtDuplicateObject", 2, Kind::Process, 0x40, 7),
    nt("NtSuspendThread", 0, Kind::Thread, 0x2, 2),
    nt("NtResumeThread", 0, Kind::Thread, 0x1000, 2),
    nt("NtGetContextThread", 0, Kind::Thread, 0x8, 2),
    nt("NtSetContextThread", 0, Kind::Thread, 0x10, 2),
    nt("NtQueueApcThread", 0, Kind::Thread, 0x10, 5),
    nt("NtTerminateThread", 0, Kind::Thread, THREAD_TERMINATE, 2),
    // (NtQueryInformationThread's other classes are refused where they are
    // made, which sets the returned length, `thread_info`; ThreadTimes is
    // not made there.)
    right_for("NtQueryInformationThread", 0, Kind::Thread, THREAD_QUERY_LIMITED_INFORMATION, 5, 1, &[1]),
    // (ThreadPriority, ThreadBasePriority; ThreadHideFromDebugger needs
    // THREAD_SET_INFORMATION.)
    right_for("NtSetInformationThread", 0, Kind::Thread, 0x400, 4, 1, &[2, 3]),
    right_for("NtSetInformationThread", 0, Kind::Thread, 0x20, 4, 1, &[17]),
];

/// Whether KERNEL32's `name` is refused for its process or thread handle
/// (of `args`, as `ApiContext::call` has them) for want of a right
/// (`CALLS`): what it returns then and its number of arguments; its error
/// is ERROR_ACCESS_DENIED. A handle of another kind is left to the call.
pub fn refused_call(ctx: &ApiContext, name: &str, args: &[u64]) -> Option<(u32, usize)> {
    CALLS.iter().filter(|call| call.name == name).find_map(|call| {
        let handle = crate::win32::no_handle::narrow(args.get(call.handle).copied().unwrap_or(0))?;
        // (The pseudo handles have every right.)
        if handle >= 0xFFFF_FFFE || kind_of(ctx, handle) != Some(call.kind) {
            return None;
        }
        if let Some((at, classes)) = call.classes {
            if !classes.contains(&(args.get(at).copied().unwrap_or(0) as u32)) {
                return None;
            }
        }
        (of(ctx, handle) & call.rights != call.rights).then_some((call.refused, call.args))
    })
}

/// A file handle's rights (#1400).
pub const FILE_READ_DATA: u32 = 0x1;
pub const FILE_WRITE_DATA: u32 = 0x2;
pub const FILE_APPEND_DATA: u32 = 0x4;
const FILE_READ_ATTRIBUTES: u32 = 0x80;
/// Every right of a file (FILE_ALL_ACCESS).
pub const FILE_ALL_ACCESS: u32 = 0x001F_01FF;
/// What the generic rights are on a file (FILE_GENERIC_READ,
/// FILE_GENERIC_WRITE, FILE_GENERIC_EXECUTE: `winnt.h`; `faccess1400.c`
/// measured the three).
const FILE_GENERIC_READ: u32 = 0x0012_0089;
const FILE_GENERIC_WRITE: u32 = 0x0012_0116;
const FILE_GENERIC_EXECUTE: u32 = 0x0012_00A0;

/// The rights `desired` names on a file: the generic ones mapped.
fn file_mapped(desired: u32) -> u32 {
    let mut granted = desired & FILE_ALL_ACCESS;
    for (bit, rights) in [(GENERIC_READ, FILE_GENERIC_READ), (GENERIC_WRITE, FILE_GENERIC_WRITE), (GENERIC_EXECUTE, FILE_GENERIC_EXECUTE), (GENERIC_ALL, FILE_ALL_ACCESS)] {
        if desired & bit != 0 {
            granted |= rights;
        }
    }
    granted
}

/// CreateFile's grant for `desired` (`faccess1400.c`): the rights asked
/// for, generic ones mapped, with SYNCHRONIZE and FILE_READ_ATTRIBUTES,
/// FILE_FLAG_OVERLAPPED or not (0 gives 0x100080); MAXIMUM_ALLOWED every
/// right (OTW checks no file's security here).
pub fn on_open_file(desired: u32) -> u32 {
    if desired & MAXIMUM_ALLOWED != 0 {
        return FILE_ALL_ACCESS;
    }
    file_mapped(desired) | SYNCHRONIZE | FILE_READ_ATTRIBUTES
}

/// DuplicateHandle's grant for a copy of a file handle granted `source`
/// (`faccess1400.c`, `xproc1380.c`): the source's for
/// DUPLICATE_SAME_ACCESS, else what was asked, generic rights mapped,
/// nothing for 0 and MAXIMUM_ALLOWED; asking for a right the source has
/// not fails with ERROR_ACCESS_DENIED, even one the file was opened with
/// (a FILE_GENERIC_READ copy of a handle opened to read and write cannot
/// be copied with FILE_WRITE_DATA), unlike the other kinds' copies.
pub fn on_duplicate_file(source: u32, desired: u32, options: u32) -> Result<u32, u32> {
    if options & DUPLICATE_SAME_ACCESS != 0 {
        return Ok(source);
    }
    let asked = file_mapped(desired & !MAXIMUM_ALLOWED);
    if asked & !source != 0 {
        return Err(5); // ERROR_ACCESS_DENIED
    }
    Ok(asked)
}

/// The access of this process's file handle `handle`, if it was given
/// one: kept here, or in `kobj` for a file another process gave it. None:
/// every right (a handle OTW made with no mask, as before #1400).
pub fn file_of(ctx: &ApiContext, handle: u32) -> Option<u32> {
    let me = {
        let shared = ctx.shared.borrow();
        if let Some(&access) = shared.file_access.get(&handle) {
            return Some(access);
        }
        if handle < crate::win32::kobj::FIRST_HANDLE || !crate::win32::kobj::any_file_access() {
            return None;
        }
        shared.pid
    };
    crate::win32::kobj::with(|k| k.file_access(me, handle))
}

/// Keep `access` (None: every right) as this process's file handle
/// `handle`'s.
pub fn set_file(ctx: &ApiContext, handle: u32, access: Option<u32>) {
    {
        let mut shared = ctx.shared.borrow_mut();
        match access {
            Some(access) => shared.file_access.insert(handle, access),
            None => shared.file_access.remove(&handle),
        };
    }
    // (CreateFile's file is another process's to duplicate out from now
    // on, #1429.)
    crate::win32::ipc::export(ctx, handle);
}

/// Whether this process's file handle `handle` was granted none of
/// `rights` (a handle given no access has them all, as before #1400).
pub fn file_denies(ctx: &ApiContext, handle: u32, rights: u32) -> bool {
    file_of(ctx, handle).is_some_and(|granted| granted & rights == 0)
}
