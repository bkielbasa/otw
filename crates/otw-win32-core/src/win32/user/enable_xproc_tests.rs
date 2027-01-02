//! #3082: `EnableWindow` and `IsWindowEnabled` across processes, and
//! clicking a window disabled by another process's modal dialog.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::cell::RefCell;
use std::rc::Rc;

use super::screen_tests::{another_process, end_process};
use super::*;
use crate::kernel::pe::ImportName;
use crate::win32::nt6::testing::Sparse;
use crate::win32::{embed, foreground, kobj, xmsg, zorder, GuestClass, GuestWindow};

const S_PROC: u32 = 0x0040_5000;

/// What `S`'s window procedure saw: `(thread, message, wparam, p_enabled, b_enabled)`.
type Log = Rc<RefCell<Vec<(u32, u32, u32, u32, u32)>>>;

struct HostMem {
    bytes: Sparse,
    thread: u32,
    ctx: ApiContext,
    other: ApiContext,
    log: Log,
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
        assert_eq!(func, S_PROC);
        let (hwnd, msg, wparam, lparam) = (args[0], args[1], args[2], args[3]);
        if msg == WM_CANCELMODE || msg == WM_ENABLE {
            let mut scratch = Sparse::new(8);
            let p_on = user_call(&self.ctx, &mut scratch, "IsWindowEnabled", &[hwnd]);
            let b_on = user_call(&self.other, &mut scratch, "IsWindowEnabled", &[hwnd]);
            self.log.borrow_mut().push((self.thread, msg, wparam, p_on, b_on));
        }
        let ctx = self.ctx.clone();
        Some(def_window_proc(&ctx, self, hwnd, msg, wparam, lparam))
    }
}

struct CallerMem<F> {
    bytes: Sparse,
    thread: u32,
    suspends: usize,
    on_pump: F,
}

impl<F: FnMut()> GuestMemory for CallerMem<F> {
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
    fn suspend_thread(&mut self) -> bool {
        if self.suspends > 0 {
            self.suspends -= 1;
            return true;
        }
        false
    }
    fn pump(&mut self, _block: bool) {
        (self.on_pump)();
    }
}

fn user_call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u32]) -> u32 {
    dispatch(ctx, memory, &ImportName::ByName(name.into()), args, 0).unwrap().value
}

fn host_with_window(other: &ApiContext) -> (ApiContext, Rc<RefCell<HostMem>>, u32, u32, Log) {
    let ctx = another_process();
    let pid = ctx.shared.borrow().pid;
    let thread = crate::win32::tid::first_thread(pid);
    ctx.shared.borrow_mut().x64 = true;
    ctx.shared.borrow_mut().main_thread = thread;
    ctx.shared.borrow_mut().gui.classes.push(GuestClass {
        name: "Host3082".into(),
        wndproc: S_PROC,
        ..GuestClass::default()
    });
    let log: Log = Rc::default();
    let mem = Rc::new(RefCell::new(HostMem {
        bytes: Sparse::new(8),
        thread,
        ctx: ctx.clone(),
        other: other.clone(),
        log: log.clone(),
    }));
    let hwnd = create_window(
        &ctx,
        &mut *mem.borrow_mut(),
        CreateParams {
            class: "Host3082".into(),
            style: WS_POPUP | WS_CAPTION | WS_VISIBLE,
            x: 20,
            y: 20,
            width: 300,
            height: 200,
            ..CreateParams::default()
        },
    );
    assert_ne!(hwnd, 0);
    foreground::set_by_user(pid, hwnd);
    activate(&ctx, &mut *mem.borrow_mut(), hwnd, 1);
    embed::publish(&ctx);
    zorder::publish(&ctx);
    log.borrow_mut().clear();
    (ctx, mem, hwnd, thread, log)
}

