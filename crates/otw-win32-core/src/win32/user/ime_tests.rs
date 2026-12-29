//! ImmGetDefaultIMEWnd (#2647), held against what Windows answered
//! (`scripts/windows-oracle/monitordc2697.c`, run 52501370929): the
//! probe's windows are made here as records and asked about in both
//! widths.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::kernel::{pe::ImportName, syscall::{Args, SystemCalls}};
use crate::win32::nt6::testing::Sparse;
use crate::win32::{ApiContext, GuestWindow};

const MEASURED: &str = include_str!("../testdata/monitordc2697-windows.txt");
const OF: u32 = 0x1_0000;

fn window(ctx: &ApiContext, hwnd: u32, parent: u32, thread: u32) {
    let style = if parent != 0 && parent != HWND_MESSAGE { WS_CHILD } else { 0 };
    ctx.shared.borrow_mut().gui.windows.push(GuestWindow { hwnd, parent, thread, style, class: "Static".into(), ..GuestWindow::default() });
}

fn ask(ctx: &ApiContext, x64: bool, hwnd: u32) -> u32 {
    let mut memory = Sparse::new(if x64 { 8 } else { 4 });
    let args = Args::new(vec![u64::from(hwnd)], x64);
    SystemCalls::call(ctx, &mut memory, "IMM32.dll", &ImportName::ByName("ImmGetDefaultIMEWnd".into()), &args, 0).unwrap().value
}

/// Whether the probe's line `ime <what>` says a window, and the error it
/// left.
fn measured(what: &str) -> (bool, u32) {
    let line = MEASURED.lines().find_map(|l| l.strip_prefix("ime ")?.strip_prefix(what)?.strip_prefix(" -> ")).unwrap_or_else(|| panic!("no line {what}"));
    let error = line.split_whitespace().find_map(|w| w.strip_prefix("error=")).unwrap().parse().unwrap();
    (line.starts_with('1'), error)
}

fn check(ctx: &ApiContext, x64: bool, what: &str, hwnd: u32) -> u32 {
    ctx.shared.borrow_mut().last_error = 0;
    let ime = ask(ctx, x64, hwnd);
    // (The probe's 0xDEADBEEF: left alone.)
    let error = match ctx.shared.borrow().last_error {
        0 => 0xDEAD_BEEF,
        set => set,
    };
    assert_eq!((ime != 0, error), measured(what), "{what}, x64 {x64}");
    ime
}

#[test]
fn each_thread_with_a_window_has_one_hidden_ime_window() {
    for x64 in [false, true] {
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().x64 = x64;
        ctx.shared.borrow_mut().main_thread = 1;
        ensure_builtin_classes(&ctx);
        check(&ctx, x64, "NULL before any window", 0);
        let (a, b, child, message) = (OF, OF + 2, OF + 4, OF + 6);
        window(&ctx, a, 0, 0);
        let first = check(&ctx, x64, "hidden window", a);
        window(&ctx, b, 0, 0);
        window(&ctx, child, a, 0);
        window(&ctx, message, HWND_MESSAGE, 0);
        for (what, hwnd) in [
            ("window without the focus", b),
            ("child window", child),
            ("message-only window", message),
            ("the IME window itself", first),
        ] {
            assert_eq!(check(&ctx, x64, what, hwnd), first, "{what}");
        }
        check(&ctx, x64, "a handle that is no window", 0x7ffe);
        check(&ctx, x64, "the desktop window", DESKTOP_HWND);
        {
            let shared = ctx.shared.borrow();
            let ime = shared.gui.window(first).unwrap();
            assert_eq!((ime.class.as_str(), ime.title.as_str()), ("IME", "Default IME"));
            assert_eq!((ime.style, ime.ex_style, ime.owner, ime.parent), (0x8C00_0000, 0, a, 0));
            assert!(!ime.visible && ime.disabled);
            assert_eq!((ime.x, ime.y, ime.width, ime.height), (0, 0, 0, 0));
        }
        // Another thread's window: that thread's own.
        window(&ctx, OF + 8, 0, 2);
        let others = check(&ctx, x64, "another thread's window", OF + 8);
        assert_ne!(others, first);
        assert_eq!(ask(&ctx, x64, OF + 8), others);
        // Its first window gone, it stays for the others; with the last
        // one it goes.
        testing_destroy_window_record(&ctx, a);
        assert_eq!(ask(&ctx, x64, b), first);
        assert_eq!(ctx.shared.borrow().gui.window(first).unwrap().owner, b);
        for hwnd in [child, message, b] {
            testing_destroy_window_record(&ctx, hwnd);
        }
        assert!(!is_window(&ctx, first), "kept after the windows");
        assert!(is_window(&ctx, others), "the other thread's stays");
        check(&ctx, x64, "a destroyed window", a);
    }
}
