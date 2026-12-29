//! Window subclassing (`SetWindowSubclass`): a window's chain of subclass procedures.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

// ── Subclassing ─────────────────────────────────────────────────────────

/// A window's subclass chain over its original procedure.
#[derive(Clone, Debug, Default)]
pub struct Subclasses {
    original: u32,
    /// (procedure, id, reference data), the most recent last; the id and
    /// the data are pointer-sized (a 64-bit program's whole, #283).
    pub(super) chain: Vec<(u32, u64, u64)>,
    /// Chain positions of the calls in progress, innermost last.
    active: Vec<usize>,
}

fn call_level(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    hwnd: u32,
    level: Option<usize>,
    msg: u32,
    wparam: u32,
    lparam: u32,
) -> u32 {
    let (entry, original) = {
        let shared = ctx.shared.borrow();
        let Some(subclasses) = shared.gui.ext.get::<crate::win32::comctl32::Controls>().subclasses.get(&hwnd) else {
            return 0;
        };
        (level.and_then(|l| subclasses.chain.get(l).copied()), subclasses.original)
    };
    let Some((proc_va, id, data)) = entry else {
        return user::call_wndproc(ctx, memory, original, hwnd, msg, wparam, lparam);
    };
    if let Some(subclasses) = ctx.shared.borrow_mut().gui.ext.get_mut::<crate::win32::comctl32::Controls>().subclasses.get_mut(&hwnd) {
        subclasses.active.push(level.unwrap_or(0));
    }
    // OTW's own subclass procedures (an up-down's buddy, #635; a
    // tooltip's TTF_SUBCLASS, #729).
    let own = ctx.procs.get(&proc_va).filter(|name| matches!(name.as_str(), "OTW_UpDownBuddyProc" | "OTW_TooltipSubclassProc")).cloned();
    if let Some(name) = own {
        let result = if name == "OTW_UpDownBuddyProc" {
            crate::win32::updown::buddy_proc(ctx, memory, hwnd, msg, wparam, lparam, data as u32)
        } else {
            crate::win32::tooltips::subclass_proc(ctx, memory, hwnd, msg, wparam, lparam, data as u32)
        };
        if let Some(subclasses) = ctx.shared.borrow_mut().gui.ext.get_mut::<crate::win32::comctl32::Controls>().subclasses.get_mut(&hwnd) {
            subclasses.active.pop();
        }
        return result;
    }
    // Subclass procedures of Unicode windows receive Unicode messages.
    let wide = unicode::is_unicode_proc(ctx, original);
    // A 64-bit program's wParam and lParam whole (#283), its text
    // converted where it is (#2076).
    let (wparam, lparam) = crate::win32::x64::message_params(ctx, hwnd, msg, wparam, lparam);
    let call = |memory: &mut dyn GuestMemory, wparam: u64, lparam: u64| {
        let result = memory.call_guest_wide(proc_va, &[u64::from(hwnd), u64::from(msg), wparam, lparam, id, data]).unwrap_or(0);
        crate::win32::x64::give_back(ctx, result)
    };
    let result = if wide {
        unicode::convert_message(ctx, memory, true, hwnd, msg, wparam, lparam, call)
    } else {
        call(memory, wparam, lparam)
    };
    if let Some(subclasses) = ctx.shared.borrow_mut().gui.ext.get_mut::<crate::win32::comctl32::Controls>().subclasses.get_mut(&hwnd) {
        subclasses.active.pop();
    }
    result
}

/// The procedure of a subclassed window: the newest subclass first.
pub fn subclass_proc(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, msg: u32, wparam: u32, lparam: u32) -> u32 {
    let top = ctx.shared.borrow().gui.ext.get::<crate::win32::comctl32::Controls>().subclasses.get(&hwnd).map(|s| s.chain.len().checked_sub(1));
    match top {
        Some(level) => call_level(ctx, memory, hwnd, level, msg, wparam, lparam),
        None => user::def_window_proc(ctx, memory, hwnd, msg, wparam, lparam),
    }
}

