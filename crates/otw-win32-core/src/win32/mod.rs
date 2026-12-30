//! Win32 API layers.
//!
//! The genuine Win95 Notepad imports 127 functions from five DLLs. Every one
//! of them gets an implementation here: the ones that matter for startup and
//! the message loop have real behaviour, the rest return safe defaults. The
//! handles and window records live in [`SharedState`] so a host GUI backend can
//! observe what the guest asked for and render it.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

pub mod adapter;
pub mod also_exported;
mod api_set_hosts;
mod comctl32_versions;
pub mod dpi;
pub mod virtualized;
pub mod caret;
pub mod assoc;
#[cfg(test)]
mod assoc_run2400_tests;
#[cfg(test)]
mod helpers_high_tests;
pub mod userchoice;
pub mod assoc_defaults;
pub mod apc;
pub mod embed;
pub mod gpu;
pub mod devinfo;
pub mod devinfo_prop;
#[cfg(test)]
pub mod gui2261b_lines;
#[cfg(test)]
pub mod gui2366_lines;
pub mod cfgmgr;
pub mod devnode;
pub mod monitor;
#[cfg(test)]
mod devinfo_tests;
#[cfg(test)]
mod devinfo_open_tests;
pub use otw_shader::raster;
pub mod fontlink;
pub mod fonts;
pub mod fontvar;
pub mod explorer;
pub mod foreground;
pub mod seh32;
pub mod seh64;
pub mod function_tables;
pub mod env;
pub mod vmem;
pub mod nt;
mod ntdll_crt;
mod ntdll_more;
/// NTDLL's Zw names, its Nt functions' second ones (#2255).
mod zwnames;
pub mod ucrt;
pub mod theme;
pub mod access;
pub mod remote;
pub mod replacefile;
pub mod resenum;
pub mod resfind;
// Views in another process and the system DLLs as files (#2349).
pub mod xview;
pub mod xview_ex;
pub mod xview_unmap;
pub mod system_files;
pub mod system_programs;
pub mod proctools;
pub mod system_exports;
pub mod sysmsg;
// LoadLibraryEx as a data file (#2420).
pub mod datafile;
pub mod image_base;
pub mod ntfile;
pub mod ntnative;
pub mod delayload;
pub mod ntkey;
pub mod ntobject;
pub mod nttimer;
// NtQueryEvent and NtQueryDirectoryObject (#2210).
pub mod ntevent;
/// NtQueryMutant and NtQuerySemaphore (#2370).
pub mod ntmutant;
/// NtOpenProcessToken's and NtOpenThreadToken's answers (#2371).
pub mod tokopen;
/// The access of an opened event, mutex, semaphore or timer (#2332).
pub mod objaccess;
pub mod ntdirectory;
/// Object directories and links by their handles, NtOpenDirectoryObject
/// (#2334).
pub mod ntnames;
pub mod own_code;
pub mod callback_stacks;
pub mod keyed;
pub mod ktm;
pub mod rstrtmgr;
pub mod waits;
pub mod workers;
pub mod interleave;
pub mod io_routines;
pub mod dirwatch;
pub mod modern;
pub mod smallapi;
pub mod strret;
pub mod uxtheme;
pub mod native;
pub mod native_dlls;
pub mod x64;
mod high_trace;
#[cfg(test)]
mod slice_high_tests;
pub mod x86;
/// The parts of the subsystem a call asks by its DLL and name (#2888).
pub mod route;
pub mod clock;
pub mod collate;
pub mod netcfg;
pub mod netfs;
pub mod procparams;
pub mod pebfields;
pub mod comm;
pub mod notifyicon;
pub mod toasts;
pub mod jobs;
pub mod cfb;
// OTW's own programs: Notepad, Calculator (#2412).
pub mod apps;
pub mod clipboard;
pub mod dragdrop;
pub mod cmd;
pub mod com;
pub mod console;
pub mod controls;
pub mod filedlg;
// COMDLG32's Font dialog (#2466).
pub mod fontdlg;
pub mod fontdlg_build;
pub mod fontdlg_lists;
// COMDLG32's Find, Replace, Print and Page Setup dialogs (#2643).
pub mod finddlg;
pub mod pagesetup;
pub mod printdlg;
#[cfg(test)]
mod printdlg_testing;
pub mod printdlg_ui;
pub mod filedlg_kept;
pub mod filedlg_place;
pub mod fileop_names;
pub mod fileattr;
pub mod file_errors;
pub mod overlapped_error;
pub mod crt;
/// A 64-bit program's C heap calls, the short way (#2196).
pub mod crt_heap64;
#[cfg(test)]
mod crt_heap64_tests;
/// The heap's small blocks that a program's own code takes and gives back
/// (#3028).
pub mod crt_pool;
/// Its maths calls, the short way (#2860).
mod crt_math64;
#[cfg(test)]
mod crt_math64_tests;
/// `fgetc` of a disk file, the short way (#2981).
mod crt_getc;
#[cfg(test)]
mod crt_getc_tests;
pub mod cursor;
pub mod cxx;
mod dbghelp;
pub mod gdi;
pub mod gdipath;
pub mod gdipen;
pub mod emf;
pub mod emfdc;
pub mod wmf;
pub mod ttfont;
pub mod tthint;
pub mod ttscan;
pub mod gfx;
pub mod hash;
pub mod see_through;
pub mod dwmcaption;
pub mod gradient;
pub mod icon;
pub mod gif;
pub mod jpeg;
pub mod png;
pub mod kernel32;
pub mod kbdapi;
pub mod kbddll;
pub mod kbdlayout;
pub mod keystate;
pub mod inputhook;
pub mod hotkey;
pub mod tell;
pub mod llhook;
/// Raw input, the pointer API for a mouse, touch and gestures (#1612).
pub mod rawinput;
pub mod kobj;
/// Windows shell links (`.LNK`): MSI's shortcuts and the shell's.
pub mod lnk;
pub mod lpk;
pub mod lockless;
pub mod locks;
pub mod shares;
pub mod slow;
pub mod ipc;
pub mod menu;
pub mod misc;
pub mod pending_moves;
pub mod msvcrt;
pub mod msvcrt64;
pub mod modrefs;
pub mod unload;
pub mod dll_notices;
pub mod module;
pub mod sxs;
pub mod mscoree;
pub mod dlls;
pub mod ole;
pub mod once;
pub mod stubs;
pub mod no_handle;
pub mod handle_values;
pub mod sync;
pub mod sysaddr;
pub mod tid;
pub mod unicode;
pub mod version;
pub mod version_lang;
pub mod user;
pub mod wallpaper;
pub mod werfault;
pub mod nt6;
pub mod endsession;
pub mod power;
pub mod perfinfo;
#[cfg(test)]
mod perfinfo_tests;
pub mod discard;
#[cfg(test)]
mod discard_tests;
pub mod reset;
#[cfg(test)]
mod reset_tests;
pub mod commitcharge;
#[cfg(test)]
mod commitcharge_tests;
pub mod powernotify;
pub mod procs;
pub mod program_file;
pub mod prompt;
pub mod security;
pub mod profile;
pub mod registry;
pub mod rpcrt4;
mod rpcrt4_uuid;
pub mod regsvr32;
pub mod openwith;
pub mod services;
pub mod sandbox;
pub mod empty_path;
pub mod shell;
pub mod shellpath;
pub mod shellfolder;
pub mod shfileinfo;
pub mod spawn;
pub mod mapped_file;
#[cfg(all(test, feature = "std"))]
mod file_model_tests;
pub mod uia_ids;
pub mod xp;
pub mod xp_user;
pub mod xmsg;
pub mod published;
pub mod zorder;
mod launcher;
mod heap;
mod guistate;
mod shared;
mod context;
mod processors;
pub mod processor;

use std::{
    cell::RefCell,
    collections::{HashMap, VecDeque},
    rc::Rc,
};

use crate::{
    kernel::{
        image::Image,
        pe::{ImportName, PeImage},
        syscall::{ImportPolicy, SystemCalls},
    },
};

pub use crate::kernel::memory::{
    read_cstr, read_cstr_at, write_cstr, write_cstr_at, ApiOutcome, GuestMemory, GuestMemoryAt, Registers, Resume,
    ThreadRun, HEAP_BASE, HEAP_SIZE,
};
pub use self::{launcher::*, heap::*, guistate::*, shared::*, context::*, processors::*};
pub use self::processor::{arm_machine, set_arm_machine, set_x64_machine, ArmMachine};

pub use notifyicon::TrayIcon;

/// The size of a pointer in the process: 8 in a 64-bit one.
pub fn ptr_size(ctx: &ApiContext) -> u32 {
    if ctx.shared.borrow().x64 { 8 } else { 4 }
}

/// Point the COM interface pointer at `slot` at a new vtable of the
/// subsystem's `names` methods: pointer-sized slot and entries (8 bytes in
/// a 64-bit process).
pub fn set_vtable(ctx: &ApiContext, memory: &mut dyn GuestMemory, slot: u32, names: &[&str]) {
    let size = memory.ptr_size();
    let table = ctx.shared.borrow_mut().heap.alloc(size * names.len() as u32).unwrap_or(0);
    for (index, name) in names.iter().enumerate() {
        let _ = memory.write_ptr(table + size * index as u32, u64::from(ctx.builtin_proc(name)));
    }
    let _ = memory.write_ptr(slot, u64::from(table));
}

