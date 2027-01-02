//! Client area, WM_NCCALCSIZE, WM_SIZE and GetWindowInfo of `RICHEDIT50W`
//! (and the other edit and rich edit classes) when sized down to `10 x 0`
//! (#2951), replayed from Windows Server 2025 and 2022
//! (`scripts/windows-oracle/riched2951.c`, run 53254828633; x86 and x64
//! printed the same):
//!
//! - Un-subclassed (`zeropaint2899.c`'s `"rich edit"` cases): `110 x 38` at
//!   `127 x 38`, and `10 x 0` at `10 x 0`.
//! - Subclassed as wxWidgets 3.4's `wxBORDER_THEME` subclasses wxMaxima's
//!   `AiChatSidebar` `m_historyCtrl` (`CallWindowProc` then
//!   `InflateRect(rect, -2, -2)` in `WM_NCCALCSIZE`): `GetClientRect` keeps
//!   the signed rectangle `WM_NCCALCSIZE` left (`0, 0, 6, -4` at `10 x 0`,
//!   `0, 0, -2, 6` at `2 x 10`, `0, 0, -4, -4` at `0 x 0`), `WM_SIZE` gets
//!   the signed `MAKELONG`, and a negative width in `WM_SIZE` does not wrap
//!   into a positive `format_width`.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::kernel::pe::ImportName;
use crate::kernel::syscall::{Args, SystemCalls};
use crate::win32::nt6::testing::Sparse;
use crate::win32::user::{
    call_wndproc, def_window_proc, ensure_builtin_classes, set_window_pos,
    WM_NCCALCSIZE, WM_SIZE, WS_CLIPCHILDREN, WS_VSCROLL,
};
use crate::win32::GuestClass;

const WINDOWS: &str = include_str!("../testdata/riched2951-windows.txt");
const TOP: u32 = 0x1_0100;
const PANEL: u32 = 0x1_0200;
const TOP_PROC: u32 = 0x40_9000;
const PLAIN_PROC: u32 = 0x40_9100;
const SUB_PROC: u32 = 0x40_9200;
const INSET_PROC: u32 = 0x40_9300;
const OUT_RECT: u32 = 0x5_0000;
const OUT_PT: u32 = 0x5_0100;
const OUT_WI: u32 = 0x5_0200;

const BUILTINS: [(u32, &str); 2] = [
    (0x7F00_0300, "OTW_EditProc"),
    (0x7F00_0400, "OTW_RichEditProc"),
];

struct Probe<'a> {
    ctx: &'a ApiContext,
    memory: Sparse,
    orig_proc: u32,
    inset: i32,
    last_size: Option<u32>,
}

