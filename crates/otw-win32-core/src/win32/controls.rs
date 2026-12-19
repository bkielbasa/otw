//! USER32 built-in control classes, dialog boxes and message boxes.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::{
    win32::gdi::{self, sys_color, GdiObject, LogFont},
    win32::gfx::{self, Rect},
    win32::user::{
        self, client_size, def_window_proc, WM_CREATE, hi, is_descendant, is_window, lo, make_long, send,
        set_focus, show_window, with_painter, CreateParams, Painter, WM_CHAR, WM_CLOSE, WM_COMMAND,
        WM_CTLCOLORBTN, WM_CTLCOLORDLG, WM_CTLCOLOREDIT, WM_CTLCOLORLISTBOX, WM_CTLCOLORSTATIC,
        WM_ENABLE, WM_ERASEBKGND, WM_GETDLGCODE, WM_GETFONT, WM_GETTEXT, WM_GETTEXTLENGTH,
        WM_INITDIALOG, WM_KEYDOWN, WM_KEYUP, WM_KILLFOCUS, WM_LBUTTONDBLCLK, WM_LBUTTONDOWN,
        WM_LBUTTONUP, WM_MOUSEMOVE, WM_NCHITTEST, WM_PAINT, WM_SETFOCUS, WM_SETFONT, WM_SETTEXT,
        WM_SYSCHAR, WS_CHILD, WS_POPUP, WS_VISIBLE,
    },
    win32::{read_cstr, write_cstr, ApiContext, ApiOutcome, GuestMemory, GuestMessage},
};

const WS_TABSTOP: u32 = 0x0001_0000;
const WS_GROUP: u32 = 0x0002_0000;

const BN_CLICKED: u32 = 0;
const EN_SETFOCUS: u32 = 0x100;
const EN_KILLFOCUS: u32 = 0x200;
const EN_CHANGE: u32 = 0x300;
const EN_UPDATE: u32 = 0x400;
const LBN_SELCHANGE: u32 = 1;
const LBN_DBLCLK: u32 = 2;
const CBN_SELCHANGE: u32 = 1;
const CBN_EDITCHANGE: u32 = 5;
const CBN_DROPDOWN: u32 = 7;
const CBN_CLOSEUP: u32 = 8;
const CBN_SELENDOK: u32 = 9;

fn window_style(ctx: &ApiContext, hwnd: u32) -> u32 {
    ctx.shared
        .borrow()
        .gui
        .window(hwnd)
        .map(|w| w.style)
        .unwrap_or(0)
}

fn notify_parent(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, code: u32) {
    let (parent, id) = {
        let shared = ctx.shared.borrow();
        match shared.gui.window(hwnd) {
            Some(w) => (w.parent, w.id),
            None => return,
        }
    };
    if parent != 0 {
        send(
            ctx,
            memory,
            parent,
            WM_COMMAND,
            make_long(id as i32, code as i32),
            hwnd,
        );
    }
}

fn redraw(ctx: &ApiContext, hwnd: u32) {
    user::invalidate(&mut ctx.shared.borrow_mut().gui, hwnd, None, true, false);
}

/// Ask the parent for control colours through WM_CTLCOLOR*; returns
/// (text, background, brush fill).
pub fn control_colors(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    hwnd: u32,
    message: u32,
    hdc: u32,
) -> (u32, u32, gfx::Fill) {
    // (A drop-down combo box's list, no child of its, asks the combo.)
    let parent = ctx
        .shared
        .borrow()
        .gui
        .window(hwnd)
        .map(|w| if w.parent == 0 { w.control.combo_of } else { w.parent })
        .unwrap_or(0);
    let brush = if parent != 0 {
        send(ctx, memory, parent, message, hdc, hwnd)
    } else {
        0
    };
    let brush = if brush == 0 {
        user::def_window_proc(ctx, memory, hwnd, message, hdc, hwnd)
    } else {
        brush
    };
    let shared = ctx.shared.borrow();
    let attrs = shared
        .gdi
        .dcs
        .get(&hdc)
        .map(|dc| dc.attrs.clone())
        .unwrap_or_default();
    let fill = shared.gdi.fill_of(&attrs, brush);
    (attrs.text_color, attrs.bk_color, fill)
}

/// Draw `text` with the control's font into `hdc` at client coordinates.
fn control_text(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    hdc: u32,
    rect: Rect,
    text: &[u16],
    format: u32,
) {
    // (UTF-16: a Unicode program's labels whole, #677.)
    let va = user::scratch(ctx, 16);
    let _ = gdi::write_rect(memory, va, rect);
    gdi::draw_text_wide(ctx, memory, hdc, text, va, format);
    user::free_scratch(ctx, va);
}

/// The stock SYSTEM_FONT: what a control never sent WM_SETFONT draws
/// with, as on Windows (#549; its WM_GETFONT stays 0).
const SYSTEM_FONT: u32 = gdi::STOCK_BASE + 13 * 4;

/// The font a control's text is in: WM_SETFONT's, else the System font.
fn font_or_system(handle: u32) -> u32 {
    if handle == 0 {
        SYSTEM_FONT
    } else {
        handle
    }
}

fn control_font(shared: &crate::win32::SharedState, hwnd: u32) -> u32 {
    font_or_system(shared.gui.window(hwnd).map_or(0, |w| w.font))
}

/// Give one of OTW's own dialogs (message box, file dialog, progress
/// window) and its controls DEFAULT_GUI_FONT, as if sent WM_SETFONT:
/// Windows' are in a font of their own, not the System font a control
/// without one draws in (#549).
pub fn use_default_gui_font(ctx: &ApiContext, dialog: u32) {
    use_dialog_font(ctx, dialog, gdi::DEFAULT_GUI_FONT);
}

/// The font of Windows' common dialogs (DS_SHELLFONT): "MS Shell Dlg 2"
/// 8, Tahoma, a TrueType face, made once a process. Its text is drawn as
/// UTF-16 (a Polish name, an emoji), where DEFAULT_GUI_FONT's bitmap face
/// has the code page's characters only (#714).
#[derive(Debug, Default)]
struct ShellFont(u32);

pub fn shell_dialog_font(ctx: &ApiContext) -> u32 {
    let mut shared = ctx.shared.borrow_mut();
    let made = shared.gui.ext.get::<ShellFont>().0;
    if made != 0 && shared.gdi.objects.contains_key(&made) {
        return made;
    }
    let font = shared.gdi.insert(GdiObject::Font(LogFont {
        height: -11,
        width: 0,
        escapement: 0,
        weight: 400,
        italic: false,
        underline: false,
        strike: false,
        charset: 1,
        pitch: 0,
        quality: 0,
        face: b"MS Shell Dlg 2".to_vec(),
    }));
    shared.gui.ext.get_mut::<ShellFont>().0 = font;
    font
}

/// Give one of OTW's common dialogs (the file dialogs, message boxes)
/// and its controls the common dialogs' font, `shell_dialog_font`.
pub fn use_shell_font(ctx: &ApiContext, dialog: u32) {
    let font = shell_dialog_font(ctx);
    use_dialog_font(ctx, dialog, font);
}

/// `font` for a dialog and its controls that have none, as if sent
/// WM_SETFONT.
fn use_dialog_font(ctx: &ApiContext, dialog: u32, font: u32) {
    if dialog == 0 {
        return;
    }
    let mut shared = ctx.shared.borrow_mut();
    let gui = &mut shared.gui;
    let mut family = vec![dialog];
    let mut index = 0;
    while index < family.len() {
        let parent = family[index];
        family.extend(gui.windows.iter().filter(|w| w.parent == parent && w.hwnd != parent).map(|w| w.hwnd));
        index += 1;
    }
    let mut combos = Vec::new();
    for hwnd in family {
        if let Some(w) = gui.window_mut(hwnd) {
            if w.font == 0 {
                w.font = font;
                if is_combo_window(w) {
                    combos.push((hwnd, w.style & 3 >= 2));
                }
            }
        }
    }
    drop(shared);
    for (hwnd, drop_down) in combos {
        // A drop-down combo closes to the new font's field (#569).
        if drop_down {
            let height = combo_closed_height(ctx, hwnd);
            if let Some(w) = ctx.shared.borrow_mut().gui.window_mut(hwnd) {
                w.height = height;
            }
        }
        // Its list (no child of a drop-down's) has the font too (#861).
        sync_combo_list_font(ctx, hwnd);
    }
}

/// The bitmap face a control's raster font (WM_SETFONT's, else the
/// System font) draws with.
fn control_face(ctx: &ApiContext, hwnd: u32) -> &'static gfx::FontFace {
    let shared = ctx.shared.borrow();
    shared.gdi.font(control_font(&shared, hwnd)).face()
}

/// Whether a control's font (WM_SETFONT's, else the System font) is
/// TrueType: its text is then measured and drawn with that face, not
/// OTW's bitmap faces (a raster name such as MS Sans Serif keeps them).
fn control_truetype(ctx: &ApiContext, hwnd: u32) -> bool {
    let shared = ctx.shared.borrow();
    let font = control_font(&shared, hwnd);
    crate::win32::ttfont::names_truetype(crate::win32::fonts::db(), &shared.ttfont, &shared.gdi.font(font))
}

/// A control's text as shown: each `&` marking a mnemonic dropped, `&&`
/// one `&`.
fn without_mnemonic(text: &[u16]) -> Vec<u16> {
    let mut out = Vec::with_capacity(text.len());
    let mut units = text.iter();
    while let Some(&unit) = units.next() {
        if unit == u16::from(b'&') {
            if let Some(&next) = units.next() {
                out.push(next);
            }
        } else {
            out.push(unit);
        }
    }
    out
}

/// The size of UTF-16 text in the DC's font (#677): by its TrueType
/// font and the fonts linked to it, else as its bitmap face draws the
/// code page's form.
fn units_extent(ctx: &ApiContext, hdc: u32, units: &[u16]) -> (i32, i32) {
    if crate::win32::ttfont::is_truetype(ctx, hdc) {
        if let Some((advances, height)) = crate::win32::ttfont::linked_advances(ctx, hdc, units) {
            return (advances.iter().sum(), height);
        }
    }
    gdi::text_extent(ctx, hdc, &crate::win32::unicode::ansi_per_unit(units))
}

/// The size of a label a control draws with DrawText (`truetype_label`,
/// `control_text`): the width DT_CALCRECT gives its line, a TrueType
/// font's kerned and with its ligatures, where `units_extent` is
/// GetTextExtentPoint32W's (#866: Windows sizes a check box's, a group
/// box's and a message box's text so; LABELS guest, run 50367668728).
pub fn label_extent(ctx: &ApiContext, hdc: u32, units: &[u16]) -> (i32, i32) {
    let (width, height) = units_extent(ctx, hdc, units);
    if crate::win32::ttfont::is_truetype(ctx, hdc) {
        return (gdi::draw_text_line_width(ctx, hdc, units), height);
    }
    (width, height)
}

/// A control's label drawn with DrawText (`format`, its mnemonic
/// underlined) in the TrueType font selected into `hdc`, in the button
/// text colour, or embossed grey when disabled, as Windows draws a
/// disabled control's text.
fn truetype_label(ctx: &ApiContext, memory: &mut dyn GuestMemory, hdc: u32, rect: Rect, text: &[u16], format: u32, disabled: bool) {
    let set_color = |color: gfx::Rgb| {
        if let Some(dc) = ctx.shared.borrow_mut().gdi.dcs.get_mut(&hdc) {
            dc.attrs.text_color = gfx::rgb_to_colorref(color);
        }
    };
    if disabled {
        set_color(sys_color(20));
        control_text(ctx, memory, hdc, rect.offset(1, 1), text, format);
        set_color(sys_color(16));
    } else {
        set_color(sys_color(18));
    }
    control_text(ctx, memory, hdc, rect, text, format);
}

fn select_font(ctx: &ApiContext, hwnd: u32, hdc: u32) {
    let mut shared = ctx.shared.borrow_mut();
    let font = control_font(&shared, hwnd);
    if let Some(dc) = shared.gdi.dcs.get_mut(&hdc) {
        dc.attrs.font = font;
        dc.attrs.bk_mode = 1;
    }
}

fn with_client<R>(
    ctx: &ApiContext,
    hwnd: u32,
    paint: impl FnOnce(&mut Painter<'_>) -> R,
) -> Option<R> {
    let mut shared = ctx.shared.borrow_mut();
    with_painter(&mut shared, hwnd, true, paint)
}

// ── Button ───────────────────────────────────────────────────────────────

/// Draw a button's image (`button_image`) with its top left at (x, y):
/// BM_SETIMAGE's icon or bitmap, or its image list's image for the
/// button's state (the first, when the list has one).
fn draw_button_image(ctx: &ApiContext, memory: &mut dyn GuestMemory, hdc: u32, window: &crate::win32::GuestWindow, x: i32, y: i32, disabled: bool) {
    let extras = &window.control.button;
    if let Some(list) = extras.list.filter(|l| l.list != 0) {
        let call = |memory: &mut dyn GuestMemory, name: &str, args: &[u32]| crate::win32::dispatch_with_memory(ctx, memory, "COMCTL32.dll", &crate::kernel::pe::ImportName::ByName(name.into()), args, 0).map_or(0, |o| o.value);
        let count = call(memory, "ImageList_GetImageCount", &[list.list]);
        // PBS_NORMAL 1, PBS_DISABLED 4: an image a state, else the one.
        let index = if count >= 4 && disabled { 3 } else { 0 };
        call(memory, "ImageList_Draw", &[list.list, index, hdc, x as u32, y as u32, 0]);
        return;
    }
    let (kind, handle) = extras.image;
    if kind == IMAGE_ICON {
        let image = ctx.shared.borrow().gui.icons.get(&handle).map(|i| i.large.clone());
        if let Some(image) = image {
            crate::win32::icon::draw_image(ctx, memory, hdc, x, y, &image, None, disabled);
        }
        return;
    }
    let Some(source) = ctx.shared.borrow().gdi.bitmap_surface(handle).cloned() else { return };
    gdi::with_dc(ctx, memory, hdc, |target, dctx| {
        let params = gfx::BlitParams {
            dest: dctx.rect(x, y, x + source.width, y + source.height),
            src_x: 0,
            src_y: 0,
            src_width: source.width,
            src_height: source.height,
            rop: 0xCC,
            fill: &dctx.fill,
            origin: dctx.brush_origin(),
            dest_colors: dctx.mono,
            src_background: 0xFFFFFF,
        };
        gfx::blit(target.surface, target.clip, Some(&source), &params);
    });
}

/// A push button's face with an image or the shield (#959; `taskdlg.c`
/// round 959, run 50496667160, where the ink fell): with BS_ICON or
/// BS_BITMAP the image alone in the middle; else the image (or the
/// shield, 16 pixels) and the label after it, the two centred together
/// (an image list's margins round its image, its alignment putting it
/// to the right, above or below instead). False when the button has
/// neither, to draw its label alone.
fn paint_push_content(ctx: &ApiContext, memory: &mut dyn GuestMemory, hdc: u32, window: &crate::win32::GuestWindow, rect: Rect, units: &[u16], offset: i32) -> bool {
    let image = button_image(ctx, window);
    let shield = window.control.button.shield;
    if image.is_none() && !shield {
        return false;
    }
    let disabled = window.disabled;
    let label = without_mnemonic(units);
    let alone = window.style & (BS_ICON | BS_BITMAP) != 0;
    let (lw, lh) = if alone || label.is_empty() { (0, 0) } else { label_extent(ctx, hdc, &label) };
    let (cx, cy) = ((rect.left + rect.right) / 2 + offset, (rect.top + rect.bottom) / 2 + offset);
    if let Some(((iw, ih), m, align)) = image {
        let (aw, ah) = (iw + m[0] + m[2], ih + m[1] + m[3]);
        let (ix, iy, label_rect) = match align {
            // BUTTON_IMAGELIST_ALIGN_RIGHT, _TOP, _BOTTOM, _CENTER.
            1 => {
                let left = cx - (lw + aw) / 2;
                (left + lw + m[0], cy - ih / 2, Rect::new(left, rect.top, left + lw, rect.bottom))
            }
            2 => {
                let top = cy - (ah + lh) / 2;
                (cx - iw / 2, top + m[1], Rect::new(rect.left, top + ah, rect.right, top + ah + lh))
            }
            3 => {
                let top = cy - (ah + lh) / 2;
                (cx - iw / 2, top + lh + m[1], Rect::new(rect.left, top, rect.right, top + lh))
            }
            4 => (cx - iw / 2, cy - ih / 2, Rect::new(0, 0, 0, 0)),
            _ => {
                let left = cx - (lw + aw) / 2;
                (left + m[0], cy - ih / 2, Rect::new(left + aw, rect.top, left + aw + lw, rect.bottom))
            }
        };
        draw_button_image(ctx, memory, hdc, window, ix, iy, disabled);
        if lw > 0 && align != 4 {
            let format = if matches!(align, 2 | 3) { 0x1 | 0x20 } else { 0x4 | 0x20 };
            control_text(ctx, memory, hdc, label_rect, units, format);
        }
        return true;
    }
    // The shield, 16 pixels, before the label.
    let left = cx - (LINK_SHIELD + lw) / 2;
    if let Some(icon) = crate::win32::icon::system_icon(32518) {
        crate::win32::icon::draw_image(ctx, memory, hdc, left, cy - LINK_SHIELD / 2, &icon.small, None, disabled);
    }
    if lw > 0 {
        control_text(ctx, memory, hdc, Rect::new(left + LINK_SHIELD, rect.top, left + LINK_SHIELD + lw, rect.bottom), units, 0x4 | 0x20);
    }
    true
}

/// A command link (BS_COMMANDLINK, BS_DEFCOMMANDLINK; #959), as the
/// theme draws one (`taskdlg.c` round 959, run 50496667160): no face
/// until pressed, hot or focused (then the theme's push button's); its
/// arrow (or the shield) 7 from the left, 10 from the top; the title
/// after it in "Segoe UI" 16 pixels in the theme's blue (#0078D7; grey
/// #7E859C disabled), the note below in "Segoe UI" 12 in the button's
/// text colour, both broken into the room left as `command_link_ideal`.
fn paint_command_link(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, hdc: u32, window: &crate::win32::GuestWindow) {
    let (cw, ch) = client_size(window);
    let rect = Rect::new(0, 0, cw, ch);
    let focused = ctx.shared.borrow().gui.focus_hwnd == hwnd;
    let disabled = window.disabled;
    let pressed = window.control.pressed;
    let extras = window.control.button.clone();
    let (_, _, fill) = control_colors(ctx, memory, hwnd, WM_CTLCOLORBTN, hdc);
    let hot = window.control.hot;
    let face = (pressed || focused || hot || window.style & 0xF == 0xF)
        .then(|| crate::win32::uxtheme::look::look(crate::win32::uxtheme::look::Class::Button, 1, themed_push_state(disabled, pressed, true, hot)))
        .flatten();
    with_client(ctx, hwnd, |p| {
        if let gfx::Fill::Solid(color) = fill {
            p.fill(rect, color);
        }
        if let Some(look) = &face {
            crate::win32::uxtheme::draw::draw(p, look, rect);
        }
    });
    let (glyph, left) = match (extras.no_glyph, extras.shield) {
        (true, _) => (0, LINK_MARGIN),
        (false, true) => (LINK_SHIELD, LINK_MARGIN + LINK_SHIELD + LINK_GAP),
        (false, false) => (LINK_GLYPH, LINK_MARGIN + LINK_GLYPH + LINK_GAP),
    };
    if extras.shield && glyph > 0 {
        if let Some(icon) = crate::win32::icon::system_icon(32518) {
            crate::win32::icon::draw_image(ctx, memory, hdc, LINK_MARGIN, LINK_TOP + 2, &icon.small, None, disabled);
        }
    } else if glyph > 0 {
        // The arrow: a shaft and a head pointing right, in the title's blue.
        let blue = if disabled { 0x7E859C } else { 0x0078D7 };
        with_client(ctx, hwnd, |p| {
            let (x, y) = (LINK_MARGIN, LINK_TOP);
            p.fill(Rect::new(x + 3, y + 9, x + 15, y + 11), blue);
            for d in 0..7 {
                p.fill(Rect::new(x + 9 + d, y + 3 + d, x + 11 + d, y + 5 + d), blue);
                p.fill(Rect::new(x + 9 + d, y + 15 - d, x + 11 + d, y + 17 - d), blue);
            }
        });
    }
    let title = without_mnemonic(&crate::win32::unicode::title_units(&window.title));
    let (title_font, note_font) = command_link_fonts(ctx);
    let room = (cw - left - LINK_MARGIN).max(1);
    let saved = ctx.shared.borrow().gdi.dcs.get(&hdc).map(|dc| (dc.attrs.font, dc.attrs.text_color));
    let set = |font: u32, color: u32| {
        if let Some(dc) = ctx.shared.borrow_mut().gdi.dcs.get_mut(&hdc) {
            dc.attrs.font = font;
            dc.attrs.text_color = gfx::rgb_to_colorref(color);
        }
    };
    let offset = i32::from(pressed);
    set(title_font, if disabled { 0x7E859C } else { 0x0078D7 });
    let (_, title_lines) = word_wrapped_extent(&|piece: &[u16]| label_extent(ctx, hdc, piece).0, &title, room);
    // DT_WORDBREAK | DT_NOPREFIX | DT_LEFT.
    control_text(ctx, memory, hdc, Rect::new(left + offset, LINK_TOP + offset, cw - LINK_MARGIN + offset, ch), &title, 0x10 | 0x800);
    if !extras.note.is_empty() {
        set(note_font, if disabled { sys_color(17) } else { sys_color(18) });
        let top = LINK_TOP + title_lines * LINK_TITLE_LINE + 1;
        control_text(ctx, memory, hdc, Rect::new(left + offset, top + offset, cw - LINK_MARGIN + offset, ch), &extras.note, 0x10 | 0x800);
    }
    if let (Some((font, color)), Some(dc)) = (saved, ctx.shared.borrow_mut().gdi.dcs.get_mut(&hdc)) {
        dc.attrs.font = font;
        dc.attrs.text_color = color;
    }
    if focused {
        with_client(ctx, hwnd, |p| focus_rect(p, rect.inflate(-3, -3)));
    }
}

fn paint_button(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, hdc: u32) {
    let Some(window) = ctx.shared.borrow().gui.window(hwnd).cloned() else {
        return;
    };
    let kind = window.style & 0xF;
    let (cw, ch) = client_size(&window);
    let rect = Rect::new(0, 0, cw, ch);
    let focused = ctx.shared.borrow().gui.focus_hwnd == hwnd;
    let disabled = window.disabled;
    // Its label as UTF-16 (the TrueType font draws it whole, #677) and in
    // the code page (the bitmap faces').
    let units = crate::win32::unicode::title_units(&window.title);
    let text = crate::win32::unicode::ansi_per_unit(&units);
    select_font(ctx, hwnd, hdc);
    match kind {
        0xE | 0xF => paint_command_link(ctx, memory, hwnd, hdc, &window),
        0 | 1 if ctx.shared.borrow().uxtheme.window_themed(hwnd) => {
            // A themed program (comctl32 6): the theme's push button (not
            // in high contrast, nor themed off, #1051).
            let pressed = window.control.pressed || window.control.check & 0x4 != 0;
            let state = themed_push_state(disabled, pressed, kind == 1 || focused, window.control.hot);
            let look = crate::win32::uxtheme::look::look(crate::win32::uxtheme::look::Class::Button, 1, state);
            let (_, _, fill) = control_colors(ctx, memory, hwnd, WM_CTLCOLORBTN, hdc);
            with_client(ctx, hwnd, |p| {
                // The corners show the parent's background.
                if let gfx::Fill::Solid(color) = fill {
                    p.fill(rect, color);
                }
                if let Some(look) = &look {
                    crate::win32::uxtheme::draw::draw(p, look, rect);
                }
            });
            let color = look.map_or(sys_color(18), |look| look.text);
            if let Some(dc) = ctx.shared.borrow_mut().gdi.dcs.get_mut(&hdc) {
                dc.attrs.text_color = gfx::rgb_to_colorref(color);
            }
            if !paint_push_content(ctx, memory, hdc, &window, rect, &units, 0) {
                control_text(ctx, memory, hdc, rect, &units, 0x1 | 0x4 | 0x20);
            }
            if focused {
                with_client(ctx, hwnd, |p| focus_rect(p, rect.inflate(-3, -3)));
            }
        }
        0 | 1 => {
            let pressed = window.control.pressed || window.control.check & 0x4 != 0;
            let default = kind == 1;
            with_client(ctx, hwnd, |p| {
                p.fill(rect, sys_color(15));
                let mut face = rect;
                if default || focused {
                    p.hline(0, cw, 0, 0);
                    p.hline(0, cw, ch - 1, 0);
                    p.vline(0, 0, ch, 0);
                    p.vline(cw - 1, 0, ch, 0);
                    face = rect.inflate(-1, -1);
                }
                if pressed {
                    p.hline(face.left, face.right, face.top, sys_color(16));
                    p.hline(face.left, face.right, face.bottom - 1, sys_color(16));
                    p.vline(face.left, face.top, face.bottom, sys_color(16));
                    p.vline(face.right - 1, face.top, face.bottom, sys_color(16));
                } else {
                    p.raised_button(face);
                }
            });
            let offset = if pressed { 1 } else { 0 };
            let color = if disabled {
                sys_color(16)
            } else {
                sys_color(18)
            };
            if let Some(dc) = ctx.shared.borrow_mut().gdi.dcs.get_mut(&hdc) {
                dc.attrs.text_color = gfx::rgb_to_colorref(color);
            }
            if !paint_push_content(ctx, memory, hdc, &window, rect, &units, offset) {
                control_text(ctx, memory, hdc, rect.offset(offset, offset), &units, 0x1 | 0x4 | 0x20);
            }
            if focused {
                with_client(ctx, hwnd, |p| focus_rect(p, rect.inflate(-4, -4)));
            }
        }
        7 => {
            let (text_color, _, fill) = control_colors(ctx, memory, hwnd, WM_CTLCOLORBTN, hdc);
            let _ = text_color;
            let truetype = control_truetype(ctx, hwnd);
            let face = control_face(ctx, hwnd);
            // The caption's size: in the control's TrueType font, else in
            // its bitmap face.
            let (label_width, label_height) = if truetype {
                label_extent(ctx, hdc, &without_mnemonic(&units))
            } else {
                (user::text_width_in(face, &text), face.height)
            };
            let top = label_height / 2;
            let _ = fill;
            with_client(ctx, hwnd, |p| {
                // Group boxes are transparent: only the frame and caption.
                let frame = Rect::new(0, top, cw, ch);
                p.hline(frame.left, frame.right - 1, frame.top, sys_color(16));
                p.vline(frame.left, frame.top, frame.bottom - 1, sys_color(16));
                p.hline(frame.left, frame.right - 1, frame.bottom - 2, sys_color(16));
                p.vline(frame.right - 2, frame.top, frame.bottom - 1, sys_color(16));
                p.hline(
                    frame.left + 1,
                    frame.right - 2,
                    frame.top + 1,
                    sys_color(20),
                );
                p.vline(
                    frame.left + 1,
                    frame.top + 1,
                    frame.bottom - 2,
                    sys_color(20),
                );
                p.hline(frame.left, frame.right, frame.bottom - 1, sys_color(20));
                p.vline(frame.right - 1, frame.top, frame.bottom, sys_color(20));
                let width = label_width;
                if width > 0 {
                    p.fill(Rect::new(7, 0, 9 + width + 2, label_height), sys_color(15));
                    if truetype {
                        return;
                    }
                    if disabled {
                        p.disabled_text_in(face, 9, 0, &text);
                    } else {
                        p.mnemonic_text_in(face, 9, 0, &text, sys_color(18));
                    }
                }
            });
            if truetype && label_width > 0 {
                truetype_label(ctx, memory, hdc, Rect::new(9, 0, cw, label_height), &units, 0x20, disabled);
            }
        }
        2 | 3 | 4 | 5 | 6 | 9 => {
            let (_, _, fill) = control_colors(ctx, memory, hwnd, WM_CTLCOLORBTN, hdc);
            let truetype = control_truetype(ctx, hwnd);
            let face = control_face(ctx, hwnd);
            let radio = kind == 4 || kind == 9;
            let check = window.control.check & 0x3;
            let pressed = window.control.pressed;
            let box_y = (ch - 13) / 2;
            // A themed program (comctl32 6): the theme's box.
            let themed_box = ctx.shared.borrow().uxtheme.window_themed(hwnd).then(|| {
                use crate::win32::uxtheme::look::{look, Class};
                look(Class::Button, if radio { 2 } else { 3 }, themed_check_state(check, pressed, disabled, radio, window.control.hot))
            }).flatten();
            with_client(ctx, hwnd, |p| {
                if let gfx::Fill::Solid(color) = fill {
                    p.fill(rect, color);
                }
                let b = Rect::sized(0, box_y, 13, 13);
                if let Some(look) = &themed_box {
                    crate::win32::uxtheme::draw::draw(p, look, b);
                } else if radio {
                    let face = if pressed || disabled {
                        sys_color(15)
                    } else {
                        sys_color(5)
                    };
                    let rows = [
                        (4, 8),
                        (2, 10),
                        (1, 11),
                        (1, 11),
                        (0, 12),
                        (0, 12),
                        (0, 12),
                        (0, 12),
                        (1, 11),
                        (1, 11),
                        (2, 10),
                        (4, 8),
                    ];
                    for (dy, (x0, x1)) in rows.iter().enumerate() {
                        p.hline(b.left + x0, b.left + x1, b.top + dy as i32, face);
                    }
                    p.hline(b.left + 4, b.left + 8, b.top, sys_color(16));
                    p.hline(b.left + 2, b.left + 4, b.top + 1, sys_color(16));
                    p.hline(b.left + 8, b.left + 10, b.top + 1, sys_color(16));
                    p.vline(b.left, b.top + 4, b.top + 8, sys_color(16));
                    p.vline(b.left + 1, b.top + 2, b.top + 4, sys_color(16));
                    p.vline(b.left + 1, b.top + 8, b.top + 10, sys_color(16));
                    p.hline(b.left + 4, b.left + 8, b.top + 11, sys_color(20));
                    p.vline(b.left + 11, b.top + 4, b.top + 8, sys_color(20));
                    if check != 0 {
                        p.fill(
                            Rect::sized(b.left + 4, b.top + 4, 4, 4),
                            if disabled { sys_color(16) } else { 0 },
                        );
                        p.hline(
                            b.left + 5,
                            b.left + 7,
                            b.top + 3,
                            if disabled { sys_color(16) } else { 0 },
                        );
                        p.hline(
                            b.left + 5,
                            b.left + 7,
                            b.top + 8,
                            if disabled { sys_color(16) } else { 0 },
                        );
                    }
                } else {
                    p.fill(
                        b,
                        if pressed || disabled {
                            sys_color(15)
                        } else {
                            sys_color(5)
                        },
                    );
                    p.sunken(b);
                    if check != 0 {
                        let color = if disabled || check == 2 {
                            sys_color(16)
                        } else {
                            0
                        };
                        for i in 0..3 {
                            p.vline(b.left + 3 + i, b.top + 5 + i, b.top + 8 + i, color);
                        }
                        for i in 0..4 {
                            p.vline(b.left + 6 + i, b.top + 6 - i, b.top + 9 - i, color);
                        }
                    }
                }
                if truetype {
                    return;
                }
                let ty = (ch - face.height) / 2;
                if disabled {
                    p.disabled_text_in(face, 17, ty, &text);
                } else {
                    p.mnemonic_text_in(face, 17, ty, &text, sys_color(18));
                }
                if focused {
                    focus_rect(
                        p,
                        Rect::new(
                            15,
                            ty - 1,
                            19 + user::text_width_in(face, &text),
                            ty + face.height + 1,
                        ),
                    );
                }
            });
            if truetype {
                // The label in the control's TrueType font, beside the box.
                let (width, height) = label_extent(ctx, hdc, &without_mnemonic(&units));
                let ty = (ch - height) / 2;
                truetype_label(ctx, memory, hdc, Rect::new(17, 0, cw, ch), &units, 0x20 | 0x4, disabled);
                if focused {
                    with_client(ctx, hwnd, |p| focus_rect(p, Rect::new(15, ty - 1, 19 + width, ty + height + 1)));
                }
            }
        }
        0xB => {
            // Owner-draw: WM_DRAWITEM to the parent.
            let state = (window.control.pressed as u32)
                | if focused { 0x10 } else { 0 }
                | if disabled { 0x4 } else { 0 };
            send_draw_item(ctx, memory, window.parent, [4, window.id, 0, 1, state, hwnd, hdc], (cw, ch));
        }
        _ => {}
    }
}

/// Whether a button of style `kind` shows the pointer over it: in a
/// themed program (comctl32 6), push buttons, check boxes, radio buttons
/// and command links do (PBS_HOT, CBS_*HOT, RBS_*HOT), as Windows'.
fn hot_tracks(kind: u32) -> bool {
    matches!(kind, 0..=6 | 9 | 0xE | 0xF)
}

/// The pointer moved over a button without the button pressed: a themed
/// one turns hot and asks for WM_MOUSELEAVE (TrackMouseEvent TME_LEAVE, as
/// Windows' buttons do) to turn back.
fn hot_track(ctx: &ApiContext, hwnd: u32, kind: u32) {
    if !crate::win32::uxtheme::themed(ctx) || !hot_tracks(kind) {
        return;
    }
    let turned = {
        let mut shared = ctx.shared.borrow_mut();
        let gui = &mut shared.gui;
        let Some(w) = gui.window_mut(hwnd) else { return };
        if w.disabled || w.control.hot {
            false
        } else {
            w.control.hot = true;
            gui.mouse_leave = hwnd;
            true
        }
    };
    if turned {
        redraw(ctx, hwnd);
    }
}

/// The theme's push button state (BP_PUSHBUTTON): disabled, pressed,
/// defaulted (the default button, or the focused one), normal.
pub fn themed_push_state(disabled: bool, pressed: bool, default: bool, hot: bool) -> i32 {
    if disabled {
        4
    } else if pressed {
        3
    } else if hot {
        2
    } else if default {
        5
    } else {
        1
    }
}

/// The theme's check box or radio button state: unchecked, checked, mixed
/// (check boxes only) x normal, hot, pressed, disabled.
pub fn themed_check_state(check: u32, pressed: bool, disabled: bool, radio: bool, hot: bool) -> i32 {
    let base = match check & 3 {
        0 => 0,
        2 if !radio => 8,
        _ => 4,
    };
    base + if disabled {
        4
    } else if pressed {
        3
    } else if hot {
        2
    } else {
        1
    }
}

fn focus_rect(p: &mut Painter<'_>, rect: Rect) {
    for x in rect.left..rect.right {
        if (x + rect.top) % 2 == 0 {
            p.pixel(x, rect.top, 0);
        }
        if (x + rect.bottom - 1) % 2 == 0 {
            p.pixel(x, rect.bottom - 1, 0);
        }
    }
    for y in rect.top..rect.bottom {
        if (rect.left + y) % 2 == 0 {
            p.pixel(rect.left, y, 0);
        }
        if (rect.right - 1 + y) % 2 == 0 {
            p.pixel(rect.right - 1, y, 0);
        }
    }
}

fn button_click(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32) {
    let (style, parent) = ctx
        .shared
        .borrow()
        .gui
        .window(hwnd)
        .map(|w| (w.style, w.parent))
        .unwrap_or((0, 0));
    match style & 0xF {
        3 => {
            if let Some(w) = ctx.shared.borrow_mut().gui.window_mut(hwnd) {
                w.control.check = if w.control.check & 3 == 0 { 1 } else { 0 };
            }
        }
        6 => {
            if let Some(w) = ctx.shared.borrow_mut().gui.window_mut(hwnd) {
                w.control.check = (w.control.check + 1) % 3;
            }
        }
        9 => {
            // Uncheck the other auto radio buttons of the group.
            let group = radio_group(ctx, parent, hwnd);
            for other in group {
                if let Some(w) = ctx.shared.borrow_mut().gui.window_mut(other) {
                    if w.style & 0xF == 9 {
                        w.control.check = (other == hwnd) as u32;
                    }
                }
                redraw(ctx, other);
            }
        }
        _ => {}
    }
    redraw(ctx, hwnd);
    notify_parent(ctx, memory, hwnd, BN_CLICKED);
}

/// The WS_GROUP-delimited group containing `hwnd` among its siblings.
fn radio_group(ctx: &ApiContext, parent: u32, hwnd: u32) -> Vec<u32> {
    let shared = ctx.shared.borrow();
    let siblings: Vec<u32> = user::children(&shared.gui, parent)
        .into_iter()
        .rev()
        .collect();
    let Some(position) = siblings.iter().position(|h| *h == hwnd) else {
        return vec![hwnd];
    };
    let style = |h: u32| shared.gui.window(h).map(|w| w.style).unwrap_or(0);
    let mut start = position;
    while start > 0 && style(siblings[start]) & WS_GROUP == 0 {
        start -= 1;
    }
    let mut end = position + 1;
    while end < siblings.len() && style(siblings[end]) & WS_GROUP == 0 {
        end += 1;
    }
    siblings[start..end].to_vec()
}

/// BCM_GETIDEALSIZE.
const BCM_GETIDEALSIZE: u32 = 0x1601;

/// The lines DrawText breaks `text` into in `room` pixels with
/// DT_WORDBREAK | DT_EDITCONTROL, as DT_CALCRECT measures them: the
/// widest line and how many. Windows' (#908, `taskdlg.c`, run
/// 50481261240, through BCM_GETIDEALSIZE of BS_MULTILINE buttons): a
/// line takes the words that fit; a word wider than the room is cut
/// into pieces of the characters that fit (one at least), and what is
/// left of it starts the next line, which goes on with the next words;
/// a line that ends where a word follows counts the blank after it when
/// that fits too ("nnnnn mm" and "nnnnnn" in 92 pixels: 90 wide, not
/// 85); a line feed ends a line. `width` measures a piece of a line.
pub fn wrapped_extent(width: &dyn Fn(&[u16]) -> i32, text: &[u16], room: i32) -> (i32, i32) {
    let (newline, space) = (u16::from(b'\n'), u16::from(b' '));
    let (mut widest, mut lines) = (0, 0);
    for paragraph in text.split(|u| *u == newline) {
        let paragraph = paragraph.strip_suffix(&[u16::from(b'\r')]).unwrap_or(paragraph);
        let mut line: Vec<u16> = Vec::new();
        for word in paragraph.split(|u| *u == space) {
            let joined = if line.is_empty() { word.to_vec() } else { [line.as_slice(), &[space], word].concat() };
            if width(&joined) <= room {
                line = joined;
                continue;
            }
            if !line.is_empty() {
                let with_blank = width(&[line.as_slice(), &[space]].concat());
                widest = widest.max(if with_blank <= room { with_blank } else { width(&line) });
                lines += 1;
            }
            // The word alone, cut where it does not fit.
            let mut rest = word;
            while width(rest) > room && rest.len() > 1 {
                let fits = (1..rest.len()).take_while(|&n| width(&rest[..n]) <= room).last().unwrap_or(1);
                widest = widest.max(width(&rest[..fits]));
                lines += 1;
                rest = &rest[fits..];
            }
            line = rest.to_vec();
        }
        widest = widest.max(width(&line));
        lines += 1;
    }
    (widest, lines)
}

/// The lines DrawText breaks `text` into in `room` pixels with
/// DT_WORDBREAK alone (no DT_EDITCONTROL), and the widest, as a command
/// link measures its title and note (#959; `taskdlg.c` round 959, run
/// 50496667160, the "command link wrapping" lines): unlike
/// `wrapped_extent` a word wider than the room is not cut but has a
/// line of its own, counted whole; the text's last word, though, counts
/// only the characters of it that fit (two at least: "nnnnnnnnnnnnnnnnnnnnnnnn"
/// alone in 20 pixels is 18 wide, in 16 as wide as it is). A line's
/// blank before the break counts when it fits.
pub fn word_wrapped_extent(width: &dyn Fn(&[u16]) -> i32, text: &[u16], room: i32) -> (i32, i32) {
    let (newline, space) = (u16::from(b'\n'), u16::from(b' '));
    let (mut widest, mut lines) = (0, 0);
    let paragraphs: Vec<&[u16]> = text.split(|u| *u == newline).collect();
    for (p, paragraph) in paragraphs.iter().enumerate() {
        let paragraph = paragraph.strip_suffix(&[u16::from(b'\r')]).unwrap_or(paragraph);
        let words: Vec<&[u16]> = paragraph.split(|u| *u == space).collect();
        let mut line: Vec<u16> = Vec::new();
        let close = |line: &[u16], last: bool| -> i32 {
            let full = width(line);
            if !last || full <= room || line.contains(&space) {
                return full;
            }
            // The last word, cut to the characters that fit.
            let fit = (1..=line.len()).rev().find(|n| width(&line[..*n]) <= room).unwrap_or(0);
            if fit >= 2 { width(&line[..fit]) } else { full }
        };
        for word in &words {
            let joined = if line.is_empty() { word.to_vec() } else { [line.as_slice(), &[space], word].concat() };
            if line.is_empty() || width(&joined) <= room {
                line = joined;
                continue;
            }
            let with_blank = width(&[line.as_slice(), &[space]].concat());
            widest = widest.max(if with_blank <= room { with_blank } else { width(&line) });
            lines += 1;
            line = word.to_vec();
        }
        widest = widest.max(close(&line, p + 1 == paragraphs.len()));
        lines += 1;
    }
    (widest, lines)
}

/// A command link's parts (#959; `taskdlg.c` round 959, run
/// 50496667160, the theme's BP_COMMANDLINK: content margins 7 7 10 10,
/// its arrow BP_COMMANDLINKGLYPH 20 x 20): the arrow, or the shield in
/// its place (16), 7 from the left and 6 before the texts; the texts 7
/// from the right; the title's lines 10 from the top in the theme's
/// font, "Segoe UI" 16 pixels (lines of 21), whatever font the button
/// was given; the note a pixel below them in "Segoe UI" 12 (lines of
/// 15), and 10 below the last line.
pub const LINK_MARGIN: i32 = 7;
pub const LINK_GLYPH: i32 = 20;
pub const LINK_SHIELD: i32 = 16;
pub const LINK_GAP: i32 = 6;
pub const LINK_TOP: i32 = 10;
pub const LINK_TITLE_LINE: i32 = 21;
pub const LINK_NOTE_LINE: i32 = 15;

/// What surrounds a command link's texts across: its margins, and its
/// arrow (or shield) and the gap after it (40, 36 with the shield, 14
/// without either: a task dialog's TDF_USE_COMMAND_LINKS_NO_ICON).
pub fn command_link_padding(shield: bool, glyph: bool) -> i32 {
    2 * LINK_MARGIN + match (glyph, shield) {
        (false, _) => 0,
        (true, true) => LINK_SHIELD + LINK_GAP,
        (true, false) => LINK_GLYPH + LINK_GAP,
    }
}

/// BCM_GETIDEALSIZE of a command link (#959; `taskdlg.c`, runs
/// 50481261240 and 50496667160, in five fonts given, all alike): given
/// a width more than what surrounds the texts (`padding`), the title and
/// the note break into the room left (`word_wrapped_extent`) and the
/// answer is the wider of them with that round it, no wider than the
/// width given; given less (0 among them), the texts stay on their own
/// lines and the answer is the width given. The height: 10, the title's
/// lines, a pixel and the note's lines when there is a note, 10; 41 at
/// least. A link without a title answers the width given.
/// `title_width` and `note_width` measure in the two fonts.
pub fn command_link_ideal(title: &[u16], note: &[u16], padding: i32, given: i32, title_width: &dyn Fn(&[u16]) -> i32, note_width: &dyn Fn(&[u16]) -> i32) -> (i32, i32) {
    let wrapping = given > padding;
    let room = if wrapping { given - padding } else { i32::MAX };
    let measure = |text: &[u16], width: &dyn Fn(&[u16]) -> i32| if text.is_empty() { (0, 0) } else { word_wrapped_extent(&|piece: &[u16]| if piece.is_empty() { 0 } else { width(piece) }, text, room) };
    let (title_w, title_lines) = measure(title, title_width);
    let (note_w, note_lines) = measure(note, note_width);
    let height = 2 * LINK_TOP + title_lines * LINK_TITLE_LINE + if note_lines > 0 { 1 + note_lines * LINK_NOTE_LINE } else { 0 };
    let width = if wrapping && !title.is_empty() { given.min(title_w.max(note_w) + padding) } else { given };
    (width, height.max(2 * LINK_TOP + LINK_TITLE_LINE))
}

/// The fonts of a command link's title and note: "Segoe UI" 16 and 12
/// pixels (the theme's BP_COMMANDLINK font, and its note's), made once
/// a process.
#[derive(Clone, Copy, Debug, Default)]
struct LinkFonts(u32, u32);

pub fn command_link_fonts(ctx: &ApiContext) -> (u32, u32) {
    let mut shared = ctx.shared.borrow_mut();
    let made = *shared.gui.ext.get::<LinkFonts>();
    if made.0 != 0 && shared.gdi.objects.contains_key(&made.0) && shared.gdi.objects.contains_key(&made.1) {
        return (made.0, made.1);
    }
    let font = |height: i32| GdiObject::Font(LogFont { height, width: 0, escapement: 0, weight: 400, italic: false, underline: false, strike: false, charset: 1, pitch: 0, quality: 0, face: b"Segoe UI".to_vec() });
    let fonts = (shared.gdi.insert(font(-16)), shared.gdi.insert(font(-12)));
    *shared.gui.ext.get_mut::<LinkFonts>() = LinkFonts(fonts.0, fonts.1);
    fonts
}

/// What of a button's image is measured and drawn (#959): BM_SETIMAGE's
/// image (a push button's always, a check box's or a radio button's
/// with BS_ICON or BS_BITMAP), or BCM_SETIMAGELIST's list in its place:
/// its size, margins (left, top, right, bottom) and alignment.
pub fn button_image(ctx: &ApiContext, window: &crate::win32::GuestWindow) -> Option<((i32, i32), [i32; 4], u32)> {
    let extras = &window.control.button;
    if let Some(list) = extras.list.filter(|l| l.list != 0) {
        return Some((list.size, list.margins, list.align));
    }
    let (kind, handle) = extras.image;
    let push = matches!(window.style & 0xF, 0 | 1 | 0xC | 0xD) || window.style & 0x1000 != 0;
    if handle == 0 || !(push || window.style & (BS_ICON | BS_BITMAP) != 0) {
        return None;
    }
    let size = if kind == IMAGE_ICON {
        ctx.shared.borrow().gui.icons.get(&handle).map(|i| (i.large.width, i.large.height))
    } else {
        ctx.shared.borrow().gdi.bitmap_surface(handle).map(|s| (s.width, s.height))
    }?;
    Some((size, [0; 4], 0))
}

/// A button's ideal size with its image (#959; `taskdlg.c`, run
/// 50481261240, the "ideal image" lines): `plain` the size without it,
/// `push` whether the button is drawn as a push button (6 more round
/// the image then). Aligned left or right the image and its left and
/// right margins widen it, and it is as high as the image and its top
/// and bottom margins if that is more; on top or below they make it
/// higher and it is as wide as they are if that is more; centred the
/// image alone. (BM_SETIMAGE's image: no margins, at the left.)
pub fn ideal_with_image(plain: (i32, i32), image: (i32, i32), margins: [i32; 4], align: u32, push: bool) -> (i32, i32) {
    let pad = if push { 6 } else { 0 };
    let (across, down) = (image.0 + margins[0] + margins[2], image.1 + margins[1] + margins[3]);
    match align {
        2 | 3 => (plain.0.max(across + pad), plain.1 + down),
        4 => (across + pad, down + pad),
        _ => (plain.0 + across, plain.1.max(down + pad)),
    }
}

const BS_MULTILINE: u32 = 0x2000;
const BS_ICON: u32 = 0x40;
const BS_BITMAP: u32 = 0x80;
const IMAGE_ICON: u32 = 1;

/// BCM_GETIDEALSIZE's answer (#887, #908): the size a button fits its
/// label in, of comctl32 version 6's button only (version 5's answers 0
/// and leaves the SIZE alone). `given` is the SIZE the program passed.
/// Windows' (LABELS6 guest, run 50394543470; `taskdlg.c`, run
/// 50481261240; in DejaVu Sans 16 and 24, lines of 19 and 28, a label
/// DT_CALCRECT measures 150 and 229 wide, "0" 10 and 15):
///
/// - a push button is its label and 8 each way (158 x 27, 237 x 36); a
///   split button its label and 40 wide (190 x 27, 269 x 36); a check
///   box or a radio button its label and 2, the 13 of its mark and half
///   a "0" wide, a line and 2 high (170 x 21, 251 x 30); a BS_PUSHLIKE
///   one both (176 x 27, 257 x 36); a three-state box, a group box and
///   any button without a label the size it has;
/// - a line feed in the label starts a line, BS_MULTILINE or not ("one"
///   and "two", 29 wide: a push button 37 x 46);
/// - a BS_MULTILINE button given a width (a SIZE that is not 0 x 0)
///   breaks its label into the room that width leaves beside what
///   surrounds the label (`wrapped_extent`), and answers the widest
///   line and the lines with the same surroundings, which may be
///   narrower than the width given: 60 given, 58 x 84 (four lines);
/// - given a width with no room for the label (8 or less for a push
///   button), it answers that width, and the height given or 6 if that
///   is more (13 with a mark, 19 push-like): -1 x 6, 0 x 500.
///
/// With an image or an image list, `ideal_with_image`; with the shield
/// (BCM_SETSHIELD) a push or split button is 16 wider (run 50496667160:
/// 158 x 27 is 174 x 27); a command link: `command_link_ideal` (#959).
pub fn button_ideal_size_given(ctx: &ApiContext, hwnd: u32, given: (i32, i32)) -> Option<(i32, i32)> {
    if !crate::win32::uxtheme::themed(ctx) {
        return None;
    }
    let window = ctx.shared.borrow().gui.window(hwnd).cloned()?;
    let units = without_mnemonic(&crate::win32::unicode::title_units(&window.title));
    let (kind, push_like) = (window.style & 0xF, window.style & 0x1000 != 0);
    if matches!(kind, 0xE | 0xF) {
        return Some(command_link_size(ctx, &window, given.0));
    }
    let (mark, split) = (matches!(kind, 2 | 3 | 4 | 9), matches!(kind, 0xC | 0xD));
    if units.is_empty() || !(mark || split || matches!(kind, 0 | 1)) {
        return Some(client_size(&window));
    }
    let hdc = ctx.shared.borrow_mut().gdi.new_dc(gdi::DcTarget::Memory);
    select_font(ctx, hwnd, hdc);
    let line = label_extent(ctx, hdc, &units).1;
    let zero = units_extent(ctx, hdc, &[u16::from(b'0')]).0;
    let width = |piece: &[u16]| if piece.is_empty() { 0 } else { label_extent(ctx, hdc, piece).0 };
    let beside = 13 + zero / 2;
    // What surrounds the label, and the least height.
    let (around, above, least) = match (mark, push_like, split) {
        (_, _, true) => (40, 8, 6),
        (false, ..) => (8, 8, 6),
        (true, true, _) => (8 + beside, 8, 19),
        (true, false, _) => (2 + beside, 2, 13),
    };
    let wrapping = window.style & BS_MULTILINE != 0 && given != (0, 0);
    let size = if wrapping && given.0 <= around {
        (given.0, given.1.max(least))
    } else {
        let (widest, lines) = wrapped_extent(&width, &units, if wrapping { given.0 - around } else { i32::MAX });
        (widest + around, (lines * line + above).max(if mark && !push_like { 13 } else { 0 }))
    };
    ctx.shared.borrow_mut().gdi.dcs.remove(&hdc);
    let size = match button_image(ctx, &window) {
        Some((image, margins, align)) => ideal_with_image(size, image, margins, align, !mark || push_like),
        None => size,
    };
    let shield = window.control.button.shield && (split || matches!(kind, 0 | 1));
    Some((size.0 + if shield { LINK_SHIELD } else { 0 }, size.1))
}

/// A command link's ideal size given a width (`command_link_ideal`), in
/// its fonts (`command_link_fonts`).
pub fn command_link_size(ctx: &ApiContext, window: &crate::win32::GuestWindow, given: i32) -> (i32, i32) {
    let title = without_mnemonic(&crate::win32::unicode::title_units(&window.title));
    let extras = &window.control.button;
    let (title_font, note_font) = command_link_fonts(ctx);
    let hdc = ctx.shared.borrow_mut().gdi.new_dc(gdi::DcTarget::Memory);
    let in_font = |font: u32, piece: &[u16]| {
        if let Some(dc) = ctx.shared.borrow_mut().gdi.dcs.get_mut(&hdc) {
            dc.attrs.font = font;
        }
        label_extent(ctx, hdc, piece).0
    };
    let size = command_link_ideal(&title, &extras.note, command_link_padding(extras.shield, !extras.no_glyph), given, &|p| in_font(title_font, p), &|p| in_font(note_font, p));
    ctx.shared.borrow_mut().gdi.dcs.remove(&hdc);
    size
}

/// [`button_ideal_size_given`] with a SIZE of 0 x 0: the label on its
/// own lines.
pub fn button_ideal_size(ctx: &ApiContext, hwnd: u32) -> Option<(i32, i32)> {
    button_ideal_size_given(ctx, hwnd, (0, 0))
}

const BM_GETIMAGE: u32 = 0x00F6;
const BM_SETIMAGE: u32 = 0x00F7;
const BCM_SETIMAGELIST: u32 = 0x1602;
const BCM_GETIMAGELIST: u32 = 0x1603;
const BCM_SETNOTE: u32 = 0x1609;
const BCM_GETNOTE: u32 = 0x160A;
const BCM_GETNOTELENGTH: u32 = 0x160B;
const BCM_SETSHIELD: u32 = 0x160C;

/// A button's image, image list, note and shield (#959), as Windows'
/// version 6 button answers (`taskdlg.c` round 959, run 50496667160):
///
/// - BM_SETIMAGE keeps an IMAGE_BITMAP's or IMAGE_ICON's handle and
///   answers the one before (another type: 0, nothing kept); BM_GETIMAGE
///   answers the image of either type;
/// - BCM_SETIMAGELIST keeps the BUTTON_IMAGELIST (the list, its margins
///   and alignment) and answers 1; BCM_GETIMAGELIST writes it back;
/// - BCM_SETNOTE is a command link's only (others: 0 and
///   ERROR_NOT_SUPPORTED); BCM_GETNOTELENGTH its length; BCM_GETNOTE
///   copies it into a buffer of the size wParam points to, or as much
///   of it as fits with its NUL, says the size needed and answers 0 with
///   ERROR_INSUFFICIENT_BUFFER; without a note 0 and
///   ERROR_INVALID_PARAMETER;
/// - BCM_SETSHIELD shows or hides a push button's, a split button's or
///   a command link's shield and answers whether it was shown (Windows
///   answers the first 0, and nonzero values of no meaning after); other
///   buttons 0.
fn button_extras_message(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, msg: u32, wparam: u32, lparam: u32) -> u32 {
    let Some((style, extras)) = ctx.shared.borrow().gui.window(hwnd).map(|w| (w.style, w.control.button.clone())) else { return 0 };
    let kind = style & 0xF;
    let set = |f: &dyn Fn(&mut crate::win32::ButtonExtras)| {
        if let Some(w) = ctx.shared.borrow_mut().gui.window_mut(hwnd) {
            f(&mut w.control.button);
        }
    };
    let x64 = memory.ptr_size() == 8;
    let answer = match msg {
        BM_SETIMAGE if wparam <= IMAGE_ICON => {
            set(&|b| b.image = (wparam, lparam));
            extras.image.1
        }
        BM_SETIMAGE => return 0,
        BM_GETIMAGE => return extras.image.1,
        BCM_SETIMAGELIST => {
            if lparam == 0 {
                return 0;
            }
            let at = if x64 { 8 } else { 4 };
            let list = memory.read_u32(lparam).unwrap_or(0);
            let margins = [0, 1, 2, 3].map(|i| memory.read_u32(lparam + at + 4 * i).unwrap_or(0) as i32);
            let align = memory.read_u32(lparam + at + 16).unwrap_or(0);
            // The images' size, from the list (COMCTL32's).
            let out = user::scratch(ctx, 8);
            let _ = memory.write_u32(out, 0);
            let _ = memory.write_u32(out + 4, 0);
            let _ = crate::win32::dispatch_with_memory(ctx, memory, "COMCTL32.dll", &crate::kernel::pe::ImportName::ByName("ImageList_GetIconSize".into()), &[list, out, out + 4], 0);
            let size = (memory.read_u32(out).unwrap_or(0) as i32, memory.read_u32(out + 4).unwrap_or(0) as i32);
            user::free_scratch(ctx, out);
            set(&|b| b.list = Some(crate::win32::ButtonImageList { list, size, margins, align }));
            1
        }
        BCM_GETIMAGELIST => {
            if lparam == 0 {
                return 0;
            }
            let list = extras.list.unwrap_or_default();
            let at = if x64 { 8 } else { 4 };
            let _ = memory.write_u32(lparam, list.list);
            if x64 {
                let _ = memory.write_u32(lparam + 4, 0);
            }
            for (i, margin) in list.margins.iter().enumerate() {
                let _ = memory.write_u32(lparam + at + 4 * i as u32, *margin as u32);
            }
            let _ = memory.write_u32(lparam + at + 16, list.align);
            return 1;
        }
        BCM_SETNOTE if matches!(kind, 0xE | 0xF) => {
            let note = if lparam == 0 { Vec::new() } else { crate::win32::unicode::read_wstr(memory, lparam) };
            set(&|b| b.note = note.clone());
            1
        }
        BCM_SETNOTE => {
            ctx.shared.borrow_mut().last_error = 50; // ERROR_NOT_SUPPORTED
            return 0;
        }
        BCM_GETNOTELENGTH => return extras.note.len() as u32,
        BCM_GETNOTE => {
            let size = if wparam == 0 { 0 } else { memory.read_u32(wparam).unwrap_or(0) };
            if extras.note.is_empty() || wparam == 0 || lparam == 0 {
                ctx.shared.borrow_mut().last_error = 87; // ERROR_INVALID_PARAMETER
                return 0;
            }
            let needed = extras.note.len() as u32 + 1;
            let fits = size.min(needed);
            if fits > 0 {
                let bytes: Vec<u8> = extras.note.iter().take(fits as usize - 1).chain(core::iter::once(&0)).flat_map(|u| u.to_le_bytes()).collect();
                let _ = memory.write_bytes(lparam, &bytes);
            }
            if size < needed {
                let _ = memory.write_u32(wparam, needed);
                ctx.shared.borrow_mut().last_error = 122; // ERROR_INSUFFICIENT_BUFFER
                return 0;
            }
            return 1;
        }
        BCM_SETSHIELD if matches!(kind, 0 | 1 | 0xC | 0xD | 0xE | 0xF) => {
            set(&|b| b.shield = lparam != 0);
            u32::from(extras.shield)
        }
        _ => return 0,
    };
    redraw(ctx, hwnd);
    answer
}

fn button_proc(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    hwnd: u32,
    msg: u32,
    wparam: u32,
    lparam: u32,
) -> u32 {
    let kind = window_style(ctx, hwnd) & 0xF;
    match msg {
        BCM_GETIDEALSIZE => match (lparam != 0).then(|| (memory.read_u32(lparam).unwrap_or(0) as i32, memory.read_u32(lparam + 4).unwrap_or(0) as i32)).and_then(|given| button_ideal_size_given(ctx, hwnd, given)) {
            Some((cx, cy)) => {
                let _ = memory.write_u32(lparam, cx as u32);
                let _ = memory.write_u32(lparam + 4, cy as u32);
                1
            }
            None => 0,
        },
        BM_SETIMAGE | BM_GETIMAGE | BCM_SETIMAGELIST | BCM_GETIMAGELIST | BCM_SETNOTE | BCM_GETNOTE | BCM_GETNOTELENGTH | BCM_SETSHIELD => button_extras_message(ctx, memory, hwnd, msg, wparam, lparam),
        WM_PAINT => {
            let ps = user::scratch(ctx, 80);
            let hdc = user::begin_paint(ctx, memory, hwnd, ps);
            paint_button(ctx, memory, hwnd, hdc);
            user::end_paint(ctx, hwnd, hdc);
            user::free_scratch(ctx, ps);
            0
        }
        WM_ERASEBKGND => 1,
        WM_LBUTTONDOWN | WM_LBUTTONDBLCLK => {
            if kind == 7 {
                return 0;
            }
            ctx.shared.borrow_mut().gui.capture = hwnd;
            set_focus(ctx, memory, hwnd);
            if let Some(w) = ctx.shared.borrow_mut().gui.window_mut(hwnd) {
                w.control.pressed = true;
            }
            redraw(ctx, hwnd);
            0
        }
        WM_MOUSEMOVE => {
            if ctx.shared.borrow().gui.capture != hwnd {
                hot_track(ctx, hwnd, kind);
                return 0;
            }
            let (cw, ch) = ctx
                .shared
                .borrow()
                .gui
                .window(hwnd)
                .map(client_size)
                .unwrap_or((0, 0));
            let inside = Rect::new(0, 0, cw, ch).contains(lo(lparam), hi(lparam));
            let changed = {
                let mut shared = ctx.shared.borrow_mut();
                let w = shared.gui.window_mut(hwnd).unwrap();
                let changed = w.control.pressed != inside;
                w.control.pressed = inside;
                changed
            };
            if changed {
                redraw(ctx, hwnd);
            }
            0
        }
        WM_LBUTTONUP => {
            if ctx.shared.borrow().gui.capture != hwnd {
                return 0;
            }
            ctx.shared.borrow_mut().gui.capture = 0;
            let pressed = ctx
                .shared
                .borrow()
                .gui
                .window(hwnd)
                .map(|w| w.control.pressed)
                .unwrap_or(false);
            if let Some(w) = ctx.shared.borrow_mut().gui.window_mut(hwnd) {
                w.control.pressed = false;
            }
            redraw(ctx, hwnd);
            if pressed {
                button_click(ctx, memory, hwnd);
            }
            0
        }
        WM_KEYDOWN if wparam == 0x20 => {
            if let Some(w) = ctx.shared.borrow_mut().gui.window_mut(hwnd) {
                w.control.pressed = true;
            }
            redraw(ctx, hwnd);
            0
        }
        WM_KEYUP if wparam == 0x20 => {
            if let Some(w) = ctx.shared.borrow_mut().gui.window_mut(hwnd) {
                w.control.pressed = false;
            }
            button_click(ctx, memory, hwnd);
            0
        }
        WM_SETFOCUS | WM_KILLFOCUS | WM_ENABLE => {
            redraw(ctx, hwnd);
            0
        }
        // The pointer left a themed button that showed it over it.
        user::WM_MOUSELEAVE => {
            let was = ctx.shared.borrow_mut().gui.window_mut(hwnd).is_some_and(|w| core::mem::take(&mut w.control.hot));
            if was {
                redraw(ctx, hwnd);
            }
            0
        }
        WM_GETDLGCODE => match kind {
            1 => 0x2000 | 0x10,
            0 => 0x2000 | 0x20,
            4 | 9 => 0x2000 | 0x40,
            7 => 0x100,
            _ => 0x2000,
        },
        0x00F0 => ctx
            .shared
            .borrow()
            .gui
            .window(hwnd)
            .map(|w| w.control.check & 3)
            .unwrap_or(0),
        0x00F1 => {
            if let Some(w) = ctx.shared.borrow_mut().gui.window_mut(hwnd) {
                w.control.check = (w.control.check & !3) | (wparam & 3);
            }
            redraw(ctx, hwnd);
            0
        }
        0x00F2 => ctx
            .shared
            .borrow()
            .gui
            .window(hwnd)
            .map(|w| (w.control.check & 3) | if w.control.pressed { 4 } else { 0 })
            .unwrap_or(0),
        0x00F3 => {
            if let Some(w) = ctx.shared.borrow_mut().gui.window_mut(hwnd) {
                w.control.pressed = wparam != 0;
            }
            redraw(ctx, hwnd);
            0
        }
        0x00F4 => {
            if let Some(w) = ctx.shared.borrow_mut().gui.window_mut(hwnd) {
                w.style = (w.style & !0xFFFF) | (wparam & 0xFFFF);
            }
            if lparam != 0 {
                redraw(ctx, hwnd);
            }
            0
        }
        0x00F5 => {
            button_click(ctx, memory, hwnd);
            0
        }
        WM_SETTEXT => {
            let result = def_window_proc(ctx, memory, hwnd, msg, wparam, lparam);
            redraw(ctx, hwnd);
            result
        }
        WM_SETFONT => {
            if let Some(w) = ctx.shared.borrow_mut().gui.window_mut(hwnd) {
                w.font = wparam;
            }
            if lparam != 0 {
                redraw(ctx, hwnd);
            }
            0
        }
        WM_GETFONT => ctx
            .shared
            .borrow()
            .gui
            .window(hwnd)
            .map(|w| w.font)
            .unwrap_or(0),
        _ => def_window_proc(ctx, memory, hwnd, msg, wparam, lparam),
    }
}

// ── Static ───────────────────────────────────────────────────────────────

fn static_proc(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    hwnd: u32,
    msg: u32,
    wparam: u32,
    lparam: u32,
) -> u32 {
    match msg {
        WM_PAINT => {
            let ps = user::scratch(ctx, 80);
            let hdc = user::begin_paint(ctx, memory, hwnd, ps);
            let Some(window) = ctx.shared.borrow().gui.window(hwnd).cloned() else {
                return 0;
            };
            let (cw, ch) = client_size(&window);
            let rect = Rect::new(0, 0, cw, ch);
            let kind = window.style & 0x1F;
            select_font(ctx, hwnd, hdc);
            match kind {
                0..=2 | 0xB | 0xC => {
                    let (_, _, fill) = control_colors(ctx, memory, hwnd, WM_CTLCOLORSTATIC, hdc);
                    gdi::with_dc(ctx, memory, hdc, |target, dctx| {
                        let device = dctx.rect(0, 0, cw, ch);
                        target.fill_rect(
                            device,
                            &fill,
                            gfx::R2_COPYPEN,
                            dctx.brush_origin(),
                            dctx.mono,
                        );
                    });
                    if window.disabled {
                        if let Some(dc) = ctx.shared.borrow_mut().gdi.dcs.get_mut(&hdc) {
                            dc.attrs.text_color = gfx::rgb_to_colorref(sys_color(17));
                        }
                    }
                    let align = match kind {
                        1 => 0x1,
                        2 => 0x2,
                        _ => 0,
                    };
                    let wrap = if kind == 0xB || kind == 0xC {
                        0x20
                    } else {
                        0x10
                    };
                    let prefix = if window.style & 0x80 != 0 { 0x800 } else { 0 };
                    // (UTF-16: a Unicode program's label whole, #677.)
                    let units = crate::win32::unicode::title_units(&window.title);
                    // SS_SIMPLE is TextOut's line, not kerned, with every
                    // "&" drawn as a character, in comctl32 version 6
                    // always and in user32's static with SS_NOPREFIX;
                    // user32's without it is DrawText's line with the
                    // prefix underlined, as the other statics (#866,
                    // LABELS guest; #890, run 50469340782: "AVATAR &To
                    // office" in DejaVu Sans 16 inks 147 pixels in
                    // version 6, TextOutW's of the whole text, and in
                    // version 5 127 with the underline, or 147 with
                    // SS_NOPREFIX; disabled the same).
                    let text_out = kind == 0xB && (crate::win32::uxtheme::themed(ctx) || prefix != 0);
                    if text_out && crate::win32::ttfont::is_truetype(ctx, hdc) {
                        let color = ctx.shared.borrow().gdi.dcs.get(&hdc).map_or(0, |dc| dc.attrs.text_color);
                        crate::win32::ttfont::draw_text_in(ctx, memory, hdc, 0, 0, &units, color, Some(rect));
                    } else if text_out {
                        // (A bitmap face's two lines are one.)
                        control_text(ctx, memory, hdc, rect, &units, align | wrap | 0x800 | 0x40);
                    } else {
                        control_text(ctx, memory, hdc, rect, &units, align | wrap | prefix | 0x40);
                    }
                }
                4..=9 => {
                    let color = match kind {
                        4 | 7 => sys_color(6),
                        5 | 8 => sys_color(16),
                        _ => sys_color(20),
                    };
                    with_client(ctx, hwnd, |p| {
                        if kind <= 6 {
                            p.fill(rect, color);
                        } else {
                            p.hline(0, cw, 0, color);
                            p.hline(0, cw, ch - 1, color);
                            p.vline(0, 0, ch, color);
                            p.vline(cw - 1, 0, ch, color);
                        }
                    });
                }
                0x10..=0x12 => {
                    with_client(ctx, hwnd, |p| {
                        if kind != 0x11 {
                            p.hline(0, cw, 0, sys_color(16));
                            p.hline(0, cw, 1, sys_color(20));
                        }
                        if kind != 0x10 {
                            p.vline(0, 0, ch, sys_color(16));
                            p.vline(1, 0, ch, sys_color(20));
                        }
                        if kind == 0x12 {
                            p.sunken(rect);
                        }
                    });
                }
                0xD => {
                    send_draw_item(ctx, memory, window.parent, [5, window.id, 0, 1, 0, hwnd, hdc], (cw, ch));
                }
                0xE => paint_static_bitmap(ctx, memory, &window, hdc),
                3 => paint_static_icon(ctx, memory, &window, hdc),
                _ => {}
            }
            user::end_paint(ctx, hwnd, hdc);
            user::free_scratch(ctx, ps);
            0
        }
        WM_ERASEBKGND => 1,
        WM_NCHITTEST => {
            if window_style(ctx, hwnd) & 0x100 != 0 {
                1
            } else {
                user::HTTRANSPARENT as u32
            }
        }
        WM_SETTEXT => {
            let result = def_window_proc(ctx, memory, hwnd, msg, wparam, lparam);
            redraw(ctx, hwnd);
            result
        }
        WM_ENABLE => {
            redraw(ctx, hwnd);
            0
        }
        WM_CREATE => {
            load_static_image(ctx, memory, hwnd);
            def_window_proc(ctx, memory, hwnd, msg, wparam, lparam)
        }
        // STM_SETICON, and STM_SETIMAGE of a bitmap or an icon: keep the
        // image, answer the one it replaces.
        STM_SETICON | STM_SETIMAGE if msg == STM_SETICON || wparam <= 1 => {
            let image = if msg == STM_SETICON { wparam } else { lparam };
            let previous = ctx
                .shared
                .borrow_mut()
                .gui
                .window_mut(hwnd)
                .map(|w| std::mem::replace(&mut w.control.check, image))
                .unwrap_or(0);
            redraw(ctx, hwnd);
            previous
        }
        STM_GETICON | STM_GETIMAGE if msg == STM_GETICON || wparam <= 1 => ctx
            .shared
            .borrow()
            .gui
            .window(hwnd)
            .map(|w| w.control.check)
            .unwrap_or(0),
        STM_SETIMAGE | STM_GETIMAGE => 0,
        WM_GETDLGCODE => 0x100,
        _ => def_window_proc(ctx, memory, hwnd, msg, wparam, lparam),
    }
}

const STM_SETICON: u32 = 0x0170;
const STM_GETICON: u32 = 0x0171;
const STM_SETIMAGE: u32 = 0x0172;
const STM_GETIMAGE: u32 = 0x0173;

/// An SS_BITMAP static: its bitmap at the top left, stretched over the
/// control with SS_REALSIZECONTROL, centred on the colour of its top-left
/// pixel with SS_CENTERIMAGE.
fn paint_static_bitmap(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    window: &crate::win32::GuestWindow,
    hdc: u32,
) {
    let Some(source) = ctx
        .shared
        .borrow()
        .gdi
        .bitmap_surface(window.control.check)
        .cloned()
    else {
        return;
    };
    let (cw, ch) = client_size(window);
    let (bw, bh) = (source.width, source.height);
    let (x, y, w, h) = if window.style & 0x40 != 0 {
        (0, 0, cw, ch)
    } else if window.style & 0x200 != 0 {
        ((cw - bw) / 2, (ch - bh) / 2, bw, bh)
    } else {
        (0, 0, bw, bh)
    };
    let backdrop = (window.style & 0x240 == 0x200).then(|| source.get(0, 0)).flatten();
    gdi::with_dc(ctx, memory, hdc, |target, dctx| {
        if let Some(color) = backdrop {
            target.fill_rect(
                dctx.rect(0, 0, cw, ch),
                &gfx::Fill::Solid(color),
                gfx::R2_COPYPEN,
                dctx.brush_origin(),
                dctx.mono,
            );
        }
        let params = gfx::BlitParams {
            dest: dctx.rect(x, y, x + w, y + h),
            src_x: 0,
            src_y: 0,
            src_width: bw,
            src_height: bh,
            rop: 0xCC,
            fill: &dctx.fill,
            origin: dctx.brush_origin(),
            dest_colors: dctx.mono,
            src_background: 0xFFFFFF,
        };
        gfx::blit(target.surface, target.clip, Some(&source), &params);
    });
}

/// An SS_ICON or SS_BITMAP static made with a resource name for a title
/// ("#103" from a dialog template) loads that icon or bitmap from its
/// module and, unless SS_CENTERIMAGE or SS_REALSIZECONTROL keep its size,
/// takes the image's size.
fn load_static_image(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32) {
    let Some(window) = ctx.shared.borrow().gui.window(hwnd).cloned() else {
        return;
    };
    let kind = window.style & 0x1F;
    if (kind != 3 && kind != 0xE) || window.title.is_empty() {
        return;
    }
    let name = match window.title.strip_prefix('#').map(str::parse::<u32>) {
        Some(Ok(id)) => user::ResName::Id(id),
        _ => user::ResName::Name(window.title.to_ascii_uppercase()),
    };
    let (image, size) = if kind == 3 {
        match user::load_icon_named(ctx, memory, window.instance, &name) {
            Some(icon) => (icon, Some((32, 32))),
            None => return,
        }
    } else {
        let bitmap = user::load_bitmap_named(ctx, memory, window.instance, &name);
        let size = ctx.shared.borrow().gdi.bitmap_surface(bitmap).map(|s| (s.width, s.height));
        (bitmap, size)
    };
    if image == 0 {
        return;
    }
    let keep_size = window.style & 0x240 != 0;
    if let Some(w) = ctx.shared.borrow_mut().gui.window_mut(hwnd) {
        w.control.check = image;
        if let (Some((width, height)), false) = (size, keep_size) {
            // The client area takes the image's size; borders stay.
            let (cw, ch) = client_size(w);
            w.width += width - cw;
            w.height += height - ch;
        }
    }
}

/// An SS_ICON static: on its WM_CTLCOLORSTATIC background, the icon at its
/// standard size at the top left, stretched over the control with
/// SS_REALSIZECONTROL, centred with SS_CENTERIMAGE.
fn paint_static_icon(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    window: &crate::win32::GuestWindow,
    hdc: u32,
) {
    let (cw, ch) = client_size(window);
    let (_, _, fill) = control_colors(ctx, memory, window.hwnd, WM_CTLCOLORSTATIC, hdc);
    gdi::with_dc(ctx, memory, hdc, |target, dctx| {
        target.fill_rect(dctx.rect(0, 0, cw, ch), &fill, gfx::R2_COPYPEN, dctx.brush_origin(), dctx.mono);
    });
    let stretch = window.style & 0x40 != 0;
    let want = if stretch { cw.max(1) } else { 32 };
    let Some(image) = crate::win32::icon::icon_image(ctx, window.control.check, want) else {
        return;
    };
    let (w, h) = if stretch { (cw, ch) } else { (image.width, image.height) };
    let (x, y) = if window.style & 0x200 != 0 && !stretch {
        ((cw - w) / 2, (ch - h) / 2)
    } else {
        (0, 0)
    };
    crate::win32::icon::draw_image(ctx, memory, hdc, x, y, &image, Some((w, h)), window.disabled);
}

// ── Edit ─────────────────────────────────────────────────────────────────

fn edit_lines(text: &[u8]) -> Vec<(usize, usize)> {
    let mut lines = Vec::new();
    let mut start = 0;
    for (index, byte) in text.iter().enumerate() {
        if *byte == b'\n' {
            let end = if index > start && text[index - 1] == b'\r' {
                index - 1
            } else {
                index
            };
            lines.push((start, end));
            start = index + 1;
        }
    }
    lines.push((start, text.len()));
    lines
}

/// `edit_lines` broken further to fit `width` pixels, when given: after
/// the last space that fits, or inside a word longer than the line. A
/// line ends before the space it breaks at.
fn wrap_lines(text: &[u8], width: Option<i32>, advance: impl Fn(usize) -> i32) -> Vec<(usize, usize)> {
    let hard = edit_lines(text);
    let Some(width) = width.filter(|w| *w > 0) else {
        return hard;
    };
    let mut lines = Vec::with_capacity(hard.len());
    for (start, end) in hard {
        let mut pos = start;
        loop {
            let (mut x, mut space, mut over) = (0, None, None);
            for (i, &byte) in text.iter().enumerate().take(end).skip(pos) {
                x += advance(i);
                if byte == b' ' {
                    // Spaces may hang past the edge.
                    space = Some(i);
                } else if x > width {
                    over = Some(i);
                    break;
                }
            }
            let Some(over) = over else {
                lines.push((pos, end));
                break;
            };
            let (line_end, next) = match space {
                Some(space) => (space, space + 1),
                None => (over.max(pos + 1), over.max(pos + 1)),
            };
            lines.push((pos, line_end));
            pos = next;
        }
    }
    lines
}

/// How an edit control measures its text: in the TrueType face its
/// WM_SETFONT font names (`ttfont::names_truetype`), with the advances
/// GDI's GetTextExtentPoint32 gives that font, or else (no font, a
/// raster name such as MS Sans Serif) with OTW's bitmap face.
pub(crate) struct EditFont {
    /// Each byte's advance (the process's code page).
    advances: [i32; 256],
    /// A line's height: the font's cell.
    pub(crate) height: i32,
    /// The average width of a-z and A-Z, rounded (GdiGetCharDimensions):
    /// what EC_USEFONTINFO's margins come from.
    pub(crate) average: i32,
    pub(crate) truetype: bool,
    /// A TrueType font's least left and right side bearings
    /// (GetCharWidthInfo's), which its margins are no wider than.
    pub(crate) bearings: (i32, i32),
    face: &'static gfx::FontFace,
    /// The TrueType font, for the characters the code page lacks (#668).
    font: Option<crate::win32::ttfont::Font>,
}

impl EditFont {
    /// The font of a GDI font handle (0: the System font, #549).
    pub(crate) fn of(shared: &crate::win32::SharedState, handle: u32) -> Self {
        let handle = font_or_system(handle);
        let face = shared.gdi.font(handle).face();
        let truetype = crate::win32::ttfont::handle_font(shared, handle);
        let mut advances = [0; 256];
        let height = match &truetype {
            Some(font) => {
                let units = crate::win32::unicode::ansi_to_wide(&(0..=255u8).collect::<Vec<u8>>());
                for (byte, advance) in advances.iter_mut().enumerate() {
                    *advance = font.char_advance(units.get(byte).copied().unwrap_or(byte as u16) as u32);
                }
                font.text_metrics().height
            }
            None => {
                for (byte, advance) in advances.iter_mut().enumerate() {
                    *advance = face.advance(byte as u8);
                }
                face.height
            }
        };
        let letters: i32 = (b'a'..=b'z').chain(b'A'..=b'Z').map(|b| advances[b as usize]).sum();
        // A bitmap face draws the code page only: the characters it lacks
        // (Polish typed into Windows 95 Notepad, #696) come from the
        // TrueType font GDI realizes for its LOGFONT (by pitch: Arial,
        // Courier New), as a font linked to it.
        let is_truetype = truetype.is_some();
        let bearings = truetype.as_ref().map_or((0, 0), |font| font.min_side_bearings());
        let font = truetype.or_else(|| crate::win32::ttfont::Font::realize(&shared.ttfont, &shared.gdi.font(handle)));
        Self { advances, height: height.max(1), average: (letters + 26) / 52, truetype: is_truetype, bearings, face, font }
    }

    /// Where the pen goes after a byte: a tab to eight spaces.
    pub(crate) fn advance(&self, byte: u8) -> i32 {
        if byte == b'\t' {
            self.advances[b' ' as usize] * 8
        } else {
            self.advances[byte as usize]
        }
    }

    /// The width of ANSI text (tests; the control measures its UTF-16
    /// text, `units_width`).
    #[cfg(test)]
    pub(crate) fn width(&self, bytes: &[u8]) -> i32 {
        bytes.iter().map(|&b| self.advance(b)).sum()
    }

    /// Where the pen goes after UTF-16 unit `index` of `units`: a
    /// character of the code page as `advance` has it; one it lacks by the
    /// TrueType font (a surrogate pair's whole advance on its first half),
    /// a '?' in the bitmap face, which draws it so.
    pub(crate) fn unit_advance(&self, units: &[u16], index: usize) -> i32 {
        let unit = units[index];
        let byte = crate::win32::unicode::ansi_byte(unit);
        if byte != b'?' || unit == u16::from(b'?') {
            return self.advance(byte);
        }
        let Some(font) = &self.font else {
            return self.advance(b'?');
        };
        let high = |u: u16| (0xD800..0xDC00).contains(&u);
        let low = |u: u16| (0xDC00..0xE000).contains(&u);
        if low(unit) && index > 0 && high(units[index - 1]) {
            return 0;
        }
        let code = match units.get(index + 1) {
            Some(&next) if high(unit) && low(next) => 0x10000 + ((u32::from(unit) - 0xD800) << 10) + (u32::from(next) - 0xDC00),
            _ => u32::from(unit),
        };
        font.char_advance(code)
    }

    /// Whether a bitmap face lacks a UTF-16 unit (the code page has no
    /// byte for it) and the TrueType font standing in for it draws it.
    pub(crate) fn lacks(&self, unit: u16) -> bool {
        !self.truetype && self.font.is_some() && unit != u16::from(b'?') && crate::win32::unicode::ansi_byte(unit) == b'?'
    }

    /// The width of units `from..to` of `units`.
    pub(crate) fn units_width(&self, units: &[u16], from: usize, to: usize) -> i32 {
        (from..to.min(units.len())).map(|index| self.unit_advance(units, index)).sum()
    }
}

/// A line of an edit control as Uniscribe lays it out in a TrueType
/// font (#884): Windows' edit places, hits and draws its text with
/// ScriptStringAnalyse's line, kerned and with the font's ligatures, as
/// DrawText's line is (`gdi::draw_text_line`), not a character after
/// another as GetTextExtentPoint32W measures. Measured on Windows Server
/// 2025 and 2022 (scripts/windows-oracle/edit884.c, run 50471923468), in
/// DejaVu Sans at 16: "AVATAR To office" has EM_POSFROMCHAR and the
/// caret at ScriptStringCPtoX's 0 10 20 30 38 49 ... 119 from the
/// formatting rectangle's left where the extents are 0 11 22 33 42 53
/// ... 127, and ends at 128 for 136.
pub(crate) struct Placed {
    /// Each code unit's leading and trailing edge from the line's left
    /// (ScriptStringCPtoX's).
    edges: Vec<(i32, i32)>,
    /// The clusters, left to right: their first unit and the one after
    /// their last, their left and right edge, and whether a caret stops
    /// between their characters (a ligature's, each a share of its
    /// width; not a letter and its combining mark's).
    clusters: Vec<(usize, usize, i32, i32, bool)>,
    /// The line's width.
    pub(crate) width: i32,
}

impl Placed {
    /// Where the caret before unit `index` is, from the line's left: the
    /// trailing edge of the unit before it (in "A\u{301}V" 0, 11 and 11:
    /// the mark has no place of its own).
    pub(crate) fn x(&self, index: usize) -> i32 {
        match index {
            0 => self.edges.first().map_or(0, |edge| edge.0),
            _ => self.edges.get(index - 1).map_or(self.width, |edge| edge.1),
        }
    }

    /// Unit `index`'s leading edge: where its highlight starts. A
    /// combining mark's is its letter's (selected alone, "A\u{301}"'s
    /// mark is highlighted from the A's left to the cluster's right).
    pub(crate) fn leading(&self, index: usize) -> i32 {
        self.edges.get(index).map_or(self.width, |edge| edge.0)
    }

    /// The caret place nearest `x` (from the line's left), as
    /// ScriptStringXtoCP has it: in a cluster, the character whose share
    /// of the width holds `x`, and the next one from that share's middle
    /// on. Windows' EM_CHARFROMPOS: a character 10 wide from 0 answers
    /// the next from 5, one 11 wide from 6, one 5 wide from 3; the "fi"
    /// ligature, 9 wide from 82, answers "i" from 85 (a quarter of 9
    /// rounded up) and the character after it from 89. A letter with its
    /// combining mark answers the character after the mark from past its
    /// middle: "A\u{301}", 11 wide, from 6, and 16 wide (at 24 pixels)
    /// from 9, where a character 16 wide alone answers the next from 8.
    pub(crate) fn hit(&self, x: i32) -> usize {
        for &(first, end, left, right, divided) in &self.clusters {
            let (width, parts) = (i64::from(right - left), if divided { (end - first) as i64 } else { 1 });
            if width <= 0 || x >= right {
                continue;
            }
            let at = i64::from((x - left).max(0));
            let part = (at * parts / width).min(parts - 1);
            let trailing = if divided || end - first == 1 { (at * parts - part * width) * 2 >= width } else { at * 2 > width };
            return match (divided, trailing) {
                (true, _) => first + part as usize + usize::from(trailing),
                (false, false) => first,
                (false, true) => end,
            };
        }
        self.edges.len()
    }
}

impl EditFont {
    /// `units` (a line, or a piece of one between tabs) as Uniscribe
    /// places it: None in a bitmap face, for text the font has no glyph
    /// for (it is drawn with linked fonts, a character after another),
    /// right-to-left text (`EditLayout::visual`), a line of more than
    /// 4096 units, or when no shaper is registered.
    pub(crate) fn placed(&self, units: &[u16]) -> Option<Placed> {
        use crate::win32::ttfont::{Linked, LinkedGlyph};
        let font = self.font.as_ref().filter(|_| self.truetype && !units.is_empty() && units.len() <= 4096)?;
        let (mut glyphs, mut starts) = (Vec::with_capacity(units.len()), Vec::with_capacity(units.len()));
        for (start, code) in crate::win32::fontlink::code_points(units) {
            let glyph = font.glyph(code);
            if glyph == 0 || code < 0x20 {
                return None;
            }
            glyphs.push(LinkedGlyph { font: 0, glyph, visible: true });
            starts.push(start);
        }
        let linked = Linked { fonts: vec![font.clone()], glyphs, starts };
        // (Its neutrals merged into the letters' items, as DrawText's
        // line: #964.)
        let how = crate::win32::lpk::Shaping { force: true, control: crate::win32::gdi::MERGE_NEUTRAL_ITEMS, ..Default::default() };
        let line = crate::win32::lpk::shape_with(&linked, units, &how)?;
        if line.edges.len() != units.len() || line.levels.iter().any(|level| level % 2 == 1) {
            return None;
        }
        let mut firsts = line.owners.clone();
        firsts.sort_unstable();
        firsts.dedup();
        if firsts.first() != Some(&0) || firsts.iter().any(|&first| first >= units.len()) {
            return None;
        }
        let clusters = firsts
            .iter()
            .enumerate()
            .map(|(i, &first)| {
                let end = firsts.get(i + 1).copied().unwrap_or(units.len());
                (first, end, line.edges[first].0, line.edges[end - 1].1, end - first > 1 && line.edges[first] != line.edges[first + 1])
            })
            .collect();
        Some(Placed { width: line.width(), edges: line.edges, clusters })
    }
}

/// An edit control's text as UTF-16, one unit for each byte of its ANSI
/// `text` (#668): the UTF-16 text it keeps, unless something changed its
/// ANSI text without it since (then that, through the code page).
pub fn edit_units(w: &crate::win32::GuestWindow) -> Vec<u16> {
    let code_page = edit_code_page(w);
    if w.control.wide.len() == w.text.len() && crate::win32::unicode::wide_to_cp(code_page, &w.control.wide) == w.text {
        w.control.wide.clone()
    } else {
        crate::win32::unicode::cp_to_wide(code_page, &w.text)
    }
}

/// Give an edit control `units` as its text (and their ANSI form).
fn set_edit_units(w: &mut crate::win32::GuestWindow, units: Vec<u16>) {
    w.text = crate::win32::unicode::wide_to_cp(edit_code_page(w), &units);
    w.control.wide = units;
}

/// The code page of an edit control's ANSI text (what WM_GETTEXT,
/// EM_GETLINE and EM_GETHANDLE give an ANSI program, and what its text
/// is read in): an ANSI control's is the input code page it last typed in
/// (Windows-1250 after Polish typing: Windows 95 Notepad saves ą as 0xB9,
/// #696); a Unicode control's is the ANSI code page.
pub(crate) fn edit_code_page(w: &crate::win32::GuestWindow) -> u32 {
    match w.control.code_page {
        0 => crate::win32::unicode::ACP,
        _ if w.wide_created => crate::win32::unicode::ACP,
        code_page => code_page,
    }
}

/// An ANSI edit control takes the program's input code page (`code_page`)
/// for its ANSI text: typed in it, or told by WM_INPUTLANGCHANGE (#696).
/// Its UTF-16 text stays.
fn edit_take_code_page(ctx: &ApiContext, hwnd: u32, code_page: u32) {
    let mut shared = ctx.shared.borrow_mut();
    let Some(w) = shared.gui.window_mut(hwnd) else {
        return;
    };
    if w.wide_created || edit_code_page(w) == code_page {
        return;
    }
    let units = edit_units(w);
    w.control.code_page = code_page;
    set_edit_units(w, units);
}

/// Text an edit control is given (WM_SETTEXT, EM_REPLACESEL, ...) as
/// UTF-16: a W caller's whole (#668), else in the control's code page.
fn edit_text_units(ctx: &ApiContext, hwnd: u32, ansi: &[u8]) -> Vec<u16> {
    let code_page = ctx.shared.borrow().gui.window(hwnd).map_or(crate::win32::unicode::ACP, edit_code_page);
    crate::win32::unicode::text_units_in(ctx, ansi, code_page)
}

/// Whether units `index` and `index + 1` are one character (a surrogate
/// pair): the caret, Backspace and Delete take both.
fn pair_at(units: &[u16], index: usize) -> bool {
    matches!((units.get(index), units.get(index + 1)), (Some(&a), Some(&b)) if (0xD800..0xDC00).contains(&a) && (0xDC00..0xE000).contains(&b))
}

/// The UTF-16 unit a WM_CHAR gives an edit control: its wParam, a UTF-16
/// unit (a Unicode window's, and what OTW's keyboard gives), but 0x80 to
/// 0x9F, which are no characters in Unicode, as the code page's bytes (an
/// ANSI program's euro sign, its curly quotes); an ANSI control's bytes
/// in the program's input code page (Polish's 0xB9 is ą, #696).
fn char_unit(ctx: &ApiContext, hwnd: u32, wparam: u32) -> u16 {
    crate::win32::unicode::window_char(ctx, hwnd, wparam)
}

/// The font an edit control draws its text with.
fn edit_font(shared: &crate::win32::SharedState, w: &crate::win32::GuestWindow) -> EditFont {
    EditFont::of(shared, w.font)
}

/// How far an edit control's border keeps its formatting rectangle from
/// its client area's edges: a pixel inside a client edge
/// (WS_EX_CLIENTEDGE), two inside the WS_BORDER line it draws in its own
/// client area (`ControlState::border`), nothing with neither. Windows
/// (#862: Server 2022 and 2025, runs 50366315121 and 50367855888), an
/// edit made 150 x 24 in the System font: none, client 150 x 24,
/// EM_GETRECT 0 0 150 16; WS_BORDER, client 150 x 24, 2 2 148 18;
/// WS_EX_CLIENTEDGE (with or without WS_BORDER), 1 1 145 17 of 146 x 20
/// (1 1 143 17 of 144 x 18); WS_EX_STATICEDGE 0 0 148 16.
fn edit_inset(w: &crate::win32::GuestWindow) -> i32 {
    const WS_EX_CLIENTEDGE: u32 = 0x200;
    if w.ex_style & WS_EX_CLIENTEDGE != 0 {
        1
    } else if w.control.border {
        2
    } else {
        0
    }
}

/// An edit control's margins as EM_GETMARGINS says them: EM_SETMARGINS's
/// or its TrueType font's, else none.
fn edit_set_margins(w: &crate::win32::GuestWindow) -> (i32, i32) {
    w.control.margins.unwrap_or((0, 0))
}

/// The width a single-line edit whose client area has never had one
/// lays its formatting rectangle out to: Windows' WS_EX_CLIENTEDGE edit
/// made 4 wide (client area 0) says EM_GETRECT's right is 80 less its
/// inset and right margin, in every font (#1000, run 50504227192).
const EDIT_EMPTY_FORMAT_WIDTH: i32 = 80;

/// The left and right of an edit control's formatting rectangle
/// (EM_GETRECT) in its client area: its border's inset and its margin
/// in from each side. A single-line edit's, as Windows' (#1000, run
/// 50504227192, `testdata/margin987-windows.txt`, all 43254 places): the
/// margins only where the client area is wider than the two of them,
/// else the client area inside the inset alone (DejaVu Sans at 11,
/// margins 3 and 3: no border, 6 wide, 0 to 6; WS_BORDER 6 wide, 2 to
/// 4, but 7 wide, 5 to 2, left past right); with an empty client area,
/// the width it last had (`ControlState::format_width`; never one, 80).
fn edit_rect_x(w: &crate::win32::GuestWindow) -> (i32, i32) {
    let (inset, (left, right)) = (edit_inset(w), edit_set_margins(w));
    let width = client_size(w).0;
    if w.style & 0x4 != 0 {
        return (inset + left, width - inset - right);
    }
    let width = if width > 0 { width } else { w.control.format_width.unwrap_or(EDIT_EMPTY_FORMAT_WIDTH) };
    if width - left - right <= 0 {
        (inset, width - inset)
    } else {
        (inset + left, width - inset - right)
    }
}

/// How far an edit control's formatting rectangle is from its client
/// area's left and right edges: its border's inset and its margin
/// (`edit_rect_x`).
fn edit_margins(w: &crate::win32::GuestWindow) -> (i32, i32) {
    let (left, right) = edit_rect_x(w);
    (left, client_size(w).0 - right)
}

/// Where an edit control's text starts down its client area, the top of
/// its formatting rectangle (EM_GETRECT), single-line or multiline: at
/// the top; the border's inset down (`edit_inset`: 1 or 2) when the
/// client area has room for a line and the inset above and below it.
/// As Windows' edit does (#844: Server 2022 and 2025, run 50324295889):
/// in the System font, 16 high, a client-edged field with a client area
/// 20 or 36 high has its text and caret at y 1, one 14 or 17 high at 0,
/// one with no border at 0. A WS_BORDER one 20 or 24 high at 2, one 19
/// or 17 high at 0 (#862: run 50366315121). The text is not centred in
/// a tall field.
fn edit_text_top(w: &crate::win32::GuestWindow, client_height: i32, line_height: i32) -> i32 {
    let inset = edit_inset(w);
    if client_height >= line_height + 2 * inset {
        inset
    } else {
        0
    }
}

/// How an edit places a line narrower than its field: ES_CENTER (1),
/// ES_RIGHT (2) or at the left (0). WS_EX_RIGHT is ES_RIGHT to it:
/// Windows' WS_EX_RIGHT | WS_EX_RTLREADING edit with ES_LEFT has
/// "abcdef" (System font) from x 102 of its 146, as an ES_RIGHT one
/// (#844, #843: Server 2022 and 2025, run 50324295889).
fn edit_align(style: u32, ex_style: u32) -> u32 {
    const WS_EX_RIGHT: u32 = 0x1000;
    match style & 0x3 {
        0 if ex_style & WS_EX_RIGHT != 0 => 2,
        align => align,
    }
}

/// The margins a TrueType font gives an edit control (WM_SETFONT, and
/// EM_SETMARGINS's EC_USEFONTINFO), as Windows does; None for a raster
/// font, which gives none. Each side's is how far the font's glyphs
/// reach past their cells there (its least side bearing, when negative:
/// `EditFont::bearings`), half the average character width (of a-z and
/// A-Z) at most. A control whose formatting rectangle (`room` wide
/// between its borders; None: its client area is empty) is narrower
/// than the two margins and two average characters keeps the margins it
/// has (`current`).
///
/// Measured (#862: Windows Server 2022 and 2025, run 50367855888; the
/// bearings are gdi32's GetCharWidthInfo's): Arial at 16 pixels,
/// bearings -11 and -11, average 9: 4 and 4; at 12, 24 and 40: 3, 7
/// and 11. Courier New at 13, bearings -2 and -1: 2 and 1; at 24, -3
/// and -2: 3 and 2. Consolas at 13, -6 and -3, average 7: 3 and 3.
/// Georgia at 16, -3 and -3, average 9: 3 and 3. Microsoft Sans Serif
/// and Lucida Console, bearings 0: none. One 150 wide made 24 wide and
/// given the font again keeps 4 and 4.
///
/// The room they need (#986: run 50504227192, both images the same,
/// `scripts/windows-oracle/margin987.c`, kept in
/// `testdata/margin987-windows.txt`): every width from 2 to 90 with no
/// border, WS_BORDER and WS_EX_CLIENTEDGE, nine fonts at six sizes, by
/// WM_SETFONT, EC_USEFONTINFO and EC_USEFONTINFO after shrinking: the
/// margins come where the room between the borders is at least the two
/// margins and twice the average (DejaVu Sans at 16, 5 and 5, average
/// 10: 30; Arial at 16: 4 + 4 + 18 = 26; Courier New at 16, 2 and 1,
/// average 10: 23), and in a control whose client area is empty.
fn font_margins(font: &EditFont, room: Option<i32>, current: (i32, i32)) -> Option<(i32, i32)> {
    if !font.truetype {
        return None;
    }
    let half = font.average / 2;
    let side = |bearing: i32| if bearing < 0 { (-bearing).min(half) } else { 0 };
    let (left, right) = (side(font.bearings.0), side(font.bearings.1));
    let least = left + right + 2 * font.average;
    Some(match room {
        Some(room) if room < least => current,
        _ => (left, right),
    })
}

/// The width of an edit control's client area between its borders'
/// insets: what `font_margins` needs room in (None: the client area is
/// empty).
fn edit_room(w: &crate::win32::GuestWindow) -> Option<i32> {
    let client = client_size(w).0;
    (client > 0).then(|| client - 2 * edit_inset(w))
}

/// The lines an edit control shows: one for a single-line control; a
/// multiline one's lines wrapped to its width between the margins unless
/// it scrolls sideways (ES_AUTOHSCROLL or WS_HSCROLL).
fn window_edit_lines(shared: &crate::win32::SharedState, w: &crate::win32::GuestWindow) -> Vec<(usize, usize)> {
    edit_lines_in(&edit_font(shared, w), w)
}

fn edit_lines_in(font: &EditFont, w: &crate::win32::GuestWindow) -> Vec<(usize, usize)> {
    if w.style & 0x4 == 0 {
        return vec![(0, w.text.len())];
    }
    let (left, right) = edit_margins(w);
    let wraps = w.style & 0x80 == 0 && w.style & 0x0010_0000 == 0;
    let width = wraps.then(|| client_size(w).0 - left - right);
    let units = edit_units(w);
    if width.is_none() {
        return wrap_lines(&w.text, width, |index| font.unit_advance(&units, index));
    }
    // Each paragraph as Uniscribe places it, kerned (#965: Windows wraps
    // "To To To" in DejaVu Sans at 16, 58 wide kerned and 67 not, in a
    // rectangle 59 wide and not in one 56 wide; run 50497184524,
    // text964.c's `wrap` lines): a unit's advance is how far it moves
    // the caret.
    let mut advances: Vec<i32> = (0..units.len()).map(|index| font.unit_advance(&units, index)).collect();
    for (start, end) in edit_lines(&w.text) {
        let Some(placed) = units.get(start..end).and_then(|line| font.placed(line)) else { continue };
        for index in start..end {
            advances[index] = placed.x(index + 1 - start) - placed.x(index - start);
        }
    }
    wrap_lines(&w.text, width, |index| advances.get(index).copied().unwrap_or(0))
}

/// Where an edit control's text lies: its lines, the font, the shown
/// text (asterisks in a password field), and where the first shown
/// line starts in the client area.
struct EditLayout {
    font: EditFont,
    lines: Vec<(usize, usize)>,
    display: Vec<u8>,
    /// The shown text as UTF-16, a unit for each byte of `display`.
    units: Vec<u16>,
    multiline: bool,
    /// The first line shown.
    scroll_line: usize,
    /// The text's left edge (the left margin less a single-line field's
    /// sideways scroll) and the first shown line's top.
    x: i32,
    y: i32,
    /// ES_CENTER (1) or ES_RIGHT (2), and the room a line narrower than
    /// the formatting rectangle is centred or moved right in (0: none,
    /// a single-line field scrolled sideways).
    align: u32,
    room: i32,
    /// The formatting rectangle's left and width in the client area.
    rect: (i32, i32),
    /// WS_EX_RTLREADING: the paragraph is right to left.
    rtl_reading: bool,
    /// The rows laid out so far (`row`).
    rows: core::cell::RefCell<Vec<(usize, Option<std::rc::Rc<Placed>>)>>,
}

impl EditLayout {
    /// Line `row` as Uniscribe places it (`Placed`), None where the edit
    /// has it a character after another: a bitmap face, a right-to-left
    /// paragraph (`visual`), a line with a tab.
    fn row(&self, row: usize) -> Option<std::rc::Rc<Placed>> {
        if let Some(known) = self.rows.borrow().iter().find(|known| known.0 == row) {
            return known.1.clone();
        }
        let placed = match self.lines.get(row) {
            Some(&(start, end)) if !self.rtl_reading => self.units.get(start..end).and_then(|units| self.font.placed(units)).map(std::rc::Rc::new),
            _ => None,
        };
        self.rows.borrow_mut().push((row, placed.clone()));
        placed
    }

    /// How far units `start..index` of line `row` (which starts at
    /// `start`) reach from the line's left.
    fn reach(&self, row: usize, start: usize, index: usize) -> i32 {
        match self.row(row) {
            Some(placed) => placed.x(index.saturating_sub(start)),
            None => self.font.units_width(&self.units, start, index),
        }
    }

    /// Line `row`'s width.
    fn row_width(&self, row: usize) -> i32 {
        let Some(&(start, end)) = self.lines.get(row) else { return 0 };
        self.row(row).map_or_else(|| self.font.units_width(&self.units, start, end), |placed| placed.width)
    }

    fn of(shared: &crate::win32::SharedState, w: &crate::win32::GuestWindow) -> Self {
        let font = edit_font(shared, w);
        let lines = edit_lines_in(&font, w);
        let multiline = w.style & 0x4 != 0;
        let display = if w.style & 0x20 != 0 { vec![b'*'; w.text.len()] } else { w.text.clone() };
        let units = if w.style & 0x20 != 0 { vec![u16::from(b'*'); w.text.len()] } else { edit_units(w) };
        let (cw, ch) = client_size(w);
        let (left, right) = edit_margins(w);
        let y = edit_text_top(w, ch, font.height);
        let mut layout = Self { font, lines, display, units, multiline, scroll_line: if multiline { w.control.scroll_line.max(0) as usize } else { 0 }, x: left, y, align: edit_align(w.style, w.ex_style), room: cw - left - right, rect: (left, cw - left - right), rtl_reading: w.ex_style & 0x2000 != 0, rows: Default::default() };
        if !multiline {
            // A single-line field scrolled sideways (`edit_scroll_to_caret`),
            // never further than its text's end at the rectangle's right.
            let scrolled = w.control.scroll_x.min(layout.row_width(0) - layout.room).max(0);
            if scrolled > 0 {
                layout.x -= scrolled;
                layout.room = 0;
            }
        }
        layout
    }

    /// A single-line edit's sideways scroll with its caret at `caret`,
    /// from `scrolled` (Windows Server 2025 and 2022, #965: run
    /// 50497184524, scripts/windows-oracle/text964.c's `scroll` lines,
    /// edits 24 to 200 wide, with and without a border, centred and right
    /// aligned, the caret moved along with EM_SETSEL each way and to and
    /// fro): a caret past the formatting rectangle's right edge scrolls
    /// the text to put it at three quarters of the rectangle's width from
    /// the client area's left, one before its left edge at a quarter (in
    /// a rectangle from 7 to 83, 57 and 19), and the text never further
    /// than its end at the right edge nor back past its start.
    fn scrolled_to(&self, caret: usize, scrolled: i32) -> i32 {
        let (left, room) = self.rect;
        let reach = self.reach(0, 0, caret);
        let x = left + reach - scrolled;
        let scrolled = if x > left + room {
            left + reach - room * 3 / 4
        } else if x < left {
            left + reach - room / 4
        } else {
            scrolled
        };
        scrolled.min(self.row_width(0) - room).max(0)
    }

    /// Where line `row` starts: the text's left edge, or with ES_RIGHT
    /// the place that ends it at the formatting rectangle's right edge
    /// (ES_CENTER: in its middle) when it is narrower. What an edit in a
    /// mirrored window is (#821: `user::rtl::edit_styles`): on Windows
    /// "abcdef" in the System font in a 146 wide client area has its
    /// characters 0, 3 and 5 at x 102, 125 and 141, ending at
    /// EM_GETRECT's right, 145 (run 50310332519 of the MIRROR guest).
    fn line_x(&self, row: usize) -> i32 {
        if self.lines.get(row).is_none() {
            return self.x;
        }
        let spare = (self.room - self.row_width(row)).max(0);
        self.x + match self.align {
            2 => spare,
            1 => spare / 2,
            _ => 0,
        }
    }

    /// The top-left of the character at `index` in client coordinates.
    fn position(&self, index: usize) -> (i32, i32) {
        let index = index.min(self.display.len());
        let row = line_of(&self.lines, index);
        let start = self.lines[row].0.min(index);
        let index = index.min(self.lines[row].1.max(start));
        let y = self.y + (row as i32 - self.scroll_line as i32) * self.font.height;
        if let Some(order) = self.visual(row) {
            // A right-to-left paragraph's reordered line: the line's
            // first character's leading edge, else the trailing edge of
            // the character before (a right-to-left one's leading edge
            // is its right). Windows, #862 (run 50366315121), Arial -16
            // from x 5: "(abc)" has its characters at 41, 36, 19, 28
            // and 36; "12 abc" at 35, 44, 53, 31, 14, 23; "abc!?" at 19,
            // 28, 37, 45, 14.
            let (line_start, line_end) = self.lines[row];
            let (wanted, leading) = if index <= line_start { (line_start, true) } else { (index.min(line_end) - 1, false) };
            let mut pen = self.line_x(row);
            for (at, _, rtl) in order {
                let advance = self.font.unit_advance(&self.units, at);
                if at == wanted {
                    return (if leading != rtl { pen } else { pen + advance }, y);
                }
                pen += advance;
            }
        }
        (self.line_x(row) + self.reach(row, start, index), y)
    }

    /// Line `row` of a right-to-left paragraph (WS_EX_RTLREADING) as it
    /// shows, left to right: each place's character index, the unit
    /// drawn there (a bracket in a right-to-left run mirrored) and
    /// whether it reads right to left. None when the line shows in its
    /// own order: a left-to-right paragraph, letters and digits alone,
    /// or text with characters from U+0590 on (the language pack's).
    /// (#862: `gdi::rtlrun`, the order TextOut gives such text.)
    fn visual(&self, row: usize) -> Option<Vec<(usize, u16, bool)>> {
        use crate::win32::gdi::rtlrun;
        if !self.rtl_reading {
            return None;
        }
        let &(start, end) = self.lines.get(row)?;
        let units = self.units.get(start..end)?;
        if !rtlrun::simple(units) {
            return None;
        }
        let order = rtlrun::visual(units)?;
        let levels = rtlrun::levels(units);
        Some(order.into_iter().map(|(at, unit)| (start + at, unit, levels.get(at).is_some_and(|level| level % 2 == 1))).collect())
    }

    /// The character nearest a client point (the one whose left half or
    /// the one before whose right half it is in), and its line.
    fn hit(&self, x: i32, y: i32) -> (usize, usize) {
        let row = if self.multiline {
            (((y - self.y).div_euclid(self.font.height)) + self.scroll_line as i32).clamp(0, self.lines.len() as i32 - 1) as usize
        } else {
            0
        };
        let (start, end) = self.lines[row];
        let mut pen = self.line_x(row);
        // A right-to-left paragraph (WS_EX_RTLREADING, what an edit in a
        // mirrored window is): left of the line's text is its end, and
        // past its right its start. Windows, #843 (run 50324295889):
        // "abcdef" from 102 answers 6 at x 0 and 0 at 102; in Arial
        // at 93..141, 6 still at 141 and 0 at 142.
        if self.rtl_reading && end > start {
            if x < pen {
                return (end, row);
            }
            if x > pen + self.font.units_width(&self.units, start, end) {
                return (start, row);
            }
        }
        if let Some(order) = self.visual(row) {
            // A reordered line: each character's own half nearer its
            // leading edge is the character, the other the next one. A
            // right-to-left character has the pixels after its left
            // edge up to its right edge, a left-to-right one those from
            // its left edge to before its right; the pixel between a
            // left-to-right character and a right-to-left one after it
            // is the first one's end. Windows, #862 (run 50366315121),
            // "(abc)" in Arial -16, shown ")abc(" from x 5 with "c" at
            // 28..36 and "(" at 36..41: 5 from 0, 4 from 8, 1 from 11,
            // 2 from 15, 3 from 24, 4 from 32 (36 too), 1 from 37, 0
            // from 39.
            let mut cells = Vec::with_capacity(order.len());
            for (at, _, rtl) in order {
                let advance = self.font.unit_advance(&self.units, at);
                cells.push((at, rtl, pen, pen + advance));
                pen += advance;
            }
            if let Some(&(at, _, left, right)) = cells.iter().find(|c| c.1 && x > c.2 && x <= c.3) {
                return (if right - x < (right - left + 1) / 2 { at } else { at + 1 }, row);
            }
            if let Some(&(at, _, left, right)) = cells.iter().find(|c| !c.1 && x >= c.2 && x < c.3) {
                return (if x < left + (right - left + 1) / 2 { at } else { at + 1 }, row);
            }
            // (On an edge that is nobody's: the end of the character
            // that ends there, else of the line's first.)
            let before = cells.iter().find(|c| !c.1 && c.3 == x).or(cells.first());
            return (before.map_or(end, |c| c.0 + 1), row);
        }
        if let Some(placed) = self.row(row) {
            return (start + placed.hit(x - pen), row);
        }
        for index in start..end {
            let advance = self.font.unit_advance(&self.units, index);
            // (A character 7 wide at 17 is hit to 20 and the next from
            // 21, as Windows' edit: #843, run 50324295889.)
            if x < pen + (advance + 1) / 2 {
                return (index, row);
            }
            pen += advance;
        }
        (end, row)
    }
}

/// The row of `lines` holding byte `index`.
fn line_of(lines: &[(usize, usize)], index: usize) -> usize {
    // (An index between two lines, a line break's second character, is
    // of the line it ends: Windows' edit says the place of the "\n" of
    // "ab.\r\ncd!" is the first line's end, #862, run 50366315121.)
    lines
        .iter()
        .position(|(s, e)| index >= *s && index <= *e)
        .or_else(|| lines.iter().rposition(|(s, _)| index >= *s))
        .unwrap_or(lines.len().saturating_sub(1))
}

/// Keeps a multiline edit's first shown line in range and its vertical
/// scroll bar (WS_VSCROLL) in step with it.
fn edit_sync_scroll(ctx: &ApiContext, hwnd: u32) {
    let mut shared = ctx.shared.borrow_mut();
    let Some(w) = shared.gui.window(hwnd) else {
        return;
    };
    if w.style & 0x4 == 0 {
        return;
    }
    let count = window_edit_lines(&shared, w).len() as i32;
    let visible = (client_size(w).1 / edit_font(&shared, w).height).max(1);
    let Some(w) = shared.gui.window_mut(hwnd) else {
        return;
    };
    w.control.scroll_line = w.control.scroll_line.clamp(0, (count - visible).max(0));
    if w.style & 0x0020_0000 != 0 {
        let bar = (0, count - 1, w.control.scroll_line, visible as u32);
        if w.scroll[1] != bar {
            w.scroll[1] = bar;
            w.nc_dirty = true;
        }
    }
}

fn edit_paint(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, hdc: u32) {
    let Some(window) = ctx.shared.borrow().gui.window(hwnd).cloned() else {
        return;
    };
    let (cw, ch) = client_size(&window);
    let readonly = window.style & 0x800 != 0;
    let message = if readonly || window.disabled {
        WM_CTLCOLORSTATIC
    } else {
        WM_CTLCOLOREDIT
    };
    select_font(ctx, hwnd, hdc);
    let (text_color, _, mut fill) = control_colors(ctx, memory, hwnd, message, hdc);
    if let Some(color) = rich_background(&window) {
        fill = gfx::Fill::Solid(color);
    }
    // (ES_NOHIDESEL: the selection shown without the focus too.)
    let focused = ctx.shared.borrow().gui.focus_hwnd == hwnd || window.style & 0x100 != 0;
    let layout = EditLayout::of(&ctx.shared.borrow(), &window);
    let font = &layout.font;
    let display = &layout.display;
    let (selection_start, selection_end) = {
        let (a, b) = (window.control.anchor.min(display.len()), window.control.caret.min(display.len()));
        (a.min(b), a.max(b))
    };
    let text_rgb = if window.disabled { sys_color(17) } else { gfx::colorref_to_rgb(text_color) };
    // The shown lines as runs of one colour: (x, y, UTF-16 units, rgb,
    // selected).
    let units = &layout.units;
    let mut runs: Vec<(i32, i32, Vec<u16>, gfx::Rgb, bool)> = Vec::new();
    // Lines drawn as Uniscribe's: (x, y, the line, rgb, the columns the
    // piece is cut to, the selection's background columns).
    #[allow(clippy::type_complexity)]
    let mut shaped: Vec<(i32, i32, Vec<u16>, gfx::Rgb, (i32, i32), Option<(i32, i32)>)> = Vec::new();
    for (row, &(start, end)) in layout.lines.iter().enumerate().skip(layout.scroll_line) {
        let y = layout.y + (row - layout.scroll_line) as i32 * font.height;
        if y > ch {
            break;
        }
        // (The line's characters in the order they show: a
        // right-to-left paragraph's reordered, #862.)
        let cells: Vec<(usize, u16)> = match layout.visual(row) {
            Some(order) => order.into_iter().map(|(at, unit, _)| (at, unit)).collect(),
            None => (start..end).map(|at| (at, units[at])).collect(),
        };
        let is_selected = |at: usize| focused && at >= selection_start && at < selection_end;
        let mut x = layout.line_x(row);
        if layout.row(row).is_some() {
            // Uniscribe's line (#884): drawn whole for each piece of one
            // colour, cut to the piece. The selection's background runs
            // from the caret place before its first character to the one
            // after its last, and a pixel on (Windows: "AVATAR To office"
            // selected from 3 to 16 is highlighted from 37 to 135, the
            // text from 7), inside the formatting rectangle.
            let (from, to) = (selection_start.clamp(start, end), selection_end.clamp(start, end));
            let line = units[start..end].to_vec();
            let (rect_left, rect_right) = (edit_margins(&window).0, cw - edit_margins(&window).1);
            if let (Some(placed), true) = (layout.row(row), focused && from < to) {
                let (left, right) = (x + placed.leading(from - start), x + placed.x(to - start));
                shaped.push((x, y, line.clone(), text_rgb, (0, left), None));
                shaped.push((x, y, line.clone(), sys_color(14), (left, right), Some((left.max(rect_left), (right + 1).min(rect_right + 1)))));
                shaped.push((x, y, line, text_rgb, (right, cw), None));
            } else {
                shaped.push((x, y, line, text_rgb, (0, cw), None));
            }
            continue;
        }
        let mut index = 0;
        while index < cells.len() {
            let selected = is_selected(cells[index].0);
            let (mut stop, mut width, mut text) = (index, 0, Vec::new());
            while stop < cells.len() && is_selected(cells[stop].0) == selected {
                width += font.unit_advance(units, cells[stop].0);
                text.push(cells[stop].1);
                stop += 1;
            }
            runs.push((x, y, text, if selected { sys_color(14) } else { text_rgb }, selected));
            x += width;
            index = stop;
        }
    }
    let mut lacking: Vec<(i32, i32, Vec<u16>, gfx::Rgb)> = Vec::new();
    gdi::with_dc(ctx, memory, hdc, |target, dctx| {
        let device = dctx.rect(0, 0, cw, ch);
        target.fill_rect(device, &fill, gfx::R2_COPYPEN, dctx.brush_origin(), dctx.mono);
        if window.control.border {
            // (Its WS_BORDER line, which it draws in its client area:
            // #862.)
            let frame = gfx::Fill::Solid(sys_color(6));
            for (left, top, right, bottom) in [(0, 0, cw, 1), (0, ch - 1, cw, ch), (0, 0, 1, ch), (cw - 1, 0, cw, ch)] {
                target.fill_rect(dctx.rect(left, top, right, bottom), &frame, gfx::R2_COPYPEN, (0, 0), dctx.mono);
            }
        }
        for (_, y, _, _, _, selection) in &shaped {
            if let Some((left, right)) = selection {
                target.fill_rect(dctx.rect(*left, *y, *right, *y + font.height), &gfx::Fill::Solid(sys_color(13)), gfx::R2_COPYPEN, (0, 0), dctx.mono);
            }
        }
        for (x, y, run, rgb, selected) in &runs {
            // (In a mirrored window a line ends at the mirrored point, its
            // characters left to right, as ExtTextOut draws it, its
            // selected and unselected pieces in their order: from that
            // point it ran off the edit's right edge, #811.)
            let width = font.units_width(run, 0, run.len());
            let line = runs.iter().filter(|r| r.1 == *y);
            let line_x = line.clone().map(|r| r.0).min().unwrap_or(*x);
            let line_end = line.map(|r| r.0 + font.units_width(&r.2, 0, r.2.len())).max().unwrap_or(*x + width);
            let (line_left, sy) = dctx.text_left(line_x, *y, 0, line_end - line_x);
            let sx = line_left + (*x - line_x);
            if *selected {
                target.fill_rect(Rect::new(sx, sy, sx + width, sy + font.height), &gfx::Fill::Solid(sys_color(13)), gfx::R2_COPYPEN, (0, 0), dctx.mono);
            }
            if !font.truetype {
                // The bitmap face, a character at a time (tabs to their
                // stops); what the code page lacks from the TrueType font
                // standing in for it, after (#696).
                let mut pen = sx;
                for (index, byte) in crate::win32::unicode::ansi_per_unit(run).into_iter().enumerate() {
                    let unit = run[index];
                    if font.lacks(unit) {
                        if !(0xDC00..0xE000).contains(&unit) {
                            let end = if (0xD800..0xDC00).contains(&unit) { (index + 2).min(run.len()) } else { index + 1 };
                            lacking.push((*x + (pen - sx), *y, run[index..end].to_vec(), *rgb));
                        }
                    } else if byte != b'\t' {
                        gfx::draw_text(target, font.face, pen, sy, &[byte], *rgb, false);
                    }
                    pen += font.unit_advance(run, index);
                }
            }
        }
    });
    for (x, y, piece, rgb) in &lacking {
        crate::win32::ttfont::draw_text_at(ctx, memory, hdc, *x, *y, piece, gfx::rgb_to_colorref(*rgb));
    }
    for (x, y, line, rgb, (left, right), _) in &shaped {
        if left < right {
            gdi::draw_text_line(ctx, memory, hdc, *x, *y, line, gfx::rgb_to_colorref(*rgb), Some(Rect::new(*left, *y, *right, *y + font.height)));
        }
    }
    if font.truetype {
        // The TrueType face as ExtTextOut draws it, each piece of text
        // between tabs where it was measured.
        for (x, y, run, rgb, _) in &runs {
            let mut pen = *x;
            for piece in run.split(|&u| u == u16::from(b'\t')) {
                if !piece.is_empty() {
                    crate::win32::ttfont::draw_text_at(ctx, memory, hdc, pen, *y, piece, gfx::rgb_to_colorref(*rgb));
                }
                pen += font.units_width(piece, 0, piece.len()) + font.advance(b'\t');
            }
        }
    }
    // (Its caret is the system caret, which the desktop draws and
    // blinks over it, #630: `edit_place_caret`.)
}

pub(crate) fn edit_set_text(ctx: &ApiContext, hwnd: u32, units: Vec<u16>) {
    let mut shared = ctx.shared.borrow_mut();
    if let Some(w) = shared.gui.window_mut(hwnd) {
        w.control.caret = 0;
        w.control.anchor = 0;
        w.control.scroll_line = 0;
        w.control.scroll_x = 0;
        set_edit_units(w, units);
    }
    drop(shared);
    edit_sync_scroll(ctx, hwnd);
}

fn edit_replace(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    hwnd: u32,
    insert: &[u16],
    notify: bool,
) {
    let changed = {
        let mut shared = ctx.shared.borrow_mut();
        let Some(w) = shared.gui.window_mut(hwnd) else {
            return;
        };
        let mut units = edit_units(w);
        let len = units.len();
        let (a, b) = (w.control.anchor.min(len), w.control.caret.min(len));
        let (start, end) = (a.min(b), a.max(b));
        let limit = if w.control.limit == 0 {
            30000
        } else {
            w.control.limit as usize
        };
        let mut insert = insert.to_vec();
        // ES_UPPERCASE, ES_LOWERCASE, ES_NUMBER.
        if w.style & 0x18 != 0 {
            for unit in insert.iter_mut() {
                *unit = crate::win32::unicode::case_map(*unit, w.style & 0x8 != 0);
            }
        }
        if w.style & 0x2000 != 0 {
            insert.retain(|&u| u < 0x80 && (u as u8).is_ascii_digit());
        }
        let room = limit.saturating_sub(len - (end - start));
        insert.truncate(room);
        // (Not half a surrogate pair.)
        if insert.last().is_some_and(|u| (0xD800..0xDC00).contains(u)) && insert.len() == room {
            insert.pop();
        }
        if start == end && insert.is_empty() {
            false
        } else {
            units.splice(start..end, insert.iter().copied());
            set_edit_units(w, units);
            w.control.caret = start + insert.len();
            w.control.anchor = w.control.caret;
            w.control.modified = true;
            true
        }
    };
    edit_scroll_to_caret(ctx, hwnd);
    redraw(ctx, hwnd);
    if changed && notify {
        notify_parent(ctx, memory, hwnd, EN_UPDATE);
        notify_parent(ctx, memory, hwnd, EN_CHANGE);
    }
}

/// Scrolls an edit to show its caret: a multiline edit by lines, a
/// single-line one sideways (`EditLayout::scrolled_to`).
fn edit_scroll_to_caret(ctx: &ApiContext, hwnd: u32) {
    let mut shared = ctx.shared.borrow_mut();
    let Some(w) = shared.gui.window(hwnd) else {
        return;
    };
    if w.style & 0x4 == 0 {
        let layout = EditLayout::of(&shared, w);
        let scrolled = layout.scrolled_to(w.control.caret.min(w.text.len()), w.control.scroll_x.max(0));
        if let Some(w) = shared.gui.window_mut(hwnd) {
            w.control.scroll_x = scrolled;
        }
        return;
    }
    let font = edit_font(&shared, w);
    let (_, ch) = client_size(w);
    let visible = (ch / font.height).max(1);
    let caret = w.control.caret.min(w.text.len());
    let line = line_of(&edit_lines_in(&font, w), caret) as i32;
    let Some(w) = shared.gui.window_mut(hwnd) else {
        return;
    };
    if line < w.control.scroll_line {
        w.control.scroll_line = line;
    } else if line >= w.control.scroll_line + visible {
        w.control.scroll_line = line - visible + 1;
    }
    drop(shared);
    edit_sync_scroll(ctx, hwnd);
}

fn edit_hit(ctx: &ApiContext, hwnd: u32, x: i32, y: i32) -> usize {
    let shared = ctx.shared.borrow();
    let Some(w) = shared.gui.window(hwnd) else {
        return 0;
    };
    EditLayout::of(&shared, w).hit(x, y).0
}

fn edit_move(ctx: &ApiContext, hwnd: u32, vk: u32, shift: bool, control: bool) {
    let mut shared = ctx.shared.borrow_mut();
    let Some(w) = shared.gui.window(hwnd) else {
        return;
    };
    let text = w.text.clone();
    let units = edit_units(w);
    let caret = w.control.caret.min(text.len());
    let lines = window_edit_lines(&shared, w);
    let Some(w) = shared.gui.window_mut(hwnd) else {
        return;
    };
    let row = line_of(&lines, caret);
    let new = match vk {
        0x25 => {
            if control {
                let mut i = caret;
                while i > 0 && text[i - 1] == b' ' {
                    i -= 1;
                }
                while i > 0 && text[i - 1] != b' ' && text[i - 1] != b'\n' {
                    i -= 1;
                }
                i
            } else if caret > 0
                && text[caret - 1] == b'\n'
                && caret >= 2
                && text[caret - 2] == b'\r'
            {
                caret - 2
            } else if caret >= 2 && pair_at(&units, caret - 2) {
                caret - 2
            } else {
                caret.saturating_sub(1)
            }
        }
        0x27 => {
            if control {
                let mut i = caret;
                while i < text.len() && text[i] != b' ' && text[i] != b'\n' {
                    i += 1;
                }
                while i < text.len() && text[i] == b' ' {
                    i += 1;
                }
                i
            } else if (caret < text.len() && text[caret] == b'\r') || pair_at(&units, caret) {
                (caret + 2).min(text.len())
            } else {
                (caret + 1).min(text.len())
            }
        }
        0x24 => {
            if control {
                0
            } else {
                lines[row].0
            }
        }
        0x23 => {
            if control {
                text.len()
            } else {
                lines[row].1
            }
        }
        0x26 | 0x28 => {
            let target = if vk == 0x26 {
                row.checked_sub(1)
            } else {
                (row + 1 < lines.len()).then_some(row + 1)
            };
            match target {
                Some(target) => {
                    let column = caret - lines[row].0;
                    (lines[target].0 + column).min(lines[target].1)
                }
                None => caret,
            }
        }
        _ => caret,
    };
    w.control.caret = new;
    if !shift {
        w.control.anchor = new;
    }
    drop(shared);
    edit_scroll_to_caret(ctx, hwnd);
    redraw(ctx, hwnd);
}

fn edit_handle(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32) -> u32 {
    // A Unicode edit's buffer holds WCHARs (#678), an ANSI one's bytes.
    let (wide, text) = ctx
        .shared
        .borrow()
        .gui
        .window(hwnd)
        .map(|w| {
            if w.wide_created {
                let units = edit_units(w);
                let bytes: Vec<u8> = units.iter().flat_map(|u| u.to_le_bytes()).chain([0, 0]).collect();
                (true, bytes)
            } else {
                (false, w.text.clone())
            }
        })
        .unwrap_or_default();
    let existing = ctx.shared.borrow().gui.window(hwnd).and_then(|w| {
        w.props
            .iter()
            .find(|(k, _)| k == "otw_edithandle")
            .map(|(_, v)| *v)
    });
    let needed = text.len() as u32 + if wide { 0 } else { 1 };
    // As on Windows, a moveable local block (LMEM_MOVEABLE): the program
    // LocalLocks it for the text, and may LocalReAlloc it (#661).
    let heap = ctx.shared.borrow().heap.same();
    let handle = match existing {
        Some(handle) if heap.global_data(handle).is_some_and(|(_, size)| size >= needed) => handle,
        other => {
            if let Some(old) = other {
                heap.global_free(old);
            }
            let handle = crate::win32::kernel32::global_alloc(ctx, memory, false, 0x42, needed.max(256) * 2);
            if let Some(w) = ctx.shared.borrow_mut().gui.window_mut(hwnd) {
                w.props.retain(|(k, _)| k != "otw_edithandle");
                w.props.push(("otw_edithandle".into(), handle));
            }
            handle
        }
    };
    if let Some((data, _)) = heap.global_data(handle) {
        if wide {
            let _ = memory.write_bytes(data, &text);
        } else {
            let _ = write_cstr(memory, data, &text);
        }
    }
    handle
}

/// The built-in EDIT's window procedure. Like Windows' it owns the
/// system caret while it has the focus (#621): at its insertion point
/// (the moving end of a selection), its font's height, and given up when
/// the focus goes; it draws no caret of its own, the desktop draws and
/// blinks the system one (#630), so GetCaretPos and GetGUIThreadInfo answer for it
/// (clipboard history's panel opens by it, a magnifier follows it).
fn edit_proc(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    hwnd: u32,
    msg: u32,
    wparam: u32,
    lparam: u32,
) -> u32 {
    // A combo box's edit hands the combo's keys to it (F4, Up, Down;
    // Enter and Escape for its dropped list or a ComboBoxEx): the combo's
    // own procedure, as Windows' edit calls it (#861).
    // Windows (#861, run 50479193008): Enter and Escape come to the
    // combo as the edit gets their WM_CHAR (a ComboBoxEx has the edit's
    // key itself).
    let combo = if matches!(msg, WM_KEYDOWN | WM_CHAR) { combo_of(ctx, hwnd) } else { 0 };
    if combo != 0 {
        let extended = ctx.shared.borrow().gui.window(combo).is_some_and(|w| w.class.eq_ignore_ascii_case("ComboBoxEx32"));
        match (msg, wparam) {
            (WM_KEYDOWN, 0x73 | 0x26 | 0x28) => return combo_own_proc(ctx, memory, combo, msg, wparam, lparam),
            (WM_KEYDOWN, 0x0D | 0x1B) if extended => return combo_ex_proc(ctx, memory, combo, msg, wparam, lparam),
            (WM_CHAR, 0x0D | 0x1B) if !extended => return combo_proc(ctx, memory, combo, WM_KEYDOWN, wparam, lparam),
            _ => {}
        }
    }
    let result = edit_window_proc(ctx, memory, hwnd, msg, wparam, lparam);
    match msg {
        WM_KILLFOCUS => {
            user::destroy_caret(ctx, hwnd);
        }
        // What moves nothing.
        WM_PAINT | WM_ERASEBKGND | WM_GETTEXT | WM_GETTEXTLENGTH | WM_NCHITTEST | WM_GETDLGCODE | WM_GETFONT => {}
        WM_MOUSEMOVE if ctx.shared.borrow().gui.capture != hwnd => {}
        _ => edit_place_caret(ctx, hwnd),
    }
    result
}

/// Put the system caret where a focused edit control's insertion point
/// shows (client coordinates), creating it for the control if another
/// window had it.
fn edit_place_caret(ctx: &ApiContext, hwnd: u32) {
    let place = {
        let shared = ctx.shared.borrow();
        if shared.gui.focus_hwnd != hwnd {
            return;
        }
        let Some(w) = shared.gui.window(hwnd) else { return };
        let layout = EditLayout::of(&shared, w);
        let (mut x, y) = layout.position(w.control.caret);
        if !layout.multiline && layout.row(0).is_some() {
            // (A single-line edit keeps its caret 3 inside its
            // formatting rectangle's right edge: Windows, #884, run
            // 50471923468: a right-aligned line that ends at the edge,
            // 293, has the caret after it at 290; in a rectangle to 83
            // the places 81, 82 and 83 have it at 80.)
            x = x.min(client_size(w).0 - edit_margins(w).1 - 3);
        }
        (x, y, layout.font.height)
    };
    let (x, y, height) = place;
    let new = ctx.shared.borrow().gui.caret.0 != hwnd || ctx.shared.borrow().gui.caret.4 != height;
    if new {
        user::create_caret(ctx, hwnd, 0, 1, height);
        user::set_caret_pos(ctx, x, y);
        user::show_caret(ctx, hwnd, true);
    } else {
        user::set_caret_pos(ctx, x, y);
    }
}

fn edit_window_proc(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    hwnd: u32,
    msg: u32,
    wparam: u32,
    lparam: u32,
) -> u32 {
    let style = window_style(ctx, hwnd);
    let multiline = style & 0x4 != 0;
    let readonly = style & 0x800 != 0;
    match msg {
        WM_PAINT => {
            let ps = user::scratch(ctx, 80);
            let hdc = user::begin_paint(ctx, memory, hwnd, ps);
            edit_paint(ctx, memory, hwnd, hdc);
            user::end_paint(ctx, hwnd, hdc);
            user::free_scratch(ctx, ps);
            0
        }
        WM_ERASEBKGND => 1,
        WM_SETTEXT => {
            // (A W caller's text whole, #668.)
            let text = crate::kernel::memory::read_long_cstr(memory, lparam);
            let units = edit_text_units(ctx, hwnd, &text);
            edit_set_text(ctx, hwnd, units);
            redraw(ctx, hwnd);
            // (A combo box's edit set so tells nobody: the combo's parent
            // gets no CBN_EDITCHANGE, Windows, #861.)
            if combo_of(ctx, hwnd) == 0 {
                notify_parent(ctx, memory, hwnd, EN_CHANGE);
            }
            1
        }
        WM_GETTEXT => {
            let (text, units) = ctx
                .shared
                .borrow()
                .gui
                .window(hwnd)
                .map(|w| (w.text.clone(), edit_units(w)))
                .unwrap_or_default();
            if wparam == 0 {
                return 0;
            }
            let (mut text, mut units) = (text, units);
            text.truncate(wparam as usize - 1);
            units.truncate(text.len());
            let _ = write_cstr(memory, lparam, &text);
            // (The UTF-16 text for a W caller, #668.)
            crate::win32::unicode::wide_reply(ctx, &text, &units);
            text.len() as u32
        }
        WM_GETTEXTLENGTH => ctx
            .shared
            .borrow()
            .gui
            .window(hwnd)
            .map(|w| w.text.len() as u32)
            .unwrap_or(0),
        WM_SETFOCUS => {
            redraw(ctx, hwnd);
            if !multiline {
                if let Some(w) = ctx.shared.borrow_mut().gui.window_mut(hwnd) {
                    w.control.anchor = 0;
                    w.control.caret = w.text.len();
                }
            }
            notify_parent(ctx, memory, hwnd, EN_SETFOCUS);
            0
        }
        WM_KILLFOCUS => {
            redraw(ctx, hwnd);
            notify_parent(ctx, memory, hwnd, EN_KILLFOCUS);
            0
        }
        WM_LBUTTONDOWN | WM_LBUTTONDBLCLK => {
            set_focus(ctx, memory, hwnd);
            let index = edit_hit(ctx, hwnd, lo(lparam), hi(lparam));
            let shift = ctx.shared.borrow().gui.keys[0x10] & 0x80 != 0;
            if let Some(w) = ctx.shared.borrow_mut().gui.window_mut(hwnd) {
                w.control.caret = index;
                if !shift {
                    w.control.anchor = index;
                }
            }
            ctx.shared.borrow_mut().gui.capture = hwnd;
            redraw(ctx, hwnd);
            0
        }
        WM_MOUSEMOVE => {
            if ctx.shared.borrow().gui.capture == hwnd && wparam & 1 != 0 {
                let index = edit_hit(ctx, hwnd, lo(lparam), hi(lparam));
                if let Some(w) = ctx.shared.borrow_mut().gui.window_mut(hwnd) {
                    w.control.caret = index;
                }
                redraw(ctx, hwnd);
            }
            0
        }
        WM_LBUTTONUP => {
            if ctx.shared.borrow().gui.capture == hwnd {
                ctx.shared.borrow_mut().gui.capture = 0;
            }
            0
        }
        WM_CHAR => {
            if readonly && wparam != 0x03 && wparam != 0x01 {
                return 0;
            }
            let ch = char_unit(ctx, hwnd, wparam);
            // (An ANSI control's text in the code page typed in, #696.)
            edit_take_code_page(ctx, hwnd, crate::win32::unicode::input_code_page(ctx));
            match ch {
                0x08 => {
                    let empty_selection = ctx
                        .shared
                        .borrow()
                        .gui
                        .window(hwnd)
                        .map(|w| w.control.caret == w.control.anchor)
                        .unwrap_or(true);
                    if empty_selection {
                        if let Some(w) = ctx.shared.borrow_mut().gui.window_mut(hwnd) {
                            let caret = w.control.caret.min(w.text.len());
                            let back = if caret >= 2 && (&w.text[caret - 2..caret] == b"\r\n" || pair_at(&edit_units(w), caret - 2)) {
                                2
                            } else {
                                1
                            };
                            w.control.anchor = caret.saturating_sub(back);
                        }
                    }
                    edit_replace(ctx, memory, hwnd, &[], true);
                }
                0x0D => {
                    if multiline
                        && (style & 0x1000 != 0
                            || ctx
                                .shared
                                .borrow()
                                .gui
                                .window(hwnd)
                                .map(|w| w.parent)
                                .map(|p| !is_dialog(ctx, p))
                                .unwrap_or(true))
                    {
                        edit_replace(ctx, memory, hwnd, &[0x0D, 0x0A], true);
                    }
                }
                0x09 => {
                    if multiline {
                        edit_replace(ctx, memory, hwnd, &[0x09], true);
                    }
                }
                0x03 => {
                    edit_proc(ctx, memory, hwnd, 0x0301, 0, 0);
                }
                0x16 => {
                    edit_proc(ctx, memory, hwnd, 0x0302, 0, 0);
                }
                0x18 => {
                    edit_proc(ctx, memory, hwnd, 0x0300, 0, 0);
                }
                0x01 => {
                    if let Some(w) = ctx.shared.borrow_mut().gui.window_mut(hwnd) {
                        w.control.anchor = 0;
                        w.control.caret = w.text.len();
                    }
                    redraw(ctx, hwnd);
                }
                c if c >= 0x20 => edit_replace(ctx, memory, hwnd, &[c], true),
                _ => {}
            }
            0
        }
        WM_KEYDOWN => {
            let (shift, control) = {
                let shared = ctx.shared.borrow();
                (
                    shared.gui.keys[0x10] & 0x80 != 0,
                    shared.gui.keys[0x11] & 0x80 != 0,
                )
            };
            match wparam {
                0x25..=0x28 | 0x24 | 0x23 => edit_move(ctx, hwnd, wparam, shift, control),
                0x2E => {
                    if !readonly {
                        let empty = ctx
                            .shared
                            .borrow()
                            .gui
                            .window(hwnd)
                            .map(|w| w.control.caret == w.control.anchor)
                            .unwrap_or(true);
                        if empty {
                            if let Some(w) = ctx.shared.borrow_mut().gui.window_mut(hwnd) {
                                let caret = w.control.caret.min(w.text.len());
                                let forward = if w.text[caret..].starts_with(b"\r\n") || pair_at(&edit_units(w), caret) {
                                    2
                                } else {
                                    1
                                };
                                w.control.anchor = (caret + forward).min(w.text.len());
                            }
                        }
                        edit_replace(ctx, memory, hwnd, &[], true);
                    }
                }
                _ => {}
            }
            0
        }
        WM_GETDLGCODE => {
            let mut code = 0x1 | 0x2 | 0x80 | 0x8000; // WANTARROWS | WANTTAB? | HASSETSEL | WANTCHARS
            code &= !0x2;
            // DLGC_WANTALLKEYS, but for Enter only with ES_WANTRETURN:
            // without it Enter in a dialog presses the default button
            // (Windows' edit hands it on to the dialog). Escape is the
            // dialog's too (Windows' edit closes it, WM_CLOSE: IDCANCEL).
            if multiline && (wparam != 0x0D || style & 0x1000 != 0) && wparam != 0x1B {
                code |= 0x4;
            }
            // (Enter and Escape are a dropped combo box's, #861.)
            if matches!(wparam, 0x0D | 0x1B) && combo_dropped(ctx, combo_of(ctx, hwnd)) {
                code |= 0x4;
            }
            code
        }
        0x00B0 => {
            // EM_GETSEL
            let (a, b) = ctx
                .shared
                .borrow()
                .gui
                .window(hwnd)
                .map(|w| (w.control.anchor, w.control.caret))
                .unwrap_or((0, 0));
            let (start, end) = (a.min(b) as u32, a.max(b) as u32);
            if wparam != 0 {
                let _ = memory.write_u32(wparam, start);
            }
            if lparam != 0 {
                let _ = memory.write_u32(lparam, end);
            }
            make_long(start as i32, end as i32)
        }
        0x00B1 => {
            // EM_SETSEL
            if let Some(w) = ctx.shared.borrow_mut().gui.window_mut(hwnd) {
                let len = w.text.len();
                let start = if wparam as i32 == -1 {
                    w.control.caret
                } else {
                    (wparam as usize).min(len)
                };
                let end = if lparam as i32 == -1 {
                    len
                } else {
                    (lparam as usize).min(len)
                };
                w.control.anchor = start;
                w.control.caret = end;
            }
            // (A single-line edit scrolls its caret into view, #965.)
            if !multiline {
                edit_scroll_to_caret(ctx, hwnd);
            }
            redraw(ctx, hwnd);
            0
        }
        0x00B7 => {
            edit_scroll_to_caret(ctx, hwnd);
            redraw(ctx, hwnd);
            1
        }
        0x00B8 => ctx
            .shared
            .borrow()
            .gui
            .window(hwnd)
            .map(|w| w.control.modified as u32)
            .unwrap_or(0),
        0x00B9 => {
            if let Some(w) = ctx.shared.borrow_mut().gui.window_mut(hwnd) {
                w.control.modified = wparam != 0;
            }
            0
        }
        0x00BA => ctx
            .shared
            .borrow()
            .gui
            .window(hwnd)
            .map(|w| window_edit_lines(&ctx.shared.borrow(), w).len() as u32)
            .unwrap_or(1),
        0x00BB => {
            let shared = ctx.shared.borrow();
            let Some(w) = shared.gui.window(hwnd) else {
                return 0;
            };
            let lines = window_edit_lines(&shared, w);
            let line = if wparam as i32 == -1 {
                line_of(&lines, w.control.caret.min(w.text.len()))
            } else {
                wparam as usize
            };
            lines.get(line).map(|(s, _)| *s as u32).unwrap_or(u32::MAX)
        }
        // EM_SETHANDLE: the whole text in the buffer (a document, often
        // far longer than a page).
        0x00BC => {
            // (The buffer is an HLOCAL, often LMEM_MOVEABLE: its text is
            // where the handle says, #661.) A Unicode edit's buffer holds
            // WCHARs (#678).
            let buffer = ctx.shared.borrow().heap.global_data(wparam).map_or(wparam, |(data, _)| data);
            let wide = ctx.shared.borrow().gui.window(hwnd).is_some_and(|w| w.wide_created);
            let units = if wide {
                crate::win32::unicode::read_long_wstr(memory, buffer)
            } else {
                edit_text_units(ctx, hwnd, &crate::kernel::memory::read_long_cstr(memory, buffer))
            };
            edit_set_text(ctx, hwnd, units);
            redraw(ctx, hwnd);
            0
        }
        0x00BD => edit_handle(ctx, memory, hwnd),
        0x00C1 => {
            let shared = ctx.shared.borrow();
            let Some(w) = shared.gui.window(hwnd) else {
                return 0;
            };
            let index = if wparam as i32 == -1 {
                w.control.caret
            } else {
                wparam as usize
            };
            window_edit_lines(&shared, w)
                .iter()
                .find(|(s, e)| index >= *s && index <= *e)
                .map(|(s, e)| (e - s) as u32)
                .unwrap_or(0)
        }
        0x00C2 => {
            let text = crate::kernel::memory::read_long_cstr(memory, lparam);
            let units = edit_text_units(ctx, hwnd, &text);
            edit_replace(ctx, memory, hwnd, &units, true);
            0
        }
        0x00C4 => {
            let (start, end) = {
                let shared = ctx.shared.borrow();
                let Some(w) = shared.gui.window(hwnd) else {
                    return 0;
                };
                window_edit_lines(&shared, w)
                    .get(wparam as usize)
                    .copied()
                    .unwrap_or((0, 0))
            };
            let max = memory
                .read_bytes(lparam, 2)
                .map(|b| u16::from_le_bytes([b[0], b[1]]))
                .unwrap_or(0) as usize;
            let (text, units) = ctx
                .shared
                .borrow()
                .gui
                .window(hwnd)
                .map(|w| (w.text[start..end].to_vec(), edit_units(w)[start..end].to_vec()))
                .unwrap_or_default();
            let length = text.len().min(max);
            let _ = memory.write_bytes(lparam, &text[..length]);
            crate::win32::unicode::wide_reply(ctx, &text[..length], &units[..length]);
            length as u32
        }
        0x00C5 => {
            if let Some(w) = ctx.shared.borrow_mut().gui.window_mut(hwnd) {
                w.control.limit = wparam;
            }
            0
        }
        0x00C6 | 0x00C7 | 0x00CD | 0x0304 => 0,
        0x00C8 => 1,
        0x00C9 => {
            let shared = ctx.shared.borrow();
            let Some(w) = shared.gui.window(hwnd) else {
                return 0;
            };
            let index = if wparam as i32 == -1 {
                w.control.caret
            } else {
                wparam as usize
            };
            line_of(&window_edit_lines(&shared, w), index.min(w.text.len())) as u32
        }
        0x00CB | 0x00CC => 1,
        // EM_SETMARGINS: EC_LEFTMARGIN, EC_RIGHTMARGIN, the widths in
        // lParam; EC_USEFONTINFO (as a width, or as wParam) the font's.
        0x00D3 => {
            {
                let mut shared = ctx.shared.borrow_mut();
                let Some(w) = shared.gui.window(hwnd) else {
                    return 0;
                };
                // (#862, Windows Server 2022 and 2025, run 50366315121:
                // a raster font's EC_USEFONTINFO margin is none, a
                // TrueType one's `font_margins`; EC_USEFONTINFO as wParam
                // is both flags, the widths still lParam's: with 0 there
                // Arial's 4 and 4 become 0 and 0.)
                let current = edit_set_margins(w);
                let default = font_margins(&edit_font(&shared, w), edit_room(w), current).unwrap_or((0, 0));
                let (flags, left, right) = (wparam, lparam & 0xFFFF, lparam >> 16);
                let side = |flag: u32, value: u32, current: i32, default: i32| match (flags & flag != 0, value) {
                    (false, _) => current,
                    (true, 0xFFFF) => default,
                    (true, value) => value as i32,
                };
                let margins = (side(1, left, current.0, default.0), side(2, right, current.1, default.1));
                if let Some(w) = shared.gui.window_mut(hwnd) {
                    w.control.margins = Some(margins);
                }
            }
            edit_sync_scroll(ctx, hwnd);
            redraw(ctx, hwnd);
            0
        }
        // EM_GETMARGINS: MAKELONG(left, right).
        0x00D4 => ctx.shared.borrow().gui.window(hwnd).map_or(0, |w| {
            let (left, right) = edit_set_margins(w);
            make_long(left, right)
        }),
        // EM_POSFROMCHAR: the character's top-left in the client area,
        // or -1 past the last character.
        0x00D6 => {
            let shared = ctx.shared.borrow();
            let Some(w) = shared.gui.window(hwnd) else {
                return u32::MAX;
            };
            if wparam as usize >= w.text.len() {
                return u32::MAX;
            }
            let layout = EditLayout::of(&shared, w);
            let (x, y) = layout.position(wparam as usize);
            // (A single-line edit's says y 0, whatever its formatting
            // rectangle's top: Windows, #844, run 50324295889.)
            make_long(x, if layout.multiline { y } else { 0 })
        }
        // EM_CHARFROMPOS: the character nearest a client point and its
        // line, MAKELONG(character, line).
        0x00D7 => {
            let shared = ctx.shared.borrow();
            let Some(w) = shared.gui.window(hwnd) else {
                return 0;
            };
            let (index, line) = EditLayout::of(&shared, w).hit(lparam as u16 as i16 as i32, (lparam >> 16) as u16 as i16 as i32);
            make_long(index as i32, line as i32)
        }
        // EM_GETRECT: the formatting rectangle, inside the margins.
        0x00B2 => {
            let rect = {
                let shared = ctx.shared.borrow();
                let Some(w) = shared.gui.window(hwnd) else {
                    return 0;
                };
                let layout = EditLayout::of(&shared, w);
                let ch = client_size(w).1;
                let (left, right) = edit_rect_x(w);
                // (A multiline one's ends with its last whole line; a
                // single-line one's with its line, or the client area.)
                let lines = if layout.multiline { ((ch - 2 * layout.y) / layout.font.height.max(1)).max(1) } else { 1 };
                Rect::new(left, layout.y, right, (layout.y + lines * layout.font.height).min((ch - layout.y).max(layout.y)))
            };
            if lparam != 0 {
                let _ = gdi::write_rect(memory, lparam, rect);
            }
            0
        }
        0x00CE => ctx
            .shared
            .borrow()
            .gui
            .window(hwnd)
            .map(|w| w.control.scroll_line as u32)
            .unwrap_or(0),
        0x00CF => {
            if let Some(w) = ctx.shared.borrow_mut().gui.window_mut(hwnd) {
                if wparam != 0 {
                    w.style |= 0x800;
                } else {
                    w.style &= !0x800;
                }
            }
            redraw(ctx, hwnd);
            1
        }
        0x00D5 => ctx
            .shared
            .borrow()
            .gui
            .window(hwnd)
            .map(|w| {
                if w.control.limit == 0 {
                    30000
                } else {
                    w.control.limit
                }
            })
            .unwrap_or(30000),
        0x00B6 => {
            if let Some(w) = ctx.shared.borrow_mut().gui.window_mut(hwnd) {
                w.control.scroll_line = (w.control.scroll_line + lparam as i32).max(0);
            }
            edit_sync_scroll(ctx, hwnd);
            redraw(ctx, hwnd);
            1
        }
        // WM_VSCROLL from the control's scroll bar, WM_MOUSEWHEEL.
        user::WM_VSCROLL | 0x020A if multiline => {
            let (line, page) = {
                let shared = ctx.shared.borrow();
                let Some(w) = shared.gui.window(hwnd) else {
                    return 0;
                };
                let visible = (client_size(w).1 / edit_font(&shared, w).height).max(1);
                (w.control.scroll_line, visible)
            };
            let target = if msg == 0x020A {
                line - (wparam >> 16) as i16 as i32 / 120 * 3
            } else {
                match wparam & 0xFFFF {
                    0 => line - 1,
                    1 => line + 1,
                    2 => line - page,
                    3 => line + page,
                    4 | 5 => (wparam >> 16) as i32,
                    6 => 0,
                    7 => i32::MAX / 2,
                    _ => line,
                }
            };
            if let Some(w) = ctx.shared.borrow_mut().gui.window_mut(hwnd) {
                w.control.scroll_line = target.max(0);
            }
            edit_sync_scroll(ctx, hwnd);
            redraw(ctx, hwnd);
            0
        }
        0x0300 | 0x0301 => {
            // WM_CUT / WM_COPY (never from password fields).
            let selected = {
                let shared = ctx.shared.borrow();
                shared.gui.window(hwnd).map(|w| {
                    let len = w.text.len();
                    let (a, b) = (w.control.anchor.min(len), w.control.caret.min(len));
                    edit_units(w)[a.min(b)..a.max(b)].to_vec()
                })
            };
            if let Some(selected) = selected.filter(|s| !s.is_empty()) {
                if style & 0x20 == 0 {
                    // CF_UNICODETEXT and its ANSI form (#668).
                    crate::win32::clipboard::set_unicode_text(ctx, memory, hwnd, &selected);
                    if msg == 0x0300 && !readonly {
                        edit_replace(ctx, memory, hwnd, &[], true);
                    }
                }
            }
            0
        }
        0x0302 => {
            // WM_PASTE: single-line fields take only the first line.
            if readonly {
                return 0;
            }
            // CF_UNICODETEXT: what the code page lacks too (#668).
            if let Some(mut text) = crate::win32::clipboard::get_unicode_text(ctx, memory) {
                // The text up to its terminating zero (the block holds it,
                // and whatever the heap rounded it up with).
                if let Some(end) = text.iter().position(|&u| u == 0) {
                    text.truncate(end);
                }
                if !multiline {
                    if let Some(end) = text.iter().position(|&u| u == 0x0D || u == 0x0A) {
                        text.truncate(end);
                    }
                }
                edit_replace(ctx, memory, hwnd, &text, true);
            }
            0
        }
        0x0303 => {
            edit_replace(ctx, memory, hwnd, &[], true);
            0
        }
        // WM_SETFONT: a TrueType font's margins (`font_margins`), as
        // Windows sets them with a new font; a raster font leaves the
        // margins as they are (#862, run 50366315121: Arial -24's 7 and
        // 7 stay when the System font is set after it).
        WM_SETFONT => {
            {
                let mut shared = ctx.shared.borrow_mut();
                let margins = shared.gui.window(hwnd).and_then(|w| font_margins(&EditFont::of(&shared, wparam), edit_room(w), edit_set_margins(w)));
                if let Some(w) = shared.gui.window_mut(hwnd) {
                    w.font = wparam;
                    if margins.is_some() {
                        w.control.margins = margins;
                    }
                }
            }
            edit_sync_scroll(ctx, hwnd);
            redraw(ctx, hwnd);
            0
        }
        WM_ENABLE => {
            redraw(ctx, hwnd);
            0
        }
        // (A client area that has a width is the one an empty one's
        // formatting rectangle keeps, #1000.)
        user::WM_SIZE => {
            let width = (lparam & 0xFFFF) as i32;
            if width > 0 {
                if let Some(w) = ctx.shared.borrow_mut().gui.window_mut(hwnd) {
                    w.control.format_width = Some(width);
                }
            }
            def_window_proc(ctx, memory, hwnd, msg, wparam, lparam)
        }
        crate::win32::kbdapi::WM_INPUTLANGCHANGE => {
            // (An ANSI control's text in the new input code page, #696.)
            edit_take_code_page(ctx, hwnd, crate::win32::unicode::input_code_page(ctx));
            def_window_proc(ctx, memory, hwnd, msg, wparam, lparam)
        }
        _ => def_window_proc(ctx, memory, hwnd, msg, wparam, lparam),
    }
}

fn is_dialog(ctx: &ApiContext, hwnd: u32) -> bool {
    ctx.shared
        .borrow()
        .gui
        .window(hwnd)
        .map(|w| w.class == "#32770")
        .unwrap_or(false)
}

// ── List box ─────────────────────────────────────────────────────────────

const LB_ITEM_HEIGHT: i32 = 14;
const LBS_OWNERDRAWFIXED: u32 = 0x10;
const LBS_OWNERDRAWVARIABLE: u32 = 0x20;
const LBS_DISABLENOSCROLL: u32 = 0x1000;
const ODT_LISTBOX: u32 = 2;
const ODT_COMBOBOX: u32 = 3;
const ODA_DRAWENTIRE: u32 = 1;
const ODS_SELECTED: u32 = 0x1;
const ODS_FOCUS: u32 = 0x10;

/// A list box's item height: what LB_SETITEMHEIGHT gave, else the font's
/// (a list box with no font is in the System font, 16 pixels, #549).
fn lb_item_height(window: &crate::win32::GuestWindow) -> i32 {
    if window.control.item_height > 0 {
        window.control.item_height
    } else if window.font == 0 {
        LB_ITEM_HEIGHT.max(gfx::system_face().height)
    } else {
        LB_ITEM_HEIGHT
    }
}

/// Whether a list box's items each have their own height
/// (LBS_OWNERDRAWVARIABLE, #997).
fn lb_variable(window: &crate::win32::GuestWindow) -> bool {
    window.style & LBS_OWNERDRAWVARIABLE != 0
}

/// The height of a list box's item `index`: its own in a variable
/// owner-drawn list (#997), else the list's.
fn lb_row_height(window: &crate::win32::GuestWindow, index: i32) -> i32 {
    let own = if lb_variable(window) && index >= 0 { window.control.row_heights.get(index as usize).copied().unwrap_or(0) } else { 0 };
    if own > 0 { own } else { lb_item_height(window) }
}

/// Where item `index`'s row starts in a list box's client area: under
/// the rows from its top item (above them for an item above it,
/// negative). Windows (#997, user940.c `994`, run 50504955567): a
/// variable list's rows 10, 16, 16, 22 and 28 high are at 0, 10, 26, 42
/// and 64; scrolled to item 3, item 1 is at -32.
fn lb_row_top(window: &crate::win32::GuestWindow, index: i32) -> i32 {
    let top = window.control.top;
    if !lb_variable(window) {
        return (index - top) * lb_item_height(window);
    }
    if index >= top {
        (top..index).map(|i| lb_row_height(window, i)).sum()
    } else {
        -(index..top).map(|i| lb_row_height(window, i)).sum::<i32>()
    }
}

/// How many rows a list box shows whole from its top item (at least
/// one).
fn lb_rows_shown(window: &crate::win32::GuestWindow) -> i32 {
    let (_, ch) = client_size(window);
    if !lb_variable(window) {
        return (ch / lb_item_height(window).max(1)).max(1);
    }
    let mut bottom = 0;
    let mut rows = 0;
    for index in window.control.top.max(0)..window.control.items.len() as i32 {
        bottom += lb_row_height(window, index);
        if bottom > ch {
            break;
        }
        rows += 1;
    }
    rows.max(1)
}

/// The top item a list box may scroll to and still be full: the count
/// less the rows that fit, a variable list's first item from which the
/// rest fit (#997: items 3 and 4, 22 and 28 high, fill a list 50 high).
fn lb_last_top(window: &crate::win32::GuestWindow) -> i32 {
    let count = window.control.items.len() as i32;
    let (_, ch) = client_size(window);
    if !lb_variable(window) {
        return (count - (ch / lb_item_height(window)).max(1)).max(0);
    }
    let mut room = ch;
    let mut first = count;
    while first > 0 && room - lb_row_height(window, first - 1) >= 0 {
        room -= lb_row_height(window, first - 1);
        first -= 1;
    }
    first.min(count - 1).max(0)
}

/// A variable list's item `index` added `height` high (none: the
/// list's), its later rows moved down a place.
fn lb_insert_row(window: &mut crate::win32::GuestWindow, index: usize, height: i32) {
    if !lb_variable(window) {
        return;
    }
    let heights = &mut window.control.row_heights;
    if heights.len() < index {
        heights.resize(index, 0);
    }
    heights.insert(index, height);
}

/// LB_ITEMFROMPOINT's item under `y` of the client area (-1: under the
/// last item, 0 above the first): Windows' walk down the rows from the
/// top item, a variable list's by each row's height.
fn lb_item_from_point(window: &crate::win32::GuestWindow, y: i32) -> i32 {
    let count = window.control.items.len() as i32;
    if count == 0 {
        return -1;
    }
    let mut index = window.control.top;
    if lb_variable(window) {
        let mut pos = 0;
        if y >= 0 {
            while index < count {
                pos += lb_row_height(window, index);
                if pos > y {
                    break;
                }
                index += 1;
            }
        } else {
            while index > 0 {
                index -= 1;
                pos -= lb_row_height(window, index);
                if pos <= y {
                    break;
                }
            }
        }
    } else {
        index += y.div_euclid(lb_item_height(window).max(1));
    }
    if index < 0 {
        0
    } else if index >= count {
        -1
    } else {
        index
    }
}

/// WM_MEASUREITEM for a variable owner-drawn list's new item `index`:
/// the list's parent is asked (ODT_LISTBOX, the list's id), a combo
/// box's list's the combo's parent (ODT_COMBOBOX, the combo's id, its
/// width), with the height of the font's row whatever the others were
/// given (#997, run 50504955567); the height it leaves.
fn lb_measure(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, index: i32, data: u32) -> i32 {
    let Some((combo, parent, id, width, height)) = ctx.shared.borrow().gui.window(hwnd).map(|w| (w.control.combo_of, w.parent, w.id, client_size(w).0, lb_item_height(w))) else { return 0 };
    if combo != 0 {
        let font_row = combo_font_row_height(ctx, combo);
        return combo_measure(ctx, memory, combo, index, font_row, data);
    }
    let at = user::scratch(ctx, 32);
    if at == 0 || parent == 0 {
        user::free_scratch(ctx, at);
        return height;
    }
    let view = crate::win32::x64::View::new(memory, &crate::win32::x64::MEASUREITEMSTRUCT, at);
    for (field, value) in [ODT_LISTBOX, id, index as u32, width as u32, height as u32, data].into_iter().enumerate() {
        view.set(memory, field, value);
    }
    send(ctx, memory, parent, WM_MEASUREITEM, id, at);
    let answered = view.get32(memory, 4) as i32;
    user::free_scratch(ctx, at);
    answered
}

/// An LBS_OWNERDRAWFIXED list box (not a combo box's list) asks its
/// parent how high its rows are as it is made, and keeps the answer
/// whatever font it is given after. Windows Server 2022 and 2025 (#985;
/// `scripts/windows-oracle/bars985.c`, run 50504366329): WM_MEASUREITEM
/// with wParam the id, CtlType ODT_LISTBOX, CtlID the id, itemID 0 (2022
/// leaves something else there), itemWidth 0, itemHeight the row's
/// height it would have (16, the System font's) and itemData 0, before
/// CreateWindowEx returns; an answer of 18 puts item 1 at 18..36, one
/// left alone keeps 16. (An LBS_OWNERDRAWVARIABLE one asks of each item
/// as it is added instead: not done here.)
fn list_measure_rows(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32) {
    let Some((parent, id, height)) = ctx.shared.borrow().gui.window(hwnd).filter(|w| w.style & (LBS_OWNERDRAWFIXED | LBS_OWNERDRAWVARIABLE) == LBS_OWNERDRAWFIXED && w.style & LBS_COMBOBOX == 0 && w.control.combo_of == 0).map(|w| (w.parent, w.id, lb_item_height(w))) else {
        return;
    };
    let at = user::scratch(ctx, 32);
    if at == 0 || parent == 0 {
        user::free_scratch(ctx, at);
        return;
    }
    let view = crate::win32::x64::View::new(memory, &crate::win32::x64::MEASUREITEMSTRUCT, at);
    for (index, value) in [ODT_LISTBOX, id, 0, 0, height as u32, 0].into_iter().enumerate() {
        view.set(memory, index, value);
    }
    send(ctx, memory, parent, WM_MEASUREITEM, id, at);
    let answered = view.get32(memory, 4) as i32;
    user::free_scratch(ctx, at);
    if (1..=255).contains(&answered) {
        if let Some(w) = ctx.shared.borrow_mut().gui.window_mut(hwnd) {
            w.control.item_height = answered;
        }
    }
}

/// A list box made with WS_VSCROLL shows its scroll bar only while its
/// items do not fit (LBS_DISABLENOSCROLL: always), as Windows does; the
/// bar's range is the items, its page the rows that show.
fn fit_list_scroll_bar(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32) {
    let (show, range) = {
        let shared = ctx.shared.borrow();
        let Some(w) = shared.gui.window(hwnd) else { return };
        if !w.control.wants_vscroll {
            return;
        }
        let (_, ch) = client_size(w);
        let height = lb_item_height(w);
        let count = w.control.items.len() as i32;
        // (A combo's list of no row has no scroll bar, whatever it
        // holds: #938, run 50496517569.)
        let rowless = w.control.combo_of != 0 && ch < height;
        let visible = lb_rows_shown(w);
        (!rowless && (count > visible || w.style & LBS_DISABLENOSCROLL != 0), (0, (count - 1).max(0), w.control.top, visible as u32))
    };
    if let Some(w) = ctx.shared.borrow_mut().gui.window_mut(hwnd) {
        w.scroll[1] = range;
    }
    user::show_scroll_bar(ctx, memory, hwnd, 1, show);
}

/// Owner-drawn list boxes (LBS_OWNERDRAWFIXED/VARIABLE): the parent draws
/// each item that shows through WM_DRAWITEM, the list only its
/// background. WinForms' `DrawMode.OwnerDrawFixed` list (#171).
fn listbox_paint_owner_drawn(ctx: &ApiContext, memory: &mut dyn GuestMemory, window: &crate::win32::GuestWindow, hdc: u32) {
    let (cw, ch) = client_size(window);
    let focused = ctx.shared.borrow().gui.focus_hwnd == window.hwnd;
    // (A combo box's list: the combo's parent draws the combo's items,
    // ODT_COMBOBOX, #861.)
    let (to, kind, id, item) = match ctx.shared.borrow().gui.window(window.control.combo_of) {
        Some(combo) if window.control.combo_of != 0 => (combo.parent, ODT_COMBOBOX, combo.id, combo.hwnd),
        _ => (window.parent, ODT_LISTBOX, window.id, window.hwnd),
    };
    for (index, (_, data, _)) in window.control.items.iter().enumerate().skip(window.control.top.max(0) as usize) {
        let y = lb_row_top(window, index as i32);
        let height = lb_row_height(window, index as i32);
        if y >= ch {
            break;
        }
        let selected = index as i32 == window.control.selected;
        let state = if selected { ODS_SELECTED | if focused { ODS_FOCUS } else { 0 } } else { 0 };
        send_draw_item_at(
            ctx,
            memory,
            to,
            [kind, id, index as u32, ODA_DRAWENTIRE, state, item, hdc],
            Rect::new(0, y, cw, y + height),
            *data,
        );
    }
}

fn listbox_paint(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, hdc: u32) {
    let Some(window) = ctx.shared.borrow().gui.window(hwnd).cloned() else {
        return;
    };
    let (cw, ch) = client_size(&window);
    select_font(ctx, hwnd, hdc);
    let (_, _, fill) = control_colors(ctx, memory, hwnd, WM_CTLCOLORLISTBOX, hdc);
    let focused = ctx.shared.borrow().gui.focus_hwnd == hwnd;
    let face = control_face(ctx, hwnd);
    let owner_drawn = window.style & (LBS_OWNERDRAWFIXED | LBS_OWNERDRAWVARIABLE) != 0;
    let height = lb_item_height(&window);
    let multi = lb_multi(&window);
    let truetype = control_truetype(ctx, hwnd);
    // The items a TrueType font draws once the rows are: (top, text,
    // colour); UTF-16, a Unicode program's whole (#677).
    let mut labels: Vec<(i32, Vec<u16>, gfx::Rgb)> = Vec::new();
    gdi::with_dc(ctx, memory, hdc, |target, dctx| {
        let device = dctx.rect(0, 0, cw, ch);
        target.fill_rect(
            device,
            &fill,
            gfx::R2_COPYPEN,
            dctx.brush_origin(),
            dctx.mono,
        );
        if owner_drawn {
            return;
        }
        for (index, item) in window
            .control
            .items
            .iter()
            .enumerate()
            .skip(window.control.top.max(0) as usize)
        {
            let text = &item.0;
            let y = (index as i32 - window.control.top) * height;
            if y > ch {
                break;
            }
            let (sx, sy) = dctx.pt(0, y);
            let caret = index as i32 == window.control.selected;
            let selected = if multi { window.control.marked.contains(&index) } else { caret };
            if selected {
                target.fill_rect(
                    Rect::new(sx, sy, sx + cw, sy + height),
                    &gfx::Fill::Solid(sys_color(13)),
                    gfx::R2_COPYPEN,
                    (0, 0),
                    dctx.mono,
                );
            }
            let color = if selected { sys_color(14) } else { sys_color(8) };
            if truetype {
                labels.push((y, item_units(item), color));
            } else {
                gfx::draw_text(target, face, sx + 2, sy, text, color, false);
            }
            if caret && (selected || multi) && focused {
                let mut painter = Painter {
                    surface: target.surface,
                    clip: target.clip.clone(),
                    ox: 0,
                    oy: 0,
                    mirror: None,
                };
                focus_rect(
                    &mut painter,
                    Rect::new(sx, sy, sx + cw, sy + height),
                );
            }
        }
    });
    // An item is TextOut's line; with LBS_USETABSTOPS it is
    // TabbedTextOut's, which is DrawText's (kerned): Windows, #866.
    let tabbed = window.style & 0x80 != 0;
    for (y, units, color) in labels {
        if tabbed {
            gdi::draw_text_line(ctx, memory, hdc, 2, y, &units, gfx::rgb_to_colorref(color), None);
        } else {
            crate::win32::ttfont::draw_text_at(ctx, memory, hdc, 2, y, &units, gfx::rgb_to_colorref(color));
        }
    }
    if owner_drawn {
        listbox_paint_owner_drawn(ctx, memory, &window, hdc);
    }
}

/// A list item's text as UTF-16 (#677): what it was given whole, else
/// its ANSI text through the code page.
pub(crate) fn item_units(item: &(Vec<u8>, u32, Vec<u16>)) -> Vec<u16> {
    if !item.2.is_empty() && item.2.len() == item.0.len() {
        item.2.clone()
    } else {
        crate::win32::unicode::ansi_to_wide(&item.0)
    }
}

/// A list item made of `units` (the text it was given): its ANSI text, a
/// byte a unit, and the UTF-16 text when that says more (#677).
pub(crate) fn list_item(units: Vec<u16>, data: u32) -> (Vec<u8>, u32, Vec<u16>) {
    let ansi = crate::win32::unicode::ansi_per_unit(&units);
    let wide = if crate::win32::unicode::ansi_to_wide(&ansi) == units { Vec::new() } else { units };
    (ansi, data, wide)
}

/// LB_FINDSTRING(EXACT) and its CB_ forms: the first item from after
/// `start` (round to it) that is `text` or starts with it, ignoring the
/// case of ASCII letters; compared as UTF-16, so a Unicode program's
/// Polish items are told apart (#677).
fn find_item(items: &[(Vec<u8>, u32, Vec<u16>)], start: i32, text: &[u16], exact: bool) -> i32 {
    let lower = |units: &[u16]| -> Vec<u16> { units.iter().map(|&u| if u < 0x80 { u16::from((u as u8).to_ascii_lowercase()) } else { u }).collect() };
    let text = lower(text);
    let n = items.len();
    for offset in 0..n {
        let index = ((start + 1).max(0) as usize + offset) % n;
        let item = lower(&item_units(&items[index]));
        if (exact && item == text) || (!exact && item.starts_with(&text)) {
            return index as i32;
        }
    }
    -1
}

/// Shared list operations for LB_* and CB_* messages. `base` maps the
/// message to its list-box equivalent.
fn list_message(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    hwnd: u32,
    lb_msg: u32,
    wparam: u32,
    lparam: u32,
    has_strings: bool,
) -> Option<u32> {
    let err = u32::MAX;
    // (A W caller's text whole, #677.)
    let read_item = |memory: &mut dyn GuestMemory| {
        if has_strings {
            crate::win32::unicode::text_units(ctx, &read_cstr(memory, lparam))
        } else {
            Vec::new()
        }
    };
    Some(match lb_msg {
        0x0180 | 0x0181 => {
            let (text, data, wide) = list_item(read_item(memory), if has_strings { 0 } else { lparam });
            // (LBS_SORT: a combo box's list has it for CBS_SORT, #861.)
            let sorted = window_style(ctx, hwnd) & 0x2 != 0 && lb_msg == 0x0180;
            let mut shared = ctx.shared.borrow_mut();
            let w = shared.gui.window_mut(hwnd)?;
            let index = if lb_msg == 0x0181 && wparam as i32 >= 0 {
                (wparam as usize).min(w.control.items.len())
            } else if sorted {
                // After the items that sort before it or with it, as
                // CompareStringW(NORM_IGNORECASE) orders them (Windows'
                // list box; "a" before "B", "É" with "E", #700), on the
                // item's whole UTF-16 text (#677).
                let units = |t: &[u8], wide: &[u16]| if wide.is_empty() { crate::win32::unicode::ansi_to_wide(t) } else { wide.to_vec() };
                let key = |u: Vec<u16>| crate::win32::collate::nls::sort_key(&u, crate::win32::collate::nls::NORM_IGNORECASE);
                let new = key(units(&text, &wide));
                w.control.items.iter().position(|(t, _, u)| key(units(t, u)) > new).unwrap_or(w.control.items.len())
            } else {
                w.control.items.len()
            };
            w.control.items.insert(index, (text, data, wide));
            lb_insert_row(w, index, 0);
            for marked in w.control.marked.iter_mut().filter(|m| **m >= index) {
                *marked += 1;
            }
            let variable = lb_variable(w);
            drop(shared);
            // A variable owner-drawn list asks how high the item is
            // (#997: as it is added, by its place in the list).
            if variable {
                let height = lb_measure(ctx, memory, hwnd, index as i32, lparam);
                if let Some(w) = ctx.shared.borrow_mut().gui.window_mut(hwnd) {
                    if let Some(row) = w.control.row_heights.get_mut(index) {
                        *row = height;
                    }
                }
            }
            redraw(ctx, hwnd);
            index as u32
        }
        0x0182 => {
            let mut shared = ctx.shared.borrow_mut();
            let w = shared.gui.window_mut(hwnd)?;
            if (wparam as usize) < w.control.items.len() {
                w.control.items.remove(wparam as usize);
                if (wparam as usize) < w.control.row_heights.len() {
                    w.control.row_heights.remove(wparam as usize);
                }
                if w.control.selected >= w.control.items.len() as i32 {
                    w.control.selected = -1;
                }
                let gone = wparam as usize;
                w.control.marked.retain(|&m| m != gone);
                for marked in w.control.marked.iter_mut().filter(|m| **m > gone) {
                    *marked -= 1;
                }
                let n = w.control.items.len() as u32;
                drop(shared);
                redraw(ctx, hwnd);
                n
            } else {
                err
            }
        }
        0x0184 => {
            if let Some(w) = ctx.shared.borrow_mut().gui.window_mut(hwnd) {
                w.control.items.clear();
                w.control.row_heights.clear();
                w.control.selected = -1;
                w.control.caret_item = 0;
                w.control.marked.clear();
                w.control.top = 0;
            }
            redraw(ctx, hwnd);
            0
        }
        // LB_SETCURSEL: a list of several selected answers LB_ERR and
        // changes nothing (#939, scripts/windows-oracle/user940.c, run
        // 50496517569).
        0x0186 if ctx.shared.borrow().gui.window(hwnd).is_some_and(lb_multi) => err,
        0x0186 => lb_select(ctx, hwnd, wparam as i32)?,
        // LB_SETSEL (select?, index; -1: every item): a list of several
        // selected items marks or unmarks it.
        0x0185 => {
            if let Some(w) = ctx.shared.borrow_mut().gui.window_mut(hwnd) {
                let count = w.control.items.len();
                if lb_multi(w) {
                    let range = if lparam as i32 == -1 { 0..count } else { (lparam as usize).min(count)..(lparam as usize + 1).min(count) };
                    if range.is_empty() {
                        return Some(err);
                    }
                    mark_items(w, range, wparam != 0);
                    if lparam as i32 != -1 {
                        w.control.selected = lparam as i32;
                    }
                } else {
                    // (A single-selection list: LB_ERR, nothing changes,
                    // #939, run 50496517569.)
                    return Some(err);
                }
            }
            redraw(ctx, hwnd);
            0
        }
        0x0187 => ctx
            .shared
            .borrow()
            .gui
            .window(hwnd)
            .map(|w| if lb_multi(w) { u32::from(w.control.marked.contains(&(wparam as usize))) } else { (w.control.selected == wparam as i32) as u32 })?,
        // LB_GETSELITEMS (room, int array): the selected items in order.
        0x0191 => {
            let marked = ctx.shared.borrow().gui.window(hwnd).filter(|w| lb_multi(w)).map(|w| w.control.marked.clone());
            match marked {
                Some(mut marked) => {
                    marked.sort_unstable();
                    marked.truncate(wparam as usize);
                    for (i, &item) in marked.iter().enumerate() {
                        let _ = memory.write_u32(lparam + i as u32 * 4, item as u32);
                    }
                    marked.len() as u32
                }
                None => err,
            }
        }
        // LB_SELITEMRANGE (select?, first | last << 16) and
        // LB_SELITEMRANGEEX (first, last; last before first unmarks).
        0x019B | 0x0183 => {
            let mut shared = ctx.shared.borrow_mut();
            let w = shared.gui.window_mut(hwnd)?;
            if !lb_multi(w) {
                return Some(err);
            }
            let (select, first, last) = if lb_msg == 0x019B {
                (wparam != 0, lparam & 0xFFFF, lparam >> 16)
            } else {
                (wparam <= lparam, wparam.min(lparam), wparam.max(lparam))
            };
            let count = w.control.items.len();
            mark_items(w, (first as usize).min(count)..(last as usize + 1).min(count), select);
            drop(shared);
            redraw(ctx, hwnd);
            0
        }
        // LB_GETCARETINDEX, LB_SETCARETINDEX (#939: Windows Server 2022
        // and 2025, scripts/windows-oracle/combo861.c, run 50479193008,
        // and user940.c, run 50496517569). A list of several selected
        // moves its caret (LB_GETCURSEL says it too). A single-selection
        // one, a combo box's list too, moves it only while nothing is
        // selected (the combo sends it after LB_SETCURSEL -1 as its edit
        // is typed in, #861); with an item selected, which is the caret,
        // it answers LB_ERR and changes nothing.
        0x019F => ctx.shared.borrow().gui.window(hwnd).map(|w| lb_caret(w) as u32)?,
        0x019E => {
            {
                let mut shared = ctx.shared.borrow_mut();
                let w = shared.gui.window_mut(hwnd)?;
                if wparam as usize >= w.control.items.len() || (!lb_multi(w) && w.control.selected >= 0) {
                    return Some(err);
                }
                if lb_multi(w) {
                    w.control.selected = wparam as i32;
                } else {
                    w.control.caret_item = wparam as i32;
                }
            }
            redraw(ctx, hwnd);
            0
        }
        // LB_GETCURSEL: a list of several selected says its caret.
        0x0188 => ctx.shared.borrow().gui.window(hwnd).map(|w| if lb_multi(w) { lb_caret(w) as u32 } else { w.control.selected as u32 })?,
        0x0189 => {
            let text = ctx
                .shared
                .borrow()
                .gui
                .window(hwnd)
                .and_then(|w| w.control.items.get(wparam as usize).cloned());
            match text {
                Some(item) => {
                    let (text, data) = (&item.0, item.1);
                    if has_strings {
                        let _ = write_cstr(memory, lparam, text);
                        // (The UTF-16 text for a W caller, #677.)
                        crate::win32::unicode::wide_reply(ctx, text, &item_units(&item));
                        text.len() as u32
                    } else {
                        let _ = memory.write_u32(lparam, data);
                        4
                    }
                }
                None => err,
            }
        }
        0x018A => ctx
            .shared
            .borrow()
            .gui
            .window(hwnd)
            .and_then(|w| {
                w.control
                    .items
                    .get(wparam as usize)
                    .map(|(t, _, _)| t.len() as u32)
            })
            .unwrap_or(err),
        0x018B => ctx
            .shared
            .borrow()
            .gui
            .window(hwnd)
            .map(|w| w.control.items.len() as u32)?,
        0x018C | 0x018F | 0x01A2 => {
            let text = crate::win32::unicode::text_units(ctx, &read_cstr(memory, lparam));
            let items = ctx
                .shared
                .borrow()
                .gui
                .window(hwnd)
                .map(|w| w.control.items.clone())?;
            let found = find_item(&items, wparam as i32, &text, lb_msg == 0x01A2);
            if lb_msg == 0x018C && found >= 0 {
                list_message(ctx, memory, hwnd, 0x0186, found as u32, 0, has_strings);
            }
            if found < 0 {
                err
            } else {
                found as u32
            }
        }
        0x018E => ctx
            .shared
            .borrow()
            .gui
            .window(hwnd)
            .map(|w| w.control.top as u32)?,
        0x0197 => {
            if let Some(w) = ctx.shared.borrow_mut().gui.window_mut(hwnd) {
                w.control.top = wparam as i32;
                if w.control.combo_of != 0 {
                    // (A combo box sends it with each selection: its
                    // list scrolls no further than its last rows, #861.)
                    w.control.top = w.control.top.min(lb_last_top(w)).max(0);
                }
            }
            redraw(ctx, hwnd);
            0
        }
        0x0190 => ctx
            .shared
            .borrow()
            .gui
            .window(hwnd)
            .map(|w| if lb_multi(w) { w.control.marked.len() as u32 } else { (w.control.selected >= 0) as u32 })?,
        0x0199 => ctx
            .shared
            .borrow()
            .gui
            .window(hwnd)
            .and_then(|w| w.control.items.get(wparam as usize).map(|(_, d, _)| *d))
            .unwrap_or(err),
        0x019A => {
            let mut shared = ctx.shared.borrow_mut();
            let w = shared.gui.window_mut(hwnd)?;
            match w.control.items.get_mut(wparam as usize) {
                Some(item) => {
                    item.1 = lparam;
                    0
                }
                None => err,
            }
        }
        // LB_GETITEMHEIGHT: a variable list's item's own (LB_ERR past
        // its items), #997.
        0x01A1 => ctx.shared.borrow().gui.window(hwnd).map(|w| if lb_variable(w) && wparam as usize >= w.control.items.len() { err } else { lb_row_height(w, wparam as i32) as u32 })?,
        // LB_GETITEMRECT: the item's row across the client area (#859:
        // 0 0 129 16 for the first of a list 129 wide inside its bar;
        // run 50364178613).
        0x0198 => {
            let rect = {
                let shared = ctx.shared.borrow();
                let w = shared.gui.window(hwnd)?;
                if wparam as usize >= w.control.items.len() {
                    return Some(err);
                }
                let top = lb_row_top(w, wparam as i32);
                Rect::new(0, top, client_size(w).0, top + lb_row_height(w, wparam as i32))
            };
            if lparam != 0 {
                let _ = gdi::write_rect(memory, lparam, rect);
            }
            1
        }
        // LB_SETITEMHEIGHT: (index, height); a fixed-height list's items
        // are all that high.
        0x01A0 => {
            let height = (lparam & 0xFFFF) as i32;
            if !(1..=255).contains(&height) {
                return Some(err);
            }
            if let Some(w) = ctx.shared.borrow_mut().gui.window_mut(hwnd) {
                // (A variable list's item alone, #997.)
                if lb_variable(w) {
                    let Some(row) = w.control.row_heights.get_mut(wparam as usize).filter(|_| (wparam as usize) < w.control.items.len()) else {
                        return Some(err);
                    };
                    *row = height;
                } else {
                    w.control.item_height = height;
                }
            }
            redraw(ctx, hwnd);
            0
        }
        // LB_ITEMFROMPOINT: the item under the point of the client area,
        // HIWORD 1 for a point outside it (taken as the nearest point
        // inside) or under the last item (#997, run 50504955567).
        0x01A9 => {
            let shared = ctx.shared.borrow();
            let w = shared.gui.window(hwnd)?;
            let (cw, ch) = client_size(w);
            let (x, y) = (lo(lparam), hi(lparam));
            let outside = x < 0 || y < 0 || x >= cw || y >= ch;
            let index = lb_item_from_point(w, y.clamp(0, (ch - 1).max(0)));
            if outside {
                (index as u32 & 0xFFFF) | 0x1_0000
            } else if index < 0 {
                ((w.control.items.len() as u32).wrapping_sub(1) & 0xFFFF) | 0x1_0000
            } else {
                index as u32
            }
        }
        0x018D => 0,
        _ => return None,
    })
}

/// Whether windows of class `name` are combo boxes (ComboBoxEx32 is one,
/// with the extended messages on top).
pub fn is_combo_class(name: &str) -> bool {
    name.eq_ignore_ascii_case("ComboBox") || name.eq_ignore_ascii_case("ComboBoxEx32")
}

/// COMBOBOXEXITEM: mask, iItem, pszText, cchTextMax, iImage,
/// iSelectedImage, iOverlay, iIndent, lParam.
const COMBOBOXEXITEM: crate::win32::x64::Layout = crate::win32::x64::Layout::new(&[
    crate::win32::x64::F::D,
    crate::win32::x64::F::P,
    crate::win32::x64::F::P,
    crate::win32::x64::F::D,
    crate::win32::x64::F::D,
    crate::win32::x64::F::D,
    crate::win32::x64::F::D,
    crate::win32::x64::F::D,
    crate::win32::x64::F::P,
]);
const CBEIF_TEXT: u32 = 0x1;
const CBEIF_LPARAM: u32 = 0x20;

/// Whether notifications sent to `parent` should be the UTF-16 kind: as
/// the program's window that gets them in the end wants (controls of the
/// system's own, a rebar say, pass them on to their parents).
pub fn notifies_wide(ctx: &ApiContext, parent: u32) -> bool {
    let mut hwnd = parent;
    for _ in 0..16 {
        let Some((proc_va, up)) = ctx.shared.borrow().gui.window(hwnd).map(|w| (w.wndproc, w.parent)) else {
            return false;
        };
        if !ctx.procs.contains_key(&proc_va) {
            return crate::win32::unicode::is_unicode_proc(ctx, proc_va);
        }
        hwnd = up;
    }
    false
}

/// Send CBEN_ENDEDITA/W (NMCBEENDEDIT: NMHDR, fChanged, iNewSelection,
/// szText[260], iWhy) to the parent, in its character set.
fn combo_ex_end_edit(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, why: u32) {
    let (parent, id) = match ctx.shared.borrow().gui.window(hwnd) {
        Some(w) if w.parent != 0 => (w.parent, w.id),
        _ => return,
    };
    let text = combo_text(ctx, hwnd);
    let wide = notifies_wide(ctx, parent);
    let x64 = memory.ptr_size() == 8;
    let header = crate::win32::x64::NMHDR.size(x64);
    let chars = 260u32;
    let size = header + 8 + chars * if wide { 2 } else { 1 } + 4;
    let block = user::scratch(ctx, size);
    if block == 0 {
        return;
    }
    let _ = memory.write_bytes(block, &vec![0u8; size as usize]);
    let nmhdr = crate::win32::x64::View::new(memory, &crate::win32::x64::NMHDR, block);
    let code = if wide { -806i32 } else { -805i32 } as u32;
    for (field, value) in [hwnd, id, code].into_iter().enumerate() {
        nmhdr.set(memory, field, value);
    }
    let _ = memory.write_u32(block + header, 1); // fChanged
    let _ = memory.write_u32(block + header + 4, u32::MAX); // iNewSelection: typed
    let mut text = text;
    text.truncate(chars as usize - 1);
    let at = block + header + 8;
    if wide {
        crate::win32::unicode::write_wide(memory, at, &crate::win32::unicode::ansi_to_wide(&text), true);
    } else {
        let _ = write_cstr(memory, at, &text);
    }
    let _ = memory.write_u32(at + chars * if wide { 2 } else { 1 }, why);
    send(ctx, memory, parent, 0x004E, id, block);
    user::free_scratch(ctx, block);
}

/// The extended combo box (`ComboBoxEx32`): a combo box (its own edit
/// field, which CBEM_GETEDITCONTROL hands out) taking COMBOBOXEXITEMs.
/// Item images are not drawn.
pub fn combo_ex_proc(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, msg: u32, wparam: u32, lparam: u32) -> u32 {
    ensure_combo_parts(ctx, memory, hwnd, msg);
    // (Its items are its list window's, #861.)
    let list = list_of(ctx, hwnd);
    let field = |memory: &mut dyn GuestMemory, index: usize| crate::win32::x64::View::new(memory, &COMBOBOXEXITEM, lparam).get32(memory, index);
    match msg {
        // CBEM_GETCOMBOCONTROL: the control itself; CBEM_GETEDITCONTROL:
        // its edit (#861).
        0x0406 => hwnd,
        0x0407 => edit_of(ctx, hwnd),
        // CBEM_INSERTITEMA/W: the text, at iItem (-1: the end).
        0x0401 | 0x040B => {
            let wide = msg == 0x040B;
            // (CBEM_INSERTITEMW's text whole, #677.)
            let units = if field(memory, 0) & CBEIF_TEXT != 0 {
                let va = field(memory, 2);
                if va < 0x10000 || va == u32::MAX {
                    Vec::new()
                } else if wide {
                    crate::win32::unicode::read_wstr(memory, va)
                } else {
                    crate::win32::unicode::ansi_to_wide(&read_cstr(memory, va))
                }
            } else {
                Vec::new()
            };
            let index = field(memory, 1) as i32;
            let data = if field(memory, 0) & CBEIF_LPARAM != 0 { field(memory, 8) } else { 0 };
            let (text, data, wide_text) = list_item(units, data);
            let at = {
                let mut shared = ctx.shared.borrow_mut();
                let Some(w) = shared.gui.window_mut(list) else { return u32::MAX };
                let at = if index < 0 { w.control.items.len() } else { (index as usize).min(w.control.items.len()) };
                w.control.items.insert(at, (text, data, wide_text));
                lb_insert_row(w, at, 0);
                at
            };
            redraw(ctx, hwnd);
            at as u32
        }
        // CBEM_GETITEMA/W: the text of iItem (-1: the edit field's).
        0x0404 | 0x040D => {
            let wide = msg == 0x040D;
            if field(memory, 0) & CBEIF_TEXT == 0 {
                return 1;
            }
            let index = field(memory, 1) as i32;
            // (UTF-16 whole for CBEM_GETITEMW, #677.)
            let units = if index < 0 {
                combo_field_text(ctx, memory, hwnd).1
            } else {
                ctx.shared
                    .borrow()
                    .gui
                    .window(list)
                    .and_then(|w| w.control.items.get(index as usize).map(item_units))
                    .unwrap_or_default()
            };
            let (va, capacity) = (field(memory, 2), field(memory, 3));
            if va != 0 && capacity > 0 {
                let mut units = units;
                units.truncate(capacity as usize - 1);
                if wide {
                    crate::win32::unicode::write_wide(memory, va, &units, true);
                } else {
                    let _ = write_cstr(memory, va, &crate::win32::unicode::ansi_per_unit(&units));
                }
            }
            1
        }
        // CBEM_SETITEMA/W, CBEM_SETIMAGELIST, CBEM_GETIMAGELIST,
        // CBEM_SETEXSTYLE/SETEXTENDEDSTYLE, CBEM_GETEXSTYLE,
        // CBEM_HASEDITCHANGED, CCM_SETUNICODEFORMAT, CCM_SETWINDOWTHEME:
        // accepted (nothing before).
        0x0405 | 0x040C => 1,
        0x0402 | 0x0403 | 0x0408 | 0x040E | 0x0409 | 0x040A | 0x2005 | 0x200B => 0,
        // CCM_GETUNICODEFORMAT
        0x2006 => 1,
        // Enter in the edit field ends editing: CBEN_ENDEDIT tells the
        // parent the text (7-Zip goes to the path typed).
        WM_KEYDOWN if wparam == 0x0D => {
            combo_ex_end_edit(ctx, memory, hwnd, 2); // CBENF_RETURN
            0
        }
        _ => combo_proc(ctx, memory, hwnd, msg, wparam, lparam),
    }
}

pub fn is_combo_window(w: &crate::win32::GuestWindow) -> bool {
    w.combo || is_combo_class(&w.class)
}

const LBS_MULTIPLESEL: u32 = 0x8;
const LBS_EXTENDEDSEL: u32 = 0x800;

/// A list box whose items are selected several at once
/// (LBS_MULTIPLESEL, LBS_EXTENDEDSEL): `control.marked` holds them.
/// A list box's caret item (LB_GETCARETINDEX): its selected item (a list
/// of several selected: the one it last moved to), else where the caret
/// was left (#939: LB_SETCURSEL -1 leaves it on the item that was
/// selected; LB_SETCARETINDEX moves it while nothing is selected).
fn lb_caret(w: &crate::win32::GuestWindow) -> i32 {
    if w.control.selected >= 0 {
        w.control.selected
    } else {
        w.control.caret_item.min(w.control.items.len() as i32 - 1).max(0)
    }
}

/// LB_SETCURSEL's work, also a list of several selected moving to an
/// item with the keys: `index` selected (-1: none; the caret stays where
/// the selection was) and scrolled to. LB_ERR for none or an item that
/// is not there.
fn lb_select(ctx: &ApiContext, hwnd: u32, index: i32) -> Option<u32> {
    {
        let mut shared = ctx.shared.borrow_mut();
        let w = shared.gui.window_mut(hwnd)?;
        if index >= w.control.items.len() as i32 {
            return Some(u32::MAX);
        }
        if index < 0 && w.control.selected >= 0 {
            w.control.caret_item = w.control.selected;
        }
        w.control.selected = index;
        if lb_multi(w) {
            w.control.marked = if index >= 0 { vec![index as usize] } else { Vec::new() };
        }
        let visible = lb_rows_shown(w);
        if index >= 0 && index < w.control.top {
            w.control.top = index;
        } else if index >= w.control.top + visible {
            w.control.top = index - visible + 1;
        }
    }
    redraw(ctx, hwnd);
    Some(if index < 0 { u32::MAX } else { index as u32 })
}

pub fn lb_multi(w: &crate::win32::GuestWindow) -> bool {
    !is_combo_window(w) && w.class.eq_ignore_ascii_case("ListBox") && w.style & (LBS_MULTIPLESEL | LBS_EXTENDEDSEL) != 0
}

/// Mark (or unmark) the items in `range` of a list of several selected.
fn mark_items(w: &mut crate::win32::GuestWindow, range: core::ops::Range<usize>, select: bool) {
    for item in range {
        let at = w.control.marked.iter().position(|&m| m == item);
        match (select, at) {
            (true, None) => w.control.marked.push(item),
            (false, Some(at)) => {
                w.control.marked.remove(at);
            }
            _ => {}
        }
    }
}

/// A click on item `index` of a list of several selected, with Ctrl
/// and Shift as `keys` (MK_*) say: LBS_MULTIPLESEL toggles it;
/// LBS_EXTENDEDSEL selects it alone, toggles it with Ctrl, or the items
/// from the anchor to it with Shift.
fn lb_multi_click(w: &mut crate::win32::GuestWindow, index: usize, keys: u32) {
    const MK_SHIFT: u32 = 0x4;
    const MK_CONTROL: u32 = 0x8;
    let anchor = w.control.anchor.min(w.control.items.len().saturating_sub(1));
    if w.style & LBS_EXTENDEDSEL != 0 && keys & MK_SHIFT != 0 {
        if keys & MK_CONTROL == 0 {
            w.control.marked.clear();
        }
        mark_items(w, anchor.min(index)..anchor.max(index) + 1, true);
    } else if w.style & LBS_EXTENDEDSEL != 0 && keys & MK_CONTROL == 0 {
        w.control.marked = vec![index];
        w.control.anchor = index;
    } else {
        let marked = w.control.marked.contains(&index);
        mark_items(w, index..index + 1, !marked);
        w.control.anchor = index;
    }
    w.control.selected = index as i32;
}

fn listbox_proc(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    hwnd: u32,
    msg: u32,
    wparam: u32,
    lparam: u32,
) -> u32 {
    let has_strings = window_style(ctx, hwnd) & 0x30 != 0x10 || window_style(ctx, hwnd) & 0x40 != 0;
    if let Some(result) = list_message(ctx, memory, hwnd, msg, wparam, lparam, has_strings) {
        // Items added, removed or made taller, or the list scrolled: the
        // scroll bar shows while they do not fit.
        if matches!(msg, 0x0180 | 0x0181 | 0x0182 | 0x0184 | 0x0186 | 0x0197 | 0x01A0) {
            fit_list_scroll_bar(ctx, memory, hwnd);
        }
        return result;
    }
    match msg {
        WM_CREATE => {
            // A new list has no selection (LB_GETCURSEL is LB_ERR), and
            // its scroll bar shows once its items need it.
            if let Some(w) = ctx.shared.borrow_mut().gui.window_mut(hwnd) {
                w.control.selected = -1;
                w.control.wants_vscroll = w.style & user::WS_VSCROLL != 0;
            }
            list_measure_rows(ctx, memory, hwnd);
            fit_list_scroll_bar(ctx, memory, hwnd);
            0
        }
        WM_PAINT => {
            let ps = user::scratch(ctx, 80);
            let hdc = user::begin_paint(ctx, memory, hwnd, ps);
            listbox_paint(ctx, memory, hwnd, hdc);
            user::end_paint(ctx, hwnd, hdc);
            user::free_scratch(ctx, ps);
            0
        }
        WM_ERASEBKGND => 1,
        // (A combo box's list never takes the activation, #861; nor
        // the wheel, which its combo hands it while it is dropped, #941.)
        user::WM_MOUSEACTIVATE if combo_of(ctx, hwnd) != 0 => 3, // MA_NOACTIVATE
        0x020A if combo_of(ctx, hwnd) != 0 => 0,
        // What Windows' combo sends its list (#861, runs 50367855888 and
        // 50479193008). 0x01AE: follow the pointer, which the list
        // captures (wParam: its button is down). 0x01AF: stop; a drop
        // that was cancelled (wParam 0) has the selection it dropped
        // with again: LB_SETCURSEL 2 sent to a dropped list, or the
        // pointer over another item, then CB_SHOWDROPDOWN FALSE, leaves
        // CB_GETCURSEL what it was.
        LBCB_STARTTRACK if combo_of(ctx, hwnd) != 0 => {
            let mut shared = ctx.shared.borrow_mut();
            shared.gui.capture = hwnd;
            if let Some(w) = shared.gui.window_mut(hwnd) {
                w.control.pressed = wparam != 0;
            }
            0
        }
        LBCB_ENDTRACK if combo_of(ctx, hwnd) != 0 => {
            {
                let mut shared = ctx.shared.borrow_mut();
                let Some(w) = shared.gui.window_mut(hwnd) else { return 0 };
                w.control.pressed = false;
                if std::mem::take(&mut w.control.dropped) && wparam == 0 {
                    w.control.selected = w.control.drop_selected;
                }
            }
            redraw(ctx, hwnd);
            0
        }
        user::WM_MOUSEMOVE | WM_LBUTTONDOWN | WM_LBUTTONDBLCLK | user::WM_LBUTTONUP if combo_dropped(ctx, combo_of(ctx, hwnd)) => {
            combo_list_tracks(ctx, memory, hwnd, combo_of(ctx, hwnd), msg, lparam)
        }
        // The capture taken from a dropped list: it tells the combo
        // (LBN_SELCANCEL), which closes it with its item chosen.
        user::WM_CAPTURECHANGED if combo_dropped(ctx, combo_of(ctx, hwnd)) => {
            let combo = combo_of(ctx, hwnd);
            if ctx.shared.borrow().gui.capture != hwnd {
                send(ctx, memory, combo, WM_COMMAND, make_long(COMBO_LIST_ID as i32, LBN_SELCANCEL as i32), hwnd);
            }
            0
        }
        WM_LBUTTONDOWN | WM_LBUTTONDBLCLK => {
            // (A combo box's list leaves the focus with the combo box:
            // its edit, when it has one, #861.)
            let takes = match combo_of(ctx, hwnd) {
                0 => hwnd,
                combo => match edit_of(ctx, combo) {
                    0 => combo,
                    edit => edit,
                },
            };
            if ctx.shared.borrow().gui.focus_hwnd != takes {
                set_focus(ctx, memory, takes);
            }
            let index = {
                let shared = ctx.shared.borrow();
                let w = shared.gui.window(hwnd);
                w.map(|w| lb_item_from_point(w, hi(lparam))).unwrap_or(-1)
            };
            let count = ctx
                .shared
                .borrow()
                .gui
                .window(hwnd)
                .map(|w| w.control.items.len() as i32)
                .unwrap_or(0);
            if index >= 0 && index < count {
                let multi = {
                    let mut shared = ctx.shared.borrow_mut();
                    match shared.gui.window_mut(hwnd).filter(|w| lb_multi(w)) {
                        Some(w) => {
                            lb_multi_click(w, index as usize, wparam);
                            true
                        }
                        None => false,
                    }
                };
                if multi {
                    redraw(ctx, hwnd);
                } else {
                    list_message(ctx, memory, hwnd, 0x0186, index as u32, 0, true);
                }
                if window_style(ctx, hwnd) & 0x1 != 0 {
                    notify_parent(ctx, memory, hwnd, LBN_SELCHANGE);
                    if msg == WM_LBUTTONDBLCLK {
                        notify_parent(ctx, memory, hwnd, LBN_DBLCLK);
                    }
                }
            }
            0
        }
        WM_KEYDOWN => {
            let (selected, count) = ctx
                .shared
                .borrow()
                .gui
                .window(hwnd)
                .map(|w| (w.control.selected, w.control.items.len() as i32))
                .unwrap_or((-1, 0));
            let next = match wparam {
                0x26 => (selected - 1).max(0),
                0x28 => (selected + 1).min(count - 1),
                0x24 => 0,
                0x23 => count - 1,
                _ => return 0,
            };
            if next != selected && next >= 0 {
                lb_select(ctx, hwnd, next);
                if window_style(ctx, hwnd) & 0x1 != 0 {
                    notify_parent(ctx, memory, hwnd, LBN_SELCHANGE);
                }
            }
            0
        }
        WM_SETFOCUS | WM_KILLFOCUS => {
            redraw(ctx, hwnd);
            0
        }
        WM_GETDLGCODE => 0x1 | 0x80,
        _ => def_window_proc(ctx, memory, hwnd, msg, wparam, lparam),
    }
}

// ── Progress bar ─────────────────────────────────────────────────────────

/// A progress bar's range and position (minimum, maximum, position, step),
/// kept in its window's extra bytes.
fn progress_state(ctx: &ApiContext, hwnd: u32) -> [i32; 4] {
    let shared = ctx.shared.borrow();
    let extra = shared.gui.window(hwnd).map(|w| w.extra.clone()).unwrap_or_default();
    let field = |i: usize| extra.get(i * 4..i * 4 + 4).map_or(0, |b| i32::from_le_bytes(b.try_into().unwrap()));
    let state = [field(0), field(1), field(2), field(3)];
    // A new bar: 0 to 100, steps of 10.
    if state == [0; 4] { [0, 100, 0, 10] } else { state }
}

fn set_progress_state(ctx: &ApiContext, hwnd: u32, state: [i32; 4]) {
    if let Some(w) = ctx.shared.borrow_mut().gui.window_mut(hwnd) {
        w.extra.resize(16.max(w.extra.len()), 0);
        for (i, value) in state.iter().enumerate() {
            w.extra[i * 4..i * 4 + 4].copy_from_slice(&value.to_le_bytes());
        }
    }
    redraw(ctx, hwnd);
}

const PBS_VERTICAL: u32 = 0x04;

/// A progress bar's PBM_SETSTATE state: PBST_NORMAL (1), PBST_ERROR (2),
/// PBST_PAUSED (3).
fn progress_bar_state(ctx: &ApiContext, hwnd: u32) -> u32 {
    let shared = ctx.shared.borrow();
    let state = shared.gui.window(hwnd).and_then(|w| w.extra.get(16..20).map(|b| u32::from_le_bytes(b.try_into().unwrap()))).unwrap_or(0);
    if (1..=3).contains(&state) { state } else { 1 }
}

/// The filled part of a themed progress bar's content rectangle `inner`
/// for `pos` in `min..max`: from the left, or from the bottom when
/// vertical.
pub fn progress_fill(inner: Rect, vertical: bool, (min, max, pos): (i32, i32, i32)) -> Rect {
    let span = (max - min).max(1) as i64;
    let done = (pos - min).clamp(0, (max - min).max(0)) as i64;
    if vertical {
        let filled = (done * inner.height().max(0) as i64 / span) as i32;
        Rect::new(inner.left, inner.bottom - filled, inner.right, inner.bottom)
    } else {
        let filled = (done * inner.width().max(0) as i64 / span) as i32;
        Rect::new(inner.left, inner.top, inner.left + filled, inner.bottom)
    }
}

/// The progress bar (`msctls_progress32`): a range, a position in it, drawn
/// as the filled part of a sunken bar.
pub fn progress_proc(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, msg: u32, wparam: u32, lparam: u32) -> u32 {
    let [min, max, pos, step] = progress_state(ctx, hwnd);
    let clamp = |value: i32| value.clamp(min.min(max), max.max(min));
    match msg {
        // PBM_SETRANGE (16-bit bounds), PBM_SETRANGE32: the old range.
        0x0401 | 0x0406 => {
            let (low, high) = if msg == 0x0401 { ((lparam & 0xFFFF) as i16 as i32, (lparam >> 16) as i16 as i32) } else { (wparam as i32, lparam as i32) };
            set_progress_state(ctx, hwnd, [low, high, pos.clamp(low.min(high), high.max(low)), step]);
            (min as u32 & 0xFFFF) | (max as u32) << 16
        }
        // PBM_SETPOS, PBM_DELTAPOS, PBM_STEPIT: the old position.
        0x0402 | 0x0403 | 0x0405 => {
            let new = match msg {
                0x0402 => wparam as i32,
                0x0403 => pos + wparam as i32,
                _ => {
                    let next = pos + step;
                    if next > max { min + (next - max) } else { next }
                }
            };
            set_progress_state(ctx, hwnd, [min, max, clamp(new), step]);
            pos as u32
        }
        // PBM_SETSTEP: the old step.
        0x0404 => {
            set_progress_state(ctx, hwnd, [min, max, pos, wparam as i32]);
            step as u32
        }
        // PBM_GETRANGE(low wanted?, PBRANGE*), PBM_GETPOS
        0x0407 => {
            if lparam != 0 {
                let _ = memory.write_u32(lparam, min as u32);
                let _ = memory.write_u32(lparam + 4, max as u32);
            }
            (if wparam != 0 { min } else { max }) as u32
        }
        0x0408 => pos as u32,
        // PBM_SETBARCOLOR, PBM_SETBKCOLOR, PBM_SETMARQUEE: accepted (the
        // bar keeps the system's colours).
        0x0409 | 0x2001 | 0x040A => 0,
        // PBM_SETSTATE (normal, error, paused: the old state), PBM_GETSTATE.
        0x0410 => {
            let old = progress_bar_state(ctx, hwnd);
            if (1..=3).contains(&wparam) {
                if let Some(w) = ctx.shared.borrow_mut().gui.window_mut(hwnd) {
                    w.extra.resize(20.max(w.extra.len()), 0);
                    w.extra[16..20].copy_from_slice(&wparam.to_le_bytes());
                }
                redraw(ctx, hwnd);
            }
            old
        }
        0x0411 => progress_bar_state(ctx, hwnd),
        WM_PAINT => {
            let ps = user::scratch(ctx, 80);
            let hdc = user::begin_paint(ctx, memory, hwnd, ps);
            let window = ctx.shared.borrow().gui.window(hwnd).cloned();
            if let (Some(window), true) = (&window, crate::win32::uxtheme::draws_themed(ctx, hwnd)) {
                // In a themed program the theme's bar (PP_BAR, PP_BARVERT
                // for PBS_VERTICAL) and, inside its content margins, the
                // filled part (PP_FILL, PP_FILLVERT from the bottom) in its
                // state: normal, error, paused (#488).
                let (width, height) = client_size(window);
                let vertical = window.style & PBS_VERTICAL != 0;
                let state = progress_bar_state(ctx, hwnd) as i32;
                with_client(ctx, hwnd, |p| {
                    use crate::win32::uxtheme::{draw, look::Class};
                    let bar = Rect::new(0, 0, width, height);
                    draw::part(p, Class::Progress, if vertical { 2 } else { 1 }, 1, bar);
                    let inner = crate::win32::uxtheme::content_rect(Class::Progress, if vertical { 2 } else { 1 }, 1, bar);
                    let fill = progress_fill(inner, vertical, (min, max, pos));
                    if fill.width() > 0 && fill.height() > 0 {
                        draw::part(p, Class::Progress, if vertical { 6 } else { 5 }, state, fill);
                    }
                });
            } else if let Some(window) = window {
                let (width, height) = client_size(&window);
                let span = (max - min).max(1) as i64;
                let filled = ((pos - min).max(0) as i64 * (width - 4).max(0) as i64 / span) as i32;
                with_client(ctx, hwnd, |p| {
                    let bar = Rect::new(0, 0, width, height);
                    p.fill(bar, sys_color(15));
                    p.sunken(bar);
                    // Blocks, as Windows draws them.
                    let block = ((height - 4) * 2 / 3).max(4);
                    let mut x = 2;
                    while x < 2 + filled {
                        let right = (x + block).min(2 + filled);
                        p.fill(Rect::new(x, 2, right, height - 2), sys_color(13));
                        x += block + 2;
                    }
                });
            }
            user::end_paint(ctx, hwnd, hdc);
            user::free_scratch(ctx, ps);
            0
        }
        WM_ERASEBKGND => 1,
        _ => user::def_window_proc(ctx, memory, hwnd, msg, wparam, lparam),
    }
}

// ── Combo box ────────────────────────────────────────────────────────────

/// A font's cell height (tmHeight): a TrueType font's, else its raster
/// face's.
fn font_cell_height(shared: &crate::win32::SharedState, font: u32) -> i32 {
    crate::win32::ttfont::handle_font(shared, font).map_or_else(|| shared.gdi.font(font).face().height, |truetype| truetype.text_metrics().height)
}

/// The frame round a combo box's field: its window is the field and
/// three pixels above and below (2 x SM_CYFIXEDFRAME, as WinForms'
/// `GetComboHeight` adds it up after user32).
const COMBO_FIELD_FRAME: i32 = 6;

/// A combo box's field height (CB_GETITEMHEIGHT -1): the one
/// CB_SETITEMHEIGHT -1 set, else its font's cell and two pixels, as
/// Windows makes it (#569): 15 for MS Sans Serif or Tahoma 8 (a 21-pixel
/// combo), 17 for Segoe UI 9, 18 for the System font a combo never sent
/// WM_SETFONT draws in. `hwnd` 0 or a window not made yet: the System
/// font's.
pub fn combo_field_height(ctx: &ApiContext, hwnd: u32) -> i32 {
    let shared = ctx.shared.borrow();
    match shared.gui.window(hwnd).map(|w| w.control.field_height) {
        Some(set) if set > 0 => set,
        _ => font_cell_height(&shared, control_font(&shared, hwnd)) + 2,
    }
}

/// A drop-down combo box's closed height: its field and frame (#569).
pub fn combo_closed_height(ctx: &ApiContext, hwnd: u32) -> i32 {
    combo_field_height(ctx, hwnd) + COMBO_FIELD_FRAME
}

/// A drop-down combo box closes to its field again: after its font or
/// field height changed, as Windows' combo resizes itself then.
fn fit_combo_to_field(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32) {
    let Some((width, height, style)) = ctx.shared.borrow().gui.window(hwnd).map(|w| (w.width, w.height, w.style)) else { return };
    if style & 3 >= 2 && height != combo_closed_height(ctx, hwnd) {
        // SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE: the new height comes
        // from the combo's own (`closed_combo_height`). Its list's room
        // stays what it was last sized with (#861).
        let room = ctx.shared.borrow().gui.window(hwnd).map_or(0, |w| w.control.drop_height);
        user::set_window_pos(ctx, memory, hwnd, 0, 0, 0, width, height, 0x2 | 0x4 | 0x10);
        if let Some(w) = ctx.shared.borrow_mut().gui.window_mut(hwnd) {
            w.control.drop_height = room;
        }
    }
}

const COMBO_LIST_ID: u32 = 1000;
const COMBO_EDIT_ID: u32 = 1001;
const ES_AUTOHSCROLL: u32 = 0x80;
const ES_NOHIDESEL: u32 = 0x100;
/// (The edit of a combo box: Windows' has it, 0x200.)
const ES_COMBOBOX: u32 = 0x200;
const CBS_AUTOHSCROLL: u32 = 0x40;
const CBN_SETFOCUS: u32 = 3;
const CBN_KILLFOCUS: u32 = 4;
const CBN_EDITUPDATE: u32 = 6;
const CBN_SELENDCANCEL: u32 = 10;
/// What Windows' combo sends its list as the list starts and stops
/// following the pointer (0x01AE, 0x01AF: no names in its headers).
const LBCB_STARTTRACK: u32 = 0x01AE;
const LBCB_ENDTRACK: u32 = 0x01AF;
const LBS_NOTIFY: u32 = 0x1;
const LBS_SORT: u32 = 0x2;
const LBS_HASSTRINGS: u32 = 0x40;
const LBS_COMBOBOX: u32 = 0x8000;
const CBS_SIMPLE: u32 = 1;
const CBS_NOINTEGRALHEIGHT: u32 = 0x400;
const LBS_NOINTEGRALHEIGHT: u32 = 0x100;
const LBN_SELCANCEL: u32 = 3;
const CBS_SORT: u32 = 0x100;
const CBS_HASSTRINGS: u32 = 0x200;
const CBN_DBLCLK: u32 = 2;

/// The combo box a ComboLBox or an Edit belongs to (0: a window of its
/// own), #861.
fn combo_of(ctx: &ApiContext, hwnd: u32) -> u32 {
    ctx.shared.borrow().gui.window(hwnd).map_or(0, |w| w.control.combo_of)
}

/// The window that holds `hwnd`'s items and selection: a combo box's
/// list window (#861), a list box itself.
pub fn list_of(ctx: &ApiContext, hwnd: u32) -> u32 {
    ctx.shared.borrow().gui.window(hwnd).map_or(hwnd, |w| if w.control.combo_list != 0 { w.control.combo_list } else { hwnd })
}

/// A combo box's edit control (0: none, a CBS_DROPDOWNLIST's field is
/// its own), #861.
fn edit_of(ctx: &ApiContext, hwnd: u32) -> u32 {
    ctx.shared.borrow().gui.window(hwnd).map_or(0, |w| w.control.combo_edit)
}

/// Whether a combo box's list is dropped (CB_GETDROPPEDSTATE).
fn combo_dropped(ctx: &ApiContext, hwnd: u32) -> bool {
    hwnd != 0 && ctx.shared.borrow().gui.window(hwnd).is_some_and(|w| w.control.dropped)
}

/// The combo box's own procedure for `hwnd`: what its edit calls with
/// the combo's keys.
fn combo_own_proc(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, msg: u32, wparam: u32, lparam: u32) -> u32 {
    if ctx.shared.borrow().gui.window(hwnd).is_some_and(|w| w.class.eq_ignore_ascii_case("ComboBoxEx32")) {
        combo_ex_proc(ctx, memory, hwnd, msg, wparam, lparam)
    } else {
        combo_proc(ctx, memory, hwnd, msg, wparam, lparam)
    }
}

/// A message with the text `units` as its lParam to a combo box's list
/// or edit (WM_SETTEXT, LB_FINDSTRING), whole (#677).
fn part_send_text(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, msg: u32, wparam: u32, units: &[u16]) -> u32 {
    let ansi = crate::win32::unicode::ansi_per_unit(units);
    let buffer = user::scratch(ctx, ansi.len() as u32 + 1);
    if buffer == 0 {
        return 0;
    }
    let _ = write_cstr(memory, buffer, &ansi);
    let result = crate::win32::unicode::with_text(ctx, &ansi, units, || part_send(ctx, memory, hwnd, msg, wparam, buffer));
    user::free_scratch(ctx, buffer);
    result
}

/// The text of a combo box's field: its edit's (asked with WM_GETTEXT,
/// as Windows' combo asks), a CBS_DROPDOWNLIST's own.
fn combo_field_text(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32) -> (Vec<u8>, Vec<u16>) {
    let edit = edit_of(ctx, hwnd);
    if edit == 0 {
        return ctx.shared.borrow().gui.window(hwnd).map(|w| (w.text.clone(), edit_units(w))).unwrap_or_default();
    }
    let length = part_send(ctx, memory, edit, WM_GETTEXTLENGTH, 0, 0);
    let buffer = user::scratch(ctx, length + 1);
    if buffer != 0 {
        part_send(ctx, memory, edit, WM_GETTEXT, length + 1, buffer);
        user::free_scratch(ctx, buffer);
    }
    ctx.shared.borrow().gui.window(edit).map(|w| (w.text.clone(), edit_units(w))).unwrap_or_default()
}

/// The text of a combo box's field as it stands (no message sent).
pub fn combo_text(ctx: &ApiContext, hwnd: u32) -> Vec<u8> {
    let shared = ctx.shared.borrow();
    let Some(w) = shared.gui.window(hwnd) else { return Vec::new() };
    match shared.gui.window(w.control.combo_edit) {
        Some(edit) if w.control.combo_edit != 0 => edit.text.clone(),
        _ => w.text.clone(),
    }
}

/// Where a combo box's edit is in it, as Windows puts it (#861, the
/// MIRROR guest's "combo boxes", run 50367855888): 3,3 to 130,21 of a
/// drop-down combo 150 x 24 (left of the button), to 147,21 of a
/// CBS_SIMPLE one; 3,3 to 100,28 of one 120 wide in Arial -20 (31 high).
fn combo_edit_rect(ctx: &ApiContext, hwnd: u32) -> Option<Rect> {
    let (style, width) = ctx.shared.borrow().gui.window(hwnd).map(|w| (w.style, w.width))?;
    let closed = combo_closed_height(ctx, hwnd);
    let button = if style & 3 == CBS_SIMPLE { 0 } else { user::SCROLL_SIZE };
    Some(Rect::new(3, 3, (width - 3 - button).max(3), (closed - 3).max(3)))
}

/// A message to a combo box's list or edit, sent (so a program that
/// subclassed it sees it, as on Windows, #861). (A window with no
/// procedure, of a test with no window classes: its control's own.)
fn part_send(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, msg: u32, wparam: u32, lparam: u32) -> u32 {
    let Some((proc_va, edit)) = ctx.shared.borrow().gui.window(hwnd).map(|w| (w.wndproc, w.class.eq_ignore_ascii_case("Edit"))) else { return 0 };
    if proc_va != 0 {
        send(ctx, memory, hwnd, msg, wparam, lparam)
    } else if edit {
        edit_proc(ctx, memory, hwnd, msg, wparam, lparam)
    } else {
        listbox_proc(ctx, memory, hwnd, msg, wparam, lparam)
    }
}

/// Make a combo box's list or edit: a window of its class, as
/// CreateWindowEx makes it. (With no such class, in a test without the
/// window classes: the window alone, its procedure the control's.)
fn make_part(ctx: &ApiContext, memory: &mut dyn GuestMemory, combo: u32, params: CreateParams, proc_name: &str) -> u32 {
    let registered = ctx.shared.borrow().gui.classes.iter().any(|c| c.name.eq_ignore_ascii_case(&params.class) && c.wndproc != 0);
    let hwnd = if registered {
        user::create_window(ctx, memory, params)
    } else {
        let child = params.style & WS_CHILD != 0;
        let hwnd = {
            let mut shared = ctx.shared.borrow_mut();
            let owner = if child { 0 } else { shared.gui.top_level_for(params.parent).unwrap_or(0) };
            let hwnd = shared.new_hwnd();
            let window = crate::win32::GuestWindow {
                hwnd,
                thread: memory.current_thread(),
                class: params.class.clone(),
                style: params.style & !WS_VISIBLE,
                ex_style: params.ex_style,
                visible: params.style & WS_VISIBLE != 0,
                parent: if child { params.parent } else { 0 },
                owner,
                id: if child { params.menu } else { 0 },
                x: params.x,
                y: params.y,
                width: params.width,
                height: params.height,
                wndproc: ctx.builtin_proc(proc_name),
                wide_created: params.wide,
                ..Default::default()
            };
            shared.gui.windows.push(window);
            if !child {
                user::ensure_surface(&mut shared, hwnd);
            }
            hwnd
        };
        part_send(ctx, memory, hwnd, WM_CREATE, 0, 0);
        hwnd
    };
    let mut shared = ctx.shared.borrow_mut();
    // (The combo's thread has its parts: the pointer a dropped list
    // captures is that thread's.)
    let thread = shared.gui.window(combo).map_or(0, |w| w.thread);
    if let Some(w) = shared.gui.window_mut(hwnd) {
        w.control.combo_of = combo;
        if thread != 0 {
            w.thread = thread;
        }
    }
    hwnd
}

/// The rows of `item_height` a combo box's list holds in `room` pixels
/// with its `frame` (both edges).
fn combo_list_rows(room: i32, frame: i32, item_height: i32) -> i32 {
    ((room - frame) / item_height.max(1)).max(0)
}

/// Where a combo box's list window is while it is not dropped, in its
/// parent's coordinates (a CBS_SIMPLE combo's client area, else the
/// screen), as Windows keeps it (#861, the MIRROR guest's "combo boxes",
/// run 50367855888, for a combo made 150 x 120 in the System font): a
/// CBS_SIMPLE one's under the field, 0,24 to 150,108, whole rows in its
/// client edge; a drop-down's at 0,24 of the screen, hidden, 150 x 82,
/// whole rows in its border. The room is what the combo was made or last
/// sized with past its field (`drop_height`): 120 x 100 gives 120 x 66,
/// and 71 (three rows of 23) once the font is Arial -20.
fn combo_list_rect(ctx: &ApiContext, hwnd: u32) -> Option<Rect> {
    let (style, width, room) = ctx.shared.borrow().gui.window(hwnd).map(|w| (w.style, w.width, w.control.drop_height))?;
    let closed = combo_closed_height(ctx, hwnd);
    let item_height = combo_list_item_height(ctx, hwnd);
    let frame = if style & 3 == CBS_SIMPLE { 4 } else { 2 };
    let rows = combo_list_rows(room, frame, item_height);
    Some(Rect::sized(0, closed, width, if rows > 0 { rows * item_height + frame } else { 0 }))
}

/// A combo box's list window follows its font: the rows are as high as
/// `combo_list_item_height` says.
fn sync_combo_list_font(ctx: &ApiContext, hwnd: u32) {
    let list = list_of(ctx, hwnd);
    if list == hwnd {
        return;
    }
    let height = combo_list_item_height(ctx, hwnd);
    let font = ctx.shared.borrow().gui.window(hwnd).map_or(0, |w| w.font);
    if let Some(w) = ctx.shared.borrow_mut().gui.window_mut(list) {
        w.font = font;
        w.control.item_height = height;
    }
}

/// Put a combo box's list window where `combo_list_rect` says (a
/// dropped list stays).
fn place_combo_list(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32) {
    let list = list_of(ctx, hwnd);
    let dropped = ctx.shared.borrow().gui.window(hwnd).is_some_and(|w| w.control.dropped);
    if list == hwnd || dropped {
        return;
    }
    if let Some(rect) = combo_list_rect(ctx, hwnd) {
        // SWP_NOZORDER | SWP_NOACTIVATE
        user::set_window_pos(ctx, memory, list, 0, rect.left, rect.top, rect.width(), rect.height(), 0x4 | 0x10);
    }
}

/// Put a combo box's edit where `combo_edit_rect` says.
fn place_combo_edit(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32) {
    let edit = edit_of(ctx, hwnd);
    if let (true, Some(rect)) = (edit != 0, combo_edit_rect(ctx, hwnd)) {
        user::set_window_pos(ctx, memory, edit, 0, rect.left, rect.top, rect.width(), rect.height(), 0x4 | 0x10);
    }
}

/// A combo box's windows, made with its first message (#861): its list
/// (class ComboLBox, id 1000), which holds its items and selection. As
/// Windows makes it (the MIRROR guest's "combo boxes", run 50367855888):
/// LBS_COMBOBOX | LBS_NOTIFY | LBS_HASSTRINGS (8041), LBS_SORT (8043)
/// for CBS_SORT; a CBS_SIMPLE combo's a visible child with a client edge
/// (style 54008041, ex style 200), a drop-down's a hidden window of the
/// desktop's with a border (4x808041, ex style WS_EX_TOOLWINDOW), which
/// here is a popup owned by the combo's window (WS_POPUP for Windows'
/// WS_CHILD of the desktop), reported as Windows' (user::desktop_child,
/// #995).
fn ensure_combo_parts(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, msg: u32) {
    if matches!(msg, user::WM_DESTROY | user::WM_NCDESTROY) {
        return;
    }
    let (style, wide) = {
        let mut shared = ctx.shared.borrow_mut();
        let Some(w) = shared.gui.window_mut(hwnd) else { return };
        // A window the combo's procedure runs for is a combo box,
        // whatever its class: WinForms' `WindowsForms10.COMBOBOX.app...`
        // has a managed procedure that passes on to this one through
        // CallWindowProc (#557, #558).
        w.combo = true;
        if w.control.combo_parts {
            return;
        }
        w.control.combo_parts = true;
        (w.style, w.wide_created)
    };
    let simple = style & 3 == CBS_SIMPLE;
    let closed = combo_closed_height(ctx, hwnd);
    if simple {
        if let Some(w) = ctx.shared.borrow_mut().gui.window_mut(hwnd) {
            w.control.drop_height = (w.height - closed).max(0);
        }
    }
    let strings = style & 0x30 == 0 || style & CBS_HASSTRINGS != 0;
    let list_style = LBS_COMBOBOX | LBS_NOTIFY | style & 0x30 | if strings { LBS_HASSTRINGS } else { 0 } | if style & CBS_SORT != 0 { LBS_SORT } else { 0 } | if style & CBS_NOINTEGRALHEIGHT != 0 && !simple { LBS_NOINTEGRALHEIGHT } else { 0 };
    let rect = combo_list_rect(ctx, hwnd).unwrap_or_default();
    let params = CreateParams {
        class: "ComboLBox".into(),
        style: list_style | user::WS_CLIPSIBLINGS | if simple { WS_CHILD | WS_VISIBLE } else { WS_POPUP | user::WS_BORDER },
        ex_style: if simple { user::WS_EX_CLIENTEDGE } else { user::WS_EX_TOOLWINDOW },
        x: rect.left,
        y: rect.top,
        width: rect.width(),
        height: rect.height(),
        parent: hwnd,
        menu: if simple { COMBO_LIST_ID } else { 0 },
        wide,
        ..Default::default()
    };
    let list = make_part(ctx, memory, hwnd, params, "OTW_ListBoxProc");
    {
        let mut shared = ctx.shared.borrow_mut();
        if let Some(w) = shared.gui.window_mut(list) {
            w.id = COMBO_LIST_ID;
            w.control.selected = -1;
            // (The combo's WS_VSCROLL is its list's, shown once its
            // items do not fit.)
            w.control.wants_vscroll = style & user::WS_VSCROLL != 0;
        }
        if let Some(w) = shared.gui.window_mut(hwnd) {
            w.control.combo_list = list;
        }
    }
    // Its edit (CBS_SIMPLE, CBS_DROPDOWN), made after its list
    // (a CBS_SIMPLE combo's list is destroyed before its edit, so behind
    // it): class Edit, id
    // 1001, ES_NOHIDESEL and Windows' 0x200 (style 50000300; 50000380
    // with CBS_AUTOHSCROLL), in the combo's font.
    if matches!(style & 3, 1 | 2) {
        let rect = combo_edit_rect(ctx, hwnd).unwrap_or_default();
        let params = CreateParams {
            class: "Edit".into(),
            style: WS_CHILD | WS_VISIBLE | ES_NOHIDESEL | ES_COMBOBOX | if style & CBS_AUTOHSCROLL != 0 { ES_AUTOHSCROLL } else { 0 },
            x: rect.left,
            y: rect.top,
            width: rect.width(),
            height: rect.height(),
            parent: hwnd,
            menu: COMBO_EDIT_ID,
            wide,
            ..Default::default()
        };
        let edit = make_part(ctx, memory, hwnd, params, "OTW_EditProc");
        let mut shared = ctx.shared.borrow_mut();
        let (font, disabled) = shared.gui.window(hwnd).map_or((0, false), |w| (w.font, w.disabled));
        if let Some(w) = shared.gui.window_mut(edit) {
            (w.font, w.disabled) = (font, disabled);
        }
        if let Some(w) = shared.gui.window_mut(hwnd) {
            w.control.combo_edit = edit;
        }
    }
    sync_combo_list_font(ctx, hwnd);
    // An owner-drawn combo asks its parent how high its field is, and
    // a fixed one how high its rows are (#941).
    if style & (CBS_OWNERDRAWFIXED | CBS_OWNERDRAWVARIABLE) != 0 {
        let field = combo_measure(ctx, memory, hwnd, -1, combo_field_height(ctx, hwnd), 0);
        if field > 0 && field != combo_field_height(ctx, hwnd) {
            if let Some(w) = ctx.shared.borrow_mut().gui.window_mut(hwnd) {
                w.control.field_height = field;
            }
            fit_combo_to_field(ctx, memory, hwnd);
        }
        if style & CBS_OWNERDRAWFIXED != 0 {
            let rows = combo_measure(ctx, memory, hwnd, 0, combo_list_item_height(ctx, hwnd), 0);
            set_combo_rows(ctx, memory, hwnd, rows);
        }
    }
}

const CBS_OWNERDRAWFIXED: u32 = 0x10;
const CBS_OWNERDRAWVARIABLE: u32 = 0x20;

/// WM_MEASUREITEM to an owner-drawn combo box's parent, as Windows asks
/// it (#941: scripts/windows-oracle/combo861.c, run 50479193008, and
/// user940.c, run 50496517569): CtlType ODT_COMBOBOX, the combo's id,
/// `item` (-1: its field, as it is made; a fixed one's rows then, item
/// 0 here, whatever Windows leaves there; a variable one's each item as
/// it is added) and the height it would have (its field: the font's
/// cell and 2, 18 in the System font; its rows: the font's cell, 16).
/// The height the parent leaves.
fn combo_measure(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, item: i32, height: i32, data: u32) -> i32 {
    let Some((parent, id, width)) = ctx.shared.borrow().gui.window(hwnd).map(|w| (w.parent, w.id, w.width)) else { return height };
    let at = user::scratch(ctx, 32);
    if at == 0 || parent == 0 {
        user::free_scratch(ctx, at);
        return height;
    }
    let view = crate::win32::x64::View::new(memory, &crate::win32::x64::MEASUREITEMSTRUCT, at);
    for (index, value) in [3, id, item as u32, width as u32, height as u32, data].into_iter().enumerate() {
        view.set(memory, index, value);
    }
    send(ctx, memory, parent, WM_MEASUREITEM, id, at);
    let answered = view.get32(memory, 4) as i32;
    user::free_scratch(ctx, at);
    answered
}

const WM_MEASUREITEM: u32 = 0x002C;

/// A combo box's rows `height` high from now on (CB_SETITEMHEIGHT 0,
/// WM_MEASUREITEM's answer); nothing for none.
fn set_combo_rows(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, height: i32) {
    if !(1..32768).contains(&height) {
        return;
    }
    if let Some(w) = ctx.shared.borrow_mut().gui.window_mut(hwnd) {
        w.control.row_height = height;
    }
    sync_combo_list_font(ctx, hwnd);
    place_combo_list(ctx, memory, hwnd);
}

/// A combo box's kind: CBS_SIMPLE, CBS_DROPDOWN or CBS_DROPDOWNLIST.
fn style_kind(ctx: &ApiContext, hwnd: u32) -> u32 {
    window_style(ctx, hwnd) & 3
}

/// The text of a combo box's selected item (empty: none), whole (#677).
fn combo_selected_units(ctx: &ApiContext, hwnd: u32) -> Vec<u16> {
    let list = list_of(ctx, hwnd);
    let shared = ctx.shared.borrow();
    shared.gui.window(list).and_then(|w| usize::try_from(w.control.selected).ok().and_then(|at| w.control.items.get(at)).map(item_units)).unwrap_or_default()
}

/// The combo box's field shows its selected item (whole, #677).
fn combo_show_selected(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32) {
    let units = combo_selected_units(ctx, hwnd);
    match edit_of(ctx, hwnd) {
        0 => {
            if let Some(w) = ctx.shared.borrow_mut().gui.window_mut(hwnd) {
                set_edit_units(w, units);
            }
        }
        // (WM_SETTEXT to the edit, as Windows' combo sends it.)
        edit => {
            part_send_text(ctx, memory, edit, WM_SETTEXT, 0, &units);
        }
    }
    redraw(ctx, hwnd);
}

/// The combo's list follows its edit's text, typed in (CBN_EDITCHANGE)
/// or as the list drops (`select`), as Windows' combo has it (#861, runs
/// 50367855888 and 50479193008): WM_GETTEXT to the edit; LB_FINDSTRING
/// to the list (not for an empty text), LB_SETCURSEL (the item found as
/// the list drops, else -1), LB_SETCARETINDEX and LB_SETTOPINDEX (0 with
/// no such item); and as the list drops the edit shows the item found,
/// whole and selected ("se" becomes "second").
fn combo_list_follows_edit(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, select: bool) {
    let (list, edit) = (list_of(ctx, hwnd), edit_of(ctx, hwnd));
    if list == hwnd || edit == 0 {
        return;
    }
    let (_, units) = combo_field_text(ctx, memory, hwnd);
    let found = if units.is_empty() { u32::MAX } else { part_send_text(ctx, memory, list, 0x018F, u32::MAX, &units) };
    part_send(ctx, memory, list, 0x0186, if select { found } else { u32::MAX }, 0);
    let shown = if found == u32::MAX { 0 } else { found };
    part_send(ctx, memory, list, 0x019E, shown, 0);
    part_send(ctx, memory, list, 0x0197, shown, 0);
    if select && found != u32::MAX {
        combo_show_selected(ctx, memory, hwnd);
        part_send(ctx, memory, edit, 0x00B1, 0, u32::MAX);
    }
}

/// The focus left the combo box: its parent hears CBN_SELENDCANCEL and
/// CBN_KILLFOCUS, the list stops following the pointer and the edit
/// shows no selection, as Windows' combo does (#861).
fn combo_lost_focus(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32) {
    let (list, edit) = (list_of(ctx, hwnd), edit_of(ctx, hwnd));
    // (A dropped list closes, with nothing chosen.)
    if combo_dropped(ctx, hwnd) {
        combo_close(ctx, memory, hwnd, false, false);
    } else {
        notify_parent(ctx, memory, hwnd, CBN_SELENDCANCEL);
        if list != hwnd {
            part_send(ctx, memory, list, LBCB_ENDTRACK, 0, 0);
        }
    }
    if edit != 0 {
        part_send(ctx, memory, edit, 0x00B1, 0, 0);
    }
    notify_parent(ctx, memory, hwnd, CBN_KILLFOCUS);
    redraw(ctx, hwnd);
}

/// CB_SETCURSEL: the list selects the item and shows it (LB_SETCURSEL,
/// LB_SETTOPINDEX, then the combo asks what is selected: LB_GETCURSEL,
/// as Windows' combo sends them, #861), and the field shows it.
fn combo_select(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, index: u32) -> u32 {
    let list = list_of(ctx, hwnd);
    let result = part_send(ctx, memory, list, 0x0186, index, 0);
    if result == u32::MAX && index != u32::MAX {
        // No such item: nothing changes.
        return result;
    }
    if result != u32::MAX {
        part_send(ctx, memory, list, 0x0197, index, 0);
    }
    // What is selected, and its text for the field (LB_GETTEXTLEN,
    // LB_GETTEXT; an owner-drawn combo without strings has none).
    let selected = part_send(ctx, memory, list, 0x0188, 0, 0);
    if selected != u32::MAX && window_style(ctx, list) & LBS_HASSTRINGS != 0 {
        let length = part_send(ctx, memory, list, 0x018A, selected, 0);
        if length != u32::MAX {
            let buffer = user::scratch(ctx, 2 * length + 2);
            if buffer != 0 {
                part_send(ctx, memory, list, 0x0189, selected, buffer);
                user::free_scratch(ctx, buffer);
            }
        }
    }
    combo_show_selected(ctx, memory, hwnd);
    result
}

/// A themed combo box's states: its CP_BORDER (CBB_NORMAL, CBB_FOCUSED,
/// CBB_DISABLED), its CP_READONLY face and its drop-down button (normal,
/// pressed while the list is down, disabled).
pub fn combo_theme_states(disabled: bool, focused: bool, dropped: bool) -> (i32, i32, i32) {
    if disabled {
        (4, 4, 4)
    } else {
        let pressed = if dropped { 3 } else { 1 };
        (if focused { 3 } else { 1 }, pressed, pressed)
    }
}

fn combo_paint(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, hdc: u32) {
    let Some(window) = ctx.shared.borrow().gui.window(hwnd).cloned() else {
        return;
    };
    let (cw, ch) = client_size(&window);
    let focused = ctx.shared.borrow().gui.focus_hwnd == hwnd;
    let kind = window.style & 0x3;
    let height = ch.min(combo_closed_height(ctx, hwnd));
    let face = control_face(ctx, hwnd);
    let text = window.text.clone();
    // (Its UTF-16 text for the TrueType font, #677.)
    let units = edit_units(&window);
    let truetype = control_truetype(ctx, hwnd);
    let highlighted = kind == 3 && focused;
    // (A combo with an edit draws its frame and button only, #861.)
    let has_edit = window.control.combo_edit != 0;
    // In a themed program the frame is the theme's (CP_BORDER; a drop-down
    // list's whole field the CP_READONLY face) and the button its
    // CP_DROPDOWNBUTTONRIGHT, pressed while the list is down, in the same
    // places as the classic ones (#488).
    let themed = crate::win32::uxtheme::draws_themed(ctx, hwnd);
    let dropped = window.control.dropped;
    with_client(ctx, hwnd, |p| {
        let field = Rect::new(0, 0, cw, height);
        if themed {
            use crate::win32::uxtheme::{draw, look::Class};
            let (border, readonly, button) = combo_theme_states(window.disabled, focused, dropped);
            if kind == 3 {
                draw::part(p, Class::ComboBox, 5, readonly, field);
            } else {
                draw::part(p, Class::ComboBox, 4, border, field);
            }
            if kind != 1 {
                draw::part(p, Class::ComboBox, 6, button, Rect::new(cw - 1 - user::SCROLL_SIZE, 1, cw - 1, height - 1));
            }
        } else {
            p.fill(
                field,
                if window.disabled {
                    sys_color(15)
                } else {
                    sys_color(5)
                },
            );
            p.sunken(field);
        }
        if kind != 1 && !themed {
            // (As wide as a scroll bar is thick: 17, #859.)
            let button = Rect::new(cw - 2 - user::SCROLL_SIZE, 2, cw - 2, height - 2);
            p.fill(button, sys_color(15));
            p.raised_button(button);
            let cx = button.left + button.width() / 2 - 1;
            let cy = button.top + button.height() / 2 - 1;
            for i in 0..4 {
                p.hline(cx - 3 + i, cx + 4 - i, cy + i, 0);
            }
        }
        let inner = Rect::new(3, 3, cw - 3 - user::SCROLL_SIZE, height - 3);
        // The text stays out of the button.
        let narrowed = p.clip.intersect_rect(&p.device(Rect::new(0, 0, inner.right, height)));
        p.clip = narrowed;
        if highlighted {
            p.fill(inner, sys_color(13));
        }
        if truetype || has_edit {
            return;
        }
        if highlighted {
            p.text_in(face, 4, (height - face.height) / 2, &text, sys_color(14));
        } else {
            p.text_in(
                face,
                4,
                (height - face.height) / 2,
                &text,
                if window.disabled {
                    sys_color(17)
                } else {
                    sys_color(8)
                },
            );
        }
    });
    if truetype && !has_edit {
        // In the control's TrueType font, left of the button.
        select_font(ctx, hwnd, hdc);
        let color = if highlighted {
            sys_color(14)
        } else if window.disabled {
            sys_color(17)
        } else {
            sys_color(8)
        };
        if let Some(dc) = ctx.shared.borrow_mut().gdi.dcs.get_mut(&hdc) {
            dc.attrs.text_color = gfx::rgb_to_colorref(color);
        }
        let field = Rect::new(4, 0, cw - 3 - user::SCROLL_SIZE, height);
        if crate::win32::uxtheme::themed(ctx) {
            // comctl32 version 6's combo: DT_SINGLELINE | DT_VCENTER |
            // DT_NOPREFIX.
            control_text(ctx, memory, hdc, field, &units, 0x20 | 0x4 | 0x800);
        } else {
            // user32's: ExtTextOut's line, not kerned (#866).
            let cell = units_extent(ctx, hdc, &units).1;
            crate::win32::ttfont::draw_text_in(ctx, memory, hdc, field.left, (height - cell) / 2, &units, gfx::rgb_to_colorref(color), Some(field));
        }
    }
}

/// The TrueType font a combo box's drop-down list draws its items in
/// (#546): the combo's WM_SETFONT font when it names one; None keeps its
/// raster font's bitmap face (the System font's when it has none, #549).
fn combo_list_font(ctx: &ApiContext, hwnd: u32) -> Option<(u32, crate::win32::ttfont::Font)> {
    let shared = ctx.shared.borrow();
    let font = control_font(&shared, hwnd);
    crate::win32::ttfont::handle_font(&shared, font).map(|truetype| (font, truetype))
}

/// The height of a combo box's drop-down rows (CB_GETITEMHEIGHT 0): its
/// TrueType font's cell height (tmHeight), as Windows' list makes them
/// (#546); a raster face's rows are the list box's 14 or the face's
/// height if higher (the System font's 16, #549).
fn combo_list_item_height(ctx: &ApiContext, hwnd: u32) -> i32 {
    if let Some(set) = ctx.shared.borrow().gui.window(hwnd).map(|w| w.control.row_height).filter(|&h| h > 0) {
        return set;
    }
    combo_font_row_height(ctx, hwnd)
}

/// A combo box's rows' height by its font alone (what WM_MEASUREITEM
/// offers a variable one's items, #997).
fn combo_font_row_height(ctx: &ApiContext, hwnd: u32) -> i32 {
    combo_list_font(ctx, hwnd).map_or_else(|| LB_ITEM_HEIGHT.max(control_face(ctx, hwnd).height), |(_, font)| font.text_metrics().height.max(1))
}

/// How high a combo box's dropped list is, border and all, with `count`
/// items in rows of `item_height`, the combo made or last sized with
/// `room` under its field. Windows (#861, scripts/windows-oracle/
/// combo861.c, run 50479193008, a combo 150 wide in the System font):
/// made 120 high, 3 items drop 50 high and 40 items 82 (the five rows
/// that fit); an empty list drops as high as the room's rows, 82; made
/// 45 high, 3 items drop 18 (one row). With CBS_NOINTEGRALHEIGHT 40
/// items take the whole room, 96. A combo made no higher than its field
/// (24, 30) drops a list of no row, 2 high, whatever it holds (#938).
/// With comctl32 6 (`min_visible`: CB_GETMINVISIBLE, 30 unless
/// CB_SETMINVISIBLE changed it) a list with items drops as many rows as
/// it has, up to that many, whatever the room (#938, user940.c, run
/// 50496517569: made 24, 45 or 120 high, 3 items drop 50 and 40 items
/// 482); an empty one, and one with CBS_NOINTEGRALHEIGHT, as without it.
fn combo_drop_height(room: i32, count: i32, item_height: i32, integral: bool, min_visible: Option<i32>) -> i32 {
    if let Some(rows) = min_visible.filter(|_| integral && count > 0) {
        return count.min(rows) * item_height + 2;
    }
    let fit = combo_list_rows(room, 2, item_height);
    if count == 0 {
        return if integral { fit * item_height + 2 } else { room };
    }
    if integral { count.min(fit) * item_height + 2 } else { (count * item_height + 2).min(room) }
}

/// A combo box's CB_GETMINVISIBLE: with comctl32 6 (a themed program)
/// the rows its list drops at most, 30 unless CB_SETMINVISIBLE said
/// otherwise; None without it (comctl32 5's combo answers 0, #938).
fn combo_min_visible(ctx: &ApiContext, hwnd: u32) -> Option<i32> {
    if !crate::win32::uxtheme::themed(ctx) {
        return None;
    }
    let set = ctx.shared.borrow().gui.window(hwnd).map_or(0, |w| w.control.min_visible);
    Some(if set > 0 { set } else { 30 })
}

/// Drop a combo box's list (CB_SHOWDROPDOWN TRUE, F4, or `pressed`: a
/// press on its button), as Windows does (#861: the MIRROR guest's
/// "combo boxes", run 50367855888, and scripts/windows-oracle/
/// combo861.c, run 50479193008): the combo's parent hears CBN_DROPDOWN;
/// the list selects the item the edit's text starts, which the edit
/// then shows whole (a CBS_DROPDOWNLIST's scrolls to its selection), is
/// asked LB_GETITEMHEIGHT and LB_GETCOUNT, put under the field (over
/// it, with no room left on the screen below) above every window, and
/// shown without being activated (WM_SHOWWINDOW). Then it is told to
/// follow the pointer (0x01AE) and has the mouse capture; after a press
/// the combo has the capture until the button is let go or moves into
/// the list. The focus stays where it is, and nothing waits here: the
/// list's procedure takes the pointer from the program's message loop,
/// and the combo the keys.
fn combo_drop(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, pressed: bool) {
    let list = list_of(ctx, hwnd);
    let Some((style, width, room, dropped)) = ctx.shared.borrow().gui.window(hwnd).map(|w| (w.style, w.width, w.control.drop_height, w.control.dropped)) else {
        return;
    };
    // (A CBS_SIMPLE combo's list is always there.)
    if list == hwnd || style & 3 == CBS_SIMPLE || dropped {
        return;
    }
    notify_parent(ctx, memory, hwnd, CBN_DROPDOWN);
    if !user::is_window(ctx, hwnd) || !user::is_window(ctx, list) {
        return;
    }
    if edit_of(ctx, hwnd) != 0 {
        combo_list_follows_edit(ctx, memory, hwnd, true);
    } else {
        let selected = part_send(ctx, memory, list, 0x0188, 0, 0) as i32;
        part_send(ctx, memory, list, 0x0197, selected.max(0) as u32, 0);
    }
    // (A variable one's: its first item's, #997: five items, the first
    // 10 high, drop 52 high whatever the others.)
    let item_height = match part_send(ctx, memory, list, 0x01A1, 0, 0) as i32 {
        h if h > 0 => h,
        _ => combo_list_item_height(ctx, hwnd),
    };
    let count = part_send(ctx, memory, list, 0x018B, 0, 0) as i32;
    let height = combo_drop_height(room, count, item_height, style & CBS_NOINTEGRALHEIGHT == 0, combo_min_visible(ctx, hwnd));
    let closed = combo_closed_height(ctx, hwnd);
    let (sx, sy) = user::window_screen_origin(&ctx.shared.borrow().gui, hwnd);
    let screen = ctx.shared.borrow().gui.screen.1 as i32;
    // (Windows, a combo at 718 of a screen 768 high: the list's bottom
    // is the combo's top; a list too high for either side starts at
    // the top of the screen: 642 high under a combo at 250, #938.)
    let top = if sy + closed + height > screen { (sy - height).max(0) } else { sy + closed };
    {
        let mut shared = ctx.shared.borrow_mut();
        if let Some(w) = shared.gui.window_mut(hwnd) {
            w.control.dropped = true;
            w.control.pressed = pressed;
        }
        // The list keeps the selection it drops with, for a drop that
        // is cancelled.
        if let Some(w) = shared.gui.window_mut(list) {
            w.control.dropped = true;
            w.control.pressed = false;
            w.control.drop_selected = w.control.selected;
        }
    }
    // HWND_TOPMOST (its ex style is 88 once dropped), SWP_NOACTIVATE.
    user::set_window_pos(ctx, memory, list, 0xFFFF_FFFF, sx, top, width, height, 0x10);
    fit_list_scroll_bar(ctx, memory, list);
    // (The top row it scrolled to holds for the rows it has now.)
    let shown = ctx.shared.borrow().gui.window(list).map_or(0, |w| w.control.top);
    list_message(ctx, memory, list, 0x0197, shown as u32, 0, true);
    // SW_SHOWNA
    user::show_window(ctx, memory, list, 8);
    if pressed {
        ctx.shared.borrow_mut().gui.capture = hwnd;
    } else {
        part_send(ctx, memory, list, LBCB_STARTTRACK, 0, 0);
    }
    redraw(ctx, list);
    redraw(ctx, hwnd);
}

/// Close a combo box's dropped list, with the item it shows chosen
/// (`accept`: a release on an item, Enter, F4, the capture taken from
/// the list) or not (CB_SHOWDROPDOWN FALSE, a press outside it, Escape,
/// the focus gone). As Windows closes it (#861, runs 50367855888 and
/// 50479193008): the combo's parent hears CBN_SELENDOK (9) or
/// CBN_SELENDCANCEL (10); the list is told to stop following the pointer
/// (0x01AF: cancelled, wParam 0, it has the selection it dropped with
/// again), loses the capture (WM_CAPTURECHANGED) and is hidden
/// (WM_SHOWWINDOW); the edit shows the selected item, selected whole;
/// the parent hears CBN_CLOSEUP (8), and then CBN_SELCHANGE (1) when the
/// list chose (`chose`: a release on an item) or the item is another
/// than the last the parent heard of.
fn combo_close(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, accept: bool, chose: bool) {
    let list = list_of(ctx, hwnd);
    {
        let mut shared = ctx.shared.borrow_mut();
        match shared.gui.window_mut(hwnd) {
            Some(w) if w.control.dropped => {
                w.control.dropped = false;
                w.control.pressed = false;
            }
            _ => return,
        }
    }
    let before = ctx.shared.borrow().gui.window(list).map_or(-1, |w| w.control.drop_selected);
    notify_parent(ctx, memory, hwnd, if accept { CBN_SELENDOK } else { CBN_SELENDCANCEL });
    part_send(ctx, memory, list, LBCB_ENDTRACK, u32::from(accept), 0);
    let captured = {
        let mut shared = ctx.shared.borrow_mut();
        let captured = shared.gui.capture;
        if captured == list || captured == hwnd {
            shared.gui.capture = 0;
        }
        captured
    };
    if captured == list {
        part_send(ctx, memory, list, user::WM_CAPTURECHANGED, 0, 0);
    }
    user::show_window(ctx, memory, list, 0);
    if !user::is_window(ctx, hwnd) {
        return;
    }
    let selected = ctx.shared.borrow().gui.window(list).map_or(-1, |w| w.control.selected);
    let edit = edit_of(ctx, hwnd);
    // (An edit whose text is no item's keeps it.)
    if edit == 0 || selected >= 0 {
        combo_show_selected(ctx, memory, hwnd);
        if edit != 0 {
            part_send(ctx, memory, edit, 0x00B1, 0, u32::MAX);
        }
    }
    notify_parent(ctx, memory, hwnd, CBN_CLOSEUP);
    if accept && selected >= 0 && (chose || selected != before) {
        notify_parent(ctx, memory, hwnd, CBN_SELCHANGE);
        // (And the edit shows the item again, after the parent heard.)
        if edit != 0 && user::is_window(ctx, edit) {
            combo_show_selected(ctx, memory, hwnd);
            part_send(ctx, memory, edit, 0x00B1, 0, u32::MAX);
        }
    }
    redraw(ctx, hwnd);
}

/// The item of a list box under `y` of its client area (-1: none).
fn lb_row_at(window: &crate::win32::GuestWindow, y: i32) -> i32 {
    if y < 0 { -1 } else { lb_item_from_point(window, y) }
}

/// The pointer in a combo box's dropped list (#861, scripts/
/// windows-oracle/combo861.c, run 50479193008): the item under it is the
/// selection as it moves or is pressed there, and a CBS_DROPDOWNLIST's
/// field shows it, with nobody told; a press in the list and a release
/// on an item chooses it (LBN_SELCHANGE to the combo, which closes the
/// list); a release with no press in the list before it is nothing (the
/// press that dropped the list, let go on the combo's button); a press
/// on the list's scroll bar scrolls it; a press anywhere else closes the
/// list with nothing chosen, and goes no further.
fn combo_list_tracks(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, combo: u32, msg: u32, lparam: u32) -> u32 {
    let Some(window) = ctx.shared.borrow().gui.window(hwnd).cloned() else { return 0 };
    let (x, y) = (lo(lparam), hi(lparam));
    let (cw, ch) = client_size(&window);
    let (left, top, _, _) = user::nc_insets(&window);
    let inside = (0..cw).contains(&x) && (0..ch).contains(&y);
    let in_window = (0..window.width).contains(&(x + left)) && (0..window.height).contains(&(y + top));
    let row = if inside { lb_row_at(&window, y) } else { -1 };
    let press = matches!(msg, WM_LBUTTONDOWN | WM_LBUTTONDBLCLK);
    match msg {
        user::WM_MOUSEMOVE | WM_LBUTTONDOWN | WM_LBUTTONDBLCLK if inside => {
            if press {
                let mut shared = ctx.shared.borrow_mut();
                shared.gui.capture = hwnd;
                if let Some(w) = shared.gui.window_mut(hwnd) {
                    w.control.pressed = true;
                }
            }
            if row >= 0 && row != window.control.selected {
                list_message(ctx, memory, hwnd, 0x0186, row as u32, 0, true);
                if edit_of(ctx, combo) == 0 {
                    combo_show_selected(ctx, memory, combo);
                }
            }
        }
        WM_LBUTTONDOWN | WM_LBUTTONDBLCLK if in_window => {
            if user::nc_hit_test(&window, x + left, y + top) == user::HTVSCROLL {
                let (sx, sy) = user::window_screen_origin(&ctx.shared.borrow().gui, hwnd);
                def_window_proc(ctx, memory, hwnd, user::WM_NCLBUTTONDOWN, user::HTVSCROLL as u32, make_long(sx + x + left, sy + y + top));
                if combo_dropped(ctx, combo) {
                    ctx.shared.borrow_mut().gui.capture = hwnd;
                }
            }
        }
        WM_LBUTTONDOWN | WM_LBUTTONDBLCLK => combo_close(ctx, memory, combo, false, false),
        user::WM_LBUTTONUP => {
            let pressed = ctx.shared.borrow_mut().gui.window_mut(hwnd).is_some_and(|w| std::mem::take(&mut w.control.pressed));
            if pressed && row >= 0 {
                // (The list lets the mouse go, then tells the combo.)
                let mut shared = ctx.shared.borrow_mut();
                if shared.gui.capture == hwnd {
                    shared.gui.capture = 0;
                }
                drop(shared);
                send(ctx, memory, combo, WM_COMMAND, make_long(COMBO_LIST_ID as i32, LBN_SELCHANGE as i32), hwnd);
            }
        }
        _ => {}
    }
    0
}



fn combo_proc(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    hwnd: u32,
    msg: u32,
    wparam: u32,
    lparam: u32,
) -> u32 {
    ensure_combo_parts(ctx, memory, hwnd, msg);
    // Its items and selection are its list window's (#861): CB_* go on
    // to it as LB_*, sent, as Windows' combo sends them (a program that
    // subclassed the list sees them).
    let list = list_of(ctx, hwnd);
    let edit = edit_of(ctx, hwnd);
    let dropped = combo_dropped(ctx, hwnd);
    let pressed = dropped && ctx.shared.borrow().gui.window(hwnd).is_some_and(|w| w.control.pressed);
    // Map CB_* to LB_* equivalents.
    let mapped = match msg {
        0x0143 => Some(0x0180),
        0x014A => Some(0x0181),
        0x0144 => Some(0x0182),
        0x014B => Some(0x0184),
        0x014E => Some(0x0186),
        0x0147 => Some(0x0188),
        0x0148 => Some(0x0189),
        0x0149 => Some(0x018A),
        0x0146 => Some(0x018B),
        0x014D => Some(0x018C),
        0x014C => Some(0x018F),
        0x0158 => Some(0x01A2),
        0x0150 => Some(0x0199),
        0x0151 => Some(0x019A),
        _ => None,
    };
    if let Some(lb) = mapped {
        if list == hwnd {
            return u32::MAX;
        }
        if lb == 0x0186 {
            return combo_select(ctx, memory, hwnd, wparam);
        }
        let result = part_send(ctx, memory, list, lb, wparam, lparam);
        // (An item added to a variable owner-drawn combo: its list asks
        // the combo's parent how high it is, #941, #997.)
        match lb {
            // CB_RESETCONTENT: the field is empty too.
            0x0184 => combo_show_selected(ctx, memory, hwnd),
            // CB_SELECTSTRING: the field shows the item found.
            0x018C if result != u32::MAX => combo_show_selected(ctx, memory, hwnd),
            _ => {}
        }
        return result;
    }
    match msg {
        WM_PAINT => {
            let ps = user::scratch(ctx, 80);
            let hdc = user::begin_paint(ctx, memory, hwnd, ps);
            combo_paint(ctx, memory, hwnd, hdc);
            user::end_paint(ctx, hwnd, hdc);
            user::free_scratch(ctx, ps);
            0
        }
        WM_ERASEBKGND => 1,
        WM_LBUTTONDOWN | WM_LBUTTONDBLCLK => {
            // (The focus is its edit's, when it has one.)
            set_focus(ctx, memory, if edit != 0 { edit } else { hwnd });
            // A drop-down combo box with an edit field (CBS_DROPDOWN) drops
            // its list from the button only: the field takes typing.
            let width = ctx.shared.borrow().gui.window(hwnd).map(|w| client_size(w).0).unwrap_or(0);
            let x = (lparam & 0xFFFF) as i16 as i32;
            let on_field = window_style(ctx, hwnd) & 0x3 == 2 && x < width - 2 - user::SCROLL_SIZE;
            if dropped {
                // (A press the dropped list did not take: Windows closes
                // the list with CBN_SELENDOK.)
                combo_close(ctx, memory, hwnd, true, false);
            } else if window_style(ctx, hwnd) & 0x3 != 1 && !on_field {
                combo_drop(ctx, memory, hwnd, true);
            }
            redraw(ctx, hwnd);
            0
        }
        // The press that dropped the list (#861, run 50479193008): the
        // combo has the capture while the button is down. Moved into
        // the list, it lets the capture go and gives the list the press
        // (WM_LBUTTONDOWN), which follows the pointer from there; let go
        // on the combo, the list is told to follow the pointer (0x01AE)
        // and stays dropped; the capture taken away closes the list.
        WM_MOUSEMOVE | WM_LBUTTONUP | user::WM_CAPTURECHANGED if pressed => {
            let over_list = msg == WM_MOUSEMOVE && {
                let shared = ctx.shared.borrow();
                let (sx, sy) = user::window_screen_origin(&shared.gui, hwnd);
                let (cl, ct, _, _) = shared.gui.window(hwnd).map(user::nc_insets).unwrap_or_default();
                let (px, py) = (sx + cl + lo(lparam), sy + ct + hi(lparam));
                user::window_screen_rect(&shared.gui, list).contains(px, py)
            };
            if msg == WM_MOUSEMOVE && !over_list {
                return 0;
            }
            if let Some(w) = ctx.shared.borrow_mut().gui.window_mut(hwnd) {
                w.control.pressed = false;
            }
            // (The capture was taken already: whoever has it now keeps
            // it, the combo too when SetCapture named it again, #940.)
            if msg == user::WM_CAPTURECHANGED {
                let now = ctx.shared.borrow().gui.capture;
                combo_close(ctx, memory, hwnd, false, false);
                if now != 0 && user::is_window(ctx, now) {
                    ctx.shared.borrow_mut().gui.capture = now;
                }
                return 0;
            }
            // (Let go on the combo, the list follows the edit again.)
            if msg == WM_LBUTTONUP {
                combo_list_follows_edit(ctx, memory, hwnd, true);
                if let Some(w) = ctx.shared.borrow_mut().gui.window_mut(list) {
                    w.control.drop_selected = w.control.selected;
                }
            }
            let held = {
                let mut shared = ctx.shared.borrow_mut();
                let held = shared.gui.capture == hwnd;
                if held {
                    shared.gui.capture = 0;
                }
                held
            };
            if held {
                send(ctx, memory, hwnd, user::WM_CAPTURECHANGED, 0, 0);
            }
            if !combo_dropped(ctx, hwnd) {
                return 0;
            }
            if msg == WM_LBUTTONUP {
                part_send(ctx, memory, list, LBCB_STARTTRACK, 0, 0);
            } else {
                let (px, py) = {
                    let shared = ctx.shared.borrow();
                    let (sx, sy) = user::window_screen_origin(&shared.gui, hwnd);
                    let (cl, ct, _, _) = shared.gui.window(hwnd).map(user::nc_insets).unwrap_or_default();
                    let (lx, ly) = user::window_screen_origin(&shared.gui, list);
                    let (ll, lt, _, _) = shared.gui.window(list).map(user::nc_insets).unwrap_or_default();
                    (sx + cl + lo(lparam) - lx - ll, sy + ct + hi(lparam) - ly - lt)
                };
                part_send(ctx, memory, list, WM_LBUTTONDOWN, 1, make_long(px, py));
            }
            0
        }
        // Typing is its edit's (#861).
        WM_CHAR => {
            if edit != 0 {
                part_send(ctx, memory, edit, msg, wparam, lparam);
            }
            0
        }
        WM_KEYDOWN => {
            match wparam {
                // F4 drops the list, and closes it with its item chosen
                // as Enter does; Escape closes it with none.
                0x73 if !dropped => combo_drop(ctx, memory, hwnd, false),
                0x73 | 0x0D if dropped => combo_close(ctx, memory, hwnd, true, false),
                0x1B if dropped => combo_close(ctx, memory, hwnd, false, false),
                0x26 | 0x28 => {
                    let (selected, count) = ctx
                        .shared
                        .borrow()
                        .gui
                        .window(list)
                        .map(|w| (w.control.selected, w.control.items.len() as i32))
                        .unwrap_or((-1, 0));
                    let next = (selected + if wparam == 0x26 { -1 } else { 1 }).clamp(0, count - 1);
                    // Windows (#861, run 50479193008): the parent hears
                    // CBN_SELCHANGE of a dropped list's item, which a
                    // cancelled drop then keeps; with the list closed,
                    // CBN_SELENDOK first (and the list 0x01AF).
                    // The edit shows the item after the parent heard of
                    // it (GetWindowText in CBN_SELCHANGE is the old
                    // text; a CBS_DROPDOWNLIST's is the item's).
                    if next != selected && count > 0 {
                        part_send(ctx, memory, list, 0x0186, next as u32, 0);
                        if let Some(w) = ctx.shared.borrow_mut().gui.window_mut(list) {
                            w.control.drop_selected = w.control.selected;
                        }
                        if edit == 0 {
                            combo_show_selected(ctx, memory, hwnd);
                        }
                        if !dropped {
                            notify_parent(ctx, memory, hwnd, CBN_SELENDOK);
                            part_send(ctx, memory, list, LBCB_ENDTRACK, 1, 0);
                        }
                        notify_parent(ctx, memory, hwnd, CBN_SELCHANGE);
                        if edit != 0 && user::is_window(ctx, edit) {
                            combo_show_selected(ctx, memory, hwnd);
                            part_send(ctx, memory, edit, 0x00B1, 0, u32::MAX);
                        }
                    }
                }
                _ => {}
            }
            0
        }
        // Its text is its edit's: WM_SETTEXT, WM_GETTEXT and
        // WM_GETTEXTLENGTH go on to it, as Windows' combo sends them
        // (#861); CB_GETEDITSEL, CB_LIMITTEXT and CB_SETEDITSEL as
        // EM_GETSEL, EM_LIMITTEXT and EM_SETSEL.
        WM_SETTEXT | WM_GETTEXT | WM_GETTEXTLENGTH if edit != 0 => part_send(ctx, memory, edit, msg, wparam, lparam),
        0x0140 if edit != 0 => part_send(ctx, memory, edit, 0x00B0, wparam, lparam),
        0x0141 if edit != 0 => {
            part_send(ctx, memory, edit, 0x00C5, wparam, 0);
            1
        }
        0x0142 if edit != 0 => {
            let end = |value: u32| if value == 0xFFFF { u32::MAX } else { value };
            part_send(ctx, memory, edit, 0x00B1, end(lparam & 0xFFFF), end(lparam >> 16));
            1
        }
        // Its edit and list ask their colours of the combo's parent.
        WM_CTLCOLOREDIT | WM_CTLCOLORLISTBOX | WM_CTLCOLORSTATIC => {
            let parent = ctx.shared.borrow().gui.window(hwnd).map_or(0, |w| w.parent);
            if parent != 0 { send(ctx, memory, parent, msg, wparam, lparam) } else { def_window_proc(ctx, memory, hwnd, msg, wparam, lparam) }
        }
        // Its edit says what happens to it: the focus (the text is
        // selected whole, CBN_SETFOCUS; gone, `combo_lost_focus`), and
        // typing (CBN_EDITUPDATE, CBN_EDITCHANGE, and the list follows).
        WM_COMMAND if lparam == edit && edit != 0 => {
            match wparam >> 16 {
                EN_SETFOCUS => {
                    part_send(ctx, memory, edit, 0x00B1, 0, u32::MAX);
                    notify_parent(ctx, memory, hwnd, CBN_SETFOCUS);
                }
                EN_KILLFOCUS => combo_lost_focus(ctx, memory, hwnd),
                EN_UPDATE => notify_parent(ctx, memory, hwnd, CBN_EDITUPDATE),
                EN_CHANGE => {
                    notify_parent(ctx, memory, hwnd, CBN_EDITCHANGE);
                    combo_list_follows_edit(ctx, memory, hwnd, false);
                }
                _ => {}
            }
            0
        }
        WM_SETTEXT => {
            // (A W caller's text whole, #677.)
            let units = crate::win32::unicode::text_units(ctx, &read_cstr(memory, lparam));
            if let Some(w) = ctx.shared.borrow_mut().gui.window_mut(hwnd) {
                set_edit_units(w, units);
            }
            redraw(ctx, hwnd);
            1
        }
        WM_GETTEXT => {
            let (text, units) = ctx
                .shared
                .borrow()
                .gui
                .window(hwnd)
                .map(|w| (w.text.clone(), edit_units(w)))
                .unwrap_or_default();
            if wparam == 0 {
                return 0;
            }
            let (mut text, mut units) = (text, units);
            text.truncate(wparam as usize - 1);
            units.truncate(text.len());
            let _ = write_cstr(memory, lparam, &text);
            // (The UTF-16 text for a W caller, #677.)
            crate::win32::unicode::wide_reply(ctx, &text, &units);
            text.len() as u32
        }
        WM_GETTEXTLENGTH => ctx
            .shared
            .borrow()
            .gui
            .window(hwnd)
            .map(|w| w.text.len() as u32)
            .unwrap_or(0),
        0x0140 => 0,
        // CB_SETITEMHEIGHT -1: the field's height; the combo closes to it
        // (#569).
        0x0153 if wparam as i32 == -1 => {
            let height = lparam as i32;
            if !(1..32768).contains(&height) {
                return u32::MAX; // CB_ERR
            }
            if let Some(w) = ctx.shared.borrow_mut().gui.window_mut(hwnd) {
                w.control.field_height = height;
            }
            fit_combo_to_field(ctx, memory, hwnd);
            0
        }
        WM_SETFONT => {
            user::def_window_proc(ctx, memory, hwnd, msg, wparam, lparam);
            // (The list gets the font too, and both find their places
            // again: #861.)
            combo_close(ctx, memory, hwnd, false, false);
            if edit != 0 {
                part_send(ctx, memory, edit, WM_SETFONT, wparam, lparam);
            }
            if list != hwnd {
                part_send(ctx, memory, list, WM_SETFONT, wparam, lparam);
            }
            sync_combo_list_font(ctx, hwnd);
            fit_combo_to_field(ctx, memory, hwnd);
            place_combo_edit(ctx, memory, hwnd);
            place_combo_list(ctx, memory, hwnd);
            0
        }
        user::WM_SIZE => {
            combo_close(ctx, memory, hwnd, false, false);
            // A CBS_SIMPLE combo's list has what is under the field.
            if window_style(ctx, hwnd) & 3 == CBS_SIMPLE {
                let closed = combo_closed_height(ctx, hwnd);
                if let Some(w) = ctx.shared.borrow_mut().gui.window_mut(hwnd) {
                    w.control.drop_height = (w.height - closed).max(0);
                }
            }
            place_combo_edit(ctx, memory, hwnd);
            place_combo_list(ctx, memory, hwnd);
            def_window_proc(ctx, memory, hwnd, msg, wparam, lparam)
        }
        // Its edit and list are enabled and disabled with it.
        WM_ENABLE => {
            if edit != 0 {
                user::enable_window(ctx, memory, edit, wparam != 0);
            }
            if list != hwnd {
                user::enable_window(ctx, memory, list, wparam != 0);
            }
            redraw(ctx, hwnd);
            0
        }
        // A CBS_SIMPLE combo's list (its child) chose an item: the field
        // shows it, and the combo's parent hears of it.
        WM_COMMAND if lparam == list && list != hwnd => {
            match wparam >> 16 {
                // (A dropped list chose its item, or lost the mouse:
                // the combo closes it, the item chosen.)
                LBN_SELCHANGE | LBN_SELCANCEL if dropped => combo_close(ctx, memory, hwnd, true, true),
                LBN_SELCHANGE => {
                    combo_show_selected(ctx, memory, hwnd);
                    notify_parent(ctx, memory, hwnd, CBN_SELCHANGE);
                }
                LBN_DBLCLK => notify_parent(ctx, memory, hwnd, CBN_DBLCLK),
                _ => {}
            }
            0
        }
        // Its list goes with it (a drop-down's is no child of its).
        user::WM_NCDESTROY => {
            if list != hwnd {
                user::destroy_window(ctx, memory, list);
            }
            def_window_proc(ctx, memory, hwnd, msg, wparam, lparam)
        }
        // CB_SETITEMHEIGHT of a variable one's item (#997: returns 0).
        0x0153 if window_style(ctx, hwnd) & CBS_OWNERDRAWVARIABLE != 0 && list != hwnd => part_send(ctx, memory, list, 0x01A0, wparam, lparam),
        // CB_SETITEMHEIGHT of the rows (#941).
        0x0153 => {
            set_combo_rows(ctx, memory, hwnd, lparam as i32);
            1
        }
        0x0141 | 0x0142 | 0x0155 => 1,
        // The wheel (#941, user940.c, run 50496517569): over a closed
        // combo it is the Down or Up key (an item a notch), sent to its
        // edit or itself; a dropped one hands it to its list, which does
        // nothing with it.
        0x020A if style_kind(ctx, hwnd) != CBS_SIMPLE => {
            if dropped {
                if list != hwnd {
                    part_send(ctx, memory, list, 0x020A, wparam, lparam);
                }
                return 0;
            }
            let delta = (wparam >> 16) as u16 as i16 as i32;
            let notches = if delta == 0 { 0 } else { (delta.abs() / 120).max(1) };
            let key = if delta < 0 { 0x28 } else { 0x26 };
            for _ in 0..notches {
                send(ctx, memory, if edit != 0 { edit } else { hwnd }, WM_KEYDOWN, key, 0);
            }
            0
        }
        // CB_GETITEMHEIGHT: the list's rows (#546); -1, the field's (#569).
        // A variable one's, each item's (#997: LB_ERR past its items).
        0x0154 if wparam as i32 == -1 => combo_field_height(ctx, hwnd) as u32,
        0x0154 if window_style(ctx, hwnd) & CBS_OWNERDRAWVARIABLE != 0 && list != hwnd => part_send(ctx, memory, list, 0x01A1, wparam, 0),
        0x0154 => combo_list_item_height(ctx, hwnd) as u32,
        // CB_SHOWDROPDOWN, CB_GETDROPPEDSTATE.
        0x014F => {
            if wparam != 0 {
                combo_drop(ctx, memory, hwnd, false);
            } else {
                combo_close(ctx, memory, hwnd, false, false);
            }
            1
        }
        0x0157 => u32::from(dropped),
        // CB_GETDROPPEDCONTROLRECT: the combo as high as it was made
        // (its field and the room under it); with comctl32 6 and items,
        // its field and the list it drops (#938, run 50496517569).
        0x0152 => {
            let mut rect = user::window_screen_rect(&ctx.shared.borrow().gui, hwnd);
            let (style, room) = ctx.shared.borrow().gui.window(hwnd).map_or((0, 0), |w| (w.style, w.control.drop_height));
            let count = if list != hwnd { part_send(ctx, memory, list, 0x018B, 0, 0) as i32 } else { 0 };
            let integral = style & CBS_NOINTEGRALHEIGHT == 0;
            rect.bottom += match combo_min_visible(ctx, hwnd) {
                Some(_) if integral && count > 0 && style & 3 != CBS_SIMPLE => combo_drop_height(room, count, combo_list_item_height(ctx, hwnd), integral, combo_min_visible(ctx, hwnd)),
                _ => room,
            };
            let _ = gdi::write_rect(memory, lparam, rect);
            1
        }
        // CB_SETMINVISIBLE, CB_GETMINVISIBLE: comctl32 6's (#938); its
        // version 5 answers 0 and keeps nothing.
        0x1701 => match combo_min_visible(ctx, hwnd) {
            Some(_) if wparam as i32 > 0 => {
                if let Some(w) = ctx.shared.borrow_mut().gui.window_mut(hwnd) {
                    w.control.min_visible = wparam as i32;
                }
                1
            }
            _ => 0,
        },
        0x1702 => combo_min_visible(ctx, hwnd).map_or(0, |rows| rows as u32),
        // The focus is its edit's; a CBS_DROPDOWNLIST keeps it, and its
        // parent hears CBN_SETFOCUS and, when it goes, CBN_SELENDCANCEL
        // and CBN_KILLFOCUS (#861).
        WM_SETFOCUS => {
            if edit != 0 {
                set_focus(ctx, memory, edit);
            } else {
                notify_parent(ctx, memory, hwnd, CBN_SETFOCUS);
            }
            redraw(ctx, hwnd);
            0
        }
        WM_KILLFOCUS => {
            if edit == 0 {
                combo_lost_focus(ctx, memory, hwnd);
            }
            redraw(ctx, hwnd);
            0
        }
        // (Enter and Escape are a dropped list's, not the dialog's.)
        WM_GETDLGCODE => 0x1 | 0x80 | if dropped && matches!(wparam, 0x0D | 0x1B) { 0x4 } else { 0 },
        _ => def_window_proc(ctx, memory, hwnd, msg, wparam, lparam),
    }
}

// ── Scroll bar control ───────────────────────────────────────────────────

fn scrollbar_proc(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    hwnd: u32,
    msg: u32,
    wparam: u32,
    lparam: u32,
) -> u32 {
    let vertical = window_style(ctx, hwnd) & 0x1 != 0;
    match msg {
        WM_PAINT => {
            let ps = user::scratch(ctx, 80);
            let hdc = user::begin_paint(ctx, memory, hwnd, ps);
            let window = ctx.shared.borrow().gui.window(hwnd).cloned();
            if let Some(window) = window {
                let (cw, ch) = client_size(&window);
                let (min, max, pos, page) = window.scroll[0];
                // (A size box, SBS_SIZEBOX or SBS_SIZEGRIP, is the corner
                // between two bars with its grip: #859.)
                let size_box = window.style & (user::scrollinfo::SBS_SIZEBOX | user::scrollinfo::SBS_SIZEGRIP) != 0;
                with_client(ctx, hwnd, |p| {
                    if size_box {
                        let area = Rect::new(0, 0, cw, ch);
                        p.fill(area, crate::win32::theme::scroll_track());
                        crate::win32::theme::size_grip(p, area, crate::win32::theme::text_dim());
                    } else {
                        user::draw_scroll_bar_arrows(p, Rect::new(0, 0, cw, ch), vertical, min, max, pos, page, window.scroll_disabled[0])
                    }
                });
            }
            user::end_paint(ctx, hwnd, hdc);
            user::free_scratch(ctx, ps);
            0
        }
        WM_ERASEBKGND => 1,
        0x00E0 | 0x00E1 | 0x00E2 | 0x00E3 | 0x00E6 => {
            let mut shared = ctx.shared.borrow_mut();
            let Some(w) = shared.gui.window_mut(hwnd) else {
                return 0;
            };
            let entry = &mut w.scroll[0];
            let result = match msg {
                0x00E0 => {
                    let previous = entry.2;
                    entry.2 = (wparam as i32).clamp(entry.0, entry.1.max(entry.0));
                    previous as u32
                }
                0x00E1 => entry.2 as u32,
                0x00E2 | 0x00E6 => {
                    entry.0 = wparam as i32;
                    entry.1 = lparam as i32;
                    entry.2 = entry.2.clamp(entry.0, entry.1.max(entry.0));
                    0
                }
                _ => {
                    let (min, max) = (entry.0, entry.1);
                    drop(shared);
                    let _ = memory.write_u32(wparam, min as u32);
                    let _ = memory.write_u32(lparam, max as u32);
                    return 0;
                }
            };
            drop(shared);
            redraw(ctx, hwnd);
            result
        }
        WM_LBUTTONDOWN => {
            let (parent, window) = {
                let shared = ctx.shared.borrow();
                let Some(w) = shared.gui.window(hwnd) else {
                    return 0;
                };
                (w.parent, w.clone())
            };
            let (cw, ch) = client_size(&window);
            let length = if vertical { ch } else { cw };
            let along = if vertical { hi(lparam) } else { lo(lparam) };
            let (min, max, pos, page) = window.scroll[0];
            let arrow = user::SCROLL_SIZE.min(length / 2);
            // (An arrow EnableScrollBar disabled scrolls nothing, #859.)
            let disabled = window.scroll_disabled[0];
            if disabled == user::ESB_DISABLE_BOTH || (along < arrow && disabled & 1 != 0) || (along >= length - arrow && disabled & 2 != 0) {
                return 0;
            }
            let code = if along < arrow {
                0
            } else if along >= length - arrow {
                1
            } else if let Some((start, _)) = user::scroll_thumb(length, min, max, pos, page) {
                if along < start {
                    2
                } else {
                    3
                }
            } else {
                return 0;
            };
            let message = if vertical {
                user::WM_VSCROLL
            } else {
                user::WM_HSCROLL
            };
            // (The bar has the mouse while it is held, and lets it go
            // before SB_ENDSCROLL, #940, run 50496517569.)
            user::set_capture(ctx, memory, hwnd);
            send(ctx, memory, parent, message, code, hwnd);
            user::release_held_capture(ctx, memory, hwnd);
            send(ctx, memory, parent, message, 8, hwnd);
            0
        }
        _ => def_window_proc(ctx, memory, hwnd, msg, wparam, lparam),
    }
}

/// The rich edit control (RICHED32's `RICHEDIT` class) as a plain edit
/// control: text streamed in (plain or RTF) shows as plain text, and
/// formatting requests are accepted without effect.
pub(crate) fn rich_edit_proc(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    hwnd: u32,
    msg: u32,
    wparam: u32,
    lparam: u32,
) -> u32 {
    const EM_EXGETSEL: u32 = 0x434;
    const EM_STREAMIN: u32 = 0x449;
    const EM_SETBKGNDCOLOR: u32 = 0x443;
    match msg {
        EM_STREAMIN => {
            // EDITSTREAM { cookie, error, callback(cookie, buffer, size,
            // &read) }, in the process's layout: a 64-bit program's cookie
            // and callback are whole (#280).
            let view = crate::win32::x64::View::new(memory, &crate::win32::x64::EDITSTREAM, lparam);
            let cookie = view.get(memory, 0);
            let callback = view.get(memory, 2);
            let x64 = memory.ptr_size() == 8;
            let buffer = ctx.shared.borrow_mut().heap.alloc(4096 + 4).unwrap_or(0);
            let read_va = buffer + 4096;
            let mut data = Vec::new();
            for _ in 0..4096 {
                let _ = memory.write_u32(read_va, 0);
                let status = if x64 {
                    memory.call_guest_at(callback, &[cookie, u64::from(buffer), 4096, u64::from(read_va)]).map_or(1, |status| status as u32)
                } else {
                    memory.call_guest(callback as u32, &[cookie as u32, buffer, 4096, read_va]).unwrap_or(1)
                };
                let read = memory.read_u32(read_va).unwrap_or(0).min(4096);
                if status != 0 || read == 0 {
                    break;
                }
                data.extend(memory.read_bytes(buffer, read as usize).unwrap_or_default());
            }
            ctx.shared.borrow_mut().heap.free(buffer);
            let text = streamed_text(wparam, data);
            let copy = ctx.shared.borrow_mut().heap.alloc(text.len() as u32 + 1).unwrap_or(0);
            let _ = memory.write_bytes(copy, &[text.as_slice(), &[0]].concat());
            edit_proc(ctx, memory, hwnd, WM_SETTEXT, 0, copy);
            ctx.shared.borrow_mut().heap.free(copy);
            text.len() as u32
        }
        EM_EXGETSEL => {
            let _ = memory.write_bytes(lparam, &[0; 8]);
            0
        }
        // A rich edit's EM_POSFROMCHAR (POINTL* in wParam, the index in
        // lParam; the end of the text has a place too) and EM_CHARFROMPOS
        // (POINTL* in lParam, the index returned).
        0x00D6 => {
            let at = {
                let shared = ctx.shared.borrow();
                shared.gui.window(hwnd).map(|w| EditLayout::of(&shared, w).position(lparam as usize))
            };
            if let (Some((x, y)), true) = (at, wparam != 0) {
                let _ = memory.write_bytes(wparam, &[x.to_le_bytes(), y.to_le_bytes()].concat());
            }
            0
        }
        0x00D7 => {
            let point = memory.read_bytes(lparam, 8).unwrap_or_default();
            let coordinate = |at: usize| point.get(at..at + 4).map_or(0, |b| i32::from_le_bytes([b[0], b[1], b[2], b[3]]));
            let shared = ctx.shared.borrow();
            shared.gui.window(hwnd).map_or(0, |w| EditLayout::of(&shared, w).hit(coordinate(0), coordinate(4)).0 as u32)
        }
        EM_SETBKGNDCOLOR => {
            // wparam != 0: back to the system window colour.
            let color = (wparam == 0).then(|| gfx::colorref_to_rgb(lparam));
            let previous = ctx.shared.borrow_mut().gui.window_mut(hwnd).map(|w| {
                let previous = rich_background(w).unwrap_or_else(|| sys_color(5));
                w.props.retain(|(name, _)| name != RICH_BACKGROUND);
                if let Some(color) = color {
                    w.props.push((RICH_BACKGROUND.into(), color));
                }
                previous
            });
            redraw(ctx, hwnd);
            gfx::rgb_to_colorref(previous.unwrap_or_else(|| sys_color(5)))
        }
        // Rich edit messages (formatting, events, options, targets).
        0x435..=0x45F => match msg {
            0x444 | 0x448 => 1, // EM_SETCHARFORMAT, EM_SETTARGETDEVICE
            _ => 0,
        },
        _ => edit_proc(ctx, memory, hwnd, msg, wparam, lparam),
    }
}

/// The window property holding a rich edit control's EM_SETBKGNDCOLOR.
const RICH_BACKGROUND: &str = "OTW_RichBackground";

/// The background colour a rich edit control was given, if any.
fn rich_background(w: &crate::win32::GuestWindow) -> Option<gfx::Rgb> {
    w.props.iter().find(|(name, _)| name == RICH_BACKGROUND).map(|(_, color)| *color)
}

/// The text an EM_STREAMIN gave a rich edit control, as the control's ANSI
/// text: RTF reduced to its words, and UTF-16 (SF_UNICODE, or a
/// byte-order mark) converted.
fn streamed_text(format: u32, data: Vec<u8>) -> Vec<u8> {
    const SF_RTF: u32 = 2;
    const SF_UNICODE: u32 = 0x10;
    if format & SF_RTF != 0 || data.starts_with(b"{\\rtf") {
        return rtf_text(&data);
    }
    let bom = data.starts_with(&[0xFF, 0xFE]);
    if format & SF_UNICODE == 0 && !bom {
        return data;
    }
    let units: Vec<u16> = data[if bom { 2 } else { 0 }..]
        .chunks_exact(2)
        .map(|pair| u16::from_le_bytes([pair[0], pair[1]]))
        .collect();
    let text = crate::win32::unicode::wide_to_ansi(&units);
    if text.starts_with(b"{\\rtf") {
        rtf_text(&text)
    } else {
        text
    }
}

/// The text of an RTF document: control words dropped (`\par` and
/// `\line` as line breaks, `\tab`, `\'hh` characters), and the font,
/// colour and style tables and `{\* ...}` destinations skipped.
pub fn rtf_text(rtf: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut skip_depth: Option<usize> = None;
    let mut depth = 0usize;
    let mut i = 0;
    while i < rtf.len() {
        let byte = rtf[i];
        match byte {
            b'{' => {
                depth += 1;
                i += 1;
                if skip_depth.is_none() {
                    let rest = &rtf[i..];
                    let skipped = [b"\\*".as_slice(), b"\\fonttbl", b"\\colortbl", b"\\stylesheet", b"\\info", b"\\pict"];
                    if skipped.iter().any(|word| rest.starts_with(word)) {
                        skip_depth = Some(depth);
                    }
                }
            }
            b'}' => {
                if skip_depth == Some(depth) {
                    skip_depth = None;
                }
                depth = depth.saturating_sub(1);
                i += 1;
            }
            b'\\' => {
                i += 1;
                let Some(&next) = rtf.get(i) else { break };
                if !next.is_ascii_alphabetic() {
                    i += 1;
                    if skip_depth.is_some() {
                        continue;
                    }
                    match next {
                        b'\'' => {
                            let hex = rtf.get(i..i + 2).and_then(|h| u8::from_str_radix(std::str::from_utf8(h).ok()?, 16).ok());
                            if let Some(value) = hex {
                                out.push(value);
                            }
                            i += 2;
                        }
                        b'\\' | b'{' | b'}' => out.push(next),
                        b'~' => out.push(b' '),
                        _ => {}
                    }
                    continue;
                }
                let start = i;
                while rtf.get(i).is_some_and(u8::is_ascii_alphabetic) {
                    i += 1;
                }
                let word = &rtf[start..i];
                if rtf.get(i) == Some(&b'-') {
                    i += 1;
                }
                while rtf.get(i).is_some_and(u8::is_ascii_digit) {
                    i += 1;
                }
                if rtf.get(i) == Some(&b' ') {
                    i += 1;
                }
                if skip_depth.is_some() {
                    continue;
                }
                match word {
                    b"par" | b"line" => out.extend_from_slice(b"\r\n"),
                    b"tab" => out.push(b'\t'),
                    _ => {}
                }
            }
            b'\r' | b'\n' => i += 1,
            _ => {
                if skip_depth.is_none() {
                    out.push(byte);
                }
                i += 1;
            }
        }
    }
    out
}

/// Entry point for the Rust-backed control window procedures.
pub fn control_proc(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    name: &str,
    hwnd: u32,
    msg: u32,
    wparam: u32,
    lparam: u32,
) -> u32 {
    match name {
        "OTW_ButtonProc" => button_proc(ctx, memory, hwnd, msg, wparam, lparam),
        "OTW_StaticProc" => static_proc(ctx, memory, hwnd, msg, wparam, lparam),
        "OTW_EditProc" => edit_proc(ctx, memory, hwnd, msg, wparam, lparam),
        "OTW_RichEditProc" => rich_edit_proc(ctx, memory, hwnd, msg, wparam, lparam),
        "OTW_ListBoxProc" => listbox_proc(ctx, memory, hwnd, msg, wparam, lparam),
        "OTW_ComboBoxProc" => combo_proc(ctx, memory, hwnd, msg, wparam, lparam),
        "OTW_ScrollBarProc" => scrollbar_proc(ctx, memory, hwnd, msg, wparam, lparam),
        _ => def_window_proc(ctx, memory, hwnd, msg, wparam, lparam),
    }
}

// ── Dialogs ──────────────────────────────────────────────────────────────

const DWL_MSGRESULT: usize = 0;

/// DWLP_MSGRESULT is an LRESULT: 8 bytes in a 64-bit process (#282).
fn msg_result_size(ctx: &ApiContext) -> usize {
    if ctx.shared.borrow().x64 { 8 } else { 4 }
}

pub fn set_msg_result(ctx: &ApiContext, hwnd: u32, value: u32) {
    let size = msg_result_size(ctx);
    if let Some(w) = ctx.shared.borrow_mut().gui.window_mut(hwnd) {
        if w.extra.len() >= size {
            let value = crate::kernel::syscall::widen(value).to_le_bytes();
            w.extra[DWL_MSGRESULT..DWL_MSGRESULT + size].copy_from_slice(&value[..size]);
        }
    }
}

pub fn msg_result(ctx: &ApiContext, hwnd: u32) -> u32 {
    let size = msg_result_size(ctx);
    let value = ctx
        .shared
        .borrow()
        .gui
        .window(hwnd)
        .filter(|w| w.extra.len() >= size)
        .map(|w| {
            let mut bytes = [0u8; 8];
            bytes[..size].copy_from_slice(&w.extra[DWL_MSGRESULT..DWL_MSGRESULT + size]);
            u64::from_le_bytes(bytes)
        })
        .unwrap_or(0);
    // A 64-bit program's result whole.
    crate::win32::x64::give_back(ctx, value)
}

fn tab_controls(ctx: &ApiContext, dialog: u32) -> Vec<u32> {
    let shared = ctx.shared.borrow();
    user::children(&shared.gui, dialog)
        .into_iter()
        .rev()
        .filter(|h| {
            shared
                .gui
                .window(*h)
                .map(|w| w.style & WS_TABSTOP != 0 && w.visible && !w.disabled)
                .unwrap_or(false)
        })
        .collect()
}

pub fn def_dlg_proc(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    hwnd: u32,
    msg: u32,
    wparam: u32,
    lparam: u32,
) -> u32 {
    let dlg_proc = ctx
        .shared
        .borrow()
        .gui
        .window(hwnd)
        .map(|w| w.dlg_proc)
        .unwrap_or(0);
    if dlg_proc != 0 {
        set_msg_result(ctx, hwnd, 0);
        let handled =
            crate::win32::unicode::call_proc(ctx, memory, dlg_proc, hwnd, msg, wparam, lparam)
                .unwrap_or(0);
        if !is_window(ctx, hwnd) {
            return 0;
        }
        if handled != 0 {
            return match msg {
                WM_CTLCOLOREDIT..=WM_CTLCOLORSTATIC
                | 0x0132
                | WM_INITDIALOG
                | 0x0039
                | 0x002E
                | 0x002F
                | 0x0037 => handled,
                _ => msg_result(ctx, hwnd),
            };
        }
    }
    let is_msgbox = ctx
        .shared
        .borrow()
        .gui
        .window(hwnd)
        .map(|w| w.props.iter().any(|(k, _)| k == "otw_msgbox"))
        .unwrap_or(false);
    match msg {
        WM_CLOSE => {
            let cancel = dialog_item(ctx, hwnd, 2);
            send(ctx, memory, hwnd, WM_COMMAND, make_long(2, 0), cancel);
            0
        }
        // A leaf's dialog (the color dialog).
        WM_COMMAND if crate::win32::dlls::registry::dialog_command(ctx, &mut *memory, hwnd, lo(wparam) as u32, hi(wparam) as u32) => 0,
        // WM_SIZE: a sizable file dialog places its controls anew.
        0x0005 if crate::win32::filedlg::is_file_dialog(ctx, hwnd) => {
            crate::win32::filedlg::resized(ctx, memory, hwnd, wparam);
            0
        }
        // CDM_*: a file dialog's hook asks it.
        0x0464..=0x046A if crate::win32::filedlg::is_file_dialog(ctx, hwnd) => {
            crate::win32::filedlg::custom_message(ctx, memory, hwnd, msg, wparam, lparam).unwrap_or(0)
        }
        WM_COMMAND if crate::win32::filedlg::is_file_dialog(ctx, hwnd) => {
            crate::win32::filedlg::command(ctx, memory, hwnd, lo(wparam) as u32, hi(wparam) as u32);
            0
        }
        WM_COMMAND if is_msgbox => {
            if hi(wparam) == 0 {
                end_dialog(ctx, hwnd, lo(wparam) as u32);
            }
            0
        }
        WM_SETFOCUS => {
            let first = tab_controls(ctx, hwnd).first().copied();
            if let Some(first) = first {
                set_focus(ctx, memory, first);
            }
            0
        }
        WM_ERASEBKGND => {
            // As DefDlgProc: the brush the dialog answers WM_CTLCOLORDLG
            // with (a wizard page that wants white, say), else the class's.
            let brush = send(ctx, memory, hwnd, WM_CTLCOLORDLG, wparam, hwnd);
            let window = ctx.shared.borrow().gui.window(hwnd).cloned();
            match window {
                Some(window) if brush != 0 => {
                    let (cw, ch) = client_size(&window);
                    let fill = {
                        let shared = ctx.shared.borrow();
                        let attrs = shared.gdi.dcs.get(&wparam).map(|dc| dc.attrs.clone()).unwrap_or_default();
                        shared.gdi.fill_of(&attrs, brush)
                    };
                    gdi::with_dc(ctx, memory, wparam, |target, dctx| {
                        let device = dctx.rect(0, 0, cw, ch);
                        target.fill_rect(device, &fill, gfx::R2_COPYPEN, dctx.brush_origin(), dctx.mono);
                    });
                    1
                }
                _ => def_window_proc(ctx, memory, hwnd, msg, wparam, lparam),
            }
        }
        DM_GETDEFID => make_long(default_id(ctx, hwnd) as i32, DC_HASDEFID as i32),
        DM_SETDEFID => {
            // The new default push button looks it; the old one no more.
            let old = default_id(ctx, hwnd);
            let mut shared = ctx.shared.borrow_mut();
            for (id, kind) in [(old, 0), (wparam, 1)] {
                let control = shared.gui.windows.iter().find(|w| w.parent == hwnd && w.style & WS_CHILD != 0 && w.id == id).map(|w| w.hwnd);
                if let Some(w) = control.and_then(|c| shared.gui.window_mut(c)) {
                    if w.class.eq_ignore_ascii_case("Button") && w.style & 0xF <= 1 {
                        w.style = w.style & !0xF | kind;
                    }
                }
            }
            if let Some(w) = shared.gui.window_mut(hwnd) {
                w.props.retain(|(k, _)| k != "otw_defid");
                w.props.push(("otw_defid".into(), wparam));
            }
            1
        }
        0x0028 => {
            // WM_NEXTDLGCTL
            let target = if lparam & 0xFFFF != 0 {
                wparam
            } else {
                let controls = tab_controls(ctx, hwnd);
                // (The control the focus is in: a combo box's edit has
                // it for the combo, #861.)
                let focus = {
                    let shared = ctx.shared.borrow();
                    let mut focus = shared.gui.focus_hwnd;
                    while let Some(w) = shared.gui.window(focus).filter(|w| w.parent != hwnd && w.parent != 0 && w.style & WS_CHILD != 0) {
                        focus = w.parent;
                    }
                    focus
                };
                let position = controls.iter().position(|h| *h == focus).unwrap_or(0);
                if controls.is_empty() {
                    0
                } else if wparam != 0 {
                    controls[(position + controls.len() - 1) % controls.len()]
                } else {
                    controls[(position + 1) % controls.len()]
                }
            };
            if target != 0 {
                set_focus(ctx, memory, target);
            }
            0
        }
        WM_CTLCOLORDLG | WM_CTLCOLORSTATIC | WM_CTLCOLORBTN => {
            def_window_proc(ctx, memory, hwnd, msg, wparam, lparam)
        }
        _ => def_window_proc(ctx, memory, hwnd, msg, wparam, lparam),
    }
}

/// The id of a dialog's default push button: the one DM_SETDEFID named,
/// else the BS_DEFPUSHBUTTON among its controls, else IDOK (as Windows
/// starts every dialog).
fn default_id(ctx: &ApiContext, dialog: u32) -> u32 {
    let shared = ctx.shared.borrow();
    if let Some(id) = shared.gui.window(dialog).and_then(|w| w.props.iter().find(|(k, _)| k == "otw_defid").map(|(_, v)| *v)) {
        return id;
    }
    user::children(&shared.gui, dialog)
        .into_iter()
        .rev()
        .filter_map(|h| shared.gui.window(h))
        .find(|w| w.class.eq_ignore_ascii_case("Button") && w.style & 0xF == 1)
        .map(|w| w.id)
        .unwrap_or(1)
}

/// A dialog's control with the given id (0 if none).
pub fn dialog_item_of(ctx: &ApiContext, dialog: u32, id: u32) -> u32 {
    dialog_item(ctx, dialog, id)
}

/// A dialog's first control that takes the focus.
pub fn first_tab_stop(ctx: &ApiContext, dialog: u32) -> Option<u32> {
    tab_controls(ctx, dialog).first().copied()
}

/// Run a dialog's modal loop until EndDialog; returns its result.
pub fn run_modal_for(ctx: &ApiContext, memory: &mut dyn GuestMemory, dialog: u32, owner: u32) -> u32 {
    run_modal(ctx, memory, dialog, owner)
}

/// IsDialogMessage for the MSG at `message_va`.
pub fn is_dialog_message_for(ctx: &ApiContext, memory: &mut dyn GuestMemory, dialog: u32, message_va: u32) -> u32 {
    let message = user::read_message(memory, message_va);
    u32::from(is_dialog_message(ctx, memory, dialog, message))
}

fn dialog_item(ctx: &ApiContext, dialog: u32, id: u32) -> u32 {
    let shared = ctx.shared.borrow();
    shared
        .gui
        .windows
        .iter()
        .find(|w| w.parent == dialog && w.style & WS_CHILD != 0 && w.id == id)
        .map(|w| w.hwnd)
        .unwrap_or(0)
}

/// EndDialog for dialogs driven by Rust (common dialogs).
pub fn end_dialog_with(ctx: &ApiContext, dialog: u32, result: u32) {
    end_dialog(ctx, dialog, result);
}

fn end_dialog(ctx: &ApiContext, dialog: u32, result: u32) {
    if let Some(w) = ctx.shared.borrow_mut().gui.window_mut(dialog) {
        w.dlg_result = Some(result);
    }
}

/// The system font's dialog base units (horizontal, vertical), what
/// GetDialogBaseUnits gives and a dialog whose template names no font (no
/// DS_SETFONT) is laid out by: the System font's average width of
/// "A-Za-z" (their advances' sum / 52, rounded) and its height, 8 x 16 at
/// 96 dpi as on Windows (#545).
fn base_units() -> (i32, i32) {
    face_base_units(gfx::system_face())
}

/// A bitmap face's dialog base units, as GdiGetCharDimensions measures
/// them.
fn face_base_units(face: &gfx::FontFace) -> (i32, i32) {
    let sample = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz";
    let average = (face.text_width(sample) + 26) / 52;
    (average.max(1), face.height)
}

/// The dialog base units of a GDI font, as Windows' dialog manager takes
/// them from its template's font (GdiGetCharDimensions): the average
/// width of "A-Za-z" (their advances' sum / 52, rounded) and the font's
/// cell height (tmHeight). A TrueType font is measured with its face, a
/// raster one (MS Sans Serif, MS Shell Dlg) with OTW's bitmap face.
pub fn font_base_units(shared: &crate::win32::SharedState, font: u32) -> (i32, i32) {
    let font = EditFont::of(shared, font);
    (font.average.max(1), font.height.max(1))
}

/// A window's dialog base units: those its template's font gave it (fixed
/// when it was made, as Windows keeps them), else the default ones.
pub fn dialog_base_units(shared: &crate::win32::SharedState, hwnd: u32) -> (i32, i32) {
    shared.gui.window(hwnd).and_then(|w| w.dlg_base_units).unwrap_or_else(base_units)
}

/// Dialog units to pixels with base units `(bx, by)`, as MapDialogRect:
/// MulDiv(x, bx, 4) and MulDiv(y, by, 8), rounded half away from zero.
pub fn map_dialog_units(x: i32, y: i32, (bx, by): (i32, i32)) -> (i32, i32) {
    let mul_div = |value: i32, base: i32, div: i32| {
        let product = value * base;
        let half = div / 2;
        if product < 0 { (product - half) / div } else { (product + half) / div }
    };
    (mul_div(x, bx, 4), mul_div(y, by, 8))
}

/// DS_SETFONT: the template names its font.
pub const DS_SETFONT: u32 = 0x40;
/// DS_FIXEDSYS (with DS_SETFONT: DS_SHELLFONT).
pub const DS_FIXEDSYS: u32 = 0x08;
/// DS_SHELLFONT: the template's "MS Shell Dlg" is "MS Shell Dlg 2".
pub const DS_SHELLFONT: u32 = DS_SETFONT | DS_FIXEDSYS;

/// The point size a template gives to ask for the system's message font.
const MESSAGE_FONT_POINTS: u16 = 0x7FFF;

/// Whether a template's font is one a dialog can take: the message font
/// (0x7FFF points), or a named face of 1 to 72 points. IrfanView's setup
/// builds its templates in memory with DS_SETFONT, 21,152 points and no
/// face name; such a font is left alone and the dialog keeps OTW's default
/// font and base units, as all dialogs had before #510 (laid out by a font
/// of 28,203 pixels, its pages would not fit the screen).
pub fn usable_template_font(font: &TemplateFont) -> bool {
    font.point_size == MESSAGE_FONT_POINTS || (!font.face.is_empty() && (1..=72).contains(&font.point_size))
}

/// The LOGFONT of the font a template names, as Windows' dialog manager
/// creates it: the point size at 96 dpi (an em of MulDiv(points, 96, 72)
/// pixels), the template's weight, italic and charset; a point size of
/// 0x7FFF asks for the system's message font. With DS_SHELLFONT, "MS
/// Shell Dlg" is "MS Shell Dlg 2" (Windows 2000 and later), which
/// FontSubstitutes makes Tahoma; plain "MS Shell Dlg" is Microsoft Sans
/// Serif (learn.microsoft.com: "Using MS Shell Dlg and MS Shell Dlg 2").
pub fn template_logfont(style: u32, font: &TemplateFont) -> LogFont {
    let base = LogFont {
        height: 0,
        width: 0,
        escapement: 0,
        weight: 0,
        italic: false,
        underline: false,
        strike: false,
        charset: 1, // DEFAULT_CHARSET
        pitch: 0,
        quality: 0,
        face: Vec::new(),
    };
    if font.point_size == MESSAGE_FONT_POINTS {
        let (face, height) = user::MESSAGE_FONT;
        return LogFont { height, weight: 400, charset: 0, face: face.as_bytes().to_vec(), ..base };
    }
    let shell = style & DS_SHELLFONT == DS_SHELLFONT && font.face.eq_ignore_ascii_case(b"MS Shell Dlg");
    let face = if shell { b"MS Shell Dlg 2".to_vec() } else { font.face.clone() };
    let points = i32::from(font.point_size);
    LogFont {
        height: -((points * 96 + 36) / 72),
        weight: i32::from(font.weight),
        italic: font.italic,
        charset: font.charset,
        face,
        ..base
    }
}

fn read_sz_or_ord(
    memory: &mut dyn GuestMemory,
    cursor: &mut u32,
) -> (Option<u32>, Vec<u8>) {
    let (ordinal, units) = read_sz_or_ord_wide(memory, cursor);
    (ordinal, units.iter().map(|&unit| if unit <= 0xFF { unit as u8 } else { b'?' }).collect())
}

/// A template's string or ordinal, the string as the UTF-16 it is
/// (#677).
fn read_sz_or_ord_wide(
    memory: &mut dyn GuestMemory,
    cursor: &mut u32,
) -> (Option<u32>, Vec<u16>) {
    let first = memory
        .read_bytes(*cursor, 2)
        .map(|b| u16::from_le_bytes([b[0], b[1]]))
        .unwrap_or(0);
    if first == 0xFFFF {
        let ordinal = memory
            .read_bytes(*cursor + 2, 2)
            .map(|b| u16::from_le_bytes([b[0], b[1]]))
            .unwrap_or(0) as u32;
        *cursor += 4;
        return (Some(ordinal), Vec::new());
    }
    let mut text = Vec::new();
    for _ in 0..256 {
        let unit = memory
            .read_bytes(*cursor, 2)
            .map(|b| u16::from_le_bytes([b[0], b[1]]))
            .unwrap_or(0);
        *cursor += 2;
        if unit == 0 {
            break;
        }
        text.push(unit);
    }
    (None, text)
}

/// One control of a dialog template.
#[derive(Clone, Debug)]
pub struct TemplateItem {
    pub style: u32,
    pub ex_style: u32,
    pub x: i32,
    pub y: i32,
    pub cx: i32,
    pub cy: i32,
    pub id: u32,
    pub class: String,
    pub title: Vec<u8>,
    /// The title as UTF-16 when it says more than `title` (#677).
    pub title_wide: Vec<u16>,
    /// Creation data (the item's extra bytes), or 0.
    pub extra_va: u32,
}

/// The font a dialog template names (DS_SETFONT): its point size and
/// typeface, and in a `DLGTEMPLATEEX` its weight, italic and charset.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TemplateFont {
    pub point_size: u16,
    /// 0 (FW_DONTCARE) in a `DLGTEMPLATE`.
    pub weight: u16,
    pub italic: bool,
    /// DEFAULT_CHARSET (1) in a `DLGTEMPLATE`.
    pub charset: u8,
    pub face: Vec<u8>,
}

/// A dialog template (`DLGTEMPLATE` or `DLGTEMPLATEEX`), in dialog units.
#[derive(Clone, Debug)]
pub struct DialogTemplate {
    pub style: u32,
    pub ex_style: u32,
    pub x: i32,
    pub y: i32,
    pub cx: i32,
    pub cy: i32,
    pub class: Option<String>,
    pub title: Vec<u8>,
    /// The title as UTF-16 when it says more than `title` (#677).
    pub title_wide: Vec<u16>,
    /// Its font, when its style has DS_SETFONT.
    pub font: Option<TemplateFont>,
    pub items: Vec<TemplateItem>,
}

/// Parse a dialog template in guest memory, either format.
pub fn parse_template(memory: &mut dyn GuestMemory, template: u32) -> Option<DialogTemplate> {
    let read16 = |memory: &mut dyn GuestMemory, va: u32| memory.read_bytes(va, 2).map(|b| u16::from_le_bytes([b[0], b[1]])).unwrap_or(0);
    let extended = read16(memory, template) == 1 && read16(memory, template + 2) == 0xFFFF;
    let (style, ex_style, header) = if extended {
        (memory.read_u32(template + 12)?, memory.read_u32(template + 8)?, template + 16)
    } else {
        (memory.read_u32(template)?, memory.read_u32(template + 4)?, template + 8)
    };
    let item_count = read16(memory, header) as u32;
    let x = read16(memory, header + 2) as i16 as i32;
    let y = read16(memory, header + 4) as i16 as i32;
    let cx = read16(memory, header + 6) as i16 as i32;
    let cy = read16(memory, header + 8) as i16 as i32;
    let mut cursor = header + 10;
    let _menu = read_sz_or_ord(memory, &mut cursor);
    let (class_ord, class_name) = read_sz_or_ord(memory, &mut cursor);
    let (_, title) = read_sz_or_ord_wide(memory, &mut cursor);
    let (title, title_wide) = template_text(title);
    let font = (style & DS_SETFONT != 0).then(|| {
        // DS_SETFONT: point size (and weight, italic, charset), typeface.
        let point_size = read16(memory, cursor);
        let (weight, italic, charset) = if extended {
            let bytes = memory.read_bytes(cursor + 4, 2).unwrap_or_else(|| vec![0, 1]);
            (read16(memory, cursor + 2), bytes[0] != 0, bytes[1])
        } else {
            (0, false, 1)
        };
        cursor += if extended { 6 } else { 2 };
        let (_, face) = read_sz_or_ord(memory, &mut cursor);
        TemplateFont { point_size, weight, italic, charset, face }
    });
    let class = match (class_ord, class_name.is_empty()) {
        (Some(_), _) | (None, true) => None,
        (None, false) => Some(String::from_utf8_lossy(&class_name).into_owned()),
    };
    let mut items = Vec::new();
    for _ in 0..item_count.min(256) {
        // Items are DWORD aligned.
        cursor = (cursor + 3) & !3;
        let (item_style, item_ex, geometry, id, next) = if extended {
            // helpID, exStyle, style, x, y, cx, cy, DWORD id
            (memory.read_u32(cursor + 8)?, memory.read_u32(cursor + 4)?, cursor + 12, memory.read_u32(cursor + 20)?, cursor + 24)
        } else {
            (memory.read_u32(cursor)?, memory.read_u32(cursor + 4)?, cursor + 8, read16(memory, cursor + 16) as u32, cursor + 18)
        };
        let ix = read16(memory, geometry) as i16 as i32;
        let iy = read16(memory, geometry + 2) as i16 as i32;
        let icx = read16(memory, geometry + 4) as i16 as i32;
        let icy = read16(memory, geometry + 6) as i16 as i32;
        cursor = next;
        let (class_ord, class_text) = read_sz_or_ord(memory, &mut cursor);
        let (title_ord, title_text) = read_sz_or_ord_wide(memory, &mut cursor);
        let extra = read16(memory, cursor) as u32;
        let extra_va = if extra > 0 { cursor + 2 } else { 0 };
        cursor += 2 + extra;
        let class = match class_ord {
            Some(0x80) => "Button".to_string(),
            Some(0x81) => "Edit".to_string(),
            Some(0x82) => "Static".to_string(),
            Some(0x83) => "ListBox".to_string(),
            Some(0x84) => "ScrollBar".to_string(),
            Some(0x85) => "ComboBox".to_string(),
            Some(other) => format!("#{other}"),
            None => String::from_utf8_lossy(&class_text).into_owned(),
        };
        // A resource ordinal title (an icon or bitmap of a static) is kept
        // as "#id" text, as Windows passes it to the control.
        let (title, title_wide) = match title_ord {
            Some(ordinal) => (format!("#{ordinal}").into_bytes(), Vec::new()),
            None => template_text(title_text),
        };
        items.push(TemplateItem { style: item_style, ex_style: item_ex, x: ix, y: iy, cx: icx, cy: icy, id, class, title, title_wide, extra_va });
    }
    Some(DialogTemplate { style, ex_style, x, y, cx, cy, class, title, title_wide, font, items })
}

/// A template's text (UTF-16, as templates hold it) as a window takes it:
/// its ANSI form and, when it says more, the text itself (#677). The
/// ANSI form is Latin-1 with '?' for the rest, as before.
fn template_text(units: Vec<u16>) -> (Vec<u8>, Vec<u16>) {
    let ansi: Vec<u8> = units.iter().map(|&unit| if unit <= 0xFF { unit as u8 } else { b'?' }).collect();
    let wide = if crate::win32::unicode::ansi_to_wide(&ansi) == units { Vec::new() } else { units };
    (ansi, wide)
}

/// Size in pixels of dialog units of the system font (a dialog with no
/// DS_SETFONT).
pub fn dialog_units_to_pixels(x: i32, y: i32) -> (i32, i32) {
    map_dialog_units(x, y, base_units())
}

/// Create a dialog from a DLGTEMPLATE or DLGTEMPLATEEX in guest memory.
pub fn create_dialog(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    instance: u32,
    template: u32,
    owner: u32,
    dlg_proc: u32,
    param: u32,
) -> u32 {
    match parse_template(memory, template) {
        Some(template) => create_dialog_from(ctx, memory, instance, &template, owner, dlg_proc, param),
        None => 0,
    }
}

/// The window styles of a dialog made from a template with `style` and
/// `ex_style`: DS_MODALFRAME adds a dialog frame; DS_CONTROL (a dialog
/// inside another, like a wizard page) loses its caption and system menu
/// and lets the parent tab into it.
fn dialog_styles(style: u32, ex_style: u32) -> (u32, u32) {
    const DS_MODALFRAME: u32 = 0x80;
    const DS_CONTROL: u32 = 0x400;
    const WS_SYSMENU: u32 = 0x0008_0000;
    const WS_EX_CONTROLPARENT: u32 = 0x0001_0000;
    let mut window_style = style & !WS_VISIBLE;
    let mut ex = ex_style;
    if style & DS_MODALFRAME != 0 {
        window_style |= user::WS_DLGFRAME;
        ex |= user::WS_EX_DLGMODALFRAME;
    }
    if style & DS_CONTROL != 0 {
        window_style &= !(user::WS_CAPTION | WS_SYSMENU);
        ex |= WS_EX_CONTROLPARENT;
    }
    (window_style, ex)
}

/// Create a dialog from a parsed template.
#[allow(clippy::too_many_arguments)]
pub fn create_dialog_from(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    instance: u32,
    template: &DialogTemplate,
    owner: u32,
    dlg_proc: u32,
    param: u32,
) -> u32 {
    let DialogTemplate { style, ex_style, x, y, cx, cy, .. } = *template;
    let title = template.title.clone();
    // The template's font (DS_SETFONT), which its controls are given and
    // whose base units scale its dialog units. A template that names a
    // font no dialog could take gets MS Sans Serif 8 in its place; one
    // that names none (no DS_SETFONT) is in the System font, as on
    // Windows: the system font's base units (GetDialogBaseUnits) and no
    // WM_SETFONT to it or its controls (#545).
    let template_font = template.font.as_ref().filter(|font| usable_template_font(font));
    let font = match (template_font, &template.font) {
        (Some(font), _) => ctx.shared.borrow_mut().gdi.insert(GdiObject::Font(template_logfont(style, font))),
        (None, Some(_)) => ctx.shared.borrow_mut().gdi.insert(GdiObject::Font(LogFont {
            height: -11,
            width: 0,
            escapement: 0,
            weight: 400,
            italic: false,
            underline: false,
            strike: false,
            charset: 0,
            pitch: 0x22,
            quality: 0,
            face: b"MS Sans Serif".to_vec(),
        })),
        (None, None) => 0,
    };
    let units = if font != 0 { font_base_units(&ctx.shared.borrow(), font) } else { base_units() };
    let to_px = |x: i32, y: i32| map_dialog_units(x, y, units);
    let (width, height) = to_px(cx, cy);
    let (window_style, ex) = dialog_styles(style, ex_style);
    let (l, t, r, b) = user::nc_insets_for(window_style, ex, false);
    let (owner_x, owner_y) = if owner != 0 {
        user::client_screen_origin(&ctx.shared.borrow().gui, owner)
    } else {
        (0, 0)
    };
    let (sw, sh) = ctx.shared.borrow().gui.screen;
    let full_w = width + l + r;
    let full_h = height + t + b;
    let (mut px, mut py) = if window_style & WS_CHILD != 0 {
        to_px(x, y)
    } else {
        let (dx, dy) = to_px(x, y);
        (owner_x + dx, owner_y + dy)
    };
    if style & 0x800 != 0 || (window_style & WS_CHILD == 0 && x == 0 && y == 0) {
        // DS_CENTER (and the common 0,0 template) centre over the owner.
        let area = if owner != 0 {
            user::window_screen_rect(&ctx.shared.borrow().gui, owner)
        } else {
            Rect::new(0, 0, sw, sh)
        };
        px = area.left + (area.width() - full_w) / 2;
        py = area.top + (area.height() - full_h) / 2;
    }
    px = px.clamp(0, (sw - full_w).max(0));
    py = py.clamp(0, (sh - full_h).max(0));
    let class = template.class.clone().unwrap_or_else(|| "#32770".to_string());
    let hwnd = user::create_window(
        ctx,
        memory,
        CreateParams {
            ex_style: ex,
            class,
            title: title.clone(),
            title_wide: (!template.title_wide.is_empty()).then(|| template.title_wide.clone()),
            wide: crate::win32::unicode::is_unicode_proc(ctx, dlg_proc),
            style: window_style,
            x: px,
            y: py,
            width: full_w,
            height: full_h,
            parent: owner,
            instance,
            param,
            ..CreateParams::default()
        },
    );
    if hwnd == 0 {
        return 0;
    }
    {
        let mut shared = ctx.shared.borrow_mut();
        let x64 = shared.x64;
        if let Some(w) = shared.gui.window_mut(hwnd) {
            w.dlg_proc = dlg_proc;
            w.dlg_lparam = param;
            // DLGWINDOWEXTRA: DWLP_MSGRESULT, DWLP_DLGPROC and DWLP_USER, a
            // pointer apart (a 64-bit process's DWLP_DLGPROC is read from
            // `dlg_proc`, `x64::window_long_ptr`).
            let size = if x64 { 48 } else { 12 };
            if w.extra.len() < size {
                w.extra.resize(size, 0);
            }
            if !x64 {
                w.extra[4..8].copy_from_slice(&dlg_proc.to_le_bytes());
            }
            w.font = font;
            w.dlg_base_units = Some(units);
        }
    }
    // Windows sends the dialog its font before its controls are made.
    if template_font.is_some() {
        send(ctx, memory, hwnd, WM_SETFONT, font, 0);
        if !is_window(ctx, hwnd) {
            return 0;
        }
    }
    for item in &template.items {
        let (item_x, item_y) = to_px(item.x, item.y);
        let (item_cx, item_cy) = to_px(item.cx, item.cy);
        let child = user::create_window(
            ctx,
            memory,
            CreateParams {
                ex_style: item.ex_style,
                class: item.class.clone(),
                title: item.title.clone(),
                // (Its text whole, a Unicode dialog's controls Unicode,
                // #675, #677.)
                title_wide: (!item.title_wide.is_empty()).then(|| item.title_wide.clone()),
                wide: crate::win32::unicode::is_unicode_proc(ctx, dlg_proc),
                style: item.style | WS_CHILD,
                x: item_x,
                y: item_y,
                width: item_cx,
                height: item_cy,
                parent: hwnd,
                menu: item.id,
                instance,
                param: item.extra_va,
                ..CreateParams::default()
            },
        );
        if child != 0 && font != 0 {
            send(ctx, memory, child, WM_SETFONT, font, 0);
        }
    }
    let first = tab_controls(ctx, hwnd).first().copied().unwrap_or(0);
    let focus_default = send(ctx, memory, hwnd, WM_INITDIALOG, first, param);
    if !is_window(ctx, hwnd) {
        return 0;
    }
    if style & WS_VISIBLE != 0 {
        show_window(ctx, memory, hwnd, 5);
    }
    if focus_default != 0 && first != 0 {
        // (A dialog made hidden is activated here, hidden as it is: its
        // WM_WINDOWPOSCHANGING 0x0003 right after WM_INITDIALOG. #882.)
        set_focus(ctx, memory, first);
    } else if focus_default != 0 && style & WS_CHILD == 0 {
        // No control takes the focus: the dialog itself does.
        set_focus(ctx, memory, hwnd);
    }
    hwnd
}

/// Run a modal loop until EndDialog is called for `dialog`.
fn run_modal(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    dialog: u32,
    owner: u32,
) -> u32 {
    let owner_top = if owner != 0 {
        ctx.shared
            .borrow()
            .gui
            .top_level_for(owner)
            .unwrap_or(owner)
    } else {
        0
    };
    let owner_was_enabled = owner_top != 0
        && ctx
            .shared
            .borrow()
            .gui
            .window(owner_top)
            .map(|w| !w.disabled)
            .unwrap_or(false);
    if owner_was_enabled {
        if let Some(w) = ctx.shared.borrow_mut().gui.window_mut(owner_top) {
            w.disabled = true;
        }
    }
    let visible = ctx
        .shared
        .borrow()
        .gui
        .window(dialog)
        .map(|w| w.visible)
        .unwrap_or(false);
    if !visible
        && ctx
            .shared
            .borrow()
            .gui
            .window(dialog)
            .map(|w| w.dlg_result.is_none())
            .unwrap_or(false)
    {
        show_window(ctx, memory, dialog, 5);
    }
    let mut result = u32::MAX;
    loop {
        if let Some(value) = ctx
            .shared
            .borrow()
            .gui
            .window(dialog)
            .and_then(|w| w.dlg_result)
        {
            result = value;
            break;
        }
        if !is_window(ctx, dialog) || memory.stopping() {
            break;
        }
        if !user::interactive(ctx, memory) {
            // Headless: there is nobody to press a button.
            eprintln!("[user] modal dialog {dialog:#x} has no host input; cancelling");
            result = 2;
            break;
        }
        let Some(message) = user::fetch_message(ctx, memory, 0, 0, 0, true, true) else {
            continue;
        };
        if message.message == user::WM_QUIT {
            user::post(ctx, 0, user::WM_QUIT, message.wparam, 0);
            ctx.shared.borrow_mut().gui.quit = true;
            break;
        }
        dialog_loop_message(ctx, memory, dialog, message);
    }
    if owner_was_enabled {
        if let Some(w) = ctx.shared.borrow_mut().gui.window_mut(owner_top) {
            w.disabled = false;
        }
    }
    user::destroy_window(ctx, memory, dialog);
    if owner_top != 0 && is_window(ctx, owner_top) {
        user::activate(ctx, memory, owner_top, 1);
    }
    result
}

/// A message a dialog's modal loop took: the thread's message filter
/// hooks first (MSGF_DIALOGBOX, as IsDialogMessage asks them, #802), then
/// the dialog's keys, else translated and dispatched.
pub(crate) fn dialog_loop_message(ctx: &ApiContext, memory: &mut dyn GuestMemory, dialog: u32, message: GuestMessage) {
    if crate::win32::inputhook::filter_message(ctx, memory, crate::win32::inputhook::MSGF_DIALOGBOX, message) {
        return;
    }
    if !is_dialog_message(ctx, memory, dialog, message) {
        translate_and_dispatch(ctx, memory, message);
    }
}

fn translate_and_dispatch(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    message: GuestMessage,
) {
    if message.message == WM_KEYDOWN || message.message == user::WM_SYSKEYDOWN {
        let mut shared = ctx.shared.borrow_mut();
        user::post_key_chars(&mut shared.gui, message.hwnd, None);
    }
    user::dispatch_message(ctx, memory, message);
}

/// IsDialogMessage: keyboard navigation inside a dialog.
/// A property sheet's own keys (#732), as its message loop and
/// PSM_ISDIALOGMESSAGE take them before the dialog's: Ctrl+Tab and
/// Ctrl+PgDn select the next page, Ctrl+Shift+Tab and Ctrl+PgUp the one
/// before, round the ends (PSM_SETCURSEL, which asks the current page to
/// let go). A sheet is the dialog holding a visible tab control with the
/// sheet's id (0x3020); a wizard's is hidden.
fn property_sheet_key(ctx: &ApiContext, memory: &mut dyn GuestMemory, dialog: u32, vk: u32) -> bool {
    const ID_TABS: u32 = 0x3020;
    const PSM_SETCURSEL: u32 = 0x465;
    let (ctrl, shift) = {
        let keys = &ctx.shared.borrow().gui.keys;
        (keys[0x11] & 0x80 != 0, keys[0x10] & 0x80 != 0)
    };
    let Some(step) = sheet_key_step(vk, ctrl, shift) else {
        return false;
    };
    let tabs = dialog_item(ctx, dialog, ID_TABS);
    let shown = ctx.shared.borrow().gui.window(tabs).is_some_and(|w| w.visible && w.class.eq_ignore_ascii_case("SysTabControl32"));
    if !shown {
        return false;
    }
    // TCM_GETITEMCOUNT, TCM_GETCURSEL.
    let count = send(ctx, memory, tabs, 0x1304, 0, 0) as i32;
    let current = send(ctx, memory, tabs, 0x130B, 0, 0) as i32;
    if count <= 1 || current < 0 {
        return count > 0;
    }
    send(ctx, memory, dialog, PSM_SETCURSEL, next_sheet_page(current, count, step) as u32, 0);
    true
}

/// Which way a key moves through a property sheet's pages: Ctrl+Tab and
/// Ctrl+PgDn forward, Ctrl+Shift+Tab and Ctrl+PgUp back; None for others.
fn sheet_key_step(vk: u32, ctrl: bool, shift: bool) -> Option<i32> {
    match vk {
        0x09 if ctrl => Some(if shift { -1 } else { 1 }),
        0x22 if ctrl => Some(1),
        0x21 if ctrl => Some(-1),
        _ => None,
    }
}

/// The page `step` from `current` of `count`, round the ends.
fn next_sheet_page(current: i32, count: i32, step: i32) -> i32 {
    (current + step).rem_euclid(count)
}

fn is_dialog_message(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    dialog: u32,
    message: GuestMessage,
) -> bool {
    if message.hwnd != dialog && !is_descendant(&ctx.shared.borrow().gui, message.hwnd, dialog) {
        return false;
    }
    let dialog = msg_destination(ctx, dialog);
    if message.message == WM_KEYDOWN && property_sheet_key(ctx, memory, dialog, message.wparam) {
        return true;
    }
    if message.message == WM_KEYDOWN {
        let code = key_dlg_code(ctx, memory, message);
        match message.wparam {
            0x09 if code & 0x4 == 0 && code & 0x2 == 0 => {
                let shift = ctx.shared.borrow().gui.keys[0x10] & 0x80 != 0;
                send(ctx, memory, dialog, 0x0028, shift as u32, 0);
                ctx.shared
                    .borrow_mut()
                    .gui
                    .pending_chars
                    .retain(|m| m.hwnd != message.hwnd);
                return true;
            }
            0x0D if code & DLGC_WANTMESSAGE == 0 => {
                // Enter (Windows' IsDialogMessage): a focused push button
                // of the dialog is pressed; else the default button
                // DM_GETDEFID names, if it is enabled; else IDOK.
                let focus = ctx.shared.borrow().gui.focus_hwnd;
                let inside = focus != 0 && is_descendant(&ctx.shared.borrow().gui, focus, dialog);
                let focus_push = inside && send(ctx, memory, focus, WM_GETDLGCODE, 0, 0) & (DLGC_DEFPUSHBUTTON | DLGC_UNDEFPUSHBUTTON) != 0;
                let command = if focus_push {
                    let id = ctx.shared.borrow().gui.window(focus).map(|w| w.id).unwrap_or(1);
                    Some((id, focus))
                } else {
                    let defid = send(ctx, memory, dialog, DM_GETDEFID, 0, 0);
                    if hi(defid) as u32 == DC_HASDEFID {
                        let id = lo(defid) as u32;
                        let control = dialog_item(ctx, dialog, id);
                        let enabled = control == 0 || ctx.shared.borrow().gui.window(control).is_some_and(|w| !w.disabled);
                        enabled.then_some((id, control))
                    } else {
                        Some((1, dialog_item(ctx, dialog, 1)))
                    }
                };
                ctx.shared
                    .borrow_mut()
                    .gui
                    .pending_chars
                    .retain(|m| m.hwnd != message.hwnd);
                if let Some((id, control)) = command {
                    send(ctx, memory, dialog, WM_COMMAND, make_long(id as i32, 0), control);
                }
                return true;
            }
            // Escape cancels the dialog, unless the control wants it (a
            // list view's label edit, #532: DLGC_WANTALLKEYS).
            0x1B if code & DLGC_WANTMESSAGE == 0 => {
                let control = dialog_item(ctx, dialog, 2);
                ctx.shared
                    .borrow_mut()
                    .gui
                    .pending_chars
                    .retain(|m| m.hwnd != message.hwnd);
                send(ctx, memory, dialog, WM_COMMAND, make_long(2, 0), control);
                return true;
            }
            0x25..=0x28 if code & 0x1 == 0 => {
                // Arrow keys move within a radio/button group.
                let focus = ctx.shared.borrow().gui.focus_hwnd;
                let group = radio_group(ctx, dialog, focus);
                if let Some(position) = group.iter().position(|h| *h == focus) {
                    let next = if matches!(message.wparam, 0x25 | 0x26) {
                        (position + group.len() - 1) % group.len()
                    } else {
                        (position + 1) % group.len()
                    };
                    set_focus(ctx, memory, group[next]);
                    if window_style(ctx, group[next]) & 0xF == 9 {
                        button_click(ctx, memory, group[next]);
                    }
                }
                return true;
            }
            _ => {}
        }
    }
    // A character the focused control does not take (or any with Alt
    // held) is a mnemonic: the control whose text marks it with & acts.
    let plain_mnemonic = message.message == WM_CHAR
        && message.wparam != 0x09
        && (message.hwnd == dialog
            || send(ctx, memory, message.hwnd, WM_GETDLGCODE, message.wparam, 0) & (DLGC_WANTCHARS | DLGC_WANTMESSAGE) == 0);
    if (message.message == WM_SYSCHAR || plain_mnemonic) && dialog_accelerator(ctx, memory, dialog, message.hwnd, message.wparam) {
        return true;
    }
    translate_and_dispatch(ctx, memory, message);
    true
}

/// WM_GETDLGCODE of the control a key went to, asked as Windows'
/// IsDialogMessage asks it: the key in wParam and its MSG in lParam. A
/// SysLink wants Tab only while it has a link to go on to (#991).
fn key_dlg_code(ctx: &ApiContext, memory: &mut dyn GuestMemory, message: GuestMessage) -> u32 {
    let va = user::scratch(ctx, 48);
    if va != 0 {
        let view = crate::win32::x64::View::new(memory, &crate::win32::x64::MSG, va);
        for (index, value) in [message.hwnd, message.message, message.wparam, message.lparam, 0, 0, 0].into_iter().enumerate() {
            view.set(memory, index, value);
        }
    }
    let code = send(ctx, memory, message.hwnd, WM_GETDLGCODE, message.wparam, va);
    user::free_scratch(ctx, va);
    code
}

/// The dialog IsDialogMessage works for (Windows' DIALOG_FindMsgDestination):
/// a dialog made a control of another (DS_CONTROL: a wizard's page, a
/// property sheet's) hands it on to the dialog it is in, so Tab, Enter
/// and mnemonics take in the whole window. nsDialogs' pages run
/// IsDialogMessage on the page; Enter must press the wizard's Finish.
fn msg_destination(ctx: &ApiContext, mut dialog: u32) -> u32 {
    let shared = ctx.shared.borrow();
    for _ in 0..16 {
        let Some(window) = shared.gui.window(dialog) else { break };
        if window.style & DS_CONTROL == 0 || window.style & WS_CHILD == 0 || window.parent == 0 {
            break;
        }
        let parent_is_dialog = shared.gui.window(window.parent).is_some_and(|p| p.class == "#32770" || p.dlg_proc != 0);
        if !parent_is_dialog {
            break;
        }
        dialog = window.parent;
    }
    dialog
}

const DS_CONTROL: u32 = 0x0400;
const DLGC_WANTMESSAGE: u32 = 0x0004;
const DLGC_WANTCHARS: u32 = 0x0080;
const DLGC_STATIC: u32 = 0x0100;
const DLGC_BUTTON: u32 = 0x2000;
const BM_CLICK: u32 = 0x00F5;
const DLGC_DEFPUSHBUTTON: u32 = 0x0010;
const DLGC_UNDEFPUSHBUTTON: u32 = 0x0020;
const DM_GETDEFID: u32 = 0x0400;
const DM_SETDEFID: u32 = 0x0401;
/// DM_GETDEFID's high word when the dialog has a default button.
const DC_HASDEFID: u32 = 0x534B;

/// The character a control's text marks with `&` (the first `&` that is
/// not doubled), in upper case.
fn mnemonic_of(text: &str) -> Option<char> {
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        if c == '&' {
            match chars.next() {
                Some('&') => continue,
                Some(m) => return m.to_uppercase().next(),
                None => return None,
            }
        }
    }
    None
}

/// The windows of `parent` a mnemonic can reach, in the order
/// IsDialogMessage looks through them: each visible, enabled child, then
/// its own children (a page inside a wizard), in creation order.
fn mnemonic_candidates(gui: &crate::win32::GuiState, parent: u32, out: &mut Vec<u32>) {
    for child in user::children(gui, parent).into_iter().rev() {
        if gui.window(child).is_some_and(|w| w.visible && !w.disabled) {
            out.push(child);
            mnemonic_candidates(gui, child, out);
        }
    }
}

/// IsDialogMessage's mnemonics (Windows' DIALOG_IsAccelerator): from the
/// control after `from` on, round the dialog, the first visible, enabled
/// button or label whose text marks `ch` with `&`. A button is clicked
/// (BM_CLICK, after taking the focus as a click gives it); a label (or a
/// group box) moves the focus to the next control after it that takes the
/// focus. Hidden controls do not count: a window that shows and hides
/// pages of controls (WiX's installer has a "&Close" on several, #36)
/// must press the one on show.
fn dialog_accelerator(ctx: &ApiContext, memory: &mut dyn GuestMemory, dialog: u32, from: u32, ch: u32) -> bool {
    // (IsDialogMessageA's character is in the code page, #691.)
    let ch = if ch > 0xFFFF { ch } else { u32::from(char_unit(ctx, dialog, ch)) };
    let Some(wanted) = char::from_u32(ch).filter(|c| *c != '\0').and_then(|c| c.to_uppercase().next()) else {
        return false;
    };
    let order = {
        let mut order = Vec::new();
        mnemonic_candidates(&ctx.shared.borrow().gui, dialog, &mut order);
        order
    };
    let start = order.iter().position(|h| *h == from).map(|p| p + 1).unwrap_or(0);
    for index in 0..order.len() {
        let control = order[(start + index) % order.len()];
        let text = ctx.shared.borrow().gui.window(control).map(|w| w.title.clone()).unwrap_or_default();
        if mnemonic_of(&text) != Some(wanted) {
            continue;
        }
        let code = send(ctx, memory, control, WM_GETDLGCODE, 0, 0);
        if code & (DLGC_BUTTON | DLGC_STATIC) == 0 {
            continue;
        }
        if code & DLGC_STATIC != 0 || window_style(ctx, control) & 0xF == 7 {
            let next = (1..order.len())
                .map(|step| order[(start + index + step) % order.len()])
                .find(|h| window_style(ctx, *h) & WS_TABSTOP != 0);
            if let Some(next) = next {
                set_focus(ctx, memory, next);
            }
        } else {
            set_focus(ctx, memory, control);
            send(ctx, memory, control, BM_CLICK, 0, 0);
        }
        return true;
    }
    false
}

/// Break lines longer than `max_width` at spaces (or anywhere, for one
/// overlong word).
pub fn wrap_text(width: impl Fn(&[u16]) -> i32, text: &[u16], max_width: i32) -> Vec<u16> {
    let (newline, space) = (u16::from(b'\n'), u16::from(b' '));
    let mut out = Vec::with_capacity(text.len());
    for (index, line) in text.split(|u| *u == newline).enumerate() {
        if index > 0 {
            out.push(newline);
        }
        let line = line.strip_suffix(&[u16::from(b'\r')]).unwrap_or(line);
        let mut current: Vec<u16> = Vec::new();
        for word in line.split(|u| *u == space) {
            let candidate = if current.is_empty() { word.to_vec() } else { [current.as_slice(), &[space], word].concat() };
            if width(&candidate) <= max_width || current.is_empty() {
                current = candidate;
            } else {
                out.extend_from_slice(&current);
                out.push(newline);
                current = word.to_vec();
            }
        }
        out.extend_from_slice(&current);
    }
    out
}

/// The system icon (IDI_*) a message box of type `kind` shows: MB_ICONHAND
/// (MB_ICONSTOP, MB_ICONERROR) the stop sign, MB_ICONQUESTION the
/// question mark, MB_ICONEXCLAMATION (MB_ICONWARNING) the warning
/// triangle, MB_ICONASTERISK (MB_ICONINFORMATION) the "i".
fn message_box_icon(kind: u32) -> Option<u32> {
    match kind & 0xF0 {
        0x10 => Some(32513), // IDI_HAND
        0x20 => Some(32514), // IDI_QUESTION
        0x30 => Some(32515), // IDI_EXCLAMATION
        0x40 => Some(32516), // IDI_ASTERISK
        _ => None,
    }
}

/// A message box's icon control, as Windows makes it: an SS_ICON static
/// (id 20) at the left of the text, for the system icon
/// [`message_box_icon`] names. `None` for a box without an icon.
fn message_box_icon_params(dialog: u32, kind: u32) -> Option<(CreateParams, u32)> {
    let id = message_box_icon(kind)?;
    let params = CreateParams {
        class: "Static".into(),
        style: WS_CHILD | WS_VISIBLE | 0x3, // SS_ICON
        x: 18,
        y: 16,
        width: 32,
        height: 32,
        parent: dialog,
        menu: 20,
        ..CreateParams::default()
    };
    Some((params, id))
}

/// Make the message box's icon control and give it its system icon.
fn add_message_box_icon(ctx: &ApiContext, memory: &mut dyn GuestMemory, dialog: u32, kind: u32) {
    let Some((params, id)) = message_box_icon_params(dialog, kind) else {
        return;
    };
    let icon = user::load_icon(ctx, memory, 0, id);
    let hwnd = user::create_window(ctx, memory, params);
    if let Some(window) = ctx.shared.borrow_mut().gui.window_mut(hwnd) {
        window.control.check = icon;
    }
}

/// The owner of a message box asked for with `owner`, and the window it
/// is centred on: `MessageBox(hwnd, ...)` is owned by `hwnd`'s top-level
/// window and centred on it; `MessageBox(NULL, ...)` is unowned, as on
/// Windows (it gets its own taskbar button and disables nothing), and is
/// centred on the active window, or on the screen when there is none.
fn message_box_owner(gui: &crate::win32::GuiState, owner: u32) -> (u32, u32) {
    if owner != 0 {
        let top = gui.top_level_for(owner).unwrap_or(owner);
        (top, top)
    } else {
        (0, gui.active_hwnd)
    }
}

const MB_TASKMODAL: u32 = 0x2000;
/// MessageBox's MB_RIGHT: the text right-justified.
const MB_RIGHT: u32 = 0x0008_0000;
/// MB_RTLREADING: the box mirrored (Microsoft's "Window layout and
/// mirroring": message boxes do not inherit a layout; MB_RTLREADING
/// mirrors one).
const MB_RTLREADING: u32 = 0x0010_0000;
const WS_EX_RIGHT: u32 = 0x1000;

/// A message box's extended style, as Windows makes it (#811, #828:
/// Windows Server 2022 and 2025, run 50311576625): a modal frame;
/// WS_EX_LAYOUTRTL with MB_RTLREADING (and no WS_EX_RTLREADING);
/// WS_EX_RIGHT with MB_RIGHT alone. And WS_EX_WINDOWEDGE |
/// WS_EX_CONTROLPARENT: a plain box's is 0x00010101 (#844, run
/// 50324295889).
fn message_box_ex_style(kind: u32) -> u32 {
    const WS_EX_CONTROLPARENT: u32 = 0x0001_0000;
    let reading = if kind & MB_RTLREADING != 0 {
        crate::win32::user::rtl::WS_EX_LAYOUTRTL
    } else if kind & MB_RIGHT != 0 {
        WS_EX_RIGHT
    } else {
        0
    };
    user::WS_EX_DLGMODALFRAME | user::WS_EX_WINDOWEDGE | WS_EX_CONTROLPARENT | reading
}

/// A message box's text control's extended style: WS_EX_NOPARENTNOTIFY,
/// and WS_EX_RIGHT in an MB_RIGHT box that is not mirrored (0x1004;
/// #844, run 50324295889). (A mirrored box's inherits its layout.)
fn message_box_text_ex_style(kind: u32) -> u32 {
    const WS_EX_NOPARENTNOTIFY: u32 = 0x4;
    WS_EX_NOPARENTNOTIFY | if kind & MB_RIGHT != 0 && kind & MB_RTLREADING == 0 { WS_EX_RIGHT } else { 0 }
}

/// A message box's text control's style: SS_NOPREFIX, and SS_RIGHT with
/// exactly one of MB_RIGHT and MB_RTLREADING. With both the text is
/// SS_LEFT, which in the mirrored box is its right; with MB_RTLREADING
/// alone it is SS_RIGHT there, the box's left. (As Windows, #828: run
/// 50311576625.)
fn message_box_text_style(kind: u32) -> u32 {
    const SS_RIGHT: u32 = 0x2;
    let right = (kind & MB_RIGHT != 0) != (kind & MB_RTLREADING != 0);
    // (WS_GROUP | SS_EDITCONTROL too: 0x50022080, #844.)
    WS_CHILD | WS_VISIBLE | 0x0002_0000 | 0x2000 | 0x80 | if right { SS_RIGHT } else { 0 }
}

/// The windows an MB_TASKMODAL box with no owner disables while it is
/// up, as on Windows: the calling thread's top-level windows that are
/// enabled (and only those, so that they are the ones enabled again).
fn task_modal_windows(gui: &crate::win32::GuiState, thread: u32) -> Vec<u32> {
    gui.windows.iter().filter(|w| w.parent == 0 && w.thread == thread && !w.disabled).map(|w| w.hwnd).collect()
}

/// Enable or disable each of `windows` that still exists.
fn set_windows_disabled(gui: &mut crate::win32::GuiState, windows: &[u32], disabled: bool) {
    for &hwnd in windows {
        if let Some(window) = gui.window_mut(hwnd) {
            window.disabled = disabled;
        }
    }
}

/// Show a modal message box built from standard controls; its text and
/// caption ANSI (MessageBoxA's), through the code page.
pub fn message_box(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    owner: u32,
    text: &[u8],
    caption: &[u8],
    kind: u32,
) -> u32 {
    let (text, caption) = (crate::win32::unicode::ansi_to_wide(text), crate::win32::unicode::ansi_to_wide(caption));
    message_box_wide(ctx, memory, owner, &text, &caption, kind, false)
}

/// A message box of OTW's own (msiexec's, regsvr32's): its text whole,
/// a Polish product or file name too (#714).
pub fn message_box_text(ctx: &ApiContext, memory: &mut dyn GuestMemory, owner: u32, text: &str, caption: &str, kind: u32) -> u32 {
    let units = |t: &str| t.encode_utf16().collect::<Vec<u16>>();
    message_box_wide(ctx, memory, owner, &units(text), &units(caption), kind, true)
}

/// The message box's windows' text: the ANSI form (a byte a unit) and the
/// UTF-16 whole (#714).
fn wide_title(units: &[u16]) -> (Vec<u8>, Option<Vec<u16>>) {
    (crate::win32::unicode::ansi_per_unit(units), Some(units.to_vec()))
}

/// A message box whose text and caption are UTF-16 (MessageBoxW's whole,
/// #714); `wide`: its windows are Unicode ones.
pub fn message_box_wide(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    owner: u32,
    text: &[u16],
    caption: &[u16],
    kind: u32,
    wide: bool,
) -> u32 {
    eprintln!(
        "guest MessageBox: {} — {}",
        String::from_utf16_lossy(caption),
        String::from_utf16_lossy(text)
    );
    let buttons: &[(u32, &[u8])] = match kind & 0xF {
        1 => &[(1, b"OK"), (2, b"Cancel")],
        2 => &[(3, b"&Abort"), (4, b"&Retry"), (5, b"&Ignore")],
        3 => &[(6, b"&Yes"), (7, b"&No"), (2, b"Cancel")],
        4 => &[(6, b"&Yes"), (7, b"&No")],
        5 => &[(4, b"&Retry"), (2, b"Cancel")],
        _ => &[(1, b"OK")],
    };
    if !user::interactive(ctx, memory) {
        return buttons[0].0;
    }
    let (owner_top, centre_on) = message_box_owner(&ctx.shared.borrow().gui, owner);
    // MB_TASKMODAL with no owner: the thread's top-level windows take no
    // input while the box is up.
    let task_modal = if owner == 0 && kind & MB_TASKMODAL != 0 {
        let windows = task_modal_windows(&ctx.shared.borrow().gui, memory.current_thread());
        set_windows_disabled(&mut ctx.shared.borrow_mut().gui, &windows, true);
        windows
    } else {
        Vec::new()
    };
    let Some((dialog, first)) = make_message_box(ctx, memory, (owner_top, centre_on), text, caption, kind, wide, buttons) else {
        set_windows_disabled(&mut ctx.shared.borrow_mut().gui, &task_modal, false);
        return buttons[0].0;
    };
    // (In the common dialogs' TrueType font: Unicode text whole, #714.)
    use_shell_font(ctx, dialog);
    show_window(ctx, memory, dialog, 5);
    if first != 0 {
        set_focus(ctx, memory, first);
    }
    let result = run_modal(ctx, memory, dialog, owner_top);
    if !task_modal.is_empty() {
        set_windows_disabled(&mut ctx.shared.borrow_mut().gui, &task_modal, false);
        // The window that was active before the box is again.
        if task_modal.contains(&centre_on) && is_window(ctx, centre_on) {
            user::activate(ctx, memory, centre_on, 1);
        }
    }
    result
}

/// A message box's windows (not shown yet): the box, under `owner_top`
/// and centred on `centre_on`, with its text, icon and buttons; the box
/// and its first button. Its caption and text are UTF-16 whole (#714).
#[allow(clippy::too_many_arguments)]
fn make_message_box(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    (owner_top, centre_on): (u32, u32),
    text: &[u16],
    caption: &[u16],
    kind: u32,
    wide: bool,
    buttons: &[(u32, &[u8])],
) -> Option<(u32, u32)> {
    // The text is measured in the font it is drawn in: the common
    // dialogs' (`use_shell_font`), TrueType where there is such a face;
    // measured in a bitmap face, a wider TrueType line wrapped inside its
    // static and the lines past its height were cut off ("Do you want to
    // replace it?" gone, #740).
    let font = shell_dialog_font(ctx);
    let hdc = ctx.shared.borrow_mut().gdi.new_dc(gdi::DcTarget::Memory);
    if let Some(dc) = ctx.shared.borrow_mut().gdi.dcs.get_mut(&hdc) {
        dc.attrs.font = font;
    }
    // (As the static draws it, with DrawText: a kerned line is narrower
    // than GetTextExtentPoint32W's, and Windows sizes the box by it, #866.)
    let extent = |units: &[u16]| label_extent(ctx, hdc, units);
    // Long lines wrap at word boundaries, as Windows wraps message text
    // to about five eighths of the screen.
    let max_width = (ctx.shared.borrow().gui.screen.0 * 5 / 8).max(200);
    let wrapped = wrap_text(|units| extent(units).0, text, max_width);
    let text = wrapped.as_slice();
    let lines: Vec<&[u16]> = text.split(|u| *u == u16::from(b'\n')).collect();
    let text_w = lines.iter().map(|l| extent(l).0).max().unwrap_or(0);
    let text_h = extent(&[u16::from(b'X')]).1.max(1) * lines.len() as i32;
    ctx.shared.borrow_mut().gdi.dcs.remove(&hdc);
    let icon = message_box_icon(kind).is_some();
    let button_row = buttons.len() as i32 * 81 - 6;
    let client_w = (text_w + if icon { 60 } else { 24 } + 12)
        .max(button_row + 24)
        .max(140);
    let client_h = text_h.max(if icon { 32 } else { 0 }) + 24 + 23 + 16;
    let style = user::WS_POPUP | user::WS_CAPTION | user::WS_SYSMENU | user::WS_DLGFRAME;
    let (l, t, r, b) = user::nc_insets_for(style, user::WS_EX_DLGMODALFRAME, false);
    let (sw, sh) = ctx.shared.borrow().gui.screen;
    let w = client_w + l + r;
    let h = client_h + t + b;
    let area = if centre_on != 0 {
        user::window_screen_rect(&ctx.shared.borrow().gui, centre_on)
    } else {
        Rect::new(0, 0, sw, sh)
    };
    let title = wide_title(if caption.is_empty() { &[0x45, 0x72, 0x72, 0x6F, 0x72] } else { caption }); // "Error"
    let dialog = user::create_window(
        ctx,
        memory,
        CreateParams {
            ex_style: message_box_ex_style(kind),
            class: "#32770".into(),
            title: title.0,
            title_wide: title.1,
            wide,
            style,
            x: (area.left + (area.width() - w) / 2).clamp(0, (sw - w).max(0)),
            y: (area.top + (area.height() - h) / 2).clamp(0, (sh - h).max(0)),
            width: w,
            height: h,
            parent: owner_top,
            ..CreateParams::default()
        },
    );
    if dialog == 0 {
        return None;
    }
    if let Some(window) = ctx.shared.borrow_mut().gui.window_mut(dialog) {
        window.props.push(("otw_msgbox".into(), 1));
        if window.extra.len() < 12 {
            window.extra.resize(12, 0);
        }
    }
    add_message_box_icon(ctx, memory, dialog, kind);
    let text_x = if icon { 60 } else { 18 };
    user::create_window(
        ctx,
        memory,
        CreateParams {
            class: "Static".into(),
            title: wide_title(text).0,
            title_wide: wide_title(text).1,
            wide,
            style: message_box_text_style(kind),
            ex_style: message_box_text_ex_style(kind),
            x: text_x,
            y: 16,
            width: text_w + 8,
            height: text_h,
            parent: dialog,
            menu: 0xFFFF,
            ..CreateParams::default()
        },
    );
    let mut x = (client_w - button_row) / 2;
    let mut first = 0;
    for (index, (id, label)) in buttons.iter().enumerate() {
        let button = user::create_window(
            ctx,
            memory,
            CreateParams {
                class: "Button".into(),
                title: label.to_vec(),
                wide,
                style: WS_CHILD
                    | WS_VISIBLE
                    | WS_TABSTOP
                    | if index == 0 { 1 | WS_GROUP } else { 0 },
                x,
                y: client_h - 23 - 12,
                width: 75,
                height: 23,
                parent: dialog,
                menu: *id,
                ..CreateParams::default()
            },
        );
        if index == 0 {
            first = button;
        }
        x += 81;
    }
    Some((dialog, first))
}

// ── A progress window ────────────────────────────────────────────────────

/// A modeless window that shows how a long piece of work done inside one
/// call goes: a line of text, a detail line under it, a progress bar and a
/// Cancel button (Windows Installer's progress dialog: #482, where
/// LibreOffice's install took minutes after the user agreed to it with
/// nothing on the screen, and looked hung).
#[derive(Debug)]
pub struct ProgressWindow {
    pub dialog: u32,
    pub detail: u32,
    pub bar: u32,
}

/// The detail line's and the bar's control ids.
const PROGRESS_DETAIL: u32 = 0x101;
const PROGRESS_BAR: u32 = 0x102;

impl ProgressWindow {
    /// Put the window up, centred; None without a screen (headless).
    pub fn open(ctx: &ApiContext, memory: &mut dyn GuestMemory, caption: &str, text: &str) -> Option<Self> {
        if !user::interactive(ctx, memory) {
            return None;
        }
        let style = user::WS_POPUP | user::WS_CAPTION | user::WS_DLGFRAME | WS_VISIBLE;
        let (l, t, r, b) = user::nc_insets_for(style, user::WS_EX_DLGMODALFRAME, false);
        let (client_w, client_h) = (400, 130);
        let (w, h) = (client_w + l + r, client_h + t + b);
        let (sw, sh) = ctx.shared.borrow().gui.screen;
        let dialog = user::create_window(
            ctx,
            memory,
            CreateParams {
                ex_style: user::WS_EX_DLGMODALFRAME,
                class: "#32770".into(),
                // (Its text whole: a product's name in Polish, #714.)
                title: wide_title(&caption.encode_utf16().collect::<Vec<_>>()).0,
                title_wide: wide_title(&caption.encode_utf16().collect::<Vec<_>>()).1,
                style,
                x: ((sw - w) / 2).max(0),
                y: ((sh - h) / 2).max(0),
                width: w,
                height: h,
                ..CreateParams::default()
            },
        );
        if dialog == 0 {
            return None;
        }
        // Its buttons end it as a message box's do (Cancel: IDCANCEL).
        if let Some(window) = ctx.shared.borrow_mut().gui.window_mut(dialog) {
            window.props.push(("otw_msgbox".into(), 1));
        }
        let child = |memory: &mut dyn GuestMemory, class: &str, title: &str, style: u32, (x, y, width, height): (i32, i32, i32, i32), id: u32| {
            let (title, title_wide) = wide_title(&title.encode_utf16().collect::<Vec<_>>());
            user::create_window(
                ctx,
                memory,
                CreateParams { class: class.into(), title, title_wide, style: WS_CHILD | WS_VISIBLE | style, x, y, width, height, parent: dialog, menu: id, ..CreateParams::default() },
            )
        };
        child(memory, "Static", text, 0, (16, 14, client_w - 32, 16), 0xFFFF);
        let detail = child(memory, "Static", "", 0x80, (16, 36, client_w - 32, 16), PROGRESS_DETAIL);
        let bar = child(memory, "msctls_progress32", "", 0, (16, 60, client_w - 32, 18), PROGRESS_BAR);
        child(memory, "Button", "Cancel", WS_TABSTOP, (client_w - 16 - 75, client_h - 23 - 12, 75, 23), 2);
        progress_proc(ctx, memory, bar, 0x0406, 0, 1000); // PBM_SETRANGE32: per mille
        use_shell_font(ctx, dialog);
        show_window(ctx, memory, dialog, 5);
        let window = ProgressWindow { dialog, detail, bar };
        window.pump(ctx, memory);
        Some(window)
    }

    /// Show `detail` and `permille` done; the window's messages are
    /// handled (it is drawn, it can be moved). Whether the user cancelled.
    pub fn update(&self, ctx: &ApiContext, memory: &mut dyn GuestMemory, detail: &str, permille: u32) -> bool {
        let changed = ctx.shared.borrow_mut().gui.window_mut(self.detail).map(|w| {
            let changed = w.title != detail;
            w.title = detail.to_string();
            changed
        });
        if changed == Some(true) {
            redraw(ctx, self.detail);
        }
        progress_proc(ctx, memory, self.bar, 0x0402, permille.min(1000), 0); // PBM_SETPOS
        redraw(ctx, self.bar);
        self.pump(ctx, memory);
        self.cancelled(ctx)
    }

    /// Whether Cancel was pressed (or the window closed).
    pub fn cancelled(&self, ctx: &ApiContext) -> bool {
        ctx.shared.borrow().gui.window(self.dialog).is_none_or(|w| w.dlg_result.is_some())
    }

    /// The messages waiting, handled; none waited for.
    fn pump(&self, ctx: &ApiContext, memory: &mut dyn GuestMemory) {
        for _ in 0..64 {
            let Some(message) = user::fetch_message(ctx, memory, 0, 0, 0, true, false) else { break };
            if message.message == user::WM_QUIT {
                user::post(ctx, 0, user::WM_QUIT, message.wparam, 0);
                break;
            }
            dialog_loop_message(ctx, memory, self.dialog, message);
        }
    }

    /// Take the window down.
    pub fn close(self, ctx: &ApiContext, memory: &mut dyn GuestMemory) {
        if is_window(ctx, self.dialog) {
            user::destroy_window(ctx, memory, self.dialog);
        }
    }
}

// ── Common file dialogs (`filedlg`) ───────────────────────────────────

/// Modal loop that leaves the dialog alive so results can be read.
pub fn run_modal_keep(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    dialog: u32,
    owner_top: u32,
) -> u32 {
    let enabled = owner_top != 0
        && ctx
            .shared
            .borrow()
            .gui
            .window(owner_top)
            .map(|w| !w.disabled)
            .unwrap_or(false);
    if enabled {
        if let Some(w) = ctx.shared.borrow_mut().gui.window_mut(owner_top) {
            w.disabled = true;
        }
    }
    let mut result = 2;
    loop {
        if let Some(value) = ctx
            .shared
            .borrow()
            .gui
            .window(dialog)
            .and_then(|w| w.dlg_result)
        {
            result = value;
            break;
        }
        if !is_window(ctx, dialog) || memory.stopping() || !user::interactive(ctx, memory) {
            break;
        }
        let Some(message) = user::fetch_message(ctx, memory, 0, 0, 0, true, true) else {
            continue;
        };
        if message.message == user::WM_QUIT {
            ctx.shared.borrow_mut().gui.quit = true;
            break;
        }
        dialog_loop_message(ctx, memory, dialog, message);
    }
    if enabled {
        if let Some(w) = ctx.shared.borrow_mut().gui.window_mut(owner_top) {
            w.disabled = false;
        }
    }
    result
}

// ── printf ───────────────────────────────────────────────────────────────

/// The widest field `format_printf` makes: a million characters (#348).
const PRINTF_LARGEST: usize = 1 << 20;

/// Format a C printf string. Arguments come from `args` (stack words) or,
/// when `va_list` is set, from guest memory starting at that address.

pub fn format_printf(
    memory: &mut dyn GuestMemory,
    format: &[u8],
    args: &[u32],
    va_list: Option<u32>,
) -> Vec<u8> {
    format_printf_text(memory, format, args, va_list, false)
}

/// The same, in UTF-8 if `unicode` (wsprintfW's: its strings and
/// characters whole, a narrow one's from the code page; widths and
/// precisions in characters), else in the code page.
pub fn format_printf_text(
    memory: &mut dyn GuestMemory,
    format: &[u8],
    args: &[u32],
    va_list: Option<u32>,
    unicode: bool,
) -> Vec<u8> {
    let mut out = Vec::new();
    let mut arg_index = 0usize;
    let mut va = va_list.unwrap_or(0);
    let mut next = |memory: &mut dyn GuestMemory| -> u32 {
        match va_list {
            Some(_) => {
                let value = memory.read_u32(va).unwrap_or(0);
                va += 4;
                value
            }
            None => {
                let value = args.get(arg_index).copied().unwrap_or(0);
                arg_index += 1;
                value
            }
        }
    };
    let mut i = 0;
    while i < format.len() {
        let c = format[i];
        if c != b'%' {
            out.push(c);
            i += 1;
            continue;
        }
        i += 1;
        if i >= format.len() {
            break;
        }
        if format[i] == b'%' {
            out.push(b'%');
            i += 1;
            continue;
        }
        let mut left = false;
        let mut zero = false;
        let mut plus = false;
        let mut space = false;
        let mut alt = false;
        while i < format.len() && b"-0+ #".contains(&format[i]) {
            match format[i] {
                b'-' => left = true,
                b'0' => zero = true,
                b'+' => plus = true,
                b' ' => space = true,
                _ => alt = true,
            }
            i += 1;
        }
        let mut width = 0usize;
        if i < format.len() && format[i] == b'*' {
            // A negative width is the '-' flag and its size, as in C (it
            // was about 2^64 here, #348).
            let w = next(memory) as i32;
            if w < 0 {
                left = true;
            }
            width = w.unsigned_abs() as usize;
            i += 1;
        }
        while i < format.len() && format[i].is_ascii_digit() {
            width = width.saturating_mul(10).saturating_add((format[i] - b'0') as usize);
            i += 1;
        }
        let mut precision: Option<usize> = None;
        if i < format.len() && format[i] == b'.' {
            i += 1;
            let mut p = 0usize;
            if i < format.len() && format[i] == b'*' {
                p = next(memory) as usize;
                i += 1;
            }
            while i < format.len() && format[i].is_ascii_digit() {
                p = p.saturating_mul(10).saturating_add((format[i] - b'0') as usize);
                i += 1;
            }
            precision = Some(p);
        }
        // The program's numbers: no field longer than PRINTF_LARGEST
        // characters is made, and a float's digits stop at 65535 (Rust's
        // formatting panics past them), #348.
        let width = width.min(PRINTF_LARGEST);
        let precision = precision.map(|p| p.min(PRINTF_LARGEST));
        let mut long_double = false;
        // `l` and `w` make %s and %c wide; %S and %C are always wide.
        let mut wide = false;
        while i < format.len() && b"hlLIwq".contains(&format[i]) {
            match format[i] {
                b'L' => long_double = true,
                b'l' | b'w' => wide = true,
                _ => {}
            }
            i += 1;
        }
        let _ = long_double;
        if i >= format.len() {
            break;
        }
        let spec = format[i];
        i += 1;
        let mut body: Vec<u8> = match spec {
            b'd' | b'i' => {
                let v = next(memory) as i32;
                let mut s = v.unsigned_abs().to_string().into_bytes();
                if let Some(p) = precision {
                    if s.len() < p {
                        s.splice(0..0, std::iter::repeat_n(b'0', p - s.len()));
                    }
                }
                if v < 0 {
                    s.insert(0, b'-');
                } else if plus {
                    s.insert(0, b'+');
                } else if space {
                    s.insert(0, b' ');
                }
                s
            }
            b'u' => next(memory).to_string().into_bytes(),
            b'x' | b'X' | b'o' | b'p' => {
                let v = next(memory);
                let mut s = match spec {
                    b'x' => format!("{v:x}"),
                    b'X' => format!("{v:X}"),
                    b'o' => format!("{v:o}"),
                    _ => format!("{v:08X}"),
                }
                .into_bytes();
                if let Some(p) = precision {
                    if s.len() < p {
                        s.splice(0..0, std::iter::repeat_n(b'0', p - s.len()));
                    }
                }
                if alt && v != 0 && spec != b'o' {
                    s.splice(
                        0..0,
                        if spec == b'X' {
                            b"0X".iter().copied()
                        } else {
                            b"0x".iter().copied()
                        },
                    );
                }
                s
            }
            b'c' | b'C' if unicode => {
                let value = next(memory);
                let units = if wide || spec == b'C' { vec![value as u16] } else { crate::win32::unicode::ansi_to_wide(&[value as u8]) };
                String::from_utf16_lossy(&units).into_bytes()
            }
            b'c' | b'C' => {
                let value = next(memory);
                vec![if (wide || spec == b'C') && value > 0xFF { b'?' } else { value as u8 }]
            }
            b's' | b'S' if unicode => {
                let ptr = next(memory);
                let text = if ptr == 0 {
                    "(null)".into()
                } else if wide || spec == b'S' {
                    String::from_utf16_lossy(&crate::win32::unicode::read_wstr(memory, ptr))
                } else {
                    crate::win32::unicode::ansi_to_string(&read_cstr(memory, ptr))
                };
                match precision {
                    Some(p) => text.chars().take(p).collect::<String>().into_bytes(),
                    None => text.into_bytes(),
                }
            }
            b's' | b'S' => {
                let ptr = next(memory);
                let mut s = if ptr == 0 {
                    b"(null)".to_vec()
                } else if wide || spec == b'S' {
                    crate::win32::unicode::wide_to_ansi(&crate::win32::unicode::read_wstr(memory, ptr))
                } else {
                    read_cstr(memory, ptr)
                };
                if let Some(p) = precision {
                    s.truncate(p);
                }
                s
            }
            b'e' | b'E' | b'f' | b'g' | b'G' => {
                let lo_word = next(memory) as u64;
                let hi_word = next(memory) as u64;
                let value = f64::from_bits(lo_word | (hi_word << 32));
                let p = precision.unwrap_or(6).min(u16::MAX as usize);
                let s = match spec {
                    b'f' => format!("{value:.p$}"),
                    b'e' => format!("{value:.p$e}"),
                    b'E' => format!("{value:.p$E}"),
                    _ => {
                        let s = format!("{value}");
                        s
                    }
                };
                let mut s = s.into_bytes();
                if plus && value >= 0.0 {
                    s.insert(0, b'+');
                }
                s
            }
            b'n' => {
                let ptr = next(memory);
                let _ = memory.write_u32(ptr, out.len() as u32);
                Vec::new()
            }
            other => vec![b'%', other],
        };
        let length = if unicode { String::from_utf8_lossy(&body).chars().count() } else { body.len() };
        if length < width {
            let pad = width - length;
            if left {
                body.extend(std::iter::repeat_n(b' ', pad));
            } else if zero && !matches!(spec, b's' | b'c') {
                let sign = matches!(body.first(), Some(b'-') | Some(b'+') | Some(b' ')) as usize;
                body.splice(sign..sign, std::iter::repeat_n(b'0', pad));
            } else {
                body.splice(0..0, std::iter::repeat_n(b' ', pad));
            }
        }
        out.extend_from_slice(&body);
    }
    out
}

// ── API surface ──────────────────────────────────────────────────────────

pub fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "DialogBoxParamA"
        | "CreateDialogParamA"
        | "DialogBoxIndirectParamA"
        | "CreateDialogIndirectParamA" => 5,
        "EndDialog" | "GetDlgItem" | "IsDlgButtonChecked" | "IsDialogMessageA"
        | "MapDialogRect" => 2,
        "SetDlgItemTextA" | "CheckDlgButton" | "GetNextDlgTabItem" | "GetNextDlgGroupItem" => 3,
        "GetDlgItemTextA" | "SetDlgItemInt" | "GetDlgItemInt" | "CheckRadioButton" => 4,
        "SendDlgItemMessageA" => 5,
        "GetDialogBaseUnits" => 0,
        _ => return None,
    })
}

pub fn dispatch(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    name: &str,
    args: &[u32],
    count: usize,
    _caller: u32,
) -> Option<ApiOutcome> {
    let ok = |value: u32| Some(ApiOutcome::new(value, count));
    match name {
        "DialogBoxParamA" | "CreateDialogParamA" => {
            let template_name = user::res_name(memory, args[1]);
            let Some((template, _)) = user::find_resource_any(
                ctx,
                memory,
                args[0],
                &user::ResName::Id(5),
                &template_name,
            ) else {
                eprintln!("[user] dialog template {template_name:?} not found");
                return ok(if name == "DialogBoxParamA" {
                    u32::MAX
                } else {
                    0
                });
            };
            let dialog = create_dialog(ctx, memory, args[0], template, args[2], args[3], args[4]);
            if name == "CreateDialogParamA" {
                return ok(dialog);
            }
            if dialog == 0 {
                return ok(u32::MAX);
            }
            ok(run_modal(ctx, memory, dialog, args[2]))
        }
        "DialogBoxIndirectParamA" | "CreateDialogIndirectParamA" => {
            let dialog = create_dialog(ctx, memory, args[0], args[1], args[2], args[3], args[4]);
            if name == "CreateDialogIndirectParamA" {
                return ok(dialog);
            }
            if dialog == 0 {
                return ok(u32::MAX);
            }
            ok(run_modal(ctx, memory, dialog, args[2]))
        }
        "EndDialog" => {
            end_dialog(ctx, args[0], args[1]);
            // Modeless dialogs simply hide.
            ok(1)
        }
        "GetDlgItem" => ok(dialog_item(ctx, args[0], args[1])),
        "SetDlgItemTextA" => {
            let item = dialog_item(ctx, args[0], args[1]);
            ok(send(ctx, memory, item, WM_SETTEXT, 0, args[2]).max((item != 0) as u32))
        }
        "GetDlgItemTextA" => {
            let item = dialog_item(ctx, args[0], args[1]);
            if item == 0 {
                let _ = write_cstr(memory, args[2], b"");
                return ok(0);
            }
            ok(send(ctx, memory, item, WM_GETTEXT, args[3], args[2]))
        }
        "SetDlgItemInt" => {
            let item = dialog_item(ctx, args[0], args[1]);
            let text = if args[3] != 0 {
                (args[2] as i32).to_string()
            } else {
                args[2].to_string()
            };
            let va = user::scratch(ctx, 16);
            let _ = write_cstr(memory, va, text.as_bytes());
            send(ctx, memory, item, WM_SETTEXT, 0, va);
            user::free_scratch(ctx, va);
            ok(1)
        }
        "GetDlgItemInt" => {
            let item = dialog_item(ctx, args[0], args[1]);
            let text = ctx
                .shared
                .borrow()
                .gui
                .window(item)
                .map(|w| {
                    if is_combo_window(w) {
                        combo_text(ctx, item)
                    } else if w.class.eq_ignore_ascii_case("Edit") {
                        w.text.clone()
                    } else {
                        crate::win32::unicode::string_to_ansi(&w.title)
                    }
                })
                .unwrap_or_default();
            let trimmed = String::from_utf8_lossy(&text).trim().to_string();
            let parsed = if args[3] != 0 {
                trimmed.parse::<i32>().ok().map(|v| v as u32)
            } else {
                trimmed.parse::<u32>().ok()
            };
            if args[2] != 0 {
                let _ = memory.write_u32(args[2], parsed.is_some() as u32);
            }
            ok(parsed.unwrap_or(0))
        }
        "CheckDlgButton" => {
            let item = dialog_item(ctx, args[0], args[1]);
            send(ctx, memory, item, 0x00F1, args[2], 0);
            ok(1)
        }
        "IsDlgButtonChecked" => {
            let item = dialog_item(ctx, args[0], args[1]);
            ok(send(ctx, memory, item, 0x00F0, 0, 0))
        }
        "CheckRadioButton" => {
            for id in args[1]..=args[2].min(args[1] + 256) {
                let item = dialog_item(ctx, args[0], id);
                if item != 0 {
                    send(ctx, memory, item, 0x00F1, (id == args[3]) as u32, 0);
                }
            }
            ok(1)
        }
        "SendDlgItemMessageA" => {
            let item = dialog_item(ctx, args[0], args[1]);
            ok(send(ctx, memory, item, args[2], args[3], args[4]))
        }
        "IsDialogMessageA" => {
            // The thread's message filter hooks first, with the program's
            // own MSG (MSGF_DIALOGBOX, Wine's IsDialogMessageW, #802).
            if !is_window(ctx, args[0]) {
                return ok(0);
            }
            if crate::win32::inputhook::call_msg_filter(ctx, memory, args[1], crate::win32::inputhook::MSGF_DIALOGBOX) {
                return ok(1);
            }
            let message = user::read_message(memory, args[1]);
            ok(is_dialog_message(ctx, memory, args[0], message) as u32)
        }
        "MapDialogRect" => {
            // In the dialog's own base units (its template's font).
            let units = dialog_base_units(&ctx.shared.borrow(), args[0]);
            let rect = gdi::read_rect(memory, args[1]).unwrap_or_default();
            let (left, top) = map_dialog_units(rect.left, rect.top, units);
            let (right, bottom) = map_dialog_units(rect.right, rect.bottom, units);
            let _ = gdi::write_rect(memory, args[1], Rect::new(left, top, right, bottom));
            ok(1)
        }
        "GetDialogBaseUnits" => {
            let (bx, by) = base_units();
            ok(make_long(bx, by))
        }
        "GetNextDlgTabItem" | "GetNextDlgGroupItem" => {
            let list = if name == "GetNextDlgTabItem" {
                tab_controls(ctx, args[0])
            } else {
                radio_group(ctx, args[0], args[1])
            };
            if list.is_empty() {
                return ok(args[1]);
            }
            let position = list.iter().position(|h| *h == args[1]);
            let next = match position {
                Some(p) if args[2] != 0 => list[(p + list.len() - 1) % list.len()],
                Some(p) => list[(p + 1) % list.len()],
                None => list[0],
            };
            ok(next)
        }
        _ => None,
    }
}

#[cfg(test)]
mod combo_tests;

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::*;

    /// #732: a property sheet's keys: Ctrl+Tab and Ctrl+PgDn the next
    /// page, Ctrl+Shift+Tab and Ctrl+PgUp the one before, round the
    /// ends; Tab and PgDn alone are the dialog's.
    #[test]
    fn ctrl_tab_and_ctrl_page_keys_move_through_a_sheets_pages() {
        assert_eq!(sheet_key_step(0x09, true, false), Some(1));
        assert_eq!(sheet_key_step(0x09, true, true), Some(-1));
        assert_eq!(sheet_key_step(0x22, true, false), Some(1));
        assert_eq!(sheet_key_step(0x21, true, true), Some(-1));
        assert_eq!(sheet_key_step(0x09, false, false), None);
        assert_eq!(sheet_key_step(0x22, false, false), None);
        assert_eq!(sheet_key_step(0x0D, true, false), None);
        assert_eq!(next_sheet_page(0, 3, 1), 1);
        assert_eq!(next_sheet_page(2, 3, 1), 0, "round the end");
        assert_eq!(next_sheet_page(0, 3, -1), 2, "round the start");
    }

    struct Flat(Vec<u8>);
    impl GuestMemory for Flat {
        fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
            self.0
                .get(va as usize..va as usize + len)
                .map(|s| s.to_vec())
        }
        fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
            self.0
                .get_mut(va as usize..va as usize + bytes.len())?
                .copy_from_slice(bytes);
            Some(())
        }
        fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
            self.write_bytes(va, &value.to_le_bytes())
        }
    }

    /// Memory anywhere in the address space, made as it is written.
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

    /// A GDI font of this face and height (a LOGFONT's lfHeight).
    fn font_handle(ctx: &ApiContext, face: &str, height: i32) -> u32 {
        let lf = LogFont { height, width: 0, escapement: 0, weight: 400, italic: false, underline: false, strike: false, charset: 0, pitch: 0, quality: 0, face: face.as_bytes().to_vec() };
        ctx.shared.borrow_mut().gdi.insert(GdiObject::Font(lf))
    }

    /// Takes `edit_with_font`'s client edge off: an edit with no border,
    /// its client area the same size.
    fn no_border(ctx: &ApiContext, hwnd: u32) {
        let mut shared = ctx.shared.borrow_mut();
        let w = shared.gui.window_mut(hwnd).unwrap();
        (w.ex_style, w.width, w.height) = (w.ex_style & !0x200, w.width - 4, w.height - 4);
    }

    /// An edit control of this style and size, given `font` with WM_SETFONT.
    fn edit_with_font(ctx: &ApiContext, memory: &mut Sparse, style: u32, width: i32, height: i32, font: u32, text: &[u8]) -> u32 {
        let hwnd = 0x240 + 4 * ctx.shared.borrow().gui.windows.len() as u32;
        // (WS_EX_CLIENTEDGE, as the edits Windows was measured with: a
        // client area `width` by `height` inside the edge.)
        ctx.shared.borrow_mut().gui.windows.push(crate::win32::GuestWindow { hwnd, class: "Edit".into(), style, ex_style: 0x200, width: width + 4, height: height + 4, ..Default::default() });
        if font != 0 {
            edit_proc(ctx, memory, hwnd, WM_SETFONT, font, 0);
        }
        let _ = memory.write_bytes(0x3000, &[text, b"\0"].concat());
        edit_proc(ctx, memory, hwnd, WM_SETTEXT, 0, 0x3000);
        hwnd
    }

    /// #821: ES_RIGHT and ES_CENTER place a line narrower than the
    /// formatting rectangle at its right edge or in its middle; so an
    /// edit in a mirrored window, which Windows makes ES_RIGHT instead
    /// of mirroring it, has its text at its right in left-to-right client
    /// coordinates. Windows Server 2022 and 2025 (run 50310332519 of the
    /// MIRROR guest): "abcdef" in the System font, client width 146,
    /// EM_GETRECT 1..145, EM_POSFROMCHAR 0, 3, 5 at x 102, 125, 141.
    #[test]
    fn es_right_and_es_center_place_a_line_in_the_formatting_rectangle() {
        let ctx = ApiContext::default();
        let mut memory = Sparse::default();
        let x_of = |memory: &mut Sparse, hwnd: u32, index: u32| edit_proc(&ctx, memory, hwnd, 0x00D6, index, 0) as u16 as i16 as i32;
        let left = edit_with_font(&ctx, &mut memory, 0x80, 146, 20, 0, b"abcdef");
        assert_eq!([0, 3, 5].map(|i| x_of(&mut memory, left, i)), [1, 24, 40]);
        let right = edit_with_font(&ctx, &mut memory, 0x82, 146, 20, 0, b"abcdef");
        assert_eq!([0, 3, 5].map(|i| x_of(&mut memory, right, i)), [102, 125, 141], "as Windows");
        // EM_CHARFROMPOS finds them there, and the end right of them.
        let hit = |memory: &mut Sparse, hwnd: u32, x: i32| edit_proc(&ctx, memory, hwnd, 0x00D7, 0, make_long(x, 8)) & 0xFFFF;
        assert_eq!(hit(&mut memory, right, 126), 3);
        assert_eq!(hit(&mut memory, right, 10), 0);
        assert_eq!(hit(&mut memory, right, 144), 6);
        let centre = edit_with_font(&ctx, &mut memory, 0x81, 146, 20, 0, b"abcdef");
        assert_eq!(x_of(&mut memory, centre, 0), 1 + (144 - 43) / 2);
        // A line wider than the field: scrolled to its caret as before.
        let narrow = edit_with_font(&ctx, &mut memory, 0x82, 30, 20, 0, b"abcdef");
        assert_eq!(x_of(&mut memory, narrow, 0), 1);
    }

    /// #843 (Windows Server 2022 and 2025, run 50324295889): an edit
    /// whose reading order is right to left (WS_EX_RTLREADING, what an
    /// edit in a mirrored window is) takes a point left of its text for
    /// the text's end and one past its right for its start: "abcdef" in
    /// the System font from 102 answers 6 at x 0, 0 at 102, then 1
    /// to 6 from 106, 114, 122, 129, 137 and 143. A left-to-right one
    /// answers 0 at 0, and 3 from 21 (c, 7 wide, is at 17).
    #[test]
    fn an_rtl_reading_edit_takes_the_left_of_its_text_for_the_end() {
        let ctx = ApiContext::default();
        let mut memory = Sparse::default();
        let hit = |memory: &mut Sparse, hwnd: u32, x: i32| edit_proc(&ctx, memory, hwnd, 0x00D7, 0, make_long(x, 8)) & 0xFFFF;
        // (ES_LEFT: WS_EX_RIGHT alone puts the text at the right.)
        let rtl = edit_with_font(&ctx, &mut memory, 0x80, 146, 20, 0, b"abcdef");
        ctx.shared.borrow_mut().gui.window_mut(rtl).unwrap().ex_style |= 0x3000;
        assert_eq!((edit_align(0, 0x1000), edit_align(1, 0x1000), edit_align(0, 0x2000), edit_align(2, 0)), (2, 1, 0, 2));
        let firsts = |memory: &mut Sparse, hwnd: u32| {
            let mut seen = vec![(0, hit(memory, hwnd, 0))];
            for x in 1..146 {
                let c = hit(memory, hwnd, x);
                if c != seen.last().unwrap().1 {
                    seen.push((x, c));
                }
            }
            seen
        };
        assert_eq!(firsts(&mut memory, rtl), [(0, 6), (102, 0), (106, 1), (114, 2), (122, 3), (129, 4), (137, 5), (143, 6)]);
        let ltr = edit_with_font(&ctx, &mut memory, 0x80, 146, 20, 0, b"abcdef");
        assert_eq!(firsts(&mut memory, ltr), [(0, 0), (5, 1), (13, 2), (21, 3), (28, 4), (36, 5), (42, 6)]);
        // Past the text's right: its start. (ES_LEFT, the text at 1..44;
        // in Arial at 93..141 Windows answers 6 at 141 and 0 at 142.)
        let alone = edit_with_font(&ctx, &mut memory, 0x80, 146, 20, 0, b"abcdef");
        ctx.shared.borrow_mut().gui.window_mut(alone).unwrap().ex_style |= 0x2000;
        assert_eq!((hit(&mut memory, alone, 0), hit(&mut memory, alone, 1), hit(&mut memory, alone, 44), hit(&mut memory, alone, 45)), (6, 0, 6, 0));
    }

    /// #621: a focused EDIT owns the system caret at its insertion point
    /// (EM_POSFROMCHAR's place, its font's height), as Windows' does, so
    /// GetCaretPos and GetGUIThreadInfo answer for Notepad: it follows
    /// typing, the arrows, clicks and scrolling, hides while text is
    /// selected, and goes with the focus.
    #[test]
    fn a_focused_edit_owns_the_system_caret_at_its_insertion_point() {
        let ctx = ApiContext::default();
        let mut memory = Sparse::default();
        let text: Vec<u8> = (0..20).flat_map(|i| format!("line {i}\r\n").into_bytes()).collect();
        // Multiline, a vertical scroll bar's room for a few lines.
        let hwnd = edit_with_font(&ctx, &mut memory, 0x4 | 0x0020_0000, 200, 60, 0, &text);
        let send = |memory: &mut Sparse, msg: u32, wparam: u32, lparam: u32| edit_proc(&ctx, memory, hwnd, msg, wparam, lparam);
        let pos = |memory: &mut Sparse, index: u32| {
            let at = send(memory, 0x00D6, index, 0);
            (at as u16 as i16 as i32, (at >> 16) as u16 as i16 as i32)
        };
        let caret = || ctx.shared.borrow().gui.caret;
        let height = {
            let shared = ctx.shared.borrow();
            edit_font(&shared, shared.gui.window(hwnd).unwrap()).height
        };
        assert_eq!(caret().0, 0, "no caret before it has the focus");
        ctx.shared.borrow_mut().gui.focus_hwnd = hwnd;
        send(&mut memory, WM_SETFOCUS, 0, 0);
        let (x, y) = pos(&mut memory, 0);
        assert_eq!(caret(), (hwnd, x, y, 1, height, true), "at the start, shown");
        // Typing moves it on.
        send(&mut memory, WM_CHAR, 'x' as u32, 0);
        assert_eq!((caret().1, caret().2), pos(&mut memory, 1));
        // End and Down.
        send(&mut memory, WM_KEYDOWN, 0x23, 0);
        let end = b"xline 0".len() as u32;
        assert_eq!((caret().1, caret().2), pos(&mut memory, end));
        send(&mut memory, WM_KEYDOWN, 0x28, 0);
        assert_eq!(caret().2, y + height, "a line down");
        // A click.
        let (cx, cy) = pos(&mut memory, end + 2 + 3);
        send(&mut memory, WM_LBUTTONDOWN, 0, make_long(cx + 1, cy + 1));
        send(&mut memory, WM_LBUTTONUP, 0, make_long(cx + 1, cy + 1));
        assert_eq!((caret().1, caret().2), (cx, cy));
        // Scrolled a line: the caret moves up with its text.
        send(&mut memory, user::WM_VSCROLL, 1, 0);
        assert_eq!((caret().1, caret().2), (cx, cy - height));
        // GetCaretPos and GetGUIThreadInfo's rcCaret say so.
        let call = |memory: &mut Sparse, name: &str, args: &[u32]| crate::win32::user::dispatch(&ctx, memory, &crate::kernel::pe::ImportName::ByName(name.into()), args, 0).unwrap().value;
        assert_eq!(call(&mut memory, "GetCaretPos", &[0x5000]), 1);
        assert_eq!((memory.read_u32(0x5000), memory.read_u32(0x5004)), (Some(cx as u32), Some((cy - height) as u32)));
        // A selection keeps it shown at its moving end, as Windows' EDIT
        // (#630: it is the only caret the control shows).
        send(&mut memory, 0x00B1, 0, 4);
        assert!(caret().5, "shown while text is selected");
        assert_eq!((caret().1, caret().2), pos(&mut memory, 4));
        // The focus going takes it.
        ctx.shared.borrow_mut().gui.focus_hwnd = 0;
        send(&mut memory, WM_KILLFOCUS, 0, 0);
        assert_eq!(caret().0, 0);
        // Another window's caret is not taken by an edit losing the focus.
        crate::win32::user::create_caret(&ctx, 0x999, 0, 2, 10);
        send(&mut memory, WM_KILLFOCUS, 0, 0);
        assert_eq!(caret().0, 0x999);
    }

    /// WM_PASTE takes the clipboard's text up to its terminating zero: in
    /// the VM, Notepad's Ctrl+V of a path put a blank after it (the zero,
    /// drawn as a character).
    #[test]
    fn an_edit_pastes_the_text_without_its_terminating_zero() {
        let ctx = ApiContext::default();
        let mut memory = Sparse::default();
        let hwnd = edit_with_font(&ctx, &mut memory, 0x4, 200, 60, 0, b"a");
        crate::win32::clipboard::set_text(&ctx, &mut memory, 0, b"C:\\OTW\\CLIPWATCH.EXE\0\0\0\0");
        edit_proc(&ctx, &mut memory, hwnd, 0x00B1, 1, 1);
        edit_proc(&ctx, &mut memory, hwnd, 0x0302, 0, 0);
        assert_eq!(ctx.shared.borrow().gui.window(hwnd).unwrap().text, b"aC:\\OTW\\CLIPWATCH.EXE");
    }

    // ── #668: the EDIT control keeps Unicode text ──────────────────────

    const POLISH: &str = "Zażółć 😀";

    fn units(text: &str) -> Vec<u16> {
        text.encode_utf16().collect()
    }

    /// An edit control whose messages reach the built-in procedure through
    /// USER32 (SendMessageA/W, SetWindowTextW...).
    fn sent_edit(ctx: &ApiContext, style: u32) -> u32 {
        let hwnd = 0x240 + 4 * ctx.shared.borrow().gui.windows.len() as u32;
        ctx.shared.borrow_mut().gui.windows.push(crate::win32::GuestWindow { hwnd, class: "Edit".into(), style, width: 200, height: 60, wndproc: EDIT_PROC, ..Default::default() });
        hwnd
    }

    fn call_w(ctx: &ApiContext, memory: &mut Sparse, name: &str, args: &[u32]) -> u32 {
        crate::win32::unicode::dispatch(ctx, memory, "USER32.dll", name, args, 0).map_or(0, |o| o.value)
    }

    fn write_wide(memory: &mut Sparse, va: u32, text: &str) {
        crate::win32::unicode::write_wide(memory, va, &units(text), true);
    }

    fn read_wide(memory: &mut Sparse, va: u32) -> String {
        String::from_utf16_lossy(&crate::win32::unicode::read_wstr(memory, va))
    }

    fn kept(ctx: &ApiContext, hwnd: u32) -> String {
        String::from_utf16_lossy(&edit_units(ctx.shared.borrow().gui.window(hwnd).unwrap()))
    }

    /// WM_SETTEXT and WM_GETTEXT from a W caller (SendMessageW,
    /// SetWindowTextW, GetWindowTextW): the characters the code page lacks
    /// come back whole; the ANSI text and its length have one byte a
    /// UTF-16 unit ('?' for what the code page lacks), as an ANSI caller
    /// sees it.
    #[test]
    fn an_edit_keeps_what_a_w_caller_gives_it_whole() {
        let ctx = with_controls();
        let mut memory = Sparse::default();
        let hwnd = sent_edit(&ctx, 0);
        write_wide(&mut memory, 0x2_3000, POLISH);
        call_w(&ctx, &mut memory, "SendMessageW", &[hwnd, WM_SETTEXT, 0, 0x2_3000]);
        assert_eq!(kept(&ctx, hwnd), POLISH);
        assert_eq!(ctx.shared.borrow().gui.window(hwnd).unwrap().text, b"Zaz\xf3lc ??", "one ANSI byte a unit, best fits (#707)");
        assert_eq!(call_w(&ctx, &mut memory, "SendMessageW", &[hwnd, WM_GETTEXT, 64, 0x2_4000]), 9);
        assert_eq!(read_wide(&mut memory, 0x2_4000), POLISH);
        assert_eq!(call_w(&ctx, &mut memory, "GetWindowTextLengthW", &[hwnd]), 9);
        // (No stale text for the next W caller.)
        assert!(ctx.shared.borrow().gui.wide_arg.is_none());

        write_wide(&mut memory, 0x2_3000, "Gęślą jaźń");
        call_w(&ctx, &mut memory, "SetWindowTextW", &[hwnd, 0x2_3000]);
        assert_eq!(kept(&ctx, hwnd), "Gęślą jaźń");
        assert_eq!(call_w(&ctx, &mut memory, "GetWindowTextW", &[hwnd, 0x2_5000, 64]), 10);
        assert_eq!(read_wide(&mut memory, 0x2_5000), "Gęślą jaźń");
        // GetWindowTextW cut to the buffer.
        call_w(&ctx, &mut memory, "GetWindowTextW", &[hwnd, 0x2_5100, 4]);
        assert_eq!(read_wide(&mut memory, 0x2_5100), "Gęś");

        // An ANSI caller gets the code page's form, with best fits for
        // what it lacks, as Windows' WideCharToMultiByte gives them (#707).
        let _ = memory.write_bytes(0x2_6000, &[0; 64]);
        user::send(&ctx, &mut memory, hwnd, WM_GETTEXT, 64, 0x2_6000);
        assert_eq!(read_cstr(&mut memory, 0x2_6000), b"Gesla jazn");
        // An ANSI caller's text through the code page (a W caller reads
        // its quotation mark as such).
        let _ = memory.write_bytes(0x2_6000, b"5 \x92\0");
        user::send(&ctx, &mut memory, hwnd, WM_SETTEXT, 0, 0x2_6000);
        assert_eq!(kept(&ctx, hwnd), "5 \u{2019}");
        call_w(&ctx, &mut memory, "GetWindowTextW", &[hwnd, 0x2_5000, 64]);
        assert_eq!(read_wide(&mut memory, 0x2_5000), "5 \u{2019}");
    }

    /// A Unicode program's own window procedure in between (WinForms'
    /// TextBox: SendMessageW to its window, its procedure given the text
    /// as UTF-16, CallWindowProcW on to the built-in EDIT): OTW's USER32
    /// passes the text on as ANSI at each step, and the edit still gets
    /// the UTF-16 text the outermost W caller gave, and gives its UTF-16
    /// text back out through each step.
    #[test]
    fn text_passes_whole_through_a_unicode_procedure_to_the_edit_and_back() {
        use crate::win32::unicode::convert_message;
        let ctx = with_controls();
        let mut memory = Sparse::default();
        let hwnd = sent_edit(&ctx, 0);
        write_wide(&mut memory, 0x2_3000, POLISH);
        // SendMessageW -> (ANSI) -> the program's W procedure -> CallWindowProcW -> (ANSI) -> EDIT.
        let mut seen = String::new();
        convert_message(&ctx, &mut memory, false, hwnd, WM_SETTEXT, 0, 0x2_3000, |memory, wparam, ansi| {
            convert_message(&ctx, memory, true, hwnd, WM_SETTEXT, wparam, ansi, |memory, wparam, wide| {
                seen = String::from_utf16_lossy(&crate::win32::unicode::read_wstr(memory, wide));
                convert_message(&ctx, memory, false, hwnd, WM_SETTEXT, wparam, wide, |memory, wparam, ansi| edit_proc(&ctx, memory, hwnd, WM_SETTEXT, wparam, ansi))
            })
        });
        assert_eq!(seen, POLISH, "the program's procedure sees the text whole");
        assert_eq!(kept(&ctx, hwnd), POLISH);
        assert!(ctx.shared.borrow().gui.wide_arg.is_none());

        // GetWindowTextW -> (ANSI) -> W procedure -> CallWindowProcW -> (ANSI) -> EDIT, and back.
        let got = convert_message(&ctx, &mut memory, false, hwnd, WM_GETTEXT, 64, 0x2_4000, |memory, wparam, ansi| {
            convert_message(&ctx, memory, true, hwnd, WM_GETTEXT, wparam, ansi, |memory, wparam, wide| {
                convert_message(&ctx, memory, false, hwnd, WM_GETTEXT, wparam, wide, |memory, wparam, ansi| edit_proc(&ctx, memory, hwnd, WM_GETTEXT, wparam, ansi))
            })
        });
        assert_eq!(got, 9);
        assert_eq!(read_wide(&mut memory, 0x2_4000), POLISH);
    }

    /// Typing: WM_CHAR's UTF-16 units (the keyboard's, a Unicode
    /// window's), a surrogate pair as its two halves; Backspace, Delete
    /// and the arrows take a pair as one character. 0x80-0x9F are an
    /// ANSI program's code page bytes (its curly quotation marks).
    #[test]
    fn an_edit_takes_typed_unicode_characters_and_pairs_as_one() {
        let ctx = ApiContext::default();
        let mut memory = Sparse::default();
        let hwnd = edit_with_font(&ctx, &mut memory, 0, 200, 20, 0, b"");
        for unit in units("Zażółć 😀") {
            edit_proc(&ctx, &mut memory, hwnd, WM_CHAR, u32::from(unit), 1);
        }
        assert_eq!(kept(&ctx, hwnd), POLISH);
        // 'ă' (U+0103) is a letter, not Ctrl+C.
        edit_proc(&ctx, &mut memory, hwnd, WM_CHAR, 0x0103, 1);
        edit_proc(&ctx, &mut memory, hwnd, WM_CHAR, 0x92, 1);
        assert_eq!(kept(&ctx, hwnd), "Zażółć 😀ă\u{2019}");
        edit_proc(&ctx, &mut memory, hwnd, WM_CHAR, 0x08, 1);
        edit_proc(&ctx, &mut memory, hwnd, WM_CHAR, 0x08, 1);
        edit_proc(&ctx, &mut memory, hwnd, WM_CHAR, 0x08, 1);
        assert_eq!(kept(&ctx, hwnd), "Zażółć ", "Backspace takes the emoji's two halves");
        for unit in units("😀x") {
            edit_proc(&ctx, &mut memory, hwnd, WM_CHAR, u32::from(unit), 1);
        }
        // Home, then Right over "Zażółć " and the emoji in one step.
        edit_proc(&ctx, &mut memory, hwnd, WM_KEYDOWN, 0x24, 0);
        for _ in 0..8 {
            edit_proc(&ctx, &mut memory, hwnd, WM_KEYDOWN, 0x27, 0);
        }
        assert_eq!(ctx.shared.borrow().gui.window(hwnd).unwrap().control.caret, 9);
        edit_proc(&ctx, &mut memory, hwnd, WM_KEYDOWN, 0x25, 0);
        assert_eq!(ctx.shared.borrow().gui.window(hwnd).unwrap().control.caret, 7);
        edit_proc(&ctx, &mut memory, hwnd, WM_KEYDOWN, 0x2E, 0);
        assert_eq!(kept(&ctx, hwnd), "Zażółć x", "Delete takes the pair");
    }

    /// The clipboard: WM_PASTE takes CF_UNICODETEXT whole; WM_COPY and
    /// WM_CUT put CF_UNICODETEXT there (and its ANSI form for CF_TEXT
    /// readers).
    #[test]
    fn an_edit_pastes_and_copies_unicode_text_whole() {
        let ctx = ApiContext::default();
        let mut memory = Sparse::default();
        let hwnd = edit_with_font(&ctx, &mut memory, 0, 200, 20, 0, b"[]");
        crate::win32::clipboard::set_unicode_text(&ctx, &mut memory, 0, &units("Zażółć gęślą jaźń 😀\r\nsecond line"));
        edit_proc(&ctx, &mut memory, hwnd, 0x00B1, 1, 1);
        edit_proc(&ctx, &mut memory, hwnd, 0x0302, 0, 0);
        assert_eq!(kept(&ctx, hwnd), "[Zażółć gęślą jaźń 😀]", "a single-line field takes the first line");

        crate::win32::clipboard::set_text(&ctx, &mut memory, 0, b"other");
        // Select "gęślą jaźń 😀" and copy it.
        edit_proc(&ctx, &mut memory, hwnd, 0x00B1, 8, 21);
        edit_proc(&ctx, &mut memory, hwnd, 0x0301, 0, 0);
        assert_eq!(crate::win32::clipboard::get_unicode_text(&ctx, &mut memory), Some(units("gęślą jaźń 😀")));
        assert_eq!(crate::win32::clipboard::get_text(&ctx, &mut memory).map(|t| t[..5].to_vec()), Some(b"gesla".to_vec()), "best fits (#707)");
        // Cut, then paste back.
        edit_proc(&ctx, &mut memory, hwnd, 0x0300, 0, 0);
        assert_eq!(kept(&ctx, hwnd), "[Zażółć ]");
        edit_proc(&ctx, &mut memory, hwnd, 0x0302, 0, 0);
        assert_eq!(kept(&ctx, hwnd), "[Zażółć gęślą jaźń 😀]");
    }

    /// An ANSI program's edit keeps its bytes as they were: text set and
    /// read back through WM_SETTEXT/WM_GETTEXT, EM_REPLACESEL and EM_GETLINE
    /// unchanged, every code page byte included.
    #[test]
    fn an_ansi_edit_keeps_its_bytes() {
        let ctx = ApiContext::default();
        let mut memory = Sparse::default();
        let bytes: Vec<u8> = (0x20..=0xFFu8).collect();
        // (Multiline, scrolling sideways: one line.)
        let hwnd = edit_with_font(&ctx, &mut memory, 0x4 | 0x80, 400, 60, 0, &bytes);
        let end = bytes.len() as u32;
        edit_proc(&ctx, &mut memory, hwnd, 0x00B1, end, end);
        let _ = memory.write_bytes(0x2_5000, b"\x80\x9c!\0");
        edit_proc(&ctx, &mut memory, hwnd, 0x00C2, 0, 0x2_5000);
        let mut expected = bytes.clone();
        expected.extend_from_slice(b"\x80\x9c!");
        assert_eq!(edit_proc(&ctx, &mut memory, hwnd, WM_GETTEXT, 1000, 0x2_6000) as usize, expected.len());
        assert_eq!(read_cstr(&mut memory, 0x2_6000), expected);
        let _ = memory.write_bytes(0x2_7000, &500u16.to_le_bytes());
        let length = edit_proc(&ctx, &mut memory, hwnd, 0x00C4, 0, 0x2_7000) as usize;
        assert_eq!(memory.read_bytes(0x2_7000, length).unwrap(), expected);
        assert_eq!(ctx.shared.borrow().gui.window(hwnd).unwrap().text, expected);
    }

    /// #696: an ANSI program's edit (Windows 95 Notepad's) typed in under
    /// the Polish layout gets each letter as GetMessageA gave the loop, a
    /// Windows-1250 byte, and keeps the letter (as Wine's EDIT converts
    /// WM_CHAR with the input code page); its ANSI text is in 1250 (what
    /// Notepad saves); its copy puts the letters whole on the clipboard
    /// (CF_UNICODETEXT, what Notepad++ pastes), CF_TEXT in 1250 and
    /// CF_LOCALE Polish. Switched back to US (WM_INPUTLANGCHANGE), its
    /// ANSI text is 1252's again, its letters still kept; a Unicode edit's
    /// ANSI text stays 1252.
    #[test]
    fn an_ansi_edit_types_in_the_input_languages_code_page() {
        const WM_CHAR: u32 = 0x0102;
        let ctx = ApiContext::default();
        let mut memory = Sparse::default();
        ctx.shared.borrow_mut().gui.keyboard_layout = crate::win32::kbdlayout::POLISH.hkl();
        let hwnd = edit_with_font(&ctx, &mut memory, 0x4, 200, 60, 0, b"");
        let typed = "ążźęóńćł Ś€";
        for c in typed.chars() {
            let byte = crate::win32::unicode::ansi_char_in(c as u32, 1250);
            edit_proc(&ctx, &mut memory, hwnd, WM_CHAR, byte, 1);
        }
        assert_eq!(kept(&ctx, hwnd), typed);
        let ansi = b"\xB9\xBF\x9F\xEA\xF3\xF1\xE6\xB3 \x8C\x80";
        assert_eq!(edit_proc(&ctx, &mut memory, hwnd, WM_GETTEXT, 100, 0x2_6000), ansi.len() as u32);
        assert_eq!(read_cstr(&mut memory, 0x2_6000), ansi, "1250, as Notepad saves it");
        // Notepad's file read back: WM_SETTEXT of those bytes.
        let _ = memory.write_bytes(0x2_7000, &[&ansi[..], b"\0"].concat());
        edit_proc(&ctx, &mut memory, hwnd, WM_SETTEXT, 0, 0x2_7000);
        assert_eq!(kept(&ctx, hwnd), typed);
        // Ctrl+A, Ctrl+C.
        edit_proc(&ctx, &mut memory, hwnd, 0x00B1, 0, u32::MAX);
        edit_proc(&ctx, &mut memory, hwnd, 0x0301, 0, 0);
        assert_eq!(crate::win32::clipboard::get_unicode_text(&ctx, &mut memory), Some(units(typed)), "whole");
        assert_eq!(crate::win32::clipboard::get_text(&ctx, &mut memory), Some(ansi.to_vec()), "CF_TEXT in 1250");
        let locale = crate::win32::clipboard::convert(crate::win32::clipboard::CF_LOCALE, &|cf| {
            ctx.shared.borrow().clipboard.entries.iter().find(|(f, _)| *f == crate::win32::clipboard::ClipFormat::Standard(cf)).map(|(_, b)| b.clone())
        });
        assert_eq!(locale, Some(0x0415u32.to_le_bytes().to_vec()), "CF_LOCALE: Polish");
        // US again: the letters stay; the ANSI text is 1252's.
        ctx.shared.borrow_mut().gui.keyboard_layout = crate::win32::kbdlayout::HKL_US;
        edit_proc(&ctx, &mut memory, hwnd, crate::win32::kbdapi::WM_INPUTLANGCHANGE, 0, crate::win32::kbdlayout::HKL_US);
        assert_eq!(kept(&ctx, hwnd), typed);
        assert_eq!(edit_proc(&ctx, &mut memory, hwnd, WM_GETTEXT, 100, 0x2_6000), ansi.len() as u32);
        assert_eq!(read_cstr(&mut memory, 0x2_6000), b"azze\xF3ncl S\x80", "best fits (#707)");
        // A Unicode edit keeps 1252 for its ANSI text whatever the layout.
        ctx.shared.borrow_mut().gui.keyboard_layout = crate::win32::kbdlayout::POLISH.hkl();
        let wide = edit_with_font(&ctx, &mut memory, 0x4, 200, 60, 0, b"");
        ctx.shared.borrow_mut().gui.window_mut(wide).unwrap().wide_created = true;
        for c in "ą€".chars() {
            edit_proc(&ctx, &mut memory, wide, WM_CHAR, c as u32, 1);
        }
        assert_eq!(kept(&ctx, wide), "ą€");
        assert_eq!(ctx.shared.borrow().gui.window(wide).unwrap().text, b"a\x80", "ą's best fit in 1252 (#707)");
    }

    /// EM_GETLINE and EM_REPLACESEL from a W caller: UTF-16 whole.
    #[test]
    fn em_getline_and_em_replacesel_pass_unicode_text_whole() {
        let ctx = with_controls();
        let mut memory = Sparse::default();
        let hwnd = sent_edit(&ctx, 0x4);
        write_wide(&mut memory, 0x2_3000, "Zażółć\r\njaźń 😀");
        call_w(&ctx, &mut memory, "SendMessageW", &[hwnd, WM_SETTEXT, 0, 0x2_3000]);
        let _ = memory.write_bytes(0x2_4000, &64u16.to_le_bytes());
        let length = call_w(&ctx, &mut memory, "SendMessageW", &[hwnd, 0x00C4, 1, 0x2_4000]);
        assert_eq!(length, 7);
        let line: Vec<u16> = memory.read_bytes(0x2_4000, 14).unwrap().chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
        assert_eq!(String::from_utf16_lossy(&line), "jaźń 😀");
        edit_proc(&ctx, &mut memory, hwnd, 0x00B1, 0, 0);
        write_wide(&mut memory, 0x2_3000, "Żółw ");
        call_w(&ctx, &mut memory, "SendMessageW", &[hwnd, 0x00C2, 0, 0x2_3000]);
        assert_eq!(kept(&ctx, hwnd), "Żółw Zażółć\r\njaźń 😀");
    }

    // ── #675-#679: Unicode windows beyond the edit ─────────────────────

    const LISTBOX_PROC: u32 = 0x7000_0220;
    const COMBO_PROC: u32 = 0x7000_0224;
    const DEF_PROC: u32 = 0x7000_0228;

    /// The built-in controls' procedures and classes, so that windows are
    /// made through CreateWindowExA/W and reached through USER32.
    fn unicode_ctx() -> ApiContext {
        let procs = [
            (BUTTON_PROC, "OTW_ButtonProc"),
            (STATIC_PROC, "OTW_StaticProc"),
            (EDIT_PROC, "OTW_EditProc"),
            (DEF_DLG_PROC, "DefDlgProcA"),
            (LISTBOX_PROC, "OTW_ListBoxProc"),
            (COMBO_PROC, "OTW_ComboBoxProc"),
            (DEF_PROC, "DefWindowProcA"),
        ];
        let ctx = ApiContext {
            procs: std::rc::Rc::new(procs.iter().map(|&(va, name)| (va, name.to_string())).collect()),
            builtin: std::rc::Rc::new(procs.iter().map(|&(va, name)| (name.to_string(), va)).collect()),
            ..ApiContext::default()
        };
        {
            let mut shared = ctx.shared.borrow_mut();
            for (name, wndproc) in [("Button", BUTTON_PROC), ("Static", STATIC_PROC), ("Edit", EDIT_PROC), ("ListBox", LISTBOX_PROC), ("ComboBox", COMBO_PROC), ("Frame", DEF_PROC)] {
                shared.gui.classes.push(crate::win32::GuestClass { name: name.into(), wndproc, ..Default::default() });
            }
            shared.gui.windows.push(crate::win32::GuestWindow { hwnd: 0x20, class: "Frame".into(), wndproc: DEF_PROC, visible: true, width: 300, height: 200, ..Default::default() });
        }
        ctx
    }

    /// A child of window 0x20 made by CreateWindowExW (`wide`) or
    /// CreateWindowExA, its title `title` in that form.
    fn made(ctx: &ApiContext, memory: &mut Sparse, wide: bool, class: &str, title: &str, style: u32) -> u32 {
        let (class_va, title_va) = (0x2_8000, 0x2_8800);
        if wide {
            write_wide(memory, class_va, class);
            write_wide(memory, title_va, title);
        } else {
            memory.write_bytes(class_va, &[class.as_bytes(), b"\0"].concat()).unwrap();
            memory.write_bytes(title_va, &[crate::win32::unicode::string_to_ansi(title).as_slice(), b"\0"].concat()).unwrap();
        }
        let args = [0, class_va, title_va, WS_CHILD | WS_VISIBLE | style, 10, 10, 250, 40, 0x20, 0, 0, 0];
        if wide {
            call_w(ctx, memory, "CreateWindowExW", &args)
        } else {
            crate::win32::dispatch_with_memory(ctx, memory, "USER32.dll", crate::kernel::pe::ImportName::named("CreateWindowExA"), &args, 0).map_or(0, |o| o.value)
        }
    }

    fn get_text_w(ctx: &ApiContext, memory: &mut Sparse, hwnd: u32) -> String {
        let _ = memory.write_bytes(0x2_9000, &[0; 256]);
        call_w(ctx, memory, "GetWindowTextW", &[hwnd, 0x2_9000, 64]);
        read_wide(memory, 0x2_9000)
    }

    fn set_text_w(ctx: &ApiContext, memory: &mut Sparse, hwnd: u32, text: &str) {
        write_wide(memory, 0x2_3000, text);
        call_w(ctx, memory, "SetWindowTextW", &[hwnd, 0x2_3000]);
    }

    /// #675: IsWindowUnicode answers by the window's procedure: a
    /// procedure of the program's that came through a W function
    /// (RegisterClassW, SetWindowLongW), or a built-in control made by
    /// CreateWindowExW, is Unicode; CreateWindowExA's control and an A
    /// procedure are not.
    #[test]
    fn is_window_unicode_follows_the_procedure_and_its_maker() {
        use crate::win32::misc::is_window_unicode;
        let ctx = unicode_ctx();
        let mut memory = Sparse::default();
        let wide_edit = made(&ctx, &mut memory, true, "Edit", "", 0);
        let ansi_edit = made(&ctx, &mut memory, false, "Edit", "", 0);
        let wide_button = made(&ctx, &mut memory, true, "Button", "OK", 0);
        assert!(wide_edit != 0 && ansi_edit != 0 && wide_button != 0);
        assert!(is_window_unicode(&ctx, wide_edit), "CreateWindowExW's edit");
        assert!(is_window_unicode(&ctx, wide_button), "CreateWindowExW's button");
        assert!(!is_window_unicode(&ctx, ansi_edit), "CreateWindowExA's edit");
        assert!(!ctx.shared.borrow().gui.creating_wide, "the mark does not outlive the call");
        // Through the USER32 call, as a program makes it.
        let call = |memory: &mut Sparse, hwnd: u32| crate::win32::dispatch_with_memory(&ctx, memory, "USER32.dll", &crate::kernel::pe::ImportName::ByName("IsWindowUnicode".into()), &[hwnd], 0).map_or(9, |o| o.value);
        assert_eq!(call(&mut memory, wide_edit), 1);
        assert_eq!(call(&mut memory, ansi_edit), 0);
        assert_eq!(call(&mut memory, 0x9999), 0, "no such window");
        // A program's procedures: a W class's, an A class's.
        const W_PROC: u32 = 0x40_9100;
        const A_PROC: u32 = 0x40_9200;
        const SUBCLASS: u32 = 0x40_9300;
        crate::win32::unicode::mark_unicode(&ctx, W_PROC);
        ctx.shared.borrow_mut().gui.windows.push(crate::win32::GuestWindow { hwnd: 0x60, wndproc: W_PROC, ..Default::default() });
        ctx.shared.borrow_mut().gui.windows.push(crate::win32::GuestWindow { hwnd: 0x64, wndproc: A_PROC, ..Default::default() });
        assert!(is_window_unicode(&ctx, 0x60));
        assert!(!is_window_unicode(&ctx, 0x64));
        // Subclassed with SetWindowLongW(GWL_WNDPROC): Unicode now.
        call_w(&ctx, &mut memory, "SetWindowLongW", &[0x64, (-4i32) as u32, SUBCLASS]);
        assert_eq!(ctx.shared.borrow().gui.window(0x64).unwrap().wndproc, SUBCLASS);
        assert!(is_window_unicode(&ctx, 0x64));
        // ... and CreateWindowExA's edit subclassed so by a Unicode
        // program (WinForms' NativeWindow).
        call_w(&ctx, &mut memory, "SetWindowLongW", &[ansi_edit, (-4i32) as u32, SUBCLASS]);
        assert!(is_window_unicode(&ctx, ansi_edit));
    }

    /// #729: DefWindowProc answers WM_NOTIFYFORMAT as the window takes its
    /// text (NFR_UNICODE or NFR_ANSI): a tooltip asks its tools' windows
    /// which TTN_GETDISPINFO to send.
    #[test]
    fn def_window_proc_answers_notifyformat_by_the_windows_character_set() {
        let ctx = unicode_ctx();
        let mut memory = Sparse::default();
        let wide_edit = made(&ctx, &mut memory, true, "Edit", "", 0);
        let ansi_edit = made(&ctx, &mut memory, false, "Edit", "", 0);
        assert_eq!(crate::win32::user::def_window_proc(&ctx, &mut memory, wide_edit, 0x0055, 0, 3), 2);
        assert_eq!(crate::win32::user::def_window_proc(&ctx, &mut memory, ansi_edit, 0x0055, 0, 3), 1);
    }

    const POLISH_TITLE: &str = "Zażółć gęślą jaźń 😀";

    /// #677: a window's title and a static's or button's text given by a
    /// W caller (SetWindowTextW, CreateWindowExW) come back whole through
    /// GetWindowTextW and WM_GETTEXT; GetWindowTextLengthW counts its
    /// UTF-16 units; an ANSI caller gets the code page's form, with best
    /// fits for what it lacks (#707).
    #[test]
    fn titles_and_static_and_button_text_keep_unicode() {
        let ctx = unicode_ctx();
        let mut memory = Sparse::default();
        for class in ["Static", "Button", "Frame"] {
            let hwnd = made(&ctx, &mut memory, true, class, POLISH_TITLE, 0);
            assert_eq!(ctx.shared.borrow().gui.window(hwnd).unwrap().title, POLISH_TITLE, "{class}: CreateWindowExW's title whole");
            assert_eq!(get_text_w(&ctx, &mut memory, hwnd), POLISH_TITLE, "{class}");
            set_text_w(&ctx, &mut memory, hwnd, "Gęślą");
            assert_eq!(ctx.shared.borrow().gui.window(hwnd).unwrap().title, "Gęślą", "{class}: SetWindowTextW's");
            assert_eq!(get_text_w(&ctx, &mut memory, hwnd), "Gęślą", "{class}");
            set_text_w(&ctx, &mut memory, hwnd, POLISH_TITLE);
            assert_eq!(call_w(&ctx, &mut memory, "GetWindowTextLengthW", &[hwnd]), 20, "{class}: UTF-16 units");
            // SendMessageW(WM_GETTEXT), cut to the buffer.
            assert_eq!(call_w(&ctx, &mut memory, "SendMessageW", &[hwnd, WM_GETTEXT, 7, 0x2_9100]), 6);
            assert_eq!(read_wide(&mut memory, 0x2_9100), "Zażółć", "{class}");
            // An ANSI caller: the code page's form, best fits (#707).
            let _ = memory.write_bytes(0x2_9200, &[0; 64]);
            user::send(&ctx, &mut memory, hwnd, WM_GETTEXT, 64, 0x2_9200);
            assert_eq!(read_cstr(&mut memory, 0x2_9200), b"Zaz\xf3lc gesla jazn ??", "{class}: best fits (#707)");
        }
        // A top-level window's title is what the taskbar and caption show
        // (the desktop passes `title` on) and what another process's
        // FindWindowW looks for.
        let (me, other) = crate::win32::kobj::with(|k| (k.new_pid(1, false), k.new_pid(1, false)));
        ctx.shared.borrow_mut().pid = me;
        write_wide(&mut memory, 0x2_8000, "Frame");
        write_wide(&mut memory, 0x2_8800, POLISH_TITLE);
        let frame = call_w(&ctx, &mut memory, "CreateWindowExW", &[0, 0x2_8000, 0x2_8800, WS_VISIBLE, 0, 0, 200, 100, 0, 0, 0, 0]);
        assert_eq!(ctx.shared.borrow().gui.window(frame).unwrap().title, POLISH_TITLE);
        crate::win32::kobj::with(|k| k.add_window(frame, me));
        assert_eq!(crate::win32::kobj::with(|k| k.find_top_level(other, 0, false, None, Some(POLISH_TITLE))), frame);
        crate::win32::kobj::with(|k| {
            k.end(me, 0);
            k.end(other, 0);
        });
        // An ANSI program's titles keep their bytes (its quotation mark
        // as such).
        let ansi = made(&ctx, &mut memory, false, "Static", "", 0);
        let _ = memory.write_bytes(0x2_9300, b"It\x92s \xe9t\xe9\0");
        crate::win32::dispatch_with_memory(&ctx, &mut memory, "USER32.dll", crate::kernel::pe::ImportName::named("SetWindowTextA"), &[ansi, 0x2_9300], 0);
        user::send(&ctx, &mut memory, ansi, WM_GETTEXT, 64, 0x2_9400);
        assert_eq!(read_cstr(&mut memory, 0x2_9400), b"It\x92s \xe9t\xe9");
        assert_eq!(get_text_w(&ctx, &mut memory, ansi), "It\u{2019}s été");
        assert!(ctx.shared.borrow().gui.wide_arg.is_none());
    }

    /// #677: LB_ADDSTRING and CB_ADDSTRING from a W caller keep their
    /// items whole: LB_GETTEXT, CB_GETLBTEXT and the combo's field (its
    /// WM_GETTEXT once an item is chosen) give them back; LB_FINDSTRING
    /// tells apart items that differ only outside the code page. ANSI
    /// callers get the code page's form and their bytes back.
    #[test]
    fn list_and_combo_boxes_keep_unicode_items() {
        let ctx = unicode_ctx();
        let mut memory = Sparse::default();
        let list = made(&ctx, &mut memory, true, "ListBox", "", 0);
        let combo = made(&ctx, &mut memory, true, "ComboBox", "", 3); // CBS_DROPDOWNLIST
        let send_w = |memory: &mut Sparse, hwnd: u32, msg: u32, wparam: u32, text: &str| {
            write_wide(memory, 0x2_3000, text);
            call_w(&ctx, memory, "SendMessageW", &[hwnd, msg, wparam, 0x2_3000])
        };
        for (hwnd, add, get, find_exact) in [(list, 0x0180, 0x0189, 0x01A2), (combo, 0x0143, 0x0148, 0x0158)] {
            assert_eq!(send_w(&mut memory, hwnd, add, 0, POLISH_TITLE), 0);
            assert_eq!(send_w(&mut memory, hwnd, add, 0, "Zaźółć"), 1);
            assert_eq!(send_w(&mut memory, hwnd, add, 0, "Żółw"), 2);
            let _ = memory.write_bytes(0x2_9000, &[0; 128]);
            assert_eq!(call_w(&ctx, &mut memory, "SendMessageW", &[hwnd, get, 0, 0x2_9000]), 20, "{hwnd:#x}: its length in UTF-16 units");
            assert_eq!(read_wide(&mut memory, 0x2_9000), POLISH_TITLE);
            call_w(&ctx, &mut memory, "SendMessageW", &[hwnd, get, 1, 0x2_9000]);
            assert_eq!(read_wide(&mut memory, 0x2_9000), "Zaźółć");
            // "Zażółć" and "Zaźółć" are both "Za?ó??" in the code page.
            assert_eq!(send_w(&mut memory, hwnd, find_exact, u32::MAX, "Zaźółć"), 1, "{hwnd:#x}: LB/CB_FINDSTRINGEXACT");
            assert_eq!(send_w(&mut memory, hwnd, find_exact, u32::MAX, "zaźółć"), 1, "ASCII letters in any case");
            assert_eq!(send_w(&mut memory, hwnd, find_exact - if hwnd == list { 0x13 } else { 0xC }, u32::MAX, "Żół"), 2, "{hwnd:#x}: LB/CB_FINDSTRING, a prefix");
            // An ANSI caller.
            let _ = memory.write_bytes(0x2_9000, &[0; 128]);
            user::send(&ctx, &mut memory, hwnd, get, 2, 0x2_9000);
            assert_eq!(read_cstr(&mut memory, 0x2_9000), b"?\xf3?w", "{hwnd:#x}: an ANSI caller, the code page's form");
            let _ = memory.write_bytes(0x2_9100, b"caf\xe9 \x93x\x94\0");
            user::send(&ctx, &mut memory, hwnd, add, 0, 0x2_9100);
            user::send(&ctx, &mut memory, hwnd, get, 3, 0x2_9200);
            assert_eq!(read_cstr(&mut memory, 0x2_9200), b"caf\xe9 \x93x\x94", "{hwnd:#x}: an ANSI program's bytes");
            call_w(&ctx, &mut memory, "SendMessageW", &[hwnd, get, 3, 0x2_9000]);
            assert_eq!(read_wide(&mut memory, 0x2_9000), "café \u{201C}x\u{201D}");
        }
        // The combo's field shows the chosen item whole.
        call_w(&ctx, &mut memory, "SendMessageW", &[combo, 0x014E, 0, 0]); // CB_SETCURSEL
        assert_eq!(get_text_w(&ctx, &mut memory, combo), POLISH_TITLE);
        call_w(&ctx, &mut memory, "SendMessageW", &[combo, 0x014E, 1, 0]);
        assert_eq!(get_text_w(&ctx, &mut memory, combo), "Zaźółć");
        // GetDlgItemTextW of the combo, as a dialog reads it.
        ctx.shared.borrow_mut().gui.window_mut(combo).unwrap().id = 7;
        call_w(&ctx, &mut memory, "GetDlgItemTextW", &[0x20, 7, 0x2_9500, 64]);
        assert_eq!(read_wide(&mut memory, 0x2_9500), "Zaźółć");
    }

    /// #676, #677: a drop-down combo's field takes typed UTF-16
    /// characters (the keyboard's, a Unicode window's), Backspace a
    /// surrogate pair whole; SetWindowTextW sets it whole.
    #[test]
    fn a_combo_boxs_field_takes_typed_unicode() {
        let ctx = unicode_ctx();
        let mut memory = Sparse::default();
        let combo = made(&ctx, &mut memory, true, "ComboBox", "", 2); // CBS_DROPDOWN
        for unit in units("Gęś 😀") {
            call_w(&ctx, &mut memory, "SendMessageW", &[combo, WM_CHAR, u32::from(unit), 1]);
        }
        assert_eq!(get_text_w(&ctx, &mut memory, combo), "Gęś 😀");
        call_w(&ctx, &mut memory, "SendMessageW", &[combo, WM_CHAR, 0x08, 1]);
        assert_eq!(get_text_w(&ctx, &mut memory, combo), "Gęś ", "Backspace takes the pair");
        // An ANSI program's curly quotation mark (its code page's byte).
        user::send(&ctx, &mut memory, combo, WM_CHAR, 0x92, 1);
        assert_eq!(get_text_w(&ctx, &mut memory, combo), "Gęś \u{2019}");
        set_text_w(&ctx, &mut memory, combo, POLISH_TITLE);
        assert_eq!(get_text_w(&ctx, &mut memory, combo), POLISH_TITLE);
    }

    /// #677: a check box's, a group box's and a push button's labels, a
    /// list box's items and a combo box's field are drawn with the
    /// characters themselves in the control's TrueType font: text the
    /// code page lacks ("ЖЖЖЖЖЖ") is as wide as the font makes it, not
    /// as wide as "??????".
    #[test]
    fn controls_draw_unicode_text_in_their_truetype_font() {
        let ctx = unicode_ctx();
        let mut memory = Sparse::default();
        let Some((font, face)) = dejavu(&ctx) else { return };
        let label = "ЖЖЖЖЖЖ";
        let width: i32 = label.chars().map(|c| face.char_advance(c as u32)).sum();
        assert!(width - 6 * face.char_advance(u32::from('?')) > 12, "{width}: wider than the '?'s");
        let check = made(&ctx, &mut memory, true, "Button", label, 3);
        let group = made(&ctx, &mut memory, true, "Button", label, 7);
        let list = made(&ctx, &mut memory, true, "ListBox", "", 0x40);
        let combo = made(&ctx, &mut memory, true, "ComboBox", "", 3);
        let places = [(check, 10, 15), (group, 40, 40), (list, 100, 40), (combo, 150, 30)];
        for (hwnd, y, height) in places {
            let mut shared = ctx.shared.borrow_mut();
            let w = shared.gui.window_mut(hwnd).unwrap();
            (w.y, w.height, w.font, w.visible) = (y, height, font, true);
        }
        write_wide(&mut memory, 0x2_3000, label);
        call_w(&ctx, &mut memory, "SendMessageW", &[list, 0x0180, 0, 0x2_3000]);
        call_w(&ctx, &mut memory, "SendMessageW", &[combo, 0x0143, 0, 0x2_3000]);
        call_w(&ctx, &mut memory, "SendMessageW", &[combo, 0x014E, 0, 0]);
        let get_dc = |memory: &mut Sparse, hwnd: u32| crate::win32::user::dispatch(&ctx, memory, &crate::kernel::pe::ImportName::ByName("GetDC".into()), &[hwnd], 0).unwrap().value;
        for hwnd in [check, group] {
            let hdc = get_dc(&mut memory, hwnd);
            paint_button(&ctx, &mut memory, hwnd, hdc);
        }
        let hdc = get_dc(&mut memory, list);
        listbox_paint(&ctx, &mut memory, list, hdc);
        let hdc = get_dc(&mut memory, combo);
        combo_paint(&ctx, &mut memory, combo, hdc);
        let shared = ctx.shared.borrow();
        let surface = shared.gdi.surfaces.get(&0x20).unwrap();
        // The rightmost dark (text) pixel in rows top..bottom, from `from`
        // to the control's right (the combo's: left of its button): a
        // smoothed pixel of level 12 or more (`ttfont::smoothed_alpha`),
        // not the group box's grey frame.
        let right = |from: i32, top: i32, bottom: i32, to: i32| {
            (from..to).rev().find(|&x| (top..bottom).any(|y| surface.get(x, y).is_some_and(|c| (c >> 16 & 0xFF) + (c >> 8 & 0xFF) + (c & 0xFF) < 430)))
        };
        // The check box's label starts 17 pixels in, the group box's 9, the
        // list's items 2, the combo's field 4 (inside its sunken frame).
        for (name, left, top, bottom) in [("check box", 10 + 17, 10, 25), ("group box", 10 + 9, 40, 40 + 19), ("list box", 10 + 2, 100, 100 + 19), ("combo box", 10 + 4, 153, 150 + 17)] {
            let to = if name == "combo box" { 10 + 250 - 20 } else { 300 };
            let end = right(left + 1, top, bottom, to).unwrap_or(0);
            assert!((left + width - 4..=left + width).contains(&end), "{name}'s text ends at {end}, {width} pixels from {left}");
        }
    }

    /// #677: a dialog template's strings are UTF-16: a control's text and
    /// the dialog's title are kept whole (their ANSI form as before), and
    /// a window made with such a title keeps it.
    #[test]
    fn a_dialog_templates_text_is_kept_whole() {
        let mut t = Vec::new();
        t.extend_from_slice(&0x80C8_0000u32.to_le_bytes()); // style
        t.extend_from_slice(&0u32.to_le_bytes());
        for value in [1u16, 0, 0, 100, 60, 0, 0] {
            t.extend_from_slice(&value.to_le_bytes());
        }
        t.extend(wide_z("Zażółć"));
        while t.len() % 4 != 0 {
            t.push(0);
        }
        t.extend_from_slice(&0x5000_0000u32.to_le_bytes());
        t.extend_from_slice(&0u32.to_le_bytes());
        for value in [7u16, 7, 50, 14, 1] {
            t.extend_from_slice(&value.to_le_bytes());
        }
        t.extend_from_slice(&0xFFFFu16.to_le_bytes());
        t.extend_from_slice(&0x0082u16.to_le_bytes()); // Static
        t.extend(wide_z("Gęślą \u{2019}"));
        t.extend_from_slice(&0u16.to_le_bytes());
        let template = parsed(&t);
        assert_eq!(template.title, b"Za?\xf3??", "the ANSI form as before");
        assert_eq!(String::from_utf16_lossy(&template.title_wide), "Zażółć");
        assert_eq!(template.items[0].title, b"G??l? ?");
        assert_eq!(String::from_utf16_lossy(&template.items[0].title_wide), "Gęślą \u{2019}");
        // Plain Latin-1 needs no UTF-16 copy.
        assert!(parsed(&dialog_template(0, false, None)).items[0].title_wide.is_empty());
        let ctx = unicode_ctx();
        let mut memory = Sparse::default();
        let item = &template.items[0];
        let params = CreateParams { class: "Static".into(), title: item.title.clone(), title_wide: Some(item.title_wide.clone()), style: WS_CHILD, parent: 0x20, width: 50, height: 14, ..CreateParams::default() };
        let hwnd = user::create_window(&ctx, &mut memory, params);
        assert_eq!(get_text_w(&ctx, &mut memory, hwnd), "Gęślą \u{2019}");
        let params = CreateParams { class: "Edit".into(), title: item.title.clone(), title_wide: Some(item.title_wide.clone()), style: WS_CHILD, parent: 0x20, width: 50, height: 14, ..CreateParams::default() };
        let edit = user::create_window(&ctx, &mut memory, params);
        assert_eq!(kept(&ctx, edit), "Gęślą \u{2019}");
    }

    /// #862 (Windows Server 2022 and 2025, run 50366315121): an edit
    /// made with WS_BORDER drops the style (50000080 of 50800080) and
    /// keeps its whole window as its client area, 150 x 24, drawing the
    /// border there; with WS_EX_CLIENTEDGE too it keeps the style and
    /// the border is the window's (a client area 144 x 18).
    #[test]
    fn an_edit_made_with_ws_border_draws_it_in_its_client_area() {
        let ctx = unicode_ctx();
        let mut memory = Sparse::default();
        let mut make = |ex_style: u32| {
            let params = CreateParams { class: "Edit".into(), style: WS_CHILD | 0x0080_0080, ex_style, parent: 0x20, width: 150, height: 24, ..CreateParams::default() };
            let hwnd = user::create_window(&ctx, &mut memory, params);
            let shared = ctx.shared.borrow();
            let w = shared.gui.window(hwnd).unwrap();
            (w.style & 0x0080_0000 != 0, w.control.border, client_size(w))
        };
        assert_eq!(make(0), (false, true, (150, 24)));
        assert_eq!(make(0x200), (true, false, (144, 18)));
    }

    /// #678: a Unicode edit's EM_GETHANDLE buffer holds its text as
    /// UTF-16, and EM_SETHANDLE takes UTF-16; an ANSI edit's holds its
    /// bytes, as before.
    #[test]
    fn em_gethandle_of_a_unicode_edit_holds_utf16() {
        let ctx = unicode_ctx();
        let mut memory = Sparse::default();
        let wide = made(&ctx, &mut memory, true, "Edit", POLISH_TITLE, 0x4);
        let handle = call_w(&ctx, &mut memory, "SendMessageW", &[wide, 0x00BD, 0, 0]);
        assert_ne!(handle, 0);
        // The handle is a moveable HLOCAL: the text is where LocalLock
        // says (#661).
        let locked = |ctx: &ApiContext, handle: u32| ctx.shared.borrow().heap.global_data(handle).unwrap().0;
        assert_eq!(read_wide(&mut memory, locked(&ctx, handle)), POLISH_TITLE);
        // A document handed over in a buffer of WCHARs (several pages).
        let document: String = "Gęślą jaźń 😀\r\n".repeat(400);
        let buffer = ctx.shared.borrow_mut().heap.alloc(document.len() as u32 * 2 + 2).unwrap();
        write_wide(&mut memory, buffer, &document);
        call_w(&ctx, &mut memory, "SendMessageW", &[wide, 0x00BC, buffer, 0]);
        assert_eq!(kept(&ctx, wide), document);
        let handle = call_w(&ctx, &mut memory, "SendMessageW", &[wide, 0x00BD, 0, 0]);
        assert_eq!(crate::win32::unicode::read_long_wstr(&mut memory, locked(&ctx, handle)), units(&document));
        // An ANSI edit: bytes.
        let ansi = made(&ctx, &mut memory, false, "Edit", "caf\u{e9}", 0x4);
        let handle = user::send(&ctx, &mut memory, ansi, 0x00BD, 0, 0);
        assert_eq!(read_cstr(&mut memory, locked(&ctx, handle)), b"caf\xe9");
        let _ = memory.write_bytes(0x2_9600, b"na\xefve \x93q\x94\0");
        user::send(&ctx, &mut memory, ansi, 0x00BC, 0x2_9600, 0);
        assert_eq!(ctx.shared.borrow().gui.window(ansi).unwrap().text, b"na\xefve \x93q\x94");
    }

    /// #679: WM_SETTEXT and WM_GETTEXT a W caller of another process
    /// sends to this process's edit come and go as UTF-16 whole; an ANSI
    /// sender gets the code page's form.
    #[test]
    fn settext_and_gettext_from_another_process_keep_unicode() {
        use crate::win32::xmsg::{self, Kind, Message};
        let (owner, other) = crate::win32::kobj::with(|k| (k.new_pid(1, false), k.new_pid(1, false)));
        let receiver = unicode_ctx();
        receiver.shared.borrow_mut().pid = owner;
        let mut memory = Sparse::default();
        let edit = made(&receiver, &mut memory, true, "Edit", "", 0);
        // Its handle in the receiver's range, known to the other process.
        let hwnd = crate::win32::kobj::window_slot(owner) << crate::win32::kobj::HWND_SLOT_SHIFT | 0x1000;
        {
            let mut shared = receiver.shared.borrow_mut();
            let w = shared.gui.window_mut(edit).unwrap();
            w.hwnd = hwnd;
            w.thread = memory.current_thread();
        }
        crate::win32::kobj::with(|k| k.add_window(hwnd, owner));
        // The sender's memory: its text and its buffer.
        let mut sender = Sparse::default();
        write_wide(&mut sender, 0x5000, POLISH_TITLE);
        let mut read = |at: u32, len: u32| sender.read_bytes(at, len as usize);
        for wide in [true, false] {
            let message = |msg: u32, wparam: u32, data| Message { id: 0, high: (0, 0), from: other, thread: 1, hwnd, message: msg, wparam, lparam: 0x6000, wide, kind: Kind::Sent, data };
            if wide {
                let data = xmsg::marshal(WM_SETTEXT, 0, 0x5000, true, false, &mut read);
                let id = xmsg::deliver_to(owner, message(WM_SETTEXT, 0, data));
                assert!(crate::win32::user::deliver_sent(&receiver, &mut memory));
                assert_eq!(xmsg::take_answer(id).map(|r| r.result), Some(1));
                assert_eq!(kept(&receiver, hwnd), POLISH_TITLE, "the sender's text whole");
            }
            let data = xmsg::marshal(WM_GETTEXT, 64, 0x6000, wide, false, &mut read);
            let id = xmsg::deliver_to(owner, message(WM_GETTEXT, 64, data));
            assert!(crate::win32::user::deliver_sent(&receiver, &mut memory));
            let reply = xmsg::take_answer(id).unwrap();
            assert_eq!(reply.result, 20);
            let back = reply.data.unwrap();
            if wide {
                let got: Vec<u16> = back.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).take_while(|&u| u != 0).collect();
                assert_eq!(String::from_utf16_lossy(&got), POLISH_TITLE, "the receiver's text whole");
            } else {
                assert_eq!(&back[..21], b"Zaz\xf3lc gesla jazn ??\0", "an ANSI sender: the code page's form, best fits (#707)");
            }
        }
        crate::win32::kobj::with(|k| k.end(owner, 0));
    }

    /// The edit draws and measures the characters the code page lacks in
    /// its TrueType font: a character wider than '?' moves the caret
    /// further.
    #[test]
    fn an_edit_measures_unicode_characters_in_its_truetype_font() {
        let ctx = ApiContext::default();
        let mut memory = Sparse::default();
        let Some((handle, font)) = dejavu(&ctx) else { return };
        let hwnd = edit_with_font(&ctx, &mut memory, 0, 300, 30, handle, b"");
        for unit in units("Ж?") {
            edit_proc(&ctx, &mut memory, hwnd, WM_CHAR, u32::from(unit), 1);
        }
        let x = |memory: &mut Sparse, index: u32| edit_proc(&ctx, memory, hwnd, 0x00D6, index, 0) as u16 as i32;
        let (zhe, question) = (x(&mut memory, 1) - x(&mut memory, 0), font.char_advance(u32::from('?')));
        assert_eq!(zhe, font.char_advance(0x416), "Ж measured as itself");
        assert_ne!(zhe, question);
    }

    /// #887, as Windows (LABELS6 guest, run 50394543470, "nnnnn mm
    /// nnnnnn" in DejaVu Sans 16 and 24: 150 and 229 wide, lines of 19
    /// and 28): BCM_GETIDEALSIZE of comctl32 version 6's button. A push
    /// button 158 x 27 and 237 x 36; a check box and a radio button 170
    /// x 21 and 251 x 30; a BS_PUSHLIKE check box 176 x 27 and 257 x 36;
    /// a three-state box, a group box and a button without a label the
    /// size they have. Version 5's button answers 0 and leaves the SIZE
    /// alone.
    /// Segoe UI's widths of "n", "m" and the blank at 16 and 12 pixels
    /// (`taskdlg.c` round 959, run 50496667160: "nnnnn mm nnnnnn" 135 and
    /// 105, each the sum of its letters').
    fn segoe_width(text: &[u16], n: i32, m: i32, blank: i32) -> i32 {
        text.iter().map(|u| match *u as u8 { b'n' => n, b'm' => m, b' ' => blank, other => panic!("no width for {:?}", other as char) }).sum()
    }

    /// "60:58x41" tokens: the width given and the answer.
    fn given_answers(answers: &str) -> Vec<(i32, (i32, i32))> {
        answers
            .split_whitespace()
            .filter_map(|token| {
                let (given, size) = token.split_once(':')?;
                let (w, h) = size.split('(').next()?.split_once('x')?;
                Some((given.parse().ok()?, (w.parse().ok()?, h.parse().ok()?)))
            })
            .collect()
    }

    /// #959: BCM_GETIDEALSIZE of a command link, every answer Windows
    /// gave for a title and a note of "n", "m" and blanks, whatever font
    /// the button had (`command_link_ideal`): the texts in the theme's
    /// fonts broken into what is left of the width given, 41 high at
    /// least; a title wider than the room cut to the letters that fit
    /// when it is one word; the shield's 16 pixels in the arrow's place.
    #[test]
    fn a_command_links_ideal_size_is_what_windows_measured() {
        let title_width = |t: &[u16]| segoe_width(t, 9, 14, 4);
        let note_width = |t: &[u16]| segoe_width(t, 7, 11, 3);
        let units = |s: &str| s.encode_utf16().collect::<Vec<u16>>();
        let plain = |s: &str| s.chars().all(|c| matches!(c, 'n' | 'm' | ' '));
        let mut checked = 0;
        for line in include_str!("testdata/button-ideal-windows.txt").lines() {
            let Some(rest) = line.strip_prefix("r959 b command link") else { continue };
            // ", font F, title "T", note "N": answers", or " wrapping, title "T": answers".
            let Some((head, answers)) = rest.split_once("\": ") else { continue };
            let Some((_, title)) = head.split_once("title \"") else { continue };
            let (title, note) = match title.split_once("\", note \"") {
                Some((title, note)) => (title, if note == "(none)" { "" } else { note }),
                None => (title, ""),
            };
            if !plain(title) || !plain(note) {
                continue;
            }
            for (given, size) in given_answers(answers) {
                assert_eq!(command_link_ideal(&units(title), &units(note), command_link_padding(false, true), given, &title_width, &note_width), size, "{title:?} {note:?} given {given}");
                checked += 1;
            }
        }
        assert_eq!(checked, 514, "the answers replayed");
        // The shield: "nnnnn mm nnnnnn" given 100 is 90 x 83 (94 x 83 with the arrow).
        assert_eq!(command_link_ideal(&units("nnnnn mm nnnnnn"), &[], command_link_padding(true, true), 100, &title_width, &note_width), (90, 83));
        assert_eq!(command_link_padding(false, false), 14, "no arrow (a task dialog's TDF_USE_COMMAND_LINKS_NO_ICON)");
    }

    /// #959: a button with an image (BM_SETIMAGE, or BCM_SETIMAGELIST's
    /// list) and with the shield, as Windows measured them
    /// (`taskdlg.c`, run 50481261240, the "ideal image" lines; round
    /// 959, run 50496667160, the "shield" lines): the image beside the
    /// label (and 6 round it in a push button), above or below it, or
    /// alone; a check box's BM_SETIMAGE image only with BS_ICON or
    /// BS_BITMAP; the shield 16 pixels more in a push or split button.
    #[test]
    fn a_buttons_ideal_size_counts_its_image_and_shield() {
        let ctx = ApiContext::default();
        if dejavu(&ctx).is_none() {
            return;
        }
        ctx.shared.borrow_mut().uxtheme.themed = true;
        let icon = |size: i32| {
            let image = crate::win32::icon::IconImage { width: size, height: size, pixels: vec![None; (size * size) as usize] };
            let handle = 0x0050_1000 + size as u32;
            ctx.shared.borrow_mut().gui.icons.insert(handle, crate::win32::icon::Icon { large: image.clone(), small: image });
            handle
        };
        let button = |style: u32, title: &str, extras: crate::win32::ButtonExtras| {
            let hwnd = 0x900 + ctx.shared.borrow().gui.windows.len() as u32 * 4;
            let font = font_handle(&ctx, "DejaVu Sans", -16);
            let mut window = crate::win32::GuestWindow { hwnd, class: "Button".into(), style: WS_CHILD | style, title: title.into(), font, width: 50, height: 20, ..Default::default() };
            window.control.button = extras;
            ctx.shared.borrow_mut().gui.windows.push(window);
            hwnd
        };
        let mut checked = 0;
        for line in include_str!("testdata/button-ideal-windows.txt").lines() {
            // "ideal image list: push, images 16 x 16, margins 1 2 3 4, align 2, with a label 150 wide: set 1, returned 1, 158x49; ..."
            // "ideal image: check box BS_ICON, icon 16, with a label 150 wide: returned 1, 202x32; ..."
            let (list, rest) = match (line.strip_prefix("ideal image list: "), line.strip_prefix("ideal image: ")) {
                (Some(rest), _) => (true, rest),
                (None, Some(rest)) => (false, rest),
                _ => continue,
            };
            let fields: Vec<&str> = rest.split(", ").collect();
            let label = if rest.contains("with a label") { "nnnnn mm nnnnnn" } else { "" };
            let kind = fields[0];
            let mut style = if kind.starts_with("push") { 0 } else { 3 };
            if kind.ends_with("BS_ICON") {
                style |= BS_ICON;
            } else if kind.ends_with("BS_BITMAP") {
                style |= BS_BITMAP;
            }
            let size = rest.split("returned 1, ").nth(1).and_then(|s| s.split(';').next()).and_then(|s| s.split_once('x')).map(|(w, h)| (w.parse::<i32>().unwrap(), h.parse::<i32>().unwrap())).unwrap();
            let mut extras = crate::win32::ButtonExtras::default();
            if list {
                let numbers = |field: &str, key: &str| -> Vec<i32> { field.trim_start_matches(key).split([' ', 'x']).filter_map(|n| n.parse().ok()).collect() };
                let images = numbers(fields[1], "images ");
                let margins = numbers(fields[2], "margins ");
                let align = numbers(fields[3], "align ")[0] as u32;
                extras.list = Some(crate::win32::ButtonImageList { list: 1, size: (images[0], images[1]), margins: [margins[0], margins[1], margins[2], margins[3]], align });
            } else if fields[1].contains("bitmap") || fields[1] == "no image" {
                // (A bitmap's lines: `ideal_with_image` below.)
                if fields[1] == "no image" {
                    assert_eq!(button_ideal_size(&ctx, button(style, label, extras)), Some(size), "{line}");
                    checked += 1;
                }
                continue;
            } else {
                // LoadIcon's icons, whatever size asked: 32 x 32.
                extras.image = (IMAGE_ICON, icon(32));
            }
            assert_eq!(button_ideal_size(&ctx, button(style, label, extras)), Some(size), "{line}");
            checked += 1;
        }
        assert_eq!(checked, 50, "the lines replayed");
        // A bitmap 24 x 18: a push button 182 x 27, a BS_BITMAP check box 194 x 21.
        assert_eq!(ideal_with_image((158, 27), (24, 18), [0; 4], 0, true), (182, 27));
        assert_eq!(ideal_with_image((170, 21), (24, 18), [0; 4], 0, false), (194, 21));
        // The shield.
        let shielded = crate::win32::ButtonExtras { shield: true, ..Default::default() };
        for (style, size) in [(0x0, (174, 27)), (0xC, (206, 27)), (0x3, (170, 21)), (0x3 | 0x1000, (46, 27))] {
            let title = if style & 0x1000 != 0 { "nn" } else { "nnnnn mm nnnnnn" };
            assert_eq!(button_ideal_size(&ctx, button(style, title, shielded.clone())), Some(size), "style {style:#x}");
        }
        assert_eq!(button_ideal_size_given(&ctx, button(BS_MULTILINE, "nnnnn mm nnnnnn", shielded.clone()), (100, 0)), Some((114, 46)), "after the label is broken");
        assert_eq!(button_ideal_size(&ctx, button(0, "", shielded)), Some((50, 20)), "no label: the button's size");
    }

    /// #959: BM_SETIMAGE, BCM_SETNOTE, BCM_GETNOTE and BCM_SETSHIELD
    /// answer as Windows' (`taskdlg.c` round 959, run 50496667160).
    #[test]
    fn a_buttons_image_note_and_shield_messages_answer_as_windows() {
        let ctx = ApiContext::default();
        let mut memory = Sparse::default();
        let make = |style: u32| {
            let hwnd = 0x900 + ctx.shared.borrow().gui.windows.len() as u32 * 4;
            ctx.shared.borrow_mut().gui.windows.push(crate::win32::GuestWindow { hwnd, class: "Button".into(), style: WS_CHILD | style, width: 50, height: 20, ..Default::default() });
            hwnd
        };
        let push = make(0);
        // BM_SETIMAGE answers the image before; BM_GETIMAGE the image, whatever the type asked.
        assert_eq!(button_proc(&ctx, &mut memory, push, BM_SETIMAGE, IMAGE_ICON, 0x11), 0);
        assert_eq!(button_proc(&ctx, &mut memory, push, BM_SETIMAGE, IMAGE_ICON, 0x22), 0x11);
        assert_eq!(button_proc(&ctx, &mut memory, push, BM_GETIMAGE, 0, 0), 0x22);
        assert_eq!(button_proc(&ctx, &mut memory, push, BM_SETIMAGE, 0, 0x33), 0x22);
        assert_eq!(button_proc(&ctx, &mut memory, push, BM_GETIMAGE, IMAGE_ICON, 0), 0x33);
        assert_eq!(button_proc(&ctx, &mut memory, push, BM_SETIMAGE, 7, 0x44), 0, "another type");
        assert_eq!(button_proc(&ctx, &mut memory, push, BM_GETIMAGE, 0, 0), 0x33);
        // The shield: the state before.
        assert_eq!(button_proc(&ctx, &mut memory, push, BCM_SETSHIELD, 0, 1), 0);
        assert_ne!(button_proc(&ctx, &mut memory, push, BCM_SETSHIELD, 0, 1), 0);
        let check = make(3);
        assert_eq!(button_proc(&ctx, &mut memory, check, BCM_SETSHIELD, 0, 1), 0);
        assert_eq!(button_proc(&ctx, &mut memory, check, BCM_SETSHIELD, 0, 1), 0, "a check box has none");
        // A note: a command link's only.
        let note: Vec<u8> = "A note under it\0".encode_utf16().flat_map(|u| u.to_le_bytes()).collect();
        let _ = memory.write_bytes(0x5000, &note);
        assert_eq!(button_proc(&ctx, &mut memory, push, BCM_SETNOTE, 0, 0x5000), 0);
        assert_eq!(ctx.shared.borrow().last_error, 50);
        let link = make(0xE);
        let get = |memory: &mut Sparse, size: u32| {
            let _ = memory.write_u32(0x6000, size);
            let _ = memory.write_bytes(0x7000, &[b'#'; 80]);
            ctx.shared.borrow_mut().last_error = 0;
            let answer = button_proc(&ctx, memory, link, BCM_GETNOTE, 0x6000, 0x7000);
            let units: Vec<u16> = memory.read_bytes(0x7000, 80).unwrap().chunks(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
            let text = String::from_utf16_lossy(&units[..units.iter().position(|u| *u == 0).unwrap_or(0)]);
            (answer, memory.read_u32(0x6000).unwrap(), ctx.shared.borrow().last_error, text)
        };
        assert_eq!(get(&mut memory, 40).0, 0);
        assert_eq!(get(&mut memory, 40).2, 87, "no note");
        assert_eq!(button_proc(&ctx, &mut memory, link, BCM_SETNOTE, 0, 0x5000), 1);
        assert_eq!(button_proc(&ctx, &mut memory, link, BCM_GETNOTELENGTH, 0, 0), 15);
        assert_eq!(get(&mut memory, 1), (0, 16, 122, String::new()));
        assert_eq!(get(&mut memory, 5), (0, 16, 122, "A no".into()));
        assert_eq!(get(&mut memory, 15), (0, 16, 122, "A note under i".into()));
        assert_eq!(get(&mut memory, 16), (1, 16, 0, "A note under it".into()));
        assert_eq!(get(&mut memory, 40), (1, 40, 0, "A note under it".into()));
        assert_eq!(button_proc(&ctx, &mut memory, link, BCM_SETNOTE, 0, 0), 1);
        assert_eq!(button_proc(&ctx, &mut memory, link, BCM_GETNOTELENGTH, 0, 0), 0);
        // BCM_SETIMAGELIST keeps the list, margins and alignment (64-bit layout).
        let _ = memory.write_u32(0x8000, 0xABC);
        let x64 = memory.ptr_size() == 8;
        let at = if x64 { 0x8008 } else { 0x8004 };
        for (i, v) in [1u32, 2, 3, 4, 2].iter().enumerate() {
            let _ = memory.write_u32(at + 4 * i as u32, *v);
        }
        assert_eq!(button_proc(&ctx, &mut memory, push, BCM_SETIMAGELIST, 0, 0x8000), 1);
        let kept = ctx.shared.borrow().gui.window(push).unwrap().control.button.list.unwrap();
        assert_eq!((kept.list, kept.margins, kept.align), (0xABC, [1, 2, 3, 4], 2));
        assert_eq!(button_proc(&ctx, &mut memory, push, BCM_GETIMAGELIST, 0, 0x9000), 1);
        assert_eq!(memory.read_u32(0x9000), Some(0xABC));
        assert_eq!(memory.read_u32(at - 0x8000 + 0x9000 + 16), Some(2));
    }

    /// #959: a command link's title and note break as DrawText's
    /// DT_WORDBREAK without DT_EDITCONTROL: a word too wide whole on a
    /// line of its own, the text's last word cut to the letters that fit.
    #[test]
    fn word_wrapped_extent_keeps_a_wide_word_whole_and_cuts_the_last() {
        let width = |t: &[u16]| segoe_width(t, 9, 14, 4);
        let units = |s: &str| s.encode_utf16().collect::<Vec<u16>>();
        assert_eq!(word_wrapped_extent(&width, &units("nnnnn mm nnnnnn"), 46), (45, 3), "nnnnnn cut to five letters");
        assert_eq!(word_wrapped_extent(&width, &units("nnnnn mm nnnnnn"), 44), (45, 3), "nnnnn whole");
        assert_eq!(word_wrapped_extent(&width, &units("nnnnn mm nnnnnn"), 50), (49, 3), "the blank after nnnnn");
        assert_eq!(word_wrapped_extent(&width, &units("nnnnnnnnnnnnnnnnnnnnnnnn"), 20), (18, 1));
        assert_eq!(word_wrapped_extent(&width, &units("nnnnnnnnnnnnnnnnnnnnnnnn"), 16), (216, 1), "not two letters: whole");
        assert_eq!(word_wrapped_extent(&width, &units("nnnnn mm"), 500), (77, 1));
    }

    #[test]
    fn bcm_getidealsize_fits_a_button_to_its_label() {
        let ctx = ApiContext::default();
        let mut memory = Sparse::default();
        if dejavu(&ctx).is_none() {
            return;
        }
        let button = |style: u32, title: &str, height: i32| {
            let hwnd = 0x900 + ctx.shared.borrow().gui.windows.len() as u32 * 4;
            let font = font_handle(&ctx, "DejaVu Sans", height);
            ctx.shared.borrow_mut().gui.windows.push(crate::win32::GuestWindow { hwnd, class: "Button".into(), style: WS_CHILD | style, title: title.into(), font, width: 50, height: 20, ..Default::default() });
            hwnd
        };
        const PLAIN: &str = "nnnnn mm nnnnnn";
        ctx.shared.borrow_mut().uxtheme.themed = true;
        // (style, at 16 pixels, at 24.)
        for (style, small, big) in [
            (0x0, (158, 27), (237, 36)),
            (0x1, (158, 27), (237, 36)),
            (0x3, (170, 21), (251, 30)),
            (0x2, (170, 21), (251, 30)),
            (0x9, (170, 21), (251, 30)),
            (0x3 | 0x1000, (176, 27), (257, 36)),
            (0x6, (50, 20), (50, 20)),
            (0x7, (50, 20), (50, 20)),
        ] {
            assert_eq!(button_ideal_size(&ctx, button(style, PLAIN, -16)), Some(small), "style {style:#x}");
            assert_eq!(button_ideal_size(&ctx, button(style, PLAIN, -24)), Some(big), "style {style:#x} at 24");
            assert_eq!(button_ideal_size(&ctx, button(style, "", -16)), Some((50, 20)), "style {style:#x} without a label");
        }
        // (The kerned label, where Uniscribe shapes the line: COMCTL's
        // `bcm_getidealsize_measures_a_kerned_label_as_dt_calcrect`.)
        assert_eq!(button_ideal_size(&ctx, button(0, "&nnnnn mm nnnnnn", -16)), Some((158, 27)), "the mnemonic's mark is not measured");
        // The message: the SIZE written, 1; version 5: nothing, 0.
        let push = button(0, PLAIN, -16);
        let size = 0x7_8000;
        memory.write_u32(size, 60);
        memory.write_u32(size + 4, 0);
        assert_eq!(button_proc(&ctx, &mut memory, push, BCM_GETIDEALSIZE, 0, size), 1);
        assert_eq!((memory.read_u32(size), memory.read_u32(size + 4)), (Some(158), Some(27)));
        assert_eq!(button_proc(&ctx, &mut memory, push, BCM_GETIDEALSIZE, 0, 0), 0, "no SIZE");
        ctx.shared.borrow_mut().uxtheme.themed = false;
        memory.write_u32(size, 60);
        memory.write_u32(size + 4, 0);
        assert_eq!(button_proc(&ctx, &mut memory, push, BCM_GETIDEALSIZE, 0, size), 0, "version 5");
        assert_eq!((memory.read_u32(size), memory.read_u32(size + 4)), (Some(60), Some(0)));
    }

    /// #908: every answer Windows' button gave BCM_GETIDEALSIZE in
    /// `scripts/windows-oracle/taskdlg.c` (run 50481261240, the "ideal"
    /// lines of testdata/button-ideal-windows.txt), replayed: push
    /// buttons, check boxes, radio buttons, push-like ones and split
    /// buttons, with and without BS_MULTILINE, six labels, thirty widths
    /// given, heights given, and two fonts. (The lines of buttons with
    /// images and of command links: the tests of #959 below.)
    #[test]
    fn bcm_getidealsize_answers_what_windows_measured() {
        let ctx = ApiContext::default();
        if dejavu(&ctx).is_none() {
            return;
        }
        ctx.shared.borrow_mut().uxtheme.themed = true;
        let button = |style: u32, title: &str, height: i32, size: (i32, i32)| {
            let hwnd = 0x900 + ctx.shared.borrow().gui.windows.len() as u32 * 4;
            let font = font_handle(&ctx, "DejaVu Sans", height);
            ctx.shared.borrow_mut().gui.windows.push(crate::win32::GuestWindow { hwnd, class: "Button".into(), style: WS_CHILD | style, title: title.into(), font, width: size.0, height: size.1, ..Default::default() });
            hwnd
        };
        let style_of = |kind: &str| -> Option<u32> {
            let (kind, multiline) = match kind.strip_suffix(" multiline") {
                Some(kind) => (kind, BS_MULTILINE),
                None => (kind, 0),
            };
            Some(multiline
                | match kind {
                    "push" => 0x0,
                    "default push" => 0x1,
                    "check box" => 0x3,
                    "radio" => 0x9,
                    "push-like check" => 0x3 | 0x1000,
                    "split" => 0xC,
                    "default split" => 0xD,
                    "3-state" => 0x6,
                    "group" => 0x7,
                    _ => return None,
                })
        };
        // "60:58x84" or "60,500:58x84(1)": the SIZE given and the answer.
        let answer = |token: &str| -> Option<((i32, i32), (i32, i32))> {
            let (given, size) = token.split_once(':')?;
            let size = size.split('(').next()?;
            let (w, h) = size.split_once('x')?;
            let given = match given.split_once(',') {
                Some((cx, cy)) => (cx.parse().ok()?, cy.parse().ok()?),
                None => (given.parse().ok()?, 0),
            };
            Some((given, (w.parse().ok()?, h.parse().ok()?)))
        };
        let mut checked = 0;
        for line in include_str!("testdata/button-ideal-windows.txt").lines() {
            let Some(rest) = line.strip_prefix("ideal ") else { continue };
            let (head, answers) = match rest.split_once("\":") {
                Some((head, answers)) => (format!("{head}\""), answers),
                None => match rest.split_once(':') {
                    Some((head, answers)) => (head.to_string(), answers),
                    None => continue,
                },
            };
            // "more KIND, N pixels" or "KIND "LABEL"".
            let (kind, label, height) = if let Some(more) = head.strip_prefix("more ") {
                let Some((kind, pixels)) = more.split_once(", ") else { continue };
                (kind.to_string(), "nnnnn mm nnnnnn".to_string(), if pixels.starts_with("24") { -24 } else { -16 })
            } else {
                let Some((kind, label)) = head.split_once(" \"") else { continue };
                (kind.to_string(), label.trim_end_matches('"').replace("\\n", "\n"), -16)
            };
            let Some(style) = style_of(&kind) else { continue };
            let mut parts = answers.split(';');
            let hwnd = button(style, &label, height, (50, 20));
            for token in parts.next().unwrap_or("").split_whitespace() {
                let Some((given, size)) = answer(token) else { continue };
                assert_eq!(button_ideal_size_given(&ctx, hwnd, given), Some(size), "{kind} \"{label}\" at {height}, given {given:?}");
                checked += 1;
            }
            // "cy 500 given: 60:WxH 0:WxH" and "the button 300 x 90: 0:WxH 60:WxH".
            for (part, cy, own) in [(parts.next(), 500, (50, 20)), (parts.next(), 0, (300, 90))] {
                let Some(part) = part.filter(|p| p.contains("cy 500 given") || p.contains("the button 300 x 90")) else { continue };
                let hwnd = button(style, &label, height, own);
                for token in part.rsplit(": ").next().unwrap_or("").split_whitespace() {
                    let Some(((cx, _), size)) = answer(token) else { continue };
                    assert_eq!(button_ideal_size_given(&ctx, hwnd, (cx, cy)), Some(size), "{kind} \"{label}\", given {cx} x {cy}, the button {own:?}");
                    checked += 1;
                }
            }
        }
        assert_eq!(checked, 2012, "the answers replayed");
    }

    /// #908: the lines a label is broken into, as Windows' DrawText
    /// measures them (`wrapped_extent`), every character 10 wide but
    /// "m" 15 and a blank 5 (DejaVu Sans 16's "n", "m" and blank).
    #[test]
    fn a_label_is_broken_into_lines_as_drawtext_breaks_it() {
        let width = |piece: &[u16]| piece.iter().map(|&u| if u == u16::from(b'm') { 15 } else if u == u16::from(b' ') { 5 } else { 10 }).sum::<i32>();
        let units: Vec<u16> = "nnnnn mm nnnnnn".encode_utf16().collect();
        let broken = |room: i32| wrapped_extent(&width, &units, room);
        assert_eq!(broken(i32::MAX), (150, 1));
        assert_eq!(broken(149), (90, 2), "the blank after the first line's last word counts");
        assert_eq!(broken(87), (85, 2), "unless it does not fit");
        assert_eq!(broken(62), (60, 3));
        assert_eq!(broken(48), (45, 4), "what is left of a word cut goes on with the next: nnnn, n mm, nnnn, nn");
        assert_eq!(broken(32), (30, 5));
        assert_eq!(broken(1), (15, 13), "a character a line at least");
        let two: Vec<u16> = "one\r\ntwo".encode_utf16().collect();
        assert_eq!(wrapped_extent(&width, &two, i32::MAX), (30, 2), "a line feed ends a line");
    }

    fn dejavu(ctx: &ApiContext) -> Option<(u32, crate::win32::ttfont::Font)> {
        let handle = font_handle(ctx, "DejaVu Sans", -16);
        let font = crate::win32::ttfont::handle_font(&ctx.shared.borrow(), handle)?;
        if font.face.win_family != "DejaVu Sans" {
            eprintln!("skipping: DejaVu Sans is not in the fonts folder");
            return None;
        }
        Some((handle, font))
    }

    /// #844: where Windows' edit starts its text down its client area
    /// (EM_GETRECT's top, the caret's y), in the System font, 16 high:
    /// Server 2022 and 2025, run 50324295889.
    #[test]
    fn an_edits_text_starts_at_the_top_a_pixel_down_inside_a_border_with_room() {
        let edit = |style: u32, ex_style: u32| crate::win32::GuestWindow { style, ex_style, ..Default::default() };
        // (A WS_BORDER edit dropped the style and draws the line in its
        // client area: #862.)
        let (edge, mut border) = (edit(0, 0x200), edit(0, 0));
        border.control.border = true;
        // WS_EX_CLIENTEDGE: client areas 20 and 36 high, then 14, 17, 18.
        assert_eq!(edit_text_top(&edge, 20, 16), 1);
        assert_eq!(edit_text_top(&edge, 36, 16), 1, "not centred in a tall field");
        assert_eq!(edit_text_top(&edge, 14, 16), 0);
        assert_eq!(edit_text_top(&edge, 17, 16), 0);
        assert_eq!(edit_text_top(&edge, 18, 16), 1);
        // WS_BORDER 24, 20, 19 and 17 high (its client area includes the
        // border): 2, 2, 0 and 0 (#862: run 50366315121).
        assert_eq!(edit_text_top(&border, 24, 16), 2);
        assert_eq!(edit_text_top(&border, 20, 16), 2);
        assert_eq!(edit_text_top(&border, 19, 16), 0);
        assert_eq!(edit_text_top(&border, 17, 16), 0);
        // With WS_EX_CLIENTEDGE too the border is the window's: 1.
        let mut both = edit(0x0080_0000, 0x200);
        assert_eq!(edit_text_top(&both, 18, 16), 1);
        both.control.border = true;
        assert_eq!((edit_inset(&both), edit_inset(&border), edit_inset(&edge), edit_inset(&edit(0, 0x0002_0000))), (1, 2, 1, 0), "the client edge first; WS_EX_STATICEDGE none");
        // No border.
        assert_eq!(edit_text_top(&edit(0, 0), 24, 16), 0);
        // Multiline alike: 1 inside the edge, 0 with no border.
        assert_eq!(edit_text_top(&edit(0x4, 0x200), 56, 16), 1);
        assert_eq!(edit_text_top(&edit(0x4, 0), 60, 16), 0);
    }

    /// #481: an edit control given a TrueType font with WM_SETFONT places
    /// its characters (EM_POSFROMCHAR), finds them (EM_CHARFROMPOS) and
    /// spaces its lines by that font's advances and cell, as
    /// GetTextExtentPoint32 measures them, inside the margins the font
    /// gives it (half its average character width either side).
    #[test]
    fn an_edit_in_a_truetype_font_places_characters_by_its_advances() {
        let ctx = ApiContext::default();
        let mut memory = Sparse::default();
        let Some((handle, font)) = dejavu(&ctx) else { return };
        let hwnd = edit_with_font(&ctx, &mut memory, 0x4, 300, 200, handle, b"Wil\r\nmm");
        no_border(&ctx, hwnd);
        let send = |memory: &mut Sparse, msg: u32, wparam: u32, lparam: u32| edit_proc(&ctx, memory, hwnd, msg, wparam, lparam);
        // DejaVu Sans at 16 pixels, as Windows hints it (#888): W 17,
        // i 3, l 3, m 15; a-z A-Z average 10.
        let advance = |c: char| font.char_advance(c as u32);
        assert_eq!((advance('W'), advance('i'), advance('l'), advance('m')), (17, 3, 3, 15));
        let average = ((b'a'..=b'z').chain(b'A'..=b'Z').map(|b| advance(b as char)).sum::<i32>() + 26) / 52;
        let margin = average / 2;
        assert_eq!(send(&mut memory, 0x00D4, 0, 0), make_long(margin, margin), "EM_GETMARGINS");
        let pos = |memory: &mut Sparse, index: u32| {
            let at = send(memory, 0x00D6, index, 0);
            (at as u16 as i16 as i32, (at >> 16) as u16 as i16 as i32)
        };
        let height = font.text_metrics().height;
        assert_eq!(height, 19);
        // (At the top of an edit with no border, #844.)
        assert_eq!(pos(&mut memory, 0), (margin, 0));
        assert_eq!(pos(&mut memory, 1), (margin + 17, 0));
        assert_eq!(pos(&mut memory, 2), (margin + 20, 0));
        // The second line, a cell lower; past the text: -1.
        assert_eq!(pos(&mut memory, 5), (margin, height));
        assert_eq!(pos(&mut memory, 6), (margin + 15, height));
        assert_eq!(send(&mut memory, 0x00D6, 7, 0), u32::MAX);
        // EM_CHARFROMPOS: the nearest character's boundary and its line.
        let hit = |memory: &mut Sparse, x: i32, y: i32| send(memory, 0x00D7, 0, make_long(x, y));
        assert_eq!(hit(&mut memory, margin + 7, 5), make_long(0, 0), "the left half of W");
        assert_eq!(hit(&mut memory, margin + 9, 5), make_long(1, 0), "its right half");
        assert_eq!(hit(&mut memory, margin + 17, 5), make_long(1, 0));
        assert_eq!(hit(&mut memory, margin + 19, 5), make_long(2, 0));
        assert_eq!(hit(&mut memory, margin + 22, 1 + height + 2), make_long(6, 1));
        assert_eq!(hit(&mut memory, margin + 25, 1 + height + 2), make_long(7, 1));
        assert_eq!(hit(&mut memory, 290, 1 + height + 2), make_long(7, 1), "past the end of the line");
        // The caret after a click goes where EM_CHARFROMPOS says.
        assert_eq!(edit_hit(&ctx, hwnd, margin + 19, 5), 2);
    }

    /// #481: a multiline edit wraps its lines where the TrueType font's
    /// words stop fitting between its margins, not where the bitmap
    /// face's would.
    #[test]
    fn an_edit_in_a_truetype_font_wraps_by_its_advances() {
        let ctx = ApiContext::default();
        let mut memory = Sparse::default();
        let Some((handle, font)) = dejavu(&ctx) else { return };
        let text = b"mmm mmm mmm mmm";
        let word = font.ansi_width(b"mmm");
        let margin = edit_font(&ctx.shared.borrow(), &crate::win32::GuestWindow { font: handle, ..Default::default() }).average / 2;
        // Room for two words and a space, not three.
        let width = 2 * margin + 2 * word + font.char_advance(' ' as u32) + 4;
        let hwnd = edit_with_font(&ctx, &mut memory, 0x4, width, 200, handle, text);
        let lines = |ctx: &ApiContext| window_edit_lines(&ctx.shared.borrow(), ctx.shared.borrow().gui.window(hwnd).unwrap());
        assert_eq!(lines(&ctx), [(0, 7), (8, 15)]);
        assert_eq!(edit_proc(&ctx, &mut memory, hwnd, 0x00BA, 0, 0), 2, "EM_GETLINECOUNT");
        // Scrolling: the lines a page shows are as many cells as fit.
        let tall = edit_with_font(&ctx, &mut memory, 0x4, 300, 3 * font.text_metrics().height + 5, handle, b"1\r\n2\r\n3\r\n4\r\n5\r\n6");
        if let Some(w) = ctx.shared.borrow_mut().gui.window_mut(tall) {
            w.control.caret = 12;
        }
        edit_scroll_to_caret(&ctx, tall);
        assert_eq!(ctx.shared.borrow().gui.window(tall).unwrap().control.scroll_line, 2, "line 5 at the bottom of three");
    }

    /// The formatting rectangle (EM_GETRECT) of an edit 150 wide in the
    /// System font, 16 high, by its border, and where its characters 0
    /// and 3 of "abcdef" are, as Windows' (#862: Server 2022 and 2025,
    /// run 50366315121).
    #[test]
    fn an_edits_formatting_rectangle_is_inside_its_border() {
        let ctx = ApiContext::default();
        let mut memory = Sparse::default();
        // (style, ex style, its own WS_BORDER line, window height) and
        // Windows' EM_GETRECT and x of characters 0 and 3.
        let cases: [((u32, u32, bool, i32), [i32; 4], (i32, i32)); 9] = [
            ((0x80, 0, false, 24), [0, 0, 150, 16], (0, 23)),
            ((0x4, 0, false, 60), [0, 0, 150, 48], (0, 23)),
            ((0x80, 0, true, 24), [2, 2, 148, 18], (2, 25)),
            ((0x80, 0, true, 20), [2, 2, 148, 18], (2, 25)),
            ((0x80, 0, true, 19), [2, 0, 148, 16], (2, 25)),
            ((0x80, 0, true, 17), [2, 0, 148, 16], (2, 25)),
            ((0x4, 0, true, 60), [2, 2, 148, 50], (2, 25)),
            // WS_EX_CLIENTEDGE, made 154 x 24: a client area 150 x 20.
            ((0x80, 0x200, false, 24), [1, 1, 149, 17], (1, 24)),
            // WS_EX_STATICEDGE, made 152 x 24: 150 x 22.
            ((0x80, 0x0002_0000, false, 24), [0, 0, 150, 16], (0, 23)),
        ];
        for (index, ((style, ex_style, border, height), rect, (first, fourth))) in cases.into_iter().enumerate() {
            let hwnd = 0x400 + 4 * index as u32;
            let edge = match ex_style {
                0x200 => 4,
                0 => 0,
                _ => 2,
            };
            let mut window = crate::win32::GuestWindow { hwnd, class: "Edit".into(), style, ex_style, width: 150 + edge, height, ..Default::default() };
            window.control.border = border;
            ctx.shared.borrow_mut().gui.windows.push(window);
            assert_eq!(client_size(ctx.shared.borrow().gui.window(hwnd).unwrap()).0, 150, "case {index}");
            let _ = memory.write_bytes(0x3000, b"abcdef\0");
            edit_proc(&ctx, &mut memory, hwnd, WM_SETTEXT, 0, 0x3000);
            edit_proc(&ctx, &mut memory, hwnd, 0x00B2, 0, 0x5000);
            let bytes = memory.read_bytes(0x5000, 16).unwrap();
            let got: Vec<i32> = bytes.chunks(4).map(|c| i32::from_le_bytes([c[0], c[1], c[2], c[3]])).collect();
            assert_eq!(got, rect, "case {index}");
            let x = |memory: &mut Sparse, at: u32| edit_proc(&ctx, memory, hwnd, 0x00D6, at, 0) as u16 as i16 as i32;
            assert_eq!((x(&mut memory, 0), x(&mut memory, 3)), (first, fourth), "case {index}");
            assert_eq!(edit_proc(&ctx, &mut memory, hwnd, 0x00D4, 0, 0), 0, "case {index}: no margins");
        }
    }

    /// #862 (Windows Server 2022 and 2025, run 50367855888): a TrueType
    /// font's margins are its least side bearings (when negative), half
    /// the average character width at most; a raster font gives none; a
    /// control narrower than the margins and two average characters
    /// keeps what it has (#986).
    #[test]
    fn a_truetype_fonts_margins_are_its_side_bearings_up_to_half_a_character() {
        let ctx = ApiContext::default();
        let system = || EditFont::of(&ctx.shared.borrow(), 0);
        assert_eq!(font_margins(&system(), None, (5, 9)), None, "a raster font");
        let font = |average: i32, bearings: (i32, i32)| EditFont { truetype: true, average, bearings, ..system() };
        // Arial -16, -12, -24, -40; Courier New -13, -24; Consolas -13;
        // Verdana -11; Georgia -16; Microsoft Sans Serif -11.
        for (average, bearings, margins) in [
            (9, (-11, -11), (4, 4)),
            (7, (-8, -8), (3, 3)),
            (14, (-16, -17), (7, 7)),
            (23, (-27, -28), (11, 11)),
            (8, (-2, -1), (2, 1)),
            (14, (-3, -2), (3, 2)),
            (7, (-6, -3), (3, 3)),
            (7, (-6, -4), (3, 3)),
            (9, (-3, -3), (3, 3)),
            (6, (0, 0), (0, 0)),
        ] {
            assert_eq!(font_margins(&font(average, bearings), None, (0, 0)), Some(margins), "average {average}, bearings {bearings:?}");
        }
        // Arial -16 (average 9): 26 between the borders is room for 4
        // and 4, 25 is not (#986).
        let arial = font(9, (-11, -11));
        assert_eq!(font_margins(&arial, Some(26), (0, 0)), Some((4, 4)));
        assert_eq!(font_margins(&arial, Some(25), (0, 0)), Some((0, 0)), "too narrow: the margins it had");
        assert_eq!(font_margins(&arial, Some(25), (4, 4)), Some((4, 4)));
        assert_eq!(font_margins(&arial, Some(-1), (0, 0)), Some((0, 0)));
    }

    /// #986 (run 50504227192, `testdata/margin987-windows.txt`): Windows'
    /// edits 2 to 90 wide with no border, WS_BORDER and WS_EX_CLIENTEDGE,
    /// nine fonts at six sizes, given the font by WM_SETFONT, then
    /// EC_USEFONTINFO, and EC_USEFONTINFO after being shrunk: the margins
    /// `font_margins` gives each from the font's measured metrics (its
    /// least side bearings, the width of a-z and A-Z) and the room
    /// between the borders, against EM_GETMARGINS at every width.
    #[test]
    fn a_narrow_edit_keeps_its_fonts_margins_as_on_windows() {
        let ctx = ApiContext::default();
        let mut fonts = std::collections::HashMap::new();
        let (mut checked, mut failures) = (0, Vec::new());
        let pair = |text: &str| -> (i32, i32) {
            let (a, b) = text.split_once(',').unwrap();
            (a.parse().unwrap(), b.parse().unwrap())
        };
        for line in include_str!("testdata/margin987-windows.txt").lines() {
            let words: Vec<&str> = line.split('"').collect();
            if line.starts_with("font ") {
                // font "FACE" SIZE "GOT" tm H AVG PF cwi LSB RSB quoted Q
                // apos A star S letters L margins L,R
                let fields: Vec<&str> = words[4].split_whitespace().collect();
                let field = |name: &str| fields[fields.iter().position(|f| *f == name).unwrap() + 1];
                let bearings = (field("cwi").parse().unwrap(), fields[fields.iter().position(|f| *f == "cwi").unwrap() + 2].parse().unwrap());
                let letters: i32 = field("letters").parse().unwrap();
                let font = EditFont { truetype: true, average: (letters + 26) / 52, bearings, ..EditFont::of(&ctx.shared.borrow(), 0) };
                let size: i32 = words[2].trim().parse().unwrap();
                checked += 1;
                if font_margins(&font, None, (0, 0)) != Some(pair(field("margins"))) {
                    failures.push(format!("{line}\n    OTW: {:?}", font_margins(&font, None, (0, 0))));
                }
                fonts.insert((words[1].to_string(), size), font);
                continue;
            }
            let Some((way, kind)) = words[0].split_once(' ') else { continue };
            if !matches!(way, "set" | "use" | "shrunk") {
                continue;
            }
            let inset = match kind.trim() {
                "plain" => 0,
                "border" => 2,
                _ => 1,
            };
            let mut numbers = words[2].split_whitespace();
            let size: i32 = numbers.next().unwrap().parse().unwrap();
            let font = &fonts[&(words[1].to_string(), size)];
            let own = font_margins(font, None, (0, 0)).unwrap();
            let rest: Vec<&str> = numbers.skip(1).collect();
            for cell in rest.chunks(2) {
                // W: C,L,R,ML,MR
                let width = cell[0].trim_end_matches(':');
                let values: Vec<i32> = cell[1].split(',').map(|v| v.parse().unwrap()).collect();
                let room = (values[0] > 0).then(|| values[0] - 2 * inset);
                // Shrunk, it had the font's margins; made at that width,
                // none.
                let current = if way == "shrunk" { own } else { (0, 0) };
                checked += 1;
                let got = font_margins(font, room, current);
                if got != Some((values[3], values[4])) {
                    failures.push(format!("{way} {kind} {} {size} width {width}: Windows {:?}, OTW {got:?}", words[1], (values[3], values[4])));
                }
            }
        }
        assert!(failures.is_empty(), "{} of {checked} differ:\n{}", failures.len(), failures.iter().take(40).cloned().collect::<Vec<_>>().join("\n"));
        assert_eq!(checked, 54 + 54 * 9 * 89);
    }

    /// #1000 (run 50504227192, `testdata/margin987-windows.txt`): EM_GETRECT's
    /// left and right of Windows' single-line edits 2 to 90 wide with no
    /// border, WS_BORDER and WS_EX_CLIENTEDGE in nine fonts at six sizes,
    /// made at that width or made 300 wide and shrunk to it, given each
    /// row's client area and margins: all 43254 places, the 1661 where
    /// the margins do not fit the client area (the client area inside
    /// the inset) or it is empty (the width it had, or 80) among them.
    #[test]
    fn a_narrow_edits_formatting_rectangle_is_windows() {
        let ctx = ApiContext::default();
        let mut memory = Sparse::default();
        let (mut checked, mut failures) = (0, Vec::new());
        let mut hwnd = 0x400;
        for line in include_str!("testdata/margin987-windows.txt").lines() {
            let words: Vec<&str> = line.split('"').collect();
            let Some((way, kind)) = words[0].split_once(' ') else { continue };
            if !matches!(way, "set" | "use" | "shrunk") {
                continue;
            }
            let (ex_style, border, edges) = match kind.trim() {
                "plain" => (0, false, 0),
                "border" => (0, true, 0),
                _ => (0x200, false, 4),
            };
            let numbers: Vec<&str> = words[2].split_whitespace().collect();
            for cell in numbers[2..].chunks(2) {
                // W: C,L,R,ML,MR
                let v: Vec<i32> = cell[1].split(',').map(|v| v.parse().unwrap()).collect();
                hwnd += 4;
                let made = if way == "shrunk" { 300 } else { v[0] + edges };
                let mut window = crate::win32::GuestWindow { hwnd, class: "Edit".into(), style: 0x80, ex_style, width: made, height: 26, ..Default::default() };
                window.control.border = border;
                ctx.shared.borrow_mut().gui.windows.push(window);
                let size = |memory: &mut Sparse, width: i32| {
                    ctx.shared.borrow_mut().gui.window_mut(hwnd).unwrap().width = width;
                    let client = client_size(ctx.shared.borrow().gui.window(hwnd).unwrap()).0;
                    edit_proc(&ctx, memory, hwnd, user::WM_SIZE, 0, make_long(client, 20));
                };
                size(&mut memory, made);
                ctx.shared.borrow_mut().gui.window_mut(hwnd).unwrap().control.margins = Some((v[3], v[4]));
                size(&mut memory, v[0] + edges);
                assert_eq!(client_size(ctx.shared.borrow().gui.window(hwnd).unwrap()).0, v[0], "{line}");
                edit_proc(&ctx, &mut memory, hwnd, 0x00B2, 0, 0x5000);
                let bytes = memory.read_bytes(0x5000, 16).unwrap();
                let got = (i32::from_le_bytes(bytes[0..4].try_into().unwrap()), i32::from_le_bytes(bytes[8..12].try_into().unwrap()));
                checked += 1;
                if got != (v[1], v[2]) {
                    failures.push(format!("{way} {kind} {} {} {}: Windows {:?}, OTW {got:?}", words[1], numbers[0], cell[0], (v[1], v[2])));
                }
                ctx.shared.borrow_mut().gui.windows.pop();
            }
        }
        assert!(failures.is_empty(), "{} of {checked} differ:\n{}", failures.len(), failures.iter().take(40).cloned().collect::<Vec<_>>().join("\n"));
        assert_eq!(checked, 54 * 9 * 89);
    }

    /// #862 (run 50366315121): EM_SETMARGINS in the System font: one side
    /// alone; EC_USEFONTINFO gives a raster font's, none; WM_SETFONT of a
    /// raster font leaves the margins as they are.
    #[test]
    fn a_raster_fonts_edit_has_the_margins_it_is_given() {
        let ctx = ApiContext::default();
        let mut memory = Sparse::default();
        let hwnd = edit_with_font(&ctx, &mut memory, 0x80, 146, 20, 0, b"abcdef");
        let state = |memory: &mut Sparse| {
            edit_proc(&ctx, memory, hwnd, 0x00B2, 0, 0x5000);
            let bytes = memory.read_bytes(0x5000, 16).unwrap();
            let rect: Vec<i32> = bytes.chunks(4).map(|c| i32::from_le_bytes([c[0], c[1], c[2], c[3]])).collect();
            let margins = edit_proc(&ctx, memory, hwnd, 0x00D4, 0, 0);
            ((margins & 0xFFFF, margins >> 16), (rect[0], rect[1], rect[2], rect[3]))
        };
        assert_eq!(state(&mut memory), ((0, 0), (1, 1, 145, 17)));
        edit_proc(&ctx, &mut memory, hwnd, 0x00D3, 1, make_long(5, 9));
        assert_eq!(state(&mut memory), ((5, 0), (6, 1, 145, 17)));
        edit_proc(&ctx, &mut memory, hwnd, 0x00D3, 3, make_long(0xFFFF, 0xFFFF));
        assert_eq!(state(&mut memory), ((0, 0), (1, 1, 145, 17)));
        edit_proc(&ctx, &mut memory, hwnd, 0x00D3, 3, make_long(5, 9));
        assert_eq!(state(&mut memory), ((5, 9), (6, 1, 136, 17)));
        edit_proc(&ctx, &mut memory, hwnd, 0x00D3, 2, make_long(7, 3));
        assert_eq!(state(&mut memory), ((5, 3), (6, 1, 142, 17)));
        let raster = font_handle(&ctx, "MS Sans Serif", -11);
        edit_proc(&ctx, &mut memory, hwnd, WM_SETFONT, raster, 0);
        assert_eq!(state(&mut memory).0, (5, 3), "a raster font leaves them");
    }

    /// #862 (run 50366315121): a right-to-left reading edit's line is
    /// laid out as a right-to-left paragraph. Windows, the System font,
    /// WS_EX_CLIENTEDGE | WS_EX_RTLREADING, "abcde.": the full stop is
    /// at the line's left, 1..5, and the letters after it, so
    /// EM_POSFROMCHAR 0..5 says 5, 13, 21, 28, 36, 44 and
    /// EM_CHARFROMPOS 6 at x 0, 5 at 4, 0 at 6, 1 at 9, 2 at 17, 3 at
    /// 25, 4 at 32, 5 at 40 and 0 at 45. "(abc)" shows ")abc(" (Arial:
    /// its characters at 41, 36, 19, 28, 36 from x 5): character 0 at
    /// the line's right end, 1 and 4 a bracket's width left of it.
    #[test]
    fn an_rtl_reading_edit_orders_its_line_as_a_right_to_left_paragraph() {
        let ctx = ApiContext::default();
        let mut memory = Sparse::default();
        let rtl_edit = |memory: &mut Sparse, text: &[u8]| {
            let hwnd = edit_with_font(&ctx, memory, 0x80, 146, 20, 0, text);
            ctx.shared.borrow_mut().gui.window_mut(hwnd).unwrap().ex_style |= 0x2000;
            hwnd
        };
        let x = |memory: &mut Sparse, hwnd: u32, at: u32| edit_proc(&ctx, memory, hwnd, 0x00D6, at, 0) as u16 as i16 as i32;
        let hit = |memory: &mut Sparse, hwnd: u32, x: i32| edit_proc(&ctx, memory, hwnd, 0x00D7, 0, make_long(x, 8)) & 0xFFFF;
        let stop = rtl_edit(&mut memory, b"abcde.");
        assert_eq!((0..6).map(|at| x(&mut memory, stop, at)).collect::<Vec<_>>(), [5, 13, 21, 28, 36, 44]);
        assert_eq!([0, 4, 6, 9, 17, 25, 32, 40, 45].map(|at| hit(&mut memory, stop, at)), [6, 5, 0, 1, 2, 3, 4, 5, 0]);
        // (The full stop has the pixels after 1 up to 5: Windows turns
        // to 5 at 4 and to 0 at 6.)
        assert_eq!([1, 3, 5, 44].map(|at| hit(&mut memory, stop, at)), [6, 6, 5, 5]);
        let font = EditFont::of(&ctx.shared.borrow(), 0);
        let (bracket, letters) = (font.advance(b'('), font.width(b"abc"));
        let brackets = rtl_edit(&mut memory, b"(abc)");
        let end = 1 + 2 * bracket + letters;
        assert_eq!((0..5).map(|at| x(&mut memory, brackets, at)).collect::<Vec<_>>(), [end, end - bracket, 1 + bracket + font.advance(b'a'), 1 + bracket + font.width(b"ab"), end - bracket]);
        // (The pixel between "c" and the bracket after it is c's end, 4,
        // as Windows' 36; the line's right edge is the bracket's, 0.)
        assert_eq!((hit(&mut memory, brackets, 0), hit(&mut memory, brackets, end), hit(&mut memory, brackets, end - bracket), hit(&mut memory, brackets, end - bracket + 1), hit(&mut memory, brackets, bracket)), (5, 0, 4, 1, 4));
        // A line break's characters are at their line's end, the left:
        // Windows' "ab.\r\ncd!" has 3 and 4 at x 5 of the first line.
        let lines = rtl_edit(&mut memory, b"");
        ctx.shared.borrow_mut().gui.window_mut(lines).unwrap().style |= 0x4;
        let _ = memory.write_bytes(0x3000, b"ab.\r\ncd!\0");
        edit_proc(&ctx, &mut memory, lines, WM_SETTEXT, 0, 0x3000);
        let place = |memory: &mut Sparse, at: u32| {
            let at = edit_proc(&ctx, memory, lines, 0x00D6, at, 0);
            (at as u16 as i16 as i32, (at >> 16) as u16 as i16 as i32)
        };
        let stop_width = font.advance(b'.');
        assert_eq!([0, 2, 3, 4].map(|at| place(&mut memory, at)), [(1 + stop_width, 1), (1 + stop_width + font.width(b"ab"), 1), (1, 1), (1, 1)]);
        assert_eq!(place(&mut memory, 5), (1 + font.advance(b'!'), 1 + font.height));
        // Numbers before letters swap: "12 abc" shows "abc 12".
        let numbers = rtl_edit(&mut memory, b"12 abc");
        assert_eq!(x(&mut memory, numbers, 0), 1 + letters + font.advance(b' '));
        assert_eq!(x(&mut memory, numbers, 4), 1 + font.advance(b'a'));
        // Letters and what is between them stay: "ab, cd".
        let plain = rtl_edit(&mut memory, b"ab, cd");
        assert_eq!((0..6).map(|at| x(&mut memory, plain, at)).collect::<Vec<_>>(), (0..6).map(|at| 1 + font.width(&b"ab, cd"[..at])).collect::<Vec<_>>());
    }

    /// #481: EM_SETMARGINS sets either margin or both (EC_USEFONTINFO:
    /// the font's); a raster font (MS Sans Serif) or none keeps OTW's
    /// bitmap face and its pixel either side.
    #[test]
    fn edit_margins_and_raster_fonts_keep_the_bitmap_face() {
        let ctx = ApiContext::default();
        let mut memory = Sparse::default();
        let raster = font_handle(&ctx, "MS Sans Serif", -11);
        let hwnd = edit_with_font(&ctx, &mut memory, 0, 200, 21, raster, b"Wil");
        let face = ctx.shared.borrow().gdi.font(raster).face();
        let font = EditFont::of(&ctx.shared.borrow(), raster);
        assert!(!font.truetype);
        assert_eq!((font.width(b"Wil"), font.height), (face.text_width(b"Wil"), face.height));
        // (No margins of its own: the pixel is the client edge's, #862.)
        assert_eq!(edit_proc(&ctx, &mut memory, hwnd, 0x00D4, 0, 0), make_long(0, 0));
        let x = |memory: &mut Sparse| edit_proc(&ctx, memory, hwnd, 0x00D6, 2, 0) as u16 as i32;
        assert_eq!(x(&mut memory), 1 + face.text_width(b"Wi"));
        // EC_LEFTMARGIN alone.
        edit_proc(&ctx, &mut memory, hwnd, 0x00D3, 1, make_long(6, 9));
        assert_eq!(edit_proc(&ctx, &mut memory, hwnd, 0x00D4, 0, 0), make_long(6, 0));
        assert_eq!(x(&mut memory), 1 + 6 + face.text_width(b"Wi"));
        edit_proc(&ctx, &mut memory, hwnd, 0x00D3, 3, make_long(4, 9));
        assert_eq!(edit_proc(&ctx, &mut memory, hwnd, 0x00D4, 0, 0), make_long(4, 9));
        // EM_GETRECT: inside the margins.
        edit_proc(&ctx, &mut memory, hwnd, 0x00B2, 0, 0x5000);
        let rect = memory.read_bytes(0x5000, 16).unwrap();
        let rect: Vec<i32> = rect.chunks(4).map(|c| i32::from_le_bytes([c[0], c[1], c[2], c[3]])).collect();
        assert_eq!((rect[0], rect[2]), (1 + 4, 200 - 1 - 9));
        if let Some((handle, font)) = dejavu(&ctx) {
            // EC_USEFONTINFO for both: the font's margins (which
            // WM_SETFONT gave it too).
            edit_proc(&ctx, &mut memory, hwnd, WM_SETFONT, handle, 0);
            let edit_font = EditFont::of(&ctx.shared.borrow(), handle);
            let sides = font_margins(&edit_font, None, (0, 0)).unwrap();
            assert_eq!(edit_proc(&ctx, &mut memory, hwnd, 0x00D4, 0, 0), make_long(sides.0, sides.1));
            edit_proc(&ctx, &mut memory, hwnd, 0x00D3, 3, make_long(0, 0));
            edit_proc(&ctx, &mut memory, hwnd, 0x00D3, 3, make_long(0xFFFF, 0xFFFF));
            assert_eq!(edit_proc(&ctx, &mut memory, hwnd, 0x00D4, 0, 0), make_long(sides.0, sides.1));
            assert_eq!(x(&mut memory), 1 + sides.0 + font.ansi_width(b"Wi"));
            // EC_USEFONTINFO as wParam: both flags, lParam's widths.
            edit_proc(&ctx, &mut memory, hwnd, 0x00D3, 0xFFFF, 0);
            assert_eq!(edit_proc(&ctx, &mut memory, hwnd, 0x00D4, 0, 0), make_long(0, 0));
        }
        // No font: the System font, a bitmap face too (#549).
        assert!(!EditFont::of(&ctx.shared.borrow(), 0).truetype);
    }

    /// #696: an edit in a bitmap face (Windows 95 Notepad's System font)
    /// holding a character its code page lacks (Polish typed under the
    /// Polish layout) measures and draws it in the TrueType font standing
    /// in for the face, not as '?'.
    #[test]
    fn a_bitmap_face_edit_draws_what_its_code_page_lacks_in_truetype() {
        let ctx = ApiContext::default();
        let mut memory = Sparse::default();
        let font = EditFont::of(&ctx.shared.borrow(), 0);
        assert!(!font.truetype);
        let Some(stand_in) = font.font.clone() else {
            eprintln!("skipping: no TrueType font in the fonts folder");
            return;
        };
        assert!(font.lacks(0x0105), "a with ogonek is not in Windows-1252");
        assert!(!font.lacks(u16::from(b'a')) && !font.lacks(u16::from(b'?')) && !font.lacks(0x20AC));
        assert_eq!(font.unit_advance(&[0x0105], 0), stand_in.char_advance(0x0105));
        let paint = |memory: &mut Sparse, units: &[u16]| {
            let hwnd = edit_with_font(&ctx, memory, 0x4, 60, 30, 0, b"x");
            edit_set_text(&ctx, hwnd, units.to_vec());
            let target = ctx.shared.borrow_mut().gdi.insert(GdiObject::Bitmap(gdi::Bitmap { surface: gfx::Surface::new(60, 30, 24), dib: None }));
            let call = |memory: &mut Sparse, name: &str, args: &[u32]| gdi::dispatch(&ctx, memory, &crate::kernel::pe::ImportName::ByName(name.into()), args).unwrap().value;
            let hdc = call(memory, "CreateCompatibleDC", &[0]);
            call(memory, "SelectObject", &[hdc, target]);
            edit_paint(&ctx, memory, hwnd, hdc);
            let shared = ctx.shared.borrow();
            let s = shared.gdi.bitmap_surface(target).unwrap();
            (0..30).flat_map(|y| (0..60).map(move |x| (x, y))).map(|(x, y)| s.get(x, y).unwrap()).collect::<Vec<_>>()
        };
        let ogonek = paint(&mut memory, &[0x0105]);
        let question = paint(&mut memory, &[u16::from(b'?')]);
        let background = ogonek[ogonek.len() - 1];
        assert!(ogonek.iter().any(|&p| p != background), "the a with ogonek is drawn");
        assert_ne!(ogonek, question, "the a with ogonek is not drawn as '?'");
    }

    /// #811: an edit in a bitmap face on a mirrored DC (a mirrored
    /// window's) draws its line where ExtTextOut draws it: the
    /// unmirrored picture moved to the mirrored place, its selected "a"
    /// still before "b", not run off its right edge.
    #[test]
    fn a_mirrored_edit_draws_its_line_at_the_mirrored_place_in_order() {
        let ctx = ApiContext::default();
        let mut memory = Sparse::default();
        let (w, h) = (60, 20);
        let paint = |memory: &mut Sparse, layout: u32| {
            let hwnd = edit_with_font(&ctx, memory, 0, w, h, 0, b"ab");
            ctx.shared.borrow_mut().gui.focus_hwnd = hwnd;
            if let Some(window) = ctx.shared.borrow_mut().gui.window_mut(hwnd) {
                window.control.anchor = 0;
                window.control.caret = 1;
            }
            let target = ctx.shared.borrow_mut().gdi.insert(GdiObject::Bitmap(gdi::Bitmap { surface: gfx::Surface::new(w, h, 24), dib: None }));
            let call = |memory: &mut Sparse, name: &str, args: &[u32]| gdi::dispatch(&ctx, memory, &crate::kernel::pe::ImportName::ByName(name.into()), args).unwrap().value;
            let hdc = call(memory, "CreateCompatibleDC", &[0]);
            call(memory, "SelectObject", &[hdc, target]);
            call(memory, "SetLayout", &[hdc, layout]);
            edit_paint(&ctx, memory, hwnd, hdc);
            let shared = ctx.shared.borrow();
            let s = shared.gdi.bitmap_surface(target).unwrap();
            (0..h).map(|y| (0..w).map(|x| s.get(x, y).unwrap()).collect::<Vec<_>>()).collect::<Vec<_>>()
        };
        let plain = paint(&mut memory, 0);
        let mirrored = paint(&mut memory, 1);
        let background = plain[h as usize - 1][w as usize - 1];
        let columns = |picture: &[Vec<gfx::Rgb>]| -> Vec<i32> { (0..w).filter(|&x| picture.iter().any(|row| row[x as usize] != background)).collect() };
        let (ink, mirrored_ink) = (columns(&plain), columns(&mirrored));
        let (first, last) = (ink[0], *ink.last().unwrap());
        assert!(last < w / 2, "unmirrored at the left: {ink:?}");
        // The run [m, m + width) is the device's [w - m - width, w - m).
        let margin = first;
        let shift = mirrored_ink[0] - first;
        assert!(mirrored_ink[0] > w / 2, "mirrored at the right: {mirrored_ink:?}");
        assert_eq!(*mirrored_ink.last().unwrap(), last + shift);
        for (y, row) in plain.iter().enumerate() {
            for x in first..=last {
                assert_eq!(row[x as usize], mirrored[y][(x + shift) as usize], "the same picture moved ({x}, {y}), margin {margin}");
            }
        }
    }

    /// #481: an edit control in a TrueType font draws its text with that
    /// face where it measures it: the ink of "W" spans its advance after
    /// the margin, and the caret stands at the end of the text.
    #[test]
    fn an_edit_in_a_truetype_font_draws_where_it_measures() {
        let ctx = ApiContext::default();
        let mut memory = Sparse::default();
        let Some((handle, font)) = dejavu(&ctx) else { return };
        let hwnd = edit_with_font(&ctx, &mut memory, 0x4, 80, 30, handle, b"W");
        no_border(&ctx, hwnd);
        ctx.shared.borrow_mut().gui.focus_hwnd = hwnd;
        if let Some(w) = ctx.shared.borrow_mut().gui.window_mut(hwnd) {
            w.control.caret = 1;
            w.control.anchor = 1;
        }
        let target = ctx.shared.borrow_mut().gdi.insert(GdiObject::Bitmap(gdi::Bitmap { surface: gfx::Surface::new(80, 30, 24), dib: None }));
        let call = |memory: &mut Sparse, name: &str, args: &[u32]| gdi::dispatch(&ctx, memory, &crate::kernel::pe::ImportName::ByName(name.into()), args).unwrap().value;
        let hdc = call(&mut memory, "CreateCompatibleDC", &[0]);
        call(&mut memory, "SelectObject", &[hdc, target]);
        edit_paint(&ctx, &mut memory, hwnd, hdc);
        let shared = ctx.shared.borrow();
        let s = shared.gdi.bitmap_surface(target).unwrap();
        let background = s.get(79, 29).unwrap();
        let margin = EditFont::of(&shared, handle).average / 2;
        let advance = font.char_advance('W' as u32);
        let inked: Vec<i32> = (0..80).filter(|&x| (0..30).any(|y| s.get(x, y) != Some(background))).collect();
        let caret = margin + advance;
        let ink: Vec<i32> = inked.iter().copied().filter(|&x| x != caret).collect();
        assert!(ink.first().is_some_and(|&x| x >= margin - 1), "{ink:?} starts at the margin {margin}");
        assert!(ink.last().is_some_and(|&x| x < margin + advance), "{ink:?} ends within W's advance {advance}");
        assert!(ink.last().unwrap() - ink.first().unwrap() >= advance - 3, "W is TrueType wide: {ink:?}");
        // The caret, a line of the font's cell after the W: the system
        // caret, which the desktop draws (#630), none drawn here.
        let column = (0..30).filter(|&y| s.get(caret, y) == Some(0)).count() as i32;
        assert_eq!(column, 0, "no caret of its own");
        drop(shared);
        edit_place_caret(&ctx, hwnd);
        let (owner, x, _, width, height, shown) = ctx.shared.borrow().gui.caret;
        assert_eq!((owner, x, width, height, shown), (hwnd, caret, 1, font.text_metrics().height, true));
    }

    /// Win95 Notepad hands a whole loaded file to its edit control
    /// (EM_SETHANDLE); WM_SETTEXT and EM_REPLACESEL take long text as well.
    #[test]
    fn edit_controls_take_text_longer_than_a_page() {
        let ctx = ApiContext::default();
        let mut memory = Sparse::default();
        let hwnd = 0x200;
        ctx.shared.borrow_mut().gui.windows.push(crate::win32::GuestWindow {
            hwnd,
            class: "Edit".into(),
            style: 0x0000_0004, // ES_MULTILINE
            width: 400,
            height: 300,
            ..Default::default()
        });
        let length = |ctx: &ApiContext| ctx.shared.borrow().gui.window(hwnd).map(|w| w.text.len()).unwrap();
        let text = vec![b'x'; 10452];
        let _ = memory.write_bytes(0x0080_2010, &[&text[..], b"\0"].concat());
        edit_proc(&ctx, &mut memory, hwnd, 0x00BC, 0x0080_2010, 0); // EM_SETHANDLE
        assert_eq!(length(&ctx), 10452);
        edit_proc(&ctx, &mut memory, hwnd, WM_SETTEXT, 0, 0x0080_2010);
        assert_eq!(length(&ctx), 10452);
        edit_proc(&ctx, &mut memory, hwnd, 0x00C2, 0, 0x0080_2010); // EM_REPLACESEL
        assert!(length(&ctx) >= 10452);
    }

    /// #661: EM_SETHANDLE's buffer is an HLOCAL, often LMEM_MOVEABLE (its
    /// text where the handle says); EM_GETHANDLE gives a moveable one,
    /// its text read with LocalLock.
    #[test]
    fn an_edit_controls_buffer_is_a_moveable_local_block() {
        let ctx = ApiContext::default();
        let mut memory = Sparse::default();
        let hwnd = 0x200;
        ctx.shared.borrow_mut().gui.windows.push(crate::win32::GuestWindow {
            hwnd,
            class: "Edit".into(),
            style: 0x0000_0004, // ES_MULTILINE
            width: 400,
            height: 300,
            ..Default::default()
        });
        let local = crate::win32::kernel32::global_alloc(&ctx, &mut memory, false, 0x2, 16);
        let (data, _) = ctx.shared.borrow().heap.global_data(local).unwrap();
        let _ = memory.write_bytes(data, b"from a handle\0");
        edit_proc(&ctx, &mut memory, hwnd, 0x00BC, local, 0); // EM_SETHANDLE
        assert_eq!(ctx.shared.borrow().gui.window(hwnd).unwrap().text, b"from a handle".to_vec());
        let got = edit_proc(&ctx, &mut memory, hwnd, 0x00BD, 0, 0); // EM_GETHANDLE
        let heap = ctx.shared.borrow().heap.same();
        assert!(heap.moveable(got).is_some(), "LMEM_MOVEABLE");
        let (text, _) = heap.global_data(got).unwrap();
        assert_eq!(crate::kernel::memory::read_long_cstr(&mut memory, text), b"from a handle".to_vec());
    }

    /// #482: msiexec's progress window: put up with its text, a detail
    /// line and a bar it keeps up to date, and Cancel ends it.
    #[test]
    fn a_progress_window_shows_how_far_it_is_and_can_be_cancelled() {
        struct Screen(Sparse);
        impl GuestMemory for Screen {
            fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
                self.0.read_bytes(va, len)
            }
            fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
                self.0.write_bytes(va, bytes)
            }
            fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
                self.0.write_u32(va, value)
            }
            fn has_host(&self) -> bool {
                true
            }
        }
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().gui.screen = (1024, 768);
        assert!(ProgressWindow::open(&ctx, &mut Sparse::default(), "App", "Installing").is_none(), "no window without a screen");
        // The window as `open` makes it (its controls' procedures are the
        // process's, which a unit test has not got).
        let (dialog, detail, bar) = (0x500, 0x501, 0x502);
        {
            let gui = &mut ctx.shared.borrow_mut().gui;
            let window = |hwnd: u32, parent: u32, class: &str| crate::win32::GuestWindow { hwnd, parent, class: class.into(), visible: true, width: 360, height: 18, extra: vec![0; 16], ..Default::default() };
            gui.windows.push(crate::win32::GuestWindow { props: vec![("otw_msgbox".into(), 1)], ..window(dialog, 0, "#32770") });
            gui.windows.push(window(detail, dialog, "Static"));
            gui.windows.push(window(bar, dialog, "msctls_progress32"));
        }
        let mut memory = Screen(Sparse::default());
        progress_proc(&ctx, &mut memory, bar, 0x0406, 0, 1000);
        let window = ProgressWindow { dialog, detail, bar };
        let title = |hwnd: u32| ctx.shared.borrow().gui.window(hwnd).map(|w| w.title.clone()).unwrap_or_default();
        assert!(!window.update(&ctx, &mut memory, "Copying new files: soffice.exe", 250));
        assert_eq!(title(detail), "Copying new files: soffice.exe");
        assert_eq!(progress_proc(&ctx, &mut memory, bar, 0x0408, 0, 0), 250); // PBM_GETPOS
        assert!(!window.update(&ctx, &mut memory, "Copying new files: Łódź — mergedlo.dll", 5000));
        assert_eq!(progress_proc(&ctx, &mut memory, bar, 0x0408, 0, 0), 1000, "no further than done");
        assert_eq!(title(detail), "Copying new files: Łódź — mergedlo.dll", "a Polish name whole (#714)");
        // Cancel: its button ends it with IDCANCEL, as a message box's do.
        end_dialog(&ctx, dialog, 2);
        assert!(window.cancelled(&ctx));
        assert!(window.update(&ctx, &mut memory, "", 1000));
    }

    #[test]
    fn progress_bars_keep_range_and_position() {
        let ctx = ApiContext::default();
        let mut memory = Sparse::default();
        let hwnd = 0x300;
        ctx.shared.borrow_mut().gui.windows.push(crate::win32::GuestWindow {
            hwnd,
            class: "msctls_progress32".into(),
            width: 200,
            height: 16,
            extra: vec![0; 16],
            ..Default::default()
        });
        let mut send = |msg: u32, wparam: u32, lparam: u32| progress_proc(&ctx, &mut memory, hwnd, msg, wparam, lparam);
        assert_eq!(send(0x0408, 0, 0), 0); // PBM_GETPOS: a new bar is at 0
        assert_eq!(send(0x0406, 0, 1000), 100 << 16); // PBM_SETRANGE32: the old range 0..100, packed
        assert_eq!(send(0x0402, 250, 0), 0); // PBM_SETPOS
        assert_eq!(send(0x0403, 50, 0), 250); // PBM_DELTAPOS
        assert_eq!(send(0x0408, 0, 0), 300);
        send(0x0404, 400, 0); // PBM_SETSTEP
        send(0x0405, 0, 0); // PBM_STEPIT
        assert_eq!(send(0x0408, 0, 0), 700);
        send(0x0402, 5000, 0); // beyond the range: clamped
        assert_eq!(send(0x0408, 0, 0), 1000);
        assert_eq!(send(0x0407, 0, 0), 1000); // PBM_GETRANGE: the maximum
        assert_eq!(send(0x0407, 1, 0), 0); // and the minimum
    }

    /// #488: a themed program's progress bar is the theme's PP_BAR with
    /// PP_FILL inside its content margins (1 each side), as long as the
    /// position says, in the colour of its PBM_SETSTATE state (normal,
    /// error, paused); PBS_VERTICAL's PP_BARVERT fills from the bottom.
    /// PBM_SETSTATE answers the state before. Unthemed: the classic
    /// blocks in COLOR_HIGHLIGHT in a sunken bar.
    #[test]
    fn a_themed_progress_bar_draws_the_themes_bar_and_fill_in_its_state() {
        use crate::win32::uxtheme::look::{self, Class};
        let make = |themed: bool, style: u32, (width, height): (i32, i32)| {
            let ctx = ApiContext::default();
            ctx.shared.borrow_mut().uxtheme.themed = themed;
            ctx.shared.borrow_mut().gui.windows.push(crate::win32::GuestWindow { hwnd: 0x300, class: "msctls_progress32".into(), style, width, height, visible: true, extra: vec![0; 16], ..Default::default() });
            ctx
        };
        let at = |ctx: &ApiContext, x: i32, y: i32| ctx.shared.borrow().gdi.surfaces[&0x300].get(x, y).unwrap() & 0xFF_FFFF;
        let mut memory = Sparse::default();
        let ctx = make(true, 0, (200, 16));
        progress_proc(&ctx, &mut memory, 0x300, 0x0402, 50, 0); // PBM_SETPOS: half
        progress_proc(&ctx, &mut memory, 0x300, WM_PAINT, 0, 0);
        let bar = look::look(Class::Progress, 1, 1).unwrap();
        assert_eq!(at(&ctx, 0, 8), bar.border.unwrap(), "the bar's outline");
        assert_eq!(at(&ctx, 150, 8), bar.fill.unwrap(), "the track");
        assert_eq!(at(&ctx, 1, 8), look::look(Class::Progress, 5, 1).unwrap().fill.unwrap(), "the fill inside the outline");
        assert_eq!(at(&ctx, 98, 8), look::look(Class::Progress, 5, 1).unwrap().fill.unwrap(), "half of the 198 inside");
        assert_eq!(at(&ctx, 100, 8), bar.fill.unwrap());
        assert_eq!(progress_proc(&ctx, &mut memory, 0x300, 0x0411, 0, 0), 1, "PBST_NORMAL");
        assert_eq!(progress_proc(&ctx, &mut memory, 0x300, 0x0410, 2, 0), 1, "PBM_SETSTATE error: the state before");
        assert_eq!(progress_proc(&ctx, &mut memory, 0x300, 0x0411, 0, 0), 2);
        progress_proc(&ctx, &mut memory, 0x300, WM_PAINT, 0, 0);
        assert_eq!(at(&ctx, 50, 8), look::PROGRESS_ERROR, "an error's fill");
        progress_proc(&ctx, &mut memory, 0x300, 0x0410, 3, 0);
        progress_proc(&ctx, &mut memory, 0x300, WM_PAINT, 0, 0);
        assert_eq!(at(&ctx, 50, 8), look::PROGRESS_PAUSED, "paused");
        assert_eq!(progress_proc(&ctx, &mut memory, 0x300, 0x0410, 7, 0), 3, "no such state: kept");
        assert_eq!(progress_proc(&ctx, &mut memory, 0x300, 0x0411, 0, 0), 3);
        // Vertical: from the bottom.
        let ctx = make(true, PBS_VERTICAL, (16, 102));
        progress_proc(&ctx, &mut memory, 0x300, 0x0402, 50, 0);
        progress_proc(&ctx, &mut memory, 0x300, WM_PAINT, 0, 0);
        let fill = look::look(Class::Progress, 6, 1).unwrap().fill.unwrap();
        assert_eq!((at(&ctx, 8, 100), at(&ctx, 8, 52), at(&ctx, 8, 49)), (fill, fill, look::look(Class::Progress, 2, 1).unwrap().fill.unwrap()));
        assert_eq!(progress_fill(Rect::new(1, 1, 199, 15), false, (0, 100, 150)), Rect::new(1, 1, 199, 15), "no further than full");
        // Unthemed: blocks in the highlight colour in a sunken bar.
        let ctx = make(false, 0, (200, 16));
        progress_proc(&ctx, &mut memory, 0x300, 0x0402, 50, 0);
        progress_proc(&ctx, &mut memory, 0x300, WM_PAINT, 0, 0);
        assert_eq!((at(&ctx, 0, 8), at(&ctx, 3, 8), at(&ctx, 150, 8)), (0x7A7A7A, sys_color(13), sys_color(15)));
    }

    /// #488: a themed program's combo box draws the theme's frame
    /// (CP_BORDER: the accent while focused) and drop-down button
    /// (CP_DROPDOWNBUTTONRIGHT, pressed while its list is down); a
    /// drop-down list's field is the CP_READONLY face. Unthemed: the
    /// classic sunken field and raised button, in the same places.
    #[test]
    fn a_themed_combo_box_draws_the_themes_frame_and_button() {
        use crate::win32::uxtheme::look::{self, Class};
        assert_eq!(combo_theme_states(false, false, false), (1, 1, 1));
        assert_eq!(combo_theme_states(false, true, true), (3, 3, 3));
        assert_eq!(combo_theme_states(true, true, true), (4, 4, 4));
        let paint_with = |themed: bool, kind: u32, dropped: bool| {
            let ctx = ApiContext::default();
            ctx.shared.borrow_mut().uxtheme.themed = themed;
            let mut memory = Sparse::default();
            let mut window = crate::win32::GuestWindow { hwnd: 0x300, class: "ComboBox".into(), style: kind, width: 150, height: 21, visible: true, ..Default::default() };
            window.control.dropped = dropped;
            ctx.shared.borrow_mut().gui.windows.push(window);
            let hdc = crate::win32::user::dispatch(&ctx, &mut memory, &crate::kernel::pe::ImportName::ByName("GetDC".into()), &[0x300], 0).unwrap().value;
            combo_paint(&ctx, &mut memory, 0x300, hdc);
            let surface = ctx.shared.borrow().gdi.surfaces[&0x300].clone();
            surface
        };
        let at = |s: &crate::win32::gfx::Surface, x: i32, y: i32| s.get(x, y).unwrap() & 0xFF_FFFF;
        let button_x = 150 - 1 - crate::win32::user::SCROLL_SIZE + 3;
        let s = paint_with(true, 2, false);
        assert_eq!(at(&s, 0, 10), look::look(Class::ComboBox, 4, 1).unwrap().border.unwrap(), "CP_BORDER's outline");
        assert_eq!(at(&s, 10, 3), look::FIELD, "the field");
        assert_eq!(at(&s, button_x, 3), at(&s, 10, 3), "a normal drop-down button: flat on the field");
        let s = paint_with(true, 2, true);
        assert_eq!(at(&s, button_x, 3), look::look(Class::ComboBox, 6, 3).unwrap().fill.unwrap(), "pressed while dropped");
        let s = paint_with(true, 3, false);
        assert_eq!(at(&s, 10, 3), look::look(Class::ComboBox, 5, 1).unwrap().fill.unwrap(), "a drop-down list's face");
        let s = paint_with(false, 2, false);
        assert_eq!((at(&s, 0, 10), at(&s, button_x - 4, 10)), (0x7A7A7A, sys_color(16)), "unthemed: sunken field, the button's outline");
    }

    #[test]
    fn extended_combo_boxes_take_items_and_text() {
        let ctx = ApiContext::default();
        let mut memory = Sparse::default();
        let hwnd = 0x100;
        ctx.shared.borrow_mut().gui.windows.push(crate::win32::GuestWindow {
            hwnd,
            class: "ComboBoxEx32".into(),
            style: 0x0000_0042, // CBS_DROPDOWN | CBS_AUTOHSCROLL
            width: 200,
            height: 21,
            ..Default::default()
        });
        assert!(is_combo_class("comboboxex32"));
        assert_eq!(combo_ex_proc(&ctx, &mut memory, hwnd, 0x0406, 0, 0), hwnd, "CBEM_GETCOMBOCONTROL");
        // CBEM_GETEDITCONTROL: its edit (#861).
        let edit = combo_ex_proc(&ctx, &mut memory, hwnd, 0x0407, 0, 0);
        assert_eq!(ctx.shared.borrow().gui.window(edit).map(|w| (w.class.clone(), w.parent, w.id)), Some(("Edit".into(), hwnd, 1001)));
        // CBEM_INSERTITEMW with a COMBOBOXEXITEM (32-bit layout).
        let (item, text) = (0x2_1000, 0x2_1100);
        let units: Vec<u8> = "C:\\".encode_utf16().chain([0]).flat_map(|u| u.to_le_bytes()).collect();
        memory.write_bytes(text, &units);
        for (offset, value) in [(0, CBEIF_TEXT), (4, u32::MAX), (8, text)] {
            memory.write_u32(item + offset, value);
        }
        assert_eq!(combo_ex_proc(&ctx, &mut memory, hwnd, 0x040B, 0, item), 0);
        assert_eq!(combo_ex_proc(&ctx, &mut memory, hwnd, 0x0146, 0, 0), 1); // CB_GETCOUNT
        // CBEM_GETITEMW of item 0 into a buffer.
        let buffer = 0x2_1200;
        for (offset, value) in [(0, CBEIF_TEXT), (4, 0), (8, buffer), (12, 16)] {
            memory.write_u32(item + offset, value);
        }
        assert_eq!(combo_ex_proc(&ctx, &mut memory, hwnd, 0x040D, 0, item), 1);
        assert_eq!(crate::win32::unicode::read_wstr(&mut memory, buffer), "C:\\".encode_utf16().collect::<Vec<_>>());
        // The edit field's text.
        memory.write_bytes(0x2_1300, b"C:\\Program Files\\\0");
        combo_ex_proc(&ctx, &mut memory, hwnd, WM_SETTEXT, 0, 0x2_1300);
        assert_eq!(ctx.shared.borrow().gui.window(edit).unwrap().text, b"C:\\Program Files\\");
        assert_eq!(combo_text(&ctx, hwnd), b"C:\\Program Files\\");
    }

    #[test]
    fn bitmap_statics_show_the_image_they_are_given() {
        let ctx = ApiContext::default();
        let mut memory = Sparse::default();
        let hwnd = 0x400;
        ctx.shared.borrow_mut().gui.windows.push(crate::win32::GuestWindow {
            hwnd,
            class: "Static".into(),
            style: 0x5000_000E, // WS_CHILD | WS_VISIBLE | SS_BITMAP
            width: 4,
            height: 3,
            ..Default::default()
        });
        let mut picture = gfx::Surface::new(2, 2, 24);
        for (x, y, color) in [(0, 0, 0xFF0000), (1, 0, 0x00FF00), (0, 1, 0x0000FF), (1, 1, 0xFFFFFF)] {
            picture.put(x, y, color);
        }
        let bitmap = ctx
            .shared
            .borrow_mut()
            .gdi
            .insert(gdi::GdiObject::Bitmap(gdi::Bitmap { surface: picture, dib: None }));
        assert_eq!(static_proc(&ctx, &mut memory, hwnd, STM_SETIMAGE, 0, bitmap), 0);
        assert_eq!(static_proc(&ctx, &mut memory, hwnd, STM_GETIMAGE, 0, 0), bitmap);
        assert_eq!(static_proc(&ctx, &mut memory, hwnd, STM_SETIMAGE, 2, 0x1234), 0); // cursors: not kept
        assert_eq!(static_proc(&ctx, &mut memory, hwnd, STM_GETIMAGE, 0, 0), bitmap);

        // Painted into a 4x3 memory bitmap that starts black.
        let target = ctx
            .shared
            .borrow_mut()
            .gdi
            .insert(gdi::GdiObject::Bitmap(gdi::Bitmap { surface: gfx::Surface::new(4, 3, 24), dib: None }));
        let call = |memory: &mut Sparse, name: &str, args: &[u32]| {
            gdi::dispatch(&ctx, memory, &crate::kernel::pe::ImportName::ByName(name.into()), args).unwrap().value
        };
        let hdc = call(&mut memory, "CreateCompatibleDC", &[0]);
        call(&mut memory, "SelectObject", &[hdc, target]);
        let window = ctx.shared.borrow().gui.window(hwnd).cloned().unwrap();
        paint_static_bitmap(&ctx, &mut memory, &window, hdc);
        let pixels = |ctx: &ApiContext| {
            let shared = ctx.shared.borrow();
            let s = shared.gdi.bitmap_surface(target).unwrap();
            [s.get(0, 0), s.get(1, 0), s.get(0, 1), s.get(1, 1), s.get(3, 2)]
        };
        assert_eq!(
            pixels(&ctx),
            [Some(0xFF0000), Some(0x00FF00), Some(0x0000FF), Some(0xFFFFFF), Some(0)]
        );
        // SS_REALSIZECONTROL stretches it over the whole control.
        let mut stretched = window.clone();
        stretched.style |= 0x40;
        paint_static_bitmap(&ctx, &mut memory, &stretched, hdc);
        assert_eq!(pixels(&ctx)[4], Some(0xFFFFFF));
    }

    #[test]
    fn a_task_modal_message_box_disables_the_threads_top_level_windows() {
        // Issue #113: MessageBox(NULL, ..., MB_TASKMODAL) disables every
        // enabled top-level window of the calling thread (not its child
        // windows, not other threads' windows, not ones already disabled,
        // which must stay disabled afterwards).
        let mut gui = crate::win32::GuiState::default();
        let window = |hwnd: u32, parent: u32, thread: u32, disabled: bool| crate::win32::GuestWindow { hwnd, parent, thread, disabled, visible: true, title: "w".into(), ..Default::default() };
        gui.windows = vec![
            window(0x10, 0, 7, false),
            window(0x11, 0x10, 7, false),
            window(0x20, 0, 7, false),
            window(0x30, 0, 8, false),
            window(0x40, 0, 7, true),
        ];
        let disabled = task_modal_windows(&gui, 7);
        assert_eq!(disabled, [0x10, 0x20]);
        set_windows_disabled(&mut gui, &disabled, true);
        let state = |gui: &crate::win32::GuiState| gui.windows.iter().map(|w| w.disabled).collect::<Vec<_>>();
        assert_eq!(state(&gui), [true, false, true, false, true]);
        // One of them destroyed while the box was up: the others come back.
        gui.windows.retain(|w| w.hwnd != 0x20);
        set_windows_disabled(&mut gui, &disabled, false);
        assert_eq!(state(&gui), [false, false, false, true]);
    }

    #[test]
    fn a_message_box_without_a_window_is_unowned() {
        // Issue #104: MessageBox(NULL, ...) was owned by the active window,
        // so (since #100) it had no taskbar button, and the active window
        // was disabled behind it. On Windows such a box has no owner.
        let mut gui = crate::win32::GuiState::default();
        let window = |hwnd: u32, parent: u32, owner: u32| crate::win32::GuestWindow { hwnd, parent, owner, visible: true, title: "w".into(), ..Default::default() };
        gui.windows = vec![window(0x10, 0, 0), window(0x11, 0x10, 0), window(0x20, 0, 0x10)];
        gui.active_hwnd = 0x10;
        // NULL: no owner, centred on the active window.
        assert_eq!(message_box_owner(&gui, 0), (0, 0x10));
        // A window: owned by (and centred on) its top-level window.
        assert_eq!(message_box_owner(&gui, 0x11), (0x10, 0x10));
        assert_eq!(message_box_owner(&gui, 0x10), (0x10, 0x10));
        assert_eq!(message_box_owner(&gui, 0x20), (0x20, 0x20), "an owned popup is a top-level window");
        // Nothing active: centred on the screen.
        gui.active_hwnd = 0;
        assert_eq!(message_box_owner(&gui, 0), (0, 0));
        // The unowned box gets its own taskbar button, an owned one none.
        gui.windows.push(window(0x30, 0, 0));
        gui.windows.push(window(0x31, 0, 0x10));
        let buttons: Vec<u32> = user::taskbar_windows(&gui).map(|w| w.hwnd).collect();
        assert!(buttons.contains(&0x30) && !buttons.contains(&0x31));
    }

    /// #714: MessageBoxW's caption and text are kept whole (Polish
    /// letters, an emoji), not through the code page; the box is a
    /// Unicode window for it. MessageBoxA's go through the code page.
    #[test]
    fn a_message_box_keeps_its_unicode_caption_and_text() {
        let procs: Vec<(u32, &str)> = crate::win32::BUILTIN_PROCS.iter().enumerate().map(|(i, &name)| (0x7000_0000 + i as u32 * 4, name)).collect();
        let ctx = ApiContext {
            procs: std::rc::Rc::new(procs.iter().map(|&(va, name)| (va, name.to_string())).collect()),
            builtin: std::rc::Rc::new(procs.iter().map(|&(va, name)| (name.to_string(), va)).collect()),
            ..ApiContext::default()
        };
        ctx.shared.borrow_mut().gui.screen = (1024, 768);
        let mut memory = Sparse::default();
        let units = |text: &str| text.encode_utf16().collect::<Vec<u16>>();
        for (wide, caption, text, shown) in [
            (true, "Zażółć — 😀", "Plik „Żółw.txt” już istnieje.", ("Zażółć — 😀", "Plik „Żółw.txt” już istnieje.")),
            (false, "caf\u{e9}", "\u{20ac} 5", ("café", "€ 5")),
        ] {
            let (dialog, first) = make_message_box(&ctx, &mut memory, (0, 0), &units(text), &units(caption), 0x40, wide, &[(1, b"OK")]).unwrap();
            let window = |hwnd: u32| ctx.shared.borrow().gui.window(hwnd).cloned().unwrap();
            assert_eq!(window(dialog).title, shown.0);
            let statics: Vec<String> = ctx.shared.borrow().gui.windows.iter().filter(|w| w.parent == dialog && w.class == "Static" && w.style & 0x3 == 0).map(|w| w.title.clone()).collect();
            assert!(statics.contains(&shown.1.to_string()), "{statics:?}");
            assert_eq!(crate::win32::misc::is_window_unicode(&ctx, dialog), wide);
            assert_eq!(window(first).title, "OK");
        }
    }

    /// #740: a message box is as wide and high as its text in the font
    /// it is drawn in (the common dialogs' TrueType font where there is
    /// one): every line shows, none wraps again inside its static.
    #[test]
    fn a_message_box_fits_its_text_in_its_own_font() {
        let procs: Vec<(u32, &str)> = crate::win32::BUILTIN_PROCS.iter().enumerate().map(|(i, &name)| (0x7000_0000 + i as u32 * 4, name)).collect();
        let ctx = ApiContext {
            procs: std::rc::Rc::new(procs.iter().map(|&(va, name)| (va, name.to_string())).collect()),
            builtin: std::rc::Rc::new(procs.iter().map(|&(va, name)| (name.to_string(), va)).collect()),
            ..ApiContext::default()
        };
        ctx.shared.borrow_mut().gui.screen = (1024, 768);
        let mut memory = Sparse::default();
        let text: Vec<u16> = "three.txt already exists.\nDo you want to replace it?".encode_utf16().collect();
        let (dialog, _) = make_message_box(&ctx, &mut memory, (0, 0), &text, &[], 0x34, true, &[(6, b"&Yes"), (7, b"&No")]).unwrap();
        use_shell_font(&ctx, dialog);
        let label = ctx.shared.borrow().gui.windows.iter().find(|w| w.parent == dialog && w.class == "Static" && w.style & 0x3 == 0).cloned().unwrap();
        let hdc = ctx.shared.borrow_mut().gdi.new_dc(gdi::DcTarget::Memory);
        if let Some(dc) = ctx.shared.borrow_mut().gdi.dcs.get_mut(&hdc) {
            dc.attrs.font = label.font;
        }
        for line in ["three.txt already exists.", "Do you want to replace it?"] {
            let units: Vec<u16> = line.encode_utf16().collect();
            let (width, height) = units_extent(&ctx, hdc, &units);
            assert!(width <= label.width, "{line:?} {width} wide in a static {} wide", label.width);
            assert!(2 * height <= label.height, "two lines of {height} in a static {} high", label.height);
        }
    }

    #[test]
    fn mb_rtlreading_mirrors_a_message_box_and_mb_right_justifies_its_text() {
        // (#811: Microsoft's "Window layout and mirroring": MB_RTLREADING
        // mirrors a message box; MB_RIGHT right-justifies its text.)
        let layout_rtl = crate::win32::user::rtl::WS_EX_LAYOUTRTL;
        // 0x00010101, as Windows (#844, run 50324295889).
        const FRAME: u32 = 0x0001_0101;
        assert_eq!(message_box_ex_style(0), FRAME);
        assert_eq!(message_box_text_style(0), 0x5002_2080);
        assert_eq!(message_box_text_style(MB_RIGHT), 0x5002_2082);
        assert_eq!(message_box_text_ex_style(0), 0x4);
        assert_eq!(message_box_text_ex_style(MB_RIGHT), 0x1004);
        assert_eq!(message_box_text_ex_style(MB_RTLREADING | MB_RIGHT), 0x4, "the mirrored box's text inherits its layout alone");
        // (As Windows Server 2022 and 2025 make them, #828: run
        // 50311576625 of the MIRROR guest.)
        assert_eq!(message_box_ex_style(MB_RTLREADING), FRAME | layout_rtl, "mirrored, without WS_EX_RTLREADING");
        assert_eq!(message_box_ex_style(MB_RTLREADING | MB_RIGHT), FRAME | layout_rtl);
        assert_eq!(message_box_ex_style(MB_RIGHT), FRAME | WS_EX_RIGHT, "MB_RIGHT alone does not mirror it");
        assert_eq!(message_box_text_style(0) & 0x3, 0, "SS_LEFT");
        assert_eq!(message_box_text_style(MB_RIGHT) & 0x3, 0x2, "SS_RIGHT");
        assert_eq!(message_box_text_style(MB_RTLREADING) & 0x3, 0x2, "SS_RIGHT in the mirrored box: its left");
        assert_eq!(message_box_text_style(MB_RTLREADING | MB_RIGHT) & 0x3, 0, "SS_LEFT in the mirrored box: its right");
        assert_ne!(message_box_text_style(MB_RIGHT) & 0x80, 0, "SS_NOPREFIX kept");
    }

    #[test]
    fn message_boxes_show_the_icon_their_type_names() {
        // Issue #97: MB_ICONSTOP and the others left the icon's room empty.
        // MB_OKCANCEL | MB_ICONSTOP is Firefox's stub installer's.
        let ctx = ApiContext::default();
        let mut memory = Sparse::default();
        for (kind, idi) in [(0x10 | 1, 32513), (0x20 | 4, 32514), (0x30, 32515), (0x40, 32516)] {
            let (params, id) = message_box_icon_params(0x700, kind).expect("an icon");
            assert_eq!(id, idi, "kind {kind:#x}");
            assert_eq!((params.class.as_str(), params.style, params.parent, params.menu), ("Static", 0x5000_0003, 0x700, 20));
            assert_eq!((params.x, params.y, params.width, params.height), (18, 16, 32, 32));
            // The icon the static is given is the system one.
            let handle = user::load_icon(&ctx, &mut memory, 0, id);
            let shared = ctx.shared.borrow();
            let icon = shared.gui.icons.get(&handle).expect("a system icon");
            assert_eq!(icon.large.pixels, crate::win32::icon::system_icon(idi).unwrap().large.pixels);
        }
        // No icon asked for (or MB_USERICON, which this box does not do):
        // no static, and the text keeps the left edge.
        assert!(message_box_icon_params(0x700, 1).is_none());
        assert!(message_box_icon_params(0x700, 0x80).is_none());
    }

    #[test]
    fn icon_statics_draw_their_icon_over_their_background() {
        let ctx = ApiContext::default();
        let mut memory = Sparse::default();
        let hwnd = 0x500;
        ctx.shared.borrow_mut().gui.windows.push(crate::win32::GuestWindow {
            hwnd,
            class: "Static".into(),
            style: 0x5000_0003, // WS_CHILD | WS_VISIBLE | SS_ICON
            width: 40,
            height: 40,
            ..Default::default()
        });
        // A 2x2 icon: red, a transparent pixel, then two blue ones.
        let image = crate::win32::icon::IconImage {
            width: 2,
            height: 2,
            pixels: vec![Some(0xFF0000), None, Some(0x0000FF), Some(0x0000FF)],
        };
        let icon = 0x0050_0123;
        ctx.shared.borrow_mut().gui.icons.insert(
            icon,
            crate::win32::icon::Icon { large: image.clone(), small: image },
        );
        assert_eq!(static_proc(&ctx, &mut memory, hwnd, STM_SETICON, icon, 0), 0);
        assert_eq!(static_proc(&ctx, &mut memory, hwnd, STM_GETICON, 0, 0), icon);
        assert_eq!(static_proc(&ctx, &mut memory, hwnd, STM_GETIMAGE, 1, 0), icon);

        let target = ctx
            .shared
            .borrow_mut()
            .gdi
            .insert(gdi::GdiObject::Bitmap(gdi::Bitmap { surface: gfx::Surface::new(40, 40, 24), dib: None }));
        let call = |memory: &mut Sparse, name: &str, args: &[u32]| {
            gdi::dispatch(&ctx, memory, &crate::kernel::pe::ImportName::ByName(name.into()), args).unwrap().value
        };
        let hdc = call(&mut memory, "CreateCompatibleDC", &[0]);
        call(&mut memory, "SelectObject", &[hdc, target]);
        let window = ctx.shared.borrow().gui.window(hwnd).cloned().unwrap();
        paint_static_icon(&ctx, &mut memory, &window, hdc);
        let shared = ctx.shared.borrow();
        let s = shared.gdi.bitmap_surface(target).unwrap();
        let background = sys_color(15);
        // Scaled to the standard 32 pixels at the top left; its
        // transparent corner and the rest of the control show the background.
        assert_eq!(s.get(0, 0), Some(0xFF0000));
        assert_eq!(s.get(20, 0), Some(background));
        assert_eq!(s.get(0, 20), Some(0x0000FF));
        assert_eq!(s.get(31, 31), Some(0x0000FF));
        assert_eq!(s.get(35, 35), Some(background));
    }

    /// In a themed program a button shows the pointer over it (PBS_HOT,
    /// CBS_UNCHECKEDHOT, #488): WM_MOUSEMOVE turns it hot and asks for
    /// WM_MOUSELEAVE, which turns it back. Classic and disabled buttons
    /// do not.
    #[test]
    fn themed_buttons_show_the_pointer_over_them() {
        use crate::win32::uxtheme::look;
        for (themed, disabled) in [(true, false), (false, false), (true, true)] {
            let ctx = ApiContext::default();
            ctx.shared.borrow_mut().uxtheme.themed = themed;
            let mut memory = Sparse::default();
            ctx.shared.borrow_mut().gui.windows.push(crate::win32::GuestWindow { hwnd: 0x20, visible: true, width: 200, height: 100, ..Default::default() });
            for (hwnd, style, y) in [(0x30, 0, 10), (0x31, 3, 50)] {
                ctx.shared.borrow_mut().gui.windows.push(crate::win32::GuestWindow {
                    hwnd,
                    parent: 0x20,
                    class: "Button".into(),
                    style: WS_CHILD | WS_VISIBLE | style,
                    x: 10,
                    y,
                    width: 75,
                    height: if style == 0 { 23 } else { 15 },
                    visible: true,
                    disabled,
                    ..Default::default()
                });
            }
            let hot = |ctx: &ApiContext, hwnd: u32| ctx.shared.borrow().gui.window(hwnd).unwrap().control.hot;
            let paint = |ctx: &ApiContext, memory: &mut Sparse| {
                let hdc = crate::win32::user::dispatch(ctx, memory, &crate::kernel::pe::ImportName::ByName("GetDC".into()), &[0x30], 0).unwrap().value;
                paint_button(ctx, memory, 0x30, hdc);
                paint_button(ctx, memory, 0x31, hdc);
                let shared = ctx.shared.borrow();
                let s = shared.gdi.surfaces.get(&0x20).unwrap();
                (s.get(10 + 37, 10 + 11), s.get(10, 50 + 8), s.get(10 + 6, 50 + 8))
            };
            let leave = |ctx: &ApiContext, memory: &mut Sparse, hwnd: u32| {
                button_proc(ctx, memory, hwnd, crate::win32::user::WM_MOUSELEAVE, 0, 0);
            };
            button_proc(&ctx, &mut memory, 0x30, WM_MOUSEMOVE, 0, make_long(5, 5));
            assert_eq!(hot(&ctx, 0x30), themed && !disabled, "themed {themed} disabled {disabled}");
            if !(themed && !disabled) {
                assert_eq!(ctx.shared.borrow().gui.mouse_leave, 0);
                continue;
            }
            assert_eq!(ctx.shared.borrow().gui.mouse_leave, 0x30, "WM_MOUSELEAVE asked for");
            let (face, _, _) = paint(&ctx, &mut memory);
            assert_eq!(face, Some(look::FACE_HOT), "PBS_HOT");
            leave(&ctx, &mut memory, 0x30);
            assert!(!hot(&ctx, 0x30));
            let (face, _, _) = paint(&ctx, &mut memory);
            assert_eq!(face, Some(look::FACE));
            // A check box: its box's outline in the accent while hot.
            button_proc(&ctx, &mut memory, 0x31, WM_MOUSEMOVE, 0, make_long(5, 5));
            assert!(hot(&ctx, 0x31));
            let (_, outline, inside) = paint(&ctx, &mut memory);
            assert_eq!((outline, inside), (Some(crate::win32::theme::accent()), Some(look::FIELD)), "CBS_UNCHECKEDHOT");
            leave(&ctx, &mut memory, 0x31);
            let (_, outline, _) = paint(&ctx, &mut memory);
            assert_eq!(outline, Some(look::LINE));
        }
    }

    /// #1051: with high contrast on, a themed program's buttons are
    /// classic, in the scheme's colours (Windows has no theme then); off,
    /// the theme's again.
    #[test]
    fn high_contrast_draws_a_themed_programs_buttons_classic() {
        use crate::win32::{access, uxtheme::look};
        for on in [true, false] {
            access::set(access::current().with_high_contrast(on));
            let ctx = ApiContext::default();
            ctx.shared.borrow_mut().uxtheme.themed = true;
            let mut memory = Sparse::default();
            ctx.shared.borrow_mut().gui.windows.push(crate::win32::GuestWindow { hwnd: 0x20, visible: true, width: 200, height: 100, ..Default::default() });
            ctx.shared.borrow_mut().gui.windows.push(crate::win32::GuestWindow { hwnd: 0x30, parent: 0x20, class: "Button".into(), style: WS_CHILD | WS_VISIBLE, x: 10, y: 10, width: 75, height: 23, visible: true, ..Default::default() });
            let hdc = crate::win32::user::dispatch(&ctx, &mut memory, &crate::kernel::pe::ImportName::ByName("GetDC".into()), &[0x30], 0).unwrap().value;
            paint_button(&ctx, &mut memory, 0x30, hdc);
            let shared = ctx.shared.borrow();
            let s = shared.gdi.surfaces.get(&0x20).unwrap();
            if on {
                assert_eq!(s.get(10 + 37, 10 + 11), Some(sys_color(15)), "the scheme's face");
                assert_eq!(sys_color(15), 0x000000, "High Contrast Black's");
            } else {
                assert_eq!(s.get(10 + 37, 10 + 11), Some(look::FACE), "the theme's face");
            }
        }
    }

    #[test]
    fn a_themed_program_draws_its_buttons_and_check_boxes_through_the_theme() {
        // A program using comctl32 6 (#480): push buttons, check boxes and
        // radio buttons take the built-in visual style; others stay classic.
        use crate::win32::uxtheme::look;
        for themed in [false, true] {
            let ctx = ApiContext::default();
            ctx.shared.borrow_mut().uxtheme.themed = themed;
            let mut memory = Sparse::default();
            ctx.shared.borrow_mut().gui.windows.push(crate::win32::GuestWindow { hwnd: 0x20, visible: true, width: 200, height: 100, ..Default::default() });
            for (hwnd, style, y) in [(0x30, 0, 10), (0x31, 3, 50), (0x32, 9, 70)] {
                ctx.shared.borrow_mut().gui.windows.push(crate::win32::GuestWindow {
                    hwnd,
                    parent: 0x20,
                    class: "Button".into(),
                    style: WS_CHILD | WS_VISIBLE | style,
                    x: 10,
                    y,
                    width: 75,
                    height: if style == 0 { 23 } else { 15 },
                    visible: true,
                    ..Default::default()
                });
            }
            for (hwnd, check) in [(0x31, 1), (0x32, 1)] {
                ctx.shared.borrow_mut().gui.window_mut(hwnd).unwrap().control.check = check;
            }
            let hdc = crate::win32::user::dispatch(&ctx, &mut memory, &crate::kernel::pe::ImportName::ByName("GetDC".into()), &[0x30], 0).unwrap().value;
            for hwnd in [0x30, 0x31, 0x32] {
                paint_button(&ctx, &mut memory, hwnd, hdc);
            }
            let shared = ctx.shared.borrow();
            let s = shared.gdi.surfaces.get(&0x20).unwrap();
            if themed {
                assert_eq!(s.get(10 + 37, 10 + 11), Some(look::FACE), "the button's face");
                assert_eq!(s.get(10 + 37, 10), Some(look::LINE), "its outline");
                assert_eq!(s.get(10, 10), Some(sys_color(15)), "its rounded corner shows the background");
                // The check box's and radio button's boxes, checked.
                assert_eq!(s.get(10 + 1, 50 + 2), Some(crate::win32::theme::accent_strong()));
                assert_eq!(s.get(10 + 6, 70 + 1), Some(crate::win32::theme::accent_strong()), "the ring");
            } else {
                assert_eq!(s.get(10 + 37, 10 + 11), Some(sys_color(15)), "classic");
                assert_eq!(s.get(10, 50 + 2), Some(0x7A7A7A), "a classic box's outline");
            }
        }
        assert_eq!(themed_push_state(true, true, true, true), 4);
        assert_eq!(themed_push_state(false, true, true, true), 3);
        assert_eq!(themed_push_state(false, false, true, true), 2, "hot");
        assert_eq!(themed_push_state(false, false, true, false), 5);
        assert_eq!(themed_push_state(false, false, false, false), 1);
        assert_eq!(themed_check_state(0, false, false, false, false), 1);
        assert_eq!(themed_check_state(0, false, false, false, true), 2, "unchecked hot");
        assert_eq!(themed_check_state(1, false, false, true, true), 6, "checked hot");
        assert_eq!(themed_check_state(1, true, false, false, true), 7);
        assert_eq!(themed_check_state(2, false, true, false, true), 12, "mixed, disabled");
        assert_eq!(themed_check_state(2, false, false, true, false), 5, "a radio button has no mixed state");
    }

    #[test]
    fn dialogs_inside_dialogs_have_no_caption() {
        // A wizard page: WS_CHILD | WS_CAPTION | DS_CONTROL | DS_SETFONT.
        let (style, ex) = dialog_styles(0x40c0_0440, 0);
        assert_eq!(style & user::WS_CAPTION, 0);
        assert_eq!(ex & 0x0001_0000, 0x0001_0000);
        // A top-level dialog keeps its caption and gets a frame.
        let (style, ex) = dialog_styles(0x10c8_0080, 0);
        assert_eq!(style & user::WS_CAPTION, user::WS_CAPTION);
        assert_eq!(style & WS_VISIBLE, 0);
        assert_eq!(ex & user::WS_EX_DLGMODALFRAME, user::WS_EX_DLGMODALFRAME);
    }

    #[test]
    fn rich_edits_take_unicode_and_rtf_streams() {
        let wide = |text: &str| -> Vec<u8> { text.encode_utf16().flat_map(u16::to_le_bytes).collect() };
        assert_eq!(streamed_text(1, b"plain".to_vec()), b"plain");
        assert_eq!(streamed_text(0x11, wide("COPYING\r\n")), b"COPYING\r\n");
        let mut with_bom = vec![0xFF, 0xFE];
        with_bom.extend(wide("Hi"));
        assert_eq!(streamed_text(1, with_bom), b"Hi");
        assert_eq!(streamed_text(2, b"{\\rtf1 Hello\\par}".to_vec()), b"Hello\r\n");
        assert_eq!(streamed_text(0x11, wide("{\\rtf1 Hi}")), b"Hi");
    }

    #[test]
    fn printf_formats_common_specifiers() {
        let mut memory = Flat(vec![0; 64]);
        memory.write_bytes(16, b"Paint\0");
        let out = format_printf(
            &mut memory,
            b"%s %d%% %04x %-3c|",
            &[16, (-5i32) as u32, 0xAB, b'z' as u32],
            None,
        );
        assert_eq!(out, b"Paint -5% 00ab z  |");
    }

    #[test]
    fn printf_widths_a_program_got_wrong_make_no_text_of_gigabytes() {
        // #348: wsprintf("%*d", -3, 7) is "7  " (a negative width is the
        // '-' flag), not 2^64 spaces; a width of 2^31 and a precision of
        // 2^31 make a million characters at most; %.*f past 65535 digits
        // does not panic.
        let mut memory = Flat(vec![0; 64]);
        assert_eq!(format_printf(&mut memory, b"%*d|", &[(-3i32) as u32, 7], None), b"7  |");
        assert_eq!(format_printf(&mut memory, b"%*d", &[0x7FFF_FFFF, 7], None).len(), PRINTF_LARGEST);
        assert_eq!(format_printf(&mut memory, b"%99999999999999999999999d", &[7], None).len(), PRINTF_LARGEST);
        let bits = 1.5f64.to_bits();
        let out = format_printf(&mut memory, b"%.*f", &[0x7FFF_FFFF, bits as u32, (bits >> 32) as u32], None);
        assert_eq!(out.len(), 2 + u16::MAX as usize);
    }

    /// A program's memory: its procedures (at [`PROGRAM_PROC`]) note every
    /// message they are sent and answer 0 (a dialog procedure: not
    /// handled).
    #[derive(Default)]
    struct Program {
        memory: Sparse,
        sent: Vec<(u32, u32, u32, u32)>,
    }

    const PROGRAM_PROC: u32 = 0x40_9000;
    const BUTTON_PROC: u32 = 0x7000_0200;
    const STATIC_PROC: u32 = 0x7000_0204;
    const EDIT_PROC: u32 = 0x7000_0208;
    const DEF_DLG_PROC: u32 = 0x7000_020C;

    impl GuestMemory for Program {
        fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
            self.memory.read_bytes(va, len)
        }
        fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
            self.memory.write_bytes(va, bytes)
        }
        fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
            self.memory.write_u32(va, value)
        }
        fn call_guest(&mut self, func: u32, args: &[u32]) -> Option<u32> {
            assert_eq!(func, PROGRAM_PROC);
            self.sent.push((args[0], args[1], args[2], args[3]));
            Some(0)
        }
    }

    impl Program {
        /// The buttons pressed: the WM_COMMAND BN_CLICKEDs the program's
        /// procedures were sent (and forget all it was sent): (window, id,
        /// notification, control). Focus notifications (EN_SETFOCUS) are
        /// left out.
        fn commands(&mut self) -> Vec<(u32, u32, u32, u32)> {
            let commands = self.sent.iter().filter(|m| m.1 == WM_COMMAND && m.2 >> 16 == BN_CLICKED).map(|m| (m.0, m.2 & 0xFFFF, m.2 >> 16, m.3)).collect();
            self.sent.clear();
            commands
        }
    }

    fn with_controls() -> ApiContext {
        ApiContext {
            procs: std::rc::Rc::new(
                [(BUTTON_PROC, "OTW_ButtonProc"), (STATIC_PROC, "OTW_StaticProc"), (EDIT_PROC, "OTW_EditProc"), (DEF_DLG_PROC, "DefDlgProcA")]
                    .into_iter()
                    .map(|(va, name)| (va, name.to_string()))
                    .collect(),
            ),
            ..ApiContext::default()
        }
    }

    /// Children of `parent`, given in creation (tab) order.
    fn add_children(ctx: &ApiContext, parent: u32, children: &[(u32, &str, u32, &str, u32, bool)]) {
        // The newest child is first among its siblings (as CreateWindow
        // leaves them).
        for &(hwnd, class, style, title, id, visible) in children.iter().rev() {
            let wndproc = match class {
                "Button" => BUTTON_PROC,
                "Static" => STATIC_PROC,
                _ => EDIT_PROC,
            };
            ctx.shared.borrow_mut().gui.windows.push(crate::win32::GuestWindow {
                hwnd,
                parent,
                class: class.into(),
                style: WS_CHILD | style,
                title: title.into(),
                id,
                visible,
                wndproc,
                width: 80,
                height: 20,
                ..Default::default()
            });
        }
    }

    /// A program whose window procedure keeps the DRAWITEMSTRUCTs it is
    /// sent (WM_DRAWITEM): CtlType, CtlID, itemID, itemAction, itemState,
    /// rcItem and itemData.
    #[derive(Default)]
    struct DrawItems {
        memory: Sparse,
        drawn: Vec<([u32; 5], (i32, i32, i32, i32), u32)>,
        /// Each WM_MEASUREITEM: wParam and the MEASUREITEMSTRUCT's six
        /// fields; `answer` its itemHeight (0: left alone).
        measured: Vec<(u32, [u32; 6])>,
        answer: u32,
    }

    impl GuestMemory for DrawItems {
        fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
            self.memory.read_bytes(va, len)
        }
        fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
            self.memory.write_bytes(va, bytes)
        }
        fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
            self.memory.write_u32(va, value)
        }
        fn call_guest(&mut self, func: u32, args: &[u32]) -> Option<u32> {
            assert_eq!(func, PROGRAM_PROC);
            if args[1] == 0x002B {
                let d = self.memory.read_bytes(args[3], 48).unwrap();
                let at = |i: usize| u32::from_le_bytes(d[i * 4..i * 4 + 4].try_into().unwrap());
                self.drawn.push(([at(0), at(1), at(2), at(3), at(4)], (at(7) as i32, at(8) as i32, at(9) as i32, at(10) as i32), at(11)));
            }
            if args[1] == WM_MEASUREITEM {
                let d = self.memory.read_bytes(args[3], 24).unwrap();
                let at = |i: usize| u32::from_le_bytes(d[i * 4..i * 4 + 4].try_into().unwrap());
                self.measured.push((args[2], [at(0), at(1), at(2), at(3), at(4), at(5)]));
                if self.answer != 0 {
                    self.memory.write_u32(args[3] + 16, self.answer).unwrap();
                }
                return Some(1);
            }
            Some(0)
        }
    }

    /// #985: an LBS_OWNERDRAWFIXED list box asks its parent how high its
    /// rows are as it is made (WM_CREATE), as Windows Server 2022 and
    /// 2025 do (`scripts/windows-oracle/bars985.c`, run 50504366329:
    /// "WM_MEASUREITEM wParam 90: CtlType 2 CtlID 90 itemID 0 itemWidth 0
    /// itemHeight 16 itemData 0"), and keeps the answer: the MIRROR
    /// guest's "leftovers" list box answered 18 and its item 1's
    /// WM_DRAWITEM rcItem was 0 18 148 36 (runs 50496433591 and
    /// 50497192720). Left alone it stays 16; a fixed list in a combo box
    /// and a list that is not owner-drawn ask nothing.
    #[test]
    fn an_owner_drawn_fixed_list_box_asks_its_parent_for_its_row_height_as_it_is_made() {
        let made = |style: u32, answer: u32| {
            let ctx = ApiContext::default();
            let mut program = DrawItems { answer, ..Default::default() };
            ctx.shared.borrow_mut().gui.windows.push(crate::win32::GuestWindow { hwnd: 0x20, wndproc: PROGRAM_PROC, visible: true, width: 500, height: 400, ..Default::default() });
            ctx.shared.borrow_mut().gui.windows.push(crate::win32::GuestWindow {
                hwnd: 0x30,
                parent: 0x20,
                id: 90,
                class: "ListBox".into(),
                style: WS_CHILD | 0x40 | style, // LBS_HASSTRINGS
                width: 150,
                height: 60,
                visible: true,
                ..Default::default()
            });
            listbox_proc(&ctx, &mut program, 0x30, WM_CREATE, 0, 0);
            for (address, text) in [(0x1000, &b"one\0"[..]), (0x1010, b"two\0")] {
                program.memory.write_bytes(address, text).unwrap();
                listbox_proc(&ctx, &mut program, 0x30, 0x0180, 0, address); // LB_ADDSTRING
            }
            let height = listbox_proc(&ctx, &mut program, 0x30, 0x01A1, 0, 0); // LB_GETITEMHEIGHT
            listbox_proc(&ctx, &mut program, 0x30, 0x0198, 1, 0x2000); // LB_GETITEMRECT
            let rect: Vec<i32> = (0..4).map(|i| program.memory.read_u32(0x2000 + i * 4).unwrap() as i32).collect();
            (program.measured, height, rect)
        };
        let asked = (90, [ODT_LISTBOX, 90, 0, 0, 16, 0]);
        assert_eq!(made(LBS_OWNERDRAWFIXED, 18), (vec![asked], 18, vec![0, 18, 150, 36]));
        assert_eq!(made(LBS_OWNERDRAWFIXED, 0), (vec![asked], 16, vec![0, 16, 150, 32]), "left alone");
        assert_eq!(made(0, 18), (vec![], 16, vec![0, 16, 150, 32]), "not owner-drawn");
        assert_eq!(made(LBS_OWNERDRAWFIXED | LBS_COMBOBOX, 18).0, vec![], "a combo box's list");
        // #1008 (bars985.c, run 50504366329; #997 made it so): an
        // LBS_OWNERDRAWVARIABLE list asks nothing as it is made and asks
        // for each item as it is added (item 0, then 1, height 16; its
        // width and data are whatever the caller had there), keeping each
        // answer: "LB_GETITEMHEIGHT 0: 18; LB_GETITEMRECT 1: 0 18 148 36".
        let (asked, height, rect) = made(LBS_OWNERDRAWVARIABLE, 18);
        assert_eq!(asked.iter().map(|(w, f)| (*w, f[0], f[1], f[2], f[4])).collect::<Vec<_>>(), [(90, ODT_LISTBOX, 90, 0, 16), (90, ODT_LISTBOX, 90, 1, 16)]);
        assert_eq!((height, rect), (18, vec![0, 18, 150, 36]));
    }

    #[test]
    fn an_owner_drawn_list_box_has_its_parent_draw_each_item_that_shows() {
        // WinForms' ListBox with DrawMode.OwnerDrawFixed and ItemHeight 20
        // (LB_SETITEMHEIGHT): a WM_DRAWITEM for each item, in its row, with
        // its state and data; the list draws no text of its own (#171).
        let ctx = ApiContext::default();
        let mut program = DrawItems::default();
        ctx.shared.borrow_mut().gui.windows.push(crate::win32::GuestWindow { hwnd: 0x20, wndproc: PROGRAM_PROC, visible: true, width: 500, height: 400, ..Default::default() });
        ctx.shared.borrow_mut().gui.windows.push(crate::win32::GuestWindow {
            hwnd: 0x30,
            parent: 0x20,
            id: 7,
            class: "ListBox".into(),
            style: WS_CHILD | LBS_OWNERDRAWFIXED | 0x40, // LBS_HASSTRINGS
            width: 100,
            height: 50,
            visible: true,
            ..Default::default()
        });
        listbox_proc(&ctx, &mut program, 0x30, WM_CREATE, 0, 0);
        assert_eq!(listbox_proc(&ctx, &mut program, 0x30, 0x0188, 0, 0), u32::MAX, "LB_GETCURSEL: a new list has no selection");
        assert_eq!(listbox_proc(&ctx, &mut program, 0x30, 0x01A1, 0, 0), 16, "no font: the System font's cell (#549)");
        assert_eq!(listbox_proc(&ctx, &mut program, 0x30, 0x01A0, 0, 20), 0, "LB_SETITEMHEIGHT");
        assert_eq!(listbox_proc(&ctx, &mut program, 0x30, 0x01A1, 0, 0), 20);
        for (address, text) in [(0x1000, &b"Red\0"[..]), (0x1010, b"Green\0"), (0x1020, b"Blue\0")] {
            program.memory.write_bytes(address, text).unwrap();
            listbox_proc(&ctx, &mut program, 0x30, 0x0180, 0, address); // LB_ADDSTRING
        }
        listbox_proc(&ctx, &mut program, 0x30, 0x019A, 1, 0x55); // LB_SETITEMDATA
        listbox_proc(&ctx, &mut program, 0x30, 0x0186, 1, 0); // LB_SETCURSEL
        ctx.shared.borrow_mut().gui.focus_hwnd = 0x30;
        let window = ctx.shared.borrow().gui.window(0x30).cloned().unwrap();
        listbox_paint_owner_drawn(&ctx, &mut program, &window, 0x1234);
        // 50 pixels show the first three rows (the third in part).
        assert_eq!(
            program.drawn,
            [
                ([ODT_LISTBOX, 7, 0, ODA_DRAWENTIRE, 0], (0, 0, 100, 20), 0),
                ([ODT_LISTBOX, 7, 1, ODA_DRAWENTIRE, ODS_SELECTED | ODS_FOCUS], (0, 20, 100, 40), 0x55),
                ([ODT_LISTBOX, 7, 2, ODA_DRAWENTIRE, 0], (0, 40, 100, 60), 0),
            ]
        );
        // A click in the second row of 20 pixels picks the second item.
        listbox_proc(&ctx, &mut program, 0x30, WM_LBUTTONDOWN, 0, 25 << 16 | 5);
        assert_eq!(listbox_proc(&ctx, &mut program, 0x30, 0x0188, 0, 0), 1);
    }

    /// LBS_EXTENDEDSEL (#740: the file dialog's list with
    /// OFN_ALLOWMULTISELECT): a click selects one item, Ctrl+click adds
    /// or removes one, Shift+click the items from the anchor; LB_SETSEL,
    /// LB_GETSEL, LB_GETSELCOUNT, LB_GETSELITEMS and LB_SELITEMRANGE(EX)
    /// as Windows has them. LBS_MULTIPLESEL: a click toggles. Items
    /// inserted or deleted keep the selection on the same items.
    #[test]
    fn a_list_box_selects_several_items_with_ctrl_and_shift() {
        let ctx = ApiContext::default();
        let mut program = DrawItems::default();
        ctx.shared.borrow_mut().gui.windows.push(crate::win32::GuestWindow { hwnd: 0x20, wndproc: PROGRAM_PROC, visible: true, width: 500, height: 400, ..Default::default() });
        ctx.shared.borrow_mut().gui.windows.push(crate::win32::GuestWindow {
            hwnd: 0x30,
            parent: 0x20,
            class: "ListBox".into(),
            style: WS_CHILD | LBS_EXTENDEDSEL | 0x40,
            width: 100,
            height: 200,
            visible: true,
            ..Default::default()
        });
        listbox_proc(&ctx, &mut program, 0x30, WM_CREATE, 0, 0);
        listbox_proc(&ctx, &mut program, 0x30, 0x01A0, 0, 20);
        for (i, text) in [&b"a\0"[..], b"b\0", b"c\0", b"d\0", b"e\0"].iter().enumerate() {
            program.memory.write_bytes(0x1000 + i as u32 * 16, text).unwrap();
            listbox_proc(&ctx, &mut program, 0x30, 0x0180, 0, 0x1000 + i as u32 * 16);
        }
        let row = |i: u32| (i * 20 + 5) << 16 | 5;
        let selected = |program: &mut DrawItems| {
            let count = listbox_proc(&ctx, program, 0x30, 0x0190, 0, 0);
            let got = listbox_proc(&ctx, program, 0x30, 0x0191, 10, 0x2000);
            assert_eq!(count, got);
            (0..got).map(|i| program.memory.read_u32(0x2000 + i * 4).unwrap()).collect::<Vec<u32>>()
        };
        listbox_proc(&ctx, &mut program, 0x30, WM_LBUTTONDOWN, 0, row(1));
        assert_eq!(selected(&mut program), [1]);
        listbox_proc(&ctx, &mut program, 0x30, WM_LBUTTONDOWN, 0x8, row(3)); // MK_CONTROL
        assert_eq!(selected(&mut program), [1, 3]);
        listbox_proc(&ctx, &mut program, 0x30, WM_LBUTTONDOWN, 0x4, row(4)); // MK_SHIFT: from the anchor (3)
        assert_eq!(selected(&mut program), [3, 4]);
        listbox_proc(&ctx, &mut program, 0x30, WM_LBUTTONDOWN, 0x8, row(4));
        assert_eq!(selected(&mut program), [3]);
        assert_eq!(listbox_proc(&ctx, &mut program, 0x30, 0x0187, 3, 0), 1, "LB_GETSEL");
        assert_eq!(listbox_proc(&ctx, &mut program, 0x30, 0x019F, 0, 0), 4, "LB_GETCARETINDEX: the last clicked");
        listbox_proc(&ctx, &mut program, 0x30, 0x0185, 1, u32::MAX); // LB_SETSEL every item
        assert_eq!(selected(&mut program), [0, 1, 2, 3, 4]);
        listbox_proc(&ctx, &mut program, 0x30, 0x019B, 0, 3 << 16 | 1); // LB_SELITEMRANGE off 1..=3
        assert_eq!(selected(&mut program), [0, 4]);
        listbox_proc(&ctx, &mut program, 0x30, 0x0183, 2, 1); // LB_SELITEMRANGEEX backwards: off
        listbox_proc(&ctx, &mut program, 0x30, 0x0183, 1, 2); // on
        assert_eq!(selected(&mut program), [0, 1, 2, 4]);
        listbox_proc(&ctx, &mut program, 0x30, 0x0182, 1, 0); // LB_DELETESTRING b
        assert_eq!(selected(&mut program), [0, 1, 3], "c and e moved up");
        program.memory.write_bytes(0x1100, b"z\0").unwrap();
        listbox_proc(&ctx, &mut program, 0x30, 0x0181, 0, 0x1100); // LB_INSERTSTRING at 0
        assert_eq!(selected(&mut program), [1, 2, 4]);
        listbox_proc(&ctx, &mut program, 0x30, 0x0184, 0, 0); // LB_RESETCONTENT
        assert_eq!(selected(&mut program), Vec::<u32>::new());

        // LBS_MULTIPLESEL: each click toggles its item.
        if let Some(w) = ctx.shared.borrow_mut().gui.window_mut(0x30) {
            w.style = WS_CHILD | LBS_MULTIPLESEL | 0x40;
        }
        for (i, text) in [&b"a\0"[..], b"b\0", b"c\0"].iter().enumerate() {
            program.memory.write_bytes(0x1000 + i as u32 * 16, text).unwrap();
            listbox_proc(&ctx, &mut program, 0x30, 0x0180, 0, 0x1000 + i as u32 * 16);
        }
        for i in [0, 2, 0] {
            listbox_proc(&ctx, &mut program, 0x30, WM_LBUTTONDOWN, 0, row(i));
        }
        assert_eq!(selected(&mut program), [2]);
        // A list of one selection has none of these.
        if let Some(w) = ctx.shared.borrow_mut().gui.window_mut(0x30) {
            w.style = WS_CHILD | 0x40;
        }
        assert_eq!(listbox_proc(&ctx, &mut program, 0x30, 0x0191, 10, 0x2000), u32::MAX);
    }

    #[test]
    fn a_list_box_shows_its_scroll_bar_only_while_its_items_do_not_fit() {
        // Windows hides a list box's WS_VSCROLL bar while every item shows
        // (WinForms makes every ListBox with WS_VSCROLL, #171);
        // LBS_DISABLENOSCROLL keeps it.
        let ctx = ApiContext::default();
        let mut memory = Sparse::default();
        ctx.shared.borrow_mut().gui.windows.push(crate::win32::GuestWindow { hwnd: 0x20, visible: true, width: 500, height: 400, ..Default::default() });
        for (hwnd, style) in [(0x30, 0), (0x31, LBS_DISABLENOSCROLL)] {
            ctx.shared.borrow_mut().gui.windows.push(crate::win32::GuestWindow {
                hwnd,
                parent: 0x20,
                class: "ListBox".into(),
                style: WS_CHILD | user::WS_VSCROLL | 0x40 | style,
                width: 100,
                // Three rows of the System font's 16 pixels (no font, #549).
                height: 3 * 16,
                visible: true,
                ..Default::default()
            });
            listbox_proc(&ctx, &mut memory, hwnd, WM_CREATE, 0, 0);
        }
        let shows = |ctx: &ApiContext, hwnd: u32| ctx.shared.borrow().gui.window(hwnd).unwrap().style & user::WS_VSCROLL != 0;
        assert!(!shows(&ctx, 0x30), "no items: no bar");
        assert!(shows(&ctx, 0x31), "LBS_DISABLENOSCROLL");
        memory.write_bytes(0x1000, b"item\0").unwrap();
        for _ in 0..3 {
            listbox_proc(&ctx, &mut memory, 0x30, 0x0180, 0, 0x1000);
        }
        assert!(!shows(&ctx, 0x30), "three items fit");
        listbox_proc(&ctx, &mut memory, 0x30, 0x0180, 0, 0x1000);
        assert!(shows(&ctx, 0x30), "a fourth does not");
        assert_eq!(ctx.shared.borrow().gui.window(0x30).unwrap().scroll[1].1, 3, "the bar's range: the items");
        listbox_proc(&ctx, &mut memory, 0x30, 0x0184, 0, 0); // LB_RESETCONTENT
        assert!(!shows(&ctx, 0x30));
    }

    fn key(hwnd: u32, message: u32, wparam: u32) -> GuestMessage {
        GuestMessage { hwnd, message, wparam, lparam: user::key_lparam(wparam & 0xFF) | 1 << 29 }
    }

    #[test]
    fn alt_and_a_mnemonic_press_the_shown_control_of_a_window_driven_by_is_dialog_message() {
        // #36: WiX's installer window is a plain window (not a dialog)
        // that shows and hides pages of controls; its message loop hands
        // every message to IsDialogMessage. "&Close" is on several pages.
        let ctx = with_controls();
        let mut program = Program::default();
        ctx.shared.borrow_mut().gui.windows.push(crate::win32::GuestWindow { hwnd: 0x20, wndproc: PROGRAM_PROC, visible: true, width: 500, height: 400, ..Default::default() });
        add_children(
            &ctx,
            0x20,
            &[
                (0x21, "Button", WS_TABSTOP, "&Close", 10, false), // another page's
                (0x22, "Button", WS_TABSTOP, "&Install", 11, true),
                (0x23, "Button", WS_TABSTOP | 3, "I &agree", 12, true), // BS_AUTOCHECKBOX
                (0x24, "Button", WS_TABSTOP, "&Close", 13, true),
                (0x25, "Static", 0, "&Name:", 14, true),
                (0x26, "Edit", WS_TABSTOP, "", 15, true),
                (0x27, "Button", WS_TABSTOP | 0x0800_0000, "&Uninstall", 16, true),
            ],
        );
        ctx.shared.borrow_mut().gui.windows.iter_mut().find(|w| w.hwnd == 0x27).unwrap().disabled = true;
        ctx.shared.borrow_mut().gui.focus_hwnd = 0x22;

        // Alt+C: the "&Close" on show is pressed and takes the focus.
        assert!(is_dialog_message(&ctx, &mut program, 0x20, key(0x22, WM_SYSCHAR, 'c' as u32)));
        assert_eq!(program.commands(), [(0x20, 13, BN_CLICKED, 0x24)]);
        assert_eq!(ctx.shared.borrow().gui.focus_hwnd, 0x24);
        // Alt+A ticks the check box.
        assert!(is_dialog_message(&ctx, &mut program, 0x20, key(0x24, WM_SYSCHAR, 'A' as u32)));
        assert_eq!(program.commands(), [(0x20, 12, BN_CLICKED, 0x23)]);
        assert_eq!(ctx.shared.borrow().gui.window(0x23).unwrap().control.check, 1);
        // A label's mnemonic: the focus goes to the control after it.
        assert!(is_dialog_message(&ctx, &mut program, 0x20, key(0x23, WM_SYSCHAR, 'n' as u32)));
        assert_eq!(ctx.shared.borrow().gui.focus_hwnd, 0x26);
        assert!(program.commands().is_empty());
        // A disabled button's mnemonic, or no control's: nothing pressed
        // (DefWindowProc gets the WM_SYSCHAR: the menu bar's).
        assert!(is_dialog_message(&ctx, &mut program, 0x20, key(0x26, WM_SYSCHAR, 'u' as u32)));
        assert!(is_dialog_message(&ctx, &mut program, 0x20, key(0x26, WM_SYSCHAR, 'z' as u32)));
        assert!(program.commands().is_empty());
        // Without Alt, a letter is a mnemonic unless the focused control
        // takes characters: not in the edit box, but from a button.
        assert!(is_dialog_message(&ctx, &mut program, 0x20, GuestMessage { hwnd: 0x26, message: WM_CHAR, wparam: 'i' as u32, lparam: 0x0017_0001 }));
        assert!(program.commands().is_empty());
        assert_eq!(ctx.shared.borrow().gui.window(0x26).unwrap().text, b"i");
        ctx.shared.borrow_mut().gui.focus_hwnd = 0x23;
        assert!(is_dialog_message(&ctx, &mut program, 0x20, GuestMessage { hwnd: 0x23, message: WM_CHAR, wparam: 'i' as u32, lparam: 0x0017_0001 }));
        assert_eq!(program.commands(), [(0x20, 11, BN_CLICKED, 0x22)]);
    }

    /// #691: IsDialogMessageA's character is in the code page (what
    /// GetMessageA gave), IsDialogMessageW's UTF-16: a mnemonic the code
    /// page has (Ž, 0x8E in 1252) is pressed from either, as on Windows.
    #[test]
    fn a_mnemonic_in_the_code_page_is_pressed_from_is_dialog_message_a_and_w() {
        let ctx = with_controls();
        let mut program = Program::default();
        ctx.shared.borrow_mut().gui.windows.push(crate::win32::GuestWindow { hwnd: 0x20, wndproc: PROGRAM_PROC, visible: true, width: 500, height: 400, ..Default::default() });
        add_children(&ctx, 0x20, &[(0x21, "Button", WS_TABSTOP, "&\u{17D}eton", 10, true), (0x22, "Button", WS_TABSTOP, "&Other", 11, true)]);
        ctx.shared.borrow_mut().gui.focus_hwnd = 0x22;
        // ž (0x9E) and Ž (0x8E) as IsDialogMessageA has them, and ž as
        // IsDialogMessageW has it.
        for ch in [0x9E, 0x8E, 0x017E] {
            assert!(is_dialog_message(&ctx, &mut program, 0x20, key(0x22, WM_SYSCHAR, ch)));
            assert_eq!(program.commands(), [(0x20, 10, BN_CLICKED, 0x21)], "{ch:#x}");
            ctx.shared.borrow_mut().gui.focus_hwnd = 0x22;
        }
    }

    #[test]
    fn a_dialog_erases_with_the_brush_it_answers_wm_ctlcolordlg() {
        // Notepad++'s installer (NSIS with Modern UI): its wizard pages
        // answer WM_CTLCOLORDLG with a white brush, and DefDlgProc's
        // WM_ERASEBKGND fills the dialog with it, not with the class's
        // grey. A dialog that answers nothing leaves that to the class.
        struct Page {
            memory: Sparse,
            brush: u32,
            asked: Vec<(u32, u32, u32)>,
        }
        impl GuestMemory for Page {
            fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
                self.memory.read_bytes(va, len)
            }
            fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
                self.memory.write_bytes(va, bytes)
            }
            fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
                self.memory.write_u32(va, value)
            }
            fn call_guest(&mut self, func: u32, args: &[u32]) -> Option<u32> {
                assert_eq!(func, PROGRAM_PROC);
                if args[1] == WM_CTLCOLORDLG {
                    self.asked.push((args[0], args[2], args[3]));
                    return Some(self.brush);
                }
                Some(0)
            }
        }
        let ctx = with_controls();
        let mut page = Page { memory: Sparse::default(), brush: 0, asked: Vec::new() };
        ctx.shared.borrow_mut().gui.windows.push(crate::win32::GuestWindow { hwnd: 0x30, class: "#32770".into(), wndproc: DEF_DLG_PROC, dlg_proc: PROGRAM_PROC, visible: true, width: 4, height: 3, ..Default::default() });
        // A 4x3 memory bitmap that starts black, and a DC on it.
        let target = ctx.shared.borrow_mut().gdi.insert(gdi::GdiObject::Bitmap(gdi::Bitmap { surface: gfx::Surface::new(4, 3, 24), dib: None }));
        let call = |memory: &mut Page, name: &str, args: &[u32]| gdi::dispatch(&ctx, memory, &crate::kernel::pe::ImportName::ByName(name.into()), args).unwrap().value;
        let hdc = call(&mut page, "CreateCompatibleDC", &[0]);
        call(&mut page, "SelectObject", &[hdc, target]);
        page.brush = call(&mut page, "CreateSolidBrush", &[0x00FF_FFFF]);
        assert_ne!(page.brush, 0);
        assert_eq!(def_dlg_proc(&ctx, &mut page, 0x30, WM_ERASEBKGND, hdc, 0), 1, "erased");
        assert_eq!(page.asked, [(0x30, hdc, 0x30)], "asked once: the DC and the dialog itself");
        let pixels: Vec<Option<u32>> = {
            let shared = ctx.shared.borrow();
            let s = shared.gdi.bitmap_surface(target).unwrap();
            (0..3).flat_map(|y| (0..4).map(move |x| (x, y))).map(|(x, y)| s.get(x, y)).collect()
        };
        assert_eq!(pixels, [Some(0xFFFFFF); 12], "the whole client area, in the dialog's brush");
    }

    #[test]
    fn mnemonics_skip_doubled_ampersands() {
        assert_eq!(mnemonic_of("Fish && &Chips"), Some('C'));
        assert_eq!(mnemonic_of("R&&D"), None);
        assert_eq!(mnemonic_of("&close"), Some('C'));
        assert_eq!(mnemonic_of("trailing &"), None);
    }

    #[test]
    fn enter_presses_the_default_button_from_a_control_that_does_not_take_it() {
        // #36: NSIS's wizard is a dialog with its pages as dialogs inside
        // it (DS_CONTROL); Enter on the last page's check box presses
        // Finish (IDOK, the wizard's BS_DEFPUSHBUTTON), though nsDialogs
        // hands its messages to IsDialogMessage for the page.
        let ctx = with_controls();
        let mut program = Program::default();
        ctx.shared.borrow_mut().gui.windows.push(crate::win32::GuestWindow { hwnd: 0x30, class: "#32770".into(), wndproc: DEF_DLG_PROC, dlg_proc: PROGRAM_PROC, visible: true, width: 500, height: 400, ..Default::default() });
        add_children(&ctx, 0x30, &[(0x31, "Page", DS_CONTROL, "", 0, true), (0x32, "Button", WS_TABSTOP | 1, "&Finish", 1, true), (0x33, "Button", WS_TABSTOP, "Cancel", 2, true)]);
        {
            let mut shared = ctx.shared.borrow_mut();
            let page = shared.gui.windows.iter_mut().find(|w| w.hwnd == 0x31).unwrap();
            page.wndproc = DEF_DLG_PROC;
            page.dlg_proc = PROGRAM_PROC;
        }
        add_children(
            &ctx,
            0x31,
            &[
                (0x34, "Button", WS_TABSTOP | 3, "&Run Notepad++", 1200, true),
                (0x35, "Edit", WS_TABSTOP | 0x4, "", 1201, true),           // ES_MULTILINE
                (0x36, "Edit", WS_TABSTOP | 0x4 | 0x1000, "", 1202, true), // and ES_WANTRETURN
            ],
        );
        let enter = |hwnd: u32| GuestMessage { hwnd, message: WM_KEYDOWN, wparam: 0x0D, lparam: user::key_lparam(0x0D) };
        ctx.shared.borrow_mut().gui.focus_hwnd = 0x34;
        assert!(is_dialog_message(&ctx, &mut program, 0x31, enter(0x34)));
        assert_eq!(program.commands(), [(0x30, 1, BN_CLICKED, 0x32)], "Finish, from the check box");
        // From a multi-line edit box without ES_WANTRETURN too; with it the
        // box takes the Enter.
        ctx.shared.borrow_mut().gui.focus_hwnd = 0x35;
        assert!(is_dialog_message(&ctx, &mut program, 0x30, enter(0x35)));
        assert_eq!(program.commands(), [(0x30, 1, BN_CLICKED, 0x32)]);
        ctx.shared.borrow_mut().gui.focus_hwnd = 0x36;
        assert!(is_dialog_message(&ctx, &mut program, 0x30, enter(0x36)));
        assert!(program.commands().is_empty());
        // Escape from either is the dialog's: Cancel (#532: a control
        // wanting it, DLGC_WANTMESSAGE, would take it).
        let escape = |hwnd: u32| GuestMessage { hwnd, message: WM_KEYDOWN, wparam: 0x1B, lparam: user::key_lparam(0x1B) };
        assert!(is_dialog_message(&ctx, &mut program, 0x30, escape(0x36)));
        assert_eq!(program.commands(), [(0x30, 2, BN_CLICKED, 0x33)]);
        // A focused push button is pressed itself.
        ctx.shared.borrow_mut().gui.focus_hwnd = 0x33;
        assert!(is_dialog_message(&ctx, &mut program, 0x30, enter(0x33)));
        assert_eq!(program.commands(), [(0x30, 2, BN_CLICKED, 0x33)]);
        // A disabled default button is not.
        ctx.shared.borrow_mut().gui.focus_hwnd = 0x34;
        ctx.shared.borrow_mut().gui.windows.iter_mut().find(|w| w.hwnd == 0x32).unwrap().disabled = true;
        assert!(is_dialog_message(&ctx, &mut program, 0x30, enter(0x34)));
        assert!(program.commands().is_empty());
        // DM_SETDEFID moves the default (and its look).
        assert_eq!(send(&ctx, &mut program, 0x30, DM_SETDEFID, 2, 0), 1);
        assert_eq!(send(&ctx, &mut program, 0x30, DM_GETDEFID, 0, 0), make_long(2, DC_HASDEFID as i32));
        assert_eq!(window_style(&ctx, 0x32) & 0xF, 0, "Finish: BS_PUSHBUTTON now");
        assert_eq!(window_style(&ctx, 0x33) & 0xF, 1, "Cancel: BS_DEFPUSHBUTTON");
        assert!(is_dialog_message(&ctx, &mut program, 0x30, enter(0x34)));
        assert_eq!(program.commands(), [(0x30, 2, BN_CLICKED, 0x33)]);
    }

    /// UTF-16 of `text` and its terminator.
    fn wide_z(text: &str) -> Vec<u8> {
        text.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect()
    }

    /// A dialog template of `style`, 100 x 60 dialog units, naming `font`
    /// (points, weight, italic, charset, face; DLGTEMPLATE keeps the
    /// points and face only) when given, with one push button, id 1,
    /// "OK", at (7, 7), 50 x 14. A DLGTEMPLATEEX when `extended`.
    fn dialog_template(style: u32, extended: bool, font: Option<(u16, u16, u8, u8, &str)>) -> Vec<u8> {
        let mut t = Vec::new();
        let style = if font.is_some() { style | DS_SETFONT } else { style };
        if extended {
            t.extend_from_slice(&1u16.to_le_bytes());
            t.extend_from_slice(&0xFFFFu16.to_le_bytes());
            t.extend_from_slice(&0u32.to_le_bytes()); // helpID
            t.extend_from_slice(&0u32.to_le_bytes()); // exStyle
            t.extend_from_slice(&style.to_le_bytes());
        } else {
            t.extend_from_slice(&style.to_le_bytes());
            t.extend_from_slice(&0u32.to_le_bytes());
        }
        for value in [1u16, 0, 0, 100, 60, 0, 0] {
            t.extend_from_slice(&value.to_le_bytes()); // items, x, y, cx, cy, menu, class
        }
        t.extend(wide_z("Setup"));
        if let Some((points, weight, italic, charset, face)) = font {
            t.extend_from_slice(&points.to_le_bytes());
            if extended {
                t.extend_from_slice(&weight.to_le_bytes());
                t.extend_from_slice(&[italic, charset]);
            }
            t.extend(wide_z(face));
        }
        while t.len() % 4 != 0 {
            t.push(0);
        }
        if extended {
            t.extend_from_slice(&0u32.to_le_bytes()); // helpID
            t.extend_from_slice(&0u32.to_le_bytes()); // exStyle
            t.extend_from_slice(&0x5001_0001u32.to_le_bytes()); // BS_DEFPUSHBUTTON
        } else {
            t.extend_from_slice(&0x5001_0001u32.to_le_bytes());
            t.extend_from_slice(&0u32.to_le_bytes());
        }
        for value in [7u16, 7, 50, 14] {
            t.extend_from_slice(&value.to_le_bytes());
        }
        if extended {
            t.extend_from_slice(&1u32.to_le_bytes());
        } else {
            t.extend_from_slice(&1u16.to_le_bytes());
        }
        t.extend_from_slice(&0xFFFFu16.to_le_bytes());
        t.extend_from_slice(&0x0080u16.to_le_bytes()); // Button
        t.extend(wide_z("OK"));
        t.extend_from_slice(&0u16.to_le_bytes()); // no creation data
        t
    }

    fn parsed(bytes: &[u8]) -> DialogTemplate {
        let mut memory = Sparse::default();
        memory.write_bytes(0x1000, bytes).unwrap();
        parse_template(&mut memory, 0x1000).unwrap()
    }

    /// #510: DS_SETFONT's font is read from both template formats (the
    /// point size and face of a DLGTEMPLATE; DLGTEMPLATEEX's weight,
    /// italic and charset too), and the controls after it still are.
    #[test]
    fn a_dialog_template_names_its_font() {
        let plain = parsed(&dialog_template(DS_SHELLFONT, false, Some((8, 0, 0, 0, "MS Shell Dlg"))));
        assert_eq!(plain.font, Some(TemplateFont { point_size: 8, weight: 0, italic: false, charset: 1, face: b"MS Shell Dlg".to_vec() }));
        let extended = parsed(&dialog_template(DS_SETFONT, true, Some((9, 700, 1, 0xEE, "Segoe UI"))));
        assert_eq!(extended.font, Some(TemplateFont { point_size: 9, weight: 700, italic: true, charset: 0xEE, face: b"Segoe UI".to_vec() }));
        for template in [&plain, &extended] {
            assert_eq!((template.cx, template.cy, template.title.as_slice()), (100, 60, &b"Setup"[..]));
            let item = &template.items[0];
            assert_eq!((item.class.as_str(), item.id, item.x, item.y, item.cx, item.cy, item.title.as_slice()), ("Button", 1, 7, 7, 50, 14, &b"OK"[..]));
        }
        assert_eq!(parsed(&dialog_template(0, false, None)).font, None, "no DS_SETFONT");
        assert_eq!(parsed(&dialog_template(0, false, None)).items[0].id, 1);
    }

    /// #510: the LOGFONT a template's font makes, as Windows' dialog
    /// manager creates it at 96 dpi: DS_SHELLFONT's "MS Shell Dlg" is "MS
    /// Shell Dlg 2" (Tahoma), plain DS_SETFONT's stays "MS Shell Dlg"
    /// (Microsoft Sans Serif); 8 points are an em of 11 pixels, 9 of 12;
    /// 0x7FFF points ask for the message font.
    #[test]
    fn a_template_font_is_the_logfont_windows_makes_of_it() {
        let font = |points: u16, weight: u16, face: &str| TemplateFont { point_size: points, weight, italic: false, charset: 1, face: face.as_bytes().to_vec() };
        let shell = template_logfont(DS_SHELLFONT | 0x80, &font(8, 0, "MS Shell Dlg"));
        assert_eq!((shell.face.as_slice(), shell.height, shell.weight, shell.charset), (&b"MS Shell Dlg 2"[..], -11, 0, 1));
        assert_eq!(template_logfont(DS_SHELLFONT, &font(8, 0, "ms shell dlg")).face, b"MS Shell Dlg 2");
        assert_eq!(template_logfont(DS_SETFONT, &font(8, 0, "MS Shell Dlg")).face, b"MS Shell Dlg", "without DS_FIXEDSYS");
        assert_eq!(template_logfont(DS_SHELLFONT, &font(8, 0, "Tahoma")).face, b"Tahoma", "only MS Shell Dlg is mapped");
        let segoe = template_logfont(DS_SHELLFONT, &font(9, 400, "Segoe UI"));
        assert_eq!((segoe.face.as_slice(), segoe.height, segoe.weight), (&b"Segoe UI"[..], -12, 400));
        assert_eq!(template_logfont(DS_SETFONT, &font(10, 0, "MS Sans Serif")).height, -13);
        assert!(usable_template_font(&font(8, 0, "MS Shell Dlg")) && usable_template_font(&font(0x7FFF, 0, "")));
        assert!(!usable_template_font(&font(0x52A0, 400, "")), "IrfanView's setup");
        assert!(!usable_template_font(&font(8, 400, "")) && !usable_template_font(&font(0, 400, "Tahoma")));
        let message = template_logfont(DS_SETFONT, &font(0x7FFF, 0, "MS Shell Dlg"));
        assert_eq!((message.face.as_slice(), message.height, message.weight), (&b"Segoe UI"[..], -12, 400));
    }

    /// #510, #544: a font's dialog base units, as GdiGetCharDimensions
    /// measures them: Tahoma 8 (Wine's, with Tahoma's metrics) is 6 x 13,
    /// as Windows' MS Shell Dlg 2 8 is; MS Sans Serif 8 and plain MS Shell
    /// Dlg 8 (Wine's MS Sans Serif, with the widths of Windows') are 6 x
    /// 13 as on Windows; Segoe UI 9 (Selawik) is 7 x 16.
    #[test]
    fn a_dialog_font_gives_the_base_units_windows_measures() {
        let ctx = ApiContext::default();
        let units = |face: &str, height: i32| {
            let handle = font_handle(&ctx, face, height);
            font_base_units(&ctx.shared.borrow(), handle)
        };
        assert_eq!(units("MS Shell Dlg 2", -11), (6, 13));
        assert_eq!(units("Tahoma", -11), (6, 13));
        assert_eq!(units("MS Shell Dlg", -11), (6, 13));
        assert_eq!(units("MS Sans Serif", -11), (6, 13));
        // The system font: 8 x 16 at 96 dpi.
        assert_eq!(units("System", 16), (8, 16));
        assert_eq!(base_units(), (8, 16));
        assert_eq!(units("Segoe UI", -12), (7, 16));
        // The rounding of MapDialogRect (MulDiv): half away from zero.
        assert_eq!(map_dialog_units(7, 7, (6, 13)), (11, 11));
        assert_eq!(map_dialog_units(50, 14, (6, 13)), (75, 23));
        assert_eq!(map_dialog_units(50, 14, (7, 16)), (88, 28));
        assert_eq!(map_dialog_units(-7, -7, (6, 13)), (-11, -11));
    }

    /// #510: a check box's and a group box's labels, and a list box's
    /// items, are drawn in the control's TrueType font (a dialog in
    /// Tahoma gives them theirs), as wide as GDI measures them in it; in a
    /// raster font (MS Sans Serif) they keep the bitmap face.
    #[test]
    fn check_boxes_group_boxes_and_list_boxes_draw_in_their_truetype_font() {
        let label = "Mmmmmmmmmm";
        for face in ["MS Shell Dlg 2", "MS Sans Serif"] {
            let ctx = ApiContext::default();
            let mut memory = Sparse::default();
            let font = font_handle(&ctx, face, -11);
            ctx.shared.borrow_mut().gui.windows.push(crate::win32::GuestWindow { hwnd: 0x20, visible: true, width: 300, height: 200, ..Default::default() });
            for (hwnd, class, style, y, height) in [(0x31, "Button", 3, 10, 15), (0x32, "Button", 7, 40, 40), (0x33, "ListBox", 0x40, 100, 60)] {
                ctx.shared.borrow_mut().gui.windows.push(crate::win32::GuestWindow {
                    hwnd,
                    parent: 0x20,
                    class: class.into(),
                    title: label.into(),
                    style: WS_CHILD | WS_VISIBLE | style,
                    x: 10,
                    y,
                    width: 250,
                    height,
                    font,
                    visible: true,
                    ..Default::default()
                });
            }
            listbox_proc(&ctx, &mut memory, 0x33, WM_CREATE, 0, 0);
            memory.write_bytes(0x1000, &[label.as_bytes(), b"\0"].concat()).unwrap();
            listbox_proc(&ctx, &mut memory, 0x33, 0x0180, 0, 0x1000); // LB_ADDSTRING
            let get_dc = |memory: &mut Sparse, hwnd: u32| crate::win32::user::dispatch(&ctx, memory, &crate::kernel::pe::ImportName::ByName("GetDC".into()), &[hwnd], 0).unwrap().value;
            let (hdc, list_dc) = (get_dc(&mut memory, 0x31), get_dc(&mut memory, 0x33));
            paint_button(&ctx, &mut memory, 0x31, hdc);
            let group_dc = get_dc(&mut memory, 0x32);
            paint_button(&ctx, &mut memory, 0x32, group_dc);
            listbox_paint(&ctx, &mut memory, 0x33, list_dc);
            // How wide the label is in the font (TrueType) or in the bitmap face.
            let truetype = control_truetype(&ctx, 0x31);
            assert_eq!(truetype, face == "MS Shell Dlg 2");
            let width = if truetype { gdi::text_extent(&ctx, hdc, label.as_bytes()).0 } else { user::text_width(label.as_bytes()) };
            if truetype {
                assert!((width - user::text_width(label.as_bytes())).abs() > 6, "{width}: the faces differ in width");
            }
            let shared = ctx.shared.borrow();
            let surface = shared.gdi.surfaces.get(&0x20).unwrap();
            // The rightmost dark (text) pixel in rows top..bottom, right of `from`.
            let right = |from: i32, top: i32, bottom: i32| {
                (from..300).rev().find(|&x| (top..bottom).any(|y| surface.get(x, y).is_some_and(|c| (c >> 16 & 0xFF) + (c >> 8 & 0xFF) + (c & 0xFF) < 300)))
            };
            // The check box's label starts 17 pixels in; the group box's 9; the list's items 2.
            for (name, left, top, bottom) in [("check box", 10 + 17, 10, 25), ("group box", 10 + 9, 40, 40 + 12), ("list box", 10 + 2, 100, 100 + 14)] {
                let end = right(left + 1, top, bottom).unwrap_or(0);
                assert!((left + width - 4..=left + width).contains(&end), "{face}: {name}'s text ends at {end}, {width} pixels from {left}");
            }
        }
    }

    /// #700: a sorted list box (LBS_SORT) puts each LB_ADDSTRING where
    /// Windows' does, in CompareStringW(NORM_IGNORECASE)'s order: symbols
    /// before letters, "a" before "B", an accented letter beside its
    /// letter, hyphens counting last; after the items equal to it.
    #[test]
    fn a_sorted_list_box_sorts_as_compare_string() {
        let ctx = ApiContext::default();
        let mut memory = Sparse::default();
        ctx.shared.borrow_mut().gui.windows.push(crate::win32::GuestWindow { hwnd: 0x30, class: "ListBox".into(), style: WS_CHILD | 0x2 | 0x40, width: 100, height: 100, visible: true, ..Default::default() });
        let added: [&[u8]; 11] = [b"file2", b"B", b"\xC9cole", b"_a", b"co-op", b"a", b"coop", b"file10", b"Ecole", b"egg", b"A"];
        for text in added {
            memory.write_bytes(0x1000, &[text, b"\0"].concat()).unwrap();
            listbox_proc(&ctx, &mut memory, 0x30, 0x0180, 0, 0x1000); // LB_ADDSTRING
        }
        let items: Vec<Vec<u8>> = ctx.shared.borrow().gui.window(0x30).unwrap().control.items.iter().map(|(t, _, _)| t.clone()).collect();
        let expected: [&[u8]; 11] = [b"_a", b"a", b"A", b"B", b"coop", b"co-op", b"Ecole", b"\xC9cole", b"egg", b"file10", b"file2"];
        assert_eq!(items, expected.map(<[u8]>::to_vec));
    }

    /// #557, #558: WinForms' ComboBox is a window of its own class
    /// (`WindowsForms10.COMBOBOX.app...`, a managed procedure passing on
    /// to the combo's through CallWindowProc) in CBS_DROPDOWNLIST (3),
    /// whose bit 2 is LBS_SORT's: taken for a list box, its CB_ADDSTRINGs
    /// were sorted, and its WS_VSCROLL drew a bar beside its field. The
    /// combo's procedure makes it a combo: it keeps the order items come
    /// in unless CBS_SORT (0x100), CB_SETCURSEL shows the item its list
    /// highlights, and it has no scroll bar of its own.
    #[test]
    fn a_superclassed_drop_down_list_combo_keeps_its_items_in_order() {
        let ctx = ApiContext::default();
        let mut memory = Sparse::default();
        for (hwnd, sort) in [(0x31, 0), (0x32, 0x100)] {
            // WS_VSCROLL | CBS_HASSTRINGS | CBS_AUTOHSCROLL | CBS_DROPDOWNLIST.
            let style = WS_CHILD | user::WS_VSCROLL | 0x200 | 0x40 | 3 | sort;
            ctx.shared.borrow_mut().gui.windows.push(crate::win32::GuestWindow { hwnd, class: "WindowsForms10.COMBOBOX.app.0.141b42a_r8_ad1".into(), style, width: 220, height: 21, visible: true, ..Default::default() });
            assert_eq!(combo_proc(&ctx, &mut memory, hwnd, 0x0146, 0, 0), 0); // CB_GETCOUNT: its first message
            for (at, text) in [(0x1000, "Wil mm\0"), (0x1100, "Second item\0"), (0x1200, "Third\0")] {
                memory.write_bytes(at, text.as_bytes()).unwrap();
                combo_proc(&ctx, &mut memory, hwnd, 0x0143, 0, at); // CB_ADDSTRING
            }
            assert_eq!(combo_proc(&ctx, &mut memory, hwnd, 0x014E, 0, 0), 0); // CB_SETCURSEL
        }
        let state = |hwnd: u32| {
            let shared = ctx.shared.borrow();
            let w = shared.gui.window(hwnd).unwrap();
            // (Its items and selection are its list window's, #861.)
            let list = shared.gui.window(w.control.combo_list).unwrap();
            let items: Vec<String> = list.control.items.iter().map(|(t, _, _)| String::from_utf8_lossy(t).into_owned()).collect();
            (items, list.control.selected, String::from_utf8_lossy(&w.text).into_owned())
        };
        assert_eq!(state(0x31), (vec!["Wil mm".into(), "Second item".into(), "Third".into()], 0, "Wil mm".into()), "in the order added");
        assert_eq!(state(0x32), (vec!["Second item".into(), "Third".into(), "Wil mm".into()], 0, "Second item".into()), "CBS_SORT");
        let window = ctx.shared.borrow().gui.window(0x31).cloned().unwrap();
        assert_eq!(user::nc_insets(&window).2, 0, "no scroll bar beside the field");
    }

    /// #569: a drop-down combo box's field is as high as its font's cell
    /// and two pixels (CB_GETITEMHEIGHT -1), its window the field and a
    /// 3-pixel frame above and below: 21 pixels for MS Sans Serif or
    /// Tahoma 8, taller for a larger font or the System font. WM_SETFONT
    /// closes it to the new field, and CB_SETITEMHEIGHT -1 sets the field.
    #[test]
    fn a_combo_boxs_field_is_as_high_as_its_font() {
        let ctx = ApiContext::default();
        let mut memory = Sparse::default();
        let combo = 0x31;
        ctx.shared.borrow_mut().gui.windows.push(crate::win32::GuestWindow { hwnd: 0x30, class: "Dialog".into(), width: 400, height: 300, visible: true, ..Default::default() });
        ctx.shared.borrow_mut().gui.windows.push(crate::win32::GuestWindow { hwnd: combo, parent: 0x30, class: "ComboBox".into(), style: WS_CHILD | WS_VISIBLE | 3, width: 250, height: 200, visible: true, ..Default::default() });
        let height = |ctx: &ApiContext| ctx.shared.borrow().gui.window(combo).unwrap().height;
        // No WM_SETFONT: the System font (as before a dialog's font comes).
        let system = gfx::system_face().height;
        assert_eq!(combo_proc(&ctx, &mut memory, combo, 0x0154, u32::MAX, 0), (system + 2) as u32, "CB_GETITEMHEIGHT -1");
        assert_eq!(combo_closed_height(&ctx, 0), system + 8, "a combo being made");
        for (face, size) in [("MS Sans Serif", -11), ("MS Shell Dlg 2", -11)] {
            let font = font_handle(&ctx, face, size);
            combo_proc(&ctx, &mut memory, combo, WM_SETFONT, font, 0);
            assert_eq!(combo_proc(&ctx, &mut memory, combo, 0x0154, u32::MAX, 0), 15, "{face}: CB_GETITEMHEIGHT -1");
            assert_eq!(height(&ctx), 21, "{face}: closed to its field");
        }
        let large = font_handle(&ctx, "MS Shell Dlg 2", -20);
        let cell = crate::win32::ttfont::handle_font(&ctx.shared.borrow(), large).unwrap().text_metrics().height;
        assert!(cell > 13);
        combo_proc(&ctx, &mut memory, combo, WM_SETFONT, large, 0);
        assert_eq!(combo_proc(&ctx, &mut memory, combo, 0x0154, u32::MAX, 0), (cell + 2) as u32);
        assert_eq!(height(&ctx), cell + 8, "a larger font, a taller field");
        // CB_SETITEMHEIGHT -1: the field's height, the combo closes to it.
        assert_eq!(combo_proc(&ctx, &mut memory, combo, 0x0153, u32::MAX, 30), 0);
        assert_eq!(combo_proc(&ctx, &mut memory, combo, 0x0154, u32::MAX, 0), 30);
        assert_eq!(height(&ctx), 36);
        assert_eq!(combo_proc(&ctx, &mut memory, combo, 0x0153, u32::MAX, 0), u32::MAX, "CB_ERR");
        assert_eq!(height(&ctx), 36);
    }

    /// The list window of the combo box `combo`, given `items`, its second
    /// selected, dropped (CB_SHOWDROPDOWN) and painted.
    fn drop_list_of(ctx: &ApiContext, memory: &mut Sparse, combo: u32, items: &[&str]) -> u32 {
        let popup = list_of(ctx, combo);
        assert_ne!(popup, combo, "the combo has a list window");
        if let Some(list) = ctx.shared.borrow_mut().gui.window_mut(popup) {
            list.control.items = items.iter().map(|t| (t.as_bytes().to_vec(), 0, Vec::new())).collect();
        }
        combo_proc(ctx, memory, combo, 0x014E, 1, 0);
        combo_proc(ctx, memory, combo, 0x014F, 1, 0);
        assert_eq!(combo_proc(ctx, memory, combo, 0x0157, 0, 0), 1, "CB_GETDROPPEDSTATE");
        assert_eq!(ctx.shared.borrow().gui.capture, popup, "the dropped list has the mouse");
        listbox_proc(ctx, memory, popup, WM_PAINT, 0, 0);
        popup
    }

    /// #546: a combo box's drop-down list draws its items in the combo's
    /// TrueType font (a dialog's Tahoma), as wide as GDI measures them,
    /// in rows as high as the font's cell (CB_GETITEMHEIGHT), and a point
    /// picks the row under it; a raster font keeps the bitmap face and
    /// the list box's 14-pixel rows.
    #[test]
    fn a_combo_boxs_drop_down_list_draws_in_its_truetype_font() {
        let label = "Mmmmmmmmmm";
        for face in ["MS Shell Dlg 2", "MS Sans Serif"] {
            let ctx = ApiContext::default();
            let mut memory = Sparse::default();
            let font = font_handle(&ctx, face, -11);
            let combo = 0x31;
            ctx.shared.borrow_mut().gui.windows.push(crate::win32::GuestWindow { hwnd: combo, class: "ComboBox".into(), style: WS_CHILD | WS_VISIBLE | 3, width: 250, height: 21, font, visible: true, control: crate::win32::ControlState { drop_height: 120, ..Default::default() }, ..Default::default() });
            let truetype = crate::win32::ttfont::handle_font(&ctx.shared.borrow(), font);
            assert_eq!(truetype.is_some(), face == "MS Shell Dlg 2");
            let height = combo_list_item_height(&ctx, combo);
            match &truetype {
                Some(font) => assert_eq!(height, font.text_metrics().height, "{face}: the font's cell"),
                None => assert_eq!(height, LB_ITEM_HEIGHT),
            }
            assert_eq!(combo_proc(&ctx, &mut memory, combo, 0x0154, 0, 0), height as u32, "CB_GETITEMHEIGHT");
            let popup = drop_list_of(&ctx, &mut memory, combo, &[label, "Two", "Three"]);
            {
                let shared = ctx.shared.borrow();
                let list = shared.gui.window(popup).unwrap();
                assert_eq!((list.width, list.height, list.visible), (250, 3 * height + 2, true), "{face}: three rows in its border");
                assert_eq!([lb_row_at(list, 0), lb_row_at(list, height - 1), lb_row_at(list, height), lb_row_at(list, 3 * height)], [0, 0, 1, -1]);
            }
            let width = match &truetype {
                Some(font) => font.ansi_width(label.as_bytes()),
                None => user::text_width(label.as_bytes()),
            };
            if truetype.is_some() {
                assert!((width - user::text_width(label.as_bytes())).abs() > 6, "{width}: the faces differ in width");
            }
            let shared = ctx.shared.borrow();
            let surface = shared.gdi.surfaces.get(&popup).unwrap();
            // The second row is highlighted from 1 + height for height rows.
            let highlight = sys_color(13);
            assert_eq!(surface.get(200, 1 + height), Some(highlight), "{face}");
            assert_eq!(surface.get(200, height + height), Some(highlight), "{face}");
            assert_ne!(surface.get(200, height), Some(highlight), "{face}");
            assert_ne!(surface.get(200, 1 + 2 * height), Some(highlight), "{face}");
            // The first item's text ends where its width in the font says.
            let end = (4..249).rev().find(|&x| (1..1 + height).any(|y| surface.get(x, y).is_some_and(|c| (c >> 16 & 0xFF) + (c >> 8 & 0xFF) + (c & 0xFF) < 300))).unwrap_or(0);
            assert!((3 + width - 4..=3 + width).contains(&end), "{face}: the item ends at {end}, {width} pixels from 3");
        }
    }

    /// #549 with #546: a combo box never sent WM_SETFONT drops down its
    /// list in the System font, as Windows' does: no TrueType face, rows
    /// of the System face's 16 pixels (CB_GETITEMHEIGHT), its items as
    /// wide as that face measures them.
    #[test]
    fn a_combo_box_with_no_font_drops_down_its_list_in_the_system_font() {
        let label = "Mmmmmmmmmm";
        let ctx = ApiContext::default();
        let mut memory = Sparse::default();
        let combo = 0x31;
        ctx.shared.borrow_mut().gui.windows.push(crate::win32::GuestWindow { hwnd: combo, class: "ComboBox".into(), style: WS_CHILD | WS_VISIBLE | 3, width: 250, height: 21, visible: true, control: crate::win32::ControlState { drop_height: 120, ..Default::default() }, ..Default::default() });
        let system = gfx::system_face();
        assert!(combo_list_font(&ctx, combo).is_none(), "the System font is raster");
        let height = combo_list_item_height(&ctx, combo);
        assert_eq!(height, system.height.max(LB_ITEM_HEIGHT));
        assert_eq!(height, 16);
        assert_eq!(combo_proc(&ctx, &mut memory, combo, 0x0154, 0, 0), 16, "CB_GETITEMHEIGHT");
        let popup = drop_list_of(&ctx, &mut memory, combo, &[label, "Two"]);
        assert_eq!(ctx.shared.borrow().gui.window(popup).map(|w| (w.width, w.height)), Some((250, 2 * height + 2)));
        let width = user::text_width_in(system, label.as_bytes());
        assert!(width > user::text_width(label.as_bytes()) + 10, "{width}: wider than MS Sans Serif 8");
        let shared = ctx.shared.borrow();
        let surface = shared.gdi.surfaces.get(&popup).unwrap();
        assert_eq!(surface.get(200, 1 + height), Some(sys_color(13)), "the second row highlighted from 1 + 16");
        assert_ne!(surface.get(200, height), Some(sys_color(13)));
        let end = (4..249).rev().find(|&x| (1..1 + height).any(|y| surface.get(x, y).is_some_and(|c| (c >> 16 & 0xFF) + (c >> 8 & 0xFF) + (c & 0xFF) < 300))).unwrap_or(0);
        assert!((3 + width - 4..=3 + width).contains(&end), "the item ends at {end}, {width} pixels from 3");
    }

    /// #549: a control never sent WM_SETFONT draws in the System font, as
    /// Windows' controls do (a font-less dialog's, #545, or one made with
    /// CreateWindow): its DC gets SYSTEM_FONT, a check box's and group
    /// box's labels and a list box's items are in the System face (16
    /// pixels, bold, 8 x 16 base units), a list box's rows and an edit
    /// control's lines are its 16 pixels, while WM_GETFONT stays 0; a
    /// control given a font (MS Sans Serif 8) keeps it.
    #[test]
    fn a_control_with_no_font_draws_in_the_system_font() {
        let label = "Mmmmmmmmmm";
        let ctx = ApiContext::default();
        let mut memory = Sparse::default();
        let raster = font_handle(&ctx, "MS Sans Serif", -11);
        ctx.shared.borrow_mut().gui.windows.push(crate::win32::GuestWindow { hwnd: 0x20, visible: true, width: 300, height: 200, ..Default::default() });
        for (hwnd, class, style, y, height, font) in [(0x31, "Button", 3, 10, 20, 0), (0x32, "Button", 7, 40, 40, 0), (0x33, "ListBox", 0x40, 100, 60, 0), (0x34, "Button", 3, 170, 20, raster)] {
            ctx.shared.borrow_mut().gui.windows.push(crate::win32::GuestWindow {
                hwnd,
                parent: 0x20,
                class: class.into(),
                title: label.into(),
                style: WS_CHILD | WS_VISIBLE | style,
                x: 10,
                y,
                width: 250,
                height,
                font,
                visible: true,
                ..Default::default()
            });
        }
        let system = gfx::system_face();
        assert!(core::ptr::eq(control_face(&ctx, 0x31), system));
        assert!(!control_truetype(&ctx, 0x31));
        assert_eq!(control_face(&ctx, 0x34).height, 13, "MS Sans Serif 8 keeps its face");
        assert_eq!(button_proc(&ctx, &mut memory, 0x31, WM_GETFONT, 0, 0), 0, "WM_GETFONT stays 0");
        listbox_proc(&ctx, &mut memory, 0x33, WM_CREATE, 0, 0);
        memory.write_bytes(0x1000, &[label.as_bytes(), b"\0"].concat()).unwrap();
        listbox_proc(&ctx, &mut memory, 0x33, 0x0180, 0, 0x1000); // LB_ADDSTRING
        assert_eq!(listbox_proc(&ctx, &mut memory, 0x33, 0x01A1, 0, 0), 16, "LB_GETITEMHEIGHT: the System font's cell");
        let get_dc = |memory: &mut Sparse, hwnd: u32| crate::win32::user::dispatch(&ctx, memory, &crate::kernel::pe::ImportName::ByName("GetDC".into()), &[hwnd], 0).unwrap().value;
        let hdc = get_dc(&mut memory, 0x31);
        paint_button(&ctx, &mut memory, 0x31, hdc);
        assert_eq!(ctx.shared.borrow().gdi.dcs.get(&hdc).unwrap().attrs.font, SYSTEM_FONT, "the DC's font");
        let group_dc = get_dc(&mut memory, 0x32);
        paint_button(&ctx, &mut memory, 0x32, group_dc);
        let list_dc = get_dc(&mut memory, 0x33);
        listbox_paint(&ctx, &mut memory, 0x33, list_dc);
        let width = user::text_width_in(system, label.as_bytes());
        assert!(width > user::text_width(label.as_bytes()) + 10, "{width}: the System face is wider than MS Sans Serif 8");
        let shared = ctx.shared.borrow();
        let surface = shared.gdi.surfaces.get(&0x20).unwrap();
        let dark = |x: i32, y: i32| surface.get(x, y).is_some_and(|c| (c >> 16 & 0xFF) + (c >> 8 & 0xFF) + (c & 0xFF) < 300);
        let right = |from: i32, top: i32, bottom: i32| (from..300).rev().find(|&x| (top..bottom).any(|y| dark(x, y)));
        // The check box's label starts 17 pixels in, the group box's 9, the list's items 2.
        for (name, left, top, bottom) in [("check box", 10 + 17, 10, 30), ("group box", 10 + 9, 40, 40 + 14), ("list box", 10 + 2, 100, 100 + 16)] {
            let end = right(left + 1, top, bottom).unwrap_or(0);
            assert!((left + width - 4..=left + width).contains(&end), "{name}'s text ends at {end}, {width} pixels from {left}");
        }
        drop(shared);
        // An edit control with no font: lines of 16 pixels, measured in the face.
        let font = EditFont::of(&ctx.shared.borrow(), 0);
        assert!(!font.truetype);
        assert_eq!((font.height, font.average, font.width(b"Wil")), (16, 8, system.text_width(b"Wil")));
    }

    /// #549: OTW's own dialogs (message box, file dialog, progress window,
    /// ChooseColor) give themselves and every control in them, nested ones
    /// too, DEFAULT_GUI_FONT, so they keep MS Sans Serif 8 where a
    /// program's control without a font draws in the System font (a
    /// message box's text, laid out in that face, was cut off in Paint);
    /// a control with a font keeps it, other windows are left alone.
    #[test]
    fn otws_own_dialogs_keep_default_gui_font() {
        let ctx = ApiContext::default();
        let raster = font_handle(&ctx, "MS Sans Serif", -11);
        for (hwnd, parent, font) in [(0x10, 0, 0), (0x20, 0x10, 0), (0x21, 0x10, raster), (0x30, 0x20, 0), (0x40, 0, 0), (0x41, 0x40, 0)] {
            ctx.shared.borrow_mut().gui.windows.push(crate::win32::GuestWindow { hwnd, parent, font, class: "Static".into(), ..Default::default() });
        }
        use_default_gui_font(&ctx, 0x10);
        use_default_gui_font(&ctx, 0);
        let font = |hwnd: u32| ctx.shared.borrow().gui.window(hwnd).unwrap().font;
        assert_eq!([font(0x10), font(0x20), font(0x21), font(0x30)], [gdi::DEFAULT_GUI_FONT, gdi::DEFAULT_GUI_FONT, raster, gdi::DEFAULT_GUI_FONT]);
        assert_eq!([font(0x40), font(0x41)], [0, 0], "other windows keep no font");
        assert_eq!(control_face(&ctx, 0x30).height, 13, "MS Sans Serif 8's face");
    }

    /// #714: the file dialogs and message boxes are in the common
    /// dialogs' font, MS Shell Dlg 2 8 (Tahoma): TrueType, so their
    /// Unicode text is drawn whole, not as the bitmap face's '?'. One
    /// font a process; made again if a program deleted it.
    #[test]
    fn otws_common_dialogs_are_in_the_shell_font() {
        let ctx = ApiContext::default();
        for (hwnd, parent) in [(0x10, 0), (0x20, 0x10), (0x30, 0x20)] {
            ctx.shared.borrow_mut().gui.windows.push(crate::win32::GuestWindow { hwnd, parent, class: "Static".into(), ..Default::default() });
        }
        use_shell_font(&ctx, 0x10);
        let font = |hwnd: u32| ctx.shared.borrow().gui.window(hwnd).unwrap().font;
        let shell = shell_dialog_font(&ctx);
        assert_eq!([font(0x10), font(0x20), font(0x30)], [shell; 3]);
        assert_eq!(ctx.shared.borrow().gdi.font(shell).face, b"MS Shell Dlg 2");
        assert_eq!(ctx.shared.borrow().gdi.font(shell).height, -11);
        assert_eq!(font_base_units(&ctx.shared.borrow(), shell), (6, 13), "laid out as MS Sans Serif 8 is");
        ctx.shared.borrow_mut().gdi.objects.remove(&shell);
        assert_ne!(shell_dialog_font(&ctx), shell);
    }

    /// The built-in procedures a dialog and its controls use, and the
    /// program's dialog procedure.
    fn with_dialog_procs() -> ApiContext {
        let procs = [(BUTTON_PROC, "OTW_ButtonProc"), (STATIC_PROC, "OTW_StaticProc"), (EDIT_PROC, "OTW_EditProc"), (DEF_DLG_PROC, "DefDlgProcA")];
        ApiContext {
            builtin: std::rc::Rc::new(procs.iter().map(|&(va, name)| (name.to_string(), va)).collect()),
            procs: std::rc::Rc::new(procs.iter().map(|&(va, name)| (va, name.to_string())).collect()),
            ..ApiContext::default()
        }
    }

    /// A dialog made from `template` (at 0x1000) with the program's
    /// procedure; its window and its button.
    fn make_dialog(ctx: &ApiContext, program: &mut Program, template: &[u8]) -> (u32, u32) {
        program.memory.write_bytes(0x1000, template).unwrap();
        ctx.shared.borrow_mut().gui.screen = (1024, 768);
        let dialog = create_dialog(ctx, program, 0x40_0000, 0x1000, 0, PROGRAM_PROC, 0);
        assert_ne!(dialog, 0);
        (dialog, dialog_item(ctx, dialog, 1))
    }

    /// #510: a dialog takes its template's font: the dialog is sent it
    /// (WM_SETFONT, before WM_INITDIALOG) and so is each control; its
    /// controls are placed and sized in its base units, and MapDialogRect
    /// on it uses them.
    #[test]
    fn a_dialog_gives_its_controls_its_template_font_and_lays_them_out_by_it() {
        for (style, face, points, size) in [
            // Tahoma 8: 6 x 13 base units.
            (DS_SHELLFONT, "MS Shell Dlg", 8, (11, 11, 75, 23)),
            // Segoe UI 9: 7 x 16.
            (DS_SETFONT, "Segoe UI", 9, (12, 14, 88, 28)),
        ] {
            let ctx = with_dialog_procs();
            let mut program = Program::default();
            let (dialog, button) = make_dialog(&ctx, &mut program, &dialog_template(style, false, Some((points, 0, 0, 0, face))));
            let font = ctx.shared.borrow().gui.window(dialog).unwrap().font;
            let expected = template_logfont(style | DS_SETFONT, &TemplateFont { point_size: points, weight: 0, italic: false, charset: 1, face: face.as_bytes().to_vec() });
            assert_eq!(ctx.shared.borrow().gdi.font(font).face, expected.face);
            assert_eq!(ctx.shared.borrow().gdi.font(font).height, expected.height);
            // The dialog's procedure was sent the font before WM_INITDIALOG.
            let setfont = program.sent.iter().position(|m| m.0 == dialog && m.1 == WM_SETFONT && m.2 == font);
            let init = program.sent.iter().position(|m| m.0 == dialog && m.1 == WM_INITDIALOG);
            assert!(setfont.is_some() && setfont < init, "{face}: {:?}", program.sent);
            let w = ctx.shared.borrow().gui.window(button).cloned().unwrap();
            assert_eq!(w.font, font, "{face}: the button was given the font");
            assert_eq!((w.x, w.y, w.width, w.height), size, "{face}");
            let units = font_base_units(&ctx.shared.borrow(), font);
            assert_eq!(ctx.shared.borrow().gui.window(dialog).unwrap().dlg_base_units, Some(units));
            // MapDialogRect(dialog, {7, 7, 57, 21}).
            let _ = gdi::write_rect(&mut program, 0x3000, Rect::new(7, 7, 57, 21));
            dispatch(&ctx, &mut program, "MapDialogRect", &[dialog, 0x3000], 2, 0).unwrap();
            let rect = gdi::read_rect(&mut program, 0x3000).unwrap();
            assert_eq!((rect.left, rect.top, rect.width(), rect.height()), size, "{face}: MapDialogRect");
        }
    }

    /// #510, #544: a template naming MS Sans Serif 8, or plain MS Shell
    /// Dlg 8, or one no dialog can take (no face, thousands of points),
    /// gets the bitmap face for MS Sans Serif and its 6 x 13 base units,
    /// as Windows' MS Sans Serif 8 has.
    #[test]
    fn a_dialog_in_ms_sans_serif_is_laid_out_as_on_windows() {
        for (extended, font) in [
            (false, Some((8, 0, 0, 0, "MS Sans Serif"))),
            (false, Some((8, 0, 0, 0, "MS Shell Dlg"))),
            // IrfanView's setup: DS_SETFONT, 0x52A0 points, no face.
            (true, Some((0x52A0, 400, 0, 0, ""))),
        ] {
            let ctx = with_dialog_procs();
            let mut program = Program::default();
            let (dialog, button) = make_dialog(&ctx, &mut program, &dialog_template(0x8000_0080 | DS_SETFONT, extended, font));
            let w = ctx.shared.borrow().gui.window(button).cloned().unwrap();
            assert_ne!(w.font, 0, "{font:?}: the button was given a font");
            // 6 x 13 base units: 7, 7, 50, 14 dialog units.
            assert_eq!((w.x, w.y, w.width, w.height), (11, 11, 75, 23), "{font:?}");
            assert!(crate::win32::ttfont::handle_font(&ctx.shared.borrow(), w.font).is_none(), "{font:?}: the bitmap face");
            let client = user::client_size(ctx.shared.borrow().gui.window(dialog).unwrap());
            assert_eq!(client, (150, 98), "{font:?}: 100 x 60 dialog units");
        }
    }

    /// #545: a dialog whose template names no font (no DS_SETFONT) is in
    /// the system font, as on Windows: laid out by its base units (8 x 16,
    /// what GetDialogBaseUnits gives), and neither it nor its controls
    /// are sent WM_SETFONT (WM_GETFONT on it gives 0).
    #[test]
    fn a_dialog_without_a_font_is_laid_out_in_the_system_fonts_units() {
        let ctx = with_dialog_procs();
        let mut program = Program::default();
        let (dialog, button) = make_dialog(&ctx, &mut program, &dialog_template(0x8000_0080, false, None));
        let w = ctx.shared.borrow().gui.window(button).cloned().unwrap();
        // 7, 7, 50, 14 dialog units at 8 x 16.
        assert_eq!((w.x, w.y, w.width, w.height), (14, 14, 100, 28));
        assert_eq!(w.font, 0, "no WM_SETFONT to the button");
        assert!(!program.sent.iter().any(|m| m.1 == WM_SETFONT), "{:?}", program.sent);
        let d = ctx.shared.borrow().gui.window(dialog).cloned().unwrap();
        assert_eq!((d.font, d.dlg_base_units), (0, Some((8, 16))));
        assert_eq!(user::client_size(&d), (200, 120), "100 x 60 dialog units");
        let units = dispatch(&ctx, &mut program, "GetDialogBaseUnits", &[], 0, 0).unwrap().value;
        assert_eq!((units & 0xFFFF, units >> 16), (8, 16));
    }

    /// #780: WM_PRINTCLIENT(PRF_CLIENT) to a built-in control that has a
    /// child (a toolbar in a rebar) gives the control as it paints
    /// itself, under its child too: not the child's pixels, which the
    /// screen keeps, nor its own update region lost. With PRF_CHILDREN the
    /// child is in the picture, as before.
    #[test]
    fn a_controls_printed_client_area_leaves_out_its_children() {
        use crate::win32::gfx::{Region, Surface};
        const WS_CLIPCHILDREN: u32 = 0x0200_0000;
        let ctx = unicode_ctx();
        let mut memory = Sparse::default();
        let gdi_call = |memory: &mut Sparse, name: &str, args: &[u32]| crate::win32::dispatch_with_memory(&ctx, memory, "GDI32.dll", &crate::kernel::pe::ImportName::ByName(name.into()), args, 0).map_or(0, |o| o.value);
        let control = made(&ctx, &mut memory, true, "Static", "", WS_CLIPCHILDREN);
        let child = 0x990;
        {
            let mut shared = ctx.shared.borrow_mut();
            shared.gui.windows.push(crate::win32::GuestWindow { hwnd: child, parent: control, style: WS_CHILD | WS_VISIBLE, x: 5, y: 5, width: 20, height: 10, visible: true, ..Default::default() });
            let shared = &mut *shared;
            user::ensure_surface(shared, 0x20);
            let surface = shared.gdi.surfaces.get_mut(&0x20).unwrap();
            // The child's pixels on the screen: the static at (10, 10).
            for y in 15..25 {
                for x in 15..35 {
                    surface.put(x, y, 0x123456);
                }
            }
            shared.gui.window_mut(control).unwrap().update = Region::from_rect(Rect::new(0, 0, 3, 3));
        }
        let print = |memory: &mut Sparse, flags: u32| {
            let dc = gdi_call(memory, "CreateCompatibleDC", &[0]);
            let bitmap = gdi_call(memory, "CreateBitmap", &[250, 40, 1, 32, 0]);
            gdi_call(memory, "SelectObject", &[dc, bitmap]);
            send(&ctx, memory, control, 0x0318, dc, flags);
            let picture = ctx.shared.borrow().gdi.bitmap_surface(bitmap).cloned().unwrap();
            gdi_call(memory, "DeleteDC", &[dc]);
            picture
        };
        let at = |s: &Surface, x: i32, y: i32| s.get(x, y).unwrap() & 0xFF_FFFF;
        let picture = print(&mut memory, 0x4);
        let face = at(&picture, 100, 30);
        assert_ne!(face, 0x123456);
        assert_eq!((at(&picture, 6, 6), at(&picture, 24, 14)), (face, face), "the control's own background under its child");
        let shared = ctx.shared.borrow();
        let screen = shared.gdi.surfaces.get(&0x20).unwrap();
        assert_eq!(screen.get(20, 20).map(|p| p & 0xFF_FFFF), Some(0x123456), "the child's pixels kept on the screen");
        let window = shared.gui.window(control).unwrap();
        assert_eq!((window.update.bounds(), window.style & WS_CLIPCHILDREN), (Rect::new(0, 0, 3, 3), WS_CLIPCHILDREN), "its update region and style as they were");
        drop(shared);
        let picture = print(&mut memory, 0x4 | 0x10);
        assert_eq!(at(&picture, 10, 8), 0x123456, "PRF_CHILDREN: the child in it");
    }
    /// #890 (Windows, run 50469340782, scripts/windows-oracle/labels890.c:
    /// "AVATAR &To office" in DejaVu Sans 16): an SS_SIMPLE static is
    /// TextOut's line with the "&" drawn as a character (147 pixels of
    /// ink on Windows) in comctl32 version 6, with SS_NOPREFIX or
    /// without, and in version 5 with SS_NOPREFIX; version 5 without it
    /// takes the prefix out and underlines the T, as DrawText does (127
    /// pixels there, the kerned line; TextOut's of "AVATAR To office" is
    /// 135).
    #[test]
    fn an_ss_simple_static_draws_its_prefix_as_text_out_but_in_version_5_without_ss_noprefix() {
        use crate::win32::gfx::Surface;
        let ctx = unicode_ctx();
        let mut memory = Sparse::default();
        let gdi_call = |memory: &mut Sparse, name: &str, args: &[u32]| crate::win32::dispatch_with_memory(&ctx, memory, "GDI32.dll", &crate::kernel::pe::ImportName::ByName(name.into()), args, 0).map_or(0, |o| o.value);
        let lf = gdi::LogFont { height: -16, width: 0, escapement: 0, weight: 400, italic: false, underline: false, strike: false, charset: 0, pitch: 0, quality: 0, face: b"DejaVu Sans".to_vec() };
        let font = ctx.shared.borrow_mut().gdi.insert(gdi::GdiObject::Font(lf));
        if !crate::win32::ttfont::handle_font(&ctx.shared.borrow(), font).is_some_and(|f| f.face.win_family == "DejaVu Sans") {
            eprintln!("skipping: DejaVu Sans is not in the fonts folder");
            return;
        }
        user::ensure_surface(&mut ctx.shared.borrow_mut(), 0x20);
        // The columns with dark pixels (the text is black on the button
        // face).
        let ink = |picture: &Surface| {
            let dark = |x: i32| (0..40).any(|y| {
                let pixel = picture.get(x, y).unwrap();
                (pixel & 0xFF) + (pixel >> 8 & 0xFF) + (pixel >> 16 & 0xFF) < 0x180
            });
            let columns: Vec<i32> = (0..250).filter(|&x| dark(x)).collect();
            columns.last().map_or(0, |last| last - columns[0] + 1)
        };
        let memory_dc = |memory: &mut Sparse| {
            let dc = gdi_call(memory, "CreateCompatibleDC", &[0]);
            let bitmap = gdi_call(memory, "CreateBitmap", &[250, 40, 1, 32, 0]);
            gdi_call(memory, "SelectObject", &[dc, bitmap]);
            (dc, bitmap)
        };
        // A static's, printed (WM_PRINTCLIENT, PRF_CLIENT).
        let printed = |memory: &mut Sparse, themed: bool, style: u32| {
            ctx.shared.borrow_mut().uxtheme.themed = themed;
            let control = made(&ctx, memory, true, "Static", "AVATAR &To office", style);
            send(&ctx, memory, control, 0x0030, font, 0);
            let (dc, bitmap) = memory_dc(memory);
            send(&ctx, memory, control, 0x0318, dc, 0x4);
            ctx.shared.borrow().gdi.bitmap_surface(bitmap).cloned().unwrap()
        };
        // TextOutW's line of a text, on the static's background.
        let paper = printed(&mut memory, false, 0).get(249, 39).unwrap() & 0xFF_FFFF;
        let text_out = |memory: &mut Sparse, text: &str| {
            let (dc, bitmap) = memory_dc(memory);
            let brush = gdi_call(memory, "CreateSolidBrush", &[gfx::rgb_to_colorref(paper)]);
            gdi_call(memory, "SelectObject", &[dc, brush]);
            gdi_call(memory, "PatBlt", &[dc, 0, 0, 250, 40, 0x00F0_0021]);
            gdi_call(memory, "SelectObject", &[dc, font]);
            gdi_call(memory, "SetBkMode", &[dc, 1]);
            write_wide(memory, 0x2_3000, text);
            gdi_call(memory, "TextOutW", &[dc, 0, 0, 0x2_3000, text.encode_utf16().count() as u32]);
            ink(&ctx.shared.borrow().gdi.bitmap_surface(bitmap).cloned().unwrap())
        };
        let (with_prefix, plain) = (text_out(&mut memory, "AVATAR &To office"), text_out(&mut memory, "AVATAR To office"));
        assert!(plain > 100 && with_prefix > plain + 5, "{with_prefix} {plain}");
        let printed = |memory: &mut Sparse, themed: bool, style: u32| ink(&printed(memory, themed, style));
        const SS_SIMPLE: u32 = 0xB;
        const SS_NOPREFIX: u32 = 0x80;
        assert_eq!(printed(&mut memory, true, SS_SIMPLE), with_prefix, "version 6");
        assert_eq!(printed(&mut memory, true, SS_SIMPLE | SS_NOPREFIX), with_prefix, "version 6, SS_NOPREFIX");
        assert_eq!(printed(&mut memory, false, SS_SIMPLE | SS_NOPREFIX), with_prefix, "version 5, SS_NOPREFIX");
        let underlined = printed(&mut memory, false, SS_SIMPLE);
        assert!(underlined <= plain && underlined > 100, "version 5: the prefix taken out, {underlined} of {plain}");
        // (SS_LEFT takes it out in both.)
        assert!(printed(&mut memory, true, 0) <= plain);
    }

    /// The LABELS guest's message box check (scripts/guests/labels.c,
    /// #866; Windows, runs 50367668728 and 50375896949: "a message box's
    /// text control measures as DT_CALCRECT"): the box's text control is
    /// as wide as `label_extent` measures its text in the box's font,
    /// with the same padding for a text that kerns and one that does
    /// not. (`label_extent` in a TrueType font is DrawText's kerned
    /// line, DT_CALCRECT's width: the dwrite crate's
    /// `a_controls_draw_text_line_is_kerned_and_the_tabbed_functions_are_it`,
    /// where Uniscribe is there to shape it.)
    #[test]
    fn a_message_boxes_text_control_is_as_wide_as_its_label_measures() {
        let procs: Vec<(u32, &str)> = crate::win32::BUILTIN_PROCS.iter().enumerate().map(|(i, &name)| (0x7000_0000 + i as u32 * 4, name)).collect();
        let ctx = ApiContext {
            procs: std::rc::Rc::new(procs.iter().map(|&(va, name)| (va, name.to_string())).collect()),
            builtin: std::rc::Rc::new(procs.iter().map(|&(va, name)| (name.to_string(), va)).collect()),
            ..ApiContext::default()
        };
        ctx.shared.borrow_mut().gui.screen = (1024, 768);
        let mut memory = Sparse::default();
        let mut padding = Vec::new();
        for text in ["AVAVAVAVAVAV To To To To", "nnnnnnnnnnnn mm mm mm mm"] {
            let units: Vec<u16> = text.encode_utf16().collect();
            let (dialog, _) = make_message_box(&ctx, &mut memory, (0, 0), &units, &"LabelsBox".encode_utf16().collect::<Vec<u16>>(), 0, true, &[(1, b"OK")]).unwrap();
            use_shell_font(&ctx, dialog);
            // GetDlgItem(box, 0xFFFF), as the guest finds it.
            let label = ctx.shared.borrow().gui.windows.iter().find(|w| w.parent == dialog && w.id == 0xFFFF).cloned().unwrap();
            assert_eq!((label.class.as_str(), label.font), ("Static", shell_dialog_font(&ctx)));
            let hdc = ctx.shared.borrow_mut().gdi.new_dc(gdi::DcTarget::Memory);
            if let Some(dc) = ctx.shared.borrow_mut().gdi.dcs.get_mut(&hdc) {
                dc.attrs.font = label.font;
            }
            padding.push(user::client_size(&label).0 - label_extent(&ctx, hdc, &units).0);
        }
        assert_eq!(padding, [8, 8], "the kerned text's control and the plain one's");
    }

    /// The MIRROR guest's dialog checks (scripts/guests/mirror.c,
    /// `dialog_checks`, #811; Windows Server 2022 and 2025, runs
    /// 50309224593 and 50310332519: "RTL dialog: LAYOUTRTL 1, its button
    /// 1; ..."): a DLGTEMPLATEEX whose exStyle has WS_EX_LAYOUTRTL makes
    /// a mirrored dialog whose controls are mirrored too; its button is
    /// where the template puts it in the dialog's own mirrored
    /// coordinates (MapDialogRect of 7, 7, 50 x 14), that far from the
    /// client area's right edge on the screen.
    #[test]
    fn a_dlgtemplateexs_ws_ex_layoutrtl_mirrors_the_dialog_and_its_controls() {
        let layout_rtl = crate::win32::user::rtl::WS_EX_LAYOUTRTL;
        let ctx = with_dialog_procs();
        let mut program = Program::default();
        // WS_POPUP | WS_VISIBLE | WS_CAPTION | WS_SYSMENU | DS_MODALFRAME.
        let mut template = dialog_template(0x90C8_0080, true, None);
        template[8..12].copy_from_slice(&layout_rtl.to_le_bytes());
        let (dialog, button) = make_dialog(&ctx, &mut program, &template);
        let shared = ctx.shared.borrow();
        let ex_style = |hwnd: u32| shared.gui.window(hwnd).unwrap().ex_style & layout_rtl;
        assert_eq!((ex_style(dialog), ex_style(button)), (layout_rtl, layout_rtl), "the dialog and its button");
        let base = dialog_base_units(&shared, dialog);
        let (want, want_end) = (map_dialog_units(7, 7, base), map_dialog_units(57, 21, base));
        // GetWindowRect, then MapWindowPoints(0, dialog, &rect, 2).
        let on_screen = user::window_screen_rect(&shared.gui, button);
        let mut points = [(on_screen.left, on_screen.top), (on_screen.right, on_screen.bottom)];
        crate::win32::user::rtl::map_points(&shared.gui, 0, dialog, &mut points);
        assert_eq!(points, [want, want_end], "where its template puts it, in mirrored coordinates");
        // ClientToScreen(dialog, (0, 0)) is the client area's right edge.
        let origin = crate::win32::user::rtl::client_to_screen(&shared.gui, dialog, 0, 0);
        assert_eq!(origin.0 - on_screen.right, want.0, "its x measured from the dialog's right edge");
    }

    /// The MIRROR guest's "Escape closes the dialog" (`dialog_checks`,
    /// #811, #901; Windows Server 2022 and 2025, run 50310332519): the
    /// mirrored dialog's one button is IDCANCEL; Escape, taken by
    /// IsDialogMessage, sends the dialog's procedure WM_COMMAND IDCANCEL
    /// with the button, on which the guest's procedure destroys it.
    #[test]
    fn escape_cancels_a_mirrored_dialog() {
        let layout_rtl = crate::win32::user::rtl::WS_EX_LAYOUTRTL;
        let ctx = with_dialog_procs();
        let mut program = Program::default();
        let mut template = dialog_template(0x90C8_0080, true, None);
        template[8..12].copy_from_slice(&layout_rtl.to_le_bytes());
        // The button's id (before its class, 0xFFFF 0x0080): IDCANCEL.
        let id = template.windows(8).rposition(|w| w == [1, 0, 0, 0, 0xFF, 0xFF, 0x80, 0]).expect("the button's id");
        template[id] = 2;
        let (dialog, _) = make_dialog(&ctx, &mut program, &template);
        let cancel = dialog_item(&ctx, dialog, 2);
        assert_ne!(cancel, 0);
        assert_eq!(ctx.shared.borrow().gui.window(dialog).unwrap().ex_style & layout_rtl, layout_rtl);
        program.sent.clear();
        let escape = GuestMessage { hwnd: cancel, message: WM_KEYDOWN, wparam: 0x1B, lparam: 0 };
        assert!(is_dialog_message(&ctx, &mut program, dialog, escape), "IsDialogMessage takes it");
        let commands: Vec<_> = program.sent.iter().filter(|m| m.1 == WM_COMMAND).copied().collect();
        assert_eq!(commands, [(dialog, WM_COMMAND, 2, cancel)]);
        // A key that is another window's is not the dialog's.
        assert!(!is_dialog_message(&ctx, &mut program, dialog, GuestMessage { hwnd: 0x7777, ..escape }));
    }

    /// The MIRROR guest's "Enter is OK" (`message_box_checks`, #811,
    /// #901; Windows Server 2022 and 2025, run 50310332519): MessageBoxW
    /// with MB_OK | MB_ICONINFORMATION | MB_RTLREADING | MB_RIGHT is a
    /// mirrored box, and Enter on it ends it with IDOK.
    #[test]
    fn enter_ends_a_mirrored_message_box_with_idok() {
        let procs: Vec<(u32, &str)> = crate::win32::BUILTIN_PROCS.iter().enumerate().map(|(i, &name)| (0x7000_0000 + i as u32 * 4, name)).collect();
        let ctx = ApiContext {
            procs: std::rc::Rc::new(procs.iter().map(|&(va, name)| (va, name.to_string())).collect()),
            builtin: std::rc::Rc::new(procs.iter().map(|&(va, name)| (name.to_string(), va)).collect()),
            ..ApiContext::default()
        };
        ctx.shared.borrow_mut().gui.screen = (1024, 768);
        let mut memory = Sparse::default();
        let units = |text: &str| text.encode_utf16().collect::<Vec<u16>>();
        let kind = 0x40 | MB_RTLREADING | MB_RIGHT;
        let (dialog, ok) = make_message_box(&ctx, &mut memory, (0, 0), &units("A mirrored message box"), &units("MirrorBox"), kind, true, &[(1, b"OK")]).unwrap();
        let layout_rtl = crate::win32::user::rtl::WS_EX_LAYOUTRTL;
        assert_eq!(ctx.shared.borrow().gui.window(dialog).unwrap().ex_style & layout_rtl, layout_rtl, "MB_RTLREADING mirrors the message box");
        show_window(&ctx, &mut memory, dialog, 5);
        set_focus(&ctx, &mut memory, ok);
        assert_eq!(ctx.shared.borrow().gui.window(dialog).unwrap().dlg_result, None);
        let enter = GuestMessage { hwnd: ok, message: WM_KEYDOWN, wparam: 0x0D, lparam: 0 };
        assert!(is_dialog_message(&ctx, &mut memory, dialog, enter));
        assert_eq!(ctx.shared.borrow().gui.window(dialog).unwrap().dlg_result, Some(1), "IDOK");
    }

    /// The MIRROR guest's "a scroll bar control in a mirrored window
    /// runs right to left" (#821, #901; Windows Server 2022 and 2025,
    /// run 50310332519): an SBS_HORZ scroll bar at 10,90, 150 x 17, of a
    /// mirrored window at 100,100, 400 wide (0..100, page 10, at 50), is
    /// the screen's 340..490. A click 8 from its right edge is the
    /// parent's WM_HSCROLL SB_LINELEFT, 8 from its left SB_LINERIGHT, on
    /// its shaft 30 from the right SB_PAGELEFT, each followed by
    /// SB_ENDSCROLL with the bar in lParam: six in all. (The click's
    /// lParam is the bar's mirrored client point, as its message has
    /// it.) Left to right: the other way round.
    #[test]
    fn a_scroll_bar_control_in_a_mirrored_window_scrolls_from_its_right() {
        const PARENT: u32 = 0x10;
        const BAR: u32 = 0x20;
        let codes = |ex_style: u32| {
            let ctx = ApiContext::default();
            {
                let gui = &mut ctx.shared.borrow_mut().gui;
                gui.windows.push(crate::win32::GuestWindow { hwnd: PARENT, class: "MirrorCtl".into(), style: user::WS_POPUP | WS_VISIBLE, ex_style, wndproc: PROGRAM_PROC, visible: true, x: 100, y: 100, width: 400, height: 300, ..Default::default() });
                gui.windows.push(crate::win32::GuestWindow {
                    hwnd: BAR,
                    parent: PARENT,
                    class: "ScrollBar".into(),
                    style: WS_CHILD | WS_VISIBLE,
                    ex_style,
                    visible: true,
                    x: 10,
                    y: 90,
                    width: 150,
                    height: 17,
                    scroll: [(0, 100, 50, 10), (0, 0, 0, 0)],
                    ..Default::default()
                });
            }
            let on_screen = user::window_screen_rect(&ctx.shared.borrow().gui, BAR);
            let mut program = Program::default();
            for x in [on_screen.right - 8, on_screen.left + 8, on_screen.right - 30] {
                let click = crate::win32::RawInput::Button { x, y: (on_screen.top + on_screen.bottom) / 2, button: 0, down: true };
                let message = crate::win32::inputhook::raw_message(&ctx.shared.borrow().gui, BAR, &click).unwrap();
                scrollbar_proc(&ctx, &mut program, BAR, message.message, message.wparam, message.lparam);
            }
            (on_screen.left, program.sent.iter().map(|m| (m.0, m.1, m.2, m.3)).collect::<Vec<_>>())
        };
        let scroll = |code: u32| (PARENT, user::WM_HSCROLL, code, BAR);
        // SB_LINELEFT 0, SB_LINERIGHT 1, SB_PAGELEFT 2, SB_PAGERIGHT 3,
        // SB_ENDSCROLL 8.
        assert_eq!(codes(crate::win32::user::rtl::WS_EX_LAYOUTRTL), (340, vec![scroll(0), scroll(8), scroll(1), scroll(8), scroll(2), scroll(8)]));
        assert_eq!(codes(0), (110, vec![scroll(1), scroll(8), scroll(0), scroll(8), scroll(3), scroll(8)]));
    }

}

/// Send WM_DRAWITEM to `parent` with a DRAWITEMSTRUCT in the process's
/// layout: CtlType, CtlID, itemID, itemAction, itemState, hwndItem, hDC,
/// rcItem (0, 0, width, height), itemData 0.
fn send_draw_item(ctx: &ApiContext, memory: &mut dyn GuestMemory, parent: u32, fields: [u32; 7], (width, height): (i32, i32)) {
    send_draw_item_at(ctx, memory, parent, fields, Rect::new(0, 0, width, height), 0);
}

/// [`send_draw_item`] of an item at `rect` with its item data.
fn send_draw_item_at(ctx: &ApiContext, memory: &mut dyn GuestMemory, parent: u32, fields: [u32; 7], rect: Rect, data: u32) {
    let dis = user::scratch(ctx, 80);
    let _ = memory.write_bytes(dis, &[0u8; 80]);
    let view = crate::win32::x64::View::new(memory, &crate::win32::x64::DRAWITEMSTRUCT, dis);
    for (index, value) in fields.into_iter().enumerate() {
        view.set(memory, index, value);
    }
    let _ = gdi::write_rect(memory, view.at(7), rect);
    view.set(memory, 8, data);
    send(ctx, memory, parent, 0x002B, fields[1], dis);
    user::free_scratch(ctx, dis);
}
