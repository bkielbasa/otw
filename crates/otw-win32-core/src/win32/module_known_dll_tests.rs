//! Which of the DLLs only OTW provides are never a program's own
//! (`testdata/knowndll1130-windows.txt`, #1130), and LoadLibrary of one
//! that has a file on drive C:.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::{known_dll, load_library, subsystem_only};
use crate::kernel::pe::testing::pe;
use crate::win32::nt6::testing::Sparse;
use crate::win32::{kernel32, ApiContext};

const WINDOWS: &str = include_str!("testdata/knowndll1130-windows.txt");

#[test]
fn the_known_dlls_are_those_windows_takes_from_itself() {
    for line in WINDOWS.lines().filter(|line| !line.starts_with('#')) {
        let (name, what) = line.split_once(' ').unwrap();
        assert!(subsystem_only(name), "{name}");
        // An import and LoadLibrary by name agree.
        let system = what.starts_with("import=system bare=system");
        assert!(system || what.starts_with("import=local bare=local"), "{line}");
        assert_eq!(known_dll(&format!("{}.DLL", name.to_uppercase())), system, "{name}");
    }
}

/// Windows loads the file for a full path to a copy elsewhere; OTW
/// answers with its own DLL there too.
#[test]
fn load_library_answers_with_otws_own_whatever_files_there_are() {
    let root = crate::win32::crt::TestDir::drive("known-dll").kept();
    for folder in ["App", "WINDOWS/SYSTEM", "WINDOWS/SYSTEM32"] {
        std::fs::create_dir_all(root.join(folder)).unwrap();
        std::fs::write(root.join(folder).join("ADVAPI32.DLL"), pe(true, true, &[], &[])).unwrap();
    }
    for bytes in [4, 8] {
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().program_path = b"C:\\App\\app.exe".to_vec();
        let mut memory = Sparse::new(bytes);
        let own = kernel32::process_module_handle(&ctx, "advapi32.dll").unwrap();
        for requested in [
            "advapi32",
            "ADVAPI32.DLL",
            "C:\\WINDOWS\\SYSTEM\\ADVAPI32.DLL",
            "C:\\WINDOWS\\SYSTEM32\\advapi32.dll",
            "C:\\App\\advapi32.dll",
        ] {
            assert_eq!(load_library(&ctx, &mut memory, requested, 0), Ok(own), "{requested}, {bytes} bytes");
        }
    }
}
