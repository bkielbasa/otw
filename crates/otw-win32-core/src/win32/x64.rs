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

use core::cell::Cell;
use std::collections::{BTreeMap, VecDeque};

use crate::{
    kernel::{pe::ImportName, syscall::widen},
    win32::{ApiContext, ApiOutcome, GuestMemory, GuestMemoryAt},
};

mod derived;
mod image_args;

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
    /// The field's size and alignment in a 32-bit or a 64-bit process.
    pub(crate) fn size_align(self, x64: bool) -> (u32, u32) {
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
    pub(crate) fn offsets(&self, x64: bool) -> (Vec<u32>, u32) {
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
    /// Whole: a 64-bit program's structure may be above 4 GiB (#1919).
    va: u64,
    offsets: Vec<u32>,
    fields: &'static [F],
    x64: bool,
}

impl View {
    pub fn new(memory: &dyn GuestMemory, layout: &Layout, va: u32) -> Self {
        Self::new_at(memory, layout, u64::from(va))
    }

    /// A view of a structure at a whole address (#1919).
    pub fn new_at(memory: &dyn GuestMemory, layout: &Layout, va: u64) -> Self {
        let x64 = memory.ptr_size() == 8;
        Self { va, offsets: layout.offsets(x64).0, fields: layout.fields, x64 }
    }

    /// The address of field `index` (below 4 GiB).
    pub fn at(&self, index: usize) -> u32 {
        self.at_whole(index) as u32
    }

    /// The whole address of field `index`.
    pub fn at_whole(&self, index: usize) -> u64 {
        self.va + u64::from(self.offsets[index])
    }

    /// Field `index` (pointer-sized fields in full).
    pub fn get(&self, memory: &mut dyn GuestMemory, index: usize) -> u64 {
        let at = self.at_whole(index);
        match self.fields[index] {
            F::P if self.x64 => memory.read_u64_at(at).unwrap_or(0),
            F::Q => memory.read_u64_at(at).unwrap_or(0),
            F::W => memory.read_bytes_at(at, 2).map(|b| u16::from_le_bytes([b[0], b[1]]) as u64).unwrap_or(0),
            F::B => memory.read_bytes_at(at, 1).map(|b| b[0] as u64).unwrap_or(0),
            _ => memory.read_u32_at(at).unwrap_or(0) as u64,
        }
    }

    /// Field `index` as a 32-bit value: a pointer-sized field's low half.
    pub fn get32(&self, memory: &mut dyn GuestMemory, index: usize) -> u32 {
        self.get(memory, index) as u32
    }

    /// Set field `index`; a pointer-sized field is written in full (the
    /// value widened as a 32-bit result would be).
    pub fn set(&self, memory: &mut dyn GuestMemory, index: usize, value: u32) {
        let at = self.at_whole(index);
        match self.fields[index] {
            F::P if self.x64 => {
                let _ = memory.write_u64_at(at, widen(value));
            }
            F::W => {
                let _ = memory.write_bytes_at(at, &(value as u16).to_le_bytes());
            }
            F::B => {
                let _ = memory.write_bytes_at(at, &[value as u8]);
            }
            _ => {
                let _ = memory.write_u32_at(at, value);
            }
        }
    }

    /// Set a pointer-sized field to a full 64-bit value (in a 32-bit
    /// process, its low half).
    pub fn set_wide(&self, memory: &mut dyn GuestMemory, index: usize, value: u64) {
        let at = self.at_whole(index);
        match self.fields[index] {
            F::Q => {
                let _ = memory.write_u64_at(at, value);
            }
            F::P if self.x64 => {
                let _ = memory.write_u64_at(at, value);
            }
            _ => self.set(memory, index, value as u32),
        }
    }
}

/// Fill a structure in the process's layout: zeroed, then its first fields
/// set to `values` in order; a sized structure gets its size first.
pub fn write_struct(memory: &mut dyn GuestMemory, layout: &Layout, va: u32, values: &[u32]) {
    write_struct_at(memory, layout, u64::from(va), values);
}

/// `write_struct` at a whole address (#1919).
pub fn write_struct_at(memory: &mut dyn GuestMemory, layout: &Layout, va: u64, values: &[u32]) {
    if va == 0 {
        return;
    }
    let x64 = memory.ptr_size() == 8;
    let _ = memory.write_bytes_at(va, &vec![0u8; layout.size(x64) as usize]);
    let view = View::new_at(memory, layout, va);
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
pub const MEASUREITEMSTRUCT: Layout = Layout::new(&[D, D, D, D, D, P]);
pub const MSGBOXPARAMS: Layout = Layout::sized(&[D, P, P, P, P, D, P, P, P, D]);
pub const SHELLEXECUTEINFO: Layout = Layout::sized(&[D, D, P, P, P, P, P, D, P, P, P, P, D, P, P]);
pub const OPENFILENAME: Layout = Layout::sized(&[
    D, P, P, P, P, D, D, P, D, P, D, P, P, D, W, W, P, P, P, P, P, D, D,
]);
/// SHFILEOPSTRUCT; a 32-bit program's is packed to bytes (shellapi.h),
/// its fields after fFlags not where this puts them:
/// fAnyOperationsAborted is at `SHFILEOPSTRUCT32_ABORTED` (#2125).
pub const SHFILEOPSTRUCT: Layout = Layout::new(&[P, D, P, P, W, D, P, P]);
pub const SHFILEOPSTRUCT32_ABORTED: u64 = 18;
/// LVITEM: ..., cColumns, puColumns, piColFmt (a pointer, #2125), iGroup.
pub const LVITEM: Layout = Layout::new(&[D, D, D, D, D, P, D, D, P, D, D, D, P, P, D]);
/// LVTILEINFO: cbSize, iItem, cColumns, puColumns, piColFmt.
pub const LVTILEINFO: Layout = Layout::new(&[D, D, D, P, P]);
pub const LVCOLUMN: Layout = Layout::new(&[D, D, D, P, D, D, D, D, D, D, D]);
/// NMLISTVIEW: its NMHDR a structure of its own (iItem after its 24
/// bytes on 64-bit, #532), iItem, iSubItem, uNewState, uOldState,
/// uChanged, ptAction, lParam.
pub const NMLISTVIEW: Layout = Layout::new(&[P, P, D, AlignP, D, D, D, D, D, D, D, P]);
/// NMTOOLBAR: its NMHDR a structure of its own (iItem after its 24 bytes
/// on 64-bit, as NMLISTVIEW's), iItem, TBBUTTON (iBitmap, idCommand,
/// fsState, fsStyle, dwData, iString), cchText, pszText, rcButton.
pub const NMTOOLBAR: Layout = Layout::new(&[P, P, D, AlignP, D, AlignP, D, D, B, B, P, P, D, P, A(4)]);
pub const TVITEM: Layout = Layout::new(&[D, P, D, D, P, D, D, D, D, P]);
pub const PSHNOTIFY: Layout = Layout::new(&[P, P, D, P]);
pub const CBT_CREATEWND: Layout = Layout::new(&[P, P]);
/// CWPSTRUCT (lParam, wParam, message, hwnd) and CWPRETSTRUCT (lResult
/// first), a WH_CALLWNDPROC(RET) hook's (#793).
pub const CWPSTRUCT: Layout = Layout::new(&[P, P, D, P]);
pub const CWPRETSTRUCT: Layout = Layout::new(&[P, P, P, D, P]);
/// CBTACTIVATESTRUCT (fMouse, hWndActive), HCBT_ACTIVATE's (#793).
pub const CBTACTIVATESTRUCT: Layout = Layout::new(&[D, P]);

/// Arguments passed by value as 64-bit quantities (two 32-bit arguments in
/// the subsystem's signature), by x64 argument index.
fn split_args(name: &str) -> &'static [usize] {
    match name {
        "SetFilePointerEx" => &[1],
        // A size in bytes, a LONGLONG (#2909).
        "StrFormatByteSizeW" | "StrFormatByteSize64A" => &[0],
        // The size, a ULONGLONG (#2911).
        "StrFormatByteSizeEx" => &[0],
        // cIterations, a ULONGLONG (#1611).
        "BCryptDeriveKeyPBKDF2" => &[5],
        // A POINT by value: one 64-bit argument, two 32-bit ones.
        "MonitorFromPoint" | "WindowFromPoint" | "WindowFromPhysicalPoint" => &[0],
        "PtInRect" | "ChildWindowFromPoint" | "ChildWindowFromPointEx" | "RealChildWindowFromPoint"
        | "DragDetect" => &[1],
        "MenuItemFromPoint" => &[2],
        "DAD_DragMove" => &[0],
        "DAD_DragEnterEx" => &[1],
        "HitTestThemeBackground" => &[7],
        "VerifyVersionInfoW" | "VerifyVersionInfoA" | "RtlVerifyVersionInfo" => &[2],
        "LockFileEx" | "UnlockFileEx" => &[],
        // IAudioClient::Initialize's buffer duration and period.
        "WASAPI_Client_Initialize" => &[3, 4],
        // IStream's and ILockBytes's offsets and counts (LARGE_INTEGER,
        // ULARGE_INTEGER): a 64-bit IStream::Seek read its new position's
        // pointer from the stack slot after its last argument (#648).
        "Stm_Seek" | "Stm_SetSize" | "Fst_Seek" | "Fst_SetSize" | "Lkb_SetSize" | "Lkb_ReadAt" | "Lkb_WriteAt" => &[1],
        "Stm_CopyTo" | "Fst_CopyTo" => &[2],
        "Stm_LockRegion" | "Stm_UnlockRegion" | "Fst_LockRegion" | "Fst_UnlockRegion" | "Lkb_LockRegion" | "Lkb_UnlockRegion" => &[1, 2],
        // The context's identifier, a LUID by value (#2210).
        "AuthzInitializeContextFromToken" | "AuthzInitializeContextFromSid" => &[4],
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
pub fn code(ctx: &ApiContext, memory: &mut dyn GuestMemory, address: u64) -> u32 {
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
pub fn read_code(ctx: &ApiContext, memory: &mut dyn GuestMemory, va: u32) -> u32 {
    let address = memory.read_ptr(va).unwrap_or(0);
    code(ctx, memory, address)
}

impl View {
    /// A code-address field ([`code`]).
    pub fn get_code(&self, ctx: &ApiContext, memory: &mut dyn GuestMemory, index: usize) -> u32 {
        let address = self.get(memory, index);
        code(ctx, memory, address)
    }

    /// Set a code-address field to what a kept value stands for
    /// ([`code_target`]).
    pub fn set_code(&self, ctx: &ApiContext, memory: &mut dyn GuestMemory, index: usize, value: u32) {
        self.set_wide(memory, index, code_target(ctx, value));
    }
}

/// The arguments (by x64 index) of a function of the subsystem's that are
/// code addresses it keeps or calls: a high one becomes a thunk. Looked up
/// only for a call with an argument above 4 GiB.
pub fn code_args(name: &str, args: &[u64]) -> &'static [usize] {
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
        // (InitOnceExecuteOnce has a 64-bit form; the thread pool's are
        // `workers`', which keep callbacks whole.)
        "QueueUserAPC" | "QueueUserWorkItem" | "CreateThreadpoolIo" | "FlsAlloc" | "RegisterApplicationRecoveryCallback" => &[0],
        "ReadFileEx" | "WriteFileEx" | "WSARecvMsg" => &[4],
        // WinSock's completion routines (#1530).
        "WSARecv" | "WSASend" => &[6],
        "WSARecvFrom" | "WSASendTo" | "WSAIoctl" => &[8],
        "WSASendMsg" => &[5],
        "GetAddrInfoExW" | "GetAddrInfoExA" => &[8],
        "NtQueueApcThread" => &[1],
        // ── Resources and locales ──
        "EnumResourceNamesA" | "EnumResourceNamesW" | "EnumResourceNamesExA" | "EnumResourceNamesExW" => &[2],
        "EnumResourceTypesA" | "EnumResourceTypesW" | "EnumResourceTypesExA" | "EnumResourceTypesExW" => &[1],
        "EnumResourceLanguagesA" | "EnumResourceLanguagesW" | "EnumResourceLanguagesExA" | "EnumResourceLanguagesExW" => &[3],
        "EnumSystemLocalesA" | "EnumSystemLocalesW" | "EnumSystemCodePagesA" | "EnumSystemCodePagesW" | "EnumUILanguagesA"
        | "EnumUILanguagesW" | "EnumDateFormatsA" | "EnumDateFormatsW" | "EnumTimeFormatsA" | "EnumTimeFormatsW"
        | "EnumCalendarInfoA" | "EnumCalendarInfoW" => &[0],
        // ── Cabinets: FDICreate's alloc, free, open, read, write, close and
        // seek; FDICopy's notify and decrypt (#1903) ──
        "FDICreate" => &[0, 1, 2, 3, 4, 5, 6],
        "FDICopy" => &[4, 5],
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

// ── Data above 4 GiB ─────────────────────────────────────────────────────
//
// Code a 64-bit program hands over becomes a thunk; its data cannot. A
// pointer the program passes only to have it passed back (a thread's
// parameter, an enumeration's lParam, a subclass's reference data, a
// window's user data or extra bytes, a message's wParam and lParam) is
// cut to its low half by the narrowing below, and above 4 GiB that half is
// another address (#283). The subsystem stays 32-bit; what it needs to
// give such a value back whole it keeps as a `u64`, and gets it here:
//
// - `whole_arg`: an argument of the program's call in progress, by its
//   place among the call's own arguments (kept only for a call with one
//   that does not fit); `message_lparam` for a message's lParam;
// - `message_params`: a message's wParam and lParam, from the call that
//   relays it (SendMessage, CallWindowProc, DispatchMessage, ...) or from
//   the messages in flight (posted, or sent to another thread);
// - `give_back`: a value the subsystem returns whole (a window procedure's
//   LRESULT, a property), through the narrow result of its function.
//
// A 32-bit process never has any of these, and a 64-bit one only when a
// value does not fit: the message path checks two empty lists.

/// How many messages with a wide parameter may wait in a process (the
/// oldest is forgotten beyond: a message never retrieved).
const IN_FLIGHT: usize = 64;

/// A 64-bit program's data values that did not fit 32 bits, on their way
/// through the subsystem.
#[derive(Debug, Default)]
pub struct WideData {
    /// The whole arguments of the call in progress, when one of them does
    /// not fit (else empty): the program's, or those of a call OTW makes
    /// itself (`as_call`), never the program's in a call of OTW's own that
    /// did not carry them on (#2066).
    args: Vec<u64>,
    /// `args` were offered (`as_call`) for the call OTW makes next and no
    /// handler took them yet: the first call OTW makes (`own_call`), or
    /// the first handler that reads them (`whole_arg`), takes them.
    offered: Cell<bool>,
    /// The narrow argument list of the call `args` belong to (its address
    /// and length): a call OTW makes with that very list passes the call's
    /// arguments on unchanged, and keeps them.
    list: (usize, usize),
    /// Messages posted or sent with such a parameter, not yet delivered:
    /// (window, message, wParam, lParam).
    in_flight: VecDeque<(u32, u32, u64, u64)>,
    /// A whole value the subsystem returns, with the low half its function
    /// returns in its place.
    result: Option<(u32, u64)>,
    /// The above of the calls whose threads gave the lock up in the
    /// middle (a wait, slow work, a callback), by ticket, until each has
    /// the lock again (`scope::keep`, #2874).
    kept: core::cell::RefCell<BTreeMap<u32, scope::KeptCall>>,
    /// The last ticket given.
    ticket: Cell<u32>,
}

fn fits(value: u64) -> bool {
    value <= u64::from(u32::MAX)
}

/// A message's lParam whole, for a procedure of the subsystem's that is
/// given it as its low half (an edit's text, a list box's item data):
/// the lParam of the message the call in progress relays (its arguments
/// hold the message, wParam and lParam side by side: SendMessage,
/// CallWindowProc, SendDlgItemMessage, a message OTW sends with its
/// parameters whole), by its place there, so that a wParam with the
/// same low half is not taken for it (#2365). A message the call does
/// not relay is OTW's own, its lParam as it is: a function that sends a
/// message for the program (SetWindowText's WM_SETTEXT, a combo box's
/// CB_* sent on to its list as LB_*) carries the three whole itself
/// ([`as_call`], [`with_whole`]); no argument of the call is ever
/// taken for the lParam because it has its low half (#2379).
pub fn message_lparam(ctx: &ApiContext, msg: u32, wparam: u32, lparam: u32) -> u64 {
    let shared = ctx.shared.borrow();
    let data = &shared.wide_data;
    data.offered.set(false);
    let relayed = data.args.windows(3).find(|w| w[0] == u64::from(msg) && w[1] as u32 == wparam && w[2] as u32 == lparam);
    relayed.map_or(u64::from(lparam), |w| w[2])
}

/// The arguments of the 64-bit program's call in progress, whole:
/// `narrow[i]` as the call's argument `i` when that is the one it is the
/// low half of, else as it is (a 64-bit value by value, `split_args`, as
/// its two halves, where the narrow list has them, #2094). A 32-bit
/// program's (and a call with every argument under 4 GiB) are only
/// widened, and so are those of a call
/// the subsystem makes itself (nested in the program's) that does not
/// carry the program's on (`scope`, #2066).
pub fn whole_args(ctx: &ApiContext, narrow: &[u32]) -> Vec<u64> {
    let shared = ctx.shared.borrow();
    shared.wide_data.offered.set(false);
    let wide = &shared.wide_data.args;
    let wide: &[u64] = if wide.len() == narrow.len() { wide } else { &[] };
    narrow
        .iter()
        .enumerate()
        .map(|(i, &low)| match wide.get(i) {
            Some(&value) if value as u32 == low => value,
            _ => u64::from(low),
        })
        .collect()
}

/// Whether the call in progress has whole arguments that do not fit 32
/// bits (else every argument is its low half): what a call that hands
/// them on to one of its own needs to carry (`as_call`, #2066).
pub fn carries_whole(ctx: &ApiContext) -> bool {
    !ctx.shared.borrow().wide_data.args.is_empty()
}

/// Argument `index` of `narrow` whole, as [`whole_args`] gives it, with
/// nothing allocated: what a handler of the 32-bit subsystem takes a
/// 64-bit program's pointer argument as, to read and write through it
/// above 4 GiB (`GuestMemoryAt`, #1919). 0 past the arguments.
pub fn whole_arg(ctx: &ApiContext, narrow: &[u32], index: usize) -> u64 {
    whole_arg_in(&ctx.shared.borrow(), narrow, index)
}

/// [`whole_arg`] for a handler that holds the process's state borrowed.
pub fn whole_arg_in(shared: &crate::win32::SharedState, narrow: &[u32], index: usize) -> u64 {
    let Some(&low) = narrow.get(index) else {
        return 0;
    };
    shared.wide_data.offered.set(false);
    let wide = &shared.wide_data.args;
    match wide.get(index) {
        Some(&value) if wide.len() == narrow.len() && value as u32 == low => value,
        _ => u64::from(low),
    }
}

/// A call's whole arguments laid out as the subsystem's narrow ones: each
/// 64-bit value by value (`split_args`) as its two halves, in the two
/// places the subsystem has them. [`whole_arg`] and [`whole_args`] then
/// match the narrow argument `i` with the whole one at `i` in every call;
/// kept as the program's, one per argument, they found a list one longer
/// than theirs and cut every pointer of the call (#2094).
fn laid_out_as_narrow(wide: Vec<u64>, splits: &[usize]) -> Vec<u64> {
    if splits.is_empty() || wide.is_empty() {
        return wide;
    }
    let mut out = Vec::with_capacity(wide.len() + splits.len());
    for (index, value) in wide.into_iter().enumerate() {
        if splits.contains(&index) {
            out.push(value & u64::from(u32::MAX));
            out.push(value >> 32);
        } else {
            out.push(value);
        }
    }
    out
}

mod scope;
pub(crate) use scope::own_call;
pub use scope::{as_call, as_call_in, with_whole};
pub(crate) use scope::{keep, take_back};
#[cfg(any(test, feature = "testing"))]
pub use scope::another_threads_call;

/// A value the subsystem returns whole: its low half, which the 64-bit
/// call in progress widens back. A value that fits (or that the usual
/// sign extension gives back) is only narrowed.
pub fn give_back(ctx: &ApiContext, value: u64) -> u32 {
    let low = value as u32;
    if !fits(value) && value != widen(low) {
        ctx.shared.borrow_mut().wide_data.result = Some((low, value));
    }
    low
}

/// Like `give_back` for a value that fits 32 bits but that the usual sign
/// extension would change (0x8000_0000, 0xFFFF_FFFF): it comes back
/// exactly as it is (#1316).
pub fn give_back_exact(ctx: &ApiContext, value: u64) -> u32 {
    let low = value as u32;
    if value != widen(low) {
        ctx.shared.borrow_mut().wide_data.result = Some((low, value));
    }
    low
}

/// The result of a window procedure the subsystem just called, for the low
/// half its function returned: whole if the procedure gave it back whole
/// (`give_back`), else the low half as an LRESULT (sign-extended).
pub fn result_whole(ctx: &ApiContext, low: u32) -> u64 {
    let given = ctx.shared.borrow_mut().wide_data.result.take();
    match given {
        Some((narrow, value)) if narrow == low => value,
        _ => widen(low),
    }
}

/// A message's wParam and lParam as the 64-bit program gave them: the call
/// in progress relays it (its arguments hold the message, wParam and
/// lParam side by side), or it is in flight. Otherwise they are the
/// subsystem's own: a message OTW sends for the program (WM_INITDIALOG
/// with the dialog function's parameter) is relayed by its sender, the
/// three whole ([`as_call`]), and no argument of the call is taken for a
/// parameter by its place or its low half (#2379).
pub fn message_params(ctx: &ApiContext, hwnd: u32, msg: u32, wparam: u32, lparam: u32) -> (u64, u64) {
    let narrow = (u64::from(wparam), u64::from(lparam));
    {
        let shared = ctx.shared.borrow();
        let data = &shared.wide_data;
        if data.args.is_empty() && data.in_flight.is_empty() {
            return narrow;
        }
        let relayed = data.args.windows(3).find(|w| w[0] == u64::from(msg) && w[1] as u32 == wparam && w[2] as u32 == lparam);
        if let Some(w) = relayed {
            return (w[1], w[2]);
        }
    }
    let found = {
        let mut shared = ctx.shared.borrow_mut();
        let in_flight = &mut shared.wide_data.in_flight;
        let index = in_flight.iter().position(|&(h, m, w, l)| h == hwnd && m == msg && w as u32 == wparam && l as u32 == lparam);
        index.and_then(|index| in_flight.remove(index))
    };
    found.map_or(narrow, |(_, _, w, l)| (w, l))
}

/// The result a window procedure just gave back whole ([`give_back`]),
/// for its low half `low`, left where it is for the call in progress to
/// return (unlike [`result_whole`]); else `low`.
pub fn given_back(ctx: &ApiContext, low: u32) -> u64 {
    match ctx.shared.borrow().wide_data.result {
        Some((narrow, value)) if narrow == low => value,
        _ => u64::from(low),
    }
}

/// A message's wParam and lParam as the 64-bit program's call in progress
/// gave them (its arguments hold the message, wParam and lParam side by
/// side), whole: what a message sent to another thread's window takes
/// along (#839). Unlike `message_params`, no message in flight is taken.
pub fn relayed_params(ctx: &ApiContext, msg: u32, wparam: u32, lparam: u32) -> (u64, u64) {
    let shared = ctx.shared.borrow();
    let relayed = shared.wide_data.args.windows(3).find(|w| w[0] == u64::from(msg) && w[1] as u32 == wparam && w[2] as u32 == lparam);
    relayed.map_or((u64::from(wparam), u64::from(lparam)), |w| (w[1], w[2]))
}

/// A message the subsystem made up for a 64-bit program with a value that
/// does not fit (a WM_TIMER whose id is a pointer, #307): in flight, as if
/// posted, so that the program retrieves and dispatches it whole. Noted
/// once however often it is looked at before it is taken.
pub fn in_flight(ctx: &ApiContext, hwnd: u32, msg: u32, wparam: u64, lparam: u64) {
    if fits(wparam) && fits(lparam) {
        return;
    }
    let mut shared = ctx.shared.borrow_mut();
    let in_flight = &mut shared.wide_data.in_flight;
    let entry = (hwnd, msg, wparam, lparam);
    if in_flight.contains(&entry) {
        return;
    }
    if in_flight.len() >= IN_FLIGHT {
        in_flight.pop_front();
    }
    in_flight.push_back(entry);
}

/// The functions that post or send a message (hwnd, message, wParam,
/// lParam first), and whether they post it (it stays in flight).
fn sends_message(name: &str) -> Option<bool> {
    match name {
        "PostMessageA" | "PostMessageW" | "PostThreadMessageA" | "PostThreadMessageW" | "SendNotifyMessageA"
        | "SendNotifyMessageW" => Some(true),
        "SendMessageA" | "SendMessageW" | "SendMessageTimeoutA" | "SendMessageTimeoutW" | "SendMessageCallbackA"
        | "SendMessageCallbackW" => Some(false),
        _ => None,
    }
}

/// The MSG a function reads a message from (its argument index).
fn reads_msg(name: &str) -> Option<usize> {
    match name {
        "DispatchMessageA" | "DispatchMessageW" => Some(0),
        "IsDialogMessageA" | "IsDialogMessageW" => Some(1),
        _ => None,
    }
}

/// The MSG a function retrieves a message into, and whether it removes it.
fn retrieves_msg(name: &str, args: &[u64]) -> Option<bool> {
    match name {
        "GetMessageA" | "GetMessageW" => Some(true),
        // PM_REMOVE
        "PeekMessageA" | "PeekMessageW" => Some(args.get(4).is_some_and(|&flags| flags & 1 != 0)),
        _ => None,
    }
}

/// The whole arguments a call of the subsystem keeps for `whole_arg` and
/// `message_params`: the call's own when one does not fit 32 bits, a
/// message's when the call delivers one from a MSG (DispatchMessage). A
/// message posted or sent with a wide parameter is noted in flight.
fn wide_args(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u64]) -> Vec<u64> {
    if let Some(index) = reads_msg(name) {
        // (The MSG whole: it may be above 4 GiB, #2028.) A wide wParam or
        // lParam of its message is in flight for the window procedure it
        // is delivered to; the call's own arguments are kept for
        // `whole_arg`, so that the MSG's pointer above 4 GiB is read whole
        // too (#2062: they were the message's alone, or none, and
        // DispatchMessage and IsDialogMessage read a MSG up there at its
        // low half).
        let msg = args.get(index).copied().unwrap_or(0);
        if msg != 0 {
            let view = View::new_at(memory, &MSG, msg);
            let (wparam, lparam) = (view.get(memory, 2), view.get(memory, 3));
            if !fits(wparam) || !fits(lparam) {
                let (hwnd, message) = (view.get32(memory, 0), view.get32(memory, 1));
                in_flight(ctx, hwnd, message, wparam, lparam);
            }
        }
        return if args.iter().all(|&value| fits(value)) { Vec::new() } else { args.to_vec() };
    }
    if args.iter().all(|&value| fits(value)) {
        return Vec::new();
    }
    if sends_message(name).is_some() && args.len() >= 4 && (!fits(args[2]) || !fits(args[3])) {
        // A thread's message has no window.
        let hwnd = if name.starts_with("PostThread") { 0 } else { args[0] as u32 };
        let mut shared = ctx.shared.borrow_mut();
        let in_flight = &mut shared.wide_data.in_flight;
        if in_flight.len() >= IN_FLIGHT {
            in_flight.pop_front();
        }
        in_flight.push_back((hwnd, args[1] as u32, args[2], args[3]));
    }
    args.to_vec()
}

/// A MSG the subsystem filled for the program: a message that was posted
/// with a wide parameter gets it back whole.
fn widen_retrieved(ctx: &ApiContext, memory: &mut dyn GuestMemory, msg: u64, removed: bool) {
    if msg == 0 || ctx.shared.borrow().wide_data.in_flight.is_empty() {
        return;
    }
    let view = View::new_at(memory, &MSG, msg);
    let (hwnd, message) = (view.get32(memory, 0), view.get32(memory, 1));
    let (wparam, lparam) = (view.get32(memory, 2), view.get32(memory, 3));
    let found = {
        let mut shared = ctx.shared.borrow_mut();
        let in_flight = &mut shared.wide_data.in_flight;
        let index = in_flight.iter().position(|&(h, m, w, l)| h == hwnd && m == message && w as u32 == wparam && l as u32 == lparam);
        match index {
            Some(index) if removed => in_flight.remove(index),
            Some(index) => in_flight.get(index).copied(),
            None => None,
        }
    };
    if let Some((_, _, wparam, lparam)) = found {
        view.set_wide(memory, 2, wparam);
        view.set_wide(memory, 3, lparam);
    }
}

/// A message sent with a wide parameter that the call delivered (or gave
/// up on) is no longer in flight.
fn delivered(ctx: &ApiContext, name: &str, args: &[u64]) {
    if sends_message(name) != Some(false) || args.len() < 4 || (fits(args[2]) && fits(args[3])) {
        return;
    }
    let message = (args[0] as u32, args[1] as u32, args[2], args[3]);
    let mut shared = ctx.shared.borrow_mut();
    let in_flight = &mut shared.wide_data.in_flight;
    if let Some(index) = in_flight.iter().position(|&entry| entry == message) {
        in_flight.remove(index);
    }
}

// ── Calls from 64-bit code ───────────────────────────────────────────────

/// What a function is called, under its x64 name.
fn alias(name: &str) -> &str {
    aliased(name).unwrap_or(name)
}

/// The function a 64-bit one is served by under another name (`alias`);
/// `win32::has_implementation` asks it too (#768).
pub(crate) fn aliased(name: &str) -> Option<&'static str> {
    Some(match name {
        "GetWindowLongPtrW" => "GetWindowLongW",
        "GetWindowLongPtrA" => "GetWindowLongA",
        "SetWindowLongPtrW" => "SetWindowLongW",
        "SetWindowLongPtrA" => "SetWindowLongA",
        "GetClassLongPtrW" => "GetClassLongW",
        "GetClassLongPtrA" => "GetClassLongA",
        "SetClassLongPtrW" => "SetClassLongW",
        "SetClassLongPtrA" => "SetClassLongA",
        _ => return None,
    })
}

/// Functions only 64-bit programs call, and those whose 64-bit call has a
/// count of its own, with their argument counts.
pub(crate) fn x64_only(name: &str) -> Option<usize> {
    Some(match name {
        "InitializeCriticalSectionEx" => 3,
        "VerSetConditionMask" => 3,
        "RtlPcToFileHeader" => 2,
        // Two VARIANTs by value: their addresses (#2127).
        "UiaRaiseAutomationPropertyChangedEvent" => 4,
        _ => return None,
    })
}

/// The functions of `nt` and `nt6`, whose one count is a 32-bit caller's
/// stack slots, with a 64-bit value by value: two of those slots, one
/// argument of a 64-bit caller (#2127). Their handlers read none of it.
fn wide_values(name: &str) -> usize {
    match name {
        // A TRACEHANDLE; a ULARGE_INTEGER cookie; a DWORD64 mask.
        "GetTraceEnableFlags" | "GetTraceEnableLevel" | "UnregisterTraceGuids" | "TraceEvent" | "CloseTrace"
        | "CoRevokeInitializeSpy" | "SetXStateFeaturesMask" => 1,
        _ => 0,
    }
}

/// A call's 32-bit arguments: on the stack up to `NarrowArgs::INLINE`.
struct NarrowArgs {
    inline: [u32; NarrowArgs::INLINE],
    len: usize,
    heap: Vec<u32>,
}

impl NarrowArgs {
    const INLINE: usize = 32;

    fn new() -> Self {
        NarrowArgs { inline: [0; Self::INLINE], len: 0, heap: Vec::new() }
    }

    fn push(&mut self, value: u32) {
        if self.len < Self::INLINE {
            self.inline[self.len] = value;
        } else {
            if self.heap.is_empty() {
                self.heap.extend_from_slice(&self.inline);
            }
            self.heap.push(value);
        }
        self.len += 1;
    }

    fn as_slice(&self) -> &[u32] {
        if self.len <= Self::INLINE {
            &self.inline[..self.len]
        } else {
            &self.heap
        }
    }
}

fn by_name(name: &ImportName) -> Option<&str> {
    name.as_str()
}

/// The DLL an import of `dll` is served as by the leaves: an API set's
/// host (`api-ms-*`, `ext-ms-*`: `ext-ms-win-gdi-gdiplus-l1-1-0` is
/// gdiplus, #2138), any other DLL itself.
fn set_host(dll: &str) -> &str {
    let set = dll.get(..7).is_some_and(|start| start.eq_ignore_ascii_case("api-ms-") || start.eq_ignore_ascii_case("ext-ms-"));
    if set {
        crate::win32::api_set_host(dll).unwrap_or(dll)
    } else {
        dll
    }
}

/// The x64 argument count of an import.
pub fn arg_count(ctx: &ApiContext, dll: &str, name: &ImportName) -> Option<usize> {
    // OLEAUT32's functions OTW has by name, imported by ordinal (#681).
    let name = crate::win32::ole::import_of_width(dll, name, false);
    // Asked before every call, so KERNEL32's heap functions are not looked
    // for in every module (`heap_call`).
    if let Some(text) = by_name(name).filter(|text| heap_call(dll, text)) {
        return Some(if text == "HeapReAlloc" { 4 } else { 3 });
    }
    // A DLL's COM entry points and the class objects (#2488).
    if let Some(count) = by_name(name).and_then(|text| crate::win32::nt6::classobj::arg_count(dll, text, false)) {
        return count;
    }
    if crate::win32::is_ucrt(crate::win32::api_set_host(dll).unwrap_or(dll)) {
        return crate::win32::ucrt::arg_count64(by_name(name)?);
    }
    // A 64-bit program's MSVCRT (MinGW builds): mostly the UCRT's functions.
    if crate::win32::msvcrt::is_msvcrt(dll) {
        return crate::win32::msvcrt64::arg_count(by_name(name)?);
    }
    // The C runtime functions NTDLL exports: MSVCRT's (#2255).
    if let Some(text) = by_name(name).filter(|text| crate::win32::ntdll_crt::serves64(dll, text)) {
        return crate::win32::ntdll_crt::arg_count64(text);
    }
    if by_name(name).is_some_and(|text| crate::win32::ntdll_crt::only_x86(dll, text)) {
        return None;
    }
    if crate::win32::mscoree::is_mscoree(dll) {
        return crate::win32::mscoree::arg_count(name);
    }
    // The leaves (DirectWrite, GDI+, audio, OpenGL, Direct3D 11, the Task
    // Scheduler, the Windows Runtime, ...), an API set's import as its
    // host's (#2138).
    if let Some(count) = crate::win32::dlls::registry::arg_count64(set_host(dll), name) {
        return count;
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
    // FindResource and the EnumResource calls (#2450).
    if let Some(count) = by_name(name).and_then(crate::win32::resenum::arg_count) {
        return Some(count);
    }
    if let Some(count) = by_name(name).and_then(crate::win32::ipc::arg_count) {
        return Some(count);
    }
    if let Some(count) = by_name(name).and_then(crate::win32::seh64::arg_count) {
        return Some(count);
    }
    if let Some(text) = by_name(name) {
        if let Some(count) = crate::win32::nt::arg_count(text).or_else(|| crate::win32::nt6::arg_count(text)) {
            return Some(count - wide_values(text));
        }
        if let Some(count) = x64_only(text) {
            return Some(count);
        }
        // (The import's own name, unless it has an alias: no copy, #394.)
        let (text, import) = match aliased(text) {
            Some(other) => (other, ImportName::named(other)),
            None => (text, name),
        };
        let count = crate::kernel::syscall::SystemCalls::arg_count(ctx, dll, import)?;
        return Some(count - split_args(text).len());
    }
    crate::kernel::syscall::SystemCalls::arg_count(ctx, dll, name)
}

/// OTW_TRACE_X64: log each call and its arguments. Read once and kept:
/// a read on every call cost a heap allocation each on a Windows host,
/// where the standard library copies the name into a wide string (#397).
fn trace() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("OTW_TRACE_X64").is_some())
}

/// Whether to log this call: OTW_TRACE_X64=appcontainer logs only the
/// calls of processes in an AppContainer, with their process (#396).
fn traced(ctx: &ApiContext) -> bool {
    static ONLY_APP_CONTAINERS: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    trace()
        && (!*ONLY_APP_CONTAINERS.get_or_init(|| std::env::var("OTW_TRACE_X64").is_ok_and(|v| v.eq_ignore_ascii_case("appcontainer")))
            || ctx.shared.borrow().token.limits.app_container.is_some())
}

/// OTW_TRACE_HIGH: log the calls given a value above 4 GiB. Read once,
/// as [`trace`].
fn trace_high() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("OTW_TRACE_HIGH").is_some())
}

