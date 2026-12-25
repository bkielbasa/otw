//! A length or a selection a window of one form (ANSI or Unicode) answers a
//! sender of the other: counted again in the sender's form from the
//! window's text, as Windows' A/W conversion does it (#1567).
//!
//! As measured on Windows Server 2022 and 2025 (xmsg1537.c round 1567,
//! run 51291072874), the same within one process and from another:
//! - WM_GETTEXTLENGTH, LB_GETTEXTLEN and CB_GETLBTEXTLEN: the window is
//!   asked the length in its own form, then the text (WM_GETTEXT with that
//!   and one, LB_GETTEXT and CB_GETLBTEXT of the same item), and the sender
//!   gets the text's count in its form (an A sender's bytes, a W sender's
//!   UTF-16 units: 12 and 5 for "日本語 ż" in UTF-8).
//! - EM_GETSEL and CB_GETEDITSEL: the window gets two DWORDs to fill even
//!   when the sender gave none, then is asked WM_GETTEXTLENGTH, WM_GETTEXT
//!   with that and one, and WM_GETTEXT again with room for the sender's
//!   count and one (an ANSI window: twice that, the bytes of a W sender's
//!   room). The answer, the two words taken as ONE
//!   position, is that many characters of the text counted in the
//!   sender's form (past the text's end: all of it; MAKELONG(2, 5) is the
//!   text's whole count). A W sender's DWORDs are positions counted so; an
//!   A sender's are the window's, cut at the text's end.
//! - EM_SETSEL (xmsg1537.c round 1589, run 51300604713, #1589): a
//!   position of 0 or below (-1: select all, or none) is passed as it is,
//!   and with none above 0 the window is asked nothing; else the window
//!   is asked the text as for EM_GETSEL first and gets each position above
//!   0 counted in its form, cut at the text's end (2, 100 as 2 and the
//!   count).
//! - Real EDIT and COMBOBOX controls answer EM_GETSEL and CB_GETEDITSEL the
//!   same way; EM_LINELENGTH, EM_LINEINDEX, EM_LINEFROMCHAR,
//!   EM_GETLIMITTEXT and CB_SETEDITSEL are not converted.
//!
//! Across two processes `xmsg::deliver` asks it; in one, SendMessageA's
//! and SendDlgItemMessageA's `send_in_form`, told a W sender's message by
//! SendMessageW and SendDlgItemMessageW (`as_wide_sender`), #1588. A
//! window's form is `IsWindowUnicode`'s: a built-in control's, the form
//! of the CreateWindowEx that made it, as on Windows.
//!
//! OTW's ANSI code page is Windows-1252, one byte to a UTF-16 unit (a
//! character it lacks as its best fit or '?', a surrogate pair as "??", as
//! Windows gives them): the counts come out the same, positions past the
//! end are cut at it, and the window is asked what Windows asks it.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

const WM_GETTEXT: u32 = 0x000D;
const WM_GETTEXTLENGTH: u32 = 0x000E;
const EM_GETSEL: u32 = 0x00B0;
const EM_SETSEL: u32 = 0x00B1;
const CB_GETEDITSEL: u32 = 0x0140;
const CB_GETLBTEXT: u32 = 0x0148;
const CB_GETLBTEXTLEN: u32 = 0x0149;
const LB_GETTEXT: u32 = 0x0189;
const LB_GETTEXTLEN: u32 = 0x018A;

/// UTF-16 text as an ANSI program gets it from a Unicode window (WM_GETTEXT,
/// LB_GETTEXT, CB_GETLBTEXT): byte-order marks left out, each unit's best
/// fit in the code page (#707).
pub fn ansi_reply_form(units: &[u16]) -> Vec<u8> {
    let shown: Vec<u16> = units.iter().copied().filter(|&unit| unit != 0xFEFF).collect();
    fit_per_unit(&shown)
}

/// A window's text in its own form.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FormText {
    Wide(Vec<u16>),
    Ansi(Vec<u8>),
}

