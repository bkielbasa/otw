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
//! And (round 2097, run 51731182485, `testdata/keys2097-windows.txt`,
//! #2097): the foreground thread's mouse buttons (left, right, the first
//! X button) and toggle bits (each key's, the locks' too) follow the
//! messages it takes like its keys; it reads its own state even with
//! nothing waiting in its queue (the left button pressed over another
//! thread's window: its own, the button up, until the deactivation that
//! click brought was taken). A thread reads the keyboard's only once a
//! key or button changed since it last did; a new thread starts with the
//! keyboard's toggle bits of the modifiers, the locks and the buttons
//! only (`take`; its down bits are taken as the keyboard's, no key was
//! held when one read).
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
//!
//! A key typed to a window that took the foreground and is still busy
//! (`bars2012.c`, run 52549077183, `testdata/bars2012-keys-windows.txt`,
//! #2577) is up in GetKeyState as the window is activated, its toggle
//! bit as before the press, though the keyboard has it down; its
//! WM_KEYDOWN says that it was up. One held since before the foreground
//! changed says in its repeat that it was down. So the keys taken from
//! here are those of before the input that still waits
//! ([`Held::before`]). (Windows' thread then has its own older state
//! until it took that input; OTW's has the key held since before down.)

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
    /// How many times a key or button went down or up: a process that
    /// took the keys at this count has nothing new to take (`before_reading`).
    pub changes: u64,
    /// How many times each key went down since it was last up: more than
    /// once, it repeats (`before`, `repeats`).
    presses: [u8; 256],
    /// The key or button that went down or up last.
    last: u8,
}

/// `vk`, Shift, Ctrl and Alt without a side as the left one (as
/// `keystate::change` takes them).
fn one_side(vk: u32) -> u32 {
    super::sided(vk & 0xFF, false)
}

impl Held {
    const fn new() -> Self {
        Self { keys: [0; 256], alt_with_key: false, mouse: false, recent: [false; 256], changes: 0, presses: [0; 256], last: 0 }
    }

    /// Whether what the keyboard told last is a key that was down already
    /// going down: one held, that repeats. (A box of the shell's asks,
    /// #3012: a key held since before it came is no answer to it.)
    pub fn repeats(&self) -> bool {
        self.presses[self.last as usize] > 1
    }

