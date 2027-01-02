//! What Firefox's (Chromium's) sandbox asks of Windows to confine a
//! content process, enforced: job objects with process limits, kill on
//! close and UI restrictions (`job`), window stations and desktops that
//! keep a process's windows apart (`desktop`), and process mitigations
//! (`mitigation`).
//!
//! The state other processes must see (what a process may do, which
//! desktop it is on) is kept here, by process id, behind a lock; the
//! jobs themselves are kernel objects (`kobj`). Each process keeps a copy
//! of what applies to it ([`Policy`]), refreshed when anything changes
//! (a generation count), so that the check made on every call of a
//! program ([`call`]) costs two atomic loads while nothing is confined.
//!
//! Lock order: the kernel objects' lock (`kobj::with`) may be held when
//! this lock is taken, never the other way round.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::{
    collections::HashMap,
    sync::{
        atomic::{AtomicBool, AtomicU64, Ordering},
        Mutex, MutexGuard, OnceLock,
    },
};

use crate::win32::{kobj, ApiContext, ApiOutcome, GuestMemory, GuestMemoryAt};

pub mod desktop;
mod desktop_enum;
pub mod desktop_handles;
pub mod job;
pub mod mitigation;
pub mod shellwindow;
#[cfg(test)]
mod job_group_tests;
#[cfg(test)]
mod shellwindow_tests;
#[cfg(test)]
mod tests;

pub const ERROR_FILE_NOT_FOUND: u32 = 2;
pub const ERROR_ACCESS_DENIED: u32 = 5;
pub const ERROR_INVALID_HANDLE: u32 = 6;
pub const ERROR_BAD_LENGTH: u32 = 24;
pub const ERROR_INVALID_PARAMETER: u32 = 87;
pub const ERROR_INSUFFICIENT_BUFFER: u32 = 122;
pub const ERROR_BUSY: u32 = 170;
pub const ERROR_ALREADY_EXISTS: u32 = 183;
pub const ERROR_MORE_DATA: u32 = 234;
pub const ERROR_NOACCESS: u32 = 998;
pub const ERROR_INVALID_WINDOW_HANDLE: u32 = 1400;
pub const ERROR_DYNAMIC_CODE_BLOCKED: u32 = 1655;
pub const ERROR_NOT_ENOUGH_QUOTA: u32 = 1816;

/// What `CreateProcess` asks of the new process's confinement: from its
/// extended STARTUPINFO's attribute list and its `lpDesktop`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Launch {
    /// PROC_THREAD_ATTRIBUTE_JOB_LIST: the parent's handles to the jobs
    /// the child starts in.
    pub jobs: Vec<u32>,
    /// PROC_THREAD_ATTRIBUTE_MITIGATION_POLICY: the
    /// PROCESS_CREATION_MITIGATION_POLICY(2)_* words.
    pub mitigations: [u64; 2],
    /// PROC_THREAD_ATTRIBUTE_CHILD_PROCESS_POLICY.
    pub child_policy: u32,
    /// STARTUPINFO's lpDesktop ("WinSta\\Desktop" or "Desktop").
    pub desktop: Option<String>,
    /// PROC_THREAD_ATTRIBUTE_SECURITY_CAPABILITIES: the AppContainer the
    /// process runs in (with PROC_THREAD_ATTRIBUTE_ALL_APPLICATION_PACKAGES_POLICY
    /// opting out, a less privileged one).
    pub app_container: Option<crate::win32::security::token::AppContainer>,
    /// PROC_THREAD_ATTRIBUTE_ALL_APPLICATION_PACKAGES_POLICY.
    pub all_app_packages_policy: u32,
}

pub const PROC_THREAD_ATTRIBUTE_MITIGATION_POLICY: u64 = 0x2_0007;
pub const PROC_THREAD_ATTRIBUTE_JOB_LIST: u64 = 0x2_000D;
pub const PROC_THREAD_ATTRIBUTE_CHILD_PROCESS_POLICY: u64 = 0x2_000E;
pub const PROC_THREAD_ATTRIBUTE_SECURITY_CAPABILITIES: u64 = 0x2_0009;
pub const PROC_THREAD_ATTRIBUTE_ALL_APPLICATION_PACKAGES_POLICY: u64 = 0x2_000F;

