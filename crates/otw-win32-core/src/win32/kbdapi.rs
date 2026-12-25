//! USER32's keyboard-layout functions (#505): which layout a program
//! types in, switching it, and the session's list, answering as Windows
//! does and as the desktop types (`kbdlayout`).
//!
//! A program has its own layout (Windows': its threads'), told by the
//! desktop when the user switches (`RawInput::Layout`, which becomes
//! `WM_INPUTLANGCHANGEREQUEST`; DefWindowProc accepts it and the window
//! hears `WM_INPUTLANGCHANGE`) or chosen by the program itself
//! (`ActivateKeyboardLayout`, `LoadKeyboardLayout` with KLF_ACTIVATE).
//! Until either, it has the system's (`kbdlayout::current`).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::win32::kbdlayout;
use crate::win32::user::{children, send};
use crate::win32::{read_cstr_at, unicode, ApiContext, ApiOutcome, GuestMemory};

pub const WM_INPUTLANGCHANGEREQUEST: u32 = 0x0050;
pub const WM_INPUTLANGCHANGE: u32 = 0x0051;
/// WM_INPUTLANGCHANGEREQUEST's wParam: the next layout (a hotkey forward).
pub const INPUTLANGCHANGE_FORWARD: u32 = 0x0002;
pub const INPUTLANGCHANGE_BACKWARD: u32 = 0x0004;
/// The new layout's character set is the system's (Western).
pub const INPUTLANGCHANGE_SYSCHARSET: u32 = 0x0001;

const HKL_PREV: u32 = 0;
const HKL_NEXT: u32 = 1;
const KLF_ACTIVATE: u32 = 0x0001;
const ERROR_INVALID_PARAMETER: u32 = 87;

pub fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "GetKeyboardLayout" | "UnloadKeyboardLayout" | "GetKeyboardLayoutNameW" | "GetKeyboardLayoutNameA" => 1,
        "GetKeyboardLayoutList" | "ActivateKeyboardLayout" | "LoadKeyboardLayoutW" | "LoadKeyboardLayoutA" | "VkKeyScanExW" | "VkKeyScanExA" => 2,
        _ => return None,
    })
}

/// The program's layout (its own, else the system's).
pub fn layout(ctx: &ApiContext) -> u32 {
    match ctx.shared.borrow().gui.keyboard_layout {
        0 => kbdlayout::current(),
        hkl => hkl,
    }
}

/// The program types in `hkl` from now on: the desktop is told (it types
/// for the program in it, and the notification area shows it), and with
/// `notify` the window with the keyboard hears WM_INPUTLANGCHANGE (its
/// top-level window, which DefWindowProc passes to its children).
/// Returns the layout it had.
pub fn activate(ctx: &ApiContext, memory: &mut dyn GuestMemory, hkl: u32, notify: bool) -> u32 {
    let before = layout(ctx);
    let top = {
        let mut shared = ctx.shared.borrow_mut();
        shared.gui.keyboard_layout = hkl;
        shared.gui.shown.set_layout(hkl);
        let focus = if shared.gui.focus_hwnd != 0 { shared.gui.focus_hwnd } else { shared.gui.active_hwnd };
        shared.gui.top_level_for(focus).unwrap_or(focus)
    };
    if notify && top != 0 {
        send(ctx, memory, top, WM_INPUTLANGCHANGE, kbdlayout::of(hkl).charset, hkl);
    }
    before
}

/// The window procedure has answered a user's switch
/// (WM_INPUTLANGCHANGEREQUEST, `dispatch_message`): the desktop, which
/// typed in the new layout at once, is told the one the program has now,
/// the old one if it refused (#692).
pub fn request_answered(ctx: &ApiContext) {
    let hkl = layout(ctx);
    ctx.shared.borrow().gui.shown.set_layout(hkl);
}

/// The layout a program typed in before a switch (the `from` of
/// `RawInput::Layout`): its own, or the system's when it has none.
pub fn switched_from(own: u32, system: u32) -> u32 {
    if own != 0 {
        own
    } else {
        system
    }
}

/// DefWindowProc's part: a request is taken (the layout switched, then
/// WM_INPUTLANGCHANGE), and WM_INPUTLANGCHANGE goes on to the window's
/// children.
pub fn def_window_proc(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, msg: u32, wparam: u32, lparam: u32) -> Option<u32> {
    match msg {
        WM_INPUTLANGCHANGEREQUEST => {
            activate(ctx, memory, lparam, true);
            Some(0)
        }
        WM_INPUTLANGCHANGE => {
            let kids = children(&ctx.shared.borrow().gui, hwnd);
            for child in kids {
                send(ctx, memory, child, WM_INPUTLANGCHANGE, wparam, lparam);
            }
            Some(1)
        }
        _ => None,
    }
}

/// The request a switch by the user becomes, for the window with the
/// keyboard (`RawInput::Layout`): `flags` are INPUTLANGCHANGE_*.
pub fn request_flags(hkl: u32, back: bool) -> u32 {
    let charset = if kbdlayout::of(hkl).charset == 0 { INPUTLANGCHANGE_SYSCHARSET } else { 0 };
    charset | if back { INPUTLANGCHANGE_BACKWARD } else { INPUTLANGCHANGE_FORWARD }
}

