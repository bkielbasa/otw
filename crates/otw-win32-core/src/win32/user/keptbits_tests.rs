//! SetWindowPos of a child window replayed against Windows Server 2022 and
//! 2025 (wp2151.c, runs 51777530772 and 51794875330, #2151, #2166,
//! #2167): the update regions of the child, its parent, a sibling and a
//! grandchild right after the call, the child's pixels before anything
//! paints (the parent erased inside the call), and which of them were
//! erased; EndDeferWindowPos' batches.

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
const C_BRUSH_RGB: u32 = 0x40_4040;

/// The class brushes wp2151.c gives its windows (the main window's, S's,
/// G's, and wphe's and wpe's, C's classes that erase), as HBRUSHes.
const BRUSHES: [(u32, u32); 4] = [(0x00F0_0010, MAIN_RGB), (0x00F0_0014, S_RGB), (0x00F0_0018, G_RGB), (0x00F0_001C, C_BRUSH_RGB)];
const SWP_DEFERERASE: u32 = 0x2000;
/// Every window's procedure: DefWindowProc (wp2151.c's C erases nothing
/// itself, and its classes have no brush but wphe's and wpe's).
const DEF_PROC: u32 = 0x7000_0400;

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
    main_nobrush: bool,
    pending_erase: bool,
}

fn case(name: &'static str, class: &'static str, pos: (i32, i32, i32, i32), flags: u32) -> Case {
    Case { name, class, c_style: WS_VISIBLE, clip: false, sibling: Sib::None, s_style: 0, grand: false, pending_c: None, pending_main: None, pos, flags, main_nobrush: false, pending_erase: false }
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
        // (#2166: who is erased at once, with which clip.)
        case("H wider, deferase", "wph", sz(240, 100), NOZ | SWP_NOMOVE | SWP_DEFERERASE),
        case("nocopybits move, deferase", "wp0", mv(60, 50), NOZ | SWP_NOSIZE | NOCOPY | SWP_DEFERERASE),
        case("H wider, C erases", "wphe", sz(240, 100), NOZ | SWP_NOMOVE),
        Case { clip: true, ..case("clip H wider, C erases", "wphe", sz(240, 100), NOZ | SWP_NOMOVE) },
        case("grow, C erases", "wpe", sz(240, 150), NOZ | SWP_NOMOVE),
        Case { main_nobrush: true, ..case("H wider, main no brush", "wph", sz(240, 100), NOZ | SWP_NOMOVE) },
        Case { clip: true, ..case("clip H wider", "wph", sz(240, 100), NOZ | SWP_NOMOVE) },
        Case { sibling: Sib::Under, ..case("over S, nocopybits move", "wp0", mv(60, 50), NOZ | SWP_NOSIZE | NOCOPY) },
        Case { sibling: Sib::Over, ..case("under S, nocopybits move", "wp0", mv(60, 50), NOZ | SWP_NOSIZE | NOCOPY) },
        Case { pending_main: r(500, 20, 560, 60), pending_erase: true, ..case("pending main erase elsewhere, move", "wp0", mv(60, 50), NOZ | SWP_NOSIZE) },
        Case { pending_main: r(500, 20, 560, 60), pending_erase: true, ..case("pending main erase elsewhere, noredraw move", "wp0", mv(60, 50), NOZ | SWP_NOSIZE | SWP_NOREDRAW) },
        Case { pending_main: r(500, 20, 560, 60), pending_erase: true, ..case("pending main erase elsewhere, same place", "wp0", (20, 20, 200, 100), NOZ) },
        case("noredraw H wider", "wph", sz(240, 100), NOZ | SWP_NOMOVE | SWP_NOREDRAW),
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
    let mut ctx = ApiContext::default();
    ctx.procs = std::rc::Rc::new([(DEF_PROC, "DefWindowProcA".to_string())].into_iter().collect());
    {
        let mut shared = ctx.shared.borrow_mut();
        for (brush, rgb) in BRUSHES {
            // (A COLORREF: blue, green, red.)
            let colorref = ((rgb & 0xFF) << 16) | (rgb & 0xFF00) | (rgb >> 16);
            shared.gdi.objects.insert(brush, crate::win32::gdi::GdiObject::Brush(crate::win32::gdi::Brush::Solid(colorref)));
        }
        let main_brush = if c.main_nobrush { 0 } else { BRUSHES[0].0 };
        for (name, style, background) in
            [("wp0", 0, 0), ("wph", 2, 0), ("wpv", 1, 0), ("wphv", 3, 0), ("wphe", 2, BRUSHES[3].0), ("wpe", 0, BRUSHES[3].0), ("wpmain", 0, main_brush), ("wps", 0, BRUSHES[1].0), ("wpg", 0, BRUSHES[2].0)]
        {
            shared.gui.classes.push(GuestClass { name: name.into(), style, background, ..Default::default() });
        }
        let main_style = WS_POPUP | WS_VISIBLE | if c.clip { WS_CLIPCHILDREN } else { 0 };
        shared.gui.windows.push(GuestWindow { hwnd: MAIN, class: "wpmain".into(), x: 20, y: 20, width: 600, height: 400, style: main_style, visible: true, nc_override: Some((0, 0, 0, 0)), ..Default::default() });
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
        for window in &mut shared.gui.windows {
            window.wndproc = DEF_PROC;
        }
        paint_all(&mut shared);
        if let Some(rect) = c.pending_c {
            invalidate(&mut shared.gui, C, Some(rect), false, false);
        }
        if let Some(rect) = c.pending_main {
            invalidate(&mut shared.gui, MAIN, Some(rect), c.pending_erase, false);
        }
    }
    ctx
}