/// The functions that return a HANDLE and fail with INVALID_HANDLE_VALUE,
/// `(HANDLE)-1`.
fn fails_with_invalid_handle(name: &str) -> bool {
    matches!(
        name,
        "CreateFileA" | "CreateFileW" | "CreateFile2" | "CreateFileTransactedA" | "CreateFileTransactedW" | "ReOpenFile" | "OpenFileById"
            | "CreateNamedPipeA" | "CreateNamedPipeW" | "CreateMailslotA" | "CreateMailslotW" | "CreateToolhelp32Snapshot"
            | "FindFirstFileA" | "FindFirstFileW" | "FindFirstFileExA" | "FindFirstFileExW" | "FindFirstFileTransactedA"
            | "FindFirstFileTransactedW" | "FindFirstFileNameW" | "FindFirstFileNameTransactedW" | "FindFirstStreamW"
            | "FindFirstStreamTransactedW" | "FindFirstChangeNotificationA" | "FindFirstChangeNotificationW" | "FindFirstVolumeA"
            | "FindFirstVolumeW" | "FindFirstVolumeMountPointA" | "FindFirstVolumeMountPointW" | "CreateConsoleScreenBuffer"
            | "GetStdHandle" | "CreateActCtxA" | "CreateActCtxW" | "SetupDiGetClassDevsA" | "SetupDiGetClassDevsW"
            | "SetupDiGetClassDevsExA" | "SetupDiGetClassDevsExW" | "SetupDiCreateDeviceInfoList" | "SetupDiCreateDeviceInfoListExW"
            | "SetupOpenInfFileA" | "SetupOpenInfFileW" | "IcmpCreateFile" | "Icmp6CreateFile"
    )
}

