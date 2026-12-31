//! What choosing an item made with MF_POPUP and a number that is no menu
//! sends, in a tracked popup and in a menu bar, by the mouse, Enter and its
//! letter: `popid2720.c`'s part `choose` replayed against what Windows gave
//! (testdata/popid2720-windows.txt), with 4 and 8 byte pointers (#2720).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

struct Keyboard;
impl Keyboard {
    fn new() -> Self {
        crate::win32::keystate::held::forget();
        Keyboard
    }
}
impl Drop for Keyboard {
    fn drop(&mut self) {
        crate::win32::keystate::held::forget();
    }
}
const PROGRAM_PROC: u32 = 0x40_9000;
mod user_test_env {
    #![allow(unused_imports)]
    pub use crate::kernel::pe::ImportName;
    pub use crate::win32::gdi::{read_rect, sys_color, DcTarget, SYSBRUSH_BASE};
    pub use crate::win32::gfx::{Rect, Region, Rgb, Surface, Target};
    pub use crate::win32::user::*;
    pub use crate::win32::{caret, read_cstr, ApiContext, ApiOutcome, GuestClass, GuestHook, GuestMemory, GuestMessage, GuestTimer, GuestWindow, GuiState, RawInput, SharedState};
}
#[allow(unused_imports)]
use user_test_env::*;
use crate::win32::menu::item_rect;
use crate::win32::nt6::testing::Sparse;
use crate::win32::GuestWindow;

const ORACLE: &str = include_str!("../testdata/popid2720-windows.txt");
const WND: u32 = 0x10;
const MSG: u32 = 0x2_A000;
const INPUT: u32 = 0x2_A200;
const TEXT: u32 = 0x2_A300;
const UP: u32 = 0x1_0000;
const EXTENDED: u32 = 0x2_0000;
/// A message of the test's own: the steps of a menu that tells its owner
/// nothing (TPM_NONOTIFY), which sends no WM_ENTERIDLE.
const STEP: u32 = 0x8000;

fn api(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &'static str, args: &[u32]) -> u32 {
    crate::win32::dispatch_with_memory(ctx, memory, "USER32.dll", crate::kernel::pe::ImportName::named(name), args, 0).map_or(0, |o| o.value)
}

struct Probe<'a> {
    ctx: &'a ApiContext,
    memory: Sparse,
    steps: Vec<char>,
    /// The popup tracked or the menu bar, and its real submenu.
    menu: u32,
    sub: u32,
    in_loop: bool,
    lines: Vec<String>,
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
        let ctx = self.ctx;
        let (hwnd, message, wparam, lparam) = (args[0], args[1], args[2], args[3]);
        let line = match message {
            WM_COMMAND => format!("WM_COMMAND {wparam:x} {lparam:x}"),
            0x0117 => format!("WM_INITMENUPOPUP {} {lparam:x}", self.which(wparam)),
            0x0125 => format!("WM_UNINITMENUPOPUP {}", self.which(wparam)),
            0x011F => format!("WM_MENUSELECT {:x} flags {:x} {}", wparam & 0xFFFF, wparam >> 16, self.which(lparam)),
            0x0120 => format!("WM_MENUCHAR {wparam:x}"),
            0x0211 => {
                self.in_loop = true;
                "WM_ENTERMENULOOP".into()
            }
            0x0212 => {
                self.in_loop = false;
                "WM_EXITMENULOOP".into()
            }
            WM_ENTERIDLE => {
                if ctx.shared.borrow().gui.input.is_empty() {
                    self.step();
                }
                return Some(0);
            }
            STEP => {
                while !self.steps.is_empty() {
                    self.step();
                }
                return Some(0);
            }
            _ => String::new(),
        };
        if !line.is_empty() {
            self.lines.push(line);
        }
        Some(def_window_proc(ctx, self, hwnd, message, wparam, lparam))
    }
}

