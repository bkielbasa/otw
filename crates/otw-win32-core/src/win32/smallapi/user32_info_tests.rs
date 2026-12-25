//! InternalGetWindowText and GetWindowInfo against Windows' answers to
//! `conf2229.c` (testdata/conf2229-windows-x64.txt; x86's the same), as
//! a 32-bit and a 64-bit program call them.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::super::testing::{api, both, Sparse};
use crate::win32::{ApiContext, GuestMemory};

const WINDOWS: &str = include_str!("../testdata/conf2229-windows-x64.txt");
const U32: &str = "USER32.dll";
const TOP: u32 = 0x30;
const CHILD: u32 = 0x34;
const ATOM: u32 = 0xC229;
const BUF: u32 = 0x2000;
const INFO: u32 = 0x3000;
const RECT: u32 = 0x3800;
const WS_OVERLAPPEDWINDOW: u32 = 0x00CF_0000;
const WS_CHILD: u32 = 0x4000_0000;
const WS_BORDER: u32 = 0x0080_0000;
const WS_EX_TOOLWINDOW: u32 = 0x80;
const WS_EX_CLIENTEDGE: u32 = 0x200;

/// The probe's windows: "Probe title", overlapped, and its child with a
/// border and a client edge and no text.
fn windows(ctx: &ApiContext) {
    let mut shared = ctx.shared.borrow_mut();
    shared.gui.classes.push(crate::win32::GuestClass { name: "conf2229".into(), atom: ATOM, ..Default::default() });
    let top = crate::win32::GuestWindow {
        hwnd: TOP,
        class: "conf2229".into(),
        title: "Probe title".into(),
        x: 100,
        y: 100,
        width: 300,
        height: 200,
        style: WS_OVERLAPPEDWINDOW,
        ex_style: WS_EX_TOOLWINDOW,
        ..Default::default()
    };
    let child = crate::win32::GuestWindow {
        hwnd: CHILD,
        class: "conf2229".into(),
        parent: TOP,
        x: 5,
        y: 6,
        width: 50,
        height: 40,
        style: WS_CHILD | WS_BORDER,
        ex_style: WS_EX_CLIENTEDGE,
        ..Default::default()
    };
    shared.gui.windows.push(top);
    shared.gui.windows.push(child);
}

fn error(ctx: &ApiContext) -> u32 {
    ctx.shared.borrow().last_error
}

#[test]
fn internal_get_window_text_copies_the_windows_own_text() {
    let mut checked = 0;
    for (ctx, mut m) in both() {
        windows(&ctx);
        for line in WINDOWS.lines().filter_map(|l| l.strip_prefix("user InternalGetWindowText ")) {
            let (case, rest) = line.split_once(": ").unwrap();
            let Ok(size) = case.parse::<u32>() else { continue };
            let ret: u32 = rest.split(' ').next().unwrap()["ret=".len()..].parse().unwrap();
            let out = &rest[rest.find("out=\"").unwrap() + 5..rest.len() - 1];
            let _ = m.write_bytes(BUF, &(0..13).flat_map(|_| [b'#', 0]).collect::<Vec<u8>>());
            ctx.shared.borrow_mut().last_error = 0xBEEF;
            assert_eq!(api(&ctx, &mut m, U32, "InternalGetWindowText", &[TOP, BUF, size]), ret, "{line}");
            assert_eq!(error(&ctx), 0xBEEF, "{line}");
            let shown: String = (0..13)
                .map(|i| match m.read_bytes(BUF + 2 * i, 2).unwrap()[0] {
                    0 => '0',
                    c => c as char,
                })
                .collect();
            assert_eq!(shown, out, "{line}");
            checked += 1;
        }
        assert_eq!(api(&ctx, &mut m, U32, "InternalGetWindowText", &[0, BUF, 32]), 0);
        assert_eq!(error(&ctx), 1400, "not a window");
        ctx.shared.borrow_mut().last_error = 0xBEEF;
        let _ = m.write_bytes(BUF, b"#\0");
        assert_eq!(api(&ctx, &mut m, U32, "InternalGetWindowText", &[CHILD, BUF, 32]), 0);
        assert_eq!((error(&ctx), m.read_bytes(BUF, 2).unwrap()), (0xBEEF, vec![0, 0]), "no text");
    }
    assert_eq!(checked, 2 * 6);
}

