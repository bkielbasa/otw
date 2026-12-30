//! `vis2303.c` (#2303, #2330) replayed step for step against what Windows
//! printed (`testdata/vis2303-windows.txt`: Server 2025 and 2022, x64 and
//! x86 alike, run 51860926788), as a 32-bit and as a 64-bit program: when
//! a window's style has WS_VISIBLE and what IsWindowVisible says, in each
//! message that has to do with showing and after each call. A window made
//! with WS_VISIBLE has the bit from its first WM_WINDOWPOSCHANGED on (a
//! child of a window not shown: after WM_SHOWWINDOW); ShowWindow,
//! SetWindowPos's SWP_SHOWWINDOW and SWP_HIDEWINDOW, WM_SETREDRAW
//! (DefWindowProc's) and SetWindowLong(GWL_STYLE) give and take it, each
//! with its own messages or none.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::*;
use crate::kernel::{pe::ImportName, syscall::{Args, SystemCalls}};
use crate::win32::nt6::testing::Sparse;
use crate::win32::x64::{View, CREATESTRUCT, WINDOWPOS, WNDCLASS};

const WINDOWS: &str = include_str!("../testdata/vis2303-windows.txt");
const PROC: u32 = 0x40_9000;
const CLASS: u32 = 0x3000;
const NAME: u32 = 0x3100;

const SW_HIDE: u32 = 0;
const SW_SHOWNORMAL: u32 = 1;
const SW_SHOWNOACTIVATE: u32 = 4;
const SW_SHOW: u32 = 5;
const SW_SHOWNA: u32 = 8;
const SWP_SHOWWINDOW: u32 = 0x40;
const SWP_HIDEWINDOW: u32 = 0x80;
const WS_OVERLAPPEDWINDOW: u32 = 0x00CF_0000;

/// The probe as a program: its window procedure prints the messages
/// that have to do with showing and hands every message to
/// DefWindowProc.
struct Probe<'a> {
    ctx: &'a ApiContext,
    memory: Sparse,
    out: Vec<String>,
    quiet: bool,
    named: Vec<(&'static str, u32)>,
    making: Option<&'static str>,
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
        assert_eq!(func, PROC);
        let (hwnd, msg, wparam, lparam) = (args[0], args[1], args[2], args[3]);
        if !self.quiet {
            if let Some(text) = self.message(msg, wparam, lparam) {
                self.line(hwnd, &text);
            }
        }
        let ctx = self.ctx;
        Some(def_window_proc(ctx, self, hwnd, msg, wparam, lparam))
    }
}

