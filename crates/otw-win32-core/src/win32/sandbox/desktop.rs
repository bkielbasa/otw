//! Window stations and desktops. There is the interactive window
//! station, "WinSta0", with the user's desktop, "Default"; a program may
//! make others (`CreateWindowStation`, `CreateDesktop`), as Chromium's
//! sandbox does to put its content processes on a desktop of their own:
//! "Service-0x0-<n>$\sbox_alternate_desktop_0x<pid>", named in the child's
//! STARTUPINFO.lpDesktop.
//!
//! What is enforced: a process is on one desktop, its parent's unless
//! CreateProcess named another (a name that does not exist fails it with
//! ERROR_FILE_NOT_FOUND). Its windows are on that desktop: only the
//! processes of the input desktop (WinSta0\Default, until `SwitchDesktop`
//! makes another of WinSta0's desktops the input one) are drawn on the
//! screen and get input and focus ([`shown`], the desktop's compositor
//! asks). Processes on different desktops do not see each other's windows:
//! messages, GetWindowText... to them fail with ERROR_INVALID_WINDOW_HANDLE
//! and broadcasts do not reach them (FindWindow, EnumWindows and
//! WindowFromPoint only ever see a process's own windows in OTW).
//! `SetThreadDesktop` changes what `GetThreadDesktop` answers for the
//! thread; its process's windows stay on the process's desktop.
//!
//! Handles to the default window station and desktop are the same in
//! every process (0x5715, 0x5D35); the others are numbered per process
//! from 0x0E00_0000.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::{
    collections::HashMap,
    sync::atomic::{AtomicBool, Ordering},
};

use super::{pid, refuse, set_error, with, Registry, ERROR_ACCESS_DENIED, ERROR_ALREADY_EXISTS, ERROR_BUSY, ERROR_FILE_NOT_FOUND, ERROR_INSUFFICIENT_BUFFER, ERROR_INVALID_HANDLE, ERROR_INVALID_PARAMETER};
use crate::win32::{user::timerproc, ApiContext, ApiOutcome, GuestMemory, GuestMemoryAt};

pub const DEFAULT_STATION_HANDLE: u32 = 0x5715;
pub const DEFAULT_DESKTOP_HANDLE: u32 = 0x5D35;
pub const DEFAULT_STATION: u32 = 1;
pub const DEFAULT_DESKTOP: u32 = 2;
const FIRST_HANDLE: u32 = 0x0E00_0000;

/// CreateWindowStation's CWF_CREATE_ONLY.
const CWF_CREATE_ONLY: u32 = 1;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Object {
    Station(u32),
    Desktop(u32),
}

#[derive(Clone, Debug)]
pub struct Station {
    pub name: String,
    /// WinSta0: the one shown, with the keyboard and mouse.
    pub interactive: bool,
}

#[derive(Clone, Debug)]
pub struct Desktop {
    pub name: String,
    pub station: u32,
}

/// The window stations and desktops there are, and the handles processes
/// have to them.
#[derive(Debug)]
pub struct Objects {
    pub stations: HashMap<u32, Station>,
    pub desktops: HashMap<u32, Desktop>,
    handles: HashMap<(u32, u32), Object>,
    next_id: u32,
    next_handle: u32,
    /// The desktop shown and given input.
    pub input: u32,
    /// Window stations made without a name so far.
    generated: u32,
    /// The HANDLE_FLAG_* bits SetHandleInformation gave a process's
    /// handle (`desktop_handles`, #2338).
    pub(super) handle_flags: HashMap<(u32, u32), u32>,
    /// The shell window SetShellWindow gave a desktop, by the desktop's id
    /// (`shellwindow`, #2393).
    pub(super) shell_windows: HashMap<u32, u32>,
}

impl Default for Objects {
    fn default() -> Self {
        let mut stations = HashMap::new();
        stations.insert(DEFAULT_STATION, Station { name: "WinSta0".into(), interactive: true });
        let mut desktops = HashMap::new();
        desktops.insert(DEFAULT_DESKTOP, Desktop { name: "Default".into(), station: DEFAULT_STATION });
        Self { stations, desktops, handles: HashMap::new(), next_id: 3, next_handle: 0, input: DEFAULT_DESKTOP, generated: 0, handle_flags: HashMap::new(), shell_windows: HashMap::new() }
    }
}

