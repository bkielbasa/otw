#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::win32::dpi::{set_shell_dpi, set_system_dpi, ProcessDpi};

/// The session at `dpi`, the shell too (as after a log-on).
fn at(dpi: u32) {
    set_system_dpi(dpi);
    set_shell_dpi(dpi);
}

fn unaware(host: (i32, i32)) -> GuiState {
    let mut gui = GuiState::default();
    set_host_screen(&mut gui, host);
    gui
}

fn aware(host: (i32, i32)) -> GuiState {
    let mut gui = GuiState::default();
    gui.ext.get_mut::<ProcessDpi>().set_aware();
    set_host_screen(&mut gui, host);
    gui
}

#[test]
fn a_logical_pixel_is_the_physical_span_from_its_edge_to_the_next_ones() {
    // 125 %: logical 0, 1, 2, 3, 4 start at physical 0, 1, 3, 4, 5 (MulDiv,
    // a half away from 0: 2.5 is 3).
    assert_eq!([0, 1, 2, 3, 4].map(|v| to_physical(v, 120)), [0, 1, 3, 4, 5]);
    assert_eq!([0, 1, 2, 3, 4, 5].map(|p| to_logical(p, 120)), [0, 1, 1, 2, 3, 4]);
    // 150 %: 0, 2, 3, 5, 6 (1.5 is 2).
    assert_eq!([0, 1, 2, 3, 4].map(|v| to_physical(v, 144)), [0, 2, 3, 5, 6]);
    assert_eq!([0, 1, 2, 3, 4, 5, 6].map(|p| to_logical(p, 144)), [0, 0, 1, 2, 2, 3, 4]);
    // 200 %: twice.
    assert_eq!([0, 1, 2, 3].map(|p| to_logical(p, 192)), [0, 0, 1, 1]);
    // Left of the screen's corner too.
    assert_eq!([-1, -2, -3].map(|v| to_physical(v, 120)), [-1, -3, -4]);
    assert_eq!([-1, -2, -3, -4].map(|p| to_logical(p, 120)), [-1, -2, -2, -3]);
    // 100 %: the same.
    assert_eq!(to_logical(1919, 96), 1919);
}

#[test]
fn logical_to_physical_and_back_is_the_same_point_at_every_scale() {
    for dpi in [120, 144, 168, 192, 240] {
        for v in -300..3000 {
            assert_eq!(to_logical(to_physical(v, dpi), dpi), v, "{v} at {dpi}");
        }
        // Each physical pixel is in its logical pixel's span.
        for p in -300..3000 {
            let v = to_logical(p, dpi);
            assert!(to_physical(v, dpi) <= p && p < to_physical(v + 1, dpi), "{p} at {dpi}: {v}");
        }
    }
}

#[test]
fn a_point_is_in_a_logical_rectangle_exactly_when_its_physical_point_is_in_the_physical_one() {
    for dpi in [120, 144, 192] {
        let logical = Rect::sized(7, 3, 13, 9);
        let physical = rect_to_physical(logical, dpi);
        for py in -5..40 {
            for px in -5..40 {
                let (x, y) = point_to_logical((px, py), dpi);
                assert_eq!(logical.contains(x, y), physical.contains(px, py), "({px}, {py}) at {dpi}");
            }
        }
    }
}

/// What an unaware program is told at 125 % and 150 %: a logical screen and
/// work area (Microsoft's documentation of DPI virtualization); an aware
/// one the physical ones; at 100 % nothing changes.
#[test]
fn an_unaware_program_sees_a_logical_screen_and_an_aware_one_the_physical() {
    at(120);
    let gui = unaware((1920, 1080));
    assert_eq!(stretch(&gui), Some(120));
    assert_eq!(gui.screen, (1536, 864));
    assert_eq!(host_screen(&gui), (1920, 1080));
    // The taskbar is 60 physical pixels at 125 % (48 at 100 %, #1816):
    // the work area ends at 1020, logical 816 (the logical taskbar 48,
    // as at 100 %).
    assert_eq!(crate::win32::user::taskbar_height(), 60);
    assert_eq!(crate::win32::user::work_area(&gui), Rect::new(0, 0, 1536, 816));
    assert_eq!(dpi::scale(816, 120), 1020);
    let gui = aware((1920, 1080));
    assert_eq!(stretch(&gui), None);
    assert_eq!(gui.screen, (1920, 1080));
    assert_eq!(crate::win32::user::work_area(&gui), Rect::new(0, 0, 1920, 1020));
    at(144);
    let gui = unaware((1920, 1080));
    assert_eq!(gui.screen, (1280, 720));
    assert_eq!(crate::win32::user::work_area(&gui), Rect::new(0, 0, 1280, 672), "1080 - 72 = 1008 physical");
    // A screen not divisible by the scale: MulDiv's rounding (1366 / 1.25).
    at(120);
    assert_eq!(unaware((1366, 768)).screen, (1093, 614));
    at(96);
    let gui = unaware((1920, 1080));
    assert_eq!((stretch(&gui), gui.screen), (None, (1920, 1080)), "100 %: as it was");
}

#[test]
fn a_program_that_becomes_aware_sees_the_physical_screen() {
    at(120);
    let mut gui = unaware((1920, 1080));
    assert_eq!(gui.screen, (1536, 864));
    gui.ext.get_mut::<ProcessDpi>().set_aware();
    refresh(&mut gui);
    assert_eq!(gui.screen, (1920, 1080));
    // The desktop's screen changes: told the new size, its own view.
    let mut gui = unaware((1920, 1080));
    crate::win32::user::screen_changed(&mut gui, 2560, 1440);
    assert_eq!((gui.screen, host_screen(&gui)), ((2048, 1152), (2560, 1440)));
    at(96);
}

