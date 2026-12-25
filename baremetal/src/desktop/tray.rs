//! The programs' notification-area icons on the desktop (#556): their
//! icons gathered into the taskbar when one changed
//! (`otw_vm::shell::tray_bridge` does the bookkeeping, `notifyicon` the
//! program's side), what the user does to one handed to its program, and
//! `TaskbarCreated` said once someone is at the desktop. As every look
//! at a program, these wait for its lock a while at most (#563): a busy
//! program's icons stay as they were, and what is for it waits.

use alloc::vec::Vec;

use otw_vm::shell::tray_bridge::{Delivery, ToastDelivery};
use otw_vm::shell::TrayEvent;
use otw_vm::win32::{foreground, kobj, notifyicon};

use super::{look_state, look_state_mut, on_screen, Desktop, Look, RUNNING};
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
        // Stale only for programs whose locks were busy (#563): gathered
        // again once one gives its lock up.
        if let (false, Some(busy)) = (announce, self.tray.waiting_on(&programs)) {
            let running = RUNNING.lock().unwrap();
            let free = busy.iter().any(|id| running.0.iter().find(|r| r.id == *id).is_none_or(|r| r.lock.abandoned() || look_state(r, Look::Other).is_some()));
            if !free {
                return false;
            }
        }
        self.tray.begin(programs);
        let mut told = Vec::new();
        {
            let running = RUNNING.lock().unwrap();
            for r in running.0.iter().filter(|r| !r.background) {
                if !on_screen(r) {
                    continue;
                }
                let Some(mut shared) = look_state_mut(r, Look::Other) else {
                    if !r.lock.abandoned() {
                        self.tray.busy(r.id, r.pid, announce);
                    }
                    continue;
                };
                let pid = shared.pid;
                if self.tray.announce(r.id, announce) && notifyicon::taskbar_created(&mut shared.gui) {
                    told.push(pid);
                }
                // (What the user's choice to show its icons is kept by, #500.)
                let exe = alloc::string::String::from_utf8_lossy(&shared.program_path).into_owned();
                // (With the planes OTW keeps of its icons, #2141.)
                self.tray.add_state(r.id, &r.name, &mut shared, pid, &exe);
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
    /// Windows); a key gives it the keyboard. A program whose lock is
    /// busy gets it once it gives the lock up (#563).
    fn deliver_tray(&mut self, d: Delivery) {
        if d.keyboard {
            self.shell.focus_program();
        }
        let sent = {
            let running = RUNNING.lock().unwrap();
            let Some(r) = running.0.iter().find(|r| r.id == d.owner.program) else { return };
            // (Behind the input owed to it, if any: in order.)
            let looked = if self.tray.owes(r.id) { None } else { look_state_mut(r, Look::Input) };
            let Some(mut shared) = looked else {
                if !r.lock.abandoned() {
                    self.tray.owe(d);
                }
                return;
            };
            if d.user {
                foreground::shell_allows(d.owner.pid);
            }
            // (At its own point: logical for a DPI-unaware program, #1771.)
            let at = otw_vm::win32::virtualized::program_point(&shared.gui, d.at);
            shared.gui.tray_input(d.owner.hwnd, d.owner.id, d.input, at)
        };
        if trace() && d.input != notifyicon::TrayInput::Mouse(0x200) {
            log!("OTW kernel: [tray] {:?} at {:?} to window {:#x} icon {} of pid {:#x}: {sent}", d.input, d.at, d.owner.hwnd, d.owner.id, d.owner.pid);
        }
        if sent {
            kobj::wake(d.owner.pid, kobj::KEY_MESSAGES);
        }
    }

    /// What became of a program's WinRT toast (#584), to the program,
    /// which hears it at its next call; it is woken. One clicked may take
    /// the foreground, as on Windows. A program whose lock is busy gets
    /// it at a later step.
    fn deliver_toast(&mut self, d: ToastDelivery) {
        {
            let running = RUNNING.lock().unwrap();
            let Some(r) = running.0.iter().find(|r| r.id == d.program) else { return };
            let Some(mut shared) = look_state_mut(r, Look::Input) else {
                if !r.lock.abandoned() {
                    self.tray.owe_toast(d);
                }
                return;
            };
            if matches!(d.event, otw_vm::win32::toasts::Event::Activated(..)) {
                foreground::shell_allows(d.pid);
            }
            shared.gui.toast_event(d.event.clone());
        }
        if trace() {
            log!("OTW kernel: [tray] toast {:?} to pid {:#x}", d.event, d.pid);
        }
        kobj::wake(d.pid, kobj::KEY_MESSAGES);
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
        let mut changed = self.sync_tray();
        // A program's menu came up (its icon's, from the grid of hidden
        // icons most likely): the grid closes, as on Windows (#500).
        if self.shell.overflow_open() && super::menu_program().is_some() {
            changed |= self.shell.program_menu_shown();
        }
        for d in self.tray.take_owed() {
            self.deliver_tray(d);
        }
        for d in self.tray.take(&mut self.shell) {
            self.deliver_tray(d);
        }
        for d in self.tray.take_toast_events() {
            self.deliver_toast(d);
        }
        changed
    }

    /// The screen changed size: the icons moved.
    pub(super) fn tray_moved(&self) {
        self.tray.publish(&self.shell);
    }
}
