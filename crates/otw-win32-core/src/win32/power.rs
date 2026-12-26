//! Power for programs: shutting the machine down, restarting it, logging
//! off and sleeping (`ExitWindowsEx`, `InitiateSystemShutdownEx`,
//! `InitiateShutdown`, `SetSuspendState`), what the machine runs on
//! (`GetSystemPowerStatus`), keeping it awake (`SetThreadExecutionState`),
//! and the `WM_POWERBROADCAST` messages programs get.
//!
//! A program's request goes to the system (`take_request`): the desktop
//! ends the session the way Windows does, asking every program first. The
//! power status and whether the machine can sleep come from the kernel
//! (`set_status`, `set_capabilities`), which reads the battery and AC
//! adapter through ACPI.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::collections::BTreeMap;
use std::sync::Mutex;

use crate::kernel::memory::read_cstr;
use crate::win32::{ApiContext, ApiOutcome, GuestMemory};

pub const WM_QUERYENDSESSION: u32 = 0x0011;
pub const WM_ENDSESSION: u32 = 0x0016;
pub const WM_POWERBROADCAST: u32 = 0x0218;
/// WM_QUERYENDSESSION/WM_ENDSESSION's lParam: the user is logging off
/// (not the machine shutting down); the program is being closed.
pub const ENDSESSION_LOGOFF: u32 = 0x8000_0000;
pub const ENDSESSION_CRITICAL: u32 = 0x4000_0000;
pub const ENDSESSION_CLOSEAPP: u32 = 0x0000_0001;
/// WM_POWERBROADCAST's events.
pub const PBT_APMPOWERSTATUSCHANGE: u32 = 0x000A;
pub const PBT_APMRESUMEAUTOMATIC: u32 = 0x0012;
pub const PBT_APMRESUMESUSPEND: u32 = 0x0007;
pub const PBT_APMSUSPEND: u32 = 0x0004;
pub const PBT_POWERSETTINGCHANGE: u32 = 0x8013;

const EWX_LOGOFF: u32 = 0;
const EWX_SHUTDOWN: u32 = 1;
const EWX_REBOOT: u32 = 2;
const EWX_FORCE: u32 = 4;
const EWX_POWEROFF: u32 = 8;
const EWX_FORCEIFHUNG: u32 = 0x10;

const ES_SYSTEM_REQUIRED: u32 = 0x0000_0001;
const ES_DISPLAY_REQUIRED: u32 = 0x0000_0002;
const ES_AWAYMODE_REQUIRED: u32 = 0x0000_0040;
const ES_CONTINUOUS: u32 = 0x8000_0000;

/// InitiateShutdown's flags.
const SHUTDOWN_FORCE_OTHERS: u32 = 0x1;
const SHUTDOWN_FORCE_SELF: u32 = 0x2;
const SHUTDOWN_RESTART: u32 = 0x4;
const SHUTDOWN_POWEROFF: u32 = 0x8;
const SHUTDOWN_NOREBOOT: u32 = 0x10;

const ERROR_INVALID_PARAMETER: u32 = 87;
const ERROR_BAD_NETPATH: u32 = 53;
const ERROR_NO_SHUTDOWN_IN_PROGRESS: u32 = 1116;
const ERROR_SHUTDOWN_IN_PROGRESS: u32 = 1115;
const ERROR_NOT_SUPPORTED: u32 = 50;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    LogOff,
    ShutDown,
    Restart,
    Sleep,
    Hibernate,
}

/// What a program asked of the system.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Request {
    pub action: Action,
    /// Programs are not asked first (EWX_FORCE, bForceAppsClosed).
    pub force: bool,
    /// Programs that do not answer are ended (EWX_FORCEIFHUNG).
    pub force_if_hung: bool,
    /// The process that asked.
    pub pid: u32,
    /// The message to show (InitiateSystemShutdown's).
    pub message: String,
    /// Seconds to wait first, during which AbortSystemShutdown stops it.
    pub delay_seconds: u32,
}

