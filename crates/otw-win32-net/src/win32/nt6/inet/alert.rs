//! InternetErrorDlg for errors other than a 401 or a 407 (#1021): the
//! security alerts (a certificate's problems, a redirect, mixed content)
//! and what the other errors return.
//!
//! Measured on Windows Server 2025 (`scripts/windows-oracle/auth1005.cpp`
//! "w86", runs 50516904481 and 50518538358, a window passed):
//!
//! - a dialog of its own for ERROR_INTERNET_INVALID_CA (12045),
//!   SEC_CERT_CN_INVALID (12038), SEC_CERT_DATE_INVALID (12037),
//!   SEC_CERT_ERRORS (12055), SEC_CERT_REV_FAILED (12057),
//!   SEC_CERT_REVOKED (12170), MIXED_SECURITY (12041),
//!   HTTPS_HTTP_SUBMIT_REDIR (12052), BAD_AUTO_PROXY_SCRIPT (12166),
//!   HTTP_REDIRECT_NEEDS_CONFIRMATION (12168) and PROXY_ALERT (12061),
//!   whatever the flags (none or all three) and whatever the request
//!   (a 200, a request whose TLS handshake failed, also a NULL request
//!   handle). Each is a classic dialog (`#32770`, MS Shell Dlg 8)
//!   owned by the window's top-level window, its rows where [`spec`]
//!   puts them;
//! - its "yes" button returns ERROR_SUCCESS and, for a certificate's
//!   problem, adds the SECURITY_FLAG_IGNORE_ flag for it to the
//!   request's INTERNET_OPTION_SECURITY_FLAGS (INVALID_CA 0x100,
//!   CN_INVALID 0x1000, DATE_INVALID 0x2000, measured on requests whose
//!   handshake had failed; on a plain http request the flags stay 0);
//!   the other buttons, Escape and the close box return
//!   ERROR_CANCELLED (1223) and change nothing. SEC_CERT_REVOKED's
//!   alert has only OK, which returns ERROR_CANCELLED; PROXY_ALERT's
//!   (an empty, unowned box) returns ERROR_SUCCESS. MIXED_SECURITY asks
//!   whether to show only the secure content: its Yes (id 2, the
//!   default) cancels, its No (id 1) goes on;
//! - no dialog for the others. HTTP_TO_HTTPS_ON_REDIR (12039),
//!   HTTPS_TO_HTTP_ON_REDIR (12040), CHG_POST_IS_NON_SECURE (12042),
//!   POST_IS_NON_SECURE (12043) and INCORRECT_PASSWORD on an answer
//!   that is not a 401 or a 407 (12014) return ERROR_SUCCESS;
//!   CLIENT_AUTH_CERT_NEEDED (12044) and SEC_CERT_WEAK_SIGNATURE (12062)
//!   ERROR_CANCELLED; INSERT_CDROM (12053) ERROR_CALL_NOT_IMPLEMENTED
//!   (120); any other code (SEC_CERT_NO_REV, SEC_INVALID_CERT,
//!   CLIENT_AUTH_NOT_SETUP, FORTEZZA_LOGIN_NEEDED,
//!   SECURITY_CHANNEL_ERROR, TIMEOUT, NAME_NOT_RESOLVED,
//!   ERROR_ACCESS_DENIED, ERROR_SUCCESS) ERROR_SUCCESS with the three
//!   flags and ERROR_CANCELLED with none (which of the three it is was
//!   not measured: OTW takes FLAGS_ERROR_UI_FILTER_FOR_ERRORS);
//! - a NULL request handle with INCORRECT_PASSWORD or
//!   CLIENT_AUTH_CERT_NEEDED: ERROR_INVALID_PARAMETER;
//! - redirects between http and https are followed without asking
//!   (HttpSendRequest never fails with 12039 or 12040 there), and a POST
//!   over http is sent without asking.
//!
//! The texts are OTW's own. View Certificate and More Info are there,
//! as on Windows, and do nothing yet (#1054).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::dialog::Item;
use crate::win32::{controls, user, ApiContext, GuestMemory};

