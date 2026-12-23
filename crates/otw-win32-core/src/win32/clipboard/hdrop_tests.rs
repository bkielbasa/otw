//! Tests of dropped files.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::*;
use super::test_support::{Bytes, global, process_with, wide_at};

#[test]
fn dropped_files_are_read_back_as_windows_gives_them() {
    let paths = ["C:\\Users\\admin\\Zażółć.txt", "C:\\b.txt"];
    let block = dropfiles(&paths, (5, 7), true);
    assert_eq!(&block[..20], &[20, 0, 0, 0, 5, 0, 0, 0, 7, 0, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0]);
    let (names, point) = dropped_files(&block);
    assert_eq!(names.iter().map(|n| String::from_utf16_lossy(n)).collect::<Vec<_>>(), paths);
    assert_eq!(point, (5, 7));
    // An ANSI block, as older programs make for CF_HDROP.
    let (names, _) = dropped_files(&dropfiles(&["C:\\a.txt", "C:\\b"], (0, 0), false));
    assert_eq!(names, vec!["C:\\a.txt".encode_utf16().collect::<Vec<_>>(), "C:\\b".encode_utf16().collect()]);

    let ctx = ApiContext::default();
    let mut memory = Bytes(Default::default(), 4);
    let drop = global(&ctx, &mut memory, &block);
    assert_eq!(drag_query_file(&ctx, &mut memory, drop, u32::MAX, 0, 0, true), 2);
    assert_eq!(drag_query_file(&ctx, &mut memory, drop, 0, 0, 0, true), 25, "its length");
    assert_eq!(drag_query_file(&ctx, &mut memory, drop, 0, 0x100, 64, true), 25);
    assert_eq!(wide_at(&mut memory, 0x100), paths[0]);
    assert_eq!(drag_query_file(&ctx, &mut memory, drop, 1, 0x200, 5, true), 4, "cut to fit");
    assert_eq!(wide_at(&mut memory, 0x200), "C:\\b");
    assert_eq!(drag_query_file(&ctx, &mut memory, drop, 0, 0x300, 64, false), 25);
    // DragQueryFileA: the code page's form, best fits (#777).
    assert_eq!(memory.read_bytes(0x300, 26).unwrap(), b"C:\\Users\\admin\\Zaz\xF3lc.txt\0");
    assert_eq!(drag_query_file(&ctx, &mut memory, drop, 2, 0x300, 64, true), 0, "no third file");
    assert_eq!(drag_query_point(&ctx, &mut memory, drop, 0x400), 1, "in the client area");
    assert_eq!(memory.read_bytes(0x400, 8).unwrap(), [5, 0, 0, 0, 7, 0, 0, 0]);
}

#[test]
fn files_dropped_go_to_the_window_that_accepts_them() {
    let ctx = process_with(0x10);
    ctx.shared.borrow_mut().gui.windows.push(crate::win32::GuestWindow { hwnd: 0x20, parent: 0x10, ..Default::default() });
    let mut memory = Bytes(Default::default(), 4);
    assert!(!drop_files(&ctx, &mut memory, 0x20, &["C:\\a.txt"], (1, 2)), "nobody takes files");
    drag_accept_files(&ctx, 0x10, true);
    assert!(drop_files(&ctx, &mut memory, 0x20, &["C:\\a.txt"], (1, 2)));
    let message = ctx.shared.borrow().gui.posted.back().map(|m| (m.hwnd, m.message, m.wparam));
    let (hwnd, msg, drop) = message.unwrap();
    assert_eq!((hwnd, msg), (0x10, WM_DROPFILES), "its parent, which accepts them");
    assert_eq!(drag_query_file(&ctx, &mut memory, drop, 0, 0x100, 64, true), 8);
    assert_eq!(wide_at(&mut memory, 0x100), "C:\\a.txt");
    drag_accept_files(&ctx, 0x10, false);
    assert!(!drop_files(&ctx, &mut memory, 0x20, &["C:\\a.txt"], (1, 2)));
}

/// What xmsg1537.c round 1585 printed on Windows (Server 2022 and 2025,
/// 32- and 64-bit the same; runs 51324763615 and 51325287451, #1585):
/// DragQueryFileW/A and DragQueryPoint on blocks the probe made. `files=~`:
/// the list past the block's end, Windows read the heap after it.
const R1585: &str = include_str!("../testdata/xmsg1585-windows.txt");