impl FormText {
    /// Its count in its own form.
    pub fn len(&self) -> u32 {
        match self {
            FormText::Wide(units) => units.len() as u32,
            FormText::Ansi(bytes) => bytes.len() as u32,
        }
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Its first `position` characters (all of it past its end) counted in
    /// the other form, converted as a window's text is for a caller of
    /// the other form.
    pub fn other_count(&self, position: u32) -> u32 {
        let upto = position.min(self.len()) as usize;
        match self {
            FormText::Wide(units) => ansi_reply_form(&units[..upto]).len() as u32,
            FormText::Ansi(bytes) => ansi_to_wide(&bytes[..upto]).len() as u32,
        }
    }

    /// Its count in its own form of its first `position` characters
    /// counted in the other form (all of it past its end): the fewest
    /// whose `other_count` reaches `position` (it grows with them).
    pub fn own_count(&self, position: u32) -> u32 {
        let (mut low, mut high) = (0, self.len());
        while low < high {
            let middle = low + (high - low) / 2;
            if self.other_count(middle) >= position {
                high = middle;
            } else {
                low = middle + 1;
            }
        }
        low
    }
}

/// Whether a sender of the other form gets `message`'s answer counted
/// again, or its positions counted in the window's form
/// (`answer_for_other_form`).
pub fn counted_in_form(message: u32) -> bool {
    matches!(message, WM_GETTEXTLENGTH | LB_GETTEXTLEN | CB_GETLBTEXTLEN | EM_GETSEL | EM_SETSEL | CB_GETEDITSEL)
}

/// Call `call` (SendMessageA, `send`) as SendMessageW or
/// SendDlgItemMessageW passing `message` on: a message counted in the
/// sender's form is marked as a W sender's (`take_wide_sender`); any other
/// is passed as it is.
pub fn as_wide_sender<R>(ctx: &ApiContext, message: u32, call: impl FnOnce() -> R) -> R {
    if !counted_in_form(message) {
        return call();
    }
    let before = std::mem::replace(&mut ctx.shared.borrow_mut().gui.wide_sender, true);
    let result = call();
    ctx.shared.borrow_mut().gui.wide_sender = before;
    result
}

/// Whether the message being sent is a W sender's (`as_wide_sender`):
/// taken, so that the messages its window sends meanwhile are their own
/// senders'.
pub fn take_wide_sender(ctx: &ApiContext) -> bool {
    std::mem::take(&mut ctx.shared.borrow_mut().gui.wide_sender)
}

/// Send a message to a window of this process (`send`: SendMessageA's)
/// as SendMessageA, SendMessageW (`as_wide_sender`) or their
/// SendDlgItemMessage give it: a length or a selection asked by a sender
/// of the window's other form is answered as across two processes
/// (`answer_for_other_form`, as measured on Windows: the same in one
/// process, #1588); any other message, or one of the window's own form,
/// is sent as it is.
pub fn send_in_form(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, message: u32, wparam: u32, lparam: u32, send: fn(&ApiContext, &mut dyn GuestMemory, u32, u32, u32, u32) -> u32) -> u32 {
    if !counted_in_form(message) {
        return send(ctx, memory, hwnd, message, wparam, lparam);
    }
    let wide = take_wide_sender(ctx);
    let own_wide = ctx.shared.borrow().gui.window(hwnd).is_some().then(|| crate::win32::misc::is_window_unicode(ctx, hwnd));
    let Some(own_wide) = own_wide.filter(|&own_wide| own_wide != wide) else {
        return send(ctx, memory, hwnd, message, wparam, lparam);
    };
    let mut call = |ctx: &ApiContext, memory: &mut dyn GuestMemory, wide: bool, message: u32, wparam: u32, lparam: u32| {
        Some(u64::from(if wide {
            // (Whole as the sender's call gives them, #2076.)
            let (wparam, lparam) = crate::win32::x64::relayed_params(ctx, message, wparam, lparam);
            convert_message(ctx, memory, false, hwnd, message, wparam, lparam, |memory, wparam, lparam| send(ctx, memory, hwnd, message, wparam as u32, lparam as u32))
        } else {
            send(ctx, memory, hwnd, message, wparam, lparam)
        }))
    };
    answer_for_other_form(ctx, memory, own_wide, message, wparam, lparam, &mut call).map_or(0, |answer| answer as u32)
}

/// A window procedure called with a message in a form (`wide`), wParam,
/// lParam: its result, whole; None when the window is no more.
pub type FormCall<'a> = dyn FnMut(&ApiContext, &mut dyn GuestMemory, bool, u32, u32, u32) -> Option<u64> + 'a;

/// The answer a window whose form is `own_wide` gives a sender of the
/// other form for `message` (`counted_in_form`), asking it what Windows
/// asks (see the module's notes): `call` calls the window in a form. An
/// EM_GETSEL or CB_GETEDITSEL sender's DWORDs (`wparam`, `lparam`, either
/// 0) get the positions counted in its form.
pub fn answer_for_other_form(ctx: &ApiContext, memory: &mut dyn GuestMemory, own_wide: bool, message: u32, wparam: u32, lparam: u32, call: &mut FormCall) -> Option<u64> {
    let mut temps = Temps::default();
    let answer = answer_with(ctx, memory, &mut temps, own_wide, message, wparam, lparam, call);
    temps.free(ctx);
    answer
}

#[allow(clippy::too_many_arguments)]
fn answer_with(ctx: &ApiContext, memory: &mut dyn GuestMemory, temps: &mut Temps, own_wide: bool, message: u32, wparam: u32, lparam: u32, call: &mut FormCall) -> Option<u64> {
    if message == EM_GETSEL || message == CB_GETEDITSEL {
        let pair = temps.zeroed(ctx, memory, 8);
        let (start_at, end_at) = (if wparam != 0 { wparam } else { pair }, if lparam != 0 { lparam } else { pair + 4 });
        let result = call(ctx, memory, own_wide, message, start_at, end_at)?;
        let read = |memory: &mut dyn GuestMemory, at: u32| memory.read_bytes(at, 4).map_or(0, |b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]));
        let (start, end) = (read(memory, start_at), read(memory, end_at));
        let text = text_twice(ctx, memory, temps, own_wide, call)?;
        let position = |p: u32| if own_wide { p.min(text.len()) } else { text.other_count(p) };
        for (at, value) in [(wparam, start), (lparam, end)] {
            if at != 0 {
                let _ = memory.write_bytes(at, &position(value).to_le_bytes());
            }
        }
        return Some(u64::from(text.other_count(result.min(u64::from(u32::MAX)) as u32)));
    }
    if message == EM_SETSEL {
        return set_selection(ctx, memory, temps, own_wide, wparam, lparam, call);
    }
    let length = call(ctx, memory, own_wide, message, wparam, lparam)?;
    if (length as u32 as i32) < 0 {
        // (LB_ERR, CB_ERR: as they are.)
        return Some(length);
    }
    let get = match message {
        LB_GETTEXTLEN => LB_GETTEXT,
        CB_GETLBTEXTLEN => CB_GETLBTEXT,
        _ => WM_GETTEXT,
    };
    let text = if get == WM_GETTEXT {
        window_text(ctx, memory, temps, own_wide, get, length as u32, call)?
    } else {
        item_text(ctx, memory, temps, own_wide, get, wparam, length as u32, call)?
    };
    Some(u64::from(text.other_count(u32::MAX)))
}

