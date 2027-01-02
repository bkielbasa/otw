//! Message boxes.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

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
pub(super) fn message_box_icon_params(dialog: u32, kind: u32) -> Option<(CreateParams, u32)> {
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
pub(super) fn message_box_owner(gui: &crate::win32::GuiState, owner: u32) -> (u32, u32) {
    if owner != 0 {
        let top = gui.top_level_for(owner).unwrap_or(owner);
        (top, top)
    } else {
        (0, gui.active_hwnd)
    }
}

const MB_TASKMODAL: u32 = 0x2000;
/// MessageBox's MB_RIGHT: the text right-justified.
pub(super) const MB_RIGHT: u32 = 0x0008_0000;
/// MB_RTLREADING: the box mirrored (Microsoft's "Window layout and
/// mirroring": message boxes do not inherit a layout; MB_RTLREADING
/// mirrors one).
pub(super) const MB_RTLREADING: u32 = 0x0010_0000;
pub(super) const WS_EX_RIGHT: u32 = 0x1000;

/// A message box's extended style, as Windows makes it (#811, #828:
/// Windows Server 2022 and 2025, run 50311576625): a modal frame;
/// WS_EX_LAYOUTRTL with MB_RTLREADING (and no WS_EX_RTLREADING);
/// WS_EX_RIGHT with MB_RIGHT alone. And WS_EX_WINDOWEDGE |
/// WS_EX_CONTROLPARENT: a plain box's is 0x00010101 (#844, run
/// 50324295889).
pub(super) fn message_box_ex_style(kind: u32) -> u32 {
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
pub(super) fn message_box_text_ex_style(kind: u32) -> u32 {
    const WS_EX_NOPARENTNOTIFY: u32 = 0x4;
    WS_EX_NOPARENTNOTIFY | if kind & MB_RIGHT != 0 && kind & MB_RTLREADING == 0 { WS_EX_RIGHT } else { 0 }
}

/// A message box's text control's style: SS_NOPREFIX, and SS_RIGHT with
/// exactly one of MB_RIGHT and MB_RTLREADING. With both the text is
/// SS_LEFT, which in the mirrored box is its right; with MB_RTLREADING
/// alone it is SS_RIGHT there, the box's left. (As Windows, #828: run
/// 50311576625.)
pub(super) fn message_box_text_style(kind: u32) -> u32 {
    const SS_RIGHT: u32 = 0x2;
    let right = (kind & MB_RIGHT != 0) != (kind & MB_RTLREADING != 0);
    // (WS_GROUP | SS_EDITCONTROL too: 0x50022080, #844.)
    WS_CHILD | WS_VISIBLE | 0x0002_0000 | 0x2000 | 0x80 | if right { SS_RIGHT } else { 0 }
}

/// The windows an MB_TASKMODAL box with no owner disables while it is
/// up, as on Windows: the calling thread's top-level windows that are
/// enabled (and only those, so that they are the ones enabled again).
pub(super) fn task_modal_windows(gui: &crate::win32::GuiState, thread: u32) -> Vec<u32> {
    gui.windows.iter().filter(|w| w.parent == 0 && w.thread == thread && !w.disabled).map(|w| w.hwnd).collect()
}

/// Enable or disable each of `windows` that still exists.
pub(super) fn set_windows_disabled(gui: &mut crate::win32::GuiState, windows: &[u32], disabled: bool) {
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
pub(super) fn wide_title(units: &[u16]) -> (Vec<u8>, Option<Vec<u16>>) {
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
    let (owner_top, centre_on) = if owner != 0 {
        let top = user::owner_top(ctx, owner);
        (top, top)
    } else {
        message_box_owner(&ctx.shared.borrow().gui, 0)
    };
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
    let modal_owner = user::ModalOwner::disable(ctx, memory, owner_top);
    show_window(ctx, memory, dialog, 5);
    if first != 0 {
        set_focus(ctx, memory, first);
    }
    let result = run_modal_with(ctx, memory, dialog, modal_owner);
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
pub(super) fn make_message_box(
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
    let (l, t, r, b) = user::frame_metrics(&ctx.shared.borrow().gui).nc_insets_for(style, user::WS_EX_DLGMODALFRAME, false);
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
