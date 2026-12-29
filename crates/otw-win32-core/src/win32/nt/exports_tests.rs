//! Tests of the system DLLs' export tables, stubs and lookups in 64-bit and 32-bit processes.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use crate::win32::GuestMemory;

/// A process (64- or 32-bit) whose dynamic thunks start at 0x7000_0000.
pub(super) fn with_thunks(x64: bool) -> (crate::win32::ApiContext, crate::win32::nt6::testing::Sparse) {
    let (mut ctx, _) = crate::win32::nt6::testing::x64();
    ctx.shared.borrow_mut().x64 = x64;
    ctx.builtin = std::rc::Rc::new([("__dynamic_base".to_owned(), 0x7000_0000)].into_iter().collect());
    (ctx, crate::win32::nt6::testing::Sparse::new(if x64 { 8 } else { 4 }))
}

/// GetModuleHandle(`name`).
pub(super) fn module_handle(ctx: &crate::win32::ApiContext, memory: &mut crate::win32::nt6::testing::Sparse, name: &str) -> u32 {
    use crate::win32::GuestMemory;
    let _ = memory.write_bytes(0x100, &[name.as_bytes(), b"\0"].concat());
    let name = crate::kernel::pe::ImportName::ByName("GetModuleHandleA".into());
    crate::win32::dispatch_with_memory(ctx, memory, "KERNEL32.dll", &name, &[0x100], 0).unwrap().value
}

/// The RVA of export `name` of the module at `module`, found as
/// Firefox's `PEExportSection` finds it: the headers checked, then a
/// binary search of the export names.
pub(super) fn export_rva(memory: &mut crate::win32::nt6::testing::Sparse, module: u32, name: &str) -> Option<u32> {
    use crate::win32::GuestMemory;
    if memory.read_bytes(module, 2)? != b"MZ" {
        return None;
    }
    let nt = module + memory.read_u32(module + 0x3C)?;
    if memory.read_bytes(nt, 4)? != b"PE\0\0" {
        return None;
    }
    // The data directories: at 0x88 in PE32+ headers, 0x78 in PE32.
    let data = match memory.read_bytes(nt + 0x18, 2)?.as_slice() {
        [0x0B, 0x02] => 0x88,
        [0x0B, 0x01] => 0x78,
        _ => return None,
    };
    let (directory, size) = (memory.read_u32(nt + data)?, memory.read_u32(nt + data + 4)?);
    if directory == 0 || size == 0 {
        return None;
    }
    let at = |memory: &mut crate::win32::nt6::testing::Sparse, offset: u32| memory.read_u32(module + directory + offset);
    let (count, functions, names, ordinals) = (at(memory, 0x18)?, at(memory, 0x1C)?, at(memory, 0x20)?, at(memory, 0x24)?);
    let (mut low, mut high) = (0, count);
    while low < high {
        let middle = (low + high) / 2;
        let at_name = module + memory.read_u32(module + names + 4 * middle)?;
        let text = crate::win32::read_cstr(memory, at_name);
        match text.as_slice().cmp(name.as_bytes()) {
            std::cmp::Ordering::Equal => {
                let ordinal = u32::from(u16::from_le_bytes(memory.read_bytes(module + ordinals + 2 * middle, 2)?.try_into().ok()?));
                return memory.read_u32(module + functions + 4 * ordinal);
            }
            std::cmp::Ordering::Less => low = middle + 1,
            std::cmp::Ordering::Greater => high = middle,
        }
    }
    None
}

#[test]
fn kernel32_in_a_64_bit_process_has_headers_and_exports_at_its_handle() {
    // Firefox (as its sandbox starts its children) reads KERNEL32's
    // headers at GetModuleHandleW(L"kernel32.dll") and looks four
    // functions up in its export table; it was handed Windows 95's
    // handle, 0xBFF70000, which is no image in a 64-bit process.
    use crate::kernel::memory::{system_images64, KERNEL32_HANDLE64};
    use crate::win32::GuestMemory;
    let (ctx, mut memory) = with_thunks(true);
    for (base, _, headers) in system_images64() {
        let _ = memory.write_bytes(base, &headers);
    }
    let handle = module_handle(&ctx, &mut memory, "kernel32.dll");
    assert_eq!(handle, KERNEL32_HANDLE64);
    assert_eq!(module_handle(&ctx, &mut memory, "KERNEL32"), handle);
    for name in ["FlushInstructionCache", "GetModuleHandleW", "GetSystemInfo", "VirtualProtect"] {
        let rva = export_rva(&mut memory, handle, name).unwrap_or_else(|| panic!("{name} not exported"));
        // Its stub, in the image, is the function GetProcAddress gives
        // (#2530): a prologue, then a jump (jmp [rip+0]) to its code.
        let stub = memory.read_bytes(handle + rva, 30).unwrap();
        assert_eq!(&stub[..16], crate::kernel::thunk::Width::X64.prologue(), "{name}");
        assert_eq!(stub[16..22], [0xFF, 0x25, 0, 0, 0, 0], "{name}");
        assert_ne!(u64::from_le_bytes(stub[22..30].try_into().unwrap()), 0, "{name}");
        let import = crate::kernel::pe::ImportName::ByName(name.into());
        let address = crate::win32::module::proc_address(&ctx, &mut memory, handle, &import, 0);
        assert_eq!(address, Some(handle + rva), "{name}");
    }
    // GetModuleFileName and the like know the handle.
    assert_eq!(crate::win32::kernel32::system_module_name(handle), Some("KERNEL32.dll"));
    // LoadLibrary gives the same handle.
    let _ = memory.write_bytes(0x300, b"kernel32.dll\0");
    let load = crate::kernel::pe::ImportName::ByName("LoadLibraryA".into());
    assert_eq!(crate::win32::dispatch_with_memory(&ctx, &mut memory, "KERNEL32.dll", &load, &[0x300], 0).unwrap().value, handle);
}

