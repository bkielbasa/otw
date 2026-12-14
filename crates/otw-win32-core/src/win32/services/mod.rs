//! The service control manager: services kept where Windows keeps them,
//! in `HKEY_LOCAL_MACHINE\SYSTEM\CurrentControlSet\Services\<name>`
//! (`Type`, `Start`, `ErrorControl`, `ImagePath`, `DisplayName`,
//! `ObjectName`, `Description`, `DependOnService`, and the service's
//! security descriptor in `Security\Security`), and the processes that run
//! them.
//!
//! What runs is kept here, for every process to see: each service's
//! status (what its process last told `SetServiceStatus`), the process,
//! the controls waiting for it, and the handles programs have open.
//!
//! How a service runs (Windows' `services.exe`, the way OTW does it):
//! `StartService` starts the service's program as a process of its own,
//! outside any user's session: no parent (it is not the caller's child,
//! is in none of its jobs and keeps running when the caller ends), no
//! console, hidden, as LocalSystem. Its program calls
//! `StartServiceCtrlDispatcher`, which connects it here: the dispatcher
//! starts `ServiceMain` on a thread of its own, then waits for controls
//! (`ControlService`) and calls the service's handler with each, on its
//! own thread, as Windows' dispatcher does, until every service of the
//! process has stopped. `StartService` returns once the dispatcher has
//! connected (or fails: 1053 after 30 s, 1067 if the process ended first).
//! The same holds on bare metal (a kernel task) and headless (a host
//! thread): both start it through the caller's launcher.
//!
//! At boot, `services.exe` (built in, `boot`) starts every service marked
//! to start automatically, in dependency order, delayed ones last; when
//! OTW shuts down, running services that accept it get
//! SERVICE_CONTROL_SHUTDOWN (`shutdown_begin`).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::{
    collections::{HashMap, VecDeque},
    sync::{Mutex, MutexGuard, OnceLock},
};

use crate::win32::security::{descriptor, Sid, Token};

pub mod api;
pub mod boot;
pub mod sc;

/// Where services are kept.
pub const SERVICES: &str = "HKEY_LOCAL_MACHINE\\SYSTEM\\CurrentControlSet\\Services";

// Service types.
pub const SERVICE_KERNEL_DRIVER: u32 = 0x1;
pub const SERVICE_FILE_SYSTEM_DRIVER: u32 = 0x2;
pub const SERVICE_WIN32_OWN_PROCESS: u32 = 0x10;
pub const SERVICE_WIN32_SHARE_PROCESS: u32 = 0x20;
pub const SERVICE_INTERACTIVE_PROCESS: u32 = 0x100;
// Start types.
pub const SERVICE_BOOT_START: u32 = 0;
pub const SERVICE_SYSTEM_START: u32 = 1;
pub const SERVICE_AUTO_START: u32 = 2;
pub const SERVICE_DEMAND_START: u32 = 3;
pub const SERVICE_DISABLED: u32 = 4;
/// ChangeServiceConfig: keep this.
pub const SERVICE_NO_CHANGE: u32 = 0xFFFF_FFFF;
// States.
pub const SERVICE_STOPPED: u32 = 1;
pub const SERVICE_START_PENDING: u32 = 2;
pub const SERVICE_STOP_PENDING: u32 = 3;
pub const SERVICE_RUNNING: u32 = 4;
pub const SERVICE_CONTINUE_PENDING: u32 = 5;
pub const SERVICE_PAUSE_PENDING: u32 = 6;
pub const SERVICE_PAUSED: u32 = 7;
// Controls.
pub const SERVICE_CONTROL_STOP: u32 = 1;
pub const SERVICE_CONTROL_PAUSE: u32 = 2;
pub const SERVICE_CONTROL_CONTINUE: u32 = 3;
pub const SERVICE_CONTROL_INTERROGATE: u32 = 4;
pub const SERVICE_CONTROL_SHUTDOWN: u32 = 5;
// Controls a service accepts.
pub const SERVICE_ACCEPT_STOP: u32 = 0x1;
pub const SERVICE_ACCEPT_PAUSE_CONTINUE: u32 = 0x2;
pub const SERVICE_ACCEPT_SHUTDOWN: u32 = 0x4;

// Access to the manager.
pub const SC_MANAGER_CONNECT: u32 = 0x1;
pub const SC_MANAGER_CREATE_SERVICE: u32 = 0x2;
pub const SC_MANAGER_ENUMERATE_SERVICE: u32 = 0x4;
pub const SC_MANAGER_LOCK: u32 = 0x8;
pub const SC_MANAGER_QUERY_LOCK_STATUS: u32 = 0x10;
pub const SC_MANAGER_ALL_ACCESS: u32 = 0xF003F;
// Access to a service.
pub const SERVICE_QUERY_CONFIG: u32 = 0x1;
pub const SERVICE_CHANGE_CONFIG: u32 = 0x2;
pub const SERVICE_QUERY_STATUS: u32 = 0x4;
pub const SERVICE_ENUMERATE_DEPENDENTS: u32 = 0x8;
pub const SERVICE_START: u32 = 0x10;
pub const SERVICE_STOP: u32 = 0x20;
pub const SERVICE_PAUSE_CONTINUE: u32 = 0x40;
pub const SERVICE_INTERROGATE: u32 = 0x80;
pub const SERVICE_USER_DEFINED_CONTROL: u32 = 0x100;
pub const SERVICE_ALL_ACCESS: u32 = 0xF01FF;
pub const DELETE: u32 = 0x10000;
pub const READ_CONTROL: u32 = 0x20000;
pub const WRITE_DAC: u32 = 0x40000;
pub const WRITE_OWNER: u32 = 0x80000;
const MAXIMUM_ALLOWED: u32 = 0x0200_0000;
const GENERIC_ALL: u32 = 0x1000_0000;
const GENERIC_EXECUTE: u32 = 0x2000_0000;
const GENERIC_WRITE: u32 = 0x4000_0000;
const GENERIC_READ: u32 = 0x8000_0000;

