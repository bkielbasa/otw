//! The functions programs list processes with, for 32- and 64-bit
//! programs alike (arguments in full width): PSAPI's `EnumProcesses`,
//! `GetModuleFileNameEx`, `GetModuleBaseName`, `GetProcessImageFileName`,
//! `EnumProcessModules`, `GetProcessMemoryInfo`; toolhelp's snapshots
//! (`Process32*`, `Thread32*`, `Module32*`); `QueryFullProcessImageName`,
//! `GetProcessTimes`, `GetSystemTimes`, `GetProcessHandleCount`;
//! `NtQuerySystemInformation` (the process list and the processors' and
//! memory's figures); `IsHungAppWindow`.
//!
//! Besides OTW's processes there are the two of the system itself, as on
//! Windows: the System Idle Process (0), whose time is the processors'
//! idle time, and System (4).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::{describe, find, now, put, snapshot, Info, Module};
use crate::platform::load;
use crate::win32::{clock, ApiContext, ApiOutcome, GuestMemory, GuestMemoryAt};

const ERROR_ACCESS_DENIED: u32 = 5;
const ERROR_INVALID_HANDLE: u32 = 6;
const ERROR_BAD_LENGTH: u32 = 24;
const ERROR_INVALID_PARAMETER: u32 = 87;
const ERROR_INSUFFICIENT_BUFFER: u32 = 122;
const ERROR_NO_MORE_FILES: u32 = 18;
const ERROR_PARTIAL_COPY: u32 = 299;
/// All ones, as a 64-bit program compares it (#1914).
const INVALID_HANDLE_VALUE: u64 = crate::win32::ipc::INVALID_HANDLE_VALUE;
/// How many toolhelp snapshots a process keeps open before the oldest
/// goes (Windows keeps them all; this guards against a program that never
/// closes one).
pub const MAX_SNAPSHOTS: usize = 64;

const STATUS_SUCCESS: u64 = 0;
const STATUS_NOT_IMPLEMENTED: u64 = 0xC000_0002;
const STATUS_INFO_LENGTH_MISMATCH: u64 = 0xC000_0004;

const TH32CS_SNAPPROCESS: u32 = 0x2;
const TH32CS_SNAPTHREAD: u32 = 0x4;
const TH32CS_SNAPMODULE: u32 = 0x8;
const TH32CS_SNAPMODULE32: u32 = 0x10;

/// The System Idle Process and System.
pub const IDLE_PID: u32 = 0;
pub const SYSTEM_PID: u32 = 4;

pub fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "IsHungAppWindow" | "EmptyWorkingSet" | "K32EmptyWorkingSet" | "InitializeProcessForWsWatch" | "K32InitializeProcessForWsWatch" => 1,
        "EnumDeviceDrivers" | "K32EnumDeviceDrivers" | "GetDeviceDriverBaseNameW" | "GetDeviceDriverBaseNameA" | "K32GetDeviceDriverBaseNameW"
        | "K32GetDeviceDriverBaseNameA" | "GetDeviceDriverFileNameW" | "GetDeviceDriverFileNameA" | "K32GetDeviceDriverFileNameW"
        | "K32GetDeviceDriverFileNameA" => 3,
        "GetModuleInformation" | "K32GetModuleInformation" => 4,
        "CreateToolhelp32Snapshot" | "Process32First" | "Process32Next" | "Process32FirstW" | "Process32NextW" | "Thread32First" | "Thread32Next"
        | "Module32First" | "Module32Next" | "Module32FirstW" | "Module32NextW" | "GetProcessHandleCount" => 2,
        "EnumProcesses" | "K32EnumProcesses" | "GetProcessMemoryInfo" | "K32GetProcessMemoryInfo" | "GetSystemTimes" | "GetProcessImageFileNameW"
        | "GetProcessImageFileNameA" | "K32GetProcessImageFileNameW" | "K32GetProcessImageFileNameA" => 3,
        "GetModuleFileNameExW" | "GetModuleFileNameExA" | "K32GetModuleFileNameExW" | "K32GetModuleFileNameExA" | "GetModuleBaseNameW"
        | "GetModuleBaseNameA" | "K32GetModuleBaseNameW" | "K32GetModuleBaseNameA" | "QueryFullProcessImageNameW" | "QueryFullProcessImageNameA"
        | "EnumProcessModules" | "K32EnumProcessModules" | "NtQuerySystemInformation" | "ZwQuerySystemInformation"
        | "RtlGetNativeSystemInformation" | "GetMappedFileNameW" | "GetMappedFileNameA" | "K32GetMappedFileNameW" | "K32GetMappedFileNameA" => 4,
        "GetProcessTimes" | "EnumProcessModulesEx" | "K32EnumProcessModulesEx" => 5,
        _ => return super::priority::arg_count(name).or_else(|| super::affinity::arg_count(name)),
    })
}

/// A toolhelp snapshot: what was running when it was made, and how far
/// each list has been read.
#[derive(Clone, Debug, Default)]
pub struct Snapshot {
    pub processes: Vec<Info>,
    /// (thread, its process).
    pub threads: Vec<(u32, u32)>,
    /// (process, module).
    pub modules: Vec<(u32, Module)>,
    next: [usize; 3],
    /// Its place in the order the process made its snapshots (#1490).
    made: u64,
}

/// A module's handle as the program is told it, whichever base of a
/// program mapped twice it is (#1470).
fn public_module(ctx: &ApiContext, memory: &mut dyn GuestMemory, handle: u64) -> u64 {
    u32::try_from(handle).map_or(handle, |base| crate::win32::vmem::images::public_address(ctx, memory, base))
}

