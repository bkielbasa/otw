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
use crate::win32::{read_cstr, unicode, ApiContext, ApiOutcome, GuestMemory};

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
    match name {
        // (thread): every thread of a program has its layout.
        "GetKeyboardLayout" => ok(layout(ctx)),
        // (count, HKL array): the count when 0 or no array.
        "GetKeyboardLayoutList" => {
            let list = kbdlayout::loaded();
            if args[0] == 0 || args[1] == 0 {
                return ok(list.len() as u32);
            }
            let n = list.len().min(args[0] as usize);
            for (i, hkl) in list.iter().take(n).enumerate() {
                if memory.ptr_size() == 8 {
                    let _ = memory.write_bytes(args[1] + i as u32 * 8, &u64::from(*hkl).to_le_bytes());
                } else {
                    let _ = memory.write_u32(args[1] + i as u32 * 4, *hkl);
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
            let text = if name.ends_with('W') { String::from_utf16_lossy(&unicode::read_wstr(memory, args[0])) } else { String::from_utf8_lossy(&read_cstr(memory, args[0])).into_owned() };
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
                unicode::write_wide(memory, args[0], &text.encode_utf16().collect::<Vec<_>>(), true);
            } else {
                let _ = memory.write_bytes(args[0], &[text.as_bytes(), b"\0"].concat());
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
    fn request_flags_say_the_way_and_the_character_set() {
        assert_eq!(request_flags(GERMAN.hkl(), false), INPUTLANGCHANGE_FORWARD | INPUTLANGCHANGE_SYSCHARSET);
        assert_eq!(request_flags(POLISH.hkl(), true), INPUTLANGCHANGE_BACKWARD);
    }
}