// Errors.
pub const ERROR_ACCESS_DENIED: u32 = 5;
pub const ERROR_INVALID_HANDLE: u32 = 6;
pub const ERROR_INVALID_PARAMETER: u32 = 87;
pub const ERROR_INSUFFICIENT_BUFFER: u32 = 122;
pub const ERROR_INVALID_NAME: u32 = 123;
pub const ERROR_INVALID_LEVEL: u32 = 124;
pub const ERROR_INVALID_SERVICE_CONTROL: u32 = 1052;
pub const ERROR_SERVICE_REQUEST_TIMEOUT: u32 = 1053;
pub const ERROR_SERVICE_ALREADY_RUNNING: u32 = 1056;
pub const ERROR_SERVICE_DISABLED: u32 = 1058;
pub const ERROR_SERVICE_DOES_NOT_EXIST: u32 = 1060;
pub const ERROR_SERVICE_CANNOT_ACCEPT_CTRL: u32 = 1061;
pub const ERROR_SERVICE_NOT_ACTIVE: u32 = 1062;
pub const ERROR_FAILED_SERVICE_CONTROLLER_CONNECT: u32 = 1063;
pub const ERROR_PROCESS_ABORTED: u32 = 1067;
pub const ERROR_SERVICE_MARKED_FOR_DELETE: u32 = 1072;
pub const ERROR_SERVICE_EXISTS: u32 = 1073;
pub const ERROR_DUPLICATE_SERVICE_NAME: u32 = 1078;
pub const ERROR_SERVICE_NOT_IN_EXE: u32 = 1083;
pub const ERROR_CIRCULAR_DEPENDENCY: u32 = 1059;
pub const ERROR_SERVICE_DEPENDENCY_FAIL: u32 = 1068;
pub const ERROR_SERVICE_DEPENDENCY_DELETED: u32 = 1075;

/// How long StartService and ControlService wait for a service (as
/// Windows' 30 s).
pub const WAIT_MS: u64 = 30_000;

/// A service's configuration (QUERY_SERVICE_CONFIG and its description).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Config {
    /// Its key's name (the service name).
    pub name: String,
    pub service_type: u32,
    pub start: u32,
    pub error_control: u32,
    /// The command line that starts it.
    pub image_path: String,
    pub group: String,
    /// What it depends on: services by name, and load-order groups as
    /// `+Group` (SC_GROUP_IDENTIFIER), as QueryServiceConfig gives them;
    /// kept in `DependOnService` and `DependOnGroup`.
    pub dependencies: Vec<String>,
    /// The account it runs as (`LocalSystem`).
    pub account: String,
    pub display_name: String,
    pub description: String,
    /// An automatic service started after the others
    /// (SERVICE_CONFIG_DELAYED_AUTO_START_INFO; `DelayedAutostart`).
    pub delayed: bool,
}

/// A service's status (SERVICE_STATUS_PROCESS).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Status {
    pub service_type: u32,
    pub state: u32,
    pub controls_accepted: u32,
    pub win32_exit_code: u32,
    pub specific_exit_code: u32,
    pub checkpoint: u32,
    pub wait_hint: u32,
    pub pid: u32,
}

impl Status {
    fn stopped(service_type: u32) -> Self {
        Self { service_type, state: SERVICE_STOPPED, win32_exit_code: 1077, ..Self::default() } // ERROR_SERVICE_NEVER_STARTED
    }

    /// The SERVICE_STATUS fields (seven DWORDs).
    pub fn words(&self) -> [u32; 7] {
        [self.service_type, self.state, self.controls_accepted, self.win32_exit_code, self.specific_exit_code, self.checkpoint, self.wait_hint]
    }
}

/// The handler a service registered (RegisterServiceCtrlHandler(Ex)).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Handler {
    pub function: u32,
    pub context: u64,
    /// A HandlerEx (four arguments, returns a DWORD).
    pub ex: bool,
}

/// What runs of a service.
#[derive(Clone, Debug, Default)]
struct Runtime {
    status: Status,
    /// Its process has called StartServiceCtrlDispatcher.
    connected: bool,
    /// Who started it, and with what arguments (its name first).
    starter: Option<(u32, u32)>,
    /// When StartService began starting it.
    began: Option<std::time::Instant>,
    args: Vec<String>,
    handler: Option<Handler>,
    status_handle: u32,
    /// Controls waiting for the dispatcher, numbered.
    controls: VecDeque<(u64, u32)>,
    sent: u64,
    /// The last control its handler has returned from.
    handled: u64,
}

