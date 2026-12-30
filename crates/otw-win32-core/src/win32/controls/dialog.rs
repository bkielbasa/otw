//! Dialog boxes: the default dialog procedure, templates, modal loops and IsDialogMessage.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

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

/// Where Tab goes for a dialog's control: itself, but for a radio button
/// that is not checked the checked one of its group, whether or not that
/// one has WS_TABSTOP (`radio2717.c`, "round tab", #2717). The focus on
/// another would say that one was clicked, and Tab change the choice.
fn tab_stop_of(ctx: &ApiContext, dialog: u32, control: u32) -> u32 {
    let radio = |hwnd: u32| {
        let shared = ctx.shared.borrow();
        let w = shared.gui.window(hwnd).filter(|w| w.class.eq_ignore_ascii_case("button") && matches!(w.style & 0xF, 4 | 9))?;
        Some((w.control.check & 3 != 0, w.visible && !w.disabled))
    };
    if !matches!(radio(control), Some((false, _))) {
        return control;
    }
    radio_group(ctx, dialog, control).into_iter().find(|&other| radio(other) == Some((true, true))).unwrap_or(control)
}

/// The dialog's keyboard moves the focus to `hwnd`: a control whose
/// WM_GETDLGCODE says it has text to select (DLGC_HASSETSEL, an edit) has
/// all of it selected. SetFocus alone, and a click, leave its selection
/// (ctl2261.c, "the focus", #2261).
fn dialog_focus(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32) {
    if send(ctx, memory, hwnd, WM_GETDLGCODE, 0, 0) & DLGC_HASSETSEL != 0 {
        send(ctx, memory, hwnd, 0x00B1, 0, u32::MAX);
    }
    set_focus(ctx, memory, hwnd);
}

