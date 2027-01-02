//! A process's RTL_USER_PROCESS_PARAMETERS (`PEB.ProcessParameters`) and
//! `PEB.FastPebLock`, as Windows fills them (#1999).
//!
//! The MSYS2 (Cygwin) runtime takes the lock and writes the current
//! directory's handle into the FAST_CWD block that
//! `ProcessParameters->CurrentDirectory.DosPath.Buffer` lies in; OTW's PEB
//! had no lock and an all-zero parameter block, and the runtime faulted
//! reading `Buffer - 10` (the block's `Path.MaximumLength`) of a NULL
//! buffer. Measured on Windows Server 2025 and 2022, 32- and 64-bit
//! (`scripts/windows-oracle/peb1999.c`, notes/peb1999.md; replayed by
//! `procparams_tests.rs`):
//!
//! - FastPebLock: an RTL_CRITICAL_SECTION nobody holds, DebugInfo -1,
//!   LockCount -1, SpinCount 0x20007D0.
//! - The block: its header (0x2C4 bytes 32-bit, 0x448 64-bit), the
//!   creator's 520-byte current-directory buffer, then ImagePathName,
//!   CommandLine, WindowTitle, DesktopInfo and ShellInfo one after the
//!   other, each ended by a NUL (MaximumLength = Length + 2). Length and
//!   MaximumLength: to ShellInfo's end, a 32-bit block's with the
//!   environment's size too. Flags 0x4001 (normalised). The environment
//!   in the same allocation, EnvironmentSize its bytes.
//! - CurrentDirectory: the path with a trailing backslash, MaximumLength
//!   520, its Buffer the one of a FAST_CWD in the process heap (reference
//!   count 1, the directory's handle, its own UNICODE_STRING Path of the
//!   same Buffer, FSCharacteristics 0x20020; Buffer at 0x18 32-bit, 0x30
//!   64-bit), and Handle that same handle: the folder opened for
//!   SYNCHRONIZE | FILE_TRAVERSE, not inherited. SetCurrentDirectory
//!   makes a new FAST_CWD and closes the old one's handle.
//! - StandardInput/Output/Error: GetStdHandle's; SetStdHandle sets them.
//! - SetEnvironmentVariable: a new environment block, EnvironmentSize
//!   its size, EnvironmentVersion one more.
//! - WindowFlags and ShowWindowFlags: STARTUPINFO's dwFlags and
//!   wShowWindow; WindowTitle its lpTitle, else the image's path;
//!   DesktopInfo `winsta0\default`.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::kernel::pe::ImportName;
use crate::win32::{ApiContext, GuestMemory};

/// RTL_USER_PROC_PARAMS_NORMALIZED and the 0x4000 Windows sets too.
pub const FLAGS: u32 = 0x4001;
/// FastPebLock's SpinCount.
pub const FAST_PEB_LOCK_SPIN: u64 = 0x0200_07D0;
/// The current directory's buffer: MAX_PATH characters.
pub const CWD_BUFFER: u32 = 520;
/// A FAST_CWD's FSCharacteristics for a fixed disk's folder.
pub const FS_CHARACTERISTICS: u32 = 0x2_0020;
/// The current directory's handle's rights: SYNCHRONIZE | FILE_TRAVERSE.
pub const CWD_ACCESS: u32 = 0x0010_0020;
/// The desktop a process started without one names.
pub const DESKTOP: &str = "winsta0\\default";
/// Where the PEB keeps ProcessParameters and FastPebLock.
pub const fn peb_offsets(x64: bool) -> (u32, u32) {
    if x64 { (0x20, 0x38) } else { (0x10, 0x1C) }
}

/// What OTW keeps of the block it made: where it is and the FAST_CWD
/// its current directory is in (0: none).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct State {
    pub block: u32,
    pub fast_cwd: u32,
    /// The environment block SetEnvironmentVariable made (0: the one in
    /// `block`).
    pub environment: u32,
}

