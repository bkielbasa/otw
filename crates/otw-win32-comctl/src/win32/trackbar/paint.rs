//! Drawing the trackbar: custom draw, the picture of what is where, the channel, ticks, focus and thumb of both versions.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::*;

/// Send the parent NM_CUSTOMDRAW at `stage` for `item` with `rect`; its
/// answer (CDRF_*).
fn custom_draw(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, hdc: u32, stage: u32, item: u32, rect: Rect, state: u32) -> u32 {
    use crate::win32::header::{NMCD_HDC, NMCD_ITEM, NMCD_RECT, NMCD_STAGE, NMCD_STATE, NMCUSTOMDRAW, NM_CUSTOMDRAW};
    let target = with_trackbar(ctx, hwnd, |t| t.notify);
    if !exists(ctx, target) {
        return 0;
    }
    let id = ctx.shared.borrow().gui.window(hwnd).map_or(0, |w| w.id);
    let size = NMCUSTOMDRAW.size(memory.ptr_size() == 8);
    let block = user::scratch(ctx, size);
    if block == 0 {
        return 0;
    }
    let _ = memory.write_bytes(block, &vec![0u8; size as usize]);
    let view = View::new(memory, &NMCUSTOMDRAW, block);
    for (field, value) in [(0, hwnd), (1, id), (2, NM_CUSTOMDRAW), (NMCD_STAGE, stage), (NMCD_HDC, hdc), (NMCD_ITEM, item), (NMCD_STATE, state)] {
        view.set(memory, field, value);
    }
    let _ = crate::win32::gdi::write_rect(memory, view.at(NMCD_RECT), rect);
    let result = user::send(ctx, memory, target, WM_NOTIFY, id, block);
    user::free_scratch(ctx, block);
    result
}

/// What is drawn where, in the client area's own terms.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Picture {
    pub channel: Rect,
    pub thumb: Rect,
    /// The selection's bar inside the channel.
    pub selection: Option<Rect>,
    /// The tick lines: each a rectangle one pixel wide.
    pub ticks: Vec<Rect>,
    /// The selection's ends: the small triangles by its ticks.
    pub marks: Vec<Rect>,
    /// The thumb points this way across (-1 up or left, 1 down or right,
    /// 0: a plain block).
    pub point: i32,
}

/// Where a trackbar's parts are drawn in a client area of `size`. The
/// ticks are 3 long (the two ends 4), a pixel from the thumb's end,
/// below it (right of a vertical one), above with TBS_TOP, both with
/// TBS_BOTH; the selection's ends are marked by small triangles there and
/// its bar fills the channel 3 inside its edges, between the two ticks.
pub fn picture(t: &Trackbar, size: (i32, i32)) -> Picture {
    let g = t.geometry(size);
    let thumb = Rect::new(t.thumb_at, g.top, t.thumb_at + g.width, g.top + g.length);
    let mut ticks = Vec::new();
    let mut marks = Vec::new();
    let both = t.style & TBS_BOTH != 0;
    let first = t.style & TBS_TOP != 0;
    if t.style & TBS_NOTICKS == 0 {
        let mut at: Vec<(i32, bool)> = vec![(t.min, true), (t.max, true)];
        at.extend(t.shown_tics().into_iter().map(|tic| (tic, false)));
        let sel = t.style & TBS_ENABLESELRANGE != 0 && t.sel_end >= t.sel_start && t.sel_start >= t.min && t.sel_end <= t.max;
        for (tic, end) in at {
            let x = t.place_of(&g, tic);
            let long = i32::from(end);
            if both || first {
                ticks.push(Rect::new(x, g.top - 4 - long, x + 1, g.top - 1));
            }
            if both || !first {
                ticks.push(Rect::new(x, thumb.bottom + 1, x + 1, thumb.bottom + 4 + long));
            }
        }
        if sel {
            // The triangles: a pixel wider each line away from the thumb.
            for (x, way) in [(t.place_of(&g, t.sel_start), -1), (t.place_of(&g, t.sel_end), 1)] {
                for i in 0..3 {
                    let (l, r) = if way < 0 { (x - i, x + 1) } else { (x, x + i + 1) };
                    if both || first {
                        marks.push(Rect::new(l, g.top - 2 - i, r, g.top - 1 - i));
                    }
                    if both || !first {
                        marks.push(Rect::new(l, thumb.bottom + 1 + i, r, thumb.bottom + 2 + i));
                    }
                }
            }
        }
    }
    let selection = (t.style & TBS_ENABLESELRANGE != 0 && t.sel_end > t.sel_start).then(|| Rect::new(t.place_of(&g, t.sel_start) + 1, g.channel.top + 3, t.place_of(&g, t.sel_end), g.channel.bottom - 3));
    let point = if both {
        0
    } else if first {
        -1
    } else {
        1
    };
    Picture { channel: t.turned(g.channel), thumb: t.turned(thumb), selection: selection.map(|r| t.turned(r)), ticks: ticks.into_iter().map(|r| t.turned(r)).collect(), marks: marks.into_iter().map(|r| t.turned(r)).collect(), point }
}

