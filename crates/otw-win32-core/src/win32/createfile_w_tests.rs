//! A 32-bit and a 64-bit program's CreateFileW and its sibling W functions
//! find the file CreateFileA does, for each way to write the path (#1411:
//! a test that saw ERROR_FILE_NOT_FOUND had written the path as UTF-8; it
//! was not a CreateFileW fault).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::handle_none_tests::Process;

const NOT_FOUND: u32 = 2;

fn drive() -> crate::win32::crt::TestDir {
    let drive = crate::win32::crt::TestDir::drive("createfilew1411");
    std::fs::create_dir_all(drive.join("Sub")).unwrap();
    std::fs::write(drive.join("NAME.TXT"), b"x").unwrap();
    std::fs::write(drive.join("Sub").join("Inner.txt"), b"y").unwrap();
    drive
}

fn paths() -> Vec<&'static str> {
    vec![
        "C:\\NAME.TXT",
        "C:\\name.txt",
        "c:\\Name.Txt",
        "C:\\Sub\\Inner.txt",
        "C:\\SUB\\INNER.TXT",
        "\\\\?\\C:\\NAME.TXT",
        "\\\\?\\C:\\sub\\inner.txt",
    ]
}

fn open(p: &mut Process, function: &str, path: &str) -> (bool, u32) {
    let (handle, error) = p.call(function, &[path], &[0x8000_0000, 3, 0, 3, 0x80, 0]);
    let opened = handle as u32 != u32::MAX;
    if opened {
        assert_eq!(p.call("CloseHandle", &[], &[handle]).0, 1);
    }
    (opened, error)
}

#[test]
fn createfilew_opens_what_createfilea_opens_in_both_bitnesses() {
    let _drive = drive();
    for x64 in [false, true] {
        let mut p = Process::new(x64);
        for path in paths() {
            assert_eq!(open(&mut p, "CreateFileA", path), (true, 0), "A {path} x64 {x64}");
            assert_eq!(open(&mut p, "CreateFileW", path), (true, 0), "W {path} x64 {x64}");
        }
        assert_eq!(open(&mut p, "CreateFileW", "C:\\Missing.txt"), (false, NOT_FOUND), "x64 {x64}");
        assert_eq!(open(&mut p, "CreateFileW", "C:\\Sub\\Missing.txt"), (false, NOT_FOUND), "x64 {x64}");
    }
}

#[test]
fn the_sibling_w_functions_find_the_same_paths_in_both_bitnesses() {
    let drive = drive();
    for x64 in [false, true] {
        let mut p = Process::new(x64);
        for path in paths() {
            let a = p.call("GetFileAttributesA", &[path], &[]).0 as u32;
            let w = p.call("GetFileAttributesW", &[path], &[]).0 as u32;
            assert_ne!(a, u32::MAX, "A {path} x64 {x64}");
            assert_eq!(w, a, "GetFileAttributesW {path} x64 {x64}");
        }
        assert_eq!(p.call("GetFileAttributesW", &["C:\\Missing.txt"], &[]).0 as u32, u32::MAX);
        // A directory made, a file copied, moved and deleted.
        assert_eq!(p.call("CreateDirectoryW", &["C:\\Made"], &[0]).0, 1, "x64 {x64}");
        assert!(drive.join("Made").is_dir());
        assert_eq!(p.call("CopyFileW", &["C:\\name.txt", "C:\\Made\\Copy.txt"], &[0]).0, 1, "x64 {x64}");
        assert!(drive.join("Made").join("Copy.txt").is_file());
        assert_eq!(p.call("MoveFileW", &["C:\\Made\\Copy.txt", "C:\\Made\\Moved.txt"], &[]).0, 1, "x64 {x64}");
        assert!(drive.join("Made").join("Moved.txt").is_file());
        assert_eq!(p.call("DeleteFileW", &["C:\\MADE\\moved.txt"], &[]).0, 1, "x64 {x64}");
        assert!(!drive.join("Made").join("Moved.txt").exists());
        std::fs::remove_dir(drive.join("Made")).unwrap();
        // FindFirstFileW: the file, then nothing for a missing one.
        let found = p.call("FindFirstFileW", &["C:\\Sub\\*.txt"], &[0x2000]).0;
        assert_ne!(found as u32, u32::MAX, "x64 {x64}");
        assert_eq!(p.call("FindClose", &[], &[found]).0, 1);
        assert_eq!(p.call("FindFirstFileW", &["C:\\Sub\\*.nope"], &[0x2000]).0 as u32, u32::MAX);
    }
}

#[test]
fn the_test_helper_writes_a_w_function_s_string_as_utf16() {
    use crate::win32::nt6::testing::guest_string;
    assert_eq!(guest_string("CreateFileW", "C:"), vec![b'C', 0, b':', 0, 0, 0]);
    assert_eq!(guest_string("CreateFileA", "C:"), vec![b'C', b':', 0]);
}
