//! Functions from Windows versions after 95 that current programs import
//! (Notepad++ among them): fiber-local storage, slim locks and condition
//! variables, one-time initialisation, thread-pool work, the `*Ex` locale
//! functions taking locale names, and many small USER32, SHLWAPI, buffered
//! painting, DWM, crypto and shell functions (visual styles: uxtheme.rs).
//!
//! Most map onto what the subsystem already has. Where Windows 95 had no
//! such thing (the DWM, code signing, cryptographic providers), the
//! functions report what a system without those services reports, so
//! programs take their fallback paths.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::{
    kernel::pe::ImportName,
    win32::{unicode, ApiContext, ApiOutcome, GuestMemory, GuestMemoryAt},
};

const S_OK: u32 = 0;
const E_FAIL: u32 = 0x8000_4005;
const E_NOTIMPL: u32 = 0x8000_4001;
const E_INVALIDARG: u32 = 0x8007_0057;
const INVALID: u32 = u32::MAX;

pub fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "IsOS" => 1,
        "GetTickCount64" | "AreFileApisANSI" | "SetFileApisToOEM" | "SetFileApisToANSI" | "GetCaretBlinkTime" | "UnregisterApplicationRestart" => 0,
        "FlsAlloc" | "FlsGetValue" | "FlsGetValue2" | "FlsFree" | "InitializeSListHead" | "AcquireSRWLockExclusive" | "AcquireSRWLockShared" | "ReleaseSRWLockExclusive" | "ReleaseSRWLockShared" | "TryAcquireSRWLockExclusive" | "TryAcquireSRWLockShared" | "InitializeSRWLock" | "InitializeConditionVariable" | "WakeAllConditionVariable" | "WakeConditionVariable" | "InitOnceInitialize" | "CancelIo" | "IsCharLowerW" | "IsCharAlphaNumericW" | "IsCharAlphaW" | "IsCharUpperW" | "PathIsRelativeW" | "PathIsRootW" | "PathIsRootA" | "PathGetDriveNumberW" | "PathIsNetworkPathW" | "PathStripPathW" | "PathRemoveExtensionW" | "ImageNtHeader" | "IsNetworkAlive" | "_TrackMouseEvent" | "ImageList_DragShowNolock" | "DwmIsCompositionEnabled" | "CryptDestroyHash" | "CheckElevationEnabled" => 1,
        "SHDeleteKeyA" | "SHDeleteKeyW" | "DwmEnableBlurBehindWindow" | "FindNextStreamW" => 2,
        "SHDeleteValueA" | "SHDeleteValueW" => 3,
        "SHSetValueA" | "SHSetValueW" => 6,
        "FlsSetValue" | "RegisterApplicationRestart" | "GetAncestor" | "PathMatchSpecW" | "PathCanonicalizeW" | "DragQueryPoint" | "Shell_NotifyIconW" | "Shell_NotifyIconGetRect" | "IsDestinationReachableW" | "ImmSetCompositionFontW" | "DwmGetColorizationColor" | "Process32FirstW" | "Process32NextW" | "ChangeWindowMessageFilter" | "CryptReleaseContext" => 2,
        "SendInput" => 3,
        "keybd_event" => 4,
        "InitOnceComplete" | "ColorAdjustLuma" | "ColorHLSToRGB" | "GetScrollBarInfo" | "SleepConditionVariableCS" => 3,
        "ColorRGBToHLS" | "PathCompactPathExW" | "GetLocaleInfoEx" | "GetLocaleInfoW" | "SetLayeredWindowAttributes" | "ChangeWindowMessageFilterEx" | "NotifyWinEvent" | "GetFinalPathNameByHandleW" | "FindFirstStreamW" | "QueryFullProcessImageNameW" | "GetFileInformationByHandleEx" | "InitOnceBeginInitialize" | "InitOnceExecuteOnce" | "SleepConditionVariableSRW" | "SHOpenFolderAndSelectItems" | "DwmSetWindowAttribute" | "DwmGetWindowAttribute" | "CryptHashData" | "ConvertStringSecurityDescriptorToSecurityDescriptorW" | "LoadIconMetric" | "CertGetCertificateContextProperty" | "GetApplicationRestartSettings" => 4,
        "CompareStringOrdinal" | "GetProductInfo" | "mouse_event" | "CryptAcquireContextW" | "CryptCreateHash" | "CryptGetHashParam" | "LoadIconWithScaleDown" | "SHParseDisplayName" => 5,
        "CopyFileExW" | "ReplaceFileW" | "ImmSetCompositionStringW" | "SHGetValueA" | "SHGetValueW" => 6,
        "SystemParametersInfoForDpi" | "SetCoalescableTimer" | "DwmDefWindowProc" => 5,
        "GetTextExtentExPointW" | "GetTextExtentExPointA" | "RegGetValueW" | "RegGetValueA" => 7,
        "ReadDirectoryChangesW" | "GetVolumeInformationByHandleW" => 8,
        "FindFirstChangeNotificationA" => 3,
        "CompareStringEx" | "LCMapStringEx" => 9,
        "AlphaBlend" | "TransparentBlt" => 11,
        "GradientFill" => 6,
        "ReportEventW" | "ReportEventA" => 9,
        "DeregisterEventSource" | "SetCaretBlinkTime" => 1,
        // Layered windows (Qt 5 will not start without them: VLC).
        "UpdateLayeredWindow" => 9,
        "UpdateLayeredWindowIndirect" => 2,
        "GetLayeredWindowAttributes" => 4,
        // Vista-era functions 32-bit installers import (WiX's Burn).
        "RtlGetVersion" | "CloseEventLog" | "Wow64DisableWow64FsRedirection" | "Wow64RevertWow64FsRedirection"
        | "Wow64EnableWow64FsRedirection" => 1,
        "ProcessIdToSessionId" | "GetComputerNameW" | "GetSystemWow64DirectoryW" | "GetSystemWow64DirectoryA" | "SHAutoComplete" | "OpenEventLogW"
        | "DecryptFileW" => 2,
        "SystemFunction040" | "SystemFunction041" | "StrRetToStrW" => 3,
        // (condition mask as two stack slots, type mask, condition)
        "VerSetConditionMask" | "IUnknown_QueryService" | "StrRetToBufW" | "QISearch" => 4,
        // (info, type mask, condition mask as two stack slots)
        "RtlVerifyVersionInfo" => 4,
        "InitiateSystemShutdownExW" => 6,
        "SetNamedSecurityInfoW" => 7,
        _ => return None,
    })
}

/// Ordinal-only SHLWAPI exports.
pub fn shlwapi_ordinal(ordinal: u16) -> Option<&'static str> {
    Some(match ordinal {
        176 => "IUnknown_QueryService",
        219 => "QISearch",
        437 => "IsOS",
        _ => return None,
    })
}

/// IsOS's answer for `feature` (an OS_* value of shlwapi.h): Windows 10
/// Pro on a 64-bit machine, not a server, not in a domain; or Windows 95
/// for a program told it runs there. `x64` is whether the asking process
/// is 64-bit (a 32-bit one on NT runs under WOW64).
pub fn is_os(feature: u32, windows_95: bool, x64: bool) -> bool {
    if windows_95 {
        // OS_WINDOWS, OS_WIN95ORGREATER, OS_WIN95_GOLD.
        return matches!(feature, 0 | 2 | 16);
    }
    match feature {
        // OS_NT, OS_NT4ORGREATER, OS_WIN2000ORGREATER, OS_XPORGREATER,
        // OS_PROFESSIONAL, OS_FASTUSERSWITCHING, OS_WELCOMELOGONUI.
        1 | 3 | 7 | 18 | 20 | 26 | 27 => true,
        // OS_WOW6432.
        30 => !x64,
        _ => false,
    }
}

/// Ordinal-only COMCTL32 exports (version 6).
pub fn comctl32_ordinal(ordinal: u16) -> Option<&'static str> {
    Some(match ordinal {
        380 => "LoadIconMetric",
        381 => "LoadIconWithScaleDown",
        _ => return None,
    })
}

fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, dll: &str, name: &str, args: &[u32]) -> u32 {
    crate::win32::dispatch_with_memory(ctx, memory, dll, &ImportName::ByName(name.into()), args, 0)
        .map(|o| o.value)
        .unwrap_or(0)
}

/// [`call`] with the program's own arguments passed on: an A function's
/// text in the code page, as the program's call has it (#706, #728).
fn forward(ctx: &ApiContext, memory: &mut dyn GuestMemory, dll: &str, name: &str, args: &[u32]) -> u32 {
    crate::win32::dispatch_forwarded(ctx, memory, dll, &ImportName::ByName(name.into()), args, 0)
        .map(|o| o.value)
        .unwrap_or(0)
}

const KEY_SET_VALUE: u32 = 0x2;

/// The key SHSetValue and SHDeleteValue work on: `key` itself for a NULL or
/// empty subkey, else the one `open(ctx, memory, slot)` opens or makes
/// (its status when that fails).
fn subkey_key(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    (key, subkey, wide): (u32, u64, bool),
    open: impl FnOnce(&ApiContext, &mut dyn GuestMemory, u32) -> u32,
) -> Result<u32, u32> {
    let first = memory.read_bytes_at(subkey, if wide { 2 } else { 1 }).unwrap_or_default();
    if subkey == 0 || first.iter().all(|&b| b == 0) {
        return Ok(key);
    }
    let slot = ctx.shared.borrow_mut().heap.alloc(8).unwrap_or(0);
    let status = open(ctx, memory, slot);
    let opened = memory.read_u32(slot).unwrap_or(0);
    ctx.shared.borrow_mut().heap.free(slot);
    if status != 0 {
        return Err(status);
    }
    Ok(opened)
}

fn set_error(ctx: &ApiContext, code: u32) {
    ctx.shared.borrow_mut().last_error = code;
}

fn counted(memory: &mut dyn GuestMemory, va: u64, count: u32) -> Vec<u16> {
    if count as i32 == -1 {
        return unicode::read_wstr_at(memory, va);
    }
    let bytes = memory.read_bytes_at(va, count as usize * 2).unwrap_or_default();
    bytes.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect()
}

fn write_wide(memory: &mut dyn GuestMemory, va: u64, text: &[u16]) {
    unicode::write_wide_at(memory, va, text, true);
}

/// A unit's simple upper case (one unit for one: "ß" stays), as
/// RtlUpcaseUnicodeChar gives it.
pub(crate) fn simple_upper(unit: u16) -> u16 {
    let Some(c) = char::from_u32(unit as u32) else { return unit };
    let mut upper = c.to_uppercase();
    match (upper.next(), upper.next()) {
        (Some(u), None) if (u as u32) < 0x10000 => u as u32 as u16,
        _ => unit,
    }
}

/// One-time initialisation of a 64-bit program: the function and its
/// context kept and passed whole, wherever they lie (#280).
pub fn call64(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u64]) -> Option<u64> {
    let arg = |i: usize| args.get(i).copied().unwrap_or(0);
    Some(match name {
        "InitOnceExecuteOnce" => {
            // (once, function, parameter, &context)
            use crate::win32::once::Begin;
            // The once and the context's out whole, wherever they lie (#1963).
            let (once, context_at) = (arg(0), arg(3));
            match crate::win32::once::begin(ctx, memory, once, 0) {
                Begin::Done(context) => {
                    if context_at != 0 {
                        let _ = memory.write_ptr_at(context_at, context);
                    }
                    return Some(1);
                }
                Begin::Pending => {}
                _ => return Some(0),
            }
            let result = memory.call_guest_at(arg(1), &[arg(0), arg(2), arg(3)]).unwrap_or(0) as u32;
            if crate::win32::sync::leaving(memory) {
                return Some(0); // (Under way for good, #2655.)
            }
            let context = if result != 0 && context_at != 0 { memory.read_ptr_at(context_at).unwrap_or(0) & !3 } else { 0 };
            let flags = if result != 0 { 0 } else { crate::win32::once::INIT_FAILED };
            let _ = crate::win32::once::complete(ctx, memory, once, flags, context);
            u64::from(result)
        }
        _ => return None,
    })
}

