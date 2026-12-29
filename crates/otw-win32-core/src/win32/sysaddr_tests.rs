//! Each system function has one address, whoever asks, and a hook library
//! can detour it there (#2530). (`nt::exports_tests` compares them with
//! what a walk of an export table finds.)

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::kernel::{iat::THUNK_STRIDE, thunk::testing::detour};
use crate::win32::nt6::testing::{x64, Calls, Sparse};

/// The thunks of the program's import slots, and of the dynamic ones.
const PROGRAM: u32 = 0x7000_0000;
const DYNAMIC: u32 = 0x7080_0000;
/// The program's import address table.
const SLOTS: u32 = 0x0040_2000;

/// What MPC-HC 2.8.7 hooks as it starts (mplayerc.cpp), as it imports it.
const MPC_HC: [(&str, &str); 7] = [
    ("KERNEL32.dll", "IsDebuggerPresent"),
    ("KERNEL32.dll", "CreateFileW"),
    ("KERNEL32.dll", "DeviceIoControl"),
    ("USER32.dll", "ScrollWindowEx"),
    ("GDI32.dll", "BitBlt"),
    ("GDI32.dll", "GdiAlphaBlend"),
    ("UxTheme.dll", "DrawThemeBackground"),
];

/// Functions of each kind: machine code of OTW's, stubs in NTDLL's and
/// KERNEL32's images.
const OTHERS: [(&str, &str); 4] =
    [("KERNEL32.dll", "GetLastError"), ("KERNEL32.dll", "HeapAlloc"), ("KERNEL32.dll", "VirtualProtect"), ("ntdll.dll", "RtlAllocateHeap")];

/// A process that has started, its program importing `imports`.
fn process(width: Width, imports: &[(&str, &str)]) -> (ApiContext, Calls) {
    let (mut ctx, _) = x64();
    ctx.shared.borrow_mut().x64 = width != Width::X86;
    ctx.shared.borrow_mut().arm64 = width == Width::Arm64;
    ctx.builtin = std::rc::Rc::new([("__dynamic_base".to_owned(), DYNAMIC)].into_iter().collect());
    let size = if width == Width::X86 { 4 } else { 8 };
    let mut memory = Calls::new(Sparse::new(size));
    memory.arm64 = width == Width::Arm64;
    let images = match width {
        Width::X86 => crate::kernel::memory::system_images32(),
        Width::X64 => crate::kernel::memory::system_images64(),
        Width::Arm64 => crate::kernel::memory::system_images64_for(crate::kernel::pe::IMAGE_FILE_MACHINE_ARM64),
    };
    for (base, _, headers) in images {
        memory.write_bytes(base, &headers).unwrap();
    }
    for (index, (dll, name)) in imports.iter().enumerate() {
        let index = index as u32;
        let (slot_va, thunk_va) = (SLOTS + index * size, PROGRAM + index * THUNK_STRIDE);
        memory.write_ptr(slot_va, thunk_va.into()).unwrap();
        let entry = IatEntry { dll: (*dll).to_owned(), name: ImportName::ByName((*name).to_owned()), slot_va, thunk_va };
        ctx.shared.borrow_mut().sysaddr.imports.push(entry);
    }
    // (As `SystemCalls::starting`.)
    note_thunks(&ctx);
    crate::win32::nt::ntdll_exports(&ctx, &mut memory);
    bind_imports(&ctx, &mut memory);
    (ctx, memory)
}

fn slot(memory: &mut Calls, index: usize) -> u32 {
    let size = memory.ptr_size();
    memory.read_ptr(SLOTS + index as u32 * size).unwrap() as u32
}

/// GetProcAddress(GetModuleHandle(`dll`), `name`).
fn get_proc_address(ctx: &ApiContext, memory: &mut Calls, dll: &str, name: &str) -> Option<u32> {
    memory.write_bytes(0x100, &[dll.as_bytes(), b"\0"].concat()).unwrap();
    let handle = ImportName::ByName("GetModuleHandleA".into());
    let module = crate::win32::dispatch_with_memory(ctx, memory, "KERNEL32.dll", &handle, &[0x100], 0).unwrap().value;
    let module = if module == 0 {
        let load = ImportName::ByName("LoadLibraryA".into());
        crate::win32::dispatch_with_memory(ctx, memory, "KERNEL32.dll", &load, &[0x100], 0).unwrap().value
    } else {
        module
    };
    assert_ne!(module, 0, "{dll}");
    crate::win32::module::proc_address(ctx, memory, module, &ImportName::ByName(name.into()), 0)
}

