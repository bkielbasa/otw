//! A child that takes a header of its own out of its client area (#2804),
//! against Windows' answers to `heidi2804.c`'s `tree` part
//! (testdata/heidi2804-tree-windows.txt): each step of the probe done here
//! by a 32-bit and a 64-bit program, every line compared.

use super::*;
use crate::win32::nt6::testing::Sparse;
use crate::win32::GuestClass;

const KEPT: &str = include_str!("../testdata/heidi2804-tree-windows.txt");
const OVER: u32 = 0x110;
const OVER_PROC: u32 = 0x40_9000;
const PROC: u32 = 0x40_9100;
/// SWP_NOZORDER | SWP_NOACTIVATE, and the probe's frame change.
const QUIET: u32 = 0x14;
const FRAME: u32 = 0x637;

struct Probe<'a> {
    ctx: &'a ApiContext,
    memory: Sparse,
    lines: Vec<String>,
    take: (i32, i32, i32, i32),
    /// It answers WM_NCCALCSIZE without DefWindowProc.
    frameless: bool,
}

fn shown(rect: Rect) -> String {
    format!("{},{}-{},{}", rect.left, rect.top, rect.right, rect.bottom)
}

impl Probe<'_> {
    fn sized_up(&mut self, hwnd: u32, wparam: u32, lparam: u32) -> u32 {
        let ctx = self.ctx;
        let rect = |p: &mut Self, at: u32| crate::win32::gdi::read_rect(&mut p.memory, lparam + at).unwrap();
        let asked = rect(self, 0);
        let answer = if self.frameless { 0 } else { def_window_proc(ctx, self, hwnd, WM_NCCALCSIZE, wparam, lparam) };
        let frame = rect(self, 0);
        let mut line = format!("    WM_NCCALCSIZE w {wparam} of {} frame {}", shown(asked), shown(frame));
        if wparam != 0 {
            let pos = self.memory.read_u32(lparam + 48).unwrap();
            let flags = View::new(&self.memory, &WINDOWPOS, pos).get32(&mut self.memory, 6);
            line += &format!(" was {} client {} flags {flags:x}", shown(rect(self, 16)), shown(rect(self, 32)));
        }
        self.lines.push(format!("{line} answered {answer}"));
        crate::win32::gdi::write_rect(&mut self.memory, lparam, Rect::new(frame.left + self.take.0, frame.top + self.take.1, frame.right - self.take.2, frame.bottom - self.take.3));
        answer
    }

    /// The probe's `tree_look`.
    fn look(&mut self, hwnd: u32) {
        let w = self.ctx.shared.borrow().gui.window(hwnd).cloned().unwrap();
        let (l, t, _, _) = nc_insets(&w);
        let (cw, ch) = client_size(&w);
        self.lines.push(format!("  window {}x{} client {cw}x{ch} at {l},{t}", w.width, w.height));
        let (vertical, horizontal, _) = rtl::scroll_bar_rects(&w, scroll_style(&w));
        for (name, bar) in [("vertical", vertical), ("horizontal", horizontal)] {
            self.lines.push(format!("  {name} bar 1 state {}", bar.map_or("8000".into(), |bar| format!("0 {}", shown(bar)))));
        }
        let runs = |hits: Vec<i32>| {
            let mut line = String::new();
            for (at, hit) in hits.iter().enumerate() {
                if at == 0 || hits[at - 1] != *hit {
                    line += &format!(" {hit} from {at}");
                }
            }
            line
        };
        self.lines.push(format!("  down x 60:{}", runs((0..w.height).map(|y| nc_hit_test(&w, 60, y)).collect())));
        for y in [10, 100] {
            self.lines.push(format!("  across y {y}:{}", runs((0..w.width).map(|x| nc_hit_test(&w, x, y)).collect())));
        }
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
        if func == PROC {
            let point = (lparam as i16, (lparam >> 16) as i16);
            match msg {
                WM_NCCALCSIZE => return Some(self.sized_up(hwnd, wparam, lparam)),
                WM_NCCREATE => self.lines.push("    WM_NCCREATE".into()),
                WM_CREATE => {
                    let (w, h) = ctx.shared.borrow().gui.window(hwnd).map(client_size).unwrap();
                    self.lines.push(format!("    WM_CREATE client {w}x{h}"));
                    return Some(0);
                }
                WM_SIZE => self.lines.push(format!("    WM_SIZE {wparam} {}x{}", point.0, point.1)),
                WM_MOVE => self.lines.push(format!("    WM_MOVE {},{}", point.0, point.1)),
                WM_WINDOWPOSCHANGED => {
                    let flags = View::new(&self.memory, &WINDOWPOS, lparam).get32(&mut self.memory, 6);
                    self.lines.push(format!("    WM_WINDOWPOSCHANGED {flags:x}"));
                }
                _ => {}
            }
        }
        Some(def_window_proc(ctx, self, hwnd, msg, wparam, lparam))
    }
}

