//! Everything the App Center can install: the repositories switched on
//! (OTW's catalogue, the community's winget catalogue, the added ones:
//! [`crate::repos`], [`crate::otw_repo`]) in one [`Index`], each package
//! labelled with the repository it is from (#1803).
//!
//! One repository failing (it cannot be reached, its signature does not
//! verify) costs only its own programs: the others are used, and its
//! status says why.

use crate::error::Result;
use crate::index::Index;
use crate::otw_repo::{self, RepoState, RepoStatus};
use crate::repos::{Kind, Repositories};
use crate::source::{Fetch, IndexOrigin, IndexProgress, Source};

/// The merged index, where the built-in part came from, and each
/// repository's status, in the list's order.
#[derive(Debug)]
pub struct Catalog {
    pub index: Index,
    pub origin: IndexOrigin,
    pub statuses: Vec<RepoStatus>,
}

impl Catalog {
    /// The quiet note results show when some repository failed:
    /// "Dev PC could not be used (see Repositories)".
    pub fn note(statuses: &[RepoStatus]) -> Option<String> {
        let failed: Vec<&str> = statuses
            .iter()
            .filter(|s| s.failed())
            .map(|s| s.name.as_str())
            .collect();
        match failed[..] {
            [] => None,
            [one] => Some(format!("{one} could not be used fully; see Repositories.")),
            _ => Some(format!("{} could not be used fully; see Repositories.", failed.join(", "))),
        }
    }
}

/// The seconds since 1970 now.
pub fn now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// Loads each repository switched on, in the list's order: the community
/// catalogue from `src` (as [`Source::index`] does), the others in OTW's
/// format with `src`'s fetcher (their last good index kept in `src`'s
/// cache folder). An error only when something was asked for and nothing
/// at all could be loaded: the community catalogue's error then. With
/// nothing switched on (or only OTW's unpublished catalogue) the index is
/// empty: [`empty_text`] says what to do.
pub fn load<F: Fetch>(
    src: &Source<F>,
    repos: &Repositories,
    force_update: bool,
    now: u64,
    progress: &mut dyn FnMut(IndexProgress),
) -> Result<Catalog> {
    let mut statuses = Vec::new();
    let mut index = Index::default();
    let mut origin = IndexOrigin::Downloaded;
    let mut builtin_error = None;
    for repo in &repos.list {
        if repo.kind == Kind::Community {
            let mut status = RepoStatus {
                id: repo.id().to_string(),
                name: repo.name.clone(),
                builtin: true,
                state: RepoState::Off,
                text: "Switched off".into(),
                at: None,
                programs: 0,
            };
            if repo.enabled {
                status.at = Some(now);
                match src.index_with_progress(force_update, progress) {
                    Ok((builtin, from)) => {
                        status.state = RepoState::Ok;
                        status.programs = builtin.packages.len();
                        status.text = format!("{} programs", builtin.packages.len());
                        origin = from;
                        index.packages.extend(builtin.packages);
                    }
                    Err(e) => {
                        status.state = RepoState::Failed;
                        status.text = format!("Could not be reached: {e}");
                        builtin_error = Some(e);
                    }
                }
            }
            statuses.push(status);
        } else {
            let loaded = otw_repo::load(&src.fetch, repo, &src.cache_dir, now);
            index.packages.extend(loaded.packages);
            statuses.push(loaded.status);
        }
    }
    let anything = statuses.iter().any(|s| matches!(s.state, RepoState::Ok | RepoState::Stale));
    if !anything {
        if let Some(e) = builtin_error {
            return Err(e);
        }
    }
    Ok(Catalog {
        index,
        origin,
        statuses,
    })
}

#[cfg(test)]
#[path = "catalog_tests.rs"]
mod tests;

/// What the start page says when there is nothing to list, or `None`
/// when some repository gave programs.
pub fn empty_text(statuses: &[RepoStatus]) -> Option<(String, String)> {
    if statuses.iter().any(|s| s.programs > 0) {
        return None;
    }
    let title = String::from("No apps to show yet");
    let otw = statuses.iter().find(|s| s.id == crate::repos::OTW);
    let why = match otw.map(|s| s.state) {
        Some(RepoState::Unpublished) => "OTW's own catalogue is not published yet.",
        Some(RepoState::Off) | None => "OTW's catalogue is switched off.",
        _ => "No repository that is switched on lists any app.",
    };
    Some((
        title,
        format!(
            "{why} To find apps, open Repositories (Ctrl+R) and switch on the Community catalogue \
             (winget's apps, not checked on OTW), or add a repository someone publishes for OTW."
        ),
    ))
}
