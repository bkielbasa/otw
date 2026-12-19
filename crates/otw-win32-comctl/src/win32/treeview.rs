//! The tree view control (`SysTreeView32`): a hierarchy of items with
//! normal and state images (installers draw check boxes as state images),
//! expanding and collapsing, single selection, hit testing and the parent
//! notifications programs rely on.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::collections::HashMap;

use crate::win32::{
    comctl32::{draw_texts, ListFont, ListText},
    gdi::sys_color,
    gfx::{self, Rect},
    header::{CDDS_ITEMPOSTPAINT, CDDS_ITEMPREPAINT, CDDS_POSTPAINT, CDDS_PREPAINT, CDRF_NEWFONT, CDRF_NOTIFYITEMDRAW, CDRF_NOTIFYPOSTPAINT, CDRF_SKIPDEFAULT},
    icon,
    unicode, user,
    x64::{View, NMHDR, TVITEM},
    ApiContext, GuestMemory,
};

const TVI_ROOT: u32 = 0xFFFF_0000;
const TVI_FIRST: u32 = 0xFFFF_0001;
const TVI_LAST: u32 = 0xFFFF_0002;
const TVI_SORT: u32 = 0xFFFF_0003;

const TVIF_TEXT: u32 = 0x1;
const TVIF_IMAGE: u32 = 0x2;
const TVIF_PARAM: u32 = 0x4;
const TVIF_STATE: u32 = 0x8;
const TVIF_SELECTEDIMAGE: u32 = 0x20;
const TVIF_CHILDREN: u32 = 0x40;
/// In TVN_GETDISPINFO's answer: keep what it gave, ask no more.
const TVIF_DI_SETITEM: u32 = 0x1000;
/// What an item may leave to its parent (#733): pszText
/// LPSTR_TEXTCALLBACK (or NULL), iImage and iSelectedImage
/// I_IMAGECALLBACK, cChildren I_CHILDRENCALLBACK.
const CALLBACK_MASK_ALL: u32 = TVIF_TEXT | TVIF_IMAGE | TVIF_SELECTEDIMAGE | TVIF_CHILDREN;
/// LPSTR_TEXTCALLBACK's low half (it is (LPSTR)-1 in either layout).
const LPSTR_TEXTCALLBACK: u32 = u32::MAX;
/// I_IMAGECALLBACK and I_CHILDRENCALLBACK.
const I_CALLBACK: i32 = -1;

const TVIS_SELECTED: u32 = 0x2;
const TVIS_BOLD: u32 = 0x10;
const TVIS_DROPHILITED: u32 = 0x8;
const TVIS_EXPANDED: u32 = 0x20;
const TVIS_EXPANDEDONCE: u32 = 0x40;

const TVS_HASBUTTONS: u32 = 0x1;
const TVS_HASLINES: u32 = 0x2;
const TVS_LINESATROOT: u32 = 0x4;
const TVS_SHOWSELALWAYS: u32 = 0x20;
const TVS_CHECKBOXES: u32 = 0x100;
const TVS_NONEVENHEIGHT: u32 = 0x4000;

const WM_NOTIFY: u32 = 0x4E;
const NM_CLICK: u32 = (-2i32) as u32;
const NM_DBLCLK: u32 = (-3i32) as u32;
const NM_RETURN: u32 = (-4i32) as u32;
const TVN_SELCHANGINGA: u32 = (-401i32) as u32;
const TVN_SELCHANGEDA: u32 = (-402i32) as u32;
const TVN_ITEMEXPANDINGA: u32 = (-405i32) as u32;
const TVN_ITEMEXPANDEDA: u32 = (-406i32) as u32;
const TVN_KEYDOWN: u32 = (-412i32) as u32;
/// TVN_ITEMCHANGINGA and TVN_ITEMCHANGEDA (comctl32 6); a Unicode parent
/// hears the W codes, one lower (-417, -419).
const TVN_ITEMCHANGINGA: u32 = (-416i32) as u32;
const TVN_ITEMCHANGEDA: u32 = (-418i32) as u32;
/// NM_TVSTATEIMAGECHANGING (comctl32 6): a check box about to toggle.
const NM_TVSTATEIMAGECHANGING: u32 = (-24i32) as u32;
/// TVN_GETDISPINFOA; the W code (-452) for a Unicode parent.
const TVN_GETDISPINFOA: u32 = (-403i32) as u32;
const TVN_GETDISPINFOW: u32 = (-452i32) as u32;
/// TVM_SETLINECOLOR's "the system's" (COLOR_GRAYTEXT).
const CLR_DEFAULT: u32 = 0xFF00_0000;
/// TVM_SETBKCOLOR's and TVM_SETTEXTCOLOR's "the system's" (-1, #746).
const CLR_NONE: u32 = u32::MAX;

#[derive(Clone, Debug, Default)]
pub struct TreeItem {
    parent: u32,
    children: Vec<u32>,
    /// Its text, as UTF-16 (a W program's whole, #717).
    text: Vec<u16>,
    image: i32,
    selected_image: i32,
    state: u32,
    /// The program's lParam, pointer-sized (a 64-bit program's in full,
    /// #724: TVM_SORTCHILDRENCB hands it back).
    lparam: u64,
    /// cChildren: whether it shows a button though it has no children yet.
    has_children: bool,
    /// What the parent gives when asked (TVN_GETDISPINFO, #733): the
    /// TVIF_TEXT, TVIF_IMAGE, TVIF_SELECTEDIMAGE and TVIF_CHILDREN
    /// that were callbacks; the fields above keep its last answer.
    callback: u32,
}

impl TreeItem {
    /// Its text as UTF-16, as the sorts compare it (#724).
    fn wide_text(&self) -> Vec<u16> {
        self.text.clone()
    }

