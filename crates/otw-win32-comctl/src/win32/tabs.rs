//! The tab control (`SysTabControl32`), a property sheet's too (#732): a row of
//! tabs along the top, each with a label, an image index and an
//! application value. Owner-drawn tab controls (`TCS_OWNERDRAWFIXED`) have
//! their parent draw each tab through WM_DRAWITEM; the others are drawn
//! here. Selecting a tab with the mouse sends TCN_SELCHANGING and
//! TCN_SELCHANGE. TCITEM is read in the process's layout.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::win32::{
    gdi::{self, sys_color},
    gfx::Rect,
    unicode, user,
    x64::{Layout, View, F},
    ApiContext, GuestMemory,
};

/// TCITEM: mask, dwState, dwStateMask, pszText, cchTextMax, iImage, lParam.
const TCITEM: Layout = Layout::new(&[F::D, F::D, F::D, F::P, F::D, F::D, F::P]);

const TCIF_TEXT: u32 = 0x1;
const TCIF_IMAGE: u32 = 0x2;
const TCIF_PARAM: u32 = 0x8;
const TCIF_STATE: u32 = 0x10;

const TCS_FIXEDWIDTH: u32 = 0x0400;
const TCS_OWNERDRAWFIXED: u32 = 0x2000;

const TCN_SELCHANGE: u32 = -551i32 as u32;
const TCN_SELCHANGING: u32 = -552i32 as u32;
const WM_NOTIFY: u32 = 0x004E;
const WM_LBUTTONDOWN: u32 = 0x0201;

/// Space either side of a label, and the default tab height.
const PADDING: i32 = 6;
const TAB_HEIGHT: i32 = 20;

#[derive(Clone, Debug, Default)]
struct Tab {
    /// The label, as UTF-16 (a W program's names whole, #708).
    text: Vec<u16>,
    image: i32,
    lparam: u64,
    state: u32,
}

#[derive(Clone, Debug)]
pub struct Tabs {
    tabs: Vec<Tab>,
    current: i32,
    focus: i32,
    image_list: u32,
    /// TCM_SETITEMSIZE: width (fixed-width tabs) and height.
    item_size: (i32, i32),
    min_width: i32,
    extended: u32,
    /// TCM_SETPADDING: space either side of a label (and above it).
    padding: (i32, i32),
}

impl Default for Tabs {
    fn default() -> Self {
        Self { tabs: Vec::new(), current: -1, focus: -1, image_list: 0, item_size: (0, 0), min_width: 0, extended: 0, padding: (PADDING, 3) }
    }
}

fn with_tabs<R>(ctx: &ApiContext, hwnd: u32, f: impl FnOnce(&mut Tabs) -> R) -> R {
    let mut shared = ctx.shared.borrow_mut();
    f(shared.gui.ext.get_mut::<crate::win32::comctl32::Controls>().tab_controls.entry(hwnd).or_default())
}

fn style(ctx: &ApiContext, hwnd: u32) -> u32 {
    ctx.shared.borrow().gui.window(hwnd).map(|w| w.style).unwrap_or(0)
}

fn tab_height(tabs: &Tabs) -> i32 {
    if tabs.item_size.1 > 0 { tabs.item_size.1 } else { TAB_HEIGHT }
}

/// Each tab's rectangle, left to right along the top: the label in the
/// control's font, the padding either side, and the image.
fn rects(ctx: &ApiContext, hwnd: u32, tabs: &Tabs) -> Vec<Rect> {
    let style = style(ctx, hwnd);
    let shared = ctx.shared.borrow();
    let font = shared.gui.window(hwnd).map(|w| w.font).unwrap_or(0);
    // A label is as wide as GetTextExtentPoint32W measures it in the
    // control's font (TrueType, or the bitmap face with what it lacks
    // linked); comctl32 version 6 draws it with DrawText and sizes the
    // tab by DT_CALCRECT's width, a kerned line's (#866: LABELS guest,
    // run 50367668728: "AVATAR To office" in DejaVu Sans 16, a tab 148
    // wide in version 5 and 140 in version 6, the padding 12 in both).
    let draw_text = shared.uxtheme.themed;
    let label_width = |text: &[u16]| match draw_text.then(|| crate::win32::gdi::font_draw_text_width(ctx, font, text)).flatten() {
        Some(width) => width,
        None => crate::win32::ttfont::font_text_width(ctx, font, text),
    };
    let height = tab_height(tabs);
    let icon_width = shared.ext.get::<crate::win32::commctrl::ImageLists>().get(&tabs.image_list).map_or(16, |list| list.width);
    let mut x = 2;
    tabs.tabs
        .iter()
        .map(|tab| {
            let width = if style & TCS_FIXEDWIDTH != 0 && tabs.item_size.0 > 0 {
                tabs.item_size.0
            } else {
                // An image takes its width and one more padding (the
                // label's padding either side, and between image and label).
                let image = if tabs.image_list != 0 && tab.image >= 0 { icon_width + tabs.padding.0 } else { 0 };
                (label_width(&tab.text) + 2 * tabs.padding.0 + image).max(tabs.min_width.max(0))
            };
            let rect = Rect::new(x, 2, x + width, 2 + height);
            x += width;
            rect
        })
        .collect()
}

