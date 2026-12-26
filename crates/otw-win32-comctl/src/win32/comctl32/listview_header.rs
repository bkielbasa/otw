//! The list view's column header (#534) and label editing (#532).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

// ── The column header (#534) and label editing (#532) ──────────────────

/// The list's header shows no sort buttons (its titles are not clicked).
pub(super) const LVS_NOSORTHEADER: u32 = 0x8000;
/// The user may edit an item's label in place.
pub(super) const LVS_EDITLABELS: u32 = 0x200;
pub(super) const LVS_EX_HEADERDRAGDROP: u32 = 0x10;
/// The header shown in every view, not only in report view (#627).
pub(super) const LVS_EX_HEADERINALLVIEWS: u32 = 0x0200_0000;
/// An overflow button on the header when its titles do not fit, in a
/// view other than report view with LVS_EX_HEADERINALLVIEWS (#627).
pub(super) const LVS_EX_COLUMNOVERFLOW: u32 = 0x8000_0000;
/// A column's drop-down part was clicked (#627): NMLISTVIEW's iSubItem.
pub(super) const LVN_COLUMNDROPDOWN: u32 = -164i32 as u32;
/// The header's overflow button was clicked (#627): iSubItem the first
/// column not shown whole.
pub(super) const LVN_COLUMNOVERFLOWCLICK: u32 = -166i32 as u32;
pub(super) const LVN_COLUMNCLICK: u32 = -108i32 as u32;
const LVN_BEGINLABELEDITA: u32 = -105i32 as u32;
const LVN_BEGINLABELEDITW: u32 = -175i32 as u32;
const LVN_ENDLABELEDITA: u32 = -106i32 as u32;
const LVN_ENDLABELEDITW: u32 = -176i32 as u32;
pub(super) const LVIF_TEXT: u32 = 0x1;
pub(super) const LVIF_PARAM: u32 = 0x4;
pub(super) const LVIF_STATE: u32 = 0x8;
/// The timer of a slow second click on a label (the double-click time:
/// a double click is no edit).
pub(super) const EDIT_TIMER: u32 = 0x4C45;
pub(super) const EN_KILLFOCUS: u32 = 0x0200;
pub(super) const VK_RETURN: u32 = 0x0D;
pub(super) const VK_ESCAPE: u32 = 0x1B;
pub(super) const VK_F2: u32 = 0x71;

/// The list's header, if it has one (a window still).
pub(super) fn header_of(ctx: &ApiContext, hwnd: u32) -> u32 {
    let header = ctx.shared.borrow().gui.ext.find::<Controls>().and_then(|c| c.list_views.get(&hwnd)).map_or(0, |l| l.header);
    if header != 0 && ctx.shared.borrow().gui.window(header).is_some() { header } else { 0 }
}

/// Send the header a message through its window procedure (a program may
/// have subclassed it), or straight to OTW's when it has none.
pub(super) fn send_header(ctx: &ApiContext, memory: &mut dyn GuestMemory, header: u32, msg: u32, wparam: u32, lparam: u32) -> u32 {
    if ctx.shared.borrow().gui.wndproc_for(header).is_some() {
        user::send(ctx, memory, header, msg, wparam, lparam)
    } else {
        crate::win32::header::header_proc(ctx, memory, header, msg, wparam, lparam)
    }
}

/// Make the list's header (SysHeader32) if it has none, with its columns:
/// as Windows' list view does in report view, or for its first column.
/// Its buttons are clicked unless LVS_NOSORTHEADER, and a divider dragged
/// resizes as it goes (HDS_FULLDRAG). 0 if it cannot be made.
pub(super) fn ensure_header(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32) -> u32 {
    let existing = header_of(ctx, hwnd);
    if existing != 0 {
        return existing;
    }
    let Some((style, font)) = ctx.shared.borrow().gui.window(hwnd).map(|w| (w.style, w.font)) else { return 0 };
    use crate::win32::header::{HDS_BUTTONS, HDS_DRAGDROP, HDS_FULLDRAG};
    let buttons = if style & LVS_NOSORTHEADER == 0 { HDS_BUTTONS } else { 0 };
    // LVS_EX_HEADERDRAGDROP: its titles are dragged to reorder (#605).
    let drag = if with_list(ctx, hwnd, |list| list.ex_style & LVS_EX_HEADERDRAGDROP != 0) { HDS_DRAGDROP } else { 0 };
    let params = user::CreateParams { class: "SysHeader32".into(), style: 0x4000_0000 | HDS_FULLDRAG | buttons | drag, parent: hwnd, ..Default::default() };
    let header = user::create_window(ctx, memory, params);
    if header == 0 {
        return 0;
    }
    if let Some(window) = ctx.shared.borrow_mut().gui.window_mut(header) {
        window.font = font;
    }
    let columns = with_list(ctx, hwnd, |list| {
        list.header = header;
        list.columns.clone()
    });
    crate::win32::header::with_header(ctx, header, |h| {
        for (index, (title, width)) in columns.into_iter().enumerate() {
            h.insert(index, crate::win32::header::HeaderItem { text: title, width, fmt: crate::win32::header::HDF_STRING, image: -1, ..Default::default() }, None);
        }
    });
    layout_header(ctx, memory, hwnd);
    header
}

