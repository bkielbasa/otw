//! The keys held on the keyboard now, whoever has it (the desktop's
//! keyboard: a program's, the shell's), and what a program's key state
//! is when it is not the one typed to.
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
//! And (`keys2088.c`, run 51724123457, `testdata/keys2088-windows.txt`,
//! #2088): a thread whose window is not the foreground one (a thread of
//! the same process with a window, one with a queue and no window, a new
//! thread, another process) reads the keyboard in GetKeyState and
//! GetKeyboardState at once, with no message read: each key's down bit
//! and its toggle bit (flipped by each press, Ctrl's and K's too), and
//! the mouse's buttons. Not while key input still waits in its queue: it
//! reads its own state (as of the key messages it took) until it has
//! taken them, then the keyboard's again. The foreground thread's state
//! follows the messages it takes (`keystate::taken`). GetAsyncKeyState's
//! low bit (pressed since the last call) is one for everybody: the first
//! caller after the press gets it, of whatever thread or process, and a
//! change of foreground window clears it.
//!
//! OTW's processes each keep their own state of the keys
//! (`GuiState::keys`, `GuiState::async_keys`), made of the keys routed to
//! them. The desktop tells this module of every key of the keyboard
//! ([`pressed`]) and the mouse's buttons ([`buttons`]) before it decides
//! whose they are; the headless runner's script feeds it as each of its
//! keys and buttons is delivered, taken from the program's input
//! ([`delivered`]), not when the script queues it (a `k` queues the key's
//! press and release at once). A process whose window takes the
//! foreground from another process (or from the shell) takes the keys
//! held from here ([`foreground_taken`]), and one that is not the
//! foreground takes them as it reads them ([`before_reading`]). Without
//! a desktop or a script (unit tests that do not say so) nothing is known
//! here and a process keeps its own.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::win32::{GuiState, RawInput};

/// The keyboard's keys.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Held {
    /// Each virtual key's state (bit 0x80: down; bit 0x01: toggled by
    /// each press), the left and right Shift, Ctrl and Alt as their own
    /// and the one without a side.
    pub keys: [u8; 256],
    /// Another key went down since Alt did (`alt_with_key`).
    pub alt_with_key: bool,
    /// The mouse's buttons (VK_LBUTTON, VK_RBUTTON, VK_MBUTTON) are told
    /// too: they are in `keys`.
    pub mouse: bool,
    /// Each key pressed since GetAsyncKeyState last asked of it.
    pub recent: [bool; 256],
}

impl Held {
    const fn new() -> Self {
        Self { keys: [0; 256], alt_with_key: false, mouse: false, recent: [false; 256] }
    }

    /// `vk` (a side's, or the one without a side) went down or up.
    pub fn key(&mut self, vk: u32, down: bool) {
        let alt_before = self.keys[0x12] & 0x80 != 0;
        self.change(vk, down);
        alt_with_key(&mut self.alt_with_key, alt_before, super::generic(vk & 0xFF), down);
    }

    /// A mouse button (VK_LBUTTON, VK_RBUTTON, VK_MBUTTON) went down or up.
    pub fn button(&mut self, vk: u32, down: bool) {
        self.mouse = true;
        self.change(vk, down);
    }

    fn change(&mut self, vk: u32, down: bool) {
        let before = self.keys;
        super::change(&mut self.keys, vk, down, true);
        if down {
            self.recent[vk as usize & 0xFF] = true;
            for (at, (&was, &now)) in before.iter().zip(self.keys.iter()).enumerate() {
                if was & 0x80 == 0 && now & 0x80 != 0 {
                    self.recent[at] = true;
                }
            }
        }
    }

