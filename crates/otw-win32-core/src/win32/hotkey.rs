//! RegisterHotKey, UnregisterHotKey and WM_HOTKEY (#2438): the keys a
//! program takes for itself whoever has the keyboard (a media player's
//! play and pause, a screenshot tool's Print Screen, a launcher's
//! shortcut, a clipboard manager's).
//!
//! As Windows Server 2022 and 2025 answered `hotkey2438.c` (two
//! processes, the keys typed by SendInput; runs 52307313893 and
//! 52308563644, `testdata/hotkey2438-windows.txt`):
//!
//! - A combination (the modifiers and the key) is one program's in the
//!   whole session: a second RegisterHotKey of it fails with
//!   ERROR_HOTKEY_ALREADY_REGISTERED (1409), from any thread or process,
//!   under the same window and id too. MOD_NOREPEAT is no part of the
//!   combination.
//! - A hot key belongs to the thread that registered it, under a window
//!   of that thread or none, and an id (any number: 0, 0xC000, 0x12345,
//!   negative ones). A second combination under the same window and id is
//!   kept beside the first; UnregisterHotKey of the window and id removes
//!   them all, and fails with ERROR_HOTKEY_NOT_REGISTERED (1419) when the
//!   calling thread has none there (another thread's, another process's).
//! - A window of another thread or process: ERROR_WINDOW_OF_OTHER_THREAD
//!   (1408); no window at all: ERROR_INVALID_WINDOW_HANDLE (1400), from
//!   UnregisterHotKey too. Modifiers other than MOD_ALT, MOD_CONTROL,
//!   MOD_SHIFT, MOD_WIN and MOD_NOREPEAT: ERROR_INVALID_FLAGS (1004). Any
//!   key number registers (0, 0xFF, 0x151, 0x1234, a modifier key).
//! - The key going down with exactly the modifiers held (either side's;
//!   one more, or one fewer, is another combination) posts WM_HOTKEY to
//!   the window, or to the thread with no window: wParam the id (a
//!   negative one sign-extended), lParam the modifiers (without
//!   MOD_NOREPEAT) and the key in its high word. Nobody gets the key
//!   going down; the window with the keyboard gets the modifiers as ever
//!   and the key coming up. A held key (each further key-down) is the hot
//!   key again; with MOD_NOREPEAT those are swallowed and post nothing.
//! - The message is a posted one: it comes in the order of the posted
//!   messages, before the input, and shows as QS_HOTKEY and
//!   QS_POSTMESSAGE in GetQueueStatus (`user::queuestatus`); it wakes a
//!   thread asleep in GetMessage or MsgWaitForMultipleObjects.
//! - A low-level keyboard hook sees the key first; one that swallows it
//!   leaves no hot key.
//! - The hot keys of a window go with it, a thread's with the thread, a
//!   process's with the process: the combination is free again.
//! - Print Screen and Alt+Print Screen can be registered (under
//!   IDHOT_SNAPDESKTOP, IDHOT_SNAPWINDOW or any id), and then the program
//!   gets WM_HOTKEY and the system takes no picture, not even when the
//!   message goes to DefWindowProc.
//! - The combinations the system or its shell took are refused with 1409
//!   like anyone's: Ctrl+Alt+Del, Alt+Tab (with Shift, with Ctrl too),
//!   Ctrl+Esc, Ctrl+Shift+Esc, Alt+F4, F12 and the shell's logo key
//!   shortcuts (which ones differs between the two Windows versions);
//!   Alt+Esc, Alt+Space, Print Screen, F10, the logo key alone and a logo
//!   key combination the shell does not use are a program's to take.
//!
//! Here the table is the session's, in one place for both producers of
//! keys: the bare-metal desktop asks [`key`] about each key once the
//! low-level hooks let it go and before the shell's own shortcuts
//! (`keymap::LogoKey::hot_key`), and a process without a desktop asks as
//! it takes a key from its input ([`next_input`]). The message goes
//! through `xmsg::deliver_to`, which wakes the process it is for.
//! [`shell_owns`] are the combinations OTW's shell keeps: registering
//! them fails as on Windows, so they never reach a program.
//!
//! Not as Windows: a hot key whose key is itself Shift, Ctrl, Alt or the
//! logo key registers and never comes; AltGr counts as Alt alone on the
//! bare-metal keyboard (Windows makes it Ctrl+Alt); and Windows wakes a
//! MsgWaitForMultipleObjects for QS_HOTKEY once more right after the hot
//! key was taken, until a GetQueueStatus.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::win32::xmsg::{self, Kind, Message};
use crate::win32::{ApiContext, GuiState, RawInput};

