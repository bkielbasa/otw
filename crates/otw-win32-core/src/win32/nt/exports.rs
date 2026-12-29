//! The export tables and stubs of NTDLL and KERNEL32 in a process's images, and a program's imports bound to them.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

/// NTDLL functions programs look up in its export table themselves
/// (rather than with GetProcAddress); those the subsystem implements are
/// exported.
pub(crate) const NTDLL_EXPORTS: &[&str] = &[
    "LdrLoadDll", "LdrUnloadDll", "NtAllocateVirtualMemory", "NtClose", "NtCreateFile", "NtDuplicateObject", "NtFreeVirtualMemory",
    "NtQueryAttributesFile", "NtSignalAndWaitForSingleObject", "NtCreateSection", "NtOpenThread", "NtOpenProcessTokenEx",
    "NtSetInformationFile", "RtlCreateHeap", "RtlDestroyHeap", "NtOpenProcessToken", "NtOpenThreadToken", "NtOpenThreadTokenEx",
    "NtImpersonateAnonymousToken", "NtOpenKey", "NtOpenKeyEx", "NtCreateKey", "_strnicmp", "strlen", "wcslen", "memcpy", "memset", "memcmp", "memmove",
    "NtMapViewOfSection", "NtOpenFile", "NtOpenProcess", "NtOpenSection", "NtProtectVirtualMemory",
    "NtQueryFullAttributesFile", "NtQueryInformationProcess", "NtQueryInformationThread", "NtQueryObject",
    "NtQuerySection", "NtQuerySystemInformation", "NtQueryVirtualMemory", "NtReadVirtualMemory",
    "NtSetInformationThread", "NtUnmapViewOfSection", "NtWaitForSingleObject", "NtWaitForMultipleObjects", "ZwWaitForMultipleObjects", "NtDelayExecution", "NtAlertThread", "NtTestAlert", "NtQueueApcThread", "NtWriteVirtualMemory",
    "RtlAcquireSRWLockExclusive", "RtlAcquireSRWLockShared", "RtlAddFunctionTable", "RtlAllocateHeap",
    "RtlAnsiStringToUnicodeString", "RtlCaptureContext", "RtlCaptureStackBackTrace", "RtlCompareMemory",
    "RtlCompareUnicodeString", "RtlDuplicateUnicodeString", "RtlEqualUnicodeString", "RtlFreeHeap",
    "RtlFreeUnicodeString", "RtlGetLastWin32Error", "RtlInitAnsiString", "RtlInitUnicodeString",
    "RtlLookupFunctionEntry", "RtlNtStatusToDosError", "RtlQueryPerformanceCounter", "RtlReAllocateHeap",
    "RtlReleaseSRWLockExclusive", "RtlReleaseSRWLockShared", "RtlRunOnceExecuteOnce", "RtlRunOnceInitialize",
    "RtlSetLastWin32Error", "RtlSleepConditionVariableSRW", "RtlUnwindEx", "RtlVirtualUnwind",
    "RtlWakeAllConditionVariable", "RtlWakeConditionVariable",
    // KERNEL32's vectored handler functions forward here (#311).
    "RtlAddVectoredExceptionHandler", "RtlRemoveVectoredExceptionHandler", "RtlAddVectoredContinueHandler",
    "RtlRemoveVectoredContinueHandler",
    // Chromium's sandbox makes its AppContainer tokens with it (#76).
    "NtCreateLowBoxToken", "RtlDeriveCapabilitySidsFromName",
    // The machine's processor whatever the program's (#1345).
    "RtlGetNativeSystemInformation",
    // A handle's file, volume and buffers (#1599).
    "NtQueryInformationFile", "ZwQueryInformationFile", "NtQueryVolumeInformationFile", "ZwQueryVolumeInformationFile",
    "NtFlushBuffersFile", "ZwFlushBuffersFile", "ZwSetInformationFile",
    // An open key's values and subkeys (#1955).
    "NtQueryValueKey", "NtEnumerateValueKey", "NtQueryKey", "NtEnumerateKey",
    // A thread's own GetThreadContext is inside the first (#1722).
    "NtGetContextThread", "NtSetContextThread",
    // A thread in a blocking ReadFile of a pipe or a console is in it (#1602).
    "NtReadFile",
    // A view with an allocation type and extended parameters (#2406).
    "NtMapViewOfSectionEx", "ZwMapViewOfSectionEx",
    // A view unmapped with flags (#2421).
    "NtUnmapViewOfSectionEx", "ZwUnmapViewOfSectionEx",
];