fn set_error(ctx: &ApiContext, code: u32) {
    ctx.shared.borrow_mut().last_error = code;
}

fn fail(ctx: &ApiContext, code: u32) -> u64 {
    set_error(ctx, code);
    0
}

/// The process a handle names: this one for its pseudo-handle.
fn target(ctx: &ApiContext, handle: u64) -> Option<u32> {
    if handle as u32 == u32::MAX {
        return Some(ctx.shared.borrow().pid);
    }
    crate::win32::sync::process_id(ctx, handle as u32)
}

/// This process as it is now (and so in the table).
fn own(ctx: &ApiContext, memory: &mut dyn GuestMemory) -> Info {
    let info = describe(ctx, memory);
    put(info.clone());
    info
}

/// What process `pid` last told of itself, its memory's figures with it
/// (this one: as it is now).
fn info_with_memory(ctx: &ApiContext, memory: &mut dyn GuestMemory, pid: u32) -> Option<Info> {
    if pid == ctx.shared.borrow().pid {
        return Some(own(ctx, memory));
    }
    info_of(ctx, memory, pid)
}

/// What process `pid` last told of itself (this one: as it is now, but its
/// memory's figures, which are 0: `describe_but_memory`).
pub(in crate::win32) fn info_of(ctx: &ApiContext, memory: &mut dyn GuestMemory, pid: u32) -> Option<Info> {
    if pid == ctx.shared.borrow().pid {
        return Some(super::describe_but_memory(ctx, memory));
    }
    match pid {
        IDLE_PID | SYSTEM_PID => Some(system_process(pid)),
        _ => find(pid),
    }
}

/// The DLL OTW provides with the handle `handle`: not among the modules a
/// process tells of, but every program has it (#2545). The handle and the
/// system folder are this process's, so only for a process of its width.
fn system_dll(ctx: &ApiContext, info: &Info, handle: u64) -> Option<Module> {
    if handle >> 32 != 0 || info.pid == IDLE_PID || info.pid == SYSTEM_PID || info.x64 != ctx.shared.borrow().x64 {
        return None;
    }
    let name = crate::win32::kernel32::process_module_name(ctx, handle as u32)?;
    let path = String::from_utf8_lossy(&crate::win32::kernel32::module_path(ctx, handle as u32)).into_owned();
    Some(Module { name: name.into(), path, base: handle, size: 0 })
}

/// The System Idle Process or System.
pub fn system_process(pid: u32) -> Info {
    let mut system = crate::win32::security::Token::legacy();
    system.user.name = "SYSTEM".into();
    system.user.sid = crate::win32::security::Sid::new(5, &[18]);
    system.user.profile = Some(String::new());
    let threads = if pid == IDLE_PID { (0..load::cpu_count() as u32).collect() } else { vec![8] };
    Info {
        pid,
        path: if pid == IDLE_PID { "System Idle Process".into() } else { "System".into() },
        token: system,
        x64: true,
        created: clock::now_us() - load::uptime_us() as i64,
        threads,
        ..Info::default()
    }
}

/// Every process, the system's two first, as each last told of itself
/// (this one as it is now).
pub fn all(ctx: &ApiContext, memory: &mut dyn GuestMemory) -> Vec<Info> {
    own(ctx, memory);
    let mut list = vec![system_process(IDLE_PID), system_process(SYSTEM_PID)];
    list.extend(snapshot());
    list
}

/// The time process `info` spent on the processors (user, kernel), in
/// 100 ns units.
pub fn times(info: &Info) -> (u64, u64) {
    if info.pid == IDLE_PID {
        let idle = load::cpu_times().map_or(0, |(all, _)| all.idle);
        return (0, idle * 10);
    }
    load::process_times(info.pid).map_or((0, 0), |(user, kernel)| (user * 10, kernel * 10))
}

/// The machine's figures since start: idle, kernel (with idle, as
/// Windows counts it) and user time, in 100 ns units; then each CPU's.
pub fn system_times() -> ((u64, u64, u64), Vec<(u64, u64, u64)>) {
    let tuple = |t: load::CpuTimes| (t.idle * 10, (t.idle + t.kernel) * 10, t.user * 10);
    match load::cpu_times() {
        Some((all, each)) => (tuple(all), each.into_iter().map(tuple).collect()),
        None => {
            // No count kept (the Linux runner): all the time idle.
            let cpus = load::cpu_count() as u64;
            let up = load::uptime_us();
            let one = load::CpuTimes { idle: up, ..Default::default() };
            (tuple(load::CpuTimes { idle: up * cpus, ..Default::default() }), (0..cpus).map(|_| tuple(one)).collect())
        }
    }
}

/// The NT path of a program (`\Device\HarddiskVolume1\...`).
pub(crate) fn device_path(path: &str) -> String {
    match path.as_bytes() {
        // (The device QueryDosDevice gives the drive, #1410.)
        [drive, b':', ..] => format!("{}{}", crate::win32::crt::volume_device(*drive), &path[2..]),
        _ => path.to_string(),
    }
}

/// A name's length in the units a W (UTF-16) or A function counts. An A
/// function gives a file or program name in the ANSI code page, a
/// character it lacks as its best fit (ż as 'z' in 1252) or '?', as
/// Windows converts it (RtlUnicodeToMultiByteN, #716).
fn text_units(text: &str, wide: bool) -> u32 {
    if wide {
        text.encode_utf16().count() as u32
    } else {
        crate::win32::unicode::string_to_cp(text).len() as u32
    }
}

