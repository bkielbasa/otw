//! The list view's tile view (LV_VIEW_TILE, comctl32 version 6 alone;
//! #2407) and what LVM_SETVIEW and LVM_GETVIEW answer (#2433): the view's
//! state, LVM_SETTILEVIEWINFO, LVM_GETTILEVIEWINFO, LVM_SETTILEINFO and
//! LVM_GETTILEINFO, a tile's size and parts, and the lines of text
//! beside its image.
//!
//! Windows Server 2025 and 2022, x64 and x86 the same
//! (`scripts/windows-oracle/lv2407.c`, run 51943553046,
//! `testdata/lv2407*-windows.txt`, replayed by
//! `comctl32::tests::list_2407_tile`).
//!
//! The tiles are laid out as large icons are (`IconLayout`, which keeps
//! a `TileLayout` while the list is in tiles): each item at a place of
//! its own, 2,1 in a cell of the tile's size, arranged, scrolled and
//! walked by the keys as the large icons are. `view_of` answers
//! LVS_ICON for a list in tiles.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::win32::gfx::Rect;

/// LVM_SETVIEW's tiles.
pub(super) const LV_VIEW_TILE: u32 = 4;
const LVTVIF_FIXEDWIDTH: u32 = 1;
const LVTVIF_FIXEDHEIGHT: u32 = 2;
const LVTVIM_TILESIZE: u32 = 1;
const LVTVIM_COLUMNS: u32 = 2;
const LVTVIM_LABELMARGIN: u32 = 4;
/// LVITEM's mask for cColumns and puColumns.
pub(super) const LVIF_COLUMNS: u32 = 0x200;
/// sizeof(LVTILEVIEWINFO): cbSize, dwMask, dwFlags, sizeTile, cLines,
/// rcLabelMargin.
const TILE_VIEW_INFO: u32 = 40;

/// What the list keeps of its tiles: whether it is in them, and
/// LVM_SETTILEVIEWINFO's flags, size, lines and label margin (left, top,
/// right, bottom). As made: no flags, one line, no margin.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct TileState {
    pub(super) on: bool,
    flags: u32,
    size: (i32, i32),
    lines: i32,
    margin: [i32; 4],
    /// The items' lines as last broken (`tile_blocks`), and what they
    /// were broken for: the font, the room and the items' count.
    blocks: Option<((u32, i32, usize), Vec<TileBlock>)>,
    /// LVM_GETITEMSPACING(TRUE)'s answer in tiles, as it was when
    /// LVM_SETVIEW made the view tiles (`tile_small_answer`).
    small: Option<(i32, i32)>,
}

impl Default for TileState {
    fn default() -> Self {
        Self { on: false, flags: 0, size: (0, 0), lines: 1, margin: [0; 4], blocks: None, small: None }
    }
}

/// A tile's lines of text: each line and whether it is a subitem's
/// (drawn grey), and the widest of them.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct TileBlock {
    pub(super) lines: Vec<(Vec<u16>, bool)>,
    pub(super) width: i32,
}

/// The tiles of a layout: their size, the label margin, a line's height
/// and each item's lines.
#[derive(Clone, Debug)]
pub(super) struct TileLayout {
    pub(super) size: (i32, i32),
    margin: [i32; 4],
    line: i32,
    blocks: Vec<TileBlock>,
}

/// Whether the list is in tiles.
pub(super) fn tile_on(ctx: &ApiContext, hwnd: u32) -> bool {
    with_list(ctx, hwnd, |list| list.tile.on)
}

/// The view the items are laid out in, for a change of it
/// (`note_view`): `view_of`, but LV_VIEW_TILE in tiles.
pub(super) fn laid_view(ctx: &ApiContext, hwnd: u32) -> u32 {
    if tile_on(ctx, hwnd) { LV_VIEW_TILE } else { view_of(ctx, hwnd) }
}