/// The APIs a program asks, through their dispatch: an unaware one at
/// 125 % is told the logical screen and work area, and GetDeviceCaps'
/// DESKTOPHORZRES the physical one; an aware one the physical ones.
#[test]
fn the_screen_apis_answer_an_unaware_program_in_logical_units() {
    use crate::win32::{GuestMemory, ImportName};
    at(120);
    let (ctx, mut memory) = crate::win32::nt6::testing::x64();
    set_host_screen(&mut ctx.shared.borrow_mut().gui, (1920, 1080));
    let user = |memory: &mut dyn GuestMemory, dll: &str, name: &str, args: &[u32]| {
        crate::win32::dispatch_with_memory(&ctx, memory, dll, &ImportName::ByName(name.into()), args, 0).unwrap().value
    };
    let told = |memory: &mut dyn GuestMemory| {
        let dc = user(memory, "USER32.dll", "GetDC", &[0]);
        let _ = user(memory, "USER32.dll", "SystemParametersInfoW", &[0x30, 0, 0x2000, 0]);
        (
            user(memory, "USER32.dll", "GetSystemMetrics", &[0]),
            user(memory, "USER32.dll", "GetSystemMetrics", &[1]),
            user(memory, "GDI32.dll", "GetDeviceCaps", &[dc, 8]),
            user(memory, "GDI32.dll", "GetDeviceCaps", &[dc, 118]),
            memory.read_u32(0x2000 + 12).unwrap_or(0),
        )
    };
    assert_eq!(told(&mut memory), (1536, 864, 1536, 1920, 816), "unaware");
    let _ = crate::win32::nt::call(&ctx, &mut memory, "SetProcessDPIAware", &[]);
    assert_eq!(told(&mut memory), (1920, 1080, 1920, 1920, 1020), "system aware");
    at(96);
}

#[test]
fn input_at_a_physical_point_reaches_the_program_at_its_logical_one() {
    at(120);
    let mut gui = unaware((1920, 1080));
    push_input(&mut gui, RawInput::Button { x: 1000, y: 500, button: 0, down: true });
    push_input(&mut gui, RawInput::Move { x: 1919, y: 1079 });
    push_input(&mut gui, RawInput::Wheel { x: 3, y: 2, delta: 120, horizontal: false });
    let key = RawInput::Key { vk: 0x41, down: true, ch: Some(0x61), origin: None, given: None };
    push_input(&mut gui, key);
    assert_eq!(
        gui.input.iter().copied().collect::<Vec<_>>(),
        vec![
            RawInput::Button { x: 800, y: 400, button: 0, down: true },
            RawInput::Move { x: 1535, y: 863 },
            RawInput::Wheel { x: 2, y: 1, delta: 120, horizontal: false },
            key,
        ]
    );
    // An aware program's are the physical ones.
    let mut gui = aware((1920, 1080));
    push_input(&mut gui, RawInput::Button { x: 1000, y: 500, button: 0, down: true });
    assert_eq!(gui.input.back().copied(), Some(RawInput::Button { x: 1000, y: 500, button: 0, down: true }));
    at(96);
}

fn window(hwnd: u32, x: i32, y: i32, width: i32, height: i32) -> crate::win32::GuestWindow {
    crate::win32::GuestWindow { hwnd, x, y, width, height, visible: true, ..Default::default() }
}

/// The desktop's hit test at a physical point finds the window that is
/// drawn there: a window at logical (100, 100) sized 200 x 100 shows at
/// physical [125, 375) x [125, 250) at 125 %.
#[test]
fn the_window_at_a_physical_point_is_the_one_stretched_there() {
    at(120);
    let mut gui = unaware((1920, 1080));
    gui.windows.push(window(0x10, 100, 100, 200, 100));
    assert_eq!(top_level_at(&gui, 125, 125), Some(0x10));
    assert_eq!(top_level_at(&gui, 124, 125), None);
    assert_eq!(top_level_at(&gui, 374, 249), Some(0x10));
    assert_eq!(top_level_at(&gui, 375, 249), None);
    assert_eq!(top_level_at(&gui, 374, 250), None);
    // The published view (the pointer over a busy program, drags) maps it
    // the same way.
    let view = crate::win32::published::View::of(&gui, false);
    assert_eq!(view.stretch, Some(120));
    assert!(view.contains(125, 125) && view.contains(374, 249));
    assert!(!view.contains(124, 125) && !view.contains(375, 249));
    // An aware program's window is where its rectangle says.
    let mut gui = aware((1920, 1080));
    gui.windows.push(window(0x10, 100, 100, 200, 100));
    assert_eq!(top_level_at(&gui, 299, 199), Some(0x10));
    assert_eq!(top_level_at(&gui, 300, 199), None);
    at(96);
}

#[test]
fn points_and_rectangles_cross_to_the_screen_scaled() {
    at(144);
    let gui = unaware((1920, 1080));
    assert_eq!(host_point(&gui, (100, 51)), (150, 77));
    assert_eq!(program_point(&gui, (150, 77)), (100, 51));
    assert_eq!(host_rect(&gui, Rect::sized(10, 20, 2, 16)), Rect::new(15, 30, 18, 54), "a caret");
    // The physical point a drag is at reaches another unaware program at
    // its own logical point.
    let other = unaware((1920, 1080));
    assert_eq!(program_point(&other, host_point(&gui, (333, 222))), (333, 222));
    at(96);
    assert_eq!(host_point(&gui, (100, 51)), (100, 51), "100 %");
}
