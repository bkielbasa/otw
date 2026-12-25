//! RegisterSuspendResumeNotification, UnregisterSuspendResumeNotification
//! and RegisterPointerDeviceNotifications (`win32::powernotify`, #2132)
//! replayed against Windows' answers to windows-oracle `vsc2132.c`
//! (testdata/vsc2132-windows.txt's `suspend` lines, round b's `suspend b`
//! and `pointer b` lines; x86 and x64 the same), for 32- and 64-bit
//! programs.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::*;
use super::message_tests::Sparse;
use super::screen_tests::{end_process, process_with_window};
use crate::kernel::syscall::{Args, SystemCalls};

const ORACLE: &str = include_str!("../testdata/vsc2132-windows.txt");
const ORACLE_B: &str = include_str!("../testdata/vsc2132b-windows.txt");
const WS_OVERLAPPEDWINDOW: u32 = 0x00CF_0000;
const WS_CHILD: u32 = 0x4000_0000;
const HWND_MESSAGE: u32 = (-3i32) as u32;
const PARAMS: u32 = 0x6000;

struct Caller<'a> {
    ctx: &'a ApiContext,
    m: Sparse,
    x64: bool,
}

impl Caller<'_> {
    fn raw(&mut self, dll: &str, name: &str, args: &[u64]) -> u64 {
        let import = ImportName::ByName(name.into());
        let outcome = SystemCalls::call(self.ctx, &mut self.m, dll, &import, &Args::new(args.to_vec(), self.x64), 0).unwrap_or_else(|| panic!("{name} not handled"));
        let value = outcome.wide.unwrap_or(u64::from(outcome.value));
        if self.x64 { value } else { value & 0xFFFF_FFFF }
    }

    /// `name`'s result and the last error after it (0 before, as the
    /// probe's SetLastError(0)).
    fn call(&mut self, name: &str, args: &[u64]) -> (u64, u32) {
        self.raw("KERNEL32.dll", "SetLastError", &[0]);
        let value = self.raw("USER32.dll", name, args);
        (value, self.raw("KERNEL32.dll", "GetLastError", &[]) as u32)
    }

    fn register(&mut self, recipient: u64, flags: u64) -> (String, u32) {
        let (handle, error) = self.call("RegisterSuspendResumeNotification", &[recipient, flags]);
        let shape = match handle {
            0 => "null".to_string(),
            h if h % 8 == 0 => "pointer (8-aligned)".to_string(),
            h => format!("{h:#x}"),
        };
        (shape, error)
    }

    fn handle(&mut self, recipient: u64, flags: u64) -> u64 {
        self.call("RegisterSuspendResumeNotification", &[recipient, flags]).0
    }

    fn unregister(&mut self, handle: u64) -> String {
        let (r, e) = self.call("UnregisterSuspendResumeNotification", &[handle]);
        format!("ret {r} err {e}")
    }
}

fn make(ctx: &ApiContext, m: &mut Sparse, class: &str, style: u32, parent: u32) -> u32 {
    let params = CreateParams { class: class.into(), style, parent, width: 10, height: 10, ..CreateParams::default() };
    let hwnd = create_window(ctx, m, params);
    assert_ne!(hwnd, 0);
    hwnd
}

fn check(lines: &[String], oracle: &str) {
    for line in lines {
        assert!(oracle.lines().any(|l| l == line), "not as on Windows: {line}");
    }
}

