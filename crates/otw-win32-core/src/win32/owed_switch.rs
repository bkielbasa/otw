//! The shell's switch to a window of a program whose lock was busy
//! (#3027).
//!
//! A click on a taskbar button, Alt+Tab or "Switch to it" is done to the
//! window meant with the program's lock: which window the switch
//! activates (its last active popup) is the program's state. With the
//! lock busy the desktop gave the program the foreground and asked it for
//! nothing: its windows came to the front, none of them active, and no
//! key reached any of them until the user clicked one. The switch is owed
//! instead, and carried out at the desktop's first look that has the lock,
//! unless the user chose something else meanwhile.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::Owed;
use crate::win32::foreground::Foreground;

impl Owed {
    fn switch(&self) -> std::sync::MutexGuard<'_, Option<u32>> {
        self.switch.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// The user switched to its window `hwnd` (0: its first on the
    /// taskbar) while its lock was busy; the last such choice counts, and
    /// an activation owed from before it (#3036) is off.
    pub fn switch_to(&self, hwnd: u32) {
        self.forget_activation();
        *self.switch() = Some(hwnd);
    }

    /// The switch owed is carried out now, or no longer wanted (as is an
    /// activation owed from before it).
    pub fn switch_done(&self) {
        self.forget_activation();
        *self.switch() = None;
    }

    /// Whether a switch waits for its lock.
    pub fn switch_waits(&self) -> bool {
        self.switch().is_some()
    }

    /// The window the switch owed to process `pid` goes to, now that its
    /// lock is had (owed no longer): `user::shell_switch`'s. None when
    /// none is owed, or `fg`, the foreground now, is no longer the one the
    /// switch left (the process's, no window named): the user went on to
    /// another program or the shell, or a window of its own took it.
    pub fn take_switch(&self, pid: u32, fg: Foreground) -> Option<u32> {
        let hwnd = self.switch().take()?;
        (fg.pid == pid && fg.hwnd == 0).then_some(hwnd)
    }
}

#[cfg(test)]
#[path = "owed_switch_tests.rs"]
mod tests;
