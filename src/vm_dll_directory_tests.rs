//! A program's imports found in SetDllDirectory's folder, which it got
//! from its parent (#2145), as `crt2145.c` measured it on Windows (the
//! importer found its DLL only through its parent's SetDllDirectoryW, not
//! in its parent's folder): GIMP sets its `bin`, where its plug-ins
//! (`lib\gimp\3.0\plug-ins\NAME\NAME.exe`) find libgimp.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::kernel::pe::testing::pe;
use crate::win32::dlls::Missing;

const PLUG_IN: &str = "GIMP/lib/gimp/3.0/plug-ins/sphere/sphere.exe";

/// A drive C: of the test's own, removed after it.
struct Drive(PathBuf);

impl Drop for Drive {
    fn drop(&mut self) {
        crate::win32::crt::TEST_DRIVE.with(|d| *d.borrow_mut() = None);
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn drive(tag: &str) -> Drive {
    let root = std::env::temp_dir().join(format!("otw-dll-directory-{tag}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    for (path, bytes) in [
        (PLUG_IN, pe(true, false, &[("KERNEL32.dll", &["Sleep"]), ("libgimp-3.0-0.dll", &["gimp_main"])], &[])),
        ("GIMP/bin/libgimp-3.0-0.dll", pe(true, true, &[("KERNEL32.dll", &["Sleep"])], &["gimp_main"])),
    ] {
        let path = root.join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, bytes).unwrap();
    }
    crate::win32::crt::TEST_DRIVE.with(|d| *d.borrow_mut() = Some(root.clone()));
    Drive(root)
}

#[test]
fn an_import_is_found_in_the_dll_directory_after_the_programs_folder() {
    let drive = drive("search");
    let root = &drive.0;
    let program = root.join(PLUG_IN);
    let image = PeImage::parse(fs::read(&program).unwrap()).unwrap();
    assert!(companion_modules(&program, &image).is_empty());
    let found = companion_modules_with(&program, &image, Some(root.join("GIMP/bin")));
    let names: Vec<&str> = found.iter().map(|(name, _, _)| name.as_str()).collect();
    assert_eq!(names, ["libgimp-3.0-0.dll"]);
}

#[test]
fn a_child_of_a_parent_with_a_dll_directory_starts() {
    let _drive = drive("child");
    let path = b"C:\\GIMP\\lib\\gimp\\3.0\\plug-ins\\sphere\\sphere.exe";
    let start = |directory: Option<&str>| {
        let shared = Rc::new(RefCell::new(SharedState::default()));
        let folder = directory.map(|text| text.encode_utf16().collect());
        crate::win32::smallapi::inherit_dll_directory(&mut shared.borrow_mut(), folder);
        Vm::from_drive(path, b"sphere.exe", shared).err()
    };
    assert_eq!(start(None), Some(StartError::Missing(Missing::Dll("libgimp-3.0-0.dll".into()))));
    let error = start(Some("C:\\GIMP\\bin"));
    assert!(!matches!(error, Some(StartError::Missing(_))), "{error:?}");
}