impl Probe<'_> {
    fn api(&mut self, dll: &str, name: &str, args: &[u32]) -> u32 {
        let (ctx, import) = (self.ctx, ImportName::ByName(name.into()));
        let outcome = if self.memory.ptr_size() == 8 {
            SystemCalls::call(
                ctx,
                self,
                dll,
                &import,
                &Args::new(args.iter().map(|&a| u64::from(a)).collect(), true),
                0,
            )
        } else {
            crate::win32::dispatch_with_memory(ctx, self, dll, &import, args, 0)
        };
        outcome.unwrap_or_else(|| panic!("{dll}!{name}")).value
    }

    fn read_i32(&mut self, at: u32) -> i32 {
        let b = self.memory.read_bytes(at, 4).unwrap();
        i32::from_le_bytes([b[0], b[1], b[2], b[3]])
    }

    fn client_rect(&mut self, hwnd: u32) -> [i32; 4] {
        assert_eq!(self.api("USER32.dll", "GetClientRect", &[hwnd, OUT_RECT]), 1);
        [0, 4, 8, 12].map(|o| self.read_i32(OUT_RECT + o))
    }

    fn client_origin(&mut self, hwnd: u32) -> (i32, i32) {
        assert_eq!(self.api("USER32.dll", "GetWindowRect", &[hwnd, OUT_RECT]), 1);
        let (wx, wy) = (self.read_i32(OUT_RECT), self.read_i32(OUT_RECT + 4));
        self.memory.write_bytes(OUT_PT, &[0; 8]).unwrap();
        assert_eq!(self.api("USER32.dll", "ClientToScreen", &[hwnd, OUT_PT]), 1);
        (self.read_i32(OUT_PT) - wx, self.read_i32(OUT_PT + 4) - wy)
    }

    fn window_info_client(&mut self, hwnd: u32) -> [i32; 4] {
        assert_eq!(self.api("USER32.dll", "GetWindowRect", &[hwnd, OUT_RECT]), 1);
        let (wx, wy) = (self.read_i32(OUT_RECT), self.read_i32(OUT_RECT + 4));
        self.memory.write_bytes(OUT_WI, &[0; 60]).unwrap();
        self.memory.write_u32(OUT_WI, 60).unwrap();
        assert_eq!(self.api("USER32.dll", "GetWindowInfo", &[hwnd, OUT_WI]), 1);
        [
            self.read_i32(OUT_WI + 20) - wx,
            self.read_i32(OUT_WI + 24) - wy,
            self.read_i32(OUT_WI + 28) - wx,
            self.read_i32(OUT_WI + 32) - wy,
        ]
    }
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
        let ctx = self.ctx;
        let (hwnd, msg, wparam, lparam) = (args[0], args[1], args[2], args[3]);
        let orig_proc = self.orig_proc;
        if func == SUB_PROC || func == INSET_PROC {
            if msg == WM_NCCALCSIZE {
                let res = if func == SUB_PROC {
                    call_wndproc(ctx, self, orig_proc, hwnd, msg, wparam, lparam)
                } else {
                    def_window_proc(ctx, self, hwnd, msg, wparam, lparam)
                };
                if self.inset != 0 {
                    let r = gdi::read_rect(&mut self.memory, lparam).unwrap();
                    let d = self.inset;
                    gdi::write_rect(
                        &mut self.memory,
                        lparam,
                        Rect::new(r.left + d, r.top + d, r.right - d, r.bottom - d),
                    );
                }
                return Some(res);
            }
            if msg == WM_SIZE {
                self.last_size = Some(lparam);
            }
            if func == SUB_PROC {
                return Some(call_wndproc(ctx, self, orig_proc, hwnd, msg, wparam, lparam));
            }
        }
        Some(def_window_proc(ctx, self, hwnd, msg, wparam, lparam))
    }
}

fn setup(ptr_size: u32, panel_size: i32) -> ApiContext {
    let ctx = ApiContext {
        procs: std::rc::Rc::new(BUILTINS.iter().map(|&(va, n)| (va, n.to_string())).collect()),
        builtin: std::rc::Rc::new(BUILTINS.iter().map(|&(va, n)| (n.to_string(), va)).collect()),
        ..ApiContext::default()
    };
    ensure_builtin_classes(&ctx);
    {
        let mut shared = ctx.shared.borrow_mut();
        shared.x64 = ptr_size == 8;
        shared.gui.screen = (1024, 768);
        shared.gui.classes.push(GuestClass {
            name: "zp".into(),
            id: 901,
            wndproc: PLAIN_PROC,
            atom: 0xC901,
            ..Default::default()
        });
        shared.gui.classes.push(GuestClass {
            name: "zpinset".into(),
            id: 902,
            wndproc: INSET_PROC,
            atom: 0xC902,
            ..Default::default()
        });
        shared.gui.windows.push(crate::win32::GuestWindow {
            hwnd: TOP,
            class: "zp".into(),
            style: WS_POPUP | WS_VISIBLE,
            wndproc: TOP_PROC,
            visible: true,
            x: 50,
            y: 50,
            width: 384,
            height: 261,
            ..Default::default()
        });
        shared.gui.windows.push(crate::win32::GuestWindow {
            hwnd: PANEL,
            parent: TOP,
            class: "zp".into(),
            style: WS_CHILD | WS_VISIBLE | WS_CLIPCHILDREN,
            wndproc: PLAIN_PROC,
            visible: true,
            x: 10,
            y: 10,
            width: panel_size,
            height: panel_size,
            ..Default::default()
        });
    }
    ctx
}

