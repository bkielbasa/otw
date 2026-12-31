//! The multiple-document interface (#1057): the MDICLIENT window class,
//! DefFrameProc and DefMDIChildProc.
//!
//! What each part does is Windows' (Server 2022 and 2025, windows-oracle
//! runs 51256810525 and 51257114114 of scripts/windows-oracle/mdi1057.c,
//! kept as testdata/mdi1057-windows.txt and mdi1057b-windows.txt and
//! replayed by `mdi_tests`):
//!
//! - A child is made by WM_MDICREATE, CreateMDIWindow or CreateWindowEx
//!   with WS_EX_MDICHILD. It is WS_CHILD | WS_CLIPSIBLINGS | WS_VISIBLE |
//!   WS_OVERLAPPEDWINDOW whatever style was asked (the MDICLIENT without
//!   MDIS_ALLCHILDSTYLES), WS_EX_MDICHILD | WS_EX_WINDOWEDGE, its id
//!   idFirstChild and the number of children before it; its
//!   CREATESTRUCT's lpCreateParams is an MDICREATESTRUCT (WM_MDICREATE's
//!   own), whose lParam is the program's. CW_USEDEFAULT places the n-th
//!   child at n % (stagger + 1) steps of 26 (SM_CYCAPTION + SM_CYFRAME -
//!   1) down and right, sized the MDICLIENT's client area less `stagger`
//!   steps, `stagger` the steps three of which fit in its height. Made,
//!   it is shown, the MDICLIENT is sent WM_MDIREFRESHMENU and the child is
//!   brought to the top, which activates it (WM_CHILDACTIVATE).
//! - Activating a child (DefMDIChildProc's WM_CHILDACTIVATE): the one
//!   that was active gets WM_NCACTIVATE(FALSE) and WM_MDIACTIVATE(it,
//!   new); a maximized one makes the new one maximized; the new one is
//!   brought to the top (SWP_NOSIZE | SWP_NOMOVE | SWP_NOACTIVATE) and,
//!   while the frame is the active window, gets WM_NCACTIVATE(TRUE) and
//!   the focus by way of the MDICLIENT (SetFocus(MDICLIENT), whose
//!   WM_SETFOCUS gives it to the active child); then WM_MDIACTIVATE(old,
//!   new). The focus goes to the child itself, not to the control in it
//!   that had it.
//! - WM_MDIACTIVATE, a click in a child (the MDICLIENT's WM_PARENTNOTIFY)
//!   and WM_MDINEXT bring the child to the top without SWP_NOACTIVATE,
//!   which sends it WM_CHILDACTIVATE. WM_MDINEXT takes the child below
//!   the one named (the active one for 0) in the z-order, the one that
//!   was on top going to the bottom, or with lParam the bottom one.
//! - A maximized child fills the MDICLIENT's client area with its frame
//!   and caption outside it (DefMDIChildProc's WM_GETMINMAXINFO), loses
//!   WS_SYSMENU, and puts its system menu (HBMMENU_SYSTEM) first in the
//!   frame's menu bar and its minimize, restore and close buttons last
//!   (MFT_RIGHTJUSTIFY | MFT_OWNERDRAW, SC_MINIMIZE, SC_RESTORE,
//!   SC_CLOSE, hbmpItem HBMMENU_MBAR_MINIMIZE, _RESTORE and _CLOSE; the
//!   system item's dwItemData is the child: mdi1557 round m, replayed by
//!   `mdi_bar_tests`); the frame's title is "Frame - [Child]". A child
//!   made while one is maximized restores it and is not maximized.
//! - A minimized child is SM_CXMINIMIZED x SM_CYMINIMIZED at the
//!   MDICLIENT's bottom, in the first place no other icon takes; the
//!   active one minimized hands the activation to the next one in the
//!   z-order that is not minimized.
//! - The Window menu lists the children in the order of their ids after
//!   a separator, "&1 Title" and on, the active one checked; past nine,
//!   the active one is the ninth (it takes that id, the ones after it one
//!   more) and "&More Windows..." is the tenth item, which opens the
//!   dialog of `mdi_more`. Hidden children are listed; WM_MDIREFRESHMENU
//!   leaves the disabled ones out and numbers the rest in turn, and an
//!   activation keeps the list as it is but for the active child's item
//!   (mdi1557 rounds w and x).
//! - The MDICLIENT's scroll bars are `mdi_scroll`'s (mdi1557 round s).
//! - DefFrameProc: WM_COMMAND of a listed child's id activates it, a
//!   system command goes to a maximized child as WM_SYSCOMMAND,
//!   WM_SETFOCUS gives the focus to the MDICLIENT, WM_SIZE sizes it to
//!   the client area, WM_NCACTIVATE is passed on to it (which passes it
//!   to the active child), WM_SETTEXT keeps the frame's own title.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::win32::x64::{Layout, View, F};
use crate::win32::{GuestMemoryAt, GuestMenu, MenuItem};

pub const WM_MDICREATE: u32 = 0x0220;
pub const WM_MDIDESTROY: u32 = 0x0221;
pub const WM_MDIACTIVATE: u32 = 0x0222;
pub const WM_MDIRESTORE: u32 = 0x0223;
pub const WM_MDINEXT: u32 = 0x0224;
pub const WM_MDIMAXIMIZE: u32 = 0x0225;
pub const WM_MDITILE: u32 = 0x0226;
pub const WM_MDICASCADE: u32 = 0x0227;
pub const WM_MDIICONARRANGE: u32 = 0x0228;
pub const WM_MDIGETACTIVE: u32 = 0x0229;
pub const WM_MDISETMENU: u32 = 0x0230;
pub const WM_MDIREFRESHMENU: u32 = 0x0234;
pub const WM_CHILDACTIVATE: u32 = 0x0022;
pub const WM_NEXTMENU: u32 = 0x0213;
pub const WS_EX_MDICHILD: u32 = 0x0000_0040;
/// The MDICLIENT's style: its children keep the styles asked for.
const MDIS_ALLCHILDSTYLES: u32 = 0x0001;
pub const MDITILE_HORIZONTAL: u32 = 0x0001;
pub const MDITILE_SKIPDISABLED: u32 = 0x0002;
const WM_QUERYOPEN: u32 = 0x0013;
const WS_OVERLAPPEDWINDOW: u32 = 0x00CF_0000;
const SC_MINIMIZE: u32 = 0xF020;
const SC_NEXTWINDOW: u32 = 0xF040;
const SC_PREVWINDOW: u32 = 0xF050;
const SC_CLOSE: u32 = 0xF060;
const SC_RESTORE: u32 = 0xF120;
const MF_POPUP: u32 = 0x10;
const MF_CHECKED: u32 = 0x8;
const MF_SEPARATOR: u32 = 0x800;
const MF_GRAYED_DISABLED: u32 = 0x3;
/// The merged buttons' type: MFT_RIGHTJUSTIFY | MFT_OWNERDRAW.
const MF_BUTTON: u32 = 0x4100;
const SWP_NOSIZE: u32 = 0x1;
const SWP_NOMOVE: u32 = 0x2;
const SWP_NOZORDER: u32 = 0x4;
const SWP_NOACTIVATE: u32 = 0x10;
const SWP_FRAMECHANGED: u32 = 0x20;
const SWP_NOCOPYBITS: u32 = 0x100;
const HWND_BOTTOM: u32 = 1;
/// The flags tile, cascade and icon arrange place children with.
pub(super) const ARRANGED: u32 = SWP_NOCOPYBITS | SWP_NOACTIVATE | SWP_NOZORDER;
/// The bar items' hbmpItem values.
const HBMMENU_SYSTEM: u64 = 1;
const HBMMENU_MBAR_RESTORE: u64 = 2;
const HBMMENU_MBAR_MINIMIZE: u64 = 3;
const HBMMENU_MBAR_CLOSE: u64 = 5;
/// The children the Window menu lists by number.
const LISTED: usize = 9;

/// CLIENTCREATESTRUCT: hWindowMenu, idFirstChild.
const CLIENTCREATESTRUCT: Layout = Layout::new(&[F::P, F::D]);
/// MDICREATESTRUCT: szClass, szTitle, hOwner, x, y, cx, cy, style, lParam.
pub const MDICREATESTRUCT: Layout = Layout::new(&[F::P, F::P, F::P, F::D, F::D, F::D, F::D, F::D, F::P]);