pub const ERROR_CANCELLED: u32 = 1223;
pub const ERROR_CALL_NOT_IMPLEMENTED: u32 = 120;
/// FLAGS_ERROR_UI_FILTER_FOR_ERRORS and _FLAGS_CHANGE_OPTIONS.
pub const FLAGS_FILTER_FOR_ERRORS: u32 = 0x01;
pub const FLAGS_CHANGE_OPTIONS: u32 = 0x02;

pub const INVALID_CA: u32 = 12045;
pub const CERT_CN_INVALID: u32 = 12038;
pub const CERT_DATE_INVALID: u32 = 12037;
pub const CERT_ERRORS: u32 = 12055;
pub const CERT_REV_FAILED: u32 = 12057;
pub const CERT_REVOKED: u32 = 12170;
pub const MIXED_SECURITY: u32 = 12041;
pub const HTTPS_HTTP_SUBMIT_REDIR: u32 = 12052;
pub const BAD_AUTO_PROXY_SCRIPT: u32 = 12166;
pub const REDIRECT_NEEDS_CONFIRMATION: u32 = 12168;
pub const PROXY_ALERT: u32 = 12061;
pub const INCORRECT_PASSWORD: u32 = 12014;
pub const CLIENT_AUTH_CERT_NEEDED: u32 = 12044;

/// The ids of the buttons that do not end the dialog, and of the icon.
pub const ID_VIEW_CERTIFICATE: u32 = 1630;
pub const ID_MORE_INFO: u32 = 1181;
pub const ID_ICON: u32 = 4050;
pub const ID_DO_NOT_ASK: u32 = 1001;

/// Whether `error` has a dialog of its own.
pub fn has_dialog(error: u32) -> bool {
    matches!(
        error,
        INVALID_CA
            | CERT_CN_INVALID
            | CERT_DATE_INVALID
            | CERT_ERRORS
            | CERT_REV_FAILED
            | CERT_REVOKED
            | MIXED_SECURITY
            | HTTPS_HTTP_SUBMIT_REDIR
            | BAD_AUTO_PROXY_SCRIPT
            | REDIRECT_NEEDS_CONFIRMATION
            | PROXY_ALERT
    )
}

/// What InternetErrorDlg returns, without a dialog, for an error that
/// has none.
pub fn without_dialog(error: u32, flags: u32) -> u32 {
    match error {
        12039 | 12040 | 12042 | 12043 | INCORRECT_PASSWORD => 0,
        CLIENT_AUTH_CERT_NEEDED | 12062 => ERROR_CANCELLED,
        12053 => ERROR_CALL_NOT_IMPLEMENTED,
        _ if flags & FLAGS_FILTER_FOR_ERRORS != 0 => 0,
        _ => ERROR_CANCELLED,
    }
}

/// The SECURITY_FLAG_IGNORE_ flag that going on past `error` adds.
pub fn ignore_flag(error: u32) -> u32 {
    match error {
        INVALID_CA => 0x0100,
        CERT_CN_INVALID => 0x1000,
        CERT_DATE_INVALID => 0x2000,
        _ => 0,
    }
}

/// An alert: its caption, client size, controls, default button and the
/// button that goes on (any other ends it cancelled).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Spec {
    pub title: &'static str,
    pub size: (i32, i32),
    pub items: Vec<Item>,
    pub default: u32,
    pub go_on: u32,
}

const WS_TABSTOP: u32 = 0x0001_0000;
const BS_DEFPUSHBUTTON: u32 = 0x0001;
const BS_AUTOCHECKBOX: u32 = 0x0003;
const SS_ICON: u32 = 0x0003;

fn text(id: u32, text: &str, (left, top, right, bottom): (i32, i32, i32, i32)) -> Item {
    Item { id, class: "Static", text: text.into(), style: 0, rect: (left, top, right - left, bottom - top) }
}

fn icon(id: u32, x: i32, y: i32, size: i32) -> Item {
    Item { id, class: "Static", text: String::new(), style: SS_ICON, rect: (x, y, size, size) }
}