/// A 64-bit call's result as the program reads it: a handle function's
/// failure, INVALID_HANDLE_VALUE, all ones in RAX whichever part of OTW
/// answered (#1914: CreateFileA of a pipe nobody served gave 0xFFFFFFFF
/// zero-extended, which Sublime Text took for a connected pipe).
fn whole_invalid_handle(name: &ImportName, mut outcome: ApiOutcome) -> ApiOutcome {
    if outcome.wide == Some(u64::from(u32::MAX)) && name.as_str().is_some_and(fails_with_invalid_handle) {
        outcome.wide = Some(u64::MAX);
    }
    outcome
}

/// Perform a call from 64-bit code. A result pointing into an argument's
/// buffer above 4 GiB comes back with the argument's high half (#1904).
pub fn call(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    dll: &str,
    name: &ImportName,
    args: &crate::kernel::syscall::Args,
    caller: u32,
) -> Option<ApiOutcome> {
    let mut outcome = dispatch(ctx, memory, dll, name, args, caller)?;
    let wide = args.all_wide();
    if wide.iter().take(args.len()).any(|&value| !fits(value)) {
        if let Some(text) = crate::win32::ole::import_as_named(dll, name).as_str() {
            let value = outcome.wide.unwrap_or_else(|| widen(outcome.value));
            let whole = derived::whole_result(text, &wide[..args.len().min(wide.len())], value);
            if whole != value {
                outcome.value = whole as u32;
                outcome.wide = Some(whole);
            }
        }
    }
    // The process's I/O counts (GetProcessIoCounters, #2197).
    crate::win32::nt6::iocount::note(ctx, memory, name, &wide[..args.len().min(wide.len())], &outcome);
    Some(whole_invalid_handle(name, outcome))
}

