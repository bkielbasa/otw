//! What the launcher lists: results ([`Entry`]), each with its kind, its
//! words, its icon and its actions ([`Action`]: what Enter, Ctrl+Enter
//! and the action panel do, as [`Do`]s the shell carries out), and the
//! shortcut that opens the launcher ([`Hotkey`]).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::super::icons::Builtin;
use super::super::settings::Section;
use super::super::volume::VolPath;
use super::super::{Key, Mods};

/// What a result is; its section and the word a screen reader says.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Kind {
    /// A sum, a unit, a date or a time somewhere.
    Answer,
    Program,
    /// A window of a running program.
    Window,
    Setting,
    Command,
    Quicklink,
    Folder,
    File,
    /// Something copied, from clipboard history (#585).
    Clipping,
    /// The last rows: search the web, run a command line.
    Fallback,
}

impl Kind {
    /// What it is, in a word (shown at the row's right, and spoken).
    pub fn word(self) -> &'static str {
        match self {
            Self::Answer => "Answer",
            Self::Program => "Program",
            Self::Window => "Running",
            Self::Setting => "Setting",
            Self::Command => "Command",
            Self::Quicklink => "Quicklink",
            Self::Folder => "Folder",
            Self::File => "File",
            Self::Clipping => "Clipboard",
            Self::Fallback => "",
        }
    }

    /// How much being this kind adds to a match: programs before
    /// settings and commands, and those before files.
    pub fn weight(self) -> i32 {
        match self {
            Self::Program => 60,
            Self::Window => 45,
            Self::Setting | Self::Command | Self::Quicklink => 35,
            Self::Folder => 5,
            Self::File | Self::Clipping | Self::Answer | Self::Fallback => 0,
        }
    }
}

/// A result's icon: one of the shell's own, or a file's (a program's
/// own icon, a folder).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Icon {
    Builtin(Builtin),
    Path { path: VolPath, dir: bool },
    /// A picture of its own (a copied picture's thumbnail).
    Bitmap(super::super::icons::Bitmap),
}

/// Commands of the shell's own the launcher can give.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum System {
    Lock,
    LogOff,
    Sleep,
    Restart,
    ShutDown,
    TaskManager,
    Run,
    Explorer,
    AllSettings,
    Users,
    Firewall,
    StartupApps,
    /// Settings' Apps on its Default apps tab (#592).
    DefaultApps,
}

/// What an action does; the shell carries it out.
#[derive(Clone, Debug, PartialEq)]
pub enum Do {
    /// Open a program, document or folder (as a double-click).
    Open(VolPath),
    /// Start a program with an administrator's rights (asking, as
    /// always: never past User Account Control).
    OpenAsAdmin(VolPath),
    /// The folder it is in, with it selected.
    ShowInFolder(VolPath),
    /// Open a document with the program of a class; without one, list
    /// the programs that open its kind (as more actions).
    OpenWith(VolPath, Option<String>),
    /// Put text on the clipboard.
    Copy(String),
    Settings(Section),
    /// Settings' Apps page, looking for this program (its Uninstall).
    Uninstall(String),
    System(System),
    /// Bluetooth's radio on or off.
    Bluetooth(bool),
    Airplane(bool),
    /// The Wi-Fi radio on or off (#497).
    Wifi(bool),
    /// Do not disturb on or off (#499).
    DoNotDisturb(bool),
    /// Bring a window forward (its process, its window).
    SwitchTo { pid: u32, hwnd: u32 },
    /// Ask a window to close (WM_CLOSE).
    CloseWindow { pid: u32, hwnd: u32 },
    /// Ask every window of a program to close.
    CloseProgram(u32),
    /// Open a URL in the program for its scheme (the default browser).
    Url(String),
    /// Run a command line in the command prompt (`cmd /k`).
    CommandLine(String),
    /// What the Run dialog does with a line: a program with arguments, a
    /// folder, a document, a URL.
    Run(String),
    /// Open the launcher with this text typed (a quicklink waiting for
    /// its `{query}`, a command's own words).
    Type(String),
    SetHotkey(Hotkey),
    /// Search the web with this engine from now on.
    SetEngine(String),
    ClearHistory,
    /// Keep a quicklink (its name, where it goes).
    AddQuicklink(String, String),
    RemoveQuicklink(String),
    /// Take a screenshot (#504, #586): the overlay in this mode (the full
    /// screen: at once), after this many seconds.
    Screenshot(crate::shell::capture::Mode, u32),
    /// Paste a clipboard history item into the program that had the
    /// keyboard (as plain text: `plain`).
    Paste { id: u64, plain: bool },
    /// Put a clipboard history item on the clipboard.
    CopyClip(u64),
    PinClip(u64, bool),
    DeleteClip(u64),
    /// Open clipboard history (Win+V's panel).
    ClipHistory,
}

