//! The Updates page: the installed programs that have a newer version,
//! updating one or all of them, skipping a version and pinning a program.
//! Plain state like the rest of [`super::app`]: [`super::app::App`] passes
//! it events and actions and paints what [`Updates::view`] describes.
//!
//! Each program goes through [`Phase`]s as [`crate::updater`] reports
//! them: queued, preparing, downloading, verifying, waiting for permission,
//! installing, then updated or failed (with a plain message and Retry).

use super::app::{Action, ButtonStyle, ButtonView, Effect, Kind, Notice, ProgressView};
use super::format::{self, Message};
use super::scroll::Scroll;
use crate::cli::human_size;
use crate::error::{Error, Result};
use crate::index::Index;
use crate::updater::{Job, Progress};
use crate::upgrade::{Available, Hold, State};

/// What the window's worker found when it checked: the updates and the
/// App Center's notes (pins, skips, what it installed).
#[derive(Debug, Clone, PartialEq)]
pub struct Checked {
    pub updates: Vec<Available>,
    pub state: State,
}

#[derive(Debug, Clone, PartialEq)]
pub enum CheckState {
    NotChecked,
    Checking,
    Ready,
    Failed(Message),
}

/// Where one program's update is.
#[derive(Debug, Clone, PartialEq)]
pub enum Phase {
    Idle,
    Queued,
    Preparing,
    Downloading {
        done: u64,
        total: Option<u64>,
    },
    Verifying,
    /// Downloaded and checked; waiting for the others.
    Downloaded,
    /// Waiting for the user's permission to install.
    Waiting,
    Installing,
    /// Its installer ended well; others in the batch are still running.
    Ran,
    Updated {
        version: String,
    },
    Failed(Message),
}

