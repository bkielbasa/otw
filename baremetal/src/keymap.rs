//! Keys, as the desktop takes them from any keyboard (PS/2 bytes, or USB
//! keys made into the same set 1 scan codes): the modifiers and lock keys
//! held, and what a key is for Windows programs (a virtual key, a
//! character) and for the shell. Caps Lock makes letters capitals (Shift
//! turns them back), Num Lock makes the keypad digits (Shift turns it
//! back to the navigation keys), as on Windows. The main block types as
//! the keyboard layout chosen says (`kbdlayout`: US, German, Polish...),
//! with AltGr and dead keys. Pure, tested on the host
//! (tests/baremetal_input.rs).

use alloc::vec::Vec;

use otw_vm::shell::{Key, Mods};
use otw_vm::win32::kbdlayout::{self, Level, Typed};
use otw_vm::win32::{KeyOrigin, RawInput};

pub const VK_CAPITAL: u32 = 0x14;
pub const VK_NUMLOCK: u32 = 0x90;
pub const VK_SCROLL: u32 = 0x91;

const CAPS_LOCK: u8 = 0x3A;
const NUM_LOCK: u8 = 0x45;
const SCROLL_LOCK: u8 = 0x46;
/// SysRq (Alt+Print Screen on a PS/2 keyboard, not extended).
const SYS_RQ: u8 = 0x54;

/// Whether a key is Print Screen (E0 37), or SysRq (54): Alt+Print Screen
/// as a PS/2 keyboard sends it.
pub fn is_print_screen(scan: u8, extended: bool) -> bool {
    (scan == 0x37 && extended) || (scan == SYS_RQ && !extended)
}

/// Whether a key is Alt+F4 going down (Shift or not; not with Ctrl, and
/// so not AltGr's): the window in front is asked to close. A program
/// that responds hears the keys itself; for one that does not, the shell
/// asks whether to close it (#872).
pub fn is_close_window(scan: u8, extended: bool, released: bool, mods: Mods) -> bool {
    scan == 0x3E && !extended && !released && mods.alt && !mods.ctrl
}

/// The lock keys' states (one for the whole session: every keyboard's
/// lights show it).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Locks {
    pub caps: bool,
    pub num: bool,
    pub scroll: bool,
}

impl Locks {
    /// A USB keyboard's output report: Num 1, Caps 2, Scroll 4.
    pub fn usb_lights(&self) -> u8 {
        self.num as u8 | (self.caps as u8) << 1 | (self.scroll as u8) << 2
    }

    /// A PS/2 keyboard's lights (command 0xED): Scroll 1, Num 2, Caps 4.
    pub fn ps2_lights(&self) -> u8 {
        self.scroll as u8 | (self.num as u8) << 1 | (self.caps as u8) << 2
    }
}

/// The keyboard as the desktop follows it.
#[derive(Clone, Copy, Debug, Default)]
pub struct Keyboard {
    pub mods: Mods,
    pub locks: Locks,
    /// The lock keys held (a key held repeats its make code: one toggle).
    held: [bool; 3],
    /// The layout keys type in (an HKL; 0: US).
    pub layout: u32,
    /// The right Alt key is held: AltGr, in a layout that has it.
    right_alt: bool,
    /// A dead key's accent, waiting for the next key.
    dead: Option<char>,
}

/// What a key going down types, with a dead key before it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Typing {
    /// The accent of a dead key the key did not go with (`^` then `x`
    /// types `^x`, as Windows does).
    pub before: Option<u32>,
    /// The character (WM_CHAR), if any.
    pub ch: Option<u32>,
}

impl Keyboard {
    /// A key went down or up (`scan` without the release bit). Whether a
    /// lock changed.
    pub fn key(&mut self, scan: u8, extended: bool, released: bool) -> bool {
        match (scan, extended) {
            // (E0 2A, E0 36: the shifts a PS/2 keyboard pretends around its
            // grey keys; not the user's.)
            (0x2A | 0x36, false) => self.mods.shift = !released,
            (0x1D, _) => self.mods.ctrl = !released,
            (0x38, extended) => {
                self.mods.alt = !released;
                if extended {
                    self.right_alt = !released;
                }
            }
            (0x5B | 0x5C, true) => self.mods.logo = !released,
            (CAPS_LOCK | NUM_LOCK | SCROLL_LOCK, false) => {
                let index = match scan {
                    CAPS_LOCK => 0,
                    NUM_LOCK => 1,
                    _ => 2,
                };
                let was_held = core::mem::replace(&mut self.held[index], !released);
                if !released && !was_held {
                    match scan {
                        CAPS_LOCK => self.locks.caps = !self.locks.caps,
                        NUM_LOCK => self.locks.num = !self.locks.num,
                        _ => self.locks.scroll = !self.locks.scroll,
                    }
                    return true;
                }
            }
            _ => {}
        }
        false
    }

    /// Type in layout `hkl` from now on. A dead key's accent waiting in
    /// the layout before is dropped: a program that refused the switch
    /// typed that dead key again in its own layout, where its accent
    /// waits for the next key if it is a dead key there too (#715).
    pub fn set_layout(&mut self, hkl: u32) {
        if hkl != self.layout {
            self.dead = None;
        }
        self.layout = hkl;
    }