impl Do {
    /// Whether the launcher stays open after it (it changed the
    /// launcher itself, or offers more choices).
    pub fn keeps_open(&self) -> bool {
        matches!(self, Do::Type(_) | Do::SetHotkey(_) | Do::SetEngine(_) | Do::ClearHistory | Do::AddQuicklink(..) | Do::RemoveQuicklink(_) | Do::OpenWith(_, None) | Do::PinClip(..) | Do::DeleteClip(_))
    }
}

/// One thing a result can do: its label, the keys that do it straight
/// away (shown in the action panel), and the question to ask first, if
/// any ("Shut down the computer?").
#[derive(Clone, Debug, PartialEq)]
pub struct Action {
    pub label: String,
    pub keys: &'static str,
    pub act: Do,
    pub confirm: Option<String>,
}

impl Action {
    pub fn new(label: &str, act: Do) -> Self {
        Self { label: label.to_string(), keys: "", act, confirm: None }
    }

    pub fn keys(mut self, keys: &'static str) -> Self {
        self.keys = keys;
        self
    }

    pub fn confirm(mut self, question: &str) -> Self {
        self.confirm = Some(question.to_string());
        self
    }
}

/// A result.
#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    /// Stable across sessions: what the history learns ("program:...").
    pub id: String,
    pub kind: Kind,
    pub title: String,
    /// Under or after the title: where it is, what it does.
    pub subtitle: String,
    pub icon: Icon,
    /// Other names it is found by ("wallpaper" for Personalisation).
    pub keywords: Vec<String>,
    /// The first is Enter's, the second Ctrl+Enter's; all are in the
    /// action panel.
    pub actions: Vec<Action>,
    /// At the right of the row instead of the kind: a state ("On"), a
    /// shortcut.
    pub accessory: String,
}

impl Entry {
    pub fn new(id: impl Into<String>, kind: Kind, title: impl Into<String>, icon: Icon) -> Self {
        Self { id: id.into(), kind, title: title.into(), subtitle: String::new(), icon, keywords: Vec::new(), actions: Vec::new(), accessory: String::new() }
    }

    pub fn subtitle(mut self, subtitle: impl Into<String>) -> Self {
        self.subtitle = subtitle.into();
        self
    }

    pub fn keywords(mut self, words: &[&str]) -> Self {
        self.keywords = words.iter().map(|w| w.to_string()).collect();
        self
    }

    pub fn action(mut self, action: Action) -> Self {
        self.actions.push(action);
        self
    }

    pub fn accessory(mut self, text: impl Into<String>) -> Self {
        self.accessory = text.into();
        self
    }

    /// What is shown at the right of its row.
    pub fn right_text(&self) -> &str {
        if self.accessory.is_empty() {
            self.kind.word()
        } else {
            &self.accessory
        }
    }
}

/// The actions every file or program result has, in order: Open, then
/// the rest, with the keys that do them.
/// `shown`: the path as Windows writes it (what Copy path copies).
pub fn file_actions(path: &VolPath, shown: &str, kind: Kind, program_name: Option<&str>) -> Vec<Action> {
    let mut actions = vec![Action::new(if kind == Kind::Folder { "Open folder" } else { "Open" }, Do::Open(path.clone())).keys("Enter")];
    let is_program = kind == Kind::Program;
    actions.push(Action::new(if kind == Kind::Folder { "Show in its parent folder" } else { "Open file location" }, Do::ShowInFolder(path.clone())).keys("Ctrl+Enter"));
    if is_program {
        actions.push(Action::new("Open as administrator", Do::OpenAsAdmin(path.clone())).keys("Ctrl+Shift+Enter"));
    }
    if kind == Kind::File {
        actions.push(Action::new("Open with...", Do::OpenWith(path.clone(), None)));
    }
    actions.push(Action::new("Copy path", Do::Copy(shown.to_string())).keys("Ctrl+Shift+C"));
    if let Some(name) = program_name.filter(|_| is_program) {
        actions.push(Action::new("Uninstall...", Do::Uninstall(name.to_string())));
    }
    actions
}

// ── The shortcut ─────────────────────────────────────────────────────────

