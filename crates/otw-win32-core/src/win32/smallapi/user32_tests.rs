//! USER32's small functions as a 32-bit and a 64-bit program call them:
//! a window's class word, class name and module (against Windows'
//! answers to `api1941.c`, testdata/api1941-windows.txt), and the other
//! forms of functions OTW had, against those.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::super::testing::{api, both, fill, get, lines, put, quoted, shown, Sparse};
use crate::win32::{ApiContext, GuestMemory};

const U32: &str = "USER32.dll";
const HWND: u32 = 0x30;
const ATOM: u32 = 0xC123;
const BUF: u32 = 0x2000;
const BUF2: u32 = 0x2800;
const TEXT: u32 = 0x1000;

/// A window of the class "Static" (its atom ATOM, two extra bytes 0x1941).
fn with_window(ctx: &ApiContext) {
    let mut shared = ctx.shared.borrow_mut();
    shared.gui.classes.push(crate::win32::GuestClass { name: "Static".into(), atom: ATOM, cls_extra: 2, extra: vec![0x41, 0x19], ..Default::default() });
    shared.gui.windows.push(crate::win32::GuestWindow { hwnd: HWND, class: "Static".into(), visible: true, width: 10, height: 10, ..Default::default() });
}

#[test]
fn a_windows_class_word_and_name_are_as_windows_gives_them() {
    for (ctx, mut m) in both() {
        with_window(&ctx);
        assert_eq!(api(&ctx, &mut m, U32, "GetClassWord", &[HWND, -32i32 as u32]), ATOM, "GCW_ATOM");
        assert_eq!(api(&ctx, &mut m, U32, "GetClassWord", &[HWND, 0]), 0x1941, "the extra bytes");
        assert_eq!(api(&ctx, &mut m, U32, "GetClassWord", &[HWND, -4i32 as u32]), 0);
        for line in lines("RealGetWindowClassW ") {
            let size: u32 = line.split(' ').nth(2).unwrap().parse().unwrap();
            let count = quoted(line, "out").replace("\\u0000", "0").len();
            for wide in [true, false] {
                let name = if wide { "RealGetWindowClassW" } else { "RealGetWindowClassA" };
                fill(&mut m, BUF, count, wide);
                let ret = api(&ctx, &mut m, U32, name, &[HWND, BUF, size]);
                assert_eq!(ret.to_string(), super::super::testing::field(line, "ret"), "{name}: {line}");
                assert_eq!(shown(&mut m, BUF, count, wide), quoted(line, "out"), "{name}: {line}");
            }
        }
    }
    assert_eq!(lines("GetClassWord GCW_ATOM same=1").len(), 1);
}

#[test]
fn a_windows_module_is_its_instances_file() {
    for (ctx, mut m) in both() {
        with_window(&ctx);
        for wide in [true, false] {
            let s = if wide { "W" } else { "A" };
            let instance = api(&ctx, &mut m, U32, "GetWindowLongW", &[HWND, -6i32 as u32]);
            let _ = m.write_bytes(BUF, &[0; 64]);
            let _ = m.write_bytes(BUF2, &[0; 64]);
            let ours = api(&ctx, &mut m, U32, &format!("GetWindowModuleFileName{s}"), &[HWND, BUF, 30]);
            let theirs = api(&ctx, &mut m, "KERNEL32.dll", &format!("GetModuleFileName{s}"), &[instance, BUF2, 30]);
            assert_eq!((ours, get(&mut m, BUF, wide)), (theirs, get(&mut m, BUF2, wide)), "{s}");
        }
    }
}

#[test]
fn oem_buffers_convert_the_count_given_without_a_terminator() {
    for (ctx, mut m) in both() {
        // "é" is 0xE9 in 1252 and 0x82 in 437.
        let _ = m.write_bytes(TEXT, &[b'a', 0xE9, b'b', b'c']);
        let _ = m.write_bytes(BUF, &[b'#'; 4]);
        assert_eq!(api(&ctx, &mut m, U32, "CharToOemBuffA", &[TEXT, BUF, 2]), 1);
        assert_eq!(m.read_bytes(BUF, 4).unwrap(), [b'a', 0x82, b'#', b'#']);
        assert_eq!(api(&ctx, &mut m, U32, "OemToCharBuffA", &[BUF, BUF2, 2]), 1);
        assert_eq!(m.read_bytes(BUF2, 2).unwrap(), [b'a', 0xE9]);
        put(&mut m, TEXT, "a\u{e9}", true);
        let _ = m.write_bytes(BUF, &[b'#'; 4]);
        assert_eq!(api(&ctx, &mut m, U32, "CharToOemBuffW", &[TEXT, BUF, 2]), 1);
        assert_eq!(m.read_bytes(BUF, 3).unwrap(), [b'a', 0x82, b'#']);
        let _ = m.write_bytes(BUF2, &[b'#'; 6]);
        assert_eq!(api(&ctx, &mut m, U32, "OemToCharBuffW", &[BUF, BUF2, 2]), 1);
        assert_eq!(m.read_bytes(BUF2, 6).unwrap(), [b'a', 0, 0xE9, 0, b'#', b'#']);
    }
}

/// The two calls' answers.
fn same(ctx: &ApiContext, m: &mut Sparse, one: (&str, &[u32]), other: (&str, &[u32])) {
    assert_eq!(api(ctx, m, U32, one.0, one.1), api(ctx, m, U32, other.0, other.1), "{} and {}", one.0, other.0);
}

#[test]
fn the_other_forms_answer_as_the_functions_they_stand_for() {
    for (ctx, mut m) in both() {
        for byte in [b'a', b'Z', b'5', b' ', 0xE9, 0xC9, 0xAA] {
            let wide = u32::from(crate::win32::unicode::cp_unit(crate::win32::unicode::ACP, byte));
            for (a, w) in [("IsCharAlphaA", "IsCharAlphaW"), ("IsCharAlphaNumericA", "IsCharAlphaNumericW"), ("IsCharLowerA", "IsCharLowerW"), ("IsCharUpperA", "IsCharUpperW")] {
                same(&ctx, &mut m, (a, &[u32::from(byte)]), (w, &[wide]));
            }
        }
        same(&ctx, &mut m, ("GetSystemDpiForProcess", &[u32::MAX]), ("GetDpiForSystem", &[]));
        let ours = api(&ctx, &mut m, U32, "GetPhysicalCursorPos", &[BUF]);
        let point = m.read_u64(BUF);
        assert_eq!((ours, point), (api(&ctx, &mut m, U32, "GetCursorPos", &[BUF]), m.read_u64(BUF)));
        assert_eq!(api(&ctx, &mut m, U32, "GetInputState", &[]), 0, "nothing in the queue");
        assert_eq!(api(&ctx, &mut m, U32, "IsWow64Message", &[]), 0);
        assert_eq!(api(&ctx, &mut m, U32, "DisableProcessWindowsGhosting", &[]), 0);
        // An icon directory of one 32x32 entry: its resource id.
        let mut directory = vec![0, 0, 1, 0, 1, 0];
        directory.extend([32, 32, 0, 0, 1, 0, 32, 0, 0x80, 0x10, 0, 0, 7, 0]);
        let _ = m.write_bytes(TEXT, &directory);
        same(&ctx, &mut m, ("LookupIconIdFromDirectory", &[TEXT, 1]), ("LookupIconIdFromDirectoryEx", &[TEXT, 1, 0, 0, 0]));
    }
}
