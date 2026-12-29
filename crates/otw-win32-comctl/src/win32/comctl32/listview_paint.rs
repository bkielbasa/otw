//! Painting the list view, and its custom drawing.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;


/// Draw a checkbox in `check` (13 pixels square, or larger: the tick in
/// its middle), ticked or not: a list item's (LVS_EX_CHECKBOXES), a
/// header item's (HDF_CHECKBOX, #608).
pub(crate) fn paint_checkbox(p: &mut user::Painter<'_>, check: crate::win32::gfx::Rect, ticked: bool) {
    p.fill(check, 0xFFFFFF);
    p.sunken(check);
    if ticked {
        let (cx, cy) = (check.left + 3 + (check.width() - 13).max(0) / 2, check.top + 5 + (check.height() - 13).max(0) / 2);
        for i in 0..3 {
            p.vline(cx + i, cy + i, cy + 3 + i, 0x000000);
        }
        for i in 0..4 {
            p.vline(cx + 3 + i, cy + 1 - i, cy + 4 - i, 0x000000);
        }
    }
}

/// Where a report row's check box is drawn (#1236), its state images
/// starting at `x` in a row at `y` `row_height` high, the check boxes'
/// images `width` wide: version 5's box is 2 into its image and 3 less
/// than it wide (Windows Server 2025 and 2022, `scripts/windows-oracle/
/// lv1066.c` round lv1236, run 50856691219: "Vreport O C1" ink of the
/// box's edges at 4..5 and 15..16 where the state images start at 2,
/// with boxes of 32 "L32 C1" 4..7 and 29..32); version 6's the theme's
/// 13 at the state images' left ("C1" ink 5..15 from 4 on Server 2025,
/// its edges 4 and 16 on Server 2022). In the middle of the row.
pub(super) fn report_check_box(x: i32, y: i32, row_height: i32, width: i32, v6: bool) -> crate::win32::gfx::Rect {
    let (left, size) = if v6 { (x, 13) } else { (x + 2, (width - 3).max(1)) };
    crate::win32::gfx::Rect::sized(left, y + (row_height - size) / 2, size, size)
}

/// Draw an image list's image with its top left at (x, y); one kept by
/// its alpha blended by it over what is there (#2105; at the screen's
/// zoom, as OTW's icons are: shown from alpha 0x80).
pub(crate) fn paint_image(p: &mut user::Painter<'_>, x: i32, y: i32, image: &crate::win32::commctrl::ListImage) {
    // (Not reflected in a mirrored window: at the mirror image of its
    // place, as an image list draws it there, #821.)
    let x = p.place(x, image.width);
    let alpha = image.alpha.as_ref().filter(|_| !p.zoom.active());
    p.unmirrored(|p| {
        for row in 0..image.height {
            for column in 0..image.width {
                let at = (row * image.width + column) as usize;
                if let Some(alpha) = alpha {
                    let (px, py) = (x + column + p.ox, y + row + p.oy);
                    let (Some(&pixel), Some(under)) = (alpha.pixels.get(at), p.surface.get(px, py)) else { continue };
                    p.pixel(x + column, y + row, crate::win32::commctrl::list_image::over(pixel & 0xFF_FFFF, pixel >> 24, under & 0xFF_FFFF));
                } else if let Some(colour) = image.pixels[at] {
                    p.pixel(x + column, y + row, colour);
                }
            }
        }
    });
}

/// How a selected item's image is drawn with the highlight colour
/// (#1274; Windows Server 2025, `scripts/windows-oracle/lv1066.c` rounds
/// lv1263 and lv1284, runs 50880877267 and 50890961168,
/// `testdata/lv1263*-windows.txt`, `lv1284*-windows.txt`): ImageList_Draw's
/// ILD_BLEND50 while the list has the focus, version 5 as a checkerboard
/// of the image and the highlight (the image's pixels whose x + y in the
/// image is even the highlight: "Vicon m1" an image at 21, 2 is 0078d4 at
/// 21, 2 and 133557 at 22, 2), version 6 half and half, each channel's sum
/// halved down (133557 and 0078d4: 095695); without the focus, with
/// LVS_SHOWSELALWAYS, version 6's ILD_BLEND25, a quarter of the
/// highlight and three of the image, down (0e4576), version 5's image
/// as it is. Not the state image; not with version 6's Explorer theme.
/// (Those are lists of 32 bits; what the other depths do, a cut item and
/// a drop target: `listview_looks`, #2378. `Sparse`: version 6's quarter
/// of a list of 24 bits, the colour at every other pixel of every other
/// row; `Faded`: a cut image of version 6's list of 32 bits, at half its
/// opacity over what is under it, each channel's sum halved up: 133557
/// over the Explorer theme's cce8ff is 708fab.)
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum ImageBlend {
    Checkered(u32),
    Half(u32),
    Quarter(u32),
    Sparse(u32),
    Faded,
}

/// The blend of a selected (`selected`, as custom drawing left it)
/// item's image, if any: `v6` comctl32 version 6, `explorer` its
/// Explorer theme, `focused` the list has the keyboard focus.
pub(super) fn image_blend(v6: bool, explorer: bool, selected: bool, focused: bool, show_always: bool) -> Option<ImageBlend> {
    let highlight = crate::win32::gdi::sys_color(13);
    match (selected && !explorer, focused, show_always, v6) {
        (false, ..) => None,
        (true, true, _, false) => Some(ImageBlend::Checkered(highlight)),
        (true, true, _, true) => Some(ImageBlend::Half(highlight)),
        (true, false, true, true) => Some(ImageBlend::Quarter(highlight)),
        _ => None,
    }
}

/// A pixel `pixel` of an image at (`column`, `row`) in it, blended.
pub(super) fn blended(pixel: u32, column: i32, row: i32, blend: ImageBlend) -> u32 {
    let mix = |a: u32, b: u32, weight: u32| (0..3).fold(0, |out, shift| {
        let (a, b) = ((a >> (shift * 8)) & 0xFF, (b >> (shift * 8)) & 0xFF);
        out | ((a * weight + b * (4 - weight)) / 4) << (shift * 8)
    });
    match blend {
        ImageBlend::Checkered(colour) => if (column + row) & 1 == 0 { colour } else { pixel },
        ImageBlend::Half(colour) => mix(pixel, colour, 2),
        ImageBlend::Quarter(colour) => mix(pixel, colour, 3),
        ImageBlend::Sparse(colour) => if column & 1 == 0 && row & 1 == 0 { colour } else { pixel },
        // (Over what is under it: `paint_item_image`.)
        ImageBlend::Faded => pixel,
    }
}

/// `pixel` at half its opacity over `under` (`ImageBlend::Faded`).
pub(super) fn faded(pixel: u32, under: u32) -> u32 {
    (0..3).fold(0, |out, shift| out | ((((pixel >> (shift * 8)) & 0xFF) + ((under >> (shift * 8)) & 0xFF) + 1) / 2) << (shift * 8))
}

/// Draw a list item's image with its top left at (x, y), blended with
/// the highlight when selected (`image_blend`).
/// An image kept by its alpha has its premultiplied colours blended where
/// the alpha is over 0x80, as ImageList_Draw blends them (#2105).
fn paint_item_image(p: &mut user::Painter<'_>, x: i32, y: i32, image: &crate::win32::commctrl::ListImage, blend: Option<ImageBlend>) {
    let Some(blend) = blend else { return paint_image(p, x, y, image) };
    let mut image = image.clone();
    let width = image.width.max(1);
    if blend == ImageBlend::Faded {
        // Each pixel shown at half over the one under it (one kept by
        // its alpha: at half that).
        let left = p.place(x, image.width);
        for (at, pixel) in image.image.pixels.iter_mut().enumerate() {
            let (column, row) = (at as i32 % width, at as i32 / width);
            if let (Some(pixel), Some(under)) = (pixel.as_mut(), p.surface.get(left + column + p.ox, y + row + p.oy)) {
                *pixel = faded(*pixel & 0xFF_FFFF, under & 0xFF_FFFF);
            }
        }
        if let Some(alpha) = image.alpha.as_mut() {
            for pixel in alpha.pixels.iter_mut() {
                *pixel = (*pixel >> 1) & 0x7F7F_7F7F;
            }
        }
        return paint_image(p, x, y, &image);
    }
    let place = |at: usize| (at as i32 % width, at as i32 / width);
    for (at, pixel) in image.image.pixels.iter_mut().enumerate() {
        if let Some(pixel) = pixel.as_mut() {
            *pixel = blended(*pixel & 0xFF_FFFF, place(at).0, place(at).1, blend);
        }
    }
    if let Some(alpha) = image.alpha.as_mut() {
        for (at, pixel) in alpha.pixels.iter_mut().enumerate().filter(|(_, p)| **p >> 24 > 0x80) {
            *pixel = *pixel & 0xFF00_0000 | blended(*pixel & 0xFF_FFFF, place(at).0, place(at).1, blend);
        }
    }
    paint_image(p, x, y, &image);
}