fn button(id: u32, label: &str, x: i32, y: i32, width: i32) -> Item {
    Item { id, class: "Button", text: label.into(), style: WS_TABSTOP, rect: (x, y, width, 23) }
}

/// Yes, No and View Certificate (and More Info) in a row at `y`, at
/// `xs`, as Windows' certificate alerts have them.
fn certificate_buttons(xs: &[i32], y: i32) -> Vec<Item> {
    let labels = [(1, "&Yes", 75), (2, "&No", 75), (ID_VIEW_CERTIFICATE, "&View Certificate", 104), (ID_MORE_INFO, "&More Info", 75)];
    xs.iter().zip(labels).map(|(&x, (id, label, width))| button(id, label, x, y, width)).collect()
}

/// The alert for `error` (one [`has_dialog`] says has one; None for
/// SEC_CERT_REVOKED and PROXY_ALERT, which are message boxes).
pub fn spec(error: u32) -> Option<Spec> {
    let alert = "Security Alert";
    let (title, size, items, default, go_on) = match error {
        INVALID_CA => {
            let mut items = vec![
                icon(ID_ICON, 21, 11, 32),
                text(0xFFFF, "The site's connection is secure only if its certificate can be trusted.", (63, 11, 329, 39)),
                text(0xFFFF, "No authority this computer trusts has signed the site's certificate. Go on anyway?", (63, 52, 329, 86)),
            ];
            items.extend(certificate_buttons(&[68, 147, 227, 335], 104));
            (alert, (489, 150), items, 2, 1)
        }
        CERT_CN_INVALID => {
            let mut items = vec![
                icon(ID_ICON, 21, 11, 32),
                text(0xFFFF, "OTW cannot confirm that this connection is to the site it is meant for. Go on anyway?", (68, 10, 410, 39)),
                text(0xFFFF, "The name in the site's certificate is not the name of the site.", (68, 55, 410, 89)),
            ];
            items.extend(certificate_buttons(&[68, 147, 227, 335], 101));
            (alert, (423, 146), items, 2, 1)
        }
        CERT_DATE_INVALID | CERT_REV_FAILED => {
            let message = if error == CERT_DATE_INVALID {
                "The site's certificate is out of date or not valid yet. Go on anyway?"
            } else {
                "Whether the site's certificate has been withdrawn cannot be found out. Go on anyway?"
            };
            let mut items = vec![icon(ID_ICON, 15, 16, 32), text(0xFFFF, message, (56, 16, 392, 52))];
            items.extend(certificate_buttons(&[135, 213, 291], 73));
            (alert, (413 + if error == CERT_REV_FAILED { 10 } else { 0 }, 107), items, if error == CERT_REV_FAILED { 1 } else { 2 }, 1)
        }
        CERT_ERRORS => {
            let items = vec![
                icon(ID_ICON, 11, 11, 32),
                text(0xFFFF, "OTW cannot confirm who this site is or that the connection is private.", (54, 11, 368, 71)),
                text(128, "An authority this computer trusts signed the certificate.", (81, 52, 368, 94)),
                text(129, "The certificate is within its dates.", (81, 91, 368, 111)),
                text(130, "The certificate names the site.", (81, 130, 368, 163)),
                text(158, "The certificate's signature is a strong one.", (81, 176, 368, 209)),
                icon(131, 54, 54, 16),
                icon(132, 54, 93, 16),
                icon(133, 54, 132, 16),
                icon(157, 54, 177, 16),
                text(0xFFFF, "Go on anyway?", (54, 208, 368, 228)),
                button(1, "&Yes", 48, 242, 90),
                button(2, "&No", 144, 242, 90),
                button(ID_VIEW_CERTIFICATE, "&View Certificate", 240, 242, 90),
            ];
            (alert, (378, 276), items, 2, 1)
        }
        MIXED_SECURITY => {
            let items = vec![
                button(2, "&Yes", 284, 102, 75),
                button(1, "&No", 365, 102, 75),
                button(ID_MORE_INFO, "&More Info", 11, 102, 87),
                text(154, "Show only the parts of the page that came over a secure connection?", (51, 20, 440, 53)),
                text(0xFFFF, "Some of this page comes over a connection that is not secure, which puts the whole page at risk.", (51, 52, 440, 101)),
                icon(ID_ICON, 11, 11, 32),
            ];
            ("Security Warning", (450, 137), items, 2, 1)
        }
        HTTPS_HTTP_SUBMIT_REDIR => {
            let items = vec![
                icon(ID_ICON, 20, 13, 32),
                text(0xFFFF, "The site sends you on to a connection that is not secure.", (51, 13, 324, 39)),
                text(0xFFFF, "What you send to this site could go on to the other one readable by anyone on the way. Go on?", (51, 44, 324, 99)),
                button(6, "&Yes", 170, 111, 75),
                button(7, "&No", 249, 111, 75),
            ];
            (alert, (336, 143), items, 7, 6)
        }
        REDIRECT_NEEDS_CONFIRMATION => {
            let items = vec![
                icon(ID_ICON, 20, 13, 32),
                text(0xFFFF, "The site sends you on to another site.", (54, 13, 327, 39)),
                text(0xFFFF, "What you exchanged with this site could go on to the other one. Go on?", (54, 44, 327, 83)),
                Item { id: ID_DO_NOT_ASK, class: "Button", text: "&Do not ask again".into(), style: WS_TABSTOP | BS_AUTOCHECKBOX, rect: (54, 96, 237, 13) },
                button(6, "&Yes", 173, 120, 75),
                button(7, "&No", 252, 120, 75),
            ];
            ("Internet Redirection", (339, 153), items, 6, 6)
        }
        BAD_AUTO_PROXY_SCRIPT => {
            let items = vec![
                button(6, "OK", 108, 158, 75),
                text(0xFFFF, "The automatic proxy script failed.\n\nOK goes on with the proxy settings without it.", (30, 36, 275, 135)),
            ];
            ("", (311, 215), items, 6, 6)
        }
        _ => return None,
    };
    let items = items.into_iter().map(|mut item| {
        if item.class == "Button" && item.id == default {
            item.style |= BS_DEFPUSHBUTTON;
        }
        item
    });
    Some(Spec { title, size, items: items.collect(), default, go_on })
}

