//! A dialog's tab-page texture: `EnableThemeDialogTexture` and
//! `IsThemeDialogTextureEnabled`, and what DefDlgProc does with it (#2219).
//!
//! A dialog on a tab page (Notepad++'s Find dialog, whose tab control
//! covers its client area with its controls over it; a property sheet's
//! page) asks for the tab's body as its background with
//! `EnableThemeDialogTexture(ETDT_ENABLETAB)`. Its DefDlgProc then erases
//! with the texture and answers WM_CTLCOLORSTATIC / BTN / DLG / MSGBOX with
//! a brush of it, so that its statics, check boxes and group boxes look
//! transparent on the page. Measured on Windows Server 2025 (tex2219.c,
//! run 51825651471, see scripts/windows-oracle/notes/tex2219.md; replayed
//! by `controls/dialog_texture_tests.rs`):
//!
//! - The flags replace the dialog's (0 changes nothing); ETDT_DISABLE
//!   wins. With comctl32 6
//!   ETDT_ENABLE is implied: before any call and after a call without
//!   ETDT_DISABLE `IsThemeDialogTextureEnabled` is 1, and ETDT_USETABTEXTURE
//!   alone draws the texture. Without comctl32 6 nothing is implied: 0
//!   before any call, 1 once ENABLE or a texture flag is set, and the
//!   texture is drawn only with ETDT_ENABLE and a texture flag. Any window
//!   takes the flags; NULL and a handle of no window fail with
//!   HRESULT_FROM_WIN32(ERROR_INVALID_WINDOW_HANDLE).
//! - WM_ERASEBKGND (and WM_PRINTCLIENT, which then answers 1) fills the
//!   client area with the texture. WM_CTLCOLORDLG (which the erase sends)
//!   answers the texture's brush and makes it; until then WM_CTLCOLORSTATIC
//!   and BTN answer the usual system brush (WM_PRINTCLIENT, a resize or an
//!   erase before the call make none), from then on the texture's, also
//!   after ETDT_DISABLE and ETDT_ENABLETAB again.
//! - Then WM_CTLCOLORSTATIC and WM_CTLCOLORBTN answer the texture's brush
//!   with the DC's background mode TRANSPARENT, its background colour
//!   COLOR_BTNFACE, its text colour left as it was and its brush origin
//!   moved so that the brush lines up with the dialog's (minus the
//!   control's place in the dialog's client area). WM_CTLCOLORDLG and
//!   WM_CTLCOLORMSGBOX answer the same brush and leave the DC as it was;
//!   EDIT, LISTBOX and SCROLLBAR are not changed.
//!
//! Windows' texture is the theme's TABP_BODY (TABP_AEROWIZARDBODY for the
//! Aero wizard flag), the colour of its tab pane; OTW's is its own look's.
//! Windows' brush is a 1 x 1 pattern brush; OTW's a solid one (its
//! controls fill with solid brushes).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::win32::{gdi, gfx, user, ApiContext, GuestMemory};

pub const ETDT_DISABLE: u32 = 0x1;
pub const ETDT_ENABLE: u32 = 0x2;
pub const ETDT_USETABTEXTURE: u32 = 0x4;
pub const ETDT_USEAEROWIZARDTABTEXTURE: u32 = 0x8;
/// HRESULT_FROM_WIN32(ERROR_INVALID_WINDOW_HANDLE).
pub const E_INVALID_WINDOW_HANDLE: u32 = 0x8007_0578;

const WM_CTLCOLORMSGBOX: u32 = 0x0132;
const WM_CTLCOLORBTN: u32 = 0x0135;
const WM_CTLCOLORDLG: u32 = 0x0136;
const WM_CTLCOLORSTATIC: u32 = 0x0138;
/// TABP_BODY and TABP_AEROWIZARDBODY (vssym32.h).
const TABP_BODY: i32 = 10;
const TABP_AEROWIZARDBODY: i32 = 11;

/// One window's texture: the flags it was given, and whether it has
/// erased with the texture since (WM_CTLCOLOR* answers it from then on).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Texture {
    pub flags: u32,
    pub ready: bool,
}

/// The flags in force: `set` as given (None: never set), with comctl32 6
/// (`v6`) ETDT_ENABLE implied unless ETDT_DISABLE is there.
pub fn effective(set: Option<u32>, v6: bool) -> u32 {
    match set {
        Some(flags) if flags & ETDT_DISABLE != 0 => flags,
        Some(flags) if v6 => flags | ETDT_ENABLE,
        Some(flags) => flags,
        None if v6 => ETDT_ENABLE,
        None => 0,
    }
}

/// What `IsThemeDialogTextureEnabled` answers for these flags.
pub fn enabled(set: Option<u32>, v6: bool) -> bool {
    let flags = effective(set, v6);
    flags & ETDT_DISABLE == 0 && flags & (ETDT_ENABLE | ETDT_USETABTEXTURE | ETDT_USEAEROWIZARDTABTEXTURE) != 0
}

/// The theme part the dialog's background is drawn with, if any.
pub fn part(set: Option<u32>, v6: bool) -> Option<i32> {
    let flags = effective(set, v6);
    if flags & ETDT_DISABLE != 0 || flags & ETDT_ENABLE == 0 {
        None
    } else if flags & ETDT_USETABTEXTURE != 0 {
        Some(TABP_BODY)
    } else if flags & ETDT_USEAEROWIZARDTABTEXTURE != 0 {
        Some(TABP_AEROWIZARDBODY)
    } else {
        None
    }
}