pub const WM_HOTKEY: u32 = 0x0312;
pub const MOD_ALT: u32 = 0x0001;
pub const MOD_CONTROL: u32 = 0x0002;
pub const MOD_SHIFT: u32 = 0x0004;
pub const MOD_WIN: u32 = 0x0008;
pub const MOD_NOREPEAT: u32 = 0x4000;
/// The modifiers that make a combination.
const MOD_KEYS: u32 = MOD_ALT | MOD_CONTROL | MOD_SHIFT | MOD_WIN;

pub const ERROR_INVALID_FLAGS: u32 = 1004;
pub const ERROR_INVALID_WINDOW_HANDLE: u32 = 1400;
pub const ERROR_WINDOW_OF_OTHER_THREAD: u32 = 1408;
pub const ERROR_HOTKEY_ALREADY_REGISTERED: u32 = 1409;
pub const ERROR_HOTKEY_NOT_REGISTERED: u32 = 1419;

/// A registered hot key.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct HotKey {
    pid: u32,
    /// The thread that registered it (its window's).
    thread: u32,
    /// 0: the thread's own.
    hwnd: u32,
    id: i32,
    /// With MOD_NOREPEAT, as given.
    mods: u32,
    vk: u32,
}

/// The session's hot keys, and the keyboard as the key path told of it.
#[derive(Debug)]
struct Table {
    keys: Vec<HotKey>,
    /// The modifier keys held: a bit a side (`modifier_bit`).
    held: u8,
    /// The other keys held (a hot key's repeats).
    down: [u64; 4],
    /// A hot key was taken since Alt went down: a key pressed under Alt,
    /// though nobody got it (`alt_had_hot_key`).
    under_alt: bool,
}

impl Table {
    const fn new() -> Self {
        Self { keys: Vec::new(), held: 0, down: [0; 4], under_alt: false }
    }

    fn mods(&self) -> u32 {
        let side = |bits: u8, modifier: u32| if self.held & bits != 0 { modifier } else { 0 };
        side(0x03, MOD_SHIFT) | side(0x0C, MOD_CONTROL) | side(0x30, MOD_ALT) | side(0xC0, MOD_WIN)
    }

    /// A key went down or up: None, it is nobody's hot key; else the hot
    /// key to tell of (None: a repeat of one with MOD_NOREPEAT).
    fn key(&mut self, vk: u32, down: bool) -> Option<Option<HotKey>> {
        if let Some(bit) = modifier_bit(vk) {
            if down {
                if bit & 0x30 != 0 && self.held & 0x30 == 0 {
                    self.under_alt = false;
                }
                self.held |= bit;
            } else {
                self.held &= !bit;
            }
            return None;
        }
        let (word, bit) = ((vk >> 6) as usize & 3, 1u64 << (vk & 63));
        let repeat = self.down[word] & bit != 0;
        if !down {
            self.down[word] &= !bit;
            return None;
        }
        self.down[word] |= bit;
        let mods = self.mods();
        let hot = *self.keys.iter().find(|k| k.vk == vk && k.mods & MOD_KEYS == mods)?;
        self.under_alt |= mods & MOD_ALT != 0;
        Some((!repeat || hot.mods & MOD_NOREPEAT == 0).then_some(hot))
    }
}

/// Shift, Ctrl, Alt and the logo key, each side its bit (a key named
/// without its side is the left one).
fn modifier_bit(vk: u32) -> Option<u8> {
    Some(match vk {
        0x10 | 0xA0 => 0x01,
        0xA1 => 0x02,
        0x11 | 0xA2 => 0x04,
        0xA3 => 0x08,
        0x12 | 0xA4 => 0x10,
        0xA5 => 0x20,
        0x5B => 0x40,
        0x5C => 0x80,
        _ => return None,
    })
}

static TABLE: std::sync::Mutex<Table> = std::sync::Mutex::new(Table::new());

// Unit tests run side by side: each thread its own session.
#[cfg(any(test, feature = "testing"))]
std::thread_local! {
    static TEST_TABLE: std::cell::RefCell<Table> = const { std::cell::RefCell::new(Table::new()) };
}