/// Place the header over the list's columns: at its top, as wide as the
/// list (left of its scroll bar), its font's height; shown in report
/// view without LVS_NOCOLUMNHEADER, else hidden.
pub(super) fn layout_header(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32) {
    let header = header_of(ctx, hwnd);
    if header == 0 {
        return;
    }
    let shown = header_shown(ctx, hwnd);
    let report = view_of(ctx, hwnd) == LVS_REPORT;
    // LVS_EX_COLUMNOVERFLOW: the header's overflow button (HDS_OVERFLOW)
    // in the other views (#627); report view scrolls instead.
    let overflow = !report && with_list(ctx, hwnd, |list| list.ex_style & (LVS_EX_COLUMNOVERFLOW | LVS_EX_HEADERINALLVIEWS) == LVS_EX_COLUMNOVERFLOW | LVS_EX_HEADERINALLVIEWS);
    if let Some(window) = ctx.shared.borrow_mut().gui.window_mut(header) {
        let bit = crate::win32::header::HDS_OVERFLOW;
        window.style = if overflow { window.style | bit } else { window.style & !bit };
    }
    let height = crate::win32::header::layout_height(ctx, header);
    // As wide as the client area and what is scrolled out at its left,
    // where it starts (#881: the list's bars are outside its client).
    let (width, _) = client_size(ctx, hwnd);
    let left = if report { with_list(ctx, hwnd, |list| list.left) } else { 0 };
    let now = ctx.shared.borrow().gui.window(header).map(|w| (w.x, w.y, w.width, w.height, w.visible));
    let Some((x, y, w, h, visible)) = now else { return };
    if (x, y, w, h) != (-left, 0, width + left, height) {
        // SWP_NOZORDER | SWP_NOACTIVATE
        user::set_window_pos(ctx, memory, header, 0, -left, 0, width + left, height, 0x4 | 0x10);
    }
    if visible != shown {
        user::show_window(ctx, memory, header, if shown { 8 } else { 0 });
    }
}

/// A header's style changed (WM_STYLECHANGED, #634): when it is a list
/// view's, the list lays it out again (HDS_FILTERBAR makes it higher)
/// and its rows follow.
pub fn header_restyled(ctx: &ApiContext, memory: &mut dyn GuestMemory, header: u32) {
    let parent = ctx.shared.borrow().gui.window(header).map_or(0, |w| w.parent);
    if parent == 0 || header_of(ctx, parent) != header {
        return;
    }
    layout_header(ctx, memory, parent);
    invalidate_control(ctx, parent);
}

/// The columns as the header has them (titles and widths), after it
/// changed: the header is what the user drags and what a program may
/// change itself (HDM_SETITEM).
pub(super) fn sync_columns(ctx: &ApiContext, hwnd: u32) {
    let header = header_of(ctx, hwnd);
    if header == 0 {
        return;
    }
    let items = crate::win32::header::with_header(ctx, header, |h| h.items.iter().map(|i| (i.text.clone(), i.width)).collect::<Vec<_>>());
    let changed = with_list(ctx, hwnd, |list| list.columns != items && {
        list.columns = items;
        true
    });
    if changed {
        invalidate_control(ctx, hwnd);
    }
}