/// Imports Win32 implements itself even when a genuine DLL is mapped.
pub struct Win32Imports;

impl ImportPolicy for Win32Imports {
    fn prefers_subsystem(&self, dll: &str, name: &ImportName) -> bool {
        prefer_rust_handler(dll, name)
    }

    fn data_import(&self, dll: &str, name: &ImportName) -> Option<crate::kernel::syscall::DataImport> {
        msvcrt::is_msvcrt(dll).then(|| msvcrt::data_import(name.as_str()?)).flatten()
    }

    /// The command line's narrow form: the ANSI code page's, a best fit or
    /// '?' for what it lacks, as GetCommandLineA gives it on Windows (#726,
    /// #707).
    fn narrow(&self, text: &str) -> Vec<u8> {
        unicode::string_to_cp(text)
    }
}

/// The process's command line whole (UTF-16 on Windows, GetCommandLineW's):
/// as it was started with, or, without one (code run without an image),
/// the code page's form at `command_line_va` (#726).
pub fn command_line_text(ctx: &ApiContext, memory: &mut dyn GuestMemory) -> String {
    let whole = ctx.shared.borrow().command_line.clone();
    if !whole.is_empty() || ctx.command_line_va == 0 {
        return whole;
    }
    unicode::ansi_to_string(&read_cstr(memory, ctx.command_line_va))
}

/// [`command_line_text`] in UTF-16.
pub fn command_line_wide(ctx: &ApiContext, memory: &mut dyn GuestMemory) -> Vec<u16> {
    command_line_text(ctx, memory).encode_utf16().collect()
}

/// Rust-backed window procedures that get guest-callable thunk addresses.
pub const BUILTIN_PROCS: &[&str] = &[
    "DefWindowProcA",
    "OTW_ConsoleProc",
    // OTW's own programs' windows (`apps`, #2412).
    "OTW_AppProc",
    "DefDlgProcA",
    "OTW_ButtonProc",
    "OTW_EditProc",
    "OTW_RichEditProc",
    "OTW_StaticProc",
    "OTW_ListBoxProc",
    "OTW_ComboBoxProc",
    "OTW_ScrollBarProc",
    "OTW_MDIClientProc",
    "OTW_MenuProc",
    "OTW_ColorPanelProc",
    "OTW_PropSheetProc",
    "OTW_TabProc",
    "OTW_ListViewProc",
    "OTW_ComboBoxExProc",
    "OTW_ProgressProc",
    "OTW_TreeViewProc",
    "OTW_TooltipProc",
    "OTW_RebarProc",
    "OTW_SubclassProc",
    "OTW_ToolbarProc",
    "OTW_StatusProc",
    // COMCTL32's header control (#534) and a list view's label edit (#532).
    "OTW_HeaderProc",
    "OTW_LabelEditProc",
    // The date and time picker and its month calendar (#626).
    "OTW_DateTimeProc",
    "OTW_MonthCalProc",
    // The up-down control and its buddy's subclass (#635).
    "OTW_UpDownProc",
    "OTW_UpDownBuddyProc",
    // The trackbar (#916).
    "OTW_TrackbarProc",
    // The SysLink control (#960).
    "OTW_SysLinkProc",
    // A tooltip's subclass of its tools' windows (TTF_SUBCLASS, #729).
    "OTW_TooltipSubclassProc",
    // OLE's clipboard window (#669).
    "OTW_OleClipboardProc",
    // COMCTL32's task dialog (#887).
    "OTW_TaskDialogProc",
];

/// Rust-backed COM methods (stdcall, `this` first) exposed through vtables.
pub const BUILTIN_COM: &[&str] = &[
    "IMalloc_QueryInterface",
    "IMalloc_AddRef",
    "IMalloc_Release",
    "IMalloc_Alloc",
    "IMalloc_Realloc",
    "IMalloc_Free",
    "IMalloc_GetSize",
    "IMalloc_DidAlloc",
    "IMalloc_HeapMinimize",
    // (The monikers' methods: `nt6::moniker::METHODS`.)
    // IRunningObjectTable.
    "Rot_QueryInterface",
    "Rot_AddRef",
    "Rot_Release",
    "Rot_Register",
    "Rot_Revoke",
    "Rot_IsRunning",
    "Rot_GetObject",
    "Rot_NoteChangeTime",
    "Rot_GetTimeOfLastChange",
    "Rot_EnumRunning",
    // IDataObject over the clipboard.
    "DataObj_QueryInterface",
    "DataObj_AddRef",
    "DataObj_Release",
    "DataObj_GetData",
    "DataObj_GetDataHere",
    "DataObj_QueryGetData",
    "DataObj_GetCanonicalFormatEtc",
    "DataObj_SetData",
    "DataObj_EnumFormatEtc",
    "DataObj_DAdvise",
    "DataObj_DUnadvise",
    "DataObj_EnumDAdvise",
    // IEnumFORMATETC.
    "EnumFmt_QueryInterface",
    "EnumFmt_AddRef",
    "EnumFmt_Release",
    "EnumFmt_Next",
    "EnumFmt_Skip",
    "EnumFmt_Reset",
    "EnumFmt_Clone",
    // IOleAdviseHolder (CreateOleAdviseHolder).
    "OleAdv_QueryInterface",
    "OleAdv_AddRef",
    "OleAdv_Release",
    "OleAdv_Advise",
    "OleAdv_Unadvise",
    "OleAdv_EnumAdvise",
    "OleAdv_SendOnRename",
    "OleAdv_SendOnSave",
    "OleAdv_SendOnClose",
    // IDataAdviseHolder (CreateDataAdviseHolder).
    "DataAdv_QueryInterface",
    "DataAdv_AddRef",
    "DataAdv_Release",
    "DataAdv_Advise",
    "DataAdv_Unadvise",
    "DataAdv_EnumAdvise",
    "DataAdv_SendOnDataChange",
];

/// Number of stack arguments an API reads. For `wsprintfA` this is a fixed
/// upper bound; the handler pops zero words because it is cdecl.
/// A DLL's name in lower case, on the stack up to `AsciiLower::INLINE`
/// bytes (the heap past that). The dispatch of every system call looks a
/// DLL's name up several times, and a `to_ascii_lowercase` each time was
/// a heap allocation, one call of the kernel heap's lock, per lookup
/// (#390).
pub struct AsciiLower {
    inline: [u8; AsciiLower::INLINE],
    len: usize,
    heap: Option<String>,
}

impl AsciiLower {
    pub const INLINE: usize = 64;

    pub fn new(text: &str) -> Self {
        let mut lower = AsciiLower { inline: [0; Self::INLINE], len: text.len(), heap: None };
        if text.len() <= Self::INLINE {
            for (to, from) in lower.inline.iter_mut().zip(text.bytes()) {
                *to = from.to_ascii_lowercase();
            }
        } else {
            lower.heap = Some(text.to_ascii_lowercase());
        }
        lower
    }

    pub fn as_str(&self) -> &str {
        match &self.heap {
            Some(text) => text,
            // ASCII letters lowered in valid UTF-8 stay valid UTF-8.
            None => core::str::from_utf8(&self.inline[..self.len]).unwrap_or(""),
        }
    }
}

impl core::ops::Deref for AsciiLower {
    type Target = str;

    fn deref(&self) -> &str {
        self.as_str()
    }
}

pub fn is_ucrt(dll: &str) -> bool {
    dll.eq_ignore_ascii_case("ucrtbase.dll") || dll.eq_ignore_ascii_case("ucrtbase")
}

