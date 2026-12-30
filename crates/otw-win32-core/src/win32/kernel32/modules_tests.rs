//! Tests of the system DLLs' places, module names and paths, and GetProcessVersion.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::*;
use super::common_tests::Small;

#[test]
fn a_large_address_aware_process_has_its_system_dlls_below_2_gib_and_4_gib_to_use() {
    // #250: KERNEL32's image and the other system DLLs' handles split
    // its upper 2 GiB, where 32-bit Firefox reserves 1 GiB.
    let ctx = ApiContext::default();
    assert_eq!(process_module_handle(&ctx, "kernel32.dll"), Some(0xBFF7_0000));
    assert_eq!(process_module_handle(&ctx, "user32.dll"), Some(0xBFF6_0000));
    ctx.shared.borrow_mut().large_address_aware = true;
    let kernel32 = process_module_handle(&ctx, "kernel32.dll").unwrap();
    let user32 = process_module_handle(&ctx, "user32.dll").unwrap();
    let kernelbase = process_module_handle(&ctx, "kernelbase.dll").unwrap();
    for handle in [kernel32, user32, kernelbase] {
        assert!(handle < 0x8000_0000, "{handle:#x}");
    }
    assert_eq!(kernel32, crate::kernel::memory::system_images32_for(true)[1].0, "where its image is");
    assert_eq!(kernelbase, crate::kernel::memory::system_images32_for(true)[2].0);
    assert_eq!(process_module_name(&ctx, kernel32), Some("KERNEL32.dll"));
    assert_eq!(process_module_name(&ctx, user32), Some("USER32.dll"));
    assert_eq!(process_module_name(&ctx, kernelbase), Some("KERNELBASE.dll"));
    // GetSystemInfo's lpMaximumApplicationAddress: 4 GiB, as under WOW64.
    let mut memory = crate::win32::nt6::testing::Sparse::new(4);
    crate::win32::misc::dispatch(&ctx, &mut memory, "GetSystemInfo", &[0x100]).unwrap();
    assert_eq!(memory.read_u32(0x100 + 12), Some(0xFFFE_FFFF));
    ctx.shared.borrow_mut().large_address_aware = false;
    crate::win32::misc::dispatch(&ctx, &mut memory, "GetSystemInfo", &[0x100]).unwrap();
    assert_eq!(memory.read_u32(0x100 + 12), Some(0x7FFE_FFFF));
}

#[test]
fn comctl32s_one_handle_is_the_address_of_its_image_and_a_walk_of_its_delay_loads_ends() {
    // #2911: Notepad3 looks for COMCTL32's delay-loaded import of UXTHEME
    // ordinal 49 from its handle on; the handle had no memory behind it.
    use crate::kernel::memory::{system_images32_for, system_images64};
    for (x64, large) in [(false, false), (false, true), (true, false)] {
        let (ctx, _) = crate::win32::nt6::testing::x64();
        let mut memory = crate::win32::nt6::testing::Sparse::new(if x64 { 8 } else { 4 });
        ctx.shared.borrow_mut().x64 = x64;
        ctx.shared.borrow_mut().large_address_aware = large;
        let images = if x64 { system_images64() } else { system_images32_for(large) };
        for (base, _, headers) in images {
            memory.write_bytes(base, &headers).unwrap();
        }
        let handle = process_module_handle(&ctx, "comctl32.dll").unwrap();
        // The same one however a program asks, and COMCTL32's.
        for name in ["comctl32.dll", "COMCTL32", "C:\\WINDOWS\\SYSTEM32\\comctl32.dll"] {
            memory.write_bytes(0x100, &[name.as_bytes(), b"\0"].concat()).unwrap();
            for call in ["GetModuleHandleA", "LoadLibraryA"] {
                assert_eq!(dispatch(&ctx, &mut memory, call, &[0x100, 0, 0]).unwrap().value, handle, "{call} {name}, x64 {x64}, large {large}");
            }
        }
        assert_eq!(process_module_name(&ctx, handle), Some("COMCTL32.dll"));
        assert!(module_path(&ctx, handle).ends_with(b"\\COMCTL32.dll"));
        // The walk: the DOS header, the PE header, the delay-load
        // directory, and its first descriptor's DllNameRVA.
        assert_eq!(memory.read_bytes(handle, 2).unwrap(), b"MZ");
        let nt = handle + memory.read_u32(handle + 0x3C).unwrap();
        assert_eq!(memory.read_u32(nt), Some(0x4550));
        let directories = nt + 24 + if x64 { 112 } else { 96 };
        let table = memory.read_u32(directories + 13 * 8).unwrap();
        assert_ne!(table, 0, "not the DOS header taken for a descriptor");
        assert_eq!(memory.read_u32(handle + table + 4), Some(0), "x64 {x64}, large {large}");
    }
}

