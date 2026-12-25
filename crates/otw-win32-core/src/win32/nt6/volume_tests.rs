//! GetVolumeNameForVolumeMountPoint against Windows' answers
//! (`api1906.c` `vol-*`, #1906).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::win32::nt6::testing::Sparse;
use crate::win32::nt6::{read_text, write_text};

const WINDOWS: &str = include_str!("../testdata/api1906-windows.txt");

fn measured(label: &str) -> &'static str {
    let prefix = format!("vol-{label} ");
    WINDOWS.lines().find(|l| l.starts_with(&prefix)).unwrap_or_else(|| panic!("{label} measured"))
}

/// A volume name's shape as the probe printed it: the GUID's hex digits
/// as x.
fn shape(name: &str) -> String {
    let mut in_guid = false;
    name.chars()
        .map(|c| {
            if c == '{' {
                in_guid = true;
            } else if c == '}' {
                in_guid = false;
            }
            if in_guid && c.is_ascii_hexdigit() { 'x' } else { c }
        })
        .collect()
}

/// Each path the probe asked about (C: there, Q: not), with the room it
/// gave: the answer, the last error and the text as Windows'.
#[test]
fn mount_points_answer_as_windows() {
    let drives = 1 << 2;
    let volume = volume_name(b'C');
    let cases: [(&str, &str, u32); 12] = [
        ("root", "C:\\", 50),
        ("root-big", "C:\\", 128),
        ("root-lower", "c:\\", 50),
        ("nobackslash", "C:", 50),
        ("folder", "C:\\Windows\\", 50),
        ("folder-noslash", "C:\\Windows", 50),
        ("nodrive", "Q:\\", 50),
        ("room49", "C:\\", 49),
        ("room48", "C:\\", 48),
        ("room10", "C:\\", 10),
        ("volume", "\\\\?\\GLOBALROOT\\", 50),
        ("of-volume", &volume, 50),
    ];
    for (label, path, room) in cases {
        let line = measured(label);
        let result = mount_point_volume(path, drives).and_then(|v| if (v.len() as u32) < room { Ok(v) } else { Err(ERROR_FILENAME_EXCED_RANGE) });
        match result {
            Ok(name) => {
                assert!(line.starts_with(&format!("vol-{label} ret=1 gle={ERROR_MORE_DATA} ")), "{line}");
                assert!(line.ends_with(&format!("text={}", shape(&name))), "{line}");
            }
            Err(code) => assert!(line.starts_with(&format!("vol-{label} ret=0 gle={code} text=(first 0000)")), "{line}"),
        }
    }
    // The name's own length, with its terminator in 50 characters.
    assert_eq!(volume.len(), 49);
    assert!(WINDOWS.contains("vol-A-root ret=1 gle=234 len=49"));
    // A volume's GUID is lowercase hex and the same for its drive each time.
    assert_eq!(volume, "\\\\?\\Volume{4f545700-0000-0000-0000-000000000043}\\");
    assert_eq!(mount_point_volume("D:\\", 1 << 2 | 1 << 3), Ok(volume_name(b'd')));
}

#[test]
fn the_call_writes_the_name_or_the_empty_string() {
    let ctx = ApiContext::default();
    for wide in [true, false] {
        let name = if wide { "GetVolumeNameForVolumeMountPointW" } else { "GetVolumeNameForVolumeMountPointA" };
        let mut memory = Sparse::new(8);
        write_text(&mut memory, 0x100, "C:\\", wide);
        assert_eq!(call(&ctx, &mut memory, name, &[0x100, 0x400, 50]), Some(1));
        assert_eq!(ctx.shared.borrow().last_error, ERROR_MORE_DATA);
        assert_eq!(read_text(&mut memory, 0x400, wide), volume_name(b'C'));
        assert_eq!(call(&ctx, &mut memory, name, &[0x100, 0x400, 49]), Some(0));
        assert_eq!(ctx.shared.borrow().last_error, ERROR_FILENAME_EXCED_RANGE);
        assert_eq!(read_text(&mut memory, 0x400, wide), "");
        // No room at all: the buffer left alone (`vol-room0`).
        write_text(&mut memory, 0x400, "#", wide);
        assert_eq!(call(&ctx, &mut memory, name, &[0x100, 0x400, 0]), Some(0));
        assert_eq!(ctx.shared.borrow().last_error, ERROR_INVALID_PARAMETER);
        assert_eq!(read_text(&mut memory, 0x400, wide), "#");
        assert!(measured("room0").starts_with("vol-room0 ret=0 gle=87 text=(first 0023)"));
    }
}