/// Change column `index` through the header (HDM_SETITEMW, whose
/// HDN_ITEMCHANGING the parent may refuse), then take the header's
/// columns; whether it changed.
pub(super) fn change_column(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, header: u32, index: usize, change: &crate::win32::header::Change) -> bool {
    let x64 = memory.ptr_size() == 8;
    let block = user::scratch(ctx, change.room(x64));
    if block == 0 {
        return false;
    }
    change.write(memory, block, true);
    let done = send_header(ctx, memory, header, crate::win32::header::HDM_SETITEMW, index as u32, block) != 0;
    user::free_scratch(ctx, block);
    sync_columns(ctx, hwnd);
    done
}

/// LVM_SETCOLUMNWIDTH: `requested` pixels, or measured
/// (LVSCW_AUTOSIZE, LVSCW_AUTOSIZE_USEHEADER), or under 0 the rest of the
/// list; through the header when there is one.
pub(super) fn set_column_width(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, column: usize, requested: i32) -> bool {
    let full = client_size(ctx, hwnd).0;
    let measured = matches!(requested, LVSCW_AUTOSIZE | LVSCW_AUTOSIZE_USEHEADER).then(|| autosize_width(ctx, memory, hwnd, column, requested)).flatten();
    let Some(width) = with_list(ctx, hwnd, |list| {
        let others: i32 = list.columns.iter().enumerate().filter(|(i, _)| *i != column).map(|(_, c)| c.1).sum();
        list.columns.get(column).map(|_| match measured {
            Some(width) => width,
            None if requested < 0 => (full - others).max(40),
            None => requested,
        })
    }) else {
        return false;
    };
    let header = header_of(ctx, hwnd);
    if header != 0 {
        let change = crate::win32::header::Change { mask: crate::win32::header::HDI_WIDTH, width, ..Default::default() };
        return change_column(ctx, memory, hwnd, header, column, &change);
    }
    with_list(ctx, hwnd, |list| list.columns[column].1 = width);
    invalidate_control(ctx, hwnd);
    true
}

/// A header's notification to the list (WM_NOTIFY from its header): a
/// title clicked is LVN_COLUMNCLICK, then the notification goes on to the
/// list's parent; a column resized is taken from the header; a divider
/// double-clicked autosizes its column; a title dragged only with
/// LVS_EX_HEADERDRAGDROP. Every one goes on to the list's parent (in its
/// character set), whose answer is the list's, as Windows does.
/// `nmhdr` whole: the header's (OTW's), or one a 64-bit program sends above
/// 4 GiB (Round 20 of #2028).
pub(super) fn header_notification(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, nmhdr: u64) -> u32 {
    use crate::win32::header::{self as hd, NMHEADER, NMH_CODE, NMH_ITEM};
    let view = crate::win32::x64::View::new_at(memory, &NMHEADER, nmhdr);
    let code = hd::wide_code(view.get32(memory, NMH_CODE));
    let item = view.get32(memory, NMH_ITEM) as i32;
    match code {
        hd::HDN_ITEMCHANGEDW => sync_columns(ctx, hwnd),
        hd::HDN_ITEMCLICKW => {
            notify_list(ctx, memory, hwnd, LVN_COLUMNCLICK, -1, item as u32, 0, 0);
        }
        hd::HDN_DIVIDERDBLCLICKW => {
            if item >= 0 {
                set_column_width(ctx, memory, hwnd, item as usize, LVSCW_AUTOSIZE);
            }
        }
        hd::HDN_BEGINDRAG if with_list(ctx, hwnd, |list| list.ex_style & LVS_EX_HEADERDRAGDROP == 0) => return 1,
        // A column dropped (#605): the header moves it once this returns
        // FALSE; the rows follow its order when they are drawn.
        hd::HDN_ENDDRAG => invalidate_control(ctx, hwnd),
        // The header's custom drawing is the list's own (a program
        // subclassing the list sees it, as WinForms' OwnerDraw
        // DrawColumnHeader does); its parent is not told, as on Windows
        // (#607).
        hd::NM_CUSTOMDRAW => return 0,
        hd::HDN_GETDISPINFOW => return forward_dispinfo(ctx, memory, hwnd, nmhdr),
        // A column's drop-down part (LVCFMT_SPLITBUTTON, the header's
        // HDF_SPLITBUTTON) and the overflow button (#627): the list's own
        // notifications, the column in iSubItem; the header's are not
        // handed on.
        hd::HDN_DROPDOWN => {
            notify_list(ctx, memory, hwnd, LVN_COLUMNDROPDOWN, -1, item as u32, 0, 0);
            return 0;
        }
        hd::HDN_OVERFLOWCLICK => {
            notify_list(ctx, memory, hwnd, LVN_COLUMNOVERFLOWCLICK, -1, item as u32, 0, 0);
            return 0;
        }
        // A key on the header: the list keeps it, as Windows' does (Wine's
        // tests, listview.c test_header_notification2, which pass there);
        // so a tracking start, a double click and a filter's edit (#636).
        hd::HDN_ITEMKEYDOWN | hd::HDN_BEGINTRACKW | hd::HDN_ITEMDBLCLICKW | hd::HDN_BEGINFILTEREDIT | hd::HDN_ENDFILTEREDIT => return 0,
        // The first column's checkbox (LVS_EX_CHECKBOXES, HDF_CHECKBOX):
        // the list ticks or unticks every row and the checkbox itself
        // (#636); the parent is not told of the click.
        hd::HDN_ITEMSTATEICONCLICK => {
            if item == 0 {
                check_all(ctx, memory, hwnd);
            }
            return 0;
        }
        _ => {}
    }
    forward_header(ctx, memory, hwnd, nmhdr, code)
}

