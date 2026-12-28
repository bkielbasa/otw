//! What the App Center's helper says in its status file (#2439,
//! `apps/app-center/src/starter.rs` has the format): which programs the
//! catalogue lists, or how an install goes.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    Running,
    Done,
    Failed,
}

/// A program the catalogue lists.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Offer {
    pub id: String,
    pub name: String,
    pub version: String,
    pub installed: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    Downloading,
    Installing,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Status {
    /// The run the helper was started for.
    pub run: String,
    pub state: State,
    pub programs: Vec<Offer>,
    pub step: Option<Step>,
    pub done: u64,
    pub total: Option<u64>,
    pub error: Option<String>,
}

/// The status file's text read: `None` for one that is not whole (not
/// written to its `end` yet) or says no run or state.
pub fn parse(text: &str) -> Option<Status> {
    let mut lines: Vec<&str> = text.lines().map(|l| l.trim_end_matches('\r')).collect();
    if lines.pop() != Some("end") {
        return None;
    }
    let (mut run, mut state) = (None, None);
    let mut status = Status { run: String::new(), state: State::Running, programs: Vec::new(), step: None, done: 0, total: None, error: None };
    for line in lines {
        let Some((key, value)) = line.split_once('=') else { continue };
        match key {
            "run" => run = Some(value.to_string()),
            "state" => {
                state = Some(match value {
                    "running" => State::Running,
                    "done" => State::Done,
                    "failed" => State::Failed,
                    _ => return None,
                })
            }
            "program" => {
                let mut fields = value.split('\t');
                let (Some(id), Some(name), Some(version), Some(installed)) = (fields.next(), fields.next(), fields.next(), fields.next()) else { continue };
                if !id.is_empty() {
                    status.programs.push(Offer { id: id.into(), name: name.into(), version: version.into(), installed: installed == "1" });
                }
            }
            "step" => {
                status.step = match value {
                    "downloading" => Some(Step::Downloading),
                    "installing" => Some(Step::Installing),
                    _ => None,
                }
            }
            "done" => status.done = value.parse().unwrap_or(0),
            "total" => status.total = value.parse().ok(),
            "error" => status.error = Some(value.to_string()),
            // (The beat, and what a later helper adds.)
            _ => {}
        }
    }
    status.run = run?;
    status.state = state?;
    Some(status)
}
