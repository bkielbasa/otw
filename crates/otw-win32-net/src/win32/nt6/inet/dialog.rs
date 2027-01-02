//! InternetErrorDlg for a 401 or a 407 (#1005): the credential dialog.
//!
//! Measured on Windows Server 2025 (`scripts/windows-oracle/auth1005.cpp`,
//! runs 50510075663, 50510747951, 50511136641):
//!
//! - no window (a NULL hwnd): ERROR_INVALID_PARAMETER, no dialog;
//! - FLAGS_ERROR_UI_FLAGS_NO_UI, or a request whose answer is not a 401
//!   or a 407 (whatever the error passed, ERROR_SUCCESS or
//!   ERROR_INTERNET_INCORRECT_PASSWORD): ERROR_SUCCESS, no dialog;
//! - a 401 or a 407: the dialog, whatever the other flags (also without
//!   FLAGS_ERROR_UI_FLAGS_CHANGE_OPTIONS, and with none). OK puts the
//!   name and password in the request's INTERNET_OPTION_USERNAME and
//!   _PASSWORD (a 407's in INTERNET_OPTION_PROXY_USERNAME and
//!   _PASSWORD) and returns ERROR_INTERNET_FORCE_RETRY; Cancel (Escape,
//!   the close button) returns ERROR_SUCCESS and changes nothing.
//!
//! Windows' dialog is the credential broker's (another process's XAML
//! window, 456 pixels wide at 96 DPI): its program's name, a message
//! (one line for NTLM and Negotiate, three with a realm, six with
//! Basic's warning about a connection that is not secure), user name and
//! password with a label above each, a check box to remember them, and
//! OK and Cancel side by side. OTW's dialog has the same rows at the
//! same places (`layout`), in OTW's own words.
//!
//! The Remember check box (#1022; `auth1005.cpp` "w86", runs
//! 50516904481 and 50518538358) is checked at first for a proxy's 407
//! and not for a server's 401. What it keeps goes to the user's
//! Credential Manager entries (#1053), as `remember` says; a later
//! dialog for the same server is filled in from them (`Prompt::user`,
//! `Prompt::password`).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::win32::{controls, user, ApiContext, GuestMemory};

pub const ERROR_INVALID_PARAMETER: u32 = 87;
pub const ERROR_INTERNET_FORCE_RETRY: u32 = 12032;
/// FLAGS_ERROR_UI_FLAGS_NO_UI.
pub const FLAGS_NO_UI: u32 = 0x08;

/// The controls' ids.
pub const ID_PROGRAM: u32 = 1001;
pub const ID_MESSAGE: u32 = 1002;
pub const ID_USER_LABEL: u32 = 1003;
pub const ID_USER: u32 = 1004;
pub const ID_PASSWORD_LABEL: u32 = 1005;
pub const ID_PASSWORD: u32 = 1006;
pub const ID_REMEMBER: u32 = 1007;
pub const ID_OK: u32 = 1;
pub const ID_CANCEL: u32 = 2;

/// What InternetErrorDlg does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Decision {
    /// Return this at once.
    Return(u32),
    /// Ask for the server's (false) or the proxy's (true) credentials.
    Ask { proxy: bool },
    /// Show the security alert for this error (`alert`, #1021).
    Alert(u32),
}

/// InternetErrorDlg's choice for `error` and a request (`request`: the
/// handle is one) whose answer has `status`.
pub fn decide(hwnd: u32, request: bool, status: Option<u16>, error: u32, flags: u32) -> Decision {
    if hwnd == 0 {
        return Decision::Return(ERROR_INVALID_PARAMETER);
    }
    if flags & FLAGS_NO_UI != 0 {
        return Decision::Return(0);
    }
    if super::alert::has_dialog(error) {
        return Decision::Alert(error);
    }
    if !request && matches!(error, super::alert::INCORRECT_PASSWORD | super::alert::CLIENT_AUTH_CERT_NEEDED) {
        return Decision::Return(ERROR_INVALID_PARAMETER);
    }
    match status {
        Some(status @ (401 | 407)) => Decision::Ask { proxy: status == 407 },
        _ => Decision::Return(super::alert::without_dialog(error, flags)),
    }
}

/// How the server or proxy asks.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Kind {
    /// Basic: its realm, and whether the connection is not secure.
    Basic { realm: String, plain: bool },
    Digest { realm: String },
    /// NTLM, Negotiate, anything else.
    Other,
}

