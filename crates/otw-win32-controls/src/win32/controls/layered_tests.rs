//! What is on the screen of a layered window (WS_EX_LAYERED) before and
//! after its first SetLayeredWindowAttributes or UpdateLayeredWindow
//! (#2120), against what Windows showed to
//! scripts/windows-oracle/pop2120.c (Server 2025 and 2022, the same):
//! testdata/pop2120-windows.txt, replayed step by step.
//!
//! ILSpy's File menu is a WPF popup: a window made with WS_EX_LAYERED,
//! the style cleared and set again while it is hidden (`hidden-cleared-set`
//! is that), shown, and given its picture with UpdateLayeredWindow some
//! frames later. OTW showed it from ShowWindow on, an opaque rectangle of what
//! WM_ERASEBKGND had filled it with; a script that waited for the menu's
//! place to change took its screenshot of that, or of the moment after,
//! as the first UpdateLayeredWindow was under way and the window showed
//! nothing.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
mod user_test_env {
    #![allow(unused_imports)]
    pub use crate::kernel::pe::ImportName;
    pub use crate::win32::gdi::{read_rect, sys_color, DcTarget, SYSBRUSH_BASE};
    pub use crate::win32::gfx::{Rect, Region, Rgb, Surface, Target};
    pub use crate::win32::user::*;
    pub use crate::win32::{caret, read_cstr, ApiContext, ApiOutcome, GuestClass, GuestHook, GuestMemory, GuestMessage, GuestTimer, GuestWindow, GuiState, RawInput, SharedState};
}
#[allow(unused_imports)]
use user_test_env::*;
#[derive(Default)]
struct Sparse(std::collections::BTreeMap<u32, u8>, u32);
impl GuestMemory for Sparse {
    fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
        Some((0..len as u32).map(|i| self.0.get(&(va + i)).copied().unwrap_or(0)).collect())
    }
    fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
        for (i, &b) in bytes.iter().enumerate() {
            self.0.insert(va + i as u32, b);
        }
        Some(())
    }
    fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
        self.write_bytes(va, &value.to_le_bytes())
    }
    fn current_thread(&self) -> u32 {
        self.1
    }
}
fn process_with_window(class: &str, style: u32, parent: u32, title: &str) -> (ApiContext, u32) {
    const PROGRESS_PROC: u32 = 0x7000_0100;
    let pid = crate::win32::kobj::with(|k| k.new_pid(1, false));
    let ctx = ApiContext {
        procs: std::rc::Rc::new([(PROGRESS_PROC, "OTW_ProgressProc".to_string())].into_iter().collect()),
        builtin: std::rc::Rc::new([("OTW_ProgressProc".to_string(), PROGRESS_PROC)].into_iter().collect()),
        ..ApiContext::default()
    };
    ctx.shared.borrow_mut().pid = pid;
    ctx.shared.borrow_mut().gui.classes.push(crate::win32::GuestClass { name: class.into(), wndproc: PROGRESS_PROC, atom: 0xC123, ..Default::default() });
    let mut memory = Sparse(Default::default(), crate::win32::tid::first_thread(pid));
    let params = CreateParams { class: class.into(), title: title.as_bytes().to_vec(), style, parent, width: 10, height: 10, ..CreateParams::default() };
    let hwnd = create_window(&ctx, &mut memory, params);
    assert_ne!(hwnd, 0);
    (ctx, hwnd)
}
fn end_process(ctx: &ApiContext) {
    let pid = ctx.shared.borrow().pid;
    crate::win32::kobj::with(|k| k.end(pid, 0));
}

const ORACLE: &str = include_str!("../testdata/pop2120-windows.txt");
const CLASS: &str = "OTW_Pop2120";
const WS_EX_LAYERED: u32 = crate::win32::see_through::WS_EX_LAYERED;
const GWL_EXSTYLE: u32 = (-20i32) as u32;
/// The desktop's colour (nothing of the window shows) and the picture's.
const DESKTOP: u32 = 0x008080;
const GREEN: u32 = 0x00FF00;
/// The window's place, as the probe's.
const PLACE: (i32, i32, i32, i32) = (100, 100, 300, 200);
const MIDDLE: (i32, i32) = (250, 200);