/// The size of each export's stub in NTDLL's image.
pub(crate) const STUB_SIZE: u32 = 32;

/// The stub of export `index`: for the native system calls (`Nt…`,
/// `Zw…`) Windows' own system call stub, `mov r10, rcx; mov eax, index;
/// syscall; ret`, so that a sandbox's broker recognises it and can
/// intercept it in its target (the kernel turns the `syscall` into a call
/// of the function's thunk, see `SystemCalls::service_thunk`); for the
/// rest a jump to the thunk (NTDLL's own are [`function_stub`]s).
pub fn export_stub(name: &str, index: u32, thunk: u32) -> Vec<u8> {
    export_stub_for(crate::kernel::pe::IMAGE_FILE_MACHINE_AMD64, name, index, thunk)
}

/// Export stub in a synthetic 64-bit module image for `machine` (`0x8664` or
/// `0xAA64`). On ARM64, emits a 16-byte `ldr x16, #8; br x16; .quad target`.
pub fn export_stub_for(machine: u16, name: &str, index: u32, thunk: u32) -> Vec<u8> {
    if machine == crate::kernel::pe::IMAGE_FILE_MACHINE_ARM64 {
        let mut code = Vec::with_capacity(16);
        code.extend_from_slice(&0x5800_0050u32.to_le_bytes());
        code.extend_from_slice(&0xD61F_0200u32.to_le_bytes());
        code.extend_from_slice(&(thunk as u64).to_le_bytes());
        return code;
    }
    let mut code = if name.starts_with("Nt") || name.starts_with("Zw") {
        let mut code = vec![0x4C, 0x8B, 0xD1, 0xB8];
        code.extend_from_slice(&index.to_le_bytes());
        code.extend_from_slice(&[0x0F, 0x05, 0xC3, 0x66, 0x66, 0x90, 0x66, 0x90]);
        code
    } else {
        // jmp [rip+0]; the thunk's address.
        let mut code = vec![0xFF, 0x25, 0, 0, 0, 0];
        code.extend_from_slice(&(thunk as u64).to_le_bytes());
        code
    };
    code.resize(STUB_SIZE as usize, 0xCC);
    code
}

/// The bytes of a [`function_stub`] before its jump: what a detour of an
/// x64 function takes (`mov r11, address; jmp r11`).
pub(crate) const DETOUR_SIZE: usize = 13;

/// The stub of one of 64-bit NTDLL's exports that is no system call
/// (`LdrLoadDll`, `Rtl…`): a function that begins in NTDLL's image and can
/// be detoured there, as on Windows. [`DETOUR_SIZE`] bytes of `nop`s
/// (whole instructions that run the same anywhere, and leave every
/// register), then the jump to the thunk.
///
/// A stub that begins with the jump is taken for a forwarder: who detours
/// the function follows it to the thunk and patches that. On the kernel a
/// thunk is 4 bytes (`abi32::THUNK_CODE`), no room for a detour and an
/// `int 0x80` Firefox does not decode: its launcher process could not
/// intercept LdrLoadDll in the browser process, reported
/// ERROR_UNIDENTIFIED_ERROR, ended the browser process it had made, went on
/// as the browser itself and turned the launcher process off (#2522).
pub(crate) fn function_stub(thunk: u32) -> Vec<u8> {
    // nop dword [rax + rax + 0], twice; nop for the rest.
    let mut code = vec![0x0F, 0x1F, 0x44, 0, 0, 0x0F, 0x1F, 0x44, 0, 0];
    code.resize(DETOUR_SIZE, 0x90);
    // jmp [rip+0]; the thunk's address.
    code.extend_from_slice(&[0xFF, 0x25, 0, 0, 0, 0]);
    code.extend_from_slice(&u64::from(thunk).to_le_bytes());
    code.resize(STUB_SIZE as usize, 0xCC);
    code
}

/// Where in NTDLL's image the system call stub of `name` (an `Nt…`
/// export) has its `ret`, just past its `syscall` (x64; a 32-bit
/// process's `call edx`), and its service number: where a thread waiting
/// in it is (#1570). None before the exports are written, for a name not
/// exported, and in an ARM64 process (whose stubs jump to the thunk).
pub fn service_stub_return(ctx: &ApiContext, name: &str) -> Option<(u32, u32)> {
    let shared = ctx.shared.borrow();
    if shared.arm64 {
        return None;
    }
    let index = shared.nt.services.iter().position(|&n| n == name)? as u32;
    let (stride, ret) = if shared.x64 { (STUB_SIZE, 0x0A) } else { (STUB_SIZE32, 0x0C) };
    Some((crate::kernel::memory::NTDLL_HANDLE + 0x8000 + index * stride + ret, index))
}

