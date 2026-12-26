//! KERNEL32, USER32 and GDI32 functions first needed by Internet Explorer's
//! DLLs and the genuine COMCTL32 it installs.
//!
//! A program runs on one thread, so mutexes and semaphores are always free
//! and never block. DDE has no other programs to talk to: conversations fail
//! to connect. Window regions are not modelled (windows stay rectangular).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::{
    kernel::pe::ImportName,
    win32::{unicode, ApiContext, ApiOutcome, GuestMemory, GuestMemoryAt},
};

/// The path of a known folder (`FOLDERID_*`, as its 16 bytes) for the
/// process's user: those that have a CSIDL, and Downloads.
/// A known folder's path. `wow64`: the caller is a 32-bit program under
/// WOW64, whose `FOLDERID_ProgramFiles` and `FOLDERID_ProgramFilesCommon`
/// are the (x86) folders (#483); the X64 ones stay the 64-bit folders.
fn known_folder(token: &crate::win32::security::Token, id: &[u8], wow64: bool) -> Option<String> {
    let is = |text: &str| crate::win32::shell::parse_guid(text).is_some_and(|g| g.as_slice() == id);
    if wow64 && is("905E63B6-C1BF-494E-B29C-65B732D3D21A") {
        return crate::win32::security::profile::special_folder(token, 0x2A);
    }
    if wow64 && is("F7F1ED05-9F6D-47A2-AAAE-29D317C6F066") {
        return crate::win32::security::profile::special_folder(token, 0x2C);
    }
    let known = [
        ("B4BFCC3A-DB2C-424C-B029-7FE99A87C641", 0x10), // Desktop
        ("FDD39AD0-238F-46AF-ADB4-6C85480369C7", 0x05), // Documents
        ("33E28130-4E1E-4676-835A-98395C3BC3BB", 0x27), // Pictures
        ("4BD8D571-6D19-48D3-BE97-422220080E43", 0x0D), // Music
        ("18989B1D-99B5-455B-841C-AB7C74E4DDFC", 0x0E), // Videos
        ("5E6C858F-0E22-4760-9AFE-EA3317B67173", 0x28), // Profile
        ("DFDF76A2-C82A-4D63-906A-5644AC457385", 0x00), // Public (below)
        ("C4AA340D-F20F-4863-AFEF-F87EF2E6BA25", 0x19), // PublicDesktop
        ("ED4824AF-DCE4-45A8-81E2-FC7965083634", 0x2E), // PublicDocuments
        ("0139D44E-6AFE-49F2-8690-3DAFCAE6FFB8", 0x17), // CommonPrograms
        ("A4115719-D62E-491D-AA7C-E74B8BE3B067", 0x16), // CommonStartMenu
        ("3EB685DB-65F9-4CF6-A03A-E3EF65729F3D", 0x1A), // RoamingAppData
        ("F1B32785-6FBA-4FCF-9D55-7B8E7F157091", 0x1C), // LocalAppData
        ("62AB5D82-FDC1-4DC3-A9DD-070D1D495D97", 0x23), // ProgramData
        ("905E63B6-C1BF-494E-B29C-65B732D3D21A", 0x26), // ProgramFiles
        ("6D809377-6AF0-444B-8957-A3773F02200E", 0x26), // ProgramFilesX64
        ("7C5A40EF-A0FB-4BFC-874A-C0F2E0B9FA8E", 0x2A), // ProgramFilesX86
        ("F7F1ED05-9F6D-47A2-AAAE-29D317C6F066", 0x2B), // ProgramFilesCommon
        ("DE974D24-D9C6-4D3E-BF91-F4455120B917", 0x2C), // ProgramFilesCommonX86
        ("6365D5A7-0F0D-45E5-87F6-0DA56B6A4F7D", 0x2B), // ProgramFilesCommonX64
        ("F38BF404-1D43-42F2-9305-67DE0B28FC23", 0x24), // Windows
        ("1AC14E77-02E7-4E5D-B744-2EB1AE5198B7", 0x25), // System
        ("D65231B0-B2F1-4857-A4CE-A8E7C6EA7D27", 0x29), // SystemX86
        ("A77F5D77-2E2B-44C3-A6A2-ABA601054A51", 0x02), // Programs
        ("625B53C3-AB48-4EC1-BA1F-A1EF4146FC19", 0x0B), // StartMenu
        ("B97D20BB-F46A-4C97-BA10-5E3608430854", 0x07), // Startup
        ("FD228CB7-AE11-4AE3-864C-16F3910AB8FE", 0x14), // Fonts
    ];
    if is("374DE290-123F-4565-9164-39C4925E467B") {
        return Some(crate::win32::security::profile::Folders::of(token).downloads);
    }
    if is("DFDF76A2-C82A-4D63-906A-5644AC457385") {
        return Some(crate::win32::security::profile::PUBLIC.to_string());
    }
    // UserProgramFiles, `%LOCALAPPDATA%\Programs` (no CSIDL): Inno Setup's
    // {userpf}, where VS Code's user installer installs; without it the
    // installer ended with exit code 1 before its first file (#1915).
    if is("5CD7AEE2-2219-4A67-B85D-6C9CE15660CB") {
        return crate::win32::security::profile::special_folder(token, 0x1C).map(|local| format!("{local}\\Programs"));
    }
    known.iter().find(|(text, _)| is(text)).and_then(|(_, c)| crate::win32::security::profile::special_folder(token, *c))
}

/// Replace `%NAME%` with the Windows 95 environment's value.
fn expand_environment(ctx: &ApiContext, memory: &dyn GuestMemory, text: &[u8]) -> Vec<u8> {
    // The program's text read in the code page and given back there (a
    // character it lacks as its best fit); OTW's own call's in UTF-8
    // (#783).
    let text = crate::win32::crt::text_in(ctx, memory, text);
    crate::win32::crt::path_out(ctx, memory, crate::win32::env::expand(ctx, &text).as_bytes())
}

pub fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "DebugBreak" | "GetThreadLocale" => 0,
        "GlobalMemoryStatus" | "SetThreadLocale" => 1,
        "IsDBCSLeadByteEx" | "WaitForInputIdle" => 2,
        "OpenEventA" | "OpenEventW" | "OpenProcess" | "CharNextExA" => 3,
        "FormatMessageA" => 7,
        "CharPrevExA" => 4,
        "QueryDosDeviceA" | "QueryDosDeviceW" => 3,
        "SetGraphicsMode" | "GetLogicalDriveStringsA" | "ExcludeUpdateRgn"
        | "GetWindowWord" | "DdeAccessData" | "WNetConnectionDialog"
        | "LZCopy" => 2,
        "MakeCriticalSectionGlobal" => 1,
        "VerifyVersionInfoW" | "VerifyVersionInfoA" => 4,
        "GetFileSizeEx" => 2,
        "FindFirstFileExW" | "FindFirstFileExA" => 6,
        "EnumDisplayMonitors" | "SHGetKnownFolderPath" => 4,
        "CreateActCtxW" | "CreateActCtxA" | "ReleaseActCtx" | "GetCurrentActCtx" | "AddRefActCtx" => 1,
        "ActivateActCtx" | "DeactivateActCtx" => 2,
        "FindActCtxSectionStringW" | "FindActCtxSectionStringA" => 5,
        "QueryActCtxW" => 7,
        "ImmGetContext" | "ImmIsIME" | "ImmGetOpenStatus" | "ImmGetVirtualKey" => 1,
        "ImmReleaseContext" | "ImmAssociateContext" | "ImmSetOpenStatus" | "ImmSetCompositionWindow"
        | "ImmSetCandidateWindow" | "ImmSetCompositionFontA" | "ImmGetProperty" => 2,
        "ImmGetConversionStatus" | "ImmGetCandidateWindow" | "ImmAssociateContextEx" => 3,
        "ImmGetCompositionStringA" | "ImmGetCompositionStringW" | "ImmNotifyIME" | "ImmEscapeA" | "ImmEscapeW" => 4,
        "RegisterEventSourceW" | "RegisterEventSourceA"
        | "CreateToolhelp32Snapshot" | "Process32First" | "Process32Next" => 2,
        "RegSetKeySecurity" | "SetProcessWorkingSetSize" => 3,
        "RegGetKeySecurity" => 4,
        "ReadProcessMemory" | "MoveFileWithProgressA" => 5,
        "GetKeyboardType" | "DdeFreeDataHandle" | "DdeUnaccessData" | "DdeGetLastError"
        | "LZClose" => 1,
        "MoveFileExA" | "EnumResourceTypesA" | "SetWindowWord"
        | "CreateDiscardableBitmap" | "LZOpenFileA" => 3,
        "CreateScalableFontResourceA" => 4,
        "VerFindFileA" => 8,
        "GetQueueStatus" | "WindowFromDC" | "CoFileTimeNow" => 1,
        "GetExitCodeThread" | "ValidateRgn" => 2,
        "OpenFileMappingA" | "OpenFileMappingW" | "OpenFile" => 3,
        "EnumFontsW" | "EnumObjects" | "GetCharABCWidthsA" | "GetCharABCWidthsW" => 4,
        "ToAscii" => 5,
        "ToUnicode" | "ToAsciiEx" => 6,
        "ToUnicodeEx" => 7,
        "ScrollDC" => 7,
        "RegisterClipboardFormatW" | "IsWindowUnicode"
        | "VkKeyScanA" | "VkKeyScanW" | "MessageBoxIndirectA" | "MessageBoxIndirectW" => 1,
        "SleepEx" | "FlushViewOfFile" | "GetComputerNameA" | "CharToOemW"
        | "OemToCharW" | "SetMenuContextHelpId" | "CryptReleaseContext" => 2,
        "ExpandEnvironmentStringsA" | "ExpandEnvironmentStringsW"
        | "FileTimeToDosDateTime" | "GetMenuDefaultItem"
        | "GetTextFaceW" => 3,
        "EnumFontFamiliesW" | "CryptSetProvParam" | "CreateIconFromResource" => 4,
        "GetStringTypeExW" | "WaitForMultipleObjectsEx" | "BroadcastSystemMessage"
        | "LookupIconIdFromDirectoryEx" | "CryptAcquireContextA" | "CryptGetProvParam" => 5,
        "GetCharacterPlacementA" | "GetCharacterPlacementW" => 6,
        "CreateIconFromResourceEx" => 7,
        "DeviceIoControl" | "EnumServicesStatusA" => 8,
        "CreateFontW" => 14,
        "InitializeSecurityDescriptor" => 2,
        "SetSecurityDescriptorDacl" => 4,
        "ReleaseMutex" | "GetSystemInfo" | "GetNativeSystemInfo" | "IsBadCodePtr" | "ReinitializeCriticalSection"
        | "DdeDisconnect" | "DdeUninitialize" | "SetKeyboardState"
        | "CreateBitmapIndirect" => 1,
        "DdeFreeStringHandle" | "ShowWindowAsync"
        | "SetObjectOwner" => 2,
        "CreateMutexA" | "CreateMutexW" | "OpenMutexA" | "OpenMutexW" | "OpenSemaphoreA"
        | "OpenSemaphoreW" | "ReleaseSemaphore" | "DdeCreateStringHandleA"
        | "DdeCreateStringHandleW" | "GetUpdateRgn" | "InvalidateRgn" | "SetMenuDefaultItem"
        | "GetTextCharsetInfo" | "TranslateCharsetInfo" => 3,
        "CreateSemaphoreA" | "CreateSemaphoreW" | "FindResourceExA" | "DdeInitializeA"
        | "DdeInitializeW" | "DdeConnect" | "DdeGetData" | "DdeNameService"
        | "ChildWindowFromPointEx" | "GetCharWidthW" | "GetCharWidth32W" | "GetCharWidth32A" => 4,
        "GetStringTypeExA" | "EnumResourceLanguagesA" | "EnumResourceLanguagesW"
        | "DdeQueryStringA" | "DdeQueryStringW" | "CopyImage" => 5,
        "ThunkConnect32" => 6,
        "SendMessageTimeoutA" | "SendMessageTimeoutW" | "DdeCreateDataHandle" => 7,
        "DdeClientTransaction" => 8,
        _ => return None,
    })
}

fn call(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    dll: &str,
    name: &str,
    args: &[u32],
) -> u32 {
    crate::win32::dispatch_with_memory(ctx, memory, dll, &ImportName::ByName(name.into()), args, 0)
        .map(|o| o.value)
        .unwrap_or(0)
}

/// The character a key gives on a US keyboard with the keys of `state`
/// (GetKeyboardState's 256 bytes) held: Shift, Caps Lock and Ctrl
/// (control characters for Ctrl with a letter). `None` for keys without
/// one (arrows, function keys, Alt with a key).
pub fn key_char(vk: u8, state: &[u8]) -> Option<u16> {
    let down = |key: usize| state.get(key).is_some_and(|b| b & 0x80 != 0);
    let shift = down(0x10);
    let ctrl = down(0x11);
    let caps = state.get(0x14).is_some_and(|b| b & 1 != 0);
    if down(0x12) && !ctrl {
        return None;
    }
    let c = match vk {
        b'A'..=b'Z' if ctrl => return Some((vk - b'A' + 1) as u16),
        b'A'..=b'Z' => if shift != caps { vk } else { vk + 32 },
        _ if ctrl => return None,
        b'0'..=b'9' if shift => b")!@#$%^&*("[(vk - b'0') as usize],
        b'0'..=b'9' | b' ' => vk,
        0x60..=0x69 => b'0' + (vk - 0x60), // the number pad
        0x6A => b'*',
        0x6B => b'+',
        0x6D => b'-',
        0x6E => b'.',
        0x6F => b'/',
        0x0D => b'\r',
        0x08 => 8,
        0x09 => b'\t',
        0x1B => 0x1B,
        _ => {
            let (plain, shifted) = match vk {
                0xBA => (b';', b':'),
                0xBB => (b'=', b'+'),
                0xBC => (b',', b'<'),
                0xBD => (b'-', b'_'),
                0xBE => (b'.', b'>'),
                0xBF => (b'/', b'?'),
                0xC0 => (b'`', b'~'),
                0xDB => (b'[', b'{'),
                0xDC => (b'\\', b'|'),
                0xDD => (b']', b'}'),
                0xDE => (b'\'', b'"'),
                _ => return None,
            };
            if shift { shifted } else { plain }
        }
    };
    Some(c as u16)
}

/// `CreateIconFromResourceEx(bits, size, icon, version, cx, cy, flags)`:
/// an icon handle of one `RT_ICON` image (a DIB with its mask, or a PNG),
/// at `cx` x `cy` (0: the image's own size; with `LR_DEFAULTSIZE`, the
/// system's icon size). 0 when the bytes are no icon image.
/// System.Drawing's `Icon` makes every icon so, WinForms' default form
/// icon first: a 0 there was a Win32Exception before the first window
/// (#171).
fn icon_from_resource(ctx: &ApiContext, memory: &mut dyn GuestMemory, bits: u64, size: u32, (cx, cy): (i32, i32), flags: u32) -> u32 {
    const LR_DEFAULTSIZE: u32 = 0x40;
    let dib = memory.read_bytes_at(bits, size.min(0x40_0000) as usize);
    let image = dib.as_deref().and_then(crate::win32::icon::decode_dib);
    let Some(image) = image else {
        ctx.shared.borrow_mut().last_error = 13; // ERROR_INVALID_DATA
        return 0;
    };
    let want = match (cx.max(cy), flags & LR_DEFAULTSIZE != 0) {
        (0, true) => 32,
        (0, false) => image.width,
        (n, _) => n,
    };
    let large = crate::win32::icon::scale(&image, want);
    let small = crate::win32::icon::scale(&image, 16.min(want));
    let handle = ctx.shared.borrow_mut().alloc_user_handle();
    ctx.shared.borrow_mut().gui.icons.insert(handle, crate::win32::icon::Icon { large, small });
    // Its planes, drawn and given back as Windows does (#2106).
    if let Some(dib) = &dib {
        crate::win32::user::icon_planes::remember_loaded_planes(ctx, handle, dib, want, None, None);
    }
    handle
}

/// IsWindowUnicode (#675): as Windows answers it, by the window's
/// procedure. A procedure of the program's is Unicode when it came
/// through a W function (RegisterClassW, SetWindowLongW(GWL_WNDPROC), a
/// W dialog's); a built-in control's procedure is the one its maker
/// asked for, CreateWindowExW's (or a Unicode dialog's) the W one.
pub fn is_window_unicode(ctx: &ApiContext, hwnd: u32) -> bool {
    let shared = ctx.shared.borrow();
    let Some(window) = shared.gui.window(hwnd) else {
        return false;
    };
    if ctx.procs.contains_key(&window.wndproc) {
        window.wide_created
    } else {
        shared.gui.unicode_procs.contains(&window.wndproc)
    }
}

/// MessageBoxIndirect's MSGBOXPARAMS at `va`, in the process's layout
/// (x64: hwndOwner at 8, lpszText 24, lpszCaption 32, dwStyle 40; 80
/// bytes): the owner, the text and caption (UTF-16, an A caller's through
/// the code page) and the style without MB_USERICON. The structure and
/// its strings at their whole addresses: a 64-bit program's may be above
/// 4 GiB (#2063; they were read at their low halves).
pub(crate) fn message_box_params(memory: &mut dyn GuestMemory, va: u64, wide: bool) -> (u32, Vec<u16>, Vec<u16>, u32) {
    const MB_USERICON: u32 = 0x80;
    let params = crate::win32::x64::View::new_at(memory, &crate::win32::x64::MSGBOXPARAMS, va);
    let (owner, text, caption, style) = (params.get32(memory, 1), params.get(memory, 3), params.get(memory, 4), params.get32(memory, 5) & !MB_USERICON);
    let mut read = |at: u64| {
        if wide {
            crate::win32::unicode::read_wstr_at(memory, at)
        } else {
            crate::win32::unicode::ansi_to_wide(&crate::win32::read_cstr_at(memory, at))
        }
    };
    let (text, caption) = (read(text), read(caption));
    (owner, text, caption, style)
}