/// Take in one entry of a CreateProcess attribute list: `value` points to
/// `size` bytes. Attributes that are not about confinement are left.
/// `value` and the pointers it holds are whole: a 64-bit program's may be
/// above 4 GiB (Chromium's heap, #1998).
pub fn attribute(memory: &mut dyn GuestMemory, attribute: u64, value: u64, size: u32, launch: &mut Launch) {
    match attribute {
        PROC_THREAD_ATTRIBUTE_JOB_LIST => {
            let width = memory.ptr_size();
            launch.jobs = (0..size / width).filter_map(|i| memory.read_ptr_at(value + u64::from(i * width)).map(|h| h as u32)).collect();
        }
        PROC_THREAD_ATTRIBUTE_MITIGATION_POLICY => {
            // A DWORD64, or two (Windows 10's second word); a third is
            // not used yet.
            for (index, word) in launch.mitigations.iter_mut().enumerate() {
                if size >= 8 * (index as u32 + 1) {
                    *word = memory.read_u64_at(value + 8 * index as u64).unwrap_or(0);
                }
            }
        }
        PROC_THREAD_ATTRIBUTE_CHILD_PROCESS_POLICY if size >= 4 => {
            launch.child_policy = memory.read_u32_at(value).unwrap_or(0);
        }
        // SECURITY_CAPABILITIES: the package's SID, its capabilities
        // (SID_AND_ATTRIBUTES), their count.
        PROC_THREAD_ATTRIBUTE_SECURITY_CAPABILITIES => {
            let width = u64::from(memory.ptr_size());
            let read_sid = |memory: &mut dyn GuestMemory, at: u64| {
                let head = memory.read_bytes_at(at, 2)?;
                crate::win32::security::Sid::from_bytes(&memory.read_bytes_at(at, 8 + 4 * usize::from(head[1].min(15)))?)
            };
            let Some(package) = memory.read_ptr_at(value).and_then(|at| read_sid(memory, at)) else {
                return;
            };
            let list = memory.read_ptr_at(value + width).unwrap_or(0);
            let count = memory.read_u32_at(value + 2 * width).unwrap_or(0).min(64);
            let capabilities = (0..u64::from(count)).filter_map(|i| memory.read_ptr_at(list + i * 2 * width).and_then(|at| read_sid(memory, at))).collect();
            let lpac = launch.all_app_packages_policy & 1 != 0;
            launch.app_container = Some(crate::win32::security::token::AppContainer { package, capabilities, lpac });
        }
        PROC_THREAD_ATTRIBUTE_ALL_APPLICATION_PACKAGES_POLICY if size >= 4 => {
            launch.all_app_packages_policy = memory.read_u32_at(value).unwrap_or(0);
            if let Some(app_container) = &mut launch.app_container {
                app_container.lpac = launch.all_app_packages_policy & 1 != 0;
            }
        }
        _ => {}
    }
}

/// What a process may do, as the checks on its calls need it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Policy {
    /// The UI restrictions of the jobs it is in (JOB_OBJECT_UILIMIT_*).
    pub ui: u32,
    /// The mitigations it has that are enforced (`mitigation::ENFORCE_*`).
    pub enforced: u32,
}

impl Policy {
    pub fn is_empty(&self) -> bool {
        self.ui == 0 && self.enforced == 0
    }
}

/// A process's copy of its [`Policy`] (in its `SharedState`).
#[derive(Clone, Copy, Debug, Default)]
pub struct Local {
    generation: u64,
    policy: Policy,
}

/// Whether anything was ever confined (until then nothing is checked).
static ACTIVE: AtomicBool = AtomicBool::new(false);
/// Bumped whenever what applies to some process changes.
static GENERATION: AtomicU64 = AtomicU64::new(1);

/// Something that applies to a process changed: every process looks
/// again at its next call.
pub(crate) fn changed() {
    ACTIVE.store(true, Ordering::SeqCst);
    GENERATION.fetch_add(1, Ordering::SeqCst);
}