/// LVM_SETVIEW. Version 6 answers 1 for the views 0 to 4 and -1 for any
/// other, which changes nothing; the style's bits stay as they are
/// ("LVM_SETVIEW 4 -> 1: LVM_GETVIEW 4 style 0", "LVM_SETVIEW 5 -> -1:
/// LVM_GETVIEW 4", and 7 and -1 the same). Version 5 knows no such
/// message: it answers 0 for every view and stays in the view of its
/// style (#2433: "LVM_SETVIEW 1 -> 0: LVM_GETVIEW 0 style 0; item 1 88 0
/// 136 55" for each of the nine).
pub(super) fn set_view(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, view: u32) -> u32 {
    if !ctx.shared.borrow().uxtheme.themed {
        return 0;
    }
    if view > LV_VIEW_TILE {
        return u32::MAX;
    }
    let tile = view == LV_VIEW_TILE;
    let kept = if tile { LVS_ICON } else { view };
    with_list(ctx, hwnd, |list| {
        if list.view != Some(kept) || list.tile.on != tile {
            list.scrolled = 0;
            list.scrolled_across = 0;
        }
        // (Tiles' view rectangle is taken anew, and their bar put where
        // the origin is in it: "LVM_SETVIEW 1" then 4, "origin 0 0 ...
        // pos 1" of a view from -1.)
        if tile && !list.tile.on {
            list.view_rect = None;
        }
        list.view = Some(kept);
        list.tile.on = tile;
    });
    if tile {
        let small = tile_small_now(ctx, hwnd, &ListFont::of(ctx, hwnd));
        with_list(ctx, hwnd, |list| list.tile.small = Some(small));
    }
    if kept == LVS_REPORT {
        ensure_header(ctx, memory, hwnd);
    }
    layout_header(ctx, memory, hwnd);
    invalidate_control(ctx, hwnd);
    1
}

/// LVM_GETVIEW: version 6's view, 4 in tiles; version 5 answers 0 in
/// every view (#2433: "create views style 1: LVM_GETVIEW 0").
pub(super) fn get_view(ctx: &ApiContext, hwnd: u32) -> u32 {
    match () {
        _ if !ctx.shared.borrow().uxtheme.themed => 0,
        _ if tile_on(ctx, hwnd) => LV_VIEW_TILE,
        _ => view_of(ctx, hwnd),
    }
}

/// WM_STYLECHANGED of the window's style (`at`: its STYLESTRUCT) whose
/// view bits are others than before: the view is the style's again,
/// whatever LVM_SETVIEW set ("LVM_SETVIEW 4, the style LVS_LIST:
/// LVM_GETVIEW 3 style 3", "in tiles, the style LVS_REPORT: LVM_GETVIEW
/// 1"). Whether that made it a report.
pub(super) fn style_changed(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, msg: u32, which: u32, at: u64) -> bool {
    if msg != 0x007D || which != -16i32 as u32 {
        return false;
    }
    // (A style that makes it a report gives it its header, as
    // LVM_SETVIEW does: "the style LVS_REPORT: ... item 1 0 43 240 62",
    // the rows under one.)
    if list_style(ctx, hwnd) & 3 == LVS_REPORT {
        ensure_header(ctx, memory, hwnd);
    }
    if at == 0 {
        return false;
    }
    let (old, new) = (memory.read_u32_at(at).unwrap_or(0), memory.read_u32_at(at + 4).unwrap_or(0));
    if (old ^ new) & 3 != 0 {
        with_list(ctx, hwnd, |list| {
            list.view = None;
            list.tile.on = false;
        });
    }
    (old ^ new) & 3 != 0 && new & 3 == LVS_REPORT
}