/// What a handle is open to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Target {
    Manager,
    Service(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Open {
    pub target: Target,
    pub access: u32,
}

#[derive(Default)]
struct Scm {
    runtime: HashMap<String, Runtime>,
    handles: HashMap<(u32, u32), Open>,
    next_status_handle: u32,
}

fn scm() -> MutexGuard<'static, Scm> {
    static SCM: OnceLock<Mutex<Scm>> = OnceLock::new();
    SCM.get_or_init(|| Mutex::new(Scm::default())).lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn id(name: &str) -> String {
    name.to_ascii_lowercase()
}

fn key(name: &str) -> String {
    format!("{SERVICES}\\{name}")
}

// ── The registry ──

fn dword(path: &str, value: &str) -> Option<u32> {
    let (_, data) = crate::win32::registry::query(path, value)?;
    Some(u32::from_le_bytes(data.get(..4)?.try_into().ok()?))
}

fn string(path: &str, value: &str) -> String {
    crate::win32::registry::query(path, value).map(|(_, data)| crate::win32::unicode::ansi_to_string(&data)).unwrap_or_default()
}

fn set_dword(path: &str, value: &str, data: u32) {
    crate::win32::registry::set(path, value, 4, &data.to_le_bytes());
}

fn set_text(path: &str, value: &str, kind: u32, text: &str) {
    crate::win32::registry::set(path, value, kind, &crate::win32::unicode::string_to_ansi(text));
}

/// The service's name as its key has it, if there is such a service.
pub fn find(name: &str) -> Option<String> {
    if name.is_empty() || name.contains('\\') || name.contains('/') {
        return None;
    }
    crate::win32::registry::subkeys(SERVICES).into_iter().find(|k| k.eq_ignore_ascii_case(name)).filter(|k| crate::win32::registry::query(&key(k), "Type").is_some())
}

/// The names of all services.
pub fn names() -> Vec<String> {
    crate::win32::registry::subkeys(SERVICES).into_iter().filter(|k| crate::win32::registry::query(&key(k), "Type").is_some()).collect()
}

/// A service's name from its display name (GetServiceKeyName).
pub fn key_name(display: &str) -> Option<String> {
    names().into_iter().find(|n| string(&key(n), "DisplayName").eq_ignore_ascii_case(display))
}

/// A service's configuration.
pub fn config(name: &str) -> Option<Config> {
    let name = find(name)?;
    let path = key(&name);
    let list = |value: &str| -> Vec<String> {
        crate::win32::registry::query(&path, value)
            .map(|(_, data)| data.split(|&b| b == 0).filter(|s| !s.is_empty()).map(crate::win32::unicode::ansi_to_string).collect())
            .unwrap_or_default()
    };
    let mut dependencies = list("DependOnService");
    dependencies.extend(list("DependOnGroup").into_iter().map(|group| format!("+{group}")));
    Some(Config {
        service_type: dword(&path, "Type").unwrap_or(SERVICE_WIN32_OWN_PROCESS),
        start: dword(&path, "Start").unwrap_or(SERVICE_DEMAND_START),
        error_control: dword(&path, "ErrorControl").unwrap_or(1),
        image_path: string(&path, "ImagePath"),
        group: string(&path, "Group"),
        dependencies,
        account: string(&path, "ObjectName"),
        display_name: string(&path, "DisplayName"),
        description: string(&path, "Description"),
        delayed: dword(&path, "DelayedAutostart").is_some_and(|d| d != 0),
        name,
    })
}

fn write_config(config: &Config) {
    let path = key(&config.name);
    set_dword(&path, "Type", config.service_type);
    set_dword(&path, "Start", config.start);
    set_dword(&path, "ErrorControl", config.error_control);
    set_text(&path, "ImagePath", 2, &config.image_path); // REG_EXPAND_SZ
    set_text(&path, "DisplayName", 1, &config.display_name);
    set_text(&path, "ObjectName", 1, &config.account);
    if config.group.is_empty() {
        crate::win32::registry::delete_value(&path, "Group");
    } else {
        set_text(&path, "Group", 1, &config.group);
    }
    // Services in DependOnService, `+Group`s in DependOnGroup.
    let services: Vec<&str> = config.dependencies.iter().map(String::as_str).filter(|d| !d.starts_with('+')).collect();
    let groups: Vec<&str> = config.dependencies.iter().filter_map(|d| d.strip_prefix('+')).filter(|g| !g.is_empty()).collect();
    for (value, items) in [("DependOnService", services), ("DependOnGroup", groups)] {
        if items.is_empty() {
            crate::win32::registry::delete_value(&path, value);
        } else {
            let mut data: Vec<u8> = items.iter().flat_map(|d| crate::win32::unicode::string_to_ansi(d).into_iter().chain([0])).collect();
            data.push(0);
            crate::win32::registry::set(&path, value, 7, &data); // REG_MULTI_SZ
        }
    }
    if config.delayed {
        set_dword(&path, "DelayedAutostart", 1);
    } else {
        crate::win32::registry::delete_value(&path, "DelayedAutostart");
    }
    if config.description.is_empty() {
        crate::win32::registry::delete_value(&path, "Description");
    } else {
        set_text(&path, "Description", 1, &config.description);
    }
}

/// Whether DeleteService marked it to go.
pub fn marked_for_delete(name: &str) -> bool {
    dword(&key(name), "DeleteFlag") == Some(1)
}

/// A new service's security descriptor, as Windows gives one: LocalSystem
/// may query, start, stop and control it; Administrators everything; the
/// interactive and service users may query and interrogate it.
pub fn default_security() -> Vec<u8> {
    descriptor::from_sddl("O:SYG:SYD:(A;;CCLCSWRPWPDTLOCRRC;;;SY)(A;;CCDCLCSWRPWPDTLOCRSDRCWDWO;;;BA)(A;;CCLCSWLOCRRC;;;IU)(A;;CCLCSWLOCRRC;;;S-1-5-6)")
        .expect("the default service descriptor parses")
}

/// A service's security descriptor (self-relative).
pub fn security(name: &str) -> Vec<u8> {
    crate::win32::registry::query(&format!("{}\\Security", key(name)), "Security").map(|(_, data)| data).filter(|d| d.len() >= 20).unwrap_or_else(default_security)
}

pub fn set_security(name: &str, descriptor: &[u8]) {
    crate::win32::registry::set(&format!("{}\\Security", key(name)), "Security", 3, descriptor);
}

/// The DACL of a self-relative descriptor: Some(ACL bytes), Some(empty)
/// for a NULL DACL, None for none.
pub fn dacl_of(descriptor: &[u8]) -> Option<Vec<u8>> {
    let parts = descriptor::parts(descriptor, 0, false)?;
    if parts.control & 0x4 == 0 {
        return None; // SE_DACL_PRESENT
    }
    if parts.dacl == 0 {
        return Some(Vec::new());
    }
    let at = parts.dacl as usize;
    let size = u16::from_le_bytes([*descriptor.get(at + 2)?, *descriptor.get(at + 3)?]) as usize;
    descriptor.get(at..at + size).map(<[u8]>::to_vec)
}

/// The owner or group SID at `field` (4 or 8) of a self-relative descriptor.
pub fn sid_of(descriptor: &[u8], field: usize) -> Option<Sid> {
    let offset = u32::from_le_bytes(descriptor.get(field..field + 4)?.try_into().ok()?) as usize;
    (offset != 0).then(|| Sid::from_bytes(descriptor.get(offset..)?)).flatten()
}

// ── Access ──

/// Generic rights as a service's specific ones.
pub fn map_service_access(access: u32) -> u32 {
    let mut mapped = access & !(GENERIC_ALL | GENERIC_EXECUTE | GENERIC_WRITE | GENERIC_READ);
    if access & GENERIC_READ != 0 {
        mapped |= READ_CONTROL | SERVICE_QUERY_CONFIG | SERVICE_QUERY_STATUS | SERVICE_INTERROGATE | SERVICE_ENUMERATE_DEPENDENTS;
    }
    if access & GENERIC_WRITE != 0 {
        mapped |= READ_CONTROL | SERVICE_CHANGE_CONFIG;
    }
    if access & GENERIC_EXECUTE != 0 {
        mapped |= READ_CONTROL | SERVICE_START | SERVICE_STOP | SERVICE_PAUSE_CONTINUE | SERVICE_USER_DEFINED_CONTROL;
    }
    if access & GENERIC_ALL != 0 {
        mapped |= SERVICE_ALL_ACCESS;
    }
    mapped
}

/// A service's DACL with the generic rights of its entries mapped to the
/// service's own, as the SCM stores a DACL a program sets. An ACL OTW
/// cannot read is kept as it is.
pub fn map_generic_rights(acl: &[u8]) -> Vec<u8> {
    use crate::win32::security::acl;
    match acl::parse(acl) {
        Ok(mut aces) if !acl.is_empty() => {
            for ace in aces.iter_mut().filter(|ace| ace.sid.is_some() && ace.kind <= acl::ACCESS_DENIED) {
                ace.mask = map_service_access(ace.mask);
            }
            acl::build(&aces)
        }
        _ => acl.to_vec(),
    }
}

/// Generic rights as the manager's specific ones.
pub fn map_manager_access(access: u32) -> u32 {
    let mut mapped = access & !(GENERIC_ALL | GENERIC_EXECUTE | GENERIC_WRITE | GENERIC_READ);
    if access & GENERIC_READ != 0 {
        mapped |= READ_CONTROL | SC_MANAGER_ENUMERATE_SERVICE | SC_MANAGER_QUERY_LOCK_STATUS;
    }
    if access & GENERIC_WRITE != 0 {
        mapped |= READ_CONTROL | SC_MANAGER_CREATE_SERVICE | 0x20; // SC_MANAGER_MODIFY_BOOT_CONFIG
    }
    if access & GENERIC_EXECUTE != 0 {
        mapped |= READ_CONTROL | SC_MANAGER_CONNECT | SC_MANAGER_LOCK;
    }
    if access & GENERIC_ALL != 0 {
        mapped |= SC_MANAGER_ALL_ACCESS;
    }
    mapped
}

/// What `dacl` grants `token`, of `wanted` (mapped already); MAXIMUM_ALLOWED
/// asks for all it grants. Err(ERROR_ACCESS_DENIED) when it does not grant
/// everything asked.
pub fn access_check(dacl: Option<&[u8]>, token: &Token, wanted: u32) -> Result<u32, u32> {
    let maximum = wanted & MAXIMUM_ALLOWED != 0;
    let wanted = wanted & !MAXIMUM_ALLOWED;
    let granted = match dacl {
        // No DACL, or a NULL one: everything.
        None => SERVICE_ALL_ACCESS | SC_MANAGER_ALL_ACCESS,
        Some([]) => SERVICE_ALL_ACCESS | SC_MANAGER_ALL_ACCESS,
        Some(acl) => {
            let aces = crate::win32::security::acl::parse(acl).map_err(|_| ERROR_ACCESS_DENIED)?;
            let sids = token.granting_sids();
            let mut granted = 0;
            let mut denied = 0;
            for ace in &aces {
                let Some(sid) = &ace.sid else { continue };
                if ace.flags & 0x08 != 0 || !sids.contains(sid) {
                    continue; // INHERIT_ONLY, or not the token's
                }
                match ace.kind {
                    crate::win32::security::acl::ACCESS_ALLOWED => granted |= ace.mask & !denied,
                    crate::win32::security::acl::ACCESS_DENIED => denied |= ace.mask & !granted,
                    _ => {}
                }
            }
            granted
        }
    };
    if wanted & !granted != 0 || (maximum && granted == 0) {
        return Err(ERROR_ACCESS_DENIED);
    }
    Ok(if maximum { granted } else { wanted })
}

/// The manager's own access list: everyone signed in may connect,
/// enumerate and look; administrators and LocalSystem may do everything.
pub fn manager_dacl() -> Vec<u8> {
    let sd = descriptor::from_sddl("D:(A;;CCLCRPRC;;;AU)(A;;KA;;;BA)(A;;KA;;;SY)").expect("parses");
    dacl_of(&sd).expect("a DACL")
}

/// OpenSCManager: the access granted, if `token` may have it.
pub fn manager_access(token: &Token, desired: u32) -> Result<u32, u32> {
    // (`KA` stands in for SC_MANAGER_ALL_ACCESS: 0xF003F.)
    access_check(Some(&manager_dacl()), token, map_manager_access(desired) | SC_MANAGER_CONNECT)
}

/// OpenService: the access granted, if the service's descriptor gives
/// `token` what it asks.
pub fn service_access(name: &str, token: &Token, desired: u32) -> Result<u32, u32> {
    let sd = security(name);
    access_check(dacl_of(&sd).as_deref(), token, map_service_access(desired))
}

/// The account services run as: LocalSystem.
pub fn local_system() -> Token {
    let mut token = Token::user("SYSTEM", Sid::parse(crate::win32::security::sid::LOCAL_SYSTEM).expect("parses"), true, "C:\\WINDOWS\\system32\\config\\systemprofile", true);
    token.limits.integrity = Some(crate::win32::security::token::SYSTEM);
    token
}

// ── Handles ──

pub fn add_handle(pid: u32, handle: u32, open: Open) {
    scm().handles.insert((pid, handle), open);
}

pub fn handle(pid: u32, handle: u32) -> Option<Open> {
    scm().handles.get(&(pid, handle)).cloned()
}

/// CloseServiceHandle: a service marked for deletion goes once nothing
/// has it open and it has stopped.
pub fn close_handle(pid: u32, handle: u32) -> bool {
    let closed = scm().handles.remove(&(pid, handle));
    if let Some(Open { target: Target::Service(name), .. }) = &closed {
        purge(name);
    }
    closed.is_some()
}

/// A process's handles go when it ends.
pub fn process_ended(pid: u32) {
    let names: Vec<String> = {
        let mut scm = scm();
        let gone: Vec<(u32, u32)> = scm.handles.keys().filter(|(p, _)| *p == pid).copied().collect();
        gone.iter()
            .filter_map(|k| match scm.handles.remove(k) {
                Some(Open { target: Target::Service(name), .. }) => Some(name),
                _ => None,
            })
            .collect()
    };
    for name in names {
        purge(&name);
    }
}

fn open_handles_to(name: &str) -> usize {
    scm().handles.values().filter(|o| matches!(&o.target, Target::Service(n) if n.eq_ignore_ascii_case(name))).count()
}

/// Delete a marked service's key once nothing holds it.
fn purge(name: &str) {
    let Some(name) = find(name) else { return };
    if marked_for_delete(&name) && open_handles_to(&name) == 0 && status(&name).state == SERVICE_STOPPED {
        crate::win32::registry::delete_key(&key(&name));
        scm().runtime.remove(&id(&name));
    }
}

// ── Configuration ──

/// CreateService: a new service, with Windows' checks.
pub fn create(config: &Config) -> Result<(), u32> {
    if config.name.is_empty() || config.name.len() > 256 || config.name.contains('\\') || config.name.contains('/') {
        return Err(ERROR_INVALID_NAME);
    }
    if config.image_path.trim().is_empty() || !valid_type(config.service_type) || config.start > SERVICE_DISABLED || config.error_control > 3 {
        return Err(ERROR_INVALID_PARAMETER);
    }
    if let Some(existing) = find(&config.name) {
        return Err(if marked_for_delete(&existing) { ERROR_SERVICE_MARKED_FOR_DELETE } else { ERROR_SERVICE_EXISTS });
    }
    let display = if config.display_name.is_empty() { config.name.clone() } else { config.display_name.clone() };
    if names().iter().any(|n| n.eq_ignore_ascii_case(&display) || string(&key(n), "DisplayName").eq_ignore_ascii_case(&display)) {
        return Err(ERROR_DUPLICATE_SERVICE_NAME);
    }
    let mut config = config.clone();
    config.display_name = display;
    if config.account.is_empty() {
        config.account = "LocalSystem".into();
    }
    write_config(&config);
    set_security(&config.name, &default_security());
    scm().runtime.remove(&id(&config.name));
    Ok(())
}

fn valid_type(service_type: u32) -> bool {
    let base = service_type & !SERVICE_INTERACTIVE_PROCESS;
    matches!(base, SERVICE_KERNEL_DRIVER | SERVICE_FILE_SYSTEM_DRIVER | SERVICE_WIN32_OWN_PROCESS | SERVICE_WIN32_SHARE_PROCESS | 0x50 | 0x60)
}

/// What ChangeServiceConfig changes (None: keep).
#[derive(Clone, Debug, Default)]
pub struct Change {
    pub service_type: Option<u32>,
    pub start: Option<u32>,
    pub error_control: Option<u32>,
    pub image_path: Option<String>,
    pub group: Option<String>,
    pub dependencies: Option<Vec<String>>,
    pub account: Option<String>,
    pub display_name: Option<String>,
}

/// ChangeServiceConfig.
pub fn change(name: &str, change: &Change) -> Result<(), u32> {
    let mut config = config(name).ok_or(ERROR_SERVICE_DOES_NOT_EXIST)?;
    if marked_for_delete(&config.name) {
        return Err(ERROR_SERVICE_MARKED_FOR_DELETE);
    }
    if change.service_type.is_some_and(|t| !valid_type(t)) || change.start.is_some_and(|s| s > SERVICE_DISABLED) || change.error_control.is_some_and(|e| e > 3) {
        return Err(ERROR_INVALID_PARAMETER);
    }
    if let Some(display) = change.display_name.as_ref().filter(|d| !d.is_empty()) {
        let taken = names().iter().any(|n| !n.eq_ignore_ascii_case(&config.name) && (n.eq_ignore_ascii_case(display) || string(&key(n), "DisplayName").eq_ignore_ascii_case(display)));
        if taken {
            return Err(ERROR_DUPLICATE_SERVICE_NAME);
        }
        config.display_name = display.clone();
    }
    if let Some(t) = change.service_type {
        config.service_type = t;
    }
    if let Some(s) = change.start {
        config.start = s;
    }
    if let Some(e) = change.error_control {
        config.error_control = e;
    }
    if let Some(path) = change.image_path.as_ref().filter(|p| !p.is_empty()) {
        config.image_path = path.clone();
    }
    if let Some(group) = &change.group {
        config.group = group.clone();
    }
    if let Some(dependencies) = &change.dependencies {
        config.dependencies = dependencies.clone();
    }
    if let Some(account) = change.account.as_ref().filter(|a| !a.is_empty()) {
        config.account = account.clone();
    }
    write_config(&config);
    Ok(())
}

/// ChangeServiceConfig2(SERVICE_CONFIG_DESCRIPTION): an empty one removes it.
pub fn set_description(name: &str, description: &str) -> Result<(), u32> {
    let mut config = config(name).ok_or(ERROR_SERVICE_DOES_NOT_EXIST)?;
    config.description = description.to_string();
    write_config(&config);
    Ok(())
}

/// ChangeServiceConfig2(SERVICE_CONFIG_DELAYED_AUTO_START_INFO).
pub fn set_delayed(name: &str, delayed: bool) -> Result<(), u32> {
    let mut config = config(name).ok_or(ERROR_SERVICE_DOES_NOT_EXIST)?;
    config.delayed = delayed;
    write_config(&config);
    Ok(())
}

/// DeleteService: marked, and gone once stopped with no handle open to it
/// (but the caller's, which it closes).
pub fn delete(name: &str) -> Result<(), u32> {
    let name = find(name).ok_or(ERROR_SERVICE_DOES_NOT_EXIST)?;
    if marked_for_delete(&name) {
        return Err(ERROR_SERVICE_MARKED_FOR_DELETE);
    }
    set_dword(&key(&name), "DeleteFlag", 1);
    purge(&name);
    Ok(())
}

// ── Status ──

/// A service's status, its process's end noticed.
pub fn status(name: &str) -> Status {
    let service_type = config(name).map_or(SERVICE_WIN32_OWN_PROCESS, |c| c.service_type);
    let mut scm = scm();
    let Some(runtime) = scm.runtime.get_mut(&id(name)) else {
        return Status::stopped(service_type);
    };
    let pid = runtime.status.pid;
    if pid != 0 && runtime.status.state != SERVICE_STOPPED && crate::win32::kobj::exit_code(pid).is_some() {
        // Its process ended without saying it stopped.
        runtime.status = Status { service_type, state: SERVICE_STOPPED, win32_exit_code: ERROR_PROCESS_ABORTED, ..Status::default() };
        runtime.connected = false;
        runtime.handler = None;
        runtime.controls.clear();
    }
    let mut status = runtime.status;
    if status.state == SERVICE_STOPPED {
        status.pid = 0;
    }
    status
}

/// StartService, before the process starts: what to run and the service's
/// arguments (its name first). `starter` is the calling (process,
/// thread): its call made again goes on waiting.
pub fn begin_start(name: &str, starter: (u32, u32), args: &[String]) -> Result<Begin, u32> {
    let config = config(name).ok_or(ERROR_SERVICE_DOES_NOT_EXIST)?;
    if marked_for_delete(&config.name) {
        return Err(ERROR_SERVICE_MARKED_FOR_DELETE);
    }
    let current = status(&config.name);
    let mut scm = scm();
    if current.state == SERVICE_START_PENDING && scm.runtime.get(&id(&config.name)).is_some_and(|r| r.starter == Some(starter)) {
        return Ok(Begin::Waiting);
    }
    if config.start == SERVICE_DISABLED {
        return Err(ERROR_SERVICE_DISABLED);
    }
    if current.state != SERVICE_STOPPED {
        return Err(ERROR_SERVICE_ALREADY_RUNNING);
    }
    if config.service_type & (SERVICE_WIN32_OWN_PROCESS | SERVICE_WIN32_SHARE_PROCESS) == 0 {
        // Drivers: nothing to start them with.
        return Err(ERROR_INVALID_PARAMETER);
    }
    let mut service_args = vec![config.name.clone()];
    service_args.extend(args.iter().cloned());
    scm.runtime.insert(id(&config.name), Runtime {
        status: Status { service_type: config.service_type, state: SERVICE_START_PENDING, wait_hint: 2000, ..Status::default() },
        starter: Some(starter),
        began: Some(std::time::Instant::now()),
        args: service_args,
        ..Runtime::default()
    });
    Ok(Begin::Start(config))
}

/// What StartService does next.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Begin {
    /// Start the process for this service.
    Start(Config),
    /// It was started by this call already (made again): wait.
    Waiting,
}