/// The header's checkbox over the first column clicked (#636): with
/// LVS_EX_CHECKBOXES every row ticked (or all unticked when it was
/// ticked), the parent told of each (LVN_ITEMCHANGED), and the header's
/// HDF_CHECKED set to match.
fn check_all(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32) {
    use crate::win32::header::{self as hd, HDF_CHECKBOX, HDF_CHECKED};
    let header = header_of(ctx, hwnd);
    if header == 0 || with_list(ctx, hwnd, |list| list.ex_style & LVS_EX_CHECKBOXES == 0) {
        return;
    }
    let Some(fmt) = hd::with_header(ctx, header, |h| h.items.first().map(|i| i.fmt)) else { return };
    if fmt & HDF_CHECKBOX == 0 {
        return;
    }
    let checked = fmt & HDF_CHECKED == 0;
    let state = if checked { 2 << 12 } else { 1 << 12 };
    // A virtual list's rows' checks are its program's (LVS_OWNERDATA).
    if !with_list(ctx, hwnd, |list| list.items.is_virtual()) {
        let count = with_list(ctx, hwnd, |list| list.items.len());
        for index in 0..count {
            set_state(ctx, memory, hwnd, index, state, LVIS_STATEIMAGEMASK);
        }
    }
    let change = hd::Change { mask: hd::HDI_FORMAT, fmt: if checked { fmt | HDF_CHECKED } else { fmt & !HDF_CHECKED }, ..Default::default() };
    change_column(ctx, memory, hwnd, header, 0, &change);
}

/// Hand the header's HDN_GETDISPINFO on to the list's parent (#607): an
/// NMHDDISPINFO in its character set (an ANSI parent fills a buffer of
/// its own), and its answer (mask, text, image) back into the header's.
fn forward_dispinfo(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, nmhdr: u64) -> u32 {
    use crate::win32::header::{NMHDDISPINFO, NMHDI_CCH, NMHDI_IMAGE, NMHDI_MASK, NMHDI_TEXT};
    let parent = ctx.shared.borrow().gui.window(hwnd).map_or(0, |w| w.parent);
    if parent == 0 {
        return 0;
    }
    const CAPACITY: u32 = 260;
    let size = NMHDDISPINFO.size(memory.ptr_size() == 8);
    let Some(bytes) = memory.read_bytes_at(nmhdr, size as usize) else { return 0 };
    let block = user::scratch(ctx, size + CAPACITY);
    if block == 0 {
        return 0;
    }
    let _ = memory.write_bytes(block, &bytes);
    let wide = crate::win32::controls::notifies_wide(ctx, parent);
    let (original, copy) = (crate::win32::x64::View::new_at(memory, &NMHDDISPINFO, nmhdr), crate::win32::x64::View::new(memory, &NMHDDISPINFO, block));
    let (buffer, capacity) = (original.get32(memory, NMHDI_TEXT), original.get32(memory, NMHDI_CCH));
    copy.set(memory, 2, if wide { crate::win32::header::HDN_GETDISPINFOW } else { crate::win32::header::ansi_code(crate::win32::header::HDN_GETDISPINFOW) });
    if !wide {
        let _ = memory.write_bytes(block + size, &[0]);
        copy.set(memory, NMHDI_TEXT, block + size);
        copy.set(memory, NMHDI_CCH, CAPACITY);
    }
    let id = copy.get32(memory, 1);
    let result = user::send(ctx, memory, parent, WM_NOTIFY, id, block);
    for field in [NMHDI_MASK, NMHDI_IMAGE] {
        let value = copy.get32(memory, field);
        original.set(memory, field, value);
    }
    let at = copy.get32(memory, NMHDI_TEXT);
    if wide {
        original.set(memory, NMHDI_TEXT, at);
    } else if at >= 0x10000 && at != u32::MAX && buffer != 0 && capacity > 0 {
        let text = crate::win32::read_cstr(memory, at);
        let count = text.len().min(capacity as usize - 1);
        unicode::write_wide(memory, buffer, &unicode::ansi_to_wide(&text[..count]), true);
    }
    user::free_scratch(ctx, block);
    result
}

