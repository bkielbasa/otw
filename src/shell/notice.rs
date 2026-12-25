//! Notices (#499): one system for everything that has something to say:
//! a program's balloon (`Shell_NotifyIcon`'s `NIF_INFO`, #556), OTW's
//! updates, a Bluetooth device that connected by itself (#496), the App
//! Center's daily check (a balloon too, #513).
//!
//! A notice comes in ([`Board::post`]) and its route is decided by the
//! user's choices ([`route`]): dropped (its sender is turned off), straight
//! into the notification centre's list, silently (do not disturb, or the
//! sender may not show cards), or shown as a card ("banner") above the
//! taskbar, with a sound if the sender may make one.
//!
//! - **Cards:** at most [`VISIBLE`] at once, the newest nearest the
//!   taskbar; the rest wait, an urgent one first. Each stays its time (5
//!   seconds, the sender's own, or the accessibility setting "show
//!   notifications for", whichever is longest), longer while the pointer
//!   or the keyboard is on it; one that needs an answer stays until
//!   answered.
//! - **The list:** what came, newest first, grouped by sender; a notice
//!   leaves it when used (clicked) or cleared. It is kept across restarts
//!   ([`save`], [`load`]), at most [`PER_APP`] per sender.
//! - **Do not disturb** ([`quiet`]): on by hand, or by itself at set hours,
//!   while a program is full screen, or while the screen is duplicated.
//!   Then cards wait in the list, silently, except urgent ones (alarms) and
//!   those of senders the user gave priority.
//! - **Programs** hear how their balloon went ([`Event`]): shown, clicked,
//!   timed out or dismissed, hidden; which the desktop turns into
//!   `NIN_BALLOONSHOW`, `NIN_BALLOONUSERCLICK`, `NIN_BALLOONTIMEOUT` and
//!   `NIN_BALLOONHIDE`; and how their WinRT toast went (#584): which
//!   button was used, whether the user closed it or its time was up.
//!
//! Pure: the rules are functions of the notices, the choices and the time;
//! the screen (`banner`, `centre`), the registry and the files
//! (`notifications`) are elsewhere.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::collections::VecDeque;
use std::time::{Duration, Instant};

use super::icons::{self, Art, Bitmap};
use super::settings::{Section, SECTIONS};

/// How long a card stays when nothing says longer (Windows' default for
/// "show notifications for").
pub const DEFAULT_SECONDS: u64 = 5;
/// Cards shown at once.
pub const VISIBLE: usize = 3;
/// Notices kept per sender.
pub const PER_APP: usize = 20;
/// Notices kept in all.
pub const KEPT: usize = 200;
/// What is left of a card's time at least, once the pointer or the
/// keyboard leaves it.
pub const AFTER_HOVER: Duration = Duration::from_secs(3);
/// Buttons a notice may have (a screenshot's: Edit, Copy, Copy path, Save
/// as; a WinRT toast's five, #584).
pub const CHOICES: usize = 5;

// ── Senders ──────────────────────────────────────────────────────────────

/// Who sent a notice: an id the user's choices are kept under, and a
/// name to show.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct App {
    pub id: String,
    pub name: String,
}

impl App {
    pub fn new(id: &str, name: &str) -> Self {
        Self { id: id.into(), name: name.into() }
    }

    /// A program, by its file name ("TRAYW.EXE"): its id is the name in
    /// lower case, its name the name without ".exe".
    pub fn program(file: &str) -> Self {
        let file = file.rsplit(['\\', '/']).next().unwrap_or(file);
        let name = match file.rsplit_once('.') {
            Some((stem, ext)) if ext.eq_ignore_ascii_case("exe") && !stem.is_empty() => stem,
            _ => file,
        };
        Self { id: file.to_ascii_lowercase(), name: name.into() }
    }

    pub fn updates() -> Self {
        Self::new(UPDATES, "OTW updates")
    }

    pub fn bluetooth() -> Self {
        Self::new(BLUETOOTH, "Bluetooth")
    }

    /// The network's notices (a sign-in page to open, #497).
    pub fn network() -> Self {
        Self::new(NETWORK, "Network")
    }

    /// The screenshots' notices (#504).
    pub fn screenshots() -> Self {
        Self::new(SCREENSHOTS, "Screenshots")
    }

    /// Whether it is one of OTW's own.
    pub fn own(&self) -> bool {
        self.id.starts_with("OTW.")
    }
}

/// OTW's own senders.
pub const UPDATES: &str = "OTW.Updates";
pub const BLUETOOTH: &str = "OTW.Bluetooth";
pub const NETWORK: &str = "OTW.Network";
pub const SCREENSHOTS: &str = "OTW.Screenshots";
/// OTW's senders, always listed in Settings.
pub fn own_apps() -> Vec<App> {
    vec![App::updates(), App::bluetooth(), App::network(), App::screenshots()]
}

// ── Notices ──────────────────────────────────────────────────────────────

/// What using a notice (or one of its buttons) does.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Action {
    Nothing,
    /// Open a page of Settings.
    Settings(Section),
    /// Open a link (a network's sign-in page, in the browser).
    Open(String),
    /// Tell its program (`NIN_BALLOONUSERCLICK`).
    Program,
    /// Open a file (its guest path) with the program for its kind, else
    /// show it in its folder (a screenshot, #504).
    OpenFile(String),
    /// Put a picture file on the clipboard again.
    CopyPicture(String),
    /// Put a file's path on the clipboard, as text.
    CopyPath(String),
    /// Save a copy of a file elsewhere (asks where).
    SaveAs(String),
    /// Open a picture file in the markup window (#615).
    Edit(String),
    /// Just close it.
    Dismiss,
}

/// A button on a notice.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Choice {
    pub label: String,
    pub action: Action,
}

/// A notice.
#[derive(Clone, Debug)]
pub struct Notice {
    /// The board's own number for it (given by [`Board::post`]).
    pub id: u64,
    pub app: App,
    /// Its program's icon, else `glyph`.
    pub icon: Option<Bitmap>,
    /// The planes OTW keeps of `icon`'s handle (a balloon's program icon,
    /// #2141): it is drawn by them, as DrawIconEx draws it.
    pub icon_planes: Option<std::sync::Arc<crate::win32::user::icon_planes::IconPlanes>>,
    /// A picture under the text (a screenshot's thumbnail); not kept in
    /// the list across restarts, but made again from its file (#617).
    pub picture: Option<Bitmap>,
    pub glyph: Art,
    pub title: String,
    pub text: String,
    /// What a click on it does.
    pub action: Action,
    /// Up to [`CHOICES`] buttons.
    pub choices: Vec<Choice>,
    /// How long its card stays, if the sender says (else
    /// [`DEFAULT_SECONDS`]); the accessibility setting may make it longer.
    pub seconds: Option<u64>,
    /// It needs an answer: its card stays until it gets one.
    pub sticky: bool,
    /// An alarm: do not disturb lets it through.
    pub urgent: bool,
    /// It may make a sound (a balloon's `NIIF_NOSOUND` says not).
    pub sound: bool,
    /// A program's balloon: the desktop's token for it.
    pub token: Option<u64>,
    /// When it came (Unix seconds).
    pub arrived: i64,
    /// The user has seen it in the centre: no longer counted on the bell.
    pub seen: bool,
}

impl Notice {
    pub fn new(app: App, title: &str, text: &str) -> Self {
        Self {
            id: 0,
            app,
            icon: None,
            icon_planes: None,
            picture: None,
            glyph: Art::Program,
            title: title.into(),
            text: text.into(),
            action: Action::Nothing,
            choices: Vec::new(),
            seconds: None,
            sticky: false,
            urgent: false,
            sound: true,
            token: None,
            arrived: 0,
            seen: false,
        }
    }