/// Drawing in a client area's own terms: `map` turns a client rectangle
/// into the surface's (the DC's mapping and mirroring).
pub struct Canvas<'a, 'b> {
    pub p: &'a mut user::Painter<'b>,
    pub map: &'a dyn Fn(Rect) -> Rect,
}

impl Canvas<'_, '_> {
    pub fn fill(&mut self, r: Rect, colour: Rgb) {
        if r.width() > 0 && r.height() > 0 {
            let d = (self.map)(r);
            self.p.fill(d, colour);
        }
    }

    fn pixel(&mut self, x: i32, y: i32, colour: Rgb) {
        self.fill(Rect::new(x, y, x + 1, y + 1), colour);
    }

    /// Change the pixel at (`x`, `y`) by what is there.
    fn change(&mut self, x: i32, y: i32, how: impl FnOnce(Rgb) -> Rgb) {
        let d = (self.map)(Rect::new(x, y, x + 1, y + 1));
        if let Some(under) = self.p.surface.get(d.left, d.top) {
            self.p.fill(d, how(under & 0xFF_FFFF));
        }
    }
}

/// Half one colour, half the other (rounded down).
pub fn half(a: Rgb, b: Rgb) -> Rgb {
    [16, 8, 0].iter().fold(0, |acc, &s| acc | (((a >> s & 0xFF) + (b >> s & 0xFF)) / 2) << s)
}

/// Draw on DC `hdc` in its client terms.
fn on_dc(ctx: &ApiContext, memory: &mut dyn GuestMemory, hdc: u32, draw: impl FnOnce(&mut Canvas<'_, '_>)) {
    crate::win32::gdi::with_dc(ctx, memory, hdc, |target, dctx| {
        let mut p = user::Painter { surface: target.surface, clip: target.clip.clone(), ox: 0, oy: 0, mirror: None, zoom: Default::default() };
        let map = |r: Rect| dctx.rect(r.left, r.top, r.right, r.bottom);
        draw(&mut Canvas { p: &mut p, map: &map });
    });
}

/// TBS_TRANSPARENTBKGND (version 6, `track1004.c`, "background"): the
/// parent is sent WM_ERASEBKGND (lParam 0), then WM_PRINTCLIENT
/// (PRF_CLIENT), with the DC's viewport origin moved by the control's
/// place in the parent's client area (-10,-10 for a control at 10,10),
/// so the parent's picture lands under the control.
fn parent_background(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, hdc: u32) {
    const WM_PRINTCLIENT: u32 = 0x0318;
    const PRF_CLIENT: u32 = 0x4;
    let (parent, offset) = {
        let shared = ctx.shared.borrow();
        let Some(parent) = shared.gui.window(hwnd).map(|w| w.parent).filter(|&p| p != 0) else { return };
        let (cx, cy) = user::client_screen_origin(&shared.gui, hwnd);
        let (px, py) = user::client_screen_origin(&shared.gui, parent);
        (parent, (cx - px, cy - py))
    };
    let Some(saved) = ctx.shared.borrow().gdi.dcs.get(&hdc).map(|dc| dc.attrs.viewport_org) else { return };
    let set = |org: (i32, i32)| {
        if let Some(dc) = ctx.shared.borrow_mut().gdi.dcs.get_mut(&hdc) {
            dc.attrs.viewport_org = org;
        }
    };
    set((saved.0 - offset.0, saved.1 - offset.1));
    user::send(ctx, memory, parent, user::WM_ERASEBKGND, hdc, 0);
    user::send(ctx, memory, parent, WM_PRINTCLIENT, hdc, PRF_CLIENT);
    set(saved);
}