/// The DLL behind a Windows 7+ API set name (`api-ms-win-core-*`,
/// `ext-ms-win-*`): the DLL Windows hosts it in where OTW serves that DLL
/// (measured, `api_set_hosts::MEASURED`: uxtheme, comctl32, gdiplus,
/// shlwapi, shcore, ...); else by its prefix, KERNEL32 for the core,
/// ADVAPI32 for security and the registry, the universal C runtime for
/// `api-ms-win-crt-*`. (The sets Windows hosts in KERNELBASE and ntdll
/// keep the DLLs OTW has their functions in: the registry's ADVAPI32,
/// #2138.)
pub fn api_set_host(dll: &str) -> Option<&'static str> {
    let lower = AsciiLower::new(dll);
    // DLLs of later Windows whose functions Windows 95 kept elsewhere.
    match lower.as_str() {
        "combase.dll" | "combase" => return Some("OLE32.dll"),
        "kernelbase.dll" | "kernelbase" => return Some("KERNEL32.dll"),
        // SHGetFolderPathA and W of SHFOLDER.dll, the DLL programs for
        // Windows before 2000 shipped, are SHELL32's: Inno Setup loads it
        // from System32 at start and stops when it is not there (#1850).
        "shfolder.dll" | "shfolder" => return Some("SHELL32.dll"),
        "ucrtbase.dll" | "ucrtbase" | "msvcp_win.dll" => return Some("ucrtbase.dll"),
        _ => {}
    }
    if !(lower.starts_with("api-ms-") || lower.starts_with("ext-ms-")) {
        return None;
    }
    // The DLL Windows hosts the set in, where OTW serves that DLL and its
    // rules below would not give it (#2138).
    if let Some(host) = measured_api_set_host(&lower) {
        return Some(host);
    }
    if !(lower.starts_with("api-ms-win-") || lower.starts_with("ext-ms-win-")) {
        return None;
    }
    let set = &lower[11..];
    if let Some(rest) = set.strip_prefix("downlevel-") {
        let dll = rest.split('-').next().unwrap_or("");
        return Some(match dll {
            "shell32" => "SHELL32.dll",
            "shlwapi" => "SHLWAPI.dll",
            "advapi32" => "ADVAPI32.dll",
            "user32" => "USER32.dll",
            "ole32" => "OLE32.dll",
            "version" => "VERSION.dll",
            _ => "KERNEL32.dll",
        });
    }
    Some(if set.starts_with("crt-") {
        "ucrtbase.dll"
    } else if set.starts_with("security-")
        || set.starts_with("eventing-")
        || set.starts_with("service-")
        || set.starts_with("core-registry-")
    {
        "ADVAPI32.dll"
    } else if set.starts_with("core-version-") {
        "VERSION.dll"
    } else if set.starts_with("core-com-") {
        "OLE32.dll"
    } else if set.starts_with("shcore-") || set.starts_with("shell-") {
        "SHELL32.dll"
    } else if set.starts_with("ntuser-") || set.starts_with("rtcore-ntuser") {
        "USER32.dll"
    } else if set.starts_with("gdi-") {
        "GDI32.dll"
    } else {
        "KERNEL32.dll"
    })
}

/// The measured host of the API set `lower` (in lower case, with or
/// without `.dll`) in [`api_set_hosts::MEASURED`]: matched as Windows
/// matches a set, its last version number left out (`-l1-1-0` is the
/// `-l1-1-3` the map has, `-l1-2-0` another set).
fn measured_api_set_host(lower: &str) -> Option<&'static str> {
    let stem = lower.strip_suffix(".dll").unwrap_or(lower);
    let key = stem.rsplit_once('-')?.0;
    let table = api_set_hosts::MEASURED;
    table.binary_search_by(|(set, _)| (*set).cmp(key)).ok().map(|at| table[at].1)
}

/// Functions of the NT layer (`nt`, written for 64-bit programs) that
/// 32-bit programs call too: their arguments are all one slot wide.
/// (Answered before the 32-bit handlers; whatever else `nt`, `nt6` and
/// `ipc` have, and no 32-bit handler does, comes through `x86` last.)
const NT_FOR_32_BIT: &[&str] = &[
    // Waitable timers (with completion routines, `apc`).
    "CreateWaitableTimerW", "CreateWaitableTimerA", "SetWaitableTimer", "CancelWaitableTimer",
    "OpenWaitableTimerW", "OpenWaitableTimerA",
    // .NET's thread pool asks it of its workers.
    "GetThreadIOPendingFlag",
    "GetFileInformationByHandle", "GetFileInformationByHandleEx", "CreateHardLinkW", "CreateHardLinkA", "CreateSymbolicLinkW", "CreateSymbolicLinkA", "GlobalMemoryStatusEx", "IsWow64Process", "HeapSetInformation",
    "CommandLineToArgvW", "InterlockedFlushSList", "InitializeAcl", "SetSecurityDescriptorOwner",
    "SetSecurityDescriptorGroup", "LCIDToLocaleName", "LocaleNameToLCID",
    "SHGetPropertyStoreFromParsingName", "SHStrDupW", "SHStrDupA",
    // Another process's memory (`remote`; misc's Win95-era answer, "no
    // other process", failed it with ERROR_NO_MORE_FILES): 32-bit
    // Firefox's broker reads its child's PEB and headers (#194).
    "ReadProcessMemory",
    // Their DBG_PRINTEXCEPTION_C for the vectored handlers (#263).
    "OutputDebugStringA", "OutputDebugStringW",
];

/// NT 6 functions (`nt6`) for 32-bit programs too.
const NT6_FOR_32_BIT: &[&str] = &[
    "GetVolumePathNameW", "CoInitializeSecurity", "IsValidLocaleName",
    // A volume's GUID name and the working set's limits (#1906).
    "GetVolumeNameForVolumeMountPointW", "GetVolumeNameForVolumeMountPointA",
    // The volumes listed (#2163).
    "FindFirstVolumeW", "FindFirstVolumeA", "FindNextVolumeW", "FindNextVolumeA", "FindVolumeClose",
    "GetVolumePathNamesForVolumeNameW", "GetVolumePathNamesForVolumeNameA",
    "SetProcessWorkingSetSizeEx", "GetProcessWorkingSetSizeEx", "GetProcessWorkingSetSize",
    // URLMON's feature controls (the WebBrowser control's host sets them).
    "CoInternetSetFeatureEnabled", "CoInternetIsFeatureEnabled",
    // Windows 8 and 10 functions programs look up at start (#108, #116):
    // packaged apps, API sets, DEP (SetProcessDEPPolicy is for 32-bit
    // processes only), CET, the interrupt clock, memory, the stack,
    // process information; pointer input, window arrangement, input
    // scopes, the graphics kernel's statistics, the MTA's usage; dumps.
    // Where threads start (its x86 code, `native`, #133) and WinRT
    // activation (`winrt`'s objects in the process's pointer size).
    "BaseThreadInitThunk", "DllGetActivationFactory",
    "GetCurrentPackageId", "GetCurrentPackageFamilyName", "GetCurrentPackagePath", "GetCurrentPackageInfo",
    "ApiSetQueryApiSetPresence", "ApiSetQueryApiSetPresenceEx", "IsApiSetImplemented",
    "SetProcessDEPPolicy", "GetProcessDEPPolicy", "GetSystemDEPPolicy", "IsUserCetAvailableInEnvironment",
    "QueryInterruptTime", "QueryInterruptTimePrecise", "PrefetchVirtualMemory", "VirtualAlloc2",
    "GetCurrentThreadStackLimits", "SetProcessInformation", "GetProcessInformation",
    "IsWindowArranged",
    "SetInputScope", "SetInputScopes", "D3DKMTQueryStatistics", "CoIncrementMTAUsage", "CoDecrementMTAUsage",
    "MiniDumpWriteDump",
];

/// Shared memory between processes (`ipc`: named sections in the paging
/// file) for 32-bit programs too: 7-Zip's File Manager hands 7zG.exe the
/// files to compress that way. `ipc` answers for its own sections and
/// handles; the rest goes on as before.
/// (The A forms too: a 32-bit CreateFileMappingA made a section of its
/// process's own that no name reached, OpenFileMappingA found none, and
/// CreateFileA of a pipe's name no pipe, #1506.)
const IPC_FOR_32_BIT: &[&str] = &[
    "CreateFileMappingW", "CreateFileMappingA", "OpenFileMappingW", "OpenFileMappingA", "MapViewOfFile", "MapViewOfFileEx", "UnmapViewOfFile",
    "CloseHandle", "DuplicateHandle", "OpenProcess", "GetProcessId", "CreateFileW", "CreateFileA",
];

/// Anonymous pipes, process handles and handles other processes passed
/// on, for 32-bit programs too (a program reading the output of one it
/// started, through a pipe that program has as its standard output).
const PIPES_FOR_32_BIT: &[&str] = &[
    "CreatePipe", "PeekNamedPipe", "GetHandleInformation", "SetHandleInformation", "TerminateProcess",
    // Named pipes (WiX's Burn talks to its elevated copy through them).
    "CreateNamedPipeW", "CreateNamedPipeA", "ConnectNamedPipe", "DisconnectNamedPipe", "SetNamedPipeHandleState",
    "WaitNamedPipeW", "WaitNamedPipeA", "GetNamedPipeInfo", "GetProcessId",
    // Message pipes (#1518).
    "GetNamedPipeHandleStateW", "GetNamedPipeHandleStateA", "CallNamedPipeW", "CallNamedPipeA",
    // A pipe's or a file's (#1238).
    "SetFileCompletionNotificationModes",
    // The processes of a pipe's ends; the mailslots (#1853).
    "GetNamedPipeClientProcessId", "GetNamedPipeServerProcessId", "GetNamedPipeClientSessionId", "GetNamedPipeServerSessionId",
    "CreateMailslotW", "CreateMailslotA", "GetMailslotInfo", "SetMailslotInfo",
];
/// The same that take a handle first: `ipc` answers only for its own
/// (numbered from `kobj::FIRST_HANDLE`), the rest goes on as before.
/// (CancelIo of a 32-bit program's pipe end was another module's TRUE
/// that cancelled nothing, #1246.)
const HANDLES_FOR_32_BIT: &[&str] = &[
    "ReadFile", "WriteFile", "GetFileType", "CancelIo", "CancelIoEx", "TransactNamedPipe", "FlushFileBuffers",
    // A pipe end as a file (#1869).
    "GetFileInformationByHandleEx", "GetFileInformationByHandle",
    // A volume or the disk (#1990).
    "DeviceIoControl", "GetFileSize", "GetFileSizeEx", "GetVolumeInformationByHandleW", "GetFinalPathNameByHandleW",
];

