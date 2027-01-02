//! Another process's module list (#3077): its program, the core system
//! DLLs every Windows process has (`ntdll.dll`, `KERNEL32.dll`,
//! `KERNELBASE.dll`), the OTW system DLLs it imported at start or loaded
//! at run time (with those a loaded DLL from disk imports), and their
//! departure when `FreeLibrary` lets the last hold go.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::{cell::RefCell, rc::Rc};

use super::api;
use super::*;
use crate::kernel::image::Image;
use crate::kernel::memory::GuestMemory as _;
use crate::kernel::pe::testing::pe;
use crate::kernel::pe::{ImportName, PeImage};
use crate::kernel::syscall::{Args, SystemCalls};
use crate::win32::crt::TestDir;
use crate::win32::nt6::testing::{read_wide, Sparse};
use crate::win32::security::{Sid, Token};
use crate::win32::{entry_points, kernel32, SharedState, Win32Imports};

const BUFFER: u32 = 0x10_0000;
const OUT: u32 = 0x2000;
const TEXT: u32 = 0x3000;

/// Memory that gives each DLL loaded at run time a place of its own.
struct Spread {
    bytes: Sparse,
    next: u32,
}

impl GuestMemory for Spread {
    fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
        self.bytes.read_bytes(va, len)
    }
    fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
        self.bytes.write_bytes(va, bytes)
    }
    fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
        self.bytes.write_u32(va, value)
    }
    fn ptr_size(&self) -> u32 {
        self.bytes.ptr_size()
    }
    fn map_region(&mut self, _preferred: u32, _size: u32) -> Option<u32> {
        self.next += 0x10_0000;
        Some(self.next)
    }
}

fn ann() -> Token {
    Token::user("ann", Sid::new(5, &[21, 1, 2, 3, 1001]), false, "C:\\Users\\ann", false)
}

/// Start a process from `inputs` (the program first, then any companion
/// DLLs from disk) at `program_path`, lay out its images in memory, and
/// run `starting` so it publishes itself as a running process does.
fn started(
    x64: bool,
    program_path: &str,
    imports: &[(&str, &[&str])],
    companions: &[(&str, &str, &[(&str, &[&str])], &[&str])],
) -> (ApiContext, Spread, u32) {
    let exe_name = program_path.rsplit('\\').next().unwrap().to_owned();
    let mut inputs = vec![(exe_name, PeImage::parse(pe(x64, false, imports, &[])).unwrap())];
    for &(name, _, dll_imports, exports) in companions {
        inputs.push((name.to_owned(), PeImage::parse(pe(x64, true, dll_imports, exports)).unwrap()));
    }
    let pid = kobj::with(|k| k.new_pid(0, false));
    let shared = Rc::new(RefCell::new(SharedState::default()));
    {
        let mut s = shared.borrow_mut();
        s.pid = pid;
        s.token = ann();
    }
    let image = Image::load(inputs, program_path, &Win32Imports, &entry_points()).unwrap();
    let ctx = ApiContext::for_image(&image, shared);
    {
        let mut s = ctx.shared.borrow_mut();
        s.program_path = program_path.as_bytes().to_vec();
        if let Some(end) = program_path.rfind('\\') {
            s.current_dir = program_path[..end.max(3)].as_bytes().to_vec();
        }
    }
    for &(name, guest_path, _, _) in companions {
        for m in ctx.modules.borrow_mut().iter_mut() {
            if m.name.eq_ignore_ascii_case(name) {
                m.path = guest_path.as_bytes().to_vec();
            }
        }
    }
    let mut memory = Spread { bytes: Sparse::new(if x64 { 8 } else { 4 }), next: 0x3000_0000 };
    for module in &image.modules {
        module.memory.all(|at, bytes| {
            let _ = memory.write_bytes(module.image.image_base + at as u32, bytes);
            true
        });
    }
    assert_eq!(SystemCalls::starting(&ctx, &mut memory), None);
    (ctx, memory, pid)
}

fn ended(pid: u32) {
    kobj::with(|k| k.end(pid, 0));
    forget(pid);
}

fn procs_call(ctx: &ApiContext, memory: &mut Sparse, name: &str, args: &[u64]) -> u64 {
    api::call(ctx, memory, name, args).unwrap_or_else(|| panic!("{name} not handled")).wide.unwrap()
}