impl Probe<'_> {
    fn api(&mut self, name: &str, args: &[u32]) -> u32 {
        let ctx = self.ctx;
        let import = ImportName::ByName(name.into());
        let outcome = if self.memory.ptr_size() == 8 {
            let wide = args.iter().map(|&a| u64::from(a)).collect();
            SystemCalls::call(ctx, self, "USER32.dll", &import, &Args::new(wide, true), 0)
        } else {
            crate::win32::dispatch_with_memory(ctx, self, "USER32.dll", &import, args, 0)
        };
        outcome.unwrap_or_else(|| panic!("{name}")).value
    }

    /// The probe's text for a message it prints.
    fn message(&mut self, msg: u32, wparam: u32, lparam: u32) -> Option<String> {
        let created = |probe: &mut Self| View::new(&probe.memory, &CREATESTRUCT, lparam).get32(probe, 8);
        let flags = |probe: &mut Self| View::new(&probe.memory, &WINDOWPOS, lparam).get32(probe, 6);
        let styles = |probe: &mut Self| (probe.memory.read_u32(lparam).unwrap(), probe.memory.read_u32(lparam + 4).unwrap());
        Some(match msg {
            WM_NCCREATE => format!("WM_NCCREATE cs={:08x}", created(self)),
            WM_CREATE => format!("WM_CREATE cs={:08x}", created(self)),
            WM_SIZE => format!("WM_SIZE {wparam}"),
            WM_MOVE => "WM_MOVE".into(),
            WM_SHOWWINDOW => format!("WM_SHOWWINDOW {wparam} {lparam}"),
            WM_WINDOWPOSCHANGING => format!("WM_WINDOWPOSCHANGING flags={:04x}", flags(self)),
            WM_WINDOWPOSCHANGED => format!("WM_WINDOWPOSCHANGED flags={:04x}", flags(self)),
            WM_STYLECHANGING | WM_STYLECHANGED => {
                let (old, new) = styles(self);
                let name = if msg == WM_STYLECHANGING { "WM_STYLECHANGING" } else { "WM_STYLECHANGED" };
                format!("{name} {} old={old:08x} new={new:08x}", wparam as i32)
            }
            WM_SETREDRAW => format!("WM_SETREDRAW {wparam}"),
            WM_DESTROY => "WM_DESTROY".into(),
            WM_NCDESTROY => "WM_NCDESTROY".into(),
            _ => return None,
        })
    }

    fn name_of(&self, hwnd: u32) -> &'static str {
        self.named.iter().find(|(_, w)| *w == hwnd).map_or("?", |(n, _)| n)
    }

    fn name(&mut self, hwnd: u32, name: &'static str) {
        self.forget(name);
        self.named.push((name, hwnd));
    }

    fn forget(&mut self, name: &str) {
        self.named.retain(|(n, _)| *n != name);
    }

    fn state(&mut self, hwnd: u32) -> String {
        let style = self.api("GetWindowLongA", &[hwnd, (-16i32) as u32]);
        let visible = u32::from(self.api("IsWindowVisible", &[hwnd]) != 0);
        format!("style={style:08x} visible={visible}")
    }

    fn line(&mut self, hwnd: u32, text: &str) {
        let name = match (self.name_of(hwnd), self.making) {
            ("?", Some(making)) => making,
            (name, _) => name,
        };
        let state = self.state(hwnd);
        self.out.push(format!("    {name} {text} {state}"));
    }

    fn after(&mut self, what: &str, hwnd: u32, result: u32) {
        let (name, state) = (self.name_of(hwnd), self.state(hwnd));
        self.out.push(format!("  {what} -> {result}: {name} {state}"));
    }

    fn create(&mut self, style: u32, rect: (i32, i32, i32, i32), parent: u32) -> u32 {
        let (x, y, w, h) = rect;
        self.api("CreateWindowExA", &[0, NAME, NAME, style, x as u32, y as u32, w as u32, h as u32, parent, 0, 0, 0])
    }

    fn make(&mut self, name: &'static str, style: u32, parent: u32) -> u32 {
        self.out.push(format!("  create {name} {style:08x}"));
        self.forget(name);
        self.making = Some(name);
        let hwnd = self.create(style, (10, 10, 100, 60), parent);
        self.making = None;
        self.name(hwnd, name);
        self.after("created", hwnd, u32::from(hwnd != 0));
        hwnd
    }

    fn show(&mut self, hwnd: u32, cmd: u32, what: &str) {
        let was = self.api("ShowWindow", &[hwnd, cmd]);
        self.after(&format!("ShowWindow {what}"), hwnd, was);
    }

    fn pos(&mut self, hwnd: u32, flags: u32, what: &str) {
        // SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE.
        let done = self.api("SetWindowPos", &[hwnd, 0, 0, 0, 0, 0, 0x2 | 0x1 | 0x4 | 0x10 | flags]);
        self.after(&format!("SetWindowPos {what}"), hwnd, done);
    }

    fn redraw(&mut self, hwnd: u32, on: u32) {
        let result = self.api("SendMessageA", &[hwnd, WM_SETREDRAW, on, 0]);
        self.after(&format!("WM_SETREDRAW {on}"), hwnd, result);
    }

    fn restyle(&mut self, hwnd: u32, visible: bool) {
        let style = self.api("GetWindowLongA", &[hwnd, (-16i32) as u32]);
        let to = if visible { style | WS_VISIBLE } else { style & !WS_VISIBLE };
        let old = self.api("SetWindowLongA", &[hwnd, (-16i32) as u32, to]);
        self.out.push(format!("  SetWindowLong {to:08x} -> {old:08x}"));
        self.after(if visible { "styled visible" } else { "styled hidden" }, hwnd, 0);
    }

    fn destroy(&mut self, hwnd: u32) {
        let done = self.api("DestroyWindow", &[hwnd]);
        self.after("DestroyWindow", hwnd, done);
    }

    /// The calls every kind of window goes through, from hidden.
    fn rounds(&mut self, w: u32) {
        self.out.push(" show".into());
        for (cmd, what) in [
            (SW_SHOW, "SW_SHOW"),
            (SW_SHOW, "SW_SHOW"),
            (SW_HIDE, "SW_HIDE"),
            (SW_HIDE, "SW_HIDE"),
            (SW_SHOWNA, "SW_SHOWNA"),
            (SW_SHOWNA, "SW_SHOWNA"),
            (SW_HIDE, "SW_HIDE"),
            (SW_SHOWNORMAL, "SW_SHOWNORMAL"),
            (SW_SHOWNORMAL, "SW_SHOWNORMAL"),
            (SW_HIDE, "SW_HIDE"),
            (SW_SHOWNOACTIVATE, "SW_SHOWNOACTIVATE"),
            (SW_HIDE, "SW_HIDE"),
        ] {
            self.show(w, cmd, what);
        }
        self.out.push(" setwindowpos".into());
        let both = SWP_SHOWWINDOW | SWP_HIDEWINDOW;
        for (flags, what) in [
            (SWP_SHOWWINDOW, "SWP_SHOWWINDOW"),
            (SWP_SHOWWINDOW, "SWP_SHOWWINDOW"),
            (SWP_HIDEWINDOW, "SWP_HIDEWINDOW"),
            (SWP_HIDEWINDOW, "SWP_HIDEWINDOW"),
            (both, "SWP_SHOWWINDOW|SWP_HIDEWINDOW"),
            (SWP_SHOWWINDOW, "SWP_SHOWWINDOW"),
            (both, "SWP_SHOWWINDOW|SWP_HIDEWINDOW"),
            (SWP_HIDEWINDOW, "SWP_HIDEWINDOW"),
        ] {
            self.pos(w, flags, what);
        }
        self.out.push(" setredraw hidden".into());
        self.redraw(w, 0);
        self.redraw(w, 1);
        self.show(w, SW_SHOW, "SW_SHOW");
        self.show(w, SW_HIDE, "SW_HIDE");
        self.out.push(" setredraw shown".into());
        self.show(w, SW_SHOW, "SW_SHOW");
        self.redraw(w, 1);
        self.redraw(w, 0);
        self.redraw(w, 0);
        self.show(w, SW_SHOW, "SW_SHOW");
        self.redraw(w, 0);
        self.show(w, SW_HIDE, "SW_HIDE");
        self.redraw(w, 1);
        self.show(w, SW_HIDE, "SW_HIDE");
        self.out.push(" setwindowlong".into());
        self.restyle(w, true);
        self.restyle(w, true);
        self.show(w, SW_SHOW, "SW_SHOW");
        self.restyle(w, false);
        self.restyle(w, false);
        self.show(w, SW_HIDE, "SW_HIDE");
        self.restyle(w, true);
        self.show(w, SW_HIDE, "SW_HIDE");
        self.restyle(w, true);
        self.pos(w, SWP_HIDEWINDOW, "SWP_HIDEWINDOW");
    }
}

