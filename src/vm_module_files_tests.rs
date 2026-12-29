//! A DLL mapped at start says the folder it was found in, also when the
//! runner makes the drive that shows the folder only after it read the
//! DLL: Python's python314.dll finds its library (#2659) and VLC's
//! libvlccore.dll its plug-ins (#2661) beside themselves.

use super::*;
use crate::kernel::pe::testing::pe;
use crate::win32::crt::{test_show_as_drive, TestDir, TEST_DRIVE, TEST_DRIVES};

/// Forgets this thread's drives, also when the test fails.
struct Drives;

impl Drop for Drives {
    fn drop(&mut self) {
        TEST_DRIVE.with(|d| *d.borrow_mut() = None);
        TEST_DRIVES.with(|d| d.borrow_mut().clear());
    }
}

#[test]
fn a_dll_of_a_folder_shown_as_a_drive_later_is_on_that_drive() {
    for wide in [true, false] {
        let (c, host) = (TestDir::new("module-files-c"), TestDir::new("module-files-host"));
        let view = TestDir::new("module-files-view");
        let _drives = Drives;
        TEST_DRIVE.with(|d| *d.borrow_mut() = Some(c.to_path_buf()));
        fs::write(host.join("beside.dll"), pe(wide, true, &[], &["need"])).unwrap();
        let program = host.join("App.exe");
        let image = || PeImage::parse(pe(wide, false, &[("beside.dll", &["need"])], &[])).unwrap();

        // As the runner starts a program: its DLLs, then its drive.
        let mut inputs = vec![(String::from("App.exe"), image())];
        let mut files = Vec::new();
        for (name, path, bytes) in companion_modules(&program, &image()) {
            inputs.push((name.clone(), PeImage::parse(bytes).unwrap()));
            files.push((name, path, false));
        }
        assert_eq!(win32::crt::guest_path_of(&host.join("beside.dll")), None, "on no drive yet");
        test_show_as_drive(b'D', &view, &host);
        let vm = Vm::with_modules_shared(inputs, Rc::new(RefCell::new(SharedState::default())), String::from("App.exe")).unwrap();
        vm.set_module_files(&files);

        let modules = vm.api_context().modules.borrow();
        let dll = modules.iter().find(|m| m.name.eq_ignore_ascii_case("beside.dll")).unwrap();
        assert_eq!(String::from_utf8_lossy(&dll.path), r"D:\beside.dll");
    }
}
