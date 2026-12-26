//! ComboBoxEx32's item images (#2214), as Windows draws them
//! (`scripts/windows-oracle/cbex2214.c`, run 51825337041: Server 2025,
//! x86 and x64, common controls 5.82 and 6, a 16 x 16 image list, the
//! default GUI font, a combo 300 wide):
//!
//! - CBEM_SETIMAGELIST moves the edit right by the images' width and 4
//!   (version 5: 3,5 to 23,5; version 6: 4,5 to 24,5).
//! - The field draws the selected item's iSelectedImage at 3,3 (its
//!   indent is not the field's), selected (ILD_SELECTED) while the combo
//!   has the focus; with no selection, no image.
//! - The dropped list draws a row's iImage at 3 plus 10 a level of
//!   iIndent, its text 4 right of the image; the selected row's
//!   iSelectedImage, selected, on the highlight.
//! - An image or indent that is I_IMAGECALLBACK or I_INDENTCALLBACK (-1)
//!   is the parent's: CBEN_GETDISPINFO (NMCOMBOBOXEX: NMHDR and the
//!   item: x64 at 24, 80 bytes; x86 at 12, 48) asks it each time the item
//!   is drawn or CBEM_GETITEM asks it, its mask the callback fields, the
//!   item's stored values in it (an indent 0). CBEIF_DI_SETITEM keeps
//!   the answers.
//! - CBEN_INSERTITEM follows an insert (the item as given, iItem where
//!   it went), CBEN_DELETEITEM a delete (mask CBEIF_LPARAM).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

pub(super) const CBEIF_IMAGE: u32 = 0x2;
pub(super) const CBEIF_SELECTEDIMAGE: u32 = 0x4;
pub(super) const CBEIF_OVERLAY: u32 = 0x8;
pub(super) const CBEIF_INDENT: u32 = 0x10;
const CBEIF_LPARAM: u32 = 0x20;
const CBEIF_DI_SETITEM: u32 = 0x1000_0000;
/// I_IMAGECALLBACK and I_INDENTCALLBACK.
const CALLBACK: i32 = -1;
/// The indent of one level, in pixels.
pub(super) const INDENT_STEP: i32 = 10;
/// From the field's or a row's left to the image.
pub(super) const IMAGE_LEFT: i32 = 3;
/// From the image's right to the text (and to the edit).
pub(super) const TEXT_GAP: i32 = 4;
const ILD_TRANSPARENT: u32 = 0x1;
const ILD_SELECTED: u32 = 0x4;

/// One item's images and indent as the program gave them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ExItem {
    pub image: i32,
    pub selected: i32,
    pub overlay: i32,
    pub indent: i32,
}

impl Default for ExItem {
    fn default() -> Self {
        // (An item inserted without CBEIF_IMAGE or CBEIF_SELECTEDIMAGE:
        // none drawn, I_IMAGENONE; not measured.)
        Self { image: -2, selected: -2, overlay: 0, indent: 0 }
    }
}

impl ExItem {
    /// The fields of `mask` that are the parent's (callbacks).
    fn callbacks(&self, mask: u32) -> u32 {
        let mut asked = 0;
        for (flag, value) in [(CBEIF_IMAGE, self.image), (CBEIF_SELECTEDIMAGE, self.selected), (CBEIF_OVERLAY, self.overlay), (CBEIF_INDENT, self.indent)] {
            if mask & flag != 0 && value == CALLBACK {
                asked |= flag;
            }
        }
        asked
    }

    /// The item with the fields of `mask` from COMBOBOXEXITEM's.
    pub fn merged(mut self, mask: u32, fields: [i32; 4]) -> Self {
        if mask & CBEIF_IMAGE != 0 {
            self.image = fields[0];
        }
        if mask & CBEIF_SELECTEDIMAGE != 0 {
            self.selected = fields[1];
        }
        if mask & CBEIF_OVERLAY != 0 {
            self.overlay = fields[2];
        }
        if mask & CBEIF_INDENT != 0 {
            self.indent = fields[3];
        }
        self
    }
}