fn parse_csv(part: &str) -> Vec<i32> {
    part.split([',', '-'])
        .filter(|s| !s.is_empty())
        .map(|s| s.parse().unwrap())
        .collect()
}

fn parse_geom_line(line: &str) -> (&str, [i32; 4], (i32, i32), [i32; 4]) {
    let (head, rest) = line.trim().split_once(": win ").unwrap();
    let cr_s = rest.split("cr(1)=").nth(1).unwrap().split(' ').next().unwrap();
    let org_s = rest.split("org(1)=").nth(1).unwrap().split(' ').next().unwrap();
    let wi_s = rest.split("wi(1)=").nth(1).unwrap().split(' ').next().unwrap();
    let cr: Vec<i32> = cr_s.split(',').map(|s| s.parse().unwrap()).collect();
    let org = parse_csv(org_s);
    // wi_s is `l,t-r,b` where r or b may be negative (`2,2--2,-2`).
    let (lt, rb) = wi_s.split_once('-').unwrap();
    let lt: Vec<i32> = lt.split(',').map(|s| s.parse().unwrap()).collect();
    let rb: Vec<i32> = rb.split(',').map(|s| s.parse().unwrap()).collect();
    (head, [cr[0], cr[1], cr[2], cr[3]], (org[0], org[1]), [lt[0], lt[1], rb[0], rb[1]])
}

#[test]
fn plain_rich_edit_at_ten_by_zero_has_client_area_ten_by_zero_as_on_windows() {
    let style_for = |kind: &str| match kind {
        "vscroll+disablenoscroll" => 0x0020_2004,
        "wxmaxima" => 0x0221_3844,
        other => panic!("unexpected style {other}"),
    };
    let mut compared = 0;
    for ptr in [4, 8] {
        let ctx = setup(ptr, 20);
        let mut p = Probe { ctx: &ctx, memory: Sparse::new(ptr), orig_proc: 0, inset: 0, last_size: None };
        let mut lines = WINDOWS.lines().skip_while(|l| *l != "== plain classes").skip(1);
        let mut current: Option<u32> = None;
        for line in &mut lines {
            if line.starts_with("== ") {
                break;
            }
            if let Some(rest) = line.strip_prefix("class ") {
                if let Some(old) = current.take() {
                    user::destroy_window(&ctx, &mut p, old);
                }
                let (cls, rest) = rest.split_once(" [").unwrap();
                let (kind, _) = rest.split_once("]:").unwrap();
                let wide = cls.ends_with('W');
                let hwnd = user::create_window(
                    &ctx,
                    &mut p,
                    CreateParams {
                        class: cls.into(),
                        style: WS_CHILD | WS_VISIBLE | style_for(kind),
                        width: 127,
                        height: 38,
                        parent: PANEL,
                        wide,
                        ..Default::default()
                    },
                );
                assert_ne!(hwnd, 0, "{cls} {kind}");
                current = Some(hwnd);
                continue;
            }
            let hwnd = current.unwrap();
            let (tag, want_cr, want_org, want_wi) = parse_geom_line(line);
            let dims: Vec<i32> = tag.split('x').map(|s| s.parse().unwrap()).collect();
            set_window_pos(&ctx, &mut p, hwnd, 0, 5, 25, dims[0], dims[1], 0x14);
            assert_eq!(p.client_rect(hwnd), want_cr, "{ptr} {line}");
            assert_eq!(p.client_origin(hwnd), want_org, "{ptr} {line}");
            assert_eq!(p.window_info_client(hwnd), want_wi, "{ptr} {line}");
            compared += 1;
        }
    }
    assert_eq!(compared, 2 * 12 * 11);
}

