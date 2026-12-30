//! A row of the Components page asked for from outside the shell (#2969):
//! the kernel, for a program that did not start because the Visual C++
//! runtime is missing and brought no setup of it. The shell opens the
//! page with that row ticked the next time it looks, once a user is
//! signed in; nothing is downloaded until they press Install there.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::shell::Shell;

#[cfg(not(test))]
static ASKED: std::sync::Mutex<Option<&'static str>> = std::sync::Mutex::new(None);

// (Each test has its own: tests run side by side in one process.)
#[cfg(test)]
thread_local! {
    static ASKED: core::cell::Cell<Option<&'static str>> = const { core::cell::Cell::new(None) };
}

/// Ask for the page with the row `id` ticked (`VC_X64`, `VC_X86`, ...).
/// The last one asked for wins.
pub fn ask_for(id: &'static str) {
    #[cfg(not(test))]
    {
        *ASKED.lock().unwrap() = Some(id);
    }
    #[cfg(test)]
    ASKED.with(|asked| asked.set(Some(id)));
}

fn take() -> Option<&'static str> {
    #[cfg(not(test))]
    {
        ASKED.lock().unwrap().take()
    }
    #[cfg(test)]
    ASKED.with(|asked| asked.take())
}

impl Shell {
    /// Open the page for the row asked for, if one was and a user is
    /// signed in (it waits behind the log-on screen). Whether it opened.
    pub(super) fn open_asked_components(&mut self) -> bool {
        if self.login.is_some() {
            return false;
        }
        let Some(id) = take() else { return false };
        self.open_components_with(id);
        true
    }
}
