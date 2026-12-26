//! Messages to and from Unicode window procedures: their string parameters converted around the call.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

/// Whether a window procedure expects UTF-16 messages.
pub fn is_unicode_proc(ctx: &ApiContext, proc_va: u32) -> bool {
    ctx.shared.borrow().gui.unicode_procs.contains(&proc_va)
}

pub fn mark_unicode(ctx: &ApiContext, proc_va: u32) {
    if proc_va != 0 && !ctx.procs.contains_key(&proc_va) {
        ctx.shared.borrow_mut().gui.unicode_procs.insert(proc_va);
    }
}

// ── Messages ────────────────────────────────────────────────────────────

pub(super) const WM_CREATE: u32 = 0x0001;
pub(super) const WM_SETTEXT: u32 = 0x000C;
pub(super) const WM_GETTEXT: u32 = 0x000D;
const WM_SETTINGCHANGE: u32 = 0x001A;
/// WM_DEVMODECHANGE: lParam the device's name (#1522).
const WM_DEVMODECHANGE: u32 = 0x001B;
pub(super) const WM_NCCREATE: u32 = 0x0081;
pub(super) const EM_GETLINE: u32 = 0x00C4;
pub(super) const EM_REPLACESEL: u32 = 0x00C2;
const CB_GETLBTEXT: u32 = 0x0148;
const LB_GETTEXT: u32 = 0x0189;
/// CB_DIR, LB_DIR and LB_ADDFILE: lParam a path, in every list (#1566).
const CB_DIR: u32 = 0x0145;
const LB_DIR: u32 = 0x018D;
const LB_ADDFILE: u32 = 0x0196;

/// List and combo box messages whose lParam is a string — unless the box is
/// owner-drawn without `HASSTRINGS`, when it is item data.
fn list_string_message(msg: u32) -> bool {
    matches!(msg, 0x143 | 0x14A | 0x14C | 0x14D | 0x158 | 0x180 | 0x181 | 0x18C | 0x18F | 0x1A2)
}

fn holds_strings(ctx: &ApiContext, hwnd: u32, msg: u32) -> bool {
    let style = ctx.shared.borrow().gui.window(hwnd).map(|w| w.style).unwrap_or(0);
    if msg < 0x180 {
        // CBS_OWNERDRAWFIXED/VARIABLE and CBS_HASSTRINGS
        style & 0x30 == 0 || style & 0x200 != 0
    } else {
        // LBS_OWNERDRAWFIXED/VARIABLE and LBS_HASSTRINGS
        style & 0x30 == 0 || style & 0x40 != 0
    }
}

/// A message the window answers with text in the caller's buffer:
/// WM_GETTEXT, EM_GETLINE, and LB_GETTEXT / CB_GETLBTEXT of a list that
/// holds strings; one without copies its item's data, 4 or 8 bytes, as
/// they are to a W caller too (data2082, run 51792404655).
fn answers_text(ctx: &ApiContext, hwnd: u32, msg: u32) -> bool {
    match msg {
        WM_GETTEXT | EM_GETLINE => true,
        LB_GETTEXT | CB_GETLBTEXT => holds_strings(ctx, hwnd, msg),
        _ => false,
    }
}

