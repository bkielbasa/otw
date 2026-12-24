//! Network work on background threads. Results go to the window through
//! a channel; a posted [`WM_APP_EVENT`] tells the window to read it.

use app_center::details;
use app_center::download;
use app_center::{catalog, otw_repo, repos};
use app_center::error::Error;
use app_center::index::{Index, Package};
use app_center::manifest::Installer;
use app_center::select::Preferences;
use app_center::source::{Fetch, Http, IndexProgress, Source};
use app_center::ui::app::Event;
use app_center::ui::updates::Checked;
use app_center::updater::{self, Job, Progress};
use app_center::upgrade::{self, State};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Sender;
use std::sync::Arc;
use std::time::{Duration, Instant};
use windows_sys::Win32::Foundation::HWND;
use windows_sys::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_APP};

/// Listing and uninstalling for the Installed page.
mod installed;

/// Posted to the window when events are waiting in the channel.
pub const WM_APP_EVENT: u32 = WM_APP + 1;

/// Progress is reported at most this often.
const PROGRESS_EVERY: Duration = Duration::from_millis(120);

#[derive(Clone)]
struct Mailbox {
    hwnd: HWND,
    tx: Sender<Event>,
}

impl Mailbox {
    fn send(&self, event: Event) {
        if self.tx.send(event).is_ok() {
            // SAFETY: PostMessageW may be called from any thread; a closed
            // window just makes it fail.
            unsafe {
                PostMessageW(self.hwnd, WM_APP_EVENT, 0, 0);
            }
        }
    }
}

/// Calls `f` at most every PROGRESS_EVERY, and always for the last call.
struct Throttle {
    last: Option<Instant>,
}

impl Throttle {
    fn due(&mut self, last_one: bool) -> bool {
        let now = Instant::now();
        if last_one || self.last.is_none_or(|t| now - t >= PROGRESS_EVERY) {
            self.last = Some(now);
            true
        } else {
            false
        }
    }
}

pub struct Workers {
    mailbox: Mailbox,
    source: Arc<Source<Http>>,
    cancel: Arc<AtomicBool>,
    cancel_updates: Arc<AtomicBool>,
}

impl Workers {
    pub fn new(hwnd: HWND, tx: Sender<Event>, source: Source<Http>) -> Workers {
        Workers {
            mailbox: Mailbox { hwnd, tx },
            source: Arc::new(source),
            cancel: Arc::new(AtomicBool::new(false)),
            cancel_updates: Arc::new(AtomicBool::new(false)),
        }
    }

    /// Reads what is installed and the state file, and matches them
    /// against the index.
    pub fn check_updates(&self, index: Option<Arc<Index>>) {
        let (mailbox, source) = (self.mailbox.clone(), self.source.clone());
        std::thread::spawn(move || {
            let result = (|| {
                let index = index.ok_or_else(|| Error::NotFound("no list of apps yet".into()))?;
                let state = State::load(&upgrade::default_state_file())?;
                let apps = app_center::winsys::installed_apps();
                let updates = upgrade::available_updates_mapped(&index, &apps, &state, &mut |p| {
                    app_center::arp_version::version_list(&source, p).unwrap_or_default()
                });
                Ok(Checked { updates, state })
            })();
            mailbox.send(Event::UpdatesChecked(result));
        });
    }

    /// Looks up each update's installer: its size (a HEAD request), or
    /// why it cannot run unattended.
    pub fn resolve_updates(&self, jobs: Vec<Job>, prefs: Preferences) {
        let (mailbox, source) = (self.mailbox.clone(), self.source.clone());
        std::thread::spawn(move || {
            for job in jobs {
                let result =
                    upgrade::plan(&source, &job.package, None, Some(&job.previous), &prefs)
                        .and_then(|p| source.fetch.length(&p.installer.url));
                mailbox.send(Event::UpdateResolved {
                    key: job.key,
                    result,
                });
            }
        });
    }

    /// Updates them one batch at a time ([`updater::update_all`]).
    pub fn run_updates(&self, jobs: Vec<Job>, prefs: Preferences) {
        let (mailbox, source, cancel) = (
            self.mailbox.clone(),
            self.source.clone(),
            self.cancel_updates.clone(),
        );
        cancel.store(false, Ordering::Relaxed);
        std::thread::spawn(move || {
            let mut throttle = Throttle { last: None };
            let dir = source.cache_dir.join("installers");
            let mut system = app_center::winsys::Windows;
            updater::update_all(
                &source,
                &mut system,
                &jobs,
                &prefs,
                &dir,
                Some(&cancel),
                &mut |p| {
                    if let Progress::Downloading { done, total, .. } = &p {
                        if !throttle.due(Some(*done) == *total) {
                            return;
                        }
                    }
                    mailbox.send(Event::Update(p));
                },
            );
            mailbox.send(Event::UpdatesDone);
        });
    }

    pub fn cancel_updates(&self) {
        self.cancel_updates.store(true, Ordering::Relaxed);
    }

