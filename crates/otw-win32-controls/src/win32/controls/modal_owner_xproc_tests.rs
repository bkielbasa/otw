//! #3082: modal dialogs (`MessageBox`, `DialogBoxIndirectParam`) in one
//! process owned by a window (or child window) of another process,
//! against `scripts/windows-oracle/notes/fgpass3081.md` (runs 52775558965
//! and 52777292173).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::cell::RefCell;
use std::rc::Rc;

use super::*;
use crate::kernel::pe::ImportName;
use crate::kernel::syscall::{Args, SystemCalls};
use crate::win32::nt6::testing::Sparse;
use crate::win32::{embed, foreground, kobj, zorder, GuestClass, GuestWindow, RawInput};

const S_PROC: u32 = 0x0040_5000;
const DLG_PROC: u32 = 0x0040_6000;
const TEMPLATE: u32 = 0x0002_0000;

/// `(msg_name, wparam, p_enabled, b_enabled, dialog_visible)` seen by `S`.
type Events = Rc<RefCell<Vec<(&'static str, u32, bool, bool, bool)>>>;

struct HostMem {
    bytes: Sparse,
    thread: u32,
    ctx: ApiContext,
    b_ctx: ApiContext,
    owner_top: u32,
    events: Events,
}

impl GuestMemory for HostMem {
    fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
        self.bytes.read_bytes(va, len)
    }
    fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
        self.bytes.write_bytes(va, bytes)
    }
    fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
        self.bytes.write_u32(va, value)
    }
    fn ptr_size(&self) -> u32 {
        8
    }
    fn current_thread(&self) -> u32 {
        self.thread
    }
    fn call_guest(&mut self, func: u32, args: &[u32]) -> Option<u32> {
        let (hwnd, msg, wparam, lparam) = (args[0], args[1], args[2], args[3]);
        let ctx = self.ctx.clone();
        if func != S_PROC {
            return Some(user::call_wndproc(&ctx, self, func, hwnd, msg, wparam, lparam));
        }
        let name = match msg {
            WM_ENABLE => Some("WM_ENABLE"),
            user::WM_NCACTIVATE => Some("WM_NCACTIVATE"),
            user::WM_ACTIVATE => Some("WM_ACTIVATE"),
            WM_SETFOCUS => Some("WM_SETFOCUS"),
            _ => None,
        };
        if let Some(name) = name {
            let p_on = user::is_window_enabled(&ctx, hwnd);
            let b_on = user::is_window_enabled(&self.b_ctx, hwnd);
            let b_vis = self
                .b_ctx
                .shared
                .borrow()
                .gui
                .windows
                .iter()
                .any(|w| w.class == "#32770" && w.owner == self.owner_top && w.visible);
            self.events.borrow_mut().push((name, wparam & 0xFFFF, p_on, b_on, b_vis));
        }
        Some(def_window_proc(&ctx, self, hwnd, msg, wparam, lparam))
    }
}

struct DialogCaller {
    bytes: Sparse,
    thread: u32,
    b_ctx: ApiContext,
    p_ctx: ApiContext,
    p_mem: Rc<RefCell<HostMem>>,
    owner_top: u32,
    waits: u32,
    sent_esc: bool,
    stop_on_visible: bool,
    stopped: bool,
    enabled_on_init: Option<bool>,
}

