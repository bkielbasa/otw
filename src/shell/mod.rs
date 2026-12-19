//! The desktop shell: desktop icons, the taskbar with its Menu button (a
//! menu with a search field) and clock, a folder (Explorer) window with a
//! menu bar, context menus, dialogs, and the file operations behind them.
//! Drawn in OTW's dark, flat theme (`win32::theme`).
//!
//! The shell is host-side Rust, independent of the display backend: it
//! takes pointer and key input, paints into a [`Surface`] the size of the
//! screen, and hands programs to launch back to the caller. Files live on a
//! [`Volume`] — normally the host directory behind guest drive C:, so the
//! files programs save appear in Explorer and vice versa.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use glyphs::Draw;

pub mod about;
pub mod access_page;
pub mod activation;
pub mod apps;
pub mod account;
pub mod archive;
pub mod banner;
pub mod bluetooth;
pub mod bt_panel;
pub mod capture;
pub mod centre;
pub mod clock;
mod compressed;
mod conflict;
mod dragfiles;
pub use dragfiles::FileDrop;
pub mod datetime;
pub mod display;
pub mod edit;
pub mod elevate;
pub mod firewall;
pub mod fold;
mod form;
pub mod glyphs;
pub mod icons;
pub mod launch;
pub mod keyboard_page;
pub mod launcher;
pub mod layouts;
pub mod clip_history;
pub mod login;
pub mod markup;
pub mod net_panel;
pub mod network;
pub mod night;
pub mod notice;
pub mod notifications;
pub mod notify_page;
pub mod notify_settings;
mod overflow;
pub mod panel;
pub mod personalise;
pub mod popup;
pub mod power;
pub mod quick;
pub mod recycle;
pub mod run;
pub mod screenshots;
pub mod search;
pub mod settings;
pub mod setup;
pub mod sound;
pub mod startup;
pub mod switcher;
pub mod taskbar;
pub mod taskmgr;
mod tasks;
mod text_box;
mod tray;
pub mod tray_bridge;
pub mod updates;
pub mod url_chooser;
pub mod users;
pub mod viewer;
pub mod volume;
pub mod wlan;
pub mod zoom;

use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    time::{Duration, Instant},
};

use crate::{
    shell::launch::LaunchRequest,
    win32::firewall::{PolicyStore, RegistryStore},
    win32::lnk,
    win32::prompt,
    win32::security::{self, access, elevation, AccountType, Accounts, FileOp, Token},
    win32::gfx::{Rect, Region, Surface},
    win32::theme,
    win32::user::{self, Painter},
};
use crate::win32::cursor::{self, Shape};
use compressed::zip_entries;
use icons::{Bitmap, Builtin};
use popup::{Anchor, Command, Item, Menu, Outcome, Style};
use text_box::TextAt;
pub use text_box::ShellCaret;
use volume::{extension, join, parse_path, path_text, Entry, VolPath, Volume};

pub use crate::win32::user::TASKBAR_HEIGHT;
pub use edit::{Edit, EditCommand, Look};
const DOUBLE_CLICK: Duration = Duration::from_millis(500);

/// The moment, for everything the shell times by itself: the second
/// click of a double click, a notice's stay, a page's next reading, a
/// countdown. One place asks the machine, so that a unit test's time is
/// its own ([`test_time`]).
#[cfg(not(test))]
#[inline]
pub(crate) fn now() -> Instant {
    Instant::now()
}

#[cfg(test)]
pub(crate) use test_time::now;

/// A unit test's time: it stands at the moment the test's thread first
/// asked, and moves only when the test says so ([`pass`](test_time::pass)).
/// With the machine's clock, a test thread kept off the CPU for half a
/// second between the two clicks of its double click (48 test threads on
/// a loaded host) had clicked twice instead: the folder did not open, the
/// tray icon heard a second press and no double click (#932).
#[cfg(test)]
pub(crate) mod test_time {
    use super::{Duration, Instant};

    ::std::thread_local! {
        static NOW: ::core::cell::Cell<Option<Instant>> = const { ::core::cell::Cell::new(None) };
    }

    pub(crate) fn now() -> Instant {
        NOW.with(|now| match now.get() {
            Some(at) => at,
            None => {
                let at = Instant::now();
                now.set(Some(at));
                at
            }
        })
    }

    /// Time passes for this test's thread, without waiting.
    pub(crate) fn pass(time: Duration) {
        let at = now() + time;
        NOW.with(|now| now.set(Some(at)));
    }
}

const CELL_WIDTH: i32 = 75;
const CELL_HEIGHT: i32 = 70;
const ROW_HEIGHT: i32 = 17;
const CAPTION: i32 = 18;
/// Width of a flat caption button.
const CAPTION_BUTTON: i32 = 26;
const MENU_BAR: i32 = 19;
const TOOLBAR: i32 = 28;
const STATUS_BAR: i32 = 20;
const BAR_MENUS: [&str; 4] = ["&File", "&Edit", "&View", "&Help"];
/// Room for each notification-area icon.
const TRAY_SLOT: i32 = 22;
/// The hover target of the bell (`Shell::hover_target`).
const BELL_HOVER: usize = usize::MAX - 18;

/// OTW's command prompt (`CMD.EXE`, built in), on drive C:.
fn terminal_path() -> VolPath {
    ["WINDOWS", "SYSTEM", "CMD.EXE"].iter().map(|s| s.to_string()).collect()
}

