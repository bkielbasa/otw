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
    win32::{write_cstr, ApiContext, ApiOutcome, GuestMemory, GuestMessage},
};
#[cfg(test)]
use crate::win32::read_cstr;

mod button;
mod button_lines;
#[cfg(test)]
mod button_lines_tests;
mod split_button;
mod statics;
mod edit_layout;
mod edit;
mod edit_change;
mod edit_keys;
mod list_box;
mod list_keys;
#[cfg(test)]
mod list_keys_tests;
mod dir_list;
mod dlg_dir;
mod combo_ex;
// The ComboBox a ComboBoxEx32 holds (#2343).
mod combo_ex_inner;
mod progress;
mod combo;
mod scroll_bar;
mod rich_edit;
mod dialog;
mod message_box;
pub mod mdi_more;
mod progress_window;
// ComboBoxEx32's items and their images (#2214, #2423).
pub mod combo_ex_images;
// What a ComboBoxEx32 does with its ComboBox's owner-draw messages (#2423).
mod combo_ex_draw;

pub use crate::win32::edit_fonts::{
    base_units, base_units_at, combo_closed_height, combo_ex_inner_of, combo_field_height,
    control_font, dialog_base_units, dialog_units_to_pixels, font_base_units, font_cell_height,
    font_or_system, is_combo_class, is_combo_window, map_dialog_units, msg_result, set_msg_result,
    title_ordinal, EditExtras, EditFont, EditFonts, EditUndo, COMBO_FIELD_FRAME, SYSTEM_FONT,
};
use crate::win32::edit_fonts::Placed;
pub use crate::win32::notify_format::*;
pub use crate::win32::printf::*;
pub use button::*;
use statics::*;
pub use edit_layout::*;
pub use edit::edit_set_text;
pub(crate) use edit::*;
use edit_change::*;
pub use list_box::*;
pub use combo_ex::*;
pub use progress::*;
pub use combo::*;
use scroll_bar::*;
pub use rich_edit::*;
pub use dialog::*;
pub use message_box::*;
pub use progress_window::*;

const WS_TABSTOP: u32 = 0x0001_0000;
const WS_GROUP: u32 = 0x0002_0000;

const BN_CLICKED: u32 = 0;
const EN_SETFOCUS: u32 = 0x100;
const EN_KILLFOCUS: u32 = 0x200;
const EN_CHANGE: u32 = 0x300;
const EN_UPDATE: u32 = 0x400;
const EN_MAXTEXT: u32 = 0x501;
const LBN_SELCHANGE: u32 = 1;
const LBN_DBLCLK: u32 = 2;
const LBN_SETFOCUS: u32 = 4;
const LBN_KILLFOCUS: u32 = 5;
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
        orientation: 0,
        out_precision: 0,
        clip_precision: 0,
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

// ── API surface ──────────────────────────────────────────────────────────