impl GuestMemory for DialogCaller {
    fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
        self.bytes.read_bytes(va, len)
    }
    fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
        self.bytes.write_bytes(va, bytes)
    }
    fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
        self.bytes.write_u32(va, value)
    }
    fn ptr_size(&self) -> u32 {
        8
    }
    fn current_thread(&self) -> u32 {
        self.thread
    }
    fn has_host(&self) -> bool {
        true
    }
    fn stopping(&self) -> bool {
        self.stopped
    }
    fn pump(&mut self, _block: bool) {
        self.waits += 1;
        assert!(self.waits < 500, "modal loop did not finish");
        user::deliver_sent(&self.p_ctx, &mut *self.p_mem.borrow_mut());
        let b_pid = self.b_ctx.shared.borrow().pid;
        if foreground::current().pid == b_pid && self.p_ctx.shared.borrow().gui.active_hwnd != 0 {
            self.p_ctx.shared.borrow_mut().gui.pending_deactivate = true;
        }
        let _ = user::fetch_message(&self.p_ctx, &mut *self.p_mem.borrow_mut(), 0, 0, 0, true, false);
        let dialog_up = self
            .b_ctx
            .shared
            .borrow()
            .gui
            .windows
            .iter()
            .any(|w| w.class == "#32770" && w.owner == self.owner_top && w.visible);
        if dialog_up && self.stop_on_visible {
            self.stopped = true;
        } else if dialog_up && !self.sent_esc {
            assert!(!user::is_window_enabled(&self.b_ctx, self.owner_top), "owner is disabled while dialog is visible");
            assert!(!user::is_window_enabled(&self.p_ctx, self.owner_top), "owner is disabled in P while dialog is visible");
            self.sent_esc = true;
            self.b_ctx.shared.borrow_mut().gui.push_input(RawInput::Key {
                vk: 0x1B,
                down: true,
                ch: Some(0x1B),
                origin: None,
                given: None,
            });
        }
    }
    fn call_guest_at(&mut self, func: u64, args: &[u64]) -> Option<u64> {
        let (hwnd, msg, wparam) = (args[0] as u32, args[1] as u32, args[2] as u32);
        if func as u32 == DLG_PROC {
            if msg == WM_INITDIALOG {
                self.enabled_on_init = Some(user::is_window_enabled(&self.b_ctx, self.owner_top));
                return Some(1);
            }
            if msg == WM_COMMAND && (wparam & 0xFFFF == 2 || wparam & 0xFFFF == 1) {
                end_dialog(&self.b_ctx, hwnd, wparam & 0xFFFF);
                return Some(1);
            }
            return Some(0);
        }
        let ctx = self.b_ctx.clone();
        Some(u64::from(user::call_wndproc(&ctx, self, func as u32, hwnd, msg, wparam, args[3] as u32)))
    }
    fn call_guest_wide(&mut self, func: u32, args: &[u64]) -> Option<u64> {
        self.call_guest_at(u64::from(func), args)
    }
    fn call_guest_ex(&mut self, func: u32, args: &[u32], _ebp: Option<u32>, _ecx: Option<u32>) -> Option<u32> {
        let wide: Vec<u64> = args.iter().map(|&a| u64::from(a)).collect();
        self.call_guest_at(u64::from(func), &wide).map(|v| v as u32)
    }
}

fn new_process(parent: u32) -> (ApiContext, u32, u32) {
    let procs: Vec<(u32, &str)> = crate::win32::BUILTIN_PROCS.iter().enumerate().map(|(i, &name)| (0x7000_0000 + i as u32 * 4, name)).collect();
    let ctx = ApiContext {
        procs: Rc::new(procs.iter().map(|&(va, name)| (va, name.to_string())).collect()),
        builtin: Rc::new(procs.iter().map(|&(va, name)| (name.to_string(), va)).collect()),
        ..ApiContext::default()
    };
    let pid = kobj::with(|k| {
        let pid = k.new_pid(1, false);
        if parent != 0 {
            if let Some(proc) = k.processes.get_mut(&pid) {
                proc.parent = parent;
            }
        }
        pid
    });
    let thread = crate::win32::tid::first_thread(pid);
    {
        let mut shared = ctx.shared.borrow_mut();
        shared.pid = pid;
        shared.main_thread = thread;
        shared.x64 = true;
        shared.gui.screen = (1024, 768);
    }
    (ctx, pid, thread)
}

fn write_empty_dlgtemplate(memory: &mut dyn GuestMemory, va: u32, visible: bool) {
    // DLGTEMPLATE: style, dwExtendedStyle, cdit=0, x=300, y=40, cx=120, cy=60, menu=0, class=0, title=0.
    let style: u32 = WS_POPUP | user::WS_CAPTION | 0x0008_0000 | 0x80 | if visible { WS_VISIBLE } else { 0 };
    let mut bytes = Vec::new();
    bytes.extend_from_slice(&style.to_le_bytes());
    bytes.extend_from_slice(&0u32.to_le_bytes());
    bytes.extend_from_slice(&0u16.to_le_bytes());
    for word in [300i16, 40, 120, 60, 0, 0, 0] {
        bytes.extend_from_slice(&word.to_le_bytes());
    }
    memory.write_bytes(va, &bytes).unwrap();
}