    /// The layout keys type in.
    pub fn layout(&self) -> &'static kbdlayout::Layout {
        kbdlayout::of(if self.layout == 0 { kbdlayout::HKL_US } else { self.layout })
    }

    /// AltGr is down: the right Alt key in a layout that has AltGr, or
    /// Ctrl+Alt (as Windows takes it). Programs see it as Ctrl+Alt.
    pub fn altgr(&self) -> bool {
        self.layout().altgr && (self.right_alt || (self.mods.ctrl && self.mods.alt))
    }

    /// The right Alt key is AltGr in this layout: the desktop gives
    /// programs a Ctrl with it, as Windows does.
    pub fn right_alt_is_altgr(&self) -> bool {
        self.layout().altgr
    }

    fn level(&self) -> Level {
        Level { shift: self.mods.shift, altgr: self.altgr(), caps: self.locks.caps }
    }

    /// A dead key's accent waits.
    pub fn dead_pending(&self) -> bool {
        self.dead.is_some()
    }

    /// The keypad's keys are digits now (Num Lock on, Shift not held).
    fn keypad_digits(&self) -> bool {
        self.locks.num && !self.mods.shift
    }

    /// The Windows virtual key of a key.
    pub fn virtual_key(&self, scan: u8, extended: bool) -> Option<u32> {
        if extended {
            return Some(match scan {
                0x48 => 0x26,
                0x50 => 0x28,
                0x4B => 0x25,
                0x4D => 0x27,
                0x47 => 0x24,
                0x4F => 0x23,
                0x49 => 0x21,
                0x51 => 0x22,
                0x52 => 0x2D,
                0x53 => 0x2E,
                0x1C => 0x0D,
                0x1D => 0x11,
                0x38 => 0x12,
                0x35 => 0x6F, // keypad /
                0x37 => 0x2C, // Print Screen
                0x5B | 0x5C => 0x5B,
                0x5D => 0x5D,
                _ => return None,
            });
        }
        if let Some(vk) = self.layout().virtual_key(scan) {
            return Some(vk);
        }
        if let Some(index) = keypad_index(scan) {
            return Some(if self.keypad_digits() {
                [0x67, 0x68, 0x69, 0x64, 0x65, 0x66, 0x61, 0x62, 0x63, 0x60, 0x6E][index]
            } else {
                [0x24, 0x26, 0x21, 0x25, 0x0C, 0x27, 0x23, 0x28, 0x22, 0x2D, 0x2E][index]
            });
        }
        const LETTERS: &[(u8, &str)] = &[(0x10, "QWERTYUIOP"), (0x1E, "ASDFGHJKL"), (0x2C, "ZXCVBNM")];
        for (first, row) in LETTERS {
            let index = scan.wrapping_sub(*first) as usize;
            if index < row.len() {
                return Some(row.as_bytes()[index] as u32);
            }
        }
        Some(match scan {
            0x02..=0x0A => 0x31 + (scan - 0x02) as u32,
            0x0B => 0x30,
            0x01 => 0x1B,
            0x0E => 0x08,
            0x0F => 0x09,
            0x1C => 0x0D,
            0x39 => 0x20,
            0x2A | 0x36 => 0x10,
            0x1D => 0x11,
            0x38 => 0x12,
            0x3B..=0x44 => 0x70 + (scan - 0x3B) as u32,
            0x57 => 0x7A,
            0x58 => 0x7B,
            0x0C => 0xBD,
            0x0D => 0xBB,
            0x1A => 0xDB,
            0x1B => 0xDD,
            0x27 => 0xBA,
            0x28 => 0xDE,
            0x29 => 0xC0,
            0x2B => 0xDC,
            0x33 => 0xBC,
            0x34 => 0xBE,
            0x35 => 0xBF,
            0x37 => 0x6A, // keypad *
            0x4A => 0x6D, // keypad -
            0x4E => 0x6B, // keypad +
            0x56 => 0xE2, // the key between left Shift and Z
            CAPS_LOCK => VK_CAPITAL,
            NUM_LOCK => VK_NUMLOCK,
            SCROLL_LOCK => VK_SCROLL,
            _ => return None,
        })
    }

    /// A key's virtual key with its side (#830): the left and right
    /// Shift, Ctrl and Alt (VK_LSHIFT 0xA0 ... VK_RMENU 0xA5) and the
    /// right logo key (VK_RWIN), as a low-level keyboard hook, GetKeyState
    /// and GetAsyncKeyState tell them apart; any other key's as
    /// `virtual_key`. (Key messages carry VK_SHIFT, VK_CONTROL and
    /// VK_MENU: `keystate::generic`.)
    pub fn sided_key(&self, scan: u8, extended: bool) -> Option<u32> {
        Some(match (scan, extended) {
            (0x2A, false) => 0xA0,
            (0x36, false) => 0xA1,
            (0x1D, false) => 0xA2,
            (0x1D, true) => 0xA3,
            (0x38, false) => 0xA4,
            (0x38, true) => 0xA5,
            (0x5C, true) => 0x5C,
            _ => return self.virtual_key(scan, extended),
        })
    }

    /// The key of virtual key `vk` (its set 1 scan code, extended or
    /// not): where a program's SendInput or keybd_event names a key the
    /// keyboard has, the desktop carries it out as that key (#831).
    /// VK_SHIFT, VK_CONTROL and VK_MENU are the left keys; the arrows and
    /// the block above them the grey ones (the keypad's give the same
    /// keys only with Num Lock off). None: no key gives it now (VK_PACKET,
    /// a keypad digit with Num Lock off, a key the keyboard has not).
    pub fn key_of(&self, vk: u32) -> Option<(u8, bool)> {
        let vk = vk & 0xFF;
        Some(match vk {
            0x10 | 0xA0 => (0x2A, false),
            0xA1 => (0x36, false),
            0x11 | 0xA2 => (0x1D, false),
            0xA3 => (0x1D, true),
            0x12 | 0xA4 => (0x38, false),
            0xA5 => (0x38, true),
            0x5B => (0x5B, true),
            0x5C => (0x5C, true),
            0 | 0xE7 => return None,
            _ => {
                let grey = matches!(vk, 0x21..=0x28 | 0x2D | 0x2E);
                return [grey, !grey].into_iter().find_map(|extended| (1..0x80u8).find(|&scan| self.virtual_key(scan, extended) == Some(vk)).map(|scan| (scan, extended)));
            }
        })
    }

    /// What the desktop does with an event a program made (SendInput,
    /// keybd_event, mouse_event), #831. On Windows it goes through the
    /// raw input thread as the keyboard's and the mouse's do: after the
    /// low-level hooks (which see it marked injected) the Win key opens
    /// Start, Alt+Tab switches windows, a click over the taskbar presses
    /// its button. So a key the keyboard has is carried out as that key,
    /// a mouse event as the mouse's; only what has no key goes straight
    /// to the program with the keyboard.
    pub fn injected(&self, event: &RawInput) -> Injected {
        match *event {
            RawInput::Key { vk, down, .. } => match self.key_of(vk) {
                Some((scan, extended)) => Injected::Key { code: scan | if down { 0 } else { 0x80 }, extended },
                None => Injected::Program,
            },
            RawInput::Move { .. } | RawInput::Button { .. } | RawInput::Wheel { .. } => Injected::Mouse,
            RawInput::Layout { .. } => Injected::Program,
        }
    }

    /// The shell's key for a key.
    pub fn shell_key(&self, scan: u8, extended: bool) -> Option<Key> {
        // The keypad without Num Lock: the navigation keys.
        let (scan, extended) = match keypad_index(scan) {
            Some(_) if !extended && !self.keypad_digits() => (scan, true),
            _ => (scan, extended),
        };
        if extended {
            return Some(match scan {
                0x48 => Key::Up,
                0x50 => Key::Down,
                0x4B => Key::Left,
                0x4D => Key::Right,
                0x47 => Key::Home,
                0x4F => Key::End,
                0x49 => Key::PageUp,
                0x51 => Key::PageDown,
                0x52 => Key::Insert,
                0x53 => Key::Delete,
                0x1C => Key::Enter,
                0x35 => Key::Char('/'),
                0x5B | 0x5C => Key::Logo,
                0x5D => Key::Apps,
                0x37 => Key::PrintScreen,
                _ => return None,
            });
        }
        Some(match scan {
            0x01 => Key::Escape,
            0x0E => Key::Backspace,
            0x0F => Key::Tab,
            0x1C => Key::Enter,
            0x3C => Key::F2,
            0x3E => Key::F4,
            0x3F => Key::F5,
            0x44 => Key::F10,
            0x57 => Key::F11,
            // SysRq: what a PS/2 keyboard sends for Print Screen with Alt.
            SYS_RQ => Key::PrintScreen,
            _ => Key::Char(self.printable(scan)?),
        })
    }

    /// The character a key types (not extended), with the shifts and locks.
    fn printable(&self, scan: u8) -> Option<char> {
        if let Some(index) = keypad_index(scan) {
            // The decimal key types the layout's (',' in German, #701).
            return self.keypad_digits().then_some(['7', '8', '9', '4', '5', '6', '1', '2', '3', '0', self.layout().decimal()][index]);
        }
        match scan {
            0x37 => return Some('*'),
            0x4A => return Some('-'),
            0x4E => return Some('+'),
            _ => {}
        }
        // The main block: the layout's (Caps Lock for letters, and Shift
        // undoes it); a dead key types nothing yet.
        match self.layout().typed(scan, self.level())? {
            Typed::Char(c) => Some(c),
            Typed::Dead(_) => None,
        }
    }

    /// The accent of a dead key (not extended) at the level held now.
    fn dead_key(&self, scan: u8, extended: bool) -> Option<char> {
        if extended {
            return None;
        }
        match self.layout().typed(scan, self.level())? {
            Typed::Dead(accent) => Some(accent),
            Typed::Char(_) => None,
        }
    }

    /// What a key going down types, with a dead key's accent: a dead key
    /// waits (nothing yet); the next key that types takes it (`^`, `e`:
    /// `ê`), or types after it when they do not go together. Keys that
    /// type nothing (Shift, the arrows) leave it waiting.
    pub fn typing(&mut self, scan: u8, extended: bool) -> Typing {
        if let Some(accent) = self.dead_key(scan, extended) {
            // A second dead key: the first types, the second waits.
            let before = self.dead.replace(accent).map(|c| c as u32);
            return Typing { before, ch: None };
        }
        let ch = self.character(scan, extended);
        let Some(accent) = self.dead else {
            return Typing { before: None, ch };
        };
        let Some(c) = ch.and_then(char::from_u32).filter(|c| !c.is_control()) else {
            return Typing { before: None, ch };
        };
        self.dead = None;
        match self.layout().compose(accent, c) {
            Some(composed) => Typing { before: None, ch: Some(composed as u32) },
            None => Typing { before: Some(accent as u32), ch: Some(c as u32) },
        }
    }

    /// Where a key's virtual key and character come from, for a program
    /// that may have another layout when it takes the key (#702): a key of
    /// the main block or the keypad (not extended), the modifiers held and
    /// the layout it was translated in.
    pub fn origin(&self, scan: u8, extended: bool) -> Option<KeyOrigin> {
        if extended || (self.layout().virtual_key(scan).is_none() && scan != 0x53) {
            return None;
        }
        Some(KeyOrigin { hkl: self.layout().hkl(), scan, shift: self.mods.shift, ctrl: self.mods.ctrl, altgr: self.altgr(), caps: self.locks.caps })
    }

    /// The character (WM_CHAR) a key going down gives a program.
    pub fn character(&self, scan: u8, extended: bool) -> Option<u32> {
        let ch = match self.shell_key(scan, extended)? {
            Key::Char(c) => c as u32,
            Key::Enter => 0x0D,
            Key::Backspace => 0x08,
            Key::Tab => 0x09,
            Key::Escape => 0x1B,
            _ => return None,
        };
        // With Ctrl (not AltGr's): the layout's control character, if the
        // key has one; Ctrl+Alt without AltGr types nothing (#1811, as
        // measured on Windows: Ctrl+1 types no "1").
        if self.mods.ctrl && !self.altgr() {
            if self.mods.alt {
                return None;
            }
            return self.virtual_key(scan, extended).and_then(|vk| kbdlayout::ctrl_char(self.layout().klid, vk, self.mods.shift));
        }
        Some(ch)
    }
}

/// How the desktop carries out an event a program made
/// (`Keyboard::injected`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Injected {
    /// As the keyboard's key with this scan code byte (0x80: let go).
    Key { code: u8, extended: bool },
    /// As the mouse's.
    Mouse,
    /// To the program with the keyboard, as it is.
    Program,
}

/// What the logo key, or a key pressed while it is held, comes to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Logo {
    /// Not the logo key's: as any other key.
    Pass,
    /// Taken, and nothing to do (the logo key going down, a shortcut's key
    /// going up): programs see neither.
    Swallow,
    /// The logo key let go without another key: the Start menu.
    Start,
    /// A key pressed with the logo key held (Win+A): the shell's shortcut.
    Shortcut(Key),
}

/// Ctrl+Alt+Del, the secure attention sequence, as the keys are pressed
/// (before any program's low-level hook is asked about them, #814): as on
/// Windows, no hook can take it, nor the Ctrl or Alt a hook swallowed, so
/// the keys are followed as they are, not as the programs saw them. The
/// Del of the sequence (the grey one or the keypad's) goes up unseen too.
#[derive(Clone, Copy, Debug, Default)]
pub struct SecureAttention {
    ctrl: [bool; 2],
    alt: [bool; 2],
    del: bool,
}

impl SecureAttention {
    /// A key as it was pressed: whether it is the sequence's (its Del
    /// going down with Ctrl and Alt held, or that Del going up).
    pub fn key(&mut self, scan: u8, extended: bool, released: bool) -> bool {
        let side = usize::from(extended);
        match scan {
            0x1D => self.ctrl[side] = !released,
            0x38 => self.alt[side] = !released,
            0x53 if released => return core::mem::take(&mut self.del),
            0x53 if self.ctrl.contains(&true) && self.alt.contains(&true) => {
                self.del = true;
                return true;
            }
            _ => {}
        }
        false
    }
}