pub fn dispatch(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u32]) -> Option<ApiOutcome> {
    let count = arg_count(name)?;
    if args.len() < count {
        return None;
    }
    let ok = |value: u32| Some(ApiOutcome::new(value, count));
    // A pointer argument whole: a 64-bit program's may be above 4 GiB
    // (#2028).
    let arg = |i: usize| crate::win32::x64::whole_arg(ctx, args, i);
    match name {
        // (thread): every thread of a program has its layout.
        // A thread that ended or never was has none (#873): 0, the last
        // error left as it was.
        "GetKeyboardLayout" if crate::win32::user::no_such_thread(ctx, args[0], memory.current_thread()) => ok(0),
        "GetKeyboardLayout" => ok(layout(ctx)),
        // (count, HKL array): the count when 0 or no array.
        "GetKeyboardLayoutList" => {
            let list = kbdlayout::loaded();
            let array = arg(1);
            if args[0] == 0 || array == 0 {
                return ok(list.len() as u32);
            }
            let n = list.len().min(args[0] as usize);
            for (i, hkl) in list.iter().take(n).enumerate() {
                if memory.ptr_size() == 8 {
                    let _ = memory.write_bytes_at(array + i as u64 * 8, &u64::from(*hkl).to_le_bytes());
                } else {
                    let _ = memory.write_bytes_at(array + i as u64 * 4, &hkl.to_le_bytes());
                }
            }
            ok(n as u32)
        }
        // (HKL or HKL_NEXT/HKL_PREV, flags): the layout it had, or 0.
        "ActivateKeyboardLayout" => {
            let current = layout(ctx);
            let hkl = match args[0] {
                HKL_NEXT | HKL_PREV => kbdlayout::step(&kbdlayout::loaded(), current, args[0] == HKL_PREV).unwrap_or(current),
                hkl if kbdlayout::by_hkl(hkl).is_some() => hkl,
                _ => {
                    ctx.shared.borrow_mut().last_error = ERROR_INVALID_PARAMETER;
                    return ok(0);
                }
            };
            if hkl == current {
                return ok(current);
            }
            ok(activate(ctx, memory, hkl, true))
        }
        // (KLID text, flags): its HKL, loaded for the session; 0 for a
        // layout OTW does not have.
        "LoadKeyboardLayoutW" | "LoadKeyboardLayoutA" => {
            let text = if name.ends_with('W') { String::from_utf16_lossy(&unicode::read_wstr_at(memory, arg(0))) } else { String::from_utf8_lossy(&read_cstr_at(memory, arg(0))).into_owned() };
            let Some(layout) = kbdlayout::parse_klid(&text).and_then(kbdlayout::by_klid) else {
                ctx.shared.borrow_mut().last_error = ERROR_INVALID_PARAMETER;
                return ok(0);
            };
            let hkl = layout.hkl();
            kbdlayout::load(hkl);
            if args[1] & KLF_ACTIVATE != 0 && hkl != self::layout(ctx) {
                activate(ctx, memory, hkl, true);
            }
            ok(hkl)
        }
        "UnloadKeyboardLayout" => ok(1),
        // (buffer of KL_NAMELENGTH = 9): the KLID of the program's layout.
        "GetKeyboardLayoutNameW" | "GetKeyboardLayoutNameA" => {
            let text = kbdlayout::klid_text(kbdlayout::of(layout(ctx)).klid);
            if name.ends_with('W') {
                unicode::write_wide_at(memory, arg(0), &text.encode_utf16().collect::<Vec<_>>(), true);
            } else {
                let _ = memory.write_bytes_at(arg(0), &[text.as_bytes(), b"\0"].concat());
            }
            ok(1)
        }
        // (character, HKL): the key and the shift state that type it.
        "VkKeyScanExW" | "VkKeyScanExA" => ok(vk_key_scan(args[0], args[1])),
        _ => None,
    }
}

/// `VkKeyScan(Ex)`: the virtual key in the low byte, the shift state in
/// the high one (1 Shift, 2 Ctrl, 4 Alt: AltGr is 6); 0xFFFF for a
/// character no key types.
pub fn vk_key_scan(c: u32, hkl: u32) -> u32 {
    let layout = kbdlayout::of(if hkl == 0 { kbdlayout::current() } else { hkl });
    match c {
        0x0D => return 0x0D,
        0x09 => return 0x09,
        0x08 => return 0x08,
        0x1B => return 0x1B,
        _ => {}
    }
    let Some(c) = char::from_u32(c & 0xFFFF) else {
        return 0xFFFF;
    };
    let Some((scan, level)) = layout.find(c) else {
        return 0xFFFF;
    };
    let Some(vk) = layout.virtual_key(scan) else {
        return 0xFFFF;
    };
    let shift = u32::from(level.shift) | if level.altgr { 6 } else { 0 };
    vk | shift << 8
}

/// The character key `vk` types with the keys of `state` held (Shift,
/// AltGr as Ctrl+Alt, Caps Lock), in `hkl`, for the main block's keys;
/// `Err` with the accent for a dead key; None when it is not one of them
/// or types nothing there (Ctrl, Alt).
pub fn key_char_in(hkl: u32, vk: u8, state: &[u8]) -> Option<Result<u16, u16>> {
    let layout = kbdlayout::of(hkl);
    let down = |key: usize| state.get(key).is_some_and(|b| b & 0x80 != 0);
    let (ctrl, alt) = (down(0x11), down(0x12));
    let scan = layout.scan_of(u32::from(vk))?;
    let altgr = ctrl && alt;
    if (ctrl || alt) && !(altgr && layout.altgr) {
        return None;
    }
    let level = kbdlayout::Level { shift: down(0x10), altgr, caps: state.get(0x14).is_some_and(|b| b & 1 != 0) };
    let typed = layout.typed(scan, level)?;
    let unit = typed.char() as u32;
    if unit > 0xFFFF {
        return None;
    }
    Some(match typed {
        kbdlayout::Typed::Char(_) => Ok(unit as u16),
        kbdlayout::Typed::Dead(_) => Err(unit as u16),
    })
}

/// The virtual keys of the main block, whose key (and character) is the
/// layout's: the digits, the letters, Space and the OEM keys.
fn main_block_vk(vk: u32) -> bool {
    matches!(vk, 0x20 | 0x30..=0x39 | 0x41..=0x5A | 0xBA..=0xC0 | 0xDB..=0xDF | 0xE1 | 0xE2)
}

pub const MAPVK_VK_TO_VSC: u32 = 0;
pub const MAPVK_VSC_TO_VK: u32 = 1;
pub const MAPVK_VK_TO_CHAR: u32 = 2;
pub const MAPVK_VSC_TO_VK_EX: u32 = 3;
pub const MAPVK_VK_TO_VSC_EX: u32 = 4;

/// `MapVirtualKeyEx(code, kind, hkl)` in the layout `hkl` (#694): a
/// German Z is scan 0x15, a French A 0x10. The keys outside the main
/// block are every layout's (US's table); left and right Shift, Ctrl and
/// Alt are told apart by the _EX kinds, and MAPVK_VK_TO_VSC_EX gives the
/// right Ctrl and Alt (and the logo keys, keypad /) their 0xE0 prefix, as
/// Windows does (the arrows' scan has none there: their VK is the
/// keypad's key's too).
pub fn map_virtual_key(hkl: u32, code: u32, kind: u32) -> u32 {
    let layout = kbdlayout::of(hkl);
    match kind {
        MAPVK_VK_TO_VSC | MAPVK_VK_TO_VSC_EX => vk_to_scan(layout, code, kind == MAPVK_VK_TO_VSC_EX),
        MAPVK_VSC_TO_VK | MAPVK_VSC_TO_VK_EX => scan_to_vk(layout, code, kind == MAPVK_VSC_TO_VK_EX),
        MAPVK_VK_TO_CHAR => vk_to_char(layout, code),
        _ => 0,
    }
}

