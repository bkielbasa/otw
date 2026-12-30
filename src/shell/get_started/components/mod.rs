//! The Components page (#3051): the runtimes and the browser many
//! programs need (the Visual C++ runtimes, the .NET Desktop Runtime, the
//! WebView2 Runtime, Firefox), offered once after a user's first sign-in
//! so they can be installed in advance, and later from Get started and
//! from Settings' About page. A program that will not start for lack of
//! one opens it with that row ticked ([`Shell::open_components_with`]).
//!
//! It is a page of the Get started window, so it is one window among the
//! others with a button on the taskbar, and never in the way: Skip is
//! always there, Esc closes it, and it shows by itself once a user (a
//! flag under their key).
//!
//! OTW ships none of the components. The rows, where each comes from,
//! its publisher's terms and whether it is installed are the App
//! Center's ([`status`]): it is started out of sight as `app-center-gui
//! --components`, as for Get started. Looking touches no network.
//! Install starts it once for all the ticked rows: one request for an
//! administrator's rights, then each file is downloaded from its
//! publisher, held, checked for the publisher's signature and run
//! (`apps/app-center/src/components.rs`). Without a network the page says
//! so and Install waits for one.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

mod asked;
pub mod model;
pub mod page;
pub mod status;
#[cfg(test)]
mod tests;

use std::time::Instant;

use super::window::Window;
use super::{ShellHelper, Shown, READ_EVERY};
use crate::shell::dock::pins;
use crate::shell::volume;
use crate::shell::{Button, Key, Mods, Shell, ShellWindow};
use crate::win32::registry;
use crate::win32::user::Painter;
pub use asked::ask_for;
use model::Model;
use page::{Outcome, Page};

/// The rows' names, for what opens the page with one ticked.
pub const VC_X64: &str = "vcredist-x64";
pub const VC_X86: &str = "vcredist-x86";
pub const DOTNET_DESKTOP: &str = "dotnet-desktop";
pub const WEBVIEW2: &str = "webview2";
pub const FIREFOX: &str = "firefox";

/// The value under the user's `Software\OTW\Shell` that says the page was
/// shown to them by itself.
const SHOWN: &str = "ComponentsShown";
const REG_DWORD: u32 = 4;
/// The helper's status file, in the user's local application data.
const STATUS: &str = "AppCenter\\components.txt";
/// What makes the App Center the helper (`app_center::components::ARG`).
pub const HELPER_ARGUMENT: &str = "--components";

/// Whether the page was shown by itself to the user of key `hkcu`.
pub fn shown(hkcu: &str) -> bool {
    registry::query(&format!("{hkcu}\\{}", pins::SAVED), SHOWN).is_some_and(|(_, data)| data.first().is_some_and(|&b| b != 0))
}

/// Remember that it was: it does not come back by itself.
pub fn set_shown(hkcu: &str) {
    registry::set(&format!("{hkcu}\\{}", pins::SAVED), SHOWN, REG_DWORD, &1u32.to_le_bytes());
    registry::flush();
}

/// Where Skip (Close, once something was asked for) leads.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Then {
    /// The window closes.
    #[default]
    Close,
    /// On to the programs most people need.
    Programs,
}

/// The page's state in the shell.
#[derive(Default)]
pub struct State {
    /// What it shows; an install asked for goes on while the window is
    /// closed.
    pub model: Model,
    pub page: Page,
    pub then: Then,
    /// When the helper's status file was last read.
    read: Option<Instant>,
    /// Whether there is a network, for a test without cards.
    #[cfg(test)]
    pub online: Option<bool>,
}

impl model::Helper for ShellHelper<'_> {
    fn start(&mut self, run: u64, job: &str) -> Result<(), String> {
        ShellHelper::start(self, run, job)
    }

    fn status(&self) -> Option<String> {
        ShellHelper::status(self)
    }

    fn cancel(&mut self, run: u64) {
        if let Some(volume) = self.volume {
            let _ = volume.write(&volume::from_guest(&format!("{}.cancel", self.status)), run.to_string().as_bytes());
        }
    }
}

/// The App Center's components helper as the shell runs it.
macro_rules! helper {
    ($shell:expr) => {
        ShellHelper::of($shell.volume.as_ref(), &mut $shell.task_launches, $shell.user.as_ref(), STATUS, HELPER_ARGUMENT)
    };
}

impl Shell {
    /// Open the Components page (Settings' row for it): its Skip closes
    /// the window.
    pub fn open_components(&mut self) {
        self.show_components(Then::Close);
    }

