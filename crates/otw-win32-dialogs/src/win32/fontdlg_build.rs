//! The Font dialog's window and controls (#2466): OTW's own, at the
//! places and with the ids and styles of comdlg32's at 96 DPI (measured:
//! `scripts/windows-oracle/font2466.c`, case `hookonly`, kept in
//! `testdata/font2466-windows.txt`), or the program's template
//! (CF_ENABLETEMPLATE). Places are pixels at 96 DPI, as the file
//! dialogs' are.
//!
//! Not as Windows: the combo boxes have no CBS_OWNERDRAWFIXED (OTW draws
//! their items as text) and scroll their lists (WS_VSCROLL), and stc5,
//! the sample, is visible.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::win32::controls::{self, DialogTemplate};
use crate::win32::fontdlg::{Request, CMB1, CMB2, CMB3, CMB4, CMB5};
use crate::win32::user::{self, CreateParams};
use crate::win32::{unicode, ApiContext, GuestMemory};

/// The client area.
pub const CLIENT: (i32, i32) = (431, 319);

/// The dialog's style: a caption with a system menu, a dialog frame
/// (DS_MODALFRAME, DS_SETFONT, DS_3DLOOK).
pub const STYLE: u32 = 0x80C8_00C4;
/// WS_EX_DLGMODALFRAME, WS_EX_WINDOWEDGE, WS_EX_CONTROLPARENT.
pub const EX_STYLE: u32 = 0x0001_0101;

const OWNER_DRAWN: u32 = 0x30;
const WS_VSCROLL: u32 = 0x0020_0000;

/// A control: its id, class, text, Windows' style and place (x, y,
/// width, height). The effects, Apply and Help are made hidden and
/// disabled; `fontdlg::set_up` shows what Flags ask for.
pub const CONTROLS: [(u32, &str, &str, u32, (i32, i32, i32, i32)); 20] = [
    (0x440, "Static", "&Font:", 0x5002_0000, (11, 11, 60, 15)),
    (CMB1, "ComboBox", "", 0x5001_0B51, (11, 26, 147, 119)),
    (0x441, "Static", "Font st&yle:", 0x5002_0000, (165, 11, 66, 15)),
    (CMB2, "ComboBox", "", 0x5001_0A51, (165, 26, 111, 124)),
    (0x442, "Static", "&Size:", 0x5002_0000, (284, 11, 45, 15)),
    (CMB3, "ComboBox", "", 0x5001_0B51, (285, 26, 54, 115)),
    (0x430, "Button", "Effects", 0x4802_0007, (11, 158, 147, 117)),
    (0x410, "Button", "Stri&keout", 0x4801_0003, (20, 179, 74, 16)),
    (0x411, "Button", "&Underline", 0x4801_0003, (20, 200, 77, 16)),
    (0x443, "Static", "&Color:", 0x4802_0000, (20, 221, 45, 15)),
    (CMB4, "ComboBox", "", 0x4801_0253, (20, 237, 123, 163)),
    (0x431, "Button", "Sample", 0x5002_0007, (165, 158, 174, 70)),
    (0x444, "Static", "", 0x4002_0081, (177, 180, 150, 37)),
    (0x445, "Static", "", 0x5000_0080, (11, 280, 329, 33)),
    (0x446, "Static", "Sc&ript:", 0x5002_0000, (165, 239, 45, 15)),
    (CMB5, "ComboBox", "", 0x5001_0253, (165, 255, 174, 120)),
    (1, "Button", "OK", 0x5003_0001, (347, 26, 68, 23)),
    (2, "Button", "Cancel", 0x5003_0000, (347, 52, 68, 23)),
    (0x402, "Button", "&Apply", 0x4803_0000, (347, 78, 68, 23)),
    (0x40E, "Button", "&Help", 0x4803_0000, (347, 104, 68, 23)),
];

/// A control's style as OTW makes it.
pub fn made_style(class: &str, style: u32) -> u32 {
    if class == "ComboBox" {
        (style & !OWNER_DRAWN) | WS_VSCROLL
    } else {
        style
    }
}

fn titled(text: &str) -> (Vec<u8>, Option<Vec<u16>>) {
    let units: Vec<u16> = text.encode_utf16().collect();
    (unicode::ansi_per_unit(&units), Some(units))
}