/// LVM_SETTILEVIEWINFO(0, LVTILEVIEWINFO*). Version 6 answers 1, in any
/// view, and 0 for a cbSize of 0 ("LVM_SETTILEVIEWINFO cbSize 0 -> 0",
/// nothing changed; other sizes than the structure's were not measured
/// and are refused here); version 5 answers 0. LVTVIM_TILESIZE takes the
/// flags, and of the size what they fix (LVTVIF_FIXEDWIDTH,
/// LVTVIF_FIXEDHEIGHT; neither: the list's own size again; "fixed
/// height 70" after "fixed width 150": "flags 2 size 260 70"); the flags
/// without the mask are ignored ("flags without the mask": "flags 3 size
/// 60 20" as before). LVTVIM_COLUMNS takes the lines, LVTVIM_LABELMARGIN
/// the margin.
///
/// The items stay where they are, though the tiles are another size
/// (they overlap until LVM_ARRANGE: "tiles two lines", places 37 apart
/// under tiles of 49), with LVS_AUTOARRANGE too ("grid-150-auto"), until
/// something else arranges them.
pub(super) fn set_tile_view_info(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, at: u64) -> u32 {
    if !ctx.shared.borrow().uxtheme.themed || at == 0 {
        return 0;
    }
    let field = |memory: &mut dyn GuestMemory, index: u64| memory.read_u32_at(at + 4 * index).unwrap_or(0);
    if field(memory, 0) < TILE_VIEW_INFO {
        return 0;
    }
    let (mask, flags) = (field(memory, 1), field(memory, 2));
    let values: Vec<i32> = (3..10).map(|index| field(memory, index) as i32).collect();
    if tile_on(ctx, hwnd) {
        hold_tiles(ctx, hwnd);
    }
    with_list(ctx, hwnd, |list| {
        let tile = &mut list.tile;
        if mask & LVTVIM_TILESIZE != 0 {
            tile.flags = flags & (LVTVIF_FIXEDWIDTH | LVTVIF_FIXEDHEIGHT);
            if flags & LVTVIF_FIXEDWIDTH != 0 {
                tile.size.0 = values[0];
            }
            if flags & LVTVIF_FIXEDHEIGHT != 0 {
                tile.size.1 = values[1];
            }
        }
        if mask & LVTVIM_COLUMNS != 0 {
            tile.lines = values[2].max(0);
        }
        if mask & LVTVIM_LABELMARGIN != 0 {
            tile.margin = [values[3], values[4], values[5], values[6]];
        }
        tile.blocks = None;
    });
    invalidate_control(ctx, hwnd);
    1
}

/// The tiles stay where they are though their size changes
/// (`set_tile_view_info`): the items take their places now, and under
/// LVS_AUTOARRANGE are held there (`hold_arrangement`).
fn hold_tiles(ctx: &ApiContext, hwnd: u32) {
    settle_icons(ctx, hwnd);
    if list_style(ctx, hwnd) & LVS_AUTOARRANGE != 0 {
        let window = ctx.shared.borrow().gui.window(hwnd).map(|w| (w.width, w.height));
        with_list(ctx, hwnd, |list| (list.arrangement_held, list.held_window) = (Some(LVS_ICON), window));
    }
}

/// LVM_GETTILEVIEWINFO(0, LVTILEVIEWINFO*): the flags, the tiles' size
/// as it is now (the list's own where it is not fixed, `tile_size`), the
/// lines and the label margin, each where the mask asks; 1. Version 5
/// answers 0 and writes nothing ("tile info -> 0 flags 99 size -9 -9").
pub(super) fn get_tile_view_info(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, at: u64) -> u32 {
    if !ctx.shared.borrow().uxtheme.themed || at == 0 {
        return 0;
    }
    let mask = memory.read_u32_at(at + 4).unwrap_or(0);
    let font = ListFont::of(ctx, hwnd);
    let size = tile_size(ctx, hwnd, &font);
    let (flags, lines, margin) = with_list(ctx, hwnd, |list| (list.tile.flags, list.tile.lines, list.tile.margin));
    let mut put = |index: u64, value: i32| {
        let _ = memory.write_u32_at(at + 4 * index, value as u32);
    };
    put(2, flags as i32);
    if mask & LVTVIM_TILESIZE != 0 {
        put(3, size.0);
        put(4, size.1);
    }
    if mask & LVTVIM_COLUMNS != 0 {
        put(5, lines);
    }
    if mask & LVTVIM_LABELMARGIN != 0 {
        for (index, value) in margin.into_iter().enumerate() {
            put(6 + index as u64, value);
        }
    }
    1
}