fn rect(m: &mut Sparse, at: u32) -> [i32; 4] {
    [0, 4, 8, 12].map(|o| m.read_u32(at + o).unwrap() as i32)
}

#[test]
fn get_window_info_gives_the_windows_rectangles_styles_frame_and_class() {
    for (ctx, mut m) in both() {
        windows(&ctx);
        for (hwnd, borders) in [(TOP, 8), (CHILD, 1)] {
            let _ = m.write_bytes(INFO, &[0xAB; 60]);
            let _ = m.write_u32(INFO, 60);
            assert_eq!(api(&ctx, &mut m, U32, "GetWindowInfo", &[hwnd, INFO]), 1);
            assert_eq!(m.read_u32(INFO), Some(60), "cbSize");
            api(&ctx, &mut m, U32, "GetWindowRect", &[hwnd, RECT]);
            assert_eq!(rect(&mut m, INFO + 4), rect(&mut m, RECT), "rcWindow");
            api(&ctx, &mut m, U32, "GetClientRect", &[hwnd, RECT]);
            let size = rect(&mut m, RECT);
            let _ = m.write_bytes(RECT, &[0; 8]);
            api(&ctx, &mut m, U32, "ClientToScreen", &[hwnd, RECT]);
            let (x, y) = (m.read_u32(RECT).unwrap() as i32, m.read_u32(RECT + 4).unwrap() as i32);
            assert_eq!(rect(&mut m, INFO + 20), [x, y, x + size[2], y + size[3]], "rcClient");
            assert_eq!(m.read_u32(INFO + 36), Some(api(&ctx, &mut m, U32, "GetWindowLongW", &[hwnd, -16i32 as u32])));
            assert_eq!(m.read_u32(INFO + 40), Some(api(&ctx, &mut m, U32, "GetWindowLongW", &[hwnd, -20i32 as u32])));
            assert_eq!(m.read_u32(INFO + 44), Some(0), "not active");
            assert_eq!((m.read_u32(INFO + 48), m.read_u32(INFO + 52)), (Some(borders), Some(borders)), "borders of {hwnd:#x}");
            assert_eq!(m.read_bytes(INFO + 56, 4).unwrap(), [0x29, 0xC2, 0x00, 0x05], "atom, creator version");
        }
        // A cbSize of 0 is filled all the same, with the last error 87.
        let _ = m.write_bytes(INFO, &[0; 60]);
        ctx.shared.borrow_mut().last_error = 0xBEEF;
        assert_eq!(api(&ctx, &mut m, U32, "GetWindowInfo", &[TOP, INFO]), 1);
        assert_eq!((error(&ctx), m.read_u32(INFO), m.read_u32(INFO + 36)), (87, Some(0), Some(WS_OVERLAPPEDWINDOW)));
        assert_eq!(api(&ctx, &mut m, U32, "GetWindowInfo", &[0, INFO]), 0);
        assert_eq!(error(&ctx), 1400);
    }
    for case in ["0: ok=1 cbSize=60 window=1 client=1 style=1 exstyle=1 status=0 borders=8,8 atom=1 version=0x500", "1: ok=1 cbSize=60 window=1 client=1 style=1 exstyle=1 status=0 borders=1,1 atom=1 version=0x500", "cbSize0: ok=1 error=87 cbSize=0", "null: ok=0 error=1400"] {
        assert!(WINDOWS.contains(&format!("user GetWindowInfo {case}\n")), "{case}");
    }
}