/// `text` in the ANSI code page without best fits: a character the code
/// page lacks is '?' (WideCharToMultiByte with WC_NO_BEST_FIT_CHARS),
/// as QueryFullProcessImageNameA gives a path (#824).
fn no_best_fit(text: &str) -> Vec<u8> {
    let units: Vec<u16> = text.encode_utf16().collect();
    let flags = crate::win32::unicode::WC_NO_BEST_FIT_CHARS;
    crate::win32::unicode::wide_to_multibyte(crate::win32::unicode::ACP, flags, &units, None).map(|(bytes, _)| bytes).unwrap_or_default()
}

/// Write `text` into a buffer of `room` characters, cut to fit and
/// terminated (an A function's in the code page, `text_units`); returns
/// the characters written (without the zero).
fn write_cut(memory: &mut dyn GuestMemory, va: u64, room: u32, text: &str, wide: bool) -> u32 {
    if room == 0 || va == 0 {
        return 0;
    }
    // (At the whole address: a 64-bit program's buffer may be above
    // 4 GiB, #2007.)
    if wide {
        let mut units: Vec<u16> = text.encode_utf16().collect();
        units.truncate(room as usize - 1);
        crate::win32::unicode::write_wide_at(memory, va, &units, true);
        units.len() as u32
    } else {
        let mut bytes = crate::win32::unicode::string_to_cp(text);
        bytes.truncate(room as usize - 1);
        let n = bytes.len() as u32;
        bytes.push(0);
        let _ = memory.write_bytes_at(va, &bytes);
        n
    }
}

/// A fixed-size text field (`szExeFile`): cut to fit, zeros after (an A
/// structure's in the code page, `text_units`).
fn field(text: &str, chars: usize, wide: bool) -> Vec<u8> {
    let mut out = Vec::with_capacity(chars * if wide { 2 } else { 1 });
    if wide {
        let units: Vec<u16> = text.encode_utf16().take(chars - 1).collect();
        for unit in units {
            out.extend_from_slice(&unit.to_le_bytes());
        }
        out.resize(chars * 2, 0);
    } else {
        let mut bytes = crate::win32::unicode::string_to_cp(text);
        bytes.truncate(chars - 1);
        out.extend(bytes);
        out.resize(chars, 0);
    }
    out
}

/// Bytes of a structure laid out as the process's C compiler lays it out
/// (`ptr`: 4 or 8).
struct Layout {
    bytes: Vec<u8>,
    ptr: usize,
}

impl Layout {
    fn new(ptr: u32) -> Self {
        Self { bytes: Vec::new(), ptr: ptr as usize }
    }
    fn align(&mut self, to: usize) {
        while self.bytes.len() % to != 0 {
            self.bytes.push(0);
        }
    }
    fn u16(&mut self, v: u16) -> &mut Self {
        self.align(2);
        self.bytes.extend_from_slice(&v.to_le_bytes());
        self
    }
    fn u32(&mut self, v: u32) -> &mut Self {
        self.align(4);
        self.bytes.extend_from_slice(&v.to_le_bytes());
        self
    }
    fn u64(&mut self, v: u64) -> &mut Self {
        self.align(8);
        self.bytes.extend_from_slice(&v.to_le_bytes());
        self
    }
    fn ptr(&mut self, v: u64) -> &mut Self {
        self.align(self.ptr);
        self.bytes.extend_from_slice(&v.to_le_bytes()[..self.ptr]);
        self
    }
    fn raw(&mut self, b: &[u8]) -> &mut Self {
        self.bytes.extend_from_slice(b);
        self
    }
    /// The structure's size: a multiple of its largest member.
    fn end(&mut self, largest: usize) -> Vec<u8> {
        self.align(largest);
        core::mem::take(&mut self.bytes)
    }
}

pub fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u64]) -> Option<ApiOutcome> {
    let count = arg_count(name)?;
    // (A process's priority class, #1853.)
    if let Some(outcome) = super::priority::call(ctx, memory, name, args) {
        return Some(outcome);
    }
    // (Its processors, #2588.)
    if let Some(outcome) = super::affinity::call(ctx, memory, name, args) {
        return Some(outcome);
    }
    let mut a = args.to_vec();
    a.resize(count.max(args.len()), 0);
    let value = run(ctx, memory, name, &a)?;
    Some(ApiOutcome::wide(value, count))
}

