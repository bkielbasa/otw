//! When a toolbar's style has TBSTYLE_TRANSPARENT, and the style it goes
//! by apart from its window's (#2342): `scripts/windows-oracle/tb2342.c`
//! replayed line for line as a 32-bit and as a 64-bit program against
//! what Windows printed (`testdata/tb2342-windows.txt`, the same with
//! comctl32 versions 5 and 6; run 51916797299, Server 2025 and 2022, x64
//! and x86 alike). Not compared: the "erase"
//! lines in version 6 (the probe's class had no theme there, OTW's
//! toolbars do) and the last two, WM_SETREDRAW's (vis2303.c's are
//! replayed by `comctl32::tests::vis2303`).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::*;
use crate::kernel::{pe::ImportName, syscall::{Args, SystemCalls}};
use crate::win32::nt6::testing::Sparse;
use crate::win32::x64::{View, WNDCLASS};

const WINDOWS: &str = include_str!("../testdata/tb2342-windows.txt");
/// The probe's class over ToolbarWindow32, and its parent's.
const OVER: u32 = 0x40_9000;
const PARENT: u32 = 0x40_A000;
const CLASS: u32 = 0x3000;
const NAME: u32 = 0x3100;
const PARENT_NAME: u32 = 0x3200;
const BUTTON: u32 = 0x3300;
const GWL_STYLE: u32 = -16i32 as u32;
const TB_SETSTYLE: u32 = 0x438;
const TB_GETSTYLE: u32 = 0x439;
const WS_VISIBLE: u32 = 0x1000_0000;
const WS_BORDER: u32 = 0x0080_0000;

struct Probe<'a> {
    ctx: &'a ApiContext,
    memory: Sparse,
    parent: u32,
    logging: bool,
    erases: u32,
    prints: u32,
    out: Vec<String>,
}

impl GuestMemory for Probe<'_> {
    fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
        self.memory.read_bytes(va, len)
    }
    fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
        self.memory.write_bytes(va, bytes)
    }
    fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
        self.memory.write_u32(va, value)
    }
    fn ptr_size(&self) -> u32 {
        self.memory.ptr_size()
    }
    fn call_guest(&mut self, func: u32, args: &[u32]) -> Option<u32> {
        let (hwnd, msg, wparam, lparam) = (args[0], args[1], args[2], args[3]);
        let ctx = self.ctx;
        if func == PARENT {
            self.erases += u32::from(msg == user::WM_ERASEBKGND);
            self.prints += u32::from(msg == 0x0318);
            return Some(user::def_window_proc(ctx, self, hwnd, msg, wparam, lparam));
        }
        assert_eq!(func, OVER);
        if !self.logging {
            return Some(toolbar_proc(ctx, self, hwnd, msg, wparam, lparam));
        }
        let before = self.style(hwnd);
        if matches!(msg, user::WM_STYLECHANGING | user::WM_STYLECHANGED) {
            let name = if msg == user::WM_STYLECHANGING { "WM_STYLECHANGING" } else { "WM_STYLECHANGED" };
            let (old, new) = (self.read_u32(lparam).unwrap(), self.read_u32(lparam + 4).unwrap());
            self.out.push(format!("    {name} {} old {old:08x} new {new:08x}", wparam as i32));
        }
        let answer = toolbar_proc(ctx, self, hwnd, msg, wparam, lparam);
        if matches!(msg, user::WM_NCCREATE | user::WM_CREATE) {
            let name = if msg == user::WM_CREATE { "WM_CREATE" } else { "WM_NCCREATE" };
            let after = self.style(hwnd);
            self.out.push(format!("    {name} {before:08x} -> {after:08x}"));
        }
        Some(answer)
    }
}

