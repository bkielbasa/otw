//! Notices on the desktop (#499), the shell's side: where the user's
//! choices are kept, the list kept across restarts, the bell by the clock
//! with its count, the cards (`banner`), the notification centre
//! (`centre`), do not disturb, the sound, and the Notifications page of
//! Settings (`notify_page`). The rules are `notice`'s.
//!
//! Kept where Windows keeps them where that makes sense, for the user
//! logged on (their `HKEY_CURRENT_USER`):
//! - each sender's choices under
//!   `Software\Microsoft\Windows\CurrentVersion\Notifications\Settings\<id>`:
//!   `Enabled`, `ShowInActionCenter` (Windows' names), and `ShowBanner`,
//!   `PlaySound`, `Priority`, `DisplayName` (OTW's, beside them);
//! - notices at all: `Software\Microsoft\Windows\CurrentVersion\PushNotifications`
//!   `ToastEnabled`, as on Windows;
//! - "show notifications for": `Control Panel\Accessibility`
//!   `MessageDuration` (seconds), as on Windows;
//! - do not disturb and when it comes on by itself: `Software\OTW\Notifications`
//!   (Windows keeps these in an opaque cloud store);
//! - the list: a text file in the user's local application data,
//!   `OTW\Notifications.txt` (Windows keeps a database there).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use crate::shell::glyphs::{self, Draw};

use std::time::Instant;

use super::banner::{self, Id as Part};
use super::centre::{self, Centre};
use super::icons::{self, Builtin};
use super::notice::{self, Action, App, AppPrefs, Board, Hours, Notice, Prefs, Quiet, Route};
use super::notify_page;
use super::panel::{self, Focus, KeyAct};
use super::settings::Section;
use super::volume::parse_path;
use super::{Button, Key, Mods, PointerOutcome, Shell, taskbar_height};
use crate::win32::gfx::Rect;
use crate::win32::registry;
use crate::win32::security::Token;
use crate::win32::theme;
use crate::win32::toasts;
use crate::win32::user::Painter;

pub const APPS_KEY: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Notifications\\Settings";
pub const PUSH_KEY: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\PushNotifications";
pub const ACCESSIBILITY_KEY: &str = "Control Panel\\Accessibility";
pub const SAVED: &str = "Software\\OTW\\Notifications";
/// The list's file, under the user's local application data.
pub const LIST_FILE: &str = "OTW\\Notifications.txt";
/// Where the sound comes from (as `PlaySound`'s alias): the user's
/// sound scheme.
pub const SOUND_KEY: &str = "AppEvents\\Schemes\\Apps\\.Default\\Notification.Default\\.Current";

/// The bell's room in the taskbar.
pub const BELL_W: i32 = 30;

const REG_DWORD: u32 = 4;
const REG_SZ: u32 = 1;

/// The shell's notices.
#[derive(Debug, Default)]
pub struct State {
    pub board: Board,
    /// The notification centre, when open.
    pub centre: Option<Centre>,
    /// The cards' parts: with the keyboard (Win+Shift+V), under the
    /// pointer.
    pub banner_focus: Option<Focus<Part>>,
    pub banner_hot: Option<Part>,
    /// The host says the front program is full screen / the screen is
    /// duplicated.
    pub full_screen: bool,
    pub duplicating: bool,
    /// Do not disturb as last seen (the bell shows it).
    pub quiet: Option<Quiet>,
    /// Do not disturb that came on by itself, turned off by the user for
    /// as long as its reason lasts.
    pub waived: Option<Quiet>,
    /// Whose list is loaded (their registry path).
    pub owner: Option<String>,
    /// Sounds played, and the one playing.
    pub sounds: u32,
    stream: Option<u32>,
    /// Programs' notices that go at a time of their own (a toast's
    /// `ExpirationTime`, #1016): their tokens and when (Unix
    /// microseconds).
    pub expiring: Vec<(u64, i64)>,
}

impl State {
    /// Whether the keyboard is on the cards.
    pub fn has_keyboard(&self) -> bool {
        self.banner_focus.is_some()
    }
}

fn dword(path: &str, value: &str) -> Option<u32> {
    let (_, data) = registry::query(path, value)?;
    Some(u32::from_le_bytes(data.get(..4)?.try_into().ok()?))
}

fn set_dword(path: &str, value: &str, data: u32) {
    registry::set(path, value, REG_DWORD, &data.to_le_bytes());
}