/// The window's text as a selection's conversion asks it: WM_GETTEXTLENGTH,
/// WM_GETTEXT with that and one, and WM_GETTEXT again into room for the
/// sender's count and one (an ANSI window is given the room's bytes, a W
/// sender's units twice).
fn text_twice(ctx: &ApiContext, memory: &mut dyn GuestMemory, temps: &mut Temps, own_wide: bool, call: &mut FormCall) -> Option<FormText> {
    let length = call(ctx, memory, own_wide, WM_GETTEXTLENGTH, 0, 0)?;
    let text = window_text(ctx, memory, temps, own_wide, WM_GETTEXT, length as u32, call)?;
    let theirs = text.other_count(u32::MAX);
    let room = if own_wide { theirs + 1 } else { (theirs + 1) * 2 };
    let again = temps.zeroed(ctx, memory, room * if own_wide { 2 } else { 1 });
    call(ctx, memory, own_wide, WM_GETTEXT, room, again)?;
    Some(text)
}

/// EM_SETSEL from a sender of the other form (#1589): a position of 0 or
/// below (-1: select all, or no selection) is passed as it is (a 64-bit
/// sender's whole); with none above 0 the window is asked nothing. Else
/// its text is asked as for EM_GETSEL and it gets each position above 0
/// counted in its form, cut at the text's end.
fn set_selection(ctx: &ApiContext, memory: &mut dyn GuestMemory, temps: &mut Temps, own_wide: bool, wparam: u32, lparam: u32, call: &mut FormCall) -> Option<u64> {
    let counted = |p: u32| p as i32 > 0;
    let whole = crate::win32::x64::relayed_params(ctx, EM_SETSEL, wparam, lparam);
    if !counted(wparam) && !counted(lparam) {
        // (The sender's whole, carried: the call is OTW's own, #2066.)
        let relayed = [u64::from(EM_SETSEL), whole.0, whole.1];
        return crate::win32::x64::with_whole(ctx, &relayed, || call(ctx, memory, own_wide, EM_SETSEL, wparam, lparam));
    }
    let text = text_twice(ctx, memory, temps, own_wide, call)?;
    let position = |p: u32| if counted(p) { text.own_count(p) } else { p };
    let (start, end) = (position(wparam), position(lparam));
    let kept = |p: u32, given: u32, whole: u64| if p == given { whole } else { u64::from(p) };
    let relayed = [u64::from(EM_SETSEL), kept(start, wparam, whole.0), kept(end, lparam, whole.1)];
    crate::win32::x64::with_whole(ctx, &relayed, || call(ctx, memory, own_wide, EM_SETSEL, start, end))
}