/// Whether a 32-bit program's call goes to `ipc` (see `PIPES_FOR_32_BIT`).
fn ipc_for_32_bit(name: &str, args: &[u32]) -> bool {
    PIPES_FOR_32_BIT.contains(&name) || (HANDLES_FOR_32_BIT.contains(&name) && args.first().is_some_and(|&h| h >= kobj::FIRST_HANDLE && h < kobj::END_HANDLE))
}

/// A 32-bit import's stack slots: its own 32-bit handlers', else the
/// functions written for the 64-bit path (`x86`, #166).
pub fn arg_count(dll: &str, name: &ImportName) -> Option<usize> {
    // OLEAUT32's functions OTW has by name, imported by ordinal (#681).
    let name = ole::import_of_width(dll, name, true);
    // A DLL's COM entry points and the class objects (#2488).
    if let Some(count) = name.as_str().and_then(|text| nt6::classobj::arg_count(dll, text, true)) {
        return count;
    }
    own_arg_count(dll, name).or_else(|| name.as_str().and_then(|text| x86::arg_count(dll, text)))
}

/// [`arg_count`] of the 32-bit handlers alone.
fn own_arg_count(dll: &str, name: &ImportName) -> Option<usize> {
    // The leaves whose 32-bit calls run their 64-bit code (OpenGL,
    // Direct3D 11, DirectWrite).
    if let Some(count) = dlls::registry::wide32_arg_count(dll, name) {
        return count;
    }
    if let Some(count) = name.as_str().and_then(sandbox::arg_count) {
        return Some(count);
    }
    // FindResource and the EnumResource calls (#2450).
    if let Some(count) = name.as_str().and_then(resenum::arg_count) {
        return Some(count);
    }
    if let Some(count) = name.as_str().and_then(console::arg_count) {
        return Some(count);
    }
    if let Some(count) = name.as_str().and_then(procs::api::arg_count) {
        return Some(count);
    }
    if msvcrt::is_msvcrt(dll) {
        return msvcrt::arg_count(name.as_str()?);
    }
    // The C runtime functions NTDLL exports (#2255).
    if let Some(text) = name.as_str().filter(|text| ntdll_crt::serves32(dll, text)) {
        return ntdll_crt::arg_count32(text);
    }
    // MSCOREE's `_CorExeMain`, which a 32-bit .NET program's entry stub
    // jumps to (#444).
    if mscoree::is_mscoree(dll) {
        return mscoree::arg_count(name);
    }
    if let Some(text) = name.as_str().filter(|text| NT_FOR_32_BIT.contains(text)) {
        return nt::arg_count(text);
    }
    // The leaves after the NT functions (the Task Scheduler, the Windows
    // Runtime).
    if let Some(count) = dlls::registry::late32_arg_count(dll, name) {
        return count;
    }
    if let Some(text) = name.as_str().filter(|text| NT6_FOR_32_BIT.contains(text) || dlls::registry::nt6_for_32_bit(text)) {
        return nt6::arg_count(text);
    }
    if let Some(text) = name.as_str().filter(|&text| text == "OpenFileMappingW" || text == "OpenFileMappingA" || PIPES_FOR_32_BIT.contains(&text)) {
        return ipc::arg_count(text);
    }
    let dll = api_set_host(dll).unwrap_or(dll);
    if is_ucrt(dll) {
        return ucrt::x86::arg_count(name.as_str()?);
    }
    if let Some(count) = name.as_str().and_then(clock::api::arg_count) {
        return Some(count);
    }
    if let ImportName::Ordinal(ordinal) = name {
        // The leaves' DLLs' ordinals (WinSock's, COMCTL32's, CABINET's,
        // MSI's): each keyed by its own DLL's name.
        if let Some(count) = dlls::registry::ordinal_arg_count(dll, *ordinal) {
            return count;
        }
        if let Some(named) = modern::comctl32_ordinal(*ordinal).filter(|_| dll.eq_ignore_ascii_case("comctl32.dll")) {
            return modern::arg_count(named);
        }
        if let Some(named) = modern::shlwapi_ordinal(*ordinal).filter(|_| dll.eq_ignore_ascii_case("shlwapi.dll")) {
            return modern::arg_count(named);
        }
        if let Some(named) = smallapi::ordinal_name(dll, *ordinal) {
            return smallapi::arg_count(named);
        }
        if let Some(named) = uxtheme::ordinal_name(dll, *ordinal) {
            return uxtheme::ordinal_arg_count(named);
        }
        if let Some(named) = shell::ordinal_name(dll, *ordinal) {
            return shell::arg_count(named);
        }
        if dll.eq_ignore_ascii_case("shell32.dll") && *ordinal == 680 {
            return Some(0);
        }
        // Windows 95 KERNEL32 ordinal 18 is the private, ordinal-only
        // GetProcessDword(process, index) export.
        if dll.eq_ignore_ascii_case("kernel32.dll") && *ordinal == 18 {
            return Some(2);
        }
        // Ordinal 17: CommonUnimpStub, register-based; its machine code
        // (`native::x86_native`) calls on with one argument, the stub's code.
        if dll.eq_ignore_ascii_case("kernel32.dll") && *ordinal == 17 {
            return Some(1);
        }
        // Ordinals 1-9: VxDCall0..VxDCall8 (service and 0-8 arguments).
        if dll.eq_ignore_ascii_case("kernel32.dll") && (1..=9).contains(ordinal) {
            return Some(*ordinal as usize);
        }
        if let Some(count) = crate::win32::ole::arg_count(dll, name) {
            return Some(count);
        }
        return mfc::arg_count(dll, *ordinal);
    }
    if let Some(count) = crate::win32::ole::arg_count(dll, name) {
        return Some(count);
    }
    let name = match name {
        ImportName::ByName(name) => name.as_str(),
        ImportName::Ordinal(_) => unreachable!(),
    };
    if let Some(count) = power::arg_count(name) {
        return Some(count);
    }
    if let Some(count) = sync::arg_count(name) {
        return Some(count);
    }
    if let Some(count) = security::api::arg_count(name) {
        return Some(count);
    }
    // The MSYS2 runtime looks LsaOpenPolicy up in a 32-bit process (#1894).
    if let Some(count) = security::lsa::arg_count(name) {
        return Some(count);
    }
    // NETAPI32's, which its autoloader looks up the same way (#1988).
    if let Some(count) = security::netapi::arg_count(name) {
        return Some(count);
    }
    // AUTHZ's, which its autoloader looks up too (#2210).
    if let Some(count) = security::api::authz::arg_count(name) {
        return Some(count);
    }
    if let Some(count) = services::api::arg_count(name) {
        return Some(count);
    }
    if let Some(count) = dlls::registry::apps_arg_count(name) {
        return Some(count);
    }
    if let Some(count) = netcfg::doh::netsh::arg_count(name) {
        return Some(count);
    }
    if let Some(count) = system_programs::arg_count(name) {
        return Some(count);
    }
    if let Some(count) = proctools::api::arg_count(name) {
        return Some(count);
    }
    if let Some(count) = dlls::registry::arg_count32(dll, name) {
        return count;
    }
    if dll.eq_ignore_ascii_case("advapi32.dll") {
        if let Some(count) = registry::arg_count(name) {
            return Some(count);
        }
    }
    if dll.eq_ignore_ascii_case("rpcrt4.dll") {
        return rpcrt4::arg_count(name);
    }
    if dll.eq_ignore_ascii_case(jobs::DLL) {
        return jobs::arg_count(name);
    }
    if dll.eq_ignore_ascii_case(ktm::DLL) {
        return ktm::arg_count(name);
    }
    if dll.eq_ignore_ascii_case(rstrtmgr::DLL) {
        return rstrtmgr::arg_count(name);
    }
    // The keyboard layout DLLs (#2164).
    if kbddll::is_layout_dll(dll) {
        return kbddll::arg_count(dll, name);
    }
    if dll.eq_ignore_ascii_case("version.dll") || version::kernel32_own(dll, name) {
        if let Some(count) = version::arg_count(name) {
            return Some(count);
        }
    }
    if dll.eq_ignore_ascii_case("shell32.dll") {
        if let Some(count) = shell::arg_count(name) {
            return Some(count);
        }
    }
    if dll.eq_ignore_ascii_case("gdi32.dll") {
        if let Some(count) = ttfont::arg_count(name).or_else(|| gdipath::arg_count(name)) {
            return Some(count);
        }
    }
    // The leaves' functions by name from any DLL (the common controls').
    if let Some(count) = dlls::registry::named32_arg_count(dll, name)
        .flatten()
        .or_else(|| kbdapi::arg_count(name))
        .or_else(|| xp_user::arg_count(name))
        .or_else(|| profile::arg_count(name))
        .or_else(|| unicode::arg_count(dll, name))
        .or_else(|| seh32::arg_count(name))
        .or_else(|| xp::arg_count(name))
        .or_else(|| comm::arg_count(name))
        .or_else(|| misc::arg_count(name))
        .or_else(|| uxtheme::arg_count(name))
        .or_else(|| modern::arg_count(name))
        .or_else(|| smallapi::arg_count(name))
    {
        return Some(count);
    }
    // The leaves' DLLs served last (WinSock's).
    if let Some(count) = dlls::registry::fallback32_arg_count(dll, name) {
        count
    } else if dll.eq_ignore_ascii_case("msvcrt20.dll") {
        msvcrt20::arg_count(name)
    } else if dll.eq_ignore_ascii_case("kernel32.dll") {
        kernel32_base::arg_count(name)
    } else if dll.eq_ignore_ascii_case("user32.dll") {
        crate::win32::user::arg_count(name)
    } else if dll.eq_ignore_ascii_case("gdi32.dll") {
        // (Metafiles' functions are their modules' own.)
        crate::win32::gdi::arg_count(name).or_else(|| wmf::arg_count(name)).or_else(|| emfdc::arg_count(name))
    } else if dll.eq_ignore_ascii_case("shell32.dll") {
        shell32::arg_count(name)
    } else if dll.eq_ignore_ascii_case("shlwapi.dll") {
        shlwapi::arg_count(name)
    } else if dll.eq_ignore_ascii_case("comdlg32.dll") {
        dlls::registry::comdlg_arg_count(name)
    } else {
        None
    }
}