fn dispatch(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    dll: &str,
    name: &ImportName,
    args: &crate::kernel::syscall::Args,
    caller: u32,
) -> Option<ApiOutcome> {
    use crate::win32::route::{self, Stage};
    let name = crate::win32::ole::import_as_named(dll, name);
    let count = args.len();
    // What the import's earlier calls heard from the parts asked by the
    // DLL and the name (#2888): those that said no are not asked again.
    let route = args.route();
    let may = |stage: Stage| route::open(route, stage, dll, name);
    let args = args.all_wide();
    // The call's own scope: no whole arguments of a call it is made in
    // (a guest callback inside OTW's call, #2066) until its own are given.
    let _scope = scope::program_call(ctx);
    // The program's own module and what is in it, where the subsystem
    // knows them (#2652).
    let lowered = by_name(name).and_then(|text| image_args::in_low_view(ctx, memory, text, args));
    let args = lowered.as_deref().unwrap_or(args);
    // What confines the process (`sandbox`): checked before anything runs.
    if let Some(outcome) = by_name(name).and_then(|text| crate::win32::sandbox::call(ctx, memory, dll, text, &args[..count.min(args.len())])) {
        return Some(outcome);
    }
    if trace_high() {
        if let Some(high) = args.iter().take(count).find(|&&a| a > u32::MAX as u64 && crate::win32::vmem::owns_high(ctx, a)) {
            eprintln!("[high] {dll}!{name:?} gets {high:#x} (args {:x?})", &args[..count.min(args.len())]);
        }
    }
    if may(Stage::Ucrt) {
        return crate::win32::ucrt::call64(ctx, memory, by_name(name)?, args);
    }
    if may(Stage::Msvcrt) {
        return crate::win32::msvcrt64::call(ctx, memory, by_name(name)?, args);
    }
    if let Some(text) = by_name(name).filter(|_| may(Stage::NtdllCrt64)) {
        return crate::win32::ntdll_crt::call64(ctx, memory, text, args);
    }
    if may(Stage::Mscoree64) {
        return crate::win32::mscoree::call(ctx, memory, name, args);
    }
    // The leaves (DirectWrite, GDI+, audio, OpenGL, Direct3D 11, the Task
    // Scheduler, the Windows Runtime, ...), an API set's import as its
    // host's: asked for the call when one of them counts its arguments
    // (`arg_count`, which asks them at the same place).
    let host = set_host(dll);
    if route::open(route, Stage::Leaves64, host, name) {
        if let Some(outcome) = crate::win32::dlls::registry::call64(ctx, memory, host, name, args) {
            return outcome;
        }
    }
    if crate::win32::sync::preempt(ctx, memory) {
        // The thread comes off the CPU; the call is made again when it
        // next runs.
        return Some(ApiOutcome::wide(0, count));
    }
    // Borrowed, and the import's own name passed on unless it has an
    // alias: copies of them, and a list of the 32-bit arguments on the
    // heap, were three heap allocations on every call (#390).
    let text = by_name(name);
    // KERNEL32's heap functions go to it straight (`heap_call`).
    let heap = text.is_some_and(|text| heap_call(dll, text));
    if !heap {
        // (The console's pending events are any call's to handle; its
        // functions are asked for by name.)
        if let Some(outcome) = text.filter(|_| crate::win32::console::has_pending() || may(Stage::Console)).and_then(|text| crate::win32::console::call_any(ctx, memory, text, args)) {
            return Some(outcome);
        }
        crate::win32::ipc::adopt_files(ctx, &args[..count.min(args.len())]);
        if let Some(outcome) = text.filter(|_| may(Stage::Procs)).and_then(|text| crate::win32::procs::api::call(ctx, memory, text, args)) {
            return Some(outcome);
        }
        if let Some(outcome) = text.and_then(|text| crate::win32::ipc::call(ctx, memory, text, args)) {
            return Some(outcome);
        }
        if let Some(outcome) = text.filter(|_| may(Stage::Seh64)).and_then(|text| crate::win32::seh64::call(ctx, memory, text, args)) {
            return Some(outcome);
        }
        if let Some(outcome) = text.filter(|_| may(Stage::Nt)).and_then(|text| crate::win32::nt::call(ctx, memory, text, args)) {
            return Some(outcome);
        }
        if let Some(outcome) = text.filter(|_| may(Stage::Nt6)).and_then(|text| crate::win32::nt6::call(ctx, memory, text, args)) {
            return Some(outcome);
        }
        if let Some(value) = text.and_then(|text| x64_function(ctx, memory, text, args)) {
            return Some(ApiOutcome::wide(value, count));
        }
    }
    let x64_name = text.unwrap_or("");
    // Code above 4 GiB: thunks (most calls have no argument up there, and
    // skip the lookup).
    let code_args = if args.iter().any(|&value| is_high_code(value)) { code_args(x64_name, args) } else { &[] };
    let returns_code = returns_code(x64_name, args);
    let name: &ImportName = match text.and_then(aliased) {
        Some(other) => ImportName::named(other),
        None => name,
    };
    let text = text.map(alias);
    // 64-bit values by value become their two halves.
    let splits = text.map(split_args).unwrap_or(&[]);
    let mut narrow_args = NarrowArgs::new();
    for (index, &value) in args.iter().enumerate() {
        narrow_args.push(if code_args.contains(&index) { code(ctx, memory, value) } else { value as u32 });
        if splits.contains(&index) {
            narrow_args.push((value >> 32) as u32);
        }
    }
    let narrow_args = narrow_args.as_slice();
    let traced = traced(ctx);
    if traced {
        eprintln!("[x64 {:#x}] {dll}!{} {:x?} -> {:x?}", ctx.shared.borrow().pid, name.display(), args, narrow_args);
    }
    // Data above 4 GiB: the call's whole arguments, for the subsystem to
    // give back (#283).
    let wide = laid_out_as_narrow(wide_args(ctx, memory, x64_name, args), splits);
    ctx.shared.borrow_mut().wide_data.result = None;
    scope::program_args(ctx, wide, narrow_args);
    let outcome: Option<ApiOutcome> = if heap {
        crate::win32::heap_program(ctx, memory, name, narrow_args)
    } else {
        crate::win32::dispatch_program_routed(ctx, memory, dll, name, narrow_args, caller, route)
    };
    scope::program_args(ctx, Vec::new(), &[]);
    delivered(ctx, x64_name, args);
    let outcome = outcome?;
    if outcome.value != 0 {
        if let Some(removed) = retrieves_msg(x64_name, args) {
            widen_retrieved(ctx, memory, args[0], removed);
        }
    }
    let given = ctx.shared.borrow_mut().wide_data.result.take();
    let value = match outcome.wide {
        Some(value) => value,
        None if returns_code && code_target(ctx, outcome.value) != u64::from(outcome.value) => code_target(ctx, outcome.value),
        // A value the subsystem gave back whole.
        None => match given {
            Some((low, whole)) if low == outcome.value => whole,
            _ if image_args::returns_image_address(x64_name, args) => {
                let public = crate::win32::vmem::images::public_address(ctx, memory, outcome.value);
                if public == u64::from(outcome.value) { widen(outcome.value) } else { public }
            }
            _ => widen(outcome.value),
        },
    };
    if traced {
        eprintln!("[x64]   = {value:#x}");
    }
    Some(ApiOutcome { value: value as u32, wide: Some(value), arg_count: count, exit_code: outcome.exit_code })
}