/// Call `call` with a message's text converted: to UTF-16 when `to_wide`
/// (an ANSI message reaching a Unicode procedure), to ANSI otherwise.
/// `wparam` and `lparam` whole, as the program gave them: a 64-bit
/// program's text, buffer or structure may be above 4 GiB, read and
/// written there (#2076). `call` gets them whole when they are handed on
/// as they are, else the copies (in OTW's scratch memory, below 4 GiB).
#[allow(clippy::too_many_arguments)]
pub fn convert_message(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    to_wide: bool,
    hwnd: u32,
    msg: u32,
    wparam: u64,
    lparam: u64,
    call: impl FnOnce(&mut dyn GuestMemory, u64, u64) -> u32,
) -> u32 {
    let mut temps = Temps::default();
    // (At a whole address: a 64-bit program's names in a CREATESTRUCT or
    // MDICREATESTRUCT may be above 4 GiB, #2063.)
    let read = |memory: &mut dyn GuestMemory, va: u64| -> Vec<u16> {
        if to_wide {
            ansi_to_wide(&crate::win32::read_cstr_at(memory, va))
        } else {
            read_wstr_at(memory, va)
        }
    };
    let result = if to_wide && is_char_message(msg) {
        // A character an ANSI caller gave in the code page reaches a
        // Unicode procedure as UTF-16 (#676), in the input code page
        // (#696); OTW's own are UTF-16 already.
        call(memory, u64::from(char_unit_in(wparam as u32, input_code_page(ctx))), lparam)
    } else if to_wide && msg == WM_MENUCHAR {
        call(memory, u64::from(menuchar_wparam(wparam as u32, true)), lparam)
    } else if lparam >= 0x10000
        && (matches!(msg, WM_SETTEXT | WM_SETTINGCHANGE | WM_DEVMODECHANGE | EM_REPLACESEL | CB_DIR | LB_DIR | LB_ADDFILE)
            || (list_string_message(msg) && holds_strings(ctx, hwnd, msg)))
    {
        let mut offered = None;
        let converted = if to_wide {
            // (The text's UTF-16 form, if a W caller further out gave it.)
            let ansi = crate::win32::read_cstr_at(memory, lparam);
            let units = wide_arg(ctx, &ansi).unwrap_or_else(|| ansi_to_wide(&ansi));
            temps.wide(ctx, memory, &units)
        } else {
            let units = read_wstr_at(memory, lparam);
            let ansi = wide_to_ansi(&units);
            offered = offer_wide_arg(ctx, &ansi, &units);
            temps.bytes(ctx, memory, &ansi)
        };
        let result = call(memory, wparam, u64::from(converted));
        restore_wide_arg(ctx, offered);
        result
    } else if lparam != 0 && answers_text(ctx, hwnd, msg) {
        let capacity = match msg {
            // (As many characters as a text may have here, #348.)
            WM_GETTEXT => (wparam.min(u64::from(TEXT_LARGEST))) as u32,
            EM_GETLINE => memory.read_bytes_at(lparam, 2).map(|b| u16::from_le_bytes([b[0], b[1]]) as u32).unwrap_or(0),
            _ => 1024,
        };
        let unit = if to_wide { 2 } else { 1 };
        let temp = temps.zeroed(ctx, memory, (capacity.max(1) + 1) * unit);
        if msg == EM_GETLINE {
            let _ = memory.write_bytes(temp, &(capacity as u16).to_le_bytes());
        }
        // (WM_GETTEXT: the count the copy has room for.)
        ctx.shared.borrow_mut().gui.wide_reply = None;
        let copied = call(memory, if msg == WM_GETTEXT { u64::from(capacity) } else { wparam }, u64::from(temp));
        if to_wide {
            let units = read_wide_n(memory, temp, copied.min(capacity.max(1)) as usize);
            // (Best fit for what the code page lacks, #707.)
            let bytes = ansi_reply_form(&units);
            let mut out = bytes.clone();
            if msg != EM_GETLINE {
                out.push(0);
            }
            let _ = memory.write_bytes_at(lparam, &out);
            // (A W caller further out gets the UTF-16 text whole.)
            wide_reply(ctx, &bytes, &units);
        } else {
            let bytes = memory.read_bytes(temp, copied.min(capacity.max(1)) as usize).unwrap_or_default();
            // (The UTF-16 text the window gave, #668, #677.)
            let units = reply_units(ctx, &bytes);
            write_wide_at(memory, lparam, &units, msg != EM_GETLINE);
        }
        copied
    } else if lparam != 0 && msg == crate::win32::user::mdi::WM_MDICREATE {
        // MDICREATESTRUCT: szClass and szTitle, fields 0 and 1 (#1057); a
        // Unicode caller's child is a Unicode window.
        let layout = crate::win32::user::mdi::MDICREATESTRUCT;
        let size = layout.size(memory.ptr_size() == 8) as usize;
        let block = memory.read_bytes_at(lparam, size).unwrap_or_else(|| vec![0; size]);
        let copy = temps.bytes(ctx, memory, &block);
        let view = crate::win32::x64::View::new(memory, &layout, copy);
        for index in [0, 1] {
            let va = view.get(memory, index);
            if va >= 0x10000 {
                let text = read(memory, va);
                let converted = if to_wide { temps.wide(ctx, memory, &text) } else { temps.bytes(ctx, memory, &wide_to_ansi(&text)) };
                // (The copy in OTW's scratch memory, below 4 GiB.)
                view.set_wide(memory, index, u64::from(converted));
            }
        }
        if !to_wide {
            ctx.shared.borrow_mut().gui.creating_wide = true;
        }
        let result = call(memory, wparam, u64::from(copy));
        ctx.shared.borrow_mut().gui.creating_wide = false;
        result
    } else if lparam != 0 && matches!(msg, WM_CREATE | WM_NCCREATE) {
        // CREATESTRUCT (in the process's layout): lpszName and lpszClass,
        // fields 9 and 10.
        let layout = crate::win32::x64::CREATESTRUCT;
        let size = layout.size(memory.ptr_size() == 8) as usize;
        let block = memory.read_bytes_at(lparam, size).unwrap_or_else(|| vec![0; size]);
        let copy = temps.bytes(ctx, memory, &block);
        let view = crate::win32::x64::View::new(memory, &layout, copy);
        for index in [9, 10] {
            // (Whole: a 64-bit program's names may be above 4 GiB, #2063.)
            let va = view.get(memory, index);
            if va >= 0x10000 {
                // (A template's title that is a resource ordinal: 0xFFFF
                // and the ordinal, not text, #2261.)
                let ordinal = if to_wide && index == 9 { crate::win32::user::create_names::template_name(memory, va).flatten() } else { None };
                // (The title CreateWindowExW gave, whole, #677.)
                let text = if let Some(ordinal) = ordinal {
                    vec![0xFFFF, ordinal]
                } else if to_wide && index == 9 {
                    text_units(ctx, &crate::win32::read_cstr_at(memory, va))
                } else {
                    read(memory, va)
                };
                let converted = if to_wide { temps.wide(ctx, memory, &text) } else { temps.bytes(ctx, memory, &wide_to_ansi(&text)) };
                // (The copy in OTW's scratch memory, below 4 GiB.)
                view.set_wide(memory, index, u64::from(converted));
            }
        }
        call(memory, wparam, u64::from(copy))
    } else {
        call(memory, wparam, lparam)
    };
    temps.free(ctx);
    result
}

