//! A tip's lines, font and size, a balloon's shape, and where the tip goes on the screen.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

/// A balloon's window size (#981: `scripts/windows-oracle/tabs980.c`,
/// run 50505513634, kept as `testdata/tabs980-windows.txt` and
/// `tabs980v6-windows.txt`) for its text `text` (DT_CALCRECT's width and
/// height) in a font `font_height` high, a title `title_width` wide
/// (version 5: in the bold of the tip's font; version 6: in the theme's
/// title font), the title's icon (TTM_SETTITLE's wParam) and
/// TTM_SETMARGIN's margins.
///
/// The text, its title row and the margins above and below make a room
/// `c` high; the window is `c` and 26 + ⌈c / 3⌉ high, but no more than
/// `c` and 40 (version 6: 25 + ⌊(c + 1) / 3⌋, no more than 39): a line
/// of 15 makes a balloon 46 high, two 66, three 85, then 15 more a line.
/// It is 26 wider than the text or title (version 6: 25), the title's
/// icon and the margins either side. Version 5's title row is the font's
/// height (16 with an icon, of any size, when that is more) and 6, its
/// icon and 8 beside the text and title; version 6's row is 22, its icon
/// 16 and 5 (TTI_*_LARGE: 32 and 5), and it has no margins.
pub fn balloon_size(themed: bool, text: (i32, i32), font_height: i32, title_width: Option<i32>, icon: u32, margin: Rect) -> (i32, i32) {
    let margin = if themed { Rect::default() } else { margin };
    let (row, beside) = match (title_width, themed) {
        (None, _) => (0, 0),
        (Some(_), false) => (font_height.max(if icon != 0 { 16 } else { 0 }) + 6, if icon != 0 { 16 + 8 } else { 0 }),
        (Some(_), true) => (BALLOON_TITLE_ROW_V6, if icon == 0 { 0 } else if (4..=6).contains(&icon) { 32 + 5 } else { 16 + 5 }),
    };
    let room = text.1 + row + margin.top + margin.bottom;
    let (over_w, over_h) = if themed { (25, (25 + (room + 1) / 3).min(39)) } else { (26, (26 + (room + 2) / 3).min(40)) };
    (text.0.max(title_width.unwrap_or(0)) + beside + over_w + margin.left + margin.right, room + over_h)
}
/// Where a balloon `size` (its window's) draws its title and text, the
/// rectangle NM_CUSTOMDRAW's CDDS_POSTPAINT tells (#1041; Windows Server
/// 2025 and 2022, `scripts/windows-oracle/tip1041.c`, run 50546953512,
/// kept as `testdata/tip1041-windows.txt` and `tip1041v6-windows.txt`):
/// TTM_ADJUSTRECT's 12, 9, 11 and 8 in from the window's sides and the
/// margins (version 6 has none) inside them; with the stem at the top
/// the whole rectangle moved down so that its top is the window's
/// height less the room `room` (the text, its title row and the
/// margins) and 11 (version 6: 10), the margin's top below that. So it
/// reaches past the window's bottom: "A tip" (a line of 15) in a
/// balloon of 51 x 46 is 12 20 39 48 (version 6, 50 x 45: 12 20 39 48),
/// two lines in 176 x 66 12 25 165 74; above its point (the stem at the
/// bottom) 12 9 39 37.
pub fn balloon_text_rect(themed: bool, size: (i32, i32), room: i32, below: bool, margin: Rect) -> Rect {
    let (left, top, right, bottom) = BALLOON_ADJUST;
    let rect = Rect::new(left + margin.left, top + margin.top, size.0 - right - margin.right, size.1 - bottom - margin.bottom);
    if !below {
        return rect;
    }
    let room = room + margin.top + margin.bottom;
    let down = size.1 - room - if themed { 10 } else { 11 } - top;
    rect.offset(0, down)
}

