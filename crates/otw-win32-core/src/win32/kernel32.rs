//! KERNEL32 memory, file, resource, atom and time services.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::{
    win32::crt,
    win32::security::FileOp,
    win32::user::ResName,
    win32::{ApiContext, ApiOutcome, GuestMemory, GuestMemoryAt},
};

mod modules;
mod times;
mod files;
mod heap;
mod ports;

pub use self::{modules::*, times::*, files::*, heap::*, ports::*};

const INVALID: u32 = u32::MAX;

fn set_error(ctx: &ApiContext, code: u32) {
    ctx.shared.borrow_mut().last_error = code;
}

/// The error CreateDirectory gives a path whose names hold what no
/// name may (`shdir1863.c`, #1863): ERROR_INVALID_NAME for `"*<>?|`,
/// ERROR_DIRECTORY for a colon past the drive's (a stream's name).
pub(crate) fn bad_folder_name(path: &[u8]) -> Option<u32> {
    let path = path.strip_prefix(b"\\\\?\\").unwrap_or(path);
    let names = if path.get(1) == Some(&b':') { &path[2..] } else { path };
    if names.iter().any(|b| b"\"*<>?|".contains(b)) {
        Some(123)
    } else if names.contains(&b':') {
        Some(267)
    } else {
        None
    }
}

const ERROR_INVALID_HANDLE: u32 = 6;
const ERROR_NOT_ENOUGH_MEMORY: u32 = 8;
const ERROR_INVALID_PARAMETER: u32 = 87;
const FILE_FLAG_DELETE_ON_CLOSE: u32 = 0x0400_0000;
const ERROR_DISCARDED: u32 = 157;
const ERROR_NOT_LOCKED: u32 = 158;
const ERROR_HANDLE_EOF: u32 = 38;
const STATUS_END_OF_FILE: u64 = 0xC000_0011;

pub fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "GetTickCount"
        | "GetCurrentProcess"
        | "GetCurrentThread"
        | "GetCurrentProcessId"
        | "GetACP"
        | "GetOEMCP"
        | "GetProcessHeap" => 0,
        "Sleep"
        | "GetSystemTime"
        | "GetLocalTime"
        | "FreeLibrary"
        | "SetLastError"
        | "IsDBCSLeadByte"
        | "GlobalHandle"
        | "GlobalSize"
        | "LocalSize"
        | "GlobalAddAtomA"
        | "GlobalDeleteAtom"
        | "GlobalFindAtomA"
        | "AddAtomA"
        | "DeleteAtom"
        | "FindAtomA"
        | "LockResource"
        | "FreeResource"
        | "OutputDebugStringA"
        | "ResumeThread"
        | "InterlockedIncrement"
        | "InterlockedDecrement"
        | "CloseHandle"
        | "DeleteFileA"
        | "GetFileAttributesA"
        | "FindClose"
        | "_lclose"
        | "FlushFileBuffers"
        | "SetEndOfFile"
        | "LocalFree"
        | "GlobalFree"
        | "LocalLock"
        | "GlobalLock"
        | "LocalUnlock"
        | "GlobalUnlock"
        | "GlobalFlags"
        | "LocalFlags"
        | "LocalHandle"
        | "RemoveDirectoryA"
        | "GetModuleHandleA"
        | "GlobalCompact"
        | "LoadLibraryA"
        | "GetThreadPriority"
        | "SetCurrentDirectoryA"
        | "GetProcessVersion" => 1,
        "GetCurrentDirectoryA"
        | "FreeLibraryAndExitThread"
        | "GetTempPathA"
        | "LoadResource"
        | "SetFileAttributesA"
        | "MoveFileA"
        | "SetThreadPriority"
        | "IsBadReadPtr"
        | "IsBadWritePtr"
        | "IsBadStringPtrA"
        | "IsBadStringPtrW"
        | "FileTimeToSystemTime"
        | "SystemTimeToFileTime"
        | "GetFileSize"
        | "LocalAlloc"
        | "GlobalAlloc"
        | "FindFirstFileA"
        | "FindNextFileA"
        | "_lcreat"
        | "_lopen"
        | "SizeofResource"
        | "CreateDirectoryA"
        | "InterlockedExchange"
        | "CompareFileTime" => 2,
        "MulDiv" | "GetModuleFileNameA"
        | "GlobalReAlloc" | "LocalReAlloc" | "RtlMoveMemory" | "RtlFillMemory"
        | "RtlZeroMemory" | "_lread" | "_lwrite" | "_llseek" | "GlobalGetAtomNameA"
        | "GetAtomNameA" | "CopyFileA" | "HeapAlloc" | "HeapFree" | "HeapSize"
        | "LoadLibraryExA" | "InterlockedCompareExchange" => match name {
            "RtlZeroMemory" => 2,
            _ => 3,
        },
        "SetFilePointer" | "GetFileTime" | "SetFileTime" | "GetFullPathNameA"
        | "GetTempFileNameA" | "HeapReAlloc" => 4,
        "LockFile" | "UnlockFile" | "ReadFile" | "WriteFile" | "GetDiskFreeSpaceA" | "GetDiskFreeSpaceW" => 5,
        "RaiseException" => 4,
        "DuplicateHandle" | "CreateFileA" => 7,
        "WideCharToMultiByte" => 8,
        _ => return None,
    })
}

/// Change the 32-bit value at `va` with `change` at once, as a `lock`
/// instruction would (the program's other threads may change it on other
/// CPUs meanwhile); the old value. Memory that cannot do that (an address
/// not aligned) is read and written. `va` whole: a 64-bit program's may
/// be above 4 GiB (#2028).
pub fn interlocked_update(memory: &mut dyn GuestMemory, va: u64, mut change: impl FnMut(u32) -> u32) -> u32 {
    if let Some(old) = memory.update_u32_at(va, &mut change) {
        return old;
    }
    let old = memory.read_u32_at(va).unwrap_or(0);
    let _ = memory.write_u32_at(va, change(old));
    old
}

/// Argument `index` whole (`x64::whole_arg`): a 64-bit program's pointer
/// may be above 4 GiB with a low half of 0 (#2028).
fn whole(ctx: &ApiContext, args: &[u32], index: usize) -> u64 {
    crate::win32::x64::whole_arg(ctx, args, index)
}

pub fn dispatch(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    name: &str,
    args: &[u32],
) -> Option<ApiOutcome> {
    // A folder's ReadDirectoryChangesW under way ends as its handle
    // closes (#1831).
    if name == "CloseHandle" && !args.is_empty() {
        crate::win32::dirwatch::closing(ctx, memory, args[0]);
    }
    let outcome = dispatch_call(ctx, memory, name, args);
    // A handle closed: its value is handed out again once nothing names
    // it (#1466).
    if matches!(name, "CloseHandle" | "_lclose" | "FindClose") && outcome.is_some() {
        crate::win32::handle_values::closed(ctx, args[0]);
    }
    outcome
}

