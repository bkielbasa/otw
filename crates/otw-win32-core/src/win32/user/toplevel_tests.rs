//! IsTopLevelWindow (#2198; Windows 11's comctl32 asks it) replayed
//! against Windows' answers to windows-oracle `nat2198.c`'s `toplevel`
//! section (testdata/nat2198-windows.txt, x86 and x64 the same).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::*;
use super::message_tests::Sparse;
use super::screen_tests::{end_process, process_with_window};
use crate::kernel::syscall::{Args, SystemCalls};

const ORACLE: &str = include_str!("../testdata/nat2198-windows.txt");
const WS_OVERLAPPEDWINDOW: u32 = 0x00CF_0000;
const WS_CHILD: u32 = 0x4000_0000;
const WS_POPUP: u32 = 0x8000_0000;
const HWND_MESSAGE: u32 = (-3i32) as u32;

fn make(ctx: &ApiContext, m: &mut Sparse, class: &str, style: u32, parent: u32) -> u32 {
    let params = CreateParams { class: class.into(), style, parent, width: 10, height: 10, ..CreateParams::default() };
    let hwnd = create_window(ctx, m, params);
    assert_ne!(hwnd, 0);
    hwnd
}

fn call(ctx: &ApiContext, m: &mut Sparse, x64: bool, name: &str, args: &[u64]) -> u64 {
    let import = ImportName::ByName(name.into());
    let args = if x64 { Args::new(args.to_vec(), true) } else { Args::narrow(&args.iter().map(|&a| a as u32).collect::<Vec<_>>()) };
    let dll = if name.ends_with("LastError") { "KERNEL32.dll" } else { "USER32.dll" };
    let outcome = SystemCalls::call(ctx, m, dll, &import, &args, 0).unwrap_or_else(|| panic!("{name} not handled"));
    u64::from(outcome.value)
}

#[test]
fn is_top_level_window_answers_as_on_windows() {
    for x64 in [false, true] {
        let class = "OTW_TopLevel2198";
        let (ctx, top) = process_with_window(class, WS_OVERLAPPEDWINDOW, 0, "top");
        ctx.shared.borrow_mut().x64 = x64;
        let mut m = Sparse(Default::default(), crate::win32::tid::first_thread(ctx.shared.borrow().pid));
        let child = make(&ctx, &mut m, class, WS_CHILD, top);
        let owned = make(&ctx, &mut m, class, 0, top);
        let popup = make(&ctx, &mut m, class, WS_POPUP, 0);
        let message = make(&ctx, &mut m, class, 0, HWND_MESSAGE);
        let ask = |m: &mut Sparse, what: &str, hwnd: u32, with_error: bool| {
            call(&ctx, m, x64, "SetLastError", &[0]);
            let value = call(&ctx, m, x64, "IsTopLevelWindow", &[u64::from(hwnd)]);
            let error = call(&ctx, m, x64, "GetLastError", &[]);
            let line = if with_error { format!("toplevel {what}: {value} err {error}") } else { format!("toplevel {what}: {value}") };
            assert!(ORACLE.lines().any(|l| l == line), "not as on Windows: {line} ({}-bit)", if x64 { 64 } else { 32 });
        };
        ask(&mut m, "top", top, true);
        ask(&mut m, "child", child, true);
        ask(&mut m, "owned", owned, false);
        ask(&mut m, "popup", popup, false);
        ask(&mut m, "message-only", message, false);
        ask(&mut m, "desktop", DESKTOP_HWND, false);
        ask(&mut m, "null", 0, true);
        ask(&mut m, "bogus", 0x1234, true);
        call(&ctx, &mut m, x64, "DestroyWindow", &[u64::from(child)]);
        ask(&mut m, "destroyed-child", child, true);
        end_process(&ctx);
    }
}
