//! 64-bit programs on the 32-bit subsystem.
//!
//! A 64-bit process lives below 4 GiB like a 32-bit one, so its pointers
//! and handles fit the subsystem's 32-bit values; what differs is how they
//! are laid out. The x64 calling convention passes one argument per 64-bit
//! register or stack slot (so a 64-bit value passed by value is one
//! argument, not two), and every structure holding a pointer, handle or
//! `*_PTR` value has wider fields and different offsets.
//!
//! Calls from 64-bit code come here first. Arguments that point to such
//! structures are copied into 32-bit scratch copies before the subsystem
//! runs and copied back after it, structures in window messages are
//! translated in both directions (the subsystem sending to a 64-bit window
//! procedure, and the program sending to the subsystem's), and results are
//! widened to 64 bits. The subsystem's functions themselves stay 32-bit.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::collections::BTreeMap;

use crate::{
    kernel::{pe::ImportName, syscall::widen},
    win32::{ApiContext, ApiOutcome, GuestMemory},
};

/// One structure field.
#[derive(Clone, Copy, Debug)]
pub enum F {
    /// 32-bit value.
    D,
    /// 16-bit value.
    W,
    /// Byte.
    B,
    /// Pointer, handle or `*_PTR` value: 4 or 8 bytes.
    P,
    /// 64-bit value on both.
    Q,
    /// `n` 32-bit values (a RECT is `A(4)`).
    A(u32),
    /// `n` bytes, byte aligned (character arrays).
    Bytes(u32),
    /// No data: align the next field as a pointer (where a nested
    /// structure holding pointers starts).
    AlignP,
}

impl F {
    fn size_align(self, x64: bool) -> (u32, u32) {
        match self {
            F::D => (4, 4),
            F::W => (2, 2),
            F::B => (1, 1),
            F::P if x64 => (8, 8),
            F::P => (4, 4),
            F::Q => (8, 8),
            F::A(n) => (4 * n, 4),
            F::Bytes(n) => (n, 1),
            F::AlignP if x64 => (0, 8),
            F::AlignP => (0, 4),
        }
    }
}

/// A structure: its fields and whether its first field is its size.
#[derive(Clone, Copy, Debug)]
pub struct Layout {
    pub fields: &'static [F],
    pub sized: bool,
}

impl Layout {
    pub const fn new(fields: &'static [F]) -> Self {
        Self { fields, sized: false }
    }

    pub const fn sized(fields: &'static [F]) -> Self {
        Self { fields, sized: true }
    }

    /// Field offsets and the structure's size.
    fn offsets(&self, x64: bool) -> (Vec<u32>, u32) {
        let mut offsets = Vec::with_capacity(self.fields.len());
        let (mut at, mut max_align) = (0u32, 1u32);
        for field in self.fields {
            let (size, align) = field.size_align(x64);
            at = (at + align - 1) & !(align - 1);
            offsets.push(at);
            at += size;
            max_align = max_align.max(align);
        }
        (offsets, (at + max_align - 1) & !(max_align - 1))
    }

    pub fn size(&self, x64: bool) -> u32 {
        self.offsets(x64).1
    }
}

/// A structure in guest memory read and written in the layout of the
/// process it belongs to: field `i` is at its 32-bit or 64-bit offset, and
/// pointer-sized fields are 4 or 8 bytes.
pub struct View {
    va: u32,
    offsets: Vec<u32>,
    fields: &'static [F],
    x64: bool,
}

impl View {
    pub fn new<M: GuestMemory + ?Sized>(memory: &M, layout: &Layout, va: u32) -> Self {
        let x64 = memory.ptr_size() == 8;
        Self { va, offsets: layout.offsets(x64).0, fields: layout.fields, x64 }
    }

    /// The address of field `index`.
    pub fn at(&self, index: usize) -> u32 {
        self.va + self.offsets[index]
    }

    /// Field `index` (pointer-sized fields in full).
    pub fn get<M: GuestMemory + ?Sized>(&self, memory: &mut M, index: usize) -> u64 {
        let at = self.va + self.offsets[index];
        match self.fields[index] {
            F::P if self.x64 => memory.read_u64(at).unwrap_or(0),
            F::Q => memory.read_u64(at).unwrap_or(0),
            F::W => memory.read_bytes(at, 2).map(|b| u16::from_le_bytes([b[0], b[1]]) as u64).unwrap_or(0),
            F::B => memory.read_bytes(at, 1).map(|b| b[0] as u64).unwrap_or(0),
            _ => memory.read_u32(at).unwrap_or(0) as u64,
        }
    }

    /// Field `index` as a 32-bit value: a pointer-sized field's low half.
    pub fn get32<M: GuestMemory + ?Sized>(&self, memory: &mut M, index: usize) -> u32 {
        self.get(memory, index) as u32
    }

    /// Set field `index`; a pointer-sized field is written in full (the
    /// value widened as a 32-bit result would be).
    pub fn set<M: GuestMemory + ?Sized>(&self, memory: &mut M, index: usize, value: u32) {
        let at = self.va + self.offsets[index];
        match self.fields[index] {
            F::P if self.x64 => {
                let _ = memory.write_u64(at, widen(value));
            }
            F::W => {
                let _ = memory.write_bytes(at, &(value as u16).to_le_bytes());
            }
            F::B => {
                let _ = memory.write_bytes(at, &[value as u8]);
            }
            _ => {
                let _ = memory.write_u32(at, value);
            }
        }
    }

    /// Set a pointer-sized field to a full 64-bit value (in a 32-bit
    /// process, its low half).
    pub fn set_wide<M: GuestMemory + ?Sized>(&self, memory: &mut M, index: usize, value: u64) {
        let at = self.va + self.offsets[index];
        match self.fields[index] {
            F::Q => {
                let _ = memory.write_u64(at, value);
            }
            F::P if self.x64 => {
                let _ = memory.write_u64(at, value);
            }
            _ => self.set(memory, index, value as u32),
        }
    }
}

/// Fill a structure in the process's layout: zeroed, then its first fields
/// set to `values` in order; a sized structure gets its size first.
pub fn write_struct<M: GuestMemory + ?Sized>(memory: &mut M, layout: &Layout, va: u32, values: &[u32]) {
    if va == 0 {
        return;
    }
    let x64 = memory.ptr_size() == 8;
    let _ = memory.write_bytes(va, &vec![0u8; layout.size(x64) as usize]);
    let view = View::new(memory, layout, va);
    let first = usize::from(layout.sized);
    if layout.sized {
        view.set(memory, 0, layout.size(x64));
    }
    for (index, &value) in values.iter().enumerate() {
        view.set(memory, first + index, value);
    }
}

// ── Structures ───────────────────────────────────────────────────────────

use F::*;

