//! What a ComboBoxEx32 does with the owner-draw messages of the ComboBox
//! it holds (#2423), as Windows' does (`scripts/windows-oracle/cbex2423.c`,
//! run 51942550719, Server 2025 and 2022, x86 and x64, comctl32 5.82 and
//! 6; kept in `testdata/cbex2423-windows.txt` and, the drawing, in
//! otw-win32-comctl's `testdata/cbex2423draw-windows.txt` and
//! `cbex2423drawv6-windows.txt`):
//!
//! * WM_MEASUREITEM (the field, item -1, and the rows): itemHeight the
//!   font's cell and two pixels, 16 at least; itemWidth as it was; 0.
//! * WM_DRAWITEM: the control draws the item, rows and field alike, and
//!   answers 0. The image (iSelectedImage for the item that is the
//!   ComboBox's selection, iImage else; drawn selected with ODS_SELECTED)
//!   is 3 pixels and 10 a level of indent right of rcItem's left in a
//!   row, at rcItem's left in the field (ODS_COMBOBOXEDIT); the text
//!   starts 4 right of the image. CBES_EX_NOEDITIMAGE draws no image and
//!   keeps its room, CBES_EX_NOEDITIMAGEINDENT has neither, in rows too.
//!   The text is in the font the DC has.
//!   - The field of a CBS_DROPDOWN control, which holds the Edit, gets
//!     its WM_DRAWITEM too, and only the image is drawn there, in both
//!     versions: no text, no box, no focus rectangle, and nothing for
//!     item -1 (#2465; round d, kept in otw-win32-comctl's
//!     `testdata/cbex2465draw-windows.txt`). The rest is a
//!     CBS_DROPDOWNLIST's field and every kind's rows:
//!   - 5.82 paints the image and a box round the text only: from one
//!     pixel left of the text to one right of it, from rcItem's top and 1
//!     to its bottom, in COLOR_WINDOW (COLOR_HIGHLIGHT with ODS_SELECTED,
//!     COLOR_BTNFACE and COLOR_GRAYTEXT while the control is disabled),
//!     the focus rectangle on that box with ODS_FOCUS; ODA_FOCUS draws
//!     that rectangle alone. Image and text are centred on the middle of
//!     rcItem rounded down: top + (height + 1) / 2 - size / 2. Item -1:
//!     the box of no text, no image.
//!   - Version 6 fills a row from rcItem's left and 1 to its right, the
//!     focus rectangle round that; in the field it fills nothing and
//!     draws the text in COLOR_WINDOWTEXT, the focus rectangle the same
//!     one. Item -1: nothing but that rectangle.
//!     The image's top is rcItem's and half the room left rounded down,
//!     the text's that rounded up; the text is cut at rcItem.
//!   The DC's text and background colours stay as the control set them.
//! * WM_DELETEITEM (the ComboBox deleting an item: CB_DELETESTRING,
//!   CB_RESETCONTENT the last item first, sent to it or to the control,
//!   and DestroyWindow, where the control sends CB_RESETCONTENT; the
//!   ComboBox hears it of its list first, ODT_LISTBOX of id 1000):
//!   CBEN_DELETEITEM to the parent (mask CBEIF_LPARAM, the item's place
//!   and lParam) while the item still counts; 1.
//! * WM_CTLCOLOR* from the ComboBox (which passes on what its Edit and
//!   list ask): DefWindowProc's answer; the parent hears none.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::combo_ex_images::{self as items, ExItem};
use super::*;

const ODT_LISTBOX: u32 = 2;
const ODT_COMBOBOX: u32 = 3;
const ODA_FOCUS: u32 = 4;
const ODS_SELECTED: u32 = 0x0001;
const ODS_FOCUS: u32 = 0x0010;
const ODS_COMBOBOXEDIT: u32 = 0x1000;
const CBES_EX_NOEDITIMAGE: u32 = 0x1;
pub(super) const WM_DRAWITEM: u32 = 0x002B;
pub(super) const WM_DELETEITEM: u32 = 0x002D;

