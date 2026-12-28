//! What the Get started page knows and does (#2439), without the window:
//! the rows (the picks the catalogue lists), each one's state, and the one
//! helper of the App Center running at a time (asking the catalogue, then
//! each install in turn). Nothing here waits: the helper is started and
//! its status file read again at each [`Model::tick`], so the shell goes
//! on while the network is slow, or gone.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::collections::VecDeque;
use std::time::{Duration, Instant};

use super::picks::Pick;
use super::status::{self, Offer, State, Step};

/// How long the helper may say nothing new before it is given up (it
/// writes the bytes downloaded, and a beat every second while an
/// installer runs).
pub const STALL: Duration = Duration::from_secs(60);
/// What a row says when the helper was given up.
pub const NO_ANSWER: &str = "The App Center did not answer.";

/// The App Center's helper, as the page uses it (the shell's starts
/// `app-center-gui --starter`; a test's is a fake).
pub trait Helper {
    /// Start it for run `run` with `job` (`offer <id>...`, `install <id>`).
    fn start(&mut self, run: u64, job: &str) -> Result<(), String>;
    /// Its status file's text now, when there is one.
    fn status(&self) -> Option<String>;
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RowState {
    NotInstalled,
    /// Asked for, behind another install.
    Waiting,
    Installing { step: Option<Step>, done: u64, total: Option<u64> },
    Installed,
    /// Why; the row offers Retry.
    Failed(String),
}

/// A kind of program and the catalogue's program that fills it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Row {
    pub category: &'static str,
    pub id: String,
    pub name: String,
    pub version: String,
    pub state: RowState,
    /// Ticked for "Install all selected".
    pub selected: bool,
}

