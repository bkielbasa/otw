//! DOS paths against Windows' answers to `conf2255 path` (the current
//! directory C:\Windows, as the probe sets it).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::super::testing::{answer, both, call, header, shown, status, text, wides};
use super::{dos_device, dos_of_nt, full_path, nt_path, path_type};
use crate::win32::GuestMemory;

const PATHS: [&str; 34] = [
    "C:\\a\\b.txt", "C:\\", "C:\\a\\", "\\\\server\\share\\x", "\\\\.\\pipe\\x", "\\\\?\\C:\\a\\..\\b", "C:\\a\\..\\b\\.\\c", "nul",
    "C:/a/b", "", "rel\\x", "C:\\a. \\b. ", "COM1", "C:\\dir\\con", "\\top", "C:rel", "..\\up", ".", "C:\\a\\..\\..\\..\\b", "\\\\server",
    "\\\\server\\share", "C:\\a\\\\b", "\\??\\C:\\a", "\\\\.\\C:", "C:\\a\\b\\", "C:", "D:\\x", "lpt1:", "C:\\nul.txt", "x ",
    "\\\\?\\", "\\\\.\\", "C:\\a\\...\\b", "C:\\a\\b..",
];

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().collect()
}

fn part(at: Option<usize>) -> i64 {
    at.map_or(-1, |at| at as i64)
}

#[test]
fn every_path_of_the_probe_is_made_full_as_windows_makes_it() {
    let cwd = wide("C:\\Windows");
    for (_, _, windows) in both() {
        for (index, path) in PATHS.iter().enumerate() {
            let path = wide(path);
            let (size, full, file) = match full_path(&path, &cwd) {
                Some((full, file)) => (full.len() * 2, shown(&full), part(file)),
                None => (0, String::new(), -1),
            };
            let device = dos_device(&path).map_or(0, |(offset, length)| (offset as u32 * 2) << 16 | length as u32 * 2);
            let line = format!("{size} {full} part {file} type {} device {device:08X}", path_type(&path));
            assert_eq!(line, answer(windows, &format!("path full {index}")), "{index}");
        }
    }
}

#[test]
fn every_path_of_the_probe_becomes_the_nt_path_windows_makes() {
    let cwd = wide("C:\\Windows");
    for (_, _, windows) in both() {
        for (index, path) in PATHS.iter().enumerate() {
            let key = format!("path nt {index} [{}]", shown(&wide(path)));
            let line = match nt_path(&wide(path), &cwd) {
                Some((nt, file)) => format!("1 {} max+2 part {} status 00000000", shown(&nt), part(file)),
                None => "0  status C0000033".to_string(),
            };
            assert_eq!(line, answer(windows, &key), "{path}");
        }
    }
}

#[test]
fn device_names_are_known_bare_or_after_a_drive() {
    for (_, _, windows) in both() {
        for name in ["nul", "NUL", "C:\\x\\con", "con.txt", "lpt1:", "aux  ", "C:\\nul\\x", "prn", "com9", "com0", "lpt10", "conin$", "CONOUT$", "\\\\.\\nul", "nul:", "nul.", "C:nul", "x\\aux.a.b", "com\u{B9}", "clock$"] {
            let device = dos_device(&wide(name)).map_or(0, |(offset, length)| (offset as u32 * 2) << 16 | length as u32 * 2);
            assert_eq!(format!("{device:08X}"), answer(windows, &format!("path device [{}]", shown(&wide(name)))), "{name}");
        }
    }
}

#[test]
fn an_nt_path_goes_back_to_its_dos_path() {
    assert_eq!(dos_of_nt(&wide("\\??\\C:\\a\\b")), wide("C:\\a\\b"));
    assert_eq!(dos_of_nt(&wide("\\??\\UNC\\server\\share\\x")), wide("\\\\server\\share\\x"));
    assert_eq!(dos_of_nt(&wide("C:\\plain")), wide("C:\\plain"));
}

#[test]
fn the_functions_answer_a_program_in_both_widths() {
    const PATH: u64 = 0x1_0000;
    const OUT: u64 = 0x2_0000;
    const NAME: u64 = 0x3_0000;
    const PART: u64 = 0x3_1000;
    for (ctx, mut m, windows) in both() {
        text(&mut m, PATH, "\\\\server\\share\\x", true);
        assert_eq!(call(&ctx, &mut m, "RtlDetermineDosPathNameType_U", &[PATH]), 1);
        text(&mut m, PATH, "C:nul", true);
        assert_eq!(status(&ctx, &mut m, "RtlIsDosDeviceName_U", &[PATH]), 0x0004_0006);
        // A path that needs no current directory: the buffer, the size
        // rules and the file part's pointer.
        text(&mut m, PATH, "C:\\abc\\def", true);
        let _ = m.write_bytes_at(OUT, &[0x23; 64]);
        let small = call(&ctx, &mut m, "RtlGetFullPathName_U", &[PATH, 8, OUT, 0]);
        assert_eq!(format!("{small} {}", wides(&mut m, OUT, 6)), answer(windows, "path full small"));
        text(&mut m, PATH, "C:\\abc", true);
        assert_eq!(call(&ctx, &mut m, "RtlGetFullPathName_U", &[PATH, 12, OUT, 0]).to_string(), answer(windows, "path full exact"));
        assert_eq!(call(&ctx, &mut m, "RtlGetFullPathName_U", &[PATH, 14, OUT, PART]).to_string(), answer(windows, "path full fits"));
        assert_eq!(wides(&mut m, OUT, 7), "C:\\u005Cabc\\u0000");
        assert_eq!(m.read_u32(PART as u32), Some(OUT as u32 + 6), "the file part is after C:\\");
        assert_eq!(call(&ctx, &mut m, "RtlGetFullPathName_U", &[0, 64, OUT, 0]).to_string(), answer(windows, "path full null"));
        // The NT name is in a heap buffer with its terminator.
        text(&mut m, PATH, "C:\\a\\b.txt", true);
        assert_eq!(call(&ctx, &mut m, "RtlDosPathNameToNtPathName_U", &[PATH, NAME, PART, 0]) as u8, 1);
        let (length, maximum, buffer) = header(&mut m, NAME);
        assert_eq!((length, maximum), (28, 30));
        assert_eq!(wides(&mut m, buffer, 15), "\\u005C??\\u005CC:\\u005Ca\\u005Cb.txt\\u0000");
        assert_eq!(u64::from(m.read_u32(PART as u32).unwrap()), buffer + 18);
        text(&mut m, PATH, "", true);
        assert_eq!(call(&ctx, &mut m, "RtlDosPathNameToNtPathName_U", &[PATH, NAME, 0, 0]) as u8, 0);
        assert_eq!(status(&ctx, &mut m, "RtlDosPathNameToNtPathName_U_WithStatus", &[PATH, NAME, 0, 0]), 0xC000_0033);
    }
}