/// The probe's `main`, as a program of pointer size `ptr_size`: its
/// lines after the first.
fn run(ptr_size: u32) -> Vec<String> {
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().x64 = ptr_size == 8;
    ctx.shared.borrow_mut().gui.screen = (1024, 768);
    let mut p = Probe { ctx: &ctx, memory: Sparse::new(ptr_size), out: Vec::new(), quiet: true, named: Vec::new(), making: None };
    p.memory.write_bytes(NAME, b"vis2303\0").unwrap();
    let class = View::new(&p.memory, &WNDCLASS, CLASS);
    class.set(&mut p, 1, PROC);
    class.set(&mut p, 9, NAME);
    assert_ne!(p.api("RegisterClassA", &[CLASS]), 0);

    let shown = p.create(WS_OVERLAPPEDWINDOW, (40, 40, 300, 200), 0);
    let hidden = p.create(WS_OVERLAPPEDWINDOW, (400, 40, 300, 200), 0);
    assert!(shown != 0 && hidden != 0);
    p.name(shown, "shown");
    p.name(hidden, "hidden");
    p.api("ShowWindow", &[shown, SW_SHOW]);
    p.quiet = false;

    p.out.push("child made visible in a shown parent".into());
    let c = p.make("c", WS_CHILD | WS_VISIBLE, shown);
    p.out.push(" destroyed".into());
    p.destroy(c);

    p.out.push("child made visible in a hidden parent".into());
    let c = p.make("c", WS_CHILD | WS_VISIBLE, hidden);
    let d = p.make("d", WS_CHILD, hidden);
    p.quiet = true;
    p.api("ShowWindow", &[hidden, SW_SHOWNA]);
    p.quiet = false;
    p.after("parent shown", c, 0);
    p.after("parent shown", d, 0);
    p.show(d, SW_SHOW, "SW_SHOW");
    p.quiet = true;
    p.api("ShowWindow", &[hidden, SW_HIDE]);
    p.quiet = false;
    p.after("parent hidden", c, 0);
    p.show(c, SW_HIDE, "SW_HIDE");
    p.show(c, SW_SHOW, "SW_SHOW");
    p.show(c, SW_SHOW, "SW_SHOW");
    p.pos(d, SWP_HIDEWINDOW, "SWP_HIDEWINDOW");
    p.pos(d, SWP_SHOWWINDOW, "SWP_SHOWWINDOW");
    p.redraw(d, 0);
    p.redraw(d, 1);
    p.out.push(" parent destroyed".into());
    p.destroy(hidden);
    p.forget("c");
    p.forget("d");
    p.forget("hidden");

    p.out.push("child made hidden in a shown parent".into());
    let c = p.make("c", WS_CHILD, shown);
    p.rounds(c);
    p.api("DestroyWindow", &[c]);

    p.out.push("popup made visible".into());
    let popup = p.make("p", WS_POPUP | WS_VISIBLE, 0);
    p.out.push(" destroyed".into());
    p.destroy(popup);

    p.out.push("popup made hidden".into());
    let popup = p.make("p", WS_POPUP, 0);
    p.rounds(popup);
    p.api("DestroyWindow", &[popup]);

    p.out.push("overlapped made visible".into());
    let overlapped = p.make("p", WS_OVERLAPPEDWINDOW | WS_VISIBLE, 0);
    p.api("DestroyWindow", &[overlapped]);

    p.quiet = true;
    p.api("DestroyWindow", &[shown]);
    p.out.push("done".into());
    p.out
}