#[derive(Clone, Copy, Debug)]
enum Kind {
    MsgBox,
    DlgBox { visible_template: bool },
}

fn run_case(kind: Kind, pre_disabled: bool, use_child_shim: bool, stop_on_visible: bool) -> (Vec<(&'static str, u32, bool, bool, bool)>, bool, bool, u32, Option<bool>) {
    let (c_ctx, c_pid, _) = new_process(0);
    let console = kobj::window_slot(c_pid) << kobj::HWND_SLOT_SHIFT | 0x70;
    c_ctx.shared.borrow_mut().gui.windows.push(GuestWindow {
        hwnd: console,
        class: "ConsoleWindowClass".into(),
        style: WS_POPUP | user::WS_CAPTION,
        visible: true,
        width: 300,
        height: 200,
        ..Default::default()
    });
    kobj::with(|k| k.add_window(console, c_pid));
    zorder::publish(&c_ctx);

    let (p_ctx, p_pid, p_thread) = new_process(0);
    let (b_ctx, b_pid, b_thread) = new_process(p_pid);
    p_ctx.shared.borrow_mut().gui.classes.push(GuestClass {
        name: "fp3081".into(),
        wndproc: S_PROC,
        ..GuestClass::default()
    });
    let events: Events = Rc::default();
    let p_mem = Rc::new(RefCell::new(HostMem {
        bytes: Sparse::new(8),
        thread: p_thread,
        ctx: p_ctx.clone(),
        b_ctx: b_ctx.clone(),
        owner_top: 0,
        events: events.clone(),
    }));
    let s = user::create_window(
        &p_ctx,
        &mut *p_mem.borrow_mut(),
        CreateParams {
            class: "fp3081".into(),
            style: WS_POPUP | user::WS_CAPTION | WS_VISIBLE,
            x: 700,
            y: 60,
            width: 300,
            height: 200,
            ..CreateParams::default()
        },
    );
    let shim = user::create_window(
        &p_ctx,
        &mut *p_mem.borrow_mut(),
        CreateParams {
            class: "Static".into(),
            style: WS_CHILD,
            x: 0,
            y: 0,
            width: 10,
            height: 10,
            parent: s,
            ..CreateParams::default()
        },
    );
    p_mem.borrow_mut().owner_top = s;
    kobj::with(|k| {
        k.set_foreground(c_pid, console);
        k.set_foreground(p_pid, s);
    });
    user::activate(&p_ctx, &mut *p_mem.borrow_mut(), s, 1);
    if pre_disabled {
        user::enable_window(&p_ctx, &mut *p_mem.borrow_mut(), s, false);
    }
    embed::publish(&p_ctx);
    zorder::publish(&p_ctx);
    events.borrow_mut().clear();

    let passed_owner = if use_child_shim { shim } else { s };
    let mut b_mem = DialogCaller {
        bytes: Sparse::new(8),
        thread: b_thread,
        b_ctx: b_ctx.clone(),
        p_ctx: p_ctx.clone(),
        p_mem: p_mem.clone(),
        owner_top: s,
        waits: 0,
        sent_esc: false,
        stop_on_visible,
        stopped: false,
        enabled_on_init: None,
    };

    match kind {
        Kind::MsgBox => {
            let _ = message_box(&b_ctx, &mut b_mem, passed_owner, b"text", b"fp3081 box", 1);
        }
        Kind::DlgBox { visible_template } => {
            write_empty_dlgtemplate(&mut b_mem, TEMPLATE, visible_template);
            let _ = SystemCalls::call(
                &b_ctx,
                &mut b_mem,
                "USER32.dll",
                &ImportName::ByName("DialogBoxIndirectParamW".into()),
                &Args::new(vec![0, u64::from(TEMPLATE), u64::from(passed_owner), u64::from(DLG_PROC), 0], true),
                0,
            );
        }
    }

    // Settle P's inbox (HAND_ON_OWNER activation after B's dialog closed).
    user::deliver_sent(&p_ctx, &mut *p_mem.borrow_mut());
    let _ = user::fetch_message(&p_ctx, &mut *p_mem.borrow_mut(), 0, 0, 0, true, false);

    let p_enabled = user::is_window_enabled(&p_ctx, s);
    let b_enabled = user::is_window_enabled(&b_ctx, s);
    let fg = foreground::current().hwnd;
    let init_enabled = b_mem.enabled_on_init;

    kobj::with(|k| {
        k.end(b_pid, 0);
        k.end(p_pid, 0);
        k.end(c_pid, 0);
    });
    let recorded = events.borrow().clone();
    (recorded, p_enabled, b_enabled, fg, init_enabled)
}

#[test]
fn modal_dialogs_disable_an_enabled_foreign_owner_before_activation_and_reenable_before_destroy() {
    for kind in [Kind::MsgBox, Kind::DlgBox { visible_template: false }, Kind::DlgBox { visible_template: true }] {
        for use_shim in [false, true] {
            let (events, p_enabled, b_enabled, fg, init_enabled) = run_case(kind, false, use_shim, false);
            assert_eq!(
                events.first().copied(),
                Some(("WM_ENABLE", 0, false, false, false)),
                "{kind:?} shim={use_shim}: WM_ENABLE(0) arrives first, before dialog is visible or S is deactivated: {events:?}"
            );
            if matches!(kind, Kind::DlgBox { .. }) {
                assert_eq!(init_enabled, Some(false), "{kind:?}: owner already disabled in WM_INITDIALOG");
            }
            let deactivate_pos = events.iter().position(|e| e.0 == "WM_NCACTIVATE" && e.1 == 0).expect("S deactivated");
            let reenable_pos = events.iter().position(|e| e.0 == "WM_ENABLE" && e.1 == 1).expect("S re-enabled");
            let reactivate_pos = events.iter().position(|e| e.0 == "WM_NCACTIVATE" && e.1 == 1).expect("S re-activated");
            assert!(0 < deactivate_pos && deactivate_pos < reenable_pos && reenable_pos < reactivate_pos, "{kind:?}: {events:?}");
            assert_eq!(
                events[reenable_pos],
                ("WM_ENABLE", 1, true, true, true),
                "{kind:?} shim={use_shim}: WM_ENABLE(1) arrives while the dialog is still visible"
            );
            assert!(p_enabled && b_enabled, "{kind:?}: owner enabled after dialog closes");
            assert_eq!(fg, events_s_fg(fg), "{kind:?}");
            assert!(events.iter().any(|e| e.0 == "WM_SETFOCUS"), "{kind:?}: S regained focus");
        }
    }
}

fn events_s_fg(fg: u32) -> u32 {
    assert_ne!(fg, 0, "foreground must be back on S");
    assert_ne!(fg & 0xFFFF, 0x70, "must not fall through to CONSOLE");
    fg
}

#[test]
fn modal_dialogs_leave_a_pre_disabled_foreign_owner_disabled_and_hand_back_foreground() {
    for kind in [Kind::MsgBox, Kind::DlgBox { visible_template: false }] {
        let (events, p_enabled, b_enabled, fg, _) = run_case(kind, true, false, false);
        assert!(
            !events.iter().any(|e| e.0 == "WM_ENABLE"),
            "{kind:?}: pre-disabled S must receive no WM_ENABLE: {events:?}"
        );
        assert!(!p_enabled && !b_enabled, "{kind:?}: pre-disabled S stays disabled after dialog closes");
        assert!(events.iter().any(|e| e.0 == "WM_NCACTIVATE" && e.1 == 1), "{kind:?}: S still gets activated");
        assert!(events.iter().any(|e| e.0 == "WM_SETFOCUS"), "{kind:?}: S still gets focus");
        let _ = events_s_fg(fg);
    }
}

#[test]
fn a_terminated_dialog_process_leaves_its_foreign_owner_disabled() {
    for kind in [Kind::MsgBox, Kind::DlgBox { visible_template: false }] {
        let (events, p_enabled, b_enabled, _, _) = run_case(kind, false, false, true);
        let enables: Vec<u32> = events.iter().filter(|e| e.0 == "WM_ENABLE").map(|e| e.1).collect();
        assert_eq!(enables, vec![0], "{kind:?}: disabled on open, not re-enabled on abnormal termination");
        assert!(!p_enabled && !b_enabled, "{kind:?}: owner stays disabled");
    }
}