pub fn dispatch(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    name: &str,
    args: &[u32],
) -> Option<ApiOutcome> {
    let count = arg_count(name)?;
    if args.len() < count {
        return None;
    }
    // An argument whole: a 64-bit program's pointers may be above 4 GiB
    // (#2028).
    let arg = |i: usize| crate::win32::x64::whole_arg(ctx, args, i);
    let value = match name {
        // ── KERNEL32 ──
        // The Windows 95 link to a DLL's 16-bit half; nothing calls through it.
        "ThunkConnect32" => 1,
        "CreateMutexA" | "CreateMutexW" | "CreateSemaphoreA" | "CreateSemaphoreW" => {
            ctx.shared.borrow_mut().stand_in(if name.starts_with("CreateMutex") { "mutex" } else { "semaphore" }).unwrap_or(0)
        }
        // Nothing else has created it.
        "OpenMutexA" | "OpenMutexW" | "OpenSemaphoreA" | "OpenSemaphoreW" => {
            ctx.shared.borrow_mut().last_error = 2;
            0
        }
        "ReleaseMutex" => 1,
        "ReleaseSemaphore" => {
            if arg(2) != 0 {
                let _ = memory.write_u32_at(arg(2), 0);
            }
            1
        }
        "DebugBreak" | "ReinitializeCriticalSection" => 0,
        "GlobalMemoryStatus" => {
            // MEMORYSTATUS: 64 MiB of memory, half free; the address space
            // 2 GiB, or 4 GiB for a large-address-aware program
            // (GlobalMemoryStatus.dwTotalVirtual, testdata/mem1983-windows.txt).
            let total_virtual = if ctx.shared.borrow().large_address_aware { 0xFFFE_0000 } else { 0x7FFE_0000 };
            let mut status = Vec::new();
            for value in [32u32, 50, 64 << 20, 32 << 20, 128 << 20, 96 << 20, total_virtual, 0x7000_0000] {
                status.extend_from_slice(&value.to_le_bytes());
            }
            let _ = memory.write_bytes_at(arg(0), &status);
            0
        }
        // (code page, byte): a lead byte of a double-byte code page (#934).
        "IsDBCSLeadByteEx" => u32::from(crate::win32::unicode::dbcs(args[0]).is_some_and(|table| table.is_lead(args[1] as u8))),
        // OpenProcess(access, inherit, id): this process (others: ipc).
        "OpenProcess" if args[2] & !3 == ctx.shared.borrow().pid => 0xFFFF_FFFF,
        "OpenProcess" => {
            ctx.shared.borrow_mut().last_error = 87; // ERROR_INVALID_PARAMETER: no such process
            0
        }
        "OpenEventA" | "OpenEventW" => {
            ctx.shared.borrow_mut().last_error = 2;
            0
        }
        "GetFileSizeEx" => {
            // (Of a file another process passed too, and a handle that is
            // none fails with ERROR_INVALID_HANDLE: `share1198.c`, #1198.)
            crate::win32::ipc::adopt_files(ctx, &[u64::from(args[0])]);
            match crate::win32::crt::file_size(ctx, args[0]) {
                Some(size) => {
                    let _ = memory.write_bytes_at(arg(1), &size.to_le_bytes());
                    1
                }
                None => {
                    // (A console handle: ERROR_INVALID_FUNCTION, `hang2300.c con`, #2300.)
                    ctx.shared.borrow_mut().last_error = if crate::win32::console::is_console(ctx, args[0]) { 1 } else { 6 };
                    0
                }
            }
        }
        // FindFirstFileEx(name, info level, data, search op, filter, flags):
        // the standard information, every match.
        "FindFirstFileExW" | "FindFirstFileExA" => {
            let simple = if name.ends_with('W') { "FindFirstFileW" } else { "FindFirstFileA" };
            crate::win32::x64::as_call(ctx, &[arg(0), arg(2)], || call(ctx, memory, "KERNEL32.dll", simple, &[args[0], args[2]]))
        }
        // EnumDisplayMonitors(hdc, clip, proc, data): the one monitor.
        "EnumDisplayMonitors" => {
            let (width, height) = ctx.shared.borrow().gui.screen;
            let rect = ctx.shared.borrow_mut().heap.alloc(16).unwrap_or(0);
            let bytes: Vec<u8> = [0, 0, width, height].iter().flat_map(|v| (*v as u32).to_le_bytes()).collect();
            let _ = memory.write_bytes(rect, &bytes);
            if arg(2) != 0 {
                let data = arg(3);
                memory.call_guest_at(arg(2), &[0x0001_0001, u64::from(args[0]), u64::from(rect), data]);
            }
            ctx.shared.borrow_mut().heap.free(rect);
            1
        }
        // SHGetKnownFolderPath(folder id, flags, token, &path): the folders
        // that have a CSIDL, and Downloads, as a CoTaskMemAlloc'd string.
        "SHGetKnownFolderPath" => {
            let id = memory.read_bytes_at(arg(0), 16).unwrap_or_default();
            let token = ctx.shared.borrow().token.clone();
            let folder = known_folder(&token, &id, crate::win32::wow64(ctx));
            match folder {
                Some(path) => {
                    let units: Vec<u16> = path.encode_utf16().chain([0]).collect();
                    let block = ctx.shared.borrow_mut().heap.alloc(units.len() as u32 * 2).unwrap_or(0);
                    crate::win32::unicode::write_wide(memory, block, &units, false);
                    // The user's own folders are made when first asked
                    // for; the machine's are there on any installation,
                    // whoever asks (Firefox's updater, unelevated, asks for
                    // Program Files (x86): #162).
                    let host = crate::win32::crt::resolve(ctx, path.as_bytes(), crate::win32::security::FileOp::Write).ok().or_else(|| crate::win32::crt::host_path(path.as_bytes()));
                    if let Some(host) = host {
                        let _ = std::fs::create_dir_all(host);
                    }
                    let _ = memory.write_ptr_at(arg(3), u64::from(block));
                    0
                }
                None => {
                    let _ = memory.write_ptr_at(arg(3), 0);
                    0x8000_4005 // E_FAIL
                }
            }
        }
        "VerifyVersionInfoW" | "VerifyVersionInfoA" => {
            crate::win32::unicode::verify_version(ctx, memory, args, name.ends_with('W'))
        }
        // Activation contexts (side-by-side manifests): one naming
        // comctl32 6 turns visual styles on (Windows Forms'
        // EnableVisualStyles makes one); others fail, as on Windows before
        // XP, and programs use the system's DLLs.
        "CreateActCtxW" | "CreateActCtxA" => {
            match crate::win32::uxtheme::create_activation_context(ctx, memory, crate::win32::x64::whole_arg(ctx, args, 0), name == "CreateActCtxW") {
                Some(handle) => handle,
                None => {
                    ctx.shared.borrow_mut().last_error = 2; // ERROR_FILE_NOT_FOUND
                    u32::MAX
                }
            }
        }
        "ActivateActCtx" | "GetCurrentActCtx" => {
            let out = if name == "ActivateActCtx" { arg(1) } else { arg(0) };
            if out != 0 {
                let _ = memory.write_ptr_at(out, 0);
            }
            1
        }
        "DeactivateActCtx" | "AddRefActCtx" => 1,
        "ReleaseActCtx" => 0,
        // QueryActCtxW(flags, context, subinstance, class, buffer, size,
        // &needed): a module has no activation context of its own.
        "QueryActCtxW" => {
            let size = args[5].min(64);
            if arg(4) != 0 && size > 0 {
                let _ = memory.write_bytes_at(arg(4), &vec![0u8; size as usize]);
            }
            if arg(6) != 0 {
                let _ = memory.write_u32_at(arg(6), size);
            }
            1
        }
        "FindActCtxSectionStringW" | "FindActCtxSectionStringA" => {
            ctx.shared.borrow_mut().last_error = 0x36B7; // ERROR_SXS_KEY_NOT_FOUND
            0
        }
        // IMM32: no input method editors (Western Windows 95).
        "ImmGetContext" | "ImmIsIME" | "ImmGetOpenStatus" | "ImmAssociateContext" | "ImmGetProperty"
        | "ImmGetConversionStatus" | "ImmGetCandidateWindow" | "ImmNotifyIME" | "ImmEscapeA" | "ImmEscapeW" => 0,
        "ImmGetVirtualKey" => 0,
        "ImmReleaseContext" | "ImmSetOpenStatus" | "ImmSetCompositionWindow" | "ImmSetCandidateWindow"
        | "ImmSetCompositionFontA" => 1,
        // (window, context, flags): with no input contexts every
        // association (IACE_DEFAULT, IACE_IGNORENOCONTEXT, none) succeeds.
        "ImmAssociateContextEx" => 1,
        "ImmGetCompositionStringA" | "ImmGetCompositionStringW" => (-1i32) as u32, // IMM_ERROR_NODATA
        // One process: no other process to list or read.
        "MakeCriticalSectionGlobal" => 0,
        "CreateToolhelp32Snapshot" => u32::MAX,
        "Process32First" | "Process32Next" | "ReadProcessMemory" => {
            ctx.shared.borrow_mut().last_error = 18; // ERROR_NO_MORE_FILES
            0
        }
        "SetProcessWorkingSetSize" => 1,
        // No event log. (Services: `services`.)
        "RegisterEventSourceW" | "RegisterEventSourceA" => 0x5E0,
        // (key, information, descriptor): its DACL is kept on the key, and
        // holds every token's access to it and below it (#421, #538).
        "RegSetKeySecurity" => {
            use crate::win32::security::api;
            let key = api::handle_object(ctx, args[0], api::SE_REGISTRY_KEY);
            // (The descriptor whole, #2028; none: 87 whatever the key, #2209.)
            if arg(2) == 0 { 87 } else { crate::win32::registry::notify::security_set(args[0], api::set_from_descriptor(ctx, memory, key, args[1], arg(2))) }
        }
        // (key, information, descriptor buffer, &its length): the
        // self-relative descriptor GetSecurityInfo would give (#452); too
        // small a buffer, ERROR_INSUFFICIENT_BUFFER and the size.
        "RegGetKeySecurity" => {
            use crate::win32::security::api;
            let Some(key) = api::handle_object(ctx, args[0], api::SE_REGISTRY_KEY).filter(|_| !crate::win32::registry::is_deleted(args[0])) else {
                return Some(ApiOutcome::new(crate::win32::registry::no_key(args[0]), count)); // ERROR_INVALID_HANDLE, a deleted key's ERROR_KEY_DELETED (#2209)
            };
            let bytes = api::shown_descriptor(ctx, Some(&key), args[1]);
            // (The buffer and its length whole, #2028.)
            let room = memory.read_u32_at(arg(3)).unwrap_or(0);
            let _ = memory.write_u32_at(arg(3), bytes.len() as u32);
            if room < bytes.len() as u32 || arg(2) == 0 {
                122 // ERROR_INSUFFICIENT_BUFFER
            } else {
                let _ = memory.write_bytes_at(arg(2), &bytes);
                0
            }
        }
        // (from, to, flags) and (from, to, progress routine, its data, flags).
        "MoveFileExA" | "MoveFileWithProgressA" => {
            let (from, to) = (crate::win32::x64::whole_arg(ctx, args, 0), crate::win32::x64::whole_arg(ctx, args, 1));
            move_file(ctx, memory, from, to, if name == "MoveFileExA" { args[2] } else { args[4] })
        }
        "EnumResourceTypesA" => 1,
        // Drive C: (and D:).
        "GetLogicalDriveStringsA" => {
            let list = crate::win32::crt::drive_strings();
            if args[0] as usize >= list.len() {
                let _ = memory.write_bytes_at(arg(1), &list);
            }
            (list.len() - 1) as u32
        }
        "SetGraphicsMode" => crate::win32::nt6::set_graphics_mode(ctx, args[0], args[1]) as u32,
        // (name, buffer, characters): a drive's volume device (#1410).
        "QueryDosDeviceA" | "QueryDosDeviceW" => crate::win32::crt::query_dos_device(ctx, memory, arg(0), arg(1), args[2], name.ends_with('W')),
        "GetExitCodeThread" => {
            let _ = memory.write_u32_at(arg(1), 0);
            1
        }
        "OpenFileMappingA" | "OpenFileMappingW" => {
            ctx.shared.borrow_mut().last_error = 2;
            0
        }
        "OpenFile" => {
            // OpenFile(path, OFSTRUCT*, style): OFSTRUCT { cBytes, fFixedDisk,
            // nErrCode, reserved[4], szPathName[128] }.
            const OF_EXIST: u32 = 0x4000;
            const OF_CREATE: u32 = 0x1000;
            let path = crate::win32::crt::read_path_at(ctx, memory, arg(0));
            let full = crate::win32::crt::absolute(ctx, &path);
            if arg(1) != 0 {
                let mut record = vec![0u8; 136];
                record[0] = 136;
                record[1] = 1;
                let full = crate::win32::crt::path_out(ctx, memory, &full);
                let length = full.len().min(127);
                record[8..8 + length].copy_from_slice(&full[..length]);
                let _ = memory.write_bytes_at(arg(1), &record);
            }
            let exists = crate::win32::crt::host_path_in(ctx, &path).is_some_and(|host| host.exists());
            if args[2] & OF_EXIST != 0 {
                if exists { 1 } else { u32::MAX }
            } else {
                let access = match args[2] & 3 {
                    0 => 0x8000_0000,
                    1 => 0x4000_0000,
                    _ => 0xC000_0000,
                };
                let disposition = if args[2] & OF_CREATE != 0 { 2 } else { 3 };
                let temp = ctx.shared.borrow_mut().heap.alloc(path.len() as u32 + 1).unwrap_or(0);
                let _ = memory.write_bytes(temp, &[path.as_slice(), &[0]].concat());
                let handle = call(ctx, memory, "KERNEL32.dll", "CreateFileA", &[temp, access, 3, 0, disposition, 0x80, 0]);
                ctx.shared.borrow_mut().heap.free(temp);
                handle
            }
        }
        "CoFileTimeNow" => call(ctx, memory, "KERNEL32.dll", "GetSystemTimeAsFileTime", &args[..1]),
        "ExpandEnvironmentStringsA" | "ExpandEnvironmentStringsW" => {
            let wide = name.ends_with('W');
            // (A W caller's text whole: a path under a user's folder
            // keeps its name, #706.)
            if wide {
                let source = String::from_utf16_lossy(&unicode::read_wstr_at(memory, arg(0)));
                let mut units: Vec<u16> = crate::win32::env::expand(ctx, &source).encode_utf16().collect();
                units.push(0);
                let needed = units.len() as u32;
                if arg(1) != 0 && args[2] >= needed {
                    unicode::write_wide_at(memory, arg(1), &units, false);
                }
                return Some(ApiOutcome::new(needed, count));
            }
            let source = crate::win32::read_cstr_at(memory, arg(0));
            let mut text = expand_environment(ctx, memory, &source);
            text.push(0);
            let needed = text.len() as u32;
            if arg(1) != 0 && args[2] >= needed {
                if wide {
                    unreachable!("a W caller's text is expanded above");
                } else {
                    let _ = memory.write_bytes_at(arg(1), &text);
                }
            }
            needed
        }
        "GetStringTypeExW" => call(ctx, memory, "KERNEL32.dll", "GetStringTypeW", &args[1..5]),
        "SleepEx" => {
            call(ctx, memory, "KERNEL32.dll", "Sleep", &args[..1]);
            0
        }
        "WaitForMultipleObjectsEx" => 0,
        // (handle, code, in, in size, out, out size, &returned, overlapped).
        // Reparse points' FSCTLs (#1680). Any other code fails: on a file or
        // folder (`device_io_tests`, #1926; Git's readlink asks every file
        // it stats) FSCTL_GET_REPARSE_POINT with no out buffer
        // ERROR_INVALID_USER_BUFFER, of one that is no reparse point
        // ERROR_NOT_A_REPARSE_POINT, any other code ERROR_INVALID_FUNCTION;
        // *returned untouched.
        "DeviceIoControl" => {
            let file = ctx.shared.borrow().file_paths.contains_key(&args[0]);
            if file && args[1] == 0x0009_00A8 && arg(4) == 0 {
                ctx.shared.borrow_mut().last_error = 1784;
                0
            } else if let Some(answer) = crate::win32::ntfile::symlink::device_io_control(ctx, memory, &crate::win32::x64::whole_args(ctx, args)) {
                answer
            } else {
                if file {
                    ctx.shared.borrow_mut().last_error = if args[1] == 0x0009_00A8 { 4390 } else { 1 };
                }
                0
            }
        }
        "FileTimeToDosDateTime" => {
            // (FILETIME*, &date, &time)
            let low = memory.read_u32_at(arg(0)).unwrap_or(0) as u64;
            let high = memory.read_u32_at(arg(0) + 4).unwrap_or(0) as u64;
            let seconds = ((high << 32 | low) / 10_000_000).saturating_sub(11_644_473_600) as i64;
            let days = seconds.div_euclid(86_400);
            let rest = seconds.rem_euclid(86_400);
            // Civil date from days since 1970 (Howard Hinnant's algorithm).
            let z = days + 719_468;
            let era = z.div_euclid(146_097);
            let doe = z - era * 146_097;
            let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
            let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
            let mp = (5 * doy + 2) / 153;
            let day = doy - (153 * mp + 2) / 5 + 1;
            let month = if mp < 10 { mp + 3 } else { mp - 9 };
            let year = yoe + era * 400 + i64::from(month <= 2);
            if year < 1980 {
                return Some(ApiOutcome::new(0, count));
            }
            let date = ((year - 1980) << 9 | month << 5 | day) as u32;
            let time = ((rest / 3600) << 11 | (rest / 60 % 60) << 5 | (rest % 60) / 2) as u32;
            let _ = memory.write_bytes_at(arg(1), &(date as u16).to_le_bytes());
            let _ = memory.write_bytes_at(arg(2), &(time as u16).to_le_bytes());
            1
        }
        // (address, bytes): a view of a file's writes, to it (#1369).
        "FlushViewOfFile" => match crate::win32::mapped_file::flush(ctx, memory, args[0], args[1]) {
            Ok(()) => 1,
            Err(code) => {
                ctx.shared.borrow_mut().last_error = code;
                0
            }
        },
        "GetComputerNameA" => {
            let name = crate::win32::netcfg::computer_name();
            let capacity = memory.read_u32_at(arg(1)).unwrap_or(0) as usize;
            if capacity <= name.len() {
                let _ = memory.write_u32_at(arg(1), name.len() as u32 + 1);
                ctx.shared.borrow_mut().last_error = 111; // ERROR_BUFFER_OVERFLOW
                0
            } else {
                let _ = memory.write_bytes_at(arg(0), &[name.as_bytes(), &[0]].concat());
                let _ = memory.write_u32_at(arg(1), name.len() as u32);
                1
            }
        }
        // No cryptographic providers.
        "CryptReleaseContext" => 1,
        "EnumServicesStatusA" | "CryptGetProvParam" | "CryptSetProvParam" => 0,
        "CryptAcquireContextA" => {
            // (HCRYPTPROV is a ULONG_PTR: 8 bytes in a 64-bit program.)
            let _ = memory.write_ptr_at(arg(0), 0);
            ctx.shared.borrow_mut().last_error = 0x8009_0016; // NTE_BAD_KEYSET
            0
        }
        // ── ADVAPI32 ──
        // An absolute SECURITY_DESCRIPTOR: revision 1, no control bits,
        // no owner, group, SACL or DACL (20 bytes; 40 with 8-byte
        // pointers). What a program builds before SetServiceObjectSecurity
        // or CreateEvent with attributes; it has to be in memory.
        "InitializeSecurityDescriptor" => {
            if args[1] != 1 {
                ctx.shared.borrow_mut().last_error = 1338; // ERROR_INVALID_SECURITY_DESCR
                return Some(ApiOutcome::new(0, count));
            }
            let size = if memory.ptr_size() == 8 { 40 } else { 20 };
            let mut bytes = vec![0u8; size];
            bytes[0] = 1;
            let _ = memory.write_bytes_at(arg(0), &bytes);
            1
        }
        // (descriptor, present, DACL, defaulted)
        "SetSecurityDescriptorDacl" => {
            let ptr64 = memory.ptr_size() == 8;
            let head = memory.read_bytes_at(arg(0), 4).unwrap_or_default();
            if head.first() != Some(&1) || head[3] & 0x80 != 0 {
                // Not initialised, or self-relative.
                ctx.shared.borrow_mut().last_error = 1338;
                return Some(ApiOutcome::new(0, count));
            }
            let mut control = u16::from_le_bytes([head[2], head[3]]) & !(0x0004 | 0x0008);
            let dacl = if args[1] != 0 {
                control |= 0x0004; // SE_DACL_PRESENT
                if args[3] != 0 {
                    control |= 0x0008; // SE_DACL_DEFAULTED
                }
                // (The ACL's address whole: a 64-bit program's may be
                // above 4 GiB.)
                arg(2)
            } else {
                0
            };
            let _ = memory.write_bytes_at(arg(0) + 2, &control.to_le_bytes());
            let _ = memory.write_ptr_at(arg(0) + if ptr64 { 32 } else { 16 }, dacl);
            1
        }
        "FormatMessageA" => format_message(ctx, memory, args, false),
        "GetThreadLocale" => 0x0409,
        "SetThreadLocale" => 1,
        "IsBadCodePtr" => 0,
        "GetSystemInfo" | "GetNativeSystemInfo" => {
            // SYSTEM_INFO in the process's layout: a Pentium for 32-bit
            // programs, an x64 processor for 64-bit ones, and for the
            // machine itself (GetNativeSystemInfo) as WOW64 programs see it.
            let wow64 = name == "GetNativeSystemInfo" && ctx.shared.borrow().needs_nt;
            let (mut architecture, mut kind, mut level) = if memory.ptr_size() == 8 || wow64 { (9, 8664, 6) } else { (0, 586, 5) };
            let mut revision = 0;
            // On an ARM64 machine as Windows on ARM tells each program
            // (testdata/arch1339-windows.txt): an x86 one of the emulated
            // processor, even by GetNativeSystemInfo, whose machine is x64
            // then; an x64 one of its emulated processor; an ARM64 one of
            // the machine's. On an x64 machine every program for Windows
            // NT of the machine's processor, from its CPUID (#1346).
            if let Some(told) = crate::win32::processor::system_info(&ctx.shared.borrow(), wow64) {
                [architecture, kind, level, revision] = told;
            }
            // lpMaximumApplicationAddress: 4 GiB for a large-address-aware
            // 32-bit process, as under WOW64 (#250).
            let top = if memory.ptr_size() == 4 && ctx.shared.borrow().large_address_aware { 0xFFFE_FFFF } else { 0x7FFE_FFFF };
            // The processors the program's threads run on (#468).
            let processors = crate::win32::processor_count(ctx, memory.ptr_size() == 8);
            let mask = crate::win32::processor_mask(processors);
            let values = [architecture, 0, 0x1000, 0x1_0000, top, mask as u32, processors, kind, 0x1_0000, level, revision];
            // (At its whole address: a 64-bit program's may be above 4 GiB.)
            let info = crate::win32::x64::whole_arg(ctx, args, 0);
            crate::win32::x64::write_struct_at(memory, &crate::win32::x64::SYSTEM_INFO, info, &values);
            if memory.ptr_size() == 8 && info != 0 {
                // lpMaximumApplicationAddress of a 64-bit process: 128 TiB
                // less 64 KiB, as Windows gives (testdata/arch1339-windows.txt;
                // it was a 32-bit process's 0x7FFEFFFF, #1983).
                let _ = memory.write_bytes_at(info + 16, &0x7FFF_FFFE_FFFFu64.to_le_bytes());
                // dwActiveProcessorMask is a DWORD_PTR: all 64 bits.
                let _ = memory.write_bytes_at(info + 24, &mask.to_le_bytes());
            }
            0
        }
        "GetStringTypeExA" => call(ctx, memory, "KERNEL32.dll", "GetStringTypeA", args),
        // FindResourceEx(module, type, name, language)
        "FindResourceExA" => crate::win32::x64::as_call(ctx, &[arg(0), arg(2), arg(1)], || call(ctx, memory, "KERNEL32.dll", "FindResourceA", &[args[0], args[2], args[1]])),
        "EnumResourceLanguagesA" | "EnumResourceLanguagesW" => 0,

        // ── USER32 ──
        "CharNextExA" => {
            // (The pointer in and back whole, #2028.)
            let byte = memory.read_bytes_at(arg(1), 1).unwrap_or_default();
            crate::win32::x64::give_back(ctx, if byte.first().copied().unwrap_or(0) == 0 { arg(1) } else { arg(1) + 1 })
        }
        // CharPrevExA(code page, start, current, flags): single-byte text.
        "CharPrevExA" => crate::win32::x64::give_back(ctx, if arg(2) > arg(1) { arg(2) - 1 } else { arg(1) }),
        // An enhanced 101/102-key keyboard with 12 function keys.
        "GetKeyboardType" => match args[0] {
            0 => 4,
            1 => 0,
            _ => 12,
        },
        "ExcludeUpdateRgn" => 1, // NULLREGION
        // (The procedure and the parent are no words, #2261.)
        "GetWindowWord" if crate::win32::user::long_index::no_word(args[1]) => {
            ctx.shared.borrow_mut().last_error = crate::win32::user::long_index::ERROR_INVALID_INDEX;
            0
        }
        "GetWindowWord" => call(ctx, memory, "USER32.dll", "GetWindowLongA", &args[..2]) & 0xFFFF,
        "SetWindowWord" => {
            let old = call(ctx, memory, "USER32.dll", "GetWindowLongA", &args[..2]);
            call(ctx, memory, "USER32.dll", "SetWindowLongA", &[args[0], args[1], (old & 0xFFFF_0000) | (args[2] & 0xFFFF)]);
            old & 0xFFFF
        }
        "DdeFreeDataHandle" | "DdeUnaccessData" => 1,
        "DdeAccessData" | "DdeGetLastError" => 0,
        // (The other WNet functions are the redirector's, #479:
        // `otw-win32-net`'s `smb::wnet`.)
        "WNetConnectionDialog" => 1223, // ERROR_CANCELLED
        // LZ32 on uncompressed files: plain file handles.
        "LZOpenFileA" => call(ctx, memory, "KERNEL32.dll", "OpenFile", &args[..3]),
        "LZClose" => call(ctx, memory, "KERNEL32.dll", "CloseHandle", &args[..1]),
        "LZCopy" => {
            let buffer = ctx.shared.borrow_mut().heap.alloc(0x10000 + 4).unwrap_or(0);
            let read = buffer + 0x10000;
            let mut total = 0u32;
            loop {
                let _ = memory.write_u32(read, 0);
                call(ctx, memory, "KERNEL32.dll", "ReadFile", &[args[0], buffer, 0x10000, read, 0]); // guard: values (the file handle; OTW's buffer)
                let count = memory.read_u32(read).unwrap_or(0);
                if count == 0 {
                    break;
                }
                call(ctx, memory, "KERNEL32.dll", "WriteFile", &[args[1], buffer, count, read, 0]); // guard: values (the file handle; OTW's buffer)
                total += count;
            }
            ctx.shared.borrow_mut().heap.free(buffer);
            total
        }
        "GetQueueStatus" => crate::win32::user::queuestatus::get_queue_status(ctx, memory, args[0]),
        // Qt's OpenGL setup asks for the window of the DC GetDC gave it
        // and gives up on NULL (Audacity 4, #1851).
        "WindowFromDC" => crate::win32::gdi::window_from_dc(&ctx.shared.borrow(), args[0]),
        "ValidateRgn" => call(ctx, memory, "USER32.dll", "ValidateRect", &[args[0], 0]), // guard: values (the window)
        "ScrollDC" => {
            if arg(6) != 0 {
                let _ = memory.write_bytes_at(arg(6), &[0; 16]);
            }
            1
        }
        // (virtual key, scan code, key state, &char, flags[, layout]): the
        // key's character in the program's layout (ToAsciiEx: the one
        // given) as a byte of the system's ANSI code page, as Windows
        // converts it; -1 for a dead key, its accent written, and the
        // next key composed with it (#694).
        "ToAscii" | "ToAsciiEx" => {
            let Some(state) = (arg(2) != 0).then(|| memory.read_bytes_at(arg(2), 256)).flatten() else {
                return Some(ApiOutcome::new(0, count));
            };
            let hkl = if name == "ToAsciiEx" && args[5] != 0 { args[5] } else { crate::win32::kbdapi::layout(ctx) };
            let (units, result) = crate::win32::kbdapi::translate_for(ctx, hkl, args[0], args[1], &state, args[4]);
            if !units.is_empty() && arg(3) != 0 {
                let mut bytes: Vec<u8> = units.iter().take(2).map(|&u| unicode::wide_to_ansi(&[u]).first().copied().unwrap_or(b'?')).collect();
                if bytes.len() < 2 {
                    bytes.push(0);
                }
                let _ = memory.write_bytes_at(arg(3), &bytes);
            }
            result as u32
        }
        // (virtual key, scan code, key state, buffer, its length in
        // characters, flags[, layout]): Firefox asks each key's character
        // this way.
        // In the program's layout (ToUnicodeEx: the one given): -1 for a
        // dead key, its accent written; the next key composed with it.
        "ToUnicode" | "ToUnicodeEx" => {
            let Some(state) = (arg(2) != 0).then(|| memory.read_bytes_at(arg(2), 256)).flatten() else {
                return Some(ApiOutcome::new(0, count));
            };
            if args[4] == 0 || arg(3) == 0 {
                return Some(ApiOutcome::new(0, count));
            }
            let hkl = if name == "ToUnicodeEx" && args[6] != 0 { args[6] } else { crate::win32::kbdapi::layout(ctx) };
            let (mut units, result) = crate::win32::kbdapi::translate_for(ctx, hkl, args[0], args[1], &state, args[5]);
            units.truncate(args[4] as usize);
            if units.len() < args[4] as usize {
                units.push(0);
            }
            let bytes: Vec<u8> = units.iter().flat_map(|u| u.to_le_bytes()).collect();
            let _ = memory.write_bytes_at(arg(3), &bytes);
            result as u32
        }
        "BroadcastSystemMessage" => 1,
        "CharToOemW" => {
            // In the OEM code page, best fits and '_' as Windows (#787, #781).
            let text = unicode::wide_to_oem(&unicode::read_wstr_at(memory, arg(0)));
            let _ = memory.write_bytes_at(arg(1), &[text.as_slice(), &[0]].concat());
            1
        }
        "OemToCharW" => {
            let text = crate::win32::read_cstr_at(memory, arg(0));
            // (The control bytes as the characters they are drawn as, #826.)
            unicode::write_wide_at(memory, arg(1), &unicode::oem_to_wide(&text), true);
            1
        }
        "RegisterClipboardFormatW" => {
            let text = unicode::wide_to_ansi(&unicode::read_wstr_at(memory, arg(0)));
            let temp = ctx.shared.borrow_mut().heap.alloc(text.len() as u32 + 1).unwrap_or(0);
            let _ = memory.write_bytes(temp, &[text.as_slice(), &[0]].concat());
            // (As a call of OTW's own: the A handler takes its one argument
            // whole, and the program's has as many.)
            let format = crate::win32::x64::as_call(ctx, &[u64::from(temp)], || call(ctx, memory, "USER32.dll", "RegisterClipboardFormatA", &[temp]));
            ctx.shared.borrow_mut().heap.free(temp);
            format
        }
        "IsWindowUnicode" => is_window_unicode(ctx, args[0]) as u32,
        "GetMenuDefaultItem" => u32::MAX,
        "SetMenuContextHelpId" => 1,
        // The key of a character in the program's layout.
        "VkKeyScanA" | "VkKeyScanW" => {
            let c = if name == "VkKeyScanA" { crate::win32::unicode::ansi_to_string(&[args[0] as u8]).chars().next().map_or(0, |c| c as u32) } else { args[0] & 0xFFFF };
            crate::win32::kbdapi::vk_key_scan(c, crate::win32::kbdapi::layout(ctx))
        }
        "MessageBoxIndirectA" | "MessageBoxIndirectW" => {
            // As MessageBoxA or MessageBoxW (a Unicode box for the W one).
            let wide = name.ends_with('W');
            let (owner, text, caption, style) = message_box_params(memory, arg(0), wide);
            crate::win32::controls::message_box_wide(ctx, memory, owner, &text, &caption, style, wide)
        }
        "LookupIconIdFromDirectoryEx" => {
            // (GRPICONDIR*, icon, cx, cy, flags): the entry Windows draws
            // at that size (`icon::best_image`); 0 asks for the system's.
            let count = u16::from_le_bytes(memory.read_bytes_at(arg(0) + 4, 2).map(|b| [b[0], b[1]]).unwrap_or([0, 0])) as u32;
            let (cx, cy) = (if args[2] == 0 { 32 } else { args[2] as i32 }, if args[3] == 0 { 32 } else { args[3] as i32 });
            let entries: Vec<[u8; 14]> = (0..count.min(256)).map(|index| memory.read_bytes_at(arg(0) + 6 + u64::from(index) * 14, 14).and_then(|b| b.try_into().ok()).unwrap_or([0; 14])).collect();
            let side = |n: u8| if n == 0 { 256 } else { n as i32 };
            let sizes: Vec<(i32, i32, u32)> = entries.iter().map(|e| (side(e[0]), side(e[1]), u16::from_le_bytes([e[6], e[7]]) as u32)).collect();
            crate::win32::icon::best_image(&sizes, cx, cy).map_or(0, |best| u16::from_le_bytes([entries[best][12], entries[best][13]]) as u32)
        }
        "CreateIconFromResource" | "CreateIconFromResourceEx" => {
            let (cx, cy) = if name == "CreateIconFromResourceEx" { (args[4] as i32, args[5] as i32) } else { (0, 0) };
            let flags = if name == "CreateIconFromResourceEx" { args[6] } else { 0 };
            // A cursor's image (fIcon FALSE) has its hotspot, two WORDs,
            // in front of the DIB.
            let (bits, size) = if args[2] == 0 { (arg(0).wrapping_add(4), args[1].saturating_sub(4)) } else { (arg(0), args[1]) };
            let handle = icon_from_resource(ctx, memory, bits, size, (cx, cy), flags);
            // A cursor shows its image with its hot spot when set (#709);
            // GetIconInfo gives it (icon2106.c).
            if handle != 0 && args[2] == 0 {
                let hot = memory.read_bytes_at(arg(0), 4).map_or((0, 0), |h| (u16::from_le_bytes([h[0], h[1]]) as i32, u16::from_le_bytes([h[2], h[3]]) as i32));
                let image = memory.read_bytes_at(bits, size.min(0x40_0000) as usize).and_then(|dib| crate::win32::cursor::PointerImage::from_cursor_dib(&dib, hot));
                if let Some(image) = image {
                    crate::win32::user::remember_cursor_image(ctx, handle, image);
                }
                if let Some(planes) = crate::win32::user::icon_planes::icon_planes(ctx, handle) {
                    let planes = crate::win32::user::icon_planes::IconPlanes { hot: Some(hot), ..(*planes).clone() };
                    crate::win32::user::icon_planes::remember_icon_planes(ctx, handle, planes);
                }
            }
            handle
        }
        "WaitForInputIdle" => crate::win32::procs::input_idle::wait_for_input_idle(ctx, memory, arg(0) as u32, arg(1) as u32),
        "DdeInitializeA" | "DdeInitializeW" => {
            let _ = memory.write_u32_at(arg(0), 1);
            0 // DMLERR_NO_ERROR
        }
        "DdeCreateStringHandleA" | "DdeCreateStringHandleW" => 1,
        "DdeFreeStringHandle" | "DdeDisconnect" | "DdeUninitialize" => 1,
        "DdeConnect" | "DdeClientTransaction" | "DdeCreateDataHandle" | "DdeGetData"
        | "DdeNameService" | "DdeQueryStringA" | "DdeQueryStringW" => 0,
        "SendMessageTimeoutA" | "SendMessageTimeoutW" => {
            // (window, message, wParam, lParam, flags, timeout, &result),
            // to a window of the caller's own thread (another thread's:
            // `user::send_timeout_across_threads`): carried out at once.
            // No such window: 0, ERROR_INVALID_WINDOW_HANDLE and a
            // result of 0, as on Windows (#846).
            if args[0] != 0xFFFF && !crate::win32::user::is_window(ctx, args[0]) {
                crate::win32::user::write_send_result_at(memory, arg(6), 0);
                ctx.shared.borrow_mut().last_error = 1400;
                return Some(ApiOutcome::new(0, 7));
            }
            let send = if name.ends_with('W') { "SendMessageW" } else { "SendMessageA" };
            // EM_GETSEL, CB_GETEDITSEL and SBM_GETRANGE: the window gets
            // two DWORDs of the system's next to each other, whether the
            // sender gave one, both or none, and the sender's get what it
            // wrote there (SendMessage gives it the sender's as they are:
            // edit1606.c rounds h1608 and i1678, #1608, #1678).
            let (window, message) = (args[0], args[1]);
            let result = if crate::win32::user::gets_two_dwords(message) {
                crate::win32::user::through_two_dwords(ctx, memory, (args[2], args[3]), |memory, wparam, lparam| call(ctx, memory, "USER32.dll", send, &[window, message, wparam, lparam]), || true)
            } else {
                call(ctx, memory, "USER32.dll", send, &args[..4])
            };
            // A DWORD_PTR: the procedure's result whole (#839).
            let whole = if memory.ptr_size() == 8 { crate::win32::x64::result_whole(ctx, result) } else { u64::from(result) };
            crate::win32::user::write_send_result_at(memory, arg(6), whole);
            1
        }
        "ShowWindowAsync" => u32::from(call(ctx, memory, "USER32.dll", "ShowWindow", &args[..2]) != 0),
        // ChildWindowFromPointEx(parent, POINT, flags)
        "ChildWindowFromPointEx" => crate::win32::user::child_window_from_point(&ctx.shared.borrow().gui, args[0], args[1] as i32, args[2] as i32, args[3]),
        "InvalidateRgn" => call(ctx, memory, "USER32.dll", "InvalidateRect", &[args[0], 0, args[2]]), // guard: values (the window, erase)
        "GetUpdateRgn" => crate::win32::user::get_update_rgn(ctx, memory, args[0], args[1], args[2] != 0),
        "SetMenuDefaultItem" | "SetKeyboardState" => 1,
        // CopyImage(image, type, cx, cy, flags): an icon's or cursor's
        // copy is another handle that draws alike, cx x cy when given
        // (icon2106.c); LR_COPYRETURNORG the same one when its size is
        // already so, LR_COPYDELETEORG destroys the first. A bitmap: the
        // same image.
        "CopyImage" if args[1] == 1 || args[1] == 2 => {
            const LR_COPYRETURNORG: u32 = 0x4;
            const LR_COPYDELETEORG: u32 = 0x8;
            let (cx, cy) = (args[2] as i32, args[3] as i32);
            let own = crate::win32::user::icon_planes::icon_planes(ctx, args[0]).map(|planes| (planes.width, planes.height));
            let fits = own.is_some_and(|(w, h)| (cx <= 0 || cx == w) && (cy <= 0 || cy == h));
            if args[4] & LR_COPYRETURNORG != 0 && fits {
                args[0]
            } else {
                let copy = crate::win32::user::icon_planes::copy_icon(ctx, args[0], (cx, cy)).unwrap_or(args[0]);
                if copy != args[0] && args[4] & LR_COPYDELETEORG != 0 {
                    call(ctx, memory, "USER32.dll", "DestroyIcon", &[args[0]]);
                }
                copy
            }
        }
        "CopyImage" => args[0],

        // ── GDI32 ──
        "CreateBitmapIndirect" => {
            // BITMAP { type, width, height, widthBytes, planes:16, bitsPixel:16, bits }
            // (The BITMAP whole. A 64-bit program's bmBits is a pointer at
            // 24, 8-aligned after bmBitsPixel, not at 20: #2028.)
            let ptr64 = memory.ptr_size() == 8;
            let mut data = memory.read_bytes_at(arg(0), if ptr64 { 32 } else { 24 }).unwrap_or_default();
            data.resize(32, 0);
            let u32_at = |at: usize| u32::from_le_bytes([data[at], data[at + 1], data[at + 2], data[at + 3]]);
            let planes = u16::from_le_bytes([data[16], data[17]]) as u32;
            let bits = u16::from_le_bytes([data[18], data[19]]) as u32;
            if ptr64 {
                // CreateBitmap takes the bits whole too, as a call of
                // OTW's own with these arguments.
                let pixels = u64::from_le_bytes(data[24..32].try_into().unwrap_or([0; 8]));
                let values = [u32_at(4), u32_at(8), planes, bits, pixels as u32];
                let whole = [u64::from(values[0]), u64::from(values[1]), u64::from(planes), u64::from(bits), pixels];
                crate::win32::x64::as_call(ctx, &whole, || call(ctx, memory, "GDI32.dll", "CreateBitmap", &values))
            } else {
                call(ctx, memory, "GDI32.dll", "CreateBitmap", &[u32_at(4), u32_at(8), planes, bits, u32_at(20)])
            }
        }
        "GetCharWidthW" | "GetCharWidth32W" | "GetCharWidth32A" => call(ctx, memory, "GDI32.dll", "GetCharWidthA", args),
        "GetTextCharsetInfo" => {
            if arg(1) != 0 {
                let _ = memory.write_bytes_at(arg(1), &[0; 24]);
            }
            0 // ANSI_CHARSET
        }
        "TranslateCharsetInfo" => {
            // (source, CHARSETINFO*, flags): everything is Western (1252).
            let mut info = Vec::with_capacity(32);
            info.extend_from_slice(&0u32.to_le_bytes()); // ciCharset: ANSI_CHARSET
            info.extend_from_slice(&1252u32.to_le_bytes()); // ciACP
            info.extend_from_slice(&[0; 24]);
            info[8] = 1; // FONTSIGNATURE: Latin 1
            let _ = memory.write_bytes_at(arg(1), &info);
            1
        }
        "SetObjectOwner" => 1,
        "CreateDiscardableBitmap" => call(ctx, memory, "GDI32.dll", "CreateCompatibleBitmap", &args[..3]),
        "CreateScalableFontResourceA" => 0,
        "EnumObjects" => 0,
        "EnumFontsW" => {
            let filter = (arg(1) != 0).then(|| unicode::wide_to_ansi(&unicode::read_wstr_at(memory, arg(1))));
            let request = crate::win32::gdi::EnumRequest::new(crate::win32::gdi::EnumCall::Fonts, filter, 1);
            crate::win32::gdi::enum_font_families(ctx, memory, &request, args[2], arg(3), true)
        }
        "GetCharABCWidthsA" | "GetCharABCWidthsW" => {
            // (dc, first, last, ABC*): each width as the B part, an italic
            // raster font's shear added to it and taken off C (#1476).
            let (first, last) = (args[1], args[2].min(args[1] + 0xFFFF));
            let shear = crate::win32::gdi::dc_shear(ctx, args[0]) as u32;
            let widths = ctx.shared.borrow_mut().heap.alloc((last - first + 1) * 4).unwrap_or(0);
            let out = arg(3);
            let values = [args[0], first.min(255), last.min(255), widths];
            let whole: Vec<u64> = values.iter().map(|&v| u64::from(v)).collect();
            crate::win32::x64::as_call(ctx, &whole, || call(ctx, memory, "GDI32.dll", "GetCharWidthA", &values));
            for index in 0..=(last - first) {
                let width = if first + index <= 255 { memory.read_u32(widths + index * 4).unwrap_or(0) } else { 8 };
                let abc = [0u32, width + shear, shear.wrapping_neg()];
                let bytes: Vec<u8> = abc.iter().flat_map(|v| v.to_le_bytes()).collect();
                let _ = memory.write_bytes_at(out + u64::from(index) * 12, &bytes);
            }
            ctx.shared.borrow_mut().heap.free(widths);
            1
        }
        "CreateFontW" => {
            let face_at = arg(13);
            let face = unicode::wide_to_ansi(&unicode::read_wstr_at(memory, face_at));
            let temp = ctx.shared.borrow_mut().heap.alloc(face.len() as u32 + 1).unwrap_or(0);
            let _ = memory.write_bytes(temp, &[face.as_slice(), &[0]].concat());
            let mut font_args = args[..14].to_vec();
            font_args[13] = if face_at == 0 { 0 } else { temp };
            // (CreateFontA's arguments are OTW's own now: the face its temp.)
            let whole: Vec<u64> = font_args.iter().map(|&v| u64::from(v)).collect();
            let font = crate::win32::x64::as_call(ctx, &whole, || call(ctx, memory, "GDI32.dll", "CreateFontA", &font_args));
            ctx.shared.borrow_mut().heap.free(temp);
            font
        }
        "GetTextFaceW" => {
            let temp = ctx.shared.borrow_mut().heap.alloc(64).unwrap_or(0);
            let values = [args[0], 64, temp];
            let length = crate::win32::x64::as_call(ctx, &[u64::from(args[0]), 64, u64::from(temp)], || call(ctx, memory, "GDI32.dll", "GetTextFaceA", &values));
            let face = crate::win32::read_cstr(memory, temp);
            ctx.shared.borrow_mut().heap.free(temp);
            if arg(2) != 0 && args[1] > face.len() as u32 {
                unicode::write_wide_at(memory, arg(2), &unicode::ansi_to_wide(&face), true);
            }
            length
        }
        "EnumFontFamiliesW" => {
            let filter = (arg(1) != 0).then(|| unicode::wide_to_ansi(&unicode::read_wstr_at(memory, arg(1))));
            let request = crate::win32::gdi::EnumRequest::new(crate::win32::gdi::EnumCall::Families, filter, 1);
            crate::win32::gdi::enum_font_families(ctx, memory, &request, args[2], arg(3), true)
        }
        "GetCharacterPlacementA" | "GetCharacterPlacementW" => {
            // (dc, text, count, max extent, GCP_RESULTS*, flags): the extent,
            // and each character's advance in lpDx. Wide text is measured
            // as TextOutW draws it, each character in the font it is drawn
            // in (`ttfont::wide_advances`, #708).
            let wide = name.ends_with('W');
            let length = args[2].min(8192);
            let units: Vec<u16> = if wide {
                memory.read_bytes_at(arg(1), length as usize * 2).unwrap_or_default().chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect()
            } else {
                unicode::ansi_to_wide(&memory.read_bytes_at(arg(1), length as usize).unwrap_or_default())
            };
            // A line of a TrueType font, or one with a complex script (or
            // preset classes that make some of it right to left): as the
            // language pack places it (`complex_placement`), reordered
            // with GCP_REORDER, else taken as in display order already.
            // (The GCP_RESULTS and its arrays whole, #2064.)
            let results = arg(4);
            if let Some(value) = complex_placement(ctx, memory, args[0], &units, args[3] as i32, results, args[5], wide) {
                return Some(ApiOutcome::new(value, count));
            }
            let measured = crate::win32::ttfont::wide_advances(ctx, args[0], &units, wide);
            let (advances, height) = match measured {
                Some(found) => found,
                None => {
                    // The bitmap face's: each character's extent.
                    let text = unicode::wide_to_ansi(&units);
                    let temp = ctx.shared.borrow_mut().heap.alloc(text.len() as u32 + 16).unwrap_or(0);
                    let size = temp + text.len() as u32 + 4;
                    let mut advances = Vec::with_capacity(text.len());
                    let mut height = 0;
                    for &byte in &text {
                        let _ = memory.write_bytes(temp, &[byte]);
                        call(ctx, memory, "GDI32.dll", "GetTextExtentPoint32A", &[args[0], temp, 1, size]); // guard: values (the DC; OTW's temps)
                        advances.push(memory.read_u32(size).unwrap_or(0) as i32);
                        height = memory.read_u32(size + 4).unwrap_or(0) as i32;
                    }
                    if text.is_empty() {
                        // (The font's height: the extent API's of "" is 0, #1405.)
                        height = crate::win32::gdi::text_extent(ctx, args[0], b"").1;
                    }
                    ctx.shared.borrow_mut().heap.free(temp);
                    (advances, height)
                }
            };
            let mut placement = character_placement(&advances, args[3] as i32, args[5]);
            if args[5] & GCP_JUSTIFY != 0 && args[5] & GCP_MAXEXTENT != 0 {
                justify_placement(&mut placement, &units, args[3] as i32);
            }
            if results != 0 {
                placement.write(memory, results);
                // The string as it is (in display order already), each
                // character where it was.
                let view = crate::win32::x64::View::new_at(memory, &GCP_RESULTS, results);
                let (out, order) = (view.get(memory, 1), view.get(memory, 2));
                let kept = &units[..placement.fit.min(units.len())];
                write_out_string(memory, out, kept, wide);
                if order != 0 {
                    let _ = memory.write_bytes_at(order, &(0..kept.len() as u32).flat_map(|v| v.to_le_bytes()).collect::<Vec<u8>>());
                }
            }
            ((height as u32) << 16) | (placement.width as u32 & 0xFFFF)
        }
        _ => return None,
    };
    Some(ApiOutcome::new(value, count))
}