impl Objects {
    /// What `pid`'s handle is to.
    pub fn resolve(&self, pid: u32, handle: u32) -> Option<Object> {
        match handle {
            DEFAULT_STATION_HANDLE => Some(Object::Station(DEFAULT_STATION)),
            DEFAULT_DESKTOP_HANDLE => Some(Object::Desktop(DEFAULT_DESKTOP)),
            _ => self.handles.get(&(pid, handle)).copied(),
        }
    }

    /// A new handle of `pid` to `object` (the default ones have theirs).
    pub fn open(&mut self, pid: u32, object: Object) -> u32 {
        match object {
            Object::Station(DEFAULT_STATION) => DEFAULT_STATION_HANDLE,
            Object::Desktop(DEFAULT_DESKTOP) => DEFAULT_DESKTOP_HANDLE,
            _ => {
                self.next_handle += 4;
                let handle = FIRST_HANDLE + self.next_handle;
                self.handles.insert((pid, handle), object);
                handle
            }
        }
    }

    /// A handle of `pid` to `object`: one it has, else a new one (what
    /// GetProcessWindowStation and GetThreadDesktop give, not to be
    /// closed).
    pub fn handle_of(&mut self, pid: u32, object: Object) -> u32 {
        if let Some((&(_, handle), _)) = self.handles.iter().filter(|(&(p, _), &o)| p == pid && o == object).min_by_key(|((_, h), _)| *h) {
            return handle;
        }
        self.open(pid, object)
    }

    pub fn close(&mut self, pid: u32, handle: u32) -> bool {
        if matches!(handle, DEFAULT_STATION_HANDLE | DEFAULT_DESKTOP_HANDLE) {
            return true;
        }
        self.handle_flags.remove(&(pid, handle));
        self.handles.remove(&(pid, handle)).is_some()
    }

    pub fn process_ended(&mut self, pid: u32) {
        self.handles.retain(|&(p, _), _| p != pid);
        self.handle_flags.retain(|&(p, _), _| p != pid);
    }

    pub fn station_named(&self, name: &str) -> Option<u32> {
        self.stations.iter().find(|(_, s)| s.name.eq_ignore_ascii_case(name)).map(|(&id, _)| id)
    }

    pub fn desktop_named(&self, station: u32, name: &str) -> Option<u32> {
        self.desktops.iter().find(|(_, d)| d.station == station && d.name.eq_ignore_ascii_case(name)).map(|(&id, _)| id)
    }

    fn new_id(&mut self) -> u32 {
        self.next_id += 1;
        self.next_id
    }

    /// A new window station: named `name`, or else "Service-0x0-<n>$" as
    /// Windows names one made without a name.
    pub fn new_station(&mut self, name: Option<&str>) -> u32 {
        let name = match name {
            Some(name) => name.to_string(),
            None => {
                self.generated += 1;
                format!("Service-0x0-{:x}$", 0x3e4 + self.generated)
            }
        };
        let id = self.new_id();
        self.stations.insert(id, Station { name, interactive: false });
        id
    }

    pub fn new_desktop(&mut self, station: u32, name: &str) -> u32 {
        let id = self.new_id();
        self.desktops.insert(id, Desktop { name: name.to_string(), station });
        id
    }

    pub fn name(&self, object: Object) -> String {
        match object {
            Object::Station(id) => self.stations.get(&id).map(|s| s.name.clone()),
            Object::Desktop(id) => self.desktops.get(&id).map(|d| d.name.clone()),
        }
        .unwrap_or_default()
    }

    /// "WinSta\Desktop".
    pub fn full_name(&self, desktop: u32) -> String {
        let station = self.desktops.get(&desktop).map_or(DEFAULT_STATION, |d| d.station);
        format!("{}\\{}", self.name(Object::Station(station)), self.name(Object::Desktop(desktop)))
    }
}

/// Whether any process was ever put on another desktop than the default
/// one, or another desktop shown (until then nothing is checked).
static ANY_ALTERNATE: AtomicBool = AtomicBool::new(false);

pub fn any_alternate() -> bool {
    ANY_ALTERNATE.load(Ordering::Relaxed)
}

pub fn mark_alternate() {
    ANY_ALTERNATE.store(true, Ordering::SeqCst);
}

/// The desktop process `pid` is on.
pub(crate) fn process_desktop(r: &Registry, pid: u32) -> u32 {
    r.processes.get(&pid).and_then(|e| e.desktop).unwrap_or(DEFAULT_DESKTOP)
}