fn api(ctx: &ApiContext, m: &mut Sparse, dll: &str, name: &str, args: &[u32]) -> u32 {
    crate::win32::dispatch_with_memory(ctx, m, dll, &ImportName::ByName(name.into()), args, 0).map(|o| o.value).unwrap_or_else(|| panic!("{name} not handled"))
}

fn user(ctx: &ApiContext, m: &mut Sparse, name: &str, args: &[u32]) -> u32 {
    api(ctx, m, "USER32.dll", name, args)
}

/// The first number after `key` in `line` (decimal, or hexadecimal with 0x).
fn number(line: &str, key: &str) -> u32 {
    let rest = line[line.find(key).unwrap_or_else(|| panic!("{key} in {line}")) + key.len()..].trim_start();
    let word: String = rest.chars().take_while(|c| c.is_ascii_alphanumeric()).collect();
    match word.strip_prefix("0x") {
        Some(hex) => u32::from_str_radix(hex, 16).unwrap(),
        None => word.parse().unwrap_or_else(|_| panic!("a number after {key} in {line}")),
    }
}

/// The numbers in the parentheses of `SetLayeredWindowAttributes(0, 255, 0x2)`.
fn arguments(line: &str) -> Vec<u32> {
    let inside = &line[line.find('(').unwrap() + 1..line.find(')').unwrap()];
    inside.split(',').map(|word| number(word.trim(), "")).collect()
}

/// UpdateLayeredWindow with a green picture of the window's size, every
/// pixel's alpha `alpha` (premultiplied), as the probe's `ulw`.
fn picture(ctx: &ApiContext, m: &mut Sparse, hwnd: u32, alpha: u32) -> u32 {
    let (width, height) = (PLACE.2 as u32, PLACE.3 as u32);
    let header: Vec<u8> = [40u32, width, (-(height as i32)) as u32].iter().flat_map(|v| v.to_le_bytes()).chain([1u16, 32].iter().flat_map(|v| v.to_le_bytes())).chain([0u8; 24]).collect();
    let _ = m.write_bytes(0x7000, &header);
    let source = api(ctx, m, "GDI32.dll", "CreateCompatibleDC", &[0]);
    let section = api(ctx, m, "GDI32.dll", "CreateDIBSection", &[source, 0x7000, 0, 0x7100, 0, 0]);
    assert_ne!(section, 0);
    let bits = m.read_u32(0x7100).unwrap();
    let pixel = (alpha << 24 | alpha << 8).to_le_bytes();
    let _ = m.write_bytes(bits, &pixel.iter().copied().cycle().take((width * height * 4) as usize).collect::<Vec<u8>>());
    let old = api(ctx, m, "GDI32.dll", "SelectObject", &[source, section]);
    // SIZE, the source's point (0, 0), BLENDFUNCTION {AC_SRC_OVER, 0, 255,
    // AC_SRC_ALPHA}; ULW_ALPHA.
    let _ = m.write_bytes(0x7200, &[width.to_le_bytes(), height.to_le_bytes(), [0; 4], [0; 4], [0, 0, 255, 1]].concat());
    let ret = user(ctx, m, "UpdateLayeredWindow", &[hwnd, 0, 0, 0x7200, source, 0x7208, 0, 0x7210, 2]);
    api(ctx, m, "GDI32.dll", "SelectObject", &[source, old]);
    api(ctx, m, "GDI32.dll", "DeleteObject", &[section]);
    api(ctx, m, "GDI32.dll", "DeleteDC", &[source]);
    ret
}