/// `EnableThemeDialogTexture(hwnd, flags)`.
pub fn enable(ctx: &ApiContext, hwnd: u32, flags: u32) -> u32 {
    if hwnd == 0 || !user::is_window(ctx, hwnd) {
        return E_INVALID_WINDOW_HANDLE;
    }
    // (0 changes nothing: after ETDT_USETABTEXTURE, 0 left a program
    // without comctl32 6 enabled, where 0 on a fresh dialog is not.)
    if flags == 0 {
        return 0;
    }
    let mut shared = ctx.shared.borrow_mut();
    // (Its brush, once made, stays: ETDT_DISABLE and ETDT_ENABLETAB again
    // answer it at once.)
    shared.ext.get_mut::<super::UxThemeExt>().dialog_textures.entry(hwnd).or_default().flags = flags;
    0
}

/// `IsThemeDialogTextureEnabled(hwnd)`.
pub fn is_enabled(ctx: &ApiContext, hwnd: u32) -> u32 {
    if hwnd == 0 || !user::is_window(ctx, hwnd) {
        return 0;
    }
    let shared = ctx.shared.borrow();
    let flags = shared.ext.find::<super::UxThemeExt>().and_then(|e| e.dialog_textures.get(&hwnd)).map(|t| t.flags);
    u32::from(enabled(flags, shared.uxtheme.themed))
}

/// The colour of `dialog`'s texture, if it is drawn with one (not in high
/// contrast, where OTW draws nothing themed).
fn colour(ctx: &ApiContext, dialog: u32) -> Option<gfx::Rgb> {
    let part = {
        let shared = ctx.shared.borrow();
        let flags = shared.ext.find::<super::UxThemeExt>().and_then(|e| e.dialog_textures.get(&dialog)).map(|t| t.flags);
        part(flags, shared.uxtheme.themed)?
    };
    if crate::win32::access::high_contrast() {
        return None;
    }
    super::look::look(super::look::Class::Tab, part, 1).and_then(|look| look.fill)
}

/// The process's brush of `colour` (made once, kept).
fn brush(ctx: &ApiContext, colour: gfx::Rgb) -> u32 {
    let mut shared = ctx.shared.borrow_mut();
    let shared = &mut *shared;
    let brushes = &mut shared.ext.get_mut::<super::UxThemeExt>().texture_brushes;
    if let Some(&(_, handle)) = brushes.iter().find(|(c, _)| *c == colour) {
        if shared.gdi.objects.contains_key(&handle) {
            return handle;
        }
    }
    let handle = shared.gdi.insert(gdi::GdiObject::Brush(gdi::Brush::Solid(gfx::rgb_to_colorref(colour))));
    brushes.retain(|(c, _)| *c != colour);
    brushes.push((colour, handle));
    handle
}

/// Fill `dialog`'s client area in `hdc` with its texture, as its
/// WM_PRINTCLIENT does (without making the brush WM_CTLCOLORSTATIC
/// answers: Windows' answered the system brush after it); false (nothing
/// drawn) if it has none.
pub fn print_client(ctx: &ApiContext, memory: &mut dyn GuestMemory, dialog: u32, hdc: u32) -> bool {
    let Some(colour) = colour(ctx, dialog) else {
        return false;
    };
    let Some(window) = ctx.shared.borrow().gui.window(dialog).cloned() else {
        return false;
    };
    let (cw, ch) = user::client_size(&window);
    gdi::with_dc_in(ctx, memory, hdc, |dctx| Some(gdi::Reach::filling(dctx.rect(0, 0, cw, ch), true)), |target, dctx| {
        let device = dctx.rect(0, 0, cw, ch);
        target.fill_rect(device, &gfx::Fill::Solid(colour), gfx::R2_COPYPEN, dctx.brush_origin(), dctx.mono);
    });
    true
}

/// DefDlgProc's answer to WM_CTLCOLOR* `message` for a dialog with a
/// texture: the texture's brush, and the DC set up as on Windows; None to
/// answer as without a texture. WM_CTLCOLORDLG (which its WM_ERASEBKGND
/// sends) makes the brush; the others answer it only from then on.
pub fn ctl_color(ctx: &ApiContext, dialog: u32, message: u32, hdc: u32, control: u32) -> Option<u32> {
    if !matches!(message, WM_CTLCOLORMSGBOX | WM_CTLCOLORBTN | WM_CTLCOLORDLG | WM_CTLCOLORSTATIC) {
        return None;
    }
    let colour = colour(ctx, dialog)?;
    {
        let mut shared = ctx.shared.borrow_mut();
        let texture = shared.ext.get_mut::<super::UxThemeExt>().dialog_textures.get_mut(&dialog)?;
        if message == WM_CTLCOLORDLG {
            texture.ready = true;
        } else if !texture.ready {
            return None;
        }
    }
    let handle = brush(ctx, colour);
    if matches!(message, WM_CTLCOLORSTATIC | WM_CTLCOLORBTN) {
        let mut shared = ctx.shared.borrow_mut();
        // The control's place in the dialog's client area (a NULL one is
        // the screen's corner, as Windows maps it).
        let (dx, dy) = user::client_screen_origin(&shared.gui, dialog);
        let (cx, cy) = if control == 0 { (0, 0) } else { user::window_screen_origin(&shared.gui, control) };
        let face = gfx::rgb_to_colorref(crate::win32::gdi::sys_color(15));
        if let Some(dc) = shared.gdi.dcs.get_mut(&hdc) {
            dc.attrs.bk_mode = 1;
            dc.attrs.bk_color = face;
            dc.attrs.brush_org = (dx - cx, dy - cy);
        }
    }
    Some(handle)
}