/// What the dialog shows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Prompt {
    /// The program's name (its file's, without the extension).
    pub program: String,
    /// The server or proxy asking.
    pub host: String,
    pub kind: Kind,
    /// Whether Remember is checked at first: for a proxy, and for a
    /// server whose credentials were remembered (#1022).
    pub remember: bool,
    /// The user name and password filled in (remembered ones, #1022).
    pub user: String,
    pub password: String,
}

/// What OK gave: the name, the password and whether Remember was
/// checked.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Answer {
    pub user: String,
    pub password: String,
    pub remember: bool,
}

impl Prompt {
    /// The message, a line each (as many lines as Windows' has).
    pub fn message(&self) -> Vec<String> {
        let asks = format!("{} asks for a user name and password.", self.host);
        match &self.kind {
            Kind::Basic { realm, plain: true } => vec![
                asks,
                String::new(),
                format!("Realm: \"{realm}\""),
                String::new(),
                "Basic authentication sends them readable by anyone".into(),
                "on the way: the connection is not secure.".into(),
            ],
            Kind::Basic { realm, .. } | Kind::Digest { realm } => vec![asks, String::new(), format!("Realm: \"{realm}\"")],
            Kind::Other => vec![format!("Signing in to {}.", self.host)],
        }
    }
}

/// One control: its id, class, text, style and place (x, y, width,
/// height in the client area, pixels at 96 DPI).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Item {
    pub id: u32,
    pub class: &'static str,
    pub text: String,
    pub style: u32,
    pub rect: (i32, i32, i32, i32),
}

const WS_TABSTOP: u32 = 0x0001_0000;
const ES_PASSWORD: u32 = 0x0020;
const ES_AUTOHSCROLL: u32 = 0x0080;
const BS_DEFPUSHBUTTON: u32 = 0x0001;
const BS_AUTOCHECKBOX: u32 = 0x0003;
const BM_GETCHECK: u32 = 0x00F0;
const BM_SETCHECK: u32 = 0x00F1;

/// Windows' margin, field width and button width.
const MARGIN: i32 = 25;
const FIELD: i32 = 346;
const BUTTON: i32 = 201;
/// The message's height for `lines` lines: 56 pixels for three.
fn message_height(lines: usize) -> i32 {
    (lines as i32 * 56 + 1) / 3
}

/// The dialog's client size and controls. Windows' window has a title
/// row of its own, 49 pixels high, above the program's name; OTW's
/// frame has its caption there, so each row is 49 pixels higher in the
/// client area than in Windows' window.
pub fn layout(prompt: &Prompt) -> ((i32, i32), Vec<Item>) {
    let message = prompt.message();
    let text_height = message_height(message.len());
    let item = |id, class, text: &str, style, rect| Item { id, class, text: text.to_string(), style, rect };
    let fields = 47 + text_height + 29;
    let buttons = fields + 194;
    let items = vec![
        item(ID_PROGRAM, "Static", &prompt.program, 0, (MARGIN, 8, 406, 27)),
        item(ID_MESSAGE, "Static", &message.join("\n"), 0, (MARGIN, 47, 406, text_height)),
        item(ID_USER_LABEL, "Static", "User name", 0, (MARGIN, fields, FIELD, 19)),
        item(ID_USER, "Edit", &prompt.user, WS_TABSTOP | ES_AUTOHSCROLL, (MARGIN, fields + 19, FIELD, 32)),
        item(ID_PASSWORD_LABEL, "Static", "Password", 0, (MARGIN, fields + 63, FIELD, 19)),
        item(ID_PASSWORD, "Edit", &prompt.password, WS_TABSTOP | ES_AUTOHSCROLL | ES_PASSWORD, (MARGIN, fields + 82, FIELD, 32)),
        item(ID_REMEMBER, "Button", "Remember these credentials", WS_TABSTOP | BS_AUTOCHECKBOX, (MARGIN, fields + 126, FIELD, 32)),
        item(ID_OK, "Button", "OK", WS_TABSTOP | BS_DEFPUSHBUTTON, (MARGIN, buttons, BUTTON, 32)),
        item(ID_CANCEL, "Button", "Cancel", WS_TABSTOP, (MARGIN + BUTTON + 4, buttons, BUTTON, 32)),
    ];
    ((456, buttons + 32 + 25), items)
}

/// The open credential dialog (one at a time: it is modal).
#[derive(Debug, Default)]
struct Open(u32);