/// Whether an API has an implementation, without calling it.
pub fn has_implementation(dll: &str, name: &ImportName) -> bool {
    // (A function Windows exports from `dll` too is its owner's, #2486.)
    let dll = name.as_str().and_then(|text| also_exported::owner(dll, text)).unwrap_or(dll);
    let name = zwnames::nt_import(name).unwrap_or(name);
    arg_count(dll, name).is_some()
        || name.as_str().is_some_and(|text| {
            nt::arg_count(text).is_some()
                || nt6::arg_count(text).is_some()
                || ipc::arg_count(text).is_some()
                || seh64::arg_count(text).is_some()
                || x64::x64_only(text).is_some()
                // 64-bit functions served under their 32-bit names
                // (SetWindowLongPtrW by SetWindowLongW, #768).
                || x64::aliased(text).is_some_and(|served| has_implementation(dll, &ImportName::named(served)))
                || (mscoree::is_mscoree(dll) && mscoree::arg_count(name).is_some())
                || (msvcrt::is_msvcrt(dll) && (msvcrt64::arg_count(text).is_some() || msvcrt::data_import(text).is_some()))
                || ntdll_crt::serves64(dll, text)
                || (is_ucrt(dll) && ucrt::arg_count64(text).is_some())
        })
}

pub use crate::kernel::stub_missing;

/// DLLs that must keep Rust handlers even when a genuine copy is next to the
/// guest. Genuine Winsock files are useful as artifacts, but mapping them would
/// bypass the host-backed Rust socket layer. The same applies to the CRT: real
/// MSVCRT20 code is not ready to run in the guest yet.
pub fn is_rust_backed_dll(name: &str) -> bool {
    name.eq_ignore_ascii_case("wsock32.dll")
        || name.eq_ignore_ascii_case("winsock.dll")
        || name.eq_ignore_ascii_case("msvcrt20.dll")
}

/// APIs whose genuine Win95 implementations jump through KERNEL32's 16-bit
/// thunk generator. That path requires the real 16-bit kernel and VxD services,
/// so these APIs stay Rust-backed even when genuine KERNEL32 is mapped.
pub fn prefer_rust_handler(dll: &str, name: &ImportName) -> bool {
    if dll.eq_ignore_ascii_case("kernel32.dll") && matches!(name, ImportName::Ordinal(18)) {
        return true;
    }
    let ImportName::ByName(name) = name else {
        return false;
    };
    // Genuine ADVAPI32 registry code calls private KERNEL32 VxD services that
    // need the real Windows 95 kernel. Keep registry imports Rust-backed.
    if dll.eq_ignore_ascii_case("advapi32.dll") {
        return name.as_str().starts_with("Reg");
    }
    // Genuine USER32's resource loader enters KERNEL32's private module
    // database and 16-bit thunk generator before reaching the string table.
    // The Rust handler reads the same string blocks from the genuine module's
    // mapped image, avoiding that unsupported private path.
    if dll.eq_ignore_ascii_case("user32.dll") {
        // USER32's Win95 implementation repeatedly enters KERNEL32's private
        // module database and 16-bit thunk generator. The VM models windows,
        // classes, DCs and resources in Rust, so every implemented USER32
        // import stays Rust-backed rather than running that private path with
        // synthetic state.
        return crate::win32::user::arg_count(name).is_some();
    }
    // Genuine GDI32 validates HDCs against its private handle table. The Rust
    // GetDC handler issues synthetic handles, so GDI queries must stay Rust too.
    if dll.eq_ignore_ascii_case("gdi32.dll") {
        // The Rust handlers issue synthetic HDC/HBITMAP/HFONT/HRGN handles.
        // Genuine Win95 GDI32 validates every handle against its private table,
        // so running genuine GDI code with synthetic handles is unsafe. Keep
        // every implemented GDI import Rust-backed.
        return crate::win32::gdi::arg_count(name).is_some();
    }
    if !dll.eq_ignore_ascii_case("kernel32.dll") {
        return false;
    }
    matches!(
        name.as_str(),
        "SetErrorMode"
            | "GetVersion"
            | "LocalAlloc"
            | "LocalFree"
            | "LocalLock"
            | "LocalUnlock"
            | "LocalReAlloc"
            | "GlobalAlloc"
            | "GlobalFree"
            | "GlobalLock"
            | "GlobalUnlock"
            // Genuine KERNEL32's DBCS-aware lstrlen wrappers enter the private
            // module-database/VxD path before doing the actual length walk.
            // The Rust handlers are observationally equivalent for 8/16-bit
            // strings used by IE4's import thunks.
            | "lstrlenA"
            | "lstrlenW"
            // Process termination must be observed by the VM, not performed
            // by genuine KERNEL32's private VMM teardown path.
            | "ExitProcess"
            | "ExitThread"
            // Genuine KERNEL32's loader expects a real Win95 module database.
            // Rust resolution over the mapped genuine modules is faithful here:
            // it returns addresses of genuine exports, not substitute code.
            | "LoadLibraryA"
            | "GetProcAddress"
            // Skipping loader-private DllMains leaves guest critical sections
            // uninitialised; genuine EnterCriticalSection raises an exception
            // that requires the real 16-bit VMM. Rust no-ops are equivalent in
            // the VM's single-threaded execution.
            | "EnterCriticalSection"
            | "LeaveCriticalSection"
            | "InitializeCriticalSection"
            | "DeleteCriticalSection"
            // Win95's directory and profile APIs validate their buffers and
            // tail-jump into the same private 16-bit thunk generator. The Rust
            // handlers return the synthetic Win95 paths and profile defaults.
            | "GetWindowsDirectoryA"
            | "GetSystemDirectoryA"
            | "GetDriveTypeA"
            | "GetVolumeInformationA"
            | "GetFileAttributesA"
            | "GetProfileStringA"
            | "GetProfileIntA"
            | "GetPrivateProfileStringA"
            | "GetPrivateProfileIntA"
            | "GetPrivateProfileStructA"
            | "WritePrivateProfileStringA"
            | "WritePrivateProfileStructA"
            | "WriteProfileStringA"
    )
}

/// Fault injection for testing error paths: `OTW_FAIL_API=Name=value` makes
/// every call to `Name` return `value` (decimal or `0x` hex) without running
/// it. The environment is read once, at the first call: reading it on every
/// call showed up in profiles (#173), so set it before the program starts.
mod fail_api {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;

    use super::ImportName;

    /// The API to fail and the value it returns.
    pub type Spec = (String, u32);

    /// `Name=value`, or `None` when it is not one.
    pub fn parse(spec: &str) -> Option<Spec> {
        let (target, value) = spec.split_once('=')?;
        let value = match value.strip_prefix("0x") {
            Some(hex) => u32::from_str_radix(hex, 16).ok()?,
            None => value.parse().ok()?,
        };
        Some((target.to_string(), value))
    }

    /// `OTW_FAIL_API`, parsed at the first call and kept.
    pub fn from_env() -> Option<&'static Spec> {
        static SPEC: std::sync::OnceLock<Option<Spec>> = std::sync::OnceLock::new();
        SPEC.get_or_init(|| std::env::var("OTW_FAIL_API").ok().and_then(|spec| parse(&spec))).as_ref()
    }

    /// The value a call to `name` returns instead of running, if any.
    pub fn injected(spec: Option<&Spec>, name: &ImportName) -> Option<u32> {
        match (spec, name) {
            (Some((target, value)), ImportName::ByName(import)) if target == import => Some(*value),
            _ => None,
        }
    }
}

