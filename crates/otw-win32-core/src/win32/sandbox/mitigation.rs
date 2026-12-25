//! Process mitigations: what a process is started with
//! (PROC_THREAD_ATTRIBUTE_MITIGATION_POLICY, ..._CHILD_PROCESS_POLICY)
//! and adds later (`SetProcessMitigationPolicy`), kept per process and
//! reported as they are (`GetProcessMitigationPolicy`). Once on, a
//! mitigation stays on: a `SetProcessMitigationPolicy` that would turn
//! one off fails with ERROR_ACCESS_DENIED (64-bit processes always have
//! DEP).
//!
//! What OTW enforces ([`gate`]), for the process itself:
//! - ProhibitDynamicCode: VirtualAlloc(Ex/2/ExNuma/FromApp),
//!   VirtualProtect(Ex/FromApp) and NtAllocate/NtProtectVirtualMemory
//!   asking for an executable protection fail with
//!   ERROR_DYNAMIC_CODE_BLOCKED (STATUS_DYNAMIC_CODE_BLOCKED), as do
//!   MapViewOfFile(Ex) views with FILE_MAP_EXECUTE.
//! - NoChildProcessCreation (PROCESS_CREATION_CHILD_PROCESS_RESTRICTED):
//!   CreateProcess*, WinExec, ShellExecute(Ex) and the NT process calls
//!   fail with ERROR_ACCESS_DENIED (SE_ERR_ACCESSDENIED, STATUS_ACCESS_DENIED).
//! - DisallowWin32kSystemCalls: calls into USER32 and GDI32 fail with
//!   ERROR_ACCESS_DENIED, as their system calls do on Windows, but for the
//!   ones Windows answers in user mode ([`USER_MODE`]).
//! - NoRemoteImages / NoLowMandatoryLabelImages: LoadLibrary(Ex) and
//!   LdrLoadDll of a DLL on a network path (\\server\share\..., \\?\UNC\...),
//!   or in a low-integrity folder (...\AppData\LocalLow\..., ...\Temp\Low\...;
//!   OTW has no file labels yet), fail with ERROR_ACCESS_DENIED.
//! - DisableNonSystemFonts: AddFontResource(Ex) of a font outside the
//!   Windows Fonts folder and AddFontMemResourceEx fail.
//!
//! Kept and reported only: DEP, ASLR, SEHOP, heap terminate, strict
//! handle checks, extension point disable, CFG, signature policy, prefer
//! System32 images, FSCTL disable and the rest of the second word.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::{pid, refuse, with, Policy, ERROR_ACCESS_DENIED, ERROR_DYNAMIC_CODE_BLOCKED, ERROR_INVALID_HANDLE, ERROR_INVALID_PARAMETER};
use crate::win32::{ApiContext, ApiOutcome, GuestMemory, GuestMemoryAt};

/// What a process has that [`gate`] enforces.
pub const ENFORCE_DYNAMIC_CODE: u32 = 0x1;
pub const ENFORCE_NO_CHILD: u32 = 0x2;
pub const ENFORCE_WIN32K: u32 = 0x4;
pub const ENFORCE_NO_REMOTE_IMAGES: u32 = 0x8;
pub const ENFORCE_NO_LOW_LABEL_IMAGES: u32 = 0x10;
pub const ENFORCE_FONTS: u32 = 0x20;

/// PROCESS_MITIGATION_POLICY.
pub const DEP: usize = 0;
pub const ASLR: usize = 1;
pub const DYNAMIC_CODE: usize = 2;
pub const STRICT_HANDLE_CHECK: usize = 3;
pub const SYSTEM_CALL_DISABLE: usize = 4;
pub const OPTIONS_MASK: usize = 5;
pub const EXTENSION_POINT_DISABLE: usize = 6;
pub const CONTROL_FLOW_GUARD: usize = 7;
pub const SIGNATURE: usize = 8;
pub const FONT_DISABLE: usize = 9;
pub const IMAGE_LOAD: usize = 10;
pub const CHILD_PROCESS: usize = 13;
pub const SIDE_CHANNEL_ISOLATION: usize = 14;
pub const USER_SHADOW_STACK: usize = 15;
pub const SEHOP: usize = 18;
pub const CLASSES: usize = 19;

/// The PROCESS_CREATION_MITIGATION_POLICY_* bits this layer knows (the
/// ALWAYS_ON and ALWAYS_OFF settings of each), for ProcessMitigationOptionsMask.
pub const KNOWN: [u64; 2] = [0x3333_3333_3333_3307, 0x0300_0000_3333_3330];