/// A balloon's rectangles (`balloon_text_rect`): the one NM_CUSTOMDRAW
/// tells, where its title is drawn (its icon's room in from the left)
/// and where its text is (under the title row `title_row`; version 6's
/// in line with the title, version 5's at the left). tip1041: "Title"
/// with TTI_INFO in version 5 at 36,28, its text at 12,50; in version
/// 6 at 33,27 and 33,49.
pub fn balloon_layout(themed: bool, size: (i32, i32), text_height: i32, title_row: Option<i32>, icon: u32, below: bool, margin: Rect) -> (Rect, Option<(i32, i32)>, Rect) {
    let rect = balloon_text_rect(themed, size, text_height + title_row.unwrap_or(0), below, margin);
    let indent = balloon_icon_indent(themed, icon, title_row.is_some());
    let mut text = rect;
    let title = title_row.map(|row| {
        text.top += row;
        (rect.left + indent, rect.top)
    });
    if themed {
        text.left += indent;
    }
    (rect, title, text)
}

/// How far right of the text rectangle's left a balloon's title starts
/// for its icon (tip1041: version 5's 16 and 8 for any icon, version 6's
/// 16 and 5, 32 and 5 for TTI_*_LARGE); version 6's text under it too.
fn balloon_icon_indent(themed: bool, icon: u32, titled: bool) -> i32 {
    match (titled, icon, themed) {
        (false, _, _) | (_, 0, _) => 0,
        (_, _, false) => 16 + 8,
        (_, 4..=6, true) => 32 + 5,
        _ => 16 + 5,
    }
}

/// The text a tool shows (Wine's TOOLTIPS_GetTipText): its own, a
/// resource, or asked for; cut at a tab unless TTS_NOPREFIX.
pub fn tip_text(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, index: usize) -> Vec<u16> {
    let Some(tool) = with_tip(ctx, hwnd, |t| t.tools.get(index).cloned()) else { return Vec::new() };
    let mut text = match &tool.text {
        TipText::None => Vec::new(),
        TipText::Resource(id) => load_string(ctx, memory, tool.hinst, *id),
        TipText::Callback => get_dispinfo(ctx, memory, hwnd, index),
        TipText::Units(units) => units.iter().copied().take(INFOTIPSIZE - 1).collect(),
    };
    if style_of(ctx, hwnd) & TTS_NOPREFIX == 0 {
        if let Some(tab) = text.iter().position(|&u| u == u16::from(b'\t')) {
            text.truncate(tab);
        }
    }
    text
}

/// The lines of a tip: broken at each line feed (a carriage return before
/// it dropped), and with `max_width` where a line would be wider; '&'
/// prefixes taken out unless `no_prefix` ("&&" is one '&'). Version 5
/// breaks as DrawText (DT_EXTERNALLEADING, DT_WORDBREAK with a width):
/// between words, a word wider alone whole. Version 6 (`cut`) cuts its
/// own lines (`cut_line`).
pub fn tip_lines(text: &[u16], width_of: &mut dyn FnMut(&[u16]) -> i32, max_width: Option<i32>, no_prefix: bool, cut: bool) -> Vec<Vec<u16>> {
    let amp = u16::from(b'&');
    let mut shown = Vec::with_capacity(text.len());
    let mut i = 0;
    while i < text.len() {
        if !no_prefix && text[i] == amp {
            i += 1;
            if i < text.len() {
                shown.push(text[i]);
            }
        } else {
            shown.push(text[i]);
        }
        i += 1;
    }
    let mut lines = Vec::new();
    for paragraph in shown.split(|&u| u == u16::from(b'\n')) {
        let paragraph: &[u16] = match paragraph.last() {
            Some(&u) if u == u16::from(b'\r') => &paragraph[..paragraph.len() - 1],
            _ => paragraph,
        };
        let Some(max) = max_width else {
            lines.push(paragraph.to_vec());
            continue;
        };
        if cut {
            let mut rest = paragraph;
            loop {
                let end = cut_line(rest, width_of, max);
                lines.push(rest[..end].to_vec());
                rest = &rest[end..];
                // (The space it broke at starts no line.)
                if rest.first() == Some(&u16::from(b' ')) {
                    rest = &rest[1..];
                }
                if rest.is_empty() {
                    break;
                }
            }
            continue;
        }
        let mut line: Vec<u16> = Vec::new();
        for word in paragraph.split(|&u| u == u16::from(b' ')) {
            if line.is_empty() {
                line.extend_from_slice(word);
                continue;
            }
            let mut candidate = line.clone();
            candidate.push(u16::from(b' '));
            candidate.extend_from_slice(word);
            if width_of(&candidate) <= max {
                line = candidate;
            } else {
                lines.push(core::mem::take(&mut line));
                line.extend_from_slice(word);
            }
        }
        lines.push(line);
    }
    lines
}

