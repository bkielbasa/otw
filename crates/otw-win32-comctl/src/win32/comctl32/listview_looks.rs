//! How a list view draws an item's overlay image (LVIS_OVERLAYMASK), a
//! cut item (LVIS_CUT) and a drop target (LVIS_DROPHILITED) (#2378).
//! Windows measured with `scripts/windows-oracle/lv2378.c` (run
//! 51927488933, Windows Server 2025 and 2022, x64 and x86, comctl32
//! versions 5 and 6: `testdata/lv2378-windows.txt` and
//! `lv2378v6-windows.txt` are Server 2025's, replayed by
//! `tests::list_2378`), in the four views, of states the list keeps and
//! of ones its parent keeps (a callback mask, a list of LVS_OWNERDATA),
//! alike:
//!
//! * The overlay image the state names (INDEXTOOVERLAYMASK(n), the image
//!   ImageList_SetOverlayImage gave overlay n of the view's image list)
//!   is drawn over the item's image as it is, whatever the image under
//!   it is blended with; an overlay without an image draws nothing.
//! * A cut item's image is blended by half with the list's background
//!   (LVM_SETBKCOLOR's, else the window colour), selected or a drop
//!   target or not, with the Explorer theme too.
//! * A drop target is drawn as a selected item of a list with the
//!   focus, with or without the focus: its image blended by half with
//!   the highlight colour and its label (a report's with
//!   LVS_EX_FULLROWSELECT: its row) in the highlight colours; with
//!   version 6's Explorer theme the theme's selection, the image as it
//!   is. A selected item of a list without the focus that shows its
//!   selection (LVS_SHOWSELALWAYS) keeps the button face under its label
//!   as a drop target too, its image blended with the highlight.
//!   Version 6's custom draw stages say CDIS_DROPHILITED, version 5's
//!   do not.
//! * What "blended" is goes by the image list's colours (ILC_COLOR*)
//!   and the version (`Blending`).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

pub(super) const LVIS_CUT: u32 = 0x4;
const LVIS_OVERLAYMASK: u32 = 0xF00;

/// How an image list's images are blended with a colour by a list view
/// (lv2378.c, the lists "kept", "deep", "depth0" to "depth16" and
/// "ddb"; an image of 133557, the window white, the highlight 0078d4):
/// lists of 24 bits (ILC_COLOR24) and of the screen's (ILC_COLORDDB), and
/// version 5's of 32, as a pattern of the image's pixels and the colour's
/// (`Dither`: every other pixel by half, version 6's quarter every other
/// pixel of every other row); version 6's of 32 bits as ImageList_Draw
/// blends them (`Alpha`: 095695 by half, 0e4576 by a quarter, a cut
/// image at half its opacity over what is under it); the lists of fewer
/// colours (ILC_COLOR, 4, 8 and 16 bits) each pixel mixed (`Mix`:
/// 8494a5 of 16 bits cut, 085294 with the highlight).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Blending {
    Dither,
    Mix,
    Alpha,
}

/// [`Blending`] of an image list made with the ILC_* `flags`.
pub(super) fn blending(flags: u32, v6: bool) -> Blending {
    match flags & 0xFE {
        0x18 | 0xFE => Blending::Dither,
        0x20 if v6 => Blending::Alpha,
        0x20 => Blending::Dither,
        _ => Blending::Mix,
    }
}

/// What an item's image is blended with, if anything: `state` its
/// LVIS_* bits, `selected` as custom drawing left it, `focused` the list
/// has the keyboard focus, `background` the list's background colour.
/// A cut item's with the background by half; else none with the
/// Explorer theme; a drop target's and a selected item's of a list with
/// the focus with the highlight by half; a selected item's of version
/// 6's list without the focus, with LVS_SHOWSELALWAYS, by a quarter
/// (#1274, `image_blend`).
#[allow(clippy::too_many_arguments)]
pub(super) fn item_blend(v6: bool, explorer: bool, flags: u32, state: u32, selected: bool, focused: bool, show_always: bool, background: u32) -> Option<ImageBlend> {
    let how = blending(flags, v6);
    let half = |colour: u32| match how {
        Blending::Dither => ImageBlend::Checkered(colour),
        Blending::Mix | Blending::Alpha => ImageBlend::Half(colour),
    };
    if state & LVIS_CUT != 0 {
        return Some(if how == Blending::Alpha { ImageBlend::Faded } else { half(background) });
    }
    let drop = state & LVIS_DROPHILITED != 0;
    match image_blend(v6, explorer, selected || drop, focused || drop, show_always)? {
        ImageBlend::Quarter(colour) if how == Blending::Dither => Some(ImageBlend::Sparse(colour)),
        ImageBlend::Checkered(colour) | ImageBlend::Half(colour) => Some(half(colour)),
        other => Some(other),
    }
}