fn dispatch_call(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    name: &str,
    args: &[u32],
) -> Option<ApiOutcome> {
    let count = arg_count(name)?;
    if args.len() < count {
        return None;
    }
    let ok = |value: u32| Some(ApiOutcome::new(value, count));
    match name {
        "GetTickCount" => ok(ctx.shared.borrow().ticks() as u32),
        "RaiseException" => {
            let count = args[2].min(15);
            let params: Vec<u32> = (0..count)
                .map(|i| memory.read_u32(args[3] + i * 4).unwrap_or(0))
                .collect();
            // (At an address in KERNELBASE, as on Windows, #1564.)
            let kernelbase = modules::process_module_handle(ctx, "kernelbase.dll").unwrap_or(modules::KERNELBASE_HANDLE);
            Some(crate::kernel::eh::raise_from_kernelbase(memory, args[0], args[1] & 1, &params, kernelbase))
        }
        // (Programs' Sleep goes to `sync`, first in the dispatch; a call
        // made here waits as that one does: the whole time, #448.)
        "Sleep" => crate::win32::sync::dispatch(ctx, memory, "Sleep", args),
        "GetCurrentProcess" => ok(0xFFFF_FFFF),
        "GetCurrentThread" => ok(0xFFFF_FFFE),
        "GetCurrentProcessId" => ok(ctx.shared.borrow().pid),
        // The Windows version a process was made for (#384: IE5's setup
        // wizard asks for its own when the install is done, and ended
        // there on an unimplemented import).
        "GetProcessVersion" => {
            let pid = args[0];
            if pid == 0 || pid == ctx.shared.borrow().pid {
                ok(subsystem_version(memory, ctx.image_base).unwrap_or(0x0004_0000))
            } else if crate::win32::kobj::with(|k| k.running(pid)) {
                // Another process's header is not read: the programs OTW
                // runs here were made for Windows 4.0 (95/NT 4) or later.
                ok(0x0004_0000)
            } else {
                set_error(ctx, 87);
                ok(0)
            }
        }
        "GetACP" => ok(1252),
        "GetOEMCP" => ok(crate::win32::unicode::OEMCP),
        "GetProcessHeap" => ok(0x0050_0001),
        "ResumeThread" => ok(0),
        "SetThreadPriority" => ok(1),
        // Every thread runs at normal priority.
        "GetThreadPriority" => ok(0),
        // (The last one unloads it: `unload`, #2599.)
        "FreeLibrary" => {
            // (A program's image above 4 GiB comes here at its low view,
            // #2652: any other value up there is no module's, whatever is
            // at its low half, #2028.)
            let high = crate::win32::x64::whole_arg(ctx, args, 0) > u64::from(u32::MAX);
            if !high && crate::win32::modrefs::release(ctx, memory, args[0]) { // guard: values (below 4 GiB, checked)
                return ok(1);
            }
            set_error(ctx, 126); // ERROR_MOD_NOT_FOUND
            ok(0)
        }
        // FreeLibraryAndExitThread(module, exit code) never returns.
        "FreeLibraryAndExitThread" => {
            // (A value above 4 GiB frees none, as FreeLibrary's, #2246.)
            if crate::win32::x64::whole_arg(ctx, args, 0) <= u64::from(u32::MAX) {
                crate::win32::unload::free(ctx, memory, args[0], true); // guard: values (below 4 GiB, checked)
            }
            crate::win32::dispatch_with_memory(
                ctx,
                memory,
                "KERNEL32.dll",
                &crate::kernel::pe::ImportName::ByName("ExitThread".into()),
                &[args[1]],
                0,
            )
            .map(|o| ApiOutcome { arg_count: count, ..o })
        }
        "SetLastError" => {
            set_error(ctx, args[0]);
            ok(0)
        }
        "IsDBCSLeadByte" => ok(0),
        "OutputDebugStringA" => {
            let text = crate::win32::read_cstr_at(memory, whole(ctx, args, 0));
            if std::env::var_os("OTW_DEBUG_STRINGS").is_some() {
                eprint!("[debug] {}", String::from_utf8_lossy(&text));
            }
            ok(0)
        }
        // (A pointer whose low half is 0 is no NULL: the pointers whole.)
        "IsBadReadPtr" | "IsBadWritePtr" => ok((whole(ctx, args, 0) == 0 && whole(ctx, args, 1) != 0) as u32),
        "IsBadStringPtrA" | "IsBadStringPtrW" => ok((whole(ctx, args, 0) == 0) as u32),
        // At once for the program's other threads too, which may run on
        // other CPUs and change the value with their own `lock` instructions
        // (a 32-bit process's threads have tasks of their own, #373).
        "InterlockedIncrement" | "InterlockedDecrement" => {
            let step = if name == "InterlockedIncrement" { 1u32 } else { u32::MAX };
            let old = interlocked_update(memory, whole(ctx, args, 0), |value| value.wrapping_add(step));
            ok(old.wrapping_add(step))
        }
        "InterlockedExchange" => {
            let new = args[1];
            ok(interlocked_update(memory, whole(ctx, args, 0), |_| new))
        }
        "InterlockedCompareExchange" => {
            // (destination, exchange, comparand): the value found.
            let (va, exchange, comparand) = (whole(ctx, args, 0), args[1], args[2]);
            match memory.compare_exchange_u32_at(va, comparand, exchange) {
                Some(Ok(found) | Err(found)) => ok(found),
                None => ok(interlocked_update(memory, va, |value| if value == comparand { exchange } else { value })),
            }
        }
        // (Answered without the process's lock where the runner can:
        // `lockless::pure`, #2860.)
        "MulDiv" => ok(crate::win32::lockless::mul_div(args[0], args[1], args[2])),
        // (The pointers and the SIZE_T lengths whole.)
        "RtlMoveMemory" => {
            if let Some(bytes) = memory.read_bytes_at(whole(ctx, args, 1), whole(ctx, args, 2) as usize) {
                let _ = memory.write_bytes_at(whole(ctx, args, 0), &bytes);
            }
            ok(0)
        }
        "RtlFillMemory" => {
            let _ = memory.fill_bytes_at(whole(ctx, args, 0), args[2] as u8, whole(ctx, args, 1) as usize);
            ok(0)
        }
        "RtlZeroMemory" => {
            let _ = memory.fill_bytes_at(whole(ctx, args, 0), 0, whole(ctx, args, 1) as usize);
            ok(0)
        }

        // ── Memory ──
        "HeapAlloc" => {
            let size = args[2];
            // (A block of 0 bytes is a block, whose size is 0, #656.)
            let address = crate::win32::vmem::heap_alloc(ctx, memory, size).unwrap_or(0);
            if address != 0 && args[1] & 0x8 != 0 {
                let _ = memory.fill_bytes(address, 0, size as usize);
            }
            if address == 0 {
                set_error(ctx, 8);
            }
            ok(address)
        }
        "LocalAlloc" | "GlobalAlloc" => ok(global_alloc(ctx, memory, name == "GlobalAlloc", args[0], args[1])),
        "LocalLock" | "GlobalLock" => {
            let handle = args[0];
            let heap = ctx.shared.borrow().heap.same();
            match heap.moveable(handle) {
                // A fixed block is its own pointer (a resource's
                // "HGLOBAL" too, as Windows lets GlobalLock give it back).
                None => ok(handle),
                Some(m) if m.data == 0 => {
                    set_error(ctx, ERROR_DISCARDED);
                    ok(0)
                }
                Some(mut m) => {
                    m.lock = m.lock.saturating_add(1);
                    heap.set_moveable(handle, m);
                    write_handle_slot(memory, handle, m); // guard: values (a moveable handle of OTW's heap, below 4 GiB)
                    ok(m.data)
                }
            }
        }
        // TRUE while it is still locked; FALSE with NO_ERROR once it is
        // not, with ERROR_NOT_LOCKED if it was not (and LocalUnlock of a
        // fixed block); GlobalUnlock of a fixed block is TRUE.
        "LocalUnlock" | "GlobalUnlock" => {
            let handle = args[0];
            let heap = ctx.shared.borrow().heap.same();
            let Some(mut m) = heap.moveable(handle) else {
                if name == "GlobalUnlock" {
                    return ok(1);
                }
                set_error(ctx, ERROR_NOT_LOCKED);
                return ok(0);
            };
            if m.lock == 0 {
                set_error(ctx, ERROR_NOT_LOCKED);
                return ok(0);
            }
            m.lock -= 1;
            heap.set_moveable(handle, m);
            write_handle_slot(memory, handle, m); // guard: values (a moveable handle of OTW's heap, below 4 GiB)
            if m.lock == 0 {
                set_error(ctx, 0);
            }
            ok((m.lock != 0) as u32)
        }
        // The lock count, GMEM_DISCARDABLE (LMEM_DISCARDABLE),
        // GMEM_DISCARDED and GMEM_DDESHARE of a moveable block; 0 for a
        // fixed one.
        "LocalFlags" | "GlobalFlags" => {
            let Some(m) = ctx.shared.borrow().heap.moveable(args[0]) else { return ok(0) };
            let mut flags = u32::from(m.lock);
            if m.discardable {
                flags |= if name == "GlobalFlags" { GMEM_DISCARDABLE } else { LMEM_DISCARDABLE };
            }
            if m.data == 0 {
                flags |= GMEM_DISCARDED;
            }
            if m.ddeshare && name == "GlobalFlags" {
                flags |= GMEM_DDESHARE;
            }
            ok(flags)
        }
        // The handle of the block at a pointer: a moveable block's for its
        // data, a fixed block's (its own) for it (or a pointer into it).
        "GlobalHandle" | "LocalHandle" => {
            // (The heap's blocks are all below 4 GiB: a pointer above is in
            // none of them, though its low half may be in one, #2028.)
            let pointer = heap_arg(ctx, args, 0);
            if pointer == 0 {
                set_error(ctx, 87);
                return ok(0);
            }
            let heap = ctx.shared.borrow().heap.same();
            if heap.moveable(pointer).is_some() {
                return ok(pointer);
            }
            match heap.block_containing(pointer) {
                Some(block) => ok(heap.moveable_of_data(block).unwrap_or(block)),
                None => {
                    set_error(ctx, ERROR_INVALID_HANDLE);
                    ok(0)
                }
            }
        }
        "GlobalCompact" => ok(0x0100_0000),
        "HeapFree" => {
            let address = heap_arg(ctx, args, 2);
            let heap = ctx.shared.borrow().heap.same();
            // (A moveable block's data is not a block of the heap's on
            // Windows: GlobalFree of its handle frees it.)
            // (A block `malloc` gave is one of this heap's, on Windows
            // too: `crt_pool`, #3028.)
            if address != 0 && heap.moveable_of_data(address).is_none() {
                crate::win32::crt_pool::free(ctx, memory, address);
            }
            ok(1)
        }
        // NULL once freed; the handle back, with ERROR_INVALID_HANDLE,
        // for what is no block (a moveable block's data among them).
        "LocalFree" | "GlobalFree" => {
            let handle = args[0];
            crate::win32::crt_pool::settle(ctx, memory, handle);
            if handle == 0 || ctx.shared.borrow().heap.global_free(handle) {
                return ok(0);
            }
            set_error(ctx, ERROR_INVALID_HANDLE);
            ok(handle)
        }
        // The size the block was asked for, as Windows answers (not the 16
        // bytes the heap rounds it to: CreateStreamOnHGlobal makes its
        // stream this long, #656). HeapSize of what is no block is
        // (SIZE_T)-1; GlobalSize of one, or of a discarded block, 0.
        "HeapSize" => ok(crate::win32::crt_pool::size_of(ctx, memory, heap_arg(ctx, args, 2)).unwrap_or(u32::MAX)),
        "LocalSize" | "GlobalSize" => {
            let handle = args[0];
            let heap = ctx.shared.borrow().heap.same();
            if let Some(m) = heap.moveable(handle) {
                return ok(if m.data == 0 { 0 } else { heap.size_of(m.data).unwrap_or(0) });
            }
            // (A moveable block's data answers too, as Windows 95 lets
            // it, not only its handle.)
            match heap.size_of(handle) {
                Some(size) => ok(size),
                None => {
                    set_error(ctx, ERROR_INVALID_HANDLE);
                    ok(0)
                }
            }
        }
        "LocalReAlloc" | "GlobalReAlloc" => {
            ok(global_realloc(ctx, memory, name == "GlobalReAlloc", heap_arg(ctx, args, 0), args[1], args[2]))
        }
        "HeapReAlloc" => {
            // (HEAP_ZERO_MEMORY and HEAP_REALLOC_IN_PLACE_ONLY.)
            let (handle, size, zero, in_place) = (heap_arg(ctx, args, 2), args[3], args[1] & 0x8 != 0, args[1] & 0x10 != 0);
            crate::win32::crt_pool::settle(ctx, memory, handle);
            match resize_block(ctx, memory, handle, size, zero, !in_place) {
                Some(address) => ok(address),
                None => {
                    set_error(ctx, 8);
                    ok(0)
                }
            }
        }

        // ── Modules ──
        "GetModuleHandleA" => {
            if whole(ctx, args, 0) == 0 {
                return ok(ctx.image_base);
            }
            let requested =
                String::from_utf8_lossy(&crt::read_path_at(ctx, memory, whole(ctx, args, 0))).to_lowercase();
            // A side-by-side assembly's DLL is another module than one of
            // the same name found the usual way (`sxs`).
            let private = crate::win32::sxs::dll(ctx, memory.current_thread(), &requested);
            if private.is_some() || crate::win32::module::has_root(&requested) {
                let path = match &private {
                    Some(path) => path.as_bytes().to_vec(),
                    None => crate::win32::module::clean_path(ctx, &crate::win32::module::with_dll_ext(&requested)),
                };
                let found = ctx.modules.borrow().iter().find(|m| m.path.eq_ignore_ascii_case(&path) && (private.is_some() || m.private)).map(|m| m.image_base);
                if found.is_none() && private.is_some() {
                    set_error(ctx, 126);
                }
                if found.is_some() || private.is_some() {
                    return ok(found.unwrap_or(0));
                }
            }
            // A full path names the module by its file name (hostfxr pins
            // itself by its path).
            let file = crate::win32::module::file_name(&requested);
            let has_ext = file.contains('.');
            // (One without a name is what an unloaded DLL left: `unload`.)
            let found = ctx.modules.borrow().iter().filter(|m| !m.name.is_empty() && !m.private).find(|m| {
                let n = m.name.rsplit(['\\', '/']).next().unwrap_or(&m.name);
                otw_fs::filesystem::same_name(n, &file)
            }).map(|m| m.image_base);
            // An API set (api-ms-win-core-synch-l1-2-0.dll, which Rust's
            // parking_lot asks for) is always there: it is its host DLL.
            let api_set = || {
                let set = file.starts_with("api-ms-win-") || file.eq_ignore_ascii_case("kernelbase.dll");
                set.then(|| api_set_module(&file)).flatten().and_then(|host| process_module_handle(ctx, host))
            };
            match found {
                Some(base) => ok(base),
                None => match (has_ext && !crate::win32::modrefs::hidden(ctx, &file)).then(|| process_module_handle(ctx, &file).or_else(api_set)).flatten() {
                    Some(handle) => {
                        if matches!(crate::kernel::memory::system_handle32_of(handle, ctx.shared.borrow().large_address_aware), crate::kernel::memory::NTDLL_HANDLE | crate::kernel::memory::KERNEL32_HANDLE64 | crate::kernel::memory::KERNEL32_HANDLE32) {
                            crate::win32::nt::ntdll_exports(ctx, memory);
                        }
                        ok(handle)
                    }
                    None => {
                        set_error(ctx, 126);
                        ok(0)
                    }
                },
            }
        }
        "LoadLibraryA" | "LoadLibraryExA" => {
            let requested = String::from_utf8_lossy(&crt::read_path_at(ctx, memory, whole(ctx, args, 0))).into_owned();
            let flags = if name == "LoadLibraryExA" { args[2] } else { 0 };
            match crate::win32::module::load_library(ctx, memory, &requested, flags) {
                Ok(handle) => {
                    if matches!(crate::kernel::memory::system_handle32_of(handle, ctx.shared.borrow().large_address_aware), crate::kernel::memory::NTDLL_HANDLE | crate::kernel::memory::KERNEL32_HANDLE64 | crate::kernel::memory::KERNEL32_HANDLE32) {
                        crate::win32::nt::ntdll_exports(ctx, memory);
                    }
                    ok(handle)
                }
                Err(error) => {
                    if std::env::var_os("OTW_TRACE_MODULES").is_some() {
                        eprintln!("[module] {requested}: error {error}");
                    }
                    set_error(ctx, error);
                    ok(0)
                }
            }
        }
        "GetModuleFileNameA" => {
            if crate::win32::unload::was_unloaded(ctx, args[0]) {
                set_error(ctx, 126); // ERROR_MOD_NOT_FOUND
                return ok(0);
            }
            let path = crt::path_out(ctx, memory, &module_path(ctx, args[0]));
            let (bytes, length, truncated) = module_file_name(&path, args[2]);
            if !bytes.is_empty() {
                let _ = memory.write_bytes_at(whole(ctx, args, 1), &bytes);
            }
            if truncated {
                set_error(ctx, 122); // ERROR_INSUFFICIENT_BUFFER
            }
            ok(length)
        }

        // ── Resources ──
        // (FindResource and FindResourceEx: `resenum`, #2450.)
        "LoadResource" => ok(args[1]),
        "LockResource" => ok(args[0]),
        "FreeResource" => ok(0),
        "SizeofResource" => ok(ctx
            .shared
            .borrow()
            .resource_sizes
            .get(&args[1])
            .copied()
            .unwrap_or(0)),

        // ── Atoms ──
        "GlobalAddAtomA" | "AddAtomA" | "GlobalFindAtomA" | "FindAtomA" => {
            // (An integer atom by the whole pointer: a 64-bit program's
            // text may be above 4 GiB with a low half under 0x10000.)
            let at = whole(ctx, args, 0);
            if at < 0x10000 {
                return ok(at as u32);
            }
            let text = String::from_utf8_lossy(&crate::win32::read_cstr_at(memory, at)).into_owned();
            if let Some(number) = text.strip_prefix('#').and_then(|n| n.parse::<u32>().ok()) {
                return ok(number);
            }
            let mut shared = ctx.shared.borrow_mut();
            let position = shared
                .global_atoms
                .iter()
                .position(|a| a.eq_ignore_ascii_case(&text));
            match position {
                Some(index) => ok(0xC000 + index as u32),
                None if name.contains("Find") => ok(0),
                None => {
                    shared.global_atoms.push(text);
                    ok(0xC000 + shared.global_atoms.len() as u32 - 1)
                }
            }
        }
        "GlobalGetAtomNameA" | "GetAtomNameA" => {
            let atom = args[0];
            let text = if atom < 0xC000 {
                Some(format!("#{atom}"))
            } else {
                ctx.shared
                    .borrow()
                    .global_atoms
                    .get((atom - 0xC000) as usize)
                    .cloned()
            };
            match text {
                Some(text) => {
                    let mut bytes = text.into_bytes();
                    bytes.truncate(args[2].saturating_sub(1) as usize);
                    let _ = crate::win32::write_cstr_at(memory, whole(ctx, args, 1), &bytes);
                    ok(bytes.len() as u32)
                }
                None => ok(0),
            }
        }
        "GlobalDeleteAtom" | "DeleteAtom" => ok(0),

        // ── Files ──
        "CreateFileA" => {
            let path = crt::defined_path(crt::read_path_at(ctx, memory, whole(ctx, args, 0)));
            // (A DLL OTW provides has a file to open, #2349.)
            crate::win32::system_files::provide(ctx, &path);
            let access = args[1];
            let disposition = args[4];
            // A file on a share (#479).
            if let Some(handle) = crate::win32::netfs::create_file(ctx, &path, access, disposition) {
                return ok(handle);
            }
            let (read, write, append) = file_access(access);
            // TRUNCATE_EXISTING with no right to write: a bad parameter,
            // the file untouched (`attr1242.c`).
            if disposition == 5 && !write {
                set_error(ctx, ERROR_INVALID_PARAMETER);
                return ok(INVALID);
            }
            let (create, truncate, must_not_exist) = match disposition {
                1 => (true, false, true),
                2 => (true, true, false),
                3 => (false, false, false),
                4 => (true, false, false),
                5 => (false, true, false),
                _ => (false, false, false),
            };
            let op = if write || create || truncate { FileOp::Write } else { FileOp::Read };
            // FILE_FLAG_DELETE_ON_CLOSE: the open deletes, whatever access
            // it asks (#1241).
            let delete_on_close = args[5] & FILE_FLAG_DELETE_ON_CLOSE != 0;
            let (uses, share) = (crate::win32::shares::uses(access) | if delete_on_close { crate::win32::shares::FILE_SHARE_DELETE } else { 0 }, args[2]);
            // Found, checked and read (whole, on the bare-metal kernel)
            // without the process's lock (`slow`); the handle is made
            // with it, below.
            enum Failed {
                Resolve(u32),
                Missing,
                Sharing(u32),
                Open(u32),
            }
            let paths = crt::Paths::of(ctx);
            let null_device = crt::is_null_device(&path);
            let current_folder = crate::win32::file_errors::is_current(ctx, &path);
            let new_security = (create && !null_device).then(|| crate::win32::security::api::NewSecurity::read(ctx, memory, whole(ctx, args, 3)));
            let opened = crate::win32::slow::io(ctx, || {
                // Opening one that is there: not there is "not found"
                // whatever the caller's rights (#162).
                // A file OTW only shows on the drive (a font of its set),
                // opened with a right to change it beside its data (its
                // times and attributes, to delete it): the drive's own
                // copy, as for a write (#892).
                let op = if op == FileOp::Read && access & crt::CHANGING_RIGHTS != 0 && crt::shows_only(&paths.absolute(&path)) { FileOp::Write } else { op };
                // (A system DLL OTW provides is not opened to change, #2406.)
                let op = crate::win32::system_files::open_op(&paths.absolute(&path), op, access, write, disposition);
                let resolve = || if create && op != FileOp::Read { paths.resolve(&path, op) } else { paths.resolve_existing(&path, op) };
                // Emptied as it is opened (CREATE_ALWAYS,
                // TRUNCATE_EXISTING): a file a drive only shows is not
                // copied first (#933).
                let host = if truncate { crt::replacing_whole(resolve) } else { resolve() }.map_err(Failed::Resolve)?;
                // FILE_FLAG_OPEN_REPARSE_POINT on a link: the link itself,
                // there whether its target is or not (#1680).
                let own = (args[5] & crate::win32::ntfile::symlink::FILE_FLAG_OPEN_REPARSE_POINT != 0 && matches!(disposition, 3 | 4))
                    .then(|| crate::win32::ntfile::symlink::own(&host))
                    .flatten();
                // What is there says why not (#2333): a name below a file,
                // a file named as a folder, a folder to be emptied.
                if let Some(code) = (!null_device && own.is_none()).then(|| crate::win32::file_errors::create_file(&path, &host, disposition, args[5])).flatten() {
                    return Err(Failed::Open(code));
                }
                let made = create && !host.exists() && own.is_none();
                if std::env::var_os("OTW_TRACE_FILES").is_some() {
                    eprintln!("[file] CreateFile {:?} access {access:#x} disposition {disposition} -> {:?}", String::from_utf8_lossy(&path), host);
                }
                // (NUL is there to open, and shared by any: `std1209.c`.)
                if !create && !host.exists() && !null_device && own.is_none() {
                    return Err(Failed::Missing);
                }
                // A folder only with FILE_FLAG_BACKUP_SEMANTICS, else
                // ERROR_ACCESS_DENIED (`empty1915.c`, #1915).
                if !null_device && host.is_dir() && args[5] & 0x0200_0000 == 0 {
                    return Err(Failed::Open(5));
                }
                // Share modes (`shares`): checked before the file is
                // touched (an open that truncates must not, if it may not
                // open).
                // (A folder only when it is to be deleted: on close, or by
                // a disposition its handle's DELETE access may set, as
                // Rust's std::fs::remove_dir_all deletes it, #1819.)
                let deleting = delete_on_close || uses & crate::win32::shares::FILE_SHARE_DELETE != 0;
                // (The current folder is held open, its deletion not
                // shared: #2333.)
                if deleting && current_folder {
                    return Err(Failed::Sharing(32));
                }
                let share_key = ((!host.is_dir() || deleting) && !null_device).then(|| host.to_string_lossy().into_owned());
                if let Some(key) = &share_key {
                    // (CREATE_NEW: taken, however its file is in use; but
                    // one being deleted refuses every open.)
                    if must_not_exist && host.exists() && !crate::win32::shares::with(|s| s.is_pending(key)) {
                        return Err(Failed::Open(80));
                    }
                    crate::win32::shares::with(|s| {
                        // (Emptying it writes it, whatever the access.)
                        s.check(key, uses | if truncate { crate::win32::shares::FILE_SHARE_WRITE } else { 0 }, share)?;
                        // A running program's or a loaded DLL's file
                        // (#2451).
                        s.may_write(key, crate::win32::shares::loaded::writes_data(access), truncate)
                    })
                    .map_err(Failed::Sharing)?;
                    if delete_on_close {
                        crate::win32::shares::with(|s| s.may_remove(key, crate::win32::shares::loaded::Removal::OnClose)).map_err(Failed::Open)?;
                    }
                }
                // A read-only file cannot be deleted on close, nor made
                // read-only so, nor a folder opened without
                // FILE_FLAG_BACKUP_SEMANTICS (`delete1241.c`).
                let refused = || (host.exists() && crate::win32::fileattr::read_only(&host)) || (made && args[5] & 1 != 0) || (host.is_dir() && args[5] & 0x0200_0000 == 0);
                if delete_on_close && refused() {
                    return Err(Failed::Open(5));
                }
                // The attributes a file made or emptied is left with: the
                // ones dwFlagsAndAttributes gives, and archive; a hidden or
                // system file CREATE_ALWAYS may not replace without them
                // (`attr1242.c`, `fileattr::created`). (Not a folder's,
                // which no disposition makes or empties.)
                let attributes = if null_device || !(made || truncate) || host.is_dir() {
                    None
                } else {
                    let there = if made { None } else { crate::win32::fileattr::of_path(&host) };
                    Some(crate::win32::fileattr::created(args[5], there, disposition == 2).map_err(Failed::Open)?)
                };
                let file = if null_device {
                    None
                } else if own.is_some() {
                    Some(crate::win32::ntfile::symlink::open_own(&host).map_err(Failed::Open)?)
                } else {
                    if truncate {
                        // (After the checks above: a call they refuse
                        // leaves the drive showing the host's file.)
                        crt::replace_shown(&host);
                    }
                    // A new file's DACL, label and owner are settled to
                    // the journal before the file is made (#530, #3067).
                    let covered = made && !null_device && !host.exists() && host.parent().is_none_or(|up| up.is_dir());
                    if covered {
                        if let Some(security) = &new_security {
                            security.apply_to_host(&host);
                        }
                    }
                    let opened = crt::open_host_with(&host, read, write || create || truncate, create, truncate, must_not_exist, append);
                    if opened.is_err() && covered && !host.exists() {
                        crt::note_deleted(&host);
                    }
                    Some(opened.map_err(Failed::Open)?)
                };
                // (Once open: the handle that made a read-only file still
                // writes it.)
                if let Some(attributes) = attributes {
                    let _ = crate::win32::fileattr::set(&host, attributes);
                }
                Ok((share_key, file, made, !null_device && host.is_dir()))
            });
            let opened = match opened {
                Ok((share_key, file, made, folder)) => {
                    let handle = file.map_or_else(|| crt::register_null_device(ctx), |file| crt::register_file(ctx, file));
                    // (A folder opened to write, held to read: #1854.)
                    if let Ok(handle) = handle {
                        crt::keep_folder_access(ctx, handle, folder, write);
                    }
                    handle.map(|handle| (share_key, handle, made))
                }
                Err(Failed::Resolve(code)) => {
                    // A sandboxed process: its broker may open it for it
                    // (through its interception of NtCreateFile).
                    let text = String::from_utf8_lossy(&path).into_owned();
                    if let Some(handle) = (code == 5).then(|| crate::win32::ntfile::brokered_open(ctx, memory, &text, access, args[2], disposition, args[5])).flatten() {
                        set_error(ctx, 0);
                        return ok(handle);
                    }
                    set_error(ctx, code);
                    return ok(INVALID);
                }
                Err(Failed::Missing) => {
                    trace_io_path(&path, format_args!("not opened (access {access:#x}, disposition {disposition}): not found"));
                    set_error(ctx, 2);
                    return ok(INVALID);
                }
                Err(Failed::Sharing(code)) => {
                    trace_io_path(&path, format_args!("not opened (access {access:#x}, share {share:#x}): sharing violation"));
                    set_error(ctx, code);
                    return ok(INVALID);
                }
                Err(Failed::Open(code)) => Err(code),
            };
            match opened {
                Ok((share_key, handle, made)) => {
                    if let Some(key) = &share_key {
                        let pid = ctx.shared.borrow().pid;
                        if let Err(code) = crate::win32::shares::with(|s| s.open_with(key, (pid, handle), uses, share, delete_on_close)) {
                            // Another thread opened it in between.
                            crt::close_file(ctx, handle);
                            set_error(ctx, code);
                            return ok(INVALID);
                        }
                    }
                    // (NUL keeps the device's name: it is no file.)
                    if !null_device {
                        ctx.shared.borrow_mut().file_paths.insert(handle, path);
                        // The handle's access: what ReadFile and WriteFile
                        // through it and its copies may do (#1400).
                        let granted = crate::win32::sync::access::on_open_file(access);
                        crate::win32::sync::access::set_file(ctx, handle, Some(granted));
                    }
                    // Inheritable when its SECURITY_ATTRIBUTES says (#298).
                    crate::win32::spawn::set_own_inheritable(ctx, handle, crate::win32::sync::inherits(memory, whole(ctx, args, 3)));
                    // FILE_FLAG_OVERLAPPED: its reads and writes pend (#1206).
                    if !null_device {
                        set_overlapped_file(ctx, handle, args[5] & 0x4000_0000 != 0);
                    } else {
                        // (NUL without it is refused a completion port,
                        // #1251.)
                        set_synchronous_nul(ctx, handle, args[5] & 0x4000_0000 == 0);
                    }
                    // Its flags as FileModeInformation's bits (#1599).
                    crate::win32::ntfile::query::note_mode(ctx, handle, Some(crate::win32::ntfile::query::mode_of_flags(args[5])));
                    trace_io(ctx, handle, format_args!("opened (access {access:#x}, share {share:#x}, disposition {disposition}, size {:?})", crt::file_size(ctx, handle)));
                    // CREATE_ALWAYS and OPEN_ALWAYS on a file that was
                    // there: ERROR_ALREADY_EXISTS (`delete1241.c`).
                    set_error(ctx, if !made && !null_device && matches!(disposition, 2 | 4) { 183 } else { 0 });
                    ok(handle)
                }
                Err(code) => {
                    trace_io_path(&path, format_args!("not opened (access {access:#x}, disposition {disposition}): error {code}"));
                    set_error(ctx, code);
                    ok(INVALID)
                }
            }
        }
        "_lopen" | "_lcreat" => {
            let path = crt::read_path_at(ctx, memory, whole(ctx, args, 0));
            let result = if name == "_lcreat" {
                crt::open_file(ctx, &path, true, true, true, true, false)
            } else {
                let mode = args[1] & 3;
                crt::open_file(ctx, &path, mode != 1, mode != 0, false, false, false)
            };
            match result {
                Ok(handle) => {
                    ctx.shared.borrow_mut().file_paths.insert(handle, path);
                    ok(handle)
                }
                Err(code) => {
                    set_error(ctx, code);
                    ok(INVALID)
                }
            }
        }
        "CloseHandle" | "_lclose" => {
            trace_io(ctx, args[0], format_args!("closed"));
            // An event, mutex, semaphore, timer, thread or process handle
            // of this process's (#305).
            if name == "CloseHandle" && crate::win32::sync::close(ctx, args[0]) {
                ctx.shared.borrow_mut().own_inheritable.remove(&args[0]);
                return ok(1);
            }
            let pid = ctx.shared.borrow().pid;
            crate::win32::locks::with(|locks| locks.release(pid, Some(args[0])));
            crate::win32::shares::release(pid, Some(args[0]));
            crate::win32::registry::transaction_closed(pid, args[0]);
            if name == "CloseHandle"
                && (crate::win32::keyed::close(ctx, args[0])
                    || crate::win32::procs::api::close_snapshot(ctx, args[0])
                    || ctx.shared.borrow_mut().nt6.pipe_fs.remove(&args[0])
                    // A power request (#2197).
                    || crate::win32::nt6::powerreq::close(ctx, args[0]))
            {
                // A keyed event's, a toolhelp snapshot's or the named
                // pipe file system's handle (#335, #2152); its value goes
                // back (#1490).
                crate::win32::handle_values::closed(ctx, args[0]);
                return ok(1);
            }
            if name == "CloseHandle" && crate::win32::registry::close_key(args[0]) {
                // An open registry key (a copy DuplicateHandle made, #329).
                return ok(1);
            }
            if name == "CloseHandle" && ctx.shared.borrow().file_mappings.contains_key(&args[0]) {
                // A file's mapping: the handle is no handle from now on
                // (GetHandleInformation, DuplicateHandle and CloseHandle
                // fail with ERROR_INVALID_HANDLE); its views stay, holding
                // its section, and what they wrote goes to the file
                // (#1369, #1463). A paging-file mapping DuplicateHandle
                // gave as its own copy closes with its last value.
                let copy = {
                    let mut shared = ctx.shared.borrow_mut();
                    match shared.section_copies.get_mut(&args[0]) {
                        Some(n) => {
                            *n -= 1;
                            if *n <= 1 {
                                shared.section_copies.remove(&args[0]);
                            }
                            true
                        }
                        None => false,
                    }
                };
                if !copy {
                    crate::win32::xp::forget_mapping(ctx, memory, args[0]);
                    ctx.shared.borrow_mut().section_bytes.remove(&args[0]);
                }
                return ok(1);
            }
            // A file's mapping: what its views wrote, to the file (#1369).
            crate::win32::mapped_file::closed(ctx, memory, args[0]);
            {
                let mut shared = ctx.shared.borrow_mut();
                shared.file_paths.remove(&args[0]);
                shared.file_access.remove(&args[0]);
                shared.own_inheritable.remove(&args[0]);
                // A folder's listing NtQueryDirectoryFile was going through.
                shared.finds.remove(&args[0]);
            }
            let closed = crt::close_file(ctx, args[0]);
            if !closed && name == "CloseHandle" && crate::win32::sync::was_closed(ctx, args[0]) {
                // Closed before (#305).
                set_error(ctx, 6); // ERROR_INVALID_HANDLE
                return ok(0);
            }
            ok(if name == "_lclose" {
                if closed {
                    0
                } else {
                    INVALID
                }
            } else {
                1
            })
        }
        "ReadFile" | "_lread" => {
            // The OVERLAPPED whole (#1961).
            let overlapped = if name == "ReadFile" { crate::win32::x64::whole_arg(ctx, args, 4) } else { 0 };
            // The buffer and the count whole: a 64-bit program's may be
            // above 4 GiB (#1919).
            let (buffer, read_at) = (crate::win32::x64::whole_arg(ctx, args, 1), crate::win32::x64::whole_arg(ctx, args, 3));
            // A FILE_FLAG_OVERLAPPED handle: every read with an OVERLAPPED
            // pends; one without is refused (#1206).
            let pending = name == "ReadFile" && is_overlapped_file(ctx, args[0]);
            if pending && overlapped == 0 {
                if read_at != 0 {
                    let _ = memory.write_u32_at(read_at, 0);
                }
                set_error(ctx, ERROR_INVALID_PARAMETER);
                return ok(0);
            }
            // No bytes leave the position where it was, an OVERLAPPED's
            // offset aside (lock1179.c, #1179).
            let before = if overlapped != 0 { crt::seek_file(ctx, args[0], 0, 1) } else { None };
            let kept = if pending { before } else { None };
            if args[2] != 0 {
                seek_to_overlapped(ctx, memory, args[0], overlapped);
            }
            // Where the read is: the call's own offset, whatever another
            // thread does to the handle's position from here on (#2968).
            let taken = if args[2] != 0 { transfer_at(ctx, memory, args[0], overlapped) } else { None };
            crate::win32::interleave::point("ReadFile: offset taken");
            if crate::win32::nt::io_blocked_at(ctx, args[0], taken, u64::from(args[2]), false) {
                // Another handle's exclusive lock is on the range (#1126).
                if pending {
                    // (A packet for its port too, #1238.)
                    finish_pending_read(ctx, memory, args[0], overlapped, STATUS_FILE_LOCK_CONFLICT, 0);
                    post_file_packet(ctx, memory, args[0], overlapped, 0, false);
                    return ok(pend(ctx, memory, args[0], read_at, kept));
                }
                if name == "ReadFile" && read_at != 0 {
                    let _ = memory.write_u32_at(read_at, 0);
                }
                set_error(ctx, crate::win32::locks::ERROR_LOCK_VIOLATION);
                return ok(if name == "ReadFile" { 0 } else { INVALID });
            }
            let at = taken.or_else(|| crt::seek_file(ctx, args[0], 0, 1));
            if let Some(at) = at {
                // What a view of the file wrote there is read (#1369).
                crate::win32::mapped_file::before_io(ctx, memory, args[0], at, u64::from(args[2]));
            }
            // (From the call's offset in the read's own step: the read
            // may run without the process's lock, #1825.)
            let bytes = crt::read_file_at(ctx, memory, args[0], args[2] as usize, taken);
            trace_io(ctx, args[0], format_args!("read {} at {at:?}: {:?}", args[2], bytes.as_ref().map(Vec::len)));
            // An OVERLAPPED read of some bytes that starts at or past the
            // end of a file fails with ERROR_HANDLE_EOF, and the OVERLAPPED
            // says STATUS_END_OF_FILE (without one: TRUE with no bytes)
            // (eof1191.c, #1191).
            let at_the_end = overlapped != 0
                && args[2] != 0
                && bytes.as_ref().is_some_and(Vec::is_empty)
                && ctx.shared.borrow().files.contains_key(&args[0]);
            if at_the_end {
                // A handle that has moved bytes stays where it was.
                if let Some(before) = before.filter(|_| moved_bytes(ctx, args[0])) {
                    crt::seek_file(ctx, args[0], before as i64, 0);
                }
                if read_at != 0 {
                    let _ = memory.write_u32_at(read_at, 0);
                }
                if pending {
                    finish_pending_read(ctx, memory, args[0], overlapped, STATUS_END_OF_FILE, 0);
                    post_file_packet(ctx, memory, args[0], overlapped, 0, false);
                    return ok(pend(ctx, memory, args[0], read_at, kept));
                }
                finish_overlapped_as(ctx, memory, overlapped, STATUS_END_OF_FILE, 0);
                set_error(ctx, ERROR_HANDLE_EOF);
                return ok(0);
            }
            if let Some(bytes) = &bytes {
                note_moved_bytes(ctx, args[0], bytes.len());
                if pending {
                    let _ = memory.write_bytes_at(buffer, bytes);
                    finish_pending_read(ctx, memory, args[0], overlapped, 0, bytes.len() as u32);
                    post_file_packet(ctx, memory, args[0], overlapped, bytes.len() as u32, false);
                    return ok(pend(ctx, memory, args[0], read_at, kept));
                }
                finish_overlapped(ctx, memory, overlapped, bytes.len() as u32);
            }
            match bytes {
                Some(bytes) => {
                    let _ = memory.write_bytes_at(buffer, &bytes);
                    if name == "ReadFile" {
                        if read_at != 0 {
                            let _ = memory.write_u32_at(read_at, bytes.len() as u32);
                        }
                        ok(1)
                    } else {
                        ok(bytes.len() as u32)
                    }
                }
                None => {
                    if name == "ReadFile" && read_at != 0 {
                        let _ = memory.write_u32_at(read_at, 0); // (#2495)
                    }
                    set_error(ctx, 6);
                    ok(if name == "ReadFile" { 0 } else { INVALID })
                }
            }
        }
        // _lwrite of no bytes ends the file where its pointer is (as
        // _hwrite does): Windows 95 Notepad saves over a longer file by
        // OpenFile (no OF_CREATE), _lwrite of the text, then _lwrite of 0.
        "_lwrite" if args[2] == 0 => {
            let ended = dispatch(ctx, memory, "SetEndOfFile", &[args[0]]).map_or(0, |r| r.value); // guard: own call (a handle, one argument of three)
            ok(if ended != 0 { 0 } else { u32::MAX })
        }
        "WriteFile" | "_lwrite" => {
            // The buffer and the count whole: a 64-bit program's may be
            // above 4 GiB (#1919).
            let written_at = crate::win32::x64::whole_arg(ctx, args, 3);
            let Some(bytes) = memory.read_bytes_at(crate::win32::x64::whole_arg(ctx, args, 1), args[2] as usize) else {
                return ok(0);
            };
            // The OVERLAPPED whole (#1961).
            let overlapped = if name == "WriteFile" { crate::win32::x64::whole_arg(ctx, args, 4) } else { 0 };
            // A FILE_FLAG_OVERLAPPED handle: a write with an OVERLAPPED
            // is done in the call (it does not pend as a read does) and
            // leaves the position; one without is refused (eof1191.c,
            // #1206).
            let overlapped_file = name == "WriteFile" && is_overlapped_file(ctx, args[0]);
            if overlapped_file && overlapped == 0 {
                if written_at != 0 {
                    let _ = memory.write_u32_at(written_at, 0);
                }
                set_error(ctx, ERROR_INVALID_PARAMETER);
                return ok(0);
            }
            let kept = if overlapped_file { crt::seek_file(ctx, args[0], 0, 1) } else { None };
            if !bytes.is_empty() {
                seek_to_overlapped(ctx, memory, args[0], overlapped);
            }
            // Where the write is: the call's own offset, whatever another
            // thread does to the handle's position from here on (#2968).
            let taken = if bytes.is_empty() { None } else { transfer_at(ctx, memory, args[0], overlapped) };
            crate::win32::interleave::point("WriteFile: offset taken");
            trace_io(ctx, args[0], format_args!("write {} at {:?}", bytes.len(), taken.or_else(|| crt::seek_file(ctx, args[0], 0, 1))));
            if crate::win32::nt::io_blocked_at(ctx, args[0], taken, bytes.len() as u64, true) {
                // A lock is on the range: another handle's, or a shared
                // one (this handle's own too) (#1126). A handle that
                // appends was refused at the end of the file, and is left
                // there (#1179).
                if crt::appends(ctx, args[0]) {
                    crt::seek_file(ctx, args[0], 0, 2);
                }
                if name == "WriteFile" && written_at != 0 {
                    let _ = memory.write_u32_at(written_at, 0);
                }
                // Refused at once on a FILE_FLAG_OVERLAPPED handle: the
                // OVERLAPPED keeps the STATUS_PENDING the call put in
                // Internal, and its event is not set (#1206).
                if overlapped_file {
                    keep_position(ctx, args[0], kept);
                    let _ = memory.write_ptr_at(overlapped, STATUS_PENDING);
                }
                set_error(ctx, crate::win32::locks::ERROR_LOCK_VIOLATION);
                return ok(if name == "WriteFile" { 0 } else { INVALID });
            }
            // (ERROR_DISK_FULL, when the drive had no room, #1834.)
            let mut refused = 0;
            let written = if (args[0] as i32) <= -10 && (args[0] as i32) >= -12 {
                use std::io::Write;
                let mut stdout = std::io::stdout().lock();
                let _ = stdout.write_all(&bytes);
                let _ = stdout.flush();
                Some(bytes.len())
            } else {
                // The views of the file meet the write (#1369): what they
                // wrote there goes first, what it wrote is in them after.
                let views = crate::win32::mapped_file::has_views(ctx);
                if views {
                    let at = if crt::appends(ctx, args[0]) { crt::file_size(ctx, args[0]) } else { taken.or_else(|| crt::seek_file(ctx, args[0], 0, 1)) };
                    if let Some(at) = at {
                        crate::win32::mapped_file::before_io(ctx, memory, args[0], at, bytes.len() as u64);
                    }
                }
                // (At the call's offset in the write's own step, #1825.)
                let written = crt::write_file_at(ctx, memory, args[0], &bytes, taken).map_err(|code| refused = code).ok();
                if let Some(count) = written.filter(|_| views) {
                    let started = match taken.filter(|_| !crt::appends(ctx, args[0])) {
                        Some(at) => at,
                        None => crt::seek_file(ctx, args[0], 0, 1).unwrap_or(0).saturating_sub(count as u64),
                    };
                    crate::win32::mapped_file::after_write(ctx, memory, args[0], started, &bytes[..count]);
                }
                written
            };
            if let Some(count) = written {
                note_moved_bytes(ctx, args[0], count);
                keep_position(ctx, args[0], kept);
                finish_overlapped(ctx, memory, overlapped, count as u32);
                if overlapped_file {
                    // Done in the call: a packet for its port (#1238).
                    post_file_packet(ctx, memory, args[0], overlapped, count as u32, true);
                }
            }
            match written {
                Some(count) => {
                    if name == "WriteFile" {
                        if written_at != 0 {
                            let _ = memory.write_u32_at(written_at, count as u32);
                        }
                        ok(1)
                    } else {
                        ok(count as u32)
                    }
                }
                None => {
                    if name == "WriteFile" && written_at != 0 {
                        let _ = memory.write_u32_at(written_at, 0); // (#2495)
                    }
                    set_error(ctx, if refused == 112 { 112 } else { 6 });
                    ok(if name == "WriteFile" { 0 } else { INVALID })
                }
            }
        }
        "SetFilePointer" | "_llseek" => {
            // (lpDistanceToMoveHigh whole: a 64-bit program's may be above
            // 4 GiB with a low half of 0, no NULL.)
            let high_at = if name == "SetFilePointer" { whole(ctx, args, 2) } else { 0 };
            let (offset, method) = if name == "_llseek" {
                (args[1] as i32 as i64, args[2])
            } else {
                let high = if high_at != 0 {
                    memory.read_u32_at(high_at).unwrap_or(0) as i32 as i64
                } else {
                    if (args[1] as i32) < 0 {
                        -1
                    } else {
                        0
                    }
                };
                ((high << 32) | args[1] as i64, args[3])
            };
            match crt::seek_file(ctx, args[0], offset, method) {
                Some(position) => {
                    if high_at != 0 {
                        let _ = memory.write_u32_at(high_at, (position >> 32) as u32);
                    }
                    // NO_ERROR: a low part of 0xFFFFFFFF is a position.
                    set_error(ctx, 0);
                    ok(position as u32)
                }
                None => {
                    // A file, sought before its start: ERROR_NEGATIVE_SEEK.
                    // The CRT counts on it: opening a file for text
                    // read/write, it seeks to the end less one to look for
                    // a Ctrl+Z, and only an empty file's
                    // ERROR_NEGATIVE_SEEK lets the open go on.
                    let is_file = ctx.shared.borrow().files.contains_key(&args[0]);
                    set_error(ctx, if is_file { 131 } else { 6 });
                    ok(INVALID)
                }
            }
        }
        "GetFileSize" => match crt::file_size(ctx, args[0]) {
            Some(size) => {
                let high_at = whole(ctx, args, 1);
                if high_at != 0 {
                    let _ = memory.write_u32_at(high_at, (size >> 32) as u32);
                }
                ok(size as u32)
            }
            None => {
                // A console handle has no size: ERROR_INVALID_FUNCTION
                // (`hang2300.c con`, #2300).
                if crate::win32::dlls::registry::console().is_console(ctx, args[0]) {
                    set_error(ctx, 1);
                }
                ok(INVALID)
            }
        },
        "SetEndOfFile" => {
            let position = crt::seek_file(ctx, args[0], 0, 1);
            // A file with a mapping (a view or not) is not made shorter
            // (fmap1369.c, #1369); longer it may be.
            let mapped = crate::win32::mapped_file::is_mapped(ctx, args[0]);
            if mapped && position.zip(crt::file_size(ctx, args[0])).is_some_and(|(position, size)| position < size) {
                set_error(ctx, crate::win32::mapped_file::ERROR_USER_MAPPED_FILE);
                return ok(0);
            }
            let set = {
                let shared = ctx.shared.borrow();
                match (shared.files.get(&args[0]), position) {
                    (Some(file), Some(position)) => file.set_len(position).map_err(|e| e.kind()),
                    _ => Err(std::io::ErrorKind::Other),
                }
            };
            // A size its drive has no room for: refused at the call, the
            // file as it was (ERROR_DISK_FULL, #1828).
            if set == Err(std::io::ErrorKind::StorageFull) {
                set_error(ctx, 112);
            }
            let done = set.is_ok();
            after_handle_write(ctx, args[0]);
            trace_io(ctx, args[0], format_args!("set end at {position:?}: {done}"));
            ok(done as u32)
        }
        // What the file's handles changed is on the disk when it returns
        // (#1833; a handle without the right to write is refused,
        // `crt::flush_file`; a console's, NUL's before, `no_handle::refused`).
        "FlushFileBuffers" => match crt::flush_file(ctx, args[0]) {
            Ok(()) => ok(1),
            Err(code) => {
                set_error(ctx, code);
                ok(0)
            }
        },
        // (file, offset low, high, length low, high): an exclusive lock
        // that does not wait.
        "LockFile" | "UnlockFile" => {
            let start = args[1] as u64 | (args[2] as u64) << 32;
            let length = args[3] as u64 | (args[4] as u64) << 32;
            match crate::win32::nt::lock_range(ctx, args[0], start, length, (name == "LockFile").then_some(true)) {
                Ok(()) => ok(1),
                Err(code) => {
                    set_error(ctx, code);
                    ok(0)
                }
            }
        }
        // (file, &creation, &access, &write): NULL or a zero time leaves
        // one, as FILE_BASIC_INFORMATION's 0 (`time_to_set`, #738).
        "SetFileTime" => {
            let time = |memory: &mut dyn GuestMemory, va: u64| if va == 0 { 0 } else { read_filetime(memory, va) };
            let (created, accessed, written) = (time(memory, whole(ctx, args, 1)), time(memory, whole(ctx, args, 2)), time(memory, whole(ctx, args, 3)));
            match set_handle_times(ctx, args[0], created, accessed, written) {
                Ok(()) => ok(1),
                Err(code) => {
                    set_error(ctx, code);
                    ok(0)
                }
            }
        }
        "GetFileTime" => {
            let metadata = ctx
                .shared
                .borrow()
                .files
                .get(&args[0])
                .and_then(|f| f.metadata().ok());
            let Some(metadata) = metadata else {
                return ok(0);
            };
            let (created, accessed, written) = handle_times(ctx, args[0], &metadata);
            write_filetime(memory, whole(ctx, args, 1), created);
            write_filetime(memory, whole(ctx, args, 2), accessed);
            write_filetime(memory, whole(ctx, args, 3), written);
            ok(1)
        }
        "DuplicateHandle" => {
            // GetCurrentThread's pseudo handle (or a thread's handle): a
            // real handle to that thread, signalled only when it ends. Qt
            // watches the threads it adopts with such handles and frees a
            // thread's data once its handle is signalled (#137); the pseudo
            // handle itself named no object, which every wait took as
            // signalled at once.
            //
            // Every copy is a handle of its own (#300): a process's or
            // thread's names the same one, a file's the same open file;
            // closing it leaves the source as it was. GetCurrentProcess's
            // pseudo handle gives a real handle to this process (how a
            // parent hands a child a handle to wait on it, #299).
            // (handle source process, source, target process, &new, access,
            // inherit, options)
            let me = ctx.shared.borrow().pid;
            if crate::win32::sync::was_closed(ctx, args[1]) {
                // A handle the program closed (#305).
                set_error(ctx, 6); // ERROR_INVALID_HANDLE
                return ok(0);
            }
            let duplicate = if args[1] == 0xFFFF_FFFE {
                crate::win32::sync::new_thread_handle(ctx, memory.current_thread())
            } else if args[1] == u32::MAX {
                crate::win32::sync::open_process(ctx, me)
            } else if let Some(thread) = crate::win32::sync::thread_of_handle(ctx, args[1]) {
                crate::win32::sync::new_thread_handle(ctx, thread)
            } else if let Some(handle) = crate::win32::sync::duplicate_own(ctx, args[1]) {
                handle
            } else if let Some(key) = crate::win32::registry::duplicate_key(args[1]) {
                // An open registry key: the same key opened again (#329).
                key
            } else if let Some(event) = crate::win32::keyed::duplicate(ctx, args[1]) {
                // A keyed event: another handle to it (#335).
                event
            } else if let Some(snapshot) = crate::win32::procs::api::duplicate_snapshot(ctx, args[1]) {
                // A toolhelp snapshot: the same one, read position and
                // all (#335).
                snapshot
            } else if crate::win32::registry::is_transaction(me, args[1]) {
                // A KTM transaction: it lives while either handle is open
                // (#335).
                let Some(copy) = ctx.shared.borrow_mut().alloc_kernel_handle() else { return ok(0) };
                crate::win32::registry::duplicate_transaction(me, args[1], copy);
                copy
            } else if let Some(mapping) = crate::win32::xp::duplicate_mapping(ctx, args[1]) {
                // A file's mapping: a handle of its own, with the access
                // asked for (#1368).
                mapping
            } else if let Some(copy) = crt::duplicate_null(ctx, args[1]) {
                // The NUL device (or a copy of OTW's own output): a handle
                // of its own, which closing one leaves the other (#1894).
                let Ok(copy) = copy else {
                    set_error(ctx, 4); // ERROR_TOO_MANY_OPEN_FILES
                    return ok(0);
                };
                // (The same open device: synchronous or not, and bound to
                // its port, as the source, `eof1191.c share1258`.)
                set_synchronous_nul(ctx, copy, is_synchronous_nul(ctx, args[1]));
                set_bound_nul(ctx, copy, is_bound_nul(ctx, args[1]));
                copy
            } else if ctx.shared.borrow().finds.contains_key(&args[1]) {
                // A FindFirstFile search is no kernel object on Windows
                // (its handle points at the search's own data): it cannot
                // be duplicated (#329).
                set_error(ctx, 6); // ERROR_INVALID_HANDLE
                return ok(0);
            } else {
                // A file's copy has no right its source had not (#1400:
                // `sync::access::on_duplicate_file`).
                let rights = match crate::win32::sync::access::file_of(ctx, args[1]) {
                    Some(source) if ctx.shared.borrow().files.contains_key(&args[1]) => match crate::win32::sync::access::on_duplicate_file(source, args[4], args[6]) {
                        Ok(granted) => Some(granted),
                        Err(error) => {
                            set_error(ctx, error);
                            return ok(0);
                        }
                    },
                    _ => None,
                };
                let mut shared = ctx.shared.borrow_mut();
                // The same host file, not a copy (#1500): the same file
                // object, its position shared.
                let clone = shared.files.get(&args[1]).cloned();
                match clone {
                    Some(file) => {
                        let Some(handle) = shared.alloc_kernel_handle() else { return ok(0) };
                        shared.files.insert(handle, file);
                        if let Some(rights) = rights {
                            shared.file_access.insert(handle, rights);
                        }
                        if let Some(path) = shared.file_paths.get(&args[1]).cloned() {
                            shared.file_paths.insert(handle, path);
                        }
                        crate::win32::shares::with(|shares| shares.duplicate((me, args[1]), (me, handle)));
                        // The same open file: its locks are the copy's
                        // too (#1128).
                        crate::win32::locks::with(|locks| locks.duplicate((me, args[1]), (me, handle)));
                        drop(shared);
                        // And its FILE_FLAG_OVERLAPPED (#1206).
                        set_overlapped_file(ctx, handle, is_overlapped_file(ctx, args[1]));
                        // And the port its open file is bound to (#1238).
                        duplicate_file_port(ctx, args[1], handle);
                        handle
                    }
                    // (Objects of other kinds: the same handle, as before.
                    // A paging-file mapping's is counted: it closes with
                    // its last CloseHandle, #1463.)
                    None => {
                        if shared.file_mappings.contains_key(&args[1]) {
                            *shared.section_copies.entry(args[1]).or_insert(1) += 1;
                        }
                        args[1]
                    }
                }
            };
            if duplicate != args[1] {
                // Inheritable as bInheritHandle says (WiX's Burn hands
                // its copy an inheritable duplicate of its file, #298).
                crate::win32::spawn::set_own_inheritable(ctx, duplicate, args[5] != 0);
                // A process's, thread's or file mapping's keeps the
                // source's access (DUPLICATE_SAME_ACCESS) or the one asked
                // for (#1336, #1368).
                use crate::win32::sync::access;
                if let Some(kind) = access::kind_of(ctx, args[1]) {
                    access::set_of(ctx, kind, duplicate, access::on_duplicate(kind, access::of_kind(ctx, kind, args[1]), args[4], args[6]));
                }
                // (A file's copy: another process's to duplicate out of
                // this one, #1429.)
                crate::win32::ipc::export(ctx, duplicate);
                // DUPLICATE_CLOSE_SOURCE: the source is closed (a file,
                // or since #305 a process's or thread's handle).
                if args[6] & 1 != 0 && args[1] < 0xFFFF_FFFE {
                    let _ = dispatch(ctx, memory, "CloseHandle", &[args[1]]); // guard: own call (a handle, one argument of seven)
                }
            }
            // (The new handle at its whole address: Chromium's is in its
            // heap above 4 GiB.)
            let out = crate::win32::x64::whole_arg(ctx, args, 3);
            if out != 0 {
                let _ = memory.write_ptr_at(out, crate::kernel::syscall::widen(duplicate));
            }
            ok(1)
        }
        "GetFileAttributesA" => {
            let path = crt::read_path_at(ctx, memory, whole(ctx, args, 0));
            // A file's default stream (`name::$DATA`) has the file's
            // attributes; a folder's is denied (#2036).
            let (path, stream) = match crt::default_stream(&path) {
                Some(file) => (file.to_vec(), true),
                None => (path, false),
            };
            if let Some(attributes) = crate::win32::netfs::attributes(ctx, &path) {
                return ok(attributes);
            }
            crate::win32::system_files::provide(ctx, &path); // (#2349)
            if std::env::var_os("OTW_TRACE_FILES").is_some() {
                let found = crt::host_path_in(ctx, &path).is_some_and(|p| p.exists());
                eprintln!("[file] GetFileAttributes {:?}: {}", String::from_utf8_lossy(&path), if found { "found" } else { "missing" });
            }
            let paths = crt::Paths::of(ctx);
            // (A file whose deletion is pending: ERROR_ACCESS_DENIED, #1241.)
            let attributes = |host: std::path::PathBuf| match crate::win32::shares::with(|s| s.is_pending(&host.to_string_lossy())) {
                true => Err(5),
                false if stream && host.is_dir() => Err(5),
                // (A link's own, not its target's: #1680.)
                false => Ok(crate::win32::ntfile::symlink::attributes_of_name(&host)),
            };
            // (A name below a file or in no folder, a file named as a
            // folder: #2333.)
            let named = |host: std::path::PathBuf| crate::win32::file_errors::attributes(&path, &host).map_or(Ok(host), Err);
            match crate::win32::slow::io(ctx, || paths.resolve(&path, FileOp::Read).and_then(named).and_then(attributes)) {
                Ok(Some(attributes)) => ok(attributes),
                Ok(None) => {
                    set_error(ctx, 2);
                    ok(INVALID)
                }
                Err(code) => {
                    // A sandboxed process: its broker may ask for it
                    // (through its interception of NtQueryFullAttributesFile).
                    let text = String::from_utf8_lossy(&path).into_owned();
                    if let Some(found) = (code == 5).then(|| crate::win32::ntfile::brokered_attributes(ctx, memory, &text)).flatten() {
                        set_error(ctx, 0);
                        return ok(found.attributes);
                    }
                    set_error(ctx, code);
                    ok(INVALID)
                }
            }
        }
        // Read-only, hidden, system and archive are kept (`fileattr`,
        // #773); changing them is a change the process must be allowed to
        // make.
        "SetFileAttributesA" => {
            let path = crt::read_path_at(ctx, memory, whole(ctx, args, 0));
            if let Some(done) = crate::win32::netfs::set_file_attributes(ctx, &path, args[1]) {
                return ok(done);
            }
            let paths = crt::Paths::of(ctx);
            let result = crate::win32::slow::io(ctx, || match paths.resolve_existing(&path, FileOp::Write) {
                Ok(host) if host.exists() => crate::win32::fileattr::set(&host, args[1]),
                Ok(_) => Err(2),
                Err(code) => Err(code),
            });
            if std::env::var_os("OTW_TRACE_FILES").is_some() {
                eprintln!("[file] SetFileAttributes {:?} {:#x} -> {result:?}", String::from_utf8_lossy(&path), args[1]);
            }
            match result {
                Ok(()) => ok(1),
                Err(code) => {
                    set_error(ctx, code);
                    ok(0)
                }
            }
        }
        "DeleteFileA" => {
            let path = crt::read_path_at(ctx, memory, whole(ctx, args, 0));
            if let Some(done) = crate::win32::netfs::delete_file(ctx, &path) {
                return ok(done);
            }
            // Found, checked and deleted without the process's lock
            // (`slow`): Ok(deleted), Err((code, a sharing violation)).
            let paths = crt::Paths::of(ctx);
            let result = crate::win32::slow::io(ctx, || {
                let host = paths.resolve(&path, FileOp::Delete).map_err(|code| (code, false))?;
                // A link, not its target: a file's (a folder's is
                // RemoveDirectory's), #1680.
                let link = crate::win32::ntfile::symlink::own(&host);
                if link.as_ref().is_some_and(crate::win32::ntfile::symlink::Own::directory) {
                    return Err((5, false));
                }
                // A folder, a name that is not there (#2333).
                if let Some(code) = link.is_none().then(|| crate::win32::file_errors::delete_file(&path, &host)).flatten() {
                    return Err((code, false));
                }
                // Not a read-only file (#773).
                if link.is_none() && crate::win32::fileattr::read_only(&host) {
                    return Err((5, false));
                }
                // Not while a handle that does not share delete has it, nor
                // while it is a running program's or a loaded DLL's
                // (#2451).
                crate::win32::shares::with(|s| s.may_delete_file(&host.to_string_lossy())).map_err(|code| (code, true))?;
                // (Its handles, by the file as it was: they read it on,
                // its deletion pending, #1241.)
                let file = crate::win32::shares::File::of(&host.to_string_lossy());
                let result = std::fs::remove_file(&host);
                if result.is_ok() {
                    crt::note_deleted(&host);
                    crate::win32::shares::with(|s| s.unlinked(&file));
                }
                if std::env::var_os("OTW_TRACE_FILES").is_some() {
                    eprintln!("[file] DeleteFile {:?} ({host:?}) -> {result:?}", String::from_utf8_lossy(&path));
                }
                Ok(result.is_ok())
            });
            match result {
                Ok(removed) => {
                    if !removed {
                        set_error(ctx, 2);
                    }
                    ok(removed as u32)
                }
                // A sandboxed process: its broker may delete it.
                Err((5, false)) if brokered_delete(ctx, memory, &path) => {
                    set_error(ctx, 0);
                    ok(1)
                }
                Err((code, sharing)) => {
                    if sharing {
                        trace_io_path(&path, format_args!("not deleted: in use"));
                    }
                    set_error(ctx, code);
                    ok(0)
                }
            }
        }
        // MoveFile is MoveFileEx without flags (#1199).
        "MoveFileA" => ok(crate::win32::misc::move_file(ctx, memory, whole(ctx, args, 0), whole(ctx, args, 1), 0)),
        "CopyFileA" => {
            let from = crt::read_path_at(ctx, memory, whole(ctx, args, 0));
            let to = crt::read_path_at(ctx, memory, whole(ctx, args, 1));
            let fail_if_exists = args.get(2).is_some_and(|&a| a != 0);
            // On a share, or between a share and a drive (#479).
            if let Some(done) = crate::win32::netfs::move_or_copy(ctx, &from, &to, false, !fail_if_exists) {
                return ok(done);
            }
            // Copied (whole, on the bare-metal kernel) without the
            // process's lock (`slow`): Ok(done), Err(error code).
            let paths = crt::Paths::of(ctx);
            let done = crate::win32::slow::io(ctx, || {
                // (The target is replaced whole: no copy first of a file
                // a drive only shows, #933.)
                let (from, to) = match (paths.resolve(&from, FileOp::Read), crt::replacing_whole(|| paths.resolve(&to, FileOp::Write))) {
                    (Err(code), _) | (_, Err(code)) => return Err(code),
                    (Ok(from), Ok(to)) => (from, to),
                };
                // A read-only file is not replaced (#773).
                if to.is_file() && crate::win32::fileattr::read_only(&to) && !fail_if_exists {
                    return Err(5);
                }
                // A folder at either end, a name that is not there, the
                // file itself, one that may not be there (#2333).
                if let Some(code) = crate::win32::file_errors::copy_file(&from, &to, fail_if_exists) {
                    return Err(code);
                }
                // Nor a running program's file, a loaded DLL's (#2451).
                crate::win32::shares::with(|s| s.may_copy_over(&to.to_string_lossy()))?;
                // A copy is a new file: it inherits what its folder hands
                // down, not the source's DACL (#536).
                let new = !to.exists();
                // (Never through a link to the host's file.)
                if !crt::replace_shown(&to) {
                    return Err(5);
                }
                if new {
                    crate::win32::security::kept_writer::settle();
                }
                let copied = std::fs::copy(&from, &to).is_ok();
                if copied && new {
                    crt::note_made(paths.token(), &to);
                }
                // With the source's attributes, as CopyFile copies them.
                if copied {
                    crate::win32::fileattr::copy(&from, &to);
                }
                // (A copy that failed has an error.)
                if copied { Ok(true) } else { Err(5) }
            });
            let done = done.unwrap_or_else(|code| {
                set_error(ctx, code);
                false
            });
            ok(done as u32)
        }
        "CreateDirectoryA" | "RemoveDirectoryA" => {
            let path = crt::read_path_at(ctx, memory, whole(ctx, args, 0));
            if let Some(done) = crate::win32::netfs::directory(ctx, &path, name == "CreateDirectoryA") {
                return ok(done);
            }
            if let Some(code) = (name == "CreateDirectoryA").then(|| bad_folder_name(&path)).flatten() {
                set_error(ctx, code);
                return ok(0);
            }
            // A folder that is there already is reported so, whoever asks
            // (before whether they may make folders in its parent):
            // NSIS makes each folder of a path in turn, and a standard
            // user may not make one in C:\ but finds C:\Users there.
            let paths = crt::Paths::of(ctx);
            // (A drive's root is not made: denied, #2333.)
            if name == "CreateDirectoryA" && crate::win32::file_errors::is_root(&crt::absolute(ctx, &path)) {
                set_error(ctx, 5);
                return ok(0);
            }
            if name == "CreateDirectoryA" && crate::win32::slow::io(ctx, || paths.resolve(&path, FileOp::Read).is_ok_and(|host| host.exists())) {
                if std::env::var_os("OTW_TRACE_FILES").is_some() {
                    eprintln!("[file] {name} {:?} -> already there", String::from_utf8_lossy(&path));
                }
                set_error(ctx, 183); // ERROR_ALREADY_EXISTS
                return ok(0);
            }
            // A folder that is the process's current directory is in use:
            // Windows does not remove it (NSIS installers remove
            // $INSTDIR, empty and current, before they write into it).
            if name == "RemoveDirectoryA" {
                let current = ctx.shared.borrow().current_dir.clone();
                if same_folder(&crt::absolute(ctx, &path), &current) {
                    if std::env::var_os("OTW_TRACE_FILES").is_some() {
                        eprintln!("[file] {name} {:?} -> the current directory: in use", String::from_utf8_lossy(&path));
                    }
                    set_error(ctx, 32); // ERROR_SHARING_VIOLATION
                    return ok(0);
                }
            }
            let op = if name == "CreateDirectoryA" { FileOp::CreateFolder } else { FileOp::Delete };
            let creating = name == "CreateDirectoryA";
            let new_security = creating.then(|| crate::win32::security::api::NewSecurity::read(ctx, memory, whole(ctx, args, 1)));
            let result = crate::win32::slow::io(ctx, || {
                paths.resolve(&path, op).and_then(|p| {
                    if creating {
                        // A new folder's DACL, label and owner are settled
                        // before the folder is made (#530, #3067).
                        let covered = !p.exists() && p.parent().is_none_or(|up| up.is_dir());
                        if covered {
                            if let Some(security) = &new_security {
                                security.apply_to_host(&p);
                            }
                        }
                        let made = std::fs::create_dir(&p);
                        if made.is_err() && covered && !p.exists() {
                            crt::note_deleted(&p);
                        }
                        Ok(made)
                    } else {
                        // A folder's link or junction, not what is in its
                        // target; a file's link is no folder:
                        // ERROR_DIRECTORY (#1680).
                        let removed = match crate::win32::ntfile::symlink::own(&p) {
                            Some(link) if link.directory() => std::fs::remove_file(&p),
                            Some(_) => return Err(267),
                            // (What is there says why not, #2333.)
                            None => match crate::win32::file_errors::remove_directory(&p) {
                                Some(code) => return Err(code),
                                None => std::fs::remove_dir(&p),
                            },
                        };
                        if removed.is_ok() {
                            crt::note_deleted(&p);
                        }
                        Ok(removed)
                    }
                })
            });
            let result = match result {
                Ok(result) => result,
                Err(code) => {
                    set_error(ctx, code);
                    return ok(0);
                }
            };
            if std::env::var_os("OTW_TRACE_FILES").is_some() {
                eprintln!("[file] {name} {:?} -> {result:?}", String::from_utf8_lossy(&path));
            }
            match result {
                Ok(()) => ok(1),
                Err(error) => {
                    set_error(
                        ctx,
                        match error.kind() {
                            std::io::ErrorKind::AlreadyExists => 183, // ERROR_ALREADY_EXISTS
                            std::io::ErrorKind::NotFound => 3,        // ERROR_PATH_NOT_FOUND
                            // A folder under a file: no path to it, as on
                            // Windows (`shdir1863.c`, #1863).
                            _ if creating && crate::win32::slow::io(ctx, || paths.resolve(&path, FileOp::Read).is_ok_and(|host| host.parent().is_some_and(|up| !up.is_dir()))) => 3,
                            _ => 5,                                    // ERROR_ACCESS_DENIED
                        },
                    );
                    ok(0)
                }
            }
        }
        "FindFirstFileA" | "FindNextFileA" => {
            // (The WIN32_FIND_DATAA whole: a 64-bit program's may be above
            // 4 GiB.)
            let out = whole(ctx, args, 1);
            if name == "FindNextFileA" {
                // A search of a folder on a share (#479).
                if let Some(found) = crate::win32::netfs::find_next(ctx, memory, args[0], out) {
                    return ok(found);
                }
                let mut shared = ctx.shared.borrow_mut();
                let Some(search) = shared.finds.get_mut(&args[0]) else {
                    drop(shared);
                    set_error(ctx, 6); // ERROR_INVALID_HANDLE
                    return ok(0);
                };
                let Some((entry_name, metadata)) = search.entries.get(search.next).cloned() else {
                    drop(shared);
                    set_error(ctx, 18); // ERROR_NO_MORE_FILES
                    return ok(0);
                };
                let (attributes, short, tag) = search.details.get(search.next).cloned().unwrap_or_default();
                search.next += 1;
                drop(shared);
                let entry_name = crt::path_out(ctx, memory, &entry_name);
                write_find_data(memory, out, &entry_name, &metadata, (attributes, &short, tag));
                return ok(1);
            }
            let path = crt::read_path_at(ctx, memory, whole(ctx, args, 0));
            // (`\\.\C:\*` lists C:\: #2014.)
            let path = crt::without_device_prefix(&path).to_vec();
            if std::env::var_os("OTW_TRACE_FILES").is_some() {
                eprintln!("[file] FindFirstFile {:?}", String::from_utf8_lossy(&path));
            }
            if let Some(handle) = crate::win32::netfs::find_first(ctx, memory, &path, out) {
                return ok(handle);
            }
            // An empty path names no folder: ERROR_PATH_NOT_FOUND, as on
            // Windows (#1566, lbdir1566.c round 3, run 51291839655).
            if path.is_empty() {
                set_error(ctx, 3);
                return ok(INVALID);
            }
            crate::win32::system_files::provide(ctx, &path); // (#2349)
            // A drive-relative path (`X:*.txt`, `C:`) is looked for in its
            // drive's folder, as on Windows (#1586, lbdir1566.c rounds 3
            // and 5: `C:` finds the current directory, `X:` nothing).
            let path = if crt::drive_relative(&path).is_some() { crt::full_path_name_for(ctx, &path) } else { path };
            // (A drive's root keeps its `\`: `X:` alone is its folder.)
            let (pattern_dir, pattern) = match crt::split_folder(&path) {
                Some((dir, name)) => (dir.to_vec(), name.to_vec()),
                None => (Vec::new(), path.clone()),
            };
            // A bare name is looked for in the current directory.
            let current = ctx.shared.borrow().current_dir.clone();
            let dir = if pattern_dir.is_empty() { &current } else { &pattern_dir };
            let host_dir = match crt::resolve(ctx, dir, FileOp::List) {
                Ok(host) => host,
                Err(code) => {
                    // A sandboxed process: its broker may open the folder
                    // for it (through its interception of NtOpenFile), and
                    // what a handle to it lists is the process's to see.
                    match (code == 5).then(|| brokered_folder(ctx, memory, dir)).flatten() {
                        Some(host) => host,
                        None => {
                            set_error(ctx, code);
                            return ok(INVALID);
                        }
                    }
                }
            };
            // A file is no folder to search: Windows fails the search with
            // ERROR_DIRECTORY (STATUS_NOT_A_DIRECTORY), and finds no "."
            // in it. NSIS tests for a folder with IfFileExists "x\*.*":
            // given dots inside a file, Mozilla's installer took every file
            // in its core folder for a folder and copied none.
            if std::fs::metadata(&host_dir).is_ok_and(|meta| !meta.is_dir()) {
                set_error(ctx, 267); // ERROR_DIRECTORY
                return ok(INVALID);
            }
            let list = |d: &std::path::Path| -> Vec<(Vec<u8>, std::fs::Metadata)> {
                let mut found: Vec<(Vec<u8>, std::fs::Metadata)> = std::fs::read_dir(d)
                    .map(|it| it.filter_map(Result::ok).filter_map(|e| Some((e.file_name().to_string_lossy().as_bytes().to_vec(), crt::entry_metadata(&e).ok()?))).collect())
                    .unwrap_or_default();
                // By name or by 8.3 name (#775).
                crate::win32::fileattr::retain_found(d, &pattern, &mut found);
                found
            };
            // (Listed without the process's lock: `slow`.)
            let mut entries = crate::win32::slow::io(ctx, || list(&host_dir));
            // A virtualized program sees what it put in its virtual store
            // as if it were in the folder.
            if let Some(store) = crt::virtual_dir(ctx, dir) {
                for (entry_name, metadata) in list(&store) {
                    match entries.iter_mut().find(|(n, _)| otw_fs::filesystem::same_name(&String::from_utf8_lossy(n), &String::from_utf8_lossy(&entry_name))) {
                        Some(existing) => existing.1 = metadata,
                        None => entries.push((entry_name, metadata)),
                    }
                }
            }
            // On a host, the fonts folder lists OTW's fonts (#2146).
            crt::add_shown_fonts(dir, &host_dir, &pattern, &mut entries);
            // System32 (and Sysnative) lists OTW's 64-bit SYSTEM files too (#2548).
            let paths = crt::Paths::of(ctx);
            crate::win32::slow::io(ctx, || crt::add_shown_system_files(&paths, dir, &host_dir, &pattern, &mut entries));
            // In NTFS's order (#1587).
            crt::in_listing_order(&mut entries);
            // "." and ".." first, as Windows lists them in any folder but a
            // drive's root: an empty folder is still found. LibreOffice
            // opens its folders with FindFirstFile(folder\*.*) and takes
            // ERROR_FILE_NOT_FOUND for a folder it cannot open; its empty
            // share\uno_packages\cache\uno_packages stopped it starting
            // (#482).
            let dots: Vec<&[u8]> = dot_entries(dir).into_iter().filter(|dot| wildcard_match(&pattern, dot)).collect();
            if !dots.is_empty() {
                if let Ok(own) = std::fs::metadata(&host_dir) {
                    let parent = dot_dot_metadata(&host_dir, &own);
                    let mut listed: Vec<(Vec<u8>, std::fs::Metadata)> =
                        dots.into_iter().map(|dot| (dot.to_vec(), if dot == b"." { own.clone() } else { parent.clone() })).collect();
                    listed.append(&mut entries);
                    entries = listed;
                }
            }
            if std::env::var_os("OTW_TRACE_FILES").is_some() {
                eprintln!("[file] FindFirstFile {:?} in {host_dir:?}: {} found", String::from_utf8_lossy(&pattern), entries.len());
            }
            // Their attributes and 8.3 names (#772, #773).
            let details = crate::win32::slow::io(ctx, || crate::win32::fileattr::details(&host_dir, &entries));
            match entries.first() {
                Some((entry_name, metadata)) => {
                    let entry_name = crt::path_out(ctx, memory, entry_name);
                    write_find_data(memory, out, &entry_name, metadata, (details[0].0, &details[0].1, details[0].2));
                    let mut shared = ctx.shared.borrow_mut();
                    let Some(handle) = shared.alloc_kernel_handle() else { return ok(INVALID) };
                    shared.finds.insert(handle, crate::win32::FindSearch { entries, next: 1, details });
                    ok(handle)
                }
                None => {
                    // Nothing in a folder that is not there:
                    // ERROR_PATH_NOT_FOUND, as on Windows (#1566,
                    // lbdir1566.c: `missing\*.*`, `missing\sub`).
                    set_error(ctx, if std::fs::metadata(&host_dir).is_err() { 3 } else { 2 });
                    ok(INVALID)
                }
            }
        }
        "FindClose" => {
            crate::win32::netfs::find_close(ctx, args[0]);
            ctx.shared.borrow_mut().finds.remove(&args[0]);
            ok(1)
        }
        "GetCurrentDirectoryA" => {
            let current = ctx.shared.borrow().current_dir.clone();
            let current = crt::path_out(ctx, memory, &current);
            ok(crate::win32::copy_path_at(memory, whole(ctx, args, 1), args[0], &current))
        }
        "SetCurrentDirectoryA" => {
            let given = crt::read_path_at(ctx, memory, whole(ctx, args, 0));
            // An empty path: ERROR_INVALID_NAME, as on Windows (#1566,
            // lbdir1566.c round 3, run 51291839655).
            if given.is_empty() {
                set_error(ctx, 123);
                return ok(0);
            }
            let path = crt::absolute(ctx, &given);
            // A folder on a share (#479).
            if let Some(done) = crate::win32::netfs::set_current_directory(ctx, &path) {
                if done != 0 {
                    crate::win32::procparams::current_directory_changed(ctx, memory);
                }
                return ok(done);
            }
            if let Err(code) = crt::resolve(ctx, &path, FileOp::List) {
                set_error(ctx, code);
                return ok(0);
            }
            if crt::host_path(&path).is_some_and(|p| p.is_dir()) {
                let mut path = path;
                while path.len() > 3 && path.ends_with(b"\\") {
                    path.pop();
                }
                ctx.shared.borrow_mut().current_dir = path;
                // The PEB's ProcessParameters say so too (#1999).
                crate::win32::procparams::current_directory_changed(ctx, memory);
                ok(1)
            } else {
                // A file: ERROR_DIRECTORY; a missing folder in one that is
                // there: ERROR_FILE_NOT_FOUND; else ERROR_PATH_NOT_FOUND,
                // as on Windows (#1566, lbdir1566.c round 3, run
                // 51291839655: `missing` and `missing\` 2, `missing\sub`
                // 3, `Plain.txt` 267).
                let host = crt::host_path(&path);
                let code = match host {
                    Some(host) if host.exists() => 267,
                    Some(host) if host.parent().is_some_and(|parent| parent.is_dir()) => 2,
                    _ => 3,
                };
                set_error(ctx, code);
                ok(0)
            }
        }
        // The legacy user's C:\TEMP; a user's own temporary folder.
        "GetTempPathA" => {
            let token = ctx.shared.borrow().token.clone();
            let temp = if token.is_legacy() { String::from("C:\\TEMP") } else { crate::win32::security::profile::Folders::of(&token).temp };
            if let Some(path) = crt::host_path(temp.as_bytes()) {
                let _ = std::fs::create_dir_all(path);
            }
            let temp = crt::path_out(ctx, memory, format!("{temp}\\").as_bytes());
            ok(crate::win32::copy_path_at(memory, whole(ctx, args, 1), args[0], &temp))
        }
        "GetTempFileNameA" => {
            let mut directory = crt::read_path_at(ctx, memory, whole(ctx, args, 0));
            if !directory.ends_with(b"\\") {
                directory.push(b'\\');
            }
            // (Three characters: a W function's may be any.)
            let prefix = crt::read_path_at(ctx, memory, whole(ctx, args, 1));
            let prefix: Vec<u8> = String::from_utf8_lossy(&prefix).chars().take(3).collect::<String>().into_bytes();
            let mut unique = args[2];
            if unique == 0 {
                unique = (ctx.shared.borrow().ticks() as u32 & 0xFFFF).max(1);
            }
            let mut path = directory.clone();
            path.extend_from_slice(&prefix);
            path.extend_from_slice(format!("{unique:04X}.TMP").as_bytes());
            if args[2] == 0 {
                match crt::resolve(ctx, &path, FileOp::Write) {
                    Ok(host) => {
                        let created = std::fs::File::create(&host).map(|_| ());
                        if std::env::var_os("OTW_TRACE_FILES").is_some() {
                            eprintln!("[file] GetTempFileName {:?} ({host:?}) -> {created:?}", String::from_utf8_lossy(&path));
                        }
                    }
                    Err(code) => {
                        set_error(ctx, code);
                        return ok(0);
                    }
                }
            }
            let path = crt::path_out(ctx, memory, &path);
            let _ = crate::win32::write_cstr_at(memory, whole(ctx, args, 3), &path);
            ok(unique)
        }
        "GetFullPathNameA" => {
            let path = crt::read_path_at(ctx, memory, whole(ctx, args, 0));
            // (A drive-relative path in its drive's folder, #1586.)
            let full = crt::path_out(ctx, memory, &crt::full_path_name_for(ctx, &path));
            let (buffer, file_part_at) = (whole(ctx, args, 2), whole(ctx, args, 3));
            let length = crate::win32::copy_path_at(memory, buffer, args[1], &full);
            if file_part_at != 0 && buffer != 0 && length < args[1] {
                let file_part = full
                    .iter()
                    .rposition(|b| *b == b'\\')
                    .map(|p| p + 1)
                    .unwrap_or(0);
                // (*lpFilePart is a pointer: 8 bytes in a 64-bit program,
                // into the buffer where it is.)
                let _ = memory.write_ptr_at(file_part_at, buffer + file_part as u64);
            }
            ok(length)
        }
        // The volume's free and total space, in its clusters of 512-byte
        // sectors (#482); a drive whose volume does not say, 800 MB free
        // of 1 GB in clusters of 4 KiB.
        "GetDiskFreeSpaceA" | "GetDiskFreeSpaceW" => {
            let letter = crate::win32::crt::root_letter(memory, whole(ctx, args, 0), name.ends_with('W'));
            let clusters = |bytes: u64, cluster: u32| (bytes / cluster.max(512) as u64).min(u32::MAX as u64) as u32;
            let (sectors, free, total) = crate::win32::crt::drive_space(letter)
                .map(|(free, total, cluster)| (cluster.max(512) / 512, clusters(free, cluster), clusters(total, cluster)))
                .unwrap_or((8, 200_000, 250_000));
            for (index, value) in [sectors, 512, free, total].iter().enumerate() {
                let out = whole(ctx, args, index + 1);
                if out != 0 {
                    let _ = memory.write_u32_at(out, *value);
                }
            }
            ok(1)
        }

        // ── Time ──
        "CompareFileTime" => {
            let a = read_filetime(memory, whole(ctx, args, 0));
            let b = read_filetime(memory, whole(ctx, args, 1));
            ok(match a.cmp(&b) {
                std::cmp::Ordering::Less => u32::MAX,
                std::cmp::Ordering::Equal => 0,
                std::cmp::Ordering::Greater => 1,
            })
        }
        // GetSystemTime and GetLocalTime: now's (local time is UTC, OTW's
        // time zone), into the SYSTEMTIME where it is (it was handed on
        // to FileTimeToSystemTime as a call of its own, whose arguments
        // were no longer the program's: cut, #2028).
        "FileTimeToSystemTime" | "GetSystemTime" | "GetLocalTime" => {
            let (value, out) = if name == "FileTimeToSystemTime" {
                (read_filetime(memory, whole(ctx, args, 0)), whole(ctx, args, 1))
            } else {
                let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default();
                (filetime_from_unix(now.as_secs(), now.subsec_nanos()), whole(ctx, args, 0))
            };
            let secs = (value / 10_000_000) as i64 - 11_644_473_600;
            let millis = ((value / 10_000) % 1000) as u16;
            let days = secs.div_euclid(86400);
            let rem = secs.rem_euclid(86400);
            // Reuse the CRT calendar conversion via localtime-style fields.
            let z = days + 719468;
            let era = z.div_euclid(146097);
            let doe = z - era * 146097;
            let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
            let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
            let mp = (5 * doy + 2) / 153;
            let day = doy - (153 * mp + 2) / 5 + 1;
            let month = if mp < 10 { mp + 3 } else { mp - 9 };
            let year = yoe + era * 400 + if month <= 2 { 1 } else { 0 };
            let weekday = (days + 4).rem_euclid(7);
            let fields: [u16; 8] = [
                year as u16,
                month as u16,
                weekday as u16,
                day as u16,
                (rem / 3600) as u16,
                ((rem % 3600) / 60) as u16,
                (rem % 60) as u16,
                millis,
            ];
            let bytes: Vec<u8> = fields.iter().flat_map(|f| f.to_le_bytes()).collect();
            let _ = memory.write_bytes_at(out, &bytes);
            ok(u32::from(name == "FileTimeToSystemTime"))
        }
        "SystemTimeToFileTime" => {
            let bytes = memory
                .read_bytes_at(whole(ctx, args, 0), 16)
                .unwrap_or_else(|| vec![0; 16]);
            let Some(value) = crate::win32::lockless::system_time_to_filetime(&bytes) else {
                set_error(ctx, 87);
                return ok(0);
            };
            write_filetime(memory, whole(ctx, args, 1), value);
            ok(1)
        }

        // ── Strings ──
        "WideCharToMultiByte" => {
            // (code page, flags, source, units, destination, bytes,
            // lpDefaultChar, lpUsedDefaultChar.) No string, a length of
            // 0, a destination's size without one or below 0: an error
            // (as MultiByteToWideChar).
            // The pointers whole: a 64-bit program's may be above 4 GiB
            // (#1919).
            let w = |index: usize| crate::win32::x64::whole_arg(ctx, args, index);
            if w(2) == 0 || args[3] == 0 || (w(4) == 0 && args[5] != 0) || (args[5] as i32) < 0 {
                ctx.shared.borrow_mut().last_error = 87; // ERROR_INVALID_PARAMETER
                return ok(0);
            }
            let length = args[3] as i32;
            let units: Vec<u16> = if length < 0 {
                let mut units = Vec::new();
                let mut offset = 0;
                while let Some(bytes) = memory.read_bytes_at(w(2) + offset, 2) {
                    let unit = u16::from_le_bytes([bytes[0], bytes[1]]);
                    units.push(unit);
                    offset += 2;
                    if unit == 0 || units.len() > 1 << 20 {
                        break;
                    }
                }
                units
            } else {
                memory
                    .read_bytes_at(w(2), length as usize * 2)
                    .unwrap_or_default()
                    .chunks_exact(2)
                    .map(|c| u16::from_le_bytes([c[0], c[1]]))
                    .collect()
            };
            // (A byte-order mark is left out of a code page's text, as
            // before.)
            let units: Vec<u16> = if args[0] == crate::win32::unicode::CP_UTF8 {
                units
            } else {
                units.into_iter().filter(|&unit| unit != 0xFEFF).collect()
            };
            let default = if w(6) != 0 { memory.read_bytes_at(w(6), 1).map(|b| b[0]) } else { None };
            // The code page asked for (without OTW's symbols, #695), its
            // best fits (#707).
            let (bytes, used) = match crate::win32::unicode::wide_to_multibyte(args[0], args[1], &units, default) {
                Ok(converted) => converted,
                Err(error) => {
                    ctx.shared.borrow_mut().last_error = error;
                    return ok(0);
                }
            };
            if w(7) != 0 {
                let _ = memory.write_u32_at(w(7), u32::from(used));
            }
            if args[5] == 0 {
                return ok(bytes.len() as u32);
            }
            if bytes.len() > args[5] as usize {
                // Too small: what fits (whole UTF-8 characters), and
                // ERROR_INSUFFICIENT_BUFFER.
                let mut fits = args[5] as usize;
                if args[0] == crate::win32::unicode::CP_UTF8 {
                    while fits > 0 && bytes[fits] & 0xC0 == 0x80 {
                        fits -= 1;
                    }
                }
                let _ = memory.write_bytes_at(w(4), &bytes[..fits]);
                ctx.shared.borrow_mut().last_error = 122;
                return ok(0);
            }
            let _ = memory.write_bytes_at(w(4), &bytes);
            ok(bytes.len() as u32)
        }
        _ => {
            let _ = ResName::Id(0);
            None
        }
    }
}

#[cfg(test)]
mod times_tests;
#[cfg(test)]
mod modules_tests;
#[cfg(test)]
mod system_path_tests;
#[cfg(test)]
mod heap_tests;
#[cfg(test)]
mod calls_tests;
#[cfg(test)]
mod access_tests;
#[cfg(test)]
mod file_tests;
#[cfg(test)]
mod eof_tests;
#[cfg(test)]
mod ports_tests;
#[cfg(test)]
mod delete_tests;
#[cfg(test)]
mod attr_tests;
#[cfg(test)]
mod empty_path_tests;
#[cfg(test)]
mod shown_tests;
#[cfg(test)]
mod common_tests;
#[cfg(test)]
mod high_tests;
#[cfg(test)]
mod ansi_high_tests;
#[cfg(test)]
mod errors_tests;