/// The controls Tab goes through, in order.
pub(super) fn tab_controls(ctx: &ApiContext, dialog: u32) -> Vec<u32> {
    let stops: Vec<u32> = {
        let shared = ctx.shared.borrow();
        let stop = |hwnd: &u32| shared.gui.window(*hwnd).is_some_and(|w| w.style & WS_TABSTOP != 0 && w.visible && !w.disabled);
        user::children(&shared.gui, dialog).into_iter().rev().filter(stop).collect()
    };
    let mut controls = Vec::new();
    for stop in stops {
        let stop = tab_stop_of(ctx, dialog, stop);
        if !controls.contains(&stop) {
            controls.push(stop);
        }
    }
    controls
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
    // WM_NOTIFY: what a file dialog's bars and folder view tell it (the
    // views button's menu, the tooltips, the list's selection, #2361).
    if msg == 0x004E && crate::win32::filedlg::is_file_dialog(ctx, hwnd) {
        let header = crate::win32::x64::message_params(ctx, hwnd, msg, wparam, lparam).1;
        if let Some(answer) = crate::win32::filedlg::notified(ctx, memory, hwnd, header) {
            return answer;
        }
    }
    // The Find, Replace, Print and Page Setup dialogs (#2643).
    if let Some(answer) = crate::win32::printdlg::dialog_message(ctx, memory, hwnd, msg, wparam, lparam) {
        return answer;
    }
    // A leaf's dialog (SHBrowseForFolder's): its tree's notifications and
    // what the program's callback asks it, BFFM_* (#2264).
    if matches!(msg, 0x004E | 0x0464..=0x046A) {
        let (wparam, lparam) = crate::win32::x64::message_params(ctx, hwnd, msg, wparam, lparam);
        if let Some(answer) = crate::win32::dlls::registry::dialog_message(ctx, &mut *memory, hwnd, msg, wparam, lparam) {
            return answer;
        }
    }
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
        // WM_GETMINMAXINFO: how small and large it can be sized.
        0x0024 if crate::win32::filedlg::is_file_dialog(ctx, hwnd) => {
            let info = crate::win32::x64::message_params(ctx, hwnd, msg, wparam, lparam).1;
            crate::win32::filedlg::min_max(ctx, memory, hwnd, info);
            0
        }
        // CDM_*: a file dialog's hook asks it.
        0x0464..=0x046A if crate::win32::filedlg::is_file_dialog(ctx, hwnd) => {
            crate::win32::filedlg::custom_message(ctx, memory, hwnd, msg, wparam, lparam).unwrap_or(0)
        }
        // The Font dialog (#2466): its controls, what a hook asks it
        // (WM_CHOOSEFONT_*, the LOGFONT whole), the sample's colour.
        WM_COMMAND if crate::win32::fontdlg::is_font_dialog(ctx, hwnd) => {
            crate::win32::fontdlg::command(ctx, memory, hwnd, lo(wparam) as u32, hi(wparam) as u32);
            0
        }
        0x0401 | 0x0465 | 0x0466 if crate::win32::fontdlg::is_font_dialog(ctx, hwnd) => {
            let whole = crate::win32::x64::message_params(ctx, hwnd, msg, wparam, lparam).1;
            crate::win32::fontdlg::message(ctx, memory, hwnd, msg, whole)
        }
        WM_CTLCOLORSTATIC if crate::win32::fontdlg::is_font_dialog(ctx, hwnd) => {
            let brush = def_window_proc(ctx, memory, hwnd, msg, wparam, lparam);
            crate::win32::fontdlg::colour_sample(ctx, hwnd, wparam, lparam);
            brush
        }
        WM_COMMAND if crate::win32::filedlg::is_file_dialog(ctx, hwnd) => {
            crate::win32::filedlg::command(ctx, memory, hwnd, lo(wparam) as u32, hi(wparam) as u32);
            0
        }
        // The MDI "More Windows..." dialog (#1554).
        WM_COMMAND if crate::win32::user::mdi_more::is_dialog(ctx, hwnd) => {
            crate::win32::user::mdi_more::command(ctx, memory, hwnd, lo(wparam) as u32, hi(wparam) as u32);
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
                dialog_focus(ctx, memory, first);
            }
            0
        }
        WM_ERASEBKGND => {
            // As DefDlgProc: the brush the dialog answers WM_CTLCOLORDLG
            // with (a wizard page that wants white, say; a dialog with a
            // tab-page texture, #2219, the texture's), else the class's.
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
            for (id, on) in [(old, false), (wparam, true)] {
                let control = shared.gui.windows.iter().find(|w| w.parent == hwnd && w.style & WS_CHILD != 0 && w.id == id).map(|w| w.hwnd);
                if let Some(w) = control.and_then(|c| shared.gui.window_mut(c)) {
                    if let Some(kind) = push_kind(w.style, on).filter(|_| w.class.eq_ignore_ascii_case("Button")) {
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
                let focus = tab_stop_of(ctx, hwnd, focus);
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
                dialog_focus(ctx, memory, target);
            }
            0
        }
        // A dialog with a tab-page texture (EnableThemeDialogTexture,
        // #2219): its brush, the DC set up for it.
        // (0x0132: WM_CTLCOLORMSGBOX.)
        0x0132 | WM_CTLCOLORDLG | WM_CTLCOLORSTATIC | WM_CTLCOLORBTN => {
            match crate::win32::uxtheme::texture::ctl_color(ctx, hwnd, msg, wparam, lparam) {
                Some(brush) => brush,
                None => def_window_proc(ctx, memory, hwnd, msg, wparam, lparam),
            }
        }
        // WM_PRINTCLIENT: the texture, answering 1 (#2219).
        0x0318 if crate::win32::uxtheme::texture::print_client(ctx, memory, hwnd, wparam) => 1,
        _ => def_window_proc(ctx, memory, hwnd, msg, wparam, lparam),
    }
}

/// The style kind of the push button `style` is, as the default one
/// (`on`) or not: a plain push button, a split button or a command link;
/// None for the other kinds of button.
fn push_kind(style: u32, on: bool) -> Option<u32> {
    let plain = match style & 0xF {
        0 | 1 => 0x0,
        0xC | 0xD => 0xC,
        0xE | 0xF => 0xE,
        _ => return None,
    };
    Some(plain | u32::from(on))
}