fn with<R>(f: impl FnOnce(&mut Table) -> R) -> R {
    #[cfg(any(test, feature = "testing"))]
    if crate::unit_tests() {
        return TEST_TABLE.with(|t| f(&mut t.borrow_mut()));
    }
    f(&mut TABLE.lock().unwrap_or_else(std::sync::PoisonError::into_inner))
}

/// The combinations OTW's shell and desktop keep for themselves
/// (`baremetal/src/desktop.rs` `key_event`, the shell's `logo_shortcut`
/// and screenshot keys): as on Windows they are taken already. Print
/// Screen without the logo key, Alt+Space (the launcher's, unless the
/// user chose other keys), Alt+Esc and any other logo key combination
/// are a program's to take, as Windows gives them.
pub fn shell_owns(mods: u32, vk: u32) -> bool {
    let (alt, ctrl, shift) = (mods & MOD_ALT != 0, mods & MOD_CONTROL != 0, mods & MOD_SHIFT != 0);
    if mods & MOD_WIN == 0 {
        return match vk {
            // Ctrl+Alt+Del.
            0x2E => ctrl && alt && !shift,
            // Alt+Tab, Alt+Shift+Tab, Ctrl+Alt+Tab.
            0x09 => alt,
            // Ctrl+Esc, Ctrl+Shift+Esc.
            0x1B => ctrl && !alt,
            // Alt+F4.
            0x73 => alt && !ctrl && !shift,
            // F12 (Windows keeps it for a debugger).
            0x7B => mods & MOD_KEYS == 0,
            _ => false,
        };
    }
    match vk {
        // Win+A, Win+B, Win+N, Win+R.
        0x41 | 0x42 | 0x4E | 0x52 => !alt,
        // Win+Alt+D.
        0x44 => alt,
        // Win+E, Win+I.
        0x45 | 0x49 => !alt && !ctrl && !shift,
        // Win+V, Win+Shift+V.
        0x56 => !alt && (shift || !ctrl),
        // Win+1 to Win+9, Win+T.
        0x31..=0x39 | 0x54 => !alt && !ctrl,
        // Win+Shift+S.
        0x53 => shift,
        // Win+Space (and with Shift), Win+Print Screen.
        0x20 | 0x2C => true,
        _ => false,
    }
}

/// Whose a window given to RegisterHotKey or UnregisterHotKey is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Window {
    /// NULL: the calling thread's own hot key.
    Thread,
    /// A window of the calling thread.
    Own,
    /// A window of another thread, or of another process.
    Other,
    /// No window.
    Missing,
}

/// Whose `hwnd` is for `thread` of the calling process.
pub fn whose(ctx: &ApiContext, thread: u32, hwnd: u32) -> Window {
    if hwnd == 0 {
        return Window::Thread;
    }
    match ctx.shared.borrow().gui.window(hwnd).map(|w| w.thread) {
        Some(owner) if owner == thread || owner == 0 => Window::Own,
        Some(_) => Window::Other,
        None if crate::win32::kobj::window_process(hwnd).is_some() => Window::Other,
        None => Window::Missing,
    }
}

/// RegisterHotKey by `thread` of process `pid`.
pub fn register(pid: u32, thread: u32, hwnd: u32, window: Window, id: i32, mods: u32, vk: u32) -> Result<(), u32> {
    match window {
        Window::Missing => return Err(ERROR_INVALID_WINDOW_HANDLE),
        Window::Other => return Err(ERROR_WINDOW_OF_OTHER_THREAD),
        Window::Thread | Window::Own => {}
    }
    if mods & !(MOD_KEYS | MOD_NOREPEAT) != 0 {
        return Err(ERROR_INVALID_FLAGS);
    }
    if shell_owns(mods, vk) {
        return Err(ERROR_HOTKEY_ALREADY_REGISTERED);
    }
    with(|t| {
        if t.keys.iter().any(|k| k.vk == vk && k.mods & MOD_KEYS == mods & MOD_KEYS) {
            return Err(ERROR_HOTKEY_ALREADY_REGISTERED);
        }
        t.keys.push(HotKey { pid, thread, hwnd, id, mods, vk });
        Ok(())
    })
}

/// UnregisterHotKey by `thread` of process `pid`: every combination it
/// registered under the window and id.
pub fn unregister(pid: u32, thread: u32, hwnd: u32, window: Window, id: i32) -> Result<(), u32> {
    if window == Window::Missing {
        return Err(ERROR_INVALID_WINDOW_HANDLE);
    }
    with(|t| {
        let before = t.keys.len();
        t.keys.retain(|k| !(k.pid == pid && k.thread == thread && k.hwnd == hwnd && k.id == id));
        if t.keys.len() == before { Err(ERROR_HOTKEY_NOT_REGISTERED) } else { Ok(()) }
    })
}