/// The steps of the cascade and of CW_USEDEFAULT's places (26 on
/// Windows: SM_CYCAPTION + SM_CYFRAME - 1).
pub const CASCADE_STEP: i32 = CAPTION_HEIGHT + SIZE_FRAME - 1;
/// A minimized child: SM_CXMINIMIZED x SM_CYMINIMIZED.
pub const ICON_SIZE: (i32, i32) = (160, 28);

/// The process's MDICLIENT windows.
#[derive(Default)]
pub struct Mdi {
    clients: Vec<Client>,
    /// A child being made here: CreateWindowEx makes it as any child.
    making: bool,
}

#[derive(Clone, Debug, Default)]
struct Client {
    hwnd: u32,
    frame: u32,
    window_menu: u32,
    first_id: u32,
    active: u32,
    /// The frame's own title, while a child is maximized.
    frame_title: Option<String>,
    /// The menu the children are listed in, and the items added to it.
    listed_in: (u32, usize),
    /// The maximized child whose buttons are in the frame's menu bar, and
    /// that bar.
    merged: Option<(u32, u32)>,
}

fn state(ctx: &ApiContext) -> core::cell::RefMut<'_, Mdi> {
    core::cell::RefMut::map(ctx.shared.borrow_mut(), |shared| shared.ext.get_mut::<Mdi>())
}

fn client(ctx: &ApiContext, hwnd: u32) -> Option<Client> {
    let shared = ctx.shared.borrow();
    shared.ext.find::<Mdi>()?.clients.iter().find(|c| c.hwnd == hwnd).cloned()
}

fn update(ctx: &ApiContext, hwnd: u32, f: impl FnOnce(&mut Client)) {
    if let Some(c) = state(ctx).clients.iter_mut().find(|c| c.hwnd == hwnd) {
        f(c);
    }
}

/// The frame of the MDICLIENT `hwnd` and its active child (0: none).
pub(super) fn frame_and_active(ctx: &ApiContext, hwnd: u32) -> Option<(u32, u32)> {
    client(ctx, hwnd).map(|c| (c.frame, c.active))
}

/// Whether `hwnd` is an MDICLIENT window.
pub fn is_client(ctx: &ApiContext, hwnd: u32) -> bool {
    client(ctx, hwnd).is_some()
}

/// The MDICLIENT of an MDI child.
pub fn client_of_child(ctx: &ApiContext, child: u32) -> Option<u32> {
    let parent = {
        let shared = ctx.shared.borrow();
        let w = shared.gui.window(child)?;
        if w.ex_style & WS_EX_MDICHILD == 0 || w.style & WS_CHILD == 0 {
            return None;
        }
        w.parent
    };
    is_client(ctx, parent).then_some(parent)
}

/// CreateWindowEx takes the mark of a child made here.
pub fn take_making(ctx: &ApiContext) -> bool {
    ctx.shared.borrow_mut().ext.find_mut::<Mdi>().is_some_and(|m| core::mem::take(&mut m.making))
}

/// The children of `client` in the order of their ids.
fn children(ctx: &ApiContext, client: u32) -> Vec<u32> {
    let shared = ctx.shared.borrow();
    let mut kids: Vec<(u32, u32)> = shared.gui.windows.iter().filter(|w| w.parent == client && w.style & WS_CHILD != 0 && w.ex_style & WS_EX_MDICHILD != 0).map(|w| (w.id, w.hwnd)).collect();
    kids.sort();
    kids.into_iter().map(|(_, hwnd)| hwnd).collect()
}

/// The children of `client` in the order of their ids, and its first
/// child's id (the More Windows dialog, #1554).
pub fn kids_by_id(ctx: &ApiContext, client_hwnd: u32) -> (Vec<u32>, u32) {
    (children(ctx, client_hwnd), client(ctx, client_hwnd).map_or(0, |c| c.first_id))
}

/// The children of `client` from the top of the z-order down.
pub(super) fn z_order(ctx: &ApiContext, client: u32) -> Vec<u32> {
    let shared = ctx.shared.borrow();
    shared.gui.windows.iter().rev().filter(|w| w.parent == client && w.style & WS_CHILD != 0 && w.ex_style & WS_EX_MDICHILD != 0).map(|w| w.hwnd).collect()
}

#[derive(Clone, Copy, Default)]
pub(super) struct Shape {
    pub(super) visible: bool,
    pub(super) disabled: bool,
    pub(super) maximized: bool,
    pub(super) minimized: bool,
}

pub(super) fn shape(ctx: &ApiContext, hwnd: u32) -> Shape {
    ctx.shared.borrow().gui.window(hwnd).map_or(Shape::default(), |w| Shape { visible: w.visible, disabled: w.disabled, maximized: w.maximized, minimized: w.minimized })
}

pub(super) fn area(ctx: &ApiContext, client: u32) -> (i32, i32) {
    ctx.shared.borrow().gui.window(client).map_or((0, 0), client_size)
}

/// Where icons go: the client area with the room of the scroll bars it
/// shows (an icon sits under a horizontal bar, mdi1557 round s).
fn icon_area(ctx: &ApiContext, client: u32) -> (i32, i32) {
    let (width, height) = area(ctx, client);
    let style = ctx.shared.borrow().gui.window(client).map_or(0, |w| w.style);
    let bar = bar_width(ctx, client);
    (width + if style & WS_VSCROLL != 0 { bar } else { 0 }, height + if style & WS_HSCROLL != 0 { bar } else { 0 })
}

/// The places CW_USEDEFAULT gives the `n`-th child, in a client area
/// `area`: its top left corner and size.
pub fn default_place(n: usize, area: (i32, i32)) -> ((i32, i32), (i32, i32)) {
    let stagger = (area.1 / (3 * CASCADE_STEP)).max(0);
    let at = CASCADE_STEP * (n as i32 % (stagger + 1));
    ((at, at), (area.0 - stagger * CASCADE_STEP, area.1 - stagger * CASCADE_STEP))
}

/// The style a child is made with.
pub fn child_style(style: u32, client_style: u32) -> u32 {
    let style = (style & !WS_POPUP) | WS_CHILD | WS_CLIPSIBLINGS;
    if client_style & MDIS_ALLCHILDSTYLES != 0 {
        style
    } else {
        style | WS_VISIBLE | WS_OVERLAPPEDWINDOW
    }
}

/// What a child is made from.
pub struct Made {
    /// Whole: a 64-bit program's may be above 4 GiB (#2063).
    pub class_va: u64,
    pub title_va: u64,
    pub instance: u32,
    pub x: i32,
    pub y: i32,
    pub cx: i32,
    pub cy: i32,
    pub style: u32,
    pub ex_style: u32,
    /// lpCreateParams: an MDICREATESTRUCT, whole (a 64-bit program's
    /// WM_MDICREATE may hand one above 4 GiB, #2076).
    pub create_params: u64,
    pub wide: bool,
}

/// Make a child of `client`: its window, then shown, the Window menu
/// told and activated. The child, or 0.
pub fn create_child(ctx: &ApiContext, memory: &mut dyn GuestMemory, client_hwnd: u32, made: Made) -> u32 {
    let Some(c) = client(ctx, client_hwnd) else { return 0 };
    // (A maximized child is restored first, and the new one is not
    // maximized.)
    if c.active != 0 && shape(ctx, c.active).maximized {
        show_window(ctx, memory, c.active, 9);
    }
    let client_style = ctx.shared.borrow().gui.window(client_hwnd).map_or(0, |w| w.style);
    let asked = child_style(made.style, client_style);
    let style = asked & !(WS_MAXIMIZE | WS_MINIMIZE);
    let n = children(ctx, client_hwnd).len();
    let ((dx, dy), (dw, dh)) = default_place(n, area(ctx, client_hwnd));
    let (x, y) = if made.x == CW_USEDEFAULT { (dx, dy) } else { (made.x, if made.y == CW_USEDEFAULT { dy } else { made.y }) };
    let (cx, cy) = if made.cx == CW_USEDEFAULT { (dw, dh) } else { (made.cx, if made.cy == CW_USEDEFAULT { dh } else { made.cy }) };
    let class = class_name_from(ctx, memory, made.class_va);
    let title = if made.title_va >= 0x10000 { crate::win32::read_cstr_at(memory, made.title_va) } else { Vec::new() };
    state(ctx).making = true;
    let hwnd = create_window(
        ctx,
        memory,
        CreateParams {
            ex_style: made.ex_style | WS_EX_MDICHILD,
            class,
            class_va: made.class_va as u32,
            title,
            title_va: made.title_va as u32,
            style,
            x,
            y,
            width: cx,
            height: cy,
            parent: client_hwnd,
            menu: c.first_id + n as u32,
            instance: made.instance,
            param: made.create_params as u32,
            wide: made.wide,
            title_wide: None,
            from_template: false,
            title_ordinal: None,
            // (The names whole in the CREATESTRUCT, #2063; the rest as
            // the 32-bit values give them.)
            whole: Some(WholeCreate {
                class: made.class_va,
                title: made.title_va,
                menu: crate::kernel::syscall::widen(c.first_id + n as u32),
                instance: crate::kernel::syscall::widen(made.instance),
                param: made.create_params,
            }),
        },
    );
    state(ctx).making = false;
    if hwnd == 0 || !is_window(ctx, hwnd) {
        return 0;
    }
    // (Past the tenth, whose making adds "More Windows...", the list does
    // not change: no WM_MDIREFRESHMENU, mdi1057.)
    if n <= LISTED {
        send(ctx, memory, client_hwnd, WM_MDIREFRESHMENU, 0, 0);
    }
    if asked & WS_MAXIMIZE != 0 {
        show_window(ctx, memory, hwnd, 3);
    }
    if shape(ctx, hwnd).visible {
        set_window_pos(ctx, memory, hwnd, 0, 0, 0, 0, 0, SWP_NOSIZE | SWP_NOMOVE | 0x40);
    }
    if asked & WS_MINIMIZE != 0 {
        show_window(ctx, memory, hwnd, 6);
    }
    super::mdi_scroll::post_calc(ctx, client_hwnd);
    if is_window(ctx, hwnd) { hwnd } else { 0 }
}