    /// GetAsyncKeyState of `vk`: 0x8000 while it is down, bit 0 when it
    /// was pressed since the last call (which this one is).
    pub fn asked(&mut self, vk: usize) -> u16 {
        let state = super::side_state(&self.keys, vk).unwrap_or(self.keys[vk & 0xFF]);
        let recent = core::mem::take(&mut self.recent[vk & 0xFF]);
        (if state & 0x80 != 0 { 0x8000 } else { 0 }) | u16::from(recent)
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

/// What is known of the keyboard, and who tells of it.
#[derive(Clone, Copy)]
struct Keyboard {
    /// None: nothing told of it.
    held: Option<Held>,
    /// The desktop tells of its keys (`pressed`): delivered input is not
    /// told again.
    desktop: bool,
    /// The headless runner's script types (`fed_by_script`): its keys are
    /// told as they are delivered.
    script: bool,
}

// Each unit test has its own: they run side by side.
static KEYBOARD: std::sync::Mutex<Keyboard> = std::sync::Mutex::new(Keyboard { held: None, desktop: false, script: false });

#[cfg(any(test, feature = "testing"))]
std::thread_local! {
    static TEST_KEYBOARD: core::cell::Cell<Keyboard> = const { core::cell::Cell::new(Keyboard { held: None, desktop: false, script: false }) };
}

fn with<R>(f: impl FnOnce(&mut Keyboard) -> R) -> R {
    #[cfg(any(test, feature = "testing"))]
    if crate::unit_tests() {
        return TEST_KEYBOARD.with(|cell| {
            let mut keyboard = cell.get();
            let result = f(&mut keyboard);
            cell.set(keyboard);
            result
        });
    }
    f(&mut KEYBOARD.lock().unwrap())
}

/// A key of the keyboard went down or up (`vk`: a side's Shift, Ctrl or
/// Alt, VK_LSHIFT..VK_RMENU, or any other virtual key), whoever gets it:
/// told by the desktop, before the shell or a program takes it.
pub fn pressed(vk: u32, down: bool) {
    with(|k| {
        k.desktop = true;
        k.held.get_or_insert_with(Held::new).key(vk, down);
    });
}

/// The mouse's buttons now (bit 0 the left, 1 the right, 2 the middle):
/// told by the desktop.
pub fn buttons(flags: u8) {
    with(|k| {
        k.desktop = true;
        let held = k.held.get_or_insert_with(Held::new);
        for (bit, vk) in [(1u8, 0x01u32), (2, 0x02), (4, 0x04)] {
            let down = flags & bit != 0;
            if !held.mouse || (held.keys[vk as usize] & 0x80 != 0) != down {
                held.button(vk, down);
            }
        }
    });
}

/// The headless runner's script types: its keys and buttons are the
/// keyboard's as they are delivered (`delivered`).
pub fn fed_by_script() {
    with(|k| k.script = true);
}

/// `event` left a program's input (`user::take_input`): with a script
/// typing and no desktop, the keyboard's keys follow it now.
pub fn delivered(event: &RawInput) {
    with(|k| {
        if !k.script || k.desktop {
            return;
        }
        match *event {
            RawInput::Key { vk, down, .. } => k.held.get_or_insert_with(Held::new).key(vk & 0xFF, down),
            RawInput::Button { button, down, .. } => k.held.get_or_insert_with(Held::new).button([0x01, 0x02, 0x04][button.min(2) as usize], down),
            _ => {}
        }
    });
}

/// The keyboard's keys now; None when nothing told of them.
pub fn now() -> Option<Held> {
    with(|k| k.held)
}

/// GetAsyncKeyState of `vk` from the keyboard (`Held::asked`); None when
/// nothing told of it (or of the mouse, for one of its buttons).
pub fn asked(vk: usize) -> Option<u16> {
    with(|k| {
        let held = k.held.as_mut()?;
        if MOUSE_KEYS.contains(&(vk & 0xFF)) && !held.mouse {
            return None;
        }
        Some(held.asked(vk))
    })
}

/// The foreground window changed: no key was pressed since for
/// GetAsyncKeyState (keys2088.c: K pressed, then SetForegroundWindow, and
/// its next GetAsyncKeyState has no bit 0).
pub fn foreground_changed() {
    with(|k| {
        if let Some(held) = k.held.as_mut() {
            held.recent = [false; 256];
        }
    });
}

/// A unit test's keyboard: nothing told of it again.
#[cfg(any(test, feature = "testing"))]
pub fn forget() {
    with(|k| *k = Keyboard { held: None, desktop: false, script: false });
}

/// The keys of the mouse (its buttons, VK_LBUTTON..VK_XBUTTON2).
const MOUSE_KEYS: core::ops::RangeInclusive<usize> = 0x01..=0x06;

/// `gui`'s keys become the keyboard's (`held`): each key's down bit and
/// toggle bit, both the state GetKeyState gives and GetAsyncKeyState's
/// (the lock keys' toggles are the keyboard's lights anyway,
/// `user::set_lock_toggles`); the mouse's buttons too when they are told,
/// else they stay the process's.
pub fn take(gui: &mut GuiState, held: &Held) {
    for vk in 0..256 {
        if MOUSE_KEYS.contains(&vk) && !held.mouse {
            continue;
        }
        for keys in [&mut gui.keys, &mut gui.async_keys] {
            if let Some(state) = keys.get_mut(vk) {
                *state = *state & !0x81 | held.keys[vk] & 0x81;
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

/// Key input waits for the process: a key that has not become a message
/// yet, or a key message not taken.
fn key_input_waits(gui: &GuiState) -> bool {
    use crate::win32::user::{WM_KEYDOWN, WM_SYSKEYUP};
    gui.input.iter().any(|e| matches!(e, RawInput::Key { .. })) || gui.queue.iter().any(|m| (WM_KEYDOWN..=WM_SYSKEYUP).contains(&m.message))
}

/// Process `pid` (whose state `gui` is) reads its key state (GetKeyState,
/// GetKeyboardState), the foreground's process being `foreground`: one
/// that is not the foreground and has no key input waiting reads the
/// keyboard's (`take`), as a Windows thread whose window is not the
/// foreground does. Whether its keys became the keyboard's.
pub fn before_reading(gui: &mut GuiState, pid: u32, foreground: u32) -> bool {
    if foreground == pid || key_input_waits(gui) {
        return false;
    }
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