/// The level under the one running (None: the window's own procedure),
/// and that procedure; None: the window has no subclass.
fn next_level(ctx: &ApiContext, hwnd: u32) -> Option<(Option<usize>, u32)> {
    // (The borrow goes before the window's own procedure runs: it was
    // alive across it, and DefWindowProc's own borrow failed, #387.)
    let shared = ctx.shared.borrow();
    let subclasses = shared.gui.ext.get::<crate::win32::comctl32::Controls>().subclasses.get(&hwnd)?;
    Some((subclasses.active.last().and_then(|c| c.checked_sub(1)), subclasses.original))
}

/// What OTW's own subclass procedures (an up-down's of its buddy, a
/// tooltip's) hand a message on with: they hold its text in the system's
/// ANSI form, as every procedure of OTW's does, whatever the window
/// speaks. DefSubclassProc's conversion would read "3306" as two UTF-16
/// characters (#2765: HeidiSQL's Port field).
pub fn pass_on(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, msg: u32, wparam: u32, lparam: u32) -> u32 {
    match next_level(ctx, hwnd) {
        Some((next, _)) => call_level(ctx, memory, hwnd, next, msg, wparam, lparam),
        None => user::def_window_proc(ctx, memory, hwnd, msg, wparam, lparam),
    }
}

/// DefSubclassProc, as a program's subclass procedure calls it.
pub fn def_subclass_proc(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, msg: u32, wparam: u32, lparam: u32) -> u32 {
    let Some((next, original)) = next_level(ctx, hwnd) else {
        return user::def_window_proc(ctx, memory, hwnd, msg, wparam, lparam);
    };
    // The caller speaks Unicode if the window does; the next level expects
    // the system's ANSI form.
    if unicode::is_unicode_proc(ctx, original) {
        // (Whole as DefSubclassProc's arguments give them, #2076.)
        let (wparam, lparam) = crate::win32::x64::relayed_params(ctx, msg, wparam, lparam);
        unicode::convert_message(ctx, memory, false, hwnd, msg, wparam, lparam, |memory, wparam, lparam| {
            call_level(ctx, memory, hwnd, next, msg, wparam as u32, lparam as u32)
        })
    } else {
        call_level(ctx, memory, hwnd, next, msg, wparam, lparam)
    }
}

pub fn set_subclass(ctx: &ApiContext, hwnd: u32, proc_va: u32, id: u64, data: u64) -> u32 {
    let thunk = ctx.builtin_proc("OTW_SubclassProc");
    let mut shared = ctx.shared.borrow_mut();
    let Some(current) = shared.gui.window(hwnd).map(|w| w.wndproc) else {
        return 0;
    };
    let subclasses = shared.gui.ext.get_mut::<crate::win32::comctl32::Controls>().subclasses.entry(hwnd).or_insert_with(|| Subclasses { original: current, ..Default::default() });
    match subclasses.chain.iter_mut().find(|(p, i, _)| *p == proc_va && *i == id) {
        Some(entry) => entry.2 = data,
        None => subclasses.chain.push((proc_va, id, data)),
    }
    if let Some(window) = shared.gui.window_mut(hwnd) {
        window.wndproc = thunk;
    }
    1
}

pub fn remove_subclass(ctx: &ApiContext, hwnd: u32, proc_va: u32, id: u64) -> u32 {
    let mut shared = ctx.shared.borrow_mut();
    let Some(subclasses) = shared.gui.ext.get_mut::<crate::win32::comctl32::Controls>().subclasses.get_mut(&hwnd) else {
        return 0;
    };
    let before = subclasses.chain.len();
    subclasses.chain.retain(|(p, i, _)| !(*p == proc_va && *i == id));
    let removed = subclasses.chain.len() != before;
    if subclasses.chain.is_empty() && subclasses.active.is_empty() {
        let original = subclasses.original;
        shared.gui.ext.get_mut::<crate::win32::comctl32::Controls>().subclasses.remove(&hwnd);
        if let Some(window) = shared.gui.window_mut(hwnd) {
            window.wndproc = original;
        }
    }
    u32::from(removed)
}
