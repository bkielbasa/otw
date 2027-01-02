//! #3082: common file dialogs (`GetOpenFileName`) in one process owned by
//! a window (or child shim window) of another process, against
//! `scripts/windows-oracle/notes/fgpass3081.md` (`dlg-file`, `pre-file`).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::cell::RefCell;
use std::rc::Rc;

use super::tests::{context, ofn, set_flags, Memory, OFN};
use super::*;
use crate::win32::nt6::testing::Sparse;
use crate::win32::{embed, foreground, kobj, zorder, GuestClass, GuestWindow, RawInput};

const S_PROC: u32 = 0x0040_5000;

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
            user::WM_ENABLE => Some("WM_ENABLE"),
            user::WM_NCACTIVATE => Some("WM_NCACTIVATE"),
            user::WM_ACTIVATE => Some("WM_ACTIVATE"),
            user::WM_SETFOCUS => Some("WM_SETFOCUS"),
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
        Some(user::def_window_proc(&ctx, self, hwnd, msg, wparam, lparam))
    }
}

struct FileCaller {
    inner: Memory,
    thread: u32,
    b_ctx: ApiContext,
    p_ctx: ApiContext,
    p_mem: Rc<RefCell<HostMem>>,
    owner_top: u32,
    waits: u32,
    sent_esc: bool,
    stop_on_visible: bool,
    stopped: bool,
}

impl GuestMemory for FileCaller {
    fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
        self.inner.read_bytes(va, len)
    }
    fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
        self.inner.write_bytes(va, bytes)
    }
    fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
        self.inner.write_u32(va, value)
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
        assert!(self.waits < 500, "file dialog modal loop did not finish");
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
            assert!(!user::is_window_enabled(&self.b_ctx, self.owner_top));
            assert!(!user::is_window_enabled(&self.p_ctx, self.owner_top));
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
    fn call_guest_ex(&mut self, func: u32, args: &[u32], ebp: Option<u32>, ecx: Option<u32>) -> Option<u32> {
        self.inner.call_guest_ex(func, args, ebp, ecx)
    }
}