/// Sticky keys (#553), on the keyboard's keys (a program's typed keys
/// pass them by, as on Windows: measured, `win32::access`). As the
/// STICKYKEYS flags Windows starts with have it:
/// - a modifier (Shift, Ctrl, Alt, the logo key) pressed and let go
///   alone stays down for the next key: programs see it go down, and up
///   only after that key went up;
/// - pressed twice it is locked (SKF_TRISTATE) until pressed again;
/// - pressed together with another key it is an ordinary chord, and it
///   turns sticky keys off (SKF_TWOKEYSOFF), as Windows does.
///
/// [`Sticky::key`] takes a key as the keyboard sent it and gives the keys
/// the desktop carries out instead.
#[derive(Clone, Copy, Debug, Default)]
pub struct Sticky {
    mods: [Latch; 4],
}

/// A modifier's state, with the make code (and extended flag) that put it
/// down, to let the same key go up.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Latch {
    #[default]
    Up,
    /// Held; `chord`: another key went down meanwhile.
    Down { key: (u8, bool), chord: bool },
    /// Let go alone: down for the next key.
    Latched((u8, bool)),
    /// Pressed again while latched: being locked (until it is let go).
    Locking((u8, bool)),
    Locked((u8, bool)),
    /// Pressed while locked: unlocks when let go.
    Unlocking((u8, bool)),
}

/// What [`Sticky::key`] makes of a key.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct StickyStep {
    /// The keys to carry out, in order: (scan code with 0x80 when it goes
    /// up, extended).
    pub keys: Vec<(u8, bool)>,
    /// A modifier went down with another key: sticky keys go off.
    pub off: bool,
}

/// Which modifier a key is (Shift, Ctrl, Alt, logo), if it is one. (E0 2A
/// and E0 36 are a PS/2 keyboard's pretend shifts, not the user's.)
fn modifier(scan: u8, extended: bool) -> Option<usize> {
    match (scan, extended) {
        (0x2A | 0x36, false) => Some(0),
        (0x1D, _) => Some(1),
        (0x38, _) => Some(2),
        (0x5B | 0x5C, true) => Some(3),
        _ => None,
    }
}

impl Sticky {
    /// Whether a modifier is latched or locked (down for programs without
    /// being held).
    pub fn active(&self) -> bool {
        self.mods.iter().any(|m| !matches!(m, Latch::Up | Latch::Down { .. }))
    }

    /// A key as the keyboard sent it. `on`: sticky keys are on; off, the
    /// modifiers latched or locked go up first and the key passes.
    pub fn key(&mut self, scan: u8, extended: bool, released: bool, on: bool) -> StickyStep {
        let code = scan | if released { 0x80 } else { 0 };
        let mut step = StickyStep::default();
        if !on {
            step.keys = self.release();
            step.keys.push((code, extended));
            return step;
        }
        let Some(index) = modifier(scan, extended) else {
            if !released {
                for latch in &mut self.mods {
                    if let Latch::Down { chord, .. } = latch {
                        *chord = true;
                    }
                }
            }
            step.keys.push((code, extended));
            if released {
                // The key the latched modifiers were for is done.
                for latch in &mut self.mods {
                    if let Latch::Latched((scan, extended)) = *latch {
                        step.keys.push((scan | 0x80, extended));
                        *latch = Latch::Up;
                    }
                }
            }
            return step;
        };
        let key = (scan, extended);
        let latch = &mut self.mods[index];
        match (*latch, released) {
            (Latch::Up, false) => {
                *latch = Latch::Down { key, chord: false };
                step.keys.push((code, extended));
            }
            // A held key repeats.
            (Latch::Down { .. }, false) => step.keys.push((code, extended)),
            (Latch::Down { key: down, chord: false }, true) => *latch = Latch::Latched(down),
            (Latch::Down { key: down, chord: true }, true) => {
                *latch = Latch::Up;
                step.keys.push((down.0 | 0x80, down.1));
                step.off = true;
            }
            (Latch::Latched(down), false) => *latch = Latch::Locking(down),
            (Latch::Locking(down), true) => *latch = Latch::Locked(down),
            (Latch::Locked(down), false) => *latch = Latch::Unlocking(down),
            (Latch::Unlocking(down), true) => {
                *latch = Latch::Up;
                step.keys.push((down.0 | 0x80, down.1));
            }
            // (Repeats while pressing a latched or locked key, and a key
            // let go that was never seen going down.)
            _ => {}
        }
        if step.off {
            step.keys.extend(self.release());
        }
        step
    }

    /// Let every latched or locked modifier go up (sticky keys turned
    /// off): the keys that go up.
    pub fn release(&mut self) -> Vec<(u8, bool)> {
        let mut keys = Vec::new();
        for latch in &mut self.mods {
            match *latch {
                Latch::Latched(down) | Latch::Locking(down) | Latch::Locked(down) | Latch::Unlocking(down) => {
                    keys.push((down.0 | 0x80, down.1));
                    *latch = Latch::Up;
                }
                Latch::Up | Latch::Down { .. } => {}
            }
        }
        keys
    }
}

/// The logo key, as Windows has it: alone, it opens the Start menu when
/// it is let go; with another key (Win+A, Win+B, Win+Alt+D) it is a
/// shortcut, and the menu does not open. Programs see neither.
#[derive(Clone, Copy, Debug, Default)]
pub struct LogoKey {
    held: bool,
    /// Another key was pressed while it was held.
    used: bool,
}

impl LogoKey {
    /// Whether the key going down or up (after `Keyboard::key` saw it and
    /// the low-level hooks let it go) is a hot key a program registered
    /// (RegisterHotKey, #2438): told to that program by
    /// `otw_vm::win32::hotkey::key`, and nobody else's, the shell's
    /// shortcuts included (those it keeps cannot be registered). One
    /// taken with the logo key held is a key pressed with it: the Menu
    /// does not open when the logo key is let go.
    pub fn hot_key(&mut self, keyboard: &Keyboard, scan: u8, extended: bool, released: bool) -> bool {
        let Some(vk) = keyboard.sided_key(scan, extended) else { return false };
        if !otw_vm::win32::hotkey::key(vk, !released) {
            return false;
        }
        self.used |= self.held;
        true
    }

    /// A key went down or up (after `Keyboard::key` saw it).
    pub fn key(&mut self, keyboard: &Keyboard, scan: u8, extended: bool, released: bool) -> Logo {
        if extended && matches!(scan, 0x5B | 0x5C) {
            if !released {
                // A held key repeats its make code: one press.
                if !self.held {
                    self.held = true;
                    self.used = false;
                }
                return Logo::Swallow;
            }
            self.held = false;
            return if core::mem::take(&mut self.used) { Logo::Swallow } else { Logo::Start };
        }
        if !self.held {
            return Logo::Pass;
        }
        // The modifiers go on being tracked (Win+Alt+D).
        if matches!(scan, 0x2A | 0x36 | 0x1D | 0x38) {
            return Logo::Pass;
        }
        self.used = true;
        if released {
            return Logo::Swallow;
        }
        match keyboard.shell_key(scan, extended) {
            Some(key) => Logo::Shortcut(key),
            None => Logo::Swallow,
        }
    }
}

/// What a key comes to for Alt+Tab's switcher (#841).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Switch {
    /// Not the switcher's: as any other key.
    Pass,
    /// Taken, and nothing to do: programs do not see it.
    Swallow,
    /// Tab with Alt held (`back`: and Shift): the switcher shows, or goes
    /// on to the next window. `stay`: with Ctrl too, or in a switcher
    /// that came so: it stays with the keys let go (#854).
    Tab { back: bool, stay: bool },
    /// Esc with Alt held (`back`: and Shift), no switcher showing: the
    /// next window at once (#854). `first`: the first key the switcher
    /// took since Alt went down (the program with the keyboard saw the
    /// Alt).
    Cycle { back: bool, first: bool },
    /// An arrow key, Home or End while it shows: another window.
    Move(Key),
    /// Esc while it shows: it goes, nothing changes.
    Cancel,
    /// Alt let go while it shows (Enter, in one that stays): the window
    /// picked comes to the front.
    Commit,
}

/// Alt+Tab, as Windows has it: Tab pressed with Alt held is the system's
/// (the program with the keyboard never gets the Tab), and from then until
/// Alt is let go so is every key: Tab and Shift+Tab go through the
/// windows, the arrows move, Esc gives up, anything else does nothing; Alt
/// let go picks. A key the switcher took going down is its going up too,
/// and Alt stays its until it is up (after Esc as well: Tab shows the
/// switcher again). Not with the logo key or AltGr held.
///
/// With Ctrl held too (Ctrl+Alt+Tab) the switcher stays when the keys
/// are let go: Tab, Shift+Tab and the arrows move, Enter picks, Esc puts
/// it away, and every key is its until then. Alt+Esc and Alt+Shift+Esc,
/// with no switcher showing, go to the next and the previous window at
/// once; Esc again with Alt still held goes on (#854).
///
/// The keys come here after the low-level hooks (a hook that swallows
/// Alt or Tab leaves nothing to see, as on Windows), the keyboard's and
/// the ones programs type alike.
#[derive(Clone, Copy, Debug, Default)]
pub struct AltTab {
    /// The switcher shows.
    open: bool,
    /// Alt is the switcher's until it is let go.
    alt: bool,
    /// It stays with the keys let go (Ctrl+Alt+Tab).
    stay: bool,
    /// The left and the right Alt, as their keys came here.
    alts: [bool; 2],
    /// The keys whose press it took (by scan code, the extended ones
    /// after the others).
    taken: [u64; 4],
}

