//! Pinned programs (#1797): those kept on the taskbar while they do not
//! run, and the tiles of the Menu's "Pinned" grid. Each user has their
//! own, kept under their key (`Software\OTW\Shell`, beside the shell's
//! other choices) as a text value of one line a pin: its key, what is
//! started, its name, tab separated. No value yet: the defaults; an empty
//! one: nothing pinned (the user unpinned everything).
//!
//! The shell's own windows and commands are pinned by names of their own
//! ([`EXPLORER`] and the rest); a program by its executable's whole path
//! (upper case: what its windows are grouped by), started from what was
//! pinned (a shortcut keeps its arguments).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::shell::icon_art::Art;
use crate::win32::registry;

/// Where the pins and the taskbar's alignment are kept, under the user's
/// key.
pub const SAVED: &str = "Software\\OTW\\Shell";
const TASKBAR: &str = "TaskbarPins";
const MENU: &str = "MenuPins";
const ALIGNMENT: &str = "TaskbarAlignment";
const REG_SZ: u32 = 1;
const REG_DWORD: u32 = 4;

pub const EXPLORER: &str = "shell:explorer";
pub const SETTINGS: &str = "shell:settings";
pub const TERMINAL: &str = "shell:terminal";
pub const TASK_MANAGER: &str = "shell:taskmgr";
pub const RUN: &str = "shell:run";
pub const HELP: &str = "shell:help";
/// The Get started window (#2439): listed where the App Center is.
pub const GET_STARTED: &str = "shell:getstarted";

/// The App Center's program, pinned by default where it is installed.
pub const APP_CENTER: &str = "C:\\Program Files\\App Center\\app-center-gui.exe";

/// The shell's own things that can be pinned: key, name, icon.
pub const BUILTINS: &[(&str, &str, Art)] = &[
    (EXPLORER, "Explorer", Art::Computer),
    (SETTINGS, "Settings", Art::Settings),
    (TERMINAL, "Terminal", Art::Terminal),
    (TASK_MANAGER, "Task Manager", Art::TaskManager),
    (RUN, "Run...", Art::Run),
    (HELP, "Help", Art::Help),
    (GET_STARTED, "Get started", Art::AppCenter),
];

/// A pinned program.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Pin {
    /// What it is known by: a shell key, or the executable's whole path in
    /// upper case.
    pub key: String,
    /// What is started (a program's or shortcut's whole path; empty for
    /// the shell's own).
    pub launch: String,
    pub name: String,
}

impl Pin {
    /// One of the shell's own (`EXPLORER`...), by its key.
    pub fn builtin(key: &str) -> Option<Pin> {
        BUILTINS.iter().find(|(k, ..)| *k == key).map(|(key, name, _)| Pin { key: (*key).into(), launch: String::new(), name: (*name).into() })
    }

    /// A program: started from `launch`, known by `target` (the program
    /// a shortcut starts; the program itself otherwise).
    pub fn program(target: &str, launch: &str, name: &str) -> Pin {
        Pin { key: target.trim().to_uppercase(), launch: launch.into(), name: name.into() }
    }

    pub fn is_builtin(&self) -> bool {
        self.key.starts_with("shell:")
    }

    /// The icon of one of the shell's own.
    pub fn builtin_icon(&self) -> Option<Art> {
        BUILTINS.iter().find(|(k, ..)| *k == self.key).map(|(.., icon)| *icon)
    }

    /// The icon of OTW's own set it shows (#1815): the shell's own, and
    /// the App Center.
    pub fn art(&self) -> Option<Art> {
        art_of(&self.key)
    }
}

/// [`Pin::art`] of what is known by `key` (a pin's or a button's).
pub fn art_of(key: &str) -> Option<Art> {
    Some(match key {
        EXPLORER => Art::Computer,
        SETTINGS => Art::Settings,
        TERMINAL => Art::Terminal,
        TASK_MANAGER => Art::TaskManager,
        RUN => Art::Run,
        HELP => Art::Help,
        GET_STARTED => Art::AppCenter,
        key if key.eq_ignore_ascii_case(APP_CENTER) => Art::AppCenter,
        _ => return None,
    })
}

/// Which list.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Place {
    Taskbar,
    Menu,
}

impl Place {
    fn value(self) -> &'static str {
        match self {
            Place::Taskbar => TASKBAR,
            Place::Menu => MENU,
        }
    }
}

/// The pins as kept: one line each.
pub fn format(pins: &[Pin]) -> String {
    pins.iter().map(|p| format!("{}\t{}\t{}", p.key, p.launch, p.name)).collect::<Vec<_>>().join("\n")
}

/// Pins read back ([`format`]); lines that make no sense are left out.
pub fn parse(text: &str) -> Vec<Pin> {
    let mut out: Vec<Pin> = Vec::new();
    for line in text.lines() {
        let mut fields = line.split('\t');
        let (Some(key), launch, name) = (fields.next().filter(|k| !k.trim().is_empty()), fields.next().unwrap_or(""), fields.next().unwrap_or("")) else { continue };
        if out.iter().any(|p| p.key == key) {
            continue;
        }
        let pin = match Pin::builtin(key) {
            Some(builtin) => builtin,
            None if launch.is_empty() => continue,
            None => Pin { key: key.to_uppercase(), launch: launch.into(), name: name.into() },
        };
        out.push(pin);
    }
    out
}

/// The defaults: on the taskbar Explorer, the App Center (when
/// `app_center` is installed) and Settings; in the Menu those and the
/// shell's other tools.
pub fn defaults(place: Place, app_center: bool) -> Vec<Pin> {
    let mut out: Vec<Pin> = Pin::builtin(EXPLORER).into_iter().collect();
    out.extend(app_center.then(|| Pin::program(APP_CENTER, APP_CENTER, "App Center")));
    let more: &[&str] = match place {
        Place::Taskbar => &[SETTINGS],
        Place::Menu => &[SETTINGS, TERMINAL, TASK_MANAGER, RUN, HELP],
    };
    out.extend(more.iter().filter_map(|k| Pin::builtin(k)));
    out
}

/// The user's pins (`hkcu`: their key), else the defaults.
pub fn load(hkcu: &str, place: Place, app_center: bool) -> Vec<Pin> {
    match registry::query(&format!("{hkcu}\\{SAVED}"), place.value()) {
        Some((_, data)) => parse(String::from_utf8_lossy(&data).trim_end_matches('\0')),
        None => defaults(place, app_center),
    }
}

pub fn save(hkcu: &str, place: Place, pins: &[Pin]) {
    registry::set(&format!("{hkcu}\\{SAVED}"), place.value(), REG_SZ, format(pins).as_bytes());
    registry::flush();
}

/// `pins` with `pin` added at the end (`on`) or taken out.
pub fn with(mut pins: Vec<Pin>, pin: &Pin, on: bool) -> Vec<Pin> {
    pins.retain(|p| p.key != pin.key);
    if on {
        pins.push(pin.clone());
    }
    pins
}

/// Whether the user wants the taskbar's buttons centred (the default) or
/// from the left.
pub fn centred(hkcu: &str) -> bool {
    registry::query(&format!("{hkcu}\\{SAVED}"), ALIGNMENT).and_then(|(_, d)| Some(u32::from_le_bytes(d.get(..4)?.try_into().ok()?))).unwrap_or(0) == 0
}

pub fn save_centred(hkcu: &str, centred: bool) {
    registry::set(&format!("{hkcu}\\{SAVED}"), ALIGNMENT, REG_DWORD, &u32::from(!centred).to_le_bytes());
    registry::flush();
}