fn run(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &[u64]) -> Option<u64> {
    let p = |i: usize| a[i] as u32;
    let size = memory.ptr_size();
    let wide = name.ends_with('W');
    Some(match name {
        // (ids, bytes, &bytes returned)
        "EnumProcesses" | "K32EnumProcesses" => {
            let ids: Vec<u32> = all(ctx, memory).iter().map(|i| i.pid).collect();
            let room = (p(1) / 4) as usize;
            let mut bytes = Vec::new();
            for id in ids.iter().take(room) {
                bytes.extend_from_slice(&id.to_le_bytes());
            }
            let _ = memory.write_bytes_at(a[0], &bytes);
            let _ = memory.write_u32_at(a[2], bytes.len() as u32);
            1
        }
        // (flags, process)
        "CreateToolhelp32Snapshot" => {
            let flags = p(0);
            let mut snap = Snapshot::default();
            let list = all(ctx, memory);
            if flags & TH32CS_SNAPPROCESS != 0 {
                snap.processes = list.clone();
            }
            if flags & TH32CS_SNAPTHREAD != 0 {
                for info in &list {
                    snap.threads.extend(info.threads.iter().map(|&t| (t, info.pid)));
                }
            }
            if flags & (TH32CS_SNAPMODULE | TH32CS_SNAPMODULE32) != 0 {
                let pid = if p(1) == 0 { ctx.shared.borrow().pid } else { p(1) };
                let Some(info) = list.iter().find(|i| i.pid == pid).filter(|i| i.pid != IDLE_PID && i.pid != SYSTEM_PID) else {
                    set_error(ctx, ERROR_INVALID_PARAMETER);
                    return Some(INVALID_HANDLE_VALUE);
                };
                if !super::may_end(&ctx.shared.borrow().token, &info.token) {
                    set_error(ctx, ERROR_ACCESS_DENIED);
                    return Some(INVALID_HANDLE_VALUE);
                }
                // A 64-bit program asking only for 32-bit modules of
                // another 64-bit one gets none.
                let only32 = flags & TH32CS_SNAPMODULE == 0;
                if !(only32 && info.x64) {
                    snap.modules = info.modules.iter().map(|m| (pid, m.clone())).collect();
                }
            }
            let mut shared = ctx.shared.borrow_mut();
            let Some(handle) = shared.alloc_kernel_handle() else {
                // Every handle value in use (#1466).
                return Some(INVALID_HANDLE_VALUE);
            };
            // (The oldest snapshot nobody closed goes when there are many:
            // CloseHandle frees one, so only a program that never closes
            // them meets this. The oldest made, not the lowest value,
            // which since values are handed out again (#1466) may be a
            // snapshot just made: #1490.)
            if shared.procs.snapshots.len() >= MAX_SNAPSHOTS {
                let oldest = shared.procs.snapshots.iter().min_by_key(|&(&handle, snap)| (snap.borrow().made, handle)).map(|(&handle, _)| handle);
                if let Some(oldest) = oldest {
                    shared.procs.snapshots.remove(&oldest);
                }
            }
            shared.procs.snapshots_made += 1;
            snap.made = shared.procs.snapshots_made;
            shared.procs.snapshots.insert(handle, std::rc::Rc::new(std::cell::RefCell::new(snap)));
            handle as u64
        }
        // (snapshot, &PROCESSENTRY32)
        "Process32First" | "Process32Next" | "Process32FirstW" | "Process32NextW" => {
            let first = name.contains("First");
            let Some(info) = next(ctx, p(0), 0, first, |s, i| s.processes.get(i).cloned()) else {
                return Some(0);
            };
            let entry = process_entry(&info, size, wide);
            let given = memory.read_u32_at(a[1]).unwrap_or(0);
            if (given as usize) < entry.len() - if wide { 520 } else { 260 } + 2 {
                return Some(fail(ctx, ERROR_BAD_LENGTH));
            }
            let _ = memory.write_bytes_at(a[1], &entry[..entry.len().min(given as usize)]);
            1
        }
        "Thread32First" | "Thread32Next" => {
            let first = name.contains("First");
            let Some((thread, owner)) = next(ctx, p(0), 1, first, |s, i| s.threads.get(i).copied()) else {
                return Some(0);
            };
            let mut l = Layout::new(size);
            l.u32(28).u32(0).u32(thread).u32(owner).u32(8).u32(0).u32(0);
            let _ = memory.write_bytes_at(a[1], &l.end(4));
            1
        }
        "Module32First" | "Module32Next" | "Module32FirstW" | "Module32NextW" => {
            let first = name.contains("First");
            let Some((pid, module)) = next(ctx, p(0), 2, first, |s, i| s.modules.get(i).cloned()) else {
                return Some(0);
            };
            let mut l = Layout::new(size);
            let total = match (size, wide) {
                (4, false) => 548,
                (4, true) => 1064,
                (_, false) => 568,
                (_, true) => 1080,
            };
            l.u32(total).u32(1).u32(pid).u32(0xFFFF).u32(0xFFFF).ptr(module.base).u32(module.size).ptr(module.base);
            l.raw(&field(&module.name, 256, wide)).raw(&field(&module.path, 260, wide));
            let _ = memory.write_bytes_at(a[1], &l.end(size as usize));
            1
        }
        // (process, module, buffer, characters)
        "GetModuleFileNameExW" | "GetModuleFileNameExA" | "K32GetModuleFileNameExW" | "K32GetModuleFileNameExA" | "GetModuleBaseNameW"
        | "GetModuleBaseNameA" | "K32GetModuleBaseNameW" | "K32GetModuleBaseNameA" => {
            let Some(info) = target(ctx, a[0]).and_then(|pid| info_of(ctx, memory, pid)) else {
                return Some(fail(ctx, ERROR_INVALID_HANDLE));
            };
            // (A program mapped twice by either of its bases, #1470.)
            let public = public_module(ctx, memory, a[1]);
            let named = |m: &&super::Module| m.base == a[1] || m.base == public;
            let module = if a[1] == 0 { info.modules.first() } else { info.modules.iter().find(named) };
            let Some(module) = module.cloned().or_else(|| system_dll(ctx, &info, a[1])) else {
                return Some(fail(ctx, ERROR_INVALID_HANDLE));
            };
            let text = if name.contains("BaseName") { module.name } else { module.path };
            let written = write_cut(memory, a[2], p(3), &text, wide);
            if text_units(&text, wide) >= p(3) {
                set_error(ctx, ERROR_INSUFFICIENT_BUFFER);
            }
            written as u64
        }
        // (process, address, buffer, characters): the NT path of the file
        // a view or a loaded image at `address` shows (#1378, #1410,
        // `vq1378.c`, `view1409.c`): its length; cut to fit with a NUL,
        // the buffer's length and ERROR_INSUFFICIENT_BUFFER (a buffer of
        // 0: nothing written); otherwise 0 and the status's error
        // (`mapped_name::win32_error`). Of this process or another.
        "GetMappedFileNameW" | "GetMappedFileNameA" | "K32GetMappedFileNameW" | "K32GetMappedFileNameA" => {
            use crate::win32::vmem::mapped_name;
            let text = match mapped_name::of_process(ctx, memory, a[0], a[1]) {
                Ok(text) => text,
                Err(status) => return Some(fail(ctx, mapped_name::win32_error(status))),
            };
            let written = write_cut(memory, a[2], p(3), &text, wide);
            if text_units(&text, wide) >= p(3) {
                set_error(ctx, ERROR_INSUFFICIENT_BUFFER);
                return Some(u64::from(p(3)));
            }
            u64::from(written)
        }
        // (process, buffer, characters): the NT path.
        "GetProcessImageFileNameW" | "GetProcessImageFileNameA" | "K32GetProcessImageFileNameW" | "K32GetProcessImageFileNameA" => {
            let Some(info) = target(ctx, a[0]).and_then(|pid| info_of(ctx, memory, pid)) else {
                return Some(fail(ctx, ERROR_INVALID_HANDLE));
            };
            let text = device_path(&info.path);
            if text_units(&text, wide) >= p(2) {
                return Some(fail(ctx, ERROR_INSUFFICIENT_BUFFER));
            }
            write_cut(memory, a[1], p(2), &text, wide) as u64
        }
        // (process, flags, buffer, &characters)
        "QueryFullProcessImageNameW" | "QueryFullProcessImageNameA" => {
            let Some(info) = target(ctx, a[0]).and_then(|pid| info_of(ctx, memory, pid)) else {
                return Some(fail(ctx, ERROR_INVALID_HANDLE));
            };
            let text = if p(1) & 1 != 0 { device_path(&info.path) } else { info.path.clone() };
            // (The buffer and the count whole, #2007.)
            let room = memory.read_u32_at(a[3]).unwrap_or(0);
            if !wide {
                // The A function converts without best fit, unlike the
                // other A functions here: what the code page lacks is '?'
                // (Windows Server 2022 and 2025, #824).
                let mut bytes = no_best_fit(&text);
                if bytes.len() as u32 >= room {
                    return Some(fail(ctx, ERROR_INSUFFICIENT_BUFFER));
                }
                let units = bytes.len() as u32;
                bytes.push(0);
                let _ = memory.write_bytes_at(a[2], &bytes);
                let _ = memory.write_u32_at(a[3], units);
                return Some(1);
            }
            let units = text_units(&text, wide);
            if units >= room {
                return Some(fail(ctx, ERROR_INSUFFICIENT_BUFFER));
            }
            write_cut(memory, a[2], room, &text, wide);
            let _ = memory.write_u32_at(a[3], units);
            1
        }
        // (process, &MODULEINFO, bytes): the module's base, size and entry
        // point; a buffer too small is ERROR_INSUFFICIENT_BUFFER, a
        // process or module there is not ERROR_INVALID_HANDLE
        // (`psapi1850.c`). WinSCP's JCL looks it up at start (#1850).
        "GetModuleInformation" | "K32GetModuleInformation" => {
            let Some(pid) = target(ctx, a[0]) else {
                return Some(fail(ctx, ERROR_INVALID_HANDLE));
            };
            let Some(info) = info_of(ctx, memory, pid) else {
                return Some(fail(ctx, ERROR_INVALID_HANDLE));
            };
            let public = public_module(ctx, memory, a[1]);
            let named = |m: &&super::Module| m.base == a[1] || m.base == public;
            let module = if a[1] == 0 { info.modules.first() } else { info.modules.iter().find(named) };
            let Some(module) = module.cloned() else {
                return Some(fail(ctx, ERROR_INVALID_HANDLE));
            };
            if p(3) < 3 * size {
                return Some(fail(ctx, ERROR_INSUFFICIENT_BUFFER));
            }
            // The entry point from the image's own headers, where this
            // process can read them.
            let mut entry = 0;
            if pid == ctx.shared.borrow().pid {
                let base = crate::win32::vmem::images::internal_address(ctx, memory, module.base);
                let headers = base.wrapping_add(memory.read_u32(base + 0x3C).unwrap_or(0));
                let at = memory.read_u32(headers + 0x28).unwrap_or(0);
                if memory.read_u32(headers) == Some(0x4550) && at != 0 {
                    entry = module.base + u64::from(at);
                }
            }
            let _ = memory.write_ptr_at(a[2], module.base);
            let _ = memory.write_u32_at(a[2] + u64::from(size), module.size);
            let _ = memory.write_ptr_at(a[2] + u64::from(2 * size), entry);
            1
        }
        // (bases, bytes, &needed): the kernel's drivers. OTW loads no
        // drivers: none (Windows lists ntoskrnl.exe, hal.dll and the
        // others, each base an address, `psapi1850.c`).
        "EnumDeviceDrivers" | "K32EnumDeviceDrivers" => {
            let _ = memory.write_u32_at(a[2], 0);
            1
        }
        // (base, buffer, characters): of no driver, as Windows answers an
        // address that is none: 0, ERROR_INVALID_HANDLE.
        "GetDeviceDriverBaseNameW" | "GetDeviceDriverBaseNameA" | "K32GetDeviceDriverBaseNameW" | "K32GetDeviceDriverBaseNameA"
        | "GetDeviceDriverFileNameW" | "GetDeviceDriverFileNameA" | "K32GetDeviceDriverFileNameW" | "K32GetDeviceDriverFileNameA" => {
            fail(ctx, ERROR_INVALID_HANDLE)
        }
        // (process): nothing to trim or watch; TRUE of a process.
        "EmptyWorkingSet" | "K32EmptyWorkingSet" | "InitializeProcessForWsWatch" | "K32InitializeProcessForWsWatch" => {
            if target(ctx, a[0]).is_none() {
                return Some(fail(ctx, ERROR_INVALID_HANDLE));
            }
            1
        }
        // (process, modules, bytes, &needed[, filter])
        "EnumProcessModules" | "K32EnumProcessModules" | "EnumProcessModulesEx" | "K32EnumProcessModulesEx" => {
            let Some(info) = target(ctx, a[0]).and_then(|pid| info_of(ctx, memory, pid)) else {
                return Some(fail(ctx, ERROR_INVALID_HANDLE));
            };
            if info.modules.is_empty() {
                return Some(fail(ctx, ERROR_PARTIAL_COPY));
            }
            let needed = info.modules.len() as u32 * size;
            let room = (p(2) / size) as usize;
            // (The array and the count whole: #1919.)
            for (index, module) in info.modules.iter().take(room).enumerate() {
                let _ = memory.write_ptr_at(a[1] + index as u64 * u64::from(size), module.base);
            }
            let _ = memory.write_u32_at(a[3], needed);
            1
        }
        // (process, counters, size)
        "GetProcessMemoryInfo" | "K32GetProcessMemoryInfo" => {
            let Some(pid) = target(ctx, a[0]) else {
                return Some(fail(ctx, ERROR_INVALID_HANDLE));
            };
            let Some(info) = info_with_memory(ctx, memory, pid) else {
                return Some(fail(ctx, ERROR_INVALID_HANDLE));
            };
            if !super::may_end(&ctx.shared.borrow().token, &info.token) {
                return Some(fail(ctx, ERROR_ACCESS_DENIED));
            }
            let (basic, extended) = (8 + 8 * size, 8 + 9 * size);
            if p(2) < basic {
                return Some(fail(ctx, ERROR_INSUFFICIENT_BUFFER));
            }
            let counters = crate::win32::nt6::Counters {
                page_faults: (info.peak_working_set / 0x1000) as u32,
                peak_working_set: info.peak_working_set,
                working_set: info.working_set,
                private: info.private,
                peak_private: info.peak_private,
            };
            // The buffer whole (#1963).
            let _ = memory.write_bytes_at(a[1], &counters.bytes(size, p(2) >= extended));
            1
        }
        // (process, &creation, &exit, &kernel, &user)
        "GetProcessTimes" => {
            let Some(pid) = target(ctx, a[0]) else {
                return Some(fail(ctx, ERROR_INVALID_HANDLE));
            };
            // A running process: its start, exit 0. One that ended, a
            // handle to it still open: its start and its end (`pt2046.c`,
            // #2046: Chromium CHECKs this of a child that ended). (One
            // not yet in the table, or gone from it: `kobj`'s word.)
            let (created, exited, (user, kernel)) = match info_of(ctx, memory, pid) {
                Some(info) => (clock::filetime_of_us(info.created), 0, times(&info)),
                None => match crate::win32::kobj::with(|k| k.processes.get(&pid).map(|p| (p.started, p.exit.map(|_| p.ended_at)))) {
                    Some((started, ended)) => (
                        clock::filetime_of_us(started),
                        ended.map_or(0, clock::filetime_of_us),
                        load::process_times(pid).map_or((0, 0), |(user, kernel)| (user * 10, kernel * 10)),
                    ),
                    None => return Some(fail(ctx, ERROR_INVALID_HANDLE)),
                },
            };
            // (The four FILETIMEs whole, #2007.)
            for (va, value) in [(a[1], created), (a[2], exited), (a[3], kernel), (a[4], user)] {
                if va != 0 {
                    let _ = memory.write_u64_at(va, value);
                }
            }
            1
        }
        // (&idle, &kernel, &user)
        "GetSystemTimes" => {
            let ((idle, kernel, user), _) = system_times();
            for (va, value) in [(a[0], idle), (a[1], kernel), (a[2], user)] {
                if va != 0 {
                    let _ = memory.write_u64_at(va, value);
                }
            }
            1
        }
        "GetProcessHandleCount" => {
            let Some(info) = target(ctx, a[0]).and_then(|pid| info_of(ctx, memory, pid)) else {
                return Some(fail(ctx, ERROR_INVALID_HANDLE));
            };
            let _ = memory.write_u32_at(a[1], info.handles);
            1
        }
        "IsHungAppWindow" => {
            let hwnd = p(0);
            let own = ctx.shared.borrow().gui.window(hwnd).map(|w| w.thread);
            let hung = match own {
                Some(thread) => super::own_window_hung(ctx, thread),
                None => crate::win32::kobj::window_process(hwnd).is_some_and(|pid| super::window_hung(pid, hwnd, now())),
            };
            u64::from(hung)
        }
        // (class, buffer, length, &returned)
        // (The buffer and the length's out whole: a 64-bit program's above
        // 4 GiB were written at their low halves, #2173.)
        "NtQuerySystemInformation" | "ZwQuerySystemInformation" => system_information(ctx, memory, p(0), a[1], p(2), a[3]),
        // The same, but SystemProcessorInformation is the machine's
        // whatever the program (an x86 one on Windows on ARM is told of
        // the ARM64 processor, #1345).
        "RtlGetNativeSystemInformation" if p(0) == SYSTEM_PROCESSOR_INFORMATION => {
            processor_information(ctx, memory, true, a[1], p(2), a[3])
        }
        "RtlGetNativeSystemInformation" => system_information(ctx, memory, p(0), a[1], p(2), a[3]),
        _ => return None,
    })
}