/// Hand a header's notification on to the list's parent: the header's
/// NMHDR (and NMHEADER), its code in the parent's character set.
fn forward_header(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, nmhdr: u64, code: u32) -> u32 {
    let parent = ctx.shared.borrow().gui.window(hwnd).map_or(0, |w| w.parent);
    if parent == 0 {
        return 0;
    }
    let x64 = memory.ptr_size() == 8;
    // HDN_* (HDN_FIRST -300 down to HDN_LAST -399) carry an NMHEADER.
    let hdn = (-399..=-300).contains(&(code as i32));
    let size = if hdn { crate::win32::header::NMHEADER.size(x64) } else { crate::win32::x64::NMHDR.size(x64) };
    let Some(bytes) = memory.read_bytes_at(nmhdr, size as usize) else { return 0 };
    let block = user::scratch(ctx, size);
    if block == 0 {
        return 0;
    }
    let _ = memory.write_bytes(block, &bytes);
    let wide = crate::win32::controls::notifies_wide(ctx, parent);
    let view = crate::win32::x64::View::new(memory, &crate::win32::x64::NMHDR, block);
    view.set(memory, 2, if wide { code } else { crate::win32::header::ansi_code(code) });
    let id = view.get32(memory, 1);
    let result = user::send(ctx, memory, parent, WM_NOTIFY, id, block);
    user::free_scratch(ctx, block);
    result
}

/// Send the parent an NMLVDISPINFO of item `index` (LVN_BEGINLABELEDIT,
/// LVN_ENDLABELEDIT): its lParam and state, and `text` (None: a NULL
/// pszText, an edit cancelled or unchanged), in the parent's character
/// set; the parent's answer.
fn notify_label(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, (wide_code, ansi_code): (u32, u32), index: usize, text: Option<&[u16]>) -> u32 {
    let (parent, id) = match ctx.shared.borrow().gui.window(hwnd) {
        Some(window) if window.parent != 0 => (window.parent, window.id),
        _ => return 0,
    };
    let Some(item) = with_list(ctx, hwnd, |list| list.items.get(index)) else { return 0 };
    let wide = crate::win32::controls::notifies_wide(ctx, parent);
    let x64 = memory.ptr_size() == 8;
    let header = crate::win32::x64::NMHDR.size(x64);
    let size = header + crate::win32::x64::LVITEM.size(x64);
    let chars = text.map_or(0, |t| t.len() as u32 + 1).max(260);
    let block = user::scratch(ctx, size + 2 * chars);
    if block == 0 {
        return 0;
    }
    let _ = memory.write_bytes(block, &vec![0u8; (size + 2 * chars) as usize]);
    let nmhdr = crate::win32::x64::View::new(memory, &crate::win32::x64::NMHDR, block);
    for (field, value) in [hwnd, id, if wide { wide_code } else { ansi_code }].into_iter().enumerate() {
        nmhdr.set(memory, field, value);
    }
    let lvitem = block + header;
    let buffer = block + size;
    let (va, capacity) = match text {
        Some(text) => {
            put_text(memory, buffer, chars, text, wide);
            (buffer, chars)
        }
        None => (0, 0),
    };
    for (field, value) in [(0, LVIF_PARAM | LVIF_STATE | LVIF_TEXT), (1, index as u32), (2, 0), (3, item.state), (4, u32::MAX), (5, va), (6, capacity)] {
        set_lvi(memory, lvitem, field, value);
    }
    // (The item's lParam whole, #2082.)
    set_lvi_param_at(memory, u64::from(lvitem), item.lparam);
    let result = user::send(ctx, memory, parent, WM_NOTIFY, id, block);
    user::free_scratch(ctx, block);
    result
}

