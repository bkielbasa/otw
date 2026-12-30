//! What the Components page knows and does (#3051), without the window:
//! the rows the App Center's helper lists, which are ticked, how much the
//! ticked ones need and how much is free, and the one helper running at a
//! time (looking, or installing the whole list with one request for an
//! administrator's rights). Nothing here waits, and nothing is downloaded
//! before [`Model::install`]: looking touches no network.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::time::{Duration, Instant};

use super::status::{self, Listed, Progress, State};

/// How long the helper may say nothing new before it is given up (it
/// writes the bytes downloaded, and a beat every second while an
/// installer runs).
pub const STALL: Duration = Duration::from_secs(60);
/// What a row says when the helper was given up.
pub const NO_ANSWER: &str = "The App Center did not answer.";

/// The App Center's helper, as the page uses it (the shell's starts
/// `app-center-gui --components`; a test's is a fake).
pub trait Helper {
    /// Start it for run `run` with `job` (`look`, `install <id>...`).
    fn start(&mut self, run: u64, job: &str) -> Result<(), String>;
    /// Its status file's text now, when there is one.
    fn status(&self) -> Option<String>;
    /// Ask run `run` to stop.
    fn cancel(&mut self, run: u64);
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RowState {
    NotInstalled,
    /// Asked for; the helper has not come to it.
    Waiting,
    Downloading { done: u64, total: Option<u64> },
    /// Downloaded; its publisher's signature is being checked.
    Checking,
    Installing,
    Installed,
    /// Why; the row offers Retry.
    Failed(String),
    /// Stopped by Cancel before it was installed.
    Cancelled,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Row {
    pub id: String,
    pub name: String,
    pub site: String,
    pub download: u64,
    pub needs: u64,
    pub terms: String,
    pub state: RowState,
    /// Ticked for Install.
    pub selected: bool,
}

impl Row {
    /// Whether it can be asked for now: it has a box to tick.
    pub fn installable(&self) -> bool {
        matches!(self.state, RowState::NotInstalled | RowState::Failed(_) | RowState::Cancelled)
    }

    /// Whether the helper is at it, or will be.
    pub fn working(&self) -> bool {
        matches!(self.state, RowState::Waiting | RowState::Downloading { .. } | RowState::Checking | RowState::Installing)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum List {
    NotAsked,
    Asking,
    /// Why the helper could not say (the App Center is gone): Retry asks
    /// again.
    Failed(String),
    Ready,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Job {
    Look,
    /// These rows.
    Install(Vec<usize>),
}

#[derive(Debug)]
struct Running {
    run: u64,
    job: Job,
    /// The status text last read, and when it last changed.
    seen: Option<String>,
    changed: Instant,
    /// Cancel was pressed.
    cancelling: bool,
}

#[derive(Debug)]
pub struct Model {
    pub list: List,
    pub rows: Vec<Row>,
    /// The bytes free on drive C:, when the helper said.
    pub free: Option<u64>,
    /// Why the last Install installed nothing at all (the request for an
    /// administrator's rights was refused).
    pub message: Option<String>,
    /// A row to tick, alone, once the rows are known ([`Model::want`]).
    wanted: Option<String>,
    running: Option<Running>,
    runs: u64,
}

impl Default for Model {
    fn default() -> Self {
        Self { list: List::NotAsked, rows: Vec::new(), free: None, message: None, wanted: None, running: None, runs: 0 }
    }
}

fn row_of(listed: &Listed) -> Row {
    Row {
        id: listed.id.clone(),
        name: listed.name.clone(),
        site: listed.site.clone(),
        download: listed.download,
        needs: listed.needs,
        terms: listed.terms.clone(),
        state: if listed.installed { RowState::Installed } else { RowState::NotInstalled },
        selected: listed.ticked && !listed.installed,
    }
}

impl Model {
    /// Whether the helper runs.
    pub fn busy(&self) -> bool {
        self.running.is_some()
    }

    /// Whether components are being installed (Cancel shows).
    pub fn installing(&self) -> bool {
        self.running.as_ref().is_some_and(|r| matches!(r.job, Job::Install(_)))
    }

    /// Whether Cancel was pressed and the helper has not ended yet.
    pub fn cancelling(&self) -> bool {
        self.running.as_ref().is_some_and(|r| r.cancelling)
    }

    /// Whether an install was asked for since the page was read: the
    /// page's Skip says Close.
    pub fn started(&self) -> bool {
        self.installing() || self.rows.iter().any(|r| matches!(r.state, RowState::Failed(_) | RowState::Cancelled)) || self.message.is_some()
    }

    fn start(&mut self, helper: &mut dyn Helper, job: Job, text: &str, now: Instant) -> Result<(), String> {
        self.runs += 1;
        helper.start(self.runs, text)?;
        self.running = Some(Running { run: self.runs, job, seen: None, changed: now, cancelling: false });
        Ok(())
    }

    /// Ask which components there are and which are installed (the page
    /// opened, or Retry). Not while something runs. Rows read before stay
    /// until the answer comes.
    pub fn ask(&mut self, helper: &mut dyn Helper, now: Instant) {
        if self.busy() {
            return;
        }
        let started = self.start(helper, Job::Look, "look", now);
        if self.list != List::Ready {
            self.list = match started {
                Ok(()) => List::Asking,
                Err(why) => List::Failed(why),
            };
        }
    }

    /// Tick row `id` and no other (a program that would not start named
    /// what it lacks, #2969): now, or once the rows are known.
    pub fn want(&mut self, id: &str) {
        if self.rows.is_empty() {
            self.wanted = Some(id.to_string());
            return;
        }
        if self.busy() && self.installing() {
            return;
        }
        // (What the last Install said is about something else.)
        self.message = None;
        for row in &mut self.rows {
            row.selected = row.id == id && row.installable();
        }
    }

    /// The rows Install would install: the ticked ones that can be.
    pub fn selected(&self) -> Vec<usize> {
        (0..self.rows.len()).filter(|&i| self.rows[i].selected && self.rows[i].installable()).collect()
    }

    /// The bytes drive C: needs for the ticked rows.
    pub fn needed(&self) -> u64 {
        self.selected().iter().map(|&i| self.rows[i].needs).sum()
    }

    /// Whether drive C: has the room (or did not say how much it has).
    pub fn room(&self) -> bool {
        self.free.is_none_or(|free| self.needed() <= free)
    }

    /// Tick or untick a row that can be installed.
    pub fn toggle(&mut self, index: usize) -> bool {
        if self.installing() {
            return false;
        }
        match self.rows.get_mut(index) {
            Some(row) if row.installable() => {
                row.selected = !row.selected;
                true
            }
            _ => false,
        }
    }

    /// Install `rows` (the ticked ones, or one row's Retry) with one
    /// helper: one request for an administrator's rights for them all.
    pub fn install(&mut self, helper: &mut dyn Helper, rows: &[usize], now: Instant) -> bool {
        let rows: Vec<usize> = rows.iter().copied().filter(|&i| self.rows.get(i).is_some_and(Row::installable)).collect();
        if self.busy() || rows.is_empty() {
            return false;
        }
        let ids: Vec<&str> = rows.iter().map(|&i| self.rows[i].id.as_str()).collect();
        let job = format!("install {}", ids.join(" "));
        self.message = None;
        match self.start(helper, Job::Install(rows.clone()), &job, now) {
            Ok(()) => {
                for &i in &rows {
                    self.rows[i].state = RowState::Waiting;
                }
            }
            Err(why) => {
                for &i in &rows {
                    self.rows[i].state = RowState::Failed(why.clone());
                }
            }
        }
        true
    }

    /// Cancel: the helper is asked to stop. A download stops; an
    /// installer that runs ends first.
    pub fn cancel(&mut self, helper: &mut dyn Helper) -> bool {
        match self.running.as_mut() {
            Some(running) if matches!(running.job, Job::Install(_)) && !running.cancelling => {
                running.cancelling = true;
                helper.cancel(running.run);
                true
            }
            _ => false,
        }
    }

    /// Time passed: read what the helper says, give it up when it has
    /// said nothing new for [`STALL`]. Whether anything shown changed.
    pub fn tick(&mut self, helper: &mut dyn Helper, now: Instant) -> bool {
        let Some(running) = self.running.as_mut() else { return false };
        let text = helper.status().filter(|text| status::parse(text).is_some_and(|s| s.run == running.run.to_string()));
        if text.is_some() && text != running.seen {
            running.seen = text;
            running.changed = now;
            let said = running.seen.as_deref().and_then(status::parse).expect("parsed above");
            let job = running.job.clone();
            return self.heard(&job, said);
        }
        if now.saturating_duration_since(running.changed) >= STALL {
            let job = running.job.clone();
            self.running = None;
            match job {
                Job::Look if self.list != List::Ready => self.list = List::Failed(NO_ANSWER.into()),
                Job::Look => {}
                Job::Install(rows) => {
                    for i in rows {
                        if self.rows[i].working() {
                            self.rows[i].state = RowState::Failed(NO_ANSWER.into());
                        }
                    }
                }
            }
            return true;
        }
        false
    }

    /// What is installed and how much is free, as the helper says now.
    /// Rows known already keep their tick and why they failed.
    fn listed(&mut self, said: &status::Status) {
        if said.free.is_some() {
            self.free = said.free;
        }
        if said.components.is_empty() {
            return;
        }
        if self.rows.is_empty() {
            self.rows = said.components.iter().map(row_of).collect();
            if let Some(id) = self.wanted.take() {
                self.want(&id);
            }
        } else {
            for listed in &said.components {
                let Some(row) = self.rows.iter_mut().find(|r| r.id == listed.id) else { continue };
                match (listed.installed, &row.state) {
                    (true, _) => {
                        row.state = RowState::Installed;
                        row.selected = false;
                    }
                    (false, RowState::Installed) => row.state = RowState::NotInstalled,
                    (false, _) => {}
                }
            }
        }
        self.list = List::Ready;
    }

    /// The helper's status changed.
    fn heard(&mut self, job: &Job, said: status::Status) -> bool {
        if let Job::Install(rows) = job {
            for &i in rows {
                let Some((_, progress)) = said.rows.iter().find(|(id, _)| *id == self.rows[i].id) else { continue };
                self.rows[i].state = match progress.clone() {
                    Progress::Waiting => RowState::Waiting,
                    Progress::Downloading { done, total } => RowState::Downloading { done, total },
                    Progress::Checking => RowState::Checking,
                    Progress::Installing => RowState::Installing,
                    Progress::Installed => RowState::Installed,
                    Progress::Failed(why) => RowState::Failed(why),
                    Progress::Cancelled => RowState::Cancelled,
                };
                if self.rows[i].state == RowState::Installed {
                    self.rows[i].selected = false;
                }
            }
        }
        match said.state {
            State::Running => {}
            State::Done => {
                self.running = None;
                self.listed(&said);
            }
            State::Failed => {
                self.running = None;
                let why = said.error.clone().unwrap_or_else(|| String::from("It did not say why."));
                match job {
                    Job::Look if self.list != List::Ready => self.list = List::Failed(why),
                    Job::Look => {}
                    // Nothing was installed: the rows are as before, still
                    // ticked.
                    Job::Install(rows) => {
                        for &i in rows {
                            if self.rows[i].state != RowState::Installed {
                                self.rows[i].state = RowState::NotInstalled;
                            }
                        }
                        self.message = Some(why);
                        self.listed(&said);
                    }
                }
            }
        }
        // A row the helper ended without a word of did not get installed.
        if self.running.is_none() {
            for row in self.rows.iter_mut().filter(|r| r.working()) {
                row.state = RowState::Failed(NO_ANSWER.into());
            }
        }
        true
    }
}