/// An MDICREATESTRUCT in scratch memory (free it with `free_scratch`),
/// below 4 GiB: its names and lParam whole (#2063).
fn create_struct(ctx: &ApiContext, memory: &mut dyn GuestMemory, made: &Made, lparam: u64) -> u32 {
    let block = scratch(ctx, 64);
    if block != 0 {
        crate::win32::x64::write_struct(memory, &MDICREATESTRUCT, block, &[0, 0, made.instance, made.x as u32, made.y as u32, made.cx as u32, made.cy as u32, made.style]);
        let view = View::new(memory, &MDICREATESTRUCT, block);
        view.set_wide(memory, 0, made.class_va);
        view.set_wide(memory, 1, made.title_va);
        view.set_wide(memory, 8, lparam);
    }
    block
}

/// CreateWindowEx with WS_EX_MDICHILD and an MDICLIENT parent: an MDI
/// child, its lpCreateParams an MDICREATESTRUCT whose lParam is the
/// caller's.
pub fn create_window_ex(ctx: &ApiContext, memory: &mut dyn GuestMemory, params: CreateParams) -> u32 {
    let (class_va, title_va) = params.whole.map_or((u64::from(params.class_va), u64::from(params.title_va)), |whole| (whole.class, whole.title));
    let mut made = Made { class_va, title_va, instance: params.instance, x: params.x, y: params.y, cx: params.width, cy: params.height, style: params.style, ex_style: params.ex_style, create_params: 0, wide: params.wide };
    // (The class by name, as the caller's text may be gone.)
    let param = params.whole.map_or(u64::from(params.param), |whole| whole.param);
    let block = create_struct(ctx, memory, &made, param);
    made.create_params = u64::from(block);
    let hwnd = create_child(ctx, memory, params.parent, made);
    free_scratch(ctx, block);
    hwnd
}

/// CreateMDIWindow(class, title, style, x, y, cx, cy, client, instance,
/// lParam): the names and lParam whole (#2063).
pub fn create_mdi_window(ctx: &ApiContext, memory: &mut dyn GuestMemory, args: &[u32]) -> u32 {
    let a = |i: usize| args[i] as i32;
    let arg = |i: usize| crate::win32::x64::whole_arg(ctx, args, i);
    let mut made = Made { class_va: arg(0), title_va: arg(1), instance: args[8], x: a(3), y: a(4), cx: a(5), cy: a(6), style: args[2], ex_style: 0, create_params: 0, wide: false };
    let block = create_struct(ctx, memory, &made, arg(9));
    made.create_params = u64::from(block);
    let hwnd = create_child(ctx, memory, args[7], made);
    free_scratch(ctx, block);
    hwnd
}

// ── Activation ───────────────────────────────────────────────────────────

/// The frame's top-level window is the active one.
fn frame_active(ctx: &ApiContext, frame: u32) -> bool {
    let shared = ctx.shared.borrow();
    let top = shared.gui.top_level_for(frame).unwrap_or(frame);
    top != 0 && shared.gui.active_hwnd == top
}

/// DefMDIChildProc's WM_CHILDACTIVATE (and its WM_SETFOCUS of a child
/// that is not the active one): `child` becomes the active child (0:
/// none).
pub fn activate_child(ctx: &ApiContext, memory: &mut dyn GuestMemory, client_hwnd: u32, child: u32) {
    let Some(c) = client(ctx, client_hwnd) else { return };
    let previous = c.active;
    if previous == child {
        return;
    }
    let carried = previous != 0 && is_window(ctx, previous) && shape(ctx, previous).maximized;
    if previous != 0 && is_window(ctx, previous) {
        send(ctx, memory, previous, WM_NCACTIVATE, 0, 0);
        send(ctx, memory, previous, WM_MDIACTIVATE, previous, child);
    }
    update(ctx, client_hwnd, |c| c.active = child);
    if child == 0 {
        if carried || c.merged.is_some() {
            unmerge(ctx, memory, client_hwnd);
        }
        relabel_menu(ctx, client_hwnd);
        return;
    }
    keep_listed(ctx, client_hwnd, child);
    relabel_menu(ctx, client_hwnd);
    // (A maximized child hands its state on.)
    if carried && !shape(ctx, child).maximized {
        // (An icon is asked first, and takes the focus as it opens.)
        let icon = shape(ctx, child).minimized;
        if icon {
            send(ctx, memory, child, WM_QUERYOPEN, 0, 0);
        }
        show_window(ctx, memory, child, 3);
        if icon {
            set_focus(ctx, memory, child);
        }
    }
    set_window_pos(ctx, memory, child, 0, 0, 0, 0, 0, SWP_NOSIZE | SWP_NOMOVE | SWP_NOACTIVATE);
    if frame_active(ctx, c.frame) {
        send(ctx, memory, child, WM_NCACTIVATE, 1, 0);
        if ctx.shared.borrow().gui.focus_hwnd == client_hwnd {
            send(ctx, memory, client_hwnd, WM_SETFOCUS, client_hwnd, 0);
        } else {
            set_focus(ctx, memory, client_hwnd);
        }
    }
    send(ctx, memory, child, WM_MDIACTIVATE, previous, child);
}

/// Bring `child` to the top as WM_MDIACTIVATE does: WM_CHILDACTIVATE
/// activates it.
fn bring_to_top(ctx: &ApiContext, memory: &mut dyn GuestMemory, child: u32) {
    set_window_pos(ctx, memory, child, 0, 0, 0, 0, 0, SWP_NOSIZE | SWP_NOMOVE);
}

/// SetWindowPos placed an MDI child without SWP_NOACTIVATE: it is sent
/// WM_CHILDACTIVATE (before WM_WINDOWPOSCHANGED).
pub fn placed(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32) {
    if client_of_child(ctx, hwnd).is_some() {
        send(ctx, memory, hwnd, WM_CHILDACTIVATE, 0, 0);
    }
}

/// A child past the ninth that becomes active is listed ninth: it and
/// the child listed ninth swap their ids (mdi1057).
fn keep_listed(ctx: &ApiContext, client_hwnd: u32, child: u32) {
    let mut kids = children(ctx, client_hwnd);
    let Some(at) = kids.iter().position(|&k| k == child) else { return };
    if at < LISTED {
        return;
    }
    kids.swap(at, LISTED - 1);
    renumber(ctx, client_hwnd, &kids);
}

fn renumber(ctx: &ApiContext, client_hwnd: u32, kids: &[u32]) {
    let Some(c) = client(ctx, client_hwnd) else { return };
    let mut shared = ctx.shared.borrow_mut();
    for (index, &kid) in kids.iter().enumerate() {
        if let Some(w) = shared.gui.window_mut(kid) {
            w.id = c.first_id + index as u32;
        }
    }
}