impl AltTab {
    /// A key went down or up (after `Keyboard::key` saw it). `allowed`:
    /// the shell may show the switcher now (not on the log-on screen).
    pub fn key(&mut self, keyboard: &Keyboard, scan: u8, extended: bool, released: bool, allowed: bool) -> Switch {
        let index = usize::from(scan & 0x7F) | usize::from(extended) << 7;
        let (word, bit) = (index / 64, 1u64 << (index % 64));
        let mods = keyboard.mods;
        if scan == 0x38 {
            self.alts[usize::from(extended)] = !released;
            // (One that stays has every key, an Alt pressed again too.)
            if !self.alt && self.open && !released {
                self.alt = true;
            }
            if !self.alt {
                return Switch::Pass;
            }
            // (The other Alt still held: not yet.)
            if self.alts != [false; 2] {
                return Switch::Swallow;
            }
            self.alt = false;
            // (One that stays: Enter picks, not Alt let go.)
            if self.stay {
                return Switch::Swallow;
            }
            return if core::mem::take(&mut self.open) { Switch::Commit } else { Switch::Swallow };
        }
        if released {
            let taken = self.taken[word] & bit != 0;
            self.taken[word] &= !bit;
            return if taken || self.open { Switch::Swallow } else { Switch::Pass };
        }
        let chord = mods.alt && !mods.logo && !keyboard.altgr();
        if scan == 0x0F && !extended && chord && (self.open || allowed) {
            // (Ctrl+Alt+Tab shows one that stays; with one showing, Ctrl
            // changes nothing.)
            self.stay = if self.open { self.stay } else { mods.ctrl };
            self.open = true;
            self.alt = true;
            self.taken[word] |= bit;
            return Switch::Tab { back: mods.shift, stay: self.stay };
        }
        if scan == 0x01 && !extended && chord && !mods.ctrl && !self.open && allowed {
            let first = !core::mem::replace(&mut self.alt, true);
            self.taken[word] |= bit;
            return Switch::Cycle { back: mods.shift, first };
        }
        if !self.open {
            // (Pressed again as anyone's: its release is not taken.)
            self.taken[word] &= !bit;
            return Switch::Pass;
        }
        self.taken[word] |= bit;
        match keyboard.shell_key(scan, extended) {
            Some(Key::Escape) => {
                self.closed();
                Switch::Cancel
            }
            Some(key @ (Key::Left | Key::Right | Key::Up | Key::Down | Key::Home | Key::End)) => Switch::Move(key),
            // (One that stays: Tab without Alt goes on.)
            Some(Key::Tab) if self.stay => Switch::Tab { back: mods.shift, stay: true },
            Some(Key::Enter) => {
                self.closed();
                Switch::Commit
            }
            _ => Switch::Swallow,
        }
    }

    /// The shell did not show the switcher (no windows), or took it away
    /// itself: keys are anyone's again, but for Alt until it is let go.
    pub fn closed(&mut self) {
        self.open = false;
        self.stay = false;
    }
}