pub const MSG: Layout = Layout::new(&[P, D, P, P, D, D, D]);
pub const WNDCLASS: Layout = Layout::new(&[D, P, D, D, P, P, P, P, P, P]);
pub const WNDCLASSEX: Layout = Layout::sized(&[D, D, P, D, D, P, P, P, P, P, P, P]);
/// WNDCLASS or WNDCLASSEX, and the index of its first WNDCLASS field (the
/// Ex form starts with cbSize).
pub fn window_class(ex: bool) -> (Layout, usize) {
    if ex { (WNDCLASSEX, 1) } else { (WNDCLASS, 0) }
}

pub const CREATESTRUCT: Layout = Layout::new(&[P, P, P, P, D, D, D, D, D, P, P, D]);
pub const PAINTSTRUCT: Layout = Layout::new(&[P, D, A(4), D, D, Bytes(32)]);
pub const WINDOWPOS: Layout = Layout::new(&[P, P, D, D, D, D, D]);
pub const NMHDR: Layout = Layout::new(&[P, P, D]);
pub const MENUITEMINFO: Layout = Layout::sized(&[D, D, D, D, D, P, P, P, P, P, D, P]);
pub const STARTUPINFO: Layout = Layout::sized(&[D, P, P, P, D, D, D, D, D, D, D, D, W, W, P, P, P, P]);
pub const SYSTEM_INFO: Layout = Layout::new(&[W, W, D, P, P, P, D, D, D, W, W]);
pub const MEMORY_BASIC_INFORMATION: Layout = Layout::new(&[P, P, D, P, D, D, D]);
pub const PROCESS_INFORMATION: Layout = Layout::new(&[P, P, D, D]);
pub const DRAWITEMSTRUCT: Layout = Layout::new(&[D, D, D, D, D, P, P, A(4), P]);
pub const MSGBOXPARAMS: Layout = Layout::sized(&[D, P, P, P, P, D, P, P, P, D]);
pub const SHELLEXECUTEINFO: Layout = Layout::sized(&[D, D, P, P, P, P, P, D, P, P, P, P, D, P, P]);
pub const OPENFILENAME: Layout = Layout::sized(&[
    D, P, P, P, P, D, D, P, D, P, D, P, P, D, W, W, P, P, P, P, P, D, D,
]);
pub const SHFILEOPSTRUCT: Layout = Layout::new(&[P, D, P, P, W, D, P, P]);
pub const LVITEM: Layout = Layout::new(&[D, D, D, D, D, P, D, D, P, D, D, D, P, D, D]);
pub const LVCOLUMN: Layout = Layout::new(&[D, D, D, P, D, D, D, D, D, D, D]);
pub const NMLISTVIEW: Layout = Layout::new(&[P, P, D, D, D, D, D, D, D, D, P]);
pub const NMTOOLBAR: Layout = Layout::new(&[P, P, D, D, AlignP, D, D, B, B, P, P, D, P, A(4)]);
pub const TVITEM: Layout = Layout::new(&[D, P, D, D, P, D, D, D, D, P]);
pub const PSHNOTIFY: Layout = Layout::new(&[P, P, D, P]);
pub const CBT_CREATEWND: Layout = Layout::new(&[P, P]);
pub const EDITSTREAM: Layout = Layout::new(&[P, D, P]);

/// Arguments passed by value as 64-bit quantities (two 32-bit arguments in
/// the subsystem's signature), by x64 argument index.
fn split_args(name: &str) -> &'static [usize] {
    match name {
        "SetFilePointerEx" => &[1],
        // A POINT by value: one 64-bit argument, two 32-bit ones.
        "MonitorFromPoint" | "WindowFromPoint" => &[0],
        "PtInRect" | "ChildWindowFromPoint" | "ChildWindowFromPointEx" | "RealChildWindowFromPoint"
        | "DragDetect" => &[1],
        "VerifyVersionInfoW" | "VerifyVersionInfoA" => &[2],
        "LockFileEx" | "UnlockFileEx" => &[],
        // IAudioClient::Initialize's buffer duration and period.
        "WASAPI_Client_Initialize" => &[3, 4],
        _ => &[],
    }
}

// ── Code above 4 GiB ─────────────────────────────────────────────────────
//
// The subsystem keeps a callback as a 32-bit value: a window class's
// procedure, a hook, a thread's start, a timer's procedure. A 64-bit
// program's function can lie above 4 GiB (an EXE linked there, JIT code in
// a high reservation), and its low half is then another address. Such an
// address is handed to the subsystem as a low *thunk* that jumps to the
// whole address: the subsystem keeps, compares and calls the thunk like
// any 32-bit code address, and the call lands where the program meant
// (#280). One thunk per address, made the first time it is seen; asked
// for again, a thunk gives back the address it stands for.

/// The size of one thunk.
const THUNK: u32 = 16;
/// The thunks of one page.
const THUNK_PAGE: u32 = 0x1000;

/// A process's thunks.
#[derive(Debug, Default)]
pub struct Thunks {
    by_target: BTreeMap<u64, u32>,
    by_thunk: BTreeMap<u32, u64>,
    /// The page being filled and the next free offset in it.
    page: u32,
    used: u32,
}

/// Whether a value is a user-mode address above 4 GiB (not a sign-extended
/// small negative value, such as a handle or a special window procedure).
pub fn is_high_code(address: u64) -> bool {
    address > u64::from(u32::MAX) && address < 0x0000_8000_0000_0000
}

/// A jump to `target` for an x64 or an ARM64 process: 16 bytes.
fn thunk_code(arm64: bool, target: u64) -> [u8; THUNK as usize] {
    let mut code = [0xCCu8; THUNK as usize];
    if arm64 {
        // ldr x16, #8; br x16; .quad target
        code[..4].copy_from_slice(&0x5800_0050u32.to_le_bytes());
        code[4..8].copy_from_slice(&0xD61F_0200u32.to_le_bytes());
        code[8..].copy_from_slice(&target.to_le_bytes());
    } else {
        // jmp [rip + 0]; .quad target
        code[..6].copy_from_slice(&[0xFF, 0x25, 0, 0, 0, 0]);
        code[6..14].copy_from_slice(&target.to_le_bytes());
    }
    code
}