/// The id of a dialog's default push button: the one DM_SETDEFID named,
/// else the default push button, split button or command link among its
/// controls (`entkey3022.c`, #3022), else IDOK (as Windows starts every
/// dialog).
fn default_id(ctx: &ApiContext, dialog: u32) -> u32 {
    let shared = ctx.shared.borrow();
    if let Some(id) = shared.gui.window(dialog).and_then(|w| w.props.iter().find(|(k, _)| k == "otw_defid").map(|(_, v)| *v)) {
        return id;
    }
    user::children(&shared.gui, dialog)
        .into_iter()
        .rev()
        .filter_map(|h| shared.gui.window(h))
        .find(|w| w.class.eq_ignore_ascii_case("Button") && push_kind(w.style, true) == Some(w.style & 0xF))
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

/// IsDialogMessage for the MSG at `message_va`, whole (a 64-bit program's
/// may be above 4 GiB, Round 20 of #2028).
pub fn is_dialog_message_for(ctx: &ApiContext, memory: &mut dyn GuestMemory, dialog: u32, message_va: u64) -> u32 {
    let message = user::read_message_at(memory, message_va);
    u32::from(is_dialog_message(ctx, memory, dialog, message))
}

pub(super) fn dialog_item(ctx: &ApiContext, dialog: u32, id: u32) -> u32 {
    let shared = ctx.shared.borrow();
    shared
        .gui
        .windows
        .iter()
        // (The first made of several with the id, as GetDlgItem finds
        // it: a file dialog's stc1 and its toolbar, #2345. Later
        // children are earlier here.)
        .rev()
        // (Not one still in its WM_NCCREATE, #2797.)
        .find(|w| w.parent == dialog && w.style & WS_CHILD != 0 && w.id == id && !w.unlinked)
        .map(|w| w.hwnd)
        .unwrap_or(0)
}

/// EndDialog for dialogs driven by Rust (common dialogs).
pub fn end_dialog_with(ctx: &ApiContext, dialog: u32, result: u32) {
    end_dialog(ctx, dialog, result);
}

pub(super) fn end_dialog(ctx: &ApiContext, dialog: u32, result: u32) {
    if let Some(w) = ctx.shared.borrow_mut().gui.window_mut(dialog) {
        w.dlg_result = Some(result);
    }
}

/// The system font's dialog base units (horizontal, vertical), what
/// GetDialogBaseUnits gives and a dialog whose template names no font (no
/// DS_SETFONT) is laid out by: the System font's average width of
/// "A-Za-z" (their advances' sum / 52, rounded) and its height, 8 x 16 at
/// 96 dpi as on Windows (#545).
pub(super) fn base_units() -> (i32, i32) {
    face_base_units(gfx::system_face())
}

/// `base_units` as a program at `dpi` is told them (#1773): above 96 DPI
/// the large System font's, 10 x 20 (`gdi::LARGE_BASE_UNITS`).
pub(super) fn base_units_at(dpi: u32) -> (i32, i32) {
    if dpi > crate::win32::dpi::BASE_DPI {
        crate::win32::gdi::LARGE_BASE_UNITS
    } else {
        base_units()
    }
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
/// raster one (MS Sans Serif) with OTW's bitmap face.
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
    template_logfont_at(style, font, crate::win32::dpi::BASE_DPI)
}

/// The same at `dpi` (#23: a DPI aware process's dialogs take the system
/// DPI, an em of MulDiv(points, dpi, 72), and the message font scaled).
pub fn template_logfont_at(style: u32, font: &TemplateFont, dpi: u32) -> LogFont {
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
        orientation: 0,
        out_precision: 0,
        clip_precision: 0,
        face: Vec::new(),
    };
    if font.point_size == MESSAGE_FONT_POINTS {
        let (face, height) = user::MESSAGE_FONT;
        return LogFont { height: crate::win32::dpi::scale(height, dpi), weight: 400, charset: 0, face: face.as_bytes().to_vec(), ..base };
    }
    let shell = style & DS_SHELLFONT == DS_SHELLFONT && font.face.eq_ignore_ascii_case(b"MS Shell Dlg");
    let face = if shell { b"MS Shell Dlg 2".to_vec() } else { font.face.clone() };
    let points = i32::from(font.point_size);
    LogFont {
        height: -((points * dpi as i32 + 36) / 72),
        weight: i32::from(font.weight),
        italic: font.italic,
        charset: font.charset,
        face,
        ..base
    }
}

fn read_sz_or_ord(
    memory: &mut dyn GuestMemory,
    cursor: &mut u64,
) -> (Option<u32>, Vec<u8>) {
    let (ordinal, units) = read_sz_or_ord_wide(memory, cursor);
    (ordinal, units.iter().map(|&unit| if unit <= 0xFF { unit as u8 } else { b'?' }).collect())
}

