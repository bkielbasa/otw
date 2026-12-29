//! A file named as a DLL of Windows, dropped by an old setup into the
//! system folders (IE5's ADVAPI32.DLL, #1130) or shipped beside the
//! program, is not loaded with a program where Windows would not load it
//! (`knowndll1130.c`).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::kernel::pe::testing::pe;

const PROGRAM: &str = "App/app.exe";

/// A drive C: of the test's own, removed after it.
struct Drive(PathBuf);

impl Drop for Drive {
    fn drop(&mut self) {
        crate::win32::crt::TEST_DRIVE.with(|d| *d.borrow_mut() = None);
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// The program imports ADVAPI32 itself and through its own DLL, and
/// VERSION; `folder` has a file of each of the two.
fn drive(is64: bool, folder: &str) -> Drive {
    let root = std::env::temp_dir().join(format!("otw-known-dll-{}-{is64}-{}", folder.replace('/', "-"), std::process::id()));
    let _ = fs::remove_dir_all(&root);
    let dropped = pe(is64, true, &[("KERNEL32.dll", &["Windows95Only"])], &["RegCloseKey"]);
    let own = [("ADVAPI32.dll", &["RegCloseKey"][..])];
    let program: [(&str, &[&str]); 3] = [own[0], ("VERSION.dll", &["VerQueryValueA"]), ("helper.dll", &["help"])];
    for (path, bytes) in [
        (PROGRAM.to_owned(), pe(is64, false, &program, &[])),
        ("App/helper.dll".to_owned(), pe(is64, true, &own, &["help"])),
        (format!("{folder}/ADVAPI32.DLL"), dropped),
        (format!("{folder}/VERSION.DLL"), pe(is64, true, &[], &["VerQueryValueA"])),
    ] {
        let path = root.join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, bytes).unwrap();
    }
    crate::win32::crt::TEST_DRIVE.with(|d| *d.borrow_mut() = Some(root.clone()));
    Drive(root)
}

fn loaded_with_the_program(drive: &Drive) -> Vec<String> {
    let program = drive.0.join(PROGRAM);
    let image = PeImage::parse(fs::read(&program).unwrap()).unwrap();
    companion_modules(&program, &image).into_iter().map(|(name, _, _)| name).collect()
}

#[test]
fn a_file_of_a_windows_dll_in_a_system_folder_is_not_loaded() {
    for is64 in [false, true] {
        for folder in ["WINDOWS/SYSTEM", "WINDOWS/SYSTEM32", "WINDOWS"] {
            let drive = drive(is64, folder);
            assert_eq!(loaded_with_the_program(&drive), ["helper.dll"], "{folder} 64-bit {is64}");
        }
    }
}

#[test]
fn beside_the_program_only_a_dll_windows_takes_from_there_is_loaded() {
    for is64 in [false, true] {
        let drive = drive(is64, "App");
        // VERSION is no KnownDLL; ADVAPI32 is one.
        assert_eq!(loaded_with_the_program(&drive), ["VERSION.DLL", "helper.dll"], "64-bit {is64}");
    }
}