fn run_file_case(pre_disabled: bool, use_shim: bool, stop_on_visible: bool) -> (Vec<(&'static str, u32, bool, bool, bool)>, bool, bool, u32) {
    let (b_ctx, _drive) = context();
    b_ctx.shared.borrow_mut().x64 = true;

    let p_ctx = ApiContext {
        procs: b_ctx.procs.clone(),
        builtin: b_ctx.builtin.clone(),
        ..ApiContext::default()
    };
    let p_pid = kobj::with(|k| k.new_pid(1, false));
    let p_thread = crate::win32::tid::first_thread(p_pid);
    {
        let mut shared = p_ctx.shared.borrow_mut();
        shared.pid = p_pid;
        shared.main_thread = p_thread;
        shared.x64 = true;
        shared.gui.screen = (1024, 768);
        shared.gui.classes.push(GuestClass {
            name: "fp3081".into(),
            wndproc: S_PROC,
            ..GuestClass::default()
        });
    }
    let b_pid = b_ctx.shared.borrow().pid;
    let b_thread = crate::win32::tid::first_thread(b_pid);
    b_ctx.shared.borrow_mut().main_thread = b_thread;
    kobj::with(|k| {
        if let Some(proc) = k.processes.get_mut(&b_pid) {
            proc.parent = p_pid;
        }
    });

    let c_pid = kobj::with(|k| k.new_pid(1, false));
    let console = kobj::window_slot(c_pid) << kobj::HWND_SLOT_SHIFT | 0x70;
    let c_ctx = ApiContext::default();
    c_ctx.shared.borrow_mut().pid = c_pid;
    c_ctx.shared.borrow_mut().gui.windows.push(GuestWindow {
        hwnd: console,
        class: "ConsoleWindowClass".into(),
        style: user::WS_POPUP | user::WS_CAPTION,
        visible: true,
        width: 300,
        height: 200,
        ..Default::default()
    });
    kobj::with(|k| k.add_window(console, c_pid));
    zorder::publish(&c_ctx);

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
            style: user::WS_POPUP | user::WS_CAPTION | WS_VISIBLE,
            x: 120,
            y: 70,
            width: 500,
            height: 400,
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

    let passed_owner = if use_shim { shim } else { s };
    let mut inner = Memory::new(8);
    ofn(&mut inner, true, "", "C:\\Dokumenty", 1);
    set_flags(&mut inner, OFN_EXPLORER | OFN_NOCHANGEDIR);
    View::new(&inner, &OPENFILENAME, OFN).set(&mut inner, 1, passed_owner);

    let mut b_mem = FileCaller {
        inner,
        thread: b_thread,
        b_ctx: b_ctx.clone(),
        p_ctx: p_ctx.clone(),
        p_mem: p_mem.clone(),
        owner_top: s,
        waits: 0,
        sent_esc: false,
        stop_on_visible,
        stopped: false,
    };

    assert_eq!(get_file_name(&b_ctx, &mut b_mem, OFN, false, true), 0);

    user::deliver_sent(&p_ctx, &mut *p_mem.borrow_mut());
    let _ = user::fetch_message(&p_ctx, &mut *p_mem.borrow_mut(), 0, 0, 0, true, false);

    let p_enabled = user::is_window_enabled(&p_ctx, s);
    let b_enabled = user::is_window_enabled(&b_ctx, s);
    let fg = foreground::current().hwnd;

    kobj::with(|k| {
        k.end(b_pid, 0);
        k.end(p_pid, 0);
        k.end(c_pid, 0);
    });
    let recorded = events.borrow().clone();
    (recorded, p_enabled, b_enabled, fg)
}

#[test]
fn file_dialog_disables_foreign_owner_before_activation_and_reenables_while_visible() {
    for use_shim in [false, true] {
        let (events, p_enabled, b_enabled, fg) = run_file_case(false, use_shim, false);
        assert_eq!(
            events.first().copied(),
            Some(("WM_ENABLE", 0, false, false, false)),
            "shim={use_shim}: WM_ENABLE(0) arrives before activation: {events:?}"
        );
        let deactivate_pos = events.iter().position(|e| e.0 == "WM_NCACTIVATE" && e.1 == 0).expect("S deactivated");
        let reenable_pos = events.iter().position(|e| e.0 == "WM_ENABLE" && e.1 == 1).expect("S re-enabled");
        let reactivate_pos = events.iter().position(|e| e.0 == "WM_NCACTIVATE" && e.1 == 1).expect("S re-activated");
        assert!(0 < deactivate_pos && deactivate_pos < reenable_pos && reenable_pos < reactivate_pos, "{events:?}");
        assert_eq!(
            events[reenable_pos],
            ("WM_ENABLE", 1, true, true, true),
            "shim={use_shim}: WM_ENABLE(1) arrives while file dialog is still visible"
        );
        assert!(p_enabled && b_enabled);
        assert_ne!(fg, 0);
        assert_ne!(fg & 0xFFFF, 0x70);
    }
}

#[test]
fn file_dialog_leaves_pre_disabled_foreign_owner_disabled_and_terminated_process_does_not_reenable() {
    let (events, p_enabled, b_enabled, fg) = run_file_case(true, false, false);
    assert!(!events.iter().any(|e| e.0 == "WM_ENABLE"), "pre-file sends no WM_ENABLE: {events:?}");
    assert!(!p_enabled && !b_enabled, "pre-file leaves S disabled");
    assert!(events.iter().any(|e| e.0 == "WM_NCACTIVATE" && e.1 == 1));
    assert_ne!(fg, 0);
    assert_ne!(fg & 0xFFFF, 0x70);

    let (events, p_enabled, b_enabled, _) = run_file_case(false, false, true);
    let enables: Vec<u32> = events.iter().filter(|e| e.0 == "WM_ENABLE").map(|e| e.1).collect();
    assert_eq!(enables, vec![0]);
    assert!(!p_enabled && !b_enabled);
}
