//! OTW's `CMD.EXE`: the command interpreter (`win32::cmd`) running as a
//! console program of its own, on the Win32 API of its process — files
//! through FindFirstFile, CreateFile and the like, programs through
//! CreateProcess, the console through ReadConsole and WriteConsole — so
//! that what it starts, redirects and pipes behaves as with any other
//! program.
//!
//! Text inside the interpreter is UTF-8; the console gets it as UTF-16,
//! files and pipes as UTF-8, file names in the ANSI code page.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::kernel::{pe::ImportName, syscall::{Args, SystemCalls}};
use crate::win32::cmd::host::{attr, DirEntry, Error, Handle, Host, Metadata, OpenInfo, OpenMode, Process, Stamp, StartInfo, Volume};
use crate::win32::{ApiContext, ApiOutcome, GuestMemory};

/// Where the calls keep their strings and structures (allocated once).
const SCRATCH: u32 = 0x2_0000;

pub struct Win32Host<'a> {
    ctx: &'a ApiContext,
    memory: &'a mut dyn GuestMemory,
    /// Scratch memory in the process: strings, structures, buffers.
    scratch: u32,
    /// A ctrl event that ends the process (`CTRL_CLOSE_EVENT`,
    /// `CTRL_LOGOFF_EVENT`, `CTRL_SHUTDOWN_EVENT`) arrived (#2978).
    ended_by_ctrl: bool,
}

const INFINITE: u32 = u32::MAX;
const GENERIC_READ: u32 = 0x8000_0000;
const GENERIC_WRITE: u32 = 0x4000_0000;
const STARTF_USESTDHANDLES: u32 = 0x100;
const CREATE_NEW_CONSOLE: u32 = 0x10;
const CREATE_UNICODE_ENVIRONMENT: u32 = 0x400;
const SEE_MASK_NOCLOSEPROCESS: u32 = 0x40;

impl<'a> Win32Host<'a> {
    pub fn new(ctx: &'a ApiContext, memory: &'a mut dyn GuestMemory) -> Self {
        let scratch = ctx.shared.borrow_mut().heap.alloc(SCRATCH).unwrap_or(0);
        Self { ctx, memory, scratch, ended_by_ctrl: false }
    }

    /// Drain the ctrl events queued for this process, keeping note of one
    /// that ends it (`CTRL_CLOSE_EVENT`, `CTRL_LOGOFF_EVENT`,
    /// `CTRL_SHUTDOWN_EVENT`); whether any event came.
    fn take_ctrl_events(&mut self) -> bool {
        let events = crate::win32::console::take_event_list(self.ctx);
        if events.iter().any(|&e| crate::win32::console::ends_process(e)) {
            self.ended_by_ctrl = true;
        }
        !events.is_empty()
    }

    /// Whether a ctrl event that ends the process came (already taken, or
    /// still queued).
    fn has_ending_event(&mut self) -> bool {
        if !self.ended_by_ctrl && crate::win32::console::ending_event_pending(self.ctx) {
            self.take_ctrl_events();
        }
        self.ended_by_ctrl
    }

    /// A KERNEL32 call, as the program would make it.
    fn api(&mut self, name: &str, args: &[u32]) -> u32 {
        self.api_in("KERNEL32.dll", name, args)
    }

    /// A call to another DLL's function, as the process makes it: a
    /// 64-bit command prompt's (#535) as a 64-bit program's call.
    fn api_in(&mut self, dll: &str, name: &str, args: &[u32]) -> u32 {
        let args = Args::new(args.iter().map(|&a| u64::from(a)).collect(), self.x64());
        SystemCalls::call(self.ctx, self.memory, dll, &ImportName::ByName(name.into()), &args, 0).map(|o| o.value).unwrap_or(0)
    }

    /// A 64-bit command prompt (#535): its structures have the 64-bit
    /// layout, with 8-byte pointers and handles.
    fn x64(&self) -> bool {
        self.memory.ptr_size() == 8
    }

    fn last_error(&self) -> u32 {
        self.ctx.shared.borrow().last_error
    }

    fn error(&self) -> Error {
        error_of(self.last_error())
    }

    /// Where in the scratch memory: strings at 0 and 0x400, structures at
    /// 0x800, buffers from 0x1000.
    fn at(&self, offset: u32) -> u32 {
        self.scratch + offset
    }

    /// A path for an A function: in the code page, NUL-terminated.
    fn put_ansi_path(&mut self, offset: u32, path: &str) -> u32 {
        let mut bytes = crate::win32::unicode::string_to_ansi(path);
        bytes.truncate(0x3FF);
        bytes.push(0);
        let va = self.at(offset);
        let _ = self.memory.write_bytes(va, &bytes);
        va
    }

    /// A path for a W function: UTF-16, whole (#706: cmd's file commands
    /// call the W functions, as Windows' cmd does, so names the code page
    /// lacks keep their characters).
    fn put_path(&mut self, offset: u32, path: &str) -> u32 {
        let mut units: Vec<u16> = path.encode_utf16().collect();
        units.truncate(0x1FF);
        units.push(0);
        let va = self.at(offset);
        let bytes: Vec<u8> = units.iter().flat_map(|u| u.to_le_bytes()).collect();
        let _ = self.memory.write_bytes(va, &bytes);
        va
    }

    /// Text for a W function: UTF-16, whole, NUL-terminated, at scratch
    /// `offset` (at most `room` characters).
    fn put_wide(&mut self, offset: u32, text: &str, room: usize) -> u32 {
        let mut units: Vec<u16> = text.encode_utf16().collect();
        units.truncate(room - 1);
        units.push(0);
        let va = self.at(offset);
        let bytes: Vec<u8> = units.iter().flat_map(|u| u.to_le_bytes()).collect();
        let _ = self.memory.write_bytes(va, &bytes);
        va
    }

    fn console(&mut self, handle: Handle) -> bool {
        crate::win32::console::is_console(self.ctx, handle.0 as u32)
    }

    /// A SECURITY_ATTRIBUTES that makes handles inheritable, in the
    /// process's layout (nLength, lpSecurityDescriptor, bInheritHandle).
    fn inheritable(&mut self) -> u32 {
        let va = self.at(0x900);
        let bytes: &[u8] = if self.x64() {
            &[24, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0]
        } else {
            &[12, 0, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0]
        };
        let _ = self.memory.write_bytes(va, bytes);
        va
    }

    /// Wait for a key press on the console (no Enter needed), at most
    /// `ms` milliseconds (`None`: as long as it takes), as `choice`,
    /// `pause` and `timeout` read keys: the character typed, `\0` for a
    /// key that types none (an arrow, F1) when `any` takes those (shift
    /// and the like never count). `None` when the time ran out, or at
    /// Ctrl+C (whose event stays for [`Host::interrupted`]) or the end of
    /// the process. Records are taken as ReadConsoleInput gives them, so
    /// nothing is echoed and the line editor is not involved.
    fn console_key(&mut self, handle: Handle, ms: Option<u32>, any: bool) -> Option<char> {
        let (count, record) = (self.at(0x900), self.at(0x800));
        let mut waited = 0u32;
        loop {
            if self.ended_by_ctrl || crate::win32::console::events_pending(self.ctx) || crate::win32::sync::ending(self.ctx, &*self.memory) {
                return None;
            }
            let _ = self.memory.write_u32(count, 0);
            if self.api("GetNumberOfConsoleInputEvents", &[handle.0 as u32, count]) == 0 {
                return None;
            }
            if self.memory.read_u32(count).unwrap_or(0) > 0 {
                if self.api("ReadConsoleInputW", &[handle.0 as u32, record, 1, count]) == 0 {
                    return None;
                }
                let bytes = self.memory.read_bytes(record, 20).unwrap_or_default();
                if let Some(key) = key_of_record(&bytes, any) {
                    return Some(key);
                }
                continue;
            }
            let step = match ms {
                Some(limit) if waited >= limit => return None,
                Some(limit) => (limit - waited).min(KEY_POLL_MS),
                None => KEY_POLL_MS,
            };
            self.api("Sleep", &[step]);
            waited = waited.saturating_add(step);
        }
    }