/// WM_MDINEXT: the child after `from` (0: the active one) in the
/// z-order, or with `previous` the bottom one.
fn next(ctx: &ApiContext, memory: &mut dyn GuestMemory, client_hwnd: u32, from: u32, previous: bool) {
    let Some(c) = client(ctx, client_hwnd) else { return };
    let from = if from == 0 { c.active } else { from };
    let order = z_order(ctx, client_hwnd);
    let Some(at) = order.iter().position(|&w| w == from) else { return };
    let usable = |w: u32| {
        let s = shape(ctx, w);
        s.visible && !s.disabled
    };
    let count = order.len();
    let pick = (1..count).map(|step| if previous { order[(at + count - step) % count] } else { order[(at + step) % count] }).find(|&w| usable(w));
    let Some(target) = pick else { return };
    if !previous {
        set_window_pos(ctx, memory, from, HWND_BOTTOM, 0, 0, 0, 0, SWP_NOSIZE | SWP_NOMOVE | SWP_NOACTIVATE);
    }
    bring_to_top(ctx, memory, target);
}

/// WM_MDIDESTROY: the next child is activated (a maximized one's state
/// goes to it), then `child` is destroyed.
fn destroy_child(ctx: &ApiContext, memory: &mut dyn GuestMemory, client_hwnd: u32, child: u32) {
    if client_of_child(ctx, child) != Some(client_hwnd) {
        return;
    }
    let active = client(ctx, client_hwnd).map_or(0, |c| c.active);
    if active == child {
        let others = z_order(ctx, client_hwnd).into_iter().filter(|&w| w != child && shape(ctx, w).visible).count();
        if others > 0 {
            next(ctx, memory, client_hwnd, child, false);
        }
        if client(ctx, client_hwnd).is_some_and(|c| c.active == child) {
            activate_child(ctx, memory, client_hwnd, 0);
        }
    }
    // (The Window menu is told before the child is: Windows' order.)
    send(ctx, memory, client_hwnd, WM_MDIREFRESHMENU, 0, 0);
    destroy_window(ctx, memory, child);
}

/// An MDI child is gone (WM_MDIDESTROY, DestroyWindow, its parent's
/// end): the ids close up and the Window menu says so. (Windows leaves a
/// child destroyed by DestroyWindow active and its buttons in the menu
/// bar; here nothing stays that names a window that is gone.)
pub fn child_gone(ctx: &ApiContext, memory: &mut dyn GuestMemory, client_hwnd: u32, child: u32) {
    let Some(c) = client(ctx, client_hwnd) else { return };
    if c.merged.is_some_and(|(merged, _)| merged == child) {
        unmerge(ctx, memory, client_hwnd);
    }
    if c.active == child {
        update(ctx, client_hwnd, |c| c.active = 0);
    }
    let kids = children(ctx, client_hwnd);
    renumber(ctx, client_hwnd, &kids);
    refresh_menu(ctx, client_hwnd);
    redraw_bar(ctx, memory, c.frame);
    super::mdi_scroll::post_calc(ctx, client_hwnd);
}

// ── Maximized and minimized children ─────────────────────────────────────

/// Before ShowWindow maximizes a minimized child: it is put back where it
/// was before it was minimized, quietly, which is where restoring it
/// from maximized puts it.
pub fn before_maximize(ctx: &ApiContext, hwnd: u32) {
    if client_of_child(ctx, hwnd).is_none() {
        return;
    }
    let mut shared = ctx.shared.borrow_mut();
    let Some(w) = shared.gui.window_mut(hwnd) else { return };
    if !w.minimized {
        return;
    }
    if let Some(rect) = normal_rect(w) {
        (w.x, w.y, w.width, w.height) = (rect.left, rect.top, rect.width(), rect.height());
    }
    w.minimized = false;
}

fn normal_rect(w: &GuestWindow) -> Option<Rect> {
    let prop = |name: &str| w.props.iter().find(|(n, _)| n == name).map(|(_, v)| *v);
    let (pos, size) = (prop("otw_mdi_normal")?, prop("otw_mdi_normal_size")?);
    Some(Rect::sized(hi(pos), lo(pos), hi(size), lo(size)))
}

fn keep_normal_rect(w: &mut GuestWindow, rect: Rect) {
    w.props.retain(|(n, _)| n != "otw_mdi_normal" && n != "otw_mdi_normal_size");
    w.props.push(("otw_mdi_normal".into(), make_long(rect.top, rect.left)));
    w.props.push(("otw_mdi_normal_size".into(), make_long(rect.height(), rect.width())));
}

/// ShowWindow maximized an MDI child: any other maximized child is
/// restored, it loses WS_SYSMENU, its buttons join the frame's menu bar
/// and the frame's title names it.
pub fn maximized(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32) {
    let Some(client_hwnd) = client_of_child(ctx, hwnd) else { return };
    let others: Vec<u32> = children(ctx, client_hwnd).into_iter().filter(|&w| w != hwnd && shape(ctx, w).maximized).collect();
    for other in others {
        restore_quietly(ctx, memory, other);
    }
    {
        let mut shared = ctx.shared.borrow_mut();
        if let Some(w) = shared.gui.window_mut(hwnd) {
            if w.style & WS_SYSMENU != 0 {
                w.style &= !WS_SYSMENU;
                w.props.push(("otw_mdi_sysmenu".into(), 1));
                w.nc_dirty = true;
            }
        }
    }
    if client(ctx, client_hwnd).is_some_and(|c| c.active == hwnd) || client(ctx, client_hwnd).is_some_and(|c| c.active == 0) {
        merge(ctx, memory, client_hwnd, hwnd);
    }
}

/// A maximized child that hands its state on is restored without being
/// activated or moved in the z-order (SWP_STATECHANGED | SWP_SHOWWINDOW |
/// SWP_FRAMECHANGED | SWP_NOACTIVATE | SWP_NOZORDER, mdi1057).
fn restore_quietly(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32) {
    let rect = {
        let mut shared = ctx.shared.borrow_mut();
        let Some(w) = shared.gui.window_mut(hwnd) else { return };
        w.maximized = false;
        super::show::restore_rect(w)
    };
    if let Some(r) = rect {
        set_window_pos(ctx, memory, hwnd, 0, r.left, r.top, r.width(), r.height(), SWP_STATECHANGED | 0x40 | SWP_FRAMECHANGED | SWP_NOACTIVATE | SWP_NOZORDER);
    }
    restored(ctx, memory, hwnd);
}

/// ShowWindow restored a maximized MDI child: WS_SYSMENU back, the
/// buttons out of the menu bar, the frame's own title.
pub fn restored(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32) {
    let Some(client_hwnd) = client_of_child(ctx, hwnd) else { return };
    give_back_sysmenu(ctx, hwnd);
    if client(ctx, client_hwnd).is_some_and(|c| c.merged.is_some_and(|(child, _)| child == hwnd)) {
        unmerge(ctx, memory, client_hwnd);
    }
}

fn give_back_sysmenu(ctx: &ApiContext, hwnd: u32) {
    let mut shared = ctx.shared.borrow_mut();
    if let Some(w) = shared.gui.window_mut(hwnd) {
        if w.props.iter().any(|(n, _)| n == "otw_mdi_sysmenu") {
            w.props.retain(|(n, _)| n != "otw_mdi_sysmenu");
            w.style |= WS_SYSMENU;
            w.nc_dirty = true;
        }
    }
}

/// Whether ShowWindow's `cmd` for `hwnd` is an MDI child's minimize or
/// restore from minimized, done here: what ShowWindow returns.
pub fn show(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, cmd: u32) -> Option<bool> {
    let client_hwnd = client_of_child(ctx, hwnd)?;
    let s = shape(ctx, hwnd);
    match cmd {
        2 | 6 | 7 if !s.minimized => {
            minimize(ctx, memory, client_hwnd, hwnd, cmd == 6);
            Some(s.visible)
        }
        1 | 9 if s.minimized => {
            if send(ctx, memory, hwnd, WM_QUERYOPEN, 0, 0) == 0 {
                return Some(s.visible);
            }
            let rect = {
                let mut shared = ctx.shared.borrow_mut();
                let w = shared.gui.window_mut(hwnd)?;
                w.minimized = false;
                w.style &= !WS_MINIMIZE;
                normal_rect(w)
            };
            let rect = rect.unwrap_or(Rect::sized(0, 0, 200, 100));
            set_window_pos(ctx, memory, hwnd, 0, rect.left, rect.top, rect.width(), rect.height(), SWP_STATECHANGED | SWP_NOCOPYBITS | SWP_FRAMECHANGED);
            Some(s.visible)
        }
        _ => None,
    }
}