/// What a dialog's button `result` returns: ERROR_SUCCESS for the one
/// that goes on, ERROR_CANCELLED for any other.
pub fn result_of(spec: &Spec, result: u32) -> u32 {
    if result == spec.go_on {
        0
    } else {
        ERROR_CANCELLED
    }
}

/// The open alert (one at a time: it is modal) and its buttons that end
/// it.
#[derive(Debug, Default)]
struct Open(u32, Vec<u32>);

pub fn is_alert(ctx: &ApiContext, hwnd: u32) -> bool {
    hwnd != 0 && ctx.shared.borrow().ext.find::<Open>().is_some_and(|open| open.0 == hwnd)
}

/// WM_COMMAND to the alert: its buttons that answer, and Cancel
/// (Escape, the close box), end it.
pub fn command(ctx: &ApiContext, dialog: u32, id: u32, code: u32) {
    let ends = ctx.shared.borrow().ext.find::<Open>().is_some_and(|open| open.1.contains(&id));
    if code == 0 && (id == 2 || ends) {
        controls::end_dialog_with(ctx, dialog, id);
    }
}

/// Make the alert, owned by `owner`'s top-level window.
pub fn create(ctx: &ApiContext, memory: &mut dyn GuestMemory, owner: u32, spec: &Spec) -> u32 {
    let owner_top = ctx.shared.borrow().gui.top_level_for(owner).unwrap_or(owner);
    let style = user::WS_POPUP | user::WS_CAPTION | user::WS_SYSMENU | user::WS_DLGFRAME;
    let (l, t, r, b) = user::frame_metrics(&ctx.shared.borrow().gui).nc_insets_for(style, user::WS_EX_DLGMODALFRAME, false);
    let (w, h) = (spec.size.0 + l + r, spec.size.1 + t + b);
    let (sw, sh) = ctx.shared.borrow().gui.screen;
    let dialog = user::create_window(
        ctx,
        memory,
        user::CreateParams {
            ex_style: user::WS_EX_DLGMODALFRAME,
            class: "#32770".into(),
            title: spec.title.as_bytes().to_vec(),
            style,
            x: ((sw - w) / 2).max(0),
            y: ((sh - h) / 2).max(0),
            width: w,
            height: h,
            parent: owner_top,
            wide: true,
            ..user::CreateParams::default()
        },
    );
    if dialog == 0 {
        return 0;
    }
    // DLGWINDOWEXTRA.
    let extra = if ctx.shared.borrow().x64 { 48 } else { 12 };
    if let Some(window) = ctx.shared.borrow_mut().gui.window_mut(dialog) {
        window.extra.resize(extra, 0);
    }
    controls::use_default_gui_font(ctx, dialog);
    let font = ctx.shared.borrow().gui.window(dialog).map_or(0, |w| w.font);
    for item in &spec.items {
        let units: Vec<u16> = item.text.encode_utf16().collect();
        let control = user::create_window(
            ctx,
            memory,
            user::CreateParams {
                class: item.class.into(),
                title: item.text.clone().into_bytes(),
                title_wide: Some(units),
                style: user::WS_CHILD | user::WS_VISIBLE | item.style,
                x: item.rect.0,
                y: item.rect.1,
                width: item.rect.2,
                height: item.rect.3,
                parent: dialog,
                menu: item.id,
                wide: true,
                ..user::CreateParams::default()
            },
        );
        if item.style == SS_ICON && item.class == "Static" {
            // IDI_WARNING, the big one; the small ones (SEC_CERT_ERRORS'
            // rows) are its too.
            let icon = user::load_icon(ctx, memory, 0, 32515);
            if let Some(window) = ctx.shared.borrow_mut().gui.window_mut(control) {
                window.control.check = icon;
            }
        }
        if font != 0 {
            user::send(ctx, memory, control, user::WM_SETFONT, font, 0);
        }
    }
    let ends = spec.items.iter().filter(|i| i.class == "Button" && i.style & 0xF != BS_AUTOCHECKBOX && i.id != ID_VIEW_CERTIFICATE && i.id != ID_MORE_INFO).map(|i| i.id).collect();
    *ctx.shared.borrow_mut().ext.get_mut::<Open>() = Open(dialog, ends);
    dialog
}