fn read_text(memory: &mut dyn GuestMemory, va: u32, wide: bool) -> Vec<u16> {
    if va == 0 || va == u32::MAX {
        return Vec::new();
    }
    if wide {
        unicode::read_wstr(memory, va)
    } else {
        unicode::ansi_to_wide(&crate::win32::read_cstr(memory, va))
    }
}

fn apply(memory: &mut dyn GuestMemory, tab: &mut Tab, info: u32, wide: bool) {
    let v = View::new(memory, &TCITEM, info);
    let mask = v.get32(memory, 0);
    if mask & TCIF_TEXT != 0 {
        let text = v.get32(memory, 3);
        tab.text = read_text(memory, text, wide);
    }
    if mask & TCIF_IMAGE != 0 {
        tab.image = v.get32(memory, 5) as i32;
    }
    if mask & TCIF_PARAM != 0 {
        tab.lparam = v.get(memory, 6);
    }
    if mask & TCIF_STATE != 0 {
        let state_mask = v.get32(memory, 2);
        tab.state = (tab.state & !state_mask) | (v.get32(memory, 1) & state_mask);
    }
}

fn fill(memory: &mut dyn GuestMemory, tab: &Tab, info: u32, wide: bool) {
    let v = View::new(memory, &TCITEM, info);
    let mask = v.get32(memory, 0);
    if mask & TCIF_TEXT != 0 {
        let (buffer, capacity) = (v.get32(memory, 3), v.get32(memory, 4) as usize);
        if buffer != 0 && capacity > 0 {
            if wide {
                let mut units = tab.text.clone();
                units.truncate(capacity - 1);
                unicode::write_wide(memory, buffer, &units, true);
            } else {
                let mut bytes = unicode::wide_to_ansi(&tab.text);
                bytes.truncate(capacity - 1);
                bytes.push(0);
                let _ = memory.write_bytes(buffer, &bytes);
            }
        }
    }
    if mask & TCIF_IMAGE != 0 {
        v.set(memory, 5, tab.image as u32);
    }
    if mask & TCIF_PARAM != 0 {
        v.set_wide(memory, 6, tab.lparam);
    }
    if mask & TCIF_STATE != 0 {
        let state_mask = v.get32(memory, 2);
        v.set(memory, 1, tab.state & state_mask);
    }
}

fn invalidate(ctx: &ApiContext, hwnd: u32) {
    let mut shared = ctx.shared.borrow_mut();
    user::invalidate(&mut shared.gui, hwnd, None, true, false);
    shared.gui.mark_dirty();
}

/// Send a bare NMHDR notification to the parent.
fn notify(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, code: u32) -> u32 {
    let (parent, id) = match ctx.shared.borrow().gui.window(hwnd) {
        Some(window) => (window.parent, window.id),
        None => return 0,
    };
    if parent == 0 {
        return 0;
    }
    let block = user::scratch(ctx, 32);
    let view = View::new(memory, &crate::win32::x64::NMHDR, block);
    view.set(memory, 0, hwnd);
    view.set(memory, 1, id);
    view.set(memory, 2, code);
    let result = user::send(ctx, memory, parent, WM_NOTIFY, id, block);
    user::free_scratch(ctx, block);
    result
}