/// Minimize a child: to the first free place at the MDICLIENT's bottom.
/// The focus in it goes to the MDICLIENT (which hands it to the active
/// child); SW_MINIMIZE (`activate_next`) activates the topmost child that
/// is not minimized, the others do when it was the active one.
fn minimize(ctx: &ApiContext, memory: &mut dyn GuestMemory, client_hwnd: u32, hwnd: u32, activate_next: bool) {
    let s = shape(ctx, hwnd);
    if s.maximized {
        // (Its place before it was maximized is the one it comes back to.)
        let normal = ctx.shared.borrow().gui.window(hwnd).and_then(super::show::restore_rect);
        if let Some(w) = ctx.shared.borrow_mut().gui.window_mut(hwnd) {
            w.maximized = false;
            if let Some(rect) = normal {
                keep_normal_rect(w, rect);
            }
        }
        restored(ctx, memory, hwnd);
    } else if let Some(w) = ctx.shared.borrow_mut().gui.window_mut(hwnd) {
        let rect = Rect::sized(w.x, w.y, w.width, w.height);
        keep_normal_rect(w, rect);
    }
    let taken: Vec<(i32, i32)> = {
        let shared = ctx.shared.borrow();
        children(ctx, client_hwnd).iter().filter(|&&w| w != hwnd).filter_map(|&w| shared.gui.window(w)).filter(|w| w.minimized).map(|w| (w.x, w.y)).collect()
    };
    let (x, y) = icon_place(icon_area(ctx, client_hwnd), &taken);
    if let Some(w) = ctx.shared.borrow_mut().gui.window_mut(hwnd) {
        w.minimized = true;
    }
    // (To the bottom of the z-order: flags 8170, without SWP_NOZORDER,
    // mdi1057; the icon last in the order after, mdi1557 round w.)
    set_window_pos(ctx, memory, hwnd, 1, x, y, ICON_SIZE.0, ICON_SIZE.1, SWP_STATECHANGED | SWP_NOCOPYBITS | 0x40 | SWP_FRAMECHANGED | SWP_NOACTIVATE);
    let focused = {
        let shared = ctx.shared.borrow();
        let mut at = shared.gui.focus_hwnd;
        while at != 0 && at != hwnd {
            at = shared.gui.window(at).map_or(0, |w| if w.style & WS_CHILD != 0 { w.parent } else { 0 });
        }
        at == hwnd && hwnd != 0
    };
    if focused {
        set_focus(ctx, memory, client_hwnd);
    }
    if activate_next || client(ctx, client_hwnd).is_some_and(|c| c.active == hwnd) {
        let next = z_order(ctx, client_hwnd).into_iter().find(|&w| {
            let s = shape(ctx, w);
            w != hwnd && s.visible && !s.minimized && !s.disabled
        });
        if let Some(next) = next {
            bring_to_top(ctx, memory, next);
        }
    }
}

/// The `k`-th place of an icon at the bottom of a client area `area`:
/// left to right, then the rows above.
pub fn icon_slot(k: usize, area: (i32, i32)) -> (i32, i32) {
    let per_row = (area.0 / ICON_SIZE.0).max(1) as usize;
    ((k % per_row) as i32 * ICON_SIZE.0, area.1 - ICON_SIZE.1 * (1 + (k / per_row) as i32))
}

/// The first icon place none of `taken` is at.
fn icon_place(area: (i32, i32), taken: &[(i32, i32)]) -> (i32, i32) {
    (0..).map(|k| icon_slot(k, area)).find(|place| !taken.contains(place)).unwrap_or((0, 0))
}

// ── Arranging ────────────────────────────────────────────────────────────

/// WM_MDIICONARRANGE: the minimized children in a row at the bottom, from
/// the bottom of the z-order (where minimizing puts them, the one
/// minimized last first: mdi1057). The top of the icons' rows (the area's
/// height with none).
pub(super) fn arrange_icons(ctx: &ApiContext, memory: &mut dyn GuestMemory, client_hwnd: u32) -> i32 {
    let area = icon_area(ctx, client_hwnd);
    let icons: Vec<u32> = z_order(ctx, client_hwnd).into_iter().rev().filter(|&w| {
        let s = shape(ctx, w);
        s.minimized && s.visible
    }).collect();
    let mut top = area.1;
    for (k, icon) in icons.into_iter().enumerate() {
        let (x, y) = icon_slot(k, area);
        top = top.min(y);
        set_window_pos(ctx, memory, icon, 0, x, y, ICON_SIZE.0, ICON_SIZE.1, ARRANGED);
    }
    top
}

/// Where WM_MDITILE puts `count` children in an area `width` x `height`:
/// in columns (rows with MDITILE_HORIZONTAL) of as many as the square
/// root says, the last column taking the rest.
pub fn tile_rects(count: usize, how: u32, width: i32, height: i32) -> Vec<Rect> {
    if count == 0 {
        return Vec::new();
    }
    let mut rows = (count as f64).sqrt() as usize;
    let mut columns = count / rows;
    if how & MDITILE_HORIZONTAL != 0 {
        core::mem::swap(&mut rows, &mut columns);
    }
    let xsize = width / columns as i32;
    let mut out = Vec::with_capacity(count);
    let mut x = 0;
    for c in 1..=columns {
        if out.len() == count {
            break;
        }
        let in_column = if c == columns { count - out.len() } else { rows };
        let ysize = height / in_column as i32;
        let mut y = 0;
        for _ in 0..in_column {
            if out.len() == count {
                break;
            }
            out.push(Rect::sized(x, y, xsize, ysize));
            y += ysize;
        }
        x += xsize;
    }
    out
}

pub(super) fn restore_maximized(ctx: &ApiContext, memory: &mut dyn GuestMemory, client_hwnd: u32) {
    let maximized: Vec<u32> = children(ctx, client_hwnd).into_iter().filter(|&w| shape(ctx, w).maximized).collect();
    for w in maximized {
        show_window(ctx, memory, w, 9);
    }
}

// ── Menus and titles ─────────────────────────────────────────────────────

/// The Window menu's items for the children: a separator, "&1 Title" and
/// on (the active one checked), "&More Windows..." past nine.
pub fn list_items(ctx: &ApiContext, client_hwnd: u32) -> Vec<MenuItem> {
    let Some(c) = client(ctx, client_hwnd) else { return Vec::new() };
    let shared = ctx.shared.borrow();
    let kids: Vec<&GuestWindow> = {
        // (Hidden ones too, disabled ones not, their items numbered in
        // turn: mdi1557 round x.)
        let mut kids: Vec<&GuestWindow> = shared.gui.windows.iter().filter(|w| w.parent == client_hwnd && w.style & WS_CHILD != 0 && w.ex_style & WS_EX_MDICHILD != 0 && !w.disabled).collect();
        kids.sort_by_key(|w| w.id);
        kids
    };
    if kids.is_empty() {
        return Vec::new();
    }
    let mut items = vec![MenuItem { flags: MF_SEPARATOR | MF_GRAYED_DISABLED, ..Default::default() }];
    for (index, w) in kids.iter().take(LISTED).enumerate() {
        let text = format!("&{} {}", index + 1, w.title);
        items.push(MenuItem { flags: if w.hwnd == c.active { MF_CHECKED } else { 0 }, id: c.first_id + index as u32, text: text.encode_utf16().collect(), ..Default::default() });
    }
    if kids.len() > LISTED {
        items.push(MenuItem { flags: 0, id: c.first_id + LISTED as u32, text: "&More Windows...".encode_utf16().collect(), ..Default::default() });
    }
    items
}

/// WM_MDIREFRESHMENU's list: the items added before taken out of the
/// menu they went to, the list put at the end of the Window menu.
fn refresh_menu(ctx: &ApiContext, client_hwnd: u32) {
    let Some(c) = client(ctx, client_hwnd) else { return };
    let items = list_items(ctx, client_hwnd);
    let count = items.len();
    {
        let mut shared = ctx.shared.borrow_mut();
        let (old_menu, old_count) = c.listed_in;
        if let Some(menu) = shared.gui.menus.get_mut(&old_menu) {
            let keep = menu.items.len().saturating_sub(old_count);
            menu.items.truncate(keep);
        }
        if let Some(menu) = shared.gui.menus.get_mut(&c.window_menu) {
            menu.items.extend(items);
        }
        shared.gui.mark_dirty();
    }
    let listed = if c.window_menu != 0 && ctx.shared.borrow().gui.menus.contains_key(&c.window_menu) { count } else { 0 };
    update(ctx, client_hwnd, |c| c.listed_in = (c.window_menu, listed));
}

