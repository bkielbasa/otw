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
mod admin;
pub mod apps;
pub mod account;
pub mod archive;
pub mod banner;
pub mod bluetooth;
pub mod bt_panel;
pub mod capture;
pub mod centre;
pub mod clock;
mod commands;
mod compressed;
mod conflict;
mod dialog_move;
mod dialog_under;
mod dragfiles;
pub use dragfiles::FileDrop;
pub mod datetime;
pub mod default_apps;
pub mod display;
mod dock;
pub mod edit;
pub mod elevate;
pub mod firewall;
pub mod fold;
pub mod fonts_page;
mod form;
mod geometry;
pub mod get_started;
pub mod glyphs;
pub mod icon_art;
pub mod icons;
pub mod install_page;
mod keys;
pub mod launch;
pub mod keyboard_page;
pub mod launcher;
pub mod layouts;
pub mod clip_history;
pub mod login;
mod logon;
pub mod markup;
mod menu_grid;
mod menus;
pub mod net_panel;
pub mod network;
pub mod night;
pub mod notice;
pub mod notifications;
pub mod notify_page;
pub mod notify_settings;
mod opening;
mod overflow;
mod painting;
pub mod panel;
pub mod personalise;
mod pointer;
pub mod popup;
pub mod power;
mod question;
pub mod quick;
pub mod recycle;
pub mod run;
pub mod screenshots;
pub mod search;
pub mod settings;
pub mod setup;
mod shell_programs;
pub mod sound;
pub mod startup;
pub mod switcher;
pub mod taskbar;
pub mod taskmgr;
pub mod cpu_share;
mod tasks;
pub mod test_bridge;
mod text_box;
mod tray;
pub mod tray_bridge;
pub mod update_repos;
pub mod updates;
pub mod open_with;
pub mod users;
pub mod viewer;
pub mod volume;
mod window_move;
pub use window_move::Moved;
mod window_picture;
pub mod wlan;
pub mod zoom;

use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    time::{Duration, Instant},
};

use crate::{
    shell::launch::{LaunchRequest, StartInfo},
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
use icons::{Art, Bitmap, Picture};
use popup::{Anchor, Command, Item, Menu, Outcome, Style};
use text_box::TextAt;
pub use text_box::ShellCaret;
use volume::{extension, join, parse_path, path_text, Entry, VolPath, Volume};

pub use crate::win32::user::{taskbar_height, TASKBAR_HEIGHT};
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
    /// The picture viewer's whole screen (#2442).
    F11,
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
#[derive(Clone, Debug, Default, PartialEq)]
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
    /// file's shows. (With its planes where OTW keeps them, #2111.)
    pub icon: Option<(icons::Shown, icons::Shown)>,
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
    /// The planes OTW keeps of its icon's handle, if any: `icon` is drawn
    /// by them, as DrawIconEx draws it (#2141).
    pub planes: Option<std::sync::Arc<crate::win32::user::icon_planes::IconPlanes>>,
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
    /// The Get started window (#2439).
    GetStarted,
    Program,
}

/// One of the shell's own windows among the programs' (not on top of
/// them, as Task Manager is).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ShellWindow {
    Explorer,
    Settings,
    GetStarted,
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

/// The folder window is laid out at 100 % (`area`: `rect` at 100 %, the
/// same top-left) and drawn at the shell's scale through `zoom` (#1802);
/// a point on the screen comes back through `point`.
impl Explorer {
    fn area(&self) -> Rect {
        panel::Scale::shell().logical(self.rect)
    }

    fn zoom(&self) -> user::Zoom {
        panel::Scale::shell().zoom(self.rect)
    }

    fn point(&self, x: i32, y: i32) -> (i32, i32) {
        self.zoom().unmap((x, y))
    }