fn paint(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32) {
    let ps = user::scratch(ctx, 80);
    let hdc = user::begin_paint(ctx, memory, hwnd, ps);
    let tabs = with_tabs(ctx, hwnd, |t| t.clone());
    let style = style(ctx, hwnd);
    let (width, height, parent, id) = ctx
        .shared
        .borrow()
        .gui
        .window(hwnd)
        .map(|w| {
            let (cw, ch) = user::client_size(w);
            (cw, ch, w.parent, w.id)
        })
        .unwrap_or_default();
    let rects = rects(ctx, hwnd, &tabs);
    let strip = tab_height(&tabs) + 2;
    let (font, truetype) = {
        let shared = ctx.shared.borrow();
        let font = shared.gui.window(hwnd).map(|w| w.font).unwrap_or(0);
        (font, crate::win32::ttfont::handle_font(&shared, font))
    };
    let owner_drawn = style & TCS_OWNERDRAWFIXED != 0;
    // Each tab's image (#766): its padding in, in the middle of the tab's
    // height; the label after it and one more padding.
    let images: Vec<Option<crate::win32::icon::IconImage>> = tabs.tabs.iter().map(|tab| tab_image(ctx, &tabs, tab)).collect();
    let icon_width = crate::win32::comctl32::list_image(ctx, tabs.image_list, -1).0.map_or(16, |(w, _)| w);
    let label_x = |tab: &Tab, r: &Rect| r.left + tabs.padding.0 + if tabs.image_list != 0 && tab.image >= 0 { icon_width + tabs.padding.0 } else { 0 };
    let tab_rect = |index: usize, rect: &Rect| if index as i32 == tabs.current { Rect::new(rect.left - 2, rect.top - 2, rect.right + 2, rect.bottom + 1) } else { *rect };
    {
        let mut shared = ctx.shared.borrow_mut();
        user::with_painter(&mut shared, hwnd, true, |p| {
            p.fill(Rect::new(0, 0, width, height), sys_color(15));
            // The body's raised edge, open under the selected tab.
            p.raised_button(Rect::new(0, strip, width, height.max(strip + 2)));
            for (index, (tab, rect)) in tabs.tabs.iter().zip(&rects).enumerate() {
                let r = tab_rect(index, rect);
                p.fill(r, sys_color(15));
                p.hline(r.left + 2, r.right - 2, r.top, sys_color(20));
                p.vline(r.left, r.top + 2, r.bottom, sys_color(20));
                p.vline(r.right - 1, r.top + 2, r.bottom, sys_color(16));
                if let (false, Some(image)) = (owner_drawn, &images[index]) {
                    crate::win32::comctl32::paint_image(p, r.left + tabs.padding.0, r.top + (r.height() - image.height) / 2, image);
                }
                if !owner_drawn && truetype.is_none() && !crate::win32::ttfont::beyond_bitmap(&tab.text) {
                    p.text(label_x(tab, &r), r.top + 3, &unicode::wide_to_ansi(&tab.text), sys_color(18), false);
                }
            }
        });
    }
    if let (Some(truetype), false) = (&truetype, owner_drawn) {
        // Labels in a TrueType font: drawn with that face, as GDI draws
        // it, in the middle of the tab.
        if let Some(dc) = ctx.shared.borrow_mut().gdi.dcs.get_mut(&hdc) {
            dc.attrs.font = font;
        }
        let height = truetype.text_metrics().height;
        // (Version 6's label is DrawText's line, version 5's TextOut's.)
        let draw_text = crate::win32::uxtheme::themed(ctx);
        for (index, (tab, rect)) in tabs.tabs.iter().zip(&rects).enumerate() {
            let r = tab_rect(index, rect);
            let y = r.top + (r.height() - height) / 2;
            let colour = crate::win32::gfx::rgb_to_colorref(sys_color(18));
            if draw_text {
                crate::win32::gdi::draw_text_line(ctx, memory, hdc, label_x(tab, &r), y, &tab.text, colour, None);
            } else {
                crate::win32::ttfont::draw_text_at(ctx, memory, hdc, label_x(tab, &r), y, &tab.text, colour);
            }
        }
    } else if !owner_drawn {
        // Labels in the bitmap face with characters it lacks: drawn as
        // TextOutW draws them (`gdi::mixed`), where the face would be.
        if let Some(dc) = ctx.shared.borrow_mut().gdi.dcs.get_mut(&hdc) {
            dc.attrs.font = font;
        }
        for (index, (tab, rect)) in tabs.tabs.iter().zip(&rects).enumerate() {
            if crate::win32::ttfont::beyond_bitmap(&tab.text) {
                let r = tab_rect(index, rect);
                crate::win32::ttfont::draw_text_at(ctx, memory, hdc, label_x(tab, &r), r.top + 3, &tab.text, crate::win32::gfx::rgb_to_colorref(sys_color(18)));
            }
        }
    }
    if style & TCS_OWNERDRAWFIXED != 0 && parent != 0 {
        for (index, (tab, rect)) in tabs.tabs.iter().zip(&rects).enumerate() {
            let selected = index as i32 == tabs.current;
            let dis = user::scratch(ctx, 80);
            let _ = memory.write_bytes(dis, &[0u8; 80]);
            let view = View::new(memory, &crate::win32::x64::DRAWITEMSTRUCT, dis);
            // ODT_TAB, ODA_DRAWENTIRE, ODS_SELECTED.
            for (field, value) in [(0, 101), (1, id), (2, index as u32), (3, 1), (4, u32::from(selected)), (5, hwnd), (6, hdc)] {
                view.set(memory, field, value);
            }
            let r = if selected { Rect::new(rect.left, rect.top - 2, rect.right, rect.bottom) } else { *rect };
            let _ = gdi::write_rect(memory, view.at(7), Rect::new(r.left + 1, r.top + 1, r.right - 1, r.bottom));
            view.set_wide(memory, 8, tab.lparam);
            user::send(ctx, memory, parent, 0x002B, id, dis);
            user::free_scratch(ctx, dis);
        }
    }
    user::end_paint(ctx, hwnd, hdc);
    user::free_scratch(ctx, ps);
}

/// The image a tab shows: its iImage of the control's image list.
fn tab_image(ctx: &ApiContext, tabs: &Tabs, tab: &Tab) -> Option<crate::win32::icon::IconImage> {
    if tabs.image_list == 0 || tab.image < 0 {
        return None;
    }
    crate::win32::comctl32::list_image(ctx, tabs.image_list, tab.image).1
}

