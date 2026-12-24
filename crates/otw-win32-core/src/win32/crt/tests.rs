//! Tests of the C runtime's own pieces: times, strtol, full path names, the NUL device.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::*;

#[test]
fn civil_time_round_trips() {
    let secs = 1_700_000_000i64;
    let fields = civil(secs);
    let days = days_from_civil(
        fields[5] as i64 + 1900,
        fields[4] as i64 + 1,
        fields[3] as i64,
    );
    assert_eq!(
        days * 86400 + fields[2] as i64 * 3600 + fields[1] as i64 * 60 + fields[0] as i64,
        secs
    );
}

#[test]
fn full_path_name_keeps_file_namespace_paths() {
    let full = |dir: &str, path: &str| String::from_utf8(full_path_name(dir.as_bytes(), path.as_bytes())).unwrap();
    assert_eq!(full("C:\\", "\\\\?\\C:\\Profile\\storage.sqlite"), "\\\\?\\C:\\Profile\\storage.sqlite");
    assert_eq!(full("C:\\", "\\\\.\\PIPE\\x"), "\\\\.\\PIPE\\x");
    assert_eq!(full("C:\\", "C:\\a\\.\\b\\..\\c.txt"), "C:\\a\\c.txt");
    assert_eq!(full("C:\\Work", "x\\y.txt"), "C:\\Work\\x\\y.txt");
    assert_eq!(full("C:\\Work", "..\\..\\..\\y.txt"), "C:\\y.txt");
    assert_eq!(full("D:\\Work", "\\y.txt"), "D:\\y.txt");
    assert_eq!(full("C:\\", "C:/a/b/"), "C:\\a\\b\\");
    assert_eq!(full("C:\\Work", "."), "C:\\Work");
    assert_eq!(full("C:\\", "C:\\"), "C:\\");
    assert_eq!(full("C:\\", "\\\\server\\share\\a\\..\\b"), "\\\\server\\share\\b");
}

/// A drive-relative path (`X:name`) is in its drive's current directory:
/// the current directory on its drive (spelled as it is), else the
/// drive's `=X:` variable's folder, else the drive's root, its letter a
/// capital, as measured on Windows (#1586, lbdir1566.c round 5).
#[test]
fn drive_relative_paths_are_in_their_drives_directory() {
    let full = |dir: &str, path: &str| String::from_utf8(full_path_name(dir.as_bytes(), path.as_bytes())).unwrap();
    assert_eq!(full("C:\\lbdir1566", "C:"), "C:\\lbdir1566");
    assert_eq!(full("C:\\lbdir1566", "c:SubDir"), "C:\\lbdir1566\\SubDir");
    assert_eq!(full("C:\\lbdir1566", "C:..\\a"), "C:\\a");
    assert_eq!(full("C:\\lbdir1566", "X:"), "X:\\");
    assert_eq!(full("C:\\lbdir1566", "x:SubDir"), "X:\\SubDir");
    assert_eq!(full("C:\\lbdir1566", "X:..\\a"), "X:\\a");
    assert_eq!(full("C:\\lbdir1566", "X:*.txt"), "X:\\*.txt");
    let absolute = |dir: &str, path: &str| String::from_utf8(absolute_in(dir.as_bytes(), path.as_bytes())).unwrap();
    assert_eq!(absolute("C:\\Work", "C:a.txt"), "C:\\Work\\a.txt");
    assert_eq!(absolute("C:\\Work", "C:"), "C:\\Work");
    assert_eq!(absolute("C:\\", "C:a.txt"), "C:\\a.txt");
    assert_eq!(absolute("C:\\Work", "d:a.txt"), "D:\\a.txt");
    assert_eq!(absolute("\\\\srv\\share", "D:"), "D:\\");
    // Full and device paths as they were.
    assert_eq!(absolute("C:\\Work", "D:\\a"), "D:\\a");
    assert_eq!(absolute("C:\\Work", "\\\\?\\D:a"), "D:a");
    assert_eq!(drive_relative(b"D:"), Some((b'D', b"".as_slice())));
    assert_eq!(drive_relative(b"d:x\\y"), Some((b'D', b"x\\y".as_slice())));
    for path in ["D:\\", "D:/x", "\\\\?\\D:x", "1:x", "x", ""] {
        assert_eq!(drive_relative(path.as_bytes()), None, "{path}");
    }
    // Another drive's `=X:` folder, when it is a full path; checked to
    // be there, so not tested here but by the probe's replay
    // (`controls/dir_list_round5_tests.rs`).
    let dirs = CurrentDirs::new(b"C:\\Work", &[(b'x', "junk"), (b'Y', "Y:rel")]);
    assert_eq!(dirs.of_drive(b'C'), b"C:\\Work");
    assert_eq!(dirs.of_drive(b'X'), b"X:\\");
    assert_eq!(dirs.full_path_name(b"Y:a"), b"Y:\\a");
    assert_eq!(dirs.absolute(b"Z:a"), b"Z:\\a");
}

