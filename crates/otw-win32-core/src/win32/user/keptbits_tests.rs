//! SetWindowPos of a child window replayed against Windows Server 2022 and
//! 2025 (wp2151.c, run 51777530772, #2151): the update regions of the
//! child, its parent, a sibling and a grandchild right after the call, and
//! the child's pixels before anything paints.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::win32::nt6::testing::Sparse;
use crate::win32::{GuestClass, GuestWindow};

const ORACLE: &str = include_str!("testdata/wp2151-windows.txt");

const MAIN: u32 = 0x2_0100;
const C: u32 = 0x2_0110;
const S: u32 = 0x2_0120;
const G: u32 = 0x2_0130;

const MAIN_RGB: u32 = 0x10_2030;
const S_RGB: u32 = 0x00_C000;
const G_RGB: u32 = 0xC0_00C0;

const SWP_NOSIZE: u32 = 0x1;
const SWP_NOMOVE: u32 = 0x2;
const SWP_NOZORDER: u32 = 0x4;
const SWP_NOREDRAW: u32 = 0x8;
const SWP_NOACTIVATE: u32 = 0x10;
const SWP_FRAMECHANGED: u32 = 0x20;
const NOZ: u32 = SWP_NOZORDER | SWP_NOACTIVATE;
const NOCOPY: u32 = super::super::keptbits::SWP_NOCOPYBITS;

#[derive(Clone, Copy, PartialEq)]
enum Sib {
    None,
    Under,
    Over,
}

/// wp2151.c's `cases` table.
struct Case {
    name: &'static str,
    class: &'static str,
    c_style: u32,
    clip: bool,
    sibling: Sib,
    s_style: u32,
    grand: bool,
    pending_c: Option<Rect>,
    pending_main: Option<Rect>,
    pos: (i32, i32, i32, i32),
    flags: u32,
}

fn case(name: &'static str, class: &'static str, pos: (i32, i32, i32, i32), flags: u32) -> Case {
    Case { name, class, c_style: WS_VISIBLE, clip: false, sibling: Sib::None, s_style: 0, grand: false, pending_c: None, pending_main: None, pos, flags }
}

