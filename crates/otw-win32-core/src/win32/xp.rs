//! KERNEL32 functions from later Windows (NT 4, 2000, XP) that programs
//! built for them import, mostly through their C runtime: timing, the
//! unhandled-exception filter, pointer encoding, code-page information and
//! console stubs.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::{
    kernel::eh,
    win32::{ApiContext, ApiOutcome, GuestMemory, GuestMemoryAt},
};

pub fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "GetUserDefaultUILanguage" | "GetSystemDefaultUILanguage" | "IsDebuggerPresent" | "GetConsoleCP"
        | "GetConsoleOutputCP" | "GetUserDefaultLangID" | "GetSystemDefaultLangID" | "GetUserDefaultLCID"
        | "GetSystemDefaultLCID" | "GetLogicalDrives" | "GetEnvironmentStrings" | "GetEnvironmentStringsA" => 0,
        "HeapDestroy" | "SetHandleCount" | "SetEvent" | "ResetEvent" | "PulseEvent"
        | "UnmapViewOfFile" | "SetDllDirectoryW" | "SetDllDirectoryA" | "FreeEnvironmentStringsA" => 1,
        "IsValidLocale" | "EnumSystemLocalesA" | "EnumSystemLocalesW" | "InterlockedExchangeAdd"
        | "IsValidLanguageGroup" => 2,
        "HeapCreate" | "VirtualFree" | "GetProcessAffinityMask" | "VirtualQuery" | "EnumUILanguagesA" | "EnumUILanguagesW" => 3,
        "VirtualAlloc" | "GetDiskFreeSpaceExW" | "GetDiskFreeSpaceExA" | "CreateEventW" => 4,
        "MapViewOfFile" => 5,
        "MapViewOfFileEx" => 6,
        "CreateFileMappingA" | "CreateFileMappingW" | "CreateThread" | "GetNumberFormatW" | "GetNumberFormatA" => 6,
        "CreateProcessW" | "CreateProcessA" => 10,
        "IsProcessorFeaturePresent" | "QueryPerformanceCounter"
        | "QueryPerformanceFrequency" | "UnhandledExceptionFilter" | "SetUnhandledExceptionFilter"
        | "IsValidCodePage" | "EncodePointer" | "DecodePointer" | "GetFileType" => 1,
        "GetCPInfo" | "GetConsoleMode" | "SetStdHandle" | "TerminateProcess" | "InitializeCriticalSectionAndSpinCount" => 2,
        "DosDateTimeToFileTime" => 3,
        "VirtualProtect" => 4,
        "HeapQueryInformation" | "ReadConsoleW" | "WriteConsoleW" | "SetFilePointerEx" => 5,
        _ => return None,
    })
}

/// IsValidLanguageGroup(group, LGRPID_INSTALLED (1) or LGRPID_SUPPORTED
/// (2)): Windows knows groups 1 to 17; OTW, an English system, has only
/// Western Europe and United States (1) installed.
fn language_group_valid(group: u32, flags: u32) -> bool {
    match flags {
        1 => group == 1,
        2 => (1..=17).contains(&group),
        _ => false,
    }
}

/// SetErrorMode's SEM_NOGPFAULTERRORBOX: no report of a crash.
pub const SEM_NOGPFAULTERRORBOX: u32 = 0x0002;

/// What a filter answers to run the `__except` block (and so end the
/// process, in the C runtime's frame round a thread's start).
pub const EXCEPTION_EXECUTE_HANDLER: i32 = 1;
/// What a C runtime ends the program with for an invalid parameter when
/// it is not told of fast fail.
pub const STATUS_INVALID_CRUNTIME_PARAMETER: u32 = 0xC000_0417;

/// Whether a debugger is attached to the process. OTW has none (as
/// IsDebuggerPresent says).
pub fn debugger_present(_ctx: &ApiContext) -> bool {
    false
}

/// Whether UnhandledExceptionFilter reports a crash no filter took: not
/// with SEM_NOGPFAULTERRORBOX in the error mode (SetErrorMode).
pub fn reports_crash(ctx: &ApiContext) -> bool {
    ctx.shared.borrow().error_mode & SEM_NOGPFAULTERRORBOX == 0
}

/// `UnhandledExceptionFilter(pointers)`, as KERNELBASE's: what the C
/// runtime's `__except` round `main` (and each thread's start) asks
/// through `_XcptFilter`/`__scrt_unhandled_exception_filter` (#310).
/// With a debugger attached, EXCEPTION_CONTINUE_SEARCH: the debugger gets
/// the second chance. Otherwise the program's top-level filter
/// (SetUnhandledExceptionFilter), called at its whole address with the
/// same pointers, has the say: whatever it answers but
/// EXCEPTION_CONTINUE_SEARCH is the answer (EXCEPTION_CONTINUE_EXECUTION
/// goes on at the context as it left it; EXCEPTION_EXECUTE_HANDLER ends
/// the process with no report, the crash reporter having done that). With
/// no filter, or one that searches on, the crash is reported (Windows'
/// error reporting; OTW's log line, the one its dispatcher writes)
/// unless the error mode has SEM_NOGPFAULTERRORBOX, and the answer is
/// EXCEPTION_EXECUTE_HANDLER: the process ends with the exception's code.
pub fn unhandled_exception_filter(ctx: &ApiContext, memory: &mut dyn GuestMemory, pointers: u64) -> i32 {
    if debugger_present(ctx) {
        return eh::EXCEPTION_CONTINUE_SEARCH;
    }
    let filter = ctx.shared.borrow().unhandled_filter;
    if filter != 0 {
        let verdict = memory.call_guest_at(filter, &[pointers]).map(|value| value as u32 as i32);
        if memory.resume_pending() || memory.stopping() {
            // The filter went elsewhere (a longjmp, ExitProcess).
            return eh::EXCEPTION_CONTINUE_SEARCH;
        }
        match verdict {
            Some(eh::EXCEPTION_CONTINUE_SEARCH) | None => {}
            Some(verdict) => return verdict,
        }
    }
    if reports_crash(ctx) {
        let wide = memory.ptr_size() == 8;
        let read = |memory: &mut dyn GuestMemory, va: u64| -> u64 {
            let bytes = memory.read_bytes_at(va, if wide { 8 } else { 4 }).or_else(|| memory.read_bytes(va as u32, if wide { 8 } else { 4 }));
            bytes.map(|b| b.iter().rev().fold(0u64, |value, &byte| value << 8 | u64::from(byte))).unwrap_or(0)
        };
        let record = read(memory, pointers);
        let context = read(memory, pointers + if wide { 8 } else { 4 });
        let code = read(memory, record) as u32;
        let at = read(memory, record + if wide { 0x10 } else { 0x0C });
        eprintln!("[eh] unhandled exception {code:#010x} at {at:#x}; this program has performed an illegal operation and will be shut down");
        // The C runtime's invalid parameter: what the process was started
        // with says whether its start-up was given a block it ends for
        // (#2874).
        if code == STATUS_INVALID_CRUNTIME_PARAMETER {
            eprintln!("{}", crate::win32::sync::startup_note(ctx));
        }
        // "<program> has stopped working" (#28).
        super::werfault::report(ctx, memory, record, context);
    }
    EXCEPTION_EXECUTE_HANDLER
}

/// FILETIME (100 ns since 1601) of a Unix time.
/// What IsProcessorFeaturePresent answers on an x64 machine: what its
/// processor's CPUID says (the emulated one's in the test runner), and NX
/// (12), as DEP is on (#2658). Programs check before they go on (Firefox's
/// installer for SSE2, Paint.NET for SSE4.2, #2704). Fast fail (23) is not
/// told, so C runtimes keep to their plain paths.
pub fn processor_feature(feature: u32) -> bool {
    let features = crate::kernel::memory::machine_features(None);
    feature < 128 && features >> feature & 1 != 0
}

fn filetime(duration: std::time::Duration) -> u64 {
    duration.as_secs() * 10_000_000 + duration.subsec_nanos() as u64 / 100 + 116_444_736_000_000_000
}

