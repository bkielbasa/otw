//! GetWindowWord and SetWindowWord against Windows' answers to
//! `gui2366.c`'s `winword` part (testdata/gui2366-windows.txt, #2366), as
//! a 32-bit and as a 64-bit program call them.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::win32::gui2261b_lines::{api, both, c_hex, Sparse};
use crate::win32::gui2366_lines::{starting, windows};
use crate::win32::{ApiContext, GuestWindow};

const U32: &str = "USER32.dll";
const PARENT: u32 = 0x0002_3660;
const WINDOW: u32 = 0x0002_3662;
const MARK: u32 = 0xDEAD_BEEF;
const PROC: u32 = 0x0040_1234;

/// The probe's child window: 12 extra bytes, the ID 0x1234, the user
/// data 0x5678abcd.
fn window(ctx: &ApiContext) {
    let mut shared = ctx.shared.borrow_mut();
    shared.gui.windows.push(GuestWindow { hwnd: PARENT, class: "gui2366_wordparent".into(), width: 200, height: 100, style: 0x8000_0000, wndproc: PROC, ..Default::default() });
    shared.gui.windows.push(GuestWindow {
        hwnd: WINDOW,
        class: "gui2366_word".into(),
        parent: PARENT,
        width: 200,
        height: 100,
        style: 0x4000_0000,
        wndproc: PROC,
        instance: 0x0040_0000,
        id: 0x1234,
        user_data: 0x5678_ABCD,
        extra: vec![0; 12],
        ..Default::default()
    });
}

/// A call with the last error marked first: what it gave and the error.
fn marked(ctx: &ApiContext, m: &mut Sparse, name: &str, args: &[u32]) -> (u32, u32) {
    ctx.shared.borrow_mut().last_error = MARK;
    let value = api(ctx, m, U32, name, args);
    (value, ctx.shared.borrow().last_error)
}

/// The window's value at `index`, whole as the process reads it.
fn whole(ctx: &ApiContext, m: &mut Sparse, index: u32) -> u32 {
    api(ctx, m, U32, if m.1 == 8 { "GetWindowLongPtrA" } else { "GetWindowLongA" }, &[WINDOW, index])
}

/// The probe's line for a negative index, from "GetWindowWord is" on.
fn negative_line(ctx: &ApiContext, m: &mut Sparse, index: i32) -> String {
    let index = index as u32;
    let before = whole(ctx, m, index);
    let (got, get_error) = marked(ctx, m, "GetWindowWord", &[WINDOW, index]);
    let (old, set_error) = marked(ctx, m, "SetWindowWord", &[WINDOW, index, 0xBEEF]);
    let after = whole(ctx, m, index);
    format!(
        "GetWindowWord is the value's low word={} zero={} err={}; SetWindowWord(0xbeef) gave the old low word={} zero={} err={}; after: the value changed={} its low word is 0xbeef={} the rest changed={}; messages: none",
        u32::from(got == before & 0xFFFF),
        u32::from(got == 0),
        c_hex(get_error),
        u32::from(old == before & 0xFFFF),
        u32::from(old == 0),
        c_hex(set_error),
        u32::from(after != before),
        u32::from(after & 0xFFFF == 0xBEEF),
        u32::from(after >> 16 != before >> 16)
    )
}

/// user32's win test set the low word of a 64-bit program's window
/// procedure with SetWindowWord, and DestroyWindow called 0x0045beef.
#[test]
fn the_words_of_the_negative_indexes_are_the_user_datas_and_set_the_styles() {
    for (ctx, mut m) in both() {
        for index in [-4, -6, -8, -12, -16, -20, -21, -3] {
            window(&ctx);
            let kept = windows(&format!("winword {index}"));
            let kept = &kept[kept.find("GetWindowWord is").unwrap()..];
            assert_eq!(negative_line(&ctx, &mut m, index), kept, "{index}, {} bytes a pointer", m.1);
            ctx.shared.borrow_mut().gui.windows.clear();
        }
        window(&ctx);
        api(&ctx, &mut m, U32, "SetWindowWord", &[WINDOW, -4i32 as u32, 0xBEEF]);
        assert_eq!(ctx.shared.borrow().gui.window(WINDOW).unwrap().wndproc, PROC, "the procedure is not written");
    }
}

#[test]
fn a_word_of_the_extra_bytes_is_at_any_offset_that_leaves_two() {
    let mut seen = 0;
    for (ctx, mut m) in both() {
        window(&ctx);
        for kept in starting("winword offset ") {
            let (offset, kept) = kept.split_once(" of 12 extra bytes 11 22 .. cc: ").unwrap();
            let offset: u32 = offset.parse().unwrap();
            for (at, long) in [(0, 0x4433_2211u32), (4, 0x8877_6655), (8, 0xCCBB_AA99)] {
                api(&ctx, &mut m, U32, "SetWindowLongA", &[WINDOW, at, long]);
            }
            let (got, get_error) = marked(&ctx, &mut m, "GetWindowWord", &[WINDOW, offset]);
            let (old, set_error) = marked(&ctx, &mut m, "SetWindowWord", &[WINDOW, offset, 0xBEEF]);
            let longs: Vec<String> = [0, 4, 8].iter().map(|&at| c_hex(api(&ctx, &mut m, U32, "GetWindowLongA", &[WINDOW, at]))).collect();
            let line = format!("GetWindowWord={} err={}; SetWindowWord(0xbeef)={} err={}; then the longs at 0, 4, 8: {}", c_hex(got), c_hex(get_error), c_hex(old), c_hex(set_error), longs.join(" "));
            assert_eq!(line, kept, "offset {offset}, {} bytes a pointer", m.1);
            seen += 1;
        }
    }
    assert_eq!(seen, 20);
}

#[test]
fn a_handle_that_is_no_window_has_no_words_and_leaves_the_last_error() {
    for (ctx, mut m) in both() {
        let (got, error) = marked(&ctx, &mut m, "GetWindowWord", &[0x00AB_CDE0, 0]);
        assert_eq!(format!("GetWindowWord={} err={}", c_hex(got), c_hex(error)), starting("winword no window: ").next().unwrap());
        let (old, error) = marked(&ctx, &mut m, "SetWindowWord", &[0x00AB_CDE0, 0, 1]);
        assert_eq!(format!("SetWindowWord={} err={}", c_hex(old), c_hex(error)), starting("winword no window: ").nth(1).unwrap());
    }
}
