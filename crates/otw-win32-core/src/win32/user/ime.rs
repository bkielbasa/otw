//! A thread's default IME window (#2647), as monitordc2697.c measured it:
//! one hidden, disabled popup of the class "IME" for each thread that has
//! a window, owned by the thread's first window and gone with its last.
//! OTW has no input-method editors, so it is made when first asked for.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::{create::destroy_window_record, is_window, DESKTOP_HWND};
use crate::win32::{ApiContext, GuestMemory, GuestWindow, SharedState};

const CLASS: &str = "IME";
/// WS_POPUP | WS_CLIPSIBLINGS | WS_DISABLED.
const STYLE: u32 = 0x8C00_0000;
const ERROR_INVALID_WINDOW_HANDLE: u32 = 1400;

/// Whether `window` is a thread's default IME window: its owner's end is
/// not its own.
pub(super) fn is_default(window: &GuestWindow) -> bool {
    window.class == CLASS && window.style == STYLE
}

fn thread_of(shared: &SharedState, window: &GuestWindow) -> u32 {
    if window.thread == 0 { shared.main_thread } else { window.thread }
}

/// The oldest top-level window of `thread` but `without` (a window of the
/// thread's children only: any of them).
fn first_window(shared: &SharedState, thread: u32, without: u32) -> Option<u32> {
    shared
        .gui
        .windows
        .iter()
        .filter(|w| w.hwnd != without && !is_default(w) && thread_of(shared, w) == thread)
        .min_by_key(|w| (w.parent != 0, w.hwnd))
        .map(|w| w.hwnd)
}

fn found(shared: &SharedState, thread: u32) -> Option<u32> {
    shared.gui.windows.iter().find(|w| is_default(w) && thread_of(shared, w) == thread).map(|w| w.hwnd)
}

/// ImmGetDefaultIMEWnd: the default IME window of the thread that made
/// `hwnd` (NULL: of the calling thread). The desktop has none; another
/// process's window gets none here.
pub fn default_window(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32) -> u32 {
    if hwnd == DESKTOP_HWND {
        return 0;
    }
    if hwnd != 0 && !is_window(ctx, hwnd) {
        if crate::win32::xmsg::other_process(ctx, hwnd).is_none() {
            ctx.shared.borrow_mut().last_error = ERROR_INVALID_WINDOW_HANDLE;
        }
        return 0;
    }
    super::ensure_builtin_classes(ctx);
    let mut shared = ctx.shared.borrow_mut();
    let thread = match shared.gui.window(hwnd) {
        Some(window) => thread_of(&shared, window),
        None => match memory.current_thread() {
            0 => shared.main_thread,
            thread => thread,
        },
    };
    if let Some(window) = found(&shared, thread) {
        return window;
    }
    let Some(owner) = first_window(&shared, thread, 0) else {
        return 0;
    };
    let Some(class_id) = shared.gui.classes.iter().find(|c| c.name == CLASS).map(|c| (c.id, c.wndproc)) else {
        return 0;
    };
    let ime = shared.new_hwnd();
    let window = GuestWindow {
        hwnd: ime,
        thread,
        class: CLASS.to_owned(),
        class_id: class_id.0,
        wndproc: class_id.1,
        title: "Default IME".to_owned(),
        style: STYLE,
        owner,
        disabled: true,
        wide_created: true,
        ..GuestWindow::default()
    };
    // At the bottom of the z-order.
    shared.gui.windows.insert(0, window);
    let pid = shared.pid;
    drop(shared);
    crate::win32::kobj::with(|k| {
        k.set_window_thread(ime, thread);
        k.add_top_level(crate::win32::kobj::TopLevel {
            hwnd: ime,
            pid,
            class: CLASS.to_owned(),
            title: "Default IME".to_owned(),
            message_only: false,
            owned: true,
        });
    });
    ime
}

/// `hwnd` is about to be gone: its thread's IME window goes to another of
/// the thread's windows, or with the last of them.
pub(super) fn window_gone(ctx: &ApiContext, hwnd: u32) {
    let last = {
        let mut shared = ctx.shared.borrow_mut();
        let Some(thread) = shared.gui.window(hwnd).filter(|w| !is_default(w)).map(|w| thread_of(&shared, w)) else {
            return;
        };
        let Some(ime) = found(&shared, thread) else {
            return;
        };
        match first_window(&shared, thread, hwnd) {
            Some(next) => {
                if let Some(window) = shared.gui.window_mut(ime).filter(|w| w.owner == hwnd) {
                    window.owner = next;
                }
                None
            }
            None => Some(ime),
        }
    };
    if let Some(ime) = last {
        destroy_window_record(ctx, ime);
    }
}