fn vk_to_scan(layout: &kbdlayout::Layout, vk: u32, ex: bool) -> u32 {
    if vk > 0xFF {
        return 0;
    }
    if main_block_vk(vk) {
        return layout.scan_of(vk).map_or(0, u32::from);
    }
    let (scan, extended) = match vk {
        0x10 | 0xA0 => (0x2A, false),
        0xA1 => (0x36, false),
        0x11 | 0xA2 => (0x1D, false),
        0xA3 => (0x1D, true),
        0x12 | 0xA4 => (0x38, false),
        0xA5 => (0x38, true),
        0x13 if ex => return 0xE11D,
        0x2C => (0x54, false),
        0x5B..=0x5D => (vk, true),
        0x6A => (0x37, false),
        0x6E => (0x53, false),
        0x6F => (0x35, true),
        0x90 => (0x45, false),
        0x91 => (0x46, false),
        _ => (crate::win32::xp_user::scan_of(vk), false),
    };
    if ex && extended {
        0xE000 | scan
    } else {
        scan
    }
}

fn scan_to_vk(layout: &kbdlayout::Layout, code: u32, ex: bool) -> u32 {
    let prefix = code >> 8;
    let scan = code & 0xFF;
    let vk = match prefix {
        0 => match scan {
            0x2A => 0xA0,
            0x36 => 0xA1,
            0x1D => 0xA2,
            0x38 => 0xA4,
            0x37 => 0x6A,
            0x45 => 0x90,
            0x46 => 0x91,
            0x4C => 0x0C,
            _ => layout.virtual_key(scan as u8).unwrap_or_else(|| crate::win32::xp_user::vk_of(scan)),
        },
        0xE0 => match scan {
            0x1D => 0xA3,
            0x38 => 0xA5,
            0x1C => 0x0D,
            0x35 => 0x6F,
            0x37 => 0x2C,
            0x46 => 0x03,
            0x5B..=0x5D => scan,
            0x47..=0x53 if scan != 0x4A && scan != 0x4C && scan != 0x4E => crate::win32::xp_user::vk_of(scan),
            _ => 0,
        },
        _ if code == 0xE11D => 0x13,
        _ => 0,
    };
    if ex {
        return vk;
    }
    match vk {
        0xA0 | 0xA1 => 0x10,
        0xA2 | 0xA3 => 0x11,
        0xA4 | 0xA5 => 0x12,
        _ => vk,
    }
}

/// MAPVK_VK_TO_CHAR: what the key types alone (a letter's capital, as
/// Windows has always answered), a dead key's accent with the top bit set.
fn vk_to_char(layout: &kbdlayout::Layout, vk: u32) -> u32 {
    if (0x41..=0x5A).contains(&vk) {
        return vk;
    }
    if main_block_vk(vk) {
        return match layout.scan_of(vk).and_then(|scan| layout.typed(scan, kbdlayout::Level::default())) {
            Some(kbdlayout::Typed::Char(c)) => c as u32,
            Some(kbdlayout::Typed::Dead(c)) => c as u32 | 0x8000_0000,
            None => 0,
        };
    }
    match vk {
        0x03 | 0x08 | 0x09 | 0x0D | 0x1B => vk,
        0x60..=0x69 => u32::from(b'0') + vk - 0x60,
        0x6A => u32::from(b'*'),
        0x6B => u32::from(b'+'),
        0x6D => u32::from(b'-'),
        // The keypad's decimal key: the layout's (',' in German, #701).
        0x6E => layout.decimal() as u32,
        0x6F => u32::from(b'/'),
        _ => 0,
    }
}

/// `GetKeyNameText`'s name of a key in `hkl` (lParam as a key message
/// has it), named as Windows names it (#694, #701): the keys that type
/// no character by the layout's name table, in its language (German
/// Ctrl: "Strg", Delete: "Entf"; OTW's own words, scripts/kbdkeynames.py);
/// a main-block key by the character it types alone (German 0x1A: "ü", a
/// letter's capital); a dead key by its name ("Akut-Akzent"), or its
/// accent where the layout names none. None for a key the layout does not
/// name (the caller's English names).
pub fn key_name_in(hkl: u32, lparam: u32) -> Option<String> {
    let scan = (lparam >> 16 & 0xFF) as u8;
    let extended = lparam & 1 << 24 != 0;
    let layout = kbdlayout::of(hkl);
    if let Some(name) = layout.key_name(scan, extended) {
        return Some(name.to_string());
    }
    if extended {
        return None;
    }
    let vk = layout.virtual_key(scan)?;
    let code = vk_to_char(layout, vk);
    let c = char::from_u32(code & 0xFFFF).filter(|&c| c != '\0')?;
    if code & 0x8000_0000 != 0 {
        if let Some(name) = layout.dead_key_name(c) {
            return Some(name.to_string());
        }
    }
    Some(c.to_string())
}

/// A key message's lParam for `vk` in the layout `hkl` (#694): the key's
/// scan code is where the layout has the key (a German Z: 0x15).
pub fn key_lparam_in(hkl: u32, vk: u32) -> u32 {
    let lparam = crate::win32::user::key_lparam(vk);
    if !main_block_vk(vk) {
        return lparam;
    }
    match kbdlayout::of(hkl).scan_of(vk) {
        Some(scan) => lparam & !0x00FF_0000 | u32::from(scan) << 16,
        None => lparam,
    }
}

/// A key message's lParam for a key event: `key_lparam_in`'s for the
/// keyboard's, and for one a program typed (SendInput, keybd_event:
/// `RawInput::Key`'s `given`) the scan code and KEYEVENTF_EXTENDEDKEY it
/// gave, as Windows builds it (#848, windows-oracle run 50322233212):
/// bits 16-23 are wScan's low byte (0 when it gave none: Windows does
/// not look the key's own up), bit 24 the flag, which a Shift's message
/// never has.
pub fn key_lparam_given(hkl: u32, vk: u32, given: Option<(u8, bool)>) -> u32 {
    match given {
        None => key_lparam_in(hkl, vk),
        Some((scan, extended)) => 1 | u32::from(scan) << 16 | u32::from(extended && crate::win32::keystate::generic(vk & 0xFF) != 0x10) << 24,
    }
}

/// The virtual key of characters typed without a key (SendInput's
/// KEYEVENTF_UNICODE; the desktop's accent of a dead key).
pub const VK_PACKET: u32 = 0xE7;

/// What a key the desktop typed ahead in another layout types in the
/// program's (`retype`): its virtual key, the characters it types
/// (WM_CHAR each: one, or a dead key's accent and the character that did
/// not go with it) and the accent of a dead key, which types WM_DEADCHAR
/// and waits for the next key.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Retyped {
    pub vk: u32,
    pub chars: Vec<u32>,
    pub dead: Option<u32>,
}

impl Retyped {
    fn key(vk: u32, ch: Option<u32>) -> Option<Self> {
        Some(Self { vk, chars: ch.into_iter().collect(), dead: None })
    }
}