/// A window was destroyed: its hot keys go.
pub fn window_destroyed(pid: u32, hwnd: u32) {
    with(|t| t.keys.retain(|k| !(k.pid == pid && k.hwnd == hwnd)));
}

/// A thread ended: its hot keys go, its windows' too.
pub fn thread_ended(pid: u32, thread: u32) {
    with(|t| t.keys.retain(|k| !(k.pid == pid && k.thread == thread)));
}

/// A process ended.
pub fn process_ended(pid: u32) {
    with(|t| t.keys.retain(|k| k.pid != pid));
}

/// The message a hot key posts, for the process it is registered in.
fn message(hot: &HotKey) -> Message {
    Message {
        id: 0,
        from: 0,
        // (A thread's own: `xmsg::take` queues it for this thread.)
        thread: hot.thread,
        hwnd: hot.hwnd,
        message: WM_HOTKEY,
        wparam: hot.id as u32,
        lparam: (hot.vk & 0xFFFF) << 16 | hot.mods & MOD_KEYS,
        // (The id sign-extended, for a 64-bit program.)
        high: (if hot.id < 0 { u32::MAX } else { 0 }, 0),
        wide: true,
        kind: Kind::Posted,
        data: None,
    }
}

/// A key of the keyboard (virtual key `vk`, with its side for Shift,
/// Ctrl, Alt and the logo key) went down or up, the low-level hooks let
/// it go: whether it is a hot key's, told to the program that registered
/// it and nobody else's. Every key is told here, the modifiers too.
pub fn key(vk: u32, down: bool) -> bool {
    let Some(hot) = with(|t| t.key(vk & 0xFF, down)) else { return false };
    if let Some(hot) = hot {
        xmsg::deliver_to(hot.pid, message(&hot));
    }
    true
}

/// Key `vk` went down and a low-level hook kept it. With Ctrl and Alt held
/// it is a key pressed under Alt all the same: Alt comes up as WM_KEYUP
/// (hotkey2438.c, "a low-level hook that swallows K"), where Ctrl and Alt
/// with nothing between end in WM_SYSKEYUP (altmenu2286.c, #2287). Under
/// Alt alone it is not measured and changes nothing.
pub fn swallowed(vk: u32) {
    with(|t| t.under_alt |= modifier_bit(vk & 0xFF).is_none() && t.mods() & (MOD_ALT | MOD_CONTROL) == MOD_ALT | MOD_CONTROL);
}

/// Whether a hot key was taken since Alt went down (or [`swallowed`] told
/// of a key). Alt's release is then
/// WM_KEYUP for the window with the keyboard, as after any key pressed
/// under it, not the WM_SYSKEYUP that opens a menu bar (hotkey2438.c:
/// Ctrl, Alt, the hot key's K, and Alt comes up as WM_KEYUP). Told of the
/// keyboard as it is now: a program that takes its keys late, after Alt
/// went down again, is told of the later press.
pub fn alt_had_hot_key() -> bool {
    with(|t| t.under_alt)
}

/// The next event of a process's input that is not a hot key's: without
/// a desktop (the headless runner, SendInput there) the keys are asked
/// about as the process takes them.
pub fn next_input(gui: &mut GuiState) -> Option<RawInput> {
    loop {
        let event = gui.pop_input()?;
        match event {
            RawInput::Key { vk, down, .. } if !desktop_asks() && key(vk, down) => {}
            _ => return Some(event),
        }
    }
}

/// Whether a desktop routes the keys and has asked about them already.
fn desktop_asks() -> bool {
    #[cfg(test)]
    if TEST_DESKTOP.with(|desktop| desktop.get()) {
        return true;
    }
    crate::win32::llhook::has_desktop()
}

#[cfg(test)]
std::thread_local! {
    /// A test plays the desktop: it asks about the keys itself.
    static TEST_DESKTOP: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// For tests: whether the test asks about the keys as a desktop does.
#[cfg(test)]
pub fn testing_desktop(asks: bool) {
    TEST_DESKTOP.with(|desktop| desktop.set(asks));
}

/// For tests: a session with no hot key and no key held.
#[cfg(test)]
pub fn testing_reset() {
    with(|t| *t = Table::new());
}

#[cfg(test)]
#[path = "hotkey_tests.rs"]
mod tests;