pub fn dispatch(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u32]) -> Option<ApiOutcome> {
    let count = arg_count(name)?;
    if args.len() < count {
        return None;
    }
    let ok = |value: u32| Some(ApiOutcome::new(value, count));
    // A 64-bit program's pointer argument whole: its strings, structures
    // and outs may be above 4 GiB (#2080).
    let whole = |i: usize| crate::win32::x64::whole_arg(ctx, args, i);
    let lcid = 0x0409;
    match name {
        // ── KERNEL32 ──
        "GetTickCount64" => {
            let ticks = ctx.shared.borrow().ticks();
            return Some(ApiOutcome::wide(ticks, count));
        }
        // The code page of the process's A file functions (#1852): ANSI
        // until SetFileApisToOEM, which (no return value) switches every
        // thread's to the OEM one; SetFileApisToANSI switches back.
        "AreFileApisANSI" => ok(u32::from(!ctx.shared.borrow().file_apis_oem)),
        "SetFileApisToOEM" | "SetFileApisToANSI" => {
            ctx.shared.borrow_mut().file_apis_oem = name == "SetFileApisToOEM";
            ok(0)
        }
        // Fiber-local storage is a thread-local slot whose values each
        // fiber has of its own (`nt6::fiber` switches them, and calls the
        // callback for a deleted fiber's values, #2152).
        "FlsAlloc" => {
            let index = call(ctx, memory, "KERNEL32.dll", "TlsAlloc", &[]);
            if index != u32::MAX {
                crate::win32::nt6::fiber::fls_allocated(ctx, index, crate::win32::x64::whole_arg(ctx, args, 0));
            }
            ok(index)
        }
        "FlsGetValue" => ok(call(ctx, memory, "KERNEL32.dll", "TlsGetValue", &[args[0]])),
        "FlsSetValue" => ok(call(ctx, memory, "KERNEL32.dll", "TlsSetValue", &[args[0], args[1]])),
        // FlsGetValue2 (Windows 11 24H2): the last error stays as it was.
        "FlsGetValue2" => {
            let error = ctx.shared.borrow().last_error;
            let value = call(ctx, memory, "KERNEL32.dll", "TlsGetValue", &[args[0]]);
            ctx.shared.borrow_mut().last_error = error;
            ok(value)
        }
        "FlsFree" => {
            let freed = call(ctx, memory, "KERNEL32.dll", "TlsFree", &[args[0]]);
            if freed != 0 {
                crate::win32::nt6::fiber::fls_freed(ctx, args[0]);
            }
            ok(freed)
        }
        // (The initialisers write at the whole address: Chromium's locks
        // and condition variables are in its heap above 4 GiB, and one
        // written at the low half cleared other memory.)
        "InitializeSListHead" => {
            let _ = memory.write_bytes_at(crate::win32::x64::whole_arg(ctx, args, 0), &[0u8; 16]);
            ok(0)
        }
        // Slim reader/writer locks (see sync.rs and native.rs: 64-bit
        // programs take and give them back in their own code and come here
        // to wait) and condition variables.
        "InitializeSRWLock" | "InitializeConditionVariable" => {
            let _ = memory.write_ptr_at(crate::win32::x64::whole_arg(ctx, args, 0), 0);
            ok(0)
        }
        // (Each lock and condition variable at its whole address: a 64-bit
        // program's may be above 4 GiB, #1982.)
        "AcquireSRWLockExclusive" | "AcquireSRWLockShared" => {
            crate::win32::sync::srw_acquire(ctx, memory, crate::win32::x64::whole_arg(ctx, args, 0), name.ends_with("Exclusive"));
            ok(0)
        }
        "ReleaseSRWLockExclusive" | "ReleaseSRWLockShared" => {
            crate::win32::sync::srw_release(ctx, memory, crate::win32::x64::whole_arg(ctx, args, 0), name.ends_with("Exclusive"));
            ok(0)
        }
        "WakeAllConditionVariable" | "WakeConditionVariable" => {
            crate::win32::sync::wake(ctx, crate::win32::x64::whole_arg(ctx, args, 0), name == "WakeAllConditionVariable");
            ok(0)
        }
        "TryAcquireSRWLockExclusive" | "TryAcquireSRWLockShared" => {
            ok(u32::from(crate::win32::sync::srw_try(memory, crate::win32::x64::whole_arg(ctx, args, 0), name.ends_with("Exclusive"))))
        }
        "SleepConditionVariableSRW" | "SleepConditionVariableCS" => {
            // (condition, lock, timeout[, flags]): give up the lock, sleep
            // until woken, take the lock again.
            // (A thread that comes off the CPU makes the call again: see
            // `sleep_condition`.)
            let section = name == "SleepConditionVariableCS";
            let shared_mode = !section && args[3] & 1 != 0;
            let (cv, lock) = (crate::win32::x64::whole_arg(ctx, args, 0), crate::win32::x64::whole_arg(ctx, args, 1));
            let release = |ctx: &ApiContext, memory: &mut dyn GuestMemory| match (lock, section) {
                (0, _) => {}
                (_, true) => crate::win32::sync::leave_section(ctx, memory, lock),
                (_, false) => crate::win32::sync::srw_release(ctx, memory, lock, !shared_mode),
            };
            let acquire = |ctx: &ApiContext, memory: &mut dyn GuestMemory| match (lock, section) {
                (0, _) => true,
                (_, true) => crate::win32::sync::enter_section(ctx, memory, lock, true) != 0,
                (_, false) => crate::win32::sync::srw_acquire(ctx, memory, lock, !shared_mode),
            };
            let id = if section { "SleepConditionVariableCS" } else { "SleepConditionVariableSRW" };
            let key = [cv, lock, u64::from(args[2]), u64::from(shared_mode)];
            let Some(woken) = crate::win32::sync::sleep_condition(ctx, memory, id, &key, release, acquire) else {
                return ok(0);
            };
            if !woken {
                ctx.shared.borrow_mut().last_error = 1460; // ERROR_TIMEOUT
            }
            ok(u32::from(woken))
        }
        // One-time initialisation (win32::once).
        "InitOnceInitialize" => {
            let _ = memory.write_ptr_at(crate::win32::x64::whole_arg(ctx, args, 0), 0);
            ok(0)
        }
        "InitOnceBeginInitialize" => {
            // (once, flags, &pending, &context), the pointers whole (#1963)
            use crate::win32::once::Begin;
            let w = |i: usize| crate::win32::x64::whole_arg(ctx, args, i);
            let (pending, context) = match crate::win32::once::begin(ctx, memory, w(0), args[1]) {
                Begin::Done(context) => (false, context),
                Begin::Pending => (true, 0),
                // The call is made again.
                Begin::OffCpu => return ok(0),
                Begin::NotDone => {
                    set_error(ctx, 31); // ERROR_GEN_FAILURE
                    return ok(0);
                }
                Begin::Invalid => {
                    set_error(ctx, 87); // ERROR_INVALID_PARAMETER
                    return ok(0);
                }
            };
            let _ = memory.write_u32_at(w(2), u32::from(pending));
            if w(3) != 0 {
                let _ = memory.write_ptr_at(w(3), context);
            }
            ok(1)
        }
        "InitOnceComplete" => {
            // (once, flags, context), the once and its context whole
            let w = |i: usize| crate::win32::x64::whole_arg(ctx, args, i);
            match crate::win32::once::complete(ctx, memory, w(0), args[1], w(2)) {
                Ok(()) => ok(1),
                Err(lost) => {
                    set_error(ctx, if lost { 183 } else { 87 }); // ERROR_ALREADY_EXISTS, ERROR_INVALID_PARAMETER
                    ok(0)
                }
            }
        }
        "InitOnceExecuteOnce" => {
            // (once, function, parameter, &context)
            // (A 32-bit program's: a 64-bit one's is `call64`.)
            use crate::win32::once::Begin;
            let w = |i: usize| crate::win32::x64::whole_arg(ctx, args, i);
            match crate::win32::once::begin(ctx, memory, w(0), 0) {
                Begin::Done(context) => {
                    if w(3) != 0 {
                        let _ = memory.write_ptr_at(w(3), context);
                    }
                    return ok(1);
                }
                Begin::Pending => {}
                _ => return ok(0),
            }
            let result = memory.call_guest(args[1], &[args[0], args[2], args[3]]).unwrap_or(0); // guard: values (a 32-bit program's)
            if crate::win32::sync::leaving(memory) {
                return ok(0); // (Under way for good, #2655.)
            }
            let context = if result != 0 && w(3) != 0 { memory.read_ptr_at(w(3)).unwrap_or(0) & !3 } else { 0 };
            let flags = if result != 0 { 0 } else { crate::win32::once::INIT_FAILED };
            let _ = crate::win32::once::complete(ctx, memory, w(0), flags, context);
            ok(result)
        }
        // Locale-name forms of the locale functions: the user's locale,
        // but for the order (and Turkish case) a locale sorts with (#1650).
        "CompareStringEx" | "LCMapStringEx" => {
            let va = crate::win32::x64::whole_arg(ctx, args, 0);
            let sort = if va == 0 { lcid } else { crate::win32::collate::tailor::lcid_of_name(&String::from_utf16_lossy(&unicode::read_wstr_at(memory, va))) };
            let function = if name == "CompareStringEx" { "CompareStringW" } else { "LCMapStringW" };
            // The strings at their whole addresses for the W function: a
            // .NET program's are in its GC heap above 4 GiB, and cut, two
            // type names in WPF's XAML reader compared equal (#1995).
            let wide: Vec<u64> = (0..6).map(|i| if i == 0 { u64::from(sort) } else { crate::win32::x64::whole_arg(ctx, args, i) }).collect();
            let narrow = [sort, args[1], args[2], args[3], args[4], args[5]];
            ok(crate::win32::x64::as_call(ctx, &wide, || call(ctx, memory, "KERNEL32.dll", function, &narrow)))
        }
        "GetLocaleInfoW" => ok(get_locale_info(ctx, memory, args[0], args[1], whole(2), args[3], true)),
        // (name, type, buffer, capacity): NULL and the system default are
        // the user's locale.
        "GetLocaleInfoEx" => {
            // The name whole: a .NET program's is in its GC heap (#1995).
            let name = crate::win32::x64::whole_arg(ctx, args, 0);
            let asked = (name != 0).then(|| String::from_utf16_lossy(&unicode::read_wstr_at(memory, name)));
            match named_locale_value(asked.as_deref(), args[1] & 0x0FFF_FFFF) {
                Some(Some(text)) => ok(give_locale_text(ctx, memory, text, args[1], whole(2), args[3], true)),
                Some(None) => ok(get_locale_info(ctx, memory, LOCALE_USER_DEFAULT, args[1], whole(2), args[3], true)),
                // No locale's name (#2298).
                None => {
                    set_error(ctx, 87); // ERROR_INVALID_PARAMETER
                    ok(0)
                }
            }
        }
        // (string, count, string, count, ignore case): code units, without
        // case by their simple upper case (RtlUpcaseUnicodeChar: "_" after
        // "a"); 0 and ERROR_INVALID_PARAMETER for a NULL string.
        "CompareStringOrdinal" => {
            if whole(0) == 0 || whole(2) == 0 {
                set_error(ctx, 87);
                return ok(0);
            }
            let mut a = counted(memory, whole(0), args[1]);
            let mut b = counted(memory, whole(2), args[3]);
            if args[4] != 0 {
                a = a.into_iter().map(simple_upper).collect();
                b = b.into_iter().map(simple_upper).collect();
            }
            ok((a.cmp(&b) as i32 + 2) as u32)
        }
        "GetProductInfo" => {
            let _ = memory.write_u32_at(whole(4), 0x30); // PRODUCT_PROFESSIONAL
            ok(1)
        }
        "RegisterApplicationRestart" | "UnregisterApplicationRestart" => ok(S_OK),
        "GetApplicationRestartSettings" => ok(0x8007_0490), // HRESULT(ERROR_NOT_FOUND)
        "QueryFullProcessImageNameW" => {
            // (The buffer and the count whole, #2007.)
            let (buffer, count_at) = (crate::win32::x64::whole_arg(ctx, args, 2), crate::win32::x64::whole_arg(ctx, args, 3));
            let capacity = memory.read_u32_at(count_at).unwrap_or(0);
            let length = crate::win32::x64::as_call(ctx, &[0, buffer, u64::from(capacity)], || call(ctx, memory, "KERNEL32.dll", "GetModuleFileNameW", &[0, buffer as u32, capacity]));
            let _ = memory.write_u32_at(count_at, length);
            ok(u32::from(length != 0))
        }
        // The final path is nt's, the one implementation 64-bit programs
        // reach (#1959): a 32-bit call goes to it too, with its arguments
        // widened.
        "GetFinalPathNameByHandleW" => {
            let wide: Vec<u64> = args[..count].iter().map(|&a| u64::from(a)).collect();
            crate::win32::nt::call(ctx, memory, name, &wide).map(|o| ApiOutcome::new(o.wide.map_or(o.value, |w| w as u32), count))
        }
        "GetFileInformationByHandleEx" => {
            set_error(ctx, 50); // ERROR_NOT_SUPPORTED
            ok(0)
        }
        // (file, name, name size, &serial, &longest name, &flags, file
        // system, its size): GetVolumeInformationW of the file's volume
        // (#1914, Sublime Text; `api1914.c`'s `vol-*` lines): no file
        // ERROR_INVALID_HANDLE, a file system's buffer without room for
        // its terminator ERROR_BAD_LENGTH (the label written by then).
        "GetVolumeInformationByHandleW" => {
            let Some(path) = ctx.shared.borrow().file_paths.get(&args[0]).cloned() else {
                set_error(ctx, 6);
                return ok(0);
            };
            let absolute = crate::win32::crt::absolute(ctx, &path);
            let root: Vec<u8> = match absolute.get(1) {
                Some(b':') => [&absolute[..2], b"\\"].concat(),
                // \\server\share\: up to its fourth backslash.
                _ => {
                    let end = absolute.iter().enumerate().filter(|(_, &b)| b == b'\\').nth(3).map_or(absolute.len(), |(at, _)| at + 1);
                    absolute[..end].to_vec()
                }
            };
            let system = crate::win32::crt::drive_file_system(root.first().copied().unwrap_or(b'C')).0;
            // (Too small: only the label is written.)
            let small = whole(6) != 0 && args[7] as usize <= system.encode_utf16().count();
            let units: Vec<u16> = String::from_utf8_lossy(&root).encode_utf16().chain([0]).collect();
            let Some(at) = ctx.shared.borrow_mut().heap.alloc(units.len() as u32 * 2) else { return ok(0) };
            let _ = memory.write_bytes(at, &units.iter().flat_map(|u| u.to_le_bytes()).collect::<Vec<u8>>());
            // (The buffers and outs handed on whole, #2080.)
            let mut narrow = vec![at];
            narrow.extend_from_slice(&args[1..8]);
            let mut own: Vec<u64> = (0..8).map(|i| if i == 0 { u64::from(at) } else { whole(i) }).collect();
            if small {
                narrow[3..].fill(0);
                own[3..].fill(0);
            }
            let done = crate::win32::x64::as_call(ctx, &own, || call(ctx, memory, "KERNEL32.dll", "GetVolumeInformationW", &narrow));
            ctx.shared.borrow_mut().heap.free(at);
            if small && done != 0 {
                set_error(ctx, 24); // ERROR_BAD_LENGTH
                return ok(0);
            }
            ok(done)
        }
        "FindFirstStreamW" => {
            set_error(ctx, 38); // ERROR_HANDLE_EOF: no alternate streams
            ok(INVALID)
        }
        // (search, data): of a search FindFirstStreamW began, and it
        // begins none. The data stays as it was (#2588).
        "FindNextStreamW" => {
            set_error(ctx, 6); // ERROR_INVALID_HANDLE
            ok(0)
        }
        // (from, to, progress, its data, &cancel, flags): the paths whole
        // to CopyFileW (#2019).
        "CopyFileExW" => {
            let whole = [crate::win32::x64::whole_arg(ctx, args, 0), crate::win32::x64::whole_arg(ctx, args, 1), u64::from(args[5] & 1)];
            ok(crate::win32::x64::with_whole(ctx, &whole, || call(ctx, memory, "KERNEL32.dll", "CopyFileW", &[args[0], args[1], args[5] & 1])))
        }
        // ReplaceFile(replaced, replacement, backup, ...): the replacement
        // takes the replaced file's place.
        // (The paths whole, #2019.)
        "ReplaceFileW" => {
            let path = |memory: &mut dyn GuestMemory, index: usize| {
                let va = crate::win32::x64::whole_arg(ctx, args, index);
                (va != 0).then(|| crate::win32::crt::wide_path(&unicode::read_wstr_at(memory, va)))
            };
            let (replaced, replacement, backup) = (path(memory, 0), path(memory, 1), path(memory, 2));
            // (A plain rename over a file nobody has open is MoveFileEx's.)
            if let (Some(replaced), Some(replacement)) = (replaced, replacement) {
                match crate::win32::replacefile::replace(ctx, &replaced, &replacement, backup.as_deref()) {
                    Some(Ok(())) => return ok(1),
                    Some(Err(code)) => {
                        set_error(ctx, code);
                        return ok(0);
                    }
                    None => {}
                }
            }
            let whole = [crate::win32::x64::whole_arg(ctx, args, 1), crate::win32::x64::whole_arg(ctx, args, 0), 1];
            ok(crate::win32::x64::with_whole(ctx, &whole, || call(ctx, memory, "KERNEL32.dll", "MoveFileExW", &[args[1], args[0], 1])))
        }
        // A socket's receives end cancelled (#1517), a folder watch's
        // calls (#1831); a file or console with none under way TRUE, no
        // handle ERROR_INVALID_HANDLE (#1851): `ipc`'s CancelIo, which
        // answers for every handle.
        "CancelIo" => {
            let wide = [u64::from(args[0])];
            crate::win32::ipc::call(ctx, memory, "CancelIo", &wide).map(|o| ApiOutcome::new(o.wide.map_or(o.value, |w| w as u32), count))
        }
        // Folder change notifications (#1831).
        "ReadDirectoryChangesW" | "FindFirstChangeNotificationA" => crate::win32::dirwatch::dispatch(ctx, memory, name, args),
        "Process32FirstW" | "Process32NextW" => {
            set_error(ctx, 18); // ERROR_NO_MORE_FILES
            ok(0)
        }
        // ReportEvent(source, type, category, id, sid, strings, data size,
        // strings, data): shown on the console, as an event log would keep it.
        "ReportEventW" | "ReportEventA" => {
            let size = u64::from(memory.ptr_size());
            let mut texts = Vec::new();
            // (The array and its strings whole.)
            for index in 0..u64::from((args[5] & 0xFFFF).min(16)) {
                let text = memory.read_ptr_at(whole(7) + index * size).unwrap_or(0);
                texts.push(if name == "ReportEventW" {
                    String::from_utf16_lossy(&unicode::read_wstr_at(memory, text))
                } else {
                    String::from_utf8_lossy(&crate::win32::read_cstr_at(memory, text)).into_owned()
                });
            }
            eprintln!("[event log] type {:#x} id {:#x}: {}", args[1], args[3], texts.join(" | "));
            ok(1)
        }
        "DeregisterEventSource" => ok(1),
        // An event log that takes nothing (ReportEvent shows what it is
        // given).
        "OpenEventLogW" => ok(0x5E1),
        "CloseEventLog" => ok(1),
        // Programs run in the user's session.
        "ProcessIdToSessionId" => {
            let _ = memory.write_u32_at(whole(1), 1);
            ok(1)
        }
        // (buffer, &size in characters)
        "GetComputerNameW" => {
            let name: Vec<u16> = crate::win32::security::token::COMPUTER.encode_utf16().collect();
            let capacity = memory.read_u32_at(whole(1)).unwrap_or(0) as usize;
            if capacity <= name.len() {
                let _ = memory.write_u32_at(whole(1), name.len() as u32 + 1);
                set_error(ctx, 111); // ERROR_BUFFER_OVERFLOW
                return ok(0);
            }
            write_wide(memory, whole(0), &name);
            let _ = memory.write_u32_at(whole(1), name.len() as u32);
            ok(1)
        }
        // 64-bit Windows' system folder for 32-bit programs (#37), in
        // either form: Inno Setup 5 takes Windows for 32-bit without the
        // A one (#1874). Too small a buffer: the size needed, nothing
        // written, no last error (run 51528968809, wow1874.c).
        "GetSystemWow64DirectoryW" | "GetSystemWow64DirectoryA" => {
            let path = crate::win32::crt::SYSWOW64;
            if (args[1] as usize) <= path.len() {
                return ok(path.len() as u32 + 1);
            }
            if name.ends_with('W') {
                write_wide(memory, whole(0), &path.encode_utf16().collect::<Vec<_>>());
            } else {
                let mut bytes = path.as_bytes().to_vec();
                bytes.push(0);
                let _ = memory.write_bytes_at(whole(0), &bytes);
            }
            ok(path.len() as u32)
        }
        "VerSetConditionMask" => {
            let (mut mask, types, condition) = (args[0] as u64 | (args[1] as u64) << 32, args[2], args[3] as u64 & 7);
            for bit in 0..8 {
                if types & (1 << bit) != 0 {
                    mask |= condition << (bit * 3);
                }
            }
            Some(ApiOutcome::wide(mask, count))
        }
        "SHAutoComplete" => ok(S_OK),
        // IsOS(feature): what the system is, as the version programs are
        // told says. NSIS asks for OS_WOW6432 before it writes the 64-bit
        // view of the registry (Firefox's installer, `SetRegView 64`).
        "IsOS" => {
            let (windows_95, x64) = {
                let shared = ctx.shared.borrow();
                (!shared.x64 && !shared.needs_nt, shared.x64)
            };
            ok(u32::from(is_os(args[0], windows_95, x64)))
        }
        // NTDLL's: the real version (`os_version`), in the layout of
        // GetVersionExW's (RTL_OSVERSIONINFOW, or the Ex form with its
        // product type), STATUS_SUCCESS. On Windows it is the one version
        // query no compatibility shim lowers, so programs without a
        // Windows 10 manifest use it to tell Windows 10 from 8: WiX's Burn,
        // the .NET runtime (Environment.OSVersion), IrfanView's installer
        // (which leaves its uninstall shortcut out on Windows 8 only).
        "RtlGetVersion" => {
            unicode::write_version_info(memory, whole(0), &unicode::os_version(ctx), true);
            ok(0)
        }
        // NTDLL's RtlVerifyVersionInfo(info, type mask, condition mask):
        // VerifyVersionInfoW's comparison against the real version, as
        // RtlGetVersion tells it; STATUS_SUCCESS when it matches,
        // STATUS_REVISION_MISMATCH when not. WPF's PresentationNative
        // answers its IsWindows*OrGreater with it (#468): with each one
        // false, OSVersionHelper.GetOsVersion threw "Could not detect OS!"
        // the first time text needed a composite font (ILSpy's tree).
        "RtlVerifyVersionInfo" => {
            if args[1] == 0 || args[2] | args[3] == 0 {
                return ok(0xC000_000D); // STATUS_INVALID_PARAMETER
            }
            // (The structure whole, before the condition mask's two
            // halves, #2094.)
            let matches = unicode::version_matches(memory, crate::win32::x64::whole_arg(ctx, args, 0), args, true, unicode::os_version(ctx));
            ok(if matches { 0 } else { 0xC000_0059 }) // STATUS_REVISION_MISMATCH
        }
        // The calling thread's file system redirector (`crt::wow64_path`):
        // Wow64DisableWow64FsRedirection(&old value) turns it off and
        // gives what Wow64RevertWow64FsRedirection(old value) puts back
        // (1: it was off); Wow64EnableWow64FsRedirection(on).
        "Wow64DisableWow64FsRedirection" => {
            let was_off = !set_fs_redirection(ctx, false);
            let _ = memory.write_ptr_at(whole(0), u64::from(was_off));
            ok(1)
        }
        "Wow64RevertWow64FsRedirection" => {
            set_fs_redirection(ctx, args[0] == 0);
            ok(1)
        }
        "Wow64EnableWow64FsRedirection" => {
            set_fs_redirection(ctx, args[0] & 0xFF != 0);
            ok(1)
        }
        // RtlEncryptMemory / RtlDecryptMemory(buffer, length, flags): for
        // memory only this process reads, kept as it is.
        "SystemFunction040" | "SystemFunction041" => ok(0),
        // IUnknown_QueryService: nothing offers services.
        "IUnknown_QueryService" => {
            if whole(3) != 0 {
                let _ = memory.write_ptr_at(whole(3), 0);
            }
            ok(E_NOTIMPL)
        }
        // (that, table, riid, ppv): `win32::qisearch`, #2198.
        "QISearch" => ok(crate::win32::qisearch::qi_search(memory, whole(0), whole(1), whole(2), whole(3))),
        // Encrypted files are not kept, so there is nothing to decrypt;
        // file security is the folder's.
        "DecryptFileW" => ok(1),
        "SetNamedSecurityInfoW" => ok(0),
        // No restarts started by programs.
        "InitiateSystemShutdownExW" => {
            set_error(ctx, 5); // ERROR_ACCESS_DENIED
            ok(0)
        }
        // ── USER32 ──
        // The caret's blink (#630): on this long, then off as long;
        // INFINITE: it does not blink. The user's CursorBlinkRate until a
        // program sets another, which is every program's and the shell's
        // until log-off, as on Windows (#655).
        "GetCaretBlinkTime" => ok(crate::win32::caret::blink_ms("HKEY_CURRENT_USER")),
        "SetCaretBlinkTime" => {
            crate::win32::caret::set_session_blink(args[0]);
            let mut shared = ctx.shared.borrow_mut();
            shared.gui.caret_blink = args[0];
            shared.gui.caret_since = crate::win32::caret::now_us();
            shared.gui.mark_layer_dirty();
            ok(1)
        }
        // (window, colour key, alpha, LWA_* flags): the window shows
        // what is behind it at that alpha, or where it has that colour
        // (#288).
        "SetLayeredWindowAttributes" => {
            if std::env::var_os("OTW_TRACE_EMBED").is_some() {
                eprintln!("[layered] SetLayeredWindowAttributes {:#x} key {:#x} alpha {} flags {:#x}", args[0], args[1], args[2], args[3]);
            }
            // (A window without the style, or flags that are not LWA_*:
            // refused, #2393.)
            if not_layered(ctx, args[0]) || args[3] & !3 != 0 && ctx.shared.borrow().gui.window(args[0]).is_some() {
                set_error(ctx, 87); // ERROR_INVALID_PARAMETER
                return ok(0);
            }
            let layering = crate::win32::see_through::Layering::attributes(args[1], args[2] as u8, args[3]);
            // (The first for a window made layered: now it shows, erased
            // and painted anew, #2120: RDW_INVALIDATE | RDW_ERASE |
            // RDW_ALLCHILDREN | RDW_FRAME. So are the first after a
            // picture: what the window shows is its own painting again,
            // and a program that waits for that WM_PAINT waited for ever,
            // #2393.)
            let first = ctx.shared.borrow().gui.window(args[0]).is_some_and(|w| w.layered_attributes.flags.is_none());
            let set = set_layering(ctx, memory, args[0], layering);
            if let Some(window) = ctx.shared.borrow_mut().gui.window_mut(args[0]) {
                window.layered_attributes.set(args[1], args[2] as u8, args[3]);
            }
            if first && set != 0 {
                call(ctx, memory, "USER32.dll", "RedrawWindow", &[args[0], 0, 0, 0x485]); // guard: values (a window: 32 bits on Windows too)
            }
            ok(set)
        }
        "ChangeWindowMessageFilterEx" | "ChangeWindowMessageFilter" => ok(1),
        "NotifyWinEvent" => ok(0),
        "GetScrollBarInfo" => ok(crate::win32::user::scrollinfo::get_scroll_bar_info(ctx, memory, args[0], args[1], whole(2))),
        // Input a program types and clicks: the low-level hooks see it
        // injected (#803).
        "SendInput" => ok(crate::win32::inputhook::send_input(ctx, memory, args[0], whole(1), args[2])),
        "keybd_event" => {
            let extra = whole(3);
            let key = crate::win32::inputhook::Injected::Key { vk: args[0] as u8 as u16, scan: args[1] as u8 as u16, flags: args[2] };
            crate::win32::inputhook::inject(ctx, &[(key, 0, extra)]);
            ok(0)
        }
        "mouse_event" => {
            let extra = whole(4);
            let mouse = crate::win32::inputhook::Injected::Mouse { dx: args[1] as i32, dy: args[2] as i32, data: args[3], flags: args[0] };
            crate::win32::inputhook::inject(ctx, &[(mouse, 0, extra)]);
            ok(0)
        }
        // (window, screen DC, &position, &size, source DC, &source point,
        // colour key, &blend, flags)
        // (The POINTs, the SIZE and the BLENDFUNCTION whole.)
        // (ULW_EX_NORESIZE is UpdateLayeredWindowIndirect's alone, #2393.)
        "UpdateLayeredWindow" if args[8] & ULW_EX_NORESIZE != 0 && ctx.shared.borrow().gui.window(args[0]).is_some() => {
            set_error(ctx, 87); // ERROR_INVALID_PARAMETER
            ok(0)
        }
        "UpdateLayeredWindow" => ok(update_layered(ctx, memory, &Layered {
            window: args[0],
            position: whole(2),
            size: whole(3),
            source: args[4],
            source_point: whole(5),
            key: args[6],
            blend: whole(7),
            flags: args[8],
        })),
        // (window, &UPDATELAYEREDWINDOWINFO)
        "UpdateLayeredWindowIndirect" => {
            let wide = memory.ptr_size() == 8;
            let info = memory.read_bytes_at(whole(1), if wide { 80 } else { 40 }).unwrap_or_default();
            match Layered::from_info(args[0], &info, wide) {
                Some(layered) => ok(update_layered(ctx, memory, &layered)),
                None => {
                    set_error(ctx, 87); // ERROR_INVALID_PARAMETER
                    ok(0)
                }
            }
        }
        // (window, &colour key, &alpha, &flags): what
        // SetLayeredWindowAttributes set. FALSE and the outs untouched for
        // a window without the style (ERROR_INVALID_PARAMETER) and for one
        // with no attributes, never given any or given a picture (the last
        // error left): #2393.
        "GetLayeredWindowAttributes" => {
            if not_layered(ctx, args[0]) {
                set_error(ctx, 87);
                return ok(0);
            }
            let attributes = ctx.shared.borrow().gui.window(args[0]).map(|w| w.layered_attributes);
            let (key, alpha, flags) = match attributes {
                Some(a) => match a.flags {
                    Some(flags) => (a.key, a.alpha, flags),
                    None => return ok(0),
                },
                // (Another process's window: no key, opaque.)
                None => (0, 255, 0),
            };
            if whole(1) != 0 {
                let _ = memory.write_u32_at(whole(1), key);
            }
            if whole(3) != 0 {
                let _ = memory.write_u32_at(whole(3), flags);
            }
            // (The alpha is a BYTE.)
            if whole(2) != 0 {
                let _ = memory.write_bytes_at(whole(2), &[alpha]);
            }
            ok(1)
        }
        "IsCharLowerW" | "IsCharUpperW" | "IsCharAlphaW" | "IsCharAlphaNumericW" => {
            let c = char::from_u32(args[0] & 0xFFFF).unwrap_or('\0');
            ok(u32::from(match name {
                "IsCharLowerW" => c.is_lowercase(),
                "IsCharUpperW" => c.is_uppercase(),
                "IsCharAlphaW" => c.is_alphabetic(),
                _ => c.is_alphanumeric(),
            }))
        }
        // GetAncestor(window, GA_PARENT 1 / GA_ROOT 2 / GA_ROOTOWNER 3).
        "GetAncestor" => {
            let shared = ctx.shared.borrow();
            let parent_of = |hwnd: u32| shared.gui.window(hwnd).map(|w| w.parent).unwrap_or(0);
            let owner_of = |hwnd: u32| shared.gui.window(hwnd).map(|w| w.owner).unwrap_or(0);
            let Some(window) = shared.gui.window(args[0]) else {
                return ok(0);
            };
            // (A drop-down combo's list, a child of the desktop, #995.)
            if crate::win32::user::desktop_child(window) {
                return ok(match args[1] {
                    1 | 3 => crate::win32::user::DESKTOP_HWND,
                    2 => args[0],
                    _ => 0,
                });
            }
            let mut root = args[0];
            while parent_of(root) != 0 {
                root = parent_of(root);
            }
            ok(match args[1] {
                1 => parent_of(args[0]),
                2 => root,
                3 => {
                    let mut top = root;
                    while owner_of(top) != 0 {
                        top = owner_of(top);
                    }
                    top
                }
                _ => 0,
            })
        }
        // ── GDI32 ──
        // GetTextExtentExPoint(dc, text, length, max width, &fit, extents, &size)
        "GetTextExtentExPointW" | "GetTextExtentExPointA" => {
            let wide_text = name.ends_with('W');
            let extent_of = if wide_text { "GetTextExtentPoint32W" } else { "GetTextExtentPoint32A" };
            let size = ctx.shared.borrow_mut().heap.alloc(8).unwrap_or(0);
            let length = args[2];
            let mut fit = 0;
            // A 64-bit program's text and outs whole (#2064): the text
            // handed on whole in OTW's own call.
            let whole = |i: usize| crate::win32::x64::whole_arg(ctx, args, i);
            let (text, fit_out, extents, size_out) = (whole(1), whole(4), whole(5), whole(6));
            let extent = |memory: &mut dyn GuestMemory, count: u32| {
                let own = [u64::from(args[0]), text, u64::from(count), u64::from(size)];
                crate::win32::x64::as_call(ctx, &own, || call(ctx, memory, "GDI32.dll", extent_of, &[args[0], text as u32, count, size]))
            };
            // With lpnFit the extents are written for the characters
            // that fit alone (measured on Windows, #829).
            for index in 1..=length {
                extent(memory, index);
                let width = memory.read_u32(size).unwrap_or(0);
                let fits = (width as i32) <= args[3] as i32;
                if extents != 0 && (fit_out == 0 || fits) {
                    let _ = memory.write_u32_at(extents + u64::from(index - 1) * 4, width);
                }
                if fits {
                    fit = index;
                }
            }
            let result = extent(memory, length);
            if fit_out != 0 {
                let _ = memory.write_u32_at(fit_out, fit);
            }
            if size_out != 0 {
                let bytes = memory.read_bytes(size, 8).unwrap_or_else(|| vec![0; 8]);
                let _ = memory.write_bytes_at(size_out, &bytes);
            }
            ctx.shared.borrow_mut().heap.free(size);
            ok(result)
        }
        // MSIMG32's AlphaBlend is GDI32's GdiAlphaBlend.
        "AlphaBlend" => ok(call(ctx, memory, "GDI32.dll", "GdiAlphaBlend", &args[..11])),
        // MSIMG32's TransparentBlt is GDI32's GdiTransparentBlt.
        "TransparentBlt" => ok(call(ctx, memory, "GDI32.dll", "GdiTransparentBlt", &args[..11])),
        // MSIMG32's GradientFill is GDI32's GdiGradientFill.
        "GradientFill" => ok(call(ctx, memory, "GDI32.dll", "GdiGradientFill", &args[..6])),
        // ── ADVAPI32 / crypto: no providers ──
        "RegGetValueW" | "RegGetValueA" => {
            // RegGetValue(key, subkey, value, flags, &type, data, &size);
            // the A form's names and text in the code page (Rufus, #2694).
            // The names, the data and the outs handed on whole: a 64-bit
            // program's may be above 4 GiB (#1962).
            let (open_name, query_name) = if name.ends_with('W') { ("RegOpenKeyExW", "RegQueryValueExW") } else { ("RegOpenKeyExA", "RegQueryValueExA") };
            let w = |index: usize| crate::win32::x64::whole_arg(ctx, args, index);
            let key = if w(1) != 0 {
                let slot = ctx.shared.borrow_mut().heap.alloc(8).unwrap_or(0);
                let open = [args[0], args[1], 0, 0x2_0019, slot];
                let status = crate::win32::x64::with_whole(ctx, &[u64::from(args[0]), w(1), 0, 0x2_0019, u64::from(slot)], || forward(ctx, memory, "ADVAPI32.dll", open_name, &open));
                let key = memory.read_u32(slot).unwrap_or(0);
                ctx.shared.borrow_mut().heap.free(slot);
                if status != 0 {
                    return ok(status);
                }
                key
            } else {
                args[0]
            };
            let query = [key, args[2], 0, args[4], args[5], args[6]];
            let status = crate::win32::x64::with_whole(ctx, &[u64::from(key), w(2), 0, w(4), w(5), w(6)], || forward(ctx, memory, "ADVAPI32.dll", query_name, &query));
            if w(1) != 0 {
                call(ctx, memory, "ADVAPI32.dll", "RegCloseKey", &[key]);
            }
            ok(status)
        }
        // SHDeleteKey(key, subkey): the subkey with everything under it,
        // as RegDeleteTree (VLC's axvlc.dll cleans up so when its
        // installer registers it, #158).
        "SHDeleteKeyA" | "SHDeleteKeyW" => {
            let tree = if name.ends_with('W') { "RegDeleteTreeW" } else { "RegDeleteTreeA" };
            ok(forward(ctx, memory, "ADVAPI32.dll", tree, &args[..2]))
        }
        // SHGetValue(key, subkey, value, &type, data, &size): a value of a
        // subkey, read in one call (the subkey opened for reading).
        "SHGetValueA" | "SHGetValueW" => {
            let wide = name.ends_with('W');
            let (open, query) = if wide { ("RegOpenKeyExW", "RegQueryValueExW") } else { ("RegOpenKeyExA", "RegQueryValueExA") };
            // (The names, the data and the outs whole, #1962.)
            let w = |index: usize| crate::win32::x64::whole_arg(ctx, args, index);
            let slot = ctx.shared.borrow_mut().heap.alloc(8).unwrap_or(0);
            let opening = [args[0], args[1], 0, 0x2_0019, slot];
            let status = crate::win32::x64::with_whole(ctx, &[u64::from(args[0]), w(1), 0, 0x2_0019, u64::from(slot)], || forward(ctx, memory, "ADVAPI32.dll", open, &opening));
            let key = memory.read_u32(slot).unwrap_or(0);
            ctx.shared.borrow_mut().heap.free(slot);
            if status != 0 {
                return ok(status);
            }
            let querying = [key, args[2], 0, args[3], args[4], args[5]];
            let status = crate::win32::x64::with_whole(ctx, &[u64::from(key), w(2), 0, w(3), w(4), w(5)], || forward(ctx, memory, "ADVAPI32.dll", query, &querying));
            call(ctx, memory, "ADVAPI32.dll", "RegCloseKey", &[key]);
            ok(status)
        }
        // SHSetValue(key, subkey, value, type, data, size): the subkey
        // made with every key above it that is not there, then the value
        // set, of any type (SumatraPDF's installer writes its uninstall
        // entry and file types so, #1849). A NULL or empty subkey is the
        // key itself; a NULL name the default value.
        "SHSetValueA" | "SHSetValueW" => {
            let wide = name.ends_with('W');
            let (create, set) = if wide { ("RegCreateKeyExW", "RegSetValueExW") } else { ("RegCreateKeyExA", "RegSetValueExA") };
            // (The names and the data whole, #2080.)
            let key = match subkey_key(ctx, memory, (args[0], whole(1), wide), |ctx, memory, slot| {
                let own = [u64::from(args[0]), whole(1), 0, 0, 0, u64::from(KEY_SET_VALUE), 0, u64::from(slot), 0];
                crate::win32::x64::with_whole(ctx, &own, || forward(ctx, memory, "ADVAPI32.dll", create, &[args[0], args[1], 0, 0, 0, KEY_SET_VALUE, 0, slot, 0]))
            }) {
                Ok(key) => key,
                Err(status) => return ok(status),
            };
            let own = [u64::from(key), whole(2), 0, u64::from(args[3]), whole(4), u64::from(args[5])];
            let status = crate::win32::x64::with_whole(ctx, &own, || forward(ctx, memory, "ADVAPI32.dll", set, &[key, args[2], 0, args[3], args[4], args[5]]));
            if key != args[0] {
                call(ctx, memory, "ADVAPI32.dll", "RegCloseKey", &[key]);
            }
            ok(status)
        }
        // SHDeleteValue(key, subkey, value): a subkey that is not there is
        // ERROR_FILE_NOT_FOUND and is not made; the key stays when its
        // last value goes.
        "SHDeleteValueA" | "SHDeleteValueW" => {
            let wide = name.ends_with('W');
            let (open, delete) = if wide { ("RegOpenKeyExW", "RegDeleteValueW") } else { ("RegOpenKeyExA", "RegDeleteValueA") };
            // (The names whole, #2080.)
            let key = match subkey_key(ctx, memory, (args[0], whole(1), wide), |ctx, memory, slot| {
                let own = [u64::from(args[0]), whole(1), 0, u64::from(KEY_SET_VALUE), u64::from(slot)];
                crate::win32::x64::with_whole(ctx, &own, || forward(ctx, memory, "ADVAPI32.dll", open, &[args[0], args[1], 0, KEY_SET_VALUE, slot]))
            }) {
                Ok(key) => key,
                Err(status) => return ok(status),
            };
            let status = crate::win32::x64::with_whole(ctx, &[u64::from(key), whole(2)], || forward(ctx, memory, "ADVAPI32.dll", delete, &[key, args[2]]));
            if key != args[0] {
                call(ctx, memory, "ADVAPI32.dll", "RegCloseKey", &[key]);
            }
            ok(status)
        }
        // SystemParametersInfoForDpi(action, parameter, data, flags, dpi)
        // (Qt 6 reads its fonts with it): the metrics and fonts at `dpi`
        // (#23); at the process's own, what SystemParametersInfoW says.
        "SystemParametersInfoForDpi" => {
            let own = crate::win32::dpi::process(&ctx.shared.borrow().gui).dpi();
            match args[0] {
                0x29 | 0x2D | 0x1F if args[4] != own && args[4] != 0 => ok(crate::win32::user::spi_for_dpi_w(memory, args[0], whole(2), args[4])),
                // (The data handed on whole.)
                _ => {
                    let own = [u64::from(args[0]), u64::from(args[1]), whole(2), u64::from(args[3])];
                    ok(crate::win32::x64::as_call(ctx, &own, || call(ctx, memory, "USER32.dll", "SystemParametersInfoW", &args[..4])))
                }
            }
        }
        // SetCoalescableTimer(window, id, elapse, procedure, tolerance): a
        // timer as SetTimer makes (Qt 6's timers; none fired before).
        "SetCoalescableTimer" => ok(call(ctx, memory, "USER32.dll", "SetTimer", &args[..4])),
        // CheckElevationEnabled(&enabled): User Account Control is on.
        "CheckElevationEnabled" => {
            if whole(0) != 0 {
                let _ = memory.write_u32_at(whole(0), 1);
            }
            ok(0)
        }
        "CryptAcquireContextW" => {
            set_error(ctx, 0x8009_0016); // NTE_BAD_KEYSET
            ok(0)
        }
        // (string, revision, &descriptor, &size): a self-relative
        // descriptor from LocalAlloc.
        "ConvertStringSecurityDescriptorToSecurityDescriptorW" => {
            let text = String::from_utf16_lossy(&unicode::read_wstr_at(memory, whole(0)));
            let Some(bytes) = crate::win32::security::descriptor::from_sddl(&text) else {
                set_error(ctx, 1336); // ERROR_INVALID_ACL
                return ok(0);
            };
            let block = ctx.shared.borrow_mut().heap.alloc(bytes.len() as u32).unwrap_or(0);
            let _ = memory.write_bytes(block, &bytes);
            let _ = memory.write_ptr_at(whole(2), u64::from(block));
            if whole(3) != 0 {
                let _ = memory.write_u32_at(whole(3), bytes.len() as u32);
            }
            ok(1)
        }
        // The signature APIs (CryptQueryObject, WinVerifyTrust, ...) are
        // `nt6::wintrust`.
        "CryptCreateHash" | "CryptHashData" | "CryptGetHashParam" | "CryptDestroyHash" | "CryptReleaseContext"
        | "CertGetCertificateContextProperty" => ok(0),
        // ── SHLWAPI ──
        // (The paths and buffers whole.)
        "PathIsRelativeW" => {
            let path = unicode::read_wstr_at(memory, whole(0));
            let absolute = path.first() == Some(&(b'\\' as u16)) || path.get(1) == Some(&(b':' as u16));
            ok(u32::from(!absolute))
        }
        // (STRRET, item, buffer, size): Double Commander's (#1913).
        "StrRetToBufW" => {
            let w = crate::win32::x64::whole_args(ctx, &args[..4]);
            ok(crate::win32::strret::to_buf_w(ctx, memory, w[0], w[1], w[2], args[3]))
        }
        // (STRRET, item, &text): GIMP's GTK/GIO (#2083).
        "StrRetToStrW" => {
            let w = crate::win32::x64::whole_args(ctx, &args[..3]);
            ok(crate::win32::strret::to_str_w(ctx, memory, w[0], w[1], w[2]))
        }
        // (path): `\`, `X:\`, `\\server` and `\\server\share` with nothing
        // after (#1852, `api1852.c root`); NULL FALSE.
        "PathIsRootW" | "PathIsRootA" => {
            if whole(0) == 0 {
                return ok(0);
            }
            let root = if name == "PathIsRootW" {
                crate::win32::shellpath::is_root_wide(&unicode::read_wstr_at(memory, whole(0)))
            } else {
                crate::win32::shellpath::is_root(&crate::win32::read_cstr_at(memory, whole(0)).into_iter().map(u16::from).collect::<Vec<u16>>())
            };
            ok(u32::from(root))
        }
        "PathGetDriveNumberW" => {
            let path = unicode::read_wstr_at(memory, whole(0));
            match (path.first(), path.get(1)) {
                (Some(&d), Some(&c)) if c == b':' as u16 && (d as u8).is_ascii_alphabetic() => {
                    ok(((d as u8).to_ascii_uppercase() - b'A') as u32)
                }
                _ => ok(INVALID),
            }
        }
        "PathIsNetworkPathW" => ok(0),
        "PathStripPathW" => {
            let path = unicode::read_wstr_at(memory, whole(0));
            let start = path.iter().rposition(|&c| c == b'\\' as u16 || c == b'/' as u16).map(|i| i + 1).unwrap_or(0);
            write_wide(memory, whole(0), &path[start..]);
            ok(0)
        }
        "PathRemoveExtensionW" => {
            let path = unicode::read_wstr_at(memory, whole(0));
            let name_start = path.iter().rposition(|&c| c == b'\\' as u16).map(|i| i + 1).unwrap_or(0);
            if let Some(dot) = path[name_start..].iter().rposition(|&c| c == b'.' as u16) {
                write_wide(memory, whole(0), &path[..name_start + dot]);
            }
            ok(0)
        }
        "PathCanonicalizeW" => {
            let path = String::from_utf16_lossy(&unicode::read_wstr_at(memory, whole(1)));
            let mut parts: Vec<&str> = Vec::new();
            for part in path.split('\\') {
                match part {
                    "." => {}
                    ".." => {
                        if parts.len() > 1 {
                            parts.pop();
                        }
                    }
                    other => parts.push(other),
                }
            }
            let units: Vec<u16> = parts.join("\\").encode_utf16().collect();
            write_wide(memory, whole(0), &units);
            ok(1)
        }
        "PathMatchSpecW" => {
            let name_text = String::from_utf16_lossy(&unicode::read_wstr_at(memory, whole(0))).to_lowercase();
            let specs = String::from_utf16_lossy(&unicode::read_wstr_at(memory, whole(1))).to_lowercase();
            ok(u32::from(specs.split(';').any(|spec| matches_pattern(spec.trim(), &name_text))))
        }
        "PathCompactPathExW" => {
            let path = unicode::read_wstr_at(memory, whole(1));
            let max = args[2] as usize;
            let shown = if path.len() < max { path } else { path[path.len() + 1 - max..].to_vec() };
            write_wide(memory, whole(0), &shown);
            ok(1)
        }
        "ColorRGBToHLS" => {
            let (h, l, s) = rgb_to_hls(args[0]);
            for (va, value) in [(whole(1), h), (whole(2), l), (whole(3), s)] {
                if va != 0 {
                    let _ = memory.write_bytes_at(va, &(value as u16).to_le_bytes());
                }
            }
            ok(0)
        }
        "ColorHLSToRGB" => ok(hls_to_rgb(args[0] as u16, args[1] as u16, args[2] as u16)),
        "ColorAdjustLuma" => {
            let (h, l, s) = rgb_to_hls(args[0]);
            let delta = args[1] as i32;
            let l = if args[2] != 0 { (l as i32 + delta * 240 / 1000).clamp(0, 240) } else { (l as i32 + delta).clamp(0, 240) };
            ok(hls_to_rgb(h as u16, l as u16, s as u16))
        }
        // ── The DWM (buffered painting and visual styles: uxtheme.rs) ──
        // DWMWA_USE_IMMERSIVE_DARK_MODE (20; 19 in earlier Windows 10):
        // four bytes and more, of a top-level window (theme2713.c, #2713).
        "DwmSetWindowAttribute" | "DwmGetWindowAttribute" if matches!(args[1], 19 | 20) => {
            let at = whole(2);
            if at == 0 || args[3] < 4 {
                return ok(E_INVALIDARG);
            }
            let set = (name == "DwmSetWindowAttribute").then(|| memory.read_u32_at(at).unwrap_or(0) != 0);
            let dark = ctx.shared.borrow_mut().gui.window_mut(args[0]).filter(|w| w.style & 0x4000_0000 == 0).map(|window| {
                window.dwm_dark_frame = set.unwrap_or(window.dwm_dark_frame);
                window.dwm_dark_frame
            });
            let Some(dark) = dark else {
                return ok(0x8007_0006); // E_HANDLE
            };
            if set.is_none() {
                let _ = memory.write_u32_at(at, u32::from(dark));
            }
            ok(S_OK)
        }
        // (window, attribute, value, size): else only
        // DWMWA_NCRENDERING_POLICY, which gives the program its frame to
        // draw (nc2602.c, #2602).
        "DwmSetWindowAttribute" => {
            use crate::win32::user::dwm_drawn::{set_nc_rendering, DWMWA_NCRENDERING_POLICY};
            let policy = (args[1] == DWMWA_NCRENDERING_POLICY && args[3] == 4).then(|| memory.read_u32_at(whole(2))).flatten();
            match policy.filter(|&policy| policy <= 2) {
                Some(policy) if set_nc_rendering(&mut ctx.shared.borrow_mut(), args[0], policy) => ok(S_OK),
                _ => ok(E_FAIL),
            }
        }
        // (window, &DWM_BLURBEHIND): S_OK for a top-level window, shown or
        // not, with flags of DWM_BB_ENABLE, DWM_BB_BLURREGION and
        // DWM_BB_TRANSITIONONMAXIMIZED; E_INVALIDARG for no flags or others,
        // no structure, and no window, a child, the desktop (`api1884.c`
        // `dwm-*`, #1884). Nothing is blurred: the window is drawn as it
        // was.
        "DwmEnableBlurBehindWindow" => {
            let flags = if whole(1) == 0 { 0 } else { memory.read_u32_at(whole(1)).unwrap_or(0) };
            let window = args[0] != 0 && call(ctx, memory, "USER32.dll", "IsWindow", &[args[0]]) != 0;
            let child = window && call(ctx, memory, "USER32.dll", "GetWindowLongW", &[args[0], (-16i32) as u32]) & 0x4000_0000 != 0;
            let desktop = args[0] == call(ctx, memory, "USER32.dll", "GetDesktopWindow", &[]);
            if flags == 0 || flags & !0x7 != 0 || !window || child || desktop {
                return ok(E_INVALIDARG);
            }
            ok(S_OK)
        }
        // (&colour, &opaque blend): the accent's colorization colour, as
        // WM_DWMCOLORIZATIONCOLORCHANGED tells it (#1030), blended
        // opaquely as Windows' is.
        "DwmGetColorizationColor" => {
            for (at, value) in [(whole(0), crate::win32::theme::colorization_color()), (whole(1), 1)] {
                if at != 0 {
                    let _ = memory.write_u32_at(at, value);
                }
            }
            ok(S_OK)
        }
        // (window, attribute, buffer, size): nothing set (not cloaked, no
        // special colours). (Firefox takes a window it reads as cloaked for hidden, and then
        // stops drawing it.)
        // DWMWA_CAPTION_BUTTON_BOUNDS: where the DWM has the caption
        // buttons, in the window's coordinates; a buffer under a RECT is
        // HRESULT_FROM_WIN32(ERROR_INSUFFICIENT_BUFFER) (#2004, dwm2004.c).
        // DWMWA_EXTENDED_FRAME_BOUNDS: the part of a top-level window
        // that shows, on the screen (`user::extended_frame_bounds`; Qt
        // takes the window's rectangle less it as its invisible frame,
        // #2074, wda2042.c). For both: no buffer or a size of 0
        // E_INVALIDARG, then a size under 16 as above, then a window that
        // is not top-level (none, a child, the desktop) E_HANDLE; 16
        // bytes written whatever the size.
        "DwmGetWindowAttribute" => {
            use crate::win32::dwmcaption::{DWMWA_CAPTION_BUTTON_BOUNDS, DWMWA_EXTENDED_FRAME_BOUNDS};
            // (No attribute 0, none from 40 on: E_INVALIDARG whatever
            // else, wda2042.c.)
            if args[1] == 0 || args[1] >= 40 {
                return ok(E_INVALIDARG);
            }
            if args[1] == DWMWA_CAPTION_BUTTON_BOUNDS || args[1] == DWMWA_EXTENDED_FRAME_BOUNDS {
                let buffer = crate::win32::x64::whole_arg(ctx, args, 2);
                if buffer == 0 || args[3] == 0 {
                    return ok(E_INVALIDARG);
                }
                if args[3] < 16 {
                    return ok(0x8007_007A);
                }
                match crate::win32::dwmcaption::rect_attribute(ctx, args[0], args[1]) {
                    Ok(Some(r)) => {
                        let _ = crate::win32::gdi::write_rect_at(memory, buffer, r);
                        return ok(S_OK);
                    }
                    Ok(None) => {}
                    Err(()) => return ok(0x8007_0006),
                }
            }
            let _ = memory.write_bytes_at(whole(2), &vec![0u8; args[3].min(256) as usize]);
            ok(S_OK)
        }
        // (window, message, wParam, lParam, &result): WM_NCHITTEST over a
        // caption button the DWM draws on the window's glass is TRUE with
        // the button's HT* in *result; anything else FALSE, the result
        // left as it was (#2004, dwm2004.c: a click there is the
        // program's DefWindowProc's).
        "DwmDefWindowProc" => {
            const WM_NCHITTEST: u32 = 0x84;
            if args[1] != WM_NCHITTEST || whole(4) == 0 {
                return ok(0);
            }
            let (sx, sy) = (args[3] as u16 as i16 as i32, (args[3] >> 16) as u16 as i16 as i32);
            let hit = {
                let shared = ctx.shared.borrow();
                shared.gui.window(args[0]).and_then(|w| {
                    let (ox, oy) = crate::win32::user::window_screen_origin(&shared.gui, args[0]);
                    crate::win32::dwmcaption::hit(w, sx - ox, sy - oy)
                })
            };
            match hit {
                Some(hit) => {
                    let _ = memory.write_ptr_at(whole(4), hit as i64 as u64);
                    ok(1)
                }
                None => ok(0),
            }
        }
        // Composition is on for 64-bit programs (Windows 8 and later
        // cannot turn it off), whose frame pacing waits on DwmFlush.
        "DwmIsCompositionEnabled" => {
            // (It loads the theme in the process: IsAppThemed 1 after it,
            // theme1082, #1082.)
            crate::win32::uxtheme::load(ctx);
            let _ = memory.write_u32_at(whole(0), u32::from(ctx.shared.borrow().x64));
            ok(S_OK)
        }
        // ── COMCTL32 v6 ──
        "_TrackMouseEvent" => ok(crate::win32::user::track_mouse_event(ctx, memory, whole(0))),
        // (The drag's other functions are the common controls' `helpers`.)
        "ImageList_DragShowNolock" => ok(1),
        "LoadIconMetric" | "LoadIconWithScaleDown" => {
            // LoadIconMetric(module, name, LIM_SMALL/LIM_LARGE, &icon),
            // LoadIconWithScaleDown(module, name, cx, cy, &icon).
            let size = if name == "LoadIconMetric" { if args[2] == 0 { 16 } else { 32 } } else { args[2] as i32 };
            // (A resource number is the whole value under 0x10000; a name
            // and the out whole.)
            let icon = if whole(1) < 0x10000 {
                crate::win32::user::load_icon_sized(ctx, memory, args[0], args[1], size) // guard: values (a resource number)
            } else {
                // A name (UTF-16): as LoadIconW has it.
                crate::win32::x64::as_call(ctx, &[u64::from(args[0]), whole(1)], || call(ctx, memory, "USER32.dll", "LoadIconW", &[args[0], args[1]]))
            };
            let out = if name == "LoadIconMetric" { whole(3) } else { whole(4) };
            let _ = memory.write_ptr_at(out, u64::from(icon));
            ok(if icon != 0 { S_OK } else { E_FAIL })
        }
        // ── SHELL32, IMM32, WININET, network ──
        // SHParseDisplayName(name, bind context, &pidl, sfgaoIn,
        // &sfgaoOut): a file-system path's ID list.
        "SHParseDisplayName" => {
            let _ = memory.write_ptr_at(whole(2), 0);
            let path = String::from_utf16_lossy(&unicode::read_wstr_at(memory, whole(0)));
            let full = crate::win32::crt::absolute(ctx, path.as_bytes());
            let error = ctx.shared.borrow().last_error;
            let there = crate::win32::crt::host_path_in(ctx, &full).is_some_and(|p| p.exists());
            ctx.shared.borrow_mut().last_error = error;
            if path.is_empty() || !there || crate::win32::assoc::url_scheme(&path).is_some() {
                return ok(0x8007_0002); // HRESULT_FROM_WIN32(ERROR_FILE_NOT_FOUND)
            }
            let pidl = unicode::make_pidl(ctx, memory, &String::from_utf8_lossy(&full));
            let _ = memory.write_ptr_at(whole(2), u64::from(pidl));
            if whole(4) != 0 {
                let _ = memory.write_u32_at(whole(4), 0);
            }
            ok(if pidl != 0 { 0 } else { E_FAIL })
        }
        // SHOpenFolderAndSelectItems(folder, count, items, flags): the
        // folder in the shell's folder window, the items selected (#122).
        "SHOpenFolderAndSelectItems" => {
            // (The folder's list, the array and its items' lists whole.)
            let Some(folder) = crate::win32::shellfolder::pidl_path_at(memory, whole(0)) else { return ok(E_INVALIDARG) };
            let ptr = u64::from(memory.ptr_size());
            let items: Vec<String> = (0..u64::from(args[1].min(256)))
                .filter_map(|i| {
                    let item = memory.read_ptr_at(whole(2) + i * ptr).unwrap_or(0);
                    let list = crate::win32::shellfolder::read_items_at(memory, item);
                    crate::win32::shellfolder::items_path(&folder, &list)
                })
                .collect();
            crate::win32::explorer::ask(crate::win32::explorer::select_items(&folder, &items));
            ok(0)
        }
        "DragQueryPoint" => ok(crate::win32::clipboard::drag_query_point(ctx, memory, args[0], whole(1))),
        "Shell_NotifyIconW" => ok(crate::win32::notifyicon::shell_notify_icon(ctx, memory, args[0], whole(1), true)),
        "Shell_NotifyIconGetRect" => ok(crate::win32::notifyicon::get_rect(ctx, memory, whole(0), whole(1))),
        "ImmSetCompositionStringW" | "ImmSetCompositionFontW" => ok(1),
        // (&flags): any network, internet or not: NETWORK_ALIVE_LAN; none:
        // FALSE, with no error (#577).
        "IsNetworkAlive" => {
            let alive = crate::win32::netcfg::status::now().nlm_connectivity() != 0;
            if whole(0) != 0 {
                let _ = memory.write_u32_at(whole(0), u32::from(alive));
            }
            ctx.shared.borrow_mut().last_error = 0;
            ok(u32::from(alive))
        }
        "IsDestinationReachableW" => ok(0),
        // ImageNtHeader(base): the PE header.
        "ImageNtHeader" => {
            // A loaded module at either view of a program mapped twice:
            // read where the subsystem knows it, told where it runs
            // (#1470). Any other image (a file mapped above 4 GiB) at its
            // whole address, the header's address given back whole (#2080).
            use crate::win32::vmem::images;
            let base = whole(0);
            if let Some(image) = images::image_at(ctx, memory, base) {
                let offset = memory.read_u32(image.low + 0x3C).unwrap_or(0);
                let header = images::public_address(ctx, memory, image.low.wrapping_add(offset));
                return ok(if offset != 0 { crate::win32::x64::give_back(ctx, header) } else { 0 });
            }
            let offset = memory.read_u32_at(base + 0x3C).unwrap_or(0);
            ok(if offset != 0 { crate::win32::x64::give_back(ctx, base + u64::from(offset)) } else { 0 })
        }
        _ => None,
    }
}