    fn on_screen(&self, rect: Rect) -> Rect {
        self.zoom().rect(rect)
    }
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
    /// "How do you want to open this?": the Open with picker, for a file
    /// or link no program is chosen for (#593, #2441).
    OpenWith(open_with::Picker),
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
    /// On the screen. The dialog is laid out at 100 % in [`Dialog::area`]
    /// and drawn at `scale` through [`Dialog::zoom`] (#1802).
    rect: Rect,
    scale: panel::Scale,
    /// Held by its caption (`dialog_move`): where in it, from its corner.
    drag: Option<(i32, i32)>,
    /// The chosen button (`question`, #3012): its place among the
    /// dialog's, drawn in the accent, the one Enter and Space press.
    chosen: usize,
    /// In a box with a text field (Run, Extract all, Save as): whether
    /// that field has the keyboard (`false`: one of the buttons has it).
    edit_focused: bool,
    /// Whether a system prompt was looked at and takes keys and presses.
    guard: question::Guard,
}

impl Dialog {
    /// The dialog as it is laid out, at 100 % (#1802).
    fn area(&self) -> Rect {
        self.scale.logical(self.rect)
    }

    /// What draws [`Self::area`] over `rect`; none at 100 %.
    fn zoom(&self) -> user::Zoom {
        self.scale.zoom(self.rect)
    }

    /// A point on the screen in the dialog's 100 % layout.
    fn point(&self, x: i32, y: i32) -> (i32, i32) {
        self.zoom().unmap((x, y))
    }

    /// Where a part of the 100 % layout is on the screen.
    fn on_screen(&self, rect: Rect) -> Rect {
        self.zoom().rect(rect)
    }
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
    /// A taskbar button's menu or windows' list (its index, or
    /// `dock::MENU_BUTTON` and the rest), #1797.
    Dock(usize),
    /// A menu over the Menu button's Menu (a program's, the user's,
    /// power's), #1797.
    Grid,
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
    /// The shell's windows in the order they were used, the last first:
    /// how they are stacked under the programs' when none is in use.
    stacked: [ShellWindow; 3],
    /// The shell's window that was in use when the one in use now came
    /// over it (#2487, `leave_shell_window`).
    under: Option<ShellWindow>,
    /// The shell's window in use (the folder window, Settings) took the
    /// keyboard from a program's window, which gets it back when that
    /// window closes or is minimized (#1812).
    over_program: bool,
    /// A program's window the shell hands the keyboard to (the top window
    /// of the desktop's Z order when the folder window is minimized,
    /// #1846), for the desktop to activate ([`Shell::take_handoff`]).
    handoff: Option<(u32, u32)>,
    /// The shell's window that had the keyboard over a program's (Task
    /// Manager, the markup, the viewer) closed: the desktop hands the
    /// foreground on to the window that had it before (#2058,
    /// [`Shell::take_hand_on`]).
    hand_on: bool,
    menu: Option<OpenMenu>,
    dialog: Option<Dialog>,
    /// The dialogs that wait under the Menu or under the dialog a Menu
    /// command showed, the oldest first (`dialog_under`, #2297).
    dialogs_under: Vec<Dialog>,
    rename: Option<Rename>,
    clip: Option<Clip>,
    drag: Option<(i32, i32)>,
    /// One of the shell's windows being resized by a border.
    resize: Option<Resize>,
    /// The last pointer move carried a window along (`window_move`).
    window_moved: bool,
    /// The windows as last drawn, copied while the one held is only moved
    /// (`window_picture`).
    pictures: RefCell<window_picture::State>,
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
    search_index: RefCell<Option<search::Index>>,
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
    /// What installing OTW onto a disk needs from the system (none: OTW
    /// runs as a program on another system), and whether the desktop
    /// looked at offering it (#15).
    install_host: Option<Box<dyn install_page::Host>>,
    install_offer_looked: bool,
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
    /// The registry's changes looked at for a new browser or mail program
    /// to offer, and when it last changed (None: looked at since).
    default_apps_seen: (u64, Option<Instant>),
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
    /// The kernel's test bridge is on: its icon shows (#1787).
    test_bridge: bool,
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
    /// The taskbar's square program buttons (#1797).
    dock: dock::State,
    /// The Menu button's Menu, when open (#1797).
    grid: Option<menu_grid::state::Panel>,
    /// Get started (#2439): its window, and what it installs.
    get_started: get_started::State,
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
    /// Change the update repositories (#1769: who may replace the kernel).
    UpdateRepos(crate::update::repos::Change),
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
    wrap_sized(text, width, false, 13)
}