    /// Open the Components page with the row `id` ticked and no other
    /// ([`VC_X64`], [`VC_X86`], ...): for a program that did not start
    /// because that component is missing (#2969). Nothing is downloaded
    /// until the user presses Install there.
    pub fn open_components_with(&mut self, id: &str) {
        self.get_started.components.model.want(id);
        self.show_components(Then::Close);
    }

    /// Whether the Components page is what the Get started window shows.
    pub fn components_open(&self) -> bool {
        self.get_started.window.is_some() && self.get_started.shown == Shown::Components
    }

    /// Show the page in the Get started window (opened for it, or turned
    /// to it): it takes the keyboard, and asks what is installed unless
    /// something is installing.
    pub(in crate::shell) fn show_components(&mut self, then: Then) {
        if !self.components_open() {
            self.get_started.window = Some(Window::sized(self.screen, self.panel_scale(), page::WIDTH, page::HEIGHT));
            self.get_started.components.page = Page::default();
        }
        self.get_started.shown = Shown::Components;
        self.get_started.components.then = then;
        self.menu = None;
        self.commit_rename();
        self.use_window(ShellWindow::GetStarted);
        let mut helper = helper!(self);
        self.get_started.components.model.ask(&mut helper, crate::shell::now());
    }

    /// Whether the computer is on a network: a card with a link and an
    /// address. What the page fetches needs one.
    pub(in crate::shell) fn components_online(&self) -> bool {
        #[cfg(test)]
        if let Some(online) = self.get_started.components.online {
            return online;
        }
        crate::shell::network::connected(&crate::shell::network::tray_cards()) == Some(true)
    }

    /// Time passed: what the App Center's helper says now. Whether the
    /// window changed.
    pub(super) fn tick_components(&mut self) -> bool {
        if self.open_asked_components() {
            return true;
        }
        let state = &mut self.get_started.components;
        if !state.model.busy() || self.login.is_some() {
            return false;
        }
        let now = crate::shell::now();
        if state.read.is_some_and(|at| now.saturating_duration_since(at) < READ_EVERY) {
            return false;
        }
        state.read = Some(now);
        let mut helper = helper!(self);
        self.get_started.components.model.tick(&mut helper, now) && self.components_open()
    }

    /// A press on the page.
    pub(super) fn components_down(&mut self, x: i32, y: i32, button: Button) {
        let online = self.components_online();
        let state = &mut self.get_started;
        if let (Some(window), Button::Left) = (state.window.as_mut(), button) {
            let outcome = state.components.page.click(window, x, y, &state.components.model, online);
            self.components_outcome(outcome);
        }
    }

    /// A key while the page has the keyboard.
    pub(super) fn components_key(&mut self, key: Key, mods: Mods) -> bool {
        if self.get_started.window.is_none() {
            return false;
        }
        let online = self.components_online();
        let state = &mut self.get_started.components;
        let outcome = state.page.key(key, mods, &state.model, online);
        self.components_outcome(outcome);
        true
    }

    fn components_outcome(&mut self, outcome: Outcome) {
        let now = crate::shell::now();
        match outcome {
            Outcome::Nothing | Outcome::Redraw => {}
            Outcome::Close => self.close_get_started(),
            Outcome::Skip => match self.get_started.components.then {
                Then::Close => self.close_get_started(),
                Then::Programs => self.open_get_started(),
            },
            Outcome::Toggle(index) => {
                self.get_started.components.page.terms = None;
                self.get_started.components.model.toggle(index);
            }
            // The address is spelled out on the page; with a browser
            // there, it opens too.
            Outcome::Terms(index) => {
                let terms = self.get_started.components.model.rows.get(index).map(|row| row.terms.clone());
                if let Some(terms) = terms.filter(|terms| self.url_handler(terms).is_some()) {
                    self.open_url(&terms, false);
                }
            }
            Outcome::Retry(index) => {
                let mut helper = helper!(self);
                self.get_started.components.model.install(&mut helper, &[index], now);
            }
            Outcome::RetryList => {
                let mut helper = helper!(self);
                self.get_started.components.model.ask(&mut helper, now);
            }
            Outcome::Install => {
                self.get_started.components.page.terms = None;
                let rows = self.get_started.components.model.selected();
                let mut helper = helper!(self);
                self.get_started.components.model.install(&mut helper, &rows, now);
            }
            Outcome::Cancel => {
                let mut helper = helper!(self);
                self.get_started.components.model.cancel(&mut helper);
            }
        }
    }

    pub(super) fn paint_components(&self, p: &mut Painter<'_>) {
        let state = &self.get_started;
        if let Some(window) = &state.window {
            state.components.page.paint(p, window, &state.components.model, self.components_online(), self.get_started_focused());
        }
    }
}
