//! The status bar (`msctls_statusbar32`).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::win32::GuestMemoryAt;

// ── Status bar ──────────────────────────────────────────────────────────

pub(super) const SBARS_SIZEGRIP: u32 = 0x100;
pub(super) const SBT_NOBORDERS: u32 = 0x100;
pub(super) const SBT_OWNERDRAW: u32 = 0x1000;
pub(super) const STATUS_HEIGHT: i32 = 20;
/// What a bar that draws themed measures itself (`status_height`).
pub(super) const STATUS_THEMED_HEIGHT: i32 = 23;

#[derive(Clone, Debug, Default)]
pub struct StatusBar {
    /// Right edges of the parts (-1: to the end).
    pub(super) parts: Vec<i32>,
    /// Each part's text, as UTF-16 (a W program's whole, #717), and its
    /// SBT_* flags.
    pub(super) texts: HashMap<u32, (Vec<u16>, u32)>,
    pub(super) simple: bool,
    simple_text: Vec<u16>,
    /// The SBT_* flags the simple text was set with (SB_GETTEXT answers
    /// them, #1302).
    simple_flags: u32,
    /// The parts SB_SETICON gave an icon (its handle): drawn before the
    /// part's text (#1291), and the tooltip shows the tip of a part with
    /// an icon and no text (#1267).
    icons: HashMap<u32, u32>,
    /// Simple mode's own icon (SB_SETICON -1), apart from the parts'.
    simple_icon: u32,
    /// The value SB_SETTEXT gave each SBT_OWNERDRAW part (its text is
    /// empty), whole (a 64-bit program's pointer too, #1316):
    /// WM_DRAWITEM's itemData, SB_GETTEXT's answer (#1302).
    data: HashMap<u32, u64>,
    /// Whether each part's text (255: the simple text) was cut off when
    /// it was last set or drawn (`decide_cut`).
    cut: HashMap<u32, bool>,
    /// Its parts leave room for a size grip without SBARS_SIZEGRIP:
    /// made in a WS_THICKFRAME parent, not CCS_TOP (`grip_room`).
    sizable_parent: bool,
    /// How high the bar measured itself when it was made and at each
    /// WM_SETFONT, by the theme it had then (`status_height`); neither
    /// SetWindowTheme nor WM_SIZE measures again (#1342).
    height: Option<i32>,
    /// What SB_SETMINHEIGHT gave: the bar is at least this and 2 high
    /// from the next WM_SIZE on (#1343).
    min_height: i32,
    /// The bar is being painted for WM_PRINTCLIENT or WM_PAINT with a DC:
    /// its owner-drawn parts are drawn into the caller's DC afterwards
    /// (#1344).
    printing: bool,
}

pub(super) fn with_status<R>(ctx: &ApiContext, hwnd: u32, f: impl FnOnce(&mut StatusBar) -> R) -> R {
    let mut shared = ctx.shared.borrow_mut();
    f(shared.gui.ext.get_mut::<crate::win32::comctl32::Controls>().status_bars.entry(hwnd).or_default())
}

/// How much a status bar's last part leaves at its right for the size
/// grip: 18 (16 in a bar that draws themed, comctl32 version 6: #1303;
/// sb1303.c, run 50934911185, Windows Server 2025 and 2022: SB_GETRECT's
/// right is 388, 984 and 184 in clients 404, 1000 and 200 wide, 386, 982
/// and 182 after SetWindowTheme(L"", L""), and 388 again after
/// SetWindowTheme(NULL, NULL); the grip's room is taken at each query, as
/// is the parent being maximized: none then, 1024 of 1024, in both
/// versions, themed or not, a bar made before or after the parent was
/// maximized, and the usual again once it is restored) with SBARS_SIZEGRIP, and without it when the bar was made in
/// a parent with WS_THICKFRAME (not CCS_TOP). Windows Server 2022 and
/// 2025, comctl32 version 5 (#1008; bars985.c, run 50504366329, and
/// bars1008.c, run 50509578644): SB_GETRECT's right is 386 in a client
/// 404 wide, SBARS_SIZEGRIP or not, in a WS_OVERLAPPEDWINDOW and a
/// WS_POPUP | WS_THICKFRAME (268 of 286); 404 under CCS_TOP, in a
/// WS_POPUP, a WS_POPUP | WS_CAPTION, a WS_CHILD of a sizable window, a
/// window that had no WS_THICKFRAME when the bar was made (and has it
/// now); the bar's style does not change.
pub(super) fn grip_room(style: u32, sizable_parent: bool, themed: bool, maximized: bool) -> i32 {
    if maximized || (style & SBARS_SIZEGRIP == 0 && !sizable_parent) {
        0
    } else if themed {
        16
    } else {
        18
    }
}

/// The room bar `hwnd` leaves at its right for the grip right now
/// (`grip_room`).
fn bar_grip_room(ctx: &ApiContext, hwnd: u32) -> i32 {
    let style = style_of(ctx, hwnd);
    let maximized = {
        let shared = ctx.shared.borrow();
        let parent = shared.gui.window(hwnd).map_or(0, |w| w.parent);
        shared.gui.window(parent).is_some_and(|p| p.maximized)
    };
    let themed = crate::win32::uxtheme::draws_themed(ctx, hwnd);
    grip_room(style, with_status(ctx, hwnd, |s| s.sizable_parent), themed, maximized)
}

pub(super) fn status_rects(ctx: &ApiContext, hwnd: u32) -> Vec<Rect> {
    let (width, height) = client(ctx, hwnd);
    let grip = bar_grip_room(ctx, hwnd);
    with_status(ctx, hwnd, |status| {
        if status.simple || status.parts.is_empty() {
            return vec![Rect::new(0, 2, width - grip, height)];
        }
        let mut left = 0;
        status
            .parts
            .iter()
            .map(|&right| {
                // A part reaching past the room is cut to it, and one
                // wholly past it is empty at its end (#1303: sb1303.c, a
                // client 200 wide with parts 100, 200, -1: part 1 ends at
                // 184 and part 2 is (184, 2, 184, 23) themed).
                let right = if right < 0 { width - grip } else { right.min(width - grip) };
                let rect = Rect::new(left.min(right), 2, right, height);
                left = right + 2;
                rect
            })
            .collect()
    })
}

