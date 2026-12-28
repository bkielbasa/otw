//! Get started (#2439): after a user's first sign-in the shell shows a
//! window listing the programs most people need (a browser, a mail
//! program, an office suite, a media player, an archiver, a text editor),
//! each installed with one click; later it opens from the Menu and from
//! Settings' About page. It is shown by itself once a user (a flag under
//! their key), and never where the App Center is not installed.
//!
//! No program is bundled: which catalogue program fills each kind is data
//! ([`picks`]), matched against what the App Center's catalogue lists
//! when the window opens. The shell has neither HTTPS nor installer logic,
//! so both are the App Center's: it is started out of sight as
//! `app-center-gui --starter` (the catalogue's signature check, the
//! installer's SHA-256 check, User Account Control and the record of what
//! was installed are those of `app-center install`), and says how it goes
//! in a status file the shell reads again as time passes ([`model`]). The
//! shell never waits for it: without a network the window says so and
//! offers Retry.
//!
//! The window ([`window`]) is on top of the other windows, as Task
//! Manager is. Closing it (Skip) leaves what was asked for installing.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

pub mod model;
pub mod picks;
pub mod status;
#[cfg(test)]
mod tests;
pub mod window;

use std::collections::VecDeque;
use std::time::{Duration, Instant};

use super::dock::pins;
use super::launch::LaunchRequest;
use super::volume::{self, path_text, Volume};
use super::{Button, Key, Mods, PointerOutcome, Shell};
use crate::win32::registry;
use crate::win32::security::{self, Token};
use crate::win32::user::Painter;
use model::Model;
use window::{Outcome, Window};

/// The value under the user's `Software\OTW\Shell` that says the window
/// was shown to them by itself.
const SHOWN: &str = "GetStartedShown";
const REG_DWORD: u32 = 4;
/// The helper's status file, in the user's local application data.
const STATUS: &str = "AppCenter\\get-started.txt";
/// How often the helper's status file is read while it runs.
const READ_EVERY: Duration = Duration::from_millis(250);

/// Whether the window was shown by itself to the user of key `hkcu`.
pub fn shown(hkcu: &str) -> bool {
    registry::query(&format!("{hkcu}\\{}", pins::SAVED), SHOWN).is_some_and(|(_, data)| data.first().is_some_and(|&b| b != 0))
}

/// Remember that it was: it does not come back by itself.
pub fn set_shown(hkcu: &str) {
    registry::set(&format!("{hkcu}\\{}", pins::SAVED), SHOWN, REG_DWORD, &1u32.to_le_bytes());
    registry::flush();
}

/// The command line the helper is started with for run `run` and `job`,
/// its status file `status` (a `C:\` path, in quotes: a user's name may
/// have a space).
pub fn arguments(status: &str, run: u64, job: &str) -> String {
    format!("--starter \"{status}\" {run} {job}")
}

/// The App Center's helper as the shell runs it: started as the user's
/// own program, out of sight, by the desktop's next look at what to
/// start; read from its status file on drive C:.
struct ShellHelper<'a> {
    volume: Option<&'a Volume>,
    launches: &'a mut VecDeque<LaunchRequest>,
    status: String,
}

impl<'a> ShellHelper<'a> {
    fn new(volume: Option<&'a Volume>, launches: &'a mut VecDeque<LaunchRequest>, user: Option<&Token>) -> Self {
        let folders = security::profile::Folders::of(&user.cloned().unwrap_or_else(Token::legacy));
        Self { volume, launches, status: format!("{}\\{STATUS}", folders.local) }
    }
}

impl model::Helper for ShellHelper<'_> {
    fn start(&mut self, run: u64, job: &str) -> Result<(), String> {
        let program = volume::from_guest(pins::APP_CENTER);
        if !self.volume.is_some_and(|v| v.exists(&program)) {
            return Err(String::from("The App Center is not installed."));
        }
        self.launches.push_back(LaunchRequest {
            name: program.last().cloned().unwrap_or_default(),
            path: path_text(&program),
            arguments: arguments(&self.status, run, job),
            token: None,
            start: Default::default(),
        });
        Ok(())
    }

    fn status(&self) -> Option<String> {
        let bytes = self.volume?.read(&volume::from_guest(&self.status)).ok()?;
        Some(String::from_utf8_lossy(&bytes).into_owned())
    }
}

/// Get started's state in the shell.
pub struct State {
    pub window: Option<Window>,
    /// It has the keyboard.
    pub focus: bool,
    /// What it shows; installs asked for go on while the window is closed.
    pub model: Model,
    /// When the helper's status file was last read.
    read: Option<Instant>,
}

impl Default for State {
    fn default() -> Self {
        Self { window: None, focus: false, model: Model::new(picks::PICKS), read: None }
    }
}