/// The keypad's 7 8 9 / 4 5 6 / 1 2 3 / 0 . keys (not extended), in that
/// order.
fn keypad_index(scan: u8) -> Option<usize> {
    [0x47, 0x48, 0x49, 0x4B, 0x4C, 0x4D, 0x4F, 0x50, 0x51, 0x52, 0x53].iter().position(|&s| s == scan)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// #553: sticky keys, as Windows' STICKYKEYS flags describe them.
    #[test]
    fn sticky_keys_latch_lock_and_turn_off_with_a_chord() {
        const SHIFT: u8 = 0x2A;
        const CTRL: u8 = 0x1D;
        const A: u8 = 0x1E;
        let mut sticky = Sticky::default();
        let key = |sticky: &mut Sticky, scan: u8, released: bool| sticky.key(scan, false, released, true);
        // Shift tapped: down for programs, not up.
        assert_eq!(key(&mut sticky, SHIFT, false).keys, [(SHIFT, false)]);
        assert_eq!(key(&mut sticky, SHIFT, true).keys, []);
        assert!(sticky.active());
        // The next key types with it; Shift goes up after that key does.
        assert_eq!(key(&mut sticky, A, false).keys, [(A, false)]);
        assert_eq!(key(&mut sticky, A, true).keys, [(A | 0x80, false), (SHIFT | 0x80, false)]);
        assert!(!sticky.active());
        // A key after that is plain.
        assert_eq!(key(&mut sticky, A, false).keys, [(A, false)]);
        assert_eq!(key(&mut sticky, A, true).keys, [(A | 0x80, false)]);
        // Two latched at once (Ctrl, then Shift): both for the next key.
        key(&mut sticky, CTRL, false);
        key(&mut sticky, CTRL, true);
        key(&mut sticky, SHIFT, false);
        key(&mut sticky, SHIFT, true);
        key(&mut sticky, A, false);
        let up = key(&mut sticky, A, true).keys;
        assert_eq!(up.len(), 3);
        assert!(up.contains(&(CTRL | 0x80, false)) && up.contains(&(SHIFT | 0x80, false)));
        // Twice: locked, for every key until pressed again.
        assert_eq!(key(&mut sticky, SHIFT, false).keys, [(SHIFT, false)]);
        key(&mut sticky, SHIFT, true);
        assert_eq!(key(&mut sticky, SHIFT, false).keys, [], "the second press locks");
        assert_eq!(key(&mut sticky, SHIFT, true).keys, []);
        for _ in 0..2 {
            key(&mut sticky, A, false);
            assert_eq!(key(&mut sticky, A, true).keys, [(A | 0x80, false)], "still down");
        }
        assert_eq!(key(&mut sticky, SHIFT, false).keys, []);
        assert_eq!(key(&mut sticky, SHIFT, true).keys, [(SHIFT | 0x80, false)], "pressed again: up");
        assert!(!sticky.active());
        // Held with another key: a chord as without sticky keys, and
        // sticky keys go off.
        key(&mut sticky, SHIFT, false);
        assert_eq!(key(&mut sticky, SHIFT, false).keys, [(SHIFT, false)], "it repeats while held");
        key(&mut sticky, A, false);
        key(&mut sticky, A, true);
        let step = key(&mut sticky, SHIFT, true);
        assert_eq!(step.keys, [(SHIFT | 0x80, false)]);
        assert!(step.off);
        // Turned off with a key latched: it goes up first.
        key(&mut sticky, CTRL, false);
        key(&mut sticky, CTRL, true);
        assert_eq!(sticky.key(A, false, false, false).keys, [(CTRL | 0x80, false), (A, false)]);
        assert!(!sticky.active());
        // The right Ctrl (E0 1D) goes up as itself; a PS/2 keyboard's
        // pretend shift (E0 2A) is no modifier.
        sticky.key(CTRL, true, false, true);
        sticky.key(CTRL, true, true, true);
        assert_eq!(sticky.release(), [(CTRL | 0x80, true)]);
        assert_eq!(sticky.key(SHIFT, true, false, true).keys, [(SHIFT, true)]);
        assert!(!sticky.active());
    }

    /// Ctrl+Alt+Del is followed by the keys as pressed (#814): either
    /// Ctrl and Alt, the grey Del or the keypad's; its Del's release is
    /// the sequence's too; Del alone, or after the modifiers went up, not.
    #[test]
    fn secure_attention_follows_the_keys_as_pressed() {
        let mut sas = SecureAttention::default();
        assert!(!sas.key(0x53, true, false) && !sas.key(0x53, true, true), "Del alone");
        assert!(!sas.key(0x1D, false, false) && !sas.key(0x38, true, false));
        assert!(sas.key(0x53, true, false), "right Alt, left Ctrl, grey Del");
        assert!(sas.key(0x53, true, true), "its release");
        assert!(sas.key(0x53, false, false), "the keypad's Del");
        sas.key(0x1D, false, true);
        assert!(sas.key(0x53, false, true), "released after Ctrl: still the sequence's");
        assert!(!sas.key(0x53, false, false), "Alt alone");
        assert!(!sas.key(0x53, false, true));
    }

    /// #830: hooks and the key states tell the sides apart; the pretend
    /// shifts of a PS/2 keyboard (E0 2A, E0 36) are no keys.
    #[test]
    fn shift_ctrl_alt_and_the_logo_keys_have_a_side() {
        let k = Keyboard::default();
        let sided = |scan, extended| k.sided_key(scan, extended);
        assert_eq!((sided(0x2A, false), sided(0x36, false)), (Some(0xA0), Some(0xA1)));
        assert_eq!((sided(0x1D, false), sided(0x1D, true)), (Some(0xA2), Some(0xA3)));
        assert_eq!((sided(0x38, false), sided(0x38, true)), (Some(0xA4), Some(0xA5)));
        assert_eq!((sided(0x5B, true), sided(0x5C, true)), (Some(0x5B), Some(0x5C)));
        assert_eq!((sided(0x2A, true), sided(0x36, true)), (None, None));
        assert_eq!((sided(0x1E, false), sided(0x4B, true)), (Some(0x41), Some(0x25)));
        // Without a side for whoever asks so.
        assert_eq!((k.virtual_key(0x36, false), k.virtual_key(0x1D, true), k.virtual_key(0x38, true), k.virtual_key(0x5C, true)), (Some(0x10), Some(0x11), Some(0x12), Some(0x5B)));
    }

    /// #831: what a program types and clicks (SendInput, keybd_event,
    /// mouse_event) is carried out as the keyboard's and the mouse's: the
    /// Win key alone comes to Start, Alt+Tab to the shell's Tab with Alt
    /// held, Win+R to its shortcut; a click is the mouse's (the taskbar's
    /// when over it); KEYEVENTF_UNICODE's characters have no key and go
    /// to the program.
    #[test]
    fn what_a_program_types_and_clicks_is_the_keyboards_and_the_mouses() {
        let mut k = Keyboard::default();
        let mut logo = LogoKey::default();
        let key = |vk: u32, down: bool| RawInput::Key { vk, down, ch: None, origin: None, given: None };
        // The desktop's steps for an injected key (`Desktop::injected`).
        let mut typed = |k: &mut Keyboard, vk: u32, down: bool| match k.injected(&key(vk, down)) {
            Injected::Key { code, extended } => {
                let (scan, released) = (code & 0x7F, code & 0x80 != 0);
                k.key(scan, extended, released);
                Some((logo.key(k, scan, extended, released), k.shell_key(scan, extended), k.mods))
            }
            _ => None,
        };
        // VK_LWIN down and up: Start.
        assert_eq!(typed(&mut k, 0x5B, true).map(|t| t.0), Some(Logo::Swallow));
        assert_eq!(typed(&mut k, 0x5B, false).map(|t| t.0), Some(Logo::Start));
        // Win+R.
        typed(&mut k, 0x5C, true);
        assert_eq!(typed(&mut k, 0x52, true).map(|t| t.0), Some(Logo::Shortcut(Key::Char('r'))));
        typed(&mut k, 0x52, false);
        assert_eq!(typed(&mut k, 0x5C, false).map(|t| t.0), Some(Logo::Swallow));
        // Alt+Tab: Tab for the shell with Alt held.
        typed(&mut k, 0x12, true);
        let (logo_says, shell_key, mods) = typed(&mut k, 0x09, true).unwrap();
        assert_eq!((logo_says, shell_key, mods.alt, mods.ctrl), (Logo::Pass, Some(Key::Tab), true, false));
        typed(&mut k, 0x09, false);
        typed(&mut k, 0x12, false);
        assert!(!k.mods.alt);

        // Each key the keyboard has, by its own scan code.
        let of = |vk| k.key_of(vk);
        assert_eq!((of(0x10), of(0xA0), of(0xA1)), (Some((0x2A, false)), Some((0x2A, false)), Some((0x36, false))));
        assert_eq!((of(0x11), of(0xA3), of(0x12), of(0xA5)), (Some((0x1D, false)), Some((0x1D, true)), Some((0x38, false)), Some((0x38, true))));
        assert_eq!((of(0x41), of(0x0D), of(0x1B), of(0x20), of(0x70)), (Some((0x1E, false)), Some((0x1C, false)), Some((0x01, false)), Some((0x39, false)), Some((0x3B, false))));
        assert_eq!((of(0x25), of(0x2E), of(0x24), of(0x2C), of(0x5D)), (Some((0x4B, true)), Some((0x53, true)), Some((0x47, true)), Some((0x37, true)), Some((0x5D, true))), "the grey keys");
        assert_eq!(of(0x67), None, "a keypad digit with Num Lock off");
        let mut num = Keyboard::default();
        num.key(NUM_LOCK, false, false);
        assert_eq!(num.key_of(0x67), Some((0x47, false)));
        assert_eq!((of(0xE7), of(0), of(0xB3)), (None, None, None), "no key: VK_PACKET, a media key");
        // Every key comes back as itself.
        for extended in [false, true] {
            for scan in 1..0x80u8 {
                if let Some(vk) = k.sided_key(scan, extended) {
                    let (back, back_extended) = k.key_of(vk).unwrap_or_else(|| panic!("no key for {vk:#x}"));
                    assert_eq!(k.sided_key(back, back_extended), Some(vk), "{scan:#x} {extended}");
                }
            }
        }

        assert_eq!(k.injected(&key(0x41, false)), Injected::Key { code: 0x9E, extended: false });
        assert_eq!(k.injected(&RawInput::Key { vk: 0xE7, down: true, ch: Some(0x17C), origin: None, given: None }), Injected::Program);
        assert_eq!(k.injected(&RawInput::Button { x: 20, y: 590, button: 0, down: true }), Injected::Mouse);
        assert_eq!(k.injected(&RawInput::Move { x: 1, y: 2 }), Injected::Mouse);
        assert_eq!(k.injected(&RawInput::Wheel { x: 1, y: 2, delta: 120, horizontal: false }), Injected::Mouse);
        assert_eq!(k.injected(&RawInput::Layout { hkl: 0x409, flags: 0, from: 0 }), Injected::Program);
    }

    /// #841: which keys are Alt+Tab's switcher's (`Desktop::key_event`
    /// asks for every key, the keyboard's and injected ones, after the
    /// hooks).
    #[test]
    fn alt_tab_takes_tab_and_every_key_until_alt_is_let_go() {
        let mut k = Keyboard::default();
        let mut tab = AltTab::default();
        let mut step = |k: &mut Keyboard, scan: u8, extended: bool, released: bool| {
            k.key(scan, extended, released);
            tab.key(k, scan, extended, released, true)
        };
        const ALT: u8 = 0x38;
        const TAB: u8 = 0x0F;
        const SHIFT: u8 = 0x2A;
        // Tab alone, and Alt alone, are the program's.
        assert_eq!(step(&mut k, TAB, false, false), Switch::Pass);
        assert_eq!(step(&mut k, TAB, false, true), Switch::Pass);
        assert_eq!(step(&mut k, ALT, false, false), Switch::Pass);
        // Alt+Tab pressed and let go at once: shown, then picked. The
        // program gets neither the Tab nor that Alt's release.
        assert_eq!(step(&mut k, TAB, false, false), Switch::Tab { back: false, stay: false });
        assert_eq!(step(&mut k, TAB, false, true), Switch::Swallow);
        assert_eq!(step(&mut k, ALT, false, true), Switch::Commit);
        // After it keys are anyone's again.
        assert_eq!(step(&mut k, 0x1E, false, false), Switch::Pass);
        assert_eq!(step(&mut k, 0x1E, false, true), Switch::Pass);

        // Held: Tab goes on (its repeats too), Shift+Tab back; Shift
        // itself, the arrows and other keys are the switcher's.
        step(&mut k, ALT, false, false);
        assert_eq!(step(&mut k, TAB, false, false), Switch::Tab { back: false, stay: false });
        assert_eq!(step(&mut k, TAB, false, false), Switch::Tab { back: false, stay: false });
        assert_eq!(step(&mut k, TAB, false, true), Switch::Swallow);
        assert_eq!(step(&mut k, SHIFT, false, false), Switch::Swallow);
        assert_eq!(step(&mut k, TAB, false, false), Switch::Tab { back: true, stay: false });
        assert_eq!(step(&mut k, TAB, false, true), Switch::Swallow);
        assert_eq!(step(&mut k, SHIFT, false, true), Switch::Swallow);
        assert_eq!(step(&mut k, 0x4D, true, false), Switch::Move(Key::Right));
        assert_eq!(step(&mut k, 0x4D, true, true), Switch::Swallow);
        assert_eq!(step(&mut k, 0x50, true, false), Switch::Move(Key::Down));
        assert_eq!(step(&mut k, 0x47, true, false), Switch::Move(Key::Home));
        assert_eq!(step(&mut k, 0x1E, false, false), Switch::Swallow, "a letter does nothing, and is not typed");
        assert_eq!(step(&mut k, 0x1E, false, true), Switch::Swallow);
        // Esc gives up; Alt is still the switcher's (its release is not
        // the program's), and Tab shows it again.
        assert_eq!(step(&mut k, 0x01, false, false), Switch::Cancel);
        assert_eq!(step(&mut k, 0x01, false, true), Switch::Swallow);
        assert_eq!(step(&mut k, 0x1E, false, false), Switch::Pass, "gone: keys go on");
        step(&mut k, 0x1E, false, true);
        assert_eq!(step(&mut k, TAB, false, false), Switch::Tab { back: false, stay: false });
        assert_eq!(step(&mut k, 0x01, false, false), Switch::Cancel);
        assert_eq!(step(&mut k, ALT, false, true), Switch::Swallow);
        assert_eq!(step(&mut k, 0x01, false, true), Switch::Swallow, "the Esc it took, let go after Alt");
        assert_eq!(step(&mut k, ALT, false, false), Switch::Pass, "a new Alt is the program's");
        step(&mut k, ALT, false, true);

        // Both Alt keys: picked when the last is let go.
        step(&mut k, ALT, false, false);
        step(&mut k, ALT, true, false);
        assert_eq!(step(&mut k, TAB, false, false), Switch::Tab { back: false, stay: false });
        assert_eq!(step(&mut k, ALT, false, true), Switch::Swallow);
        assert_eq!(step(&mut k, ALT, true, true), Switch::Commit);
        assert_eq!(step(&mut k, TAB, false, true), Switch::Swallow, "the Tab it took, let go after Alt");

        // Not with the logo key held.
        step(&mut k, 0x5B, true, false);
        step(&mut k, ALT, false, false);
        assert_eq!(step(&mut k, TAB, false, false), Switch::Pass);
        assert_eq!(step(&mut k, TAB, false, true), Switch::Pass);
        assert_eq!(step(&mut k, ALT, false, true), Switch::Pass);
        step(&mut k, 0x5B, true, true);
        // Enter picks with Alt still held; that Alt's release is not the
        // program's.
        step(&mut k, ALT, false, false);
        assert_eq!(step(&mut k, TAB, false, false), Switch::Tab { back: false, stay: false });
        assert_eq!(step(&mut k, 0x1C, false, false), Switch::Commit);
        assert_eq!(step(&mut k, 0x1C, false, true), Switch::Swallow);
        assert_eq!(step(&mut k, TAB, false, true), Switch::Swallow);
        assert_eq!(step(&mut k, ALT, false, true), Switch::Swallow);
        assert_eq!(step(&mut k, 0x1C, false, false), Switch::Pass);
    }

    /// #854: Ctrl+Alt+Tab shows a switcher that stays when the keys are
    /// let go: every key is its (Tab and the arrows move, Enter picks,
    /// Esc puts it away), an Alt pressed again too.
    #[test]
    fn ctrl_alt_tab_shows_a_switcher_that_stays() {
        let mut k = Keyboard::default();
        let mut tab = AltTab::default();
        let mut step = |k: &mut Keyboard, scan: u8, extended: bool, released: bool| {
            k.key(scan, extended, released);
            tab.key(k, scan, extended, released, true)
        };
        let (ctrl, alt, tab_key, shift, enter, esc): (u8, u8, u8, u8, u8, u8) = (0x1D, 0x38, 0x0F, 0x2A, 0x1C, 0x01);
        assert_eq!(step(&mut k, ctrl, false, false), Switch::Pass);
        assert_eq!(step(&mut k, alt, false, false), Switch::Pass);
        assert_eq!(step(&mut k, tab_key, false, false), Switch::Tab { back: false, stay: true });
        // The keys let go: nothing is picked, and none is the program's.
        assert_eq!(step(&mut k, tab_key, false, true), Switch::Swallow);
        assert_eq!(step(&mut k, alt, false, true), Switch::Swallow);
        assert_eq!(step(&mut k, ctrl, false, true), Switch::Swallow);
        // Tab alone goes on, Shift+Tab back, the arrows move, a letter
        // does nothing.
        assert_eq!(step(&mut k, tab_key, false, false), Switch::Tab { back: false, stay: true });
        assert_eq!(step(&mut k, tab_key, false, true), Switch::Swallow);
        assert_eq!(step(&mut k, shift, false, false), Switch::Swallow);
        assert_eq!(step(&mut k, tab_key, false, false), Switch::Tab { back: true, stay: true });
        assert_eq!(step(&mut k, tab_key, false, true), Switch::Swallow);
        assert_eq!(step(&mut k, shift, false, true), Switch::Swallow);
        assert_eq!(step(&mut k, 0x4B, true, false), Switch::Move(Key::Left));
        assert_eq!(step(&mut k, 0x4B, true, true), Switch::Swallow);
        assert_eq!(step(&mut k, 0x1E, false, false), Switch::Swallow);
        assert_eq!(step(&mut k, 0x1E, false, true), Switch::Swallow);
        // Alt pressed and let go again: the switcher's, still nothing
        // picked; Alt+Tab in it goes on and it still stays.
        assert_eq!(step(&mut k, alt, false, false), Switch::Swallow);
        assert_eq!(step(&mut k, tab_key, false, false), Switch::Tab { back: false, stay: true });
        assert_eq!(step(&mut k, tab_key, false, true), Switch::Swallow);
        assert_eq!(step(&mut k, alt, false, true), Switch::Swallow);
        // Enter picks; after it keys are anyone's.
        assert_eq!(step(&mut k, enter, false, false), Switch::Commit);
        assert_eq!(step(&mut k, enter, false, true), Switch::Swallow);
        assert_eq!(step(&mut k, tab_key, false, false), Switch::Pass);
        assert_eq!(step(&mut k, tab_key, false, true), Switch::Pass);
        assert_eq!(step(&mut k, alt, false, false), Switch::Pass);
        // The next Alt+Tab is one that goes when Alt is let go.
        assert_eq!(step(&mut k, tab_key, false, false), Switch::Tab { back: false, stay: false });
        assert_eq!(step(&mut k, tab_key, false, true), Switch::Swallow);
        assert_eq!(step(&mut k, alt, false, true), Switch::Commit);
        // Esc puts one that stays away, with the keys still held or not.
        step(&mut k, ctrl, false, false);
        step(&mut k, alt, false, false);
        assert_eq!(step(&mut k, tab_key, false, false), Switch::Tab { back: false, stay: true });
        assert_eq!(step(&mut k, esc, false, false), Switch::Cancel);
        assert_eq!(step(&mut k, esc, false, true), Switch::Swallow);
        assert_eq!(step(&mut k, alt, false, true), Switch::Swallow);
        step(&mut k, tab_key, false, true);
        step(&mut k, ctrl, false, true);
        assert_eq!(step(&mut k, esc, false, false), Switch::Pass);
        assert_eq!(step(&mut k, esc, false, true), Switch::Pass);
        // The desktop took it away (a click): keys are anyone's.
        step(&mut k, ctrl, false, false);
        step(&mut k, alt, false, false);
        assert_eq!(step(&mut k, tab_key, false, false), Switch::Tab { back: false, stay: true });
        step(&mut k, tab_key, false, true);
        step(&mut k, alt, false, true);
        step(&mut k, ctrl, false, true);
        tab.closed();
        let mut step = |k: &mut Keyboard, scan: u8, released: bool| {
            k.key(scan, false, released);
            tab.key(k, scan, false, released, true)
        };
        assert_eq!(step(&mut k, 0x1E, false), Switch::Pass);
        assert_eq!(step(&mut k, 0x1E, true), Switch::Pass);
        assert_eq!(step(&mut k, alt, false), Switch::Pass);
        assert_eq!(step(&mut k, alt, true), Switch::Pass);
    }

    /// #854: Alt+Esc and Alt+Shift+Esc go to the next and the previous
    /// window at once: Esc is the switcher's with Alt held (its release
    /// too, and that Alt's), again while Alt stays down; not with Ctrl
    /// or the logo key, not where the shell may not switch, and with the
    /// switcher showing Esc puts that away.
    #[test]
    fn alt_esc_goes_to_the_next_window_without_the_switcher() {
        let mut k = Keyboard::default();
        let mut tab = AltTab::default();
        let mut step = |k: &mut Keyboard, scan: u8, released: bool, allowed: bool| {
            k.key(scan, false, released);
            tab.key(k, scan, false, released, allowed)
        };
        let (ctrl, alt, tab_key, shift, esc): (u8, u8, u8, u8, u8) = (0x1D, 0x38, 0x0F, 0x2A, 0x01);
        assert_eq!(step(&mut k, esc, false, true), Switch::Pass, "Esc alone");
        assert_eq!(step(&mut k, esc, true, true), Switch::Pass);
        assert_eq!(step(&mut k, alt, false, true), Switch::Pass);
        assert_eq!(step(&mut k, esc, false, true), Switch::Cycle { back: false, first: true });
        assert_eq!(step(&mut k, esc, true, true), Switch::Swallow);
        assert_eq!(step(&mut k, esc, false, true), Switch::Cycle { back: false, first: false });
        assert_eq!(step(&mut k, esc, true, true), Switch::Swallow);
        assert_eq!(step(&mut k, shift, false, true), Switch::Pass);
        assert_eq!(step(&mut k, esc, false, true), Switch::Cycle { back: true, first: false });
        assert_eq!(step(&mut k, esc, true, true), Switch::Swallow);
        step(&mut k, shift, true, true);
        assert_eq!(step(&mut k, alt, true, true), Switch::Swallow, "the Alt it went with");
        // With the switcher showing Esc is its.
        step(&mut k, alt, false, true);
        assert_eq!(step(&mut k, tab_key, false, true), Switch::Tab { back: false, stay: false });
        assert_eq!(step(&mut k, esc, false, true), Switch::Cancel);
        step(&mut k, esc, true, true);
        step(&mut k, tab_key, true, true);
        // Gone, Alt still held: Esc goes on to the next window (the
        // program saw that Alt come up at the Tab).
        assert_eq!(step(&mut k, esc, false, true), Switch::Cycle { back: false, first: false });
        step(&mut k, esc, true, true);
        step(&mut k, alt, true, true);
        // Not with Ctrl, nor where the shell may not switch.
        step(&mut k, ctrl, false, true);
        step(&mut k, alt, false, true);
        assert_eq!(step(&mut k, esc, false, true), Switch::Pass);
        assert_eq!(step(&mut k, esc, true, true), Switch::Pass);
        step(&mut k, ctrl, true, true);
        assert_eq!(step(&mut k, esc, false, false), Switch::Pass);
        assert_eq!(step(&mut k, esc, true, false), Switch::Pass);
        assert_eq!(step(&mut k, alt, true, true), Switch::Pass);
    }

    /// #841: where the shell may not show it (the log-on screen) Alt+Tab
    /// is nobody's; with no window to show the keys go on at once
    /// (`closed`); a program's own Alt+Tab (SendInput: `injected`) is
    /// the keyboard's.
    #[test]
    fn alt_tab_where_it_may_not_show_with_no_windows_and_typed_by_a_program() {
        let mut k = Keyboard::default();
        let mut tab = AltTab::default();
        k.key(0x38, false, false);
        k.key(0x0F, false, false);
        assert_eq!(tab.key(&k, 0x0F, false, false, false), Switch::Pass);
        k.key(0x0F, false, true);
        assert_eq!(tab.key(&k, 0x0F, false, true, false), Switch::Pass);
        // Allowed, but the shell has nothing to show.
        k.key(0x0F, false, false);
        assert_eq!(tab.key(&k, 0x0F, false, false, true), Switch::Tab { back: false, stay: false });
        tab.closed();
        k.key(0x1E, false, false);
        assert_eq!(tab.key(&k, 0x1E, false, false, true), Switch::Pass);
        k.key(0x0F, false, true);
        assert_eq!(tab.key(&k, 0x0F, false, true, true), Switch::Swallow, "the Tab it took");
        k.key(0x38, false, true);
        assert_eq!(tab.key(&k, 0x38, false, true, true), Switch::Swallow, "nothing to pick");

        // SendInput's VK_MENU, VK_TAB down and up (HOOKS.EXE two's T).
        let mut k = Keyboard::default();
        let mut tab = AltTab::default();
        let mut typed = |k: &mut Keyboard, vk: u32, down: bool| match k.injected(&RawInput::Key { vk, down, ch: None, origin: None, given: None }) {
            Injected::Key { code, extended } => {
                let (scan, released) = (code & 0x7F, code & 0x80 != 0);
                k.key(scan, extended, released);
                tab.key(k, scan, extended, released, true)
            }
            other => panic!("{other:?}"),
        };
        assert_eq!(typed(&mut k, 0x12, true), Switch::Pass);
        assert_eq!(typed(&mut k, 0x09, true), Switch::Tab { back: false, stay: false });
        assert_eq!(typed(&mut k, 0x09, false), Switch::Swallow);
        assert_eq!(typed(&mut k, 0x12, false), Switch::Commit);
        // The right Alt (VK_RMENU) too.
        assert_eq!(typed(&mut k, 0xA5, true), Switch::Pass);
        assert_eq!(typed(&mut k, 0x09, true), Switch::Tab { back: false, stay: false });
        assert_eq!(typed(&mut k, 0xA5, false), Switch::Commit);
    }

    fn press(keyboard: &mut Keyboard, scan: u8) -> bool {
        let changed = keyboard.key(scan, false, false);
        keyboard.key(scan, false, true);
        changed
    }

    #[test]
    fn the_logo_key_alone_opens_start_when_let_go_and_with_a_key_is_a_shortcut() {
        let mut k = Keyboard::default();
        let mut logo = LogoKey::default();
        let mut step = |k: &mut Keyboard, scan: u8, extended: bool, released: bool| {
            k.key(scan, extended, released);
            logo.key(k, scan, extended, released)
        };
        // Alone: nothing on the way down (and its repeats), Start on the way up.
        assert_eq!(step(&mut k, 0x5B, true, false), Logo::Swallow);
        assert!(k.mods.logo);
        assert_eq!(step(&mut k, 0x5B, true, false), Logo::Swallow);
        assert_eq!(step(&mut k, 0x5B, true, true), Logo::Start);
        assert!(!k.mods.logo);
        // Win+A: the shortcut, its key's release taken too, no Start.
        assert_eq!(step(&mut k, 0x5C, true, false), Logo::Swallow);
        assert_eq!(step(&mut k, 0x1E, false, false), Logo::Shortcut(Key::Char('a')));
        assert_eq!(step(&mut k, 0x1E, false, true), Logo::Swallow);
        assert_eq!(step(&mut k, 0x5C, true, true), Logo::Swallow);
        // Win+Alt+D: Alt is tracked, D is the shortcut, with both held.
        step(&mut k, 0x5B, true, false);
        assert_eq!(step(&mut k, 0x38, false, false), Logo::Pass);
        assert!(k.mods.alt && k.mods.logo);
        assert_eq!(step(&mut k, 0x20, false, false), Logo::Shortcut(Key::Char('d')));
        assert_eq!(step(&mut k, 0x38, false, true), Logo::Pass);
        assert_eq!(step(&mut k, 0x5B, true, true), Logo::Swallow);
        // The logo key up: keys are anyone's again.
        assert_eq!(step(&mut k, 0x30, false, false), Logo::Pass);
    }

    #[test]
    fn print_screen_and_sysrq_are_the_shells_screenshot_key_with_or_without_the_logo_key() {
        let mut k = Keyboard::default();
        // E0 37 (E0 2A before it is a pretend Shift), and 54: SysRq, as a
        // PS/2 keyboard sends Print Screen with Alt held.
        assert!(is_print_screen(0x37, true) && is_print_screen(0x54, false));
        assert!(!is_print_screen(0x37, false), "keypad *");
        assert_eq!(k.shell_key(0x37, true), Some(Key::PrintScreen));
        assert_eq!(k.shell_key(0x54, false), Some(Key::PrintScreen));
        assert_eq!(k.shell_key(0x37, false), Some(Key::Char('*')));
        k.key(0x2A, true, false);
        assert!(!k.mods.shift, "E0 2A is not Shift");
        // Win+Print Screen: the logo key's shortcut.
        let mut logo = LogoKey::default();
        assert_eq!(logo.key(&k, 0x5B, true, false), Logo::Swallow);
        assert_eq!(logo.key(&k, 0x37, true, false), Logo::Shortcut(Key::PrintScreen));
        // Win+Shift+S: S with Shift held.
        k.key(0x2A, false, false);
        assert_eq!(logo.key(&k, 0x1F, false, false), Logo::Shortcut(Key::Char('S')));
    }

    /// #872: Alt+F4 (and Alt+Shift+F4) going down asks the window in
    /// front to close; F4 alone, its release, Ctrl+Alt+F4 (AltGr+F4) and
    /// other keys with Alt do not.
    #[test]
    fn alt_f4_asks_the_window_in_front_to_close() {
        let alt = Mods { alt: true, ..Mods::default() };
        assert!(is_close_window(0x3E, false, false, alt));
        assert!(is_close_window(0x3E, false, false, Mods { shift: true, ..alt }));
        assert!(!is_close_window(0x3E, false, true, alt), "let go");
        assert!(!is_close_window(0x3E, false, false, Mods::default()), "F4 alone");
        assert!(!is_close_window(0x3E, false, false, Mods { ctrl: true, ..alt }), "Ctrl+Alt+F4, AltGr+F4");
        assert!(!is_close_window(0x3D, false, false, alt), "Alt+F3");
        assert!(!is_close_window(0x3E, true, false, alt), "an extended key");
    }

    #[test]
    fn caps_lock_capitalises_letters_and_shift_undoes_it() {
        let mut k = Keyboard::default();
        let a = 0x1E;
        assert_eq!(k.character(a, false), Some('a' as u32));
        assert!(press(&mut k, CAPS_LOCK));
        assert!(k.locks.caps);
        assert_eq!(k.character(a, false), Some('A' as u32));
        assert_eq!(k.shell_key(a, false), Some(Key::Char('A')));
        // Not digits or punctuation.
        assert_eq!(k.character(0x02, false), Some('1' as u32));
        assert_eq!(k.character(0x27, false), Some(';' as u32));
        // Shift with Caps Lock: lower case; other keys shifted as ever.
        k.key(0x2A, false, false);
        assert_eq!(k.character(a, false), Some('a' as u32));
        assert_eq!(k.character(0x02, false), Some('!' as u32));
        k.key(0x2A, false, true);
        // The virtual key is the same either way.
        assert_eq!(k.virtual_key(a, false), Some(0x41));
        assert!(press(&mut k, CAPS_LOCK));
        assert_eq!(k.character(a, false), Some('a' as u32));
    }

    #[test]
    fn a_held_lock_key_toggles_once() {
        let mut k = Keyboard::default();
        // PS/2 repeats the make code while a key is held.
        assert!(k.key(CAPS_LOCK, false, false));
        assert!(!k.key(CAPS_LOCK, false, false));
        assert!(!k.key(CAPS_LOCK, false, false));
        assert!(!k.key(CAPS_LOCK, false, true));
        assert!(k.locks.caps);
        assert!(press(&mut k, SCROLL_LOCK));
        assert!(press(&mut k, NUM_LOCK));
        assert_eq!(k.locks, Locks { caps: true, num: true, scroll: true });
        assert_eq!((k.locks.usb_lights(), k.locks.ps2_lights()), (7, 7));
        assert!(press(&mut k, CAPS_LOCK));
        assert_eq!((k.locks.usb_lights(), k.locks.ps2_lights()), (0b101, 0b011));
    }

    #[test]
    fn num_lock_switches_the_keypad() {
        let mut k = Keyboard::default();
        let seven = 0x47;
        // Off: navigation.
        assert_eq!(k.virtual_key(seven, false), Some(0x24));
        assert_eq!(k.shell_key(seven, false), Some(Key::Home));
        assert_eq!(k.character(seven, false), None);
        assert_eq!(k.virtual_key(0x4C, false), Some(0x0C), "5: VK_CLEAR");
        assert!(press(&mut k, NUM_LOCK));
        // On: digits.
        assert_eq!(k.virtual_key(seven, false), Some(0x67));
        assert_eq!(k.character(seven, false), Some('7' as u32));
        assert_eq!(k.character(0x52, false), Some('0' as u32));
        assert_eq!(k.character(0x53, false), Some('.' as u32));
        assert_eq!(k.virtual_key(0x53, false), Some(0x6E));
        // Shift turns it back for the moment.
        k.key(0x36, false, false);
        assert_eq!(k.virtual_key(0x50, false), Some(0x28));
        assert_eq!(k.shell_key(0x50, false), Some(Key::Down));
        k.key(0x36, false, true);
        // The grey keys are never digits.
        assert_eq!(k.virtual_key(0x47, true), Some(0x24));
        // The operators type the same either way.
        assert_eq!(k.character(0x37, false), Some('*' as u32));
        assert_eq!(k.character(0x4E, false), Some('+' as u32));
        assert_eq!(k.character(0x35, true), Some('/' as u32));
        assert_eq!(k.virtual_key(0x4A, false), Some(0x6D));
    }

    #[test]
    fn modifiers_and_their_pretend_shifts() {
        let mut k = Keyboard::default();
        // A PS/2 keyboard's E0 2A around a grey arrow is not Shift.
        k.key(0x2A, true, false);
        assert!(!k.mods.shift);
        k.key(0x1D, true, false);
        assert!(k.mods.ctrl, "right Ctrl");
        assert_eq!(k.character(0x2E, false), Some(3), "Ctrl+C");
        k.key(0x1D, true, true);
        k.key(0x38, false, false);
        assert!(k.mods.alt);
        assert_eq!(k.virtual_key(CAPS_LOCK, false), Some(VK_CAPITAL));
        assert_eq!(k.virtual_key(NUM_LOCK, false), Some(VK_NUMLOCK));
        assert_eq!(k.virtual_key(SCROLL_LOCK, false), Some(VK_SCROLL));
    }

    #[test]
    fn the_keys_the_desktop_always_had() {
        let k = Keyboard::default();
        assert_eq!(k.virtual_key(0x10, false), Some('Q' as u32));
        assert_eq!(k.virtual_key(0x3B, false), Some(0x70));
        assert_eq!(k.virtual_key(0x48, true), Some(0x26));
        assert_eq!(k.shell_key(0x5B, true), Some(Key::Logo));
        assert_eq!(k.shell_key(0x3C, false), Some(Key::F2));
        assert_eq!(k.shell_key(0x52, true), Some(Key::Insert), "Shift+Insert, Ctrl+Insert (#618)");
        assert_eq!(k.character(0x1C, false), Some(0x0D));
        assert_eq!(k.character(0x0E, false), Some(0x08));
        assert_eq!(k.character(0x2B, false), Some('\\' as u32));
        assert_eq!(k.character(0x29, false), Some('`' as u32));
        assert_eq!(k.character(0x3B, false), None, "F1 types nothing");
    }

    #[test]
    fn polish_programmers_types_its_letters_with_altgr_and_programs_see_ctrl_alt() {
        let mut k = Keyboard { layout: kbdlayout::POLISH.hkl(), ..Keyboard::default() };
        assert!(k.right_alt_is_altgr());
        // Right Alt (E0 38): AltGr.
        k.key(0x38, true, false);
        assert!(k.altgr());
        assert_eq!(k.character(0x1E, false), Some('ą' as u32), "not Ctrl+A's control character");
        assert_eq!(k.shell_key(0x2C, false), Some(Key::Char('ż')));
        k.key(0x2A, false, false);
        assert_eq!(k.character(0x1E, false), Some('Ą' as u32));
        k.key(0x2A, false, true);
        assert_eq!(k.virtual_key(0x1E, false), Some(0x41), "the key is still A");
        k.key(0x38, true, true);
        assert!(!k.altgr());
        assert_eq!(k.character(0x1E, false), Some('a' as u32));
        // Left Alt is Alt: Alt+A, a menu's key.
        k.key(0x38, false, false);
        assert!(!k.altgr());
        // Ctrl+Alt is AltGr too, as on Windows.
        k.key(0x1D, false, false);
        assert!(k.altgr());
        assert_eq!(k.character(0x2E, false), Some('ć' as u32));
        // US: right Alt is Alt, Ctrl+Alt nothing more.
        let mut us = Keyboard::default();
        us.key(0x38, true, false);
        assert!(!us.altgr() && !us.right_alt_is_altgr());
        assert_eq!(us.character(0x1E, false), Some('a' as u32));
    }

    /// #1811: the keyboard gives a program with Ctrl held what Windows'
    /// TranslateMessage does (measured, `kbdlayout::ctrl_char`): Ctrl+1
    /// no "1", Ctrl+A 0x01, Ctrl+[ 0x1B, Ctrl+Shift+6 0x1E, Ctrl+Enter
    /// 0x0A; Ctrl+Alt+A nothing in US; AltGr's letters in Polish as before.
    #[test]
    fn ctrl_with_a_key_types_what_windows_types() {
        let mut k = Keyboard::default();
        k.key(0x1D, false, false);
        assert_eq!(k.character(0x02, false), None, "Ctrl+1");
        assert_eq!(k.character(0x0B, false), None, "Ctrl+0");
        assert_eq!(k.character(0x1E, false), Some(0x01), "Ctrl+A");
        assert_eq!(k.character(0x1A, false), Some(0x1B), "Ctrl+[");
        assert_eq!(k.character(0x1C, false), Some(0x0A), "Ctrl+Enter");
        assert_eq!(k.character(0x0F, false), None, "Ctrl+Tab");
        k.key(0x2A, false, false);
        assert_eq!(k.character(0x07, false), Some(0x1E), "Ctrl+Shift+6");
        assert_eq!(k.character(0x03, false), Some(0x00), "Ctrl+Shift+2");
        k.key(0x2A, false, true);
        k.key(0x38, false, false);
        assert_eq!(k.character(0x1E, false), None, "Ctrl+Alt+A in US");
        let mut pl = Keyboard { layout: kbdlayout::POLISH.hkl(), ..Keyboard::default() };
        pl.key(0x1D, false, false);
        pl.key(0x38, false, false);
        assert_eq!(pl.character(0x1E, false), Some('ą' as u32), "Ctrl+Alt is AltGr there");
        let mut fr = Keyboard { layout: kbdlayout::FRENCH.hkl(), ..Keyboard::default() };
        fr.key(0x1D, false, false);
        assert_eq!(fr.character(0x0B, false), Some(0x00), "French Ctrl+0");
        assert_eq!(fr.character(0x10, false), Some(0x01), "French Ctrl+A, where A is");
    }

    #[test]
    fn german_is_qwertz_and_its_dead_keys_compose() {
        let mut k = Keyboard { layout: kbdlayout::GERMAN.hkl(), ..Keyboard::default() };
        assert_eq!(k.virtual_key(0x15, false), Some(0x5A), "Z where German has it");
        assert_eq!(k.character(0x15, false), Some('z' as u32));
        assert_eq!(k.character(0x0C, false), Some('ß' as u32));
        assert_eq!(k.character(0x28, false), Some('ä' as u32));
        assert_eq!(k.shell_key(0x27, false), Some(Key::Char('ö')));
        k.key(0x38, true, false);
        assert_eq!(k.character(0x10, false), Some('@' as u32), "AltGr+Q");
        k.key(0x38, true, true);
        // ^ then e: ê; the dead key types nothing itself.
        assert_eq!(k.typing(0x29, false), Typing::default());
        assert!(k.dead_pending());
        assert_eq!(k.typing(0x12, false), Typing { before: None, ch: Some('ê' as u32) });
        assert!(!k.dead_pending());
        // ´ then Shift (nothing), then E: É.
        k.typing(0x0D, false);
        k.key(0x2A, false, false);
        assert_eq!(k.typing(0x2A, false), Typing::default(), "Shift keeps the accent waiting");
        assert_eq!(k.typing(0x12, false), Typing { before: None, ch: Some('É' as u32) });
        k.key(0x2A, false, true);
        // ^ then x: both; ^ then Space: the accent.
        k.typing(0x29, false);
        assert_eq!(k.typing(0x2D, false), Typing { before: Some('^' as u32), ch: Some('x' as u32) });
        k.typing(0x29, false);
        assert_eq!(k.typing(0x39, false), Typing { before: None, ch: Some('^' as u32) });
        // Two dead keys: the first types, the second waits.
        k.typing(0x29, false);
        assert_eq!(k.typing(0x29, false), Typing { before: Some('^' as u32), ch: None });
        assert!(k.dead_pending());
    }

    #[test]
    fn the_keypads_decimal_key_types_the_layouts_separator() {
        // #701: German and Polish type ',' (KBDGR, KBDPL1), US '.'.
        let mut k = Keyboard { layout: kbdlayout::GERMAN.hkl(), ..Keyboard::default() };
        press(&mut k, NUM_LOCK);
        assert_eq!(k.character(0x53, false), Some(',' as u32));
        assert_eq!(k.virtual_key(0x53, false), Some(0x6E));
        k.layout = kbdlayout::POLISH.hkl();
        assert_eq!(k.character(0x53, false), Some(',' as u32));
        k.layout = 0;
        assert_eq!(k.character(0x53, false), Some('.' as u32));
    }

    #[test]
    fn a_dead_key_waiting_in_one_layout_is_dropped_in_another() {
        // #715: German ^ waits; the user switches to Polish (Programmers):
        // its next key types alone (the program that refused the switch
        // keeps the accent itself), and the same layout again keeps it.
        let mut k = Keyboard { layout: kbdlayout::GERMAN.hkl(), ..Keyboard::default() };
        assert_eq!(k.typing(0x29, false), Typing { before: None, ch: None });
        k.set_layout(kbdlayout::GERMAN.hkl());
        assert!(k.dead_pending(), "the same layout");
        k.set_layout(kbdlayout::POLISH.hkl());
        assert!(!k.dead_pending());
        assert_eq!(k.typing(0x12, false), Typing { before: None, ch: Some('e' as u32) });
    }

    #[test]
    fn a_key_says_where_it_came_from() {
        // #702: the key, the modifiers and the layout, for a program that
        // has another layout when it takes the key.
        let mut k = Keyboard { layout: kbdlayout::POLISH.hkl(), ..Keyboard::default() };
        k.key(0x2A, false, false);
        k.key(0x38, true, false);
        let origin = k.origin(0x1E, false).unwrap();
        assert_eq!(origin, KeyOrigin { hkl: kbdlayout::POLISH.hkl(), scan: 0x1E, shift: true, ctrl: false, altgr: true, caps: false });
        assert_eq!(k.origin(0x48, true), None, "an arrow: every layout's");
        assert_eq!(k.origin(0x3B, false), None, "F1");
        assert_eq!(k.origin(0x53, false).map(|o| o.scan), Some(0x53), "the keypad's decimal key");
    }

    #[test]
    fn the_new_layouts_type_through_the_desktop() {
        // #693: Czech (SGCAPS), Russian, Spanish's dead accent.
        let mut k = Keyboard { layout: kbdlayout::CZECH.hkl(), ..Keyboard::default() };
        assert_eq!(k.character(0x04, false), Some('š' as u32));
        assert_eq!(k.virtual_key(0x04, false), Some(0x33));
        press(&mut k, CAPS_LOCK);
        assert_eq!(k.character(0x04, false), Some('Š' as u32));
        press(&mut k, CAPS_LOCK);
        k.layout = kbdlayout::RUSSIAN.hkl();
        assert_eq!(k.character(0x10, false), Some('й' as u32));
        assert_eq!(k.virtual_key(0x10, false), Some(0x51));
        k.layout = kbdlayout::SPANISH.hkl();
        assert_eq!(k.typing(0x28, false), Typing::default(), "´ waits");
        assert_eq!(k.typing(0x18, false), Typing { before: None, ch: Some('ó' as u32) });
        k.layout = kbdlayout::US_INTERNATIONAL.hkl();
        k.typing(0x28, false);
        assert_eq!(k.typing(0x1F, false), Typing { before: Some('\'' as u32), ch: Some('s' as u32) }, "' then s: both");
    }

    #[test]
    fn a_layout_change_changes_what_keys_type() {
        let mut k = Keyboard::default();
        assert_eq!(k.character(0x2C, false), Some('z' as u32));
        k.layout = kbdlayout::GERMAN.hkl();
        assert_eq!(k.character(0x2C, false), Some('y' as u32));
        k.layout = kbdlayout::FRENCH.hkl();
        assert_eq!(k.character(0x10, false), Some('a' as u32));
        assert_eq!(k.character(0x03, false), Some('é' as u32));
        k.layout = 0x0422_0422;
        assert_eq!(k.character(0x2C, false), Some('z' as u32), "a layout OTW lacks (Ukrainian): US");
    }
}