/// The same in the face nearest `size` pixels (a scaled 13, #1772).
fn wrap_sized(text: &str, width: i32, bold: bool, size: i32) -> Vec<String> {
    text.split('\n').flat_map(|paragraph| glyphs::wrap_by(paragraph, width, |t| glyphs::width_sized(t, bold, size))).collect()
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
    let narrowed = p.clip.intersect_rect(&p.device(rect));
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
            stacked: [ShellWindow::Settings, ShellWindow::Explorer, ShellWindow::GetStarted],
            under: None,
            over_program: false,
            handoff: None,
            hand_on: false,
            menu: None,
            dialog: None,
            dialogs_under: Vec::new(),
            rename: None,
            clip: None,
            drag: None,
            resize: None,
            window_moved: false,
            pictures: RefCell::default(),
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
            dock: dock::State::default(),
            grid: None,
            get_started: get_started::State::default(),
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
            install_host: None,
            install_offer_looked: false,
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
            default_apps_seen: (0, None),
            quick: None,
            quick_root: quick::View::Main,
            quick_return: None,
            bt_watch: bt_panel::Watcher::default(),
            tray_focus: None,
            overflow: Default::default(),
            volume_saver: sound::Saver::default(),
            mic_seen: sound::Mic::default(),
            test_bridge: false,
        };
        shell.refresh();
        shell.load_scale();
        shell.load_look();
        shell.load_access();
        shell.load_night();
        shell.load_fonts();
        shell.load_wallpaper();
        shell.restore_volume();
        shell.load_layouts();
        shell
    }

    /// The modifier keys held now (the host tells, before a click).
    pub fn set_modifiers(&mut self, mods: Mods) {
        self.mods = mods;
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
                explorer.rect = Rect::new(0, 0, width, height - taskbar_height());
            } else if let Some(explorer) = &mut self.explorer {
                let (w, h) = (
                    explorer.rect.width().min(width),
                    explorer.rect.height().min(height - taskbar_height()),
                );
                let x = explorer.rect.left.clamp(0, (width - w).max(0));
                let y = explorer
                    .rect
                    .top
                    .clamp(0, (height - taskbar_height() - h).max(0));
                explorer.rect = Rect::sized(x, y, w, h);
            }
            // The background is made again for the new size.
            self.render_wallpaper();
        }
    }

    /// Whether a program the user asked to start waits for
    /// [`Shell::take_launch`].
    pub fn launch_pending(&self) -> bool {
        // (Not Get started's helper, which has no window: #2487.)
        self.launch.is_some() || self.task_launches.iter().any(|r| !get_started::is_helper(&launch::command_line(&r.name, &r.arguments)))
    }

    /// The next program the user asked to start.
    pub fn take_launch(&mut self) -> Option<LaunchRequest> {
        self.launch.take().or_else(|| self.task_launches.pop_front())
    }

    /// The program's window (process, window) the shell handed the
    /// keyboard to, for the desktop to activate and give the foreground.
    pub fn take_handoff(&mut self) -> Option<(u32, u32)> {
        self.handoff.take()
    }

    /// Whether the shell's window in use over the programs closed and left
    /// the keyboard to them (#2058): the desktop hands the foreground on
    /// (`foreground::shell_window_gone`), as Windows does when the
    /// foreground window is destroyed. Once; and not when something of the
    /// shell's has the keyboard again by then (a box that came up in the
    /// same step, #2718: closing it hands on).
    pub fn take_hand_on(&mut self) -> bool {
        core::mem::take(&mut self.hand_on) && !self.has_focus()
    }

    /// The shell's window that had the keyboard (`had_keyboard`) or not
    /// closed: when nothing of the shell's has it now (the window under it
    /// was a program's) and no program was started or awaits elevation,
    /// the program's window that had the foreground before gets it back.
    /// (A dialog, the folder window or the desktop in use under it keeps
    /// it, as the window active before it on Windows.)
    fn shell_window_closed(&mut self, had_keyboard: bool) {
        if had_keyboard && !self.has_focus() && !self.launch_pending() && self.elevation.is_none() && !self.quit && !self.restart {
            self.hand_on = true;
        }
    }

    /// One of the shell's dialogs closed (#2718): settle any dialog
    /// waiting under it first, then hand the keyboard back to the
    /// program's window under it when nothing of the shell's keeps focus.
    pub(super) fn dialog_closed(&mut self) {
        self.dialog_settle();
        self.shell_window_closed(true);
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
        self.use_window(ShellWindow::Settings);
    }

    /// `window` is the one in use: in front, with the keyboard.
    fn use_window(&mut self, window: ShellWindow) {
        self.note_over_program();
        if self.window_in_use() != Some(window) {
            self.under = self.window_in_use();
        }
        self.taskmgr_focus = false;
        self.screenshots.markup_focus = false;
        self.viewer.focus = false;
        self.focus = match window {
            ShellWindow::Explorer => Focus::Explorer,
            ShellWindow::Settings => Focus::Settings,
            ShellWindow::GetStarted => Focus::GetStarted,
        };
        self.stacked.sort_by_key(|&w| w != window);
    }

    /// Where one of the shell's windows is on the screen, when it shows.
    fn window_rect(&self, window: ShellWindow) -> Option<Rect> {
        match window {
            ShellWindow::Explorer => self.explorer.as_ref().filter(|e| !e.minimized).map(|e| e.rect),
            ShellWindow::Settings => self.settings.as_ref().map(|w| w.rect),
            ShellWindow::GetStarted => self.get_started.window.as_ref().map(|w| w.rect),
        }
    }

    /// The shell's window in use: over the programs' windows, the others
    /// of the shell's under them.
    fn window_in_use(&self) -> Option<ShellWindow> {
        let window = match self.focus {
            Focus::Explorer => ShellWindow::Explorer,
            Focus::Settings => ShellWindow::Settings,
            Focus::GetStarted => ShellWindow::GetStarted,
            Focus::Desktop | Focus::Program => return None,
        };
        self.window_rect(window).map(|_| window)
    }

    /// The shell's windows, the front one first.
    fn front_first(&self) -> [ShellWindow; 3] {
        let (mut windows, in_use) = (self.stacked, self.window_in_use());
        windows.sort_by_key(|&w| Some(w) != in_use);
        windows
    }

    /// Whether the shell's window coming into use takes the keyboard from
    /// a program's window (or from the shell's other window, which keeps
    /// what that one took).
    fn note_over_program(&mut self) {
        let program_in_use = self.focus == Focus::Program && !self.taskmgr_focus && !self.markup_focused() && !self.viewer_focused() && !self.dialog_up();
        self.over_program = match self.focus {
            Focus::Explorer | Focus::Settings | Focus::GetStarted => self.over_program,
            _ => program_in_use,
        };
    }

    /// The shell's window in use (the folder window, Settings) closed or
    /// was minimized: as on Windows, where the window active before it
    /// becomes active again (#1812), the program's window it took the
    /// keyboard from gets it back, unless the shell's other window shows;
    /// otherwise the desktop (or the folder window) takes it. Get started
    /// closed over another of the shell's windows, or another over it,
    /// gives it back to that one (#2487).
    fn leave_shell_window(&mut self) {
        // (Another of the shell's windows is in use, and stays so.)
        if self.window_in_use().is_some() {
            return;
        }
        let other_shows = match self.focus {
            Focus::Explorer => self.settings.is_some(),
            Focus::Settings => self.explorer_visible(),
            Focus::GetStarted => false,
            Focus::Desktop | Focus::Program => true,
        };
        let get_started = self.focus == Focus::GetStarted;
        if matches!(self.focus, Focus::Explorer | Focus::Settings | Focus::GetStarted) {
            let under = self.under.take().filter(|&w| (get_started || w == ShellWindow::GetStarted) && self.window_rect(w).is_some());
            if let Some(window) = under {
                return self.use_window(window);
            }
        }
        if other_shows {
            // (Which keeps what it took.)
            self.focus_desktop();
            return;
        }
        if self.over_program {
            self.focus = Focus::Program;
            self.over_program = false;
            self.shell_window_closed(true);
        } else {
            self.focus_desktop();
            self.over_program = false;
        }
    }

    /// The folder window in use was minimized: as on Windows, the next
    /// window in Z order that can be activated is (#1832, measured:
    /// sendmsg.c `after`, notes/sendmsg-1812.md), not the one active
    /// before. The folder window in use is over the programs' windows,
    /// Settings (not in use) under them: the program's window it was
    /// opened over, else the top window of the desktop's Z order that can
    /// be activated, whichever program's (opened from the desktop over it,
    /// #1846), else Settings or Get started when it shows, else the
    /// desktop.
    fn minimize_shell_window(&mut self) {
        if self.focus != Focus::Explorer {
            return;
        }
        if self.over_program {
            self.focus = Focus::Program;
            self.over_program = false;
        } else if let Some(window) = crate::win32::zorder::top_window() {
            self.focus = Focus::Program;
            self.handoff = Some(window);
        } else if let Some(window) = self.front_shown() {
            self.use_window(window);
        } else {
            self.focus_desktop();
        }
    }

    /// The front one of the shell's windows that show.
    fn front_shown(&self) -> Option<ShellWindow> {
        self.front_first().into_iter().find(|&w| self.window_rect(w).is_some())
    }

    /// The folder window is the one in use.
    fn focus_explorer(&mut self) {
        self.use_window(ShellWindow::Explorer);
    }

    /// Which of the shell's windows is at a point, as they are stacked:
    /// the one in use over the programs' windows (`program_hit`: one is
    /// there), the others under them, the one used last over the others.
    fn shell_window_at(&self, x: i32, y: i32, program_hit: bool) -> Option<ShellWindow> {
        let window = self.front_first().into_iter().find(|&w| self.window_rect(w).is_some_and(|r| r.contains(x, y)))?;
        (!program_hit || self.window_in_use() == Some(window)).then_some(window)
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
        self.dialog_goes_under();
        self.message(title, text);
        self.grid_settle();
    }

    /// "<program> has stopped working" (#28): Windows Error Reporting's
    /// dialog, whose one answer closes the program (ended already).
    pub fn show_stopped(&mut self, title: &str, text: &str) {
        self.dialog_goes_under();
        self.dialog = Some(self.make_dialog(title, text, DialogKind::Stopped));
        self.grid_settle();
    }

    /// A question from the system whose Yes opens `path` (a file on drive
    /// C:, from its root), e.g. the report of the kernel's last stop.
    pub fn offer_to_open(&mut self, title: &str, text: &str, path: VolPath) {
        self.dialog_goes_under();
        self.dialog = Some(self.make_dialog(title, text, DialogKind::Confirm(Confirmed::Show(path))));
        self.grid_settle();
    }

    /// The running program exited: take the focus back and show any files
    /// it saved.
    pub fn program_exited(&mut self, error: Option<String>) {
        // (No program's window is left to get the keyboard back.)
        self.over_program = false;
        if self.focus == Focus::Program {
            // (The shell's window in front now, as after Get started's
            // installers or a program started from Settings or Explorer;
            // else the desktop.)
            self.focus = match self.front_shown() {
                Some(ShellWindow::Explorer) => Focus::Explorer,
                Some(ShellWindow::Settings) => Focus::Settings,
                Some(ShellWindow::GetStarted) => Focus::GetStarted,
                None => Focus::Desktop,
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
    ///
    /// The User Account Control screen over the program in use is not:
    /// the program that asked (or whose helper asked) stays the active
    /// window, its focus where it was, and has the keyboard again when the
    /// screen goes (#1812), as on Windows, where the prompt is on a desktop
    /// of its own and the program's desktop keeps its foreground window (a
    /// process started and ended without a window there changes nothing,
    /// measured: sendmsg.c `after`, notes/sendmsg-1812.md).
    pub fn has_focus(&self) -> bool {
        self.screen_over_session() || self.in_use_under_screens()
    }

    /// The security screen (Ctrl+Alt+Del), a session-ending one or the
    /// locked (log-on) screen is over everything.
    fn screen_over_session(&self) -> bool {
        self.login.is_some() || self.power.is_some()
    }

    /// Whether something of the shell's is in use under those screens
    /// (`has_focus` without them).
    fn in_use_under_screens(&self) -> bool {
        self.focus != Focus::Program || self.dialog_up() || self.taskmgr_focus || self.markup_focused() || self.viewer_focused()
    }

    /// Whether the shell has the keyboard only for a dialog over the
    /// program in use: when it closes, that program's window is activated
    /// again (#654, `activation`). The same for the shell's window (the
    /// folder window, Settings) in use over the program whose window it
    /// took the keyboard from (#1812): when it closes or is minimized.
    ///
    /// The same for the security screen, a session-ending screen and the
    /// locked screen over the program in use (or over such a dialog):
    /// they take the keyboard and the foreground from it, and when they
    /// go (Esc, Cancel, the user unlocking, the session going on) the
    /// program's window is activated again, its keys the keyboard's
    /// (#2093). Else it stayed inactive with no window of its own taking
    /// the keys, and Ctrl+T or Alt+F4 reached nothing.
    pub fn dialog_over_program(&self) -> bool {
        let plain = self.elevation.is_none() && !self.taskmgr_focus && !self.markup_focused() && !self.viewer_focused();
        let window_over = self.over_program && matches!(self.focus, Focus::Explorer | Focus::Settings | Focus::GetStarted);
        let over = plain && ((self.dialog_up() && self.focus == Focus::Program) || window_over);
        over || (self.screen_over_session() && !self.in_use_under_screens())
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
        self.secure_shown() || self.focus != Focus::Program || self.menu.is_some() || self.dialog_up() || self.taskmgr_focus || self.quick.is_some() || self.tray_focus.is_some() || self.launcher_open() || self.clip_open() || self.overflow_open()
            // The screenshot overlay, coming or up; the markup window.
            || self.capture_has_keyboard() || self.markup_focused() || self.viewer_focused()
            // The notification centre, and the cards after Win+Shift+V
            // (a card that just shows never takes the keyboard).
            || self.notify.centre.is_some() || self.notify.has_keyboard()
            // The Menu, and the taskbar's buttons after Win+T (#1797).
            || self.grid_open() || self.dock_has_keyboard()
    }

    pub fn explorer_path(&self) -> Option<String> {
        self.explorer.as_ref().map(|e| path_text(&e.path))
    }

    pub fn dialog_title(&self) -> Option<&str> {
        self.dialog.as_ref().map(|d| d.title.as_str())
    }

    /// A menu is open: a popup menu, or the Menu button's (#1797).
    pub fn menu_open(&self) -> bool {
        self.menu.is_some() || self.grid_open()
    }

    /// Screen rectangle of an open menu item (of the Menu button's under
    /// it), for scripted input and tests.
    pub fn menu_item_rect(&self, label: &str) -> Option<Rect> {
        self.menu.as_ref().and_then(|m| m.menu.item_rect(label)).or_else(|| self.grid_item_rect(label))
    }

}

/// A dialog's text box: with its accent border and caret while it has the
/// keyboard, quiet otherwise (#3019).
fn paint_dialog_edit_box(p: &mut Painter<'_>, rect: Rect, edit: &Edit, focused: bool) {
    if focused {
        return paint_edit_box(p, rect, edit, false);
    }
    theme::rounded_box(p, rect, 3, theme::well(), theme::border());
    with_clip(p, rect.inflate(-2, -1), |p| edit.paint(p, &Look::boxed(rect), theme::text(), false));
}

/// A dark text box that has the keyboard: its text (a password's as
/// dots), the selection highlighted, the caret.
fn paint_edit_box(p: &mut Painter<'_>, rect: Rect, edit: &Edit, border: bool) {
    paint_edit_box_scaled(p, rect, edit, border, panel::Scale::NORMAL);
}

/// The same at the scale `s`; its text where `Look::scaled` puts it.
fn paint_edit_box_scaled(p: &mut Painter<'_>, rect: Rect, edit: &Edit, border: bool, s: panel::Scale) {
    let radius = s.px(if border { 2 } else { 3 });
    theme::rounded_box(p, rect, radius, theme::well(), theme::accent());
    with_clip(p, rect.inflate(-s.px(2), -s.px(1)), |p| edit.paint(p, &Look::scaled(rect, s), theme::text(), true));
}

#[cfg(test)]
mod tests;