/// The large images a tile shows: the large image list's size, or the
/// room the list keeps of one (`kept_large_images`); the small images
/// count for nothing in tiles ("tile-small-only": tiles of 228 x 34 as
/// with no images at all). A list in the small icon, list or report
/// view answers a tile's size with its small images instead ("views",
/// in the report view with images of 32 and 16: "tile info -> 1 flags 0
/// size 244 49").
fn tile_images(ctx: &ApiContext, hwnd: u32) -> Option<(i32, i32)> {
    if view_of(ctx, hwnd) != LVS_ICON {
        return small_room(ctx, hwnd);
    }
    let (large, room) = with_list(ctx, hwnd, |list| (list.images[0], list.image_rooms[0]));
    super::listview_cells::kept_large_images(list_image(ctx, large, -1).0, room)
}

/// A tile's size: what LVM_SETTILEVIEWINFO fixed of it, else the list's
/// own. Its own width is the large images, 36 of the font's average
/// characters and 12, and the label margin's left and right: 228 in
/// Segoe UI 9 with no images, 260 with images of 32, 276 of 48, 324 of
/// 96, 408 in Tahoma of 24 pixels, 266 with a margin of 4 and 2. Its
/// own height is the higher of the images and 4, and of a line for the
/// label and each of the lines, 4 and the margin's top and bottom: with
/// images of 32, 36 for no line or one, 49 for two, 64 for three, 53 for
/// two and a margin of 3 and 1; 34 for one line and 19 for none with no
/// images; 52 with images of 48, 100 with 96 and the margin. Both follow
/// the font and the images at once ("a font of 24 pixels": 446 x 95).
pub(super) fn tile_size(ctx: &ApiContext, hwnd: u32, font: &ListFont) -> (i32, i32) {
    let (iw, ih) = tile_images(ctx, hwnd).unwrap_or((0, 0));
    let (flags, fixed, lines, margin) = with_list(ctx, hwnd, |list| (list.tile.flags, list.tile.size, list.tile.lines, list.tile.margin));
    let average = font.column_base(true).unwrap_or(LIST_COLUMN) / 16;
    let width = iw + 36 * average + 12 + margin[0] + margin[2];
    let height = (ih + 4).max((lines + 1) * font.text_height() + 4 + margin[1] + margin[3]);
    (if flags & LVTVIF_FIXEDWIDTH != 0 { fixed.0 } else { width }, if flags & LVTVIF_FIXEDHEIGHT != 0 { fixed.1 } else { height })
}

/// LVM_GETITEMSPACING(TRUE) in tiles: 24 of the font's characters as the
/// list last counted them (`ListView::column_base`) and the large
/// images wide, the higher of the font and the large images and 1 high
/// ("small 144 16" with no images, 176 x 33 with images of 32, 192 x 49
/// of 48, 240 x 97 of 96). Only Segoe UI 9's 144 was measured: 24
/// characters is how it is read. It is what it was when LVM_SETVIEW
/// made the view tiles: images given and a font set after that leave it
/// ("late": "small 144 16" still with images of 48; "a font of 24
/// pixels": 176 x 33 still).
pub(super) fn tile_small_answer(ctx: &ApiContext, hwnd: u32, font: &ListFont) -> (i32, i32) {
    with_list(ctx, hwnd, |list| list.tile.small).unwrap_or_else(|| tile_small_now(ctx, hwnd, font))
}

fn tile_small_now(ctx: &ApiContext, hwnd: u32, font: &ListFont) -> (i32, i32) {
    let (iw, ih) = tile_images(ctx, hwnd).unwrap_or((0, 0));
    let base = with_list(ctx, hwnd, |list| list.column_base).unwrap_or(LIST_COLUMN);
    (base * 3 / 2 + iw, font.text_height().max(ih) + 1)
}

/// The room a tile's lines of text have: the tile less its 4, its icon
/// rectangle (the images and 6) and the margin's left and right ("item 1
/// a long type", a subitem cut at 260 from 42 in a label 38..262 with a
/// margin of 4 and 2).
fn text_room(size: (i32, i32), images: Option<(i32, i32)>, margin: [i32; 4]) -> i32 {
    (size.0 - 4 - (images.map_or(0, |i| i.0) + 6) - margin[0] - margin[2]).max(0)
}

