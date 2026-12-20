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
