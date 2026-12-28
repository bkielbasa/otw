//! The shell's side of users: log on, the power screen, lock, log off, and
//! what a user may not do.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

impl Shell {
    // ── Users ────────────────────────────────────────────────────────────

    /// Keep accounts in `store`: someone must log on (or, on a computer
    /// without accounts, make the first) before the desktop shows.
    pub fn enable_accounts(&mut self, store: Box<dyn AccountStore>) {
        self.accounts = Some(store);
        self.show_log_on();
    }

    pub(super) fn show_log_on(&mut self) {
        let Some(store) = &self.accounts else {
            return;
        };
        let accounts = store.load();
        self.login = Some(if accounts.is_empty() {
            login::Login::setup()
        } else {
            login::Login::log_on(accounts.list().iter().map(|a| login::Tile { name: a.name.clone(), admin: a.is_admin() }).collect())
        });
        self.menu = None;
        self.drop_dialogs();
        self.rename = None;
        self.quick = None;
        self.tray_focus = None;
    }

    /// The first-account, log-on or locked screen is up (the desktop and
    /// programs are hidden, and get no input).
    pub fn login_shown(&self) -> bool {
        self.login.is_some()
    }

    /// A screen of the shell's own is over everything — log-on, locked,
    /// or User Account Control: programs are hidden and get no input.
    pub fn secure_shown(&self) -> bool {
        self.login.is_some() || self.elevation.is_some() || self.power.is_some()
    }

    /// Ctrl+Alt+Del: the security screen (not over the log-on screen).
    pub fn security_options(&mut self) {
        if self.login.is_none() && self.power.is_none() {
            self.commit_rename();
            self.menu = None;
            self.power = Some(power::Screen::options(self.can_sleep, self.user.is_some()));
        }
    }

    /// Show a power screen (the session ending, programs holding it up),
    /// or none.
    pub fn show_power(&mut self, screen: Option<power::Screen>) {
        if screen.is_some() {
            self.menu = None;
            self.drop_dialogs();
        }
        self.power = screen;
    }

    pub fn power_screen(&self) -> Option<&power::Screen> {
        self.power.as_ref()
    }

    /// What the user chose on the session-ending screen.
    pub fn take_power_choice(&mut self) -> Option<power::Choice> {
        self.power_choice.take()
    }

    pub(super) fn power_chosen(&mut self, choice: power::Choice) -> bool {
        use power::Choice;
        let blocked = matches!(self.power, Some(power::Screen::Blocked { .. }));
        match choice {
            Choice::Nothing => return false,
            Choice::Redraw => {}
            Choice::Force | Choice::Cancel if blocked => self.power_choice = Some(choice),
            Choice::Force => {}
            Choice::Cancel => self.power = None,
            Choice::Lock => {
                self.power = None;
                self.lock();
            }
            Choice::LogOff => {
                self.power = None;
                self.request_log_off();
            }
            Choice::Sleep => {
                self.power = None;
                self.sleep = true;
            }
            Choice::Restart => {
                self.power = None;
                self.restart = true;
            }
            Choice::ShutDown => {
                self.power = None;
                self.quit = true;
            }
        }
        true
    }

    pub fn login_screen(&self) -> Option<&login::Login> {
        self.login.as_ref()
    }

    /// Who is logged on.
    pub fn user(&self) -> Option<&Token> {
        self.user.as_ref()
    }

    /// The user who logged off since the last call: the host ends their
    /// programs.
    pub fn take_session_end(&mut self) -> Option<Token> {
        self.session_end.take()
    }

    pub(super) fn log_on_as(&mut self, accounts: &Accounts, name: &str, first: bool) {
        let Some(account) = accounts.find(name) else {
            return;
        };
        // Programs the shell starts run unelevated, an administrator's too.
        let token = security::store::token_for(accounts, account, false);
        if let Some(store) = &self.accounts {
            store.logged_on(&token, first);
        }
        self.places = Places::of(&token);
        self.user = Some(token);
        // Their scale, the programs' system DPI (#23).
        self.load_scale();
        // Their keyboard layouts (#505).
        self.load_layouts();
        // Their own choices of which icons show (#500).
        self.refresh_tray_places();
        // A new logon: its startup programs run (`startup`).
        self.logons += 1;
        // Their own look and background.
        self.load_look();
        self.load_access();
        self.load_night();
        // Their own fonts, beside everyone's (#2445).
        self.load_fonts();
        self.load_wallpaper();
        self.login = None;
        self.focus = Focus::Desktop;
        self.desktop_selected = None;
        self.refresh();
        // Their first sign-in: Get started shows, once (#2439).
        self.get_started_logged_on();
    }