#[derive(Default)]
struct ExState {
    list: u32,
    /// Its images' width.
    width: i32,
    items: Vec<ExItem>,
    /// The field's own item (iItem -1).
    field: Option<ExItem>,
    flags: ExFlags,
}

/// What a ComboBoxEx32 keeps beside its items (#2362): its extended
/// style (CBES_EX_*), whether its Edit's text changed since the program
/// was last told (CBEM_HASEDITCHANGED), whether CBEN_BEGINEDIT was sent
/// and no CBEN_ENDEDIT has ended it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ExFlags {
    pub style: u32,
    pub changed: bool,
    pub editing: bool,
    /// Its ComboBox has the focus, or its Edit in that has.
    pub focus: bool,
}

/// `hwnd`'s flags, as `f` leaves them.
pub fn flags<R>(ctx: &ApiContext, hwnd: u32, f: impl FnOnce(&mut ExFlags) -> R) -> R {
    with_state(ctx, hwnd, |s| f(&mut s.flags))
}

/// Each ComboBoxEx32's image list and items' images, by window.
#[derive(Default)]
struct ComboExImages(std::collections::BTreeMap<u32, ExState>);

fn with_state<R>(ctx: &ApiContext, hwnd: u32, f: impl FnOnce(&mut ExState) -> R) -> R {
    let mut shared = ctx.shared.borrow_mut();
    f(shared.ext.get_mut::<ComboExImages>().0.entry(hwnd).or_default())
}

/// The image list CBEM_SETIMAGELIST gave `hwnd` (0: none).
pub fn image_list(ctx: &ApiContext, hwnd: u32) -> u32 {
    ctx.shared.borrow_mut().ext.get_mut::<ComboExImages>().0.get(&hwnd).map_or(0, |s| s.list)
}

/// The images' size of `list` (ImageList_GetIconSize), (0, 0) without one.
pub fn image_size(ctx: &ApiContext, memory: &mut dyn GuestMemory, list: u32) -> (i32, i32) {
    if list == 0 {
        return (0, 0);
    }
    let out = user::scratch(ctx, 8);
    if out == 0 {
        return (0, 0);
    }
    let _ = memory.write_u64(out, 0);
    let ok = comctl(ctx, memory, "ImageList_GetIconSize", &[list, out, out + 4]);
    let size = (memory.read_u32(out).unwrap_or(0) as i32, memory.read_u32(out + 4).unwrap_or(0) as i32);
    user::free_scratch(ctx, out);
    if ok == 0 {
        (0, 0)
    } else {
        size
    }
}

fn comctl(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u32]) -> u32 {
    crate::win32::dispatch_with_memory(ctx, memory, "COMCTL32.dll", &crate::kernel::pe::ImportName::ByName(name.into()), args, 0).map_or(0, |o| o.value)
}

/// CBEM_SETIMAGELIST: keep `list`, answer the one before; the edit moves
/// right of the images and the rows are as high as an image at least.
pub fn set_image_list(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, list: u32) -> u32 {
    let (width, _) = image_size(ctx, memory, list);
    keep_image_list(ctx, memory, hwnd, list, width)
}

/// `list`, whose images are `width` wide, is `hwnd`'s from now on.
pub(super) fn keep_image_list(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, list: u32, width: i32) -> u32 {
    let before = with_state(ctx, hwnd, |s| {
        s.width = width;
        core::mem::replace(&mut s.list, list)
    });
    super::combo_ex_inner::layout(ctx, memory, hwnd);
    redraw(ctx, super::combo_ex_inner::inner_of(ctx, hwnd));
    before
}