/// Where a dialog `width` by `height` comes up: over the middle of its
/// owner, else of the work area, kept on the screen.
fn place(ctx: &ApiContext, owner_top: u32, (width, height): (i32, i32)) -> (i32, i32) {
    let shared = ctx.shared.borrow();
    let area = user::work_area(&shared.gui);
    let over = if owner_top != 0 && shared.gui.window(owner_top).is_some() { user::window_screen_rect(&shared.gui, owner_top) } else { area };
    let x = (over.left + over.right - width) / 2;
    let y = (over.top + over.bottom - height) / 2;
    (x.min(area.right - width).max(area.left), y.min(area.bottom - height).max(area.top))
}

/// A control of a common dialog: as [`CONTROLS`] has them.
pub type Control = (u32, &'static str, &'static str, u32, (i32, i32, i32, i32));

/// OTW's own dialog.
pub(super) fn standard(ctx: &ApiContext, memory: &mut dyn GuestMemory, wide: bool, owner_top: u32) -> u32 {
    build(ctx, memory, "Font", CLIENT, &CONTROLS, wide, owner_top)
}

/// A common dialog of OTW's own, hidden: its title, client area and
/// controls (the Find, Print and Page Setup dialogs' too, #2643).
pub(super) fn build(ctx: &ApiContext, memory: &mut dyn GuestMemory, title: &str, client: (i32, i32), controls: &[Control], wide: bool, owner_top: u32) -> u32 {
    let (l, t, r, b) = user::frame_metrics(&ctx.shared.borrow().gui).nc_insets_for(STYLE, EX_STYLE, false);
    let (width, height) = (client.0 + l + r, client.1 + t + b);
    let (x, y) = place(ctx, owner_top, (width, height));
    let (title, title_wide) = titled(title);
    let dialog = user::create_window(
        ctx,
        memory,
        CreateParams { ex_style: EX_STYLE, class: "#32770".into(), title, title_wide, style: STYLE, x, y, width, height, parent: owner_top, wide, ..CreateParams::default() },
    );
    if dialog == 0 {
        return 0;
    }
    // DLGWINDOWEXTRA: DWLP_MSGRESULT, DWLP_DLGPROC, DWLP_USER.
    let extra = if ctx.shared.borrow().x64 { 48 } else { 12 };
    if let Some(window) = ctx.shared.borrow_mut().gui.window_mut(dialog) {
        window.extra.resize(extra, 0);
    }
    for &(id, class, text, style, (x, y, width, height)) in controls {
        let (title, title_wide) = titled(text);
        user::create_window(
            ctx,
            memory,
            CreateParams {
                // WS_EX_NOPARENTNOTIFY, an edit's WS_EX_CLIENTEDGE.
                ex_style: if class == "Edit" { 0x204 } else { 4 },
                class: class.into(),
                title,
                title_wide,
                style: made_style(class, style),
                x,
                y,
                width,
                height,
                parent: dialog,
                menu: id,
                wide,
                ..CreateParams::default()
            },
        );
    }
    controls::use_shell_font(ctx, dialog);
    dialog
}

/// The program's template as the dialog: its combo boxes drawn by OTW
/// (Windows' own template has them owner-drawn), its WM_INITDIALOG's
/// lParam the CHOOSEFONT whole.
pub(super) fn from_template(ctx: &ApiContext, memory: &mut dyn GuestMemory, request: &Request, mut template: DialogTemplate, owner_top: u32) -> u32 {
    for item in &mut template.items {
        if [CMB1, CMB2, CMB3, CMB4, CMB5].contains(&item.id) {
            item.style = made_style("ComboBox", item.style);
        }
    }
    // WS_POPUP, not WS_CHILD nor WS_VISIBLE yet.
    template.style = (template.style | 0x8000_0000) & !0x5000_0000;
    let dialog = crate::win32::x64::as_call(ctx, &[request.cf], || controls::create_dialog_from_whole(ctx, memory, request.instance, &template, owner_top, 0, request.cf));
    if dialog != 0 && request.wide {
        // (Made with no procedure of the program's yet: a W caller's
        // windows are Unicode ones.)
        let mut shared = ctx.shared.borrow_mut();
        let windows: Vec<u32> = std::iter::once(dialog).chain(user::children(&shared.gui, dialog)).collect();
        for hwnd in windows {
            if let Some(w) = shared.gui.window_mut(hwnd) {
                w.wide_created = true;
            }
        }
    }
    dialog
}