/// What version 6's Explorer theme draws a selected item with (#1284;
/// Windows Server 2025, `scripts/windows-oracle/lv1066.c` round lv1284,
/// run 50890961168, `testdata/lv1284v6-windows.txt`, and lv1273's
/// pictures): a pixel's border round its rectangle, its four corners and
/// its inside each a colour of the theme over what is under it, as
/// (colour, alpha): selected, with the list's keyboard focus or without
/// it and without LVS_SHOWSELALWAYS, a 0078d4 border, its corners 0078d4
/// at 51 and the inside 008cff at 51 (cce4f6 and cce8ff on the window's
/// white, 1a4b90 and 1a4f99 on 204080: "Vsmall E b1 f1 x2 ps"); without
/// the focus with LVS_SHOWSELALWAYS black, the border at 107, the
/// corners at 98 and the inside at 38 (949494, 9d9d9d and d9d9d9 on
/// white, 13254a, 14274f and 1b366d on 204080: "Vsmall E b1 y1 S16 x1
/// ps"). (A list never focused, or the focus taken away, draws it as
/// with the focus: "Vsmall E x1 p f1 p f0 p".)
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct ThemeSelection {
    pub(super) border: (u32, u32),
    pub(super) corner: (u32, u32),
    pub(super) inside: (u32, u32),
}

/// The Explorer theme's look of a selected item: `focused` the list
/// has the keyboard focus.
pub(super) fn explorer_selection(focused: bool, show_always: bool) -> ThemeSelection {
    if !focused && show_always {
        ThemeSelection { border: (0, 107), corner: (0, 98), inside: (0, 38) }
    } else {
        ThemeSelection { border: (0x00_78D4, 255), corner: (0x00_78D4, 51), inside: (0x00_8CFF, 51) }
    }
}

/// `colour` at `alpha` over `under`, each channel rounded (the theme's
/// premultiplied image: 008cff at 51 over 204080 is 1a4f99).
pub(super) fn over(under: u32, (colour, alpha): (u32, u32)) -> u32 {
    (0..3).fold(0, |out, shift| {
        let (c, u) = ((colour >> (shift * 8)) & 0xFF, (under >> (shift * 8)) & 0xFF);
        let value = (c * alpha + 127) / 255 + (u * (255 - alpha) + 127) / 255;
        out | value.min(255) << (shift * 8)
    })
}

/// Draw the Explorer theme's selection over `rect` (the item's bounds;
/// a report row's: `report_selection_rect`).
fn paint_theme_selection(p: &mut user::Painter<'_>, rect: crate::win32::gfx::Rect, look: ThemeSelection) {
    let (right, bottom) = (rect.right - 1, rect.bottom - 1);
    for y in rect.top..=bottom {
        for x in rect.left..=right {
            let (edge_x, edge_y) = (x == rect.left || x == right, y == rect.top || y == bottom);
            let part = match (edge_x, edge_y) {
                (true, true) => look.corner,
                (false, false) => look.inside,
                _ => look.border,
            };
            let at = (p.place(x, 1) + p.ox, y + p.oy);
            if let Some(under) = p.surface.get(at.0, at.1) {
                p.pixel(x, y, over(under & 0xFF_FFFF, part));
            }
        }
    }
}

/// Where the Explorer theme draws a report row's selection (#1284,
/// lv1263 and lv1284): from the select bounds' left to 2 short of the
/// first column's end ("Vreport O E S16" 4..97 of a column of 100,
/// the image inside), with LVS_EX_FULLROWSELECT the row's bounds (0..99;
/// two columns 0..199, once).
fn report_selection_rect(rects: &ItemRects, first_end: i32, full_row: bool) -> crate::win32::gfx::Rect {
    let b = rects.bounds;
    if full_row { b } else { crate::win32::gfx::Rect::new(rects.select.left, b.top, first_end - 2, b.bottom) }
}

/// Draw a list's texts: in its TrueType font with that face, or in the
/// bitmap face through the painter, each clipped to its cell.
pub(crate) fn draw_texts(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, hdc: u32, font: &ListFont, texts: &[ListText]) {
    if font.truetype.is_some() {
        return draw_list_texts(ctx, memory, hdc, font, texts);
    }
    // Laid out in the face first, what it lacks linked (#717).
    let lines: Vec<crate::win32::ttfont::FaceLine> = texts.iter().map(|text| font.face_line(&text.text)).collect();
    let face = font.system().unwrap_or(ListFont::face());
    let mut shared = ctx.shared.borrow_mut();
    user::with_painter(&mut shared, hwnd, true, |p| {
        for (text, line) in texts.iter().zip(&lines) {
            let narrowed = p.clip.intersect_rect(&p.device(text.clip));
            let saved = std::mem::replace(&mut p.clip, narrowed);
            p.line_in(face, text.x, text.y, line, text.color);
            p.clip = saved;
        }
    });
}

/// An icon view's labels: each in its label's rectangle, a little in
/// from its left, in the middle (#525).
pub(super) fn icon_texts(font: &ListFont, items: &[(Vec<Vec<u16>>, ItemRects, bool)], focused: bool) -> Vec<ListText> {
    use crate::win32::gdi::sys_color;
    // (A label on more lines than one: a line each 15 pixels with the
    // system font, the first where one line's would be.)
    let pitch = if font.truetype.is_some() { font.text_height() } else { ROW_HEIGHT - 1 };
    let mut texts = Vec::new();
    for (lines, rects, selected) in items {
        let color = if *selected && focused { sys_color(14) } else { sys_color(8) };
        let at = rects.label;
        let first = if lines.len() > 1 { font.text_top(at.top, pitch + 2) } else { font.text_top(at.top, at.height()) };
        for (n, line) in lines.iter().enumerate() {
            texts.push(ListText { x: at.left + 2, y: first + n as i32 * pitch, text: line.clone(), clip: at, color });
        }
    }
    texts
}

/// The font and the text an icon, small-icon or list view's item is
/// labelled with in a label rectangle `width` wide: DrawText's line of
/// its text, but in comctl32 version 5's list view TextOut's, cut
/// (`ListFont::list_mode_label`). Version 6's list view cuts DrawText's
/// line as DT_END_ELLIPSIS does, to the rectangle less 4 (#921; Windows,
/// labels890.c, run 50481418143: "AVATAR To office" in a column of 93
/// to 99 is "AVATAR T...", what DrawText's ellipsis makes of it in 89
/// to 95).
pub(super) fn item_label(font: ListFont, view: u32, themed: bool, text: &[u16], width: i32) -> (ListFont, Vec<u16>) {
    if view == LVS_LIST && !themed {
        let font = font.text_out();
        let label = font.list_mode_label(text, width);
        return (font, label);
    }
    if view == LVS_LIST {
        let label = ellipsize(text, width - LIST_LABEL_MARGINS, |t| font.line_width(t));
        return (font, label);
    }
    (font, text.to_vec())
}

/// A report view's texts: each column's title, and each row's label and
/// subitems, cut with an ellipsis to their column and clipped to it
/// (#525). `shown` are the rows from the top one shown; the titles only
/// when `titles` (a list without its header window).
#[cfg(test)]
pub(super) fn report_texts(layout: &ReportLayout<'_>, font: &ListFont, shown: &[ListItem], focused: bool, titles: bool) -> Vec<ListText> {
    let mut texts = if titles { title_texts(layout, font) } else { Vec::new() };
    for (row, item) in shown.iter().enumerate() {
        for index in 0..layout.columns.len().max(1) {
            let highlighted = index == 0 && focused && item.state & LVIS_SELECTED != 0;
            texts.extend(cell_text(layout, font, row as i32, item, index, highlighted, None));
        }
    }
    texts
}

/// The column titles a list without its header window draws itself.
fn title_texts(layout: &ReportLayout<'_>, font: &ListFont) -> Vec<ListText> {
    use crate::win32::{gdi::sys_color, gfx::Rect};
    let mut texts = Vec::new();
    if layout.header > 0 {
        let mut x = -layout.left;
        for &index in &layout.order {
            let (title, width) = &layout.columns[index];
            let clip = Rect::new(x, 0, (x + width - 4).min(layout.list_width), layout.header);
            texts.push(ListText { x: x + 5, y: font.text_top(0, layout.header), text: font.fit(title, clip.right - (x + 5)), clip, color: sys_color(18) });
            x += width;
        }
    }
    texts
}

/// Row `row`'s text in column `sub` (the label in the first, #525), in
/// `font`, cut with an ellipsis to its cell and placed by its column's
/// format (#605, #606); in `colour`, else the window's text colour; in
/// the highlight's when `highlighted` (a selected label in the list's
/// focus, each cell of a full-row-select row, #620).
///
/// The label's text goes 2 into its label in every font, clipped to the
/// label in version 5 (ExtTextOutW, ETO_CLIPPED) and to its own
/// rectangle, 2 short of the column's end, in version 6 (DrawTextW).
/// Windows Server 2025 and 2022, the list's imports of the text calls
/// patched (`scripts/windows-oracle/lv1066.c` round lv1259, runs
/// 51131055366 and 51132114823, `testdata/lv1259*-windows.txt`): Tahoma
/// -8 to -20, bold too, Segoe UI, Arial, Verdana, Microsoft Sans Serif,
/// MS Sans Serif, Courier New and Times New Roman, "Item 0", "W" and
/// "jW", 81 labels each: version 5 "ExtTextOutW 4,17 options 2 rect 2
/// 17 100 31" for item 0's label 2 17 100 31 in Tahoma -11, version 6
/// "DrawTextW rect 6 26 98 41" for its label 4 24 100 41. The printed
/// ink starts at that point plus TextOutW's first ink of the text in
/// version 5, never left of the point in version 6 ("jW"). (Tahoma
/// -11's "I" inks from a column left of its point, A width -1, #1259.)
pub(super) fn cell_text(layout: &ReportLayout<'_>, font: &ListFont, row: i32, item: &ListItem, sub: usize, highlighted: bool, colour: Option<u32>) -> Option<ListText> {
    use crate::win32::{gdi::sys_color, gfx::Rect};
    let row_height = layout.row_height;
    let color = if highlighted { sys_color(14) } else { colour.unwrap_or(sys_color(8)) };
    if sub == 0 {
        let label = item.texts.first().cloned().unwrap_or_default();
        let rects = layout.item(row, font.width(&label));
        let y = rects.bounds.top;
        let at = rects.label.left + 2;
        let room = (layout.first_end() - 2).min(layout.list_width) - at;
        let clip = match font.lines {
            true => Rect::new(at, y, at + room, y + row_height),
            false => Rect::new(rects.label.left, y, layout.first_end().min(layout.list_width), y + row_height),
        };
        return Some(ListText { x: at, y: font.text_top(y, row_height), text: font.fit(&label, room), clip, color });
    }
    let text = item.texts.get(sub)?;
    let (at, text, clip) = layout.subitem_text(font, row, sub, text)?;
    Some(ListText { x: at, y: font.text_top(clip.top, row_height), text, clip, color })
}