/// A process's mitigations: each policy's flags, as
/// GetProcessMitigationPolicy reports them, and the words it was created
/// with.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Policies {
    pub classes: [u32; CLASSES],
    pub creation: [u64; 2],
}

/// The 4-bit setting of a creation word at `shift` is ALWAYS_ON.
fn on(word: u64, shift: u32) -> bool {
    (word >> shift) & 0x3 == 1
}

impl Policies {
    pub fn is_empty(&self) -> bool {
        self.classes.iter().all(|&c| c == 0) && self.creation == [0, 0]
    }

    /// What PROC_THREAD_ATTRIBUTE_MITIGATION_POLICY's `words` and
    /// PROC_THREAD_ATTRIBUTE_CHILD_PROCESS_POLICY's `child` start a
    /// process with.
    pub fn at_creation(words: [u64; 2], child: u32) -> Self {
        let [first, second] = words;
        let mut classes = [0u32; CLASSES];
        let mut set = |class: usize, bit: u32, yes: bool| {
            if yes {
                classes[class] |= bit;
            }
        };
        // DEP_ENABLE; without DEP_ATL_THUNK_ENABLE its emulation is off.
        set(DEP, 1, first & 0x1 != 0);
        set(DEP, 2, first & 0x1 != 0 && first & 0x2 == 0);
        set(SEHOP, 1, first & 0x4 != 0);
        let relocate = (first >> 8) & 0x3;
        set(ASLR, 2, relocate == 1 || relocate == 3);
        set(ASLR, 8, relocate == 3);
        set(ASLR, 1, on(first, 16));
        set(ASLR, 4, on(first, 20));
        set(STRICT_HANDLE_CHECK, 3, on(first, 24));
        set(SYSTEM_CALL_DISABLE, 1, on(first, 28));
        set(EXTENSION_POINT_DISABLE, 1, on(first, 32));
        let dynamic = (first >> 36) & 0x3;
        set(DYNAMIC_CODE, 1, dynamic == 1 || dynamic == 3);
        set(DYNAMIC_CODE, 2, dynamic == 3);
        set(CONTROL_FLOW_GUARD, 1, on(first, 40));
        let signed = (first >> 44) & 0x3;
        set(SIGNATURE, 1, signed == 1);
        set(SIGNATURE, 2, signed == 3);
        set(FONT_DISABLE, 1, on(first, 48));
        set(IMAGE_LOAD, 1, on(first, 52));
        set(IMAGE_LOAD, 2, on(first, 56));
        set(IMAGE_LOAD, 4, on(first, 60));
        set(CONTROL_FLOW_GUARD, 4, on(second, 8));
        set(DYNAMIC_CODE, 4, on(second, 20));
        set(USER_SHADOW_STACK, 1, on(second, 28));
        set(SYSTEM_CALL_DISABLE, 4, on(second, 56));
        // PROCESS_CREATION_CHILD_PROCESS_RESTRICTED (1), or
        // ..._RESTRICTED_UNLESS_SECURE (4): no children (OTW makes no
        // secure processes).
        set(CHILD_PROCESS, 1, child & 0x5 != 0);
        set(CHILD_PROCESS, 4, child & 0x4 != 0);
        Self { classes, creation: words }
    }

    /// What of these [`gate`] enforces (`ENFORCE_*`).
    pub fn enforced(&self) -> u32 {
        let c = &self.classes;
        let mut enforced = 0;
        for (yes, bit) in [
            (c[DYNAMIC_CODE] & 1 != 0, ENFORCE_DYNAMIC_CODE),
            (c[CHILD_PROCESS] & 1 != 0, ENFORCE_NO_CHILD),
            (c[SYSTEM_CALL_DISABLE] & 1 != 0, ENFORCE_WIN32K),
            (c[IMAGE_LOAD] & 1 != 0, ENFORCE_NO_REMOTE_IMAGES),
            (c[IMAGE_LOAD] & 2 != 0, ENFORCE_NO_LOW_LABEL_IMAGES),
            (c[FONT_DISABLE] & 1 != 0, ENFORCE_FONTS),
        ] {
            if yes {
                enforced |= bit;
            }
        }
        enforced
    }

    /// A policy's flags as reported (a 64-bit process always has DEP, for
    /// good).
    pub fn flags(&self, class: usize, x64: bool) -> u32 {
        let flags = self.classes.get(class).copied().unwrap_or(0);
        if class == DEP && x64 {
            return flags | 1;
        }
        flags
    }