/// GCP_MAXEXTENT: GetCharacterPlacement stops at the characters that fit
/// nMaxExtent.
pub const GCP_MAXEXTENT: u32 = 0x0010_0000;
/// GCP_REORDER: the string is reordered for display; GCP_GLYPHSHAPE and
/// GCP_LIGATE: its glyphs are shaped (joining forms, ligatures).
pub const GCP_REORDER: u32 = 0x0002;
pub const GCP_GLYPHSHAPE: u32 = 0x0010;
pub const GCP_LIGATE: u32 = 0x0020;
/// GCP_DIACRITIC: combining marks keep their widths (without it they are
/// zero-width characters).
pub const GCP_DIACRITIC: u32 = 0x0100;
/// GCP_JUSTIFY (with GCP_MAXEXTENT): lpDx widened to nMaxExtent.
pub const GCP_JUSTIFY: u32 = 0x0001_0000;
/// GCP_KASHIDA (with GCP_JUSTIFY and GCP_GLYPHSHAPE): Arabic widened by
/// kashida glyphs.
pub const GCP_KASHIDA: u32 = 0x0400;
/// GCP_CLASSIN: lpClass holds preset classes.
pub const GCP_CLASSIN: u32 = 0x0008_0000;
/// GCP_DISPLAYZWG, GCP_NUMERICOVERRIDE, GCP_NEUTRALOVERRIDE and
/// GCP_NUMERICSLOCAL: Uniscribe's fDisplayZWG, fNumericOverride,
/// fNeutralOverride and fDigitSubstitute (`gcp_shaping`);
/// GCP_SYMSWAPOFF changes nothing.
pub const GCP_DISPLAYZWG: u32 = 0x0040_0000;
pub const GCP_SYMSWAPOFF: u32 = 0x0080_0000;
pub const GCP_NUMERICOVERRIDE: u32 = 0x0100_0000;
pub const GCP_NEUTRALOVERRIDE: u32 = 0x0200_0000;
pub const GCP_NUMERICSLOCAL: u32 = 0x0800_0000;