/// The fields' offsets in the block, 32- or 64-bit.
#[derive(Clone, Copy, Debug)]
pub struct Layout {
    pub x64: bool,
}

impl Layout {
    pub fn ptr(self) -> u32 {
        if self.x64 { 8 } else { 4 }
    }
    /// A UNICODE_STRING's size.
    fn string(self) -> u32 {
        2 * self.ptr()
    }
    pub fn header(self) -> u32 {
        if self.x64 { 0x448 } else { 0x2C4 }
    }
    pub fn console_handle(self) -> u32 {
        0x10
    }
    /// StandardInput (Output, Error follow).
    pub fn std(self, index: usize) -> u32 {
        0x10 + 2 * self.ptr() + index as u32 * self.ptr()
    }
    pub fn dos_path(self) -> u32 {
        self.std(3)
    }
    pub fn cwd_handle(self) -> u32 {
        self.dos_path() + self.string()
    }
    pub fn dll_path(self) -> u32 {
        self.cwd_handle() + self.ptr()
    }
    pub fn image_path(self) -> u32 {
        self.dll_path() + self.string()
    }
    pub fn command_line(self) -> u32 {
        self.image_path() + self.string()
    }
    pub fn environment(self) -> u32 {
        self.command_line() + self.string()
    }
    /// StartingX; the eight ULONGs after it end with ShowWindowFlags.
    pub fn starting_x(self) -> u32 {
        self.environment() + self.ptr()
    }
    pub fn window_flags(self) -> u32 {
        self.starting_x() + 7 * 4
    }
    pub fn show_window_flags(self) -> u32 {
        self.starting_x() + 8 * 4
    }
    pub fn window_title(self) -> u32 {
        (self.starting_x() + 9 * 4).next_multiple_of(self.ptr())
    }
    pub fn desktop_info(self) -> u32 {
        self.window_title() + self.string()
    }
    pub fn shell_info(self) -> u32 {
        self.desktop_info() + self.string()
    }
    pub fn runtime_data(self) -> u32 {
        self.shell_info() + self.string()
    }
    /// CurrentDirectories[32] (each Flags, Length, TimeStamp, DosPath).
    pub fn current_directories(self) -> u32 {
        self.runtime_data() + self.string()
    }
    pub fn environment_size(self) -> u32 {
        self.current_directories() + 32 * (8 + self.string())
    }
    pub fn environment_version(self) -> u32 {
        self.environment_size() + self.ptr()
    }
    pub fn process_group_id(self) -> u32 {
        self.environment_version() + 2 * self.ptr()
    }
    /// The FAST_CWD's fields: (ReferenceCount, DirectoryHandle,
    /// OldDismountCount, Path, FSCharacteristics, Buffer).
    pub fn fast_cwd(self) -> [u32; 6] {
        if self.x64 { [0, 8, 0x10, 0x18, 0x28, 0x30] } else { [0, 4, 8, 0xC, 0x14, 0x18] }
    }
    pub fn fast_cwd_size(self) -> u32 {
        self.fast_cwd()[5] + CWD_BUFFER
    }
}

/// What a process's block says.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Values {
    pub image_path: Vec<u16>,
    pub command_line: Vec<u16>,
    /// Its current directory, with its trailing backslash.
    pub current_dir: Vec<u16>,
    pub window_title: Vec<u16>,
    pub desktop: Vec<u16>,
    /// The environment block: `NAME=value` strings each ended by a NUL,
    /// and a NUL after the last.
    pub environment: Vec<u16>,
    pub std: [u64; 3],
    pub window_flags: u32,
    pub show_window: u32,
    pub process_group: u32,
}

fn put(block: &mut [u8], at: u32, bytes: &[u8]) {
    block[at as usize..at as usize + bytes.len()].copy_from_slice(bytes);
}

fn put_ptr(block: &mut [u8], layout: Layout, at: u32, value: u64) {
    put(block, at, &value.to_le_bytes()[..layout.ptr() as usize]);
}