    pub fn glyph(mut self, glyph: Art) -> Self {
        self.glyph = glyph;
        self
    }

    pub fn icon(mut self, icon: Option<Bitmap>) -> Self {
        self.icon = icon;
        self
    }

    /// Its icon as a program's icon is shown (#2141): the image with the
    /// planes it was made of.
    pub fn shown_icon(mut self, icon: Option<crate::shell::icons::Shown>) -> Self {
        self.icon_planes = icon.as_ref().and_then(|shown| shown.planes.clone());
        self.icon = icon.map(|shown| shown.image);
        self
    }

    /// What it shows as its icon: its icon (by its planes where it has
    /// them), else its glyph.
    pub fn icon_picture(&self) -> crate::shell::icons::Picture {
        use crate::shell::icons::{Picture, Shown};
        match &self.icon {
            Some(image) => Picture::of_shown(Shown { image: image.clone(), planes: self.icon_planes.clone() }),
            None => Picture::Art(self.glyph),
        }
    }

    pub fn picture(mut self, picture: Bitmap) -> Self {
        self.picture = Some(picture);
        self
    }

    pub fn action(mut self, action: Action) -> Self {
        self.action = action;
        self
    }

    /// A button (no more than [`CHOICES`]).
    pub fn choice(mut self, label: &str, action: Action) -> Self {
        if self.choices.len() < CHOICES {
            self.choices.push(Choice { label: label.into(), action });
        }
        self
    }

    pub fn seconds(mut self, seconds: u64) -> Self {
        self.seconds = Some(seconds);
        self
    }

    pub fn sticky(mut self) -> Self {
        self.sticky = true;
        self
    }

    pub fn urgent(mut self) -> Self {
        self.urgent = true;
        self
    }

    pub fn silent(mut self) -> Self {
        self.sound = false;
        self
    }

    pub fn token(mut self, token: u64) -> Self {
        self.token = Some(token);
        self
    }

    pub fn arrived(mut self, at: i64) -> Self {
        self.arrived = at;
        self
    }

    /// Its title, or its text when it has no title (a balloon may have
    /// only text), and the text under it.
    pub fn lines(&self) -> (&str, &str) {
        if self.title.is_empty() {
            (&self.text, "")
        } else {
            (&self.title, &self.text)
        }
    }

    /// The file it is about (a screenshot's), from what it or its buttons
    /// do.
    pub fn file(&self) -> Option<&str> {
        core::iter::once(&self.action).chain(self.choices.iter().map(|c| &c.action)).find_map(|a| match a {
            Action::OpenFile(p) | Action::CopyPicture(p) | Action::CopyPath(p) | Action::SaveAs(p) | Action::Edit(p) => Some(p.as_str()),
            _ => None,
        })
    }

    /// What a screen reader says for it: "Notification from TRAYW:
    /// Download done. file.zip is ready".
    pub fn spoken(&self) -> String {
        let (title, text) = self.lines();
        let mut words = format!("Notification from {}: {title}", self.app.name);
        if !text.is_empty() {
            words.push_str(". ");
            words.push_str(text);
        }
        words
    }

    /// How long its card stays, with the accessibility setting
    /// (`seconds`, "show notifications for"); None: until answered.
    pub fn duration(&self, seconds: u64) -> Option<Duration> {
        (!self.sticky).then(|| Duration::from_secs(self.seconds.unwrap_or(DEFAULT_SECONDS).max(seconds)))
    }
}

/// How long ago a notice came, in a few words.
pub fn age(arrived: i64, now: i64) -> String {
    let seconds = (now - arrived).max(0);
    match seconds {
        0..=59 => "Now".into(),
        60..=3599 => format!("{} min ago", seconds / 60),
        3600..=86_399 => format!("{} h ago", seconds / 3600),
        _ => {
            let days = seconds / 86_400;
            format!("{days} {} ago", if days == 1 { "day" } else { "days" })
        }
    }
}

// ── The user's choices ───────────────────────────────────────────────────

/// What a sender may do.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AppPrefs {
    /// Its notices come at all.
    pub enabled: bool,
    /// They show as cards (else only in the list).
    pub banners: bool,
    /// They make a sound.
    pub sound: bool,
    /// They are kept in the list.
    pub in_centre: bool,
    /// Do not disturb lets them through.
    pub priority: bool,
}

impl Default for AppPrefs {
    fn default() -> Self {
        Self { enabled: true, banners: true, sound: true, in_centre: true, priority: false }
    }
}

/// Set hours, as minutes of the day; from 22:00 to 07:00 goes over
/// midnight. The same start and end: never.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Hours {
    pub from: u16,
    pub to: u16,
}

impl Hours {
    pub fn covers(self, minute: u16) -> bool {
        let minute = minute % 1440;
        match self.from.cmp(&self.to) {
            core::cmp::Ordering::Equal => false,
            core::cmp::Ordering::Less => self.from <= minute && minute < self.to,
            core::cmp::Ordering::Greater => minute >= self.from || minute < self.to,
        }
    }
}

impl Default for Hours {
    /// Windows' suggestion: 22:00 to 07:00.
    fn default() -> Self {
        Self { from: 22 * 60, to: 7 * 60 }
    }
}

/// The user's choices for all notices.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Prefs {
    /// Notices at all (Windows' `ToastEnabled`).
    pub on: bool,
    /// Do not disturb, by hand.
    pub dnd: bool,
    /// By itself at set hours.
    pub scheduled: bool,
    pub hours: Hours,
    /// By itself while a program is full screen.
    pub full_screen: bool,
    /// By itself while the screen is duplicated.
    pub duplicating: bool,
    /// "Show notifications for" (accessibility), in seconds.
    pub seconds: u64,
}

impl Default for Prefs {
    fn default() -> Self {
        Self { on: true, dnd: false, scheduled: false, hours: Hours::default(), full_screen: true, duplicating: true, seconds: DEFAULT_SECONDS }
    }
}

/// Why do not disturb is on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Quiet {
    /// Turned on by hand.
    Manual,
    /// At set hours, until `until` (a minute of the day).
    Hours { until: u16 },
    /// A program is full screen.
    FullScreen,
    /// The screen is duplicated.
    Duplicating,
}

impl Quiet {
    /// In words, with `time` writing a minute of the day ("07:00").
    pub fn words(self, time: impl Fn(u16) -> String) -> String {
        match self {
            Self::Manual => "On".into(),
            Self::Hours { until } => format!("On until {}", time(until)),
            Self::FullScreen => "On while a program is full screen".into(),
            Self::Duplicating => "On while the screen is duplicated".into(),
        }
    }
}

/// Whether do not disturb is on now (`minute` of the day, local time), and
/// why: by hand first, then the set hours, then the full screen and the
/// duplicated screen.
pub fn quiet(prefs: &Prefs, minute: u16, full_screen: bool, duplicating: bool) -> Option<Quiet> {
    if prefs.dnd {
        return Some(Quiet::Manual);
    }
    if prefs.scheduled && prefs.hours.covers(minute) {
        return Some(Quiet::Hours { until: prefs.hours.to });
    }
    if prefs.full_screen && full_screen {
        return Some(Quiet::FullScreen);
    }
    if prefs.duplicating && duplicating {
        return Some(Quiet::Duplicating);
    }
    None
}

/// Where a notice goes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Route {
    /// Nowhere: notices, or its sender's, are off.
    Drop,
    /// Into the list, silently.
    Centre,
    /// A card, and a sound if `sound`.
    Banner { sound: bool },
}