/// GCP_RESULTS' lpOutString: the characters (an A function's in the
/// code page).
fn write_out_string(memory: &mut dyn GuestMemory, at: u64, units: &[u16], wide: bool) {
    if at == 0 {
        return;
    }
    if wide {
        let _ = memory.write_bytes_at(at, &units.iter().flat_map(|u| u.to_le_bytes()).collect::<Vec<u8>>());
    } else {
        let _ = memory.write_bytes_at(at, &unicode::wide_to_ansi(units));
    }
}

/// GetCharacterPlacement's flags as Uniscribe's SCRIPT_CONTROL and
/// SCRIPT_STATE bits: GCP_NEUTRALOVERRIDE fNeutralOverride (21),
/// GCP_NUMERICOVERRIDE fNumericOverride (22), GCP_DISPLAYZWG
/// fDisplayZWG (10; GCP_SYMSWAPOFF is not fInhibitSymSwap: measured),
/// GCP_NUMERICSLOCAL fDigitSubstitute (8) with fContextDigits (16): the
/// digits in the script of the text before them.
pub fn gcp_shaping(flags: u32) -> (u32, u16) {
    let mut control = 0u32;
    let mut state = 0u16;
    if flags & GCP_NEUTRALOVERRIDE != 0 {
        control |= 1 << 21;
    }
    if flags & GCP_NUMERICOVERRIDE != 0 {
        control |= 1 << 22;
    }
    if flags & GCP_NUMERICSLOCAL != 0 {
        control |= 1 << 16;
        state |= 1 << 8;
    }
    if flags & GCP_DISPLAYZWG != 0 {
        state |= 1 << 10;
    }
    (control, state)
}

/// GCPGLYPH_LINKBEFORE (0x8000) and GCPGLYPH_LINKAFTER (0x4000) of
/// lpGlyphs[0] as SCRIPT_CONTROL's fLinkStringBefore (bit 19) and
/// fLinkStringAfter (20).
pub fn gcp_links(first_glyph: u16) -> u32 {
    (u32::from(first_glyph & 0x8000 != 0) << 19) | (u32::from(first_glyph & 0x4000 != 0) << 20)
}

/// A line GetCharacterPlacement places: shaped, the code unit of the
/// caller's string each of its (logical) code units is, and the
/// caller's units' widths in the caller's order.
pub struct Placed {
    pub line: crate::win32::lpk::Line,
    /// The text shaped: the caller's, or (without GCP_REORDER, the
    /// caller's text in display order) that text in logical order.
    pub logical: Vec<u16>,
    /// For each code unit of `logical`, the caller's code unit.
    pub from: Vec<usize>,
}

impl Placed {
    /// The caller's units' logical widths, in the caller's order.
    pub fn input_widths(&self) -> Vec<i32> {
        let mut out = vec![0; self.from.len()];
        for (k, &i) in self.from.iter().enumerate() {
            out[i] = self.line.widths.get(k).copied().unwrap_or(0);
        }
        out
    }
}

/// The text GetCharacterPlacement shapes and where each of its units
/// came from. With GCP_REORDER the caller's string is logical. Without
/// it the string is "in display order already" (Microsoft's
/// GetCharacterPlacement: "the result that gets put into lpOutString in
/// one call ... is the input string of a second call"): its
/// right-to-left runs (by the levels `shape` gives the string read as
/// logical) are turned back into logical order (UAX #9's L2, which
/// undoes itself for these levels) and shaped so, so that the glyphs come
/// out in the caller's order, joined as they read. `shape` is given the
/// text and, for the logical order, where each unit came from.
pub fn placed_text(units: &[u16], reorder: bool, shape: impl Fn(&[u16], Option<&[usize]>) -> Option<crate::win32::lpk::Line>) -> Option<Placed> {
    let first = shape(units, None)?;
    if reorder || first.levels.iter().all(|l| l % 2 == 0) {
        return Some(Placed { line: first, logical: units.to_vec(), from: (0..units.len()).collect() });
    }
    let from = crate::win32::lpk::visual_units(units, &first.levels);
    let logical: Vec<u16> = from.iter().map(|&i| units[i]).collect();
    let line = shape(&logical, Some(&from))?;
    Some(Placed { line, logical, from })
}

/// GetCharacterPlacement as Windows' language pack answers it: the line
/// shaped as ExtTextOut draws it on the DC. On a TrueType font every
/// line is (Windows gives "abc" its glyphs and classes, and "office" in
/// DejaVu Sans its ffi ligature, #833); on a bitmap face a wide line is
/// the face's own characters in display order, the others blank
/// (`raster_placement`, #852), and an ANSI one with a complex script
/// (`lpk::needs_shaping`, or preset classes that reorder it) is shaped
/// in the face's TrueType fallback (`gdi::mixed::line_on_dc`). The
/// paragraph is right to left with the DC's TA_RTLREADING; with
/// GCP_CLASSIN the preset classes are given to the bidi algorithm (and
/// kept in lpClass); without GCP_REORDER the string is taken as in
/// display order (`placed_text`: lpOutString is the string); it is cut
/// at nMaxExtent with GCP_MAXEXTENT and shaped again; with GCP_JUSTIFY
/// widened to it (`Line::justify`, a space that ends it kept and
/// counted); then every array of GCP_RESULTS asked for
/// (`lpk::placement`), nGlyphs and nMaxFit. None when nothing shapes
/// the text.
///
/// Measured on Windows 10.0.26100 (#833, runs 50312675457 and
/// 50315332375):
/// - GCP_GLYPHSHAPE, GCP_LIGATE and GCP_DIACRITIC change no array; nGlyphs
///   is the glyphs' count with GCP_GLYPHSHAPE or GCP_LIGATE, else the
///   string's length (salam: 3 glyphs written, nGlyphs 4);
/// - a character the DC's font has no glyph for is its blank glyph with
///   no width: no linked font's glyph ("a", U+65E5, "b" in Tahoma: glyphs
///   68 3 69, lpDx 13 0 13, where GetTextExtentPoint32W gives 50);
/// - lpGlyphs[0]'s ligature limit changes nothing;
/// - GCP_KASHIDA with GCP_JUSTIFY, GCP_MAXEXTENT and GCP_GLYPHSHAPE
///   (runs 50334625634 and 50470916569): kashida glyphs before the
///   glyphs at the line's kashida points, lpGlyphs and lpDx longer by
///   them and nGlyphs their count, lpOrder as without them
///   (`Line::kashida_stretch`, `lpk::insert_kashidas`).
#[allow(clippy::too_many_arguments)]
fn complex_placement(ctx: &ApiContext, memory: &mut dyn GuestMemory, hdc: u32, units: &[u16], max_extent: i32, results: u64, flags: u32, wide: bool) -> Option<u32> {
    use crate::win32::{lpk, ttfont};
    // GCP_CLASSIN: the caller's classes, 0 for a character's own.
    let class_at = if results != 0 && flags & GCP_CLASSIN != 0 { crate::win32::x64::View::new_at(memory, &GCP_RESULTS, results).get(memory, 5) } else { 0 };
    let preset: Option<Vec<u8>> = (class_at != 0).then(|| memory.read_bytes_at(class_at, units.len()).unwrap_or_default());
    let truetype = ttfont::truetype_dc(ctx, hdc);
    let align = ctx.shared.borrow().gdi.dcs.get(&hdc)?.attrs.text_align;
    let rtl = align & lpk::TA_RTLREADING != 0;
    let reorder = flags & GCP_REORDER != 0;
    let (mut control, state) = gcp_shaping(flags);
    if truetype.is_none() && wide {
        // A bitmap face: its own characters, the others blank
        // (`raster_placement`). The levels are those of the line as it
        // is drawn.
        use crate::win32::gdi::mixed;
        let (_, face) = mixed::layout_on_dc_as(ctx, hdc, &[], false)?;
        let place = |count: usize| -> lpk::Placement {
            let text = &units[..count];
            let how = lpk::Shaping { rtl, dx: None, classes: preset.as_deref().map(|p| &p[..count.min(p.len())]), control, state, force: false, hidden: None };
            let levels = mixed::line_on_dc(ctx, hdc, text, &how).map(|line| line.levels).unwrap_or_default();
            let advances = mixed::layout_on_dc_as(ctx, hdc, text, false).map(|(m, _)| m.unit_advances()).unwrap_or_default();
            let mut placement = raster_placement_in(text, &levels, &advances, reorder, &|byte| Some(face.advance(byte)));
            // GCP_CLASSIN: a preset class stays as it was.
            for (class, &given) in placement.classes.iter_mut().zip(preset.iter().flatten()) {
                if given & 0x0F != 0 {
                    *class = given & 0x0F;
                }
            }
            placement
        };
        let mut count = units.len();
        let mut placement = place(count);
        if flags & GCP_MAXEXTENT != 0 && max_extent >= 0 {
            // (The widths in the caller's order.)
            let widths: Vec<i32> = placement.order.iter().map(|&v| placement.dx[v as usize]).collect();
            let fit = character_placement(&widths, max_extent, flags).fit;
            if fit < count {
                count = fit;
                placement = place(count);
            }
            if flags & GCP_JUSTIFY != 0 {
                justify_raster(&mut placement, max_extent);
            }
        }
        write_placement(memory, results, &placement, flags, units.len(), count, wide);
        return Some(((face.cell().0 as u32) << 16) | (placement.width as u32 & 0xFFFF));
    }
    if truetype.is_none() && !lpk::needs_shaping(units) && !preset.as_deref().is_some_and(lpk::classes_reorder) {
        return None;
    }
    // lpGlyphs[0] in, with GCP_GLYPHSHAPE: GCPGLYPH_LINKBEFORE and
    // GCPGLYPH_LINKAFTER, the string joined to letters before and after
    // it (Windows, #833, run 50312675457, DejaVu Sans: a lone seen, 1377,
    // is its final form 5292 with LINKBEFORE, its initial 5293 with
    // LINKAFTER, its medial 5294 with both).
    if results != 0 && flags & GCP_GLYPHSHAPE != 0 {
        let glyphs_at = crate::win32::x64::View::new_at(memory, &GCP_RESULTS, results).get(memory, 6);
        let first = if glyphs_at != 0 { memory.read_bytes_at(glyphs_at, 2).map_or(0, |b| u16::from_le_bytes([b[0], b[1]])) } else { 0 };
        control |= gcp_links(first);
    }
    let height = match &truetype {
        Some((font, _)) => font.text_metrics().height,
        None => crate::win32::gdi::mixed::layout_on_dc_as(ctx, hdc, &[], false)?.1.cell().0,
    };
    // `text` (a piece of the caller's) shaped, its classes those of
    // `classes` (the caller's for the same units).
    let shape_one = |text: &[u16], classes: Option<&[u8]>| -> Option<lpk::Line> {
        let how = lpk::Shaping { rtl, dx: None, classes, control, state, force: truetype.is_some(), hidden: None };
        match &truetype {
            Some((font, attrs)) => {
                let linked = ttfont::link_on_dc(ctx, attrs, font, text);
                let mut line = lpk::shape_with(&linked, text, &how)?;
                own_glyphs_only(&mut line, font.glyph(0x20));
                Some(line)
            }
            None => crate::win32::gdi::mixed::line_on_dc(ctx, hdc, text, &how),
        }
    };
    // The caller's text (its first `count` units) placed.
    let place = |count: usize| -> Option<Placed> {
        placed_text(&units[..count], reorder, |t, from| {
            // The classes go with their characters.
            let classes = preset.as_ref().map(|p| -> Vec<u8> {
                match from {
                    Some(from) => from.iter().map(|&i| p.get(i).copied().unwrap_or(0)).collect(),
                    None => p.iter().take(count).copied().collect(),
                }
            });
            shape_one(t, classes.as_deref())
        })
    };
    let empty = || Placed { line: lpk::Line::default(), logical: Vec::new(), from: Vec::new() };
    let mut count = units.len();
    let mut placed = if count == 0 { empty() } else { place(count)? };
    if flags & GCP_MAXEXTENT != 0 && max_extent >= 0 {
        let fit = character_placement(&placed.input_widths(), max_extent, flags).fit;
        if fit < count {
            count = fit;
            placed = if count == 0 { empty() } else { place(count).unwrap_or_else(empty) };
        }
    }
    let text = &units[..count];
    // GCP_KASHIDA (with GCP_GLYPHSHAPE; without it the line is widened
    // as without GCP_KASHIDA, measured): kashida glyphs at the line's
    // kashida points when it is to be a kashida wider or more; else
    // GCP_JUSTIFY's spaces; with a font that has no kashida glyph,
    // ScriptJustify's sharing with no kashida.
    let mut stretch = None;
    if flags & GCP_JUSTIFY != 0 && flags & GCP_MAXEXTENT != 0 && max_extent >= 0 {
        let kashidas = truetype.as_ref().filter(|_| flags & GCP_KASHIDA != 0 && flags & GCP_GLYPHSHAPE != 0);
        let kashida = kashidas.and_then(|(font, _)| {
            let glyph = font.glyph(0x640);
            (glyph != 0).then(|| (glyph, font.advance(glyph)))
        });
        stretch = kashida.and_then(|k| Some((placed.line.kashida_stretch(&placed.logical, max_extent, k.1)?, k)));
        if kashidas.is_some() && kashida.is_none() {
            // (A font with no kashida glyph: as SSA_FIT, #946.)
            placed.line.justify_without_kashida(&placed.logical, max_extent);
        } else if stretch.is_none() {
            placed.line.justify(&placed.logical, max_extent);
        }
    }
    let mut placement = lpk::placement(&placed.line, &placed.logical, &placed.from, reorder);
    if let Some((stretch, kashida)) = &stretch {
        lpk::insert_kashidas(&mut placement, stretch, *kashida);
    }
    if !reorder {
        // Not reordered: the string as it is.
        placement.out = text.to_vec();
    }
    // GCP_CLASSIN: a preset class stays as it was; lpClass[0]'s bounds
    // (its high bits) do not: Windows writes "! shin lamed" given
    // GCPCLASS_PREBOUNDRTL as 2 2 2 2 (run 50315332375).
    if let Some(preset) = &preset {
        for (class, &given) in placement.classes.iter_mut().zip(preset) {
            if given & 0x0F != 0 {
                *class = given & 0x0F;
            }
        }
    }
    write_placement(memory, results, &placement, flags, units.len(), text.len(), wide);
    Some(((height as u32) << 16) | (placement.width as u32 & 0xFFFF))
}

/// A placement into the caller's GCP_RESULTS: every array asked for (no
/// more than nGlyphs in holds, 0: as many as there are), nGlyphs
/// (`glyph_count`) and nMaxFit.
fn write_placement(memory: &mut dyn GuestMemory, results: u64, placement: &crate::win32::lpk::Placement, flags: u32, length: usize, fit: usize, wide: bool) {
    if results == 0 {
        return;
    }
    {
        // The structure and its arrays at their whole addresses (#2064).
        let view = crate::win32::x64::View::new_at(memory, &GCP_RESULTS, results);
        let field = |memory: &mut dyn GuestMemory, k: usize| view.get(memory, k);
        // nGlyphs in: the arrays' size (0: as many as there are).
        let room = field(memory, 7) as usize;
        let cap = |n: usize| if room == 0 { n } else { n.min(room) };
        let ints = |values: &[i32]| values.iter().flat_map(|v| v.to_le_bytes()).collect::<Vec<u8>>();
        let (out, order, dx, carets, class, glyph_at) = (field(memory, 1), field(memory, 2), field(memory, 3), field(memory, 4), field(memory, 5), field(memory, 6));
        write_out_string(memory, out, &placement.out[..cap(placement.out.len())], wide);
        if order != 0 {
            let _ = memory.write_bytes_at(order, &placement.order[..cap(placement.order.len())].iter().flat_map(|v| v.to_le_bytes()).collect::<Vec<u8>>());
        }
        if dx != 0 {
            let _ = memory.write_bytes_at(dx, &ints(&placement.dx[..cap(placement.dx.len())]));
        }
        if carets != 0 {
            let _ = memory.write_bytes_at(carets, &ints(&placement.carets[..cap(placement.carets.len())]));
        }
        if class != 0 {
            let _ = memory.write_bytes_at(class, &placement.classes[..cap(placement.classes.len())]);
        }
        if glyph_at != 0 {
            let _ = memory.write_bytes_at(glyph_at, &placement.glyphs[..cap(placement.glyphs.len())].iter().flat_map(|g| g.to_le_bytes()).collect::<Vec<u8>>());
        }
        view.set(memory, 7, cap(glyph_count(flags, placement.glyphs.len(), length)) as u32);
        view.set(memory, 8, fit as u32);
    }
}