pub fn dispatch(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u32]) -> Option<ApiOutcome> {
    let count = arg_count(name)?;
    if args.len() < count {
        return None;
    }
    let ok = |value: u32| Some(ApiOutcome::new(value, count));
    // A 64-bit program's pointers whole: above 4 GiB with a low half of 0
    // is no NULL (#2028).
    let w = |index: usize| crate::win32::x64::whole_arg(ctx, args, index);
    let write_u64 = |memory: &mut dyn GuestMemory, va: u64, value: u64| {
        let _ = memory.write_bytes_at(va, &value.to_le_bytes());
    };
    match name {
        "QueryPerformanceCounter" => {
            let micros = crate::win32::clock::uptime_us();
            write_u64(memory, w(0), micros);
            ok(1)
        }
        "QueryPerformanceFrequency" => {
            write_u64(memory, w(0), 1_000_000);
            ok(1)
        }
        "IsDebuggerPresent" => ok(debugger_present(ctx) as u32),
        // As the program's processor says (an ARM64 program's or an x64
        // one's on an ARM64 machine, #1345), else [`processor_feature`].
        "IsProcessorFeaturePresent" => {
            let features = crate::win32::processor::features(&ctx.shared.borrow());
            ok(u32::from(args[0] < 128 && features >> args[0] & 1 != 0))
        }
        "UnhandledExceptionFilter" => ok(unhandled_exception_filter(ctx, memory, u64::from(args[0])) as u32),
        "SetUnhandledExceptionFilter" => {
            let mut shared = ctx.shared.borrow_mut();
            ok(std::mem::replace(&mut shared.unhandled_filter, u64::from(args[0])) as u32)
        }
        "TerminateProcess" => {
            // This process: by its pseudo handle, or a handle to itself
            // (DuplicateHandle of the pseudo handle, #299).
            let me = ctx.shared.borrow().pid;
            if args[0] == u32::MAX || crate::win32::sync::process_id(ctx, args[0]) == Some(me) {
                // What its views of files wrote stays written (#1369).
                crate::win32::mapped_file::process_exiting(ctx, memory);
                Some(ApiOutcome { wide: None, value: 1, arg_count: count, exit_code: Some(args[1]) })
            } else {
                ok(0)
            }
        }
        "IsValidCodePage" => ok(u32::from(matches!(args[0], 437 | 850 | 852 | 866 | 932 | 936 | 949 | 950 | 1250 | 1251 | 1252 | 1253 | 20127 | 28591 | 65001))),
        "GetCPInfo" => {
            // CPINFO: MaxCharSize 1, DefaultChar '?', no lead bytes; a
            // double-byte code page's 2 and its lead bytes' ranges, as
            // GetCPInfoExW gave them on Windows (oemfit.py's "I 2 3f00
            // 819fe0fc0000..." for 932, #934).
            let mut info = vec![0u8; 20];
            info[0] = 1;
            info[4] = b'?';
            if let Some(table) = crate::win32::unicode::dbcs(args[0]) {
                info[0] = 2;
                for (index, &(first, last)) in table.leads.iter().enumerate() {
                    info[6 + 2 * index] = first;
                    info[7 + 2 * index] = last;
                }
            }
            let _ = memory.write_bytes_at(w(1), &info);
            ok(1)
        }
        "GetConsoleMode" | "ReadConsoleW" | "WriteConsoleW" => ok(0),
        "GetConsoleCP" | "GetConsoleOutputCP" => ok(437),
        "SetStdHandle" => {
            // (which, handle): what GetStdHandle and the programs this one
            // starts get.
            let index = match args[0] as i32 {
                -10 => 0,
                -11 => 1,
                -12 => 2,
                _ => return ok(0),
            };
            // (The console's own, a value or the handle GetStdHandle
            // answered for it, #1244: the console's.)
            let console = (-12..=-10).contains(&(args[1] as i32)) || crate::win32::console_base::std_handle_index(args[1]) == Some(index);
            let handle = if console { 0 } else { args[1] };
            let mut shared = ctx.shared.borrow_mut();
            shared.std_handles[index] = handle;
            // A handle in place of one CloseHandle closed (#1231); NULL
            // is none, what the programs it starts get too (`std1209.c`,
            // #1224).
            shared.std_none[index] = args[1] == 0;
            drop(shared);
            // ProcessParameters' StandardInput, Output or Error: the
            // handle given (#1999, peb1999.c).
            crate::win32::procparams::std_handle_changed(ctx, memory, index, u64::from(args[1]));
            crate::win32::dlls::registry::crt().forget_log_stream(ctx);
            ok(1)
        }
        "GetUserDefaultUILanguage" | "GetSystemDefaultUILanguage" | "GetUserDefaultLangID" | "GetSystemDefaultLangID" => {
            ok(0x0409)
        }
        "DosDateTimeToFileTime" => {
            let (date, time) = (args[0] & 0xFFFF, args[1] & 0xFFFF);
            let (year, month, day) = (1980 + (date >> 9) as i64, ((date >> 5) & 15) as i64, (date & 31) as i64);
            let (hour, minute, second) = ((time >> 11) as i64, ((time >> 5) & 63) as i64, ((time & 31) * 2) as i64);
            // Days from 1970-01-01 (civil-from-days inverse).
            let (y, m) = if month <= 2 { (year - 1, month + 9) } else { (year, month - 3) };
            let era = y.div_euclid(400);
            let yoe = y - era * 400;
            let doy = (153 * m + 2) / 5 + day - 1;
            let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
            let days = era * 146097 + doe - 719468;
            let secs = days * 86400 + hour * 3600 + minute * 60 + second;
            write_u64(memory, w(2), filetime(std::time::Duration::from_secs(secs.max(0) as u64)));
            ok(1)
        }
        "VirtualProtect" => {
            // (A view takes only what its own protection allows, #1378.)
            match crate::win32::vmem::virtual_protect(ctx, memory, args[0], args[1], args[2]) {
                Ok(old) => {
                    // (The program's DWORD whole, #1919.)
                    let _ = memory.write_u32_at(crate::win32::x64::whole_arg(ctx, args, 3), old);
                    ok(1)
                }
                Err(refusal) => {
                    ctx.shared.borrow_mut().last_error = refusal.error;
                    ok(0)
                }
            }
        }
        // The pointer itself, given back whole.
        "EncodePointer" | "DecodePointer" => ok(crate::win32::x64::give_back(ctx, w(0))),
        "InitializeCriticalSectionAndSpinCount" => ok(1),
        "HeapQueryInformation" => ok(0),
        "GetFileType" => {
            let Some(raw) = crate::win32::no_handle::narrow(w(0)) else {
                ctx.shared.borrow_mut().last_error = 6;
                return ok(0);
            };
            let redirected = crate::win32::no_handle::std_index(raw)
                .filter(|_| !crate::win32::no_handle::is_closed_std(ctx, raw))
                .map(|i| ctx.shared.borrow().std_handles[i])
                .unwrap_or(0);
            let handle = crate::win32::no_handle::untag(ctx, if redirected != 0 { redirected } else { raw });
            if crate::win32::no_handle::is_closed_std(ctx, handle)
                || crate::win32::no_handle::is_no_handle(ctx, handle)
                || crate::win32::no_handle::is_no_file(ctx, handle)
            {
                ctx.shared.borrow_mut().last_error = 6;
                return ok(0);
            }
            let pid = ctx.shared.borrow().pid;
            // FILE_TYPE_CHAR for the standard handles, consoles and NUL
            // (`std1209.c`), FILE_TYPE_PIPE for the pipe file system and
            // socket stand-ins, FILE_TYPE_DISK otherwise.
            let character = matches!(handle as i32, -10 | -11 | -12)
                || crate::win32::crt::is_null_handle(ctx, handle)
                || crate::win32::dlls::registry::console().input_of(pid, handle).is_some()
                || crate::win32::dlls::registry::console().is_screen(pid, handle)
                || crate::win32::console_base::std_handle_index(handle).is_some();
            let pipe = {
                let shared = ctx.shared.borrow();
                shared.nt6.pipe_fs.contains(&handle)
                    || matches!(shared.stand_ins.get(&handle).copied(), Some("socket" | "afd" | "provider changes"))
            };
            ok(if character { 2 } else if pipe { 3 } else { 1 })
        }
        "SetFilePointerEx" => {
            // SetFilePointerEx(file, distance low, distance high, new position*, method)
            let high = ctx.shared.borrow_mut().heap.alloc(4).unwrap_or(0);
            let _ = memory.write_u32(high, args[2]);
            let low = crate::win32::dispatch_with_memory(
                ctx,
                memory,
                "KERNEL32.dll",
                &crate::kernel::pe::ImportName::ByName("SetFilePointer".into()),
                &[args[0], args[1], high, args[4]],
                0,
            )
            .map(|o| o.value)
            .unwrap_or(u32::MAX);
            let high_value = memory.read_u32(high).unwrap_or(0);
            ctx.shared.borrow_mut().heap.free(high);
            // INVALID_SET_FILE_POINTER is a position too when the error
            // is NO_ERROR.
            let done = low != u32::MAX || ctx.shared.borrow().last_error == 0;
            // (The new position's pointer whole: a 64-bit program's may be
            // above 4 GiB, #2094.)
            let new_at = crate::win32::x64::whole_arg(ctx, args, 3);
            if done && new_at != 0 {
                let position = u64::from(low) | u64::from(high_value) << 32;
                let _ = memory.write_bytes_at(new_at, &position.to_le_bytes());
            }
            ok(u32::from(done))
        }
        "HeapCreate" => {
            // HEAP_CREATE_ENABLE_EXECUTE: code may run in what it hands out.
            if args[0] & 0x4_0000 != 0 {
                ctx.shared.borrow_mut().vmem.executable_heap = true;
            }
            ok(0x0050_0001 + (ctx.shared.borrow_mut().alloc_handle() << 4))
        }
        "HeapDestroy" => ok(1),
        // Reservations at 64 KiB granularity, at the address asked for
        // when it is free, in 32- and 64-bit processes alike (#172:
        // 32-bit Firefox's allocator releases a reservation and asks for
        // an aligned address inside it).
        "VirtualAlloc" => match crate::win32::vmem::alloc(ctx, memory, args[0], args[1], args[2], args[3]) {
            Ok(address) => ok(address),
            Err(code) => {
                if std::env::var_os("OTW_TRACE_VMEM").is_some() {
                    eprintln!("[vmem] alloc {:#x} size {:#x} type {:#x} failed: {code}", args[0], args[1], args[2]);
                }
                ctx.shared.borrow_mut().last_error = code;
                ok(0)
            }
        },
        "VirtualFree" => match crate::win32::vmem::free(ctx, memory, args[0], args[1], args[2]) {
            Ok(()) => ok(1),
            Err(code) => {
                if std::env::var_os("OTW_TRACE_VMEM").is_some() {
                    eprintln!("[vmem] free {:#x} size {:#x} type {:#x} failed: {code}", args[0], args[1], args[2]);
                }
                ctx.shared.borrow_mut().last_error = code;
                ok(0)
            }
        },
        "VirtualQuery" => {
            let values = crate::win32::vmem::query(ctx, memory, args[0]);
            if std::env::var_os("OTW_TRACE_VMEM").is_some() {
                eprintln!("[vmem] query {:#x} -> {:x?}", args[0], values);
            }
            // MEMORY_BASIC_INFORMATION in the process's layout.
            let layout = crate::win32::x64::MEMORY_BASIC_INFORMATION;
            let size_of = layout.size(memory.ptr_size() == 8);
            if args[2] < size_of {
                ctx.shared.borrow_mut().last_error = 24; // ERROR_BAD_LENGTH
                return ok(0);
            }
            // (At the whole address: a 64-bit program's may be above
            // 4 GiB, #1919.)
            crate::win32::x64::write_struct_at(memory, &layout, crate::win32::x64::whole_arg(ctx, args, 1), &values);
            ok(size_of)
        }
        "CreateFileMappingA" | "CreateFileMappingW" => {
            // CreateFileMapping(file, attributes, protect, size high, size low, name)
            let file = if args[0] == u32::MAX { 0 } else { args[0] };
            let mut size = if args[4] != 0 || file == 0 {
                args[4]
            } else {
                let shared = ctx.shared.borrow();
                shared.files.get(&file).and_then(|f| f.metadata().ok()).map(|m| m.len() as u32).unwrap_or(0)
            };
            // SEC_IMAGE: an executable's file, mapped as the loader lays it
            // out; the section is as big as its image (the .NET Framework
            // maps its assemblies so). Not a PE: ERROR_BAD_EXE_FORMAT.
            let image = file != 0 && args[2] & SEC_IMAGE != 0;
            // A folder's handle: ERROR_BAD_EXE_FORMAT, with a size or
            // none (`empty1915.c`, #1915).
            let folder = file != 0 && ctx.shared.borrow().files.get(&file).and_then(|f| f.metadata().ok()).is_some_and(|m| m.is_dir());
            if folder {
                ctx.shared.borrow_mut().last_error = 193;
                return ok(0);
            }
            if image {
                match image_of_file(ctx, file, true) {
                    Some(pe) => size = pe.size_of_image,
                    None => {
                        ctx.shared.borrow_mut().last_error = 193;
                        return ok(0);
                    }
                }
            } else if file != 0 {
                if let Err(code) = file_mapping_size(ctx, file, args[2], args[4]) {
                    ctx.shared.borrow_mut().last_error = code;
                    return ok(0);
                }
            }
            let mut shared = ctx.shared.borrow_mut();
            let Some(handle) = shared.alloc_kernel_handle() else { return ok(0) };
            shared.file_mappings.insert(handle, (file, size));
            shared.file_mapping_protect.insert(handle, args[2] & 0xFFFF);
            if image {
                shared.image_mappings.insert(handle);
            }
            drop(shared);
            if file != 0 && !image {
                crate::win32::mapped_file::made(ctx, handle, file);
            }
            // Inheritable as its SECURITY_ATTRIBUTES say (#1400), read at
            // their whole address (#2019).
            let attributes = crate::win32::x64::whole_arg(ctx, args, 1);
            crate::win32::spawn::set_own_inheritable(ctx, handle, crate::win32::sync::inherits(memory, attributes));
            // The handle's rights follow the protection (#1368:
            // `sync::access`; an image's too, `xmap2406.c`, #2406).
            use crate::win32::sync::access;
            if let Some(granted) = access::on_create_mapping(args[2]) {
                access::set_of(ctx, access::Kind::Section, handle, granted);
            }
            // A file's: another process's to duplicate out of this one
            // (#1429; published already with its rights if set above).
            crate::win32::ipc::export(ctx, handle);
            ok(handle)
        }
        "MapViewOfFile" | "MapViewOfFileEx" => {
            // MapViewOfFile(mapping, access, offset high, offset low,
            // bytes[, address])
            let wanted = if name == "MapViewOfFileEx" { w(5) } else { 0 };
            let mapping = ctx.shared.borrow().file_mappings.get(&args[0]).copied();
            let Some((file, size)) = mapping else {
                ctx.shared.borrow_mut().last_error = 6; // ERROR_INVALID_HANDLE
                return ok(0);
            };
            // A view the handle has not the rights for, or the mapping's
            // protection does not allow (#1368: `sync::access`).
            let protect = {
                use crate::win32::sync::access;
                let protect = access::requested_protect(ctx, args[1]);
                if let Err(status) = access::check_view(ctx, args[0], protect) {
                    ctx.shared.borrow_mut().last_error = access::view_error(status);
                    return ok(0);
                }
                protect
            };
            let offset = args[3];
            // The offset and the address on the 64 KiB allocation
            // granularity, else ERROR_MAPPED_ALIGNMENT (`view1409.c`).
            let granularity = crate::win32::vmem::ALLOCATION_GRANULARITY;
            if offset % granularity != 0 || wanted % u64::from(granularity) != 0 {
                ctx.shared.borrow_mut().last_error = ERROR_MAPPED_ALIGNMENT;
                return ok(0);
            }
            let length = if args[4] != 0 { args[4] } else { size.saturating_sub(offset) };
            // A 64-bit program's address above 4 GiB: a copy-on-write view
            // is there (#2525), another refused, never put at its low half
            // (#2028).
            let Ok(wanted) = u32::try_from(wanted) else {
                return match crate::win32::vmem::high_views::map(ctx, memory, args[0], protect, u64::from(offset), length, wanted) {
                    Ok(view) => Some(ApiOutcome::wide(view, count)),
                    Err(code) => {
                        ctx.shared.borrow_mut().last_error = code;
                        ok(0)
                    }
                };
            };
            // Every view, of a file, of the paging file or of an image, in
            // 32- and 64-bit programs alike, is an allocation of its own on
            // 64 KiB, its pages its own (#1409; the .NET runtime refuses an
            // image's view not on a page, #444), whole pages of it mapped.
            let Some(room) = length.max(1).checked_next_multiple_of(0x1000) else {
                ctx.shared.borrow_mut().last_error = 8; // ERROR_NOT_ENOUGH_MEMORY
                return ok(0);
            };
            // What other views of the file wrote there is read (#1369).
            crate::win32::mapped_file::before_view(ctx, memory, args[0], u64::from(offset), length);
            let image = ctx.shared.borrow().image_mappings.contains(&args[0]);
            // A view of the file's pages its other views share (#1401).
            let shared_view = if file != 0 && !image { crate::win32::mapped_file::map_shared(ctx, memory, args[0], u64::from(offset), length, protect, wanted) } else { None };
            let view = match shared_view {
                Some(view) => view,
                // Where VirtualAlloc reserves: at the address asked for
                // (something there: ERROR_INVALID_ADDRESS), else where
                // there is room.
                // (An image with no address asked: at its base where that
                // is free, #2406.)
                None => match crate::win32::image_base::place(ctx, memory, args[0], wanted, room) {
                    Ok(view) => view,
                    Err(code) => {
                        ctx.shared.borrow_mut().last_error = code;
                        return ok(0);
                    }
                },
            };
            if image && map_image_view_in_parts(ctx, memory, file, view, room) {
                // Its pages laid out from the file as they are touched.
            } else if image {
                // The image laid out at the view, relocated there as
                // Windows' memory manager does, its header naming the base.
                let laid_out = image_of_file(ctx, file, false).and_then(|mut pe| {
                    pe.image_base = view;
                    crate::kernel::loader::map_image("view", &pe).ok()
                });
                let Some(laid_out) = laid_out else {
                    memory.unmap(view, room);
                    ctx.shared.borrow_mut().last_error = 193;
                    return ok(0);
                };
                let _ = memory.write_bytes(view, &laid_out[..laid_out.len().min(length as usize)]);
            } else if file == 0 {
                // Memory shared through the paging file: what the views
                // wrote (views of one section are synchronised when one is
                // mapped or unmapped).
                // (Zeroed in place, then what was written: the view's
                // length is the program's, #350.)
                let _ = memory.fill_bytes(view, 0, length as usize);
                sync_section_views(ctx, memory, args[0]);
                let written = ctx.shared.borrow().section_bytes.get(&args[0]).map(|bytes| {
                    let start = (offset as usize).min(bytes.len());
                    let end = start.saturating_add(length as usize).min(bytes.len());
                    bytes[start..end].to_vec()
                });
                if let Some(written) = written {
                    let _ = memory.write_bytes(view, &written);
                }
            } else if shared_view.is_none() && !map_shared_file_view(ctx, memory, file, view, offset, length) && !read_file_view(ctx, memory, args[0], file, view, offset, length) {
                // No memory for its contents: the view fails, not the system.
                memory.unmap(view, room);
                ctx.shared.borrow_mut().last_error = 8; // ERROR_NOT_ENOUGH_MEMORY
                return ok(0);
            }
            ctx.shared.borrow_mut().mapped_views.insert(view, (args[0], offset, length));
            if file != 0 && !image && shared_view.is_none() {
                crate::win32::mapped_file::mapped(ctx, memory, view, args[0], u64::from(offset), length, protect);
            }
            // What VirtualQuery says of it (#1378).
            {
                use crate::win32::vmem::views;
                let kind = match (image, file) {
                    (true, _) => views::Kind::Image(views::image_pages(memory, view, length)),
                    (_, 0) => views::Kind::Committed,
                    _ => views::Kind::File,
                };
                let name = (file != 0).then(|| views::nt_path_of_file(ctx, file)).flatten();
                views::record(ctx, memory, view, length, protect, kind, name);
            }
            ok(view)
        }
        "UnmapViewOfFile" => {
            // Any address in the view unmaps it (`view1409.c`).
            let base = crate::win32::vmem::views::base_of(ctx, args[0]).unwrap_or(args[0]);
            let view = ctx.shared.borrow().mapped_views.get(&base).copied();
            // (The file handle its section was made through.)
            let view_file = ctx.shared.borrow().mapped_files.view_file(base);
            let mut shared_view = false;
            if let Some((mapping, offset, length)) = view {
                save_view(ctx, memory, mapping, base, offset, length);
                // (Its pages' rights back while they are mapped.)
                crate::win32::vmem::views::forget(ctx, memory, base);
                // A file's: what it wrote, to the file (#1369); a view of
                // its cache unmapped there (#1401).
                shared_view = crate::win32::mapped_file::unmapped(ctx, memory, base);
            }
            let removed = ctx.shared.borrow_mut().mapped_views.remove(&base);
            if let Some((_, _, length)) = removed.filter(|_| !shared_view) {
                memory.unmap(base, length.max(1).next_multiple_of(0x1000));
            }
            // A mapping closed before its last view, and the file it was
            // made of: their values, once nothing names them (#1466).
            if let Some((mapping, _, _)) = removed {
                crate::win32::handle_values::closed(ctx, mapping);
            }
            if let Some(file) = view_file {
                crate::win32::handle_values::closed(ctx, file);
            }
            let removed = removed.is_some();
            if !removed {
                // No view there (one unmapped before, past a view's end,
                // memory that is no view): fmap1369.c, view1409.c.
                ctx.shared.borrow_mut().last_error = crate::win32::mapped_file::ERROR_INVALID_ADDRESS;
            }
            ok(u32::from(removed))
        }
        "GetDiskFreeSpaceExW" | "GetDiskFreeSpaceExA" => {
            // A folder on a share (#479).
            if w(0) != 0 {
                let path = if name.ends_with('W') { crate::win32::crt::wide_path(&crate::win32::unicode::read_wstr_at(memory, w(0))) } else { crate::win32::crt::read_path_at(ctx, memory, w(0)) };
                match crate::win32::netfs::disk_space(ctx, &path) {
                    Some(Ok((available, total, free))) => {
                        for (index, value) in [(1, available), (2, total), (3, free)] {
                            if w(index) != 0 {
                                write_u64(memory, w(index), value);
                            }
                        }
                        return ok(1);
                    }
                    Some(Err(code)) => {
                        ctx.shared.borrow_mut().last_error = code;
                        return ok(0);
                    }
                    None => {}
                }
            }
            // The volume's own numbers (#482); a drive whose volume does
            // not say, 8 GB free of 16.
            let letter = crate::win32::crt::root_letter(memory, crate::win32::x64::whole_arg(ctx, args, 0), name.ends_with('W'));
            let (free, total) = crate::win32::crt::drive_space(letter).map_or((8u64 << 30, 16u64 << 30), |(free, total, _)| (free, total));
            for (index, value) in [(1, free), (2, total), (3, free)] {
                if w(index) != 0 {
                    write_u64(memory, w(index), value);
                }
            }
            ok(1)
        }
        // (process, &process mask, &system mask): the processors its
        // threads run on (#468), DWORD_PTRs.
        "GetProcessAffinityMask" => return crate::win32::procs::affinity::call(ctx, memory, name, &[w(0), w(1), w(2)]),
        "GetUserDefaultLCID" | "GetSystemDefaultLCID" => ok(0x0409),
        // (lcid, flags): the identifiers Windows has installed (#2298).
        "IsValidLocale" => ok(u32::from(crate::win32::nt6::locales::is_valid_locale(args[0], args[1]))),
        "IsValidLanguageGroup" => ok(u32::from(language_group_valid(args[0], args[1]))),
        "EnumSystemLocalesA" | "EnumSystemLocalesW" => ok(1),
        // (callback, flags, lParam): the system's one user interface
        // language, English (United States), as GetUserDefaultUILanguage
        // says: its ID in hex ("0409") or, with MUI_LANGUAGE_NAME (8), its
        // name ("en-US"). LibreOffice's installer (its SelectLanguage
        // custom action, #667) keeps the language packs of these.
        "EnumUILanguagesA" | "EnumUILanguagesW" => {
            if args[0] == 0 {
                ctx.shared.borrow_mut().last_error = 87; // ERROR_INVALID_PARAMETER
                return ok(0);
            }
            let text = if args[1] & 0x8 != 0 { "en-US" } else { "0409" };
            let units: Vec<u16> = text.encode_utf16().collect();
            let size = if name.ends_with('W') { units.len() as u32 * 2 + 2 } else { units.len() as u32 + 1 };
            let va = ctx.shared.borrow_mut().heap.alloc(size).unwrap_or(0);
            if name.ends_with('W') {
                crate::win32::unicode::write_wide(memory, va, &units, true);
            } else {
                let _ = memory.write_bytes(va, &[text.as_bytes(), b"\0"].concat());
            }
            // A 64-bit program's lParam whole (#283).
            let lparam = w(2);
            let _ = memory.call_guest_wide(args[0], &[u64::from(va), lparam]);
            ctx.shared.borrow_mut().heap.free(va);
            ok(1)
        }
        "GetLogicalDrives" => ok(crate::win32::crt::drive_letters()), // C: (D:, ...)
        "SetHandleCount" => ok(args[0]),
        // Kept for GetDllDirectory (#1941).
        "SetDllDirectoryW" | "SetDllDirectoryA" => ok(crate::win32::smallapi::set_dll_directory(ctx, memory, w(0), name.ends_with('W'))),
        "InterlockedExchangeAdd" => {
            let add = args[1];
            ok(crate::win32::kernel32::interlocked_update(memory, crate::win32::x64::whole_arg(ctx, args, 0), |value| value.wrapping_add(add)))
        }
        "GetEnvironmentStrings" | "GetEnvironmentStringsA" => {
            let mut bytes: Vec<u8> = Vec::new();
            for entry in crate::win32::env::block(ctx) {
                bytes.extend(crate::win32::unicode::string_to_cp(&entry));
                bytes.push(0);
            }
            bytes.extend_from_slice(&[0, 0]);
            let block = ctx.shared.borrow_mut().heap.alloc(bytes.len() as u32).unwrap_or(0);
            let _ = memory.write_bytes(block, &bytes);
            ok(block)
        }
        "FreeEnvironmentStringsA" => {
            // (A block above 4 GiB is no block of OTW's heap: the one at
            // its low half stays, #2028.)
            if let Ok(block) = u32::try_from(w(0)) {
                ctx.shared.borrow_mut().heap.free(block);
            }
            ok(1)
        }
        // Events: there is one thread, so nothing ever waits on them.
        "CreateEventW" => ok(ctx.shared.borrow_mut().stand_in("event").unwrap_or(0)),
        "SetEvent" | "ResetEvent" | "PulseEvent" => ok(1),
        // No threads or child processes yet: creating one fails.
        "CreateThread" | "CreateProcessW" | "CreateProcessA" => {
            ctx.shared.borrow_mut().last_error = 8; // ERROR_NOT_ENOUGH_MEMORY
            ok(0)
        }
        "GetNumberFormatW" | "GetNumberFormatA" => {
            // GetNumberFormat(locale, flags, value, format, buffer, size): the
            // value as given.
            let wide = name.ends_with('W');
            let value = if wide {
                crate::win32::unicode::wide_to_ansi(&crate::win32::unicode::read_wstr_at(memory, w(2)))
            } else {
                crate::win32::read_cstr_at(memory, w(2))
            };
            let needed = value.len() as u32 + 1;
            if args[5] == 0 {
                return ok(needed);
            }
            if args[5] < needed {
                ctx.shared.borrow_mut().last_error = 122;
                return ok(0);
            }
            if wide {
                crate::win32::unicode::write_wide_at(memory, w(4), &crate::win32::unicode::ansi_to_wide(&value), true);
            } else {
                let _ = crate::win32::write_cstr_at(memory, w(4), &value);
            }
            ok(needed)
        }
        _ => None,
    }
}