/// Where GetProcAddress finds `name` in a 64-bit x64 process when it is
/// one of NTDLL's system calls: its stub in the image, as the export
/// table says, not its thunk, which is no place for a detour (4 bytes).
/// NanaZip 7 detours NtMapViewOfSection and NtUnmapViewOfSection with
/// Microsoft's Detours, and ends when it cannot (#2588). A `Zw…` name is
/// its `Nt…` function. None for a function the table has not.
pub fn service_stub(ctx: &ApiContext, dll: &str, name: &str) -> Option<u32> {
    let service = name.strip_prefix("Nt").or_else(|| name.strip_prefix("Zw"))?;
    if !dll.eq_ignore_ascii_case("ntdll.dll") || !ctx.shared.borrow().x64 {
        return None;
    }
    service_stub_return(ctx, &format!("Nt{service}")).map(|(ret, _)| ret - 0x0A)
}

/// The thunk a `syscall` with service number `service` goes to: that
/// export's function, called as a system service (so that what OTW does
/// on a sandbox's behalf does not call the sandbox's interception again).
pub fn service_thunk(ctx: &ApiContext, service: u32) -> Option<u32> {
    // (win32k's table: a stub of win32u's, its USER32 function, #1602.)
    if let Some(user) = super::win32u::win32k_service(service) {
        return crate::win32::kernel32::import_thunk(ctx, "user32.dll", user);
    }
    let name = *ctx.shared.borrow().nt.services.get(service as usize)?;
    crate::win32::kernel32::import_thunk(ctx, SERVICE_DLL, name)
}

/// The pseudo-DLL of system services (`service_thunk`): NTDLL's functions,
/// reached through a `syscall`.
pub const SERVICE_DLL: &str = "ntdll.dll!service";

/// Fill NTDLL's and KERNEL32's export tables (once per process, as it
/// starts): each export is a stub in its image (`export_stub`), at the
/// same place in every process.
///
/// A 32-bit process's images get them too (#194), with i386 stubs (see
/// `write_exports32`): 32-bit Firefox's sandbox broker looks its Nt*
/// functions up in NTDLL's export table and calls them.
pub fn ntdll_exports(ctx: &ApiContext, memory: &mut dyn GuestMemory) {
    use crate::kernel::memory::{KERNEL32_HANDLE32, KERNEL32_HANDLE64, NTDLL_HANDLE};
    if ctx.shared.borrow().nt.exports_written {
        return;
    }
    ctx.shared.borrow_mut().nt.exports_written = true;
    // win32u's stubs of USER32's message waits (#1602).
    super::win32u::write_win32u(ctx, memory);
    if !ctx.shared.borrow().x64 {
        let services = write_exports32(ctx, memory, NTDLL_HANDLE, "ntdll.dll", NTDLL_EXPORTS);
        ctx.shared.borrow_mut().nt.services = services;
        let large = ctx.shared.borrow().large_address_aware;
        let kernel32 = crate::kernel::memory::system_handle32(KERNEL32_HANDLE32, large);
        write_exports32(ctx, memory, kernel32, "KERNEL32.dll", KERNEL32_EXPORTS);
        return;
    }
    let services = write_exports(ctx, memory, NTDLL_HANDLE, "ntdll.dll", NTDLL_EXPORTS);
    ctx.shared.borrow_mut().nt.services = services;
    write_exports(ctx, memory, KERNEL32_HANDLE64, "KERNEL32.dll", KERNEL32_EXPORTS);
}