/// An icon view (LVS_ICON, LVS_SMALLICON, LVS_LIST): each item in its
/// cell, its image from the normal (large icons) or small image list and
/// its label beside it, or under it for large icons; selected labels
/// highlighted. WinForms' ListView with an ImageList (#171). Custom-drawn
/// as the report view is, item by item (#609).
fn paint_icons(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, view: u32) {
    use crate::win32::{
        gdi::sys_color,
        gfx::Rect,
        header::{dc_font_colour, CDDS_ITEMPOSTPAINT, CDDS_ITEMPREPAINT, CDDS_POSTPAINT, CDDS_PREPAINT, CDIS_SELECTED, CDRF_NEWFONT, CDRF_NOTIFYITEMDRAW, CDRF_NOTIFYPOSTPAINT, CDRF_SKIPDEFAULT},
    };
    settle_icons(ctx, hwnd);
    let ps = user::scratch(ctx, 80);
    let hdc = user::begin_paint(ctx, memory, hwnd, ps);
    let (width, height) = client_size(ctx, hwnd);
    // (An icon view's labels are DrawText's lines in both versions; but
    // version 5 draws a list-mode item's as TextOut's, cut to the room
    // DrawText's line would take: `ListFont::list_mode_label`.)
    let font = ListFont::of(ctx, hwnd).drawn();
    let themed = ctx.shared.borrow().uxtheme.themed;
    let explorer = themed && super::listview_layout::explorer_themed(ctx, hwnd);
    // (Each item's label and image the parent keeps asked together, in
    // the order the view paints, #1992.)
    let items = super::listview_icon::drawn_icon_items(ctx, memory, hwnd, paint_order(view));
    let widths: Vec<i32> = items.iter().map(|(label, ..)| font.width(label)).collect();
    let layout = IconLayout::of(ctx, hwnd, view, &font, &widths);
    // The items whose cells are in the window: index, label, parts,
    // state, lParam, image.
    let lparams: Vec<u64> = with_list(ctx, hwnd, |list| (0..items.len()).map(|i| list.items.get(i).map_or(0, |item| item.lparam)).collect());
    let mut shown = Vec::new();
    for (index, (label, image, state)) in items.into_iter().enumerate() {
        let at = layout.cell_of(index);
        if at.top >= height || at.left >= width || at.bottom <= 0 || at.right <= 0 {
            continue;
        }
        let image = list_image(ctx, layout.list, image).1;
        shown.push((index, label, layout.item(index, widths[index]), state, lparams.get(index).copied().unwrap_or(0), image));
    }
    // The large and small icon views are painted from the last item to
    // the first, custom drawing asked in that order, so that where items
    // overlap (version 5's large icons, their places held when images are
    // given, #1253) the earlier one is on top, its label and focus
    // rectangle whole (#1273, #1298; `paint_order`).
    if paint_order(view) {
        shown.reverse();
    }
    let focused = ctx.shared.borrow().gui.focus_hwnd == hwnd;
    let show_always = ctx.shared.borrow().gui.window(hwnd).is_some_and(|w| w.style & LVS_SHOWSELALWAYS != 0);
    let (background, list_colours, hide_focus) = with_list(ctx, hwnd, |list| (list.bk_colour, (list.text_colour.unwrap_or(CLR_DEFAULT), list.text_bk_colour.unwrap_or(CLR_DEFAULT)), list.hide_focus));
    let client = Rect::new(0, 0, width, height);
    {
        let mut shared = ctx.shared.borrow_mut();
        user::with_painter(&mut shared, hwnd, true, |p| match background {
            Some(CLR_NONE) => {}
            Some(colour) => p.fill(client, custom_colour(colour).unwrap_or(sys_color(5))),
            None => p.fill(client, sys_color(5)),
        });
    }
    let draw = ListDraw::begin(ctx, memory, hwnd, hdc);
    let cues = keyboard_cues(ctx, hwnd);
    let flags = draw.as_ref().map_or(0, |d| d.ask(ctx, memory, CDDS_PREPAINT, client, (0, 0, 0), 0));
    if flags & CDRF_SKIPDEFAULT == 0 {
        for (index, label, rects, state, lparam, image) in &shown {
            // (The state's bits the parent keeps that the stage tells
            // of: `stage_state`, #2356. The rest of what it keeps was
            // asked with the label, `drawn_icon_items`.)
            let state = &stage_state(ctx, memory, hwnd, *index, *state, focused);
            let mut selected = state & LVIS_SELECTED != 0;
            let cd_state = if drawn_selected(selected, focused, show_always, explorer) { CDIS_SELECTED } else { 0 }
                | if state & LVIS_FOCUSED != 0 && focused { CDIS_FOCUS } else { 0 }
                | if state & LVIS_DROPHILITED != 0 && themed { CDIS_DROPHILITED } else { 0 }
                | cues;
            let spec = (*index as u32, cd_state, *lparam);
            let cd_rect = custom_draw_rect(themed, rects.bounds);
            let item_flags = match &draw {
                Some(d) if flags & CDRF_NOTIFYITEMDRAW != 0 => {
                    d.reset(memory);
                    dc_font_colour(ctx, hdc, Some((font.handle(), sys_color(8))));
                    let answer = d.ask(ctx, memory, CDDS_ITEMPREPAINT, cd_rect, spec, 0);
                    // CDIS_SELECTED cleared by the parent: no highlight
                    // (#620).
                    selected = selected && d.state(memory) & CDIS_SELECTED != 0;
                    answer
                }
                _ => 0,
            };
            if item_flags & CDRF_SKIPDEFAULT != 0 {
                continue;
            }
            let item_font = if item_flags & CDRF_NEWFONT != 0 { ListFont::of_handle(ctx, dc_font_colour(ctx, hdc, None).0).like(&font) } else { ListFont::of(ctx, hwnd).drawn() };
            let (text, text_bk) = match &draw {
                Some(d) if flags & CDRF_NOTIFYITEMDRAW != 0 => d.colours(memory),
                _ => list_colours,
            };
            let (text, text_bk) = (custom_colour(text), label_background(text_bk));
            let image_at = layout.image_at(rects);
            // (The state image, #1219: the check boxes as check boxes,
            // unticked at 1 and ticked at 2; a program's list's image.)
            let state_at = layout.state_image_at(rects, *state);
            let state_image = state_at.filter(|_| layout.check_box_left(0).is_none()).and_then(|(.., index)| list_image(ctx, layout.state_list, index).1);
            // (A tile's: its image and its lines of text, #2407.)
            let highlight = layout.tile_highlight(*index, rects).unwrap_or_else(|| highlight_rect(rects, view, item_font.width(label)));
            // (Version 6's Explorer theme draws a selected item's
            // selection over its bounds first, the images over it, #1284.)
            // (A drop target as a selected item; the overlay image, a cut
            // item's and a drop target's image: `listview_looks`, #2378.)
            let drop = state & LVIS_DROPHILITED != 0;
            let theme_selection = (explorer && (selected || drop)).then(|| explorer_selection(focused, show_always));
            let (list_flags, overlay) = overlay_of(ctx, layout.list, *state);
            let blend = item_blend(themed, explorer, list_flags, *state, selected, focused, show_always, cut_background(background));
            let lit = lit_colour(selection_colour(focused, show_always).filter(|_| selected), *state);
            {
                let mut shared = ctx.shared.borrow_mut();
                user::with_painter(&mut shared, hwnd, true, |p| {
                    if let Some(look) = theme_selection {
                        paint_theme_selection(p, rects.bounds, look);
                    }
                    if let Some((x, y, index)) = state_at {
                        match (layout.check_box_at(rects, x, y), &state_image) {
                            (Some(r#box), _) => paint_checkbox(p, r#box, index == 1),
                            (None, Some(image)) => paint_image(p, x, y, image),
                            _ => {}
                        }
                    }
                    if let Some(image) = image {
                        paint_item_image(p, image_at.0, image_at.1, image, blend);
                        if let Some(overlay) = &overlay {
                            paint_image(p, image_at.0, image_at.1, overlay);
                        }
                    }
                    match (theme_selection, lit) {
                        (Some(_), _) => {}
                        (None, Some(colour)) => p.fill(highlight, colour),
                        (None, None) => {
                            if let Some(colour) = text_bk.filter(|_| view == LVS_LIST || !label.is_empty()) {
                                p.fill(highlight, colour);
                            }
                        }
                    }
                });
            }
            // (The Explorer theme's selected label in the text colour,
            // black on its selection.)
            // (A label on the highlight colour, a drop target's too, in
            // the highlight's text colour.)
            let highlighted = !explorer && lit == Some(sys_color(13));
            let (item_font, label) = item_label(item_font, view, themed, label, rects.label.width());
            let lines = layout.label_lines(*index, &label, &item_font);
            let mut texts = icon_texts(&item_font, &[(lines, *rects, highlighted)], true);
            if let Some(colour) = text.filter(|_| !highlighted) {
                texts.iter_mut().for_each(|t| t.color = colour);
            }
            // (A tile's lines beside its image: the label, then its
            // subitems in the grey text colour, #2407.)
            let lit_text = if highlighted { sys_color(14) } else { text.unwrap_or(sys_color(8)) };
            let texts = layout.tile_texts(*index, rects, lit_text, if highlighted { sys_color(14) } else { sys_color(17) }).unwrap_or(texts);
            draw_texts(ctx, memory, hwnd, hdc, &item_font, &texts);
            let highlight = layout.tile_block(*index, rects).unwrap_or(highlight);
            // The focused item's dotted rectangle round its label, while
            // the list has the focus and UISF_HIDEFOCUS is not set
            // (#1273).
            if let Some(frame) = icon_focus_rect(rects.bounds, highlight, view, explorer, label.is_empty()).filter(|_| cd_state & CDIS_FOCUS != 0 && !hide_focus) {
                let origin = dots_origin(ctx, hwnd, view);
                let mut shared = ctx.shared.borrow_mut();
                user::with_painter(&mut shared, hwnd, true, |p| dotted_frame(p, frame, origin));
            }
            if item_flags & CDRF_NOTIFYPOSTPAINT != 0 {
                if let Some(d) = &draw {
                    d.ask(ctx, memory, CDDS_ITEMPOSTPAINT, cd_rect, spec, 0);
                }
            }
        }
    }
    if let Some(d) = draw {
        if flags & CDRF_NOTIFYPOSTPAINT != 0 {
            d.ask(ctx, memory, CDDS_POSTPAINT, client, (0, 0, 0), 0);
        }
        d.end(ctx);
    }
    paint_marquee(ctx, hwnd);
    user::end_paint(ctx, hwnd, hdc);
    user::free_scratch(ctx, ps);
}

/// NMLVCUSTOMDRAW (#609): NMCUSTOMDRAW (NMHDR, dwDrawStage, hdc, rc,
/// dwItemSpec, uItemState, lItemlParam), clrText, clrTextBk, iSubItem,
/// dwItemType, clrFace, iIconEffect, iIconPhase, iPartId, iStateId,
/// rcText, uAlign.
pub(crate) const NMLVCUSTOMDRAW: crate::win32::x64::Layout = {
    use crate::win32::x64::F;
    crate::win32::x64::Layout::new(&[F::P, F::P, F::D, F::AlignP, F::D, F::P, F::A(4), F::P, F::D, F::P, F::D, F::D, F::D, F::D, F::D, F::D, F::D, F::D, F::D, F::A(4), F::D])
};
pub(super) const NMLV_TEXT: usize = 10;
pub(super) const NMLV_TEXTBK: usize = 11;
pub(super) const NMLV_SUBITEM: usize = 12;
pub(super) const NMLV_RCTEXT: usize = 19;
/// A stage's subitem bit (CDDS_ITEMPREPAINT | CDDS_SUBITEM).
pub(super) const CDDS_SUBITEM: u32 = 0x20000;
/// At the item stage: ask for each subitem (one value with
/// CDRF_NOTIFYITEMDRAW).
pub(super) const CDRF_NOTIFYSUBITEMDRAW: u32 = 0x20;
const CDIS_FOCUS: u32 = 0x10;
/// uItemState of an item that is LVIS_DROPHILITED, in version 6
/// (#2356; lv2356.c "mask", "state 1201" of the item the parent says is).
const CDIS_DROPHILITED: u32 = 0x1000;
/// The colours "none" (transparent) and "the default".
pub(super) const CLR_NONE: u32 = 0xFFFF_FFFF;
pub(super) const CLR_DEFAULT: u32 = 0xFF00_0000;

/// One paint's custom drawing of a list (#609): the parent is asked with
/// an NMLVCUSTOMDRAW in the list's DC. Windows keeps one structure for an
/// item's notifications: colours the parent gives one subitem stay for
/// the next unless it gives others, and an item starts from the list's
/// own (LVM_SETTEXTCOLOR, LVM_SETTEXTBKCOLOR).
pub(super) struct ListDraw {
    hwnd: u32,
    parent: u32,
    id: u32,
    hdc: u32,
    block: u32,
    /// The list's text and text background colours (COLORREFs).
    colours: (u32, u32),
}

impl ListDraw {
    pub(super) fn begin(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, hdc: u32) -> Option<Self> {
        let (parent, id) = ctx.shared.borrow().gui.window(hwnd).map(|w| (w.parent, w.id))?;
        if parent == 0 {
            return None;
        }
        let size = NMLVCUSTOMDRAW.size(memory.ptr_size() == 8);
        let block = user::scratch(ctx, size);
        if block == 0 {
            return None;
        }
        let _ = memory.write_bytes(block, &vec![0u8; size as usize]);
        let colours = with_list(ctx, hwnd, |list| (list.text_colour.unwrap_or(CLR_DEFAULT), list.text_bk_colour.unwrap_or(CLR_DEFAULT)));
        Some(Self { hwnd, parent, id, hdc, block, colours })
    }

    fn view(&self, memory: &dyn GuestMemory) -> crate::win32::x64::View {
        crate::win32::x64::View::new(memory, &NMLVCUSTOMDRAW, self.block)
    }

    /// Start an item: its colours the list's again.
    pub(super) fn reset(&self, memory: &mut dyn GuestMemory) {
        let view = self.view(memory);
        view.set(memory, NMLV_TEXT, self.colours.0);
        view.set(memory, NMLV_TEXTBK, self.colours.1);
    }

    /// Ask the parent at `stage` of `rect`, item `item` (its index,
    /// CDIS_* state and lParam), subitem `sub`; its answer (CDRF_*). The
    /// lItemlParam is the item's whole (#2082; on x64 at 72, dwItemSpec
    /// at 56).
    fn ask(&self, ctx: &ApiContext, memory: &mut dyn GuestMemory, stage: u32, rect: crate::win32::gfx::Rect, item: (u32, u32, u64), sub: u32) -> u32 {
        use crate::win32::header::{NMCD_HDC, NMCD_ITEM, NMCD_LPARAM, NMCD_RECT, NMCD_STAGE, NMCD_STATE, NM_CUSTOMDRAW};
        let view = self.view(memory);
        for (field, value) in [(0, self.hwnd), (1, self.id), (2, NM_CUSTOMDRAW), (NMCD_STAGE, stage), (NMCD_HDC, self.hdc), (NMCD_ITEM, item.0), (NMCD_STATE, item.1), (NMLV_SUBITEM, sub)] {
            view.set(memory, field, value);
        }
        view.set_wide(memory, NMCD_LPARAM, item.2);
        let _ = crate::win32::gdi::write_rect(memory, view.at(NMCD_RECT), rect);
        let _ = crate::win32::gdi::write_rect(memory, view.at(NMLV_RCTEXT), if stage & CDDS_ITEM != 0 { rect } else { crate::win32::gfx::Rect::new(0, 0, 0, 0) });
        user::send(ctx, memory, self.parent, WM_NOTIFY, self.id, self.block)
    }

    /// The item's state (CDIS_*) as the parent left it (#620).
    pub(super) fn state(&self, memory: &mut dyn GuestMemory) -> u32 {
        self.view(memory).get32(memory, crate::win32::header::NMCD_STATE)
    }

    /// The text and text background colours as they are now (COLORREFs).
    pub(super) fn colours(&self, memory: &mut dyn GuestMemory) -> (u32, u32) {
        let view = self.view(memory);
        (view.get32(memory, NMLV_TEXT), view.get32(memory, NMLV_TEXTBK))
    }

    /// Put the text and text background colours in the structure.
    pub(super) fn set_colours(&self, memory: &mut dyn GuestMemory, (text, text_bk): (u32, u32)) {
        let view = self.view(memory);
        view.set(memory, NMLV_TEXT, text);
        view.set(memory, NMLV_TEXTBK, text_bk);
    }

    pub(super) fn end(self, ctx: &ApiContext) {
        user::free_scratch(ctx, self.block);
    }
}

const CDDS_ITEM: u32 = crate::win32::header::CDDS_ITEM;

/// A COLORREF a list draws in, as Rgb; None for CLR_NONE and
/// CLR_DEFAULT (the list's own).
fn custom_colour(colorref: u32) -> Option<u32> {
    (colorref & 0xFF00_0000 == 0).then(|| crate::win32::gfx::colorref_to_rgb(colorref))
}

/// What an icon view's label not highlighted is filled with before its
/// text (#1298; Windows Server 2025, `scripts/windows-oracle/lv1066.c`
/// round lv1298, run 50909252860, `testdata/lv1298*-windows.txt`), both
/// versions, the Explorer theme too, over what the highlight would fill
/// (`highlight_rect`; an empty label's in the icon views nothing): the
/// text background (LVM_SETTEXTBKCOLOR, or the one custom drawing
/// leaves), CLR_DEFAULT the window's colour, CLR_NONE nothing ("Vicon L32
/// h2": item 0's label 19 38 56 55 all 408020, item 3's image under it
/// hidden; "Vicon L32 b1": white on the window's 204080; "Vicon L32 h0":
/// item 3's image through it; "Vlist S16 h2" 16..52, the text and 4). The
/// report view's label and subitem cells alike (#1318; lv1066.c round
/// lv1318, run 50928659044, `testdata/lv1318*-windows.txt`, both
/// versions: "Vreport O S16 d1 b1 h3 ps" the label 18..99 and the subitem
/// 100..123 white on 204080, "h0" nothing; where: `report_label_fill`).
pub(super) fn label_background(colorref: u32) -> Option<u32> {
    match colorref {
        CLR_NONE => None,
        CLR_DEFAULT => Some(crate::win32::gdi::sys_color(5)),
        other => custom_colour(other),
    }
}

/// What a report row's label is filled with its text background over
/// (#1318; lv1066.c rounds lv1298 and lv1318, runs 50909252860 and
/// 50928659044, `testdata/lv1318*-windows.txt`): from the label's left to
/// its column's end (`label_cell`; version 5 "Vreport O S16 d1 h2" 18..99,
/// version 6 20..99), but in version 6 only the highlight's rectangle
/// (`text`, 20..60) while the label is highlighted (selected with the
/// focus, or with LVS_SHOWSELALWAYS) or is the focused item (`focus`,
/// LVIS_FOCUSED, the list's focus and UISF_HIDEFOCUS whatever they are):
/// the rest of the column left as the background ("f1 x2", "x3" and "u1
/// f1 x3" 61..99 white, on LVM_SETBKCOLOR's 204080 204080; with the
/// Explorer theme `text` is 2 shorter, "E f1 x3" 20..58). Version 5
/// fills to the column's end always ("f1 x2" 59..99 408020), and
/// version 6 with LVS_EX_FULLROWSELECT too.
pub(super) fn report_label_fill(v6: bool, full_row: bool, highlighted: bool, focus: bool, label_cell: crate::win32::gfx::Rect, text: crate::win32::gfx::Rect) -> crate::win32::gfx::Rect {
    if v6 && !full_row && (highlighted || focus) { text } else { label_cell }
}

/// CDIS_SHOWKEYBOARDCUES: every item stage's uItemState carries it while
/// the list's UI state shows the focus (#1325; lv1066.c round lv1318, run
/// 50928659044, both versions, report view and large icons: 200 with
/// WM_QUERYUISTATE 0 and 2 (UISF_HIDEACCEL), 0 with 1 (UISF_HIDEFOCUS)
/// and 3; item 0 selected and focused 211).
pub(super) const CDIS_SHOWKEYBOARDCUES: u32 = 0x200;

fn keyboard_cues(ctx: &ApiContext, hwnd: u32) -> u32 {
    if with_list(ctx, hwnd, |list| list.hide_focus) { 0 } else { CDIS_SHOWKEYBOARDCUES }
}

/// Whether a view's items are painted, and custom drawn, from the last
/// to the first (#1298; lv1298, run 50909252860: NM_CUSTOMDRAW's item
/// stages of "Vicon c" and "Vsmall S16 c" from item 8 and 7 down to 0 in
/// both versions, "Vlist c" and "Vreport O c" from 0 up).
pub(super) fn paint_order(view: u32) -> bool {
    view == LVS_ICON || view == LVS_SMALLICON
}

/// The rectangle an icon view's item's NM_CUSTOMDRAW carries (#1298;
/// lv1298, run 50909252860): version 6 the item's bounds ("Vicon c" item
/// 0 0 0 42 22), version 5 an empty one (0 0 0 0, every view).
pub(super) fn custom_draw_rect(v6: bool, bounds: crate::win32::gfx::Rect) -> crate::win32::gfx::Rect {
    if v6 { bounds } else { crate::win32::gfx::Rect::new(0, 0, 0, 0) }
}

/// The rectangle a report row's subitem stages of NM_CUSTOMDRAW carry
/// (#1318; lv1066.c round lv1318, runs 50928659044 and 50929035701,
/// `testdata/lv1318*-windows.txt`, "e1": the parent asks for each
/// subitem): version 5 the cell's left and right, its top and bottom 0
/// (columns of 100 and 24: 0 0 100 0, 100 0 124 0); version 6 the cell,
/// the first column's from the item's image's left (`icon_left`: 4 24 100
/// 43; after a state list of 16 23, after check boxes 20), with the
/// Explorer theme 2 short of its right (4 24 98 43, 100 24 122 43). The
/// item stages carry what the structure holds: version 6 the row's bounds
/// before its cells, version 5 nothing it sets (0 0 0 0 from the paint's
/// start); after the cells, both, the last cell's (CDDS_ITEMPOSTPAINT,
/// and version 5's next CDDS_ITEMPREPAINT, 100 0 124 0).
pub(super) fn report_draw_rect(v6: bool, explorer: bool, cell: crate::win32::gfx::Rect, icon_left: Option<i32>) -> crate::win32::gfx::Rect {
    use crate::win32::gfx::Rect;
    if !v6 {
        return Rect::new(cell.left, 0, cell.right, 0);
    }
    Rect::new(icon_left.unwrap_or(cell.left), cell.top, cell.right - if explorer { 2 } else { 0 }, cell.bottom)
}

/// The colours (COLORREFs) a report row's cell was drawn in, which version
/// 6's subitem post-paint stage (CDDS_ITEMPOSTPAINT | CDDS_SUBITEM)
/// carries in clrText and clrTextBk instead of what the structure held
/// (#1329; lv1066.c round lv1329, runs 50993431233,
/// `testdata/lv1329*-windows.txt`; the next stage has the structure's
/// again, and version 5 carries the structure's throughout): a
/// highlighted cell the highlight text and highlight colours when the list
/// has the focus ("r0 f1 x2" ffffff d47800, with a parent's colours
/// too), the window text colour and the button face's with
/// LVS_SHOWSELALWAYS without it ("y1 r1 f0 x1" 000000 f0f0f0, whatever
/// the parent set); a cell of a selected row in the Explorer theme the
/// structure's text and CLR_NONE ("E r1 f1 x2" 1020c0 ffffffff, in every
/// cell of the row); any other what the structure held, CLR_DEFAULT
/// resolved to the window text colour and the window's ("r0" 000000
/// ffffff, "l1 r0" the list's c06010 and ffffff, "r3" 000000 ffffff for
/// the parent's CLR_DEFAULT, "h0 r0" 000000 and CLR_NONE kept).
/// `highlight` is the colour the cell was highlighted with, `focused`
/// whether the list has the focus.
pub(super) fn report_drawn_colours(held: (u32, u32), highlight: Option<u32>, focused: bool, explorer_selection: bool) -> (u32, u32) {
    use crate::win32::gdi::sys_color;
    use crate::win32::gfx::rgb_to_colorref;
    let system = |index: u32| rgb_to_colorref(sys_color(index));
    if let Some(fill) = highlight {
        return (system(if focused { 14 } else { 8 }), rgb_to_colorref(fill));
    }
    let text = if held.0 == CLR_DEFAULT { system(8) } else { held.0 };
    if explorer_selection {
        return (text, CLR_NONE);
    }
    (text, if held.1 == CLR_DEFAULT { system(5) } else { held.1 })
}

/// Where a report row's label's highlight would end without version 6's
/// Explorer theme (#1263: its focus rectangle and fill are measured
/// from there).
fn plain_text_right(layout: &mut super::listview_report::ReportLayout<'_>, row: i32, width: i32) -> i32 {
    let explorer = layout.explorer;
    layout.explorer = false;
    let plain = layout.item(row, width).text.right;
    layout.explorer = explorer;
    plain
}

/// The list shows its selection when it has not the focus too.
pub(super) const LVS_SHOWSELALWAYS: u32 = 0x8;

/// Whether an item's custom-draw stages carry CDIS_SELECTED, in every
/// view and both versions of comctl32 (#2326; lv2325.c "selected", item
/// 1 of three selected): with LVS_SHOWSELALWAYS every item, selected or
/// not, with the focus or without ("state 201" of all three, none
/// selected); without it only a selected item while the list has the
/// focus ("state 200" of all three without the focus, "201" of item 1
/// with it). (Version 6's Explorer theme, which shows the selection
/// without the focus too, is not measured and keeps the item's own.)
fn drawn_selected(selected: bool, focused: bool, show_always: bool, explorer: bool) -> bool {
    show_always || (selected && (focused || explorer))
}

/// What a selected item is highlighted with (#620): the highlight colour
/// when the list has the focus; else the button face's with
/// LVS_SHOWSELALWAYS, nothing without, as Windows draws it.
fn selection_colour(focused: bool, show_always: bool) -> Option<u32> {
    use crate::win32::gdi::sys_color;
    if focused {
        Some(sys_color(13))
    } else {
        show_always.then(|| sys_color(15))
    }
}

/// What a report view's cell of a row is highlighted with, if anything
/// (#620): a selected row's label (`first`), and with
/// LVS_EX_FULLROWSELECT each of its cells (`selection_colour`).
/// `selected` is the row's CDIS_SELECTED as the parent's custom drawing
/// left it.
fn row_highlight(first: bool, full_row: bool, selected: bool, focused: bool, show_always: bool) -> Option<u32> {
    if selected && (first || full_row) { selection_colour(focused, show_always) } else { None }
}

/// The focus rectangle of a report row's focused item (#1263; Windows
/// Server 2025 and 2022, `scripts/windows-oracle/lv1066.c` round lv1263,
/// run 50880877267, `testdata/lv1263*-windows.txt`), both versions alike
/// but for the Explorer theme: the highlight's rectangle, selected or
/// not, from the label's left to the select bounds' right over the row's
/// height (`plain`: the select bounds as without the Explorer theme;
/// "Item 0" in a row 19..35: 2 19 43 35, after an image 18 19 59 36, an
/// empty text 2 19 49 35, a long one to the column's end, 100); with
/// LVS_EX_FULLROWSELECT from the label's left to the row's end (18 21 100
/// 38; two columns to 200). Version 6's Explorer theme a pixel inside
/// the row's top and bottom, from a pixel right of the label's left to 3
/// short of the select bounds' right without it ("E" 5 25 42 42 of 4 24
/// 45 43; an empty text 5 25 48 42; a long one 5 25 97 42); with
/// LVS_EX_FULLROWSELECT from a pixel right of the row's left to a pixel
/// short of its end (1 25 99 42).
fn report_focus_rect(rects: &ItemRects, plain: i32, explorer: bool, full_row: bool) -> crate::win32::gfx::Rect {
    use crate::win32::gfx::Rect;
    let (b, left) = (rects.bounds, rects.label.left);
    match (explorer, full_row) {
        (false, false) => Rect::new(left, b.top, plain, b.bottom),
        (false, true) => Rect::new(left, b.top, b.right, b.bottom),
        (true, false) => Rect::new(left + 1, b.top + 1, plain - 3, b.bottom - 1),
        (true, true) => Rect::new(b.left + 1, b.top + 1, b.right - 1, b.bottom - 1),
    }
}

/// The focus rectangle of a focused item in the list, small icon and
/// large icon views (#1273; Windows Server 2025, `scripts/windows-oracle/
/// lv1066.c` rounds lv1263 and lv1273, runs 50880877267 and 50884900474,
/// `testdata/lv1263*-windows.txt`, `lv1273*-windows.txt`), selected or
/// not, both versions: what the highlight fills, the label's text and
/// its margins ("Vsmall f1 x3": label 0 0 37 16, frame 0..36 x 0..15;
/// large icons the whole wrapped label of the focused item, "Vicon t4":
/// 0 6 43 68; a list's to its label's right at most, "Vlist t4" 0 0 96
/// 16), images and state images left of it. Version 6's Explorer theme:
/// the bounds a pixel in on each side ("Vsmall E S16": bounds 2 2 59 21,
/// frame 3..57 x 3..19; "Vicon E L32" 0 0 74 54, 1..72 x 1..52). An
/// empty label: a list's frame as ever (43 wide, "Vlist t0" 0..42), but
/// none in the icon views, themed or not ("Vsmall t0", "Vicon E t0").
/// `highlight`: `highlight_rect`.
fn icon_focus_rect(bounds: crate::win32::gfx::Rect, highlight: crate::win32::gfx::Rect, view: u32, explorer: bool, empty: bool) -> Option<crate::win32::gfx::Rect> {
    if empty && view != LVS_LIST {
        return None;
    }
    let b = bounds;
    Some(if explorer { crate::win32::gfx::Rect::new(b.left + 1, b.top + 1, b.right - 1, b.bottom - 1) } else { highlight })
}

/// What a selected item's highlight fills in the list, small icon and
/// large icon views (#1273): its label's text rectangle, but in the list
/// view the text and 4 from the label's left (not the 12 a hit test
/// finds the label in, #886), at most to the label's right, an empty
/// text taken as 39 wide as in report view (lv1263 "Vlist f1 x2": the
/// highlight and the frame 0..36 of a label 0 0 96 16, "Item 0" 33 wide;
/// lv1273 "Vlist t0" 0..42, "Vlist S16 t0" 16..58, "Vlist t4" to 95).
/// `text_width`: the label's text's.
fn highlight_rect(rects: &ItemRects, view: u32, text_width: i32) -> crate::win32::gfx::Rect {
    let t = rects.text;
    if view != LVS_LIST {
        return t;
    }
    let width = if text_width == 0 { EMPTY_LABEL_WIDTH } else { text_width };
    crate::win32::gfx::Rect::new(t.left, t.top, (t.left + width + LIST_LABEL_MARGINS).min(rects.label.right), t.bottom)
}

/// DrawFocusRect's dotted frame as a list draws it (#1263, lv1263; #1286,
/// lv1286): every pixel of `rect`'s edge whose x + y in the client area,
/// and in version 6 the view's origin across (LVM_GETORIGIN's x: the
/// rows' dots shift by one each pixel the view is scrolled across, icons
/// put 1 or 19 to the left of their cell and a report's columns scrolled
/// alike), is odd inverted (black on the window's white, ff872b on the
/// highlight's 0078d4), each once; the parts outside the client area left
/// out. Version 5's phase also moves with the scroll, and with an icon
/// item's place, differently (not measured into OTW: lv1286's lines).
pub(super) fn dotted_frame(p: &mut user::Painter<'_>, rect: crate::win32::gfx::Rect, origin: i32) {
    if rect.right <= rect.left || rect.bottom <= rect.top {
        return;
    }
    let (right, bottom) = (rect.right - 1, rect.bottom - 1);
    let mut dots: Vec<(i32, i32)> = (rect.left..=right).flat_map(|x| [(x, rect.top), (x, bottom)]).collect();
    dots.extend((rect.top..=bottom).flat_map(|y| [(rect.left, y), (right, y)]));
    dots.sort_unstable();
    dots.dedup();
    for (x, y) in dots.into_iter().filter(|(x, y)| (x + y + origin) & 1 == 1) {
        let at = (p.place(x, 1) + p.ox, y + p.oy);
        if let Some(under) = p.surface.get(at.0, at.1) {
            p.pixel(x, y, (under ^ 0xFF_FFFF) & 0xFF_FFFF);
        }
    }
}

/// How far the view is scrolled across for the dots' phase (`dotted_frame`):
/// LVM_GETORIGIN's x (a report's pixels across, a list's columns of
/// pixels, icons' origin), in both versions (#1352: version 5's report
/// scrolled 1, 2, 4 across puts them on the even, odd, odd pixels, its
/// icons with the view 1, 2, 3, 4 across even, odd, even, odd; where an
/// item is put does not move them, version 5's origin staying 0 where
/// version 6's moves).
fn dots_origin(ctx: &ApiContext, hwnd: u32, view: u32) -> i32 {
    match view {
        LVS_REPORT => with_list(ctx, hwnd, |list| list.left as i32),
        LVS_LIST => {
            let font = ListFont::of(ctx, hwnd);
            let widest = [icon_widest(ctx, hwnd, LVS_LIST, &font)];
            let column = IconLayout::of(ctx, hwnd, LVS_LIST, &font, &widest).cell.0;
            with_list(ctx, hwnd, |list| list.scrolled).saturating_mul(column)
        }
        _ => origin_answer(ctx, hwnd).0,
    }
}

/// The report view: the column titles of a list without its header
/// window, then each row shown, column by column in the header's order:
/// the first column's checkbox, small image and label (highlighted when
/// selected), the others' subitems.
///
/// The parent custom-draws it as on Windows (NM_CUSTOMDRAW with an
/// NMLVCUSTOMDRAW, #609): the whole first (CDDS_PREPAINT); answered
/// CDRF_NOTIFYITEMDRAW, each row (CDDS_ITEMPREPAINT: its index, bounds,
/// state and lParam), which it may draw itself (CDRF_SKIPDEFAULT) or in
/// its colours (clrText, clrTextBk) and font (CDRF_NEWFONT: the DC's);
/// answered CDRF_NOTIFYSUBITEMDRAW, each of the row's cells (the stage
/// with CDDS_SUBITEM, iSubItem, the cell) likewise; CDRF_NOTIFYPOSTPAINT
/// after each (CDDS_ITEMPOSTPAINT) and the whole (CDDS_POSTPAINT).
/// WinForms' OwnerDraw ListView draws its items there (DrawItem,
/// DrawSubItem), and colours them (ListViewItem.ForeColor, BackColor).
pub(super) fn paint_list(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32) {
    use crate::win32::{
        gdi::sys_color,
        gfx::Rect,
        header::{dc_font_colour, CDDS_ITEMPOSTPAINT, CDDS_ITEMPREPAINT, CDDS_POSTPAINT, CDDS_PREPAINT, CDIS_SELECTED, CDRF_NEWFONT, CDRF_NOTIFYITEMDRAW, CDRF_NOTIFYPOSTPAINT, CDRF_SKIPDEFAULT},
    };
    let view = view_of(ctx, hwnd);
    if view != LVS_REPORT {
        return paint_icons(ctx, memory, hwnd, view);
    }
    // The column header is a window of its own (#534), over the rows'
    // top; a list without one draws its titles itself.
    ensure_header(ctx, memory, hwnd);
    layout_header(ctx, memory, hwnd);
    let own_titles = header_of(ctx, hwnd) == 0;
    let small_images = with_list(ctx, hwnd, |list| list.images[1]);
    let ps = user::scratch(ctx, 80);
    let hdc = user::begin_paint(ctx, memory, hwnd, ps);
    let (width, height) = client_size(ctx, hwnd);
    let font = ListFont::of(ctx, hwnd);
    let rows = visible_rows(ctx, hwnd);
    // Only the rows shown are copied (a virtual list's others do not
    // exist), and the parent gives the texts it keeps itself. The last
    // row shown in part is drawn too (#2326; lv2325.c "asks", a client
    // area 196 high: version 5 draws rows 0 to 10, ten whole ones and 7
    // pixels of the eleventh; 172 high, nine rows exactly, 0 to 8).
    let drawn_rows = rows_drawn(ctx, hwnd);
    let (columns_kept, top, mut shown, background) = with_list(ctx, hwnd, |list| {
        let shown: Vec<ListItem> = (list.top..(list.top + drawn_rows).min(list.items.len())).filter_map(|i| list.items.get(i)).collect();
        (list.columns.clone(), list.top, shown, list.bk_colour)
    });
    let columns = columns_kept.len().max(1);
    let owner_data = with_list(ctx, hwnd, |list| list.items.is_virtual());
    let mut layout = report_layout(ctx, hwnd, &columns_kept);
    let callback_mask = with_list(ctx, hwnd, |list| list.callback_mask);
    let focused = ctx.shared.borrow().gui.focus_hwnd == hwnd;
    let themed = ctx.shared.borrow().uxtheme.themed;
    let (header, row_height, list_width) = (layout.header, layout.row_height, layout.list_width);
    let client = Rect::new(0, 0, width, height);
    {
        let mut shared = ctx.shared.borrow_mut();
        user::with_painter(&mut shared, hwnd, true, |p| {
            // LVM_SETBKCOLOR's colour (CLR_NONE: none).
            match background {
                Some(CLR_NONE) => {}
                Some(colour) => p.fill(client, custom_colour(colour).unwrap_or(sys_color(5))),
                None => p.fill(client, sys_color(5)),
            }
            // Column headers.
            let mut x = -layout.left;
            if header > 0 && own_titles {
                for &index in &layout.order {
                    let column_width = columns_kept[index].1;
                    let cell = Rect::new(x, 0, (x + column_width).min(list_width), header);
                    p.fill(cell, sys_color(15));
                    p.raised_button(cell);
                    x += column_width;
                }
                if x < list_width {
                    let rest = Rect::new(x, 0, list_width, header);
                    p.fill(rest, sys_color(15));
                    p.raised_button(rest);
                }
            }
        });
    }
    if own_titles {
        draw_texts(ctx, memory, hwnd, hdc, &font, &title_texts(&layout, &font));
    }
    let draw = ListDraw::begin(ctx, memory, hwnd, hdc);
    let show_always = ctx.shared.borrow().gui.window(hwnd).is_some_and(|w| w.style & LVS_SHOWSELALWAYS != 0);
    let (list_colours, full_row, hide_focus) = with_list(ctx, hwnd, |list| ((list.text_colour.unwrap_or(CLR_DEFAULT), list.text_bk_colour.unwrap_or(CLR_DEFAULT)), list.ex_style & LVS_EX_FULLROWSELECT != 0, list.hide_focus));
    let ask = |memory: &mut dyn GuestMemory, stage: u32, rect: Rect, item: (u32, u32, u64), sub: u32| draw.as_ref().map_or(0, |d| d.ask(ctx, memory, stage, rect, item, sub));
    let cues = keyboard_cues(ctx, hwnd);
    let owner_drawn = listview_ownerdraw::owner_drawn(ctx, hwnd);
    let flags = ask(memory, CDDS_PREPAINT, client, (0, 0, 0), 0);
    // A list that asks its parent for its items tells it the rows it is
    // about to ask for: the top one to the one after the whole rows
    // shown (`notify_cache_hint`), of the rows there are; version 5 from
    // the row that would be under the header (`hinted_rows`, #2394).
    if owner_data && !shown.is_empty() {
        let total = with_list(ctx, hwnd, |list| list.items.len());
        notify_cache_hint(ctx, memory, hwnd, hinted_rows(themed, top, rows, header, row_height, total));
    }
    // The rectangle the item stages carry (`report_draw_rect`).
    let mut last = Rect::new(0, 0, 0, 0);
    if flags & CDRF_SKIPDEFAULT == 0 {
        // Version 6's list that asks its parent for its items draws the
        // row that has the focus after the others, and measures the row
        // that starts at the client's bottom edge without drawing it
        // (#2326; lv2325.c "asks", item 3 focused: rows "0 1 2 4 5 6 7 8
        // 9 3" in a client area 196 high; 195 high, nine rows exactly,
        // row 9 is asked "mask 10 max -1" and "mask 1 max 264" alone,
        // before row 3). Version 5 draws them in order and asks nothing
        // of a row it does not draw.
        let mut sequence: Vec<usize> = (0..shown.len()).collect();
        if owner_data && themed {
            let total = with_list(ctx, hwnd, |list| list.items.len());
            if drawn_rows == rows && top + rows < total {
                sequence.push(rows);
            }
            if let Some(at) = shown.iter().position(|item| item.state & LVIS_FOCUSED != 0) {
                let row = sequence.remove(at);
                sequence.push(row);
            }
        }
        for row in sequence {
            let index = top + row;
            let Some(item) = shown.get_mut(row) else {
                ask_indent(ctx, memory, hwnd, index);
                ask_item(ctx, memory, hwnd, index, LVIF_TEXT, MEASURED_TEXT);
                continue;
            };
            // What the parent keeps of a row is asked when the row is
            // drawn, after the stage that announces it, and a subitem's
            // text before its own stage (#2306; lv2222.c "custom draw
            // every item": "stage 10001 item 2", "LVN_GETDISPINFOA item
            // 2 sub 0 mask 1 max 260", "stage 30001 item 2 ... sub 0",
            // "LVN_GETDISPINFOA item 2 sub 1", "stage 30001 ... sub 1").
            // LVS_SHOWSELALWAYS: every item is drawn as CDIS_SELECTED,
            // selected or not, in both versions (lv2222.c, no item
            // selected: "state 211" of the focused one, "state 201" of
            // the others).
            // (The state's bits the parent keeps that the stage tells
            // of are asked first: `stage_state`, #2356.)
            item.state = stage_state(ctx, memory, hwnd, index, item.state, focused);
            let mut is_selected = item.state & LVIS_SELECTED != 0;
            let state = if drawn_selected(is_selected, focused, show_always, layout.explorer) { CDIS_SELECTED } else { 0 }
                | if item.state & LVIS_FOCUSED != 0 && focused { CDIS_FOCUS } else { 0 }
                | if item.state & LVIS_DROPHILITED != 0 && themed { CDIS_DROPHILITED } else { 0 }
                | cues;
            let mut spec = (index as u32, state, item.lparam);
            if themed {
                last = layout.item(row as i32, 0).bounds;
            }
            let item_flags = match &draw {
                Some(d) if flags & CDRF_NOTIFYITEMDRAW != 0 => {
                    d.reset(memory);
                    dc_font_colour(ctx, hdc, Some((font.handle(), sys_color(8))));
                    let answer = d.ask(ctx, memory, CDDS_ITEMPREPAINT, last, spec, 0);
                    // The state as the parent left it: one clearing
                    // CDIS_SELECTED keeps its own colours (#620).
                    spec.1 = d.state(memory);
                    answer
                }
                _ => 0,
            };
            if item_flags & CDRF_SKIPDEFAULT != 0 {
                continue;
            }
            // The label and image the parent keeps, asked together
            // (#1920). A row of a list that asks for its items: its
            // indent with them and again after, and version 6 its
            // indent and its text to measure before and its state with
            // them (lv2222.c "ownerdata": "mask 13 max 260", "mask 10
            // max -1"; version 6 "mask 10 max -1", "mask 1 max 264",
            // "mask 1b max 260", "mask 10 max -1").
            // The state's bits the parent keeps are asked with them, or
            // alone of an item the list keeps whole (`drawn_row`, #2356),
            // and are what the row is drawn with: its selection, its
            // focus rectangle, its state image.
            if item.is_callback(0) || item.image == I_IMAGECALLBACK || callback_mask != 0 {
                if owner_data && themed {
                    ask_indent(ctx, memory, hwnd, index);
                    ask_item(ctx, memory, hwnd, index, LVIF_TEXT, MEASURED_TEXT);
                }
                let (label, image, state) = drawn_row(ctx, memory, hwnd, index, true);
                ask_indent(ctx, memory, hwnd, index);
                if item.texts.is_empty() {
                    item.texts.push(Vec::new());
                }
                (item.texts[0], item.image, item.state) = (label, image, state);
                is_selected = state & LVIS_SELECTED != 0;
            }
            // The parent draws the row (LVS_OWNERDRAWFIXED, #2845).
            if owner_drawn {
                let bounds = layout.item(row as i32, 0).bounds;
                listview_ownerdraw::draw_row(ctx, memory, hwnd, hdc, font.handle(), (index as u32, item.state, item.lparam), bounds);
                if item_flags & CDRF_NOTIFYPOSTPAINT != 0 {
                    ask(memory, CDDS_ITEMPOSTPAINT, last, spec, 0);
                }
                continue;
            }
            // The row's state image (a program's state list's, by its
            // index).
            let state_image = {
                let index = ((item.state & LVIS_STATEIMAGEMASK) >> 12) as i32;
                (index > 0 && !layout.check_boxes).then(|| list_image(ctx, layout.state_list, index - 1).1).flatten()
            };
            let row_image = list_image(ctx, small_images, item.image).1;
            let label_text = item.texts.first().cloned().unwrap_or_default();
            let label = &label_text[..];
            let rects = layout.item(row as i32, font.width(label));
            let mut cell_font = if item_flags & CDRF_NEWFONT != 0 { ListFont::of_handle(ctx, dc_font_colour(ctx, hdc, None).0).like(&font) } else { ListFont::of(ctx, hwnd) };
            // Version 6's Explorer theme's selection, once over the row's
            // part before its cells (#1284).
            // (A drop target as a selected row; the overlay image:
            // `listview_looks`, #2378.)
            let drop = item.state & LVIS_DROPHILITED != 0;
            let (list_flags, overlay) = overlay_of(ctx, small_images, item.state);
            let theme_selection = (layout.explorer && ((is_selected && spec.1 & CDIS_SELECTED != 0) || drop)).then(|| explorer_selection(focused, show_always));
            if let Some(look) = theme_selection {
                let at = report_selection_rect(&layout.item(row as i32, cell_font.width(label)), layout.first_end(), full_row);
                let mut shared = ctx.shared.borrow_mut();
                user::with_painter(&mut shared, hwnd, true, |p| paint_theme_selection(p, at, look));
            }
            // The highlight's rectangle a focused label is filled over in
            // version 6 (`report_label_fill`): with the Explorer theme from
            // the label's left to 2 short of where it ends without it
            // (lv1318 "Vreport O S16 d1 E h2 f1 x3" 20..58 of 20..60).
            let fill_text = {
                let rects = layout.item(row as i32, cell_font.width(label));
                let plain = plain_text_right(&mut layout, row as i32, cell_font.width(label));
                if layout.explorer { Rect::new(rects.text.left, rects.text.top, plain - 2, rects.text.bottom) } else { rects.text }
            };
            for &sub in &layout.order {
                let cell = layout.cell(row as i32, sub).unwrap_or(rects.bounds);
                let cd_cell = report_draw_rect(themed, layout.explorer, cell, (sub == 0).then_some(rects.icon.left));
                // (Under a callback mask the state is asked with each
                // subitem: `drawn_subitem`.)
                let mut answered = None;
                if sub != 0 && sub < columns {
                    let (value, state) = drawn_subitem(ctx, memory, hwnd, index, sub, item.is_callback(sub));
                    answered = state;
                    if let Some(value) = value {
                        if item.texts.len() <= sub {
                            item.texts.resize(sub + 1, Vec::new());
                        }
                        item.texts[sub] = value;
                    }
                }
                let sub_flags = match &draw {
                    Some(d) if item_flags & CDRF_NOTIFYSUBITEMDRAW != 0 => {
                        last = cd_cell;
                        let flags = d.ask(ctx, memory, CDDS_ITEMPREPAINT | CDDS_SUBITEM, cd_cell, spec, sub as u32);
                        spec.1 = d.state(memory);
                        if flags & CDRF_NEWFONT != 0 {
                            cell_font = ListFont::of_handle(ctx, dc_font_colour(ctx, hdc, None).0).like(&font);
                        }
                        flags
                    }
                    _ => 0,
                };
                if sub_flags & CDRF_SKIPDEFAULT != 0 {
                    continue;
                }
                // The colours the parent left in the structure (as
                // Windows takes them, CDRF_NEWFONT or not), else the
                // list's.
                let (text, text_bk) = match &draw {
                    Some(d) if flags & CDRF_NOTIFYITEMDRAW != 0 => d.colours(memory),
                    _ => list_colours,
                };
                let (text, text_bk) = (custom_colour(text), label_background(text_bk));
                // The first column's cell: the checkbox, the image, the
                // label highlighted when selected (its text; with
                // LVS_EX_FULLROWSELECT the rest of the row too, #620).
                let first = sub == 0;
                let rects = layout.item(row as i32, cell_font.width(label));
                let selected = is_selected && spec.1 & CDIS_SELECTED != 0;
                // (The Explorer theme's selection drawn already, the
                // label in the text colour on it.)
                // Its subitems are not filled with the text background
                // either (#1318; lv1318 "Vreport O S16 d1 E h2 f1 x2":
                // 98..126 white, the subitem's cell 100..123 among them).
                let covered = theme_selection.is_some();
                // (A subitem a drop target by its own answer under a
                // callback mask: `subitem_lit`, #2396.)
                let (lit_state, lit_text) = if first { (item.state, false) } else { subitem_lit(full_row, item.state, answered) };
                let highlight = lit_colour(row_highlight(first, full_row, selected, focused, show_always), lit_state).filter(|_| !layout.explorer);
                let drop_text = (lit_text && highlight.is_none() && !layout.explorer).then(|| subitem_drop_rect(cell, cell_font.width(item.texts.get(sub).map_or(&[][..], |t| &t[..]))));
                // (Version 6's Explorer theme fills each cell 2 short of
                // its right, lv1318 "Vreport O S16 d1 E h2" 20..97 and
                // 100..121 in columns of 100 and 24.)
                let cell_right = cell.right - if layout.explorer { 2 } else { 0 };
                let label_cell = Rect::new(rects.label.left, cell.top, cell_right, cell.bottom);
                let filled = if first { report_label_fill(themed, full_row, highlight.is_some(), item.state & LVIS_FOCUSED != 0, label_cell, fill_text) } else { Rect::new(cell.left, cell.top, cell_right, cell.bottom) };
                let blend = item_blend(themed, layout.explorer, list_flags, item.state, selected, focused, show_always, cut_background(background));
                {
                    let mut shared = ctx.shared.borrow_mut();
                    user::with_painter(&mut shared, hwnd, true, |p| {
                        if let Some(colour) = text_bk.filter(|_| !covered) {
                            p.fill(filled, colour);
                        }
                        // (#1249; lv1066.c round lv1249, run 50869902850:
                        // the label from its left to its text's end, "S16"
                        // 18..58; with LVS_EX_FULLROWSELECT to the cell's
                        // end, 18..99. The Explorer theme's:
                        // `report_selection_rect`.)
                        if let Some(colour) = highlight {
                            p.fill(if !first { cell } else if full_row { label_cell } else { rects.text }, colour);
                        }
                        if let Some(at) = drop_text {
                            p.fill(at, sys_color(13));
                        }
                        if !first {
                            return;
                        }
                        let y = rects.bounds.top;
                        // The state image (#1236): a program's list's at
                        // `state_left`; the check boxes as boxes, unticked
                        // at index 1 and ticked at 2.
                        if let (Some((width, height)), index) = (layout.state, (item.state & LVIS_STATEIMAGEMASK) >> 12) {
                            let x = layout.state_left();
                            if layout.check_boxes && index != 0 {
                                let check = report_check_box(x, y, row_height, width, themed);
                                paint_checkbox(p, check, index == 2);
                            } else if let Some(image) = &state_image {
                                paint_image(p, x, y + (row_height - height) / 2, image);
                            }
                        }
                        if let (Some((_, ih)), Some(image)) = (layout.image, &row_image) {
                            paint_item_image(p, rects.icon.left, y + (row_height - ih) / 2, image, blend);
                            if let Some(overlay) = &overlay {
                                paint_image(p, rects.icon.left, y + (row_height - ih) / 2, overlay);
                            }
                        }
                    });
                }
                // (On the highlight colour, a drop target's too.)
                let highlighted = highlight == Some(sys_color(13)) || drop_text.is_some();
                // (A highlighted cell's text is the highlight text colour, or
                // with LVS_SHOWSELALWAYS and no focus the window text colour,
                // the parent's colour or not: #1329, lv1329 "y1 r1 f0 x1" and
                // "w1 r1 f0 y1 x1" black text on f0f0f0, both versions.)
                if let Some(text) = cell_text(&layout, &cell_font, row as i32, item, sub, highlighted, text.filter(|_| highlight.is_none())) {
                    draw_texts(ctx, memory, hwnd, hdc, &cell_font, &[text]);
                }
                if sub_flags & CDRF_NOTIFYPOSTPAINT != 0 {
                    // Version 6's post-paint stage carries the colours the
                    // cell was drawn in (`report_drawn_colours`), the
                    // structure's own again after it.
                    let held = if themed { draw.as_ref().map(|d| d.colours(memory)) } else { None };
                    if let (Some(d), Some(held)) = (&draw, held) {
                        d.set_colours(memory, report_drawn_colours(held, highlight, highlighted, theme_selection.is_some()));
                    }
                    ask(memory, CDDS_ITEMPOSTPAINT | CDDS_SUBITEM, cd_cell, spec, sub as u32);
                    if let (Some(d), Some(held)) = (&draw, held) {
                        d.set_colours(memory, held);
                    }
                }
            }
            // The focused item's dotted rectangle, over its cells, while
            // the list has the focus and UISF_HIDEFOCUS is not set
            // (#1263: LVS_SHOWSELALWAYS draws none without the focus).
            if spec.1 & CDIS_FOCUS != 0 && !hide_focus {
                let width = cell_font.width(label);
                let rects = layout.item(row as i32, width);
                let plain = plain_text_right(&mut layout, row as i32, width);
                let frame = report_focus_rect(&rects, plain, layout.explorer, full_row);
                let origin = dots_origin(ctx, hwnd, LVS_REPORT);
                let mut shared = ctx.shared.borrow_mut();
                user::with_painter(&mut shared, hwnd, true, |p| dotted_frame(p, frame, origin));
            }
            if item_flags & CDRF_NOTIFYPOSTPAINT != 0 {
                ask(memory, CDDS_ITEMPOSTPAINT, last, spec, 0);
            }
        }
        // LVS_EX_GRIDLINES' lines, over the rows (`grid_lines`): none
        // for a parent that answers CDRF_SKIPDEFAULT to the first
        // stage, all of them where it answers that to every item, and
        // before the last stage (lv2325.c "grid").
        if with_list(ctx, hwnd, |list| list.ex_style & LVS_EX_GRIDLINES != 0) {
            let (uprights, levels) = grid_lines(&layout, (width, height));
            let mut shared = ctx.shared.borrow_mut();
            user::with_painter(&mut shared, hwnd, true, |p| {
                for x in uprights {
                    p.fill(Rect::new(x, 0, x + 1, height), sys_color(15));
                }
                for y in levels {
                    p.fill(Rect::new(0, y, width, y + 1), sys_color(15));
                }
            });
        }
    }
    if flags & CDRF_NOTIFYPOSTPAINT != 0 {
        ask(memory, CDDS_POSTPAINT, client, (0, 0, 0), 0);
    }
    if let Some(draw) = draw {
        draw.end(ctx);
    }
    paint_marquee(ctx, hwnd);
    user::end_paint(ctx, hwnd, hdc);
    user::free_scratch(ctx, ps);
}