    /// Make `bit` (TVIF_*) a callback, or not (#733).
    fn set_callback(&mut self, bit: u32, on: bool) {
        if on {
            self.callback |= bit;
        } else {
            self.callback &= !bit;
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct TreeView {
    items: HashMap<u32, TreeItem>,
    roots: Vec<u32>,
    next: u32,
    selected: u32,
    /// The first visible row.
    top: usize,
    /// The pixels of its rows left of its client area: its horizontal
    /// scroll bar's position (#899).
    left: i32,
    /// Each label's width as last measured, with the font and the text
    /// (hashed) it was measured for: the horizontal bar's range is the
    /// widest row's, and a tree filled item by item measures each once.
    widths: HashMap<u32, (u32, u64, i32)>,
    /// Where the widest row measured ends (#1037): the horizontal bar's
    /// range. It grows as rows are measured, and is taken again from the
    /// rows shown only when `rescan` says so; `shown_widest` is the one
    /// the bar was last shown or hidden by (`sync_bars`).
    widest: i32,
    shown_widest: i32,
    rescan: bool,
    /// TVS_NOHSCROLL was given after the tree was made: Windows' tree
    /// goes on as without it (#1037: its bar stays, scrolled or not).
    late_no_hscroll: bool,
    /// Normal and state image lists.
    normal_images: u32,
    state_images: u32,
    /// The state image list a TVS_CHECKBOXES tree made itself (#984; 0:
    /// none), while it is `state_images`.
    own_states: u32,
    /// The image lists' widths (0: not known, 16).
    image_width: i32,
    state_width: i32,
    indent: i32,
    /// The item height TVM_SETITEMHEIGHT gave; 0 while it follows the
    /// font and the images.
    item_height: i32,
    /// A TVM_SORTCHILDRENCB calling the program (#724): another sort
    /// meanwhile fails.
    sorting: bool,
    /// TVM_SETLINECOLOR's colour (a COLORREF); None: COLOR_GRAYTEXT
    /// (#734).
    line_color: Option<u32>,
    /// TVM_SETBKCOLOR's, TVM_SETTEXTCOLOR's and TVM_SETINSERTMARKCOLOR's
    /// colours as given (COLORREFs); None: -1, the system's (#746).
    bk_color: Option<u32>,
    text_color: Option<u32>,
    insert_mark_color: Option<u32>,
    /// TVM_SETINSERTMARK's item (0: none) and whether the mark goes after
    /// it (#755).
    insert_mark: u32,
    insert_after: bool,
    /// The drop target (TVM_SELECTITEM TVGN_DROPHILITE, #754).
    drop: u32,
    /// Incremental search (#733): what was typed, when the last key came
    /// (ms) and the one character typed over and over (0: not so).
    search: Vec<u16>,
    search_at: u64,
    search_char: u16,
}

impl TreeView {
    /// What the rows are drawn on: TVM_SETBKCOLOR's colour, else
    /// COLOR_WINDOW (#746).
    fn back(&self) -> u32 {
        chosen(self.bk_color, 5)
    }

    /// The labels and the button signs: TVM_SETTEXTCOLOR's colour, else
    /// COLOR_WINDOWTEXT (#746).
    fn fore(&self) -> u32 {
        chosen(self.text_color, 8)
    }
}

/// A colour the program set (a COLORREF), as a pixel; the system colour
/// `index` while it set none, or a special one (-1, CLR_DEFAULT).
fn chosen(color: Option<u32>, index: u32) -> u32 {
    match color {
        Some(c) if c >> 24 == 0 => crate::win32::gfx::colorref_to_rgb(c),
        _ => sys_color(index),
    }
}

/// TVM_SETBKCOLOR, TVM_SETTEXTCOLOR, TVM_SETINSERTMARKCOLOR (#746): keep
/// `color` (-1: back to the system's), redraw if it changed and give the
/// old one (`unset` while it was the system's: -1, or the insertion
/// mark's black).
fn set_color(ctx: &ApiContext, hwnd: u32, color: u32, field: fn(&mut TreeView) -> &mut Option<u32>, unset: u32) -> u32 {
    let old = with_tree(ctx, hwnd, |tree| std::mem::replace(field(tree), (color != CLR_NONE).then_some(color)));
    if old != (color != CLR_NONE).then_some(color) {
        invalidate(ctx, hwnd);
    }
    old.unwrap_or(unset)
}

/// The insertion mark's colour until the program sets one: COLOR_BTNTEXT.
fn default_insert_mark() -> u32 {
    crate::win32::gfx::rgb_to_colorref(sys_color(18))
}

fn rd(memory: &mut dyn GuestMemory, va: u32) -> u32 {
    memory.read_u32(va).unwrap_or(0)
}

fn with_tree<R>(ctx: &ApiContext, hwnd: u32, f: impl FnOnce(&mut TreeView) -> R) -> R {
    let mut shared = ctx.shared.borrow_mut();
    let tree = shared.gui.ext.get_mut::<crate::win32::comctl32::Controls>().tree_views.entry(hwnd).or_insert_with(|| TreeView { next: 1, indent: 19, ..TreeView::default() });
    f(tree)
}

fn style(ctx: &ApiContext, hwnd: u32) -> u32 {
    ctx.shared.borrow().gui.window(hwnd).map(|w| w.style).unwrap_or(0)
}

fn text_of(memory: &mut dyn GuestMemory, va: u32, wide: bool) -> Vec<u16> {
    if wide {
        unicode::read_wstr(memory, va)
    } else {
        unicode::ansi_to_wide(&crate::win32::read_cstr(memory, va))
    }
}

/// Apply a TVITEM's fields (mask at 0, state 8, state mask 12, text 16,
/// image 24, selected image 28, children 32, lParam 36) to an item.
fn apply_item(memory: &mut dyn GuestMemory, item: &mut TreeItem, va: u32, wide: bool) {
    // TVITEM in the process's layout: mask, hItem, state, stateMask,
    // pszText, cchTextMax, iImage, iSelectedImage, cChildren, lParam.
    let v = View::new(memory, &TVITEM, va);
    let mask = v.get32(memory, 0);
    // A callback (LPSTR_TEXTCALLBACK, I_IMAGECALLBACK,
    // I_CHILDRENCALLBACK) is asked of the parent when needed; anything
    // else ends one (#733).
    if mask & TVIF_TEXT != 0 {
        let text = v.get32(memory, 4);
        // A NULL pszText is a callback too (Wine's tests: on Windows).
        item.set_callback(TVIF_TEXT, text == 0 || text == LPSTR_TEXTCALLBACK);
        item.text = if text >= 0x10000 && text != LPSTR_TEXTCALLBACK { text_of(memory, text, wide) } else { Vec::new() };
    }
    if mask & TVIF_IMAGE != 0 {
        item.image = v.get32(memory, 6) as i32;
        item.set_callback(TVIF_IMAGE, item.image == I_CALLBACK);
    }
    if mask & TVIF_SELECTEDIMAGE != 0 {
        item.selected_image = v.get32(memory, 7) as i32;
        item.set_callback(TVIF_SELECTEDIMAGE, item.selected_image == I_CALLBACK);
    }
    if mask & TVIF_STATE != 0 {
        let state_mask = v.get32(memory, 3);
        item.state = (item.state & !state_mask) | (v.get32(memory, 2) & state_mask);
    }
    if mask & TVIF_CHILDREN != 0 {
        let children = v.get32(memory, 8) as i32;
        item.set_callback(TVIF_CHILDREN, children == I_CALLBACK);
        item.has_children = children != 0 && children != I_CALLBACK;
    }
    if mask & TVIF_PARAM != 0 {
        item.lparam = v.get(memory, 9);
    }
}

/// Ask the parent for what an item leaves to it (TVN_GETDISPINFO, #733),
/// as Wine's TREEVIEW_UpdateDispInfo: those of `mask` (TVIF_*) that are
/// callbacks, in an NMTVDISPINFO with the item's handle, state and
/// lParam and a buffer of 260 characters for the text. The answer is
/// kept: the text (in the buffer or where pszText points, read as UTF-16
/// if the parent changed the code to TVN_GETDISPINFOW), the images,
/// cChildren, a state it gives (TVIF_STATE with its stateMask); with
/// TVIF_DI_SETITEM they stop being callbacks.
fn dispinfo(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, handle: u32, mask: u32) {
    let Some(item) = with_tree(ctx, hwnd, |tree| tree.items.get(&handle).cloned()) else { return };
    let mask = mask & item.callback;
    if mask == 0 {
        return;
    }
    let (parent, id) = match ctx.shared.borrow().gui.window(hwnd) {
        Some(window) if window.parent != 0 => (window.parent, window.id),
        _ => return,
    };
    let wide = crate::win32::controls::notifies_wide(ctx, parent);
    const CAPACITY: u32 = 260;
    let header = NMHDR.size(memory.ptr_size() == 8);
    let size = header + TVITEM.size(memory.ptr_size() == 8);
    let block = ctx.shared.borrow_mut().heap.alloc(size + 2 * CAPACITY).unwrap_or(0);
    if block == 0 {
        return;
    }
    let _ = memory.write_bytes(block, &vec![0; (size + 2 * CAPACITY) as usize]);
    let nmhdr = View::new(memory, &NMHDR, block);
    for (index, value) in [hwnd, id, notify_code(TVN_GETDISPINFOA, wide)].into_iter().enumerate() {
        nmhdr.set(memory, index, value);
    }
    let tv = View::new(memory, &TVITEM, block + header);
    let children = if item.callback & TVIF_CHILDREN != 0 { I_CALLBACK as u32 } else { u32::from(item.has_children || !item.children.is_empty()) };
    for (index, value) in [(0, mask), (1, handle), (2, item.state), (4, block + size), (5, CAPACITY), (6, item.image as u32), (7, item.selected_image as u32), (8, children)] {
        tv.set(memory, index, value);
    }
    tv.set_wide(memory, 9, item.lparam);
    user::send(ctx, memory, parent, WM_NOTIFY, id, block);
    let answer = tv.get32(memory, 0);
    let text_va = tv.get32(memory, 4);
    let wide_answer = wide || nmhdr.get32(memory, 2) == TVN_GETDISPINFOW;
    let text = if text_va >= 0x10000 && text_va != LPSTR_TEXTCALLBACK { text_of(memory, text_va, wide_answer) } else { Vec::new() };
    let (state, state_mask) = (tv.get32(memory, 2), tv.get32(memory, 3));
    let (image, selected_image, children) = (tv.get32(memory, 6) as i32, tv.get32(memory, 7) as i32, tv.get32(memory, 8) as i32);
    ctx.shared.borrow_mut().heap.free(block);
    with_tree(ctx, hwnd, |tree| {
        let Some(item) = tree.items.get_mut(&handle) else { return };
        // TVM_SETITEM from the parent meanwhile may have ended some.
        let mask = mask & item.callback;
        if mask & TVIF_TEXT != 0 {
            item.text = text;
        }
        if mask & TVIF_IMAGE != 0 {
            item.image = image;
        }
        if mask & TVIF_SELECTEDIMAGE != 0 {
            item.selected_image = selected_image;
        }
        if mask & TVIF_CHILDREN != 0 {
            item.has_children = children != 0 && children != I_CALLBACK;
        }
        if answer & TVIF_STATE != 0 {
            item.state = (item.state & !state_mask) | (state & state_mask);
        }
        if answer & TVIF_DI_SETITEM != 0 {
            item.callback &= !answer;
        }
    });
}

/// Fill a TVITEM from an item, as its mask asks.
fn write_item(memory: &mut dyn GuestMemory, handle: u32, item: &TreeItem, va: u32, wide: bool) {
    let v = View::new(memory, &TVITEM, va);
    let mask = v.get32(memory, 0);
    v.set(memory, 1, handle);
    if mask & TVIF_STATE != 0 {
        let state_mask = v.get32(memory, 3);
        v.set(memory, 2, item.state & state_mask);
    }
    if mask & TVIF_TEXT != 0 {
        let buffer = v.get32(memory, 4);
        let capacity = v.get32(memory, 5) as usize;
        if buffer != 0 && capacity > 0 {
            // UTF-16 for W, the code page's for A, cut to the buffer.
            if wide {
                let count = item.text.len().min(capacity - 1);
                unicode::write_wide(memory, buffer, &item.text[..count], true);
            } else {
                let mut bytes = unicode::wide_to_ansi(&item.text);
                bytes.truncate(capacity - 1);
                bytes.push(0);
                let _ = memory.write_bytes(buffer, &bytes);
            }
        }
    }
    if mask & TVIF_IMAGE != 0 {
        v.set(memory, 6, item.image as u32);
    }
    if mask & TVIF_SELECTEDIMAGE != 0 {
        v.set(memory, 7, item.selected_image as u32);
    }
    if mask & TVIF_CHILDREN != 0 {
        v.set(memory, 8, u32::from(item.has_children || !item.children.is_empty()));
    }
    if mask & TVIF_PARAM != 0 {
        v.set_wide(memory, 9, item.lparam);
    }
}

/// Offsets in an NMTREEVIEW: (action, itemOld, itemNew), after the NMHDR.
fn nmtreeview_offsets(memory: &dyn GuestMemory) -> (u32, u32, u32, u32) {
    let x64 = memory.ptr_size() == 8;
    let header = NMHDR.size(x64);
    let align = if x64 { 8 } else { 4 };
    let old = (header + 4 + align - 1) & !(align - 1);
    let new = old + TVITEM.size(x64);
    (header, old, new, new + TVITEM.size(x64) + 8)
}

/// The rows on screen: (item, depth), expanded children included.
fn rows(tree: &TreeView) -> Vec<(u32, i32)> {
    fn walk(tree: &TreeView, items: &[u32], depth: i32, out: &mut Vec<(u32, i32)>) {
        for &handle in items {
            out.push((handle, depth));
            if let Some(item) = tree.items.get(&handle) {
                if item.state & TVIS_EXPANDED != 0 {
                    walk(tree, &item.children, depth + 1, out);
                }
            }
        }
    }
    let mut out = Vec::new();
    walk(tree, &tree.roots, 0, &mut out);
    out
}

/// Whether the top items have lines and buttons too: TVS_LINESATROOT
/// with TVS_HASLINES or TVS_HASBUTTONS (Wine's "lar").
fn lines_at_root(style: u32) -> bool {
    style & TVS_LINESATROOT != 0 && style & (TVS_HASLINES | TVS_HASBUTTONS) != 0
}

/// Where a row's parts start: (button, state image, image, text). The
/// button's column (its lines, its button) is `indent` wide and ends
/// where the row's own parts start: the state image as wide as its
/// list's images, the image 3 more than its list's, then the label.
///
/// Windows Server 2022 and 2025, comctl32 version 5
/// (`scripts/windows-oracle/tabs917.c`, run 50482346371, kept as
/// `testdata/tabs917-windows.txt`): the first row's label rectangle
/// (TVM_GETITEMRECT) starts at 0 with no style and at 19 with
/// TVS_HASLINES | TVS_LINESATROOT; with an image list of 16 x 16 at 19
/// and 38, with a state image list of 16 at 16 and 35, of 13 and images
/// of 16 at 32 and 51, with images of 32 (the indent 35) at 35 and 70.
/// A TVS_CHECKBOXES tree keeps 16 for its check box whether or not the
/// program set a state image list (#970: "TVS_HASLINES | TVS_LINESATROOT
/// | TVS_HASBUTTONS | TVS_CHECKBOXES", the label at 35, the check box's
/// TVHT_ONITEMSTATEICON from 19).
fn layout(tree: &TreeView, style: u32, depth: i32) -> (i32, i32, i32, i32) {
    let root_offset = i32::from(lines_at_root(style));
    // (Scrolled sideways, the rows start left of the client area, #899.)
    let base = (depth + root_offset) * tree.indent - tree.left;
    let button = base - tree.indent;
    let width = |known: i32| if known > 0 { known } else { 16 };
    let mut x = base;
    let state = x;
    if tree.state_images != 0 || style & TVS_CHECKBOXES != 0 {
        x += state_slot(tree, style);
    }
    let image = x;
    if tree.normal_images != 0 {
        x += width(tree.image_width) + 3;
    }
    (button, state, image, x)
}

/// The width a row keeps for its state image: its list's images', but
/// 16 for a TVS_CHECKBOXES tree's own check boxes (version 6's are 13
/// wide, drawn 3 in, #984) or while it has none yet.
fn state_slot(tree: &TreeView, style: u32) -> i32 {
    let own = tree.state_images == 0 || tree.state_images == tree.own_states;
    if style & TVS_CHECKBOXES != 0 && own {
        CHECK_SLOT
    } else if tree.state_width > 0 {
        tree.state_width
    } else {
        CHECK_SLOT
    }
}

/// The height of every row (#533): what TVM_SETITEMHEIGHT gave, else
/// the font's and the images' as Windows makes it.
fn item_height(ctx: &ApiContext, hwnd: u32) -> i32 {
    let (set, lists) = with_tree(ctx, hwnd, |tree| (tree.item_height, [tree.normal_images, tree.state_images]));
    if set > 0 {
        return set;
    }
    let image = {
        let shared = ctx.shared.borrow();
        let known = shared.ext.get::<crate::win32::commctrl::ImageLists>();
        lists.iter().filter(|&&list| list != 0).filter_map(|list| known.get(list).map(|l| l.height)).max().unwrap_or(0)
    };
    ListFont::of(ctx, hwnd).tree_item_height(image, style(ctx, hwnd) & TVS_NONEVENHEIGHT == 0)
}

/// The rows that fit in the window, at least one.
fn rows_that_fit(ctx: &ApiContext, hwnd: u32) -> usize {
    (client_size(ctx, hwnd).1 / item_height(ctx, hwnd)).max(1) as usize
}

fn invalidate(ctx: &ApiContext, hwnd: u32) {
    let mut shared = ctx.shared.borrow_mut();
    user::invalidate(&mut shared.gui, hwnd, None, true, false);
    shared.gui.mark_dirty();
}

/// Invalidate an item's row alone: its whole width, cut at the client
/// area (#1020). Nothing for an item in a collapsed branch. Windows
/// Server 2025 and 2022, comctl32 5 and 6 (`draw1013.c`, run
/// 50516098386, "tree": GetUpdateRgn right after TVM_SETITEM): a shown
/// row's text, image, lParam or state "0,18..133,36" in a 150 wide
/// tree with its vertical bar, the row partly below the window
/// "0,54..133,60", a hidden item's nothing.
fn invalidate_item(ctx: &ApiContext, hwnd: u32, handle: u32) {
    let row_height = item_height(ctx, hwnd);
    let Some(row) = with_tree(ctx, hwnd, |tree| rows(tree).iter().position(|r| r.0 == handle).map(|row| row as i32 - tree.top as i32)) else {
        return;
    };
    let (width, _) = client_size(ctx, hwnd);
    let mut shared = ctx.shared.borrow_mut();
    user::invalidate(&mut shared.gui, hwnd, Some(Rect::new(0, row * row_height, width, (row + 1) * row_height)), true, false);
    shared.gui.mark_dirty();
}

/// A label's width as measured last: the width kept for its text in the
/// tree's font (version 6's NM_CUSTOMDRAW may have measured it in
/// another, #1020), else measured in `font`.
fn label_width(ctx: &ApiContext, hwnd: u32, handle: u32, text: &[u16], font: &ListFont) -> i32 {
    let font_handle = ctx.shared.borrow().gui.window(hwnd).map_or(0, |w| w.font);
    let kept = with_tree(ctx, hwnd, |tree| tree.widths.get(&handle).filter(|kept| (kept.0, kept.1) == (font_handle, text_key(text))).map(|kept| kept.2));
    kept.unwrap_or_else(|| font.width(text))
}

fn client_size(ctx: &ApiContext, hwnd: u32) -> (i32, i32) {
    ctx.shared
        .borrow()
        .gui
        .window(hwnd)
        .map(|window| {
            let (l, t, r, b) = user::nc_insets(window);
            (window.width - l - r, window.height - t - b)
        })
        .unwrap_or((0, 0))
}

/// Send WM_NOTIFY with an NMTREEVIEW (header, action, old item, new item,
/// point) or a plain NMHDR.
fn notify(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, code: u32, action: u32, old: u32, new: u32) -> u32 {
    let (parent, id) = match ctx.shared.borrow().gui.window(hwnd) {
        Some(window) => (window.parent, window.id),
        None => return 0,
    };
    if parent == 0 {
        return 0;
    }
    let code = notify_code(code, crate::win32::controls::notifies_wide(ctx, parent));
    // NMTREEVIEW in the process's layout.
    let (action_at, old_at, new_at, size) = nmtreeview_offsets(memory);
    let block = ctx.shared.borrow_mut().heap.alloc(size).unwrap_or(0);
    let _ = memory.write_bytes(block, &vec![0; size as usize]);
    let header = View::new(memory, &NMHDR, block);
    for (index, value) in [hwnd, id, code].into_iter().enumerate() {
        header.set(memory, index, value);
    }
    let _ = memory.write_u32(block + action_at, action);
    for (offset, handle) in [(old_at, old), (new_at, new)] {
        if handle == 0 {
            continue;
        }
        let item = with_tree(ctx, hwnd, |tree| tree.items.get(&handle).cloned());
        if let Some(item) = item {
            let _ = memory.write_u32(block + offset, TVIF_HANDLE_ALL);
            // The whole state, as Windows gives it (tree984: itemNew's
            // 1000 at TVN_SELCHANGING, 1002 at TVN_SELCHANGED, #984).
            View::new(memory, &TVITEM, block + offset).set(memory, 3, 0xFFFF);
            write_item(memory, handle, &item, block + offset, false);
        }
    }
    let result = user::send(ctx, memory, parent, WM_NOTIFY, id, block);
    ctx.shared.borrow_mut().heap.free(block);
    result
}

/// The code a TVN_* notification has for a parent that takes Unicode
/// (`wide`, as WM_NOTIFYFORMAT answers): the W twin of an A code that
/// has one (TVN_SELCHANGINGA -401 to TVN_ENDLABELEDITA -411: W is 49
/// lower; a .NET 8 TreeView hears only those, #735); others are the
/// same.
fn notify_code(code: u32, wide: bool) -> u32 {
    let signed = code as i32;
    if wide && (-411..=-401).contains(&signed) {
        (signed - 49) as u32
    } else {
        code
    }
}

/// The fields filled in NMTREEVIEW items.
const TVIF_HANDLE_ALL: u32 = TVIF_STATE | TVIF_PARAM | TVIF_IMAGE | TVIF_SELECTEDIMAGE | 0x10;

fn select(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, handle: u32, action: u32) {
    let old = with_tree(ctx, hwnd, |tree| tree.selected);
    if old == handle {
        return;
    }
    if notify(ctx, memory, hwnd, TVN_SELCHANGINGA, action, old, handle) != 0 {
        return;
    }
    // Each item's state through change_state: version 6 tells
    // TVN_ITEMCHANGING and TVN_ITEMCHANGED for the old item, then the
    // new (#984; the selection goes on whatever they answer).
    for (item, on) in [(old, false), (handle, true)] {
        if let Some(state) = with_tree(ctx, hwnd, |tree| tree.items.get(&item).map(|i| i.state)) {
            change_state(ctx, memory, hwnd, item, if on { state | TVIS_SELECTED } else { state & !TVIS_SELECTED }, true);
        }
    }
    with_tree(ctx, hwnd, |tree| tree.selected = handle);
    notify(ctx, memory, hwnd, TVN_SELCHANGEDA, action, old, handle);
    invalidate(ctx, hwnd);
}

/// What Left or Right does to the selected item.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Sideways {
    Expand,
    Collapse,
    Select(u32),
    Nothing,
}

/// The arrow key along the row. `inward` (Right; Left in a mirrored
/// tree, whose items start at its right) expands a collapsed item and
/// from an expanded one goes to its first child; the other key
/// collapses an expanded item and from a collapsed one, or a leaf, goes
/// to its parent. Windows Server 2022 and 2025 (the MIRROR guest's run
/// 50469810356, #845), a root with one leaf, the root selected: Right,
/// Right, Left, Left, Left, Right give expanded, the leaf, the root,
/// collapsed, nothing, expanded; in a WS_EX_LAYOUTRTL window Left,
/// Left, Right give the same and Right does nothing at first.
fn sideways(tree: &TreeView, selected: u32, inward: bool) -> Sideways {
    let Some(item) = tree.items.get(&selected) else { return Sideways::Nothing };
    let expanded = item.state & TVIS_EXPANDED != 0;
    if inward {
        if expanded {
            item.children.first().map_or(Sideways::Nothing, |&child| Sideways::Select(child))
        } else if item.has_children || !item.children.is_empty() {
            Sideways::Expand
        } else {
            Sideways::Nothing
        }
    } else if expanded && !item.children.is_empty() {
        Sideways::Collapse
    } else if item.parent != 0 {
        Sideways::Select(item.parent)
    } else {
        Sideways::Nothing
    }
}

/// TVE_COLLAPSE 1, TVE_EXPAND 2, TVE_TOGGLE 3.
fn expand(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, handle: u32, how: u32) -> u32 {
    let Some(expanded) = with_tree(ctx, hwnd, |tree| tree.items.get(&handle).map(|i| i.state & TVIS_EXPANDED != 0)) else {
        return 0;
    };
    let want = match how & 3 {
        1 => false,
        2 => true,
        3 => !expanded,
        _ => return 0,
    };
    if want == expanded {
        return 1;
    }
    let action = if want { 2 } else { 1 };
    if notify(ctx, memory, hwnd, TVN_ITEMEXPANDINGA, action, 0, handle) != 0 {
        return 0;
    }
    let style = style(ctx, hwnd);
    with_tree(ctx, hwnd, |tree| {
        if !want {
            let going = rows_under(tree, handle, false);
            rescan_if_widest(tree, style, &going);
        }
        if let Some(item) = tree.items.get_mut(&handle) {
            item.state ^= TVIS_EXPANDED;
            // Expanded once, it keeps TVIS_EXPANDEDONCE (tree984: 1060,
            // collapsed 1040).
            if want {
                item.state |= TVIS_EXPANDEDONCE;
            }
        }
    });
    notify(ctx, memory, hwnd, TVN_ITEMEXPANDEDA, action, 0, handle);
    sync_scroll(ctx, memory, hwnd);
    invalidate(ctx, hwnd);
    1
}

fn delete(tree: &mut TreeView, handle: u32) {
    let Some(item) = tree.items.remove(&handle) else { return };
    for child in item.children {
        delete(tree, child);
    }
    if let Some(parent) = tree.items.get_mut(&item.parent) {
        parent.children.retain(|&c| c != handle);
    }
    tree.roots.retain(|&c| c != handle);
    if tree.selected == handle {
        tree.selected = 0;
    }
    if tree.insert_mark == handle {
        tree.insert_mark = 0;
    }
    if tree.drop == handle {
        tree.drop = 0;
    }
}

/// Whether an item is on a row: its ancestors all expanded.
fn shown(tree: &TreeView, handle: u32) -> bool {
    let mut up = tree.items.get(&handle).map_or(0, |i| i.parent);
    while let Some(item) = tree.items.get(&up) {
        if item.state & TVIS_EXPANDED == 0 {
            return false;
        }
        up = item.parent;
    }
    tree.items.contains_key(&handle)
}

/// Hit-test a client point: (item, TVHT_* flags).
fn hit_test(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, x: i32, y: i32) -> (u32, u32) {
    let style = style(ctx, hwnd);
    let (width, height) = client_size(ctx, hwnd);
    if x < 0 || y < 0 || x >= width || y >= height {
        return (0, 0x1); // TVHT_NOWHERE
    }
    let font = ListFont::of(ctx, hwnd);
    let row_height = item_height(ctx, hwnd);
    // The label's width is its text's: the parent's, for a callback.
    if let Some(handle) = with_tree(ctx, hwnd, |tree| rows(tree).get((y / row_height) as usize + tree.top).map(|r| r.0)) {
        dispinfo(ctx, memory, hwnd, handle, TVIF_TEXT);
    }
    // (The label measured with the tree let go: linking fonts reads the
    // shared state.)
    let found = with_tree(ctx, hwnd, |tree| {
        let rows = rows(tree);
        let row = (y / row_height) as usize + tree.top;
        let &(handle, depth) = rows.get(row)?;
        let item = &tree.items[&handle];
        // A button: TVS_HASBUTTONS, an item with children, not a top
        // item without lines at the root.
        let button = style & TVS_HASBUTTONS != 0 && (item.has_children || !item.children.is_empty()) && (depth > 0 || lines_at_root(style));
        Some((handle, layout(tree, style, depth), item.text.clone(), button))
    });
    let Some((handle, (button, state, image, text), label, has_button)) = found else {
        return (0, 0x1);
    };
    // The parts follow each other without gaps: left of the row's own
    // parts its button's column (TVHT_ONITEMBUTTON for an item with a
    // button, else TVHT_ONITEMINDENT, as all further left is); the
    // state image; the image; the label, to one past its rectangle;
    // then TVHT_ONITEMRIGHT. Windows (tabs917, "Root" 25 wide, TVS_HASLINES |
    // TVS_LINESATROOT | TVS_HASBUTTONS): the root "0:10 19:4 49:20", its
    // leaf "0:8 38:4 65:20"; with images of 16 and state images of 16
    // "0:10 19:40 35:2 54:4 84:20".
    let label_end = text + label_width(ctx, hwnd, handle, &label, &font) + 4;
    // Version 6's check box tree: the row's own parts left of the image
    // answer 3 further right (tree984: "0:8 3:10 22:40 35:4" where
    // version 5 has "0:10 19:40 35:4", #984).
    let shift = if style & TVS_CHECKBOXES != 0 && version6(ctx) && with_tree(ctx, hwnd, |tree| tree.state_images == 0 || tree.state_images == tree.own_states) { CHECK_SLOT - 13 } else { 0 };
    let (button, state) = (button + shift, state + shift);
    let flags = if x < state {
        if has_button && x >= button {
            0x10 // TVHT_ONITEMBUTTON
        } else {
            0x8 // TVHT_ONITEMINDENT
        }
    } else if x < image {
        0x40 // TVHT_ONITEMSTATEICON
    } else if x < text {
        0x2 // TVHT_ONITEMICON
    } else if x <= label_end {
        0x4 // TVHT_ONITEMLABEL
    } else {
        0x20 // TVHT_ONITEMRIGHT
    };
    (handle, flags)
}

/// The tree's scroll bars are its window's own, kept in step with its
/// rows at once when the rows or the window change (an insert, a delete,
/// an expand or collapse, an item's state, the row height, the font, the
/// image lists, WM_SIZE), not at the next paint: GetClientRect right
/// after filling a tree already leaves the bars out (#759, as Wine's
/// TREEVIEW_UpdateScrollBars).
///
/// As on Windows (#881, #899: Server 2022 and 2025, runs 50393678413 and
/// 50468784227): WS_VSCROLL while the rows do not fit, counting rows;
/// WS_HSCROLL while a row of those expanded into view, in sight or not,
/// ends right of the client area, counting pixels from 0 to the widest
/// row's end less one, a page the client's width. Each takes 17 pixels
/// of the other's room, so one may bring the other. Neither bit is kept
/// while it has no use, whatever the tree was made with. TVS_NOSCROLL:
/// no bar; TVS_NOHSCROLL: no horizontal one, and the tree does not
/// scroll sideways. Without the horizontal bar the tree is back at its
/// left.
fn sync_scroll(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32) {
    sync_bars(ctx, memory, hwnd, true);
}

/// `sync_scroll` for what moves the view or paints it (a paint,
/// TVM_SELECTITEM, TVM_ENSUREVISIBLE, the scroll messages): version 5
/// measures the rows but shows or hides the horizontal bar only by the
/// widest row it had at the last change that sizes the tree (#1037:
/// Windows Server 2022 and 2025, `scripts/windows-oracle/tree1037.c`,
/// run 50547136013: a label made wider than the tree brings no bar, and
/// WM_SIZE afterwards brings one for it).
fn sync_scroll_kept(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32) {
    sync_bars(ctx, memory, hwnd, version6(ctx));
}

/// Where a row's label ends, in the rows' coordinates (unscrolled), by
/// its width last measured.
fn row_end(tree: &TreeView, style: u32, handle: u32, depth: i32) -> Option<i32> {
    tree.widths.get(&handle).map(|kept| layout(tree, style, depth).3 + tree.left + kept.2 + 4)
}

/// The tree takes the widest row again from the rows it shows (#1037)
/// when one of `going` (rows deleted or collapsed away) is the widest.
fn rescan_if_widest(tree: &mut TreeView, style: u32, going: &[(u32, i32)]) {
    if going.iter().any(|&(handle, depth)| row_end(tree, style, handle, depth) == Some(tree.widest)) {
        tree.rescan = true;
    }
}

/// The rows under `handle` (itself too when `with_self`) shown now.
fn rows_under(tree: &TreeView, handle: u32, with_self: bool) -> Vec<(u32, i32)> {
    let rows = rows(tree);
    let Some(at) = rows.iter().position(|r| r.0 == handle) else { return Vec::new() };
    let depth = rows[at].1;
    let below = rows[at + 1..].iter().take_while(|r| r.1 > depth).copied();
    if with_self { std::iter::once(rows[at]).chain(below).collect() } else { below.collect() }
}

/// The scroll bars kept in step (`sync_scroll`); `full` false: the
/// horizontal one as the widest row last shown it (`sync_scroll_kept`).
///
/// The horizontal bar's range is the widest row the tree has measured,
/// not the widest it shows (#1037, the same run, comctl32 5 and 6): a
/// label made wider than the tree and then short again, or deleted, or
/// collapsed away, leaves the bar and its range as they were; the widest
/// row is taken again from the rows shown after WM_SETFONT,
/// TVM_SETINDENT (the same indent too), TVM_SETIMAGELIST, TVS_NOHSCROLL
/// taken off, and when the row deleted or collapsed away is the widest.
fn sync_bars(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, full: bool) {
    const TVS_NOSCROLL: u32 = 0x2000;
    let Some((style, font_handle, width, height)) = ctx.shared.borrow().gui.window(hwnd).map(|w| {
        // The room without either bar.
        let (l, t, r, b) = user::nc_insets_for(w.style & !(user::WS_VSCROLL | user::WS_HSCROLL), w.ex_style, false);
        (w.style, w.font, w.width - l - r, w.height - t - b)
    }) else {
        return;
    };
    // The labels not yet measured in this font (with the tree let go:
    // linking fonts reads the shared state).
    let unmeasured: Vec<(u32, Vec<u16>)> = with_tree(ctx, hwnd, |tree| {
        let known = |handle: u32, text: &[u16]| tree.widths.get(&handle).is_some_and(|kept| (kept.0, kept.1) == (font_handle, text_key(text)));
        rows(tree).iter().map(|row| (row.0, &tree.items[&row.0].text)).filter(|(handle, text)| !known(*handle, text)).map(|(handle, text)| (handle, text.clone())).collect()
    });
    let font = ListFont::of(ctx, hwnd);
    let measured: Vec<(u32, u64, i32)> = unmeasured.iter().map(|(handle, text)| (*handle, text_key(text), font.width(text))).collect();
    let (total, widest) = with_tree(ctx, hwnd, |tree| {
        for (handle, key, width) in measured {
            tree.widths.insert(handle, (font_handle, key, width));
        }
        if tree.widths.len() > 2 * tree.items.len() + 16 {
            let items = &tree.items;
            tree.widths.retain(|handle, _| items.contains_key(handle));
        }
        let rows = rows(tree);
        let shown = rows.iter().map(|&(handle, depth)| layout(tree, style, depth).3 + tree.left + tree.widths[&handle].2 + 4).max().unwrap_or(0);
        tree.widest = if std::mem::take(&mut tree.rescan) { shown } else { tree.widest.max(shown) };
        if full {
            tree.shown_widest = tree.widest;
        }
        (rows.len() as i32, tree.shown_widest)
    });
    let row = item_height(ctx, hwnd).max(1);
    let fit = |height: i32| (height / row).max(1);
    let bar = user::SCROLL_SIZE;
    let late = with_tree(ctx, hwnd, |tree| tree.late_no_hscroll);
    let (down, across) = (style & TVS_NOSCROLL == 0, style & TVS_NOSCROLL == 0 && (style & TVS_NOHSCROLL == 0 || late));
    let mut horizontal = across && widest > width;
    let mut vertical = down && total > fit(height - if horizontal { bar } else { 0 });
    if vertical && !horizontal {
        horizontal = across && widest > width - bar;
        vertical = down && total > fit(height - if horizontal { bar } else { 0 });
    }
    user::show_scroll_bar(ctx, memory, hwnd, 0, horizontal);
    user::show_scroll_bar(ctx, memory, hwnd, 1, vertical);
    let visible = fit(height - if horizontal { bar } else { 0 });
    let client = width - if vertical { bar } else { 0 };
    let (top, left) = with_tree(ctx, hwnd, |tree| {
        tree.top = tree.top.min((total - visible).max(0) as usize);
        tree.left = if horizontal { tree.left.clamp(0, (widest - client).max(0)) } else { 0 };
        (tree.top as i32, tree.left)
    });
    if let Some(w) = ctx.shared.borrow_mut().gui.window_mut(hwnd) {
        w.scroll[1] = (0, (total - 1).max(0), top, visible as u32);
        if horizontal {
            w.scroll[0] = (0, widest - 1, left, client.max(0) as u32);
        } else {
            w.scroll[0].2 = 0;
        }
    }
}

/// A label's text as a number, to tell whether its measured width is
/// still its width (FNV-1a).
fn text_key(text: &[u16]) -> u64 {
    text.iter().fold(0xcbf2_9ce4_8422_2325, |hash, &unit| (hash ^ u64::from(unit)).wrapping_mul(0x0000_0100_0000_01b3))
}

/// Scroll so that `top` is the first visible row.
fn scroll_to(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, top: i64) {
    with_tree(ctx, hwnd, |tree| tree.top = top.max(0) as usize);
    sync_scroll_kept(ctx, memory, hwnd);
    invalidate(ctx, hwnd);
}

/// The state image an item shows: state image n is image n of the state
/// list, and 0 is none (so state lists keep a blank image 0, as NSIS's
/// component check boxes do; list views count from 1 instead).
fn state_image(state: u32) -> Option<i32> {
    let index = (state >> 12) & 0xF;
    (index > 0).then_some(index as i32)
}

// ── Check boxes (TVS_CHECKBOXES, #984) ──────────────────────────────────
//
// Windows Server 2025 and 2022, comctl32 version 5 and 6
// (`scripts/windows-oracle/tree984.c`, runs 50505602664, 50506224320
// and 50507401205, kept as `testdata/tree984-windows.txt` and
// `tree984v6-windows.txt`):
//
// * The tree makes a state image list of its own, three images (none,
//   unchecked, checked), 16 x 16 in version 5 and 13 x 13 in version 6,
//   at its first paint or when the style is added with SetWindowLong; not
//   when it is made or filled. A list the program set stays; with none
//   (TVM_SETIMAGELIST 0) the next paint makes another.
// * An item inserted without a state image gets state image 1, and so
//   does every item without one when the style is added.
// * A click on the box (TVHT_ONITEMSTATEICON) tells NM_CLICK and, unless
//   the parent answered it with nonzero, toggles the box without
//   selecting the item; the space bar toggles the selected item's after
//   TVN_KEYDOWN. 1 becomes 2, 2 becomes 1, 3 becomes 2; an item without a
//   state image keeps none. Version 6 first tells
//   NM_TVSTATEIMAGECHANGING (nonzero: no toggle).
// * Version 6 tells TVN_ITEMCHANGING and TVN_ITEMCHANGED round every
//   change of an item's state (TVM_SETITEM, a toggle, the selection's two
//   items, the style's state images; not TVIS_EXPANDED), in any tree;
//   TVN_ITEMCHANGING answered nonzero keeps the old state (but for the
//   selection, which goes on). Version 5 tells neither.
// * Version 5 draws a state image at the bottom of its row, version 6 in
//   the middle; version 6's boxes 3 into their 16 pixels, and a version
//   6 check box tree's hit test runs 3 to the right of the row's own
//   parts (TVHT_ONITEMINDENT 0..3, the button column 3..22).

/// The pixels a row keeps for a check box.
const CHECK_SLOT: i32 = 16;

/// The check boxes' pictures: a palette and rows of letters ('a' the
/// palette's first colour, '.' no pixel). Version 5's as Windows' own
/// list holds them; version 6's (the theme's, edged with alpha) as they
/// come out on COLOR_WINDOW.
const BOX_V5_1: ([u32; 2], [&str; 16]) = (
    [0x808080, 0xFFFFFF],
    [
        "................",
        "................",
        "..aaaaaaaaaaaaa.",
        "..aaaaaaaaaaaaa.",
        "..aabbbbbbbbbaa.",
        "..aabbbbbbbbbaa.",
        "..aabbbbbbbbbaa.",
        "..aabbbbbbbbbaa.",
        "..aabbbbbbbbbaa.",
        "..aabbbbbbbbbaa.",
        "..aabbbbbbbbbaa.",
        "..aabbbbbbbbbaa.",
        "..aabbbbbbbbbaa.",
        "..aaaaaaaaaaaaa.",
        "..aaaaaaaaaaaaa.",
        "................",
    ],
);
const BOX_V5_2: ([u32; 3], [&str; 16]) = (
    [0x808080, 0xFFFFFF, 0x000000],
    [
        "................",
        "................",
        "..aaaaaaaaaaaaa.",
        "..aaaaaaaaaaaaa.",
        "..aabbbbbbbbbaa.",
        "..aabbbbbbbcbaa.",
        "..aabbbbbbccbaa.",
        "..aabcbbbcccbaa.",
        "..aabccbcccbbaa.",
        "..aabcccccbbbaa.",
        "..aabbcccbbbbaa.",
        "..aabbbcbbbbbaa.",
        "..aabbbbbbbbbaa.",
        "..aaaaaaaaaaaaa.",
        "..aaaaaaaaaaaaa.",
        "................",
    ],
);
const BOX_V6_1: ([u32; 10], [&str; 13]) = (
    [0x989898, 0x666666, 0x626262, 0x8F8F8F, 0x8E8E8E, 0x999999, 0xEAEAEA, 0xF3F3F3, 0xE1E1E1, 0x656565],
    [
        ".abcccccccbd.",
        "efghhhhhhhiaa",
        "bihhhhhhhhhgb",
        "chhhhhhhhhhhc",
        "chhhhhhhhhhhc",
        "chhhhhhhhhhhc",
        "chhhhhhhhhhhc",
        "chhhhhhhhhhhc",
        "chhhhhhhhhhhc",
        "chhhhhhhhhhhc",
        "bghhhhhhhhhib",
        "aaihhhhhhhgae",
        ".djcccccccja.",
    ],
);
const BOX_V6_2: ([u32; 16], [&str; 13]) = (
    [0x7F97AD, 0x1063B2, 0x005FB8, 0x708EAA, 0x6F8DAA, 0x8098AE, 0x1063B1, 0x5F9BD3, 0xA0C3E5, 0x5F9BD2, 0x5091CE, 0x609BD3, 0x9FC3E4, 0xDFEBF6, 0x1069BC, 0x8097AE],
    [
        ".abcccccccbd.",
        "ecccccccccccf",
        "bcccccccccccg",
        "ccccccccccccc",
        "ccccccccchccc",
        "ccccccccijccc",
        "ccckcccijcccc",
        "ccclmcijccccc",
        "cccclnjcccccc",
        "cccccoccccccc",
        "bcccccccccccg",
        "fcccccccccccd",
        ".dbcccccccbp.",
    ],
);

/// A picture of letters as an image.
fn picture(palette: &[u32], rows: &[&str]) -> icon::IconImage {
    let width = rows.first().map_or(0, |r| r.len()) as i32;
    let pixels = rows.iter().flat_map(|row| row.bytes().map(|b| (b != b'.').then(|| palette[(b - b'a') as usize]))).collect();
    icon::IconImage { width, height: rows.len() as i32, pixels }
}

/// The three state images a TVS_CHECKBOXES tree makes: none, unchecked,
/// checked; version 6's (`themed`) or 5's.
fn check_images(themed: bool) -> Vec<icon::IconImage> {
    let (unchecked, checked) = if themed {
        (picture(&BOX_V6_1.0, &BOX_V6_1.1), picture(&BOX_V6_2.0, &BOX_V6_2.1))
    } else {
        (picture(&BOX_V5_1.0, &BOX_V5_1.1), picture(&BOX_V5_2.0, &BOX_V5_2.1))
    };
    let blank = icon::IconImage { width: unchecked.width, height: unchecked.height, pixels: vec![None; unchecked.pixels.len()] };
    vec![blank, unchecked, checked]
}

/// No horizontal scroll bar.
const TVS_NOHSCROLL: u32 = 0x8000;

/// Whether the program is a comctl32 version 6 one.
fn version6(ctx: &ApiContext) -> bool {
    ctx.shared.borrow().uxtheme.themed
}

/// A TVS_CHECKBOXES tree without a state image list makes its own.
fn ensure_check_boxes(ctx: &ApiContext, hwnd: u32) {
    if style(ctx, hwnd) & TVS_CHECKBOXES == 0 || with_tree(ctx, hwnd, |tree| tree.state_images != 0) {
        return;
    }
    let images = check_images(version6(ctx));
    let side = images[0].width;
    let mut list = crate::win32::commctrl::ImageList::new(side, side, 0x1 | 0x18, 3, 1); // ILC_MASK | ILC_COLOR24
    list.push(images);
    let handle = crate::win32::commctrl::add_image_list(ctx, list);
    with_tree(ctx, hwnd, |tree| {
        (tree.state_images, tree.own_states, tree.state_width) = (handle, handle, side);
    });
}

/// Send the parent WM_NOTIFY `code` in a block of `size` bytes, its
/// NMHDR filled and the rest by `fill`; its answer.
fn notify_with(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, code: u32, size: u32, fill: impl FnOnce(&mut dyn GuestMemory, u32, u32)) -> u32 {
    let (parent, id) = match ctx.shared.borrow().gui.window(hwnd) {
        Some(window) => (window.parent, window.id),
        None => return 0,
    };
    if parent == 0 {
        return 0;
    }
    let block = ctx.shared.borrow_mut().heap.alloc(size).unwrap_or(0);
    let _ = memory.write_bytes(block, &vec![0; size as usize]);
    let header = View::new(memory, &NMHDR, block);
    for (index, value) in [hwnd, id, code].into_iter().enumerate() {
        header.set(memory, index, value);
    }
    let after = NMHDR.size(memory.ptr_size() == 8);
    fill(memory, block, after);
    let result = user::send(ctx, memory, parent, WM_NOTIFY, id, block);
    ctx.shared.borrow_mut().heap.free(block);
    result
}

/// TVN_ITEMCHANGING (`changing`) or TVN_ITEMCHANGED: NMTVITEMCHANGE
/// { NMHDR, uChanged TVIF_STATE, hItem, uStateNew, uStateOld, lParam }.
fn item_change(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, handle: u32, (old, new): (u32, u32), changing: bool) -> u32 {
    let parent = ctx.shared.borrow().gui.window(hwnd).map_or(0, |w| w.parent);
    let wide = crate::win32::controls::notifies_wide(ctx, parent);
    let code = if changing { TVN_ITEMCHANGINGA } else { TVN_ITEMCHANGEDA };
    let code = if wide { code.wrapping_sub(1) } else { code };
    let lparam = with_tree(ctx, hwnd, |tree| tree.items.get(&handle).map_or(0, |i| i.lparam));
    let x64 = memory.ptr_size() == 8;
    notify_with(ctx, memory, hwnd, code, if x64 { 56 } else { 32 }, |memory, block, at| {
        let item = if x64 { at + 8 } else { at + 4 };
        let _ = memory.write_u32(block + at, TVIF_STATE);
        let _ = memory.write_ptr(block + item, u64::from(handle));
        let after = item + memory.ptr_size();
        let _ = memory.write_u32(block + after, new);
        let _ = memory.write_u32(block + after + 4, old);
        let _ = memory.write_ptr(block + after + 8, lparam);
    })
}

/// Give an item `new` for its state as Windows does: version 6 asks the
/// parent first (TVN_ITEMCHANGING; nonzero keeps the old one unless
/// `insist`) and tells it after (TVN_ITEMCHANGED). Whether it changed.
fn change_state(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, handle: u32, new: u32, insist: bool) -> bool {
    let Some(old) = with_tree(ctx, hwnd, |tree| tree.items.get(&handle).map(|i| i.state)) else {
        return false;
    };
    if old == new {
        return false;
    }
    let v6 = version6(ctx);
    if v6 && item_change(ctx, memory, hwnd, handle, (old, new), true) != 0 && !insist {
        return false;
    }
    with_tree(ctx, hwnd, |tree| {
        if let Some(item) = tree.items.get_mut(&handle) {
            item.state = new;
        }
    });
    if v6 {
        item_change(ctx, memory, hwnd, handle, (old, new), false);
    }
    // Its row (#1020); all of it when the rows below move.
    if (old ^ new) & TVIS_EXPANDED != 0 {
        invalidate(ctx, hwnd);
    } else {
        invalidate_item(ctx, hwnd, handle);
    }
    true
}

/// The state image a check box toggles to: 1 to 2, 2 to 1, 3 to 2.
fn toggled(index: u32) -> u32 {
    index % 2 + 1
}

/// Toggle an item's check box (a click on it, the space bar): version 6
/// asks NM_TVSTATEIMAGECHANGING { NMHDR, hti, iOldStateImageIndex,
/// iNewStateImageIndex } first.
fn toggle(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, handle: u32) {
    if style(ctx, hwnd) & TVS_CHECKBOXES == 0 {
        return;
    }
    let Some(state) = with_tree(ctx, hwnd, |tree| tree.items.get(&handle).map(|i| i.state)) else {
        return;
    };
    let index = (state >> 12) & 0xF;
    if index == 0 {
        return;
    }
    let to = toggled(index);
    if version6(ctx) {
        let x64 = memory.ptr_size() == 8;
        let answer = notify_with(ctx, memory, hwnd, NM_TVSTATEIMAGECHANGING, if x64 { 40 } else { 24 }, |memory, block, at| {
            let _ = memory.write_ptr(block + at, u64::from(handle));
            let after = at + memory.ptr_size();
            let _ = memory.write_u32(block + after, index);
            let _ = memory.write_u32(block + after + 4, to);
        });
        if answer != 0 {
            return;
        }
    }
    change_state(ctx, memory, hwnd, handle, (state & !0xF000) | to << 12, false);
}

/// The style was given TVS_CHECKBOXES: the tree's own list, and state
/// image 1 for every item without one.
fn check_boxes_added(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32) {
    ensure_check_boxes(ctx, hwnd);
    let items = with_tree(ctx, hwnd, |tree| {
        let mut all: Vec<(u32, u32)> = tree.items.iter().map(|(&h, i)| (h, i.state)).collect();
        all.sort_unstable();
        all
    });
    for (handle, state) in items {
        if state & 0xF000 == 0 {
            change_state(ctx, memory, hwnd, handle, state | 0x1000, true);
        }
    }
}

/// Draw a dotted line as a cosmetic PS_ALTERNATE pen does: every other
/// pixel from (x0, y0), the first included, towards (x1, y1), which is
/// not; horizontal or vertical (#734).
fn dotted(p: &mut user::Painter<'_>, (x0, y0): (i32, i32), (x1, y1): (i32, i32), color: u32) {
    let (dx, dy) = ((x1 - x0).signum(), (y1 - y0).signum());
    let (mut x, mut y) = (x0, y0);
    while (x, y) != (x1, y1) {
        p.pixel(x, y, color);
        for _ in 0..2 {
            if (x, y) != (x1, y1) {
                (x, y) = (x + dx, y + dy);
            }
        }
    }
}

/// The lines and the button of the row of `handle` at `depth`, from `top`
/// `row_height` high, as Wine's TREEVIEW_DrawItemLines draws them like
/// Windows (#734): none for a top item but with TVS_LINESATROOT. With
/// TVS_HASLINES, dotted in the line colour: from the label's column left
/// to the middle of the button's, at the row's middle rounded to a dot;
/// up to the row's top unless it is the very first item; down past its
/// bottom while a sibling follows; and down through the row in each
/// ancestor's column whose own sibling follows. The +/- button over
/// them (TVS_HASBUTTONS, an item with children or cChildren), 9 x 9: the
/// theme's glyph in a themed program, else a box in the line colour.
fn draw_lines(p: &mut user::Painter<'_>, tree: &TreeView, style: u32, (handle, depth): (u32, i32), top: i32, row_height: i32, themed: bool) {
    let lar = lines_at_root(style);
    if !lar && depth == 0 {
        return;
    }
    let Some(item) = tree.items.get(&handle) else { return };
    let line = tree.line_color.map_or(sys_color(17), crate::win32::gfx::colorref_to_rgb);
    let siblings = |item: &TreeItem, handle: u32| {
        let list = if item.parent == 0 { &tree.roots } else { tree.items.get(&item.parent).map_or(&tree.roots, |p| &p.children) };
        let at = list.iter().position(|&h| h == handle).unwrap_or(0);
        (at > 0, at + 1 < list.len())
    };
    let column = |depth: i32| layout(tree, style, depth).0;
    let x = column(depth) + tree.indent / 2;
    let mut y = top + row_height / 2;
    let bottom = top + row_height;
    if style & TVS_HASLINES != 0 {
        // On a dot (Wine: +2, not +1, matches Windows pixel for pixel).
        y = (y + 2) & !1;
        dotted(p, (column(depth) + tree.indent, y), (x - 1, y), line);
        let (before, after) = siblings(item, handle);
        if before || item.parent != 0 {
            dotted(p, (x, top), (x, y), line);
        }
        if after {
            dotted(p, (x, y), (x, bottom + 1), line);
        }
        let (mut up, mut up_depth) = (item.parent, depth - 1);
        while let Some(ancestor) = tree.items.get(&up) {
            if siblings(ancestor, up).1 && (lar || up_depth > 0) {
                let ax = column(up_depth) + tree.indent / 2;
                dotted(p, (ax, top), (ax, bottom + 1), line);
            }
            (up, up_depth) = (ancestor.parent, up_depth - 1);
        }
    }
    if style & TVS_HASBUTTONS == 0 || !(item.has_children || !item.children.is_empty()) {
        return;
    }
    let boxed = Rect::sized(x - 4, y - 4, 9, 9);
    let expanded = item.state & TVIS_EXPANDED != 0;
    // TVP_GLYPH: GLPS_CLOSED 1, GLPS_OPENED 2.
    if let Some(look) = themed.then(|| crate::win32::uxtheme::look::look(crate::win32::uxtheme::look::Class::TreeView, 2, if expanded { 2 } else { 1 })).flatten() {
        crate::win32::uxtheme::draw::draw(p, &look, boxed);
        return;
    }
    // Inside, the tree's background; the sign in its text colour (#746).
    p.fill(boxed, tree.back());
    p.hline(boxed.left, boxed.right, boxed.top, line);
    p.hline(boxed.left, boxed.right, boxed.bottom - 1, line);
    p.vline(boxed.left, boxed.top, boxed.bottom, line);
    p.vline(boxed.right - 1, boxed.top, boxed.bottom, line);
    p.hline(x - 2, x + 3, y, tree.fore());
    if !expanded {
        p.vline(x, y - 2, y + 3, tree.fore());
    }
}

/// A label's background (None: the tree's, not filled) and its text's
/// colour, as Wine's TREEVIEW_DrawItem: the drop target
/// (TVIS_DROPHILITED) and the selection of a tree with the focus in
/// COLOR_HIGHLIGHT and COLOR_HIGHLIGHTTEXT; the selection of an
/// unfocused tree on COLOR_BTNFACE in the tree's text colour, but only
/// with TVS_SHOWSELALWAYS: without it, like any other item (#754).
fn label_colors(tree: &TreeView, state: u32, focused: bool, style: u32) -> (Option<u32>, u32) {
    let dropped = state & TVIS_DROPHILITED != 0;
    let selected = state & TVIS_SELECTED != 0 && (focused || style & TVS_SHOWSELALWAYS != 0);
    if dropped || (selected && focused) {
        (Some(sys_color(13)), sys_color(14))
    } else if selected {
        (Some(sys_color(15)), tree.fore())
    } else {
        (None, tree.fore())
    }
}

/// The insertion mark (#755), as Wine's TREEVIEW_DrawItem draws it with a
/// 2-pixel pen: a line at `y` (its row's top + 1 before the item, its
/// bottom - 1 after it) from 2 left of the label to 2 right of its text,
/// and a tick 7 high at each end, like an I-beam on its side.
fn draw_insert_mark(p: &mut user::Painter<'_>, label_left: i32, label_right: i32, y: i32, color: u32) {
    // Wine: left = textOffset - 2, right = textOffset + textWidth + 2,
    // the label being textWidth + 4 wide.
    let (left, right) = (label_left - 2, label_right - 2);
    // A 2-pixel pen covers the row above its line and the line's own.
    p.fill(Rect::new(left - 1, y - 1, right + 1, y + 1), color);
    for x in [left, right] {
        p.fill(Rect::new(x - 1, y - 3, x + 1, y + 4), color);
    }
}

fn paint(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32) {
    // A check box tree's own list comes with its first paint (#984).
    ensure_check_boxes(ctx, hwnd);
    let style = style(ctx, hwnd);
    let (width, height) = client_size(ctx, hwnd);
    let row_height = item_height(ctx, hwnd);
    // The rows shown, a last one cut by the bottom too (#1020: "Third",
    // its row 54..72 in a tree 60 high, is drawn and notified).
    let visible = ((height + row_height - 1) / row_height).max(1) as usize;
    // What the rows shown leave to the parent, asked first (#733).
    for handle in with_tree(ctx, hwnd, |tree| rows(tree).iter().skip(tree.top).take(visible).map(|r| r.0).collect::<Vec<_>>()) {
        dispinfo(ctx, memory, hwnd, handle, CALLBACK_MASK_ALL);
    }
    let ps = user::scratch(ctx, 80);
    let hdc = user::begin_paint(ctx, memory, hwnd, ps);
    let tree = with_tree(ctx, hwnd, |tree| tree.clone());
    let focused = ctx.shared.borrow().gui.focus_hwnd == hwnd;
    let themed = ctx.shared.borrow().uxtheme.themed;
    let rows = rows(&tree);
    let font = ListFont::of(ctx, hwnd);
    let image_top = |list: u32| {
        let height = ctx.shared.borrow().ext.get::<crate::win32::commctrl::ImageLists>().get(&list).map_or(16, |l| l.height);
        (row_height - height) / 2
    };
    // A state image: at the bottom of its row in version 5, in the
    // middle in version 6, and right in its room (version 6's 13 wide
    // check boxes 3 into their 16, #984).
    let state_size = ctx.shared.borrow().ext.get::<crate::win32::commctrl::ImageLists>().get(&tree.state_images).map_or((16, 16), |l| (l.width, l.height));
    let state_top = if themed { (row_height - state_size.1) / 2 } else { row_height - state_size.1 };
    let state_in = (state_slot(&tree, style) - state_size.0).max(0);
    let image_top = image_top(tree.normal_images);
    // The labels shown measured first: linking fonts reads the shared
    // state the painter holds (#717).
    let label_widths: HashMap<u32, i32> = rows.iter().skip(tree.top).take(visible).map(|&(handle, _)| (handle, label_width(ctx, hwnd, handle, &tree.items[&handle].text, &font))).collect();
    // The part to paint (rcPaint).
    let update = crate::win32::x64::View::new(memory, &crate::win32::x64::PAINTSTRUCT, ps).at(2);
    // (Nothing invalid, as a WM_PAINT sent: the whole.)
    let update = crate::win32::gdi::read_rect(memory, update).filter(|r| r.right > r.left && r.bottom > r.top).unwrap_or(Rect::new(0, 0, width, height));
    {
        let mut shared = ctx.shared.borrow_mut();
        user::with_painter(&mut shared, hwnd, true, |p| p.fill(update, tree.back()));
    }
    // NM_CUSTOMDRAW (#1007): the part to paint first; with
    // CDRF_NOTIFYITEMDRAW each row drawn, each that touches the part
    // (#1020), with its label's colours
    // (the parent's answer drawn with, CDRF_SKIPDEFAULT leaving the row
    // out); CDRF_NOTIFYPOSTPAINT after each and after all.
    let draw = TreeDraw::begin(ctx, memory, hwnd, hdc);
    let whole = draw.as_ref().map_or(0, |d| d.ask(ctx, memory, CDDS_PREPAINT, update, None));
    let mut mark = None;
    for (row, &(handle, depth)) in rows.iter().enumerate().skip(tree.top).take(visible) {
        let y = (row - tree.top) as i32 * row_height;
        if whole & CDRF_SKIPDEFAULT != 0 || y >= update.bottom {
            break;
        }
        // (A row ending above the part to paint is left out; one ending
        // at its top is drawn and notified, #1020: "the child's text"
        // repaints 36..54 and notifies the rows 18..36 and 36..54.)
        if y + row_height < update.top {
            continue;
        }
        let item = &tree.items[&handle];
        let (_, state, image, text) = layout(&tree, style, depth);
        let (mut back, mut color) = label_colors(&tree, item.state, focused, style);
        let row_rect = Rect::new(0, y, width, y + row_height);
        let mut item_draw = None;
        if let (Some(d), true) = (&draw, whole & CDRF_NOTIFYITEMDRAW != 0) {
            let shown = item.state & TVIS_SELECTED != 0 && (focused || style & TVS_SHOWSELALWAYS != 0);
            let cd_state = if shown { CDIS_SELECTED } else { 0 } | if shown && focused { CDIS_FOCUS } else { 0 };
            let colours = (gfx::rgb_to_colorref(color), gfx::rgb_to_colorref(back.unwrap_or_else(|| tree.back())));
            let about = TreeDrawItem { handle, state: cd_state, lparam: item.lparam as u32, level: depth };
            let (answer, (text_colour, back_colour)) = d.ask_item(ctx, memory, CDDS_ITEMPREPAINT, row_rect, &about, colours);
            if answer & CDRF_SKIPDEFAULT != 0 {
                continue;
            }
            if text_colour != CLR_DEFAULT {
                color = gfx::colorref_to_rgb(text_colour);
            }
            back = match back_colour {
                CLR_DEFAULT => back,
                CLR_NONE => None,
                c => Some(gfx::colorref_to_rgb(c)),
            };
            item_draw = (answer & CDRF_NOTIFYPOSTPAINT != 0).then_some((about, (text_colour, back_colour)));
        }
        let label = Rect::new(text, y, text + label_widths[&handle] + 4, y + row_height);
        {
            let mut shared = ctx.shared.borrow_mut();
            user::with_painter(&mut shared, hwnd, true, |p| {
                draw_lines(p, &tree, style, (handle, depth), y, row_height, themed);
                if let Some(back) = back {
                    p.fill(label, back);
                }
            });
        }
        // The label, in the tree's font (a TrueType one with its face,
        // #525), after the rest.
        let clip = Rect::new(text, y, width.max(label.right), y + row_height);
        draw_texts(ctx, memory, hwnd, hdc, &font, &[ListText { x: text + 2, y: font.text_top(y, row_height), text: item.text.clone(), clip, color }]);
        let mut images = Vec::new();
        if let (true, Some(index)) = (tree.state_images != 0, state_image(item.state)) {
            images.push((tree.state_images, index, state + state_in, y + state_top));
        }
        if tree.normal_images != 0 {
            let index = if item.state & TVIS_SELECTED != 0 { item.selected_image } else { item.image };
            images.push((tree.normal_images, index, image, y + image_top));
        }
        for (list, index, x, y) in images {
            let image = ctx.shared.borrow().ext.get::<crate::win32::commctrl::ImageLists>().get(&list).and_then(|l| l.images.get(index.max(0) as usize).cloned());
            if let Some(image) = image {
                icon::draw_image(ctx, memory, hdc, x, y, &image, None, false);
            }
        }
        if handle == tree.insert_mark {
            mark = Some((label, y));
        }
        if let (Some(d), Some((about, colours))) = (&draw, item_draw) {
            d.ask_item(ctx, memory, CDDS_ITEMPOSTPAINT, row_rect, &about, colours);
        }
    }
    if let Some((label, y)) = mark {
        let mut shared = ctx.shared.borrow_mut();
        user::with_painter(&mut shared, hwnd, true, |p| {
            draw_insert_mark(p, label.left, label.right, if tree.insert_after { y + row_height - 1 } else { y + 1 }, chosen(tree.insert_mark_color, 18));
        });
    }
    if let Some(d) = draw {
        if whole & CDRF_SKIPDEFAULT == 0 && whole & CDRF_NOTIFYPOSTPAINT != 0 {
            d.ask(ctx, memory, CDDS_POSTPAINT, update, None);
        }
        d.end(ctx);
    }
    user::end_paint(ctx, hwnd, hdc);
    user::free_scratch(ctx, ps);
    // The bars for what the paint measured (a bar brought now
    // invalidates the tree again, #1020; version 5 brings none, #1037).
    sync_scroll_kept(ctx, memory, hwnd);
}

/// NMTVCUSTOMDRAW: NMCUSTOMDRAW, clrText, clrTextBk, iLevel.
const NMTVCUSTOMDRAW: crate::win32::x64::Layout = {
    use crate::win32::x64::F;
    crate::win32::x64::Layout::new(&[F::P, F::P, F::D, F::AlignP, F::D, F::P, F::A(4), F::P, F::D, F::P, F::D, F::D, F::D])
};
const NMTV_TEXT: usize = 10;
const NMTV_TEXTBK: usize = 11;
const NMTV_LEVEL: usize = 12;
const CDIS_SELECTED: u32 = 0x1;
const CDIS_FOCUS: u32 = 0x10;

/// What NM_CUSTOMDRAW says of a row: its item (dwItemSpec), CDIS_*
/// state, lParam and depth (iLevel).
struct TreeDrawItem {
    handle: u32,
    state: u32,
    lparam: u32,
    level: i32,
}

/// One paint's NM_CUSTOMDRAW of a tree view (#1007), as comctl32 5 and 6
/// send it (`scripts/windows-oracle/tips1003.c`, run 50510467198): an
/// NMTVCUSTOMDRAW in the tree's DC, to its parent.
struct TreeDraw {
    hwnd: u32,
    parent: u32,
    id: u32,
    hdc: u32,
    block: u32,
}

impl TreeDraw {
    fn begin(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, hdc: u32) -> Option<Self> {
        let (parent, id) = ctx.shared.borrow().gui.window(hwnd).map(|w| (w.parent, w.id))?;
        if parent == 0 {
            return None;
        }
        let size = NMTVCUSTOMDRAW.size(memory.ptr_size() == 8);
        let block = user::scratch(ctx, size);
        (block != 0).then_some(Self { hwnd, parent, id, hdc, block })
    }

    /// Ask the parent at `stage` of `rect`: the whole tree's (no item), or
    /// a row's with its label's colours (COLORREFs); its answer (CDRF_*)
    /// and the colours as it left them.
    fn ask(&self, ctx: &ApiContext, memory: &mut dyn GuestMemory, stage: u32, rect: Rect, item: Option<(&TreeDrawItem, (u32, u32))>) -> u32 {
        self.send(ctx, memory, stage, rect, item).0
    }

    fn ask_item(&self, ctx: &ApiContext, memory: &mut dyn GuestMemory, stage: u32, rect: Rect, item: &TreeDrawItem, colours: (u32, u32)) -> (u32, (u32, u32)) {
        self.send(ctx, memory, stage, rect, Some((item, colours)))
    }

    fn send(&self, ctx: &ApiContext, memory: &mut dyn GuestMemory, stage: u32, rect: Rect, item: Option<(&TreeDrawItem, (u32, u32))>) -> (u32, (u32, u32)) {
        use crate::win32::header::{NMCD_HDC, NMCD_ITEM, NMCD_LPARAM, NMCD_RECT, NMCD_STAGE, NMCD_STATE, NM_CUSTOMDRAW};
        let size = NMTVCUSTOMDRAW.size(memory.ptr_size() == 8);
        let _ = memory.write_bytes(self.block, &vec![0u8; size as usize]);
        let view = View::new(memory, &NMTVCUSTOMDRAW, self.block);
        for (field, value) in [(0, self.hwnd), (1, self.id), (2, NM_CUSTOMDRAW), (NMCD_STAGE, stage), (NMCD_HDC, self.hdc)] {
            view.set(memory, field, value);
        }
        let _ = crate::win32::gdi::write_rect(memory, view.at(NMCD_RECT), rect);
        if let Some((item, (text, back))) = item {
            for (field, value) in [(NMCD_ITEM, item.handle), (NMCD_STATE, item.state), (NMCD_LPARAM, item.lparam), (NMTV_TEXT, text), (NMTV_TEXTBK, back), (NMTV_LEVEL, item.level as u32)] {
                view.set(memory, field, value);
            }
        }
        let answer = user::send(ctx, memory, self.parent, WM_NOTIFY, self.id, self.block);
        (answer, (view.get32(memory, NMTV_TEXT), view.get32(memory, NMTV_TEXTBK)))
    }

    fn end(self, ctx: &ApiContext) {
        user::free_scratch(ctx, self.block);
    }
}

/// Version 6 measuring an item's label (#1020), as comctl32 6 does on
/// TVM_SETITEM of its text or of TVIS_BOLD: NM_CUSTOMDRAW in a DC of the
/// tree's own (SYSTEM_FONT, then the tree's font for the item), every
/// rectangle empty. CDDS_PREPAINT with no item; with CDRF_NOTIFYITEMDRAW
/// CDDS_ITEMPREPAINT of the item (state 0, its lParam, clrText
/// CLR_NONE, clrTextBk the tree's background, its depth), its
/// CDDS_ITEMPOSTPAINT when that answers CDRF_NOTIFYPOSTPAINT; with
/// CDRF_NOTIFYPOSTPAINT at the first a CDDS_POSTPAINT carrying the item;
/// CDRF_SKIPDEFAULT at the first ends it. The label is as wide as its
/// text in the font the DC holds after CDDS_ITEMPREPAINT answered
/// CDRF_NEWFONT, else in the tree's. Windows Server 2025 and 2022
/// (`draw1013.c`, run 50516098386, "tree", `draw1013v6-windows.txt`):
/// "items CDRF_NEWFONT with a 30-pixel Arial" makes "Second, longer"'s
/// label 22..226; none of it in version 5, for a hidden item, an image,
/// an lParam, cChildren, TVIS_CUT or an unchanged state.
fn measure_item(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, handle: u32) {
    let Some(depth) = with_tree(ctx, hwnd, |tree| rows(tree).iter().find(|r| r.0 == handle).map(|r| r.1)) else {
        return;
    };
    let Some((lparam, text, back)) = with_tree(ctx, hwnd, |tree| tree.items.get(&handle).map(|i| (i.lparam as u32, i.text.clone(), tree.back()))) else {
        return;
    };
    let hdc = crate::win32::gdi::mirror::window_dc(&mut ctx.shared.borrow_mut(), crate::win32::gdi::DcTarget::Window { hwnd, client: true, paint: None });
    let Some(draw) = TreeDraw::begin(ctx, memory, hwnd, hdc) else {
        ctx.shared.borrow_mut().gdi.dcs.remove(&hdc);
        return;
    };
    let none = Rect::default();
    let colours = (CLR_NONE, gfx::rgb_to_colorref(back));
    let whole = draw.ask(ctx, memory, CDDS_PREPAINT, none, None);
    let tree_font = ListFont::of(ctx, hwnd);
    let mut font = None;
    if whole & CDRF_SKIPDEFAULT == 0 {
        if whole & CDRF_NOTIFYITEMDRAW != 0 {
            if let Some(dc) = ctx.shared.borrow_mut().gdi.dcs.get_mut(&hdc) {
                dc.attrs.font = tree_font.handle();
            }
            let about = TreeDrawItem { handle, state: 0, lparam, level: depth };
            let (answer, _) = draw.ask_item(ctx, memory, CDDS_ITEMPREPAINT, none, &about, colours);
            if answer & CDRF_NEWFONT != 0 {
                font = ctx.shared.borrow().gdi.dcs.get(&hdc).map(|dc| dc.attrs.font);
            }
            if answer & CDRF_SKIPDEFAULT == 0 && answer & CDRF_NOTIFYPOSTPAINT != 0 {
                draw.ask_item(ctx, memory, CDDS_ITEMPOSTPAINT, none, &about, colours);
            }
        }
        if whole & CDRF_NOTIFYPOSTPAINT != 0 {
            let about = TreeDrawItem { handle, state: 0, lparam, level: 0 };
            draw.ask(ctx, memory, CDDS_POSTPAINT, none, Some((&about, colours)));
        }
    }
    draw.end(ctx);
    ctx.shared.borrow_mut().gdi.dcs.remove(&hdc);
    // The width kept for the label: the DC's font's, or measured again
    // in the tree's.
    let width = font.map(|f| ListFont::of_handle(ctx, f).width(&text));
    let font_handle = ctx.shared.borrow().gui.window(hwnd).map_or(0, |w| w.font);
    with_tree(ctx, hwnd, |tree| match width {
        Some(width) => {
            tree.widths.insert(handle, (font_handle, text_key(&text), width));
        }
        None => {
            tree.widths.remove(&handle);
        }
    });
}

/// Where TVI_SORT puts an item labelled `new` among siblings labelled
/// `siblings` (in their order), as Wine's TREEVIEW_InsertItemT: before
/// the first that lstrcmpW puts after it, after the first equal one, else
/// last (#700, #724).
fn sorted_place(siblings: impl IntoIterator<Item = Vec<u16>>, new: &[u16]) -> usize {
    for (i, sibling) in siblings.into_iter().enumerate() {
        match crate::win32::collate::nls::compare(new, &sibling, 0) {
            core::cmp::Ordering::Less => return i,
            core::cmp::Ordering::Equal => return i + 1,
            core::cmp::Ordering::Greater => {}
        }
    }
    usize::MAX
}

/// TVM_SORTCHILDREN and TVM_SORTCHILDRENCB (#724): order `parent`'s
/// children (0 or TVI_ROOT: the top items), stably, by their texts as
/// lstrcmpiW compares them (Wine's TREEVIEW_SortOnName; its tests show
/// Windows keeping "I1" before "i1") or, given `by` (lpfnCompare,
/// lParam), by the program's `compare(lParam1, lParam2, lParamSort)` on
/// their lParams, pointer-sized. Only the children: Windows ignores
/// fRecurse (Wine's tests: the grandchildren keep their order). Items are
/// handles, so the selection, the caret, the expanded state and the
/// children go along with their items; the first visible row stays (as
/// Wine keeps the visible order). FALSE for an item that is not there or
/// has no children, during another sort, when a call fails and when the
/// function changed the children meanwhile (the order is then kept);
/// TRUE otherwise, one child included.
fn sort_children(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, parent: u32, by: Option<(u64, u64)>) -> u32 {
    let parent = if parent == TVI_ROOT { 0 } else { parent };
    let children = |tree: &TreeView| if parent == 0 { Some(tree.roots.clone()) } else { tree.items.get(&parent).map(|i| i.children.clone()) };
    // By their texts: a callback's asked of the parent (#733).
    if by.is_none() {
        for child in with_tree(ctx, hwnd, |tree| children(tree).filter(|_| !tree.sorting)).unwrap_or_default() {
            dispinfo(ctx, memory, hwnd, child, TVIF_TEXT);
        }
    }
    let Some((before, keys, params)) = with_tree(ctx, hwnd, |tree| {
        let list = children(tree).filter(|list| !list.is_empty() && !tree.sorting)?;
        let item = |h: &u32| tree.items.get(h);
        let keys: Vec<_> = if by.is_none() { list.iter().map(|h| crate::win32::collate::nls::sort_key(&item(h).map(TreeItem::wide_text).unwrap_or_default(), crate::win32::collate::nls::NORM_IGNORECASE)).collect() } else { Vec::new() };
        let params: Vec<u64> = list.iter().map(|h| item(h).map_or(0, |i| i.lparam)).collect();
        Some((list, keys, params))
    }) else {
        return 0;
    };
    if before.len() < 2 {
        return 1;
    }
    let mut order: Vec<usize> = (0..before.len()).collect();
    let sorted = match by {
        None => crate::win32::listsort::merge_sort::<()>(&mut order, |a, b| Ok(keys[a].cmp(&keys[b]) as i32)),
        Some((compare, lparam_sort)) => {
            with_tree(ctx, hwnd, |tree| tree.sorting = true);
            let x64 = memory.ptr_size() == 8;
            let sorted = crate::win32::listsort::merge_sort(&mut order, |a, b| {
                // The answer is an int, in EAX.
                let answer = if x64 {
                    memory.call_guest_at(compare, &[params[a], params[b], lparam_sort]).map(|r| r as u32)
                } else {
                    memory.call_guest(compare as u32, &[params[a] as u32, params[b] as u32, lparam_sort as u32])
                };
                answer.map(|r| r as i32).ok_or(())
            });
            // The program may have destroyed the tree meanwhile.
            if ctx.shared.borrow().gui.window(hwnd).is_none() {
                return 0;
            }
            with_tree(ctx, hwnd, |tree| tree.sorting = false);
            sorted
        }
    };
    let done = with_tree(ctx, hwnd, |tree| {
        if sorted.is_err() || children(tree).as_ref() != Some(&before) {
            return false;
        }
        let list: Vec<u32> = order.iter().map(|&i| before[i]).collect();
        match tree.items.get_mut(&parent) {
            Some(item) => item.children = list,
            None => tree.roots = list,
        }
        true
    });
    invalidate(ctx, hwnd);
    u32::from(done)
}

/// Keys typed within this many ms of each other make one search.
const KEY_DELAY: u64 = 450;

/// A character typed at `now` (ms): select the next row whose text
/// starts with what was typed, as Wine's TREEVIEW_ProcessLetterKeys
/// (#733). Characters typed quickly add up ("ki" finds "kiwi"), a pause
/// starts again; a search of one character starts after the selection,
/// a longer one at it, wrapping round; the same character over and over
/// steps through the rows starting with it. Case is ignored; texts are
/// as shown (a callback's asked of the parent). Letters, digits and
/// punctuation only.
fn letter_key(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, ch: u32, now: u64) {
    let printable = char::from_u32(ch).is_some_and(|c| c.is_alphanumeric() || ".`!@#$%^&*()-_+=\\]}[{/?><,~".contains(c));
    if ch == 0 || ch > 0xFFFF || !printable {
        return;
    }
    let ch = ch as u16;
    let (selected, rows, query, repeated) = with_tree(ctx, hwnd, |tree| {
        let quick = now.abs_diff(tree.search_at) < KEY_DELAY && !tree.search.is_empty();
        tree.search_at = now;
        let repeated = if quick {
            if tree.search.len() < 260 {
                tree.search.push(ch);
            }
            if tree.search_char != ch {
                tree.search_char = 0;
            }
            tree.search_char != 0
        } else {
            tree.search_char = ch;
            tree.search = vec![ch];
            false
        };
        (tree.selected, rows(tree).into_iter().map(|r| r.0).collect::<Vec<_>>(), tree.search.clone(), repeated)
    });
    let fold = |c: u16| char::from_u32(u32::from(c)).map_or(u32::from(c), |c| c.to_lowercase().next().map_or(c as u32, |l| l as u32));
    let starts = |text: &[u16], with: &[u16]| text.len() >= with.len() && text.iter().zip(with).all(|(&a, &b)| fold(a) == fold(b));
    let end = rows.iter().position(|&h| h == selected);
    let mut at = match end {
        Some(i) if query.len() == 1 => i + 1,
        Some(i) => i,
        None => 0,
    };
    let mut found = None;
    loop {
        if at >= rows.len() {
            match end {
                Some(e) if e != 0 => at = 0,
                _ => break,
            }
        }
        let handle = rows[at];
        dispinfo(ctx, memory, hwnd, handle, TVIF_TEXT);
        let text = with_tree(ctx, hwnd, |tree| tree.items.get(&handle).map(TreeItem::wide_text).unwrap_or_default());
        if starts(&text, &query) {
            found = Some(handle);
            break;
        }
        // The same key again: the next row starting with it, unless a
        // longer match comes.
        if repeated && found.is_none() && handle != selected && starts(&text, &query[..1]) {
            found = Some(handle);
        }
        at += 1;
        if end.map_or(at >= rows.len(), |e| at == e) {
            break;
        }
    }
    if let Some(handle) = found {
        select(ctx, memory, hwnd, handle, 2); // TVC_BYKEYBOARD
        treeview_proc(ctx, memory, hwnd, 0x1114, 0, handle);
    }
}

pub fn treeview_proc(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, msg: u32, wparam: u32, lparam: u32) -> u32 {
    match msg {
        // TVM_INSERTITEMA/W: TVINSERTSTRUCT { parent, insert after, TVITEM }
        0x1100 | 0x1132 => {
            let wide = msg == 0x1132;
            // TVINSERTSTRUCT: hParent, hInsertAfter (pointer-sized), item.
            let size = memory.ptr_size();
            let parent = memory.read_ptr(lparam).unwrap_or(0) as u32;
            let after = memory.read_ptr(lparam + size).unwrap_or(0) as u32;
            let mut item = TreeItem::default();
            apply_item(memory, &mut item, lparam + 2 * size, wide);
            // A check box tree's item has a box, unchecked unless it
            // came with a state image (#984: given 0, 1; given 2, 2).
            if style(ctx, hwnd) & TVS_CHECKBOXES != 0 && item.state & 0xF000 == 0 {
                item.state |= 0x1000;
            }
            let parent = if parent == TVI_ROOT { 0 } else { parent };
            item.parent = parent;
            let siblings = |tree: &TreeView| if parent == 0 { Some(tree.roots.clone()) } else { tree.items.get(&parent).map(|p| p.children.clone()) };
            let Some(handle) = with_tree(ctx, hwnd, |tree| {
                siblings(tree)?;
                let handle = tree.next;
                tree.next += 1;
                tree.items.insert(handle, item);
                Some(handle)
            }) else {
                return 0;
            };
            let position = match after {
                TVI_FIRST => Some(0),
                TVI_LAST => None,
                // TVI_SORT, as Wine's TREEVIEW_InsertItemT: past the
                // siblings lstrcmpW puts before it, then before the
                // first it puts after it, or after the first equal one
                // (Windows' order: "a" before "B", case only where
                // nothing else differs, #700, #724); the texts of
                // callbacks asked of the parent, its own first, the
                // siblings' as compared (#733).
                TVI_SORT => {
                    dispinfo(ctx, memory, hwnd, handle, TVIF_TEXT);
                    let text = with_tree(ctx, hwnd, |tree| tree.items.get(&handle).map(TreeItem::wide_text).unwrap_or_default());
                    let list = with_tree(ctx, hwnd, |tree| siblings(tree).unwrap_or_default());
                    let texts = list.iter().map(|&s| {
                        dispinfo(ctx, memory, hwnd, s, TVIF_TEXT);
                        with_tree(ctx, hwnd, |tree| tree.items.get(&s).map(TreeItem::wide_text).unwrap_or_default())
                    });
                    Some(sorted_place(texts, &text))
                }
                other => with_tree(ctx, hwnd, |tree| siblings(tree).and_then(|list| list.iter().position(|&s| s == other)).map(|i| i + 1)),
            };
            let handle = with_tree(ctx, hwnd, |tree| {
                // The parent may have gone meanwhile (a callback).
                if !tree.items.contains_key(&handle) || siblings(tree).is_none() {
                    tree.items.remove(&handle);
                    return 0;
                }
                let list = if parent == 0 { &mut tree.roots } else { &mut tree.items.get_mut(&parent).expect("checked").children };
                list.insert(position.unwrap_or(usize::MAX).min(list.len()), handle);
                handle
            });
            // A new row: the scroll bar may be due (#759).
            if handle != 0 && with_tree(ctx, hwnd, |tree| shown(tree, handle)) {
                sync_scroll(ctx, memory, hwnd);
            }
            invalidate(ctx, hwnd);
            handle
        }
        // TVM_DELETEITEM
        0x1101 => {
            let style = style(ctx, hwnd);
            with_tree(ctx, hwnd, |tree| {
                if lparam == 0 || lparam == TVI_ROOT {
                    tree.rescan = true;
                    tree.items.clear();
                    tree.roots.clear();
                    tree.selected = 0;
                    tree.top = 0;
                    tree.insert_mark = 0;
                    tree.drop = 0;
                } else {
                    let going = rows_under(tree, lparam, true);
                    rescan_if_widest(tree, style, &going);
                    delete(tree, lparam);
                }
            });
            sync_scroll(ctx, memory, hwnd);
            invalidate(ctx, hwnd);
            1
        }
        // TVM_EXPAND
        0x1102 => expand(ctx, memory, hwnd, lparam, wparam),
        // TVM_GETITEMRECT (wParam: text only; lParam: in item, out RECT)
        0x1104 => {
            let handle = memory.read_ptr(lparam).unwrap_or(0) as u32;
            if wparam != 0 {
                dispinfo(ctx, memory, hwnd, handle, TVIF_TEXT);
            }
            let style = style(ctx, hwnd);
            let (width, _) = client_size(ctx, hwnd);
            let font = ListFont::of(ctx, hwnd);
            let row_height = item_height(ctx, hwnd);
            let found = with_tree(ctx, hwnd, |tree| {
                let rows = rows(tree);
                let row = rows.iter().position(|(h, _)| *h == handle)?;
                let depth = rows[row].1;
                let y = (row as i32 - tree.top as i32) * row_height;
                let (_, _, _, text) = layout(tree, style, depth);
                Some((text, y, tree.items[&handle].text.clone()))
            });
            // (Measured with the tree let go.)
            let found = found.map(|(text, y, label)| {
                let end = text + label_width(ctx, hwnd, handle, &label, &font) + 4;
                if wparam != 0 { (text, y, end, y + row_height) } else { (0, y, width, y + row_height) }
            });
            match found {
                Some((l, t, r, b)) => {
                    for (offset, value) in [(0, l), (4, t), (8, r), (12, b)] {
                        let _ = memory.write_u32(lparam + offset, value as u32);
                    }
                    1
                }
                None => 0,
            }
        }
        // TVM_GETCOUNT
        0x1105 => with_tree(ctx, hwnd, |tree| tree.items.len() as u32),
        // TVM_GETINDENT, TVM_SETINDENT
        0x1106 => with_tree(ctx, hwnd, |tree| tree.indent as u32),
        0x1107 => {
            with_tree(ctx, hwnd, |tree| {
                tree.indent = (wparam as i32).max(8);
                tree.rescan = true;
            });
            sync_scroll(ctx, memory, hwnd);
            invalidate(ctx, hwnd);
            0
        }
        // TVM_GETIMAGELIST, TVM_SETIMAGELIST (TVSIL_NORMAL 0, TVSIL_STATE 2)
        0x1108 => with_tree(ctx, hwnd, |tree| if wparam == 2 { tree.state_images } else { tree.normal_images }),
        0x1109 => {
            let width = ctx.shared.borrow().ext.get::<crate::win32::commctrl::ImageLists>().get(&lparam).map_or(0, |l| l.width);
            let old = with_tree(ctx, hwnd, |tree| {
                if wparam == 2 {
                    tree.state_width = width;
                    return std::mem::replace(&mut tree.state_images, lparam);
                }
                // The indent is at least the images' width and 3
                // (tabs917: 19 with images of 16, 27 of 24, 35 of 32).
                tree.image_width = width;
                tree.indent = tree.indent.max(width + 3);
                tree.rescan = true;
                std::mem::replace(&mut tree.normal_images, lparam)
            });
            // (The rows' height follows the images.)
            sync_scroll(ctx, memory, hwnd);
            invalidate(ctx, hwnd);
            old
        }
        // TVM_GETNEXTITEM
        0x110A => with_tree(ctx, hwnd, |tree| {
            let item = tree.items.get(&lparam);
            let siblings = |parent: u32| if parent == 0 { tree.roots.clone() } else { tree.items.get(&parent).map(|p| p.children.clone()).unwrap_or_default() };
            match wparam {
                0 => tree.roots.first().copied().unwrap_or(0),
                1 | 2 => {
                    let Some(item) = item else { return 0 };
                    let list = siblings(item.parent);
                    let index = list.iter().position(|&s| s == lparam).unwrap_or(0);
                    if wparam == 1 {
                        list.get(index + 1).copied().unwrap_or(0)
                    } else if index > 0 {
                        list[index - 1]
                    } else {
                        0
                    }
                }
                3 => item.map(|i| i.parent).unwrap_or(0),
                4 => {
                    if lparam == 0 || lparam == TVI_ROOT {
                        tree.roots.first().copied().unwrap_or(0)
                    } else {
                        item.and_then(|i| i.children.first().copied()).unwrap_or(0)
                    }
                }
                5 => rows(tree).get(tree.top).map(|r| r.0).unwrap_or(0),
                6 | 7 => {
                    let rows = rows(tree);
                    let index = rows.iter().position(|r| r.0 == lparam);
                    match (index, wparam) {
                        (Some(i), 6) => rows.get(i + 1).map(|r| r.0).unwrap_or(0),
                        (Some(i), _) if i > 0 => rows[i - 1].0,
                        _ => 0,
                    }
                }
                8 => tree.drop,
                9 => tree.selected,
                _ => 0,
            }
        }),
        // TVM_SELECTITEM (TVGN_CARET 9; others: first visible / drop target)
        0x110B => {
            if wparam == 9 {
                select(ctx, memory, hwnd, lparam, 0);
            } else if wparam == 5 {
                with_tree(ctx, hwnd, |tree| {
                    if let Some(row) = rows(tree).iter().position(|r| r.0 == lparam) {
                        tree.top = row;
                    }
                });
                sync_scroll_kept(ctx, memory, hwnd);
                invalidate(ctx, hwnd);
            } else if wparam == 8 {
                // TVGN_DROPHILITE (Wine's TREEVIEW_DoSelectItem): the
                // drop target, drawn highlighted; 0 for none (#754).
                with_tree(ctx, hwnd, |tree| {
                    if let Some(item) = tree.items.get_mut(&tree.drop) {
                        item.state &= !TVIS_DROPHILITED;
                    }
                    tree.drop = if tree.items.contains_key(&lparam) { lparam } else { 0 };
                    if let Some(item) = tree.items.get_mut(&lparam) {
                        item.state |= TVIS_DROPHILITED;
                    }
                });
                invalidate(ctx, hwnd);
            }
            1
        }
        // TVM_GETITEMA/W
        0x110C | 0x113E => {
            let view = View::new(memory, &TVITEM, lparam);
            let (handle, mask) = (view.get32(memory, 1), view.get32(memory, 0));
            dispinfo(ctx, memory, hwnd, handle, mask);
            match with_tree(ctx, hwnd, |tree| tree.items.get(&handle).cloned()) {
                Some(item) => {
                    write_item(memory, handle, &item, lparam, msg == 0x113E);
                    1
                }
                None => 0,
            }
        }
        // TVM_SETITEMA/W
        0x110D | 0x113F => {
            let handle = View::new(memory, &TVITEM, lparam).get32(memory, 1);
            let Some(mut item) = with_tree(ctx, hwnd, |tree| tree.items.get(&handle).cloned()) else {
                return 0;
            };
            let old_state = item.state;
            apply_item(memory, &mut item, lparam, msg == 0x113F);
            // The state through TVN_ITEMCHANGING in version 6 (#984).
            let new_state = std::mem::replace(&mut item.state, old_state);
            with_tree(ctx, hwnd, |tree| tree.items.insert(handle, item));
            let mask = View::new(memory, &TVITEM, lparam).get32(memory, 0);
            change_state(ctx, memory, hwnd, handle, new_state, false);
            let state = with_tree(ctx, hwnd, |tree| tree.items.get(&handle).map_or(old_state, |i| i.state));
            // Version 6 measures a new label (or one turned bold) with
            // NM_CUSTOMDRAW first (#1020).
            if version6(ctx) && (mask & TVIF_TEXT != 0 || (old_state ^ state) & TVIS_BOLD != 0) {
                measure_item(ctx, memory, hwnd, handle);
            }
            // (TVIS_EXPANDED may have changed the rows. A label grown
            // past the client area brings its bar after the paint, #1020:
            // "Second, longer" in a 30-pixel Arial leaves its row alone
            // invalid, the bar there by the next change.)
            if (old_state ^ state) & TVIS_EXPANDED != 0 {
                sync_scroll(ctx, memory, hwnd);
            }
            // Its row alone for any field but the state (#1020: the
            // same text, a new lParam or cChildren invalidate the row;
            // "TVIS_BOLD again", nothing). (TVIF_HANDLE only names the
            // item.)
            if mask & !(TVIF_STATE | 0x10 | TVIF_DI_SETITEM) != 0 {
                invalidate_item(ctx, hwnd, handle);
            }
            1
        }
        // TVM_GETVISIBLECOUNT
        0x1110 => rows_that_fit(ctx, hwnd) as u32,
        // TVM_HITTEST: TVHITTESTINFO { POINT, flags, item }
        0x1111 => {
            let (x, y) = (rd(memory, lparam) as i32, rd(memory, lparam + 4) as i32);
            let (item, flags) = hit_test(ctx, memory, hwnd, x, y);
            let _ = memory.write_u32(lparam + 8, flags);
            // hItem is pointer-sized, aligned after flags.
            let _ = memory.write_ptr(lparam + if memory.ptr_size() == 8 { 16 } else { 12 }, u64::from(item));
            item
        }
        // TVM_ENSUREVISIBLE
        0x1114 => {
            let visible = rows_that_fit(ctx, hwnd);
            let style = style(ctx, hwnd);
            with_tree(ctx, hwnd, |tree| {
                // Expand the parents.
                let mut parent = tree.items.get(&lparam).map(|i| i.parent).unwrap_or(0);
                while parent != 0 {
                    let item = tree.items.get_mut(&parent).expect("parent");
                    item.state |= TVIS_EXPANDED;
                    parent = item.parent;
                }
                let rows = rows(tree);
                if let Some(row) = rows.iter().position(|r| r.0 == lparam) {
                    if row < tree.top {
                        tree.top = row;
                    } else if row >= tree.top + visible {
                        tree.top = row + 1 - visible;
                    }
                    // A label that starts left of the client area comes
                    // to its edge (#899: a row wider than the tree,
                    // scrolled 30 or all the way right, is back at 0;
                    // run 50468784227).
                    let text = layout(tree, style, rows[row].1).3;
                    if text < 0 {
                        tree.left = (tree.left + text).max(0);
                    }
                }
            });
            sync_scroll_kept(ctx, memory, hwnd);
            invalidate(ctx, hwnd);
            1
        }
        // TVM_SORTCHILDREN(fRecurse, hItem): by the children's texts;
        // TVM_SORTCHILDRENCB(fRecurse, TVSORTCB): by the program's
        // function (#724).
        0x1113 => sort_children(ctx, memory, hwnd, lparam, None),
        0x1115 => {
            if lparam == 0 {
                return 0;
            }
            // TVSORTCB: hParent, lpfnCompare, lParam (pointer-sized).
            let size = memory.ptr_size();
            let field = |memory: &mut dyn GuestMemory, i: u32| memory.read_ptr(lparam + i * size).unwrap_or(0);
            let (parent, compare, lparam_sort) = (field(memory, 0), field(memory, 1), field(memory, 2));
            if compare == 0 {
                return 0;
            }
            sort_children(ctx, memory, hwnd, parent as u32, Some((compare, lparam_sort)))
        }
        // TVM_GETITEMHEIGHT
        0x111C => item_height(ctx, hwnd) as u32,
        // TVM_SETITEMHEIGHT: a height (below 1 is 1, an odd one rounded
        // down unless TVS_NONEVENHEIGHT), or -1 for the font's again; the
        // old height back.
        0x111B => {
            let old = item_height(ctx, hwnd);
            let asked = wparam as i32;
            let height = if asked == -1 {
                0
            } else if style(ctx, hwnd) & TVS_NONEVENHEIGHT == 0 {
                (asked & !1).max(1)
            } else {
                asked.max(1)
            };
            with_tree(ctx, hwnd, |tree| tree.item_height = height);
            sync_scroll(ctx, memory, hwnd);
            invalidate(ctx, hwnd);
            old as u32
        }
        // TVM_GETITEMSTATE (item, mask)
        0x1127 => with_tree(ctx, hwnd, |tree| tree.items.get(&wparam).map(|i| i.state & lparam).unwrap_or(0)),
        // TVM_SETLINECOLOR: the old colour back; TVM_GETLINECOLOR (#734).
        0x1128 => {
            let old = with_tree(ctx, hwnd, |tree| std::mem::replace(&mut tree.line_color, (lparam != CLR_DEFAULT).then_some(lparam)));
            invalidate(ctx, hwnd);
            old.unwrap_or(CLR_DEFAULT)
        }
        0x1129 => with_tree(ctx, hwnd, |tree| tree.line_color.unwrap_or(CLR_DEFAULT)),
        // WM_CHAR: incremental search (#733).
        0x0102 => {
            let now = ctx.shared.borrow().ticks();
            letter_key(ctx, memory, hwnd, wparam, now);
            0
        }
        // TVM_SETBKCOLOR, TVM_SETTEXTCOLOR, TVM_SETINSERTMARKCOLOR and
        // their GETs: -1 while the system's (#746); the insertion mark's
        // is black (COLOR_BTNTEXT) until set.
        0x111D => set_color(ctx, hwnd, lparam, |tree| &mut tree.bk_color, CLR_NONE),
        0x111E => set_color(ctx, hwnd, lparam, |tree| &mut tree.text_color, CLR_NONE),
        0x1125 => set_color(ctx, hwnd, lparam, |tree| &mut tree.insert_mark_color, default_insert_mark()),
        0x111F => with_tree(ctx, hwnd, |tree| tree.bk_color.unwrap_or(CLR_NONE)),
        0x1120 => with_tree(ctx, hwnd, |tree| tree.text_color.unwrap_or(CLR_NONE)),
        0x1126 => with_tree(ctx, hwnd, |tree| tree.insert_mark_color.unwrap_or_else(default_insert_mark)),
        // TVM_SETINSERTMARK (fAfter, item; 0 takes it away, as
        // Microsoft's docs say): drawn by paint in the insertion mark
        // colour (#755). FALSE for an item that is not there.
        0x111A => {
            let known = with_tree(ctx, hwnd, |tree| {
                let known = lparam == 0 || tree.items.contains_key(&lparam);
                if known {
                    (tree.insert_mark, tree.insert_after) = (lparam, wparam != 0);
                }
                known
            });
            if known {
                invalidate(ctx, hwnd);
            }
            u32::from(known)
        }
        // TVM_SETTOOLTIPS, ...
        0x1118 | 0x1119 | 0x110F | 0x1116 => 0,
        // The window's size or its font: the scroll bar at once, as Wine's
        // TREEVIEW_Size and TREEVIEW_SetFont (#759).
        // WM_STYLECHANGED: TVS_CHECKBOXES added brings the check boxes
        // (#984); taken off, they stay.
        user::WM_STYLECHANGED => {
            if wparam as i32 == -16 && lparam != 0 {
                let (old, new) = (rd(memory, lparam), rd(memory, lparam + 4));
                if new & TVS_CHECKBOXES != 0 && old & TVS_CHECKBOXES == 0 {
                    check_boxes_added(ctx, memory, hwnd);
                }
                // (TVS_NOHSCROLL given leaves the bars as they are;
                // taken off, the widest row is taken again: #1037.)
                if old & TVS_NOHSCROLL != 0 && new & TVS_NOHSCROLL == 0 {
                    with_tree(ctx, hwnd, |tree| (tree.rescan, tree.late_no_hscroll) = (true, false));
                } else if new & !old & TVS_NOHSCROLL != 0 {
                    with_tree(ctx, hwnd, |tree| tree.late_no_hscroll = true);
                }
                if !(new & !old == TVS_NOHSCROLL && old & !new == 0) {
                    sync_scroll(ctx, memory, hwnd);
                }
                invalidate(ctx, hwnd);
            }
            0
        }
        user::WM_SIZE => {
            sync_scroll(ctx, memory, hwnd);
            invalidate(ctx, hwnd);
            0
        }
        user::WM_SETFONT => {
            let result = user::def_window_proc(ctx, memory, hwnd, msg, wparam, lparam);
            with_tree(ctx, hwnd, |tree| tree.rescan = true);
            sync_scroll(ctx, memory, hwnd);
            result
        }
        user::WM_PAINT => {
            paint(ctx, memory, hwnd);
            0
        }
        user::WM_ERASEBKGND => 1,
        // WM_VSCROLL: lines, pages, the thumb.
        0x0115 => {
            let top = with_tree(ctx, hwnd, |tree| tree.top as i64);
            let page = rows_that_fit(ctx, hwnd) as i64;
            let target = match wparam & 0xFFFF {
                0 => top - 1,
                1 => top + 1,
                2 => top - page,
                3 => top + page,
                4 | 5 => (wparam >> 16) as i64,
                6 => 0,
                7 => i64::MAX / 2,
                _ => top,
            };
            scroll_to(ctx, memory, hwnd, target);
            0
        }
        // WM_HSCROLL (#899): pixels. A line is 5 of them and a page the
        // client's width less a line (Windows: 5, then 129 from 5 with a
        // client 129 wide); the thumb's place is the message's, as the
        // vertical bar's is (a list view takes the bar's instead).
        0x0114 => {
            let (width, _) = client_size(ctx, hwnd);
            with_tree(ctx, hwnd, |tree| {
                let target = match wparam & 0xFFFF {
                    0 => tree.left - 5,
                    1 => tree.left + 5,
                    2 => tree.left - (width - 5),
                    3 => tree.left + (width - 5),
                    4 | 5 => (wparam >> 16) as i32,
                    6 => 0,
                    7 => i32::MAX / 2,
                    _ => tree.left,
                };
                tree.left = target.max(0);
            });
            sync_scroll_kept(ctx, memory, hwnd);
            invalidate(ctx, hwnd);
            0
        }
        // WM_MOUSEWHEEL: three rows a notch.
        0x020A => {
            let delta = (wparam >> 16) as i16 as i64;
            let top = with_tree(ctx, hwnd, |tree| tree.top as i64);
            scroll_to(ctx, memory, hwnd, top - delta / 120 * 3);
            0
        }
        user::WM_LBUTTONDOWN | user::WM_LBUTTONDBLCLK => {
            let (x, y) = ((lparam & 0xFFFF) as i16 as i32, (lparam >> 16) as i16 as i32);
            user::set_focus(ctx, memory, hwnd);
            let (item, flags) = hit_test(ctx, memory, hwnd, x, y);
            if item != 0 && (flags & 0x10 != 0 || msg == user::WM_LBUTTONDBLCLK) {
                expand(ctx, memory, hwnd, item, 3);
            }
            let check_box = flags & 0x40 != 0 && style(ctx, hwnd) & TVS_CHECKBOXES != 0;
            if msg == user::WM_LBUTTONDBLCLK {
                if item != 0 && flags & (0x2 | 0x4 | 0x40 | 0x20) != 0 && !check_box {
                    select(ctx, memory, hwnd, item, 1); // TVC_BYMOUSE
                }
                notify(ctx, memory, hwnd, NM_DBLCLK, 0, 0, 0);
                return 0;
            }
            // A click tells NM_CLICK first, then selects (tree984: a real
            // click on a label, "-2 -450 -451"); a click on a check box
            // toggles it unless NM_CLICK was answered, and selects nothing
            // (#984).
            let answer = notify(ctx, memory, hwnd, NM_CLICK, 0, 0, 0);
            if item != 0 && check_box {
                if answer == 0 {
                    toggle(ctx, memory, hwnd, item);
                }
            } else if item != 0 && flags & (0x2 | 0x4 | 0x40 | 0x20) != 0 {
                select(ctx, memory, hwnd, item, 1); // TVC_BYMOUSE
            }
            0
        }
        user::WM_KEYDOWN => {
            // TVN_KEYDOWN { NMHDR, wVKey, flags }: the parent may act on it.
            let (parent, id) = ctx.shared.borrow().gui.window(hwnd).map(|w| (w.parent, w.id)).unwrap_or((0, 0));
            if parent != 0 {
                // NMTVKEYDOWN: NMHDR, wVKey, flags.
                let block = ctx.shared.borrow_mut().heap.alloc(40).unwrap_or(0);
                let header = View::new(memory, &NMHDR, block);
                for (index, value) in [hwnd, id, TVN_KEYDOWN].into_iter().enumerate() {
                    header.set(memory, index, value);
                }
                let after = NMHDR.size(memory.ptr_size() == 8);
                let _ = memory.write_u32(block + after, wparam & 0xFFFF);
                let _ = memory.write_u32(block + after + 4, 0);
                user::send(ctx, memory, parent, WM_NOTIFY, id, block);
                ctx.shared.borrow_mut().heap.free(block);
            }
            let (selected, rows) = with_tree(ctx, hwnd, |tree| (tree.selected, rows(tree)));
            // The space bar toggles the selected item's check box (#984).
            if wparam == 0x20 && selected != 0 {
                toggle(ctx, memory, hwnd, selected);
                return 0;
            }
            // Enter: NM_RETURN after TVN_KEYDOWN (tree984).
            if wparam == 0x0D {
                notify(ctx, memory, hwnd, NM_RETURN, 0, 0, 0);
                return 0;
            }
            let index = rows.iter().position(|r| r.0 == selected);
            let target = match (wparam, index) {
                (0x26, Some(i)) if i > 0 => Some(rows[i - 1].0),
                (0x28, Some(i)) => rows.get(i + 1).map(|r| r.0),
                (0x26 | 0x28, None) => rows.first().map(|r| r.0),
                (0x25 | 0x27, Some(_)) => {
                    let mirrored = ctx.shared.borrow().gui.window(hwnd).is_some_and(user::rtl::mirrored);
                    match with_tree(ctx, hwnd, |tree| sideways(tree, selected, (wparam == 0x27) != mirrored)) {
                        Sideways::Expand => {
                            expand(ctx, memory, hwnd, selected, 2);
                            None
                        }
                        Sideways::Collapse => {
                            expand(ctx, memory, hwnd, selected, 1);
                            None
                        }
                        Sideways::Select(item) => Some(item),
                        Sideways::Nothing => None,
                    }
                }
                _ => None,
            };
            if let Some(target) = target {
                select(ctx, memory, hwnd, target, 2); // TVC_BYKEYBOARD
                treeview_proc(ctx, memory, hwnd, 0x1114, 0, target);
            }
            0
        }
        user::WM_SETFOCUS | user::WM_KILLFOCUS => {
            invalidate(ctx, hwnd);
            0
        }
        user::WM_GETDLGCODE => 0x1 | 0x4, // DLGC_WANTARROWS | DLGC_WANTCHARS
        user::WM_DESTROY => {
            ctx.shared.borrow_mut().gui.ext.get_mut::<crate::win32::comctl32::Controls>().tree_views.remove(&hwnd);
            0
        }
        _ => user::def_window_proc(ctx, memory, hwnd, msg, wparam, lparam),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn state_images_index_the_list_directly() {
        assert_eq!(state_image(0), None);
        assert_eq!(state_image(0x1000), Some(1)); // INDEXTOSTATEIMAGEMASK(1)
        assert_eq!(state_image(0x2000 | 0x2), Some(2)); // checked, selected
        assert_eq!(state_image(0x0002), None);
    }

    #[derive(Default)]
    struct Sparse(std::collections::BTreeMap<u32, u8>);
    impl GuestMemory for Sparse {
        fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
            Some((0..len as u32).map(|i| self.0.get(&(va + i)).copied().unwrap_or(0)).collect())
        }
        fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
            for (i, &b) in bytes.iter().enumerate() {
                self.0.insert(va + i as u32, b);
            }
            Some(())
        }
        fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
            self.write_bytes(va, &value.to_le_bytes())
        }
    }

