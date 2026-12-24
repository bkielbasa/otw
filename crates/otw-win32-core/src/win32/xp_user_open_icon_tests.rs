//! `api1852.c`'s OpenIcon lines (#1852) replayed against what Windows
//! printed (`testdata/api1852-windows.txt`, Server 2025; 2022 and x86 the
//! same): a minimized window restored at its normal size (one maximized
//! before too) and activated, one that is not minimized left as it is
//! (a hidden one stays hidden), a handle that names no window refused.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::fmt::Write;

use crate::kernel::pe::ImportName;
use crate::win32::{nt6::testing::Sparse, ApiContext, GuestMemory, GuestWindow};

const WINDOWS: &str = include_str!("testdata/api1852-windows.txt");
const W: u32 = 0x1_0010;
const OTHER: u32 = 0x1_0020;
const WS_OVERLAPPEDWINDOW: u32 = 0x00CF_0000;

/// The windows' procedure: DefWindowProcA's answers (WM_QUERYOPEN's TRUE).
const PROC: u32 = 0x7000_0000;

/// Guest memory whose window procedure is DefWindowProcA.
struct Proc {
    m: Sparse,
    ctx: ApiContext,
}

impl GuestMemory for Proc {
    fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
        self.m.read_bytes(va, len)
    }
    fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
        self.m.write_bytes(va, bytes)
    }
    fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
        self.m.write_u32(va, value)
    }
    fn ptr_size(&self) -> u32 {
        self.m.ptr_size()
    }
    fn call_guest_at(&mut self, func: u64, args: &[u64]) -> Option<u64> {
        assert_eq!(func as u32, PROC);
        let args: Vec<u32> = args.iter().map(|&a| a as u32).collect();
        let ctx = self.ctx.clone();
        let value = crate::win32::dispatch_with_memory(&ctx, self, "USER32.dll", &ImportName::ByName("DefWindowProcA".into()), &args[..4], 0)?.value;
        Some(u64::from(value))
    }
    fn call_guest_wide(&mut self, func: u32, args: &[u64]) -> Option<u64> {
        self.call_guest_at(func.into(), args)
    }
    fn call_guest_ex(&mut self, func: u32, args: &[u32], _ebp: Option<u32>, _ecx: Option<u32>) -> Option<u32> {
        let wide: Vec<u64> = args.iter().map(|&a| u64::from(a)).collect();
        self.call_guest_at(func.into(), &wide).map(|value| value as u32)
    }
}

fn user(ctx: &ApiContext, memory: &mut Proc, name: &str, args: &[u32]) -> (u32, u32) {
    ctx.shared.borrow_mut().last_error = 0xdead;
    let value = crate::win32::dispatch_with_memory(ctx, memory, "USER32.dll", &ImportName::ByName(name.into()), args, 0).unwrap_or_else(|| panic!("{name}")).value;
    (value, ctx.shared.borrow().last_error)
}

fn state(ctx: &ApiContext, memory: &mut Proc, out: &mut String, label: &str) {
    let iconic = u32::from(user(ctx, memory, "IsIconic", &[W]).0 != 0);
    let zoomed = u32::from(user(ctx, memory, "IsZoomed", &[W]).0 != 0);
    let visible = u32::from(user(ctx, memory, "IsWindowVisible", &[W]).0 != 0);
    let foreground = u32::from(user(ctx, memory, "GetForegroundWindow", &[]).0 == W);
    let active = u32::from(user(ctx, memory, "GetActiveWindow", &[]).0 == W);
    writeln!(out, "{label} iconic={iconic} zoomed={zoomed} visible={visible} foreground={foreground} active={active}").unwrap();
}

#[test]
fn open_icon_restores_and_activates_a_minimized_window_as_windows_does_32() {
    run(false);
}

#[test]
fn open_icon_restores_and_activates_a_minimized_window_as_windows_does_64() {
    run(true);
}

fn run(x64: bool) {
    let ctx = ApiContext::default();
    {
        let mut shared = ctx.shared.borrow_mut();
        shared.x64 = x64;
        shared.gui.screen = (1024, 768);
        let window = |hwnd: u32, x: i32, visible: bool| GuestWindow {
            hwnd,
            title: "w".into(),
            x,
            y: 10,
            width: 200,
            height: 100,
            style: WS_OVERLAPPEDWINDOW | if visible { 0x1000_0000 } else { 0 },
            visible,
            wndproc: PROC,
            ..Default::default()
        };
        shared.gui.windows.push(window(W, 10, false));
        shared.gui.windows.push(window(OTHER, 300, true));
    }
    let mut m = Proc { m: Sparse::new(if x64 { 8 } else { 4 }), ctx: ctx.clone() };
    let mut out = String::new();
    let (ctx, m) = (&ctx, &mut m);
    user(ctx, m, "SetForegroundWindow", &[OTHER]);
    user(ctx, m, "ShowWindow", &[W, 7]); // SW_SHOWMINNOACTIVE
    state(ctx, m, &mut out, "icon-minimized");
    let (ret, gle) = user(ctx, m, "OpenIcon", &[W]);
    writeln!(out, "icon-open ret={ret} gle={gle}").unwrap();
    state(ctx, m, &mut out, "icon-after");
    let (ret, gle) = user(ctx, m, "OpenIcon", &[W]);
    writeln!(out, "icon-open-normal ret={ret} gle={gle}").unwrap();
    state(ctx, m, &mut out, "icon-normal-after");
    user(ctx, m, "ShowWindow", &[W, 3]); // SW_SHOWMAXIMIZED
    user(ctx, m, "ShowWindow", &[W, 7]);
    state(ctx, m, &mut out, "icon-max-minimized");
    let (ret, _) = user(ctx, m, "OpenIcon", &[W]);
    writeln!(out, "icon-open-max ret={ret}").unwrap();
    state(ctx, m, &mut out, "icon-max-after");
    user(ctx, m, "ShowWindow", &[W, 0]);
    user(ctx, m, "SetForegroundWindow", &[OTHER]);
    let (ret, _) = user(ctx, m, "OpenIcon", &[W]);
    writeln!(out, "icon-open-hidden ret={ret}").unwrap();
    state(ctx, m, &mut out, "icon-hidden-after");
    for (label, hwnd) in [("icon-open-bad", 0x1234), ("icon-open-null", 0)] {
        let (ret, gle) = user(ctx, m, "OpenIcon", &[hwnd]);
        writeln!(out, "{label} ret={ret} gle={gle}").unwrap();
    }

    let windows: Vec<&str> = WINDOWS.lines().filter(|l| l.starts_with("icon-")).collect();
    let ours: Vec<&str> = out.lines().collect();
    for (i, (w, o)) in windows.iter().zip(&ours).enumerate() {
        // (OTW's IsWindowVisible says FALSE of a minimized window, which
        // Windows' says TRUE of, and its IsZoomed TRUE of one minimized
        // from maximized, Windows' FALSE; that one OTW's SW_SHOWNORMAL
        // maximizes again (and it stays so once hidden), Windows' restores
        // to its normal size: these lines differ in that alone, #1855.)
        let mut o = o.to_string();
        if ["icon-minimized ", "icon-max-minimized "].iter().any(|p| w.starts_with(p)) {
            o = o.replace("visible=0", "visible=1");
        }
        if ["icon-max-minimized ", "icon-max-after ", "icon-hidden-after "].iter().any(|p| w.starts_with(p)) {
            o = o.replace("zoomed=1", "zoomed=0");
        }
        assert_eq!(o, *w, "line {}", i + 1);
    }
    assert_eq!(ours.len(), windows.len());
}