/// Keep the status bar along the bottom of its parent.
fn place_status(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32) {
    let parent = ctx.shared.borrow().gui.window(hwnd).map(|w| w.parent).unwrap_or(0);
    let (width, height) = client(ctx, parent);
    if style_of(ctx, hwnd) & (CCS_NORESIZE | CCS_NOPARENTALIGN) == 0 {
        let bar = kept_height(ctx, hwnd).max(with_status(ctx, hwnd, |s| s.min_height) + 2);
        user::set_window_pos(ctx, memory, hwnd, 0, 0, height - bar, width, bar, 0x4 | 0x10);
    }
    invalidate(ctx, hwnd);
}

/// How high a status bar measures itself: for a bar that draws themed
/// (comctl32 version 6, its theme on) 23 whatever its font (#1342;
/// sb1303.c round 1316, run 50978914639, Windows Server 2025 and 2022:
/// 23 in the bar's own Segoe UI 9 and in Segoe UI -12, -16, -20 and -32
/// pixels, lines of 15 to 45; #885's DejaVu Sans 16, a line of 19, 23 too);
/// else, in a TrueType font, its text height, its internal leading and 4,
/// at least 20 (#1343; sb1303.c round 1343, run 50987798704, Windows
/// Server 2025 and 2022, comctl32 5 and the theme taken off in 6: 234
/// lines of Segoe UI -6 to -60 normal and bold, Arial, Tahoma, Courier
/// New, Times New Roman, Verdana, Consolas, Microsoft Sans Serif and the
/// stock fonts fit `max(20, tmHeight + tmInternalLeading + 4)`: Segoe UI
/// -16 (21, 5) 30, -20 (28, 8) 40, -32 (45, 13) 62, #885's DejaVu Sans 16
/// (19, 3) 26); in a bitmap face the old line and 7 (#985, bars985.c,
/// run 50504366329: in its own font, Segoe UI 9, lines of 15, 22; in
/// DEFAULT_GUI_FONT (13) 20, in the System font (16) 23).
pub(super) fn status_height(ctx: &ApiContext, hwnd: u32) -> i32 {
    if crate::win32::uxtheme::draws_themed(ctx, hwnd) {
        return STATUS_THEMED_HEIGHT;
    }
    match LabelFont::of_window(ctx, hwnd) {
        LabelFont::TrueType { handle, height, .. } => {
            let leading = crate::win32::ttfont::handle_font(&ctx.shared.borrow(), handle).map_or(0, |font| font.text_metrics().internal_leading);
            STATUS_HEIGHT.max(height + leading + 4)
        }
        face => STATUS_HEIGHT.max(face.height() + 7),
    }
}

/// The bar measures itself (when it is made and at WM_SETFONT) by the
/// theme its window has then; SetWindowTheme changes it only at the next
/// of those, WM_SIZE and SB_SETPARTS never (#1342; sb1303.c round 1316:
/// Segoe UI 9 -32 themed 23, theme off and WM_SETFONT 62, theme back 62
/// through WM_SIZE, 23 at the next WM_SETFONT).
fn measure_height(ctx: &ApiContext, hwnd: u32) {
    let height = status_height(ctx, hwnd);
    with_status(ctx, hwnd, |s| s.height = Some(height));
}

fn kept_height(ctx: &ApiContext, hwnd: u32) -> i32 {
    match with_status(ctx, hwnd, |s| s.height) {
        Some(height) => height,
        None => {
            measure_height(ctx, hwnd);
            status_height(ctx, hwnd)
        }
    }
}