/// How much of `rest` version 6's next line takes (#1003). comctl32 6
/// measures the whole rest on one line (DT_CALCRECT | DT_SINGLELINE) and,
/// while it is wider than `max`, drops its last word (up to the last
/// space), and when one word is left its last character, one at a time:
/// "A long tip that the maximum ..." at 100 is "A long tip that the"
/// (96), and at 40 "maximum" (54) is cut to "maxim" (36) and "um" starts
/// the next line (`scripts/windows-oracle/tips1003.c`, run 50509662092;
/// DrawText's DT_WORDBREAK makes other lines, up to 99 wide at 100).
fn cut_line(rest: &[u16], width_of: &mut dyn FnMut(&[u16]) -> i32, max: i32) -> usize {
    let mut end = rest.len();
    while end > 1 && width_of(&rest[..end]) > max {
        end = match rest[..end].iter().rposition(|&u| u == u16::from(b' ')) {
            Some(space) if space > 0 => space,
            _ => end - 1,
        };
    }
    end.max(1).min(rest.len())
}

/// The face a tip is drawn in (the status font's size) and its title's.
pub(super) fn faces() -> (&'static gfx::FontFace, &'static gfx::FontFace) {
    (gfx::pick_face(13, false), gfx::pick_face(13, true))
}

/// The font a tip's text is measured and drawn in (#885): the one
/// WM_SETFONT gave it, else the GUI face. A TrueType font's line is
/// TextOut's in comctl32 version 5 and DrawText's, kerned, in version 6
/// (LABELS guest on Windows, run 50375896949: "AVATAR To office" in
/// DejaVu Sans 16 inks 135 pixels in a version 5 tip, as wide as
/// GetTextExtentPoint32W's 136 and 6, and 127 in a version 6 one, as
/// wide as DT_CALCRECT's 128 and 13).
pub(super) fn tip_font(ctx: &ApiContext, hwnd: u32) -> LabelFont {
    let font = LabelFont::of(ctx, with_tip(ctx, hwnd, |t| t.font));
    if ctx.shared.borrow().uxtheme.themed {
        font.drawn()
    } else {
        font
    }
}

/// What a tip without a title or a balloon's stem has round its text
/// inside its border (left, top, right, bottom), and what TTM_ADJUSTRECT
/// puts round a text rectangle. Windows' (#885; LABELS guests, run
/// 50394543470, a line of 19 in DejaVu Sans 16): a comctl32 version 5
/// tip's window is its text and 6 wide and a line and 4 high, a version
/// 6 one's its text and 13 and a line and 5; TTM_ADJUSTRECT makes
/// (100,100)-(200,120) (97,98)-(202,121) in version 5 and
/// (94,98)-(205,121) in version 6.
pub(super) fn plain_margins(ctx: &ApiContext) -> ((i32, i32, i32, i32), (i32, i32, i32, i32)) {
    if ctx.shared.borrow().uxtheme.themed {
        ((5, 1, 6, 2), (6, 2, 5, 1))
    } else {
        ((2, 1, 2, 1), (3, 2, 2, 1))
    }
}

/// A tip's text laid out: its lines, the text's width and height
/// (DrawText's DT_CALCRECT) in the tip's font.
pub(super) fn layout_text(ctx: &ApiContext, hwnd: u32, text: &[u16]) -> (Vec<Vec<u16>>, i32, i32) {
    layout_text_in(ctx, hwnd, text, tip_font(ctx, hwnd))
}

/// `layout_text` in `font` (one the tool's window gave, #1013).
fn layout_text_in(ctx: &ApiContext, hwnd: u32, text: &[u16], font: LabelFont) -> (Vec<Vec<u16>>, i32, i32) {
    let (max_width, no_prefix) = (with_tip(ctx, hwnd, |t| t.max_width), style_of(ctx, hwnd) & TTS_NOPREFIX != 0);
    let mut width_of = |units: &[u16]| font.width(ctx, units);
    let themed = ctx.shared.borrow().uxtheme.themed;
    let lines = tip_lines(text, &mut width_of, (max_width > -1).then_some(max_width), no_prefix, themed);
    let width = lines.iter().map(|l| font.width(ctx, l)).max().unwrap_or(0);
    let height = lines.len() as i32 * font.height();
    (lines, width, height)
}