/// The service's process started as `pid`.
pub fn started(name: &str, pid: u32) {
    if let Some(runtime) = scm().runtime.get_mut(&id(name)) {
        runtime.status.pid = pid;
    }
}

/// The process could not be started.
pub fn start_failed(name: &str, error: u32) {
    if let Some(runtime) = scm().runtime.get_mut(&id(name)) {
        runtime.status = Status { service_type: runtime.status.service_type, state: SERVICE_STOPPED, win32_exit_code: error, ..Status::default() };
        runtime.starter = None;
    }
}

/// How a start goes: Some(Ok) once the dispatcher connected, Some(Err)
/// if its process ended first, None while it is starting.
pub fn start_progress(name: &str) -> Option<Result<(), u32>> {
    let _ = status(name);
    let mut scm = scm();
    let runtime = scm.runtime.get_mut(&id(name))?;
    if runtime.connected {
        runtime.starter = None;
        return Some(Ok(()));
    }
    if runtime.status.state == SERVICE_STOPPED {
        runtime.starter = None;
        return Some(Err(ERROR_PROCESS_ABORTED));
    }
    if runtime.began.is_some_and(|began| began.elapsed().as_millis() as u64 >= WAIT_MS) {
        // (It stays START_PENDING: its process may still connect.)
        runtime.starter = None;
        return Some(Err(ERROR_SERVICE_REQUEST_TIMEOUT));
    }
    None
}