pub(super) fn paint_status(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32) {
    // What is to be painted: an owner-drawn part is drawn by the parent
    // only when it is in it (#1302).
    let update = ctx.shared.borrow().gui.window(hwnd).map(|w| w.update.clone());
    let ps = user::scratch(ctx, 80);
    let hdc = user::begin_paint(ctx, memory, hwnd, ps);
    let rects = status_rects(ctx, hwnd);
    let status = with_status(ctx, hwnd, |s| s.clone());
    let (width, height) = client(ctx, hwnd);
    let grip = style_of(ctx, hwnd) & SBARS_SIZEGRIP != 0;
    // Each part's text in the bar's font (#885): the one WM_SETFONT gave
    // it, else the GUI face. A bitmap face's line is laid out with the
    // characters it lacks linked as TextOutW draws them (#717); a
    // TrueType font's is drawn on the paint DC afterwards. A tab centres
    // the text after it, two tabs right-align it.
    // Whether each text is cut off is decided as it is drawn (#1267).
    for part in if status.simple { vec![255] } else { (0..rects.len() as u32).collect() } {
        decide_cut(ctx, hwnd, part);
    }
    let font = status_font(ctx, hwnd);
    let parts = status_texts(ctx, &status, &font, &rects);
    let mut on_dc: Vec<(i32, i32, Vec<u16>, Rect)> = Vec::new();
    // In a themed program the bar, its panes and its grip are the
    // theme's (the STATUS class's background, SP_PANE and SP_GRIPPER,
    // the grip its true 16 x 16 in the bottom-right corner, #488), the
    // text in the bar's colour.
    let themed = crate::win32::uxtheme::draws_themed(ctx, hwnd);
    let ink = if themed { crate::win32::uxtheme::look::look(crate::win32::uxtheme::look::Class::Status, 0, 1).map_or(sys_color(18), |l| l.text) } else { sys_color(18) };
    let clip = if status.printing { None } else { update.as_ref() };
    let planes = part_icon_planes(ctx, &status, parts.len());
    let mut shared = ctx.shared.borrow_mut();
    user::with_painter(&mut shared, hwnd, true, |p| {
        use crate::win32::uxtheme::{draw, look::Class};
        clip_to_update(p, clip);
        p.fill(Rect::new(0, 0, width, height), sys_color(15));
        if themed {
            draw::part(p, Class::Status, 0, 1, Rect::new(0, 0, width, height));
        }
        for ((rect, part), planes) in rects.iter().zip(&parts).zip(&planes) {
            let flags = part.flags;
            if themed {
                if flags & SBT_NOBORDERS == 0 {
                    draw::part(p, Class::Status, 1, 1, *rect);
                }
            } else if flags & SBT_NOBORDERS == 0 {
                p.hline(rect.left, rect.right, rect.top, sys_color(16));
                p.vline(rect.left, rect.top, rect.bottom, sys_color(16));
                p.hline(rect.left, rect.right, rect.bottom - 1, sys_color(20));
                p.vline(rect.right - 1, rect.top, rect.bottom, sys_color(20));
            }
            // Its icon (#1291), an owner-drawn part's too, drawn whole
            // where it falls, above and below the part as well; by its
            // planes where OTW keeps them, as DrawIconEx draws it (#2141).
            if let Some((ix, iy, image)) = &part.icon {
                user::icon_shown::paint(p, &user::icon_shown::Shown::with_planes(image.clone(), planes.clone()), *ix, *iy);
            }
            if flags & SBT_OWNERDRAW != 0 {
                continue;
            }
            let (x, y) = part.at;
            match (&font, &part.line) {
                (LabelFont::Face(face), Some(line)) => {
                    let saved = p.clip.clone();
                    p.clip = p.clip.intersect_rect(&p.device(rect.inflate(-1, -1)));
                    p.line_in(face, x, y, line, ink);
                    p.clip = saved;
                }
                _ => on_dc.push((x, y, part.units.clone(), rect.inflate(-1, -1))),
            }
        }
    });
    drop(shared);
    for (x, y, units, clip) in on_dc {
        font.draw_on_dc(ctx, memory, hdc, x, y, &units, ink, clip);
    }
    if !status.printing {
        owner_parts(ctx, memory, hwnd, hdc, update.as_ref());
    }
    if grip {
        let mut shared = ctx.shared.borrow_mut();
        user::with_painter(&mut shared, hwnd, true, |p| {
            clip_to_update(p, clip);
            if themed {
                crate::win32::uxtheme::draw::part(p, crate::win32::uxtheme::look::Class::Status, 3, 1, Rect::new(width - 16, height - 16, width, height));
                return;
            }
            for i in 0..3 {
                let offset = 3 + i * 4;
                for d in 0..2 {
                    let colour = if d == 0 { sys_color(20) } else { sys_color(16) };
                    let o = offset + d;
                    for k in 0..o {
                        p.pixel(width - 2 - o + k, height - 2 - k, colour);
                    }
                }
            }
        });
    }
    user::end_paint(ctx, hwnd, hdc);
    user::free_scratch(ctx, ps);
}

/// What the bar paints itself is clipped to what is to be painted (the
/// update region BeginPaint took, client coordinates), as the paint DC's
/// text is: SB_SETTEXT paints only its part, and a fill of the whole bar
/// wiped the other parts' text, which the DC drew only in that part (7-Zip
/// File Manager's status bar kept only its last part's date, #2031).
/// None or an empty region: all of it.
fn clip_to_update(p: &mut user::Painter<'_>, update: Option<&crate::win32::gfx::Region>) {
    if let Some(update) = update.filter(|u| !u.is_empty()) {
        let device = crate::win32::gfx::Region { rects: update.rects.iter().map(|r| p.device(*r)).collect() };
        p.clip = p.clip.intersect(&device);
    }
}

/// The parent draws the owner-drawn parts there are to paint, in their
/// order, into `hdc`: after the bar drew their background, border and icon
/// and before its grip (#1302). A part to the bar's end (-1) is drawn to
/// it, under the grip, past its SB_GETRECT: rcItem's right is the
/// client's less 1 (sb1302.c: (403, 3, 783, 21) in a client 784 wide
/// whose SB_GETRECT 2 is (402, 2, 766, 22), comctl32 5 and 6). `update`:
/// what is left to paint (None: all of it, as a print is).
fn owner_parts(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, hdc: u32, update: Option<&crate::win32::gfx::Region>) {
    let status = with_status(ctx, hwnd, |s| s.clone());
    let rects = status_rects(ctx, hwnd);
    let (width, _) = client(ctx, hwnd);
    if status.simple {
        return;
    }
    for (index, rect) in rects.iter().enumerate() {
        let part = index as u32;
        let owner = status.texts.get(&part).is_some_and(|t| t.1 & SBT_OWNERDRAW != 0);
        let rect = &drawn_rect(&status, index, *rect, width);
        let item = rect.inflate(-1, -1);
        let clip = match update {
            Some(u) if !u.is_empty() => u.intersects_rect(rect).then(|| u.intersect_rect(&item)),
            _ => Some(crate::win32::gfx::Region::from_rect(item)),
        };
        if let (true, Some(clip)) = (owner, clip) {
            draw_part(ctx, memory, hwnd, hdc, part, item, clip, status.data.get(&part).copied().unwrap_or(0));
        }
    }
}

/// WM_PRINTCLIENT, and WM_PAINT with a DC: the bar's own picture copied
/// into the caller's DC, then the owner-drawn parts drawn by the parent
/// into that DC, whose handle WM_DRAWITEM carries (#1344; sb1303.c round
/// 1343, run 50987798704, comctl32 5 and 6: hDC is wParam's, the parent's
/// fill is in the caller's bitmap, the answer 0). `flags` the PRF_* of
/// WM_PRINTCLIENT; None for WM_PAINT, which leaves the window as it was
/// (#1925).
fn print_status(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, target: u32, flags: Option<u32>) {
    with_status(ctx, hwnd, |s| s.printing = true);
    match flags {
        Some(flags) => user::print_client(ctx, memory, "OTW_StatusProc", hwnd, target, flags),
        None => user::paint_into(ctx, memory, "OTW_StatusProc", hwnd, target),
    }
    with_status(ctx, hwnd, |s| s.printing = false);
    owner_parts(ctx, memory, hwnd, target, None);
}