    /// #700: TVI_SORT puts an item before the first sibling lstrcmpW puts
    /// after it, in Windows' order: "a" before "B" (case only where
    /// nothing else differs), an accented letter beside its letter.
    #[test]
    fn tvi_sort_inserts_in_lstrcmp_order() {
        let ctx = ApiContext::default();
        let mut memory = Sparse::default();
        let hwnd = 0x300;
        ctx.shared.borrow_mut().gui.windows.push(crate::win32::GuestWindow { hwnd, class: "SysTreeView32".into(), width: 200, height: 100, ..Default::default() });
        let insert = 0x1_0000;
        let added: [&[u8]; 7] = [b"zebra", b"B", b"\xC9cole", b"a", b"A", b"egg", b"_x"];
        for text in added {
            memory.write_bytes(0x2_0000, &[text, b"\0"].concat());
            for (offset, value) in [(0, TVI_ROOT), (4, TVI_SORT), (8, TVIF_TEXT), (8 + 16, 0x2_0000)] {
                memory.write_u32(insert + offset, value);
            }
            assert_ne!(treeview_proc(&ctx, &mut memory, hwnd, 0x1100, 0, insert), 0);
        }
        let mut shared = ctx.shared.borrow_mut();
        let tree = &shared.gui.ext.get_mut::<crate::win32::comctl32::Controls>().tree_views[&hwnd];
        let texts: Vec<String> = tree.roots.iter().map(|r| String::from_utf16_lossy(&tree.items[r].text)).collect();
        assert_eq!(texts, ["_x", "a", "A", "B", "\u{C9}cole", "egg", "zebra"]);
    }