pub fn is_credentials_dialog(ctx: &ApiContext, hwnd: u32) -> bool {
    hwnd != 0 && ctx.shared.borrow().ext.find::<Open>().is_some_and(|open| open.0 == hwnd)
}

/// WM_COMMAND to the dialog: OK and Cancel end it.
pub fn command(ctx: &ApiContext, dialog: u32, id: u32, code: u32) {
    if code == 0 && (id == ID_OK || id == ID_CANCEL) {
        controls::end_dialog_with(ctx, dialog, id);
    }
}

/// Make the dialog, owned by `owner`'s top-level window.
pub fn create(ctx: &ApiContext, memory: &mut dyn GuestMemory, owner: u32, prompt: &Prompt) -> u32 {
    let owner_top = ctx.shared.borrow().gui.top_level_for(owner).unwrap_or(owner);
    let style = user::WS_POPUP | user::WS_CAPTION | user::WS_SYSMENU | user::WS_DLGFRAME;
    let (l, t, r, b) = user::frame_metrics(&ctx.shared.borrow().gui).nc_insets_for(style, user::WS_EX_DLGMODALFRAME, false);
    let ((cw, ch), items) = layout(prompt);
    let (w, h) = (cw + l + r, ch + t + b);
    let (sw, sh) = ctx.shared.borrow().gui.screen;
    let dialog = user::create_window(
        ctx,
        memory,
        user::CreateParams {
            ex_style: user::WS_EX_DLGMODALFRAME,
            class: "#32770".into(),
            title: b"Credentials".to_vec(),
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
    for item in items {
        let units: Vec<u16> = item.text.encode_utf16().collect();
        let control = user::create_window(
            ctx,
            memory,
            user::CreateParams {
                ex_style: if item.class == "Edit" { user::WS_EX_CLIENTEDGE } else { 0 },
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
        if font != 0 {
            user::send(ctx, memory, control, user::WM_SETFONT, font, 0);
        }
        if item.id == ID_REMEMBER && prompt.remember {
            user::send(ctx, memory, control, BM_SETCHECK, 1, 0);
        }
    }
    ctx.shared.borrow_mut().ext.get_mut::<Open>().0 = dialog;
    dialog
}

/// The text a field holds.
pub fn field(ctx: &ApiContext, dialog: u32, id: u32) -> String {
    let control = controls::dialog_item_of(ctx, dialog, id);
    ctx.shared.borrow().gui.window(control).map(|w| String::from_utf16_lossy(&controls::edit_units(w))).unwrap_or_default()
}

/// The name and password OK gave, None for Cancel.
pub fn outcome(ctx: &ApiContext, dialog: u32, result: u32) -> Option<(String, String)> {
    (result == ID_OK).then(|| (field(ctx, dialog, ID_USER), field(ctx, dialog, ID_PASSWORD)))
}

/// Whether Remember is checked.
pub fn remember_checked(ctx: &ApiContext, memory: &mut dyn GuestMemory, dialog: u32) -> bool {
    let control = controls::dialog_item_of(ctx, dialog, ID_REMEMBER);
    control != 0 && user::send(ctx, memory, control, BM_GETCHECK, 0, 0) & 3 == 1
}

/// Show the dialog modally: what OK gave, None when cancelled.
pub fn ask(ctx: &ApiContext, memory: &mut dyn GuestMemory, owner: u32, prompt: &Prompt) -> Option<Answer> {
    if !user::interactive(ctx, memory) {
        return None;
    }
    let dialog = create(ctx, memory, owner, prompt);
    if dialog == 0 {
        return None;
    }
    let owner_top = user::owner_top(ctx, owner);
    let modal_owner = user::ModalOwner::disable(ctx, memory, owner_top);
    user::show_window(ctx, memory, dialog, 5);
    let first = controls::dialog_item_of(ctx, dialog, ID_USER);
    user::set_focus(ctx, memory, first);
    let result = controls::run_modal_keep_with(ctx, memory, dialog, modal_owner);
    let remember = remember_checked(ctx, memory, dialog);
    let answer = outcome(ctx, dialog, result).map(|(user, password)| Answer { user, password, remember });
    ctx.shared.borrow_mut().ext.get_mut::<Open>().0 = 0;
    user::destroy_window(ctx, memory, dialog);
    answer
}

#[cfg(all(test, feature = "std"))]
#[path = "dialog_tests.rs"]
mod tests;