    pub fn load_index(&self, refresh: bool) {
        let (mailbox, source) = (self.mailbox.clone(), self.source.clone());
        std::thread::spawn(move || {
            let mut throttle = Throttle { last: None };
            // The list as the administrators keep it; a source given
            // (APP_CENTER_SOURCE) switches the community catalogue on.
            let (mut list, damaged) = repos::load_file(&repos::list_file());
            if std::env::var_os("APP_CENTER_SOURCE").is_some() {
                list.community().enabled = true;
            }
            let result = catalog::load(&source, &list, refresh, catalog::now(), &mut |p| {
                let last = match p {
                    IndexProgress::Downloading { done, total } => Some(done) == total,
                    _ => true,
                };
                if throttle.due(last) {
                    mailbox.send(Event::IndexProgress(p));
                }
            });
            let statuses = result.as_ref().map(|c| c.statuses.clone()).unwrap_or_default();
            mailbox.send(Event::Repositories {
                list,
                damaged,
                statuses,
            });
            mailbox.send(Event::IndexLoaded(result.map(|c| (c.index, c.origin))));
        });
    }

    pub fn fetch_details(&self, package: Package, prefs: Preferences) {
        let (mailbox, source) = (self.mailbox.clone(), self.source.clone());
        std::thread::spawn(move || {
            let result = details::fetch(&source, &package, None, &prefs);
            mailbox.send(Event::DetailsLoaded {
                id: package.key(),
                result,
            });
        });
    }

    /// "Get key": what the repository at `base` says about itself.
    pub fn get_repo_key(&self, base: String) {
        let (mailbox, source) = (self.mailbox.clone(), self.source.clone());
        std::thread::spawn(move || {
            let result = otw_repo::get_info(&source.fetch, &base);
            mailbox.send(Event::RepoKey { base, result });
        });
    }

    /// Changes the list of repositories: this program again, elevated.
    pub fn change_repos(&self, change: repos::Change) {
        let mailbox = self.mailbox.clone();
        std::thread::spawn(move || {
            let result = app_center::winsys::change_repos_elevated(&change).map_err(|e| match e {
                Error::Declined => "the administrator's permission was not given.".to_string(),
                other => other.to_string(),
            });
            mailbox.send(Event::ReposChanged(result));
        });
    }

    /// Installs a repository's program silently ([`upgrade::install`]),
    /// telling the window each step.
    pub fn install(&self, package: Package, prefs: Preferences) {
        let (mailbox, source) = (self.mailbox.clone(), self.source.clone());
        std::thread::spawn(move || {
            let key = package.key();
            let dir = source.cache_dir.join("installers");
            let mut system = app_center::winsys::Windows;
            let path = upgrade::default_state_file();
            let mut throttle = Throttle { last: None };
            let result = State::load(&path).and_then(|mut state| {
                let done = upgrade::install(
                    &source,
                    &mut system,
                    &mut state,
                    &package,
                    None,
                    None,
                    &prefs,
                    &dir,
                    &mut |step| {
                        let text = match step {
                            upgrade::Step::Downloading { .. } => format!("Downloading {}...", package.name),
                            upgrade::Step::Downloaded { done, total } => {
                                if !throttle.due(Some(done) == total) {
                                    return;
                                }
                                format!(
                                    "Downloading {}: {}",
                                    package.name,
                                    app_center::ui::format::progress_label(done, total)
                                )
                            }
                            upgrade::Step::Running { .. } => {
                                format!("Checked against the repository's signed list. Installing {}...", package.name)
                            }
                            upgrade::Step::Replacing { .. } => {
                                format!("Checked against the repository's signed list. Putting {} in place...", package.name)
                            }
                        };
                        mailbox.send(Event::InstallStep { key: key.clone(), text });
                    },
                )?;
                state.save(&path)?;
                Ok(format!(
                    "{} {} is installed, from {}. Find it in the Menu.",
                    package.name,
                    done.version,
                    package.repo_name()
                ))
            });
            mailbox.send(Event::InstallFinished { key, result });
        });
    }

    pub fn download(&self, id: String, installer: Installer, dir: PathBuf, fallback: String) {
        let (mailbox, source, cancel) = (
            self.mailbox.clone(),
            self.source.clone(),
            self.cancel.clone(),
        );
        cancel.store(false, Ordering::Relaxed);
        std::thread::spawn(move || {
            let mut throttle = Throttle { last: None };
            let result = download::download_cancellable(
                &source.fetch,
                &installer,
                &dir,
                &fallback,
                &mut |done, total| {
                    if throttle.due(Some(done) == total) {
                        mailbox.send(Event::DownloadProgress {
                            id: id.clone(),
                            done,
                            total,
                        });
                    }
                },
                Some(&cancel),
            )
            // Not offered to run when its own program is made for a
            // processor OTW here cannot run (#1314).
            .and_then(|done| {
                app_center::select::check_program(
                    &done.path,
                    &app_center::select::native_arch(),
                )
                .map(|()| done)
            });
            mailbox.send(Event::DownloadFinished { id, result });
        });
    }

    pub fn cancel(&self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
}