#[test]
fn kernel32s_exports_are_at_the_same_places_in_every_64_bit_process() {
    // Firefox finds the functions' RVAs in its own process and calls
    // them at KERNEL32's base plus those RVAs in its children.
    let (first, mut first_memory) = with_thunks(true);
    let (second, mut second_memory) = with_thunks(true);
    // The second process has made other dynamic thunks first.
    let _ = crate::win32::kernel32::dynamic_thunk(&second, "KERNEL32.dll", "GetTickCount");
    for memory in [&mut first_memory, &mut second_memory] {
        for (base, _, headers) in crate::kernel::memory::system_images64() {
            let _ = crate::win32::GuestMemory::write_bytes(memory, base, &headers);
        }
    }
    super::ntdll_exports(&first, &mut first_memory);
    super::ntdll_exports(&second, &mut second_memory);
    let base = crate::kernel::memory::KERNEL32_HANDLE64;
    for name in ["FlushInstructionCache", "GetModuleHandleW", "GetSystemInfo", "VirtualProtect"] {
        let rva = export_rva(&mut first_memory, base, name);
        assert!(rva.is_some(), "{name}");
        assert_eq!(rva, export_rva(&mut second_memory, base, name), "{name}");
    }
}

/// GetProcAddress(`module`, `name`).
pub(super) fn proc_address(ctx: &crate::win32::ApiContext, memory: &mut crate::win32::nt6::testing::Sparse, module: u32, name: &str) -> u32 {
    use crate::win32::GuestMemory;
    let _ = memory.write_bytes(0x10400, &[name.as_bytes(), b"\0"].concat());
    let import = crate::kernel::pe::ImportName::ByName("GetProcAddress".into());
    crate::win32::dispatch_with_memory(ctx, memory, "KERNEL32.dll", &import, &[module, 0x10400], 0).unwrap().value
}

#[test]
fn parking_lot_finds_wait_on_address_through_its_api_set() {
    // Rust's parking_lot (Firefox's xul.dll) picks its thread parker
    // with GetModuleHandleA("api-ms-win-core-synch-l1-2-0.dll") and
    // GetProcAddress; with neither that nor NT keyed events it stops
    // the program ("parking_lot requires either NT Keyed Events
    // (WinXP+) or WaitOnAddress/WakeByAddress (Win8+)").
    let (ctx, mut memory) = with_thunks(true);
    let synch = module_handle(&ctx, &mut memory, "api-ms-win-core-synch-l1-2-0.dll");
    assert_eq!(synch, crate::kernel::memory::KERNELBASE_HANDLE64);
    for name in ["WaitOnAddress", "WakeByAddressSingle", "WakeByAddressAll"] {
        assert_ne!(proc_address(&ctx, &mut memory, synch, name), 0, "{name}");
    }
    // KERNELBASE, where the API set lives on Windows, and without the
    // extension.
    assert_eq!(module_handle(&ctx, &mut memory, "KERNELBASE.dll"), synch);
    assert_eq!(module_handle(&ctx, &mut memory, "api-ms-win-core-synch-l1-2-0"), synch);
    // A DLL that is not there still is not.
    assert_eq!(module_handle(&ctx, &mut memory, "no-such-library.dll"), 0);
    assert_eq!(module_handle(&ctx, &mut memory, "ext-ms-win-no-such-set-l1-1-0.dll"), 0);
}