/// Where part `index` (SB_GETRECT `rect`) is drawn in a bar `width`
/// wide: a part to the bar's end (-1, or the only part) to the client's
/// right, past its SB_GETRECT, under the grip (#1302).
fn drawn_rect(status: &StatusBar, index: usize, rect: Rect, width: i32) -> Rect {
    if status.parts.get(index).is_none_or(|&edge| edge < 0) {
        Rect::new(rect.left, rect.top, width, rect.bottom)
    } else {
        rect
    }
}

/// Send the parent WM_DRAWITEM for owner-drawn part `part`, as Windows
/// does (#1302; sb1302.c, runs 50906021326, 50906520209 and 50906805641,
/// comctl32 5 and 6, themed and the theme taken off, Windows Server 2025
/// and 2022): wParam and CtlID the bar's id, itemID the part, hwndItem
/// the bar, hDC the paint DC, rcItem (`item`) the part inset by 1
/// (SBT_NOBORDERS and SBT_POPOUT too), itemData SB_SETTEXT's lParam.
/// CtlType, itemAction and itemState the bar leaves as they were (0 on
/// Server 2025, garbage on 2022): 0 here. The DC has the bar's font
/// (WM_GETFONT) selected, COLOR_BTNTEXT text on white, OPAQUE, its clip
/// `clip` (rcItem and what is to be painted of it); what the parent
/// leaves changed in it is put back.
#[allow(clippy::too_many_arguments)]
fn draw_part(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, hdc: u32, part: u32, item: Rect, clip: crate::win32::gfx::Region, data: u64) {
    let (parent, id, font) = match ctx.shared.borrow().gui.window(hwnd) {
        Some(w) if w.parent != 0 => (w.parent, w.id, w.font),
        _ => return,
    };
    let dis = user::scratch(ctx, 80);
    if dis == 0 {
        return;
    }
    let _ = memory.write_bytes(dis, &[0u8; 80]);
    let view = crate::win32::x64::View::new(memory, &crate::win32::x64::DRAWITEMSTRUCT, dis);
    for (field, value) in [(1, id), (2, part), (5, hwnd), (6, hdc)] {
        view.set(memory, field, value);
    }
    view.set_wide(memory, 8, data);
    let _ = gdi::write_rect(memory, view.at(7), item);
    let saved = ctx.shared.borrow_mut().gdi.dcs.get_mut(&hdc).map(|dc| {
        let saved = dc.attrs.clone();
        if font != 0 {
            dc.attrs.font = font;
        }
        dc.attrs.text_color = crate::win32::gfx::rgb_to_colorref(sys_color(18));
        dc.attrs.bk_color = 0xFF_FFFF;
        dc.attrs.bk_mode = 2;
        dc.attrs.text_align = 0;
        dc.attrs.clip = Some(clip);
        saved
    });
    user::send(ctx, memory, parent, 0x002B, id, dis);
    if let Some(saved) = saved {
        if let Some(dc) = ctx.shared.borrow_mut().gdi.dcs.get_mut(&hdc) {
            dc.attrs = saved;
        }
    }
    user::free_scratch(ctx, dis);
}

/// A status bar part's text laid out to draw.
pub(super) struct StatusText {
    /// SBT_* of the part.
    flags: u32,
    pub(super) units: Vec<u16>,
    /// Its bitmap-face layout (None in a TrueType font, drawn on the DC).
    pub(super) line: Option<crate::win32::ttfont::FaceLine>,
    pub(super) at: (i32, i32),
    /// Its icon (SB_SETICON) and where its top left is drawn.
    pub(super) icon: Option<(i32, i32, crate::win32::icon::IconImage)>,
}

/// The icon SB_SETICON gave part `part` (255: simple mode's), at its own
/// size; None without one or for a handle that is no icon.
fn part_icon(ctx: &ApiContext, status: &StatusBar, part: u32) -> Option<crate::win32::icon::IconImage> {
    let handle = if part == 255 { status.simple_icon } else { status.icons.get(&part).copied()? };
    ctx.shared.borrow().gui.icons.get(&handle).map(|icon| icon.large.clone())
}

/// The planes OTW keeps of each of `count` parts' icons (#2141; simple
/// mode's own in simple mode), [`part_icon`]'s order.
fn part_icon_planes(ctx: &ApiContext, status: &StatusBar, count: usize) -> Vec<Option<std::sync::Arc<crate::win32::user::icon_planes::IconPlanes>>> {
    let shared = ctx.shared.borrow();
    (0..count as u32)
        .map(|index| {
            let handle = if status.simple { status.simple_icon } else { status.icons.get(&index).copied().unwrap_or(0) };
            crate::win32::user::icon_planes::planes_in(&shared, handle, false)
        })
        .collect()
}