    /// SetProcessMitigationPolicy(`class`, `flags`): more mitigations,
    /// never fewer.
    pub fn set(&mut self, class: usize, flags: u32, x64: bool) -> Result<(), u32> {
        let valid = match class {
            DEP => 0x3,
            ASLR | DYNAMIC_CODE | SYSTEM_CALL_DISABLE | SIDE_CHANNEL_ISOLATION => 0xF,
            STRICT_HANDLE_CHECK | FONT_DISABLE => 0x3,
            EXTENSION_POINT_DISABLE | SEHOP => 0x1,
            SIGNATURE | IMAGE_LOAD => 0x1F,
            CHILD_PROCESS => 0x7,
            // Made at creation only, or asked only.
            OPTIONS_MASK | CONTROL_FLOW_GUARD => return Err(ERROR_INVALID_PARAMETER),
            11 | 12 | 15..=17 => u32::MAX,
            _ => return Err(ERROR_INVALID_PARAMETER),
        };
        if flags & !valid != 0 {
            return Err(ERROR_INVALID_PARAMETER);
        }
        let old = self.flags(class, x64);
        if old & !flags != 0 {
            return Err(ERROR_ACCESS_DENIED);
        }
        self.classes[class] = flags;
        Ok(())
    }

    /// GetProcessMitigationPolicy's structure for `class` (None: no such
    /// policy).
    pub fn report(&self, class: usize, x64: bool) -> Option<Vec<u8>> {
        match class {
            // PROCESS_MITIGATION_DEP_POLICY: flags, then Permanent.
            DEP => {
                let flags = self.flags(DEP, x64);
                let mut bytes = flags.to_le_bytes().to_vec();
                bytes.extend_from_slice(&[u8::from(flags & 1 != 0), 0, 0, 0]);
                Some(bytes)
            }
            OPTIONS_MASK => Some(KNOWN.iter().chain(&[0]).flat_map(|w| w.to_le_bytes()).collect()),
            _ if class < CLASSES => Some(self.flags(class, x64).to_le_bytes().to_vec()),
            _ => None,
        }
    }
}

pub fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "SetProcessMitigationPolicy" => 3,
        "GetProcessMitigationPolicy" => 4,
        _ => return None,
    })
}

pub fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u64]) -> Option<ApiOutcome> {
    let count = arg_count(name)?;
    // (The buffers whole: a 64-bit program's may be above 4 GiB, #2028.)
    let arg = |i: usize| args.get(i).copied().unwrap_or(0);
    let p = |i: usize| arg(i) as u32;
    let ok = |value: u64| Some(ApiOutcome::wide(value, count));
    let fail = |code: u32| refuse(ctx, code, 0, count);
    let me = pid(ctx);
    let x64 = ctx.shared.borrow().x64;
    match name {
        "SetProcessMitigationPolicy" => {
            // (policy, buffer, length): for this process.
            let class = p(0) as usize;
            let size = if class == DEP { 8 } else { 4 };
            if p(2) < size {
                return fail(ERROR_INVALID_PARAMETER);
            }
            let flags = memory.read_u32_at(arg(1)).unwrap_or(0);
            let set = with(|r| {
                let entry = r.entry(me);
                let mut policies = entry.mitigations;
                policies.set(class, flags, x64)?;
                entry.mitigations = policies;
                Ok(())
            });
            match set {
                Ok(()) => {
                    super::changed();
                    ok(1)
                }
                Err(code) => fail(code),
            }
        }
        "GetProcessMitigationPolicy" => {
            // (process, policy, buffer, length)
            let Some(process) = super::job::process_of(ctx, p(0)) else {
                return fail(ERROR_INVALID_HANDLE);
            };
            let policies = with(|r| r.processes.get(&process).map(|e| e.mitigations).unwrap_or_default());
            let x64 = if process == me { x64 } else { crate::win32::procs::find(process).map_or(x64, |info| info.x64) };
            let Some(bytes) = policies.report(p(1) as usize, x64) else {
                return fail(ERROR_INVALID_PARAMETER);
            };
            // ProcessMitigationOptionsMask takes two or three words.
            let wanted = if p(1) as usize == OPTIONS_MASK && p(3) == 16 { 16 } else { bytes.len() as u32 };
            if p(3) < wanted {
                return fail(ERROR_INVALID_PARAMETER);
            }
            let _ = memory.write_bytes_at(arg(2), &bytes[..wanted as usize]);
            ok(1)
        }
        _ => None,
    }
}