/// Point the program's own imports from NTDLL at NTDLL's exports, the
/// stubs in its image (`ntdll_exports`, written first), as Windows'
/// loader binds them.
///
/// Firefox's launcher process checks this before it sets up its child's
/// DLL blocklist: it walks firefox.exe's import address table for
/// ntdll.dll and fails (ERROR_INVALID_DATA, DllBlocklistInit.cpp:126)
/// unless every entry lies inside NTDLL's image; then it copies those
/// entries into the child's table, where the same addresses are NTDLL's
/// there too (#208). The subsystem's thunks lie outside every image.
/// Only the main image's table, and only names NTDLL's table exports.
pub fn bind_ntdll_imports(ctx: &ApiContext, memory: &mut dyn GuestMemory) {
    use crate::kernel::memory::NTDLL_HANDLE;
    let base = ctx.image_base;
    if base == 0 || memory.is_arm64() || memory.read_bytes(base, 2).as_deref() != Some(b"MZ") {
        return;
    }
    let Some(nt) = memory.read_u32(base + 0x3C).map(|offset| base + offset) else { return };
    // The import data directory: at 0x80 in PE32 headers, 0x90 in PE32+.
    let (wide, directory) = match memory.read_bytes(nt + 0x18, 2).as_deref() {
        Some([0x0B, 0x01]) => (false, 0x80),
        Some([0x0B, 0x02]) => (true, 0x90),
        _ => return,
    };
    if wide != (memory.ptr_size() == 8) {
        return;
    }
    let Some(imports) = memory.read_u32(nt + directory).filter(|&rva| rva != 0) else { return };
    // NTDLL's function table (the export directory is at 0x1000).
    let Some(functions) = memory.read_u32(NTDLL_HANDLE + 0x1000 + 0x1C).filter(|&rva| rva != 0) else { return };
    let services = ctx.shared.borrow().nt.services.clone();
    let size = memory.ptr_size();
    for descriptor in (0..256).map(|i| base + imports + 20 * i) {
        let (Some(names), Some(name), Some(slots)) =
            (memory.read_u32(descriptor), memory.read_u32(descriptor + 12), memory.read_u32(descriptor + 16))
        else {
            return;
        };
        if name == 0 {
            return;
        }
        if names == 0 || !crate::win32::read_cstr(memory, base + name).eq_ignore_ascii_case(b"ntdll.dll") {
            continue;
        }
        for i in 0..4096 {
            let Some(entry) = memory.read_ptr(base + names + size * i).filter(|&entry| entry != 0) else { break };
            // By ordinal: the high bit.
            if entry >> (8 * size - 1) != 0 {
                continue;
            }
            let function = crate::win32::read_cstr(memory, base + entry as u32 + 2);
            let Some(index) = services.iter().position(|s| s.as_bytes() == function.as_slice()) else { continue };
            if let Some(stub) = memory.read_u32(NTDLL_HANDLE + functions + 4 * index as u32).filter(|&rva| rva != 0) {
                let _ = memory.write_ptr(base + slots + size * i, u64::from(NTDLL_HANDLE + stub));
            }
        }
    }
}

/// The size of each export's stub in a 32-bit system DLL's image.
pub const STUB_SIZE32: u32 = 16;
/// Where a 32-bit system DLL's image has its table of system services
/// (the thunk of each export, by service number, up to the code of
/// `kernel::memory::RAISE_RETURN32`)...
pub(crate) const SERVICE_TABLE32: u32 = 0x7000;
/// ... and the routine its system call stubs call (WOW64's
/// `Wow64SystemServiceCall` in Windows).
pub const SERVICE_CALL32: u32 = 0x7FF0;

/// The i386 stub of export `index` of a 32-bit system DLL whose image is
/// at `base`, the stub at `at`: for the native system calls (`Nt…`,
/// `Zw…`) the stub of a 32-bit NTDLL under WOW64 on Windows 10,
/// `mov eax, index; mov edx, Wow64SystemServiceCall; call edx; ret 4n`,
/// which the Chromium sandbox's broker recognises (it reads those 16
/// bytes in its target, checks B8, BA, FF D2 and C2, and copies them to
/// call the function past its interception); for the rest a jump to the
/// thunk. `args` is the number of the function's 4-byte arguments.
pub fn export_stub32(name: &str, index: u32, thunk: u32, base: u32, at: u32, args: u16) -> Vec<u8> {
    let mut code = if name.starts_with("Nt") || name.starts_with("Zw") {
        let mut code = vec![0xB8];
        code.extend_from_slice(&index.to_le_bytes());
        code.push(0xBA);
        code.extend_from_slice(&(base + SERVICE_CALL32).to_le_bytes());
        code.extend_from_slice(&[0xFF, 0xD2, 0xC2]);
        code.extend_from_slice(&(args * 4).to_le_bytes());
        code
    } else {
        // jmp rel32, to the thunk.
        let mut code = vec![0xE9];
        code.extend_from_slice(&thunk.wrapping_sub(at + 5).to_le_bytes());
        code
    };
    code.resize(STUB_SIZE32 as usize, 0x90);
    code
}