/// Copy a view of a paging-file section back into the section.
/// Read `length` bytes of the open file `file` from `offset` into `out`,
/// a part at a time (Firefox maps its 50 MB omni.ja in every process: no
/// copy of it all is made); what is past the end of the file stays as it
/// is. False when a part cannot be written there.
fn read_file_into(ctx: &ApiContext, file: u32, offset: u32, length: u32, out: &mut dyn FnMut(usize, &[u8]) -> bool) -> bool {
    let shared = ctx.shared.borrow();
    let Some(handle) = shared.files.get(&file) else { return true };
    crate::win32::mapped_file::read_from(handle, u64::from(offset), length, out)
}

/// DuplicateHandle of this process's handle to a file's mapping: a handle
/// of its own to the same mapping, as it may be granted less (#1368). None
/// for another handle, and for a mapping in the paging file, whose bytes
/// are kept by handle (`section_bytes`): that stays one handle.
pub fn duplicate_mapping(ctx: &ApiContext, handle: u32) -> Option<u32> {
    let mut shared = ctx.shared.borrow_mut();
    let (file, size) = shared.file_mappings.get(&handle).copied().filter(|&(file, _)| file != 0)?;
    let copy = shared.alloc_kernel_handle()?;
    shared.file_mappings.insert(copy, (file, size));
    if let Some(protect) = shared.file_mapping_protect.get(&handle).copied() {
        shared.file_mapping_protect.insert(copy, protect);
    }
    if shared.image_mappings.contains(&handle) {
        shared.image_mappings.insert(copy);
    }
    drop(shared);
    crate::win32::mapped_file::duplicated(ctx, handle, copy);
    // (Its rights, when less, are set by the caller: published again then.)
    crate::win32::ipc::export(ctx, copy);
    Some(copy)
}