/// Paint it, through BeginPaint (`given` None) or into a DC given with
/// WM_PAINT or WM_PRINTCLIENT (`track1004.c`, "print": the same pixels;
/// the window is left as invalid as it was). The parent is sent
/// WM_CTLCOLORSTATIC first (lParam the control; its brush is not used,
/// the background is COLOR_BTNFACE in both versions), then with
/// TBS_TRANSPARENTBKGND in version 6 asked for its own background, then
/// asked with NM_CUSTOMDRAW: CDDS_PREPAINT, then with CDRF_NOTIFYITEMDRAW
/// the ticks, the channel and the thumb, each of which it may draw itself;
/// CDDS_POSTPAINT when it asks for it.
///
/// Windows (#982, `track982.c`) draws from a bitmap of its own and asks
/// about the items it draws anew only: none when nothing changed since
/// the last paint, the channel and the thumb after a move, all three
/// after a change of range, ticks, selection, size, style, focus or
/// colours. CDDS_POSTPAINT carries the thumb's item and rectangle when
/// the thumb was drawn anew, else item 0 with no rectangle. Version 6
/// says CDIS_SELECTED of a thumb that is held.
pub(super) fn paint(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, given: Option<u32>) {
    let ps = if given.is_none() { user::scratch(ctx, 80) } else { 0 };
    let hdc = match given {
        Some(hdc) => hdc,
        None => user::begin_paint(ctx, memory, hwnd, ps),
    };
    let size = client_size(ctx, hwnd);
    let t = with_trackbar(ctx, hwnd, |t| {
        let copy = t.clone();
        t.dirty = CLEAN;
        copy
    });
    let focused = ctx.shared.borrow().gui.focus_hwnd == hwnd;
    let disabled = !enabled(ctx, hwnd);
    let pic = picture(&t, size);
    let nothing = Rect::new(0, 0, 0, 0);
    let thumb_state = if t.themed && matches!(t.track, Track::Thumb(_)) { CDIS_SELECTED } else { 0 };
    let parent = ctx.shared.borrow().gui.window(hwnd).map_or(0, |w| w.parent);
    if exists(ctx, parent) {
        user::send(ctx, memory, parent, WM_CTLCOLORSTATIC, hdc, hwnd);
    }
    let look = Look { themed: t.themed, vertical: t.vertical(), disabled, focused, pressed: matches!(t.track, Track::Thumb(_)), hot: t.hot };
    if t.themed && t.style & TBS_TRANSPARENTBKGND != 0 {
        parent_background(ctx, memory, hwnd, hdc);
    } else {
        on_dc(ctx, memory, hdc, |c| c.fill(Rect::new(0, 0, size.0, size.1), sys_color(15)));
    }
    let answer = custom_draw(ctx, memory, hwnd, hdc, CDDS_PREPAINT, 0, nothing, if focused { CDIS_FOCUS } else { 0 });
    if answer & CDRF_SKIPDEFAULT == 0 {
        let items = answer & CDRF_NOTIFYITEMDRAW != 0;
        let anew = |item: u32| t.dirty == ALL_DIRTY || (t.dirty == THUMB_DIRTY && item != TBCD_TICS);
        let own = |memory: &mut dyn GuestMemory, item: u32, rect: Rect| {
            let state = if item == TBCD_THUMB { thumb_state } else { 0 };
            items && anew(item) && custom_draw(ctx, memory, hwnd, hdc, CDDS_ITEMPREPAINT, item, rect, state) & CDRF_SKIPDEFAULT != 0
        };
        if !own(memory, TBCD_TICS, nothing) {
            on_dc(ctx, memory, hdc, |c| draw_ticks(c, &pic, &look));
        }
        if !own(memory, TBCD_CHANNEL, pic.channel) {
            on_dc(ctx, memory, hdc, |c| draw_channel(c, &pic, &look));
        }
        if !own(memory, TBCD_THUMB, pic.thumb) && t.style & TBS_NOTHUMB == 0 {
            on_dc(ctx, memory, hdc, |c| draw_thumb(c, &pic, &look));
        }
        if focused {
            on_dc(ctx, memory, hdc, |c| draw_focus(c, size));
        }
        if answer & CDRF_NOTIFYPOSTPAINT != 0 {
            if anew(TBCD_THUMB) {
                custom_draw(ctx, memory, hwnd, hdc, CDDS_POSTPAINT, TBCD_THUMB, pic.thumb, thumb_state);
            } else {
                custom_draw(ctx, memory, hwnd, hdc, CDDS_POSTPAINT, 0, nothing, 0);
            }
        }
    }
    if given.is_none() {
        user::end_paint(ctx, hwnd, hdc);
        user::free_scratch(ctx, ps);
    }
}