/// A key the desktop translated in another layout than the program's
/// (`origin.hkl`: it typed ahead in the layout the user switched to, and
/// the program refused the switch, #702), translated again in the
/// program's layout `hkl`, as Windows translates each key on the
/// program's thread: its virtual key where `hkl` has the key, and (going
/// down) the character it types there at the same level. Keys the desktop
/// did not translate from the main block (Enter) stay.
///
/// A dead key there leaves its accent in `pending` (the program's, as
/// Windows keeps it for the thread) and the next key typed takes it: é
/// for ´ then e, both when they do not go together, as TranslateMessage
/// gives them (#715). The accent of a dead key the desktop held, which it
/// types (VK_PACKET) before a key that did not go with it, is the refused
/// layout's: that dead key was typed again here too, so it is dropped
/// (None).
pub fn retype(hkl: u32, origin: crate::win32::KeyOrigin, vk: u32, down: bool, ch: Option<u32>, pending: &mut u16) -> Option<Retyped> {
    let layout = kbdlayout::of(hkl);
    let typed_in = kbdlayout::of(origin.hkl);
    if vk == VK_PACKET {
        return if origin.hkl == hkl { Retyped::key(vk, ch) } else { None };
    }
    // The keypad's decimal key with Num Lock: the layout's character.
    if vk == 0x6E && origin.scan == 0x53 {
        return Retyped::key(vk, ch.map(|_| layout.decimal() as u32));
    }
    if typed_in.virtual_key(origin.scan) != Some(vk) {
        return Retyped::key(vk, ch);
    }
    let Some(new_vk) = layout.virtual_key(origin.scan) else {
        return Retyped::key(vk, ch);
    };
    if !down {
        return Retyped::key(new_vk, None);
    }
    // Ctrl and a key: the layout's control character, if any (not
    // AltGr's; Ctrl+1 types nothing, #1811).
    if origin.ctrl && !origin.altgr {
        return Retyped::key(new_vk, kbdlayout::ctrl_char(layout.klid, new_vk, origin.shift));
    }
    let level = kbdlayout::Level { shift: origin.shift, altgr: origin.altgr, caps: origin.caps };
    let accent = *pending;
    match layout.typed(origin.scan, level) {
        Some(kbdlayout::Typed::Char(c)) if accent != 0 && !c.is_control() => {
            *pending = 0;
            match char::from_u32(u32::from(accent)).and_then(|a| layout.compose(a, c)) {
                Some(one) => Retyped::key(new_vk, Some(one as u32)),
                None => Some(Retyped { vk: new_vk, chars: vec![u32::from(accent), c as u32], dead: None }),
            }
        }
        Some(kbdlayout::Typed::Char(c)) => Retyped::key(new_vk, Some(c as u32)),
        // A dead key: its accent waits for the next key.
        Some(kbdlayout::Typed::Dead(a)) if accent == 0 => {
            *pending = a as u16;
            Some(Retyped { vk: new_vk, chars: Vec::new(), dead: Some(a as u32) })
        }
        // A second one: both accents, none waits (as ToUnicode).
        Some(kbdlayout::Typed::Dead(a)) => {
            *pending = 0;
            Some(Retyped { vk: new_vk, chars: vec![u32::from(accent), a as u32], dead: None })
        }
        None => Retyped::key(new_vk, None),
    }
}

/// `ToUnicodeEx`'s answer (and ToAscii's before its code page): the
/// characters key `vk` types with `state` in `hkl`, the program's pending
/// dead key (`pending`, 0 for none) taken into account and kept, as
/// Windows keeps it for a thread: a dead key writes its accent, waits and
/// gives -1; the next key's letter comes accented (1), or, when the two do
/// not compose, both come (2); a key that types nothing (Shift) leaves it
/// waiting. A key release (bit 15 of `scan`) types nothing.
pub fn translate(hkl: u32, vk: u32, scan: u32, state: &[u8], pending: &mut u16) -> (Vec<u16>, i32) {
    if scan & 0x8000 != 0 {
        return (Vec::new(), 0);
    }
    let layout = kbdlayout::of(hkl);
    let down = |key: usize| state.get(key).is_some_and(|b| b & 0x80 != 0);
    let (ctrl, alt) = (down(0x11), down(0x12));
    // Ctrl without Alt: the layout's control characters alone (#1811,
    // measured: Ctrl+digit gives nothing). The dead key waiting stays.
    if ctrl && !alt {
        return match kbdlayout::ctrl_char(layout.klid, vk & 0xFF, down(0x10)) {
            Some(c) => (vec![c as u16], 1),
            None => (Vec::new(), 0),
        };
    }
    // Alt without Ctrl: what the key types alone (WM_SYSCHAR's), but for
    // the keypad's digits (Alt+digits there is a character's code).
    if alt && !ctrl {
        if (0x60..=0x69).contains(&(vk & 0xFF)) {
            return (Vec::new(), 0);
        }
        let mut alone = state.to_vec();
        for key in [0x12, 0xA4, 0xA5] {
            if let Some(byte) = alone.get_mut(key) {
                *byte = 0;
            }
        }
        return translate(hkl, vk, scan, &alone, pending);
    }
    let vk = vk as u8;
    let layouts_key = layout.scan_of(u32::from(vk)).is_some() && (!(ctrl || alt) || (ctrl && alt && layout.altgr));
    let typed = match key_char_in(hkl, vk, state) {
        Some(typed) => Some(typed),
        // The keypad's decimal key: the layout's (',' in German, #701).
        None if vk == 0x6E && !(ctrl || alt) => Some(Ok(layout.decimal() as u16)),
        None if !layouts_key => crate::win32::misc::key_char(vk, state).map(Ok),
        None => None,
    };
    let Some(typed) = typed else {
        return (Vec::new(), 0);
    };
    let accent = core::mem::take(pending);
    match (accent, typed) {
        (0, Ok(c)) => (vec![c], 1),
        (0, Err(dead)) => {
            *pending = dead;
            (vec![dead], -1)
        }
        (accent, Ok(c)) => {
            let composed = char::from_u32(u32::from(accent)).zip(char::from_u32(u32::from(c))).and_then(|(a, b)| layout.compose(a, b));
            match composed {
                Some(one) if (one as u32) <= 0xFFFF => (vec![one as u16], 1),
                _ => (vec![accent, c], 2),
            }
        }
        (accent, Err(dead)) => (vec![accent, dead], 2),
    }
}

/// `translate` for the program: its pending dead key is kept between
/// calls, unless `flags` has bit 2 (Windows 10's "keyboard state is not
/// changed").
pub fn translate_for(ctx: &ApiContext, hkl: u32, vk: u32, scan: u32, state: &[u8], flags: u32) -> (Vec<u16>, i32) {
    let mut pending = ctx.shared.borrow().gui.dead_key;
    let answer = translate(hkl, vk, scan, state, &mut pending);
    if flags & 4 == 0 {
        ctx.shared.borrow_mut().gui.dead_key = pending;
    }
    answer
}