#[test]
fn the_nul_device_reads_empty_and_takes_writes() {
    // Git opens /dev/null (its "nul") at start-up.
    for path in ["nul", "NUL", "C:\\Git\\nul", "\\\\.\\NUL", "nul.txt", "NUL:"] {
        assert!(is_null_device(path.as_bytes()), "{path}");
    }
    for path in ["null", "C:\\nulls\\x", "annul"] {
        assert!(!is_null_device(path.as_bytes()), "{path}");
    }
    let ctx = ApiContext::default();
    let handle = open_file(&ctx, b"nul", true, true, false, false, false).unwrap();
    assert_eq!(write_file(&ctx, &mut crate::win32::heap::NoGuestMemory, handle, b"gone"), Some(4));
    assert_eq!(read_file(&ctx, &mut crate::win32::heap::NoGuestMemory, handle, 16), Some(Vec::new()));
    assert_eq!(seek_file(&ctx, handle, 10, 0), Some(0));
    assert!(close_file(&ctx, handle));
    assert!(!is_null_handle(&ctx, handle));
}

/// #1854: a folder opened to write is held to read on the host (no host
/// opens a directory to write) but answers as opened to write, and so
/// does a copy of its handle; one opened to read does not.
#[test]
fn a_folder_opened_to_write_answers_as_opened_to_write() {
    let drive = TestDir::drive("folder-write");
    std::fs::create_dir_all(drive.join("Work")).unwrap();
    let ctx = ApiContext::default();
    let written = open_file(&ctx, b"C:\\Work", true, true, false, false, false).unwrap();
    let read = open_file(&ctx, b"C:\\Work", true, false, false, false, false).unwrap();
    assert!(opened_to_write(&ctx, written));
    assert!(!opened_to_write(&ctx, read));
    let copy = {
        let mut shared = ctx.shared.borrow_mut();
        let file = shared.files.get(&written).cloned().unwrap();
        let copy = shared.alloc_kernel_handle().unwrap();
        shared.files.insert(copy, file);
        copy
    };
    assert!(opened_to_write(&ctx, copy), "a copy of the handle");
    // A file is as the host holds it.
    std::fs::write(drive.join("Work").join("a.txt"), b"x").unwrap();
    let file = open_file(&ctx, b"C:\\Work\\a.txt", true, false, false, false, false).unwrap();
    assert!(!opened_to_write(&ctx, file));
    for handle in [written, read, copy, file] {
        assert!(close_file(&ctx, handle));
    }
}

#[test]
fn strtol_handles_bases() {
    assert_eq!(parse_long(b"  -42xyz", 10), (-42, 5));
    assert_eq!(parse_long(b"0x1F", 0), (31, 4));
}

/// The folder a path names its last part in keeps a root's `\`: `C:\a`'s
/// is `C:\` (`C:` would be C:'s current directory, #1586).
#[test]
fn a_root_level_paths_folder_is_the_root() {
    let split = |path: &str| split_folder(path.as_bytes()).map(|(d, n)| (String::from_utf8(d.to_vec()).unwrap(), String::from_utf8(n.to_vec()).unwrap()));
    let pair = |d: &str, n: &str| Some((d.to_string(), n.to_string()));
    assert_eq!(split("C:\\a.txt"), pair("C:\\", "a.txt"));
    assert_eq!(split("C:\\*"), pair("C:\\", "*"));
    assert_eq!(split("C:/x"), pair("C:/", "x"));
    assert_eq!(split("\\a.txt"), pair("\\", "a.txt"));
    assert_eq!(split("C:\\Work\\a.txt"), pair("C:\\Work", "a.txt"));
    assert_eq!(split("\\\\srv\\share\\*"), pair("\\\\srv\\share", "*"));
    assert_eq!(split("X:a.txt"), None);
    assert_eq!(split("a.txt"), None);
}