#[test]
fn get_proc_address_finds_what_firefox_looks_up_at_start() {
    // #108, #114: Firefox looks these up with GetProcAddress in its
    // first minutes and takes a fallback for each one that is missing
    // (98 misses in a run, before OTW had them). Existing is part of
    // the answer: each is found in the DLL Windows has it in.
    let (ctx, mut memory) = with_thunks(true);
    for (dll, names) in [
        (
            "kernel32.dll",
            &[
                "GetCurrentPackageId", "GetCurrentPackageFamilyName", "VirtualAlloc2", "SetProcessDEPPolicy",
                "IsUserCetAvailableInEnvironment", "QueryInterruptTime", "PrefetchVirtualMemory",
                "GetCurrentThreadStackLimits", "SetProcessInformation", "BaseThreadInitThunk", "IsValidLocaleName",
                "FlsGetValue2",
            ][..],
        ),
        ("api-ms-win-core-apiquery-l2-1-0.dll", &["ApiSetQueryApiSetPresence"][..]),
        ("user32.dll", &["GetPointerInfo", "GetPointerPenInfo", "IsWindowArranged"][..]),
        ("gdi32.dll", &["D3DKMTQueryStatistics"][..]),
        ("ole32.dll", &["CoIncrementMTAUsage"][..]),
        ("msctf.dll", &["SetInputScopes"][..]),
        ("dbghelp.dll", &["MiniDumpWriteDump"][..]),
    ] {
        let module = module_handle(&ctx, &mut memory, dll);
        assert_ne!(module, 0, "{dll}");
        for name in names {
            ctx.shared.borrow_mut().last_error = 0;
            assert_ne!(proc_address(&ctx, &mut memory, module, name), 0, "{dll}!{name}");
            assert_eq!(ctx.shared.borrow().last_error, 0, "{dll}!{name}");
        }
    }
    // A name none of them has is still not found.
    let kernel32 = module_handle(&ctx, &mut memory, "kernel32.dll");
    assert_eq!(proc_address(&ctx, &mut memory, kernel32, "NoSuchFunctionAtAll"), 0);
    assert_eq!(ctx.shared.borrow().last_error, 127, "ERROR_PROC_NOT_FOUND");
}

#[test]
fn shfolder_from_system32_has_shell32s_folder_functions() {
    // Inno Setup's setup (WinSCP 6.7.2's) loads C:\Windows\System32\
    // shfolder.dll by its whole path, raises "failed to load" when that
    // gives NULL, and gets SHGetFolderPathW of it (#1850).
    for x64 in [false, true] {
        let (ctx, mut memory) = with_thunks(x64);
        let path = if x64 { "C:\\WINDOWS\\System32\\shfolder.dll" } else { "C:\\WINDOWS\\SYSTEM32\\SHFOLDER.DLL" };
        let _ = memory.write_bytes(0x100, &[path.as_bytes(), b"\0"].concat());
        let load = crate::kernel::pe::ImportName::ByName("LoadLibraryA".into());
        let module = crate::win32::dispatch_with_memory(&ctx, &mut memory, "KERNEL32.dll", &load, &[0x100], 0).unwrap().value;
        assert_ne!(module, 0, "{path}");
        assert_eq!(module, module_handle(&ctx, &mut memory, "shell32.dll"), "SHELL32's");
        for name in ["SHGetFolderPathW", "SHGetFolderPathA"] {
            assert_ne!(proc_address(&ctx, &mut memory, module, name), 0, "{name}");
        }
    }
}

#[test]
fn get_proc_address_finds_the_ui_language_functions_delphi_calls() {
    // The Delphi run-time (Inno Setup 6's setup stub, 32-bit) looks these
    // up in kernel32.dll at start and calls them without checking for
    // NULL: GetThreadUILanguage's 0 was a call to address 0 (#1850). The
    // rest are what it and other programs import of the same family.
    for x64 in [false, true] {
        let (ctx, mut memory) = with_thunks(x64);
        let kernel32 = module_handle(&ctx, &mut memory, "kernel32.dll");
        assert_ne!(kernel32, 0);
        for name in [
            "GetThreadPreferredUILanguages", "SetThreadPreferredUILanguages", "GetThreadUILanguage", "SetThreadUILanguage",
            "GetProcessPreferredUILanguages", "SetProcessPreferredUILanguages", "GetUserPreferredUILanguages",
            "GetSystemPreferredUILanguages", "GetCPInfoExW", "GetCPInfoExA", "GetSystemWindowsDirectoryW",
            "GetSystemWindowsDirectoryA", "EnumCalendarInfoW", "EnumCalendarInfoA", "EnumCalendarInfoExW", "EnumCalendarInfoExA",
            "EnumCalendarInfoExEx",
        ] {
            assert_ne!(proc_address(&ctx, &mut memory, kernel32, name), 0, "{name} ({} bits)", if x64 { 64 } else { 32 });
        }
    }
}