/// StartServiceCtrlDispatcher: the service process `pid` connects. The
/// service it was started for and its arguments; None when no service was
/// started in it (a program run by hand: 1063).
pub fn connect(pid: u32) -> Option<(String, Vec<String>)> {
    let mut scm = scm();
    let (name, runtime) = scm.runtime.iter_mut().find(|(_, r)| r.status.pid == pid && !r.connected && r.status.state == SERVICE_START_PENDING)?;
    runtime.connected = true;
    // The name as its key has it: argv[0].
    let name = runtime.args.first().cloned().unwrap_or_else(|| name.clone());
    Some((name, runtime.args.clone()))
}

/// The services process `pid` runs (connected).
pub fn services_of(pid: u32) -> Vec<String> {
    scm().runtime.iter().filter(|(_, r)| r.status.pid == pid && r.connected).map(|(n, _)| n.clone()).collect()
}

/// RegisterServiceCtrlHandler(Ex) in process `pid`: the status handle. A
/// service of its own process answers to any name, as on Windows.
pub fn register_handler(pid: u32, name: &str, handler: Handler) -> Result<u32, u32> {
    let mut scm = scm();
    scm.next_status_handle += 1;
    let handle = 0x5C00_0000 | (scm.next_status_handle & 0xFFFF);
    let mine: Vec<String> = scm.runtime.iter().filter(|(_, r)| r.status.pid == pid && r.connected).map(|(n, _)| n.clone()).collect();
    let chosen = mine.iter().find(|n| n.eq_ignore_ascii_case(name)).or(if mine.len() == 1 { mine.first() } else { None }).cloned();
    let Some(chosen) = chosen else {
        return Err(if mine.is_empty() { ERROR_SERVICE_DOES_NOT_EXIST } else { ERROR_SERVICE_NOT_IN_EXE });
    };
    let runtime = scm.runtime.get_mut(&chosen).expect("found");
    runtime.handler = Some(handler);
    runtime.status_handle = handle;
    Ok(handle)
}

