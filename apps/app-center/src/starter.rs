//! The helper of OTW's Get started page (#2439): the shell lists a few
//! usual programs (a browser, a mail program, ...) and installs them with
//! one click each. The shell has no HTTPS and no installer logic of its
//! own, so it starts the App Center for both and reads how it goes from a
//! status file, as it does for OTW's own updates ([`crate::fetch`]):
//!
//! ```text
//! app-center-gui --starter <status file> <run> offer <id> [<id> ...]
//! app-center-gui --starter <status file> <run> install <id>
//! ```
//!
//! `offer` loads the repositories switched on ([`crate::catalog`], the
//! signature checked as always) and says which of the ids they list, and
//! which of those are installed already ([`crate::upgrade::list`], the
//! Installed page's matching). `install` is `app-center install <id>`:
//! [`crate::upgrade::install`] downloads the installer, checks its size and
//! SHA-256, runs it (through the elevated helper when it needs an
//! administrator) and records it; nothing here installs another way.
//!
//! The status file, written whole each time and ended by `end` (a text
//! without it is not a whole one):
//!
//! ```text
//! run=<the run the shell gave, so that an older helper's file is not taken for this one's>
//! state=running|done|failed
//! program=<id><TAB><name><TAB><version><TAB><1 when installed, else 0>     (offer, one a program found)
//! step=downloading|installing                                             (install)
//! done=<bytes so far>
//! total=<bytes, when known>
//! beat=<a count that goes up every second while the installer runs>
//! error=<why, when failed>
//! end
//! ```

use crate::catalog;
use crate::error::{Error, Result};
use crate::index::Index;
use crate::repos::Repositories;
use crate::select::Preferences;
use crate::source::{Fetch, Source};
use crate::upgrade::{self, Listed, State, Step, System};
use std::path::{Path, PathBuf};
use std::sync::{mpsc, Arc, Mutex};
use std::time::{Duration, Instant};

/// The argument that starts the App Center as this helper.
pub const ARG: &str = "--starter";
/// How often the status file is written while downloading.
const STATUS_EVERY: Duration = Duration::from_millis(250);
/// How often the beat goes up while the installer runs.
const BEAT_EVERY: Duration = Duration::from_secs(1);

/// What the shell asked for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Job {
    /// Which of these ids the repositories list, and which are installed.
    Offer(Vec<String>),
    /// Install this one.
    Install(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Args {
    pub status: PathBuf,
    pub run: String,
    pub job: Job,
}

/// The command line after the program's name: `None` when the program was
/// not started as this helper.
pub fn parse_args(args: &[String]) -> Option<Result<Args>> {
    if args.first().map(String::as_str) != Some(ARG) {
        return None;
    }
    let usage = || Error::Usage(format!("{ARG} <status file> <run> offer <id>... | install <id>"));
    let parsed = (|| {
        let [_, status, run, job, ids @ ..] = args else {
            return Err(usage());
        };
        let job = match (job.as_str(), ids) {
            ("offer", ids) if !ids.is_empty() => Job::Offer(ids.to_vec()),
            ("install", [id]) => Job::Install(id.clone()),
            _ => return Err(usage()),
        };
        Ok(Args { status: PathBuf::from(status), run: run.clone(), job })
    })();
    Some(parsed)
}

/// A program the repositories list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Offer {
    pub id: String,
    pub name: String,
    pub version: String,
    pub installed: bool,
}

/// What the status file says.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Status {
    pub run: String,
    /// "running", "done" or "failed".
    pub state: &'static str,
    pub programs: Vec<Offer>,
    /// "downloading" or "installing".
    pub step: Option<&'static str>,
    pub done: u64,
    pub total: Option<u64>,
    pub beat: u64,
    pub error: Option<String>,
}

/// One line, no tabs: what a field of the file may hold.
fn plain(text: &str) -> String {
    text.replace(['\r', '\n', '\t'], " ")
}

/// The status file's text.
pub fn status_text(status: &Status) -> String {
    let mut text = format!("run={}\nstate={}\n", plain(&status.run), status.state);
    for p in &status.programs {
        text.push_str(&format!("program={}\t{}\t{}\t{}\n", plain(&p.id), plain(&p.name), plain(&p.version), u8::from(p.installed)));
    }
    if let Some(step) = status.step {
        text.push_str(&format!("step={step}\ndone={}\n", status.done));
        if let Some(total) = status.total {
            text.push_str(&format!("total={total}\n"));
        }
        text.push_str(&format!("beat={}\n", status.beat));
    }
    if let Some(error) = &status.error {
        text.push_str(&format!("error={}\n", plain(error)));
    }
    text.push_str("end\n");
    text
}

fn write_status(path: &Path, status: &Status) {
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let _ = std::fs::write(path, status_text(status));
}

