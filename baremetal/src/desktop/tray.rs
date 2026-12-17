//! The programs' notification-area icons on the desktop (#556): their
//! icons gathered into the taskbar when one changed
//! (`otw_vm::shell::tray_bridge` does the bookkeeping, `notifyicon` the
//! program's side), what the user does to one handed to its program, and
//! `TaskbarCreated` said once someone is at the desktop.

use alloc::vec::Vec;

use otw_vm::shell::tray_bridge::Delivery;
use otw_vm::shell::TrayEvent;
use otw_vm::win32::{foreground, kobj, notifyicon};

use super::{look_state_mut, on_screen, Desktop, Look, RUNNING};
use crate::log;

fn trace() -> bool {
    otw_vm::platform::env::var("OTW_TRACE_TRAY").is_ok()
}

impl Desktop {
    /// Gather the programs' icons again when one changed them (or a
    /// program came or went); once someone is at the desktop, tell every
    /// program the taskbar is there (`TaskbarCreated`). Whether the
    /// screen changed.
    fn sync_tray(&mut self) -> bool {
        let at_desktop = !self.shell.login_shown();
        let announce = at_desktop && !self.taskbar_announced;
        self.taskbar_announced = at_desktop;
        let programs: Vec<(u64, u64)> = RUNNING.lock().unwrap().0.iter().filter(|r| !r.background).map(|r| (r.id, r.shown.tray())).collect();
        if !announce && !self.tray.stale(&programs) {
            return false;
        }
        self.tray.begin(programs);
        let mut told = Vec::new();
        {
            let running = RUNNING.lock().unwrap();
            for r in running.0.iter().filter(|r| !r.background) {
                let Some(mut shared) = look_state_mut(r, Look::Other) else { continue };
                if !on_screen(&shared) {
                    continue;
                }
                let pid = shared.pid;
                if announce && notifyicon::taskbar_created(&mut shared.gui) {
                    told.push(pid);
                }
                self.tray.add(r.id, &mut shared.gui, pid);
            }
        }
        for pid in told {
            kobj::wake(pid, kobj::KEY_MESSAGES);
        }
        self.tray.finish(&mut self.shell);
        if trace() {
            log!("OTW kernel: [tray] {} program icon(s)", self.shell.program_icon_rects().len());
        }
        true
    }

    /// Hand `d` to its program, and wake it. A click or a key lets the
    /// program take the foreground (its menu comes up in front, as on
    /// Windows); a key gives it the keyboard.
    fn deliver_tray(&mut self, d: Delivery) {
        if d.keyboard {
            self.shell.focus_program();
        }
        let sent = {
            let running = RUNNING.lock().unwrap();
            let Some(r) = running.0.iter().find(|r| r.id == d.owner.program) else { return };
            let Some(mut shared) = look_state_mut(r, Look::Input) else { return };
            if d.user {
                foreground::shell_allows(d.owner.pid);
            }
            shared.gui.tray_input(d.owner.hwnd, d.owner.id, d.input, d.at)
        };
        if trace() && d.input != notifyicon::TrayInput::Mouse(0x200) {
            log!("OTW kernel: [tray] {:?} at {:?} to window {:#x} icon {} of pid {:#x}: {sent}", d.input, d.at, d.owner.hwnd, d.owner.id, d.owner.pid);
        }
        if sent {
            kobj::wake(d.owner.pid, kobj::KEY_MESSAGES);
        }
    }

    /// A click on program icon `index` (`PointerOutcome::Tray`) at `at`.
    pub(super) fn tray_click(&mut self, index: usize, event: TrayEvent, at: (i32, i32)) {
        if let Some(d) = self.tray.click(index, event, at) {
            self.deliver_tray(d);
        }
    }

    /// Each step: the icons, and the rest of what the shell has for
    /// their programs. Whether the screen changed.
    pub(super) fn tray_step(&mut self) -> bool {
        let changed = self.sync_tray();
        for d in self.tray.take(&mut self.shell) {
            self.deliver_tray(d);
        }
        changed
    }

    /// The screen changed size: the icons moved.
    pub(super) fn tray_moved(&self) {
        self.tray.publish(&self.shell);
    }
}