/// A process: what it was started with or asked for since.
#[derive(Clone, Debug, Default)]
pub(crate) struct Entry {
    pub mitigations: mitigation::Policies,
    /// Its desktop (None: the default one, WinSta0\Default).
    pub desktop: Option<u32>,
    /// Its window station (SetProcessWindowStation; None: its desktop's).
    pub station: Option<u32>,
    /// Threads put on another desktop (SetThreadDesktop).
    pub thread_desktops: HashMap<u32, u32>,
}

/// What a parent's CreateProcess call has ready for the child it is
/// about to make (taken when the child's id is given out, [`born`]).
#[derive(Clone, Debug, Default)]
pub(crate) struct Staged {
    jobs: Vec<u64>,
    breakaway: bool,
    mitigations: mitigation::Policies,
    desktop: Option<u32>,
}

#[derive(Default)]
pub(crate) struct Registry {
    pub processes: HashMap<u32, Entry>,
    pub objects: desktop::Objects,
    staged: HashMap<u32, Staged>,
}

impl Registry {
    pub fn entry(&mut self, pid: u32) -> &mut Entry {
        self.processes.entry(pid).or_default()
    }
}

fn registry() -> MutexGuard<'static, Registry> {
    static REGISTRY: OnceLock<Mutex<Registry>> = OnceLock::new();
    REGISTRY.get_or_init(|| Mutex::new(Registry::default())).lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Work on the shared state (never while calling into `kobj`).
pub(crate) fn with<R>(f: impl FnOnce(&mut Registry) -> R) -> R {
    f(&mut registry())
}

fn pid(ctx: &ApiContext) -> u32 {
    ctx.shared.borrow().pid
}

fn set_error(ctx: &ApiContext, code: u32) {
    ctx.shared.borrow_mut().last_error = code;
}

/// What applies to process `pid`, looked up now.
pub fn policy_of(pid: u32) -> Policy {
    let ui = kobj::with(|k| job::ui_restrictions(k, pid));
    let enforced = with(|r| r.processes.get(&pid).map_or(0, |e| e.mitigations.enforced()));
    Policy { ui, enforced }
}

/// What applies to this process (its copy, refreshed when stale).
pub fn policy(ctx: &ApiContext) -> Policy {
    let generation = GENERATION.load(Ordering::SeqCst);
    {
        let shared = ctx.shared.borrow();
        if shared.sandbox.generation == generation {
            return shared.sandbox.policy;
        }
    }
    let policy = policy_of(pid(ctx));
    ctx.shared.borrow_mut().sandbox = Local { generation, policy };
    policy
}

pub fn arg_count(name: &str) -> Option<usize> {
    job::arg_count(name).or_else(|| desktop::arg_count(name)).or_else(|| shellwindow::arg_count(name)).or_else(|| mitigation::arg_count(name))
}

/// Whether [`call`] may have something to do with a call of `name`
/// (a cheap look for 32-bit calls, whose arguments it takes widened).
pub fn wants(name: &str) -> bool {
    ACTIVE.load(Ordering::Relaxed) || arg_count(name).is_some()
}

/// A call of a program: refused when what confines its process forbids
/// it, else answered here when it is one of these functions (None: it
/// goes on as before). `dll` is the module it was made to.
pub fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, dll: &str, name: &str, args: &[u64]) -> Option<ApiOutcome> {
    if ACTIVE.load(Ordering::Relaxed) {
        if let Some(outcome) = gate(ctx, memory, dll, name, args) {
            return Some(outcome);
        }
    }
    arg_count(name)?;
    job::call(ctx, memory, name, args).or_else(|| desktop::call(ctx, memory, name, args)).or_else(|| shellwindow::call(ctx, memory, name, args)).or_else(|| mitigation::call(ctx, memory, name, args))
}

/// A refused call: `value`, with the error for GetLastError.
fn refuse(ctx: &ApiContext, error: u32, value: u64, count: usize) -> Option<ApiOutcome> {
    if error != 0 {
        set_error(ctx, error);
    }
    Some(ApiOutcome::wide(value, count))
}