    pub(super) fn login_request(&mut self, request: login::Request) -> bool {
        match request {
            login::Request::Nothing => false,
            login::Request::Redraw => true,
            login::Request::ShutDown => {
                self.quit = true;
                true
            }
            login::Request::Create { name, password } => {
                let Some(store) = &self.accounts else {
                    return false;
                };
                let mut accounts = store.load();
                let first = accounts.is_empty();
                let salt = store.salt();
                let created = accounts.create(&name, &password, AccountType::Administrator, &salt).map(|_| ());
                let saved = created.map_err(|e| e.to_string()).and_then(|()| store.save(&accounts));
                match saved {
                    Ok(()) => {
                        security::store::remember_logon_password(&password);
                        self.log_on_as(&accounts, &name, first)
                    }
                    Err(error) => {
                        if let Some(login) = &mut self.login {
                            login.fail(&error);
                        }
                    }
                }
                true
            }
            login::Request::LogOn { name, password } => {
                let Some(store) = &self.accounts else {
                    return false;
                };
                let accounts = store.load();
                let locked = self.login.as_ref().is_some_and(|l| l.mode == login::Mode::Locked);
                if accounts.verify(&name, &password).is_none() {
                    if let Some(login) = &mut self.login {
                        login.fail("The password is incorrect. Try again.");
                    }
                } else if locked {
                    self.login = None;
                    // The programs that asked are told (#2438).
                    crate::win32::tell::session::changed(crate::win32::tell::session::WTS_SESSION_UNLOCK);
                } else {
                    // The session keeps the password's NT hash for NTLM
                    // (#651), as Windows' LSA does.
                    security::store::remember_logon_password(&password);
                    self.log_on_as(&accounts, &name, false);
                }
                true
            }
        }
    }

    /// Lock the computer: the session goes on behind the locked screen.
    pub fn lock(&mut self) {
        let Some(user) = &self.user else {
            return;
        };
        let tile = login::Tile { name: user.user.name.clone(), admin: user.user.admin };
        self.commit_rename();
        self.menu = None;
        // (Locked again while locked tells nobody again.)
        let was_locked = self.login.as_ref().is_some_and(|l| l.mode == login::Mode::Locked);
        self.login = Some(login::Login::locked(tile));
        if !was_locked {
            crate::win32::tell::session::changed(crate::win32::tell::session::WTS_SESSION_LOCK);
        }
    }

    /// The user asks to log off: the host asks their programs first (as
    /// for a shut down), then calls `log_off` unless they hold it up.
    pub(super) fn request_log_off(&mut self) {
        if self.user.is_some() {
            self.menu = None;
            self.log_off_requested = true;
        }
    }

    /// Log off, once the user's programs were asked and ended: whatever is
    /// left of them ends (the host's part, `take_session_end`), their
    /// windows close, the log-on screen shows.
    pub fn log_off(&mut self) {
        let Some(user) = self.user.take() else {
            return;
        };
        self.commit_rename();
        if self.elevation.is_some() {
            self.finish_elevation(elevation::Answer::declined());
        }
        self.pending.clear();
        self.startup_logged_off();
        self.explorer = None;
        self.close_settings();
        // The shell's other windows of the session go with it, as the
        // user's programs do (Task Manager is taskmgr.exe on Windows,
        // #571): the next session starts without them.
        self.close_task_manager();
        self.close_markup();
        self.close_viewer();
        self.get_started_logged_off();
        // (Their programs end with the session: nothing is handed on.)
        self.hand_on = false;
        self.closing.clear();
        self.waited.clear();
        self.cancel_job();
        self.drag = None;
        self.resize = None;
        self.captured = false;
        self.zip_drag = None;
        self.file_drag = None;
        self.file_drops.clear();
        self.desktop_selected = None;
        self.desktop_marked.clear();
        self.last_click = None;
        self.tray_press = None;
        self.tray_popup = None;
        self.clip = None;
        if let Some(store) = &self.accounts {
            store.logged_off();
        }
        self.session_end = Some(user);
        self.places = Places::of(&Token::legacy());
        self.focus = Focus::Desktop;
        // The log-on screen types in the last user's layouts.
        self.load_layouts();
        self.show_log_on();
        self.refresh();
    }