/// A `*`/`?` file pattern match (lower-cased already).
fn matches_pattern(pattern: &str, name: &str) -> bool {
    fn go(p: &[char], n: &[char]) -> bool {
        match p.first() {
            None => n.is_empty(),
            Some('*') => (0..=n.len()).any(|i| go(&p[1..], &n[i..])),
            Some('?') => !n.is_empty() && go(&p[1..], &n[1..]),
            Some(c) => n.first() == Some(c) && go(&p[1..], &n[1..]),
        }
    }
    let p: Vec<char> = pattern.chars().collect();
    let n: Vec<char> = name.chars().collect();
    go(&p, &n)
}

/// RGB (COLORREF) to hue, luminance, saturation on SHLWAPI's 0-240 scale.
fn rgb_to_hls(color: u32) -> (u32, u32, u32) {
    let (r, g, b) = ((color & 0xFF) as f64 / 255.0, ((color >> 8) & 0xFF) as f64 / 255.0, ((color >> 16) & 0xFF) as f64 / 255.0);
    let (max, min) = (r.max(g).max(b), r.min(g).min(b));
    let l = (max + min) / 2.0;
    if max == min {
        return (160, (l * 240.0).round() as u32, 0);
    }
    let d = max - min;
    let s = if l > 0.5 { d / (2.0 - max - min) } else { d / (max + min) };
    let h = if max == r {
        (g - b) / d + if g < b { 6.0 } else { 0.0 }
    } else if max == g {
        (b - r) / d + 2.0
    } else {
        (r - g) / d + 4.0
    } / 6.0;
    ((h * 240.0).round() as u32, (l * 240.0).round() as u32, (s * 240.0).round() as u32)
}