/// How far right of a plain combo's the edit and the field's text are:
/// the images' width and the gap, with an image list (not with
/// CBES_EX_NOEDITIMAGEINDENT, #2362).
pub fn field_shift(ctx: &ApiContext, hwnd: u32) -> i32 {
    match ctx.shared.borrow_mut().ext.get_mut::<ComboExImages>().0.get(&hwnd) {
        Some(s) if s.list != 0 && s.flags.style & super::combo_ex_inner::CBES_EX_NOEDITIMAGEINDENT == 0 => s.width + TEXT_GAP,
        _ => 0,
    }
}

/// An item inserted at `at` with `item`'s images.
pub fn insert(ctx: &ApiContext, hwnd: u32, at: usize, item: ExItem) {
    with_state(ctx, hwnd, |s| {
        let at = at.min(s.items.len());
        s.items.insert(at, item);
    });
}

/// Item `at` gone (CB_DELETESTRING).
pub fn remove(ctx: &ApiContext, hwnd: u32, at: usize) {
    with_state(ctx, hwnd, |s| {
        if at < s.items.len() {
            s.items.remove(at);
        }
    });
}

/// Every item gone (CB_RESETCONTENT).
pub fn clear(ctx: &ApiContext, hwnd: u32) {
    with_state(ctx, hwnd, |s| s.items.clear());
}

/// The window gone: its state with it.
pub fn forget(ctx: &ApiContext, hwnd: u32) {
    ctx.shared.borrow_mut().ext.get_mut::<ComboExImages>().0.remove(&hwnd);
}

/// Item `at`'s images as stored (callbacks unanswered).
pub fn stored(ctx: &ApiContext, hwnd: u32, at: usize) -> Option<ExItem> {
    ctx.shared.borrow_mut().ext.get_mut::<ComboExImages>().0.get(&hwnd).and_then(|s| s.items.get(at).copied())
}

/// CBEM_SETITEM's images for item `at`; -1: the field's own item, which
/// the field shows while no item is selected (7-Zip File Manager sets its
/// address bar's folder so, iItem -1 with its icon as both images).
pub fn set(ctx: &ApiContext, hwnd: u32, at: i32, mask: u32, fields: [i32; 4]) {
    with_state(ctx, hwnd, |s| {
        if at < 0 {
            s.field = Some(s.field.unwrap_or_default().merged(mask, fields));
        } else if let Some(item) = s.items.get_mut(at as usize) {
            *item = item.merged(mask, fields);
        }
    });
}

/// The field's own item (CBEM_SETITEM -1), if set.
pub fn field_item(ctx: &ApiContext, hwnd: u32) -> Option<ExItem> {
    ctx.shared.borrow_mut().ext.get_mut::<ComboExImages>().0.get(&hwnd).and_then(|s| s.field)
}

/// NMCOMBOBOXEX's size and where its item is, for this process's width.
pub fn nm_layout(x64: bool) -> (u32, u32) {
    let header = crate::win32::x64::NMHDR.size(x64);
    (header + super::combo_ex::COMBOBOXEXITEM.size(x64), header)
}