/// This process's file's mapping `handle` as another process gets it
/// (#1400: DuplicateHandle into it, inheritance): the mapping's file (its
/// own handle of it, the program's may be closed), the file's name, the
/// mapping's size and protection. None for a handle that is no file's
/// mapping, and for an executable's (SEC_IMAGE), which stays this
/// process's.
pub fn give_mapping(ctx: &ApiContext, handle: u32) -> Option<crate::win32::kobj::Object> {
    let (file, size, protect, path) = {
        let shared = ctx.shared.borrow();
        let (file, size) = shared.file_mappings.get(&handle).copied().filter(|&(file, _)| file != 0)?;
        if shared.image_mappings.contains(&handle) {
            return None;
        }
        let protect = shared.file_mapping_protect.get(&handle).copied().unwrap_or(4) & 0xFF;
        (file, size, protect, shared.file_paths.get(&file).cloned().unwrap_or_default())
    };
    let clone = match crate::win32::mapped_file::file_of(ctx, handle) {
        Some(section) => section.clone_file(),
        None => ctx.shared.borrow().files.get(&file).and_then(|f| f.try_clone().ok()),
    }?;
    Some(crate::win32::kobj::Object::FileMapping { file: std::sync::Arc::new(clone), path, size, protect })
}

/// [`give_mapping`] for a view of it in another process (#2349,
/// `xview`): an executable's (SEC_IMAGE) too, which is the true half of
/// the answer. The other process has it for as long as the view takes to
/// map ([`take_in_image`]).
pub fn give_for_view(ctx: &ApiContext, handle: u32) -> Option<(crate::win32::kobj::Object, bool)> {
    if !ctx.shared.borrow().image_mappings.contains(&handle) {
        return give_mapping(ctx, handle).map(|mapping| (mapping, false));
    }
    let shared = ctx.shared.borrow();
    let (file, size) = shared.file_mappings.get(&handle).copied().filter(|&(file, _)| file != 0)?;
    let protect = shared.file_mapping_protect.get(&handle).copied().unwrap_or(2) & 0xFF;
    let clone = shared.files.get(&file).and_then(|f| f.try_clone().ok())?;
    let path = shared.file_paths.get(&file).cloned().unwrap_or_default();
    Some((crate::win32::kobj::Object::FileMapping { file: std::sync::Arc::new(clone), path, size, protect }, true))
}