impl Probe<'_> {
    fn api(&mut self, name: &str, args: &[u32]) -> u32 {
        let ctx = self.ctx;
        let import = ImportName::ByName(name.into());
        let outcome = if self.memory.ptr_size() == 8 {
            let wide = args.iter().map(|&a| u64::from(a)).collect();
            SystemCalls::call(ctx, self, "USER32.dll", &import, &Args::new(wide, true), 0)
        } else {
            crate::win32::dispatch_with_memory(ctx, self, "USER32.dll", &import, args, 0)
        };
        outcome.unwrap_or_else(|| panic!("{name}")).value
    }

    fn style(&mut self, hwnd: u32) -> u32 {
        self.api("GetWindowLongA", &[hwnd, GWL_STYLE])
    }

    fn send(&mut self, hwnd: u32, msg: u32, lparam: u32) -> u32 {
        self.api("SendMessageA", &[hwnd, msg, 0, lparam])
    }

    fn class(&mut self, proc: u32, name: u32, text: &[u8]) {
        self.memory.write_bytes(name, text).unwrap();
        let class = View::new(&self.memory, &WNDCLASS, CLASS);
        class.set(self, 1, proc);
        class.set(self, 9, name);
        assert_ne!(self.api("RegisterClassA", &[CLASS]), 0);
    }

    fn make(&mut self, style: u32) -> u32 {
        let hwnd = self.api("CreateWindowExA", &[0, NAME, 0, user::WS_CHILD | style, 0, 0, 200, 30, self.parent, 300, 0, 0]);
        assert_ne!(hwnd, 0);
        hwnd
    }

    fn state(&mut self, what: &str, hwnd: u32) {
        let (style, own) = (self.style(hwnd), self.send(hwnd, TB_GETSTYLE, 0));
        self.out.push(format!("  {what}: style {style:08x} TB_GETSTYLE {own:08x}"));
    }

    fn create(&mut self, style: u32) {
        self.out.push(format!("  create {:08x}", user::WS_CHILD | style));
        self.logging = true;
        let hwnd = self.make(style);
        self.logging = false;
        self.state("created", hwnd);
        self.api("DestroyWindow", &[hwnd]);
    }

    fn sets(&mut self, style: u32, message: bool) {
        self.out.push(format!("  from {:08x}", user::WS_CHILD | style));
        let hwnd = self.make(style);
        self.state("made", hwnd);
        for low in [0x0801, 0x0001, 0x8001, 0x0001, 0x8801, 0x0801, 0x1801, 0x0800, 0x0000, 0x0804, 0x0802, 0x0803, 0x0801] {
            let to = self.style(hwnd) & 0xFFFF_0000 | low;
            self.logging = true;
            if message {
                self.send(hwnd, TB_SETSTYLE, to);
            } else {
                self.api("SetWindowLongA", &[hwnd, GWL_STYLE, to]);
            }
            self.logging = false;
            self.state(&format!("{} {low:04x}", if message { "TB_SETSTYLE" } else { "SetWindowLong" }), hwnd);
        }
        crate::win32::x64::write_struct(self, &TBBUTTON, BUTTON, &[I_IMAGENONE as u32, 10, u32::from(TBSTATE_ENABLED), 0, 0, 0, 0]);
        // TB_ADDBUTTONSA of one.
        assert_eq!(self.api("SendMessageA", &[hwnd, 0x414, 1, BUTTON]), 1);
        self.state("a button added", hwnd);
        // TB_AUTOSIZE.
        self.send(hwnd, 0x421, 0);
        self.state("TB_AUTOSIZE", hwnd);
        self.api("DestroyWindow", &[hwnd]);
    }

    fn erase(&mut self, style: u32, cleared: bool) {
        let hwnd = self.make(WS_VISIBLE | style);
        if cleared {
            let to = self.style(hwnd) & !TBSTYLE_TRANSPARENT;
            self.send(hwnd, TB_SETSTYLE, to);
        }
        self.api("UpdateWindow", &[self.parent]);
        self.api("UpdateWindow", &[hwnd]);
        (self.erases, self.prints) = (0, 0);
        // RDW_INVALIDATE | RDW_ERASE | RDW_UPDATENOW.
        self.api("RedrawWindow", &[hwnd, 0, 0, 0x105]);
        let yes = |n: u32| if n != 0 { "yes" } else { "no" };
        let line = format!(
            "  {style:04x}{}: style {:08x} parent WM_ERASEBKGND {} WM_PRINTCLIENT {}",
            if cleared { " cleared" } else { "" },
            self.style(hwnd),
            yes(self.erases),
            yes(self.prints)
        );
        self.out.push(line);
        self.api("DestroyWindow", &[hwnd]);
    }

    fn shows(&mut self) {
        let hwnd = self.make(TBSTYLE_FLAT | CCS_TOP);
        self.state("made", hwnd);
        self.api("ShowWindow", &[hwnd, 5]);
        self.state("SW_SHOW", hwnd);
        self.send(hwnd, TB_SETSTYLE, 0x0801);
        self.state("TB_SETSTYLE 00000801", hwnd);
        self.api("ShowWindow", &[hwnd, 0]);
        self.state("SW_HIDE", hwnd);
        self.api("ShowWindow", &[hwnd, 5]);
        self.state("SW_SHOW", hwnd);
        let style = self.style(hwnd);
        self.api("SetWindowLongA", &[hwnd, GWL_STYLE, style]);
        self.state("SetWindowLong of its own style", hwnd);
        self.api("DestroyWindow", &[hwnd]);
    }
}