/// What an item's label is highlighted with: a selected item's as the
/// list shows its selection (`selection`: the highlight with the focus,
/// the button face without it with LVS_SHOWSELALWAYS), else a drop
/// target's the highlight.
pub(super) fn lit_colour(selection: Option<u32>, state: u32) -> Option<u32> {
    selection.or_else(|| (state & LVIS_DROPHILITED != 0).then(|| crate::win32::gdi::sys_color(13)))
}

/// How a report's subitem (not the first column's) is a drop target:
/// the state its cell is highlighted by with LVS_EX_FULLROWSELECT, and
/// whether its text alone is highlighted without it (#2396; Windows
/// Server 2025, `scripts/windows-oracle/lv2398.c` "drop", run
/// 51933430720, both versions). `answered`: LVIS_DROPHILITED of what the
/// parent answered for the subitem itself, under a callback mask that
/// has the bit (`drawn_subitem`).
///
/// * A list that keeps the state draws its subitems plain ("kept-text"
///   row 4: "2-59", the label alone), and with LVS_EX_FULLROWSELECT as
///   the item (#2378).
/// * Under the mask the subitem goes by its own answer: its text is on
///   the highlight colour when the answer says so ("callback-text" row
///   4: "2-59 150-187"; `subitem_drop_rect`) and plain when the parent
///   answers the state for subitem 0 alone ("callback-sub0-text":
///   "2-59"); with LVS_EX_FULLROWSELECT its whole cell
///   ("fullrow-callback-text": "2-230"; "fullrow-callback-sub0-text":
///   "2-150", the first column alone).
pub(super) fn subitem_lit(full_row: bool, item_state: u32, answered: Option<u32>) -> (u32, bool) {
    match answered {
        None => (if full_row { item_state } else { 0 }, false),
        Some(bits) if full_row => (item_state & !LVIS_DROPHILITED | bits & LVIS_DROPHILITED, false),
        Some(bits) => (0, bits & LVIS_DROPHILITED != 0),
    }
}

/// The highlight under a drop target subitem's text: from its cell's
/// left edge to 12 past its text's width, the row high, inside the cell
/// (lv2398.c "drop": "150-187" for "sub4", "150-193" for "sub12",
/// "150-190" for the parent's "cb4.1", in a column from 150 to 230).
pub(super) fn subitem_drop_rect(cell: crate::win32::gfx::Rect, text_width: i32) -> crate::win32::gfx::Rect {
    crate::win32::gfx::Rect::new(cell.left, cell.top, (cell.left + text_width + 12).min(cell.right), cell.bottom)
}

/// Image list `list`'s ILC_* flags, and the image `state`'s overlay
/// bits name in it (INDEXTOOVERLAYMASK: overlay 1 to 4, the image
/// ImageList_SetOverlayImage gave it), if any.
pub(super) fn overlay_of(ctx: &ApiContext, list: u32, state: u32) -> (u32, Option<crate::win32::commctrl::ListImage>) {
    let shared = ctx.shared.borrow();
    let Some(images) = shared.ext.find::<crate::win32::commctrl::ImageLists>().and_then(|lists| lists.get(&list)) else { return (0, None) };
    let overlay = ((state & LVIS_OVERLAYMASK) >> 8) as usize;
    let image = overlay.checked_sub(1).and_then(|at| images.overlays.get(at)).and_then(|&index| usize::try_from(index).ok()).and_then(|index| images.images.get(index).cloned());
    (images.flags, image)
}

/// The list's background as a cut image is blended with it:
/// LVM_SETBKCOLOR's colour ("bk": 204080), else the window colour.
pub(super) fn cut_background(background: Option<u32>) -> u32 {
    background.filter(|c| c & 0xFF00_0000 == 0).map_or(crate::win32::gdi::sys_color(5), crate::win32::gfx::colorref_to_rgb)
}