/// The lines a tip draws. Version 6 cuts them again as it draws them,
/// at its widest line and 2 (#1003: "The quick brown fox ..." at 60 is
/// sized for eight lines, "fence" and "again" two, and drawn in seven,
/// "fence again" 64 wide in the text's 62: `tips1003.c`, run
/// 50510467198, its DrawTextW calls while painting).
pub(super) fn drawn_lines(ctx: &ApiContext, hwnd: u32, text: &[u16]) -> (Vec<Vec<u16>>, i32, i32) {
    let (lines, width, height) = layout_text(ctx, hwnd, text);
    let max_width = with_tip(ctx, hwnd, |t| t.max_width);
    if !ctx.shared.borrow().uxtheme.themed || max_width < 0 {
        return (lines, width, height);
    }
    let font = tip_font(ctx, hwnd);
    let mut width_of = |units: &[u16]| font.width(ctx, units);
    let lines = tip_lines(text, &mut width_of, Some(width + 2), style_of(ctx, hwnd) & TTS_NOPREFIX != 0, true);
    let height = lines.len() as i32 * font.height();
    (lines, width, height)
}

/// A balloon title's width: in version 5 in bold, in version 6 in the
/// theme's title font (`BALLOON_TITLE_FACE_V6`).
pub(super) fn title_width(ctx: &ApiContext, title: &[u16], themed: bool) -> i32 {
    let face = if themed { gfx::pick_face(BALLOON_TITLE_FACE_V6, false) } else { faces().1 };
    FaceLine::new(ctx, face, title).width(face)
}

/// A balloon's title row's height (`balloon_size`).
pub(super) fn balloon_title_row(ctx: &ApiContext, hwnd: u32, themed: bool) -> i32 {
    if themed {
        return BALLOON_TITLE_ROW_V6;
    }
    let icon = with_tip(ctx, hwnd, |t| t.title_icon);
    tip_font(ctx, hwnd).height().max(if icon != 0 { 16 } else { 0 }) + 6
}

/// The tip's client size for its text (Wine's TOOLTIPS_CalcTipSize): the
/// text and the margins; a balloon's (or a titled one's) wider margins,
/// its title above and room for its stem.
pub fn tip_size(ctx: &ApiContext, hwnd: u32) -> (i32, i32) {
    tip_size_for(ctx, hwnd, tip_font(ctx, hwnd), 0)
}

/// `tip_size` with the text measured in `font` and `less` taken off its
/// width and height (#1013).
pub(super) fn tip_size_for(ctx: &ApiContext, hwnd: u32, font: LabelFont, less: i32) -> (i32, i32) {
    let (text, title, margin) = with_tip(ctx, hwnd, |t| (t.text.clone(), t.title.clone(), t.margin));
    let (_, width, height) = layout_text_in(ctx, hwnd, &text, font);
    let (width, height) = (width - less, height - less);
    let balloon = style_of(ctx, hwnd) & TTS_BALLOON != 0;
    if balloon {
        let themed = ctx.shared.borrow().uxtheme.themed;
        let icon = with_tip(ctx, hwnd, |t| t.title_icon);
        return balloon_size(themed, (width, height), tip_font(ctx, hwnd).height(), (!title.is_empty()).then(|| title_width(ctx, &title, themed)), icon, margin);
    }
    if !title.is_empty() {
        let (_, bold) = faces();
        let (title_w, title_h) = if title.is_empty() { (0, 0) } else { (FaceLine::new(ctx, bold, &title).width(bold), bold.height + BALLOON_TITLE_TEXT_SPACING) };
        let (mx, my) = (BALLOON_TEXT_MARGIN, BALLOON_TEXT_MARGIN);
        (width.max(title_w) + 2 * mx + margin.left + margin.right, title_h + height + 2 * my + margin.top + margin.bottom + BALLOON_STEMHEIGHT)
    } else {
        let ((left, top, right, bottom), _) = plain_margins(ctx);
        (width + left + right + margin.left + margin.right, height + top + bottom + margin.top + margin.bottom)
    }
}