/// A template's string or ordinal, the string as the UTF-16 it is
/// (#677), at a whole address (#2161).
fn read_sz_or_ord_wide(
    memory: &mut dyn GuestMemory,
    cursor: &mut u64,
) -> (Option<u32>, Vec<u16>) {
    let first = memory
        .read_bytes_at(*cursor, 2)
        .map(|b| u16::from_le_bytes([b[0], b[1]]))
        .unwrap_or(0);
    if first == 0xFFFF {
        let ordinal = memory
            .read_bytes_at(*cursor + 2, 2)
            .map(|b| u16::from_le_bytes([b[0], b[1]]))
            .unwrap_or(0) as u32;
        *cursor += 4;
        return (Some(ordinal), Vec::new());
    }
    let mut text = Vec::new();
    for _ in 0..256 {
        let unit = memory
            .read_bytes_at(*cursor, 2)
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
    /// Creation data (the item's extra bytes), or 0. Whole: in a 64-bit
    /// program's template it may be above 4 GiB (#2161).
    pub extra_va: u64,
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
    parse_template_at(memory, u64::from(template))
}

/// [`parse_template`] at a whole address: a 64-bit program's in-memory
/// template (DialogBoxIndirectParam) may be above 4 GiB (#2028); its
/// strings and its items' creation data are read (and kept) where they
/// are (#2161).
pub fn parse_template_at(memory: &mut dyn GuestMemory, template: u64) -> Option<DialogTemplate> {
    use crate::win32::GuestMemoryAt;
    let read16 = |memory: &mut dyn GuestMemory, va: u64| memory.read_bytes_at(va, 2).map(|b| u16::from_le_bytes([b[0], b[1]])).unwrap_or(0);
    let read32 = |memory: &mut dyn GuestMemory, va: u64| memory.read_u32_at(va);
    let extended = read16(memory, template) == 1 && read16(memory, template + 2) == 0xFFFF;
    let (style, ex_style, header) = if extended {
        (read32(memory, template + 12)?, read32(memory, template + 8)?, template + 16)
    } else {
        (read32(memory, template)?, read32(memory, template + 4)?, template + 8)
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
            let bytes = memory.read_bytes_at(cursor + 4, 2).unwrap_or_else(|| vec![0, 1]);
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
            (read32(memory, cursor + 8)?, read32(memory, cursor + 4)?, cursor + 12, read32(memory, cursor + 20)?, cursor + 24)
        } else {
            (read32(memory, cursor)?, read32(memory, cursor + 4)?, cursor + 8, read16(memory, cursor + 16) as u32, cursor + 18)
        };
        let ix = read16(memory, geometry) as i16 as i32;
        let iy = read16(memory, geometry + 2) as i16 as i32;
        let icx = read16(memory, geometry + 4) as i16 as i32;
        let icy = read16(memory, geometry + 6) as i16 as i32;
        cursor = next;
        let (class_ord, class_text) = read_sz_or_ord(memory, &mut cursor);
        let (title_ord, title_text) = read_sz_or_ord_wide(memory, &mut cursor);
        let extra = u64::from(read16(memory, cursor));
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
        // as "#id" text, as Windows passes it to the control; its wide
        // form is the template's own, 0xFFFF and the ordinal
        // (`title_ordinal`).
        let (title, title_wide) = match title_ord {
            Some(ordinal) => (format!("#{ordinal}").into_bytes(), vec![0xFFFF, ordinal as u16]),
            None => template_text(title_text),
        };
        items.push(TemplateItem { style: item_style, ex_style: item_ex, x: ix, y: iy, cx: icx, cy: icy, id, class, title, title_wide, extra_va });
    }
    Some(DialogTemplate { style, ex_style, x, y, cx, cy, class, title, title_wide, font, items })
}

/// The resource ordinal an item's title is (0xFFFF and the ordinal in the
/// template, kept so in `title_wide`): an icon's or a bitmap's static.
pub fn title_ordinal(title_wide: &[u16]) -> Option<u16> {
    match title_wide {
        [0xFFFF, ordinal] => Some(*ordinal),
        _ => None,
    }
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
    create_dialog_at(ctx, memory, instance, u64::from(template), owner, dlg_proc, u64::from(param))
}