/// The next entry of list `list` of snapshot `handle` (the first one
/// again with `first`); None, with ERROR_NO_MORE_FILES, at the end.
fn next<T>(ctx: &ApiContext, handle: u32, list: usize, first: bool, get: impl Fn(&Snapshot, usize) -> Option<T>) -> Option<T> {
    let Some(snap) = ctx.shared.borrow().procs.snapshots.get(&handle).cloned() else {
        set_error(ctx, ERROR_INVALID_HANDLE);
        return None;
    };
    let mut snap = snap.borrow_mut();
    if first {
        snap.next[list] = 0;
    }
    let at = snap.next[list];
    let item = get(&snap, at);
    if item.is_some() {
        snap.next[list] = at + 1;
    } else {
        set_error(ctx, ERROR_NO_MORE_FILES);
    }
    item
}

/// DuplicateHandle of a toolhelp snapshot in its process: a handle of its
/// own to the same snapshot (#335). None if `handle` is no snapshot.
pub fn duplicate_snapshot(ctx: &ApiContext, handle: u32) -> Option<u32> {
    let mut shared = ctx.shared.borrow_mut();
    let snap = shared.procs.snapshots.get(&handle)?.clone();
    let copy = shared.alloc_kernel_handle()?;
    shared.procs.snapshots.insert(copy, snap);
    Some(copy)
}