#[test]
fn kernel32_does_not_export_wait_on_address_as_on_windows() {
    // VLC 3's libvlccore (DllMain) looks WaitOnAddress,
    // WakeByAddressAll and WakeByAddressSingle up in KERNEL32; only
    // when they are missing, as on Windows, does it look up
    // InitializeConditionVariable, which it then calls. Found, VLC
    // called a null pointer (#126). They are KERNELBASE's, through
    // its API set.
    for x64 in [true, false] {
        let (ctx, mut memory) = with_thunks(x64);
        let kernel32 = module_handle(&ctx, &mut memory, "kernel32.dll");
        for name in ["WaitOnAddress", "WakeByAddressSingle", "WakeByAddressAll"] {
            ctx.shared.borrow_mut().last_error = 0;
            assert_eq!(proc_address(&ctx, &mut memory, kernel32, name), 0, "{name} (x64: {x64})");
            assert_eq!(ctx.shared.borrow().last_error, 127, "ERROR_PROC_NOT_FOUND");
        }
        // KERNEL32's other functions are there, and the condition
        // variables VLC then looks up.
        for name in ["InitializeConditionVariable", "SleepConditionVariableCS", "WakeAllConditionVariable", "GetTickCount"] {
            assert_ne!(proc_address(&ctx, &mut memory, kernel32, name), 0, "{name} (x64: {x64})");
        }
        // KERNELBASE is a module of its own, with both kinds; its
        // KERNEL32 functions are the same as KERNEL32's.
        let kernelbase = module_handle(&ctx, &mut memory, "KERNELBASE.dll");
        assert_ne!(kernelbase, 0);
        assert_ne!(kernelbase, kernel32);
        assert_eq!(module_handle(&ctx, &mut memory, "api-ms-win-core-synch-l1-2-0.dll"), kernelbase);
        assert_eq!(crate::win32::kernel32::system_module_name(kernelbase), Some("KERNELBASE.dll"));
        if x64 {
            assert_ne!(proc_address(&ctx, &mut memory, kernelbase, "WaitOnAddress"), 0);
        }
        assert_eq!(proc_address(&ctx, &mut memory, kernelbase, "GetTickCount"), proc_address(&ctx, &mut memory, kernel32, "GetTickCount"));
        // LoadLibrary of the API set: KERNELBASE too.
        use crate::win32::GuestMemory;
        let _ = memory.write_bytes(0x300, b"api-ms-win-core-synch-l1-2-0.dll\0");
        let load = crate::kernel::pe::ImportName::ByName("LoadLibraryA".into());
        assert_eq!(crate::win32::dispatch_with_memory(&ctx, &mut memory, "KERNEL32.dll", &load, &[0x300], 0).unwrap().value, kernelbase);
    }
}

#[test]
fn kernelbase_has_headers_of_its_own_in_a_64_bit_process() {
    use crate::kernel::memory::{system_images64, KERNEL32_HANDLE64, KERNEL32_SIZE64, KERNELBASE_HANDLE64};
    let images = system_images64();
    let (base, size, headers) = &images[2];
    assert_eq!(*base, KERNELBASE_HANDLE64);
    assert!(KERNEL32_HANDLE64 + KERNEL32_SIZE64 <= *base, "clear of KERNEL32's image");
    assert!(u64::from(*base) + u64::from(*size) <= 1 << 32);
    assert_eq!(&headers[..2], b"MZ");
    let image_base = u64::from_le_bytes(headers[0x98 + 24..0x98 + 32].try_into().unwrap());
    assert_eq!(image_base, u64::from(KERNELBASE_HANDLE64));
}

#[test]
fn parking_lot_finds_nt_keyed_events_in_ntdll() {
    let (ctx, mut memory) = with_thunks(true);
    let ntdll = module_handle(&ctx, &mut memory, "ntdll.dll");
    assert_eq!(ntdll, crate::kernel::memory::NTDLL_HANDLE);
    for name in ["NtCreateKeyedEvent", "NtReleaseKeyedEvent", "NtWaitForKeyedEvent"] {
        assert_ne!(proc_address(&ctx, &mut memory, ntdll, name), 0, "{name}");
    }
}

#[test]
fn the_lookups_give_the_same_answers_from_every_thread() {
    // Issue #92: it failed in one thread of many, while modules
    // loaded. The answers depend on nothing a thread has.
    use crate::win32::GuestMemory;
    struct Thread<'a>(&'a mut crate::win32::nt6::testing::Sparse, u32);
    impl GuestMemory for Thread<'_> {
        fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
            self.0.read_bytes(va, len)
        }
        fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
            self.0.write_bytes(va, bytes)
        }
        fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
            self.0.write_u32(va, value)
        }
        fn ptr_size(&self) -> u32 {
            8
        }
        fn current_thread(&self) -> u32 {
            self.1
        }
    }
    let (ctx, mut memory) = with_thunks(true);
    let mut answers = Vec::new();
    for thread in [1, 7, 1, 7] {
        let mut memory = Thread(&mut memory, thread);
        let _ = memory.write_bytes(0x100, b"api-ms-win-core-synch-l1-2-0.dll\0");
        let name = crate::kernel::pe::ImportName::ByName("GetModuleHandleA".into());
        let synch = crate::win32::dispatch_with_memory(&ctx, &mut memory, "KERNEL32.dll", &name, &[0x100], 0).unwrap().value;
        let _ = memory.write_bytes(0x10400, b"WaitOnAddress\0");
        let name = crate::kernel::pe::ImportName::ByName("GetProcAddress".into());
        let wait = crate::win32::dispatch_with_memory(&ctx, &mut memory, "KERNEL32.dll", &name, &[synch, 0x10400], 0).unwrap().value;
        answers.push((synch, wait));
    }
    assert!(answers.iter().all(|&answer| answer == answers[0] && answer.1 != 0), "{answers:x?}");
}