impl Probe<'_> {
    fn which(&self, menu: u32) -> &'static str {
        match menu {
            0 => "none",
            m if m == self.sub => "SUB",
            m if m != self.menu => "other",
            _ if self.ctx.shared.borrow().gui.window(WND).unwrap().menu != 0 => "bar",
            _ => "tracked",
        }
    }

    fn key(&mut self, key: u32) {
        let ctx = self.ctx;
        let (size, at) = if self.ptr_size() == 8 { (40, INPUT + 8) } else { (28, INPUT + 4) };
        let vk = key & 0xFF;
        let scan = api(ctx, self, "MapVirtualKeyA", &[vk, 0]) as u16;
        self.memory.write_bytes(INPUT, &[0; 40]).unwrap();
        self.memory.write_u32(INPUT, 1).unwrap();
        self.memory.write_bytes(at, &(vk as u16).to_le_bytes()).unwrap();
        self.memory.write_bytes(at + 2, &scan.to_le_bytes()).unwrap();
        self.memory.write_u32(at + 4, u32::from(key & EXTENDED != 0) | if key & UP != 0 { 2 } else { 0 }).unwrap();
        assert_eq!(api(ctx, self, "SendInput", &[1, INPUT, size]), 1);
    }

    fn press(&mut self, key: u32) {
        self.key(key);
        self.key(key | UP);
    }

    fn with_alt(&mut self, letter: u32) {
        self.key(0xA4);
        self.press(letter);
        self.key(0xA4 | UP);
    }

    fn click(&mut self, item: u32) {
        let mut shared = self.ctx.shared.borrow_mut();
        let r = item_rect(&shared, WND, self.menu, item).expect("the item's rectangle");
        let (x, y) = ((r.left + r.right) / 2, (r.top + r.bottom) / 2);
        shared.gui.push_input(RawInput::Move { x, y });
        for down in [true, false] {
            shared.gui.push_input(RawInput::Button { x, y, button: 0, down });
        }
    }

    /// Whether something is drawn at each row's right end: the arrow.
    fn right_ends(&self) -> String {
        let shared = self.ctx.shared.borrow();
        let popup = shared.gui.windows.iter().find(|w| w.class == "#32768").expect("the popup");
        let surface = &shared.gdi.surfaces[&popup.hwnd];
        let marked = |item: u32| {
            let r = item_rect(&shared, WND, self.menu, item).unwrap();
            let (right, top) = (r.right - popup.x, r.top - popup.y);
            let at = |x: i32, y: i32| surface.get(right - 14 + x, top + 3 + y);
            (0..12).any(|x| (0..r.height() - 6).any(|y| at(x, y) != at(0, 0)))
        };
        (0..3).map(|item| if marked(item) { " marked" } else { " empty" }).collect()
    }

    /// The section's next step; with none left, an Esc as long as the loop
    /// runs. Whether there was one.
    fn step(&mut self) -> bool {
        if self.steps.is_empty() {
            if self.in_loop {
                self.lines.push("-- left over, Esc".into());
                self.press(0x1B);
            }
            return self.in_loop;
        }
        let step = self.steps.remove(0);
        let line = match step {
            'p' => format!("right ends:{}", self.right_ends()),
            'w' => format!("wait, in menu {}", u32::from(self.in_loop)),
            'd' => "Down".into(),
            'l' => "Left".into(),
            'r' => "Right".into(),
            'e' => "Enter".into(),
            'b' => "B".into(),
            'f' => "F10".into(),
            'm' => "click item 1".into(),
            'M' => "click bar item 1".into(),
            'A' | 'B' | 'C' => format!("Alt+{step}"),
            _ => panic!("no step {step}"),
        };
        self.lines.push(format!("-- {line}"));
        match step {
            // (These give the loop nothing to take: the next step now.)
            'p' | 'w' if self.in_loop => return self.step(),
            'd' => self.press(0x28 | EXTENDED),
            'l' => self.press(0x25 | EXTENDED),
            'r' => self.press(0x27 | EXTENDED),
            'e' => self.press(0x0D),
            'b' => self.press(0x42),
            'f' => self.press(0x79),
            'm' | 'M' => self.click(1),
            'A' | 'B' | 'C' => self.with_alt(step as u32),
            _ => {}
        }
        true
    }

    /// The probe's message loop until nothing waits.
    fn pump(&mut self) {
        let ctx = self.ctx;
        for _ in 0..200 {
            let Some(m) = fetch_message(ctx, self, 0, 0, 0, true, false) else { return };
            write_message(ctx, self, MSG, m);
            api(ctx, self, "TranslateMessage", &[MSG]);
            api(ctx, self, "DispatchMessageA", &[MSG]);
        }
        panic!("it never ended: {:?}", self.lines);
    }

    fn append(&mut self, menu: u32, flags: u32, id: u32, text: &str) {
        let ctx = self.ctx;
        self.memory.write_bytes(TEXT, &[text.as_bytes(), &[0]].concat()).unwrap();
        assert_eq!(api(ctx, self, "AppendMenuA", &[menu, flags, id, TEXT]), 1);
    }
}