/// The machine's power, in SYSTEM_POWER_STATUS's terms.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Status {
    /// 0 offline, 1 online, 255 unknown.
    pub ac_line: u8,
    /// 1 high, 2 low, 4 critical, 8 charging, 128 no battery, 255 unknown.
    pub battery_flag: u8,
    /// 0 to 100, 255 unknown.
    pub battery_percent: u8,
    /// 1: battery saver on.
    pub saver: u8,
    /// Seconds left, and on a full charge (u32::MAX unknown).
    pub seconds_left: u32,
    pub seconds_full: u32,
}

impl Default for Status {
    /// A desktop: on AC, no battery.
    fn default() -> Self {
        Status { ac_line: 1, battery_flag: 128, battery_percent: 255, saver: 0, seconds_left: u32::MAX, seconds_full: u32::MAX }
    }
}

impl Status {
    /// From what ACPI read of the AC adapter and batteries.
    pub fn of(source: &crate::acpi::battery::PowerSource) -> Status {
        if !source.has_battery() {
            return Status { ac_line: if source.on_ac() { 1 } else { 0 }, ..Status::default() };
        }
        let percent = source.percent();
        let mut flag = match percent {
            Some(p) if p > 66 => 1,
            Some(p) if p < 5 => 2 | 4,
            Some(p) if p < 33 => 2,
            Some(_) => 0,
            None => 255,
        };
        if source.charging() && flag != 255 {
            flag |= 8;
        }
        let full = source.batteries.iter().filter(|b| b.present).find_map(|b| b.seconds_full());
        Status {
            ac_line: if source.on_ac() { 1 } else { 0 },
            battery_flag: flag,
            battery_percent: percent.unwrap_or(255),
            saver: 0,
            seconds_left: source.seconds_left().unwrap_or(u32::MAX),
            seconds_full: full.unwrap_or(u32::MAX),
        }
    }

    pub fn bytes(&self) -> [u8; 12] {
        let mut out = [0u8; 12];
        out[0] = self.ac_line;
        out[1] = self.battery_flag;
        out[2] = self.battery_percent;
        out[3] = self.saver;
        out[4..8].copy_from_slice(&self.seconds_left.to_le_bytes());
        out[8..12].copy_from_slice(&self.seconds_full.to_le_bytes());
        out
    }
}

/// What the machine can do.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Capabilities {
    pub sleep: bool,
    pub hibernate: bool,
    pub power_off: bool,
}

struct System {
    requests: Vec<Request>,
    /// A shutdown waiting out its delay (AbortSystemShutdown stops it).
    pending: bool,
    status: Option<Status>,
    capabilities: Capabilities,
    /// SetThreadExecutionState's continuous flags, by thread.
    execution: BTreeMap<(u32, u32), u32>,
    /// When a program last reset the idle timers (ms), with what.
    nudged: u32,
}

static SYSTEM: Mutex<System> =
    Mutex::new(System { requests: Vec::new(), pending: false, status: None, capabilities: Capabilities { sleep: false, hibernate: false, power_off: true }, execution: BTreeMap::new(), nudged: 0 });

/// What programs asked of the system since the last look.
pub fn take_request() -> Option<Request> {
    let mut system = SYSTEM.lock().unwrap();
    if system.requests.is_empty() {
        None
    } else {
        Some(system.requests.remove(0))
    }
}

/// A delayed shutdown was carried out or abandoned.
pub fn shutdown_done() {
    SYSTEM.lock().unwrap().pending = false;
}

/// Whether a delayed shutdown still stands (not aborted).
pub fn shutdown_pending() -> bool {
    SYSTEM.lock().unwrap().pending
}

fn request(request: Request) {
    eprintln!("[power] process {:#x} asks to {:?}{}", request.pid, request.action, if request.force { " (forced)" } else { "" });
    let mut system = SYSTEM.lock().unwrap();
    if request.delay_seconds > 0 {
        system.pending = true;
    }
    system.requests.push(request);
}

/// The kernel's reading of the AC adapter and batteries.
pub fn set_status(status: Status) {
    SYSTEM.lock().unwrap().status = Some(status);
}

pub fn status() -> Status {
    SYSTEM.lock().unwrap().status.unwrap_or_default()
}