fn context(ptr: u32) -> ApiContext {
    let ctx = ApiContext::default();
    {
        let mut shared = ctx.shared.borrow_mut();
        shared.x64 = ptr == 8;
        shared.gui.screen = (1024, 768);
        shared.gui.classes.push(GuestClass { name: "tree probe".into(), id: 900, wndproc: PROC, atom: 0xC900, ..Default::default() });
        shared.gui.windows.push(GuestWindow { hwnd: OVER, class: "tree parent".into(), style: WS_POPUP, wndproc: OVER_PROC, visible: true, x: 50, y: 50, width: 600, height: 400, ..Default::default() });
    }
    ctx
}

/// The probe's `tree_case`, as far as the kept lines go.
fn replay(title: &str, style: u32, ex_style: u32, frameless: bool, take: (i32, i32, i32, i32)) {
    let kept: Vec<&str> = KEPT.lines().skip_while(|line| *line != title).skip(1).take_while(|line| line.starts_with("  ")).collect();
    assert!(!kept.is_empty(), "{title}");
    for ptr in [4, 8] {
        let ctx = context(ptr);
        let mut p = Probe { ctx: &ctx, memory: Sparse::new(ptr), lines: vec!["  made".into()], take, frameless };
        let params = CreateParams { class: "tree probe".into(), style: WS_CHILD | WS_VISIBLE | style, ex_style, x: 8, y: 36, width: 300, height: 200, parent: OVER, menu: 7, ..Default::default() };
        let hwnd = create_window(&ctx, &mut p, params);
        p.look(hwnd);
        if p.lines.len() < kept.len() {
            p.lines.push("  sized 260x180".into());
            set_window_pos(&ctx, &mut p, hwnd, 0, 0, 0, 260, 180, 0x2 | QUIET);
            p.lines.push("  moved 20,40".into());
            set_window_pos(&ctx, &mut p, hwnd, 0, 20, 40, 0, 0, 0x1 | QUIET);
            for (step, taken) in [("nothing", (0, 0, 0, 0)), ("it again", take)] {
                p.take = taken;
                p.lines.push(format!("  taking {step}, SWP_FRAMECHANGED"));
                set_window_pos(&ctx, &mut p, hwnd, 0, 0, 0, 0, 0, FRAME);
                p.look(hwnd);
            }
        }
        assert_eq!(p.lines, kept, "{title}, {ptr}");
    }
}

/// The virtual tree view's header, over its rows and its vertical bar.
#[test]
fn a_header_a_child_takes_is_not_of_its_client_area() {
    replay("a header 20 high under WS_BORDER", WS_BORDER, 0, false, (0, 20, 0, 0));
    replay("a header 20 high under WS_EX_CLIENTEDGE with both scroll bars", WS_HSCROLL | WS_VSCROLL, WS_EX_CLIENTEDGE, false, (0, 20, 0, 0));
}

#[test]
fn a_child_takes_any_side_of_its_client_area() {
    replay("all four sides with both scroll bars", WS_HSCROLL | WS_VSCROLL, 0, false, (5, 20, 7, 9));
}

#[test]
fn a_child_takes_its_border_into_its_client_area() {
    replay("WS_BORDER taken into the client area", WS_BORDER, 0, true, (0, 0, 0, 0));
}