/// A tool's rectangle on the screen.
pub(super) fn tool_screen_rect(ctx: &ApiContext, tool: &Tool) -> Rect {
    let shared = ctx.shared.borrow();
    if tool.flags & TTF_IDISHWND != 0 {
        return user::window_screen_rect(&shared.gui, tool.id as u32);
    }
    let (x, y) = user::client_screen_origin(&shared.gui, tool.hwnd);
    tool.rect.offset(x, y)
}

/// The work area (the screen above the taskbar).
pub(super) fn work_area(ctx: &ApiContext) -> Rect {
    let (w, h) = ctx.shared.borrow().gui.screen;
    Rect::new(0, 0, w, h - user::TASKBAR_HEIGHT)
}

/// Where a tip of `size` (its window's) shows for `tool` (Wine's
/// TOOLTIPS_Show): a tracking one at the track position (centred on it
/// with TTF_CENTERTIP; not on the tool unless TTF_ABSOLUTE); else centred
/// below the tool with TTF_CENTERTIP, or `drop` pixels below the pointer
/// (`pointer_drop`); a balloon above it; kept inside the work area, above
/// the tool when it would go past its bottom. Also whether a balloon is
/// below, and its stem's x on the screen.
#[allow(clippy::too_many_arguments)]
pub fn placement(tool: &Tool, tool_rect: Rect, size: (i32, i32), track: Option<(i32, i32)>, cursor: (i32, i32), drop: i32, balloon: bool, work: Rect, screen_height: i32) -> (Rect, bool, i32) {
    let (cx, cy) = size;
    let (mut left, mut top, below, stem);
    if let (Some((tx, ty)), true) = (track, tool.flags & TTF_TRACK != 0) {
        left = tx;
        top = ty;
        stem = tx;
        if tool.flags & TTF_CENTERTIP != 0 {
            left -= cx / 2;
            if !balloon {
                top -= cy / 2;
            }
        }
        // (A balloon put with TTF_ABSOLUTE stays where it is put, past
        // the screen's bottom too: #971, "TTM_TRACKPOSITION 300,740:
        // window 300,740..351,786" on a screen 768 high.)
        let fixed = balloon && tool.flags & TTF_ABSOLUTE != 0;
        below = fixed || ty + cy <= screen_height;
        if !below {
            top -= cy;
        }
        if fixed {
            return (Rect::sized(left, top, cx, cy), below, stem);
        }
        if tool.flags & TTF_ABSOLUTE == 0 {
            if balloon {
                left -= BALLOON_TRACK_INDENT;
            } else if left + cx > tool_rect.left && left < tool_rect.right && top + cy > tool_rect.top && top < tool_rect.bottom {
                // Smart placement: beside the tool, not on it.
                left = tool_rect.right;
            }
        }
    } else if tool.flags & TTF_CENTERTIP != 0 {
        left = (tool_rect.left + tool_rect.right - cx) / 2;
        if balloon {
            stem = tool_rect.left + tool_rect.width() / 2;
            if tool_rect.bottom + cy > screen_height {
                top = tool_rect.top - cy;
                below = false;
            } else {
                top = tool_rect.bottom;
                below = true;
            }
            left = (left - BALLOON_STEMINDENT).max(0);
        } else {
            top = tool_rect.bottom + 2;
            below = true;
            stem = 0;
        }
    } else {
        left = cursor.0;
        top = cursor.1;
        stem = left;
        if balloon {
            if top - cy >= 0 {
                top -= cy;
                below = false;
            } else {
                below = true;
                top += 20;
            }
            left = (left - BALLOON_POINTER_INDENT).max(0);
        } else {
            top += drop;
            below = true;
        }
    }
    let mut rect = Rect::sized(left, top, cx, cy);
    if rect.right > work.right {
        rect.left -= rect.right - work.right + 2;
        rect.right = work.right - 2;
    }
    if rect.left < work.left {
        rect.left = work.left;
    }
    if rect.bottom > work.bottom {
        rect.bottom = tool_rect.top - 2;
        rect.top = rect.bottom - cy;
    }
    (Rect::sized(rect.left, rect.top, cx, cy), below, stem)
}

