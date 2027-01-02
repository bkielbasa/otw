//! The Open with picker (#2441, #593): which program opens a file or a
//! link. Windows shows it when nothing is set up to open one (a file whose
//! kind no class knows, `mailto:` with no mail program, a link that
//! applications registered for but none was chosen for), for "Open with"
//! on a file, for `OpenWith.exe FILE`, `rundll32
//! shell32.dll,OpenAs_RunDLL FILE` and `SHOpenWithDialog`. Settings'
//! Default apps uses it to change a kind's program.
//!
//! It lists the programs registered for the kind, then for a file the
//! other programs installed (`assoc_defaults::candidates`), each with its
//! icon and name. Under them: "Look for a program in the App Center", and
//! "Always use this program", which makes the one chosen the kind's
//! default (the user's choice, where Default apps keeps it). OK opens the
//! file or link with the program chosen.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::win32::assoc::{self, Handler};
use crate::win32::{assoc_defaults, gfx::Rect};

// (Its tests: `shell/tests/open_with.rs`, on the shell's test drive.)
mod shell;

/// The height of a program's row.
pub const ROW: i32 = 40;
/// The height of the "Always use this program" line.
pub const CHECK: i32 = 26;
/// The height of the App Center line.
pub const LINK: i32 = 24;
/// How many programs are shown at once.
pub const SHOWN: usize = 6;

pub const APP_CENTER: &str = "Look for a program in the App Center";

/// What OK did.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Chosen {
    /// No program to choose.
    Nothing,
    /// Start this program with these arguments.
    Start { program: String, arguments: String },
    /// Show the picture in the shell's viewer.
    Viewer,
    /// The choice is kept; nothing is to be opened.
    Kept,
}

/// Which part of the picker has the keyboard (#3019).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Focus {
    List,
    AppCenter,
    Always,
    Ok,
    Cancel,
}

/// The question, while it is shown.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Picker {
    /// What is opened: a file's path (`C:\a.zzz`) or a link.
    pub target: String,
    /// Its kind (`.zzz`, `mailto`); None for a file without an extension,
    /// which no choice can be kept for.
    pub kind: Option<String>,
    pub choices: Vec<Handler>,
    /// How many of them are registered for the kind (the first ones).
    pub registered: usize,
    /// The program highlighted (the first at first).
    pub selected: usize,
    /// The first program shown.
    pub scroll: usize,
    /// "Always use this program".
    pub always: bool,
    /// The part of the box with the keyboard.
    pub focus: Focus,
    /// Started as administrator (Run's Ctrl+Shift+Enter).
    pub admin: bool,
    /// Whether the program chosen opens the target (not when Default apps
    /// or a program only asks for the choice).
    pub exec: bool,
    /// The program that waits for the answer (`OpenWith.exe`, #2463).
    pub asker: Option<crate::win32::explorer::Asker>,
}

impl Picker {
    /// The picker for `target`, for user `hkcu`. `there` says whether a
    /// program (its path) is on the drive: those that are not are left
    /// out. `exec`: the program chosen opens it.
    pub fn new(hkcu: &str, target: &str, admin: bool, exec: bool, there: &dyn Fn(&str) -> bool) -> Self {
        let target = target.trim().trim_matches('"').to_string();
        let kind = assoc_defaults::kind_of(&target);
        let usable = |handler: &Handler| handler.prog_id.eq_ignore_ascii_case(assoc::PICTURE_VIEWER) || there(&handler.program());
        let mut registered = 0;
        let mut choices: Vec<Handler>;
        if let Some(kind) = &kind {
            registered = assoc_defaults::registered(kind, hkcu).into_iter().filter(usable).count();
            choices = assoc_defaults::candidates(kind, hkcu).into_iter().filter(usable).collect();
            // The shell's own viewer shows pictures (#1031).
            if assoc::is_picture(kind) && !choices.iter().any(|c| c.prog_id.eq_ignore_ascii_case(assoc::PICTURE_VIEWER)) {
                choices.insert(registered, assoc::picture_viewer());
                registered += 1;
            }
        } else {
            choices = assoc::applications(hkcu).into_iter().chain(assoc::installed_programs(hkcu)).filter(usable).fold(Vec::new(), |mut out: Vec<Handler>, handler| {
                if !out.iter().any(|have| have.program().eq_ignore_ascii_case(&handler.program())) {
                    out.push(handler);
                }
                out
            });
        }
        // Asked because nothing opens it: the answer is for the kind. Asked
        // for a file that opens already ("Open with"): just this once.
        let opens = kind.as_ref().is_some_and(|kind| assoc_defaults::current(kind, hkcu).is_some_and(|now| usable(&now)));
        let focus = if choices.is_empty() { Focus::Ok } else { Focus::List };
        Self { target, kind, choices, registered, selected: 0, scroll: 0, always: !exec || !opens, focus, admin, exec, asker: None }
    }

    /// The stops Tab and Shift+Tab go round, in reading order.
    pub fn stops(&self) -> Vec<Focus> {
        let mut stops = Vec::with_capacity(5);
        if !self.choices.is_empty() {
            stops.push(Focus::List);
        }
        stops.push(Focus::AppCenter);
        if self.shows_always() {
            stops.push(Focus::Always);
        }
        stops.push(Focus::Ok);
        stops.push(Focus::Cancel);
        stops
    }

    /// Move the keyboard to the next (`!back`) or previous (`back`) stop.
    pub fn tab(&mut self, back: bool) {
        let stops = self.stops();
        let at = stops.iter().position(|&s| s == self.focus).unwrap_or(0);
        let step = if back { stops.len() - 1 } else { 1 };
        self.focus = stops[(at + step) % stops.len()];
    }

