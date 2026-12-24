//! DwmEnableBlurBehindWindow (#1884) as `api1884.c` round `dwm-*`
//! printed (`testdata/api1884-windows.txt`, Server 2025 and 2022, x64 and
//! x86 alike), in a 32-bit and a 64-bit process: S_OK for a top-level
//! window with DWM_BB_ENABLE, a blur region or the maximized flag; and
//! E_INVALIDARG for no flags, a flag beyond those, a child window, the
//! desktop, no window or no DWM_BLURBEHIND.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::kernel::syscall::{Args, SystemCalls};
use crate::win32::nt6::testing::Sparse;
use crate::win32::{ApiContext, GuestMemory};

const WINDOWS: &str = include_str!("testdata/api1884-windows.txt");
const BB: u32 = 0x2000;
const S_OK: u32 = 0;
const E_INVALIDARG: u32 = 0x8007_0057;

struct Process {
    ctx: ApiContext,
    m: Sparse,
    x64: bool,
}

impl Process {
    fn call(&mut self, dll: &str, name: &str, args: &[u32]) -> u32 {
        let import = crate::win32::ImportName::ByName(name.into());
        let args = if self.x64 { Args::new(args.iter().map(|&a| u64::from(a)).collect(), true) } else { Args::narrow(args) };
        let outcome = SystemCalls::call(&self.ctx, &mut self.m, dll, &import, &args, 0).unwrap_or_else(|| panic!("{name}"));
        outcome.wide.map_or(outcome.value, |w| w as u32)
    }

    /// DwmEnableBlurBehindWindow with a DWM_BLURBEHIND of `flags`, enable,
    /// region, maximized (None: a NULL pointer).
    fn blur(&mut self, window: u32, bb: Option<(u32, u32, u32, u32)>) -> u32 {
        if let Some((flags, enable, region, maximized)) = bb {
            self.m.write_u32(BB, flags).unwrap();
            self.m.write_u32(BB + 4, enable).unwrap();
            if self.x64 {
                self.m.write_u64(BB + 8, u64::from(region)).unwrap();
                self.m.write_u32(BB + 16, maximized).unwrap();
            } else {
                self.m.write_u32(BB + 8, region).unwrap();
                self.m.write_u32(BB + 12, maximized).unwrap();
            }
        }
        self.call("dwmapi.dll", "DwmEnableBlurBehindWindow", &[window, if bb.is_some() { BB } else { 0 }])
    }

    /// A window `hwnd` of this thread, a child of `parent` or top-level.
    fn window(&mut self, hwnd: u32, style: u32, parent: u32) -> u32 {
        let thread = self.ctx.shared.borrow().main_thread;
        let window = crate::win32::GuestWindow { hwnd, thread, parent, style, visible: true, width: 100, height: 100, ..Default::default() };
        self.ctx.shared.borrow_mut().gui.windows.push(window);
        assert_ne!(self.call("USER32.dll", "IsWindow", &[hwnd]), 0);
        hwnd
    }
}

fn windows(label: &str) -> u32 {
    let head = format!("dwm {label} hr=");
    let line = WINDOWS.lines().find(|l| l.starts_with(&head)).unwrap_or_else(|| panic!("{label}"));
    u32::from_str_radix(line[head.len()..].trim_start_matches("0x"), 16).unwrap()
}

#[test]
fn blur_behind_is_s_ok_for_a_top_level_window_and_invalid_otherwise() {
    for x64 in [false, true] {
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().x64 = x64;
        let mut p = Process { ctx, m: Sparse::new(if x64 { 8 } else { 4 }), x64 };
        // WS_OVERLAPPEDWINDOW, hidden; WS_CHILD | WS_VISIBLE.
        let top = p.window(0x0001_0040, 0x00CF_0000, 0);
        let child = p.window(0x0001_0042, 0x5000_0000, top);
        let region = p.call("GDI32.dll", "CreateRectRgn", &[0, 0, 10, 10]);
        let desktop = p.call("USER32.dll", "GetDesktopWindow", &[]);
        for (label, window, bb) in [
            ("hidden-enable", top, Some((1, 1, 0, 0))),
            ("shown-disable", top, Some((1, 0, 0, 0))),
            ("flags0", top, Some((0, 1, 0, 0))),
            ("region-null", top, Some((3, 1, 0, 0))),
            ("region", top, Some((3, 1, region, 0))),
            ("maximized", top, Some((5, 1, 0, 1))),
            ("flags-junk", top, Some((0x10, 1, 0, 0))),
            ("child", child, Some((1, 1, 0, 0))),
            ("null-hwnd", 0, Some((1, 1, 0, 0))),
            ("bad-hwnd", 0x1234_5678, Some((1, 1, 0, 0))),
            ("desktop", desktop, Some((1, 1, 0, 0))),
            ("null-bb", top, None),
        ] {
            assert_eq!(p.blur(window, bb), windows(label), "{label} x64={x64}");
        }
        assert_eq!((windows("hidden-enable"), windows("null-bb")), (S_OK, E_INVALIDARG));
    }
}