    /// The keyboard before `waiting` (keys and buttons that went down or
    /// up, in order, all told of here): each of them down or up, and
    /// every toggle bit, as it was then. A key whose first change waiting
    /// is a press was up, unless it went down more often since it was
    /// last up than waits: then the press is a repeat.
    fn before(&self, waiting: &[(u32, bool)]) -> Self {
        let mut held = *self;
        let mut keys = self.keys.map(|state| state & 0x80);
        for (at, &(vk, down)) in waiting.iter().enumerate() {
            if waiting[..at].iter().any(|w| w.0 == vk) {
                continue;
            }
            let own = || waiting.iter().filter(|w| w.0 == vk);
            let was_down = !down || own().all(|w| w.1) && usize::from(self.presses[vk as usize & 0xFF]) > own().count();
            // (The byte without a side follows its sides'.)
            super::change(&mut keys, vk, was_down, false);
        }
        // Each press since toggled its key.
        let mut after = keys;
        for &(vk, down) in waiting {
            super::change(&mut after, vk, down, true);
        }
        held.keys = core::array::from_fn(|vk| keys[vk] | (self.keys[vk] ^ after[vk]) & 0x01);
        held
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
        self.changes += 1;
        super::change(&mut self.keys, vk, down, true);
        self.last = one_side(vk) as u8;
        let presses = &mut self.presses[self.last as usize];
        *presses = if down { presses.saturating_add(1) } else { 0 };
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
    /// How many releases of each key and button the script queued for a
    /// program that has not taken them yet (`fed`): let go already for
    /// every other program (`settled`).
    fed_up: [u8; 256],
}

/// Nothing told of the keyboard.
const UNKNOWN: Keyboard = Keyboard { held: None, desktop: false, script: false, fed_up: [0; 256] };

/// The key or button a script's event lets go (`fed`); None for another
/// event: a press, a move, a key a program typed.
fn released(event: &RawInput) -> Option<usize> {
    match *event {
        RawInput::Key { vk, down: false, given: None, .. } => Some(one_side(vk) as usize & 0xFF),
        RawInput::Button { button, down: false, .. } => Some([0x01, 0x02, 0x04][button.min(2) as usize]),
        _ => None,
    }
}

// Each unit test has its own: they run side by side.
static KEYBOARD: std::sync::Mutex<Keyboard> = std::sync::Mutex::new(UNKNOWN);

#[cfg(any(test, feature = "testing"))]
std::thread_local! {
    static TEST_KEYBOARD: core::cell::Cell<Keyboard> = const { core::cell::Cell::new(UNKNOWN) };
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

/// The mouse's buttons now (bit 0 the left, 1 the right, 2 the middle,
/// 3 and 4 the X buttons): told by the desktop.
pub fn buttons(flags: u8) {
    with(|k| {
        k.desktop = true;
        let held = k.held.get_or_insert_with(Held::new);
        for (bit, vk) in [(1u8, 0x01u32), (2, 0x02), (4, 0x04), (8, 0x05), (16, 0x06)] {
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

/// The headless runner starts a run (`spawn::new_run`): the keys its
/// script types are known from here, none before. A run before it in the
/// same host process (a test's runs one after another) may have left keys
/// down whose release was never delivered: the Alt and F4 of an Alt+F4
/// that ended its program before the script's Alt-up was fed. The next
/// run's program, taking the keyboard's keys as its window took the
/// foreground (before it read its script), had Alt held: its Ctrl+O was
/// Ctrl+Alt+O and its Open dialog never came (#2104). With the desktop
/// telling of the keyboard, its keys are the real ones and stay.
pub fn run_starts() {
    with(|k| {
        if !k.desktop {
            k.held = None;
            k.fed_up = [0; 256];
        }
    });
}

/// A key a program typed (SendInput, keybd_event) is the keyboard's at
/// once, before anyone takes its message: GetAsyncKeyState right after the
/// call says 0x8001, then 0x8000, and 0 after the release (#2287,
/// windows-oracle altmenu2286.c, `testdata/altmenu2286-windows.txt`). Told
/// as nothing keeps the key back any more (a low-level hook asked about it
/// may refuse it); its delivery, by the desktop or by a program taking its
/// input, does not tell of it again. Without a desktop what is delivered
/// tells of the rest of the keyboard from here on.
pub fn typed(event: &RawInput) {
    let RawInput::Key { vk, down, .. } = *event else { return };
    with(|k| {
        k.script |= !k.desktop;
        k.held.get_or_insert_with(Held::new).key(vk & 0xFF, down);
    });
}

/// `event` left a program's input (`user::take_input`): with a script
/// typing and no desktop, the keyboard's keys follow it now. (Not one a
/// program typed: [`typed`] told of it.)
pub fn delivered(event: &RawInput) {
    with(|k| {
        if !k.script || k.desktop {
            return;
        }
        if let Some(vk) = released(event) {
            k.fed_up[vk] = k.fed_up[vk].saturating_sub(1);
        }
        match *event {
            RawInput::Key { given: Some(_), .. } => {}
            RawInput::Key { vk, down, .. } => k.held.get_or_insert_with(Held::new).key(vk & 0xFF, down),
            RawInput::Button { button, down, .. } => k.held.get_or_insert_with(Held::new).button([0x01, 0x02, 0x04][button.min(2) as usize], down),
            _ => {}
        }
    });
}

/// The headless runner's script queued `event` for a program: a release
/// (of a key, of a button) is the keyboard's for every other program from
/// here on (`settled`), though it is told only as the program takes it
/// (`delivered`). The script's `k` queues a key's press and release at
/// once, and its `ku` may be fed while the program is still busy with the
/// key before: a program whose window took the foreground meanwhile took
/// the key as held, and its release, waiting in the first one's input,
/// never came to it (#3007).
pub fn fed(event: &RawInput) {
    with(|k| {
        if !k.script || k.desktop {
            return;
        }
        if let Some(vk) = released(event) {
            k.fed_up[vk] = k.fed_up[vk].saturating_add(1);
        }
    });
}

/// A process ended with `input` not taken: what the script typed to it
/// was typed all the same, so the keys and buttons in it are the
/// keyboard's now (`delivered`). The release of the key whose press ended
/// the program (the N of Alt+N in a "save the changes?" box, an Enter)
/// left that key held for every program after it (#3007). With a desktop
/// the keyboard was told of each key as it was typed.
pub fn process_ended<'a>(input: impl Iterator<Item = &'a RawInput>) {
    for event in input {
        delivered(event);
    }
}

/// The keyboard's keys now; None when nothing told of them.
pub fn now() -> Option<Held> {
    with(|k| k.held)
}

/// The keyboard's keys (`now`) for a program other than the ones a script
/// queued releases for (`fed`): those keys and buttons are up. `own`: how
/// many releases of each wait in the asking program's own input, which
/// are not let go for it yet. With them, whether a desktop tells.
fn settled(own: &[u8; 256]) -> Option<(Held, bool)> {
    with(|k| {
        let mut held = k.held?;
        for vk in 0..256 {
            if k.fed_up[vk] > own[vk] {
                super::change(&mut held.keys, vk as u32, false, false);
            }
        }
        Some((held, k.desktop))
    })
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
    with(|k| *k = UNKNOWN);
}

/// The keys of the mouse (its buttons, VK_LBUTTON..VK_XBUTTON2).
const MOUSE_KEYS: core::ops::RangeInclusive<usize> = 0x01..=0x06;

/// The keys whose toggle bit a new thread's state starts with
/// (`take`): Shift, Ctrl, Alt (each side too), Caps Lock, Num Lock,
/// Scroll Lock and the mouse's buttons. Measured (keys2088.c, runs
/// 51724123457 and 51731182485, round 2097): Ctrl, the left Ctrl, Shift,
/// the three locks and the left button as the keyboard's; K, A, 1, F5 and
/// Space 0 whatever the keyboard's. Alt and the other buttons were not
/// read by a new thread with their toggle on: taken as the modifiers' and
/// the left button's.
fn toggle_kept_new(vk: usize) -> bool {
    matches!(vk, 0x01 | 0x02 | 0x04 | 0x05 | 0x06 | 0x10 | 0x11 | 0x12 | 0x14 | 0x90 | 0x91 | 0xA0..=0xA5)
}

/// `gui`'s keys become the keyboard's (`held`): each key's down bit and
/// toggle bit, both the state GetKeyState gives and GetAsyncKeyState's;
/// the mouse's buttons too when they are told, else they stay the
/// process's. The first time (a process that never had them: on Windows
/// a new thread, keys2088.c's F and T2) the toggle bits are the
/// keyboard's only for the modifiers, the locks and the buttons
/// (`toggle_kept_new`), every other key's 0.
pub fn take(gui: &mut GuiState, held: &Held) {
    let new = gui.keyboard_seen.is_none();
    gui.keyboard_seen = Some(held.changes);
    for vk in 0..256 {
        if MOUSE_KEYS.contains(&vk) && !held.mouse {
            continue;
        }
        let from = if new && !toggle_kept_new(vk) { held.keys[vk] & 0x80 } else { held.keys[vk] & 0x81 };
        for keys in [&mut gui.keys, &mut gui.async_keys] {
            if let Some(state) = keys.get_mut(vk) {
                *state = *state & !0x81 | from;
            }
        }
    }
    gui.alt_with_key = held.alt_with_key;
}

/// A window of process `pid` (whose state `gui` is) took the foreground,
/// `generation` its count of changes now (`foreground::Foreground`): if
/// the foreground was another process's (or the shell's) since this one's
/// keys were last the keyboard's, they become the keyboard's now (`take`),
/// as on Windows. Whether they did. The keys and buttons that still wait
/// in its input are not down (or up) yet (#2577).
pub fn foreground_taken(gui: &mut GuiState, generation: u64) -> bool {
    // (The first time, a new thread's: `take`.)
    if gui.keyboard_generation == generation {
        return false;
    }
    gui.keyboard_generation = generation;
    retake(gui)
}

/// A window of the process whose state `gui` is took the foreground, and
/// none of its windows had it before though the foreground was still its
/// own (its only window went and the next one came: a dialog answered
/// before the program's window is made). With nothing waiting for it,
/// its keys are the keyboard's (`take`): what came up meanwhile came up
/// for no window of it (keys2088.c: a thread with no window reads the
/// keyboard's). Whether they became the keyboard's.
pub fn foreground_regained(gui: &mut GuiState) -> bool {
    !key_input_waits(gui) && retake(gui)
}

fn retake(gui: &mut GuiState) -> bool {
    let mut own = [0u8; 256];
    for vk in gui.input.iter().filter_map(released) {
        own[vk] = own[vk].saturating_add(1);
    }
    let Some((held, desktop)) = settled(&own) else { return false };
    // (What a script types is told of only as it is delivered, but for
    // what a program typed: `typed`.)
    let waiting: Vec<(u32, bool)> = gui
        .input
        .iter()
        .filter_map(|event| match *event {
            RawInput::Key { vk, down, given, .. } if desktop || given.is_some() => Some((one_side(vk), down)),
            RawInput::Button { button, down, .. } if desktop && held.mouse => Some(([0x01, 0x02, 0x04][button.min(2) as usize], down)),
            _ => None,
        })
        .collect();
    take(gui, &held.before(&waiting));
    true
}

/// Key or button input waits for the process: a key or button that has
/// not become a message yet, or a key or button message not taken
/// (keys2088.c round 2097: B, the left button pressed over its window
/// and not taken, read its own state, the button up).
fn key_input_waits(gui: &GuiState) -> bool {
    use crate::win32::user::{WM_KEYDOWN, WM_SYSKEYUP};
    gui.input.iter().any(|e| matches!(e, RawInput::Key { .. } | RawInput::Button { .. }))
        || gui.queue.iter().any(|m| (WM_KEYDOWN..=WM_SYSKEYUP).contains(&m.message) || super::button_of(m).is_some())
}

/// Process `pid` (whose state `gui` is) reads its key state (GetKeyState,
/// GetKeyboardState), the foreground's process being `foreground`: one
/// that is not the foreground and has no key input waiting reads the
/// keyboard's (`take`), as a Windows thread whose window is not the
/// foreground does, when a key or button changed since it last took them
/// (keys2088.c round 2097: threads made before any key went down read
/// their first state, K's toggle 0 though the keyboard's was on, until
/// one did). Whether its keys became the keyboard's.
pub fn before_reading(gui: &mut GuiState, pid: u32, foreground: u32) -> bool {
    if foreground == pid || key_input_waits(gui) {
        return false;
    }
    match settled(&[0; 256]).map(|(held, _)| held) {
        Some(held) if gui.keyboard_seen != Some(held.changes) => {
            take(gui, &held);
            true
        }
        _ => false,
    }
}

#[cfg(test)]
#[path = "held_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "held3007_tests.rs"]
mod tests3007;