/// A 64-bit program's code address as the subsystem keeps it: the address
/// itself below 4 GiB, a thunk that jumps to it above. A 32-bit process's
/// addresses always fit.
pub fn code<M: GuestMemory + ?Sized>(ctx: &ApiContext, memory: &mut M, address: u64) -> u32 {
    if !is_high_code(address) {
        return address as u32;
    }
    if let Some(&thunk) = ctx.shared.borrow().code_thunks.by_target.get(&address) {
        return thunk;
    }
    let (page, used) = {
        let shared = ctx.shared.borrow();
        (shared.code_thunks.page, shared.code_thunks.used)
    };
    let (page, used) = if page != 0 && used + THUNK <= THUNK_PAGE {
        (page, used)
    } else {
        // MEM_COMMIT | MEM_RESERVE, PAGE_EXECUTE_READ: the code is OTW's.
        match crate::win32::vmem::alloc(ctx, memory, 0, THUNK_PAGE, 0x3000, 0x20) {
            Ok(page) if page != 0 => (page, 0),
            _ => {
                eprintln!("[x64] no memory for a thunk to {address:#x}: called at its low half");
                return address as u32;
            }
        }
    };
    let thunk = page + used;
    let bytes = thunk_code(memory.is_arm64(), address);
    if memory.write_bytes(thunk, &bytes).is_none() {
        return address as u32;
    }
    memory.flush_instruction_cache(u64::from(thunk), u64::from(THUNK));
    let mut shared = ctx.shared.borrow_mut();
    let thunks = &mut shared.code_thunks;
    thunks.page = page;
    thunks.used = used + THUNK;
    thunks.by_target.insert(address, thunk);
    thunks.by_thunk.insert(thunk, address);
    if trace() {
        eprintln!("[x64] code {address:#x} is called through {thunk:#x}");
    }
    thunk
}

/// The code address a value the subsystem kept stands for: the whole
/// address for a thunk, the value itself otherwise.
pub fn code_target(ctx: &ApiContext, value: u32) -> u64 {
    let shared = ctx.shared.borrow();
    match shared.code_thunks.by_thunk.get(&value) {
        Some(&target) => target,
        None => u64::from(value),
    }
}

/// A code address in a pointer-sized field at `va` (a structure the
/// program filled in), as the subsystem keeps it.
pub fn read_code<M: GuestMemory + ?Sized>(ctx: &ApiContext, memory: &mut M, va: u32) -> u32 {
    let address = memory.read_ptr(va).unwrap_or(0);
    code(ctx, memory, address)
}

impl View {
    /// A code-address field ([`code`]).
    pub fn get_code<M: GuestMemory + ?Sized>(&self, ctx: &ApiContext, memory: &mut M, index: usize) -> u32 {
        let address = self.get(memory, index);
        code(ctx, memory, address)
    }

    /// Set a code-address field to what a kept value stands for
    /// ([`code_target`]).
    pub fn set_code<M: GuestMemory + ?Sized>(&self, ctx: &ApiContext, memory: &mut M, index: usize, value: u32) {
        self.set_wide(memory, index, code_target(ctx, value));
    }
}

/// The arguments (by x64 index) of a function of the subsystem's that are
/// code addresses it keeps or calls: a high one becomes a thunk. Looked up
/// only for a call with an argument above 4 GiB.
fn code_args(name: &str, args: &[u64]) -> &'static [usize] {
    let index = |i: usize| args.get(i).map_or(0, |&value| value as i32);
    match name {
        // ── Window procedures, hooks, timers, enumerations ──
        "CallWindowProcA" | "CallWindowProcW" | "EnumWindows" => &[0],
        "SetWindowsHookExA" | "SetWindowsHookExW" | "SetWindowsHookA" | "SetWindowsHookW" | "EnumChildWindows"
        | "EnumThreadWindows" | "EnumDesktopWindows" | "EnumPropsA" | "EnumPropsW" | "EnumPropsExA" | "EnumPropsExW"
        | "SetWindowSubclass" | "RemoveWindowSubclass" | "GetWindowSubclass" => &[1],
        "EnumDisplayMonitors" | "GrayStringA" | "GrayStringW" | "DrawStateA" | "DrawStateW" => &[2],
        "DialogBoxParamA" | "DialogBoxParamW" | "CreateDialogParamA" | "CreateDialogParamW" | "DialogBoxIndirectParamA"
        | "DialogBoxIndirectParamW" | "CreateDialogIndirectParamA" | "CreateDialogIndirectParamW" | "SetTimer"
        | "SetCoalescableTimer" => &[3],
        "SendMessageCallbackA" | "SendMessageCallbackW" => &[4],
        // GWLP_WNDPROC, GCLP_WNDPROC.
        "SetWindowLongPtrA" | "SetWindowLongPtrW" if index(1) == -4 => &[2],
        "SetClassLongPtrA" | "SetClassLongPtrW" if index(1) == -24 => &[2],
        // ── GDI enumerations ──
        "EnumFontFamiliesExA" | "EnumFontFamiliesExW" | "EnumFontFamiliesA" | "EnumFontFamiliesW" | "EnumFontsA"
        | "EnumFontsW" | "EnumObjects" | "EnumEnhMetaFile" | "EnumMetaFile" => &[2],
        "LineDDA" => &[4],
        // ── Threads, the thread pool, APCs, completion routines ──
        "CreateThread" | "CreateTimerQueueTimer" => &[2],
        "CreateRemoteThread" | "CreateRemoteThreadEx" => &[3],
        // (InitOnceExecuteOnce and thread-pool work have 64-bit forms.)
        "QueueUserAPC" | "QueueUserWorkItem" | "CreateThreadpoolTimer" | "CreateThreadpoolWait"
        | "CreateThreadpoolIo" | "FlsAlloc" | "RegisterApplicationRecoveryCallback" => &[0],
        "ReadFileEx" | "WriteFileEx" => &[4],
        // ── Resources and locales ──
        "EnumResourceNamesA" | "EnumResourceNamesW" | "EnumResourceNamesExA" | "EnumResourceNamesExW" => &[2],
        "EnumResourceTypesA" | "EnumResourceTypesW" | "EnumResourceTypesExA" | "EnumResourceTypesExW" => &[1],
        "EnumResourceLanguagesA" | "EnumResourceLanguagesW" | "EnumResourceLanguagesExA" | "EnumResourceLanguagesExW" => &[3],
        "EnumSystemLocalesA" | "EnumSystemLocalesW" | "EnumSystemCodePagesA" | "EnumSystemCodePagesW" | "EnumUILanguagesA"
        | "EnumUILanguagesW" | "EnumDateFormatsA" | "EnumDateFormatsW" | "EnumTimeFormatsA" | "EnumTimeFormatsW"
        | "EnumCalendarInfoA" | "EnumCalendarInfoW" => &[0],
        // ── Services ──
        "RegisterServiceCtrlHandlerA" | "RegisterServiceCtrlHandlerW" | "RegisterServiceCtrlHandlerExA"
        | "RegisterServiceCtrlHandlerExW" => &[1],
        _ => &[],
    }
}

/// Whether a function's result is a code address the subsystem kept
/// (a window's or a class's procedure), to be given back whole.
fn returns_code(name: &str, args: &[u64]) -> bool {
    let index = args.get(1).map_or(0, |&value| value as i32);
    match name {
        "GetWindowLongPtrA" | "GetWindowLongPtrW" | "SetWindowLongPtrA" | "SetWindowLongPtrW" => index == -4,
        "GetClassLongPtrA" | "GetClassLongPtrW" | "SetClassLongPtrA" | "SetClassLongPtrW" => index == -24,
        _ => false,
    }
}

// ── Calls from 64-bit code ───────────────────────────────────────────────

