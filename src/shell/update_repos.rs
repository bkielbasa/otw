//! Settings → Updates, the repositories' part (#1769): the list (each
//! repository's name, address, switch, and how its last look went), the
//! Add form, and the page's keyboard order.
//!
//! Nothing here changes the list: a switch, Remove and Add give an
//! [`Outcome::Change`], which the shell makes once an administrator
//! agrees (User Account Control), as installing does. The Add form's key
//! is typed (64 hex digits) or brought from the repository
//! (`otw-repo.json`, "Get key"), and shown by its fingerprint for the
//! administrator to compare with what the publisher printed: the key is
//! trusted because the administrator then adds it, never by itself.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::updates::{when, Action, Updates};
use super::{Edit, Key, Mods};
use crate::update::check::Looked;
use crate::update::repos::{self, Change, Info, Repositories};

/// A repository as its row shows it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RepoRow {
    pub id: String,
    pub name: String,
    pub address: String,
    pub enabled: bool,
    pub builtin: bool,
    /// "Last checked Sun 29 Nov 2026, 12:08 UTC: Nothing new".
    pub last: String,
    pub failed: bool,
}

/// How a repository's last look went, in a line.
pub fn last_text(looked: Option<&Looked>) -> String {
    match looked {
        None => String::from("Not checked yet"),
        Some(l) => format!("Last checked {}: {}", when(l.at), l.result),
    }
}

/// The repositories' rows.
pub fn rows(updates: &Updates) -> Vec<RepoRow> {
    updates
        .repos
        .list
        .iter()
        .map(|r| {
            let looked = updates.looked.iter().find(|l| l.id == r.id());
            RepoRow {
                id: r.id().into(),
                name: r.name.clone(),
                address: r.base.clone(),
                enabled: r.enabled,
                builtin: r.builtin,
                last: last_text(looked),
                failed: looked.is_some_and(|l| l.failed),
            }
        })
        .collect()
}

/// What the administrator is asked to agree to.
pub fn describe(change: &Change, list: &Repositories) -> String {
    let name = |id: &str| list.find(id).map(|at| list.list[at].name.clone()).unwrap_or_else(|| id.to_string());
    match change {
        // The key's fingerprint before the address, which can be long
        // (#1782).
        Change::Add { name, base, key } => format!("Adds the update repository {name}, key {} ({base})", repos::fingerprint(key)),
        Change::Remove(id) => format!("Removes the update repository {}", name(id)),
        Change::Switch(id, on) => format!("Switches the update repository {} {}", name(id), if *on { "on" } else { "off" }),
    }
}

/// What can have the keyboard on the page, in Tab's order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Focus {
    /// "Check now".
    Check,
    /// The main button (Download and install, Restart now).
    Main,
    /// "App repositories...": the App Center, where the repositories of
    /// programs are (#1810).
    AppRepos,
    /// Repository `n`'s switch, its Remove button.
    Switch(usize),
    Remove(usize),
    /// "Add a repository...".
    Add,
    /// The Add form's fields (name, address, key) and buttons.
    Field(usize),
    GetKey,
    Confirm,
    Cancel,
}

/// What a click or a key asks the shell to do.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome {
    Nothing,
    Redraw,
    Act(Action),
    /// Bring what the repository at this address says about itself.
    Probe(String),
    /// Change the repositories (an administrator first).
    Change(Change),
    /// Start the App Center, for its repositories of programs (#1810).
    OpenAppCenter,
}

/// The Add form's fields.
pub const NAME: usize = 0;
pub const ADDRESS: usize = 1;
pub const KEY: usize = 2;
pub const FIELD_LABELS: [&str; 3] = ["Name", "Address", "Key"];

/// The Add form: a name, the base address, the key.
pub struct AddForm {
    pub fields: [Edit; 3],
    /// What the repository said about itself, to compare.
    pub info: Option<String>,
    pub error: Option<String>,
    /// "Get key" was pressed and the answer has not come.
    pub waiting: bool,
}

impl Default for AddForm {
    fn default() -> Self {
        Self::new()
    }
}

impl AddForm {
    pub fn new() -> Self {
        Self { fields: [Edit::default(), Edit::new("http://", false), Edit::default()], info: None, error: None, waiting: false }
    }