/// A 32-bit process with its system DLLs' headers, as the kernel maps
/// them, and the exports the subsystem writes into them as it starts.
fn process32_with_exports() -> (crate::win32::ApiContext, crate::win32::nt6::testing::Sparse) {
    let (ctx, mut memory) = with_thunks(false);
    for (base, _, headers) in crate::kernel::memory::system_images32() {
        let _ = crate::win32::GuestMemory::write_bytes(&mut memory, base, &headers);
    }
    super::ntdll_exports(&ctx, &mut memory);
    (ctx, memory)
}

/// The (DLL, function) a dynamic thunk at `address` calls.
fn thunk_target(ctx: &crate::win32::ApiContext, address: u32) -> Option<(String, String)> {
    let slot = address.checked_sub(0x7000_0000)? / crate::kernel::iat::THUNK_STRIDE;
    ctx.shared.borrow().dynamic_imports.get(slot as usize).cloned()
}

/// The functions 32-bit firefox.exe looks up in NTDLL's export table
/// for its sandbox (firefox.exe 0x4015c8, #194).
const FIREFOX32_NT_LOOKUPS: &[&str] = &[
    "NtAllocateVirtualMemory", "NtCreateFile", "NtCreateSection", "NtClose", "NtDuplicateObject",
    "NtFreeVirtualMemory", "NtMapViewOfSection", "NtOpenThread", "NtOpenProcessTokenEx", "NtProtectVirtualMemory",
    "NtQueryAttributesFile", "NtQueryFullAttributesFile", "NtQueryInformationProcess", "NtQueryObject",
    "NtQuerySection", "NtQueryVirtualMemory", "NtSetInformationFile", "NtSignalAndWaitForSingleObject",
    "NtUnmapViewOfSection", "NtWaitForSingleObject", "RtlAllocateHeap", "RtlAnsiStringToUnicodeString",
    "RtlCompareUnicodeString", "RtlCreateHeap", "RtlDestroyHeap", "RtlFreeHeap", "RtlNtStatusToDosError",
    "_strnicmp", "strlen", "wcslen", "memcpy",
];

#[test]
fn a_32_bit_ntdll_exports_what_32_bit_firefoxs_sandbox_looks_up() {
    // Without an export table the lookups gave NULL and the broker
    // thread called address 0 (#194).
    use crate::kernel::memory::{KERNEL32_HANDLE32, NTDLL_HANDLE};
    let (_ctx, mut memory) = process32_with_exports();
    for name in FIREFOX32_NT_LOOKUPS {
        let rva = export_rva(&mut memory, NTDLL_HANDLE, name);
        assert!(rva.is_some_and(|rva| rva < crate::kernel::memory::SYSTEM_IMAGE32_SIZE), "{name}: {rva:x?}");
    }
    for name in ["FlushInstructionCache", "GetModuleHandleW", "GetSystemInfo", "VirtualProtect"] {
        assert!(export_rva(&mut memory, KERNEL32_HANDLE32, name).is_some(), "{name}");
    }
}

#[test]
fn a_32_bit_nt_function_has_wow64s_system_call_stub_reaching_its_service() {
    // The Chromium sandbox's WOW64 resolver reads 16 bytes of its
    // target's stub and wants `mov eax, n; mov edx, x; call edx;
    // ret 4k`; it copies them to call the function past its
    // interception, so they must work wherever they are.
    use crate::kernel::memory::NTDLL_HANDLE;
    use crate::win32::GuestMemory;
    let (ctx, mut memory) = process32_with_exports();
    for (name, args) in [("NtCreateFile", 11u16), ("NtClose", 1), ("NtAllocateVirtualMemory", 6)] {
        let rva = export_rva(&mut memory, NTDLL_HANDLE, name).unwrap();
        let stub = memory.read_bytes(NTDLL_HANDLE + rva, 16).unwrap();
        assert_eq!((stub[0], stub[5], &stub[10..13]), (0xB8, 0xBA, &[0xFF, 0xD2, 0xC2][..]), "{name}: {stub:02x?}");
        assert_eq!(u16::from_le_bytes([stub[13], stub[14]]), args * 4, "{name} pops its arguments");
        let service = u32::from_le_bytes(stub[1..5].try_into().unwrap());
        let routine = u32::from_le_bytes(stub[6..10].try_into().unwrap());
        // add esp, 4; jmp [table + eax*4]
        let code = memory.read_bytes(routine, 10).unwrap();
        assert_eq!(&code[..6], &[0x83, 0xC4, 0x04, 0xFF, 0x24, 0x85], "{name}");
        let table = u32::from_le_bytes(code[6..10].try_into().unwrap());
        let thunk = memory.read_u32(table + 4 * service).unwrap();
        assert_eq!((thunk - 0x7000_0000) % crate::kernel::iat::THUNK_STRIDE, crate::kernel::thunk::Width::X86.call(), "{name}: its system call, past a detour");
        assert_eq!(thunk_target(&ctx, thunk), Some((super::SERVICE_DLL.to_owned(), name.to_owned())));
        let service_thunk = super::service_thunk(&ctx, service).map(|at| at + crate::kernel::thunk::Width::X86.call());
        assert_eq!(service_thunk, Some(thunk), "{name}: the service number is its index");
    }
}

