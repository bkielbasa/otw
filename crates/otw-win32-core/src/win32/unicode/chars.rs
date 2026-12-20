//! Characters in messages (WM_CHAR and its kin) between UTF-16 and the code pages.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

/// The UTF-16 unit a WM_CHAR's wParam is inside OTW: a UTF-16 unit (the
/// keyboard's, a Unicode window's), but 0x80 to 0x9F, which are no
/// characters in Unicode, as the code page's bytes (an ANSI program's
/// euro sign, its curly quotes), #668, #676.
pub fn char_unit(wparam: u32) -> u16 {
    char_unit_in(wparam, ACP)
}

/// `char_unit` with the bytes in `code_page` (the input code page).
pub fn char_unit_in(wparam: u32, code_page: u32) -> u16 {
    let unit = wparam as u16;
    if (0x80..=0x9F).contains(&unit) {
        cp_unit(code_page, unit as u8)
    } else {
        unit
    }
}

/// The UTF-16 unit of a character message an ANSI built-in control gets
/// (an EDIT made by CreateWindowExA): a byte in the input code page
/// `code_page` (what GetMessageA gave the program's loop: Polish's 0xB9
/// is ą), a unit above 0xFF as it is (a W function's), as Wine's EDIT
/// converts it (#696).
pub fn ansi_window_char(wparam: u32, code_page: u32) -> u16 {
    match wparam {
        0x80..=0xFF => cp_unit(code_page, wparam as u8),
        _ => wparam as u16,
    }
}

/// The character in a WM_CHAR to built-in window `hwnd`: `ansi_window_char`
/// for an ANSI one, `char_unit_in` for a Unicode one, in the program's
/// input code page.
pub fn window_char(ctx: &ApiContext, hwnd: u32, wparam: u32) -> u16 {
    let code_page = input_code_page(ctx);
    let wide = ctx.shared.borrow().gui.window(hwnd).is_none_or(|w| w.wide_created);
    if wide {
        char_unit_in(wparam, code_page)
    } else {
        ansi_window_char(wparam, code_page)
    }
}

/// A message's wParam as a message loop's GetMessage or PeekMessage
/// gives it: a character message's in the input code page `code_page` to
/// the A function (U+2019 as 0x92, Polish's ą as 0xB9 in Windows-1250, a
/// character it lacks as its best fit or '?', #707) and as UTF-16 to the W one (an ANSI
/// program's posted 0x92 as U+2019), as Windows converts it when the
/// message is fetched (#691, #696). Other messages keep theirs.
pub fn fetched_wparam(msg: u32, wparam: u32, wide: bool, code_page: u32) -> u32 {
    if !is_char_message(msg) || wparam > 0xFFFF {
        wparam
    } else if wide {
        u32::from(char_unit_in(wparam, code_page))
    } else {
        ansi_char_in(wparam, code_page)
    }
}

/// WM_MENUCHAR: a character typed in a menu that matched no item's
/// mnemonic, in the low word of its wParam.
pub const WM_MENUCHAR: u32 = 0x0120;

/// WM_MENUCHAR's wParam as a window procedure gets it: the character (low
/// word) as UTF-16 to a Unicode one (`wide`), in the code page to an ANSI
/// one, the menu's flags (high word) as they are (#771).
pub fn menuchar_wparam(wparam: u32, wide: bool) -> u32 {
    let unit = wparam & 0xFFFF;
    let converted = if wide { u32::from(char_unit(unit)) } else { ansi_char(unit) };
    (wparam & 0xFFFF_0000) | converted
}

/// WM_CHAR, WM_DEADCHAR, WM_SYSCHAR and WM_SYSDEADCHAR: the messages
/// whose wParam is a character.
pub fn is_char_message(msg: u32) -> bool {
    matches!(msg, 0x0102 | 0x0103 | 0x0106 | 0x0107)
}

/// A character message's wParam as an ANSI window procedure gets it: the
/// character in Windows-1252, its best fit or '?' if it lacks it (each
/// half of a surrogate pair: '?'), as Windows converts it (#676, #707).
pub fn ansi_char(wparam: u32) -> u32 {
    ansi_char_in(wparam, ACP)
}

/// `ansi_char` in `code_page`, the input code page: what Windows'
/// WideCharToMultiByte(input code page) of the character gives (Wine's
/// `map_wparam_WtoA`, #696), best fit included: ż typed under a US layout
/// reaches an ANSI program as 'z' (#707). A byte stays a byte (a character a program
/// posted with its own; the keyboard's below 0x100 are Latin-1's, which
/// the layouts type only where their code page has them too: Polish's
/// ó is 0xF3 in both).
pub fn ansi_char_in(wparam: u32, code_page: u32) -> u32 {
    if wparam > 0xFFFF || wparam < 0x80 {
        return wparam;
    }
    if wparam <= 0xFF {
        // (A byte of the code page; 0x80-0x9F as one, the others too.)
        return wparam;
    }
    u32::from(cp_fit_byte(code_page, wparam as u16).unwrap_or(b'?'))
}
