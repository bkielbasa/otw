//! What becomes of the programs' active windows: made inactive, and made
//! active again after a dialog of the shell's; owed to a program whose lock
//! is busy (#563, #3036) and settled by `looks::settle_owed`. (The user's
//! switch to a window is `switching`'s, #3027.)

use super::*;

/// Make every program's active window inactive (each program's own thread
/// sends the messages).
pub(super) fn deactivate_programs() {
    // The shell (OTW's own) has the foreground now.
    otw_vm::win32::foreground::set_by_user(0, 0);
    let running = RUNNING.lock().unwrap();
    for r in &running.0 {
        deactivate(r);
    }
}

/// Make a program's active window inactive (once it gives its lock up,
/// if it keeps it now: #563).
pub(super) fn deactivate(r: &Running) {
    match look_state_mut(r, Look::Other) {
        Some(mut shared) => {
            r.owed.forget_activation();
            if shared.gui.active_hwnd != 0 {
                shared.gui.pending_deactivate = true;
                drop(shared);
                // Its active window's thread hears it, even waiting in
                // MsgWaitForMultipleObjects (#713).
                otw_vm::win32::kobj::wake(r.pid, otw_vm::win32::kobj::KEY_MESSAGES);
            }
        }
        None => r.owed.owe_deactivation(),
    }
}

impl Desktop {
    /// A dialog of the shell's over window `hwnd` of process `pid` closed:
    /// the window is activated again, unless it was minimized meanwhile
    /// (Windows never brings a minimized window back by activating it:
    /// the desktop keeps the foreground then, #698). A program that keeps
    /// its lock has the foreground at once and hears of it when it gives
    /// the lock up (#3036).
    pub(super) fn give_back(&self, pid: u32, hwnd: u32) {
        let mut running = RUNNING.lock().unwrap();
        let list = &mut running.0;
        let Some(at) = list.iter().position(|r| r.pid == pid && on_screen(r)) else {
            return;
        };
        let owed = &list[at].owed;
        let again = match look_state_mut(&list[at], Look::Act) {
            Some(mut shared) => {
                // (A deactivation still owed is heard first.)
                owed.settle_activation(&mut shared.gui);
                otw_vm::win32::user::activate_again(&mut shared.gui, hwnd)
            }
            None => {
                owed.owe_activation(hwnd);
                true
            }
        };
        if !again {
            return;
        }
        otw_vm::win32::foreground::set_by_user(pid, hwnd);
        stacking::follow(list);
    }
}