/// USER32 and GDI32 functions Windows answers in user mode, which work
/// with win32k system calls disabled.
pub const USER_MODE: &[&str] = &[
    "wsprintfA", "wsprintfW", "wvsprintfA", "wvsprintfW", "CharUpperA", "CharUpperW", "CharLowerA", "CharLowerW", "CharUpperBuffA",
    "CharUpperBuffW", "CharLowerBuffA", "CharLowerBuffW", "CharNextA", "CharNextW", "CharPrevA", "CharPrevW", "CharNextExA",
    "CharPrevExA", "IsCharAlphaA", "IsCharAlphaW", "IsCharAlphaNumericA", "IsCharAlphaNumericW", "IsCharUpperA", "IsCharUpperW",
    "IsCharLowerA", "IsCharLowerW", "CharToOemA", "CharToOemW", "OemToCharA", "OemToCharW", "CharToOemBuffA", "CharToOemBuffW",
    "OemToCharBuffA", "OemToCharBuffW", "LoadStringA", "LoadStringW", "SetRect", "SetRectEmpty", "CopyRect", "InflateRect",
    "OffsetRect", "IntersectRect", "UnionRect", "SubtractRect", "EqualRect", "IsRectEmpty", "PtInRect", "GetSystemMetrics",
    "GetSystemMetricsForDpi", "GetSysColor", "GetDpiForSystem",
];

/// Whether a call to `dll`'s `name` is a win32k system call.
pub fn is_win32k(dll: &str, name: &str) -> bool {
    let dll = dll.strip_suffix(".dll").or_else(|| dll.strip_suffix(".DLL")).unwrap_or(dll);
    ["user32", "gdi32", "win32u", "gdi32full"].iter().any(|d| d.eq_ignore_ascii_case(dll)) && !USER_MODE.contains(&name)
}

/// Whether `path` is on another computer.
pub fn remote_path(path: &str) -> bool {
    let path = path.replace('/', "\\").to_ascii_lowercase();
    path.starts_with("\\\\?\\unc\\") || path.starts_with("\\??\\unc\\") || (path.starts_with("\\\\") && !path.starts_with("\\\\?\\") && !path.starts_with("\\\\.\\"))
}

/// Whether `path` is in a folder of low integrity (OTW has no file labels
/// yet: the folders Windows gives that label, the user's LocalLow and the
/// low temporary folder).
pub fn low_label_path(path: &str) -> bool {
    let path = path.replace('/', "\\").to_ascii_lowercase();
    path.contains("\\appdata\\locallow\\") || path.contains("\\temp\\low\\")
}

/// Whether a font file is one of the system's (in the Windows Fonts
/// folder).
fn system_font(path: &str) -> bool {
    path.replace('/', "\\").to_ascii_lowercase().contains("\\windows\\fonts\\")
}

/// A path argument at its whole address (a 64-bit program's may be above
/// 4 GiB, #1710).
fn read_text(memory: &mut dyn GuestMemory, at: u64, wide: bool) -> String {
    if at == 0 {
        return String::new();
    }
    if wide {
        crate::win32::nt6::typeinfo::wide_at(memory, at)
    } else {
        let mut bytes = Vec::new();
        while bytes.len() < 4096 {
            match memory.read_bytes_at(at + bytes.len() as u64, 1) {
                Some(b) if b[0] != 0 => bytes.push(b[0]),
                _ => break,
            }
        }
        String::from_utf8_lossy(&bytes).into_owned()
    }
}

/// A UNICODE_STRING's text.
fn read_unicode_string(memory: &mut dyn GuestMemory, at: u64) -> String {
    if at == 0 {
        return String::new();
    }
    // The UNICODE_STRING and its buffer whole (#2084).
    let length = memory.read_bytes_at(at, 2).map_or(0, |b| u16::from_le_bytes([b[0], b[1]])) as usize;
    let buffer = crate::win32::GuestMemoryAt::read_ptr_at(memory, at + u64::from(memory.ptr_size())).unwrap_or(0);
    let bytes = memory.read_bytes_at(buffer, length).unwrap_or_default();
    let units: Vec<u16> = bytes.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
    String::from_utf16_lossy(&units)
}

/// Whether a page protection lets code run.
fn executable(protection: u64) -> bool {
    protection & 0xF0 != 0
}