/// [`take_in_mapping`] for an executable's (SEC_IMAGE, [`give_for_view`]):
/// the mapping's file stays open here under the number returned, which
/// the caller lets go once the view is mapped (an image's view is laid
/// out from the file).
pub fn take_in_image(ctx: &ApiContext, handle: u32, file: &std::fs::File, path: &[u8], size: u32, protect: u32) -> Option<u32> {
    let clone = file.try_clone().ok()?;
    let mut shared = ctx.shared.borrow_mut();
    let inner = shared.alloc_kernel_handle()?;
    shared.files.insert(inner, clone.into());
    shared.file_paths.insert(inner, path.to_vec());
    shared.file_mappings.insert(handle, (inner, size));
    shared.file_mapping_protect.insert(handle, protect);
    shared.image_mappings.insert(handle);
    Some(inner)
}

/// The headers of the executable the open file `file` holds (what
/// `image_base` asks: where it was linked for, whether it may be
/// placed elsewhere); None for a file that is none.
pub fn image_headers(ctx: &ApiContext, file: u32) -> Option<crate::kernel::pe::PeImage> {
    image_of_file(ctx, file, true)
}

/// Take in a file's mapping another process gave this one as its handle
/// `handle` (#1400: `give_mapping`): a mapping of this process's own of
/// the same file from now on, the handle keeping the access it was given
/// (`kobj`). Its views read the file as it is when each is mapped.
pub fn take_in_mapping(ctx: &ApiContext, handle: u32, file: &std::fs::File, path: &[u8], size: u32, protect: u32) {
    let Ok(clone) = file.try_clone() else { return };
    // (The mapping keeps a handle of the file of its own, made through a
    // number the program never sees, then let go.)
    let inner = {
        let mut shared = ctx.shared.borrow_mut();
        let Some(inner) = shared.alloc_kernel_handle() else { return };
        shared.files.insert(inner, clone.into());
        shared.file_paths.insert(inner, path.to_vec());
        shared.file_mappings.insert(handle, (inner, size));
        shared.file_mapping_protect.insert(handle, protect);
        inner
    };
    crate::win32::mapped_file::made(ctx, handle, inner);
    let mut shared = ctx.shared.borrow_mut();
    shared.files.remove(&inner);
    shared.file_paths.remove(&inner);
}

/// The mapping `handle` is closed for good (DuplicateHandle's
/// DUPLICATE_CLOSE_SOURCE as it gives it to another process, or the
/// CloseHandle of one another gave this process, #1400, or of its own,
/// #1463): what its views wrote goes to the file, and the handle names no
/// mapping any more. Its views stay (`mapped_views` and `mapped_file`'s
/// views keep what UnmapViewOfFile needs).
pub fn forget_mapping(ctx: &ApiContext, memory: &mut dyn GuestMemory, handle: u32) {
    crate::win32::mapped_file::closed(ctx, memory, handle);
    let file = {
        let mut shared = ctx.shared.borrow_mut();
        let file = shared.file_mappings.get(&handle).map_or(0, |&(file, _)| file);
        crate::win32::kobj::exported::withdraw(shared.pid, handle);
        // (Closed: a later use fails with ERROR_INVALID_HANDLE, even where
        // `kobj` still has the handle another process gave, #1429.)
        shared.sync.closed_mark(handle);
        shared.file_mappings.remove(&handle);
        // (Whether it was an executable's is asked of the open mapping
        // only: its value may go back, #1479.)
        shared.image_mappings.remove(&handle);
        shared.file_mapping_protect.remove(&handle);
        shared.own_inheritable.remove(&handle);
        shared.sync.section_access.remove(&handle);
        file
    };
    // Its value, once its views are gone too, and the file's it was made
    // of, if that was closed before it (#1466).
    crate::win32::handle_values::closed(ctx, handle);
    crate::win32::handle_values::closed(ctx, file);
}