/// The keys that open the launcher. Alt+Space by default, as Raycast's
/// Option+Space; Windows gives Alt+Space to a window's system menu, so
/// while the launcher holds it Alt+Shift+Space opens that menu instead,
/// and the shortcut can be moved (or turned off) for programs that need
/// Alt+Space themselves.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Hotkey {
    #[default]
    AltSpace,
    CtrlSpace,
    LogoSpace,
    CtrlAltSpace,
    Off,
}

impl Hotkey {
    pub const ALL: [Hotkey; 5] = [Hotkey::AltSpace, Hotkey::CtrlSpace, Hotkey::LogoSpace, Hotkey::CtrlAltSpace, Hotkey::Off];

    pub fn label(self) -> &'static str {
        match self {
            Self::AltSpace => "Alt+Space",
            Self::CtrlSpace => "Ctrl+Space",
            Self::LogoSpace => "Win+Space",
            Self::CtrlAltSpace => "Ctrl+Alt+Space",
            Self::Off => "Off",
        }
    }

    /// As saved.
    pub fn name(self) -> &'static str {
        match self {
            Self::AltSpace => "alt",
            Self::CtrlSpace => "ctrl",
            Self::LogoSpace => "win",
            Self::CtrlAltSpace => "ctrl+alt",
            Self::Off => "off",
        }
    }

    pub fn from_name(name: &str) -> Self {
        Self::ALL.into_iter().find(|h| h.name().eq_ignore_ascii_case(name.trim())).unwrap_or_default()
    }

    /// Whether `key` with `mods` is this shortcut (exactly: Alt+Shift+Space
    /// is not Alt+Space, so it stays the window menu's).
    pub fn matches(self, key: Key, mods: Mods) -> bool {
        if key != Key::Char(' ') || mods.shift {
            return false;
        }
        match self {
            Self::AltSpace => mods.alt && !mods.ctrl && !mods.logo,
            Self::CtrlSpace => mods.ctrl && !mods.alt && !mods.logo,
            Self::LogoSpace => mods.logo && !mods.alt && !mods.ctrl,
            Self::CtrlAltSpace => mods.ctrl && mods.alt && !mods.logo,
            Self::Off => false,
        }
    }
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::*;

    fn mods(ctrl: bool, alt: bool, shift: bool, logo: bool) -> Mods {
        Mods { ctrl, alt, shift, logo }
    }

    #[test]
    fn the_shortcut_matches_exactly_its_keys() {
        let space = Key::Char(' ');
        assert!(Hotkey::AltSpace.matches(space, mods(false, true, false, false)));
        // Alt+Shift+Space stays the window menu's.
        assert!(!Hotkey::AltSpace.matches(space, mods(false, true, true, false)));
        assert!(!Hotkey::AltSpace.matches(space, mods(true, true, false, false)));
        assert!(!Hotkey::AltSpace.matches(Key::Char('a'), mods(false, true, false, false)));
        assert!(Hotkey::CtrlSpace.matches(space, mods(true, false, false, false)));
        assert!(Hotkey::LogoSpace.matches(space, mods(false, false, false, true)));
        assert!(Hotkey::CtrlAltSpace.matches(space, mods(true, true, false, false)));
        assert!(!Hotkey::Off.matches(space, mods(false, true, false, false)));
        for hotkey in Hotkey::ALL {
            assert_eq!(Hotkey::from_name(hotkey.name()), hotkey);
        }
        assert_eq!(Hotkey::from_name("nonsense"), Hotkey::AltSpace);
    }

    #[test]
    fn programs_and_files_have_their_actions_in_order() {
        let path: VolPath = vec!["Program Files".into(), "App".into(), "APP.EXE".into()];
        let labels: Vec<String> = file_actions(&path, "C:\\Program Files\\App\\APP.EXE", Kind::Program, Some("App")).into_iter().map(|a| a.label).collect();
        assert_eq!(labels, ["Open", "Open file location", "Open as administrator", "Copy path", "Uninstall..."]);
        let labels: Vec<String> = file_actions(&path, "x", Kind::File, None).into_iter().map(|a| a.label).collect();
        assert_eq!(labels, ["Open", "Open file location", "Open with...", "Copy path"]);
        let folder = file_actions(&path, "x", Kind::Folder, None);
        assert!(file_actions(&path, "C:\\A", Kind::File, None).iter().any(|a| a.act == Do::Copy("C:\\A".into())));
        assert_eq!(folder[0].label, "Open folder");
        assert_eq!(folder[1].keys, "Ctrl+Enter");
    }
}