    /// The token the shell acts with for its user (Explorer's file
    /// operations): theirs, unelevated; the legacy user's without accounts.
    pub(super) fn acting_token(&self) -> Token {
        self.acting.clone().or_else(|| self.user.clone()).unwrap_or_else(Token::legacy)
    }

    /// Like `denied`, but where an administrator's rights would do, the
    /// user may go on with them: "Continue" asks for elevation and then
    /// does `retry` with the elevated token.
    pub(super) fn denied_elevating(&mut self, path: &[String], op: FileOp, retry: Elevated) -> bool {
        let Some(volume) = &self.volume else {
            return false;
        };
        if !volume.writable() {
            return false;
        }
        let guest = volume.guest_path(&volume.canonical(path));
        let token = self.acting_token();
        if access::file(&token, op, &guest, &|_| false) != security::Decision::Deny {
            return false;
        }
        let mut administrator = token.clone();
        administrator.user.admin = true;
        administrator.elevated = true;
        let would = !token.elevated && !token.is_legacy() && access::file(&administrator, op, &guest, &|_| false) != security::Decision::Deny;
        if !would {
            return self.denied(path, op);
        }
        let name = path.last().cloned().unwrap_or_else(|| "C:\\".into());
        // As Explorer words it: the folder written to, or the item.
        let folder = || volume.parent(path).map(|parent| volume.title(&parent)).unwrap_or_else(|| name.clone());
        let (title, text) = match (&retry, op) {
            (Elevated::Transfer(request), FileOp::Write) => {
                let verb = if request.cut { "move" } else { "copy" };
                ("Destination Folder Access Denied", format!("You'll need to provide administrator permission to {verb} to this folder\n\n{}", folder()))
            }
            (Elevated::Transfer(_), _) => ("File Access Denied", format!("You'll need to provide administrator permission to move this file\n\n{name}")),
            (Elevated::Create { folder: true, .. }, _) => ("Destination Folder Access Denied", format!("You'll need to provide administrator permission to create a folder here\n\n{}", folder())),
            (Elevated::Create { .. }, _) => ("Destination Folder Access Denied", format!("You'll need to provide administrator permission to create a file here\n\n{}", folder())),
            (Elevated::Delete(_), _) => {
                let what = if volume.is_dir(path) { "folder" } else { "file" };
                (if what == "folder" { "Folder Access Denied" } else { "File Access Denied" }, format!("You'll need to provide administrator permission to delete this {what}\n\n{name}"))
            }
            _ => ("Destination Folder Access Denied", format!("You'll need to provide administrator permission to change {guest}")),
        };
        self.dialog = Some(self.make_dialog(title, &text, DialogKind::Confirm(Confirmed::Elevate(retry, guest))));
        true
    }

    /// An Explorer operation agreed to: done with the elevated token.
    pub(super) fn explorer_elevated(&mut self, operation: Elevated, token: Option<Token>) {
        let saved = std::mem::replace(&mut self.acting, token);
        match operation {
            Elevated::Delete(path) => self.delete_confirmed(path),
            Elevated::DeleteForever(path) => self.delete_forever(path),
            Elevated::Create { place, folder } => self.create(place, folder),
            Elevated::Compress(items) => self.compress(items),
            Elevated::Extract(request) => self.extract(request),
            Elevated::Transfer(request) => self.transfer(*request),
        }
        self.acting = saved;
    }

    /// Whether the user may not do `op` to `path` (and say so).
    pub(super) fn denied(&mut self, path: &[String], op: FileOp) -> bool {
        let Some(volume) = &self.volume else {
            return false;
        };
        if !volume.writable() {
            return false;
        }
        let guest = volume.guest_path(&volume.canonical(path));
        if access::file(&self.acting_token(), op, &guest, &|_| false) == security::Decision::Deny {
            let name = path.last().cloned().unwrap_or_else(|| "C:\\".into());
            // Where elevation would help, `denied_elevating` offers it.
            let why = match op {
                FileOp::Read | FileOp::List => format!("You do not have permission to open {guest}."),
                FileOp::Write | FileOp::CreateFolder | FileOp::Delete => format!("You need an administrator's permission to change {guest}."),
            };
            self.message(&name, &format!("Access is denied.\n\n{why}"));
            return true;
        }
        false
    }
}