pub(super) fn is_window(ctx: &ApiContext, hwnd: u32) -> bool {
    ctx.shared.borrow().gui.window(hwnd).is_some()
}

/// LVM_EDITLABEL: edit item `index`'s label in place. An edit already
/// open ends first (its text kept, as when it loses the focus). The item
/// is selected and focused, an Edit control made over its label with its
/// text, in the list's font, and the parent told (LVN_BEGINLABELEDIT,
/// LVM_GETEDITCONTROL giving the edit meanwhile); unless it refuses
/// (TRUE), the edit is shown with all its text selected and the focus.
/// The edit, or 0.
pub(super) fn begin_label_edit(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, index: usize) -> u32 {
    end_label_edit(ctx, memory, hwnd, true);
    if !is_window(ctx, hwnd) || index >= with_list(ctx, hwnd, |list| list.items.len()) {
        return 0;
    }
    // (Nothing told of an item that is the focused one and the only one
    // selected already: lv2398.c "real-edit", the timer of a click on
    // its label tells LVN_BEGINLABELEDIT alone, #2398.)
    let alone = with_list(ctx, hwnd, |list| list.items.selected_count() == 1 && list.items.state(index).unwrap_or(0) & (LVIS_SELECTED | LVIS_FOCUSED) == LVIS_SELECTED | LVIS_FOCUSED);
    if !alone {
        set_selection(ctx, memory, hwnd, index);
    }
    ensure_visible(ctx, hwnd, index);
    // (An icon view comes to the item as its bars follow it.)
    sync_list_scroll(ctx, memory, hwnd);
    let Some(rects) = item_rects(ctx, memory, hwnd, index) else { return 0 };
    let text = display_text(ctx, memory, hwnd, index, 0);
    let font = ListFont::of(ctx, hwnd);
    let (client_width, _) = client_size(ctx, hwnd);
    let label = rects.label;
    let width = (font.width(&text) + 24).max(label.width()).max(40).min((client_width - label.left).max(40));
    // WS_CHILD | WS_BORDER | ES_AUTOHSCROLL: hidden until the parent
    // agrees.
    let params = user::CreateParams {
        class: "Edit".into(),
        // (The label whole, #717.)
        title: unicode::wide_to_ansi(&text),
        title_wide: Some(text.clone()),
        style: 0x4000_0000 | 0x0080_0000 | 0x80,
        x: label.left,
        y: label.top - 1,
        width,
        height: label.height() + 2,
        parent: hwnd,
        ..Default::default()
    };
    let edit = user::create_window(ctx, memory, params);
    if edit == 0 {
        return 0;
    }
    let proc_va = ctx.builtin_proc("OTW_LabelEditProc");
    let list_font = ctx.shared.borrow().gui.window(hwnd).map_or(0, |w| w.font);
    if let Some(window) = ctx.shared.borrow_mut().gui.window_mut(edit) {
        if proc_va != 0 {
            window.wndproc = proc_va;
        }
        window.font = list_font;
    }
    with_list(ctx, hwnd, |list| list.edit = Some(LabelEdit { hwnd: edit, item: index, ending: false }));
    if notify_label(ctx, memory, hwnd, (LVN_BEGINLABELEDITW, LVN_BEGINLABELEDITA), index, Some(&text)) != 0 {
        if is_window(ctx, hwnd) {
            with_list(ctx, hwnd, |list| list.edit = None);
        }
        user::destroy_window(ctx, memory, edit);
        return 0;
    }
    if !is_window(ctx, hwnd) || !is_window(ctx, edit) {
        return 0;
    }
    user::show_window(ctx, memory, edit, 5);
    user::set_focus(ctx, memory, edit);
    user::send(ctx, memory, edit, 0x00B1, 0, u32::MAX); // EM_SETSEL: all of it
    edit
}

