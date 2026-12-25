//! SetDoubleClickTime, SwapMouseButton, SetSysColors and SetClassWord
//! against Windows' answers to `gui2261.c`
//! (testdata/gui2261-windows-x64.txt; x86's the same), as a 32-bit and a
//! 64-bit program call them.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::super::testing::{api, both, c_hex, error_after, gui2261, Sparse, GUI2261};
use crate::win32::{ApiContext, GuestMemory};

const U32: &str = "USER32.dll";
const WINDOW: u32 = 0x30;
const BARE: u32 = 0x34;
const ATOM: u32 = 0xC148;
const INDICES: u32 = 0x2000;
const COLOURS: u32 = 0x2100;
const SM_SWAPBUTTON: u32 = 23;
const COLOR_WINDOW: u32 = 5;
const COLOR_BTNFACE: u32 = 15;

#[test]
fn the_double_click_time_is_what_was_set_up_to_five_seconds() {
    for (ctx, mut m) in both() {
        let mut set = 0;
        for line in GUI2261.lines().filter_map(|l| l.strip_prefix("user SetDoubleClickTime ")) {
            let (asked, windows) = line.split_once(": ").unwrap();
            let (ok, error) = error_after(&ctx, || api(&ctx, &mut m, U32, "SetDoubleClickTime", &[asked.parse().unwrap()]));
            let now = api(&ctx, &mut m, U32, "GetDoubleClickTime", &[]);
            assert_eq!(format!("{ok} error={error} now={now}"), windows, "{asked}");
            set += 1;
        }
        assert_eq!(set, 7);
        // (As it starts, for the tests after this one.)
        api(&ctx, &mut m, U32, "SetDoubleClickTime", &[0]);
        assert_eq!(api(&ctx, &mut m, U32, "GetDoubleClickTime", &[]).to_string(), gui2261("user GetDoubleClickTime at-start"));
    }
}

#[test]
fn swap_mouse_button_answers_what_was_set_before() {
    for (ctx, mut m) in both() {
        assert_eq!(api(&ctx, &mut m, U32, "GetSystemMetrics", &[SM_SWAPBUTTON]).to_string(), gui2261("user swapped at-start"));
        for (case, swap) in [("TRUE", 1), ("TRUE again", 1), ("2", 2), ("FALSE", 0), ("FALSE again", 0)] {
            let before = api(&ctx, &mut m, U32, "SwapMouseButton", &[swap]);
            let metric = api(&ctx, &mut m, U32, "GetSystemMetrics", &[SM_SWAPBUTTON]);
            assert_eq!(format!("{before} metric={metric}"), gui2261(&format!("user SwapMouseButton {case}")), "{case}");
        }
    }
}

fn set_colours(ctx: &ApiContext, m: &mut Sparse, colours: &[(u32, u32)]) -> u32 {
    let _ = m.write_bytes(INDICES, &colours.iter().flat_map(|c| c.0.to_le_bytes()).collect::<Vec<u8>>());
    let _ = m.write_bytes(COLOURS, &colours.iter().flat_map(|c| c.1.to_le_bytes()).collect::<Vec<u8>>());
    api(ctx, m, U32, "SetSysColors", &[colours.len() as u32, INDICES, COLOURS])
}

#[test]
fn set_sys_colors_changes_the_colours_get_sys_color_answers() {
    for (ctx, mut m) in both() {
        let colour = |m: &mut Sparse, index: u32| api(&ctx, m, U32, "GetSysColor", &[index]);
        let ok = set_colours(&ctx, &mut m, &[(COLOR_WINDOW, 0x0012_3456)]);
        assert!(gui2261("user SetSysColors one").starts_with(&format!("{ok} error=0 colour={:06x} ", colour(&mut m, COLOR_WINDOW))));
        // A COLORREF with a high byte is black.
        let ok = set_colours(&ctx, &mut m, &[(COLOR_BTNFACE, 0x0102_0304), (COLOR_WINDOW, 0x00AB_CDEF)]);
        let line = format!("{ok} face={:08x} window={:08x} ", colour(&mut m, COLOR_BTNFACE), colour(&mut m, COLOR_WINDOW));
        assert!(gui2261("user SetSysColors two").starts_with(&line), "{line}");
        assert!(gui2261("user SetSysColors none").starts_with(&format!("{} ", set_colours(&ctx, &mut m, &[]))));
        // An index past the last and a negative one are passed over.
        let ok = set_colours(&ctx, &mut m, &[(31, 0x0011_1111)]);
        assert!(gui2261("user SetSysColors index-31").starts_with(&format!("{ok} error=87 colour={:06x} ", colour(&mut m, 31))));
        assert!(gui2261("user SetSysColors index--1").starts_with(&format!("{} ", set_colours(&ctx, &mut m, &[(u32::MAX, 0x0011_1111)]))));
        let ok = set_colours(&ctx, &mut m, &[(99, 0x0011_1111), (COLOR_WINDOW, 0x0022_2222)]);
        assert_eq!(format!("{ok} error=0 window={:06x}", colour(&mut m, COLOR_WINDOW)), gui2261("user SetSysColors bad-then-good"));
        assert!(gui2261("user GetSysColor out-of-range").starts_with(&format!("31={:06x} 500={:06x} ", colour(&mut m, 31), colour(&mut m, 500))));
    }
}

/// A window of a class with six extra bytes, and one of a class with none.
fn windows(ctx: &ApiContext) {
    let mut shared = ctx.shared.borrow_mut();
    shared.gui.classes.push(crate::win32::GuestClass { name: "gui2261".into(), atom: ATOM, cls_extra: 6, extra: vec![0; 6], ..Default::default() });
    shared.gui.classes.push(crate::win32::GuestClass { name: "gui2261bare".into(), atom: ATOM + 1, ..Default::default() });
    shared.gui.windows.push(crate::win32::GuestWindow { hwnd: WINDOW, class: "gui2261".into(), ..Default::default() });
    shared.gui.windows.push(crate::win32::GuestWindow { hwnd: BARE, class: "gui2261bare".into(), ..Default::default() });
}

#[test]
fn set_class_word_writes_a_word_of_the_class_extra_bytes_and_nothing_else() {
    for (ctx, mut m) in both() {
        windows(&ctx);
        for (case, window, index, word) in [
            ("first", WINDOW, 0i32, 0x1234),
            ("again", WINDOW, 0, 0x5678),
            ("last-whole", WINDOW, 4, 0x9ABC),
            ("half-past", WINDOW, 5, 0x1111),
            ("past", WINDOW, 6, 0x1111),
            ("atom", WINDOW, -32, 0x1111),
            ("minus-2", WINDOW, -2, 0x1111),
            ("minus-8", WINDOW, -8, 0x1111),
            ("null-window", 0, 0, 0x1111),
            ("no-extra", BARE, 0, 0x1111),
        ] {
            let (before, set_error) = error_after(&ctx, || api(&ctx, &mut m, U32, "SetClassWord", &[window, index as u32, word]));
            let (now, get_error) = error_after(&ctx, || api(&ctx, &mut m, U32, "GetClassWord", &[window, index as u32]));
            let line = format!("{} error={set_error} then GetClassWord={} error={get_error}", c_hex(before.into()), c_hex(now.into()));
            assert_eq!(line, gui2261(&format!("user SetClassWord {case} index={index}")), "{case}");
        }
    }
}