/// A UNICODE_STRING at `at`: Length, MaximumLength, Buffer.
fn put_string(block: &mut [u8], layout: Layout, at: u32, length: u32, maximum: u32, buffer: u64) {
    put(block, at, &(length as u16).to_le_bytes());
    put(block, at + 2, &(maximum as u16).to_le_bytes());
    put_ptr(block, layout, at + layout.ptr(), buffer);
}

fn units_bytes(units: &[u16]) -> Vec<u8> {
    units.iter().flat_map(|unit| unit.to_le_bytes()).collect()
}

/// The block for a process at `base`, the FAST_CWD of its current
/// directory at `fast_cwd` and that directory's handle `cwd_handle`: its
/// bytes and where its environment lies in it.
pub fn block(layout: Layout, base: u64, fast_cwd: u64, cwd_handle: u64, values: &Values) -> (Vec<u8>, u32) {
    let header = layout.header();
    // The strings after the creator's current-directory buffer, each
    // with its NUL, one after the other (4-byte aligned).
    let mut at = header + CWD_BUFFER;
    let mut strings = Vec::new();
    let shell_info = Vec::new();
    for (field, text) in [
        (layout.image_path(), &values.image_path),
        (layout.command_line(), &values.command_line),
        (layout.window_title(), &values.window_title),
        (layout.desktop_info(), &values.desktop),
        (layout.shell_info(), &shell_info),
    ] {
        let length = text.len() as u32 * 2;
        strings.push((field, at, length, text));
        at = (at + length + 2).next_multiple_of(4);
    }
    let strings_end = strings.last().map_or(at, |&(_, start, length, _)| start + length + 2);
    let environment_at = at.next_multiple_of(16);
    let environment = units_bytes(&values.environment);
    let size = environment_at + environment.len() as u32;
    let mut bytes = vec![0u8; size as usize];
    let length = if layout.x64 { strings_end } else { strings_end + environment.len() as u32 };
    put(&mut bytes, 0, &length.to_le_bytes());
    put(&mut bytes, 4, &length.to_le_bytes());
    put(&mut bytes, 8, &FLAGS.to_le_bytes());
    for (index, &handle) in values.std.iter().enumerate() {
        put_ptr(&mut bytes, layout, layout.std(index), handle);
    }
    // The current directory: the FAST_CWD's buffer; the creator's own
    // copy after the header holds the same text.
    let cwd_length = values.current_dir.len() as u32 * 2;
    put_string(&mut bytes, layout, layout.dos_path(), cwd_length, CWD_BUFFER, fast_cwd + u64::from(layout.fast_cwd()[5]));
    put_ptr(&mut bytes, layout, layout.cwd_handle(), cwd_handle);
    let own: Vec<u8> = units_bytes(&values.current_dir).into_iter().take(CWD_BUFFER as usize - 2).collect();
    put(&mut bytes, header, &own);
    for (field, start, length, text) in strings {
        put_string(&mut bytes, layout, field, length, length + 2, base + u64::from(start));
        put(&mut bytes, start, &units_bytes(text));
    }
    put_ptr(&mut bytes, layout, layout.environment(), base + u64::from(environment_at));
    put(&mut bytes, environment_at, &environment);
    put_ptr(&mut bytes, layout, layout.environment_size(), environment.len() as u64);
    // (A child's, as Windows starts it.)
    put_ptr(&mut bytes, layout, layout.environment_version(), if layout.x64 { 3 } else { 4 });
    put(&mut bytes, layout.window_flags(), &values.window_flags.to_le_bytes());
    put(&mut bytes, layout.show_window_flags(), &values.show_window.to_le_bytes());
    put(&mut bytes, layout.process_group_id(), &values.process_group.to_le_bytes());
    (bytes, environment_at)
}