/// Select a tab as a click does: TCN_SELCHANGING (which may refuse), then
/// TCN_SELCHANGE.
fn click(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, index: i32) {
    if index == with_tabs(ctx, hwnd, |t| t.current) {
        return;
    }
    if notify(ctx, memory, hwnd, TCN_SELCHANGING) != 0 {
        return;
    }
    with_tabs(ctx, hwnd, |t| {
        t.current = index;
        t.focus = index;
    });
    invalidate(ctx, hwnd);
    notify(ctx, memory, hwnd, TCN_SELCHANGE);
}

/// The tab a key selects from tab `current` of `count`, or None when
/// it selects none: Right the next and Left the one before, stopping at
/// the ends; Home the first, End the last. In a mirrored
/// (WS_EX_LAYOUTRTL) tab control, whose tabs run from its right, Left
/// and Right are the other way round, so each still goes to the tab on
/// that side of the screen. Up and Down do nothing.
///
/// Windows Server 2022 and 2025, comctl32 version 5 (the MIRROR guest's
/// run 50470740686, #845), four tabs: from tab 1 Right gives 2, Left 0,
/// Home 0, End 3; from 3 Right stays, from 0 Left stays; mirrored from
/// tab 1 Right gives 0 and Left 2, from 3 Right gives 2 and Left stays,
/// from 0 Left gives 1 and Right stays, Home 0 and End 3 as before.
/// Each change is told with TCN_SELCHANGE.
fn key_tab(vk: u32, current: i32, count: usize, mirrored: bool) -> Option<i32> {
    let last = count as i32 - 1;
    if last < 0 {
        return None;
    }
    let step = |by: i32| Some(current + by).filter(|to| (0..=last).contains(to));
    let to = match vk {
        0x24 => Some(0),
        0x23 => Some(last),
        0x25 => step(if mirrored { 1 } else { -1 }),
        0x27 => step(if mirrored { -1 } else { 1 }),
        _ => None,
    };
    to.filter(|&to| to != current)
}

fn hit(ctx: &ApiContext, hwnd: u32, x: i32, y: i32) -> i32 {
    let tabs = with_tabs(ctx, hwnd, |t| t.clone());
    rects(ctx, hwnd, &tabs)
        .iter()
        .position(|r| r.contains(x, y))
        .map(|i| i as i32)
        .unwrap_or(-1)
}

// ── For a property sheet's tab control (#732) ──────────────────────────

/// Insert a tab labelled `text` (UTF-16, whole) at `at`, as
/// TCM_INSERTITEMW does.
pub fn insert_tab(ctx: &ApiContext, hwnd: u32, at: usize, text: Vec<u16>) {
    with_tabs(ctx, hwnd, |t| {
        let at = at.min(t.tabs.len());
        t.tabs.insert(at, Tab { text, image: -1, ..Tab::default() });
        if t.current < 0 {
            t.current = 0;
        } else if t.current >= at as i32 && t.tabs.len() > 1 {
            t.current += 1;
        }
    });
    invalidate(ctx, hwnd);
}

/// Give the control image list `list` (TCM_SETIMAGELIST) and each tab
/// its image, by `images` in tab order (TCITEM.iImage, -1: none; #766).
pub fn set_images(ctx: &ApiContext, hwnd: u32, list: u32, images: &[i32]) {
    with_tabs(ctx, hwnd, |t| {
        t.image_list = list;
        for (tab, &image) in t.tabs.iter_mut().zip(images) {
            tab.image = image;
        }
    });
    invalidate(ctx, hwnd);
}

/// Take tab `at` out, as TCM_DELETEITEM does.
pub fn delete_tab(ctx: &ApiContext, hwnd: u32, at: usize) {
    with_tabs(ctx, hwnd, |t| {
        if at >= t.tabs.len() {
            return;
        }
        t.tabs.remove(at);
        let at = at as i32;
        if t.current == at {
            t.current = -1;
        } else if t.current > at {
            t.current -= 1;
        }
    });
    invalidate(ctx, hwnd);
}

/// Select a tab without notifications, as TCM_SETCURSEL does.
pub fn select_tab(ctx: &ApiContext, hwnd: u32, index: usize) {
    let changed = with_tabs(ctx, hwnd, |t| {
        if index >= t.tabs.len() || t.current == index as i32 {
            return false;
        }
        t.current = index as i32;
        t.focus = index as i32;
        true
    });
    if changed {
        invalidate(ctx, hwnd);
    }
}

/// The tabs' labels, left to right.
pub fn tab_texts(ctx: &ApiContext, hwnd: u32) -> Vec<Vec<u16>> {
    with_tabs(ctx, hwnd, |t| t.tabs.iter().map(|tab| tab.text.clone()).collect())
}

/// Each tab's image (TCITEM.iImage, -1: none) and the image list.
pub fn tab_images(ctx: &ApiContext, hwnd: u32) -> (u32, Vec<i32>) {
    with_tabs(ctx, hwnd, |t| (t.image_list, t.tabs.iter().map(|tab| tab.image).collect()))
}

/// Each tab's rectangle in the control's client area.
pub fn tab_rects(ctx: &ApiContext, hwnd: u32) -> Vec<Rect> {
    let tabs = with_tabs(ctx, hwnd, |t| t.clone());
    rects(ctx, hwnd, &tabs)
}