/// What a function is called, under its x64 name.
fn alias(name: &str) -> &str {
    match name {
        "GetWindowLongPtrW" => "GetWindowLongW",
        "GetWindowLongPtrA" => "GetWindowLongA",
        "SetWindowLongPtrW" => "SetWindowLongW",
        "SetWindowLongPtrA" => "SetWindowLongA",
        "GetClassLongPtrW" => "GetClassLongW",
        "GetClassLongPtrA" => "GetClassLongA",
        "SetClassLongPtrW" => "SetClassLongW",
        "SetClassLongPtrA" => "SetClassLongA",
        other => other,
    }
}

/// Functions only 64-bit programs call, with their argument counts.
pub(crate) fn x64_only(name: &str) -> Option<usize> {
    Some(match name {
        "InitializeCriticalSectionEx" => 3,
        "VerSetConditionMask" => 3,
        "RtlPcToFileHeader" => 2,
        _ => return None,
    })
}

fn by_name(name: &ImportName) -> Option<&str> {
    name.as_str()
}

/// The x64 argument count of an import.
pub fn arg_count(ctx: &ApiContext, dll: &str, name: &ImportName) -> Option<usize> {
    if crate::win32::is_ucrt(crate::win32::api_set_host(dll).unwrap_or(dll)) {
        return crate::win32::ucrt::arg_count(by_name(name)?);
    }
    // A 64-bit program's MSVCRT (MinGW builds): mostly the UCRT's functions.
    if crate::win32::msvcrt::is_msvcrt(dll) {
        return crate::win32::msvcrt64::arg_count(by_name(name)?);
    }
    if dll.eq_ignore_ascii_case("dwrite.dll") {
        return crate::win32::dwrite::arg_count(by_name(name)?);
    }
    if crate::win32::nt6::gdiplus::is_gdiplus(dll) {
        return crate::win32::nt6::gdiplus::arg_count(by_name(name)?);
    }
    if let Some(count) = by_name(name).and_then(|text| crate::win32::audio::arg_count(dll, text)) {
        return Some(count);
    }
    if let Some(text) = by_name(name).filter(|text| crate::win32::opengl::handles(dll, text)) {
        return crate::win32::opengl::arg_count(text, true);
    }
    if let Some(text) = by_name(name).filter(|text| crate::win32::d3d11::handles(dll, text)) {
        return crate::win32::d3d11::arg_count(text);
    }
    if let Some(count) = by_name(name).and_then(crate::win32::taskschd::arg_count) {
        return Some(count);
    }
    if let Some(count) = by_name(name).and_then(crate::win32::winrt::arg_count) {
        return Some(count);
    }
    if let Some(count) = by_name(name).and_then(crate::win32::console::arg_count) {
        return Some(count);
    }
    if let Some(count) = by_name(name).and_then(crate::win32::procs::api::arg_count) {
        return Some(count);
    }
    if let Some(count) = by_name(name).and_then(crate::win32::sandbox::arg_count) {
        return Some(count);
    }
    if let Some(count) = by_name(name).and_then(crate::win32::ipc::arg_count) {
        return Some(count);
    }
    if let Some(count) = by_name(name).and_then(crate::win32::seh64::arg_count) {
        return Some(count);
    }
    if let Some(count) = by_name(name).and_then(crate::win32::nt::arg_count) {
        return Some(count);
    }
    if let Some(count) = by_name(name).and_then(crate::win32::nt6::arg_count) {
        return Some(count);
    }
    if let Some(text) = by_name(name) {
        if let Some(count) = x64_only(text) {
            return Some(count);
        }
        let text = alias(text);
        let count = crate::kernel::syscall::SystemCalls::arg_count(ctx, dll, &ImportName::ByName(text.into()))?;
        return Some(count - split_args(text).len());
    }
    crate::kernel::syscall::SystemCalls::arg_count(ctx, dll, name)
}

fn trace() -> bool {
    std::env::var_os("OTW_TRACE_X64").is_some()
}

/// Perform a call from 64-bit code.
pub fn call(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    dll: &str,
    name: &ImportName,
    args: &crate::kernel::syscall::Args,
    caller: u32,
) -> Option<ApiOutcome> {
    let count = args.len();
    let args = args.all_wide();
    // What confines the process (`sandbox`): checked before anything runs.
    if let Some(outcome) = by_name(name).and_then(|text| crate::win32::sandbox::call(ctx, memory, dll, text, &args[..count.min(args.len())])) {
        return Some(outcome);
    }
    if std::env::var_os("OTW_TRACE_HIGH").is_some() {
        if let Some(high) = args.iter().take(count).find(|&&a| a > u32::MAX as u64 && crate::win32::vmem::owns_high(ctx, a)) {
            eprintln!("[high] {dll}!{name:?} gets {high:#x} (args {:x?})", &args[..count.min(args.len())]);
        }
    }
    if crate::win32::is_ucrt(crate::win32::api_set_host(dll).unwrap_or(dll)) {
        return crate::win32::ucrt::call(ctx, memory, by_name(name)?, args);
    }
    if crate::win32::msvcrt::is_msvcrt(dll) {
        return crate::win32::msvcrt64::call(ctx, memory, by_name(name)?, args);
    }
    if dll.eq_ignore_ascii_case("dwrite.dll") {
        return crate::win32::dwrite::call(ctx, memory, by_name(name)?, args);
    }
    if crate::win32::nt6::gdiplus::is_gdiplus(dll) {
        return crate::win32::nt6::gdiplus::call(ctx, memory, by_name(name)?, args);
    }
    if let Some(text) = by_name(name).filter(|text| crate::win32::audio::arg_count(dll, text).is_some()) {
        return crate::win32::audio::call(ctx, memory, dll, text, args);
    }
    if let Some(text) = by_name(name).filter(|text| crate::win32::opengl::handles(dll, text)) {
        return crate::win32::opengl::call(ctx, memory, text, args, true);
    }
    if let Some(text) = by_name(name).filter(|text| crate::win32::d3d11::handles(dll, text)) {
        return crate::win32::d3d11::call(ctx, memory, text, args);
    }
    if let Some(text) = by_name(name).filter(|text| text.starts_with("TS_")) {
        return crate::win32::taskschd::call(ctx, memory, text, args);
    }
    if let Some(text) = by_name(name).filter(|text| text.starts_with("WR_")) {
        return crate::win32::winrt::call(ctx, memory, text, args);
    }
    if crate::win32::sync::preempt(ctx, memory) {
        // The thread comes off the CPU; the call is made again when it
        // next runs.
        return Some(ApiOutcome::wide(0, count));
    }
    if let Some(outcome) = by_name(name).and_then(|text| crate::win32::console::call_any(ctx, memory, text, args)) {
        return Some(outcome);
    }
    crate::win32::ipc::adopt_files(ctx, &args[..count.min(args.len())]);
    if let Some(outcome) = by_name(name).and_then(|text| crate::win32::procs::api::call(ctx, memory, text, args)) {
        return Some(outcome);
    }
    if let Some(outcome) = by_name(name).and_then(|text| crate::win32::ipc::call(ctx, memory, text, args)) {
        return Some(outcome);
    }
    if let Some(outcome) = by_name(name).and_then(|text| crate::win32::seh64::call(ctx, memory, text, args)) {
        return Some(outcome);
    }
    if let Some(outcome) = by_name(name).and_then(|text| crate::win32::nt::call(ctx, memory, text, args)) {
        return Some(outcome);
    }
    if let Some(outcome) = by_name(name).and_then(|text| crate::win32::nt6::call(ctx, memory, text, args)) {
        return Some(outcome);
    }
    let text = by_name(name).map(str::to_owned);
    if let Some(text) = text.as_deref() {
        if let Some(value) = x64_function(ctx, memory, text, args) {
            return Some(ApiOutcome::wide(value, count));
        }
    }
    let x64_name = text.as_deref().unwrap_or("");
    // Code above 4 GiB: thunks (most calls have no argument up there, and
    // skip the lookup).
    let code_args = if args.iter().any(|&value| is_high_code(value)) { code_args(x64_name, args) } else { &[] };
    let returns_code = returns_code(x64_name, args);
    let text = text.as_deref().map(alias);
    let name = match text {
        Some(text) => ImportName::ByName(text.to_owned()),
        None => name.clone(),
    };
    // 64-bit values by value become their two halves.
    let splits = text.map(split_args).unwrap_or(&[]);
    let mut narrow_args: Vec<u32> = Vec::with_capacity(args.len() + splits.len());
    for (index, &value) in args.iter().enumerate() {
        narrow_args.push(if code_args.contains(&index) { code(ctx, memory, value) } else { value as u32 });
        if splits.contains(&index) {
            narrow_args.push((value >> 32) as u32);
        }
    }
    if trace() {
        eprintln!("[x64] {dll}!{} {:x?} -> {:x?}", name.display(), args, narrow_args);
    }
    let outcome: Option<ApiOutcome> = crate::win32::dispatch_with_memory(ctx, memory, dll, &name, &narrow_args, caller);
    let outcome = outcome?;
    let value = match outcome.wide {
        Some(value) => value,
        None if returns_code && code_target(ctx, outcome.value) != u64::from(outcome.value) => code_target(ctx, outcome.value),
        None => widen(outcome.value),
    };
    if trace() {
        eprintln!("[x64]   = {value:#x}");
    }
    Some(ApiOutcome { value: value as u32, wide: Some(value), arg_count: count, exit_code: outcome.exit_code })
}

