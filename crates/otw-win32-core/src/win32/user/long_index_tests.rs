//! Get/SetWindowLong of the pointer-sized window values and
//! PeekMessage's (HWND)1 against Windows' answers to `gui2261b.c`'s
//! `winlong` and `peekfilter` parts (testdata/gui2261b-windows.txt).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::{no_word, pointer_only};
use crate::win32::gui2261b_lines::{api, both, c_hex, windows, windows_for, Sparse};
use crate::win32::user::{fetch_filtered, post, MessageFilter};
use crate::win32::{ApiContext, GuestMemory, GuestMessage, GuestWindow};

const U32: &str = "USER32.dll";
const WINDOW: u32 = 0x0002_2610;
const MARK: u32 = 0xDEAD_BEEF;
const PROC: u32 = 0x0040_1000;
const INSTANCE: u32 = 0x0040_0000;

fn window(ctx: &ApiContext) {
    let mut shared = ctx.shared.borrow_mut();
    shared.gui.windows.push(GuestWindow { hwnd: WINDOW, class: "gui2261b".into(), width: 200, height: 100, style: 0x8000_0000, wndproc: PROC, instance: INSTANCE, ..Default::default() });
}

/// The probe's line for `index`: Get and SetWindowLong (A or W) with
/// 0x12345678, and whether the value changed.
fn line(ctx: &ApiContext, m: &mut Sparse, index: i32, wide: bool) -> String {
    let (get, set, whole) = if wide { ("GetWindowLongW", "SetWindowLongW", "GetWindowLongPtrW") } else { ("GetWindowLongA", "SetWindowLongA", "GetWindowLongPtrA") };
    let whole = if m.1 == 8 { whole } else { get };
    let index = index as u32;
    let before = api(ctx, m, U32, whole, &[WINDOW, index]);
    ctx.shared.borrow_mut().last_error = MARK;
    let got = api(ctx, m, U32, get, &[WINDOW, index]);
    let get_error = ctx.shared.borrow().last_error;
    ctx.shared.borrow_mut().last_error = MARK;
    let old = api(ctx, m, U32, set, &[WINDOW, index, 0x1234_5678]);
    let set_error = ctx.shared.borrow().last_error;
    let after = api(ctx, m, U32, whole, &[WINDOW, index]);
    format!(
        "GetWindowLong is the value's low half={} zero={} err={}; SetWindowLong gave the old low half={} zero={} err={} changed={}",
        u32::from(got == before),
        u32::from(got == 0),
        c_hex(get_error),
        u32::from(old == before),
        u32::from(old == 0),
        c_hex(set_error),
        u32::from(after != before)
    )
}

/// user32's win test set a window procedure of 0xDEADBEEF with
/// SetWindowLongA in a 64-bit program, and OTW called it.
#[test]
fn a_64_bit_programs_set_window_long_refuses_the_pointer_values() {
    let [_, (ctx, mut m)] = both();
    window(&ctx);
    assert_eq!(line(&ctx, &mut m, -4, false), windows("winlong GWLP_WNDPROC A"));
    assert_eq!(line(&ctx, &mut m, -6, true), windows("winlong GWLP_HINSTANCE W"));
    assert_eq!(ctx.shared.borrow().gui.window(WINDOW).unwrap().wndproc, PROC, "not called at 0x12345678");
    // The user data is a long to them too.
    assert_eq!(line(&ctx, &mut m, -21, false), windows("winlong GWLP_USERDATA A"));
    // A 32-bit program's reads and sets them.
    let [(ctx, mut m), _] = both();
    window(&ctx);
    assert_eq!(line(&ctx, &mut m, -6, false), windows_for(4, "winlong GWLP_HINSTANCE A"));
    assert!(pointer_only(-8i32 as u32) && !pointer_only(-21i32 as u32) && !pointer_only(-16i32 as u32) && !pointer_only(0));
}

#[test]
fn get_window_word_has_no_procedure_or_parent() {
    for (ctx, mut m) in both() {
        window(&ctx);
        for (index, name) in [(-4i32, "GWLP_WNDPROC"), (-8, "GWLP_HWNDPARENT")] {
            ctx.shared.borrow_mut().last_error = MARK;
            let word = api(&ctx, &mut m, U32, "GetWindowWord", &[WINDOW, index as u32]);
            assert_eq!(format!("zero={} err={:#x}", u32::from(word == 0), ctx.shared.borrow().last_error), windows(&format!("winlong GetWindowWord {name}")));
        }
        assert!(no_word(-4i32 as u32) && !no_word(-6i32 as u32) && !no_word(-12i32 as u32));
    }
}

/// user32's msg test waited without end in GetMessage((HWND)1): it is
/// (HWND)-1, the thread's own messages.
#[test]
fn a_window_filter_of_one_is_the_threads_own_messages() {
    for filter in [u32::MAX, 1] {
        let (ctx, mut m) = crate::win32::nt6::testing::x86();
        window(&ctx);
        let thread = m.current_thread();
        let peek = |m: &mut Sparse| {
            ctx.shared.borrow_mut().last_error = MARK;
            let got = fetch_filtered(&ctx, m, MessageFilter { hwnd: filter, min: 0, max: 0 }, crate::win32::user::QS_ALL_KINDS, true, false);
            (got, ctx.shared.borrow().last_error)
        };
        ctx.shared.borrow_mut().gui.thread_posted.push_back((thread, GuestMessage { hwnd: 0, message: 0x401, wparam: 0, lparam: 0 }));
        post(&ctx, WINDOW, 0x402, 0, 0);
        let (got, error) = peek(&mut m);
        let got = got.expect("the thread's message");
        let line = format!("ok=1 message={:#x} for={} err={error:#x}", got.message, if got.hwnd == 0 { "NULL" } else { "the window" });
        assert_eq!(line, windows(&format!("peekfilter {filter:#x}, a thread message and a window's waiting")));
        // The window's alone: nothing.
        let (got, error) = peek(&mut m);
        assert_eq!(format!("ok={} message=0 err={error:#x}", u32::from(got.is_some())), windows(&format!("peekfilter {filter:#x}, a window's message alone waiting")));
    }
}
