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
    assert_eq!(write_file(&ctx, handle, b"gone"), Some(4));
    assert_eq!(read_file(&ctx, &mut crate::win32::heap::NoGuestMemory, handle, 16), Some(Vec::new()));
    assert_eq!(seek_file(&ctx, handle, 10, 0), Some(0));
    assert!(close_file(&ctx, handle));
    assert!(!is_null_handle(&ctx, handle));
}

#[test]
fn strtol_handles_bases() {
    assert_eq!(parse_long(b"  -42xyz", 10), (-42, 5));
    assert_eq!(parse_long(b"0x1F", 0), (31, 4));
}