fn cases() -> Vec<Case> {
    let r = |l, t, rr, b| Some(Rect::new(l, t, rr, b));
    let mv = |x, y| (x, y, 0, 0);
    let sz = |w, h| (0, 0, w, h);
    let mut out = vec![
        case("move", "wp0", mv(60, 50), NOZ | SWP_NOSIZE),
        case("move apart", "wp0", mv(300, 250), NOZ | SWP_NOSIZE),
        case("grow", "wp0", sz(240, 150), NOZ | SWP_NOMOVE),
        case("shrink", "wp0", sz(150, 60), NOZ | SWP_NOMOVE),
        case("wider shorter", "wp0", sz(240, 60), NOZ | SWP_NOMOVE),
        case("move grow", "wp0", (60, 50, 240, 150), NOZ),
        case("move shrink", "wp0", (60, 50, 150, 60), NOZ),
        case("move apart grow", "wp0", (300, 250, 240, 140), NOZ),
        case("same place", "wp0", (20, 20, 200, 100), NOZ),
        case("same place HWND_TOP", "wp0", (20, 20, 200, 100), SWP_NOACTIVATE),
        case("H wider", "wph", sz(240, 100), NOZ | SWP_NOMOVE),
        case("H narrower", "wph", sz(150, 100), NOZ | SWP_NOMOVE),
        case("H taller", "wph", sz(200, 150), NOZ | SWP_NOMOVE),
        case("H shorter", "wph", sz(200, 60), NOZ | SWP_NOMOVE),
        case("H move", "wph", mv(60, 50), NOZ | SWP_NOSIZE),
        case("H move taller", "wph", (60, 50, 200, 150), NOZ),
        case("V wider", "wpv", sz(240, 100), NOZ | SWP_NOMOVE),
        case("V narrower", "wpv", sz(150, 100), NOZ | SWP_NOMOVE),
        case("V taller", "wpv", sz(200, 150), NOZ | SWP_NOMOVE),
        case("V shorter", "wpv", sz(200, 60), NOZ | SWP_NOMOVE),
        case("HV move", "wphv", mv(60, 50), NOZ | SWP_NOSIZE),
        case("HV shrink", "wphv", sz(150, 60), NOZ | SWP_NOMOVE),
        case("nocopybits move", "wp0", mv(60, 50), NOZ | SWP_NOSIZE | NOCOPY),
        case("nocopybits grow", "wp0", sz(240, 150), NOZ | SWP_NOMOVE | NOCOPY),
        case("nocopybits shrink", "wp0", sz(150, 60), NOZ | SWP_NOMOVE | NOCOPY),
        case("noredraw move", "wp0", mv(60, 50), NOZ | SWP_NOSIZE | SWP_NOREDRAW),
        case("noredraw move grow", "wp0", (60, 50, 240, 150), NOZ | SWP_NOREDRAW),
        case("framechanged grow", "wp0", sz(240, 150), NOZ | SWP_NOMOVE | SWP_FRAMECHANGED),
        Case { c_style: WS_VISIBLE | WS_BORDER, ..case("border grow", "wp0", sz(240, 150), NOZ | SWP_NOMOVE) },
        Case { c_style: WS_VISIBLE | WS_BORDER, ..case("border shrink", "wp0", sz(150, 60), NOZ | SWP_NOMOVE) },
        Case { c_style: WS_VISIBLE | WS_BORDER, ..case("border move", "wp0", mv(60, 50), NOZ | SWP_NOSIZE) },
        Case { c_style: 0, ..case("hidden move grow", "wp0", (60, 50, 240, 150), NOZ) },
        Case { clip: true, ..case("clip move", "wp0", mv(60, 50), NOZ | SWP_NOSIZE) },
        Case { clip: true, ..case("clip grow", "wp0", sz(240, 150), NOZ | SWP_NOMOVE) },
        Case { clip: true, ..case("clip shrink", "wp0", sz(150, 60), NOZ | SWP_NOMOVE) },
        Case { clip: true, ..case("clip move grow", "wp0", (60, 50, 240, 150), NOZ) },
        Case { clip: true, ..case("clip HV move", "wphv", mv(60, 50), NOZ | SWP_NOSIZE) },
        Case { clip: true, ..case("clip HV shrink", "wphv", sz(150, 60), NOZ | SWP_NOMOVE) },
        Case { clip: true, ..case("clip nocopybits move", "wp0", mv(60, 50), NOZ | SWP_NOSIZE | NOCOPY) },
        Case { sibling: Sib::Under, ..case("over S, move apart", "wp0", mv(300, 250), NOZ | SWP_NOSIZE) },
        Case { sibling: Sib::Under, ..case("over S, move", "wp0", mv(60, 50), NOZ | SWP_NOSIZE) },
        Case { sibling: Sib::Under, c_style: WS_VISIBLE | WS_CLIPSIBLINGS, s_style: WS_CLIPSIBLINGS, ..case("over S clipsiblings, move apart", "wp0", mv(300, 250), NOZ | SWP_NOSIZE) },
        Case { sibling: Sib::Over, ..case("under S, move apart", "wp0", mv(300, 250), NOZ | SWP_NOSIZE) },
        Case { sibling: Sib::Over, c_style: WS_VISIBLE | WS_CLIPSIBLINGS, s_style: WS_CLIPSIBLINGS, ..case("under S clipsiblings, move apart", "wp0", mv(300, 250), NOZ | SWP_NOSIZE) },
        Case { sibling: Sib::Over, c_style: WS_VISIBLE | WS_CLIPSIBLINGS, s_style: WS_CLIPSIBLINGS, ..case("under S clipsiblings, grow", "wp0", sz(240, 250), NOZ | SWP_NOMOVE) },
        Case { sibling: Sib::Over, c_style: WS_VISIBLE | WS_CLIPSIBLINGS, s_style: WS_CLIPSIBLINGS, ..case("under S clipsiblings, raised", "wp0", (0, 0, 0, 0), SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE) },
        Case { sibling: Sib::Over, ..case("under S, raised", "wp0", (0, 0, 0, 0), SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE) },
        Case { pending_c: r(10, 10, 40, 30), ..case("pending C, move", "wp0", mv(60, 50), NOZ | SWP_NOSIZE) },
        Case { pending_c: r(10, 10, 40, 30), ..case("pending C, grow", "wp0", sz(240, 150), NOZ | SWP_NOMOVE) },
        Case { pending_c: r(10, 10, 40, 30), ..case("pending C, shrink", "wp0", sz(150, 60), NOZ | SWP_NOMOVE) },
        Case { pending_main: r(40, 30, 80, 60), ..case("pending main at C, move apart", "wp0", mv(300, 250), NOZ | SWP_NOSIZE) },
        Case { pending_main: r(40, 30, 80, 60), clip: true, ..case("pending main at C, clip, move apart", "wp0", mv(300, 250), NOZ | SWP_NOSIZE) },
        Case { pending_main: r(320, 270, 360, 300), ..case("pending main at target, move apart", "wp0", mv(300, 250), NOZ | SWP_NOSIZE) },
        Case { pending_main: r(500, 20, 560, 60), ..case("pending main elsewhere, move apart", "wp0", mv(300, 250), NOZ | SWP_NOSIZE) },
        Case { pending_main: r(320, 270, 360, 300), clip: true, ..case("pending main at target, clip, move apart", "wp0", mv(300, 250), NOZ | SWP_NOSIZE) },
        Case { grand: true, ..case("G, move", "wp0", mv(60, 50), NOZ | SWP_NOSIZE) },
        Case { grand: true, ..case("G, grow", "wp0", sz(240, 150), NOZ | SWP_NOMOVE) },
        Case { grand: true, ..case("G, H wider", "wph", sz(240, 100), NOZ | SWP_NOMOVE) },
        Case { grand: true, ..case("G, nocopybits move", "wp0", mv(60, 50), NOZ | SWP_NOSIZE | NOCOPY) },
        // (MoveWindow(FALSE) is SWP_NOZORDER | SWP_NOACTIVATE | SWP_NOREDRAW.)
        case("move, MoveWindow FALSE", "wp0", (60, 50, 240, 150), NOZ | SWP_NOREDRAW),
    ];
    // (SWP_NOMOVE and SWP_NOSIZE: the given x, y or size are not used.)
    for c in &mut out {
        if c.flags & SWP_NOMOVE != 0 {
            c.pos.0 = 20;
            c.pos.1 = 20;
        }
    }
    out
}