/// Each part's text in the bar's font, where it is drawn in its part's
/// rectangle: at the left, or centred after a tab, or at the right after
/// two.
///
/// A part's icon (#1291) is drawn at its own size (16, 24 and 32 alike,
/// not scaled to the small icon's), centred in the part's height
/// (rounded toward 0, so a taller one reaches above and below the part,
/// over the bar's edge; the bar is no higher for it), and goes before
/// the text with 4 between them: at the part's left and 2 in, the text
/// moved right by the icon and 4; centred with the text as one, the
/// text moved right by half of that; before a text at the right, the
/// text where it was. The same in comctl32 version 5 and 6, themed or
/// not, with SBT_NOBORDERS and SBT_POPOUT, and in simple mode (its own
/// icon); an owner-drawn part's icon is drawn at its left too and its
/// WM_DRAWITEM rcItem is not changed. Windows Server 2025 and 2022,
/// `scripts/windows-oracle/sb1291.c`, run 50900365383.
pub(super) fn status_texts(ctx: &ApiContext, status: &StatusBar, font: &LabelFont, rects: &[Rect]) -> Vec<StatusText> {
    rects
        .iter()
        .enumerate()
        .map(|(index, rect)| {
            let (text, flags) = if status.simple { (status.simple_text.clone(), 0) } else { status.texts.get(&(index as u32)).cloned().unwrap_or_default() };
            let tabs = text.iter().take_while(|&&u| u == u16::from(b'\t')).count();
            let units: Vec<u16> = text[tabs..].iter().map(|&u| if u == u16::from(b'\t') { u16::from(b' ') } else { u }).collect();
            let (line, width) = (font.line(ctx, &units), font.width(ctx, &units));
            let image = part_icon(ctx, status, if status.simple { 255 } else { index as u32 });
            let room = image.as_ref().map_or(0, |i| i.width + 4);
            let tabs = if flags & SBT_OWNERDRAW != 0 { 0 } else { tabs };
            let x = match tabs {
                0 => rect.left + 4 + room,
                1 => rect.left + (rect.width() - width - room) / 2 + room,
                _ => rect.right - 4 - width,
            };
            let icon = image.map(|image| {
                let ix = if tabs == 0 { rect.left + 2 } else { x - room };
                (ix, rect.top + (rect.height() - image.height) / 2, image)
            });
            StatusText { flags, units, line, at: (x, rect.top + 2), icon }
        })
        .collect()
}

/// The font a status bar's text is measured and drawn in (#885): the one
/// WM_SETFONT gave it (DefWindowProc keeps it), else the GUI face. A
/// TrueType font's line is TextOut's in comctl32 version 5 and
/// DrawText's, kerned, in version 6 (LABELS guest on Windows, runs
/// 50367668728 and 50375896949: "AVATAR To office" in DejaVu Sans 16
/// inks 135 pixels in version 5 and 127 in version 6).
pub(crate) fn status_font(ctx: &ApiContext, hwnd: u32) -> LabelFont {
    let font = LabelFont::of_window(ctx, hwnd);
    // The bar's own theme state (#1304; sb1291.c, run 50900365383:
    // "Twelve chars here" is 94 wide and 93 kerned; a themed bar cuts it
    // off from a part 96, one after SetWindowTheme(L"", L"") from 97).
    if crate::win32::uxtheme::draws_themed(ctx, hwnd) {
        font.drawn()
    } else {
        font
    }
}

/// A status bar's parts as its tooltip sees them (#729): each one's
/// rectangle and text.
pub fn status_parts(ctx: &ApiContext, hwnd: u32) -> Vec<(Rect, Vec<u16>)> {
    let rects = status_rects(ctx, hwnd);
    let status = with_status(ctx, hwnd, |s| s.clone());
    rects
        .into_iter()
        .enumerate()
        .map(|(index, rect)| {
            let text = if status.simple { status.simple_text.clone() } else { status.texts.get(&(index as u32)).map(|t| t.0.clone()).unwrap_or_default() };
            (rect, text)
        })
        .collect()
}

/// The tools a status bar's own tooltip has, (id, rect) each: SB_SIMPLEID
/// (255) first, its rect the client inset by 1 while simple, else empty;
/// then one for each part, in their order, its rect SB_GETRECT's (empty
/// while simple). (#1267; sb1267.c, run 50888810708, comctl32 5 and 6,
/// Windows Server 2022 and 2025.)
pub fn status_tip_tools(ctx: &ApiContext, hwnd: u32) -> Vec<(u32, Rect)> {
    let (width, height) = client(ctx, hwnd);
    let (simple, count) = with_status(ctx, hwnd, |s| (s.simple, s.parts.len().max(1)));
    let rects = status_rects(ctx, hwnd);
    let mut tools = vec![(255, if simple { Rect::new(1, 1, width - 1, height - 1) } else { Rect::default() })];
    for part in 0..count {
        let rect = if simple { Rect::default() } else { rects.get(part).copied().unwrap_or_default() };
        tools.push((part as u32, rect));
    }
    tools
}

/// Whether a status bar is in simple mode (SB_SIMPLE).
pub fn status_is_simple(ctx: &ApiContext, hwnd: u32) -> bool {
    with_status(ctx, hwnd, |s| s.simple)
}

/// Whether part `part`'s text (255: the simple text) is cut off now, as
/// it would be drawn: wider than the part less 3, and less its icon's
/// width and 5 when it has one. Measured as drawn: kerned in comctl32
/// version 6 (#1291; sb1291.c, run 50900365383, comctl32 5 and 6, Windows
/// Server 2025 and 2022: a text 124 wide fits a part 127 wide and is cut
/// off in one 126 wide; with an icon of 16, 24 or 32 from 148, 156 and
/// 164; "Twelve chars here", 94 wide and 93 kerned, fits from 97 in
/// version 5 and from 96 in version 6).
fn text_cut(ctx: &ApiContext, hwnd: u32, part: u32) -> bool {
    let parts = status_parts(ctx, hwnd);
    let Some((rect, text)) = parts.get(if part == 255 { 0 } else { part as usize }) else { return false };
    let shown: Vec<u16> = text.iter().copied().filter(|&u| u != u16::from(b'\t')).collect();
    let handle = with_status(ctx, hwnd, |s| if part == 255 { s.simple_icon } else { s.icons.get(&part).copied().unwrap_or(0) });
    let icon = ctx.shared.borrow().gui.icons.get(&handle).map(|i| i.large.width);
    !shown.is_empty() && cut_off(status_font(ctx, hwnd).width(ctx, &shown), rect.width(), icon)
}

/// Whether a text `width` wide is cut off in a part `part` wide with an
/// icon `icon` wide or none.
pub(super) fn cut_off(width: i32, part: i32, icon: Option<i32>) -> bool {
    width > part - 3 - icon.map_or(0, |icon| icon + 5)
}