/// Dispatch one import call using a no-op memory view.
pub fn dispatch(ctx: &ApiContext, dll: &str, name: &ImportName, args: &[u32]) -> Option<u32> {
    dispatch_with_memory(ctx, &mut NoGuestMemory, dll, name, args, 0).map(|outcome| outcome.value)
}

/// The system folder a process is told (GetSystemDirectory): for a
/// 32-bit program under WOW64 (one that needs Windows NT, told it runs on
/// 64-bit Windows 10) `C:\WINDOWS\SYSTEM32`, which its file system
/// redirector shows as SysWOW64 (`crt::wow64_path`), as 64-bit Windows
/// does: an installer that turns the redirector off reaches the 64-bit
/// system folder through the same path (#37). `C:\WINDOWS\SYSTEM` for
/// 64-bit programs and Windows 95 ones.
pub fn system_directory(ctx: &ApiContext) -> &'static str {
    if wow64(ctx) { "C:\\WINDOWS\\SYSTEM32" } else { "C:\\WINDOWS\\SYSTEM" }
}

/// Whether the process is a 32-bit program under WOW64 as OTW runs one:
/// it needs Windows NT and is told it runs on 64-bit Windows 10 (a
/// Windows 95 program is told it runs on Windows 95, with no WOW64).
pub fn wow64(ctx: &ApiContext) -> bool {
    let shared = ctx.shared.borrow();
    !shared.x64 && shared.needs_nt
}

/// 64-bit Windows' program files folder for 32-bit programs.
pub const PROGRAM_FILES_X86: &str = "C:\\Program Files (x86)";
/// The program files folder of 64-bit programs (and of every program
/// on Windows 95).
pub const PROGRAM_FILES: &str = "C:\\Program Files";

/// The program files folder a process is told (`%ProgramFiles%`,
/// `CSIDL_PROGRAM_FILES`, its registry view's `ProgramFilesDir`):
/// `C:\Program Files (x86)` for a 32-bit program under WOW64, as 64-bit
/// Windows tells it, so a 32-bit and a 64-bit install of one product
/// keep their folders apart (#483); `C:\Program Files` for the others.
pub fn program_files(ctx: &ApiContext) -> &'static str {
    if wow64(ctx) { PROGRAM_FILES_X86 } else { PROGRAM_FILES }
}

/// Dispatch one import call. `args` are the raw stack arguments in order and
/// `caller` is the guest return address, used to identify the importing module
/// for resource lookups with a null instance handle.
///
/// This is how OTW's own code calls a function: the paths it gives an A
/// function, and those it gets back, are UTF-8 (`crt::PathText`, #706).
/// A program's own call comes through [`dispatch_program`].
///
/// The call has a scope of its own (`x64::own_call`, #2066): a 64-bit
/// program's whole arguments reach it only when it passes on the very
/// argument list of the call it is made in, or when it is made inside
/// `x64::as_call` with whole arguments of its own; else it has none.
pub fn dispatch_with_memory(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    dll: &str,
    name: &ImportName,
    args: &[u32],
    caller: u32,
) -> Option<ApiOutcome> {
    let _utf8 = crt::PathText::utf8(ctx, memory.current_thread());
    dispatch_forwarded(ctx, memory, dll, name, args, caller)
}

/// [`dispatch_with_memory`] for a call OTW passes on for the program
/// (the paths taken as the call that passes them on takes its own), in
/// its own scope as that one's.
pub fn dispatch_forwarded(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    dll: &str,
    name: &ImportName,
    args: &[u32],
    caller: u32,
) -> Option<ApiOutcome> {
    x64::own_call(ctx, args, || dispatch_program(ctx, memory, dll, name, args, caller))
}

/// A 64-bit program's call of one of KERNEL32's heap functions
/// (`x64::heap_call`), in the scope `x64::dispatch` set: what
/// [`dispatch_program`] comes to for it, without the modules on the way
/// that do not serve it.
pub(crate) fn heap_program(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &ImportName, args: &[u32]) -> Option<ApiOutcome> {
    if let Some(value) = fail_api::injected(fail_api::from_env(), name) {
        if let Some(count) = arg_count("KERNEL32.dll", name) {
            return Some(ApiOutcome::new(value, count));
        }
    }
    kernel32_base::dispatch(ctx, memory, name, args)
}

/// The program's own call (its A functions' paths in the code page), in
/// the scope its caller set (`x64::dispatch` for a 64-bit program's).
pub(crate) fn dispatch_program(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    dll: &str,
    name: &ImportName,
    args: &[u32],
    caller: u32,
) -> Option<ApiOutcome> {
    dispatch_program_routed(ctx, memory, dll, name, args, caller, &route::Route::default())
}