/// Where a notice from a sender with choices `app` goes, with do not
/// disturb `quiet`.
pub fn route(notice: &Notice, prefs: &Prefs, app: &AppPrefs, quiet: Option<Quiet>) -> Route {
    if !prefs.on || !app.enabled {
        return Route::Drop;
    }
    let held = quiet.is_some() && !notice.urgent && !app.priority;
    if held || !app.banners {
        return if app.in_centre { Route::Centre } else { Route::Drop };
    }
    Route::Banner { sound: app.sound && notice.sound }
}

// ── The board ────────────────────────────────────────────────────────────

/// What became of a program's notice, for its program.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Event {
    Shown,
    Clicked,
    /// Its button `n` was used (`Clicked` too, for a balloon).
    Chose(u8),
    /// Its time was up, or it went straight to the list.
    TimedOut,
    /// The user closed its card (`TimedOut` too, for a balloon).
    Closed,
    /// Taken back, replaced, or dropped.
    Hidden,
    /// It left the list: the program will hear no more of it (nothing is
    /// sent; the desktop forgets the token).
    Forgotten,
}

/// A card on the screen.
#[derive(Clone, Debug)]
pub struct Banner {
    pub notice: Notice,
    /// When it showed.
    pub shown: Instant,
    /// When it goes (None: when answered).
    pub until: Option<Instant>,
    /// The pointer or the keyboard is on it: it stays.
    pub held: bool,
    /// It is in the list too (it stays there after the card goes).
    pub listed: bool,
}

/// Notices: those waiting for a card, the cards, the list.
#[derive(Debug, Default)]
pub struct Board {
    /// Waiting for a card (and whether each makes a sound, whether it is
    /// in the list).
    pub waiting: VecDeque<(Notice, bool, bool)>,
    /// The cards, the oldest first (the newest is nearest the taskbar).
    pub banners: Vec<Banner>,
    /// The list, the newest first.
    pub list: Vec<Notice>,
    events: Vec<(u64, Event)>,
    next_id: u64,
    /// Sounds to play (a card that may make one showed).
    sounds: u32,
    /// The list changed since it was last saved.
    pub dirty: bool,
}

impl Board {
    /// A notice comes, routed `route`. Returns its id (0 when dropped).
    pub fn post(&mut self, mut notice: Notice, route: Route) -> u64 {
        if route == Route::Drop {
            if let Some(token) = notice.token {
                self.events.push((token, Event::Hidden));
                self.events.push((token, Event::Forgotten));
            }
            return 0;
        }
        self.next_id += 1;
        notice.id = self.next_id;
        if let Route::Banner { sound } = route {
            // In the list from the start (the badge counts it).
            self.list_insert(notice.clone());
            self.queue(notice, sound, true);
        } else {
            if let Some(token) = notice.token {
                self.events.push((token, Event::TimedOut));
            }
            self.list_insert(notice);
        }
        self.next_id
    }

    /// As [`Board::post`], for a sender kept out of the list
    /// (`AppPrefs::in_centre` off): the card only.
    pub fn post_unlisted(&mut self, mut notice: Notice, sound: bool) -> u64 {
        self.next_id += 1;
        notice.id = self.next_id;
        self.queue(notice, sound, false);
        self.next_id
    }

    /// Wait for a card: an urgent notice before the others.
    fn queue(&mut self, notice: Notice, sound: bool, listed: bool) {
        let at = if notice.urgent { self.waiting.iter().position(|(n, ..)| !n.urgent).unwrap_or(self.waiting.len()) } else { self.waiting.len() };
        self.waiting.insert(at, (notice, sound, listed));
    }

    fn list_insert(&mut self, notice: Notice) {
        let app = notice.app.id.clone();
        self.list.insert(0, notice);
        // At most PER_APP of a sender, KEPT in all: the oldest go.
        let mut seen = 0;
        let mut gone = Vec::new();
        for n in &self.list {
            if n.app.id == app {
                seen += 1;
                if seen > PER_APP {
                    gone.push(n.id);
                }
            }
        }
        for n in self.list.iter().skip(KEPT) {
            gone.push(n.id);
        }
        for id in gone {
            self.forget(id);
        }
        self.dirty = true;
    }

    /// Take notice `id` out of the list (not off the screen).
    fn forget(&mut self, id: u64) {
        if let Some(at) = self.list.iter().position(|n| n.id == id) {
            let notice = self.list.remove(at);
            self.dirty = true;
            let on_screen = self.banners.iter().any(|b| b.notice.id == id) || self.waiting.iter().any(|(n, ..)| n.id == id);
            if let (Some(token), false) = (notice.token, on_screen) {
                self.events.push((token, Event::Forgotten));
            }
        }
    }

    /// The notice `id`, wherever it is.
    pub fn get(&self, id: u64) -> Option<&Notice> {
        self.banners.iter().map(|b| &b.notice).chain(self.list.iter()).chain(self.waiting.iter().map(|(n, ..)| n)).find(|n| n.id == id)
    }

    /// Every notice, wherever it is (a card and its row are copies).
    fn all_mut(&mut self) -> impl Iterator<Item = &mut Notice> {
        self.banners.iter_mut().map(|b| &mut b.notice).chain(self.list.iter_mut()).chain(self.waiting.iter_mut().map(|(n, ..)| n))
    }

    /// The picture of the notices about the file `path` (a screenshot
    /// edited, #615; made again after a restart, #617).
    pub fn set_picture(&mut self, path: &str, picture: Option<Bitmap>) -> bool {
        let mut changed = false;
        for n in self.all_mut().filter(|n| n.file() == Some(path)) {
            n.picture = picture.clone();
            changed = true;
        }
        changed
    }

    /// The text of the notices about the file `path`, changed by `f` (a
    /// screenshot cropped: its size, #615).
    pub fn set_text(&mut self, path: &str, f: impl Fn(&str) -> String) -> bool {
        let mut changed = false;
        for n in self.all_mut().filter(|n| n.file() == Some(path)) {
            let text = f(&n.text);
            changed |= text != n.text;
            n.text = text;
        }
        changed
    }

    /// Time passed: cards whose time is up go (into the list, where they
    /// are kept), waiting ones show while there is room and `show` (not
    /// over the log-on or a secure screen). `seconds`: "show notifications
    /// for". Whether the screen changed.
    pub fn tick(&mut self, now: Instant, seconds: u64, show: bool) -> bool {
        let mut changed = false;
        let mut at = 0;
        while at < self.banners.len() {
            let banner = &self.banners[at];
            if !banner.held && banner.until.is_some_and(|until| now >= until) {
                let banner = self.banners.remove(at);
                self.ended(&banner, Event::TimedOut);
                changed = true;
            } else {
                at += 1;
            }
        }
        while show && self.banners.len() < VISIBLE {
            let Some((notice, sound, listed)) = self.waiting.pop_front() else { break };
            if let Some(token) = notice.token {
                self.events.push((token, Event::Shown));
            }
            if sound {
                self.sounds += 1;
            }
            let until = notice.duration(seconds).map(|d| now + d);
            self.banners.push(Banner { notice, shown: now, until, held: false, listed });
            changed = true;
        }
        changed
    }

    /// A card went with `event`: its program hears it; one not kept in
    /// the list is forgotten.
    fn ended(&mut self, banner: &Banner, event: Event) {
        if let Some(token) = banner.notice.token {
            self.events.push((token, event));
            if !banner.listed && !matches!(event, Event::Clicked | Event::Chose(_)) {
                self.events.push((token, Event::Forgotten));
            }
        }
    }