/// Remember whether part `part`'s text is cut off. Windows decides it
/// when the text is set (SB_SETTEXT) and when the part is drawn, not when
/// SB_SETPARTS or a new size changes the part: a text set in a part 400
/// wide and the part made 100 wide shows no tip until the bar is painted;
/// painted at 100 and made 400 wide, it shows it until painted again
/// (#1267; sb1267.c, run 50888810708, comctl32 5 and 6).
fn decide_cut(ctx: &ApiContext, hwnd: u32, part: u32) {
    let cut = text_cut(ctx, hwnd, part);
    with_status(ctx, hwnd, |s| s.cut.insert(part, cut));
}

/// Whether part `part`'s text (255: the simple text) was cut off when
/// last set or drawn.
pub fn status_text_cut(ctx: &ApiContext, hwnd: u32, part: u32) -> bool {
    with_status(ctx, hwnd, |s| s.cut.get(&part).copied().unwrap_or(false))
}

/// Part `part`'s own text (not the simple text), empty if none.
pub fn status_part_text(ctx: &ApiContext, hwnd: u32, part: u32) -> Vec<u16> {
    with_status(ctx, hwnd, |s| s.texts.get(&part).map(|t| t.0.clone()).unwrap_or_default())
}

/// The text and SBT_* flags SB_GETTEXT and SB_GETTEXTLENGTH answer for
/// part `part`: in simple mode the simple text for any part but 255
/// (sb1291.c: parts 0 and 1 of three, run 50900365383) with the SBT_*
/// flags it was set with, else the part's; None for 255, which answers 0
/// and writes nothing in and out of simple mode (#1302; sb1302.c, run
/// 50906520209).
fn shown_text(ctx: &ApiContext, hwnd: u32, part: u32) -> Option<(Vec<u16>, u32)> {
    with_status(ctx, hwnd, |s| {
        if part == 255 {
            None
        } else if s.simple {
            Some((s.simple_text.clone(), s.simple_flags))
        } else {
            Some(s.texts.get(&part).cloned().unwrap_or_default())
        }
    })
}

/// SB_GETTEXT(A/W)'s and SB_GETTEXTLENGTH(A/W)'s answer for a part shown
/// with `flags`, `length` long: the length in the low word, the flags in
/// the high word; an owner-drawn part's SB_SETTEXT lParam whole for
/// SB_GETTEXT (`data`), its length 0 for SB_GETTEXTLENGTH (#1302).
fn text_answer(flags: u32, length: usize, data: Option<u64>) -> u64 {
    match data {
        Some(data) if flags & SBT_OWNERDRAW != 0 => data,
        _ => u64::from((length as u32 & 0xFFFF) | (flags << 16)),
    }
}

/// `answer` as the bar's LRESULT: a 64-bit program gets all of it, an
/// owner-drawn part's value above 4 GB or with its bit 31 set and no
/// sign extension included (#1316; sb1303.c round 1316, run 50978914639:
/// 0x123456789abcdef0, 0x100000000, 0xffffffff, 0x80000000 and -1 come
/// back as they were set).
fn lresult(ctx: &ApiContext, memory: &dyn GuestMemory, answer: u64) -> u32 {
    if memory.ptr_size() == 8 {
        crate::win32::x64::give_back_exact(ctx, answer)
    } else {
        answer as u32
    }
}

/// Whether SB_SETICON gave part `part` an icon.
pub fn status_has_icon(ctx: &ApiContext, hwnd: u32, part: u32) -> bool {
    with_status(ctx, hwnd, |s| s.icons.contains_key(&part))
}

/// A status bar's WM_NCHITTEST at the screen point `lparam` (x and y,
/// 16 bits each) on its size grip: HTBOTTOMRIGHT at the screen columns
/// from `room - 1` before the bar's right on (17 of 404 for the 18 of a
/// version 5 bar or one themed off, 15 for the 16 of a themed bar), HTBOTTOMLEFT
/// along the first `room` at its left when it is mirrored; where the bar
/// leaves room for a grip (`grip_room`: the style or a sizable parent at
/// creation, as SB_GETRECT; none in a maximized parent, where the whole
/// row is HTCLIENT). Only the column
/// counts, not the row nor the bar's right or left: the answer comes from
/// the bar's own procedure (Windows Server 2025 and 2022, sb1303.c round
/// 1316, run 50978914639, a bar 404 wide, rows 0, 11, 22, 23 and -1:
/// 387..405 in version 5 and themed off, 389..405 themed, mirrored
/// -2..17 and -2..15; a bar without SBARS_SIZEGRIP in a sizable parent
/// the same; CCS_TOP the same; a maximized parent HTCLIENT 0..1023 and
/// nothing after). None elsewhere (the caller's DefWindowProc).
pub fn status_grip_hit(ctx: &ApiContext, hwnd: u32, lparam: u32) -> Option<u32> {
    const HTBOTTOMLEFT: u32 = 16;
    const HTBOTTOMRIGHT: u32 = 17;
    const WS_EX_LAYOUTRTL: u32 = 0x0040_0000;
    let room = bar_grip_room(ctx, hwnd);
    if room == 0 {
        return None;
    }
    let shared = ctx.shared.borrow();
    let window = shared.gui.window(hwnd)?;
    let rect = user::window_screen_rect(&shared.gui, hwnd);
    let x = i32::from(lparam as u16 as i16);
    if window.ex_style & WS_EX_LAYOUTRTL != 0 {
        (x - rect.left < room).then_some(HTBOTTOMLEFT)
    } else {
        (rect.right - x < room).then_some(HTBOTTOMRIGHT)
    }
}