/// The lines in steps: each call's line with the messages printed
/// before it (the lines indented by four).
fn steps(lines: &[String]) -> Vec<Vec<String>> {
    let mut steps = vec![Vec::new()];
    for line in lines {
        steps.last_mut().unwrap().push(line.clone());
        if !line.starts_with("    ") {
            steps.push(Vec::new());
        }
    }
    steps.retain(|s| !s.is_empty());
    steps
}

/// A child hidden by ShowWindow while WM_SETREDRAW FALSE holds its bit
/// leaves the screen (its parent paints there, #2962) with no message and
/// the answer 0, and WM_SETREDRAW TRUE brings it back as any hidden
/// window; a top-level window stays drawn.
#[test]
fn a_child_hidden_while_its_redraw_is_off_leaves_the_screen() {
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().gui.screen = (1024, 768);
    let mut p = Probe { ctx: &ctx, memory: Sparse::new(4), out: Vec::new(), quiet: true, named: Vec::new(), making: None };
    p.memory.write_bytes(NAME, b"vis2303\0").unwrap();
    let class = View::new(&p.memory, &WNDCLASS, CLASS);
    class.set(&mut p, 1, PROC);
    class.set(&mut p, 9, NAME);
    assert_ne!(p.api("RegisterClassA", &[CLASS]), 0);
    let top = p.create(WS_OVERLAPPEDWINDOW | WS_VISIBLE, (40, 40, 300, 200), 0);
    let child = p.create(WS_CHILD | WS_VISIBLE, (10, 10, 100, 60), top);
    let on_screen = |hwnd: u32| ctx.shared.borrow().gui.window(hwnd).unwrap().visible;

    p.api("SendMessageA", &[child, WM_SETREDRAW, 0, 0]);
    assert!(on_screen(child));
    p.quiet = false;
    assert_eq!(p.api("ShowWindow", &[child, SW_HIDE]), 0);
    assert!(p.out.is_empty(), "{:?}", p.out);
    assert!(!on_screen(child));
    assert_eq!(p.api("IsWindowVisible", &[child]), 0);
    p.api("SendMessageA", &[child, WM_SETREDRAW, 1, 0]);
    assert!(on_screen(child));
    assert_ne!(p.api("IsWindowVisible", &[child]), 0);

    p.api("SendMessageA", &[top, WM_SETREDRAW, 0, 0]);
    assert_eq!(p.api("ShowWindow", &[top, SW_HIDE]), 0);
    assert!(on_screen(top));
}

/// Windows' lines after the attribution and the `sizeof` line.
fn windows() -> Vec<String> {
    WINDOWS.lines().filter(|l| !l.starts_with('#')).skip(1).map(str::to_string).collect()
}

/// Every line whole: the messages with their flags and the style in each,
/// ShowWindow's answers, and the messages of the window activated in
/// place of the popup and the overlapped one (#2330).
#[test]
fn windows_are_shown_and_hidden_line_for_line_as_on_windows() {
    let windows = steps(&windows());
    for ptr_size in [4, 8] {
        let otw = steps(&run(ptr_size));
        let apart: Vec<String> = windows
            .iter()
            .zip(&otw)
            .enumerate()
            .filter(|(_, (w, o))| w != o)
            .map(|(i, (w, o))| format!("step {i}\n  Windows:\n{}\n  OTW:\n{}", w.join("\n"), o.join("\n")))
            .collect();
        assert!(apart.is_empty(), "{ptr_size}: {} of {} steps apart\n{}", apart.len(), windows.len(), apart.join("\n"));
        assert_eq!(windows.len(), otw.len(), "{ptr_size}");
    }
}
