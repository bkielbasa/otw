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

mod items;
mod layout;
mod checkbox;
mod paint;
#[cfg(test)]
mod test_support;
#[cfg(test)]
mod items_tests;
#[cfg(test)]
mod layout_tests;
#[cfg(test)]
mod paint_tests;
#[cfg(test)]
mod checkbox_tests;
#[cfg(test)]
mod rect_high_tests;
// The three-way comparison's tree view (#2222).
mod focus;
#[cfg(test)]
mod focus_tests;
mod navigate;
mod font;
#[cfg(test)]
mod tests_2235;
#[cfg(test)]
mod tests_2305;
#[cfg(test)]
mod tests_2354;
#[cfg(test)]
mod tests_2977;
use self::{items::*, layout::*, checkbox::*, paint::*};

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
/// TVN_ITEMCHANGINGW and TVN_ITEMCHANGEDW (comctl32 6): every parent
/// hears the W codes (the A ones are -416 and -418).
const TVN_ITEMCHANGINGW: u32 = (-417i32) as u32;
const TVN_ITEMCHANGEDW: u32 = (-419i32) as u32;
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

    /// Whether it counts as having children (a button, cChildren): what
    /// the parent last answered for an I_CHILDRENCALLBACK item, whatever
    /// is under it (#2305; tv2305, "display info": "kids" with a child
    /// and the parent answering none has no button, "hits y 59: 0:8
    /// 19:2", TVM_GETITEM gives "children 0" and TVM_EXPAND 0); else
    /// its cChildren or its children.
    fn with_children(&self) -> bool {
        self.has_children || (self.callback & TVIF_CHILDREN == 0 && !self.children.is_empty())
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
    /// It made check boxes of its own once (`images_given`).
    root_boxed: bool,
    /// The font the tree made for itself (`font`; 0: it was given one,
    /// or was not made by WM_CREATE).
    own_font: u32,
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
    /// The program is a comctl32 version 6 one (`version6`), as of the
    /// last `with_tree`: its rows start 3 further right (`layout`).
    v6: bool,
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

fn with_tree<R>(ctx: &ApiContext, hwnd: u32, f: impl FnOnce(&mut TreeView) -> R) -> R {
    let mut shared = ctx.shared.borrow_mut();
    let v6 = shared.uxtheme.themed;
    let tree = shared.gui.ext.get_mut::<crate::win32::comctl32::Controls>().tree_views.entry(hwnd).or_insert_with(|| TreeView { next: 1, indent: 19, ..TreeView::default() });
    tree.v6 = v6;
    f(tree)
}

fn style(ctx: &ApiContext, hwnd: u32) -> u32 {
    ctx.shared.borrow().gui.window(hwnd).map(|w| w.style).unwrap_or(0)
}

/// (At its whole address: a 64-bit program's may be above 4 GiB, #2076.)
fn text_of(memory: &mut dyn GuestMemory, va: u64, wide: bool) -> Vec<u16> {
    if wide {
        unicode::read_wstr_at(memory, va)
    } else {
        unicode::ansi_to_wide(&crate::win32::read_cstr_at(memory, va))
    }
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
    // WM_NOTIFYFORMAT, CCM_SETUNICODEFORMAT, CCM_GETUNICODEFORMAT (#2240).
    if let Some(answer) = crate::win32::controls::format_message(ctx, memory, hwnd, msg, wparam, lparam) {
        return answer;
    }
    // A TVINSERTSTRUCT or TVITEM lParam whole, as the program's
    // SendMessage gives it: a 64-bit program's may be above 4 GiB (#2076).
    let at = crate::win32::x64::relayed_params(ctx, msg, wparam, lparam).1;
    match msg {
        // TVM_INSERTITEMA/W: TVINSERTSTRUCT { parent, insert after, TVITEM }
        0x1100 | 0x1132 => {
            let wide = msg == 0x1132;
            // TVINSERTSTRUCT: hParent, hInsertAfter (pointer-sized), item.
            let size = u64::from(memory.ptr_size());
            let handle_at = |memory: &mut dyn GuestMemory, va: u64| {
                use crate::win32::GuestMemoryAt;
                memory.read_u32_at(va).unwrap_or(0)
            };
            let parent = handle_at(memory, at);
            let after = handle_at(memory, at + size);
            let mut item = TreeItem::default();
            apply_item(memory, &mut item, at + 2 * size, wide);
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
            // A new row: its callback text is asked for at once (#2305;
            // tv2305, "insert cb: TVN_GETDISPINFOA item ... mask 1", an
            // image or cChildren left to the parent not), and the scroll
            // bar may be due (#759).
            if handle != 0 && with_tree(ctx, hwnd, |tree| shown(tree, handle)) {
                dispinfo(ctx, memory, hwnd, handle, TVIF_TEXT);
                sync_scroll(ctx, memory, hwnd);
            }
            invalidate(ctx, hwnd);
            handle
        }
        // TVM_DELETEITEM
        0x1101 => {
            // (The parent told of each item first, #2235; the top items
            // one after the other, the selection going on as each goes,
            // #2354.)
            let all = lparam == 0 || lparam == TVI_ROOT;
            if all {
                delete_all(ctx, memory, hwnd, false);
                with_tree(ctx, hwnd, |tree| {
                    tree.rescan = true;
                    tree.items.clear();
                    tree.roots.clear();
                    tree.selected = 0;
                    tree.top = 0;
                    tree.insert_mark = 0;
                    tree.drop = 0;
                });
            } else {
                delete_told(ctx, memory, hwnd, lparam, false);
            }
            sync_scroll(ctx, memory, hwnd);
            invalidate(ctx, hwnd);
            1
        }
        // TVM_EXPAND
        0x1102 => expand_told(ctx, memory, hwnd, lparam, wparam, true),
        // TVM_GETITEMRECT (wParam: text only; lParam: in item, out RECT)
        // (The RECT whole, #2082.)
        0x1104 => {
            use crate::win32::GuestMemoryAt;
            let handle = memory.read_ptr_at(at).unwrap_or(0) as u32;
            // (A callback text is not asked for: the label is as wide
            // as the text the parent gave last, #2305; tv2305, "display
            // info": "its rectangle: cb text 38 0 72 18" without a
            // TVN_GETDISPINFO, 73 after the paint asked again.)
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
                        let _ = memory.write_u32_at(at + offset, value as u32);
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
            // (Version 5 keeps the indent at its images' width and 3:
            // tv2305, "layout", images of 32 and TVM_SETINDENT 30 leave
            // "indent 35"; version 6 answers 30, #2305, and with images
            // of 16 and TVM_SETINDENT 5 "indent 5", the least one
            // measured: tv2354, "indents", #2354.)
            with_tree(ctx, hwnd, |tree| {
                let least = match (tree.v6, tree.normal_images != 0) {
                    (false, true) => (tree.image_width + 3).max(8),
                    (true, true) => 5,
                    (_, false) => 8,
                };
                tree.indent = (wparam as i32).max(least);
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
            // (A check box tree's own boxes follow, #2354.)
            if wparam != 2 && lparam != 0 {
                images_given(ctx, memory, hwnd, old == 0);
            }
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
                // TVGN_NEXTVISIBLE, TVGN_PREVIOUSVISIBLE, TVGN_LASTVISIBLE
                // (`navigate`, #2222).
                6 => navigate::next_visible(tree, lparam),
                7 => navigate::previous_visible(tree, lparam),
                10 => navigate::last_visible(tree),
                8 => tree.drop,
                9 => tree.selected,
                _ => 0,
            }
        }),
        // TVM_SELECTITEM (TVGN_CARET 9; others: first visible / drop target)
        0x110B => {
            if wparam == 9 {
                // (0 when the parent refused, #2235.)
                return u32::from(select(ctx, memory, hwnd, lparam, 0));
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
            let view = View::new_at(memory, &TVITEM, at);
            let (handle, mask) = (view.get32(memory, 1), view.get32(memory, 0));
            dispinfo(ctx, memory, hwnd, handle, mask);
            match with_tree(ctx, hwnd, |tree| tree.items.get(&handle).cloned()) {
                Some(item) => {
                    write_item(memory, handle, &item, at, msg == 0x113E);
                    1
                }
                None => 0,
            }
        }
        // TVM_SETITEMA/W
        0x110D | 0x113F => {
            let handle = View::new_at(memory, &TVITEM, at).get32(memory, 1);
            let Some(mut item) = with_tree(ctx, hwnd, |tree| tree.items.get(&handle).cloned()) else {
                return 0;
            };
            let old_state = item.state;
            apply_item(memory, &mut item, at, msg == 0x113F);
            // The state through TVN_ITEMCHANGING in version 6 (#984).
            let new_state = std::mem::replace(&mut item.state, old_state);
            with_tree(ctx, hwnd, |tree| tree.items.insert(handle, item));
            let mask = View::new_at(memory, &TVITEM, at).get32(memory, 0);
            change_state(ctx, memory, hwnd, handle, new_state, false);
            let state = with_tree(ctx, hwnd, |tree| tree.items.get(&handle).map_or(old_state, |i| i.state));
            // (A row's text made a callback is asked for at once, #2305:
            // tv2305, "a new text for cb: TVN_GETDISPINFOA item cb mask
            // 1" before TVM_SETITEM answers.)
            if mask & TVIF_TEXT != 0 && with_tree(ctx, hwnd, |tree| shown(tree, handle)) {
                dispinfo(ctx, memory, hwnd, handle, TVIF_TEXT);
            }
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
        // (Whole, #2082: pt 0, flags 8, hItem 16 on x64.)
        0x1111 => {
            use crate::win32::GuestMemoryAt;
            let (x, y) = (memory.read_u32_at(at).unwrap_or(0) as i32, memory.read_u32_at(at + 4).unwrap_or(0) as i32);
            let (item, flags) = hit_test(ctx, memory, hwnd, x, y);
            let _ = memory.write_u32_at(at + 8, flags);
            // hItem is pointer-sized, aligned after flags.
            let _ = memory.write_ptr_at(at + if memory.ptr_size() == 8 { 16 } else { 12 }, u64::from(item));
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
            use crate::win32::GuestMemoryAt;
            if at == 0 {
                return 0;
            }
            // TVSORTCB: hParent, lpfnCompare, lParam (pointer-sized), the
            // structure whole (#2082).
            let size = u64::from(memory.ptr_size());
            let field = |memory: &mut dyn GuestMemory, i: u64| memory.read_ptr_at(at + i * size).unwrap_or(0);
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
        // (Version 6 answers the window colour until one is set, version
        // 5 -1: tv2222, "bk ffffff" and "bk ffffffff"; #2235.)
        0x111F => {
            let unset = if version6(ctx) { crate::win32::gfx::rgb_to_colorref(sys_color(5)) } else { CLR_NONE };
            with_tree(ctx, hwnd, |tree| tree.bk_color.unwrap_or(unset))
        }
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
            // (The STYLESTRUCT whole, Round 20 of #2028.)
            if wparam as i32 == -16 && at != 0 {
                use crate::win32::GuestMemoryAt;
                let (old, new) = (memory.read_u32_at(at).unwrap_or(0), memory.read_u32_at(at + 4).unwrap_or(0));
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
        // WM_CREATE: the tree's own font (#2235, `font`).
        // The parent is asked WM_NOTIFYFORMAT (NF_QUERY) as the tree is
        // made, in both versions (#2305; tv2222: "create tree
        // SysTreeView32 ..., WM_NOTIFYFORMAT from <SysTreeView32>
        // NF_QUERY").
        0x0001 => {
            font::own_font(ctx, hwnd);
            let result = user::def_window_proc(ctx, memory, hwnd, msg, wparam, lparam);
            crate::win32::controls::ask_format(ctx, memory, hwnd);
            result
        }
        // (The tree deletes its own font as it takes another and makes
        // it again for none.)
        user::WM_SETFONT => {
            font::drop_own_font(ctx, hwnd);
            let result = user::def_window_proc(ctx, memory, hwnd, msg, wparam, lparam);
            if wparam == 0 {
                font::own_font(ctx, hwnd);
            }
            with_tree(ctx, hwnd, |tree| tree.rescan = true);
            sync_scroll(ctx, memory, hwnd);
            result
        }
        user::WM_PAINT => {
            paint(ctx, memory, hwnd);
            0
        }
        // (Version 5 asks its parent for the brush here too, as it does
        // in its paint, which fills with it: tv2305, "colours",
        // "WM_CTLCOLOREDIT from tree" twice for WM_ERASEBKGND and
        // WM_PRINTCLIENT; #2305.)
        user::WM_ERASEBKGND => {
            if with_tree(ctx, hwnd, |tree| !tree.v6 && tree.bk_color.is_none()) {
                crate::win32::controls::control_colors(ctx, memory, hwnd, 0x0133, wparam);
            }
            1
        }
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
        // WM_MOUSEWHEEL: the rows the wheel setting says a notch (three).
        0x020A => {
            let delta = (wparam >> 16) as i16 as i32;
            let top = with_tree(ctx, hwnd, |tree| tree.top as i64);
            let page = rows_that_fit(ctx, hwnd) as i32;
            scroll_to(ctx, memory, hwnd, top - i64::from(user::wheel_lines(ctx, hwnd, delta, page)));
            0
        }
        user::WM_LBUTTONDOWN | user::WM_LBUTTONDBLCLK => {
            let (x, y) = ((lparam & 0xFFFF) as i16 as i32, (lparam >> 16) as i16 as i32);
            let (item, flags) = hit_test(ctx, memory, hwnd, x, y);
            let check_box = flags & 0x40 != 0 && style(ctx, hwnd) & TVS_CHECKBOXES != 0;
            if msg == user::WM_LBUTTONDBLCLK {
                user::set_focus(ctx, memory, hwnd);
                if item != 0 {
                    expand(ctx, memory, hwnd, item, 3);
                }
                if item != 0 && flags & (0x2 | 0x4 | 0x40 | 0x20) != 0 && !check_box {
                    select(ctx, memory, hwnd, item, 1); // TVC_BYMOUSE
                }
                notify(ctx, memory, hwnd, NM_DBLCLK, 0, 0, 0);
                return 0;
            }
            // A click tells NM_CLICK first, then selects (tree984: a real
            // click on a label, "-2 -450 -451"); a click on a check box
            // toggles it unless NM_CLICK was answered, and selects nothing
            // (#984). NM_CLICK comes before the focus (NM_SETFOCUS) and
            // before a button expands its item (#2235; tv2222: "tree left
            // click 30 27: NM_CLICK, NM_SETFOCUS", "tree left click 11
            // 99: NM_CLICK, TVN_ITEMEXPANDINGA").
            let answer = notify(ctx, memory, hwnd, NM_CLICK, 0, 0, 0);
            // (A button expands before the tree takes the focus, #2305:
            // tv2305, "tree left click 9 153: NM_CLICK,
            // TVN_ITEMEXPANDINGA, TVN_ITEMEXPANDEDA, TVN_SELCHANGINGA
            // action 1000, TVN_SELCHANGEDA, NM_SETFOCUS".)
            if item != 0 && flags & 0x10 != 0 {
                expand(ctx, memory, hwnd, item, 3);
            }
            user::set_focus(ctx, memory, hwnd);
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
            // A tree without a selection selects its first visible item
            // as it takes the focus, the action 0x1000, before
            // NM_SETFOCUS (#2305; tv2305, "expand", a click on r8's
            // button in a tree without the focus: "TVN_SELCHANGINGA
            // action 1000 old 0 ... new r2", "TVN_SELCHANGEDA action
            // 1000", "NM_SETFOCUS", in both versions).
            if msg == user::WM_SETFOCUS {
                let first = with_tree(ctx, hwnd, |tree| if tree.selected == 0 { rows(tree).get(tree.top).map(|r| r.0) } else { None });
                if let Some(first) = first {
                    select(ctx, memory, hwnd, first, 0x1000);
                }
            }
            focus::tell_focus(ctx, memory, hwnd, msg == user::WM_SETFOCUS);
            0
        }
        // DLGC_WANTARROWS | DLGC_WANTCHARS (`eraseflag3004.c`, run
        // 52709329470). Not DLGC_WANTALLKEYS: Enter is the dialog's, and
        // presses "Install" on NSIS's components page (#3004).
        user::WM_GETDLGCODE => 0x1 | 0x80,
        // (The parent told of every item, the roots in turn and an
        // item's children before it: tv2222, "destroy tree: notify tree
        // TVN_DELETEITEMA old b ..., old a ..., old c ..."; #2235.)
        user::WM_DESTROY => {
            delete_all(ctx, memory, hwnd, true);
            font::drop_own_font(ctx, hwnd);
            ctx.shared.borrow_mut().gui.ext.get_mut::<crate::win32::comctl32::Controls>().tree_views.remove(&hwnd);
            0
        }
        // WM_SETREDRAW is the tree view's own: its WS_VISIBLE stays, where
        // DefWindowProc's takes it (#2303, vis2303.c `controls`).
        user::WM_SETREDRAW => 0,
        _ => user::def_window_proc(ctx, memory, hwnd, msg, wparam, lparam),
    }
}
