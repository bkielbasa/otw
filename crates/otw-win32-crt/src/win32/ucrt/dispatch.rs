//! The UCRT's calls.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

/// What `_set_abort_behavior` set, and its flag for a fault report: what
/// a process starts with.
const ABORT_BEHAVIOR: &str = "abort behavior";
const CALL_REPORTFAULT: u32 = 2;

/// Perform a C library call. One whose read or write of a file a
/// byte-range lock refused (`_read`, `_write`, `fread`, `fflush`,
/// `fclose`, `fgets`...) leaves errno EACCES and _doserrno
/// ERROR_LOCK_VIOLATION, as Windows' (#1179, lock1179.c).
pub fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &[u64]) -> Option<ApiOutcome> {
    call_locking(ctx, memory, name, a, true)
}

/// [`call`] without the stream's lock (`stream_lock`): what the `_nolock`
/// functions are.
pub(super) fn call_nolock(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &[u64]) -> Option<ApiOutcome> {
    call_locking(ctx, memory, name, a, false)
}

fn call_locking(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &[u64], locks: bool) -> Option<ApiOutcome> {
    state(ctx, |s| s.io_failed = None);
    let outcome = call_unchecked(ctx, memory, name, a, locks);
    if let Some(error) = state(ctx, |s| s.io_failed.take()) {
        set_dos_error(ctx, memory, error);
    }
    // (An invalid parameter and no handler: the program ends, #2424.)
    invalid::ended(ctx, name, outcome)
}

/// A write to stream `file` when it is a standard stream with no handle
/// leaves errno EBADF, as Windows' printf, puts, fputs and fprintf do
/// (`std1209.c`'s "the C runtime", #1224).
fn lost_errno(ctx: &ApiContext, memory: &mut dyn GuestMemory, file: u64) {
    if stream(ctx, file).is_some_and(|s| std_lost(ctx, s.fd)) {
        set_errno(ctx, memory, EBADF);
    }
}

fn call_unchecked(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &[u64], locks: bool) -> Option<ApiOutcome> {
    let name = alias(name.strip_prefix("_o_").unwrap_or(name));
    let count = arg_count(name)?;
    // What the program's own `fgetc` took from the stream's buffer is put
    // down first, and the stream is shown to it again afterwards (#3030).
    getc_window::take_back(ctx, memory);
    getc_window::asked(ctx, name, a);
    // The arguments the UCRT refuses before it works (#2424; MSVCRT
    // answers them itself, quietly).
    if !invalid::is_msvcrt(ctx, memory) {
        if let Some(refusal) = invalid_rules::refusal(ctx, memory, name, a) {
            return Some(ApiOutcome::wide(invalid_rules::refuse(ctx, memory, &refusal, a), count));
        }
    }
    let console = console_read::source(ctx, memory, name, a);
    if !locks && console.is_none() {
        return answered(ctx, memory, name, a, count);
    }
    // The stream's lock, held while the call runs. (Off the CPU waiting
    // for it, the call is made again: what this one answers is not read.)
    let held = if locks { stream_lock::begin(ctx, memory, name, a) } else { Some(None) };
    let Some(held) = held else { return Some(ApiOutcome::wide(0, count)) };
    if let Some(source) = console {
        return console_read::whole(ctx, memory, name, source, held, |memory| answered(ctx, memory, name, a, count));
    }
    let outcome = answered(ctx, memory, name, a, count);
    stream_lock::end(ctx, memory, held);
    outcome
}