/// MapViewOfFile(Ex)'s error for an offset or an address not on 64 KiB.
pub const ERROR_MAPPED_ALIGNMENT: u32 = 1132;

/// SEC_IMAGE in CreateFileMapping's protection.
pub const SEC_IMAGE: u32 = 0x0100_0000;

/// Files from this size up mapped as an image (SEC_IMAGE) are read in
/// parts: their headers to make the mapping, their pages as a view's are
/// touched (#1973), as a big DLL's (#1952).
const IMAGE_IN_PARTS_FROM: u64 = 1 << 20;

/// A big native executable's image an open file holds, parsed from its
/// headers (and the file, open to be read in parts); None for any other
/// file (read whole: `image_of_file`).
fn image_in_parts(ctx: &ApiContext, file: u32) -> Option<(crate::kernel::pe::PeImage, crate::win32::module::FileInParts)> {
    let open = ctx.shared.borrow().files.get(&file).and_then(|f| crate::win32::module::FileInParts::of(f))?;
    if crate::kernel::pe::ReadAt::len(&open) < IMAGE_IN_PARTS_FROM {
        return None;
    }
    let image = crate::kernel::pe::PeImage::parse_file(&open).ok()?;
    // (A .NET assembly is read whole, as the loader reads it.)
    (crate::kernel::pe::data_directory(&image.bytes, crate::kernel::pe::CLR_DIRECTORY) == Some((0, 0))).then_some((image, open))
}

/// A view of an image mapping laid out at `view` from its file as its
/// pages are touched, shared by nothing else (it is relocated for its own
/// address). False where that cannot be (the whole file is read instead).
fn map_image_view_in_parts(ctx: &ApiContext, memory: &mut dyn GuestMemory, file: u32, view: u32, room: u32) -> bool {
    if !memory.can_share_pages() || view & 0xFFF != 0 {
        return false;
    }
    let Some((image, open)) = image_in_parts(ctx, file) else { return false };
    let Some(source) = crate::kernel::lazy_pages::ImageViewSource::new("view", &image, view, Box::new(open)) else { return false };
    let size = room.min(image.size_of_image.next_multiple_of(0x1000)) as usize;
    crate::kernel::memory::SharedPages::lazy(size, Box::new(source)).is_some_and(|pages| memory.map_shared_pages(view, &std::sync::Arc::new(pages)))
}

/// The executable image an open file holds, if it is one; with
/// `headers_only` a big native one is parsed from its headers alone
/// (what a mapping's size needs).
fn image_of_file(ctx: &ApiContext, file: u32, headers_only: bool) -> Option<crate::kernel::pe::PeImage> {
    if let Some((image, _)) = image_in_parts(ctx, file).filter(|_| headers_only) {
        return Some(image);
    }
    let length = ctx.shared.borrow().files.get(&file).and_then(|f| f.metadata().ok())?.len();
    let mut bytes = vec![0u8; usize::try_from(length).ok()?];
    let read = read_file_into(ctx, file, 0, length as u32, &mut |at, part| {
        bytes[at..at + part.len()].copy_from_slice(part);
        true
    });
    read.then_some(())?;
    crate::kernel::pe::PeImage::parse(bytes).ok()
}

/// A view of `mapping`, a mapping of the open file `file`, read in: through
/// the mapping's own handle of the file (the program's may be closed by
/// now, #1369), else through `file`.
fn read_file_view(ctx: &ApiContext, memory: &mut dyn GuestMemory, mapping: u32, file: u32, view: u32, offset: u32, length: u32) -> bool {
    let mut out = |at: usize, bytes: &[u8]| memory.write_bytes(view + at as u32, bytes).is_some();
    match crate::win32::mapped_file::file_of(ctx, mapping) {
        Some(section) => section.read(u64::from(offset), length, &mut out),
        None => read_file_into(ctx, file, offset, length, &mut out),
    }
}

/// CreateFileMapping's checks of the open file `file` for a mapping of page
/// protection `protect` and `size` bytes (0: the file's), as fmap1369.c
/// measured them: a mapping needs a handle opened to read, a writable
/// one also to write
/// (ERROR_ACCESS_DENIED); an empty file has no mapping of its size
/// (ERROR_FILE_INVALID); a mapping larger than the file makes a writable
/// mapping's file that long at once and fails a read-only or copy-on-write
/// one (ERROR_NOT_ENOUGH_MEMORY).
fn file_mapping_size(ctx: &ApiContext, file: u32, protect: u32, size: u32) -> Result<(), u32> {
    let writable = matches!(protect & 0xFF, 0x04 | 0x40);
    let Some(length) = crate::win32::crt::file_size(ctx, file) else { return Ok(()) };
    if !crate::win32::crt::opened_to_read(ctx, file) || writable && !crate::win32::crt::opened_to_write(ctx, file) {
        return Err(5); // ERROR_ACCESS_DENIED
    }
    if size == 0 && length == 0 {
        return Err(1006); // ERROR_FILE_INVALID
    }
    if u64::from(size) <= length {
        return Ok(());
    }
    if !writable {
        return Err(8); // ERROR_NOT_ENOUGH_MEMORY
    }
    let grown = ctx.shared.borrow().files.get(&file).is_some_and(|f| f.set_len(u64::from(size)).is_ok());
    if grown { Ok(()) } else { Err(112) } // ERROR_DISK_FULL
}

/// A view of an open file whose pages every process mapping the same part
/// of the same file shares (copy-on-write: what a process writes in a
/// view becomes its own pages; `mapped_file` takes a writable view's to
/// the file).
/// False where it cannot be shared.
fn map_shared_file_view(ctx: &ApiContext, memory: &mut dyn GuestMemory, file: u32, view: u32, offset: u32, length: u32) -> bool {
    if !memory.can_share_pages() || view & 0xFFF != 0 || length < 1 << 20 {
        return false;
    }
    let identity = {
        let shared = ctx.shared.borrow();
        let (Some(path), Some(metadata)) = (shared.file_paths.get(&file), shared.files.get(&file).and_then(|f| f.metadata().ok())) else {
            return false;
        };
        format!("view {} {} {:?} {offset:#x}+{length:#x}", String::from_utf8_lossy(path).to_ascii_lowercase(), metadata.len(), metadata.modified().ok())
    };
    let pages = crate::kernel::memory::shared_pages(&identity, || {
        // Its pages read from the file as they are touched (#1953:
        // Firefox maps its two omni.ja archives, 101 MB, and reads the
        // zip entries it needs), through a handle of its own.
        let open = ctx.shared.borrow().files.get(&file).and_then(|f| crate::win32::module::FileInParts::of(f));
        if let Some(open) = open {
            let source = crate::kernel::lazy_pages::FileRangeSource::new(Box::new(open), u64::from(offset), length as usize);
            return crate::kernel::memory::SharedPages::lazy(length as usize, Box::new(source));
        }
        let mut pages = crate::kernel::memory::SharedPages::new(length as usize)?;
        read_file_into(ctx, file, offset, length, &mut |at, bytes| {
            pages.write(at, bytes);
            true
        });
        Some(pages)
    });
    pages.is_some_and(|pages| memory.map_shared_pages(view, &pages))
}

fn save_view(ctx: &ApiContext, memory: &mut dyn GuestMemory, mapping: u32, view: u32, offset: u32, length: u32) {
    let anonymous = ctx.shared.borrow().file_mappings.get(&mapping).is_some_and(|(file, _)| *file == 0);
    if !anonymous {
        return;
    }
    // A piece of the view at a time, and the section only as long as what
    // was written: it grew to the mapping's size, any u32, whatever the
    // program wrote (#350). Past its end it reads as zeros.
    const PIECE: u32 = 64 << 10;
    for start in (0..length).step_by(PIECE as usize) {
        let n = (length - start).min(PIECE);
        let Some(bytes) = memory.read_bytes(view.wrapping_add(start), n as usize) else { break };
        let at = offset as usize + start as usize;
        let mut shared = ctx.shared.borrow_mut();
        let section = shared.section_bytes.entry(mapping).or_default();
        // Past the section's end, only up to the last byte written.
        let written = bytes.iter().rposition(|&b| b != 0).map_or(0, |i| i + 1);
        let end = (at + written).max(section.len().min(at + bytes.len()));
        if end <= at {
            continue;
        }
        let bytes = &bytes[..end - at];
        if section.len() < end {
            if crate::kernel::sized::reserve(section, end - section.len()).is_none() {
                break;
            }
            section.resize(end, 0);
        }
        section[at..end].copy_from_slice(bytes);
    }
}

/// Bring a paging-file section up to date with its mapped views.
fn sync_section_views(ctx: &ApiContext, memory: &mut dyn GuestMemory, mapping: u32) {
    let views: Vec<(u32, u32, u32)> = ctx
        .shared
        .borrow()
        .mapped_views
        .iter()
        .filter(|(_, (m, _, _))| *m == mapping)
        .map(|(view, (_, offset, length))| (*view, *offset, *length))
        .collect();
    for (view, offset, length) in views {
        save_view(ctx, memory, mapping, view, offset, length);
    }
}