/// The whole window filled green through GetDC, as the probe's `draw`.
fn draw(ctx: &ApiContext, m: &mut Sparse, hwnd: u32) {
    let dc = user(ctx, m, "GetDC", &[hwnd]);
    let _ = m.write_bytes(0x6000, &[[0u8; 4], [0; 4], (PLACE.2 as u32).to_le_bytes(), (PLACE.3 as u32).to_le_bytes()].concat());
    let green = api(ctx, m, "GDI32.dll", "CreateSolidBrush", &[0x0000_FF00]);
    user(ctx, m, "FillRect", &[dc, 0x6000, green]);
    api(ctx, m, "GDI32.dll", "DeleteObject", &[green]);
    user(ctx, m, "ReleaseDC", &[hwnd, dc]);
}

/// What the screen has at the window's middle: "behind" (the desktop:
/// nothing of the window), "picture" (the green given or drawn) or
/// "window" (what the window painted of itself).
fn screen(ctx: &ApiContext) -> &'static str {
    let mut s = crate::win32::gfx::Surface::new(1024, 768, 24);
    crate::win32::gdi::screen::compose_area(&ctx.shared.borrow(), Rect::new(0, 0, 1024, 768), &mut s, false);
    match s.get(MIDDLE.0, MIDDLE.1).map(|p| p & 0xFF_FFFF) {
        Some(DESKTOP) => "behind",
        Some(GREEN) => "picture",
        _ => "window",
    }
}

#[test]
fn a_window_made_layered_shows_nothing_until_its_first_attributes_or_picture() {
    let (mut sections, mut steps) = (0, 0);
    let mut lines = ORACLE.lines().filter(|l| !l.starts_with('#')).peekable();
    // (The probe's own first line.)
    assert!(lines.next().unwrap().starts_with("pop2120 "));
    while let Some(head) = lines.next() {
        let name = head.split(':').next().unwrap();
        if name == "tooltip" {
            break;
        }
        // A hidden first window, then the probe's: a popup at 100,100,
        // 300 by 200, made plain or layered, shown (SW_SHOWNOACTIVATE) or
        // not yet.
        let (ctx, _first) = process_with_window(CLASS, WS_POPUP, 0, "first");
        let mut m = Sparse(Default::default(), crate::win32::tid::first_thread(ctx.shared.borrow().pid));
        let ex_style = if matches!(name, "plain" | "style-later" | "hidden-set") { 0 } else { WS_EX_LAYERED };
        let (x, y, width, height) = PLACE;
        let hwnd = create_window(&ctx, &mut m, CreateParams { class: CLASS.into(), ex_style, style: WS_POPUP, x, y, width, height, ..CreateParams::default() });
        assert_ne!(hwnd, 0);
        let mut shown = !name.starts_with("hidden-");
        if shown {
            user(&ctx, &mut m, "ShowWindow", &[hwnd, 4]);
        }
        sections += 1;
        let mut call = "";
        while let Some(line) = lines.next_if(|l| l.starts_with("  ")) {
            if line.contains("): ret ") {
                // (What the step after it reports was done with.)
                call = line;
                continue;
            }
            let what = line[2..line.find(" screen ").unwrap()].trim_end();
            match what {
                "shown" => {
                    if !core::mem::replace(&mut shown, true) {
                        user(&ctx, &mut m, "ShowWindow", &[hwnd, 4]);
                    }
                }
                "invalidated and updated" => {
                    user(&ctx, &mut m, "InvalidateRect", &[hwnd, 0, 1]);
                }
                "drawn green with GetDC" => draw(&ctx, &mut m, hwnd),
                _ if what.starts_with("style set") || what.starts_with("style cleared") => {
                    let old = user(&ctx, &mut m, "GetWindowLongW", &[hwnd, GWL_EXSTYLE]);
                    let new = if what.starts_with("style cleared") { old & !WS_EX_LAYERED } else { old | WS_EX_LAYERED };
                    user(&ctx, &mut m, "SetWindowLongW", &[hwnd, GWL_EXSTYLE, new]);
                }
                _ if what.starts_with("picture, alpha ") => {
                    assert!(call.contains("UpdateLayeredWindow(green"), "{line}");
                    assert_eq!(picture(&ctx, &mut m, hwnd, number(call, "alpha ")), number(call, "ret "), "{call}");
                }
                _ if what.starts_with("alpha 255") || what == "no flags" => {
                    assert!(call.contains("SetLayeredWindowAttributes("), "{line}");
                    let a = arguments(call);
                    assert_eq!(user(&ctx, &mut m, "SetLayeredWindowAttributes", &[hwnd, a[0], a[1], a[2]]), number(call, "ret "), "{call}");
                }
                _ => panic!("a step the replay does not know: {line}"),
            }
            // (The probe's 300 ms of messages: what is to be painted is.)
            user(&ctx, &mut m, "UpdateWindow", &[hwnd]);
            let at = format!("{name}, {what}");
            let mut colour = &line[line.find('(').unwrap() + 1..line.find(')').unwrap()];
            // The one step OTW answers otherwise: a window made layered,
            // shown and never given a look, its style then cleared, is on
            // Windows' screen only from its next paint on; OTW, which
            // erased it as it was shown, shows it at once.
            if at == "shown-cleared-set, style cleared" {
                assert_eq!(colour, "behind");
                colour = "window";
            }
            assert_eq!(screen(&ctx), colour, "the screen at the window's middle: {at}");
            let found = user(&ctx, &mut m, "WindowFromPoint", &[MIDDLE.0 as u32, MIDDLE.1 as u32]) == hwnd;
            assert_eq!(found, line.contains(" point window "), "what the mouse finds there: {at}");
            assert_eq!(user(&ctx, &mut m, "IsWindowVisible", &[hwnd]), number(line, " visible "), "{at}");
            let layered = user(&ctx, &mut m, "GetWindowLongW", &[hwnd, GWL_EXSTYLE]) & WS_EX_LAYERED != 0;
            assert_eq!(u32::from(layered), number(line, " layered "), "{at}");
            steps += 1;
        }
        end_process(&ctx);
    }
    assert_eq!((sections, steps), (12, 41));
}