/// CloseHandle of a toolhelp snapshot. Whether it was one; the snapshot
/// goes with its last handle.
pub fn close_snapshot(ctx: &ApiContext, handle: u32) -> bool {
    ctx.shared.borrow_mut().procs.snapshots.remove(&handle).is_some()
}

/// PROCESSENTRY32(W) for the process's pointer size.
pub fn process_entry(info: &Info, ptr: u32, wide: bool) -> Vec<u8> {
    let mut l = Layout::new(ptr);
    let total = match (ptr, wide) {
        (4, false) => 296,
        (4, true) => 556,
        (_, false) => 304,
        (_, true) => 568,
    };
    l.u32(total).u32(0).u32(info.pid).ptr(0).u32(0).u32(info.threads.len() as u32).u32(info.parent).u32(8).u32(0);
    l.raw(&field(info.name(), 260, wide));
    l.end(ptr as usize)
}

/// Write `bytes` to the caller's buffer if they fit: the status, and
/// the length returned either way.
fn answer(memory: &mut dyn GuestMemory, buffer: u64, length: u32, returned: u64, bytes: &[u8]) -> u64 {
    if returned != 0 {
        let _ = memory.write_u32_at(returned, bytes.len() as u32);
    }
    if (length as usize) < bytes.len() {
        return STATUS_INFO_LENGTH_MISMATCH;
    }
    let _ = memory.write_bytes_at(buffer, bytes);
    STATUS_SUCCESS
}

