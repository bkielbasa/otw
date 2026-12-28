//! Which program does not respond, where the user would close it.

use super::*;

impl Desktop {
    /// The process with the keyboard, if its window in front does not
    /// respond (#872): its lock busy for five seconds (#563), or the
    /// window's thread stopped looking for messages.
    pub(super) fn hung_in_front(&self) -> Option<u32> {
        let id = self.keyboard_program_id()?;
        let now = otw_vm::win32::procs::now();
        let front = otw_vm::win32::foreground::current().hwnd;
        let running = RUNNING.lock().unwrap();
        let r = running.0.iter().find(|r| r.id == id)?;
        let hung = match look_state(r, Look::Input) {
            Some(shared) => otw_vm::win32::procs::front_window_hung(&shared, front, now).then_some(shared.pid),
            None => self.kept.get(&r.id).is_some_and(|k| k.hung(otw_vm::win32::procs::heartbeat_of(r.pid).as_deref(), Some(front), None, now)).then_some(r.pid),
        };
        hung
    }

    /// The process whose window at (x, y) does not respond, if it does
    /// not: one whose windows are drawn as they last were, its lock busy
    /// for five seconds (#563), or one that stopped looking for messages.
    pub(super) fn hung_at(&self, x: i32, y: i32) -> Option<u32> {
        let now = otw_vm::win32::procs::now();
        let running = RUNNING.lock().unwrap();
        for r in running.0.iter().rev() {
            if !on_screen(r) {
                continue;
            }
            let Some(shared) = look_state(r, Look::Input) else {
                if let Some(k) = self.kept.get(&r.id).filter(|k| k.view.contains(x, y)) {
                    return k.hung(otw_vm::win32::procs::heartbeat_of(r.pid).as_deref(), None, Some((x, y)), now).then_some(r.pid);
                }
                continue;
            };
            if let Some(hwnd) = top_level_at(&shared.gui, x, y) {
                let thread = shared.gui.window(hwnd).map_or(0, |w| w.thread);
                return shared.procs.heartbeat.hung(thread, now).then_some(shared.pid);
            }
        }
        None
    }
}