/// The styles of the kept "create" lines, in their order.
fn created() -> Vec<u32> {
    WINDOWS.lines().filter_map(|l| l.strip_prefix("  create ")).map(|s| u32::from_str_radix(s, 16).unwrap() & !user::WS_CHILD).collect()
}

/// The probe's lines as OTW prints them, from "create" on.
fn run(ptr_size: u32, v6: bool, styles: &[u32]) -> Vec<String> {
    let ctx = ApiContext::default();
    {
        let mut shared = ctx.shared.borrow_mut();
        shared.x64 = ptr_size == 8;
        shared.gui.screen = (1024, 768);
        shared.uxtheme.themed = v6;
    }
    let mut p = Probe { ctx: &ctx, memory: Sparse::new(ptr_size), parent: 0, logging: false, erases: 0, prints: 0, out: Vec::new() };
    p.class(PARENT, PARENT_NAME, b"tb2342parent\0");
    p.class(OVER, NAME, b"tb2342\0");
    p.parent = p.api("CreateWindowExA", &[0, PARENT_NAME, 0, 0x00CF_0000, 40, 40, 400, 300, 0, 0, 0, 0]);
    assert_ne!(p.parent, 0);
    p.api("ShowWindow", &[p.parent, 5]);
    p.out.push("create".into());
    for &style in styles {
        p.create(style);
    }
    p.out.push("set".into());
    for message in [false, true] {
        p.sets(CCS_TOP, message);
        p.sets(TBSTYLE_FLAT | CCS_TOP, message);
    }
    p.out.push("erase".into());
    p.erase(CCS_TOP, false);
    p.erase(TBSTYLE_FLAT | CCS_TOP, false);
    p.erase(TBSTYLE_FLAT | CCS_TOP, true);
    p.erase(TBSTYLE_TRANSPARENT | CCS_TOP, false);
    p.out.push("show".into());
    p.shows();
    p.out
}

#[test]
fn a_flat_toolbar_is_transparent_in_its_own_style_as_on_windows() {
    let styles = created();
    assert_eq!(styles.len(), 27);
    assert!(styles.contains(&(TBSTYLE_FLAT | WS_VISIBLE | CCS_TOP | WS_BORDER)));
    for v6 in [false, true] {
        let compared = |l: &&str| !(l.starts_with("  WM_SETREDRAW") || v6 && l.contains(" parent WM_ERASEBKGND "));
        let windows: Vec<&str> = WINDOWS.lines().skip_while(|l| *l != "create").take_while(|l| *l != "done").filter(compared).collect();
        assert!(windows.len() > 250, "{}", windows.len());
        for ptr_size in [4, 8] {
            let otw = run(ptr_size, v6, &styles);
            let otw: Vec<&str> = otw.iter().map(String::as_str).filter(compared).collect();
            for (n, (windows, otw)) in windows.iter().zip(&otw).enumerate() {
                assert_eq!(otw, windows, "line {n}, version 6 {v6}, {ptr_size}-byte pointers");
            }
            assert_eq!(otw.len(), windows.len());
        }
    }
}