/// An activation's change to the list: its items kept, the one with the
/// active child's id named after it (a child past the ninth takes the
/// ninth's id) and the only one checked. A disabled child listed before
/// stays listed (mdi1557 round w), and the items of a list that
/// WM_MDIREFRESHMENU made without a disabled one stay as they are
/// (round x).
fn relabel_menu(ctx: &ApiContext, client_hwnd: u32) {
    let Some(c) = client(ctx, client_hwnd) else { return };
    let (menu, count) = c.listed_in;
    if count == 0 || menu != c.window_menu {
        refresh_menu(ctx, client_hwnd);
        return;
    }
    let active = {
        let shared = ctx.shared.borrow();
        shared.gui.window(c.active).map(|w| (w.id, w.title.clone()))
    };
    let mut shared = ctx.shared.borrow_mut();
    let Some(record) = shared.gui.menus.get_mut(&menu) else { return };
    let from = record.items.len().saturating_sub(count);
    for item in &mut record.items[from..] {
        if item.flags & (MF_SEPARATOR | MF_POPUP) != 0 || item.id < c.first_id || item.id >= c.first_id + LISTED as u32 {
            continue;
        }
        match &active {
            Some((id, title)) if *id == item.id => {
                item.text = format!("&{} {}", item.id - c.first_id + 1, title).encode_utf16().collect();
                item.flags |= MF_CHECKED;
            }
            _ => item.flags &= !MF_CHECKED,
        }
    }
    shared.gui.mark_dirty();
}

fn frame_menu(ctx: &ApiContext, frame: u32) -> u32 {
    ctx.shared.borrow().gui.window(frame).map_or(0, |w| w.menu)
}

/// The frame's title while `child` is maximized: "Frame - [Child]".
pub fn merged_title(frame: &str, child: &str) -> String {
    format!("{frame} - [{child}]")
}

/// Set a window's title without telling it (the frame's while a child
/// is maximized).
fn set_title_quietly(ctx: &ApiContext, hwnd: u32, title: String) {
    let mut shared = ctx.shared.borrow_mut();
    if let Some(window) = shared.gui.window_mut(hwnd) {
        window.title = title;
        window.nc_dirty = true;
        if window.style & WS_CHILD == 0 {
            crate::win32::kobj::with(|k| k.set_top_level_title(hwnd, &window.title));
        }
    }
    shared.gui.mark_dirty();
}

fn title_of(ctx: &ApiContext, hwnd: u32) -> String {
    ctx.shared.borrow().gui.window(hwnd).map(|w| w.title.clone()).unwrap_or_default()
}

/// Lay the frame's bar out again and draw it (DrawMenuBar).
fn redraw_bar(ctx: &ApiContext, memory: &mut dyn GuestMemory, frame: u32) {
    if let Some(w) = ctx.shared.borrow_mut().gui.window_mut(frame) {
        w.nc_dirty = true;
    }
    crate::win32::dlls::registry::menu().draw_menu_bar(ctx, &mut *memory, frame);
}

/// The maximized `child`'s system menu first in the frame's menu bar,
/// its minimize, restore and close buttons last; the frame's title.
fn merge(ctx: &ApiContext, memory: &mut dyn GuestMemory, client_hwnd: u32, child: u32) {
    let Some(c) = client(ctx, client_hwnd) else { return };
    if c.merged.is_some_and(|(merged, _)| merged == child) {
        return;
    }
    if c.merged.is_some() {
        unmerge(ctx, memory, client_hwnd);
    }
    let bar = frame_menu(ctx, c.frame);
    let sys = crate::win32::dlls::registry::menu().sys_menu(ctx, child);
    {
        let mut shared = ctx.shared.borrow_mut();
        if let Some(menu) = shared.gui.menus.get_mut(&bar) {
            // (GetMenuItemInfo: the system menu's bitmap HBMMENU_SYSTEM and
            // the child its data; the buttons HBMMENU_MBAR_MINIMIZE,
            // _RESTORE and _CLOSE, mdi1057.)
            menu.items.insert(0, MenuItem { flags: MF_POPUP, id: 0, text: Vec::new(), submenu: sys, bitmap: HBMMENU_SYSTEM, data: child as u64, measured: None });
            for (id, bitmap) in [(SC_MINIMIZE, HBMMENU_MBAR_MINIMIZE), (SC_RESTORE, HBMMENU_MBAR_RESTORE), (SC_CLOSE, HBMMENU_MBAR_CLOSE)] {
                menu.items.push(MenuItem { flags: MF_BUTTON, id, text: Vec::new(), submenu: 0, bitmap, data: 0, measured: None });
            }
        }
    }
    let own = c.frame_title.clone().unwrap_or_else(|| title_of(ctx, c.frame));
    set_title_quietly(ctx, c.frame, merged_title(&own, &title_of(ctx, child)));
    update(ctx, client_hwnd, |c| {
        c.merged = Some((child, bar));
        c.frame_title = Some(own);
    });
    redraw_bar(ctx, memory, c.frame);
}

/// The merged items out of the bar they went to; the frame's own title.
fn unmerge(ctx: &ApiContext, memory: &mut dyn GuestMemory, client_hwnd: u32) {
    let Some(c) = client(ctx, client_hwnd) else { return };
    if let Some((_, bar)) = c.merged {
        let mut shared = ctx.shared.borrow_mut();
        if let Some(menu) = shared.gui.menus.get_mut(&bar) {
            unmerge_items(menu);
        }
    }
    if let Some(own) = c.frame_title.clone() {
        set_title_quietly(ctx, c.frame, own);
    }
    update(ctx, client_hwnd, |c| {
        c.merged = None;
        c.frame_title = None;
    });
    redraw_bar(ctx, memory, c.frame);
}

fn unmerge_items(menu: &mut GuestMenu) {
    if menu.items.first().is_some_and(|item| item.flags & MF_POPUP != 0 && item.text.is_empty()) {
        menu.items.remove(0);
    }
    while menu.items.last().is_some_and(|item| item.flags == MF_BUTTON && item.text.is_empty()) {
        menu.items.pop();
    }
}

/// What the frame's menu bar shows of a maximized child: for each item
/// of `hwnd`'s bar, the merged system menu (the child's icon) or a
/// button's glyph.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BarGlyph {
    SystemMenu,
    Button(u8),
}

/// The glyph of the bar item `item` of the frame `frame`, if it is one
/// of a maximized child's.
pub fn bar_glyph(shared: &SharedState, frame: u32, item: &MenuItem) -> Option<BarGlyph> {
    let mdi = shared.ext.find::<Mdi>()?;
    let c = mdi.clients.iter().find(|c| c.frame == frame && c.merged.is_some())?;
    let (child, _) = c.merged?;
    if !item.text.is_empty() {
        return None;
    }
    if item.flags & MF_POPUP != 0 {
        let sys = shared.gui.window(child)?.props.iter().find(|(k, _)| k == "otw_sysmenu").map(|(_, v)| *v)?;
        return (item.submenu == sys).then_some(BarGlyph::SystemMenu);
    }
    (item.flags == MF_BUTTON).then_some(match item.id {
        SC_MINIMIZE => BarGlyph::Button(crate::win32::theme::GLYPH_MINIMIZE),
        SC_RESTORE => BarGlyph::Button(crate::win32::theme::GLYPH_RESTORE),
        _ => BarGlyph::Button(crate::win32::theme::GLYPH_CLOSE),
    })
}

/// How wide a maximized child's item is in the frame's menu bar: a
/// button SM_CXMENUSIZE, the system menu its small icon and a margin.
pub fn glyph_width(glyph: BarGlyph) -> i32 {
    match glyph {
        BarGlyph::Button(_) => MENU_BUTTON,
        BarGlyph::SystemMenu => 16 + 6,
    }
}

/// The maximized child whose items are in `frame`'s menu bar.
pub fn merged_child(shared: &SharedState, frame: u32) -> Option<u32> {
    shared.ext.find::<Mdi>()?.clients.iter().find(|c| c.frame == frame)?.merged.map(|(child, _)| child)
}

/// Whether an MDI child's caption shows active: it is the active child
/// and the frame the active window. None: not an MDI child.
pub fn caption_active(shared: &SharedState, window: &GuestWindow) -> Option<bool> {
    if window.ex_style & WS_EX_MDICHILD == 0 || window.style & WS_CHILD == 0 {
        return None;
    }
    let c = shared.ext.find::<Mdi>()?.clients.iter().find(|c| c.hwnd == window.parent)?;
    let top = shared.gui.top_level_for(c.frame).unwrap_or(c.frame);
    Some(c.active == window.hwnd && shared.gui.active_hwnd == top)
}