/// Call a guest window or dialog procedure, giving a Unicode procedure its
/// messages' text as UTF-16. A 64-bit program's wParam and lParam are
/// taken whole (`x64::message_params`: the call in progress relays them,
/// or the message is in flight), so that its text is converted where it
/// is, above 4 GiB too (#2076).
pub fn call_proc(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    proc_va: u32,
    hwnd: u32,
    msg: u32,
    wparam: u32,
    lparam: u32,
) -> Option<u32> {
    let (wparam, lparam) = crate::win32::x64::message_params(ctx, hwnd, msg, wparam, lparam);
    if !is_unicode_proc(ctx, proc_va) {
        // (A character in the input code page, #676, #696; WM_MENUCHAR's
        // in its low word, #771.)
        let wparam = if is_char_message(msg) {
            u64::from(ansi_char_in(wparam as u32, input_code_page(ctx)))
        } else if msg == WM_MENUCHAR {
            u64::from(menuchar_wparam(wparam as u32, false))
        } else {
            wparam
        };
        return program_text(ctx, memory, hwnd, msg, lparam, |memory, lparam| call_proc_as_is(ctx, memory, proc_va, hwnd, msg, wparam, lparam));
    }
    let mut result = None;
    convert_message(ctx, memory, true, hwnd, msg, wparam, lparam, |memory, wparam, lparam| {
        result = call_proc_as_is(ctx, memory, proc_va, hwnd, msg, wparam, lparam);
        result.unwrap_or(0)
    });
    result
}

/// The ANSI form a W caller's text (`wide_arg`, held as `ansi`) has in an
/// ANSI program's code: a character the code page lacks as its best fit
/// (ż as 'z'), as Windows' RtlUnicodeToMultiByteN gives it to an ANSI hook
/// or window procedure, not OTW's own '?' (#788). None: `ansi` is no W
/// caller's text, or reads the same.
fn program_form(ctx: &ApiContext, ansi: &[u8]) -> Option<(Vec<u8>, Vec<u16>)> {
    let units = wide_arg(ctx, ansi)?;
    let shown: Vec<u16> = units.iter().copied().filter(|&unit| unit != 0xFEFF).collect();
    let bytes = fit_per_unit(&shown);
    (bytes != ansi).then_some((bytes, units))
}

