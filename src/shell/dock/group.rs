//! Which buttons the taskbar has (#1797): one per program, its windows
//! grouped on it. A program is known by its executable's whole path (by
//! its file name when the path is not known); the shell's own windows by
//! names of their own (`shell:explorer` and the rest). Pinned programs
//! come first, in the order they were pinned, whether they run or not;
//! then the others that run, in the order they first showed a window, so
//! that a button stays where it is while its program runs.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::pins::Pin;

/// A window on the taskbar, as the grouping sees it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Window {
    /// The program it belongs to ([`key_of`]).
    pub key: String,
    /// The program's name, for its button's tip when it is not pinned.
    pub name: String,
    pub title: String,
    /// The window in use on the screen.
    pub active: bool,
    /// It wants the user's attention (`FlashWindowEx`).
    pub flashing: bool,
    pub minimized: bool,
    /// What it is: one of the programs' windows (its index in the
    /// window system's list), or one of the shell's own.
    pub source: Source,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Source {
    /// The window system's `tasks[index]`.
    Task(usize),
    #[default]
    Explorer,
    Settings,
    GetStarted,
    TaskManager,
}

/// One button.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Group {
    pub key: String,
    /// What its tip says: the pinned name, else its program's.
    pub name: String,
    /// The pin that keeps it on the taskbar (started by clicking it when
    /// none of its windows is open).
    pub pin: Option<Pin>,
    pub windows: Vec<Window>,
}

/// What a button shows under its icon.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mark {
    /// Pinned, not running: nothing.
    None,
    /// Running: a short bar.
    Running,
    /// One of its windows is in use: a longer bar, in the accent.
    Active,
    /// One of its windows wants the user's attention, none in use.
    Attention,
}

impl Group {
    pub fn mark(&self) -> Mark {
        if self.windows.iter().any(|w| w.active) {
            Mark::Active
        } else if self.windows.iter().any(|w| w.flashing) {
            Mark::Attention
        } else if self.windows.is_empty() {
            Mark::None
        } else {
            Mark::Running
        }
    }

    /// The tip over its button: its one window's title, else its name.
    pub fn tip(&self) -> String {
        match self.windows.as_slice() {
            [one] if !one.title.is_empty() => {
                if one.title == self.name || self.name.is_empty() {
                    one.title.clone()
                } else {
                    format!("{} - {}", self.name, one.title)
                }
            }
            _ => self.name.clone(),
        }
    }
}

/// The key a program is known by: its whole path, else its file name,
/// upper case (Windows' paths are not case sensitive).
pub fn key_of(path: &str, program: &str) -> String {
    let path = path.trim();
    if path.is_empty() { program.trim().to_uppercase() } else { path.to_uppercase() }
}

/// A program's name from its path or file name: the file's name without
/// `.exe`, its first letter capitalised ("firefox.exe": "Firefox").
pub fn name_of(path: &str) -> String {
    let file = path.rsplit(['\\', '/']).next().unwrap_or(path);
    let stem = match file.rsplit_once('.') {
        Some((stem, ext)) if ext.eq_ignore_ascii_case("exe") || ext.eq_ignore_ascii_case("lnk") => stem,
        _ => file,
    };
    let mut chars = stem.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => String::new(),
    }
}

/// The buttons for `windows` with `pins`, in the order `seen` (keys of
/// programs that ran, oldest first; extended with new ones).
pub fn groups(pins: &[Pin], windows: &[Window], seen: &mut Vec<String>) -> Vec<Group> {
    // Programs that no longer run (and are not pinned) leave the order.
    seen.retain(|key| windows.iter().any(|w| &w.key == key));
    for window in windows {
        if !seen.contains(&window.key) {
            seen.push(window.key.clone());
        }
    }
    let mut out: Vec<Group> = pins
        .iter()
        .map(|pin| Group { key: pin.key.clone(), name: pin.name.clone(), pin: Some(pin.clone()), windows: Vec::new() })
        .collect();
    for key in seen.iter() {
        if !out.iter().any(|g| &g.key == key) {
            let name = windows.iter().find(|w| &w.key == key).map(|w| w.name.clone()).unwrap_or_default();
            out.push(Group { key: key.clone(), name, pin: None, windows: Vec::new() });
        }
    }
    for window in windows {
        if let Some(group) = out.iter_mut().find(|g| g.key == window.key) {
            group.windows.push(window.clone());
        }
    }
    out
}