/// Width of bold text (the clock).
fn gfx_bold_width(text: &str) -> i32 {
    glyphs::width_sized(text, true, 13)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Key {
    Up,
    Down,
    Left,
    Right,
    Home,
    End,
    PageUp,
    PageDown,
    Enter,
    Escape,
    Backspace,
    Delete,
    Tab,
    F2,
    F4,
    F5,
    F10,
    Insert,
    /// The context-menu key.
    Apps,
    /// The Windows logo key.
    Logo,
    /// Print Screen (and SysRq, Alt+Print Screen on a PS/2 keyboard).
    PrintScreen,
    Char(char),
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Mods {
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
    /// The Windows logo key (its shortcuts: Win+A, Win+B, Win+Alt+D).
    pub logo: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Button {
    Left,
    Right,
}

/// A program's taskbar button, supplied by the window system.
#[derive(Clone, Debug, Default)]
pub struct Task {
    pub label: String,
    pub active: bool,
    /// Its button flashes: the program wants the user's attention
    /// (`FlashWindowEx`, a refused `SetForegroundWindow`).
    pub flashing: bool,
    /// File name of the program the window belongs to, for its icon.
    pub program: String,
    /// The program's whole path (`C:\Program Files\X\X.EXE`; empty: not
    /// known): where its file's icon is read from when it is not in the
    /// system folder (#870).
    pub path: String,
    /// The window's own icon, 16 pixels and 32 (`icon::of_window`: the
    /// one it set with WM_SETICON, or its class's). None: its program's
    /// file's shows.
    pub icon: Option<(Bitmap, Bitmap)>,
    /// Its process and window, which Alt+Tab's switcher knows it by
    /// (`switcher`, #841).
    pub window: (u32, u32),
    /// It is minimized (its button is there, its window is not).
    pub minimized: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PointerOutcome {
    /// Not the shell's: deliver it to the program under the pointer.
    Unhandled,
    Handled,
    /// A program's taskbar button was clicked.
    Task(usize),
    /// A mouse event on an icon in the notification area.
    Tray(usize, TrayEvent),
}

/// What the user did to a program's notification-area icon, reported to
/// its program (`notifyicon::TrayInput`, #556).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TrayEvent {
    Down(Button),
    Up(Button),
    DoubleClick(Button),
    /// The pointer moved over it.
    Move,
    /// Enter or Space with it focused (Win+B).
    KeySelect,
    /// Shift+F10 or the menu key with it focused.
    ContextKey,
    /// The pointer came onto it / left it (for a program that draws its
    /// own tip).
    PopupOpen,
    PopupClose,
}

impl TrayEvent {
    /// The mouse message Windows reports for the event.
    pub fn message(self) -> u32 {
        let (base, button) = match self {
            Self::Down(button) => (0x201, button),
            Self::Up(button) => (0x202, button),
            Self::DoubleClick(button) => (0x203, button),
            Self::Move => return 0x200,
            Self::KeySelect | Self::ContextKey | Self::PopupOpen | Self::PopupClose => return 0,
        };
        if button == Button::Right {
            base + 3
        } else {
            base
        }
    }
}

/// An icon in the taskbar notification area, supplied by the window system.
#[derive(Clone, Debug, Default)]
pub struct TrayItem {
    pub icon: Option<Bitmap>,
    pub tip: String,
    /// The program draws its own tip (version 4 without `NIF_SHOWTIP`):
    /// the shell shows none and says `PopupOpen`/`PopupClose` instead.
    pub own_tip: bool,
    /// Its program's executable (what the user's choice to show it on the
    /// taskbar or behind ^ is kept by, #500; empty: nothing to keep it
    /// by, it shows), and the icon's `uID` and GUID.
    pub exe: String,
    pub id: u32,
    pub guid: Option<[u8; 16]>,
}

/// Paint passes, interleaved by the caller with program windows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Layer {
    /// The desktop and, when a program is in front, the folder window.
    Background,
    /// The folder window when it is the foreground window.
    Foreground,
    /// The taskbar, menus and dialogs.
    Top,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Focus {
    Desktop,
    Explorer,
    /// The Settings window.
    Settings,
    Program,
}

/// One of the shell's own windows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ShellWindow {
    Explorer,
    Settings,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Place {
    Desktop,
    Explorer,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Target {
    Computer,
    Path(VolPath),
}

#[derive(Clone, Debug)]
struct DesktopIcon {
    label: String,
    target: Target,
    is_dir: bool,
}

struct Explorer {
    rect: Rect,
    path: VolPath,
    entries: Vec<Entry>,
    selected: Option<usize>,
    /// With Ctrl or Shift, several entries are selected (`selected` among
    /// them); empty otherwise.
    marked: Vec<usize>,
    scroll: usize,
    minimized: bool,
    /// The normal position while maximized.
    restore: Option<Rect>,
    /// Browsing inside a ZIP file: `path` is the ZIP file's path and then
    /// the folders inside it.
    zip: Option<ZipView>,
}

/// A ZIP file shown as a folder (read-only).
struct ZipView {
    /// How long the ZIP file's own path is (the rest of the window's path
    /// is inside it).
    depth: usize,
    listing: std::rc::Rc<crate::archive::zip::Listing>,
}

/// The progress window of an archive job.
struct JobWindow {
    job: archive::Job,
    /// Shown (the job did not finish at once).
    shown: bool,
    /// A question (replace a file?) is open.
    waiting: bool,
    after: After,
    painted: (Instant, u32),
}

/// What follows a finished archive job.
#[derive(Clone, Debug, PartialEq, Eq)]
enum After {
    /// Select the result where it is (the ZIP file made).
    Select,
    /// Open the result's folder (Extract all).
    Explore,
    /// Open this file (one opened from inside a ZIP file).
    Open(VolPath),
    Refresh,
}

/// An extraction to do (kept for doing it again with an administrator's
/// rights).
#[derive(Clone, Debug, PartialEq, Eq)]
struct ExtractRequest {
    zip: VolPath,
    /// The folder of the archive the items were picked in, and the items
    /// (paths inside the archive); everything when `None`.
    pick: Option<(VolPath, Vec<VolPath>)>,
    dest: VolPath,
    after: After,
}

struct Rename {
    place: Place,
    index: usize,
    path: VolPath,
    edit: Edit,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Confirmed {
    /// To the Recycle Bin.
    Delete(VolPath),
    /// Several selected items, to the Recycle Bin.
    DeleteAll(Vec<VolPath>),
    /// For good (Shift+Delete, another drive).
    DeleteForever(Vec<VolPath>),
    ShutDown,
    Restart,
    /// Go on with an administrator's rights (the path to show).
    Elevate(Elevated, String),
    /// End a process and those it started (Task Manager).
    EndTree(u32),
    /// Open a file the system offers to show (the report of the kernel's
    /// last stop, #28).
    Show(VolPath),
}

enum DialogKind {
    Message,
    Confirm(Confirmed),
    Run(run::RunBox),
    /// A system prompt (`win32::prompt`): two answers of its own.
    Prompt(prompt::Request),
    /// Extract all: where to (a folder's path).
    Extract { zip: VolPath, edit: Edit },
    /// An archive job found a file there already: replace it?
    Overwrite,
    /// A program's window does not respond (its process): close it, or wait?
    Hung(u32),
    /// A program stopped working (an exception nobody handled, #28): its
    /// one answer closes it.
    Stopped,
    /// "How do you want to open this?": which registered program opens a
    /// link no program is chosen for (#593).
    ChooseUrl(url_chooser::Chooser),
    /// A screenshot's "Save as...": where to (#504); the markup window's
    /// picture (a PNG) rather than the file's, when it is one (#615).
    SaveAs { from: VolPath, edit: Edit, picture: Option<Vec<u8>> },
    /// "Replace or Skip Files": files in the way of a copy or move (#664).
    Conflict(Box<conflict::Ask>),
}

struct Dialog {
    title: String,
    lines: Vec<String>,
    kind: DialogKind,
    rect: Rect,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum DialogButton {
    Ok,
    Cancel,
    Yes,
    No,
    /// A system prompt's first or second answer.
    Choice(usize),
    Replace,
    ReplaceAll,
    Skip,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum MenuOwner {
    Start,
    Bar(usize),
    Context(Place),
    /// The folder window's window menu.
    Window,
    /// A text box's Cut/Copy/Paste menu (the dialogs' boxes, Rename).
    Field,
}

struct OpenMenu {
    menu: Menu,
    owner: MenuOwner,
}

struct Clip {
    paths: Vec<VolPath>,
    cut: bool,
    /// The paths are inside this ZIP file (pasting extracts them).
    zip: Option<VolPath>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum ClickTarget {
    Icon(usize),
    Row(usize),
    Caption,
    Tray(usize),
    /// A program of the URL chooser's.
    Chooser(usize),
}

pub struct Shell {
    volume: Option<Volume>,
    /// Extra desktop programs (a disk image has no desktop folder).
    programs: Vec<(String, VolPath)>,
    icons: Vec<DesktopIcon>,
    desktop_selected: Option<usize>,
    explorer: Option<Explorer>,
    focus: Focus,
    /// Of the shell's two windows, the Settings window was used last: it
    /// is over the folder window when neither is in use.
    settings_over_explorer: bool,
    menu: Option<OpenMenu>,
    dialog: Option<Dialog>,
    rename: Option<Rename>,
    clip: Option<Clip>,
    drag: Option<(i32, i32)>,
    /// One of the shell's windows being resized by a border.
    resize: Option<Resize>,
    captured: bool,
    /// The left button is held after a press in a text box: moves select.
    text_drag: bool,
    /// The last press in a text box: where and when (the next one near it
    /// soon after is a double click).
    text_press: Option<(i32, i32, Instant)>,
    /// When the text box caret's blink last began (a key or a press: on
    /// for a period from then, #647), on `caret::now_us`'s clock, and the
    /// user's blink time then.
    caret_since: u64,
    caret_blink: u32,
    /// A fixed time for the caret's blink instead of the clock (tests).
    caret_clock: Option<u64>,
    /// Icons in the notification area, kept up to date by the window system.
    tray: Vec<TrayItem>,
    /// A notification-area icon being pressed.
    tray_press: Option<(usize, Button)>,
    /// What happened to programs' icons other than clicks (moves, the
    /// keyboard), with where, for the desktop (`take_tray_events`).
    tray_events: Vec<(usize, TrayEvent, (i32, i32))>,
    /// The program's icon the pointer is on (its popup is open).
    tray_popup: Option<usize>,
    /// A program's icon clicked: no tip over it until the pointer leaves.
    tray_popup_clicked: Option<usize>,
    /// Notices (#499): the cards, the notification centre, do not
    /// disturb.
    notify: notifications::State,
    /// Last pointer position over the taskbar, for tooltips.
    hover: Option<(i32, i32)>,
    /// What the taskbar's clock last showed: its local minute (or second)
    /// and how it was written (`clock::clock_key`).
    clock_shown: Cell<Option<(i64, crate::win32::clock::format::ClockFormat, bool, bool)>>,
    last_click: Option<(ClickTarget, Instant)>,
    launch: Option<LaunchRequest>,
    /// Scheduled tasks' runs waiting to be started (`tasks`).
    task_launches: std::collections::VecDeque<LaunchRequest>,
    /// The Task Scheduler's runs, once enabled (`enable_tasks`).
    tasks: Option<crate::win32::taskschd::runner::Runner>,
    /// What logons start (the Startup folders, the Run keys), once enabled
    /// (`enable_startup`).
    startup: Option<startup::Session>,
    /// Logons since the shell started: each runs its startup programs once.
    logons: u64,
    screen: (i32, i32),
    icon_cache: RefCell<HashMap<String, Option<Bitmap>>>,
    /// What the Menu button's search can find, gathered when first needed.
    search_index: RefCell<Option<Vec<search::Candidate>>>,
    /// Names of the programs running, kept up to date by the window system.
    pub running: Vec<String>,
    /// Set when the user confirms Shut Down.
    pub quit: bool,
    /// The Settings window, when open (the Firewall and User accounts
    /// pages among its sections).
    settings: Option<settings::Window>,
    /// Where the firewall's policy is kept, and its generation when the
    /// window last read it.
    firewall_store: Box<dyn PolicyStore>,
    firewall_generation: u64,
    /// Where the accounts are kept, once the shell asks who is there
    /// (`enable_accounts`); without it the shell is the legacy user's.
    accounts: Option<Box<dyn AccountStore>>,
    /// The first-account, log-on or locked screen, when shown.
    login: Option<login::Login>,
    /// Who is logged on: the shell acts for them (their folders, their
    /// rights in Explorer).
    user: Option<Token>,
    /// A user logged off: the host ends their programs.
    session_end: Option<Token>,
    /// Set when the user asks to log off: the host asks their programs
    /// first, then calls `log_off`.
    pub log_off_requested: bool,
    places: Places,
    /// The User Account Control screen, when an elevation prompt shows.
    elevation: Option<elevate::Screen>,
    /// What the shell does once its own elevation prompts are agreed to.
    pending: Vec<(u64, Pending)>,
    /// The elevated token an Explorer operation runs with, while it runs.
    acting: Option<Token>,
    /// What the host says the computer has, for Settings' About page.
    facts: Option<about::Facts>,
    /// Updates of OTW's parts: looking, downloading, installing.
    updates: updates::Updates,
    /// What updates need from the system (none: no updates).
    update_host: Option<Box<dyn updates::Host>>,
    /// Wi-Fi's remembered networks and joins, and the internet check.
    net: wlan::Service,
    /// Set when the user confirms Restart: the host restarts the machine.
    pub restart: bool,
    /// Set when the user chooses Sleep: the host puts the machine to sleep.
    pub sleep: bool,
    /// The machine can sleep (the host says so): Sleep is offered.
    pub can_sleep: bool,
    /// Ctrl+Alt+Del's screen, or the one of the session ending.
    power: Option<power::Screen>,
    /// What was chosen on the session-ending screen, for the host.
    power_choice: Option<power::Choice>,
    /// The desktop's background: the user's choice, and it made for the
    /// screen (copied into the desktop when painted).
    wallpaper: crate::win32::wallpaper::Wallpaper,
    wallpaper_view: Option<Surface>,
    /// The background's picture, decoded.
    picture: Option<personalise::Picture>,
    /// The background changes (`win32::wallpaper`) the shell has seen.
    wallpaper_generation: u64,
    /// When the shell last looked whether a program changed the look
    /// (#552).
    look_checked: Option<Instant>,
    /// Night light (#551), and when its schedule was last asked.
    night: night::State,
    night_checked: Option<Instant>,
    /// The background's picture could not be read (the colour shows).
    wallpaper_unreadable: bool,
    /// The modifier keys held (Ctrl- and Shift-clicks select several).
    mods: Mods,
    /// Desktop icons selected with Ctrl or Shift (`desktop_selected`
    /// among them); empty otherwise.
    desktop_marked: Vec<usize>,
    /// Compressing or extracting, with its progress window.
    job: Option<JobWindow>,
    /// How long a job works at a time (the first time, before its
    /// progress window shows, and then each `tick`).
    job_first_slice: Duration,
    job_slice: Duration,
    /// Files pressed inside a ZIP file, perhaps being dragged out: where
    /// the press was, and whether it has moved far enough to be a drag.
    zip_drag: Option<(i32, i32, bool)>,
    /// Items pressed in the folder window or on the desktop, perhaps
    /// being dragged (#517).
    file_drag: Option<dragfiles::FileDrag>,
    /// Files dropped on programs' windows, for the desktop to hand over
    /// (and drags that left one, #665).
    file_drops: Vec<FileDrop>,
    /// The session clipboard's change that holds the shell's own Cut or
    /// Copy (`clip`), #518.
    clip_sequence: u32,
    /// The Recycle Bin: what the last delete put there (Ctrl+Z), #586.
    bin: recycle::State,
    /// Task Manager, when open (on top of the other windows), and whether
    /// it has the keyboard.
    taskmgr: Option<taskmgr::Window>,
    taskmgr_focus: bool,
    /// Programs End task asked to close, ended if they have not by then.
    closing: Vec<taskmgr::Closing>,
    /// Programs that do not respond the user chose to wait for.
    waited: Vec<u32>,
    /// The registry's changes the Apps page has shown.
    apps_generation: u64,
    /// The panel a notification-area icon opened (`quick`).
    quick: Option<quick::Quick>,
    /// The page it was opened on (its icon, or shortcut, closes it again).
    quick_root: quick::View,
    /// The icon the keyboard was on when it opened the panel (Esc goes
    /// back there).
    quick_return: Option<tray::TrayIcon>,
    /// Devices connecting and disconnecting by themselves, for notices.
    bt_watch: bt_panel::Watcher,
    /// The notification-area icon with the keyboard (Win+B).
    tray_focus: Option<tray::TrayIcon>,
    /// Programs' icons behind ^ and the grid it opens (#500).
    overflow: overflow::State,
    /// Keeping the master volume across restarts.
    volume_saver: sound::Saver,
    /// The microphone as the notification area last showed it (#501).
    mic_seen: sound::Mic,
    /// The launcher (Alt+Space), its file index and what it learned.
    launcher: launcher::State,
    /// Screenshots (#504): the countdown, the overlay, the last region.
    screenshots: screenshots::State,
    /// The picture viewer (#616), on top of the other windows.
    viewer: viewer::State,
    /// Clipboard history (Win+V): what was copied, its panel (#503).
    cliphist: clip_history::State,
    /// Keyboard layouts: the user's, the one on, switching (#505).
    layouts: layouts::State,
    /// Alt+Tab: the windows as last used, and its switcher (#841).
    switcher: switcher::State,
}

/// The shell's windows that can be resized.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Resizable {
    Explorer,
    Settings,
}

/// A resize in progress: which window, by which border (HTLEFT and so
/// on), its rectangle and the pointer when it began.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Resize {
    target: Resizable,
    hit: i32,
    start: Rect,
    from: (i32, i32),
}

/// The smallest the folder window gets.
const EXPLORER_MIN: (i32, i32) = (320, 220);

/// Something the shell does with an administrator's full rights, once the
/// user agrees (User Account Control).
#[derive(Clone, Debug, PartialEq, Eq)]
enum Pending {
    /// Start a program elevated.
    Launch(LaunchRequest),
    Firewall,
    Users,
    /// Do in Explorer what the user's own rights did not allow.
    Explorer(Elevated),
    /// Give a system prompt the answer that changes the computer
    /// (`prompt::Kind::Change`).
    Answer(prompt::Request),
    /// Download and install the updates offered.
    Updates,
    /// Change the clock and the time zone (Settings' Date and time).
    DateTime,
    /// Change the network's settings (Settings' Network).
    Network,
    /// End these processes (Task Manager: another user's, or elevated);
    /// at once, or asking them to close first.
    EndTasks(Vec<u32>, bool),
    /// Switch a startup program of everyone's on or off (Settings' Startup
    /// apps): its id, on.
    Startup(String, bool),
}

/// Explorer operations that can go on with an administrator's rights.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Elevated {
    Delete(VolPath),
    DeleteForever(VolPath),
    Create { place: Place, folder: bool },
    /// Compress these items into a ZIP file beside them.
    Compress(Vec<VolPath>),
    Extract(ExtractRequest),
    /// A copy or move (a drag, a drop, a paste) into a folder (#664).
    Transfer(Box<dragfiles::Transfer>),
}

/// The folders the shell shows (volume paths): the user's desktop and the
/// shared one, the Start Menu's Programs (the user's, then everyone's),
/// the documents.
#[derive(Clone, Debug)]
struct Places {
    desktop: VolPath,
    common_desktop: Option<VolPath>,
    programs: Vec<VolPath>,
    documents: VolPath,
}

impl Places {
    fn of(token: &Token) -> Self {
        let folders = security::profile::Folders::of(token);
        if token.is_legacy() {
            return Self {
                desktop: parse_path(setup::DESKTOP),
                common_desktop: None,
                programs: vec![parse_path(setup::PROGRAMS)],
                documents: parse_path(setup::DOCUMENTS),
            };
        }
        Self {
            desktop: parse_path(&folders.desktop),
            common_desktop: Some(parse_path(security::profile::COMMON_DESKTOP)),
            programs: vec![parse_path(&folders.programs), parse_path(security::profile::COMMON_PROGRAMS)],
            documents: parse_path(&folders.documents),
        }
    }
}

/// Where the shell finds accounts and what it does when someone logs on
/// or off; [`DriveAccounts`] on a real drive, something smaller in tests.
pub trait AccountStore {
    fn load(&self) -> Accounts;
    fn save(&self, accounts: &Accounts) -> Result<(), String>;
    /// Fresh random bytes for a password's salt.
    fn salt(&self) -> Vec<u8>;
    /// `token` logged on (`first`: the computer's first account): make
    /// their profile, start their session.
    fn logged_on(&self, token: &Token, first: bool);
    fn logged_off(&self);
}

/// The accounts on drive C: (`security::store`).
pub struct DriveAccounts;

impl AccountStore for DriveAccounts {
    fn load(&self) -> Accounts {
        security::store::load()
    }
    fn save(&self, accounts: &Accounts) -> Result<(), String> {
        security::store::save(accounts)
    }
    fn salt(&self) -> Vec<u8> {
        security::store::random(16)
    }
    fn logged_on(&self, token: &Token, first: bool) {
        security::store::prepare_profile(token);
        if first {
            // The drive had no users: what it had becomes the first
            // administrator's (see `security::migrate`).
            for note in security::migrate::adopt_legacy(token) {
                eprintln!("OTW: {note}");
            }
        }
        security::store::begin_session(token.clone());
    }
    fn logged_off(&self) {
        security::store::end_session();
    }
}

/// Text in the font's code page (Windows-1252: dashes, quotes, the euro).
/// The clipboard the shell's own copies and pastes use: the session's
/// (in tests, each test thread's own, so tests running side by side do
/// not see each other's copies).
pub(crate) fn clipboard() -> crate::win32::clipboard::SystemClipboard {
    #[cfg(test)]
    {
        TEST_CLIPBOARD.with(|c| c.clone())
    }
    #[cfg(not(test))]
    {
        crate::win32::clipboard::session()
    }
}

#[cfg(test)]
::std::thread_local! {
    static TEST_CLIPBOARD: crate::win32::clipboard::SystemClipboard = crate::win32::clipboard::SystemClipboard::default();
}

/// The clipboard's text, for the shell's own fields' Ctrl+V.
fn paste_text() -> Option<String> {
    launcher::clipboard_text()
}

fn stem(name: &str) -> &str {
    name.rsplit_once('.')
        .map(|(stem, _)| stem)
        .filter(|s| !s.is_empty())
        .unwrap_or(name)
}

/// Split text into lines that fit `width` pixels (at spaces; a word too
/// long for a line between graphemes).
fn wrap(text: &str, width: i32) -> Vec<String> {
    text.split('\n').flat_map(|paragraph| glyphs::wrap(paragraph, width)).collect()
}

/// Cut text to `width` pixels, whole graphemes, with "…" when it was.
fn fit(text: &str, width: i32) -> String {
    glyphs::fit(text, width)
}

fn type_name(entry: &Entry) -> String {
    if entry.is_dir {
        return "Folder".into();
    }
    match extension(&entry.name).as_str() {
        "EXE" | "COM" => "Application".into(),
        "DLL" => "Application Extension".into(),
        "LNK" => "Shortcut".into(),
        "TXT" => "Text Document".into(),
        "BMP" => "Bitmap Image".into(),
        "INI" | "INF" => "Configuration Settings".into(),
        "HLP" => "Help File".into(),
        "ZIP" => "Compressed (zipped) Folder".into(),
        "" => "File".into(),
        ext => format!("{ext} File"),
    }
}

fn size_text(size: u64) -> String {
    format!("{}KB", size.div_ceil(1024))
}

fn with_clip(p: &mut Painter<'_>, rect: Rect, paint: impl FnOnce(&mut Painter<'_>)) {
    let narrowed = p.clip.intersect_rect(&rect);
    let saved = std::mem::replace(&mut p.clip, narrowed);
    paint(p);
    p.clip = saved;
}

/// `rect` moved down into `work` if its caption went above it.
fn keep_caption(rect: Rect, work: Rect) -> Rect {
    if rect.top < work.top {
        Rect::new(rect.left, work.top, rect.right, rect.bottom.max(work.top + CAPTION))
    } else {
        rect
    }
}

impl Shell {
    pub fn new(volume: Option<Volume>, programs: Vec<(String, VolPath)>) -> Self {
        let mut shell = Self {
            volume,
            programs,
            icons: Vec::new(),
            desktop_selected: None,
            explorer: None,
            focus: Focus::Desktop,
            settings_over_explorer: true,
            menu: None,
            dialog: None,
            rename: None,
            clip: None,
            drag: None,
            resize: None,
            captured: false,
            text_drag: false,
            text_press: None,
            caret_since: 0,
            caret_blink: crate::win32::caret::BLINK_MS,
            caret_clock: None,
            tray: Vec::new(),
            tray_press: None,
            tray_events: Vec::new(),
            tray_popup: None,
            tray_popup_clicked: None,
            notify: notifications::State::default(),
            hover: None,
            clock_shown: Cell::new(None),
            last_click: None,
            launch: None,
            task_launches: std::collections::VecDeque::new(),
            tasks: None,
            startup: None,
            logons: 0,
            screen: (1024, 700),
            icon_cache: RefCell::new(HashMap::new()),
            search_index: RefCell::new(None),
            launcher: launcher::State::default(),
            screenshots: screenshots::State::default(),
            viewer: viewer::State::default(),
            cliphist: clip_history::State::default(),
            layouts: layouts::State::default(),
            switcher: switcher::State::default(),
            running: Vec::new(),
            quit: false,
            settings: None,
            firewall_store: Box::new(RegistryStore),
            firewall_generation: 0,
            accounts: None,
            login: None,
            user: None,
            session_end: None,
            log_off_requested: false,
            places: Places::of(&Token::legacy()),
            elevation: None,
            pending: Vec::new(),
            acting: None,
            facts: None,
            updates: updates::Updates::new(),
            update_host: None,
            net: wlan::Service::default(),
            restart: false,
            sleep: false,
            can_sleep: false,
            power: None,
            power_choice: None,
            wallpaper: Default::default(),
            wallpaper_view: None,
            picture: None,
            wallpaper_generation: 0,
            look_checked: None,
            night: night::State::default(),
            night_checked: None,
            wallpaper_unreadable: false,
            mods: Mods::default(),
            desktop_marked: Vec::new(),
            job: None,
            job_first_slice: Duration::from_millis(150),
            job_slice: Duration::from_millis(40),
            zip_drag: None,
            file_drag: None,
            file_drops: Vec::new(),
            clip_sequence: 0,
            bin: recycle::State::default(),
            taskmgr: None,
            taskmgr_focus: false,
            closing: Vec::new(),
            waited: Vec::new(),
            apps_generation: 0,
            quick: None,
            quick_root: quick::View::Main,
            quick_return: None,
            bt_watch: bt_panel::Watcher::default(),
            tray_focus: None,
            overflow: Default::default(),
            volume_saver: sound::Saver::default(),
            mic_seen: sound::Mic::default(),
        };
        shell.refresh();
        shell.load_look();
        shell.load_access();
        shell.load_night();
        shell.load_wallpaper();
        shell.restore_volume();
        shell.load_layouts();
        shell
    }

    /// The modifier keys held now (the host tells, before a click).
    pub fn set_modifiers(&mut self, mods: Mods) {
        self.mods = mods;
    }

    // ── Users ────────────────────────────────────────────────────────────

    /// Keep accounts in `store`: someone must log on (or, on a computer
    /// without accounts, make the first) before the desktop shows.
    pub fn enable_accounts(&mut self, store: Box<dyn AccountStore>) {
        self.accounts = Some(store);
        self.show_log_on();
    }

    fn show_log_on(&mut self) {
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
        self.dialog = None;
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
            self.power = Some(power::Screen::Options { sleep: self.can_sleep, user: self.user.is_some() });
        }
    }

    /// Show a power screen (the session ending, programs holding it up),
    /// or none.
    pub fn show_power(&mut self, screen: Option<power::Screen>) {
        if screen.is_some() {
            self.menu = None;
            self.dialog = None;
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

    fn power_chosen(&mut self, choice: power::Choice) -> bool {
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

    fn log_on_as(&mut self, accounts: &Accounts, name: &str, first: bool) {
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
        self.load_wallpaper();
        self.login = None;
        self.focus = Focus::Desktop;
        self.desktop_selected = None;
        self.refresh();
    }

    fn login_request(&mut self, request: login::Request) -> bool {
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
        self.login = Some(login::Login::locked(tile));
    }

    /// The user asks to log off: the host asks their programs first (as
    /// for a shut down), then calls `log_off` unless they hold it up.
    fn request_log_off(&mut self) {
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
    fn acting_token(&self) -> Token {
        self.acting.clone().or_else(|| self.user.clone()).unwrap_or_else(Token::legacy)
    }

    /// Like `denied`, but where an administrator's rights would do, the
    /// user may go on with them: "Continue" asks for elevation and then
    /// does `retry` with the elevated token.
    fn denied_elevating(&mut self, path: &[String], op: FileOp, retry: Elevated) -> bool {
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
    fn explorer_elevated(&mut self, operation: Elevated, token: Option<Token>) {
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
    fn denied(&mut self, path: &[String], op: FileOp) -> bool {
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

    pub fn volume(&self) -> Option<&Volume> {
        self.volume.as_ref()
    }

    pub fn set_screen(&mut self, width: i32, height: i32) {
        if self.screen != (width, height) {
            self.screen = (width, height);
            self.quick = None;
            self.close_centre();
            self.close_overflow();
            if let Some(window) = &mut self.settings {
                window.fit_screen((width, height));
            }
            if let Some(explorer) = self.explorer.as_mut().filter(|e| e.restore.is_some()) {
                explorer.rect = Rect::new(0, 0, width, height - TASKBAR_HEIGHT);
            } else if let Some(explorer) = &mut self.explorer {
                let (w, h) = (
                    explorer.rect.width().min(width),
                    explorer.rect.height().min(height - TASKBAR_HEIGHT),
                );
                let x = explorer.rect.left.clamp(0, (width - w).max(0));
                let y = explorer
                    .rect
                    .top
                    .clamp(0, (height - TASKBAR_HEIGHT - h).max(0));
                explorer.rect = Rect::sized(x, y, w, h);
            }
            // The background is made again for the new size.
            self.render_wallpaper();
        }
    }

    /// Whether a program the user asked to start waits for
    /// [`Shell::take_launch`].
    pub fn launch_pending(&self) -> bool {
        self.launch.is_some() || !self.task_launches.is_empty()
    }

    /// The next program the user asked to start.
    pub fn take_launch(&mut self) -> Option<LaunchRequest> {
        self.launch.take().or_else(|| self.task_launches.pop_front())
    }

    /// A program window was activated by the window system.
    pub fn focus_program(&mut self) {
        self.commit_rename();
        self.focus = Focus::Program;
        self.taskmgr_focus = false;
        self.screenshots.markup_focus = false;
        self.viewer.focus = false;
    }

    /// The Settings window is the one in use: in front, with the keyboard.
    pub(super) fn focus_settings(&mut self) {
        self.taskmgr_focus = false;
        self.screenshots.markup_focus = false;
        self.viewer.focus = false;
        self.focus = Focus::Settings;
        self.settings_over_explorer = true;
    }

    /// The folder window is the one in use.
    fn focus_explorer(&mut self) {
        self.taskmgr_focus = false;
        self.screenshots.markup_focus = false;
        self.viewer.focus = false;
        self.focus = Focus::Explorer;
        self.settings_over_explorer = false;
    }

    /// Which of the shell's windows is at a point, as they are stacked:
    /// the one in use over the programs' windows (`program_hit`: one is
    /// there), the other under them, the one used last over the other.
    fn shell_window_at(&self, x: i32, y: i32, program_hit: bool) -> Option<ShellWindow> {
        let settings = self.settings.as_ref().is_some_and(|w| w.rect.contains(x, y));
        let explorer = self.in_explorer(x, y);
        match self.focus {
            Focus::Settings if settings => return Some(ShellWindow::Settings),
            Focus::Explorer if explorer => return Some(ShellWindow::Explorer),
            _ => {}
        }
        if program_hit {
            return None;
        }
        let stacked = if self.settings_over_explorer {
            [(settings, ShellWindow::Settings), (explorer, ShellWindow::Explorer)]
        } else {
            [(explorer, ShellWindow::Explorer), (settings, ShellWindow::Settings)]
        };
        stacked.into_iter().find(|&(hit, _)| hit).map(|(_, window)| window)
    }

    /// The desktop (or the folder window) takes the keyboard focus, e.g.
    /// after the program in use was minimized.
    pub fn focus_desktop(&mut self) {
        self.focus = if self.explorer.as_ref().is_some_and(|e| !e.minimized) {
            Focus::Explorer
        } else {
            Focus::Desktop
        };
    }

    /// Show a message box from the system (e.g. how a program ended).
    pub fn show_message(&mut self, title: &str, text: &str) {
        self.message(title, text);
    }

    /// "<program> has stopped working" (#28): Windows Error Reporting's
    /// dialog, whose one answer closes the program (ended already).
    pub fn show_stopped(&mut self, title: &str, text: &str) {
        self.dialog = Some(self.make_dialog(title, text, DialogKind::Stopped));
    }

    /// A question from the system whose Yes opens `path` (a file on drive
    /// C:, from its root), e.g. the report of the kernel's last stop.
    pub fn offer_to_open(&mut self, title: &str, text: &str, path: VolPath) {
        self.dialog = Some(self.make_dialog(title, text, DialogKind::Confirm(Confirmed::Show(path))));
    }

    /// The running program exited: take the focus back and show any files
    /// it saved.
    pub fn program_exited(&mut self, error: Option<String>) {
        if self.focus == Focus::Program {
            self.focus = if self.explorer.is_some() {
                Focus::Explorer
            } else {
                Focus::Desktop
            };
        }
        self.refresh();
        if let Some(error) = error {
            self.message("Program Error", &error);
        }
    }

    /// Whether the desktop, the folder window or one of the shell's
    /// dialogs (Run, a message box, Extract all, Save as: windows of their
    /// own on Windows, the foreground one while they are up, #654) rather
    /// than a program is in use. The screenshot overlay takes the keyboard
    /// (wants_keyboard) but not this: the program in use stays in use, and
    /// gets the keyboard back when the capture ends, as after the launcher
    /// and clipboard history.
    pub fn has_focus(&self) -> bool {
        self.secure_shown() || self.focus != Focus::Program || self.dialog.is_some() || self.taskmgr_focus || self.markup_focused() || self.viewer_focused()
    }

    /// Whether the shell has the keyboard only for a dialog over the
    /// program in use: when it closes, that program's window is activated
    /// again (#654, `activation`).
    pub fn dialog_over_program(&self) -> bool {
        self.dialog.is_some() && self.focus == Focus::Program && !self.secure_shown() && !self.taskmgr_focus && !self.markup_focused() && !self.viewer_focused()
    }

    pub fn foreground_explorer(&self) -> bool {
        self.focus == Focus::Explorer && self.explorer_visible()
    }

    /// The folder window is open and not minimized.
    fn explorer_visible(&self) -> bool {
        self.explorer.as_ref().is_some_and(|e| !e.minimized)
    }

    /// Whether the shell has keyboard focus (or a menu or dialog is open).
    pub fn wants_keyboard(&self) -> bool {
        self.secure_shown() || self.focus != Focus::Program || self.menu.is_some() || self.dialog.is_some() || self.taskmgr_focus || self.quick.is_some() || self.tray_focus.is_some() || self.launcher_open() || self.clip_open() || self.overflow_open()
            // The screenshot overlay, coming or up; the markup window.
            || self.capture_has_keyboard() || self.markup_focused() || self.viewer_focused()
            // The notification centre, and the cards after Win+Shift+V
            // (a card that just shows never takes the keyboard).
            || self.notify.centre.is_some() || self.notify.has_keyboard()
    }

    pub fn explorer_path(&self) -> Option<String> {
        self.explorer.as_ref().map(|e| path_text(&e.path))
    }

    pub fn dialog_title(&self) -> Option<&str> {
        self.dialog.as_ref().map(|d| d.title.as_str())
    }

    pub fn menu_open(&self) -> bool {
        self.menu.is_some()
    }

    /// Screen rectangle of an open menu item, for scripted input and tests.
    pub fn menu_item_rect(&self, label: &str) -> Option<Rect> {
        self.menu.as_ref()?.menu.item_rect(label)
    }

    /// Keep the firewall's policy in `store` (the registry unless told).
    pub fn set_firewall_store(&mut self, store: Box<dyn PolicyStore>) {
        self.firewall_store = store;
        if let Some(panel) = self.settings.as_mut().and_then(|w| w.firewall.as_mut()) {
            panel.replace_policy(self.firewall_store.load());
        }
    }

    /// The Firewall page of the Settings window, when open.
    pub fn firewall_panel(&self) -> Option<&firewall::Panel> {
        self.settings.as_ref()?.firewall.as_ref()
    }

    /// Open Settings on the Firewall (or bring it back): it changes the
    /// computer's settings, so it asks for an administrator's rights.
    pub fn open_firewall(&mut self) {
        self.show_section(settings::Section::Firewall, true);
    }

    fn open_firewall_now(&mut self) {
        let (generation, policy, screen) = (self.firewall_store.generation(), self.firewall_store.load(), self.screen);
        let window = self.settings_window(settings::Section::Firewall);
        if window.firewall.is_none() {
            window.firewall = Some(firewall::Panel::new(policy, screen));
            window.layout();
            self.firewall_generation = generation;
        }
        self.commit_rename();
        self.focus_settings();
    }

    /// Read the policy again when it changed elsewhere while the Firewall
    /// window is open (a prompt answered). Returns whether it did.
    fn refresh_firewall(&mut self) -> bool {
        let Some(panel) = self.settings.as_mut().and_then(|w| w.firewall.as_mut()) else {
            return false;
        };
        let generation = self.firewall_store.generation();
        if generation == self.firewall_generation {
            return false;
        }
        self.firewall_generation = generation;
        panel.replace_policy(self.firewall_store.load());
        true
    }

    /// What the Firewall window did: save a changed policy, close.
    fn firewall_outcome(&mut self, outcome: firewall::Outcome) {
        match outcome {
            firewall::Outcome::Changed => {
                if let Some(panel) = self.settings.as_ref().and_then(|w| w.firewall.as_ref()) {
                    self.firewall_store.save(&panel.policy);
                    self.firewall_generation = self.firewall_store.generation();
                }
            }
            firewall::Outcome::Close => self.close_settings(),
            firewall::Outcome::Nothing | firewall::Outcome::Redraw => {}
        }
    }

    // ── User accounts ────────────────────────────────────────────────────

    /// The User accounts page of the Settings window, when open.
    pub fn users_panel(&self) -> Option<&users::Panel> {
        self.settings.as_ref()?.users.as_ref()
    }

    /// Open Settings on User accounts: an administrator's rights first.
    pub fn open_users(&mut self) {
        if self.accounts.is_none() {
            return self.message("User Accounts", "This computer has no user accounts: everyone uses it as the same user.");
        }
        self.show_section(settings::Section::Users, true);
    }

    fn open_users_now(&mut self) {
        let Some(store) = &self.accounts else {
            return;
        };
        let rows = users::rows(&store.load());
        let current = self.user.as_ref().map(|u| u.user.name.clone());
        let screen = self.screen;
        let window = self.settings_window(settings::Section::Users);
        if window.users.is_none() {
            window.users = Some(users::Panel::new(rows, current, screen));
            window.layout();
        }
        self.commit_rename();
        self.focus_settings();
    }

    fn users_outcome(&mut self, outcome: users::Outcome) {
        match outcome {
            users::Outcome::Act(action) => {
                let Some(store) = &self.accounts else {
                    return;
                };
                let mut accounts = store.load();
                let current = self.user.as_ref().map(|u| u.user.name.clone());
                let salt = store.salt();
                let result = users::apply(&mut accounts, &action, current.as_deref(), &salt).and_then(|()| store.save(&accounts));
                let select = match &action {
                    users::Action::Create { name, .. } => Some(name.clone()),
                    _ => None,
                };
                if let Some(panel) = self.settings.as_mut().and_then(|w| w.users.as_mut()) {
                    match result {
                        Ok(()) => panel.replace_accounts(users::rows(&accounts), select.as_deref()),
                        Err(error) => panel.fail(&error),
                    }
                }
            }
            users::Outcome::Close => self.close_settings(),
            users::Outcome::Nothing | users::Outcome::Redraw => {}
        }
    }

    // ── User Account Control ─────────────────────────────────────────────

    /// The User Account Control screen being shown.
    pub fn elevation_shown(&self) -> Option<&elevate::Screen> {
        self.elevation.as_ref()
    }

    /// Whether the shell's user may not start the program at `program` as
    /// they are: its manifest or installer detection asks for an
    /// administrator's full rights.
    fn program_needs_elevation(&self, program: &VolPath) -> Option<elevation::Program> {
        let volume = self.volume.as_ref()?;
        let token = self.acting_token();
        if token.elevated || token.is_legacy() {
            return None;
        }
        let bytes = volume.read(program).ok()?;
        let image = crate::kernel::pe::PeImage::parse(bytes).ok()?;
        let info = elevation::Program::of(&volume.guest_path(program), &image);
        if !elevation::needs_elevation(&info, &token) {
            return None;
        }
        // Only for the prompt: its signature, checked (#141).
        let file = volume.read(program).ok()?;
        Some(info.signed_by(&file))
    }

    /// Do `action` with an administrator's full rights: at once when the
    /// shell's user has them already (no accounts), else once the user
    /// agrees on the User Account Control screen.
    fn elevate_then(&mut self, action: Pending, app_name: &str, app_path: &str) {
        self.elevate_then_from(action, app_name, app_path, "Unknown");
    }

    /// [`Self::elevate_then`], naming who made what asks (`publisher`).
    fn elevate_then_from(&mut self, action: Pending, app_name: &str, app_path: &str, publisher: &str) {
        let token = self.acting_token();
        if token.elevated || token.is_legacy() {
            return self.perform(action, None);
        }
        let id = prompt::post_elevation(app_name, app_path, publisher, &token.user.name, token.user.admin);
        self.pending.push((id, action));
        self.commit_rename();
        self.menu = None;
        self.poll_prompts();
    }

    /// Do what was agreed to; `token`: the elevated token it runs with.
    fn perform(&mut self, action: Pending, token: Option<Token>) {
        match action {
            Pending::Launch(mut request) => {
                request.token = token;
                self.launch = Some(request);
                self.focus = Focus::Program;
            }
            Pending::Firewall => self.open_firewall_now(),
            Pending::Users => self.open_users_now(),
            Pending::Explorer(operation) => self.explorer_elevated(operation, token),
            Pending::Answer(request) => self.answer_prompt(request.id, 0),
            Pending::Updates => self.updates_approved(),
            Pending::DateTime => self.unlock_datetime(),
            Pending::Network => self.unlock_network(),
            Pending::Startup(id, on) => self.switch_startup_now(&id, on),
            Pending::EndTasks(pids, now) => {
                let token = token.unwrap_or_else(|| self.acting_token());
                self.end_processes_with(&pids, now, &token);
            }
        }
    }

    /// Answer system prompt `id` and show the next one waiting, if any.
    fn answer_prompt(&mut self, id: u64, choice: usize) {
        prompt::answer(id, choice);
        if self.dialog.is_none() {
            if let Some(next) = prompt::take_next() {
                self.show_prompt(next);
            }
        }
    }

    /// Show an elevation prompt on the User Account Control screen.
    fn show_elevation(&mut self, request: prompt::Request) {
        let admins = self
            .accounts
            .as_ref()
            .map(|store| store.load().list().iter().filter(|a| a.is_admin()).map(|a| a.name.clone()).collect())
            .unwrap_or_default();
        self.commit_rename();
        self.menu = None;
        self.drag = None;
        self.elevation = Some(elevate::Screen::new(&request, admins));
    }

    fn elevation_request(&mut self, request: elevate::Request) -> bool {
        match request {
            elevate::Request::Nothing => false,
            elevate::Request::Redraw => true,
            elevate::Request::Yes => {
                self.finish_elevation(elevation::Answer::consent());
                true
            }
            elevate::Request::No => {
                self.finish_elevation(elevation::Answer::declined());
                true
            }
            elevate::Request::Verify { name, password } => {
                // Checked here, against the account store: the asker gets
                // only the administrator's name, after this.
                let accounts = self.accounts.as_ref().map(|store| store.load());
                let right = accounts.as_ref().and_then(|a| a.verify(&name, &password)).is_some_and(|account| account.is_admin());
                if right {
                    self.finish_elevation(elevation::Answer::as_account(&name));
                } else if let Some(screen) = &mut self.elevation {
                    screen.fail("The user name or password is incorrect.");
                }
                true
            }
        }
    }

    /// The User Account Control screen was answered: the asker is told;
    /// the shell's own request goes on (or not).
    fn finish_elevation(&mut self, answer: elevation::Answer) {
        let Some(screen) = self.elevation.take() else {
            return;
        };
        prompt::answer_elevation(screen.id, &answer);
        if let Some(at) = self.pending.iter().position(|(id, _)| *id == screen.id) {
            let (_, action) = self.pending.remove(at);
            let answer = prompt::take_elevation(screen.id).unwrap_or_else(elevation::Answer::declined);
            let accounts = self.accounts.as_ref().map(|store| store.load()).unwrap_or_else(|| Accounts::new([0; 3]));
            match elevation::elevated_token(&self.acting_token(), &answer, &accounts) {
                Ok(token) => self.perform(action, Some(token)),
                // Not agreed to: the question is asked again (Keep
                // blocking needs no administrator).
                Err(_) => {
                    if action == Pending::Updates {
                        self.updates.declined();
                        self.refresh_updates_page();
                    }
                    if let Pending::Answer(request) = action {
                        if self.dialog.is_none() {
                            self.show_prompt(request);
                        } else {
                            prompt::answer(request.id, 1);
                        }
                    }
                }
            }
        }
        self.poll_prompts();
    }

    // ── File system views ────────────────────────────────────────────────

    fn desktop_dir(&self) -> Option<VolPath> {
        let volume = self.volume.as_ref()?;
        let dir = self.places.desktop.clone();
        (volume.writable() && volume.is_dir(&dir)).then_some(dir)
    }

    /// Reload the desktop and the folder window from the volume.
    pub fn refresh(&mut self) {
        self.icon_cache.borrow_mut().clear();
        self.search_index.borrow_mut().take();
        let mut icons = Vec::new();
        if self.volume.is_some() {
            icons.push(DesktopIcon {
                label: "My Computer".into(),
                target: Target::Computer,
                is_dir: true,
            });
        }
        let common = self.places.common_desktop.clone().filter(|_| self.volume.as_ref().is_some_and(Volume::writable));
        let dirs: Vec<VolPath> = self.desktop_dir().into_iter().chain(common).collect();
        // A name on both the user's and the public desktop shows once, the
        // user's, as Explorer merges the two.
        let mut shown: Vec<String> = Vec::new();
        for (volume, dir) in dirs.iter().filter_map(|d| Some((self.volume.as_ref()?, d.clone()))) {
            for entry in volume.list(&dir).unwrap_or_default() {
                if shown.iter().any(|n| n.eq_ignore_ascii_case(&entry.name)) {
                    continue;
                }
                shown.push(entry.name.clone());
                let label = if extension(&entry.name) == "LNK" {
                    stem(&entry.name).to_string()
                } else {
                    entry.name.clone()
                };
                icons.push(DesktopIcon {
                    label,
                    target: Target::Path(join(&dir, &entry.name)),
                    is_dir: entry.is_dir,
                });
            }
        }
        for (name, path) in &self.programs {
            icons.push(DesktopIcon {
                label: name.clone(),
                target: Target::Path(path.clone()),
                is_dir: false,
            });
        }
        let selected = self
            .desktop_selected
            .and_then(|i| self.icons.get(i))
            .map(|icon| icon.target.clone());
        let marked: Vec<Target> = self.desktop_marked.iter().filter_map(|&i| self.icons.get(i)).map(|icon| icon.target.clone()).collect();
        self.icons = icons;
        self.desktop_selected =
            selected.and_then(|target| self.icons.iter().position(|icon| icon.target == target));
        self.desktop_marked = marked.iter().filter_map(|target| self.icons.iter().position(|icon| icon.target == *target)).collect();
        if let (Some(volume), Some(explorer)) = (&self.volume, &mut self.explorer) {
            let selected = explorer
                .selected
                .and_then(|i| explorer.entries.get(i))
                .map(|e| e.name.clone());
            let marked: Vec<String> = explorer.marked.iter().filter_map(|&i| explorer.entries.get(i)).map(|e| e.name.clone()).collect();
            explorer.entries = match &explorer.zip {
                Some(zip) => zip_entries(&zip.listing, &explorer.path[zip.depth..]),
                None => recycle::shown(&explorer.path, volume.list(&explorer.path).unwrap_or_default()),
            };
            explorer.selected =
                selected.and_then(|name| explorer.entries.iter().position(|e| e.name == name));
            explorer.marked = marked.iter().filter_map(|name| explorer.entries.iter().position(|e| e.name == *name)).collect();
            explorer.scroll = explorer
                .scroll
                .min(explorer.entries.len().saturating_sub(1));
        }
    }

    fn icon_for(&self, path: &[String], is_dir: bool, size: i32, depth: usize) -> (Bitmap, bool) {
        if is_dir {
            return (icons::builtin(Builtin::Folder), false);
        }
        let name = path.last().map(String::as_str).unwrap_or("");
        let builtin = |icon| (icons::builtin(icon), false);
        match extension(name).as_str() {
            "EXE" => {
                let key = format!("{}:{size}", path_text(path).to_ascii_lowercase());
                let cached = self.icon_cache.borrow().get(&key).cloned();
                let icon = cached.unwrap_or_else(|| {
                    let icon = self
                        .volume
                        .as_ref()
                        .and_then(|v| v.read(path).ok())
                        .and_then(|b| icons::from_pe(&b, size));
                    self.icon_cache.borrow_mut().insert(key, icon.clone());
                    icon
                });
                (
                    icon.unwrap_or_else(|| icons::builtin(Builtin::Program)),
                    false,
                )
            }
            "LNK" if depth < 4 => match self.link_icon(path, size) {
                Some(icon) => (icon, true),
                None => match self.resolve_link(path) {
                    Some((target, _)) => {
                        let dir = self.volume.as_ref().is_some_and(|v| v.is_dir(&target));
                        (self.icon_for(&target, dir, size, depth + 1).0, true)
                    }
                    None => builtin(Builtin::Document),
                },
            },
            "TXT" | "INI" | "INF" | "LOG" | "BAT" => builtin(Builtin::TextDocument),
            "BMP" => builtin(Builtin::Picture),
            "COM" | "PIF" => builtin(Builtin::Program),
            _ => builtin(Builtin::Document),
        }
    }

    /// Target and arguments of a shortcut file.
    fn resolve_link(&self, path: &[String]) -> Option<(VolPath, String)> {
        let link = lnk::read(&self.volume.as_ref()?.read(path).ok()?)?;
        let target = if link.target.contains(':') || link.target.starts_with('\\') {
            parse_path(&link.target)
        } else {
            let mut base = path[..path.len().saturating_sub(1)].to_vec();
            base.extend(parse_path(&format!("\\{}", link.target)));
            parse_path(&path_text(&base))
        };
        Some((target, link.arguments))
    }

    /// The icon a shortcut names (its `IconLocation`: a program or DLL and
    /// an index), when it names one that is there.
    fn link_icon(&self, path: &[String], size: i32) -> Option<Bitmap> {
        let volume = self.volume.as_ref()?;
        let link = lnk::read(&volume.read(path).ok()?)?;
        if link.icon_location.is_empty() {
            return None;
        }
        let file = parse_path(&link.icon_location);
        let key = format!("{}:{size}:{}", path_text(&file).to_ascii_lowercase(), link.icon_index);
        let cached = self.icon_cache.borrow().get(&key).cloned();
        cached.unwrap_or_else(|| {
            let icon = volume.read(&file).ok().and_then(|bytes| icons::from_pe_at(&bytes, size, link.icon_index));
            self.icon_cache.borrow_mut().insert(key, icon.clone());
            icon
        })
    }

    // ── Opening things ───────────────────────────────────────────────────

    fn message(&mut self, title: &str, text: &str) {
        self.dialog = Some(self.make_dialog(title, text, DialogKind::Message));
    }

    fn make_dialog(&self, title: &str, text: &str, kind: DialogKind) -> Dialog {
        let width = if let DialogKind::Conflict(ask) = &kind {
            ask.width()
        } else if matches!(kind, DialogKind::Prompt(_) | DialogKind::Extract { .. } | DialogKind::SaveAs { .. } | DialogKind::Overwrite | DialogKind::Hung(_) | DialogKind::Stopped | DialogKind::ChooseUrl(_)) {
            440
        } else if glyphs::width(text) > 600 {
            420
        } else {
            340
        };
        let lines = wrap(text, width - 40);
        let extra = match &kind {
            DialogKind::Run(_) | DialogKind::Extract { .. } | DialogKind::SaveAs { .. } => 34,
            DialogKind::ChooseUrl(chooser) => chooser.extra_height(),
            DialogKind::Conflict(ask) => ask.extra_height(),
            _ => 0,
        };
        let height = 3 + CAPTION + 16 + lines.len() as i32 * 15 + extra + 14 + 23 + 12 + 3;
        let x = (self.screen.0 - width) / 2;
        let y = ((self.screen.1 - TASKBAR_HEIGHT - height) / 2).max(0);
        Dialog {
            title: title.into(),
            lines,
            kind,
            rect: Rect::sized(x, y, width, height),
        }
    }

    fn explore(&mut self, path: VolPath) {
        let path = Volume::normalize(path);
        if self.denied(&path, FileOp::List) {
            return;
        }
        let Some(volume) = &self.volume else {
            return;
        };
        let entries = match volume.list(&path) {
            Ok(entries) => recycle::shown(&path, entries),
            Err(error) => return self.message("Explorer", &error),
        };
        let restore = self.explorer.as_ref().and_then(|e| e.restore);
        let rect = self.explorer.as_ref().map(|e| e.rect).unwrap_or_else(|| {
            let (w, h) = (
                560.min(self.screen.0),
                380.min(self.screen.1 - TASKBAR_HEIGHT),
            );
            Rect::sized(
                ((self.screen.0 - w) / 2).min(140).max(0),
                40.min((self.screen.1 - TASKBAR_HEIGHT - h).max(0)),
                w,
                h,
            )
        });
        self.explorer = Some(Explorer {
            rect,
            path,
            entries,
            selected: None,
            marked: Vec::new(),
            scroll: 0,
            minimized: false,
            restore,
            zip: None,
        });
        self.focus_explorer();
    }

    /// What a program asked the shell to show (`win32::explorer`): a
    /// folder in the folder window, its items selected (`ShellExecute` of
    /// a folder, `SHOpenFolderAndSelectItems`), a Settings page
    /// (`ms-settings:`) or a picture in the viewer. Returns whether the
    /// screen changed.
    pub fn show_requested(&mut self, request: crate::win32::explorer::Request) -> bool {
        use crate::win32::explorer::Request;
        match request {
            Request::Folder { path, select } => {
                let Some(volume) = &self.volume else { return false };
                let path = volume.canonical(&volume::from_guest(&path));
                if !path.is_empty() && !volume.is_dir(&path) {
                    return false;
                }
                self.explore(path.clone());
                let Some(explorer) = self.explorer.as_mut().filter(|e| e.path == path) else { return true };
                let marked: Vec<usize> = select.iter().filter_map(|name| explorer.entries.iter().position(|e| e.name.eq_ignore_ascii_case(name))).collect();
                explorer.selected = marked.first().copied();
                explorer.marked = if marked.len() > 1 { marked } else { Vec::new() };
                self.ensure_visible();
                true
            }
            // A program's ShellExecute of a link no program is chosen
            // for: which registered one opens it (#593).
            Request::OpenUrl(url) => {
                self.open_url(&url, false);
                true
            }
            // A program's ShellExecute of a picture no program that is
            // there opens: the viewer (#1031), as a double click on it.
            Request::Picture(path) => {
                let Some(volume) = &self.volume else { return false };
                let path = volume.canonical(&volume::from_guest(&path));
                if !volume.exists(&path) || volume.is_dir(&path) || !self.viewer_opens(&path) {
                    return false;
                }
                self.open_picture(path);
                true
            }
            Request::Settings(page) => {
                let (section, defaults) = settings::section_of_page(&page);
                match section {
                    Some(section) => self.open_settings(section),
                    None => self.open_settings_home(),
                }
                if page.eq_ignore_ascii_case("startupapps") {
                    if let Some(page) = self.apps_page() {
                        page.tab = apps::Tab::Startup;
                    }
                }
                if defaults {
                    // On the web browser: what a browser sends the user
                    // there for.
                    if let Some(page) = self.apps_page() {
                        page.show_kind(apps::WEB_BROWSER);
                    }
                }
                true
            }
        }
    }

    /// Show a folder inside a ZIP file (`inner`: its path in the archive)
    /// in the folder window.
    fn explore_zip(&mut self, zip: VolPath, inner: VolPath) {
        if self.denied(&zip, FileOp::Read) {
            return;
        }
        let Some(volume) = self.volume.clone() else {
            return;
        };
        // The same archive as shown: its listing is kept.
        let kept = self.explorer.as_ref().and_then(|e| {
            let view = e.zip.as_ref()?;
            (e.path.len() >= view.depth && e.path[..view.depth] == zip[..]).then(|| view.listing.clone())
        });
        let listing = match kept {
            Some(listing) => listing,
            None => match archive::open(&volume, &zip) {
                Ok(opened) => std::rc::Rc::new(opened.listing),
                Err(why) => {
                    let name = zip.last().cloned().unwrap_or_default();
                    return self.message("Compressed (zipped) Folders", &format!("Windows cannot open the folder.\n\nThe Compressed (zipped) Folder '{name}' is invalid.\n\n{why}"));
                }
            },
        };
        if !listing.is_dir(&inner) {
            return;
        }
        let depth = zip.len();
        let mut path = zip;
        path.extend(inner.iter().cloned());
        self.explore(Vec::new());
        if let Some(explorer) = self.explorer.as_mut() {
            explorer.entries = zip_entries(&listing, &inner);
            explorer.path = path;
            explorer.zip = Some(ZipView { depth, listing });
        }
    }

    /// The ZIP file the folder window is inside (its path, and the path
    /// inside it).
    fn zip_view(&self) -> Option<(VolPath, VolPath)> {
        let e = self.explorer.as_ref()?;
        let view = e.zip.as_ref()?;
        Some((e.path[..view.depth].to_vec(), e.path[view.depth..].to_vec()))
    }

    /// Whether files can be made or changed in a place (not inside a ZIP
    /// file, which is shown read-only).
    fn place_writable(&self, place: Place) -> bool {
        self.writable() && !(place == Place::Explorer && self.zip_view().is_some())
    }

    fn open_path(&mut self, path: VolPath, depth: usize) {
        let path = Volume::normalize(path);
        if self.denied(&path, FileOp::Read) {
            return;
        }
        let Some(volume) = self.volume.clone() else {
            return;
        };
        let name = path.last().cloned().unwrap_or_default();
        let Some(entry) = volume.entry(&path) else {
            return self.message(
                &name,
                &format!("Cannot find the file '{}' (or one of its components). Make sure the path and filename are correct.", volume.guest_path(&path)),
            );
        };
        if entry.is_dir {
            return self.explore(path);
        }
        match extension(&name).as_str() {
            "LNK" if depth < 4 => match self.resolve_link(&path) {
                Some((target, arguments)) if extension(target.last().map(String::as_str).unwrap_or("")) == "EXE" => {
                    self.start_program(target, arguments)
                }
                Some((target, _)) => self.open_path(target, depth + 1),
                None => self.message("Problem with Shortcut", &format!("The shortcut '{}' is damaged.", stem(&name))),
            },
            "EXE" => self.start_program(path, String::new()),
            // A batch file runs in the command prompt.
            "BAT" | "CMD" => {
                let arguments = format!("/c \"{}\"", volume.guest_path(&path));
                self.start_program(terminal_path(), arguments)
            }
            // A ZIP file opens as a folder.
            "ZIP" => self.explore_zip(path, Vec::new()),
            // A Windows Installer package: msiexec installs it.
            "MSI" => {
                let document = volume.guest_path(&path);
                self.start_program(parse_path("\\WINDOWS\\SYSTEM\\msiexec.exe"), format!("/i \"{document}\""));
            }
            "COM" | "PIF" => self.message(&name, &format!("{name} is an MS-DOS program; this VM runs 32-bit Windows programs.")),
            // A picture nothing else opens: the shell's viewer (#616).
            _ if self.viewer_opens(&path) => self.open_picture(path),
            // The user's associations (the registry, WIN.INI).
            _ if self.association(&path).is_some() => {
                let (program, arguments) = self.association(&path).expect("there");
                self.start_program(program, arguments);
            }
            ext => match setup::association(&volume, ext) {
                Some(program) => {
                    let document = volume.guest_path(&path);
                    self.start_program(program, document);
                }
                None => self.message(
                    "Open With",
                    &format!("There is no program associated with '{name}'. Associate a program with .{} files in WIN.INI [Extensions].", ext.to_ascii_lowercase()),
                ),
            },
        }
    }

    fn start_program(&mut self, program: VolPath, arguments: String) {
        let name = program.last().cloned().unwrap_or_default();
        if !self.volume.as_ref().is_some_and(|v| v.exists(&program)) {
            return self.message(
                &name,
                &format!("Cannot find the program '{}'.", path_text(&program)),
            );
        }
        let request = LaunchRequest {
            name: name.clone(),
            path: path_text(&program),
            arguments,
            token: None,
        };
        // A program that needs an administrator's rights (its manifest, or
        // it looks like an installer) is asked about first.
        if let Some(info) = self.program_needs_elevation(&program) {
            let guest = self.volume.as_ref().map(|v| v.guest_path(&program)).unwrap_or_default();
            return self.elevate_then_from(Pending::Launch(request), &info.display_name(), &guest, &info.publisher());
        }
        self.launch = Some(request);
        self.focus = Focus::Program;
    }

    /// "Run as administrator": the program (or the one a shortcut starts)
    /// with an administrator's full rights, the user asked first.
    fn run_as_admin(&mut self, path: VolPath) {
        let Some(volume) = self.volume.clone() else {
            return;
        };
        let name = path.last().cloned().unwrap_or_default();
        let (program, arguments) = if extension(&name) == "LNK" {
            match self.resolve_link(&path) {
                Some(target) => target,
                None => return self.message("Problem with Shortcut", &format!("The shortcut '{}' is damaged.", stem(&name))),
            }
        } else {
            (path, String::new())
        };
        let file = program.last().cloned().unwrap_or_default();
        if extension(&file) != "EXE" || !volume.exists(&program) {
            return self.message(&file, &format!("Cannot find the program '{}'.", path_text(&program)));
        }
        self.start_program_maybe_elevated(program, arguments, true);
    }

    /// The Run dialog: a program, folder, document or URL, with arguments,
    /// as Windows' Run finds it (#581): `%NAME%`s expanded from the user's
    /// environment; a bare name in the Windows folders, drive C:'s root
    /// and PATH, then under `App Paths` (`firefox`, `vlc`); a URL in the
    /// program of its scheme. What opened is remembered (RunMRU). `admin`
    /// (Ctrl+Shift+Enter): a program starts as administrator.
    fn run_command(&mut self, typed: &str, admin: bool) {
        let typed = typed.trim();
        if typed.is_empty() || self.volume.is_none() {
            return;
        }
        let hkcu = self.user_hkcu();
        let text = self.expand_user_vars(typed);
        let (first, _) = run::split(&text);
        if first.is_empty() {
            return;
        }
        // A URL opens in the program its scheme is associated with (the
        // default browser for http and https), as ShellExecute opens it.
        if crate::win32::assoc::url_scheme(first).is_some() {
            if self.url_handler(first).is_some() || url_chooser::Chooser::new(&hkcu, first, admin).is_some() {
                run::remember(&hkcu, typed);
            }
            return self.open_url(first, admin);
        }
        let Some((path, arguments)) = self.locate_run(&text) else {
            return self.message(first, &format!("Cannot find the file '{first}' (or one of its components). Make sure the path and filename are correct."));
        };
        run::remember(&hkcu, typed);
        let is_dir = self.volume.as_ref().is_some_and(|v| v.entry(&path).is_some_and(|e| e.is_dir));
        if extension(path.last().map(String::as_str).unwrap_or("")) == "EXE" {
            self.start_program_maybe_elevated(path, arguments, admin);
        } else if admin && !is_dir && self.association(&path).is_some() {
            let (program, arguments) = self.association(&path).expect("there");
            self.start_program_maybe_elevated(program, arguments, true);
        } else {
            self.open_path(path, 0);
        }
    }

    /// Open URL `url` in the program its protocol is associated with;
    /// with none chosen but some registered, ask which ("How do you want
    /// to open this?", #593); with none at all, say so. `admin`: started
    /// as administrator.
    fn open_url(&mut self, url: &str, admin: bool) {
        if let Some((program, arguments)) = self.url_handler(url) {
            return self.start_program_maybe_elevated(program, arguments, admin);
        }
        match url_chooser::Chooser::new(&self.user_hkcu(), url, admin) {
            Some(chooser) => {
                let text = chooser.text();
                self.commit_rename();
                self.menu = None;
                self.dialog = Some(self.make_dialog("Open with", &text, DialogKind::ChooseUrl(chooser)));
            }
            None => self.message(url, &format!("There is no program associated with '{url}'. Install a program that opens it, or choose one in Settings, Default apps.")),
        }
    }

    /// The URL chooser's OK: the program chosen opens the link (and with
    /// "Always use this app", is the protocol's default from now on).
    fn open_chosen_url(&mut self, chooser: &url_chooser::Chooser) {
        let Some((program, arguments)) = chooser.choose(&self.user_hkcu()) else { return };
        match self.program_on_drive(&program) {
            Some(path) => self.start_program_maybe_elevated(path, arguments, chooser.admin),
            None => self.message(&chooser.url, &format!("Cannot find the program '{program}'.")),
        }
    }

    /// `%NAME%`s in `text` replaced from the environment the user's
    /// programs get (`%USERPROFILE%`, `%windir%`, `%ProgramFiles%`).
    fn expand_user_vars(&self, text: &str) -> String {
        let vars = crate::win32::env::for_user(&self.user.clone().unwrap_or_else(Token::legacy));
        crate::win32::env::expand_with(text, |name| vars.iter().find(|(k, _)| k.eq_ignore_ascii_case(name)).map(|(_, v)| v.clone()))
    }

    /// What a command typed in Run (its variables expanded) opens, and its
    /// arguments: an unquoted path with spaces that exists in full; a
    /// path; a bare name found as `assoc::find_program` finds it (the
    /// Windows folders, drive C:'s root, PATH, then App Paths); else a
    /// folder of that name. None: nothing is there.
    fn locate_run(&self, text: &str) -> Option<(VolPath, String)> {
        let volume = self.volume.as_ref()?;
        let whole = text.trim();
        let (first, rest) = run::split(whole);
        if !whole.starts_with('"') && whole.contains(' ') && volume.exists(&parse_path(whole)) {
            return Some((volume.canonical(&parse_path(whole)), String::new()));
        }
        if first.contains(['\\', ':', '/']) || first == "." || first == ".." {
            let path = parse_path(first);
            return volume.exists(&path).then(|| (volume.canonical(&path), rest.to_string()));
        }
        let hkcu = self.user_hkcu();
        let vars = crate::win32::env::for_user(&self.user.clone().unwrap_or_else(Token::legacy));
        let var = |name: &str| vars.iter().find(|(k, _)| k.eq_ignore_ascii_case(name)).map(|(_, v)| v.clone());
        let dirs = run::search_dirs(&var("PATH").unwrap_or_default(), &hkcu);
        let extensions = crate::win32::assoc::path_extensions(&var("PATHEXT").unwrap_or_else(|| ".COM;.EXE;.BAT;.CMD".into()));
        let is_file = |guest: &str| volume.entry(&parse_path(guest)).is_some_and(|e| !e.is_dir);
        if let Some(program) = crate::win32::assoc::find_program(first, &dirs, &extensions, &hkcu, &is_file) {
            return Some((volume.canonical(&parse_path(&program.program)), rest.to_string()));
        }
        // A folder by its name (drive C:'s, the shell's current folder).
        let path = parse_path(first);
        volume.entry(&path).is_some_and(|e| e.is_dir).then(|| (volume.canonical(&path), rest.to_string()))
    }

    /// Whether Run would open `typed`: for the Menu button's search,
    /// which offers to run what it does.
    fn runnable(&self, typed: &str) -> bool {
        let text = self.expand_user_vars(typed.trim());
        let (first, _) = run::split(&text);
        if first.is_empty() {
            return false;
        }
        if crate::win32::assoc::url_scheme(first).is_some() {
            return self.url_handler(first).is_some() || url_chooser::Chooser::new(&self.user_hkcu(), first, false).is_some();
        }
        self.locate_run(&text).is_some()
    }

    /// Start `program` with `arguments`; with `admin`, as administrator
    /// (the user asked first), as Ctrl+Shift+Enter does.
    fn start_program_maybe_elevated(&mut self, program: VolPath, arguments: String, admin: bool) {
        if !admin {
            return self.start_program(program, arguments);
        }
        let Some(volume) = self.volume.clone() else {
            return;
        };
        let name = program.last().cloned().unwrap_or_default();
        if !volume.exists(&program) {
            return self.message(&name, &format!("Cannot find the program '{}'.", path_text(&program)));
        }
        let guest = volume.guest_path(&program);
        let shown = volume
            .read(&program)
            .ok()
            .and_then(|bytes| crate::kernel::pe::PeImage::parse(bytes).ok())
            .map(|image| elevation::Program::of(&guest, &image).display_name())
            .unwrap_or_else(|| name.clone());
        let request = LaunchRequest { name, path: path_text(&program), arguments, token: None };
        self.elevate_then(Pending::Launch(request), &shown, &guest);
    }

    // ── Selection and commands ───────────────────────────────────────────

    fn place_dir(&self, place: Place) -> Option<VolPath> {
        match place {
            Place::Desktop => self.desktop_dir(),
            Place::Explorer => self.explorer.as_ref().map(|e| e.path.clone()),
        }
    }

    fn selection(&self, place: Place) -> Option<Target> {
        match place {
            Place::Desktop => self
                .desktop_selected
                .and_then(|i| self.icons.get(i))
                .map(|icon| icon.target.clone()),
            Place::Explorer => {
                let explorer = self.explorer.as_ref()?;
                let entry = explorer.entries.get(explorer.selected?)?;
                Some(Target::Path(join(&explorer.path, &entry.name)))
            }
        }
    }

    fn selected_path(&self, place: Place) -> Option<VolPath> {
        match self.selection(place)? {
            Target::Path(path) => Some(path),
            Target::Computer => None,
        }
    }

    /// Every selected item's index (one, or several picked with Ctrl and
    /// Shift), in order.
    fn selected_indices(&self, place: Place) -> Vec<usize> {
        let (selected, marked) = match place {
            Place::Desktop => (self.desktop_selected, &self.desktop_marked),
            Place::Explorer => match &self.explorer {
                Some(e) => (e.selected, &e.marked),
                None => return Vec::new(),
            },
        };
        if marked.is_empty() {
            return selected.into_iter().collect();
        }
        let mut all = marked.clone();
        all.sort_unstable();
        all.dedup();
        all
    }

    /// The paths of everything selected (My Computer left out).
    fn selected_paths(&self, place: Place) -> Vec<VolPath> {
        self.selected_indices(place)
            .into_iter()
            .filter_map(|i| match place {
                Place::Desktop => match &self.icons.get(i)?.target {
                    Target::Path(path) => Some(path.clone()),
                    Target::Computer => None,
                },
                Place::Explorer => {
                    let e = self.explorer.as_ref()?;
                    Some(join(&e.path, &e.entries.get(i)?.name))
                }
            })
            .collect()
    }

    /// A click on an item, with the modifier keys held: Ctrl adds or
    /// takes it away, Shift takes the run from the last one, a plain click
    /// selects only it. A right-click on a selected item keeps the
    /// selection.
    fn click_select(&mut self, place: Place, hit: Option<usize>, button: Button) {
        let current = self.selected_indices(place);
        let (ctrl, shift) = (self.mods.ctrl, self.mods.shift);
        let (selected, marked) = match place {
            Place::Desktop => (&mut self.desktop_selected, &mut self.desktop_marked),
            Place::Explorer => match self.explorer.as_mut() {
                Some(e) => (&mut e.selected, &mut e.marked),
                None => return,
            },
        };
        match hit {
            Some(index) if button == Button::Right && current.contains(&index) => *selected = Some(index),
            Some(index) if ctrl => {
                let mut set = current;
                if let Some(at) = set.iter().position(|&i| i == index) {
                    set.remove(at);
                    *selected = set.last().copied();
                } else {
                    set.push(index);
                    *selected = Some(index);
                }
                *marked = if set.len() > 1 { set } else { Vec::new() };
            }
            Some(index) if shift && selected.is_some() => {
                let anchor = selected.expect("checked");
                let (low, high) = (anchor.min(index), anchor.max(index));
                *marked = if high > low { (low..=high).collect() } else { Vec::new() };
                *selected = Some(index);
            }
            _ => {
                marked.clear();
                *selected = hit;
            }
        }
    }

    /// Select everything in a place (Ctrl+A).
    fn select_all(&mut self, place: Place) {
        let count = match place {
            Place::Desktop => self.icons.len(),
            Place::Explorer => self.explorer.as_ref().map_or(0, |e| e.entries.len()),
        };
        let all: Vec<usize> = if count > 1 { (0..count).collect() } else { Vec::new() };
        match place {
            Place::Desktop => {
                self.desktop_marked = all;
                self.desktop_selected = self.desktop_selected.or((count > 0).then_some(0));
            }
            Place::Explorer => {
                if let Some(e) = self.explorer.as_mut() {
                    e.marked = all;
                    e.selected = e.selected.or((count > 0).then_some(0));
                }
            }
        }
    }

    fn writable(&self) -> bool {
        self.volume.as_ref().is_some_and(Volume::writable)
    }

    fn select_name(&mut self, place: Place, name: &str) -> Option<usize> {
        match place {
            Place::Desktop => {
                let index = self.icons.iter().position(|icon| matches!(&icon.target, Target::Path(p) if p.last().is_some_and(|n| n == name)))?;
                self.desktop_selected = Some(index);
                self.desktop_marked.clear();
                Some(index)
            }
            Place::Explorer => {
                let explorer = self.explorer.as_mut()?;
                let index = explorer.entries.iter().position(|e| e.name == name)?;
                explorer.selected = Some(index);
                explorer.marked.clear();
                Some(index)
            }
        }
    }

    fn create(&mut self, place: Place, folder: bool) {
        let (Some(volume), Some(dir)) = (self.volume.clone(), self.place_dir(place)) else {
            return;
        };
        let name = if folder {
            volume.unique_name(&dir, "New Folder", "")
        } else {
            volume.unique_name(&dir, "New Text Document", "txt")
        };
        let op = if folder { FileOp::CreateFolder } else { FileOp::Write };
        if self.denied_elevating(&join(&dir, &name), op, Elevated::Create { place, folder }) {
            return;
        }
        let result = if folder {
            volume.create_dir(&join(&dir, &name))
        } else {
            volume.write(&join(&dir, &name), b"")
        };
        if let Err(error) = result {
            return self.message(
                "Error Creating File",
                &format!("Unable to create '{name}': {error}"),
            );
        }
        self.refresh();
        if self.select_name(place, &name).is_some() {
            self.ensure_visible();
            // Renaming it goes on with the user's own rights: an elevated
            // folder keeps its name.
            if self.acting.is_none() {
                self.begin_rename(place);
            }
        }
    }

    fn begin_rename(&mut self, place: Place) {
        if !self.place_writable(place) {
            return;
        }
        let Some(path) = self.selected_path(place) else {
            return;
        };
        let index = match place {
            Place::Desktop => self.desktop_selected,
            Place::Explorer => self.explorer.as_ref().and_then(|e| e.selected),
        };
        let Some(index) = index else {
            return;
        };
        let name = path.last().cloned().unwrap_or_default();
        let shown = if place == Place::Desktop && extension(&name) == "LNK" {
            stem(&name).to_string()
        } else {
            name
        };
        self.rename = Some(Rename {
            place,
            index,
            path,
            edit: Edit::new(&shown, true),
        });
    }

    fn commit_rename(&mut self) {
        let Some(rename) = self.rename.take() else {
            return;
        };
        let Some(volume) = self.volume.clone() else {
            return;
        };
        let old = rename.path.last().cloned().unwrap_or_default();
        let mut new = rename.edit.text.trim().to_string();
        if rename.place == Place::Desktop && extension(&old) == "LNK" {
            new.push_str(".lnk");
        }
        if new == old {
            return;
        }
        let mut target = rename.path.clone();
        if let Some(last) = target.last_mut() {
            *last = new.clone();
        }
        if self.denied(&rename.path, FileOp::Delete) || self.denied(&target, FileOp::Write) {
            return;
        }
        match volume.rename(&rename.path, &new) {
            Ok(target) => {
                self.refresh();
                if let Some(name) = target.last() {
                    self.select_name(rename.place, name);
                }
            }
            Err(error) => self.message("Error Renaming File", &error),
        }
    }

    /// Delete what the user agreed to: to the Recycle Bin when it can go
    /// there (#586), else for good.
    fn delete_confirmed(&mut self, path: VolPath) {
        if self.denied_elevating(&path, FileOp::Delete, Elevated::Delete(path.clone())) {
            return;
        }
        if self.goes_to_bin(&path) {
            match self.recycle(&path) {
                Ok(key) => self.bin.last.push(key),
                Err(error) => {
                    let name = path.last().cloned().unwrap_or_default();
                    self.message("Error Deleting File", &format!("Cannot move {name} to the Recycle Bin: {error}"));
                }
            }
            return self.refresh();
        }
        self.delete_forever(path);
    }

    /// Delete for good (Shift+Delete; another drive).
    fn delete_forever(&mut self, path: VolPath) {
        if self.denied_elevating(&path, FileOp::Delete, Elevated::DeleteForever(path.clone())) {
            return;
        }
        if let Some(volume) = self.volume.clone() {
            if let Err(error) = volume.delete(&path) {
                self.message(
                    "Error Deleting File",
                    &format!(
                        "Cannot delete {}: {error}",
                        path.last().cloned().unwrap_or_default()
                    ),
                );
            }
        }
        self.refresh();
    }

    /// Delete the selection, asked first: to the Recycle Bin (#586), or
    /// for good (`forever`: Shift+Delete, or what cannot go to the bin:
    /// another drive).
    fn ask_delete(&mut self, place: Place, forever: bool) {
        if !self.writable() {
            return;
        }
        let paths = self.selected_paths(place);
        let Some(first) = paths.first().cloned() else { return };
        let to_bin = !forever && paths.iter().all(|p| self.goes_to_bin(p));
        if paths.len() > 1 {
            let n = paths.len();
            let (title, text) = if to_bin {
                ("Delete Multiple Items", format!("Are you sure you want to move these {n} items to the Recycle Bin?"))
            } else {
                ("Confirm Multiple File Delete", format!("Are you sure you want to permanently delete these {n} items?"))
            };
            let confirmed = if to_bin { Confirmed::DeleteAll(paths) } else { Confirmed::DeleteForever(paths) };
            self.dialog = Some(self.make_dialog(title, &text, DialogKind::Confirm(confirmed)));
            return;
        }
        self.ask_delete_file(first, forever);
    }

    /// Ask before deleting `first` (to the Recycle Bin unless `forever`
    /// or it cannot go there), as the folder window asks.
    fn ask_delete_file(&mut self, first: VolPath, forever: bool) {
        if !self.writable() {
            return;
        }
        let to_bin = !forever && self.goes_to_bin(&first);
        let name = first.last().cloned().unwrap_or_default();
        let folder = self.volume.as_ref().is_some_and(|v| v.is_dir(&first));
        let (title, text) = match (folder, to_bin) {
            (true, true) => ("Delete Folder", format!("Are you sure you want to move the folder '{name}' and all its contents to the Recycle Bin?")),
            (false, true) => ("Delete File", format!("Are you sure you want to move '{name}' to the Recycle Bin?")),
            (true, false) => ("Confirm Folder Delete", format!("Are you sure you want to permanently delete the folder '{name}' and all its contents?")),
            (false, false) => ("Confirm File Delete", format!("Are you sure you want to permanently delete '{name}'?")),
        };
        let confirmed = if to_bin { Confirmed::Delete(first) } else { Confirmed::DeleteForever(vec![first]) };
        self.dialog = Some(self.make_dialog(title, &text, DialogKind::Confirm(confirmed)));
    }

    /// Paste: the shell's own Cut or Copy while the clipboard still holds
    /// it (items of a ZIP file extracted), else the files a program put on
    /// the clipboard (#518).
    fn paste(&mut self, place: Place) {
        if !self.place_writable(place) {
            return;
        }
        let Some(dir) = self.place_dir(place) else {
            return;
        };
        if !self.clip_is_ours() {
            return self.paste_files(dir);
        }
        // Copied from inside a ZIP file: extracted here.
        if let Some(Clip { paths, zip: Some(zip), .. }) = &self.clip {
            let (zip, paths) = (zip.clone(), paths.clone());
            return self.extract_items(zip, &paths, dir);
        }
        let Some(clip) = &self.clip else {
            return;
        };
        // Moved: the clipboard no longer offers them (as Explorer), once
        // they all went.
        let done = if clip.cut { conflict::Done::EmptyClipboard } else { conflict::Done::Nothing };
        let sources = clip.paths.iter().cloned().map(dragfiles::Incoming::Path).collect();
        self.transfer(dragfiles::Transfer { sources, cut: clip.cut, dir, done, drop: None });
    }

    fn properties(&mut self, place: Place) {
        let Some(volume) = self.volume.clone() else {
            return;
        };
        match self.selection(place) {
            Some(Target::Computer) | None if place == Place::Desktop => {
                let text = format!(
                    "Drive C: {}\nFolders: \\WINDOWS, \\My Documents",
                    volume.label()
                );
                self.message("My Computer", &text);
            }
            Some(Target::Path(path)) => {
                let Some(entry) = volume.entry(&path) else {
                    return;
                };
                let location = volume.guest_path(&path[..path.len() - 1]);
                let mut text = format!(
                    "{}\nType: {}\nLocation: {location}",
                    entry.name,
                    type_name(&entry)
                );
                if !entry.is_dir {
                    text.push_str(&format!(
                        "\nSize: {} ({} bytes)",
                        size_text(entry.size),
                        entry.size
                    ));
                } else {
                    let count = volume.list(&path).map(|e| e.len()).unwrap_or(0);
                    text.push_str(&format!("\nContains: {count} object(s)"));
                }
                if let Some((target, arguments)) = (extension(&entry.name) == "LNK")
                    .then(|| self.resolve_link(&path))
                    .flatten()
                {
                    text.push_str(&format!(
                        "\nTarget: {} {arguments}",
                        volume.guest_path(&target)
                    ));
                }
                self.message(&format!("{} Properties", entry.name), &text);
            }
            _ => {
                let dir = self.place_dir(place).unwrap_or_default();
                let count = volume.list(&dir).map(|e| e.len()).unwrap_or(0);
                self.message(
                    "Properties",
                    &format!("{}\nContains: {count} object(s)", volume.guest_path(&dir)),
                );
            }
        }
    }

    fn execute(&mut self, command: Command, place: Place) {
        // Inside a ZIP file nothing changes: only opening, copying and
        // extracting.
        let in_zip = place == Place::Explorer && self.zip_view().is_some();
        if in_zip && matches!(command, Command::NewFolder | Command::NewTextDocument | Command::Delete | Command::Rename | Command::Cut | Command::Paste | Command::PasteShortcut | Command::Properties | Command::CompressZip) {
            return;
        }
        match command {
            Command::Field(command) => self.field_command(command),
            Command::Open(path) => self.open_path(path, 0),
            Command::Explore(path) => self.explore(path),
            Command::OpenSelection if in_zip => self.open_in_zip(),
            Command::OpenSelection => match self.selection(place) {
                Some(Target::Computer) => self.explore(self.volume.as_ref().map(Volume::computer).unwrap_or_default()),
                Some(Target::Path(path)) => self.open_path(path, 0),
                None => {}
            },
            Command::NewFolder => self.create(place, true),
            Command::NewTextDocument => self.create(place, false),
            Command::Delete => self.ask_delete(place, false),
            Command::Rename => self.begin_rename(place),
            Command::Cut | Command::Copy => {
                let paths = self.selected_paths(place);
                if !paths.is_empty() {
                    let zip = if in_zip { self.zip_view().map(|(zip, _)| zip) } else { None };
                    // On the session's clipboard too, for programs (#518).
                    self.publish_files(&paths, command == Command::Cut, zip.is_some());
                    self.clip = Some(Clip { paths, cut: command == Command::Cut, zip });
                }
            }
            Command::Paste => self.paste(place),
            Command::PasteShortcut => self.paste_shortcuts(place),
            Command::Properties => self.properties(place),
            Command::Refresh => self.refresh(),
            Command::SelectAll => self.select_all(place),
            Command::CompressZip => self.compress(self.selected_paths(place)),
            Command::ExtractAll(zip) => self.extract_dialog(zip),
            Command::ExtractHere(zip) => {
                let dest = zip[..zip.len().saturating_sub(1)].to_vec();
                self.extract(ExtractRequest { zip, pick: None, dest, after: After::Refresh });
            }
            Command::Up if in_zip => {
                if let Some((zip, mut inner)) = self.zip_view() {
                    match inner.pop() {
                        Some(child) => {
                            self.explore_zip(zip, inner);
                            self.select_name(Place::Explorer, &child);
                        }
                        None => {
                            let name = zip.last().cloned().unwrap_or_default();
                            self.explore(zip[..zip.len() - 1].to_vec());
                            self.select_name(Place::Explorer, &name);
                        }
                    }
                    self.ensure_visible();
                }
            }
            Command::Up => {
                if let Some(explorer) = &self.explorer {
                    if let Some(parent) = self.volume.as_ref().and_then(|v| v.parent(&explorer.path)) {
                        let child = self.volume.as_ref().map(|v| v.name_in_parent(&explorer.path)).unwrap_or_default();
                        self.explore(parent);
                        self.select_name(Place::Explorer, &child);
                        self.ensure_visible();
                    }
                }
            }
            Command::Close => {
                self.explorer = None;
                self.focus = Focus::Desktop;
            }
            Command::Minimize => {
                if let Some(explorer) = self.explorer.as_mut() {
                    explorer.minimized = true;
                    self.focus = Focus::Desktop;
                }
            }
            Command::Maximize => {
                let full = Rect::new(0, 0, self.screen.0, self.screen.1 - TASKBAR_HEIGHT);
                if let Some(explorer) = self.explorer.as_mut() {
                    if explorer.restore.is_none() {
                        explorer.restore = Some(explorer.rect);
                        explorer.rect = full;
                    }
                    explorer.minimized = false;
                    self.focus_explorer();
                }
                self.ensure_visible();
            }
            Command::Restore => {
                if let Some(explorer) = self.explorer.as_mut() {
                    if explorer.minimized {
                        explorer.minimized = false;
                    } else if let Some(rect) = explorer.restore.take() {
                        explorer.rect = rect;
                    }
                    self.focus_explorer();
                }
                self.ensure_visible();
            }
            Command::RunText(text) => self.run_command(&text, false),
            Command::Run => {
                let dialog = self.make_dialog(
                    "Run",
                    "Type the name of a program, folder, or document, and it will be opened for you.",
                    DialogKind::Run(run::RunBox::new(run::history(&self.user_hkcu()), run::app_names(&self.user_hkcu()))),
                );
                self.dialog = Some(dialog);
            }
            Command::Firewall => self.open_firewall(),
            Command::Users => self.open_users(),
            Command::Settings(None) => self.open_settings_home(),
            Command::Settings(Some(section)) => self.open_settings(section),
            Command::AppsTab(tab) => {
                self.open_settings(settings::Section::Apps);
                if let Some(page) = self.apps_page() {
                    page.tab = tab;
                }
            }
            Command::SetWallpaper(path) => self.set_wallpaper_picture(&path),
            Command::RunAsAdmin(path) => self.run_as_admin(path),
            Command::TaskManager => self.open_task_manager(),
            Command::OpenWith(path, prog_id) => self.open_with(path, &prog_id),
            Command::ChooseDefault(ext) => self.choose_default(&ext),
            Command::Lock => self.lock(),
            Command::LogOff => self.request_log_off(),
            Command::ShutDown => {
                // Programs still running are asked to close as it shuts
                // down (and can hold it up).
                let text = if self.running.is_empty() {
                    String::from("Are you sure you want to shut down the computer?")
                } else {
                    format!("Are you sure you want to shut down the computer? These programs will be asked to close: {}.", self.running.join(", "))
                };
                let dialog = self.make_dialog("Shut Down", &text, DialogKind::Confirm(Confirmed::ShutDown));
                self.dialog = Some(dialog);
            }
            Command::Sleep => self.sleep = true,
            Command::Restart => self.ask_restart(),
            Command::About => self.message(
                "About OTW Desktop",
                "OTW Desktop\nA Windows 95 style shell for the OTW virtual machine. Programs run on the genuine Win32 binaries; files live on drive C:.",
            ),
        }
    }

    // ── Menus ────────────────────────────────────────────────────────────

    fn folder_menu(&self, dir: &[String], depth: usize) -> Vec<Item> {
        let Some(volume) = &self.volume else {
            return Vec::new();
        };
        let mut items = Vec::new();
        for entry in volume.list(dir).unwrap_or_default() {
            let path = join(dir, &entry.name);
            if entry.is_dir {
                if depth < 4 {
                    items.push(
                        Item::submenu(&entry.name, self.folder_menu(&path, depth + 1))
                            .icon(icons::builtin(Builtin::Folder), false),
                    );
                }
                continue;
            }
            let label = if matches!(extension(&entry.name).as_str(), "LNK" | "EXE") {
                stem(&entry.name).to_string()
            } else {
                entry.name.clone()
            };
            let (icon, _) = self.icon_for(&path, false, 16, 0);
            items.push(
                Item::command(&label.replace('&', "&&"), Command::Open(path)).icon(icon, false),
            );
        }
        items
    }

    /// The Start Menu's Programs: the user's and everyone's, folders of
    /// the same name merged.
    fn programs_menu(&self) -> Vec<Item> {
        let mut items: Vec<Item> = Vec::new();
        for dir in &self.places.programs {
            for item in self.folder_menu(dir, 0) {
                let same = items.iter().position(|i| i.label.eq_ignore_ascii_case(&item.label) && matches!(i.kind, popup::Kind::Submenu(_)));
                match (same, &item.kind) {
                    (Some(index), popup::Kind::Submenu(more)) => {
                        if let popup::Kind::Submenu(list) = &mut items[index].kind {
                            list.extend(more.iter().cloned());
                        }
                    }
                    _ => items.push(item),
                }
            }
        }
        // Folders first, as each folder lists them.
        items.sort_by_key(|i| !matches!(i.kind, popup::Kind::Submenu(_)));
        items
    }

    fn start_items(&self) -> Vec<Item> {
        let mut programs = match &self.volume {
            Some(volume) if volume.writable() => self.programs_menu(),
            _ => self
                .programs
                .iter()
                .map(|(name, path)| {
                    Item::command(stem(name), Command::Open(path.clone()))
                        .icon(self.icon_for(path, false, 16, 0).0, false)
                })
                .collect(),
        };
        if self.volume.is_some() {
            programs.push(
                Item::command("Windows Explorer", Command::Explore(Vec::new()))
                    .icon(icons::builtin(Builtin::Computer), false),
            );
        }
        let documents: Vec<Item> = self
            .volume
            .as_ref()
            .and_then(|v| v.list(&self.places.documents).ok())
            .unwrap_or_default()
            .into_iter()
            .take(15)
            .map(|entry| {
                let path = join(&self.places.documents, &entry.name);
                let icon = self.icon_for(&path, entry.is_dir, 16, 0).0;
                Item::command(&entry.name.replace('&', "&&"), Command::Open(path)).icon(icon, false)
            })
            .collect();
        let mut items = vec![
            Item::submenu("&Programs", programs).icon(icons::builtin(Builtin::Folder), false),
            Item::submenu("&Documents", documents).icon(icons::builtin(Builtin::Document), false),
            Item::command("&Help", Command::About)
                .icon(icons::builtin(Builtin::TextDocument), false),
            Item::command("&Run...", Command::Run).icon(icons::builtin(Builtin::Run), false),
            // The command prompt, in a console window.
            Item::command("&Terminal", Command::Open(terminal_path())).icon(icons::builtin(Builtin::Program), false),
            Item::command("&Settings", Command::Settings(None)).icon(icons::builtin(Builtin::Settings), false),
            Item::command("&Task Manager", Command::TaskManager).icon(icons::builtin(Builtin::Tasks), false),
        ];
        items.push(Item::separator());
        if let Some(user) = &self.user {
            items.push(Item::command("&Lock", Command::Lock).icon(icons::builtin(Builtin::Shield), false));
            items.push(Item::command(&format!("&Log Off {}...", user.user.name.replace('&', "&&")), Command::LogOff).icon(icons::builtin(Builtin::Run), false));
        }
        let restart = match &self.updates.staged {
            Some(version) => format!("R&estart and install OTW {version}..."),
            None => String::from("R&estart..."),
        };
        if self.can_sleep {
            items.push(Item::command("S&leep", Command::Sleep).icon(icons::builtin(Builtin::ShutDown), false));
        }
        items.push(Item::command(&restart, Command::Restart).icon(icons::builtin(Builtin::ShutDown), false));
        items.push(Item::command("Sh&ut Down...", Command::ShutDown).icon(icons::builtin(Builtin::ShutDown), false));
        items
    }

    fn new_submenu(&self, place: Place) -> Item {
        let writable = self.place_writable(place);
        Item::submenu(
            "Ne&w",
            vec![
                Item::command("&Folder", Command::NewFolder)
                    .enabled(writable)
                    .icon(icons::builtin(Builtin::Folder), false),
                Item::separator(),
                Item::command("Text Document", Command::NewTextDocument)
                    .enabled(writable)
                    .icon(icons::builtin(Builtin::TextDocument), false),
            ],
        )
        .enabled(writable)
    }

    fn bar_items(&self, index: usize) -> Vec<Item> {
        let selected = self.selected_path(Place::Explorer).is_some();
        let writable = self.place_writable(Place::Explorer);
        let at_root = self.zip_view().is_none() && self.explorer.as_ref().map_or(true, |e| self.volume.as_ref().and_then(|v| v.parent(&e.path)).is_none());
        match index {
            0 if self.zip_view().is_some() => vec![
                Item::command("&Open", Command::OpenSelection).enabled(selected).accel("Enter"),
                Item::separator(),
                Item::command("E&xtract All...", Command::ExtractAll(self.zip_view().map(|(zip, _)| zip).unwrap_or_default())).enabled(self.writable()),
                Item::separator(),
                Item::command("&Close", Command::Close).accel("Alt+F4"),
            ],
            1 => vec![
                Item::command("Cu&t", Command::Cut)
                    .enabled(selected && writable)
                    .accel("Ctrl+X"),
                Item::command("&Copy", Command::Copy)
                    .enabled(selected)
                    .accel("Ctrl+C"),
                Item::command("&Paste", Command::Paste)
                    .enabled(self.can_paste() && writable)
                    .accel("Ctrl+V"),
                Item::command("Paste &shortcut", Command::PasteShortcut).enabled(self.can_paste_shortcut() && writable),
                Item::separator(),
                Item::command("Select &All", Command::SelectAll).accel("Ctrl+A"),
            ],
            0 => vec![
                self.new_submenu(Place::Explorer),
                Item::separator(),
                Item::command("&Open", Command::OpenSelection)
                    .enabled(selected)
                    .accel("Enter"),
                Item::separator(),
                Item::command("&Delete", Command::Delete)
                    .enabled(selected && writable)
                    .accel("Del"),
                Item::command("Rena&me", Command::Rename)
                    .enabled(selected && writable)
                    .accel("F2"),
                Item::command("P&roperties", Command::Properties).accel("Alt+Enter"),
                Item::separator(),
                Item::command("&Close", Command::Close).accel("Alt+F4"),
            ],
            2 => vec![
                Item::command("&Refresh", Command::Refresh).accel("F5"),
                Item::command("&Up One Level", Command::Up)
                    .enabled(!at_root)
                    .accel("Backspace"),
            ],
            _ => vec![Item::command("&About OTW Desktop", Command::About)],
        }
    }

    fn context_items(&self, place: Place) -> Vec<Item> {
        let writable = self.place_writable(place);
        let in_zip = place == Place::Explorer && self.zip_view().is_some();
        if in_zip {
            // Inside a ZIP file: open, copy, extract.
            let zip = self.zip_view().map(|(zip, _)| zip).unwrap_or_default();
            if self.selected_indices(place).is_empty() {
                return vec![
                    Item::command("R&efresh", Command::Refresh),
                    Item::separator(),
                    Item::command("E&xtract All...", Command::ExtractAll(zip)).enabled(self.writable()),
                ];
            }
            return vec![
                Item::command("&Open", Command::OpenSelection).default_item(),
                Item::separator(),
                Item::command("&Copy", Command::Copy),
                Item::separator(),
                Item::command("E&xtract All...", Command::ExtractAll(zip)).enabled(self.writable()),
            ];
        }
        let compress = Item::command("Compress to &ZIP file", Command::CompressZip).enabled(writable);
        if self.selected_indices(place).len() > 1 {
            let paths = self.selected_paths(place);
            return vec![
                Item::command("Cu&t", Command::Cut).enabled(writable && !paths.is_empty()),
                Item::command("&Copy", Command::Copy).enabled(!paths.is_empty()),
                Item::separator(),
                compress.enabled(writable && !paths.is_empty()),
                Item::separator(),
                Item::command("&Delete", Command::Delete).enabled(writable && !paths.is_empty()),
            ];
        }
        match self.selection(place) {
            Some(Target::Computer) => vec![
                Item::command("&Open", Command::OpenSelection).default_item(),
                Item::command("&Explore", Command::Explore(self.volume.as_ref().map(Volume::computer).unwrap_or_default())),
                Item::separator(),
                Item::command("P&roperties", Command::Properties),
            ],
            Some(Target::Path(path)) => {
                let folder = self.volume.as_ref().is_some_and(|v| v.is_dir(&path));
                let mut items = vec![Item::command("&Open", Command::OpenSelection).default_item()];
                if self.starts_program(&path) {
                    items.push(Item::command("Run as &administrator", Command::RunAsAdmin(path.clone())).icon(icons::builtin(Builtin::Shield), false));
                } else if !folder {
                    items.extend(self.open_with_menu(&path));
                }
                if folder {
                    items.push(Item::command("&Explore", Command::Explore(path.clone())));
                }
                if !folder && crate::win32::wallpaper::is_picture(path.last().map(String::as_str).unwrap_or("")) {
                    items.push(Item::command("Set as desktop &background", Command::SetWallpaper(path.clone())).icon(icons::builtin(Builtin::Picture), false));
                }
                let zip = !folder && extension(path.last().map(String::as_str).unwrap_or("")) == "ZIP";
                if zip {
                    items.push(Item::command("E&xtract All...", Command::ExtractAll(path.clone())).enabled(writable));
                    items.push(Item::command("Extract &here", Command::ExtractHere(path.clone())).enabled(writable));
                }
                items.extend([
                    Item::separator(),
                    Item::command("Cu&t", Command::Cut).enabled(writable),
                    Item::command("&Copy", Command::Copy),
                    Item::separator(),
                    compress,
                    Item::separator(),
                    Item::command("&Delete", Command::Delete).enabled(writable),
                    Item::command("Rena&me", Command::Rename).enabled(writable),
                    Item::separator(),
                    Item::command("P&roperties", Command::Properties),
                ]);
                items
            }
            None => {
                let mut items = vec![
                    Item::command("R&efresh", Command::Refresh),
                    Item::separator(),
                    Item::command("&Paste", Command::Paste).enabled(self.can_paste() && writable),
                    Item::command("Paste &shortcut", Command::PasteShortcut).enabled(self.can_paste_shortcut() && writable),
                    Item::separator(),
                    self.new_submenu(place),
                    Item::separator(),
                ];
                // The desktop itself: its screen's settings.
                if place == Place::Desktop {
                    items.push(Item::command("&Display settings", Command::Settings(Some(settings::Section::Display))).icon(icons::builtin(Builtin::Display), false));
                    items.push(Item::command("Per&sonalise", Command::Settings(Some(settings::Section::Personalise))).icon(icons::builtin(Builtin::Picture), false));
                }
                items.push(Item::command("P&roperties", Command::Properties));
                items
            }
        }
    }

    /// Whether opening `path` starts a program (a program, or a shortcut
    /// to one): it can be run as administrator.
    fn starts_program(&self, path: &VolPath) -> bool {
        let name = path.last().map(String::as_str).unwrap_or("");
        match extension(name).as_str() {
            "EXE" => true,
            "LNK" => self.resolve_link(path).is_some_and(|(target, _)| extension(target.last().map(String::as_str).unwrap_or("")) == "EXE"),
            _ => false,
        }
    }

    /// The menu for a program in the Menu button's menu (right-clicked).
    fn program_menu(&mut self, path: VolPath, (x, y): (i32, i32)) {
        let mut items = vec![Item::command("&Open", Command::Open(path.clone())).default_item()];
        if self.starts_program(&path) {
            items.push(Item::command("Run as &administrator", Command::RunAsAdmin(path)).icon(icons::builtin(Builtin::Shield), false));
        }
        let menu = Menu::open(items, Style::Icons, Anchor::Point(x, y), self.screen);
        self.menu = Some(OpenMenu { menu, owner: MenuOwner::Context(Place::Desktop) });
    }

    /// Open the Menu button's menu with `query` in its search field: the
    /// usual items while it is empty, else the best matches with the first
    /// one highlighted (Enter starts it).
    fn open_start(&mut self, query: String) {
        let searching = !query.trim().is_empty();
        let items = if searching {
            self.search_items(&query)
        } else {
            self.start_items()
        };
        let mut menu = Menu::open(items, Style::Start, self.start_anchor(), self.screen);
        menu.search = query;
        if searching {
            menu.highlight_first();
        }
        self.menu = Some(OpenMenu {
            menu,
            owner: MenuOwner::Start,
        });
    }

    fn start_anchor(&self) -> Anchor {
        Anchor::Above(self.start_rect().left, self.screen.1 - TASKBAR_HEIGHT - 4)
    }

    /// What is typed in the Menu button's search field, if it is open.
    pub fn search_text(&self) -> Option<&str> {
        self.menu
            .as_ref()
            .filter(|m| m.owner == MenuOwner::Start)
            .map(|m| m.menu.search.as_str())
    }

    fn open_menu(&mut self, owner: MenuOwner, at: Option<(i32, i32)>, highlight_first: bool) {
        // (A text box's own menu leaves everything else as it is.)
        if owner == MenuOwner::Field {
            return self.open_field_menu(at);
        }
        self.commit_rename();
        self.quick = None;
        self.close_overflow();
        self.tray_focus = None;
        if owner == MenuOwner::Start {
            self.open_start(String::new());
            if highlight_first {
                if let Some(open) = &mut self.menu {
                    open.menu.key(Key::Down);
                }
            }
            return;
        }
        let (items, style, anchor) = match owner {
            MenuOwner::Start => unreachable!(),
            MenuOwner::Bar(index) => {
                let rect = self.bar_rects().get(index).copied().unwrap_or_default();
                (self.bar_items(index), Style::Plain, Anchor::Below(rect))
            }
            MenuOwner::Context(place) => {
                let (x, y) = at.unwrap_or(self.context_anchor(place));
                (self.context_items(place), Style::Icons, Anchor::Point(x, y))
            }
            MenuOwner::Field => unreachable!(),
            MenuOwner::Window => {
                let (x, y) = at.unwrap_or_else(|| {
                    let e = self.explorer.as_ref().map(|e| e.rect).unwrap_or_default();
                    (e.left + 3, e.top + 3 + CAPTION)
                });
                (self.window_menu_items(), Style::Plain, Anchor::Point(x, y))
            }
        };
        let mut menu = Menu::open(items, style, anchor, self.screen);
        if highlight_first {
            menu.key(Key::Down);
        }
        self.menu = Some(OpenMenu { menu, owner });
    }

    /// Where a keyboard-opened context menu appears: at the selection.
    fn context_anchor(&self, place: Place) -> (i32, i32) {
        match place {
            Place::Desktop => self.desktop_selected.map(|i| {
                let cell = self.icon_cell(i);
                (cell.left + 40, cell.top + 40)
            }),
            Place::Explorer => self.explorer.as_ref().map(|e| {
                let rows = self.rows_rect(e);
                let row = e.selected.unwrap_or(0).saturating_sub(e.scroll) as i32;
                (rows.left + 40, rows.top + row * ROW_HEIGHT + ROW_HEIGHT)
            }),
        }
        .unwrap_or((self.screen.0 / 2, self.screen.1 / 2))
    }

    fn menu_outcome(&mut self, outcome: Outcome) {
        let Some(owner) = self.menu.as_ref().map(|m| m.owner) else {
            return;
        };
        match outcome {
            Outcome::Chosen(Command::Field(command)) => {
                self.menu = None;
                self.field_command(command);
            }
            Outcome::Chosen(command) => {
                self.menu = None;
                let place = match owner {
                    MenuOwner::Bar(_) | MenuOwner::Window | MenuOwner::Field => Place::Explorer,
                    MenuOwner::Context(place) => place,
                    MenuOwner::Start => Place::Desktop,
                };
                self.execute(command, place);
            }
            Outcome::Dismiss => self.menu = None,
            Outcome::Next | Outcome::Previous => {
                if let MenuOwner::Bar(index) = owner {
                    let next = if outcome == Outcome::Next {
                        (index + 1) % BAR_MENUS.len()
                    } else {
                        (index + BAR_MENUS.len() - 1) % BAR_MENUS.len()
                    };
                    self.open_menu(MenuOwner::Bar(next), None, true);
                }
            }
            Outcome::None | Outcome::Changed => {}
        }
    }

    // ── Geometry ─────────────────────────────────────────────────────────

    fn rows_per_column(&self) -> usize {
        ((self.screen.1 - TASKBAR_HEIGHT - 8) / CELL_HEIGHT).max(1) as usize
    }

    fn icon_cell(&self, index: usize) -> Rect {
        let rows = self.rows_per_column();
        let (column, row) = ((index / rows) as i32, (index % rows) as i32);
        Rect::sized(
            4 + column * CELL_WIDTH,
            6 + row * CELL_HEIGHT,
            CELL_WIDTH,
            CELL_HEIGHT,
        )
    }

    /// Hit area of a desktop icon: the image and its label.
    fn icon_hit(&self, index: usize) -> Rect {
        let cell = self.icon_cell(index);
        Rect::new(cell.left + 8, cell.top, cell.right - 8, cell.top + 64)
    }

    fn label_lines(label: &str) -> Vec<String> {
        let mut lines = wrap(label, CELL_WIDTH - 6);
        if lines.len() > 2 {
            lines.truncate(2);
            lines[1] = fit(&format!("{}\u{2026}", lines[1]), CELL_WIDTH - 6);
        }
        lines.into_iter().map(|line| fit(&line, CELL_WIDTH - 6)).collect()
    }

    fn caption_rect(e: &Explorer) -> Rect {
        Rect::new(
            e.rect.left + 3,
            e.rect.top + 3,
            e.rect.right - 3,
            e.rect.top + 3 + CAPTION,
        )
    }

    fn close_rect(e: &Explorer) -> Rect {
        Rect::sized(
            e.rect.right - 3 - CAPTION_BUTTON,
            e.rect.top + 3,
            CAPTION_BUTTON,
            CAPTION,
        )
    }

    /// Maximize (or restore) and minimize buttons, left of close.
    fn max_rect(e: &Explorer) -> Rect {
        Self::close_rect(e).offset(-CAPTION_BUTTON, 0)
    }

    fn min_rect(e: &Explorer) -> Rect {
        Self::max_rect(e).offset(-CAPTION_BUTTON, 0)
    }

    /// The caption icon, which opens the window menu.
    fn icon_rect(e: &Explorer) -> Rect {
        Rect::sized(e.rect.left + 5, e.rect.top + 4, 16, 16)
    }

    fn window_menu_items(&self) -> Vec<Item> {
        let maximized = self.explorer.as_ref().is_some_and(|e| e.restore.is_some());
        vec![
            Item::command("&Restore", Command::Restore).enabled(maximized),
            Item::command("Mi&nimize", Command::Minimize),
            Item::command("Ma&ximize", Command::Maximize).enabled(!maximized),
            Item::separator(),
            Item::command("&Close", Command::Close)
                .accel("Alt+F4")
                .default_item(),
        ]
    }

    fn bar_rects(&self) -> Vec<Rect> {
        let Some(e) = &self.explorer else {
            return Vec::new();
        };
        let top = e.rect.top + 3 + CAPTION;
        let mut x = e.rect.left + 3;
        BAR_MENUS
            .iter()
            .map(|label| {
                let width = glyphs::mnemonic_width(label) + 12;
                let rect = Rect::new(x, top + 1, x + width, top + MENU_BAR - 1);
                x += width;
                rect
            })
            .collect()
    }

    fn up_rect(e: &Explorer) -> Rect {
        Rect::sized(
            e.rect.left + 8,
            e.rect.top + 3 + CAPTION + MENU_BAR + 3,
            24,
            22,
        )
    }

    fn address_rect(e: &Explorer) -> Rect {
        let top = e.rect.top + 3 + CAPTION + MENU_BAR + 4;
        Rect::new(e.rect.left + 94, top, e.rect.right - 10, top + 20)
    }

    fn list_rect(e: &Explorer) -> Rect {
        Rect::new(
            e.rect.left + 3,
            e.rect.top + 3 + CAPTION + MENU_BAR + TOOLBAR,
            e.rect.right - 3,
            e.rect.bottom - 3 - STATUS_BAR - 2,
        )
    }

    fn visible_rows(&self, e: &Explorer) -> usize {
        (self.rows_rect_unclipped(e).height() / ROW_HEIGHT).max(1) as usize
    }

    fn rows_rect_unclipped(&self, e: &Explorer) -> Rect {
        let inner = Self::list_rect(e).inflate(-2, -2);
        Rect::new(
            inner.left,
            inner.top + ROW_HEIGHT,
            inner.right,
            inner.bottom,
        )
    }

    fn overflows(&self, e: &Explorer) -> bool {
        e.entries.len() > self.visible_rows(e)
    }

    fn rows_rect(&self, e: &Explorer) -> Rect {
        let rows = self.rows_rect_unclipped(e);
        if self.overflows(e) {
            Rect::new(
                rows.left,
                rows.top,
                rows.right - user::SCROLL_SIZE,
                rows.bottom,
            )
        } else {
            rows
        }
    }

    fn scroll_rect(&self, e: &Explorer) -> Rect {
        let rows = self.rows_rect_unclipped(e);
        let inner = Self::list_rect(e).inflate(-2, -2);
        Rect::new(
            rows.right - user::SCROLL_SIZE,
            inner.top,
            rows.right,
            rows.bottom,
        )
    }

    fn name_width(&self, e: &Explorer) -> i32 {
        (self.rows_rect(e).width() - 190).max(100)
    }

    fn ensure_visible(&mut self) {
        let Some(e) = &self.explorer else {
            return;
        };
        let visible = self.visible_rows(e);
        let Some(explorer) = self.explorer.as_mut() else {
            return;
        };
        if let Some(selected) = explorer.selected {
            if selected < explorer.scroll {
                explorer.scroll = selected;
            } else if selected >= explorer.scroll + visible {
                explorer.scroll = selected + 1 - visible;
            }
        }
    }

    /// The notification area: icons, then the clock (date and time), at
    /// the right.
    /// Slots before the programs' icons: OTW's own update icon, then the
    /// network's (on a computer with a network card).
    fn own_tray_icons(&self) -> i32 {
        i32::from(self.updates.attention().is_some() && self.login.is_none())
            + i32::from(self.network_icon().is_some())
            + i32::from(self.bluetooth_icon())
            + i32::from(self.speaker_icon())
            + i32::from(self.microphone_icon())
    }

    /// OTW's update icon in the notification area, when it shows.
    fn update_icon_rect(&self) -> Option<Rect> {
        (self.updates.attention().is_some() && self.login.is_none()).then(|| {
            let tray = self.tray_rect();
            Rect::sized(tray.left + 6 + self.chevron_slots() * TRAY_SLOT, tray.top + (tray.height() - 16) / 2, 16, 16)
        })
    }

    /// Whether the network icon shows, and what it shows.
    fn network_icon(&self) -> Option<wlan::Shown> {
        self.network_shown()
    }

    /// The network's icon, after the update icon.
    fn network_icon_rect(&self) -> Option<Rect> {
        self.network_icon()?;
        let tray = self.tray_rect();
        let slot = self.chevron_slots() + i32::from(self.update_icon_rect().is_some());
        Some(Rect::sized(tray.left + 6 + slot * TRAY_SLOT, tray.top + (tray.height() - 16) / 2, 16, 16))
    }

    fn tray_rect(&self) -> Rect {
        let bell = if self.bell_shown() { notifications::BELL_W } else { 0 };
        let width = 8 + (self.bar_count() as i32 + self.chevron_slots() + self.own_tray_icons()) * TRAY_SLOT + self.layout_indicator_width() + self.clock_width() + bell;
        Rect::new(
            self.screen.0 - 4 - width,
            self.screen.1 - TASKBAR_HEIGHT + 3,
            self.screen.0 - 4,
            self.screen.1 - 3,
        )
    }

    /// Room for the clock: the time (its widest), and the widest date beside
    /// or under it.
    fn clock_width(&self) -> i32 {
        let format = self.clock_format();
        let prefs = self.clock_prefs();
        let widest = crate::win32::clock::SystemTime { year: 2026, month: 5, weekday: 3, day: 30, hour: 18, minute: 58, second: 58, millis: 0 };
        let shown = clock::taskbar_clock(&widest, &format, &prefs, self.clock_height());
        let time = gfx_bold_width(&String::from(&shown.time.replace(|c: char| c.is_ascii_digit(), "8")));
        let date = shown.date.map_or(0, |date| glyphs::width("Wed 30 May").max(glyphs::width(&date)));
        match (shown.two_lines, date) {
            (_, 0) => time + 16,
            (true, date) => time.max(date) + 16,
            (false, date) => date + 10 + time + 16,
        }
    }

    /// The height the clock has inside the taskbar.
    fn clock_height(&self) -> i32 {
        TASKBAR_HEIGHT - 6
    }

    /// The user's choices for the clock (seconds, the date, week numbers,
    /// other clocks).
    pub fn clock_prefs(&self) -> clock::Prefs {
        clock::Prefs::of_user(&self.user.clone().unwrap_or_else(Token::legacy).hkcu().join("\\"))
    }

    /// What decides the taskbar clock's look now.
    fn clock_now(&self) -> (i64, crate::win32::clock::format::ClockFormat, bool, bool) {
        let prefs = self.clock_prefs();
        let local = crate::win32::clock::zone::to_local_us(&crate::win32::clock::zone::current(), crate::win32::clock::now_us());
        (clock::clock_key(local, &prefs), self.clock_format(), prefs.seconds, prefs.date)
    }

    /// How the logged-on user likes the clock (24 or 12 hours, the date's order).
    pub fn clock_format(&self) -> crate::win32::clock::format::ClockFormat {
        crate::win32::clock::format::ClockFormat::of_user(&self.user.clone().unwrap_or_else(Token::legacy).hkcu().join("\\"))
    }

    /// Where program icon `index` is: on the taskbar, in the open grid of
    /// hidden icons, or at ^ (`overflow`).
    fn tray_icon_rect(&self, index: usize) -> Rect {
        self.program_icon_rect(index)
    }

    /// The clock, left of the bell.
    fn clock_rect(&self) -> Rect {
        let tray = self.tray_rect();
        let right = self.bell_rect().map_or(tray.right, |bell| bell.left);
        Rect::new(right - self.clock_width(), tray.top, right, tray.bottom)
    }

    /// Replace the notification-area icons.
    pub fn set_tray(&mut self, tray: Vec<TrayItem>) {
        self.tray = tray;
        if self
            .tray_press
            .is_some_and(|(index, _)| index >= self.tray.len())
        {
            self.tray_press = None;
        }
        if self.tray_popup.is_some_and(|index| index >= self.tray.len()) {
            self.tray_popup = None;
        }
        if matches!(self.tray_focus, Some(tray::TrayIcon::Program(index)) if index >= self.tray.len()) {
            self.tray_focus = None;
        }
        // Which show on the taskbar, which behind ^ (#500).
        self.refresh_tray_places();
        if matches!(self.tray_focus, Some(tray::TrayIcon::Program(index)) if !self.on_bar(index)) || (self.tray_focus == Some(tray::TrayIcon::Chevron) && !self.chevron_shown()) {
            self.tray_focus = None;
        }
    }

    /// Whether the clock needs repainting: the local minute (or second)
    /// is not the one shown, because time went on, jumped (set by hand or
    /// by a time server, or after sleep), the zone or daylight saving
    /// changed, or the user changed how it is written.
    pub fn clock_changed(&self) -> bool {
        self.clock_shown.get() != Some(self.clock_now())
    }

    fn task_rects(&self, count: usize) -> Vec<Rect> {
        let top = self.screen.1 - TASKBAR_HEIGHT + 3;
        let first = self.start_rect().right + 8;
        let available = self.tray_rect().left - 8 - first;
        let width = if count == 0 {
            0
        } else {
            (available / count as i32).min(180)
        };
        (0..count)
            .map(|i| Rect::sized(first + i as i32 * width, top, width - 4, TASKBAR_HEIGHT - 6))
            .collect()
    }

    /// The Menu button, at the left of the taskbar.
    fn start_rect(&self) -> Rect {
        Rect::sized(
            4,
            self.screen.1 - TASKBAR_HEIGHT + 3,
            76,
            TASKBAR_HEIGHT - 6,
        )
    }

    fn dialog_buttons(dialog: &Dialog) -> Vec<(DialogButton, Rect)> {
        let labels: &[DialogButton] = match &dialog.kind {
            DialogKind::Message => &[DialogButton::Ok],
            DialogKind::Confirm(_) => &[DialogButton::Yes, DialogButton::No],
            DialogKind::Run(_) | DialogKind::Extract { .. } | DialogKind::SaveAs { .. } | DialogKind::ChooseUrl(_) => &[DialogButton::Ok, DialogButton::Cancel],
            DialogKind::Prompt(_) | DialogKind::Hung(_) => &[DialogButton::Choice(0), DialogButton::Choice(1)],
            DialogKind::Stopped => &[DialogButton::Choice(0)],
            DialogKind::Overwrite => &[DialogButton::Replace, DialogButton::Skip, DialogButton::ReplaceAll, DialogButton::Cancel],
            DialogKind::Conflict(ask) if ask.compare.is_some() => &[DialogButton::Ok, DialogButton::Cancel],
            DialogKind::Conflict(_) => &[DialogButton::Cancel],
        };
        let width = match &dialog.kind {
            DialogKind::Prompt(request) => request
                .choices
                .iter()
                .map(|label| glyphs::width(label) + 28)
                .max()
                .unwrap_or(75)
                .max(75),
            DialogKind::Hung(_) | DialogKind::Stopped => 140,
            // Continue, with the shield.
            DialogKind::Confirm(Confirmed::Elevate(..)) => 100,
            _ => 75,
        };
        let r = dialog.rect;
        let width = if matches!(dialog.kind, DialogKind::Overwrite) { 80 } else { width };
        let total = labels.len() as i32 * (width + 6) - 6;
        let start = if matches!(dialog.kind, DialogKind::Run(_) | DialogKind::Prompt(_) | DialogKind::Extract { .. } | DialogKind::SaveAs { .. } | DialogKind::Overwrite | DialogKind::Hung(_) | DialogKind::Stopped | DialogKind::ChooseUrl(_) | DialogKind::Conflict(_) | DialogKind::Confirm(Confirmed::Elevate(..))) {
            r.right - 12 - total
        } else {
            r.left + (r.width() - total) / 2
        };
        let top = r.bottom - 12 - 23;
        labels
            .iter()
            .enumerate()
            .map(|(i, b)| (*b, Rect::sized(start + i as i32 * (width + 6), top, width, 23)))
            .collect()
    }

    /// Show the next system prompt (`win32::prompt`) when no other dialog
    /// is open. Returns whether one is now shown (the screen changed).
    pub fn poll_prompts(&mut self) -> bool {
        let mut changed = self.refresh_firewall();
        changed |= self.poll_wallpaper();
        changed |= self.poll_look(crate::shell::now());
        changed |= self.poll_night(crate::shell::now());
        changed |= self.tick_settings();
        changed |= self.tick_panel(crate::shell::now());
        changed |= self.tick_notice(crate::shell::now());
        changed |= self.tick_overflow(crate::shell::now());
        changed |= self.tick_bluetooth_notices(crate::shell::now());
        changed |= self.tick_net(crate::shell::now());
        changed |= self.tick_updates();
        changed |= self.tick_tasks();
        changed |= self.tick_startup();
        // Folders and pages programs asked for (not over the log-on
        // screen: they wait).
        if self.login.is_none() && !self.secure_shown() {
            while let Some(request) = crate::win32::explorer::take_next() {
                changed |= self.show_requested(request);
            }
        }
        // An elevation prompt whose asker ended goes away.
        if self.elevation.as_ref().is_some_and(|screen| !prompt::is_shown(screen.id)) {
            self.elevation = None;
            changed = true;
        }
        // Prompts wait for the desktop: not over the log-on screen.
        if self.dialog.is_none() && self.login.is_none() && self.elevation.is_none() {
            if let Some(request) = prompt::take_next() {
                self.show_prompt(request);
                changed = true;
            }
        }
        changed
    }

    /// Show a system prompt as a dialog on top of everything.
    pub fn show_prompt(&mut self, request: prompt::Request) {
        if matches!(request.kind, prompt::Kind::Elevation { .. }) {
            return self.show_elevation(request);
        }
        let mut text = request.text.clone();
        if !request.app_name.is_empty() {
            text.push_str(&format!("\n\nName: {}", request.app_name));
        }
        if !request.app_path.is_empty() {
            text.push_str(&format!("\nPath: {}", request.app_path));
        }
        let title = request.title.clone();
        self.commit_rename();
        self.menu = None;
        self.dialog = Some(self.make_dialog(&title, &text, DialogKind::Prompt(request)));
    }

    /// The system prompt being shown.
    pub fn prompt_shown(&self) -> Option<&prompt::Request> {
        match &self.dialog.as_ref()?.kind {
            DialogKind::Prompt(request) => Some(request),
            _ => None,
        }
    }

    /// Where a dialog button is, by its label (scripted input and tests).
    pub fn dialog_button_rect(&self, label: &str) -> Option<Rect> {
        let dialog = self.dialog.as_ref()?;
        Self::dialog_buttons(dialog)
            .into_iter()
            .find(|(button, _)| Self::button_label(dialog, *button).replace('&', "") == label)
            .map(|(_, rect)| rect)
    }

    fn button_label(dialog: &Dialog, button: DialogButton) -> String {
        match (button, &dialog.kind) {
            (DialogButton::Ok, DialogKind::Extract { .. }) => "E&xtract".into(),
            (DialogButton::Ok, DialogKind::SaveAs { .. }) => "&Save".into(),
            (DialogButton::Ok, DialogKind::Conflict(_)) => "&Continue".into(),
            // Explorer's "Access Denied": Continue (with the shield) asks
            // for an administrator.
            (DialogButton::Yes, DialogKind::Confirm(Confirmed::Elevate(..))) => "&Continue".into(),
            (DialogButton::No, DialogKind::Confirm(Confirmed::Elevate(..))) => "Cancel".into(),
            (DialogButton::Ok, _) => "OK".into(),
            (DialogButton::Replace, _) => "&Replace".into(),
            (DialogButton::ReplaceAll, _) => "Replace &all".into(),
            (DialogButton::Skip, _) => "&Skip".into(),
            (DialogButton::Cancel, _) => "Cancel".into(),
            (DialogButton::Yes, _) => "&Yes".into(),
            (DialogButton::No, _) => "&No".into(),
            (DialogButton::Choice(index), DialogKind::Prompt(request)) => request.choices[index.min(1)].replace('&', "&&"),
            (DialogButton::Choice(0), DialogKind::Hung(_)) => "&Close the program".into(),
            (DialogButton::Choice(_), DialogKind::Hung(_)) => "&Wait".into(),
            (DialogButton::Choice(_), DialogKind::Stopped) => "&Close program".into(),
            (DialogButton::Choice(_), _) => String::new(),
        }
    }

    fn dialog_close_rect(dialog: &Dialog) -> Rect {
        Rect::sized(
            dialog.rect.right - 3 - CAPTION_BUTTON,
            dialog.rect.top + 3,
            CAPTION_BUTTON,
            CAPTION,
        )
    }

    /// The Run dialog's suggestions, a row each under its box.
    fn run_list_rects(dialog: &Dialog) -> Vec<Rect> {
        let DialogKind::Run(run) = &dialog.kind else {
            return Vec::new();
        };
        let edit = Self::dialog_edit_rect(dialog);
        (0..run.list.len() as i32).map(|i| Rect::new(edit.left, edit.bottom + 1 + i * 18, edit.right, edit.bottom + 1 + (i + 1) * 18)).collect()
    }

    /// Where the URL chooser's list starts: under the text (left, top, right).
    fn chooser_area(dialog: &Dialog) -> (i32, i32, i32) {
        let top = dialog.rect.top + 3 + CAPTION + 14 + dialog.lines.len() as i32 * 15 + 6;
        (dialog.rect.left + 16, top, dialog.rect.right - 16)
    }

    /// The URL chooser's program rows and its check box, when it is shown
    /// (scripted input and tests).
    pub fn url_chooser_rects(&self) -> Option<(Vec<Rect>, Rect)> {
        let dialog = self.dialog.as_ref()?;
        let DialogKind::ChooseUrl(chooser) = &dialog.kind else { return None };
        let (left, top, right) = Self::chooser_area(dialog);
        Some((chooser.rows(left, top, right), chooser.always_rect(left, top, right)))
    }

    /// The URL chooser shown, if it is.
    pub fn url_chooser(&self) -> Option<&url_chooser::Chooser> {
        match &self.dialog.as_ref()?.kind {
            DialogKind::ChooseUrl(chooser) => Some(chooser),
            _ => None,
        }
    }

    fn dialog_edit_rect(dialog: &Dialog) -> Rect {
        let top = dialog.rect.top + 3 + CAPTION + 14 + dialog.lines.len() as i32 * 15 + 8;
        let left = if matches!(dialog.kind, DialogKind::Extract { .. } | DialogKind::SaveAs { .. }) { 16 } else { 60 };
        Rect::new(dialog.rect.left + left, top, dialog.rect.right - 14, top + 21)
    }

    fn rename_rect(&self, rename: &Rename) -> Option<Rect> {
        let width = glyphs::width(&rename.edit.text) + 8;
        match rename.place {
            Place::Explorer => {
                let e = self.explorer.as_ref()?;
                let rows = self.rows_rect(e);
                let row = rename.index.checked_sub(e.scroll)? as i32;
                let left = rows.left + 20;
                Some(Rect::new(
                    left,
                    rows.top + row * ROW_HEIGHT,
                    (left + width.max(40)).min(rows.left + self.name_width(e)),
                    rows.top + (row + 1) * ROW_HEIGHT,
                ))
            }
            Place::Desktop => {
                let cell = self.icon_cell(rename.index);
                let width = width.clamp(40, CELL_WIDTH + 30);
                let left = cell.left + (CELL_WIDTH - width) / 2;
                Some(Rect::sized(left, cell.top + 38, width, 17))
            }
        }
    }

    // ── Input ────────────────────────────────────────────────────────────

    fn double_click(&mut self, target: ClickTarget) -> bool {
        let now = crate::shell::now();
        let double = matches!(&self.last_click, Some((last, time)) if *last == target && now.duration_since(*time) < DOUBLE_CLICK);
        self.last_click = if double { None } else { Some((target, now)) };
        double
    }

    fn in_explorer(&self, x: i32, y: i32) -> bool {
        self.explorer
            .as_ref()
            .is_some_and(|e| !e.minimized && e.rect.contains(x, y))
    }

    /// A button press. `program_hit` says whether a program window is under
    /// the pointer (the shell's folder window may still be in front of it).
    pub fn pointer_down(
        &mut self,
        x: i32,
        y: i32,
        button: Button,
        program_hit: bool,
        tasks: &[Task],
    ) -> PointerOutcome {
        self.captured = false;
        self.caret_restart();
        // A text box's menu, over everything else.
        if self.field_menu_press(x, y, button) {
            self.captured = true;
            return PointerOutcome::Handled;
        }
        let before = self.text_box_place();
        let outcome = self.pointer_down_outer(x, y, button, program_hit, tasks);
        // A press that gave a text box the keyboard put the caret there.
        if button == Button::Left && !self.text_drag {
            self.text_box_follow(x, y, before);
        }
        outcome
    }

    fn pointer_down_outer(
        &mut self,
        x: i32,
        y: i32,
        button: Button,
        program_hit: bool,
        tasks: &[Task],
    ) -> PointerOutcome {
        if let Some(screen) = &self.power {
            if button == Button::Left {
                let choice = screen.click(x, y, self.screen);
                self.power_chosen(choice);
            }
            self.captured = true;
            return PointerOutcome::Handled;
        }
        if self.elevation.is_some() {
            if self.text_box_press(x, y, button, TextAt::Elevation) {
                self.captured = true;
                return PointerOutcome::Handled;
            }
            if button == Button::Left {
                let screen = self.screen;
                let request = self.elevation.as_mut().expect("shown").click(x, y, screen);
                self.elevation_request(request);
            }
            self.captured = true;
            return PointerOutcome::Handled;
        }
        if self.login.is_some() {
            // The layout in the corner: the next one.
            if self.login_layout_rect().is_some_and(|r| r.contains(x, y)) {
                if button == Button::Left {
                    self.cycle_layout(false);
                }
                self.captured = true;
                return PointerOutcome::Handled;
            }
            if self.text_box_press(x, y, button, TextAt::Login) {
                self.captured = true;
                return PointerOutcome::Handled;
            }
            if button == Button::Left {
                let screen = self.screen;
                let request = self.login.as_mut().expect("shown").click(x, y, screen);
                self.login_request(request);
            }
            self.captured = true;
            return PointerOutcome::Handled;
        }
        // The screenshot overlay takes every press; the countdown's pill
        // calls it off.
        if let Some(outcome) = self.capture_down(x, y, button == Button::Left) {
            self.captured = true;
            return outcome;
        }
        if self.text_box_press(x, y, button, TextAt::Launcher) || self.text_box_press(x, y, button, TextAt::Clip) {
            self.captured = true;
            return PointerOutcome::Handled;
        }
        if let Some(outcome) = self.launcher_down(x, y, button) {
            self.captured = true;
            return outcome;
        }
        if let Some(outcome) = self.clip_down(x, y, button) {
            self.captured = true;
            return outcome;
        }
        let outcome = self.pointer_down_inner(x, y, button, program_hit, tasks);
        self.captured = outcome != PointerOutcome::Unhandled;
        outcome
    }

    fn pointer_down_inner(
        &mut self,
        x: i32,
        y: i32,
        button: Button,
        program_hit: bool,
        tasks: &[Task],
    ) -> PointerOutcome {
        // In a dialog's text box: the caret, a selection, its menu.
        if self.text_box_press(x, y, button, TextAt::Dialog) {
            return PointerOutcome::Handled;
        }
        if button == Button::Left && self.conflict_press(x, y) {
            return PointerOutcome::Handled;
        }
        if let (Some(dialog), Button::Left) = (&mut self.dialog, button) {
            // A program of the URL chooser's, or its check box (a double
            // click on a program: OK).
            if let DialogKind::ChooseUrl(chooser) = &dialog.kind {
                let (left, top, right) = Self::chooser_area(dialog);
                let row = chooser.rows(left, top, right).iter().position(|r| r.contains(x, y));
                let tick = chooser.always_rect(left, top, right).contains(x, y);
                if let Some(index) = row {
                    let double = self.double_click(ClickTarget::Chooser(index));
                    if let Some(Dialog { kind: DialogKind::ChooseUrl(chooser), .. }) = &mut self.dialog {
                        chooser.selected = index;
                    }
                    if double {
                        self.dialog_choice(DialogButton::Ok);
                    }
                    return PointerOutcome::Handled;
                }
                if tick {
                    if let Some(Dialog { kind: DialogKind::ChooseUrl(chooser), .. }) = &mut self.dialog {
                        chooser.always = !chooser.always;
                    }
                    return PointerOutcome::Handled;
                }
            }
        }
        if let Some(dialog) = &mut self.dialog {
            // A suggestion of the Run dialog's, clicked.
            if let Some(index) = Self::run_list_rects(dialog).iter().position(|r| r.contains(x, y)) {
                if let DialogKind::Run(run) = &mut dialog.kind {
                    run.pick(index);
                }
                return PointerOutcome::Handled;
            }
        }
        if let Some(dialog) = &self.dialog {
            if button == Button::Left && dialog.rect.contains(x, y) {
                if let Some((choice, _)) = Self::dialog_buttons(dialog)
                    .into_iter()
                    .find(|(_, r)| r.contains(x, y))
                {
                    self.dialog_choice(choice);
                } else if Self::dialog_close_rect(dialog).contains(x, y) {
                    let cancel = match dialog.kind {
                        DialogKind::Message => DialogButton::Ok,
                        DialogKind::Prompt(_) | DialogKind::Hung(_) => DialogButton::Choice(1),
                        DialogKind::Stopped => DialogButton::Choice(0),
                        DialogKind::Overwrite | DialogKind::Extract { .. } | DialogKind::SaveAs { .. } | DialogKind::ChooseUrl(_) | DialogKind::Conflict(_) => DialogButton::Cancel,
                        _ => DialogButton::No,
                    };
                    self.dialog_choice(cancel);
                }
            }
            return PointerOutcome::Handled;
        }
        // The progress window is modal.
        if self.job_shown() {
            self.job_down(x, y, button);
            return PointerOutcome::Handled;
        }
        self.tray_focus = None;
        if let Some(outcome) = self.centre_down(x, y, button) {
            return outcome;
        }
        if self.text_box_press(x, y, button, TextAt::Panel) {
            return PointerOutcome::Handled;
        }
        if let Some(outcome) = self.panel_down(x, y, button) {
            return outcome;
        }
        if let Some(open) = &mut self.menu {
            if open.menu.contains(x, y) {
                if button == Button::Left {
                    let outcome = open.menu.click(x, y);
                    self.menu_outcome(outcome);
                }
                return PointerOutcome::Handled;
            }
            let owner = open.owner;
            self.menu = None;
            // Clicking the button that opened a menu just closes it.
            if owner == MenuOwner::Start && self.start_rect().contains(x, y) {
                return PointerOutcome::Handled;
            }
            if let MenuOwner::Bar(index) = owner {
                if self
                    .bar_rects()
                    .get(index)
                    .is_some_and(|r| r.contains(x, y))
                {
                    return PointerOutcome::Handled;
                }
            }
        }
        if self.text_box_press(x, y, button, TextAt::Rename) {
            return PointerOutcome::Handled;
        }
        if let Some(rename) = &self.rename {
            if self.rename_rect(rename).is_some_and(|r| r.contains(x, y)) {
                return PointerOutcome::Handled;
            }
            self.commit_rename();
        }
        if let Some(outcome) = self.notice_down(x, y, button) {
            return outcome;
        }
        // The grid of hidden icons and ^ (over Task Manager).
        if let Some(outcome) = self.overflow_down(x, y, button) {
            return outcome;
        }
        // The picture viewer (#616), the markup window (#615) and Task
        // Manager are on top of the other windows (the one used last in
        // front).
        if self.viewer.over_markup {
            if let Some(outcome) = self.viewer_down(x, y, button == Button::Left) {
                return outcome;
            }
        }
        if let Some(outcome) = self.markup_down(x, y, button == Button::Left) {
            return outcome;
        }
        if let Some(outcome) = self.viewer_down(x, y, button == Button::Left) {
            return outcome;
        }
        if let Some(outcome) = self.task_manager_down(x, y, button) {
            return outcome;
        }
        if y >= self.screen.1 - TASKBAR_HEIGHT {
            return self.taskbar_click(x, y, button, tasks);
        }
        match self.shell_window_at(x, y, program_hit) {
            Some(ShellWindow::Settings) => {
                if self.text_box_press(x, y, button, TextAt::Settings) {
                    return PointerOutcome::Handled;
                }
                self.focus_settings();
                if button == Button::Left && self.begin_resize(Resizable::Settings, x, y) {
                    return PointerOutcome::Handled;
                }
                self.settings_down(x, y, button);
                return PointerOutcome::Handled;
            }
            Some(ShellWindow::Explorer) => {
                self.focus_explorer();
                if button == Button::Left && self.begin_resize(Resizable::Explorer, x, y) {
                    return PointerOutcome::Handled;
                }
                self.explorer_down(x, y, button);
                return PointerOutcome::Handled;
            }
            None => {}
        }
        if program_hit {
            self.focus = Focus::Program;
            return PointerOutcome::Unhandled;
        }
        self.focus = Focus::Desktop;
        let hit = (0..self.icons.len()).find(|&i| self.icon_hit(i).contains(x, y));
        let deferred = match (hit, button) {
            (Some(index), Button::Left) => self.press_item(Place::Desktop, index, x, y),
            _ => false,
        };
        if !deferred {
            self.click_select(Place::Desktop, hit, button);
        }
        self.set_drag_paths(Place::Desktop);
        if let (Some(index), Button::Left, false) = (hit, button, self.mods.ctrl || self.mods.shift) {
            if self.double_click(ClickTarget::Icon(index)) {
                self.file_drag = None;
                self.execute(Command::OpenSelection, Place::Desktop);
            }
        }
        PointerOutcome::Handled
    }

    fn taskbar_click(&mut self, x: i32, y: i32, button: Button, tasks: &[Task]) -> PointerOutcome {
        if self.update_icon_rect().is_some_and(|r| r.contains(x, y)) {
            self.dismiss_app_banners(notice::UPDATES);
            self.open_settings(settings::Section::Updates);
            return PointerOutcome::Handled;
        }
        if self.bell_rect().is_some_and(|r| r.contains(x, y)) {
            self.bell_click(button);
            return PointerOutcome::Handled;
        }
        if let Some(icon) = self.tray_icon_at(x, y).filter(|icon| tray::view_of(*icon).is_some()) {
            self.tray_click(icon, button);
            return PointerOutcome::Handled;
        }
        if let Some(index) = self.program_icon_at(x, y) {
            return self.program_icon_down(index, button, x, y, false);
        }
        if button != Button::Left {
            return PointerOutcome::Handled;
        }
        if self.start_rect().contains(x, y) {
            self.open_menu(MenuOwner::Start, None, false);
            return PointerOutcome::Handled;
        }
        let explorer = usize::from(self.explorer.is_some());
        let rects = self.task_rects(explorer + tasks.len());
        match rects.iter().position(|r| r.contains(x, y)) {
            Some(0) if explorer == 1 => {
                if self.foreground_explorer() {
                    self.execute(Command::Minimize, Place::Explorer);
                } else {
                    if let Some(explorer) = self.explorer.as_mut() {
                        explorer.minimized = false;
                    }
                    self.focus_explorer();
                }
                PointerOutcome::Handled
            }
            Some(index) => {
                self.focus = Focus::Program;
                PointerOutcome::Task(index - explorer)
            }
            None => PointerOutcome::Handled,
        }
    }

    fn explorer_down(&mut self, x: i32, y: i32, button: Button) {
        let Some(e) = &self.explorer else {
            return;
        };
        if button == Button::Left {
            if Self::close_rect(e).contains(x, y) {
                return self.execute(Command::Close, Place::Explorer);
            }
            if Self::max_rect(e).contains(x, y) {
                let command = if e.restore.is_some() {
                    Command::Restore
                } else {
                    Command::Maximize
                };
                return self.execute(command, Place::Explorer);
            }
            if Self::min_rect(e).contains(x, y) {
                return self.execute(Command::Minimize, Place::Explorer);
            }
            if Self::icon_rect(e).contains(x, y) {
                let at = (e.rect.left + 3, e.rect.top + 3 + CAPTION);
                return self.open_menu(MenuOwner::Window, Some(at), false);
            }
            if Self::caption_rect(e).contains(x, y) {
                let (maximized, origin) = (e.restore.is_some(), (e.rect.left, e.rect.top));
                if self.double_click(ClickTarget::Caption) {
                    let command = if maximized {
                        Command::Restore
                    } else {
                        Command::Maximize
                    };
                    return self.execute(command, Place::Explorer);
                }
                // A maximized window does not move.
                if !maximized {
                    self.drag = Some((x - origin.0, y - origin.1));
                }
                return;
            }
            if let Some(index) = self.bar_rects().iter().position(|r| r.contains(x, y)) {
                return self.open_menu(MenuOwner::Bar(index), None, false);
            }
            if Self::up_rect(e).contains(x, y) {
                return self.execute(Command::Up, Place::Explorer);
            }
            if self.overflows(e) && self.scroll_rect(e).contains(x, y) {
                return self.scroll_click(y);
            }
        }
        let rows = self.rows_rect(e);
        if !rows.contains(x, y) {
            return;
        }
        let index = e.scroll + ((y - rows.top) / ROW_HEIGHT) as usize;
        let hit = (index < e.entries.len()).then_some(index);
        // A press on an item may become a drag of what is selected (#517).
        let deferred = match (hit, button) {
            (Some(index), Button::Left) if self.zip_view().is_none() => self.press_item(Place::Explorer, index, x, y),
            _ => false,
        };
        if !deferred {
            self.click_select(Place::Explorer, hit, button);
        }
        self.set_drag_paths(Place::Explorer);
        if let (Some(index), Button::Left, false) = (hit, button, self.mods.ctrl || self.mods.shift) {
            if self.double_click(ClickTarget::Row(index)) {
                self.file_drag = None;
                self.execute(Command::OpenSelection, Place::Explorer);
            } else if self.zip_view().is_some() {
                // Files inside a ZIP file can be dragged out.
                self.zip_drag = Some((x, y, false));
            }
        }
    }

    fn scroll_click(&mut self, y: i32) {
        let Some(e) = &self.explorer else {
            return;
        };
        let bar = self.scroll_rect(e);
        let visible = self.visible_rows(e);
        let max = e.entries.len().saturating_sub(visible);
        let thumb = user::scroll_thumb(
            bar.height(),
            0,
            e.entries.len() as i32 - 1,
            e.scroll as i32,
            visible as u32,
        );
        let offset = y - bar.top;
        let delta: isize = if offset < user::SCROLL_SIZE {
            -1
        } else if offset >= bar.height() - user::SCROLL_SIZE {
            1
        } else {
            match thumb {
                Some((start, _)) if offset < start => -(visible as isize),
                Some((start, size)) if offset >= start + size => visible as isize,
                _ => 0,
            }
        };
        if let Some(explorer) = self.explorer.as_mut() {
            explorer.scroll = (explorer.scroll as isize + delta).clamp(0, max as isize) as usize;
        }
    }

    pub fn pointer_up(
        &mut self,
        x: i32,
        y: i32,
        button: Button,
        program_hit: bool,
    ) -> PointerOutcome {
        if button == Button::Left && self.text_box_release() {
            self.captured = false;
            return PointerOutcome::Handled;
        }
        if let Some(outcome) = self.capture_up(x, y) {
            self.captured = false;
            return outcome;
        }
        if let Some(outcome) = self.markup_up(x, y) {
            self.captured = false;
            return outcome;
        }
        if let Some(outcome) = self.viewer_up(x, y) {
            self.captured = false;
            return outcome;
        }
        let captured = std::mem::take(&mut self.captured);
        self.drag = None;
        self.resize = None;
        if let Some(outcome) = self.overflow_up(x, y, button) {
            return outcome;
        }
        if self.panel_up() {
            return PointerOutcome::Handled;
        }
        // Files dragged out of a ZIP file, dropped on the desktop.
        if let Some((_, _, true)) = self.zip_drag.take() {
            if button == Button::Left && !program_hit && !self.in_explorer(x, y) && y < self.screen.1 - TASKBAR_HEIGHT {
                self.drop_from_zip(x, y);
            }
            return PointerOutcome::Handled;
        }
        // Files dragged from the folder window or the desktop, dropped
        // (#517).
        if button == Button::Left && self.file_drag_up(x, y, program_hit) {
            return PointerOutcome::Handled;
        }
        self.file_drag = None;
        if self.secure_shown() {
            return PointerOutcome::Handled;
        }
        if let Some(window) = &mut self.settings {
            window.drag = None;
        }
        if let Some(window) = &mut self.taskmgr {
            window.drag = None;
        }
        // Right-clicking a program in the Menu button's menu: Open, or Run
        // as administrator.
        if button == Button::Right {
            let command = self.menu.as_ref().filter(|m| m.owner == MenuOwner::Start && m.menu.contains(x, y)).and_then(|m| m.menu.command_at(x, y));
            if let Some(Command::Open(path)) = command {
                self.program_menu(path, (x, y));
                return PointerOutcome::Handled;
            }
        }
        if let Some((index, pressed)) = self.tray_press.take() {
            if pressed == button {
                return PointerOutcome::Tray(index, TrayEvent::Up(button));
            }
        }
        if button == Button::Right
            && self.dialog.is_none()
            && self.menu.is_none()
            && y < self.screen.1 - TASKBAR_HEIGHT
        {
            let explorer_hit = self.shell_window_at(x, y, program_hit) == Some(ShellWindow::Explorer);
            if explorer_hit {
                let e = self.explorer.as_ref().unwrap();
                if self.rows_rect(e).contains(x, y) {
                    self.open_menu(MenuOwner::Context(Place::Explorer), Some((x, y)), false);
                }
                return PointerOutcome::Handled;
            }
            if !program_hit && self.shell_window_at(x, y, program_hit).is_none() {
                self.open_menu(MenuOwner::Context(Place::Desktop), Some((x, y)), false);
                return PointerOutcome::Handled;
            }
        }
        if captured {
            PointerOutcome::Handled
        } else {
            PointerOutcome::Unhandled
        }
    }

    /// The resize border of one of the shell's windows at a point (HTLEFT
    /// and so on): none while maximized.
    fn resize_hit(&self, target: Resizable, x: i32, y: i32) -> Option<i32> {
        let rect = match target {
            Resizable::Settings => self.settings.as_ref()?.rect,
            Resizable::Explorer => {
                let e = self.explorer.as_ref().filter(|e| !e.minimized && e.restore.is_none())?;
                e.rect
            }
        };
        cursor::frame_hit(rect, x, y, cursor::BORDER, cursor::CORNER)
    }

    /// Start resizing `target` if the press is on its border.
    fn begin_resize(&mut self, target: Resizable, x: i32, y: i32) -> bool {
        let Some(hit) = self.resize_hit(target, x, y) else {
            return false;
        };
        let start = match target {
            Resizable::Settings => self.settings.as_ref().map(|w| w.rect),
            Resizable::Explorer => self.explorer.as_ref().map(|e| e.rect),
        };
        let Some(start) = start else {
            return false;
        };
        self.resize = Some(Resize { target, hit, start, from: (x, y) });
        true
    }

    fn resize_to(&mut self, resize: Resize, x: i32, y: i32) {
        let (dx, dy) = (x - resize.from.0, y - resize.from.1);
        let work = Rect::new(0, 0, self.screen.0, self.screen.1 - TASKBAR_HEIGHT);
        match resize.target {
            Resizable::Settings => {
                if let Some(window) = self.settings.as_mut() {
                    let rect = cursor::resized(resize.start, resize.hit, dx, dy, settings::MIN_SIZE);
                    window.set_rect(keep_caption(rect, work));
                }
            }
            Resizable::Explorer => {
                if let Some(explorer) = self.explorer.as_mut() {
                    let rect = cursor::resized(resize.start, resize.hit, dx, dy, EXPLORER_MIN);
                    explorer.rect = keep_caption(rect, work);
                    let visible = self.explorer.as_ref().map(|e| self.visible_rows(e)).unwrap_or(1);
                    if let Some(explorer) = self.explorer.as_mut() {
                        let max = explorer.entries.len().saturating_sub(visible);
                        explorer.scroll = explorer.scroll.min(max);
                    }
                }
            }
        }
    }

    /// The pointer's shape the shell shows at a point: None where a
    /// program's window is in front (its own cursor shows). `program_hit`
    /// says whether a program's window is under the pointer.
    pub fn cursor(&self, x: i32, y: i32, program_hit: bool) -> Option<Shape> {
        if self.secure_shown() {
            return Some(Shape::Arrow);
        }
        if let Some(shape) = self.capture_cursor(x, y) {
            return Some(shape);
        }
        let free = self.dialog.is_none() && !self.menu.as_ref().is_some_and(|m| m.menu.contains(x, y));
        let viewer = self.viewer_cursor(x, y).filter(|_| free);
        if let Some(shape) = viewer.filter(|_| self.viewer.over_markup) {
            return Some(shape);
        }
        if let Some(shape) = self.markup_cursor(x, y).filter(|_| free) {
            return Some(shape);
        }
        if let Some(shape) = viewer {
            return Some(shape);
        }
        if let Some(resize) = &self.resize {
            return Some(Shape::for_hit_test(resize.hit).unwrap_or(Shape::Arrow));
        }
        if self.captured || self.dialog.is_some() || self.menu.as_ref().is_some_and(|m| m.menu.contains(x, y)) {
            return Some(Shape::Arrow);
        }
        let border = |target| self.resize_hit(target, x, y).and_then(Shape::for_hit_test).unwrap_or(Shape::Arrow);
        if y >= self.screen.1 - TASKBAR_HEIGHT || self.taskmgr.as_ref().is_some_and(|w| w.rect.contains(x, y)) {
            return Some(Shape::Arrow);
        }
        match self.shell_window_at(x, y, program_hit) {
            Some(ShellWindow::Settings) => return Some(border(Resizable::Settings)),
            Some(ShellWindow::Explorer) => return Some(border(Resizable::Explorer)),
            None => {}
        }
        if program_hit {
            return None;
        }
        Some(Shape::Arrow)
    }

    /// Pointer motion; returns whether the shell consumed it.
    pub fn pointer_move(&mut self, x: i32, y: i32) -> bool {
        if self.text_box_drag(x) {
            return true;
        }
        if let Some(changed) = self.field_menu_hover(x, y) {
            return changed;
        }
        if self.secure_shown() {
            return false;
        }
        if let Some(changed) = self.capture_move(x, y) {
            return changed;
        }
        let over_free = self.dialog.is_none() && self.menu.is_none() && !self.launcher_open();
        let viewer_free = over_free && !(self.screenshots.markup.as_ref().is_some_and(|e| e.rect.contains(x, y)) && !self.viewer.over_markup);
        let markup_free = over_free && !(self.viewer.window.as_ref().is_some_and(|v| v.rect.contains(x, y)) && self.viewer.over_markup);
        if let Some(changed) = self.viewer_move(x, y, viewer_free) {
            return changed;
        }
        if let Some(changed) = self.markup_move(x, y, markup_free) {
            return changed;
        }
        if self.launcher_open() {
            return self.launcher_move(x, y);
        }
        if self.clip_open() {
            return self.clip_move(x, y);
        }
        if self.panel_move(x, y) {
            return true;
        }
        if self.centre_move(x, y) {
            return true;
        }
        if self.notice_move(x, y) {
            return true;
        }
        // An icon of the notification area dragged (#500).
        if self.overflow_move(x, y) {
            return true;
        }
        // Tooltips over the notification area (and the grid of hidden
        // icons).
        let over_tray = self.tray_rect().contains(x, y) || self.overflow_grid().is_some_and(|(r, _)| r.contains(x, y));
        let previous = self.hover_target();
        self.hover = over_tray.then_some((x, y));
        self.program_icon_hover(x, y);
        if self.hover_target() != previous {
            return true;
        }
        if let Some(changed) = self.file_drag_move(x, y) {
            return changed;
        }
        if let Some((from_x, from_y, moving)) = &mut self.zip_drag {
            if !*moving && ((x - *from_x).abs() > 4 || (y - *from_y).abs() > 4) {
                *moving = true;
            }
            if *moving {
                return true;
            }
        }
        let screen = self.screen;
        if let Some(resize) = self.resize {
            self.resize_to(resize, x, y);
            return true;
        }
        if self.settings.as_mut().is_some_and(|window| window.drag_to(x, y, screen)) {
            return true;
        }
        if self.taskmgr.as_mut().is_some_and(|window| window.drag_to(x, y, screen)) {
            return true;
        }
        if let Some((grab_x, grab_y)) = self.drag {
            if let Some(explorer) = self.explorer.as_mut() {
                let (w, h) = (explorer.rect.width(), explorer.rect.height());
                let left = (x - grab_x).clamp(-w + 40, screen.0 - 40);
                let top = (y - grab_y).clamp(0, screen.1 - TASKBAR_HEIGHT - CAPTION);
                explorer.rect = Rect::sized(left, top, w, h);
            }
            return true;
        }
        if let Some(open) = &mut self.menu {
            if let MenuOwner::Bar(index) = open.owner {
                if let Some(other) = self.bar_rects().iter().position(|r| r.contains(x, y)) {
                    if other != index {
                        self.open_menu(MenuOwner::Bar(other), None, false);
                    }
                    return true;
                }
            }
            if let Some(open) = &mut self.menu {
                open.menu.hover(x, y);
            }
            return true;
        }
        self.captured
    }

    pub fn wheel(&mut self, x: i32, y: i32, lines: i32) -> bool {
        if self.secure_shown() || self.capturing() {
            return false;
        }
        // Alt+Tab's switcher, over everything: on to the next window.
        if self.switcher_wheel(lines) {
            return true;
        }
        if self.launcher_wheel(lines) || self.clip_wheel(lines) {
            return true;
        }
        // The picture viewer and the markup window: their zoom (#616, #631).
        if self.dialog.is_none() && self.menu.is_none() {
            if let Some(changed) = self.top_window_wheel(x, y, lines) {
                return changed;
            }
        }
        if self.speaker_wheel(x, y, lines) {
            return true;
        }
        // The files in the way, compared.
        if let Some(Dialog { kind: DialogKind::Conflict(ask), rect, .. }) = &mut self.dialog {
            if rect.contains(x, y) {
                ask.wheel(lines);
                return true;
            }
        }
        // The clock's panel: the months.
        if self.quick.as_mut().is_some_and(|q| q.wheel(x, y, lines)) {
            return true;
        }
        if self.centre_wheel(x, y, lines) {
            return true;
        }
        if let Some(page) = self.settings.as_mut().filter(|w| w.section == settings::Section::Notifications && w.rect.contains(x, y)).and_then(|w| w.notifications.as_mut()) {
            page.wheel(lines);
            return true;
        }
        if let Some(window) = self.taskmgr.as_mut().filter(|w| w.rect.contains(x, y)) {
            window.wheel(lines);
            return true;
        }
        // Settings -> Keyboard: the user's layouts (#711).
        if let Some(page) = self.settings.as_mut().filter(|w| w.section == settings::Section::Keyboard).and_then(|w| w.keyboard.as_mut()).filter(|p| p.rect.contains(x, y)) {
            page.wheel(lines);
            return true;
        }
        if let Some(page) = self.settings.as_mut().filter(|w| w.section == settings::Section::Apps).and_then(|w| w.apps.as_mut()).filter(|p| p.rect.contains(x, y)) {
            page.wheel(lines);
            return true;
        }
        if let Some(page) = self.settings.as_mut().filter(|w| w.section == settings::Section::Display).and_then(|w| w.display.as_mut()).filter(|p| p.list_rect().contains(x, y)) {
            page.wheel(lines);
            return true;
        }
        if let Some(page) = self.settings.as_mut().filter(|w| w.section == settings::Section::Personalise).and_then(|w| w.personalise.as_mut()).filter(|p| p.chooser.is_some() && p.list_rect().contains(x, y)) {
            page.wheel(lines);
            return true;
        }
        if let Some(page) = self.settings.as_mut().filter(|w| w.section == settings::Section::DateTime).and_then(|w| w.datetime.as_mut()).filter(|p| p.scroll_rect().contains(x, y)) {
            page.wheel(lines);
            return true;
        }
        let shown = self.settings.as_mut().filter(|w| w.section == settings::Section::Firewall).and_then(|w| w.firewall.as_mut());
        if let Some(panel) = shown.filter(|p| p.list_rect().contains(x, y)) {
            panel.wheel(lines);
            return true;
        }
        let Some(e) = &self.explorer else {
            return false;
        };
        if !e.rect.contains(x, y) || self.focus != Focus::Explorer {
            return false;
        }
        let max = e.entries.len().saturating_sub(self.visible_rows(e)) as i32;
        if let Some(explorer) = self.explorer.as_mut() {
            explorer.scroll = (explorer.scroll as i32 - lines * 3).clamp(0, max) as usize;
        }
        true
    }

    fn dialog_choice(&mut self, choice: DialogButton) {
        let Some(dialog) = self.dialog.take() else {
            return;
        };
        match (dialog.kind, choice) {
            (DialogKind::Confirm(Confirmed::Delete(path)), DialogButton::Yes) => {
                self.bin.last.clear();
                self.delete_confirmed(path);
                self.viewer_sync();
            }
            (DialogKind::Confirm(Confirmed::DeleteForever(paths)), DialogButton::Yes) => {
                for path in paths {
                    self.delete_forever(path);
                    if self.dialog.is_some() {
                        break;
                    }
                }
                self.viewer_sync();
            }
            (DialogKind::Confirm(Confirmed::ShutDown), DialogButton::Yes) => self.quit = true,
            (DialogKind::Confirm(Confirmed::Restart), DialogButton::Yes) => self.restart = true,
            (DialogKind::Confirm(Confirmed::Elevate(operation, path)), DialogButton::Yes) => {
                self.elevate_then(Pending::Explorer(operation), "File Operation", &path)
            }
            (DialogKind::Run(run), DialogButton::Ok) => self.run_command(&run.edit.text, false),
            (DialogKind::ChooseUrl(chooser), DialogButton::Ok) => self.open_chosen_url(&chooser),
            (DialogKind::Confirm(Confirmed::DeleteAll(paths)), DialogButton::Yes) => {
                self.bin.last.clear();
                for path in paths {
                    self.delete_confirmed(path);
                    if self.dialog.is_some() {
                        break;
                    }
                }
            }
            (DialogKind::SaveAs { from, edit, picture }, DialogButton::Ok) => self.save_screenshot_as(from, &edit.text, picture),
            (DialogKind::Extract { zip, edit }, DialogButton::Ok) => {
                let dest = compressed::parse_location(&edit.text);
                self.extract(ExtractRequest { zip, pick: None, dest, after: After::Explore });
            }
            (DialogKind::Conflict(ask), DialogButton::Ok) => {
                if ask.can_continue() {
                    self.conflict_answered(*ask, None);
                } else {
                    // Continue waits for a choice for every file.
                    self.show_conflict(*ask);
                }
            }
            // Cancelled: nothing done; a program's drop is let go of.
            (DialogKind::Conflict(ask), _) => {
                if let Some(id) = ask.op.drop {
                    crate::win32::dragdrop::shell_drop_done(id);
                }
            }
            (DialogKind::Overwrite, choice) => self.answer_job(match choice {
                DialogButton::Replace => archive::Answer::Replace,
                DialogButton::ReplaceAll => archive::Answer::ReplaceAll,
                DialogButton::Skip => archive::Answer::Skip,
                _ => archive::Answer::Cancel,
            }),
            // Allowing what changes the computer takes an administrator.
            (DialogKind::Prompt(request), DialogButton::Choice(0)) if request.kind == prompt::Kind::Change => {
                let program = request.app_path.clone();
                self.elevate_then(Pending::Answer(request), "OTW Firewall", &program)
            }
            (DialogKind::Prompt(request), DialogButton::Choice(choice)) => self.answer_prompt(request.id, choice),
            (DialogKind::Hung(pid), DialogButton::Choice(0)) => self.end_processes(vec![pid], true),
            (DialogKind::Hung(pid), _) => self.waited.push(pid),
            (DialogKind::Confirm(Confirmed::Show(path)), DialogButton::Yes) => self.open_path(path, 0),
            (DialogKind::Confirm(Confirmed::EndTree(pid)), DialogButton::Yes) => {
                let tree = crate::win32::procs::tree(pid, &crate::win32::procs::snapshot());
                self.end_processes(tree, true);
            }
            _ => {}
        }
    }

    /// A key press. Returns whether the shell consumed it; when a program
    /// has the focus, only shell-wide keys are taken.
    pub fn key(&mut self, key: Key, mods: Mods) -> bool {
        // A text box's caret shows at once, its blink begun again (#647).
        self.caret_restart();
        if let Some(screen) = &self.power {
            let choice = screen.key(key, mods);
            return self.power_chosen(choice);
        }
        // A text box's menu takes the keys while open; the menu key or
        // Shift+F10 in a text box opens it.
        if self.field_menu_key(key, mods) {
            return true;
        }
        if let Some(screen) = &mut self.elevation {
            let request = screen.key(key, mods);
            self.elevation_request(request);
            return true;
        }
        // Win+Space (Win+Shift+Space: back): the next keyboard layout,
        // the log-on screen too (#505).
        if mods.logo && key == Key::Char(' ') && self.power.is_none() {
            return self.layout_hotkey(mods.shift);
        }
        if let Some(login) = &mut self.login {
            let request = login.key(key, mods);
            return self.login_request(request);
        }
        // Settings, Launcher recording a shortcut takes every key, the
        // shell's own shortcuts too (they are what it is told about, #589).
        if self.recording_hotkey() {
            self.settings_key(key, mods);
            return true;
        }
        // The screenshot overlay takes every key; the screenshot keys
        // (Print Screen, Win+Shift+S) are the shell's whoever has the
        // keyboard.
        if let Some(changed) = self.capture_key_in(key, mods) {
            return changed;
        }
        if self.screenshot_key(key, mods) {
            return true;
        }
        // The launcher's shortcut, whoever has the keyboard; and every
        // key while it is open.
        if self.launcher_takes_key(key, mods) {
            return true;
        }
        // Clipboard history's panel (Win+V) takes every key while open.
        if self.clip_takes_key(key, mods) {
            return true;
        }
        // Esc ends the shell's drag of files, nothing dropped (#704).
        if key == Key::Escape && !mods.ctrl && self.cancel_file_drag() {
            return true;
        }
        // The logo key's shortcuts, whoever has the keyboard.
        if mods.logo && key != Key::Logo {
            return self.logo_shortcut(key, mods);
        }
        if self.dialog.is_some() || self.menu.is_some() {
            self.quick = None;
            self.tray_focus = None;
            self.close_centre();
            self.notify.banner_focus = None;
        }
        let system_key = key == Key::Logo || (key == Key::Escape && mods.ctrl);
        if self.notify.centre.is_some() && !system_key {
            return self.centre_key(key, mods);
        }
        if self.notify.has_keyboard() && !system_key {
            return self.banner_key(key, mods);
        }
        if self.quick.is_some() && !system_key {
            return self.panel_key(key, mods);
        }
        if (self.overflow_open() || self.overflow.drag.is_some()) && !system_key {
            return self.overflow_key(key, mods);
        }
        if self.tray_focus.is_some() && !system_key {
            return self.tray_key(key, mods);
        }
        // Ctrl+Shift+Esc: Task Manager, whoever has the keyboard.
        if key == Key::Escape && mods.ctrl && mods.shift {
            self.open_task_manager();
            return true;
        }
        if key == Key::Logo || (key == Key::Escape && mods.ctrl) {
            self.quick = None;
            self.tray_focus = None;
            self.close_centre();
            self.notify.banner_focus = None;
            if self
                .menu
                .as_ref()
                .is_some_and(|m| m.owner == MenuOwner::Start)
            {
                self.menu = None;
            } else if self.dialog.is_none() {
                self.open_menu(MenuOwner::Start, None, false);
            }
            return true;
        }
        // Ctrl+Shift+Enter in Run: as administrator.
        if key == Key::Enter && mods.ctrl && mods.shift {
            if let Some(Dialog { kind: DialogKind::Run(run), .. }) = &self.dialog {
                let text = run.edit.text.clone();
                self.dialog = None;
                self.run_command(&text, true);
                return true;
            }
        }
        if self.conflict_key(key) {
            return true;
        }
        if let Some(dialog) = &mut self.dialog {
            let choice = match (&mut dialog.kind, key) {
                (DialogKind::Hung(_), Key::Enter | Key::Escape) => Some(DialogButton::Choice(1)),
                // (Its buttons' underlined letters, #872: reached by key,
                // it is answered by key.)
                (DialogKind::Hung(_), Key::Char('c' | 'C')) => Some(DialogButton::Choice(0)),
                (DialogKind::Hung(_), Key::Char('w' | 'W')) => Some(DialogButton::Choice(1)),
                (DialogKind::Stopped, Key::Enter | Key::Escape) => Some(DialogButton::Choice(0)),
                (_, Key::Enter) => Some(match dialog.kind {
                    DialogKind::Confirm(_) => DialogButton::Yes,
                    DialogKind::Prompt(_) => DialogButton::Choice(0),
                    DialogKind::Overwrite => DialogButton::Replace,
                    _ => DialogButton::Ok,
                }),
                (DialogKind::Overwrite | DialogKind::Extract { .. } | DialogKind::SaveAs { .. } | DialogKind::ChooseUrl(_), Key::Escape) => Some(DialogButton::Cancel),
                (DialogKind::ChooseUrl(chooser), key) => {
                    chooser.key(key);
                    None
                }
                (DialogKind::Extract { edit, .. } | DialogKind::SaveAs { edit, .. }, key) => {
                    edit.key(key, mods);
                    None
                }
                (DialogKind::Prompt(_), Key::Escape) => Some(DialogButton::Choice(1)),
                (DialogKind::Message, Key::Escape) => Some(DialogButton::Ok),
                (DialogKind::Confirm(_), Key::Escape | Key::Char('n') | Key::Char('N')) => {
                    Some(DialogButton::No)
                }
                (DialogKind::Confirm(_), Key::Char('y') | Key::Char('Y')) => {
                    Some(DialogButton::Yes)
                }
                (DialogKind::Confirm(Confirmed::Elevate(..)), Key::Char('c') | Key::Char('C')) => Some(DialogButton::Yes),
                (DialogKind::Run(run), key) => (!run.key(key, mods)).then_some(DialogButton::Cancel),
                _ => None,
            };
            if let Some(choice) = choice {
                self.dialog_choice(choice);
            }
            return true;
        }
        if self.job_shown() {
            if key == Key::Escape {
                self.cancel_job();
            }
            return true;
        }
        if let Some(open) = self.menu.as_ref().filter(|m| m.owner == MenuOwner::Start) {
            // Ctrl+Shift+Enter: the highlighted program as administrator.
            if key == Key::Enter && mods.ctrl && mods.shift {
                match open.menu.hot_command() {
                    Some(Command::Open(path)) => {
                        self.menu = None;
                        self.run_as_admin(path);
                        return true;
                    }
                    Some(Command::RunText(text)) => {
                        self.menu = None;
                        self.run_command(&text, true);
                        return true;
                    }
                    _ => {}
                }
            }
            if !mods.ctrl && !mods.alt {
                let mut query = open.menu.search.clone();
                let edited = match key {
                    Key::Char(ch) => {
                        query.push(ch);
                        true
                    }
                    Key::Backspace => query.pop().is_some(),
                    _ => false,
                };
                if edited {
                    self.open_start(query);
                    return true;
                }
                if key == Key::Backspace {
                    return true;
                }
            }
        }
        if let Some(open) = &mut self.menu {
            let outcome = if key == Key::F10 || (key == Key::Char(' ') && mods.alt) {
                Outcome::Dismiss
            } else {
                open.menu.key(key)
            };
            self.menu_outcome(outcome);
            return true;
        }
        if self.viewer_focused() {
            return self.viewer_key(key, mods);
        }
        if self.markup_focused() {
            return self.markup_key(key, mods);
        }
        if self.taskmgr_focus && self.taskmgr.is_some() {
            self.task_manager_key(key, mods);
            return true;
        }
        if self.settings.is_some() && self.focus == Focus::Settings {
            self.settings_key(key, mods);
            return true;
        }
        if let Some(rename) = &mut self.rename {
            match key {
                Key::Enter => self.commit_rename(),
                Key::Escape => self.rename = None,
                key => {
                    rename.edit.key(key, mods);
                }
            }
            return true;
        }
        let place = match self.focus {
            Focus::Program => return false,
            Focus::Explorer if self.explorer_visible() => Place::Explorer,
            _ => Place::Desktop,
        };
        // Shift+Delete deletes for good; Ctrl+Z puts back what the last
        // delete put in the Recycle Bin (#586).
        if key == Key::Delete && mods.shift && !mods.ctrl && !mods.alt {
            self.ask_delete(place, true);
            return true;
        }
        if matches!(key, Key::Char('z' | 'Z')) && mods.ctrl && !mods.alt && !mods.shift {
            return self.undo_delete();
        }
        // Shortcut keys shared by the desktop and folder windows.
        let command = match (key, mods.ctrl, mods.alt, mods.shift) {
            (Key::Enter, _, true, _) => Some(Command::Properties),
            (Key::Enter, ..) => Some(Command::OpenSelection),
            (Key::Delete, ..) => Some(Command::Delete),
            (Key::F2, ..) => Some(Command::Rename),
            (Key::F5, ..) => Some(Command::Refresh),
            (Key::Char('c') | Key::Char('C'), true, ..) => Some(Command::Copy),
            (Key::Char('x') | Key::Char('X'), true, ..) => Some(Command::Cut),
            (Key::Char('v') | Key::Char('V'), true, ..) => Some(Command::Paste),
            (Key::Char('a') | Key::Char('A'), true, ..) => Some(Command::SelectAll),
            (Key::F4, _, true, _) => Some(if place == Place::Explorer {
                Command::Close
            } else {
                Command::ShutDown
            }),
            (Key::Backspace, ..) if place == Place::Explorer => Some(Command::Up),
            _ => None,
        };
        if let Some(command) = command {
            self.execute(command, place);
            self.ensure_visible();
            return true;
        }
        if key == Key::Apps || (key == Key::F10 && mods.shift) {
            self.open_menu(MenuOwner::Context(place), None, false);
            return true;
        }
        if place == Place::Explorer {
            if key == Key::Char(' ') && mods.alt {
                self.open_menu(MenuOwner::Window, None, true);
                return true;
            }
            if key == Key::F10 && !mods.shift {
                self.open_menu(MenuOwner::Bar(0), None, false);
                return true;
            }
            if let (Key::Char(ch), true) = (key, mods.alt) {
                if let Some(index) = BAR_MENUS.iter().position(|label| {
                    label
                        .to_ascii_lowercase()
                        .contains(&format!("&{}", ch.to_ascii_lowercase()))
                }) {
                    self.open_menu(MenuOwner::Bar(index), None, true);
                }
                return true;
            }
        }
        self.navigate(place, key, mods);
        true
    }

    fn navigate(&mut self, place: Place, key: Key, mods: Mods) {
        let (count, current, page, column) = match place {
            Place::Desktop => (
                self.icons.len(),
                self.desktop_selected,
                self.rows_per_column(),
                self.rows_per_column(),
            ),
            Place::Explorer => {
                let e = self.explorer.as_ref().unwrap();
                (e.entries.len(), e.selected, self.visible_rows(e), 0)
            }
        };
        if count == 0 || mods.ctrl || mods.alt {
            return;
        }
        let last = count - 1;
        let at = current.unwrap_or(0);
        let target = match key {
            Key::Down => current.map_or(0, |i| (i + 1).min(last)),
            Key::Up => at.saturating_sub(1),
            Key::Right if column > 0 => current.map_or(0, |i| (i + column).min(last)),
            Key::Left if column > 0 => at.saturating_sub(column),
            Key::Home => 0,
            Key::End => last,
            Key::PageDown => (at + page).min(last),
            Key::PageUp => at.saturating_sub(page),
            Key::Char(ch) => {
                // The next name starting with the letter, without case or
                // accents (`fold`: "z" goes to "Żółw", "e" to "ÉCOLE").
                let typed = ch.to_string();
                let names: Vec<&str> = match place {
                    Place::Desktop => self.icons.iter().map(|i| i.label.as_str()).collect(),
                    Place::Explorer => self.explorer.as_ref().unwrap().entries.iter().map(|e| e.name.as_str()).collect(),
                };
                let found = (1..=count)
                    .map(|step| (at + step) % count)
                    .find(|&i| fold::starts_with(names[i], &typed).is_some());
                match found {
                    Some(index) => index,
                    None => return,
                }
            }
            _ => return,
        };
        match place {
            Place::Desktop => {
                self.desktop_selected = Some(target);
                self.desktop_marked.clear();
            }
            Place::Explorer => {
                if let Some(explorer) = self.explorer.as_mut() {
                    explorer.selected = Some(target);
                    explorer.marked.clear();
                }
                self.ensure_visible();
            }
        }
    }

    // ── Painting ─────────────────────────────────────────────────────────

    pub fn paint(&self, surface: &mut Surface, layer: Layer, tasks: &[Task]) {
        self.caret_phase();
        let clip = Region::from_rect(surface.bounds());
        let mut p = Painter {
            surface,
            clip,
            ox: 0,
            oy: 0,
            mirror: None,
        };
        if let Some(screen) = &self.power {
            // Over everything, programs' windows too.
            if layer == Layer::Top {
                screen.paint(&mut p, self.screen);
            }
            return;
        }
        if let Some(screen) = &self.elevation {
            // Over everything, programs' windows too.
            if layer == Layer::Top {
                screen.paint(&mut p, self.screen);
                self.paint_field_menu(&mut p);
            }
            return;
        }
        if let Some(login) = &self.login {
            // Over everything, programs' windows too.
            if layer == Layer::Top {
                login.paint(&mut p, self.screen);
                self.paint_login_layout(&mut p);
                self.paint_field_menu(&mut p);
                self.paint_layout_switcher(&mut p);
            }
            return;
        }
        match layer {
            Layer::Background => {
                self.paint_desktop(&mut p);
                let settings_behind = self.focus != Focus::Settings;
                let paint_settings = |p: &mut Painter<'_>| {
                    if let Some(window) = self.settings.as_ref().filter(|_| settings_behind) {
                        window.paint(p);
                    }
                };
                if self.settings_over_explorer {
                    if !self.foreground_explorer() {
                        self.paint_explorer(&mut p);
                    }
                    paint_settings(&mut p);
                } else {
                    paint_settings(&mut p);
                    if !self.foreground_explorer() {
                        self.paint_explorer(&mut p);
                    }
                }
            }
            Layer::Foreground => {
                if self.foreground_explorer() {
                    self.paint_explorer(&mut p);
                }
                if let Some(window) = self.settings.as_ref().filter(|_| self.focus == Focus::Settings) {
                    window.paint(&mut p);
                }
            }
            Layer::Top => {
                if let Some(window) = &self.taskmgr {
                    window.paint(&mut p, self.taskmgr_focus);
                }
                if self.viewer.over_markup {
                    self.paint_markup(&mut p);
                    self.paint_viewer(&mut p);
                } else {
                    self.paint_viewer(&mut p);
                    self.paint_markup(&mut p);
                }
                self.paint_taskbar(&mut p, tasks);
                self.paint_tray(&mut p);
                self.paint_panel(&mut p);
                self.paint_centre(&mut p);
                self.paint_notice(&mut p);
                if let Some(open) = self.menu.as_ref().filter(|m| m.owner != MenuOwner::Field) {
                    popup::paint(&mut p, &open.menu);
                }
                self.paint_job(&mut p);
                if let Some(dialog) = &self.dialog {
                    self.paint_dialog(&mut p, dialog);
                }
                // The launcher, over everything.
                self.paint_launcher(&mut p);
                // Clipboard history (Win+V).
                self.paint_clip_history(&mut p);
                // A text box's menu, over its box's owner.
                self.paint_field_menu(&mut p);
                // The screenshot overlay (or its countdown), over that.
                self.paint_capture(&mut p);
                // Win+Space's list of layouts, while the logo key is held.
                self.paint_layout_switcher(&mut p);
                // Alt+Tab's windows, while Alt is held.
                self.paint_switcher(&mut p);
            }
        }
    }

    fn paint_field_menu(&self, p: &mut Painter<'_>) {
        if let Some(open) = self.menu.as_ref().filter(|m| m.owner == MenuOwner::Field) {
            popup::paint(p, &open.menu);
        }
    }

    fn paint_desktop(&self, p: &mut Painter<'_>) {
        // The background, made for the screen when it changed.
        match &self.wallpaper_view {
            Some(view) if (view.width, view.height) == (p.surface.width, p.surface.height) && (p.ox, p.oy) == (0, 0) => {
                p.surface.pixels.copy_from_slice(&view.pixels);
            }
            _ => {
                let height = self.screen.1.max(1);
                for y in 0..self.screen.1 {
                    p.hline(0, self.screen.0, y, theme::desktop_shade(y, height));
                }
            }
        }
        let chosen = self.selected_indices(Place::Desktop);
        for (index, icon) in self.icons.iter().enumerate() {
            let cell = self.icon_cell(index);
            let selected = chosen.contains(&index);
            let lines = Self::label_lines(&icon.label);
            if selected {
                let hit = self.icon_hit(index);
                let bottom = cell.top + 38 + lines.len() as i32 * 13 + 4;
                theme::rounded(
                    p,
                    Rect::new(hit.left, hit.top, hit.right, bottom.min(hit.bottom)),
                    4,
                    if self.focus == Focus::Desktop {
                        theme::desktop_selection()
                    } else {
                        theme::desktop_selection_inactive()
                    },
                );
            }
            let (image, overlay) = match &icon.target {
                Target::Computer => (icons::builtin(Builtin::Computer), false),
                Target::Path(path) => self.icon_for(path, icon.is_dir, 32, 0),
            };
            let (ix, iy) = (cell.left + (CELL_WIDTH - 32) / 2, cell.top + 2);
            icons::draw(p, &image, ix, iy, 32, false);
            if overlay {
                icons::draw_shortcut_overlay(p, ix, iy, 32);
            }
            if self
                .rename
                .as_ref()
                .is_some_and(|r| r.place == Place::Desktop && r.index == index)
            {
                continue;
            }
            for (line_index, line) in lines.iter().enumerate() {
                let text = String::from(line);
                let width = glyphs::width(&text);
                let x = cell.left + (CELL_WIDTH - width) / 2;
                let y = cell.top + 38 + line_index as i32 * 13;
                // A shadow keeps labels readable on any background.
                p.utext(x + 1, y + 1, &text, 0x000000, false);
                p.utext(x, y, &text, theme::desktop_text(), false);
            }
        }
        if let Some(rename) = self.rename.as_ref().filter(|r| r.place == Place::Desktop) {
            self.paint_edit(p, rename, true);
        }
    }

    fn paint_edit(&self, p: &mut Painter<'_>, rename: &Rename, border: bool) {
        let Some(rect) = self.rename_rect(rename) else {
            return;
        };
        paint_edit_box(p, rect, &rename.edit, border);
    }

    /// A window's frame and caption, as the window system draws programs'
    /// windows: a one-pixel outline (the accent while in use), the caption
    /// the frame's colour, flat buttons.
    fn paint_frame(
        p: &mut Painter<'_>,
        r: Rect,
        caption: Rect,
        title: &str,
        icon: Option<&Bitmap>,
        active: bool,
        buttons: &[(Rect, u8)],
    ) {
        p.fill(r, theme::surface());
        let fill = theme::caption(active);
        p.fill(
            Rect::new(r.left, r.top, r.right, caption.bottom),
            fill,
        );
        p.outline(Rect::new(r.left + 1, r.top + 1, r.right - 1, r.bottom - 1), fill);
        p.outline(Rect::new(r.left + 2, r.top + 2, r.right - 2, r.bottom - 2), fill);
        p.outline(r, theme::frame_outline(active));
        let mut text_x = caption.left + 6;
        if let Some(icon) = icon {
            icons::draw(p, icon, caption.left + 2, caption.top + 1, 16, false);
            text_x = caption.left + 23;
        }
        let limit = buttons
            .iter()
            .map(|(rect, _)| rect.left)
            .min()
            .unwrap_or(caption.right);
        let shown = fit(title, limit - text_x - 6);
        p.utext(
            text_x,
            caption.top + (caption.height() - 13) / 2,
            &shown,
            theme::caption_text(active),
            false,
        );
        for (rect, glyph) in buttons {
            theme::caption_button(p, *rect, *glyph, active, false);
        }
    }

    fn paint_explorer(&self, p: &mut Painter<'_>) {
        self.paint_explorer_window(p, false);
    }

    /// The folder window; `minimized`: also while it is minimized, as it
    /// would look (Alt+Tab's picture of it, #870).
    fn paint_explorer_window(&self, p: &mut Painter<'_>, minimized: bool) {
        let Some(e) = self.explorer.as_ref().filter(|e| minimized || !e.minimized) else {
            return;
        };
        let volume = self.volume.as_ref();
        let active = self.focus == Focus::Explorer;
        let r = e.rect;
        let title = volume.map(|v| v.title(&e.path)).unwrap_or_default();
        Self::paint_frame(
            p,
            r,
            Self::caption_rect(e),
            &title,
            Some(&icons::builtin(Builtin::Folder)),
            active,
            &[
                (Self::close_rect(e), theme::GLYPH_CLOSE),
                (
                    Self::max_rect(e),
                    if e.restore.is_some() {
                        theme::GLYPH_RESTORE
                    } else {
                        theme::GLYPH_MAXIMIZE
                    },
                ),
                (Self::min_rect(e), theme::GLYPH_MINIMIZE),
            ],
        );
        // Menu bar.
        let hot_bar = match self.menu.as_ref().map(|m| m.owner) {
            Some(MenuOwner::Bar(index)) => Some(index),
            _ => None,
        };
        for (index, (rect, label)) in self.bar_rects().iter().zip(BAR_MENUS).enumerate() {
            if hot_bar == Some(index) {
                theme::rounded(p, *rect, 3, theme::menu_hot());
            }
            p.umnemonic(
                rect.left + 6,
                rect.top + 2,
                label,
                theme::text(),
            );
        }
        // Up button and address box.
        let up = Self::up_rect(e);
        let can_go_up = volume.and_then(|v| v.parent(&e.path)).is_some();
        theme::rounded(p, up, 3, theme::raised());
        let arrow = if can_go_up {
            theme::text()
        } else {
            theme::text_disabled()
        };
        let (ax, ay) = (up.left + up.width() / 2, up.top + 6);
        for i in 0..5 {
            p.pixel(ax - i, ay + i, arrow);
            p.pixel(ax + i, ay + i, arrow);
        }
        p.vline(ax, ay, ay + 11, arrow);
        p.utext(r.left + 40, up.top + 4, "Address", theme::text_dim(), false);
        let address = Self::address_rect(e);
        theme::rounded_box(p, address, 3, theme::well(), theme::border());
        let address_text = volume.map(|v| v.guest_path(&e.path)).unwrap_or_default();
        with_clip(p, address.inflate(-3, -2), |p| {
            icons::draw(
                p,
                &icons::builtin(if e.path.is_empty() {
                    Builtin::Drive
                } else {
                    Builtin::Folder
                }),
                address.left + 4,
                address.top + 2,
                16,
                false,
            );
            p.utext(
                address.left + 24,
                address.top + 4,
                &address_text,
                theme::text(),
                false,
            );
        });
        // List view.
        let list = Self::list_rect(e);
        p.fill(list, theme::well());
        p.hline(list.left, list.right, list.top, theme::border());
        let inner = list.inflate(-2, -2);
        let rows = self.rows_rect(e);
        let name_width = self.name_width(e);
        let header = Rect::new(inner.left, inner.top, rows.right, inner.top + ROW_HEIGHT);
        let columns = [
            ("Name", rows.left, rows.left + name_width),
            ("Size", rows.left + name_width, rows.left + name_width + 80),
            ("Type", rows.left + name_width + 80, rows.right),
        ];
        with_clip(p, inner, |p| {
            for (index, (label, left, _right)) in columns.into_iter().enumerate() {
                if index > 0 {
                    p.vline(left, header.top + 3, header.bottom - 3, theme::border());
                }
                p.utext(
                    left + 6,
                    header.top + 2,
                    label,
                    theme::text_dim(),
                    false,
                );
            }
            p.hline(header.left, header.right, header.bottom - 1, theme::border());
        });
        let chosen = self.selected_indices(Place::Explorer);
        with_clip(p, rows, |p| {
            for (row, index) in (e.scroll..e.entries.len()).enumerate() {
                let entry = &e.entries[index];
                let top = rows.top + row as i32 * ROW_HEIGHT;
                if top >= rows.bottom {
                    break;
                }
                let renaming = self
                    .rename
                    .as_ref()
                    .is_some_and(|r| r.place == Place::Explorer && r.index == index);
                let selected = chosen.contains(&index);
                if selected {
                    // The whole row is selected.
                    theme::rounded(
                        p,
                        Rect::new(rows.left, top, rows.right - 2, top + ROW_HEIGHT),
                        3,
                        if active {
                            theme::selection()
                        } else {
                            theme::selection_inactive()
                        },
                    );
                }
                let path = join(&e.path, &entry.name);
                let (icon, overlay) = self.icon_for(&path, entry.is_dir, 16, 0);
                icons::draw(p, &icon, rows.left + 3, top, 16, false);
                if overlay {
                    icons::draw_shortcut_overlay(p, rows.left + 3, top, 16);
                }
                let name = fit(&entry.name, name_width - 26);
                if !renaming {
                    p.utext(rows.left + 23, top + 2, &name, theme::text(), false);
                }
                let dim = if selected { theme::text() } else { theme::text_dim() };
                if !entry.is_dir {
                    let size = String::from(&size_text(entry.size));
                    p.utext(
                        rows.left + name_width + 74 - glyphs::width(&size),
                        top + 2,
                        &size,
                        dim,
                        false,
                    );
                }
                p.utext(
                    rows.left + name_width + 86,
                    top + 2,
                    &fit(&type_name(entry), rows.right - rows.left - name_width - 90),
                    dim,
                    false,
                );
            }
        });
        if let Some(rename) = self.rename.as_ref().filter(|r| r.place == Place::Explorer) {
            with_clip(p, rows, |p| self.paint_edit(p, rename, true));
        }
        if self.overflows(e) {
            let bar = self.scroll_rect(e);
            let visible = self.visible_rows(e) as u32;
            user::draw_scroll_bar(
                p,
                bar,
                true,
                0,
                e.entries.len() as i32 - 1,
                e.scroll as i32,
                visible,
            );
        }
        // Status bar.
        let status = Rect::new(
            r.left + 3,
            r.bottom - 3 - STATUS_BAR,
            r.right - 3,
            r.bottom - 3,
        );
        p.hline(status.left, status.right, status.top, theme::border());
        let left = Rect::new(
            status.left,
            status.top + 2,
            status.left + status.width() * 2 / 3,
            status.bottom,
        );
        let right = Rect::new(left.right + 2, status.top + 2, status.right, status.bottom);
        p.vline(right.left - 1, right.top + 2, right.bottom - 2, theme::border());
        let (count_text, size) = match e.selected.and_then(|i| e.entries.get(i)) {
            Some(_) if chosen.len() > 1 => (
                format!("{} object(s) selected", chosen.len()),
                size_text(chosen.iter().filter_map(|&i| e.entries.get(i)).map(|e| e.size).sum()),
            ),
            Some(entry) => (
                "1 object(s) selected".to_string(),
                if entry.is_dir {
                    String::new()
                } else {
                    size_text(entry.size)
                },
            ),
            None => (
                format!("{} object(s)", e.entries.len()),
                size_text(e.entries.iter().map(|e| e.size).sum()),
            ),
        };
        let count_text = if volume.is_some_and(|v| !v.writable()) || e.zip.is_some() {
            format!("{count_text} (read-only)")
        } else {
            count_text
        };
        with_clip(p, left.inflate(-2, -1), |p| {
            p.utext(
                left.left + 6,
                left.top + 2,
                &count_text,
                theme::text_dim(),
                false,
            );
        });
        with_clip(p, right.inflate(-2, -1), |p| {
            p.utext(
                right.left + 6,
                right.top + 2,
                &size,
                theme::text_dim(),
                false,
            );
        });
    }

    /// What the pointer rests on in the notification area: an icon, or the
    /// clock (`usize::MAX`).
    fn hover_target(&self) -> Option<usize> {
        let (x, y) = self.hover?;
        self.program_icon_at(x, y)
            .or_else(|| self.chevron_rect().is_some_and(|r| r.contains(x, y)).then_some(overflow::HOVER))
            .or_else(|| self.update_icon_rect().is_some_and(|r| r.contains(x, y)).then_some(usize::MAX - 1))
            .or_else(|| self.network_icon_rect().is_some_and(|r| r.contains(x, y)).then_some(usize::MAX - 2))
            .or_else(|| self.bluetooth_icon_rect().is_some_and(|r| r.contains(x, y)).then_some(bluetooth::TRAY_HOVER))
            .or_else(|| self.speaker_icon_rect().is_some_and(|r| r.contains(x, y)).then_some(sound::TRAY_HOVER))
            .or_else(|| self.microphone_icon_rect().is_some_and(|r| r.contains(x, y)).then_some(sound::MIC_HOVER))
            .or_else(|| self.layout_icon_rect().is_some_and(|r| r.contains(x, y)).then_some(layouts::TRAY_HOVER))
            .or_else(|| self.clock_rect().contains(x, y).then_some(usize::MAX))
            .or_else(|| self.bell_rect().is_some_and(|r| r.contains(x, y)).then_some(BELL_HOVER))
    }

    fn paint_tray(&self, p: &mut Painter<'_>) {
        let tray = self.tray_rect();
        if let Some(rect) = self.update_icon_rect() {
            icons::draw(p, &icons::builtin(Builtin::Update), rect.left, rect.top, 16, false);
        }
        if let (Some(rect), Some(shown)) = (self.network_icon_rect(), self.network_icon()) {
            icons::draw(p, &icons::network(shown, crate::platform::wifi::status().present), rect.left, rect.top, 16, false);
        }
        self.paint_bluetooth_icon(p);
        self.paint_speaker_icon(p);
        self.paint_microphone_icon(p);
        self.paint_layout_icon(p);
        self.paint_bell(p);
        self.paint_chevron(p);
        self.paint_bar_icons(p);
        self.paint_overflow(p);
        self.clock_shown.set(Some(self.clock_now()));
        let local = crate::win32::clock::local_now();
        let clock_rect = self.clock_rect();
        let format = self.clock_format();
        let shown = clock::taskbar_clock(&local, &format, &self.clock_prefs(), clock_rect.height());
        let time = String::from(&shown.time);
        if shown.two_lines {
            let date = String::from(shown.date.as_deref().unwrap_or_default());
            let top = clock_rect.top + (clock_rect.height() - 2 * clock::TASKBAR_LINE) / 2;
            let right = clock_rect.right - 8;
            p.utext(right - glyphs::width(&time), top, &time, theme::text(), true);
            p.utext(right - glyphs::width(&date), top + clock::TASKBAR_LINE, &date, theme::text_dim(), false);
        } else {
            let y = clock_rect.top + (clock_rect.height() - 13) / 2;
            let time_x = clock_rect.right - 8 - glyphs::width(&time);
            p.utext(time_x, y, &time, theme::text(), true);
            if let Some(date) = &shown.date {
                let date = String::from(date);
                p.utext(time_x - 10 - glyphs::width(&date), y, &date, theme::text_dim(), false);
            }
        }

        // Tooltip: the icon's tip, or the date (and the other clocks) over
        // the clock (not over a program's icon just clicked: its menu
        // shows instead; none while the notification centre is open over
        // that corner).
        let tip = match self.hover_target().filter(|t| self.tray_popup_clicked != Some(*t) && self.notify.centre.is_none()) {
            Some(usize::MAX) => self.tray_tip(tray::TrayIcon::Clock),
            Some(BELL_HOVER) => self.bell_tip(),
            Some(index) if index == usize::MAX - 1 => self.updates.attention().unwrap_or_default(),
            Some(index) if index == usize::MAX - 2 => self.network_tip(),
            Some(bluetooth::TRAY_HOVER) => bluetooth::tray_tip(),
            Some(sound::TRAY_HOVER) => crate::audio::mixer::with(|m| sound::tray_tip(m.volume, m.muted)),
            Some(sound::MIC_HOVER) => self.mic_seen.tip(),
            Some(layouts::TRAY_HOVER) => layouts::tip(self.layouts.active()),
            // (Not over its own grid.)
            Some(overflow::HOVER) if !self.overflow_open() => overflow::NAME.to_owned(),
            Some(overflow::HOVER) => String::new(),
            // (A program that draws its own: none.)
            Some(index) => self
                .tray
                .get(index)
                .filter(|item| !item.own_tip)
                .map(|item| item.tip.clone())
                .unwrap_or_default(),
            None => String::new(),
        };
        // The icon with the keyboard (Win+B): a ring, and its tip.
        let focused = self.overflow_focused().or_else(|| self.tray_focus.and_then(|icon| Some((self.tray_tip(icon), self.tray_icon_rect_of(icon)?))));
        if let Some((_, rect)) = &focused {
            panel::ring(p, *rect, panel::Scale::NORMAL);
        }
        // Above the icon in the grid of hidden icons, else the taskbar.
        let tip_top = match &focused {
            Some((_, rect)) => rect.top.min(tray.top),
            None => self.tip_top(tray.top),
        };
        let (tip, at) = match focused {
            Some((tip, rect)) => (tip, Some((rect.left + rect.width() / 2, rect.top))),
            // No tip over an open panel, nor while an icon is dragged.
            None if self.quick.is_some() || self.overflow.drag.is_some() => (String::new(), None),
            None => (tip, self.hover),
        };
        if let (false, Some((x, _))) = (tip.is_empty(), at) {
            // A line each.
            let lines: Vec<&str> = tip.split('\n').collect();
            let width = lines.iter().map(|l| glyphs::width(l)).max().unwrap_or(0) + 16;
            let height = 23 + 16 * (lines.len() as i32 - 1);
            let left = (x - width / 2).clamp(2, self.screen.0 - width - 2);
            let rect = Rect::sized(left, tip_top - 7 - height, width, height);
            theme::rounded_box(p, rect, 4, theme::raised(), theme::border());
            for (n, line) in lines.iter().enumerate() {
                p.utext(rect.left + 8, rect.top + 5 + 16 * n as i32, line, theme::text(), false);
            }
        }
        self.paint_overflow_over(p);
    }

    fn paint_taskbar(&self, p: &mut Painter<'_>, tasks: &[Task]) {
        let top = self.screen.1 - TASKBAR_HEIGHT;
        p.fill(
            Rect::new(0, top, self.screen.0, self.screen.1),
            theme::taskbar(),
        );
        p.hline(0, self.screen.0, top, theme::taskbar_edge());
        // The Menu button: four squares and its name.
        let start = self.start_rect();
        let open = self
            .menu
            .as_ref()
            .is_some_and(|m| m.owner == MenuOwner::Start);
        if open {
            theme::rounded(p, start, 4, theme::taskbar_active());
        }
        let (gx, gy) = (start.left + 9, start.top + start.height() / 2 - 5);
        for (dx, dy) in [(0, 0), (6, 0), (0, 6), (6, 6)] {
            p.fill(Rect::sized(gx + dx, gy + dy, 5, 5), theme::accent());
        }
        p.utext(
            start.left + 28,
            start.top + (start.height() - 13) / 2,
            "Menu",
            theme::text(),
            true,
        );

        let mut buttons: Vec<(String, bool, Bitmap)> = Vec::new();
        let mut flashing: Vec<bool> = Vec::new();
        if let Some(e) = &self.explorer {
            let title = self.volume.as_ref().map(|v| v.title(&e.path)).unwrap_or_default();
            buttons.push((
                title,
                self.focus == Focus::Explorer,
                icons::builtin(Builtin::Folder),
            ));
            flashing.push(false);
        }
        for task in tasks {
            // Its window's own icon, else its program's (#870).
            let program = self.window_icon(task.icon.as_ref(), &task.program, &task.path, 16);
            buttons.push((
                task.label.clone(),
                task.active && self.focus == Focus::Program,
                program,
            ));
            flashing.push(task.flashing);
        }
        // Each program has a window in use of its own; only the front one
        // (the last) is the window in use on the screen.
        if let Some(front) = buttons.iter().rposition(|(_, active, _)| *active) {
            for (index, button) in buttons.iter_mut().enumerate() {
                button.1 &= index == front;
            }
        }
        for (((label, active, icon), rect), flash) in buttons.iter().zip(self.task_rects(buttons.len())).zip(flashing) {
            if flash && !*active {
                // Wants the user's attention: lit until it is used.
                theme::rounded(p, rect, 4, theme::taskbar_flash());
                p.fill(Rect::new(rect.left + 4, rect.bottom - 2, rect.right - 4, rect.bottom), theme::taskbar_flash_line());
            } else if *active {
                theme::rounded(p, rect, 4, theme::taskbar_active());
                // The window in use: an accent line under its button.
                let mid = rect.left + rect.width() / 2;
                p.fill(
                    Rect::new(mid - 8, rect.bottom - 2, mid + 8, rect.bottom),
                    theme::accent(),
                );
            } else {
                // Running, not in use: a short grey line.
                let mid = rect.left + rect.width() / 2;
                p.fill(
                    Rect::new(mid - 3, rect.bottom - 2, mid + 3, rect.bottom),
                    theme::text_disabled(),
                );
            }
            icons::draw(
                p,
                icon,
                rect.left + 7,
                rect.top + (rect.height() - 16) / 2,
                16,
                false,
            );
            with_clip(p, rect.inflate(-3, 0), |p| {
                p.utext(
                    rect.left + 29,
                    rect.top + (rect.height() - 13) / 2,
                    &fit(label, rect.width() - 36),
                    if *active { theme::text() } else { theme::text_dim() },
                    false,
                );
            });
        }
    }

    /// The icon a program's window shows by on the taskbar and in
    /// Alt+Tab's switcher, `size` pixels (16, or 32): its own (`icon`:
    /// the small one and the large one), else its program's file's
    /// (`program`: its file name; `path`: its whole path), else the one
    /// every program without an icon has.
    fn window_icon(&self, icon: Option<&(Bitmap, Bitmap)>, program: &str, path: &str, size: i32) -> Bitmap {
        match icon {
            Some((small, large)) => if size <= 16 { small.clone() } else { large.clone() },
            None if program.is_empty() && path.is_empty() => icons::builtin(Builtin::Program),
            None => self.program_icon_sized(program, path, size),
        }
    }

    /// Icon of the running program, `size` pixels, read from its file:
    /// the one at `path` (its whole path, when known), else found by its
    /// file name in the system folder or the volume's root.
    fn program_icon_sized(&self, name: &str, path: &str, size: i32) -> Bitmap {
        let exists = |path: &VolPath| self.volume.as_ref().is_some_and(|v| v.exists(path));
        let whole = Some(volume::from_guest(path)).filter(|p| !p.is_empty() && exists(p));
        let path = whole.unwrap_or_else(|| {
            let path = join(&parse_path(setup::WINDOWS), name);
            if exists(&path) { path } else { vec![name.to_string()] }
        });
        self.icon_for(&path, false, size, 0).0
    }

    /// The URL chooser's programs (their icons and names, the one chosen
    /// highlighted) and its check box.
    fn paint_url_chooser(&self, p: &mut Painter<'_>, dialog: &Dialog, chooser: &url_chooser::Chooser) {
        let (left, top, right) = Self::chooser_area(dialog);
        for (index, (row, choice)) in chooser.rows(left, top, right).into_iter().zip(&chooser.choices).enumerate() {
            if index == chooser.selected {
                theme::rounded(p, row.inflate(0, -2), 4, theme::selection());
            }
            let program = parse_path(&crate::win32::assoc::split_command(&choice.command).0);
            let icon = self.icon_for(&program, false, 32, 0).0;
            icons::draw(p, &icon, row.left + 6, row.top + (row.height() - 32) / 2, 32, false);
            with_clip(p, row.inflate(-2, 0), |p| {
                p.utext(row.left + 48, row.top + (row.height() - 13) / 2, &choice.name, theme::text(), index == chooser.selected);
            });
        }
        let check = chooser.always_rect(left, top, right);
        let tick = Rect::sized(check.left, check.top + (check.height() - 14) / 2, 14, 14);
        if chooser.always {
            theme::rounded(p, tick, 3, theme::accent_strong());
            p.utext(tick.left + 3, tick.top, "x", 0xFFFFFF, true);
        } else {
            theme::rounded_box(p, tick, 3, theme::well(), theme::border());
        }
        p.umnemonic(tick.right + 8, check.top + (check.height() - 13) / 2, &chooser.always_label(), theme::text());
    }

    fn paint_dialog(&self, p: &mut Painter<'_>, dialog: &Dialog) {
        let r = dialog.rect;
        let caption = Rect::new(r.left + 3, r.top + 3, r.right - 3, r.top + 3 + CAPTION);
        Self::paint_frame(
            p,
            r,
            caption,
            &dialog.title,
            None,
            true,
            &[(Self::dialog_close_rect(dialog), theme::GLYPH_CLOSE)],
        );
        let mut y = r.top + 3 + CAPTION + 14;
        let prompt = matches!(dialog.kind, DialogKind::Prompt(_));
        for (index, line) in dialog.lines.iter().enumerate() {
            // A prompt's first line is its headline; the program's name
            // and path are quieter.
            let (color, bold) = match (prompt, index) {
                (true, 0) => (theme::text(), true),
                (true, _) if line.starts_with("Name: ") || line.starts_with("Path: ") => (theme::text_dim(), false),
                _ => (theme::text(), false),
            };
            p.utext(r.left + 16, y, line, color, bold);
            y += 15;
        }
        if prompt {
            // The accent bar of a security question.
            p.fill(Rect::new(r.left + 3, r.top + 3 + CAPTION, r.left + 6, r.bottom - 3), theme::accent());
        }
        if let DialogKind::Run(run) = &dialog.kind {
            let rect = Self::dialog_edit_rect(dialog);
            p.umnemonic(r.left + 16, rect.top + 4, "&Open:", theme::text());
            paint_edit_box(p, rect, &run.edit, false);
        }
        if let DialogKind::Extract { edit, .. } | DialogKind::SaveAs { edit, .. } = &dialog.kind {
            paint_edit_box(p, Self::dialog_edit_rect(dialog), edit, false);
        }
        if let DialogKind::ChooseUrl(chooser) = &dialog.kind {
            self.paint_url_chooser(p, dialog, chooser);
        }
        if let DialogKind::Conflict(ask) = &dialog.kind {
            let (left, top, right) = Self::chooser_area(dialog);
            ask.paint(p, left, top, right);
        }
        for (index, (button, rect)) in Self::dialog_buttons(dialog).into_iter().enumerate() {
            let label = Self::button_label(dialog, button);
            let label = label.as_str();
            // The default button is the accent; the others are quiet (a
            // Continue that waits for choices, greyed).
            let waiting = matches!(&dialog.kind, DialogKind::Conflict(ask) if button == DialogButton::Ok && !ask.can_continue());
            let default = index == 0 && !matches!(&dialog.kind, DialogKind::Conflict(ask) if ask.compare.is_none());
            let (fill, text) = if waiting {
                (theme::raised(), theme::text_disabled())
            } else if default {
                (theme::accent_strong(), 0xFFFFFF)
            } else {
                (theme::raised(), theme::text())
            };
            if default && !waiting {
                theme::rounded(p, rect, 4, fill);
            } else {
                theme::rounded_box(p, rect, 4, fill, theme::border());
            }
            let width = glyphs::mnemonic_width(label);
            let mut x = rect.left + (rect.width() - width) / 2;
            if matches!(&dialog.kind, DialogKind::Confirm(Confirmed::Elevate(..))) && button == DialogButton::Yes {
                icons::draw(p, &icons::builtin(Builtin::Shield), rect.left + 8, rect.top + (rect.height() - 16) / 2, 16, false);
                x = rect.left + 28 + (rect.width() - 28 - 6 - width) / 2;
            }
            p.umnemonic(x, rect.top + 5, label, text);
        }
        // The Run dialog's suggestions, over what is under its box.
        if let DialogKind::Run(run) = &dialog.kind {
            let rows = Self::run_list_rects(dialog);
            if let (Some(first), Some(last)) = (rows.first(), rows.last()) {
                let frame = Rect::new(first.left, first.top - 1, first.right, last.bottom + 1);
                theme::rounded_box(p, frame, 3, theme::raised(), theme::border());
                for (index, (row, text)) in rows.iter().zip(&run.list).enumerate() {
                    if run.picked == Some(index) {
                        p.fill(row.inflate(-1, 0), theme::selection());
                    }
                    with_clip(p, row.inflate(-2, 0), |p| {
                        p.utext(row.left + 5, row.top + 2, text, theme::text(), false);
                    });
                }
            }
        }
    }
}

/// A dark text box that has the keyboard: its text (a password's as
/// dots), the selection highlighted, the caret.
fn paint_edit_box(p: &mut Painter<'_>, rect: Rect, edit: &Edit, border: bool) {
    let radius = if border { 2 } else { 3 };
    theme::rounded_box(p, rect, radius, theme::well(), theme::accent());
    with_clip(p, rect.inflate(-2, -1), |p| edit.paint(p, &Look::boxed(rect), theme::text(), true));
}

#[cfg(test)]
mod tests;