fn hls_to_rgb(h: u16, l: u16, s: u16) -> u32 {
    let (h, l, s) = (h as f64 / 240.0, l as f64 / 240.0, s as f64 / 240.0);
    let channel = |p: f64, q: f64, mut t: f64| {
        if t < 0.0 {
            t += 1.0;
        }
        if t > 1.0 {
            t -= 1.0;
        }
        if t < 1.0 / 6.0 {
            p + (q - p) * 6.0 * t
        } else if t < 0.5 {
            q
        } else if t < 2.0 / 3.0 {
            p + (q - p) * (2.0 / 3.0 - t) * 6.0
        } else {
            p
        }
    };
    let (r, g, b) = if s == 0.0 {
        (l, l, l)
    } else {
        let q = if l < 0.5 { l * (1.0 + s) } else { l + s - l * s };
        let p = 2.0 * l - q;
        (channel(p, q, h + 1.0 / 3.0), channel(p, q, h), channel(p, q, h - 1.0 / 3.0))
    };
    let to = |v: f64| (v * 255.0).round().clamp(0.0, 255.0) as u32;
    to(r) | to(g) << 8 | to(b) << 16
}


/// The user's locale, English (United States): the value of a LOCALE_*
/// type as text.
pub fn locale_value(lctype: u32) -> Option<String> {
    const DAYS: [&str; 7] = ["Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday", "Sunday"];
    const MONTHS: [&str; 12] = [
        "January", "February", "March", "April", "May", "June", "July", "August", "September", "October", "November",
        "December",
    ];
    let text = match lctype {
        0x01 | 0x09 => "0409",
        0x02 => "English (United States)",
        0x03 => "ENU",
        0x04 => "English",
        0x05 | 0x0A => "1",
        0x06 | 0x08 | 0x1002 => "United States",
        0x07 | 0x68 => "USA",
        0x0B => "437",
        0x0C | 0x0F | 0x17 => ",",
        0x0D => "1",
        0x0E | 0x16 => ".",
        0x10 | 0x18 => "3;0",
        0x11 | 0x19 | 0x1A => "2",
        0x12 | 0x24 => "1",
        0x13 => "0123456789",
        0x14 => "$",
        0x15 => "USD",
        0x1B | 0x1C | 0x21 | 0x22 | 0x23 | 0x25 | 0x26 | 0x27 => "0",
        0x1D => "/",
        0x1E => ":",
        0x1F => "M/d/yyyy",
        0x20 => "dddd, MMMM d, yyyy",
        0x28 => "AM",
        0x29 => "PM",
        0x2A..=0x30 => return Some(DAYS[(lctype - 0x2A) as usize].into()),
        0x31..=0x37 => return Some(DAYS[(lctype - 0x31) as usize][..3].into()),
        0x38..=0x43 => return Some(MONTHS[(lctype - 0x38) as usize].into()),
        0x44..=0x4F => return Some(MONTHS[(lctype - 0x44) as usize][..3].into()),
        0x60..=0x66 => return Some(DAYS[(lctype - 0x60) as usize][..2].into()),
        0x50 => "",
        0x51 => "-",
        0x52 => "3",
        0x53 | 0x55 | 0x57 | 0x70 | 0x71 | 0x1005 | 0x100D => "0",
        0x100B => "2",
        0x54 | 0x56 | 0x1009 | 0x100A | 0x1010 | 0x1015 | 0x74 | 0x75 => "1",
        0x59 | 0x6D => "en",
        0x5A => "US",
        0x5C | 0x6E | 0x7B => "en-US",
        0x5D => "h:mm:ss",
        0x67 => "eng",
        0x69 => "NaN",
        0x6A => "Infinity",
        0x6B => "-Infinity",
        0x6C => "Latn;",
        0x6F | 0x72 | 0x73 => "English (United States)",
        0x76 => "%",
        0x77 => "\u{2030}",
        0x78 => "MMMM d",
        0x79 => "h:mm tt",
        0x7A => "ENG",
        0x1001 => "English",
        0x1003 => "h:mm:ss tt",
        0x1004 => "1252",
        0x1006 => "MMMM yyyy",
        0x1007 | 0x1008 => "US Dollar",
        0x100C => "6",
        0x1011 => "10000",
        0x1012 => "037",
        0x1014 => "Default",
        _ => return None,
    };
    Some(text.into())
}