/// How the parts are drawn.
#[derive(Clone, Copy, Debug, Default)]
pub struct Look {
    /// Version 6: the theme's parts (TKP_*).
    pub themed: bool,
    pub vertical: bool,
    pub disabled: bool,
    pub focused: bool,
    pub pressed: bool,
    pub hot: bool,
}

impl Look {
    /// A part's colour in the built-in visual style: its fill, else its
    /// outline.
    pub(super) fn part(&self, part: i32, state: i32) -> (Rgb, Rgb) {
        use crate::win32::uxtheme::look::{look, Class};
        let Some(found) = look(Class::TrackBar, part, state) else { return (0, 0) };
        let fill = found.fill.or(found.border).unwrap_or(0);
        (fill, found.border.unwrap_or(fill))
    }

    /// TUS_NORMAL, TUS_HOT, TUS_PRESSED, TUS_FOCUSED, TUS_DISABLED.
    fn thumb_state(&self) -> i32 {
        if self.disabled {
            5
        } else if self.pressed {
            3
        } else if self.hot {
            2
        } else if self.focused {
            4
        } else {
            1
        }
    }
}

/// The ticks and the selection's triangles: version 5 in COLOR_BTNTEXT
/// (COLOR_BTNSHADOW disabled); version 6 the ticks in TKP_TICS's
/// (TKP_TICSVERT's) colour, disabled too, the triangles in
/// COLOR_BTNTEXT (`trackbar916v6-windows.txt`, `track1004v6.txt`).
pub fn draw_ticks(c: &mut Canvas<'_, '_>, pic: &Picture, look: &Look) {
    let plain = sys_color(if look.disabled && !look.themed { 16 } else { 18 });
    let ticks = if look.themed { look.part(if look.vertical { 10 } else { 9 }, 1).0 } else { plain };
    for tick in &pic.ticks {
        c.fill(*tick, ticks);
    }
    for mark in &pic.marks {
        c.fill(*mark, plain);
    }
}

/// The channel: version 5 sunken in COLOR_WINDOW; version 6 a square
/// ring in TKP_TRACK's (TKP_TRACKVERT's) outline round its fill, the same
/// disabled. The selection's bar in COLOR_HIGHLIGHT in both.
pub fn draw_channel(c: &mut Canvas<'_, '_>, pic: &Picture, look: &Look) {
    let r = pic.channel;
    if look.themed {
        let (fill, ring) = look.part(if look.vertical { 2 } else { 1 }, 1);
        c.fill(r, ring);
        c.fill(Rect::new(r.left + 1, r.top + 1, r.right - 1, r.bottom - 1), fill);
    } else {
        c.fill(r, sys_color(5));
        c.p.sunken((c.map)(r));
    }
    if let Some(sel) = pic.selection {
        c.fill(sel, sys_color(13));
    }
}

/// The dotted focus rectangle round the control: every other pixel of
/// its edge inverted, those whose x + y is odd (DrawFocusRect's; 0f0f0f
/// on f0f0f0 in `track1004.c`'s pictures, both versions).
pub fn draw_focus(c: &mut Canvas<'_, '_>, size: (i32, i32)) {
    let (w, h) = size;
    let mut dots: Vec<(i32, i32)> = (0..w).flat_map(|x| [(x, 0), (x, h - 1)]).collect();
    dots.extend((1..h - 1).flat_map(|y| [(0, y), (w - 1, y)]));
    dots.sort_unstable();
    dots.dedup();
    for (x, y) in dots {
        if (x + y) & 1 == 1 {
            c.change(x, y, |under| under ^ 0xFF_FFFF);
        }
    }
}

/// Version 6's thumb as the theme draws it (`trackbar916v6-windows.txt`
/// and `track1004v6.txt`): a pointed thumb (TKP_THUMBBOTTOM, TOP, LEFT,
/// RIGHT) 11 x 19, its last five lines towards the point 11, 9, 7, 5 and
/// 3 wide with their end pixels half the thumb's colour and half what is
/// under them, at most that size; with TBS_BOTH a block (TKP_THUMB,
/// TKP_THUMBVERT) a pixel shorter and narrower than the rectangle (10 x
/// 21 of 11 x 22, 23 of 24 with a selection range). Each in the middle
/// of the thumb's rectangle, rounded up and left (a TBS_FIXEDLENGTH thumb
/// 15 x 30 is drawn 11 x 19, 2 from its left and 5 from its top).
pub const THUMB_POINTED_V6: (i32, i32) = (THUMB_WIDTH_V6, THUMB_LENGTH_V6);