#[test]
fn wxwidgets_theme_border_subclass_on_rich_edit_keeps_signed_client_rect_as_on_windows() {
    let mut compared = 0;
    for ptr in [4, 8] {
        let mut lines = WINDOWS
            .lines()
            .skip_while(|l| *l != "== subclassed InflateRect(-2,-2) in WM_NCCALCSIZE")
            .skip(1)
            .peekable();
        while let Some(header) = lines.peek().copied() {
            if header.starts_with("== ") {
                break;
            }
            lines.next();
            let rest = header.strip_prefix("panel ").unwrap();
            let (pdim, rest) = rest.split_once(" class ").unwrap();
            let pw: i32 = pdim.split_once('x').unwrap().0.parse().unwrap();
            let cls = rest.trim_end_matches(':');
            let ctx = setup(ptr, pw);
            let mut p = Probe { ctx: &ctx, memory: Sparse::new(ptr), orig_proc: 0, inset: 2, last_size: None };
            let mut style = WS_CHILD | WS_VISIBLE | WS_CLIPCHILDREN;
            if cls == "RICHEDIT50W" {
                style |= 0x0021_3844 | WS_VSCROLL;
            }
            let hwnd = user::create_window(
                &ctx,
                &mut p,
                CreateParams {
                    class: cls.into(),
                    style,
                    width: 1,
                    height: 1,
                    parent: PANEL,
                    wide: true,
                    ..Default::default()
                },
            );
            p.orig_proc = ctx.shared.borrow().gui.window(hwnd).unwrap().wndproc;
            ctx.shared.borrow_mut().gui.window_mut(hwnd).unwrap().wndproc = SUB_PROC;

            while let Some(line) = lines.peek().copied() {
                if !line.starts_with("  at ") {
                    break;
                }
                lines.next();
                let trace_line = lines.next().unwrap();
                let inv_line = lines.next().unwrap();
                let (tag, want_cr, want_org, want_wi) = parse_geom_line(line);
                let parts: Vec<&str> = tag.strip_prefix("at ").unwrap().split(' ').collect();
                let xy: Vec<i32> = parts[0].split(',').map(|s| s.parse().unwrap()).collect();
                let wh: Vec<i32> = parts[1].split('x').map(|s| s.parse().unwrap()).collect();

                p.last_size = None;
                set_window_pos(&ctx, &mut p, hwnd, 0, xy[0], xy[1], wh[0], wh[1], 0x14);

                assert_eq!(p.client_rect(hwnd), want_cr, "{ptr} {pw} {cls}: {line}");
                assert_eq!(p.client_origin(hwnd), want_org, "{ptr} {pw} {cls}: {line}");
                assert_eq!(p.window_info_client(hwnd), want_wi, "{ptr} {pw} {cls}: {line}");

                let raw_hex = trace_line.split("raw=").nth(1).unwrap().split(')').next().unwrap();
                let want_raw = u32::from_str_radix(raw_hex, 16).unwrap();
                assert_eq!(p.last_size, Some(want_raw), "WM_SIZE raw lParam for {ptr} {pw} {cls}: {trace_line}");

                // Internal non-negative client_size stays clamped >= 0, and
                // negative WM_SIZE width must not wrap into format_width 65534.
                let w = ctx.shared.borrow().gui.window(hwnd).cloned().unwrap();
                assert!(user::client_size(&w).0 >= 0 && user::client_size(&w).1 >= 0);
                if let Some(fw) = w.control.format_width {
                    assert!(fw < 1000, "format_width wrapped to {fw} on {line}");
                }

                // Clear prior update region, then InvalidateRect as the probe did.
                ctx.shared.borrow_mut().gui.window_mut(hwnd).unwrap().update = crate::win32::gfx::Region::empty();
                p.api("USER32.dll", "InvalidateRect", &[hwnd, 0, 1]);
                if wh[0] == 0 || wh[1] == 0 {
                    assert!(inv_line.contains("ur(0)=0,0-0,0 paint=0"), "{inv_line}");
                    assert_eq!(p.api("USER32.dll", "GetUpdateRect", &[hwnd, OUT_RECT, 0]), 0, "{ptr} {pw} {cls}: {line}");
                }
                compared += 1;
            }
        }
    }
    assert_eq!(compared, 2 * 4 * 27);
}