/// GCP_RESULTS' nGlyphs out: the glyphs' count with GCP_GLYPHSHAPE or
/// GCP_LIGATE, else the string's length, whatever fits and however many
/// glyphs were written (Windows, #833: salam with GCP_REORDER alone 4,
/// with GCP_GLYPHSHAPE 3; "abcdef" cut to five characters by
/// GCP_MAXEXTENT still 6).
pub fn glyph_count(flags: u32, glyphs: usize, length: usize) -> usize {
    if flags & (GCP_GLYPHSHAPE | GCP_LIGATE) != 0 { glyphs } else { length }
}

/// A shaped line as GetCharacterPlacement reports it: a glyph of a
/// linked font, or the missing glyph (a character the DC's font lacks),
/// is the DC's font's `blank` glyph with no width, its cluster's logical
/// width less by it.
pub fn own_glyphs_only(line: &mut crate::win32::lpk::Line, blank: u16) {
    for g in 0..line.glyphs.len() {
        if line.glyphs[g].font == 0 && line.glyphs[g].glyph != 0 {
            continue;
        }
        line.glyphs[g] = crate::win32::ttfont::LinkedGlyph { font: 0, glyph: blank, visible: false };
        let advance = core::mem::take(&mut line.advances[g]);
        if let Some(w) = line.owners.get(g).and_then(|&o| line.widths.get_mut(o)) {
            *w -= advance;
        }
    }
}

/// GetCharacterPlacementW on a bitmap face (#852), as Windows fills
/// GCP_RESULTS on the System font (runs 50331373638 and 50334625634,
/// scripts/windows-oracle/uspprobe.c's `gcp System ...` lines). `levels`:
/// the units' bidi levels; `advances`: each unit's advance in the face.
/// - A character the face has is its byte ("abc": glyphs 97 98 99, lpDx
///   8 8 7); one it lacks — Hebrew, Arabic, Thai, Cyrillic's zhe, a han
///   character, l with a stroke, a combining acute, RLM — is glyph 32 with
///   no width ("a zhe b": 97 32 98, lpDx 8 0 8; shalom: 32 32 32 32, lpDx
///   0 0 0 0, the extent 0 where GetTextExtentPoint32W gives 30).
/// - With GCP_REORDER the glyphs are in display order by the line's
///   levels and lpOrder is where each character went ("ab shalom cd":
///   0 1 2 6 5 4 3 7 8 9; shalom alone 3 2 1 0); nothing is shaped.
/// - lpClass: a character at an odd level is 2 with GCP_REORDER, a digit
///   at level 2 (beside right-to-left text) 4 with it or without, the
///   rest 1 ("shin lamed 12": 2 2 2 4 4, without GCP_REORDER 1 1 1 4 4;
///   "a RLM b": 1 2 1).
/// - lpCaretPos is the left edge of the character's glyph, or for a
///   right-to-left one its right edge less one, not below 0 — and which
///   it is Windows reads from lpClass at the *glyph's* index, not the
///   character's ("shin lamed 12", glyphs 1 2 space lamed shin, lpDx
///   8 8 4 0 0: carets 20 20 19 7 15 — the digits, whose glyphs stand
///   where the classes say 2, their right edges, and the Hebrew letters,
///   where they say 4, their left ones; "ab shalom cd": 0 8 16 19 19 19
///   19 20 24 31; salam, all zero wide: 0 0 0 0).
/// - A letter and one combining mark after it are the glyph of their
///   precomposed character when the face has it (#869, run 50362900312,
///   `gcp System marks ...` lines): 'a' + U+0301 is glyph 225 alone, as
///   wide as that glyph (`composed` gives a byte's advance), both
///   characters' lpOrder its index and their carets its left ("e acute
///   b": glyphs 233 98, lpOrder 0 0 1, lpDx 8 8, carets 0 0 8; "b a
///   acute": 98 225, 0 1 1, carets 0 8 8; Y + U+0308 is glyph 159).
///   lpOutString keeps both characters. Not with a second mark after it
///   ("a acute acute": 97 32 32), nor a pair with no such character in
///   the face (a ogonek, x acute, 1 acute, zhe acute: the letter's glyph
///   and a blank one), nor across a ZWJ.
pub fn raster_placement(units: &[u16], levels: &[u8], advances: &[i32], reorder: bool) -> crate::win32::lpk::Placement {
    raster_placement_in(units, levels, advances, reorder, &|_| None)
}

/// `raster_placement` in a face: `composed` is the advance of a byte's
/// glyph (None: the letter's own advance stands for it).
pub fn raster_placement_in(units: &[u16], levels: &[u8], advances: &[i32], reorder: bool, composed: &dyn Fn(u8) -> Option<i32>) -> crate::win32::lpk::Placement {
    use crate::win32::{gdi::mixed, lpk};
    let n = units.len();
    let level = |u: usize| levels.get(u).copied().unwrap_or(0);
    let visual: Vec<usize> = if reorder { lpk::visual_units(units, levels) } else { (0..n).collect() };
    let classes: Vec<u8> = (0..n)
        .map(|u| {
            if (0x30..=0x39).contains(&units[u]) && level(u) == 2 {
                lpk::GCPCLASS_LOCALNUMBER
            } else if reorder && level(u) % 2 == 1 {
                lpk::GCPCLASS_HEBREW
            } else {
                lpk::GCPCLASS_LATIN
            }
        })
        .collect();
    let mut placement = lpk::Placement { out: Vec::with_capacity(n), order: vec![0; n], dx: Vec::with_capacity(n), carets: Vec::new(), classes, glyphs: Vec::with_capacity(n), width: 0 };
    let mark = |u: usize| units.get(u).is_some_and(|&unit| (0x0300..=0x036F).contains(&unit));
    // The precomposed character's byte of a letter and the one mark
    // after it, the two side by side as they are drawn.
    let pair = |at: usize| -> Option<u8> {
        let (&u, &next) = (visual.get(at)?, visual.get(at + 1)?);
        if next != u + 1 || !mark(next) || mark(u) || mark(next + 1) {
            return None;
        }
        mixed::bitmap_byte(u32::from(units[u]))?;
        mixed::bitmap_byte(u32::from(crate::win32::unicode::compose(units[u], units[next])?))
    };
    let mut at = 0;
    while at < visual.len() {
        let (u, v) = (visual[at], placement.glyphs.len());
        placement.out.push(units[u]);
        placement.order[u] = v as u32;
        at += 1;
        if let Some(byte) = pair(at - 1) {
            placement.out.push(units[u + 1]);
            placement.order[u + 1] = v as u32;
            placement.glyphs.push(u16::from(byte));
            placement.dx.push(composed(byte).unwrap_or_else(|| advances.get(u).copied().unwrap_or(0)));
            at += 1;
            continue;
        }
        match mixed::bitmap_byte(u32::from(units[u])) {
            Some(byte) => {
                placement.glyphs.push(u16::from(byte));
                placement.dx.push(advances.get(u).copied().unwrap_or(0));
            }
            None => {
                placement.glyphs.push(0x20);
                placement.dx.push(0);
            }
        }
    }
    raster_carets(&mut placement);
    placement
}

/// `raster_placement`'s carets and width from its lpDx.
fn raster_carets(placement: &mut crate::win32::lpk::Placement) {
    let mut lefts = Vec::with_capacity(placement.dx.len());
    let mut x = 0;
    for &dx in &placement.dx {
        lefts.push(x);
        x += dx;
    }
    placement.width = x;
    placement.carets = placement
        .order
        .iter()
        .map(|&v| {
            let v = v as usize;
            if placement.classes.get(v) == Some(&crate::win32::lpk::GCPCLASS_HEBREW) { (lefts[v] + placement.dx[v] - 1).max(0) } else { lefts[v] }
        })
        .collect();
}

/// GCP_JUSTIFY on a bitmap face (#852, #865), as Windows widens the
/// System font's lines (runs 50331373638, 50334625634 and 50341476912):
/// `lpk::justified`'s rule, a space a blank and every other glyph a
/// character, the blank glyph of a character the face lacks too:
/// - the spaces take what is missing to `target`, but not one that ends
///   the line ("ab cd" 13 wider: 8 8 17 7 8), each up to three times the
///   average advance of the glyphs before the last; then every glyph
///   but the last widens ("ab cd" 40 wider: 13 13 28 13 8). Blank
///   glyphs, 0 wide, bring the average down and the limit with it
///   ("ab shalom cd" to 109: 13 13 19 6 6 6 6 19 13 8; "salam alaykum"
///   to 102, the average 0: 10 11 11 11 11 15 11 11 11 0, its space 4
///   and 11);
/// - with no space every glyph but the last takes an even share, the
///   last ones one more when it does not divide ("abc" 40 wider is
///   28 28 7; shalom, 0 wide, to 70: 23 23 24 0).
pub fn justify_raster(placement: &mut crate::win32::lpk::Placement, target: i32) {
    use crate::win32::lpk::{justified, JUSTIFY_BLANK, JUSTIFY_CHARACTER};
    let extra = target - placement.width;
    if extra <= 0 || placement.dx.is_empty() {
        return;
    }
    // (By glyph: a space's is glyph 32 with a width, a character the
    // face lacks glyph 32 with none.)
    let kinds: Vec<u8> = placement.glyphs.iter().zip(&placement.dx).map(|(&glyph, &dx)| if glyph == 0x20 && dx != 0 { JUSTIFY_BLANK } else { JUSTIFY_CHARACTER }).collect();
    placement.dx = justified(&kinds, &[], &placement.dx, extra);
    raster_carets(placement);
}

/// GCP_JUSTIFY of a plain line (a code unit per character, in display
/// order): its distances widened to `target` as `lpk::justified` shares
/// the extra (its spaces but one that ends it, or all its characters
/// but the last), and the carets and width moved with them.
pub fn justify_placement(placement: &mut Placement, units: &[u16], target: i32) {
    use crate::win32::lpk::{justified, JUSTIFY_BLANK, JUSTIFY_CHARACTER};
    let n = placement.dx.len().min(units.len());
    let extra = target - placement.width;
    if extra <= 0 || n == 0 {
        return;
    }
    let kinds: Vec<u8> = units[..n].iter().map(|&u| if u == 0x20 { JUSTIFY_BLANK } else { JUSTIFY_CHARACTER }).collect();
    placement.dx = justified(&kinds, &[], &placement.dx[..n], extra);
    let mut at = 0;
    for (k, caret) in placement.carets.iter_mut().enumerate() {
        *caret = at;
        at += placement.dx[k];
    }
    placement.width = at;
}

/// What GetCharacterPlacement reports of text: each code unit's advance
/// (lpDx), where each starts (lpCaretPos), how many fit (nMaxFit) and the
/// width of those.
#[derive(Debug, PartialEq, Eq)]
pub struct Placement {
    pub dx: Vec<i32>,
    pub carets: Vec<i32>,
    pub fit: usize,
    pub width: i32,
}

/// The placement of characters of these advances, cut at `max_extent`
/// with GCP_MAXEXTENT.
pub fn character_placement(advances: &[i32], max_extent: i32, flags: u32) -> Placement {
    let mut fit = advances.len();
    if flags & GCP_MAXEXTENT != 0 && max_extent >= 0 {
        let mut sum = 0;
        fit = advances.iter().take_while(|&&a| {
            sum += a;
            sum <= max_extent
        }).count();
    }
    let dx = advances[..fit].to_vec();
    let mut carets = Vec::with_capacity(fit);
    let mut at = 0;
    for a in &dx {
        carets.push(at);
        at += a;
    }
    Placement { dx, carets, fit, width: at }
}

/// GCP_RESULTS in the process's layout: lStructSize, lpOutString,
/// lpOrder, lpDx, lpCaretPos, lpClass, lpGlyphs, nGlyphs, nMaxFit (36
/// bytes, 64 in a 64-bit process).
pub const GCP_RESULTS: crate::win32::x64::Layout = {
    use crate::win32::x64::F::{D, P};
    crate::win32::x64::Layout::new(&[D, P, P, P, P, P, P, D, D])
};

impl Placement {
    /// Into a GCP_RESULTS: lpDx, lpCaretPos, nGlyphs and nMaxFit.
    /// `results` and its arrays are whole addresses (#2064).
    pub fn write(&self, memory: &mut dyn GuestMemory, results: u64) {
        let view = crate::win32::x64::View::new_at(memory, &GCP_RESULTS, results);
        let dx = view.get(memory, 3);
        let carets = view.get(memory, 4);
        let ints = |values: &[i32]| values.iter().flat_map(|v| v.to_le_bytes()).collect::<Vec<u8>>();
        if dx != 0 {
            let _ = memory.write_bytes_at(dx, &ints(&self.dx));
        }
        if carets != 0 {
            let _ = memory.write_bytes_at(carets, &ints(&self.carets));
        }
        view.set(memory, 7, self.fit as u32);
        view.set(memory, 8, self.fit as u32);
    }
}

/// A message from a module's message table (RT_MESSAGETABLE, resource 1):
/// blocks of (lowest id, highest id, offset to entries), each entry its
/// length, flags (1: UTF-16) and text.
pub fn table_message(data: &[u8], id: u32) -> Option<Vec<u16>> {
    let u32_at = |at: usize| data.get(at..at + 4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]));
    let u16_at = |at: usize| data.get(at..at + 2).map(|b| u16::from_le_bytes([b[0], b[1]]));
    let blocks = u32_at(0)?;
    for block in 0..blocks.min(4096) {
        let at = 4 + block as usize * 12;
        let (low, high, offset) = (u32_at(at)?, u32_at(at + 4)?, u32_at(at + 8)? as usize);
        if !(low..=high).contains(&id) {
            continue;
        }
        let mut entry = offset;
        for _ in low..id {
            entry += u16_at(entry)? as usize;
        }
        let length = u16_at(entry)? as usize;
        let text = data.get(entry + 4..entry + length.max(4))?;
        let units: Vec<u16> = if u16_at(entry + 2)? & 1 != 0 {
            text.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect()
        } else {
            text.iter().map(|&b| b as u16).collect()
        };
        return Some(units.into_iter().take_while(|&u| u != 0).collect());
    }
    None
}

/// Windows' text for a system error code (FormatMessage with
/// FORMAT_MESSAGE_FROM_SYSTEM), for the codes programs show most. A
/// program that reports a failure with it says what went wrong ("The
/// system cannot find the file specified.") rather than "Error 2.".
pub fn system_message(code: u32) -> Option<&'static str> {
    Some(match code {
        0 => "The operation completed successfully.",
        1 => "Incorrect function.",
        2 => "The system cannot find the file specified.",
        3 => "The system cannot find the path specified.",
        4 => "The system cannot open the file.",
        5 => "Access is denied.",
        6 => "The handle is invalid.",
        8 => "Not enough memory resources are available to process this command.",
        14 => "Not enough memory resources are available to complete this operation.",
        15 => "The system cannot find the drive specified.",
        18 => "There are no more files.",
        32 => "The process cannot access the file because it is being used by another process.",
        50 => "The request is not supported.",
        53 => "The network path was not found.",
        59 => "An unexpected network error occurred.",
        64 => "The specified network name is no longer available.",
        67 => "The network name cannot be found.",
        80 => "The file exists.",
        85 => "The local device name is already in use.",
        86 => "The specified network password is not correct.",
        87 => "The parameter is incorrect.",
        112 => "There is not enough space on the disk.",
        122 => "The data area passed to a system call is too small.",
        123 => "The filename, directory name, or volume label syntax is incorrect.",
        126 => "The specified module could not be found.",
        127 => "The specified procedure could not be found.",
        183 => "Cannot create a file when that file already exists.",
        193 => "%1 is not a valid Win32 application.",
        206 => "The filename or extension is too long.",
        740 => "The requested operation requires elevation.",
        // The service control manager's.
        1052 => "The requested control is not valid for this service.",
        1053 => "The service did not respond to the start or control request in a timely fashion.",
        1056 => "An instance of the service is already running.",
        1058 => "The service cannot be started, either because it is disabled or because it has no enabled devices associated with it.",
        1060 => "The specified service does not exist as an installed service.",
        1061 => "The service cannot accept control messages at this time.",
        1062 => "The service has not been started.",
        1063 => "The service process could not connect to the service controller.",
        1067 => "The process terminated unexpectedly.",
        1072 => "The specified service has been marked for deletion.",
        1073 => "The specified service already exists.",
        1077 => "No attempts to start the service have been made since the last boot.",
        1078 => "The name is already in use as either a service name or a service display name.",
        1200 => "The specified device name is invalid.",
        1219 => "Multiple connections to a server or shared resource by the same user, using more than one user name, are not allowed. Disconnect all previous connections to the server or shared resource and try again.",
        1326 => "The user name or password is incorrect.",
        2250 => "This network connection does not exist.",
        2401 => "There are open files on this connection.",
        1155 => "No application is associated with the specified file for this operation.",
        1168 => "Element not found.",
        1223 => "The operation was canceled by the user.",
        1314 => "A required privilege is not held by the client.",
        _ => return None,
    })
}

/// FormatMessageA/W(flags, source, id, language, buffer, size, arguments):
/// strings from the caller, a module's message table or a generic text
/// for system messages, with `%1`... inserted from an argument array or a
/// va_list.
///
/// The string, the buffer and the arguments are a 64-bit program's whole
/// pointers (#2302): libuv formats a failed `dlopen`'s error into a field
/// of a heap block above 4 GiB with FORMAT_MESSAGE_ALLOCATE_BUFFER, and
/// the pointer written at that address's low half landed in the
/// program's own code. The pointer given back and the arguments' slots
/// are as wide as the program's pointers.
pub fn format_message(ctx: &ApiContext, memory: &mut dyn GuestMemory, args: &[u32], wide: bool) -> u32 {
    let arg = |i: usize| crate::win32::x64::whole_arg(ctx, args, i);
    let (source, buffer, inserts) = (arg(1), arg(4), arg(6));
    let slot_size = u64::from(memory.ptr_size());
    const ALLOCATE_BUFFER: u32 = 0x100;
    const IGNORE_INSERTS: u32 = 0x200;
    const FROM_STRING: u32 = 0x400;
    const FROM_HMODULE: u32 = 0x800;
    const FROM_SYSTEM: u32 = 0x1000;
    const ARGUMENT_ARRAY: u32 = 0x2000;
    let flags = args[0];
    let table = if flags & FROM_HMODULE != 0 && flags & FROM_STRING == 0 {
        let module = if args[1] == 0 { ctx.image_base } else { args[1] };
        use crate::win32::user::ResName;
        crate::win32::user::find_resource(memory, module, &ResName::Id(11), &ResName::Id(1))
            .and_then(|(va, size)| memory.read_bytes(va, size.min(1 << 20) as usize))
            .and_then(|data| table_message(&data, args[2]))
    } else {
        None
    };
    // The message as UTF-16 for FormatMessageW, whole (a W module's
    // message table or string past the code page, #767); for
    // FormatMessageA, its bytes one per unit.
    let bytes = |bytes: Vec<u8>| -> Vec<u16> {
        if wide {
            crate::win32::unicode::ansi_to_wide(&bytes)
        } else {
            bytes.into_iter().map(u16::from).collect()
        }
    };
    let pattern: Vec<u16> = if flags & FROM_STRING != 0 {
        if wide {
            crate::win32::unicode::read_wstr_at(memory, source)
        } else {
            bytes(crate::win32::read_cstr_at(memory, source))
        }
    } else if let Some(units) = table {
        if wide {
            units
        } else {
            bytes(crate::win32::unicode::wide_to_ansi(&units))
        }
    } else if flags & FROM_SYSTEM != 0 || flags & FROM_HMODULE == 0 {
        match system_message(args[2]) {
            Some(message) => bytes(format!("{message}\r\n").into_bytes()),
            None => bytes(format!("Error {}.\r\n", args[2]).into_bytes()),
        }
    } else {
        ctx.shared.borrow_mut().last_error = 317; // ERROR_MR_MID_NOT_FOUND
        return 0;
    };
    let ascii = |unit: u16| u8::try_from(unit).ok().filter(u8::is_ascii);
    let mut text: Vec<u16> = Vec::new();
    let mut index = 0;
    while index < pattern.len() {
        let unit = pattern[index];
        if unit == u16::from(b'%') && flags & IGNORE_INSERTS == 0 && index + 1 < pattern.len() {
            let digits: Vec<u8> = pattern[index + 1..].iter().map_while(|&u| ascii(u).filter(u8::is_ascii_digit)).collect();
            if !digits.is_empty() {
                let number: u32 = String::from_utf8_lossy(&digits).parse().unwrap_or(1);
                index += 1 + digits.len();
                // %0: the message ends here, without a line break.
                if number == 0 {
                    break;
                }
                // An optional printf format such as !ls! or !d! (the
                // default is !s!).
                let mut spec = b"s".to_vec();
                if pattern.get(index) == Some(&u16::from(b'!')) {
                    if let Some(end) = pattern[index + 1..].iter().position(|&u| u == u16::from(b'!')) {
                        spec = pattern[index + 1..index + 1 + end].iter().map(|&u| ascii(u).unwrap_or(b'?')).collect();
                        index += end + 2;
                    }
                }
                // FormatMessageW's strings are wide unless marked `h`.
                if wide && spec.last() == Some(&b's') && !spec.contains(&b'h') && !spec.contains(&b'l') {
                    spec.insert(spec.len() - 1, b'l');
                }
                // (Each slot a pointer's size: DWORD_PTR.)
                let at = u64::from(number - 1) * slot_size;
                let slot = if inserts == 0 {
                    0
                } else if flags & ARGUMENT_ARRAY != 0 {
                    memory.read_ptr_at(inserts + at).unwrap_or(0)
                } else {
                    // A va_list: a pointer to the arguments.
                    let list = memory.read_ptr_at(inserts).unwrap_or(0);
                    memory.read_ptr_at(list + at).unwrap_or(0)
                };
                // A wide string inserted as it is into a wide message.
                if wide && slot != 0 && matches!(spec.as_slice(), b"ls" | b"ws") {
                    text.extend(crate::win32::unicode::read_wstr_at(memory, slot));
                    continue;
                }
                // (A narrow string above 4 GiB: read where it is.)
                if slot > u64::from(u32::MAX) && matches!(spec.as_slice(), b"s" | b"hs") {
                    text.extend(bytes(crate::win32::read_cstr_at(memory, slot)));
                    continue;
                }
                let format = [b"%".as_slice(), &spec].concat();
                text.extend(bytes(crate::win32::controls::format_printf(memory, &format, &[slot as u32], None)));
                continue;
            }
            match pattern[index + 1] {
                unit if unit == u16::from(b'n') => text.extend([u16::from(b'\r'), u16::from(b'\n')]),
                other => text.push(other),
            }
            index += 2;
            continue;
        }
        text.push(unit);
        index += 1;
    }
    if wide {
        let mut units = text;
        let length = units.len() as u32;
        units.push(0);
        let bytes: Vec<u8> = units.iter().flat_map(|u| u.to_le_bytes()).collect();
        if flags & ALLOCATE_BUFFER != 0 {
            let block = ctx.shared.borrow_mut().heap.alloc(bytes.len() as u32).unwrap_or(0);
            let _ = memory.write_bytes(block, &bytes);
            let _ = memory.write_ptr_at(buffer, u64::from(block));
        } else {
            if units.len() as u32 > args[5] {
                ctx.shared.borrow_mut().last_error = 122;
                return 0;
            }
            let _ = memory.write_bytes_at(buffer, &bytes);
        }
        return length;
    }
    let mut text: Vec<u8> = text.into_iter().map(|unit| unit as u8).collect();
    let length = text.len() as u32;
    text.push(0);
    if flags & ALLOCATE_BUFFER != 0 {
        let block = ctx.shared.borrow_mut().heap.alloc(text.len() as u32).unwrap_or(0);
        let _ = memory.write_bytes(block, &text);
        // (The pointer whole: a 64-bit program's is 8 bytes.)
        let _ = memory.write_ptr_at(buffer, u64::from(block));
    } else {
        if text.len() as u32 > args[5] {
            ctx.shared.borrow_mut().last_error = 122;
            return 0;
        }
        let _ = memory.write_bytes_at(buffer, &text);
    }
    length
}