#[test]
fn suspend_resume_notifications_register_and_unregister_as_on_windows() {
    for x64 in [false, true] {
        let class = "OTW_Suspend2132";
        let (ctx, top) = process_with_window(class, WS_OVERLAPPEDWINDOW, 0, "top");
        ctx.shared.borrow_mut().x64 = x64;
        let m = Sparse(Default::default(), crate::win32::tid::first_thread(ctx.shared.borrow().pid));
        let mut c = Caller { ctx: &ctx, m, x64 };
        let child = make(&ctx, &mut c.m, class, WS_CHILD, top);
        let message_only = make(&ctx, &mut c.m, class, 0, HWND_MESSAGE);
        let mut ours = Vec::new();
        let desktop = u64::from(DESKTOP_HWND);
        for (what, recipient) in [("top-level window", u64::from(top)), ("child window", u64::from(child)), ("message-only window", u64::from(message_only)), ("null window", 0), ("made-up window", 0x1234_5678), ("desktop window", desktop)] {
            let (shape, error) = c.register(recipient, 0);
            ours.push(format!("suspend register {what} flags 0: {shape} err {error}"));
            let h = c.handle(recipient, 0);
            ours.push(format!("suspend unregister it: {}", c.unregister(h)));
            ours.push(format!("suspend unregister it again: {}", c.unregister(h)));
        }
        for (what, flags) in [("window as service flags 1", 1), ("window flags 3 flags 3", 3), ("window flags 4 flags 4", 4)] {
            let (shape, error) = c.register(u64::from(top), flags);
            ours.push(format!("suspend register {what}: {shape} err {error}"));
        }
        check(&ours, ORACLE);
        // Round b: a callback's subscription, the same window twice, and
        // the power setting notifications' handles apart.
        let mut ours = Vec::new();
        c.m.write_bytes(PARAMS, &[0x11; 16]).unwrap();
        let (shape, error) = c.register(u64::from(PARAMS), 2);
        ours.push(format!("suspend b register callback: {shape} err {error}"));
        let h = c.handle(u64::from(PARAMS), 2);
        ours.push(format!("suspend b unregister it: {}", c.unregister(h)));
        ours.push(format!("suspend b unregister it again: {}", c.unregister(h)));
        c.m.write_bytes(PARAMS, &[0; 16]).unwrap();
        let (shape, error) = c.register(u64::from(PARAMS), 2);
        ours.push(format!("suspend b register a null callback: {shape} err {error}"));
        let (h1, h2) = (c.handle(u64::from(top), 0), c.handle(u64::from(top), 0));
        let shape = |h: u64| if h != 0 && h % 8 == 0 { "pointer (8-aligned)" } else { "not a pointer" };
        ours.push(format!("suspend b register the same window twice: {} {}, the same {}", shape(h1), shape(h2), if h1 == h2 { "yes" } else { "no" }));
        ours.push(format!("suspend b unregister null: {}", c.unregister(0)));
        c.m.write_bytes(PARAMS, &[0x59, 0x9A, 0x3E, 0x5D, 0xD5, 0xE9, 0x00, 0x4B, 0xA6, 0xBD, 0xFF, 0x34, 0xFF, 0x51, 0x65, 0x48]).unwrap();
        let (power, _) = c.call("RegisterPowerSettingNotification", &[u64::from(top), u64::from(PARAMS), 0]);
        assert_ne!(power, 0);
        ours.push(format!("suspend b unregister a power setting notification: {}", c.unregister(power)));
        let (r, e) = c.call("UnregisterPowerSettingNotification", &[power]);
        ours.push(format!("suspend b then the power setting one itself: ret {r} err {e}"));
        let h = c.handle(u64::from(top), 0);
        let (r, _) = c.call("UnregisterPowerSettingNotification", &[h]);
        // (Windows: ERROR_INVALID_PARAMETER; OTW's power setting
        // notifications say ERROR_INVALID_HANDLE of a handle not theirs.)
        assert_eq!(r, 0);
        ours.push(format!("suspend b then the suspend one itself: {}", c.unregister(h)));
        let gone = make(&ctx, &mut c.m, class, WS_OVERLAPPEDWINDOW, 0);
        let h = c.handle(u64::from(gone), 0);
        c.call("DestroyWindow", &[u64::from(gone)]);
        ours.push(format!("suspend b unregister after its window was destroyed: {}", c.unregister(h)));
        check(&ours, ORACLE_B);
        assert!(ORACLE_B.lines().any(|l| l == "suspend b power setting unregister of a suspend one: ret 0 err 87"));
        end_process(&ctx);
    }
}

#[test]
fn pointer_device_notifications_take_the_processs_own_windows_as_on_windows() {
    for x64 in [false, true] {
        let class = "OTW_Pointer2132";
        let (ctx, top) = process_with_window(class, WS_OVERLAPPEDWINDOW, 0, "top");
        let (other, theirs) = process_with_window("OTW_Pointer2132Other", WS_OVERLAPPEDWINDOW, 0, "other");
        crate::win32::xmsg::take(&other);
        ctx.shared.borrow_mut().x64 = x64;
        let m = Sparse(Default::default(), crate::win32::tid::first_thread(ctx.shared.borrow().pid));
        let mut c = Caller { ctx: &ctx, m, x64 };
        let child = make(&ctx, &mut c.m, class, WS_CHILD, top);
        let message_only = make(&ctx, &mut c.m, class, 0, HWND_MESSAGE);
        let gone = make(&ctx, &mut c.m, class, WS_OVERLAPPEDWINDOW, 0);
        c.call("DestroyWindow", &[u64::from(gone)]);
        let cases: [(&str, u32, u64); 11] = [
            ("top-level window", top, 0),
            ("top-level window again", top, 0),
            ("top-level window range", top, 1),
            ("child window", child, 0),
            ("message-only window", message_only, 0),
            ("null window", 0, 0),
            ("made-up window", 0x1234_5678, 0),
            ("desktop window", DESKTOP_HWND, 0),
            ("range 2", top, 2),
            ("another process's window", theirs, 0),
            ("a destroyed window", gone, 0),
        ];
        let mut ours = Vec::new();
        for (what, hwnd, range) in cases {
            let (r, e) = c.call("RegisterPointerDeviceNotifications", &[u64::from(hwnd), range]);
            ours.push(format!("pointer b register {what}: ret {r} err {e}"));
        }
        check(&ours, ORACLE_B);
        end_process(&other);
        end_process(&ctx);
    }
}