/// A name's units as the probe prints them: ASCII but `\` as it is, the
/// rest as \xNN or \uNNNN, up to the first zero.
fn r85_text(units: &[u32], wide: bool) -> String {
    let mut out = String::new();
    for &u in units.iter().take_while(|u| **u != 0) {
        match u {
            0x20..=0x7E if u != u32::from(b'\\') => out.push(char::from(u as u8)),
            _ if wide => out.push_str(&format!("\\u{u:04x}")),
            _ => out.push_str(&format!("\\x{u:02x}")),
        }
    }
    out
}

/// `count` units at `at`, in the form asked.
fn r85_units(memory: &mut Bytes, at: u32, count: usize, wide: bool) -> Vec<u32> {
    let unit = if wide { 2 } else { 1 };
    let bytes = memory.read_bytes(at, count * unit).unwrap();
    bytes.chunks(unit).map(|c| if wide { u32::from(u16::from_le_bytes([c[0], c[1]])) } else { u32::from(c[0]) }).collect()
}

/// The probe's `    w I ...` / `    a I ...` line for name `index`.
fn r85_name(ctx: &ApiContext, memory: &mut Bytes, drop: u32, index: u32, wide: bool) -> String {
    const BUF: u32 = 0x6000_0000;
    let fill = |memory: &mut Bytes| memory.write_bytes(BUF, &[0x77; 840]).unwrap();
    let len = drag_query_file(ctx, memory, drop, index, 0, 0, wide);
    let len5 = drag_query_file(ctx, memory, drop, index, 0, 5, wide);
    fill(memory);
    let whole = drag_query_file(ctx, memory, drop, index, BUF, if wide { 400 } else { 800 }, wide);
    let text = r85_text(&r85_units(memory, BUF, 330, wide), wide);
    let mut line = format!("    {} {index} len={len} len5={len5} whole={whole} \"{text}\" err=0", if wide { 'w' } else { 'a' });
    for room in [0, 1, 2, 3, len, len + 1] {
        fill(memory);
        let copied = drag_query_file(ctx, memory, drop, index, BUF, room, wide);
        let shown = r85_units(memory, BUF, (room as usize + 2).min(40), wide);
        let hex: String = shown.iter().map(|u| if wide { format!("{u:04x}") } else { format!("{u:02x}") }).collect();
        line.push_str(&format!(" room{room}={copied}:{hex}"));
    }
    line
}

/// A probe case's list: the C literals with their own terminating zero.
fn r85_list(name: &str) -> Vec<u8> {
    let wide = |text: &str| text.encode_utf16().chain([0]).flat_map(|u| u.to_le_bytes()).collect::<Vec<u8>>();
    let wl = "C:\\dir\\a.txt\0C:\\Za\u{17C}\u{F3}\u{142}\u{107}\\g\u{119}\u{15B}l\u{105}.txt\0D:\\\u{65E5}\u{672C}\\\u{E9}t\u{E9}.doc\0";
    let al = b"C:\\caf\xe9.txt\0D:\\b c\\d.txt\0\0".to_vec();
    let two = wide("E:\\one.txt\0E:\\two.txt\0");
    match name {
        "w20" => wide(wl),
        "a20" | "ansimarkedwide" | "nc1" => al,
        "wemptyfirst" => wide("\0E:\\x.txt\0"),
        "aemptyfirst" => b"\0E:\\x.txt\0\0".to_vec(),
        "atend" | "pastend" | "faraway" => Vec::new(),
        _ if name.starts_with('a') && name[1..].parse::<u32>().is_ok() => al,
        _ => two,
    }
}