/// The window station process `pid` is on (SetProcessWindowStation's, or
/// its desktop's).
pub(crate) fn process_station(r: &Registry, pid: u32) -> u32 {
    if let Some(station) = r.processes.get(&pid).and_then(|e| e.station) {
        return station;
    }
    r.objects.desktops.get(&process_desktop(r, pid)).map_or(DEFAULT_STATION, |d| d.station)
}

/// The desktop of thread `thread` of process `pid`.
pub(super) fn thread_desktop(r: &Registry, pid: u32, thread: u32) -> u32 {
    r.processes.get(&pid).and_then(|e| e.thread_desktops.get(&thread).copied()).unwrap_or_else(|| process_desktop(r, pid))
}

/// Whether `handle` of process `pid` is a window station's or a desktop's.
pub fn is_object(pid: u32, handle: u32) -> bool {
    with(|r| r.objects.resolve(pid, handle).is_some())
}

/// The desktop process `pid` (and so its windows) is on.
pub fn desktop_of(pid: u32) -> u32 {
    if !any_alternate() {
        return DEFAULT_DESKTOP;
    }
    with(|r| process_desktop(r, pid))
}

/// Whether the windows of process `pid` are on the desktop shown: drawn,
/// and given the keyboard and the mouse.
pub fn shown(pid: u32) -> bool {
    if !any_alternate() {
        return true;
    }
    with(|r| process_desktop(r, pid) == r.objects.input)
}

/// The desktop CreateProcess's lpDesktop `name` names for a child of
/// `parent`: "WinSta\Desktop", or a desktop of the parent's window
/// station.
pub(crate) fn find(r: &Registry, parent: u32, name: &str) -> Option<u32> {
    match name.split_once('\\') {
        Some((station, desktop)) => {
            let station = r.objects.station_named(station)?;
            r.objects.desktop_named(station, desktop)
        }
        None => r.objects.desktop_named(process_station(r, parent), name),
    }
}

/// Whether SetThreadDesktop(`handle`) on `thread` would move it to
/// another desktop.
pub fn changes_desktop(ctx: &ApiContext, thread: u32, handle: u32) -> bool {
    let me = pid(ctx);
    with(|r| match r.objects.resolve(me, handle) {
        Some(Object::Desktop(id)) => id != thread_desktop(r, me, thread),
        _ => false,
    })
}

pub fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "GetProcessWindowStation" => 0,
        "SetProcessWindowStation" | "CloseWindowStation" | "GetThreadDesktop" | "SetThreadDesktop" | "CloseDesktop" | "SwitchDesktop" => 1,
        "EnumWindowStationsA" | "EnumWindowStationsW" => 2,
        "OpenWindowStationW" | "OpenWindowStationA" | "OpenInputDesktop" | "SetUserObjectSecurity" | "SetKernelObjectSecurity" | "EnumDesktopsA" | "EnumDesktopsW" => 3,
        "CreateWindowStationW" | "CreateWindowStationA" | "OpenDesktopW" | "OpenDesktopA" | "SetUserObjectInformationW" | "SetUserObjectInformationA" => 4,
        "GetUserObjectInformationW" | "GetUserObjectInformationA" | "GetUserObjectSecurity" | "GetKernelObjectSecurity" => 5,
        "CreateDesktopW" | "CreateDesktopA" => 6,
        "CreateDesktopExW" | "CreateDesktopExA" => 8,
        _ => return None,
    })
}

/// The name at `at`, whole: a 64-bit program's may be above 4 GiB with a
/// low half of 0, which is no NULL (#2028).
fn read_name(memory: &mut dyn GuestMemory, at: u64, wide: bool) -> Option<String> {
    if at == 0 {
        return None;
    }
    let name = if wide {
        String::from_utf16_lossy(&crate::win32::unicode::read_wstr_at(memory, at))
    } else {
        String::from_utf8_lossy(&crate::win32::read_cstr_at(memory, at)).into_owned()
    };
    (!name.is_empty()).then_some(name)
}