/// Which of `ids` `index` lists (the first repository's that has it), in
/// `ids`' order, each marked installed when one of the installed programs
/// `listed` was matched to it.
pub fn offers(index: &Index, listed: &[Listed], ids: &[String]) -> Vec<Offer> {
    ids.iter()
        .filter_map(|id| index.get(id))
        .map(|p| Offer {
            id: p.id.clone(),
            name: p.name.clone(),
            version: p.latest_version.clone(),
            installed: listed.iter().any(|l| l.package.as_ref().is_some_and(|(id, _)| id.eq_ignore_ascii_case(&p.id))),
        })
        .collect()
}

/// The repositories switched on, in one index. With none of them usable
/// (not reached and nothing kept from before): why, in the first one's
/// words.
fn load_index<F: Fetch>(src: &Source<F>, repos: &Repositories) -> Result<Index> {
    let catalog = catalog::load(src, repos, false, catalog::now(), &mut |_| {})?;
    if catalog.index.packages.is_empty() {
        if let Some(failed) = catalog.statuses.iter().find(|s| s.failed()) {
            return Err(Error::NotFound(format!("{}: {}", failed.name, failed.text)));
        }
    }
    Ok(catalog.index)
}

fn run_offer<F: Fetch>(src: &Source<F>, repos: &Repositories, system: &dyn System, ids: &[String]) -> Result<Vec<Offer>> {
    let index = load_index(src, repos)?;
    let state = State::load(&upgrade::default_state_file())?;
    let listed = upgrade::list(&index, &system.installed_apps(), &state);
    Ok(offers(&index, &listed, ids))
}

/// `app-center install <id>`, its steps told to `step`.
fn run_install<F: Fetch>(src: &Source<F>, repos: &Repositories, system: &mut dyn System, id: &str, step: &mut dyn FnMut(Step)) -> Result<()> {
    let index = load_index(src, repos)?;
    let package = index.get(id).ok_or_else(|| Error::NotFound(format!("{id} is not in the catalogue")))?;
    let path = upgrade::default_state_file();
    let mut state = State::load(&path)?;
    let dir = src.cache_dir.join("installers");
    let result = upgrade::install(src, system, &mut state, package, None, None, &Preferences::default(), &dir, step);
    state.save(&path)?;
    result.map(|_| ())
}

/// Do what `args` ask, keeping the status file up to date; the exit code.
pub fn run<F: Fetch>(src: &Source<F>, repos: &Repositories, system: &mut dyn System, args: &Args) -> i32 {
    let status = Arc::new(Mutex::new(Status { run: args.run.clone(), state: "running", ..Status::default() }));
    let write = |status: &Mutex<Status>| write_status(&args.status, &status.lock().unwrap_or_else(|e| e.into_inner()));
    write(&status);
    let result = match &args.job {
        Job::Offer(ids) => run_offer(src, repos, system, ids).map(|programs| {
            status.lock().unwrap_or_else(|e| e.into_inner()).programs = programs;
        }),
        Job::Install(id) => {
            // While the installer runs nothing else changes: the beat says
            // the helper is still there.
            let (stop, stopped) = mpsc::channel::<()>();
            let beating = {
                let (status, path) = (status.clone(), args.status.clone());
                std::thread::spawn(move || {
                    while stopped.recv_timeout(BEAT_EVERY) == Err(mpsc::RecvTimeoutError::Timeout) {
                        let mut status = status.lock().unwrap_or_else(|e| e.into_inner());
                        if status.step == Some("installing") {
                            status.beat += 1;
                            write_status(&path, &status);
                        }
                    }
                })
            };
            let mut last = Instant::now();
            let result = run_install(src, repos, system, id, &mut |step| {
                let mut now = status.lock().unwrap_or_else(|e| e.into_inner());
                match step {
                    Step::Downloading { .. } => now.step = Some("downloading"),
                    Step::Downloaded { done, total } => {
                        (now.done, now.total) = (done, total);
                        if last.elapsed() < STATUS_EVERY && Some(done) != total {
                            return;
                        }
                        last = Instant::now();
                    }
                    Step::Running { .. } | Step::Replacing { .. } => now.step = Some("installing"),
                }
                write_status(&args.status, &now);
            });
            drop(stop);
            let _ = beating.join();
            result
        }
    };
    let code = {
        let mut status = status.lock().unwrap_or_else(|e| e.into_inner());
        match result {
            Ok(()) => {
                status.state = "done";
                0
            }
            Err(error) => {
                status.state = "failed";
                status.error = Some(error.to_string());
                1
            }
        }
    };
    write(&status);
    code
}

/// When this program was started as the helper, does that work and gives
/// the exit code; `None` otherwise.
#[cfg(windows)]
pub fn main() -> Option<i32> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let args = match parse_args(&args)? {
        Ok(args) => args,
        Err(_) => return Some(2),
    };
    let src = Source::new(crate::source::DEFAULT_SOURCE, crate::source::Http::new(), crate::source::default_cache_dir());
    let (repos, _) = crate::repos::load_file(&crate::repos::list_file());
    // What failed is in the status file, for the page to show: the exit
    // code says only that the helper did its part (OTW's desktop puts up
    // a notice of its own for a program that ends with another code).
    run(&src, &repos, &mut crate::winsys::Windows, &args);
    Some(0)
}

#[cfg(test)]
#[path = "starter_tests.rs"]
mod tests;