    /// What is said under the fields: the error, what the repository
    /// said, or the typed key's fingerprint.
    pub fn note(&self) -> Option<(String, bool)> {
        if let Some(error) = &self.error {
            return Some((error.clone(), true));
        }
        if self.waiting {
            return Some((String::from("Asking the repository for its key..."), false));
        }
        if let Some(info) = &self.info {
            return Some((info.clone(), false));
        }
        let key = self.fields[KEY].text.trim();
        if key.is_empty() {
            return Some((String::from("Type the key (64 hex digits), or Get key to ask the repository for it."), false));
        }
        Some(match repos::parse_key(key) {
            Ok(key) => (format!("Key fingerprint: {}", repos::fingerprint(&key)), false),
            Err(why) => (why, true),
        })
    }

    /// "Get key": ask the repository at the address typed.
    pub fn get_key(&mut self) -> Outcome {
        match repos::parse_base(&self.fields[ADDRESS].text) {
            Ok(base) => {
                self.error = None;
                self.info = None;
                self.waiting = true;
                Outcome::Probe(base)
            }
            Err(why) => {
                self.error = Some(why);
                Outcome::Redraw
            }
        }
    }

    /// The repository at `base` answered (or not). Its key goes in the
    /// field, its name too if none was typed; the fingerprint is shown to
    /// compare. Nothing is added until the administrator says so.
    pub fn probed(&mut self, base: &str, result: Result<Info, String>) {
        self.waiting = false;
        if repos::parse_base(&self.fields[ADDRESS].text).ok().as_deref() != Some(base) {
            // The address was changed meanwhile.
            return;
        }
        match result {
            Ok(info) => {
                self.fields[KEY] = Edit::new(&crate::update::sha256::hex(&info.key), false);
                if self.fields[NAME].text.trim().is_empty() {
                    self.fields[NAME] = Edit::new(&info.name, false);
                }
                self.error = None;
                self.info = Some(format!("It says it is \"{}\", key fingerprint {}. Compare it with what its publisher printed, then Add.", info.name, repos::fingerprint(&info.key)));
            }
            Err(why) => {
                self.info = None;
                self.error = Some(format!("Could not get the key: {why}."));
            }
        }
    }

    /// "Add": the repository, if every field is right.
    pub fn confirm(&mut self) -> Outcome {
        let checked = (|| -> Result<Change, String> {
            let name = repos::parse_name(&self.fields[NAME].text)?;
            let base = repos::parse_base(&self.fields[ADDRESS].text)?;
            let key = repos::parse_key(&self.fields[KEY].text)?;
            Ok(Change::Add { name, base, key })
        })();
        match checked {
            Ok(change) => Outcome::Change(change),
            Err(why) => {
                self.error = Some(why);
                Outcome::Redraw
            }
        }
    }

    /// A key for field `index`: editing; a change forgets what was said.
    pub fn edit(&mut self, index: usize, key: Key, mods: Mods) -> bool {
        if !self.fields[index].key(key, mods) {
            return false;
        }
        self.error = None;
        if index != NAME {
            self.info = None;
        }
        true
    }
}

/// The page's Tab order: Check now (when it can be pressed), the main
/// button (when there is one), "App repositories..." (beside the
/// repositories' title), each repository's switch and its Remove (added
/// ones only), then "Add a repository..." or the open form's fields and
/// buttons.
pub fn order(can_check: bool, main: bool, rows: &[RepoRow], form: bool) -> Vec<Focus> {
    let mut order = Vec::new();
    if can_check {
        order.push(Focus::Check);
    }
    if main {
        order.push(Focus::Main);
    }
    order.push(Focus::AppRepos);
    for (i, row) in rows.iter().enumerate() {
        order.push(Focus::Switch(i));
        if !row.builtin {
            order.push(Focus::Remove(i));
        }
    }
    if form {
        order.extend([Focus::Field(NAME), Focus::Field(ADDRESS), Focus::Field(KEY), Focus::GetKey, Focus::Confirm, Focus::Cancel]);
    } else {
        order.push(Focus::Add);
    }
    order
}

/// The next (`back`: the previous) of `order` after `focus`; from none,
/// the first (the last).
pub fn step(order: &[Focus], focus: Option<Focus>, back: bool) -> Option<Focus> {
    if order.is_empty() {
        return None;
    }
    let n = order.len();
    let next = match focus.and_then(|f| order.iter().position(|&o| o == f)) {
        None if back => n - 1,
        None => 0,
        Some(at) if back => (at + n - 1) % n,
        Some(at) => (at + 1) % n,
    };
    Some(order[next])
}

#[cfg(test)]
#[path = "update_repos_tests.rs"]
mod tests;