/// Functions with a 64-bit form of their own.
fn x64_function(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u64]) -> Option<u64> {
    let call = |memory: &mut dyn GuestMemory, function: &str, narrow: &[u32]| {
        crate::win32::dispatch_with_memory(ctx, memory, "KERNEL32.dll", &ImportName::ByName(function.into()), narrow, 0)
            .map(|o| widen(o.value))
            .unwrap_or(0)
    };
    Some(match name {
        "InitializeCriticalSectionEx" => call(memory, "InitializeCriticalSection", &[args[0] as u32]).max(1),
        // VerSetConditionMask(mask, type bit, condition): three bits per type.
        "VerSetConditionMask" => {
            let (mut mask, types, condition) = (args[0], args[1] as u32, args[2] & 7);
            for bit in 0..8 {
                if types & (1 << bit) != 0 {
                    mask |= condition << (bit * 3);
                }
            }
            mask
        }
        "RtlPcToFileHeader" => {
            let base = module_base(ctx, args[0] as u32);
            let _ = memory.write_bytes(args[1] as u32, &(base as u64).to_le_bytes());
            base as u64
        }
        "InitOnceExecuteOnce" | "CreateThreadpoolWork" | "SubmitThreadpoolWork" | "TrySubmitThreadpoolCallback" => {
            crate::win32::modern::call64(ctx, memory, name, args)?
        }
        _ => return None,
    })
}

fn module_base(ctx: &ApiContext, address: u32) -> u32 {
    ctx.modules
        .borrow()
        .iter()
        .find(|m| address >= m.image_base && address < m.image_base + m.size)
        .map(|m| m.image_base)
        .unwrap_or(0)
}

// ── Calls into 64-bit code ───────────────────────────────────────────────

/// Call a 64-bit window procedure with a message from the subsystem (its
/// structures are already in the process's layout).
pub fn call_proc<M: GuestMemory + ?Sized>(
    _ctx: &ApiContext,
    memory: &mut M,
    proc_va: u32,
    hwnd: u32,
    msg: u32,
    wparam: u32,
    lparam: u32,
) -> Option<u32> {
    memory.call_guest(proc_va, &[hwnd, msg, wparam, lparam])
}