/// [`create_dialog`] of a template at a whole address (#2028), with a
/// whole dwInitParam: a 64-bit program's (#2161).
pub fn create_dialog_at(ctx: &ApiContext, memory: &mut dyn GuestMemory, instance: u32, template: u64, owner: u32, dlg_proc: u32, param: u64) -> u32 {
    match parse_template_at(memory, template) {
        Some(template) => create_dialog_from_whole(ctx, memory, instance, &template, owner, dlg_proc, param),
        None => 0,
    }
}

/// The window styles of a dialog made from a template with `style` and
/// `ex_style`: DS_MODALFRAME adds a dialog frame; DS_CONTROL (a dialog
/// inside another, like a wizard page) loses its caption and system menu
/// and lets the parent tab into it. A dialog that is not a child has
/// WS_EX_CONTROLPARENT as well.
pub(super) fn dialog_styles(style: u32, ex_style: u32) -> (u32, u32) {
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
    }
    // Every dialog that is not a child has it too, asked for or not
    // (measured, scripts/windows-oracle dlgex3036, #3036): wxWidgets calls
    // IsDialogMessage only for a window with it, so without it a wxWidgets
    // dialog took neither Tab nor Enter.
    if style & DS_CONTROL != 0 || style & WS_CHILD == 0 {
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
    create_dialog_from_whole(ctx, memory, instance, template, owner, dlg_proc, u64::from(param))
}

/// [`create_dialog_from`] with a whole dwInitParam (#2161): a 64-bit
/// program's above 4 GiB is the dialog's lpCreateParams and WM_INITDIALOG's
/// lParam whole, and so are its controls' creation data.
#[allow(clippy::too_many_arguments)]
pub fn create_dialog_from_whole(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    instance: u32,
    template: &DialogTemplate,
    owner: u32,
    dlg_proc: u32,
    whole_param: u64,
) -> u32 {
    let param = whole_param as u32;
    // (What does not fit 32 bits goes into the CREATESTRUCTs whole.)
    let whole_create = |param: u64, menu: u32| {
        (param > u64::from(u32::MAX)).then_some(user::WholeCreate { class: 0, title: 0, menu: u64::from(menu), instance: u64::from(instance), param })
    };
    let DialogTemplate { style, ex_style, x, y, cx, cy, .. } = *template;
    let title = template.title.clone();
    // The template's font (DS_SETFONT), which its controls are given and
    // whose base units scale its dialog units. A template that names a
    // font no dialog could take gets MS Sans Serif 8 in its place; one
    // that names none (no DS_SETFONT) is in the System font, as on
    // Windows: the system font's base units (GetDialogBaseUnits) and no
    // WM_SETFONT to it or its controls (#545).
    let template_font = template.font.as_ref().filter(|font| usable_template_font(font));
    // (At the process's DPI, #23: larger in a DPI aware one.)
    let dpi = crate::win32::dpi::process(&ctx.shared.borrow().gui).dpi();
    let font = match (template_font, &template.font) {
        (Some(font), _) => ctx.shared.borrow_mut().gdi.insert(GdiObject::Font(template_logfont_at(style, font, dpi))),
        (None, Some(_)) => ctx.shared.borrow_mut().gdi.insert(GdiObject::Font(LogFont {
            height: -((8 * dpi as i32 + 36) / 72),
            width: 0,
            escapement: 0,
            weight: 400,
            italic: false,
            underline: false,
            strike: false,
            charset: 0,
            pitch: 0x22,
            quality: 0,
            orientation: 0,
            out_precision: 0,
            clip_precision: 0,
            face: b"MS Sans Serif".to_vec(),
        })),
        (None, None) => 0,
    };
    let units = if font != 0 { font_base_units(&ctx.shared.borrow(), font) } else { base_units_at(dpi) };
    let to_px = |x: i32, y: i32| map_dialog_units(x, y, units);
    let (width, height) = to_px(cx, cy);
    let (window_style, ex) = dialog_styles(style, ex_style);
    let (l, t, r, b) = user::frame_metrics(&ctx.shared.borrow().gui).nc_insets_for(window_style, ex, false);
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
            from_template: true,
            wide: crate::win32::unicode::is_unicode_proc(ctx, dlg_proc),
            style: window_style,
            x: px,
            y: py,
            width: full_w,
            height: full_h,
            parent: owner,
            instance,
            param,
            whole: whole_create(whole_param, 0),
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
                title_wide: (!item.title_wide.is_empty() && title_ordinal(&item.title_wide).is_none()).then(|| item.title_wide.clone()),
                // (Its CREATESTRUCT names its title, an ordinal maybe,
                // and its class, #2261.)
                from_template: true,
                title_ordinal: title_ordinal(&item.title_wide),
                wide: crate::win32::unicode::is_unicode_proc(ctx, dlg_proc),
                style: item.style | WS_CHILD,
                x: item_x,
                y: item_y,
                width: item_cx,
                height: item_cy,
                parent: hwnd,
                menu: item.id,
                instance,
                param: item.extra_va as u32,
                whole: whole_create(item.extra_va, item.id),
                ..CreateParams::default()
            },
        );
        if child != 0 && font != 0 {
            send(ctx, memory, child, WM_SETFONT, font, 0);
        }
    }
    let first = tab_controls(ctx, hwnd).first().copied().unwrap_or(0);
    // (dwInitParam whole to a 64-bit program's procedure:
    // `x64::message_params` finds the message relayed; one that fits is
    // itself, never an argument of the call in progress with its low
    // half, #2379.)
    let relayed = [u64::from(WM_INITDIALOG), u64::from(first), whole_param];
    let focus_default = crate::win32::x64::as_call(ctx, &relayed, || send(ctx, memory, hwnd, WM_INITDIALOG, first, param));
    if !is_window(ctx, hwnd) {
        return 0;
    }
    if style & WS_VISIBLE != 0 {
        show_window(ctx, memory, hwnd, 5);
    }
    if focus_default != 0 && first != 0 {
        // (A dialog made hidden is activated here, hidden as it is: its
        // WM_WINDOWPOSCHANGING 0x0003 right after WM_INITDIALOG. #882.)
        // (WM_INITDIALOG may have checked another radio button.)
        let first = tab_stop_of(ctx, hwnd, first);
        dialog_focus(ctx, memory, first);
    } else if focus_default != 0 && style & WS_CHILD == 0 {
        // No control takes the focus: the dialog itself does.
        set_focus(ctx, memory, hwnd);
    }
    hwnd
}