/// Run and remove the commands in `HKLM\...\RunOnce`, as Windows does when
/// it starts.
pub fn run_once(ctx: &ApiContext, memory: &mut dyn GuestMemory) {
    const KEY: &str = "HKEY_LOCAL_MACHINE\\Software\\Microsoft\\Windows\\CurrentVersion\\RunOnce";
    const EX: &str = "HKEY_LOCAL_MACHINE\\Software\\Microsoft\\Windows\\CurrentVersion\\RunOnceEx";
    // A RunOnce command may stop for another restart (IE's RunOnceEx
    // processor does when a DLL it registered must replace one in use);
    // Windows then restarts again, and IE's shell resumes RunOnceEx.
    for boot in 0..5 {
        apply_wininit(ctx);
        // The 64-bit view's, then the 32-bit view's (32-bit installers
        // write theirs there, #465), as Explorer runs both.
        let views = [KEY.to_string(), crate::win32::registry::wow64_key(KEY)];
        let mut commands: Vec<(String, String, Vec<u8>)> = Vec::new();
        for key in &views {
            let mut theirs = crate::win32::registry::values(key);
            theirs.sort_by(|a, b| a.0.to_ascii_lowercase().cmp(&b.0.to_ascii_lowercase()));
            commands.extend(theirs.into_iter().map(|(name, _, command)| (key.clone(), name, command)));
        }
        let pending_ex = [EX.to_string(), crate::win32::registry::wow64_key(EX)].iter().any(|ex| !crate::win32::registry::subkeys(ex).is_empty());
        if commands.is_empty() && boot > 0 && pending_ex {
            commands.push((KEY.into(), "RunOnceEx".into(), b"rundll32.exe iernonce.dll,RunOnceExProcess".to_vec()));
        }
        if commands.is_empty() {
            break;
        }
        for (key, name, command) in commands {
            crate::win32::registry::delete_value(&key, &name);
            let command = String::from_utf8_lossy(&command).into_owned();
            eprintln!("[process] RunOnce {name}: {command}");
            let text = ctx.shared.borrow_mut().heap.alloc(command.len() as u32 + 1).unwrap_or(0);
            let _ = memory.write_bytes(text, &[command.as_bytes(), &[0]].concat());
            let info = ctx.shared.borrow_mut().heap.alloc(16 + 68).unwrap_or(0);
            let _ = memory.write_bytes(info, &[0; 84]);
            let started = call(ctx, memory, "KERNEL32.dll", "CreateProcessA", &[0, text, 0, 0, 0, 0, 0, 0, info + 16, info]);
            if started != 0 {
                let process = memory.read_u32(info).unwrap_or(0);
                call(ctx, memory, "KERNEL32.dll", "WaitForSingleObject", &[process, u32::MAX]);
            }
            ctx.shared.borrow_mut().heap.free(text);
            ctx.shared.borrow_mut().heap.free(info);
        }
        crate::win32::registry::flush();
    }
}

/// Carry out `C:\\WINDOWS\\WININIT.INI`'s `[Rename]` section, as Windows 95
/// does when it starts: files that were in use when an installer replaced
/// them (`target=source`, or `NUL=file` to delete).
fn apply_wininit(ctx: &ApiContext) {
    // The real file (not a program's virtual-store copy): Windows applies it.
    let Some(ini) = crate::win32::crt::host_path(b"C:\\WINDOWS\\WININIT.INI") else {
        return;
    };
    let Ok(text) = std::fs::read(&ini) else {
        return;
    };
    let text: String = text.iter().map(|&b| b as char).collect();
    let mut in_rename = false;
    for line in text.lines() {
        let line = line.trim();
        if line.starts_with('[') {
            in_rename = line.eq_ignore_ascii_case("[rename]");
            continue;
        }
        let Some((target, source)) = line.split_once('=').filter(|_| in_rename) else {
            continue;
        };
        let Some(source_host) = crate::win32::crt::host_path(&crate::win32::crt::absolute(ctx, source.trim().as_bytes())) else {
            continue;
        };
        if target.trim().eq_ignore_ascii_case("NUL") {
            if if source_host.is_dir() { std::fs::remove_dir_all(&source_host) } else { std::fs::remove_file(&source_host) }.is_ok() {
                crate::win32::crt::note_deleted(&source_host);
            }
            eprintln!("[process] WININIT: delete {}", source.trim());
        } else if let Some(target_host) = crate::win32::crt::host_path(&crate::win32::crt::absolute(ctx, target.trim().as_bytes())) {
            let _ = std::fs::remove_file(&target_host);
            let moved = crate::win32::crt::move_host(&source_host, &target_host).is_ok();
            if moved {
                crate::win32::crt::note_moved(&source_host, &target_host);
            }
            eprintln!("[process] WININIT: {} -> {}: {}", source.trim(), target.trim(), if moved { "ok" } else { "failed" });
        }
    }
    let _ = std::fs::rename(&ini, ini.with_file_name("WININIT.BAK"));
}

/// What Windows 9x's `CommonUnimpStub` (KERNEL32 ordinal 17) returns. Each
/// function Windows 9x lacks (the NT-only ones of its ADVAPI32: auditing,
/// LogonUser, ...) is a stub `xor eax, eax; mov cl, code; jmp
/// CommonUnimpStub`: the low four bits of `code` count the arguments it
/// pops, the high four choose the value returned. It fails with
/// ERROR_CALL_NOT_IMPLEMENTED. The register convention is kept by its
/// machine code (`native::x86_native`), which pops the arguments and passes
/// `code` on to the system call that ends here.
pub fn common_unimp_stub(ctx: &ApiContext, code: u32) -> u32 {
    ctx.shared.borrow_mut().last_error = 120; // ERROR_CALL_NOT_IMPLEMENTED
    match (code >> 4) & 0x0F {
        15 => u32::MAX,
        14 => 0x78, // ERROR_CALL_NOT_IMPLEMENTED, for those returning an error code
        13 => 0x32, // ERROR_NOT_SUPPORTED
        1 => 1,
        _ => 0,
    }
}

/// `VxDCall` (KERNEL32 ordinals 1-9): Win32 services of VxDs. MSHTML
/// manages its own heap with the VMM's page services; they map onto the
/// subsystem's virtual memory. Other services fail.
pub fn vxd_call(ctx: &ApiContext, memory: &mut dyn GuestMemory, args: &[u32]) -> u32 {
    let service = args.first().copied().unwrap_or(0);
    let arg = |i: usize| args.get(i + 1).copied().unwrap_or(0);
    if std::env::var_os("OTW_TRACE_API").is_some() {
        eprintln!("[vxd] service {service:#010x} args {:x?}", &args[1..]);
    }
    match service {
        // PageReserve(page, pages, flags): a page number, or PR_PRIVATE /
        // PR_SHARED / PR_SYSTEM for anywhere. Returns the address.
        0x0001_0000 => {
            let (page, pages) = (arg(0), arg(1));
            let address = if page >= 0x8000_0000 { 0 } else { page << 12 };
            let result = call(ctx, memory, "KERNEL32.dll", "VirtualAlloc", &[address, pages << 12, 0x2000, 4]);
            if result == 0 { u32::MAX } else { result }
        }
        // PageCommit(page, pages, hpd, pager data, flags): memory is
        // committed when reserved.
        0x0001_0001 => {
            let (page, pages) = (arg(0), arg(1));
            let _ = memory.fill_bytes(page << 12, 0, (pages as usize) << 12);
            1
        }
        // PageDecommit, PageModifyPermissions.
        0x0001_0002 | 0x0001_000D => 1,
        // PageFree(address, flags).
        0x0001_000A => call(ctx, memory, "KERNEL32.dll", "VirtualFree", &[arg(0), 0, 0x8000]),
        // PageQuery(address, MEMORY_BASIC_INFORMATION, size).
        0x0001_000E => call(ctx, memory, "KERNEL32.dll", "VirtualQuery", &[arg(0), arg(1), arg(2)]),
        _ => 0,
    }
}

/// MoveFileA, MoveFileExA and MoveFileWithProgressA (`flags`, MoveFile's
/// none): `from` moved to `to` (deleted, `to` NULL or empty), or a delayed
/// move recorded for the next start (`pending_moves`). As Windows does
/// (`move1199.c`, #1199): the moved file's handles must share delete
/// (ERROR_SHARING_VIOLATION) before anything else; a name that is taken
/// is ERROR_ALREADY_EXISTS without MOVEFILE_REPLACE_EXISTING, whatever is
/// there and whoever has it open; with it, a directory, a read-only file
/// or a file with any handle open there is ERROR_ACCESS_DENIED. The
/// file's own name (in any case) is not taken. The paths' pointers whole:
/// a 64-bit program's may be above 4 GiB with a low half of 0 (#2028).
pub fn move_file(ctx: &ApiContext, memory: &mut dyn GuestMemory, from: u64, to: u64, flags: u32) -> u32 {
    use crate::win32::pending_moves::{MOVEFILE_DELAY_UNTIL_REBOOT, MOVEFILE_REPLACE_EXISTING};
    if flags & MOVEFILE_DELAY_UNTIL_REBOOT != 0 {
        let from = crate::win32::crt::absolute(ctx, &crate::win32::crt::read_path_at(ctx, memory, from));
        let to = if to == 0 { Vec::new() } else { crate::win32::crt::read_path_at(ctx, memory, to) };
        let to = (!to.is_empty()).then(|| crate::win32::crt::absolute(ctx, &to));
        let token = crate::win32::security::handles::effective(ctx);
        return match crate::win32::pending_moves::record(&token, &from, to.as_deref(), flags) {
            Ok(()) => 1,
            Err(code) => {
                ctx.shared.borrow_mut().last_error = code;
                0
            }
        };
    }
    let from = crate::win32::crt::read_path_at(ctx, memory, from);
    let to = if to == 0 { Vec::new() } else { crate::win32::crt::read_path_at(ctx, memory, to) };
    let replace = flags & MOVEFILE_REPLACE_EXISTING != 0;
    // On a share (#479).
    let remote = if to.is_empty() {
        crate::win32::netfs::delete_file(ctx, &from)
    } else {
        crate::win32::netfs::move_or_copy(ctx, &from, &to, true, replace)
    };
    if let Some(done) = remote {
        return done;
    }
    use crate::win32::security::FileOp;
    use crate::win32::shares;
    // Found, checked and moved (what open handles wrote is written first:
    // the whole file, on the bare-metal kernel) without the process's lock
    // (`slow`).
    let paths = crate::win32::crt::Paths::of(ctx);
    // (The current folder is in use, #2333.)
    if !to.is_empty() && crate::win32::file_errors::is_current(ctx, &from) {
        ctx.shared.borrow_mut().last_error = 32;
        return 0;
    }
    let result = crate::win32::slow::io(ctx, || match (paths.resolve(&from, FileOp::Delete), to.is_empty()) {
        (Ok(from), true) if crate::win32::fileattr::read_only(&from) => Err(5),
        (Ok(from), true) => shares::with(|s| s.may_delete(&from.to_string_lossy(), None))
            .and_then(|()| std::fs::remove_file(&from).map_err(|_| 5))
            .map(|()| crate::win32::crt::note_deleted(&from)),
        // (The target is replaced whole: no copy first of a file a drive
        // only shows, #933.)
        (Ok(from), false) => {
            let to = crate::win32::crt::replacing_whole(|| paths.resolve(&to, FileOp::Write))?;
            // (The moved file as it is before the move: its handles and
            // locks are found by it after.)
            let (from_key, to_key) = (from.to_string_lossy().into_owned(), to.to_string_lossy().into_owned());
            let moved = shares::File::of(&from_key);
            shares::with(|s| s.may_delete(&from_key, None))?;
            crate::win32::file_errors::before_move(&from, &to)?;
            let taken = to.exists() && shares::key(&to_key) != moved.key;
            if taken && !replace {
                return Err(183); // ERROR_ALREADY_EXISTS
            }
            // A directory or a read-only file is not replaced (#773).
            if taken && (to.is_dir() || crate::win32::fileattr::read_only(&to)) {
                return Err(5);
            }
            shares::with(|s| s.may_move(&from_key, taken.then_some(to_key.as_str())))?;
            // A directory replaces a file too (the host renames a
            // directory only onto a free name or another directory).
            if taken && from.is_dir() {
                std::fs::remove_file(&to).map_err(|_| 5u32)?;
                crate::win32::crt::note_deleted(&to);
            }
            crate::win32::crt::move_host(&from, &to).map_err(|_| crate::win32::crt::move_error(&from, &to))?;
            shares::with(|s| s.rename(&moved, &to_key));
            crate::win32::locks::with(|l| l.rename(&moved.key, &to_key));
            crate::win32::crt::note_moved(&from, &to);
            Ok(())
        }
        (Err(code), _) => Err(code),
    });
    match result {
        // A sandboxed process: its broker may move it.
        Err(5) if !to.is_empty() && crate::win32::kernel32::brokered_move(ctx, memory, &from, &to, replace) => {
            ctx.shared.borrow_mut().last_error = 0;
            1
        }
        Err(5) if to.is_empty() && crate::win32::kernel32::brokered_delete(ctx, memory, &from) => {
            ctx.shared.borrow_mut().last_error = 0;
            1
        }
        Err(code) => {
            ctx.shared.borrow_mut().last_error = code;
            0
        }
        Ok(()) => 1,
    }
}

#[cfg(test)]
#[path = "device_io_tests.rs"]
mod device_io_tests;