/// Text OTW is handing an ANSI program's code at `va`, in its program form
/// (`program_form`): a copy, and the `wide_arg` offered for it while the
/// call lasts (what to put back), so the text handed on unchanged (to
/// DefWindowProcA, CallWindowProcA) still says all the W caller's did.
/// (`va` whole: a 64-bit program's CREATESTRUCT names may be above
/// 4 GiB, #2063; the copy is in OTW's scratch memory, below.)
fn program_copy(ctx: &ApiContext, memory: &mut dyn GuestMemory, temps: &mut Temps, va: u64) -> Option<(u32, Option<(Vec<u8>, Vec<u16>)>)> {
    if va < 0x10000 || ctx.shared.borrow().gui.wide_arg.is_none() {
        return None;
    }
    let (bytes, units) = program_form(ctx, &crate::win32::read_cstr_at(memory, va))?;
    let copy = temps.bytes(ctx, memory, &bytes);
    let previous = ctx.shared.borrow_mut().gui.wide_arg.replace((bytes, units));
    Some((copy, previous))
}

/// Call an ANSI program's code that a CREATESTRUCT at `cs` is handed to
/// (WM_NCCREATE, WM_CREATE, a WH_CBT hook's HCBT_CREATEWND) with its
/// window name in its program form (`program_form`), #788. The structure
/// is the window's own: what the call changes in it stays.
pub fn with_program_names<R>(ctx: &ApiContext, memory: &mut dyn GuestMemory, cs: u64, call: impl FnOnce(&mut dyn GuestMemory) -> R) -> R {
    if cs < 0x10000 || ctx.shared.borrow().gui.wide_arg.is_none() {
        return call(memory);
    }
    let mut temps = Temps::default();
    let layout = crate::win32::x64::CREATESTRUCT;
    let view = crate::win32::x64::View::new_at(memory, &layout, cs);
    let mut swapped = Vec::new();
    let mut previous = None;
    for index in [9, 10] {
        // (The names whole, #2063; the copy below 4 GiB, zero-extended.)
        let va = view.get(memory, index);
        if previous.is_none() {
            if let Some((copy, before)) = program_copy(ctx, memory, &mut temps, va) {
                view.set_wide(memory, index, u64::from(copy));
                swapped.push((index, va, copy));
                previous = Some(before);
            }
        }
    }
    let result = call(memory);
    for (index, va, copy) in swapped {
        // (Unless the call pointed it elsewhere.)
        if view.get(memory, index) == u64::from(copy) {
            view.set_wide(memory, index, va);
        }
    }
    if let Some(previous) = previous {
        ctx.shared.borrow_mut().gui.wide_arg = previous;
    }
    temps.free(ctx);
    result
}

/// Call a Unicode WH_CBT hook's HCBT_CREATEWND (`call`, with the lParam
/// to pass) with a CBT_CREATEWNDW (#793): a copy of the CBT_CREATEWND at
/// `cbt` whose CREATESTRUCT has the window's names in UTF-16
/// (CreateWindowExW's whole, an ANSI caller's through the code page), as
/// Windows gives a hook set with SetWindowsHookExW (Wine's
/// call_hook_AtoW). What the hook changes in the copy (place, size,
/// style, hwndInsertAfter) goes back to the window's own. `cbt` whole: a
/// 64-bit program may hand CallNextHookEx one of its own above 4 GiB
/// (#2062), and its CREATESTRUCT and names may be there too (#2076). The
/// copies are in OTW's scratch memory below 4 GiB, their pointers
/// zero-extended.
pub fn with_wide_create<R>(ctx: &ApiContext, memory: &mut dyn GuestMemory, cbt: u64, call: impl FnOnce(&mut dyn GuestMemory, u64) -> R) -> R {
    let layout = crate::win32::x64::CBT_CREATEWND;
    let cs = crate::win32::x64::View::new_at(memory, &layout, cbt).get(memory, 0);
    let mut temps = Temps::default();
    let size = layout.size(memory.ptr_size() == 8);
    let copy = if cs < 0x10000 { 0 } else { temps.zeroed(ctx, memory, size) };
    if copy == 0 {
        temps.free(ctx);
        return call(memory, cbt);
    }
    let mut result = None;
    convert_message(ctx, memory, true, 0, WM_CREATE, 0, cs, |memory, _, wide_cs| {
        let original = crate::win32::x64::View::new_at(memory, &layout, cbt);
        let view = crate::win32::x64::View::new(memory, &layout, copy);
        view.set_wide(memory, 0, wide_cs);
        let after = original.get(memory, 1);
        view.set_wide(memory, 1, after);
        result = Some(call(memory, u64::from(copy)));
        create_fields_back(memory, u64::from(copy), cbt);
        0
    });
    temps.free(ctx);
    result.expect("convert_message calls on")
}