/// [`dispatch_program`] for an import's call: the parts that said by the
/// DLL and the name that the import is not theirs are not asked again
/// (`route`, #2888). The same parts in the same order.
pub(crate) fn dispatch_program_routed(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    dll: &str,
    name: &ImportName,
    args: &[u32],
    caller: u32,
    route: &route::Route,
) -> Option<ApiOutcome> {
    use route::Stage;
    let dll = api_set_host(dll).unwrap_or(dll);
    let name = ole::import_as_named(dll, name);
    // Whether a part asked by the DLL and the name may have the call.
    let may = |stage: Stage| route::open(route, stage, dll, name);
    // (OTW's own call for the thread counts as the thread's, #879.)
    user::made_call(ctx, memory.current_thread(), dll, name);
    // Fault injection for testing error paths: OTW_FAIL_API=Name=value.
    if let Some(value) = fail_api::injected(fail_api::from_env(), name) {
        if let Some(count) = arg_count(dll, name) {
            return Some(ApiOutcome::new(value, count));
        }
    }
    if let ImportName::Ordinal(ordinal) = name {
        // The leaves' DLLs' ordinals (`registry::ordinal_arg_count`).
        if let Some(outcome) = dlls::registry::ordinal_call(ctx, &mut *memory, dll, *ordinal, args) {
            return outcome;
        }
        if let Some(named) = modern::comctl32_ordinal(*ordinal).filter(|_| dll.eq_ignore_ascii_case("comctl32.dll")) {
            return modern::dispatch(ctx, memory, named, args);
        }
        if let Some(named) = modern::shlwapi_ordinal(*ordinal).filter(|_| dll.eq_ignore_ascii_case("shlwapi.dll")) {
            return modern::dispatch(ctx, memory, named, args);
        }
        if let Some(named) = smallapi::ordinal_name(dll, *ordinal) {
            return smallapi::dispatch(ctx, memory, named, args);
        }
        // UxTheme's dark mode functions (#1029).
        if let Some(named) = uxtheme::ordinal_name(dll, *ordinal) {
            return uxtheme::dispatch_ordinal(ctx, named, args);
        }
        if let Some(named) = shell::ordinal_name(dll, *ordinal) {
            return shell::dispatch(ctx, memory, named, args);
        }
        // SHELL32's IsUserAnAdmin is exported by ordinal only.
        if dll.eq_ignore_ascii_case("shell32.dll") && *ordinal == 680 {
            return security::api::dispatch(ctx, memory, "IsUserAnAdmin", args);
        }
        if dll.eq_ignore_ascii_case("kernel32.dll") && *ordinal == 18 {
            return args
                .get(1)
                .map(|index| ApiOutcome::new(kernel32_base::get_process_dword(*index), 2));
        }
        if dll.eq_ignore_ascii_case("kernel32.dll") && *ordinal == 17 {
            return args.first().map(|&code| ApiOutcome::new(misc::common_unimp_stub(ctx, code), 1));
        }
        if dll.eq_ignore_ascii_case("kernel32.dll") && (1..=9).contains(ordinal) {
            let value = misc::vxd_call(ctx, memory, args);
            return Some(ApiOutcome::new(value, *ordinal as usize));
        }
        if crate::win32::ole::arg_count(dll, name).is_some() {
            return crate::win32::ole::dispatch(ctx, memory, dll, name, args);
        }
        return mfc::dispatch(ctx, memory, dll, *ordinal, args);
    }
    if may(Stage::Mscoree) {
        let wide: Vec<u64> = args.iter().map(|&arg| u64::from(arg)).collect();
        return mscoree::call(ctx, memory, name, &wide);
    }
    if may(Stage::Ole) {
        return crate::win32::ole::dispatch(ctx, memory, dll, name, args);
    }
    if let ImportName::ByName(text) = name {
        // OTW's own FindResource and EnumResource calls are answered as
        // the program's are (`resenum`, #2450, #2483).
        if may(Stage::Resources) {
            let whole: Vec<u64> = (0..args.len()).map(|index| x64::whole_arg(ctx, args, index)).collect();
            if let Some(outcome) = resenum::call(ctx, memory, text, &whole) {
                return Some(outcome);
            }
        }
        // To HWND_BROADCAST: each top-level window in turn (#871).
        if let Some(outcome) = user::broadcast(ctx, memory, text, args) {
            return Some(outcome);
        }
        // To a window of another process: delivered there.
        if let Some(outcome) = xmsg_dispatch(ctx, memory, text, args) {
            return Some(outcome);
        }
        // To a window of another thread: delivered by that thread.
        if (text == "SendMessageA" || text == "SendMessageW") && args.len() >= 4 {
            if let Some(value) = user::send_across_threads(ctx, memory, text.ends_with('W'), &args[..4]) {
                return Some(ApiOutcome::new(value, 4));
            }
        }
        // The program's own SendMessage to a handle that names no window
        // (#855): 0 and ERROR_INVALID_WINDOW_HANDLE, as measured on
        // Windows (sendmsg.c). A send of OTW's own to a window that went
        // leaves the program's last error alone.
        if matches!(text.as_str(), "SendMessageA" | "SendMessageW" | "SendNotifyMessageA" | "SendNotifyMessageW") && args.len() >= 4 && !crt::paths_utf8(ctx, memory) && user::names_no_window(ctx, args[0]) {
            ctx.shared.borrow_mut().last_error = xmsg::ERROR_INVALID_WINDOW_HANDLE;
            return Some(ApiOutcome::new(0, 4));
        }
        // With a time limit (#846), or without waiting (#847).
        if (text == "SendMessageTimeoutA" || text == "SendMessageTimeoutW") && args.len() >= 7 {
            if let Some(value) = user::send_timeout_across_threads(ctx, memory, text.ends_with('W'), &args[..7]) {
                return Some(ApiOutcome::new(value, 7));
            }
        }
        if (text == "SendNotifyMessageA" || text == "SendNotifyMessageW") && args.len() >= 4 && user::notify_across_threads(ctx, memory, text.ends_with('W'), &args[..4]) {
            return Some(ApiOutcome::new(1, 4));
        }
    }
    // Text on a mirrored DC: its paragraph is right to left (#843).
    let rewritten = name
        .as_str()
        .filter(|text| dll.eq_ignore_ascii_case("gdi32.dll") && matches!(*text, "TextOutA" | "TextOutW" | "ExtTextOutA" | "ExtTextOutW"))
        .and_then(|text| gdi::rtlrun::rewrite(ctx, memory, text, args));
    let args = rewritten.as_ref().map_or(args, |call| call.args.as_slice());
    if let ImportName::ByName(text) = name {
        if may(Stage::Clock) {
            return clock::api::dispatch(ctx, memory, text, args);
        }
        if may(Stage::Power) {
            return power::dispatch(ctx, memory, text, args);
        }
        if may(Stage::Sync) {
            return sync::dispatch(ctx, memory, text, args);
        }
        if may(Stage::Security) {
            return security::api::dispatch(ctx, memory, text, args);
        }
        if may(Stage::Lsa) {
            return security::lsa::dispatch(ctx, memory, text, args);
        }
        if may(Stage::NetApi) {
            return security::netapi::dispatch(ctx, memory, text, args);
        }
        if may(Stage::Authz) {
            return security::api::authz::dispatch(ctx, memory, text, args);
        }
        if may(Stage::Services) {
            return services::api::dispatch(ctx, memory, text, args);
        }
        if may(Stage::Apps) {
            return dlls::registry::apps_call(ctx, &mut *memory, text, args);
        }
        if may(Stage::Netsh) {
            return netcfg::doh::netsh::dispatch(ctx, memory, text, args);
        }
        if may(Stage::SystemPrograms) {
            return system_programs::dispatch(ctx, memory, text, args);
        }
        if may(Stage::ProcTools) {
            return proctools::api::dispatch(ctx, memory, text, args);
        }
        // The leaves' DLLs served by name (GDI+, CABINET, MSI, ADVPACK,
        // CryptoAPI). Each is keyed by its own DLL's name, as RPCRT4 to
        // VERSION below, so asking them here, before those, answers each
        // call as asking them among them did. (Asked for the call only
        // when one of them counts its arguments: `Stage::Leaves32`.)
        if may(Stage::Leaves32) {
            if let Some(outcome) = dlls::registry::call32(ctx, &mut *memory, dll, text, args, caller) {
                return outcome;
            }
        }
        if may(Stage::Rpcrt4) {
            return rpcrt4::dispatch(ctx, memory, text, args);
        }
        if may(Stage::Jobs) {
            return jobs::dispatch(ctx, memory, text, args);
        }
        if may(Stage::Ktm) {
            return ktm::dispatch(ctx, memory, text, args);
        }
        if may(Stage::RestartManager) {
            return rstrtmgr::dispatch(ctx, memory, text, args);
        }
        if may(Stage::KeyboardLayouts) {
            return kbddll::dispatch(ctx, memory, dll, text);
        }
        if may(Stage::Version) {
            return version::dispatch(ctx, memory, text, args);
        }
        if may(Stage::Shell) {
            return shell::dispatch(ctx, memory, text, args);
        }
        if may(Stage::Registry) {
            return registry::dispatch(ctx, memory, text, args);
        }
        if dll.eq_ignore_ascii_case("gdi32.dll") || dll.eq_ignore_ascii_case("user32.dll") {
            // Drawing on a metafile DC is recorded.
            if let Some(outcome) = emfdc::intercept(ctx, memory, dll, text, args) {
                return Some(outcome);
            }
            if let Some(outcome) = wmf::intercept(ctx, memory, dll, text, args) {
                return Some(outcome);
            }
        }
        if dll.eq_ignore_ascii_case("user32.dll") {
            // DrawTextW in a TrueType font, by character.
            if let Some(outcome) = ttfont::intercept_user(ctx, memory, text, args) {
                return Some(outcome);
            }
        }
        if may(Stage::EmfDc) {
            return emfdc::dispatch(ctx, memory, text, args);
        }
        if may(Stage::Wmf) {
            return wmf::dispatch(ctx, memory, text, args);
        }
        if dll.eq_ignore_ascii_case("gdi32.dll") {
            // Drawing into an open path, and text by glyph index.
            if let Some(outcome) = gdipath::intercept(ctx, memory, text, args).or_else(|| ttfont::intercept(ctx, memory, text, args)) {
                return Some(outcome);
            }
            if may(Stage::TtFont) {
                return ttfont::dispatch(ctx, memory, text, args);
            }
            if may(Stage::GdiPath) {
                return gdipath::dispatch(ctx, memory, text, args);
            }
        }
        // The leaves' functions by name from any DLL (the common
        // controls'), as `own_arg_count` asks them.
        if may(Stage::LeavesNamed32) {
            if let Some(outcome) = dlls::registry::named32_call(ctx, &mut *memory, dll, text, args, caller) {
                return outcome;
            }
        }
        if may(Stage::KbdApi) {
            return kbdapi::dispatch(ctx, memory, text, args);
        }
        if may(Stage::XpUser) {
            return xp_user::dispatch(ctx, memory, text, args);
        }
        if may(Stage::Profile) {
            return profile::dispatch(ctx, memory, text, args);
        }
        if may(Stage::Unicode) {
            return unicode::dispatch(ctx, memory, dll, text, args, caller);
        }
        if may(Stage::Seh32) {
            if let Some(outcome) = seh32::dispatch(ctx, memory, text, args) {
                return Some(outcome);
            }
        }
        if may(Stage::Xp) {
            return xp::dispatch(ctx, memory, text, args);
        }
        if may(Stage::Comm) {
            return comm::dispatch(ctx, memory, text, args);
        }
        if may(Stage::Misc) {
            return misc::dispatch(ctx, memory, text, args);
        }
        if may(Stage::UxTheme) {
            return uxtheme::dispatch(ctx, memory, text, args);
        }
        if may(Stage::Modern) {
            return modern::dispatch(ctx, memory, text, args);
        }
        if may(Stage::SmallApi) {
            return smallapi::dispatch(ctx, memory, text, args);
        }
    }
    // The leaves' DLLs served last (`registry::fallback32_arg_count`).
    if let Some(outcome) = name.as_str().filter(|_| may(Stage::LeavesFallback32)).and_then(|text| dlls::registry::fallback32_call(ctx, &mut *memory, dll, text, args, caller)) {
        outcome
    } else if dll.eq_ignore_ascii_case("msvcrt20.dll") {
        msvcrt20::dispatch(ctx, memory, name, args)
    } else if dll.eq_ignore_ascii_case("kernel32.dll") {
        kernel32_base::dispatch(ctx, memory, name, args)
    } else if dll.eq_ignore_ascii_case("user32.dll") {
        crate::win32::user::dispatch(ctx, memory, name, args, caller)
    } else if dll.eq_ignore_ascii_case("gdi32.dll") {
        crate::win32::gdi::dispatch(ctx, memory, name, args)
    } else if dll.eq_ignore_ascii_case("shell32.dll") {
        shell32::dispatch(ctx, memory, name, args)
    } else if dll.eq_ignore_ascii_case("shlwapi.dll") {
        shlwapi::dispatch(ctx, memory, name, args)
    } else if dll.eq_ignore_ascii_case("comdlg32.dll") {
        dlls::registry::comdlg_call(ctx, &mut *memory, name, args)
    } else {
        None
    }
}

pub(crate) fn name_of(name: &ImportName) -> Option<&str> {
    match name {
        ImportName::ByName(name) => Some(name.as_str()),
        ImportName::Ordinal(_) => None,
    }
}