/// DELETEITEMSTRUCT: CtlType, CtlID, itemID, hwndItem, itemData.
const DELETEITEMSTRUCT: crate::win32::x64::Layout =
    crate::win32::x64::Layout::new(&[crate::win32::x64::F::D, crate::win32::x64::F::D, crate::win32::x64::F::D, crate::win32::x64::F::P, crate::win32::x64::F::P]);

/// WM_MEASUREITEM: the height of the control's field and rows.
pub(super) fn measure_item(ctx: &ApiContext, memory: &mut dyn GuestMemory, ex: u32, at: u64) -> u32 {
    let cell = {
        let shared = ctx.shared.borrow();
        super::combo::font_cell_height(&shared, control_font(&shared, ex))
    };
    let view = crate::win32::x64::View::new_at(memory, &crate::win32::x64::MEASUREITEMSTRUCT, at);
    view.set(memory, 4, super::combo_ex_inner::field_height(cell) as u32);
    0
}

/// The items the ComboBox `inner` of a ComboBoxEx32 is about to delete
/// (CB_DELETESTRING `index`, or CB_RESETCONTENT: `all`): WM_DELETEITEM of
/// each to the control, the last first, as Windows' ComboBox sends them
/// for its list.
pub(super) fn deleting(ctx: &ApiContext, memory: &mut dyn GuestMemory, inner: u32, all: bool, index: u32) {
    let Some(ex) = super::combo_ex_inner::holder(ctx, inner) else { return };
    let count = items::count(ctx, ex);
    let going: Vec<usize> = if all { (0..count).rev().collect() } else { Some(index as usize).filter(|&at| at < count).into_iter().collect() };
    let list = super::combo::list_of(ctx, inner);
    for at in going {
        let Some(token) = items::token_at(ctx, ex, at) else { continue };
        // (The list tells the ComboBox, as a list box of id 1000 would.)
        send_delete(ctx, memory, inner, [ODT_LISTBOX, super::combo::COMBO_LIST_ID, at as u32, list], token);
    }
}

/// WM_DELETEITEM to `to`: CtlType, CtlID, itemID and hwndItem of
/// `fields`, itemData `token`; wParam the CtlID.
fn send_delete(ctx: &ApiContext, memory: &mut dyn GuestMemory, to: u32, fields: [u32; 4], token: u64) -> u32 {
    let block = user::scratch(ctx, 32);
    if block == 0 {
        return 0;
    }
    let _ = memory.write_bytes(block, &[0; 32]);
    let view = crate::win32::x64::View::new(memory, &DELETEITEMSTRUCT, block);
    for (field, value) in fields.into_iter().enumerate() {
        view.set(memory, field, value);
    }
    view.set_wide(memory, 4, token);
    let answer = send(ctx, memory, to, WM_DELETEITEM, fields[1], block);
    user::free_scratch(ctx, block);
    answer
}

/// WM_DELETEITEM of its list to a ComboBoxEx32's ComboBox `inner`: on to
/// the control as the ComboBox's own (ODT_COMBOBOX, its id, itself the
/// item's window), whose answer is its.
pub(super) fn pass_delete(ctx: &ApiContext, memory: &mut dyn GuestMemory, inner: u32, at: u64) -> u32 {
    let (ex, id) = ctx.shared.borrow().gui.window(inner).map_or((0, 0), |w| (w.parent, w.id));
    let view = crate::win32::x64::View::new_at(memory, &DELETEITEMSTRUCT, at);
    let (index, token) = (view.get32(memory, 2), view.get(memory, 4));
    send_delete(ctx, memory, ex, [ODT_COMBOBOX, id, index, inner], token)
}