/// The selected tab (-1: none).
pub fn current_tab(ctx: &ApiContext, hwnd: u32) -> i32 {
    with_tabs(ctx, hwnd, |t| t.current)
}

/// How much taller and wider than its display area the control is, as
/// TCM_ADJUSTRECT(TRUE) grows a rectangle: (left, top, right, bottom).
pub fn frame_insets(ctx: &ApiContext, hwnd: u32) -> (i32, i32, i32, i32) {
    let strip = with_tabs(ctx, hwnd, |t| tab_height(t)) + 2;
    (2, strip + 2, 2, 2)
}

pub fn tab_proc(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, msg: u32, wparam: u32, lparam: u32) -> u32 {
    let wide = matches!(msg, 0x133C..=0x133E);
    match msg {
        // TCM_GETIMAGELIST, TCM_SETIMAGELIST
        0x1302 => with_tabs(ctx, hwnd, |t| t.image_list),
        0x1303 => {
            let old = with_tabs(ctx, hwnd, |t| std::mem::replace(&mut t.image_list, lparam));
            invalidate(ctx, hwnd);
            old
        }
        // TCM_GETITEMCOUNT
        0x1304 => with_tabs(ctx, hwnd, |t| t.tabs.len() as u32),
        // TCM_GETITEMA/W
        0x1305 | 0x133C => match with_tabs(ctx, hwnd, |t| t.tabs.get(wparam as usize).cloned()) {
            Some(tab) => {
                fill(memory, &tab, lparam, wide);
                1
            }
            None => 0,
        },
        // TCM_SETITEMA/W
        0x1306 | 0x133D => {
            let Some(mut tab) = with_tabs(ctx, hwnd, |t| t.tabs.get(wparam as usize).cloned()) else { return 0 };
            apply(memory, &mut tab, lparam, wide);
            with_tabs(ctx, hwnd, |t| t.tabs[wparam as usize] = tab);
            invalidate(ctx, hwnd);
            1
        }
        // TCM_INSERTITEMA/W: the new index. The first tab is selected.
        0x1307 | 0x133E => {
            let mut tab = Tab { image: -1, ..Tab::default() };
            apply(memory, &mut tab, lparam, wide);
            let at = with_tabs(ctx, hwnd, |t| {
                let at = (wparam as usize).min(t.tabs.len());
                t.tabs.insert(at, tab);
                if t.current < 0 {
                    t.current = 0;
                } else if t.current >= at as i32 && t.tabs.len() > 1 {
                    t.current += 1;
                }
                at as u32
            });
            invalidate(ctx, hwnd);
            at
        }
        // TCM_DELETEITEM
        0x1308 => {
            let removed = with_tabs(ctx, hwnd, |t| {
                let index = wparam as usize;
                if index >= t.tabs.len() {
                    return false;
                }
                t.tabs.remove(index);
                let index = index as i32;
                if t.current == index {
                    t.current = -1;
                } else if t.current > index {
                    t.current -= 1;
                }
                true
            });
            invalidate(ctx, hwnd);
            u32::from(removed)
        }
        // TCM_DELETEALLITEMS
        0x1309 => {
            with_tabs(ctx, hwnd, |t| {
                t.tabs.clear();
                t.current = -1;
            });
            invalidate(ctx, hwnd);
            1
        }
        // TCM_GETITEMRECT
        0x130A => {
            let tabs = with_tabs(ctx, hwnd, |t| t.clone());
            match rects(ctx, hwnd, &tabs).get(wparam as usize) {
                Some(rect) => {
                    let _ = gdi::write_rect(memory, lparam, *rect);
                    1
                }
                None => 0,
            }
        }
        // TCM_GETCURSEL, TCM_SETCURSEL (no notifications)
        0x130B => with_tabs(ctx, hwnd, |t| t.current as u32),
        0x130C => {
            let old = with_tabs(ctx, hwnd, |t| {
                let old = t.current;
                if (wparam as usize) < t.tabs.len() {
                    t.current = wparam as i32;
                    t.focus = wparam as i32;
                }
                old
            });
            invalidate(ctx, hwnd);
            old as u32
        }
        // TCM_HITTEST (TCHITTESTINFO: point, flags)
        0x130D => {
            let x = memory.read_u32(lparam).unwrap_or(0) as i32;
            let y = memory.read_u32(lparam + 4).unwrap_or(0) as i32;
            let index = hit(ctx, hwnd, x, y);
            let _ = memory.write_u32(lparam + 8, if index >= 0 { 6 } else { 1 });
            index as u32
        }
        // TCM_SETITEMEXTRA
        0x130E => 1,
        // TCM_ADJUSTRECT (larger, RECT*): window rect <-> display area.
        0x1328 => {
            let strip = with_tabs(ctx, hwnd, |t| tab_height(t)) + 2;
            if let Some(r) = gdi::read_rect(memory, lparam) {
                let adjusted = if wparam != 0 {
                    Rect::new(r.left - 2, r.top - strip - 2, r.right + 2, r.bottom + 2)
                } else {
                    Rect::new(r.left + 2, r.top + strip + 2, r.right - 2, r.bottom - 2)
                };
                let _ = gdi::write_rect(memory, lparam, adjusted);
            }
            0
        }
        // TCM_SETITEMSIZE: the old size.
        0x1329 => {
            let (cx, cy) = ((lparam & 0xFFFF) as i32, (lparam >> 16) as i32);
            let old = with_tabs(ctx, hwnd, |t| {
                let old = t.item_size;
                t.item_size = (cx, cy);
                old
            });
            invalidate(ctx, hwnd);
            (old.0 as u32 & 0xFFFF) | ((old.1 as u32) << 16)
        }
        // TCM_SETPADDING
        0x132B => {
            with_tabs(ctx, hwnd, |t| t.padding = ((lparam & 0xFFFF) as i32, (lparam >> 16) as i32));
            invalidate(ctx, hwnd);
            0
        }
        // TCM_GETROWCOUNT
        0x132C => 1,
        // TCM_GETCURFOCUS, TCM_SETCURFOCUS
        0x132F => with_tabs(ctx, hwnd, |t| t.focus as u32),
        0x1330 => {
            with_tabs(ctx, hwnd, |t| t.focus = wparam as i32);
            0
        }
        // TCM_SETMINTABWIDTH: the old minimum.
        0x1331 => with_tabs(ctx, hwnd, |t| std::mem::replace(&mut t.min_width, lparam as i32) as u32),
        // TCM_SETEXTENDEDSTYLE, TCM_GETEXTENDEDSTYLE
        0x1334 => with_tabs(ctx, hwnd, |t| {
            let old = t.extended;
            let mask = if wparam == 0 { u32::MAX } else { wparam };
            t.extended = (t.extended & !mask) | (lparam & mask);
            old
        }),
        0x1335 => with_tabs(ctx, hwnd, |t| t.extended),
        0x1300..=0x13FF => 0,
        user::WM_PAINT => {
            paint(ctx, memory, hwnd);
            0
        }
        user::WM_ERASEBKGND => 1,
        WM_LBUTTONDOWN => {
            let (x, y) = ((lparam & 0xFFFF) as i16 as i32, (lparam >> 16) as i16 as i32);
            let index = hit(ctx, hwnd, x, y);
            if index >= 0 {
                click(ctx, memory, hwnd, index);
            }
            0
        }
        user::WM_KEYDOWN => {
            let mirrored = ctx.shared.borrow().gui.window(hwnd).is_some_and(user::rtl::mirrored);
            let (current, count) = with_tabs(ctx, hwnd, |t| (t.current, t.tabs.len()));
            if let Some(to) = key_tab(wparam, current, count, mirrored) {
                click(ctx, memory, hwnd, to);
            }
            0
        }
        // WM_GETDLGCODE: DLGC_WANTARROWS | DLGC_WANTCHARS, so that a
        // dialog leaves the arrows to it.
        0x0087 => 0x1 | 0x80,
        user::WM_SIZE => {
            invalidate(ctx, hwnd);
            0
        }
        user::WM_DESTROY => {
            ctx.shared.borrow_mut().gui.ext.get_mut::<crate::win32::comctl32::Controls>().tab_controls.remove(&hwnd);
            0
        }
        _ => user::def_window_proc(ctx, memory, hwnd, msg, wparam, lparam),
    }
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::*;

    #[test]
    fn a_tabs_image_takes_its_width_and_a_padding() {
        // Notepad++: padding 16, an image list of 16x16 icons, and room
        // in the tab for its pin and close buttons beside the label.
        let ctx = ApiContext::default();
        let hwnd = 0x400;
        ctx.shared.borrow_mut().gui.windows.push(crate::win32::GuestWindow { hwnd, class: "SysTabControl32".into(), style: TCS_OWNERDRAWFIXED, ..Default::default() });
        let list = 0x00A1_0001;
        ctx.shared.borrow_mut().ext.get_mut::<crate::win32::commctrl::ImageLists>().insert(list, crate::win32::commctrl::ImageList { width: 16, height: 16, ..Default::default() });
        let text: Vec<u16> = "new 1".encode_utf16().collect();
        let label = ctx.shared.borrow().gdi.font(0).face().text_width(b"new 1");
        let mut tabs = Tabs { padding: (16, 0), image_list: list, ..Tabs::default() };
        tabs.tabs.push(Tab { text: text.clone(), image: 0, ..Tab::default() });
        tabs.tabs.push(Tab { text, image: -1, ..Tab::default() });
        let rects = rects(&ctx, hwnd, &tabs);
        assert_eq!(rects[0].width(), label + 16 + 3 * 16);
        assert_eq!(rects[1].width(), label + 2 * 16);
        assert_eq!(rects[1].left, rects[0].right);
    }

    /// #481: a tab control given a TrueType font with WM_SETFONT makes
    /// each tab as wide as its label measures in that font
    /// (GetTextExtentPoint32), and a raster font keeps the bitmap face's
    /// widths.
    #[test]
    fn tab_widths_follow_a_truetype_fonts_advances() {
        let ctx = ApiContext::default();
        let hwnd = 0x400;
        let font = |face: &str| {
            let lf = gdi::LogFont { height: -16, width: 0, escapement: 0, weight: 400, italic: false, underline: false, strike: false, charset: 0, pitch: 0, quality: 0, face: face.as_bytes().to_vec() };
            ctx.shared.borrow_mut().gdi.insert(gdi::GdiObject::Font(lf))
        };
        let (dejavu, raster) = (font("DejaVu Sans"), font("MS Sans Serif"));
        ctx.shared.borrow_mut().gui.windows.push(crate::win32::GuestWindow { hwnd, class: "SysTabControl32".into(), font: dejavu, ..Default::default() });
        let mut tabs = Tabs::default();
        for text in ["General", "Mmm", "il"] {
            tabs.tabs.push(Tab { text: text.encode_utf16().collect(), image: -1, ..Tab::default() });
        }
        let Some(truetype) = crate::win32::ttfont::handle_font(&ctx.shared.borrow(), dejavu).filter(|f| f.face.win_family == "DejaVu Sans") else {
            eprintln!("skipping: DejaVu Sans is not in the fonts folder");
            return;
        };
        let widths: Vec<i32> = rects(&ctx, hwnd, &tabs).iter().map(|r| r.width()).collect();
        let expected: Vec<i32> = tabs.tabs.iter().map(|t| truetype.ansi_width(&unicode::wide_to_ansi(&t.text)) + 2 * PADDING).collect();
        assert_eq!(widths, expected);
        // DejaVu Sans at 16, as Windows hints it (#888): M 13, m 15, i 3,
        // l 3.
        assert_eq!(widths[1..], [13 + 30 + 2 * PADDING, 6 + 2 * PADDING]);
        ctx.shared.borrow_mut().gui.window_mut(hwnd).unwrap().font = raster;
        let face = ctx.shared.borrow().gdi.font(raster).face();
        let widths: Vec<i32> = rects(&ctx, hwnd, &tabs).iter().map(|r| r.width()).collect();
        assert_eq!(widths, tabs.tabs.iter().map(|t| face.text_width(&unicode::wide_to_ansi(&t.text)) + 2 * PADDING).collect::<Vec<_>>());
    }

    /// #708: Notepad++ names its tabs with TCM_SETITEMW and reads them back
    /// with TCM_GETITEMW to draw them itself: "Żółw ąę 😀 漢字.txt" comes
    /// back whole, not through the code page; an ANSI reader gets the code
    /// page's form. A tab is as wide as its label measures, the characters
    /// a font lacks linked.
    #[test]
    fn a_tabs_unicode_label_comes_back_whole_and_is_measured_as_drawn() {
        let ctx = ApiContext::default();
        let mut memory = crate::win32::nt6::testing::Sparse::new(4);
        let hwnd = 0x400;
        ctx.shared.borrow_mut().gui.windows.push(crate::win32::GuestWindow { hwnd, class: "SysTabControl32".into(), style: TCS_OWNERDRAWFIXED, ..Default::default() });
        let name = "\u{17B}\u{F3}\u{142}w \u{105}\u{119} \u{1F600} \u{6F22}\u{5B57}.txt";
        let units: Vec<u16> = name.encode_utf16().collect();
        unicode::write_wide(&mut memory, 0x800, &units, true);
        // TCITEM: mask TCIF_TEXT, pszText.
        let _ = memory.write_u32(0x700, TCIF_TEXT);
        let _ = memory.write_u32(0x70C, 0x800);
        tab_proc(&ctx, &mut memory, hwnd, 0x133E, 0, 0x700); // TCM_INSERTITEMW
        let _ = memory.write_u32(0x70C, 0x900);
        let _ = memory.write_u32(0x710, 64);
        tab_proc(&ctx, &mut memory, hwnd, 0x133C, 0, 0x700); // TCM_GETITEMW
        assert_eq!(unicode::read_wstr(&mut memory, 0x900), units);
        tab_proc(&ctx, &mut memory, hwnd, 0x1305, 0, 0x700); // TCM_GETITEMA
        assert_eq!(crate::win32::read_cstr(&mut memory, 0x900), unicode::wide_to_ansi(&units));
        let tabs = with_tabs(&ctx, hwnd, |t| t.clone());
        let width = rects(&ctx, hwnd, &tabs)[0].width();
        assert_eq!(width, crate::win32::ttfont::font_text_width(&ctx, 0, &units) + 2 * PADDING);
    }
    /// #845: the arrow keys, Home and End select tabs; a mirrored tab
    /// control's Left and Right are turned round. The answers are
    /// Windows' (the MIRROR guest, run 50470740686).
    #[test]
    fn the_arrow_keys_select_tabs_and_a_mirrored_control_turns_them_round() {
        const LEFT: u32 = 0x25;
        const RIGHT: u32 = 0x27;
        // (from, key, unmirrored, mirrored): None where it stays.
        for (from, key, plain, mirrored) in [
            (1, RIGHT, Some(2), Some(0)),
            (1, LEFT, Some(0), Some(2)),
            (1, 0x24, Some(0), Some(0)),
            (1, 0x23, Some(3), Some(3)),
            (3, RIGHT, None, Some(2)),
            (3, LEFT, Some(2), None),
            (0, LEFT, None, Some(1)),
            (0, RIGHT, Some(1), None),
            (1, 0x28, None, None),
            (0, 0x24, None, None),
        ] {
            assert_eq!(key_tab(key, from, 4, false), plain, "from {from}, key {key:#x}");
            assert_eq!(key_tab(key, from, 4, true), mirrored, "mirrored, from {from}, key {key:#x}");
        }
        assert_eq!(key_tab(RIGHT, -1, 0, false), None, "no tabs");

        // Through the window: the selection moves and the parent hears
        // TCN_SELCHANGING, then TCN_SELCHANGE.
        for (ex_style, after_right) in [(0, 2), (user::rtl::WS_EX_LAYOUTRTL, 0)] {
            let ctx = ApiContext::default();
            let mut memory = crate::win32::nt6::testing::Sparse::new(4);
            let hwnd = 0x400;
            ctx.shared.borrow_mut().gui.windows.push(crate::win32::GuestWindow { hwnd, class: "SysTabControl32".into(), ex_style, ..Default::default() });
            for at in 0..4 {
                insert_tab(&ctx, hwnd, at, "Tab".encode_utf16().collect());
            }
            tab_proc(&ctx, &mut memory, hwnd, 0x130C, 1, 0); // TCM_SETCURSEL
            tab_proc(&ctx, &mut memory, hwnd, user::WM_KEYDOWN, RIGHT, 0);
            assert_eq!(tab_proc(&ctx, &mut memory, hwnd, 0x130B, 0, 0), after_right, "ex style {ex_style:#x}");
            assert_eq!(tab_proc(&ctx, &mut memory, hwnd, 0x132F, 0, 0), after_right, "the focus goes with it");
            tab_proc(&ctx, &mut memory, hwnd, user::WM_KEYDOWN, 0x23, 0);
            assert_eq!(tab_proc(&ctx, &mut memory, hwnd, 0x130B, 0, 0), 3, "End");
            assert_eq!(tab_proc(&ctx, &mut memory, hwnd, 0x0087, 0, 0) & 1, 1, "DLGC_WANTARROWS");
        }
    }

    /// #866: comctl32 version 6 (a program with the manifest for it)
    /// sizes a tab by its label as DrawText measures it, kerned; version
    /// 5 by GetTextExtentPoint32W (Windows, LABELS and LABELS6 guests,
    /// run 50367668728: "AVATAR To office" in DejaVu Sans 16 makes a tab
    /// 148 wide in version 5 and 140 in version 6, 12 more than the
    /// text's 136 and 128).
    #[test]
    fn a_tab_is_as_wide_as_draw_text_measures_its_label_in_version_6() {
        let ctx = ApiContext::default();
        let lf = crate::win32::gdi::LogFont { height: -16, width: 0, escapement: 0, weight: 400, italic: false, underline: false, strike: false, charset: 0, pitch: 0, quality: 0, face: b"DejaVu Sans".to_vec() };
        let font = ctx.shared.borrow_mut().gdi.insert(crate::win32::gdi::GdiObject::Font(lf));
        if !crate::win32::ttfont::handle_font(&ctx.shared.borrow(), font).is_some_and(|f| f.face.win_family == "DejaVu Sans") {
            eprintln!("skipping: DejaVu Sans is not in the fonts folder");
            return;
        }
        let mut memory = crate::win32::nt6::testing::Sparse::new(4);
        let hwnd = 0x400;
        ctx.shared.borrow_mut().gui.windows.push(crate::win32::GuestWindow { hwnd, class: "SysTabControl32".into(), font, ..Default::default() });
        let units: Vec<u16> = "AVATAR To office".encode_utf16().collect();
        unicode::write_wide(&mut memory, 0x800, &units, true);
        let _ = memory.write_u32(0x700, TCIF_TEXT);
        let _ = memory.write_u32(0x70C, 0x800);
        tab_proc(&ctx, &mut memory, hwnd, 0x133E, 0, 0x700); // TCM_INSERTITEMW
        let tabs = with_tabs(&ctx, hwnd, |t| t.clone());
        let extent = crate::win32::ttfont::font_text_width(&ctx, font, &units);
        let drawn = crate::win32::gdi::font_draw_text_width(&ctx, font, &units).unwrap();
        assert!(drawn < extent, "the line is kerned: {drawn} for {extent}");
        assert_eq!(rects(&ctx, hwnd, &tabs)[0].width(), extent + 2 * PADDING);
        ctx.shared.borrow_mut().uxtheme.themed = true;
        assert_eq!(rects(&ctx, hwnd, &tabs)[0].width(), drawn + 2 * PADDING);
    }
}