/// Run a modal loop until EndDialog is called for `dialog`.
pub(super) fn run_modal(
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
pub fn dialog_loop_message(ctx: &ApiContext, memory: &mut dyn GuestMemory, dialog: u32, message: GuestMessage) {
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
pub(super) fn sheet_key_step(vk: u32, ctrl: bool, shift: bool) -> Option<i32> {
    match vk {
        0x09 if ctrl => Some(if shift { -1 } else { 1 }),
        0x22 if ctrl => Some(1),
        0x21 if ctrl => Some(-1),
        _ => None,
    }
}

/// The page `step` from `current` of `count`, round the ends.
pub(super) fn next_sheet_page(current: i32, count: i32, step: i32) -> i32 {
    (current + step).rem_euclid(count)
}

pub(super) fn is_dialog_message(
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
                        send(ctx, memory, group[next], BM_CLICK, 0, 0);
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

pub(super) const DS_CONTROL: u32 = 0x0400;
const DLGC_WANTMESSAGE: u32 = 0x0004;
const DLGC_HASSETSEL: u32 = 0x0008;
const DLGC_WANTCHARS: u32 = 0x0080;
const DLGC_STATIC: u32 = 0x0100;
const DLGC_BUTTON: u32 = 0x2000;
const BM_CLICK: u32 = 0x00F5;
const DLGC_DEFPUSHBUTTON: u32 = 0x0010;
const DLGC_UNDEFPUSHBUTTON: u32 = 0x0020;
const DLGC_RADIOBUTTON: u32 = 0x0040;
const DLGC_PUSHBUTTON: u32 = DLGC_DEFPUSHBUTTON | DLGC_UNDEFPUSHBUTTON;
const BM_SETSTATE: u32 = 0x00F3;
const SS_NOPREFIX: u32 = 0x0080;
pub(super) const DM_GETDEFID: u32 = 0x0400;
pub(super) const DM_SETDEFID: u32 = 0x0401;
/// DM_GETDEFID's high word when the dialog has a default button.
pub(super) const DC_HASDEFID: u32 = 0x534B;

/// The character a control's text marks with `&` (the first `&` that is
/// not doubled), in upper case.
pub(super) fn mnemonic_of(text: &str) -> Option<char> {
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

/// The WM_GETDLGCODE of `control`, if it is a button or label whose text
/// marks `wanted` with `&`. A static with SS_NOPREFIX marks nothing.
fn mnemonic_code(ctx: &ApiContext, memory: &mut dyn GuestMemory, control: u32, wanted: char) -> Option<u32> {
    let (text, noprefix) = {
        let shared = ctx.shared.borrow();
        let w = shared.gui.window(control)?;
        (w.title.clone(), w.class.eq_ignore_ascii_case("Static") && w.style & SS_NOPREFIX != 0)
    };
    if noprefix || mnemonic_of(&text) != Some(wanted) {
        return None;
    }
    let code = send(ctx, memory, control, WM_GETDLGCODE, 0, 0);
    (code & (DLGC_BUTTON | DLGC_STATIC) != 0).then_some(code)
}

/// A push button's mnemonic, or a label's before it: the button is shown
/// pushed and let go, and its parent told of the click. It gets no
/// BM_CLICK and no focus (`mnemonic2880.c`, #2880). So it works while a
/// BM_CLICK of the same button is still going on, when BM_CLICK does
/// nothing: NSIS runs a custom page's message loop inside the click that
/// opened the page.
fn press_push_button(ctx: &ApiContext, memory: &mut dyn GuestMemory, button: u32) {
    send(ctx, memory, button, BM_SETSTATE, 1, 0);
    send(ctx, memory, button, BM_SETSTATE, 0, 0);
    let Some((parent, id)) = ctx.shared.borrow().gui.window(button).map(|w| (w.parent, w.id)) else {
        return;
    };
    send(ctx, memory, parent, WM_COMMAND, make_long(id as i32, BN_CLICKED as i32), button);
}

/// IsDialogMessage's mnemonics (Windows' DIALOG_IsAccelerator): from the
/// control after `from` on, round the dialog, the first visible, enabled
/// button or label whose text marks `ch` with `&`. A push button is
/// pressed where the focus is ([`press_push_button`]). Another button (a
/// check box, a radio button, an owner-drawn one) takes the focus and is
/// clicked (BM_CLICK), or only takes the focus if another control marks
/// `ch` too. A label (or a group box) moves the focus to the next control
/// after it that takes the focus, or presses it if it is a push button
/// (all as `mnemonic2880.c` measured). Hidden controls do not count: a window that shows and hides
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
        let Some(code) = mnemonic_code(ctx, memory, control, wanted) else {
            continue;
        };
        if code & DLGC_STATIC != 0 || window_style(ctx, control) & 0xF == 7 {
            let next = (1..order.len())
                .map(|step| order[(start + index + step) % order.len()])
                .find(|h| window_style(ctx, *h) & WS_TABSTOP != 0);
            if let Some(next) = next {
                let next = tab_stop_of(ctx, dialog, next);
                if send(ctx, memory, next, WM_GETDLGCODE, 0, 0) & DLGC_PUSHBUTTON != 0 {
                    press_push_button(ctx, memory, next);
                } else {
                    dialog_focus(ctx, memory, next);
                }
            }
        } else if code & DLGC_PUSHBUTTON != 0 {
            press_push_button(ctx, memory, control);
        } else if order.iter().any(|&other| other != control && mnemonic_code(ctx, memory, other, wanted).is_some()) {
            dialog_focus(ctx, memory, control);
        } else {
            // (A radio button does not say it was clicked for the focus as
            // well, where the button knows BM_SETDONTCLICK: comctl32 6's,
            // `radio2717.c`, #2717.)
            let radio = code & DLGC_RADIOBUTTON != 0;
            if radio {
                send(ctx, memory, control, BM_SETDONTCLICK, 1, 0);
            }
            set_focus(ctx, memory, control);
            if radio {
                send(ctx, memory, control, BM_SETDONTCLICK, 0, 0);
            }
            send(ctx, memory, control, BM_CLICK, 0, 0);
        }
        return true;
    }
    false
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
            ctx.shared.borrow().gui.arrived();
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