/// WM_DELETEITEM: the parent hears CBEN_DELETEITEM of the item, and its
/// record goes.
pub(super) fn delete_item(ctx: &ApiContext, memory: &mut dyn GuestMemory, ex: u32, at: u64) -> u32 {
    let view = crate::win32::x64::View::new_at(memory, &DELETEITEMSTRUCT, at);
    let (index, token) = (view.get32(memory, 2) as i32, view.get(memory, 4));
    let data = items::record_of(ctx, ex, token).map_or(0, |r| r.data);
    items::notify_deleted(ctx, memory, ex, index, data);
    items::release(ctx, ex, token);
    1
}

/// Where an item's image and text go in `rect` (see the module's notes):
/// the image's left and top, the text's left and top.
#[allow(clippy::too_many_arguments)]
pub(super) fn places(rect: Rect, field: bool, indent: i32, room: i32, image: (i32, i32), cell: i32, v6: bool) -> ((i32, i32), (i32, i32)) {
    let height = rect.height();
    let image_x = rect.left + if field { 0 } else { items::IMAGE_LEFT + items::INDENT_STEP * indent.max(0) };
    let top = |size: i32, up: bool| {
        if v6 {
            rect.top + (height - size + i32::from(up)).div_euclid(2)
        } else {
            rect.top + (height + 1) / 2 - size / 2
        }
    };
    ((image_x, top(image.1, false)), (image_x + room, top(cell, true)))
}

fn fill(ctx: &ApiContext, memory: &mut dyn GuestMemory, hdc: u32, rect: Rect, colour: u32) {
    if rect.width() <= 0 || rect.height() <= 0 {
        return;
    }
    gdi::with_dc(ctx, memory, hdc, |target, dctx| {
        target.fill_rect(dctx.rect(rect.left, rect.top, rect.right, rect.bottom), &gfx::Fill::Solid(sys_color(colour)), gfx::R2_COPYPEN, (0, 0), dctx.mono);
    });
}

fn focus(ctx: &ApiContext, memory: &mut dyn GuestMemory, hdc: u32, rect: Rect) {
    if rect.width() <= 0 || rect.height() <= 0 {
        return;
    }
    gdi::with_dc(ctx, memory, hdc, |target, dctx| {
        let mut painter = Painter { surface: target.surface, clip: target.clip.clone(), ox: 0, oy: 0, mirror: None, zoom: Default::default() };
        focus_rect(&mut painter, dctx.rect(rect.left, rect.top, rect.right, rect.bottom));
    });
}