/// Call a 64-bit hook procedure: CBT window creation passes a structure
/// pointing to a CREATESTRUCT; window-procedure hooks pass the message.
pub fn call_hook<M: GuestMemory + ?Sized>(
    _ctx: &ApiContext,
    memory: &mut M,
    proc_va: u32,
    _kind: i32,
    code: u32,
    wparam: u32,
    lparam: u32,
) -> Option<u32> {
    memory.call_guest(proc_va, &[code, wparam, lparam])
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::*;

    /// #114: what Firefox looks up with GetProcAddress later in its start.
    #[test]
    fn kernel32_has_what_firefox_looks_up_late() {
        let ctx = ApiContext::default();
        for (name, count) in [("IsValidLocaleName", 1), ("FlsGetValue2", 1)] {
            assert_eq!(arg_count(&ctx, "KERNEL32.dll", &ImportName::ByName(name.into())), Some(count), "{name}");
        }
        assert!(crate::win32::native::kernel_native("FlsGetValue2").is_some(), "the program runs it itself");
    }

    #[test]
    fn layouts_have_their_windows_sizes() {
        for (layout, x86, x64) in [
            (MSG, 28, 48),
            (WNDCLASS, 40, 72),
            (WNDCLASSEX, 48, 80),
            (CREATESTRUCT, 48, 80),
            (PAINTSTRUCT, 64, 72),
            (WINDOWPOS, 28, 40),
            (NMHDR, 12, 24),
            (MENUITEMINFO, 48, 80),
            (STARTUPINFO, 68, 104),
            (SYSTEM_INFO, 36, 48),
            (MEMORY_BASIC_INFORMATION, 28, 48),
            (PROCESS_INFORMATION, 16, 24),
            (DRAWITEMSTRUCT, 48, 64),
            (OPENFILENAME, 88, 152),
        ] {
            assert_eq!((layout.size(false), layout.size(true)), (x86, x64), "{layout:?}");
        }
    }

    #[test]
    fn views_use_the_process_layout() {
        struct Flat(Vec<u8>, u32);
        impl GuestMemory for Flat {
            fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
                self.0.get(va as usize..va as usize + len).map(<[u8]>::to_vec)
            }
            fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
                self.0.get_mut(va as usize..va as usize + bytes.len())?.copy_from_slice(bytes);
                Some(())
            }
            fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
                self.write_bytes(va, &value.to_le_bytes())
            }
            fn ptr_size(&self) -> u32 {
                self.1
            }
        }
        for size in [4, 8] {
            let mut memory = Flat(vec![0xAA; 80], size);
            write_struct(&mut memory, &MSG, 16, &[0x1234, 0x0201, 0xFFFF_FFFF, 0x0040_1000, 99, 5, 6]);
            let view = View::new(&memory, &MSG, 16);
            assert_eq!(view.get32(&mut memory, 1), 0x0201);
            assert_eq!(view.get32(&mut memory, 3), 0x0040_1000);
            if size == 8 {
                // Pointer-sized fields are written in full: -1 stays -1.
                assert_eq!(view.get(&mut memory, 2), u64::MAX);
                assert_eq!(&memory.0[24..28], &0x0201u32.to_le_bytes());
            } else {
                assert_eq!(&memory.0[20..24], &0x0201u32.to_le_bytes());
            }
        }
    }

    // ── Code above 4 GiB (#280) ──

    mod high_code {
        #[allow(unused_imports)]
        use crate::platform as std;
        #[allow(unused_imports)]
        use crate::platform::prelude::*;
        use super::super::*;
        use crate::win32::nt6::testing::{wide, x64, x86, Calls, HIGH};
        use crate::win32::GuestWindow;

        /// Another function above 4 GiB, also with a low half of its own.
        const HIGH2: u64 = 0x1_3456_7890;
        const HWND: u32 = 0x10;

        fn memory() -> (ApiContext, Calls) {
            let (ctx, sparse) = x64();
            (ctx, Calls::new(sparse))
        }

        /// A 64-bit program's call, as its import makes it.
        fn call(ctx: &ApiContext, memory: &mut Calls, dll: &str, name: &str, args: &[u64]) -> u64 {
            let args = crate::kernel::syscall::Args::new(args.to_vec(), true);
            let outcome = super::super::call(ctx, memory, dll, &ImportName::ByName(name.into()), &args, 0);
            let outcome = outcome.unwrap_or_else(|| panic!("{name} not handled"));
            outcome.wide.unwrap_or(u64::from(outcome.value))
        }

        /// The whole address that code the subsystem kept or called (`at`)
        /// reaches: a low thunk that jumps there.
        fn reaches(ctx: &ApiContext, memory: &mut Calls, at: u64) -> u64 {
            let at = u32::try_from(at).unwrap_or_else(|_| panic!("{at:#x}: the subsystem keeps 32-bit code addresses"));
            let target = code_target(ctx, at);
            assert_ne!(target, u64::from(at), "{at:#x} is a thunk");
            assert_eq!(memory.read_bytes(at, THUNK as usize).unwrap(), thunk_code(memory.arm64, target), "the thunk at {at:#x}");
            target
        }

        fn window(ctx: &ApiContext, wndproc: u32) {
            ctx.shared.borrow_mut().gui.windows.push(GuestWindow {
                hwnd: HWND,
                class: "Thunked".into(),
                wndproc,
                visible: true,
                width: 100,
                height: 100,
                ..Default::default()
            });
        }

        #[test]
        fn a_high_address_is_kept_as_one_low_thunk_that_jumps_to_it() {
            for arm64 in [false, true] {
                let (ctx, mut memory) = memory();
                memory.arm64 = arm64;
                let thunk = code(&ctx, &mut memory, HIGH);
                assert!(thunk != HIGH as u32 && thunk != 0, "{thunk:#x}: not the low half");
                assert_eq!(reaches(&ctx, &mut memory, thunk.into()), HIGH);
                assert_eq!(code(&ctx, &mut memory, HIGH), thunk, "one thunk per address");
                let other = code(&ctx, &mut memory, HIGH2);
                assert_eq!(other, thunk + THUNK, "the next one beside it");
                assert_eq!(reaches(&ctx, &mut memory, other.into()), HIGH2);
                // Low code, and sign-extended values (handles, special
                // procedures), stay as they are.
                assert_eq!(code(&ctx, &mut memory, 0x1_4000), 0x1_4000);
                assert_eq!(code(&ctx, &mut memory, u64::MAX), u32::MAX);
                assert_eq!(code(&ctx, &mut memory, 0xFFFF_FFFF_FFFF_0123), 0xFFFF_0123);
                assert_eq!(code_target(&ctx, 0x1_4000), 0x1_4000);
            }
            assert_eq!(&thunk_code(false, HIGH)[..14], &[0xFF, 0x25, 0, 0, 0, 0, 0x80, 0x67, 0x45, 0x23, 1, 0, 0, 0], "jmp [rip]; .quad HIGH");
        }

        #[test]
        fn thunk_pages_fill_before_another_is_mapped() {
            let (ctx, mut memory) = memory();
            let first = code(&ctx, &mut memory, HIGH);
            for n in 1..THUNK_PAGE / THUNK {
                assert_eq!(code(&ctx, &mut memory, HIGH + 0x100 * u64::from(n)), first + n * THUNK);
            }
            let next = code(&ctx, &mut memory, HIGH2);
            assert_ne!(next & !(THUNK_PAGE - 1), first & !(THUNK_PAGE - 1), "a page of its own");
            assert_eq!(reaches(&ctx, &mut memory, next.into()), HIGH2);
        }

        #[cfg(feature = "emulator")]
        #[test]
        fn an_x64_thunk_runs_the_whole_address() {
            use core::cell::RefCell;
            use alloc::rc::Rc;
            use unicorn_engine::{unicorn_const::{Arch, Mode}, Prot, RegisterX86 as Reg, Unicorn};
            const THUNK_AT: u64 = 0x10000;
            const RETURN: u64 = 0x11000;
            const STACK: u64 = 0x40000;
            let page = HIGH & !0xFFF;
            let mut uc = Unicorn::new(Arch::X86, Mode::MODE_64).unwrap();
            for base in [THUNK_AT, RETURN, STACK, page, page & 0xFFFF_FFFF] {
                uc.mem_map(base, 0x1000, Prot::ALL).unwrap();
            }
            uc.mem_write(THUNK_AT, &thunk_code(false, HIGH)).unwrap();
            for at in [HIGH, HIGH & 0xFFFF_FFFF] {
                uc.mem_write(at, &[0xC3]).unwrap(); // ret
            }
            uc.mem_write(RETURN, &[0xF4]).unwrap();
            let hits: Rc<RefCell<Vec<(u64, u64)>>> = Rc::default();
            for at in [HIGH, HIGH & 0xFFFF_FFFF] {
                let hits = hits.clone();
                uc.add_code_hook(at, at, move |uc, address, _| hits.borrow_mut().push((address, uc.reg_read(Reg::RCX).unwrap()))).unwrap();
            }
            let sp = STACK + 0x800;
            uc.mem_write(sp, &RETURN.to_le_bytes()).unwrap();
            uc.reg_write(Reg::RSP, sp).unwrap();
            uc.reg_write(Reg::RCX, 0x1_0000_0042).unwrap();
            uc.emu_start(THUNK_AT, RETURN, 0, 1000).unwrap();
            assert_eq!(*hits.borrow(), [(HIGH, 0x1_0000_0042)], "the whole address, its arguments untouched");
            assert_eq!(uc.reg_read(Reg::RSP).unwrap(), sp + 8, "a jump: no frame of its own");
        }

        #[cfg(feature = "emulator")]
        #[test]
        fn an_arm64_thunk_runs_the_whole_address() {
            use core::cell::RefCell;
            use alloc::rc::Rc;
            use unicorn_engine::{unicorn_const::{Arch, Mode}, Prot, RegisterARM64 as Reg, Unicorn};
            const THUNK_AT: u64 = 0x10000;
            const RETURN: u64 = 0x11000;
            let page = HIGH & !0xFFF;
            let mut uc = Unicorn::new(Arch::ARM64, Mode::LITTLE_ENDIAN).unwrap();
            for base in [THUNK_AT, RETURN, page, page & 0xFFFF_FFFF] {
                uc.mem_map(base, 0x1000, Prot::ALL).unwrap();
            }
            uc.mem_write(THUNK_AT, &thunk_code(true, HIGH)).unwrap();
            for at in [HIGH, HIGH & 0xFFFF_FFFF] {
                uc.mem_write(at, &0xD65F_03C0u32.to_le_bytes()).unwrap(); // ret
            }
            let hits: Rc<RefCell<Vec<(u64, u64)>>> = Rc::default();
            for at in [HIGH, HIGH & 0xFFFF_FFFF] {
                let hits = hits.clone();
                uc.add_code_hook(at, at, move |uc, address, _| hits.borrow_mut().push((address, uc.reg_read(Reg::X0).unwrap()))).unwrap();
            }
            uc.reg_write(Reg::LR, RETURN).unwrap();
            uc.reg_write(Reg::X0, 0x1_0000_0042).unwrap();
            uc.emu_start(THUNK_AT, RETURN, 0, 1000).unwrap();
            assert_eq!(*hits.borrow(), [(HIGH, 0x1_0000_0042)], "the whole address, its arguments untouched");
        }

        #[test]
        fn a_window_class_procedure_above_4_gib_is_called_whole_and_given_back_whole() {
            let (ctx, mut memory) = memory();
            let class = 0x5000;
            memory.write_bytes(0x2_0000, &wide("Thunked")).unwrap();
            write_struct(&mut memory, &WNDCLASSEX, class, &[0x3]);
            let view = View::new(&memory, &WNDCLASSEX, class);
            view.set_wide(&mut memory, 2, HIGH);
            view.set_wide(&mut memory, 10, 0x2_0000);
            assert_ne!(call(&ctx, &mut memory, "USER32.dll", "RegisterClassExW", &[u64::from(class)]), 0);
            let kept = ctx.shared.borrow().gui.classes.iter().find(|c| c.name == "Thunked").map(|c| c.wndproc).unwrap();
            assert_eq!(reaches(&ctx, &mut memory, kept.into()), HIGH);
            // GetClassInfoExW gives the procedure back as the program set it.
            let info: u32 = 0x6000;
            assert_ne!(call(&ctx, &mut memory, "USER32.dll", "GetClassInfoExW", &[0, 0x2_0000, u64::from(info)]), 0);
            assert_eq!(View::new(&memory, &WNDCLASSEX, info).get(&mut memory, 2), HIGH);
            // Its windows' messages go to the thunk.
            window(&ctx, 0);
            call(&ctx, &mut memory, "USER32.dll", "SendMessageW", &[u64::from(HWND), 0x400, 1, 2]);
            let (called, args) = memory.calls.last().cloned().expect("the procedure is called");
            assert_eq!(args, [u64::from(HWND), 0x400, 1, 2]);
            assert_eq!(reaches(&ctx, &mut memory, called), HIGH);
        }

        #[test]
        fn a_subclass_procedure_above_4_gib_is_kept_given_back_and_called_whole() {
            let (ctx, mut memory) = memory();
            window(&ctx, 0x0040_1000);
            const GWLP_WNDPROC: u64 = (-4i64) as u64;
            let previous = call(&ctx, &mut memory, "USER32.dll", "SetWindowLongPtrW", &[u64::from(HWND), GWLP_WNDPROC, HIGH]);
            assert_eq!(previous, 0x0040_1000);
            assert_eq!(call(&ctx, &mut memory, "USER32.dll", "GetWindowLongPtrW", &[u64::from(HWND), GWLP_WNDPROC]), HIGH);
            assert_eq!(
                call(&ctx, &mut memory, "USER32.dll", "SetWindowLongPtrW", &[u64::from(HWND), GWLP_WNDPROC, HIGH2]),
                HIGH,
                "the previous one, whole"
            );
            call(&ctx, &mut memory, "USER32.dll", "SendMessageW", &[u64::from(HWND), 0x401, 0, 0]);
            let called = memory.calls.last().unwrap().0;
            assert_eq!(reaches(&ctx, &mut memory, called), HIGH2);
            // The subclass hands a message on to the procedure it replaced.
            call(&ctx, &mut memory, "USER32.dll", "CallWindowProcW", &[HIGH, u64::from(HWND), 0x402, 3, 4]);
            let (called, args) = memory.calls.last().cloned().unwrap();
            assert_eq!(args, [u64::from(HWND), 0x402, 3, 4]);
            assert_eq!(reaches(&ctx, &mut memory, called), HIGH);
            // Other values set that way are data, kept as before.
            const GWLP_USERDATA: u64 = (-21i64) as u64;
            call(&ctx, &mut memory, "USER32.dll", "SetWindowLongPtrW", &[u64::from(HWND), GWLP_USERDATA, 0x1234]);
            assert_eq!(call(&ctx, &mut memory, "USER32.dll", "GetWindowLongPtrW", &[u64::from(HWND), GWLP_USERDATA]), 0x1234);
        }

        #[test]
        fn a_hook_above_4_gib_is_kept_whole() {
            let (ctx, mut memory) = memory();
            assert_ne!(call(&ctx, &mut memory, "USER32.dll", "SetWindowsHookExW", &[3, HIGH, 0, 0]), 0);
            let kept = ctx.shared.borrow().gui.hooks.last().unwrap().proc_va;
            assert_eq!(reaches(&ctx, &mut memory, kept.into()), HIGH);
        }

        #[test]
        fn a_timer_procedure_above_4_gib_is_called_whole() {
            let (ctx, mut memory) = memory();
            window(&ctx, 0x0040_1000);
            call(&ctx, &mut memory, "USER32.dll", "SetTimer", &[u64::from(HWND), 7, 10, HIGH]);
            let kept = ctx.shared.borrow().gui.timers.last().unwrap().proc_va;
            assert_eq!(reaches(&ctx, &mut memory, kept.into()), HIGH);
            let message = crate::win32::GuestMessage { hwnd: HWND, message: 0x113, wparam: 7, lparam: kept };
            crate::win32::user::dispatch_message(&ctx, &mut memory, message);
            let called = memory.calls.last().unwrap().0;
            assert_eq!(reaches(&ctx, &mut memory, called), HIGH);
        }

        #[test]
        fn an_enumeration_callback_above_4_gib_is_called_whole() {
            let (ctx, mut memory) = memory();
            window(&ctx, 0x0040_1000);
            memory.result = 1;
            assert_eq!(call(&ctx, &mut memory, "USER32.dll", "EnumWindows", &[HIGH, 0x42]), 1);
            let (called, args) = memory
                .calls
                .iter()
                .find(|(_, args)| args.first() == Some(&u64::from(HWND)))
                .cloned()
                .expect("called for the window");
            assert_eq!(args, [u64::from(HWND), 0x42]);
            assert_eq!(reaches(&ctx, &mut memory, called), HIGH);
        }

        #[test]
        fn a_thread_start_above_4_gib_is_kept_whole() {
            let (ctx, mut memory) = memory();
            assert_ne!(call(&ctx, &mut memory, "KERNEL32.dll", "CreateThread", &[0, 0, HIGH, 0x99, 0, 0]), 0);
            // The thread's start and parameter, by its parameter.
            let start_of = |parameter: u32| ctx.shared.borrow().sync.starts.values().find(|s| s.1 == parameter).expect("a start").0;
            let start = start_of(0x99);
            assert_eq!(reaches(&ctx, &mut memory, start.into()), HIGH);
            // The C runtime's _beginthreadex too.
            assert_ne!(call(&ctx, &mut memory, "ucrtbase.dll", "_beginthreadex", &[0, 0, HIGH2, 0x98, 0, 0]), 0);
            let start = start_of(0x98);
            assert_eq!(reaches(&ctx, &mut memory, start.into()), HIGH2);
        }

        #[test]
        fn run_once_and_thread_pool_callbacks_above_4_gib_get_their_whole_address_and_context() {
            let (ctx, mut memory) = memory();
            memory.result = 1;
            const CONTEXT: u64 = 0x1_0000_0042;
            // InitOnceExecuteOnce(once, function, parameter, &context)
            assert_eq!(call(&ctx, &mut memory, "KERNEL32.dll", "InitOnceExecuteOnce", &[0x600, HIGH, CONTEXT, 0]), 1);
            assert_eq!(memory.calls, [(HIGH, vec![0x600, CONTEXT, 0])]);
            assert_eq!(call(&ctx, &mut memory, "KERNEL32.dll", "InitOnceExecuteOnce", &[0x600, HIGH, CONTEXT, 0]), 1, "done");
            assert_eq!(memory.calls.len(), 1, "once");
            memory.calls.clear();
            assert_eq!(call(&ctx, &mut memory, "KERNEL32.dll", "TrySubmitThreadpoolCallback", &[HIGH, CONTEXT, 0]), 1);
            assert_eq!(memory.calls, [(HIGH, vec![0, CONTEXT])]);
            memory.calls.clear();
            let work = call(&ctx, &mut memory, "KERNEL32.dll", "CreateThreadpoolWork", &[HIGH2, CONTEXT, 0]);
            assert_ne!(work, 0);
            call(&ctx, &mut memory, "KERNEL32.dll", "SubmitThreadpoolWork", &[work]);
            assert_eq!(memory.calls, [(HIGH2, vec![0, CONTEXT, work])]);
        }

        #[test]
        fn a_rich_edit_stream_callback_above_4_gib_is_called_whole_with_its_cookie() {
            // EDITSTREAM { DWORD_PTR cookie; DWORD error; callback }: the
            // callback at offset 16 in a 64-bit process.
            let (ctx, mut memory) = memory();
            let stream = 0x7000;
            memory.write_bytes(stream, &0x1_0000_0042u64.to_le_bytes()).unwrap();
            memory.write_bytes(stream + 16, &HIGH.to_le_bytes()).unwrap();
            memory.result = 1; // an error: nothing read
            crate::win32::controls::rich_edit_proc(&ctx, &mut memory, HWND, 0x449, 1, stream);
            let (called, args) = memory.calls.first().cloned().expect("the callback is called");
            assert_eq!(called, HIGH);
            assert_eq!((args[0], args[2]), (0x1_0000_0042, 4096));
        }

        #[test]
        fn code_arguments_are_arguments_the_functions_have() {
            let ctx = ApiContext::default();
            ctx.shared.borrow_mut().x64 = true;
            let names = [
                "CallWindowProcW", "SetWindowsHookExW", "DialogBoxParamW", "CreateDialogParamW", "SetTimer", "EnumWindows",
                "EnumChildWindows", "EnumThreadWindows", "EnumFontFamiliesExW", "EnumResourceNamesW", "CreateThread",
                "QueueUserAPC", "RegisterServiceCtrlHandlerExW", "RegisterServiceCtrlHandlerW", "EnumDisplayMonitors",
                "SetWindowSubclass", "GrayStringW",
            ];
            for name in names {
                let indices = code_args(name, &[0; 8]);
                assert!(!indices.is_empty(), "{name}");
                let import = ImportName::ByName(name.into());
                let count = ["USER32.dll", "KERNEL32.dll", "GDI32.dll", "ADVAPI32.dll", "COMCTL32.dll"]
                    .into_iter()
                    .find_map(|dll| arg_count(&ctx, dll, &import))
                    .unwrap_or_else(|| panic!("{name} is not implemented"));
                assert!(indices.iter().all(|&index| index < count), "{name}: {indices:?} of {count}");
            }
        }

        #[test]
        fn a_32_bit_program_keeps_its_addresses_as_they_are() {
            let (ctx, sparse) = x86();
            let mut memory = Calls::new(sparse);
            memory.write_bytes(0x2_0000, b"Narrow\0").unwrap();
            // WNDCLASSA: style, procedure, ..., class name (field 9).
            write_struct(&mut memory, &WNDCLASS, 0x5000, &[0, 0x0040_1000, 0, 0, 0, 0, 0, 0, 0, 0x2_0000]);
            let import = ImportName::ByName("RegisterClassA".into());
            let args = crate::kernel::syscall::Args::narrow(&[0x5000]);
            assert!(crate::kernel::syscall::SystemCalls::call(&ctx, &mut memory, "USER32.dll", &import, &args, 0).is_some());
            let kept = ctx.shared.borrow().gui.classes.iter().find(|c| c.name == "Narrow").map(|c| c.wndproc);
            assert_eq!(kept, Some(0x0040_1000));
            assert!(ctx.shared.borrow().code_thunks.by_target.is_empty());
        }
    }
}