impl Row {
    /// Whether it can be asked for now (Install, or Retry).
    pub fn installable(&self) -> bool {
        matches!(self.state, RowState::NotInstalled | RowState::Failed(_))
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Catalogue {
    NotAsked,
    Asking,
    /// Why it could not be read (no network, most often): Retry asks again.
    Failed(String),
    Ready,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Job {
    Offer,
    Install(usize),
}

#[derive(Debug)]
struct Running {
    run: u64,
    job: Job,
    /// The status text last read, and when it last changed.
    seen: Option<String>,
    changed: Instant,
}

/// The picks the catalogue lists, as rows: each pick's first id among
/// `offers` (any case); a pick none of whose ids is listed has no row.
pub fn rows(picks: &[Pick], offers: &[Offer]) -> Vec<Row> {
    picks
        .iter()
        .filter_map(|pick| {
            let offer = pick.ids.iter().find_map(|id| offers.iter().find(|o| o.id.eq_ignore_ascii_case(id)))?;
            Some(Row {
                category: pick.category,
                id: offer.id.clone(),
                name: offer.name.clone(),
                version: offer.version.clone(),
                state: if offer.installed { RowState::Installed } else { RowState::NotInstalled },
                selected: !offer.installed,
            })
        })
        .collect()
}

#[derive(Debug)]
pub struct Model {
    picks: &'static [Pick],
    pub catalogue: Catalogue,
    pub rows: Vec<Row>,
    /// The rows asked for, in turn.
    queue: VecDeque<usize>,
    running: Option<Running>,
    runs: u64,
}

impl Model {
    pub fn new(picks: &'static [Pick]) -> Self {
        Self { picks, catalogue: Catalogue::NotAsked, rows: Vec::new(), queue: VecDeque::new(), running: None, runs: 0 }
    }

    /// Whether the helper runs or an install waits for it.
    pub fn busy(&self) -> bool {
        self.running.is_some() || !self.queue.is_empty()
    }

    /// Whether an install was asked for, runs or ended since the catalogue
    /// was read.
    pub fn started(&self) -> bool {
        self.rows.iter().any(|r| matches!(r.state, RowState::Waiting | RowState::Installing { .. } | RowState::Failed(_)))
    }

    fn start(&mut self, helper: &mut dyn Helper, job: Job, text: &str, now: Instant) -> Result<(), String> {
        self.runs += 1;
        helper.start(self.runs, text)?;
        self.running = Some(Running { run: self.runs, job, seen: None, changed: now });
        Ok(())
    }

    /// Ask the catalogue which picks it lists and which are installed
    /// (the page opened, or Retry). Not while something runs. Rows read
    /// before stay until the answer comes.
    pub fn ask(&mut self, helper: &mut dyn Helper, now: Instant) {
        if self.busy() {
            return;
        }
        let ids: Vec<&str> = self.picks.iter().flat_map(|p| p.ids.iter().copied()).collect();
        let started = self.start(helper, Job::Offer, &format!("offer {}", ids.join(" ")), now);
        if self.catalogue != Catalogue::Ready {
            self.catalogue = match started {
                Ok(()) => Catalogue::Asking,
                Err(why) => Catalogue::Failed(why),
            };
        }
    }

    /// Install row `index` (its Install or Retry): it waits its turn.
    pub fn install(&mut self, index: usize) -> bool {
        match self.rows.get_mut(index) {
            Some(row) if row.installable() => {
                row.state = RowState::Waiting;
                self.queue.push_back(index);
                true
            }
            _ => false,
        }
    }

    /// The rows "Install all selected" would install.
    pub fn selected(&self) -> Vec<usize> {
        (0..self.rows.len()).filter(|&i| self.rows[i].selected && self.rows[i].installable()).collect()
    }

    pub fn install_selected(&mut self) -> bool {
        let rows = self.selected();
        rows.iter().fold(false, |any, &i| self.install(i) || any)
    }

    /// Tick or untick a row that can be installed.
    pub fn toggle(&mut self, index: usize) -> bool {
        match self.rows.get_mut(index) {
            Some(row) if row.installable() => {
                row.selected = !row.selected;
                true
            }
            _ => false,
        }
    }

    /// Time passed: read what the helper says, give it up when it has
    /// said nothing new for [`STALL`], start the next install. Whether
    /// anything shown changed.
    pub fn tick(&mut self, helper: &mut dyn Helper, now: Instant) -> bool {
        let mut changed = false;
        if let Some(running) = self.running.as_mut() {
            let text = helper.status().filter(|text| status::parse(text).is_some_and(|s| s.run == running.run.to_string()));
            if text.is_some() && text != running.seen {
                running.seen = text;
                running.changed = now;
                let said = running.seen.as_deref().and_then(status::parse).expect("parsed above");
                let job = running.job;
                changed = self.heard(job, said);
            } else if now.saturating_duration_since(running.changed) >= STALL {
                let job = running.job;
                self.running = None;
                self.failed(job, NO_ANSWER.into());
                changed = true;
            }
        }
        while self.running.is_none() {
            let Some(index) = self.queue.pop_front() else { break };
            let Some(id) = self.rows.get(index).map(|r| r.id.clone()) else { continue };
            self.rows[index].state = match self.start(helper, Job::Install(index), &format!("install {id}"), now) {
                Ok(()) => RowState::Installing { step: None, done: 0, total: None },
                Err(why) => RowState::Failed(why),
            };
            changed = true;
        }
        changed
    }

    /// The helper's status changed.
    fn heard(&mut self, job: Job, said: status::Status) -> bool {
        match (said.state, job) {
            (State::Running, Job::Offer) => false,
            (State::Running, Job::Install(index)) => {
                let state = RowState::Installing { step: said.step, done: said.done, total: said.total };
                let Some(row) = self.rows.get_mut(index) else { return false };
                let changed = row.state != state;
                row.state = state;
                changed
            }
            (State::Done, Job::Offer) => {
                self.running = None;
                // (Not under an install asked for meanwhile: its row stays.)
                if self.queue.is_empty() || self.catalogue != Catalogue::Ready {
                    self.queue.clear();
                    self.rows = rows(self.picks, &said.programs);
                }
                self.catalogue = Catalogue::Ready;
                true
            }
            (State::Done, Job::Install(index)) => {
                self.running = None;
                if let Some(row) = self.rows.get_mut(index) {
                    row.state = RowState::Installed;
                    row.selected = false;
                }
                true
            }
            (State::Failed, job) => {
                self.running = None;
                self.failed(job, said.error.unwrap_or_else(|| String::from("It did not say why.")));
                true
            }
        }
    }

    fn failed(&mut self, job: Job, why: String) {
        match job {
            // (Rows read before stay as they are.)
            Job::Offer if self.catalogue == Catalogue::Ready => {}
            Job::Offer => self.catalogue = Catalogue::Failed(why),
            Job::Install(index) => {
                if let Some(row) = self.rows.get_mut(index) {
                    row.state = RowState::Failed(why);
                }
            }
        }
    }
}