impl Shell {
    /// The Get started window, when open.
    pub fn get_started(&self) -> Option<&Window> {
        self.get_started.window.as_ref()
    }

    /// Whether it has the keyboard (not under the shell's other windows
    /// on top, when one of them took it since).
    pub fn get_started_focused(&self) -> bool {
        self.get_started.focus && self.get_started.window.is_some() && !self.taskmgr_focus && !self.markup_focused() && !self.viewer_focused()
    }

    /// Open Get started (or bring it back): it takes the keyboard, and
    /// asks the catalogue what it lists unless something is installing.
    pub fn open_get_started(&mut self) {
        if self.get_started.window.is_none() {
            self.get_started.window = Some(Window::new(self.screen, self.panel_scale(), picks::PICKS.len()));
        }
        self.menu = None;
        self.commit_rename();
        self.taskmgr_focus = false;
        self.screenshots.markup_focus = false;
        self.viewer.focus = false;
        self.get_started.focus = true;
        let mut helper = ShellHelper::new(self.volume.as_ref(), &mut self.task_launches, self.user.as_ref());
        self.get_started.model.ask(&mut helper, crate::shell::now());
    }

    pub(super) fn close_get_started(&mut self) {
        let had_keyboard = self.get_started_focused();
        self.get_started.window = None;
        self.get_started.focus = false;
        self.shell_window_closed(had_keyboard);
    }

    /// A user logged on: the window shows by itself the first time, where
    /// there are accounts and the App Center is installed.
    pub(super) fn get_started_logged_on(&mut self) {
        let Some(user) = self.user.as_ref().filter(|u| !u.is_legacy()) else { return };
        let hkcu = user.hkcu().join("\\");
        if self.accounts.is_none() || !self.app_center_installed() || shown(&hkcu) {
            return;
        }
        set_shown(&hkcu);
        self.open_get_started();
    }

    /// The user logged off: the window and what it knew go with the
    /// session.
    pub(super) fn get_started_logged_off(&mut self) {
        self.get_started = State::default();
    }

    /// Time passed: what the App Center's helper says now. Whether the
    /// window changed.
    pub(super) fn tick_get_started(&mut self) -> bool {
        let state = &mut self.get_started;
        if !state.model.busy() || self.login.is_some() {
            return false;
        }
        let now = crate::shell::now();
        if state.read.is_some_and(|at| now.saturating_duration_since(at) < READ_EVERY) {
            return false;
        }
        state.read = Some(now);
        let mut helper = ShellHelper::new(self.volume.as_ref(), &mut self.task_launches, self.user.as_ref());
        state.model.tick(&mut helper, now) && state.window.is_some()
    }

    /// A press over Get started (it is on top of the shell's other
    /// windows): None when it is not there, and it no longer has the
    /// keyboard.
    pub(super) fn get_started_down(&mut self, x: i32, y: i32, button: Button) -> Option<PointerOutcome> {
        if !self.get_started.window.as_ref().is_some_and(|w| w.rect.contains(x, y)) {
            self.get_started.focus = false;
            return None;
        }
        self.get_started.focus = true;
        self.taskmgr_focus = false;
        self.screenshots.markup_focus = false;
        self.viewer.focus = false;
        self.commit_rename();
        if button == Button::Left {
            let state = &mut self.get_started;
            let outcome = state.window.as_mut().expect("open").click(x, y, &state.model);
            self.get_started_outcome(outcome);
        }
        Some(PointerOutcome::Handled)
    }

    /// A key while Get started has the keyboard.
    pub(super) fn get_started_key(&mut self, key: Key, mods: Mods) -> bool {
        let state = &mut self.get_started;
        let Some(window) = state.window.as_mut() else {
            return false;
        };
        let outcome = window.key(key, mods, &state.model);
        self.get_started_outcome(outcome);
        true
    }

    fn get_started_outcome(&mut self, outcome: Outcome) {
        match outcome {
            Outcome::Nothing | Outcome::Redraw => {}
            Outcome::Close => self.close_get_started(),
            Outcome::Toggle(index) => {
                self.get_started.model.toggle(index);
            }
            Outcome::Install(index) => {
                self.get_started.model.install(index);
            }
            Outcome::InstallAll => {
                self.get_started.model.install_selected();
            }
            Outcome::Retry => {
                let mut helper = ShellHelper::new(self.volume.as_ref(), &mut self.task_launches, self.user.as_ref());
                self.get_started.model.ask(&mut helper, crate::shell::now());
            }
        }
    }

    pub(super) fn paint_get_started(&self, p: &mut Painter<'_>) {
        if let Some(window) = &self.get_started.window {
            window.paint(p, &self.get_started.model, self.get_started_focused());
        }
    }
}