    /// Notice `id` used (its card or its row clicked, or Enter): it leaves
    /// the screen and the list; its program hears it was clicked. What it
    /// does, or None when there is no such notice.
    pub fn click(&mut self, id: u64) -> Option<Action> {
        self.choose(id, None)
    }

    /// Button `choice` of notice `id` (None: the notice itself).
    pub fn choose(&mut self, id: u64, choice: Option<usize>) -> Option<Action> {
        let notice = self.get(id)?.clone();
        let action = match choice {
            Some(i) => notice.choices.get(i)?.action.clone(),
            None => notice.action.clone(),
        };
        if action == Action::Dismiss {
            self.dismiss(id);
            return Some(action);
        }
        self.banners.retain(|b| b.notice.id != id);
        self.waiting.retain(|(n, ..)| n.id != id);
        if let Some(at) = self.list.iter().position(|n| n.id == id) {
            self.list.remove(at);
            self.dirty = true;
        }
        if let Some(token) = notice.token {
            self.events.push((token, choice.map_or(Event::Clicked, |i| Event::Chose(i as u8))));
        }
        Some(action)
    }

    /// The × on notice `id`'s card (or the right button, or Esc): the card
    /// goes, the notice stays in the list. Whether there was such a card.
    pub fn dismiss(&mut self, id: u64) -> bool {
        let Some(at) = self.banners.iter().position(|b| b.notice.id == id) else {
            return false;
        };
        let banner = self.banners.remove(at);
        self.ended(&banner, Event::Closed);
        true
    }

    /// The centre opened: the cards go into it, and so do those waiting
    /// (they will not show over it, nor after it, as Windows does); their
    /// programs hear they timed out.
    pub fn into_centre(&mut self) {
        for banner in core::mem::take(&mut self.banners) {
            self.ended(&banner, Event::TimedOut);
        }
        for (notice, _, listed) in core::mem::take(&mut self.waiting) {
            let banner = Banner { notice, shown: crate::shell::now(), until: None, held: false, listed };
            self.ended(&banner, Event::TimedOut);
        }
    }

    /// Do not disturb came on: the cards waiting go no further (into the
    /// list, as if they had come while it was on), but for those it lets
    /// through (`through`: alarms, senders with priority).
    pub fn quiet_waiting(&mut self, through: impl Fn(&Notice) -> bool) -> bool {
        let before = self.waiting.len();
        let (urgent, quiet): (VecDeque<_>, VecDeque<_>) = core::mem::take(&mut self.waiting).into_iter().partition(|(n, ..)| through(n));
        self.waiting = urgent;
        for (notice, _, listed) in quiet {
            let banner = Banner { notice, shown: crate::shell::now(), until: None, held: false, listed };
            self.ended(&banner, Event::TimedOut);
        }
        self.waiting.len() != before
    }

    /// Clear notice `id` from the list (and its card, if shown).
    pub fn clear(&mut self, id: u64) {
        self.dismiss(id);
        self.waiting.retain(|(n, ..)| n.id != id);
        self.forget(id);
    }

    /// Clear a sender's notices from the list.
    pub fn clear_app(&mut self, app: &str) {
        let ids: Vec<u64> = self.list.iter().filter(|n| n.app.id == app).map(|n| n.id).collect();
        for id in ids {
            self.clear(id);
        }
    }

    /// Clear the list.
    pub fn clear_all(&mut self) {
        let ids: Vec<u64> = self.list.iter().map(|n| n.id).collect();
        for id in ids {
            self.clear(id);
        }
    }

    /// The notice of program token `token` taken back: off the screen;
    /// out of the list too unless `keep` (its icon went: what it said
    /// stays to read, but can no longer be answered).
    pub fn hide_token(&mut self, token: u64, keep: bool) -> bool {
        let mut found = false;
        if let Some(at) = self.banners.iter().position(|b| b.notice.token == Some(token)) {
            self.banners.remove(at);
            found = true;
        }
        let before = self.waiting.len();
        self.waiting.retain(|(n, ..)| n.token != Some(token));
        found |= self.waiting.len() != before;
        if keep {
            for n in self.list.iter_mut().filter(|n| n.token == Some(token)) {
                n.token = None;
                if n.action == Action::Program {
                    n.action = Action::Nothing;
                }
                found = true;
            }
        } else if let Some(at) = self.list.iter().position(|n| n.token == Some(token)) {
            self.list.remove(at);
            self.dirty = true;
            found = true;
        }
        if found {
            self.events.push((token, Event::Hidden));
            self.events.push((token, Event::Forgotten));
        }
        found
    }

    /// Notice `token`'s card (shown or waiting) goes, replaced by a newer
    /// one of its program; it stays in the list, still answered. Whether
    /// there was one.
    pub fn withdraw(&mut self, token: u64) -> bool {
        let before = (self.banners.len(), self.waiting.len());
        self.banners.retain(|b| b.notice.token != Some(token));
        self.waiting.retain(|(n, ..)| n.token != Some(token));
        let found = before != (self.banners.len(), self.waiting.len());
        if found {
            self.events.push((token, Event::Hidden));
        }
        found
    }

    /// The pointer (or the keyboard) is on card `id` (None: on none): it
    /// stays while it is; once it leaves, at least [`AFTER_HOVER`] is left
    /// of its time.
    pub fn hold(&mut self, id: Option<u64>, now: Instant) -> bool {
        let mut changed = false;
        for banner in &mut self.banners {
            let held = Some(banner.notice.id) == id;
            if banner.held && !held {
                banner.until = banner.until.map(|until| until.max(now + AFTER_HOVER));
            }
            changed |= banner.held != held;
            banner.held = held;
        }
        changed
    }

    /// What became of programs' notices since the last call.
    pub fn take_events(&mut self) -> Vec<(u64, Event)> {
        core::mem::take(&mut self.events)
    }

    /// Sounds to play since the last call.
    pub fn take_sounds(&mut self) -> u32 {
        core::mem::take(&mut self.sounds)
    }

    /// How many notices the list has.
    pub fn count(&self) -> usize {
        self.list.len()
    }

    /// How many of them are new (the bell's badge): not yet seen in the
    /// centre, as Windows counts them.
    pub fn unseen(&self) -> usize {
        self.list.iter().filter(|n| !n.seen).count()
    }

    /// The centre opened: every notice in it is seen.
    pub fn see_all(&mut self) {
        for n in self.list.iter_mut().filter(|n| !n.seen) {
            n.seen = true;
            self.dirty = true;
        }
    }

    /// The list by sender: each sender's notices, newest first, the
    /// sender with the newest notice first.
    pub fn groups(&self) -> Vec<(App, Vec<&Notice>)> {
        let mut groups: Vec<(App, Vec<&Notice>)> = Vec::new();
        for n in &self.list {
            match groups.iter_mut().find(|(app, _)| app.id == n.app.id) {
                Some((_, list)) => list.push(n),
                None => groups.push((n.app.clone(), vec![n])),
            }
        }
        groups
    }

    /// The list as kept from before (a restart): it goes under the newer.
    pub fn restore(&mut self, saved: Vec<Notice>) {
        for mut n in saved {
            self.next_id += 1;
            n.id = self.next_id;
            self.list.push(n);
        }
    }
}

// ── Kept across restarts ─────────────────────────────────────────────────

/// The pictures a kept notice may name.
const GLYPHS: &[Art] = &[
    Art::Program,
    Art::Update,
    Art::Bluetooth,
    Art::BluetoothConnected,
    Art::BluetoothOff,
    Art::Keyboard,
    Art::Mouse,
    Art::Headphones,
    Art::Gamepad,
    Art::Phone,
    Art::Network,
    Art::Wired(icons::Badge::Off),
    Art::Speaker,
    Art::Shield,
    Art::Settings,
    Art::Computer,
    Art::Picture,
];