/// SetServiceStatus.
/// Whether `handle` is a status handle of process `pid`.
pub fn is_status_handle(pid: u32, handle: u32) -> bool {
    scm().runtime.values().any(|r| r.status_handle == handle && r.status.pid == pid)
}

pub fn set_status(pid: u32, handle: u32, status: Status) -> Result<(), u32> {
    if !matches!(status.state, SERVICE_STOPPED..=SERVICE_PAUSED) {
        return Err(ERROR_INVALID_PARAMETER);
    }
    let name = {
        let mut scm = scm();
        let Some((name, runtime)) = scm.runtime.iter_mut().find(|(_, r)| r.status_handle == handle && r.status.pid == pid) else {
            return Err(ERROR_INVALID_HANDLE);
        };
        runtime.status = Status { pid, ..status };
        if status.state == SERVICE_STOPPED {
            runtime.controls.clear();
        }
        name.clone()
    };
    if status.state == SERVICE_STOPPED {
        purge(&name);
    }
    crate::win32::kobj::notify();
    Ok(())
}

/// Whether every service of process `pid` has stopped (its dispatcher
/// returns then).
pub fn all_stopped(pid: u32) -> bool {
    !scm().runtime.values().any(|r| r.status.pid == pid && r.connected && r.status.state != SERVICE_STOPPED)
}