fn gate(ctx: &ApiContext, memory: &mut dyn GuestMemory, dll: &str, name: &str, args: &[u64]) -> Option<ApiOutcome> {
    let policy = policy(ctx);
    if policy.enforced != 0 {
        if let Some(outcome) = mitigation::gate(ctx, memory, policy, dll, name, args) {
            return Some(outcome);
        }
    }
    if policy.ui != 0 {
        if let Some(outcome) = job::gate(ctx, memory, policy.ui, name, args) {
            return Some(outcome);
        }
    }
    if policy.ui & job::UILIMIT_HANDLES != 0 || desktop::any_alternate() {
        return window_gate(ctx, name, args);
    }
    None
}

/// Functions that take a window first: a window this process may not use
/// (another job's, with JOB_OBJECT_UILIMIT_HANDLES, or one on another
/// desktop) is no window to it.
fn window_gate(ctx: &ApiContext, name: &str, args: &[u64]) -> Option<ApiOutcome> {
    if !takes_window(name) {
        return None;
    }
    let hwnd = args.first().copied().unwrap_or(0) as u32;
    if hwnd == 0 || hwnd == crate::win32::xmsg::BROADCAST || ctx.shared.borrow().gui.window(hwnd).is_some() {
        return None;
    }
    let me = pid(ctx);
    let owner = kobj::window_process(hwnd).filter(|&owner| owner != me)?;
    if may_reach(me, owner) {
        return None;
    }
    refuse(ctx, ERROR_INVALID_WINDOW_HANDLE, 0, args.len())
}

/// Whether process `me` may use the windows of process `other`: both on
/// the same desktop, and, when `me` is in a job that restricts USER
/// handles, `other` in that job too. (A broadcast reaches only those.)
pub fn may_reach(me: u32, other: u32) -> bool {
    if me == other || !ACTIVE.load(Ordering::Relaxed) {
        return true;
    }
    if desktop::desktop_of(me) != desktop::desktop_of(other) {
        return false;
    }
    kobj::with(|k| job::shares_handles(k, me, other))
}

fn takes_window(name: &str) -> bool {
    matches!(
        name,
        "SendMessageA" | "SendMessageW" | "SendMessageTimeoutA" | "SendMessageTimeoutW" | "SendNotifyMessageA"
            | "SendNotifyMessageW" | "SendMessageCallbackA" | "SendMessageCallbackW" | "PostMessageA" | "PostMessageW"
            | "GetWindowThreadProcessId" | "IsWindow" | "IsWindowVisible" | "IsWindowEnabled" | "GetWindowTextA"
            | "GetWindowTextW" | "GetWindowTextLengthA" | "GetWindowTextLengthW" | "InternalGetWindowText"
            | "SetWindowTextA" | "SetWindowTextW" | "GetClassNameA" | "GetClassNameW" | "RealGetWindowClassA"
            | "RealGetWindowClassW" | "GetWindowLongA" | "GetWindowLongW" | "GetWindowLongPtrA" | "GetWindowLongPtrW"
            | "SetWindowLongA" | "SetWindowLongW" | "SetWindowLongPtrA" | "SetWindowLongPtrW" | "GetClassLongA"
            | "GetClassLongW" | "GetClassLongPtrA" | "GetClassLongPtrW" | "ShowWindow" | "ShowWindowAsync"
            | "SetForegroundWindow" | "BringWindowToTop" | "SetActiveWindow" | "SetFocus" | "GetWindowRect"
            | "GetClientRect" | "MoveWindow" | "SetWindowPos" | "DestroyWindow" | "EnableWindow" | "GetParent"
            | "SetParent" | "GetWindow" | "GetAncestor" | "GetPropA" | "GetPropW" | "SetPropA" | "SetPropW"
            | "RemovePropA" | "RemovePropW" | "InvalidateRect" | "RedrawWindow" | "UpdateWindow" | "IsIconic"
            | "IsZoomed" | "FlashWindow" | "CloseWindow" | "OpenIcon" | "GetWindowPlacement" | "SetWindowPlacement"
            | "GetDlgItem" | "SendDlgItemMessageA" | "SendDlgItemMessageW" | "GetWindowInfo" | "IsHungAppWindow"
            | "EndTask" | "GetWindowDC" | "GetDC" | "GetDCEx" | "PrintWindow" | "EnumChildWindows"
            | "ShowOwnedPopups" | "SwitchToThisWindow"
    )
}