fn k32_call(ctx: &ApiContext, memory: &mut Spread, name: &str, args: &[u64]) -> u64 {
    let wide = memory.ptr_size() == 8;
    let packed = if wide {
        Args::new(args.to_vec(), true)
    } else {
        Args::narrow(&args.iter().map(|&a| a as u32).collect::<Vec<_>>())
    };
    let outcome = SystemCalls::call(ctx, memory, "KERNEL32.dll", &ImportName::ByName(name.into()), &packed, 0)
        .unwrap_or_else(|| panic!("{name} not handled"));
    outcome.wide.unwrap_or(u64::from(outcome.value))
}

fn write_ansi(memory: &mut Spread, text: &str) -> u64 {
    memory.write_bytes(TEXT, &[text.as_bytes(), &[0]].concat()).unwrap();
    u64::from(TEXT)
}

/// Read every MODULEENTRY32W of `pid` from `caller`: `(name, path, base, size)`.
fn snapshot_modules(caller: &ApiContext, memory: &mut Sparse, caller_x64: bool, pid: u32) -> Vec<(String, String, u64, u32)> {
    let snap = procs_call(caller, memory, "CreateToolhelp32Snapshot", &[0x8 | 0x10, u64::from(pid)]);
    assert_ne!(snap, u64::MAX);
    let (base_at, size_at, mod_at, name_at, path_at) = if caller_x64 {
        (24, 32, 40, 48, 560)
    } else {
        (20, 24, 28, 32, 544)
    };
    let mut out = Vec::new();
    let mut ok = procs_call(caller, memory, "Module32FirstW", &[snap, u64::from(BUFFER)]);
    while ok == 1 {
        let base = if caller_x64 { memory.read_u64(BUFFER + base_at).unwrap() } else { u64::from(memory.read_u32(BUFFER + base_at).unwrap()) };
        let hmod = if caller_x64 { memory.read_u64(BUFFER + mod_at).unwrap() } else { u64::from(memory.read_u32(BUFFER + mod_at).unwrap()) };
        assert_eq!(base, hmod);
        let size = memory.read_u32(BUFFER + size_at).unwrap();
        let name = read_wide(memory, BUFFER + name_at);
        let path = read_wide(memory, BUFFER + path_at);
        out.push((name, path, base, size));
        ok = procs_call(caller, memory, "Module32NextW", &[snap, u64::from(BUFFER)]);
    }
    out
}

/// Read every HMODULE `EnumProcessModules` gives for `handle`.
fn enum_bases(caller: &ApiContext, memory: &mut Sparse, caller_x64: bool, handle: u64) -> Vec<u64> {
    let ptr = if caller_x64 { 8 } else { 4 };
    assert_eq!(procs_call(caller, memory, "K32EnumProcessModules", &[handle, u64::from(BUFFER), 512, u64::from(OUT)]), 1);
    let needed = memory.read_u32(OUT).unwrap();
    assert_eq!(needed % ptr, 0);
    (0..needed / ptr)
        .map(|i| if caller_x64 { memory.read_u64(BUFFER + i * ptr).unwrap() } else { u64::from(memory.read_u32(BUFFER + i * ptr).unwrap()) })
        .collect()
}