/// The routine a 32-bit system call stub calls (`call edx`), the service
/// number in EAX: it drops the return address into the stub, so that the
/// function's thunk sees the stub's caller and its arguments, and jumps
/// to the thunk in the image's service table: `add esp, 4; jmp [table +
/// eax*4]`. The thunk pops the arguments and returns to the stub's
/// caller, as the stub's own `ret 4n` would have.
pub fn service_call32(base: u32) -> Vec<u8> {
    let mut code = vec![0x83, 0xC4, 0x04, 0xFF, 0x24, 0x85];
    code.extend_from_slice(&(base + SERVICE_TABLE32).to_le_bytes());
    code.resize(16, 0xCC);
    code
}

/// `write_exports` for a 32-bit process: the same tables in a PE32 image
/// (its export data directory at 0xF8), with i386 stubs
/// (`export_stub32`), whose system calls reach each function's system
/// service thunk through `service_call32` and the service table.
fn write_exports32(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    base: u32,
    dll: &str,
    exports: &[&'static str],
) -> Vec<&'static str> {
    let mut names: Vec<&'static str> = exports.to_vec();
    names.sort_unstable();
    names.dedup();
    // NTDLL's C library functions (strlen, memcpy, _strnicmp...) are
    // MSVCRT's in a 32-bit process: cdecl, the caller pops.
    let owner = |name: &str| {
        let import = ImportName::ByName(name.into());
        [dll, "msvcrt.dll"]
            .into_iter()
            .take(if dll.eq_ignore_ascii_case("ntdll.dll") { 2 } else { 1 })
            .find_map(|owner| crate::win32::arg_count(owner, &import).map(|args| (owner, args)))
    };
    let entries: Vec<(&'static str, u32, u16)> = names
        .into_iter()
        .filter_map(|name| {
            let (owner, args) = owner(name)?;
            let thunk = crate::win32::kernel32::dynamic_thunk(ctx, owner, name)?;
            Some((name, thunk, args as u16))
        })
        // (The table ends where the image's exception code is.)
        .take(((crate::kernel::memory::RAISE_RETURN32 - SERVICE_TABLE32) / 4) as usize)
        .collect();
    let count = entries.len() as u32;
    let directory = 0x1000u32;
    let functions = directory + 40;
    let name_table = functions + 4 * count;
    let ordinals = name_table + 4 * count;
    let mut strings = ordinals + 2 * count;
    let dll_name = strings;
    let _ = memory.write_bytes(base + dll_name, &[dll.as_bytes(), b"\0"].concat());
    strings += dll.len() as u32 + 1;
    let _ = memory.write_bytes(base + SERVICE_CALL32, &service_call32(base));
    for (index, &(name, thunk, args)) in entries.iter().enumerate() {
        let index = index as u32;
        let stub = 0x8000 + index * STUB_SIZE32;
        let _ = memory.write_bytes(base + stub, &export_stub32(name, index, thunk, base, base + stub, args));
        // A system call reaches the function as a system service.
        let service = (name.starts_with("Nt") || name.starts_with("Zw"))
            .then(|| crate::win32::kernel32::import_thunk(ctx, SERVICE_DLL, name))
            .flatten()
            .unwrap_or(thunk);
        let _ = memory.write_u32(base + SERVICE_TABLE32 + 4 * index, service);
        let _ = memory.write_u32(base + functions + 4 * index, stub);
        let _ = memory.write_u32(base + name_table + 4 * index, strings);
        let _ = memory.write_bytes(base + ordinals + 2 * index, &(index as u16).to_le_bytes());
        let _ = memory.write_bytes(base + strings, &[name.as_bytes(), b"\0"].concat());
        strings += name.len() as u32 + 1;
    }
    let mut header = Vec::new();
    for value in [0u32, 0, 0, dll_name, 1, count, count, functions, name_table, ordinals] {
        header.extend_from_slice(&value.to_le_bytes());
    }
    let _ = memory.write_bytes(base + directory, &header);
    // The export data directory of the optional header (PE32 at 0x98).
    let _ = memory.write_u32(base + 0x98 + 96, directory);
    let _ = memory.write_u32(base + 0x98 + 100, strings - directory);
    entries.into_iter().map(|(name, _, _)| name).collect()
}

/// FlushInstructionCache, GetModuleHandleW, GetSystemInfo and
/// VirtualProtect there, for the DLL blocklist of its children).
/// GetProcAddress serves all of KERNEL32's functions.
const KERNEL32_EXPORTS: &[&str] = &[
    "CloseHandle", "CreateEventW", "CreateFileW", "CreateThread", "DuplicateHandle", "ExitProcess",
    "FlushInstructionCache", "FreeLibrary", "GetCurrentProcess", "GetCurrentProcessId", "GetCurrentThread",
    "GetCurrentThreadId", "GetLastError", "GetModuleFileNameW", "GetModuleHandleA", "GetModuleHandleExW",
    "GetModuleHandleW", "GetProcAddress", "GetProcessHeap", "GetSystemInfo", "GetTickCount", "HeapAlloc",
    "HeapFree", "IsWow64Process", "LoadLibraryA", "LoadLibraryExW", "LoadLibraryW", "OutputDebugStringW",
    "SetLastError", "Sleep", "TerminateProcess", "VirtualAlloc", "VirtualFree", "VirtualProtect", "VirtualQuery",
    "WaitForSingleObject",
];

/// Write the export table of the subsystem's DLL `dll` (`exports`, those
/// it implements) into its image at `base`: the directory at 0x1000, then
/// the function, name and ordinal tables, the names, and the stubs from
/// 0x8000. Returns the names exported, in their order.
fn write_exports(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    base: u32,
    dll: &str,
    exports: &[&'static str],
) -> Vec<&'static str> {
    let mut names: Vec<&'static str> = exports
        .iter()
        .copied()
        .filter(|name| crate::win32::has_implementation(dll, &ImportName::ByName((*name).into())))
        .collect();
    names.sort_unstable();
    names.dedup();
    let thunks: Vec<(&'static str, u32)> = names
        .into_iter()
        .filter_map(|name| crate::win32::kernel32::dynamic_thunk(ctx, dll, name).map(|thunk| (name, thunk)))
        .collect();
    let count = thunks.len() as u32;
    let directory = 0x1000u32;
    let functions = directory + 40;
    let name_table = functions + 4 * count;
    let ordinals = name_table + 4 * count;
    let mut strings = ordinals + 2 * count;
    let dll_name = strings;
    let _ = memory.write_bytes(base + dll_name, &[dll.as_bytes(), b"\0"].concat());
    strings += dll.len() as u32 + 1;
    let arm64 = memory.is_arm64()
        || ctx.shared.borrow().arm64
        || memory.read_bytes(base + 0x84, 2).as_deref()
            == Some(&crate::kernel::pe::IMAGE_FILE_MACHINE_ARM64.to_le_bytes());
    let machine = if arm64 {
        let _ = memory.write_bytes(base + 0x84, &crate::kernel::pe::IMAGE_FILE_MACHINE_ARM64.to_le_bytes());
        crate::kernel::pe::IMAGE_FILE_MACHINE_ARM64
    } else {
        crate::kernel::pe::IMAGE_FILE_MACHINE_AMD64
    };
    let stub_stride = if arm64 { 16 } else { STUB_SIZE };
    // (KERNEL32's own begin with a jump on Windows too, to KERNELBASE's.)
    let functions_here = !arm64 && dll.eq_ignore_ascii_case("ntdll.dll");
    for (index, (name, thunk)) in thunks.iter().enumerate() {
        let index = index as u32;
        let stub = 0x8000 + index * stub_stride;
        let service = name.starts_with("Nt") || name.starts_with("Zw");
        let code = if functions_here && !service { function_stub(*thunk) } else { export_stub_for(machine, name, index, *thunk) };
        let _ = memory.write_bytes(base + stub, &code);
        let _ = memory.write_u32(base + functions + 4 * index, stub);
        let _ = memory.write_u32(base + name_table + 4 * index, strings);
        let _ = memory.write_bytes(base + ordinals + 2 * index, &(index as u16).to_le_bytes());
        let _ = memory.write_bytes(base + strings, &[name.as_bytes(), b"\0"].concat());
        strings += name.len() as u32 + 1;
    }
    let mut header = Vec::new();
    for value in [0u32, 0, 0, dll_name, 1, count, count, functions, name_table, ordinals] {
        header.extend_from_slice(&value.to_le_bytes());
    }
    let _ = memory.write_bytes(base + directory, &header);
    // The export data directory of the optional header (PE32+ at 0x98).
    let _ = memory.write_u32(base + 0x98 + 112, directory);
    let _ = memory.write_u32(base + 0x98 + 116, strings - directory);
    thunks.into_iter().map(|(name, _)| name).collect()
}