#[test]
fn a_32_bit_service_is_not_handed_to_the_sandboxs_interception_again() {
    // #360: 32-bit Firefox's GPU process writes WebRender's shader
    // cache. CreateFileW is denied its low-integrity token and calls its
    // broker's interception of NtCreateFile; the interception first
    // calls the original stub, a system service. That one, denied too,
    // must fail, not call the interception again (it did, 48 levels
    // deep, until the callbacks ran out: never asking the broker).
    use crate::kernel::{memory::NTDLL_HANDLE, pe::ImportName, syscall::{Args, SystemCalls}};
    use crate::win32::security::{token, Sid, Token};
    let root = crate::win32::crt::TestDir::drive("nt-service-again").kept();
    std::fs::create_dir_all(root.join("profile/shader-cache")).unwrap();
    let (ctx, sparse) = process32_with_exports();
    let user = Token::user("U", Sid::new(5, &[21, 1, 2, 3, 1000]), false, "C:\\Users\\U", false);
    let mut low = user.restricted(&[], true, &[]);
    assert!(low.set_integrity(token::LOW));
    ctx.shared.borrow_mut().token = low;
    let mut m = crate::win32::nt6::testing::Calls::new(sparse);
    m.result = 0xC000_0022;
    // The broker's patch of NtCreateFile: `mov edx, its thunk; jmp edx`.
    let stub = NTDLL_HANDLE + export_rva(&mut m.memory, NTDLL_HANDLE, "NtCreateFile").unwrap();
    let _ = m.write_bytes(stub + 5, &[0xBA, 0x60, 0x45, 0x23, 0x01, 0xFF, 0xE2]);
    assert_eq!(crate::win32::ntfile::intercepted(&ctx, &mut m, "NtCreateFile"), Some(stub));
    let path = "C:\\profile\\shader-cache\\startup_shaders";
    let units: Vec<u8> = path.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect();
    let _ = m.write_bytes(0x2000, &units);
    let call = |m: &mut crate::win32::nt6::testing::Calls, dll: &str, name: &str, args: &[u32]| {
        let import = ImportName::ByName(name.into());
        SystemCalls::call(&ctx, m, dll, &import, &Args::narrow(args), 0).unwrap().value
    };
    // The service: NtCreateFile(&handle, GENERIC_WRITE, attributes,
    // &io, 0, 0x80, share, FILE_OPEN_IF, synchronous, 0, 0); the
    // UNICODE_STRING and 24-byte OBJECT_ATTRIBUTES of a 32-bit process.
    let native = format!("\\??\\{path}");
    let name: Vec<u8> = native.encode_utf16().flat_map(u16::to_le_bytes).collect();
    let _ = m.write_bytes(0x3000, &name);
    let _ = m.write_bytes(0x1000, &[&(name.len() as u16).to_le_bytes()[..], &(name.len() as u16 + 2).to_le_bytes(), &0x3000u32.to_le_bytes()].concat());
    let _ = m.write_bytes(0x1010, &[24u32, 0, 0x1000, 0x40, 0, 0].iter().flat_map(|v| v.to_le_bytes()).collect::<Vec<u8>>());
    let service = ctx.shared.borrow().nt.services.iter().position(|&n| n == "NtCreateFile").unwrap() as u32;
    let slot = super::service_thunk(&ctx, service).unwrap();
    let index = (slot - 0x7000_0000) / crate::kernel::iat::THUNK_STRIDE;
    let status = call(&mut m, crate::win32::DYNAMIC_DLL, &format!("slot{index}"), &[0x1100, 0x4000_0000, 0x1010, 0x1108, 0, 0x80, 7, 3, 0x60, 0, 0]);
    assert_eq!(status, 0xC000_0022, "denied");
    assert!(m.calls.is_empty(), "the service did not call the interception: {:x?}", m.calls);
    assert!(!ctx.shared.borrow().nt.in_service, "and the mark is gone after it");
    // The program's own CreateFileW: through the interception, once.
    let status = call(&mut m, "KERNEL32.dll", "CreateFileW", &[0x2000, 0x4000_0000, 7, 0, 4, 0x80, 0]);
    assert_eq!(status, u32::MAX);
    assert_eq!(m.calls.len(), 1);
    assert_eq!(m.calls[0].0, u64::from(stub));
    crate::win32::crt::TEST_DRIVE.with(|d| *d.borrow_mut() = None);
}