pub fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u64]) -> Option<ApiOutcome> {
    let count = arg_count(name)?;
    let p = |i: usize| args.get(i).copied().unwrap_or(0) as u32;
    // A pointer argument whole (`p` is for handles and values).
    let at = |i: usize| args.get(i).copied().unwrap_or(0);
    let ok = |value: u64| Some(ApiOutcome::wide(value, count));
    let fail = |code: u32| refuse(ctx, code, 0, count);
    let me = pid(ctx);
    let wide = name.ends_with('W');
    let thread = memory.current_thread();
    match name {
        // (procedure, its data) and (station, procedure, its data):
        // `desktop_enum` (#2261).
        "EnumWindowStationsA" | "EnumWindowStationsW" | "EnumDesktopsA" | "EnumDesktopsW" => {
            let desktops = name.starts_with("EnumDesktops");
            let (procedure, data) = if desktops { (at(1), at(2)) } else { (at(0), at(1)) };
            let station = if desktops && p(0) != 0 {
                match with(|r| r.objects.resolve(me, p(0))) {
                    Some(Object::Station(id)) => Some(id),
                    _ => return fail(ERROR_INVALID_HANDLE),
                }
            } else {
                None
            };
            if procedure == 0 {
                return fail(ERROR_INVALID_PARAMETER);
            }
            let names = with(|r| super::desktop_enum::names_of(r, station));
            ok(u64::from(super::desktop_enum::enumerate(ctx, memory, &names, wide, procedure, data)))
        }
        "GetProcessWindowStation" => ok(with(|r| {
            let station = process_station(r, me);
            r.objects.handle_of(me, Object::Station(station))
        }) as u64),
        "SetProcessWindowStation" => {
            let set = with(|r| match r.objects.resolve(me, p(0)) {
                Some(Object::Station(id)) => {
                    r.entry(me).station = Some(id);
                    true
                }
                _ => false,
            });
            if set {
                ok(1)
            } else {
                fail(ERROR_INVALID_HANDLE)
            }
        }
        "CreateWindowStationW" | "CreateWindowStationA" => {
            // (name, flags, access, security attributes)
            let name = read_name(memory, at(0), wide);
            let made = with(|r| {
                if let Some(id) = name.as_deref().and_then(|n| r.objects.station_named(n)) {
                    if p(1) & CWF_CREATE_ONLY != 0 {
                        return Err(ERROR_ALREADY_EXISTS);
                    }
                    return Ok((r.objects.open(me, Object::Station(id)), ERROR_ALREADY_EXISTS));
                }
                if name.as_deref().is_some_and(|n| n.contains('\\')) {
                    return Err(ERROR_INVALID_PARAMETER);
                }
                let id = r.objects.new_station(name.as_deref());
                Ok((r.objects.open(me, Object::Station(id)), 0))
            });
            match made {
                Ok((handle, error)) => {
                    super::changed();
                    set_error(ctx, error);
                    ok(handle as u64)
                }
                Err(code) => fail(code),
            }
        }
        "OpenWindowStationW" | "OpenWindowStationA" => {
            // (name, inherit, access)
            let name = read_name(memory, at(0), wide).unwrap_or_default();
            match with(|r| r.objects.station_named(&name).map(|id| r.objects.open(me, Object::Station(id)))) {
                Some(handle) => ok(handle as u64),
                None => fail(ERROR_FILE_NOT_FOUND),
            }
        }
        "CloseWindowStation" | "CloseDesktop" => {
            let closed = with(|r| {
                match r.objects.resolve(me, p(0)) {
                    Some(Object::Station(_)) if name == "CloseWindowStation" => {}
                    Some(Object::Desktop(_)) if name == "CloseDesktop" => {}
                    _ => return Err(ERROR_INVALID_HANDLE),
                };
                // A handle protected from close is no handle to close
                // (`gui2261b.c`, #2338).
                if super::desktop_handles::protected(r, me, p(0)) {
                    return Err(ERROR_INVALID_HANDLE);
                }
                // The window station or desktop in use stays open: the
                // process's own station's handle and its threads'
                // desktops' too (ERROR_BUSY, `gui2261b.c`).
                if super::desktop_handles::in_use(r, me, p(0)) {
                    return Err(ERROR_BUSY);
                }
                r.objects.close(me, p(0));
                Ok(())
            });
            match closed {
                Ok(()) => ok(1),
                Err(code) => fail(code),
            }
        }
        "GetThreadDesktop" => {
            // (thread id): this process's threads. One that ended or
            // never was is on none (#873): 0, the last error as it was.
            if crate::win32::user::no_such_thread(ctx, p(0), thread) {
                return ok(0);
            }
            let thread = if p(0) == 0 { thread } else { p(0) };
            ok(with(|r| {
                let desktop = thread_desktop(r, me, thread);
                r.objects.handle_of(me, Object::Desktop(desktop))
            }) as u64)
        }
        "SetThreadDesktop" => {
            let set = with(|r| match r.objects.resolve(me, p(0)) {
                Some(Object::Desktop(id)) => {
                    r.entry(me).thread_desktops.insert(thread, id);
                    true
                }
                _ => false,
            });
            if set {
                ok(1)
            } else {
                fail(ERROR_INVALID_HANDLE)
            }
        }
        "CreateDesktopW" | "CreateDesktopA" | "CreateDesktopExW" | "CreateDesktopExA" => {
            // (name, device, mode, flags, access, security attributes[,
            //  heap size, reserved]): on this process's window station.
            let Some(name) = read_name(memory, at(0), wide).filter(|n| !n.contains('\\')) else {
                return fail(ERROR_INVALID_PARAMETER);
            };
            let (handle, existed) = with(|r| {
                let station = process_station(r, me);
                let (id, existed) = match r.objects.desktop_named(station, &name) {
                    Some(id) => (id, true),
                    None => (r.objects.new_desktop(station, &name), false),
                };
                (r.objects.open(me, Object::Desktop(id)), existed)
            });
            super::changed();
            set_error(ctx, if existed { ERROR_ALREADY_EXISTS } else { 0 });
            ok(handle as u64)
        }
        "OpenDesktopW" | "OpenDesktopA" => {
            // (name, flags, inherit, access): on this process's window
            // station.
            let name = read_name(memory, at(0), wide).unwrap_or_default();
            let opened = with(|r| {
                let station = process_station(r, me);
                r.objects.desktop_named(station, &name).map(|id| r.objects.open(me, Object::Desktop(id)))
            });
            match opened {
                Some(handle) => ok(handle as u64),
                None => fail(ERROR_FILE_NOT_FOUND),
            }
        }
        "OpenInputDesktop" => ok(with(|r| {
            let input = r.objects.input;
            r.objects.open(me, Object::Desktop(input))
        }) as u64),
        "SwitchDesktop" => {
            // Only WinSta0's desktops can be shown.
            let switched = with(|r| match r.objects.resolve(me, p(0)) {
                Some(Object::Desktop(id)) => {
                    let station = r.objects.desktops.get(&id).map_or(0, |d| d.station);
                    if !r.objects.stations.get(&station).is_some_and(|s| s.interactive) {
                        return Err(ERROR_ACCESS_DENIED);
                    }
                    r.objects.input = id;
                    Ok(id)
                }
                _ => Err(ERROR_INVALID_HANDLE),
            });
            match switched {
                Ok(id) => {
                    if id != DEFAULT_DESKTOP {
                        mark_alternate();
                    }
                    super::changed();
                    ok(1)
                }
                Err(code) => fail(code),
            }
        }
        "GetUserObjectInformationW" | "GetUserObjectInformationA" => {
            // (object, index, buffer, length, &needed)
            if p(1) == timerproc::UOI_TIMERPROC_EXCEPTION_SUPPRESSION {
                return timerproc::get_suppression(memory, p(0), at(4)).map_or_else(|| ok(0), fail);
            }
            let Some(object) = with(|r| r.objects.resolve(me, p(0))) else {
                return fail(ERROR_INVALID_HANDLE);
            };
            let bytes = match information(object, p(1), me, wide) {
                Some(bytes) => bytes,
                None => return fail(ERROR_INVALID_PARAMETER),
            };
            if at(4) != 0 {
                let _ = memory.write_u32_at(at(4), bytes.len() as u32);
            }
            if p(3) < bytes.len() as u32 {
                return fail(ERROR_INSUFFICIENT_BUFFER);
            }
            let _ = memory.write_bytes_at(at(2), &bytes);
            ok(1)
        }
        "SetUserObjectInformationW" | "SetUserObjectInformationA" => {
            // (object, index, buffer, length)
            if p(1) == timerproc::UOI_TIMERPROC_EXCEPTION_SUPPRESSION {
                return match timerproc::set_suppression(ctx, memory, p(0), at(2), p(3)) {
                    Ok(()) => ok(1),
                    Err(code) => fail(code),
                };
            }
            if with(|r| r.objects.resolve(me, p(0))).is_none() {
                return fail(ERROR_INVALID_HANDLE);
            }
            ok(1)
        }
        "GetUserObjectSecurity" | "GetKernelObjectSecurity" => {
            // (object, information (a pointer to it for the user object
            // function), descriptor, length, &needed)
            // (Kernel objects of other kinds, files and keys get the
            // descriptor GetSecurityInfo gives them, #452.)
            let object = with(|r| r.objects.resolve(me, p(0)));
            if object.is_none() && name == "GetUserObjectSecurity" {
                return fail(ERROR_INVALID_HANDLE);
            }
            let information = if name == "GetUserObjectSecurity" { memory.read_u32_at(at(1)).unwrap_or(0) } else { p(1) };
            let bytes = if object.is_some() {
                descriptor(ctx, information)
            } else if crate::win32::security::tokaccess::lacks(ctx, p(0), 0x0002_0000) {
                // A token's handle without READ_CONTROL (#2335).
                return fail(ERROR_ACCESS_DENIED);
            } else if crate::win32::security::api::unnamed_event(ctx, p(0)) {
                // An event with no name has no owner, group or DACL
                // (pipeimp2210.c, #2335).
                crate::win32::security::descriptor::self_relative(None, None, None)
            } else {
                use crate::win32::security::api;
                api::shown_descriptor(ctx, api::any_handle_object(ctx, p(0)).as_ref(), information)
            };
            if at(4) != 0 {
                let _ = memory.write_u32_at(at(4), bytes.len() as u32);
            }
            if p(3) < bytes.len() as u32 {
                return fail(ERROR_INSUFFICIENT_BUFFER);
            }
            let _ = memory.write_bytes_at(at(2), &bytes);
            ok(1)
        }
        "SetUserObjectSecurity" | "SetKernelObjectSecurity" => {
            if with(|r| r.objects.resolve(me, p(0))).is_none() {
                if name == "SetUserObjectSecurity" {
                    return fail(ERROR_INVALID_HANDLE);
                }
                // Another kernel object's, a file's or a key's: kept by
                // security::api (#452).
                return None;
            }
            ok(1)
        }
        _ => None,
    }
}

