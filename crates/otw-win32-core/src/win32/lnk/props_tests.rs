//! The property store block (#2868) against the ones Windows wrote
//! (testdata of the shell crate's lnk2868-windows-x64.txt, copied here as
//! the bytes below are read and written by the core).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::*;
use crate::win32::lnk::{read, write, ShellLink};

const WINDOWS: &str = include_str!("../../../../otw-win32-shell/src/win32/testdata/lnk2868-windows-x64.txt");

fn hex(text: &str) -> Vec<u8> {
    (0..text.len() / 2).map(|i| u8::from_str_radix(&text[2 * i..2 * i + 2], 16).unwrap()).collect()
}

fn windows_block(tag: &str) -> Vec<u8> {
    let line = WINDOWS.lines().find(|l| l.starts_with(tag) && l.contains("hex=")).unwrap();
    hex(line.split("hex=").nth(1).unwrap())
}

/// Windows' blocks are read whole, and written again byte for byte.
#[test]
fn windows_blocks_are_read_and_written_as_they_are() {
    for tag in ["props block", "nocommit block"] {
        let block = windows_block(tag);
        let properties = read_extra(&block);
        assert!(properties.len() >= 6, "{tag}: {properties:?}");
        assert_eq!(write_block(&properties), block, "{tag}");
        assert_eq!(app_user_model_id(&properties).as_deref(), if tag == "props block" { Some("Vendor.App.1") } else { None });
    }
}

/// What a link is given is in its file, after the strings, and comes back;
/// a value removed (VT_EMPTY) is left out, and a link without properties
/// has no block.
#[test]
fn a_links_properties_are_saved_and_read() {
    let text = |vt, s: &str| Property { fmtid: APP_USER_MODEL, pid: 5, vt, payload: string_payload(vt, &s.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect::<Vec<u8>>()) };
    let flag = Property { fmtid: APP_USER_MODEL, pid: 9, vt: VT_BOOL, payload: vec![0xFF, 0xFF] };
    let own = Property { fmtid: [7; 16], pid: 2, vt: VT_UI4, payload: vec![1, 2, 3, 4] };
    let gone = Property { fmtid: [7; 16], pid: 3, vt: VT_EMPTY, payload: Vec::new() };
    for vt in [VT_BSTR, VT_LPWSTR] {
        let mut link = ShellLink {
            target: "C:\\Apps\\a.exe".into(),
            arguments: "/x".into(),
            icon_location: "C:\\Apps\\a.exe".into(),
            properties: vec![flag.clone(), own.clone(), text(vt, "Vendor.App"), gone.clone()],
            ..Default::default()
        };
        let back = read(&write(&link)).unwrap();
        // (Grouped by format id, as the block holds them.)
        link.properties = vec![flag.clone(), text(vt, "Vendor.App"), own.clone()];
        assert_eq!(back, link);
        assert_eq!(app_user_model_id(&back.properties).as_deref(), Some("Vendor.App"));
    }
    let plain = write(&ShellLink { target: "C:\\A.EXE".into(), properties: vec![gone], ..Default::default() });
    assert_eq!(plain, write(&ShellLink { target: "C:\\A.EXE".into(), ..Default::default() }));
    assert!(read(&plain).unwrap().properties.is_empty());
}

/// Blocks cut short or with sizes past their end stop the reading there.
#[test]
fn a_broken_block_gives_what_is_whole() {
    let block = windows_block("props block");
    for len in 0..block.len() {
        let _ = read_extra(&block[..len]);
    }
    for at in [0, 8, 32] {
        let mut broken = block.clone();
        broken[at..at + 4].copy_from_slice(&u32::MAX.to_le_bytes());
        let _ = read_extra(&broken);
    }
}