    /// #525: a tree view given a TrueType font with WM_SETFONT measures
    /// its labels in it: an item's text rectangle (TVM_GETITEMRECT) is
    /// its text's width (GetTextExtentPoint32) and 4, and a hit test finds
    /// the label to its end and the row's right past it; a raster font
    /// keeps the bitmap face's widths.
    #[test]
    fn a_tree_in_a_truetype_font_measures_its_labels_with_it() {
        let ctx = ApiContext::default();
        let mut memory = Sparse::default();
        let font = |face: &str, height: i32| {
            let lf = crate::win32::gdi::LogFont { height, width: 0, escapement: 0, weight: 400, italic: false, underline: false, strike: false, charset: 0, pitch: 0, quality: 0, face: face.as_bytes().to_vec() };
            ctx.shared.borrow_mut().gdi.insert(crate::win32::gdi::GdiObject::Font(lf))
        };
        let (dejavu, raster) = (font("DejaVu Sans", -16), font("MS Sans Serif", -11));
        let Some(truetype) = crate::win32::ttfont::handle_font(&ctx.shared.borrow(), dejavu).filter(|f| f.face.win_family == "DejaVu Sans") else {
            eprintln!("skipping: DejaVu Sans is not in the fonts folder");
            return;
        };
        let hwnd = 0x300;
        ctx.shared.borrow_mut().gui.windows.push(crate::win32::GuestWindow { hwnd, class: "SysTreeView32".into(), width: 200, height: 100, font: dejavu, ..Default::default() });
        memory.write_bytes(0x2_0000, b"Mmm\0");
        // TVINSERTSTRUCT: the root, last, a TVITEM with TVIF_TEXT.
        let insert = 0x1_0000;
        for (offset, value) in [(0, TVI_ROOT), (4, TVI_LAST), (8, TVIF_TEXT), (8 + 16, 0x2_0000)] {
            memory.write_u32(insert + offset, value);
        }
        let item = treeview_proc(&ctx, &mut memory, hwnd, 0x1100, 0, insert);
        assert_ne!(item, 0);
        let text_rect = |memory: &mut Sparse| {
            let rect = 0x1_1000;
            memory.write_u32(rect, item);
            assert_eq!(treeview_proc(&ctx, memory, hwnd, 0x1104, 1, rect), 1, "TVM_GETITEMRECT");
            (memory.read_u32(rect).unwrap() as i32, memory.read_u32(rect + 8).unwrap() as i32)
        };
        let (left, right) = text_rect(&mut memory);
        assert_eq!(right - left, truetype.ansi_width(b"Mmm") + 4);
        assert_eq!(hit_test(&ctx, &mut memory, hwnd, right - 2, 5), (item, 0x4), "TVHT_ONITEMLABEL");
        assert_eq!(hit_test(&ctx, &mut memory, hwnd, right + 1, 5), (item, 0x20), "TVHT_ONITEMRIGHT");
        ctx.shared.borrow_mut().gui.window_mut(hwnd).unwrap().font = raster;
        let (left, right) = text_rect(&mut memory);
        assert_eq!(right - left, user::text_width(b"Mmm") + 4);
    }

    /// #533: a tree's rows are as high as Windows makes them from its
    /// font: a TrueType font's cell height, its external leading and 3,
    /// rounded down to even (DejaVu Sans -16: 19 + 3 = 22; -15: 18 + 3,
    /// 20; TVS_NONEVENHEIGHT 21); the bitmap face 16; taller images
    /// win. TVM_SETITEMHEIGHT sets it (odd rounded down, -1 back to the
    /// font's) and returns the old one; hit tests, TVM_GETITEMRECT and
    /// TVM_GETVISIBLECOUNT go by it.
    #[test]
    fn a_trees_rows_are_as_high_as_its_font() {
        let ctx = ApiContext::default();
        let mut memory = Sparse::default();
        let font = |face: &str, height: i32| {
            let lf = crate::win32::gdi::LogFont { height, width: 0, escapement: 0, weight: 400, italic: false, underline: false, strike: false, charset: 0, pitch: 0, quality: 0, face: face.as_bytes().to_vec() };
            ctx.shared.borrow_mut().gdi.insert(crate::win32::gdi::GdiObject::Font(lf))
        };
        let (dejavu, smaller, raster) = (font("DejaVu Sans", -16), font("DejaVu Sans", -15), font("MS Sans Serif", -11));
        let Some(truetype) = crate::win32::ttfont::handle_font(&ctx.shared.borrow(), dejavu).filter(|f| f.face.win_family == "DejaVu Sans") else {
            eprintln!("skipping: DejaVu Sans is not in the fonts folder");
            return;
        };
        assert_eq!(truetype.text_metrics().height, 19);
        let hwnd = 0x300;
        ctx.shared.borrow_mut().gui.windows.push(crate::win32::GuestWindow { hwnd, class: "SysTreeView32".into(), width: 200, height: 100, font: dejavu, ..Default::default() });
        let set_font = |font: u32, style: u32| {
            let mut shared = ctx.shared.borrow_mut();
            let window = shared.gui.window_mut(hwnd).unwrap();
            (window.font, window.style) = (font, style);
        };
        let height = |memory: &mut Sparse| treeview_proc(&ctx, memory, hwnd, 0x111C, 0, 0);
        assert_eq!(height(&mut memory), 22, "DejaVu Sans -16");
        assert_eq!(treeview_proc(&ctx, &mut memory, hwnd, 0x1110, 0, 0), 100 / 22, "TVM_GETVISIBLECOUNT");
        set_font(smaller, 0);
        let tm = crate::win32::ttfont::handle_font(&ctx.shared.borrow(), smaller).unwrap().text_metrics();
        let natural = tm.height + tm.external_leading + 3;
        assert_eq!(height(&mut memory) as i32, natural & !1, "rounded down to even");
        set_font(smaller, TVS_NONEVENHEIGHT);
        assert_eq!(height(&mut memory) as i32, natural, "TVS_NONEVENHEIGHT keeps it odd");
        set_font(raster, 0);
        assert_eq!(height(&mut memory), 16, "the bitmap face");
        // A state image list 20 high makes the rows 20.
        let list = 0x7777;
        ctx.shared.borrow_mut().ext.get_mut::<crate::win32::commctrl::ImageLists>().insert(list, crate::win32::commctrl::ImageList { width: 16, height: 20, ..Default::default() });
        treeview_proc(&ctx, &mut memory, hwnd, 0x1109, 2, list);
        assert_eq!(height(&mut memory), 20, "taller images");
        treeview_proc(&ctx, &mut memory, hwnd, 0x1109, 2, 0);
        set_font(dejavu, 0);
        // TVM_SETITEMHEIGHT: the old height back, an odd one rounded down.
        assert_eq!(treeview_proc(&ctx, &mut memory, hwnd, 0x111B, 31, 0), 22);
        assert_eq!(height(&mut memory), 30);
        // Rows of 30: the second item's rectangle starts at 30, and a hit
        // at y 35 finds it.
        memory.write_bytes(0x2_0000, b"One\0");
        let insert = 0x1_0000;
        for (offset, value) in [(0, TVI_ROOT), (4, TVI_LAST), (8, TVIF_TEXT), (8 + 16, 0x2_0000)] {
            memory.write_u32(insert + offset, value);
        }
        let _first = treeview_proc(&ctx, &mut memory, hwnd, 0x1100, 0, insert);
        let second = treeview_proc(&ctx, &mut memory, hwnd, 0x1100, 0, insert);
        let rect = 0x1_1000;
        memory.write_u32(rect, second);
        assert_eq!(treeview_proc(&ctx, &mut memory, hwnd, 0x1104, 0, rect), 1, "TVM_GETITEMRECT");
        assert_eq!((memory.read_u32(rect + 4).unwrap(), memory.read_u32(rect + 12).unwrap()), (30, 60));
        assert_eq!(hit_test(&ctx, &mut memory, hwnd, 30, 35).0, second);
        assert_eq!(treeview_proc(&ctx, &mut memory, hwnd, 0x1110, 0, 0), 100 / 30);
        // -1: the font's again.
        assert_eq!(treeview_proc(&ctx, &mut memory, hwnd, 0x111B, u32::MAX, 0), 30);
        assert_eq!(height(&mut memory), 22);
    }

    /// A program whose tree view sorts (#724): its memory in either
    /// layout, and its comparison function at `COMPARE`, which records
    /// its arguments, answers by `answer` and fails from call
    /// `fails_at` on; at call `meanwhile_at` it does `meanwhile` to the
    /// tree.
    struct Program<'a> {
        memory: Sparse,
        ptr_size: u32,
        ctx: &'a ApiContext,
        hwnd: u32,
        calls: Vec<(u64, u64, u64)>,
        answer: fn(u64, u64, u64) -> i32,
        fails_at: usize,
        meanwhile_at: usize,
        meanwhile: Meanwhile,
        /// What a sort from inside the function answered.
        inner: Option<u32>,
        /// The TVN_GETDISPINFOs its window (`PARENT`) was sent: the code,
        /// the item and the mask (#733).
        asked: Vec<(u32, u32, u32)>,
        /// Its answers by item: the text, iImage, cChildren and whether
        /// to add TVIF_DI_SETITEM.
        answers: HashMap<u32, (&'static str, i32, i32, bool)>,
        /// Every notification its window was sent: the code, and an
        /// NMTREEVIEW's action, old item and new item.
        told: Vec<(i32, u32, u32, u32)>,
        /// The same as tree984.c prints them (#984), the items by their
        /// place in `order`; and the codes answered with 1.
        log: Vec<String>,
        order: Vec<u32>,
        refuse: Vec<i32>,
        /// NM_CUSTOMDRAW (#1007): each one written down as `tips1003.c`
        /// prints it (the items by their place in `order`); the answers
        /// at CDDS_PREPAINT and CDDS_ITEMPREPAINT, the item answered
        /// CDRF_SKIPDEFAULT and the colours given at CDDS_ITEMPREPAINT.
        drawn: Vec<String>,
        draw_answers: (u32, u32),
        draw_skip: u32,
        draw_colours: Option<(u32, u32)>,
        /// #1020: every NM_CUSTOMDRAW as `draw1013.c` prints it, and the
        /// font put in the DC for CDRF_NEWFONT.
        drawn1020: Vec<String>,
        draw_font: Option<u32>,
    }

    /// The program's window that holds the tree, and its procedure.
    const PARENT: u32 = 0x200;
    const PARENT_PROC: u32 = 0x40_2000;

    #[derive(Clone, Copy)]
    enum Meanwhile {
        Nothing,
        SortAgain(u32),
        Delete(u32),
        Insert(u32),
        Destroy,
    }

    const COMPARE: u32 = 0x40_1000;

    impl<'a> Program<'a> {
        fn new(ctx: &'a ApiContext, ptr_size: u32) -> Self {
            let hwnd = 0x300;
            ctx.shared.borrow_mut().gui.windows.push(crate::win32::GuestWindow { hwnd, class: "SysTreeView32".into(), width: 200, height: 300, ..Default::default() });
            Self { memory: Sparse::default(), ptr_size, ctx, hwnd, calls: Vec::new(), answer: |_, _, _| 0, fails_at: usize::MAX, meanwhile_at: usize::MAX, meanwhile: Meanwhile::Nothing, inner: None, asked: Vec::new(), answers: HashMap::new(), told: Vec::new(), log: Vec::new(), order: Vec::new(), refuse: Vec::new(), drawn: Vec::new(), draw_answers: (0, 0), draw_skip: 0, draw_colours: None, drawn1020: Vec::new(), draw_font: None }
        }

        /// Put the tree in the program's window, whose procedure is a
        /// Unicode one or not (#733).
        fn parented(&mut self, wide: bool) {
            let mut shared = self.ctx.shared.borrow_mut();
            shared.gui.windows.push(crate::win32::GuestWindow { hwnd: PARENT, wndproc: PARENT_PROC, class: "Program".into(), width: 400, height: 400, ..Default::default() });
            shared.gui.window_mut(self.hwnd).unwrap().parent = PARENT;
            if wide {
                shared.gui.unicode_procs.insert(PARENT_PROC);
            }
        }

        /// The program's window procedure: TVN_GETDISPINFO answered by
        /// `answers`, in the character set of its code.
        fn parent_proc(&mut self, msg: u32, lparam: u32) -> u32 {
            if msg != WM_NOTIFY {
                return 0;
            }
            let x64 = self.ptr_size == 8;
            let code = View::new(self, &NMHDR, lparam).get32(self, 2);
            if code == crate::win32::header::NM_CUSTOMDRAW {
                return self.custom_draw(lparam);
            }
            if code != TVN_GETDISPINFOA && code != TVN_GETDISPINFOW {
                let (action_at, old_at, new_at, _) = nmtreeview_offsets(self);
                let action = self.read_u32(lparam + action_at).unwrap_or(0);
                let (old, new) = (View::new(self, &TVITEM, lparam + old_at).get32(self, 1), View::new(self, &TVITEM, lparam + new_at).get32(self, 1));
                self.told.push((code as i32, action, old, new));
                let line = self.logged(code as i32, lparam);
                self.log.push(line);
                return u32::from(self.refuse.contains(&(code as i32)));
            }
            let item = View::new(self, &TVITEM, lparam + NMHDR.size(x64));
            let (mask, handle) = (item.get32(self, 0), item.get32(self, 1));
            self.asked.push((code, handle, mask));
            let Some(&(text, image, children, keep)) = self.answers.get(&handle) else { return 0 };
            if mask & TVIF_TEXT != 0 {
                let (buffer, capacity) = (item.get32(self, 4), item.get32(self, 5));
                assert!(capacity as usize > text.len());
                let bytes = if code == TVN_GETDISPINFOW { crate::win32::nt6::testing::wide(text) } else { [text.as_bytes(), b"\0"].concat() };
                self.write_bytes(buffer, &bytes);
            }
            item.set(self, 6, image as u32);
            item.set(self, 8, children as u32);
            if keep {
                item.set(self, 0, mask | TVIF_DI_SETITEM);
            }
            0
        }

        /// NM_CUSTOMDRAW written down (stage, rectangle; a row's item,
        /// state, lParam, colours and, before it is drawn, its depth) and
        /// answered.
        fn custom_draw(&mut self, lparam: u32) -> u32 {
            use crate::win32::header::{CDDS_ITEM, NMCD_ITEM, NMCD_LPARAM, NMCD_RECT, NMCD_STAGE, NMCD_STATE};
            let view = View::new(self, &NMTVCUSTOMDRAW, lparam);
            let stage = view.get32(self, NMCD_STAGE);
            let r = crate::win32::gdi::read_rect(self, view.at(NMCD_RECT)).unwrap();
            let mut line = format!("stage {stage:#x} rc {} {} {} {}", r.left, r.top, r.right, r.bottom);
            let mut answer = 0;
            if stage & CDDS_ITEM != 0 {
                let handle = view.get32(self, NMCD_ITEM);
                let index = self.order.iter().position(|&h| h == handle).map_or(-1, |i| i as i32);
                let (state, param, text, back) = (view.get32(self, NMCD_STATE), view.get32(self, NMCD_LPARAM), view.get32(self, NMTV_TEXT), view.get32(self, NMTV_TEXTBK));
                line += &format!(" item {index} state {state:#x} lParam {param} text {text:#x} back {back:#x}");
                if stage == CDDS_ITEMPREPAINT {
                    line += &format!(" level {}", view.get32(self, NMTV_LEVEL) as i32);
                    answer = if handle == self.draw_skip { CDRF_SKIPDEFAULT } else { self.draw_answers.1 };
                    if let Some((text, back)) = self.draw_colours {
                        view.set(self, NMTV_TEXT, text);
                        view.set(self, NMTV_TEXTBK, back);
                    }
                }
            } else if stage == CDDS_PREPAINT {
                answer = self.draw_answers.0;
            }
            // (The answer as C's %#lx prints it.)
            self.drawn.push(if answer == 0 { format!("{line} -> 0") } else { format!("{line} -> {answer:#x}") });
            // As `draw1013.c` prints it (#1020): every field, the stage by
            // its name; the font given for CDRF_NEWFONT put in the DC.
            {
                use crate::win32::header::{NMCD_HDC, NMCD_ITEM, NMCD_LPARAM, NMCD_STATE};
                let handle = view.get32(self, NMCD_ITEM);
                let index = self.order.iter().position(|&h| h == handle).map_or(-1, |i| i as i32);
                let name = match stage {
                    CDDS_PREPAINT => "PREPAINT",
                    CDDS_POSTPAINT => "POSTPAINT",
                    CDDS_ITEMPREPAINT => "ITEMPREPAINT",
                    CDDS_ITEMPOSTPAINT => "ITEMPOSTPAINT",
                    _ => "?",
                };
                let level = if stage & CDDS_ITEM != 0 { view.get32(self, NMTV_LEVEL) as i32 } else { 0 };
                let (state, param, text, back) = (view.get32(self, NMCD_STATE), view.get32(self, NMCD_LPARAM), view.get32(self, NMTV_TEXT), view.get32(self, NMTV_TEXTBK));
                self.drawn1020.push(format!("NM_CUSTOMDRAW {name} rc {} {} {} {} item {index} state {state:#x} lParam {param} text {text:#x} back {back:#x} level {level} -> {answer:#x}", r.left, r.top, r.right, r.bottom));
                if let (true, Some(font)) = (stage == CDDS_ITEMPREPAINT && answer & 0x2 != 0, self.draw_font) {
                    let hdc = view.get32(self, NMCD_HDC);
                    if let Some(dc) = self.ctx.shared.borrow_mut().gdi.dcs.get_mut(&hdc) {
                        dc.attrs.font = font;
                    }
                }
            }
            answer
        }

        /// A notification as tree984.c prints it.
        fn logged(&mut self, code: i32, lparam: u32) -> String {
            let x64 = self.ptr_size == 8;
            let at = NMHDR.size(x64);
            let index = |program: &Self, handle: u32| program.order.iter().position(|&h| h == handle).map_or(if handle == 0 { -1 } else { 9 }, |i| i as i32);
            match code {
                -419..=-416 => {
                    let item = if x64 { at + 8 } else { at + 4 };
                    let handle = self.read_u32(lparam + item).unwrap();
                    let after = item + self.ptr_size;
                    let (changed, new, old) = (self.read_u32(lparam + at).unwrap(), self.read_u32(lparam + after).unwrap(), self.read_u32(lparam + after + 4).unwrap());
                    format!("WM_NOTIFY {code} item {} changed {changed:x} new {new:x} old {old:x}", index(self, handle))
                }
                -450 | -451 | -401 | -402 => {
                    let (action_at, old_at, new_at, _) = nmtreeview_offsets(self);
                    let action = self.read_u32(lparam + action_at).unwrap();
                    let (old, new) = (View::new(self, &TVITEM, lparam + old_at).get32(self, 1), View::new(self, &TVITEM, lparam + new_at).get32(self, 1));
                    let state = View::new(self, &TVITEM, lparam + new_at).get32(self, 2);
                    format!("WM_NOTIFY {code} action {action} old {} new {} new state {state:x}", index(self, old), index(self, new))
                }
                -412 => format!("WM_NOTIFY {code} key {:x}", self.read_u32(lparam + at).unwrap() & 0xFFFF),
                -24 => {
                    let handle = self.read_u32(lparam + at).unwrap();
                    let after = at + self.ptr_size;
                    let (old, new) = (self.read_u32(lparam + after).unwrap(), self.read_u32(lparam + after + 4).unwrap());
                    format!("WM_NOTIFY {code} item {} old {old} new {new}", index(self, handle))
                }
                _ => format!("WM_NOTIFY {code}"),
            }
        }

        /// TVM_INSERTITEMA of an item whose text, image and children are
        /// the parent's to give (LPSTR_TEXTCALLBACK, I_IMAGECALLBACK,
        /// I_CHILDRENCALLBACK), under `parent` after `after`.
        fn insert_callback(&mut self, parent: u32, after: u32) -> u32 {
            let block = 0x1_0000;
            let size = self.ptr_size;
            self.write_ptr(block, u64::from(parent));
            self.write_ptr(block + size, u64::from(after));
            let item = View::new(self, &TVITEM, block + 2 * size);
            item.set(self, 0, TVIF_TEXT | TVIF_IMAGE | TVIF_CHILDREN);
            item.set_wide(self, 4, u64::MAX >> (64 - 8 * size));
            item.set(self, 6, I_CALLBACK as u32);
            item.set(self, 8, I_CALLBACK as u32);
            self.send(0x1100, 0, block)
        }

        /// TVM_GETITEMA/W of `mask` of an item: its text, iImage and
        /// cChildren.
        fn get(&mut self, handle: u32, mask: u32, wide: bool) -> (String, i32, i32) {
            let (block, buffer) = (0x1_2000, 0x1_3000);
            self.write_bytes(buffer, &[0; 64]);
            let item = View::new(self, &TVITEM, block);
            for (field, value) in [(0, mask), (1, handle), (4, buffer), (5, 32), (6, 0), (8, 0)] {
                item.set(self, field, value);
            }
            assert_eq!(self.send(if wide { 0x113E } else { 0x110C }, 0, block), 1);
            let text = if wide { String::from_utf16_lossy(&unicode::read_wstr(self, buffer)) } else { String::from_utf8_lossy(&crate::win32::read_cstr(self, buffer)).into_owned() };
            (text, item.get32(self, 6) as i32, item.get32(self, 8) as i32)
        }

        fn send(&mut self, msg: u32, wparam: u32, lparam: u32) -> u32 {
            let (ctx, hwnd) = (self.ctx, self.hwnd);
            treeview_proc(ctx, self, hwnd, msg, wparam, lparam)
        }

        /// TVM_INSERTITEMA of `text` with `lparam` under `parent` after
        /// `after`.
        fn insert(&mut self, parent: u32, after: u32, text: &str, lparam: u64) -> u32 {
            let (block, label) = (0x1_0000, 0x2_0000);
            self.write_bytes(label, &[text.as_bytes(), b"\0"].concat());
            let size = self.ptr_size;
            self.write_ptr(block, u64::from(parent));
            self.write_ptr(block + size, u64::from(after));
            let item = View::new(self, &TVITEM, block + 2 * size);
            item.set(self, 0, TVIF_TEXT | TVIF_PARAM);
            item.set(self, 4, label);
            item.set_wide(self, 9, lparam);
            self.send(0x1100, 0, block)
        }

        /// TVM_SORTCHILDRENCB of `parent`'s children with lParamSort.
        fn sort_cb(&mut self, parent: u32, lparam_sort: u64) -> u32 {
            let block = 0x1_1000;
            let size = self.ptr_size;
            self.write_ptr(block, u64::from(parent));
            self.write_ptr(block + size, u64::from(COMPARE));
            self.write_ptr(block + 2 * size, lparam_sort);
            self.send(0x1115, 0, block)
        }

        /// The texts of `parent`'s children (0: the top items), in order.
        fn names(&self, parent: u32) -> Vec<String> {
            with_tree(self.ctx, self.hwnd, |tree| {
                let list = if parent == 0 { tree.roots.clone() } else { tree.items[&parent].children.clone() };
                list.iter().map(|h| String::from_utf16_lossy(&tree.items[h].text)).collect()
            })
        }

        fn called(&mut self, args: [u64; 3]) -> Option<u32> {
            if self.calls.len() >= self.fails_at {
                return None;
            }
            self.calls.push((args[0], args[1], args[2]));
            if self.calls.len() == self.meanwhile_at {
                match self.meanwhile {
                    Meanwhile::Nothing => {}
                    Meanwhile::SortAgain(parent) => {
                        let answer = self.send(0x1113, 0, parent);
                        self.inner = Some(answer);
                    }
                    Meanwhile::Delete(item) => {
                        self.send(0x1101, 0, item);
                    }
                    Meanwhile::Insert(parent) => {
                        self.insert(parent, TVI_LAST, "new", 0);
                    }
                    Meanwhile::Destroy => {
                        self.send(user::WM_DESTROY, 0, 0);
                        let hwnd = self.hwnd;
                        self.ctx.shared.borrow_mut().gui.windows.retain(|w| w.hwnd != hwnd);
                    }
                }
            }
            Some((self.answer)(args[0], args[1], args[2]) as u32)
        }
    }