pub fn arg_count(name: &str) -> Option<usize> {
    if let Some(count) = dlg_dir::arg_count(name) {
        return Some(count);
    }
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
    if let Some(value) = dlg_dir::dispatch(ctx, memory, name, args) {
        return ok(value);
    }
    // A 64-bit program's pointers whole: above 4 GiB with a low half of 0
    // is no NULL, under 0x10000 no resource ID (#2028).
    let arg = |index: usize| crate::win32::x64::whole_arg(ctx, args, index);
    match name {
        // A 64-bit program's template (or its name, an ID only when the
        // whole value is under 0x10000) and dwInitParam whole, its module
        // as the subsystem knows it (#2161).
        "DialogBoxParamA" | "CreateDialogParamA" => {
            let instance = crate::win32::vmem::images::internal_address(ctx, memory, arg(0));
            let template_name = user::res_name_at(memory, arg(1));
            let Some((template, _)) = user::find_resource_any(
                ctx,
                memory,
                instance,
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
            let dialog = create_dialog_at(ctx, memory, instance, u64::from(template), args[2], args[3], arg(4));
            if name == "CreateDialogParamA" {
                return ok(dialog);
            }
            if dialog == 0 {
                return ok(u32::MAX);
            }
            ok(run_modal(ctx, memory, dialog, args[2]))
        }
        "DialogBoxIndirectParamA" | "CreateDialogIndirectParamA" => {
            let instance = crate::win32::vmem::images::internal_address(ctx, memory, arg(0));
            let dialog = create_dialog_at(ctx, memory, instance, arg(1), args[2], args[3], arg(4));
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
        // The text's pointer whole as the message's lParam, as if the
        // program sent it (SendMessage's window, message, wParam, lParam),
        // for the item's procedure and DefWindowProc (#2028).
        "SetDlgItemTextA" => {
            let item = dialog_item(ctx, args[0], args[1]);
            let own = [u64::from(item), u64::from(WM_SETTEXT), 0, arg(2)];
            let sent = crate::win32::x64::as_call(ctx, &own, || send(ctx, memory, item, WM_SETTEXT, 0, own[3] as u32));
            ok(sent.max((item != 0) as u32))
        }
        "GetDlgItemTextA" => {
            let item = dialog_item(ctx, args[0], args[1]);
            if item == 0 {
                let _ = crate::win32::write_cstr_at(memory, arg(2), b"");
                return ok(0);
            }
            let own = [u64::from(item), u64::from(WM_GETTEXT), u64::from(args[3]), arg(2)];
            ok(crate::win32::x64::as_call(ctx, &own, || send(ctx, memory, item, WM_GETTEXT, args[3], own[3] as u32)))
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
            if arg(2) != 0 {
                use crate::win32::GuestMemoryAt;
                let _ = memory.write_u32_at(arg(2), parsed.is_some() as u32);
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
            ok(crate::win32::unicode::send_in_form(ctx, memory, item, args[2], args[3], args[4], send))
        }
        "IsDialogMessageA" => {
            // The thread's message filter hooks first, with the program's
            // own MSG (MSGF_DIALOGBOX, Wine's IsDialogMessageW, #802).
            if !is_window(ctx, args[0]) {
                return ok(0);
            }
            // (The MSG whole: a 64-bit program's may be above 4 GiB, #2062.)
            let msg = crate::win32::x64::whole_arg(ctx, args, 1);
            if crate::win32::inputhook::call_msg_filter(ctx, memory, msg, crate::win32::inputhook::MSGF_DIALOGBOX) {
                return ok(1);
            }
            let message = user::read_message_at(memory, msg);
            ok(is_dialog_message(ctx, memory, args[0], message) as u32)
        }
        "MapDialogRect" => {
            // In the dialog's own base units (its template's font).
            let units = dialog_base_units(&ctx.shared.borrow(), args[0]);
            // (The RECT at its whole address, #2028.)
            let rect = gdi::read_rect_at(memory, arg(1)).unwrap_or_default();
            let (left, top) = map_dialog_units(rect.left, rect.top, units);
            let (right, bottom) = map_dialog_units(rect.right, rect.bottom, units);
            let _ = gdi::write_rect_at(memory, arg(1), Rect::new(left, top, right, bottom));
            ok(1)
        }
        "GetDialogBaseUnits" => {
            // (At the calling thread's DPI, #1773: 10 x 20 above 96.)
            let dpi = crate::win32::dpi::thread_dpi(&ctx.shared.borrow(), memory.current_thread());
            let (bx, by) = base_units_at(dpi);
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
mod dialog_tests;

#[cfg(test)]
mod enter3022_tests;

#[cfg(test)]
mod shell_dlg_tests;

#[cfg(test)]
mod high_tests;

#[cfg(test)]
mod dialog_high_tests;

#[cfg(test)]
mod tests;

#[cfg(test)]
mod static_icon_tests;
#[cfg(test)]
mod static_bitmap_tests;

#[cfg(test)]
mod edit_tests;

#[cfg(test)]
mod ctrla2136_tests;

#[cfg(test)]
mod radio2717_tests;

#[cfg(test)]
mod bm_click_tests;

#[cfg(test)]
mod mnemonic2880_tests;

#[cfg(test)]
mod bm_click_between_tests;

#[cfg(test)]
mod unicode_tests;

#[cfg(test)]
mod button_tests;

#[cfg(test)]
mod overhang_label_tests;

#[cfg(test)]
mod message_box_tests;

#[cfg(test)]
mod message_box_move_tests;

#[cfg(test)]
mod list_box_tests;

#[cfg(test)]
mod text_high_tests;

#[cfg(test)]
mod item_data_high_tests;

#[cfg(test)]
mod item_data_windows_tests;

#[cfg(test)]
mod rect_high_tests;

#[cfg(test)]
mod button_margin_tests;

#[cfg(test)]
mod dir_list_tests;

#[cfg(test)]
mod statics_text_tests;

#[cfg(test)]
mod dlg_item_high_tests;

#[cfg(test)]
mod sent_text_high_tests;

#[cfg(test)]
mod range_high_tests;
#[cfg(test)]
mod rich2936_tests;
#[cfg(test)]
mod rich2951_tests;

#[cfg(test)]
mod edit2717_tests;

#[cfg(test)]
mod ctl2261_tests;

/// Send WM_DRAWITEM to `parent` with a DRAWITEMSTRUCT in the process's
/// layout: CtlType, CtlID, itemID, itemAction, itemState, hwndItem, hDC,
/// rcItem (0, 0, width, height), itemData 0.
fn send_draw_item(ctx: &ApiContext, memory: &mut dyn GuestMemory, parent: u32, fields: [u32; 7], (width, height): (i32, i32)) {
    send_draw_item_at(ctx, memory, parent, fields, Rect::new(0, 0, width, height), 0);
}

/// [`send_draw_item`] of an item at `rect` with its item data.
/// (`data`, the itemData, pointer-sized: a 64-bit program's whole, #2082.)
fn send_draw_item_at(ctx: &ApiContext, memory: &mut dyn GuestMemory, parent: u32, fields: [u32; 7], rect: Rect, data: u64) {
    let dis = user::scratch(ctx, 80);
    let _ = memory.write_bytes(dis, &[0u8; 80]);
    let view = crate::win32::x64::View::new(memory, &crate::win32::x64::DRAWITEMSTRUCT, dis);
    for (index, value) in fields.into_iter().enumerate() {
        view.set(memory, index, value);
    }
    let _ = gdi::write_rect(memory, view.at(7), rect);
    view.set_wide(memory, 8, data);
    send(ctx, memory, parent, 0x002B, fields[1], dis);
    user::free_scratch(ctx, dis);
}

// An owner-drawn combo box's field, its parent's to draw (#2187).
mod combo_field;
#[cfg(test)]
mod combo_field_tests;

// Controls of a program's class over a built-in one (#2798).
#[cfg(test)]
mod superclass_tests;

// A dialog's tab-page texture (EnableThemeDialogTexture, #2219).
#[cfg(test)]
mod dialog_texture_tests;

// Scroll bars' colours and WM_CTLCOLORSCROLLBAR (#2252, #2245).
#[cfg(test)]
mod bar_colour_tests;
#[cfg(test)]
mod repeats2287_tests;
#[cfg(test)]
mod mdi_tests;
#[cfg(test)]
mod mdi_bar_tests;
#[cfg(test)]
mod mdi_more_tests;
#[cfg(test)]
mod mdi_keys_tests;
#[cfg(test)]
mod mdi_scroll_tests;
#[cfg(test)]
mod arrange_tests;
#[cfg(test)]
mod scrollctl_tests;
#[cfg(test)]
mod hittest_tests;
#[cfg(test)]
mod nccreate2797_tests;
#[cfg(test)]
mod layered_tests;
#[cfg(test)]
mod resuse2483_support;
#[cfg(test)]
mod resuse2483_tests;
#[cfg(test)]
mod core_split_tests;

/// USER32's built-in controls, dialogs, message boxes, menus and
/// `uxtheme.dll`, registered with the Win32 core (#2821).
pub struct ControlsFamily;

/// What `leaves` registers.
pub static DLL: ControlsFamily = ControlsFamily;

impl crate::win32::dlls::Dll for ControlsFamily {
    fn name(&self) -> &'static str {
        "controls"
    }

    fn order(&self) -> u8 {
        135
    }

    fn reset_for_process(&self, shared: &mut crate::win32::SharedState) {
        shared.ext.reset::<crate::win32::uxtheme::UxThemeExt>();
    }

    fn window_proc(&self, ctx: &ApiContext, memory: &mut dyn GuestMemory, proc_name: &str, hwnd: u32, msg: u32, wparam: u32, lparam: u32) -> Option<u32> {
        Some(match proc_name {
            "DefDlgProcA" => def_dlg_proc(ctx, memory, hwnd, msg, wparam, lparam),
            "OTW_MenuProc" => crate::win32::menu::menu_proc(ctx, memory, hwnd, msg, wparam, lparam),
            "OTW_ComboBoxExProc" => combo_ex_proc(ctx, memory, hwnd, msg, wparam, lparam),
            "OTW_ProgressProc" => progress_proc(ctx, memory, hwnd, msg, wparam, lparam),
            "OTW_ButtonProc" | "OTW_StaticProc" | "OTW_EditProc" | "OTW_RichEditProc"
            | "OTW_ListBoxProc" | "OTW_ComboBoxProc" | "OTW_ScrollBarProc" => {
                control_proc(ctx, memory, proc_name, hwnd, msg, wparam, lparam)
            }
            _ => return None,
        })
    }

    fn uxtheme_arg_count(&self, name: &str) -> Option<usize> {
        crate::win32::uxtheme::arg_count(name)
    }

    fn uxtheme_call(&self, ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u32]) -> Option<ApiOutcome> {
        crate::win32::uxtheme::dispatch(ctx, memory, name, args)
    }

    fn uxtheme_ordinal_name(&self, dll: &str, ordinal: u16) -> Option<&'static str> {
        crate::win32::uxtheme::ordinal_name(dll, ordinal)
    }

    fn uxtheme_ordinal_arg_count(&self, name: &str) -> Option<usize> {
        crate::win32::uxtheme::ordinal_arg_count(name)
    }

    fn uxtheme_ordinal_call(&self, ctx: &ApiContext, name: &str, args: &[u32]) -> Option<ApiOutcome> {
        crate::win32::uxtheme::dispatch_ordinal(ctx, name, args)
    }

    fn named_ordinal(&self, dll: &str, ordinal: u16) -> Option<&'static str> {
        crate::win32::uxtheme::named_ordinal(dll, ordinal)
    }

    fn user_arg_count(&self, name: &str) -> Option<usize> {
        crate::win32::menu::arg_count(name).or_else(|| arg_count(name))
    }

    fn user_call(&self, ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u32], count: usize, caller: u32) -> Option<ApiOutcome> {
        crate::win32::menu::register_hooks();
        if crate::win32::menu::arg_count(name).is_some() {
            return crate::win32::menu::dispatch(ctx, memory, name, args, count);
        }
        if arg_count(name).is_some() {
            return dispatch(ctx, memory, name, args, count, caller);
        }
        None
    }

    fn message_box(&self, ctx: &ApiContext, memory: &mut dyn GuestMemory, owner: u32, text: &[u16], caption: &[u16], kind: u32, wide: bool) -> Option<u32> {
        Some(message_box_wide(ctx, memory, owner, text, caption, kind, wide))
    }

    fn mdi_more_windows(&self, ctx: &ApiContext, memory: &mut dyn GuestMemory, frame: u32, client: u32) -> bool {
        mdi_more::run(ctx, memory, frame, client);
        true
    }
}