/// What OTW does not do as Windows, and why, by case: those lines are
/// not compared.
fn not_replayed(case: &str, line: &str) -> Option<&'static str> {
    // Windows erases a parent without WS_CLIPCHILDREN at once, inside
    // SetWindowPos, where it became invalid: the child's pixels there are
    // the parent's background. OTW erases at the parent's WM_PAINT
    // (#2166).
    let erased_now = [
        "H wider", "H narrower", "V taller", "V shorter", "HV shrink", "nocopybits move", "nocopybits grow", "nocopybits shrink", "G, H wider", "G, nocopybits move",
        "under S clipsiblings, raised", "swap, two SetWindowPos",
    ];
    (line.starts_with("pixels C:") && erased_now.contains(&case)).then_some("the parent erased at once")
}

fn region_of(rects: &str) -> Region {
    if rects.trim() == "none" {
        return Region::empty();
    }
    let mut region = Region::empty();
    for rect in rects.split(';').map(str::trim).filter(|r| !r.is_empty()) {
        let n: Vec<i32> = rect.split(' ').map(|v| v.parse().unwrap()).collect();
        region = region.union_rect(&Rect::new(n[0], n[1], n[2], n[3]));
    }
    region
}

fn same(a: &Region, b: &Region) -> bool {
    a.subtract(b).is_empty() && b.subtract(a).is_empty()
}