#[test]
fn a_window_made_layered_is_composed_as_nothing_and_still_takes_the_mouse() {
    use crate::win32::see_through::{look, mouse_through, Layering, Look, Through, AS_IT_WAS, NOT_YET};
    let mut w = crate::win32::GuestWindow { hwnd: 0x10, style: WS_POPUP, ex_style: WS_EX_LAYERED, width: 4, height: 2, visible: true, ..Default::default() };
    // Nothing asked yet: all of what is behind shows, with no alpha byte
    // kept, and the desktop is told to put that in first.
    assert_eq!(look(&w), Look::Layered(NOT_YET));
    assert!(look(&w).shows_behind() && !crate::win32::see_through::wants_alpha(&w));
    let mut surface = crate::win32::gfx::Surface::new(4, 2, 24);
    surface.pixels.fill(0xF0F0F0);
    let mut frame = crate::win32::gfx::Surface::new(4, 2, 24);
    frame.pixels.fill(0x102030);
    crate::win32::see_through::blend_surface(&mut frame, &surface, 0, 0, &crate::win32::gfx::Region::from_rect(surface.bounds()), &look(&w));
    assert_eq!(frame.pixels, [0x102030; 8], "the erased background does not show");
    // The mouse finds it all the same (pop2120: `point window`), unlike
    // one asked for an alpha of 0.
    assert_eq!(mouse_through(&w), Through::Nowhere);
    // Asked with nothing that shows through: opaque from then on.
    w.layering = Some(Layering::attributes(0, 0, 0));
    assert_eq!(look(&w), Look::Opaque);
    w.layering = Some(AS_IT_WAS);
    assert_eq!(look(&w), Look::Opaque);
    // Not layered: what was never asked does not matter.
    w.layering = None;
    w.ex_style = 0;
    assert_eq!(look(&w), Look::Opaque);
}