#[cfg(test)]
#[path = "misc_high_tests.rs"]
mod high_tests;

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::*;

    /// #892: WININIT.INI's renames and deletions in the fonts folder act
    /// on the drive's own files, never on a font OTW only shows there (on
    /// a host a committed file of `fonts/`).
    #[test]
    fn wininit_in_the_fonts_folder_leaves_otws_own_fonts_alone() {
        let drive = crate::win32::crt::TestDir::drive("wininit-fonts");
        ::std::fs::create_dir_all(drive.join("WINDOWS/Fonts")).unwrap();
        ::std::fs::create_dir_all(drive.join("TEMP")).unwrap();
        ::std::fs::write(drive.join("TEMP/new.ttf"), b"an installer's font").unwrap();
        ::std::fs::write(
            drive.join("WINDOWS/WININIT.INI"),
            b"[rename]\r\nC:\\WINDOWS\\Fonts\\Gelasio-Bold.ttf=C:\\TEMP\\new.ttf\r\nNUL=C:\\WINDOWS\\Fonts\\Gelasio-Italic.ttf\r\nC:\\TEMP\\taken.ttf=C:\\WINDOWS\\Fonts\\Gelasio-Italic.ttf\r\n",
        )
        .unwrap();
        let otws = |name: &str| crate::win32::fonts::db().host_path(name).expect("in OTW's set");
        let state = |name: &str| {
            let metadata = ::std::fs::metadata(otws(name)).unwrap();
            (::std::fs::read(otws(name)).unwrap(), metadata.modified().unwrap(), metadata.permissions().readonly())
        };
        let before = [state("Gelasio-Bold.ttf"), state("Gelasio-Italic.ttf")];
        apply_wininit(&ApiContext::default());
        assert_eq!(::std::fs::read(drive.join("WINDOWS/Fonts/Gelasio-Bold.ttf")).unwrap(), b"an installer's font");
        assert!(!drive.join("TEMP/taken.ttf").exists());
        assert!(before == [state("Gelasio-Bold.ttf"), state("Gelasio-Italic.ttf")], "OTW's own fonts were changed");
    }

    #[test]
    fn common_unimp_stub_fails_as_windows_9x_does() {
        // KERNEL32 ordinal 17, as a 32-bit program's import calls it after
        // its machine code popped the stub's arguments (#388).
        use crate::kernel::{pe::ImportName, syscall::{Args, SystemCalls}};
        let (ctx, mut m) = crate::win32::nt6::testing::x86();
        let import = ImportName::Ordinal(17);
        assert_eq!(SystemCalls::arg_count(&ctx, "KERNEL32.dll", &import), Some(1));
        for (code, value) in [(0x03, 0), (0x13, 1), (0xD2, 0x32), (0xE1, 120), (0xF0, u32::MAX), (0x25, 0)] {
            ctx.shared.borrow_mut().last_error = 0;
            let outcome = SystemCalls::call(&ctx, &mut m, "KERNEL32.dll", &import, &Args::narrow(&[code]), 0).unwrap();
            assert_eq!((outcome.value, outcome.arg_count), (value, 1), "code {code:#x}");
            assert_eq!(ctx.shared.borrow().last_error, 120, "ERROR_CALL_NOT_IMPLEMENTED");
        }
    }

    /// What Internet Explorer 5's setup leaves for the restart it asks
    /// for: WININIT.INI's renames of the files that were in use, and
    /// RunOnce commands. The restart carries out the renames, and takes
    /// each RunOnce command away before it runs it (both views', #465),
    /// so that nothing runs a second time.
    #[test]
    fn a_restart_carries_out_wininit_and_runs_runonce_of_both_views_once() {
        const KEY: &str = "HKEY_LOCAL_MACHINE\\Software\\Microsoft\\Windows\\CurrentVersion\\RunOnce";
        let drive = crate::win32::crt::TestDir::drive("run-once");
        let system = drive.join("WINDOWS/SYSTEM");
        std::fs::create_dir_all(&system).unwrap();
        std::fs::write(system.join("MSHTML.DLL"), b"old").unwrap();
        std::fs::write(system.join("MSHTML.TMP"), b"new").unwrap();
        std::fs::write(system.join("GONE.TMP"), b"x").unwrap();
        std::fs::write(
            drive.join("WINDOWS/WININIT.INI"),
            "[rename]\r\nC:\\WINDOWS\\SYSTEM\\MSHTML.DLL=C:\\WINDOWS\\SYSTEM\\MSHTML.TMP\r\nNUL=C:\\WINDOWS\\SYSTEM\\GONE.TMP\r\n",
        )
        .unwrap();
        let view32 = crate::win32::registry::wow64_key(KEY);
        assert!(view32.eq_ignore_ascii_case("HKEY_LOCAL_MACHINE\\Software\\WOW6432Node\\Microsoft\\Windows\\CurrentVersion\\RunOnce"), "{view32}");
        // (Programs that are not there: nothing starts, the commands go.)
        crate::win32::registry::set_string(KEY, "Register", b"C:\\ABSENT\\REGISTER.EXE /s");
        crate::win32::registry::set_string(KEY, "Another", b"C:\\ABSENT\\ANOTHER.EXE");
        crate::win32::registry::set_string(&view32, "Burn", b"\"C:\\ABSENT\\BUNDLE.EXE\" /burn.runonce");
        let (ctx, mut memory) = crate::win32::nt6::testing::x86();
        run_once(&ctx, &mut memory);
        assert_eq!(std::fs::read(system.join("MSHTML.DLL")).unwrap(), b"new");
        assert!(!system.join("MSHTML.TMP").exists());
        assert!(!system.join("GONE.TMP").exists());
        assert!(!drive.join("WINDOWS/WININIT.INI").exists());
        assert!(drive.join("WINDOWS/WININIT.BAK").is_file());
        assert!(crate::win32::registry::values(KEY).is_empty());
        assert!(crate::win32::registry::values(&view32).is_empty());
    }

    /// ExitWindowsEx(EWX_REBOOT), as IE5's wizard calls it from Finish:
    /// the restart is noted, and what waits for the next start runs with
    /// the system's rights, so only for an elevated program (the legacy
    /// user of a drive without accounts counts as one).
    #[test]
    fn only_an_elevated_programs_restart_runs_what_waits_for_the_next_start() {
        use crate::win32::security::{Sid, Token};
        const KEY: &str = "HKEY_LOCAL_MACHINE\\Software\\Microsoft\\Windows\\CurrentVersion\\RunOnce";
        const EWX_REBOOT: u32 = 2;
        let _drive = crate::win32::crt::TestDir::drive("restart-run-once");
        crate::win32::registry::set_string(KEY, "Register", b"C:\\ABSENT\\REGISTER.EXE");
        let (ctx, mut memory) = crate::win32::nt6::testing::x86();
        ctx.shared.borrow_mut().token = Token::user("Alice", Sid::new(5, &[21, 1, 2, 3, 1000]), true, "C:\\Users\\Alice", false);
        assert_eq!(crate::win32::power::dispatch(&ctx, &mut memory, "ExitWindowsEx", &[EWX_REBOOT, 0]).unwrap().value, 1);
        assert!(ctx.shared.borrow().restart_requested);
        assert_eq!(crate::win32::registry::values(KEY).len(), 1, "an unelevated program's restart leaves it");
        let (ctx, mut memory) = crate::win32::nt6::testing::x86();
        assert!(ctx.shared.borrow().token.elevated);
        assert_eq!(crate::win32::power::dispatch(&ctx, &mut memory, "ExitWindowsEx", &[EWX_REBOOT, 0]).unwrap().value, 1);
        assert!(ctx.shared.borrow().restart_requested);
        assert!(crate::win32::registry::values(KEY).is_empty());
        // Logging off restarts nothing.
        let (ctx, mut memory) = crate::win32::nt6::testing::x86();
        assert_eq!(crate::win32::power::dispatch(&ctx, &mut memory, "ExitWindowsEx", &[0, 0]).unwrap().value, 1);
        assert!(!ctx.shared.borrow().restart_requested);
    }

    /// A 2x2 32-bit icon image: BITMAPINFOHEADER (height doubled for the
    /// mask), the colours bottom-up, then the AND mask.
    fn icon_dib() -> Vec<u8> {
        let mut dib = Vec::new();
        for value in [40u32, 2, 4] {
            dib.extend_from_slice(&value.to_le_bytes());
        }
        dib.extend_from_slice(&1u16.to_le_bytes());
        dib.extend_from_slice(&32u16.to_le_bytes());
        dib.extend_from_slice(&[0; 24]);
        // Bottom row: blue, green; top row: red, transparent.
        for bgra in [[0xFF, 0, 0, 0xFF], [0, 0xFF, 0, 0xFF], [0, 0, 0xFF, 0xFF], [0, 0, 0, 0]] {
            dib.extend_from_slice(&bgra);
        }
        dib.extend_from_slice(&[0; 8]);
        dib
    }

    #[test]
    fn an_icon_is_made_from_an_icon_resource_image() {
        // System.Drawing.Icon: CreateIconFromResourceEx(bits, size, TRUE,
        // 0x00030000, 0, 0, 0) for WinForms' default form icon (#171).
        let ctx = ApiContext::default();
        let mut memory = Small(Default::default());
        let dib = icon_dib();
        memory.write_bytes(0x100, &dib).unwrap();
        let handle = dispatch(&ctx, &mut memory, "CreateIconFromResourceEx", &[0x100, dib.len() as u32, 1, 0x0003_0000, 0, 0, 0]).unwrap().value;
        assert_ne!(handle, 0);
        let shared = ctx.shared.borrow();
        let icon = shared.gui.icons.get(&handle).expect("an icon of the handle");
        assert_eq!((icon.large.width, icon.large.height), (2, 2), "its own size");
        assert_eq!(icon.large.pixels, vec![Some(0xFF0000), None, Some(0x0000FF), Some(0x00FF00)]);
        drop(shared);
        // Asked for a size, it is that size.
        let handle = dispatch(&ctx, &mut memory, "CreateIconFromResourceEx", &[0x100, dib.len() as u32, 1, 0x0003_0000, 16, 16, 0]).unwrap().value;
        assert_eq!(ctx.shared.borrow().gui.icons.get(&handle).map(|i| i.large.width), Some(16));
        // Bytes that are no icon image: no icon.
        memory.write_bytes(0x400, &[0; 16]).unwrap();
        assert_eq!(dispatch(&ctx, &mut memory, "CreateIconFromResourceEx", &[0x400, 16, 1, 0x0003_0000, 0, 0, 0]).unwrap().value, 0);
        assert_eq!(dispatch(&ctx, &mut memory, "CreateIconFromResource", &[0x100, dib.len() as u32, 1, 0x0003_0000]).unwrap().value & 0x0050_0000, 0x0050_0000);
        // A cursor's image: its hotspot first (OleLoadPicture of a .cur).
        memory.write_bytes(0x800, &[1, 0, 1, 0]).unwrap();
        memory.write_bytes(0x804, &dib).unwrap();
        let cursor = dispatch(&ctx, &mut memory, "CreateIconFromResourceEx", &[0x800, dib.len() as u32 + 4, 0, 0x0003_0000, 0, 0, 0]).unwrap().value;
        assert_eq!(ctx.shared.borrow().gui.icons.get(&cursor).map(|i| i.large.pixels.clone()), Some(vec![Some(0xFF0000), None, Some(0x0000FF), Some(0x00FF00)]));
        // Set, it shows its image with its hot spot (#709); an icon has none.
        let image = crate::win32::user::cursor_image(&ctx, cursor).expect("the cursor's image");
        assert_eq!((image.width, image.height, image.hot), (2, 2, (1, 1)));
        assert_eq!(image.pixels, [0xFFFF_0000, 0, 0xFF00_00FF, 0xFF00_FF00]);
        assert!(crate::win32::user::cursor_image(&ctx, handle).is_none());
    }

    #[test]
    fn message_tables_give_their_texts() {
        // One block of ids 0x10..=0x11: an ANSI entry, then a UTF-16 one.
        let mut table = Vec::new();
        for value in [1u32, 0x10, 0x11, 16] {
            table.extend_from_slice(&value.to_le_bytes());
        }
        table.extend_from_slice(&[12, 0, 0, 0]);
        table.extend_from_slice(b"Hi %1\0\0\0");
        let text: Vec<u8> = "Zażółć\0\0".encode_utf16().flat_map(u16::to_le_bytes).collect();
        table.extend_from_slice(&((text.len() + 4) as u16).to_le_bytes());
        table.extend_from_slice(&[1, 0]);
        table.extend_from_slice(&text);
        assert_eq!(String::from_utf16(&table_message(&table, 0x10).unwrap()).unwrap(), "Hi %1");
        assert_eq!(String::from_utf16(&table_message(&table, 0x11).unwrap()).unwrap(), "Zażółć");
        assert_eq!(table_message(&table, 0x12), None);
    }

    /// #767: FormatMessageW keeps a W message whole: its own string, a
    /// module's message table entry and the wide strings inserted, text
    /// past the code page included; FormatMessageA's bytes stay as they are.
    #[test]
    fn format_message_w_keeps_text_past_the_code_page() {
        const FROM_STRING: u32 = 0x400;
        const FROM_HMODULE: u32 = 0x800;
        const ARGUMENT_ARRAY: u32 = 0x2000;
        let ctx = ApiContext::default();
        let mut memory = Small(Default::default());
        let read = |memory: &mut Small, va: u32, length: u32| -> String {
            let units: Vec<u16> = memory.read_bytes(va, length as usize * 2).unwrap().chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
            String::from_utf16(&units).unwrap()
        };
        // FROM_STRING, %1 a wide string, %2 a number.
        crate::win32::unicode::write_wide(&mut memory, 0x100, &"Zażółć %1 (%2!d!)%n%0 cut".encode_utf16().collect::<Vec<_>>(), true);
        crate::win32::unicode::write_wide(&mut memory, 0x300, &"漢字 😀".encode_utf16().collect::<Vec<_>>(), true);
        let _ = memory.write_u32(0x380, 0x300);
        let _ = memory.write_u32(0x384, 42);
        let length = format_message(&ctx, &mut memory, &[FROM_STRING | ARGUMENT_ARRAY, 0x100, 0, 0, 0x400, 200, 0x380], true);
        assert_eq!(read(&mut memory, 0x400, length), "Zażółć 漢字 😀 (42)\r\n", "%0 ends it");
        // A module's message table (RT_MESSAGETABLE, 11), its UTF-16 entry.
        let mut table = Vec::new();
        for value in [1u32, 0x10, 0x10, 16] {
            table.extend_from_slice(&value.to_le_bytes());
        }
        let text: Vec<u8> = "Błąd: %1\0\0".encode_utf16().flat_map(u16::to_le_bytes).collect();
        table.extend_from_slice(&((text.len() + 4) as u16).to_le_bytes());
        table.extend_from_slice(&[1, 0]);
        table.extend_from_slice(&text);
        crate::win32::user::resource_module(&mut memory, 0x40_0000, 11, 1, &table);
        let length = format_message(&ctx, &mut memory, &[FROM_HMODULE | ARGUMENT_ARRAY, 0x40_0000, 0x10, 0, 0x600, 200, 0x380], true);
        assert_eq!(read(&mut memory, 0x600, length), "Błąd: 漢字 😀");
        // FormatMessageA: the code page's bytes, as given.
        let _ = memory.write_bytes(0x800, b"Caf\xE9 \x80 %1!s!\0");
        let _ = memory.write_bytes(0x900, b"\xE9t\xE9\0");
        let _ = memory.write_u32(0x980, 0x900);
        let length = format_message(&ctx, &mut memory, &[FROM_STRING | ARGUMENT_ARRAY, 0x800, 0, 0, 0xa00, 200, 0x980], false);
        assert_eq!(memory.read_bytes(0xa00, length as usize + 1).unwrap(), b"Caf\xE9 \x80 \xE9t\xE9\0");
    }

    /// PSHEET.EXE's FormatMessageW (psheet.c until #1048, #767):
    /// FORMAT_MESSAGE_FROM_STRING | FORMAT_MESSAGE_ARGUMENT_ARRAY of
    /// "Błąd: %1!s!" with a Japanese insert: "formatmessage 14 same".
    #[test]
    fn psheets_format_message_w_inserts_a_japanese_string() {
        let ctx = ApiContext::default();
        let mut memory = Small(Default::default());
        let units = |text: &str| text.encode_utf16().collect::<Vec<u16>>();
        crate::win32::unicode::write_wide(&mut memory, 0x100, &units("Błąd: %1!s!"), true);
        crate::win32::unicode::write_wide(&mut memory, 0x300, &units("日本語のテキスト"), true);
        let _ = memory.write_u32(0x380, 0x300);
        let length = format_message(&ctx, &mut memory, &[0x400 | 0x2000, 0x100, 0, 0, 0x400, 64, 0x380], true);
        assert_eq!(length, 14);
        assert_eq!(crate::win32::unicode::read_wstr(&mut memory, 0x400), units("Błąd: 日本語のテキスト"));
    }

    fn id(text: &str) -> Vec<u8> {
        crate::win32::shell::parse_guid(text).unwrap().to_vec()
    }

    #[test]
    fn a_machine_folder_is_there_for_a_standard_user_too() {
        // #162: Firefox's updater, unelevated, asks for Program Files (x86)
        // (KF_FLAG_CREATE) to find its elevated copy's status file there.
        // On Windows it is always there; a standard user may not make it,
        // but gets it all the same.
        use crate::win32::security::{Sid, Token};
        let root = crate::win32::crt::TestDir::drive("misc-known").kept();
        std::fs::create_dir_all(&root).unwrap();
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().token = Token::user("U", Sid::new(5, &[21, 1, 2, 3, 1000]), false, "C:\\Users\\U", false);
        let mut memory = Small(Default::default());
        let _ = memory.write_bytes(0x100, &id("7C5A40EF-A0FB-4BFC-874A-C0F2E0B9FA8E"));
        let outcome = dispatch(&ctx, &mut memory, "SHGetKnownFolderPath", &[0x100, 0x8000, 0, 0x200]).unwrap();
        assert_eq!(outcome.value, 0);
        let text = memory.read_bytes(0x200, 4).unwrap();
        let block = u32::from_le_bytes([text[0], text[1], text[2], text[3]]);
        assert_eq!(String::from_utf16_lossy(&crate::win32::unicode::read_wstr(&mut memory, block)), "C:\\Program Files (x86)");
        assert!(root.join("Program Files (x86)").is_dir());
        crate::win32::crt::TEST_DRIVE.with(|d| *d.borrow_mut() = None);
        let _ = std::fs::remove_dir_all(root);
    }

    struct NoMemory;
    impl GuestMemory for NoMemory {
        fn read_bytes(&mut self, _va: u32, _len: usize) -> Option<Vec<u8>> {
            None
        }
        fn write_bytes(&mut self, _va: u32, _bytes: &[u8]) -> Option<()> {
            None
        }
        fn write_u32(&mut self, _va: u32, _value: u32) -> Option<()> {
            None
        }
    }

    #[test]
    fn keys_give_the_characters_of_a_us_keyboard() {
        let mut state = [0u8; 256];
        assert_eq!(key_char(b'A', &state), Some('a' as u16));
        assert_eq!(key_char(0xBE, &state), Some('.' as u16));
        assert_eq!(key_char(0xBF, &state), Some('/' as u16));
        assert_eq!(key_char(b'1', &state), Some('1' as u16));
        assert_eq!(key_char(0x25, &state), None); // left arrow
        state[0x10] = 0x80;
        assert_eq!(key_char(b'A', &state), Some('A' as u16));
        assert_eq!(key_char(0xBA, &state), Some(':' as u16));
        assert_eq!(key_char(b'2', &state), Some('@' as u16));
        state[0x14] = 1; // Caps Lock with Shift
        assert_eq!(key_char(b'A', &state), Some('a' as u16));
        state = [0; 256];
        state[0x11] = 0x80;
        assert_eq!(key_char(b'C', &state), Some(3));
        assert_eq!(key_char(b'1', &state), None);
    }

    /// Memory of a few bytes at 0x100 (the key state) and 0x200 (out).
    struct Small(std::collections::BTreeMap<u32, u8>);

    impl GuestMemory for Small {
        fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
            Some((0..len as u32).map(|i| self.0.get(&(va + i)).copied().unwrap_or(0)).collect())
        }
        fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
            for (i, &b) in bytes.iter().enumerate() {
                self.0.insert(va + i as u32, b);
            }
            Some(())
        }
        fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
            self.write_bytes(va, &value.to_le_bytes())
        }
    }

    #[test]
    fn to_unicode_ex_writes_the_keys_character() {
        let ctx = ApiContext::default();
        let mut memory = Small(Default::default());
        let _ = memory.write_bytes(0x100 + 0x10, &[0x80]); // Shift
        assert_eq!(arg_count("ToUnicodeEx"), Some(7));
        assert_eq!(dispatch(&ctx, &mut memory, "ToUnicodeEx", &[0xBA, 0x27, 0x100, 0x200, 4, 0, 0x0409_0409]).unwrap().value, 1);
        assert_eq!(memory.read_bytes(0x200, 4), Some(vec![b':', 0, 0, 0]));
        assert_eq!(dispatch(&ctx, &mut memory, "ToUnicode", &[0x70, 0x3B, 0x100, 0x200, 4, 0]).unwrap().value, 0); // F1
        assert_eq!(dispatch(&ctx, &mut memory, "ToAscii", &[b'Q' as u32, 0x10, 0x100, 0x300, 0]).unwrap().value, 1);
        assert_eq!(memory.read_bytes(0x300, 1), Some(vec![b'Q']));
    }

    #[test]
    fn to_ascii_ex_composes_dead_keys_in_the_layout_given() {
        // #694: German ´ is dead (-1, the accent written), then E types
        // é (0xE9 in the ANSI code page); flags bit 2 leaves the dead key
        // where it was; no key state: nothing.
        const GERMAN: u32 = 0x0407_0407;
        let ctx = ApiContext::default();
        let mut memory = Small(Default::default());
        assert_eq!(arg_count("ToAsciiEx"), Some(6));
        let to_ascii = |memory: &mut Small, vk: u32, scan: u32, flags: u32| dispatch(&ctx, memory, "ToAsciiEx", &[vk, scan, 0x100, 0x300, flags, GERMAN]).unwrap().value as i32;
        assert_eq!(to_ascii(&mut memory, 0xDD, 0x0D, 0), -1);
        assert_eq!(memory.read_bytes(0x300, 1), Some(vec![0xB4]));
        assert_eq!(to_ascii(&mut memory, 0x45, 0x12, 4), 1, "not changing the state: é");
        assert_eq!(memory.read_bytes(0x300, 1), Some(vec![0xE9]));
        assert_eq!(to_ascii(&mut memory, 0x58, 0x2D, 0), 2, "still waiting: ´ and x");
        assert_eq!(memory.read_bytes(0x300, 2), Some(vec![0xB4, b'x']));
        assert_eq!(to_ascii(&mut memory, 0x5A, 0x15, 0), 1);
        assert_eq!(memory.read_bytes(0x300, 1), Some(vec![b'z']));
        assert_eq!(to_ascii(&mut memory, 0xBA, 0x1A, 0), 1);
        assert_eq!(memory.read_bytes(0x300, 1), Some(vec![0xFC]), "ü");
        assert_eq!(dispatch(&ctx, &mut memory, "ToAsciiEx", &[0x0D, 0x1C, 0, 0x300, 0, GERMAN]).unwrap().value, 0, "no key state");
        // ToUnicodeEx keeps the same dead key.
        assert_eq!(dispatch(&ctx, &mut memory, "ToUnicodeEx", &[0xDD, 0x0D, 0x100, 0x200, 4, 0, GERMAN]).unwrap().value as i32, -1);
        assert_eq!(dispatch(&ctx, &mut memory, "ToAsciiEx", &[0x41, 0x1E, 0x100, 0x300, 0, GERMAN]).unwrap().value, 1);
        assert_eq!(memory.read_bytes(0x300, 1), Some(vec![0xE1]), "á");
    }

    #[test]
    fn system_errors_are_told_in_windows_words() {
        const FROM_SYSTEM: u32 = 0x1000;
        const IGNORE_INSERTS: u32 = 0x200;
        let ctx = ApiContext::default();
        let mut memory = Small(Default::default());
        let flags = FROM_SYSTEM | IGNORE_INSERTS;
        // ERROR_FILE_NOT_FOUND, as a self-extractor shows a failed CreateProcess.
        let length = format_message(&ctx, &mut memory, &[flags, 0, 2, 0, 0x400, 200, 0], false);
        let text = memory.read_bytes(0x400, length as usize).unwrap();
        assert_eq!(text, b"The system cannot find the file specified.\r\n");
        // The wide version, and a code without a text of its own.
        let length = format_message(&ctx, &mut memory, &[flags, 0, 1223, 0, 0x600, 200, 0], true);
        let units: Vec<u16> = memory.read_bytes(0x600, length as usize * 2).unwrap().chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
        assert_eq!(String::from_utf16(&units).unwrap(), "The operation was canceled by the user.\r\n");
        let length = format_message(&ctx, &mut memory, &[flags, 0, 12345, 0, 0x800, 200, 0], false);
        assert_eq!(memory.read_bytes(0x800, length as usize).unwrap(), b"Error 12345.\r\n");
        // %1 is kept with FORMAT_MESSAGE_IGNORE_INSERTS.
        assert_eq!(system_message(193), Some("%1 is not a valid Win32 application."));
    }

    #[test]
    fn imm_associate_context_ex_succeeds_without_input_methods() {
        let ctx = ApiContext::default();
        assert_eq!(arg_count("ImmAssociateContextEx"), Some(3));
        assert_eq!(dispatch(&ctx, &mut NoMemory, "ImmAssociateContextEx", &[0x10, 0, 0x10]).unwrap().value, 1);
        assert_eq!(dispatch(&ctx, &mut NoMemory, "ImmGetContext", &[0x10]).unwrap().value, 0);
    }

    #[test]
    fn char_prev_ex_steps_back_one_byte() {
        let ctx = ApiContext::default();
        let prev = |start: u32, current: u32| dispatch(&ctx, &mut NoMemory, "CharPrevExA", &[0, start, current, 0]).unwrap().value;
        assert_eq!(prev(0x1000, 0x1005), 0x1004);
        assert_eq!(prev(0x1000, 0x1000), 0x1000);
    }

    #[test]
    fn known_folders() {
        let legacy = crate::win32::security::Token::legacy();
        let known = |id: &[u8]| known_folder(&legacy, id, false);
        assert_eq!(known(&id("374DE290-123F-4565-9164-39C4925E467B")).as_deref(), Some("C:\\My Documents\\Downloads"));
        assert_eq!(known(&id("FDD39AD0-238F-46AF-ADB4-6C85480369C7")).as_deref(), Some("C:\\My Documents"));
        assert_eq!(known(&id("B4BFCC3A-DB2C-424C-B029-7FE99A87C641")).as_deref(), Some("C:\\WINDOWS\\Desktop"));
        assert_eq!(known(&id("00000000-0000-0000-0000-000000000001")), None);
        assert_eq!(known(&[]), None);
        let alice = crate::win32::security::Token::user("Alice", crate::win32::security::Sid::new(5, &[21, 1, 2, 3, 1000]), false, "C:\\Users\\Alice", false);
        let known = |id: &[u8]| known_folder(&alice, id, false);
        assert_eq!(known(&id("374DE290-123F-4565-9164-39C4925E467B")).as_deref(), Some("C:\\Users\\Alice\\Downloads"));
        assert_eq!(known(&id("3EB685DB-65F9-4CF6-A03A-E3EF65729F3D")).as_deref(), Some("C:\\Users\\Alice\\AppData\\Roaming"));
        assert_eq!(known(&id("62AB5D82-FDC1-4DC3-A9DD-070D1D495D97")).as_deref(), Some("C:\\ProgramData"));
        assert_eq!(known(&id("DFDF76A2-C82A-4D63-906A-5644AC457385")).as_deref(), Some("C:\\Users\\Public"));
        assert_eq!(known(&id("7C5A40EF-A0FB-4BFC-874A-C0F2E0B9FA8E")).as_deref(), Some("C:\\Program Files (x86)"));
        assert_eq!(known(&id("F7F1ED05-9F6D-47A2-AAAE-29D317C6F066")).as_deref(), Some("C:\\Program Files\\Common Files"));
        assert_eq!(known(&id("DE974D24-D9C6-4D3E-BF91-F4455120B917")).as_deref(), Some("C:\\Program Files (x86)\\Common Files"));
        assert_eq!(known(&id("905E63B6-C1BF-494E-B29C-65B732D3D21A")).as_deref(), Some("C:\\Program Files"));
        // UserProgramFiles: Inno Setup's {userpf} (VS Code's user installer).
        assert_eq!(known(&id("5CD7AEE2-2219-4A67-B85D-6C9CE15660CB")).as_deref(), Some("C:\\Users\\Alice\\AppData\\Local\\Programs"));
        // A 32-bit program under WOW64: ProgramFiles and ProgramFilesCommon
        // are the (x86) folders, the X64 ones the 64-bit folders (#483).
        let wow64 = |id: &[u8]| known_folder(&alice, id, true);
        assert_eq!(wow64(&id("905E63B6-C1BF-494E-B29C-65B732D3D21A")).as_deref(), Some("C:\\Program Files (x86)"));
        assert_eq!(wow64(&id("F7F1ED05-9F6D-47A2-AAAE-29D317C6F066")).as_deref(), Some("C:\\Program Files (x86)\\Common Files"));
        assert_eq!(wow64(&id("6D809377-6AF0-444B-8957-A3773F02200E")).as_deref(), Some("C:\\Program Files"));
        assert_eq!(wow64(&id("6365D5A7-0F0D-45E5-87F6-0DA56B6A4F7D")).as_deref(), Some("C:\\Program Files\\Common Files"));
        assert_eq!(wow64(&id("7C5A40EF-A0FB-4BFC-874A-C0F2E0B9FA8E")).as_deref(), Some("C:\\Program Files (x86)"));
    }

    /// GetCharacterPlacement's flags as Uniscribe's (#819).
    #[test]
    fn gcp_flags_become_script_control_and_state_bits() {
        assert_eq!(gcp_shaping(GCP_REORDER | GCP_GLYPHSHAPE), (0, 0));
        assert_eq!(gcp_shaping(GCP_NEUTRALOVERRIDE | GCP_NUMERICOVERRIDE), (1 << 21 | 1 << 22, 0));
        assert_eq!(gcp_shaping(GCP_NUMERICSLOCAL), (1 << 16, 1 << 8));
        // GCP_SYMSWAPOFF: nothing (Windows mirrors the bracket of
        // "alef ( bet" all the same, run 50315332375).
        assert_eq!(gcp_shaping(GCP_SYMSWAPOFF | GCP_DISPLAYZWG), (0, 1 << 10));
    }

    /// Without GCP_REORDER the string is in display order (#819): its
    /// right-to-left run is turned back to logical order and shaped so;
    /// with it, or with no right-to-left run, the string as it is.
    #[test]
    fn display_order_text_is_shaped_in_logical_order() {
        use crate::win32::lpk::Line;
        let units: Vec<u16> = "ab \u{5d3}\u{5d2}".encode_utf16().collect();
        // The string read as logical: "ab " at 0, the two letters at 1.
        let levels = |t: &[u16]| t.iter().map(|&u| u8::from(u >= 0x590)).collect::<Vec<u8>>();
        let seen = core::cell::RefCell::new(Vec::new());
        let shape = |t: &[u16], from: Option<&[usize]>| {
            seen.borrow_mut().push((t.to_vec(), from.map(<[usize]>::to_vec)));
            Some(Line { levels: levels(t), widths: (1..=t.len() as i32).collect(), ..Line::default() })
        };
        let placed = placed_text(&units, false, shape).unwrap();
        let logical: Vec<u16> = "ab \u{5d2}\u{5d3}".encode_utf16().collect();
        assert_eq!(placed.logical, logical);
        assert_eq!(placed.from, [0, 1, 2, 4, 3]);
        assert_eq!(seen.borrow()[1], (logical.clone(), Some(vec![0, 1, 2, 4, 3])));
        // The widths back in the caller's order.
        assert_eq!(placed.input_widths(), [1, 2, 3, 5, 4]);
        seen.borrow_mut().clear();
        let placed = placed_text(&units, true, shape).unwrap();
        assert_eq!((placed.logical, placed.from, seen.borrow().len()), (units.clone(), vec![0, 1, 2, 3, 4], 1));
        let latin: Vec<u16> = "abc".encode_utf16().collect();
        assert_eq!(placed_text(&latin, false, shape).unwrap().from, [0, 1, 2]);
    }

    /// GCP_JUSTIFY of a plain line (#819): the spaces widened, the carets
    /// moved; without spaces every character but the last.
    #[test]
    fn plain_justify_widens_the_spaces() {
        let units: Vec<u16> = "ab cd".encode_utf16().collect();
        let mut p = character_placement(&[5, 5, 4, 5, 5], 100, GCP_MAXEXTENT);
        justify_placement(&mut p, &units, 30);
        assert_eq!((p.dx.clone(), p.carets.clone(), p.width), (vec![5, 5, 10, 5, 5], vec![0, 5, 10, 20, 25], 30));
        let units: Vec<u16> = "abc".encode_utf16().collect();
        let mut p = character_placement(&[5, 5, 5], 100, GCP_MAXEXTENT);
        justify_placement(&mut p, &units, 20);
        assert_eq!((p.dx, p.width), (vec![7, 8, 5], 20));
        // A space that ends the line is kept and not widened (Windows,
        // #833: "ab cd ef " justified keeps nMaxFit 9, its last space 8).
        let units: Vec<u16> = "ab c ".encode_utf16().collect();
        let mut p = character_placement(&[5, 5, 4, 5, 4], 100, GCP_MAXEXTENT);
        justify_placement(&mut p, &units, 30);
        assert_eq!((p.dx, p.fit, p.width), (vec![5, 5, 11, 5, 4], 5, 30));
    }

    /// GetCharacterPlacementW on a bitmap face (#852), the System font's
    /// answers on Windows (runs 50331373638 and 50334625634, `gcp System
    /// ...`): the face's own characters with their bytes and advances,
    /// the others glyph 32 with no width, in display order with
    /// GCP_REORDER.
    #[test]
    fn a_bitmap_faces_placement_blanks_what_the_face_lacks() {
        let w = |t: &str| t.encode_utf16().collect::<Vec<u16>>();
        // "ab shalom cd": System's a b c d are 8 8 7 8 wide, a space 4;
        // the Hebrew letters at level 1 (their fallback's advances are
        // not the face's).
        let units = w("ab \u{5e9}\u{5dc}\u{5d5}\u{5dd} cd");
        let levels = [0, 0, 0, 1, 1, 1, 1, 0, 0, 0];
        let advances = [8, 8, 4, 9, 7, 6, 8, 4, 7, 8];
        let p = raster_placement(&units, &levels, &advances, true);
        assert_eq!(p.glyphs, [97, 98, 32, 32, 32, 32, 32, 32, 99, 100]);
        assert_eq!(p.dx, [8, 8, 4, 0, 0, 0, 0, 4, 7, 8]);
        assert_eq!(p.order, [0, 1, 2, 6, 5, 4, 3, 7, 8, 9]);
        assert_eq!(p.carets, [0, 8, 16, 19, 19, 19, 19, 20, 24, 31]);
        assert_eq!(p.classes, [1, 1, 1, 2, 2, 2, 2, 1, 1, 1]);
        assert_eq!(p.out, w("ab \u{5dd}\u{5d5}\u{5dc}\u{5e9} cd"));
        assert_eq!(p.width, 39);
        // Without GCP_REORDER: as it stands, every class 1, left edges.
        let p = raster_placement(&units, &levels, &advances, false);
        assert_eq!(p.order, [0, 1, 2, 3, 4, 5, 6, 7, 8, 9]);
        assert_eq!(p.carets, [0, 8, 16, 20, 20, 20, 20, 20, 24, 31]);
        assert_eq!(p.classes, [1; 10]);
        assert_eq!(p.out, units);
        // shalom alone: nothing wide, every caret 0.
        let p = raster_placement(&units[3..7], &[1; 4], &advances[3..7], true);
        assert_eq!((p.glyphs.clone(), p.dx.clone(), p.order.clone(), p.carets.clone(), p.width), (vec![32; 4], vec![0; 4], vec![3, 2, 1, 0], vec![0; 4], 0));
        // "shin lamed 12": the digits (level 2) class 4; the carets take
        // their side from the class at the glyph's place.
        let units = w("\u{5e9}\u{5dc} 12");
        let p = raster_placement(&units, &[1, 1, 1, 2, 2], &[9, 7, 4, 8, 8], true);
        assert_eq!(p.glyphs, [49, 50, 32, 32, 32]);
        assert_eq!(p.dx, [8, 8, 4, 0, 0]);
        assert_eq!(p.order, [4, 3, 2, 0, 1]);
        assert_eq!(p.classes, [2, 2, 2, 4, 4]);
        assert_eq!(p.carets, [20, 20, 19, 7, 15]);
        let p = raster_placement(&units, &[1, 1, 1, 2, 2], &[9, 7, 4, 8, 8], false);
        assert_eq!((p.classes, p.carets), (vec![1, 1, 1, 4, 4], vec![0, 0, 0, 4, 12]));
        // Not only complex scripts: zhe, a han character, l with a
        // stroke, RLM (at level 1: class 2, its caret a right edge).
        let p = raster_placement(&w("a\u{416}b"), &[0; 3], &[8, 11, 8], true);
        assert_eq!((p.glyphs, p.dx, p.carets), (vec![97, 32, 98], vec![8, 0, 8], vec![0, 8, 8]));
        let p = raster_placement(&w("a\u{e9}\u{142}b"), &[0; 4], &[8, 8, 4, 8], true);
        assert_eq!((p.glyphs, p.dx, p.carets), (vec![97, 233, 32, 98], vec![8, 8, 0, 8], vec![0, 8, 16, 16]));
        let p = raster_placement(&w("a\u{200f}b"), &[0, 1, 0], &[8, 0, 8], true);
        assert_eq!((p.glyphs, p.classes, p.carets), (vec![97, 32, 98], vec![1, 2, 1], vec![0, 7, 8]));
    }

    /// A letter and its one mark are the precomposed character's glyph
    /// on a bitmap face (#869, run 50362900312, uspprobe's `gcp System
    /// marks ...` lines).
    #[test]
    fn a_bitmap_faces_placement_composes_a_letter_and_its_mark() {
        let w = |t: &str| t.encode_utf16().collect::<Vec<u16>>();
        // The composed glyphs' widths in the System font.
        let composed = |byte: u8| Some(if byte == 0x9F || byte == 0x9A { 4 } else if byte == 231 { 7 } else { 8 });
        let place = |text: &str, advances: &[i32]| {
            let units = w(text);
            let p = raster_placement_in(&units, &vec![0; units.len()], advances, true, &composed);
            assert_eq!(p.out, units, "{text:?}: lpOutString keeps the characters");
            (p.glyphs, p.order, p.dx, p.carets, p.width)
        };
        assert_eq!(place("a\u{301}", &[8, 0]), (vec![225], vec![0, 0], vec![8], vec![0, 0], 8));
        assert_eq!(place("e\u{301}b", &[8, 0, 8]), (vec![233, 98], vec![0, 0, 1], vec![8, 8], vec![0, 0, 8], 16));
        assert_eq!(place("ba\u{301}", &[8, 8, 0]), (vec![98, 225], vec![0, 1, 1], vec![8, 8], vec![0, 8, 8], 16));
        assert_eq!(place("a\u{301}e\u{301}", &[8, 0, 8, 0]), (vec![225, 233], vec![0, 0, 1, 1], vec![8, 8], vec![0, 0, 8, 8], 16));
        assert_eq!(place("a\u{301} b", &[8, 0, 4, 8]), (vec![225, 32, 98], vec![0, 0, 1, 2], vec![8, 4, 8], vec![0, 0, 8, 12], 20));
        // The composed glyph's own width: Y diaeresis (0x9F) 4 where Y
        // is 10, c cedilla 7.
        assert_eq!(place("Y\u{308}", &[10, 0]), (vec![159], vec![0, 0], vec![4], vec![0, 0], 4));
        assert_eq!(place("s\u{30c}", &[7, 0]), (vec![154], vec![0, 0], vec![4], vec![0, 0], 4));
        assert_eq!(place("c\u{327}", &[7, 0]).0, [231]);
        assert_eq!(place("A\u{30a}", &[9, 0]).0, [197]);
        assert_eq!(place("n\u{303}", &[8, 0]).0, [241]);
        // Two marks, a pair with no character in the face, a mark alone
        // or after a space, a digit, a character the face lacks, and a
        // ZWJ between: nothing composed, the mark a blank glyph.
        assert_eq!(place("a\u{301}\u{301}", &[8, 0, 0]), (vec![97, 32, 32], vec![0, 1, 2], vec![8, 0, 0], vec![0, 8, 8], 8));
        assert_eq!(place("a\u{302}\u{301}", &[8, 0, 0]).0, [97, 32, 32]);
        assert_eq!(place("a\u{328}", &[8, 0]), (vec![97, 32], vec![0, 1], vec![8, 0], vec![0, 8], 8));
        assert_eq!(place("x\u{301}", &[8, 0]).0, [120, 32]);
        assert_eq!(place("\u{301}", &[0]), (vec![32], vec![0], vec![0], vec![0], 0));
        assert_eq!(place(" \u{301}", &[4, 0]), (vec![32, 32], vec![0, 1], vec![4, 0], vec![0, 4], 4));
        assert_eq!(place("1\u{301}", &[8, 0]).0, [49, 32]);
        assert_eq!(place("\u{416}\u{301}", &[0, 0]).0, [32, 32]);
        assert_eq!(place("a\u{200d}\u{301}", &[8, 0, 0]).0, [97, 32, 32]);
        // Without a face to ask, the letter's width.
        assert_eq!(raster_placement(&w("a\u{301}"), &[0; 2], &[8, 0], false).dx, [8]);
        // nGlyphs: the glyphs with GCP_GLYPHSHAPE, the characters without.
        assert_eq!((glyph_count(GCP_GLYPHSHAPE, 1, 2), glyph_count(0, 1, 2)), (1, 2));
    }

    /// GCP_JUSTIFY on the System font (#852, the same runs): every glyph
    /// but the last widened evenly, blanks and spaces too.
    #[test]
    fn a_bitmap_faces_justify_widens_every_glyph_but_the_last() {
        let w = |t: &str| t.encode_utf16().collect::<Vec<u16>>();
        let mut p = raster_placement(&w("abc"), &[0; 3], &[8, 8, 7], false);
        justify_raster(&mut p, 63);
        assert_eq!((p.dx.clone(), p.carets.clone(), p.width), (vec![28, 28, 7], vec![0, 28, 56], 63));
        // shalom to 70: 23 23 24 0, the carets right edges less one.
        let mut p = raster_placement(&w("\u{5e9}\u{5dc}\u{5d5}\u{5dd}"), &[1; 4], &[9, 7, 6, 8], true);
        justify_raster(&mut p, 70);
        assert_eq!((p.dx.clone(), p.carets.clone(), p.width), (vec![23, 23, 24, 0], vec![69, 69, 45, 22], 70));
        // "salam alaykum" to 102: the space (4) takes its 11 like a letter.
        let units = w("\u{633}\u{644}\u{627}\u{645} \u{639}\u{644}\u{64a}\u{643}\u{645}");
        let mut p = raster_placement(&units, &[1; 10], &[0, 0, 0, 0, 4, 0, 0, 0, 0, 0], true);
        justify_raster(&mut p, 102);
        assert_eq!(p.dx, [10, 11, 11, 11, 11, 15, 11, 11, 11, 0]);
        assert_eq!(p.carets, [101, 101, 90, 79, 68, 53, 42, 31, 20, 9]);
        // A target that is no wider changes nothing.
        let mut p = raster_placement(&w("abc"), &[0; 3], &[8, 8, 7], false);
        justify_raster(&mut p, 20);
        assert_eq!(p.dx, [8, 8, 7]);
        // The face's own characters with a space (run 50341476912):
        // "ab cd" 13 wider, the space takes it; "ab cd ef" 7 wider, 3
        // and 4 (the same run: 8 8 7 7 8 8 8 4).
        let mut p = raster_placement(&w("ab cd"), &[0; 5], &[8, 8, 4, 7, 8], true);
        justify_raster(&mut p, 48);
        assert_eq!((p.dx.clone(), p.carets.clone()), (vec![8, 8, 17, 7, 8], vec![0, 8, 16, 33, 40]));
        let mut p = raster_placement(&w("ab cd ef"), &[0; 8], &[8, 8, 4, 7, 8, 4, 8, 4], true);
        justify_raster(&mut p, 58);
        assert_eq!(p.dx, [8, 8, 7, 7, 8, 8, 8, 4]);
        // "abcd shin" 40 wider: no space, every glyph but the last.
        let mut p = raster_placement(&w("abcd\u{5e9}"), &[0, 0, 0, 0, 1], &[8, 8, 7, 8, 9], true);
        justify_raster(&mut p, 81);
        assert_eq!((p.dx.clone(), p.carets.clone()), (vec![20, 20, 20, 21, 0], vec![0, 20, 40, 60, 80]));
    }

    /// nGlyphs and the glyphs of a linked font, as Windows reports them
    /// (#833, runs 50312675457 and 50315332375).
    #[test]
    fn placement_counts_glyphs_only_when_shaping_is_asked_and_blanks_linked_glyphs() {
        use crate::win32::{lpk::Line, ttfont::LinkedGlyph};
        // salam: 4 characters, 3 glyphs.
        assert_eq!(glyph_count(GCP_REORDER, 3, 4), 4);
        assert_eq!(glyph_count(GCP_REORDER | GCP_GLYPHSHAPE, 3, 4), 3);
        assert_eq!(glyph_count(GCP_LIGATE, 3, 4), 3);
        assert_eq!(glyph_count(GCP_REORDER | GCP_DIACRITIC | GCP_MAXEXTENT, 5, 6), 6);
        assert_eq!((gcp_links(0), gcp_links(0x8000), gcp_links(0x4000), gcp_links(0xC001)), (0, 1 << 19, 1 << 20, 3 << 19));
        // "a", U+65E5, "b" in Tahoma: glyphs 68 3 69, lpDx 13 0 13.
        let glyph = |font: usize, glyph: u16| LinkedGlyph { font, glyph, visible: true };
        let mut line = Line { glyphs: vec![glyph(0, 68), glyph(1, 900), glyph(0, 69), glyph(0, 0)], advances: vec![13, 24, 13, 9], owners: vec![0, 1, 2, 3], widths: vec![13, 24, 13, 9], ..Line::default() };
        own_glyphs_only(&mut line, 3);
        assert_eq!(line.glyphs.iter().map(|g| (g.font, g.glyph)).collect::<Vec<_>>(), [(0, 68), (0, 3), (0, 69), (0, 3)]);
        assert_eq!((line.advances.clone(), line.widths.clone(), line.width()), (vec![13, 0, 13, 0], vec![13, 0, 13, 0], 26));
    }
}