    fn find(&mut self, pattern: &str) -> Result<Vec<DirEntry>, Error> {
        let mut out = self.find_all(pattern)?;
        // (cmd's own commands never take "." and "..".)
        out.retain(|entry| entry.name != "." && entry.name != "..");
        Ok(out)
    }

    /// Everything FindFirstFile and FindNextFile list, "." and ".." too.
    fn find_all(&mut self, pattern: &str) -> Result<Vec<DirEntry>, Error> {
        let path = self.put_path(0, pattern);
        let data = self.at(0x800);
        let find = self.api("FindFirstFileW", &[path, data]);
        if find == u32::MAX {
            return Err(self.error());
        }
        let mut out = Vec::new();
        loop {
            let bytes = self.memory.read_bytes(data, FIND_DATA_W).unwrap_or_default();
            if bytes.len() == FIND_DATA_W {
                out.push(find_entry(&bytes));
            }
            if self.api("FindNextFileW", &[find, data]) == 0 {
                break;
            }
        }
        self.api("FindClose", &[find]);
        Ok(out)
    }
}

/// A STARTUPINFOA at `at` in the process's layout (a 64-bit process's
/// has its fields at other offsets, pointers and handles 8 bytes wide,
/// #535): the standard handles (`STARTF_USESTDHANDLES`) and the console
/// window's title (`lpTitle`), when given.
fn write_startup_info(memory: &mut dyn GuestMemory, at: u32, handles: Option<[u32; 3]>, title: Option<u32>) {
    let layout = &crate::win32::x64::STARTUPINFO;
    let size = layout.size(memory.ptr_size() == 8);
    let _ = memory.write_bytes(at, &vec![0u8; size as usize]);
    let si = crate::win32::x64::View::new(&*memory, layout, at);
    si.set(memory, 0, size);
    if let Some(handles) = handles {
        si.set(memory, 11, STARTF_USESTDHANDLES);
        for (field, handle) in [15, 16, 17].into_iter().zip(handles) {
            si.set(memory, field, handle);
        }
    }
    if let Some(title) = title {
        si.set(memory, 3, title);
    }
}

/// How often a wait for a key looks at the console's input.
const KEY_POLL_MS: u32 = 20;

/// The key an INPUT_RECORD (as ReadConsoleInputW writes it) is a press
/// of: its character, or `\0` for a key without one when `any` takes
/// those. Key releases, other events and the modifier keys alone are not
/// presses.
fn key_of_record(bytes: &[u8], any: bool) -> Option<char> {
    if bytes.len() < 20 || u16::from_le_bytes([bytes[0], bytes[1]]) != 1 {
        return None; // not a KEY_EVENT
    }
    if u32::from_le_bytes([bytes[4], bytes[5], bytes[6], bytes[7]]) == 0 {
        return None; // going up
    }
    let vk = u16::from_le_bytes([bytes[10], bytes[11]]);
    let ch = u16::from_le_bytes([bytes[14], bytes[15]]);
    if ch != 0 {
        return char::from_u32(u32::from(ch));
    }
    // Shift, Ctrl, Alt, Caps Lock, the Windows keys, Num Lock, Scroll
    // Lock and their left and right forms.
    let modifier = matches!(vk, 0x10..=0x12 | 0x14 | 0x5B | 0x5C | 0x90 | 0x91 | 0xA0..=0xA5);
    (any && !modifier).then_some('\0')
}

fn error_of(code: u32) -> Error {
    match code {
        2 | 18 => Error::FileNotFound,
        3 => Error::PathNotFound,
        5 => Error::AccessDenied,
        80 | 183 => Error::AlreadyExists,
        145 => Error::DirNotEmpty,
        123 | 161 => Error::InvalidName,
        32 | 33 => Error::SharingViolation,
        39 | 112 => Error::DiskFull,
        193 | 216 => Error::NotExecutable,
        1155 => Error::NoAssociation,
        0 => Error::Other("The operation failed.".into()),
        // ERROR_ELEVATION_REQUIRED and the rest: Windows' text, the code
        // kept (cmd leaves it in ERRORLEVEL).
        code => Error::system(code),
    }
}

/// A FILETIME (100 ns since 1601) as a time of day.
pub fn stamp_of(filetime: u64) -> Stamp {
    let total = filetime / 10_000; // milliseconds
    let ms = total % 1000;
    let seconds = total / 1000;
    let days = (seconds / 86_400) as i64 - 134_774; // to 1970-01-01
    let rem = seconds % 86_400;
    // Days to a civil date.
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = if month <= 2 { y + 1 } else { y };
    Stamp {
        year: year.clamp(1601, 30827) as u16,
        month: month as u8,
        day: day as u8,
        hour: (rem / 3600) as u8,
        minute: ((rem / 60) % 60) as u8,
        second: (rem % 60) as u8,
        centisecond: (ms / 10) as u8,
    }
}

/// A WIN32_FIND_DATAW's size: cFileName (260 characters) at 44 and
/// cAlternateFileName (14) after it.
const FIND_DATA_W: usize = 44 + 2 * (260 + 14);

/// A WIN32_FIND_DATAW as a directory entry.
fn find_entry(bytes: &[u8]) -> DirEntry {
    let u32_at = |i: usize| u32::from_le_bytes([bytes[i], bytes[i + 1], bytes[i + 2], bytes[i + 3]]);
    let name_at = |from: usize, len: usize| {
        let units: Vec<u16> = bytes[from..from + 2 * len].chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).take_while(|&u| u != 0).collect();
        String::from_utf16_lossy(&units)
    };
    let write = u32_at(20) as u64 | (u32_at(24) as u64) << 32;
    let short = name_at(44 + 520, 14);
    DirEntry {
        name: name_at(44, 260),
        short_name: (!short.is_empty()).then_some(short),
        meta: Metadata { attributes: u32_at(0), size: (u32_at(28) as u64) << 32 | u32_at(32) as u64, modified: stamp_of(write) },
    }
}