/// Copy what a hook may change in a CBT_CREATEWND (hwndInsertAfter) and
/// its CREATESTRUCT (all but the names) from the one at `from` to the one
/// at `to`: a Unicode hook's copy and the window's own (#793).
pub fn create_fields_back(memory: &mut dyn GuestMemory, from: u64, to: u64) {
    if from == to || from < 0x10000 || to < 0x10000 {
        return;
    }
    let cbt = crate::win32::x64::CBT_CREATEWND;
    let (source, target) = (crate::win32::x64::View::new_at(memory, &cbt, from), crate::win32::x64::View::new_at(memory, &cbt, to));
    let after = source.get(memory, 1);
    target.set_wide(memory, 1, after);
    let (from_cs, to_cs) = (source.get(memory, 0), target.get(memory, 0));
    if from_cs == to_cs || from_cs < 0x10000 || to_cs < 0x10000 {
        return;
    }
    let layout = crate::win32::x64::CREATESTRUCT;
    let (source, target) = (crate::win32::x64::View::new_at(memory, &layout, from_cs), crate::win32::x64::View::new_at(memory, &layout, to_cs));
    for index in (0..12).filter(|index| !matches!(index, 9 | 10)) {
        let value = source.get(memory, index);
        target.set_wide(memory, index, value);
    }
}

/// Hand on text an ANSI hook was given in its program form (#788) as
/// all there is of it: while `call` lasts no W caller's text is offered
/// (`wide_arg`), so a Unicode hook further on gets the ANSI text through
/// the code page, as Windows converts along a hook chain (#825).
pub fn with_text_alone<R>(ctx: &ApiContext, call: impl FnOnce() -> R) -> R {
    let previous = ctx.shared.borrow_mut().gui.wide_arg.take();
    let result = call();
    ctx.shared.borrow_mut().gui.wide_arg = previous;
    result
}

/// Call a WH_CALLWNDPROC or WH_CALLWNDPROCRET hook (`call`, with the
/// wParam and lParam to put in its CWPSTRUCT or CWPRETSTRUCT) with a
/// message's text in the hook's own form (#793), as a window procedure of
/// its kind gets it: UTF-16 for one set with SetWindowsHookExW, the ANSI
/// form for an ANSI one (a W caller's text as its best fit, #788). `done`:
/// after the window procedure, when the text it answered (WM_GETTEXT,
/// LB_GETTEXT, CB_GETLBTEXT) is in the buffer: a Unicode hook gets it in
/// UTF-16, in a copy. Nothing a hook is handed is copied back. `wparam`
/// and `lparam` whole: a 64-bit program's text may be above 4 GiB (#2076).
#[allow(clippy::too_many_arguments)]
pub fn hook_message(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    unicode: bool,
    done: bool,
    hwnd: u32,
    msg: u32,
    wparam: u64,
    lparam: u64,
    call: impl FnOnce(&mut dyn GuestMemory, u64, u64) -> u32,
) -> u32 {
    let answers = answers_text(ctx, hwnd, msg);
    if !unicode {
        let wparam = if is_char_message(msg) {
            u64::from(ansi_char_in(wparam as u32, input_code_page(ctx)))
        } else if msg == WM_MENUCHAR {
            u64::from(menuchar_wparam(wparam as u32, false))
        } else {
            wparam
        };
        if answers {
            return call(memory, wparam, lparam);
        }
        return program_text(ctx, memory, hwnd, msg, lparam, |memory, lparam| Some(call(memory, wparam, lparam))).unwrap_or(0);
    }
    if !answers {
        return convert_message(ctx, memory, true, hwnd, msg, wparam, lparam, call);
    }
    if !done || lparam < 0x10000 || msg == EM_GETLINE {
        return call(memory, wparam, lparam);
    }
    let ansi = crate::win32::read_cstr_at(memory, lparam);
    // (The UTF-16 text the window gave, if a W window answered.)
    let units = {
        let shared = ctx.shared.borrow();
        shared.gui.wide_reply.as_ref().filter(|(a, _)| *a == ansi).map(|(_, units)| units.clone())
    };
    let units = units.unwrap_or_else(|| cp_to_wide(ACP, &ansi));
    let mut temps = Temps::default();
    let copy = temps.wide(ctx, memory, &units);
    let result = call(memory, wparam, u64::from(copy));
    temps.free(ctx);
    result
}