/// End the label being edited: the parent is told (LVN_ENDLABELEDIT)
/// with the edit's text when `save` and it differs from the item's, else
/// with none (Escape, LVM_CANCELEDITLABEL, the same text); the item takes
/// the text when the parent answers TRUE. Then the edit goes, the focus
/// back to the list if the edit had it. Whether the parent took it.
pub(super) fn end_label_edit(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, save: bool) -> bool {
    if !is_window(ctx, hwnd) {
        return false;
    }
    let edit = with_list(ctx, hwnd, |list| match &mut list.edit {
        Some(edit) if !edit.ending => {
            edit.ending = true;
            Some(*edit)
        }
        _ => None,
    });
    let Some(edit) = edit else { return false };
    let typed = save.then(|| ctx.shared.borrow().gui.window(edit.hwnd).map(crate::win32::controls::edit_units)).flatten();
    let current = display_text(ctx, memory, hwnd, edit.item, 0);
    let changed = typed.filter(|text| *text != current);
    let taken = notify_label(ctx, memory, hwnd, (LVN_ENDLABELEDITW, LVN_ENDLABELEDITA), edit.item, changed.as_deref()) != 0;
    if !is_window(ctx, hwnd) {
        return false;
    }
    if taken {
        if let Some(text) = changed {
            // A virtual list's labels, and those the parent gives, are the
            // parent's to keep.
            let set = with_list(ctx, hwnd, |list| list.items.kept_mut(edit.item).filter(|item| !item.is_callback(0)).map(|item| item.set_text(0, Some(text))));
            if set.is_some() {
                resort_label(ctx, hwnd, edit.item);
            }
        }
    }
    with_list(ctx, hwnd, |list| list.edit = None);
    if ctx.shared.borrow().gui.focus_hwnd == edit.hwnd {
        user::set_focus(ctx, memory, hwnd);
    }
    if is_window(ctx, edit.hwnd) {
        user::destroy_window(ctx, memory, edit.hwnd);
    }
    invalidate_control(ctx, hwnd);
    taken
}

/// Start or stop the slow-click timer.
pub(super) fn edit_timer(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, on: bool) {
    let thread = memory.current_thread();
    let mut shared = ctx.shared.borrow_mut();
    shared.gui.timers.retain(|t| !(t.hwnd == hwnd && t.id == u64::from(EDIT_TIMER)));
    if on {
        // (The double-click time: lv2398.c "after", the list's timer 500
        // ms after the click and, after SetDoubleClickTime(200), 200.)
        let wait = user::session_small::double_click_time();
        let due = shared.ticks() + u64::from(wait);
        shared.gui.timers.push(crate::win32::GuestTimer { hwnd, thread, id: u64::from(EDIT_TIMER), interval: wait, proc_va: 0, due });
    }
}

/// The Edit control of a label being edited (comctl32 subclasses it so):
/// Enter ends the edit keeping its text, Escape without; it wants every
/// key, so a dialog's IsDialogMessage leaves Enter and Escape to it.
/// Losing the focus ends it too (EN_KILLFOCUS, to the list).
pub fn label_edit_proc(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, msg: u32, wparam: u32, lparam: u32) -> u32 {
    match msg {
        // WM_GETDLGCODE: DLGC_WANTARROWS | DLGC_WANTALLKEYS
        0x0087 => 0x1 | 0x4,
        0x0100 if wparam == VK_RETURN || wparam == VK_ESCAPE => {
            let parent = ctx.shared.borrow().gui.window(hwnd).map_or(0, |w| w.parent);
            // A header's filter typed in place (#608), or a label.
            if crate::win32::header::is_header(ctx, parent) {
                crate::win32::header::end_filter_edit(ctx, memory, parent, wparam == VK_RETURN);
            } else if crate::win32::datetime::is_date_picker(ctx, parent) {
                // A date picker's typed date (DTS_APPCANPARSE, #626).
                crate::win32::datetime::end_user_string(ctx, memory, parent, wparam == VK_RETURN);
            } else {
                end_label_edit(ctx, memory, parent, wparam == VK_RETURN);
            }
            0
        }
        // WM_CHAR of Enter and Escape: nothing to type.
        0x0102 if wparam == VK_RETURN || wparam == VK_ESCAPE => 0,
        _ => crate::win32::controls::control_proc(ctx, memory, "OTW_EditProc", hwnd, msg, wparam, lparam),
    }
}
