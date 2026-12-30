//! `zoom2891.c` (#2891) replayed against what Windows printed
//! (`testdata/zoom2891-windows.txt`: Server 2025 and 2022, x64 and x86
//! alike, run 52649805126): a top-level window maximized, minimized or
//! restored is told with SWP_STATECHANGED in WM_WINDOWPOSCHANGING and in
//! WM_WINDOWPOSCHANGED, IsZoomed and IsIconic answering the new state in
//! both. GDK looks at nothing else to learn that its window is maximized.
//!
//! What is compared of each step: the messages with SWP_STATECHANGED and
//! what IsZoomed and IsIconic say in them, WM_SIZE's, and the state after
//! it. The other flags are not (#2960).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::windowpos_tests::PROGRAM_PROC;
use super::*;
use crate::kernel::pe::ImportName;
use crate::win32::nt6::testing::Sparse;
use crate::win32::x64::{View, WINDOWPOS};
use crate::win32::GuestWindow;
use std::fmt::Write;

const WINDOWS: &str = include_str!("../testdata/zoom2891-windows.txt");
const W: u32 = 0x1_0010;
const OTHER: u32 = 0x1_0020;
const RECT: u32 = 0x2000;
const SCREEN: (i32, i32) = (1024, 768);

/// The probe's window procedure over DefWindowProc.
struct Probe<'a> {
    ctx: &'a ApiContext,
    memory: Sparse,
    out: String,
    log: bool,
    wide: bool,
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
    fn call_guest(&mut self, func: u32, args: &[u32]) -> Option<u32> {
        assert_eq!(func, PROGRAM_PROC);
        let (ctx, hwnd, msg, wparam, lparam) = (self.ctx, args[0], args[1], args[2], args[3]);
        if self.log && hwnd == W && matches!(msg, WM_WINDOWPOSCHANGING | WM_WINDOWPOSCHANGED) {
            let view = View::new(&mut self.memory, &WINDOWPOS, lparam);
            let (after, flags) = (view.get32(&mut self.memory, 1), view.get32(&mut self.memory, 6));
            let what = if msg == WM_WINDOWPOSCHANGING { "changing" } else { "changed" };
            let (zoomed, iconic) = (self.ask("IsZoomed"), self.ask("IsIconic"));
            writeln!(self.out, "  {what} flags={flags:04x} after={} zoomed={zoomed} iconic={iconic}", u32::from(after != 0)).unwrap();
        }
        if self.log && hwnd == W && msg == WM_SIZE {
            writeln!(self.out, "  size {wparam}").unwrap();
        }
        if msg == WM_GETMINMAXINFO && self.wide {
            self.memory.write_u32(lparam + 24, SCREEN.0 as u32 + 300).unwrap();
        }
        Some(def_window_proc(ctx, self, hwnd, msg, wparam, lparam))
    }
}

