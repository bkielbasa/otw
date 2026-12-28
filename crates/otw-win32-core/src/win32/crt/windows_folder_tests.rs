//! A drive whose Windows folder is spelled otherwise keeps it (#2270).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use ::std::path::Path;

/// The names in `folder` that are `name` in any case.
fn spellings(folder: &Path, name: &str) -> Vec<::std::string::String> {
    let entries = ::std::fs::read_dir(folder).unwrap();
    let mut found: Vec<::std::string::String> = entries.map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).filter(|n| n.eq_ignore_ascii_case(name)).collect();
    found.sort();
    found
}

/// Make the drive's folders and programs and save its registry.
fn set_up() {
    prepare_drive();
    crate::win32::registry::create_key("HKEY_LOCAL_MACHINE\\SOFTWARE\\Otw2270");
    crate::win32::registry::flush();
}

#[test]
fn the_drives_folders_are_used_as_it_spells_them() {
    for windows in ["Windows", "windows"] {
        let drive = TestDir::drive(&format!("windows-folder-{windows}"));
        let root = drive.to_path_buf();
        let folder = root.join(windows);
        ::std::fs::create_dir_all(folder.join("System32")).unwrap();
        ::std::fs::write(folder.join("System32").join("cmd.exe"), b"MZ the drive's").unwrap();
        set_up();
        assert_eq!(spellings(&root, "windows"), [windows]);
        assert_eq!(spellings(&folder, "system32"), ["System32"], "{windows}");
        assert!(folder.join("REGISTRY.REG").is_file(), "{windows}");
        assert!(folder.join("SYSTEM").join("CMD.EXE").is_file(), "{windows}");
        let cmd = host_path(br"C:\WINDOWS\SYSTEM32\CMD.EXE").unwrap();
        assert_eq!(::std::fs::read(cmd).unwrap(), b"MZ the drive's", "{windows}");
        assert!(crate::win32::registry::key_exists("HKEY_LOCAL_MACHINE\\SOFTWARE\\Otw2270"));
    }
}

#[test]
fn a_new_drive_gets_windows() {
    let drive = TestDir::drive("windows-folder-new");
    set_up();
    assert_eq!(spellings(&drive, "windows"), ["WINDOWS"]);
    assert!(drive.join("WINDOWS").join("REGISTRY.REG").is_file());
}

/// A drive an earlier OTW gave a second folder: its registry stays the one.
#[test]
fn a_drive_with_both_keeps_the_folder_with_the_registry() {
    let drive = TestDir::drive("windows-folder-both");
    let root: &Path = &drive;
    ::std::fs::create_dir_all(root.join("Windows")).unwrap();
    // (A host whose names have no case has the one folder for both.)
    let _ = ::std::fs::create_dir(root.join("WINDOWS"));
    ::std::fs::write(root.join("WINDOWS").join("REGISTRY.REG"), b"REGEDIT4\r\n").unwrap();
    assert_eq!(windows_folder(root), root.join("WINDOWS"));
}
