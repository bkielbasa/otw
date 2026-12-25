//! Three things of the session's that a program may set (#2261): the
//! double-click time (SetDoubleClickTime), whether the mouse buttons are
//! swapped (SwapMouseButton) and system colours (SetSysColors). As on
//! Windows they are the session's, not a process's: one store for every
//! process (`sessionparams` says why one copy serves them all); unit
//! tests' processes share their test thread's.
//!
//! As Windows answered `gui2261.c` (smallapi/testdata/
//! gui2261-windows-x64.txt): a double-click time of 0 is the default 500
//! ms and one above 5000 is 5000; a colour index past the last is left
//! out without failing.
//!
//! The buttons are not swapped in what the mouse sends yet (the issue
//! lists it): SwapMouseButton and SM_SWAPBUTTON only keep the setting.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use core::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, PoisonError};

use crate::win32::gfx::Rgb;

/// COLOR_MENUBAR, the last system colour, and one more.
pub const COLOURS: usize = 31;
/// The double-click time Windows starts with, in milliseconds.
pub const DEFAULT_DOUBLE_CLICK: u32 = 500;
/// The longest double-click time Windows keeps.
pub const LONGEST_DOUBLE_CLICK: u32 = 5000;

#[derive(Clone, Copy, Debug)]
struct Small {
    double_click: u32,
    swapped: bool,
    colours: [Option<Rgb>; COLOURS],
}

impl Small {
    const START: Small = Small { double_click: DEFAULT_DOUBLE_CLICK, swapped: false, colours: [None; COLOURS] };
}

static SESSION: Mutex<Small> = Mutex::new(Small::START);
/// A colour was set: `colour` looks only then.
static COLOURED: AtomicBool = AtomicBool::new(false);

#[cfg(any(test, feature = "testing"))]
std::thread_local! {
    /// Each unit test's session (they run side by side).
    static TEST_SESSION: core::cell::RefCell<Small> = const { core::cell::RefCell::new(Small::START) };
}

fn with<R>(change: impl FnOnce(&mut Small) -> R) -> R {
    #[cfg(any(test, feature = "testing"))]
    if crate::unit_tests() {
        return TEST_SESSION.with(|s| change(&mut s.borrow_mut()));
    }
    change(&mut SESSION.lock().unwrap_or_else(PoisonError::into_inner))
}

/// GetDoubleClickTime.
pub fn double_click_time() -> u32 {
    with(|s| s.double_click)
}

/// SetDoubleClickTime.
pub fn set_double_click_time(milliseconds: u32) {
    let kept = match milliseconds {
        0 => DEFAULT_DOUBLE_CLICK,
        ms => ms.min(LONGEST_DOUBLE_CLICK),
    };
    with(|s| s.double_click = kept);
}

/// SM_SWAPBUTTON.
pub fn buttons_swapped() -> bool {
    with(|s| s.swapped)
}

/// SwapMouseButton: whether they were swapped before.
pub fn swap_buttons(swapped: bool) -> bool {
    with(|s| core::mem::replace(&mut s.swapped, swapped))
}

/// The colour SetSysColors gave system colour `index`, if it gave one.
pub fn colour(index: u32) -> Option<Rgb> {
    #[cfg(any(test, feature = "testing"))]
    if crate::unit_tests() {
        return with(|s| s.colours.get(index as usize).copied().flatten());
    }
    if !COLOURED.load(Ordering::Acquire) {
        return None;
    }
    with(|s| s.colours.get(index as usize).copied().flatten())
}

/// SetSysColors of one colour: false for an index that is none.
pub fn set_colour(index: u32, rgb: Rgb) -> bool {
    let set = with(|s| s.colours.get_mut(index as usize).map(|slot| *slot = Some(rgb)).is_some());
    if set {
        COLOURED.store(true, Ordering::Release);
    }
    set
}