fn escape(text: &str) -> String {
    let mut out = String::new();
    for c in text.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '\t' => out.push_str("\\t"),
            '\n' => out.push_str("\\n"),
            '\r' => {}
            c => out.push(c),
        }
    }
    out
}

fn unescape(text: &str) -> String {
    let mut out = String::new();
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match chars.next() {
            Some('t') => out.push('\t'),
            Some('n') => out.push('\n'),
            Some(c) => out.push(c),
            None => {}
        }
    }
    out
}

const HEADER: &str = "OTW notices 1";

/// An action as the list keeps it; None for one that cannot be written
/// down (a program's answer: the program is gone after a restart).
fn action_text(action: &Action) -> Option<String> {
    Some(match action {
        Action::Nothing => String::new(),
        Action::Settings(section) => format!("settings:{section:?}"),
        Action::Open(link) => format!("open:{}", escape(link)),
        Action::OpenFile(path) => format!("file:{}", escape(path)),
        Action::CopyPicture(path) => format!("copy-picture:{}", escape(path)),
        Action::CopyPath(path) => format!("copy-path:{}", escape(path)),
        Action::SaveAs(path) => format!("save-as:{}", escape(path)),
        Action::Edit(path) => format!("edit:{}", escape(path)),
        Action::Dismiss => "dismiss".into(),
        Action::Program => return None,
    })
}

/// [`action_text`]'s text read back; what is not known does nothing.
fn parse_action(text: &str) -> Action {
    let file = |prefix: &str| text.strip_prefix(prefix).filter(|p| !p.is_empty()).map(unescape);
    if text == "dismiss" {
        return Action::Dismiss;
    }
    if let Some(section) = text.strip_prefix("settings:") {
        return SECTIONS.iter().copied().find(|s| format!("{s:?}") == section).map_or(Action::Nothing, Action::Settings);
    }
    let makers: [(&str, fn(String) -> Action); 6] = [
        ("open:", Action::Open),
        ("file:", Action::OpenFile),
        ("copy-picture:", Action::CopyPicture),
        ("copy-path:", Action::CopyPath),
        ("save-as:", Action::SaveAs),
        ("edit:", Action::Edit),
    ];
    makers.into_iter().find_map(|(prefix, make)| file(prefix).map(make)).unwrap_or(Action::Nothing)
}

/// The list as a file: a line per notice, newest first (sender id, name,
/// picture, title, text, what a click does, when it came, whether it was
/// seen, then each button's label and action, #617). Programs' answers do
/// not survive a restart: their program is gone. A picture is not kept:
/// a screenshot's is made again from its file.
pub fn save(list: &[Notice]) -> String {
    let mut out = String::from(HEADER);
    out.push('\n');
    for n in list {
        let action = action_text(&n.action).unwrap_or_default();
        let glyph = if GLYPHS.contains(&n.glyph) { format!("{:?}", n.glyph) } else { String::new() };
        let seen = if n.seen { "seen" } else { "" };
        let mut fields = vec![escape(&n.app.id), escape(&n.app.name), glyph, escape(&n.title), escape(&n.text), action, n.arrived.to_string(), seen.into()];
        for choice in &n.choices {
            if let Some(action) = action_text(&choice.action) {
                fields.push(escape(&choice.label));
                fields.push(action);
            }
        }
        out.push_str(&fields.join("\t"));
        out.push('\n');
    }
    out
}