/// Every window painted as Windows paints them (a window before its
/// children, siblings from the top down), each where its DC draws: the
/// main window and S and G in their colours, C (and S of a pattern class)
/// its pattern (red x, green y, blue 0x80 of its client area); nothing
/// left invalid.
fn paint_all(shared: &mut SharedState) {
    for hwnd in paint_order(&shared.gui) {
        let Some((_, ox, oy, clip)) = dc_geometry(&shared.gui, hwnd, true) else { continue };
        let coloured = shared.gui.window(hwnd).is_some_and(|w| ["wpmain", "wps", "wpg"].contains(&w.class.as_str()));
        let surface = shared.gdi.surfaces.get_mut(&MAIN).unwrap();
        for rect in &clip.rects {
            for y in rect.top..rect.bottom {
                for x in rect.left..rect.right {
                    let value = match hwnd {
                        MAIN if coloured => MAIN_RGB,
                        S if coloured => S_RGB,
                        G if coloured => G_RGB,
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
    pixels_of(ctx, C, "C")
}

fn pixels_of(ctx: &ApiContext, hwnd: u32, name: &str) -> String {
    let shared = ctx.shared.borrow();
    let window = shared.gui.window(hwnd).unwrap();
    let (w, h) = client_size(window);
    let (_, ox, oy, clip) = dc_geometry(&shared.gui, hwnd, true).unwrap();
    let surface = &shared.gdi.surfaces[&MAIN];
    let mut out = format!("pixels {name}:");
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
                C_BRUSH_RGB => "Cbrush".into(),
                v if v & 0xFF == 0x80 => format!("{} {}", v >> 16, (v >> 8) & 0xFF),
                v => format!("{v:06x}"),
            }
        };
        out += &format!(" at {x} {y}: {what};");
    }
    out
}

fn hwnd_of(window: &str) -> u32 {
    match window {
        "C" => C,
        "main" => MAIN,
        "S" => S,
        _ => G,
    }
}

/// Each line Windows printed for `name` that differs in OTW. The "sent:"
/// line: a window Windows sent WM_ERASEBKGND to has no erase pending; one
/// left invalid without it still has, but for those in `erase_unknown`
/// (invalidated before the call with bErase FALSE).
fn differences(ctx: &ApiContext, name: &str, expected: &str, erase_unknown: &[&str]) -> Vec<String> {
    let mut wrong = Vec::new();
    let lines: Vec<&str> = expected.lines().skip(1).map(str::trim).collect();
    for line in &lines {
        if let Some(rest) = line.strip_prefix("update ") {
            let (window, rects) = rest.split_once(':').unwrap();
            let ours = ctx.shared.borrow().gui.window(hwnd_of(window)).unwrap().update.clone();
            if !same(&ours, &region_of(rects)) {
                wrong.push(format!("{name}: update {window}: Windows{rects}, OTW {:?}", ours.rects));
            }
            let sent = lines.iter().find_map(|l| l.strip_prefix("sent:")).unwrap_or("");
            let erased = sent.split(';').any(|m| m.trim() == format!("{window} ERASEBKGND") || m.trim().starts_with(&format!("{window} ERASEBKGND ")));
            let pending = ctx.shared.borrow().gui.window(hwnd_of(window)).unwrap().erase;
            if erased && pending {
                wrong.push(format!("{name}: {window} erased at once on Windows, not in OTW"));
            } else if !erased && pending != !ours.is_empty() && !erase_unknown.contains(&window) {
                wrong.push(format!("{name}: {window} not erased on Windows, OTW's erase pending {pending}"));
            }
        } else if let Some(rest) = line.strip_prefix("pixels ") {
            let window = rest.split(':').next().unwrap();
            let ours = pixels_of(ctx, hwnd_of(window), window);
            if ours != *line {
                wrong.push(format!("{name}: Windows {line}\n    OTW {ours}"));
            }
        }
    }
    wrong
}

/// `differences` for a case of the table.
fn differences_of(ctx: &ApiContext, c: &Case) -> Vec<String> {
    let mut erase_unknown = Vec::new();
    if c.pending_c.is_some() {
        erase_unknown.push("C");
    }
    if c.pending_main.is_some() && !c.pending_erase {
        erase_unknown.push("main");
    }
    differences(ctx, c.name, expected(c.name), &erase_unknown)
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
        wrong.extend(differences_of(&ctx, &c));
    }
    assert!(wrong.is_empty(), "{} lines differ:\n{}", wrong.len(), wrong.join("\n"));
}

/// C (20, 20) and S (300, 20), both 200 x 100 of `class`, S over C, made
/// and painted.
fn side_by_side(name: &'static str, class: &'static str) -> ApiContext {
    let ctx = made(&case(name, class, (0, 0, 0, 0), 0));
    {
        let mut shared = ctx.shared.borrow_mut();
        shared.gui.windows.push(GuestWindow { hwnd: S, parent: MAIN, class: class.into(), wndproc: DEF_PROC, x: 300, y: 20, width: 200, height: 100, style: WS_CHILD | WS_VISIBLE, visible: true, ..Default::default() });
        paint_all(&mut shared);
    }
    ctx
}

/// Two children side by side swap places with two SetWindowPos calls: the
/// first, moved under the second, keeps its bits until the second moves
/// away and its old place, invalid in the parent, is the first's to paint;
/// each call erases the parent at once.
#[test]
fn two_children_swapped_one_after_the_other_are_both_painted_again() {
    let name = "swap, two SetWindowPos";
    let ctx = side_by_side(name, "wp0");
    let mut memory = Sparse::new(4);
    set_window_pos(&ctx, &mut memory, C, 0, 300, 20, 0, 0, NOZ | SWP_NOSIZE);
    set_window_pos(&ctx, &mut memory, S, 0, 20, 20, 0, 0, NOZ | SWP_NOSIZE);
    let wrong = differences(&ctx, name, expected(name), &[]);
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// EndDeferWindowPos places its batch together (#2167): the first window
/// keeps its bits, a later one none where an earlier one was or is now or
/// from there; the parent is invalidated nowhere a window kept its bits,
/// and erased once.
#[test]
fn windows_placed_together_by_end_defer_window_pos_keep_their_bits_as_on_windows() {
    let at = |x: u32, y: u32, cx: u32, cy: u32, flags: u32| (x, y, cx, cy, flags);
    let nomove = NOZ | SWP_NOMOVE;
    let nosize = NOZ | SWP_NOSIZE;
    let batches = [
        ("swap, DeferWindowPos", "wp0", at(300, 20, 0, 0, nosize), at(20, 20, 0, 0, nosize)),
        ("apart, DeferWindowPos", "wp0", at(20, 250, 200, 100, nosize), at(300, 250, 200, 100, nosize)),
        ("C onto S, S away, DeferWindowPos", "wp0", at(300, 20, 200, 100, nosize), at(300, 250, 200, 100, nosize)),
        ("S onto C, C away, DeferWindowPos", "wp0", at(20, 250, 200, 100, nosize), at(20, 20, 200, 100, nosize)),
        ("C grows, S moves, DeferWindowPos", "wp0", at(20, 20, 260, 150, nomove), at(320, 20, 200, 100, nosize)),
        ("swap, S nocopybits, DeferWindowPos", "wp0", at(300, 20, 200, 100, nosize), at(20, 20, 200, 100, nosize | NOCOPY)),
        ("swap H, DeferWindowPos", "wph", at(300, 20, 200, 100, nosize), at(20, 20, 200, 100, nosize)),
    ];
    let mut wrong = Vec::new();
    for (name, class, c, s) in batches {
        let ctx = side_by_side(name, class);
        let mut memory = Sparse::new(4);
        let entries = [[C, 0, c.0, c.1, c.2, c.3, c.4], [S, 0, s.0, s.1, s.2, s.3, s.4]];
        end_defer_window_pos(&ctx, &mut memory, &entries);
        wrong.extend(differences(&ctx, name, expected(name), &[]));
    }
    assert!(wrong.is_empty(), "{} lines differ:\n{}", wrong.len(), wrong.join("\n"));
}

/// OTW's own controls are painted again whole when their size changes
/// (their WM_SIZE handling is not Windows'); moved, they keep their bits.
#[test]
fn an_otw_control_made_larger_is_painted_again_whole_and_moved_keeps_its_bits() {
    const PROC: u32 = 0x7000_0420;
    for (pos, flags, whole) in [((20, 20, 240, 150), NOZ | SWP_NOMOVE, true), ((60, 50, 0, 0), NOZ | SWP_NOSIZE, false)] {
        let mut ctx = made(&case("an OTW control", "Static", pos, flags));
        ctx.procs = std::rc::Rc::new([(PROC, "OTW_StaticProc".to_string()), (DEF_PROC, "DefWindowProcA".to_string())].into_iter().collect());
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