#[cfg(all(test, feature = "std"))]
mod tests {
    use super::*;
    use crate::kernel::memory::SharedPages;

    #[test]
    fn the_western_language_group_is_installed_and_the_others_supported() {
        // Qt 5 (VLC's interface) asks which scripts it can show.
        assert!(language_group_valid(1, 1), "Western Europe and US, installed");
        assert!(!language_group_valid(7, 1), "Japanese is not installed");
        assert!(language_group_valid(7, 2), "but supported");
        assert!(!language_group_valid(18, 2) && !language_group_valid(0, 2), "no such group");
        assert!(!language_group_valid(1, 3), "flags other than one of the two");
    }

    /// Memory whose program's callbacks note the language they are given.
    #[derive(Default)]
    struct Languages {
        memory: std::collections::BTreeMap<u32, u8>,
        given: Vec<(String, u64)>,
    }
    impl GuestMemory for Languages {
        fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
            Some((0..len as u32).map(|i| self.memory.get(&(va + i)).copied().unwrap_or(0)).collect())
        }
        fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
            for (i, &b) in bytes.iter().enumerate() {
                self.memory.insert(va + i as u32, b);
            }
            Some(())
        }
        fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
            self.write_bytes(va, &value.to_le_bytes())
        }
        fn call_guest_wide(&mut self, _func: u32, args: &[u64]) -> Option<u64> {
            let mut text = Vec::new();
            let mut at = args[0] as u32;
            loop {
                let unit = self.read_bytes(at, 1)?[0];
                if unit == 0 {
                    break;
                }
                text.push(unit);
                at += 1;
            }
            self.given.push((String::from_utf8_lossy(&text).into_owned(), args[1]));
            Some(1)
        }
    }

    /// #667: LibreOffice's installer asks for the system's user interface
    /// languages (its SelectLanguage action keeps their language packs):
    /// English (United States), the one GetUserDefaultUILanguage names, by
    /// its ID or, with MUI_LANGUAGE_NAME, its name.
    #[test]
    fn the_user_interface_language_is_enumerated() {
        let ctx = ApiContext::default();
        let mut memory = Languages::default();
        assert_eq!(arg_count("EnumUILanguagesA"), Some(3));
        assert_eq!(dispatch(&ctx, &mut memory, "EnumUILanguagesA", &[0x1000, 0, 0x77]).unwrap().value, 1);
        assert_eq!(dispatch(&ctx, &mut memory, "EnumUILanguagesA", &[0x1000, 0x8, 0x78]).unwrap().value, 1);
        assert_eq!(memory.given, [("0409".to_string(), 0x77), ("en-US".to_string(), 0x78)]);
        assert_eq!(dispatch(&ctx, &mut memory, "GetUserDefaultUILanguage", &[]).unwrap().value, 0x0409);
        assert_eq!(dispatch(&ctx, &mut memory, "EnumUILanguagesW", &[0, 0, 0]).unwrap().value, 0, "no callback");
    }

    /// A 64-bit process's memory: bytes written, pages shared with it, and
    /// whether it can share pages at all (or write anything).
    #[derive(Default)]
    struct Process {
        bytes: std::collections::BTreeMap<u32, u8>,
        shared: Vec<(u32, std::sync::Arc<SharedPages>)>,
        sharing: bool,
        full: bool,
    }
    impl GuestMemory for Process {
        fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
            if let Some((at, pages)) = self.shared.iter().find(|(at, pages)| va >= *at && ((va - at) as usize) < pages.len()) {
                return Some(pages.read((va - at) as usize, len));
            }
            Some((0..len as u32).map(|i| self.bytes.get(&(va + i)).copied().unwrap_or(0)).collect())
        }
        fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
            if self.full {
                return None;
            }
            for (i, &b) in bytes.iter().enumerate() {
                self.bytes.insert(va + i as u32, b);
            }
            Some(())
        }
        fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
            self.write_bytes(va, &value.to_le_bytes())
        }
        fn ptr_size(&self) -> u32 {
            8
        }
        fn map_region(&mut self, preferred: u32, _size: u32) -> Option<u32> {
            Some(preferred)
        }
        fn can_share_pages(&self) -> bool {
            self.sharing
        }
        fn map_shared_pages(&mut self, va: u32, pages: &std::sync::Arc<SharedPages>) -> bool {
            self.shared.push((va, pages.clone()));
            true
        }
    }

    /// A 64-bit process with `path` open as handle 0x500.
    fn opened(path: &std::path::Path) -> ApiContext {
        let ctx = ApiContext::default();
        let mut shared = ctx.shared.borrow_mut();
        shared.x64 = true;
        shared.files.insert(0x500, std::fs::File::open(path).unwrap().into());
        shared.file_paths.insert(0x500, format!("C:\\{}", path.file_name().unwrap().to_string_lossy()).into_bytes());
        drop(shared);
        ctx
    }

    /// MapViewOfFile of all of handle 0x500, read-only.
    fn view(ctx: &ApiContext, memory: &mut Process) -> u32 {
        let mapping = dispatch(ctx, memory, "CreateFileMappingW", &[0x500, 0, 2, 0, 0, 0]).unwrap().value;
        dispatch(ctx, memory, "MapViewOfFile", &[mapping, 4, 0, 0, 0]).unwrap().value
    }

    fn archive(name: &str) -> (std::path::PathBuf, Vec<u8>) {
        let path = crate::win32::crt::TestDir::new(&format!("xp-{name}")).kept().join("omni.ja");
        let contents: Vec<u8> = (0..(3 << 20) + 123).map(|i: u32| (i * 31 % 251) as u8).collect();
        std::fs::write(&path, &contents).unwrap();
        (path, contents)
    }

    /// #482: GetDiskFreeSpaceEx says what the volume behind the drive has
    /// free, not a fixed 8 GB: an installer checks that its files fit.
    #[test]
    fn free_disk_space_is_the_volumes() {
        let drive = crate::win32::crt::TestDir::drive("xp-disk-space");
        let (free, total, cluster) = crate::platform::load::disk_space(&drive.to_string_lossy()).unwrap();
        let ctx = ApiContext::default();
        let mut memory = Process::default();
        let root: Vec<u8> = "C:\\\0".encode_utf16().flat_map(u16::to_le_bytes).collect();
        memory.write_bytes(0x1000, &root).unwrap();
        assert_eq!(dispatch(&ctx, &mut memory, "GetDiskFreeSpaceExW", &[0x1000, 0x2000, 0x2008, 0x2010]).unwrap().value, 1);
        let value = |memory: &mut Process, at: u32| memory.read_u64(at).unwrap();
        let (caller_free, size, all_free) = (value(&mut memory, 0x2000), value(&mut memory, 0x2008), value(&mut memory, 0x2010));
        assert_eq!(size, total);
        // The host's other programs write meanwhile: near, not equal.
        assert!(caller_free.abs_diff(free) < 1 << 30 && all_free == caller_free, "{caller_free} of {size}, {free} free");
        assert_ne!((caller_free, size), (8 << 30, 16 << 30));
        // GetDiskFreeSpace: in the volume's clusters, of 512-byte sectors.
        assert_eq!(crate::win32::kernel32::dispatch(&ctx, &mut memory, "GetDiskFreeSpaceW", &[0x1000, 0x2100, 0x2104, 0x2108, 0x210C]).unwrap().value, 1);
        let sectors = memory.read_u32(0x2100).unwrap();
        assert_eq!((sectors, memory.read_u32(0x2104).unwrap()), (cluster / 512, 512));
        assert_eq!(memory.read_u32(0x210C).unwrap() as u64, (total / cluster as u64).min(u32::MAX as u64));
        assert_eq!(crate::win32::crt::root_letter(&mut memory, 0x1000, true), b'C');
        memory.write_bytes(0x1100, b"d:\\\0").unwrap();
        assert_eq!(crate::win32::crt::root_letter(&mut memory, 0x1100, false), b'D');
        assert_eq!(crate::win32::crt::root_letter(&mut memory, 0, false), b'C');
    }

    #[test]
    fn processes_mapping_the_same_file_share_its_pages() {
        // Every Firefox process maps its 50 MB omni.ja: one copy of it in
        // memory, not one each (#77).
        let (path, contents) = archive("shared-view");
        let (first, second) = (opened(&path), opened(&path));
        let mut first_memory = Process { sharing: true, ..Default::default() };
        let mut second_memory = Process { sharing: true, ..Default::default() };
        let at = view(&first, &mut first_memory);
        assert_ne!(at, 0);
        assert_ne!(view(&second, &mut second_memory), 0);
        assert!(std::sync::Arc::ptr_eq(&first_memory.shared[0].1, &second_memory.shared[0].1), "the same pages");
        // Read from the file as its pages are touched (#1953): nothing yet,
        // then the run of the page read.
        let pages = first_memory.shared[0].1.clone();
        assert!(pages.is_lazy());
        assert_eq!(pages.filled_count(), 0, "nothing of the file read when mapped");
        assert_eq!(first_memory.read_bytes(at + 0x10, 4).unwrap(), contents[0x10..0x14]);
        assert_eq!(pages.filled_count(), crate::kernel::memory::FILL_RUN.min(pages.len() / 0x1000));
        assert_eq!(first_memory.read_bytes(at, contents.len()).unwrap(), contents);
        assert!(first_memory.bytes.is_empty(), "nothing copied into the process");
    }

    #[test]
    fn a_sec_image_view_lays_the_file_out_as_an_image() {
        // The .NET Framework's loader maps mscorlib.dll and every assembly
        // with CreateFileMapping(SEC_IMAGE) and reads it as an image: its
        // sections at their RVAs, not at their file offsets (#57).
        let dir = crate::win32::crt::TestDir::new("xp-sec-image").kept();
        let path = dir.join("lib.dll");
        let file = crate::kernel::clrimage::testing::csc(1, true, false);
        std::fs::write(&path, &file).unwrap();
        let ctx = opened(&path);
        let mut memory = Process::default();
        // PAGE_READONLY | SEC_IMAGE: as big as the image.
        let mapping = dispatch(&ctx, &mut memory, "CreateFileMappingW", &[0x500, 0, SEC_IMAGE | 2, 0, 0, 0]).unwrap().value;
        assert_ne!(mapping, 0);
        assert_eq!(ctx.shared.borrow().file_mappings[&mapping].1, 0x6000, "SizeOfImage");
        let at = dispatch(&ctx, &mut memory, "MapViewOfFile", &[mapping, 4, 0, 0, 0]).unwrap().value;
        assert_ne!(at, 0);
        assert_eq!(memory.read_bytes(at, 2).unwrap(), b"MZ");
        // .text, at file offset 0x200, is at RVA 0x2000.
        assert_eq!(memory.read_bytes(at + 0x2000, 0x180).unwrap(), file[0x200..0x380]);
        assert_eq!(memory.read_bytes(at + 0x2100, 2).unwrap(), [0xFF, 0x25], "the stub");
        assert_eq!(memory.read_bytes(at + 0x1000, 4).unwrap(), [0; 4], "between the headers and .text");
        // Moved from its base: the header names where it is.
        let image_base = memory.read_bytes(at + 0x98 + 28, 4).unwrap();
        assert_eq!(u32::from_le_bytes(image_base.try_into().unwrap()), at);
        // In a 32-bit process too, in address space of its own: the
        // 32-bit .NET runtime refuses an image off a page boundary, as a
        // block of the heap was (#444).
        let ctx32 = opened(&path);
        ctx32.shared.borrow_mut().x64 = false;
        let mapping = dispatch(&ctx32, &mut memory, "CreateFileMappingW", &[0x500, 0, SEC_IMAGE | 2, 0, 0, 0]).unwrap().value;
        let at = dispatch(&ctx32, &mut memory, "MapViewOfFile", &[mapping, 4, 0, 0, 0]).unwrap().value;
        assert_eq!(at, crate::kernel::memory::POOL_BASE, "a region of its own, not the heap's");
        assert_eq!(memory.read_bytes(at + 0x2100, 2).unwrap(), [0xFF, 0x25]);
        assert_eq!(dispatch(&ctx32, &mut memory, "UnmapViewOfFile", &[at]).unwrap().value, 1);
        // A file that is no executable: ERROR_BAD_EXE_FORMAT.
        let text = dir.join("notes.txt");
        std::fs::write(&text, b"not an image").unwrap();
        let ctx = opened(&text);
        assert_eq!(dispatch(&ctx, &mut memory, "CreateFileMappingW", &[0x500, 0, SEC_IMAGE | 2, 0, 0, 0]).unwrap().value, 0);
        assert_eq!(ctx.shared.borrow().last_error, 193);
        // Without SEC_IMAGE, the file as it is.
        let ctx = opened(&path);
        let flat = view(&ctx, &mut memory);
        assert_eq!(memory.read_bytes(flat + 0x200, 0x180).unwrap(), file[0x200..0x380]);
    }

    #[test]
    fn a_big_images_view_is_laid_out_as_its_pages_are_touched() {
        // Firefox maps its 172 MB xul.dll with CreateFileMapping(SEC_IMAGE)
        // to prefetch it: the file was read whole twice and laid out into
        // the view (#1973). A big native image's view is filled from its
        // file as it is touched, the bytes the whole layout has.
        let dir = crate::win32::crt::TestDir::new("xp-sec-image-parts").kept();
        let path = dir.join("big.dll");
        let mut file = crate::kernel::pe::testing::pe(true, true, &[("KERNEL32.dll", &["Sleep"])], &["one"]);
        file.resize(IMAGE_IN_PARTS_FROM as usize + 4096, 0x5A);
        std::fs::write(&path, &file).unwrap();
        let laid_out = |sharing: bool| {
            let ctx = opened(&path);
            let mut memory = Process { sharing, ..Default::default() };
            let mapping = dispatch(&ctx, &mut memory, "CreateFileMappingW", &[0x500, 0, SEC_IMAGE | 2, 0, 0, 0]).unwrap().value;
            let size = ctx.shared.borrow().file_mappings[&mapping].1;
            let at = dispatch(&ctx, &mut memory, "MapViewOfFile", &[mapping, 4, 0, 0, 0]).unwrap().value;
            assert_ne!(at, 0);
            // (Its headers' run is read for VirtualQuery's answers.)
            let lazy = memory.shared.first().map(|(_, pages)| (pages.is_lazy(), (1..pages.len() / 0x1000).all(|i| pages.run_of(i).start == 0 || pages.filled(i).is_none())));
            (size, lazy, memory.read_bytes(at, size as usize).unwrap(), at)
        };
        let (size, lazy, bytes, at) = laid_out(true);
        let image = crate::kernel::pe::PeImage::parse(file.clone()).unwrap();
        assert_eq!(size, image.size_of_image, "SizeOfImage, from the headers alone");
        assert_eq!(lazy, Some((true, true)), "nothing past its headers laid out when mapped");
        let (_, eager, whole, eager_at) = laid_out(false);
        assert_eq!((eager, eager_at), (None, at), "without shared pages: laid out at once, at the same place");
        assert_eq!(bytes, whole, "the same image");
        assert_eq!(bytes[..2], *b"MZ");
    }

    #[test]
    fn a_paging_file_section_keeps_what_was_written_not_its_size() {
        // #350: a section grew to CreateFileMapping's size (any u32) when
        // a view was saved, and a view was made as zeros of its length.
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().file_mappings.insert(7, (0, 0xFFFF_0000));
        let mut memory = Process::default();
        let _ = memory.write_bytes(0x10_0000 + 100, &[5]);
        save_view(&ctx, &mut memory, 7, 0x10_0000, 0, 4 << 20);
        assert_eq!(ctx.shared.borrow().section_bytes[&7].len(), 101);
        assert_eq!(ctx.shared.borrow().section_bytes[&7][100], 5);
        // A later write further on grows it to there, keeping the first.
        let _ = memory.write_bytes(0x10_0000 + 200_000, &[6]);
        save_view(&ctx, &mut memory, 7, 0x10_0000, 0, 4 << 20);
        let section = ctx.shared.borrow().section_bytes[&7].clone();
        assert_eq!((section.len(), section[100], section[200_000]), (200_001, 5, 6));
    }

    #[test]
    fn a_view_of_a_file_is_read_in_parts_and_fails_without_memory() {
        let (path, contents) = archive("read-view");
        let ctx = opened(&path);
        let mut memory = Process::default();
        let at = view(&ctx, &mut memory);
        assert_eq!(memory.read_bytes(at, contents.len()).unwrap(), contents, "a process that cannot share gets the bytes");
        // No memory for the bytes: the view fails (ERROR_NOT_ENOUGH_MEMORY),
        // the system goes on.
        let mut full = Process { full: true, ..Default::default() };
        assert_eq!(view(&ctx, &mut full), 0);
        assert_eq!(ctx.shared.borrow().last_error, 8);
    }
}

#[cfg(all(test, feature = "std"))]
#[path = "xp_high_tests.rs"]
mod high_tests;

#[cfg(test)]
mod feature_tests {
    use super::processor_feature;

    #[test]
    fn sse2_is_present_and_fast_fail_is_not() {
        assert!(processor_feature(10), "SSE2: Firefox's installer requires it");
        assert!(processor_feature(38), "SSE4.2: Paint.NET requires it");
        assert!(processor_feature(6) && processor_feature(2) && processor_feature(8));
        assert!(!processor_feature(23), "PF_FASTFAIL_AVAILABLE");
        assert!(!processor_feature(39), "PF_AVX_INSTRUCTIONS_AVAILABLE: the emulated processor has none");
        assert!(!processor_feature(1), "PF_FLOATING_POINT_EMULATED");
    }
}