#[cfg(test)]
#[path = "kbdapi_high_tests.rs"]
mod high_tests;

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::*;
    use crate::win32::kbdlayout::{FRENCH, GERMAN, POLISH};

    #[test]
    fn vk_key_scan_finds_the_key_and_its_shift_state() {
        assert_eq!(vk_key_scan('a' as u32, kbdlayout::HKL_US), 0x41);
        assert_eq!(vk_key_scan('A' as u32, kbdlayout::HKL_US), 0x141);
        assert_eq!(vk_key_scan('@' as u32, kbdlayout::HKL_US), 0x132);
        assert_eq!(vk_key_scan('@' as u32, GERMAN.hkl()), 0x651, "AltGr+Q");
        assert_eq!(vk_key_scan('z' as u32, GERMAN.hkl()), 0x5A);
        assert_eq!(vk_key_scan('ż' as u32, POLISH.hkl()), 0x65A);
        assert_eq!(vk_key_scan('ż' as u32, kbdlayout::HKL_US), 0xFFFF);
        assert_eq!(vk_key_scan('\r' as u32, GERMAN.hkl()), 0x0D);
    }

    #[test]
    fn key_char_in_a_layout_with_altgr_and_dead_keys() {
        let mut state = [0u8; 256];
        assert_eq!(key_char_in(GERMAN.hkl(), 0x5A, &state), Some(Ok('z' as u16)));
        assert_eq!(key_char_in(GERMAN.hkl(), 0xDB, &state), Some(Ok('ß' as u16)), "the key where US has -");
        state[0x11] = 0x80;
        state[0x12] = 0x80;
        assert_eq!(key_char_in(POLISH.hkl(), 0x41, &state), Some(Ok('ą' as u16)), "AltGr is Ctrl+Alt");
        assert_eq!(key_char_in(kbdlayout::HKL_US, 0x41, &state), None, "US has no AltGr");
        state[0x11] = 0;
        assert_eq!(key_char_in(POLISH.hkl(), 0x41, &state), None, "Alt+A");
        state[0x12] = 0;
        assert_eq!(key_char_in(FRENCH.hkl(), 0xDD, &state), Some(Err('^' as u16)), "the dead circumflex");
        assert_eq!(key_char_in(kbdlayout::HKL_US, 0x70, &state), None, "F1: not the main block's");
    }

    #[test]
    fn map_virtual_key_follows_the_layout() {
        // #694: Windows' answers (MapVirtualKeyEx; the _EX kinds as
        // Wine's tests check them on Windows).
        let (de, fr, pl, us) = (GERMAN.hkl(), FRENCH.hkl(), POLISH.hkl(), kbdlayout::HKL_US);
        assert_eq!(map_virtual_key(de, 0x5A, MAPVK_VK_TO_VSC), 0x15, "a German Z is where US has Y");
        assert_eq!(map_virtual_key(de, 0x59, MAPVK_VK_TO_VSC), 0x2C);
        assert_eq!(map_virtual_key(us, 0x5A, MAPVK_VK_TO_VSC), 0x2C);
        assert_eq!(map_virtual_key(de, 0x15, MAPVK_VSC_TO_VK), 0x5A);
        assert_eq!(map_virtual_key(de, 0x2C, MAPVK_VSC_TO_VK), 0x59);
        assert_eq!(map_virtual_key(de, 0x1A, MAPVK_VSC_TO_VK), 0xBA, "ü is VK_OEM_1");
        assert_eq!(map_virtual_key(de, 0xBA, MAPVK_VK_TO_VSC), 0x1A);
        assert_eq!(map_virtual_key(fr, 0x41, MAPVK_VK_TO_VSC), 0x10, "a French A is where US has Q");
        assert_eq!(map_virtual_key(fr, 0x10, MAPVK_VSC_TO_VK), 0x41);
        assert_eq!(map_virtual_key(fr, 0x32, MAPVK_VSC_TO_VK), 0xBC, "the comma where US has M");
        assert_eq!(map_virtual_key(pl, 0x5A, MAPVK_VK_TO_VSC), 0x2C, "Polish (Programmers) is QWERTY");
        // Keys outside the main block are every layout's.
        assert_eq!(map_virtual_key(de, 0x70, MAPVK_VK_TO_VSC), 0x3B);
        assert_eq!(map_virtual_key(de, 0x0D, MAPVK_VK_TO_VSC), 0x1C);
        assert_eq!(map_virtual_key(de, 0x26, MAPVK_VK_TO_VSC_EX), 0x48, "an arrow: no prefix");
        // Left and right.
        assert_eq!(map_virtual_key(de, 0x2A, MAPVK_VSC_TO_VK), 0x10);
        assert_eq!(map_virtual_key(de, 0x36, MAPVK_VSC_TO_VK), 0x10);
        assert_eq!(map_virtual_key(de, 0x2A, MAPVK_VSC_TO_VK_EX), 0xA0);
        assert_eq!(map_virtual_key(de, 0x36, MAPVK_VSC_TO_VK_EX), 0xA1);
        assert_eq!(map_virtual_key(de, 0x1D, MAPVK_VSC_TO_VK_EX), 0xA2);
        assert_eq!(map_virtual_key(de, 0xE01D, MAPVK_VSC_TO_VK_EX), 0xA3);
        assert_eq!(map_virtual_key(de, 0xE01D, MAPVK_VSC_TO_VK), 0x11);
        assert_eq!(map_virtual_key(de, 0x37, MAPVK_VSC_TO_VK_EX), 0x6A);
        assert_eq!(map_virtual_key(de, 0xE037, MAPVK_VSC_TO_VK_EX), 0x2C);
        assert_eq!(map_virtual_key(de, 0x45, MAPVK_VSC_TO_VK_EX), 0x90);
        assert_eq!(map_virtual_key(de, 0x46, MAPVK_VSC_TO_VK_EX), 0x91);
        assert_eq!(map_virtual_key(de, 0x4B, MAPVK_VSC_TO_VK), 0x25, "the arrow, not the keypad's 4");
        assert_eq!(map_virtual_key(de, 0x011D, MAPVK_VSC_TO_VK_EX), 0);
        assert_eq!(map_virtual_key(de, 0xA3, MAPVK_VK_TO_VSC), 0x1D);
        assert_eq!(map_virtual_key(de, 0xA3, MAPVK_VK_TO_VSC_EX), 0xE01D);
        assert_eq!(map_virtual_key(de, 0xA5, MAPVK_VK_TO_VSC_EX), 0xE038);
        assert_eq!(map_virtual_key(de, 0xA1, MAPVK_VK_TO_VSC_EX), 0x36);
        assert_eq!(map_virtual_key(de, 0x10, MAPVK_VK_TO_VSC), 0x2A);
        assert_eq!(map_virtual_key(de, 0x6A, MAPVK_VK_TO_VSC_EX), 0x37);
        assert_eq!(map_virtual_key(de, 0x90, MAPVK_VK_TO_VSC_EX), 0x45);
        assert_eq!(map_virtual_key(de, 0x91, MAPVK_VK_TO_VSC_EX), 0x46);
        assert_eq!(map_virtual_key(de, 0x2C, MAPVK_VK_TO_VSC_EX), 0x54);
    }

    #[test]
    fn map_virtual_key_to_char_is_the_unshifted_character_and_marks_dead_keys() {
        let (de, fr) = (GERMAN.hkl(), FRENCH.hkl());
        assert_eq!(map_virtual_key(de, 0x41, MAPVK_VK_TO_CHAR), 'A' as u32, "letters: the capital");
        assert_eq!(map_virtual_key(de, 0xBA, MAPVK_VK_TO_CHAR), 'ü' as u32, "VK_OEM_1 is ü, unshifted");
        assert_eq!(map_virtual_key(de, 0xDB, MAPVK_VK_TO_CHAR), 'ß' as u32);
        assert_eq!(map_virtual_key(de, 0xDD, MAPVK_VK_TO_CHAR), 0x8000_0000 | '´' as u32, "a dead key: the top bit");
        assert_eq!(map_virtual_key(de, 0xDC, MAPVK_VK_TO_CHAR), 0x8000_0000 | '^' as u32);
        assert_eq!(map_virtual_key(de, 0x32, MAPVK_VK_TO_CHAR), '2' as u32);
        assert_eq!(map_virtual_key(fr, 0x32, MAPVK_VK_TO_CHAR), 'é' as u32, "French 2 types é alone");
        assert_eq!(map_virtual_key(fr, 0xDD, MAPVK_VK_TO_CHAR), 0x8000_0000 | '^' as u32);
        assert_eq!(map_virtual_key(kbdlayout::HKL_US, 0xBA, MAPVK_VK_TO_CHAR), ';' as u32);
        assert_eq!(map_virtual_key(de, 0x0D, MAPVK_VK_TO_CHAR), 0x0D);
        assert_eq!(map_virtual_key(de, 0x20, MAPVK_VK_TO_CHAR), 0x20);
        assert_eq!(map_virtual_key(de, 0x63, MAPVK_VK_TO_CHAR), '3' as u32);
        assert_eq!(map_virtual_key(de, 0x70, MAPVK_VK_TO_CHAR), 0, "F1 types nothing");
    }

    #[test]
    fn key_names_and_key_messages_scan_codes_follow_the_layout() {
        let de = GERMAN.hkl();
        assert_eq!(key_name_in(de, 0x1A << 16), Some("ü".into()));
        assert_eq!(key_name_in(de, 0x15 << 16), Some("Z".into()));
        assert_eq!(key_name_in(kbdlayout::HKL_US, 0x27 << 16), Some(";".into()));
        // #701: the keys that type nothing in the layout's language, as
        // German names them in German; dead keys by their name.
        assert_eq!(key_name_in(de, 0x0D << 16), Some("Akut-Akzent".into()), "a dead key: its name");
        assert_eq!(key_name_in(de, 0x29 << 16), Some("Zirkumflex-Akzent".into()));
        assert_eq!(key_name_in(de, 0x1D << 16), Some("Strg".into()));
        assert_eq!(key_name_in(de, 0x1D << 16 | 1 << 24), Some("Strg rechts".into()));
        assert_eq!(key_name_in(de, 0x2A << 16), Some("Umschalt".into()));
        assert_eq!(key_name_in(de, 0x39 << 16), Some("Leertaste".into()));
        assert_eq!(key_name_in(de, 0x3B << 16), Some("F1".into()));
        assert_eq!(key_name_in(de, 0x53 << 16 | 1 << 24), Some("Entf".into()));
        assert_eq!(key_name_in(de, 0x53 << 16), Some("Ziffernblock ,".into()));
        assert_eq!(key_name_in(de, 0x1C << 16 | 1 << 24), Some("Ziffernblock Eingabe".into()));
        assert_eq!(key_name_in(FRENCH.hkl(), 0x2A << 16), Some("Maj".into()));
        assert_eq!(key_name_in(FRENCH.hkl(), 0x1A << 16), Some("Accent circonflexe".into()));
        assert_eq!(key_name_in(kbdlayout::HKL_US, 0x1D << 16), Some("Ctrl".into()));
        assert_eq!(key_name_in(kbdlayout::HKL_US, 0x53 << 16 | 1 << 24), Some("Delete".into()));
        assert_eq!(key_name_in(de, 0x5F << 16), None, "a key the layout does not name");
        // WM_KEYDOWN's lParam: the key's scan code in the layout.
        assert_eq!(key_lparam_in(de, 0x5A) >> 16 & 0xFF, 0x15);
        assert_eq!(key_lparam_in(kbdlayout::HKL_US, 0x5A) >> 16 & 0xFF, 0x2C);
        assert_eq!(key_lparam_in(FRENCH.hkl(), 0x41) >> 16 & 0xFF, 0x10);
        assert_eq!(key_lparam_in(de, 0xBA), 0x001A_0001);
        assert_eq!(key_lparam_in(de, 0x25), crate::win32::user::key_lparam(0x25), "an arrow: as before, extended");
    }

    #[test]
    fn a_dead_key_waits_and_composes_with_the_next() {
        let de = GERMAN.hkl();
        let plain = [0u8; 256];
        let mut shift = [0u8; 256];
        shift[0x10] = 0x80;
        let mut pending = 0;
        // ´ then e: é.
        assert_eq!(translate(de, 0xDD, 0x0D, &plain, &mut pending), (vec!['´' as u16], -1));
        assert_eq!(pending, '´' as u16);
        assert_eq!(translate(de, 0x45, 0x12, &plain, &mut pending), (vec!['é' as u16], 1));
        assert_eq!(pending, 0);
        // Shift alone keeps it waiting; then Shift+E: É.
        translate(de, 0xDD, 0x0D, &plain, &mut pending);
        assert_eq!(translate(de, 0x10, 0x2A, &shift, &mut pending), (vec![], 0));
        assert_eq!(translate(de, 0x45, 0x12, &shift, &mut pending), (vec!['É' as u16], 1));
        // ´ then x: both.
        translate(de, 0xDD, 0x0D, &plain, &mut pending);
        assert_eq!(translate(de, 0x58, 0x2D, &plain, &mut pending), (vec!['´' as u16, 'x' as u16], 2));
        // ^ then Space: the accent alone.
        translate(de, 0xDC, 0x29, &plain, &mut pending);
        assert_eq!(translate(de, 0x20, 0x39, &plain, &mut pending), (vec!['^' as u16], 1));
        // ^ twice: both.
        translate(de, 0xDC, 0x29, &plain, &mut pending);
        assert_eq!(translate(de, 0xDC, 0x29, &plain, &mut pending), (vec!['^' as u16, '^' as u16], 2));
        assert_eq!(pending, 0);
        // A release types nothing and changes nothing.
        assert_eq!(translate(de, 0x45, 0x8012, &plain, &mut pending), (vec![], 0));
        // Ctrl+Z: Z's control character, where German has Z.
        let mut ctrl = [0u8; 256];
        ctrl[0x11] = 0x80;
        assert_eq!(translate(de, 0x5A, 0x15, &ctrl, &mut pending), (vec![0x1A], 1));
        // A key the layout types nothing with (French Shift+²) is not US's.
        assert_eq!(translate(FRENCH.hkl(), 0xDE, 0x29, &shift, &mut pending), (vec![], 0));
        // Keys outside the main block: as before.
        assert_eq!(translate(de, 0x0D, 0x1C, &plain, &mut pending), (vec![0x0D], 1));
    }

    #[test]
    fn the_keypads_decimal_key_types_the_layouts_separator() {
        // #701: KBDGR's and KBDPL1's VK_DECIMAL is ',', KBDUS's '.'.
        let plain = [0u8; 256];
        let mut pending = 0;
        assert_eq!(translate(GERMAN.hkl(), 0x6E, 0x53, &plain, &mut pending), (vec![',' as u16], 1));
        assert_eq!(translate(POLISH.hkl(), 0x6E, 0x53, &plain, &mut pending), (vec![',' as u16], 1));
        assert_eq!(translate(kbdlayout::HKL_US, 0x6E, 0x53, &plain, &mut pending), (vec!['.' as u16], 1));
        assert_eq!(map_virtual_key(GERMAN.hkl(), 0x6E, MAPVK_VK_TO_CHAR), ',' as u32);
        assert_eq!(map_virtual_key(kbdlayout::HKL_US, 0x6E, MAPVK_VK_TO_CHAR), '.' as u32);
        assert_eq!(map_virtual_key(GERMAN.hkl(), 0x6E, MAPVK_VK_TO_VSC), 0x53);
    }

    #[test]
    fn every_layouts_keys_round_trip_through_vk_key_scan_and_to_unicode() {
        // #693: for each layout, what VkKeyScanEx says types a character
        // types it through ToUnicodeEx (the shift state's keys held).
        for layout in kbdlayout::LAYOUTS {
            let hkl = layout.hkl();
            for key in layout.table.keys {
                for (at, &c) in key.chars.iter().enumerate() {
                    if c == '\0' || c as u32 > 0xFFFF {
                        continue;
                    }
                    let found = vk_key_scan(c as u32, hkl);
                    assert_ne!(found, 0xFFFF, "{} {c}", layout.name);
                    let mut state = [0u8; 256];
                    if found & 0x100 != 0 {
                        state[0x10] = 0x80;
                    }
                    if found & 0x600 == 0x600 {
                        state[0x11] = 0x80;
                        state[0x12] = 0x80;
                    }
                    let mut pending = 0;
                    let (units, n) = translate(hkl, found & 0xFF, 0, &state, &mut pending);
                    assert_eq!(units.first().copied(), Some(c as u16), "{} {c} (vk {found:#x}, level {at})", layout.name);
                    assert!(n == 1 || n == -1, "{} {c}: {n}", layout.name);
                }
            }
        }
        // A few as Windows answers them.
        assert_eq!(vk_key_scan('ñ' as u32, kbdlayout::SPANISH.hkl()), 0xC0);
        assert_eq!(vk_key_scan('@' as u32, kbdlayout::SPANISH.hkl()), 0x632, "AltGr+2");
        assert_eq!(vk_key_scan('š' as u32, kbdlayout::CZECH.hkl()), 0x33);
        assert_eq!(vk_key_scan('3' as u32, kbdlayout::CZECH.hkl()), 0x133, "Shift+3");
        assert_eq!(vk_key_scan('й' as u32, kbdlayout::RUSSIAN.hkl()), 0x51);
        assert_eq!(vk_key_scan('Я' as u32, kbdlayout::RUSSIAN.hkl()), 0x15A);
        assert_eq!(vk_key_scan('å' as u32, kbdlayout::SWEDISH.hkl()), 0xDD);
        assert_eq!(vk_key_scan('ł' as u32, kbdlayout::POLISH_214.hkl()), 0xBA);
    }

    #[test]
    fn dead_keys_of_the_new_layouts_compose_through_to_unicode() {
        // #693: Czech ˇ then c: č; US-International ' then e: é, ' then
        // s: both.
        let plain = [0u8; 256];
        let mut shift = [0u8; 256];
        shift[0x10] = 0x80;
        let cz = kbdlayout::CZECH.hkl();
        let mut pending = 0;
        assert_eq!(translate(cz, 0xBF, 0x0D, &shift, &mut pending), (vec!['ˇ' as u16], -1));
        assert_eq!(translate(cz, 0x43, 0x2E, &plain, &mut pending), (vec!['č' as u16], 1));
        let intl = kbdlayout::US_INTERNATIONAL.hkl();
        assert_eq!(translate(intl, 0xDE, 0x28, &plain, &mut pending), (vec!['\'' as u16], -1));
        assert_eq!(translate(intl, 0x45, 0x12, &plain, &mut pending), (vec!['é' as u16], 1));
        translate(intl, 0xDE, 0x28, &plain, &mut pending);
        assert_eq!(translate(intl, 0x53, 0x1F, &plain, &mut pending), (vec!['\'' as u16, 's' as u16], 2));
        translate(intl, 0xDE, 0x28, &plain, &mut pending);
        assert_eq!(translate(intl, 0x20, 0x39, &plain, &mut pending), (vec!['\'' as u16], 1));
    }

    #[test]
    fn a_key_typed_ahead_in_another_layout_is_typed_again_in_the_programs() {
        // #702: the desktop translated scan 0x2C in German (Y); the
        // program kept Polish (Programmers): it is Z there.
        let origin = |scan: u8, shift: bool| crate::win32::KeyOrigin { hkl: GERMAN.hkl(), scan, shift, ..Default::default() };
        let retype = |hkl: u32, origin: crate::win32::KeyOrigin, vk: u32, down: bool, ch: Option<u32>| {
            let mut pending = 0;
            let typed = retype(hkl, origin, vk, down, ch, &mut pending).expect("typed");
            assert!(typed.chars.len() <= 1 && typed.dead.is_none() && pending == 0, "{typed:?}");
            (typed.vk, typed.chars.first().copied())
        };
        assert_eq!(retype(POLISH.hkl(), origin(0x2C, false), 0x59, true, Some('y' as u32)), (0x5A, Some('z' as u32)));
        assert_eq!(retype(POLISH.hkl(), origin(0x2C, true), 0x59, true, Some('Y' as u32)), (0x5A, Some('Z' as u32)));
        assert_eq!(retype(POLISH.hkl(), origin(0x2C, false), 0x59, false, None), (0x5A, None), "its release");
        // German ü (VK_OEM_1) is [ in Polish (Programmers).
        assert_eq!(retype(POLISH.hkl(), origin(0x1A, false), 0xBA, true, Some('ü' as u32)), (0xDB, Some('[' as u32)));
        // A German dead key is a character elsewhere.
        assert_eq!(retype(POLISH.hkl(), origin(0x0D, false), 0xDD, true, None), (0xBB, Some('=' as u32)));
        // AltGr: Polish ą typed ahead, German has nothing at AltGr+A.
        let altgr = crate::win32::KeyOrigin { hkl: POLISH.hkl(), scan: 0x1E, altgr: true, ..Default::default() };
        assert_eq!(retype(GERMAN.hkl(), altgr, 0x41, true, Some('ą' as u32)), (0x41, None));
        // Ctrl+Y in German is Ctrl+Z in Polish.
        let ctrl = crate::win32::KeyOrigin { hkl: GERMAN.hkl(), scan: 0x2C, ctrl: true, ..Default::default() };
        assert_eq!(retype(POLISH.hkl(), ctrl, 0x59, true, Some(0x19)), (0x5A, Some(0x1A)));
        // The keypad's decimal key: the program's separator.
        let decimal = crate::win32::KeyOrigin { hkl: kbdlayout::HKL_US, scan: 0x53, ..Default::default() };
        assert_eq!(retype(GERMAN.hkl(), decimal, 0x6E, true, Some('.' as u32)), (0x6E, Some(',' as u32)));
        // Not the key the desktop's layout has there: as it is.
        assert_eq!(retype(POLISH.hkl(), origin(0x1C, false), 0x0D, true, Some(13)), (0x0D, Some(13)), "Enter");
    }

    #[test]
    fn a_dead_key_typed_ahead_leaves_its_accent_for_the_programs_next_key() {
        // #715: a German program, Polish (Programmers) typed ahead and
        // refused: scan 0x0D is '=' in Polish, the dead ´ in German; e then
        // takes it, as TranslateMessage on the program's thread gives
        // WM_DEADCHAR ´ and WM_CHAR é.
        let polish = |scan: u8, shift: bool| crate::win32::KeyOrigin { hkl: POLISH.hkl(), scan, shift, ..Default::default() };
        let mut pending = 0;
        let dead = retype(GERMAN.hkl(), polish(0x0D, false), 0xBB, true, Some('=' as u32), &mut pending);
        assert_eq!(dead, Some(Retyped { vk: 0xDD, chars: vec![], dead: Some('´' as u32) }));
        assert_eq!(pending, '´' as u16, "it waits");
        // Its release and Shift leave it waiting.
        assert_eq!(retype(GERMAN.hkl(), polish(0x0D, false), 0xBB, false, None, &mut pending).map(|r| r.vk), Some(0xDD));
        assert_eq!(pending, '´' as u16);
        let e = retype(GERMAN.hkl(), polish(0x12, false), 0x45, true, Some('e' as u32), &mut pending);
        assert_eq!(e, Some(Retyped { vk: 0x45, chars: vec!['é' as u32], dead: None }));
        assert_eq!(pending, 0);
        // Shift+E: É.
        retype(GERMAN.hkl(), polish(0x0D, false), 0xBB, true, None, &mut pending);
        let big = retype(GERMAN.hkl(), polish(0x12, true), 0x45, true, Some('E' as u32), &mut pending);
        assert_eq!(big.map(|r| r.chars), Some(vec!['É' as u32]));
        // ´ then x: both, as Windows types them.
        retype(GERMAN.hkl(), polish(0x0D, false), 0xBB, true, None, &mut pending);
        let x = retype(GERMAN.hkl(), polish(0x2D, false), 0x58, true, Some('x' as u32), &mut pending);
        assert_eq!(x.map(|r| r.chars), Some(vec!['´' as u32, 'x' as u32]));
        assert_eq!(pending, 0);
        // A key of the program's own layout after the refusal (the desktop
        // types in German again) still takes a waiting accent.
        retype(GERMAN.hkl(), polish(0x0D, false), 0xBB, true, None, &mut pending);
        let german = crate::win32::KeyOrigin { hkl: GERMAN.hkl(), scan: 0x12, ..Default::default() };
        assert_eq!(retype(GERMAN.hkl(), german, 0x45, true, Some('e' as u32), &mut pending).map(|r| r.chars), Some(vec!['é' as u32]));
        // A Polish dead key is the program's character: the accent the
        // desktop held of it (typed before a key that did not go with it,
        // VK_PACKET) is dropped; its own layout's is kept.
        assert_eq!(retype(GERMAN.hkl(), polish(0, false), VK_PACKET, true, Some('~' as u32), &mut pending), None);
        let packet = crate::win32::KeyOrigin { hkl: GERMAN.hkl(), ..Default::default() };
        assert_eq!(retype(GERMAN.hkl(), packet, VK_PACKET, true, Some('^' as u32), &mut pending).map(|r| r.chars), Some(vec!['^' as u32]));
        // From German to Polish: ´ is '=' there.
        let from_german = crate::win32::KeyOrigin { hkl: GERMAN.hkl(), scan: 0x0D, ..Default::default() };
        assert_eq!(retype(POLISH.hkl(), from_german, 0xDD, true, None, &mut pending).map(|r| r.chars), Some(vec!['=' as u32]));
    }

    #[test]
    fn a_refused_switch_leaves_the_program_typing_in_its_own_layout() {
        // #692: the desktop types in the new layout at once; the window
        // that refuses the request has the old one published back.
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().gui.keyboard_layout = GERMAN.hkl();
        ctx.shared.borrow().gui.shown.set_layout(POLISH.hkl());
        request_answered(&ctx);
        assert_eq!(ctx.shared.borrow().gui.shown.layout(), GERMAN.hkl());
        assert_eq!(switched_from(0, GERMAN.hkl()), GERMAN.hkl(), "none of its own: the system's");
        assert_eq!(switched_from(FRENCH.hkl(), GERMAN.hkl()), FRENCH.hkl());
    }

    #[test]
    fn request_flags_say_the_way_and_the_character_set() {
        assert_eq!(request_flags(GERMAN.hkl(), false), INPUTLANGCHANGE_FORWARD | INPUTLANGCHANGE_SYSCHARSET);
        assert_eq!(request_flags(POLISH.hkl(), true), INPUTLANGCHANGE_BACKWARD);
    }
}