impl Phase {
    /// Part of the running batch.
    pub fn active(&self) -> bool {
        matches!(
            self,
            Phase::Queued
                | Phase::Preparing
                | Phase::Downloading { .. }
                | Phase::Verifying
                | Phase::Downloaded
                | Phase::Waiting
                | Phase::Installing
                | Phase::Ran
        )
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Item {
    pub key: String,
    pub available: Available,
    /// The installer's size, once known.
    pub size: Option<u64>,
    /// Looked up (size, whether it can be installed unattended).
    pub resolved: bool,
    /// Why it cannot be updated from here.
    pub blocked: Option<Message>,
    pub phase: Phase,
}

/// The name an update goes by in actions and progress: the package and
/// the uninstall key (one package can be installed twice, e.g. 32- and
/// 64-bit).
pub fn item_key(a: &Available) -> String {
    format!("{}|{}", a.id, a.app.key)
}

/// One program in the list.
#[derive(Debug, Clone, PartialEq)]
pub struct UpdateRowView {
    pub key: String,
    pub name: String,
    pub publisher: String,
    /// The program's own icon (file, index), from its uninstall entry.
    pub icon: Option<(String, i32)>,
    /// Seeds the letter tile drawn when there is no icon.
    pub tile_id: String,
    pub installed: String,
    pub available: String,
    /// "4.6 MiB", or empty while unknown.
    pub size: String,
    /// Why it is held back or cannot be updated here.
    pub note: Option<String>,
    /// What is happening now: "Downloading...", "Updated to 8.9.9.1".
    pub status: Option<(Kind, String)>,
    pub progress: Option<ProgressView>,
    pub error: Option<Message>,
    pub buttons: Vec<ButtonView>,
    /// Everything about the row in one sentence, for a screen reader.
    pub accessible_name: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct UpdatesView {
    pub title: String,
    pub summary: String,
    pub buttons: Vec<ButtonView>,
    pub progress: Option<ProgressView>,
    pub notice: Option<Notice>,
    pub rows: Vec<UpdateRowView>,
    /// Shown instead of rows: a title and a line.
    pub empty: Option<(String, String)>,
}

#[derive(Debug, Default)]
pub struct Updates {
    pub check: Option<CheckState>,
    pub items: Vec<Item>,
    pub state: State,
    running: bool,
    cancelling: bool,
    /// Programs in the running batch, for "2 of 3".
    batch_size: usize,
    /// The programs of the last batch, for its summary.
    batch: Vec<String>,
    /// The control the keyboard is on.
    pub focus: Option<Action>,
    pub scroll: Scroll,
}

fn button(
    label: impl Into<String>,
    action: Action,
    style: ButtonStyle,
    enabled: bool,
) -> ButtonView {
    ButtonView {
        label: label.into(),
        action,
        style,
        enabled,
    }
}

impl Updates {
    pub fn new() -> Updates {
        Updates {
            check: Some(CheckState::NotChecked),
            ..Default::default()
        }
    }

    pub fn check_state(&self) -> &CheckState {
        self.check.as_ref().unwrap_or(&CheckState::NotChecked)
    }

    pub fn running(&self) -> bool {
        self.running
    }

    pub fn busy(&self) -> bool {
        self.running || matches!(self.check_state(), CheckState::Checking)
    }

    fn item(&self, key: &str) -> Option<&Item> {
        self.items.iter().find(|i| i.key == key)
    }

    fn item_mut(&mut self, key: &str) -> Option<&mut Item> {
        self.items.iter_mut().find(|i| i.key == key)
    }

    /// Programs that "Update all" would update: not held back, not
    /// blocked, not done or running.
    pub fn updatable(&self) -> Vec<&Item> {
        self.items
            .iter()
            .filter(|i| {
                i.available.hold.is_none()
                    && i.blocked.is_none()
                    && matches!(i.phase, Phase::Idle | Phase::Failed(_))
            })
            .collect()
    }

    /// How many programs have an update waiting (for the page's tab).
    pub fn count(&self) -> usize {
        self.items
            .iter()
            .filter(|i| i.available.hold.is_none() && !matches!(i.phase, Phase::Updated { .. }))
            .count()
    }

    // ── Checking ────────────────────────────────────────────────────────

    /// Looks again at what is installed. Not while updating or checking.
    pub fn start_check(&mut self) -> Vec<Effect> {
        if self.busy() {
            return Vec::new();
        }
        self.check = Some(CheckState::Checking);
        vec![Effect::CheckUpdates]
    }

    pub fn checked(&mut self, result: Result<Checked>, index: Option<&Index>) -> Vec<Effect> {
        let c = match result {
            Ok(c) => c,
            Err(e) => {
                self.check = Some(CheckState::Failed(format::friendly_error(&e)));
                return Vec::new();
            }
        };
        self.check = Some(CheckState::Ready);
        self.state = c.state;
        let mut items: Vec<Item> = Vec::new();
        for a in c.updates {
            let key = item_key(&a);
            let old = self.items.iter().find(|i| i.key == key);
            items.push(Item {
                key,
                size: old.and_then(|o| o.size),
                resolved: old.is_some_and(|o| o.resolved),
                blocked: old.and_then(|o| o.blocked.clone()),
                // A failure stays on show until it is retried.
                phase: match old.map(|o| &o.phase) {
                    Some(p @ Phase::Failed(_)) => p.clone(),
                    Some(p) if p.active() => p.clone(),
                    _ => Phase::Idle,
                },
                available: a,
            });
        }
        // What was just updated stays listed, as updated, until the next
        // check that finds nothing new for it.
        for old in &self.items {
            if matches!(old.phase, Phase::Updated { .. }) && !items.iter().any(|i| i.key == old.key)
            {
                items.push(old.clone());
            }
        }
        self.items = items;
        self.keep_focus();
        self.resolve(index)
    }

    /// Looks up the size and installer of what has not been looked up.
    fn resolve(&mut self, index: Option<&Index>) -> Vec<Effect> {
        let Some(index) = index else {
            return Vec::new();
        };
        let jobs: Vec<Job> = self
            .items
            .iter_mut()
            .filter(|i| !i.resolved && !matches!(i.phase, Phase::Updated { .. }))
            .filter_map(|i| {
                i.resolved = true;
                Some(Job {
                    key: i.key.clone(),
                    package: index.get(&i.available.id)?.clone(),
                    previous: i.available.app.clone(),
                })
            })
            .collect();
        if jobs.is_empty() {
            Vec::new()
        } else {
            vec![Effect::ResolveUpdates { jobs }]
        }
    }

    /// The installer's size, or why it cannot be installed unattended.
    pub fn resolved(&mut self, key: &str, result: Result<Option<u64>>) {
        let Some(item) = self.item_mut(key) else {
            return;
        };
        match result {
            Ok(size) => item.size = size,
            Err(e @ Error::Unsupported(_)) => item.blocked = Some(format::friendly_error(&e)),
            // No installer of the new version suits this computer.
            Err(Error::NotFound(_)) => {
                item.blocked = Some(Message {
                    title: "Not available for this computer".into(),
                    detail: "The new version has no installer the App Center can use here.".into(),
                })
            }
            // The network: it is tried again when updating.
            Err(_) => {}
        }
    }

    // ── Updating ────────────────────────────────────────────────────────

    /// Starts updating `keys` (one batch at a time).
    pub fn start(&mut self, keys: &[String], index: Option<&Index>) -> Vec<Effect> {
        let Some(index) = index else {
            return Vec::new();
        };
        if self.running {
            return Vec::new();
        }
        let mut jobs = Vec::new();
        for key in keys {
            let Some(item) = self.items.iter_mut().find(|i| &i.key == key) else {
                continue;
            };
            if item.blocked.is_some() || !matches!(item.phase, Phase::Idle | Phase::Failed(_)) {
                continue;
            }
            let Some(package) = index.get(&item.available.id) else {
                continue;
            };
            item.phase = Phase::Queued;
            jobs.push(Job {
                key: item.key.clone(),
                package: package.clone(),
                previous: item.available.app.clone(),
            });
        }
        if jobs.is_empty() {
            return Vec::new();
        }
        self.running = true;
        self.cancelling = false;
        self.batch_size = jobs.len();
        self.batch = jobs.iter().map(|j| j.key.clone()).collect();
        // The keyboard stays where it was if that is still there, else on
        // Cancel.
        if !self
            .focus
            .as_ref()
            .is_some_and(|f| self.focusables().contains(f))
        {
            self.focus = self.focus.as_ref().map(|_| Action::CancelUpdates);
        }
        vec![Effect::RunUpdates { jobs }]
    }

    pub fn update_all(&mut self, index: Option<&Index>) -> Vec<Effect> {
        let keys: Vec<String> = self.updatable().iter().map(|i| i.key.clone()).collect();
        self.start(&keys, index)
    }

    pub fn cancel(&mut self) -> Vec<Effect> {
        if !self.running || self.cancelling {
            return Vec::new();
        }
        self.cancelling = true;
        vec![Effect::CancelUpdates]
    }

    pub fn progress(&mut self, p: Progress) -> Vec<Effect> {
        let key = p.key().to_string();
        if self.item(&key).is_none() {
            return Vec::new();
        }
        let mut effects = Vec::new();
        let phase = match p {
            Progress::Preparing { .. } => Phase::Preparing,
            Progress::Downloading { done, total, .. } => Phase::Downloading { done, total },
            Progress::Verifying { .. } => Phase::Verifying,
            Progress::Downloaded { .. } => Phase::Downloaded,
            Progress::WaitingForPermission { .. } => Phase::Waiting,
            Progress::Installing { .. } => Phase::Installing,
            Progress::Ran { .. } => Phase::Ran,
            Progress::Finished { result, .. } => match result {
                Ok(done) => {
                    if let Some(app) = &done.app {
                        self.state.record_from(&done.id, &done.version, &app.key, done.repo.as_deref());
                        effects.push(Effect::SaveState(self.state.clone()));
                        // Its name as the new version gives it ("7-Zip 26.06
                        // (x64)"); "from" keeps the old version.
                        if let Some(item) = self.item_mut(&key) {
                            item.available.app.name = app.name.clone();
                        }
                    }
                    Phase::Updated {
                        version: done
                            .app
                            .as_ref()
                            .map(|a| a.version.clone())
                            .filter(|v| !v.is_empty())
                            .unwrap_or(done.version),
                    }
                }
                Err(Error::Cancelled) => Phase::Idle,
                Err(e) => Phase::Failed(format::friendly_error(&e)),
            },
        };
        if let Some(item) = self.item_mut(&key) {
            item.phase = phase;
        }
        effects
    }

    /// How many of the last batch were updated, and how many failed.
    pub fn batch_summary(&self) -> (usize, usize) {
        let of_batch = || self.items.iter().filter(|i| self.batch.contains(&i.key));
        (
            of_batch()
                .filter(|i| matches!(i.phase, Phase::Updated { .. }))
                .count(),
            of_batch()
                .filter(|i| matches!(i.phase, Phase::Failed(_)))
                .count(),
        )
    }

    /// The batch has ended: look at the registry again.
    pub fn batch_done(&mut self) -> Vec<Effect> {
        self.running = false;
        self.cancelling = false;
        for i in &mut self.items {
            if i.phase.active() {
                i.phase = Phase::Idle;
            }
        }
        if self.focus == Some(Action::CancelUpdates) {
            self.focus = Some(Action::UpdateAll);
        }
        let effects = self.start_check();
        self.keep_focus();
        effects
    }

    /// The keyboard's control went away (disabled or gone): the first one
    /// there is instead, so that the keyboard is never lost.
    fn keep_focus(&mut self) {
        if self.focus.is_none() {
            return;
        }
        let all = self.focusables();
        // With nothing to go to (all disabled while checking) it waits
        // where it is.
        if !self.focus.as_ref().is_some_and(|f| all.contains(f)) && !all.is_empty() {
            self.focus = all.into_iter().next();
        }
    }

    // ── Skip and pin ────────────────────────────────────────────────────

    fn hold_of(&self, id: &str, version: &str) -> Option<Hold> {
        if self.state.is_pinned(id) {
            Some(Hold::Pinned)
        } else if self.state.skipped(id) == Some(version) {
            Some(Hold::Skipped)
        } else {
            None
        }
    }

    fn refresh_holds(&mut self) {
        let holds: Vec<Option<Hold>> = self
            .items
            .iter()
            .map(|i| self.hold_of(&i.available.id, &i.available.available))
            .collect();
        for (i, h) in self.items.iter_mut().zip(holds) {
            i.available.hold = h;
        }
    }

    /// Skip / stop skipping / pin / unpin the program of `key`; the state
    /// file is saved.
    pub fn hold(&mut self, action: &Action) -> Vec<Effect> {
        let (key, what) = match action {
            Action::Skip(k) => (k, 0),
            Action::Unskip(k) => (k, 1),
            Action::Pin(k) => (k, 2),
            Action::Unpin(k) => (k, 3),
            _ => return Vec::new(),
        };
        let Some(item) = self.item(key) else {
            return Vec::new();
        };
        if item.phase.active() {
            return Vec::new();
        }
        let (id, version) = (item.available.id.clone(), item.available.available.clone());
        match what {
            0 => self.state.skip(&id, &version),
            1 => {
                self.state.skips.remove(&id.to_lowercase());
            }
            2 => self.state.pin(&id, true),
            _ => self.state.pin(&id, false),
        }
        self.refresh_holds();
        // The keyboard moves to the button that took the place of this one.
        let swapped = match action {
            Action::Skip(k) => Action::Unskip(k.clone()),
            Action::Unskip(k) => Action::Skip(k.clone()),
            Action::Pin(k) => Action::Unpin(k.clone()),
            Action::Unpin(k) => Action::Pin(k.clone()),
            _ => unreachable!(),
        };
        if self.focus.as_ref() == Some(action) {
            self.focus = Some(swapped);
        }
        vec![Effect::SaveState(self.state.clone())]
    }

    // ── Views ───────────────────────────────────────────────────────────

    /// The running batch: which one is on, of how many.
    fn batch_progress(&self) -> Option<ProgressView> {
        if !self.running {
            return None;
        }
        // Done: installed (the rest of the batch may still be running) or
        // finished one way or another.
        let pending: Vec<&Item> = self
            .items
            .iter()
            .filter(|i| i.phase.active() && i.phase != Phase::Ran)
            .collect();
        let total = self.batch_size.max(1);
        let done = total.saturating_sub(pending.len());
        let current = pending
            .iter()
            .find(|i| !matches!(i.phase, Phase::Queued | Phase::Downloaded))
            .or(pending.first());
        let label = match current {
            Some(i) if total > 1 => format!(
                "{done} of {total} done · {} — {}",
                i.available.app.name,
                phase_text(&i.phase).to_lowercase()
            ),
            Some(i) => format!(
                "Updating {} — {}",
                i.available.app.name,
                phase_text(&i.phase).to_lowercase()
            ),
            None => "Finishing...".into(),
        };
        Some(ProgressView {
            fraction: Some(done as f32 / total as f32),
            label,
        })
    }

    /// For the status bar.
    pub fn status_text(&self) -> Option<(Kind, String)> {
        if self.running {
            return self.batch_progress().map(|p| (Kind::Info, p.label));
        }
        None
    }

    pub fn view(&self) -> UpdatesView {
        let mut v = UpdatesView {
            title: "Updates".into(),
            summary: String::new(),
            buttons: Vec::new(),
            progress: None,
            notice: None,
            rows: Vec::new(),
            empty: None,
        };
        let n = self.updatable().len();
        let held = self
            .items
            .iter()
            .filter(|i| i.available.hold.is_some() && !matches!(i.phase, Phase::Updated { .. }))
            .count();
        match self.check_state() {
            CheckState::NotChecked | CheckState::Checking if self.items.is_empty() => {
                v.summary = "Looking for newer versions of your apps...".into();
                v.progress = Some(ProgressView {
                    fraction: None,
                    label: "Checking for updates...".into(),
                });
                v.empty = Some(("Checking for updates".into(), "This takes a moment.".into()));
                return v;
            }
            CheckState::Failed(m) => {
                v.notice = Some(Notice {
                    kind: Kind::Error,
                    title: format!("Couldn't check for updates: {}", m.title),
                    detail: m.detail.clone(),
                });
            }
            _ => {}
        }
        v.summary = if self.running {
            String::new()
        } else {
            let mut s = match n {
                0 if self
                    .items
                    .iter()
                    .all(|i| matches!(i.phase, Phase::Updated { .. })) =>
                {
                    "Your apps are up to date.".to_string()
                }
                0 => "Nothing to update right now.".to_string(),
                1 => "1 app can be updated.".to_string(),
                n => format!("{n} apps can be updated."),
            };
            if held > 0 {
                s.push_str(&format!(
                    " {held} {} held back by you.",
                    if held == 1 { "is" } else { "are" }
                ));
            }
            s
        };
        if self.running {
            v.buttons.push(button(
                if self.cancelling {
                    "Cancelling..."
                } else {
                    "Cancel"
                },
                Action::CancelUpdates,
                ButtonStyle::Secondary,
                !self.cancelling,
            ));
            v.progress = self.batch_progress();
        } else {
            v.buttons.push(button(
                if n > 1 {
                    format!("Update all ({n})")
                } else {
                    "Update all".to_string()
                },
                Action::UpdateAll,
                ButtonStyle::Primary,
                n > 0,
            ));
            let checking = matches!(self.check_state(), CheckState::Checking);
            v.buttons.push(button(
                if checking {
                    "Checking..."
                } else {
                    "Check again"
                },
                Action::CheckUpdates,
                ButtonStyle::Secondary,
                !checking,
            ));
        }
        if self.items.is_empty() {
            if !matches!(self.check_state(), CheckState::Failed(_)) {
                v.empty = Some((
                    "Your apps are up to date".into(),
                    "Apps you installed have no newer versions right now. The App Center \
                     checks again each time it starts."
                        .into(),
                ));
            }
            return v;
        }
        v.rows = self.items.iter().map(|i| self.row(i)).collect();
        v
    }

    fn row(&self, i: &Item) -> UpdateRowView {
        let a = &i.available;
        let name = a.app.name.clone();
        let mut buttons = Vec::new();
        let idle = matches!(i.phase, Phase::Idle | Phase::Failed(_));
        if idle {
            let label = if matches!(i.phase, Phase::Failed(_)) {
                "Retry"
            } else {
                "Update"
            };
            buttons.push(button(
                label,
                Action::Update(i.key.clone()),
                if a.hold.is_none() {
                    ButtonStyle::Primary
                } else {
                    ButtonStyle::Secondary
                },
                i.blocked.is_none() && !self.running,
            ));
            let skipped = self.state.skipped(&a.id) == Some(a.available.as_str());
            buttons.push(if skipped {
                button(
                    "Don't skip",
                    Action::Unskip(i.key.clone()),
                    ButtonStyle::Secondary,
                    true,
                )
            } else {
                button(
                    "Skip this version",
                    Action::Skip(i.key.clone()),
                    ButtonStyle::Secondary,
                    true,
                )
            });
            buttons.push(if self.state.is_pinned(&a.id) {
                button(
                    "Unpin",
                    Action::Unpin(i.key.clone()),
                    ButtonStyle::Secondary,
                    true,
                )
            } else {
                button(
                    "Pin",
                    Action::Pin(i.key.clone()),
                    ButtonStyle::Secondary,
                    true,
                )
            });
        }
        let note = if let Some(b) = &i.blocked {
            Some(format!("{}. {}", b.title, b.detail))
        } else {
            match a.hold {
                Some(Hold::Pinned) => Some(
                    "Pinned: it stays at this version. Update all leaves it alone.".to_string(),
                ),
                Some(Hold::Skipped) => Some(format!(
                    "You skipped version {}. You'll be told about the next one.",
                    a.available
                )),
                None => None,
            }
        };
        let (status, progress, error) = match &i.phase {
            Phase::Idle => (None, None, None),
            Phase::Updated { version } => (
                Some((Kind::Success, format!("Updated to {version}"))),
                None,
                None,
            ),
            Phase::Failed(m) => (Some((Kind::Error, m.title.clone())), None, Some(m.clone())),
            Phase::Downloading { done, total } => (
                Some((Kind::Info, phase_text(&i.phase))),
                Some(ProgressView {
                    fraction: format::fraction(*done, *total),
                    label: if *done == 0 && total.is_none() {
                        "Connecting...".into()
                    } else {
                        format::progress_label(*done, *total)
                    },
                }),
                None,
            ),
            p => (
                Some((Kind::Info, phase_text(p))),
                matches!(p, Phase::Preparing | Phase::Verifying | Phase::Installing).then(|| {
                    ProgressView {
                        fraction: None,
                        label: String::new(),
                    }
                }),
                None,
            ),
        };
        let size = i.size.map(human_size).unwrap_or_default();
        let mut accessible = format!("{name}");
        if !a.app.publisher.is_empty() {
            accessible.push_str(&format!(", by {}", a.app.publisher));
        }
        accessible.push_str(&format!(
            ". Installed version {}, new version {}",
            a.app.version, a.available
        ));
        if !size.is_empty() {
            accessible.push_str(&format!(", download {size}"));
        }
        accessible.push('.');
        if let Some(n) = &note {
            accessible.push_str(&format!(" {n}"));
        }
        if let Some((_, s)) = &status {
            accessible.push_str(&format!(" {s}"));
            if let Some(p) = &progress {
                if let Some(f) = p.fraction {
                    accessible.push_str(&format!(", {}%", (f * 100.0) as u32));
                }
            }
            accessible.push('.');
        }
        if let Some(e) = &error {
            accessible.push_str(&format!(" {}", e.detail));
        }
        UpdateRowView {
            key: i.key.clone(),
            name,
            publisher: a.app.publisher.clone(),
            icon: a.app.icon.clone(),
            tile_id: a.id.clone(),
            installed: a.app.version.clone(),
            available: a.available.clone(),
            size,
            note,
            status,
            progress,
            error,
            buttons,
            accessible_name: accessible,
        }
    }

    // ── Keyboard ────────────────────────────────────────────────────────

    /// The controls Tab moves through, in order: the page's buttons, then
    /// each program's.
    pub fn focusables(&self) -> Vec<Action> {
        let v = self.view();
        let mut out: Vec<Action> = v
            .buttons
            .iter()
            .filter(|b| b.enabled)
            .map(|b| b.action.clone())
            .collect();
        for r in &v.rows {
            out.extend(
                r.buttons
                    .iter()
                    .filter(|b| b.enabled)
                    .map(|b| b.action.clone()),
            );
        }
        out
    }

    /// Tab (`forward`) or Shift+Tab.
    pub fn focus_next(&mut self, forward: bool) {
        let all = self.focusables();
        if all.is_empty() {
            self.focus = None;
            return;
        }
        let at = self
            .focus
            .as_ref()
            .and_then(|f| all.iter().position(|a| a == f));
        let next = match (at, forward) {
            (None, true) => 0,
            (None, false) => all.len() - 1,
            (Some(i), true) => (i + 1) % all.len(),
            (Some(i), false) => (i + all.len() - 1) % all.len(),
        };
        self.focus = Some(all[next].clone());
    }

    /// Up/Down: the same button of the program above or below (or the
    /// page's buttons above the first).
    pub fn focus_row(&mut self, down: bool) {
        let v = self.view();
        let mut grid: Vec<Vec<Action>> = vec![v
            .buttons
            .iter()
            .filter(|b| b.enabled)
            .map(|b| b.action.clone())
            .collect()];
        for r in &v.rows {
            grid.push(
                r.buttons
                    .iter()
                    .filter(|b| b.enabled)
                    .map(|b| b.action.clone())
                    .collect(),
            );
        }
        let here = self.focus.as_ref().and_then(|f| {
            grid.iter()
                .enumerate()
                .find_map(|(r, row)| row.iter().position(|a| a == f).map(|c| (r, c)))
        });
        let (row, col) = match here {
            Some(rc) => rc,
            None => {
                self.focus_next(down);
                return;
            }
        };
        let mut r = row as isize;
        loop {
            r += if down { 1 } else { -1 };
            if r < 0 || r as usize >= grid.len() {
                return;
            }
            let cells = &grid[r as usize];
            if !cells.is_empty() {
                self.focus = Some(cells[col.min(cells.len() - 1)].clone());
                return;
            }
        }
    }

    /// The row of the focused control, to scroll it into view.
    pub fn focused_row(&self) -> Option<usize> {
        let f = self.focus.as_ref()?;
        self.view()
            .rows
            .iter()
            .position(|r| r.buttons.iter().any(|b| &b.action == f))
    }

    /// What a screen reader would say for `action`'s control.
    pub fn describe(&self, action: &Action) -> String {
        let row_of = |key: &str| self.item(key).map(|i| self.row(i));
        match action {
            Action::UpdateAll => {
                let n = self.updatable().len();
                format!(
                    "Update all, button. Updates {n} {}.",
                    if n == 1 { "app" } else { "apps" }
                )
            }
            Action::CheckUpdates => "Check again, button. Looks for updates now.".into(),
            Action::CancelUpdates => {
                "Cancel, button. Stops the updates that have not started installing.".into()
            }
            Action::Update(k)
            | Action::Skip(k)
            | Action::Unskip(k)
            | Action::Pin(k)
            | Action::Unpin(k) => {
                let Some(r) = row_of(k) else {
                    return String::new();
                };
                let label = r
                    .buttons
                    .iter()
                    .find(|b| &b.action == action)
                    .map(|b| b.label.clone())
                    .unwrap_or_default();
                format!("{label}, button. {}", r.accessible_name)
            }
            _ => String::new(),
        }
    }
}

/// What a phase is called on screen.
pub fn phase_text(p: &Phase) -> String {
    match p {
        Phase::Idle => String::new(),
        Phase::Queued => "Waiting to start...".into(),
        Phase::Preparing => "Getting ready...".into(),
        Phase::Downloading { .. } => "Downloading...".into(),
        Phase::Verifying => "Checking the download...".into(),
        Phase::Downloaded => "Downloaded and checked, ready to install".into(),
        Phase::Waiting => "Waiting for your permission: approve the request on screen".into(),
        Phase::Installing => "Installing...".into(),
        Phase::Ran => "Installed, finishing up...".into(),
        Phase::Updated { version } => format!("Updated to {version}"),
        Phase::Failed(m) => m.title.clone(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::index::Index;
    use crate::select::Preferences;
    use crate::source::IndexOrigin;
    use crate::ui::app::{App, Event, Page};
    use crate::upgrade::tests::app as installed;
    use crate::upgrade::{Installed, InstalledApp, MatchedBy};
    use std::path::PathBuf;

    const NPP: &str = "Notepad++.Notepad++|Notepad++";
    const SEVEN: &str = "7zip.7zip|7-Zip";

    fn index() -> Index {
        Index::from_sqlite(
            &std::fs::read(concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/tests/fixtures/index.db"
            ))
            .unwrap(),
        )
        .unwrap()
    }

    fn npp_app(version: &str) -> InstalledApp {
        let mut a = installed(
            "Notepad++",
            "Notepad++ (64-bit x64)",
            "Notepad++ Team",
            version,
        );
        a.icon = Some(("C:\\Program Files\\Notepad++\\notepad++.exe".into(), 0));
        a
    }

    fn available(app: InstalledApp, id: &str, new: &str) -> Available {
        Available {
            app,
            id: id.into(),
            package_name: id.into(),
            available: new.into(),
            matched_by: MatchedBy::Recorded,
            hold: None,
        }
    }

    fn two_updates() -> Checked {
        Checked {
            updates: vec![
                available(npp_app("8.9.8"), "Notepad++.Notepad++", "8.9.9.1"),
                available(
                    installed("7-Zip", "7-Zip 24.09 (x64)", "Igor Pavlov", "24.09"),
                    "7zip.7zip",
                    "26.06",
                ),
            ],
            state: State::default(),
        }
    }

    /// The window once the index is in, and what loading it asked for.
    fn started() -> (App, Vec<Effect>) {
        let (mut app, _) = App::new(PathBuf::from("d"), Preferences::default());
        app.list.set_viewport(300);
        let fx = app.on_event(Event::IndexLoaded(Ok((index(), IndexOrigin::Cache))));
        (app, fx)
    }

    /// With the two updates listed and their sizes known.
    fn listed() -> App {
        let (mut app, _) = started();
        let fx = app.on_event(Event::UpdatesChecked(Ok(two_updates())));
        let [Effect::ResolveUpdates { jobs }] = &fx[..] else {
            panic!("{fx:?}")
        };
        assert_eq!(jobs.len(), 2);
        assert_eq!(jobs[0].package.id, "Notepad++.Notepad++");
        assert_eq!(jobs[0].previous.version, "8.9.8");
        app.on_event(Event::UpdateResolved {
            key: NPP.into(),
            result: Ok(Some(6_400_000)),
        });
        app.on_event(Event::UpdateResolved {
            key: SEVEN.into(),
            result: Ok(Some(1_600_000)),
        });
        app.show_page(Page::Updates);
        app
    }

    fn labels(b: &[ButtonView]) -> Vec<(&str, bool)> {
        b.iter().map(|b| (b.label.as_str(), b.enabled)).collect()
    }

    fn row<'a>(v: &'a UpdatesView, key: &str) -> &'a UpdateRowView {
        v.rows.iter().find(|r| r.key == key).unwrap()
    }

    fn finished(key: &str, version: &str) -> Event {
        Event::Update(Progress::Finished {
            key: key.into(),
            result: Ok(Installed {
                id: key.split('|').next().unwrap().into(),
                version: version.into(),
                app: Some(InstalledApp {
                    version: version.into(),
                    ..npp_app(version)
                }),
                repo: None,
            }),
        })
    }

    #[test]
    fn installed_programs_are_checked_when_the_index_arrives() {
        let (mut app, fx) = started();
        assert!(fx.contains(&Effect::CheckUpdates), "{fx:?}");
        assert!(app.busy());
        assert_eq!(app.updates_tab_label(), "Updates");
        // The page shows that it is checking.
        app.show_page(Page::Updates);
        let v = app.updates_view();
        assert!(v.empty.unwrap().0.contains("Checking"));
        assert!(v.progress.is_some());
        // Checking again while checking does nothing.
        assert!(app.action(&Action::CheckUpdates).is_empty());
        app.on_event(Event::UpdatesChecked(Ok(two_updates())));
        assert_eq!(app.updates_tab_label(), "Updates (2)");
    }

    #[test]
    fn rows_show_icons_from_the_uninstall_entries() {
        // #613: the updated programs as their uninstall keys tell of
        // them: DisplayIcon with an index, none (so the uninstaller's).
        let entry = |key: &str, values: &[(&str, &str)]| {
            let values: Vec<(String, crate::upgrade::RegValue)> = values
                .iter()
                .map(|(n, v)| (n.to_string(), crate::upgrade::RegValue::Text(v.to_string())))
                .collect();
            InstalledApp::from_values(key, &values, crate::upgrade::Scope::Machine, None).unwrap()
        };
        let npp = entry(
            "Notepad++",
            &[
                ("DisplayName", "Notepad++ (64-bit x64)"),
                ("DisplayVersion", "8.9.8"),
                (
                    "DisplayIcon",
                    "\"C:\\Program Files\\Notepad++\\notepad++.exe\",0",
                ),
                (
                    "UninstallString",
                    "\"C:\\Program Files\\Notepad++\\uninstall.exe\"",
                ),
            ],
        );
        let seven = entry(
            "7-Zip",
            &[
                ("DisplayName", "7-Zip 24.09 (x64)"),
                ("DisplayVersion", "24.09"),
                (
                    "UninstallString",
                    "\"C:\\Program Files\\7-Zip\\Uninstall.exe\"",
                ),
            ],
        );
        let (mut app, _) = started();
        app.on_event(Event::UpdatesChecked(Ok(Checked {
            updates: vec![
                available(npp, "Notepad++.Notepad++", "8.9.9.1"),
                available(seven, "7zip.7zip", "26.06"),
            ],
            state: State::default(),
        })));
        app.show_page(Page::Updates);
        let v = app.updates_view();
        assert_eq!(
            row(&v, NPP).icon,
            Some(("C:\\Program Files\\Notepad++\\notepad++.exe".into(), 0))
        );
        assert_eq!(
            row(&v, SEVEN).icon,
            Some(("C:\\Program Files\\7-Zip\\Uninstall.exe".into(), 0))
        );
    }

    #[test]
    fn the_list_shows_versions_sizes_and_icons() {
        let app = listed();
        let v = app.updates_view();
        assert_eq!(v.summary, "2 apps can be updated.");
        assert_eq!(
            labels(&v.buttons),
            [("Update all (2)", true), ("Check again", true)]
        );
        // By name, as the library sorts them (here in the order given).
        let npp = row(&v, NPP);
        assert_eq!(npp.name, "Notepad++ (64-bit x64)");
        assert_eq!(npp.publisher, "Notepad++ Team");
        assert_eq!(
            (npp.installed.as_str(), npp.available.as_str()),
            ("8.9.8", "8.9.9.1")
        );
        assert_eq!(npp.size, "6.1 MiB");
        assert_eq!(
            npp.icon.as_ref().unwrap().0,
            "C:\\Program Files\\Notepad++\\notepad++.exe"
        );
        assert_eq!(npp.tile_id, "Notepad++.Notepad++");
        assert_eq!(
            labels(&npp.buttons),
            [("Update", true), ("Skip this version", true), ("Pin", true)]
        );
        assert!(npp.status.is_none() && npp.progress.is_none() && npp.note.is_none());
        assert_eq!(
            npp.accessible_name,
            "Notepad++ (64-bit x64), by Notepad++ Team. Installed version 8.9.8, new version \
             8.9.9.1, download 6.1 MiB."
        );
    }

    #[test]
    fn update_all_is_one_click_and_shows_each_step() {
        let mut app = listed();
        let fx = app.action(&Action::UpdateAll);
        let [Effect::RunUpdates { jobs }] = &fx[..] else {
            panic!("{fx:?}")
        };
        assert_eq!(
            jobs.iter().map(|j| j.key.as_str()).collect::<Vec<_>>(),
            [NPP, SEVEN]
        );
        // One batch at a time.
        assert!(app.action(&Action::UpdateAll).is_empty());
        assert!(app.action(&Action::Update(NPP.into())).is_empty());
        let v = app.updates_view();
        assert_eq!(labels(&v.buttons), [("Cancel", true)]);
        assert_eq!(
            row(&v, NPP).status.as_ref().unwrap().1,
            "Waiting to start..."
        );
        assert!(row(&v, NPP).buttons.is_empty());

        let step = |app: &mut App, p: Progress| {
            assert!(app.on_event(Event::Update(p)).is_empty());
            app.updates_view()
        };
        let v = step(&mut app, Progress::Preparing { key: NPP.into() });
        assert_eq!(row(&v, NPP).status.as_ref().unwrap().1, "Getting ready...");
        let v = step(
            &mut app,
            Progress::Downloading {
                key: NPP.into(),
                done: 3_200_000,
                total: Some(6_400_000),
            },
        );
        let r = row(&v, NPP);
        assert_eq!(r.status.as_ref().unwrap().1, "Downloading...");
        let p = r.progress.as_ref().unwrap();
        assert_eq!(p.fraction, Some(0.5));
        assert!(
            p.label.starts_with("3.1 MiB of 6.1 MiB (50%)"),
            "{}",
            p.label
        );
        assert!(
            r.accessible_name.ends_with("Downloading..., 50%."),
            "{}",
            r.accessible_name
        );
        let overall = v.progress.unwrap();
        assert_eq!(overall.fraction, Some(0.0));
        assert_eq!(
            overall.label,
            "0 of 2 done · Notepad++ (64-bit x64) — downloading..."
        );
        assert_eq!(app.status_line().text, overall.label);
        let v = step(&mut app, Progress::Verifying { key: NPP.into() });
        assert_eq!(
            row(&v, NPP).status.as_ref().unwrap().1,
            "Checking the download..."
        );
        step(&mut app, Progress::Downloaded { key: NPP.into() });
        let v = step(&mut app, Progress::WaitingForPermission { key: NPP.into() });
        assert!(row(&v, NPP)
            .status
            .as_ref()
            .unwrap()
            .1
            .contains("permission"));
        let v = step(&mut app, Progress::Installing { key: NPP.into() });
        assert_eq!(row(&v, NPP).status.as_ref().unwrap().1, "Installing...");
        assert_eq!(row(&v, NPP).progress.as_ref().unwrap().fraction, None);

        // Done: shown as updated, and the App Center notes what it installed.
        let fx = app.on_event(finished(NPP, "8.9.9.1"));
        let [Effect::SaveState(state)] = &fx[..] else {
            panic!("{fx:?}")
        };
        assert_eq!(state.records[0].id, "Notepad++.Notepad++");
        assert_eq!(state.records[0].key, "Notepad++");
        let v = app.updates_view();
        assert_eq!(
            row(&v, NPP).status,
            Some((Kind::Success, "Updated to 8.9.9.1".into()))
        );
        assert_eq!(v.progress.unwrap().fraction, Some(0.5));
        app.on_event(finished(SEVEN, "26.06"));

        // The batch ends: a fresh look at the registry, and a summary.
        let fx = app.on_event(Event::UpdatesDone);
        assert_eq!(fx, [Effect::CheckUpdates]);
        assert_eq!(app.status_line().text, "2 apps updated.");
        assert_eq!(app.status_line().kind, Kind::Success);
        // Nothing left to update; what was updated stays listed as such.
        app.on_event(Event::UpdatesChecked(Ok(Checked {
            updates: Vec::new(),
            state: State::default(),
        })));
        let v = app.updates_view();
        assert_eq!(v.rows.len(), 2);
        assert_eq!(v.summary, "Your apps are up to date.");
        assert_eq!(
            labels(&v.buttons),
            [("Update all", false), ("Check again", true)]
        );
        assert_eq!(app.updates_tab_label(), "Updates");
        assert!(!app.busy());
    }

    /// Seen in the VM: one batch, 7-Zip's installer done while Notepad++'s
    /// runs; then everything updated, Update all disabled.
    #[test]
    fn the_batch_counts_what_has_installed_and_keeps_the_keyboard() {
        let mut app = listed();
        app.updates.focus = Some(Action::UpdateAll);
        app.action(&Action::UpdateAll);
        for p in [
            Progress::Downloaded { key: SEVEN.into() },
            Progress::Downloaded { key: NPP.into() },
            Progress::WaitingForPermission { key: SEVEN.into() },
            Progress::WaitingForPermission { key: NPP.into() },
            Progress::Installing { key: SEVEN.into() },
            Progress::Ran { key: SEVEN.into() },
            Progress::Installing { key: NPP.into() },
        ] {
            app.on_event(Event::Update(p));
        }
        let v = app.updates_view();
        let overall = v.progress.clone().unwrap();
        assert_eq!(overall.fraction, Some(0.5));
        assert_eq!(
            overall.label,
            "1 of 2 done · Notepad++ (64-bit x64) — installing..."
        );
        assert_eq!(
            row(&v, SEVEN).status.as_ref().unwrap().1,
            "Installed, finishing up..."
        );
        // The new version's registry name replaces the old one.
        app.on_event(Event::Update(Progress::Finished {
            key: SEVEN.into(),
            result: Ok(Installed {
                id: "7zip.7zip".into(),
                version: "26.06".into(),
                app: Some(installed(
                    "7-Zip",
                    "7-Zip 26.06 (x64)",
                    "Igor Pavlov",
                    "26.06",
                )),
                repo: None,
            }),
        }));
        app.on_event(finished(NPP, "8.9.9.1"));
        let r = app.updates_view();
        assert_eq!(row(&r, SEVEN).name, "7-Zip 26.06 (x64)");
        assert_eq!(
            row(&r, SEVEN).installed,
            "24.09",
            "\"from\" keeps the old version"
        );
        app.on_event(Event::UpdatesDone);
        app.on_event(Event::UpdatesChecked(Ok(Checked {
            updates: Vec::new(),
            state: State::default(),
        })));
        // Update all is disabled now: the keyboard moves to Check again.
        assert_eq!(app.updates.focus, Some(Action::CheckUpdates));
    }

    #[test]
    fn a_failure_is_explained_and_can_be_retried_alone() {
        let mut app = listed();
        app.action(&Action::UpdateAll);
        app.on_event(Event::Update(Progress::Finished {
            key: NPP.into(),
            result: Err(Error::Installer {
                name: "Notepad++.Notepad++ 8.9.9.1".into(),
                code: 2,
            }),
        }));
        app.on_event(Event::Update(Progress::Finished {
            key: SEVEN.into(),
            result: Err(Error::Declined),
        }));
        app.on_event(Event::UpdatesDone);
        assert_eq!(app.status_line().kind, Kind::Error);
        assert_eq!(
            app.status_line().text,
            "2 apps couldn't be updated. Select Retry to try again."
        );
        let v = app.updates_view();
        let r = row(&v, NPP);
        assert_eq!(
            r.status.as_ref().unwrap(),
            &(Kind::Error, "The installer reported a problem".into())
        );
        assert!(r.error.as_ref().unwrap().detail.contains("error code 2"));
        assert_eq!(labels(&r.buttons)[0], ("Retry", true));
        assert_eq!(
            row(&v, SEVEN).error.as_ref().unwrap().title,
            "Permission wasn't given"
        );
        // A check keeps the failure on show until it is retried.
        app.on_event(Event::UpdatesChecked(Ok(two_updates())));
        assert!(row(&app.updates_view(), NPP).error.is_some());
        let fx = app.action(&Action::Update(NPP.into()));
        let [Effect::RunUpdates { jobs }] = &fx[..] else {
            panic!("{fx:?}")
        };
        assert_eq!(jobs.len(), 1);
        assert_eq!(jobs[0].key, NPP);
        assert!(row(&app.updates_view(), NPP).error.is_none());
        // Its summary is about this batch alone (seen in the VM: "2 apps
        // updated" after updating one).
        app.on_event(finished(NPP, "8.9.9.1"));
        app.on_event(Event::UpdatesDone);
        assert_eq!(app.status_line().text, "1 app updated.");
    }

    #[test]
    fn skipping_and_pinning_hold_an_app_back() {
        let mut app = listed();
        let fx = app.action(&Action::Skip(NPP.into()));
        let [Effect::SaveState(state)] = &fx[..] else {
            panic!("{fx:?}")
        };
        assert_eq!(state.skipped("Notepad++.Notepad++"), Some("8.9.9.1"));
        let v = app.updates_view();
        let r = row(&v, NPP);
        assert_eq!(
            labels(&r.buttons),
            [("Update", true), ("Don't skip", true), ("Pin", true)]
        );
        assert_eq!(r.buttons[0].style, ButtonStyle::Secondary);
        assert!(r.note.as_ref().unwrap().contains("skipped version 8.9.9.1"));
        assert_eq!(v.summary, "1 app can be updated. 1 is held back by you.");
        assert_eq!(app.updates_tab_label(), "Updates (1)");
        // Update all leaves it alone; Update on its row still updates it.
        let fx = app.action(&Action::UpdateAll);
        let [Effect::RunUpdates { jobs }] = &fx[..] else {
            panic!("{fx:?}")
        };
        assert_eq!(
            jobs.iter().map(|j| j.key.as_str()).collect::<Vec<_>>(),
            [SEVEN]
        );
        app.on_event(Event::Update(Progress::Finished {
            key: SEVEN.into(),
            result: Err(Error::Cancelled),
        }));
        app.on_event(Event::UpdatesDone);

        let fx = app.action(&Action::Unskip(NPP.into()));
        let [Effect::SaveState(state)] = &fx[..] else {
            panic!("{fx:?}")
        };
        assert_eq!(state.skipped("Notepad++.Notepad++"), None);
        app.action(&Action::Pin(NPP.into()));
        let v = app.updates_view();
        let r = row(&v, NPP);
        assert_eq!(labels(&r.buttons)[2], ("Unpin", true));
        assert!(r.note.as_ref().unwrap().starts_with("Pinned"));
        assert!(app.updates.state.is_pinned("notepad++.notepad++"));
        app.action(&Action::Unpin(NPP.into()));
        assert!(row(&app.updates_view(), NPP).note.is_none());
        assert_eq!(app.updates_tab_label(), "Updates (2)");
    }

    #[test]
    fn what_cannot_be_updated_unattended_says_so_up_front() {
        let mut app = listed();
        app.on_event(Event::UpdateResolved {
            key: SEVEN.into(),
            result: Err(Error::Unsupported("no silent switch".into())),
        });
        let v = app.updates_view();
        let r = row(&v, SEVEN);
        assert_eq!(r.buttons[0].label, "Update");
        assert!(!r.buttons[0].enabled);
        assert!(r
            .note
            .as_ref()
            .unwrap()
            .starts_with("Can't update this app automatically"));
        assert_eq!(labels(&v.buttons)[0], ("Update all", true));
        let fx = app.action(&Action::UpdateAll);
        let [Effect::RunUpdates { jobs }] = &fx[..] else {
            panic!("{fx:?}")
        };
        assert_eq!(jobs.len(), 1);
        // A network failure while looking does not block it.
        app.on_event(Event::UpdateResolved {
            key: NPP.into(),
            result: Err(Error::Http("offline".into())),
        });
        assert!(row(&app.updates_view(), NPP).note.is_none());
    }

    #[test]
    fn cancelling_stops_what_has_not_started_installing() {
        let mut app = listed();
        app.action(&Action::UpdateAll);
        assert_eq!(app.action(&Action::CancelUpdates), [Effect::CancelUpdates]);
        assert!(app.action(&Action::CancelUpdates).is_empty());
        assert_eq!(
            labels(&app.updates_view().buttons),
            [("Cancelling...", false)]
        );
        for key in [NPP, SEVEN] {
            app.on_event(Event::Update(Progress::Finished {
                key: key.into(),
                result: Err(Error::Cancelled),
            }));
        }
        app.on_event(Event::UpdatesDone);
        let v = app.updates_view();
        assert_eq!(labels(&row(&v, NPP).buttons)[0], ("Update", true));
        assert!(row(&v, NPP).status.is_none());
    }

    #[test]
    fn a_failed_check_says_why_and_is_tried_again() {
        let (mut app, _) = started();
        app.on_event(Event::UpdatesChecked(Err(Error::Io(
            std::io::Error::other("denied"),
        ))));
        let fx = app.show_page(Page::Updates);
        assert_eq!(fx, [Effect::CheckUpdates], "opening the page tries again");
        app.on_event(Event::UpdatesChecked(Err(Error::Io(
            std::io::Error::other("denied"),
        ))));
        let v = app.updates_view();
        assert!(v
            .notice
            .unwrap()
            .title
            .starts_with("Couldn't check for updates"));
        assert!(v.empty.is_none());
        assert_eq!(labels(&v.buttons)[1], ("Check again", true));
        // Nothing found at all.
        app.on_event(Event::UpdatesDone);
        app.on_event(Event::UpdatesChecked(Ok(Checked {
            updates: Vec::new(),
            state: State::default(),
        })));
        assert_eq!(
            app.updates_view().empty.unwrap().0,
            "Your apps are up to date"
        );
    }

    #[test]
    fn pages_switch_by_tab_and_keyboard() {
        let (mut app, _) = started();
        assert_eq!(app.page(), Page::Discover);
        app.action(&Action::ShowPage(Page::Updates));
        assert_eq!(app.page(), Page::Updates);
        app.next_page();
        assert_eq!(app.page(), Page::Installed);
        app.next_page();
        assert_eq!(app.page(), Page::Repositories);
        app.next_page();
        assert_eq!(app.page(), Page::Discover);
        app.next_page();
        assert_eq!(app.page(), Page::Updates);
    }

    #[test]
    fn the_keyboard_reaches_every_control() {
        let mut app = listed();
        assert_eq!(
            app.updates.focusables(),
            [
                Action::UpdateAll,
                Action::CheckUpdates,
                Action::Update(NPP.into()),
                Action::Skip(NPP.into()),
                Action::Pin(NPP.into()),
                Action::Update(SEVEN.into()),
                Action::Skip(SEVEN.into()),
                Action::Pin(SEVEN.into()),
            ]
        );
        // Enter with nothing focused focuses the first control.
        assert!(app.activate_focus().is_empty());
        assert_eq!(app.updates.focus, Some(Action::UpdateAll));
        assert_eq!(
            app.status_line().text,
            "Update all, button. Updates 2 apps."
        );
        app.updates.focus_next(false);
        assert_eq!(
            app.updates.focus,
            Some(Action::Pin(SEVEN.into())),
            "Shift+Tab wraps"
        );
        app.updates.focus_next(true);
        assert_eq!(app.updates.focus, Some(Action::UpdateAll), "Tab wraps");
        // Down goes to the same button of the next row.
        app.updates.focus_next(true);
        app.updates.focus_row(true);
        assert_eq!(app.updates.focus, Some(Action::Skip(NPP.into())));
        app.updates.focus_row(true);
        assert_eq!(app.updates.focus, Some(Action::Skip(SEVEN.into())));
        assert_eq!(app.updates.focused_row(), Some(1));
        app.updates.focus_row(true);
        assert_eq!(
            app.updates.focus,
            Some(Action::Skip(SEVEN.into())),
            "stops at the end"
        );
        app.updates.focus_row(false);
        app.updates.focus_row(false);
        assert_eq!(app.updates.focus, Some(Action::CheckUpdates));
        // A screen reader is told the whole row with the button.
        app.updates.focus = Some(Action::Update(NPP.into()));
        assert_eq!(
            app.status_line().text,
            "Update, button. Notepad++ (64-bit x64), by Notepad++ Team. Installed version \
             8.9.8, new version 8.9.9.1, download 6.1 MiB."
        );
        // Enter on Skip skips, and the keyboard stays on that button.
        app.updates.focus = Some(Action::Skip(NPP.into()));
        let fx = app.activate_focus();
        assert!(matches!(&fx[..], [Effect::SaveState(_)]));
        assert_eq!(app.updates.focus, Some(Action::Unskip(NPP.into())));
        // Enter on Update starts it; the keyboard stays usable (Cancel).
        app.updates.focus = Some(Action::UpdateAll);
        let fx = app.activate_focus();
        assert!(matches!(&fx[..], [Effect::RunUpdates { .. }]));
        assert_eq!(app.updates.focus, Some(Action::CancelUpdates));
        assert!(app.updates.focusables().contains(&Action::CancelUpdates));
        app.on_event(Event::Update(Progress::Finished {
            key: SEVEN.into(),
            result: Err(Error::Cancelled),
        }));
        app.on_event(Event::UpdatesDone);
        assert_eq!(app.updates.focus, Some(Action::UpdateAll));
    }

    #[test]
    fn phases_have_plain_words() {
        for p in [
            Phase::Queued,
            Phase::Preparing,
            Phase::Downloading {
                done: 0,
                total: None,
            },
            Phase::Verifying,
            Phase::Downloaded,
            Phase::Waiting,
            Phase::Installing,
            Phase::Ran,
        ] {
            assert!(p.active());
            let t = phase_text(&p);
            assert!(!t.is_empty());
            for jargon in ["SHA", "hash", "elevat", "UAC", "msi", "exit"] {
                assert!(!t.contains(jargon), "{t}");
            }
        }
        assert!(!Phase::Idle.active());
        assert!(!Phase::Updated {
            version: "1".into()
        }
        .active());
    }
}