/// Each item's lines in tiles `size` (`TileBlock`), kept while the
/// font, the room and the items' count are the same and no text, tile
/// info or image list changes (`forget_blocks`).
///
/// An item shows its label, then the subitems LVM_SETTILEINFO named, as
/// many lines in all as the tile view's lines and one. A label wider
/// than the room breaks at a word onto a second line where there is one
/// ("item 1 a long name": "A very long name for a tile that goes on" and
/// "and on", then one subitem of the two).
///
/// An item is measured when it is first laid out after its text or its
/// columns were set, with the lines and the label margin the tile view
/// has then, and that stays when LVM_SETTILEVIEWINFO sets others:
/// * its lines are as many as the lines then and one ("picture two
///   lines": the label and one subitem still, as under one line; the
///   item given a new text shows three);
/// * its lines together (`TileBlock::width`) are as wide as the widest
///   of them and the margin's left and right then, at most the label,
///   and each line is cut with an ellipsis to that less the margin as it
///   is now. Items measured with no margin, "Alpha" over "Type 0" 34
///   wide, are drawn under a margin of 4 and 2 in 28 from 4 right of the
///   label's left ("picture label margin": ink from 42 to 70 of a label
///   from 38, where it was 38 to 72); item 1 given its long texts under
///   that margin is 224 wide, the label's width, and its subitem of 218
///   is drawn whole from 42 to 260.
///
/// Subitems with no text take no line (not measured). Texts the parent
/// keeps count as empty.
fn tile_blocks(ctx: &ApiContext, hwnd: u32, font: &ListFont, size: (i32, i32), images: Option<(i32, i32)>) -> Vec<TileBlock> {
    let (lines, margin, count) = with_list(ctx, hwnd, |list| (list.tile.lines, list.tile.margin, list.items.len()));
    let room = text_room(size, images, margin);
    let key = (font.handle(), room, count);
    if let Some(blocks) = with_list(ctx, hwnd, |list| list.tile.blocks.as_ref().filter(|kept| kept.0 == key).map(|kept| kept.1.clone())) {
        return blocks;
    }
    let items: Vec<(Vec<Vec<u16>>, Vec<u32>, (i32, i32))> = with_list(ctx, hwnd, |list| {
        list.items.kept.iter_mut().map(|item| (item.texts.clone(), item.columns.clone(), *item.tile_lines.get_or_insert((lines, margin[0] + margin[2])))).collect()
    });
    let width = |piece: &[u16]| if piece.is_empty() { 0 } else { font.line_width(piece) };
    let space = u16::from(b' ');
    let blocks: Vec<TileBlock> = items
        .iter()
        .map(|(texts, columns, (lines, padded))| {
            let most = (*lines + 1).max(1) as usize;
            let label = texts.first().cloned().unwrap_or_default();
            let mut block = Vec::new();
            if width(&label) > room && most > 1 {
                let mut broken = word_lines(&width, &label, room);
                let rest = if broken.len() > 1 { broken.split_off(1).join(&space) } else { Vec::new() };
                block.push((broken.concat(), false));
                if !rest.is_empty() {
                    block.push((rest, false));
                }
            } else {
                block.push((label, false));
            }
            for &column in columns {
                let text = texts.get(column as usize).filter(|text| column != 0 && !text.is_empty());
                if let (Some(text), true) = (text, block.len() < most) {
                    block.push((text.clone(), true));
                }
            }
            // (The lines' own width and the margin they were measured
            // under, no wider than the label; each line cut to that
            // less the margin's left and right as they are now.)
            let wide = (block.iter().map(|(line, _)| width(line)).max().unwrap_or(0) + padded).min(room + margin[0] + margin[2]);
            let within = (wide - margin[0] - margin[2]).max(0);
            let lines = block.into_iter().map(|(line, sub)| (font.fit(&line, within), sub)).collect();
            TileBlock { lines, width: wide }
        })
        .collect();
    with_list(ctx, hwnd, |list| list.tile.blocks = Some((key, blocks.clone())));
    blocks
}