pub fn set_capabilities(capabilities: Capabilities) {
    SYSTEM.lock().unwrap().capabilities = capabilities;
}

pub fn capabilities() -> Capabilities {
    SYSTEM.lock().unwrap().capabilities
}

/// SYSTEM_POWER_CAPABILITIES (GetPwrCapabilities, and
/// CallNtPowerInformation's SystemPowerCapabilities, #2132).
pub fn capability_bytes() -> [u8; 76] {
    let caps = capabilities();
    let status = status();
    let mut bytes = [0u8; 76];
    bytes[0] = 1; // PowerButtonPresent
    bytes[5] = caps.sleep as u8; // SystemS3
    bytes[6] = caps.hibernate as u8; // SystemS4
    bytes[7] = caps.power_off as u8; // SystemS5
    bytes[8] = caps.hibernate as u8; // HiberFilePresent
    bytes[30] = (status.battery_flag != 128) as u8; // SystemBatteriesPresent
    bytes
}

/// What programs need now: (the system awake, the display on).
pub fn required() -> (bool, bool) {
    let system = SYSTEM.lock().unwrap();
    let all = system.execution.values().fold(0, |a, f| a | f);
    (all & (ES_SYSTEM_REQUIRED | ES_AWAYMODE_REQUIRED) != 0, all & ES_DISPLAY_REQUIRED != 0)
}

/// A process ended: its threads need nothing any more.
pub fn process_ended(pid: u32) {
    SYSTEM.lock().unwrap().execution.retain(|(p, _), _| *p != pid);
}

/// Take (and clear) the one-shot requests (SetThreadExecutionState
/// without ES_CONTINUOUS): the idle timers start again.
pub fn take_nudge() -> u32 {
    core::mem::take(&mut SYSTEM.lock().unwrap().nudged)
}

/// Tell every program's top-level windows of a power event
/// (WM_POWERBROADCAST: the power source changed, the machine sleeps or
/// woke), as notifications (no one is waited for).
pub fn broadcast(event: u32) {
    use crate::win32::{kobj, xmsg};
    let pids: Vec<u32> = kobj::with(|k| k.processes.iter().filter(|(_, p)| p.exit.is_none() && !p.terminated).map(|(pid, _)| *pid).collect());
    for pid in pids {
        xmsg::deliver_to(pid, change_message(event));
    }
}

/// What [`broadcast`] sends each process: WM_POWERBROADCAST for all its
/// top-level windows.
pub fn change_message(event: u32) -> crate::win32::xmsg::Message {
    use crate::win32::xmsg;
    xmsg::Message { id: 0, high: (0, 0), from: 0, thread: 0, hwnd: xmsg::BROADCAST, message: WM_POWERBROADCAST, wparam: event, lparam: 0, wide: false, kind: xmsg::Kind::Notify, data: None }
}

pub fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "GetSystemPowerStatus" | "SetThreadExecutionState" | "AbortSystemShutdownA" | "AbortSystemShutdownW" => 1,
        "ExitWindowsEx" | "SetSystemPowerState" => 2,
        "SetSuspendState" => 3,
        "InitiateSystemShutdownA" | "InitiateSystemShutdownW" | "InitiateShutdownA" | "InitiateShutdownW" => 5,
        "InitiateSystemShutdownExA" | "InitiateSystemShutdownExW" => 6,
        "IsPwrSuspendAllowed" | "IsPwrHibernateAllowed" | "IsPwrShutdownAllowed" | "IsSystemResumeAutomatic" => 0,
        "GetPwrCapabilities" => 1,
        "GetDevicePowerState" => 2,
        _ => return None,
    })
}

fn read_text(memory: &mut dyn GuestMemory, va: u32, wide: bool) -> String {
    if va == 0 {
        return String::new();
    }
    if wide {
        String::from_utf16_lossy(&crate::win32::unicode::read_wstr(memory, va))
    } else {
        crate::win32::unicode::ansi_to_string(&read_cstr(memory, va))
    }
}

