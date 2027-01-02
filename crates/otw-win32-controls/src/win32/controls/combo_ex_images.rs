//! ComboBoxEx32's items (#2423) and their images (#2214), as Windows has
//! them (`scripts/windows-oracle/cbex2214.c`, run 51825337041, and
//! `cbex2423.c`, run 51942550719: Server 2025 and 2022, x86 and x64,
//! common controls 5.82 and 6):
//!
//! - The control keeps each item itself: its text, images, indent and
//!   lParam. Its ComboBox, an owner-drawn list without strings, has for
//!   each item a pointer to the control's record of it (CB_GETITEMDATA of
//!   the ComboBox: memory of the process's it can read, one for each
//!   item, the same while the item lives, whatever is inserted before it
//!   or set in it).
//! - CBEM_SETIMAGELIST moves the edit right by the images' width and 4
//!   (version 5: 3,5 to 23,5; version 6: 4,5 to 24,5).
//! - A text, an image or an indent that is LPSTR_TEXTCALLBACK,
//!   I_IMAGECALLBACK or I_INDENTCALLBACK (-1) is the parent's:
//!   CBEN_GETDISPINFO (NMCOMBOBOXEX: NMHDR and the item: x64 at 24, 80
//!   bytes; x86 at 12, 48) asks it each time the item is drawn (all of
//!   the item's callback fields at once, mask 0x17 for an item whose
//!   text, images and indent are callbacks) or its text is wanted (mask
//!   1: CB_GETLBTEXT, CB_GETLBTEXTLEN, CB_FINDSTRINGEXACT, CBEM_GETITEM),
//!   pszText a buffer of 260 characters, the item's stored values in it
//!   (an indent 0). CBEIF_DI_SETITEM keeps the answers.
//! - CBEN_INSERTITEM follows an insert (the item as given, iItem where
//!   it went), CBEN_DELETEITEM a delete (mask CBEIF_LPARAM).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

pub(super) const CBEIF_TEXT: u32 = 0x1;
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
/// From a row's left to the image.
pub(super) const IMAGE_LEFT: i32 = 3;
/// From the image's right to the text (and to the edit).
pub(super) const TEXT_GAP: i32 = 4;
const ILD_TRANSPARENT: u32 = 0x1;
const ILD_SELECTED: u32 = 0x4;
/// The characters of CBEN_GETDISPINFO's text buffer.
const TEXT_ROOM: u32 = 260;
/// The bytes of the block an item's record is for the program.
const RECORD_BYTES: u32 = 64;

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
        // -1, heidi2804.c's `items`, #2855.)
        Self { image: -1, selected: -1, overlay: 0, indent: 0 }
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

/// An item as the control keeps it: its images and indent, its text
/// (None: LPSTR_TEXTCALLBACK, the parent's) and its lParam.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Record {
    pub item: ExItem,
    pub text: Option<Vec<u16>>,
    pub data: u64,
}

impl Default for Record {
    /// (An item the ComboBox was given behind the control's back has no
    /// record: no text, version 5.82; cbex2362.c's "risk" runs.)
    fn default() -> Self {
        Self { item: ExItem::default(), text: Some(Vec::new()), data: 0 }
    }
}