#[test]
fn enable_window_across_processes_runs_on_the_windows_thread_and_updates_both_sides() {
    let b = another_process();
    let b_pid = b.shared.borrow().pid;
    let b_thread = crate::win32::tid::first_thread(b_pid);
    b.shared.borrow_mut().x64 = true;
    let (p, p_mem, s, p_thread, log) = host_with_window(&b);

    user_call(&p, &mut *p_mem.borrow_mut(), "SetCapture", &[s]);
    assert_eq!(p.shared.borrow().gui.capture, s);
    assert_eq!(p.shared.borrow().gui.focus_hwnd, s);

    let p_pump = p.clone();
    let p_mem_pump = p_mem.clone();
    let mut b_mem = CallerMem {
        bytes: Sparse::new(8),
        thread: b_thread,
        suspends: 0,
        on_pump: move || {
            deliver_sent(&p_pump, &mut *p_mem_pump.borrow_mut());
        },
    };

    assert_eq!(user_call(&b, &mut b_mem, "IsWindowEnabled", &[s]), 1, "B sees S enabled initially");
    assert_eq!(kobj::with(|k| k.stack.find(s).map(|(_, e)| e.activatable)), Some(true));

    // Disable S from B: returns 0 (was enabled), runs WM_CANCELMODE + WM_ENABLE(0) on P's thread.
    assert_eq!(user_call(&b, &mut b_mem, "EnableWindow", &[s, 0]), 0);
    assert_eq!(
        *log.borrow(),
        vec![
            (p_thread, WM_CANCELMODE, 0, 0, 0),
            (p_thread, WM_ENABLE, 0, 0, 0),
        ]
    );
    assert_eq!(p.shared.borrow().gui.capture, 0, "WM_CANCELMODE released capture");
    assert_eq!(p.shared.borrow().gui.focus_hwnd, 0, "disabling cleared focus");
    assert_eq!(user_call(&p, &mut *p_mem.borrow_mut(), "IsWindowEnabled", &[s]), 0);
    assert_eq!(user_call(&b, &mut b_mem, "IsWindowEnabled", &[s]), 0);
    assert_eq!(kobj::with(|k| k.stack.find(s).map(|(_, e)| e.activatable)), Some(false));

    // Second disable from B: returns 1 (was already disabled), sends no WM_ENABLE.
    log.borrow_mut().clear();
    assert_eq!(user_call(&b, &mut b_mem, "EnableWindow", &[s, 0]), 1);
    assert!(log.borrow().is_empty());

    // Re-enable S from B: returns 1 (was disabled), runs WM_ENABLE(1) on P's thread.
    assert_eq!(user_call(&b, &mut b_mem, "EnableWindow", &[s, 1]), 1);
    assert_eq!(*log.borrow(), vec![(p_thread, WM_ENABLE, 1, 1, 1)]);
    assert_eq!(user_call(&p, &mut *p_mem.borrow_mut(), "IsWindowEnabled", &[s]), 1);
    assert_eq!(user_call(&b, &mut b_mem, "IsWindowEnabled", &[s]), 1);
    assert_eq!(kobj::with(|k| k.stack.find(s).map(|(_, e)| e.activatable)), Some(true));

    // Second enable from B: returns 0 (was already enabled), sends no WM_ENABLE.
    log.borrow_mut().clear();
    assert_eq!(user_call(&b, &mut b_mem, "EnableWindow", &[s, 1]), 0);
    assert!(log.borrow().is_empty());

    end_process(&p);
    end_process(&b);
}

#[test]
fn enable_window_resumes_after_coming_off_the_cpu_without_sending_twice() {
    let b = another_process();
    let b_pid = b.shared.borrow().pid;
    let b_thread = crate::win32::tid::first_thread(b_pid);
    let (p, p_mem, s, p_thread, log) = host_with_window(&b);

    let mut b_mem = CallerMem {
        bytes: Sparse::new(8),
        thread: b_thread,
        suspends: 1,
        on_pump: || {},
    };

    // First attempt comes off the CPU; P has not run yet.
    assert_eq!(user_call(&b, &mut b_mem, "EnableWindow", &[s, 0]), 0);
    assert_eq!(b.shared.borrow().gui.remote_sends.len(), 1);
    assert!(log.borrow().is_empty());

    // P runs its message delivery once.
    deliver_sent(&p, &mut *p_mem.borrow_mut());
    assert_eq!(*log.borrow(), vec![(p_thread, WM_ENABLE, 0, 0, 0)]);

    // Replay on B's thread picks up the answer without sending a second WM_ENABLE.
    assert_eq!(user_call(&b, &mut b_mem, "EnableWindow", &[s, 0]), 0);
    assert!(b.shared.borrow().gui.remote_sends.is_empty());
    assert_eq!(log.borrow().len(), 1);

    // Now re-enable across OffCpu: replay must return 1 (was disabled).
    log.borrow_mut().clear();
    b_mem.suspends = 1;
    assert_eq!(user_call(&b, &mut b_mem, "EnableWindow", &[s, 1]), 0);
    assert_eq!(b.shared.borrow().gui.remote_sends.len(), 1);
    deliver_sent(&p, &mut *p_mem.borrow_mut());
    assert_eq!(user_call(&b, &mut b_mem, "EnableWindow", &[s, 1]), 1);
    assert!(b.shared.borrow().gui.remote_sends.is_empty());
    assert_eq!(*log.borrow(), vec![(p_thread, WM_ENABLE, 1, 1, 1)]);

    end_process(&p);
    end_process(&b);
}