/// The items' lines are broken again when next asked for: after a
/// message that may change a text, the items, the images or the font
/// (`widths_after`'s).
pub(super) fn forget_blocks(ctx: &ApiContext, hwnd: u32, msg: u32) {
    if matches!(msg, 0x1006 | 0x104C | 0x102E | 0x1074 | 0x1007 | 0x104D | 0x1008 | 0x1009 | 0x1003 | 0x108E | 0x0030 | 0x102F | 0x1030 | 0x1051 | 0x007D | 0x10A4) {
        with_list(ctx, hwnd, |list| list.tile.blocks = None);
    }
}

/// Large images given or taken away in tiles: the items take new places
/// in the tiles of the new size, in their order ("late": twelve items
/// two to a row of 228 go one to a row of 276, 52 apart, as images of 48
/// are given).
pub(super) fn images_given(ctx: &ApiContext, hwnd: u32, which: u32) {
    if which != 0 || !tile_on(ctx, hwnd) {
        return;
    }
    with_list(ctx, hwnd, |list| {
        list.free_slot = 0;
        list.items.kept.iter_mut().for_each(|item| item.place = None);
    });
}

/// LVM_ARRANGE in tiles: the view rectangle is taken again though no
/// item moved, so the origin goes to the left of a view that fits
/// ("late", twelve tiles already in their order and the bar down:
/// "origin 0 -1", bounds from 2, to "origin 2 -1", bounds from 0).
pub(super) fn tiles_arranged(ctx: &ApiContext, hwnd: u32) {
    with_list(ctx, hwnd, |list| {
        if list.tile.on {
            list.view_rect = None;
        }
    });
}

/// LVM_SETTILEINFO(0, LVTILEINFO*): the subitems an item shows under its
/// label, in their order; 1, or 0 for no such item ("item 12 columns 2
/// -> 0" of twelve) and in version 5.
pub(super) fn set_tile_info(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, at: u64) -> u32 {
    if !ctx.shared.borrow().uxtheme.themed || at == 0 {
        return 0;
    }
    let index = memory.read_u32_at(at + 4).unwrap_or(0) as usize;
    let count = memory.read_u32_at(at + 8).unwrap_or(0);
    let from = if memory.ptr_size() == 8 { memory.read_u64_at(at + 16).unwrap_or(0) } else { u64::from(memory.read_u32_at(at + 12).unwrap_or(0)) };
    set_columns(ctx, memory, hwnd, index, count, from)
}

/// An item's columns set (`set_tile_info`; LVM_SETITEM's LVIF_COLUMNS):
/// `count` subitems read from `from`.
pub(super) fn set_columns(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, index: usize, count: u32, from: u64) -> u32 {
    let columns: Vec<u32> = (0..u64::from(count.min(64))).map(|n| if from == 0 { 0 } else { memory.read_u32_at(from + 4 * n).unwrap_or(0) }).collect();
    let set = with_list(ctx, hwnd, |list| {
        list.tile.blocks = None;
        list.items.kept_mut(index).map(|item| {
            item.columns = columns;
            item.tile_lines = None;
        })
    });
    invalidate_control(ctx, hwnd);
    u32::from(set.is_some())
}

/// LVM_SETITEM's LVIF_COLUMNS: the LVITEM's cColumns and puColumns.
pub(super) fn set_item_columns(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, at: u64, index: usize) {
    if ctx.shared.borrow().uxtheme.themed && lvi_at(memory, at, 0) & LVIF_COLUMNS != 0 {
        let from = crate::win32::x64::View::new_at(memory, &crate::win32::x64::LVITEM, at).get(memory, 12);
        let count = lvi_at(memory, at, 11);
        set_columns(ctx, memory, hwnd, index, count, from);
    }
}

