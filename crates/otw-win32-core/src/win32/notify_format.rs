//! Which notifications a common control sends, the A or the W ones
//! (#2240), as Windows decides it (`scripts/windows-oracle/nf2240.c`, run
//! 52392383086: Server 2025 and 2022, x86 and x64, common controls 5.82
//! and 6, all the same):
//!
//! - As it is made, the control asks its parent (a popup its owner)
//!   WM_NOTIFYFORMAT, NF_QUERY. NFR_UNICODE makes its notifications the W
//!   ones; any other answer, 0 too, the A ones, whatever the parent's
//!   class is. No parent: A.
//! - The answer is kept: the parent is asked again only as the control is
//!   sent NF_REQUERY (which answers what the parent said).
//!   CCM_SETUNICODEFORMAT changes it, CCM_GETUNICODEFORMAT tells it.
//! - The list view, tree view, header, toolbar, status bar, tab control,
//!   rebar, ComboBoxEx32, date picker, month calendar, trackbar, up-down
//!   and pager do so; the progress bar, IP address, hot key, animation
//!   and link controls do not.
//! - Each of those answers a child's NF_QUERY NFR_UNICODE. What the child
//!   then sends, W, reaches the program's window in the kind that window
//!   asked the outer control for.
//! - DefWindowProc answers NF_QUERY as its window was *made*: NFR_UNICODE
//!   for CreateWindowExW, NFR_ANSI for CreateWindowExA, whatever its class
//!   and its procedure are (IsWindowUnicode may say the opposite).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::win32::{
    user::{self, send},
    ApiContext, GuestMemory,
};

pub const WM_NOTIFYFORMAT: u32 = 0x0055;
pub const NFR_ANSI: u32 = 1;
pub const NFR_UNICODE: u32 = 2;
pub const NF_QUERY: u32 = 3;
pub const NF_REQUERY: u32 = 4;
const CCM_SETUNICODEFORMAT: u32 = 0x2005;
const CCM_GETUNICODEFORMAT: u32 = 0x2006;

/// The controls that hand a child's notifications on to their own parent.
const PASS_ON: [&str; 4] = ["ReBarWindow32", "ToolbarWindow32", "msctls_statusbar32", "SysTabControl32"];

/// What a control was told.
#[derive(Clone, Copy, Debug)]
struct Format {
    wide: bool,
    /// The window asked.
    asked: u32,
    /// The control's parent then (0: a popup).
    parent: u32,
}

/// Each control's answer, by window.
#[derive(Default)]
struct NotifyFormats(std::collections::BTreeMap<u32, Format>);

fn with_formats<R>(ctx: &ApiContext, f: impl FnOnce(&mut std::collections::BTreeMap<u32, Format>) -> R) -> R {
    f(&mut ctx.shared.borrow_mut().ext.get_mut::<NotifyFormats>().0)
}

fn kept(ctx: &ApiContext, hwnd: u32) -> Option<Format> {
    with_formats(ctx, |formats| formats.get(&hwnd).copied())
}

fn parent_of(ctx: &ApiContext, hwnd: u32) -> u32 {
    ctx.shared.borrow().gui.window(hwnd).map_or(0, |w| w.parent)
}

/// DefWindowProc's answer to NF_QUERY for `hwnd`.
pub fn default_answer(ctx: &ApiContext, hwnd: u32) -> u32 {
    if made_wide(ctx, hwnd) { NFR_UNICODE } else { NFR_ANSI }
}

fn made_wide(ctx: &ApiContext, hwnd: u32) -> bool {
    ctx.shared.borrow().gui.window(hwnd).is_some_and(|w| w.wide_created)
}

/// `hwnd`'s format: the one kept, or, for a control that has not asked,
/// what its parent would have answered: a control NFR_UNICODE, another
/// window as DefWindowProc.
fn format_of(ctx: &ApiContext, hwnd: u32) -> Format {
    kept(ctx, hwnd).unwrap_or_else(|| {
        let parent = parent_of(ctx, hwnd);
        Format { wide: kept(ctx, parent).is_some() || made_wide(ctx, parent), asked: parent, parent }
    })
}

/// Ask `target` for control `hwnd`'s format and keep it; the answer. (As
/// `ask_format`, of the window a control was told it is made for.)
pub fn ask_format_of(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, target: u32) -> u32 {
    let answer = if target != 0 && user::is_window(ctx, target) { send(ctx, memory, target, WM_NOTIFYFORMAT, hwnd, NF_QUERY) } else { 0 };
    if user::is_window(ctx, hwnd) {
        let parent = parent_of(ctx, hwnd);
        with_formats(ctx, |formats| formats.insert(hwnd, Format { wide: answer == NFR_UNICODE, asked: target, parent }));
    }
    answer
}

/// Control `hwnd` is being made (its WM_CREATE): its parent, or a popup's
/// owner, says which notifications it wants.
pub fn ask_format(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32) {
    let target = ctx.shared.borrow().gui.window(hwnd).map_or(0, |w| if w.parent != 0 { w.parent } else { w.owner });
    ask_format_of(ctx, memory, hwnd, target);
}

/// Control `hwnd` notifies `target` from now on (TB_SETPARENT,
/// RB_SETPARENT): the one NF_REQUERY asks; the format stays until then.
pub fn set_format_target(ctx: &ApiContext, hwnd: u32, target: u32) {
    let format = Format { asked: target, ..format_of(ctx, hwnd) };
    with_formats(ctx, |formats| formats.insert(hwnd, format));
}

/// What a control does with WM_NOTIFYFORMAT, CCM_SETUNICODEFORMAT and
/// CCM_GETUNICODEFORMAT; None: another message.
pub fn format_message(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, msg: u32, wparam: u32, lparam: u32) -> Option<u32> {
    match msg {
        WM_NOTIFYFORMAT if lparam == NF_REQUERY => {
            let target = format_of(ctx, hwnd).asked;
            Some(ask_format_of(ctx, memory, hwnd, target))
        }
        WM_NOTIFYFORMAT => Some(NFR_UNICODE),
        CCM_SETUNICODEFORMAT => {
            let before = format_of(ctx, hwnd);
            with_formats(ctx, |formats| formats.insert(hwnd, Format { wide: wparam != 0, ..before }));
            Some(u32::from(before.wide))
        }
        CCM_GETUNICODEFORMAT => Some(u32::from(format_of(ctx, hwnd).wide)),
        user::WM_NCDESTROY => {
            with_formats(ctx, |formats| formats.remove(&hwnd));
            None
        }
        _ => None,
    }
}

/// Whether the notifications control `hwnd` sends are the W ones: as its
/// format says and, in a control that hands them on (a rebar, say), as
/// that one's does, whose parent they end at.
///
/// (Windows' controls go on notifying the parent they were made in after
/// SetParent; OTW's notify the new one, which was never asked: it gets
/// the kind DefWindowProc answers for it.)
pub fn sends_wide(ctx: &ApiContext, hwnd: u32) -> bool {
    let mut at = hwnd;
    for _ in 0..16 {
        let (format, parent) = (format_of(ctx, at), parent_of(ctx, at));
        if !(if parent == format.parent { format.wide } else { made_wide(ctx, parent) }) {
            return false;
        }
        let passes_on = ctx.shared.borrow().gui.window(parent).is_some_and(|w| PASS_ON.iter().any(|class| w.is_control(class)));
        if !passes_on || kept(ctx, parent).is_none() {
            return true;
        }
        at = parent;
    }
    true
}

#[cfg(test)]
#[path = "notify_format_tests.rs"]
mod tests;