/// SystemProcessorInformation's class.
const SYSTEM_PROCESSOR_INFORMATION: u32 = 1;

/// SYSTEM_PROCESSOR_INFORMATION on an ARM64 machine as Windows on ARM
/// answers it (`native`: RtlGetNativeSystemInformation's); 12 bytes, a
/// shorter buffer gets STATUS_INFO_LENGTH_MISMATCH and the size
/// (testdata/arch1345-windows.txt). Not on an x64 machine, as before.
fn processor_information(ctx: &ApiContext, memory: &mut dyn GuestMemory, native: bool, buffer: u64, length: u32, returned: u64) -> u64 {
    match crate::win32::processor::processor_information(&ctx.shared.borrow(), native) {
        Some(bytes) => answer(memory, buffer, length, returned, &bytes),
        None => STATUS_NOT_IMPLEMENTED,
    }
}

/// How many of a machine's `cpus` processors a program with pointers of
/// `ptr` bytes is told of: one group's, as many as its masks have bits
/// (`processor_count`; the kernel runs up to 256, #2293).
fn processors_told(cpus: usize, ptr: u32) -> usize {
    cpus.clamp(1, ptr as usize * 8)
}

/// SYSTEM_PROCESSOR_PERFORMANCE_INFORMATION of each processor a program is
/// told of, 48 bytes each.
fn processor_performance(each: &[(u64, u64, u64)], ptr: u32) -> Vec<u8> {
    let mut bytes = Vec::new();
    for &(idle, kernel, user) in each.iter().take(processors_told(each.len(), ptr)) {
        for value in [idle, kernel, user, 0, 0, 0] {
            bytes.extend_from_slice(&value.to_le_bytes());
        }
    }
    bytes
}