impl Probe<'_> {
    fn user(&mut self, name: &str, args: &[u32]) -> u32 {
        let ctx = self.ctx;
        crate::win32::dispatch_with_memory(ctx, self, "USER32.dll", &ImportName::ByName(name.into()), args, 0).unwrap_or_else(|| panic!("{name}")).value
    }

    fn ask(&mut self, name: &str) -> u32 {
        u32::from(self.user(name, &[W]) != 0)
    }

    fn step(&mut self, what: &str, name: &str, args: &[u32]) {
        writeln!(self.out, " {what}").unwrap();
        self.log = true;
        self.user(name, args);
        self.log = false;
    }

    fn state(&mut self) {
        let (zoomed, iconic) = (self.ask("IsZoomed"), self.ask("IsIconic"));
        writeln!(self.out, "  now zoomed={zoomed} iconic={iconic}").unwrap();
    }

    fn show(&mut self, cmd: u32) {
        self.step(&format!("ShowWindow {cmd}"), "ShowWindow", &[W, cmd]);
        self.state();
    }

    fn sys(&mut self, cmd: u32) {
        self.step(&format!("WM_SYSCOMMAND {cmd:04x}"), "SendMessageA", &[W, 0x0112, cmd, 0]);
        self.state();
    }

    fn make(&self, hwnd: u32, visible: bool) {
        let mut shared = self.ctx.shared.borrow_mut();
        shared.gui.windows.retain(|w| w.hwnd != hwnd);
        shared.gui.windows.push(GuestWindow { hwnd, title: "w".into(), x: 100, y: 100, width: 400, height: 300, style: 0x00CF_0000, visible, wndproc: PROGRAM_PROC, ..Default::default() });
    }

    fn run(&mut self) {
        self.make(OTHER, true);
        self.make(W, true);
        self.user("SetForegroundWindow", &[W]);
        self.out.push_str("active\n");
        for cmd in [3, 3, 9, 3, 1, 6, 9, 2, 1, 7, 4, 3, 6, 9, 6, 1] {
            self.show(cmd);
        }
        self.out.push_str("syscommand\n");
        for cmd in [0xF030, 0xF120, 0xF020, 0xF120] {
            self.sys(cmd);
        }
        self.out.push_str("behind\n");
        for cmd in [3, 9] {
            self.user("SetForegroundWindow", &[OTHER]);
            self.show(cmd);
        }
        self.out.push_str("placed while maximized\n");
        self.show(3);
        self.step("SetWindowPos moved and sized", "SetWindowPos", &[W, 0, 16, 62, 600, 400, 0x14]);
        self.user("GetWindowRect", &[W, RECT]);
        let rect: [u32; 4] = core::array::from_fn(|i| self.read_u32(RECT + 4 * i as u32).unwrap());
        writeln!(self.out, "  rect as asked: position {} size {}", u32::from(rect[..2] == [16, 62]), u32::from(rect[2..] == [616, 462])).unwrap();
        self.state();
        self.show(9);
        self.out.push_str("never shown\n");
        self.make(W, false);
        self.show(3);
        self.show(9);
        self.out.push_str("wider than the screen\n");
        self.wide = true;
        self.make(W, false);
        for cmd in [1, 3, 9] {
            self.show(cmd);
        }
    }
}

/// The lines compared: of a placement's messages those that say
/// SWP_STATECHANGED, without their other flags.
fn compared(text: &str) -> Vec<String> {
    text.lines()
        .filter_map(|line| {
            let Some((what, rest)) = line.split_once(" flags=") else {
                return Some(line.into());
            };
            let (flags, rest) = rest.split_once(' ').unwrap();
            let (_, state) = rest.split_once(' ').unwrap();
            (u32::from_str_radix(flags, 16).unwrap() & 0x8000 != 0).then(|| format!("{what} {state}"))
        })
        .collect()
}

fn replayed(pointer_size: u32) {
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().gui.screen = SCREEN;
    let mut probe = Probe { ctx: &ctx, memory: Sparse::new(pointer_size), out: String::new(), log: false, wide: false };
    probe.run();
    let (mut ours, windows) = (compared(&probe.out), compared(WINDOWS));
    // (A window maximized before it was ever shown is placed and then
    // shown, its WM_SIZE sent twice; Windows does it in one, #2960.)
    let first = ours.iter().position(|l| l == "never shown").unwrap() + 4;
    assert_eq!(ours[first..first + 2], ["  size 2", "  size 2"], "sent once as on Windows now: compare it as the rest");
    ours.remove(first);
    for (i, (o, w)) in ours.iter().zip(&windows).enumerate() {
        assert_eq!(o, w, "line {} of those compared, {pointer_size}-byte pointers; after {:?}", i + 1, &windows[i.saturating_sub(6)..i]);
    }
    assert_eq!(ours.len(), windows.len());
}

#[test]
fn a_window_maximized_minimized_or_restored_is_told_its_state_changed_32() {
    replayed(4);
}

#[test]
fn a_window_maximized_minimized_or_restored_is_told_its_state_changed_64() {
    replayed(8);
}