#[test]
fn another_processs_module_list_has_its_program_the_core_dlls_and_what_it_imports() {
    for (target_x64, caller_x64, exe_path, sys_dir) in [
        (true, true, "C:\\Program Files\\PrusaSlicer\\prusa-slicer.exe", "C:\\WINDOWS\\SYSTEM"),
        (false, true, "C:\\Program Files (x86)\\Tool\\tool32.exe", "C:\\WINDOWS\\SYSTEM32"),
        (false, false, "C:\\Program Files (x86)\\Tool\\tool32.exe", "C:\\WINDOWS\\SYSTEM32"),
    ] {
        let imports: &[(&str, &[&str])] = &[
            ("KERNEL32.dll", &["GetLastError"]),
            ("USER32.dll", &["GetDesktopWindow"]),
            ("api-ms-win-crt-runtime-l1-1-0.dll", &["_initterm"]),
            ("MSVCP140.dll", &["_Lock_shared_ptr_spin_lock"]),
        ];
        let companion_path = if target_x64 {
            "C:\\WINDOWS\\SYSTEM\\MSVCP140.dll"
        } else {
            "C:\\WINDOWS\\SysWOW64\\MSVCP140.dll"
        };
        let dll_imports: &[(&str, &[&str])] = &[("GDI32.dll", &["GetStockObject"])];
        let companions = [("MSVCP140.dll", companion_path, dll_imports, &["_Lock_shared_ptr_spin_lock"][..])];
        let (target_ctx, _target_mem, target_pid) = started(target_x64, exe_path, imports, &companions);
        let (caller_ctx, mut caller_mem, caller_pid) = {
            let (ctx, mem) = super::tests::process_for_modules(caller_x64, "C:\\SPY.EXE");
            let pid = ctx.shared.borrow().pid;
            (ctx, mem, pid)
        };

        let listed = snapshot_modules(&caller_ctx, &mut caller_mem, caller_x64, target_pid);
        let names: Vec<&str> = listed.iter().map(|m| m.0.as_str()).collect();
        let exe_name = exe_path.rsplit('\\').next().unwrap();
        assert_eq!(names[0], exe_name, "the program first");
        assert_eq!(&names[1..4], &["ntdll.dll", "KERNEL32.dll", "KERNELBASE.dll"], "target_x64={target_x64} caller_x64={caller_x64}: {names:?}");
        for expected in ["USER32.dll", "ucrtbase.dll", "GDI32.dll", "MSVCP140.dll"] {
            assert!(names.contains(&expected), "missing {expected} in {names:?}");
        }
        assert!(!names.contains(&"ADVAPI32.dll"), "unimported system DLLs are not listed: {names:?}");

        // Every OTW system DLL has the target's own handle, system folder and non-zero size.
        for dll in ["ntdll.dll", "KERNEL32.dll", "KERNELBASE.dll", "USER32.dll", "ucrtbase.dll", "GDI32.dll"] {
            let want_base = u64::from(kernel32::process_module_handle(&target_ctx, dll).unwrap());
            let want_name = kernel32::process_module_name(&target_ctx, want_base as u32).unwrap();
            let entry = listed.iter().find(|m| m.0.eq_ignore_ascii_case(dll)).unwrap();
            assert_eq!(entry.0, want_name);
            assert_eq!(entry.1, format!("{sys_dir}\\{want_name}"));
            assert_eq!(entry.2, want_base);
            assert!(entry.3 > 0, "{dll} SizeOfImage > 0");
        }

        // EnumProcessModules, GetModuleFileNameEx, GetModuleBaseName and GetModuleInformation
        // on a handle to the target process agree on every module in the list.
        let handle = u64::from(crate::win32::sync::open_process(&caller_ctx, target_pid));
        let bases = enum_bases(&caller_ctx, &mut caller_mem, caller_x64, handle);
        let snap_bases: Vec<u64> = listed.iter().map(|m| m.2).collect();
        assert_eq!(bases, snap_bases);

        let ptr = if caller_x64 { 8 } else { 4 };
        for (name, path, base, size) in &listed {
            assert_eq!(procs_call(&caller_ctx, &mut caller_mem, "K32GetModuleFileNameExW", &[handle, *base, u64::from(BUFFER), 260]), path.encode_utf16().count() as u64);
            assert_eq!(&read_wide(&mut caller_mem, BUFFER), path);
            assert_eq!(procs_call(&caller_ctx, &mut caller_mem, "K32GetModuleBaseNameW", &[handle, *base, u64::from(BUFFER), 260]), name.encode_utf16().count() as u64);
            assert_eq!(&read_wide(&mut caller_mem, BUFFER), name);
            assert_eq!(procs_call(&caller_ctx, &mut caller_mem, "K32GetModuleInformation", &[handle, *base, u64::from(BUFFER), 3 * u64::from(ptr)]), 1);
            let info_base = if caller_x64 { caller_mem.read_u64(BUFFER).unwrap() } else { u64::from(caller_mem.read_u32(BUFFER).unwrap()) };
            let info_size = caller_mem.read_u32(BUFFER + ptr).unwrap();
            assert_eq!((info_base, info_size), (*base, *size));
        }

        ended(target_pid);
        ended(caller_pid);
    }
}