impl Host for Win32Host<'_> {
    fn environment(&mut self) -> Vec<(String, String)> {
        crate::win32::env::block(self.ctx)
            .into_iter()
            .filter_map(|entry| {
                // `=C:=C:\dir` keeps its leading `=`.
                let at = entry.char_indices().skip(1).find(|&(_, c)| c == '=')?.0;
                Some((entry[..at].to_string(), entry[at + 1..].to_string()))
            })
            .collect()
    }

    fn current_directory(&mut self) -> String {
        // (OTW keeps it in UTF-8, #706.)
        String::from_utf8_lossy(&self.ctx.shared.borrow().current_dir).into_owned()
    }

    fn current_directory_changed(&mut self, path: &str) {
        let va = self.put_path(0, path);
        self.api("SetCurrentDirectoryW", &[va]);
    }

    fn now(&mut self) -> Stamp {
        let st = self.at(0x800);
        self.api("GetLocalTime", &[st]);
        let b = self.memory.read_bytes(st, 16).unwrap_or_else(|| vec![0; 16]);
        let w = |i: usize| u16::from_le_bytes([b[i], b[i + 1]]);
        Stamp {
            year: w(0),
            month: w(2) as u8,
            day: w(6) as u8,
            hour: w(8) as u8,
            minute: w(10) as u8,
            second: w(12) as u8,
            centisecond: (w(14) / 10) as u8,
        }
    }

    fn metadata(&mut self, path: &str) -> Result<Metadata, Error> {
        let trimmed = path.trim_end_matches('\\');
        if trimmed.len() <= 2 {
            // A drive's root.
            let va = self.put_path(0, &format!("{trimmed}\\"));
            let attributes = self.api("GetFileAttributesW", &[va]);
            if attributes == u32::MAX {
                return Err(Error::PathNotFound);
            }
            return Ok(Metadata { attributes: attr::DIRECTORY, ..Metadata::default() });
        }
        if trimmed.contains(['*', '?']) {
            return Err(Error::InvalidName);
        }
        match self.find(trimmed)?.into_iter().next() {
            Some(entry) => Ok(entry.meta),
            None => Err(Error::FileNotFound),
        }
    }

    /// As FindFirstFile lists them, which Windows' `dir` shows: the folder
    /// above a first-level one is the drive's root, whose times `metadata`
    /// does not give (#2417).
    fn dot_metadata(&mut self, path: &str) -> (Metadata, Metadata) {
        let listed = self.find_all(&format!("{}\\*", path.trim_end_matches('\\'))).unwrap_or_default();
        let named = |name: &str| listed.iter().find(|e| e.name == name).map(|e| e.meta.clone()).unwrap_or_default();
        (named("."), named(".."))
    }

    fn list_dir(&mut self, path: &str) -> Result<Vec<DirEntry>, Error> {
        let pattern = format!("{}\\*", path.trim_end_matches('\\'));
        match self.find(&pattern) {
            Ok(entries) => Ok(entries.into_iter().filter(|e| e.name != "." && e.name != "..").collect()),
            // An empty directory.
            Err(Error::FileNotFound) => Ok(Vec::new()),
            Err(error) => Err(error),
        }
    }

    fn create_dir(&mut self, path: &str) -> Result<(), Error> {
        let va = self.put_path(0, path);
        if self.api("CreateDirectoryW", &[va, 0]) != 0 { Ok(()) } else { Err(self.error()) }
    }

    fn remove_dir(&mut self, path: &str) -> Result<(), Error> {
        let va = self.put_path(0, path);
        if self.api("RemoveDirectoryW", &[va]) != 0 { Ok(()) } else { Err(self.error()) }
    }

    fn remove_file(&mut self, path: &str) -> Result<(), Error> {
        let va = self.put_path(0, path);
        if self.api("DeleteFileW", &[va]) != 0 { Ok(()) } else { Err(self.error()) }
    }

    fn rename(&mut self, from: &str, to: &str) -> Result<(), Error> {
        let a = self.put_path(0, from);
        let b = self.put_path(0x400, to);
        if self.api("MoveFileW", &[a, b]) != 0 { Ok(()) } else { Err(self.error()) }
    }

    fn copy_file(&mut self, from: &str, to: &str) -> Result<(), Error> {
        let a = self.put_path(0, from);
        let b = self.put_path(0x400, to);
        if self.api("CopyFileW", &[a, b, 0]) != 0 { Ok(()) } else { Err(self.error()) }
    }

    fn set_attributes(&mut self, path: &str, attributes: u32) -> Result<(), Error> {
        let va = self.put_path(0, path);
        if self.api("SetFileAttributesW", &[va, attributes]) != 0 { Ok(()) } else { Err(self.error()) }
    }

    /// `mklink /h` (#1895): CreateHardLinkW(link, target, none).
    fn hard_link(&mut self, link: &str, target: &str) -> Result<(), Error> {
        let a = self.put_path(0, link);
        let b = self.put_path(0x400, target);
        if self.api("CreateHardLinkW", &[a, b, 0]) != 0 { Ok(()) } else { Err(Error::system(self.last_error())) }
    }

    /// `mklink`, `mklink /d` (#1895): CreateSymbolicLinkW(link, target,
    /// SYMBOLIC_LINK_FLAG_DIRECTORY or 0), which OTW's file layer refuses
    /// (ERROR_NOT_SUPPORTED) for now.
    fn symbolic_link(&mut self, link: &str, target: &str, directory: bool) -> Result<(), Error> {
        let a = self.put_path(0, link);
        let b = self.put_path(0x400, target);
        if self.api("CreateSymbolicLinkW", &[a, b, u32::from(directory)]) != 0 { Ok(()) } else { Err(Error::system(self.last_error())) }
    }

    /// `net session` (#1895): whether the token is an elevated
    /// administrator's (IsUserAnAdmin).
    fn elevated(&mut self) -> bool {
        self.api_in("SHELL32.dll", "IsUserAnAdmin", &[]) != 0
    }

    fn console_size(&mut self) -> (usize, usize) {
        let out = self.api("GetStdHandle", &[-11i32 as u32]);
        let info = self.at(0x800);
        if self.api("GetConsoleScreenBufferInfo", &[out, info]) == 0 {
            return (80, 25);
        }
        let b = self.memory.read_bytes(info, 22).unwrap_or_else(|| vec![0; 22]);
        let v = |i: usize| i16::from_le_bytes([b[i], b[i + 1]]) as i32;
        let (columns, rows) = (v(14) - v(10) + 1, v(16) - v(12) + 1);
        if columns > 0 && rows > 0 { (columns as usize, rows as usize) } else { (80, 25) }
    }

    fn sleep(&mut self, ms: u32) {
        self.api("Sleep", &[ms]);
    }

    fn wait_key(&mut self, handle: Handle) {
        if self.console(handle) {
            self.console_key(handle, None, true);
        } else {
            let _ = self.read_line(handle);
        }
    }

    fn read_key(&mut self, handle: Handle) -> Option<char> {
        if self.console(handle) {
            return self.console_key(handle, None, false);
        }
        let line = self.read_line(handle).ok()??;
        Some(line.chars().next().unwrap_or('\r'))
    }

    fn read_key_timeout(&mut self, handle: Handle, ms: u32) -> Option<char> {
        if self.console(handle) {
            return self.console_key(handle, Some(ms), false);
        }
        self.sleep(ms);
        None
    }

    fn free_drive(&mut self) -> Option<char> {
        let used = self.api("GetLogicalDrives", &[]);
        ('D'..='Z').rev().find(|c| used & (1 << (*c as u32 - 'A' as u32)) == 0)
    }

    /// WNetAddConnection2W, as NET.EXE calls it: a NETRESOURCEW for a
    /// disk (in the process's layout), the password, the user.
    fn add_connection(&mut self, local: Option<char>, remote: &str, user: Option<&str>, password: Option<&str>) -> Result<(), Error> {
        let local = local.map_or(0, |l| self.put_wide(0x1000, &format!("{l}:"), 8));
        let remote = self.put_wide(0x1100, remote, 0x200);
        let user = user.map_or(0, |u| self.put_wide(0x1600, u, 0x100));
        let password = password.map_or(0, |p| self.put_wide(0x1800, p, 0x100));
        let resource = self.at(0x800);
        let ptr = if self.x64() { 8 } else { 4 };
        let mut bytes = vec![0u8; 16 + 4 * ptr];
        bytes[4] = 1; // RESOURCETYPE_DISK
        bytes[16..20].copy_from_slice(&local.to_le_bytes());
        bytes[16 + ptr..20 + ptr].copy_from_slice(&remote.to_le_bytes());
        let _ = self.memory.write_bytes(resource, &bytes);
        match self.api_in("MPR.dll", "WNetAddConnection2W", &[resource, password, user, 0]) {
            0 => Ok(()),
            code => Err(Error::system(code)),
        }
    }

    fn cancel_connection(&mut self, name: &str) -> Result<(), Error> {
        let va = self.put_wide(0x1000, name, 0x200);
        match self.api_in("MPR.dll", "WNetCancelConnection2W", &[va, 0, 1]) {
            0 => Ok(()),
            code => Err(Error::system(code)),
        }
    }

    /// The drive letters mapped (WNetGetConnectionW of each).
    fn connections(&mut self) -> Vec<(Option<char>, String)> {
        let mut found = Vec::new();
        for letter in 'A'..='Z' {
            let local = self.put_wide(0x1000, &format!("{letter}:"), 8);
            let (buffer, length) = (self.at(0x2000), self.at(0x1F00));
            let _ = self.memory.write_u32(length, 0x400);
            if self.api_in("MPR.dll", "WNetGetConnectionW", &[local, buffer, length]) == 0 {
                found.push((Some(letter), String::from_utf16_lossy(&crate::win32::unicode::read_wstr(self.memory, buffer))));
            }
        }
        found
    }

    fn volume(&mut self, drive: char) -> Option<Volume> {
        let root = self.put_ansi_path(0, &format!("{drive}:\\"));
        let (label, serial) = (self.at(0x400), self.at(0x800));
        if self.api("GetVolumeInformationA", &[root, label, 64, serial, 0, 0, 0, 0]) == 0 {
            return None;
        }
        let label = crate::win32::unicode::ansi_to_string(&crate::win32::read_cstr(self.memory, label));
        let serial = self.memory.read_u32(serial).unwrap_or(0);
        let free = self.at(0x800);
        let root = self.put_ansi_path(0, &format!("{drive}:\\"));
        let free_bytes = if self.api("GetDiskFreeSpaceExA", &[root, free, free + 8, free + 16]) != 0 {
            self.memory.read_u64(free).unwrap_or(0)
        } else {
            0
        };
        Some(Volume { label, serial, free_bytes })
    }

    fn std_handles(&mut self) -> [Handle; 3] {
        [-10i32, -11, -12].map(|which| Handle(u64::from(self.api("GetStdHandle", &[which as u32]))))
    }

    fn open(&mut self, path: &str, mode: OpenMode) -> Result<Handle, Error> {
        let va = self.put_path(0, path);
        // Opened for programs to inherit (redirections).
        let sa = self.inheritable();
        let (access, disposition) = match mode {
            OpenMode::Read => (GENERIC_READ, 3),  // OPEN_EXISTING
            OpenMode::Write => (GENERIC_WRITE, 2), // CREATE_ALWAYS
            OpenMode::Append => (GENERIC_WRITE, 4), // OPEN_ALWAYS
        };
        let handle = self.api("CreateFileW", &[va, access, 3, sa, disposition, 0x80, 0]);
        if handle == u32::MAX || handle == 0 {
            return Err(self.error());
        }
        if mode == OpenMode::Append {
            self.api("SetFilePointer", &[handle, 0, 0, 2]);
        }
        Ok(Handle(u64::from(handle)))
    }

    fn open_null(&mut self) -> Handle {
        self.open("NUL", OpenMode::Write).unwrap_or(Handle(0))
    }

    fn pipe(&mut self) -> Result<(Handle, Handle), Error> {
        // The two handles, each as wide as a pointer.
        let out = self.at(0x800);
        let width = self.memory.ptr_size();
        let sa = self.inheritable();
        if self.api("CreatePipe", &[out, out + width, sa, 0]) == 0 {
            return Err(self.error());
        }
        let read = self.memory.read_ptr(out).unwrap_or(0) as u32;
        let write = self.memory.read_ptr(out + width).unwrap_or(0) as u32;
        Ok((Handle(u64::from(read)), Handle(u64::from(write))))
    }

    fn read(&mut self, handle: Handle, buf: &mut [u8]) -> Result<usize, Error> {
        if handle.0 == 0 {
            return Ok(0);
        }
        if self.console(handle) {
            // One line, as UTF-8 (what is left of it waits for the next).
            return Ok(match self.read_line(handle)? {
                Some(line) => {
                    let bytes = format!("{line}\r\n").into_bytes();
                    let n = bytes.len().min(buf.len());
                    buf[..n].copy_from_slice(&bytes[..n]);
                    n
                }
                None => 0,
            });
        }
        let chunk = buf.len().min(0x8000) as u32;
        let (data, count) = (self.at(0x1000), self.at(0x900));
        if self.api("ReadFile", &[handle.0 as u32, data, chunk, count, 0]) == 0 {
            // A broken pipe is its end.
            return match self.last_error() {
                109 | 232 => Ok(0),
                _ => Err(self.error()),
            };
        }
        let n = self.memory.read_u32(count).unwrap_or(0) as usize;
        let bytes = self.memory.read_bytes(data, n).unwrap_or_default();
        buf[..n].copy_from_slice(&bytes);
        Ok(n)
    }

    fn read_line(&mut self, handle: Handle) -> Result<Option<String>, Error> {
        if self.has_ending_event() || crate::win32::sync::ending(self.ctx, &*self.memory) {
            return Ok(None);
        }
        if !self.console(handle) {
            // A byte at a time (the rest stays for programs reading after).
            let mut line = Vec::new();
            let mut byte = [0u8; 1];
            loop {
                if self.read(handle, &mut byte)? == 0 {
                    if line.is_empty() {
                        return Ok(None);
                    }
                    break;
                }
                if byte[0] == b'\n' {
                    break;
                }
                line.push(byte[0]);
            }
            if line.last() == Some(&b'\r') {
                line.pop();
            }
            return Ok(Some(self.decode(&line)));
        }
        let (data, count) = (self.at(0x1000), self.at(0x900));
        let mut units: Vec<u16> = Vec::new();
        loop {
            let _ = self.memory.write_u32(count, 0);
            if self.api("ReadConsoleW", &[handle.0 as u32, data, 0x1000, count, 0]) == 0 {
                return Ok(None);
            }
            let n = self.memory.read_u32(count).unwrap_or(0) as usize;
            if n == 0 {
                if self.last_error() == 995 {
                    // The process ends (its user logs off, its console
                    // closes, it was ended): the end of the input, and
                    // CMD with it. Taken for a Ctrl+C, the read came back
                    // at once each time and CMD prompted again for good,
                    // never giving its process's lock up: the desktop,
                    // waiting for that lock, froze on the log-on screen
                    // (#559).
                    self.take_ctrl_events();
                    if self.ended_by_ctrl || crate::win32::sync::ending(self.ctx, &*self.memory) {
                        return Ok(None);
                    }
                    // Ctrl+C: the line is dropped; an empty one comes
                    // back, for a new prompt.
                    let out = Handle(u64::from(self.api("GetStdHandle", &[-11i32 as u32])));
                    let _ = self.write(out, b"^C\r\n");
                    return Ok(Some(String::new()));
                }
                return Ok(None);
            }
            let bytes = self.memory.read_bytes(data, n * 2).unwrap_or_default();
            units.extend(bytes.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])));
            if units.last() == Some(&0x0A) {
                break;
            }
        }
        let mut text = String::from_utf16_lossy(&units);
        while text.ends_with(['\r', '\n']) {
            text.pop();
        }
        // Ctrl+Z at the start of a line: the end of the input.
        if text.starts_with('\u{1a}') {
            return Ok(None);
        }
        Ok(Some(text))
    }

    fn write(&mut self, handle: Handle, bytes: &[u8]) -> Result<(), Error> {
        if handle.0 == 0 {
            return Ok(());
        }
        let console = self.console(handle);
        let count = self.at(0x900);
        let data = self.at(0x1000);
        if console {
            let units: Vec<u16> = self.decode(bytes).encode_utf16().collect();
            for chunk in units.chunks(0x3000) {
                let raw: Vec<u8> = chunk.iter().flat_map(|u| u.to_le_bytes()).collect();
                let _ = self.memory.write_bytes(data, &raw);
                self.api("WriteConsoleW", &[handle.0 as u32, data, chunk.len() as u32, count, 0]);
            }
            return Ok(());
        }
        for chunk in bytes.chunks(0x8000) {
            let _ = self.memory.write_bytes(data, chunk);
            if self.api("WriteFile", &[handle.0 as u32, data, chunk.len() as u32, count, 0]) == 0 {
                return Err(self.error());
            }
        }
        Ok(())
    }

    fn close(&mut self, handle: Handle) {
        if handle.0 != 0 {
            self.api("CloseHandle", &[handle.0 as u32]);
        }
    }

    fn is_console(&mut self, handle: Handle) -> bool {
        self.console(handle)
    }

    fn decode(&mut self, bytes: &[u8]) -> String {
        match std::str::from_utf8(bytes) {
            Ok(text) => text.to_string(),
            Err(_) => crate::win32::unicode::ansi_to_string(bytes),
        }
    }

    fn start(&mut self, info: &StartInfo) -> Result<Process, Error> {
        // CreateProcessW, as Windows' cmd starts programs: the program,
        // its command line, folder and environment whole, so that a
        // Unicode path argument reaches the program as typed (#726).
        let program = self.put_path(0, info.program);
        let line = self.put_wide(0x4000, info.command_line, 0x4000);
        let directory = self.put_path(0x400, info.directory);
        // The environment block: `name=value` strings, then an empty one.
        let environment = {
            let mut units: Vec<u16> = Vec::new();
            for (name, value) in info.environment {
                units.extend(format!("{name}={value}").encode_utf16());
                units.push(0);
            }
            units.truncate(0x7FF0);
            units.extend([0, 0]);
            let va = self.at(0xC000);
            let bytes: Vec<u8> = units.iter().flat_map(|u| u.to_le_bytes()).collect();
            let _ = self.memory.write_bytes(va, &bytes);
            va
        };
        // STARTUPINFOW with the standard handles and the title of the new
        // console window (lpTitle), in the process's layout (#535: a
        // 64-bit command prompt's are at other offsets, 8 bytes wide).
        let title = info.title.map(|title| self.put_wide(0xC00, title, 0x100));
        let startup = self.at(0xA00);
        let handles = (!info.new_console).then(|| [info.stdin, info.stdout, info.stderr].map(|h| h.0 as u32));
        write_startup_info(self.memory, startup, handles, title);
        let process_info = self.at(0xA80);
        // (CREATE_UNICODE_ENVIRONMENT: the block is UTF-16.)
        let flags = if info.new_console { CREATE_NEW_CONSOLE } else { 0 } | CREATE_UNICODE_ENVIRONMENT;
        let made = self.api("CreateProcessW", &[program, line, 0, 0, 1, flags, environment, directory, startup, process_info]);
        if made == 0 {
            return Err(self.error());
        }
        let pi = crate::win32::x64::View::new(&*self.memory, &crate::win32::x64::PROCESS_INFORMATION, process_info);
        let process = pi.get32(self.memory, 0);
        let thread = pi.get32(self.memory, 1);
        self.api("CloseHandle", &[thread]);
        Ok(Process(process as u64))
    }

    fn shell_open(&mut self, info: &OpenInfo) -> Result<Option<Process>, Error> {
        // ShellExecuteEx, as Windows' cmd hands `start` what is not a
        // program: SHELLEXECUTEINFOW in the process's own layout, the
        // file and its parameters whole (#726).
        let file = self.put_wide(0x4000, info.file, 0x2000);
        let parameters = if info.parameters.is_empty() { 0 } else { self.put_wide(0x8000, info.parameters, 0x2000) };
        let directory = self.put_path(0x400, info.directory);
        let at = self.at(0xB00);
        let layout = &crate::win32::x64::SHELLEXECUTEINFO;
        let size = layout.size(self.memory.ptr_size() == 8);
        let _ = self.memory.write_bytes(at, &vec![0u8; size as usize]);
        let view = crate::win32::x64::View::new(&*self.memory, layout, at);
        view.set(self.memory, 0, size);
        view.set(self.memory, 1, SEE_MASK_NOCLOSEPROCESS);
        view.set(self.memory, 4, file);
        view.set(self.memory, 5, parameters);
        view.set(self.memory, 6, directory);
        view.set(self.memory, 7, 1); // SW_SHOWNORMAL
        if self.api_in("SHELL32.dll", "ShellExecuteExW", &[at]) == 0 {
            return Err(self.error());
        }
        let process = view.get32(self.memory, 14);
        Ok((process != 0).then_some(Process(u64::from(process))))
    }

    fn wait(&mut self, process: Process) -> u32 {
        let handle = process.0 as u32;
        self.api("WaitForSingleObject", &[handle, INFINITE]);
        let out = self.at(0x900);
        self.api("GetExitCodeProcess", &[handle, out]);
        let code = self.memory.read_u32(out).unwrap_or(0);
        self.api("CloseHandle", &[handle]);
        code
    }

    fn release(&mut self, process: Process) {
        self.api("CloseHandle", &[process.0 as u32]);
    }

    fn clear_screen(&mut self, handle: Handle) {
        crate::win32::console::clear(self.ctx, handle.0 as u32);
    }

    fn set_title(&mut self, title: &str) {
        crate::win32::console::set_title(self.ctx, title);
    }

    fn interrupted(&mut self) -> bool {
        // An ending process is interrupted too: `timeout /t -1 /nobreak`
        // sleeps until this says so, and while the process ends a sleep
        // returns at once without giving its lock up (#472).
        self.take_ctrl_events() || self.ended_by_ctrl || crate::win32::sync::ending(self.ctx, &*self.memory)
    }

    fn stopping(&mut self) -> bool {
        self.has_ending_event() || crate::win32::sync::ending(self.ctx, &*self.memory)
    }
}