/// HeapAlloc, HeapFree, HeapReAlloc and HeapSize of KERNEL32 (or
/// KERNELBASE, or an API set of theirs). A program built with Rust or a
/// newer C runtime calls them for each of its allocations: TextureCraft
/// makes about 14,000 calls a frame of its dialog (#2203), and each went
/// past every module of the subsystem in turn, about forty name lookups,
/// before KERNEL32's own code. None of those modules serves them (the
/// `heap_functions_are_kernel32s_alone` test), so they go to KERNEL32
/// straight from where the leaves, the sandbox and preemption have had
/// their turn.
fn heap_call(dll: &str, name: &str) -> bool {
    matches!(name, "HeapAlloc" | "HeapFree" | "HeapReAlloc" | "HeapSize")
        && crate::win32::api_set_host(dll).unwrap_or(dll).eq_ignore_ascii_case("kernel32.dll")
}

/// Functions with a 64-bit form of their own.
fn x64_function(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u64]) -> Option<u64> {
    Some(match name {
        // At the section's whole address (InitializeCriticalSection's
        // CRITICAL_SECTION, its LockCount -1): Chromium's are in its heap
        // above 4 GiB.
        "InitializeCriticalSectionEx" => {
            let mut section = [0u8; 40];
            section[4..8].copy_from_slice(&u32::MAX.to_le_bytes());
            let _ = memory.write_bytes_at(args[0], &section);
            1
        }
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
            // Either view of a program mapped twice; told where it runs (#1470).
            let pc = crate::win32::vmem::images::internal_address(ctx, memory, args[0]);
            let base = match module_base(ctx, pc) {
                0 => 0,
                base => crate::win32::vmem::images::public_base(memory, base),
            };
            let _ = memory.write_bytes_at(args[1], &base.to_le_bytes());
            base
        }
        "InitOnceExecuteOnce" => {
            crate::win32::modern::call64(ctx, memory, name, args)?
        }
        "GetWindowLongPtrA" | "GetWindowLongPtrW" | "SetWindowLongPtrA" | "SetWindowLongPtrW" => {
            window_long_ptr(ctx, memory, name, args)?
        }
        // A 64-bit program's window procedure, instance and parent are
        // pointers: the 32-bit functions refuse them with
        // ERROR_INVALID_INDEX and change nothing (gui2261b.c `winlong`,
        // #2261: a program that set 0xDEADBEEF so was not to be called
        // there).
        "GetWindowLongA" | "GetWindowLongW" | "SetWindowLongA" | "SetWindowLongW" if crate::win32::user::long_index::pointer_only(args[1] as u32) => {
            ctx.shared.borrow_mut().last_error = crate::win32::user::long_index::ERROR_INVALID_INDEX;
            0
        }
        // The class's extra bytes: 8 at a non-negative index, kept whole
        // (#308). The GCLP_* indices are the 32-bit functions'.
        "GetClassLongPtrA" | "GetClassLongPtrW" | "SetClassLongPtrA" | "SetClassLongPtrW" if args[1] as i32 >= 0 => {
            let new = name.starts_with("Set").then(|| args.get(2).copied().unwrap_or(0));
            crate::win32::user::class_extra(ctx, args[0] as u32, args[1] as u32, 8, new).unwrap_or(0)
        }
        _ => return None,
    })
}

/// GWLP_USERDATA.
const GWLP_USERDATA: i32 = -21;
/// A dialog's procedure in its extra bytes, in a 64-bit process (4 in a
/// 32-bit one): DWLP_MSGRESULT 0, DWLP_DLGPROC 8, DWLP_USER 16.
const DWLP_DLGPROC: i32 = 8;