/// Send CBEN_`code` (NMCOMBOBOXEX) for item `index` to the parent with
/// `mask` and `item`'s fields; the item block's answer afterwards (None
/// with no parent). `wide_code`/`ansi_code`: as the parent wants.
fn notify(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, codes: (i32, i32), mask: u32, index: i32, item: ExItem, data: u64) -> Option<(u32, [i32; 4])> {
    let (parent, id) = ctx.shared.borrow().gui.window(hwnd).filter(|w| w.parent != 0).map(|w| (w.parent, w.id))?;
    let wide = super::combo_ex::notifies_wide(ctx, parent);
    let x64 = memory.ptr_size() == 8;
    let (size, at) = nm_layout(x64);
    let block = user::scratch(ctx, size);
    if block == 0 {
        return None;
    }
    let _ = memory.write_bytes(block, &vec![0u8; size as usize]);
    let nmhdr = crate::win32::x64::View::new(memory, &crate::win32::x64::NMHDR, block);
    let code = if wide { codes.0 } else { codes.1 } as u32;
    for (field, value) in [hwnd, id, code].into_iter().enumerate() {
        nmhdr.set(memory, field, value);
    }
    let view = crate::win32::x64::View::new(memory, &super::combo_ex::COMBOBOXEXITEM, block + at);
    view.set(memory, 0, mask);
    view.set(memory, 1, index as u32);
    // (CBEN_GETDISPINFO's indent is 0 for I_INDENTCALLBACK; CBEN_INSERTITEM
    // says -1.)
    let indent = if codes.0 == -807 { item.indent.max(0) } else { item.indent };
    for (field, value) in [(4, item.image), (5, item.selected), (6, item.overlay), (7, indent)] {
        view.set(memory, field, value as u32);
    }
    view.set_wide(memory, 8, data);
    send(ctx, memory, parent, 0x004E, id, block);
    let answer = (view.get32(memory, 0), [4, 5, 6, 7].map(|field| view.get32(memory, field) as i32));
    user::free_scratch(ctx, block);
    Some(answer)
}

/// CBEN_INSERTITEM (the item as given, `at` where it went).
pub fn notify_inserted(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, mask: u32, at: i32, item: ExItem, data: u64) {
    notify(ctx, memory, hwnd, (-801, -801), mask, at, item, data);
}

/// CBEN_DELETEITEM (mask CBEIF_LPARAM, the item's lParam).
pub fn notify_deleted(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, at: i32, data: u64) {
    notify(ctx, memory, hwnd, (-802, -802), CBEIF_LPARAM, at, ExItem { image: 0, selected: 0, overlay: 0, indent: 0 }, data);
}

/// Item `index`'s images and indent, its callbacks answered by the parent
/// (CBEN_GETDISPINFOW/A) when `mask` wants one of them: Windows asks all
/// of the item's callback fields at once (mask 0x17 for an item whose
/// text, images and indent are callbacks, whatever was wanted). Kept with
/// CBEIF_DI_SETITEM.
pub fn resolved(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, index: usize, mask: u32) -> Option<ExItem> {
    let item = stored(ctx, hwnd, index)?;
    if item.callbacks(mask) == 0 {
        return Some(item);
    }
    let asked = item.callbacks(CBEIF_IMAGE | CBEIF_SELECTEDIMAGE | CBEIF_OVERLAY | CBEIF_INDENT);
    let data = ctx.shared.borrow().gui.window(super::combo::list_of(ctx, hwnd)).and_then(|w| w.control.items.get(index).map(|i| i.1)).unwrap_or(0);
    let Some((answer_mask, fields)) = notify(ctx, memory, hwnd, (-807, -800), asked, index as i32, item, data) else { return Some(item) };
    let answered = item.merged(asked, fields);
    if answer_mask & CBEIF_DI_SETITEM != 0 {
        with_state(ctx, hwnd, |s| {
            if let Some(kept) = s.items.get_mut(index) {
                *kept = answered;
            }
        });
    }
    Some(answered)
}

/// Draw image `image` of `list` at (x, y) of `hdc`, selected or not.
fn draw(ctx: &ApiContext, memory: &mut dyn GuestMemory, list: u32, image: i32, overlay: i32, hdc: u32, x: i32, y: i32, selected: bool) {
    if image < 0 {
        return;
    }
    // (INDEXTOOVERLAYMASK of a 1-based overlay.)
    let overlay = if (1..=4).contains(&overlay) { (overlay as u32) << 8 } else { 0 };
    let style = ILD_TRANSPARENT | overlay | if selected { ILD_SELECTED } else { 0 };
    comctl(ctx, memory, "ImageList_Draw", &[list, image as u32, hdc, x as u32, y as u32, style]);
}

/// Whether `hwnd` is a ComboBoxEx32.
pub fn is_combo_ex(ctx: &ApiContext, hwnd: u32) -> bool {
    ctx.shared.borrow().gui.window(hwnd).is_some_and(|w| w.class.eq_ignore_ascii_case("ComboBoxEx32"))
}