#[derive(Default)]
struct ExState {
    list: u32,
    /// Its images' width.
    width: i32,
    /// The items' records by what the ComboBox has as each one's data
    /// (the record's address in the program's memory).
    records: std::collections::BTreeMap<u64, Record>,
    /// How many records were made without a block of memory.
    blockless: u64,
    /// The field's own item and lParam (iItem -1).
    field: Option<(ExItem, u64)>,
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

/// Each ComboBoxEx32's image list and items, by window.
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

/// How far right of a plain combo's the edit is: the images' width and
/// the gap, with an image list (not with CBES_EX_NOEDITIMAGEINDENT,
/// #2362).
pub fn field_shift(ctx: &ApiContext, hwnd: u32) -> i32 {
    match ctx.shared.borrow_mut().ext.get_mut::<ComboExImages>().0.get(&hwnd) {
        Some(s) if s.list != 0 && s.flags.style & super::combo_ex_inner::CBES_EX_NOEDITIMAGEINDENT == 0 => s.width + TEXT_GAP,
        _ => 0,
    }
}

/// What the control's ComboBox has as the data of its item `index`: the
/// address of the control's record of it (None: no such item).
pub(super) fn token_at(ctx: &ApiContext, hwnd: u32, index: usize) -> Option<u64> {
    let list = super::combo::list_of(ctx, hwnd);
    ctx.shared.borrow().gui.window(list).filter(|_| list != hwnd)?.control.items.get(index).map(|item| item.1)
}

/// How many items the control's ComboBox has.
pub(super) fn count(ctx: &ApiContext, hwnd: u32) -> usize {
    let list = super::combo::list_of(ctx, hwnd);
    ctx.shared.borrow().gui.window(list).filter(|_| list != hwnd).map_or(0, |w| w.control.items.len())
}

/// A record kept for a new item: what the ComboBox is given as the
/// item's data, a block of the program's memory (the record's contents
/// there are OTW's own: zeroes).
pub(super) fn keep(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, record: Record) -> u64 {
    let block = user::scratch(ctx, RECORD_BYTES);
    if block != 0 {
        let _ = memory.write_bytes(block, &[0; RECORD_BYTES as usize]);
    }
    with_state(ctx, hwnd, |s| {
        let token = if block != 0 {
            u64::from(block)
        } else {
            // (No memory for it: an address of nothing, like no other.)
            s.blockless += 1;
            0xFFFF_0000_0000 + 16 * s.blockless
        };
        s.records.insert(token, record);
        token
    })
}

/// The record `token` is gone (its item was deleted): what it was.
pub(super) fn release(ctx: &ApiContext, hwnd: u32, token: u64) -> Option<Record> {
    let record = with_state(ctx, hwnd, |s| s.records.remove(&token))?;
    if let Ok(block) = u32::try_from(token) {
        user::free_scratch(ctx, block);
    }
    Some(record)
}

/// The window gone: its state and its records with it.
pub fn forget(ctx: &ApiContext, hwnd: u32) {
    let state = ctx.shared.borrow_mut().ext.get_mut::<ComboExImages>().0.remove(&hwnd);
    for token in state.into_iter().flat_map(|s| s.records.into_keys()) {
        if let Ok(block) = u32::try_from(token) {
            user::free_scratch(ctx, block);
        }
    }
}

/// The record `token` names (None: none of the control's).
pub(super) fn record_of(ctx: &ApiContext, hwnd: u32, token: u64) -> Option<Record> {
    with_state(ctx, hwnd, |s| s.records.get(&token).cloned())
}

/// Item `index` as the control keeps it (None: no such item; an item
/// without a record: one with no text).
pub(super) fn record(ctx: &ApiContext, hwnd: u32, index: usize) -> Option<Record> {
    let token = token_at(ctx, hwnd, index)?;
    Some(record_of(ctx, hwnd, token).unwrap_or_default())
}

/// Item `index`'s record as `f` leaves it; whether there is one.
pub(super) fn change(ctx: &ApiContext, hwnd: u32, index: usize, f: impl FnOnce(&mut Record)) -> bool {
    let Some(token) = token_at(ctx, hwnd, index) else { return false };
    with_state(ctx, hwnd, |s| s.records.get_mut(&token).map(f).is_some())
}

/// Item `at`'s images as stored (callbacks unanswered).
pub fn stored(ctx: &ApiContext, hwnd: u32, at: usize) -> Option<ExItem> {
    record(ctx, hwnd, at).map(|r| r.item)
}

/// CBEM_SETITEM of iItem -1: the field's own item and lParam, which
/// the field shows while no item is selected (7-Zip File Manager sets
/// its address bar's folder so, iItem -1 with its icon as both images;
/// heidi2804.c's `items`, #2855).
pub(super) fn set_field(ctx: &ApiContext, hwnd: u32, mask: u32, fields: [i32; 4], data: Option<u64>) {
    with_state(ctx, hwnd, |s| {
        let (item, before) = s.field.unwrap_or((ExItem::default(), 0));
        s.field = Some((item.merged(mask, fields), data.unwrap_or(before)));
    });
}

/// The field's own item (CBEM_SETITEM -1), if set.
pub fn field_item(ctx: &ApiContext, hwnd: u32) -> Option<ExItem> {
    ctx.shared.borrow_mut().ext.get_mut::<ComboExImages>().0.get(&hwnd).and_then(|s| s.field.map(|(item, _)| item))
}

/// The field's own item and lParam as CBEM_GETITEM(-1) answers them:
/// all 0 before CBEM_SETITEM(-1), and what was set (-1 for an image
/// not set) after (#2855).
pub(super) fn field_stored(ctx: &ApiContext, hwnd: u32) -> (ExItem, u64) {
    ctx.shared
        .borrow_mut()
        .ext
        .get_mut::<ComboExImages>()
        .0
        .get(&hwnd)
        .and_then(|s| s.field)
        .unwrap_or((ExItem { image: 0, selected: 0, overlay: 0, indent: 0 }, 0))
}

/// NMCOMBOBOXEX's size and where its item is, for this process's width.
pub fn nm_layout(x64: bool) -> (u32, u32) {
    let header = crate::win32::x64::NMHDR.size(x64);
    (header + super::combo_ex::COMBOBOXEXITEM.size(x64), header)
}

/// Send CBEN_`code` (NMCOMBOBOXEX) for item `index` to the parent with
/// `mask` and `item`'s fields, and a buffer of `text` characters (0:
/// none) for its text; the item block's answer
/// afterwards: its mask, its images and indent and the text (None with
/// no parent). `codes`: the W and the A code, as the parent wants.
#[allow(clippy::too_many_arguments)]
fn notify(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, codes: (i32, i32), mask: u32, index: i32, item: ExItem, data: u64, text: u32) -> Option<(u32, [i32; 4], Vec<u16>)> {
    let (parent, id) = ctx.shared.borrow().gui.window(hwnd).filter(|w| w.parent != 0).map(|w| (w.parent, w.id))?;
    let wide = sends_wide(ctx, hwnd);
    let x64 = memory.ptr_size() == 8;
    let (size, at) = nm_layout(x64);
    // (The buffer is there whatever the mask asks: cbex2423.c.)
    let room = text * if wide { 2 } else { 1 };
    let block = user::scratch(ctx, size + room);
    if block == 0 {
        return None;
    }
    let _ = memory.write_bytes(block, &vec![0u8; (size + room) as usize]);
    let nmhdr = crate::win32::x64::View::new(memory, &crate::win32::x64::NMHDR, block);
    let code = if wide { codes.0 } else { codes.1 } as u32;
    for (field, value) in [hwnd, id, code].into_iter().enumerate() {
        nmhdr.set(memory, field, value);
    }
    let view = crate::win32::x64::View::new(memory, &super::combo_ex::COMBOBOXEXITEM, block + at);
    view.set(memory, 0, mask);
    view.set(memory, 1, index as u32);
    if room != 0 {
        view.set(memory, 2, block + size);
        view.set(memory, 3, text);
    }
    // (CBEN_GETDISPINFO's indent is 0 for I_INDENTCALLBACK; CBEN_INSERTITEM
    // says -1.)
    let indent = if codes.0 == -807 { item.indent.max(0) } else { item.indent };
    for (field, value) in [(4, item.image), (5, item.selected), (6, item.overlay), (7, indent)] {
        view.set(memory, field, value as u32);
    }
    view.set_wide(memory, 8, data);
    send(ctx, memory, parent, 0x004E, id, block);
    // (The text where pszText points now: the buffer, or the parent's own.)
    let said = match view.get(memory, 2) {
        va if room == 0 || va == 0 => Vec::new(),
        va if wide => crate::win32::unicode::read_wstr_at(memory, va),
        va => crate::win32::unicode::ansi_to_wide(&crate::win32::read_cstr_at(memory, va)),
    };
    let answer = (view.get32(memory, 0), [4, 5, 6, 7].map(|field| view.get32(memory, field) as i32), said);
    user::free_scratch(ctx, block);
    Some(answer)
}

/// CBEN_INSERTITEM (the item as given, `at` where it went).
pub fn notify_inserted(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, mask: u32, at: i32, item: ExItem, data: u64) {
    notify(ctx, memory, hwnd, (-801, -801), mask, at, item, data, 0);
}

/// CBEN_DELETEITEM (mask CBEIF_LPARAM, the item's lParam).
pub fn notify_deleted(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, at: i32, data: u64) {
    notify(ctx, memory, hwnd, (-802, -802), CBEIF_LPARAM, at, ExItem { image: 0, selected: 0, overlay: 0, indent: 0 }, data, 0);
}

/// Item `index` as it shows: its images and indent and its text, the
/// callbacks among the fields of `mask` answered by the parent
/// (CBEN_GETDISPINFOW/A). An image or indent wanted that is a callback:
/// Windows asks all of the item's callback fields at once (mask 0x17 for
/// an item whose text, images and indent are callbacks and are all
/// wanted; 0x16 once its text is kept, or with no text wanted); its text
/// alone wanted: mask 1. Kept with
/// CBEIF_DI_SETITEM. The text's buffer has 260 characters.
pub fn shown(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, index: usize, mask: u32) -> Option<(ExItem, Vec<u16>)> {
    shown_in(ctx, memory, hwnd, index, mask, TEXT_ROOM)
}

/// [`shown`] with a buffer of `room` characters for a callback's text
/// (CBEM_GETITEM's: as many as its caller's cchTextMax).
pub(super) fn shown_in(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, index: usize, mask: u32, room: u32) -> Option<(ExItem, Vec<u16>)> {
    let Record { item, text, data } = record(ctx, hwnd, index)?;
    let text_asked = if text.is_none() { mask & CBEIF_TEXT } else { 0 };
    let asked = text_asked | if item.callbacks(mask) != 0 { item.callbacks(CBEIF_IMAGE | CBEIF_SELECTEDIMAGE | CBEIF_OVERLAY | CBEIF_INDENT) } else { 0 };
    if asked == 0 {
        return Some((item, text.unwrap_or_default()));
    }
    let Some((answer_mask, fields, said)) = notify(ctx, memory, hwnd, (-807, -800), asked, index as i32, item, data, room) else { return Some((item, text.unwrap_or_default())) };
    let answered = item.merged(asked, fields);
    let text = if asked & CBEIF_TEXT != 0 { said } else { text.unwrap_or_default() };
    if answer_mask & CBEIF_DI_SETITEM != 0 {
        change(ctx, hwnd, index, |r| {
            r.item = answered;
            if asked & CBEIF_TEXT != 0 {
                r.text = Some(text.clone());
            }
        });
    }
    Some((answered, text))
}

/// Item `index`'s text, a callback's asked of the parent (None: no such
/// item).
pub(super) fn text_of(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, index: usize) -> Option<Vec<u16>> {
    shown(ctx, memory, hwnd, index, CBEIF_TEXT).map(|(_, text)| text)
}

/// Draw image `image` of `list` at (x, y) of `hdc`, selected or not.
#[allow(clippy::too_many_arguments)]
pub(super) fn draw(ctx: &ApiContext, memory: &mut dyn GuestMemory, list: u32, image: i32, overlay: i32, hdc: u32, x: i32, y: i32, selected: bool) {
    if image < 0 || list == 0 {
        return;
    }
    // (INDEXTOOVERLAYMASK of a 1-based overlay.)
    let overlay = if (1..=4).contains(&overlay) { (overlay as u32) << 8 } else { 0 };
    let style = ILD_TRANSPARENT | overlay | if selected { ILD_SELECTED } else { 0 };
    comctl(ctx, memory, "ImageList_Draw", &[list, image as u32, hdc, x as u32, y as u32, style]);
}

/// Whether `hwnd` is a ComboBoxEx32.
pub fn is_combo_ex(ctx: &ApiContext, hwnd: u32) -> bool {
    ctx.shared.borrow().gui.window(hwnd).is_some_and(|w| w.is_control("ComboBoxEx32"))
}