/// A window station's or desktop's security: its owner and group are
/// the user's, with a DACL that lets everyone in (OTW's window stations
/// and desktops are kept apart by the checks above, not by access to
/// them).
fn descriptor(ctx: &ApiContext, information: u32) -> Vec<u8> {
    use crate::win32::security::descriptor::{self, DACL_SECURITY_INFORMATION, GROUP_SECURITY_INFORMATION, OWNER_SECURITY_INFORMATION};
    let user = ctx.shared.borrow().token.user.sid.clone();
    let group = crate::win32::security::sid::primary_group(&user);
    let owner = (information & OWNER_SECURITY_INFORMATION != 0).then_some(&user);
    let group = (information & GROUP_SECURITY_INFORMATION != 0).then_some(&group);
    let dacl: Option<&[u8]> = (information & DACL_SECURITY_INFORMATION != 0).then_some(&[]);
    descriptor::self_relative(owner, group, dacl)
}

/// GetUserObjectInformation's answer for `index` (None: not one there is).
fn information(object: Object, index: u32, me: u32, wide: bool) -> Option<Vec<u8>> {
    let text = |text: &str| -> Vec<u8> {
        if wide {
            text.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect()
        } else {
            text.bytes().chain([0]).collect()
        }
    };
    const UOI_FLAGS: u32 = 1;
    const UOI_NAME: u32 = 2;
    const UOI_TYPE: u32 = 3;
    const UOI_USER_SID: u32 = 4;
    const UOI_HEAPSIZE: u32 = 5;
    const UOI_IO: u32 = 6;
    let _ = me;
    Some(match index {
        UOI_FLAGS => {
            // USEROBJECTFLAGS: inherit, reserved, flags (WSF_VISIBLE for
            // the window station shown; DF_ALLOWOTHERACCOUNTHOOK for the
            // user's desktop).
            match object {
                Object::Station(DEFAULT_STATION) | Object::Desktop(DEFAULT_DESKTOP) => vec![1, 0, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0],
                _ => vec![0; 12],
            }
        }
        UOI_NAME => text(&with(|r| r.objects.name(object))),
        UOI_TYPE => text(match object {
            Object::Station(_) => "WindowStation",
            Object::Desktop(_) => "Desktop",
        }),
        // No user is logged on to it: no SID.
        UOI_USER_SID => Vec::new(),
        UOI_HEAPSIZE => match object {
            Object::Desktop(_) => 20480u32.to_le_bytes().to_vec(),
            Object::Station(_) => return None,
        },
        UOI_IO => {
            let input = with(|r| match object {
                Object::Desktop(id) => r.objects.input == id,
                Object::Station(id) => r.objects.stations.get(&id).is_some_and(|s| s.interactive),
            });
            u32::from(input).to_le_bytes().to_vec()
        }
        _ => return None,
    })
}

#[cfg(test)]
#[path = "desktop_high_tests.rs"]
mod high_tests;