/// What GetLocaleInfoEx answers for a locale's name (#2298). None: no
/// locale's name. Some(None): the user's locale (no name, the system
/// default's stand-in, en-US), answered as the user's. Else the value:
/// a locale Windows has data for gives the measured table's (`nt6::locales`:
/// its name, parent, identifier, codes and names) and en-US's formats; a
/// name only shaped like a locale's gives itself as its name, the name
/// without its last part as its parent, the identifier 0x1000 and the
/// rest as the locale it resolves to.
///
/// .NET's ResourceManager looks for satellite assemblies from the UI
/// culture up through its parents until the invariant culture: told
/// "en" for every locale's name and parent, "en"'s parent was "en"
/// again and ILSpy looked for AvalonDock's en-US resources forever (#58).
fn named_locale_value(name: Option<&str>, lctype: u32) -> Option<Option<String>> {
    use crate::win32::nt6::locales::{self, Named};
    let row = match locales::named(name)? {
        Named::User => return Some(None),
        Named::Known(row) if row.name == locales::USER_NAME => return Some(None),
        Named::Known(row) => row,
        Named::Other => {
            let name = name.unwrap_or_default();
            let resolved = locales::resolve(Some(name)).and_then(locales::by_name).filter(|row| !row.name.is_empty());
            return Some(match lctype {
                0x5C => Some(name.into()),
                0x6D => Some(locales::parent_of_other(name).into()),
                0x01 | 0x09 => Some(format!("{:04x}", locales::CUSTOM_UNSPECIFIED)),
                0x71 => Some("0".into()),
                _ => resolved.and_then(|row| locales::value(row, lctype).or_else(|| lcid_value("", row.lcid, lctype))),
            });
        }
    };
    Some(locales::value(row, lctype).or_else(|| lcid_value("", row.lcid, lctype)))
}

/// LOCALE_USER_DEFAULT: the user's locale (en-US).
pub const LOCALE_USER_DEFAULT: u32 = 0x0400;
/// GetLocaleInfoA's flag: its text in the ANSI code page, not the
/// locale's own.
const LOCALE_USE_CP_ACP: u32 = 0x4000_0000;

/// The language of `lcid` (its LANGID): the user's (en-US) for
/// LOCALE_USER_DEFAULT, LOCALE_SYSTEM_DEFAULT and LOCALE_NEUTRAL.
fn language_of(lcid: u32) -> u32 {
    match lcid & 0xFFFF {
        0 | 0x0400 | 0x0800 => 0x0409,
        langid => langid,
    }
}

/// The value of `lctype` (without its flags) in locale `lcid`: a locale's
/// own values as Windows has them (`nt6::locales`: its name, identifier,
/// codes, names and code pages, #782, #2298), for the user's (en-US) the
/// user's changes first; then en-US's (the formats: OTW has no other
/// locale's). An identifier that is no locale's is answered as en-US.
pub fn lcid_value(hkcu: &str, lcid: u32, lctype: u32) -> Option<String> {
    let row = crate::win32::nt6::locales::by_lcid(lcid, false);
    if let Some(text) = row.filter(|row| row.lcid != 0x0409).and_then(|row| crate::win32::nt6::locales::value(row, lctype)) {
        return Some(text);
    }
    if let Some(text) = row.filter(|row| row.lcid == 0x7F).and_then(|_| crate::win32::nt6::datefmt::invariant_value(lctype)) {
        return Some(text.into());
    }
    let language = row.map_or_else(|| language_of(lcid), |row| row.lcid & 0xFFFF);
    match lctype {
        0x1004 => return Some(crate::win32::unicode::code_page_of_language(language).to_string()),
        0x0B => return Some(crate::win32::unicode::oem_code_page_of_language(language).to_string()),
        _ => {}
    }
    if language == 0x0409 {
        if let Some(text) = crate::win32::clock::format::user_locale_value(hkcu, lctype) {
            return Some(text);
        }
    }
    locale_value(lctype)
}

