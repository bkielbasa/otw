//! COMCTL32's pager control (`SysPager`, `WC_PAGESCROLLER`, #2569): a
//! container for a single child window (`PGM_SETCHILD`) that answers a
//! child's `WM_NOTIFYFORMAT(NF_QUERY)` with `NFR_UNICODE` and passes the
//! child's `WM_NOTIFY` and `WM_COMMAND` on to its own parent, turning `W`
//! notifications into `A` when its parent asked for `A`.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::win32::{
    gdi::sys_color,
    gfx::{colorref_to_rgb, rgb_to_colorref, Rect},
    user, ApiContext, GuestMemory,
};

const CLR_DEFAULT: u32 = 0xFF00_0000;
const COLOR_BTNFACE: u32 = 15;
const DEFAULT_BUTTON_SIZE: i32 = 12;
const WM_NOTIFY: u32 = 0x004E;

const PGM_SETCHILD: u32 = 0x1401;
const PGM_RECALCSIZE: u32 = 0x1402;
const PGM_FORWARDMOUSE: u32 = 0x1403;
const PGM_SETBKCOLOR: u32 = 0x1404;
const PGM_GETBKCOLOR: u32 = 0x1405;
const PGM_SETBORDER: u32 = 0x1406;
const PGM_GETBORDER: u32 = 0x1407;
const PGM_SETPOS: u32 = 0x1408;
const PGM_GETPOS: u32 = 0x1409;
const PGM_SETBUTTONSIZE: u32 = 0x140A;
const PGM_GETBUTTONSIZE: u32 = 0x140B;
const PGM_GETBUTTONSTATE: u32 = 0x140C;

#[derive(Clone, Debug)]
pub struct Pager {
    child: u32,
    bk_color: u32,
    border: i32,
    pos: i32,
    button_size: i32,
    forward_mouse: bool,
}

impl Default for Pager {
    fn default() -> Self {
        Self {
            child: 0,
            bk_color: CLR_DEFAULT,
            border: 0,
            pos: 0,
            button_size: DEFAULT_BUTTON_SIZE,
            forward_mouse: false,
        }
    }
}

fn with_pager<R>(ctx: &ApiContext, hwnd: u32, f: impl FnOnce(&mut Pager) -> R) -> R {
    let mut shared = ctx.shared.borrow_mut();
    f(shared.gui.ext.get_mut::<crate::win32::comctl32::Controls>().pagers.entry(hwnd).or_default())
}

fn resolved_bk_color(color: u32) -> u32 {
    if color == CLR_DEFAULT {
        rgb_to_colorref(sys_color(COLOR_BTNFACE))
    } else {
        color
    }
}

fn paint(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32) {
    let ps = user::scratch(ctx, 80);
    let hdc = user::begin_paint(ctx, memory, hwnd, ps);
    let fill = colorref_to_rgb(resolved_bk_color(with_pager(ctx, hwnd, |p| p.bk_color)));
    let (width, height) = ctx.shared.borrow().gui.window(hwnd).map_or((0, 0), user::client_size);
    {
        let mut shared = ctx.shared.borrow_mut();
        user::with_painter(&mut shared, hwnd, true, |p| {
            p.fill(Rect::new(0, 0, width, height), fill);
        });
    }
    user::end_paint(ctx, hwnd, hdc);
    user::free_scratch(ctx, ps);
}

pub fn pager_proc(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, msg: u32, wparam: u32, lparam: u32) -> u32 {
    if let Some(answer) = crate::win32::controls::format_message(ctx, memory, hwnd, msg, wparam, lparam) {
        return answer;
    }
    match msg {
        0x0001 => {
            crate::win32::controls::ask_format(ctx, memory, hwnd);
            0
        }
        user::WM_DESTROY => {
            ctx.shared.borrow_mut().gui.ext.get_mut::<crate::win32::comctl32::Controls>().pagers.remove(&hwnd);
            0
        }
        user::WM_PAINT => {
            paint(ctx, memory, hwnd);
            0
        }
        user::WM_ERASEBKGND => 1,
        PGM_SETCHILD => {
            if lparam != 0 {
                if let Some(child) = ctx.shared.borrow_mut().gui.window_mut(lparam) {
                    child.parent = hwnd;
                }
            }
            with_pager(ctx, hwnd, |p| p.child = lparam);
            0
        }
        PGM_RECALCSIZE => 0,
        PGM_FORWARDMOUSE => {
            with_pager(ctx, hwnd, |p| p.forward_mouse = wparam != 0);
            0
        }
        PGM_SETBKCOLOR => {
            let old = with_pager(ctx, hwnd, |p| core::mem::replace(&mut p.bk_color, lparam));
            resolved_bk_color(old)
        }
        PGM_GETBKCOLOR => resolved_bk_color(with_pager(ctx, hwnd, |p| p.bk_color)),
        PGM_SETBORDER => with_pager(ctx, hwnd, |p| core::mem::replace(&mut p.border, (lparam as i32).max(0)) as u32),
        PGM_GETBORDER => with_pager(ctx, hwnd, |p| p.border as u32),
        PGM_SETPOS => {
            with_pager(ctx, hwnd, |p| p.pos = lparam as i32);
            0
        }
        PGM_GETPOS => with_pager(ctx, hwnd, |p| p.pos as u32),
        PGM_SETBUTTONSIZE => with_pager(ctx, hwnd, |p| {
            let size = if (lparam as i32) < DEFAULT_BUTTON_SIZE { DEFAULT_BUTTON_SIZE } else { lparam as i32 };
            core::mem::replace(&mut p.button_size, size) as u32
        }),
        PGM_GETBUTTONSIZE => with_pager(ctx, hwnd, |p| p.button_size as u32),
        PGM_GETBUTTONSTATE => 0,
        0x1400..=0x14FF => 0,
        user::WM_COMMAND => {
            let parent = ctx.shared.borrow().gui.window(hwnd).map_or(0, |w| w.parent);
            if parent != 0 { user::send(ctx, memory, parent, msg, wparam, lparam) } else { 0 }
        }
        WM_NOTIFY => {
            let parent = ctx.shared.borrow().gui.window(hwnd).map_or(0, |w| w.parent);
            crate::win32::forward_notify::forward_notify(ctx, memory, hwnd, parent, wparam, lparam)
        }
        _ => user::def_window_proc(ctx, memory, hwnd, msg, wparam, lparam),
    }
}
