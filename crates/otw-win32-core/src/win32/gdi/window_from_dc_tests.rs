//! `wfdc1851.c` (#1851) replayed against what Windows printed
//! (`testdata/wfdc1851-windows.txt`, Server 2025 x64; 2022 and x86 the
//! same): WindowFromDC names the window of a DC from GetDC, GetWindowDC,
//! GetDCEx and BeginPaint, the desktop for GetDC(NULL)'s, and no window
//! for a memory DC, CreateDC's of the display, a DC released, ended or of
//! a destroyed window, or a handle that is no DC; the last error stays.
//! Qt's OpenGL setup (Audacity 4) gave up on WindowFromDC's NULL.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::fmt::Write;

use crate::kernel::pe::ImportName;
use crate::win32::nt6::testing::Sparse;
use crate::win32::user::DESKTOP_HWND;
use crate::win32::{ApiContext, GuestMemory, GuestWindow};

const WINDOWS: &str = include_str!("testdata/wfdc1851-windows.txt");
const TOP: u32 = 0x1_0010;
const CHILD: u32 = 0x1_0020;
const OWNDC: u32 = 0x1_0030;
const CLASSDC: u32 = 0x1_0040;
const PAINT: u32 = 0x8_0000;
const DISPLAY: u32 = 0x8_1000;

fn api(ctx: &ApiContext, m: &mut Sparse, dll: &str, name: &str, args: &[u32]) -> u32 {
    crate::win32::dispatch_with_memory(ctx, m, dll, &ImportName::ByName(name.into()), args, 0)
        .unwrap_or_else(|| panic!("{name} not handled"))
        .value
}

fn say(ctx: &ApiContext, m: &mut Sparse, out: &mut String, label: &str, dc: u32) {
    ctx.shared.borrow_mut().last_error = 0xdead;
    let window = match api(ctx, m, "USER32.dll", "WindowFromDC", &[dc]) {
        0 => "null",
        TOP => "top",
        CHILD => "child",
        OWNDC => "owndc",
        CLASSDC => "classdc",
        DESKTOP_HWND => "desktop",
        _ => "other",
    };
    writeln!(out, "wfdc-{label} window={window} gle={}", ctx.shared.borrow().last_error).unwrap();
}

#[test]
fn window_from_dc_names_the_window_a_dc_draws_on_as_windows_does_32() {
    run(false);
}

#[test]
fn window_from_dc_names_the_window_a_dc_draws_on_as_windows_does_64() {
    run(true);
}

fn run(x64: bool) {
    let ctx = ApiContext::default();
    {
        let mut shared = ctx.shared.borrow_mut();
        shared.x64 = x64;
        shared.gui.screen = (1024, 768);
        let window = |hwnd: u32, parent: u32, style: u32| GuestWindow {
            hwnd,
            parent,
            title: "w".into(),
            x: 10,
            y: 10,
            width: 200,
            height: 150,
            style,
            visible: style & 0x1000_0000 != 0,
            ..Default::default()
        };
        shared.gui.windows.push(window(TOP, 0, 0x10CF_0000));
        shared.gui.windows.push(window(CHILD, TOP, 0x5000_0000));
        shared.gui.windows.push(window(OWNDC, 0, 0x00CF_0000));
        shared.gui.windows.push(window(CLASSDC, 0, 0x00CF_0000));
    }
    let mut m = Sparse::new(if x64 { 8 } else { 4 });
    m.write_bytes(DISPLAY, b"DISPLAY\0").unwrap();
    let (ctx, m) = (&ctx, &mut m);
    let mut out = String::from("wfdc-made 1\n");
    let user = |m: &mut Sparse, name: &str, args: &[u32]| api(ctx, m, "USER32.dll", name, args);

    let dc = user(m, "GetDC", &[TOP]);
    say(ctx, m, &mut out, "getdc", dc);
    user(m, "ReleaseDC", &[TOP, dc]);
    say(ctx, m, &mut out, "after-releasedc", dc);
    let dc = user(m, "GetWindowDC", &[TOP]);
    say(ctx, m, &mut out, "getwindowdc", dc);
    user(m, "ReleaseDC", &[TOP, dc]);
    let dc = user(m, "GetDCEx", &[TOP, 0, 0x1 | 0x2]); // DCX_WINDOW | DCX_CACHE
    say(ctx, m, &mut out, "getdcex-window", dc);
    user(m, "ReleaseDC", &[TOP, dc]);
    let dc = user(m, "GetDCEx", &[CHILD, 0, 0x20]); // DCX_PARENTCLIP
    say(ctx, m, &mut out, "getdcex-child-parentclip", dc);
    user(m, "ReleaseDC", &[CHILD, dc]);
    let dc = user(m, "GetDC", &[CHILD]);
    say(ctx, m, &mut out, "getdc-child", dc);
    user(m, "ReleaseDC", &[CHILD, dc]);
    let dc = user(m, "GetDC", &[OWNDC]);
    say(ctx, m, &mut out, "getdc-owndc", dc);
    user(m, "ReleaseDC", &[OWNDC, dc]);
    say(ctx, m, &mut out, "owndc-after-releasedc", dc);
    let dc = user(m, "GetDC", &[CLASSDC]);
    say(ctx, m, &mut out, "getdc-classdc", dc);
    user(m, "ReleaseDC", &[CLASSDC, dc]);
    let dc = user(m, "GetDC", &[0]);
    say(ctx, m, &mut out, "getdc-null", dc);
    user(m, "ReleaseDC", &[0, dc]);
    let dc = user(m, "GetWindowDC", &[0]);
    say(ctx, m, &mut out, "getwindowdc-null", dc);
    user(m, "ReleaseDC", &[0, dc]);
    let dc = api(ctx, m, "GDI32.dll", "CreateCompatibleDC", &[0]);
    say(ctx, m, &mut out, "compatible", dc);
    api(ctx, m, "GDI32.dll", "DeleteDC", &[dc]);
    let dc = api(ctx, m, "GDI32.dll", "CreateDCA", &[DISPLAY, 0, 0, 0]);
    assert_ne!(dc, 0, "CreateDC of the display");
    say(ctx, m, &mut out, "createdc-display", dc);
    api(ctx, m, "GDI32.dll", "DeleteDC", &[dc]);
    say(ctx, m, &mut out, "null", 0);
    say(ctx, m, &mut out, "bad", 0x1234_5678);

    user(m, "InvalidateRect", &[TOP, 0, 1]);
    let dc = user(m, "BeginPaint", &[TOP, PAINT]);
    assert_ne!(dc, 0, "BeginPaint");
    say(ctx, m, &mut out, "beginpaint", dc);
    user(m, "EndPaint", &[TOP, PAINT]);
    say(ctx, m, &mut out, "after-endpaint", dc);
    out += "wfdc-painted 1\n";

    let dc = user(m, "GetDC", &[TOP]);
    user(m, "DestroyWindow", &[TOP]);
    say(ctx, m, &mut out, "after-destroywindow", dc);
    out += "end\n";

    // OTW has no own DCs yet (#1881): a CS_OWNDC window's DC is
    // released as any other, and so names no window after ReleaseDC.
    let windows = WINDOWS.replace("wfdc-owndc-after-releasedc window=owndc", "wfdc-owndc-after-releasedc window=null");
    let ours: Vec<&str> = out.lines().collect();
    let windows: Vec<&str> = windows.lines().collect();
    assert_eq!(ours, windows);
}