/// Call an ANSI program's window procedure (`call`, with the lParam to
/// pass) with a message's text as Windows gives an ANSI procedure a W
/// caller's (#788): best fit for what the code page lacks (WM_SETTEXT,
/// the list and combo box strings, CREATESTRUCT's names); the text it
/// answers (WM_GETTEXT, ...) is the program's, in the code page. `lparam`
/// whole: a 64-bit program's may be above 4 GiB (#2076).
fn program_text(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    hwnd: u32,
    msg: u32,
    lparam: u64,
    call: impl FnOnce(&mut dyn GuestMemory, u64) -> Option<u32>,
) -> Option<u32> {
    if lparam >= 0x10000
        && (matches!(msg, WM_SETTEXT | WM_SETTINGCHANGE | WM_DEVMODECHANGE | EM_REPLACESEL | CB_DIR | LB_DIR | LB_ADDFILE) || (list_string_message(msg) && holds_strings(ctx, hwnd, msg)))
    {
        let mut temps = Temps::default();
        let Some((copy, previous)) = program_copy(ctx, memory, &mut temps, lparam) else {
            return call(memory, lparam);
        };
        let result = call(memory, u64::from(copy));
        ctx.shared.borrow_mut().gui.wide_arg = previous;
        temps.free(ctx);
        result
    } else if lparam != 0 && matches!(msg, WM_CREATE | WM_NCCREATE) {
        with_program_names(ctx, memory, lparam, |memory| call(memory, lparam))
    } else if lparam != 0 && matches!(msg, WM_GETTEXT | EM_GETLINE | LB_GETTEXT | CB_GETLBTEXT) {
        ctx.shared.borrow_mut().gui.wide_reply = None;
        let result = call(memory, lparam);
        if let Some(copied) = result.filter(|&copied| copied as i32 > 0) {
            program_reply(ctx, &memory.read_bytes_at(lparam, copied.min(TEXT_LARGEST) as usize).unwrap_or_default());
        }
        result
    } else {
        call(memory, lparam)
    }
}

/// An ANSI program's procedure answered with `ansi`: unless it is the text
/// a window gave it (`wide_reply`, handed on), a W caller it goes back to
/// gets it through the code page (`cp_to_wide`), not as OTW's own text
/// with its symbols (#788).
fn program_reply(ctx: &ApiContext, ansi: &[u8]) {
    let mut shared = ctx.shared.borrow_mut();
    if shared.gui.wide_reply.as_ref().is_some_and(|(a, _)| a == ansi) {
        return;
    }
    let units = cp_to_wide(ACP, ansi);
    shared.gui.wide_reply = (units != ansi_to_wide(ansi)).then(|| (ansi.to_vec(), units));
}

/// Call a guest window procedure with the message as it is: `wparam` and
/// `lparam` whole (a 32-bit process's fit).
pub(super) fn call_proc_as_is(ctx: &ApiContext, memory: &mut dyn GuestMemory, proc_va: u32, hwnd: u32, msg: u32, wparam: u64, lparam: u64) -> Option<u32> {
    if ctx.shared.borrow().x64 {
        crate::win32::x64::call_proc(ctx, memory, proc_va, hwnd, msg, wparam, lparam)
    } else {
        memory.call_guest(proc_va, &[hwnd, msg, wparam as u32, lparam as u32])
    }
}

/// Whether CallWindowProcW hands `proc_va` the message as it is, its text
/// in UTF-16. Windows calls a procedure's address so: only the handles
/// GetWindowLongW gives for an ANSI procedure get their text converted
/// (#461: WPF passes its HwndWrapper windows' messages on to its own
/// managed DefWndProc stub, which passes them to DefWindowProcW's address
/// from GetProcAddress, both with CallWindowProcW). OTW gives no such
/// handles, so it converts for the procedures it knows as ANSI ones: its
/// own (built-in) procedures and the guest procedures of windows and
/// classes not marked Unicode.
pub(super) fn passes_wide(ctx: &ApiContext, proc_va: u32) -> bool {
    if ctx.procs.contains_key(&proc_va) {
        return false;
    }
    if is_unicode_proc(ctx, proc_va) {
        return true;
    }
    let shared = ctx.shared.borrow();
    let gui = &shared.gui;
    !(gui.windows.iter().any(|w| w.wndproc == proc_va) || gui.classes.iter().any(|c| c.wndproc == proc_va))
}