fn system_information(ctx: &ApiContext, memory: &mut dyn GuestMemory, class: u32, buffer: u64, length: u32, returned: u64) -> u64 {
    let size = memory.ptr_size();
    let cpus = processors_told(load::cpu_count(), size) as u32;
    let (total, free) = load::memory().unwrap_or((2 << 30, 1 << 30));
    match class {
        // SystemBasicInformation
        0 => {
            let mut l = Layout::new(size);
            l.u32(0).u32(156_250).u32(0x1000).u32((total / 0x1000) as u32).u32(1).u32((total / 0x1000) as u32).u32(0x1_0000);
            // (A large-address-aware 32-bit process has 4 GiB, #250.)
            let top = if size == 8 { 0x7FFF_FFFE_FFFF } else if ctx.shared.borrow().large_address_aware { 0xFFFE_FFFF } else { 0x7FFE_FFFF };
            l.ptr(0x1_0000).ptr(top).ptr(crate::win32::processor_mask(cpus));
            l.raw(&[cpus as u8]);
            let bytes = l.end(size as usize);
            answer(memory, buffer, length, returned, &bytes)
        }
        SYSTEM_PROCESSOR_INFORMATION => processor_information(ctx, memory, false, buffer, length, returned),
        // SystemPerformanceInformation: the idle time and the memory.
        2 => {
            let ((idle, _, _), _) = system_times();
            let mut bytes = vec![0u8; 312];
            bytes[0..8].copy_from_slice(&idle.to_le_bytes());
            let pages = |b: u64| ((b / 0x1000) as u32).to_le_bytes();
            bytes[44..48].copy_from_slice(&pages(free));
            bytes[48..52].copy_from_slice(&pages(total - free));
            bytes[52..56].copy_from_slice(&pages(total));
            bytes[56..60].copy_from_slice(&pages(total - free));
            answer(memory, buffer, length, returned, &bytes)
        }
        // SystemTimeOfDayInformation
        3 => {
            let now = clock::now_filetime();
            let boot = now.saturating_sub(load::uptime_us() * 10);
            let mut l = Layout::new(size);
            l.u64(boot).u64(now).u64(0).u32(0).u32(0).u64(0).u64(0);
            let bytes = l.end(8);
            answer(memory, buffer, length, returned, &bytes)
        }
        // SystemProcessInformation
        5 => {
            let bytes = process_information(&all(ctx, memory), buffer, size);
            answer(memory, buffer, length, returned, &bytes)
        }
        // SystemProcessorPerformanceInformation: each CPU's.
        8 => {
            let (_, each) = system_times();
            let bytes = processor_performance(&each, size);
            // As much as fits: a buffer for some processors gets those.
            let fit = (length as usize / 48).min(bytes.len() / 48) * 48;
            if fit == 0 {
                return answer(memory, buffer, length, returned, &bytes);
            }
            answer(memory, buffer, length, returned, &bytes[..fit])
        }
        _ => STATUS_NOT_IMPLEMENTED,
    }
}

/// SYSTEM_PROCESS_INFORMATION entries, each with its threads
/// (SYSTEM_THREAD_INFORMATION) and its name after them, for a buffer at
/// `at`.
pub fn process_information(list: &[Info], at: u64, ptr: u32) -> Vec<u8> {
    let mut out: Vec<u8> = Vec::new();
    let mut last_start = 0usize;
    for (index, info) in list.iter().enumerate() {
        let start = out.len();
        last_start = start;
        let (user, kernel) = times(info);
        let created = if info.pid == IDLE_PID { 0 } else { clock::filetime_of_us(info.created) };
        let name: Vec<u16> = if info.pid == IDLE_PID { Vec::new() } else { info.name().encode_utf16().collect() };
        let threads = &info.threads;
        let header = if ptr == 8 { 256 } else { 184 };
        let thread_size = if ptr == 8 { 80 } else { 64 };
        let name_at = start + header + threads.len() * thread_size;
        let name_bytes = if name.is_empty() { 0 } else { name.len() * 2 + 2 };
        let entry_size = (name_at - start + name_bytes + 7) & !7;
        let next = if index + 1 < list.len() { entry_size as u32 } else { 0 };
        let mut l = Layout::new(ptr);
        l.u32(next).u32(threads.len() as u32).u64(info.private).u32(0).u32(threads.len() as u32).u64(0);
        l.u64(created).u64(user).u64(kernel);
        // ImageName (UNICODE_STRING)
        l.u16((name.len() * 2) as u16).u16(name_bytes as u16).ptr(if name.is_empty() { 0 } else { at + name_at as u64 });
        l.u32(8).ptr(info.pid as u64).ptr(info.parent as u64).u32(info.handles).u32(if info.pid <= SYSTEM_PID { 0 } else { 1 }).ptr(0);
        let virtual_size = info.working_set.max(info.private);
        l.ptr(virtual_size).ptr(virtual_size).u32((info.peak_working_set / 0x1000) as u32);
        l.ptr(info.peak_working_set).ptr(info.working_set).ptr(0).ptr(0).ptr(0).ptr(0).ptr(info.private).ptr(info.peak_private).ptr(info.private);
        for _ in 0..6 {
            l.u64(0);
        }
        let entry = l.end(8);
        debug_assert_eq!(entry.len(), header);
        out.extend_from_slice(&entry);
        for (n, &thread) in threads.iter().enumerate() {
            let mut t = Layout::new(ptr);
            // Each thread gets its share of the process's time.
            let share = threads.len().max(1) as u64;
            t.u64(kernel / share).u64(user / share).u64(created).u32(0).ptr(0).ptr(info.pid as u64).ptr(thread as u64);
            t.u32(8).u32(8).u32(n as u32).u32(5).u32(6);
            out.extend_from_slice(&t.end(8));
        }
        for unit in &name {
            out.extend_from_slice(&unit.to_le_bytes());
        }
        if !name.is_empty() {
            out.extend_from_slice(&[0, 0]);
        }
        out.resize(start + entry_size, 0);
    }
    let _ = last_start;
    out
}

#[cfg(test)]
#[path = "processors_told_tests.rs"]
mod processors_told_tests;