/// The bytes at a function's address: a thunk's are the kernel's to write.
fn code_at(memory: &mut Calls, width: Width, at: u32) -> Vec<u8> {
    if (PROGRAM..DYNAMIC + 0x80_0000).contains(&at) {
        assert_eq!(at % THUNK_STRIDE, 0);
        return width.thunk().to_vec();
    }
    memory.read_bytes(at, 32).unwrap()
}

#[test]
fn a_function_has_one_address_and_it_can_be_detoured() {
    for width in [Width::X86, Width::X64, Width::Arm64] {
        // Each imported twice, as by two objects of a program.
        let once: Vec<(&str, &str)> = MPC_HC.into_iter().chain(OTHERS).collect();
        let imports = [once.clone(), once.clone()].concat();
        let (ctx, mut memory) = process(width, &imports);
        for (index, (dll, name)) in once.iter().enumerate() {
            let at = slot(&mut memory, index);
            assert_eq!(slot(&mut memory, index + once.len()), at, "{width:?} {dll}!{name}: the other slot");
            assert_eq!(get_proc_address(&ctx, &mut memory, dll, name), Some(at), "{width:?} {dll}!{name}: GetProcAddress");
            // A DLL loaded later, and one that imports it in lower case.
            let import = ImportName::ByName((*name).to_owned());
            for dll in [dll.to_string(), dll.to_ascii_lowercase()] {
                assert_eq!(of_import(&ctx, &mut memory, &dll, &import), Some(at), "{width:?} {dll}!{name}: another module's import");
            }
            let code = code_at(&mut memory, width, at);
            assert_eq!(&code[..width.prologue().len()], width.prologue(), "{width:?} {dll}!{name}");
            let made = detour(width, &code, at.into(), 0x40_1000, 0x50_0000).unwrap_or_else(|| panic!("{width:?} {dll}!{name}: no detour"));
            assert!(made.patch.len() <= width.prologue().len(), "{width:?} {dll}!{name}: its own code is left");
        }
        // No two functions at one address.
        let mut all: Vec<u32> = (0..once.len()).map(|index| slot(&mut memory, index)).collect();
        all.sort_unstable();
        all.dedup();
        assert_eq!(all.len(), once.len(), "{width:?}");
    }
}

#[test]
fn a_function_the_program_does_not_import_has_one_address_too() {
    for width in [Width::X86, Width::X64] {
        let (ctx, mut memory) = process(width, &[]);
        for (dll, name) in MPC_HC.into_iter().chain(OTHERS) {
            let first = get_proc_address(&ctx, &mut memory, dll, name).unwrap();
            let import = ImportName::ByName(name.to_owned());
            assert_eq!(of_import(&ctx, &mut memory, dll, &import), Some(first), "{width:?} {dll}!{name}");
            assert_eq!(get_proc_address(&ctx, &mut memory, dll, name), Some(first), "{width:?} {dll}!{name}: again");
        }
    }
}

#[test]
fn a_function_is_the_same_by_each_of_its_names() {
    for width in [Width::X86, Width::X64] {
        let (ctx, mut memory) = process(width, &[("api-ms-win-core-file-l1-1-0.dll", "CreateFileW"), ("KERNEL32.dll", "CreateFileW")]);
        assert_eq!(slot(&mut memory, 0), slot(&mut memory, 1), "{width:?}: its API set's");
        for ((dll, name), (same_dll, same)) in [
            (("ntdll.dll", "NtClose"), ("ntdll.dll", "ZwClose")),
            (("KERNEL32.dll", "HeapAlloc"), ("api-ms-win-core-heap-l1-1-0.dll", "HeapAlloc")),
            (("KERNEL32.dll", "GetTickCount"), ("KERNELBASE.dll", "GetTickCount")),
            // (As uxtheme.lib binds a program to it, #2588.)
            (("UxTheme.dll", "DrawThemeBackgroundEx"), ("uxtheme.dll", "#47")),
        ] {
            let first = of(&ctx, &mut memory, dll, name);
            assert!(first.is_some(), "{width:?} {dll}!{name}");
            assert_eq!(first, of(&ctx, &mut memory, same_dll, same), "{width:?} {dll}!{name}, {same_dll}!{same}");
        }
    }
}