/// #2951 (`riched2951.c`, run 53254828633): when WM_NCCALCSIZE insets a
/// window past zero (as wxWidgets's `InflateRect(rect, -2, -2)` does on a
/// `10 x 0` window), GetClientRect and WM_SIZE keep the signed extent
/// (`6 x -4`, `-2 x 6`, `-4 x -4`), while `client_size` and GDI clipping
/// stay non-negative / empty, and DefWindowProc's own frame still clamps
/// at zero.
#[test]
fn a_custom_frame_wider_than_its_window_keeps_its_signed_client_rect() {
    let cases = [
        ((10, 10), (6, 6), "    WM_SIZE 0 6x6"),
        ((10, 4), (6, 0), "    WM_SIZE 0 6x0"),
        ((10, 3), (6, -1), "    WM_SIZE 0 6x-1"),
        ((10, 0), (6, -4), "    WM_SIZE 0 6x-4"),
        ((2, 10), (-2, 6), "    WM_SIZE 0 -2x6"),
        ((2, 2), (-2, -2), "    WM_SIZE 0 -2x-2"),
        ((0, 0), (-4, -4), "    WM_SIZE 0 -4x-4"),
    ];
    let get_client_rect = |ctx: &ApiContext, p: &mut Probe, hwnd: u32| {
        let out = 0x6_0000;
        let import = crate::kernel::pe::ImportName::ByName("GetClientRect".into());
        let outcome = if p.memory.ptr_size() == 8 {
            crate::kernel::syscall::SystemCalls::call(
                ctx,
                p,
                "USER32.dll",
                &import,
                &crate::kernel::syscall::Args::new(vec![u64::from(hwnd), u64::from(out)], true),
                0,
            )
        } else {
            crate::win32::dispatch_with_memory(ctx, p, "USER32.dll", &import, &[hwnd, out], 0)
        };
        assert_eq!(outcome.unwrap().value, 1);
        let r = crate::win32::gdi::read_rect(&mut p.memory, out).unwrap();
        (r.left, r.top, r.right, r.bottom)
    };
    for ptr in [4, 8] {
        let ctx = context(ptr);
        let mut p = Probe { ctx: &ctx, memory: Sparse::new(ptr), lines: Vec::new(), take: (2, 2, 2, 2), frameless: false };
        for &((w, h), (cw, ch), want_size) in &cases {
            p.lines.clear();
            let hwnd = create_window(
                &ctx,
                &mut p,
                CreateParams { class: "tree probe".into(), style: WS_CHILD | WS_VISIBLE, x: 5, y: 5, width: w, height: h, parent: OVER, ..Default::default() },
            );
            assert_eq!(get_client_rect(&ctx, &mut p, hwnd), (0, 0, cw, ch), "child {w}x{h} ptr={ptr}");
            assert!(p.lines.iter().any(|l| l == want_size), "child {w}x{h} ptr={ptr}: {:?}", p.lines);
            let win = ctx.shared.borrow().gui.window(hwnd).cloned().unwrap();
            assert_eq!(client_size(&win), (cw.max(0), ch.max(0)), "internal client_size stays >= 0");
            if cw <= 0 || ch <= 0 {
                let (_, _, _, clip) = dc_geometry(&ctx.shared.borrow().gui, hwnd, true).unwrap();
                assert!(clip.is_empty(), "DC clip is empty for {w}x{h}");
            }
            destroy_window(&ctx, &mut p, hwnd);
        }
        // WS_BORDER at 0x0: DefWindowProc clamps to (1,1)-(1,1), then
        // take=(2,2,2,2) leaves (3,3)-(-1,-1) -> (-4, -4), whereas take=0
        // leaves (0, 0).
        p.take = (0, 0, 0, 0);
        let plain_border = create_window(
            &ctx,
            &mut p,
            CreateParams { class: "tree probe".into(), style: WS_CHILD | WS_VISIBLE | WS_BORDER, width: 0, height: 0, parent: OVER, ..Default::default() },
        );
        assert_eq!(get_client_rect(&ctx, &mut p, plain_border), (0, 0, 0, 0));
        p.take = (2, 2, 2, 2);
        let inset_border = create_window(
            &ctx,
            &mut p,
            CreateParams { class: "tree probe".into(), style: WS_CHILD | WS_VISIBLE | WS_BORDER, width: 0, height: 0, parent: OVER, ..Default::default() },
        );
        assert_eq!(get_client_rect(&ctx, &mut p, inset_border), (0, 0, -4, -4));
    }
    // 64-bit top-level WS_POPUP (`calc_nc_size`) keeps the signed extent too.
    let ctx = context(8);
    let mut p = Probe { ctx: &ctx, memory: Sparse::new(8), lines: Vec::new(), take: (2, 2, 2, 2), frameless: false };
    let popup = create_window(
        &ctx,
        &mut p,
        CreateParams { class: "tree probe".into(), style: WS_POPUP | WS_VISIBLE, x: 60, y: 60, width: 10, height: 0, ..Default::default() },
    );
    assert_eq!(get_client_rect(&ctx, &mut p, popup), (0, 0, 6, -4));
    assert!(p.lines.iter().any(|l| l == "    WM_SIZE 0 6x-4"), "{:?}", p.lines);
}