/// How far left of the pointer a balloon shown for it starts (#1009:
/// `tips1003.c`, runs 50509662092 and 50510136646, comctl32 5 and 6:
/// "tip 284,204..335,250, -16,-46 from the pointer" at 300,250, above it
/// whatever the cursor).
const BALLOON_POINTER_INDENT: i32 = 16;

/// How far below the pointer a tip's window starts (#1009): as far as the
/// cursor reaches below its hot spot. comctl32 (5 and 6 alike) puts the
/// window's corner at the pointer's x and its lowest row's y
/// (`tips1003.c`, runs 50509662092, 50510136646 and 50510467198, Server
/// 2025 and 2022): IDC_ARROW (rows 0 to 18, hot spot 0,0) +18, IDC_IBEAM
/// +8, IDC_HAND +23, IDC_SIZEWE +5; a program's cursor of 32 x 32 with its rows 0 to 9
/// opaque +9, with its hot spot at 0,5 +4, rows 5 to 14 +14, XOR-only
/// rows 0 to 11 +11; not less than 1. The system cursors' are Windows'
/// own (OTW draws its own pictures of them).
pub fn pointer_drop(pointer: &crate::win32::cursor::Pointer) -> i32 {
    use crate::win32::cursor::Shape;
    if let Some(image) = &pointer.image {
        let width = image.width.max(1) as usize;
        let lowest = image.pixels.chunks(width).rposition(|row| row.iter().any(|&p| p >> 24 != 0));
        return lowest.map_or(0, |row| row as i32 - image.hot.1).max(1);
    }
    match pointer.shape {
        Shape::IBeam => 8,
        Shape::Hand | Shape::Help => 23,
        Shape::Cross => 12,
        Shape::Wait | Shape::SizeAll | Shape::SizeNs => 11,
        Shape::No => 7,
        Shape::SizeWe => 5,
        Shape::SizeNwse => 9,
        Shape::SizeNesw => 8,
        // IDC_ARROW, IDC_APPSTARTING, IDC_UPARROW; OLE's drag cursors
        // are the arrow with a page, and no cursor is taken as it.
        _ => 18,
    }
}

/// A balloon's window region (Wine's): a rounded rectangle, its stem a
/// triangle out of the top (below its tool) or the bottom, pointing at
/// `stem` from the window's left.
pub fn balloon_region(width: i32, height: i32, below: bool, stem: i32) -> Region {
    let (body_top, body_bottom) = if below { (BALLOON_STEMHEIGHT, height) } else { (0, height - BALLOON_STEMHEIGHT) };
    let mut region = Region::round_rect(0, body_top, width, body_bottom, BALLOON_ROUNDEDNESS, BALLOON_ROUNDEDNESS);
    // The stem's base and tip.
    let (base_x, base_y, tip_y) = if below {
        let mut b0 = BALLOON_STEMINDENT.max(stem - BALLOON_STEMWIDTH / 2);
        if b0 + BALLOON_STEMWIDTH > width - BALLOON_STEMINDENT {
            b0 = width - BALLOON_STEMINDENT - BALLOON_STEMWIDTH;
        }
        (b0, BALLOON_STEMHEIGHT, 0)
    } else {
        let mut b0 = BALLOON_STEMINDENT.max(stem - BALLOON_STEMWIDTH / 2);
        if b0 + BALLOON_STEMWIDTH > width - BALLOON_STEMINDENT {
            b0 = width - BALLOON_STEMINDENT - BALLOON_STEMWIDTH;
        }
        (b0, height - BALLOON_STEMHEIGHT, height)
    };
    let rows = (base_y - tip_y).abs();
    for step in 0..rows {
        // From the tip (step 0) to the base.
        let y = if below { tip_y + step } else { tip_y - 1 - step };
        let along = step + 1;
        let l = stem + (base_x - stem) * along / rows;
        let r = stem + (base_x + BALLOON_STEMWIDTH - stem) * along / rows;
        let (l, r) = (l.min(r), l.max(r).max(l.min(r) + 1));
        region = region.union_rect(&Rect::new(l, y, r, y + 1));
    }
    region
}