/// Show the alert for `error` modally (a message box for the two that
/// are ones): what InternetErrorDlg returns.
pub fn show(ctx: &ApiContext, memory: &mut dyn GuestMemory, owner: u32, error: u32) -> u32 {
    match error {
        // MB_OK | MB_ICONERROR; OK cancels.
        CERT_REVOKED => {
            controls::message_box_text(ctx, memory, owner, "The site's certificate has been withdrawn: the site cannot be trusted.", "Security Alert", 0x10);
            return ERROR_CANCELLED;
        }
        // An empty, unowned box; OK goes on.
        PROXY_ALERT => {
            controls::message_box_text(ctx, memory, 0, "", "", 0x30);
            return 0;
        }
        _ => {}
    }
    let Some(spec) = spec(error) else { return 0 };
    if !user::interactive(ctx, memory) {
        return ERROR_CANCELLED;
    }
    let dialog = create(ctx, memory, owner, &spec);
    if dialog == 0 {
        return ERROR_CANCELLED;
    }
    let owner_top = user::owner_top(ctx, owner);
    let modal_owner = user::ModalOwner::disable(ctx, memory, owner_top);
    user::show_window(ctx, memory, dialog, 5);
    let first = controls::dialog_item_of(ctx, dialog, spec.default);
    user::set_focus(ctx, memory, first);
    let result = controls::run_modal_keep_with(ctx, memory, dialog, modal_owner);
    ctx.shared.borrow_mut().ext.get_mut::<Open>().0 = 0;
    user::destroy_window(ctx, memory, dialog);
    result_of(&spec, result)
}

#[cfg(all(test, feature = "std"))]
#[path = "alert_tests.rs"]
mod tests;