/// A FAST_CWD at `at` for the folder `path` (with its trailing
/// backslash) and its handle.
pub fn fast_cwd(layout: Layout, at: u64, handle: u64, path: &[u16]) -> Vec<u8> {
    let [count, directory, _, string, characteristics, buffer] = layout.fast_cwd();
    let mut bytes = vec![0u8; layout.fast_cwd_size() as usize];
    put(&mut bytes, count, &1u32.to_le_bytes());
    put_ptr(&mut bytes, layout, directory, handle);
    let text: Vec<u8> = units_bytes(path).into_iter().take(CWD_BUFFER as usize - 2).collect();
    put_string(&mut bytes, layout, string, text.len() as u32, CWD_BUFFER, at + u64::from(buffer));
    put(&mut bytes, characteristics, &FS_CHARACTERISTICS.to_le_bytes());
    put(&mut bytes, buffer, &text);
    bytes
}

/// FastPebLock's RTL_CRITICAL_SECTION: DebugInfo -1, LockCount -1, the
/// rest 0 but its SpinCount.
pub fn fast_peb_lock(layout: Layout) -> Vec<u8> {
    let p = layout.ptr();
    let mut bytes = vec![0u8; (p * 2 + 8 + p * 2) as usize + p as usize];
    put_ptr(&mut bytes, layout, 0, u64::MAX);
    put(&mut bytes, p, &u32::MAX.to_le_bytes());
    put_ptr(&mut bytes, layout, p + 8 + 2 * p, FAST_PEB_LOCK_SPIN);
    bytes
}

/// A path as the block keeps it: UTF-16, with a trailing backslash.
pub fn with_backslash(path: &str) -> Vec<u16> {
    let mut units: Vec<u16> = path.encode_utf16().collect();
    if units.last() != Some(&u16::from(b'\\')) {
        units.push(u16::from(b'\\'));
    }
    units
}

/// The process's environment as a block of UTF-16 strings.
fn environment(ctx: &ApiContext) -> Vec<u16> {
    let mut units = Vec::new();
    for entry in crate::win32::env::block(ctx) {
        units.extend(entry.encode_utf16());
        units.push(0);
    }
    if units.is_empty() {
        units.push(0);
    }
    units.push(0);
    units
}

/// The PEB of the running process, and whether it is a 64-bit one.
fn peb(ctx: &ApiContext, memory: &mut dyn GuestMemory) -> Option<(u32, Layout)> {
    let teb = memory.current_tib();
    let x64 = memory.ptr_size() == 8;
    let peb = if x64 {
        memory.read_u64(teb + 0x60).filter(|&p| p != 0 && p >> 32 == 0)? as u32
    } else {
        // (A Windows 95 program's KERNEL32 finds no NT PEB there.)
        if !ctx.shared.borrow().needs_nt {
            return None;
        }
        memory.read_u32(teb + 0x30).filter(|&p| p != 0)?
    };
    Some((peb, Layout { x64 }))
}

fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u32]) -> u32 {
    let wide: Vec<u64> = args.iter().map(|&a| u64::from(a)).collect();
    crate::win32::x64::as_call(ctx, &wide, || crate::win32::dispatch_with_memory(ctx, memory, "KERNEL32.dll", &ImportName::ByName(name.into()), args, 0).map_or(0, |o| o.value))
}

/// The current directory's folder opened as Windows keeps it (SYNCHRONIZE
/// | FILE_TRAVERSE, shared for reading and writing, not inherited); 0
/// when it cannot be.
fn open_folder(ctx: &ApiContext, memory: &mut dyn GuestMemory, path: &[u16]) -> u32 {
    let units: Vec<u16> = path.iter().copied().chain([0]).collect();
    let Some(text) = crate::win32::vmem::heap_alloc(ctx, memory, units.len() as u32 * 2) else { return 0 };
    let _ = memory.write_bytes(text, &units_bytes(&units));
    let error = ctx.shared.borrow().last_error;
    let handle = call(ctx, memory, "CreateFileW", &[text, CWD_ACCESS, 3, 0, 3, 0x0200_0000, 0]);
    ctx.shared.borrow_mut().last_error = error;
    ctx.shared.borrow_mut().heap.free(text);
    if handle == u32::MAX { 0 } else { handle }
}