/// The main window with C (and S, G) made, painted and nothing invalid;
/// the case's pending invalidations made.
fn made(c: &Case) -> ApiContext {
    let ctx = ApiContext::default();
    {
        let mut shared = ctx.shared.borrow_mut();
        for (name, style) in [("wp0", 0), ("wph", 2), ("wpv", 1), ("wphv", 3)] {
            shared.gui.classes.push(GuestClass { name: name.into(), style, ..Default::default() });
        }
        let main_style = WS_POPUP | WS_VISIBLE | if c.clip { WS_CLIPCHILDREN } else { 0 };
        shared.gui.windows.push(GuestWindow { hwnd: MAIN, x: 20, y: 20, width: 600, height: 400, style: main_style, visible: true, nc_override: Some((0, 0, 0, 0)), ..Default::default() });
        let child = |hwnd: u32, parent: u32, class: &str, style: u32, (x, y, width, height): (i32, i32, i32, i32)| GuestWindow {
            hwnd,
            parent,
            class: class.into(),
            x,
            y,
            width,
            height,
            style: WS_CHILD | style,
            visible: style & WS_VISIBLE != 0,
            ..Default::default()
        };
        let s = child(S, MAIN, "wps", WS_VISIBLE | c.s_style, (0, 0, 300, 200));
        let cw = child(C, MAIN, c.class, c.c_style, (20, 20, 200, 100));
        match c.sibling {
            Sib::None => shared.gui.windows.push(cw),
            Sib::Under => shared.gui.windows.extend([s, cw]),
            Sib::Over => shared.gui.windows.extend([cw, s]),
        }
        if c.grand {
            shared.gui.windows.push(child(G, C, "wpg", WS_VISIBLE, (10, 10, 50, 30)));
        }
        ensure_surface(&mut shared, MAIN);
        paint_all(&mut shared);
        if let Some(rect) = c.pending_c {
            invalidate(&mut shared.gui, C, Some(rect), false, false);
        }
        if let Some(rect) = c.pending_main {
            invalidate(&mut shared.gui, MAIN, Some(rect), false, false);
        }
    }
    ctx
}

/// Every window painted as Windows paints them (a window before its
/// children, siblings from the top down), each where its DC draws: the
/// main window and S and G in their colours, C its pattern (red x, green
/// y, blue 0x80 of its client area); nothing left invalid.
fn paint_all(shared: &mut SharedState) {
    for hwnd in paint_order(&shared.gui) {
        let Some((_, ox, oy, clip)) = dc_geometry(&shared.gui, hwnd, true) else { continue };
        let surface = shared.gdi.surfaces.get_mut(&MAIN).unwrap();
        for rect in &clip.rects {
            for y in rect.top..rect.bottom {
                for x in rect.left..rect.right {
                    let value = match hwnd {
                        MAIN => MAIN_RGB,
                        S => S_RGB,
                        G => G_RGB,
                        _ => (((x - ox) as u32 & 255) << 16) | (((y - oy) as u32 & 255) << 8) | 0x80,
                    };
                    surface.put(x, y, value);
                }
            }
        }
    }
    for window in &mut shared.gui.windows {
        window.update = Region::empty();
        window.erase = false;
        window.nc_dirty = false;
    }
}

/// wp2151's "pixels C:" line for C as it is: GetPixel of C's DC at its
/// client area's corners and middle.
fn pixels(ctx: &ApiContext) -> String {
    let shared = ctx.shared.borrow();
    let window = shared.gui.window(C).unwrap();
    let (w, h) = client_size(window);
    let (_, ox, oy, clip) = dc_geometry(&shared.gui, C, true).unwrap();
    let surface = &shared.gdi.surfaces[&MAIN];
    let mut out = String::from("pixels C:");
    for (x, y) in [(1, 1), (w - 2, 1), (w / 2, h / 2), (1, h - 2), (w - 2, h - 2)] {
        let (sx, sy) = (ox + x, oy + y);
        let what = if !clip.contains(sx, sy) {
            "invalid".to_string()
        } else {
            let value = surface.get(sx, sy).unwrap() & 0xFF_FFFF;
            match value {
                MAIN_RGB => "main".into(),
                S_RGB => "S".into(),
                G_RGB => "G".into(),
                v if v & 0xFF == 0x80 => format!("{} {}", v >> 16, (v >> 8) & 0xFF),
                v => format!("{v:06x}"),
            }
        };
        out += &format!(" at {x} {y}: {what};");
    }
    out
}