/// The window's text, `length` long in its form, asked with WM_GETTEXT and
/// room for it and its zero.
fn window_text(ctx: &ApiContext, memory: &mut dyn GuestMemory, temps: &mut Temps, own_wide: bool, get: u32, length: u32, call: &mut FormCall) -> Option<FormText> {
    let length = length.min(TEXT_LARGEST);
    let unit = if own_wide { 2 } else { 1 };
    let buffer = temps.zeroed(ctx, memory, (length + 1) * unit);
    let copied = call(ctx, memory, own_wide, get, length + 1, buffer)?;
    Some(read_form_text(memory, buffer, own_wide, (copied as u32).min(length)))
}

/// A list or combo box item's text (LB_GETTEXT, CB_GETLBTEXT of `index`),
/// `length` long in the box's form.
#[allow(clippy::too_many_arguments)]
fn item_text(ctx: &ApiContext, memory: &mut dyn GuestMemory, temps: &mut Temps, own_wide: bool, get: u32, index: u32, length: u32, call: &mut FormCall) -> Option<FormText> {
    let length = length.min(TEXT_LARGEST);
    let unit = if own_wide { 2 } else { 1 };
    let buffer = temps.zeroed(ctx, memory, (length + 1) * unit);
    let copied = call(ctx, memory, own_wide, get, index, buffer)?;
    let copied = if (copied as u32 as i32) < 0 { 0 } else { (copied as u32).min(length) };
    Some(read_form_text(memory, buffer, own_wide, copied))
}

/// `count` units of a text in a form at `at`, to its zero.
fn read_form_text(memory: &mut dyn GuestMemory, at: u32, wide: bool, count: u32) -> FormText {
    if wide {
        FormText::Wide(read_wide_n(memory, at, count as usize).into_iter().take_while(|&u| u != 0).collect())
    } else {
        FormText::Ansi(memory.read_bytes(at, count as usize).unwrap_or_default().into_iter().take_while(|&b| b != 0).collect())
    }
}