#[test]
fn enable_window_on_invalid_or_ended_process_window_returns_zero() {
    let b = another_process();
    let b_pid = b.shared.borrow().pid;
    let b_thread = crate::win32::tid::first_thread(b_pid);
    let (p, _p_mem, s, _, _) = host_with_window(&b);
    let mut b_mem = CallerMem { bytes: Sparse::new(8), thread: b_thread, suspends: 0, on_pump: || {} };

    assert_eq!(user_call(&b, &mut b_mem, "IsWindowEnabled", &[0xDEAD_BEEF]), 0);
    assert_eq!(user_call(&b, &mut b_mem, "EnableWindow", &[0xDEAD_BEEF, 0]), 0);

    end_process(&p);
    assert_eq!(user_call(&b, &mut b_mem, "IsWindowEnabled", &[s]), 0);
    assert_eq!(user_call(&b, &mut b_mem, "EnableWindow", &[s, 0]), 0);
    end_process(&b);
}

#[test]
fn clicking_a_disabled_window_activates_its_foreign_modal_popup_or_keeps_foreground() {
    let x = another_process();
    let x_pid = x.shared.borrow().pid;
    let wx = 0x70;
    x.shared.borrow_mut().gui.windows.push(GuestWindow {
        hwnd: wx,
        class: "Other".into(),
        style: WS_POPUP | WS_CAPTION,
        visible: true,
        x: 500,
        y: 50,
        width: 200,
        height: 200,
        ..Default::default()
    });
    zorder::publish(&x);

    let b = another_process();
    let b_pid = b.shared.borrow().pid;
    let (p, p_mem, s, _, _) = host_with_window(&b);
    enable_window(&p, &mut *p_mem.borrow_mut(), s, false);
    foreground::set_by_user(x_pid, wx);
    assert_eq!(foreground::current().hwnd, wx);

    // Standalone disabled window S (no modal popup): clicking S keeps X in foreground.
    route_input(&p, &mut *p_mem.borrow_mut(), RawInput::Button { x: 50, y: 50, button: 0, down: true });
    assert_eq!(foreground::current().hwnd, wx);

    // B shows an enabled modal dialog D owned by S; X is clicked, then disabled S is clicked.
    let dialog = kobj::window_slot(b_pid) << kobj::HWND_SLOT_SHIFT | 0x2000;
    b.shared.borrow_mut().gui.windows.push(GuestWindow {
        hwnd: dialog,
        class: "#32770".into(),
        style: WS_POPUP | WS_CAPTION,
        owner: s,
        visible: true,
        x: 60,
        y: 60,
        width: 150,
        height: 100,
        ..Default::default()
    });
    kobj::with(|k| k.add_window(dialog, b_pid));
    zorder::publish(&b);
    foreground::set_by_user(x_pid, wx);
    assert_eq!(foreground::current().hwnd, wx);

    route_input(&p, &mut *p_mem.borrow_mut(), RawInput::Button { x: 50, y: 50, button: 0, down: true });
    assert_eq!(foreground::current().hwnd, dialog, "clicking disabled owner S brings B's modal dialog to foreground");
    xmsg::take(&b);
    assert_eq!(b.shared.borrow_mut().gui.pending_activate.take(), Some(dialog), "B was told to activate its modal dialog");

    // And the desktop's click_foreground helper behaves identically.
    foreground::set_by_user(x_pid, wx);
    click_foreground(p.shared.borrow().pid, s, true, None);
    assert_eq!(foreground::current().hwnd, dialog);
    xmsg::take(&b);
    assert_eq!(b.shared.borrow_mut().gui.pending_activate.take(), Some(dialog));

    end_process(&b);
    end_process(&x);

    // Without B's popup, desktop click_foreground on disabled S leaves foreground untouched.
    let x2 = another_process();
    let x2_pid = x2.shared.borrow().pid;
    x2.shared.borrow_mut().gui.windows.push(GuestWindow {
        hwnd: wx,
        class: "Other".into(),
        style: WS_POPUP | WS_CAPTION,
        visible: true,
        width: 200,
        height: 200,
        ..Default::default()
    });
    foreground::set_by_user(x2_pid, wx);
    click_foreground(p.shared.borrow().pid, s, true, None);
    assert_eq!(foreground::current().hwnd, wx);

    end_process(&p);
    end_process(&x2);
}