/// Each line Windows printed for `name` that differs in OTW.
fn differences(ctx: &ApiContext, name: &str, expected: &str) -> Vec<String> {
    let mut wrong = Vec::new();
    for line in expected.lines().skip(1).map(str::trim) {
        if not_replayed(name, line).is_some() {
            continue;
        }
        if let Some(rest) = line.strip_prefix("update ") {
            let (window, rects) = rest.split_once(':').unwrap();
            let hwnd = match window {
                "C" => C,
                "main" => MAIN,
                "S" => S,
                _ => G,
            };
            let ours = ctx.shared.borrow().gui.window(hwnd).unwrap().update.clone();
            if !same(&ours, &region_of(rects)) {
                wrong.push(format!("{name}: update {window}: Windows{rects}, OTW {:?}", ours.rects));
            }
        } else if line.starts_with("pixels C:") {
            let ours = pixels(ctx);
            if ours != line {
                wrong.push(format!("{name}: Windows {line}\n    OTW {ours}"));
            }
        }
    }
    wrong
}

fn expected(name: &str) -> &'static str {
    ORACLE.split("case ").find(|c| c.lines().next() == Some(&format!("{name}:"))).unwrap_or_else(|| panic!("no case {name}"))
}

#[test]
fn a_childs_set_window_pos_keeps_and_invalidates_what_windows_does() {
    let mut wrong = Vec::new();
    for c in cases() {
        let ctx = made(&c);
        let mut memory = Sparse::new(4);
        let (x, y, cx, cy) = c.pos;
        set_window_pos(&ctx, &mut memory, C, 0, x, y, cx, cy, c.flags);
        wrong.extend(differences(&ctx, c.name, expected(c.name)));
    }
    assert!(wrong.is_empty(), "{} lines differ:\n{}", wrong.len(), wrong.join("\n"));
}

/// Two children side by side swap places with two SetWindowPos calls: the
/// first, moved under the second, keeps its bits until the second moves
/// away and its old place, invalid in the parent, is the first's to paint.
#[test]
fn two_children_swapped_one_after_the_other_are_both_painted_again() {
    let c = case("swap, two SetWindowPos", "wp0", (0, 0, 0, 0), 0);
    let ctx = made(&c);
    {
        let mut shared = ctx.shared.borrow_mut();
        shared.gui.windows.push(GuestWindow { hwnd: S, parent: MAIN, class: "wp0".into(), x: 300, y: 20, width: 200, height: 100, style: WS_CHILD | WS_VISIBLE, visible: true, ..Default::default() });
        paint_all(&mut shared);
    }
    let mut memory = Sparse::new(4);
    set_window_pos(&ctx, &mut memory, C, 0, 300, 20, 0, 0, NOZ | SWP_NOSIZE);
    set_window_pos(&ctx, &mut memory, S, 0, 20, 20, 0, 0, NOZ | SWP_NOSIZE);
    let wrong = differences(&ctx, c.name, expected(c.name));
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// OTW's own controls are painted again whole when their size changes
/// (their WM_SIZE handling is not Windows'); moved, they keep their bits.
#[test]
fn an_otw_control_made_larger_is_painted_again_whole_and_moved_keeps_its_bits() {
    const PROC: u32 = 0x7000_0420;
    for (pos, flags, whole) in [((20, 20, 240, 150), NOZ | SWP_NOMOVE, true), ((60, 50, 0, 0), NOZ | SWP_NOSIZE, false)] {
        let mut ctx = made(&case("an OTW control", "Static", pos, flags));
        ctx.procs = std::rc::Rc::new([(PROC, "OTW_StaticProc".to_string())].into_iter().collect());
        // (The class's procedure; the window's own left out of the way.)
        ctx.shared.borrow_mut().gui.classes.push(GuestClass { name: "Static".into(), wndproc: PROC, ..Default::default() });
        let mut memory = Sparse::new(4);
        set_window_pos(&ctx, &mut memory, C, 0, pos.0, pos.1, pos.2, pos.3, flags);
        let update = ctx.shared.borrow().gui.window(C).unwrap().update.clone();
        let (w, h) = client_size(ctx.shared.borrow().gui.window(C).unwrap());
        if whole {
            assert!(same(&update, &Region::from_rect(Rect::new(0, 0, w, h))), "{update:?}");
        } else {
            assert!(update.is_empty(), "{update:?}");
            assert_eq!(pixels(&ctx), "pixels C: at 1 1: 1 1; at 198 1: 198 1; at 100 50: 100 50; at 1 98: 1 98; at 198 98: 198 98;");
        }
    }
}