/// WM_DRAWITEM: the control draws the item of its ComboBox.
pub(super) fn draw_item(ctx: &ApiContext, memory: &mut dyn GuestMemory, ex: u32, at: u64) -> u32 {
    let view = crate::win32::x64::View::new_at(memory, &crate::win32::x64::DRAWITEMSTRUCT, at);
    let [kind, _, item, action, state, _, hdc] = [0, 1, 2, 3, 4, 5, 6].map(|field| view.get32(memory, field));
    let Some(rect) = gdi::read_rect_at(memory, view.at_whole(7)).filter(|_| kind == ODT_COMBOBOX) else { return 0 };
    let v6 = crate::win32::uxtheme::themed(ctx);
    let field = state & ODS_COMBOBOXEDIT != 0;
    let (style, list, disabled) = (items::flags(ctx, ex, |f| f.style), items::image_list(ctx, ex), ctx.shared.borrow().gui.window(ex).is_some_and(|w| w.disabled));
    let size = items::image_size(ctx, memory, list);
    let room = if style & super::combo_ex_inner::CBES_EX_NOEDITIMAGEINDENT == 0 && list != 0 { size.0 + items::TEXT_GAP } else { 0 };
    let chosen = {
        let shared = ctx.shared.borrow();
        shared.gui.window(super::combo::list_of(ctx, ex)).map_or(-1, |w| w.control.selected)
    };
    // (The item, its callbacks answered by the parent: all at once.)
    let wanted = items::CBEIF_TEXT | items::CBEIF_IMAGE | items::CBEIF_SELECTEDIMAGE | items::CBEIF_OVERLAY | items::CBEIF_INDENT;
    let shown = usize::try_from(item as i32).ok().and_then(|index| items::shown(ctx, memory, ex, index, wanted));
    // (No item: the field's own, CBEM_SETITEM -1, its image in the field.)
    let own = if shown.is_none() && field { items::field_item(ctx, ex).map(|f| if f.selected < 0 { ExItem { selected: f.image, ..f } } else { f }) } else { None };
    let (images, units) = match (&shown, own) {
        (Some((images, units)), _) => (Some(*images), units.clone()),
        (None, own) => (own, Vec::new()),
    };
    let image = images.filter(|_| room != 0 && style & CBES_EX_NOEDITIMAGE == 0).map(|i| (if item as i32 == chosen || shown.is_none() { i.selected } else { i.image }, i.overlay));
    let (width, cell) = units_extent(ctx, hdc, &units);
    let (image_at, text_at) = places(rect, field, images.map_or(0, |i| i.indent), room, size, cell, v6);
    let selected = state & ODS_SELECTED != 0;
    let draw_image = |memory: &mut dyn GuestMemory| {
        if let Some((index, overlay)) = image {
            items::draw(ctx, memory, list, index, overlay, hdc, image_at.0, image_at.1, selected);
        }
    };
    let colours = |text: u32, back: u32| {
        if let Some(dc) = ctx.shared.borrow_mut().gdi.dcs.get_mut(&hdc) {
            dc.attrs.text_color = gfx::rgb_to_colorref(sys_color(text));
            dc.attrs.bk_color = gfx::rgb_to_colorref(sys_color(back));
        }
        gfx::rgb_to_colorref(sys_color(text))
    };
    // (A CBS_DROPDOWN control's field: its Edit is there for the text and
    // the focus, #2465.)
    if field && edit_of(ctx, ex) != 0 {
        colours(8, 5);
        draw_image(memory);
        return 0;
    }
    // (What is filled, and what the focus rectangle goes round.)
    let text_box = Rect::new(text_at.0 - 1, rect.top + 1, text_at.0 + width + 1, rect.bottom);
    let area = if v6 { Rect::new(rect.left + 1, rect.top, rect.right, rect.bottom) } else { text_box };
    if action == ODA_FOCUS {
        focus(ctx, memory, hdc, area);
        return 0;
    }
    // (Version 6 draws nothing of no item, and fills nothing in the
    // field.)
    if v6 && (field || shown.is_none()) {
        if shown.is_some() || image.is_some() {
            let ink = colours(8, 5);
            draw_image(memory);
            crate::win32::ttfont::draw_text_in(ctx, memory, hdc, text_at.0, text_at.1, &units, ink, Some(rect));
        }
        if state & ODS_FOCUS != 0 {
            focus(ctx, memory, hdc, area);
        }
        return 0;
    }
    let (text, back) = if disabled {
        (17, 15)
    } else if selected {
        (14, 13)
    } else {
        (8, 5)
    };
    if v6 {
        fill(ctx, memory, hdc, area, if selected { 13 } else { 5 });
        if disabled {
            fill(ctx, memory, hdc, Rect::new(text_at.0, rect.top, (text_at.0 + width).min(rect.right), rect.bottom), back);
        }
    } else {
        fill(ctx, memory, hdc, area, back);
    }
    let ink = colours(text, back);
    draw_image(memory);
    crate::win32::ttfont::draw_text_in(ctx, memory, hdc, text_at.0, text_at.1, &units, ink, Some(if v6 { rect } else { text_box }));
    if state & ODS_FOCUS != 0 {
        focus(ctx, memory, hdc, area);
    }
    0
}

#[cfg(test)]
#[path = "combo_ex_owner_tests.rs"]
mod tests;
