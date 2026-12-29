//! What #2420 left of LoadLibraryEx as a data file (#2451): API set
//! names, a DLL OTW provides that was loaded since the process started, a
//! native DLL in the place of OTW's, and LoadString of a view without its
//! bit. As the runs of `scripts/windows-oracle/image2451.c` showed it
//! (`notes/image2451.md`, the `names` lines); in both kinds of process.

use super::*;

/// The system folder an own DLL's file is read from.
const WINMM: &str = "C:\\Windows\\System32\\winmm.dll";

#[test]
fn an_api_sets_name_as_a_data_file_is_a_file_or_not_there_and_never_its_hosts_module() {
    both("datafile2451-sets", |p| {
        p.ctx.shared.borrow_mut().program_path = b"C:\\app\\app.exe".to_vec();
        ::std::fs::create_dir_all(crate::win32::crt::drive_root().join("app")).unwrap();
        for name in ["api-ms-win-core-synch-l1-2-0.dll", "api-ms-win-core-synch-l1-2-0", "ext-ms-win-ntuser-window-l1-1-0.dll", "api-ms-win-core-synch-l9-9-9.dll"] {
            for flags in [0x2u64, 0x20, 0x40, 0x22, 0x802] {
                assert_eq!(load(p, name, flags), (0, 2), "{name} with {flags:#x}: ERROR_FILE_NOT_FOUND");
            }
        }
        // A plain load is its host's module.
        let (module, _) = load(p, "api-ms-win-core-synch-l1-2-0.dll", 0);
        assert_ne!(module, 0);
        // A file of the name (Visual C++'s redistributable puts them
        // beside a program) is a view of it.
        file("C:\\app\\api-ms-win-core-synch-l1-2-0.dll", &probe_dll(machine(p.wide)));
        for (name, flags, bits) in [("api-ms-win-core-synch-l1-2-0.dll", 0x2u64, 1), ("api-ms-win-core-synch-l1-2-0", 0x20, 2)] {
            let (handle, error) = load(p, name, flags);
            assert_eq!((handle & 3, error), (bits, 0), "{name} with {flags:#x}");
            assert_ne!(find(p, handle, Key::Id(7), Key::Id(10)).0, 0, "the file's own resources");
            assert_eq!(free(p, handle).0, 1);
        }
    });
}

#[test]
fn a_dll_otw_provides_is_its_module_from_its_first_load_library_to_its_last_free_library() {
    both("datafile2451-later", |p| {
        let view = |p: &mut Proc, name: &str| {
            let (handle, error) = load(p, name, 0x2);
            assert_eq!((handle & 3, error), (1, 0), "{name}: a view");
            assert_eq!(free(p, handle).0, 1);
        };
        view(p, "winmm.dll");
        let (module, _) = load(p, "winmm.dll", 0);
        assert_ne!(module, 0);
        assert_eq!(load(p, "winmm.dll", 0).0, module);
        for (name, flags) in [("winmm.dll", 0x2u64), (WINMM, 0x2), ("winmm.dll", 0x20), ("winmm.dll", 0x40)] {
            assert_eq!(load(p, name, flags), (module, UNTOUCHED), "{name} with {flags:#x}: the module, the last error left");
            assert_eq!(free(p, module).0, 1, "(which counted)");
        }
        assert_eq!(free(p, module).0, 1);
        assert_eq!(load(p, "winmm.dll", 0x2), (module, UNTOUCHED), "loaded twice, freed once");
        assert_eq!(free(p, module).0, 1);
        assert_eq!(free(p, module).0, 1);
        view(p, "winmm.dll");
    });
}

#[test]
fn a_dll_a_loaded_one_imports_counts_as_loaded_while_that_one_is() {
    both("datafile2451-imports", |p| {
        file("C:\\app\\player.dll", &crate::kernel::pe::testing::pe(p.wide, true, &[("WINMM.dll", &["timeGetTime"])], &["play"]));
        let (player, error) = load(p, "C:\\app\\player.dll", 0);
        assert_ne!(player, 0, "error {error}");
        let (handle, _) = load(p, "winmm.dll", 0x2);
        assert_eq!(handle & 3, 0, "the module");
        assert_ne!(handle, 0);
        free(p, handle);
        free(p, player);
        let (handle, _) = load(p, "winmm.dll", 0x2);
        assert_eq!(handle & 3, 1, "a view again");
        free(p, handle);
    });
}

#[test]
fn a_native_dll_in_the_place_of_otws_is_the_data_file_of_its_name() {
    both("datafile2451-native", |p| {
        let width = if p.wide { "x64" } else { "x86" };
        let folder = crate::win32::crt::TestDir::new(&format!("datafile2451-natives-{width}")).kept();
        ::std::fs::create_dir_all(folder.join(width)).unwrap();
        ::std::fs::write(folder.join(width).join("winmm.dll"), probe_dll(machine(p.wide))).unwrap();
        let natives = crate::win32::native_dlls::parse(Some(folder), Some("winmm")).0.expect("the mode is on");
        let _on = crate::win32::native_dlls::for_this_thread(natives);
        for name in ["winmm.dll", "winmm", WINMM] {
            for (flags, bits) in [(0x2u64, 1), (0x20, 2)] {
                let (handle, error) = load(p, name, flags);
                assert_eq!((handle & 3, error), (bits, 0), "{name} with {flags:#x}");
                assert_ne!(find(p, handle, Key::Id(7), Key::Id(10)).0, 0, "{name}: the native file's own resource");
                assert_eq!(free(p, handle).0, 1);
            }
        }
        // Another folder's file of the name is itself.
        file("C:\\app\\winmm.dll", b"this is no program\r\n");
        assert_eq!(load(p, "C:\\app\\winmm.dll", 0x2), (0, 193), "ERROR_BAD_EXE_FORMAT");
    });
}

#[test]
fn load_string_of_a_files_bytes_without_the_handles_bit_is_error_noaccess() {
    both("datafile2451-string", |p| {
        file("C:\\probe2420.dll", &probe_dll(machine(p.wide)));
        for (flags, want) in [(0x2u64, (0, 998)), (0x40, (0, 998)), (0x20, (3, UNTOUCHED))] {
            let (handle, _) = load(p, "C:\\probe2420.dll", flags);
            let said = p.call("user32.dll", "LoadStringW", &[handle & !3, 1, u64::from(BUFFER), 64]);
            if want.0 == 0 {
                assert_eq!(said, want, "{flags:#x}");
            } else {
                assert_eq!(said.0, want.0, "{flags:#x}: an image's view answers without its bit");
            }
            assert_eq!(p.call("user32.dll", "LoadStringA", &[handle & !3, 1, u64::from(BUFFER), 64]).0, want.0, "{flags:#x}");
            assert_eq!(p.call("user32.dll", "LoadStringW", &[handle, 1, u64::from(BUFFER), 64]).0, 3, "{flags:#x}: with it");
            free(p, handle);
        }
    });
}