/// An item's columns given back: their count, and the subitems into the
/// program's array `to` of `room`, as many as it holds.
fn put_columns(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, index: usize, room: u32, to: u64) -> Option<u32> {
    let columns = with_list(ctx, hwnd, |list| list.items.get(index).map(|item| item.columns))?;
    for (n, column) in columns.iter().take(room as usize).enumerate() {
        if to != 0 {
            let _ = memory.write_u32_at(to + 4 * n as u64, *column);
        }
    }
    Some(columns.len() as u32)
}

/// LVM_GETTILEINFO(0, LVTILEINFO*): the item's columns into puColumns
/// and their count into cColumns ("columns 2: 1 2 99" of an array of
/// eight, "columns 0" for none); 1 always in version 6, and nothing
/// written for no such item ("item 12 ...: LVM_GETTILEINFO -> 1 columns
/// 8: 99 99 99"); version 5 answers 0.
pub(super) fn get_tile_info(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, at: u64) -> u32 {
    if !ctx.shared.borrow().uxtheme.themed || at == 0 {
        return 0;
    }
    let index = memory.read_u32_at(at + 4).unwrap_or(0) as usize;
    let room = memory.read_u32_at(at + 8).unwrap_or(0);
    let to = if memory.ptr_size() == 8 { memory.read_u64_at(at + 16).unwrap_or(0) } else { u64::from(memory.read_u32_at(at + 12).unwrap_or(0)) };
    if let Some(count) = put_columns(ctx, memory, hwnd, index, room, to) {
        let _ = memory.write_u32_at(at + 8, count);
    }
    1
}

/// LVM_GETITEM's LVIF_COLUMNS: cColumns and puColumns as LVM_GETTILEINFO
/// gives them ("LVM_GETITEM LVIF_COLUMNS -> 1 columns 2: 1 2 99").
/// Version 5 leaves both ("-> 1 columns 8: 99 99 99").
pub(super) fn get_item_columns(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, at: u64, index: usize) {
    if ctx.shared.borrow().uxtheme.themed && lvi_at(memory, at, 0) & LVIF_COLUMNS != 0 {
        let to = crate::win32::x64::View::new_at(memory, &crate::win32::x64::LVITEM, at).get(memory, 12);
        let room = lvi_at(memory, at, 11);
        if let Some(count) = put_columns(ctx, memory, hwnd, index, room, to) {
            set_lvi_at(memory, at, 11, count);
        }
    }
}

impl TileLayout {
    /// The tiles of the list as it is now, for a layout of large icons
    /// (`IconLayout::of`); None for a list that is not in tiles.
    pub(super) fn of(ctx: &ApiContext, hwnd: u32, font: &ListFont) -> Option<(Self, Option<(i32, i32)>)> {
        if !tile_on(ctx, hwnd) {
            return None;
        }
        let images = tile_images(ctx, hwnd);
        let size = tile_size(ctx, hwnd, font);
        let margin = with_list(ctx, hwnd, |list| list.tile.margin);
        let blocks = tile_blocks(ctx, hwnd, font, size, images);
        Some((Self { size, margin, line: font.text_height(), blocks }, images))
    }

    /// An item's place in its cell `at`: 2 right of it and 1 under
    /// ("places: 2,1 262,1 2,37 262,37" in tiles of 260 x 36).
    pub(super) fn point_in(at: Rect) -> (i32, i32) {
        (at.left + 2, at.top + 1)
    }

    /// The cell of an item at `point`.
    pub(super) fn cell_at(&self, point: (i32, i32)) -> Rect {
        Rect::sized(point.0 - 2, point.1 - 1, self.size.0, self.size.1)
    }