#[test]
fn owner_top_resolves_local_and_foreign_child_windows() {
    let p = another_process();
    let p_pid = p.shared.borrow().pid;
    let browser = kobj::window_slot(p_pid) << kobj::HWND_SLOT_SHIFT | 0x10;
    let shim = kobj::window_slot(p_pid) << kobj::HWND_SLOT_SHIFT | 0x18;
    p.shared.borrow_mut().gui.windows.push(GuestWindow {
        hwnd: browser,
        class: "MozillaWindowClass".into(),
        style: WS_POPUP | WS_CAPTION,
        visible: true,
        width: 300,
        height: 200,
        ..Default::default()
    });
    p.shared.borrow_mut().gui.windows.push(GuestWindow {
        hwnd: shim,
        parent: browser,
        class: "ScopedRtlShimWindow".into(),
        style: WS_CHILD,
        width: 10,
        height: 10,
        ..Default::default()
    });
    kobj::with(|k| {
        k.add_window(browser, p_pid);
        k.add_window(shim, p_pid);
        k.embed.note_parent(p_pid, shim, browser);
    });

    let b = another_process();
    assert_eq!(owner_top(&b, 0), 0);
    assert_eq!(owner_top(&p, shim), browser, "local child resolves to local top-level");
    assert_eq!(owner_top(&b, shim), browser, "foreign child resolves to foreign top-level");
    assert_eq!(owner_top(&b, browser), browser);

    end_process(&p);
    end_process(&b);
}

#[test]
fn enable_window_modal_parks_without_suspending_the_caller_thread() {
    struct ParkingCaller<F> {
        bytes: Sparse,
        thread: u32,
        before_park: F,
    }
    impl<F: FnMut()> GuestMemory for ParkingCaller<F> {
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
        fn suspend_thread(&mut self) -> bool {
            panic!("enable_window_modal must never suspend the caller off-CPU");
        }
        fn parks_for_messages(&self) -> bool {
            true
        }
        fn sync_memory(&mut self) {
            (self.before_park)();
        }
    }

    let b = another_process();
    let b_pid = b.shared.borrow().pid;
    let (p, p_mem, s, p_thread, log) = host_with_window(&b);

    let p_pump = p.clone();
    let p_mem_pump = p_mem.clone();
    let mut b_mem = ParkingCaller {
        bytes: Sparse::new(8),
        thread: crate::win32::tid::first_thread(b_pid),
        before_park: move || {
            deliver_sent(&p_pump, &mut *p_mem_pump.borrow_mut());
        },
    };
    assert_eq!(enable_window_modal(&b, &mut b_mem, s, false), Some(false));
    assert!(!is_window_enabled(&b, s));
    assert_eq!(*log.borrow(), vec![(p_thread, WM_ENABLE, 0, 0, 0)]);
    assert_eq!(enable_window_modal(&b, &mut b_mem, s, false), Some(true));
    assert_eq!(enable_window_modal(&b, &mut b_mem, s, true), Some(true));
    assert!(is_window_enabled(&b, s));

    end_process(&p);
    end_process(&b);
}