/// The list from [`save`]'s file; what cannot be read is left out.
pub fn load(text: &str) -> Vec<Notice> {
    let mut lines = text.lines();
    if lines.next().map(str::trim) != Some(HEADER) {
        return Vec::new();
    }
    let mut list = Vec::new();
    for line in lines {
        let fields: Vec<&str> = line.split('\t').collect();
        // (The eighth, seen, came later: a list without it is all new;
        // the buttons after it later still, #617.)
        let (id, name, glyph, title, text, action, arrived, seen, buttons) = match fields.as_slice() {
            [id, name, glyph, title, text, action, arrived] => (id, name, glyph, title, text, action, arrived, false, &[][..]),
            [id, name, glyph, title, text, action, arrived, seen, buttons @ ..] => (id, name, glyph, title, text, action, arrived, *seen == "seen", buttons),
            _ => continue,
        };
        if id.is_empty() {
            continue;
        }
        // (A cable crossed out was kept as "NoNetwork" before #1822.)
        let glyph = GLYPHS.iter().copied().find(|g| format!("{g:?}") == *glyph).or_else(|| (*glyph == "NoNetwork").then_some(Art::Wired(icons::Badge::Off))).unwrap_or(Art::Program);
        let mut notice = Notice::new(App::new(&unescape(id), &unescape(name)), &unescape(title), &unescape(text))
            .glyph(glyph)
            .action(parse_action(action))
            .arrived(arrived.parse().unwrap_or(0));
        for pair in buttons.chunks_exact(2) {
            if !pair[0].is_empty() {
                notice = notice.choice(&unescape(pair[0]), parse_action(pair[1]));
            }
        }
        list.push(Notice { seen, ..notice });
    }
    list
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::*;

    fn n(app: &str, title: &str) -> Notice {
        Notice::new(App::program(app), title, "text")
    }

    fn banner() -> Route {
        Route::Banner { sound: true }
    }

    fn titles(board: &Board) -> Vec<String> {
        board.banners.iter().map(|b| b.notice.title.clone()).collect()
    }

    #[test]
    fn a_program_is_known_by_its_file_name() {
        let app = App::program("C:\\Tools\\TRAYW.EXE");
        assert_eq!((app.id.as_str(), app.name.as_str()), ("trayw.exe", "TRAYW"));
        assert_eq!(App::program("tool").name, "tool");
        assert!(App::updates().own() && !app.own());
    }

    #[test]
    fn the_route_follows_the_senders_choices_and_do_not_disturb() {
        let prefs = Prefs::default();
        let on = AppPrefs::default();
        let notice = n("a.exe", "Hi");
        assert_eq!(route(&notice, &prefs, &on, None), Route::Banner { sound: true });
        // Off, for the sender or for all: nowhere.
        assert_eq!(route(&notice, &prefs, &AppPrefs { enabled: false, ..on }, None), Route::Drop);
        assert_eq!(route(&notice, &Prefs { on: false, ..prefs }, &on, None), Route::Drop);
        // No cards: the list; nor the list: nowhere.
        assert_eq!(route(&notice, &prefs, &AppPrefs { banners: false, ..on }, None), Route::Centre);
        assert_eq!(route(&notice, &prefs, &AppPrefs { banners: false, in_centre: false, ..on }, None), Route::Drop);
        // No sound: for the sender, or for the notice (NIIF_NOSOUND).
        assert_eq!(route(&notice, &prefs, &AppPrefs { sound: false, ..on }, None), Route::Banner { sound: false });
        assert_eq!(route(&notice.clone().silent(), &prefs, &on, None), Route::Banner { sound: false });
        // Do not disturb holds it in the list, but for an alarm and a
        // sender with priority.
        assert_eq!(route(&notice, &prefs, &on, Some(Quiet::Manual)), Route::Centre);
        assert_eq!(route(&notice.clone().urgent(), &prefs, &on, Some(Quiet::FullScreen)), Route::Banner { sound: true });
        assert_eq!(route(&notice, &prefs, &AppPrefs { priority: true, ..on }, Some(Quiet::Manual)), Route::Banner { sound: true });
        // Turned off is off, even for an alarm.
        assert_eq!(route(&notice.clone().urgent(), &prefs, &AppPrefs { enabled: false, ..on }, None), Route::Drop);
    }

    #[test]
    fn do_not_disturb_comes_on_by_hand_at_set_hours_and_while_a_program_is_full_screen() {
        let prefs = Prefs::default();
        assert_eq!(quiet(&prefs, 600, false, false), None);
        assert_eq!(quiet(&Prefs { dnd: true, ..prefs }, 600, true, false), Some(Quiet::Manual), "by hand first");
        // 22:00 to 07:00, over midnight.
        let night = Prefs { scheduled: true, ..prefs };
        assert_eq!(quiet(&night, 23 * 60, false, false), Some(Quiet::Hours { until: 420 }));
        assert_eq!(quiet(&night, 6 * 60 + 59, false, false), Some(Quiet::Hours { until: 420 }));
        assert_eq!(quiet(&night, 7 * 60, false, false), None, "the end is not in");
        assert_eq!(quiet(&night, 22 * 60, false, false), Some(Quiet::Hours { until: 420 }), "the start is");
        // Hours within a day; the same start and end is never.
        assert!(Hours { from: 540, to: 1020 }.covers(600) && !Hours { from: 540, to: 1020 }.covers(1020));
        assert!(!Hours { from: 600, to: 600 }.covers(600));
        // A program full screen, the screen duplicated: each if chosen.
        assert_eq!(quiet(&prefs, 600, true, false), Some(Quiet::FullScreen));
        assert_eq!(quiet(&Prefs { full_screen: false, ..prefs }, 600, true, false), None);
        assert_eq!(quiet(&prefs, 600, false, true), Some(Quiet::Duplicating));
        assert_eq!(quiet(&Prefs { duplicating: false, ..prefs }, 600, false, true), None);
        let time = |m: u16| format!("{:02}:{:02}", m / 60, m % 60);
        assert_eq!(Quiet::Hours { until: 420 }.words(time), "On until 07:00");
        assert_eq!(Quiet::FullScreen.words(time), "On while a program is full screen");
    }

    #[test]
    fn a_card_stays_its_time_or_the_accessibility_settings_and_one_that_needs_an_answer_stays() {
        assert_eq!(n("a", "b").duration(5), Some(Duration::from_secs(5)));
        assert_eq!(n("a", "b").seconds(12).duration(5), Some(Duration::from_secs(12)), "the sender's own");
        assert_eq!(n("a", "b").duration(30), Some(Duration::from_secs(30)), "show notifications for: longer");
        assert_eq!(n("a", "b").seconds(12).duration(7), Some(Duration::from_secs(12)));
        assert_eq!(n("a", "b").sticky().duration(5), None);
    }

    #[test]
    fn a_burst_stacks_three_cards_and_the_rest_wait_their_turn() {
        let mut board = Board::default();
        let now = crate::shell::now();
        for i in 1..=5 {
            board.post(n("a.exe", &format!("N{i}")).token(i), banner());
        }
        assert!(board.tick(now, 5, true));
        assert_eq!(titles(&board), ["N1", "N2", "N3"]);
        assert_eq!(board.waiting.len(), 2);
        assert_eq!(board.count(), 5, "all in the list at once (the badge)");
        assert_eq!(board.take_sounds(), 3);
        assert_eq!(board.take_events(), [(1, Event::Shown), (2, Event::Shown), (3, Event::Shown)]);
        // One dismissed: the next shows.
        let first = board.banners[0].notice.id;
        assert!(board.dismiss(first));
        board.tick(now, 5, true);
        assert_eq!(titles(&board), ["N2", "N3", "N4"]);
        assert_eq!(board.take_events(), [(1, Event::Closed), (4, Event::Shown)]);
        assert_eq!(board.count(), 5, "dismissed, still in the list");
        // Their time up: they go, the last shows.
        assert!(board.tick(now + Duration::from_secs(5), 5, true));
        assert_eq!(titles(&board), ["N5"]);
        assert!(!board.tick(now + Duration::from_secs(9), 5, true));
        assert!(board.tick(now + Duration::from_secs(10), 5, true));
        assert!(board.banners.is_empty());
        // Not over the log-on screen: they wait.
        board.post(n("a.exe", "Later"), banner());
        assert!(!board.tick(now, 5, false));
        assert!(board.banners.is_empty());
        assert!(board.tick(now, 5, true));
    }

    #[test]
    fn an_urgent_notice_goes_before_those_waiting() {
        let mut board = Board::default();
        for i in 1..=5 {
            board.post(n("a.exe", &format!("N{i}")), banner());
        }
        board.tick(crate::shell::now(), 5, true);
        board.post(n("clock.exe", "Alarm").urgent(), banner());
        board.post(n("clock.exe", "Alarm 2").urgent(), banner());
        let waiting: Vec<&str> = board.waiting.iter().map(|(n, ..)| n.title.as_str()).collect();
        assert_eq!(waiting, ["Alarm", "Alarm 2", "N4", "N5"]);
    }

    #[test]
    fn the_pointer_on_a_card_keeps_it_and_after_it_leaves_a_little_time_is_left() {
        let mut board = Board::default();
        let now = crate::shell::now();
        let id = board.post(n("a.exe", "Hi"), banner());
        board.tick(now, 5, true);
        assert!(board.hold(Some(id), now + Duration::from_secs(1)));
        assert!(!board.tick(now + Duration::from_secs(60), 5, true), "held: it stays");
        board.hold(None, now + Duration::from_secs(60));
        assert!(!board.tick(now + Duration::from_secs(62), 5, true));
        assert!(board.tick(now + Duration::from_secs(63), 5, true), "three seconds after it left");
        // One that needs an answer stays until answered.
        let id = board.post(n("a.exe", "Sign in").sticky().choice("Sign in", Action::Nothing), banner());
        board.tick(now, 5, true);
        assert!(!board.tick(now + Duration::from_secs(3600), 5, true));
        assert_eq!(board.choose(id, Some(0)), Some(Action::Nothing));
        assert!(board.banners.is_empty());
    }

    #[test]
    fn clicking_does_its_action_and_takes_it_out_of_the_list_and_its_program_hears() {
        let mut board = Board::default();
        let now = crate::shell::now();
        let id = board.post(n("a.exe", "Hi").token(7).action(Action::Program), banner());
        board.tick(now, 5, true);
        board.take_events();
        assert_eq!(board.click(id), Some(Action::Program));
        assert_eq!(board.take_events(), [(7, Event::Clicked)]);
        assert_eq!(board.count(), 0);
        assert_eq!(board.click(id), None, "gone");
        // From the list, after its card went: its program still hears.
        let id = board.post(n("a.exe", "Again").token(8).action(Action::Program), banner());
        board.tick(now, 5, true);
        board.tick(now + Duration::from_secs(5), 5, true);
        assert_eq!(board.take_events(), [(8, Event::Shown), (8, Event::TimedOut)]);
        assert_eq!(board.click(id), Some(Action::Program));
        assert_eq!(board.take_events(), [(8, Event::Clicked)]);
        // A button that closes: the card goes, the notice stays.
        let id = board.post(n("a.exe", "Later").choice("Later", Action::Dismiss), banner());
        board.tick(now, 5, true);
        assert_eq!(board.choose(id, Some(0)), Some(Action::Dismiss));
        assert!(board.banners.is_empty() && board.count() == 1);
        assert_eq!(board.choose(id, Some(5)), None, "no such button");
    }

    #[test]
    fn a_programs_notice_says_which_button_was_used_and_whether_the_user_closed_it() {
        // #584: a toast's buttons, and its × told from its time running
        // out.
        let mut board = Board::default();
        let now = crate::shell::now();
        let id = board.post(n("a.exe", "Hi").token(4).action(Action::Program).choice("Yes", Action::Program).choice("No", Action::Program), banner());
        board.tick(now, 5, true);
        assert_eq!(board.choose(id, Some(1)), Some(Action::Program));
        assert_eq!(board.take_events(), [(4, Event::Shown), (4, Event::Chose(1))]);
        let id = board.post(n("a.exe", "Bye").token(5), banner());
        board.tick(now, 5, true);
        assert!(board.dismiss(id));
        assert_eq!(board.take_events(), [(5, Event::Shown), (5, Event::Closed)]);
    }

    #[test]
    fn held_back_notices_go_to_the_list_silently_and_their_program_hears_it_timed_out() {
        let mut board = Board::default();
        board.post(n("a.exe", "Hi").token(3), Route::Centre);
        assert!(!board.tick(crate::shell::now(), 5, true), "no card");
        assert_eq!(board.take_sounds(), 0);
        assert_eq!(board.take_events(), [(3, Event::TimedOut)]);
        assert_eq!(board.count(), 1);
        // Dropped: its program hears it was hidden.
        assert_eq!(board.post(n("a.exe", "No").token(4), Route::Drop), 0);
        assert_eq!(board.take_events(), [(4, Event::Hidden), (4, Event::Forgotten)]);
        assert_eq!(board.count(), 1);
    }

    #[test]
    fn the_list_groups_by_sender_and_clears_one_a_group_or_all() {
        let mut board = Board::default();
        board.post(n("a.exe", "A1"), Route::Centre);
        board.post(n("b.exe", "B1").token(9), Route::Centre);
        board.post(n("a.exe", "A2"), Route::Centre);
        board.take_events();
        let groups: Vec<(String, Vec<String>)> = board.groups().into_iter().map(|(app, list)| (app.name, list.iter().map(|n| n.title.clone()).collect())).collect();
        assert_eq!(groups, [("a".to_string(), vec!["A2".to_string(), "A1".to_string()]), ("b".to_string(), vec!["B1".to_string()])]);
        let a1 = board.list.iter().find(|n| n.title == "A1").unwrap().id;
        board.clear(a1);
        assert_eq!(board.count(), 2);
        board.clear_app("b.exe");
        assert_eq!(board.take_events(), [(9, Event::Forgotten)]);
        assert_eq!(board.list.iter().map(|n| n.title.as_str()).collect::<Vec<_>>(), ["A2"]);
        board.clear_all();
        assert_eq!(board.count(), 0);
        assert!(board.dirty);
    }

    #[test]
    fn the_list_keeps_a_limit_per_sender() {
        let mut board = Board::default();
        for i in 0..PER_APP + 3 {
            board.post(n("a.exe", &format!("A{i}")).token(i as u64 + 100), Route::Centre);
        }
        board.post(n("b.exe", "B"), Route::Centre);
        assert_eq!(board.count(), PER_APP + 1);
        assert_eq!(board.list.last().map(|n| n.title.as_str()), Some("A3"), "the oldest went");
        let forgotten: Vec<u64> = board.take_events().into_iter().filter(|(_, e)| *e == Event::Forgotten).map(|(t, _)| t).collect();
        assert_eq!(forgotten, [100, 101, 102]);
    }

    #[test]
    fn a_program_taking_its_balloon_back_hides_it_and_its_icon_going_leaves_it_to_read() {
        let mut board = Board::default();
        let now = crate::shell::now();
        board.post(n("a.exe", "Hi").token(1).action(Action::Program), banner());
        board.tick(now, 5, true);
        board.take_events();
        assert!(board.hide_token(1, false));
        assert_eq!(board.take_events(), [(1, Event::Hidden), (1, Event::Forgotten)]);
        assert!(board.banners.is_empty() && board.count() == 0);
        assert!(!board.hide_token(1, false));
        // Its icon went: off the screen, still in the list, no longer
        // answered.
        let id = board.post(n("a.exe", "Bye").token(2).action(Action::Program), banner());
        board.tick(now, 5, true);
        assert!(board.hide_token(2, true));
        assert!(board.banners.is_empty());
        assert_eq!(board.get(id).map(|n| (n.token, n.action.clone())), Some((None, Action::Nothing)));
    }

    #[test]
    fn a_card_kept_out_of_the_list_is_forgotten_when_it_goes() {
        let mut board = Board::default();
        let now = crate::shell::now();
        board.post_unlisted(n("a.exe", "Hi").token(5), true);
        board.tick(now, 5, true);
        assert_eq!(board.count(), 0);
        board.tick(now + Duration::from_secs(5), 5, true);
        assert_eq!(board.take_events(), [(5, Event::Shown), (5, Event::TimedOut), (5, Event::Forgotten)]);
    }

    #[test]
    fn opening_the_centre_takes_the_cards_and_those_waiting_into_it() {
        // (In a VM a burst's last two balloons waited behind the centre and
        // came up as cards after it closed, though already in it; their
        // program never heard of them.)
        let mut board = Board::default();
        for i in 1..=5 {
            board.post(n("a.exe", &format!("N{i}")).token(i), banner());
        }
        board.post(n("b.exe", "Silent").token(9), Route::Banner { sound: false });
        board.post_unlisted(n("c.exe", "Not kept").token(10), false);
        board.tick(crate::shell::now(), 5, true);
        board.take_events();
        board.into_centre();
        assert!(board.banners.is_empty() && board.waiting.is_empty());
        let events = board.take_events();
        for token in 1..=5 {
            assert!(events.contains(&(token, Event::TimedOut)), "{token}: {events:?}");
        }
        assert!(events.contains(&(10, Event::Forgotten)), "one not kept is forgotten: {events:?}");
        assert_eq!(board.count(), 6, "the listed ones stay in the list");
        // Nothing comes up after the centre closes.
        assert!(!board.tick(crate::shell::now(), 5, true));
    }

    #[test]
    fn do_not_disturb_coming_on_stops_the_cards_waiting_but_an_alarm() {
        // (In a VM a card waiting from a burst came up after do not
        // disturb was switched on.)
        let mut board = Board::default();
        for i in 1..=5 {
            board.post(n("a.exe", &format!("N{i}")).token(i), banner());
        }
        board.tick(crate::shell::now(), 5, true);
        board.post(n("clock.exe", "Alarm").urgent().token(7), banner());
        board.take_events();
        assert!(board.quiet_waiting(|n| n.urgent));
        assert_eq!(board.take_events(), [(4, Event::TimedOut), (5, Event::TimedOut)]);
        let waiting: Vec<&str> = board.waiting.iter().map(|(n, ..)| n.title.as_str()).collect();
        assert_eq!(waiting, ["Alarm"]);
        assert_eq!(board.banners.len(), 3, "the cards up stay their time");
        assert!(!board.quiet_waiting(|n| n.urgent));
    }

    #[test]
    fn the_list_survives_a_restart() {
        let list = vec![
            n("TRAYW.EXE", "Tab\there").arrived(1_700_000_000).token(4).action(Action::Program),
            Notice::new(App::updates(), "Updates are ready", "OTW 0.9.0.\nClick to install. C:\\x").glyph(Art::Update).action(Action::Settings(Section::Updates)).arrived(1_700_000_100),
        ];
        let text = save(&list);
        let back = load(&text);
        assert_eq!(back.len(), 2);
        assert_eq!((back[0].app.id.as_str(), back[0].app.name.as_str(), back[0].title.as_str()), ("trayw.exe", "TRAYW", "Tab\there"));
        assert_eq!((back[0].token, back[0].action.clone(), back[0].arrived), (None, Action::Nothing, 1_700_000_000), "a program's answer does not survive");
        assert_eq!((back[1].glyph, back[1].action.clone(), back[1].text.as_str()), (Art::Update, Action::Settings(Section::Updates), "OTW 0.9.0.\nClick to install. C:\\x"));
        assert!(load("something else\nx").is_empty());
        assert_eq!(load(&format!("{HEADER}\nbroken line\n\t\t\t\t\t\t0\n")).len(), 0);
        let mut board = Board::default();
        board.post(n("a.exe", "New"), Route::Centre);
        board.restore(back);
        assert_eq!(board.list.iter().map(|n| n.title.as_str()).collect::<Vec<_>>(), ["New", "Tab\there", "Updates are ready"]);
        let ids: Vec<u64> = board.list.iter().map(|n| n.id).collect();
        assert_eq!(ids, [1, 2, 3], "each its own id");
        // Seen in the centre: no longer new, after a restart too; a list
        // saved before seen was kept is all new.
        assert_eq!(board.unseen(), 3);
        board.see_all();
        assert_eq!((board.unseen(), board.count()), (0, 3));
        board.post(n("a.exe", "Newer"), Route::Centre);
        assert_eq!(board.unseen(), 1);
        let again = load(&save(&board.list));
        assert_eq!(again.iter().map(|n| n.seen).collect::<Vec<_>>(), [false, true, true, true]);
        let old = load(&format!("{HEADER}\na.exe\tA\t\tTitle\tText\t\t5\n"));
        assert_eq!((old.len(), old[0].seen), (1, false));
        // A network's sign-in notice keeps the page it opens (#497).
        let portal = Notice::new(App::network(), "Sign in to TrainWiFi", "").glyph(Art::Network).action(Action::Open("http://portal.train/a\tb".into()));
        let back = load(&save(&[portal]));
        assert_eq!((back[0].app.clone(), back[0].action.clone()), (App::network(), Action::Open("http://portal.train/a\tb".into())));

        // A screenshot's notice keeps the file it opens, and its glyph;
        // its thumbnail is not kept (#504).
        let shot = Notice::new(App::screenshots(), "Screenshot saved", "Screenshot 2026-12-17 101530.png")
            .glyph(Art::Picture)
            .picture(crate::win32::icon::IconImage { width: 1, height: 1, pixels: vec![Some(0)] })
            .action(Action::OpenFile("C:\\Users\\a\\Pictures\\Screenshots\\Screenshot 2026-12-17 101530.png".into()));
        let back = load(&save(&[shot.clone()]));
        assert_eq!((back[0].action.clone(), back[0].glyph, back[0].picture.is_none()), (shot.action, Art::Picture, true));
    }

    #[test]
    fn a_notices_buttons_survive_a_restart_but_a_programs_answer_does_not() {
        // A screenshot's (#504, #615): each button with its file.
        let path = "C:\\Users\\a\\Pictures\\Screenshots\\Shot\tA\\b.png".to_string();
        let shot = Notice::new(App::screenshots(), "Screenshot copied and saved", "b.png")
            .glyph(Art::Picture)
            .action(Action::OpenFile(path.clone()))
            .choice("Edit", Action::Edit(path.clone()))
            .choice("Copy", Action::CopyPicture(path.clone()))
            .choice("Copy path", Action::CopyPath(path.clone()))
            .choice("Save as...", Action::SaveAs(path.clone()));
        // An update's: a page of Settings, and Later.
        let update = Notice::new(App::updates(), "Updates are ready", "").choice("Open Updates", Action::Settings(Section::Updates)).choice("Later", Action::Dismiss);
        // A program's: its answer is gone with it, the button too; what is
        // after it stays.
        let program = n("a.exe", "Sign in").choice("Sign in", Action::Program).choice("Not now", Action::Dismiss).choice("Tab\there", Action::Nothing);
        let back = load(&save(&[shot.clone(), update.clone(), program]));
        assert_eq!(back.len(), 3);
        assert_eq!(back[0].choices, shot.choices);
        assert_eq!(back[0].file(), Some(path.as_str()));
        assert_eq!(back[1].choices, update.choices);
        assert_eq!(back[2].choices, vec![Choice { label: "Not now".into(), action: Action::Dismiss }, Choice { label: "Tab\there".into(), action: Action::Nothing }]);
        // A list written before buttons were kept reads as before; an odd
        // field or an unknown action is left out or does nothing.
        let old = load(&format!("{HEADER}\na.exe\tA\t\tTitle\tText\tfile:C:\\\\x.png\t5\tseen\n"));
        assert_eq!((old[0].choices.len(), old[0].action.clone(), old[0].seen), (0, Action::OpenFile("C:\\x.png".into()), true));
        let odd = load(&format!("{HEADER}\na.exe\tA\t\tTitle\tText\t\t5\t\tOK\twhat:ever\tlonely\n"));
        assert_eq!(odd[0].choices, vec![Choice { label: "OK".into(), action: Action::Nothing }]);
        // The pictures of the notices about a file change together (a
        // screenshot edited, or its thumbnail made again).
        let mut board = Board::default();
        board.post(shot.clone(), banner());
        board.post(update, Route::Centre);
        let picture = crate::win32::icon::IconImage { width: 1, height: 1, pixels: vec![Some(7)] };
        assert!(board.set_picture(&path, Some(picture.clone())));
        assert_eq!(board.waiting[0].0.picture, Some(picture.clone()), "its card, waiting to show");
        assert!(board.list.iter().filter(|n| n.app == App::screenshots()).all(|n| n.picture == Some(picture.clone())));
        assert!(board.list.iter().filter(|n| n.app == App::updates()).all(|n| n.picture.is_none()));
        assert!(!board.set_picture("C:\\other.png", None));
        // And so does their text (a screenshot cropped: its size).
        assert!(board.set_text(&path, |text| format!("{text}!")));
        assert!(board.waiting[0].0.text.ends_with('!'));
        assert!(board.list.iter().filter(|n| n.app == App::screenshots()).all(|n| n.text.ends_with('!')));
        assert!(board.list.iter().filter(|n| n.app == App::updates()).all(|n| !n.text.ends_with('!')));
        assert!(!board.set_text("C:\\other.png", |text| format!("{text}!")));
    }

    #[test]
    fn notices_say_who_sent_them_and_how_long_ago() {
        let notice = Notice::new(App::program("TRAYW.EXE"), "Download done", "file.zip is ready");
        assert_eq!(notice.spoken(), "Notification from TRAYW: Download done. file.zip is ready");
        assert_eq!(Notice::new(App::program("a.exe"), "", "Only text").spoken(), "Notification from a: Only text");
        assert_eq!(age(100, 130), "Now");
        assert_eq!(age(100, 100 + 5 * 60), "5 min ago");
        assert_eq!(age(100, 100 + 2 * 3600), "2 h ago");
        assert_eq!(age(100, 100 + 86_400), "1 day ago");
        assert_eq!(age(100, 100 + 3 * 86_400), "3 days ago");
        assert_eq!(age(200, 100), "Now", "a clock set back");
        // At most five buttons (a WinRT toast's five, #584).
        let many = n("a", "b").choice("1", Action::Nothing).choice("2", Action::Nothing).choice("3", Action::Nothing).choice("4", Action::Nothing).choice("5", Action::Nothing).choice("6", Action::Nothing);
        assert_eq!(many.choices.len(), 5);
    }
}
