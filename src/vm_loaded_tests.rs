//! The files of a program and of the DLLs mapped as it starts refuse a
//! delete and a writer until its process ends (#2451,
//! `win32::shares::loaded`).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::kernel::pe::testing::pe;
use crate::win32::{kobj, shares};

/// A drive C: of the test's own, removed after it.
struct Drive(PathBuf);

impl Drop for Drive {
    fn drop(&mut self) {
        crate::win32::crt::TEST_DRIVE.with(|d| *d.borrow_mut() = None);
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn a_programs_file_and_its_dlls_are_in_use_until_its_process_ends() {
    for wide in [true, false] {
        let root = std::env::temp_dir().join(format!("otw-vm-loaded-{wide}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("App")).unwrap();
        let (program, dll, other) = (root.join("App/App.exe"), root.join("App/needed.dll"), root.join("App/unused.dll"));
        fs::write(&program, pe(wide, false, &[("KERNEL32.dll", &["Sleep"]), ("needed.dll", &["need"])], &[])).unwrap();
        fs::write(&dll, pe(wide, true, &[("KERNEL32.dll", &["Sleep"])], &["need"])).unwrap();
        fs::write(&other, pe(wide, true, &[], &["need"])).unwrap();
        crate::win32::crt::TEST_DRIVE.with(|d| *d.borrow_mut() = Some(root.clone()));
        let _drive = Drive(root);

        let shared = Rc::new(RefCell::new(SharedState::default()));
        let pid = kobj::with(|k| k.new_pid(0, false));
        shared.borrow_mut().pid = pid;
        let refused = |file: &Path| {
            let file = file.to_string_lossy();
            shares::with(|s| (s.may_delete_file(&file).err(), s.may_write(&file, true, false).err()))
        };
        assert_eq!(refused(&program), (None, None));
        let vm = Vm::from_drive(b"C:\\App\\App.exe", b"App.exe", shared).unwrap_or_else(|error| panic!("{error:?}"));
        assert_eq!(refused(&program), (Some(5), Some(32)), "the program");
        assert_eq!(refused(&dll), (Some(5), Some(32)), "a DLL it imports");
        assert_eq!(refused(&other), (None, None), "a file nobody loaded");
        // The process is ended from outside; what it had is not freed.
        kobj::with(|k| k.close_all(pid));
        assert_eq!(refused(&program), (None, None));
        assert_eq!(refused(&dll), (None, None));
        drop(vm);
    }
}
