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
    gfx::Rect,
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

const TVIS_SELECTED: u32 = 0x2;
const TVIS_EXPANDED: u32 = 0x20;

const TVS_HASBUTTONS: u32 = 0x1;
const TVS_LINESATROOT: u32 = 0x4;
const TVS_NONEVENHEIGHT: u32 = 0x4000;

const WM_NOTIFY: u32 = 0x4E;
const NM_CLICK: u32 = (-2i32) as u32;
const NM_DBLCLK: u32 = (-3i32) as u32;
const TVN_SELCHANGINGA: u32 = (-401i32) as u32;
const TVN_SELCHANGEDA: u32 = (-402i32) as u32;
const TVN_ITEMEXPANDINGA: u32 = (-405i32) as u32;
const TVN_ITEMEXPANDEDA: u32 = (-406i32) as u32;
const TVN_KEYDOWN: u32 = (-412i32) as u32;

#[derive(Clone, Debug, Default)]
pub struct TreeItem {
    parent: u32,
    children: Vec<u32>,
    text: Vec<u8>,
    image: i32,
    selected_image: i32,
    state: u32,
    lparam: u32,
    /// cChildren: whether it shows a button though it has no children yet.
    has_children: bool,
}

#[derive(Clone, Debug, Default)]
pub struct TreeView {
    items: HashMap<u32, TreeItem>,
    roots: Vec<u32>,
    next: u32,
    selected: u32,
    /// The first visible row.
    top: usize,
    /// Normal and state image lists.
    normal_images: u32,
    state_images: u32,
    indent: i32,
    /// The item height TVM_SETITEMHEIGHT gave; 0 while it follows the
    /// font and the images.
    item_height: i32,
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

fn text_of(memory: &mut dyn GuestMemory, va: u32, wide: bool) -> Vec<u8> {
    if wide {
        unicode::wide_to_ansi(&unicode::read_wstr(memory, va))
    } else {
        crate::win32::read_cstr(memory, va)
    }
}

/// Apply a TVITEM's fields (mask at 0, state 8, state mask 12, text 16,
/// image 24, selected image 28, children 32, lParam 36) to an item.
fn apply_item(memory: &mut dyn GuestMemory, item: &mut TreeItem, va: u32, wide: bool) {
    // TVITEM in the process's layout: mask, hItem, state, stateMask,
    // pszText, cchTextMax, iImage, iSelectedImage, cChildren, lParam.
    let v = View::new(memory, &TVITEM, va);
    let mask = v.get32(memory, 0);
    if mask & TVIF_TEXT != 0 {
        let text = v.get32(memory, 4);
        item.text = if text >= 0x10000 && text != u32::MAX { text_of(memory, text, wide) } else { Vec::new() };
    }
    if mask & TVIF_IMAGE != 0 {
        item.image = v.get32(memory, 6) as i32;
    }
    if mask & TVIF_SELECTEDIMAGE != 0 {
        item.selected_image = v.get32(memory, 7) as i32;
    }
    if mask & TVIF_STATE != 0 {
        let state_mask = v.get32(memory, 3);
        item.state = (item.state & !state_mask) | (v.get32(memory, 2) & state_mask);
    }
    if mask & TVIF_CHILDREN != 0 {
        item.has_children = v.get32(memory, 8) != 0;
    }
    if mask & TVIF_PARAM != 0 {
        item.lparam = v.get32(memory, 9);
    }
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
            let count = item.text.len().min(capacity - 1);
            if wide {
                unicode::write_wide(memory, buffer, &unicode::ansi_to_wide(&item.text[..count]), true);
            } else {
                let _ = memory.write_bytes(buffer, &[&item.text[..count], b"\0"].concat());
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
        v.set(memory, 9, item.lparam);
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

/// Where a row's parts start: (button, state image, image, text).
fn layout(tree: &TreeView, style: u32, depth: i32) -> (i32, i32, i32, i32) {
    let root_offset = if style & TVS_LINESATROOT != 0 { 1 } else { 0 };
    let base = (depth + root_offset) * tree.indent;
    let button = base - tree.indent;
    let mut x = base + 2;
    let state = x;
    if tree.state_images != 0 {
        x += 16;
    }
    let image = x;
    if tree.normal_images != 0 {
        x += 18;
    }
    (button, state, image, x + 2)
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
            write_item(memory, handle, &item, block + offset, false);
        }
    }
    let result = user::send(ctx, memory, parent, WM_NOTIFY, id, block);
    ctx.shared.borrow_mut().heap.free(block);
    result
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
    with_tree(ctx, hwnd, |tree| {
        if let Some(item) = tree.items.get_mut(&old) {
            item.state &= !TVIS_SELECTED;
        }
        if let Some(item) = tree.items.get_mut(&handle) {
            item.state |= TVIS_SELECTED;
        }
        tree.selected = handle;
    });
    notify(ctx, memory, hwnd, TVN_SELCHANGEDA, action, old, handle);
    invalidate(ctx, hwnd);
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
    with_tree(ctx, hwnd, |tree| {
        if let Some(item) = tree.items.get_mut(&handle) {
            item.state ^= TVIS_EXPANDED;
        }
    });
    notify(ctx, memory, hwnd, TVN_ITEMEXPANDEDA, action, 0, handle);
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
}

/// Hit-test a client point: (item, TVHT_* flags).
fn hit_test(ctx: &ApiContext, hwnd: u32, x: i32, y: i32) -> (u32, u32) {
    let style = style(ctx, hwnd);
    let (width, height) = client_size(ctx, hwnd);
    if x < 0 || y < 0 || x >= width || y >= height {
        return (0, 0x1); // TVHT_NOWHERE
    }
    let font = ListFont::of(ctx, hwnd);
    let row_height = item_height(ctx, hwnd);
    with_tree(ctx, hwnd, |tree| {
        let rows = rows(tree);
        let row = (y / row_height) as usize + tree.top;
        let Some(&(handle, depth)) = rows.get(row) else {
            return (0, 0x1);
        };
        let (button, state, image, text) = layout(tree, style, depth);
        let label_end = text + font.width(&tree.items[&handle].text) + 4;
        let flags = if x < button.max(0) {
            0x8 // TVHT_ONITEMINDENT
        } else if x < button + tree.indent && style & TVS_HASBUTTONS != 0 && x < state {
            0x10 // TVHT_ONITEMBUTTON
        } else if tree.state_images != 0 && x >= state && x < state + 16 {
            0x40 // TVHT_ONITEMSTATEICON
        } else if tree.normal_images != 0 && x >= image && x < image + 16 {
            0x2 // TVHT_ONITEMICON
        } else if x >= text && x < label_end {
            0x4 // TVHT_ONITEMLABEL
        } else if x >= label_end {
            0x20 // TVHT_ONITEMRIGHT
        } else {
            0x8
        };
        (handle, flags)
    })
}

/// Show the vertical scroll bar while the rows overflow the window, and
/// keep its range, page and position in step with the first visible row.
fn sync_scroll(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32) {
    let total = with_tree(ctx, hwnd, |tree| rows(tree).len());
    user::show_scroll_bar(ctx, memory, hwnd, 1, total > rows_that_fit(ctx, hwnd));
    let visible = rows_that_fit(ctx, hwnd);
    let top = with_tree(ctx, hwnd, |tree| {
        tree.top = tree.top.min(total.saturating_sub(visible));
        tree.top
    });
    if let Some(w) = ctx.shared.borrow_mut().gui.window_mut(hwnd) {
        w.scroll[1] = (0, total.saturating_sub(1) as i32, top as i32, visible as u32);
    }
}

/// Scroll so that `top` is the first visible row.
fn scroll_to(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, top: i64) {
    with_tree(ctx, hwnd, |tree| tree.top = top.max(0) as usize);
    sync_scroll(ctx, memory, hwnd);
    invalidate(ctx, hwnd);
}

/// The state image an item shows: state image n is image n of the state
/// list, and 0 is none (so state lists keep a blank image 0, as NSIS's
/// component check boxes do; list views count from 1 instead).
fn state_image(state: u32) -> Option<i32> {
    let index = (state >> 12) & 0xF;
    (index > 0).then_some(index as i32)
}

fn paint(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32) {
    sync_scroll(ctx, memory, hwnd);
    let ps = user::scratch(ctx, 80);
    let hdc = user::begin_paint(ctx, memory, hwnd, ps);
    let tree = with_tree(ctx, hwnd, |tree| tree.clone());
    let style = style(ctx, hwnd);
    let (width, height) = client_size(ctx, hwnd);
    let focused = ctx.shared.borrow().gui.focus_hwnd == hwnd;
    let rows = rows(&tree);
    let row_height = item_height(ctx, hwnd);
    let visible = (height / row_height).max(1) as usize;
    let font = ListFont::of(ctx, hwnd);
    let image_top = |list: u32| {
        let height = ctx.shared.borrow().ext.get::<crate::win32::commctrl::ImageLists>().get(&list).map_or(16, |l| l.height);
        (row_height - height) / 2
    };
    let (state_top, image_top) = (image_top(tree.state_images), image_top(tree.normal_images));
    let mut images = Vec::new();
    let mut texts = Vec::new();
    {
        let mut shared = ctx.shared.borrow_mut();
        user::with_painter(&mut shared, hwnd, true, |p| {
            p.fill(Rect::new(0, 0, width, height), sys_color(5));
            for (row, &(handle, depth)) in rows.iter().enumerate().skip(tree.top).take(visible) {
                let item = &tree.items[&handle];
                let y = (row - tree.top) as i32 * row_height;
                let (button, state, image, text) = layout(&tree, style, depth);
                let has_children = item.has_children || !item.children.is_empty();
                if style & TVS_HASBUTTONS != 0 && has_children && button >= 0 {
                    let boxed = Rect::sized(button + tree.indent / 2 - 4, y + (row_height - 8) / 2, 9, 9);
                    p.fill(boxed, 0xFFFFFF);
                    p.hline(boxed.left, boxed.right - 1, boxed.top, 0x808080);
                    p.hline(boxed.left, boxed.right - 1, boxed.bottom - 1, 0x808080);
                    p.vline(boxed.left, boxed.top, boxed.bottom - 1, 0x808080);
                    p.vline(boxed.right - 1, boxed.top, boxed.bottom - 1, 0x808080);
                    p.hline(boxed.left + 2, boxed.right - 2, boxed.top + 4, 0x000000);
                    if item.state & TVIS_EXPANDED == 0 {
                        p.vline(boxed.left + 4, boxed.top + 2, boxed.bottom - 2, 0x000000);
                    }
                }
                if let (true, Some(index)) = (tree.state_images != 0, state_image(item.state)) {
                    images.push((tree.state_images, index, state, y + state_top));
                }
                if tree.normal_images != 0 {
                    let index = if item.state & TVIS_SELECTED != 0 { item.selected_image } else { item.image };
                    images.push((tree.normal_images, index, image, y + image_top));
                }
                let label = Rect::new(text, y, text + font.width(&item.text) + 4, y + row_height);
                let selected = item.state & TVIS_SELECTED != 0;
                if selected {
                    p.fill(label, if focused { sys_color(13) } else { sys_color(15) });
                }
                // The label, in the tree's font (a TrueType one with its
                // face, #525), after the rest.
                let color = if selected && focused { sys_color(14) } else { sys_color(8) };
                let clip = Rect::new(text, y, width.max(label.right), y + row_height);
                texts.push(ListText { x: text + 2, y: font.text_top(y, row_height), text: item.text.clone(), clip, color });
            }
        });
    }
    draw_texts(ctx, memory, hwnd, hdc, &font, &texts);
    for (list, index, x, y) in images {
        let image = ctx.shared.borrow().ext.get::<crate::win32::commctrl::ImageLists>().get(&list).and_then(|l| l.images.get(index.max(0) as usize).cloned());
        if let Some(image) = image {
            icon::draw_image(ctx, memory, hdc, x, y, &image, None, false);
        }
    }
    user::end_paint(ctx, hwnd, hdc);
    user::free_scratch(ctx, ps);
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
            let parent = if parent == TVI_ROOT { 0 } else { parent };
            item.parent = parent;
            let handle = with_tree(ctx, hwnd, |tree| {
                if parent != 0 && !tree.items.contains_key(&parent) {
                    return 0;
                }
                let handle = tree.next;
                tree.next += 1;
                let text = item.text.clone();
                tree.items.insert(handle, item);
                let siblings = if parent == 0 { tree.roots.clone() } else { tree.items[&parent].children.clone() };
                let position = match after {
                    TVI_FIRST => 0,
                    TVI_LAST => siblings.len(),
                    // Before the first sibling that sorts after it as
                    // lstrcmpW orders them (Windows' order: "a" before
                    // "B", case only where nothing else differs, #700).
                    TVI_SORT => {
                        let key = |t: &[u8]| crate::win32::collate::nls::sort_key(&unicode::ansi_to_wide(t), 0);
                        let new = key(&text);
                        siblings.iter().position(|s| tree.items.get(s).is_some_and(|i| key(&i.text) > new)).unwrap_or(siblings.len())
                    }
                    other => siblings.iter().position(|&s| s == other).map(|i| i + 1).unwrap_or(siblings.len()),
                };
                let list = if parent == 0 { &mut tree.roots } else { &mut tree.items.get_mut(&parent).expect("checked").children };
                list.insert(position.min(list.len()), handle);
                handle
            });
            invalidate(ctx, hwnd);
            handle
        }
        // TVM_DELETEITEM
        0x1101 => {
            with_tree(ctx, hwnd, |tree| {
                if lparam == 0 || lparam == TVI_ROOT {
                    tree.items.clear();
                    tree.roots.clear();
                    tree.selected = 0;
                    tree.top = 0;
                } else {
                    delete(tree, lparam);
                }
            });
            invalidate(ctx, hwnd);
            1
        }
        // TVM_EXPAND
        0x1102 => expand(ctx, memory, hwnd, lparam, wparam),
        // TVM_GETITEMRECT (wParam: text only; lParam: in item, out RECT)
        0x1104 => {
            let handle = memory.read_ptr(lparam).unwrap_or(0) as u32;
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
                let end = text + font.width(&tree.items[&handle].text) + 4;
                Some(if wparam != 0 { (text, y, end, y + row_height) } else { (0, y, width, y + row_height) })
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
            with_tree(ctx, hwnd, |tree| tree.indent = (wparam as i32).max(8));
            invalidate(ctx, hwnd);
            0
        }
        // TVM_GETIMAGELIST, TVM_SETIMAGELIST (TVSIL_NORMAL 0, TVSIL_STATE 2)
        0x1108 => with_tree(ctx, hwnd, |tree| if wparam == 2 { tree.state_images } else { tree.normal_images }),
        0x1109 => {
            let old = with_tree(ctx, hwnd, |tree| {
                let slot = if wparam == 2 { &mut tree.state_images } else { &mut tree.normal_images };
                std::mem::replace(slot, lparam)
            });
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
                invalidate(ctx, hwnd);
            }
            1
        }
        // TVM_GETITEMA/W
        0x110C | 0x113E => {
            let handle = View::new(memory, &TVITEM, lparam).get32(memory, 1);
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
            apply_item(memory, &mut item, lparam, msg == 0x113F);
            with_tree(ctx, hwnd, |tree| tree.items.insert(handle, item));
            invalidate(ctx, hwnd);
            1
        }
        // TVM_GETVISIBLECOUNT
        0x1110 => rows_that_fit(ctx, hwnd) as u32,
        // TVM_HITTEST: TVHITTESTINFO { POINT, flags, item }
        0x1111 => {
            let (x, y) = (rd(memory, lparam) as i32, rd(memory, lparam + 4) as i32);
            let (item, flags) = hit_test(ctx, hwnd, x, y);
            let _ = memory.write_u32(lparam + 8, flags);
            // hItem is pointer-sized, aligned after flags.
            let _ = memory.write_ptr(lparam + if memory.ptr_size() == 8 { 16 } else { 12 }, u64::from(item));
            item
        }
        // TVM_ENSUREVISIBLE
        0x1114 => {
            let visible = rows_that_fit(ctx, hwnd);
            with_tree(ctx, hwnd, |tree| {
                // Expand the parents.
                let mut parent = tree.items.get(&lparam).map(|i| i.parent).unwrap_or(0);
                while parent != 0 {
                    let item = tree.items.get_mut(&parent).expect("parent");
                    item.state |= TVIS_EXPANDED;
                    parent = item.parent;
                }
                if let Some(row) = rows(tree).iter().position(|r| r.0 == lparam) {
                    if row < tree.top {
                        tree.top = row;
                    } else if row >= tree.top + visible {
                        tree.top = row + 1 - visible;
                    }
                }
            });
            invalidate(ctx, hwnd);
            1
        }
        // TVM_SORTCHILDREN
        0x1113 => {
            with_tree(ctx, hwnd, |tree| {
                let mut list = if lparam == 0 || lparam == TVI_ROOT { tree.roots.clone() } else { tree.items.get(&lparam).map(|i| i.children.clone()).unwrap_or_default() };
                list.sort_by_key(|h| tree.items.get(h).map(|i| i.text.to_ascii_lowercase()).unwrap_or_default());
                if lparam == 0 || lparam == TVI_ROOT {
                    tree.roots = list;
                } else if let Some(item) = tree.items.get_mut(&lparam) {
                    item.children = list;
                }
            });
            invalidate(ctx, hwnd);
            1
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
        // TVM_SETBKCOLOR, TVM_SETTEXTCOLOR, TVM_SETTOOLTIPS, ...
        0x111D | 0x111E | 0x1118 | 0x1119 | 0x110F | 0x1116 => 0,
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
            let (item, flags) = hit_test(ctx, hwnd, x, y);
            if item != 0 {
                if flags & 0x10 != 0 || msg == user::WM_LBUTTONDBLCLK {
                    expand(ctx, memory, hwnd, item, 3);
                }
                if flags & (0x2 | 0x4 | 0x40 | 0x20) != 0 {
                    select(ctx, memory, hwnd, item, 1); // TVC_BYMOUSE
                }
            }
            notify(ctx, memory, hwnd, if msg == user::WM_LBUTTONDBLCLK { NM_DBLCLK } else { NM_CLICK }, 0, 0, 0);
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
            let index = rows.iter().position(|r| r.0 == selected);
            let target = match (wparam, index) {
                (0x26, Some(i)) if i > 0 => Some(rows[i - 1].0),
                (0x28, Some(i)) => rows.get(i + 1).map(|r| r.0),
                (0x26 | 0x28, None) => rows.first().map(|r| r.0),
                (0x25, Some(_)) => {
                    expand(ctx, memory, hwnd, selected, 1);
                    None
                }
                (0x27, Some(_)) => {
                    expand(ctx, memory, hwnd, selected, 2);
                    None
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
        let texts: Vec<Vec<u8>> = tree.roots.iter().map(|r| tree.items[r].text.clone()).collect();
        let expected: [&[u8]; 7] = [b"_x", b"a", b"A", b"B", b"\xC9cole", b"egg", b"zebra"];
        assert_eq!(texts, expected.map(<[u8]>::to_vec));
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
        assert_eq!(hit_test(&ctx, hwnd, right - 2, 5), (item, 0x4), "TVHT_ONITEMLABEL");
        assert_eq!(hit_test(&ctx, hwnd, right + 1, 5), (item, 0x20), "TVHT_ONITEMRIGHT");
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
        assert_eq!(hit_test(&ctx, hwnd, 30, 35).0, second);
        assert_eq!(treeview_proc(&ctx, &mut memory, hwnd, 0x1110, 0, 0), 100 / 30);
        // -1: the font's again.
        assert_eq!(treeview_proc(&ctx, &mut memory, hwnd, 0x111B, u32::MAX, 0), 30);
        assert_eq!(height(&mut memory), 22);
    }
}