    impl GuestMemory for Program<'_> {
        fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
            self.memory.read_bytes(va, len)
        }
        fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
            self.memory.write_bytes(va, bytes)
        }
        fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
            self.memory.write_u32(va, value)
        }
        fn ptr_size(&self) -> u32 {
            self.ptr_size
        }
        fn call_guest_ex(&mut self, func: u32, args: &[u32], _ebp: Option<u32>, _ecx: Option<u32>) -> Option<u32> {
            if func == PARENT_PROC {
                return Some(self.parent_proc(args[1], args[3]));
            }
            assert_eq!(self.ptr_size, 4, "a 32-bit call");
            assert_eq!((func, args.len()), (COMPARE, 3), "compare(lParam1, lParam2, lParamSort)");
            self.called([args[0], args[1], args[2]].map(u64::from))
        }
        fn call_guest_at(&mut self, func: u64, args: &[u64]) -> Option<u64> {
            if func == u64::from(PARENT_PROC) {
                return Some(u64::from(self.parent_proc(args[1] as u32, args[3] as u32)));
            }
            assert_eq!(self.ptr_size, 8, "a 64-bit call");
            assert_eq!((func, args.len()), (u64::from(COMPARE), 3), "compare(lParam1, lParam2, lParamSort)");
            self.called([args[0], args[1], args[2]]).map(u64::from)
        }
    }

    /// Wine's fill_treeview_sort_test: "root" with "Wasp" (its children
    /// "Vacuum", "Ocelot") and "Caribou" ("Newspaper", "Litter bin").
    fn fill_sort_test(program: &mut Program) -> (u32, u32, u32) {
        program.send(0x1101, 0, 0);
        let root = program.insert(TVI_ROOT, TVI_LAST, "root", 0);
        let wasp = program.insert(root, TVI_LAST, "Wasp", 0);
        let caribou = program.insert(root, TVI_LAST, "Caribou", 0);
        program.insert(wasp, TVI_LAST, "Vacuum", 0);
        program.insert(wasp, TVI_LAST, "Ocelot", 0);
        program.insert(caribou, TVI_LAST, "Newspaper", 0);
        program.insert(caribou, TVI_LAST, "Litter bin", 0);
        (root, wasp, caribou)
    }

    /// #724, Wine's test_TVM_SORTCHILDREN (it passes on Windows): an
    /// empty tree and an item without children are FALSE; NULL and
    /// TVI_ROOT sort the top items (one here: TRUE, nothing moves); an
    /// item's children are sorted by lstrcmpiW, stably ("I1" stays before
    /// "i1"), and only they: fRecurse changes nothing, the grandchildren
    /// keep their order. One child is TRUE; an unknown item FALSE. Both
    /// layouts.
    #[test]
    fn sortchildren_orders_the_children_by_lstrcmpi() {
        for ptr_size in [4, 8] {
            let ctx = ApiContext::default();
            let mut program = Program::new(&ctx, ptr_size);
            assert_eq!(program.send(0x1113, 0, 0), 0, "{ptr_size}: empty");
            assert_eq!(program.send(0x1113, 0, TVI_ROOT), 0, "{ptr_size}: empty");
            let root = program.insert(TVI_ROOT, TVI_LAST, "root", 0);
            assert_eq!(program.send(0x1113, 0, root), 0, "{ptr_size}: no children");
            assert_eq!(program.send(0x1113, 1, root), 0, "{ptr_size}: no children");
            let all = |program: &Program, root: u32, wasp: u32, caribou: u32| [program.names(0), program.names(root), program.names(wasp), program.names(caribou)].concat().join(",");
            for (wparam, lparam) in [(0, 0), (0, TVI_ROOT), (1, 0), (1, TVI_ROOT)] {
                let (root, wasp, caribou) = fill_sort_test(&mut program);
                assert_eq!(program.send(0x1113, wparam, lparam), 1, "{ptr_size}: {wparam} {lparam:x}");
                assert_eq!(all(&program, root, wasp, caribou), "root,Wasp,Caribou,Vacuum,Ocelot,Newspaper,Litter bin", "{ptr_size}: {wparam} {lparam:x}");
            }
            for wparam in [0, 1] {
                let (root, wasp, caribou) = fill_sort_test(&mut program);
                assert_eq!(program.send(0x1113, wparam, root), 1, "{ptr_size}");
                assert_eq!(all(&program, root, wasp, caribou), "root,Caribou,Wasp,Vacuum,Ocelot,Newspaper,Litter bin", "{ptr_size}: fRecurse {wparam}: the children only");
            }
            program.send(0x1101, 0, 0);
            let root = program.insert(TVI_ROOT, TVI_LAST, "root", 0);
            for text in ["I1", "i1"] {
                program.insert(root, TVI_LAST, text, 0);
            }
            assert_eq!(program.send(0x1113, 1, root), 1);
            assert_eq!(program.names(root), ["I1", "i1"], "{ptr_size}: equal ignoring case, kept");
            for text in ["pear", "Apple", "banana", "apple", "0", "cherry", "coop", "co-op"] {
                program.insert(TVI_ROOT, TVI_LAST, text, 0);
            }
            assert_eq!(program.send(0x1113, 0, TVI_ROOT), 1);
            assert_eq!(program.names(0), ["0", "Apple", "apple", "banana", "cherry", "coop", "co-op", "pear", "root"], "{ptr_size}: Windows' order");
            let one = program.insert(TVI_ROOT, TVI_LAST, "one", 0);
            program.insert(one, TVI_LAST, "only", 0);
            assert_eq!(program.send(0x1113, 0, one), 1, "{ptr_size}: one child");
            assert_eq!(program.send(0x1113, 0, 0x7777), 0, "{ptr_size}: no such item");
        }
    }

    /// #724: a sort moves items, not their states: the caret (selected
    /// item), an expanded item with its children shown under it, and the
    /// first visible row stay with their items and places.
    #[test]
    fn the_caret_and_the_expanded_items_follow_their_items() {
        for ptr_size in [4, 8] {
            let ctx = ApiContext::default();
            let mut program = Program::new(&ctx, ptr_size);
            let pear = program.insert(TVI_ROOT, TVI_LAST, "pear", 1);
            let fig = program.insert(TVI_ROOT, TVI_LAST, "fig", 2);
            let apple = program.insert(TVI_ROOT, TVI_LAST, "apple", 3);
            let seed = program.insert(pear, TVI_LAST, "seed", 4);
            program.send(0x1102, 2, pear);
            assert_eq!(program.send(0x110B, 9, fig), 1);
            let rows_now = |program: &Program| with_tree(program.ctx, program.hwnd, |tree| rows(tree));
            assert_eq!(rows_now(&program), [(pear, 0), (seed, 1), (fig, 0), (apple, 0)]);
            assert_eq!(program.send(0x1113, 0, TVI_ROOT), 1);
            assert_eq!(rows_now(&program), [(apple, 0), (fig, 0), (pear, 0), (seed, 1)], "{ptr_size}: pear expanded, its child under it");
            assert_eq!(program.send(0x110A, 9, 0), fig, "{ptr_size}: the caret");
            assert_eq!(program.send(0x1127, fig, TVIS_SELECTED), TVIS_SELECTED);
            assert_eq!(program.send(0x1127, pear, TVIS_EXPANDED), TVIS_EXPANDED);
            // By the program's function, the other way round.
            program.answer = |a, b, _| b as i32 - a as i32;
            assert_eq!(program.sort_cb(TVI_ROOT, 0), 1);
            assert_eq!(rows_now(&program), [(apple, 0), (fig, 0), (pear, 0), (seed, 1)], "{ptr_size}: lParams 3, 2, 1 down");
            program.answer = |a, b, _| a as i32 - b as i32;
            assert_eq!(program.sort_cb(0, 0), 1);
            assert_eq!(rows_now(&program), [(pear, 0), (seed, 1), (fig, 0), (apple, 0)], "{ptr_size}");
            assert_eq!(program.send(0x110A, 9, 0), fig, "{ptr_size}: the caret");
        }
    }

    /// #845: Right expands the selected item, then goes to its first
    /// child; Left goes back to the parent, then collapses it. A
    /// mirrored tree (WS_EX_LAYOUTRTL), whose items start at its right,
    /// has the two keys the other way round. The states are Windows'
    /// (the MIRROR guest on Server 2022 and 2025, run 50469810356: "a
    /// tree view's keys").
    #[test]
    fn left_and_right_walk_the_tree_and_a_mirrored_tree_swaps_them() {
        const RIGHT: u32 = 0x27;
        const LEFT: u32 = 0x25;
        // (the key, the root expanded, the leaf selected) after each key.
        let plain = [(RIGHT, true, false), (RIGHT, true, true), (LEFT, true, false), (LEFT, false, false), (LEFT, false, false), (RIGHT, true, false)];
        let mirrored = [(RIGHT, false, false), (RIGHT, false, false), (LEFT, true, false), (LEFT, true, true), (LEFT, true, true), (RIGHT, true, false)];
        for (ex_style, steps) in [(0, plain), (user::rtl::WS_EX_LAYOUTRTL, mirrored)] {
            let ctx = ApiContext::default();
            let mut program = Program::new(&ctx, 4);
            ctx.shared.borrow_mut().gui.window_mut(program.hwnd).unwrap().ex_style = ex_style;
            let root = program.insert(TVI_ROOT, TVI_LAST, "Root", 1);
            let leaf = program.insert(root, TVI_LAST, "Leaf", 2);
            assert_eq!(program.send(0x110B, 9, root), 1);
            for (at, (key, expanded, on_leaf)) in steps.into_iter().enumerate() {
                program.send(user::WM_KEYDOWN, key, 0);
                assert_eq!(program.send(0x1127, root, TVIS_EXPANDED) != 0, expanded, "ex style {ex_style:#x}, key {at}: expanded");
                assert_eq!(program.send(0x110A, 9, 0), if on_leaf { leaf } else { root }, "ex style {ex_style:#x}, key {at}: the caret");
            }
        }
    }

    /// #724: a click on a row selects the item drawn there, in the order
    /// a sort left: with "banana" selected and the top items sorted
    /// ("Apple", "apple", "banana", "pear"), banana is the third row and
    /// a click on the second row's label selects "apple": the parent is
    /// told NM_CLICK, then TVN_SELCHANGING and TVN_SELCHANGED (TVC_BYMOUSE,
    /// the old item, the new one; the W codes to a Unicode parent, as
    /// WinForms is), as tree984.c's real click on a label showed on
    /// Windows (#984). A click on the selected row tells NM_CLICK
    /// alone. Both layouts.
    #[test]
    fn a_click_on_a_row_selects_the_item_drawn_there_and_tells_the_parent() {
        for (ptr_size, wide) in [(4, false), (4, true), (8, true)] {
            let ctx = ApiContext::default();
            let mut program = Program::new(&ctx, ptr_size);
            program.parented(wide);
            let pear = program.insert(TVI_ROOT, TVI_LAST, "pear", 1);
            let big = program.insert(TVI_ROOT, TVI_LAST, "Apple", 2);
            let banana = program.insert(TVI_ROOT, TVI_LAST, "banana", 3);
            let apple = program.insert(TVI_ROOT, TVI_LAST, "apple", 4);
            assert_eq!(program.send(0x110B, 9, banana), 1);
            assert_eq!(program.send(0x1113, 0, TVI_ROOT), 1);
            assert_eq!(program.names(0), ["Apple", "apple", "banana", "pear"], "{ptr_size}");
            let height = program.send(0x111C, 0, 0) as i32;
            let label = |program: &mut Program, handle: u32| {
                let rect = 0x1_1000;
                program.write_ptr(rect, u64::from(handle));
                assert_eq!(program.send(0x1104, 1, rect), 1, "TVM_GETITEMRECT");
                [0, 4, 8, 12].map(|i| program.read_u32(rect + i).unwrap() as i32)
            };
            assert_eq!(label(&mut program, banana)[1], 2 * height, "{ptr_size}: the caret's row follows its item");
            let [left, top, _, bottom] = label(&mut program, apple);
            assert_eq!((top, bottom), (height, 2 * height), "{ptr_size}: the second row");
            program.told.clear();
            let at = ((left + 2) as u32) | (((top + bottom) / 2) as u32) << 16;
            program.send(user::WM_LBUTTONDOWN, 1, at);
            assert_eq!(program.send(0x110A, 9, 0), apple, "{ptr_size}: the caret");
            let (changing, changed) = if wide { (-450, -451) } else { (-401, -402) };
            assert_eq!(program.told, [(-2, 0, 0, 0), (changing, 1, banana, apple), (changed, 1, banana, apple)], "{ptr_size}, wide {wide}");
            assert_eq!(program.send(0x1127, banana, TVIS_SELECTED), 0, "{ptr_size}: the old one no longer");
            program.told.clear();
            program.send(user::WM_LBUTTONDOWN, 1, at);
            assert_eq!(program.told, [(-2, 0, 0, 0)], "{ptr_size}: NM_CLICK alone");
            let _ = (pear, big);
        }
    }

    /// #724, Wine's TREEVIEW_InsertItemT: TVI_SORT walks the siblings in
    /// their order and goes before the first lstrcmpW puts after the new
    /// one, or after the first equal one (not after all of them).
    #[test]
    fn tvi_sort_goes_after_the_first_equal_sibling() {
        let wide = |s: &str| s.encode_utf16().collect::<Vec<u16>>();
        let place = |siblings: &[&str], new: &str| sorted_place(siblings.iter().map(|s| wide(s)), &wide(new));
        assert_eq!(place(&["b", "a", "b"], "b"), 1);
        assert_eq!(place(&["c", "a"], "b"), 0, "before the first after it, unsorted or not");
        assert_eq!(place(&["a", "b"], "c"), usize::MAX, "last");
        assert_eq!(place(&["Apple", "apple"], "apple"), 0, "lstrcmpW: \"apple\" before \"Apple\"");
        assert_eq!(place(&[], "x"), usize::MAX);
        for ptr_size in [4, 8] {
            let ctx = ApiContext::default();
            let mut program = Program::new(&ctx, ptr_size);
            for (text, lparam) in [("b", 1), ("a", 2), ("b", 3)] {
                program.insert(TVI_ROOT, TVI_LAST, text, lparam);
            }
            program.insert(TVI_ROOT, TVI_SORT, "b", 4);
            let params = with_tree(&ctx, program.hwnd, |tree| tree.roots.iter().map(|h| tree.items[h].lparam).collect::<Vec<_>>());
            assert_eq!(params, [1, 4, 2, 3], "{ptr_size}");
        }
    }

    /// #724: TVM_SORTCHILDRENCB calls the program's function with two
    /// children's lParams and lParamSort, in full in a 64-bit process,
    /// and orders them by its answers, stably; an item's children as the
    /// top items. TVM_GETITEM gives the lParam back in full.
    #[test]
    fn sortchildrencb_orders_by_the_programs_function() {
        for ptr_size in [4u32, 8] {
            let ctx = ApiContext::default();
            let mut program = Program::new(&ctx, ptr_size);
            // Above 4 GiB in a 64-bit process.
            let high = if ptr_size == 8 { 1u64 << 33 } else { 0 };
            let sort = if ptr_size == 8 { 0x1_0000_0005 } else { 5 };
            let parent = program.insert(TVI_ROOT, TVI_LAST, "parent", 0);
            for (text, key) in [("w", 30), ("x", 10), ("y", 20), ("z", 10)] {
                program.insert(parent, TVI_LAST, text, high | key);
            }
            program.answer = |a, b, _| (a as u32) as i32 - (b as u32) as i32;
            assert_eq!(program.sort_cb(parent, sort), 1, "{ptr_size}");
            assert_eq!(program.names(parent), ["x", "z", "y", "w"], "{ptr_size}");
            assert!(!program.calls.is_empty());
            assert!(program.calls.iter().all(|&(a, b, s)| [10, 20, 30].map(|k| high | k).contains(&a) && [10, 20, 30].map(|k| high | k).contains(&b) && s == sort), "{ptr_size}: {:x?}", program.calls);
            // TVM_GETITEMA with TVIF_PARAM.
            let first = program.send(0x110A, 4, parent);
            let item = 0x1_2000;
            let view = View::new(&program, &TVITEM, item);
            view.set(&mut program, 0, TVIF_PARAM);
            view.set(&mut program, 1, first);
            assert_eq!(program.send(0x110C, 0, item), 1);
            assert_eq!(view.get(&mut program, 9), high | 10, "{ptr_size}");
            // The top items.
            program.insert(TVI_ROOT, TVI_LAST, "top", 0);
            program.answer = |a, b, _| (b as u32) as i32 - (a as u32) as i32;
            program.calls.clear();
            assert_eq!(program.sort_cb(TVI_ROOT, 0), 1);
            assert_eq!(program.calls.len(), 1, "{ptr_size}: two top items, one question");
        }
    }

    /// #724: a sort survives the program's function: one answering
    /// "after" whatever it is asked ends in a bounded number of calls with
    /// every child once; a call that fails keeps the order (FALSE); no
    /// TVSORTCB, no function and an unknown parent are FALSE without a
    /// call. A sort from inside the function fails (the outer one goes
    /// on); deleting or adding a child, or destroying the tree,
    /// meanwhile makes the sort FALSE with the tree as the program left
    /// it.
    #[test]
    fn a_sort_survives_the_programs_function() {
        for ptr_size in [4, 8] {
            let ctx = ApiContext::default();
            let mut program = Program::new(&ctx, ptr_size);
            let parent = program.insert(TVI_ROOT, TVI_LAST, "parent", 0);
            let labels: Vec<String> = (0..50).map(|i| format!("{i:02}")).collect();
            let children: Vec<u32> = labels.iter().enumerate().map(|(i, label)| program.insert(parent, TVI_LAST, label, i as u64)).collect();
            program.answer = |_, _, _| 1;
            assert_eq!(program.sort_cb(parent, 0), 1);
            assert!(program.calls.len() <= 50 * 6, "{ptr_size}: {} calls", program.calls.len());
            let mut after = program.names(parent);
            after.sort();
            assert_eq!(after, labels, "{ptr_size}: each child once");
            let before = program.names(parent);
            program.calls.clear();
            program.answer = |a, b, _| a as i32 - b as i32;
            program.fails_at = 3;
            assert_eq!(program.sort_cb(parent, 0), 0, "{ptr_size}: a call failed");
            assert_eq!(program.names(parent), before, "{ptr_size}: kept");
            program.fails_at = usize::MAX;
            assert_eq!(program.sort_cb(parent, 0), 1, "{ptr_size}: the sort ended");
            assert_eq!(program.names(parent), labels, "{ptr_size}");
            program.calls.clear();
            assert_eq!(program.send(0x1115, 0, 0), 0, "{ptr_size}: no TVSORTCB");
            assert_eq!(program.sort_cb(0x7777, 0), 0, "{ptr_size}: no such parent");
            let block = 0x1_1000;
            let size = program.ptr_size;
            program.write_ptr(block, u64::from(parent));
            program.write_ptr(block + size, 0);
            assert_eq!(program.send(0x1115, 0, block), 0, "{ptr_size}: no function");
            assert!(program.calls.is_empty());
            // A sort from inside: FALSE; the outer one sorts.
            program.answer = |a, b, _| b as i32 - a as i32;
            (program.meanwhile_at, program.meanwhile) = (2, Meanwhile::SortAgain(parent));
            assert_eq!(program.sort_cb(parent, 0), 1, "{ptr_size}");
            assert_eq!(program.inner, Some(0), "{ptr_size}: a sort during a sort");
            assert_eq!(program.names(parent).first().map(String::as_str), Some("49"));
            // Deleting a child meanwhile.
            program.calls.clear();
            (program.meanwhile_at, program.meanwhile) = (3, Meanwhile::Delete(children[7]));
            let before: Vec<String> = program.names(parent).into_iter().filter(|l| l != "07").collect();
            assert_eq!(program.sort_cb(parent, 0), 0, "{ptr_size}: the children changed");
            assert_eq!(program.names(parent), before, "{ptr_size}: as the program left them");
            program.calls.clear();
            (program.meanwhile_at, program.meanwhile) = (3, Meanwhile::Insert(parent));
            assert_eq!(program.sort_cb(parent, 0), 0, "{ptr_size}: a child added");
            assert_eq!(program.names(parent).last().map(String::as_str), Some("new"));
            program.calls.clear();
            (program.meanwhile_at, program.meanwhile) = (3, Meanwhile::Destroy);
            assert_eq!(program.sort_cb(parent, 0), 0, "{ptr_size}: destroyed");
            assert!(!ctx.shared.borrow_mut().gui.ext.get_mut::<crate::win32::comctl32::Controls>().tree_views.contains_key(&program.hwnd), "{ptr_size}: nothing left of it");
        }
    }

    /// #735: a tree tells a parent that takes Unicode with the W codes
    /// (TVN_SELCHANGEDW -451, TVN_ITEMEXPANDINGW -454, ...), an ANSI one
    /// with the A codes; NM_CLICK and TVN_KEYDOWN have one code.
    #[test]
    fn a_unicode_parent_hears_the_w_codes() {
        assert_eq!(notify_code(TVN_SELCHANGEDA, true) as i32, -451);
        assert_eq!(notify_code(TVN_SELCHANGINGA, true) as i32, -450);
        assert_eq!(notify_code(TVN_ITEMEXPANDINGA, true) as i32, -454);
        assert_eq!(notify_code(TVN_ITEMEXPANDEDA, true) as i32, -455);
        assert_eq!(notify_code(TVN_SELCHANGEDA, false), TVN_SELCHANGEDA);
        for code in [NM_CLICK, NM_DBLCLK, TVN_KEYDOWN] {
            assert_eq!(notify_code(code, true), code);
        }
    }

    /// #733, Wine's test_callback: an item inserted with
    /// LPSTR_TEXTCALLBACK (or a NULL pszText) has the text its parent
    /// gives when asked, TVN_GETDISPINFOA to an ANSI window, W to a
    /// Unicode one, with TVIF_TEXT and the item: TVM_GETITEM(A/W)
    /// returns it, TVM_SORTCHILDREN and TVI_SORT order by it (the
    /// inserted item's asked first). Asked each time, until the answer
    /// says TVIF_DI_SETITEM; a text set later is the item's own. Both
    /// layouts.
    #[test]
    fn callback_texts_are_asked_of_the_parent() {
        for ptr_size in [4, 8] {
            for wide in [false, true] {
                let ctx = ApiContext::default();
                let mut program = Program::new(&ctx, ptr_size);
                program.parented(wide);
                let code = if wide { TVN_GETDISPINFOW } else { TVN_GETDISPINFOA };
                let items: Vec<u32> = (0..3).map(|_| program.insert_callback(TVI_ROOT, TVI_LAST)).collect();
                for (&item, text) in items.iter().zip(["pear", "Apple", "banana"]) {
                    program.answers.insert(item, (text, 0, 0, false));
                }
                let case = format!("{ptr_size} {wide}");
                assert_eq!(program.get(items[0], TVIF_TEXT, wide).0, "pear", "{case}");
                assert_eq!(program.asked, [(code, items[0], TVIF_TEXT)], "{case}");
                assert_eq!(program.get(items[0], TVIF_TEXT, !wide).0, "pear", "{case}: the other kind of TVM_GETITEM");
                assert_eq!(program.asked.len(), 2, "{case}: asked again");
                // An item with its own text is not asked about.
                let own = program.insert(TVI_ROOT, TVI_LAST, "cherry", 0);
                program.asked.clear();
                assert_eq!(program.get(own, TVIF_TEXT, wide).0, "cherry", "{case}");
                assert!(program.asked.is_empty(), "{case}");
                assert_eq!(program.send(0x1113, 0, TVI_ROOT), 1, "{case}");
                assert_eq!(program.names(0), ["Apple", "banana", "cherry", "pear"], "{case}: sorted by the parent's texts");
                assert_eq!(program.asked.iter().filter(|a| a.2 == TVIF_TEXT).count(), 3, "{case}: each callback asked");
                // TVI_SORT: the new item's text, then its siblings' until
                // its place.
                let next = program.ctx.shared.borrow().gui.ext.get::<crate::win32::comctl32::Controls>().tree_views[&program.hwnd].next;
                program.answers.insert(next, ("avocado", 0, 0, false));
                program.asked.clear();
                assert_eq!(program.insert_callback(TVI_ROOT, TVI_SORT), next, "{case}");
                assert_eq!(program.names(0), ["Apple", "avocado", "banana", "cherry", "pear"], "{case}");
                let asked: Vec<u32> = program.asked.iter().map(|a| a.1).collect();
                assert_eq!(asked, [next, items[1], items[2]], "{case}: stops at its place");
                // TVIF_DI_SETITEM: kept, asked no more.
                program.answers.insert(items[0], ("plum", 0, 0, true));
                program.asked.clear();
                assert_eq!(program.get(items[0], TVIF_TEXT, wide).0, "plum", "{case}");
                program.answers.insert(items[0], ("other", 0, 0, true));
                assert_eq!(program.get(items[0], TVIF_TEXT, wide).0, "plum", "{case}");
                assert_eq!(program.asked.len(), 1, "{case}: once");
                // A text of its own set (TVM_SETITEMA) ends the callback;
                // NULL starts one.
                let set = |program: &mut Program, item: u32, text: u32| {
                    let block = 0x1_4000;
                    let view = View::new(program, &TVITEM, block);
                    for (field, value) in [(0, TVIF_TEXT), (1, item), (4, text)] {
                        view.set(program, field, value);
                    }
                    program.write_bytes(0x1_5000, b"fig\0");
                    assert_eq!(program.send(0x110D, 0, block), 1);
                };
                set(&mut program, items[1], 0x1_5000);
                program.asked.clear();
                assert_eq!(program.get(items[1], TVIF_TEXT, wide).0, "fig", "{case}");
                assert!(program.asked.is_empty(), "{case}");
                set(&mut program, items[1], 0);
                assert_eq!(program.get(items[1], TVIF_TEXT, wide).0, "Apple", "{case}: NULL is a callback");
            }
        }
    }

    /// #733: I_IMAGECALLBACK and I_CHILDRENCALLBACK are asked with
    /// TVIF_IMAGE and TVIF_CHILDREN: TVM_GETITEM returns the answers;
    /// painting asks the rows shown for all their callbacks at once
    /// (TVIF_TEXT | TVIF_IMAGE | TVIF_SELECTEDIMAGE... as callbacks are)
    /// and a cChildren of 1 shows a button though there are no children.
    /// A parent that does not answer leaves an empty text and no button.
    #[test]
    fn image_and_children_callbacks_are_asked_too() {
        for ptr_size in [4, 8] {
            let ctx = ApiContext::default();
            let mut program = Program::new(&ctx, ptr_size);
            program.parented(false);
            let (a, b) = (program.insert_callback(TVI_ROOT, TVI_LAST), program.insert_callback(TVI_ROOT, TVI_LAST));
            program.answers.insert(a, ("folder", 5, 1, false));
            assert_eq!(program.get(a, TVIF_IMAGE | TVIF_CHILDREN, false), (String::new(), 5, 1), "{ptr_size}");
            assert_eq!(program.asked, [(TVN_GETDISPINFOA, a, TVIF_IMAGE | TVIF_CHILDREN)], "{ptr_size}");
            program.asked.clear();
            program.send(user::WM_PAINT, 0, 0);
            assert_eq!(program.asked, [(TVN_GETDISPINFOA, a, TVIF_TEXT | TVIF_IMAGE | TVIF_CHILDREN), (TVN_GETDISPINFOA, b, TVIF_TEXT | TVIF_IMAGE | TVIF_CHILDREN)], "{ptr_size}");
            let tree = with_tree(&ctx, program.hwnd, |tree| tree.clone());
            assert!(tree.items[&a].has_children && !tree.items[&b].has_children, "{ptr_size}");
            assert_eq!((String::from_utf16_lossy(&tree.items[&a].text), tree.items[&a].image, String::from_utf16_lossy(&tree.items[&b].text)), ("folder".to_string(), 5, String::new()), "{ptr_size}");
        }
    }

    /// #733, Wine's TREEVIEW_ProcessLetterKeys: typed characters select
    /// the next row (expanded children included) whose text starts with
    /// them, case ignored, a callback's text asked; quick ones add up, a
    /// pause starts again; one character searches after the selection
    /// and wraps round; the same one typed quickly steps through the rows
    /// starting with it; a space is not searched for.
    #[test]
    fn typed_characters_select_the_row_they_start() {
        let ctx = ApiContext::default();
        let mut program = Program::new(&ctx, 4);
        program.parented(false);
        let fruit = program.insert(TVI_ROOT, TVI_LAST, "Fruit", 0);
        let kiwi = program.insert(fruit, TVI_LAST, "kiwi", 0);
        let kaki = program.insert_callback(fruit, TVI_LAST);
        program.answers.insert(kaki, ("Kaki", 0, 0, false));
        let keel = program.insert(TVI_ROOT, TVI_LAST, "keel", 0);
        program.send(0x1102, 2, fruit);
        let hwnd = program.hwnd;
        let caret = |program: &mut Program| program.send(0x110A, 9, 0);
        let key = |program: &mut Program, ch: u8, at: u64| letter_key(&ctx, program, hwnd, u32::from(ch), at);
        key(&mut program, b'k', 1000);
        assert_eq!(caret(&mut program), kiwi, "the first k");
        key(&mut program, b'k', 2000);
        assert_eq!(caret(&mut program), kaki, "the next k, after a pause: the parent's text");
        key(&mut program, b'K', 3000);
        assert_eq!(caret(&mut program), keel);
        key(&mut program, b'k', 4000);
        assert_eq!(caret(&mut program), kiwi, "round again");
        key(&mut program, b'k', 4100);
        assert_eq!(caret(&mut program), kaki, "k k quickly: the next k");
        key(&mut program, b'f', 5000);
        key(&mut program, b'r', 5100);
        assert_eq!(caret(&mut program), fruit, "fr");
        key(&mut program, b'k', 6000);
        key(&mut program, b'e', 6100);
        assert_eq!(caret(&mut program), keel, "ke");
        key(&mut program, b' ', 7000);
        key(&mut program, b'z', 8000);
        assert_eq!(caret(&mut program), keel, "nothing starts with z");
    }

    /// The rows of the program's tree drawn by `draw_lines` (rows 16
    /// high) on a white surface 120 x 100.
    fn drawn(program: &Program, style: u32, themed: bool) -> crate::win32::gfx::Surface {
        let tree = with_tree(program.ctx, program.hwnd, |tree| tree.clone());
        let mut surface = crate::win32::gfx::Surface::new(120, 100, 32);
        let mut p = user::Painter { surface: &mut surface, clip: crate::win32::gfx::Region::from_rect(Rect::new(0, 0, 120, 100)), ox: 0, oy: 0, mirror: None };
        p.fill(Rect::new(0, 0, 120, 100), 0xFFFFFF);
        for (row, &shown) in rows(&tree).iter().enumerate() {
            draw_lines(&mut p, &tree, style, shown, row as i32 * 16, 16, themed);
        }
        surface
    }

    fn at(surface: &crate::win32::gfx::Surface, x: i32, y: i32) -> u32 {
        surface.get(x, y).unwrap() & 0xFF_FFFF
    }

    /// "A" (expanded: "A1", "A2" with a child, collapsed) and "B".
    fn lines_tree(program: &mut Program) -> (u32, u32, u32, u32) {
        let a = program.insert(TVI_ROOT, TVI_LAST, "A", 0);
        let a1 = program.insert(a, TVI_LAST, "A1", 0);
        let a2 = program.insert(a, TVI_LAST, "A2", 0);
        program.insert(a2, TVI_LAST, "A2a", 0);
        let b = program.insert(TVI_ROOT, TVI_LAST, "B", 0);
        program.send(0x1102, 2, a);
        (a, a1, a2, b)
    }

    /// #734, as Windows draws them (Wine's TREEVIEW_DrawItemLines, its
    /// pixels checked against native): TVS_HASLINES joins the rows with
    /// dotted lines, every other pixel, in COLOR_GRAYTEXT, at the middle
    /// of each row rounded to a dot (row 0..16: y 10) from the label's
    /// column (x 19 at the top) left to the button's middle (x 9); the
    /// column of a parent whose sibling follows runs on through its
    /// children's rows; the first item has no line above it, the last
    /// none below. TVS_HASBUTTONS: a 9 x 9 box over them in the line
    /// colour, white inside, a black minus (expanded) or plus.
    #[test]
    fn lines_join_the_rows_dotted_as_on_windows() {
        let ctx = ApiContext::default();
        let mut program = Program::new(&ctx, 4);
        lines_tree(&mut program);
        let style = TVS_HASLINES | TVS_HASBUTTONS | TVS_LINESATROOT;
        let s = drawn(&program, style, false);
        let (line, white, black) = (sys_color(17), 0xFFFFFF, 0x000000);
        // A's column from A1's row down to B's: dots on even rows.
        for y in 16..58 {
            assert_eq!(at(&s, 9, y), if y % 2 == 0 { line } else { white }, "x 9, y {y}");
        }
        // B's line in: x 19 to 9, on odd x, at y 58; nothing below.
        for x in 8..22 {
            assert_eq!(at(&s, x, 58), if (9..=19).contains(&x) && x % 2 == 1 { line } else { white }, "B's row, x {x}");
        }
        assert_eq!((at(&s, 9, 60), at(&s, 9, 62)), (white, white), "B is the last");
        // A1's: its own column (x 28) from its row's top down to A2's.
        for y in 16..=32 {
            assert_eq!(at(&s, 28, y), if y % 2 == 0 { line } else { white }, "x 28, y {y}");
        }
        for x in 28..=38 {
            assert_eq!(at(&s, x, 26), if x % 2 == 0 { line } else { white }, "A1's row, x {x}");
        }
        // A's button over its lines: 9 x 9 at (5, 6), a minus; nothing
        // above it (the first item).
        for i in 0..9 {
            for (x, y) in [(5 + i, 6), (5 + i, 14), (5, 6 + i), (13, 6 + i)] {
                assert_eq!(at(&s, x, y), line, "A's box at {x}, {y}");
            }
        }
        assert_eq!((at(&s, 7, 10), at(&s, 11, 10), at(&s, 6, 10), at(&s, 9, 8)), (black, black, white, white), "a minus");
        assert_eq!((at(&s, 9, 4), at(&s, 9, 2)), (white, white), "nothing above the first item");
        // A2's: a plus at (24, 38), its sign's middle at (28, 42).
        assert_eq!((at(&s, 24, 38), at(&s, 32, 46), at(&s, 28, 40), at(&s, 28, 44), at(&s, 26, 42)), (line, line, black, black, black), "a plus");
        // A2's child is not shown (collapsed): no row 5.
        assert_eq!(at(&s, 9, 66), white);
    }

    /// #734: TVM_SETLINECOLOR colours the lines and the boxes and returns
    /// the old colour (CLR_DEFAULT at first, again after CLR_DEFAULT);
    /// TVM_SETINDENT moves each column (indent 30: A1's at x 45); without
    /// TVS_LINESATROOT the top items have neither lines nor buttons (A1's
    /// column is then x 9), without TVS_HASLINES only the buttons, at the
    /// rows' middles (row 0..16: y 8).
    #[test]
    fn the_line_colour_the_indent_and_the_styles_shape_the_lines() {
        let ctx = ApiContext::default();
        let mut program = Program::new(&ctx, 4);
        lines_tree(&mut program);
        let all = TVS_HASLINES | TVS_HASBUTTONS | TVS_LINESATROOT;
        assert_eq!(program.send(0x1129, 0, 0), CLR_DEFAULT);
        assert_eq!(program.send(0x1128, 0, 0x0000FF), CLR_DEFAULT, "TVM_SETLINECOLOR: red");
        assert_eq!(program.send(0x1129, 0, 0), 0x0000FF);
        let s = drawn(&program, all, false);
        assert_eq!((at(&s, 9, 16), at(&s, 5, 6)), (0xFF0000, 0xFF0000), "red lines and boxes");
        assert_eq!(program.send(0x1128, 0, CLR_DEFAULT), 0x0000FF);
        assert_eq!(program.send(0x1129, 0, 0), CLR_DEFAULT);
        program.send(0x1107, 30, 0);
        let s = drawn(&program, all, false);
        assert_eq!((at(&s, 15, 16), at(&s, 45, 16), at(&s, 9, 16)), (sys_color(17), sys_color(17), 0xFFFFFF), "indent 30");
        let s = drawn(&program, TVS_HASLINES | TVS_HASBUTTONS, false);
        program.send(0x1107, 19, 0);
        let s19 = drawn(&program, TVS_HASLINES | TVS_HASBUTTONS, false);
        assert_eq!(at(&s19, 9, 16), sys_color(17), "A1's column at the left");
        assert_eq!((at(&s19, 5, 6), at(&s19, 9, 10)), (0xFFFFFF, 0xFFFFFF), "no box, no line for A");
        assert_eq!(at(&s, 15, 16), sys_color(17), "indent 30 without TVS_LINESATROOT");
        let s = drawn(&program, TVS_HASBUTTONS | TVS_LINESATROOT, false);
        assert_eq!((at(&s, 9, 16), at(&s, 9, 20)), (0xFFFFFF, 0xFFFFFF), "no lines");
        assert_eq!((at(&s, 5, 4), at(&s, 13, 12), at(&s, 7, 8)), (sys_color(17), sys_color(17), 0x000000), "A's box at the row's middle");
    }

    /// #746: TVM_SETBKCOLOR and TVM_SETTEXTCOLOR keep their colours,
    /// TVM_GETBKCOLOR and TVM_GETTEXTCOLOR return them (-1 while the
    /// system's), each SET the old one, -1 back to the system's; so does
    /// TVM_SETINSERTMARKCOLOR (black until set).
    #[test]
    fn the_colour_messages_keep_and_return_the_colours() {
        let ctx = ApiContext::default();
        let mut program = Program::new(&ctx, 4);
        for (set, get) in [(0x111D, 0x111F), (0x111E, 0x1120)] {
            assert_eq!(program.send(get, 0, 0), CLR_NONE, "{set:x}: the system's at first");
            assert_eq!(program.send(set, 0, 0x0040_2010), CLR_NONE, "{set:x}");
            assert_eq!(program.send(get, 0, 0), 0x0040_2010, "{set:x}");
            assert_eq!(program.send(set, 0, 0x00FF_FFFF), 0x0040_2010, "{set:x}: the old one");
            assert_eq!(program.send(set, 0, CLR_NONE), 0x00FF_FFFF, "{set:x}");
            assert_eq!(program.send(get, 0, 0), CLR_NONE, "{set:x}: the system's again");
        }
        assert_eq!(program.send(0x1126, 0, 0), 0, "TVM_GETINSERTMARKCOLOR: black");
        assert_eq!(program.send(0x1125, 0, 0x0000_00FF), 0);
        assert_eq!(program.send(0x1126, 0, 0), 0x0000_00FF);
        assert_eq!(program.send(0x1125, 0, CLR_NONE), 0x0000_00FF);
        assert_eq!(program.send(0x1126, 0, 0), 0);
    }

    /// #746, as Wine's treeview.c draws a coloured tree: TVM_SETBKCOLOR's
    /// colour behind the rows and inside the buttons, TVM_SETTEXTCOLOR's
    /// for the labels and the +/- signs, the dotted lines and the boxes'
    /// edges in the line colour still; a selected item, focused, in the
    /// system's COLOR_HIGHLIGHT and COLOR_HIGHLIGHTTEXT whatever the
    /// tree's, else (TVS_SHOWSELALWAYS) on COLOR_BTNFACE in the tree's
    /// text colour (#754); -1 brings the system's back.
    #[test]
    fn a_tree_paints_in_the_colours_it_was_given() {
        let ctx = ApiContext::default();
        let mut program = Program::new(&ctx, 4);
        program.parented(false);
        {
            let gui = &mut ctx.shared.borrow_mut().gui;
            let tree = gui.window_mut(program.hwnd).unwrap();
            (tree.style, tree.visible) = (0x4000_0000 | TVS_HASLINES | TVS_HASBUTTONS | TVS_LINESATROOT | TVS_SHOWSELALWAYS, true);
            gui.window_mut(PARENT).unwrap().visible = true;
        }
        let (_, a1, _, _) = lines_tree(&mut program);
        let (back, text) = (0x102040, 0xFFFF00);
        program.send(0x111D, 0, crate::win32::gfx::rgb_to_colorref(back));
        program.send(0x111E, 0, crate::win32::gfx::rgb_to_colorref(text));
        let painted = |program: &mut Program| {
            program.send(user::WM_PAINT, 0, 0);
            ctx.shared.borrow().gdi.surfaces[&PARENT].clone()
        };
        let in_rect = |s: &crate::win32::gfx::Surface, (x0, y0, x1, y1): (i32, i32, i32, i32), color: u32| {
            (x0..x1).flat_map(|x| (y0..y1).map(move |y| (x, y))).filter(|&(x, y)| at(s, x, y) == color).count()
        };
        let s = painted(&mut program);
        assert_eq!((at(&s, 150, 200), at(&s, 199, 299)), (back, back), "behind the rows");
        assert!(in_rect(&s, (19, 0, 40, 16), text) > 5, "A's label in the text colour");
        assert_eq!(in_rect(&s, (19, 0, 40, 16), 0x000000), 0, "no black text");
        // A's box at (5, 6), a minus; A2's at (24, 38), a plus.
        assert_eq!((at(&s, 5, 6), at(&s, 6, 7), at(&s, 6, 10), at(&s, 7, 10), at(&s, 9, 8)), (sys_color(17), back, back, text, back), "A's button");
        assert_eq!((at(&s, 24, 38), at(&s, 28, 40), at(&s, 26, 42), at(&s, 25, 39)), (sys_color(17), text, text, back), "A2's button");
        assert_eq!((at(&s, 9, 16), at(&s, 9, 17)), (sys_color(17), back), "the dotted lines in the line colour");
        // A1 selected: unfocused, then focused.
        program.send(0x110B, 9, a1);
        let s = painted(&mut program);
        assert!(in_rect(&s, (38, 16, 50, 32), sys_color(15)) > 20, "unfocused: COLOR_BTNFACE");
        assert!(in_rect(&s, (38, 16, 50, 32), text) > 5, "in the tree's text colour");
        ctx.shared.borrow_mut().gui.focus_hwnd = program.hwnd;
        let s = painted(&mut program);
        assert!(in_rect(&s, (38, 16, 50, 32), sys_color(13)) > 20, "focused: COLOR_HIGHLIGHT");
        assert!(in_rect(&s, (38, 16, 50, 32), sys_color(14)) > 5, "COLOR_HIGHLIGHTTEXT");
        assert_eq!(in_rect(&s, (38, 16, 50, 32), text), 0, "not the tree's text colour");
        // Back to the system's.
        program.send(0x111D, 0, CLR_NONE);
        program.send(0x111E, 0, CLR_NONE);
        let s = painted(&mut program);
        assert_eq!((at(&s, 150, 200), at(&s, 6, 7), at(&s, 7, 10)), (sys_color(5), sys_color(5), sys_color(8)), "the system's again");
        assert!(in_rect(&s, (19, 0, 40, 16), sys_color(8)) > 5, "A's label in COLOR_WINDOWTEXT");
    }

    /// #734: in a themed program (comctl32 6) the buttons are the theme's
    /// TVP_GLYPH, closed or opened, over the same dotted lines.
    #[test]
    fn a_themed_tree_wears_the_themes_glyphs() {
        use crate::win32::uxtheme::look;
        let ctx = ApiContext::default();
        let mut program = Program::new(&ctx, 4);
        lines_tree(&mut program);
        let s = drawn(&program, TVS_HASLINES | TVS_HASBUTTONS | TVS_LINESATROOT, true);
        for (state, (x, y)) in [(2, (5, 6)), (1, (24, 38))] {
            let mut glyph = crate::win32::gfx::Surface::new(9, 9, 32);
            let mut p = user::Painter { surface: &mut glyph, clip: crate::win32::gfx::Region::from_rect(Rect::new(0, 0, 9, 9)), ox: 0, oy: 0, mirror: None };
            p.fill(Rect::new(0, 0, 9, 9), 0xFFFFFF);
            crate::win32::uxtheme::draw::draw(&mut p, &look::look(look::Class::TreeView, 2, state).unwrap(), Rect::new(0, 0, 9, 9));
            for (i, j) in (0..9).flat_map(|i| (0..9).map(move |j| (i, j))) {
                assert_eq!(at(&s, x + i, y + j), at(&glyph, i, j), "state {state} at {i}, {j}");
            }
        }
        assert_eq!(at(&s, 9, 16), sys_color(17), "the lines");
    }

    /// #1007: NM_CUSTOMDRAW as `tips1003.c` saw comctl32 5 send it on
    /// Windows (Server 2025, run 50510467198), its tree view's eleven
    /// cases replayed: 150 x 60, rows 18 high, "Item" alone or with
    /// "Second" and its child "Child" (lParams 100, 101, 102), the
    /// answers, selection, focus and styles the probe gave. The whole
    /// tree painted, then the second row alone (its update rectangle):
    /// CDDS_PREPAINT with the part to paint; with CDRF_NOTIFYITEMDRAW a
    /// CDDS_ITEMPREPAINT for each row that touches that part
    /// (its rectangle the row's, CDIS_SELECTED | CDIS_FOCUS for a
    /// selection shown in a focused tree, CDIS_SELECTED unfocused with
    /// TVS_SHOWSELALWAYS, the label's colours, its depth);
    /// CDRF_SKIPDEFAULT leaves the row (or at CDDS_PREPAINT everything)
    /// out, CDRF_NOTIFYPOSTPAINT asks after; the colours the parent gives
    /// are the label's. (The stages' other fields hold what Windows
    /// left there, and are not compared.)
    #[test]
    fn a_tree_sends_nm_customdraw_as_windows() {
        use crate::win32::header::CDDS_ITEM;
        const TVS_FULLROWSELECT: u32 = 0x1000;
        let oracle = include_str!("testdata/tips1003-windows.txt");
        let section: Vec<&str> = oracle.lines().skip_while(|l| !l.starts_with("tree custom draw")).skip(1).take_while(|l| !l.starts_with("hover")).collect();
        // A line as `custom_draw` writes it, Windows' colours as OTW's
        // system colours have them.
        let colour = |c: u32| match c {
            0xd4_7800 => gfx::rgb_to_colorref(sys_color(13)),
            0xf0_f0f0 => gfx::rgb_to_colorref(sys_color(15)),
            c => c,
        };
        let normal = |line: &str| -> String {
            let line = line.trim_start().strip_prefix("NM_CUSTOMDRAW ").unwrap();
            let (head, answer) = line.split_once(" -> ").unwrap();
            let words: Vec<&str> = head.split(' ').collect();
            let stage = u32::from_str_radix(words[1].trim_start_matches("0x"), 16).unwrap();
            let mut out = format!("stage {stage:#x} rc {} {} {} {}", words[3], words[4], words[5], words[6]);
            if stage & CDDS_ITEM != 0 {
                let hex = |w: &str| u32::from_str_radix(w.trim_start_matches("0x"), 16).unwrap();
                out += &format!(" item {} state {:#x} lParam {} text {:#x} back {:#x}", words[8], hex(words[13]), words[15], colour(hex(words[17])), colour(hex(words[19])));
                if stage == CDDS_ITEMPREPAINT {
                    out += &format!(" level {}", words[21]);
                }
            }
            format!("{out} -> {answer}")
        };
        let mut checked = 0;
        let mut pos = 0;
        while pos < section.len() {
            let Some(case) = section[pos].strip_prefix("    ").and_then(|l| l.strip_suffix(':')).filter(|l| !l.starts_with(' ')) else {
                pos += 1;
                continue;
            };
            pos += 1;
            let mut whole = Vec::new();
            let mut part = Vec::new();
            let mut in_part = false;
            while pos < section.len() && section[pos].starts_with("     ") {
                let l = section[pos];
                if l.contains("text changed") {
                    in_part = true;
                } else if l.trim_start().starts_with("NM_CUSTOMDRAW") {
                    if in_part { &mut part } else { &mut whole }.push(normal(l));
                }
                pos += 1;
            }
            let three = case.starts_with("three");
            let base = if case.contains("TVS_FULLROWSELECT") { TVS_HASBUTTONS | TVS_FULLROWSELECT } else { TVS_HASBUTTONS | TVS_HASLINES | TVS_LINESATROOT };
            let style = base | if case.contains("TVS_SHOWSELALWAYS") { TVS_SHOWSELALWAYS } else { 0 };
            let answers = match case {
                c if c.contains("CDRF_SKIPDEFAULT") && c.starts_with("one") => (CDRF_SKIPDEFAULT | CDRF_NOTIFYITEMDRAW | CDRF_NOTIFYPOSTPAINT, 0),
                c if c.contains("CDRF_NOTIFYPOSTPAINT") || c.contains("all notified") || c.contains("skipped") || c.contains("TVS_FULLROWSELECT") => (CDRF_NOTIFYITEMDRAW | CDRF_NOTIFYPOSTPAINT, CDRF_NOTIFYPOSTPAINT),
                c if c.contains("CDRF_NEWFONT") => (CDRF_NOTIFYITEMDRAW, 0x2),
                c if c.contains("CDRF_DODEFAULT") => (0, 0),
                _ => (CDRF_NOTIFYITEMDRAW, 0),
            };
            let ctx = ApiContext::default();
            let mut program = Program::new(&ctx, 4);
            program.parented(false);
            {
                let gui = &mut ctx.shared.borrow_mut().gui;
                let tree = gui.window_mut(program.hwnd).unwrap();
                (tree.style, tree.visible, tree.width, tree.height) = (0x4000_0000 | style, true, 150, 60);
                gui.window_mut(PARENT).unwrap().visible = true;
            }
            program.send(0x111B, 18, 0);
            let first = program.insert(TVI_ROOT, TVI_LAST, "Item", 100);
            program.order = vec![first];
            if three {
                let second = program.insert(TVI_ROOT, TVI_LAST, "Second", 101);
                let child = program.insert(second, TVI_LAST, "Child", 102);
                program.send(0x1102, 2, second);
                program.order.extend([second, child]);
            }
            if case.contains("the second selected") || case.contains("colours set (") {
                let second = program.order[1];
                program.send(0x110B, 9, second);
            }
            if case.contains(", focused") || case.contains("colours set (") {
                ctx.shared.borrow_mut().gui.focus_hwnd = program.hwnd;
            }
            program.draw_answers = answers;
            program.draw_skip = if case.contains("first skipped") { program.order[0] } else { 0 };
            program.draw_colours = case.contains("colours set").then_some((0xFF, 0xFF00));
            let hwnd = program.hwnd;
            for (update, expected) in [(None, &whole), (Some(Rect::new(0, 18, 150, 36)), &part)] {
                if update.is_some() && !three {
                    continue;
                }
                program.send(user::WM_PAINT, 0, 0);
                program.drawn.clear();
                user::invalidate(&mut ctx.shared.borrow_mut().gui, hwnd, update, true, false);
                program.send(user::WM_PAINT, 0, 0);
                assert_eq!(&program.drawn, expected, "{case}: {update:?}");
                checked += 1;
            }
            if case.contains("colours set") {
                // The labels on the parent's green.
                let s = program.ctx.shared.borrow().gdi.surfaces[&PARENT].clone();
                for handle in program.order.clone() {
                    let rect = 0x1_1000;
                    program.write_u32(rect, handle);
                    program.send(0x1104, 1, rect);
                    let r = crate::win32::gdi::read_rect(&mut program, rect).unwrap();
                    assert_eq!(at(&s, r.left + 1, r.top + 1), 0x00FF00, "{case}: label {handle:x}");
                }
            }
        }
        assert_eq!(checked, 4 + 2 * 7);
    }

    /// #1020: what TVM_SETITEM invalidates and notifies, as `draw1013.c`
    /// ("tree") saw comctl32 5 and 6 do on Windows Server 2025 (run
    /// 50516098386; Server 2022 the same), its seven cases replayed: a
    /// 150 x 60 tree (rows of 18, a vertical bar, the client 133 wide) of
    /// "Item" (with "Hidden" collapsed under it), "Second" (with "Child"
    /// expanded under it) and "Third", and fifteen TVM_SETITEMWs of
    /// texts, states, an image, an lParam, cChildren. For each: what
    /// NM_CUSTOMDRAW the parent gets during it (version 6 measures the
    /// label first), the update region it leaves (the item's row alone,
    /// or nothing) and NM_CUSTOMDRAW of the paint that follows (the rows
    /// that touch the part to paint). (A stage of the whole tree is
    /// compared by its stage and rectangle when Windows left its other
    /// fields as they were; Windows' colours as OTW's system colours
    /// have them.)
    #[test]
    fn a_changed_item_repaints_its_row_and_version_6_measures_it_as_windows() {
        const TVS_FULLROWSELECT: u32 = 0x1000;
        const TVIS_CUT: u32 = 0x4;
        let colour = |c: &str| -> String {
            match u32::from_str_radix(c.trim_start_matches("0x"), 16).unwrap() {
                0xd4_7800 => format!("{:#x}", gfx::rgb_to_colorref(sys_color(13))),
                c => format!("{c:#x}"),
            }
        };
        // A line of the oracle or of the program, as compared.
        let normal = |line: &str| -> String {
            let line = line.trim_start();
            let (head, answer) = line.split_once(" -> ").unwrap();
            let head = head.split(" hdc ").next().unwrap();
            let w: Vec<&str> = head.split(' ').collect();
            // NM_CUSTOMDRAW STAGE rc l t r b item N state S lParam P text T back B level L
            let (stage, item) = (w[1], w[8]);
            let answer = u32::from_str_radix(answer.trim_start_matches("0x"), 16).unwrap();
            let mut out = format!("{stage} rc {} {} {} {} item {item}", w[3], w[4], w[5], w[6]);
            if stage.starts_with("ITEM") || item != "-1" {
                out += &format!(" state {} lParam {} text {} back {}", colour(w[10]), w[12], colour(w[14]), colour(w[16]));
            }
            if stage == "ITEMPREPAINT" || (stage == "ITEMPOSTPAINT" && w[3..7] == ["0", "0", "0", "0"]) {
                out += &format!(" level {}", w[18]);
            }
            format!("{out} -> {answer:#x}")
        };
        // The fifteen changes: item, mask, text, state and its mask,
        // image, lParam, cChildren.
        let steps: [(&str, usize, u32, Option<&str>, (u32, u32), i32, u32, u32); 15] = [
            ("the second item's text, longer", 2, TVIF_TEXT, Some("Second, longer"), (0, 0), 0, 0, 0),
            ("the second item's text, the same", 2, TVIF_TEXT, Some("Second, longer"), (0, 0), 0, 0, 0),
            ("the second item's text, shorter", 2, TVIF_TEXT, Some("Two"), (0, 0), 0, 0, 0),
            ("the first item's text", 0, TVIF_TEXT, Some("First"), (0, 0), 0, 0, 0),
            ("the child's text (level 1)", 3, TVIF_TEXT, Some("Child!"), (0, 0), 0, 0, 0),
            ("the hidden item's text", 1, TVIF_TEXT, Some("Hidden!"), (0, 0), 0, 0, 0),
            ("the item below the window's text", 4, TVIF_TEXT, Some("Third!"), (0, 0), 0, 0, 0),
            ("the second item TVIS_BOLD", 2, TVIF_STATE, None, (TVIS_BOLD, TVIS_BOLD), 0, 0, 0),
            ("the second item TVIS_BOLD again", 2, TVIF_STATE, None, (TVIS_BOLD, TVIS_BOLD), 0, 0, 0),
            ("the second item TVIS_CUT", 2, TVIF_STATE, None, (TVIS_CUT, TVIS_CUT), 0, 0, 0),
            ("the second item's image", 2, TVIF_IMAGE | TVIF_SELECTEDIMAGE, None, (0, 0), 3, 0, 0),
            ("the second item's lParam", 2, TVIF_PARAM, None, (0, 0), 0, 555, 0),
            ("the third item's cChildren 1", 4, TVIF_CHILDREN, None, (0, 0), 0, 0, 1),
            ("the second item's text and state", 2, TVIF_TEXT | TVIF_STATE, Some("Both"), (0, TVIS_BOLD), 0, 0, 0),
            ("the second item's text by callback", 2, TVIF_TEXT, None, (0, 0), 0, 0, 0),
        ];
        let mut checked = 0;
        for (oracle, v6) in [(include_str!("testdata/draw1013-windows.txt"), false), (include_str!("testdata/draw1013v6-windows.txt"), true)] {
            let section: Vec<&str> = oracle.lines().skip_while(|l| !l.starts_with("tree (#1020)")).skip(1).take_while(|l| !l.starts_with("done")).collect();
            let cases: Vec<usize> = (0..section.len()).filter(|&i| section[i].starts_with("    ") && !section[i].starts_with("     ")).collect();
            assert_eq!(cases.len(), 7, "v6 {v6}");
            for (n, &start) in cases.iter().enumerate() {
                let case = section[start].trim().trim_end_matches(':');
                let lines = &section[start + 1..cases.get(n + 1).copied().unwrap_or(section.len())];
                let ctx = ApiContext::default();
                ctx.shared.borrow_mut().uxtheme.themed = v6;
                let mut program = Program::new(&ctx, 4);
                program.parented(false);
                let style = if case.starts_with("TVS_FULLROWSELECT") { TVS_HASBUTTONS | TVS_FULLROWSELECT } else { TVS_HASBUTTONS | TVS_HASLINES | TVS_LINESATROOT };
                {
                    let gui = &mut ctx.shared.borrow_mut().gui;
                    let tree = gui.window_mut(program.hwnd).unwrap();
                    (tree.style, tree.visible, tree.width, tree.height) = (0x4000_0000 | style, true, 150, 60);
                    gui.window_mut(PARENT).unwrap().visible = true;
                }
                program.send(0x111B, 18, 0);
                let item = program.insert(TVI_ROOT, TVI_LAST, "Item", 100);
                let hidden = program.insert(item, TVI_LAST, "Hidden", 101);
                let second = program.insert(TVI_ROOT, TVI_LAST, "Second", 102);
                let child = program.insert(second, TVI_LAST, "Child", 103);
                let third = program.insert(TVI_ROOT, TVI_LAST, "Third", 104);
                program.send(0x1102, 2, second);
                program.order = vec![item, hidden, second, child, third];
                if case.starts_with("TVS_FULLROWSELECT") {
                    program.send(0x110B, 9, second);
                    ctx.shared.borrow_mut().gui.focus_hwnd = program.hwnd;
                }
                program.draw_answers = match case {
                    "answered 0" => (0, 0),
                    "CDRF_NOTIFYITEMDRAW | CDRF_NOTIFYPOSTPAINT, items 0" => (CDRF_NOTIFYITEMDRAW | CDRF_NOTIFYPOSTPAINT, 0),
                    c if c.contains("items CDRF_NEWFONT") => (CDRF_NOTIFYITEMDRAW, CDRF_NEWFONT),
                    c if c.contains("items CDRF_SKIPDEFAULT") => (CDRF_NOTIFYITEMDRAW, CDRF_SKIPDEFAULT),
                    "CDRF_SKIPDEFAULT" => (CDRF_SKIPDEFAULT | CDRF_NOTIFYITEMDRAW | CDRF_NOTIFYPOSTPAINT, CDRF_NOTIFYPOSTPAINT),
                    _ => (CDRF_NOTIFYITEMDRAW | CDRF_NOTIFYPOSTPAINT, CDRF_NOTIFYPOSTPAINT),
                };
                if case.contains("CDRF_NEWFONT") {
                    let lf = crate::win32::gdi::LogFont { height: -30, width: 0, escapement: 0, weight: 400, italic: false, underline: false, strike: false, charset: 0, pitch: 0, quality: 0, face: b"Arial".to_vec() };
                    program.draw_font = Some(ctx.shared.borrow_mut().gdi.insert(crate::win32::gdi::GdiObject::Font(lf)));
                }
                let hwnd = program.hwnd;
                assert_eq!(ctx.shared.borrow().gui.window(hwnd).map(|w| user::client_size(w)), Some((133, 60)), "{case}: the vertical bar");
                let steps_at: Vec<usize> = (0..lines.len()).filter(|&i| lines[i].starts_with("     ") && !lines[i].starts_with("      ")).collect();
                assert_eq!(steps_at.len(), steps.len(), "v6 {v6} {case}");
                for (k, &at) in steps_at.iter().enumerate() {
                    let (name, index, mask, text, (state, state_mask), image, lparam, children) = steps[k];
                    assert_eq!(lines[at].trim().trim_end_matches(':'), name);
                    let body = &lines[at + 1..steps_at.get(k + 1).copied().unwrap_or(lines.len())];
                    let set_at = body.iter().position(|l| l.trim() == "TVM_SETITEMW -> 1").unwrap();
                    let paint_at = body.iter().position(|l| l.trim() == "the paint:").unwrap();
                    let during: Vec<String> = body[..set_at].iter().map(|l| normal(l)).collect();
                    let invalid = body[set_at + 1].trim().strip_prefix("invalid:").unwrap().trim();
                    let painted: Vec<String> = body[paint_at + 1..].iter().filter(|l| l.trim_start().starts_with("NM_CUSTOMDRAW")).map(|l| normal(l)).collect();
                    // Painted, then changed.
                    program.send(user::WM_PAINT, 0, 0);
                    program.drawn1020.clear();
                    let (block, label) = (0x1_4000, 0x1_5000);
                    program.write_bytes(block, &[0; 64]);
                    if let Some(text) = text {
                        program.write_bytes(label, &crate::win32::nt6::testing::wide(text));
                    }
                    let view = View::new(&program, &TVITEM, block);
                    let pointer = match text {
                        Some(_) => label,
                        None if mask & TVIF_TEXT != 0 => LPSTR_TEXTCALLBACK,
                        None => 0,
                    };
                    let handle = program.order[index];
                    for (field, value) in [(0, mask), (1, handle), (2, state), (3, state_mask), (4, pointer), (6, image as u32), (7, image as u32), (8, children), (9, lparam)] {
                        view.set(&mut program, field, value);
                    }
                    assert_eq!(program.send(0x113F, 0, block), 1);
                    let ours: Vec<String> = program.drawn1020.drain(..).map(|l| normal(&l)).collect();
                    assert_eq!(ours, during, "v6 {v6}, {case}, {name}: during TVM_SETITEMW");
                    let update = ctx.shared.borrow().gui.window(hwnd).unwrap().update.clone();
                    let region = if update.rects.is_empty() { "nothing".to_string() } else { update.rects.iter().map(|r| format!("{},{}..{},{}", r.left, r.top, r.right, r.bottom)).collect::<Vec<_>>().join(" ") };
                    assert_eq!(region, invalid, "v6 {v6}, {case}, {name}: invalid");
                    if !update.rects.is_empty() {
                        program.send(user::WM_PAINT, 0, 0);
                    }
                    let ours: Vec<String> = program.drawn1020.drain(..).map(|l| normal(&l)).collect();
                    assert_eq!(ours, painted, "v6 {v6}, {case}, {name}: the paint");
                    checked += 1;
                }
                // Version 6's label measured in the font the parent put
                // in the DC.
                if case.contains("CDRF_NEWFONT") {
                    let rect = 0x1_6000;
                    program.write_u32(rect, item);
                    program.send(0x1104, 1, rect);
                    let r = crate::win32::gdi::read_rect(&mut program, rect).unwrap();
                    let first: Vec<u16> = "First".encode_utf16().collect();
                    let width = if v6 { ListFont::of_handle(&ctx, program.draw_font.unwrap()).width(&first) } else { ListFont::of(&ctx, hwnd).width(&first) };
                    assert_eq!(r.right - r.left, width + 4, "v6 {v6}: the label of \"First\"");
                }
            }
        }
        assert_eq!(checked, 2 * 7 * 15);
    }

    /// #1037 (Windows Server 2022 and 2025, `scripts/windows-oracle/
    /// tree1037.c`, run 50547136013, kept as testdata/tree1037-windows.txt
    /// and tree1037v6-windows.txt): when a tree takes its horizontal bar
    /// away. A 150 x 60 tree (TVS_HASBUTTONS | TVS_HASLINES |
    /// TVS_LINESATROOT) of "Item" ("Hidden" under it, collapsed),
    /// "Second" ("Child" under it, expanded) and "Third": the second
    /// label made wider than the tree, then "Two", then one of 25 more
    /// steps, each in a tree of its own; a wide child collapsed away; a
    /// wide item added and deleted. Compared at each step: the bars, the
    /// client area, and whether SB_HORZ's range is still the wide label's
    /// (the labels are not as wide in OTW's font as in Windows').
    #[test]
    fn a_trees_horizontal_bar_stays_for_the_widest_row_it_measured_as_on_windows() {
        let numbers = |text: &str| -> Vec<i32> { text.split(|c: char| !c.is_ascii_digit()).filter(|n| !n.is_empty()).map(|n| n.parse().unwrap()).collect() };
        // A state line: (horizontal bar, vertical bar, client, SB_HORZ max
        // and pos when the horizontal bar is shown).
        let windows = |line: &str| -> (bool, bool, (i32, i32), Option<(i32, i32)>) {
            let (_, rest) = line.split_once(": ").unwrap();
            let h = rest.starts_with("WS_HSCROLL");
            let v = rest.contains("WS_VSCROLL");
            let n = numbers(rest.split_once("client ").unwrap().1);
            (h, v, (n[0], n[1]), h.then(|| (n[3], n[5])))
        };
        fn fresh(ctx: &ApiContext, v6: bool) -> Program<'_> {
            ctx.shared.borrow_mut().uxtheme.themed = v6;
            let mut program = Program::new(ctx, 4);
            program.parented(false);
            {
                let gui = &mut ctx.shared.borrow_mut().gui;
                let tree = gui.window_mut(program.hwnd).unwrap();
                (tree.style, tree.visible, tree.width, tree.height) = (0x4000_0000 | TVS_HASBUTTONS | TVS_HASLINES | TVS_LINESATROOT, true, 150, 60);
                gui.window_mut(PARENT).unwrap().visible = true;
            }
            program.send(user::WM_SIZE, 0, 0);
            let item = program.insert(TVI_ROOT, TVI_LAST, "Item", 0);
            let hidden = program.insert(item, TVI_LAST, "Hidden", 0);
            let second = program.insert(TVI_ROOT, TVI_LAST, "Second", 0);
            let child = program.insert(second, TVI_LAST, "Child", 0);
            let third = program.insert(TVI_ROOT, TVI_LAST, "Third", 0);
            program.send(0x1102, 2, second);
            program.send(user::WM_PAINT, 0, 0);
            program.order = vec![item, hidden, second, child, third];
            program
        }
        const WIDE: &str = "Second, a label wider than the tree";
        let mut checked = 0;
        for (oracle, v6) in [(include_str!("testdata/tree1037-windows.txt"), false), (include_str!("testdata/tree1037v6-windows.txt"), true)] {
            let set_text = |program: &mut Program, index: usize, text: &str| {
                let (block, label) = (0x1_4000, 0x1_5000);
                program.write_bytes(block, &[0; 64]);
                program.write_bytes(label, &[text.as_bytes(), b"\0"].concat());
                let handle = program.order[index];
                let view = View::new(&*program, &TVITEM, block);
                view.set(program, 0, TVIF_TEXT);
                view.set(program, 1, handle);
                view.set(program, 4, label);
                assert_eq!(program.send(0x110D, 0, block), 1);
            };
            let ours = |program: &mut Program| -> (bool, bool, (i32, i32), Option<(i32, i32)>) {
                program.send(user::WM_PAINT, 0, 0);
                let shared = program.ctx.shared.borrow();
                let w = shared.gui.window(program.hwnd).unwrap();
                let h = w.style & user::WS_HSCROLL != 0;
                (h, w.style & user::WS_VSCROLL != 0, user::client_size(w), h.then(|| (w.scroll[0].1, w.scroll[0].2)))
            };
            let restyle = |program: &mut Program, new: u32| {
                let hwnd = program.hwnd;
                let old = program.ctx.shared.borrow().gui.window(hwnd).unwrap().style;
                program.ctx.shared.borrow_mut().gui.window_mut(hwnd).unwrap().style = new;
                let _ = program.write_u32(0x5_0000, old);
                let _ = program.write_u32(0x5_0004, new);
                program.send(user::WM_STYLECHANGED, (-16i32) as u32, 0x5_0000);
            };
            let resize = |program: &mut Program, width: i32| {
                let hwnd = program.hwnd;
                program.ctx.shared.borrow_mut().gui.window_mut(hwnd).unwrap().width = width;
                program.send(user::WM_SIZE, 0, 0);
            };
            // Each case: its name and the lines after it.
            let section: Vec<&str> = oracle.lines().skip_while(|l| *l != "1037 the tree's own font").skip(1).take_while(|l| !l.starts_with("1037 the parent")).collect();
            let starts: Vec<usize> = (0..section.len()).filter(|&i| !section[i].starts_with("    ")).collect();
            assert_eq!(starts.len(), 25, "v6 {v6}");
            for (n, &start) in starts.iter().enumerate() {
                let case = section[start].trim();
                let lines = &section[start + 1..starts.get(n + 1).copied().unwrap_or(section.len())];
                let ctx = ApiContext::default();
                let mut program = fresh(&ctx, v6);
                let mut compare = |program: &mut Program, line: &str, wide_max: Option<i32>, our_wide: Option<i32>| {
                    let (want, got) = (windows(line), ours(program));
                    // The range: the wide label's (as it was) or not.
                    let kept = |range: Option<(i32, i32)>, wide: Option<i32>| range.map(|(max, pos)| (Some(max) == wide, pos));
                    assert_eq!((got.0, got.1, got.2, kept(got.3, our_wide)), (want.0, want.1, want.2, kept(want.3, wide_max)), "v6 {v6}, {case}: {line}");
                    checked += 1;
                    got.3.map(|r| r.0)
                };
                compare(&mut program, lines[0], None, None);
                set_text(&mut program, 2, WIDE);
                let wide_max = windows(lines[1]).3.map(|r| r.0);
                // (Version 5 shows no bar for it yet: its range is the
                // one WM_SIZE shows later.)
                let our_wide = {
                    let got = ours(&mut program);
                    assert_eq!((got.0, got.2), (windows(lines[1]).0, windows(lines[1]).2), "v6 {v6}, {case}: wide");
                    with_tree(&ctx, program.hwnd, |tree| tree.widest - 1)
                };
                let wide_max = wide_max.or_else(|| lines.iter().find_map(|l| windows(l).3.map(|r| r.0)));
                set_text(&mut program, 2, "Two");
                compare(&mut program, lines[2], wide_max, Some(our_wide));
                let mut next = 3;
                let hwnd = program.hwnd;
                match n {
                    0 => {}
                    1 => set_text(&mut program, 0, "First"),
                    // (The same size: no WM_SIZE, nothing for the tree.)
                    2 => {}
                    3 => {
                        resize(&mut program, 300);
                        compare(&mut program, lines[3], wide_max, Some(our_wide));
                        next = 4;
                        resize(&mut program, 150);
                    }
                    4 => {
                        program.send(0x111B, 20, 0);
                    }
                    5 | 6 => {
                        let font = program.ctx.shared.borrow().gui.window(hwnd).unwrap().font;
                        program.send(user::WM_SETFONT, font, 1);
                    }
                    7 => {
                        program.send(0x1107, 25, 0);
                    }
                    8 => {
                        program.send(0x1102, 1, program.order[2]);
                        compare(&mut program, lines[3], wide_max, Some(our_wide));
                        next = 4;
                        program.send(0x1102, 2, program.order[2]);
                    }
                    9 => {
                        program.send(0x1102, 2, program.order[0]);
                    }
                    10 => {
                        program.insert(TVI_ROOT, TVI_LAST, "Fourth", 0);
                    }
                    11 => {
                        program.send(0x1101, 0, program.order[4]);
                    }
                    12 => {
                        program.send(0x1101, 0, program.order[2]);
                    }
                    13 => {
                        program.send(0x1113, 0, TVI_ROOT);
                    }
                    14 => {
                        program.send(0x1114, 0, program.order[4]);
                    }
                    15 => {
                        let list = 0x00A1_1037;
                        ctx.shared.borrow_mut().ext.get_mut::<crate::win32::commctrl::ImageLists>().insert(list, crate::win32::commctrl::ImageList { width: 16, height: 16, ..Default::default() });
                        program.send(0x1109, 0, list);
                    }
                    16 => {
                        invalidate(&ctx, hwnd);
                    }
                    17 => {
                        program.send(0x110B, 9, program.order[4]);
                    }
                    18 => {
                        program.send(0x0115, 1, 0);
                    }
                    19 => {
                        program.send(0x0114, 1, 0);
                    }
                    20 => {
                        set_text(&mut program, 2, WIDE);
                        let got = ours(&mut program);
                        assert_eq!((got.0, got.2), (windows(lines[3]).0, windows(lines[3]).2), "v6 {v6}, {case}: wide again");
                        next = 4;
                        set_text(&mut program, 2, "Two");
                    }
                    21 => {
                        program.send(0x111B, u32::MAX, 0);
                    }
                    22 => {
                        let style = program.ctx.shared.borrow().gui.window(hwnd).unwrap().style;
                        restyle(&mut program, style | TVS_NOHSCROLL);
                        compare(&mut program, lines[3], wide_max, Some(our_wide));
                        next = 4;
                        restyle(&mut program, style);
                    }
                    23 => {
                        program.send(0x1101, 0, program.order[3]);
                    }
                    24 => {
                        let indent = program.send(0x1106, 0, 0);
                        program.send(0x1107, indent, 0);
                    }
                    _ => unreachable!(),
                }
                compare(&mut program, lines[next], wide_max, Some(our_wide));
            }
            // A wide child, its parent collapsed, expanded, the child short,
            // collapsed again; a wide item added and deleted.
            let rest: Vec<&str> = oracle.lines().skip_while(|l| *l != "1037 the child's label wide").collect();
            let ctx = ApiContext::default();
            let mut program = fresh(&ctx, v6);
            let second = program.order[2];
            set_text(&mut program, 3, WIDE);
            let got = ours(&mut program);
            assert_eq!((got.0, got.2), (windows(rest[1]).0, windows(rest[1]).2), "v6 {v6}: wide child");
            for (line, step) in [(rest[2], 1), (rest[3], 2), (rest[4], 0), (rest[5], 1)] {
                match step {
                    0 => set_text(&mut program, 3, "C"),
                    how => {
                        program.send(0x1102, how, second);
                    }
                }
                let (want, got) = (windows(line), ours(&mut program));
                assert_eq!((got.0, got.1, got.2), (want.0, want.1, want.2), "v6 {v6}: {line}");
                checked += 1;
            }
            let ctx = ApiContext::default();
            let mut program = fresh(&ctx, v6);
            let wide = program.insert(TVI_ROOT, TVI_LAST, WIDE, 0);
            for (line, delete) in [(rest[7], false), (rest[8], true)] {
                if delete {
                    program.send(0x1101, 0, wide);
                }
                let (want, got) = (windows(line), ours(&mut program));
                assert_eq!((got.0, got.1, got.2), (want.0, want.1, want.2), "v6 {v6}: {line}");
                checked += 1;
            }
        }
        assert!(checked >= 2 * (25 * 3 + 6), "{checked}");
    }

    /// The program's tree in its window (`PARENT`), visible, in `style`
    /// (WS_CHILD added), with `lines_tree`'s items.
    fn painted_tree(ctx: &ApiContext, style: u32) -> (Program<'_>, (u32, u32, u32, u32)) {
        let mut program = Program::new(ctx, 4);
        program.parented(false);
        {
            let gui = &mut ctx.shared.borrow_mut().gui;
            let tree = gui.window_mut(program.hwnd).unwrap();
            (tree.style, tree.visible) = (0x4000_0000 | style, true);
            gui.window_mut(PARENT).unwrap().visible = true;
        }
        let items = lines_tree(&mut program);
        (program, items)
    }

    /// The tree painted: its window's surface.
    fn paint_of(program: &mut Program) -> crate::win32::gfx::Surface {
        program.send(user::WM_PAINT, 0, 0);
        program.ctx.shared.borrow().gdi.surfaces[&PARENT].clone()
    }

    fn count_in(s: &crate::win32::gfx::Surface, (x0, y0, x1, y1): (i32, i32, i32, i32), color: u32) -> usize {
        (x0..x1).flat_map(|x| (y0..y1).map(move |y| (x, y))).filter(|&(x, y)| at(s, x, y) == color).count()
    }

    /// #754, as Wine's TREEVIEW_DrawItem: without TVS_SHOWSELALWAYS an
    /// unfocused tree draws its selected item like the others (WinForms'
    /// HideSelection, the default); focused, in COLOR_HIGHLIGHT. The drop
    /// target (TVM_SELECTITEM TVGN_DROPHILITE, given back by
    /// TVM_GETNEXTITEM TVGN_DROPHILITE) is highlighted focused or not;
    /// TVGN_DROPHILITE with 0 takes it away.
    #[test]
    fn an_unfocused_tree_hides_its_selection_without_tvs_showselalways() {
        let ctx = ApiContext::default();
        let (mut program, (_, a1, a2, _)) = painted_tree(&ctx, TVS_HASLINES | TVS_HASBUTTONS | TVS_LINESATROOT);
        program.send(0x110B, 9, a1);
        let s = paint_of(&mut program);
        let a1_row = (38, 16, 60, 32);
        let (face, highlight) = (sys_color(15), sys_color(13));
        assert_eq!((count_in(&s, a1_row, face), count_in(&s, a1_row, highlight)), (0, 0), "unfocused: not shown");
        assert!(count_in(&s, a1_row, sys_color(8)) > 5, "A1's label in COLOR_WINDOWTEXT");
        assert_eq!(at(&s, 43, 17), sys_color(5), "on the window's colour");
        ctx.shared.borrow_mut().gui.focus_hwnd = program.hwnd;
        let s = paint_of(&mut program);
        assert!(count_in(&s, a1_row, highlight) > 20, "focused: COLOR_HIGHLIGHT");
        // The drop target, unfocused.
        ctx.shared.borrow_mut().gui.focus_hwnd = 0;
        assert_eq!(program.send(0x110B, 8, a2), 1);
        assert_eq!(program.send(0x110A, 8, 0), a2, "TVGN_DROPHILITE");
        assert_eq!(program.send(0x1127, a2, TVIS_DROPHILITED), TVIS_DROPHILITED);
        let s = paint_of(&mut program);
        let a2_row = (38, 32, 60, 48);
        assert!(count_in(&s, a2_row, highlight) > 20, "the drop target: COLOR_HIGHLIGHT");
        assert!(count_in(&s, a2_row, sys_color(14)) > 5, "in COLOR_HIGHLIGHTTEXT");
        assert_eq!(count_in(&s, a1_row, highlight), 0, "the selection still hidden");
        program.send(0x110B, 8, 0);
        assert_eq!((program.send(0x110A, 8, 0), program.send(0x1127, a2, TVIS_DROPHILITED)), (0, 0));
        let s = paint_of(&mut program);
        assert_eq!(count_in(&s, a2_row, highlight), 0, "no drop target");
    }

    /// #755: TVM_SETINSERTMARK draws the insertion mark as Wine's
    /// TREEVIEW_DrawItem: in TVM_SETINSERTMARKCOLOR's colour (black until
    /// set), 2 pixels thick, across the item's label from 2 left of it at
    /// its row's top + 1 (fAfter FALSE: y 16 and 17 of A1's row 16..32)
    /// or its bottom - 1 (TRUE: 30 and 31), with a tick 7 high at each
    /// end. lParam 0 takes it away; an item that is not there is FALSE;
    /// a deleted item takes its mark along.
    #[test]
    fn the_insertion_mark_is_drawn_before_or_after_its_item() {
        let ctx = ApiContext::default();
        let (mut program, (_, a1, a2, _)) = painted_tree(&ctx, TVS_HASLINES | TVS_HASBUTTONS | TVS_LINESATROOT);
        let (red, window) = (0xFF0000, sys_color(5));
        // A1's label from x 38 (its text at 40): the mark from x 36.
        assert_eq!(program.send(0x111A, 0, a1), 1, "before A1");
        let s = paint_of(&mut program);
        assert_eq!((at(&s, 45, 16), at(&s, 45, 17), at(&s, 45, 15)), (0, 0, window), "a black line at A1's top");
        assert_eq!((at(&s, 36, 14), at(&s, 36, 20), at(&s, 35, 17), at(&s, 36, 21), at(&s, 36, 13)), (0, 0, 0, window, window), "the left tick");
        program.send(0x1125, 0, crate::win32::gfx::rgb_to_colorref(red));
        assert_eq!(program.send(0x111A, 1, a1), 1, "after A1");
        let s = paint_of(&mut program);
        assert_eq!((at(&s, 45, 30), at(&s, 45, 31), at(&s, 45, 32)), (red, red, window), "a red line at A1's bottom");
        assert_eq!(count_in(&s, (30, 14, 120, 22), red), 0, "none at its top");
        // The right tick: 2 right of A1's text.
        let right = (42..120).rev().find(|&x| at(&s, x, 28) == red).expect("the right tick");
        assert!((50..80).contains(&right), "the right tick at {right}");
        assert_eq!((at(&s, right, 34), at(&s, right, 35), at(&s, right + 1, 31)), (red, window, window));
        assert_eq!(program.send(0x111A, 0, 0x7777), 0, "no such item");
        assert_eq!(program.send(0x111A, 0, 0), 1, "away");
        assert_eq!(count_in(&paint_of(&mut program), (0, 0, 200, 100), red), 0, "no mark");
        program.send(0x111A, 1, a2);
        assert!(count_in(&paint_of(&mut program), (0, 0, 200, 100), red) > 20, "after A2");
        program.send(0x1101, 0, a2);
        assert_eq!(count_in(&paint_of(&mut program), (0, 0, 200, 100), red), 0, "gone with A2");
    }

    /// #881 (windows-oracle run 50393678413): a tree view 150 x 100 with
    /// WS_EX_CLIENTEDGE fits 5 rows of 18 on Windows: 5 items leave the
    /// style 50000007 and the client 146 x 96, 6 make it 50200007 and 129
    /// x 96 with SB_VERT 0..5 page 5 (the position the first row shown);
    /// TVS_NOSCROLL never has a bar, and WS_VSCROLL | WS_HSCROLL the tree
    /// was made with go while nothing needs them.
    #[test]
    fn a_trees_scroll_bar_is_its_windows_own_and_no_bar_is_kept_unneeded() {
        const ORACLE: &str = include_str!("../../../otw-win32-core/src/win32/testdata/frame883-windows.txt");
        for line in [
            "  5 items: style 50000007, client 146 x 96 at 2,2;",
            "  6 items: style 50200007, client 129 x 96 at 2,2; SB_HORZ 1: 0..100 page 0 pos 0, bar 0 x 0 thumb 0..0 state 8000; SB_VERT 1: 0..5 page 5 pos 0, bar 17 x 96 thumb 17..69 state 0\n",
            "  after SB_LINEDOWN: style 50200007, client 129 x 96 at 2,2; SB_HORZ 1: 0..100 page 0 pos 0, bar 0 x 0 thumb 0..0 state 8000; SB_VERT 1: 0..29 page 5 pos 1,",
            "  after SB_THUMBTRACK 10: style 50200007, client 129 x 96 at 2,2; SB_HORZ 1: 0..100 page 0 pos 0, bar 0 x 0 thumb 0..0 state 8000; SB_VERT 1: 0..29 page 5 pos 10,",
            "  after SB_BOTTOM: style 50200007, client 129 x 96 at 2,2; SB_HORZ 1: 0..100 page 0 pos 0, bar 0 x 0 thumb 0..0 state 8000; SB_VERT 1: 0..29 page 5 pos 25,",
            "  TVS_NOSCROLL, 30 items: style 50002000, client 146 x 96 at 2,2;",
            "  made with WS_VSCROLL | WS_HSCROLL, 2 items: style 50000000, client 146 x 96 at 2,2;",
        ] {
            assert!(ORACLE.contains(line), "{line}");
        }
        let tree_of = |ctx: &ApiContext, style: u32| {
            let window = ctx.shared.borrow_mut().gui.window_mut(0x300).map(|w| {
                (w.width, w.height, w.style, w.ex_style) = (150, 100, style, user::WS_EX_CLIENTEDGE);
            });
            assert!(window.is_some());
        };
        let state = |ctx: &ApiContext| {
            let shared = ctx.shared.borrow();
            let w = shared.gui.window(0x300).unwrap();
            (w.style & (user::WS_VSCROLL | user::WS_HSCROLL), w.scroll[1])
        };
        let ctx = ApiContext::default();
        let mut program = Program::new(&ctx, 4);
        tree_of(&ctx, 0);
        let fit = 96 / program.send(0x111C, 0, 0) as i32;
        for _ in 0..fit {
            program.insert(TVI_ROOT, TVI_LAST, "node", 0);
        }
        assert_eq!((state(&ctx).0, client_size(&ctx, 0x300)), (0, (146, 96)));
        program.insert(TVI_ROOT, TVI_LAST, "node", 0);
        assert_eq!((state(&ctx), client_size(&ctx, 0x300)), ((user::WS_VSCROLL, (0, fit, 0, fit as u32)), (129, 96)));
        for _ in fit + 1..30 {
            program.insert(TVI_ROOT, TVI_LAST, "node", 0);
        }
        program.send(0x0115, 1, 0);
        assert_eq!(state(&ctx).1, (0, 29, 1, fit as u32), "SB_LINEDOWN");
        program.send(0x0115, 5 | 10 << 16, 0);
        assert_eq!(state(&ctx).1, (0, 29, 10, fit as u32), "SB_THUMBTRACK 10");
        program.send(0x0115, 7, 0);
        assert_eq!(state(&ctx).1, (0, 29, 30 - fit, fit as u32), "SB_BOTTOM");
        // TVS_NOSCROLL.
        let ctx = ApiContext::default();
        let mut program = Program::new(&ctx, 4);
        tree_of(&ctx, 0x2000);
        for _ in 0..30 {
            program.insert(TVI_ROOT, TVI_LAST, "node", 0);
        }
        assert_eq!((state(&ctx).0, client_size(&ctx, 0x300)), (0, (146, 96)));
        // Made with both bars, two items.
        let ctx = ApiContext::default();
        let mut program = Program::new(&ctx, 4);
        tree_of(&ctx, user::WS_VSCROLL | user::WS_HSCROLL);
        for _ in 0..2 {
            program.insert(TVI_ROOT, TVI_LAST, "node", 0);
        }
        assert_eq!((state(&ctx).0, client_size(&ctx, 0x300)), (0, (146, 96)));
    }

    /// #899 (Windows Server 2022 and 2025, windows-oracle run
    /// 50468784227 of scripts/windows-oracle/wrap897.c): a tree view
    /// with a row wider than its client area has its window's horizontal
    /// scroll bar. 150 x 100 with WS_EX_CLIENTEDGE and 30 items, the
    /// 21st's label ending at 288: the style is 50300000 with that row
    /// far out of sight, the client 129 x 79 and SB_HORZ 0..287 page
    /// 129. A line is 5 pixels and a page the client's width less 5; the
    /// thumb goes where the message says (50, then 60); SB_RIGHT is 159,
    /// the last page; scrolling down keeps the place across;
    /// TVM_ENSUREVISIBLE of the wide row brings its label's start back
    /// into the client area; the tree keeps its own place, whatever a
    /// program's SetScrollInfo said (40, then SB_LINERIGHT: 5); wide
    /// enough for the row, the bar goes and the tree is back at its
    /// left. TVS_NOHSCROLL: no bar (WS_HSCROLL it was made with goes)
    /// and no scrolling sideways; TVS_NOSCROLL: neither bar.
    #[test]
    fn a_tree_with_a_row_wider_than_it_scrolls_under_its_windows_own_horizontal_bar() {
        const ORACLE: &str = include_str!("../../../otw-win32-core/src/win32/testdata/wrap897-windows.txt");
        for line in [
            "  as made: style 50300000, client 129 x 79 at 2,2; SB_HORZ 1: 0..287 page 129 pos 0; SB_VERT 1: 0..29 page 4 pos 0\n",
            "  as made: count 30, visible count 4, first visible is row 0, the root (1) at 0 0 129 18 (its text 0..31), row 20's text (1) at 0 360 288 378\n",
            "   WM_HSCROLL code 1, the message's position 0; the bar's pos 0, track pos 0; after it pos 5, track pos 5\n",
            "   WM_HSCROLL code 3, the message's position 0; the bar's pos 5, track pos 5; after it pos 129, track pos 129\n",
            "   WM_HSCROLL code 5, the message's position 50; the bar's pos 129, track pos 129; after it pos 50, track pos 50\n",
            "   WM_HSCROLL code 4, the message's position 60; the bar's pos 50, track pos 50; after it pos 60, track pos 60\n",
            "  after SB_THUMBPOSITION 60: count 30, visible count 4, first visible is row 18, the root (1) at 0 -324 129 -306 (its text -60..-29), row 20's text (1) at -60 36 228 54\n",
            "   WM_HSCROLL code 7, the message's position 0; the bar's pos 60, track pos 60; after it pos 159, track pos 159\n",
            "   WM_HSCROLL code 1, the message's position 0; the bar's pos 159, track pos 159; after it pos 159, track pos 159\n",
            "   WM_HSCROLL code 0, the message's position 0; the bar's pos 159, track pos 159; after it pos 154, track pos 154\n",
            "   WM_HSCROLL code 2, the message's position 0; the bar's pos 154, track pos 154; after it pos 30, track pos 30\n",
            "  scrolled up to row 0 (the wide item out of sight), the horizontal position kept?: style 50300000, client 129 x 79 at 2,2; SB_HORZ 1: 0..287 page 129 pos 30; SB_VERT 1: 0..29 page 4 pos 0\n",
            "  scrolled right, then TVM_ENSUREVISIBLE of the wide item: style 50300000, client 129 x 79 at 2,2; SB_HORZ 1: 0..287 page 129 pos 0; SB_VERT 1: 0..29 page 4 pos 17\n",
            "  after SetScrollInfo(SB_HORZ, pos 40) by the program: style 50300000, client 129 x 79 at 2,2; SB_HORZ 1: 0..287 page 129 pos 40;",
            "  then SB_LINERIGHT: style 50300000, client 129 x 79 at 2,2; SB_HORZ 1: 0..287 page 129 pos 5;",
            "  400 x 100: style 50200000, client 379 x 96 at 2,2; SB_HORZ 1: 0..0 page 1 pos 0; SB_VERT 1: 0..29 page 5 pos 0\n",
            "  150 x 100 again: style 50300000, client 129 x 79 at 2,2; SB_HORZ 1: 0..287 page 129 pos 0; SB_VERT 1: 0..29 page 4 pos 0\n",
            " TVS_NOHSCROLL, 3 wide items and 3 \"node\":\n  as made: style 50208000, client 129 x 96 at 2,2;",
            " TVS_NOHSCROLL, made with WS_HSCROLL, 3 wide items and 3 \"node\":\n  as made: style 50208000, client 129 x 96 at 2,2;",
            " TVS_NOSCROLL, 3 wide items and 3 \"node\":\n  as made: style 50002000, client 146 x 96 at 2,2;",
            "  as made: style 50300007, client 129 x 79 at 2,2; SB_HORZ 1: 0..306 page 129 pos 0; SB_VERT 1: 0..5 page 4 pos 0\n",
            "  as made: count 6, visible count 4, first visible is row 0, the root (1) at 0 0 129 18 (its text 19..307), row 3's text (1) at 19 54 50 72\n",
        ] {
            assert!(ORACLE.contains(line), "{line}");
        }
        const WIDE: &str = "a label a good deal wider than the tree view that it is in, to scroll to and fro";
        // A tree 150 wide and `height` high with WS_EX_CLIENTEDGE.
        let sized = |ctx: &ApiContext, program: &mut Program, style: Option<u32>, (width, height): (i32, i32)| {
            if let Some(w) = ctx.shared.borrow_mut().gui.window_mut(0x300) {
                (w.width, w.height, w.ex_style) = (width, height, user::WS_EX_CLIENTEDGE);
                if let Some(style) = style {
                    w.style = style;
                }
            }
            program.send(0x0005, 0, 0);
        };
        let bars = |ctx: &ApiContext| ctx.shared.borrow().gui.window(0x300).unwrap().style & (user::WS_VSCROLL | user::WS_HSCROLL);
        let bar = |ctx: &ApiContext, index: usize| ctx.shared.borrow().gui.window(0x300).unwrap().scroll[index];
        let label = |program: &mut Program, item: u32| {
            let rect = 0x1_6000;
            program.write_ptr(rect, u64::from(item));
            assert_eq!(program.send(0x1104, 1, rect), 1);
            crate::win32::gdi::read_rect(program, rect).unwrap()
        };
        let ctx = ApiContext::default();
        let mut program = Program::new(&ctx, 4);
        sized(&ctx, &mut program, Some(0), (150, 100));
        let row = program.send(0x111C, 0, 0) as i32;
        let mut items = Vec::new();
        for index in 0..30 {
            items.push(program.insert(TVI_ROOT, TVI_LAST, if index == 20 { WIDE } else { "node" }, 0));
            // (Nothing wider than the tree yet: no horizontal bar.)
            if index == 19 {
                assert_eq!((bars(&ctx), client_size(&ctx, 0x300)), (user::WS_VSCROLL, (129, 96)));
            }
        }
        let (root, wide) = (items[0], items[20]);
        // The wide row, 20 rows down and out of sight, brings the bar,
        // which takes a row's room.
        let fit = 79 / row;
        let start = label(&mut program, root).left;
        let end = label(&mut program, wide).right;
        assert!(end > 300 && fit < 20, "{end}, {fit}");
        assert_eq!((bars(&ctx), client_size(&ctx, 0x300)), (user::WS_VSCROLL | user::WS_HSCROLL, (129, 79)));
        assert_eq!((bar(&ctx, 0), bar(&ctx, 1)), ((0, end - 1, 0, 129), (0, 29, 0, fit as u32)));
        let across = |ctx: &ApiContext, program: &mut Program| {
            let (root, wide) = (label(program, root), label(program, wide));
            assert_eq!((start - root.left, end - wide.right), (bar(ctx, 0).2, bar(ctx, 0).2), "the rows are as far left as the bar says");
            bar(ctx, 0).2
        };
        program.send(0x0114, 1, 0);
        assert_eq!(across(&ctx, &mut program), 5, "SB_LINERIGHT");
        program.send(0x0114, 3, 0);
        assert_eq!(across(&ctx, &mut program), 129, "SB_PAGERIGHT: the client's width less a line");
        program.send(0x0114, 5 | 50 << 16, 0);
        assert_eq!(across(&ctx, &mut program), 50, "SB_THUMBTRACK 50");
        program.send(0x0114, 4 | 60 << 16, 0);
        assert_eq!(across(&ctx, &mut program), 60, "SB_THUMBPOSITION 60");
        program.send(0x0114, 7, 0);
        assert_eq!(across(&ctx, &mut program), end - 129, "SB_RIGHT: the last page");
        assert_eq!(label(&mut program, wide).right, 129, "the widest row ends at the client's edge");
        program.send(0x0114, 1, 0);
        assert_eq!(across(&ctx, &mut program), end - 129, "at the end");
        program.send(0x0114, 0, 0);
        assert_eq!(across(&ctx, &mut program), end - 129 - 5, "SB_LINELEFT");
        program.send(0x0114, 2, 0);
        assert_eq!(across(&ctx, &mut program), end - 129 - 5 - 124, "SB_PAGELEFT");
        // Down and up: the place across stays.
        let kept = across(&ctx, &mut program);
        program.send(0x0115, 7, 0);
        program.send(0x0115, 6, 0);
        assert_eq!((across(&ctx, &mut program), bar(&ctx, 1).2), (kept, 0));
        // The hit test goes by the rows where they are.
        program.send(0x0114, 6, 0);
        let hit = |program: &mut Program, x: i32, y: i32| {
            let info = 0x1_7000;
            program.write_u32(info, x as u32).unwrap();
            program.write_u32(info + 4, y as u32).unwrap();
            (program.send(0x1111, 0, info), program.read_u32(info + 8).unwrap())
        };
        assert_eq!(hit(&mut program, start + 5, row / 2), (root, 0x4), "TVHT_ONITEMLABEL");
        program.send(0x0114, 5 | 100 << 16, 0);
        assert_eq!(hit(&mut program, start + 5, row / 2), (root, 0x20), "TVHT_ONITEMRIGHT: the root's label is 100 to the left");
        // TVM_ENSUREVISIBLE of the wide row: its label's start is back in
        // the client area.
        program.send(0x0114, 7, 0);
        program.send(0x1114, 0, wide);
        assert_eq!((label(&mut program, wide).left, across(&ctx, &mut program)), (0, start));
        assert_eq!(bar(&ctx, 1).2, 21 - fit, "and the row is the last in sight");
        // The tree's place is its own: a program's SetScrollInfo does
        // not move it, and the next line starts from the tree's.
        program.send(0x0114, 6, 0);
        ctx.shared.borrow_mut().gui.window_mut(0x300).unwrap().scroll[0].2 = 40;
        program.send(0x0114, 1, 0);
        assert_eq!(across(&ctx, &mut program), 5);
        // Wide enough: no bar, back at the left. Narrow again: the bar.
        sized(&ctx, &mut program, None, (end + 30, 100));
        assert_eq!((bars(&ctx), client_size(&ctx, 0x300), bar(&ctx, 0).2), (user::WS_VSCROLL, (end + 30 - 4 - 17, 96), 0));
        assert_eq!(label(&mut program, root).left, start);
        sized(&ctx, &mut program, None, (150, 100));
        assert_eq!((bars(&ctx), bar(&ctx, 0)), (user::WS_VSCROLL | user::WS_HSCROLL, (0, end - 1, 0, 129)));
        // Without the wide row: no bar.
        program.send(0x0114, 1, 0);
        program.send(0x1101, 0, wide);
        assert_eq!((bars(&ctx), client_size(&ctx, 0x300), bar(&ctx, 0).2), (user::WS_VSCROLL, (129, 96), 0));
        assert_eq!(label(&mut program, root).left, start);
        // A wide row inside a collapsed item is no row: the bar comes
        // when the item is expanded, and goes when it is collapsed.
        let child = program.insert(root, TVI_LAST, WIDE, 0);
        assert_eq!(bars(&ctx), user::WS_VSCROLL);
        program.send(0x1102, 2, root);
        assert_eq!((bars(&ctx), bar(&ctx, 0).1), (user::WS_VSCROLL | user::WS_HSCROLL, label(&mut program, child).right - 1));
        program.send(0x1102, 1, root);
        assert_eq!(bars(&ctx), user::WS_VSCROLL);
        // TVS_NOHSCROLL (also made with WS_HSCROLL): no horizontal bar,
        // and WM_HSCROLL moves nothing. TVS_NOSCROLL: no bar at all.
        for (style, left) in [(0x8000, user::WS_VSCROLL), (0x8000 | user::WS_HSCROLL, user::WS_VSCROLL), (0x2000, 0)] {
            let ctx = ApiContext::default();
            let mut program = Program::new(&ctx, 4);
            sized(&ctx, &mut program, Some(style), (150, 100));
            let first = program.insert(TVI_ROOT, TVI_LAST, WIDE, 0);
            for _ in 1..30 {
                program.insert(TVI_ROOT, TVI_LAST, "node", 0);
            }
            assert_eq!((bars(&ctx), client_size(&ctx, 0x300)), (left, (if left == 0 { 146 } else { 129 }, 96)), "style {style:#x}");
            let before = label(&mut program, first);
            program.send(0x0114, 1, 0);
            program.send(0x0114, 5 | 50 << 16, 0);
            assert_eq!((label(&mut program, first), bar(&ctx, 0).2), (before, 0), "style {style:#x}");
        }
        // With lines at the root the rows start an indent further right,
        // and the bar counts to their end all the same.
        let ctx = ApiContext::default();
        let mut program = Program::new(&ctx, 4);
        sized(&ctx, &mut program, Some(0x7), (150, 100));
        let first = program.insert(TVI_ROOT, TVI_LAST, WIDE, 0);
        let rect = label(&mut program, first);
        assert_eq!((rect.left - start, rect.right - end), (19, 19), "an indent of 19");
        assert_eq!((bars(&ctx), bar(&ctx, 0)), (user::WS_HSCROLL, (0, rect.right - 1, 0, 146)));
    }

    /// #759, as Wine's TREEVIEW_UpdateScrollBars: the vertical scroll bar
    /// comes and goes as soon as the rows outgrow the window or fit it
    /// again (an insert, an expand, a collapse, a delete, WM_SIZE), so the
    /// client area (GetClientRect) leaves it out before any paint.
    #[test]
    fn the_scroll_bar_follows_the_rows_at_once() {
        let ctx = ApiContext::default();
        let mut program = Program::new(&ctx, 4);
        let hwnd = program.hwnd;
        let width = || client_size(&ctx, hwnd).0;
        let barred = || ctx.shared.borrow().gui.window(hwnd).unwrap().style & user::WS_VSCROLL != 0;
        let row = program.send(0x111C, 0, 0) as i32;
        let fit = 300 / row;
        let parent = program.insert(TVI_ROOT, TVI_LAST, "parent", 0);
        for i in 1..fit {
            program.insert(TVI_ROOT, TVI_LAST, &format!("item {i}"), 0);
        }
        assert_eq!((width(), barred()), (200, false), "{fit} rows fit");
        // Children of a collapsed item add no rows.
        let child = program.insert(parent, TVI_LAST, "child", 0);
        assert_eq!(width(), 200, "a hidden child");
        program.send(0x1102, 2, parent);
        assert_eq!((width(), barred()), (200 - user::SCROLL_SIZE, true), "expanded: one row too many");
        program.send(0x1102, 1, parent);
        assert_eq!(width(), 200, "collapsed");
        let last = program.insert(TVI_ROOT, TVI_LAST, "one more", 0);
        assert_eq!(width(), 200 - user::SCROLL_SIZE, "inserted");
        assert_eq!(ctx.shared.borrow().gui.window(hwnd).unwrap().scroll[1], (0, fit, 0, fit as u32), "range, position, page");
        program.send(0x1101, 0, last);
        assert_eq!(width(), 200, "deleted");
        program.send(0x1102, 2, parent);
        assert_eq!(width(), 200 - user::SCROLL_SIZE);
        // A taller window: the rows fit again.
        ctx.shared.borrow_mut().gui.window_mut(hwnd).unwrap().height = 300 + row;
        program.send(user::WM_SIZE, 0, 0);
        assert_eq!(width(), 200, "resized");
        program.send(0x1101, 0, child);
        program.send(0x1101, 0, TVI_ROOT);
        assert_eq!(width(), 200, "emptied");
    }

    /// "NAME(CHILD CHILD(...)) NAME": the items from `first` on, depth
    /// first, read as TVSORT.EXE reads them (TVM_GETNEXTITEM and
    /// TVM_GETITEMA's texts, a callback's asked of the parent).
    fn shape(program: &mut Program, first: u32) -> String {
        let mut out = String::new();
        let mut item = first;
        while item != 0 {
            if item != first {
                out.push(' ');
            }
            out.push_str(&program.get(item, TVIF_TEXT, false).0);
            let child = program.send(0x110A, 4, item);
            if child != 0 {
                out.push_str(&format!("({})", shape(program, child)));
            }
            item = program.send(0x110A, 1, item);
        }
        out
    }

    fn whole(program: &mut Program) -> String {
        let root = program.send(0x110A, 0, 0);
        shape(program, root)
    }

    ::std::thread_local! {
        /// The calls of a comparison function that answers by a counter.
        static COUNTED: core::cell::Cell<i32> = const { core::cell::Cell::new(0) };
    }

    /// What TVSORT.EXE and TVSORT32.EXE (tvsort.c until #1048, #724)
    /// print of their first tree, line by line as on Windows (the
    /// comments quote them): "Fruit" with "pear", "Apple", "banana" ("z",
    /// "a"), "apple", "0", "cherry", then "Animals" with "cat", each
    /// lParam a key (above 4 GiB in the 64-bit program); banana selected.
    /// TVM_SORTCHILDREN, TVI_SORT, TVM_SORTCHILDRENCB down and up, the
    /// caret staying on banana, whose label is in the fifth row and
    /// cherry's in the eighth, where a click selects cherry. Both
    /// layouts.
    #[test]
    fn tvsorts_tree_sorts_as_on_windows() {
        for ptr_size in [4u32, 8] {
            let high: u64 = if ptr_size == 8 { 1 << 40 } else { 0 };
            let ctx = ApiContext::default();
            let mut program = Program::new(&ctx, ptr_size);
            let fruit = program.insert(TVI_ROOT, TVI_LAST, "Fruit", high);
            let items: Vec<u32> = [("pear", 6), ("Apple", 2), ("banana", 3), ("apple", 1), ("0", 7), ("cherry", 4)].into_iter().map(|(name, key)| program.insert(fruit, TVI_LAST, name, high | key)).collect();
            let (banana, cherry) = (items[2], items[5]);
            program.insert(banana, TVI_LAST, "z", high | 2);
            program.insert(banana, TVI_LAST, "a", high | 1);
            let animals = program.insert(TVI_ROOT, TVI_LAST, "Animals", high);
            program.insert(animals, TVI_LAST, "cat", high);
            program.send(0x1102, 2, fruit);
            program.send(0x1102, 2, banana);
            program.send(0x110B, 9, banana);
            let caret = |program: &mut Program| program.send(0x110A, 9, 0);
            assert_eq!(whole(&mut program), "Fruit(pear Apple banana(z a) apple 0 cherry) Animals(cat)", "{ptr_size}: before");
            // "children 1: ...": lstrcmpiW, stable, banana's children
            // kept though fRecurse is TRUE; "caret banana".
            assert_eq!(program.send(0x1113, 1, fruit), 1, "{ptr_size}");
            assert_eq!(whole(&mut program), "Fruit(0 Apple apple banana(z a) cherry pear) Animals(cat)", "{ptr_size}: children");
            assert_eq!(caret(&mut program), banana, "{ptr_size}: caret banana");
            // "roots 1: ...", "leaf 0".
            assert_eq!(program.send(0x1113, 0, TVI_ROOT), 1, "{ptr_size}");
            assert_eq!(whole(&mut program), "Animals(cat) Fruit(0 Apple apple banana(z a) cherry pear)", "{ptr_size}: roots");
            assert_eq!(program.send(0x1113, 0, cherry), 0, "{ptr_size}: leaf");
            // "tvisort ...": lstrcmpW, "apple" before "Apple".
            program.insert(fruit, TVI_SORT, "kiwi", high | 5);
            program.insert(fruit, TVI_SORT, "apple", high | 8);
            assert_eq!(whole(&mut program), "Animals(cat) Fruit(0 apple Apple apple banana(z a) cherry kiwi pear)", "{ptr_size}: tvisort");
            // "cb 0 1: ..." by the keys down, then up; no lParam or
            // lParamSort cut (the guest's BAD count 0).
            program.answer = |a, b, way| {
                let w = if way & 0xFFFF == 1 { 1 } else { -1 };
                w * ((a & 0xFFFF) as i32 - (b & 0xFFFF) as i32)
            };
            for (way, expected) in [(0xFFFF, "Animals(cat) Fruit(apple 0 pear kiwi cherry banana(z a) Apple apple)"), (1, "Animals(cat) Fruit(apple Apple banana(z a) cherry kiwi pear 0 apple)")] {
                program.calls.clear();
                assert_eq!(program.sort_cb(fruit, high | way), 1, "{ptr_size}");
                assert!(!program.calls.is_empty());
                let bad = program.calls.iter().filter(|&&(a, b, sort)| a & !0xFFFF != high || b & !0xFFFF != high || sort != high | way).count();
                assert_eq!(bad, 0, "{ptr_size}: {:x?}", program.calls);
                assert_eq!(whole(&mut program), expected, "{ptr_size}: cb {way:x}");
            }
            assert_eq!(caret(&mut program), banana, "{ptr_size}: caret banana still");
            // "at banana X Y", "at cherry X Y": the fifth and the eighth
            // rows, 16 high; the click on cherry's label: "selected
            // cherry".
            let label = |program: &mut Program, item: u32| {
                let rect = 0x1_6000;
                program.write_ptr(rect, u64::from(item));
                assert_eq!(program.send(0x1104, 1, rect), 1);
                crate::win32::gdi::read_rect(program, rect).unwrap()
            };
            let (b, c) = (label(&mut program, banana), label(&mut program, cherry));
            assert_eq!(((b.top + b.bottom) / 2, (c.top + c.bottom) / 2), (4 * 16 + 8, 7 * 16 + 8), "{ptr_size}");
            let point = ((c.left + c.right) / 2) as u32 | (((c.top + c.bottom) / 2) as u32) << 16;
            program.send(0x0201, 0, point);
            program.send(0x0202, 0, point);
            assert_eq!(caret(&mut program), cherry, "{ptr_size}: selected cherry");
            assert_eq!(whole(&mut program), "Animals(cat) Fruit(apple Apple banana(z a) cherry kiwi pear 0 apple)", "{ptr_size}: final");
        }
    }

    /// TVSORT's hidden tree (tvsort.c until #1048, #724, #759), 100 x
    /// 100: "p" with 20 children, keys 0..19, sorted by functions that
    /// do not order: "always 1 20 190", "random 1 20 190" (a running
    /// counter), "nested 1 0 21" (a sort from inside fails, the outer one
    /// goes on), "deleting 0 20" (a child deleted meanwhile); then
    /// "chaosclient W W W CX": its client width collapsed, expanded (the
    /// scroll bar at once) and collapsed again. Both layouts.
    #[test]
    fn tvsorts_hidden_tree_survives_its_callbacks_as_on_windows() {
        for ptr_size in [4u32, 8] {
            let high: u64 = if ptr_size == 8 { 1 << 40 } else { 0 };
            let ctx = ApiContext::default();
            let mut program = Program::new(&ctx, ptr_size);
            let hwnd = program.hwnd;
            {
                let mut shared = ctx.shared.borrow_mut();
                let window = shared.gui.window_mut(hwnd).unwrap();
                (window.width, window.height) = (100, 100);
            }
            let parent = program.insert(TVI_ROOT, TVI_LAST, "p", high);
            for key in 0..20 {
                program.insert(parent, TVI_LAST, "x", high | key);
            }
            let count_and_sum = |program: &mut Program| {
                let (mut count, mut sum, mut item) = (0, 0, program.send(0x110A, 4, parent));
                while item != 0 {
                    count += 1;
                    sum += with_tree(&ctx, hwnd, |tree| tree.items[&item].lparam) & 0xFFFF;
                    item = program.send(0x110A, 1, item);
                }
                (count, sum)
            };
            program.answer = |_, _, _| 1;
            assert_eq!(program.sort_cb(parent, 0), 1, "{ptr_size}: always");
            assert_eq!(count_and_sum(&mut program), (20, 190), "{ptr_size}: always");
            COUNTED.with(|c| c.set(0));
            program.answer = |_, _, _| {
                COUNTED.with(|c| {
                    c.set(c.get() + 1);
                    c.get() % 3 - 1
                })
            };
            assert_eq!(program.sort_cb(parent, 0), 1, "{ptr_size}: random");
            assert_eq!(count_and_sum(&mut program), (20, 190), "{ptr_size}: random");
            program.answer = |a, b, _| (a & 0xFFFF) as i32 - (b & 0xFFFF) as i32;
            program.calls.clear();
            (program.meanwhile_at, program.meanwhile) = (1, Meanwhile::SortAgain(parent));
            assert_eq!(program.sort_cb(parent, 0), 1, "{ptr_size}: nested");
            assert_eq!((program.inner, program.send(0x1105, 0, 0)), (Some(0), 21), "{ptr_size}: nested");
            program.calls.clear();
            let first = program.send(0x110A, 4, parent);
            (program.meanwhile_at, program.meanwhile) = (3, Meanwhile::Delete(first));
            assert_eq!(program.sort_cb(parent, 0), 0, "{ptr_size}: deleting");
            assert_eq!(program.send(0x1105, 0, 0), 20, "{ptr_size}: deleting");
            let mut widths = vec![client_size(&ctx, hwnd).0];
            for how in [2, 1] {
                program.send(0x1102, how, parent);
                widths.push(client_size(&ctx, hwnd).0);
            }
            assert_eq!(widths, [100, 100 - user::SCROLL_SIZE, 100], "{ptr_size}: chaosclient");
            assert!(user::SCROLL_SIZE > 0);
        }
    }

    /// TVSORT's second tree (tvsort.c until #1048, #733), whose texts
    /// are all the parent's (LPSTR_TEXTCALLBACK, TVN_GETDISPINFOA by the
    /// lParams): "Birds" (cChildren I_CHILDRENCALLBACK, answered 1),
    /// "Mammals" (expanded: "zebra", "lion", "Kangaroo") and "Fish"
    /// (answered with TVIF_DI_SETITEM). The comments quote the guest's
    /// lines. Both layouts.
    #[test]
    fn tvsorts_callback_tree_sorts_by_its_parents_texts_as_on_windows() {
        for ptr_size in [4u32, 8] {
            let ctx = ApiContext::default();
            let mut program = Program::new(&ctx, ptr_size);
            program.parented(false);
            let hwnd = program.hwnd;
            // The guest's insert_cb: the text a callback, the lParam the
            // key, cChildren the parent's too when asked.
            let insert_cb = |program: &mut Program, parent: u32, after: u32, text: &'static str, key: u64, children: Option<i32>, keep: bool| {
                let next = with_tree(&ctx, hwnd, |tree| tree.next);
                program.answers.insert(next, (text, 0, children.unwrap_or(0), keep));
                let block = 0x1_0000;
                program.write_bytes(block, &[0; 0x80]);
                program.write_ptr(block, u64::from(parent));
                program.write_ptr(block + ptr_size, u64::from(after));
                let item = View::new(program, &TVITEM, block + 2 * ptr_size);
                item.set(program, 0, TVIF_TEXT | TVIF_PARAM | if children.is_some() { TVIF_CHILDREN } else { 0 });
                item.set_wide(program, 4, u64::MAX >> (64 - 8 * ptr_size));
                item.set(program, 8, if children.is_some() { I_CALLBACK as u32 } else { 0 });
                item.set_wide(program, 9, key);
                assert_eq!(program.send(0x1100, 0, block), next);
                next
            };
            let birds = insert_cb(&mut program, TVI_ROOT, TVI_LAST, "Birds", 0, Some(1), false);
            let mammals = insert_cb(&mut program, TVI_ROOT, TVI_LAST, "Mammals", 1, None, false);
            for (key, name) in [(2, "zebra"), (3, "lion"), (4, "Kangaroo")] {
                insert_cb(&mut program, mammals, TVI_LAST, name, key, None, false);
            }
            let fish = insert_cb(&mut program, TVI_ROOT, TVI_LAST, "Fish", 5, None, true);
            program.send(0x1102, 2, mammals);
            assert_eq!(whole(&mut program), "Birds Mammals(zebra lion Kangaroo) Fish", "{ptr_size}: cbbefore");
            // "cbchildren 1: ...", "cbtvisort ...".
            assert_eq!(program.send(0x1113, 0, mammals), 1, "{ptr_size}");
            assert_eq!(whole(&mut program), "Birds Mammals(Kangaroo lion zebra) Fish", "{ptr_size}: cbchildren");
            let koala = insert_cb(&mut program, mammals, TVI_SORT, "koala", 6, None, false);
            assert_eq!(whole(&mut program), "Birds Mammals(Kangaroo koala lion zebra) Fish", "{ptr_size}: cbtvisort");
            // "cbkids 1": Birds' cChildren, the parent's answer.
            assert_eq!(program.get(birds, TVIF_CHILDREN, false).2, 1, "{ptr_size}: cbkids");
            // Birds' label clicked ("cbselected Birds"), then "k" and
            // "ko" typed: Kangaroo, koala.
            let rect = 0x1_6000;
            program.write_ptr(rect, u64::from(birds));
            assert_eq!(program.send(0x1104, 1, rect), 1);
            let r = crate::win32::gdi::read_rect(&mut program, rect).unwrap();
            assert_eq!((r.top + r.bottom) / 2, 8, "{ptr_size}: Birds in the first row");
            let point = ((r.left + r.right) / 2) as u32 | 8 << 16;
            program.send(0x0201, 0, point);
            program.send(0x0202, 0, point);
            let caret = |program: &mut Program| program.send(0x110A, 9, 0);
            assert_eq!(caret(&mut program), birds, "{ptr_size}: cbselected Birds");
            letter_key(&ctx, &mut program, hwnd, u32::from(b'k'), 1000);
            let kangaroo = program.send(0x110A, 4, mammals);
            assert_eq!(caret(&mut program), kangaroo, "{ptr_size}: cbselected Kangaroo");
            letter_key(&ctx, &mut program, hwnd, u32::from(b'o'), 1100);
            assert_eq!(caret(&mut program), koala, "{ptr_size}: cbselected koala");
            program.send(user::WM_PAINT, 0, 0);
            assert_eq!(whole(&mut program), "Birds Mammals(Kangaroo koala lion zebra) Fish", "{ptr_size}: cbfinal");
            // "fish 1": asked once, its answer kept.
            assert_eq!(program.asked.iter().filter(|a| a.1 == fish).count(), 1, "{ptr_size}: fish");
        }
    }

    /// TVSORT's third tree (tvsort.c until #1048, #746, #754, #755):
    /// "Night" (expanded: "owl", "moon") and "Day" ("sun"). "colors -1
    /// -1 4202512 4202512 -1 -1 -1 65535 65535 -1 0 0 255": the
    /// background's and the text's GET, SET (the old one back), GET, SET
    /// -1, GET, then the insertion mark's GET, SET, GET; "marks 1 1":
    /// TVM_SETINSERTMARK before Day, and moon the drop target. Painted
    /// unfocused without TVS_SHOWSELALWAYS: dark blue behind the rows,
    /// the labels yellow, owl's selection hidden, moon highlighted, the
    /// red mark at the top of Day's row. Both layouts.
    #[test]
    fn tvsorts_coloured_tree_answers_and_paints_as_on_windows() {
        for ptr_size in [4u32, 8] {
            let ctx = ApiContext::default();
            let mut program = Program::new(&ctx, ptr_size);
            program.parented(false);
            {
                let gui = &mut ctx.shared.borrow_mut().gui;
                let tree = gui.window_mut(program.hwnd).unwrap();
                // WS_CHILD | TVS_HASBUTTONS | TVS_HASLINES | TVS_LINESATROOT.
                (tree.style, tree.visible) = (0x4000_0000 | 0x7, true);
                gui.window_mut(PARENT).unwrap().visible = true;
            }
            let night = program.insert(TVI_ROOT, TVI_LAST, "Night", 0);
            let owl = program.insert(night, TVI_LAST, "owl", 0);
            let moon = program.insert(night, TVI_LAST, "moon", 0);
            let day = program.insert(TVI_ROOT, TVI_LAST, "Day", 0);
            program.insert(day, TVI_LAST, "sun", 0);
            program.send(0x1102, 2, night);
            let mut seen = Vec::new();
            for (get, set, colour) in [(0x111F, 0x111D, 0x40_2010), (0x1120, 0x111E, 0x00_FFFF)] {
                for (msg, lparam) in [(get, 0), (set, colour), (get, 0), (set, u32::MAX), (get, 0)] {
                    seen.push(program.send(msg, 0, lparam) as i32);
                }
            }
            for (msg, lparam) in [(0x1126, 0), (0x1125, 0xFF), (0x1126, 0)] {
                seen.push(program.send(msg, 0, lparam) as i32);
            }
            assert_eq!(seen, [-1, -1, 4202512, 4202512, -1, -1, -1, 65535, 65535, -1, 0, 0, 255], "{ptr_size}: colors");
            program.send(0x111D, 0, 0x40_2010);
            program.send(0x111E, 0, 0x00_FFFF);
            program.send(0x110B, 9, owl);
            program.send(0x110B, 8, moon);
            assert_eq!((program.send(0x111A, 0, day), program.send(0x110A, 8, 0) == moon), (1, true), "{ptr_size}: marks 1 1");
            // As the screenshot showed it (0xRRGGBB: COLORREF 0x402010 is
            // the dark blue 0x102040, 0x00FFFF the yellow 0xFFFF00).
            let s = paint_of(&mut program);
            let (back, text, line, red) = (0x10_2040, 0xFF_FF00, crate::win32::gdi::sys_color(17), 0xFF_0000);
            assert_eq!((at(&s, 150, 70), at(&s, 190, 199)), (back, back), "{ptr_size}: the background");
            assert_eq!((at(&s, 5, 6), at(&s, 6, 7), at(&s, 7, 10), at(&s, 11, 10), at(&s, 9, 8)), (line, back, text, text, back), "{ptr_size}: Night's button, a yellow minus");
            assert_eq!((at(&s, 5, 54), at(&s, 9, 56), at(&s, 7, 58), at(&s, 6, 55)), (line, text, text, back), "{ptr_size}: Day's button, a yellow plus");
            assert_eq!((at(&s, 9, 16), at(&s, 9, 17)), (line, back), "{ptr_size}: the dotted line");
            for (name, x, y) in [("Night", 19, 0), ("owl", 38, 16), ("Day", 19, 48)] {
                assert!(count_in(&s, (x, y, x + 40, y + 16), text) > 10, "{ptr_size}: {name}'s label in yellow");
                assert_eq!(count_in(&s, (x, y, x + 40, y + 16), 0), 0, "{ptr_size}: {name}'s label not black");
            }
            let (face, highlight) = (crate::win32::gdi::sys_color(15), crate::win32::gdi::sys_color(13));
            assert_eq!(count_in(&s, (38, 16, 78, 32), face) + count_in(&s, (38, 16, 78, 32), highlight), 0, "{ptr_size}: owl's selection hidden");
            assert!(count_in(&s, (38, 32, 68, 48), highlight) > 100, "{ptr_size}: moon highlighted");
            assert!(count_in(&s, (15, 48, 60, 50), red) > 40, "{ptr_size}: the insertion mark before Day");
            assert_eq!(count_in(&s, (30, 53, 60, 64), red), 0, "{ptr_size}: only there");
        }
    }

    /// #918: where a row's parts lie and what TVM_HITTEST says along it:
    /// every tree tabs917 made on Windows (Server 2022 and 2025,
    /// comctl32 version 5, run 50482346371): eleven sets of styles,
    /// TVS_CHECKBOXES (its check box 16 wide with no state image list
    /// set, #970), image and state image lists of several
    /// sizes, TVM_SETINDENT. "Root" (25 wide there) and under it "Leaf"
    /// (22 wide): each row's label rectangle's left and right
    /// (TVM_GETITEMRECT) and where the hit test's flags change. The
    /// indent follows the images' width (19, 27 for 24, 35 for 32).
    #[test]
    fn a_rows_parts_lie_and_hit_test_as_on_windows() {
        const ORACLE: &str = include_str!("testdata/tabs917-windows.txt");
        let start = ORACLE.find("  a tree view 300 x 80").unwrap();
        let end = start + ORACLE[start..].find("  a toolbar 300 x 60").unwrap();
        let mut lines = ORACLE[start..end].lines().skip(1);
        let mut trees = 0;
        while let Some(head) = lines.next() {
            let (name, rest) = head.trim_start().rsplit_once(": indent ").unwrap();
            let indent: u32 = rest.split(',').next().unwrap().parse().unwrap();
            let rows = [lines.next().unwrap(), lines.next().unwrap()];
            let style = [("TVS_HASBUTTONS", TVS_HASBUTTONS), ("TVS_CHECKBOXES", TVS_CHECKBOXES), ("TVS_HASLINES", TVS_HASLINES), ("TVS_LINESATROOT", TVS_LINESATROOT), ("TVS_FULLROWSELECT", 0x1000)].iter().filter(|(n, _)| name.contains(n)).fold(0, |all, (_, bit)| all | bit);
            let number = |after: &str| name.split_once(after).map_or(0, |(_, r)| r.split(|c: char| !c.is_ascii_digit()).next().unwrap().parse::<i32>().unwrap());
            let (images, state_images, set_indent) = (number(", images "), number("state images "), number("TVM_SETINDENT "));

            let ctx = ApiContext::default();
            let mut program = Program::new(&ctx, 4);
            {
                let mut shared = ctx.shared.borrow_mut();
                let window = shared.gui.window_mut(program.hwnd).unwrap();
                (window.style, window.width, window.height) = (style, 296, 76);
                for (handle, side) in [(0x00A1_0001, images), (0x00A1_0002, state_images)] {
                    shared.ext.get_mut::<crate::win32::commctrl::ImageLists>().insert(handle, crate::win32::commctrl::ImageList { width: side, height: side, ..Default::default() });
                }
            }
            if images != 0 {
                program.send(0x1109, 0, 0x00A1_0001);
            }
            if state_images != 0 {
                program.send(0x1109, 2, 0x00A1_0002);
            }
            if set_indent != 0 {
                program.send(0x1107, set_indent as u32, 0);
            }
            assert_eq!(program.send(0x1106, 0, 0), indent, "{name}: the indent");
            // Labels as wide as Windows' "Root" and "Leaf".
            let font = ListFont::of(&ctx, program.hwnd);
            let label = |width: usize| {
                let letters: Vec<(char, usize)> = ('a'..='z').map(|c| (c, font.width(&[c as u16]) as usize)).filter(|l| l.1 > 0).collect();
                let mut made: Vec<Option<String>> = vec![None; width + 1];
                made[0] = Some(String::new());
                for total in 1..=width {
                    made[total] = letters.iter().filter(|l| l.1 <= total).find_map(|&(c, w)| made[total - w].clone().map(|text| format!("{text}{c}")));
                }
                let text = made[width].clone().expect("a label that wide");
                assert_eq!(font.width(&text.encode_utf16().collect::<Vec<u16>>()), width as i32);
                text
            };
            let root = program.insert(TVI_ROOT, TVI_LAST, &label(25), 0);
            let leaf = program.insert(root, TVI_LAST, &label(22), 0);
            program.send(0x1102, 2, root);
            for (row, (item, windows)) in [root, leaf].into_iter().zip(rows).enumerate() {
                // "row 0: text rectangle 19 0 48 18, row ...; TVM_HITTEST along x (flags): 0:10 19:4 49:20"
                let windows = windows.trim_start().strip_prefix(&format!("row {row}: text rectangle ")).unwrap();
                let rect: Vec<i32> = windows.split(',').next().unwrap().split(' ').map(|n| n.parse().unwrap()).collect();
                let hits = windows.split_once("TVM_HITTEST along x (flags): ").unwrap().1;
                program.write_ptr(0x3_0000, u64::from(item));
                assert_eq!(program.send(0x1104, 1, 0x3_0000), 1);
                let ours = crate::win32::gdi::read_rect(&mut program, 0x3_0000).unwrap();
                assert_eq!((ours.left, ours.right), (rect[0], rect[2]), "{name}, row {row}: the label");
                let mut found = Vec::new();
                let mut last = u32::MAX;
                for x in 0..296 {
                    let _ = program.write_u32(0x3_0000, x);
                    let _ = program.write_u32(0x3_0004, ((ours.top + ours.bottom) / 2) as u32);
                    assert_eq!(program.send(0x1111, 0, 0x3_0000), item, "{name}, row {row}, x {x}");
                    let flags = program.read_u32(0x3_0008).unwrap();
                    if flags != last {
                        found.push(format!("{x}:{flags:x}"));
                        last = flags;
                    }
                }
                assert_eq!(found.join(" "), hits, "{name}, row {row}");
            }
            trees += 1;
        }
        assert_eq!(trees, 11 + 12 + 2);
    }

    // ── #984: check boxes, replayed from tree984.c ─────────────────────

    const TREE984: &str = include_str!("testdata/tree984-windows.txt");
    const TREE984_V6: &str = include_str!("testdata/tree984v6-windows.txt");

    /// tree984.c's tree in a Unicode program of comctl32 version 6 or 5:
    /// "Root" with "Child one" and "Child two" (expanded) and "Second",
    /// rows 18 high as Windows' were, visible in its window at 0,0.
    fn tree984(ctx: &ApiContext, style: u32, v6: bool) -> Program<'_> {
        ctx.shared.borrow_mut().uxtheme.themed = v6;
        let mut program = Program::new(ctx, 4);
        program.parented(true);
        {
            let gui = &mut ctx.shared.borrow_mut().gui;
            let tree = gui.window_mut(program.hwnd).unwrap();
            (tree.style, tree.visible, tree.width, tree.height) = (0x4000_0000 | style, true, 198, 148);
            gui.window_mut(PARENT).unwrap().visible = true;
        }
        program.send(0x111B, 18, 0);
        let root = program.insert(TVI_ROOT, TVI_LAST, "Root", 0);
        let one = program.insert(root, TVI_LAST, "Child one", 0);
        let two = program.insert(root, TVI_LAST, "Child two", 0);
        let second = program.insert(TVI_ROOT, TVI_LAST, "Second", 0);
        program.send(0x1102, 2, root);
        program.order = vec![root, one, two, second];
        program.log.clear();
        program
    }

    fn states984(program: &mut Program) -> String {
        let order = program.order.clone();
        order.iter().map(|&h| format!(" {:x}", program.send(0x1127, h, 0xFFFF))).collect()
    }

    /// TVM_SETITEMW of an item's state (`mask`): its answer.
    fn set_state984(program: &mut Program, item: u32, state: u32, mask: u32) -> u32 {
        let block = 0x1_4000;
        let view = View::new(program, &TVITEM, block);
        for (field, value) in [(0, TVIF_STATE), (1, item), (2, state), (3, mask)] {
            view.set(program, field, value);
        }
        program.send(0x113F, 0, block)
    }

    /// The oracle's section that starts with `head`, to the next one.
    fn section984<'a>(oracle: &'a str, head: &str) -> Vec<&'a str> {
        let mut lines = oracle.lines().skip_while(|l| *l != head);
        lines.next().unwrap_or_else(|| panic!("{head}"));
        lines.take_while(|l| l.starts_with("   ")).collect()
    }

    /// What the program was told since last asked, as tree984.c prints it.
    fn told984(program: &mut Program, out: &mut Vec<String>) {
        out.extend(program.log.drain(..).map(|l| format!("     {l}")));
    }

    /// #984: a TVS_CHECKBOXES tree as tree984.c drove it on Windows, in
    /// comctl32 version 5 and 6, with and without lines and buttons:
    /// state image 1 for every item inserted, the tree's own state list
    /// made at its first paint (3 images, 16 or 13 square), and from the
    /// selection on every step the probe took (TVM_SELECTITEM, clicks on
    /// the boxes and a label, the space bar, Enter, TVM_SETITEM, the
    /// parent answering NM_CLICK or TVN_ITEMCHANGING with 1) what the
    /// parent was told and the items' states, line for line. (Windows'
    /// NM_SETCURSOR, which only a real pointer brings, is left out.)
    #[test]
    fn a_check_box_tree_toggles_and_tells_as_windows_does() {
        for (oracle, v6) in [(TREE984, false), (TREE984_V6, true)] {
            for (name, style) in [("TVS_CHECKBOXES", TVS_CHECKBOXES), ("TVS_CHECKBOXES | TVS_HASLINES | TVS_LINESATROOT | TVS_HASBUTTONS", TVS_CHECKBOXES | TVS_HASLINES | TVS_LINESATROOT | TVS_HASBUTTONS)] {
                let lines = section984(oracle, &format!("  a tree made with {name}:"));
                let ctx = ApiContext::default();
                let mut program = tree984(&ctx, style, v6);
                let at = |prefix: &str| lines.iter().find(|l| l.starts_with(prefix)).unwrap_or_else(|| panic!("{prefix}")).to_string();
                // Made and filled: no list yet, every item state image 1.
                assert!(at("    filled: state list").contains("state list none"));
                assert_eq!(program.send(0x1108, 2, 0), 0, "{v6} {name}: no list before the paint");
                assert_eq!(format!("    filled: states{}", states984(&mut program)), at("    filled: states"), "{v6} {name}");
                paint_of(&mut program);
                let list = program.send(0x1108, 2, 0);
                let made = ctx.shared.borrow().ext.get::<crate::win32::commctrl::ImageLists>().get(&list).map(|l| (l.images.len(), l.width, l.height));
                let (count, side) = (made.unwrap().0, made.unwrap().1);
                assert_eq!(at("    painted: state list"), format!("    painted: state list made, {count} images {side} x {}; item height 18, indent 19", made.unwrap().2), "{v6} {name}");

                // Windows' SetFocus selected the first item unasked.
                let first = program.order[0];
                let hwnd = program.hwnd;
                select(&ctx, &mut program, hwnd, first, 0);
                program.log.clear();
                let start = lines.iter().position(|l| l.starts_with("   TVM_SELECTITEM TVGN_CARET")).unwrap();
                let expected: Vec<&str> = lines[start..].iter().copied().filter(|l| !l.contains("WM_NOTIFY -17") && !l.starts_with("    pixels") && !l.starts_with("      ")).collect();
                let mut ours = Vec::new();
                for head in expected.iter().filter(|l| l.starts_with("   ") && !l.starts_with("    ")) {
                    ours.push(head.to_string());
                    let number = |after: &str| head.split_once(after).map(|(_, r)| r.split(|c: char| !c.is_ascii_digit()).next().unwrap().parse::<u32>().unwrap());
                    let item = number("item ").map(|i| program.order[i as usize]);
                    program.refuse = [(-2, "NM_CLICK answered 1"), (-417, "TVN_ITEMCHANGING answered 1")].iter().filter(|(_, t)| head.contains(t)).map(|c| c.0).collect();
                    if head.starts_with("   TVM_SELECTITEM") {
                        program.send(0x110B, 9, item.unwrap());
                        told984(&mut program, &mut ours);
                    } else if head.contains(" at ") {
                        let (x, y) = head.rsplit_once(" at ").unwrap().1.split([':', ' ']).next().unwrap().split_once(',').unwrap();
                        let point = x.parse::<u32>().unwrap() | y.parse::<u32>().unwrap() << 16;
                        program.send(user::WM_LBUTTONDOWN, 1, point);
                        program.send(0x0202, 0, point);
                        told984(&mut program, &mut ours);
                        if !head.contains("SendInput") {
                            ours.push("    (down sent)".into());
                        }
                    } else if head.contains("space bar") || head.contains("Enter") {
                        if head.contains("item 2 selected") {
                            program.send(0x110B, 9, program.order[2]);
                            program.log.clear();
                        }
                        let vk = if head.contains("Enter") { 0x0D } else { 0x20 };
                        program.send(user::WM_KEYDOWN, vk, 1);
                        told984(&mut program, &mut ours);
                        ours.push("    (WM_KEYDOWN)".into());
                        ours.push(format!("    between: states{}", states984(&mut program)));
                        if vk == 0x20 {
                            program.send(0x0102, 0x20, 1);
                            told984(&mut program, &mut ours);
                            ours.push("    (WM_CHAR)".into());
                            ours.push(format!("    between: states{}", states984(&mut program)));
                        }
                        program.send(0x0101, vk, 0xC000_0001);
                        told984(&mut program, &mut ours);
                        ours.push("    (WM_KEYUP)".into());
                    } else if head.starts_with("   TVM_SETITEM") {
                        let (state, mask) = match number("state image ") {
                            Some(image) => (image << 12, 0xF000),
                            None => (0x10, 0x10), // TVIS_BOLD
                        };
                        let answer = set_state984(&mut program, item.unwrap(), state, mask);
                        told984(&mut program, &mut ours);
                        ours.push(format!("    answered {answer}"));
                    } else {
                        panic!("{head}");
                    }
                    ours.push(format!("    after: states{}", states984(&mut program)));
                }
                let expected: Vec<String> = expected.iter().map(|l| l.to_string()).collect();
                for (i, (o, e)) in ours.iter().zip(&expected).enumerate() {
                    assert_eq!(o, e, "v6 {v6}, {name}, line {i}: ours {:#?}", &ours[i.saturating_sub(6)..(i + 2).min(ours.len())]);
                }
                assert_eq!(ours.len(), expected.len(), "v6 {v6}, {name}");
            }
        }
    }

    /// The pixels of a painted tree, a rectangle of them in tree984's
    /// form (rows of COLORREFs in hex).
    fn pixels984(s: &crate::win32::gfx::Surface, (x0, y0, w, h): (i32, i32, i32, i32)) -> Vec<String> {
        (y0..y0 + h).map(|y| (x0..x0 + w).map(|x| format!(" {:06x}", crate::win32::gfx::rgb_to_colorref(at(s, x, y)))).collect::<String>()).collect()
    }

    /// #984: the check boxes are Windows' own pixel for pixel (the
    /// first 16 columns of row 0, the state image's room, before and
    /// after the click that checks it), and drawn at the bottom of a
    /// row in version 5, in its middle in version 6, whatever its height
    /// (the "where the box is drawn" lines: the box's ink in rows 16 to
    /// 40 high, TVS_NONEVENHEIGHT or not).
    #[test]
    fn check_boxes_are_drawn_as_windows_draws_them() {
        for (oracle, v6) in [(TREE984, false), (TREE984_V6, true)] {
            let lines = section984(oracle, "  a tree made with TVS_CHECKBOXES:");
            let rows = |head: &str| -> Vec<String> {
                let at = lines.iter().position(|l| l.starts_with(head)).unwrap();
                lines[at + 1..at + 19].iter().map(|l| l.trim_start().split(' ').take(16).map(|p| format!(" {p}")).collect()).collect()
            };
            let ctx = ApiContext::default();
            let mut program = tree984(&ctx, TVS_CHECKBOXES, v6);
            let s = paint_of(&mut program);
            assert_eq!(pixels984(&s, (0, 0, 16, 18)), rows("    pixels of row 0 unchecked"), "v6 {v6}");
            let root = program.order[0];
            let hwnd = program.hwnd;
            toggle(&ctx, &mut program, hwnd, root);
            let s = paint_of(&mut program);
            assert_eq!(pixels984(&s, (0, 0, 16, 18)), rows("    pixels of row 0 after"), "v6 {v6}");

            let mut checked = 0;
            for line in section984(oracle, "  where the box is drawn by the row's height:") {
                // "TVS_NONEVENHEIGHT, TVM_SETITEMHEIGHT 17 (item height 17): row 0 is 0..17 high, its label from 16; the box's ink x 2..14, y 3..15"
                let style = TVS_CHECKBOXES | if line.contains("TVS_NONEVENHEIGHT") { TVS_NONEVENHEIGHT } else { 0 };
                let number = |after: &str| line.split_once(after).unwrap().1.split(|c: char| !c.is_ascii_digit()).next().unwrap().parse::<i32>().unwrap();
                let (asked, height) = (number("TVM_SETITEMHEIGHT "), number("(item height "));
                let ctx = ApiContext::default();
                let mut program = tree984(&ctx, style, v6);
                if asked != 0 {
                    program.send(0x111B, asked as u32, 0);
                }
                assert_eq!(program.send(0x111C, 0, 0) as i32, height, "{line}");
                let s = paint_of(&mut program);
                let back = at(&s, 15, 0);
                let ink: Vec<(i32, i32)> = (0..height).flat_map(|y| (0..16).map(move |x| (x, y))).filter(|&(x, y)| at(&s, x, y) != back).collect();
                let (xs, ys) = (ink.iter().map(|p| p.0), ink.iter().map(|p| p.1));
                let found = format!("x {}..{}, y {}..{}", xs.clone().min().unwrap(), xs.max().unwrap(), ys.clone().min().unwrap(), ys.max().unwrap());
                assert_eq!(found, line.rsplit_once("the box's ink ").unwrap().1, "v6 {v6}: {line}");
                checked += 1;
            }
            assert_eq!(checked, 16);
        }
    }

    /// #984: TVM_HITTEST along tree984's rows: the check box from the
    /// row's own start (version 6: 3 further right, the button column
    /// too), the label after it.
    #[test]
    fn a_check_box_is_hit_where_windows_hits_it() {
        for (oracle, v6) in [(TREE984, false), (TREE984_V6, true)] {
            for (name, style) in [("TVS_CHECKBOXES", TVS_CHECKBOXES), ("TVS_CHECKBOXES | TVS_HASLINES | TVS_LINESATROOT | TVS_HASBUTTONS", TVS_CHECKBOXES | TVS_HASLINES | TVS_LINESATROOT | TVS_HASBUTTONS)] {
                let ctx = ApiContext::default();
                let mut program = tree984(&ctx, style, v6);
                paint_of(&mut program);
                for line in section984(oracle, &format!("  a tree made with {name}:")).iter().filter(|l| l.starts_with("    TVM_HITTEST along row")) {
                    // "TVM_HITTEST along row 1 (label 35..90, 18..36) at y 27: 0:8 19:40 35:4 91:20"
                    let row: usize = line["    TVM_HITTEST along row ".len()..].split(' ').next().unwrap().parse().unwrap();
                    let y: u32 = line.split_once(" at y ").unwrap().1.split(':').next().unwrap().parse().unwrap();
                    let windows: Vec<&str> = line.rsplit_once(": ").unwrap().1.split(' ').collect();
                    let to_label = windows.iter().position(|w| w.ends_with(":4")).unwrap();
                    let mut found = Vec::new();
                    let mut last = u32::MAX;
                    for x in 0..120 {
                        let _ = program.write_u32(0x3_0000, x);
                        let _ = program.write_u32(0x3_0004, y);
                        assert_eq!(program.send(0x1111, 0, 0x3_0000), program.order[row]);
                        let flags = program.read_u32(0x3_0008).unwrap();
                        if flags != last {
                            found.push(format!("{x}:{flags:x}"));
                            last = flags;
                        }
                    }
                    assert_eq!(found[..=to_label], windows[..=to_label], "v6 {v6}: {line}");
                }
            }
        }
    }

    /// #984: TVS_CHECKBOXES added with SetWindowLong after the items
    /// gives each without a state image state image 1 (version 6
    /// telling TVN_ITEMCHANGING and TVN_ITEMCHANGED for each; Windows'
    /// hidden root item's, "item 9", has no twin here) and the tree its
    /// list at once; taken off, the states stay. A list the program set
    /// stays the tree's; taken away, the next paint makes another. The
    /// parent's NM_TVSTATEIMAGECHANGING answered 1 keeps a version 6 box
    /// as it was, and TVN_ITEMCHANGING answered 1 an item's state.
    #[test]
    fn the_style_and_the_parents_answers_shape_the_check_boxes_as_on_windows() {
        for (oracle, v6) in [(TREE984, false), (TREE984_V6, true)] {
            let lines = section984(oracle, "  the style added after the items:");
            let ctx = ApiContext::default();
            let mut program = tree984(&ctx, TVS_HASLINES, v6);
            let hwnd = program.hwnd;
            assert_eq!(format!("    filled without it: states{}", states984(&mut program)), lines[0]);
            let restyle = |program: &mut Program, on: bool| {
                let old = program.ctx.shared.borrow().gui.window(hwnd).unwrap().style;
                let new = if on { old | TVS_CHECKBOXES } else { old & !TVS_CHECKBOXES };
                program.ctx.shared.borrow_mut().gui.window_mut(hwnd).unwrap().style = new;
                let _ = program.write_u32(0x5_0000, old);
                let _ = program.write_u32(0x5_0004, new);
                program.send(user::WM_STYLECHANGED, (-16i32) as u32, 0x5_0000);
            };
            let mut ours = vec![lines[0].to_string(), lines[1].to_string()];
            restyle(&mut program, true);
            told984(&mut program, &mut ours);
            ours.push(format!("    the style added: states{}", states984(&mut program)));
            ours.push("   TVM_SETITEM item 1 state image 0:".into());
            let one = program.order[1];
            let answer = set_state984(&mut program, one, 0, 0xF000);
            told984(&mut program, &mut ours);
            ours.push(format!("    answered {answer}"));
            ours.push(format!("    after: states{}", states984(&mut program)));
            restyle(&mut program, false);
            told984(&mut program, &mut ours);
            ours.push(format!("    taken off: states{}", states984(&mut program)));
            restyle(&mut program, true);
            told984(&mut program, &mut ours);
            ours.push(format!("    added again: states{}", states984(&mut program)));
            let expected: Vec<String> = lines.iter().filter(|l| !l.contains("item 9") && !l.contains("state list")).map(|l| l.to_string()).collect();
            let ours: Vec<String> = ours.into_iter().filter(|l| !l.contains("state list")).collect();
            assert_eq!(ours, expected, "v6 {v6}");
            let list = program.send(0x1108, 2, 0);
            assert_eq!(ctx.shared.borrow().ext.get::<crate::win32::commctrl::ImageLists>()[&list].images.len(), 3, "v6 {v6}: made with the style");

            // The program's list stays; with none the next paint makes one.
            let ctx = ApiContext::default();
            let mut program = tree984(&ctx, TVS_CHECKBOXES, v6);
            ctx.shared.borrow_mut().ext.get_mut::<crate::win32::commctrl::ImageLists>().insert(0x00A1_0007, crate::win32::commctrl::ImageList { width: 13, height: 13, ..Default::default() });
            assert_eq!(program.send(0x1109, 2, 0x00A1_0007), 0, "TVM_SETIMAGELIST answered 0");
            paint_of(&mut program);
            assert_eq!(program.send(0x1108, 2, 0), 0x00A1_0007, "v6 {v6}: the program's");
            assert_eq!(program.send(0x1109, 2, 0), 0x00A1_0007);
            paint_of(&mut program);
            let own = program.send(0x1108, 2, 0);
            assert_ne!(own, 0, "v6 {v6}: made again");
            assert_eq!(program.send(0x1109, 2, 0), own, "its own given back");
            paint_of(&mut program);
            assert!(program.send(0x1108, 2, 0) != 0);

            // NM_TVSTATEIMAGECHANGING answered 1: version 6 keeps the box
            // (version 5 does not ask). TVN_ITEMCHANGING answered 1: version
            // 6 keeps the state, version 5 does not ask.
            let ctx = ApiContext::default();
            let mut program = tree984(&ctx, TVS_CHECKBOXES, v6);
            let (root, one) = (program.order[0], program.order[1]);
            program.refuse = vec![-24];
            program.send(user::WM_LBUTTONDOWN, 1, 8 | 9 << 16);
            assert_eq!(program.send(0x1127, root, 0xF000), if v6 { 0x1000 } else { 0x2000 }, "v6 {v6}");
            program.refuse = vec![-417];
            assert_eq!(set_state984(&mut program, one, 0x2010, 0xF010), 1);
            assert_eq!(program.send(0x1127, one, 0xFFFF), if v6 { 0x1000 } else { 0x2010 }, "v6 {v6}");
        }
    }

    /// #984: without TVS_CHECKBOXES an item has no state image, the space
    /// bar toggles nothing, and version 6 still tells TVN_ITEMCHANGING
    /// and TVN_ITEMCHANGED round the selection and TVM_SETITEM.
    #[test]
    fn a_tree_without_check_boxes_tells_item_changes_in_version_6() {
        for (oracle, v6) in [(TREE984, false), (TREE984_V6, true)] {
            let lines = section984(oracle, "  a tree without TVS_CHECKBOXES:");
            let ctx = ApiContext::default();
            let mut program = tree984(&ctx, TVS_HASLINES, v6);
            let mut ours = vec![format!("    filled: states{}", states984(&mut program)), "   TVM_SELECTITEM item 2:".into()];
            program.send(0x110B, 9, program.order[2]);
            told984(&mut program, &mut ours);
            ours.push("   TVM_SETITEM item 1 state image 2:".into());
            let one = program.order[1];
            let answer = set_state984(&mut program, one, 0x2000, 0xF000);
            told984(&mut program, &mut ours);
            ours.push(format!("    answered {answer}"));
            ours.push(format!("    after: states{}", states984(&mut program)));
            let expected: Vec<String> = lines.iter().take(ours.len()).map(|l| l.to_string()).collect();
            assert_eq!(ours, expected, "v6 {v6}");
            program.send(user::WM_KEYDOWN, 0x20, 1);
            assert_eq!(format!("    after: states{}", states984(&mut program)), *lines.last().unwrap(), "v6 {v6}: the space bar");
        }
    }

    /// #984: a check box toggles 1 to 2, 2 to 1, 3 to 2.
    #[test]
    fn a_check_box_toggles_between_its_two_images() {
        assert_eq!([1, 2, 3].map(toggled), [2, 1, 2]);
    }
}
