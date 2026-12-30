//! The shell's switch to a program's window: one path for every way the
//! user chooses a window at the shell (#3027): its taskbar button, a
//! grouped button's list, Win+number, Alt+Tab and Alt+Esc, a click in the
//! switcher, the launcher's "Switch to it" and the panels that name a
//! program. (A notification-area icon and a notice tell the program, which
//! brings its own window forward: `tray`.)
//!
//! The window that is activated is the program's to say
//! (`user::shell_switch`: its last active popup), under its lock. With
//! the lock busy the switch is owed (`published::Owed::switch_to`) and
//! carried out by `looks::settle_owed` once the lock is free: before, the
//! program came to the front with no window active, and the keyboard
//! reached none of them.

use super::*;
use crate::log;

impl Desktop {
    /// The taskbar button `index` of `tasks` (the buttons the last frame
    /// showed) was clicked: the window it stands for is switched to.
    pub(super) fn activate_task(&self, tasks: &[Task], index: usize) {
        if let Some(task) = tasks.get(index) {
            self.switch_to(task.window.0, task.window.1);
        }
    }

    /// Bring window `hwnd` of process `pid` (0: its first on the taskbar,
    /// as the microphone's panel names a program, #501) to the front and
    /// activate it or its last active popup.
    pub(super) fn switch_to(&self, pid: u32, hwnd: u32) {
        let mut running = RUNNING.lock().unwrap();
        let list = &mut running.0;
        let Some(at) = list.iter().position(|r| r.pid == pid && on_screen(r)) else {
            return;
        };
        let r = &list[at];
        match look_state_mut(r, Look::Act) {
            Some(mut shared) => {
                r.owed.switch_done();
                let front = otw_vm::win32::user::shell_switch(&mut shared.gui, hwnd);
                otw_vm::win32::foreground::set_by_user(pid, front);
                said(pid, hwnd, Some(front));
            }
            // Busy (#563): its windows, as they last were, come to the
            // front; which of them is activated it says when its lock is
            // free. (No window named until then: one named here would be
            // activated as it is when the foreground is handed back.)
            None => {
                r.owed.switch_to(hwnd);
                otw_vm::win32::foreground::set_by_user(pid, 0);
                said(pid, hwnd, None);
            }
        }
        stacking::follow(list);
    }
}

/// OTW_TRACE_INPUT: the switch to `hwnd` of `pid` put `front` in front
/// (None: its lock was busy, the switch is owed).
fn said(pid: u32, hwnd: u32, front: Option<u32>) {
    if otw_vm::platform::env::var("OTW_TRACE_INPUT").is_ok() {
        match front {
            Some(front) => log!("OTW kernel: [input] switch to window {hwnd:#x} of process {pid:#x}: {front:#x} is activated"),
            None => log!("OTW kernel: [input] switch to window {hwnd:#x} of process {pid:#x}: its lock is busy, the switch is owed"),
        }
    }
}

/// The switch owed to program `r` is carried out (`shared`: its state,
/// under its lock), unless the user chose something else meanwhile.
/// Whether it was.
pub(super) fn settle_switch(r: &Running, shared: &mut SharedState) -> bool {
    let Some(hwnd) = r.owed.take_switch(r.pid, otw_vm::win32::foreground::current()) else { return false };
    let front = otw_vm::win32::user::shell_switch(&mut shared.gui, hwnd);
    otw_vm::win32::foreground::set_by_user(r.pid, front);
    said(r.pid, hwnd, Some(front));
    true
}
