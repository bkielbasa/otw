//! The keys held on the keyboard now, whoever has it (the desktop's
//! keyboard: a program's, the shell's), and what a program's key state
//! becomes when its window is handed the foreground.
//!
//! Measured on Windows Server 2025 and 2022 (windows-oracle `keys2058.c`,
//! runs 51707532892 and 51717420173, `testdata/keys2058-windows.txt`): a
//! window that gets the foreground back (another thread's window closed
//! over it, the Run dialog or Task Manager went) is activated with its
//! thread's GetKeyState already the keyboard's. It got no key-up for the
//! keys let go while another window had the keyboard, and none is typed
//! for it: no VK 0xE8, no VK 0xFF either. A key still held reads as down,
//! so the F4 of the Alt+F4 that closed the other window comes up for it as
//! WM_SYSKEYUP, Alt's own release as WM_KEYUP (#2077).
//!
//! OTW's processes each keep their own state of the keys
//! (`GuiState::keys`, `GuiState::async_keys`), made of the keys routed to
//! them. The desktop tells this module of every key of the keyboard
//! ([`pressed`]) before it decides whose it is; a process whose window
//! takes the foreground from another process (or from the shell) takes
//! the keys held from here ([`foreground_taken`]). Without a desktop (the
//! headless runner, whose scripted keys are one program's, and unit tests
//! that do not say so) nothing is known here and a process keeps its own.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::win32::GuiState;

/// The keyboard's keys.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Held {
    /// Each virtual key's state (bit 0x80: down), the left and right
    /// Shift, Ctrl and Alt as their own and the one without a side.
    pub keys: [u8; 256],
    /// Another key went down since Alt did (`alt_with_key`).
    pub alt_with_key: bool,
}

impl Held {
    const fn new() -> Self {
        Self { keys: [0; 256], alt_with_key: false }
    }

    /// `vk` (a side's, or the one without a side) went down or up.
    pub fn key(&mut self, vk: u32, down: bool) {
        let alt_before = self.keys[0x12] & 0x80 != 0;
        super::change(&mut self.keys, vk, down, false);
        alt_with_key(&mut self.alt_with_key, alt_before, super::generic(vk & 0xFF), down);
    }
}

/// Whether Alt went down with another key since (`flag`), after `vk`
/// (a key message's, VK_MENU for either Alt) went down or up, Alt down
/// before it (`alt_before`): Alt going down starts it afresh, any other key
/// going down while Alt is held sets it (Shift, Ctrl and a key typed
/// between too). Alt's own release is WM_KEYUP when it is set and
/// WM_SYSKEYUP (the menu bar's) when not; measured, keys2058.c's round
/// 2077: Alt alone, Shift then Alt, F10 are system keys up, Alt+F4, Alt+X,
/// Alt then Ctrl are not (Windows Server 2025 and 2022, run 51717420173).
pub fn alt_with_key(flag: &mut bool, alt_before: bool, vk: u32, down: bool) {
    if !down {
        return;
    }
    if vk == 0x12 {
        if !alt_before {
            *flag = false;
        }
    } else if alt_before {
        *flag = true;
    }
}

// The keyboard's keys (None: nothing told of them). Each unit test has its
// own: they run side by side.
static HELD: std::sync::Mutex<Option<Held>> = std::sync::Mutex::new(None);

#[cfg(any(test, feature = "testing"))]
std::thread_local! {
    static TEST_HELD: core::cell::Cell<Option<Held>> = const { core::cell::Cell::new(None) };
}

fn with<R>(f: impl FnOnce(&mut Option<Held>) -> R) -> R {
    #[cfg(any(test, feature = "testing"))]
    if crate::unit_tests() {
        return TEST_HELD.with(|cell| {
            let mut held = cell.get();
            let result = f(&mut held);
            cell.set(held);
            result
        });
    }
    f(&mut HELD.lock().unwrap())
}

/// A key of the keyboard went down or up (`vk`: a side's Shift, Ctrl or
/// Alt, VK_LSHIFT..VK_RMENU, or any other virtual key), whoever gets it:
/// told by the desktop, before the shell or a program takes it.
pub fn pressed(vk: u32, down: bool) {
    with(|held| held.get_or_insert_with(Held::new).key(vk, down));
}

/// The keyboard's keys now; None when nothing told of them.
pub fn now() -> Option<Held> {
    with(|held| *held)
}

/// A unit test's keyboard: nothing told of it again.
#[cfg(any(test, feature = "testing"))]
pub fn forget() {
    with(|held| *held = None);
}

/// The keys of the mouse (its buttons, VK_LBUTTON..VK_XBUTTON2): a
/// process's own state of them stays (the keyboard tells nothing of them).
const MOUSE_KEYS: core::ops::RangeInclusive<usize> = 0x01..=0x06;

/// `gui`'s keys become the keyboard's (`held`): each key's down bit, both
/// the state GetKeyState gives and GetAsyncKeyState's. A key's toggle bit
/// stays the process's (Caps Lock's and the other locks' are the
/// keyboard's lights anyway, `user::set_lock_toggles`), as do the mouse's
/// buttons.
pub fn take(gui: &mut GuiState, held: &Held) {
    for vk in 0..256 {
        if MOUSE_KEYS.contains(&vk) {
            continue;
        }
        let down = held.keys[vk] & 0x80;
        for keys in [&mut gui.keys, &mut gui.async_keys] {
            if let Some(state) = keys.get_mut(vk) {
                *state = *state & !0x80 | down;
            }
        }
    }
    gui.alt_with_key = held.alt_with_key;
}

/// A window of process `pid` (whose state `gui` is) took the foreground,
/// `generation` its count of changes now (`foreground::Foreground`): if
/// the foreground was another process's (or the shell's) since this one's
/// keys were last the keyboard's, they become the keyboard's now (`take`),
/// as on Windows. Whether they did.
pub fn foreground_taken(gui: &mut GuiState, generation: u64) -> bool {
    if gui.keyboard_generation == generation {
        return false;
    }
    gui.keyboard_generation = generation;
    match now() {
        Some(held) => {
            take(gui, &held);
            true
        }
        None => false,
    }
}

#[cfg(test)]
#[path = "held_tests.rs"]
mod tests;