#[test]
fn a_32_bit_systems_other_exports_jump_to_their_thunks() {
    use crate::kernel::memory::{KERNEL32_HANDLE32, NTDLL_HANDLE};
    use crate::win32::GuestMemory;
    let (ctx, mut memory) = process32_with_exports();
    for (base, dll, name) in [(NTDLL_HANDLE, "ntdll.dll", "RtlAllocateHeap"), (NTDLL_HANDLE, "ntdll.dll", "wcslen"), (KERNEL32_HANDLE32, "KERNEL32.dll", "VirtualProtect")] {
        let at = base + export_rva(&mut memory, base, name).unwrap();
        // (After the prologue a detour copies, #2530.)
        let stub = memory.read_bytes(at, 11).unwrap();
        assert_eq!(&stub[..6], crate::kernel::thunk::Width::X86.prologue(), "{name}");
        assert_eq!(stub[6], 0xE9, "{name}: jmp rel32");
        let target = (at + 11).wrapping_add(u32::from_le_bytes(stub[7..11].try_into().unwrap()));
        assert_eq!(thunk_target(&ctx, target), Some((dll.to_owned(), name.to_owned())));
    }
}

#[test]
fn a_walk_of_an_export_table_finds_what_get_proc_address_gives() {
    // #2530: one address, so that a detour written there is every
    // caller's; and it begins with whole instructions to copy (a system
    // call's stub with Windows' own, 8 bytes of them in x64).
    use crate::kernel::memory::{system_images32, system_images64, KERNEL32_HANDLE32, KERNEL32_HANDLE64, NTDLL_HANDLE};
    use crate::kernel::thunk::{testing::room, Width};
    for (x64, kernel32) in [(false, KERNEL32_HANDLE32), (true, KERNEL32_HANDLE64)] {
        let (ctx, mut memory) = with_thunks(x64);
        for (base, _, headers) in if x64 { system_images64() } else { system_images32() } {
            memory.write_bytes(base, &headers).unwrap();
        }
        super::ntdll_exports(&ctx, &mut memory);
        let mut found = 0;
        for (base, names) in [(NTDLL_HANDLE, super::NTDLL_EXPORTS), (kernel32, &["VirtualProtect", "GetSystemInfo", "FlushInstructionCache"][..])] {
            for &name in names {
                let Some(rva) = export_rva(&mut memory, base, name) else { continue };
                assert_eq!(proc_address(&ctx, &mut memory, base, name), base + rva, "{name} (x64: {x64})");
                let service = name.starts_with("Nt") || name.starts_with("Zw");
                let size = if x64 && !service { 14 } else { 5 };
                let code = memory.read_bytes(base + rva, 16).unwrap();
                assert!(room(Width::of(x64, false), &code, size).is_some(), "{name} (x64: {x64}): {code:02x?}");
                found += 1;
            }
        }
        assert!(found > 50, "{found}");
    }
}

#[test]
fn a_32_bit_ntdlls_exports_are_at_the_same_places_in_every_process() {
    // The broker finds a stub at its own NTDLL's address and reads
    // and patches it there in its target.
    let (_, mut first) = process32_with_exports();
    let (second_ctx, mut second) = with_thunks(false);
    let _ = crate::win32::kernel32::dynamic_thunk(&second_ctx, "KERNEL32.dll", "GetTickCount");
    for (base, _, headers) in crate::kernel::memory::system_images32() {
        let _ = crate::win32::GuestMemory::write_bytes(&mut second, base, &headers);
    }
    super::ntdll_exports(&second_ctx, &mut second);
    for name in FIREFOX32_NT_LOOKUPS.iter().filter(|name| name.starts_with("Nt")) {
        let rva = export_rva(&mut first, crate::kernel::memory::NTDLL_HANDLE, name);
        assert_eq!(rva, export_rva(&mut second, crate::kernel::memory::NTDLL_HANDLE, name), "{name}");
        let stub = |memory: &mut crate::win32::nt6::testing::Sparse| crate::win32::GuestMemory::read_bytes(memory, crate::kernel::memory::NTDLL_HANDLE + rva.unwrap(), 16);
        assert_eq!(stub(&mut first), stub(&mut second), "{name}");
    }
}

#[test]
fn a_32_bit_process_keeps_windows_95s_kernel32_handle() {
    let (ctx, mut memory) = with_thunks(false);
    assert_eq!(module_handle(&ctx, &mut memory, "kernel32.dll"), 0xBFF7_0000);
}

#[test]
fn a_32_bit_process_has_headers_at_the_handles_get_module_handle_gives() {
    // The kernel maps a 32-bit process's system DLL headers where
    // GetModuleHandle says the DLLs are (#172).
    let (ctx, mut memory) = with_thunks(false);
    let bases: Vec<u32> = crate::kernel::memory::system_images32().iter().map(|image| image.0).collect();
    let handles: Vec<u32> = ["ntdll.dll", "kernel32.dll", "kernelbase.dll", "win32u.dll", "user32.dll"].iter().map(|name| module_handle(&ctx, &mut memory, name)).collect();
    assert_eq!(handles, bases);
}