#[test]
fn get_process_version_gives_the_subsystem_version_of_the_program_s_header() {
    // #384: IE5's setup wizard (ie5wzd.exe) calls GetProcessVersion(0)
    // when the install is done; it was not implemented, and the wizard
    // ended there instead of showing its last pages.
    let mut ctx = ApiContext::default();
    ctx.image_base = 0x40_0000;
    let own = ctx.shared.borrow().pid;
    let mut memory = crate::win32::nt6::testing::Sparse::new(4);
    memory.write_u32(0x40_003C, 0x80).unwrap();
    memory.write_u32(0x40_0080, 0x4550).unwrap();
    // Subsystem version 4.10.
    memory.write_bytes(0x40_0080 + 24 + 48, &[4, 0, 10, 0]).unwrap();
    for pid in [0, own] {
        let outcome = dispatch(&ctx, &mut memory, "GetProcessVersion", &[pid]).unwrap();
        assert_eq!((outcome.value, outcome.arg_count), (0x0004_000A, 1));
    }
    // A process that is not there: 0 (ERROR_INVALID_PARAMETER).
    let outcome = dispatch(&ctx, &mut memory, "GetProcessVersion", &[0x7FFF_0000]).unwrap();
    assert_eq!(outcome.value, 0);
    // An image without a PE header: Windows 4.0.
    ctx.image_base = 0x90_0000;
    assert_eq!(dispatch(&ctx, &mut memory, "GetProcessVersion", &[0]).unwrap().value, 0x0004_0000);
}

#[test]
fn the_current_directory_is_the_same_folder_with_or_without_its_backslash() {
    assert!(same_folder(b"C:\\Program Files\\Notepad Next\\", b"c:\\program files\\notepad next"));
    assert!(same_folder(b"C:\\", b"C:\\"));
    assert!(!same_folder(b"C:\\Program Files\\Notepad Next", b"C:\\Program Files"));
    assert!(!same_folder(b"", b""));
}

#[test]
fn a_module_name_too_long_for_the_buffer_is_cut_and_the_size_returned() {
    // The NSIS UAC plug-in starts with a one-character buffer and grows
    // it while the result is not less than the size; a 0 made it
    // restart the installer with no program name.
    assert_eq!(module_file_name(b"C:\\SETUP.EXE", 1), (vec![0], 1, true));
    assert_eq!(module_file_name(b"C:\\SETUP.EXE", 4), (b"C:\\\0".to_vec(), 4, true));
    assert_eq!(module_file_name(b"C:\\SETUP.EXE", 13), (b"C:\\SETUP.EXE\0".to_vec(), 12, false));
    assert_eq!(module_file_name(b"C:\\SETUP.EXE", 0), (vec![], 0, true));
}

#[test]
fn a_loaded_module_is_found_by_its_full_path() {
    // dotnet.exe pins hostfxr.dll with GetModuleHandleExW(PIN, path).
    let ctx = ApiContext::default();
    let image = crate::kernel::pe::PeImage::parse(crate::kernel::pe::testing::pe(true, true, &[], &[])).unwrap();
    ctx.modules.borrow_mut().push(crate::win32::LoadedModule::at("hostfxr.dll".into(), &image, 0x5001_0000));
    let mut memory = Small(Default::default());
    let path = b"C:\\Program Files\\dotnet\\host\\fxr\\8.0.34\\hostfxr.dll\0";
    let _ = memory.write_bytes(0x100, path);
    assert_eq!(dispatch(&ctx, &mut memory, "GetModuleHandleA", &[0x100]).unwrap().value, 0x5001_0000);
    let _ = memory.write_bytes(0x100, b"HOSTFXR\0");
    assert_eq!(dispatch(&ctx, &mut memory, "GetModuleHandleA", &[0x100]).unwrap().value, 0x5001_0000);
    let _ = memory.write_bytes(0x100, b"C:\\x\\hostpolicy.dll\0");
    assert_eq!(dispatch(&ctx, &mut memory, "GetModuleHandleA", &[0x100]).unwrap().value, 0);

    // ANGLE finds its own module by an address in it, through the A
    // form (GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS).
    let found = crate::win32::unicode::dispatch(&ctx, &mut memory, "kernel32.dll", "GetModuleHandleExA", &[4, 0x5001_0040, 0x200], 0);
    assert_eq!(found.unwrap().value, 1);
    assert_eq!(memory.read_u32(0x200), Some(0x5001_0000));
}

#[test]
fn user32_has_none_of_kernel32s_functions() {
    // The names as Windows' export lists have them
    // (`scripts/api-inventory/exports`). AutoHotkey asks USER32 before
    // KERNEL32 (#3004).
    for name in ["GetFullPathNameW", "GetFileAttributesW", "CreateFileW", "Sleep"] {
        assert!(!exports("USER32.dll", name), "{name}");
        assert!(exports("KERNEL32.dll", name), "{name}");
    }
    for name in ["MessageBoxW", "GetWindowTextW", "wsprintfW", "CharUpperW"] {
        assert!(exports("USER32.dll", name), "{name}");
    }
    // One neither list has is asked of the calls themselves.
    assert!(exports("USER32.dll", "NoSuchFunction3004"));
}

#[test]
fn mswsock_exports_acceptex_by_name_not_the_extension_functions_wsaioctl_alone_hands_out() {
    // `bind1246.c ex1531` (#1531): GetProcAddress(mswsock.dll, ...) finds
    // AcceptEx, GetAcceptExSockaddrs and TransmitFile, not ConnectEx,
    // DisconnectEx or WSARecvMsg.
    for name in ["AcceptEx", "GetAcceptExSockaddrs", "TransmitFile"] {
        assert!(exports("mswsock.dll", name), "{name}");
    }
    for name in ["ConnectEx", "DisconnectEx", "WSARecvMsg"] {
        assert!(!exports("MSWSOCK.dll", name), "{name}");
    }
}