/// ControlService: queue `control` for the service's handler. Its number,
/// for [`control_handled`].
pub fn send_control(name: &str, control: u32) -> Result<u64, u32> {
    queue_control(name, control, false)
}

/// `control` from the system itself (SERVICE_CONTROL_SHUTDOWN, which no
/// program may send), to a service that accepts it.
pub fn send_system_control(name: &str, control: u32) -> Result<u64, u32> {
    queue_control(name, control, true)
}

fn queue_control(name: &str, control: u32, system: bool) -> Result<u64, u32> {
    let current = status(name);
    let mut scm = scm();
    let runtime = scm.runtime.get_mut(&id(name));
    let Some(runtime) = runtime.filter(|r| current.state != SERVICE_STOPPED && r.connected) else {
        return Err(ERROR_SERVICE_NOT_ACTIVE);
    };
    let accepted = runtime.status.controls_accepted;
    let state = runtime.status.state;
    let allowed = match control {
        SERVICE_CONTROL_STOP => accepted & SERVICE_ACCEPT_STOP != 0,
        SERVICE_CONTROL_PAUSE | SERVICE_CONTROL_CONTINUE => accepted & SERVICE_ACCEPT_PAUSE_CONTINUE != 0,
        SERVICE_CONTROL_INTERROGATE => true,
        // (Only the system sends SERVICE_CONTROL_SHUTDOWN.)
        SERVICE_CONTROL_SHUTDOWN => system && accepted & SERVICE_ACCEPT_SHUTDOWN != 0,
        // SERVICE_CONTROL_PARAMCHANGE; the NETBIND ones.
        6 => accepted & 0x8 != 0,
        7..=10 => accepted & 0x10 != 0,
        128..=255 => true,
        _ => false,
    };
    if !allowed {
        return Err(ERROR_INVALID_SERVICE_CONTROL);
    }
    if control != SERVICE_CONTROL_INTERROGATE && matches!(state, SERVICE_START_PENDING | SERVICE_STOP_PENDING) {
        return Err(ERROR_SERVICE_CANNOT_ACCEPT_CTRL);
    }
    if runtime.handler.is_none() {
        // Connected, its ServiceMain has not registered a handler yet.
        return Err(ERROR_SERVICE_CANNOT_ACCEPT_CTRL);
    }
    runtime.sent += 1;
    let number = runtime.sent;
    runtime.controls.push_back((number, control));
    drop(scm);
    crate::win32::kobj::notify();
    Ok(number)
}