/// The command line after the program's own name.
pub fn arguments(line: &str) -> &str {
    let line = line.trim_start();
    let rest = match line.strip_prefix('"') {
        Some(quoted) => quoted.find('"').map_or("", |end| &quoted[end + 1..]),
        None => line.find([' ', '\t']).map_or("", |end| &line[end..]),
    };
    rest.trim_start()
}

/// `CMD.EXE`'s program.
pub fn program(ctx: &ApiContext, memory: &mut dyn GuestMemory, count: usize) -> ApiOutcome {
    let line = crate::win32::command_line_text(ctx, memory);
    let pid = ctx.shared.borrow().pid;
    crate::win32::console::set_internal(pid);
    let code = {
        let mut host = Win32Host::new(ctx, memory);
        if crate::win32::console::console_of(pid).is_some() {
            host.set_title("Command Prompt");
        }
        let arguments = arguments(&line);
        // The prompt started from the Menu begins in the user's folder.
        if arguments.is_empty() && host.current_directory().eq_ignore_ascii_case("C:\\WINDOWS\\SYSTEM") {
            if let Some(profile) = crate::win32::env::get(ctx, "USERPROFILE") {
                host.current_directory_changed(&profile);
            }
        }
        let code = crate::win32::cmd::Cmd::new(&mut host).main_as(&line);
        // On Windows a console that closes (or whose pseudoconsole maker
        // ends, `conpty2914.c`'s `client cmd`, #2978) ends cmd.exe with
        // STATUS_CONTROL_C_EXIT (0xC000013A), as any console program.
        if host.has_ending_event() {
            crate::win32::console::STATUS_CONTROL_C_EXIT
        } else {
            code
        }
    };
    crate::win32::registry::flush();
    ApiOutcome { value: 0, wide: None, arg_count: count, exit_code: Some(code) }
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::*;

    /// #535: a 64-bit command prompt hands CreateProcess a STARTUPINFO in
    /// the 64-bit layout (dwFlags at 60, the handles at 80, 88 and 96,
    /// lpTitle at 24), a 32-bit one in the 32-bit layout.
    #[test]
    fn the_startup_info_has_the_layout_of_the_process() {
        use crate::win32::nt6::testing::Sparse;
        for (width, flags, first, title_at, size) in [(8u32, 60u32, 80u32, 24u32, 104u32), (4, 44, 56, 12, 68)] {
            let mut memory = Sparse::new(width);
            write_startup_info(&mut memory, 0x1000, Some([0x10, 0x14, 0x18]), Some(0x2000));
            assert_eq!(memory.read_u32(0x1000), Some(size), "cb");
            assert_eq!(memory.read_u32(0x1000 + flags), Some(STARTF_USESTDHANDLES));
            for (index, handle) in [0x10u64, 0x14, 0x18].into_iter().enumerate() {
                let at = 0x1000 + first + width * index as u32;
                let read = if width == 8 { memory.read_u64(at) } else { memory.read_u32(at).map(u64::from) };
                assert_eq!(read, Some(handle), "handle {index} ({width}-byte pointers)");
            }
            assert_eq!(memory.read_u32(0x1000 + title_at), Some(0x2000));
            // A new console: no standard handles.
            write_startup_info(&mut memory, 0x1000, None, None);
            assert_eq!(memory.read_u32(0x1000 + flags), Some(0));
        }
    }

    /// #535: a 64-bit command prompt's pipes (its `|`): CreatePipe writes
    /// two 8-byte handles, made inheritable by a 24-byte
    /// SECURITY_ATTRIBUTES; what goes in one end comes out of the other.
    #[test]
    fn a_64_bit_command_prompts_pipe_carries_what_is_written() {
        for (ctx, mut memory) in [crate::win32::nt6::testing::x64(), crate::win32::nt6::testing::x86()] {
            let mut host = Win32Host::new(&ctx, &mut memory);
            let (read, write) = host.pipe().expect("a pipe");
            assert!(read.0 != 0 && write.0 != 0 && read != write, "{read:?} {write:?}");
            host.write(write, b"hello\r\n").unwrap();
            host.close(write);
            assert_eq!(host.read_line(read).unwrap().as_deref(), Some("hello"));
        }
    }

    #[test]
    fn cmd_s_file_commands_keep_names_the_code_page_lacks() {
        // #706: `dir` on bare metal listed "Zażółć 漢字.txt" as
        // "Za?ó?? ??.txt" once the A functions gave names in the code page;
        // cmd's host calls the W functions, as Windows' cmd does.
        for (ctx, mut memory) in [crate::win32::nt6::testing::x64(), crate::win32::nt6::testing::x86()] {
            let width = memory.ptr_size();
            let root = crate::win32::crt::TestDir::drive(&format!("cmdhost-unicode-{width}")).kept();
            ctx.shared.borrow_mut().current_dir = b"C:\\".to_vec();
            let mut host = Win32Host::new(&ctx, &mut memory);
            host.create_dir("C:\\Zażółć 漢字").unwrap();
            let file = host.open("C:\\Zażółć 漢字\\gęś 🐢.txt", OpenMode::Write).unwrap();
            host.close(file);
            assert!(root.join("Zażółć 漢字/gęś 🐢.txt").is_file());
            let listed: Vec<String> = host.list_dir("C:\\Zażółć 漢字").unwrap().into_iter().map(|e| e.name).collect();
            assert_eq!(listed, ["gęś 🐢.txt"]);
            host.rename("C:\\Zażółć 漢字\\gęś 🐢.txt", "C:\\Zażółć 漢字\\Żółw.txt").unwrap();
            host.copy_file("C:\\Zażółć 漢字\\Żółw.txt", "C:\\Zażółć 漢字\\コピー.txt").unwrap();
            assert!(host.metadata("C:\\Zażółć 漢字\\コピー.txt").is_ok());
            host.current_directory_changed("C:\\Zażółć 漢字");
            assert_eq!(host.current_directory(), "C:\\Zażółć 漢字");
            host.remove_file("C:\\Zażółć 漢字\\Żółw.txt").unwrap();
            host.remove_file("C:\\Zażółć 漢字\\コピー.txt").unwrap();
            host.current_directory_changed("C:\\");
            host.remove_dir("C:\\Zażółć 漢字").unwrap();
            assert!(!root.join("Zażółć 漢字").exists());
        }
    }

    /// #726: `notepad++.exe "C:\\Ż\\x.txt"` typed in the command prompt:
    /// it starts the program with CreateProcessW, so the program, its
    /// command line, folder and environment reach it whole (the A call
    /// gave '?' for what the code page lacks).
    #[test]
    fn the_command_prompt_starts_programs_with_their_command_line_whole() {
        thread_local! {
            static STARTED: std::cell::RefCell<Vec<(String, String, String, Vec<String>)>> = const { std::cell::RefCell::new(Vec::new()) };
        }
        struct Recorder;
        impl crate::win32::Launcher for Recorder {
            fn start(&self, _: &ApiContext, path: &[u8], command_line: &[u8], directory: &[u8], options: crate::win32::LaunchOptions) -> Result<u32, String> {
                let text = |bytes: &[u8]| String::from_utf8_lossy(bytes).into_owned();
                STARTED.with(|s| s.borrow_mut().push((text(path), text(command_line), text(directory), options.environment.unwrap_or_default())));
                Ok(0x7A6)
            }
        }
        for (ctx, mut memory) in [crate::win32::nt6::testing::x64(), crate::win32::nt6::testing::x86()] {
            let width = memory.ptr_size();
            let root = crate::win32::crt::TestDir::drive(&format!("cmdhost-start-{width}")).kept();
            std::fs::create_dir_all(root.join("Programy/Żółw 漢字")).unwrap();
            std::fs::create_dir_all(root.join("Ż")).unwrap();
            std::fs::write(root.join("Programy/Żółw 漢字/notepad++.exe"), b"MZ").unwrap();
            ctx.shared.borrow_mut().launcher = crate::win32::LauncherSlot(Some(std::rc::Rc::new(Recorder)));
            STARTED.with(|s| s.borrow_mut().clear());
            let mut host = Win32Host::new(&ctx, &mut memory);
            let line = "\"C:\\Programy\\Żółw 漢字\\notepad++.exe\" \"C:\\Ż\\x 🐢.txt\"";
            let environment = [("PATH".to_string(), "C:\\Programy\\Żółw 漢字".to_string()), ("TEMP".to_string(), "C:\\TEMP".to_string())];
            let info = StartInfo {
                program: "C:\\Programy\\Żółw 漢字\\notepad++.exe",
                command_line: line,
                directory: "C:\\Ż",
                environment: &environment,
                stdin: Handle(0),
                stdout: Handle(0),
                stderr: Handle(0),
                new_console: false,
                title: None,
            };
            assert!(host.start(&info).is_ok(), "{width}-byte pointers");
            let started = STARTED.with(|s| s.borrow().clone());
            assert_eq!(started.len(), 1);
            let (path, command_line, directory, environment) = &started[0];
            assert_eq!(path, "C:\\Programy\\Żółw 漢字\\notepad++.exe");
            assert_eq!(command_line, line);
            assert_eq!(directory, "C:\\Ż");
            assert!(environment.iter().any(|v| v == "PATH=C:\\Programy\\Żółw 漢字"), "{environment:?}");
        }
    }

    #[test]
    fn the_arguments_after_the_program() {
        assert_eq!(arguments("\"C:\\WINDOWS\\SYSTEM\\CMD.EXE\" /c dir"), "/c dir");
        assert_eq!(arguments("cmd.exe /k echo hi"), "/k echo hi");
        assert_eq!(arguments("CMD.EXE"), "");
    }

    #[test]
    fn file_times() {
        // 2024-02-29 13:45:30.25 UTC.
        let unix = 1_709_214_330u64;
        let filetime = (unix + 11_644_473_600) * 10_000_000 + 2_500_000;
        assert_eq!(stamp_of(filetime), Stamp { year: 2024, month: 2, day: 29, hour: 13, minute: 45, second: 30, centisecond: 25 });
    }

    #[test]
    fn errors_as_cmd_tells_them() {
        assert_eq!(error_of(2), Error::FileNotFound);
        assert_eq!(error_of(3), Error::PathNotFound);
        assert_eq!(error_of(145), Error::DirNotEmpty);
        // A program that needs elevation (#144): Windows' text and 740.
        let elevation = error_of(740);
        assert_eq!(elevation.message(), "The requested operation requires elevation.");
        assert_eq!(elevation.code(), 740);
        // A code with no text: the number, kept.
        assert_eq!(error_of(9876).message(), "The operation failed (error 9876).");
        assert_eq!(error_of(9876).code(), 9876);
    }

    #[test]
    fn an_ending_process_is_interrupted() {
        // #472: `timeout /t -1 /nobreak` sleeps until interrupted; while
        // its process ends each sleep returns at once without giving the
        // process's lock up, so it must stop sleeping then.
        struct Ending(crate::win32::nt6::testing::Sparse, bool);
        impl GuestMemory for Ending {
            fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
                self.0.read_bytes(va, len)
            }
            fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
                self.0.write_bytes(va, bytes)
            }
            fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
                self.0.write_u32(va, value)
            }
            fn ptr_size(&self) -> u32 {
                self.0.ptr_size()
            }
            fn stopping(&self) -> bool {
                self.1
            }
        }
        let ctx = ApiContext::default();
        let mut running = Ending(crate::win32::nt6::testing::Sparse::new(4), false);
        assert!(!Win32Host::new(&ctx, &mut running).interrupted());
        let mut ending = Ending(crate::win32::nt6::testing::Sparse::new(4), true);
        assert!(Win32Host::new(&ctx, &mut ending).interrupted());
    }

    /// A process of its own on a new console of its own, as CMD.EXE runs
    /// (its ctrl events kept for it to see, not ending it).
    fn on_a_console() -> (ApiContext, crate::win32::nt6::testing::Sparse, u32) {
        use crate::win32::console::with;
        let ctx = ApiContext::default();
        let pid = crate::win32::kobj::with(|k| k.new_pid(0, false));
        ctx.shared.borrow_mut().pid = pid;
        let console = with(|s| {
            let id = s.create("test");
            s.attach(pid, id);
            id
        });
        crate::win32::console::set_internal(pid);
        (ctx, crate::win32::nt6::testing::Sparse::new(4), console)
    }

    fn type_keys(console: u32, keys: &[crate::win32::console::input::Key]) {
        crate::win32::console::with(|s| {
            let c = s.consoles.get_mut(&console).unwrap();
            for key in keys {
                c.input.push_back(crate::win32::console::input::Record::Key(*key));
            }
        });
    }

    fn stdin() -> Handle {
        Handle(u64::from(crate::win32::console::STD_HANDLES[0]))
    }

    #[test]
    fn a_key_is_read_without_enter_and_not_echoed() {
        use crate::win32::console::input::Key;
        let (ctx, mut memory, console) = on_a_console();
        // `choice` gets the key at once: no Enter, nothing echoed by the
        // console (choice shows the choice itself), the line mode kept.
        let shift = Key { down: true, repeat: 1, vk: 0x10, scan: 0, ch: 0, state: 0 };
        let mut up = Key::char(u16::from(b'y'));
        up.down = false;
        type_keys(console, &[shift, up, Key::char(u16::from(b'y')), Key::char(u16::from(b'n'))]);
        let mut host = Win32Host::new(&ctx, &mut memory);
        assert_eq!(host.read_key(stdin()), Some('y'), "shift and a key going up are no presses");
        assert_eq!(host.read_key_timeout(stdin(), 1000), Some('n'));
        let left = crate::win32::console::with(|s| (s.consoles[&console].input.len(), s.consoles[&console].screen().line_text(0)));
        assert_eq!(left, (0, String::new()));
        assert_ne!(crate::win32::console::with(|s| s.consoles[&console].input_mode) & crate::win32::console::input::ENABLE_LINE_INPUT, 0);
    }

    #[test]
    fn pause_takes_any_key_but_a_modifier() {
        use crate::win32::console::input::Key;
        let (ctx, mut memory, console) = on_a_console();
        let ctrl = Key { down: true, repeat: 1, vk: 0x11, scan: 0, ch: 0, state: 0 };
        let f1 = Key { down: true, repeat: 1, vk: 0x70, scan: 0, ch: 0, state: 0 };
        let a = Key::char(u16::from(b'a'));
        type_keys(console, &[ctrl, f1, a]);
        let mut host = Win32Host::new(&ctx, &mut memory);
        host.wait_key(stdin());
        // F1 ended the wait; the `a` is still there for the next read.
        assert_eq!(crate::win32::console::with(|s| s.consoles[&console].input.len()), 1);
        // A key without a character is no answer to `choice`.
        type_keys(console, &[f1]);
        assert_eq!(host.read_key(stdin()), Some('a'));
    }

    #[test]
    fn a_timed_key_wait_runs_out_and_ctrl_c_ends_it() {
        let (ctx, mut memory, _console) = on_a_console();
        let mut host = Win32Host::new(&ctx, &mut memory);
        // No key: the time runs out (`timeout`'s second, `choice /t`).
        assert_eq!(host.read_key_timeout(stdin(), 0), None);
        assert_eq!(host.read_key_timeout(stdin(), 30), None);
        // Ctrl+C ends a wait with no limit, and stays to be seen.
        let pid = ctx.shared.borrow().pid;
        crate::win32::console::with(|s| s.processes.entry(pid).or_default().events.push_back(crate::win32::console::CTRL_C_EVENT));
        crate::win32::console::PENDING.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        assert_eq!(host.read_key(stdin()), None);
        host.wait_key(stdin());
        assert!(host.interrupted(), "the event is left for the interpreter");
        assert!(!host.interrupted());
    }

    #[test]
    fn an_ended_prompt_reads_the_end_of_its_input() {
        // #559: its user logged off and the process was ended while CMD
        // waited at its prompt. Taken for a Ctrl+C, each read came back
        // at once with an empty line, CMD prompted again for good and
        // held its process's lock: the desktop froze.
        let (ctx, mut memory, console) = on_a_console();
        let pid = ctx.shared.borrow().pid;
        crate::win32::kobj::with(|k| k.processes.get_mut(&pid).unwrap().terminated = true);
        let mut host = Win32Host::new(&ctx, &mut memory);
        assert_eq!(host.read_line(stdin()), Ok(None));
        assert_eq!(host.read_line(stdin()), Ok(None), "and again: never a prompt");
        let screen = crate::win32::console::with(|s| s.consoles[&console].screen().line_text(0));
        assert!(!screen.contains("^C"), "{screen:?}");
    }

    #[test]
    fn a_prompt_ends_when_its_user_logs_off() {
        use crate::win32::console::{raise_to, CTRL_CLOSE_EVENT, CTRL_LOGOFF_EVENT, CTRL_SHUTDOWN_EVENT};
        for event in [CTRL_LOGOFF_EVENT, CTRL_SHUTDOWN_EVENT, CTRL_CLOSE_EVENT] {
            let (ctx, mut memory, _console) = on_a_console();
            let pid = ctx.shared.borrow().pid;
            assert!(raise_to(pid, event));
            // The read waiting for a line ends: the end of the input,
            // and `cmd /k` with it.
            let mut host = Win32Host::new(&ctx, &mut memory);
            assert_eq!(host.read_line(stdin()), Ok(None), "event {event}");
            assert!(!crate::win32::console::events_pending(&ctx), "the event was taken");
        }
    }

    #[test]
    fn ctrl_c_at_the_prompt_still_gives_a_new_one() {
        let (ctx, mut memory, console) = on_a_console();
        crate::win32::console::with(|s| s.consoles.get_mut(&console).unwrap().interrupted = true);
        let mut host = Win32Host::new(&ctx, &mut memory);
        assert_eq!(host.read_line(stdin()), Ok(Some(String::new())));
        let screen = crate::win32::console::with(|s| s.consoles[&console].screen().line_text(0));
        assert!(screen.contains("^C"), "{screen:?}");
    }

    #[test]
    fn a_process_with_no_console_gets_no_ctrl_event() {
        let pid = crate::win32::kobj::with(|k| k.new_pid(0, false));
        assert!(!crate::win32::console::raise_to(pid, crate::win32::console::CTRL_LOGOFF_EVENT));
    }

    #[test]
    fn records_as_key_presses() {
        let record = |kind: u16, down: u32, vk: u16, ch: u16| {
            let mut b = vec![0u8; 20];
            b[0..2].copy_from_slice(&kind.to_le_bytes());
            b[4..8].copy_from_slice(&down.to_le_bytes());
            b[10..12].copy_from_slice(&vk.to_le_bytes());
            b[14..16].copy_from_slice(&ch.to_le_bytes());
            b
        };
        assert_eq!(key_of_record(&record(1, 1, 0x41, u16::from(b'a')), false), Some('a'));
        assert_eq!(key_of_record(&record(1, 1, 0x0D, 0x0D), false), Some('\r'));
        assert_eq!(key_of_record(&record(1, 0, 0x41, u16::from(b'a')), true), None, "going up");
        assert_eq!(key_of_record(&record(2, 1, 0x41, u16::from(b'a')), true), None, "a mouse event");
        assert_eq!(key_of_record(&record(1, 1, 0x25, 0), false), None, "an arrow types nothing");
        assert_eq!(key_of_record(&record(1, 1, 0x25, 0), true), Some('\0'));
        assert_eq!(key_of_record(&record(1, 1, 0xA0, 0), true), None, "left shift");
    }

    #[test]
    fn find_data_entries() {
        // A WIN32_FIND_DATAW (#706): its names in UTF-16, whole.
        let wide = |text: &str| -> Vec<u8> { text.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect() };
        let mut bytes = vec![0u8; FIND_DATA_W];
        bytes[0] = 0x20;
        bytes[32..36].copy_from_slice(&1234u32.to_le_bytes());
        let name = wide("FILE.TXT");
        bytes[44..44 + name.len()].copy_from_slice(&name);
        let entry = find_entry(&bytes);
        assert_eq!(entry.name, "FILE.TXT");
        assert_eq!(entry.meta.size, 1234);
        assert_eq!(entry.meta.attributes, attr::ARCHIVE);
        assert_eq!(entry.short_name, None);
        let (name, short) = (wide("Żółw 🐢.txt"), wide("OW~1.TXT"));
        bytes[44..44 + name.len()].copy_from_slice(&name);
        bytes[564..564 + short.len()].copy_from_slice(&short);
        let entry = find_entry(&bytes);
        assert_eq!(entry.name, "Żółw 🐢.txt");
        assert_eq!(entry.short_name.as_deref(), Some("OW~1.TXT"));
    }

    #[test]
    fn find_type_and_copy_of_a_big_file_give_the_process_s_lock_up_as_they_go() {
        // #1842: `find /c /v ""` of a 96 MB installer kept CMD.EXE's lock
        // for seconds (the desktop called it not responding): the file was
        // read whole, then its lines looked at with the lock held. Now
        // each part is read without the lock (ReadFile's disk part), and
        // between two only that part's lines are looked at; `copy` copies
        // without it (CopyFile's).
        let (ctx, mut memory) = crate::win32::nt6::testing::x64();
        let root = crate::win32::crt::TestDir::drive("cmdhost-big").kept();
        // 1 MiB, its lines ending at LFs and NULs.
        let big: Vec<u8> = (0..1u32 << 20).map(|i| if i % 97 == 0 { b'\n' } else { (i % 251) as u8 }).collect();
        let lines = big.iter().filter(|&&b| b == b'\n' || b == 0).count() + usize::from(!matches!(big.last(), Some(b'\n' | 0)));
        std::fs::write(root.join("big.bin"), &big).unwrap();
        ctx.shared.borrow_mut().current_dir = b"C:\\".to_vec();
        let (_hold, _scope) = crate::win32::slow::testing::enter(&ctx, "OTW_Cmd");
        let mut host = Win32Host::new(&ctx, &mut memory);
        for (line, parts) in [("/c find /c /v \"\" C:\\big.bin > C:\\count.txt", 32), ("/c type C:\\big.bin > C:\\typed.bin", 32), ("/c copy C:\\big.bin C:\\copy.bin > nul", 1)] {
            crate::win32::cmd::Cmd::new(&mut host).main(line);
            let released = crate::win32::slow::take_released();
            assert!(released.len() >= parts && released.iter().all(|r| *r), "{line}: {released:?}");
        }
        assert_eq!(std::fs::read_to_string(root.join("count.txt")).unwrap(), format!("\r\n---------- C:\\BIG.BIN: {lines}\r\n"));
        assert_eq!(std::fs::read(root.join("typed.bin")).unwrap(), big);
        assert_eq!(std::fs::read(root.join("copy.bin")).unwrap(), big);
    }

    #[test]
    fn an_ending_process_stops_a_self_transferring_batch_without_asking() {
        // #3073: a runaway `reg.bat` whose process ends stops without
        // asking `Terminate batch job (Y/N)?`, even with `n` on stdin.
        struct Countdown(crate::win32::nt6::testing::Sparse, std::cell::Cell<usize>);
        impl GuestMemory for Countdown {
            fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
                self.0.read_bytes(va, len)
            }
            fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
                self.0.write_bytes(va, bytes)
            }
            fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
                self.0.write_u32(va, value)
            }
            fn ptr_size(&self) -> u32 {
                self.0.ptr_size()
            }
            fn stopping(&self) -> bool {
                let left = self.1.get();
                self.1.set(left.saturating_sub(1));
                left == 0
            }
        }
        let (ctx, _, console) = on_a_console();
        let root = crate::win32::crt::TestDir::drive("cmdhost-stop-batch").kept();
        std::fs::write(root.join("reg.bat"), b"@echo off\r\nreg foo\r\n").unwrap();
        std::fs::write(root.join("no.txt"), b"n\r\nn\r\nn\r\nn\r\n").unwrap();
        ctx.shared.borrow_mut().current_dir = b"C:\\".to_vec();
        let mut memory = Countdown(crate::win32::nt6::testing::Sparse::new(4), std::cell::Cell::new(50));
        let mut host = Win32Host::new(&ctx, &mut memory);
        crate::win32::cmd::Cmd::new(&mut host).main("/c C:\\reg.bat < C:\\no.txt");
        let screen = crate::win32::console::with(|s| s.consoles[&console].screen().line_text(0));
        assert!(!screen.contains("Terminate batch job"), "{screen:?}");
    }

    #[test]
    fn closing_the_console_stops_a_batch_and_ends_cmd_with_control_c_exit() {
        // #2978: CTRL_CLOSE_EVENT (or logoff/shutdown) while cmd.exe runs
        // stops a batch loop without asking `Terminate batch job (Y/N)?`
        // and ends `OTW_Cmd` with STATUS_CONTROL_C_EXIT (0xC000013A).
        use crate::win32::console::{raise_to, CTRL_CLOSE_EVENT, CTRL_LOGOFF_EVENT, CTRL_SHUTDOWN_EVENT, STATUS_CONTROL_C_EXIT};
        for event in [CTRL_CLOSE_EVENT, CTRL_LOGOFF_EVENT, CTRL_SHUTDOWN_EVENT] {
            let (ctx, mut memory, console) = on_a_console();
            let root = crate::win32::crt::TestDir::drive(&format!("cmdhost-close-{event}")).kept();
            std::fs::write(root.join("loop.bat"), b"@echo off\r\nset n=0\r\n:again\r\nset /a n+=1\r\nif %n% lss 5 goto again\r\n").unwrap();
            std::fs::write(root.join("no.txt"), b"n\r\nn\r\nn\r\nn\r\n").unwrap();
            ctx.shared.borrow_mut().current_dir = b"C:\\".to_vec();
            ctx.shared.borrow_mut().command_line = "cmd.exe /c C:\\loop.bat < C:\\no.txt".into();
            let pid = ctx.shared.borrow().pid;
            assert!(raise_to(pid, event));
            let outcome = program(&ctx, &mut memory, 0);
            assert_eq!(outcome.exit_code, Some(STATUS_CONTROL_C_EXIT), "event {event}");
            let screen = crate::win32::console::with(|s| s.consoles[&console].screen().line_text(0));
            assert!(!screen.contains("Terminate batch job"), "{screen:?}");
            crate::win32::console::process_ended(pid);
        }
    }
}