#[test]
fn an_import_otw_does_not_have_keeps_its_own_thunk() {
    let (ctx, mut memory) = process(Width::X86, &[("KERNEL32.dll", "NoSuchFunctionAtAll"), ("KERNEL32.dll", "DeviceIoControl")]);
    assert_eq!(slot(&mut memory, 0), PROGRAM, "the call names the function that is missing");
    assert_eq!(slot(&mut memory, 1), PROGRAM + THUNK_STRIDE);
    assert_eq!(get_proc_address(&ctx, &mut memory, "KERNEL32.dll", "NoSuchFunctionAtAll"), None);
    // A module's that is loaded later gets one that says so as well.
    let missing = ImportName::ByName("AnotherOneMissing".into());
    assert!(of_import(&ctx, &mut memory, "KERNEL32.dll", &missing).is_some_and(|at| at >= DYNAMIC));
}

#[test]
fn a_slot_that_holds_no_thunk_is_left_alone() {
    // (An import of a variable: `ApiContext::for_image` leaves it out, as
    // it does a DLL's of the program's own.)
    let (ctx, mut memory) = process(Width::X64, &[]);
    memory.write_ptr(SLOTS, 0x1234_5678).unwrap();
    bind_imports(&ctx, &mut memory);
    assert_eq!(slot(&mut memory, 0), 0x1234_5678);
}

#[test]
fn the_slow_path_of_machine_code_goes_past_the_detour() {
    // HeapAlloc's code ends in a jump to its system call: were that the
    // start of the function's thunk, it would still be no address of the
    // function; it is the `int 0x80` itself, as a stub's jump is.
    let (ctx, mut memory) = process(Width::X64, &OTHERS);
    let stub = crate::win32::nt::service_thunk(&ctx, 0).unwrap();
    assert_eq!(crate::kernel::syscall::SystemCalls::service_thunk(&ctx, 0), Some(Width::X64.call_of(stub.into())));
    let at = slot(&mut memory, 3);
    let code = memory.read_bytes(at, 32).unwrap();
    assert_eq!(code[16..22], [0xFF, 0x25, 0, 0, 0, 0]);
    let target = u64::from_le_bytes(code[22..30].try_into().unwrap());
    if target >= u64::from(PROGRAM) {
        assert_eq!(target % u64::from(THUNK_STRIDE), u64::from(Width::X64.call()));
    }
}

#[test]
fn the_pages_a_detour_needs_are_committed_and_may_be_made_writable() {
    // MinHook asks VirtualQuery whether the target can run, and
    // VirtualProtect for its page; the thunks and OTW's machine code are
    // mapped memory that is no image's and no reservation's.
    struct Mapped(Sparse);
    impl GuestMemory for Mapped {
        fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
            self.0.read_bytes(va, len)
        }
        fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
            self.0.write_bytes(va, bytes)
        }
        fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
            self.0.write_u32(va, value)
        }
        fn mapped(&mut self) -> Vec<(u64, u64)> {
            vec![(PROGRAM.into(), u64::from(PROGRAM) + 0x1FFF)]
        }
    }
    use crate::win32::vmem;
    let ctx = ApiContext::default();
    let mut memory = Mapped(Sparse::new(4));
    let at = PROGRAM + 0x1000 + 5 * THUNK_STRIDE;
    let [base, _, _, _, state, protect, _] = vmem::query(&ctx, &mut memory, at);
    assert_eq!((base, state, protect), (PROGRAM + 0x1000, 0x1000, 0x40), "MEM_COMMIT, PAGE_EXECUTE_READWRITE");
    assert_eq!(vmem::protect(&ctx, &mut memory, at, 5, 0x40), Some(0x40), "the old protection");
    assert_ne!(vmem::executable(&ctx, &mut memory, at.into()), Some(false));
}