/// A FAST_CWD for the process's current directory, in its heap, with the
/// folder's handle: its address (0: none could be made).
fn new_fast_cwd(ctx: &ApiContext, memory: &mut dyn GuestMemory, layout: Layout) -> (u32, u32) {
    let path = with_backslash(&String::from_utf8_lossy(&ctx.shared.borrow().current_dir));
    let handle = open_folder(ctx, memory, &path);
    let Some(at) = crate::win32::vmem::heap_alloc(ctx, memory, layout.fast_cwd_size()) else { return (0, handle) };
    let _ = memory.write_bytes(at, &fast_cwd(layout, u64::from(at), u64::from(handle), &path));
    (at, handle)
}

fn wide_string(text: &str) -> Vec<u16> {
    text.encode_utf16().collect()
}

/// The program's path, as GetModuleFileNameW(NULL) gives it.
fn image_path(ctx: &ApiContext, memory: &mut dyn GuestMemory) -> Vec<u16> {
    const CHARACTERS: u32 = 1024;
    let Some(buffer) = crate::win32::vmem::heap_alloc(ctx, memory, CHARACTERS * 2) else { return Vec::new() };
    let error = ctx.shared.borrow().last_error;
    let length = call(ctx, memory, "GetModuleFileNameW", &[0, buffer, CHARACTERS]).min(CHARACTERS - 1);
    ctx.shared.borrow_mut().last_error = error;
    let bytes = memory.read_bytes(buffer, length as usize * 2).unwrap_or_default();
    ctx.shared.borrow_mut().heap.free(buffer);
    bytes.chunks_exact(2).map(|pair| u16::from_le_bytes([pair[0], pair[1]])).collect()
}

/// Give the process starting its block and its PEB's FastPebLock (from
/// `SystemCalls::starting`, before any of its code runs).
pub fn install(ctx: &ApiContext, memory: &mut dyn GuestMemory) {
    let Some((peb, layout)) = peb(ctx, memory) else { return };
    let (params_at, lock_at) = peb_offsets(layout.x64);
    let image_path = image_path(ctx, memory);
    let command_line = crate::win32::command_line_wide(ctx, memory);
    let std = [-10i32, -11, -12].map(|which| u64::from(call(ctx, memory, "GetStdHandle", &[which as u32])));
    // (STARTF_USESHOWWINDOW, STARTF_USESTDHANDLES, STARTF_TITLEISLINKNAME:
    // what OTW keeps of its STARTUPINFO.)
    let (mut window_flags, show_window) = match ctx.shared.borrow().startup_show {
        Some(show) => (0x1, u32::from(show)),
        None => (0, 0),
    };
    if ctx.shared.borrow().std_given {
        window_flags |= 0x100;
    }
    let (window_flags, window_title) = match ctx.shared.borrow().startup_link.clone() {
        Some(link) => (window_flags | 0x800, wide_string(&link)),
        None => (window_flags, image_path.clone()),
    };
    let pid = ctx.shared.borrow().pid;
    let current_dir = String::from_utf8_lossy(&ctx.shared.borrow().current_dir).into_owned();
    let environment = environment(ctx);
    let values = Values {
        current_dir: with_backslash(&current_dir),
        image_path,
        command_line,
        window_title,
        desktop: wide_string(DESKTOP),
        environment,
        std,
        window_flags,
        show_window,
        process_group: crate::win32::dlls::registry::console().group_of(pid),
    };
    let (fast, handle) = new_fast_cwd(ctx, memory, layout);
    // One allocation: the block, then FastPebLock.
    let (sized, _) = block(layout, 0, 0, 0, &values);
    let lock_offset = (sized.len() as u32).next_multiple_of(16);
    let lock = fast_peb_lock(layout);
    // (In the process heap, as Windows' is: the FAST_CWD shares its
    // allocation.)
    let Some(base) = crate::win32::vmem::heap_alloc(ctx, memory, lock_offset + lock.len() as u32) else { return };
    let (bytes, _) = block(layout, u64::from(base), u64::from(fast), u64::from(handle), &values);
    let _ = memory.write_bytes(base, &bytes);
    let _ = memory.write_bytes(base + lock_offset, &lock);
    let _ = memory.write_ptr(peb + params_at, u64::from(base));
    let _ = memory.write_ptr(peb + lock_at, u64::from(base + lock_offset));
    ctx.shared.borrow_mut().process_parameters = State { block: base, fast_cwd: fast, environment: 0 };
}