/// CreateProcess (or ShellExecute) is about to start a program for this
/// process with `launch`: refused when this process may not have more
/// (PROC_THREAD_ATTRIBUTE_CHILD_PROCESS_POLICY, a job's active process
/// limit), when a job it names may not take another process, or when
/// the desktop it names does not exist. Else what the child gets is made
/// ready for it ([`born`]).
pub fn launching(ctx: &ApiContext, launch: &Launch, creation_flags: u32) -> Result<(), u32> {
    let me = pid(ctx);
    if ACTIVE.load(Ordering::Relaxed) && policy(ctx).enforced & mitigation::ENFORCE_NO_CHILD != 0 {
        return Err(ERROR_ACCESS_DENIED);
    }
    let breakaway = creation_flags & job::CREATE_BREAKAWAY_FROM_JOB != 0;
    let jobs = kobj::with(|k| job::jobs_for_child(k, me, &launch.jobs, breakaway))?;
    let desktop = match launch.desktop.as_deref().filter(|name| !name.is_empty()) {
        Some(name) => Some(with(|r| desktop::find(r, me, name)).ok_or(ERROR_FILE_NOT_FOUND)?),
        None => None,
    };
    let mitigations = mitigation::Policies::at_creation(launch.mitigations, launch.child_policy);
    let confined = !mitigations.is_empty() || desktop.is_some_and(|d| d != desktop::DEFAULT_DESKTOP);
    if confined {
        changed();
    }
    with(|r| {
        r.staged.insert(me, Staged { jobs, breakaway, mitigations, desktop });
    });
    Ok(())
}

/// The start [`launching`] prepared is over (whether or not a child was
/// made).
pub fn launched(ctx: &ApiContext) {
    let me = pid(ctx);
    with(|r| r.staged.remove(&me));
}

/// Process `pid` was just made by `parent` (under the kernel objects'
/// lock): it joins the jobs it is to be in (its parent's, unless it broke
/// away, and the ones CreateProcess named), and gets its desktop (its
/// parent's, unless CreateProcess named another) and mitigations.
pub(crate) fn born(k: &mut kobj::Kernel, parent: u32, pid: u32) {
    let staged = with(|r| r.staged.remove(&parent));
    let (jobs, breakaway) = match &staged {
        Some(staged) => (staged.jobs.clone(), staged.breakaway),
        None => (Vec::new(), false),
    };
    let mut all = job::inherited(k, parent, breakaway);
    for job in jobs {
        if !all.contains(&job) {
            all.push(job);
        }
    }
    let ui = all.iter().filter_map(|job| k.jobs.get(job)).any(|job| job.limits.ui != 0);
    for job in all {
        k.join(job, pid);
    }
    let confined = with(|r| {
        let inherited = r.processes.get(&parent).and_then(|e| e.desktop);
        let desktop = staged.as_ref().and_then(|s| s.desktop).or(inherited);
        let mitigations = staged.map(|s| s.mitigations).unwrap_or_default();
        if desktop.is_none() && mitigations.is_empty() {
            return false;
        }
        let entry = r.entry(pid);
        entry.desktop = desktop.filter(|&d| d != desktop::DEFAULT_DESKTOP);
        entry.mitigations = mitigations;
        if entry.desktop.is_some() {
            desktop::mark_alternate();
        }
        true
    });
    if confined || ui {
        changed();
    }
}

/// Process `pid` ended: what it had here goes.
pub(crate) fn process_ended(pid: u32) {
    if !ACTIVE.load(Ordering::Relaxed) {
        return;
    }
    with(|r| {
        r.staged.remove(&pid);
        r.objects.process_ended(pid);
    });
}