/// The field's image: the selected item's iSelectedImage at
/// (IMAGE_LEFT, 3), centred in a field higher than it, selected while the
/// combo has the focus. Whether it drew one.
pub fn draw_field(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, hdc: u32, height: i32) -> bool {
    let list = image_list(ctx, hwnd);
    if list == 0 {
        return false;
    }
    let combo_list = super::combo::list_of(ctx, hwnd);
    let selected = ctx.shared.borrow().gui.window(combo_list).map_or(-1, |w| w.control.selected);
    // (No item selected: the field's own item, its iSelectedImage, else
    // its iImage; not measured beyond 7-Zip's equal pair.)
    let item = if selected >= 0 {
        resolved(ctx, memory, hwnd, selected as usize, CBEIF_SELECTEDIMAGE | CBEIF_OVERLAY)
    } else {
        field_item(ctx, hwnd).map(|f| if f.selected < 0 { ExItem { selected: f.image, ..f } } else { f })
    };
    let Some(item) = item else { return false };
    let (_, ih) = image_size(ctx, memory, list);
    let focused = {
        let shared = ctx.shared.borrow();
        let focus = shared.gui.focus_hwnd;
        focus == hwnd || (focus != 0 && (focus == super::combo::edit_of(ctx, hwnd) || focus == super::combo_ex_inner::inner_of(ctx, hwnd)))
    };
    let y = 3 + ((height - 6 - ih) / 2).max(0);
    draw(ctx, memory, list, item.selected, item.overlay, hdc, IMAGE_LEFT, y, focused);
    true
}

/// A dropped list's row of a ComboBoxEx: where its text starts and the
/// image drawn left of it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Row {
    pub text_x: i32,
    pub image_x: i32,
    pub image: i32,
    pub overlay: i32,
    pub selected: bool,
}

/// The rows of `list_window` (a ComboBoxEx's ComboLBox) from `first`,
/// `count` of them, `selected` the selected one; None when its combo is
/// no ComboBoxEx or has no image list.
pub fn rows(ctx: &ApiContext, memory: &mut dyn GuestMemory, list_window: u32, first: usize, count: usize, selected: i32) -> Option<(u32, (i32, i32), Vec<Row>)> {
    // (The list is the control's ComboBox's, #2362.)
    let inner = ctx.shared.borrow().gui.window(list_window).map(|w| w.control.combo_of).filter(|&c| c != 0)?;
    let combo = super::combo_ex_inner::holder(ctx, inner)?;
    let list = image_list(ctx, combo);
    if list == 0 {
        return None;
    }
    let size = image_size(ctx, memory, list);
    let mut out = Vec::new();
    for index in first..first + count {
        let is_selected = index as i32 == selected;
        let want = CBEIF_INDENT | CBEIF_OVERLAY | if is_selected { CBEIF_SELECTEDIMAGE } else { CBEIF_IMAGE };
        let Some(item) = resolved(ctx, memory, combo, index, want) else { break };
        let image_x = IMAGE_LEFT + INDENT_STEP * item.indent.max(0);
        out.push(Row { text_x: image_x + size.0 + TEXT_GAP, image_x, image: if is_selected { item.selected } else { item.image }, overlay: item.overlay, selected: is_selected });
    }
    Some((list, size, out))
}

/// Draw `rows`' images, `height` high rows from y `top`.
pub fn draw_rows(ctx: &ApiContext, memory: &mut dyn GuestMemory, hdc: u32, list: u32, size: (i32, i32), rows: &[Row], top: i32, height: i32) {
    for (n, row) in rows.iter().enumerate() {
        let y = top + n as i32 * height + ((height - size.1) / 2).max(0);
        draw(ctx, memory, list, row.image, row.overlay, hdc, row.image_x, y, row.selected);
    }
}