/// WM_MDISETMENU: the frame's menu bar `bar` (0: kept), the children
/// listed in `window_menu` (0: kept). The bar it had.
fn set_menu(ctx: &ApiContext, memory: &mut dyn GuestMemory, client_hwnd: u32, bar: u32, window_menu: u32) -> u32 {
    let Some(c) = client(ctx, client_hwnd) else { return 0 };
    let old = frame_menu(ctx, c.frame);
    let merged = c.merged.map(|(child, _)| child);
    if bar != 0 && bar != old {
        if merged.is_some() {
            unmerge(ctx, memory, client_hwnd);
        }
        let insets = {
            let mut shared = ctx.shared.borrow_mut();
            shared.gui.window_mut(c.frame).map(|w| {
                let insets = nc_insets(w);
                w.menu = bar;
                insets
            })
        };
        set_window_pos_framed(ctx, memory, c.frame, 0, (0, 0, 0, 0), SWP_NOSIZE | SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED, insets);
        if let Some(child) = merged {
            merge(ctx, memory, client_hwnd, child);
        }
    }
    if window_menu != 0 {
        update(ctx, client_hwnd, |c| c.window_menu = window_menu);
    }
    refresh_menu(ctx, client_hwnd);
    old
}

// ── The window procedures ────────────────────────────────────────────────

/// The MDICLIENT class's window procedure.
pub fn client_proc(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, msg: u32, wparam: u32, lparam: u32) -> u32 {
    if msg == WM_CREATE {
        // CREATESTRUCT's lpCreateParams: the CLIENTCREATESTRUCT, whole (a
        // 64-bit program's may be above 4 GiB, #2063).
        let ccs = if lparam != 0 { View::new(memory, &crate::win32::x64::CREATESTRUCT, lparam).get(memory, 0) } else { 0 };
        let (window_menu, first_id) = if ccs != 0 {
            let view = View::new_at(memory, &CLIENTCREATESTRUCT, ccs);
            (view.get32(memory, 0), view.get32(memory, 1))
        } else {
            (0, 0)
        };
        let frame = ctx.shared.borrow().gui.window(hwnd).map_or(0, |w| w.parent);
        let mut mdi = state(ctx);
        mdi.clients.retain(|c| c.hwnd != hwnd);
        mdi.clients.push(Client { hwnd, frame, window_menu, first_id, ..Default::default() });
        drop(mdi);
        super::mdi_scroll::created(ctx, hwnd);
        return def_window_proc(ctx, memory, hwnd, msg, wparam, lparam);
    }
    if client(ctx, hwnd).is_none() {
        return def_window_proc(ctx, memory, hwnd, msg, wparam, lparam);
    }
    if let Some(answer) = super::mdi_keys::client_message(ctx, memory, hwnd, msg, wparam, lparam) {
        return answer;
    }
    match msg {
        WM_NCDESTROY => {
            state(ctx).clients.retain(|c| c.hwnd != hwnd);
            super::mdi_scroll::forget(ctx, hwnd);
            def_window_proc(ctx, memory, hwnd, msg, wparam, lparam)
        }
        // (Its scroll bars, #1555.)
        super::mdi_scroll::WM_MDICALCCHILDSCROLL => {
            super::mdi_scroll::calc(ctx, memory, hwnd);
            0
        }
        WM_HSCROLL | WM_VSCROLL => super::mdi_scroll::scroll(ctx, memory, hwnd, msg == WM_VSCROLL, wparam),
        WM_MDICREATE => {
            // (The MDICREATESTRUCT whole, as the sender's call gives it: a
            // 64-bit program's may be above 4 GiB, and it is the child's
            // lpCreateParams, #2076.)
            let lparam = crate::win32::x64::relayed_params(ctx, msg, wparam, lparam).1;
            if lparam == 0 {
                return 0;
            }
            let view = View::new_at(memory, &MDICREATESTRUCT, lparam);
            let field = |memory: &mut dyn GuestMemory, i: usize| view.get32(memory, i);
            let made = Made {
                // (The names whole, #2063.)
                class_va: view.get(memory, 0),
                title_va: view.get(memory, 1),
                instance: field(memory, 2),
                x: field(memory, 3) as i32,
                y: field(memory, 4) as i32,
                cx: field(memory, 5) as i32,
                cy: field(memory, 6) as i32,
                style: field(memory, 7),
                ex_style: 0,
                create_params: lparam,
                wide: core::mem::take(&mut ctx.shared.borrow_mut().gui.creating_wide),
            };
            create_child(ctx, memory, hwnd, made)
        }
        WM_MDIDESTROY => {
            destroy_child(ctx, memory, hwnd, wparam);
            0
        }
        WM_MDIACTIVATE => {
            // (The active child again: nothing, mdi1057.)
            if client_of_child(ctx, wparam) == Some(hwnd) && client(ctx, hwnd).is_some_and(|c| c.active != wparam) {
                bring_to_top(ctx, memory, wparam);
            }
            0
        }
        WM_MDIGETACTIVE => {
            let active = client(ctx, hwnd).map_or(0, |c| c.active);
            // (The BOOL whole, #2076.)
            let lparam = crate::win32::x64::relayed_params(ctx, msg, wparam, lparam).1;
            if lparam != 0 {
                let _ = memory.write_u32_at(lparam, (active != 0 && shape(ctx, active).maximized) as u32);
            }
            active
        }
        WM_MDINEXT => {
            next(ctx, memory, hwnd, wparam, lparam != 0);
            0
        }
        WM_MDIMAXIMIZE => {
            if client_of_child(ctx, wparam) == Some(hwnd) {
                show_window(ctx, memory, wparam, 3);
            }
            0
        }
        WM_MDIRESTORE => {
            let s = shape(ctx, wparam);
            if client_of_child(ctx, wparam) == Some(hwnd) && (s.maximized || s.minimized) {
                show_window(ctx, memory, wparam, 9);
            }
            0
        }
        // (TileWindows and CascadeWindows of the MDICLIENT, #1558.)
        WM_MDITILE => super::arrange::tile(ctx, memory, hwnd, wparam, None, None),
        WM_MDICASCADE => super::arrange::cascade(ctx, memory, hwnd, wparam, None, None),
        WM_MDIICONARRANGE => {
            arrange_icons(ctx, memory, hwnd);
            // (Sent, wParam 1: mdi1557 round s.)
            send(ctx, memory, hwnd, super::mdi_scroll::WM_MDICALCCHILDSCROLL, 1, 0);
            0
        }
        WM_MDISETMENU => set_menu(ctx, memory, hwnd, wparam, lparam),
        WM_MDIREFRESHMENU => {
            refresh_menu(ctx, hwnd);
            client(ctx, hwnd).map_or(0, |c| frame_menu(ctx, c.frame))
        }
        WM_NCACTIVATE => {
            let active = client(ctx, hwnd).map_or(0, |c| c.active);
            if active != 0 && is_window(ctx, active) {
                send(ctx, memory, active, WM_NCACTIVATE, wparam, lparam);
            }
            def_window_proc(ctx, memory, hwnd, msg, wparam, lparam)
        }
        WM_SETFOCUS => {
            let active = client(ctx, hwnd).map_or(0, |c| c.active);
            // (Also an icon, mdi1057.)
            if active != 0 && is_window(ctx, active) {
                set_focus(ctx, memory, active);
            }
            0
        }
        WM_SIZE => {
            let result = def_window_proc(ctx, memory, hwnd, msg, wparam, lparam);
            // (A maximized child fills it still.)
            let maximized = children(ctx, hwnd).into_iter().find(|&w| shape(ctx, w).maximized);
            if let Some(child) = maximized {
                let (cw, ch) = (lo(lparam), hi(lparam));
                let (l, t, r, b) = ctx.shared.borrow().gui.window(child).map_or((0, 0, 0, 0), nc_insets);
                set_window_pos(ctx, memory, child, 0, -l, -t, cw + l + r, ch + t + b, SWP_NOZORDER | SWP_NOACTIVATE);
            }
            super::mdi_scroll::post_calc(ctx, hwnd);
            result
        }
        WM_PARENTNOTIFY if matches!(wparam & 0xFFFF, WM_LBUTTONDOWN | WM_RBUTTONDOWN | 0x0207) => {
            // A press in a child that is not the active one activates it.
            let (x, y) = (lo(lparam), hi(lparam));
            let hit = {
                let shared = ctx.shared.borrow();
                z_order(ctx, hwnd).into_iter().find(|&w| shared.gui.window(w).is_some_and(|w| w.visible && Rect::sized(w.x, w.y, w.width, w.height).contains(x, y)))
            };
            if let Some(child) = hit.filter(|&child| client(ctx, hwnd).is_some_and(|c| c.active != child)) {
                bring_to_top(ctx, memory, child);
            }
            0
        }
        _ => def_window_proc(ctx, memory, hwnd, msg, wparam, lparam),
    }
}