/// What the function `name` of `count` arguments answers.
fn answered(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &[u64], count: usize) -> Option<ApiOutcome> {
    if let Some(outcome) = crate::win32::dlls::registry::ucrt_conio_call(ctx, memory, name, a) {
        return Some(outcome);
    }
    let arg = |i: usize| a.get(i).copied().unwrap_or(0);
    let p = |i: usize| arg(i) as u32;
    let ok = |value: u64| Some(ApiOutcome::wide(value, count));
    let signed = |value: i64| Some(ApiOutcome::wide(value as u64, count));
    let size = memory.ptr_size();
    if let Some(result) = math(memory, name) {
        return ok(result.unwrap_or(0));
    }
    // The invalid-parameter handler and the calls that reach it (#2003,
    // #2424).
    if let Some(outcome) = invalid::call(ctx, memory, name, a) {
        return Some(outcome);
    }
    match name {
        // ── Start-up and exit ──
        // _O_TEXT or _O_BINARY for the files opened after (#942).
        "_set_fmode" => {
            if p(0) != textmode::O_TEXT && p(0) != textmode::O_BINARY {
                invalid::parameter(ctx, memory, EINVAL);
                return ok(EINVAL as u64);
            }
            let at = static_block(ctx, memory, "fmode", 4);
            let _ = memory.write_u32(at, p(0));
            ok(0)
        }
        // (flags, mask): the flags before (nana2588.cpp's `abort2`). Kept
        // turned over against what a process starts with, 0 as first read.
        "_set_abort_behavior" => {
            let before = cxx_classes::exchange(ctx, memory, ABORT_BEHAVIOR, None) as u32 ^ CALL_REPORTFAULT;
            let flags = before & !p(1) | p(0) & p(1);
            cxx_classes::exchange(ctx, memory, ABORT_BEHAVIOR, Some(u64::from(flags ^ CALL_REPORTFAULT)));
            ok(before.into())
        }
        "_set_app_type" | "__setusermatherr" | "_register_thread_local_exe_atexit_callback"
        | "_tzset" | "srand" | "_c_exit" | "_resetstkoflw" => {
            if name == "srand" {
                state(ctx, |s| s.seed = p(0));
            }
            if name == "_tzset" {
                set_zone_variables(ctx, memory);
            }
            ok(0)
        }
        // The runtime's list, made (#2329: `_wenviron` is NULL before).
        "_initialize_narrow_environment" | "_initialize_wide_environment" => {
            environment(ctx, memory, name.contains("wide"));
            ok(0)
        }
        // _configure_narrow_argv(mode): 2 expands the wildcards (#2329).
        "_configure_narrow_argv" | "_configure_wide_argv" => {
            expand_arguments(ctx, p(0) == 2);
            ok(0)
        }
        "_callnewh" | "_seh_filter_dll" => ok(0),
        // LC_CTYPE's and LC_COLLATE's code page (#2390).
        "___lc_codepage_func" => ok(crtdata::page(crt_ctype(ctx, memory)).into()),
        "___lc_collate_cp_func" => {
            let thread = memory.current_thread();
            ok(state(ctx, |s| crtdata::collation_page(s.locales.of(thread))).into())
        }
        // The mode and the handler before (#2327).
        "_set_new_mode" => ok(cxx_classes::new_mode(ctx, memory, Some(arg(0)))),
        "_set_new_handler" => ok(cxx_classes::set_new_handler(ctx, memory, arg(0))),
        // The UCRT's filter round `main` (`__scrt_common_main_seh`): a
        // signal handler for the exception, else EXCEPTION_CONTINUE_SEARCH
        // (the top-level filter is the dispatcher's to call; #332).
        // `_seh_filter_dll` filters only C++ exceptions, which raise no
        // signal: it always searches on.
        "_seh_filter_exe" => ok(runtime::exception_filter(ctx, memory, p(0), arg(1)).unwrap_or(0) as u32 as u64),
        "___mb_cur_max_func" => ok(u64::from(crt_ctype(ctx, memory).max_bytes())),
        "__p___argc" => {
            let (_, argc) = argv(ctx, memory, false);
            let block = static_block(ctx, memory, "argc_slot", 4);
            let _ = memory.write_u32(block, argc);
            ok(block as u64)
        }
        "__p___argv" | "__p___wargv" => {
            let (table, _) = argv(ctx, memory, name == "__p___wargv");
            let slot = static_block(ctx, memory, name, size);
            let _ = memory.write_ptr(slot, table as u64);
            ok(slot as u64)
        }
        "_get_initial_narrow_environment" | "_get_initial_wide_environment" => {
            ok(environment(ctx, memory, name.contains("wide")) as u64)
        }
        "__p__environ" | "__p__wenviron" => {
            // (`_wenviron` is NULL until the program's first wide call
            // makes the wide list, #2329.)
            let table = if name == "__p__wenviron" { environ::made(ctx, true).unwrap_or(0) } else { environment(ctx, memory, false) };
            let slot = static_block(ctx, memory, name, size);
            let _ = memory.write_ptr(slot, table as u64);
            ok(slot as u64)
        }
        // The whole command line (MinGW's WinMain start-up reads it to
        // find what follows the program's name).
        "__p__acmdln" | "__p__wcmdln" => {
            let wide = name == "__p__wcmdln";
            let line = command_line(ctx, memory);
            let text = runtime::static_text(ctx, memory, &line, wide);
            ok(runtime::static_slot(ctx, memory, if wide { "wcmdln" } else { "acmdln" }, text as u64) as u64)
        }
        // The program's full path, as _pgmptr and _wpgmptr hold it (Git
        // for Windows' git.exe, a UCRT program, reads it to find itself,
        // #1865).
        "__p__pgmptr" | "__p__wpgmptr" => {
            let wide = name == "__p__wpgmptr";
            let path = crate::win32::crt::path_wide(&ctx.shared.borrow().program_path.clone());
            let text = runtime::static_text(ctx, memory, &path, wide);
            ok(runtime::static_slot(ctx, memory, if wide { "wpgmptr" } else { "pgmptr" }, text as u64) as u64)
        }
        "__p__commode" => ok(static_block(ctx, memory, "commode", 4) as u64),
        // The default file mode (0: text), which MinGW's start-up sets.
        "__p__fmode" => ok(static_block(ctx, memory, "fmode", 4) as u64),
        "_get_wide_winmain_command_line" | "_get_narrow_winmain_command_line" => {
            // The command line after the program's name.
            let line = command_line(ctx, memory);
            let mut i = 0;
            let mut quoted = false;
            while i < line.len() && (quoted || (line[i] != b' ' as u16 && line[i] != b'\t' as u16)) {
                if line[i] == b'"' as u16 {
                    quoted = !quoted;
                }
                i += 1;
            }
            while i < line.len() && (line[i] == b' ' as u16 || line[i] == b'\t' as u16) {
                i += 1;
            }
            let rest = &line[i..];
            ok(if name.contains("wide") {
                static_wstr(ctx, memory, rest)
            } else {
                static_cstr(ctx, memory, &unicode::wide_to_cp(unicode::ACP, rest))
            } as u64)
        }
        "_initterm" | "_initterm_e" => {
            // (The table whole: an image's above 4 GiB, #2028.)
            let (mut at, end) = (arg(0), arg(1));
            while at < end {
                let function = memory.read_ptr_at(at).unwrap_or(0);
                if function != 0 {
                    let result = guest(memory, function, &[]) as u32;
                    if name == "_initterm_e" && result != 0 {
                        return ok(result as u64);
                    }
                }
                at += u64::from(size);
            }
            ok(0)
        }
        "_initialize_onexit_table" => {
            let _ = memory.write_bytes_at(arg(0), &vec![0u8; size as usize * 3]);
            ok(0)
        }
        "_register_onexit_function" => {
            register_in_table(ctx, memory, arg(0), arg(1));
            ok(0)
        }
        "_execute_onexit_table" => {
            execute_table(memory, arg(0));
            ok(0)
        }
        "_crt_atexit" => {
            state(ctx, |s| s.atexit.push((arg(0), Runtime::Ucrt)));
            ok(0)
        }
        "_cexit" => {
            run_atexit(ctx, memory, Runtime::Ucrt);
            flush_streams(ctx, memory);
            ok(0)
        }
        "exit" | "_exit" => {
            if name == "exit" && !run_atexit(ctx, memory, Runtime::Ucrt) {
                return ok(0);
            }
            // (The streams' buffers too, for _exit as well: on Windows
            // the run-time's DLL writes them as the process ends, #999.)
            Some(crate::win32::dll_notices::exit_process(ctx, memory, p(0), count))
        }
        "abort" | "terminate" | "_purecall" | "_wassert" => {
            if name == "abort" {
                // SIGABRT's handler first, as raise(SIGABRT) (#332); the
                // process ends all the same.
                runtime::abort_signal(ctx, memory);
                if memory.resume_pending() || memory.stopping() {
                    return ok(0);
                }
            }
            if name == "terminate" {
                // `set_terminate`'s handler, which should not return
                // (#2551).
                let handler = cxx_classes::exchange(ctx, memory, "cxx terminate", None);
                if handler != 0 {
                    guest(memory, handler, &[]);
                    if memory.resume_pending() || memory.stopping() {
                        return ok(0);
                    }
                }
            }
            if name == "_purecall" {
                // `_set_purecall_handler`'s first (#2257).
                let handler = cxx_classes::exchange(ctx, memory, sysmore::PURECALL, None);
                if handler != 0 {
                    guest(memory, handler, &[]);
                }
            }
            if name == "_wassert" {
                let message = String::from_utf16_lossy(&wstr(memory, arg(0)));
                let file = String::from_utf16_lossy(&wstr(memory, arg(1)));
                eprintln!("[ucrt] assertion failed: {message} ({file}:{})", p(2));
            } else {
                eprintln!("[ucrt] {name}()");
            }
            // (MSVCRT's ends in `_exit(3)`: the DLLs are told, as the
            // UCRT's fail-fast tells none, #2620.)
            let msvcrt = invalid::is_msvcrt(ctx, memory);
            if name == "abort" && msvcrt {
                msvcrt_done(ctx);
                return Some(crate::win32::dll_notices::exit_process(ctx, memory, 3, count));
            }
            // (The UCRT's ends as `__fastfail` does, MSVCRT's with 3:
            // eh2551.cpp's `noexcept6`; and the UCRT's too with fault
            // reports off, nana2588.cpp's `abort0` to `abort6`.)
            let aborts = matches!(name, "abort" | "terminate") && !msvcrt;
            let reports = aborts && cxx_classes::exchange(ctx, memory, ABORT_BEHAVIOR, None) as u32 & CALL_REPORTFAULT == 0;
            let code = if reports { crate::kernel::eh::STATUS_STACK_BUFFER_OVERRUN } else { 3 };
            Some(ApiOutcome { value: code, wide: None, arg_count: count, exit_code: Some(code) })
        }
        "_errno" => ok(errno_block(ctx, memory) as u64),
        "__doserrno" => ok(errno_block(ctx, memory) as u64 + 4),
        "_set_errno" | "_set_doserrno" => {
            let block = errno_block(ctx, memory) + if name == "_set_errno" { 0 } else { 4 };
            let _ = memory.write_u32(block, p(0));
            ok(0)
        }
        // ── Heap ──
        // (A small block of a 64-bit program: one its own code can free
        // and give out again, `crt_pool`, #3028.)
        "malloc" | "_malloc_base" => ok(small_or_grow(ctx, memory, arg(0)) as u64),
        "calloc" | "_calloc_base" => {
            let bytes = arg(0).saturating_mul(arg(1));
            let block = small_or_grow(ctx, memory, bytes);
            if block != 0 {
                let _ = memory.fill_bytes(block, 0, bytes as usize);
            }
            ok(block as u64)
        }
        // (The heap's blocks are all below 4 GiB: one above is none of
        // them, though its low half may be one, which it must not free or
        // move, #2028.)
        "free" | "_free_base" => {
            if let Some(block) = heap_block(arg(0)).filter(|&block| block != 0) {
                crate::win32::crt_pool::free(ctx, memory, block);
            }
            ok(0)
        }
        "realloc" | "_recalloc" => {
            let Some(old) = heap_block(arg(0)) else { return ok(0) };
            let bytes = if name == "realloc" { arg(1) } else { arg(1).saturating_mul(arg(2)) };
            if old == 0 {
                let block = small_or_grow(ctx, memory, bytes);
                if name == "_recalloc" && block != 0 {
                    let _ = memory.fill_bytes(block, 0, bytes as usize);
                }
                return ok(block as u64);
            }
            if bytes == 0 && name == "realloc" {
                crate::win32::crt_pool::free(ctx, memory, old);
                return ok(0);
            }
            // (One of the pool's blocks is a block like any other from
            // here on.)
            crate::win32::crt_pool::settle(ctx, memory, old);
            let old_size = ctx.shared.borrow().heap.size_of(old).unwrap_or(0) as u64;
            // (In place while it fits in what the block takes, #656.)
            if u32::try_from(bytes).is_ok_and(|bytes| ctx.shared.borrow().heap.resize_in_place(old, bytes)) {
                if name == "_recalloc" && bytes > old_size {
                    let _ = memory.fill_bytes(old + old_size as u32, 0, (bytes - old_size) as usize);
                }
                return ok(old as u64);
            }
            let block = small_or_grow(ctx, memory, bytes);
            if block == 0 {
                return ok(0);
            }
            let contents = memory.read_bytes(old, old_size.min(bytes) as usize).unwrap_or_default();
            let _ = memory.write_bytes(block, &contents);
            if name == "_recalloc" && bytes > old_size {
                let _ = memory.fill_bytes(block + old_size as u32, 0, (bytes - old_size) as usize);
            }
            release(ctx, old);
            ok(block as u64)
        }
        "_aligned_malloc" | "_aligned_offset_malloc" | "_aligned_realloc" => {
            let (bytes, alignment, offset, old) = match name {
                "_aligned_malloc" => (arg(0), arg(1), 0, 0),
                "_aligned_offset_malloc" => (arg(0), arg(1), arg(2), 0),
                _ => match heap_block(arg(0)) {
                    Some(old) => (arg(1), arg(2), 0, old),
                    None => return ok(0),
                },
            };
            // (The heap keeps which block each came from: a 64-bit
            // program's `_aligned_malloc` and `_aligned_free` are answered
            // without the process's lock, `lockless::heap_call`, #213.)
            let heap = ctx.shared.borrow().heap.same();
            let (Ok(bytes), Ok(alignment), Ok(offset)) = (u32::try_from(bytes), u32::try_from(alignment), u32::try_from(offset)) else {
                return ok(0);
            };
            let Some(aligned) = heap.aligned_alloc(bytes, alignment, offset) else {
                return ok(0);
            };
            if old != 0 {
                let old_size = heap.aligned_block(old).map_or(0, |(_, left)| left);
                let contents = memory.read_bytes(old, old_size.min(bytes) as usize).unwrap_or_default();
                let _ = memory.write_bytes(aligned, &contents);
                heap.aligned_free(old);
            }
            ok(aligned as u64)
        }
        "_aligned_free" => {
            if let Some(block) = heap_block(arg(0)) {
                ctx.shared.borrow().heap.aligned_free(block);
            }
            ok(0)
        }
        "_strdup" | "_wcsdup" => {
            if arg(0) == 0 {
                return ok(0);
            }
            let wide = name == "_wcsdup";
            let text = units_at(memory, arg(0), wide);
            let block = alloc(ctx, (text.len() as u64 + 1) * if wide { 2 } else { 1 });
            write_units(memory, block, &text, wide, true);
            ok(block as u64)
        }
        // ── Strings ──
        "strlen" | "wcslen" => ok(units_at(memory, arg(0), name == "wcslen").len() as u64),
        "strnlen" | "wcsnlen" | "__strncnt" => {
            let wide = name == "wcsnlen";
            // Read page by page: a large limit must not run past the end of
            // the string's mapping (a string at the top of the stack).
            let limit = arg(1).min(1 << 30) as usize;
            let unit = if wide { 2 } else { 1 };
            let mut length = 0usize;
            while length < limit {
                let va = arg(0) + (length * unit) as u64;
                let chunk = ((0x1000 - (va & 0xFFF)) as usize / unit).clamp(1, limit - length);
                let units = read_units(memory, va, chunk, wide);
                if units.len() < chunk {
                    break;
                }
                if let Some(end) = units.iter().position(|&u| u == 0) {
                    length += end;
                    break;
                }
                length += chunk;
            }
            ok(length as u64)
        }
        // strcoll and wcscoll compare as strcmp does in the "C" locale
        // (Lua's table.sort with Notepad Next's language list), and
        // _stricoll and _wcsicoll as _stricmp (#700): the C runtime's
        // locale stays "C" here, whose collation is code units, not
        // CompareString's order.
        "strcmp" | "wcscmp" | "_stricmp" | "_wcsicmp" | "_wcsicmp_l" | "strcoll" | "wcscoll" | "_stricoll" | "_wcsicoll"
        | "_strcoll_l" | "_wcscoll_l" | "_stricoll_l" | "_wcsicoll_l" => {
            let wide = name.starts_with('w') || name.starts_with("_w");
            let (x, y) = (units_at(memory, arg(0), wide), units_at(memory, arg(1), wide));
            signed(compare_units(&x, &y, name.contains("icmp") || name.contains("icoll")) as i64)
        }
        "strncmp" | "wcsncmp" | "_strnicmp" | "_wcsnicmp" => {
            let wide = name.starts_with('w') || name.starts_with("_w");
            let (x, y) = (counted_units(memory, arg(0), arg(2), wide), counted_units(memory, arg(1), arg(2), wide));
            signed(compare_units(&x, &y, name.contains("icmp")) as i64)
        }
        // The memory functions (vcruntime's; MinGW's UCRT programs import
        // them through api-ms-win-crt-private).
        // (Every address whole: a 64-bit program's heap may be above
        // 4 GiB, #2007.)
        "memcpy" | "memmove" => {
            let length = arg(2).min(1 << 30) as usize;
            if let Some(bytes) = memory.read_bytes_at(arg(1), length) {
                let _ = memory.write_bytes_at(arg(0), &bytes);
            }
            ok(arg(0))
        }
        // (source, destination, count): each pair of bytes swapped (VLC's
        // ES demuxer reads byte-swapped DTS and AC-3 with it); an odd
        // last byte is left out.
        "_swab" => {
            let length = (arg(2) as i32).clamp(0, 1 << 30) as usize & !1;
            if let Some(mut bytes) = memory.read_bytes_at(arg(0), length) {
                for pair in bytes.chunks_exact_mut(2) {
                    pair.swap(0, 1);
                }
                let _ = memory.write_bytes_at(arg(1), &bytes);
            }
            ok(0)
        }
        "memset" => {
            let _ = memory.fill_bytes_at(arg(0), arg(1) as u8, arg(2).min(usize::MAX as u64) as usize);
            ok(arg(0))
        }
        "memcmp" => {
            let length = arg(2).min(1 << 30) as usize;
            let a = memory.read_bytes_at(arg(0), length).unwrap_or_default();
            let b = memory.read_bytes_at(arg(1), length).unwrap_or_default();
            let order = a.iter().zip(&b).find(|(x, y)| x != y).map_or(0i64, |(x, y)| i64::from(*x) - i64::from(*y));
            signed(order)
        }
        "memchr" => {
            let length = arg(2).min(1 << 30) as usize;
            let bytes = memory.read_bytes_at(arg(0), length).unwrap_or_default();
            ok(bytes.iter().position(|&b| b == arg(1) as u8).map_or(0, |i| arg(0) + i as u64))
        }
        // The terminator counts as part of the string: looking for 0 finds it.
        "strchr" | "strrchr" | "wcschr" | "wcsrchr" => {
            let wide = name.starts_with('w');
            let unit = if wide { arg(1) as u16 } else { u16::from(arg(1) as u8) };
            let found = if unit == 0 {
                Some(scan_units(memory, arg(0), wide, usize::MAX, |_| false).0)
            } else if name == "strrchr" || name == "wcsrchr" {
                units_at(memory, arg(0), wide).iter().rposition(|&u| u == unit)
            } else {
                // The text only as far as the unit (#2196).
                match scan_units(memory, arg(0), wide, usize::MAX, |u| u == unit) {
                    (at, Some(_)) => Some(at),
                    _ => None,
                }
            };
            ok(found.map_or(0, |i| arg(0) + (i as u64) * if wide { 2 } else { 1 }))
        }
        "strstr" | "wcsstr" => {
            let wide = name == "wcsstr";
            let (hay, needle) = (units_at(memory, arg(0), wide), units_at(memory, arg(1), wide));
            let found = if needle.is_empty() { Some(0) } else { hay.windows(needle.len()).position(|w| w == needle.as_slice()) };
            ok(found.map_or(0, |i| arg(0) + (i as u64) * if wide { 2 } else { 1 }))
        }
        "strcpy" | "wcscpy" => {
            let wide = name == "wcscpy";
            let text = units_at(memory, arg(1), wide);
            write_units(memory, arg(0), &text, wide, true);
            ok(arg(0))
        }
        "strncpy" | "wcsncpy" => {
            let wide = name == "wcsncpy";
            // The text, then zeros up to the count, written in place: a
            // count the program got wrong makes no buffer that big (#348).
            let text = counted_units(memory, arg(1), arg(2), wide);
            write_units(memory, arg(0), &text, wide, false);
            let unit = if wide { 2 } else { 1 };
            let rest = arg(2).saturating_sub(text.len() as u64).saturating_mul(unit);
            let _ = memory.fill_bytes_at(arg(0).wrapping_add(text.len() as u64 * unit), 0, rest.min(usize::MAX as u64) as usize);
            ok(arg(0))
        }
        // (The wide forms: Git for Windows' git.exe launcher builds its
        // command line with them, #1865.)
        "strcat" | "wcscat" => {
            let wide = name == "wcscat";
            let mut text = units_at(memory, arg(0), wide);
            text.extend(units_at(memory, arg(1), wide));
            write_units(memory, arg(0), &text, wide, true);
            ok(arg(0))
        }
        "strncat" | "wcsncat" => {
            let wide = name == "wcsncat";
            let mut text = units_at(memory, arg(0), wide);
            text.extend(counted_units(memory, arg(1), arg(2), wide));
            write_units(memory, arg(0), &text, wide, true);
            ok(arg(0))
        }
        "strcpy_s" | "wcscpy_s" => {
            let wide = name == "wcscpy_s";
            let text = units_at(memory, arg(2), wide);
            let answer = secure_copy(memory, arg(0), arg(1), &text, wide, false);
            ok(invalid::copied(ctx, memory, answer))
        }
        "strncpy_s" | "wcsncpy_s" => {
            let wide = name == "wcsncpy_s";
            let text = counted_units(memory, arg(2), arg(3), wide);
            let answer = secure_copy(memory, arg(0), arg(1), &text, wide, truncating(arg(3)));
            ok(invalid::copied(ctx, memory, answer))
        }
        "strcat_s" | "wcscat_s" => {
            let wide = name == "wcscat_s";
            let mut text = units_at(memory, arg(0), wide);
            text.extend(units_at(memory, arg(2), wide));
            let answer = secure_copy(memory, arg(0), arg(1), &text, wide, false);
            ok(invalid::copied(ctx, memory, answer))
        }
        "memcpy_s" | "wmemcpy_s" => {
            let unit = if name == "wmemcpy_s" { 2 } else { 1 };
            let (capacity, length) = (arg(1) * unit, arg(3) * unit);
            if length == 0 {
                return ok(0);
            }
            if arg(0) == 0 {
                return ok(invalid::refused(ctx, memory, EINVAL));
            }
            if length > capacity || arg(2) == 0 {
                let _ = memory.fill_bytes_at(arg(0), 0, capacity.min(usize::MAX as u64) as usize);
                return ok(invalid::refused(ctx, memory, if arg(2) == 0 { EINVAL } else { ERANGE }));
            }
            let bytes = memory.read_bytes_at(arg(2), length as usize).unwrap_or_default();
            let _ = memory.write_bytes_at(arg(0), &bytes);
            ok(0)
        }
        "strcspn" | "strspn" | "strpbrk" | "wcspbrk" | "wcscspn" | "wcsspn" => {
            let wide = name.starts_with("wcs");
            let set = units_at(memory, arg(1), wide);
            // The text only as far as the answer (#2196).
            let accept = matches!(name, "strspn" | "wcsspn");
            let (position, found) = scan_units(memory, arg(0), wide, usize::MAX, |u| set.contains(&u) != accept);
            match name {
                "strcspn" | "strspn" | "wcscspn" | "wcsspn" => ok(position as u64),
                _ => ok(if found.is_some() { arg(0) + position as u64 * if wide { 2 } else { 1 } } else { 0 }),
            }
        }
        "wcstok_s" => {
            // wcstok_s(string, delimiters, &context)
            // (The string and the context whole, #2028: the token's end
            // was written at its low half.)
            let start = if arg(0) != 0 { arg(0) } else { memory.read_ptr_at(arg(2)).unwrap_or(0) };
            if start == 0 {
                return ok(0);
            }
            let set = wstr(memory, arg(1));
            let text = wstr(memory, start);
            let Some(first) = text.iter().position(|u| !set.contains(u)) else {
                let _ = memory.write_ptr_at(arg(2), start + text.len() as u64 * 2);
                return ok(0);
            };
            let end = text[first..].iter().position(|u| set.contains(u)).map(|e| e + first);
            let token = start + first as u64 * 2;
            match end {
                Some(e) => {
                    let _ = memory.write_bytes_at(start + e as u64 * 2, &[0, 0]);
                    let _ = memory.write_ptr_at(arg(2), start + (e as u64 + 1) * 2);
                }
                None => {
                    let _ = memory.write_ptr_at(arg(2), start + text.len() as u64 * 2);
                }
            }
            ok(token)
        }
        "strerror" => ok(static_cstr(ctx, memory, error_text(p(0)).as_bytes()) as u64), // guard: values (an error number)
        "_wcserror_s" => {
            // (buffer, size, errnum)
            let text: Vec<u16> = ascii(error_text(p(2)));
            ok(secure_copy(memory, arg(0), arg(1), &text, true, true).min(1) as u64 * 0)
        }
        "strncat_s" | "wcsncat_s" => {
            // (dest, size, source, count): count may be _TRUNCATE.
            let wide = name == "wcsncat_s";
            let mut text = units_at(memory, arg(0), wide);
            text.extend(counted_units(memory, arg(2), arg(3), wide));
            let answer = secure_copy(memory, arg(0), arg(1), &text, wide, truncating(arg(3)));
            ok(invalid::copied(ctx, memory, answer))
        }
        "strtok_s" => {
            // strtok_s(string, delimiters, &context)
            let start = if arg(0) != 0 { arg(0) } else { memory.read_ptr_at(arg(2)).unwrap_or(0) };
            if start == 0 {
                return ok(0);
            }
            let set = cstr(memory, arg(1));
            let text = cstr(memory, start);
            let Some(first) = text.iter().position(|u| !set.contains(u)) else {
                let _ = memory.write_ptr_at(arg(2), start + text.len() as u64);
                return ok(0);
            };
            let end = text[first..].iter().position(|u| set.contains(u)).map(|e| e + first);
            match end {
                Some(e) => {
                    let _ = memory.write_bytes_at(start + e as u64, &[0]);
                    let _ = memory.write_ptr_at(arg(2), start + e as u64 + 1);
                }
                None => {
                    let _ = memory.write_ptr_at(arg(2), start + text.len() as u64);
                }
            }
            ok(start + first as u64)
        }
        "strerror_s" => {
            let text: Vec<u16> = ascii(error_text(p(2)));
            ok(secure_copy(memory, arg(0), arg(1), &text, false, true).min(1) as u64 * 0)
        }
        "wcstombs" | "_wcstombs_l" => {
            // (destination or NULL, source, most bytes[, locale]): in the
            // locale's LC_CTYPE (the current one's: #782; one given:
            // #796). A character it cannot say among those it gets to:
            // -1 and EILSEQ, with what `narrowed` wrote until then.
            let ctype = if name == "wcstombs" { crt_ctype(ctx, memory) } else { ctype_of(ctx, memory, arg(3)) };
            let most = if arg(0) == 0 { usize::MAX } else { arg(2) as usize };
            let made = ctype.narrowed(&wstr(memory, arg(1)), most);
            if arg(0) != 0 {
                let mut bytes = made.bytes.clone();
                if made.terminated {
                    bytes.push(0);
                }
                let _ = memory.write_bytes_at(arg(0), &bytes);
            }
            if made.failed {
                set_errno(ctx, memory, EILSEQ);
                return signed(-1);
            }
            ok(made.bytes.len() as u64)
        }
        "mbsrtowcs" => {
            // mbsrtowcs(dest, &source, count, state)
            // In the C locale (#785); what is no character: -1, EILSEQ.
            let source = memory.read_ptr_at(arg(1)).unwrap_or(0);
            let Ok(text) = crt_ctype(ctx, memory).widen(&cstr(memory, source)) else {
                set_errno(ctx, memory, EILSEQ);
                return signed(-1);
            };
            if arg(0) == 0 {
                return ok(text.len() as u64);
            }
            let n = text.len().min(arg(2) as usize);
            let complete = n == text.len() && n < arg(2) as usize;
            write_units(memory, arg(0), &text[..n], true, complete);
            let _ = memory.write_ptr_at(arg(1), if complete { 0 } else { source + n as u64 });
            ok(n as u64)
        }
        // ── Characters ──
        "tolower" | "toupper" => signed(i64::from(chartypes::changed_case(ctx, memory, p(0), name == "tolower") as i32)),
        "towlower" | "_towlower_l" => ok(lower_unit(p(0) as u16) as u64),
        "towupper" | "_towupper_l" => ok(upper_unit(p(0) as u16) as u64),
        "isalnum" | "isalpha" | "iscntrl" | "isdigit" | "isgraph" | "islower" | "isprint" | "ispunct" | "isspace" | "isupper"
        | "isxdigit" => ok(u64::from(chartypes::narrow(ctx, memory, name, p(0)).unwrap_or(0))),
        "iswupper" => ok(u64::from(char::from_u32(p(0) & 0xFFFF).is_some_and(char::is_uppercase))),
        "iswlower" => ok(u64::from(char::from_u32(p(0) & 0xFFFF).is_some_and(char::is_lowercase))),
        "iswascii" => ok(u64::from(p(0) & 0xFFFF < 0x80)),
        "iswdigit" => ok(u64::from((b'0' as u32..=b'9' as u32).contains(&(p(0) & 0xFFFF)))),
        "iswspace" => ok(u64::from(char::from_u32(p(0) & 0xFFFF).is_some_and(char::is_whitespace))),
        "iswalpha" => ok(u64::from(char::from_u32(p(0) & 0xFFFF).is_some_and(char::is_alphabetic))),
        // iswalnum: iswalpha or iswdigit (Audacity's Qt/wx text code, #2003).
        "iswalnum" => {
            let c = p(0) & 0xFFFF;
            ok(u64::from((u32::from(b'0')..=u32::from(b'9')).contains(&c) || char::from_u32(c).is_some_and(char::is_alphabetic)))
        }
        // (Both runtimes' follows setlocale, #2256, #2593.)
        "__pctype_func" => ok(crtdata::types(ctx, memory)),
        // ── Numbers ──
        "strtol" | "strtoul" | "strtoll" | "strtoull" | "_strtoui64" | "wcstol" | "wcstoul" | "wcstoll" | "wcstoull"
        | "_wcstoui64" | "atoi" | "atol" | "_atoi64" | "_wtoi" => {
            let wide = name.starts_with('w') || name.starts_with("_w");
            let text = units_at(memory, arg(0), wide);
            let base = if name.contains("ato") || name == "_wtoi" { 10 } else { p(2) };
            let (value, negative, used, overflow) = parse_integer(&text, base);
            // (`*endptr` where the program has it: above 4 GiB it was
            // written at its low half, #2247.)
            if !name.contains("ato") && name != "_wtoi" && arg(1) != 0 {
                let _ = memory.write_ptr_at(arg(1), if used == 0 { arg(0) } else { arg(0) + used as u64 * if wide { 2 } else { 1 } });
            }
            let bits = match name {
                "strtoll" | "strtoull" | "_strtoui64" | "wcstoll" | "wcstoull" | "_wcstoui64" | "_atoi64" => 64,
                _ => 32,
            };
            let unsigned = name.contains("toul") || name.contains("toui");
            let result: u64 = if unsigned {
                let max = if bits == 64 { u64::MAX } else { u32::MAX as u64 };
                if overflow || value > max {
                    set_errno(ctx, memory, ERANGE);
                    max
                } else if negative {
                    value.wrapping_neg() & max
                } else {
                    value
                }
            } else {
                let (min, max) = if bits == 64 { (i64::MIN as i128, i64::MAX as i128) } else { (i32::MIN as i128, i32::MAX as i128) };
                let v = if negative { -(value as i128) } else { value as i128 };
                let clamped = if overflow { if negative { min } else { max } } else { v.clamp(min, max) };
                if clamped != v || overflow {
                    set_errno(ctx, memory, ERANGE);
                }
                clamped as i64 as u64
            };
            ok(if bits == 32 && !unsigned { result as i32 as i64 as u64 } else { result })
        }
        // In the decimal point of the locale (#2924); the `_l` forms
        // (#1884) of the locale given, the current one for NULL.
        "strtod" | "strtof" | "wcstod" | "wcstof" | "atof" | "_strtod_l" | "_strtof_l" | "_wcstod_l" | "_wcstof_l" => {
            let point = if name.ends_with("_l") { numtext::point_of(ctx, memory, arg(2)) } else { numtext::point(ctx, memory) };
            let kind = numtext::Read {
                wide: name.contains("wcs"),
                float: name.trim_end_matches("_l").ends_with('f') && name != "atof",
                atof: name == "atof",
            };
            numtext::read(ctx, memory, kind, arg(0), arg(1), point);
            ok(0)
        }
        "_i64toa" | "_ui64toa" => {
            let negative = name == "_i64toa" && (arg(0) as i64) < 0 && p(2) == 10;
            let magnitude = if negative { (arg(0) as i64).unsigned_abs() } else { arg(0) };
            write_units(memory, arg(1), &to_radix(magnitude, p(2), negative), false, true);
            ok(arg(1))
        }
        "abs" => signed((p(0) as i32).unsigned_abs() as i64),
        "llabs" => signed((arg(0) as i64).unsigned_abs() as i64),
        "div" => {
            let (n, d) = (p(0) as i32, p(1) as i32);
            if d == 0 {
                return ok(0);
            }
            ok(((n / d) as u32 as u64) | (((n % d) as u32 as u64) << 32))
        }
        "lldiv" | "imaxdiv" => {
            // A 16-byte structure: returned through the hidden first argument.
            let (n, d) = (arg(1) as i64, arg(2) as i64);
            if d != 0 {
                let _ = memory.write_u64_at(arg(0), (n / d) as u64);
                let _ = memory.write_u64_at(arg(0) + 8, (n % d) as u64);
            }
            ok(arg(0))
        }
        "_rotl" => ok((p(0).rotate_left(p(1) & 31)) as u64),
        "rand" => {
            let next = state(ctx, |s| {
                s.seed = s.seed.wrapping_mul(214013).wrapping_add(2531011);
                (s.seed >> 16) & 0x7FFF
            });
            ok(next as u64)
        }
        "rand_s" => {
            let mut value = [0u8; 4];
            let seed = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().subsec_nanos();
            let mixed = seed.wrapping_mul(0x9E37_79B9) ^ state(ctx, |s| {
                s.seed = s.seed.wrapping_mul(1_103_515_245).wrapping_add(12345);
                s.seed
            });
            value.copy_from_slice(&mixed.to_le_bytes());
            let _ = memory.write_bytes_at(arg(0), &value);
            ok(0)
        }
        "qsort" => {
            // qsort(base, count, width, compare). A 64-bit program runs it
            // as machine code (`native_x64`), which comes here only for the
            // arguments the C runtime refuses; a 32-bit one here. The
            // comparison function is shown the elements in place.
            let (base, count, width, compare) = (arg(0), arg(1), arg(2), arg(3));
            if (base == 0 && count != 0) || width == 0 || compare == 0 {
                // (_VALIDATE_RETURN_VOID: errno EINVAL.)
                invalid::parameter(ctx, memory, EINVAL);
                return ok(0);
            }
            qsort_steps(base, count, width, |step| match step {
                QsortStep::Compare(a, b) => guest(memory, compare, &[a, b]) as u32 as i32,
                QsortStep::Swap(a, b) => {
                    swap_bytes(memory, a, b, width);
                    0
                }
            });
            ok(0)
        }
        "bsearch" => {
            // bsearch(key, base, count, width, compare). A 64-bit program
            // runs it as machine code (`native_x64`), which comes here only
            // for the arguments the C runtime refuses; a 32-bit one here.
            let (key, base, count, width, compare) = (arg(0), arg(1), arg(2), arg(3), arg(4));
            if width == 0 || compare == 0 || (base == 0 && count != 0) {
                // (_VALIDATE_RETURN: errno EINVAL, no element.)
                invalid::parameter(ctx, memory, EINVAL);
                return ok(0);
            }
            let found = bsearch_probes(base, count, width, |element| guest(memory, compare, &[key, element]) as u32 as i32);
            ok(found.unwrap_or(0))
        }
        "nan" | "nanf" => {
            if name == "nan" {
                memory.set_xmm0(f64::NAN.to_bits());
            } else {
                memory.set_xmm0(f32::NAN.to_bits() as u64);
            }
            ok(0)
        }
        "ldexp" | "scalbn" => {
            let exp = p(usize::from(!memory.is_arm64())) as i32;
            let v = super::frexp::ldexp(f64_arg(memory, 0), exp);
            memory.set_xmm0(v.to_bits());
            ok(0)
        }
        "scalbnf" => {
            let exp = p(usize::from(!memory.is_arm64())) as i32;
            let v = f32_arg(memory, 0) * 2f32.powi(exp);
            memory.set_xmm0(v.to_bits() as u64);
            ok(0)
        }
        "frexp" => {
            // (The exponent's, and modf's whole part's, place whole: #2247.)
            let out = arg(usize::from(!memory.is_arm64()));
            let (mantissa, exponent) = super::frexp::frexp(f64_arg(memory, 0));
            let _ = memory.write_u32_at(out, exponent as u32);
            memory.set_xmm0(mantissa.to_bits());
            ok(0)
        }
        "modf" => {
            let out = arg(usize::from(!memory.is_arm64()));
            let v = f64_arg(memory, 0);
            let whole = v.trunc();
            let _ = memory.write_u64_at(out, whole.to_bits());
            memory.set_xmm0(if v.is_infinite() { 0.0f64.copysign(v) } else { v - whole }.to_bits());
            ok(0)
        }
        "modff" => {
            let out = arg(usize::from(!memory.is_arm64()));
            let v = f32_arg(memory, 0);
            let whole = v.trunc();
            let _ = memory.write_u32_at(out, whole.to_bits());
            memory.set_xmm0((v - whole).to_bits() as u64);
            ok(0)
        }
        "_dtest" | "_ldtest" => {
            let v = f64::from_bits(memory.read_u64_at(arg(0)).unwrap_or(0));
            signed(classify(v) as i64)
        }
        "_fdtest" => {
            let v = f32::from_bits(memory.read_u32_at(arg(0)).unwrap_or(0));
            signed(classify(v as f64) as i64)
        }
        // ── Locale: "C" until the program sets another (`locale`, #782) ──
        "setlocale" | "_wsetlocale" => {
            if p(0) > 5 {
                invalid::parameter(ctx, memory, EINVAL);
                return ok(0);
            }
            let wide = name == "_wsetlocale";
            let asked = (arg(1) != 0).then(|| if wide { String::from_utf16_lossy(&wstr(memory, arg(1))) } else { String::from_utf8_lossy(&cstr(memory, arg(1))).into_owned() });
            let thread = memory.current_thread();
            let named = state(ctx, |s| s.locales.of_mut(thread).set(p(0), asked.as_deref()));
            // (The variables MSVCRT exports that follow it, #2256.)
            crtdata::locale_variables(ctx, memory);
            match named {
                Some(text) if wide => ok(static_wstr(ctx, memory, &ascii(&text)) as u64),
                Some(text) => ok(static_cstr(ctx, memory, text.as_bytes()) as u64),
                None => ok(0),
            }
        }
        // A locale of the program's own (#796): the `_l` functions
        // convert in it, whatever setlocale's is then. NULL for a
        // category or a name setlocale would not take, and for no name.
        "_create_locale" | "_wcreate_locale" | "_get_current_locale" => {
            let of = |made: locale::Locales| (made.ctype(), made.numeric(), made.time().to_string());
            let made = match name {
                "_get_current_locale" => Some((crt_ctype(ctx, memory), crt_numeric(ctx, memory), crt_time(ctx, memory))),
                _ if arg(1) == 0 => None,
                "_wcreate_locale" => locale::made(p(0), &String::from_utf16_lossy(&wstr(memory, arg(1)))).map(of),
                _ => locale::made(p(0), &String::from_utf8_lossy(&cstr(memory, arg(1)))).map(of),
            };
            let Some((ctype, numeric, time)) = made else { return ok(0) };
            ok(localedata::make(ctx, memory, ctype, numeric, time, name == "_get_current_locale").into())
        }
        "_free_locale" => {
            localedata::free(ctx, memory, arg(0));
            ok(0)
        }
        "___mb_cur_max_l_func" => ok(u64::from(ctype_of(ctx, memory, arg(0)).max_bytes())),
        "___lc_locale_name_func" => ok(static_block(ctx, memory, "lc_names", size * 6) as u64),
        "localeconv" => {
            // The numbers of the locale setlocale chose (#2924): one block
            // per set of numbers, made the first time it is asked for.
            let numeric = crt_numeric(ctx, memory);
            let separator = numeric.thousands_bytes(crt_ctype(ctx, memory));
            let key = format!("lconv:{}:{}:{}:{separator:?}", numeric.decimal, numeric.thousands, numeric.grouping);
            if let Some(va) = state(ctx, |s| s.statics.get(&key).copied()) {
                return ok(va as u64);
            }
            // lconv: 10 char* (decimal point, thousands separator,
            // grouping, then the monetary ones), 8 chars, 4 more chars,
            // 6 wchar_t* (the wide decimal point and separator first).
            let block = alloc(ctx, size as u64 * 18 + 16);
            let _ = memory.write_bytes(block, &vec![0u8; size as usize * 18 + 16]);
            let empty = static_cstr(ctx, memory, b"");
            let decimal = static_cstr(ctx, memory, &[numeric.decimal]);
            let thousands = if separator.is_empty() { empty } else { static_cstr(ctx, memory, &separator) };
            let grouping = if numeric.grouping == 0 { empty } else { static_cstr(ctx, memory, &[numeric.grouping]) };
            let pointers = [decimal, thousands, grouping];
            for index in 0..10 {
                let value = pointers.get(index as usize).copied().unwrap_or(empty);
                let _ = memory.write_ptr(block + index * size, value as u64);
            }
            let _ = memory.write_bytes(block + 10 * size, &[127u8; 8]);
            let wide_at = block + 10 * size + 8 + (size - 8 % size) % size;
            let wempty = static_wstr(ctx, memory, &[]);
            let wdecimal = static_wstr(ctx, memory, &[u16::from(numeric.decimal)]);
            let wthousands = if numeric.thousands == 0 { wempty } else { static_wstr(ctx, memory, &[numeric.thousands]) };
            for index in 0..6 {
                let value = match index {
                    0 => wdecimal,
                    1 => wthousands,
                    _ => wempty,
                };
                let _ = memory.write_ptr(wide_at + index * size, value as u64);
            }
            state(ctx, |s| s.statics.insert(key, block));
            ok(block as u64)
        }
        "_Getdays" | "_Getmonths" => {
            let time = crt_time(ctx, memory);
            let langid = locale::langid_of(&time);
            let text = if name == "_Getdays" { time_names(langid) } else { month_names(langid) };
            let units: Vec<u16> = text.encode_utf16().collect();
            let ctype = locale::create(0, &time).unwrap_or_default();
            let bytes = ctype.narrowed(&units, usize::MAX).bytes;
            let block = alloc(ctx, bytes.len() as u64 + 1);
            put_c(memory, block, &bytes);
            ok(block as u64)
        }
        "_W_Getdays" | "_W_Getmonths" => {
            let time = crt_time(ctx, memory);
            let langid = locale::langid_of(&time);
            let text = if name == "_W_Getdays" { time_names(langid) } else { month_names(langid) };
            let units: Vec<u16> = text.encode_utf16().collect();
            let block = alloc(ctx, units.len() as u64 * 2 + 2);
            put_w(memory, block, &units);
            ok(block as u64)
        }
        "_Gettnames" => ok(u64::from(locinfo::msvcrt_gettnames(ctx, memory))),
        "_W_Gettnames" => {
            let block = alloc(ctx, 0x400);
            let _ = memory.write_bytes(block, &[0u8; 0x400]);
            ok(block as u64)
        }
        // ── Environment ──
        "getenv" | "_wgetenv" => {
            let wide = name == "_wgetenv";
            // The name in UTF-8 (`path_arg`: a narrow one from the code
            // page); the value to `_wgetenv` whole, to `getenv` in the code
            // page with best fits, as the C runtime's narrow environment
            // has it (#783).
            let key = path_arg(ctx, memory, arg(0), wide);
            // From the runtime's own list, a pointer into its string
            // (#2329).
            let name: Vec<u16> = String::from_utf8_lossy(&key).encode_utf16().collect();
            let answer = environ::find(ctx, memory, &name, wide).map_or(0, |(at, _)| at);
            // The same answer, until the environment changes, for a
            // 64-bit program's next getenv of the name without the
            // process's lock (`lockless::heap_call`, #213): the string is
            // the value's for good (`static_cstr`).
            if !wide {
                ctx.shared.borrow().heap.note_getenv(key.to_ascii_uppercase(), answer);
            }
            ok(answer as u64)
        }
        "getenv_s" | "_wgetenv_s" => {
            // getenv_s(&required, buffer, size, name): the value and its
            // size in characters (with its zero; 0 when not set), or ERANGE
            // (34) when the buffer is too small.
            ok(environ::getenv_s(ctx, memory, [arg(0), arg(1), arg(2), arg(3)], name == "_wgetenv_s"))
        }
        // "NAME=value"; an empty value removes the variable.
        "_putenv" | "_wputenv" => ok(environ::putenv(ctx, memory, arg(0), name == "_wputenv")),
        "_putenv_s" | "_wputenv_s" => ok(environ::putenv_s(ctx, memory, arg(0), arg(1), name == "_wputenv_s")),
        // ── Time ──
        "_time64" => {
            let (secs, _) = now();
            if arg(0) != 0 {
                let _ = memory.write_u64_at(arg(0), secs as u64);
            }
            ok(secs as u64)
        }
        // A 32-bit time_t (GIMP's Inno Setup script imports it, #2003):
        // -1 past January 2038, where it cannot say the time.
        "_time32" => {
            let secs = time32(now().0);
            if arg(0) != 0 {
                let _ = memory.write_bytes_at(arg(0), &secs.to_le_bytes());
            }
            ok(u64::from(secs as u32))
        }
        "clock" => {
            let started = state(ctx, |s| *s.started.get_or_insert_with(std::time::Instant::now));
            ok(started.elapsed().as_millis() as u64)
        }
        "_ftime64" => {
            let (secs, millis) = now();
            let mut bytes = secs.to_le_bytes().to_vec();
            bytes.extend_from_slice(&(millis as u16).to_le_bytes());
            bytes.extend_from_slice(&[0, 0, 0, 0, 0, 0]);
            let _ = memory.write_bytes_at(arg(0), &bytes);
            ok(0)
        }
        "_gmtime64" | "_localtime64" => {
            let secs = memory.read_u64_at(arg(0)).unwrap_or(0) as i64;
            let block = static_block(ctx, memory, "tm", 36);
            write_tm(memory, block, &if name == "_gmtime64" { broken_down(secs) } else { local_broken_down(secs) });
            ok(block as u64)
        }
        "_gmtime64_s" | "_localtime64_s" => {
            let secs = memory.read_u64_at(arg(1)).unwrap_or(0) as i64;
            write_tm(memory, arg(0), &if name == "_gmtime64_s" { broken_down(secs) } else { local_broken_down(secs) });
            ok(0)
        }
        // A local time, as localtime gives them.
        "_mktime64" => {
            let tm = read_tm(memory, arg(0));
            let secs = crate::win32::clock::api::crt_utc(time_of(&tm), tm[8]);
            // (Out of range: -1, and the structure as it was.)
            if secs >= 0 {
                write_tm(memory, arg(0), &local_broken_down(secs));
            }
            ok(secs as u64)
        }
        "_mkgmtime64" => {
            let tm = read_tm(memory, arg(0));
            let secs = time_of(&tm);
            write_tm(memory, arg(0), &broken_down(secs));
            ok(secs as u64)
        }
        "_difftime64" => {
            let v = (arg(0) as i64 - arg(1) as i64) as f64;
            memory.set_xmm0(v.to_bits());
            ok(0)
        }
        // A heap block's size; -1 for what is not one.
        "_msize" => ok(heap_block(arg(0)).and_then(|block| crate::win32::crt_pool::size_of(ctx, memory, block)).map_or(u64::MAX >> (64 - 8 * size), u64::from)),
        "__timezone" | "__daylight" | "__dstbias" | "__tzname" => {
            set_zone_variables(ctx, memory);
            ok(static_block(ctx, memory, if name == "__tzname" { "tzname" } else { name }, 8) as u64)
        }
        // (&value): 0 when given somewhere to put it.
        "_get_timezone" | "_get_daylight" | "_get_dstbias" => {
            if arg(0) == 0 {
                return ok(22); // EINVAL
            }
            set_zone_variables(ctx, memory);
            let key = format!("__{}", &name[5..]);
            let va = static_block(ctx, memory, &key, 8);
            let value = memory.read_u32(va).unwrap_or(0);
            let _ = memory.write_u32_at(arg(0), value);
            ok(0)
        }
        // ── Threads and processes ──
        "_beginthreadex" => {
            // _beginthreadex(security, stack, start, argument, flags, &id)
            // A start above 4 GiB runs through a thunk (#280).
            let start = crate::win32::x64::code(ctx, memory, arg(2));
            // Its argument whole (#283), and the attributes and the id's
            // out (#2028).
            let whole = [arg(0), arg(1), u64::from(start), arg(3), arg(4), arg(5)];
            let handle = crate::win32::x64::as_call(ctx, &whole, || {
                win32(ctx, memory, "KERNEL32.dll", "CreateThread", &whole.map(|value| value as u32)) // guard: values (whole in the scope)
            });
            ok(handle as u64)
        }
        "_endthreadex" => {
            let outcome = crate::win32::dispatch_with_memory(
                ctx,
                memory,
                "KERNEL32.dll",
                &ImportName::ByName("ExitThread".into()),
                &[p(0)],
                0,
            );
            outcome.map(|o| ApiOutcome { arg_count: count, ..o })
        }
        // (The process's id, GetCurrentProcessId's: a constant made
        // CPython's multiprocessing children take their parent's handles
        // for their own, #1913.)
        "_getpid" => ok(u64::from(ctx.shared.borrow().pid)),
        "_getdrives" => ok(crt::drive_letters() as u64),
        // ── Files and descriptors ──
        "__acrt_iob_func" => ok(standard_stream(ctx, memory, p(0).min(2)) as u64),
        // (_sopen_dispatch is what an inlined _sopen_s calls: LibreOffice
        // 26.8's, #482.)
        // (_wsopen and _sopen, a share mode third, are what C code calls:
        // FFmpeg's file protocol opens every file with _wsopen. Stubbed, it
        // answered 0, standard input, and OBS's images read as nothing,
        // #2001.)
        "_open" | "_wopen" | "_sopen" | "_wsopen" | "_sopen_s" | "_wsopen_s" | "_wsopen_dispatch"
        | "_sopen_dispatch" => {
            // (The `_s` forms' `int *pfh` whole: above 4 GiB the
            // descriptor was written at its low half, #2247.)
            let (path, flags, out) = match name {
                "_open" | "_wopen" | "_sopen" | "_wsopen" => (arg(0), p(1), 0),
                "_wsopen_dispatch" | "_sopen_dispatch" => (arg(0), p(1), arg(4)),
                _ => (arg(1), p(2), arg(0)),
            };
            let path = path_arg(ctx, memory, path, name.contains('w'));
            // _O_TEXT, _O_BINARY or a Unicode mode; else `_fmode`'s (#942).
            let mode = textmode::Mode::of_open_flags(flags).unwrap_or_else(|| default_mode(ctx, memory));
            let result = open_path(ctx, &path, flags, mode);
            match (result, out) {
                (Ok(fd), 0) => ok(fd as u64),
                (Ok(fd), out) => {
                    let _ = memory.write_u32_at(out, fd as u32);
                    ok(0)
                }
                (Err(error), 0) => {
                    set_dos_error(ctx, memory, error);
                    signed(-1)
                }
                (Err(error), out) => {
                    let _ = memory.write_u32_at(out, u32::MAX);
                    ok(set_dos_error(ctx, memory, error) as u64)
                }
            }
        }
        "_close" => {
            if close_fd_handle(ctx, memory, p(0) as i32) {
                ok(0)
            } else {
                set_errno(ctx, memory, EBADF);
                signed(-1)
            }
        }
        "_read" => {
            let (fd, length) = (p(0) as i32, p(2) as usize);
            // A text-mode read leaves what it read past its text in the
            // buffer, as Windows' does (it translates in place, #942).
            let read = match fd_mode(ctx, fd) {
                textmode::Mode::Text => fd_read_text(ctx, memory, fd, length),
                _ => fd_read_raw(ctx, memory, fd, length).map(|raw| (raw.clone(), raw)),
            };
            match read {
                Some((text, raw)) => {
                    if !console_read::is_off(ctx, memory) {
                        let _ = memory.write_bytes_at(arg(1), &raw[..raw.len().min(length)]);
                        let _ = memory.write_bytes_at(arg(1), &text);
                    }
                    ok(text.len() as u64)
                }
                None => {
                    if std_lost(ctx, fd) {
                        set_errno(ctx, memory, EBADF);
                    }
                    signed(-1)
                }
            }
        }
        "_write" => {
            let bytes = memory.read_bytes_at(arg(1), p(2) as usize).unwrap_or_default();
            match fd_write(ctx, memory, p(0) as i32, &bytes) {
                Some(n) => ok(n as u64),
                None => {
                    if std_lost(ctx, p(0) as i32) {
                        set_errno(ctx, memory, EBADF);
                    }
                    signed(-1)
                }
            }
        }
        "_lseek" => match fd_of(ctx, p(0) as i32) {
            Some(Fd::File(handle)) => match crt::seek_file(ctx, handle, p(1) as i32 as i64, p(2)) {
                Some(position) => {
                    fd_positioned(ctx, p(0) as i32);
                    ok(position)
                }
                None => signed(-1),
            },
            _ => signed(-1),
        },
        "_isatty" => ok(isatty(ctx, p(0) as i32)),
        "_dup" => match fd_of(ctx, p(0) as i32) {
            Some(fd) => {
                let fd = io::duplicate(ctx, memory, fd);
                let copy = new_fd(ctx, fd);
                set_fd_mode(ctx, copy, fd_mode(ctx, p(0) as i32));
                ok(copy as u64)
            }
            None => signed(-1),
        },
        // The mode it was in (Unicode ones as _O_WTEXT but UTF-8's, which
        // is _O_U8TEXT); -1 and EINVAL for no mode, EBADF for no
        // descriptor (#942).
        "_setmode" => {
            let Some(mode) = textmode::Mode::of_flag(p(1)) else {
                invalid::parameter(ctx, memory, EINVAL);
                return signed(-1);
            };
            if fd_of(ctx, p(0) as i32).is_none() {
                set_errno(ctx, memory, EBADF);
                return signed(-1);
            }
            let before = fd_mode(ctx, p(0) as i32);
            set_fd_mode(ctx, p(0) as i32, mode);
            ok(u64::from(before.flag(false)))
        }
        // -2 for a standard descriptor with no handle (#1224).
        "_get_osfhandle" if std_lost(ctx, p(0) as i32) => signed(-2),
        "_get_osfhandle" => match fd_of(ctx, p(0) as i32) {
            Some(Fd::File(handle)) => ok(handle as u64),
            Some(Fd::Std(index)) => {
                let handle = win32(ctx, memory, "KERNEL32.dll", "GetStdHandle", &[(-10i32 - index as i32) as u32]);
                ok(crate::kernel::syscall::widen(handle))
            }
            None => signed(-1),
        },
        "_open_osfhandle" => {
            // No handle of the process's, or an object's that is no file:
            // EBADF, `_doserrno` and the last error ERROR_INVALID_HANDLE
            // (`crt2388.c`, #2389).
            let Some(handle) = crate::win32::no_handle::file_like(ctx, arg(0)) else {
                set_dos_error(ctx, memory, 6);
                ctx.shared.borrow_mut().last_error = 6;
                return signed(-1);
            };
            let fd = new_fd(ctx, Fd::File(handle));
            set_fd_mode(ctx, fd, textmode::Mode::of_open_flags(p(1)).unwrap_or_default());
            ok(fd as u64)
        }
        "_mkdir" | "_wrmdir" | "remove" | "_wremove" => {
            let path = path_arg(ctx, memory, arg(0), name.starts_with("_w"));
            let op = if name == "_mkdir" { FileOp::CreateFolder } else { FileOp::Delete };
            // A read-only file is not removed (EACCES, #773).
            // (Nor one in use, as DeleteFile says it, which removes it on
            // Windows: `image2451.c`, #2451.)
            let removes_file = matches!(name, "remove" | "_wremove");
            let allowed = |host: &std::path::Path| match op {
                FileOp::Delete if crate::win32::fileattr::read_only(host) => Err(5),
                _ if removes_file => crate::win32::shares::with(|s| s.may_delete_file(&host.to_string_lossy())),
                _ => Ok(()),
            };
            let result = crt::resolve(ctx, &path, op).and_then(|host| allowed(&host).map(|()| host)).map(|host| {
                let result = match name {
                    "_mkdir" => std::fs::create_dir(&host),
                    "_wrmdir" => std::fs::remove_dir(&host),
                    _ => {
                        let file = crate::win32::shares::File::of(&host.to_string_lossy());
                        std::fs::remove_file(&host).inspect(|()| crate::win32::shares::with(|s| s.unlinked(&file)))
                    }
                };
                if result.is_ok() && name != "_mkdir" {
                    crt::note_deleted(&host);
                }
                result
            });
            match result {
                Ok(Ok(())) => ok(0),
                Err(error) => {
                    set_dos_error(ctx, memory, error);
                    signed(-1)
                }
                Ok(Err(error)) => {
                    set_dos_error(ctx, memory, win32_error_of(&error));
                    signed(-1)
                }
            }
        }
        "_wrename" => {
            let (from, to) = (path_arg(ctx, memory, arg(0), true), path_arg(ctx, memory, arg(1), true));
            match rename(ctx, &from, &to) {
                Ok(()) => ok(0),
                Err(error) => {
                    set_dos_error(ctx, memory, error);
                    signed(-1)
                }
            }
        }
        // (path, mode): without _S_IWRITE (0x80) the file is read-only
        // (#773).
        "_wchmod" => {
            let path = crate::win32::crt::wide_path(&crate::win32::unicode::read_wstr_at(memory, arg(0)));
            let attributes = crate::win32::crt::resolve_existing(ctx, &path, crate::win32::security::FileOp::Write)
                .and_then(|host| crate::win32::fileattr::of_path(&host).map(|a| (host, a)).ok_or(2));
            match attributes.and_then(|(host, a)| {
                let read_only = if p(1) & 0x80 == 0 { crate::win32::fileattr::READONLY } else { 0 };
                crate::win32::fileattr::set(&host, (a & !crate::win32::fileattr::READONLY) | read_only)
            }) {
                Ok(()) => ok(0),
                Err(error) => {
                    set_dos_error(ctx, memory, error);
                    signed(-1)
                }
            }
        }
        "_chdir" | "_wchdir" => {
            // (The program's own path, passed on as it takes it, #706.)
            let function = if name == "_chdir" { "SetCurrentDirectoryA" } else { "SetCurrentDirectoryW" };
            // (Whole in the call's own scope: a path above 4 GiB was read
            // at its low half, #2247.)
            let done = crate::win32::x64::as_call(ctx, &[arg(0)], || {
                crate::win32::dispatch_forwarded(ctx, memory, "KERNEL32.dll", &ImportName::ByName(function.into()), &[arg(0) as u32], 0).map_or(0, |o| o.value) // guard: values (whole in the scope)
            });
            if done != 0 {
                // The drive's `=X:` variable is the new current directory
                // (#1586).
                crt::remember_current(ctx);
                ok(0)
            } else {
                let error = ctx.shared.borrow().last_error;
                set_dos_error(ctx, memory, error);
                signed(-1)
            }
        }
        "_wgetcwd" | "_wgetdcwd" => {
            // (The buffer whole, #2247; one of OTW's own for NULL.)
            let (buffer, capacity) = if name == "_wgetcwd" { (arg(0), p(1)) } else { (arg(1), p(2)) };
            // _wgetdcwd(drive, ...): 0 the current drive, 1 A:, 3 C:; a
            // drive that is not there EACCES (Windows' invalid parameter
            // handler is called first); another drive its own current
            // directory (#1586, lbdir1566.c round 5).
            let drive = if name == "_wgetdcwd" { p(0) } else { 0 };
            let text = if drive == 0 {
                let scratch = alloc(ctx, 1024);
                let length = win32(ctx, memory, "KERNEL32.dll", "GetCurrentDirectoryW", &[512, scratch]);
                let text = read_units(memory, scratch as u64, length as usize, true);
                release(ctx, scratch);
                text
            } else {
                if drive > 26 || crt::drive_letters() & 1 << (drive - 1) == 0 {
                    set_errno(ctx, memory, 13); // EACCES
                    return ok(0);
                }
                // (As GetFullPathName("D:.") makes it, which remembers a
                // drive's root in its `=D:` variable as on Windows.)
                let mut folder = crt::full_path_name_for(ctx, &[b'A' + drive as u8 - 1, b':', b'.']);
                if folder.len() > 3 && folder.ends_with(b"\\") {
                    folder.pop();
                }
                crt::path_wide(&folder)
            };
            let target = if buffer == 0 { u64::from(alloc(ctx, (text.len() as u64 + 1).max(capacity as u64) * 2)) } else { buffer };
            if buffer != 0 && text.len() as u32 >= capacity {
                set_errno(ctx, memory, ERANGE);
                return ok(0);
            }
            put_w(memory, target, &text);
            ok(target)
        }
        "_fullpath" | "_wfullpath" => {
            let wide = name == "_wfullpath";
            let relative = path_arg(ctx, memory, arg(1), wide);
            // (As GetFullPathName makes it, which the C runtime calls: a
            // drive-relative path in its drive's folder, #1586.)
            let absolute = crt::full_path_name_for(ctx, &relative);
            let text: Vec<u16> = if wide { crt::path_wide(&absolute) } else { crt::path_out(ctx, memory, &absolute).into_iter().map(u16::from).collect() };
            // (The buffer whole, #2247; one of OTW's own for NULL.)
            let target = if arg(0) == 0 { u64::from(alloc(ctx, (text.len() as u64 + 1) * 2)) } else { arg(0) };
            if arg(0) != 0 && text.len() as u64 >= arg(2) {
                return ok(0);
            }
            write_units(memory, target, &text, wide, true);
            ok(target)
        }
        "_splitpath_s" | "_wsplitpath_s" => {
            // (path, drive, size, dir, size, name, size, ext, size)
            let wide = name == "_wsplitpath_s";
            let path = units_at(memory, arg(0), wide);
            let drive_end = if path.get(1) == Some(&(b':' as u16)) { 2 } else { 0 };
            let dir_end = path.iter().rposition(|&u| u == b'\\' as u16 || u == b'/' as u16).map(|i| i + 1).unwrap_or(drive_end).max(drive_end);
            let ext_start = path[dir_end..].iter().rposition(|&u| u == b'.' as u16).map(|i| i + dir_end).unwrap_or(path.len());
            for (index, part) in [&path[..drive_end], &path[drive_end..dir_end], &path[dir_end..ext_start], &path[ext_start..]]
                .into_iter()
                .enumerate()
            {
                let (target, capacity) = (arg(1 + index * 2), arg(2 + index * 2));
                if target == 0 {
                    continue;
                }
                // (A part that does not fit: its buffer emptied, ERANGE,
                // and no handler called; #2424.)
                if part.len() as u64 >= capacity {
                    write_units(memory, target, &[], wide, true);
                    set_errno(ctx, memory, ERANGE);
                    return ok(u64::from(ERANGE));
                }
                secure_copy(memory, target, capacity, part, wide, false);
            }
            ok(0)
        }
        "_makepath_s" => {
            // (path, size, drive, dir, name, ext), composed as
            // `_makepath` composes it (the drive's colon too, #2229).
            ok(makepath::secure(ctx, memory, &[arg(0), arg(1), arg(2), arg(3), arg(4), arg(5)], false))
        }
        "_mktemp_s" | "_wmktemp_s" => {
            let wide = name == "_wmktemp_s";
            // (A template that does not end within its size, or without
            // XXXXXX to fill: emptied, EINVAL and the invalid-parameter
            // handler; #2424.)
            let within = counted_units(memory, arg(0), arg(1), wide);
            if within.len() as u64 >= arg(1) || !within.ends_with(&[u16::from(b'X'); 6]) {
                write_units(memory, arg(0), &[], wide, true);
                return ok(invalid::refused(ctx, memory, EINVAL));
            }
            let mut text = units_at(memory, arg(0), wide);
            let stamp = format!("{:06}", now().1 * 1000 + (state(ctx, |s| { s.seed = s.seed.wrapping_add(1); s.seed }) % 1000));
            let length = text.len();
            if length >= 6 {
                for (k, c) in stamp.bytes().rev().take(6).enumerate() {
                    if text[length - 1 - k] == b'X' as u16 {
                        text[length - 1 - k] = c as u16;
                    }
                }
            }
            write_units(memory, arg(0), &text, wide, true);
            ok(0)
        }
        // ── Streams ──
        "_lock_locales" | "_unlock_locales" => {
            stream_lock::lock_locales(ctx, memory, name == "_lock_locales");
            ok(0)
        }
        "_lock_file" | "_unlock_file" => {
            stream_lock::lock_file(ctx, memory, arg(0), name == "_lock_file");
            ok(0)
        }
        "fopen" | "_wfopen" | "_fsopen" | "_wfsopen" | "freopen" | "_wfreopen" => {
            let wide = name.starts_with("_w");
            let path = path_arg(ctx, memory, arg(0), wide);
            let mode = path_arg(ctx, memory, arg(1), wide);
            // "b", "t" or `_fmode`'s; a "ccs=" part: a Unicode mode
            // (#942).
            let (Some(flags), Some(asked)) = (mode_flags(&mode), textmode::open_mode(&mode)) else {
                invalid::parameter(ctx, memory, EINVAL);
                return ok(0);
            };
            if name.ends_with("freopen") {
                forget_log_stream(ctx);
                if let Some(old) = stream(ctx, arg(2)) {
                    flush_stream(ctx, memory, arg(2));
                    close_fd(ctx, old.fd);
                }
            }
            let translation = asked.mode.unwrap_or_else(|| default_mode(ctx, memory));
            match open_path(ctx, &path, flags, translation) {
                Ok(fd) => {
                    if let Some(ccs) = asked.ccs {
                        unicode_start(ctx, memory, fd, flags, ccs);
                    }
                    let file = if name.ends_with("freopen") {
                        update_stream(ctx, arg(2), |s| *s = Stream { fd, standard: s.standard, ..Stream::default() });
                        arg(2)
                    } else {
                        u64::from(new_stream(ctx, memory, fd))
                    };
                    stream_opened(ctx, file, &mode);
                    ok(file)
                }
                Err(error) => {
                    set_dos_error(ctx, memory, error);
                    ok(0)
                }
            }
        }
        "_fdopen" => {
            let fd = p(0) as i32;
            let mode = cstr(memory, arg(1));
            if let Some(mode) = textmode::open_mode(&mode).and_then(|asked| asked.mode) {
                set_fd_mode(ctx, fd, mode);
            }
            let file = u64::from(new_stream(ctx, memory, fd));
            stream_opened(ctx, file, &mode);
            ok(file)
        }
        "fclose" => {
            // (What waits is written first, #999.)
            // (A FILE above 4 GiB is none of OTW's streams: the one at
            // its low half stays open, #2247.)
            let Some(file) = heap_block(arg(0)) else { return signed(-1) };
            let written = state(ctx, |s| s.streams.contains_key(&file)) && flush_stream(ctx, memory, arg(0));
            match state(ctx, |s| {
                s.buffers.remove(&file);
                s.streams.remove(&file)
            }) {
                Some(stream) => {
                    forget_log_stream(ctx);
                    if stream.fd > 2 {
                        close_fd_handle(ctx, memory, stream.fd);
                    }
                    release(ctx, file);
                    if written {
                        ok(0)
                    } else {
                        signed(-1)
                    }
                }
                None => signed(-1),
            }
        }
        "fflush" => {
            if arg(0) == 0 {
                flush_streams(ctx, memory);
                return ok(0);
            }
            // A standard stream with no handle (#1224).
            if stream(ctx, arg(0)).is_some_and(|s| std_lost(ctx, s.fd)) {
                set_errno(ctx, memory, EBADF);
                return signed(-1);
            }
            if flush_stream(ctx, memory, arg(0)) {
                ok(0)
            } else {
                signed(-1)
            }
        }
        // setvbuf(stream, buffer, mode, size): OTW keeps the buffer itself
        // whatever the program gives (#999).
        "setvbuf" | "setbuf" => {
            let asked = if name == "setbuf" {
                Some(if arg(1) == 0 { (true, 0) } else { (false, 512) })
            } else {
                streambuf::setvbuf_mode(p(2), arg(3))
            };
            let Some((unbuffered, size)) = asked else {
                set_errno(ctx, memory, EINVAL);
                return signed(-1);
            };
            // (Windows writes what waits first.)
            flush_stream(ctx, memory, arg(0));
            with_buffer(ctx, arg(0), |b| {
                b.unbuffered = unbuffered;
                b.size = (!unbuffered).then_some(size);
            });
            ok(0)
        }
        "fwrite" => {
            let length = arg(1).saturating_mul(arg(2)) as usize;
            if length == 0 {
                return ok(0);
            }
            let bytes = memory.read_bytes_at(arg(0), length).unwrap_or_default();
            lost_errno(ctx, memory, arg(3));
            match stream_write(ctx, memory, arg(3), &bytes) {
                Some(_) => ok(arg(2)),
                None => ok(0),
            }
        }
        "fread" => {
            let (unit, items) = (arg(1), arg(2));
            if unit == 0 || items == 0 {
                return ok(0);
            }
            let bytes = stream_read(ctx, memory, arg(3), (unit * items) as usize);
            if !console_read::is_off(ctx, memory) {
                let _ = memory.write_bytes_at(arg(0), &bytes);
            }
            ok(bytes.len() as u64 / unit)
        }
        "fgetwc" => {
            // A stream in another mode than text: its units (#942).
            let mode = stream_mode(ctx, arg(0));
            if mode != textmode::Mode::Text {
                return ok(wide_unit(ctx, memory, arg(0), mode).map_or(0xFFFF, u64::from));
            }
            // A character of a narrow stream in the C locale (#785): a
            // UTF-8 one's bytes all read; what is no character is WEOF
            // and EILSEQ.
            let ctype = crt_ctype(ctx, memory);
            let mut bytes = stream_read(ctx, memory, arg(0), 1);
            let Some(&first) = bytes.first() else { return ok(0xFFFF) };
            let more = match (ctype, first) {
                (locale::Ctype::Utf8, 0xC2..=0xDF) => 1,
                (locale::Ctype::Utf8, 0xE0..=0xEF) => 2,
                (locale::Ctype::Utf8, 0xF0..=0xF4) => 3,
                _ => 0,
            };
            if more > 0 {
                bytes.extend(stream_read(ctx, memory, arg(0), more));
            }
            // In a double-byte locale a lead byte and the byte after it,
            // whatever it is: two that are no character are the code
            // page's default one (".932": "92 0a" is U+30FB, ".936":
            // `?`), a lead byte at the end WEOF with errno alone
            // (testdata/crtlocale-dbcs-*.txt, #963).
            if let locale::Ctype::CodePage(cp) = ctype {
                if let Some(table) = crate::win32::unicode::dbcs(cp).filter(|table| table.is_lead(first)) {
                    bytes.extend(stream_read(ctx, memory, arg(0), 1));
                    if bytes.len() < 2 {
                        return ok(0xFFFF);
                    }
                    return ok(u64::from(table.next(&bytes).unit));
                }
            }
            if console_read::is_off(ctx, memory) {
                return ok(0xFFFF);
            }
            match ctype.character(&bytes) {
                // (A character past U+FFFF: its first half.)
                Some((c, _)) => ok(u64::from(c.encode_utf16(&mut [0; 2])[0])),
                None => {
                    set_errno(ctx, memory, EILSEQ);
                    ok(0xFFFF)
                }
            }
        }
        "fgetc" => {
            if let Some(byte) = ready_byte(ctx, arg(0)) {
                return ok(u64::from(byte));
            }
            let bytes = stream_read(ctx, memory, arg(0), 1);
            match bytes.first() {
                Some(&b) => ok(b as u64),
                None => {
                    lost_errno(ctx, memory, arg(0));
                    ok(u32::MAX as u64)
                }
            }
        }
        "fgets" => {
            // fgets(buffer, size, stream)
            let mut line = Vec::new();
            while (line.len() as u64) + 1 < arg(1) {
                let b = match ready_byte(ctx, arg(2)) {
                    Some(b) => b,
                    None => match stream_read(ctx, memory, arg(2), 1).first() {
                        Some(&b) => b,
                        None => break,
                    },
                };
                line.push(b);
                if b == b'\n' {
                    break;
                }
            }
            if line.is_empty() || console_read::is_off(ctx, memory) {
                return ok(0);
            }
            put_c(memory, arg(0), &line);
            ok(arg(0))
        }
        "ungetc" | "ungetwc" => {
            let c = p(0);
            if c == u32::MAX || (name == "ungetwc" && c == 0xFFFF) {
                return ok(c as u64);
            }
            update_stream(ctx, arg(1), |s| {
                s.pushed.push(c as u8);
                s.eof = false;
            });
            ok(c as u64)
        }
        "fputc" | "fputwc" => {
            // A wide character in the C locale; one it cannot convert:
            // WEOF and EILSEQ (#782). To a stream in another mode than
            // text, its UTF-16 unit; a narrow one to a Unicode stream
            // fails (#942).
            let mode = stream_mode(ctx, arg(1));
            if name == "fputc" && mode.unicode() {
                set_errno(ctx, memory, EINVAL);
                return signed(-1);
            }
            let bytes = if name == "fputwc" && mode != textmode::Mode::Text {
                (p(0) as u16).to_le_bytes().to_vec()
            } else if name == "fputwc" {
                match crt_ctype(ctx, memory).narrow(&[p(0) as u16]) {
                    Ok(bytes) => bytes,
                    Err(_) => {
                        set_errno(ctx, memory, EILSEQ);
                        return ok(0xFFFF);
                    }
                }
            } else {
                vec![p(0) as u8]
            };
            lost_errno(ctx, memory, arg(1));
            match stream_write(ctx, memory, arg(1), &bytes) {
                Some(_) => {
                    // The thread's next ones to this stream may go without
                    // the process's lock, as long as it has the stream's.
                    if name == "fputc" && writes_to_log(ctx, arg(1)) && stream_lock::holds_stderr(ctx, memory, arg(1)) {
                        ctx.shared.borrow().heap.set_log_stream(arg(1) as u32, memory.current_thread());
                    }
                    ok(p(0) as u64)
                }
                None => ok(if name == "fputwc" { 0xFFFF } else { u32::MAX as u64 }),
            }
        }
        "fputs" => {
            if stream_mode(ctx, arg(1)).unicode() {
                set_errno(ctx, memory, EINVAL);
                return signed(-1);
            }
            let text = cstr(memory, arg(0));
            lost_errno(ctx, memory, arg(1));
            match stream_write(ctx, memory, arg(1), &text) {
                Some(_) => ok(0),
                None => signed(-1),
            }
        }
        "puts" => {
            let mut text = cstr(memory, arg(0));
            text.push(b'\n');
            // (Through stdout's buffer, as printf: past it, it came first
            // in a pipe or a file, #2878.)
            let stdout = u64::from(standard_stream(ctx, memory, 1));
            lost_errno(ctx, memory, stdout);
            match stream_write(ctx, memory, stdout, &text) {
                Some(_) => ok(0),
                None => signed(-1),
            }
        }
        "putchar" => {
            let stdout = u64::from(standard_stream(ctx, memory, 1));
            match stream_write(ctx, memory, stdout, &[p(0) as u8]) {
                Some(_) => ok(p(0) as u64),
                None => signed(-1),
            }
        }
        "perror" => {
            let prefix = cstr(memory, arg(0));
            let errno = errno_block(ctx, memory);
            let code = memory.read_u32(errno).unwrap_or(0);
            eprintln!("{}: {}", String::from_utf8_lossy(&prefix), error_text(code));
            ok(0)
        }
        "fseek" | "_fseeki64" => {
            let offset = if name == "fseek" { p(1) as i32 as i64 } else { arg(1) as i64 };
            match stream_seek(ctx, memory, arg(0), offset, p(2)) {
                Some(_) => ok(0),
                None => signed(-1),
            }
        }
        "ftell" | "_ftelli64" => match stream_tell(ctx, arg(0)) {
            Some(position) => ok(position),
            None => signed(-1),
        },
        "fgetpos" => match stream_tell(ctx, arg(0)) {
            Some(position) => {
                let _ = memory.write_u64_at(arg(1), position);
                ok(0)
            }
            None => signed(-1),
        },
        "fsetpos" => {
            let position = memory.read_u64_at(arg(1)).unwrap_or(0);
            match stream_seek(ctx, memory, arg(0), position as i64, 0) {
                Some(_) => ok(0),
                None => signed(-1),
            }
        }
        "rewind" => {
            stream_seek(ctx, memory, arg(0), 0, 0);
            update_stream(ctx, arg(0), |s| s.error = false);
            ok(0)
        }
        "feof" => ok(u64::from(stream(ctx, arg(0)).is_some_and(|s| s.eof))),
        "ferror" => ok(u64::from(stream(ctx, arg(0)).is_some_and(|s| s.error))),
        "clearerr" => {
            update_stream(ctx, arg(0), |s| {
                s.eof = false;
                s.error = false;
            });
            ok(0)
        }
        "_fileno" => match stream(ctx, arg(0)) {
            // (A standard stream with no handle: -2, #1224.)
            Some(s) if std_lost(ctx, s.fd) => signed(-2),
            Some(s) => ok(s.fd as u64),
            None => signed(-1),
        },
        "_get_stream_buffer_pointers" => {
            // Pointers to the stream's (always empty) buffer fields.
            // (The stream and the three outs whole, #2247.)
            let file = arg(0);
            for (index, offset) in [(1usize, size), (2, 0), (3, 2 * size)] {
                if arg(index) != 0 {
                    let _ = memory.write_ptr_at(arg(index), file + u64::from(offset));
                }
            }
            ok(0)
        }
        // ── Formatted output and input ──
        // (Into a buffer: bufprintf.rs.)
        "__stdio_common_vfprintf" | "__stdio_common_vfwprintf" | "__stdio_common_vfprintf_s"
        | "__stdio_common_vfwprintf_s" => {
            let wide = name.contains("vfw");
            let fmt = read_format(memory, arg(2), wide);
            // Narrow output's units are its bytes already: what came
            // before a wide character the locale cannot say, then -1
            // (#782; in the locale given, the current one for NULL:
            // #796).
            //
            // Wide output (#915, testdata/crtlocale-*.txt's stream
            // lines) goes to a stream opened with "b" as its UTF-16
            // units. To any other, character by character as bytes, and
            // the count is still the units':
            // - the UCRT's: in the locale given, as WideCharToMultiByte
            //   gives them, best fits and '?' ("C": '?' past U+00FF);
            //   errno is left alone;
            // - MSVCRT's (`MSVCRT_STREAM`): in setlocale's locale
            //   whatever the one given is (which the narrow text in it,
            //   `%hs`, was read in), a character with no byte or best
            //   fit left out, and errno EILSEQ.
            let msvcrt = arg(0) & MSVCRT_STREAM != 0;
            let ctype = ctype_of(ctx, memory, arg(3));
            let point = numtext::point_of(ctx, memory, arg(3));
            let mut lost = false;
            let (text, failed) = match format_noting(memory, &fmt, arg(4), wide, arg(0) & 4 != 0, ctype, point, &mut lost) {
                Ok(text) => (text, false),
                Err(before) => (before, true),
            };
            let mode = stream_mode(ctx, arg(1));
            if !wide && mode.unicode() {
                set_errno(ctx, memory, EINVAL);
                return signed(-1);
            }
            let bytes = if !wide {
                unicode::wide_to_ansi(&text)
            } else if mode != textmode::Mode::Text {
                text.iter().flat_map(|unit| unit.to_le_bytes()).collect()
            } else if msvcrt {
                let (bytes, left_out) = crt_ctype(ctx, memory).stream_bytes(&text, None);
                lost |= left_out;
                bytes
            } else {
                ctype.stream_bytes(&text, Some(b'?')).0
            };
            if lost {
                set_errno(ctx, memory, EILSEQ);
            }
            if failed {
                let _ = stream_write(ctx, memory, arg(1), &bytes);
                set_errno(ctx, memory, EILSEQ);
                return signed(-1);
            }
            if trace_printf() {
                eprintln!("[printf] {name} fmt {:?} -> {:?}", String::from_utf16_lossy(&fmt), String::from_utf16_lossy(&text));
            }
            lost_errno(ctx, memory, arg(1));
            match stream_write(ctx, memory, arg(1), &bytes) {
                Some(_) => ok(text.len() as u64),
                None => signed(-1),
            }
        }
        "__stdio_common_vsscanf" | "__stdio_common_vswscanf" => {
            let wide = name.contains("vsw");
            let mut input = units_at(memory, arg(1), wide);
            if !truncating(arg(2)) && (arg(2) as usize) < input.len() {
                input.truncate(arg(2) as usize);
            }
            let fmt = read_format(memory, arg(3), wide);
            // (_CRT_INTERNAL_SCANF_SECURECRT is 1.)
            let point = numtext::point_of(ctx, memory, arg(4));
            let (assigned, _, full) = scan(memory, &input, &fmt, arg(5), wide, arg(0) & 1 != 0, point);
            if full {
                set_errno(ctx, memory, ENOMEM);
            }
            signed(assigned as i64)
        }
        "__stdio_common_vfscanf" | "__stdio_common_vfwscanf" => {
            // Scan what is left of the stream, then give back the rest.
            let wide = name.contains("vfw");
            let Some(stream_state) = stream(ctx, arg(1)) else { return signed(-1) };
            let point = numtext::point_of(ctx, memory, arg(3));
            if console_read::source(ctx, memory, name, a).is_some() {
                let fmt = read_format(memory, arg(2), wide);
                // (Off the CPU: the call is made again.)
                let Some((assigned, full)) = console_read::scanned(ctx, memory, arg(1), &fmt, arg(4), wide, arg(0) & 1 != 0, point) else { return ok(0) };
                if full {
                    set_errno(ctx, memory, ENOMEM);
                }
                return signed(assigned as i64);
            }
            let fmt = read_format(memory, arg(2), wide);
            let (va, sized) = (arg(4), arg(0) & 1 != 0);
            // A file's buffer keeps what the scan leaves (`stream_scan`).
            if buffered(ctx, arg(1), &stream_state) && matches!(fd_of(ctx, stream_state.fd), Some(Fd::File(_))) && !is_pipe(ctx, stream_state.fd) {
                let (assigned, full) = stream_scan::scan_buffered(ctx, memory, arg(1), |memory, input| scan(memory, input, &fmt, va, wide, sized, point));
                if full {
                    set_errno(ctx, memory, ENOMEM);
                }
                return signed(assigned as i64);
            }
            let rest = stream_read(ctx, memory, arg(1), 1 << 20);
            let input: Vec<u16> = rest.iter().map(|&b| b as u16).collect();
            let (assigned, used, full) = scan(memory, &input, &fmt, va, wide, sized, point);
            if full {
                set_errno(ctx, memory, ENOMEM);
            }
            let unused = (rest.len() - used.min(rest.len())) as i64;
            if let Some(Fd::File(handle)) = fd_of(ctx, stream_state.fd) {
                crt::seek_file(ctx, handle, -unused, 1);
            }
            update_stream(ctx, arg(1), |s| s.eof = unused == 0);
            signed(assigned as i64)
        }
        // ── C++ support the runtime exports ──
        "__std_exception_copy" => {
            // (from, to): { const char* what; bool owned }
            // (Both whole: a 64-bit program's exceptions may be above
            // 4 GiB, #2028.)
            let what = memory.read_ptr_at(arg(0)).unwrap_or(0);
            let owned = memory.read_bytes_at(arg(0) + u64::from(size), 1).and_then(|b| b.first().copied()).unwrap_or(0);
            if owned != 0 && what != 0 {
                let text = cstr(memory, what);
                let copy = alloc(ctx, text.len() as u64 + 1);
                put_c(memory, copy, &text);
                let _ = memory.write_ptr_at(arg(1), copy as u64);
                let _ = memory.write_bytes_at(arg(1) + u64::from(size), &[1]);
            } else {
                let _ = memory.write_ptr_at(arg(1), what);
                let _ = memory.write_bytes_at(arg(1) + u64::from(size), &[0]);
            }
            ok(0)
        }
        "__std_exception_destroy" => {
            let owned = memory.read_bytes_at(arg(0) + u64::from(size), 1).and_then(|b| b.first().copied()).unwrap_or(0);
            // (A text above 4 GiB is none of the heap's blocks, #2247.)
            if let Some(block) = heap_block(memory.read_ptr_at(arg(0)).unwrap_or(0)).filter(|_| owned != 0) {
                release(ctx, block);
            }
            let _ = memory.write_ptr_at(arg(0), 0);
            let _ = memory.write_bytes_at(arg(0) + u64::from(size), &[0]);
            ok(0)
        }
        _ => io::call(ctx, memory, name, a)
            .or_else(|| stat::call(ctx, memory, name, a))
            .or_else(|| runtime::call(ctx, memory, name, a)).or_else(|| process::call(ctx, memory, name, a))
            .or_else(|| wctype::call(ctx, memory, name, a)).or_else(|| mbstate::call(ctx, memory, name, a))
            .or_else(|| cwd::call(ctx, memory, name, a)).or_else(|| secure::call(ctx, memory, name, a))
            .or_else(|| jump::call(ctx, memory, name, a))
            // What a run of the conformance tests found missing (#2229).
            .or_else(|| makepath::call(ctx, memory, name, a)).or_else(|| conformance_call(ctx, memory, name, a)),
    }
}