fn window() -> ApiContext {
    let ctx = ApiContext::default();
    let mut shared = ctx.shared.borrow_mut();
    shared.pid = crate::win32::kobj::with(|k| k.new_pid(0, false));
    shared.gui.classes.push(crate::win32::GuestClass { name: "Main".into(), wndproc: PROGRAM_PROC, ..Default::default() });
    shared.gui.windows.push(GuestWindow { hwnd: WND, class: "Main".into(), wndproc: PROGRAM_PROC, style: 0x10CF_0000, visible: true, x: 100, y: 100, width: 500, height: 400, ..Default::default() });
    shared.gui.active_hwnd = WND;
    shared.gui.focus_hwnd = WND;
    let pid = shared.pid;
    drop(shared);
    crate::win32::foreground::set_by_user(pid, WND);
    ctx
}

/// One section (`track VALUE flags F steps S` or `bar VALUE steps S`).
fn replay(title: &str, ptr_size: u32) -> Vec<String> {
    let _keyboard = Keyboard::new();
    let ctx = window();
    let (head, steps) = title.split_once(" steps ").unwrap();
    let value = if head.contains(" null") {
        0
    } else if head.contains("12345678") {
        0x1234_5678
    } else {
        0x10
    };
    let on_bar = head.starts_with("bar ");
    let mut p = Probe { ctx: &ctx, memory: Sparse::new(ptr_size), steps: steps.chars().collect(), menu: 0, sub: 0, in_loop: false, lines: Vec::new() };
    p.menu = api(&ctx, &mut p, if on_bar { "CreateMenu" } else { "CreatePopupMenu" }, &[]);
    p.sub = api(&ctx, &mut p, "CreatePopupMenu", &[]);
    let (menu, sub) = (p.menu, p.sub);
    p.append(menu, 0, 0x21, "&Alpha");
    p.append(menu, 0x10 | u32::from(head.contains("grayed")), value, "&Bravo");
    p.append(sub, 0, 0x31, "&Leaf");
    p.append(menu, 0x10, sub, "&Charlie");
    if on_bar {
        ctx.shared.borrow_mut().gui.window_mut(WND).unwrap().menu = menu;
        for _ in 0..20 {
            p.pump();
            if !p.step() && p.steps.is_empty() {
                break;
            }
        }
    } else {
        let flags = u32::from_str_radix(head.rsplit(' ').next().unwrap(), 16).unwrap();
        if flags & 0x80 != 0 {
            api(&ctx, &mut p, "PostMessageA", &[WND, STEP, 0, 0]);
        }
        let answer = api(&ctx, &mut p, "TrackPopupMenuEx", &[menu, flags, 150, 150, WND, 0]);
        let error = ctx.shared.borrow().last_error;
        p.lines.push(format!("TrackPopupMenuEx = {answer:x} err={error}"));
        p.steps.clear();
        p.pump();
    }
    let gui = &ctx.shared.borrow().gui;
    assert_eq!((p.in_loop, gui.capture, gui.menu_loop.is_some()), (false, 0, false), "{title}: nothing left of the loop");
    core::mem::take(&mut p.lines)
}

#[test]
fn a_command_made_with_mf_popup_is_chosen_as_on_windows() {
    let part: Vec<&str> = ORACLE.lines().skip_while(|l| *l != "#### choose").skip(1).take_while(|l| !l.starts_with("#### ")).collect();
    let sections: Vec<&[&str]> = part.chunk_by(|_, next| !next.starts_with("## ")).collect();
    assert_eq!(sections.len(), 25);
    let mut wrong = Vec::new();
    for lines in &sections {
        let title = lines[0].strip_prefix("## ").unwrap();
        for ptr_size in [4, 8] {
            let otw = replay(title, ptr_size);
            if otw != lines[1..] {
                wrong.push(format!("{title}, {ptr_size}:\n  OTW:\n    {}\n  Windows:\n    {}", otw.join("\n    "), lines[1..].join("\n    ")));
            }
        }
    }
    assert!(wrong.is_empty(), "{} of {}\n{}", wrong.len(), 2 * sections.len(), wrong.join("\n"));
}
