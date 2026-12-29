//! Whose locale setlocale chooses (#2390), as Windows answered
//! `loc2390.c` (testdata/loc2390-windows.txt, `threads`):
//!
//! - Threads share the process's locale. After `_configthreadlocale(1)`
//!   a thread has its own: a copy of the shared one, which its setlocale
//!   changes and the others' does not. `_configthreadlocale(2)` brings it
//!   back to the shared one.
//! - The answer is the thread's mode before: 1 or 2. 0 only asks. A new
//!   thread shares, whatever the mode of the one that started it.
//! - After `_configthreadlocale(-1)` (whose answer is the mode, 2) no
//!   thread's setlocale changes another's any more, while each one's mode
//!   still reads as it was; a new thread starts with the locale shared
//!   until then, and mode 2 leaves a thread the locale it has.
//! - Any other mode is an invalid parameter (`invalid_rules`).
//!
//! Only the UCRT has the function (MSVCRT.DLL does not export it), but
//! OTW's two C runtimes keep one locale between them.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

/// `_ENABLE_PER_THREAD_LOCALE` and `_DISABLE_PER_THREAD_LOCALE`.
const OWN: u32 = 1;
const SHARED: u32 = 2;

/// A thread's own locales.
#[derive(Clone, Debug)]
struct Own {
    locales: locale::Locales,
    /// It asked for them (mode 1); else it has them since mode -1.
    asked: bool,
}

/// The process's locales and the threads' own.
#[derive(Clone, Debug, Default)]
pub(crate) struct Chosen {
    shared: locale::Locales,
    threads: HashMap<u32, Own>,
    /// `_configthreadlocale(-1)`: the shared ones change no more.
    apart: bool,
    /// The names of the UCRT's alone MSVCRT's setlocale gave back.
    given: Vec<String>,
}

/// How many of `Chosen::given` are kept, the latest.
const MOST_GIVEN: usize = 32;

/// Whether MSVCRT's `setlocale(category, asked)` takes the name: one it
/// knows (`locale::msvcrt_takes`), the category's now, or one it gave the
/// program before. On Windows it gives only names it knows; here the UCRT
/// may have chosen the locale the two keep, and a program that asks for the
/// name, sets "C" and sets the name again (#2629) must get it back.
pub(crate) fn msvcrt_takes(ctx: &ApiContext, memory: &dyn GuestMemory, category: u32, asked: &str) -> bool {
    let thread = memory.current_thread();
    locale::msvcrt_takes(asked) || state(ctx, |s| s.locales.given.iter().any(|given| given == asked) || s.locales.of(thread).name(category) == asked)
}

/// MSVCRT's `setlocale(category, ...)` gave the program the category's name.
pub(crate) fn msvcrt_gave(ctx: &ApiContext, memory: &dyn GuestMemory, category: u32) {
    let thread = memory.current_thread();
    state(ctx, |s| {
        let name = s.locales.of(thread).name(category);
        if !locale::msvcrt_takes(&name) && !s.locales.given.contains(&name) {
            if s.locales.given.len() == MOST_GIVEN {
                s.locales.given.remove(0);
            }
            s.locales.given.push(name);
        }
    });
}

impl Chosen {
    /// The process's locales.
    pub(super) fn shared(&self) -> &locale::Locales {
        &self.shared
    }

    /// The locales `thread` goes by.
    pub(super) fn of(&self, thread: u32) -> &locale::Locales {
        self.threads.get(&thread).map_or(&self.shared, |own| &own.locales)
    }

    /// The locales setlocale changes on `thread`.
    pub(super) fn of_mut(&mut self, thread: u32) -> &mut locale::Locales {
        if self.apart && !self.threads.contains_key(&thread) {
            self.threads.insert(thread, Own { locales: self.shared.clone(), asked: false });
        }
        self.threads.get_mut(&thread).map_or(&mut self.shared, |own| &mut own.locales)
    }

    /// `_configthreadlocale(mode)`, one of the modes there are.
    pub(super) fn configure(&mut self, thread: u32, mode: i32) -> u32 {
        let before = if self.threads.get(&thread).is_some_and(|own| own.asked) { OWN } else { SHARED };
        match mode {
            -1 => self.apart = true,
            1 => {
                let locales = self.of(thread).clone();
                self.threads.insert(thread, Own { locales, asked: true });
            }
            2 if self.apart => {
                if let Some(own) = self.threads.get_mut(&thread) {
                    own.asked = false;
                }
            }
            2 => {
                self.threads.remove(&thread);
            }
            _ => {}
        }
        before
    }

    /// A thread has ended.
    pub(super) fn thread_exited(&mut self, thread: u32) {
        self.threads.remove(&thread);
    }
}
