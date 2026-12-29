//! `msg2392.c threads` (#2392) replayed call for call against what Windows
//! printed, as a 32-bit and as a 64-bit program: a thread cannot destroy
//! another thread's window, nor the desktop, and no hook hears of it;
//! DispatchMessage calls another thread's window procedure, but not with a
//! message that carries a pointer, and fails for a window that is gone.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::*;
use crate::kernel::{pe::ImportName, syscall::{Args, SystemCalls}};
use crate::win32::nt6::testing::Sparse;
use crate::win32::GuestWindow;

const WINDOWS: &str = include_str!("../testdata/msg2392-threads-windows.txt");
const PROC: u32 = 0x40_9000;
const HOOK: u32 = 0x40_A000;
const MARK: u32 = 0x1234;
const MSG: u32 = 0x5000;
const WM_ASK: u32 = 0x407;
const MAIN: u32 = 1;
const OTHER: u32 = 2;
const MINE: u32 = 0x200;
const TOP: u32 = 0x210;
const CHILD: u32 = 0x220;
const POPUP: u32 = 0x230;
const CONTROL: u32 = 0x240;
const GONE: u32 = 0xDEAD0;

struct Probe<'a> {
    ctx: &'a ApiContext,
    memory: Sparse,
    trail: String,
    hooked: u32,
}

impl GuestMemory for Probe<'_> {
    fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
        self.memory.read_bytes(va, len)
    }
    fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
        self.memory.write_bytes(va, bytes)
    }
    fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
        self.memory.write_u32(va, value)
    }
    fn ptr_size(&self) -> u32 {
        self.memory.ptr_size()
    }
    fn current_thread(&self) -> u32 {
        MAIN
    }
    fn call_guest(&mut self, func: u32, args: &[u32]) -> Option<u32> {
        if func == HOOK {
            self.hooked += u32::from(args[0] == HCBT_DESTROYWND);
            return Some(0);
        }
        assert_eq!(func, PROC);
        self.trail.push_str(&format!(" {:04x}@main", args[1]));
        if args[1] == WM_ASK {
            return Some(77);
        }
        let ctx = self.ctx;
        Some(def_window_proc(ctx, self, args[0], args[1], args[2], args[3]))
    }
}

impl Probe<'_> {
    fn api(&mut self, name: &str, args: &[u32]) -> u32 {
        let (ctx, import) = (self.ctx, ImportName::ByName(name.into()));
        let outcome = if self.memory.ptr_size() == 8 {
            SystemCalls::call(ctx, self, "USER32.dll", &import, &Args::new(args.iter().map(|&a| u64::from(a)).collect(), true), 0)
        } else {
            crate::win32::dispatch_with_memory(ctx, self, "USER32.dll", &import, args, 0)
        };
        outcome.unwrap_or_else(|| panic!("{name}")).value
    }

    /// `ret R err E` of a call made with the probe's last error.
    fn answer(&mut self, name: &str, args: &[u32]) -> String {
        let (ctx, wide) = (self.ctx, self.memory.ptr_size() == 8);
        ctx.set_thread_error(self, wide, MARK);
        self.trail.clear();
        self.hooked = 0;
        let ret = self.api(name, args);
        format!("ret {ret} err {}", ctx.shared.borrow().last_error)
    }

    fn window(&mut self, hwnd: u32, thread: u32, parent: u32, owner: u32) {
        let style = if parent != 0 { WS_CHILD } else { WS_POPUP };
        self.ctx.shared.borrow_mut().gui.windows.push(GuestWindow { hwnd, thread, parent, owner, style, wndproc: PROC, width: 10, height: 10, ..Default::default() });
    }

    /// One of the probe's lines, by what stands before its colon.
    fn line(&mut self, head: &str) -> String {
        let (name, what) = head.split_once(' ').unwrap();
        let (who, message) = what.rsplit_once(' ').unwrap_or((what, ""));
        let hwnd = match if name.starts_with("Dispatch") { who } else { what } {
            "its" | "its top" | "WM_CLOSE" | "WM_QUIT" => TOP,
            "its child" => CHILD,
            "its popup I own" => POPUP,
            "its child in mine" => CONTROL,
            "my" => MINE,
            "desktop" => DESKTOP_HWND,
            "gone" => GONE,
            "null" => 0,
            other => panic!("{other}"),
        };
        match name {
            "DestroyWindow" => {
                let said = self.answer(name, &[hwnd]);
                let (hooked, trail) = (self.hooked, self.trail.clone());
                let window = self.api("IsWindow", &[hwnd]);
                format!("{said} window {window} hooked {hooked} msgs{trail}")
            }
            "DefWindowProcA" => {
                let said = self.answer(name, &[hwnd, WM_CLOSE, 0, 0]);
                let trail = self.trail.clone();
                format!("{said} window {} msgs{trail}", self.api("IsWindow", &[hwnd]))
            }
            "PostMessageA" => self.answer(name, &[hwnd, 0x12, 0, 0]),
            _ => {
                let id = match message {
                    "WM_ASK" => WM_ASK,
                    "WM_GETTEXT" => WM_GETTEXT,
                    "WM_TIMER" => WM_TIMER,
                    other => panic!("{other}"),
                };
                let step = self.memory.ptr_size();
                for (at, value) in [(0, hwnd), (step, id), (step * 2, 0), (step * 3, 0)] {
                    self.memory.write_u32(MSG + at, value).unwrap();
                }
                let said = self.answer(name, &[MSG]);
                format!("{said} msgs{}", self.trail)
            }
        }
    }
}

#[test]
fn another_threads_window_is_not_destroyed_and_gets_no_pointer_dispatched() {
    let lines: Vec<(&str, &str)> = WINDOWS.lines().filter(|l| !l.starts_with('#')).map(|l| l.strip_prefix("threads ").unwrap().split_once(": ").unwrap()).collect();
    assert_eq!(lines.len(), 19);
    for ptr_size in [4, 8] {
        let ctx = ApiContext::default();
        {
            let mut shared = ctx.shared.borrow_mut();
            (shared.x64, shared.main_thread, shared.gui.screen) = (ptr_size == 8, MAIN, (1024, 768));
        }
        let mut p = Probe { ctx: &ctx, memory: Sparse::new(ptr_size), trail: String::new(), hooked: 0 };
        p.window(MINE, MAIN, 0, 0);
        p.window(TOP, OTHER, 0, 0);
        p.window(CHILD, OTHER, TOP, 0);
        p.window(POPUP, OTHER, 0, MINE);
        p.window(CONTROL, OTHER, MINE, 0);
        assert_ne!(p.api("SetWindowsHookExA", &[5, HOOK, 0, MAIN]), 0);
        for (head, said) in &lines {
            assert_eq!(&p.line(head), said, "{ptr_size}-byte pointers: {head}");
        }
        // Its own it destroys, and the other thread's window inside with it.
        assert_eq!(p.api("DestroyWindow", &[MINE]), 1);
        assert_eq!((p.hooked, p.api("IsWindow", &[MINE]), p.api("IsWindow", &[TOP])), (1, 0, 1));
    }
}
