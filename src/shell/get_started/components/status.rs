//! What the App Center's components helper says in its status file
//! (#3051, `apps/app-center/src/components.rs` has the format): which
//! components there are and which are installed, the room on drive C:, and
//! how each row asked for is doing.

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

/// A component the helper lists.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Listed {
    pub id: String,
    pub name: String,
    /// The publisher's site it is downloaded from.
    pub site: String,
    /// About how many bytes are downloaded, and how many drive C: needs.
    pub download: u64,
    pub needs: u64,
    /// The address of the publisher's terms.
    pub terms: String,
    pub ticked: bool,
    pub installed: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Progress {
    Waiting,
    Downloading { done: u64, total: Option<u64> },
    Checking,
    Installing,
    Installed,
    Failed(String),
    Cancelled,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Status {
    /// The run the helper was started for.
    pub run: String,
    pub state: State,
    pub free: Option<u64>,
    pub components: Vec<Listed>,
    /// Each row asked for, by id.
    pub rows: Vec<(String, Progress)>,
    pub error: Option<String>,
}

fn listed(value: &str) -> Option<Listed> {
    let fields: Vec<&str> = value.split('\t').collect();
    let [id, name, site, download, needs, terms, ticked, installed] = fields[..] else { return None };
    if id.is_empty() {
        return None;
    }
    Some(Listed { id: id.into(), name: name.into(), site: site.into(), download: download.parse().ok()?, needs: needs.parse().ok()?, terms: terms.into(), ticked: ticked == "1", installed: installed == "1" })
}

fn row(value: &str) -> Option<(String, Progress)> {
    let fields: Vec<&str> = value.split('\t').collect();
    let [id, state, done, total, why] = fields[..] else { return None };
    let progress = match state {
        "waiting" => Progress::Waiting,
        "downloading" => Progress::Downloading { done: done.parse().unwrap_or(0), total: total.parse().ok() },
        "checking" => Progress::Checking,
        "installing" => Progress::Installing,
        "installed" => Progress::Installed,
        "failed" => Progress::Failed(why.into()),
        "cancelled" => Progress::Cancelled,
        _ => return None,
    };
    Some((id.into(), progress))
}

/// The status file's text read: `None` for one that is not whole (not
/// written to its `end` yet) or says no run or state.
pub fn parse(text: &str) -> Option<Status> {
    let mut lines: Vec<&str> = text.lines().map(|l| l.trim_end_matches('\r')).collect();
    if lines.pop() != Some("end") {
        return None;
    }
    let (mut run, mut state) = (None, None);
    let mut status = Status { run: String::new(), state: State::Running, free: None, components: Vec::new(), rows: Vec::new(), error: None };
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
            "free" => status.free = value.parse().ok(),
            "component" => status.components.extend(listed(value)),
            "row" => status.rows.extend(row(value)),
            "error" => status.error = Some(value.to_string()),
            // (The beat, and what a later helper adds.)
            _ => {}
        }
    }
    status.run = run?;
    status.state = state?;
    Some(status)
}