/// The process's block, if OTW made it and the PEB still names it.
fn own_block(ctx: &ApiContext, memory: &mut dyn GuestMemory) -> Option<(State, Layout)> {
    let state = ctx.shared.borrow().process_parameters;
    if state.block == 0 {
        return None;
    }
    let (peb, layout) = peb(ctx, memory)?;
    let named = memory.read_ptr(peb + peb_offsets(layout.x64).0)?;
    (named == u64::from(state.block)).then_some((state, layout))
}

/// SetCurrentDirectory changed the process's current directory: a new
/// FAST_CWD with the new folder's handle; the old one's handle closed and
/// the old one freed, as Windows does.
pub fn current_directory_changed(ctx: &ApiContext, memory: &mut dyn GuestMemory) {
    let Some((state, layout)) = own_block(ctx, memory) else { return };
    let (fast, handle) = new_fast_cwd(ctx, memory, layout);
    if fast == 0 {
        return;
    }
    let block = state.block;
    let length = memory.read_bytes(fast + layout.fast_cwd()[3], 2).unwrap_or_default();
    let _ = memory.write_bytes(block + layout.dos_path(), &length);
    let _ = memory.write_ptr(block + layout.dos_path() + layout.ptr(), u64::from(fast + layout.fast_cwd()[5]));
    let _ = memory.write_ptr(block + layout.cwd_handle(), u64::from(handle));
    if state.fast_cwd != 0 {
        // (Its handle: the one in it now, which the program may have
        // put there in place of OTW's.)
        let old = memory.read_ptr(state.fast_cwd + layout.fast_cwd()[1]).unwrap_or(0) as u32;
        if old != 0 {
            let error = ctx.shared.borrow().last_error;
            crate::win32::ntfile::close_handle(ctx, memory, old);
            ctx.shared.borrow_mut().last_error = error;
        }
        ctx.shared.borrow_mut().heap.free(state.fast_cwd);
    }
    ctx.shared.borrow_mut().process_parameters.fast_cwd = fast;
}

/// SetStdHandle(`index`: 0 input, 1 output, 2 error) gave `handle`.
pub fn std_handle_changed(ctx: &ApiContext, memory: &mut dyn GuestMemory, index: usize, handle: u64) {
    let Some((state, layout)) = own_block(ctx, memory) else { return };
    let _ = memory.write_ptr(state.block + layout.std(index), handle);
}

/// SetEnvironmentVariable changed the environment: a new block of it,
/// its size, the version one more.
pub fn environment_changed(ctx: &ApiContext, memory: &mut dyn GuestMemory) {
    let Some((state, layout)) = own_block(ctx, memory) else { return };
    let bytes = units_bytes(&environment(ctx));
    let Some(at) = crate::win32::vmem::heap_alloc(ctx, memory, bytes.len() as u32) else { return };
    let _ = memory.write_bytes(at, &bytes);
    let block = state.block;
    let _ = memory.write_ptr(block + layout.environment(), u64::from(at));
    let _ = memory.write_ptr(block + layout.environment_size(), bytes.len() as u64);
    let version = memory.read_ptr(block + layout.environment_version()).unwrap_or(0);
    let _ = memory.write_ptr(block + layout.environment_version(), version + 1);
    if state.environment != 0 {
        ctx.shared.borrow_mut().heap.free(state.environment);
    }
    ctx.shared.borrow_mut().process_parameters.environment = at;
}

#[cfg(test)]
#[path = "procparams_tests.rs"]
mod tests;