/// Whether the handler has returned from control `number`; also when
/// the service stopped meanwhile.
pub fn control_handled(name: &str, number: u64) -> bool {
    let current = status(name);
    scm().runtime.get(&id(name)).is_none_or(|r| r.handled >= number || current.state == SERVICE_STOPPED)
}

/// The next control for process `pid`'s services: the service, its
/// handler, the control and its number.
pub fn take_control(pid: u32) -> Option<(String, Handler, u32, u64)> {
    let mut scm = scm();
    scm.runtime.iter_mut().filter(|(_, r)| r.status.pid == pid && r.connected).find_map(|(name, r)| {
        let handler = r.handler?;
        let (number, control) = r.controls.pop_front()?;
        Some((name.clone(), handler, control, number))
    })
}

/// The handler returned from control `number`.
pub fn control_done(name: &str, number: u64) {
    if let Some(runtime) = scm().runtime.get_mut(&id(name)) {
        runtime.handled = runtime.handled.max(number);
    }
    crate::win32::kobj::notify();
}

// ── Shutting down ──

/// The processes that run services (started, not stopped): they are not
/// asked to end with the session's programs; the SCM shuts them down.
pub fn service_pids() -> Vec<u32> {
    let names: Vec<String> = scm().runtime.keys().cloned().collect();
    let mut pids: Vec<u32> = names.iter().map(|n| status(n)).filter(|s| s.state != SERVICE_STOPPED && s.pid != 0).map(|s| s.pid).collect();
    pids.sort_unstable();
    pids.dedup();
    pids
}

/// Whether process `pid` runs a service.
pub fn is_service_process(pid: u32) -> bool {
    pid != 0 && service_pids().contains(&pid)
}

/// OTW shuts down: SERVICE_CONTROL_SHUTDOWN to each running service that
/// accepts it (as Windows' SCM does once the session has ended). The
/// services it was sent to, with their controls' numbers.
pub fn shutdown_begin() -> Vec<(String, u64)> {
    let keys: Vec<String> = scm().runtime.keys().cloned().collect();
    let mut names: Vec<String> = keys.into_iter().map(|k| find(&k).unwrap_or(k)).collect();
    names.sort();
    shutdown_services(&names)
}

/// [`shutdown_begin`] for these services.
pub fn shutdown_services(names: &[String]) -> Vec<(String, u64)> {
    let mut sent = Vec::new();
    for name in names.iter().cloned() {
        let current = status(&name);
        if current.state == SERVICE_STOPPED || current.controls_accepted & SERVICE_ACCEPT_SHUTDOWN == 0 {
            continue;
        }
        match send_system_control(&name, SERVICE_CONTROL_SHUTDOWN) {
            Ok(number) => {
                eprintln!("[services] shutting down: SERVICE_CONTROL_SHUTDOWN to {name}");
                sent.push((name, number));
            }
            Err(code) => eprintln!("[services] shutting down: {name} cannot take SERVICE_CONTROL_SHUTDOWN ({code})"),
        }
    }
    sent
}

/// Whether the services told to shut down have all stopped (they said
/// STOPPED, or their processes ended).
pub fn shutdown_done(sent: &[(String, u64)]) -> bool {
    sent.iter().all(|(name, _)| status(name).state == SERVICE_STOPPED)
}

/// How long the SCM waits for services to stop when shutting down:
/// `WaitToKillServiceTimeout` (milliseconds, as a string) under
/// `HKLM\SYSTEM\CurrentControlSet\Control`; 5000 when it is not set.
pub fn shutdown_wait_ms() -> u64 {
    let text = string("HKEY_LOCAL_MACHINE\\SYSTEM\\CurrentControlSet\\Control", "WaitToKillServiceTimeout");
    text.trim().parse::<u64>().ok().filter(|&ms| ms > 0).map_or(5_000, |ms| ms.min(WAIT_MS * 4))
}

/// Split a service's command line (ImagePath, environment variables
/// expanded) into its program and the command line to start it with.
pub fn program_of(image_path: &str) -> (String, String) {
    let line = image_path.trim();
    let program = match line.strip_prefix('"') {
        Some(quoted) => quoted.split('"').next().unwrap_or("").to_string(),
        None => {
            // Unquoted with spaces: the shortest prefix ending in .exe.
            let lower = line.to_ascii_lowercase();
            match lower.find(".exe") {
                Some(end) => line[..end + 4].to_string(),
                None => line.split_whitespace().next().unwrap_or("").to_string(),
            }
        }
    };
    (program, line.to_string())
}

#[cfg(test)]
mod tests;