/// The thumb in its state: version 5 a raised block with a point, version
/// 6 the theme's part (see [`THUMB_POINTED_V6`]).
pub fn draw_thumb(c: &mut Canvas<'_, '_>, pic: &Picture, look: &Look) {
    if !look.themed {
        draw_thumb_v5(c, pic, look);
        return;
    }
    // Along and across: x along, y across.
    let r = if look.vertical { Rect::new(pic.thumb.top, pic.thumb.left, pic.thumb.bottom, pic.thumb.right) } else { pic.thumb };
    let (w, l) = if pic.point == 0 { (r.width() - 1, r.height() - 1) } else { (THUMB_POINTED_V6.0.min(r.width()), THUMB_POINTED_V6.1.min(r.height())) };
    let (left, top) = (r.left + (r.width() - w) / 2, r.top + (r.height() - l) / 2);
    let part = match (look.vertical, pic.point) {
        (false, 0) => 3,
        (false, 1) => 4,
        (false, _) => 5,
        (true, 0) => 6,
        (true, 1) => 8,
        (true, _) => 7,
    };
    let colour = look.part(part, look.thumb_state()).0;
    let taper = if pic.point == 0 { 0 } else { (w / 2).min(l) };
    let vertical = look.vertical;
    for line in 0..l {
        // How far from the point this line is (the point's line 0).
        let from_point = match pic.point {
            1 => l - 1 - line,
            -1 => line,
            _ => l,
        };
        let inset = if from_point < taper { taper - 1 - from_point } else { 0 };
        let tapered = from_point < taper;
        let (x0, x1) = (left + inset, left + w - inset);
        let y = top + line;
        let at = |x: i32| if vertical { (y, x) } else { (x, y) };
        if tapered {
            for x in [x0, x1 - 1] {
                let (px, py) = at(x);
                c.change(px, py, |under| half(colour, under));
            }
            for x in x0 + 1..x1 - 1 {
                let (px, py) = at(x);
                c.pixel(px, py, colour);
            }
        } else {
            let row = if vertical { Rect::new(y, x0, y + 1, x1) } else { Rect::new(x0, y, x1, y + 1) };
            c.fill(row, colour);
        }
    }
}

/// Version 5's thumb: a block, with a point half its width long at the
/// end the ticks are on; an outline round its face, darker while it is
/// held.
fn draw_thumb_v5(c: &mut Canvas<'_, '_>, pic: &Picture, look: &Look) {
    let vertical = look.vertical;
    // Along and across again: the thumb's lines run along.
    let r = if vertical { Rect::new(pic.thumb.top, pic.thumb.left, pic.thumb.bottom, pic.thumb.right) } else { pic.thumb };
    let tip = if pic.point == 0 { 0 } else { r.width() / 2 };
    let face = sys_color(if look.pressed { 22 } else { 15 });
    let edge = sys_color(if look.disabled { 16 } else { 21 });
    // Each line across: how much narrower it is than the block.
    let narrow = |line: i32| -> i32 {
        let from_end = if pic.point > 0 { r.bottom - 1 - line } else { line - r.top };
        if pic.point != 0 && from_end < tip {
            tip - from_end
        } else {
            0
        }
    };
    let mut put = |along0: i32, along1: i32, across: i32, colour| {
        if vertical {
            c.fill(Rect::new(across, along0, across + 1, along1), colour);
        } else {
            c.fill(Rect::new(along0, across, along1, across + 1), colour);
        }
    };
    for line in r.top..r.bottom {
        let n = narrow(line);
        let (l, e) = (r.left + n, r.right - n);
        if e <= l {
            continue;
        }
        let ends = line == r.top || line == r.bottom - 1;
        put(l, e, line, edge);
        if !ends && e - l > 2 {
            // The line before or after is narrower: its end shows as edge.
            let inner = n.max(narrow(line - 1)).max(narrow(line + 1));
            let (il, ie) = (r.left + inner + 1, r.right - inner - 1);
            if ie > il {
                put(il, ie, line, face);
            }
        }
    }
}