pub fn status_proc(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, msg: u32, wparam: u32, lparam: u32) -> u32 {
    // WM_NOTIFYFORMAT, CCM_SETUNICODEFORMAT, CCM_GETUNICODEFORMAT (#2240).
    if let Some(answer) = crate::win32::controls::format_message(ctx, memory, hwnd, msg, wparam, lparam) {
        return answer;
    }
    // Its tooltip (SBT_TOOLTIPS, #729).
    if let Some(answer) = crate::win32::tooltips::status_message(ctx, memory, hwnd, msg, wparam, lparam) {
        return answer;
    }
    // A text, buffer or array lParam whole, as the program's SendMessage
    // gives it: a 64-bit program's may be above 4 GiB, its low half
    // anything (#2076).
    let at = crate::win32::x64::relayed_params(ctx, msg, wparam, lparam).1;
    let read_text = |memory: &mut dyn GuestMemory, va: u64, wide: bool| -> Vec<u16> {
        if va < 0x10000 {
            Vec::new()
        } else if wide {
            unicode::read_wstr_at(memory, va)
        } else {
            unicode::ansi_to_wide(&crate::win32::read_cstr_at(memory, va))
        }
    };
    match msg {
        0x0001 => {
            // The name it is made with is its first part's text
            // (CreateWindowEx(STATUSCLASSNAME, "Ready", ...) shows
            // "Ready" on Windows: the MIRROR guest's run 50470740686).
            give_bar_font(ctx, hwnd);
            crate::win32::controls::ask_format(ctx, memory, hwnd);
            let sizable_parent = {
                let shared = ctx.shared.borrow();
                let (parent, style) = shared.gui.window(hwnd).map_or((0, 0), |w| (w.parent, w.style));
                shared.gui.window(parent).is_some_and(|p| p.style & user::WS_THICKFRAME != 0) && style & 3 != CCS_TOP
            };
            with_status(ctx, hwnd, |s| s.sizable_parent = sizable_parent);
            measure_height(ctx, hwnd);
            let title = ctx.shared.borrow().gui.window(hwnd).map(|w| unicode::title_units(&w.title)).unwrap_or_default();
            if !title.is_empty() {
                with_status(ctx, hwnd, |s| {
                    s.texts.entry(0).or_insert((title, 0));
                });
            }
            place_status(ctx, memory, hwnd);
            0
        }
        0x0002 => {
            ctx.shared.borrow_mut().gui.ext.get_mut::<crate::win32::comctl32::Controls>().status_bars.remove(&hwnd);
            0
        }
        // WM_SIZE (the parent forwards its own): follow the parent.
        0x0005 => {
            place_status(ctx, memory, hwnd);
            crate::win32::tooltips::status_changed(ctx, hwnd);
            0
        }
        0x000F => {
            if wparam != 0 {
                print_status(ctx, memory, hwnd, wparam, None);
            } else {
                paint_status(ctx, memory, hwnd);
            }
            0
        }
        // WM_PRINTCLIENT (WM_PRINT with PRF_CLIENT) into wParam's DC.
        0x0318 | 0x0317 if wparam != 0 && (msg == 0x0318 || lparam & 0x4 != 0) => {
            print_status(ctx, memory, hwnd, wparam, Some(lparam));
            0
        }
        // WM_NCHITTEST: the size grip.
        0x0084 => match status_grip_hit(ctx, hwnd, lparam) {
            Some(code) => code,
            None => user::def_window_proc(ctx, memory, hwnd, msg, wparam, lparam),
        },
        0x0014 => 1,
        // WM_SETFONT (#885): the bar keeps the font (DefWindowProc), is
        // as high as it needs and draws its text in it.
        user::WM_SETFONT => {
            user::def_window_proc(ctx, memory, hwnd, msg, wparam, lparam);
            measure_height(ctx, hwnd);
            place_status(ctx, memory, hwnd);
            0
        }
        // WM_SETTEXT sets part 0 (a W caller's text whole).
        0x000C => {
            let text = unicode::text_units(ctx, &crate::win32::read_cstr_at(memory, at));
            with_status(ctx, hwnd, |s| s.texts.insert(0, (text, 0)));
            decide_cut(ctx, hwnd, 0);
            invalidate(ctx, hwnd);
            1
        }
        // SB_SETTEXTA/W. 255 sets the simple text, a part its own, in
        // simple mode too. With SBT_OWNERDRAW the lParam is a value, not
        // read (A and W alike), for 255 nothing is kept. The part is
        // painted at once (UpdateWindow), only it: an owner-drawn part's
        // WM_DRAWITEM is sent before SB_SETTEXT returns, the same value
        // set again too; none while the bar is hidden. (#1302; sb1302.c,
        // runs 50906021326 and 50906520209, comctl32 5 and 6.)
        0x401 | 0x40B => {
            let part = wparam & 0xFF;
            let owner = wparam & SBT_OWNERDRAW != 0;
            if part == 0xFF && owner {
                return 1;
            }
            let text = if owner { Vec::new() } else { read_text(memory, at, msg == 0x40B) };
            // A 64-bit program's value whole (#1316).
            let value = crate::win32::x64::message_params(ctx, hwnd, msg, wparam, lparam).1;
            let simple = with_status(ctx, hwnd, |s| {
                if part == 0xFF {
                    s.simple_text = text;
                    s.simple_flags = wparam & 0xFF00;
                } else {
                    s.texts.insert(part, (text, wparam & 0xFF00));
                    if owner {
                        s.data.insert(part, value);
                    } else {
                        s.data.remove(&part);
                    }
                }
                s.simple
            });
            decide_cut(ctx, hwnd, part);
            let index = if simple { 0 } else { part as usize };
            let shown = if simple == (part == 0xFF) { status_rects(ctx, hwnd).get(index).copied() } else { None };
            let shown = shown.map(|rect| if simple { rect } else { drawn_rect(&with_status(ctx, hwnd, |s| s.clone()), index, rect, client(ctx, hwnd).0) });
            if let Some(rect) = shown {
                user::invalidate(&mut ctx.shared.borrow_mut().gui, hwnd, Some(rect), true, false);
                user::update_window(ctx, memory, hwnd);
            }
            1
        }
        // SB_GETTEXTA/W: length in the low word (UTF-16 units for W,
        // the code page's bytes for A), flags in the high word.
        // In simple mode, a part's (not 255's) is the simple text (#1291;
        // sb1291.c, run 50900365383, comctl32 5 and 6). An owner-drawn
        // part's answer is its value, an empty text written (#1302).
        0x402 | 0x40D => {
            let Some((text, flags)) = shown_text(ctx, hwnd, wparam & 0xFF) else { return 0 };
            let length = if msg == 0x40D {
                if at != 0 {
                    unicode::write_wide_at(memory, at, &text, true);
                }
                text.len()
            } else {
                let bytes = unicode::wide_to_ansi(&text);
                if at != 0 {
                    let _ = memory.write_bytes_at(at, &[&bytes[..], b"\0"].concat());
                }
                bytes.len()
            };
            let data = with_status(ctx, hwnd, |s| if s.simple { None } else { s.data.get(&(wparam & 0xFF)).copied() });
            lresult(ctx, memory, text_answer(flags, length, data))
        }
        // SB_GETTEXTLENGTHA/W
        0x403 | 0x40C => {
            let Some((text, flags)) = shown_text(ctx, hwnd, wparam & 0xFF) else { return 0 };
            let length = if msg == 0x40C { text.len() } else { unicode::wide_to_ansi(&text).len() };
            lresult(ctx, memory, text_answer(flags, length, None))
        }
        // SB_SETPARTS(count, edges)
        0x404 => {
            let count = wparam.min(256);
            let parts: Vec<i32> = (0..count).map(|i| memory.read_u32_at(at + u64::from(i) * 4).unwrap_or(0) as i32).collect();
            // The icons of parts no longer there go (and whether their
            // texts were cut off; #1267: a part 2 given back by a later
            // SB_SETPARTS has no icon's tip).
            let kept = count.max(1);
            with_status(ctx, hwnd, |s| {
                s.parts = parts;
                s.icons.retain(|&part, _| part < kept);
                s.cut.retain(|&part, _| part < kept || part == 255);
            });
            invalidate(ctx, hwnd);
            crate::win32::tooltips::status_changed(ctx, hwnd);
            1
        }
        // SB_GETPARTS(count, edges)
        0x406 => {
            let mut parts = with_status(ctx, hwnd, |s| s.parts.clone());
            // Before SB_SETPARTS: its one part, reaching the right edge
            // (-1; #2222, sb2222.c, run 51827440447, both versions).
            if parts.is_empty() {
                parts.push(-1);
            }
            if at != 0 {
                for (i, edge) in parts.iter().take(wparam as usize).enumerate() {
                    let _ = memory.write_u32_at(at + i as u64 * 4, *edge as u32);
                }
            }
            parts.len().max(1) as u32
        }
        // SB_GETBORDERS
        0x407 => {
            for (i, v) in [0u32, 2, 2].iter().enumerate() {
                let _ = memory.write_u32_at(at + i as u64 * 4, *v);
            }
            1
        }
        // SB_SETMINHEIGHT: 0; the bar is at least wParam and 2 high at the
        // next WM_SIZE and WM_SETFONT, not before (#1343; sb1303.c round
        // 1343, comctl32 5 and 6: 30 makes 22 into 32, 10 leaves it, 60
        // makes Segoe UI -20's 40 into 62).
        0x408 => {
            with_status(ctx, hwnd, |s| s.min_height = wparam as i32);
            0
        }
        // SB_SIMPLE: 0, the parent told of a change (`statusbar_mouse`,
        // #2222).
        0x409 => {
            let answer = super::statusbar_mouse::set_simple(ctx, memory, hwnd, wparam != 0);
            invalidate(ctx, hwnd);
            crate::win32::tooltips::status_changed(ctx, hwnd);
            answer
        }
        // A click's NM_CLICK, NM_RCLICK, NM_DBLCLK (#2222), and then
        // DefWindowProc as before.
        0x0202 | 0x0203 | 0x0205 => {
            super::statusbar_mouse::mouse(ctx, memory, hwnd, msg, lparam);
            if !user::is_window(ctx, hwnd) {
                return 0;
            }
            user::def_window_proc(ctx, memory, hwnd, msg, wparam, lparam)
        }
        // SB_GETRECT; none in simple mode, the rectangle left as it was
        // (#2222, sb2222.c, run 51827440447, both versions).
        0x40A if status_is_simple(ctx, hwnd) => 0,
        0x40A => match status_rects(ctx, hwnd).get(wparam as usize) {
            Some(rect) => {
                let _ = gdi::write_rect_at(memory, at, *rect);
                1
            }
            None => 0,
        },
        // SB_ISSIMPLE
        0x40E => with_status(ctx, hwnd, |s| u32::from(s.simple)),
        // SB_SETICON(part, icon): 1 (sb1267.c, run 50888810708), kept
        // for a part there is (simple mode or not) and with -1 as simple
        // mode's own, apart from the parts'; for another part (255 too)
        // nothing kept; NULL takes it off. SB_GETICON(part) answers it,
        // else 0. (#1291; sb1291.c, run 50900365383, comctl32 5 and 6.)
        0x40F => {
            let part = wparam as i32;
            with_status(ctx, hwnd, |s| {
                if part == -1 {
                    s.simple_icon = lparam;
                } else if part >= 0 && (part as usize) < s.parts.len().max(1) {
                    if lparam == 0 {
                        s.icons.remove(&wparam);
                    } else {
                        s.icons.insert(wparam, lparam);
                    }
                }
            });
            invalidate(ctx, hwnd);
            1
        }
        // SB_GETICON
        0x414 => with_status(ctx, hwnd, |s| if wparam as i32 == -1 { s.simple_icon } else { s.icons.get(&wparam).copied().unwrap_or(0) }),
        // The rest.
        0x400..=0x4FF => 0,
        // Child controls' WM_NOTIFY handed on to the status bar's parent
        // in the status bar's format (#2569).
        0x004E => {
            let parent = ctx.shared.borrow().gui.window(hwnd).map_or(0, |w| w.parent);
            crate::win32::forward_notify::forward_notify(ctx, memory, hwnd, parent, wparam, lparam)
        }
        // CCM_SETBKCOLOR
        0x2001 => 0xFF00_0000,
        0x2007 | 0x2008 => 5,
        _ => user::def_window_proc(ctx, memory, hwnd, msg, wparam, lparam),
    }
}