/// Copy an ANSI string into a counted caller buffer, following the Win32
/// return convention: success returns the character count without the NUL,
/// while a buffer that is too small returns the required size including it.
/// The buffer is at a whole address: a 64-bit program's may be above
/// 4 GiB with a low half of 0, no NULL (#2028).
pub(crate) fn copy_path_at(memory: &mut dyn GuestMemory, buffer: u64, size: u32, path: &[u8]) -> u32 {
    let required = path.len() as u32 + 1;
    if buffer == 0 || size < required {
        return required;
    }
    let mut bytes = Vec::with_capacity(required as usize);
    bytes.extend_from_slice(path);
    bytes.push(0);
    if memory.write_bytes_at(buffer, &bytes).is_some() {
        path.len() as u32
    } else {
        required
    }
}

pub(crate) fn read_ansi(memory: &mut dyn GuestMemory, va: u32, max: usize) -> Vec<u8> {
    if va == 0 {
        return Vec::new();
    }
    let data = memory.read_bytes(va, max.min(65536)).unwrap_or_default();
    match data.iter().position(|byte| *byte == 0) {
        Some(index) => data[..index].to_vec(),
        None => data,
    }
}

pub(crate) fn cstr_cmp(left: &[u8], right: &[u8]) -> i32 {
    for (a, b) in left.iter().zip(right.iter()) {
        if a != b {
            return i32::from(*a) - i32::from(*b);
        }
    }
    left.len() as i32 - right.len() as i32
}

// ── MSVCRT20 ───────────────────────────────────────────────────────────────

mod msvcrt20;

// ── MFC ordinals ───────────────────────────────────────────────────────────

mod mfc;

// ── KERNEL32 ───────────────────────────────────────────────────────────────

mod kernel32_base;

// ── SHELL32 ────────────────────────────────────────────────────────────────

mod shell32;
pub mod shellexec;

// ── SHLWAPI ────────────────────────────────────────────────────────────────

mod shlwapi;

// ── COMDLG32 ───────────────────────────────────────────────────────────────

pub mod comdlg32;

/// The messaging calls that reach a window of another process (see
/// `xmsg`): None for this process's own windows.
fn xmsg_dispatch(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u32]) -> Option<ApiOutcome> {
    use crate::win32::xmsg::{self, Kind, Sent};
    let (count, wide) = match name {
        "SendMessageA" | "SendMessageW" | "PostMessageA" | "PostMessageW" | "SendNotifyMessageA" | "SendNotifyMessageW" => (4, name.ends_with('W')),
        "SendMessageTimeoutA" | "SendMessageTimeoutW" => (7, name.ends_with('W')),
        _ => return None,
    };
    if args.len() < count {
        return None;
    }
    let hwnd = args[0];
    let message = [args[0], args[1], args[2], args[3]];
    let fail = |code: u32, value: u32| {
        ctx.shared.borrow_mut().last_error = code;
        Some(ApiOutcome::new(value, count))
    };
    if user::is_broadcast(hwnd) {
        // A posted broadcast: into the other processes' queues too; this
        // process's own windows are left to the call. (The ways of
        // sending one: `user::broadcast`, #871.)
        // A pointer's message is refused, as Windows refuses it (#1522:
        // PostMessage of WM_SETTINGCHANGE "Environment").
        if name.starts_with("PostMessage") && xmsg::sync_only(args[1]) {
            return fail(xmsg::ERROR_MESSAGE_SYNC_ONLY, 0);
        }
        // (PostMessageW comes by here again as PostMessageA.)
        if name == "PostMessageA" {
            let _ = xmsg::post(ctx, memory, None, Kind::Posted, wide, [xmsg::BROADCAST, args[1], args[2], args[3]]);
        }
        return None;
    }
    // (Or the call made again for a message on its way to a window that
    // went meanwhile: its thread ended, #857.)
    let target = match xmsg::other_process(ctx, hwnd) {
        Some(target) => target,
        None if name.starts_with("SendMessage") => xmsg::waited_for(ctx, memory.current_thread(), hwnd, args[1])?,
        None => return None,
    };
    // WM_NOTIFY's NMHDR is not copied to another process: refused, as
    // Windows refuses it (#1522).
    if args[1] == xmsg::WM_NOTIFY {
        return fail(xmsg::ERROR_ACCESS_DENIED, 0);
    }
    // Nor are WM_CREATE's and WM_NCCREATE's CREATESTRUCT when sent; posted
    // they are refused as the other pointers' messages are (#1537).
    if matches!(args[1], xmsg::WM_CREATE | xmsg::WM_NCCREATE) && name.starts_with("SendMessage") {
        return fail(xmsg::ERROR_ACCESS_DENIED, 0);
    }
    match name {
        "PostMessageA" | "PostMessageW" => match xmsg::post(ctx, memory, Some(target), Kind::Posted, wide, message) {
            Ok(()) => Some(ApiOutcome::new(1, count)),
            Err(code) => fail(code, 0),
        },
        "SendNotifyMessageA" | "SendNotifyMessageW" => match xmsg::post(ctx, memory, Some(target), Kind::Notify, wide, message) {
            Ok(()) => Some(ApiOutcome::new(1, count)),
            Err(code) => fail(code, 0),
        },
        // (As measured on Windows, sendmsg.c `process`, #857: when the
        // window, its thread or its process goes while the sender waits,
        // SendMessage gives 0 and leaves the last error alone.)
        "SendMessageA" | "SendMessageW" => match xmsg::send(ctx, memory, target, wide, message, None) {
            Sent::Answered(whole) => Some(ApiOutcome::new(crate::win32::x64::give_back(ctx, whole), count)),
            Sent::Again | Sent::Gone | Sent::Refused => Some(ApiOutcome::new(0, count)),
            Sent::NoWindow | Sent::TimedOut | Sent::Hung => fail(xmsg::ERROR_INVALID_WINDOW_HANDLE, 0),
        },
        // SendMessageTimeout(window, message, wParam, lParam, flags,
        // timeout, &result): nonzero when answered in time.
        // (A timeout of 0 is no limit, as measured on Windows: #846.)
        _ => match xmsg::send_with(ctx, memory, target, wide, message, args[4], Some(args[5]).filter(|&ms| ms != 0), None) {
            Sent::Answered(whole) => {
                user::write_send_result_at(memory, x64::whole_arg(ctx, args, 6), whole);
                Some(ApiOutcome::new(1, count))
            }
            Sent::Again => Some(ApiOutcome::new(0, count)),
            // A pointer that could not be read: FALSE, the last error as
            // it was (#1537).
            Sent::Refused => {
                user::write_send_result_at(memory, x64::whole_arg(ctx, args, 6), 0);
                Some(ApiOutcome::new(0, count))
            }
            // The window, its thread or its process went meanwhile: 1
            // with a result of 0; with SMTO_ERRORONEXIT 0 and
            // ERROR_INVALID_WINDOW_HANDLE.
            Sent::Gone if args[4] & user::SMTO_ERRORONEXIT == 0 => {
                user::write_send_result_at(memory, x64::whole_arg(ctx, args, 6), 0);
                Some(ApiOutcome::new(1, count))
            }
            // SMTO_ABORTIFHUNG and a thread that is not responding: 0, the
            // last error as it was (#871).
            Sent::Hung => {
                user::write_send_result_at(memory, x64::whole_arg(ctx, args, 6), 0);
                Some(ApiOutcome::new(0, count))
            }
            // (The result is 0 when the call fails, as on Windows.)
            Sent::TimedOut => {
                user::write_send_result_at(memory, x64::whole_arg(ctx, args, 6), 0);
                fail(xmsg::ERROR_TIMEOUT, 0)
            }
            Sent::NoWindow | Sent::Gone => {
                user::write_send_result_at(memory, x64::whole_arg(ctx, args, 6), 0);
                fail(xmsg::ERROR_INVALID_WINDOW_HANDLE, 0)
            }
        },
    }
}

/// A system service running (`nt.in_service`), until dropped: then what
/// was there before (services call services).
struct ServiceMark {
    shared: Rc<RefCell<SharedState>>,
    outer: bool,
}

impl ServiceMark {
    fn enter(ctx: &ApiContext) -> Self {
        let outer = std::mem::replace(&mut ctx.shared.borrow_mut().nt.in_service, true);
        Self { shared: ctx.shared.clone(), outer }
    }
}

impl Drop for ServiceMark {
    fn drop(&mut self) {
        self.shared.borrow_mut().nt.in_service = self.outer;
    }
}

#[cfg(test)]
mod tests;
#[cfg(test)]
mod api_set_hosts_tests;

#[cfg(test)]
mod machine_tests;

#[cfg(test)]
mod arg_counts_tests;
#[cfg(test)]
mod struct_offsets_tests;

// What the native DLL diagnosis found missing (#2198).
pub mod etw;
#[cfg(test)]
mod etw_tests;
pub mod qisearch;
#[cfg(test)]
mod qisearch_tests;
#[cfg(test)]
mod teb_error_tests;
#[cfg(test)]
mod shgfi_plain_tests;