#[test]
fn arm64_processes_get_arm64_export_stubs_and_skip_native_x64() {
    use crate::kernel::memory::{system_images64_for, KERNEL32_HANDLE64, NTDLL_HANDLE};
    use crate::kernel::pe::{ImportName, IMAGE_FILE_MACHINE_ARM64};
    use crate::kernel::syscall::SystemCalls;
    use crate::win32::GuestMemory;

    let (ctx, mut memory) = with_thunks(true);
    ctx.shared.borrow_mut().arm64 = true;
    assert!(ctx.native_x64("ucrtbase.dll", &ImportName::ByName("strlen".into())).is_none());
    assert!(ctx.native_x64("KERNEL32.dll", &ImportName::ByName("GetLastError".into())).is_none());

    for (base, _, headers) in system_images64_for(IMAGE_FILE_MACHINE_ARM64) {
        let _ = memory.write_bytes(base, &headers);
    }
    super::ntdll_exports(&ctx, &mut memory);

    for (base, name) in [(KERNEL32_HANDLE64, "VirtualProtect"), (NTDLL_HANDLE, "NtAllocateVirtualMemory")] {
        let rva = export_rva(&mut memory, base, name).unwrap_or_else(|| panic!("{name} not exported"));
        // Four nops, 16 bytes a detour copies; ldr x16, #8; br x16; its target.
        let stub = memory.read_bytes(base + rva, 32).unwrap();
        assert_eq!(&stub[..16], crate::kernel::thunk::Width::Arm64.prologue(), "{name}");
        assert_eq!(u32::from_le_bytes(stub[16..20].try_into().unwrap()), 0x5800_0050, "{name}");
        assert_eq!(u32::from_le_bytes(stub[20..24].try_into().unwrap()), 0xD61F_0200, "{name}");
        let target = u64::from_le_bytes(stub[24..32].try_into().unwrap());
        assert_eq!((target - 0x7000_0000) % u64::from(crate::kernel::iat::THUNK_STRIDE), 16, "{name}: its thunk's system call");
    }
}

#[test]
fn the_programs_ntdll_imports_are_bound_to_ntdlls_exports() {
    // Firefox's launcher walks firefox.exe's import address table for
    // ntdll.dll and gives up on its child's DLL blocklist unless
    // every entry lies in NTDLL's image (#208).
    use crate::kernel::memory::NTDLL_HANDLE;
    use crate::kernel::{iat::IatEntry, pe::ImportName};
    use crate::win32::GuestMemory;
    let (ctx, mut memory) = process32_with_exports();
    let functions = ["NtClose", "ZwClose", "RtlAllocateHeap", "memcpy", "NoSuchExport"];
    let slots = |i: usize| 0x40_2200 + 4 * i as u32;
    for (i, function) in functions.iter().enumerate() {
        let thunk_va = 0x6000_0000 + 0x20 * i as u32;
        memory.write_u32(slots(i), thunk_va).unwrap();
        let entry = IatEntry { dll: "NTDLL.DLL".into(), name: ImportName::ByName((*function).into()), slot_va: slots(i), thunk_va };
        ctx.shared.borrow_mut().sysaddr.imports.push(entry);
    }
    crate::win32::sysaddr::bind_imports(&ctx, &mut memory);
    // (NTDLL's table has not every `Zw` name.)
    for (i, function) in functions.iter().enumerate().filter(|(i, _)| [0, 2, 3].contains(i)) {
        let stub = NTDLL_HANDLE + export_rva(&mut memory, NTDLL_HANDLE, function).unwrap();
        assert_eq!(memory.read_u32(slots(i)), Some(stub), "{function}: NTDLL's own stub");
    }
    assert_eq!(memory.read_u32(slots(0)), memory.read_u32(slots(1)), "one function, two names");
    assert_eq!(memory.read_u32(slots(4)), Some(0x6000_0080), "not exported: left alone");
}

#[test]
fn ntdlls_rtl_vectored_names_are_exported_for_both_widths() {
    for (name, count) in [
        ("RtlAddVectoredExceptionHandler", 2),
        ("RtlRemoveVectoredExceptionHandler", 1),
        ("RtlAddVectoredContinueHandler", 2),
        ("RtlRemoveVectoredContinueHandler", 1),
    ] {
        assert_eq!(super::arg_count(name), Some(count), "{name}");
        // In NTDLL's export table (programs that read it themselves).
        assert!(super::NTDLL_EXPORTS.contains(&name), "{name}");
        // And to 32-bit callers through the stdcall path (`x86`).
        assert_eq!(crate::win32::x86::arg_count("ntdll.dll", name), Some(count), "{name}");
    }
}