/// GetLocaleInfoA/W/Ex(locale, type, buffer, capacity): characters
/// written (or needed, with no buffer); LOCALE_RETURN_NUMBER gives a
/// DWORD. The A function's text is in the locale's own code page (1250
/// for Polish), or the ANSI one with LOCALE_USE_CP_ACP, as Windows
/// converts it (#782). An identifier that is no locale's:
/// ERROR_INVALID_PARAMETER (#2298).
/// (`buffer` whole: a 64-bit program's may be above 4 GiB, #2080.)
pub fn get_locale_info(ctx: &ApiContext, memory: &mut dyn GuestMemory, lcid: u32, lctype: u32, buffer: u64, capacity: u32, wide: bool) -> u32 {
    if crate::win32::nt6::locales::by_lcid(lcid, false).is_none() {
        set_error(ctx, 87); // ERROR_INVALID_PARAMETER
        return 0;
    }
    let hkcu = ctx.shared.borrow().token.hkcu().join("\\");
    let Some(text) = lcid_value(&hkcu, lcid, lctype & 0x0FFF_FFFF) else {
        set_error(ctx, 1004); // ERROR_INVALID_FLAGS
        return 0;
    };
    let code_page = match lctype & LOCALE_USE_CP_ACP {
        0 => crate::win32::unicode::code_page_of_language(language_of(lcid)),
        _ => unicode::ACP,
    };
    give_locale_text_in(ctx, memory, text, lctype, buffer, capacity, wide, code_page)
}

/// A locale value as GetLocaleInfo gives it: the text, or the number
/// with LOCALE_RETURN_NUMBER.
fn give_locale_text(ctx: &ApiContext, memory: &mut dyn GuestMemory, text: String, lctype: u32, buffer: u64, capacity: u32, wide: bool) -> u32 {
    give_locale_text_in(ctx, memory, text, lctype, buffer, capacity, wide, unicode::ACP)
}

/// `give_locale_text` with an A caller's text in `code_page`.
#[allow(clippy::too_many_arguments)]
fn give_locale_text_in(ctx: &ApiContext, memory: &mut dyn GuestMemory, text: String, lctype: u32, buffer: u64, capacity: u32, wide: bool, code_page: u32) -> u32 {
    const RETURN_NUMBER: u32 = 0x2000_0000;
    if lctype & RETURN_NUMBER != 0 {
        // (LOCALE_ILANGUAGE and LOCALE_IDEFAULTLANGUAGE are hexadecimal
        // text: Polish is the number 0x415, #2298.)
        let number: u32 = match lctype & 0x0FFF_FFFF {
            0x01 | 0x09 => u32::from_str_radix(&text, 16).unwrap_or(0),
            _ => text.parse().unwrap_or(0),
        };
        let needed = if wide { 2 } else { 4 };
        if capacity == 0 {
            return needed;
        }
        if capacity < needed || buffer == 0 {
            set_error(ctx, 122);
            return 0;
        }
        let _ = memory.write_u32_at(buffer, number);
        return needed;
    }
    let units: Vec<u16> = text.encode_utf16().collect();
    let bytes = unicode::wide_to_cp(code_page, &units);
    let needed = if wide { units.len() } else { bytes.len() } as u32 + 1;
    if capacity == 0 {
        return needed;
    }
    if capacity < needed || buffer == 0 {
        set_error(ctx, 122); // ERROR_INSUFFICIENT_BUFFER
        return 0;
    }
    if wide {
        unicode::write_wide_at(memory, buffer, &units, true);
    } else {
        let mut bytes = bytes;
        bytes.push(0);
        let _ = memory.write_bytes_at(buffer, &bytes);
    }
    needed
}

/// What UpdateLayeredWindow is asked: the window, where it goes and how
/// big it is (pointers to a POINT and a SIZE, 0 to keep them), the DC
/// and point its new picture is taken from (0: no new picture), and how
/// it is composed: a colour key (COLORREF), a pointer to a BLENDFUNCTION
/// and ULW_* flags.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Layered {
    window: u32,
    /// The pointers whole: a 64-bit program's may be above 4 GiB (#2080).
    position: u64,
    size: u64,
    source: u32,
    source_point: u64,
    key: u32,
    blend: u64,
    flags: u32,
}

impl Layered {
    /// From an UPDATELAYEREDWINDOWINFO: cbSize, hdcDst, pptDst, psize,
    /// hdcSrc, pptSrc, crKey, pblend, dwFlags, prcDirty (pointers and
    /// handles 8 bytes wide in a 64-bit process, crKey and dwFlags at 48
    /// and 64 there). None if cbSize is not the structure's.
    fn from_info(window: u32, info: &[u8], wide: bool) -> Option<Self> {
        let size = if wide { 80 } else { 40 };
        let word = if wide { 8 } else { 4 };
        let at = |index: usize| info.get(word * index..word * index + 4).map_or(0, |b| u32::from_le_bytes(b.try_into().unwrap()));
        // A pointer: a slot's whole.
        let pointer = |index: usize| match info.get(word * index..word * index + word) {
            Some(b) if wide => u64::from_le_bytes(b.try_into().unwrap()),
            Some(b) => u64::from(u32::from_le_bytes(b.try_into().unwrap())),
            None => 0,
        };
        let cb = info.get(0..4).map(|b| u32::from_le_bytes(b.try_into().unwrap()))?;
        // (Exactly: one without the dirty rectangle is refused too, #2393,
        // msg2392.c `ULWI(size-8`.)
        if cb != size {
            return None;
        }
        Some(Self { window, position: pointer(2), size: pointer(3), source: at(4), source_point: pointer(5), key: at(6), blend: pointer(7), flags: at(8) })
    }

    /// SetWindowPos's flags: SWP_NOZORDER | SWP_NOACTIVATE, and
    /// SWP_NOMOVE / SWP_NOSIZE for what is not given.
    fn position_flags(&self) -> u32 {
        0x4 | 0x10 | if self.position == 0 { 0x2 } else { 0 } | if self.size == 0 { 0x1 } else { 0 }
    }
}

/// UpdateLayeredWindowIndirect's flag: fail where the size would change.
const ULW_EX_NORESIZE: u32 = 0x8;

/// Whether `hwnd` is a window of this process without WS_EX_LAYERED.
fn not_layered(ctx: &ApiContext, hwnd: u32) -> bool {
    ctx.shared.borrow().gui.window(hwnd).is_some_and(|w| w.ex_style & crate::win32::see_through::WS_EX_LAYERED == 0)
}

/// Why Windows refuses this UpdateLayeredWindow of a window of this
/// process, as the last error it leaves (#2393: Windows Server 2025 and
/// 2022, msg2392.c `layered`, run 52407766471): no WS_EX_LAYERED, flags
/// it does not know or a negative size, ERROR_INVALID_PARAMETER; a picture
/// with no width or height, or another size with ULW_EX_NORESIZE,
/// ERROR_GEN_FAILURE. `size`: the one given.
fn refused_picture(ctx: &ApiContext, layered: &Layered, size: Option<(u32, u32)>) -> Option<u32> {
    let shared = ctx.shared.borrow();
    let window = shared.gui.window(layered.window)?;
    if window.ex_style & crate::win32::see_through::WS_EX_LAYERED == 0 || layered.flags & !0xF != 0 {
        return Some(87);
    }
    let (width, height) = size?;
    if (width as i32) < 0 || (height as i32) < 0 {
        return Some(87);
    }
    let resized = (width as i32, height as i32) != (window.width, window.height);
    let empty = layered.source != 0 && (width == 0 || height == 0);
    (empty || (layered.flags & ULW_EX_NORESIZE != 0 && resized)).then_some(31)
}

/// Keep how layered window `hwnd` is composed (#288): its surface keeps
/// an alpha byte if its picture has an alpha per pixel.
fn set_layering(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, layering: crate::win32::see_through::Layering) -> u32 {
    if call(ctx, memory, "USER32.dll", "IsWindow", &[hwnd]) == 0 {
        set_error(ctx, 1400); // ERROR_INVALID_WINDOW_HANDLE
        return 0;
    }
    let mut shared = ctx.shared.borrow_mut();
    let shared = &mut *shared;
    let Some(window) = shared.gui.window_mut(hwnd) else { return 1 };
    window.layering = Some(layering);
    crate::win32::user::sync_surface_alpha(shared, hwnd);
    crate::win32::see_through::update_holes(shared, hwnd);
    shared.gui.mark_dirty();
    1
}

/// UpdateLayeredWindow: move and size the window as asked, keep how it is
/// composed (its BLENDFUNCTION and colour key, #288), then copy the
/// picture from the source DC into it: with its alpha per pixel when the
/// blend says the source has one (a 32-bit DIB section's), into a surface
/// that keeps it.
fn update_layered(ctx: &ApiContext, memory: &mut dyn GuestMemory, layered: &Layered) -> u32 {
    if std::env::var_os("OTW_TRACE_EMBED").is_some() {
        eprintln!("[layered] UpdateLayeredWindow {layered:x?}");
    }
    if call(ctx, memory, "USER32.dll", "IsWindow", &[layered.window]) == 0 {
        set_error(ctx, 1400); // ERROR_INVALID_WINDOW_HANDLE
        return 0;
    }
    let pair = |memory: &mut dyn GuestMemory, at: u64| (memory.read_u32_at(at).unwrap_or(0), memory.read_u32_at(at + 4).unwrap_or(0));
    let size = (layered.size != 0).then(|| pair(memory, layered.size));
    if let Some(error) = refused_picture(ctx, layered, size) {
        set_error(ctx, error);
        return 0;
    }
    if let Some(window) = ctx.shared.borrow_mut().gui.window_mut(layered.window) {
        window.layered_attributes.flags = None;
    }
    // BLENDFUNCTION: BlendOp, BlendFlags, SourceConstantAlpha, AlphaFormat.
    let blend = if layered.blend != 0 { memory.read_bytes_at(layered.blend, 4).unwrap_or_default() } else { Vec::new() };
    let (constant, format) = (blend.get(2).copied().unwrap_or(255), blend.get(3).copied().unwrap_or(0));
    let layering = crate::win32::see_through::Layering::picture(layered.key, constant, format, layered.flags);
    set_layering(ctx, memory, layered.window, layering);
    let (x, y) = if layered.position != 0 { pair(memory, layered.position) } else { (0, 0) };
    let (width, height) = size.unwrap_or((0, 0));
    if layered.position != 0 || layered.size != 0 {
        call(ctx, memory, "USER32.dll", "SetWindowPos", &[layered.window, 0, x, y, width, height, layered.position_flags()]);
    }
    if layered.source != 0 {
        let (width, height) = if layered.size != 0 {
            (width, height)
        } else {
            let rect = ctx.shared.borrow_mut().heap.alloc(16).unwrap_or(0);
            call(ctx, memory, "USER32.dll", "GetWindowRect", &[layered.window, rect]);
            let r: Vec<u32> = (0..4).map(|i| memory.read_u32(rect + 4 * i).unwrap_or(0)).collect();
            ctx.shared.borrow_mut().heap.free(rect);
            (r[2].wrapping_sub(r[0]), r[3].wrapping_sub(r[1]))
        };
        let (sx, sy) = if layered.source_point != 0 { pair(memory, layered.source_point) } else { (0, 0) };
        let dc = call(ctx, memory, "USER32.dll", "GetWindowDC", &[layered.window]);
        call(ctx, memory, "GDI32.dll", "BitBlt", &[dc, 0, 0, width, height, layered.source, sx, sy, 0x00CC_0020]);
        call(ctx, memory, "USER32.dll", "ReleaseDC", &[layered.window, dc]);
    }
    if layered.source != 0 || layered.size != 0 {
        // (The picture is the window: nothing of it is left to paint, nor
        // where it is only sized, #2393. Windows sends a window given
        // pictures no WM_PAINT, pop2120.c; one still due from its
        // ShowWindow painted over the picture.)
        call(ctx, memory, "USER32.dll", "ValidateRect", &[layered.window, 0]);
    }
    1
}