    /// Which button of `[OK, Cancel]` is drawn as chosen (`None` on the
    /// App Center link, where Enter opens the App Center).
    pub fn chosen_button(&self) -> Option<usize> {
        match self.focus {
            Focus::List | Focus::Always | Focus::Ok => Some(0),
            Focus::Cancel => Some(1),
            Focus::AppCenter => None,
        }
    }

    /// Whether a link asks which program opens it rather than opening:
    /// nothing opens it, and programs registered for it.
    pub fn asks_for_link(hkcu: &str, url: &str, there: &dyn Fn(&str) -> bool) -> bool {
        assoc::url_scheme(url).is_some() && assoc::open_command(url, "open", "", hkcu).is_none() && !Self::new(hkcu, url, false, true, there).choices.is_empty()
    }

    /// What the kind's things are called: ".zzz files", "mailto links".
    pub fn kind_label(&self) -> String {
        match &self.kind {
            Some(kind) if assoc_defaults::is_link(kind) => format!("{kind} links"),
            Some(kind) => format!("{kind} files"),
            None => "this file".to_string(),
        }
    }

    /// The dialog's text above the list.
    pub fn text(&self) -> String {
        let name = self.target.rsplit('\\').next().unwrap_or(&self.target);
        match (self.choices.is_empty(), self.exec) {
            (true, _) => format!("No program on this computer opens {}.\n{name}", self.kind_label()),
            (false, true) => format!("How do you want to open this?\n{name}"),
            (false, false) => format!("Choose the program that opens {}.", self.kind_label()),
        }
    }

    pub fn always_label(&self) -> String {
        format!("&Always use this program to open {}", self.kind_label())
    }

    /// Whether the "Always" box is offered: when the program chosen opens
    /// something and the choice can be kept.
    pub fn shows_always(&self) -> bool {
        self.exec && self.kind.is_some() && !self.choices.is_empty()
    }

    fn shown(&self) -> usize {
        self.choices.len().min(SHOWN)
    }

    /// How much taller the dialog is than its text and buttons.
    pub fn extra_height(&self) -> i32 {
        self.shown() as i32 * ROW + LINK + if self.shows_always() { CHECK } else { 0 } + 8
    }

    /// The rows of the programs shown (each with its index), the list
    /// starting at `top` between `left` and `right`.
    pub fn rows(&self, left: i32, top: i32, right: i32) -> Vec<(usize, Rect)> {
        (0..self.shown()).map(|i| (self.scroll + i, Rect::new(left, top + i as i32 * ROW, right, top + (i as i32 + 1) * ROW))).collect()
    }

    /// The App Center line, under the list.
    pub fn link_rect(&self, left: i32, top: i32, right: i32) -> Rect {
        let top = top + self.shown() as i32 * ROW + 4;
        Rect::new(left, top, right, top + LINK - 4)
    }

    /// The check box's line, under the App Center's.
    pub fn always_rect(&self, left: i32, top: i32, right: i32) -> Rect {
        let top = self.link_rect(left, top, right).bottom + 6;
        Rect::new(left, top, right, top + CHECK - 6)
    }

    fn follow(&mut self) {
        if self.selected < self.scroll {
            self.scroll = self.selected;
        } else if self.selected >= self.scroll + SHOWN {
            self.scroll = self.selected + 1 - SHOWN;
        }
    }

    /// A key: the arrows move through the programs, Space (or Alt+A's
    /// letter) ticks the box. Whether it was the picker's.
    pub fn key(&mut self, key: super::Key) -> bool {
        use super::Key;
        let last = self.choices.len().saturating_sub(1);
        match key {
            Key::Up => self.selected = self.selected.saturating_sub(1),
            Key::Down => self.selected = (self.selected + 1).min(last),
            Key::Home => self.selected = 0,
            Key::End => self.selected = last,
            Key::Char(' ') | Key::Char('a') | Key::Char('A') if self.shows_always() => self.always = !self.always,
            _ => return false,
        }
        self.follow();
        true
    }

    /// The wheel: the list moves.
    pub fn wheel(&mut self, lines: i32) {
        let max = self.choices.len().saturating_sub(SHOWN) as i32;
        self.scroll = (self.scroll as i32 - lines).clamp(0, max) as usize;
    }

    /// OK: with the box ticked (or when only the choice was asked for) the
    /// program chosen is the kind's default from now on; a program opened
    /// with by hand is remembered among a file kind's programs. What is to
    /// be started.
    pub fn choose(&self, hkcu: &str) -> Chosen {
        let Some(choice) = self.choices.get(self.selected) else { return Chosen::Nothing };
        let viewer = choice.prog_id.eq_ignore_ascii_case(assoc::PICTURE_VIEWER);
        if let Some(kind) = &self.kind {
            if self.always {
                assoc_defaults::choose(kind, choice, hkcu);
            } else if !assoc_defaults::is_link(kind) && !viewer {
                if assoc::command(&choice.prog_id, "open", hkcu).is_none() {
                    assoc::register_application(&choice.program(), hkcu);
                }
                assoc::remember(kind, choice, hkcu);
            }
            crate::win32::registry::flush();
        }
        if !self.exec {
            return Chosen::Kept;
        }
        if viewer {
            return Chosen::Viewer;
        }
        let (program, template) = assoc::split_command(&choice.command);
        Chosen::Start { program, arguments: assoc::arguments(&template, &self.target, "") }
    }
}