/// DefMDIChildProc.
pub fn child_proc(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, msg: u32, wparam: u32, lparam: u32) -> u32 {
    let Some(client_hwnd) = client_of_child(ctx, hwnd) else {
        return def_window_proc(ctx, memory, hwnd, msg, wparam, lparam);
    };
    if let Some(answer) = super::mdi_keys::child_message(ctx, memory, hwnd, client_hwnd, msg, wparam, lparam) {
        return answer;
    }
    match msg {
        WM_CHILDACTIVATE => {
            activate_child(ctx, memory, client_hwnd, hwnd);
            0
        }
        WM_SETFOCUS => {
            if client(ctx, client_hwnd).is_some_and(|c| c.active != hwnd) {
                activate_child(ctx, memory, client_hwnd, hwnd);
            }
            def_window_proc(ctx, memory, hwnd, msg, wparam, lparam)
        }
        WM_CLOSE => {
            send(ctx, memory, client_hwnd, WM_MDIDESTROY, hwnd, 0);
            0
        }
        WM_WINDOWPOSCHANGED => {
            // (Moved, sized or shown: the MDICLIENT's bars are worked out
            // again, #1555.)
            // (The WINDOWPOS whole: a 64-bit program sending it its own
            // may have it above 4 GiB, Round 20 of #2028.)
            let pos = crate::win32::x64::relayed_params(ctx, msg, wparam, lparam).1;
            if pos != 0 {
                let flags = View::new_at(memory, &crate::win32::x64::WINDOWPOS, pos).get32(memory, 6);
                super::mdi_scroll::child_placed(ctx, client_hwnd, flags);
            }
            def_window_proc(ctx, memory, hwnd, msg, wparam, lparam)
        }
        WM_SETTEXT => {
            let result = def_window_proc(ctx, memory, hwnd, msg, wparam, lparam);
            refresh_menu(ctx, client_hwnd);
            let c = client(ctx, client_hwnd);
            if let Some(c) = c.filter(|c| c.merged.is_some_and(|(child, _)| child == hwnd)) {
                let own = c.frame_title.unwrap_or_default();
                set_title_quietly(ctx, c.frame, merged_title(&own, &title_of(ctx, hwnd)));
            }
            result
        }
        WM_GETMINMAXINFO => {
            // The client area with the frame and caption outside it.
            let (insets, (cw, ch)) = {
                let shared = ctx.shared.borrow();
                let insets = shared.gui.window(hwnd).map_or((0, 0, 0, 0), nc_insets);
                (insets, shared.gui.window(client_hwnd).map_or((0, 0), client_size))
            };
            // (The MINMAXINFO whole: a 64-bit program's may be above
            // 4 GiB, #2082.)
            let mmi = crate::win32::x64::relayed_params(ctx, msg, wparam, lparam).1;
            if mmi != 0 {
                let (l, t, r, b) = insets;
                for (at, value) in [(8, cw + l + r), (12, ch + t + b), (16, -l), (20, -t)] {
                    let _ = crate::win32::GuestMemoryAt::write_u32_at(memory, mmi + at, value as u32);
                }
            }
            0
        }
        WM_SYSCOMMAND => match wparam & 0xFFF0 {
            SC_NEXTWINDOW => {
                send(ctx, memory, client_hwnd, WM_MDINEXT, hwnd, 0);
                0
            }
            SC_PREVWINDOW => {
                send(ctx, memory, client_hwnd, WM_MDINEXT, hwnd, 1);
                0
            }
            _ => def_window_proc(ctx, memory, hwnd, msg, wparam, lparam),
        },
        _ => def_window_proc(ctx, memory, hwnd, msg, wparam, lparam),
    }
}

/// DefFrameProc(hwnd, hwndMDIClient, ...).
pub fn frame_proc(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, client_hwnd: u32, msg: u32, wparam: u32, lparam: u32) -> u32 {
    let Some(c) = client(ctx, client_hwnd).filter(|_| client_hwnd != 0) else {
        return def_window_proc(ctx, memory, hwnd, msg, wparam, lparam);
    };
    if let Some(answer) = super::mdi_keys::frame_message(ctx, memory, hwnd, client_hwnd, msg, wparam, lparam) {
        return answer;
    }
    match msg {
        WM_COMMAND => {
            let id = wparam & 0xFFFF;
            let kids = children(ctx, client_hwnd);
            let listed = kids.iter().filter(|&&w| !shape(ctx, w).disabled).count();
            // ("More Windows...": its dialog, #1554.)
            if listed > LISTED && id == c.first_id + LISTED as u32 {
                crate::win32::dlls::registry::mdi_more_windows(ctx, &mut *memory, hwnd, client_hwnd);
                return 0;
            }
            let child = {
                let shared = ctx.shared.borrow();
                kids.iter().copied().find(|&w| shared.gui.window(w).is_some_and(|w| w.id == id))
            };
            if let Some(child) = child.filter(|_| id >= c.first_id && id < c.first_id + LISTED as u32) {
                send(ctx, memory, client_hwnd, WM_MDIACTIVATE, child, 0);
                return 0;
            }
            if id >= 0xF000 && c.active != 0 && shape(ctx, c.active).maximized {
                send(ctx, memory, c.active, WM_SYSCOMMAND, wparam, lparam);
                return 0;
            }
            def_window_proc(ctx, memory, hwnd, msg, wparam, lparam)
        }
        WM_SETTEXT => {
            let result = def_window_proc(ctx, memory, hwnd, msg, wparam, lparam);
            if let Some((child, _)) = c.merged {
                let own = title_of(ctx, hwnd);
                set_title_quietly(ctx, hwnd, merged_title(&own, &title_of(ctx, child)));
                update(ctx, client_hwnd, |c| c.frame_title = Some(own));
            }
            result
        }
        WM_SETFOCUS => {
            set_focus(ctx, memory, client_hwnd);
            0
        }
        WM_SIZE => {
            if wparam != 1 {
                set_window_pos(ctx, memory, client_hwnd, 0, 0, 0, lo(lparam), hi(lparam), SWP_NOZORDER | SWP_NOACTIVATE);
            }
            0
        }
        WM_NCACTIVATE => {
            send(ctx, memory, client_hwnd, WM_NCACTIVATE, wparam, lparam);
            def_window_proc(ctx, memory, hwnd, msg, wparam, lparam)
        }
        _ => def_window_proc(ctx, memory, hwnd, msg, wparam, lparam),
    }
}

/// TranslateMDISysAccel(client, MSG*): Ctrl+F6 and Ctrl+Tab (with Shift
/// the previous child), Ctrl+F4 to the active child as WM_SYSCOMMAND
/// SC_NEXTWINDOW, SC_PREVWINDOW and SC_CLOSE (lParam the key), on
/// WM_KEYDOWN and WM_SYSKEYDOWN. Whether it was one.
pub fn translate_sys_accel(ctx: &ApiContext, memory: &mut dyn GuestMemory, client_hwnd: u32, msg_va: u64) -> u32 {
    let Some(c) = client(ctx, client_hwnd) else { return 0 };
    // (The MSG at its whole address: a 64-bit program's may be above
    // 4 GiB, #2028.)
    let message = read_message_at(memory, msg_va);
    if !matches!(message.message, WM_KEYDOWN | WM_SYSKEYDOWN) || c.active == 0 || shape(ctx, c.active).disabled {
        return 0;
    }
    let (shift, control) = {
        let shared = ctx.shared.borrow();
        (shared.gui.keys[0x10] & 0x80 != 0, shared.gui.keys[0x11] & 0x80 != 0)
    };
    if !control {
        return 0;
    }
    let (command, key) = match message.wparam {
        0x75 | 0x09 => (if shift { SC_PREVWINDOW } else { SC_NEXTWINDOW }, message.wparam),
        0x73 => (SC_CLOSE, message.wparam),
        _ => return 0,
    };
    send(ctx, memory, c.active, WM_SYSCOMMAND, command, key);
    1
}