fn string(path: &str, value: &str) -> Option<String> {
    let (_, data) = registry::query(path, value)?;
    let text = if data.len() >= 2 && data.len() % 2 == 0 && data.iter().skip(1).step_by(2).all(|b| *b == 0) {
        String::from_utf16_lossy(&data.chunks(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect::<Vec<_>>())
    } else {
        String::from_utf8_lossy(&data).into_owned()
    };
    Some(text.trim_end_matches('\0').to_owned())
}

/// A program's notice from its balloon (`NIF_INFO`): its program's name
/// and icon, `NIIF_NOSOUND`, and the click going back to it.
pub fn balloon_notice(program: &str, token: u64, title: &str, text: &str, flags: u32, icon: Option<icons::Bitmap>) -> Notice {
    const NIIF_NOSOUND: u32 = 0x10;
    let mut notice = Notice::new(App::program(program), title, text).icon(icon).token(token).action(Action::Program);
    if flags & NIIF_NOSOUND != 0 {
        notice = notice.silent();
    }
    notice
}

/// A program's WinRT toast as a notice (#584): its AppUserModelID is the
/// sender (named by its program, as its Start-menu shortcut names it on
/// Windows: OTW keeps no shortcut's id), its texts the title and lines
/// (the attribution last), its buttons the choices (a link's opens the
/// link, the system's `dismiss` closes the card), an alarm, reminder or
/// call urgent and sticky, `duration="long"` 25 seconds, `<audio
/// silent="true">` silent.
pub fn toast_notice(program: &str, token: u64, toast: &toasts::Toast) -> Notice {
    let name = App::program(program).name;
    let app = if toast.app_id.is_empty() { App::program(program) } else { App::new(&toast.app_id, &name) };
    let mut lines: Vec<&str> = toast.lines.iter().map(String::as_str).filter(|l| !l.is_empty()).collect();
    if !toast.attribution.is_empty() {
        lines.push(&toast.attribution);
    }
    let mut notice = Notice::new(app, &toast.title, &lines.join("\n")).token(token).action(Action::Program);
    for action in &toast.actions {
        let does = match action.activation {
            toasts::Activation::Protocol => Action::Open(action.arguments.clone()),
            toasts::Activation::System => Action::Dismiss,
            toasts::Activation::Foreground | toasts::Activation::Background => Action::Program,
        };
        notice = notice.choice(&action.label, does);
    }
    if toast.urgent {
        notice = notice.urgent();
    }
    if toast.sticky {
        notice = notice.sticky();
    }
    if toast.long {
        notice = notice.seconds(toasts::LONG_SECONDS);
    }
    if toast.silent {
        notice = notice.silent();
    }
    notice
}

// ── A toast's pictures (#1015) ───────────────────────────────────────────

/// The largest an app logo is kept: the card draws it at 24 pixels, at
/// twice the scale 48.
pub const TOAST_LOGO: i32 = 48;
/// The largest a hero or inline picture is kept (as a screenshot's
/// thumbnail: the card fits it to its text's width).
pub const TOAST_PICTURE: (i32, i32) = (300, 150);

/// The file a toast's `<image src>` names, as a program's path
/// (`C:\Pics\a.png`): a `file:///` URI (its `%XX` escapes decoded) or a
/// full path. None for what a program without a package cannot use:
/// `ms-appx:`, `ms-appdata:` (no package, no package folders), `http(s):`
/// (Windows downloads pictures for packaged programs only), a relative
/// path or nothing. Measured (pic1015.cpp, Windows Server 2022, a program
/// with a Start-menu shortcut of its id): `file:///C:/...` and `C:\...`
/// both show; a relative path, `ms-appx:`, `ms-appdata:`, `https:`, an
/// empty source, a file not there or not a picture show none, and the
/// toast shows without it (no `Failed`).
pub fn toast_picture_path(src: &str) -> Option<String> {
    let src = src.trim();
    let lower = src.to_ascii_lowercase();
    let path = if lower.starts_with("file:///") {
        let rest = &src[8..];
        let bytes = rest.as_bytes();
        let mut out = Vec::with_capacity(bytes.len());
        let mut i = 0;
        while i < bytes.len() {
            let hex = |b: u8| (b as char).to_digit(16);
            if bytes[i] == b'%' && i + 2 < bytes.len() {
                if let (Some(h), Some(l)) = (hex(bytes[i + 1]), hex(bytes[i + 2])) {
                    out.push((h * 16 + l) as u8);
                    i += 3;
                    continue;
                }
            }
            out.push(bytes[i]);
            i += 1;
        }
        String::from_utf8_lossy(&out).replace('/', "\\")
    } else {
        src.replace('/', "\\")
    };
    let b = path.as_bytes();
    let full = b.len() >= 3 && b[0].is_ascii_alphabetic() && b[1] == b':' && b[2] == b'\\';
    full.then_some(path)
}

/// A picture file's pixels and, for a PNG, which are opaque enough to
/// show (an app logo's corners stay see-through).
fn toast_decode(bytes: &[u8]) -> Option<(crate::win32::gfx::Surface, Option<Vec<bool>>)> {
    let picture = super::viewer::decode(bytes)?;
    let opaque = crate::win32::png::is_png(bytes).then(|| crate::win32::png::decode(bytes)).flatten().map(|rgba| rgba.pixels.iter().map(|p| p[3] >= 128).collect());
    Some((picture, opaque))
}

/// A toast's app logo from its file's bytes: the middle square of the
/// picture (the card's icon is square), at most [`TOAST_LOGO`] across,
/// its see-through pixels left out, and cut to a circle when the toast
/// asks (`hint-crop="circle"`).
pub fn toast_logo(bytes: &[u8], circle: bool) -> Option<icons::Bitmap> {
    let (picture, opaque) = toast_decode(bytes)?;
    let side = picture.width.min(picture.height);
    if side <= 0 {
        return None;
    }
    let (left, top) = ((picture.width - side) / 2, (picture.height - side) / 2);
    let mut square = crate::win32::gfx::Surface::new(side, side, 32);
    let mut shown = vec![true; (side * side) as usize];
    for y in 0..side {
        for x in 0..side {
            let from = ((top + y) * picture.width + left + x) as usize;
            square.pixels[(y * side + x) as usize] = picture.pixels[from];
            if let Some(opaque) = &opaque {
                shown[(y * side + x) as usize] = opaque.get(from).copied().unwrap_or(true);
            }
        }
    }
    let mut logo = super::capture::thumbnail(&square, (TOAST_LOGO, TOAST_LOGO));
    let n = logo.width;
    for y in 0..n {
        for x in 0..n {
            // Each pixel's middle, in the square's pixels and as a part of
            // the circle's radius.
            let (sx, sy) = ((2 * x + 1) * side / (2 * n), (2 * y + 1) * side / (2 * n));
            let (dx, dy) = (2 * x + 1 - n, 2 * y + 1 - n);
            let outside = circle && dx * dx + dy * dy > n * n;
            if outside || !shown[(sy * side + sx) as usize] {
                logo.pixels[(y * n + x) as usize] = None;
            }
        }
    }
    Some(logo)
}

/// A toast's inline picture (or, `hero`, its hero) from its file's
/// bytes, at most [`TOAST_PICTURE`]. An inline picture keeps its shape; a
/// hero is cut to twice as wide as tall, as Windows shows it (measured,
/// pic1015.cpp: a square hero shows its top half; a wider one is taken
/// from its middle).
pub fn toast_picture(bytes: &[u8], hero: bool) -> Option<icons::Bitmap> {
    let (mut picture, _) = toast_decode(bytes)?;
    if hero && picture.width > 0 && picture.height > 0 {
        let (w, h) = (picture.width.min(picture.height * 2), (picture.width / 2).clamp(1, picture.height));
        let left = (picture.width - w) / 2;
        let mut cut = crate::win32::gfx::Surface::new(w, h, 32);
        for y in 0..h {
            let from = (y * picture.width + left) as usize;
            cut.pixels[(y * w) as usize..((y + 1) * w) as usize].copy_from_slice(&picture.pixels[from..from + w as usize]);
        }
        picture = cut;
    }
    Some(super::capture::thumbnail(&picture, TOAST_PICTURE))
}

impl Shell {
    /// The pictures of a program's toast (#1015), read from its files:
    /// the app logo for the card's icon, and the hero (else the inline
    /// picture) under its text. A picture that is not there or not a
    /// picture is left out; the toast shows without it.
    pub fn toast_pictures(&self, toast: &toasts::Toast) -> (Option<icons::Bitmap>, Option<icons::Bitmap>) {
        let Some(volume) = self.volume.as_ref() else { return (None, None) };
        let read = |src: &str| toast_picture_path(src).and_then(|path| volume.read(&super::volume::from_guest(&path)).ok());
        let logo = read(&toast.logo).and_then(|bytes| toast_logo(&bytes, toast.logo_circle));
        let picture = [(&toast.hero, true), (&toast.inline, false)].into_iter().find_map(|(src, hero)| read(src).and_then(|bytes| toast_picture(&bytes, hero)));
        (logo, picture)
    }
}

impl Shell {
    /// The user's registry (their `HKEY_CURRENT_USER`).
    fn notice_hkcu(&self) -> String {
        self.user.clone().unwrap_or_else(Token::legacy).hkcu().join("\\")
    }

    // ── The user's choices ───────────────────────────────────────────────

    /// The user's choices for all notices.
    pub fn notice_prefs(&self) -> Prefs {
        let hkcu = self.notice_hkcu();
        let saved = format!("{hkcu}\\{SAVED}");
        let d = Prefs::default();
        let on = |path: &str, value: &str, default: bool| dword(path, value).map_or(default, |v| v != 0);
        Prefs {
            on: on(&format!("{hkcu}\\{PUSH_KEY}"), "ToastEnabled", d.on),
            dnd: on(&saved, "DoNotDisturb", d.dnd),
            scheduled: on(&saved, "Scheduled", d.scheduled),
            hours: Hours { from: dword(&saved, "From").map_or(d.hours.from, |m| (m % 1440) as u16), to: dword(&saved, "To").map_or(d.hours.to, |m| (m % 1440) as u16) },
            full_screen: on(&saved, "FullScreen", d.full_screen),
            duplicating: on(&saved, "Duplicating", d.duplicating),
            seconds: dword(&format!("{hkcu}\\{ACCESSIBILITY_KEY}"), "MessageDuration").map_or(d.seconds, |s| u64::from(s).clamp(1, 3600)),
        }
    }

    pub fn set_notice_prefs(&mut self, prefs: &Prefs) {
        let hkcu = self.notice_hkcu();
        let saved = format!("{hkcu}\\{SAVED}");
        set_dword(&format!("{hkcu}\\{PUSH_KEY}"), "ToastEnabled", u32::from(prefs.on));
        set_dword(&saved, "DoNotDisturb", u32::from(prefs.dnd));
        set_dword(&saved, "Scheduled", u32::from(prefs.scheduled));
        set_dword(&saved, "From", u32::from(prefs.hours.from));
        set_dword(&saved, "To", u32::from(prefs.hours.to));
        set_dword(&saved, "FullScreen", u32::from(prefs.full_screen));
        set_dword(&saved, "Duplicating", u32::from(prefs.duplicating));
        registry::flush();
        // "Show notifications for" is what programs read too
        // (SPI_GETMESSAGEDURATION, #553): kept there, and they are told.
        let access = crate::win32::access::current();
        let seconds = prefs.seconds.min(u64::from(u32::MAX)) as u32;
        if access.message_seconds != seconds {
            self.set_access(crate::win32::access::Settings { message_seconds: seconds, ..access });
        } else {
            set_dword(&format!("{hkcu}\\{ACCESSIBILITY_KEY}"), "MessageDuration", seconds);
            registry::flush();
        }
        // Turned off by hand: what came on by itself may come back next
        // time.
        if !prefs.dnd {
            self.notify.waived = None;
        }
    }

    fn app_key(&self, id: &str) -> String {
        format!("{}\\{APPS_KEY}\\{id}", self.notice_hkcu())
    }

    /// What sender `id` may do.
    pub fn app_prefs(&self, id: &str) -> AppPrefs {
        let key = self.app_key(id);
        let d = AppPrefs::default();
        let on = |value: &str, default: bool| dword(&key, value).map_or(default, |v| v != 0);
        let mut prefs = AppPrefs { enabled: on("Enabled", d.enabled), banners: on("ShowBanner", d.banners), sound: on("PlaySound", d.sound), in_centre: on("ShowInActionCenter", d.in_centre), priority: on("Priority", d.priority) };
        // Bluetooth's notices could be turned off on its own page before
        // (#496): that choice holds until changed here.
        if id == notice::BLUETOOTH && dword(&key, "Enabled").is_none() {
            prefs.enabled = dword(&format!("{}\\{}", self.notice_hkcu(), super::bt_panel::SAVED), "Notices").unwrap_or(1) != 0;
        }
        prefs
    }

    pub fn set_app_prefs(&mut self, app: &App, prefs: &AppPrefs) {
        let key = self.app_key(&app.id);
        set_dword(&key, "Enabled", u32::from(prefs.enabled));
        set_dword(&key, "ShowBanner", u32::from(prefs.banners));
        set_dword(&key, "PlaySound", u32::from(prefs.sound));
        set_dword(&key, "ShowInActionCenter", u32::from(prefs.in_centre));
        set_dword(&key, "Priority", u32::from(prefs.priority));
        self.remember_app(app);
        registry::flush();
        if app.id == notice::BLUETOOTH {
            if let Some(page) = self.settings.as_mut().and_then(|w| w.bluetooth.as_mut()) {
                page.notices = prefs.enabled;
            }
        }
        if let Some(page) = self.settings.as_mut().and_then(|w| w.notifications.as_mut()) {
            if let Some(row) = page.apps.iter_mut().find(|(a, _)| a.id == app.id) {
                row.1 = *prefs;
            }
        }
    }

    /// A sender is listed in Settings once it sent a notice.
    fn remember_app(&self, app: &App) {
        let key = self.app_key(&app.id);
        if string(&key, "DisplayName").as_deref() != Some(app.name.as_str()) {
            let mut data = app.name.as_bytes().to_vec();
            data.push(0);
            registry::set(&key, "DisplayName", REG_SZ, &data);
        }
    }

    /// The senders Settings lists: OTW's own, then those that sent a
    /// notice, by name.
    pub fn notice_apps(&self) -> Vec<(App, AppPrefs)> {
        let mut apps = notice::own_apps();
        let mut others: Vec<App> = registry::subkeys(&format!("{}\\{APPS_KEY}", self.notice_hkcu()))
            .into_iter()
            .filter(|id| !apps.iter().any(|a| a.id.eq_ignore_ascii_case(id)))
            .map(|id| {
                let name = string(&self.app_key(&id), "DisplayName").filter(|n| !n.is_empty()).unwrap_or_else(|| App::program(&id).name);
                App { id, name }
            })
            .collect();
        crate::win32::collate::sort_by_name(&mut others, |a| &a.name);
        apps.extend(others);
        apps.into_iter().map(|a| {
            let prefs = self.app_prefs(&a.id);
            (a, prefs)
        }).collect()
    }

    // ── Do not disturb ───────────────────────────────────────────────────

    /// The host says whether the front program is full screen (a game, a
    /// video, a presentation).
    pub fn set_full_screen(&mut self, full: bool) {
        self.notify.full_screen = full;
    }

    /// The host says whether the screen is duplicated (#23).
    pub fn set_display_duplicated(&mut self, duplicated: bool) {
        self.notify.duplicating = duplicated;
    }

    /// The local minute of the day.
    fn minute_now() -> u16 {
        let t = crate::win32::clock::local_now();
        t.hour * 60 + t.minute
    }

    /// Whether do not disturb is on now, and why.
    pub fn quiet_now(&self) -> Option<Quiet> {
        let q = notice::quiet(&self.notice_prefs(), Self::minute_now(), self.notify.full_screen, self.notify.duplicating);
        q.filter(|q| self.notify.waived != Some(*q))
    }

    /// Do not disturb on or off by hand. Off while it is on by itself:
    /// off for as long as its reason lasts.
    pub fn set_dnd(&mut self, on: bool) {
        let mut prefs = self.notice_prefs();
        if on {
            self.notify.waived = None;
            prefs.dnd = true;
        } else {
            prefs.dnd = false;
            self.set_notice_prefs(&prefs);
            self.notify.waived = self.quiet_now();
            self.refresh_notice_page();
            return;
        }
        self.set_notice_prefs(&prefs);
        self.refresh_notice_page();
    }

    fn quiet_words(&self, quiet: Option<Quiet>) -> String {
        let format = self.clock_format();
        quiet.map_or_else(|| "Off".into(), |q| q.words(|m| format.time(i32::from(m / 60), i32::from(m % 60))))
    }

    // ── Notices coming and going ─────────────────────────────────────────

    /// A notice comes: routed by the user's choices and do not disturb.
    /// Its id (0: dropped).
    pub fn post_notice(&mut self, mut notice: Notice) -> u64 {
        self.load_notices();
        if notice.arrived == 0 {
            notice.arrived = crate::win32::clock::now_us() / 1_000_000;
        }
        self.remember_app(&notice.app);
        let prefs = self.notice_prefs();
        let app = self.app_prefs(&notice.app.id);
        match notice::route(&notice, &prefs, &app, self.quiet_now()) {
            Route::Banner { sound } if !app.in_centre => self.notify.board.post_unlisted(notice, sound),
            route => self.notify.board.post(notice, route),
        }
    }

    /// A program's balloon. Its earlier one (`replaces`, its token), if
    /// any, goes from the screen (its program hears it was hidden) but
    /// stays in the list.
    pub fn show_notice(&mut self, notice: Notice, replaces: Option<u64>) -> u64 {
        if let Some(old) = replaces {
            self.notify.board.withdraw(old);
        }
        self.post_notice(notice)
    }

    /// A program's WinRT toast (#584): as [`Shell::show_notice`], but the
    /// one it replaces (of the same tag and group) leaves the list too,
    /// and with `quiet` (its `SuppressPopup`) it goes into the list
    /// without a card.
    pub fn show_toast(&mut self, mut notice: Notice, replaces: Option<u64>, quiet: bool) -> u64 {
        if let Some(old) = replaces {
            self.notify.board.hide_token(old, false);
        }
        if !quiet {
            return self.post_notice(notice);
        }
        self.load_notices();
        if notice.arrived == 0 {
            notice.arrived = crate::win32::clock::now_us() / 1_000_000;
        }
        self.remember_app(&notice.app);
        let prefs = self.notice_prefs();
        let app = self.app_prefs(&notice.app.id);
        match notice::route(&notice, &prefs, &app, self.quiet_now()) {
            Route::Drop => self.notify.board.post(notice, Route::Drop),
            _ => self.notify.board.post(notice, Route::Centre),
        }
    }

    /// Notice `token` taken back by its program: gone, from the list too.
    pub fn hide_notice(&mut self, token: u64) -> bool {
        self.notify.expiring.retain(|e| e.0 != token);
        self.notify.board.hide_token(token, false)
    }

    /// Notice `token` goes at `when` (Unix microseconds): off the screen
    /// and out of the list, its program told nothing, as a toast's
    /// `ExpirationTime` does on Windows (measured, exp1016.cpp).
    pub fn expire_notice_at(&mut self, token: u64, when: i64) {
        self.notify.expiring.retain(|e| e.0 != token);
        self.notify.expiring.push((token, when));
    }

    /// The notices whose time came by `now_us`: gone. Whether any went.
    pub fn expire_notices(&mut self, now_us: i64) -> bool {
        let due: Vec<u64> = self.notify.expiring.iter().filter(|e| e.1 <= now_us).map(|e| e.0).collect();
        self.notify.expiring.retain(|e| e.1 > now_us);
        let mut changed = false;
        for token in due {
            changed |= self.notify.board.hide_token(token, false);
        }
        changed
    }

    /// Notice `token`'s icon went (its program ended): off the screen,
    /// kept in the list to read.
    pub fn orphan_notice(&mut self, token: u64) -> bool {
        self.notify.board.hide_token(token, true)
    }

    /// The notices (cards, list).
    pub fn notices(&self) -> &Board {
        &self.notify.board
    }

    /// What became of programs' notices since the last call.
    pub fn take_notice_events(&mut self) -> Vec<(u64, notice::Event)> {
        self.notify.board.take_events()
    }

    /// Close the cards of sender `app` (its icon was used instead).
    pub(super) fn dismiss_app_banners(&mut self, app: &str) {
        let ids: Vec<u64> = self.notify.board.banners.iter().filter(|b| b.notice.app.id == app).map(|b| b.notice.id).collect();
        for id in ids {
            self.notify.board.dismiss(id);
        }
    }

    /// The list from before, once someone is logged on (each user their
    /// own).
    fn load_notices(&mut self) {
        let owner = self.notice_hkcu();
        if self.notify.owner.as_deref() == Some(owner.as_str()) {
            return;
        }
        if self.notify.owner.is_some() {
            // Another user: the last one's notices go with them.
            self.save_notices();
            self.notify.board = Board::default();
            self.notify.centre = None;
            self.notify.banner_focus = None;
        }
        self.notify.owner = Some(owner);
        let saved = self.list_path().and_then(|path| self.volume.as_ref()?.read(&path).ok()).map(|bytes| notice::load(&String::from_utf8_lossy(&bytes))).unwrap_or_default();
        self.notify.board.restore(saved);
        self.notify.board.dirty = false;
    }

    fn list_path(&self) -> Option<Vec<String>> {
        let token = self.user.clone().unwrap_or_else(Token::legacy);
        let local = crate::win32::security::profile::Folders::of(&token).local;
        Some(parse_path(&format!("{local}\\{LIST_FILE}")))
    }

    /// Keep the list (when it changed).
    fn save_notices(&mut self) {
        if !self.notify.board.dirty {
            return;
        }
        self.notify.board.dirty = false;
        let (Some(path), Some(volume)) = (self.list_path(), self.volume.as_ref()) else { return };
        if let Some(dir) = volume.parent(&path) {
            let mut at = Vec::new();
            for part in dir {
                at.push(part);
                if !volume.exists(&at) {
                    let _ = volume.create_dir(&at);
                }
            }
        }
        let _ = volume.write(&path, notice::save(&self.notify.board.list).as_bytes());
    }

    /// Time passed: cards come and go (not over the log-on or a secure
    /// screen, nor while the centre is open), sounds play, the list is
    /// kept, and the bell follows do not disturb. Whether the screen
    /// changed.
    pub(super) fn tick_notice(&mut self, now: Instant) -> bool {
        let on_desktop = self.login.is_none() && !self.secure_shown();
        if on_desktop {
            self.load_notices();
        }
        let count = self.notify.board.count();
        let seconds = self.notice_prefs().seconds;
        let show = on_desktop && self.notify.centre.is_none();
        // Do not disturb on: what waited for a card goes no further.
        let flushed = self.quiet_now().is_some() && {
            let priority: Vec<String> = self.notify.board.waiting.iter().filter(|(n, ..)| self.app_prefs(&n.app.id).priority).map(|(n, ..)| n.app.id.clone()).collect();
            self.notify.board.quiet_waiting(|n| n.urgent || priority.contains(&n.app.id))
        };
        let expired = !self.notify.expiring.is_empty() && self.expire_notices(crate::win32::clock::now_us());
        let mut changed = self.notify.board.tick(now, seconds, show) || flushed || expired;
        // A waived do not disturb comes back with its next reason.
        let raw = notice::quiet(&self.notice_prefs(), Self::minute_now(), self.notify.full_screen, self.notify.duplicating);
        if self.notify.waived.is_some() && raw != self.notify.waived {
            self.notify.waived = None;
        }
        let quiet = self.quiet_now();
        if quiet != self.notify.quiet {
            self.notify.quiet = quiet;
            changed = true;
        }

        for _ in 0..self.notify.board.take_sounds() {
            self.play_notice_sound();
        }
        self.end_notice_sound();
        if self.notify.board.count() != count {
            changed = true;
            self.replace_centre();
        }
        self.save_notices();
        // The keyboard on cards that went: back where it was.
        if self.notify.banner_focus.is_some() {
            let layout = banner::layout(&self.notify.board.banners, self.screen, taskbar_height(), self.panel_scale());
            let focus = self.notify.banner_focus.as_mut().expect("focused");
            if layout.items.is_empty() {
                self.notify.banner_focus = None;
            } else {
                focus.settle(&layout.items);
            }
        }
        changed
    }

    /// Time passed, now (for a host that drives the notices alone).
    pub fn tick_notices_now(&mut self) -> bool {
        self.tick_notice(crate::shell::now())
    }

    // ── The sound ────────────────────────────────────────────────────────

    /// The notification sound: the user's scheme's, else a chime.
    fn play_notice_sound(&mut self) {
        self.notify.sounds += 1;
        if cfg!(test) {
            return;
        }
        let file = string(&format!("{}\\{SOUND_KEY}", self.notice_hkcu()), "").filter(|f| !f.is_empty());
        let decoded = file.and_then(|f| self.volume.as_ref()?.read(&parse_path(&f)).ok()).and_then(|bytes| {
            let (format, data) = crate::audio::wav::parse(&bytes).filter(|(format, _)| format.supported())?;
            Some((crate::audio::format::decode(data, &format), format.rate))
        });
        let (frames, rate) = decoded.unwrap_or_else(|| (crate::audio::wav::chime(), crate::audio::mixer::RATE));
        let old = self.notify.stream.take();
        let id = crate::audio::mixer::with(|m| {
            if let Some(old) = old {
                m.close(old);
            }
            let id = m.open(0, rate, "Notifications");
            m.write(id, &frames);
            id
        });
        self.notify.stream = Some(id);
    }

    /// A sound that finished: its stream closes.
    fn end_notice_sound(&mut self) {
        if let Some(id) = self.notify.stream {
            if crate::audio::mixer::with(|m| m.drained(id)) {
                crate::audio::mixer::with(|m| m.close(id));
                self.notify.stream = None;
            }
        }
    }

    // ── The cards ────────────────────────────────────────────────────────

    fn banner_layout(&self) -> banner::Layout {
        if self.notify.centre.is_some() {
            return banner::Layout::default();
        }
        banner::layout(&self.notify.board.banners, self.screen, taskbar_height(), self.panel_scale())
    }

    /// Where card `id` is, if shown.
    pub fn banner_rect(&self, id: u64) -> Option<Rect> {
        self.banner_layout().rect(id)
    }

    /// Where the parts of the cards are.
    pub fn banner_parts(&self) -> Vec<panel::Item<Part>> {
        self.banner_layout().items
    }

    /// Do what using a notice asked.
    fn notice_action(&mut self, action: Option<Action>) {
        match action {
            Some(Action::Settings(section)) => {
                self.close_centre();
                self.open_settings(section);
                self.focus_settings();
            }
            // A sign-in page: the browser, at it.
            Some(Action::Open(link)) => {
                self.close_centre();
                self.run_command(&link, false);
            }
            // A screenshot's: open it, copy it again, save it elsewhere.
            Some(action) if super::screenshots::is_screenshot_action(&action) => {
                self.close_centre();
                self.screenshot_action(action);
            }
            _ => {}
        }
    }

    /// Use a part of a card.
    fn use_part(&mut self, part: Part) {
        match part {
            Part::Body(id) => {
                let action = self.notify.board.click(id);
                self.notice_action(action);
            }
            Part::Choice(id, i) => {
                let action = self.notify.board.choose(id, Some(i as usize));
                self.notice_action(action);
            }
            Part::Close(id) => {
                self.notify.board.dismiss(id);
            }
        }
    }

    /// A press on a card: the left button uses the part under it, the
    /// right one closes the card.
    pub(super) fn notice_down(&mut self, x: i32, y: i32, button: Button) -> Option<PointerOutcome> {
        let layout = self.banner_layout();
        let part = layout.part_at(x, y)?;
        match button {
            Button::Left => self.use_part(part),
            Button::Right => {
                self.notify.board.dismiss(part.notice());
            }
        }
        self.notify.banner_hot = None;
        Some(PointerOutcome::Handled)
    }

    /// The pointer moved: the card under it stays while it is there.
    /// Whether that changed what is drawn.
    pub(super) fn notice_move(&mut self, x: i32, y: i32) -> bool {
        let layout = self.banner_layout();
        let hot = layout.part_at(x, y);
        let held = hot.map(Part::notice).or_else(|| self.notify.banner_focus.and_then(|f| f.id).map(Part::notice));
        let changed = self.notify.board.hold(held, crate::shell::now());
        changed | (core::mem::replace(&mut self.notify.banner_hot, hot) != hot)
    }

    /// Win+Shift+V: the keyboard to the cards (the newest), if any show.
    pub(super) fn focus_banners(&mut self) -> bool {
        let layout = self.banner_layout();
        let Some(last) = layout.cards.last().map(|(id, _)| *id) else { return false };
        self.close_panel(false);
        self.tray_focus = None;
        self.notify.banner_focus = Some(Focus { id: Some(Part::Body(last)), ring: true });
        self.notify.board.hold(Some(last), crate::shell::now());
        true
    }

    /// A key with the keyboard on the cards.
    pub(super) fn banner_key(&mut self, key: Key, mods: Mods) -> bool {
        let layout = self.banner_layout();
        let Some(focus) = self.notify.banner_focus.as_mut() else { return false };
        let act = match key {
            Key::Delete => focus.id.map_or(KeyAct::Close, |id| KeyAct::Activate(Part::Close(id.notice()))),
            _ => panel::key(&layout.items, focus, key, mods),
        };
        match act {
            KeyAct::Close => {
                self.notify.banner_focus = None;
                self.notify.board.hold(None, crate::shell::now());
            }
            KeyAct::Activate(part) => {
                self.use_part(part);
                let layout = self.banner_layout();
                match &mut self.notify.banner_focus {
                    Some(focus) if !layout.items.is_empty() => {
                        focus.settle(&layout.items);
                        if focus.id.is_none() {
                            *focus = Focus::first(&layout.items);
                        }
                    }
                    _ => self.notify.banner_focus = None,
                }
            }
            _ => {}
        }
        let held = self.notify.banner_focus.and_then(|f| f.id).map(Part::notice);
        self.notify.board.hold(held, crate::shell::now());
        true
    }

    pub(super) fn paint_notice(&self, p: &mut Painter<'_>) {
        if self.login.is_some() || self.notify.centre.is_some() {
            return;
        }
        let layout = self.banner_layout();
        let focus = self.notify.banner_focus.unwrap_or_default();
        banner::paint(p, &self.notify.board.banners, &layout, self.notify.banner_hot, &focus, self.panel_scale());
    }

    // ── The bell ─────────────────────────────────────────────────────────

    /// Whether the bell shows (someone is at the desktop).
    pub(super) fn bell_shown(&self) -> bool {
        self.login.is_none()
    }

    /// The bell, at the right of the clock.
    pub fn bell_rect(&self) -> Option<Rect> {
        self.bell_shown().then(|| {
            let tray = self.tray_rect();
            Rect::new(tray.right - self.bar_scale().px(BELL_W), tray.top, tray.right, tray.bottom)
        })
    }

    /// The bell's tip (and what a screen reader says for it).
    pub fn bell_tip(&self) -> String {
        let count = self.notify.board.unseen();
        let list = match count {
            0 => "No new notifications".to_owned(),
            1 => "1 new notification".to_owned(),
            n => format!("{n} new notifications"),
        };
        match self.notify.quiet.or_else(|| self.quiet_now()) {
            Some(quiet) => format!("{list}\nDo not disturb: {}", self.quiet_words(Some(quiet))),
            None => list,
        }
    }

    pub(super) fn paint_bell(&self, p: &mut Painter<'_>) {
        let Some(rect) = self.bell_rect() else { return };
        let s = self.bar_scale();
        if self.notify.centre.is_some() {
            theme::rounded(p, Rect::new(rect.left + s.px(2), rect.top + s.px(1), rect.right - s.px(2), rect.bottom - s.px(1)), s.px(4), theme::menu_hot());
        }
        let quiet = self.notify.quiet.is_some();
        let icon = s.px(16);
        let (x, y) = (rect.left + (rect.width() - icon) / 2 - s.px(2), rect.top + (rect.height() - icon) / 2);
        icons::draw(p, &icons::builtin(if quiet { Builtin::BellOff } else { Builtin::Bell }), x, y, icon, false);
        // The count of new ones, as a number on the accent (never by
        // colour alone).
        let count = self.notify.board.unseen();
        if count > 0 {
            let label = if count > 99 { "99+".to_owned() } else { count.to_string() };
            let size = s.text(11);
            let w = glyphs::width_sized(&label, true, size) + s.px(6);
            let badge = Rect::sized((x + icon - w / 2).min(rect.right - w), rect.top, w.max(s.px(12)), s.px(12));
            theme::rounded(p, badge, s.px(6), theme::accent_strong());
            p.utext_sized(badge.left + (badge.width() - w + s.px(6)) / 2, badge.top, &label, 0xFFFFFF, true, size);
        }
    }

    /// A click on the bell: the left button opens (or closes) the centre,
    /// the right one the Notifications page of Settings.
    pub(super) fn bell_click(&mut self, button: Button) {
        if button == Button::Right {
            self.close_centre();
            self.open_settings(Section::Notifications);
            self.focus_settings();
            return;
        }
        if self.notify.centre.is_some() {
            self.close_centre();
        } else {
            self.open_centre(false);
        }
    }

    // ── The centre ───────────────────────────────────────────────────────

    fn centre_view(&self) -> centre::View {
        let quiet = self.quiet_now();
        centre::View::of(&self.notify.board, quiet.is_some(), self.quiet_words(quiet), crate::win32::clock::now_us() / 1_000_000)
    }

    /// The centre, when open.
    pub fn centre(&self) -> Option<&Centre> {
        self.notify.centre.as_ref()
    }

    /// The centre's parts in sight, where they are.
    pub fn centre_items(&self) -> Vec<panel::Item<centre::Id>> {
        let view = self.centre_view();
        self.notify.centre.as_ref().map(|c| c.items(&view)).unwrap_or_default()
    }

    /// Open the centre (`keyboard`: the focus goes into it). Cards on the
    /// screen go into it (their notices are in its list).
    pub fn open_centre(&mut self, keyboard: bool) {
        self.load_notices();
        self.close_panel(false);
        self.close_overflow();
        self.menu = None;
        self.tray_focus = None;
        self.notify.banner_focus = None;
        self.notify.board.into_centre();
        self.notify.board.see_all();
        let Some(bell) = self.bell_rect() else { return };
        let view = self.centre_view();
        self.notify.centre = Some(Centre::open(&view, bell, self.screen, taskbar_height(), self.panel_scale(), keyboard));
    }

    pub fn close_centre(&mut self) {
        self.notify.centre = None;
    }

    /// The list changed: the open centre takes its new size.
    fn replace_centre(&mut self) {
        let view = self.centre_view();
        if let Some(centre) = &mut self.notify.centre {
            centre.place(&view);
        }
    }

    fn centre_outcome(&mut self, outcome: centre::Outcome) {
        match outcome {
            centre::Outcome::Nothing | centre::Outcome::Redraw => {}
            centre::Outcome::Close => {
                self.close_centre();
                // Esc after Win+B and Enter on the bell: back on the bell.
                if self.quick_return == Some(super::tray::TrayIcon::Bell) {
                    self.tray_focus = self.quick_return.take();
                }
            }
            centre::Outcome::Click(id) => {
                let action = self.notify.board.click(id);
                self.notice_action(action);
            }
            centre::Outcome::Choose(id, i) => {
                let action = self.notify.board.choose(id, Some(i));
                self.notice_action(action);
            }
            centre::Outcome::Clear(id) => self.notify.board.clear(id),
            centre::Outcome::ClearApp(app) => self.notify.board.clear_app(&app),
            centre::Outcome::ClearAll => self.notify.board.clear_all(),
            centre::Outcome::Dnd(on) => self.set_dnd(on),
            centre::Outcome::Settings => {
                self.close_centre();
                self.open_settings(Section::Notifications);
                self.focus_settings();
            }
        }
        self.notify.quiet = self.quiet_now();
        self.replace_centre();
        self.save_notices();
    }

    /// A press with the centre open: Some when the centre took it. A press
    /// elsewhere closes it (on the bell, the bell's click decides).
    pub(super) fn centre_down(&mut self, x: i32, y: i32, button: Button) -> Option<PointerOutcome> {
        let view = self.centre_view();
        let centre = self.notify.centre.as_mut()?;
        if centre.rect.contains(x, y) {
            if button == Button::Left {
                let outcome = centre.press(&view, x, y);
                self.centre_outcome(outcome);
            }
            return Some(PointerOutcome::Handled);
        }
        if !self.bell_rect().is_some_and(|r| r.contains(x, y)) {
            self.close_centre();
        }
        None
    }

    pub(super) fn centre_move(&mut self, x: i32, y: i32) -> bool {
        let view = self.centre_view();
        self.notify.centre.as_mut().is_some_and(|c| c.hover(&view, x, y))
    }

    pub(super) fn centre_wheel(&mut self, x: i32, y: i32, lines: i32) -> bool {
        let view = self.centre_view();
        self.notify.centre.as_mut().is_some_and(|c| c.wheel(&view, x, y, lines))
    }

    /// A key with the centre open (it has the keyboard).
    pub(super) fn centre_key(&mut self, key: Key, mods: Mods) -> bool {
        let view = self.centre_view();
        let Some(centre) = self.notify.centre.as_mut() else { return false };
        let outcome = centre.key(&view, key, mods);
        self.centre_outcome(outcome);
        true
    }

    pub(super) fn paint_centre(&self, p: &mut Painter<'_>) {
        if let Some(centre) = &self.notify.centre {
            centre.paint(p, &self.centre_view());
        }
    }

    /// What a screen reader says for what has the keyboard among the
    /// notices, if anything there has it.
    pub(super) fn notice_spoken(&self) -> Option<String> {
        if let Some(centre) = &self.notify.centre {
            return centre.spoken(&self.centre_view());
        }
        let focus = self.notify.banner_focus?;
        let layout = self.banner_layout();
        focus.item(&layout.items).map(panel::describe)
    }

    /// What a screen reader announces of the cards shown (the newest
    /// last), as they come.
    pub fn notices_spoken(&self) -> Vec<String> {
        self.notify.board.banners.iter().map(|b| b.notice.spoken()).collect()
    }

    // ── Settings ─────────────────────────────────────────────────────────

    /// The Notifications page, as things are now.
    pub(super) fn show_notifications(&mut self) {
        let (prefs, apps, format) = (self.notice_prefs(), self.notice_apps(), self.clock_format());
        let Some(window) = self.settings.as_mut() else { return };
        let rect = window.content_rect();
        match &mut window.notifications {
            Some(page) => {
                page.rect = rect;
                page.prefs = prefs;
                page.apps = apps;
                page.format = format;
            }
            None => window.notifications = Some(notify_page::Page::new(rect, prefs, apps, format)),
        }
    }

    fn refresh_notice_page(&mut self) {
        if self.settings.as_ref().is_some_and(|w| w.notifications.is_some()) {
            self.show_notifications();
        }
    }

    pub(super) fn notifications_outcome(&mut self, outcome: notify_page::Outcome) {
        match outcome {
            notify_page::Outcome::Nothing | notify_page::Outcome::Redraw => {}
            notify_page::Outcome::Close => self.close_settings(),
            notify_page::Outcome::Prefs(prefs) => {
                let was = self.notice_prefs();
                self.set_notice_prefs(&prefs);
                if prefs.dnd != was.dnd {
                    self.set_dnd(prefs.dnd);
                }
                self.notify.quiet = self.quiet_now();
            }
            notify_page::Outcome::App(app, prefs) => self.set_app_prefs(&app, &prefs),
        }
    }

}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_toast_becomes_a_notice_from_its_app_id() {
        // #584: the sender is its AppUserModelID, named by its program;
        // the texts, the attribution under them; the buttons; a reminder
        // urgent and sticky; long; silent.
        use crate::win32::toasts::{Action as Button, Activation, Toast};
        let button = |label: &str, arguments: &str, activation| Button { label: label.into(), arguments: arguments.into(), activation };
        let toast = Toast {
            app_id: "Mail.App".into(),
            title: "From Ann".into(),
            lines: vec!["Lunch?".into(), String::new()],
            attribution: "Via Mail".into(),
            actions: vec![button("Reply", "r", Activation::Foreground), button("Open", "https://example.com/", Activation::Protocol), button("Close", "dismiss", Activation::System), button("Later", "l", Activation::Background)],
            urgent: true,
            sticky: true,
            long: true,
            silent: true,
            ..Toast::default()
        };
        let n = toast_notice("C:\\Mail\\MAIL.EXE", 9, &toast);
        assert_eq!((n.app.id.as_str(), n.app.name.as_str(), n.title.as_str(), n.text.as_str()), ("Mail.App", "MAIL", "From Ann", "Lunch?\nVia Mail"));
        assert_eq!((n.token, n.action.clone(), n.urgent, n.sticky, n.seconds, n.sound), (Some(9), Action::Program, true, true, Some(25), false));
        let choices: Vec<(&str, Action)> = n.choices.iter().map(|c| (c.label.as_str(), c.action.clone())).collect();
        assert_eq!(choices, [("Reply", Action::Program), ("Open", Action::Open("https://example.com/".into())), ("Close", Action::Dismiss), ("Later", Action::Program)]);
        // No id: the program is the sender.
        let n = toast_notice("CHAT.EXE", 1, &Toast::default());
        assert_eq!((n.app.id.as_str(), n.sound, n.seconds), ("chat.exe", true, None));
    }

    #[test]
    fn a_toasts_picture_is_a_file_uri_or_a_full_path() {
        // #1015: a desktop program's pictures are its files.
        assert_eq!(toast_picture_path("file:///C:/Users/Ann/My%20Pics/a.png").as_deref(), Some("C:\\Users\\Ann\\My Pics\\a.png"));
        assert_eq!(toast_picture_path("FILE:///d:/x.jpg").as_deref(), Some("d:\\x.jpg"));
        assert_eq!(toast_picture_path("C:\\Pics\\b.bmp").as_deref(), Some("C:\\Pics\\b.bmp"));
        assert_eq!(toast_picture_path("file:///C:/100%.png").as_deref(), Some("C:\\100%.png"), "a % that is no escape stays");
        // What a program without a package cannot use.
        for src in ["", "a.png", "ms-appx:///Assets/a.png", "ms-appdata:///local/a.png", "https://example.com/a.png", "http://example.com/a.png", "\\\\server\\a.png"] {
            assert_eq!(toast_picture_path(src), None, "{src}");
        }
    }

    fn png(w: i32, h: i32, colour: u32) -> Vec<u8> {
        let mut s = crate::win32::gfx::Surface::new(w, h, 32);
        s.pixels.fill(colour);
        super::super::capture::png_file(&s)
    }

    #[test]
    fn a_toasts_logo_is_the_pictures_middle_square_and_a_circle_when_asked() {
        // A wide picture: its middle square, at most 48 across.
        let mut wide = crate::win32::gfx::Surface::new(300, 100, 32);
        for (i, p) in wide.pixels.iter_mut().enumerate() {
            *p = if (100..200).contains(&(i % 300)) { 0x00FF00 } else { 0xFF0000 };
        }
        let logo = toast_logo(&super::super::capture::png_file(&wide), false).unwrap();
        assert_eq!((logo.width, logo.height), (TOAST_LOGO, TOAST_LOGO));
        assert!(logo.pixels.iter().all(|p| *p == Some(0x00FF00)), "the middle square only");
        // A small one is never enlarged.
        let small = toast_logo(&png(16, 16, 0x123456), false).unwrap();
        assert_eq!((small.width, small.pixels[0]), (16, Some(0x123456)));
        // Cut to a circle: the corners see-through, the middle and the
        // edges' middles kept.
        let round = toast_logo(&png(48, 48, 0x123456), true).unwrap();
        let at = |x: i32, y: i32| round.pixels[(y * 48 + x) as usize];
        assert_eq!((at(0, 0), at(47, 0), at(0, 47), at(47, 47)), (None, None, None, None));
        assert_eq!((at(24, 24), at(0, 24), at(24, 0), at(47, 24)), (Some(0x123456), Some(0x123456), Some(0x123456), Some(0x123456)));
        // A PNG's see-through pixels stay see-through (2 x 2 RGBA, the
        // top left transparent, the rest red).
        const SEE_THROUGH: [u8; 74] = [
            0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x48, 0x44, 0x52, 0x00, 0x00, 0x00, 0x02, 0x00, 0x00, 0x00, 0x02, 0x08, 0x06, 0x00, 0x00, 0x00, 0x72, 0xb6, 0x0d, 0x24, 0x00, 0x00, 0x00, 0x11, 0x49,
            0x44, 0x41, 0x54, 0x78, 0x9c, 0x63, 0x60, 0x00, 0x82, 0xff, 0x20, 0x04, 0x22, 0x40, 0x18, 0x00, 0x28, 0xe9, 0x05, 0xfb, 0x31, 0x70, 0xec, 0xad, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45, 0x4e, 0x44, 0xae, 0x42, 0x60, 0x82,
        ];
        let logo = toast_logo(&SEE_THROUGH, false).unwrap();
        assert_eq!(logo.pixels, [None, Some(0xFF0000), Some(0xFF0000), Some(0xFF0000)]);
        // Not a picture: none.
        assert!(toast_logo(b"MZ not a picture", false).is_none());
    }

    #[test]
    fn a_toasts_hero_is_twice_as_wide_as_tall_and_an_inline_picture_keeps_its_shape() {
        // Measured (pic1015.cpp, Windows Server 2022): a square hero of
        // red, green / blue, white quarters showed red and no blue: its
        // top half.
        let mut square = crate::win32::gfx::Surface::new(64, 64, 32);
        for (i, p) in square.pixels.iter_mut().enumerate() {
            let (x, y) = (i % 64, i / 64);
            *p = match (x < 32, y < 32) {
                (true, true) => 0xFF0000,
                (false, true) => 0x00FF00,
                (true, false) => 0x0000FF,
                (false, false) => 0xFFFFFF,
            };
        }
        let square = super::super::capture::png_file(&square);
        let hero = toast_picture(&square, true).unwrap();
        assert_eq!((hero.width, hero.height), (64, 32));
        assert!(hero.pixels.iter().all(|p| *p != Some(0x0000FF)), "no blue: the top half");
        // An inline one keeps all of it.
        let inline = toast_picture(&square, false).unwrap();
        assert_eq!((inline.width, inline.height, inline.pixels[63 * 64]), (64, 64, Some(0x0000FF)));
        // A wide hero: its middle; a large one at most 300 x 150.
        let hero = toast_picture(&png(900, 100, 0x445566), true).unwrap();
        assert_eq!((hero.width, hero.height), (200, 100));
        let hero = toast_picture(&png(1200, 800, 0x445566), true).unwrap();
        assert_eq!((hero.width, hero.height), (300, 150));
        let inline = toast_picture(&png(600, 200, 0x445566), false).unwrap();
        assert_eq!((inline.width, inline.height), (300, 100));
        assert!(toast_picture(b"", false).is_none());
    }

    #[test]
    fn a_balloon_becomes_a_notice_from_its_program() {
        let n = balloon_notice("TRAYW.EXE", 4, "Title", "Text", 0x10 | 1, None);
        assert_eq!((n.app.id.as_str(), n.app.name.as_str(), n.token, n.action.clone(), n.sound), ("trayw.exe", "TRAYW", Some(4), Action::Program, false));
        assert!(balloon_notice("a.exe", 1, "", "x", 1, None).sound);
    }
}
