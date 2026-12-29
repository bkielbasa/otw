//! `msg2392.c shell` (#2393) replayed against what Windows printed, as a
//! 32-bit and as a 64-bit program: a desktop a program made takes one
//! top-level window that is not topmost as its shell window and keeps it
//! until it is destroyed.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use crate::kernel::{pe::ImportName, syscall::{Args, SystemCalls}};
use crate::win32::nt6::testing::Sparse;
use crate::win32::user::{WS_CHILD, WS_EX_TOPMOST};
use crate::win32::{kobj, ApiContext, GuestMemory, GuestWindow};

const WINDOWS: &str = include_str!("../testdata/msg2393-shell-windows.txt");
const MARK: u32 = 0x1234;
const NAME: u32 = 0x3000;
const KEEP: u32 = 0x13;

struct Program {
    ctx: ApiContext,
    memory: Sparse,
}

impl Program {
    fn api(&mut self, name: &str, args: &[u32]) -> u32 {
        let args = Args::new(args.iter().map(|&a| u64::from(a)).collect(), self.memory.ptr_size() == 8);
        let outcome = SystemCalls::call(&self.ctx, &mut self.memory, "USER32.dll", &ImportName::ByName(name.into()), &args, 0);
        outcome.unwrap_or_else(|| panic!("{name}")).value
    }

    fn window(&mut self, hwnd: u32, style: u32, ex_style: u32) {
        self.ctx.shared.borrow_mut().gui.windows.push(GuestWindow { hwnd, style, ex_style, width: 50, height: 50, ..Default::default() });
    }

    /// `ret R err E now W` of SetShellWindow(`hwnd`).
    fn set(&mut self, hwnd: u32) -> String {
        let wide = self.memory.ptr_size() == 8;
        self.ctx.set_thread_error(&mut self.memory, wide, MARK);
        let ret = self.api("SetShellWindow", &[hwnd]);
        let error = self.ctx.shared.borrow().last_error;
        let now = match self.api("GetShellWindow", &[]) {
            0 => "none",
            now if now == hwnd => "it",
            _ => "another",
        };
        format!("ret {ret} err {error} now {now}")
    }
}

#[test]
fn a_desktop_takes_one_shell_window_until_it_is_destroyed() {
    for (ptr_size, base) in [(4, 0x70_0000), (8, 0x71_0000)] {
        let ctx = ApiContext::default();
        let pid = kobj::with(|k| k.new_pid(0, false));
        {
            let mut shared = ctx.shared.borrow_mut();
            (shared.pid, shared.x64) = (pid, ptr_size == 8);
        }
        let mut p = Program { ctx, memory: Sparse::new(ptr_size) };
        let (a, b, child, topmost) = (base, base + 2, base + 4, base + 6);
        p.window(a, 0, 0);
        p.window(b, 0, 0);
        p.window(child, WS_CHILD, 0);
        p.window(topmost, 0, WS_EX_TOPMOST);
        // The default desktop's is not a program's to set.
        assert_eq!(p.set(a), "ret 0 err 5 now none");
        p.memory.write_bytes(NAME, format!("desk2393-{ptr_size}\0").as_bytes()).unwrap();
        let desk = p.api("CreateDesktopA", &[NAME, 0, 0, 0, 0x1000_0000, 0]);
        assert_eq!(p.api("SetThreadDesktop", &[desk]), 1);
        assert_eq!(p.api("GetShellWindow", &[]), 0);
        let mut lines = 0;
        for line in WINDOWS.lines().filter(|l| !l.starts_with('#')) {
            let (what, said) = line.strip_prefix("shell SetShellWindow ").unwrap().split_once(": ").unwrap();
            let hwnd = match what {
                "null" => 0,
                "no window" => 0xdeadbe,
                "a child" => child,
                "a topmost" => topmost,
                "a" | "a again" => a,
                _ => b,
            };
            // (The line goes on with the last error and the extended style
            // read after.)
            let got = p.set(hwnd);
            assert!(said.starts_with(&format!("{got} err ")), "{ptr_size}-byte pointers: {what}: {got}, not {said}");
            lines += 1;
        }
        assert_eq!(lines, 7);
        // (`a made topmost: ret 1`, its extended style unchanged, `last in
        // order: a 1`.)
        assert_eq!(p.api("SetWindowPos", &[a, u32::MAX, 0, 0, 0, 0, KEEP]), 1);
        {
            let shared = p.ctx.shared.borrow();
            assert_eq!((shared.gui.windows[0].hwnd, shared.gui.windows[0].ex_style & WS_EX_TOPMOST), (a, 0));
        }
        // (`after a is destroyed: none`, `SetShellWindow b: ret 1`, and
        // SetShellWindowEx.)
        assert_eq!(p.api("DestroyWindow", &[a]), 1);
        // (`order b over a`, then last once it is the shell window, and
        // wherever it is placed.)
        p.window(a, 0, 0);
        assert_eq!(p.api("SetWindowPos", &[b, 0, 0, 0, 0, 0, KEEP]), 1);
        assert_eq!(p.api("GetWindow", &[b, 2]), a);
        assert_eq!(p.set(b), "ret 1 err 4660 now it");
        assert_eq!(p.api("GetWindow", &[b, 2]), 0);
        for after in [0, topmost] {
            assert_eq!(p.api("SetWindowPos", &[b, after, 0, 0, 0, 0, KEEP]), 1);
            assert_eq!(p.api("GetWindow", &[b, 2]), 0, "{ptr_size}-byte pointers: placed after {after:x}");
        }
        assert_eq!((p.api("DestroyWindow", &[a]), p.api("DestroyWindow", &[b])), (1, 1));
        assert_eq!(p.api("GetShellWindow", &[]), 0);
        p.window(a, 0, 0);
        assert_eq!((p.api("SetShellWindowEx", &[a, child]), p.api("GetShellWindow", &[])), (1, a));
        kobj::with(|k| k.end(pid, 0));
    }
}