/// Turn the calling thread's file system redirector on or off (a 32-bit
/// process's, `crt::wow64_path`); whether it was on.
fn set_fs_redirection(ctx: &ApiContext, on: bool) -> bool {
    let mut shared = ctx.shared.borrow_mut();
    let thread = shared.current_thread;
    if on { !shared.fs_redirection_off.remove(&thread) } else { shared.fs_redirection_off.insert(thread) }
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::*;
    use crate::kernel::resources::SupportedOs;

    #[test]
    fn is_network_alive_is_any_network_internet_or_not() {
        // SENSAPI's IsNetworkAlive (#577): a card with a link and an
        // address, NETWORK_ALIVE_LAN; none, FALSE and no flags.
        use crate::win32::netcfg::{self, CardStatus};
        let mut memory = crate::win32::nt6::testing::Sparse::new(4);
        let ctx = ApiContext::default();
        let card = CardStatus { link: true, address: Some(([10, 0, 2, 15].into(), 24)), ..CardStatus::default() };
        netcfg::set_test_cards(Some(vec![card.clone()]));
        assert_eq!(dispatch(&ctx, &mut memory, "IsNetworkAlive", &[0x100]).unwrap().value, 1);
        assert_eq!(memory.read_u32(0x100), Some(1));
        netcfg::set_test_cards(Some(vec![CardStatus { link: false, ..card }]));
        assert_eq!(dispatch(&ctx, &mut memory, "IsNetworkAlive", &[0x100]).unwrap().value, 0);
        assert_eq!(memory.read_u32(0x100), Some(0));
        netcfg::set_test_cards(None);
    }

    #[test]
    fn get_locale_info_ex_names_each_locale_and_its_parent_up_to_the_invariant_one() {
        // .NET's ResourceManager goes from the UI culture through its
        // parents to the invariant culture (""): "en"'s name and parent
        // were "en-US" and "en" as for every locale, and ILSpy looked for
        // AvalonDock's en-US resources forever (#58).
        use crate::win32::nt6::testing::{call32, read_wide, wide, x86};
        let (ctx, mut m) = x86();
        let mut ask = |locale: Option<&str>, lctype: u32| -> String {
            let name = match locale {
                Some(locale) => {
                    m.write_bytes(0x1000, &wide(locale)).unwrap();
                    0x1000
                }
                None => 0,
            };
            let length = call32(&ctx, &mut m, "KERNEL32.dll", "GetLocaleInfoEx", &[name, lctype, 0x2000, 85]);
            assert_ne!(length, 0, "{locale:?} {lctype:#x}");
            read_wide(&mut m, 0x2000)
        };
        const SNAME: u32 = 0x5C;
        const SPARENT: u32 = 0x6D;
        const INEUTRAL: u32 = 0x71;
        // The user's locale.
        for locale in [None, Some("en-US"), Some("EN-us")] {
            assert_eq!((ask(locale, SNAME), ask(locale, SPARENT), ask(locale, INEUTRAL)), ("en-US".into(), "en".into(), "0".into()));
        }
        // Its parent, neutral, whose parent is the invariant locale.
        assert_eq!((ask(Some("en"), SNAME), ask(Some("en"), SPARENT), ask(Some("en"), INEUTRAL)), ("en".into(), "".into(), "1".into()));
        // Others by their own names, spelled as Windows spells them.
        assert_eq!((ask(Some("de-de"), SNAME), ask(Some("de-DE"), SPARENT), ask(Some("de-DE"), 0x59)), ("de-DE".into(), "de".into(), "de".into()));
        // (Windows names zh-Hans-CN zh-CN, `locale2298.c`, #2298.)
        assert_eq!((ask(Some("zh-hans-cn"), SNAME), ask(Some("zh-Hans-CN"), SPARENT), ask(Some("zh-Hans"), SPARENT)), ("zh-CN".into(), "zh-Hans".into(), "zh".into()));
        // Whatever the name does not decide is en-US's.
        assert_eq!(ask(Some("de-DE"), 0x0E), ".");
        // The chain from any known locale ends at the invariant one.
        let mut culture = "zh-Hans-CN".to_string();
        let mut chain = Vec::new();
        while !culture.is_empty() && chain.len() < 8 {
            chain.push(culture.clone());
            culture = ask(Some(&culture), SPARENT);
        }
        assert_eq!(chain, ["zh-Hans-CN", "zh-Hans", "zh"]);
    }

    /// #782: GetLocaleInfoA gives a locale's text in that locale's own
    /// ANSI code page (LOCALE_IDEFAULTANSICODEPAGE: 1250 for Polish, 1251
    /// for Russian), in the system's with LOCALE_USE_CP_ACP (best fits
    /// there); the code pages follow the locale asked about.
    #[test]
    fn get_locale_info_a_converts_in_the_locale_s_own_code_page() {
        use crate::win32::nt6::testing::{call32, read_wide, wide, x86};
        let (ctx, mut m) = x86();
        let mut a = |lcid: u32, lctype: u32| -> (u32, Vec<u8>) {
            let length = call32(&ctx, &mut m, "KERNEL32.dll", "GetLocaleInfoA", &[lcid, lctype, 0x2000, 85]);
            (length as u32, crate::win32::read_cstr(&mut m, 0x2000))
        };
        const SCURRENCY: u32 = 0x14;
        const SNATIVELANGNAME: u32 = 0x04;
        const SNATIVECTRYNAME: u32 = 0x08;
        const USE_CP_ACP: u32 = 0x4000_0000;
        // Polish: zł in 1250, its best fit "zl" in 1252.
        assert_eq!(a(0x0415, SCURRENCY), (3, b"z\xB3".to_vec()));
        assert_eq!(a(0x0415, SCURRENCY | USE_CP_ACP), (3, b"zl".to_vec()));
        assert_eq!(a(0x0415, SNATIVECTRYNAME), (7, b"Polska".to_vec()));
        assert_eq!(a(0x0415, 0x1004), (5, b"1250".to_vec()), "LOCALE_IDEFAULTANSICODEPAGE");
        assert_eq!(a(0x0415, 0x0B), (4, b"852".to_vec()), "LOCALE_IDEFAULTCODEPAGE");
        assert_eq!(a(0x0419, 0x0B), (4, b"866".to_vec()));
        assert_eq!(a(0x0409, 0x0B), (4, b"437".to_vec()));
        assert_eq!(a(0x0407, 0x0B), (4, b"850".to_vec()), "German");
        // Russian: русский in 1251; 1252 has nothing for it.
        assert_eq!(a(0x0419, SNATIVELANGNAME), (8, b"\xF0\xF3\xF1\xF1\xEA\xE8\xE9".to_vec()));
        assert_eq!(a(0x0419, SNATIVELANGNAME | USE_CP_ACP), (8, b"???????".to_vec()));
        assert_eq!(a(0x0419, 0x1004), (5, b"1251".to_vec()));
        // ₽ is in neither.
        assert_eq!(a(0x0419, SCURRENCY), (2, b"?".to_vec()));
        // The user's locale (en-US) as before.
        assert_eq!(a(0x0400, SCURRENCY), (2, b"$".to_vec()));
        assert_eq!(a(0x0409, 0x1004), (5, b"1252".to_vec()));
        assert_eq!(a(0x0800, SNATIVELANGNAME), (8, b"English".to_vec()));
        // LOCALE_RETURN_NUMBER: the code page as a number.
        assert_eq!(call32(&ctx, &mut m, "KERNEL32.dll", "GetLocaleInfoA", &[0x0415, 0x2000_1004, 0x2000, 4]), 4);
        assert_eq!(m.read_u32(0x2000), Some(1250));
        // The W function: the text whole, for the LCID and by name.
        assert_eq!(call32(&ctx, &mut m, "KERNEL32.dll", "GetLocaleInfoW", &[0x0419, SNATIVECTRYNAME, 0x2000, 85]), 7);
        assert_eq!(read_wide(&mut m, 0x2000), "Россия");
        m.write_bytes(0x1000, &wide("pl-PL")).unwrap();
        assert_eq!(call32(&ctx, &mut m, "KERNEL32.dll", "GetLocaleInfoEx", &[0x1000, SCURRENCY, 0x2000, 85]), 3);
        assert_eq!(read_wide(&mut m, 0x2000), "zł");
        assert_eq!(call32(&ctx, &mut m, "KERNEL32.dll", "GetLocaleInfoEx", &[0x1000, 0x1004, 0x2000, 85]), 5);
        assert_eq!(read_wide(&mut m, 0x2000), "1250");
        assert_eq!(call32(&ctx, &mut m, "KERNEL32.dll", "GetLocaleInfoEx", &[0x1000, 0x6D, 0x2000, 85]), 3);
        assert_eq!(read_wide(&mut m, 0x2000), "pl", "its parent as before");
    }

    /// A 32-bit program under WOW64 sees SysWOW64 as its system folder;
    /// Wow64DisableWow64FsRedirection turns its thread's redirector off
    /// and Wow64RevertWow64FsRedirection puts back what was (#37).
    #[test]
    fn a_wow64_thread_turns_its_file_system_redirector_off_and_back() {
        use crate::win32::nt6::testing::{call32, read_wide, x86};
        let (ctx, mut m) = x86();
        ctx.shared.borrow_mut().needs_nt = true;
        ctx.shared.borrow_mut().current_thread = 7;
        let redirected = |ctx: &ApiContext| crate::win32::crt::Paths::of(ctx).absolute(b"C:\\WINDOWS\\System32\\x.dll");
        assert_eq!(redirected(&ctx), b"C:\\WINDOWS\\SysWOW64\\x.dll");
        assert_eq!(call32(&ctx, &mut m, "KERNEL32.dll", "Wow64DisableWow64FsRedirection", &[0x100]), 1);
        assert_eq!(m.read_u32(0x100), Some(0), "it was on");
        assert_eq!(redirected(&ctx), b"C:\\WINDOWS\\System32\\x.dll");
        // Another thread's stays on.
        ctx.shared.borrow_mut().current_thread = 8;
        assert_eq!(redirected(&ctx), b"C:\\WINDOWS\\SysWOW64\\x.dll");
        ctx.shared.borrow_mut().current_thread = 7;
        // Off twice: the inner revert leaves it off.
        assert_eq!(call32(&ctx, &mut m, "KERNEL32.dll", "Wow64DisableWow64FsRedirection", &[0x104]), 1);
        assert_eq!(m.read_u32(0x104), Some(1), "it was off");
        assert_eq!(call32(&ctx, &mut m, "KERNEL32.dll", "Wow64RevertWow64FsRedirection", &[1]), 1);
        assert_eq!(redirected(&ctx), b"C:\\WINDOWS\\System32\\x.dll");
        assert_eq!(call32(&ctx, &mut m, "KERNEL32.dll", "Wow64RevertWow64FsRedirection", &[0]), 1);
        assert_eq!(redirected(&ctx), b"C:\\WINDOWS\\SysWOW64\\x.dll");
        assert_eq!(call32(&ctx, &mut m, "KERNEL32.dll", "Wow64EnableWow64FsRedirection", &[0]), 1);
        assert_eq!(redirected(&ctx), b"C:\\WINDOWS\\System32\\x.dll");
        assert_eq!(call32(&ctx, &mut m, "KERNEL32.dll", "Wow64EnableWow64FsRedirection", &[1]), 1);
        assert_eq!(redirected(&ctx), b"C:\\WINDOWS\\SysWOW64\\x.dll");
        // Its system folders.
        assert_eq!(call32(&ctx, &mut m, "KERNEL32.dll", "GetSystemWow64DirectoryW", &[0x200, 64]), 19);
        assert_eq!(read_wide(&mut m, 0x200), "C:\\WINDOWS\\SysWOW64");
        // GetSystemDirectory: System32, which is SysWOW64 through the
        // redirector, and the 64-bit folder with it off (Firefox's
        // installer runs `$SYSDIR\regsvr32.exe` so).
        assert_eq!(call32(&ctx, &mut m, "KERNEL32.dll", "GetSystemDirectoryA", &[0x300, 64]), 19);
        assert_eq!(crate::win32::read_cstr(&mut m, 0x300), b"C:\\WINDOWS\\SYSTEM32");
        // A Windows 95 program: SYSTEM, and no redirector.
        let (old, mut m) = x86();
        assert_eq!(call32(&old, &mut m, "KERNEL32.dll", "GetSystemDirectoryA", &[0x300, 64]), 17);
        assert_eq!(crate::win32::read_cstr(&mut m, 0x300), b"C:\\WINDOWS\\SYSTEM");
        assert_eq!(crate::win32::crt::Paths::of(&old).absolute(b"C:\\WINDOWS\\System32\\x.dll"), b"C:\\WINDOWS\\System32\\x.dll");
    }

    /// #1874: GetSystemWow64DirectoryA and W as Windows answers them for
    /// 32-bit and 64-bit programs (wow1874.c's `dir` lines, run
    /// 51528968809): the length without the zero, or with too small a
    /// buffer (NULL too) the size needed and nothing written. Inno Setup 5
    /// takes Windows for 32-bit when the A one is missing.
    #[test]
    fn system_wow64_directory_in_both_forms_is_as_on_windows() {
        use crate::kernel::pe::ImportName;
        use crate::win32::nt6::testing::{call32, x64, x86, Sparse};
        let windows = include_str!("nt6/testdata/wow1874-windows.txt");
        let api = |ctx: &ApiContext, m: &mut Sparse, name: &str, args: &[u32]| -> u32 {
            if m.1 == 8 {
                let args = crate::kernel::syscall::Args::new(args.iter().map(|&a| u64::from(a)).collect(), true);
                crate::win32::x64::call(ctx, m, "KERNEL32.dll", &ImportName::ByName(name.into()), &args, 0).unwrap_or_else(|| panic!("{name}")).value
            } else {
                call32(ctx, m, "KERNEL32.dll", name, args) as u32
            }
        };
        for (ctx, mut m) in [x86(), x64()] {
            let mut lines = 0;
            for line in windows.lines().filter_map(|line| line.strip_prefix("dir ")) {
                let (call, answer) = line.split_once(" -> ").unwrap();
                if answer == "fault" {
                    continue; // a NULL buffer said to be big enough
                }
                let wide = call.starts_with('W');
                let size: u32 = call.split("size=").nth(1).unwrap().split(' ').next().unwrap().parse().unwrap();
                let buffer = if call.ends_with("buf=1") { 0x3000 } else { 0 };
                let _ = m.write_bytes(0x3000, &[0x41; 160]);
                let name = if wide { "GetSystemWow64DirectoryW" } else { "GetSystemWow64DirectoryA" };
                let ret = api(&ctx, &mut m, name, &[buffer, size]);
                let expected: u32 = answer.split("ret=").nth(1).unwrap().split(' ').next().unwrap().parse().unwrap();
                assert_eq!(ret, expected, "{line}");
                let text = answer.split("text=\"").nth(1).unwrap().split('"').next().unwrap();
                if text.starts_with("C:") {
                    let got = if wide { String::from_utf16_lossy(&unicode::read_wstr(&mut m, 0x3000)) } else { String::from_utf8_lossy(&crate::win32::read_cstr(&mut m, 0x3000)).into_owned() };
                    assert!(got.eq_ignore_ascii_case(text), "{line}: {got}");
                } else {
                    assert_eq!(m.read_bytes(0x3000, 2), Some(vec![0x41, 0x41]), "{line}: nothing written");
                }
                lines += 1;
            }
            assert_eq!(lines, 20);
        }
        // What Inno Setup 5 looks up next: it has to be there too.
        for name in ["GetSystemWow64DirectoryA", "GetSystemWow64DirectoryW", "RegDeleteKeyExA", "RegDeleteKeyExW"] {
            let dll = if name.starts_with("Reg") { "ADVAPI32.dll" } else { "KERNEL32.dll" };
            assert!(crate::win32::arg_count(dll, &ImportName::ByName(name.into())).is_some(), "{name}");
        }
    }

    #[test]
    fn is_os_answers_for_windows_10_x64() {
        // NSIS (Firefox's installer) writes the 64-bit registry view only
        // where IsOS(OS_WOW6432), SHLWAPI's ordinal 437, says it runs on a
        // 64-bit system; without it every WriteRegStr failed.
        assert_eq!(shlwapi_ordinal(437), Some("IsOS"));
        assert_eq!(crate::win32::arg_count("SHLWAPI.dll", &crate::kernel::pe::ImportName::Ordinal(437)), Some(1));
        assert!(is_os(30, false, false), "OS_WOW6432 for a 32-bit program");
        assert!(!is_os(30, false, true), "not for a 64-bit one");
        assert!(is_os(1, false, false) && is_os(18, false, true), "OS_NT, OS_XPORGREATER");
        assert!(!is_os(0, false, false) && !is_os(29, false, false), "not OS_WINDOWS (9x), not OS_ANYSERVER");
        // A program told it runs on Windows 95.
        assert!(is_os(0, true, false) && !is_os(1, true, false) && !is_os(30, true, false));
    }

    #[test]
    fn sh_set_value_makes_the_subkeys_and_sh_delete_value_does_not() {
        // SumatraPDF's installer writes its uninstall entry and file types
        // with SHSetValueW and cleans up with SHDeleteValueW (#1849); what
        // Windows does is shval1849.c's (Server 2025 and 2022, x64 and x86
        // alike).
        use crate::win32::nt6::testing::{call32, wide, x86};
        const HKCU: u32 = 0x8000_0001;
        let (ctx, mut m) = x86();
        let (deep, top, nope) = (0x1000, 0x1200, 0x1300);
        m.write_bytes(deep, &wide("Software\\OTW-1849-shvalue\\A\\B")).unwrap();
        m.write_bytes(top, &wide("Software\\OTW-1849-shvalue")).unwrap();
        m.write_bytes(nope, &wide("Software\\OTW-1849-shvalue\\Nope")).unwrap();
        for (at, text) in [(0x1400, "sz"), (0x1410, "dw"), (0x1420, "bin"), (0x1430, "nodata"), (0x1440, "top"), (0x1450, "top2")] {
            m.write_bytes(at, &wide(text)).unwrap();
        }
        m.write_bytes(0x1500, &wide("hi")).unwrap();
        m.write_bytes(0x1510, &0x1234_5678u32.to_le_bytes()).unwrap();
        m.write_bytes(0x1520, &wide("again")).unwrap();
        m.write_bytes(0x1530, &[0, 0]).unwrap();
        // (type, bytes) of a value of a subkey, or the open/query error.
        let read = |m: &mut crate::win32::nt6::testing::Sparse, subkey: u32, value: u32| -> Result<(u32, Vec<u8>), u64> {
            let opened = call32(&ctx, m, "ADVAPI32.dll", "RegOpenKeyExW", &[HKCU, subkey, 0, 0x2_0019, 0x1800]);
            if opened != 0 {
                return Err(opened);
            }
            let key = m.read_u32(0x1800).unwrap();
            m.write_bytes(0x1808, &64u32.to_le_bytes()).unwrap();
            let status = call32(&ctx, m, "ADVAPI32.dll", "RegQueryValueExW", &[key, value, 0, 0x180C, 0x1810, 0x1808]);
            call32(&ctx, m, "ADVAPI32.dll", "RegCloseKey", &[key]);
            if status != 0 {
                return Err(status);
            }
            let size = m.read_u32(0x1808).unwrap() as usize;
            Ok((m.read_u32(0x180C).unwrap(), m.read_bytes(0x1810, size).unwrap()))
        };
        let set = |m: &mut crate::win32::nt6::testing::Sparse, key: u32, subkey: u32, value: u32, kind: u32, data: u32, size: u32| {
            call32(&ctx, m, "SHLWAPI.dll", "SHSetValueW", &[key, subkey, value, kind, data, size])
        };
        // Subkeys not there are made, values of any type set.
        assert_eq!(set(&mut m, HKCU, deep, 0x1400, 1, 0x1500, 6), 0);
        assert_eq!(read(&mut m, deep, 0x1400), Ok((1, wide("hi"))));
        assert_eq!(set(&mut m, HKCU, deep, 0x1410, 4, 0x1510, 4), 0);
        assert_eq!(read(&mut m, deep, 0x1410), Ok((4, vec![0x78, 0x56, 0x34, 0x12])));
        assert_eq!(set(&mut m, HKCU, deep, 0x1420, 3, 0x1510, 3), 0);
        assert_eq!(read(&mut m, deep, 0x1420), Ok((3, vec![0x78, 0x56, 0x34])));
        // A NULL name is the default value; no data a value of none.
        assert_eq!(set(&mut m, HKCU, deep, 0, 1, 0x1500, 6), 0);
        assert_eq!(read(&mut m, deep, 0), Ok((1, wide("hi"))));
        assert_eq!(set(&mut m, HKCU, deep, 0x1430, 1, 0, 0), 0);
        // (Windows' RegGetValueW read it as one terminating zero.)
        assert_eq!(read(&mut m, deep, 0x1430), Ok((1, vec![0, 0])));
        assert_eq!(set(&mut m, HKCU, deep, 0x1400, 1, 0x1520, 12), 0);
        assert_eq!(read(&mut m, deep, 0x1400), Ok((1, wide("again"))));
        // A NULL or empty subkey: the key itself.
        assert_eq!(call32(&ctx, &mut m, "ADVAPI32.dll", "RegOpenKeyExW", &[HKCU, top, 0, 0xF003F, 0x1700]), 0);
        let key = m.read_u32(0x1700).unwrap();
        assert_eq!(set(&mut m, key, 0, 0x1440, 4, 0x1510, 4), 0);
        assert_eq!(set(&mut m, key, 0x1530, 0x1450, 4, 0x1510, 4), 0);
        call32(&ctx, &mut m, "ADVAPI32.dll", "RegCloseKey", &[key]);
        assert_eq!(read(&mut m, top, 0x1440), Ok((4, vec![0x78, 0x56, 0x34, 0x12])));
        assert_eq!(read(&mut m, top, 0x1450), Ok((4, vec![0x78, 0x56, 0x34, 0x12])));
        // Deleted: once, then ERROR_FILE_NOT_FOUND; a subkey not there is
        // that too and is not made.
        let delete = |m: &mut crate::win32::nt6::testing::Sparse, subkey: u32, value: u32| call32(&ctx, m, "SHLWAPI.dll", "SHDeleteValueW", &[HKCU, subkey, value]);
        assert_eq!(delete(&mut m, deep, 0x1410), 0);
        assert_eq!(read(&mut m, deep, 0x1410), Err(2));
        assert_eq!(delete(&mut m, deep, 0x1410), 2);
        assert_eq!(delete(&mut m, nope, 0x1410), 2);
        assert_eq!(read(&mut m, nope, 0x1410), Err(2), "the subkey was not made");
        assert_eq!(delete(&mut m, deep, 0), 0);
        assert_eq!(read(&mut m, deep, 0), Err(2));
        for value in [0x1400, 0x1420, 0x1430] {
            assert_eq!(delete(&mut m, deep, value), 0);
        }
        // The key stays when its last value goes.
        assert_eq!(call32(&ctx, &mut m, "ADVAPI32.dll", "RegOpenKeyExW", &[HKCU, deep, 0, 0x2_0019, 0x1700]), 0);
        let key = m.read_u32(0x1700).unwrap();
        call32(&ctx, &mut m, "ADVAPI32.dll", "RegCloseKey", &[key]);
        assert_eq!(call32(&ctx, &mut m, "SHLWAPI.dll", "SHDeleteKeyW", &[HKCU, top]), 0);
    }

    #[test]
    fn sh_delete_key_takes_the_subkey_and_all_under_it() {
        // VLC's installer registers axvlc.dll (regsvr32 /s), whose
        // DllRegisterServer first cleans up with SHDeleteKeyW and
        // UnRegisterTypeLib (#158).
        use crate::win32::nt6::testing::{call32, wide, x86};
        const HKCU: u32 = 0x8000_0001;
        let (ctx, mut m) = x86();
        m.write_bytes(0x1000, &wide("Software\\OTW-158-shdeletekey\\Inner\\Deeper")).unwrap();
        m.write_bytes(0x1200, &wide("Software\\OTW-158-shdeletekey")).unwrap();
        let created = call32(&ctx, &mut m, "ADVAPI32.dll", "RegCreateKeyExW", &[HKCU, 0x1000, 0, 0, 0, 0xF003F, 0, 0x1400, 0]);
        assert_eq!(created, 0);
        let key = m.read_u32(0x1400).unwrap();
        call32(&ctx, &mut m, "ADVAPI32.dll", "RegCloseKey", &[key]);
        assert_eq!(call32(&ctx, &mut m, "SHLWAPI.dll", "SHDeleteKeyW", &[HKCU, 0x1200]), 0);
        let open = call32(&ctx, &mut m, "ADVAPI32.dll", "RegOpenKeyExW", &[HKCU, 0x1000, 0, 0x2_0019, 0x1400]);
        assert_eq!(open, 2, "the deeper key went with it");
        assert_eq!(call32(&ctx, &mut m, "ADVAPI32.dll", "RegOpenKeyExW", &[HKCU, 0x1200, 0, 0x2_0019, 0x1400]), 2);
        assert_eq!(call32(&ctx, &mut m, "SHLWAPI.dll", "SHDeleteKeyW", &[HKCU, 0x1200]), 2, "ERROR_FILE_NOT_FOUND the second time");
        // A type library that is not registered (`nt6::typelib`).
        m.write_bytes(0x1600, &[0x11; 16]).unwrap();
        assert_eq!(call32(&ctx, &mut m, "OLEAUT32.dll", "UnRegisterTypeLib", &[0x1600, 1, 0, 0, 3]), 0x8002_801C);
    }

    #[test]
    fn layered_windows_are_there_for_qt() {
        // Qt 5 (VLC 3's interface) looks UpdateLayeredWindow up in USER32
        // at start and stops ("This version of Windows is not supported")
        // without it.
        for name in ["UpdateLayeredWindow", "UpdateLayeredWindowIndirect", "SetLayeredWindowAttributes", "GetLayeredWindowAttributes"] {
            assert!(crate::win32::has_implementation("USER32.dll", &crate::kernel::pe::ImportName::ByName(name.into())), "{name}");
        }
        // UPDATELAYEREDWINDOWINFO, 64-bit: cbSize 80, pptDst at 16, psize
        // at 24, hdcSrc at 32, pptSrc at 40.
        let mut info = vec![0u8; 80];
        info[0..4].copy_from_slice(&80u32.to_le_bytes());
        for (at, value) in [(16, 0x100u32), (24, 0x108), (32, 0x5_0000), (40, 0x110)] {
            info[at..at + 4].copy_from_slice(&value.to_le_bytes());
        }
        let layered = Layered::from_info(7, &info, true).unwrap();
        assert_eq!(layered, Layered { window: 7, position: 0x100, size: 0x108, source: 0x5_0000, source_point: 0x110, ..Default::default() });
        assert_eq!(layered.position_flags(), 0x14, "moved and sized");
        // 32-bit: 40 bytes, 4-byte fields.
        let mut info = vec![0u8; 40];
        info[0..4].copy_from_slice(&40u32.to_le_bytes());
        info[12..16].copy_from_slice(&0x108u32.to_le_bytes());
        let layered = Layered::from_info(7, &info, false).unwrap();
        assert_eq!((layered.position, layered.size), (0, 0x108));
        assert_eq!(layered.position_flags(), 0x16, "sized, not moved");
        info[0..4].copy_from_slice(&12u32.to_le_bytes());
        assert_eq!(Layered::from_info(7, &info, false), None, "a wrong cbSize");
    }

    /// Flat guest memory from address 0.
    struct Flat(Vec<u8>);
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
    }

    /// The structure at 0x100 (`size` bytes, its size field set, the rest
    /// 0xCC) after `dll!name` filled it in, the byte after it, and the
    /// call's result.
    fn version_struct(ctx: &ApiContext, dll: &str, name: &str, size: u32) -> (u32, Vec<u8>, u8) {
        let mut memory = Flat(vec![0xCC; 0x400]);
        memory.write_u32(0x100, size).unwrap();
        let result = call(ctx, &mut memory, dll, name, &[0x100]);
        (result, memory.read_bytes(0x100, size as usize).unwrap(), memory.0[0x100 + size as usize])
    }

    fn version_of(info: &[u8]) -> [u32; 4] {
        let at = |offset: usize| u32::from_le_bytes(info[offset..offset + 4].try_into().unwrap());
        [at(4), at(8), at(12), at(16)]
    }

    #[test]
    fn rtl_get_version_tells_64_bit_programs_windows_10_as_get_version_ex_does() {
        // Issue #43: 64-bit programs got the missing function's
        // STATUS_SUCCESS with the structure left as it was. IrfanView 64's
        // installer zeroes it first, so it saw major version 0, fell back
        // to VerifyVersionInfo and took the system for Windows 8; the .NET
        // runtime saw 0.0.0.
        // (A program whose manifest says it supports Windows 10: told
        // the same by GetVersionEx.)
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().x64 = true;
        ctx.shared.borrow_mut().supported_os = Some(SupportedOs::Windows10);
        assert_eq!(arg_count("RtlGetVersion"), Some(1));
        // RTL_OSVERSIONINFOW (276 bytes).
        let (status, info, after) = version_struct(&ctx, "ntdll.dll", "RtlGetVersion", 276);
        assert_eq!(status, 0, "STATUS_SUCCESS");
        assert_eq!(&info[..4], &276u32.to_le_bytes(), "the size is the caller's");
        assert_eq!(version_of(&info), [10, 0, 19045, 2], "10.0.19045, VER_PLATFORM_WIN32_NT");
        assert_eq!(info[20..24], [0, 0, 0xCC, 0xCC], "an empty szCSDVersion: its end alone (#2707)");
        assert_eq!(after, 0xCC, "nothing written past RTL_OSVERSIONINFOW");
        // The same bytes as GetVersionExW's OSVERSIONINFOW.
        let (ok, by_kernel32, _) = version_struct(&ctx, "KERNEL32.dll", "GetVersionExW", 276);
        assert_eq!(ok, 1);
        assert_eq!(info, by_kernel32);

        // RTL_OSVERSIONINFOEXW (284 bytes): service pack 0.0, no suites,
        // VER_NT_WORKSTATION.
        let (status, ex, _) = version_struct(&ctx, "ntdll.dll", "RtlGetVersion", 284);
        assert_eq!(status, 0);
        assert_eq!(version_of(&ex), [10, 0, 19045, 2]);
        assert_eq!(&ex[276..], &[0, 0, 0, 0, 0, 0, 1, 0xCC]);
        assert_eq!(ex[..283], version_struct(&ctx, "KERNEL32.dll", "GetVersionExW", 284).1[..283]);

        // VerifyVersionInfoW agrees (VER_MAJORVERSION | VER_MINORVERSION).
        let verify = |major: u32, minor: u32, condition: u32| verify_version(&ctx, major, minor, condition);
        assert_eq!(verify(10, 0, 3), 1, "VER_GREATER_EQUAL 10.0");
        assert_eq!(verify(10, 0, 1), 1, "VER_EQUAL 10.0");
        assert_eq!(verify(6, 2, 1), 0, "not Windows 8");
    }

    /// VerifyVersionInfoW(major.minor, VER_MAJORVERSION | VER_MINORVERSION,
    /// `condition` for both).
    fn verify_version(ctx: &ApiContext, major: u32, minor: u32, condition: u32) -> u32 {
        let mut memory = Flat(vec![0; 0x400]);
        memory.write_u32(0x100, 284).unwrap();
        memory.write_u32(0x104, major).unwrap();
        memory.write_u32(0x108, minor).unwrap();
        let mask = condition << 3 | condition;
        call(ctx, &mut memory, "KERNEL32.dll", "VerifyVersionInfoW", &[0x100, 3, mask, 0])
    }

    #[test]
    fn rtl_verify_version_info_compares_with_the_real_version() {
        // Issue #468: WPF's PresentationNative asks RtlVerifyVersionInfo
        // for each IsWindows*OrGreater. It was missing (its stub said
        // STATUS_NOT_IMPLEMENTED: "no"), so WPF took the system for older
        // than XP SP2 and OSVersionHelper.GetOsVersion threw. Like
        // RtlGetVersion it tells the real version, also to a program
        // whose manifest stops at Windows 8 (ILSpy's has Windows 10).
        for supported in [None, Some(SupportedOs::Windows10)] {
            let ctx = ApiContext::default();
            ctx.shared.borrow_mut().x64 = true;
            ctx.shared.borrow_mut().supported_os = supported;
            assert_eq!(arg_count("RtlVerifyVersionInfo"), Some(4));
            // (major, minor, build, VER_MAJORVERSION | VER_MINORVERSION
            // [| VER_BUILDNUMBER], VER_GREATER_EQUAL each)
            let verify = |major: u32, minor: u32, build: Option<u32>| {
                let mut memory = Flat(vec![0; 0x400]);
                memory.write_u32(0x100, 284).unwrap();
                memory.write_u32(0x104, major).unwrap();
                memory.write_u32(0x108, minor).unwrap();
                memory.write_u32(0x10C, build.unwrap_or(0)).unwrap();
                let (types, mask) = match build {
                    Some(_) => (7, 3 << 6 | 3 << 3 | 3),
                    None => (3, 3 << 3 | 3),
                };
                call(&ctx, &mut memory, "ntdll.dll", "RtlVerifyVersionInfo", &[0x100, types, mask, 0])
            };
            assert_eq!(verify(10, 0, Some(17763)), 0, "Windows 10 RS5 or later");
            assert_eq!(verify(10, 0, None), 0, "Windows 10 or later");
            assert_eq!(verify(6, 1, None), 0, "Windows 7 or later");
            assert_eq!(verify(5, 1, None), 0, "XP or later");
            assert_eq!(verify(10, 0, Some(30000)), 0xC000_0059, "not a later build");
            assert_eq!(verify(11, 0, None), 0xC000_0059, "not a later major version");
            // No type or no condition: an invalid parameter, as on Windows.
            let mut memory = Flat(vec![0; 0x400]);
            assert_eq!(call(&ctx, &mut memory, "ntdll.dll", "RtlVerifyVersionInfo", &[0x100, 0, 3, 0]), 0xC000_000D);
            assert_eq!(call(&ctx, &mut memory, "ntdll.dll", "RtlVerifyVersionInfo", &[0x100, 3, 0, 0]), 0xC000_000D);
        }
    }

    #[test]
    fn programs_without_a_windows_10_manifest_are_told_windows_8_but_by_rtl_get_version() {
        // Issue #131: as on Windows 8.1 and later. IrfanView's installers
        // have no <supportedOS>: GetVersionEx and VerifyVersionInfo say
        // 6.2 (build 9200), RtlGetVersion the real 10.0.19045, which is
        // what their version helper asks first.
        for (x64, needs_nt) in [(true, false), (false, true)] {
            let ctx = ApiContext::default();
            ctx.shared.borrow_mut().x64 = x64;
            ctx.shared.borrow_mut().needs_nt = needs_nt;
            for (supported, told) in [
                (None, [6, 2, 9200, 2]),
                (Some(SupportedOs::Windows7), [6, 2, 9200, 2]),
                (Some(SupportedOs::Windows8), [6, 2, 9200, 2]),
                (Some(SupportedOs::Windows81), [6, 3, 9600, 2]),
                (Some(SupportedOs::Windows10), [10, 0, 19045, 2]),
            ] {
                ctx.shared.borrow_mut().supported_os = supported;
                let (ok, info, _) = version_struct(&ctx, "KERNEL32.dll", "GetVersionExW", 284);
                assert_eq!((ok, version_of(&info)), (1, told), "{supported:?}");
                assert_eq!(version_of(&version_struct(&ctx, "KERNEL32.dll", "GetVersionExA", 156).1), told);
                let (status, info, _) = version_struct(&ctx, "ntdll.dll", "RtlGetVersion", 284);
                assert_eq!((status, version_of(&info)), (0, [10, 0, 19045, 2]), "RtlGetVersion is not lowered");
                let at_least_10 = verify_version(&ctx, 10, 0, 3);
                assert_eq!(at_least_10, u32::from(told[0] == 10), "{supported:?}");
                assert_eq!(verify_version(&ctx, 6, 2, 3), 1);
                assert_eq!(verify_version(&ctx, told[0], told[1], 1), 1, "VER_EQUAL to what it is told");
            }
        }
        // A program told Windows 95 is told Windows 95, manifest or not.
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().supported_os = None;
        assert_eq!(version_of(&version_struct(&ctx, "KERNEL32.dll", "GetVersionExW", 276).1)[..3], [4, 0, 950]);
    }

    #[test]
    fn rtl_get_version_tells_32_bit_programs_what_get_version_ex_tells_them() {
        // WiX's Burn (a 32-bit program that needs NT, its manifest naming
        // Windows 10): Windows 10.
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().needs_nt = true;
        ctx.shared.borrow_mut().supported_os = Some(SupportedOs::Windows10);
        let (status, info, _) = version_struct(&ctx, "ntdll.dll", "RtlGetVersion", 284);
        assert_eq!(status, 0);
        assert_eq!(version_of(&info), [10, 0, 19045, 2]);
        assert_eq!(info[..283], version_struct(&ctx, "KERNEL32.dll", "GetVersionExW", 284).1[..283]);
        // A program told it runs on Windows 95 is told so here too.
        let ctx = ApiContext::default();
        let (_, info, _) = version_struct(&ctx, "ntdll.dll", "RtlGetVersion", 276);
        assert_eq!(version_of(&info)[..3], [4, 0, 950]);
        assert_eq!(info, version_struct(&ctx, "KERNEL32.dll", "GetVersionExW", 276).1);
    }
}

#[cfg(test)]
#[path = "modern_api1852_tests.rs"]
mod api1852_tests;
#[cfg(test)]
#[path = "modern_api1884_tests.rs"]
mod api1884_tests;
#[cfg(test)]
#[path = "modern_api1914_tests.rs"]
mod api1914_tests;
#[cfg(test)]
#[path = "modern_api2588_tests.rs"]
mod api2588_tests;
#[cfg(test)]
#[path = "modern_high_tests.rs"]
mod high_tests;
#[cfg(test)]
#[path = "modern_version2705_tests.rs"]
mod version2705_tests;