/// A machine name that is not this one.
fn remote(memory: &mut dyn GuestMemory, va: u32, wide: bool) -> bool {
    let name = read_text(memory, va, wide);
    let name = name.trim_start_matches('\\');
    !(name.is_empty() || name.eq_ignore_ascii_case("localhost") || name == "." || name.eq_ignore_ascii_case("OTW"))
}

pub fn dispatch(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u32]) -> Option<ApiOutcome> {
    let count = arg_count(name)?;
    let mut a = args.to_vec();
    a.resize(count, 0);
    let ok = |value: u32| Some(ApiOutcome::new(value, count));
    let fail = |code: u32| {
        ctx.shared.borrow_mut().last_error = code;
        Some(ApiOutcome::new(0, count))
    };
    let pid = ctx.shared.borrow().pid;
    match name {
        // (flags, reason)
        "ExitWindowsEx" => {
            let flags = a[0];
            let action = match flags & 0x0F & !EWX_FORCE {
                EWX_LOGOFF => Action::LogOff,
                EWX_SHUTDOWN | EWX_POWEROFF => Action::ShutDown,
                f if f & EWX_REBOOT != 0 => Action::Restart,
                _ => return fail(ERROR_INVALID_PARAMETER),
            };
            if action == Action::Restart {
                // Windows restarts: what programs asked to run once at the
                // next start (installers registering their DLLs) runs
                // now. What runs at the start (renames of system files,
                // HKLM's RunOnce) runs with the system's rights: only an
                // elevated process may set it going.
                ctx.shared.borrow_mut().restart_requested = true;
                if ctx.shared.borrow().token.elevated {
                    crate::win32::misc::run_once(ctx, memory);
                }
            }
            request(Request {
                action,
                force: flags & EWX_FORCE != 0,
                force_if_hung: flags & EWX_FORCEIFHUNG != 0,
                pid,
                message: String::new(),
                delay_seconds: 0,
            });
            ok(1)
        }
        // (machine, message, timeout, force, reboot[, reason])
        "InitiateSystemShutdownA" | "InitiateSystemShutdownW" | "InitiateSystemShutdownExA" | "InitiateSystemShutdownExW" => {
            let wide = name.ends_with('W');
            if remote(memory, a[0], wide) {
                return fail(ERROR_BAD_NETPATH);
            }
            if shutdown_pending() {
                return fail(ERROR_SHUTDOWN_IN_PROGRESS);
            }
            let message = read_text(memory, a[1], wide);
            request(Request {
                action: if a[4] != 0 { Action::Restart } else { Action::ShutDown },
                force: a[3] != 0,
                force_if_hung: true,
                pid,
                message,
                delay_seconds: a[2].min(10 * 365 * 86400),
            });
            ok(1)
        }
        // (machine, message, grace period, flags, reason): an error code.
        "InitiateShutdownA" | "InitiateShutdownW" => {
            let wide = name.ends_with('W');
            if remote(memory, a[0], wide) {
                return ok(ERROR_BAD_NETPATH);
            }
            let flags = a[3];
            let action = if flags & SHUTDOWN_RESTART != 0 {
                Action::Restart
            } else if flags & (SHUTDOWN_POWEROFF | SHUTDOWN_NOREBOOT) != 0 || flags == 0 {
                Action::ShutDown
            } else {
                Action::ShutDown
            };
            let message = read_text(memory, a[1], wide);
            request(Request { action, force: flags & (SHUTDOWN_FORCE_OTHERS | SHUTDOWN_FORCE_SELF) != 0, force_if_hung: true, pid, message, delay_seconds: a[2] });
            ok(0)
        }
        "AbortSystemShutdownA" | "AbortSystemShutdownW" => {
            let mut system = SYSTEM.lock().unwrap();
            if !system.pending {
                drop(system);
                return fail(ERROR_NO_SHUTDOWN_IN_PROGRESS);
            }
            system.pending = false;
            system.requests.retain(|r| r.delay_seconds == 0);
            ok(1)
        }
        // (hibernate, force, wake events disabled): POWRPROF.
        "SetSuspendState" => {
            let caps = capabilities();
            let (action, allowed) = if a[0] != 0 { (Action::Hibernate, caps.hibernate) } else { (Action::Sleep, caps.sleep) };
            if !allowed {
                return fail(ERROR_NOT_SUPPORTED);
            }
            request(Request { action, force: a[1] != 0, force_if_hung: true, pid, message: String::new(), delay_seconds: 0 });
            ok(1)
        }
        // (suspend, force): KERNEL32's older form.
        "SetSystemPowerState" => {
            let caps = capabilities();
            let (action, allowed) = if a[0] != 0 { (Action::Sleep, caps.sleep) } else { (Action::Hibernate, caps.hibernate) };
            if !allowed {
                return fail(ERROR_NOT_SUPPORTED);
            }
            request(Request { action, force: a[1] != 0, force_if_hung: true, pid, message: String::new(), delay_seconds: 0 });
            ok(1)
        }
        "IsPwrSuspendAllowed" => ok(capabilities().sleep as u32),
        "IsPwrHibernateAllowed" => ok(capabilities().hibernate as u32),
        "IsPwrShutdownAllowed" => ok(capabilities().power_off as u32),
        "IsSystemResumeAutomatic" => ok(0),
        // (SYSTEM_POWER_STATUS*)
        "GetSystemPowerStatus" => {
            if a[0] == 0 {
                return fail(ERROR_INVALID_PARAMETER);
            }
            let _ = memory.write_bytes(a[0], &status().bytes());
            ok(1)
        }
        // (SYSTEM_POWER_CAPABILITIES*): 76 bytes, the buttons and states.
        "GetPwrCapabilities" => {
            if a[0] == 0 {
                return ok(0);
            }
            let _ = memory.write_bytes(a[0], &capability_bytes());
            ok(1)
        }
        // (device, &on): devices are on.
        "GetDevicePowerState" => {
            if a[1] != 0 {
                let _ = memory.write_u32(a[1], 1);
            }
            ok(1)
        }
        // (flags): the previous state, or NULL for bad flags.
        "SetThreadExecutionState" => {
            let flags = a[0];
            if flags & !(ES_CONTINUOUS | ES_SYSTEM_REQUIRED | ES_DISPLAY_REQUIRED | ES_AWAYMODE_REQUIRED | 0x4) != 0 {
                return ok(0);
            }
            let thread = memory.current_thread();
            let mut system = SYSTEM.lock().unwrap();
            let key = (pid, thread);
            let previous = system.execution.get(&key).copied().unwrap_or(0);
            if flags & ES_CONTINUOUS != 0 {
                let state = flags & !ES_CONTINUOUS;
                if state == 0 {
                    system.execution.remove(&key);
                } else {
                    system.execution.insert(key, state);
                }
            } else {
                system.nudged |= flags;
            }
            ok(previous | ES_CONTINUOUS)
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::acpi::battery::{Battery, BatteryInfo, BatteryState, PowerSource};

    #[test]
    fn status_from_a_battery() {
        let make = |remaining: u32, charging: bool, discharging: bool| PowerSource {
            ac_online: Some(!discharging),
            batteries: vec![Battery {
                path: String::new(),
                present: true,
                info: BatteryInfo { full_capacity: 1000, ..Default::default() },
                state: BatteryState { remaining, charging, discharging, rate: 500, ..Default::default() },
            }],
        };
        let full = Status::of(&make(900, false, true));
        assert_eq!((full.ac_line, full.battery_flag, full.battery_percent), (0, 1, 90));
        assert_eq!(full.seconds_left, 900 * 3600 / 500);
        assert_eq!(full.seconds_full, 1000 * 3600 / 500);
        let low = Status::of(&make(200, false, true));
        assert_eq!(low.battery_flag, 2);
        let critical = Status::of(&make(30, false, true));
        assert_eq!(critical.battery_flag, 6);
        let charging = Status::of(&make(500, true, false));
        assert_eq!((charging.ac_line, charging.battery_flag, charging.seconds_left), (1, 8, u32::MAX));
        let desktop = Status::of(&PowerSource::default());
        assert_eq!(desktop, Status::default());
        assert_eq!(desktop.bytes(), [1, 128, 255, 0, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF]);
    }
}