    /// Item `index`'s parts at its place `point`, with images `images`:
    /// the bounds from the place, 4 narrower and 2 lower than the tile;
    /// the icon rectangle the images and 6 wide (6 with none) and as
    /// high; the label the rest, whatever the margin; the selection the
    /// bounds ("item 0 at 2,1 bounds 2 2 258 36 icon 2 2 40 36 label 40
    /// 2 258 36 select 2 2 258 36" of a tile of 260 x 36 at the origin
    /// 0,-1). What a hit test finds the label at (`text`): from the
    /// label's left as wide as the lines (`TileBlock::width`), the whole
    /// height, with a margin too ("hits item 0": rows 1 to 47, "0-37 2/0
    /// 38-71 4/0 72-259 1/-1", and the same under a margin of 4 3 2 1;
    /// "item 1 a long type", the label's width: "38-261 4/1").
    pub(super) fn item_at(&self, index: usize, point: (i32, i32), images: Option<(i32, i32)>) -> ItemRects {
        let bounds = Rect::new(point.0, point.1, point.0 + (self.size.0 - 4).max(0), point.1 + (self.size.1 - 2).max(0));
        let icon = Rect::new(bounds.left, bounds.top, bounds.left + images.map_or(0, |i| i.0) + 6, bounds.bottom);
        let label = Rect::new(icon.right, bounds.top, bounds.right.max(icon.right), bounds.bottom);
        let wide = self.blocks.get(index).map_or(0, |block| block.width);
        let text = Rect::new(label.left, label.top, label.left + wide, label.bottom);
        ItemRects { bounds, icon, label, select: bounds, state: None, text }
    }

    /// Where an item's image is drawn: 2 right of its bounds, in the
    /// middle of their height ("drawn item 1 in 0 48 258 99: g 2 57 34
    /// 89" of bounds 0 50 256 97).
    pub(super) fn image_at(rects: &ItemRects, images: Option<(i32, i32)>) -> (i32, i32) {
        (rects.bounds.left + 2, rects.bounds.top + (rects.bounds.height() - images.map_or(0, |i| i.1)) / 2)
    }

    /// The rectangle of item `index`'s lines of text in its parts
    /// `rects`: from the label's left, as wide as the lines less the
    /// margin's right, the lines high, in the middle of the bounds'
    /// height and the margin's top lower, no lower than the margin's
    /// bottom and 1 above the bounds' bottom. The focus rectangle is
    /// drawn round it ("picture two lines arranged item 1 focused": 38
    /// 58 72 88 of bounds 0 50 256 97; under a margin of 4 3 2 1 "label
    /// margin": 38 67 70 97 of bounds 0 54 262 105, and "long texts",
    /// three lines: 38 58 260 103).
    pub(super) fn block_rect(&self, index: usize, rects: &ItemRects) -> Rect {
        let block = self.blocks.get(index);
        let high = block.map_or(1, |block| block.lines.len() as i32) * self.line;
        let wide = (block.map_or(0, |block| block.width) - self.margin[2]).max(0);
        let lowest = rects.bounds.bottom - self.margin[3] - 1 - high;
        let top = (rects.bounds.top + (rects.bounds.height() - high) / 2 + self.margin[1]).min(lowest.max(rects.bounds.top));
        Rect::new(rects.label.left, top, rects.label.left + wide, top + high)
    }

    /// What a selected item's highlight fills: its image and its lines
    /// of text together ("item 1 selected": H 2 57 72 89, the image 2 57
    /// 34 89 and the lines 38 58 72 88).
    pub(super) fn highlight(&self, index: usize, rects: &ItemRects, images: Option<(i32, i32)>) -> Rect {
        let block = self.block_rect(index, rects);
        match images {
            Some((width, height)) => {
                let (x, y) = Self::image_at(rects, images);
                block.union(&Rect::sized(x, y, width, height))
            }
            None => block,
        }
    }

    /// Item `index`'s lines as they are drawn: each a line lower than
    /// the one before from the top of `block_rect`, the margin's left
    /// right of the label's left, clipped to the label; the label in
    /// `colour`, the subitems in `grey`.
    pub(super) fn texts(&self, index: usize, rects: &ItemRects, colour: u32, grey: u32) -> Vec<ListText> {
        let at = self.block_rect(index, rects);
        let lines = self.blocks.get(index).map_or(&[][..], |block| &block.lines[..]);
        lines
            .iter()
            .enumerate()
            .map(|(n, (line, sub))| ListText { x: rects.label.left + self.margin[0], y: at.top + n as i32 * self.line, text: line.clone(), clip: rects.label, color: if *sub { grey } else { colour } })
            .collect()
    }
}