/// A call of a process with mitigations `policy.enforced`: refused when
/// they forbid it (None: it goes on).
pub fn gate(ctx: &ApiContext, memory: &mut dyn GuestMemory, policy: Policy, dll: &str, name: &str, args: &[u64]) -> Option<ApiOutcome> {
    let enforced = policy.enforced;
    let count = args.len();
    let arg = |i: usize| args.get(i).copied().unwrap_or(0);
    let denied = |value: u64| refuse(ctx, ERROR_ACCESS_DENIED, value, count);
    const STATUS_ACCESS_DENIED: u64 = 0xC000_0022;
    const STATUS_DYNAMIC_CODE_BLOCKED: u64 = 0xC000_0604;
    if enforced & ENFORCE_WIN32K != 0 && is_win32k(dll, name) {
        return denied(0);
    }
    if enforced & ENFORCE_NO_CHILD != 0 {
        match name {
            "CreateProcessA" | "CreateProcessW" | "CreateProcessAsUserA" | "CreateProcessAsUserW" | "CreateProcessWithTokenW"
            | "CreateProcessWithLogonW" | "CreateProcessInternalA" | "CreateProcessInternalW" | "ShellExecuteExA" | "ShellExecuteExW" => {
                return denied(0)
            }
            // SE_ERR_ACCESSDENIED; WinExec's ERROR_ACCESS_DENIED.
            "ShellExecuteA" | "ShellExecuteW" | "WinExec" => return denied(5),
            "NtCreateUserProcess" | "NtCreateProcess" | "NtCreateProcessEx" | "RtlCreateUserProcess" => return refuse(ctx, 0, STATUS_ACCESS_DENIED, count),
            _ => {}
        }
    }
    if enforced & ENFORCE_DYNAMIC_CODE != 0 {
        // (index of the process, or None; index of the protection)
        let me = pid(ctx);
        let this_process = |index: Option<usize>| match index {
            None => true,
            Some(index) => {
                let handle = arg(index);
                handle == u64::MAX || handle as u32 == u32::MAX || (name == "VirtualAlloc2" && handle == 0) || super::job::process_of(ctx, handle as u32) == Some(me)
            }
        };
        let (process, protection, nt) = match name {
            "VirtualAlloc" | "VirtualAllocFromApp" => (None, 3, false),
            "VirtualAllocEx" | "VirtualAllocExNuma" | "VirtualAlloc2" => (Some(0), 4, false),
            "VirtualProtect" | "VirtualProtectFromApp" => (None, 2, false),
            "VirtualProtectEx" => (Some(0), 3, false),
            "NtAllocateVirtualMemory" | "ZwAllocateVirtualMemory" => (Some(0), 5, true),
            "NtProtectVirtualMemory" | "ZwProtectVirtualMemory" => (Some(0), 3, true),
            "MapViewOfFile" | "MapViewOfFileEx" if arg(1) & 0x20 != 0 => (None, usize::MAX, false),
            _ => (None, 0, false),
        };
        if protection != 0 && this_process(process) && (protection == usize::MAX || executable(arg(protection))) {
            return if nt { refuse(ctx, 0, STATUS_DYNAMIC_CODE_BLOCKED, count) } else { refuse(ctx, ERROR_DYNAMIC_CODE_BLOCKED, 0, count) };
        }
    }
    if enforced & (ENFORCE_NO_REMOTE_IMAGES | ENFORCE_NO_LOW_LABEL_IMAGES) != 0 {
        let path = match name {
            "LoadLibraryA" | "LoadLibraryW" => Some(read_text(memory, arg(0), name.ends_with('W'))),
            // LOAD_LIBRARY_AS_DATAFILE(_EXCLUSIVE), AS_IMAGE_RESOURCE: no
            // code is loaded.
            "LoadLibraryExA" | "LoadLibraryExW" if arg(2) & 0x62 == 0 => Some(read_text(memory, arg(0), name.ends_with('W'))),
            "LdrLoadDll" => Some(read_unicode_string(memory, arg(2))),
            _ => None,
        };
        if let Some(path) = path {
            let refused = (enforced & ENFORCE_NO_REMOTE_IMAGES != 0 && remote_path(&path)) || (enforced & ENFORCE_NO_LOW_LABEL_IMAGES != 0 && low_label_path(&path));
            if refused {
                return if name == "LdrLoadDll" { refuse(ctx, 0, STATUS_ACCESS_DENIED, count) } else { denied(0) };
            }
        }
    }
    if enforced & ENFORCE_FONTS != 0 {
        match name {
            "AddFontResourceA" | "AddFontResourceW" | "AddFontResourceExA" | "AddFontResourceExW" => {
                let files = read_text(memory, arg(0), name.ends_with('W'));
                if !files.split('|').all(system_font) {
                    return denied(0);
                }
            }
            "AddFontMemResourceEx" => return denied(0),
            _ => {}
        }
    }
    None
}

#[cfg(test)]
mod high_tests;