#[test]
fn loaded_and_freed_system_dlls_enter_and_leave_another_processs_module_list() {
    let drive = TestDir::drive("proc-modules-dyn");
    std::fs::create_dir_all(drive.join("APP")).unwrap();
    let plugin = pe(true, true, &[("GDI32.dll", &["GetStockObject"]), ("shlwapi.dll", &["PathFileExistsA"])], &["run"]);
    std::fs::write(drive.join("APP").join("plugin.dll"), plugin).unwrap();

    let imports: &[(&str, &[&str])] = &[("USER32.dll", &["GetDesktopWindow"])];
    let (target_ctx, mut target_mem, target_pid) = started(true, "C:\\APP\\app.exe", imports, &[]);
    let (caller_ctx, mut caller_mem) = super::tests::process_for_modules(true, "C:\\SPY.EXE");
    let caller_pid = caller_ctx.shared.borrow().pid;
    let handle = u64::from(crate::win32::sync::open_process(&caller_ctx, target_pid));

    let names = |caller_mem: &mut Sparse| -> Vec<String> {
        let snap = snapshot_modules(&caller_ctx, caller_mem, true, target_pid);
        let bases = enum_bases(&caller_ctx, caller_mem, true, handle);
        assert_eq!(bases, snap.iter().map(|m| m.2).collect::<Vec<_>>());
        snap.into_iter().map(|m| m.0).collect()
    };

    let initial = names(&mut caller_mem);
    assert!(initial.contains(&"ntdll.dll".to_string()) && initial.contains(&"KERNEL32.dll".to_string()) && initial.contains(&"USER32.dll".to_string()));
    assert!(!initial.contains(&"ADVAPI32.dll".to_string()) && !initial.contains(&"SHELL32.dll".to_string()));

    // LoadLibrary twice on advapi32, once on shell32: seen by another process at once.
    let adv_name = write_ansi(&mut target_mem, "advapi32.dll");
    let adv = k32_call(&target_ctx, &mut target_mem, "LoadLibraryA", &[adv_name]);
    assert_eq!(k32_call(&target_ctx, &mut target_mem, "LoadLibraryA", &[adv_name]), adv);
    let sh_name = write_ansi(&mut target_mem, "shell32.dll");
    let sh = k32_call(&target_ctx, &mut target_mem, "LoadLibraryA", &[sh_name]);
    assert!(adv != 0 && sh != 0);

    let after_load = names(&mut caller_mem);
    assert_eq!(after_load.iter().filter(|n| n.eq_ignore_ascii_case("advapi32.dll")).count(), 1, "listed once");
    assert!(after_load.contains(&"SHELL32.dll".to_string()));

    // First FreeLibrary leaves advapi32 (count 1); second removes it.
    assert_eq!(k32_call(&target_ctx, &mut target_mem, "FreeLibrary", &[adv]), 1);
    assert!(names(&mut caller_mem).contains(&"ADVAPI32.dll".to_string()));
    assert_eq!(k32_call(&target_ctx, &mut target_mem, "FreeLibrary", &[adv]), 1);
    assert!(!names(&mut caller_mem).contains(&"ADVAPI32.dll".to_string()));

    // Pinned shell32, core kernel32 and startup-imported user32 never leave.
    let sh_name = write_ansi(&mut target_mem, "shell32.dll");
    assert_eq!(k32_call(&target_ctx, &mut target_mem, "GetModuleHandleExA", &[1, sh_name, u64::from(OUT)]), 1);
    assert_eq!(k32_call(&target_ctx, &mut target_mem, "FreeLibrary", &[sh]), 1);
    let k32_name = write_ansi(&mut target_mem, "kernel32.dll");
    let k32 = k32_call(&target_ctx, &mut target_mem, "LoadLibraryA", &[k32_name]);
    assert_eq!(k32_call(&target_ctx, &mut target_mem, "FreeLibrary", &[k32]), 1);
    let u32_handle = u64::from(kernel32::process_module_handle(&target_ctx, "user32.dll").unwrap());
    assert_eq!(k32_call(&target_ctx, &mut target_mem, "FreeLibrary", &[u32_handle]), 1);
    let kept = names(&mut caller_mem);
    for stay in ["ntdll.dll", "KERNEL32.dll", "USER32.dll", "SHELL32.dll"] {
        assert!(kept.contains(&stay.to_string()), "{stay} stays: {kept:?}");
    }

    // A genuine DLL from disk brings the OTW system DLLs it imports, and freeing it takes them.
    let plug_name = write_ansi(&mut target_mem, "C:\\APP\\plugin.dll");
    let plug = k32_call(&target_ctx, &mut target_mem, "LoadLibraryA", &[plug_name]);
    assert_ne!(plug, 0);
    let with_plug = names(&mut caller_mem);
    for brought in ["plugin.dll", "GDI32.dll", "SHLWAPI.dll"] {
        assert!(with_plug.contains(&brought.to_string()), "{brought} brought by plugin.dll: {with_plug:?}");
    }
    assert_eq!(k32_call(&target_ctx, &mut target_mem, "FreeLibrary", &[plug]), 1);
    let after_plug = names(&mut caller_mem);
    for gone in ["plugin.dll", "GDI32.dll", "SHLWAPI.dll"] {
        assert!(!after_plug.contains(&gone.to_string()), "{gone} leaves with plugin.dll: {after_plug:?}");
    }

    ended(target_pid);
    ended(caller_pid);
}