/// The block a case line describes, as the probe made it.
fn r85_block(line: &str) -> Vec<u8> {
    let name = line.split(' ').nth(1).unwrap();
    let field = |key: &str| line.split(' ').find_map(|w| w.strip_prefix(&format!("{key}="))).unwrap();
    if let Some(head) = line.split(' ').find_map(|w| w.strip_prefix("head=")) {
        // The 8-byte header's cases: 64 bytes, a list at 8 for old3 and old4.
        let mut block = vec![0u8; 64];
        for (k, byte) in block.iter_mut().take(20).enumerate() {
            *byte = u8::from_str_radix(&head[2 * k..2 * k + 2], 16).unwrap();
        }
        if matches!(name, "old3" | "old4") {
            let list = b"C:\\old.txt\0E:\\b\0\0";
            block[8..8 + list.len()].copy_from_slice(list);
        }
        return block;
    }
    let pfiles: u32 = field("pfiles").parse().unwrap();
    let wide = u32::from_str_radix(field("fwide"), 16).unwrap();
    let nc: u32 = line.split(' ').find_map(|w| w.strip_prefix("fnc=")).map_or(0, |v| v.parse().unwrap());
    let size: usize = field("size").parse().unwrap();
    let (x, y) = match name {
        "w20" | "a20" => (11, 22),
        _ if name.starts_with("nc") => (-7i32, 9),
        _ => (3, 4),
    };
    let mut block = vec![0u8; size];
    for (k, value) in [pfiles, x as u32, y as u32, nc, wide].into_iter().enumerate() {
        block[4 * k..4 * k + 4].copy_from_slice(&value.to_le_bytes());
    }
    let at = pfiles.max(20) as usize;
    for (k, byte) in block.iter_mut().enumerate().take(at).skip(20) {
        *byte = (0xA0 + k) as u8;
    }
    let list = r85_list(name);
    if at + list.len() <= size {
        block[at..at + list.len()].copy_from_slice(&list);
    }
    block
}

#[test]
fn drag_query_file_reads_each_block_as_windows_did() {
    let ctx = ApiContext::default();
    let mut memory = Bytes(Default::default(), 4);
    let lines: Vec<&str> = R1585.lines().collect();
    let mut cases = 0;
    for (k, line) in lines.iter().enumerate() {
        if !line.starts_with("r85 ") {
            continue;
        }
        cases += 1;
        let block = r85_block(line);
        let drop = global(&ctx, &mut memory, &block);
        let count = drag_query_file(&ctx, &mut memory, drop, u32::MAX, 0, 0, true);
        assert_eq!(drag_query_file(&ctx, &mut memory, drop, u32::MAX, 0, 0, false), count, "{line}");
        if line.contains(" fault=") {
            // Windows read a list 256 MB past the block and faulted; OTW
            // finds no names there.
            assert_eq!(count, 0, "{line}");
            continue;
        }
        memory.write_bytes(0x6100_0000, &[0x77; 8]).unwrap();
        let client = drag_query_point(&ctx, &mut memory, drop, 0x6100_0000);
        let (x, y) = (memory.read_u32(0x6100_0000).unwrap() as i32, memory.read_u32(0x6100_0004).unwrap() as i32);
        let seen = format!("point={x},{y} client={client}");
        assert!(line.ends_with(&seen), "{line}: OTW {seen}");
        if line.contains("files=~") {
            continue;
        }
        assert!(line.contains(&format!(" files={count}/{count} ")), "{line}: OTW {count}");
        let mut at = k + 1;
        for index in 0..count.min(if line.contains(" head=") { 2 } else { 4 }) {
            for wide in [true, false] {
                assert_eq!(r85_name(&ctx, &mut memory, drop, index, wide), lines[at], "{line}");
                at += 1;
            }
        }
        if !line.contains(" head=") {
            const BUF: u32 = 0x6200_0000;
            memory.write_bytes(BUF, &[0x77; 32]).unwrap();
            let pw = drag_query_file(&ctx, &mut memory, drop, count, BUF, 10, true);
            let pwn = drag_query_file(&ctx, &mut memory, drop, count, 0, 0, true);
            let pa = drag_query_file(&ctx, &mut memory, drop, count, BUF + 16, 10, false);
            let pan = drag_query_file(&ctx, &mut memory, drop, count, 0, 0, false);
            let (first_w, first_a) = (r85_units(&mut memory, BUF, 1, true)[0], r85_units(&mut memory, BUF + 16, 1, false)[0]);
            assert_eq!(format!("    past w={pw}/{pwn} first={first_w:04x} a={pa}/{pan} first={first_a:02x} err=0"), lines[at], "{line}");
        }
    }
    assert_eq!(cases, 50, "every case replayed");
}