/// Get/SetWindowLongPtr of a window's pointer-sized data: GWLP_USERDATA and
/// its extra bytes (cbWndExtra, a dialog's DWLP_* slots), 8 bytes each and
/// kept whole (#282, #283). None for the other indices (and windows of
/// other processes), which the 32-bit functions answer.
fn window_long_ptr(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u64]) -> Option<u64> {
    let (hwnd, index) = (args[0] as u32, args[1] as i32);
    if index < 0 && index != GWLP_USERDATA {
        return None;
    }
    let set = name.starts_with("Set");
    let value = args.get(2).copied().unwrap_or(0);
    let dialog = ctx.shared.borrow().gui.window(hwnd)?.class == "#32770";
    if index == DWLP_DLGPROC && dialog {
        // A code address: kept as the subsystem keeps code, given back as
        // the program set it.
        let kept = if set { Some(code(ctx, memory, value)) } else { None };
        if let Some(kept) = kept.filter(|_| name.ends_with('W')) {
            crate::win32::unicode::mark_unicode(ctx, kept);
        }
        let mut shared = ctx.shared.borrow_mut();
        let window = shared.gui.window_mut(hwnd)?;
        let previous = match kept {
            Some(kept) => std::mem::replace(&mut window.dlg_proc, kept),
            None => window.dlg_proc,
        };
        drop(shared);
        return Some(code_target(ctx, previous));
    }
    let mut shared = ctx.shared.borrow_mut();
    let window = shared.gui.window_mut(hwnd)?;
    if index == GWLP_USERDATA {
        let previous = window.user_data;
        if set {
            window.user_data = value;
        }
        return Some(previous);
    }
    let at = index as usize;
    let Some(slot) = window.extra.get_mut(at..at + 8) else {
        shared.last_error = 1413; // ERROR_INVALID_INDEX
        return Some(0);
    };
    let previous = u64::from_le_bytes(slot.try_into().unwrap_or_default());
    if set {
        slot.copy_from_slice(&value.to_le_bytes());
    }
    Some(previous)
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
/// structures are already in the process's layout): its wParam and lParam
/// whole as the program gave them (the caller took them whole with
/// `message_params`, #2076), and its LRESULT given back whole (#283).
pub fn call_proc(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    proc_va: u32,
    hwnd: u32,
    msg: u32,
    wparam: u64,
    lparam: u64,
) -> Option<u32> {
    let result = memory.call_guest_wide(proc_va, &[u64::from(hwnd), u64::from(msg), wparam, lparam])?;
    Some(give_back(ctx, result))
}

/// Call a 64-bit hook procedure: CBT window creation passes a structure
/// pointing to a CREATESTRUCT; window-procedure hooks pass the message.
/// wParam and lParam whole as the chain has them: CallNextHookEx hands on
/// the program's (#283), WH_GETMESSAGE and WH_MSGFILTER the program's MSG
/// wherever it is (#2062).
pub fn call_hook(ctx: &ApiContext, memory: &mut dyn GuestMemory, proc_va: u32, code: u32, wparam: u64, lparam: u64) -> Option<u32> {
    let result = memory.call_guest_wide(proc_va, &[u64::from(code), wparam, lparam])?;
    Some(give_back(ctx, result))
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::*;

    #[test]
    fn a_streams_64_bit_offsets_are_split_into_the_halves_its_code_reads() {
        // IStream::Seek(this, LARGE_INTEGER, origin, &new) in one 64-bit
        // register each: the subsystem's Stm_Seek reads the offset's two
        // halves, then origin and the pointer (#648).
        assert_eq!(split_args("Stm_Seek"), [1]);
        // (MenuItemFromPoint's POINT: its third argument, #922.)
        assert_eq!(split_args("MenuItemFromPoint"), [2]);
        assert_eq!(split_args("Stm_CopyTo"), [2]);
        assert_eq!(split_args("Stm_LockRegion"), [1, 2]);
        assert_eq!((split_args("Stm_Read"), split_args("Lkb_ReadAt")), (&[][..], &[1][..]));
    }

    /// #1914: a handle function's 0xFFFFFFFF given whole by any part of
    /// OTW reaches the program as INVALID_HANDLE_VALUE, all ones; other
    /// functions' 0xFFFFFFFF (a 64-bit count, a size) stays as it is.
    #[test]
    fn a_handle_functions_failure_is_all_ones_in_rax() {
        let whole = |name: &str, value: u64| whole_invalid_handle(&ImportName::ByName(name.into()), ApiOutcome::wide(value, 1)).wide;
        for name in ["CreateFileW", "CreateFileA", "CreateNamedPipeA", "FindFirstFileExW", "CreateToolhelp32Snapshot", "CreateMailslotW"] {
            assert_eq!(whole(name, 0xFFFF_FFFF), Some(u64::MAX), "{name}");
            assert_eq!(whole(name, 0x124), Some(0x124), "{name}");
        }
        assert_eq!(whole("strtoull", 0xFFFF_FFFF), Some(0xFFFF_FFFF));
        assert_eq!(whole("HeapSize", 0xFFFF_FFFF), Some(0xFFFF_FFFF));
    }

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
            (MEASUREITEMSTRUCT, 24, 32),
            (OPENFILENAME, 88, 152),
            (NMTOOLBAR, 60, 96),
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
            view.set_wide(&mut memory, 5, 0x40_0000);
            view.set_wide(&mut memory, 10, 0x2_0000);
            assert_ne!(call(&ctx, &mut memory, "USER32.dll", "RegisterClassExW", &[u64::from(class)]), 0);
            let kept = ctx.shared.borrow().gui.classes.iter().find(|c| c.name == "Thunked").map(|c| c.wndproc).unwrap();
            assert_eq!(reaches(&ctx, &mut memory, kept.into()), HIGH);
            // GetClassInfoExW gives the procedure back as the program set it.
            let info: u32 = 0x6000;
            assert_ne!(call(&ctx, &mut memory, "USER32.dll", "GetClassInfoExW", &[0x40_0000, 0x2_0000, u64::from(info)]), 0);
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
            assert_ne!(call(&ctx, &mut memory, "USER32.dll", "SetWindowsHookExW", &[3, HIGH, 0xBFF6_0000, 0]), 0);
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
            let start_of = |parameter: u64| ctx.shared.borrow().sync.starts.values().find(|s| s.1 == parameter).expect("a start").0;
            let start = start_of(0x99);
            assert_eq!(reaches(&ctx, &mut memory, start.into()), HIGH);
            // The C runtime's _beginthreadex too.
            assert_ne!(call(&ctx, &mut memory, "ucrtbase.dll", "_beginthreadex", &[0, 0, HIGH2, 0x98, 0, 0]), 0);
            let start = start_of(0x98);
            assert_eq!(reaches(&ctx, &mut memory, start.into()), HIGH2);
        }

        #[test]
        fn run_once_callbacks_above_4_gib_get_their_whole_address_and_context() {
            let (ctx, mut memory) = memory();
            memory.result = 1;
            const CONTEXT: u64 = 0x1_0000_0042;
            // InitOnceExecuteOnce(once, function, parameter, &context)
            assert_eq!(call(&ctx, &mut memory, "KERNEL32.dll", "InitOnceExecuteOnce", &[0x600, HIGH, CONTEXT, 0]), 1);
            assert_eq!(memory.calls, [(HIGH, vec![0x600, CONTEXT, 0])]);
            assert_eq!(call(&ctx, &mut memory, "KERNEL32.dll", "InitOnceExecuteOnce", &[0x600, HIGH, CONTEXT, 0]), 1, "done");
            assert_eq!(memory.calls.len(), 1, "once");
        }

        #[test]
        fn a_rich_edit_stream_callback_above_4_gib_is_called_whole_with_its_cookie() {
            // EDITSTREAM { DWORD_PTR cookie; DWORD error; callback },
            // packed to 4: the callback at offset 12 in a 64-bit process
            // (`testdata/es1865-windows.txt`, #1865); something else after.
            let (ctx, mut memory) = memory();
            let stream = 0x7000;
            memory.write_bytes(stream, &0x1_0000_0042u64.to_le_bytes()).unwrap();
            memory.write_bytes(stream + 12, &HIGH.to_le_bytes()).unwrap();
            memory.write_bytes(stream + 20, &0x4006_1900u32.to_le_bytes()).unwrap();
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
                "GrayStringW",
            ];
            // COMCTL32's SetWindowSubclass: `otw-vm`'s `leaves::tests` (#405).
            for name in names {
                let indices = code_args(name, &[0; 8]);
                assert!(!indices.is_empty(), "{name}");
                let import = ImportName::ByName(name.into());
                let count = ["USER32.dll", "KERNEL32.dll", "GDI32.dll", "ADVAPI32.dll"]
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
    // ── Data above 4 GiB (#282, #283) ──

    mod high_data {
        #[allow(unused_imports)]
        use crate::platform as std;
        #[allow(unused_imports)]
        use crate::platform::prelude::*;
        use super::super::*;
        use crate::win32::nt6::testing::{wide, x64, x86, Calls, HIGH};
        use crate::win32::GuestWindow;

        /// A pointer above 4 GiB whose low half, 0x42, is a value of its own.
        const DATA: u64 = 0x1_0000_0042;
        /// Two more: a wParam and an lParam.
        const WPARAM: u64 = 0x1_0000_0011;
        const LPARAM: u64 = 0x2_0000_0022;
        const HWND: u32 = 0x10;
        const PROC: u32 = 0x0040_1000;
        const WM_USER: u64 = 0x400;

        fn memory() -> (ApiContext, Calls) {
            let (ctx, sparse) = x64();
            (ctx, Calls::new(sparse))
        }

        /// The subsystem's procedures of subclassed windows and dialogs.
        fn with_builtin(ctx: ApiContext) -> ApiContext {
            let procs = [(0x7000, "OTW_SubclassProc"), (0x7100, "DefDlgProcA")];
            ApiContext {
                builtin: alloc::rc::Rc::new(procs.iter().map(|&(va, name)| (name.to_string(), va)).collect()),
                procs: alloc::rc::Rc::new(procs.iter().map(|&(va, name)| (va, name.to_string())).collect()),
                ..ctx
            }
        }

        fn call(ctx: &ApiContext, memory: &mut Calls, dll: &str, name: &str, args: &[u64]) -> u64 {
            let args = crate::kernel::syscall::Args::new(args.to_vec(), true);
            let outcome = super::super::call(ctx, memory, dll, &ImportName::ByName(name.into()), &args, 0);
            let outcome = outcome.unwrap_or_else(|| panic!("{name} not handled"));
            outcome.wide.unwrap_or(u64::from(outcome.value))
        }

        fn window(ctx: &ApiContext, hwnd: u32, class: &str, extra: usize) {
            ctx.shared.borrow_mut().gui.windows.push(GuestWindow {
                hwnd,
                class: class.into(),
                wndproc: PROC,
                visible: true,
                width: 100,
                height: 100,
                extra: vec![0; extra],
                ..Default::default()
            });
        }

        /// The arguments of the last call of `proc_va` with message `msg`.
        fn called_with(memory: &Calls, proc_va: u32, msg: u64) -> Vec<u64> {
            memory
                .calls
                .iter()
                .rev()
                .find(|(at, args)| *at == u64::from(proc_va) && args.get(1) == Some(&msg))
                .map(|(_, args)| args.clone())
                .unwrap_or_else(|| panic!("{proc_va:#x} is called with {msg:#x}: {:x?}", memory.calls))
        }

        #[test]
        fn window_extra_bytes_and_user_data_are_pointer_sized_in_a_64_bit_process() {
            let (ctx, mut memory) = memory();
            window(&ctx, HWND, "Extra", 16);
            const GWLP_USERDATA: u64 = (-21i64) as u64;
            for index in [0, 8, GWLP_USERDATA] {
                assert_eq!(call(&ctx, &mut memory, "USER32.dll", "SetWindowLongPtrW", &[u64::from(HWND), index, DATA]), 0);
                assert_eq!(call(&ctx, &mut memory, "USER32.dll", "GetWindowLongPtrW", &[u64::from(HWND), index]), DATA, "{index:#x}");
                assert_eq!(call(&ctx, &mut memory, "USER32.dll", "SetWindowLongPtrA", &[u64::from(HWND), index, 7]), DATA, "the previous one");
                call(&ctx, &mut memory, "USER32.dll", "SetWindowLongPtrW", &[u64::from(HWND), index, DATA]);
            }
            // All 8 bytes of the slot; SetWindowLong (a LONG) still 4.
            let extra = ctx.shared.borrow().gui.window(HWND).unwrap().extra.clone();
            assert_eq!(&extra[8..16], &DATA.to_le_bytes());
            assert_eq!(call(&ctx, &mut memory, "USER32.dll", "GetWindowLongW", &[u64::from(HWND), 8]), 0x42);
            call(&ctx, &mut memory, "USER32.dll", "SetWindowLongW", &[u64::from(HWND), 8, 0x99]);
            assert_eq!(call(&ctx, &mut memory, "USER32.dll", "GetWindowLongPtrW", &[u64::from(HWND), 8]), 0x1_0000_0099);
            // Past the extra bytes: nothing.
            assert_eq!(call(&ctx, &mut memory, "USER32.dll", "SetWindowLongPtrW", &[u64::from(HWND), 12, DATA]), 0);
            assert_eq!(&ctx.shared.borrow().gui.window(HWND).unwrap().extra[12..16], &1u32.to_le_bytes(), "untouched");
        }

        #[test]
        fn a_64_bit_dialog_procedure_is_dwlp_dlgproc_8_and_its_user_slot_16() {
            let (ctx, mut memory) = memory();
            window(&ctx, HWND, "#32770", 48);
            ctx.shared.borrow_mut().gui.window_mut(HWND).unwrap().dlg_proc = 0x0040_2000;
            const DWLP_MSGRESULT: u64 = 0;
            const DWLP_DLGPROC: u64 = 8;
            const DWLP_USER: u64 = 16;
            assert_eq!(call(&ctx, &mut memory, "USER32.dll", "GetWindowLongPtrW", &[u64::from(HWND), DWLP_DLGPROC]), 0x0040_2000);
            assert_eq!(call(&ctx, &mut memory, "USER32.dll", "SetWindowLongPtrW", &[u64::from(HWND), DWLP_DLGPROC, HIGH]), 0x0040_2000);
            let kept = ctx.shared.borrow().gui.window(HWND).unwrap().dlg_proc;
            assert_eq!(code_target(&ctx, kept), HIGH, "the procedure, through a thunk");
            assert!(crate::win32::unicode::is_unicode_proc(&ctx, kept), "a W procedure");
            assert_eq!(call(&ctx, &mut memory, "USER32.dll", "GetWindowLongPtrW", &[u64::from(HWND), DWLP_DLGPROC]), HIGH);
            // DWLP_USER is data.
            call(&ctx, &mut memory, "USER32.dll", "SetWindowLongPtrW", &[u64::from(HWND), DWLP_USER, DATA]);
            assert_eq!(call(&ctx, &mut memory, "USER32.dll", "GetWindowLongPtrW", &[u64::from(HWND), DWLP_USER]), DATA);
            assert_eq!(code_target(&ctx, ctx.shared.borrow().gui.window(HWND).unwrap().dlg_proc), HIGH, "still the procedure");
            // A LONG at 4 is no procedure in a 64-bit process.
            call(&ctx, &mut memory, "USER32.dll", "SetWindowLongW", &[u64::from(HWND), 4, 0x0040_3000]);
            assert_eq!(ctx.shared.borrow().gui.window(HWND).unwrap().dlg_proc, kept);
            // DWLP_MSGRESULT: an LRESULT, read whole.
            call(&ctx, &mut memory, "USER32.dll", "SetWindowLongPtrW", &[u64::from(HWND), DWLP_MSGRESULT, DATA]);
            assert_eq!(crate::win32::controls::msg_result(&ctx, HWND), 0x42);
            assert_eq!(ctx.shared.borrow().wide_data.result, Some((0x42, DATA)), "given back whole");
            crate::win32::controls::set_msg_result(&ctx, HWND, u32::MAX);
            assert_eq!(&ctx.shared.borrow().gui.window(HWND).unwrap().extra[..8], &u64::MAX.to_le_bytes(), "-1, all 8 bytes");
        }

        #[test]
        fn a_message_sent_with_wide_parameters_reaches_the_procedure_whole_and_its_result_comes_back_whole() {
            let (ctx, mut memory) = memory();
            window(&ctx, HWND, "Plain", 0);
            memory.result = DATA;
            assert_eq!(call(&ctx, &mut memory, "USER32.dll", "SendMessageW", &[u64::from(HWND), WM_USER, WPARAM, LPARAM]), DATA);
            assert_eq!(called_with(&memory, PROC, WM_USER), [u64::from(HWND), WM_USER, WPARAM, LPARAM]);
            // Handed on by a subclass to the procedure it replaced.
            assert_eq!(call(&ctx, &mut memory, "USER32.dll", "CallWindowProcW", &[u64::from(PROC), u64::from(HWND), WM_USER + 1, WPARAM, LPARAM]), DATA);
            assert_eq!(called_with(&memory, PROC, WM_USER + 1), [u64::from(HWND), WM_USER + 1, WPARAM, LPARAM]);
            assert!(ctx.shared.borrow().wide_data.in_flight.is_empty(), "delivered");
            // A result that fits stays as it was, -1 included.
            memory.result = u64::MAX;
            assert_eq!(call(&ctx, &mut memory, "USER32.dll", "SendMessageW", &[u64::from(HWND), WM_USER, 1, 2]), u64::MAX);
            memory.result = 5;
            assert_eq!(call(&ctx, &mut memory, "USER32.dll", "SendMessageW", &[u64::from(HWND), WM_USER, 1, 2]), 5);
            assert_eq!(called_with(&memory, PROC, WM_USER), [u64::from(HWND), WM_USER, 1, 2]);
        }

        #[test]
        fn a_posted_message_with_wide_parameters_is_retrieved_and_dispatched_whole() {
            let (ctx, mut memory) = memory();
            window(&ctx, HWND, "Plain", 0);
            assert_ne!(call(&ctx, &mut memory, "USER32.dll", "PostMessageW", &[u64::from(HWND), WM_USER, WPARAM, LPARAM]), 0);
            let msg: u32 = 0x8000;
            // PeekMessage without PM_REMOVE sees it whole and leaves it.
            assert_ne!(call(&ctx, &mut memory, "USER32.dll", "PeekMessageW", &[u64::from(msg), 0, 0, 0, 0]), 0);
            let view = View::new(&memory, &MSG, msg);
            assert_eq!((view.get(&mut memory, 2), view.get(&mut memory, 3)), (WPARAM, LPARAM));
            assert_ne!(call(&ctx, &mut memory, "USER32.dll", "GetMessageW", &[u64::from(msg), 0, 0, 0]), 0);
            assert_eq!(view.get(&mut memory, 1), WM_USER);
            assert_eq!((view.get(&mut memory, 2), view.get(&mut memory, 3)), (WPARAM, LPARAM));
            assert!(ctx.shared.borrow().wide_data.in_flight.is_empty(), "retrieved");
            call(&ctx, &mut memory, "USER32.dll", "DispatchMessageW", &[u64::from(msg)]);
            assert_eq!(called_with(&memory, PROC, WM_USER), [u64::from(HWND), WM_USER, WPARAM, LPARAM]);
        }

        #[test]
        fn enumeration_lparams_reach_their_callbacks_whole() {
            let (ctx, mut memory) = memory();
            window(&ctx, HWND, "Plain", 0);
            memory.result = 1;
            const CALLBACK: u64 = 0x0040_5000;
            call(&ctx, &mut memory, "USER32.dll", "EnumWindows", &[CALLBACK, DATA]);
            assert_eq!(memory.calls.last().cloned(), Some((CALLBACK, vec![u64::from(HWND), DATA])));
            memory.calls.clear();
            call(&ctx, &mut memory, "USER32.dll", "EnumDisplayMonitors", &[0, 0, CALLBACK, DATA]);
            assert_eq!(memory.calls.last().map(|(at, args)| (*at, args[3])), Some((CALLBACK, DATA)));
            memory.calls.clear();
            // EnumFontFamiliesExW(dc, LOGFONTW, callback, lParam, flags)
            call(&ctx, &mut memory, "GDI32.dll", "EnumFontFamiliesExW", &[0, 0, CALLBACK, DATA, 0]);
            assert!(!memory.calls.is_empty(), "families enumerated");
            assert!(memory.calls.iter().all(|(at, args)| *at == CALLBACK && args[3] == DATA), "{:x?}", memory.calls);
        }

        #[test]
        fn a_thread_parameter_above_4_gib_is_kept_whole() {
            let (ctx, mut memory) = memory();
            let parameter_of = |start: u32| ctx.shared.borrow().sync.starts.values().find(|s| s.0 == start).expect("a start").1;
            assert_ne!(call(&ctx, &mut memory, "KERNEL32.dll", "CreateThread", &[0, 0, 0x0040_6000, DATA, 0, 0]), 0);
            assert_eq!(parameter_of(0x0040_6000), DATA);
            assert_ne!(call(&ctx, &mut memory, "ucrtbase.dll", "_beginthreadex", &[0, 0, 0x0040_7000, DATA + 1, 0, 0]), 0);
            assert_eq!(parameter_of(0x0040_7000), DATA + 1);
        }

        #[test]
        fn window_properties_are_given_back_whole() {
            let (ctx, mut memory) = memory();
            window(&ctx, HWND, "Plain", 0);
            let key: u32 = 0x2_0000;
            memory.write_bytes(key, &wide("Mine")).unwrap();
            assert_eq!(call(&ctx, &mut memory, "USER32.dll", "SetPropW", &[u64::from(HWND), u64::from(key), DATA]), 1);
            assert_eq!(call(&ctx, &mut memory, "USER32.dll", "GetPropW", &[u64::from(HWND), u64::from(key)]), DATA);
            assert_eq!(call(&ctx, &mut memory, "USER32.dll", "RemovePropW", &[u64::from(HWND), u64::from(key)]), DATA);
            assert_eq!(call(&ctx, &mut memory, "USER32.dll", "GetPropW", &[u64::from(HWND), u64::from(key)]), 0);
            assert!(ctx.shared.borrow().gui.window(HWND).unwrap().wide_props.is_empty());
        }

        #[test]
        fn create_window_and_dialog_parameters_reach_wm_create_and_wm_initdialog_whole() {
            let (ctx, mut memory) = memory();
            let ctx = with_builtin(ctx);
            let class: u32 = 0x5000;
            memory.write_bytes(0x2_0000, &wide("Created")).unwrap();
            write_struct(&mut memory, &WNDCLASSEX, class, &[0x3]);
            let view = View::new(&memory, &WNDCLASSEX, class);
            view.set_wide(&mut memory, 2, u64::from(PROC));
            view.set_wide(&mut memory, 10, 0x2_0000);
            assert_ne!(call(&ctx, &mut memory, "USER32.dll", "RegisterClassExW", &[u64::from(class)]), 0);
            // WM_NCCREATE: go on.
            memory.result = 1;
            let hwnd = call(&ctx, &mut memory, "USER32.dll", "CreateWindowExW", &[0, 0x2_0000, 0, 0, 0, 0, 50, 50, 0, 0, 0, DATA]);
            assert_ne!(hwnd, 0);
            const WM_CREATE: u64 = 1;
            let cs = called_with(&memory, PROC, WM_CREATE)[3] as u32;
            assert_eq!(View::new(&memory, &CREATESTRUCT, cs).get(&mut memory, 0), DATA, "lpCreateParams");
            // CreateDialogIndirectParamW(instance, template, owner, procedure, parameter):
            // a template of no items.
            let template: u32 = 0x6000;
            memory.write_bytes(template, &[0u8; 32]).unwrap();
            const DIALOG: u32 = 0x0040_9000;
            memory.calls.clear();
            call(&ctx, &mut memory, "USER32.dll", "CreateDialogIndirectParamW", &[0, u64::from(template), 0, u64::from(DIALOG), DATA]);
            const WM_INITDIALOG: u64 = 0x110;
            assert_eq!(called_with(&memory, DIALOG, WM_INITDIALOG)[3], DATA);
        }

        #[test]
        fn a_hook_handed_on_gets_the_parameters_whole() {
            let (ctx, mut memory) = memory();
            const WH_CALLWNDPROC: u64 = 4;
            let lower = call(&ctx, &mut memory, "USER32.dll", "SetWindowsHookExW", &[WH_CALLWNDPROC, 0x0040_A000, 0xBFF6_0000, 0]);
            let upper = call(&ctx, &mut memory, "USER32.dll", "SetWindowsHookExW", &[WH_CALLWNDPROC, 0x0040_B000, 0xBFF6_0000, 0]);
            assert!(lower != 0 && upper != 0);
            call(&ctx, &mut memory, "USER32.dll", "CallNextHookEx", &[upper, 0, WPARAM, LPARAM]);
            assert_eq!(memory.calls.last().cloned(), Some((0x0040_A000, vec![0, WPARAM, LPARAM])));
        }

        #[test]
        fn send_message_callback_passes_the_message_its_data_and_the_result_whole() {
            // #309, with #283's values.
            let (ctx, mut memory) = memory();
            window(&ctx, HWND, "Plain", 0);
            memory.result = DATA;
            const CALLBACK: u32 = 0x0040_6000;
            const CALLBACK_DATA: u64 = 0x3_0000_0033;
            let args = [u64::from(HWND), WM_USER, WPARAM, LPARAM, u64::from(CALLBACK), CALLBACK_DATA];
            assert_eq!(call(&ctx, &mut memory, "USER32.dll", "SendMessageCallbackW", &args), 1);
            assert_eq!(called_with(&memory, PROC, WM_USER), [u64::from(HWND), WM_USER, WPARAM, LPARAM]);
            assert_eq!(memory.calls.last().cloned(), Some((u64::from(CALLBACK), vec![u64::from(HWND), WM_USER, CALLBACK_DATA, DATA])));
            assert!(ctx.shared.borrow().wide_data.in_flight.is_empty(), "delivered");
            // A callback above 4 GiB is called there.
            let args = [u64::from(HWND), WM_USER, 1, 2, HIGH, 5];
            memory.result = 3;
            call(&ctx, &mut memory, "USER32.dll", "SendMessageCallbackA", &args);
            let (called, args) = memory.calls.last().cloned().unwrap();
            assert_eq!(code_target(&ctx, called as u32), HIGH);
            assert_eq!(args, [u64::from(HWND), WM_USER, 5, 3]);
        }

        /// The next message GetMessageW retrieves into `msg`, made due now
        /// if it is the last timer's.
        fn timer_message(ctx: &ApiContext, memory: &mut Calls, msg: u32) {
            ctx.shared.borrow_mut().gui.timers.last_mut().unwrap().due = 0;
            assert_ne!(call(ctx, memory, "USER32.dll", "GetMessageW", &[u64::from(msg), 0, 0, 0]), 0);
        }

        #[test]
        fn a_timer_id_above_4_gib_comes_back_whole_in_wm_timer_and_kill_timer_finds_it() {
            // #307: the id, a UINT_PTR, was kept as its low half.
            let (ctx, mut memory) = memory();
            window(&ctx, HWND, "Plain", 0);
            const WM_TIMER: u64 = 0x113;
            assert_eq!(call(&ctx, &mut memory, "USER32.dll", "SetTimer", &[u64::from(HWND), DATA, 10, 0]), DATA);
            assert_eq!(ctx.shared.borrow().gui.timers.last().unwrap().id, DATA);
            let msg: u32 = 0x8000;
            timer_message(&ctx, &mut memory, msg);
            let view = View::new(&memory, &MSG, msg);
            assert_eq!((view.get(&mut memory, 1), view.get(&mut memory, 2)), (WM_TIMER, DATA), "WM_TIMER's wParam whole");
            call(&ctx, &mut memory, "USER32.dll", "DispatchMessageW", &[u64::from(msg)]);
            assert_eq!(called_with(&memory, PROC, WM_TIMER), [u64::from(HWND), WM_TIMER, DATA, 0]);
            // With a TimerProc: called with the whole id.
            const TIMER_PROC: u32 = 0x0040_7000;
            call(&ctx, &mut memory, "USER32.dll", "SetTimer", &[u64::from(HWND), DATA, 10, u64::from(TIMER_PROC)]);
            assert_eq!(ctx.shared.borrow().gui.timers.len(), 1, "the same timer, replaced");
            timer_message(&ctx, &mut memory, msg);
            call(&ctx, &mut memory, "USER32.dll", "DispatchMessageW", &[u64::from(msg)]);
            assert_eq!(called_with(&memory, TIMER_PROC, WM_TIMER)[..3], [u64::from(HWND), WM_TIMER, DATA]);
            assert!(ctx.shared.borrow().wide_data.in_flight.is_empty(), "retrieved");
            // KillTimer finds it by its whole id, not by its low half.
            assert_eq!(call(&ctx, &mut memory, "USER32.dll", "KillTimer", &[u64::from(HWND), 0x42]), 0);
            assert_eq!(call(&ctx, &mut memory, "USER32.dll", "KillTimer", &[u64::from(HWND), DATA]), 1);
            assert!(ctx.shared.borrow().gui.timers.is_empty());
        }

        #[test]
        fn class_extra_bytes_are_kept_and_pointer_sized_in_a_64_bit_process() {
            // #308: cbClsExtra was recorded, its bytes not kept at all.
            let (ctx, mut memory) = memory();
            let class = 0x5000;
            memory.write_bytes(0x2_0000, &wide("Extra")).unwrap();
            // style, procedure, cbClsExtra 16.
            write_struct(&mut memory, &WNDCLASSEX, class, &[0, PROC, 16, 0, 0x40_0000]);
            View::new(&memory, &WNDCLASSEX, class).set_wide(&mut memory, 10, 0x2_0000);
            assert_ne!(call(&ctx, &mut memory, "USER32.dll", "RegisterClassExW", &[u64::from(class)]), 0);
            let info: u32 = 0x6000;
            assert_ne!(call(&ctx, &mut memory, "USER32.dll", "GetClassInfoExW", &[0x40_0000, 0x2_0000, u64::from(info)]), 0);
            assert_eq!(View::new(&memory, &WNDCLASSEX, info).get(&mut memory, 3), 16, "cbClsExtra");
            window(&ctx, HWND, "Extra", 0);
            const GCL_CBCLSEXTRA: u64 = (-20i64) as u64;
            assert_eq!(call(&ctx, &mut memory, "USER32.dll", "GetClassLongPtrW", &[u64::from(HWND), GCL_CBCLSEXTRA]), 16);
            for index in [0, 8] {
                assert_eq!(call(&ctx, &mut memory, "USER32.dll", "GetClassLongPtrW", &[u64::from(HWND), index]), 0, "zeroed");
                assert_eq!(call(&ctx, &mut memory, "USER32.dll", "SetClassLongPtrW", &[u64::from(HWND), index, DATA]), 0);
                assert_eq!(call(&ctx, &mut memory, "USER32.dll", "GetClassLongPtrA", &[u64::from(HWND), index]), DATA, "{index}");
                assert_eq!(call(&ctx, &mut memory, "USER32.dll", "SetClassLongPtrA", &[u64::from(HWND), index, DATA]), DATA, "the previous one");
            }
            // SetClassLongW (a LONG) writes 4 bytes; GetClassLongW reads 4.
            assert_eq!(call(&ctx, &mut memory, "USER32.dll", "SetClassLongW", &[u64::from(HWND), 8, 0x99]), 0x42);
            assert_eq!(call(&ctx, &mut memory, "USER32.dll", "GetClassLongPtrW", &[u64::from(HWND), 8]), 0x1_0000_0099);
            assert_eq!(call(&ctx, &mut memory, "USER32.dll", "GetClassLongW", &[u64::from(HWND), 12]), 1);
            // Past the extra bytes: nothing, and ERROR_INVALID_INDEX.
            assert_eq!(call(&ctx, &mut memory, "USER32.dll", "SetClassLongPtrW", &[u64::from(HWND), 12, DATA]), 0);
            assert_eq!(ctx.shared.borrow().last_error, 1413);
            assert_eq!(call(&ctx, &mut memory, "USER32.dll", "GetClassLongW", &[u64::from(HWND), 12]), 1, "untouched");
            // The class's bytes, shared by its windows.
            window(&ctx, HWND + 4, "Extra", 0);
            assert_eq!(call(&ctx, &mut memory, "USER32.dll", "GetClassLongPtrW", &[u64::from(HWND + 4), 0]), DATA);
        }

        #[test]
        fn a_32_bit_program_keeps_its_values_as_they_are() {
            let (ctx, sparse) = x86();
            let mut memory = Calls::new(sparse);
            window(&ctx, HWND, "Plain", 8);
            memory.result = 1;
            let call32 = |memory: &mut Calls, name: &str, args: &[u32]| {
                let import = ImportName::ByName(name.into());
                let args = crate::kernel::syscall::Args::narrow(args);
                crate::kernel::syscall::SystemCalls::call(&ctx, memory, "USER32.dll", &import, &args, 0).map(|o| o.value)
            };
            call32(&mut memory, "EnumWindows", &[0x0040_5000, 0xFFFF_FFF0]);
            assert_eq!(memory.calls.last().cloned(), Some((0x0040_5000, vec![u64::from(HWND), 0xFFFF_FFF0])));
            call32(&mut memory, "SendMessageA", &[HWND, 0x400, 0xFFFF_FFFF, 0x42]);
            assert_eq!(memory.calls.last().cloned(), Some((u64::from(PROC), vec![u64::from(HWND), 0x400, 0xFFFF_FFFF, 0x42])));
            call32(&mut memory, "SetWindowLongA", &[HWND, 4, 0x1234_5678]);
            assert_eq!(call32(&mut memory, "GetWindowLongA", &[HWND, 4]), Some(0x1234_5678));
            assert_eq!(&ctx.shared.borrow().gui.window(HWND).unwrap().extra[4..8], &0x1234_5678u32.to_le_bytes());
            // A class's extra bytes, 4 at a time (#308).
            ctx.shared.borrow_mut().gui.classes.push(crate::win32::GuestClass { name: "Plain".into(), extra: vec![0; 8], ..Default::default() });
            assert_eq!(call32(&mut memory, "SetClassLongA", &[HWND, 4, 0xFFFF_FFF0]), Some(0));
            assert_eq!(call32(&mut memory, "GetClassLongA", &[HWND, 4]), Some(0xFFFF_FFF0));
            assert_eq!(call32(&mut memory, "GetClassLongW", &[HWND, 6]), Some(0), "past the end");
            // A timer id is 32 bits (#307).
            assert_eq!(call32(&mut memory, "SetTimer", &[HWND, 0xFFFF_FFF0, 10, 0]), Some(0xFFFF_FFF0));
            assert_eq!(ctx.shared.borrow().gui.timers.last().map(|t| t.id), Some(0xFFFF_FFF0));
            assert_eq!(call32(&mut memory, "KillTimer", &[HWND, 0xFFFF_FFF0]), Some(1));
            let shared = ctx.shared.borrow();
            let data = &shared.wide_data;
            assert!(data.args.is_empty() && data.in_flight.is_empty() && data.result.is_none());
        }
    }
}

#[cfg(test)]
mod split_high_tests;

#[cfg(test)]
mod nested_high_tests;

#[cfg(test)]
mod scope_tests;

#[cfg(test)]
mod kept_tests;

#[cfg(test)]
mod heap_route_tests;

#[cfg(test)]
mod by_place_tests;

#[cfg(test)]
mod heap_calls {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use crate::kernel::pe::ImportName;
    use crate::kernel::syscall::{Args, SystemCalls};
    use crate::win32::nt6::testing::{x64, Calls};

    #[test]
    fn a_64_bit_call_is_dispatched_without_heap_allocations() {
        // On the bare-metal kernel every heap allocation takes one lock,
        // shared by all processors. While Firefox draws, its processes
        // make tens of thousands of calls a second, and the dispatch of
        // each one lowered DLL names, copied the function's name and
        // built argument lists on the heap: about ten allocations a call,
        // before the function did anything (#390). What is left here: the
        // test memory's own read of the thread's last error (a Vec in
        // `Calls`, not in the kernel's memory). The W functions call
        // the A function they wrap by a name kept for good (#394: it was
        // copied on every call).
        let (ctx, sparse) = x64();
        let mut memory = Calls::new(sparse);
        for (dll, name, args, most) in [
            ("KERNEL32.dll", "GetTickCount", vec![], 1),
            ("api-ms-win-core-synch-l1-2-0.dll", "WakeByAddressSingle", vec![0x5000], 1),
            ("USER32.dll", "PeekMessageW", vec![0x5000u64, 0, 0, 0, 1], 1),
            ("USER32.dll", "PostMessageW", vec![0, 0x400, 0, 0], 1),
            ("api-ms-win-crt-math-l1-1-0.dll", "powf", vec![], 1),
        ] {
            let import = ImportName::ByName(name.into());
            let args = Args::from_wide(&args, true);
            // The first call may set things up for the process.
            SystemCalls::call(&ctx, &mut memory, dll, &import, &args, 0);
            let (outcome, made) = crate::kernel::sized::TestHeap::counted(|| SystemCalls::call(&ctx, &mut memory, dll, &import, &args, 0));
            assert!(outcome.is_some(), "{name}");
            assert!(made <= most, "{name}: {made} allocations");
        }
    }

    #[test]
    fn a_call_through_a_get_proc_address_slot_copies_no_names() {
        // #394: a function handed out by GetProcAddress (Direct3D 11's COM
        // methods, Firefox's lookups) is called through a numbered slot,
        // and resolving the slot copied its DLL's and function's names on
        // every call, twice (for its argument count, then the call).
        let (ctx, sparse) = x64();
        let mut memory = Calls::new(sparse);
        // The slot GetProcAddress hands out (`kernel32::import_thunk`).
        let index = {
            let mut shared = ctx.shared.borrow_mut();
            shared.dynamic_imports.push(("KERNEL32.dll".into(), "GetTickCount".into()));
            shared.dynamic_resolved.push(crate::win32::dynamic_target("KERNEL32.dll", "GetTickCount"));
            shared.dynamic_imports.len() - 1
        };
        let slot = ImportName::ByName(format!("slot{index}"));
        let args = Args::from_wide(&[], true);
        assert_eq!(SystemCalls::arg_count64(&ctx, "OTW_DYNAMIC", &slot), Some(0));
        SystemCalls::call(&ctx, &mut memory, "OTW_DYNAMIC", &slot, &args, 0);
        let (count, made) = crate::kernel::sized::TestHeap::counted(|| SystemCalls::arg_count64(&ctx, "OTW_DYNAMIC", &slot));
        assert_eq!((count, made), (Some(0), 0));
        let (outcome, made) = crate::kernel::sized::TestHeap::counted(|| SystemCalls::call(&ctx, &mut memory, "OTW_DYNAMIC", &slot, &args, 0));
        assert!(outcome.is_some());
        assert!(made <= 1, "{made} allocations (the test memory's read of the last error is one)");
        assert_eq!(SystemCalls::describe(&ctx, "OTW_DYNAMIC", &slot), "KERNEL32.dll!GetTickCount");
    }

    #[test]
    fn a_64_bit_call_is_dispatched_without_reading_the_environment() {
        // A trace switch read on every call (`OTW_TRACE_X64`,
        // `OTW_TRACE_HIGH`) costs a heap allocation per read on a Windows
        // host, where the standard library copies the name into a wide
        // string first, and not on Linux or macOS: GetTickCount made 4
        // allocations a call on Windows only (#397). The dispatch reads
        // each switch once and keeps it, so this holds on every host.
        let (ctx, sparse) = x64();
        let mut memory = Calls::new(sparse);
        for (dll, name, args) in [
            ("KERNEL32.dll", "GetTickCount", vec![]),
            ("api-ms-win-core-synch-l1-2-0.dll", "WakeByAddressSingle", vec![0x5000]),
            ("USER32.dll", "PeekMessageW", vec![0x5000u64, 0, 0, 0, 1]),
            ("USER32.dll", "PostMessageW", vec![0, 0x400, 0, 0]),
        ] {
            let import = ImportName::ByName(name.into());
            let args = Args::from_wide(&args, true);
            // The first call reads the switches.
            SystemCalls::call(&ctx, &mut memory, dll, &import, &args, 0);
            let before = std::env::reads();
            let outcome = SystemCalls::call(&ctx, &mut memory, dll, &import, &args, 0);
            assert!(outcome.is_some(), "{name}");
            assert_eq!(std::env::reads() - before, 0, "{name}: variables read");
        }
    }
}
