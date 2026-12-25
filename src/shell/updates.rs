//! Updates of OTW's parts (`crate::update`), the shell's side: looking for
//! them, the notification, Settings' Updates page, downloading and
//! installing.
//!
//! - **Looking** ([`Updates::tick`]): a while after someone logs on, then
//!   about daily, and when asked ("Check now"). The helper
//!   (`otw-update.exe`, with the App Center: it has HTTPS) brings the
//!   latest release's manifest and signature into `C:\ProgramData\OTW\Updates`;
//!   the signature is checked here, and each part's version compared with
//!   what is installed. Nothing new, or no network: nothing is said (the
//!   page tells, when opened).
//! - **Telling**: a toast and an icon in the notification area; both open
//!   the Updates page.
//! - **Installing** ("Download and install") changes the computer, so an
//!   administrator agrees first (User Account Control); then the parts are
//!   downloaded, each file's size and SHA-256 checked against the signed
//!   manifest on the bytes that are installed, and:
//!   - the App Center's files replace those in `C:\Program Files\App Center`
//!     (each written under a temporary name, then renamed); while it runs,
//!     when it closes;
//!   - the kernel is staged on the EFI system partition
//!     (`update::boot::stage`) and installed when OTW restarts ("Restart
//!     now", or Restart in the menu).
//! - **After**: the next desktop says once that OTW was updated (and shows
//!   what is new), or that the new version did not start and OTW went back.
//! - **Repositories** (#1769, `crate::update::repos`): a look asks every
//!   repository switched on, one helper run each (one that does not
//!   answer does not stop the others), checks each manifest against that
//!   repository's own key, and offers each part's newest version from the
//!   repository that has it. Adding, removing or switching one changes
//!   who may replace the kernel, so an administrator agrees first; the
//!   page's part is `update_repos`.
//!
//! The page's state and layout are plain functions; drawing is last.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use crate::shell::glyphs::{self, Draw};

use std::time::{Duration, Instant};

use super::icons::{self, Art};
use super::volume::{join, parse_path, VolPath, Volume};
use super::{fit, form, wrap, Edit, Key, Mods};
use crate::update::boot::{self, Notice};
use crate::update::failed;
use super::update_repos::{self, AddForm, Focus, Outcome, RepoRow};
use crate::update::check::{self, Installed, Looked, Offer, Saved};
use crate::update::manifest::{self, Manifest, Part};
use crate::update::repos::{self, Change, Info, Repositories};
use crate::update::{self as releases, APP_CENTER, KERNEL};
use crate::win32::gfx::Rect;
use crate::win32::theme;
use crate::win32::user::Painter;

/// Where updates are downloaded to (what is found there is trusted only
/// once checked). In `C:\ProgramData\OTW`, which only an elevated process
/// may change (#531): the helper runs as [`helper_token`].
pub const DIR: &str = "C:\\ProgramData\\OTW\\Updates";
/// Where the App Center (and the helper) is installed.
pub const APP_CENTER_DIR: &str = "C:\\Program Files\\App Center";
/// The App Center's arguments that open it on its Repositories page
/// (its `--page`, #1844).
pub const APP_CENTER_REPOSITORIES: &str = "--page repositories";
/// The helper that downloads.
pub const HELPER: &str = "otw-update.exe";

/// Who the helper runs as: LocalSystem, as Windows' own update agents do.
/// The logged-on user's token may not write in [`DIR`]: the helper made
/// neither its download nor its status file there, and every check
/// failed with "no answer" (#1698). (It is OTW's own program, in a folder
/// only an elevated process may change, started with arguments the shell
/// chose.)
pub fn helper_token() -> crate::win32::security::Token {
    crate::win32::services::local_system()
}
/// What the App Center's programs are called (to see whether one runs).
const APP_CENTER_PROGRAMS: &[&str] = &["app-center.exe", "app-center-gui.exe"];
/// Where the App Center's checked files wait while it runs (in [`DIR`]):
/// its background check (`app-center-gui --background`, started at every
/// logon) runs all the time, so an update kept only in memory was lost at
/// the restart and offered again at every start (#2178). The files are in
/// this folder, the list (version, each file's SHA-256) in
/// [`PENDING_LIST`], written last; installed at the next logon, before the
/// startup programs run.
pub const PENDING: &str = "app-center-pending";
pub const PENDING_LIST: &str = "app-center-pending.txt";
/// How often the boot partition is looked at while this kernel is on
/// trial (it installs itself 10 seconds after its desktop is up), and when
/// after logon an install not done yet is said to have failed.
const STAGING_EVERY: Duration = Duration::from_secs(5);
const INSTALL_OVERDUE: Duration = Duration::from_secs(60);
/// How long a toast stays.
pub const TOAST_SECONDS: u64 = 12;

/// What the shell needs from the system for updates.
pub trait Host {
    /// Start `program` (a `C:\` path) in the background with `arguments`.
    fn start_download(&self, program: &str, arguments: &str) -> Result<(), String>;
    /// Whether the program started last still runs.
    fn downloading(&self) -> bool;
    /// The EFI system partition (where the kernel's update is staged).
    fn esp(&self) -> Option<crate::fat32::Fat32FileSystem>;
    /// The file names of the programs running.
    fn running(&self) -> Vec<String>;
    /// Why this kernel's update did not finish, as the kernel kept it in
    /// memory (#2189: also when the boot partition took no record).
    fn update_failure(&self) -> Option<failed::Failed> {
        failed::remembered()
    }
}

/// A notification about updates: a notice (`notice`) from "OTW
/// updates", whose click opens a Settings page.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Toast {
    pub title: String,
    pub text: String,
    pub icon: Art,
    /// The Settings page a click on it opens.
    pub opens: super::settings::Section,
    /// How long its card stays ([`TOAST_SECONDS`]).
    pub seconds: u64,
}

impl Toast {
    /// An update's notification.
    pub fn new(title: &str, text: &str) -> Self {
        Self { title: title.into(), text: text.into(), icon: Art::Update, opens: super::settings::Section::Updates, seconds: TOAST_SECONDS }
    }

    /// As a notice, with a button to the page.
    pub fn notice(&self) -> super::notice::Notice {
        use super::notice::{Action, App, Notice};
        Notice::new(App::updates(), &self.title, &self.text)
            .glyph(self.icon)
            .action(Action::Settings(self.opens))
            .choice("Open Updates", Action::Settings(self.opens))
            .choice("Later", Action::Dismiss)
            .seconds(self.seconds)
    }
}

/// How long a quiet notice stays (a Bluetooth device that connected).
pub const NOTICE_SECONDS: u64 = 5;

/// What is being done.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Busy {
    /// Looking for updates; `manual`: asked for on the page. The helper
    /// brings repository `current`'s manifest (its place in the list);
    /// `rest` are asked after it; `found` and `failed` so far.
    Checking { manual: bool, current: usize, rest: Vec<usize>, found: Vec<Found>, failed: Vec<(usize, Failure)> },
    /// Bringing what a repository says about itself (its key), for the
    /// Add form.
    Probing { base: String },
    /// Downloading the release's files for `parts` (an administrator
    /// agreed): bytes so far of `total`.
    Downloading { parts: Vec<Part>, done: u64, total: u64 },
}

/// What happened, for the shell.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Event {
    Toast(Toast),
}

/// Why a repository's look found nothing.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Failure {
    /// The helper could not bring its manifest (its words).
    Unreachable(String),
    /// The manifest is not signed with the repository's key, or is not one.
    Refused(String),
}

impl Failure {
    /// For the repository's row: "could not be reached: timed out".
    pub fn short(&self) -> String {
        match self {
            Self::Unreachable(why) => format!("Could not be reached: {why}"),
            Self::Refused(why) => format!("Refused: {why}"),
        }
    }

    /// For the page, when it was the only repository asked.
    pub fn message(&self) -> String {
        match self {
            Self::Unreachable(why) => format!("OTW could not reach the update server ({why}). It tries again later."),
            Self::Refused(why) => format!("The update was refused: {why}."),
        }
    }
}

/// `text` with its first letter a capital (a reason that starts a toast).
fn capital(text: &str) -> String {
    let mut chars = text.chars();
    chars.next().map(|c| c.to_uppercase().chain(chars).collect()).unwrap_or_default()
}

/// The page's words when this kernel, on trial, recorded why it could not
/// make itself the installed version (#2189).
pub fn trial_failure_text(record: &failed::Failed) -> String {
    format!(
        "OTW {} runs on trial, but it could not be made the installed version: {}. The next start tries it again; after {} starts that do not finish it, OTW goes back to the version installed before.",
        record.version,
        record.reason(),
        boot::MAX_ATTEMPTS
    )
}

/// Its toast: (title, text).
pub fn trial_failure_toast(record: &failed::Failed) -> (String, String) {
    (format!("OTW {} could not be installed", record.version), format!("{}. Click for details.", capital(&record.reason())))
}

/// The page's words and the toast's (title, text) after the start that
/// went back from `version` to `own` (`why`: what was recorded about it).
pub fn rolled_back_texts(version: &str, own: &str, why: Option<&failed::Failed>) -> (String, (String, String)) {
    match why {
        Some(record) => (
            format!("OTW {version} did not become the installed version on this computer, so OTW went back to {own}: {}. That version will not be offered again.", record.reason()),
            (format!("OTW {version} was not installed"), format!("{}. OTW went back to {own}.", capital(&record.reason()))),
        ),
        None => (
            format!("OTW {version} did not start on this computer, so OTW went back to {own}. That version will not be offered again."),
            (format!("OTW {version} did not start"), format!("OTW went back to {own} and will not offer {version} again.")),
        ),
    }
}

/// The same for a staged kernel no start tried.
pub fn not_tried_texts(version: &str, own: &str, why: Option<&failed::Failed>) -> (String, (String, String)) {
    let title = format!("OTW {version} was not installed");
    match why {
        Some(record) => (
            format!("OTW {version} was downloaded and staged, but this computer's start did not try it: {}. OTW {own} is still the version installed, and {version} will not be offered again.", record.reason()),
            (title, format!("This computer's start did not try it: {}. OTW {own} stays.", record.reason())),
        ),
        None => (
            format!("OTW {version} was downloaded and staged, but this computer's start did not try it: its firmware did not let OTW read or change EFI\\OTW on the boot partition before starting. OTW {own} is still the version installed, and {version} will not be offered again."),
            (title, format!("This computer's start did not try it; OTW {own} stays. Click for details.")),
        ),
    }
}

/// A repository's latest manifest, its signature checked against the
/// repository's key.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Found {
    /// The repository ([`repos::Repository::id`]), its name and address.
    pub repo: String,
    pub name: String,
    pub base: String,
    pub manifest: Manifest,
}

impl Found {
    /// Who made it, for User Account Control: "OTW release v0.9.0".
    pub fn publisher(&self) -> String {
        if self.repo == repos::BUILTIN {
            format!("OTW release {}", self.manifest.release)
        } else {
            format!("{} {}", self.name, self.manifest.release)
        }
    }
}

pub struct Updates {
    pub busy: Option<Busy>,
    /// The latest manifest of each repository that answered the last look.
    pub found: Vec<Found>,
    /// The parts newer than what is installed, each from the newest of
    /// `found` (its `source`).
    pub offers: Vec<Offer>,
    /// Where to look (#1769).
    pub repos: Repositories,
    /// Why the kept list could not be read (only the releases are used).
    pub repos_warning: Option<String>,
    /// How each repository's last look went.
    pub looked: Vec<Looked>,
    /// What the repository the Add form asked about said (its address,
    /// then its name and key, or why not), for the page to take.
    pub probed: Option<(String, Result<Info, String>)>,
    /// The last time the release was reached (Unix seconds).
    pub last_check: Option<u64>,
    /// The last look in this session (when, whether it worked).
    last_attempt: Option<(Instant, bool)>,
    /// The last look did not reach a release OTW takes.
    pub last_failed: bool,
    /// When the user logged on (looking starts a while after).
    logon: Option<Instant>,
    /// Said on the page: how the last look or installation went.
    pub message: Option<String>,
    /// The kernel version staged for the next start (another than this
    /// one's).
    pub staged: Option<String>,
    /// This kernel is the one staged, started on trial: it becomes the
    /// installed kernel once its desktop has been up a while (#2178: it
    /// was told "restart to finish installing" itself). Since when.
    pub installing: Option<(String, Instant)>,
    /// When the boot partition was last looked at for `installing`.
    staging_read: Option<Instant>,
    /// Why this kernel, on trial, could not make itself the installed
    /// version, as it recorded it (#2189); and whether that is still to be
    /// told in a toast.
    pub trial_failed: Option<failed::Failed>,
    trial_failed_untold: bool,
    /// The App Center's checked files and version, waiting for it to
    /// close; kept in [`PENDING`] too, for the next logon (#2178).
    pub waiting: Option<(String, Vec<(String, Vec<u8>)>)>,
    /// The release the notification was shown for (once each).
    announced: Option<String>,
    /// After an update: (version, notes, where the notes are).
    pub whats_new: Option<(String, String, String)>,
    /// The notice of the last start (updated, rolled back) was read.
    notice_read: bool,
    /// When the helper's status was last read (a few times a second).
    status_read: Option<Instant>,
    /// The connection in use is metered (#497): OTW does not look for
    /// updates by itself, only when asked.
    pub metered: bool,
}

impl Default for Updates {
    fn default() -> Self {
        Self::new()
    }
}

/// The time `unix` as people read it: "Sun 29 Nov 2026, 12:08 UTC".
pub fn when(unix: u64) -> String {
    let days = (unix / 86_400) as i64;
    let of_day = unix % 86_400;
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    const DAYS: [&str; 7] = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];
    const MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
    format!(
        "{} {} {} {year}, {:02}:{:02} UTC",
        DAYS[(days + 4).rem_euclid(7) as usize],
        day,
        MONTHS[(month - 1) as usize],
        of_day / 3600,
        of_day % 3600 / 60
    )
}

/// Unix seconds now.
fn now_unix() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

/// "5.3 MiB", "820 KiB".
pub fn size_text(bytes: u64) -> String {
    if bytes >= 1 << 20 {
        format!("{}.{} MiB", bytes >> 20, (bytes % (1 << 20)) * 10 >> 20)
    } else {
        format!("{} KiB", bytes.div_ceil(1024))
    }
}

/// A part's name with its version: "OTW 0.2.0", "App Center 0.2.0".
pub fn part_label(part: &Part) -> String {
    let name = match part.id.as_str() {
        KERNEL => "OTW",
        APP_CENTER => "App Center",
        _ => part.name.as_str(),
    };
    format!("{name} {}", part.version)
}

/// What is offered, over what (#2178: a part's version alone read as the
/// kernel's): "App Center 0.2.0 (installed: 0.1.0), OTW 0.9.0 (installed:
/// 0.5.0)".
pub fn offers_text(offers: &[Offer]) -> String {
    offers.iter().map(|o| format!("{} (installed: {})", part_label(&o.part), o.installed.as_deref().unwrap_or("unknown"))).collect::<Vec<_>>().join(", ")
}

/// Which parts are offered, for the page's headline and the notification
/// area: "OTW (the kernel)", "the App Center", or both.
fn offered_parts(offers: &[Offer]) -> String {
    let kernel = offers.iter().any(|o| o.part.id == KERNEL);
    let app_center = offers.iter().any(|o| o.part.id == APP_CENTER);
    match (kernel, app_center) {
        (true, true) => String::from("OTW (the kernel) and the App Center"),
        (true, false) => String::from("OTW (the kernel)"),
        (false, true) => String::from("the App Center"),
        (false, false) => offers.iter().map(|o| o.part.name.clone()).collect::<Vec<_>>().join(", "),
    }
}

fn dir() -> VolPath {
    parse_path(DIR)
}

/// The App Center's version: its programs' version resource
/// (ProductVersion). `None` when it is not installed; `Some(None)` when it
/// has no version to read.
pub fn app_center_version(volume: &Volume) -> Option<Option<String>> {
    let folder = parse_path(APP_CENTER_DIR);
    let mut installed = false;
    for name in APP_CENTER_PROGRAMS {
        let Ok(data) = volume.read(&join(&folder, name)) else {
            continue;
        };
        installed = true;
        let Ok(image) = crate::kernel::pe::PeImage::parse(data) else {
            continue;
        };
        let strings = crate::kernel::resources::version_strings(&image);
        if let Some((_, version)) = strings.iter().find(|(k, _)| k == "ProductVersion").or_else(|| strings.iter().find(|(k, _)| k == "FileVersion")) {
            return Some(Some(version.clone()));
        }
    }
    installed.then_some(None)
}

/// Write `data` as `name` in `folder`: under a temporary name first, then
/// renamed over the old file.
fn replace_file(volume: &Volume, folder: &[String], name: &str, data: &[u8]) -> Result<(), String> {
    let temporary = format!("{name}.new");
    volume.write(&join(folder, &temporary), data)?;
    let target = join(folder, name);
    if volume.exists(&target) {
        volume.delete(&target)?;
    }
    volume.rename(&join(folder, &temporary), name).map(|_| ())
}

/// A file name that stays in its folder.
fn plain_name(name: &str) -> bool {
    !name.is_empty() && name != "." && name != ".." && !name.contains(['\\', '/', ':', '\t', '\n', '\r'])
}

/// Keep the App Center's checked files `files` of `version` in
/// [`PENDING`], for the next logon.
pub fn keep_pending(volume: &Volume, version: &str, files: &[(String, Vec<u8>)]) -> Result<(), String> {
    use crate::update::sha256;
    let folder = join(&dir(), PENDING);
    let _ = volume.delete(&join(&dir(), PENDING_LIST));
    let _ = volume.create_dir(&folder);
    let mut list = format!("version={version}\n");
    for (name, data) in files {
        if !plain_name(name) {
            return Err(format!("{name:?} is not a file name"));
        }
        volume.write(&join(&folder, name), data)?;
        list.push_str(&format!("file={name}\t{}\n", sha256::hex(&sha256::digest(data))));
    }
    volume.write(&join(&dir(), PENDING_LIST), list.as_bytes())
}

/// The App Center's files kept by [`keep_pending`], each as checked then;
/// `None` when none are kept whole (what is there is removed).
pub fn load_pending(volume: &Volume) -> Option<(String, Vec<(String, Vec<u8>)>)> {
    use crate::update::sha256;
    let list = volume.read(&join(&dir(), PENDING_LIST)).ok()?;
    let list = String::from_utf8_lossy(&list).into_owned();
    let folder = join(&dir(), PENDING);
    let read = || -> Option<(String, Vec<(String, Vec<u8>)>)> {
        let version = list.lines().find_map(|l| l.strip_prefix("version="))?.trim().to_string();
        let mut files = Vec::new();
        for line in list.lines().filter_map(|l| l.strip_prefix("file=")) {
            let (name, digest) = line.split_once('\t')?;
            let data = volume.read(&join(&folder, name)).ok().filter(|_| plain_name(name))?;
            (sha256::hex(&sha256::digest(&data)) == digest.trim()).then_some(())?;
            files.push((name.to_string(), data));
        }
        (!files.is_empty()).then_some((version, files))
    };
    let pending = read();
    if pending.is_none() {
        eprintln!("OTW: updates: the App Center's update kept for the next logon is damaged: it is offered again");
        drop_pending(volume);
    }
    pending
}

/// Remove what [`keep_pending`] kept.
pub fn drop_pending(volume: &Volume) {
    let list = volume.read(&join(&dir(), PENDING_LIST)).unwrap_or_default();
    let folder = join(&dir(), PENDING);
    for name in String::from_utf8_lossy(&list).lines().filter_map(|l| l.strip_prefix("file=")?.split_once('\t')).map(|(name, _)| name) {
        if plain_name(name) {
            let _ = volume.delete(&join(&folder, name));
        }
    }
    let _ = volume.delete(&join(&dir(), PENDING_LIST));
}

impl Updates {
    pub fn new() -> Self {
        Self {
            busy: None,
            found: Vec::new(),
            offers: Vec::new(),
            repos: Repositories::new(),
            repos_warning: None,
            looked: Vec::new(),
            probed: None,
            last_check: None,
            last_attempt: None,
            last_failed: false,
            logon: None,
            message: None,
            staged: None,
            installing: None,
            staging_read: None,
            trial_failed: None,
            trial_failed_untold: false,
            waiting: None,
            announced: None,
            whats_new: None,
            notice_read: false,
            status_read: None,
            metered: false,
        }
    }

    /// Someone logged on at `now`: looking starts a while after. What is
    /// known from before (the last look, a staged kernel) is read.
    pub fn logged_on(&mut self, volume: Option<&Volume>, host: Option<&dyn Host>, now: Instant) {
        self.logon = Some(now);
        if let Some(volume) = volume {
            if let Ok(saved) = volume.read(&join(&dir(), "state.txt")) {
                let saved = Saved::parse(&saved);
                self.last_check = saved.last_check;
                self.looked = saved.repos;
            }
            self.load_repos(volume);
            // An App Center update that waited for it to close (the next
            // tick installs it, before the startup programs start it).
            if self.waiting.is_none() {
                self.waiting = load_pending(volume);
            }
        }
        if let Some(esp) = host.and_then(Host::esp) {
            self.read_staging(&esp, now);
        }
    }

    /// What is staged on the boot partition `esp`, for this kernel
    /// (#2178): another version waits for a restart; this one is on trial
    /// (it installs itself shortly), or was installed and the staging is
    /// left, which is finished here.
    fn read_staging(&mut self, esp: &crate::fat32::Fat32FileSystem, now: Instant) {
        self.staging_read = Some(now);
        self.staged = None;
        let staging = boot::staging(esp, releases::VERSION);
        // Why this kernel on trial could not install itself, as it
        // recorded it (#2189; a staging installed is not that).
        if !matches!(staging, boot::Staging::Installed(_)) {
            if let Some(record) = failed::recorded(esp, releases::VERSION) {
                self.note_trial_failure(record);
            }
        }
        match staging {
            boot::Staging::Nothing => {
                if self.installing.take().is_some() {
                    // Installed: the notice it left is read now.
                    self.notice_read = false;
                }
            }
            boot::Staging::Waiting(version) => self.staged = Some(version),
            boot::Staging::OnTrial(version) => {
                if self.installing.as_ref().is_none_or(|(v, _)| *v != version) {
                    self.installing = Some((version, now));
                }
            }
            boot::Staging::Installed(version) => {
                self.installing = None;
                match boot::finish(esp, releases::VERSION) {
                    Ok(()) => self.notice_read = false,
                    Err(why) => {
                        eprintln!("OTW: updates: OTW {version} is installed, but its update's files could not be removed: {why}");
                        self.message = Some(format!("OTW {version} is installed and running, but the update's files on the boot partition (EFI\\OTW) could not be removed: {why}."));
                    }
                }
            }
        }
    }

    /// This kernel, on trial, recorded why it could not make itself the
    /// installed version: the page says it (not the guess from the time
    /// passed), and a toast once.
    fn note_trial_failure(&mut self, record: failed::Failed) {
        if self.trial_failed.as_ref() == Some(&record) {
            return;
        }
        self.message = Some(trial_failure_text(&record));
        self.trial_failed = Some(record);
        self.trial_failed_untold = true;
    }

    /// Nobody is logged on: no looking.
    pub fn logged_off(&mut self) {
        self.logon = None;
    }

    /// Whether the helper that downloads is there.
    pub fn helper_installed(volume: &Volume) -> bool {
        volume.exists(&join(&parse_path(APP_CENTER_DIR), HELPER))
    }

    /// What the notification-area icon says, when it shows.
    pub fn attention(&self) -> Option<String> {
        if let Some(Busy::Downloading { done, total, .. }) = &self.busy {
            return Some(format!("Downloading updates ({}%)", done * 100 / (*total).max(1)));
        }
        if let Some(version) = &self.staged {
            return Some(format!("Restart to finish installing OTW {version}"));
        }
        if let Some((version, _)) = &self.waiting {
            return Some(format!("The App Center {version} is installed when the App Center closes"));
        }
        (!self.offers.is_empty()).then(|| format!("An update for {} is ready to install", offered_parts(&self.offers)))
    }

    fn start(&mut self, volume: &Volume, host: &dyn Host, jobs: &[(String, String)]) -> Result<(), String> {
        if !Self::helper_installed(volume) {
            return Err(String::from("The updater (otw-update.exe, which comes with the App Center) is not installed."));
        }
        let _ = volume.create_dir(&parse_path("C:\\ProgramData\\OTW"));
        let _ = volume.create_dir(&dir());
        let status = format!("{DIR}\\status.txt");
        let _ = volume.delete(&parse_path(&status));
        let mut arguments = status;
        for (url, file) in jobs {
            let _ = volume.delete(&parse_path(file));
            arguments.push_str(&format!(" {url} {file}"));
        }
        host.start_download(&format!("{APP_CENTER_DIR}\\{HELPER}"), &arguments)
    }

    /// Look for updates now (`manual`: asked for on the page).
    pub fn check_now(&mut self, volume: &Volume, host: &dyn Host, manual: bool, now: Instant) {
        if self.busy.is_some() {
            return;
        }
        let mut rest = self.repos.enabled();
        if rest.is_empty() {
            self.last_attempt = Some((now, false));
            if manual {
                self.last_failed = true;
                self.message = Some(String::from("No update repository is switched on: switch one on below to look for updates."));
            }
            return;
        }
        let current = rest.remove(0);
        match self.ask(volume, host, current) {
            Ok(()) => {
                self.busy = Some(Busy::Checking { manual, current, rest, found: Vec::new(), failed: Vec::new() });
                if manual {
                    self.message = None;
                }
            }
            Err(why) => {
                self.last_attempt = Some((now, false));
                if manual {
                    self.last_failed = true;
                    self.message = Some(why);
                }
            }
        }
    }

    /// Where repository `at`'s manifest and signature are downloaded to.
    fn manifest_files(at: usize) -> (String, String) {
        (format!("{at}-{}", releases::MANIFEST), format!("{at}-{}", releases::SIGNATURE))
    }

    /// Start bringing repository `at`'s latest manifest and signature.
    fn ask(&mut self, volume: &Volume, host: &dyn Host, at: usize) -> Result<(), String> {
        let (manifest_url, signature_url) = self.repos.list.get(at).ok_or("the repository was removed")?.manifest_urls();
        let (manifest, signature) = Self::manifest_files(at);
        self.start(volume, host, &[(manifest_url, format!("{DIR}\\{manifest}")), (signature_url, format!("{DIR}\\{signature}"))])
    }

    /// Bring what the repository at `base` says about itself (the Add
    /// form's "Get key"): [`Self::probed`] has it when the helper is done.
    pub fn probe(&mut self, volume: &Volume, host: &dyn Host, base: &str) {
        if self.busy.is_some() {
            self.probed = Some((base.into(), Err(String::from("OTW is busy with updates; try again in a moment"))));
            return;
        }
        match self.start(volume, host, &[(repos::info_url(base), format!("{DIR}\\{}", repos::REPO_INFO))]) {
            Ok(()) => self.busy = Some(Busy::Probing { base: base.into() }),
            Err(why) => self.probed = Some((base.into(), Err(why))),
        }
    }

    fn finish_probe(&mut self, volume: &Volume, base: String) {
        let path = join(&dir(), repos::REPO_INFO);
        let result = match volume.read(&path) {
            Ok(bytes) => repos::parse_info(&bytes),
            Err(_) => Err(self.helper_error(volume).unwrap_or_else(|| String::from("no answer"))),
        };
        let _ = volume.delete(&path);
        self.probed = Some((base, result));
    }

    /// Read the kept list of repositories (a damaged one: the releases
    /// alone, and the page says why).
    pub fn load_repos(&mut self, volume: &Volume) {
        let kept = volume.read(&parse_path(repos::FILE)).ok();
        let (list, warning) = Repositories::load(kept.as_deref());
        if let Some(why) = &warning {
            eprintln!("OTW: updates: {why}");
        }
        self.repos = list;
        self.repos_warning = warning;
    }

    /// Make `change` to the repositories and keep the list (an
    /// administrator agreed). What came from a repository no longer
    /// switched on is not offered.
    pub fn change_repos(&mut self, volume: &Volume, change: &Change) -> Result<(), String> {
        // A look in progress has the repositories by their places.
        if matches!(self.busy, Some(Busy::Checking { .. })) {
            return Err(String::from("OTW is looking for updates: change the repositories when it is done."));
        }
        let mut list = self.repos.clone();
        list.apply(change)?;
        let _ = volume.create_dir(&parse_path("C:\\ProgramData"));
        let _ = volume.create_dir(&parse_path("C:\\ProgramData\\OTW"));
        volume.write(&parse_path(repos::FILE), list.text().as_bytes())?;
        self.repos = list;
        self.repos_warning = None;
        let gone: Vec<usize> = (0..self.found.len()).filter(|&i| !self.repos.find(&self.found[i].repo).is_some_and(|at| self.repos.list[at].enabled)).collect();
        self.offers.retain(|o| !gone.contains(&o.source));
        self.message = Some(match change {
            Change::Add { name, .. } => format!("{name} was added. Check now looks there too."),
            Change::Remove(id) => {
                self.looked.retain(|l| &l.id != id);
                String::from("The repository was removed.")
            }
            Change::Switch(id, on) => {
                let name = self.repos.find(id).map(|at| self.repos.list[at].name.clone()).unwrap_or_default();
                format!("{name} was switched {}.", if *on { "on" } else { "off" })
            }
        });
        Ok(())
    }

    /// The administrator did not agree to a change of the repositories.
    pub fn repos_declined(&mut self) {
        self.message = Some(String::from("Nothing was changed: changing the update repositories needs an administrator's approval."));
    }

    /// Download what is offered and install it (an administrator agreed).
    pub fn download(&mut self, volume: &Volume, host: &dyn Host) {
        if self.busy.is_some() || self.offers.is_empty() {
            return;
        }
        // Each part's files from the repository and release it was found in.
        let mut jobs: Vec<(String, String)> = Vec::new();
        for offer in &self.offers {
            let Some(found) = self.found.get(offer.source) else {
                return;
            };
            for file in &offer.part.files {
                jobs.push((releases::file_url(&found.base, &found.manifest.release, &file.name), format!("{DIR}\\{}", file.name)));
            }
        }
        let parts: Vec<Part> = self.offers.iter().map(|o| o.part.clone()).collect();
        let total = parts.iter().map(Part::size).sum();
        match self.start(volume, host, &jobs) {
            Ok(()) => {
                self.message = None;
                self.busy = Some(Busy::Downloading { parts, done: 0, total });
            }
            Err(why) => self.message = Some(why),
        }
    }

    /// Time passed: follow the helper, look when it is time, install what
    /// waited for the App Center to close, tell what the last start did.
    /// Returns what to tell, and whether the page changed.
    pub fn tick(&mut self, volume: &Volume, host: &dyn Host, now: Instant) -> (Vec<Event>, bool) {
        let mut events = Vec::new();
        let mut changed = false;
        if let Some((version, since)) = self.installing.clone() {
            if self.staging_read.is_none_or(|at| now.saturating_duration_since(at) >= STAGING_EVERY) {
                if let Some(esp) = host.esp() {
                    self.read_staging(&esp, now);
                    changed |= self.installing.is_none();
                }
            }
            // The guess from the time passed only when nothing was recorded.
            if self.installing.is_some() && self.trial_failed.is_none() && self.message.is_none() && now.saturating_duration_since(since) >= INSTALL_OVERDUE {
                self.message = Some(format!(
                    "OTW {version} runs on trial, but it could not be made the installed version: the boot partition could not be changed. The next start tries it again; after {} starts that do not finish it, OTW goes back to the version installed before.",
                    boot::MAX_ATTEMPTS
                ));
                changed = true;
            }
        }
        // What the kernel kept in memory: a boot partition that took no
        // record, or none found (then nothing was ever staged to read).
        if self.trial_failed.is_none() {
            if let Some(record) = host.update_failure().filter(|r| r.version == releases::VERSION && r.step.on_trial()) {
                self.note_trial_failure(record);
            }
        }
        if self.logon.is_some() && core::mem::take(&mut self.trial_failed_untold) {
            if let Some(record) = &self.trial_failed {
                let (title, text) = trial_failure_toast(record);
                events.push(Event::Toast(Toast::new(&title, &text)));
                changed = true;
            }
        }
        if self.logon.is_some() && !self.notice_read {
            self.notice_read = true;
            if let Some(event) = self.read_notice(volume, host) {
                events.push(event);
                changed = true;
            }
        }
        match &mut self.busy {
            Some(_) if !host.downloading() => {
                changed = true;
                match self.busy.take() {
                    Some(Busy::Checking { manual, current, mut rest, mut found, mut failed }) => {
                        match self.read_manifest(volume, current) {
                            Ok((repo, manifest)) => found.push(Found { repo: repo.id().into(), name: repo.name, base: repo.base, manifest }),
                            Err(why) => failed.push((current, why)),
                        }
                        // The next repository (one that cannot be asked is
                        // a failure of its own).
                        loop {
                            if rest.is_empty() {
                                events.extend(self.finish_check(volume, host, manual, now, found, failed));
                                break;
                            }
                            let next = rest.remove(0);
                            match self.ask(volume, host, next) {
                                Ok(()) => {
                                    self.busy = Some(Busy::Checking { manual, current: next, rest, found, failed });
                                    break;
                                }
                                Err(why) => failed.push((next, Failure::Unreachable(why))),
                            }
                        }
                    }
                    Some(Busy::Probing { base }) => self.finish_probe(volume, base),
                    Some(Busy::Downloading { parts, .. }) => events.extend(self.finish_download(volume, host, &parts)),
                    None => {}
                }
            }
            Some(Busy::Downloading { .. }) if self.status_read.is_some_and(|at| now.saturating_duration_since(at) < Duration::from_millis(250)) => {}
            Some(Busy::Downloading { done, .. }) => {
                self.status_read = Some(now);
                let status = volume.read(&parse_path(&format!("{DIR}\\status.txt"))).unwrap_or_default();
                let read = String::from_utf8_lossy(&status).lines().find_map(|l| l.strip_prefix("done=")?.trim().parse::<u64>().ok());
                if let Some(read) = read.filter(|&r| r != *done) {
                    *done = read;
                    changed = true;
                }
            }
            Some(Busy::Checking { .. } | Busy::Probing { .. }) => {}
            None => {
                let since_logon = self.logon.map(|at| now.saturating_duration_since(at));
                let last = self.last_attempt.map(|(at, ok)| (now.saturating_duration_since(at), ok));
                // On a metered connection only when asked ("Check now").
                if since_logon.is_some_and(|s| check::due(s, last)) && !self.metered {
                    if Self::helper_installed(volume) {
                        self.check_now(volume, host, false, now);
                        changed = true;
                    } else {
                        // Looked at again in an hour.
                        self.last_attempt = Some((now, false));
                    }
                }
            }
        }
        if self.waiting.is_some() && !self.app_center_running(host) {
            let (version, files) = self.waiting.take().expect("waiting");
            events.extend(self.install_app_center(volume, &version, &files));
            changed = true;
        }
        (events, changed)
    }

    fn app_center_running(&self, host: &dyn Host) -> bool {
        host.running().iter().any(|name| APP_CENTER_PROGRAMS.iter().any(|p| name.eq_ignore_ascii_case(p)) || name.eq_ignore_ascii_case(HELPER))
    }

    /// What the last start left to say (updated, or went back).
    fn read_notice(&mut self, volume: &Volume, host: &dyn Host) -> Option<Event> {
        let esp = host.esp()?;
        // Why an update did not finish, if that was recorded (#2189).
        let why = |version: &str| failed::recorded(&esp, version).or_else(|| host.update_failure().filter(|r| r.version == version));
        match Notice::take(&esp, releases::VERSION)? {
            Notice::Updated(version) => {
                // Installed: an earlier start's reason is past.
                let _ = failed::clear(&esp);
                if self.trial_failed.take().is_some() {
                    self.message = None;
                }
                let notes = volume.read(&join(&dir(), "notes.txt")).map(|b| String::from_utf8_lossy(&b).into_owned()).unwrap_or_default();
                let (head, body) = notes.split_once("\n\n").unwrap_or(("", &notes));
                let url = head.lines().find_map(|l| l.strip_prefix("url=")).unwrap_or("").to_string();
                self.whats_new = Some((version.clone(), body.trim().to_string(), url));
                self.staged = None;
                self.installing = None;
                Some(Event::Toast(Toast::new(&format!("OTW was updated to {version}"), "Click to see what's new.")))
            }
            Notice::RolledBack(version) => {
                self.staged = None;
                let (message, (title, text)) = rolled_back_texts(&version, releases::VERSION, why(&version).as_ref());
                self.message = Some(message);
                Some(Event::Toast(Toast::new(&title, &text)))
            }
            Notice::NotTried(version) => {
                self.staged = None;
                let (message, (title, text)) = not_tried_texts(&version, releases::VERSION, why(&version).as_ref());
                self.message = Some(message);
                Some(Event::Toast(Toast::new(&title, &text)))
            }
        }
    }

    /// Repository `at`'s manifest, as the helper brought it, its signature
    /// checked against that repository's key; or why not. (The repository
    /// is copied: the list may change before the look ends.)
    fn read_manifest(&self, volume: &Volume, at: usize) -> Result<(repos::Repository, Manifest), Failure> {
        let repo = self.repos.list.get(at).cloned().ok_or(Failure::Unreachable(String::from("the repository was removed")))?;
        let (manifest, signature) = Self::manifest_files(at);
        let (json, sig) = (volume.read(&join(&dir(), &manifest)), volume.read(&join(&dir(), &signature)));
        let _ = volume.delete(&join(&dir(), &manifest));
        let _ = volume.delete(&join(&dir(), &signature));
        let (Ok(json), Ok(sig)) = (json, sig) else {
            let why = self.helper_error(volume).unwrap_or_else(|| String::from("no answer"));
            // In the log too: the page is not the only place to read it (#1698).
            eprintln!("OTW: updates: the check of {} failed: {why}", repo.base);
            return Err(Failure::Unreachable(why));
        };
        match manifest::verify(&json, &sig, &repo.key) {
            Ok(found) => Ok((repo, found)),
            Err(refused) => {
                eprintln!("OTW: updates: {} was refused: {refused}", repo.base);
                Err(Failure::Refused(refused.to_string()))
            }
        }
    }

    /// Every repository was asked: what is new, from where; how each went.
    fn finish_check(&mut self, volume: &Volume, host: &dyn Host, manual: bool, now: Instant, found: Vec<Found>, failed: Vec<(usize, Failure)>) -> Vec<Event> {
        let at = now_unix();
        let name_of = |list: &Repositories, i: usize| list.list.get(i).map(|r| r.name.clone()).unwrap_or_default();
        for (i, failure) in &failed {
            if let Some(repo) = self.repos.list.get(*i) {
                let id = repo.id().to_string();
                self.note_look(Looked { id, at, result: failure.short(), failed: true });
            }
        }
        if found.is_empty() {
            self.last_attempt = Some((now, false));
            self.last_failed = true;
            self.message = Some(match failed.as_slice() {
                [(_, failure)] => failure.message(),
                _ => format!(
                    "No update repository could be reached: {}. OTW tries again later.",
                    failed.iter().map(|(i, f)| format!("{} ({})", name_of(&self.repos, *i), f.short())).collect::<Vec<_>>().join("; ")
                ),
            });
            self.save_state(volume);
            return Vec::new();
        }
        self.last_attempt = Some((now, true));
        self.last_failed = false;
        self.last_check = Some(at);
        let refused = host.esp().map(|esp| boot::refused(&esp)).unwrap_or_default();
        let app_center = app_center_version(volume);
        let installed = Installed { kernel: releases::VERSION.into(), app_center_installed: app_center.is_some(), app_center: app_center.flatten() };
        // What is staged already, or waits for the App Center to close, is
        // not offered again.
        let staged = self.staged.clone().or_else(|| self.installing.as_ref().map(|(v, _)| v.clone()));
        let waiting = self.waiting.as_ref().map(|(v, _)| v.clone());
        let manifests: Vec<&Manifest> = found.iter().map(|f| &f.manifest).collect();
        self.offers = check::newest(&manifests, &installed, &refused, manual)
            .into_iter()
            .filter(|o| !(o.part.id == KERNEL && Some(&o.part.version) == staged.as_ref()))
            .filter(|o| !(o.part.id == APP_CENTER && Some(&o.part.version) == waiting.as_ref()))
            .collect();
        for offer in &self.offers {
            // In the log too: which part, over which version (#2178).
            eprintln!("OTW: updates: offered {} (installed: {})", part_label(&offer.part), offer.installed.as_deref().unwrap_or("unknown"));
        }
        for (source, from) in found.iter().enumerate() {
            let offered: Vec<String> = self.offers.iter().filter(|o| o.source == source).map(|o| part_label(&o.part)).collect();
            let result = if offered.is_empty() { String::from("Nothing new") } else { format!("Offered {}", offered.join(", ")) };
            self.note_look(Looked { id: from.repo.clone(), at, result, failed: false });
        }
        self.found = found;
        self.save_state(volume);
        if !self.message.as_deref().is_some_and(|m| m.starts_with("The App Center is open")) {
            self.message = None;
        }
        // Once for each set of offers (a release, a build).
        let names: Vec<String> = self.offers.iter().map(|o| part_label(&o.part)).collect();
        let what = names.join(", ");
        // Asked for on the page: the page says it; no toast.
        if manual || self.offers.is_empty() || self.announced.as_ref() == Some(&what) {
            if manual {
                self.announced = Some(what);
            }
            return Vec::new();
        }
        self.announced = Some(what.clone());
        vec![Event::Toast(Toast::new("Updates are ready", &format!("{}. Click to install.", offers_text(&self.offers))))]
    }

    /// Keep how a repository's look went (the last of each).
    fn note_look(&mut self, looked: Looked) {
        self.looked.retain(|l| l.id != looked.id);
        self.looked.push(looked);
    }

    fn save_state(&self, volume: &Volume) {
        let _ = volume.create_dir(&parse_path("C:\\ProgramData\\OTW"));
        let _ = volume.create_dir(&dir());
        let _ = volume.write(&join(&dir(), "state.txt"), Saved { last_check: self.last_check, repos: self.looked.clone() }.text().as_bytes());
    }

    /// The manifest the notes and the restart's "what's new" come from:
    /// the kernel's offer's, else the first offer's.
    pub fn notes_source(&self) -> Option<&Found> {
        let offer = self.offers.iter().find(|o| o.part.id == KERNEL).or_else(|| self.offers.first())?;
        self.found.get(offer.source)
    }

    /// The helper's own words on why it failed.
    fn helper_error(&self, volume: &Volume) -> Option<String> {
        let status = volume.read(&join(&dir(), "status.txt")).ok()?;
        String::from_utf8_lossy(&status).lines().find_map(|l| l.strip_prefix("error=").map(String::from))
    }

    fn finish_download(&mut self, volume: &Volume, host: &dyn Host, parts: &[Part]) -> Vec<Event> {
        // Read once, checked, and those very bytes installed.
        let mut checked: Vec<(Part, Vec<(String, Vec<u8>)>)> = Vec::new();
        for part in parts {
            let mut files = Vec::new();
            for file in &part.files {
                let path = join(&dir(), &file.name);
                let data = match volume.read(&path) {
                    Ok(data) => data,
                    Err(_) => {
                        let why = self.helper_error(volume).unwrap_or_else(|| format!("{} was not downloaded", file.name));
                        self.message = Some(format!("The download failed: {why}."));
                        return Vec::new();
                    }
                };
                let _ = volume.delete(&path);
                if let Err(why) = file.check(&data) {
                    self.message = Some(format!("The update was refused: {why}. Nothing was installed."));
                    for other in parts.iter().flat_map(|p| &p.files) {
                        let _ = volume.delete(&join(&dir(), &other.name));
                    }
                    return Vec::new();
                }
                files.push((file.install_name().to_string(), data));
            }
            checked.push((part.clone(), files));
        }
        let mut done = Vec::new();
        let mut staged = None;
        let mut app_center = None;
        for (part, files) in checked {
            match part.id.as_str() {
                KERNEL => match self.stage_kernel(volume, host, &part, &files) {
                    Ok(()) => {
                        done.push(part.id.clone());
                        staged = Some(part.version.clone());
                    }
                    Err(why) => self.message = Some(format!("OTW {} could not be installed: {why}", part.version)),
                },
                APP_CENTER => {
                    done.push(part.id.clone());
                    if self.app_center_running(host) {
                        // Kept for the next logon too: its background
                        // check may never close.
                        if let Err(why) = keep_pending(volume, &part.version, &files) {
                            eprintln!("OTW: updates: the App Center's update cannot be kept for the next logon: {why}");
                        }
                        self.waiting = Some((part.version.clone(), files));
                        self.message = Some(format!("The App Center is open: it is updated to {} as soon as it closes, or at the next logon.", part.version));
                    } else if !self.install_app_center(volume, &part.version, &files).is_empty() {
                        app_center = Some(part.version.clone());
                    }
                }
                _ => {}
            }
        }
        self.offers.retain(|o| !done.contains(&o.part.id));
        // One toast for all of it.
        let toast = match (staged, app_center) {
            (Some(kernel), Some(app_center)) => Toast::new(&format!("Restart to finish installing OTW {kernel}"), &format!("The App Center was updated to {app_center}. OTW is updated when it restarts.")),
            (Some(kernel), None) => Toast::new(&format!("Restart to finish installing OTW {kernel}"), "OTW is updated when it restarts."),
            (None, Some(app_center)) => Toast::new(&format!("The App Center was updated to {app_center}"), "It is ready to use."),
            (None, None) => return Vec::new(),
        };
        vec![Event::Toast(toast)]
    }

    /// Stage the kernel part's files (checked): the kernel, and its symbol
    /// file (`*.sym`, #486) when the release has one. The kernel comes
    /// first in the part: an OTW from before #486 stages the first file.
    fn stage_kernel(&mut self, volume: &Volume, host: &dyn Host, part: &Part, files: &[(String, Vec<u8>)]) -> Result<(), String> {
        let esp = host.esp().ok_or("the EFI system partition was not found")?;
        let is_symbols = |name: &str| name.to_ascii_lowercase().ends_with(".sym");
        let kernel = files.iter().find(|(name, _)| !is_symbols(name)).ok_or("the release has no kernel")?;
        let symbols = files.iter().find(|(name, _)| is_symbols(name));
        let staged_symbols = boot::stage_with_symbols(&esp, &kernel.1, symbols.map(|(_, data)| data.as_slice()), &part.version)?;
        if let (Some((name, _)), false) = (symbols, staged_symbols) {
            eprintln!("[updates] {name} is not the symbol file of OTW {}'s kernel: the kernel is staged without it", part.version);
        }
        self.staged = Some(part.version.clone());
        // What is new, for the desktop after the restart.
        if let Some(found) = self.notes_source().map(|f| &f.manifest) {
            let notes = format!("release={}\nurl={}\n\n{}", found.release, found.notes_url, found.notes);
            let _ = volume.write(&join(&dir(), "notes.txt"), notes.as_bytes());
        }
        Ok(())
    }

    fn install_app_center(&mut self, volume: &Volume, version: &str, files: &[(String, Vec<u8>)]) -> Vec<Event> {
        let folder = parse_path(APP_CENTER_DIR);
        let _ = volume.create_dir(&parse_path("C:\\Program Files"));
        let _ = volume.create_dir(&folder);
        for (name, data) in files {
            if let Err(why) = replace_file(volume, &folder, name, data) {
                self.message = Some(format!("The App Center could not be updated: {why}"));
                return Vec::new();
            }
        }
        drop_pending(volume);
        self.message = Some(format!("The App Center was updated to {version}."));
        vec![Event::Toast(Toast::new(&format!("The App Center was updated to {version}"), "It is ready to use."))]
    }

    /// The administrator did not agree.
    pub fn declined(&mut self) {
        self.message = Some(String::from("Nothing was installed: installing updates needs an administrator's approval."));
    }
}

// ── The Updates page ─────────────────────────────────────────────────────

/// A button of the page.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    CheckNow,
    /// Download and install (an administrator's approval first).
    Install,
    Restart,
}

/// What the page shows, from the state (no drawing).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct View {
    pub headline: String,
    /// Bytes done of a total, when downloading.
    pub progress: Option<(u64, u64)>,
    pub last_check: String,
    /// (part, installed version, size, the repository it is from) of
    /// each offer.
    pub rows: Vec<(String, String, String, String)>,
    /// The repositories (#1769).
    pub repos: Vec<RepoRow>,
    /// Why the kept list of repositories was not used.
    pub repos_warning: Option<String>,
    pub notes_title: Option<String>,
    pub notes: String,
    pub notes_url: String,
    /// The main button, if any (Check now is always there).
    pub action: Option<Action>,
    /// Whether "Check now" can be pressed.
    pub can_check: bool,
    /// Why an administrator is needed, for a standard user.
    pub admin_note: Option<String>,
    pub message: Option<String>,
}

/// The page's view of `updates`, for a user who is (`admin`) or is not an
/// administrator; `helper`: whether the updater is installed.
pub fn view(updates: &Updates, admin: bool, helper: bool) -> View {
    let progress = match &updates.busy {
        Some(Busy::Downloading { done, total, .. }) => Some((*done, *total)),
        _ => None,
    };
    let headline = match (&updates.busy, &updates.staged) {
        (Some(Busy::Checking { .. }), _) => String::from("Looking for updates..."),
        (Some(Busy::Probing { base }), _) => format!("Asking {base} for its key..."),
        (Some(Busy::Downloading { done, total, .. }), _) => format!("Downloading updates: {} of {}", size_text(*done), size_text(*total)),
        (None, Some(version)) => format!("Restart to finish installing OTW {version}."),
        (None, None) if updates.installing.is_some() && updates.trial_failed.is_some() => format!("OTW {} runs on trial: it could not be made the installed version.", releases::VERSION),
        (None, None) if updates.installing.is_some() => format!("Finishing the update to OTW {}...", releases::VERSION),
        (None, None) if !updates.offers.is_empty() => format!("An update for {} is available.", offered_parts(&updates.offers)),
        (None, None) if updates.waiting.is_some() => String::from("The App Center is updated when it closes."),
        (None, None) if updates.last_failed => String::from("OTW could not look for updates."),
        (None, None) if updates.last_check.is_some() => format!("OTW {} is up to date.", releases::VERSION),
        (None, None) => String::from("OTW has not looked for updates yet."),
    };
    let rows = updates
        .offers
        .iter()
        .map(|o| {
            (
                part_label(&o.part),
                o.installed.as_ref().map(|v| format!("installed: {v}")).unwrap_or_else(|| String::from("installed: unknown")),
                size_text(o.part.size()),
                updates.found.get(o.source).map(|f| format!("from {}", f.name)).unwrap_or_default(),
            )
        })
        .collect();
    let action = if updates.busy.is_some() {
        None
    } else if !updates.offers.is_empty() {
        Some(Action::Install)
    } else if updates.staged.is_some() {
        Some(Action::Restart)
    } else {
        None
    };
    let (notes_title, notes, notes_url) = match (&updates.whats_new, updates.notes_source().map(|f| &f.manifest)) {
        (Some((version, notes, url)), _) if updates.offers.is_empty() => (Some(format!("What's new in OTW {version}")), notes.clone(), url.clone()),
        (_, Some(found)) if !updates.offers.is_empty() => (Some(format!("What's new in {}", found.release)), found.notes.clone(), found.notes_url.clone()),
        _ => (None, String::new(), String::new()),
    };
    View {
        headline,
        progress,
        last_check: match updates.last_check {
            Some(at) => format!("Last checked: {}", when(at)),
            None => String::from("Last checked: never"),
        },
        rows,
        repos: update_repos::rows(updates),
        repos_warning: updates.repos_warning.clone(),
        notes_title,
        notes,
        notes_url,
        admin_note: (action == Some(Action::Install) && !admin).then(|| String::from("Installing changes the computer: an administrator must approve it.")),
        action,
        can_check: helper && updates.busy.is_none(),
        message: if helper {
            updates.message.clone().or_else(|| updates.metered.then(|| String::from("You're on a metered connection, so OTW doesn't look for updates by itself. Check now to look anyway.")))
        } else { Some(String::from("The updater (otw-update.exe) comes with the App Center, which is not installed.")) },
    }
}

const BUTTON_H: i32 = 23;
/// A part's row: what is offered, then what is installed, its size and
/// where it is from (two lines: a development build's versions are long,
/// and in columns the offered one ran into "installed:", #1782).
const ROW: i32 = 36;

/// A part's row's two lines, each cut to `width` pixels (the first in
/// bold, as it is drawn).
fn row_lines((name, installed, size, from): &(String, String, String, String), width: i32) -> [String; 2] {
    let title = glyphs::fit_by(name, width, |t| glyphs::width_sized(t, true, 13));
    [title, fit(&format!("{installed}  \u{00B7}  {size}  \u{00B7}  {from}"), width)]
}

/// A repository's row: its name and address, then how its last look went.
const REPO_ROW: i32 = 40;

/// The button that starts the App Center for its repositories of programs
/// (#1810), and its width.
pub const APP_REPOS_LABEL: &str = "App repositories...";
const APP_REPOS_W: i32 = 150;

pub struct Page {
    pub rect: Rect,
    pub view: View,
    /// What has the keyboard (Tab goes through the page, #1769).
    pub focus: Option<Focus>,
    /// The Add a repository form, when open.
    pub form: Option<AddForm>,
}

impl Page {
    pub fn new(rect: Rect, view: View) -> Self {
        Self { rect, view, focus: None, form: None }
    }

    /// The page as things are now, what has the keyboard and the form kept
    /// (a focus that is no longer there is dropped).
    pub fn update(&mut self, rect: Rect, view: View) {
        self.rect = rect;
        self.view = view;
        if self.focus.is_some_and(|f| !self.order().contains(&f)) {
            self.focus = None;
        }
    }

    /// Tab's order.
    pub fn order(&self) -> Vec<Focus> {
        update_repos::order(self.view.can_check, self.view.action.is_some(), &self.view.repos, self.form.is_some())
    }

    fn left(&self) -> i32 {
        self.rect.left + 18
    }

    fn top(&self) -> i32 {
        self.rect.top + 14
    }

    pub fn check_rect(&self) -> Rect {
        Rect::sized(self.rect.right - 18 - 110, self.top() + 66, 110, BUTTON_H)
    }

    /// Where the offers' rows start.
    fn rows_top(&self) -> i32 {
        self.top() + 104
    }

    pub fn action_rect(&self) -> Rect {
        let top = self.rows_top() + self.view.rows.len() as i32 * ROW + 10;
        let width = match self.view.action {
            Some(Action::Restart) => 120,
            _ => 170,
        };
        Rect::sized(self.left(), top, width, BUTTON_H)
    }

    fn width(&self) -> i32 {
        self.rect.right - 18 - self.left()
    }

    /// Where the repositories' part starts: below the offers, the main
    /// button and what is said.
    fn repos_top(&self) -> i32 {
        let v = &self.view;
        let mut y = if v.action.is_some() { self.action_rect().bottom + 8 } else { self.rows_top() + v.rows.len() as i32 * ROW };
        if v.admin_note.is_some() {
            y += 18;
        }
        if let Some(message) = &v.message {
            y += wrap(message, self.width()).len() as i32 * 16;
        }
        y + 12
    }

    /// Where the repositories' rows start (below the title and a warning).
    fn repo_rows_top(&self) -> i32 {
        let warning = self.view.repos_warning.as_ref().map_or(0, |w| wrap(w, self.width()).len() as i32 * 16);
        self.repos_top() + 40 + warning
    }

    pub fn repo_rect(&self, index: usize) -> Rect {
        Rect::sized(self.left(), self.repo_rows_top() + index as i32 * REPO_ROW, self.width(), REPO_ROW)
    }

    pub fn remove_rect(&self, index: usize) -> Rect {
        let row = self.repo_rect(index);
        Rect::sized(row.right - 80, row.top + 6, 80, BUTTON_H)
    }

    pub fn switch_rect(&self, index: usize) -> Rect {
        let row = self.repo_rect(index);
        Rect::sized(row.right - 80 - 14 - form::SWITCH_W, row.top + 8, form::SWITCH_W, form::SWITCH_H)
    }

    /// "App repositories...", beside the repositories' title (#1810).
    pub fn app_repos_rect(&self) -> Rect {
        Rect::sized(self.rect.right - 18 - APP_REPOS_W, self.repos_top() + 4, APP_REPOS_W, BUTTON_H)
    }

    pub fn add_rect(&self) -> Rect {
        Rect::sized(self.left(), self.repo_rect(self.view.repos.len()).top + 6, 170, BUTTON_H)
    }

    pub fn field_rect(&self, index: usize) -> Rect {
        let x = self.left() + 80;
        let top = self.add_rect().top + index as i32 * (form::FIELD_H + 8);
        Rect::new(x, top, (x + 440).min(self.rect.right - 18), top + form::FIELD_H)
    }

    /// The Add form's buttons, below its note (two lines).
    fn form_buttons_top(&self) -> i32 {
        self.field_rect(update_repos::KEY).bottom + 8 + 34
    }

    pub fn get_key_rect(&self) -> Rect {
        Rect::sized(self.left() + 80, self.form_buttons_top(), 110, BUTTON_H)
    }

    pub fn confirm_rect(&self) -> Rect {
        Rect::sized(self.left() + 80 + 120, self.form_buttons_top(), 90, BUTTON_H)
    }

    pub fn cancel_rect(&self) -> Rect {
        Rect::sized(self.left() + 80 + 220, self.form_buttons_top(), 90, BUTTON_H)
    }

    /// Where `focus` is drawn.
    pub fn focus_rect(&self, focus: Focus) -> Rect {
        match focus {
            Focus::Check => self.check_rect(),
            Focus::Main => self.action_rect(),
            Focus::AppRepos => self.app_repos_rect(),
            Focus::Switch(i) => self.switch_rect(i),
            Focus::Remove(i) => self.remove_rect(i),
            Focus::Add => self.add_rect(),
            Focus::Field(i) => self.field_rect(i),
            Focus::GetKey => self.get_key_rect(),
            Focus::Confirm => self.confirm_rect(),
            Focus::Cancel => self.cancel_rect(),
        }
    }

    pub fn hit(&self, x: i32, y: i32) -> Option<Focus> {
        self.order().into_iter().find(|&f| self.focus_rect(f).contains(x, y))
    }

    /// What pressing `focus` does.
    fn activate(&mut self, focus: Focus) -> Outcome {
        let row = |i: usize| self.view.repos.get(i).cloned();
        match focus {
            Focus::Check if self.view.can_check => Outcome::Act(Action::CheckNow),
            Focus::Check => Outcome::Nothing,
            Focus::Main => self.view.action.map_or(Outcome::Nothing, Outcome::Act),
            Focus::AppRepos => Outcome::OpenAppCenter,
            Focus::Switch(i) => row(i).map_or(Outcome::Nothing, |r| Outcome::Change(Change::Switch(r.id, !r.enabled))),
            Focus::Remove(i) => row(i).filter(|r| !r.builtin).map_or(Outcome::Nothing, |r| Outcome::Change(Change::Remove(r.id))),
            Focus::Add => {
                self.form = Some(AddForm::new());
                self.focus = Some(Focus::Field(update_repos::NAME));
                Outcome::Redraw
            }
            Focus::Field(_) => Outcome::Redraw,
            Focus::GetKey => self.form.as_mut().map_or(Outcome::Nothing, AddForm::get_key),
            Focus::Confirm => self.form.as_mut().map_or(Outcome::Nothing, AddForm::confirm),
            Focus::Cancel => self.close_form(),
        }
    }

    /// Close the Add form (Cancel, Escape, or the repository was added).
    pub fn close_form(&mut self) -> Outcome {
        self.form = None;
        self.focus = Some(Focus::Add);
        Outcome::Redraw
    }

    /// What the repository asked about said: into the open form.
    pub fn probed(&mut self, base: &str, result: Result<Info, String>) {
        if let Some(form) = &mut self.form {
            form.probed(base, result);
        }
    }

    pub fn click(&mut self, x: i32, y: i32) -> Outcome {
        let Some(focus) = self.hit(x, y) else {
            return Outcome::Nothing;
        };
        self.focus = Some(focus);
        self.activate(focus)
    }

    /// Tab and Shift+Tab go through the page; Enter or Space presses what
    /// has the keyboard (Enter with nothing chosen: the main button, and
    /// in a field: Add); F5: Check now; Escape closes the Add form.
    pub fn key(&mut self, key: Key, mods: Mods) -> Outcome {
        match (key, self.focus) {
            (Key::Tab, focus) if !mods.ctrl => {
                self.focus = update_repos::step(&self.order(), focus, mods.shift);
                Outcome::Redraw
            }
            (Key::F5, _) if self.view.can_check => Outcome::Act(Action::CheckNow),
            (Key::Escape, _) if self.form.is_some() => self.close_form(),
            (Key::Enter, Some(Focus::Field(_))) => self.activate(Focus::Confirm),
            (Key::Enter, Some(focus)) => self.activate(focus),
            (Key::Enter, None) => self.view.action.map_or(Outcome::Nothing, Outcome::Act),
            (key, Some(Focus::Field(index))) => match self.form.as_mut().map(|form| form.edit(index, key, mods)) {
                Some(true) => Outcome::Redraw,
                _ => Outcome::Nothing,
            },
            (Key::Char(' '), Some(focus)) => self.activate(focus),
            _ => Outcome::Nothing,
        }
    }

    /// The field that has the keyboard, and where it is.
    pub fn text_box(&self) -> Option<(&Edit, Rect)> {
        let Some(Focus::Field(index)) = self.focus else {
            return None;
        };
        self.form.as_ref().map(|form| (&form.fields[index], self.field_rect(index)))
    }

    pub fn text_box_mut(&mut self) -> Option<&mut Edit> {
        let Some(Focus::Field(index)) = self.focus else {
            return None;
        };
        self.form.as_mut().map(|form| &mut form.fields[index])
    }

    pub fn paint(&self, p: &mut Painter<'_>) {
        let r = self.rect;
        let v = &self.view;
        p.fill(r, theme::surface());
        let (left, top) = (self.left(), self.top());
        let width = r.right - 18 - left;
        p.utext(left, top, "Updates", theme::text(), true);
        p.utext(left, top + 18, &fit("New versions of OTW and the App Center, from the repositories below.", width), theme::text_dim(), false);
        p.utext(left, top + 44, &fit(&v.headline, width), theme::text(), true);
        if let Some((done, total)) = v.progress {
            let bar = Rect::sized(left, top + 64, (width - 130).max(60), 8);
            theme::rounded(p, bar, 3, theme::well());
            let filled = (bar.width() as u64 * done.min(total) / total.max(1)) as i32;
            if filled > 0 {
                theme::rounded(p, Rect::sized(bar.left, bar.top, filled.max(6), bar.height()), 3, theme::accent());
            }
            p.utext(left, top + 78, &fit(&v.last_check, width - 130), theme::text_dim(), false);
        } else {
            p.utext(left, top + 70, &fit(&v.last_check, width - 130), theme::text_dim(), false);
        }
        let check = self.check_rect();
        theme::rounded_box(p, check, 4, if v.can_check { theme::raised() } else { theme::well() }, theme::border());
        let label = "Check now";
        p.utext(check.left + (check.width() - glyphs::width(label)) / 2, check.top + 5, label, if v.can_check { theme::text() } else { theme::text_disabled() }, false);
        let mut y = self.rows_top();
        for row in &v.rows {
            icons::show(p, Art::Update, left, y + 1, 16);
            let [title, details] = row_lines(row, width - 24);
            p.utext(left + 24, y + 2, &title, theme::text(), true);
            p.utext(left + 24, y + 18, &details, theme::text_dim(), false);
            y += ROW;
        }
        if let Some(action) = v.action {
            let button = self.action_rect();
            theme::rounded(p, button, 4, theme::accent_strong());
            let (label, shield): (&str, bool) = match action {
                Action::Install => ("Download and install", true),
                Action::Restart => ("Restart now", false),
                Action::CheckNow => ("Check now", false),
            };
            let mut x = button.left + (button.width() - glyphs::width(label)) / 2;
            if shield {
                icons::show(p, Art::Shield, button.left + 8, button.top + (button.height() - 16) / 2, 16);
                x = button.left + 30 + (button.width() - 30 - 8 - glyphs::width(label)) / 2;
            }
            p.utext(x, button.top + (button.height() - 13) / 2, label, 0xFFFFFF, false);
            y = button.bottom + 8;
        }
        if let Some(note) = &v.admin_note {
            p.utext(left, y, &fit(note, width), theme::text_dim(), false);
            y += 18;
        }
        if let Some(message) = &v.message {
            for line in wrap(message, width) {
                p.utext(left, y, &line, theme::text(), false);
                y += 16;
            }
        }
        y = self.paint_repos(p);
        if let Some(focus) = self.focus.filter(|f| !matches!(f, Focus::Field(_))) {
            p.outline(self.focus_rect(focus).inflate(2, 2), theme::accent());
        }
        if let Some(title) = &v.notes_title {
            y += 10;
            p.utext(left, y, &fit(title, width), theme::text(), true);
            y += 20;
            for line in wrap(&v.notes, width) {
                if y + 16 > r.bottom - 24 {
                    break;
                }
                p.utext(left, y, &line, theme::text_dim(), false);
                y += 16;
            }
            if !v.notes_url.is_empty() && y + 16 <= r.bottom - 4 {
                p.utext(left, y + 4, &fit(&format!("All the notes: {}", v.notes_url), width), theme::accent(), false);
            }
        }
    }

    /// The repositories, and the Add form when open; returns where the
    /// page goes on.
    fn paint_repos(&self, p: &mut Painter<'_>) -> i32 {
        let v = &self.view;
        let (left, width) = (self.left(), self.width());
        let mut y = self.repos_top();
        p.utext(left, y, "Repositories", theme::text(), true);
        let link = self.app_repos_rect();
        p.utext(left, y + 18, &fit("Where OTW looks for updates. Changing them needs an administrator.", link.left - 10 - left), theme::text_dim(), false);
        // The programs' repositories are the App Center's (#1810).
        form::button(p, link, APP_REPOS_LABEL, false, true);
        y += 40;
        if let Some(warning) = &v.repos_warning {
            for line in wrap(warning, width) {
                p.utext(left, y, &line, theme::error(), false);
                y += 16;
            }
        }
        for (i, row) in v.repos.iter().enumerate() {
            let rect = self.repo_rect(i);
            let switch = self.switch_rect(i);
            let text_width = switch.left - 8 - left;
            let colour = if row.enabled { theme::text() } else { theme::text_disabled() };
            p.utext(left, rect.top + 4, &fit(&format!("{}  {}", row.name, row.address), text_width), colour, false);
            p.utext(left, rect.top + 21, &fit(&row.last, text_width), if row.failed { theme::error() } else { theme::text_dim() }, false);
            form::switch(p, switch, row.enabled, true, "");
            if !row.builtin {
                form::button(p, self.remove_rect(i), "Remove", false, true);
            }
        }
        let Some(add) = &self.form else {
            let button = self.add_rect();
            form::button(p, button, "Add a repository...", false, true);
            return button.bottom + 10;
        };
        for (i, label) in update_repos::FIELD_LABELS.iter().enumerate() {
            let rect = self.field_rect(i);
            p.utext(left, rect.top + 5, label, theme::text_dim(), false);
            form::field(p, rect, &add.fields[i], self.focus == Some(Focus::Field(i)), true);
        }
        let note_left = self.field_rect(0).left;
        if let Some((note, failed)) = add.note() {
            let mut line_y = self.field_rect(update_repos::KEY).bottom + 6;
            for line in wrap(&note, self.rect.right - 18 - note_left).into_iter().take(2) {
                p.utext(note_left, line_y, &line, if failed { theme::error() } else { theme::text_dim() }, false);
                line_y += 16;
            }
        }
        form::button(p, self.get_key_rect(), "Get key", false, !add.waiting);
        form::button(p, self.confirm_rect(), "Add", true, true);
        form::button(p, self.cancel_rect(), "Cancel", false, true);
        self.cancel_rect().bottom + 10
    }
}

// ── The shell's side ─────────────────────────────────────────────────────

impl super::Shell {
    /// Look for and install updates through `host`.
    pub fn set_update_host(&mut self, host: Box<dyn Host>) {
        self.update_host = Some(host);
    }

    pub fn updates(&self) -> &Updates {
        &self.updates
    }

    /// Time passed: updates go on; what they have to say becomes a
    /// notice. Returns whether the screen changed.
    pub(super) fn tick_updates(&mut self) -> bool {
        let now = crate::shell::now();
        let on_desktop = self.login.is_none();
        let mut changed = false;
        match (on_desktop, self.updates.logon.is_some()) {
            (true, false) => self.updates.logged_on(self.volume.as_ref(), self.update_host.as_deref(), now),
            (false, true) => self.updates.logged_off(),
            _ => {}
        }
        if let (Some(volume), Some(host)) = (self.volume.as_ref(), self.update_host.as_deref()) {
            let (events, page_changed) = self.updates.tick(volume, host, now);
            for event in events {
                let Event::Toast(toast) = event;
                self.post_notice(toast.notice());
                changed = true;
            }
            if page_changed {
                self.refresh_updates_page();
                changed = true;
            }
        }
        changed
    }

    /// Show the Updates page as things are now (when it is open).
    pub(super) fn refresh_updates_page(&mut self) {
        let admin = self.user.as_ref().is_none_or(|token| token.user.admin);
        let helper = self.volume.as_ref().is_some_and(Updates::helper_installed);
        let view = view(&self.updates, admin, helper);
        let Some(window) = self.settings.as_mut() else {
            return;
        };
        if window.section == super::settings::Section::Updates || window.updates.is_some() {
            let rect = window.content_rect();
            // What has the keyboard and the Add form stay.
            match &mut window.updates {
                Some(page) => page.update(rect, view),
                None => window.updates = Some(Page::new(rect, view)),
            }
            if let (Some(page), Some((base, result))) = (window.updates.as_mut(), self.updates.probed.take()) {
                page.probed(&base, result);
            }
        }
    }

    /// What a click or a key on the Updates page asked for.
    pub(super) fn updates_outcome(&mut self, outcome: Outcome) {
        match outcome {
            Outcome::Nothing => return,
            Outcome::Redraw => {}
            Outcome::Act(action) => return self.updates_action(action),
            Outcome::Probe(base) => {
                if let (Some(volume), Some(host)) = (self.volume.as_ref(), self.update_host.as_deref()) {
                    self.updates.probe(volume, host, &base);
                }
            }
            // Who may replace the kernel changes: an administrator first.
            Outcome::Change(change) => {
                let what = update_repos::describe(&change, &self.updates.repos);
                self.elevate_then_from(super::Pending::UpdateRepos(change), "OTW Update", &what, "OTW");
            }
            // The App Center keeps the repositories of programs (#1810):
            // it opens on its Repositories page (#1844).
            Outcome::OpenAppCenter => {
                let program = join(&parse_path(APP_CENTER_DIR), "app-center-gui.exe");
                return self.start_program(program, String::from(APP_CENTER_REPOSITORIES));
            }
        }
        self.refresh_updates_page();
    }

    /// An administrator agreed: change the repositories.
    pub(super) fn update_repos_approved(&mut self, change: Change) {
        let Some(volume) = self.volume.as_ref() else {
            return;
        };
        let result = self.updates.change_repos(volume, &change);
        let page = self.settings.as_mut().and_then(|w| w.updates.as_mut());
        match (result, page) {
            (Ok(()), Some(page)) if matches!(change, Change::Add { .. }) => {
                page.close_form();
            }
            (Err(why), Some(page)) if page.form.is_some() && matches!(change, Change::Add { .. }) => {
                page.form.as_mut().expect("open").error = Some(why);
            }
            (Err(why), _) => self.updates.message = Some(why),
            _ => {}
        }
        self.refresh_updates_page();
    }

    /// A button of the Updates page.
    pub(super) fn updates_action(&mut self, action: Action) {
        match action {
            Action::CheckNow => {
                if let (Some(volume), Some(host)) = (self.volume.as_ref(), self.update_host.as_deref()) {
                    self.updates.check_now(volume, host, true, crate::shell::now());
                }
            }
            Action::Install => {
                let names: Vec<String> = self.updates.offers.iter().map(|o| part_label(&o.part)).collect();
                let mut publishers: Vec<String> = Vec::new();
                for offer in &self.updates.offers {
                    if let Some(found) = self.updates.found.get(offer.source) {
                        let publisher = found.publisher();
                        if !publishers.contains(&publisher) {
                            publishers.push(publisher);
                        }
                    }
                }
                let publisher = if publishers.is_empty() { String::from("OTW") } else { format!("{} (signature checked)", publishers.join(", ")) };
                self.elevate_then_from(super::Pending::Updates, "OTW Update", &format!("Installs {}", names.join(", ")), &publisher);
            }
            Action::Restart => self.ask_restart(),
        }
        self.refresh_updates_page();
    }

    /// An administrator agreed: download and install.
    pub(super) fn updates_approved(&mut self) {
        if let (Some(volume), Some(host)) = (self.volume.as_ref(), self.update_host.as_deref()) {
            self.updates.download(volume, host);
        }
        self.refresh_updates_page();
    }

    /// Ask whether to restart (and say what an update waiting does then).
    pub(super) fn ask_restart(&mut self) {
        let text = match &self.updates.staged {
            Some(version) => format!("Restart the computer now? OTW {version} is installed as it starts."),
            None => String::from("Are you sure you want to restart the computer?"),
        };
        self.commit_rename();
        self.menu = None;
        self.dialog = Some(self.make_dialog("Restart", &text, super::DialogKind::Confirm(super::Confirmed::Restart)));
    }
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::*;
    use crate::update::manifest::testing::{manifest_text, public, sign};
    use std::cell::RefCell;
    use std::collections::HashMap;
    use std::path::PathBuf;

    /// The helper and the system, faked: "downloads" are served from
    /// `served` (missing: the download fails, as offline) straight into
    /// the volume.
    pub(super) struct Fake {
        pub(super) volume: Volume,
        pub(super) served: RefCell<HashMap<String, Vec<u8>>>,
        pub(super) started: RefCell<Vec<String>>,
        pub(super) running: RefCell<Vec<String>>,
        pub(super) esp: crate::fat32::Fat32FileSystem,
        /// What the kernel kept in memory ([`failed::remember`]).
        pub(super) remembered: RefCell<Option<failed::Failed>>,
    }

    impl Host for Fake {
        fn start_download(&self, program: &str, arguments: &str) -> Result<(), String> {
            assert!(program.ends_with("\\otw-update.exe"));
            self.started.borrow_mut().push(arguments.to_string());
            let words: Vec<&str> = arguments.split(' ').collect();
            let status = parse_path(words[0]);
            let mut done = 0;
            for pair in words[1..].chunks(2) {
                match self.served.borrow().get(pair[0]) {
                    Some(bytes) => {
                        self.volume.write(&parse_path(pair[1]), bytes)?;
                        done += bytes.len();
                    }
                    None => {
                        self.volume.write(&status, format!("state=failed\ndone={done}\nerror=network error: {} unreachable\n", pair[0]).as_bytes())?;
                        return Ok(());
                    }
                }
            }
            self.volume.write(&status, format!("state=done\ndone={done}\n").as_bytes())
        }
        fn downloading(&self) -> bool {
            false
        }
        fn esp(&self) -> Option<crate::fat32::Fat32FileSystem> {
            Some(self.esp.clone())
        }
        fn running(&self) -> Vec<String> {
            self.running.borrow().clone()
        }
        fn update_failure(&self) -> Option<failed::Failed> {
            self.remembered.borrow().clone()
        }
    }

    pub(super) struct Setup {
        root: PathBuf,
        pub(super) fake: Fake,
        pub(super) updates: Updates,
        pub(super) start: Instant,
    }

    impl Drop for Setup {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.root);
        }
    }

    /// An App Center program of version `version` (its version resource).
    pub(super) fn app_center_exe(version: &str) -> Vec<u8> {
        use crate::kernel::resources::{testing::{image_with, version_block}, RT_VERSION};
        image_with(true, &[(RT_VERSION, 1, version_block(&[("ProductName", "OTW App Center"), ("ProductVersion", version)]))])
    }

    pub(super) fn setup(tag: &str) -> Setup {
        let root = crate::win32::crt::TestDir::new(&format!("updates-{tag}")).kept();
        let volume = Volume::Host(root.clone());
        let folder = parse_path(APP_CENTER_DIR);
        volume.create_dir(&parse_path("C:\\Program Files")).unwrap();
        volume.create_dir(&folder).unwrap();
        volume.write(&join(&folder, "app-center.exe"), &app_center_exe("0.1.0")).unwrap();
        volume.write(&join(&folder, HELPER), b"MZ helper").unwrap();
        let esp = crate::fat32::Fat32FileSystem::from_volume(std::sync::Arc::new(crate::fat32::MemoryVolume::new(crate::fat32::testing::test_image()))).unwrap();
        esp.create_dir("EFI").unwrap();
        esp.create_dir("EFI/BOOT").unwrap();
        esp.write_file(boot::BOOT_FILE, b"the kernel installed").unwrap();
        let fake = Fake { volume: volume.clone(), served: RefCell::new(HashMap::new()), started: RefCell::new(Vec::new()), running: RefCell::new(Vec::new()), esp, remembered: RefCell::new(None) };
        let mut updates = Updates::new();
        let start = crate::shell::now();
        updates.logged_on(Some(&volume), Some(&fake), start);
        // The releases, signed with the test key.
        updates.repos.list[0].key = public();
        Setup { root, fake, updates, start }
    }

    impl Setup {
        pub(super) fn volume(&self) -> &Volume {
            &self.fake.volume
        }

        /// Serve a release with these parts, signed (or not).
        pub(super) fn serve(&self, release: &str, parts: &[(&str, &str, &[(&str, &[u8])])], signed: bool) {
            let text = manifest_text(release, parts);
            let signature = if signed { sign(text.as_bytes()) } else { vec![0; 64] };
            let (manifest_url, signature_url) = releases::manifest_urls(releases::base_url());
            let mut served = self.fake.served.borrow_mut();
            served.insert(manifest_url, text.into_bytes());
            served.insert(signature_url, signature);
            for (_, _, files) in parts {
                for (name, bytes) in *files {
                    served.insert(releases::file_url(releases::base_url(), release, name), bytes.to_vec());
                }
            }
        }

        /// Add a repository at `base` with `key` (as an administrator
        /// would have).
        pub(super) fn add_repo(&mut self, name: &str, base: &str, key: [u8; 32]) {
            self.updates.repos.apply(&Change::Add { name: name.into(), base: base.into(), key }).unwrap();
        }

        /// Serve a release at `base` (another repository's), its manifest
        /// signed by `sign`.
        pub(super) fn serve_at(&self, base: &str, release: &str, parts: &[(&str, &str, &[(&str, &[u8])])], sign: fn(&[u8]) -> Vec<u8>) {
            let text = manifest_text(release, parts);
            let (manifest_url, signature_url) = releases::manifest_urls(base);
            let mut served = self.fake.served.borrow_mut();
            served.insert(signature_url, sign(text.as_bytes()));
            served.insert(manifest_url, text.into_bytes());
            for (_, _, files) in parts {
                for (name, bytes) in *files {
                    served.insert(releases::file_url(base, release, name), bytes.to_vec());
                }
            }
        }

        fn looked(&self, id: &str) -> &Looked {
            self.updates.looked.iter().find(|l| l.id == id).unwrap_or_else(|| panic!("{id} was looked at"))
        }

        pub(super) fn tick_at(&mut self, seconds: u64) -> Vec<Event> {
            let now = self.start + Duration::from_secs(seconds);
            let mut events = self.updates.tick(&self.fake.volume, &self.fake, now).0;
            // The fake helper is done at once: the next tick sees it.
            events.extend(self.updates.tick(&self.fake.volume, &self.fake, now).0);
            events
        }

        /// Check now, and follow the helper through every repository.
        pub(super) fn check_now(&mut self) -> Vec<Event> {
            self.updates.check_now(&self.fake.volume, &self.fake, true, self.start);
            let mut events = Vec::new();
            for _ in 0..8 {
                events.extend(self.updates.tick(&self.fake.volume, &self.fake, self.start).0);
                if self.updates.busy.is_none() {
                    break;
                }
            }
            events
        }

        pub(super) fn install(&mut self) -> Vec<Event> {
            self.updates.download(&self.fake.volume, &self.fake);
            self.updates.tick(&self.fake.volume, &self.fake, self.start).0
        }
    }

    pub(super) fn titles(events: &[Event]) -> Vec<String> {
        events.iter().map(|Event::Toast(t)| t.title.clone()).collect()
    }

    const NEW_KERNEL: &[u8] = b"OTW kernel 0.9.0";

    #[test]
    fn a_while_after_logon_updates_are_found_and_told_once() {
        let mut s = setup("found");
        let exe = app_center_exe("0.9.0");
        s.serve("v0.9.0", &[("kernel", "0.9.0", &[("otw-kernel.efi", NEW_KERNEL)]), ("app-center", "0.9.0", &[("app-center.exe", &exe)])], true);
        // Not at once.
        assert!(s.tick_at(10).is_empty());
        assert!(s.fake.started.borrow().is_empty());
        let events = s.tick_at(check::FIRST_DELAY.as_secs());
        assert_eq!(titles(&events), ["Updates are ready"]);
        let Event::Toast(toast) = &events[0];
        assert_eq!(toast.text, format!("OTW 0.9.0 (installed: {}), App Center 0.9.0 (installed: 0.1.0). Click to install.", releases::VERSION));
        assert_eq!(s.updates.offers.len(), 2);
        assert_eq!(s.updates.offers[1].installed.as_deref(), Some("0.1.0"));
        assert!(s.updates.last_check.is_some());
        assert_eq!(s.updates.attention().as_deref(), Some("An update for OTW (the kernel) and the App Center is ready to install"));
        // The next day: the same release is not told again.
        assert!(s.tick_at(check::FIRST_DELAY.as_secs() + check::INTERVAL.as_secs()).is_empty());
        assert_eq!(s.fake.started.borrow().len(), 2);
    }

    #[test]
    fn nothing_new_and_offline_are_quiet() {
        let mut s = setup("quiet");
        s.serve("v0.1.0", &[("kernel", releases::VERSION, &[("otw-kernel.efi", b"k")])], true);
        assert!(s.tick_at(200).is_empty());
        assert!(s.updates.offers.is_empty() && !s.updates.last_failed);
        assert_eq!(view(&s.updates, true, true).headline, format!("OTW {} is up to date.", releases::VERSION));
        // Offline: no toast; the page says so; tried again in an hour, not
        // at once.
        let mut s = setup("offline");
        assert!(s.tick_at(200).is_empty());
        assert!(s.updates.last_failed);
        let page = view(&s.updates, true, true);
        assert_eq!(page.headline, "OTW could not look for updates.");
        assert!(page.message.unwrap().contains("unreachable"), "the helper's reason is shown");
        assert!(s.tick_at(300).is_empty());
        assert_eq!(s.fake.started.borrow().len(), 1);
        s.tick_at(200 + check::RETRY.as_secs());
        assert_eq!(s.fake.started.borrow().len(), 2);
    }

    #[test]
    fn on_a_metered_connection_updates_are_looked_for_only_when_asked() {
        let mut s = setup("metered");
        s.serve("v0.9.0", &[("kernel", "0.9.0", &[("otw-kernel.efi", NEW_KERNEL)])], true);
        s.updates.metered = true;
        assert!(s.tick_at(check::FIRST_DELAY.as_secs() + 10).is_empty());
        assert!(s.fake.started.borrow().is_empty(), "nothing downloaded by itself");
        assert!(view(&s.updates, true, true).message.unwrap().contains("metered connection"));
        // Asked: it looks.
        s.check_now();
        assert_eq!(s.updates.offers.len(), 1);
        // Off the metered connection: by itself again.
        let mut s = setup("unmetered");
        s.serve("v0.9.0", &[("kernel", "0.9.0", &[("otw-kernel.efi", NEW_KERNEL)])], true);
        s.updates.metered = true;
        s.tick_at(check::FIRST_DELAY.as_secs() + 10);
        s.updates.metered = false;
        assert_eq!(titles(&s.tick_at(check::FIRST_DELAY.as_secs() + 20)), ["Updates are ready"]);
    }

    #[test]
    fn without_the_updater_nothing_is_looked_for() {
        let mut s = setup("no-helper");
        s.volume().delete(&join(&parse_path(APP_CENTER_DIR), HELPER)).unwrap();
        assert!(s.tick_at(200).is_empty());
        assert!(s.fake.started.borrow().is_empty());
        // Not asked again at each tick: an hour later.
        assert!(s.updates.last_attempt.is_some_and(|(_, ok)| !ok));
        s.updates.check_now(&s.fake.volume, &s.fake, true, s.start);
        assert!(s.updates.message.as_deref().unwrap().contains("otw-update.exe"));
    }

    #[test]
    fn a_bad_signature_is_refused() {
        let mut s = setup("signature");
        s.serve("v0.9.0", &[("kernel", "0.9.0", &[("otw-kernel.efi", NEW_KERNEL)])], false);
        assert!(s.check_now().is_empty());
        assert!(s.updates.offers.is_empty() && s.updates.found.is_empty());
        assert!(s.updates.message.as_deref().unwrap().contains("signature is not valid"));
    }

    #[test]
    fn a_manual_check_says_it_on_the_page_not_in_a_toast() {
        let mut s = setup("manual");
        s.serve("v0.9.0", &[("kernel", "0.9.0", &[("otw-kernel.efi", NEW_KERNEL)])], true);
        assert!(s.check_now().is_empty());
        assert_eq!(view(&s.updates, true, true).headline, "An update for OTW (the kernel) is available.");
        // Nor later, for the same release.
        assert!(s.tick_at(check::FIRST_DELAY.as_secs()).is_empty());
    }

    #[test]
    fn installing_replaces_the_app_center_and_stages_the_kernel() {
        let mut s = setup("install");
        let exe = app_center_exe("0.9.0");
        s.serve("v0.9.0", &[("kernel", "0.9.0", &[("otw-kernel.efi", NEW_KERNEL)]), ("app-center", "0.9.0", &[("app-center.exe", &exe), ("libunwind.dll", b"unwind")])], true);
        s.check_now();
        let events = s.install();
        assert_eq!(titles(&events), ["Restart to finish installing OTW 0.9.0"]);
        let Event::Toast(toast) = &events[0];
        assert!(toast.text.contains("The App Center was updated to 0.9.0"));
        // The App Center, in place and readable as the new version.
        let folder = parse_path(APP_CENTER_DIR);
        assert_eq!(s.volume().read(&join(&folder, "libunwind.dll")).unwrap(), b"unwind");
        assert!(!s.volume().exists(&join(&folder, "app-center.exe.new")));
        assert_eq!(app_center_version(s.volume()), Some(Some(String::from("0.9.0"))));
        // The kernel, staged for the next start; the download is cleared.
        let marker = boot::staged(&s.fake.esp).unwrap();
        assert_eq!(marker.version, "0.9.0");
        assert!(marker.matches(NEW_KERNEL));
        assert_eq!(s.fake.esp.read_file(boot::BOOT_FILE).unwrap(), b"the kernel installed");
        assert!(!s.volume().exists(&join(&dir(), "otw-kernel.efi")));
        assert!(s.updates.offers.is_empty());
        let page = view(&s.updates, true, true);
        assert_eq!(page.headline, "Restart to finish installing OTW 0.9.0.");
        assert_eq!(page.action, Some(Action::Restart));
        assert_eq!(s.updates.attention().as_deref(), Some("Restart to finish installing OTW 0.9.0"));
        // What is new is kept for after the restart.
        let notes = String::from_utf8(s.volume().read(&join(&dir(), "notes.txt")).unwrap()).unwrap();
        assert!(notes.contains("url=https://example.test/v0.9.0") && notes.ends_with("Faster.\nSmaller."));
        // Looking again does not offer the staged kernel.
        s.check_now();
        assert!(s.updates.offers.is_empty());
    }

    /// A kernel image of build `timestamp` (a PE header is all staging reads).
    fn pe_kernel(timestamp: u32) -> Vec<u8> {
        let mut image = vec![0u8; 0x60];
        image[..2].copy_from_slice(b"MZ");
        image[0x3C..0x40].copy_from_slice(&0x40u32.to_le_bytes());
        image[0x40..0x44].copy_from_slice(b"PE\0\0");
        image[0x48..0x4C].copy_from_slice(&timestamp.to_le_bytes());
        image.extend_from_slice(b"OTW kernel 0.9.0");
        image
    }

    fn symbol_file(timestamp: u32) -> Vec<u8> {
        format!("OTW-SYMBOLS {timestamp:08x}\n1000 efi_main\n").into_bytes()
    }

    #[test]
    fn the_kernel_s_symbol_file_is_staged_with_it() {
        let mut s = setup("install-sym");
        let (kernel, symbols) = (pe_kernel(0x6000_0001), symbol_file(0x6000_0001));
        s.serve("v0.9.0", &[("kernel", "0.9.0", &[("otw-kernel.efi", &kernel), ("otw-kernel.sym", &symbols)])], true);
        s.check_now();
        assert_eq!(titles(&s.install()), ["Restart to finish installing OTW 0.9.0"]);
        let marker = boot::staged(&s.fake.esp).unwrap();
        assert!(marker.matches(&kernel));
        assert!(marker.symbols_match(&symbols));
        assert_eq!(s.fake.esp.read_file(boot::STAGED_SYM).unwrap(), symbols);
        assert!(!s.volume().exists(&join(&dir(), "otw-kernel.sym")), "the download is cleared");
    }

    #[test]
    fn a_tampered_symbol_file_refuses_the_update() {
        let mut s = setup("install-sym-tampered");
        let (kernel, symbols) = (pe_kernel(0x6000_0001), symbol_file(0x6000_0001));
        s.serve("v0.9.0", &[("kernel", "0.9.0", &[("otw-kernel.efi", &kernel), ("otw-kernel.sym", &symbols)])], true);
        s.check_now();
        let url = releases::file_url(releases::base_url(), "v0.9.0", "otw-kernel.sym");
        s.fake.served.borrow_mut().insert(url, symbol_file(0x6000_0002));
        assert!(s.install().is_empty());
        assert!(s.updates.message.as_deref().unwrap().contains("otw-kernel.sym"));
        assert_eq!(boot::staged(&s.fake.esp), None);
        assert!(s.fake.esp.read_file(boot::STAGED_SYM).is_err());
    }

    #[test]
    fn a_signed_symbol_file_of_another_build_is_left_out() {
        let mut s = setup("install-sym-other");
        let (kernel, symbols) = (pe_kernel(0x6000_0001), symbol_file(0x5000_0000));
        s.serve("v0.9.0", &[("kernel", "0.9.0", &[("otw-kernel.efi", &kernel), ("otw-kernel.sym", &symbols)])], true);
        s.check_now();
        assert_eq!(titles(&s.install()), ["Restart to finish installing OTW 0.9.0"]);
        let marker = boot::staged(&s.fake.esp).unwrap();
        assert!(marker.matches(&kernel));
        assert_eq!(marker.symbols, None);
        assert!(s.fake.esp.read_file(boot::STAGED_SYM).is_err());
    }

    #[test]
    fn a_release_without_a_symbol_file_still_installs() {
        // Releases from before #486.
        let mut s = setup("install-nosym");
        let kernel = pe_kernel(0x6000_0001);
        s.serve("v0.9.0", &[("kernel", "0.9.0", &[("otw-kernel.efi", &kernel)])], true);
        s.check_now();
        assert_eq!(titles(&s.install()), ["Restart to finish installing OTW 0.9.0"]);
        let marker = boot::staged(&s.fake.esp).unwrap();
        assert!(marker.matches(&kernel));
        assert_eq!(marker.symbols, None);
    }

    #[test]
    fn installing_arch_suffixed_assets_writes_them_under_their_installed_names() {
        let mut s = setup("install-arch");
        let exe = app_center_exe("0.9.0");
        let k_sha = crate::update::sha256::hex(&crate::update::sha256::digest(NEW_KERNEL));
        let a_sha = crate::update::sha256::hex(&crate::update::sha256::digest(&exe));
        let u_sha = crate::update::sha256::hex(&crate::update::sha256::digest(b"unwind-arm64"));
        let text = format!(
            "{{\"format\": 1, \"release\": \"v0.9.0\", \"published\": \"2026-12-01T10:00:00Z\", \"notes\": \"ARM64.\", \"notes_url\": \"https://example.test/v0.9.0\", \"parts\": [\
             {{\"id\": \"kernel\", \"name\": \"OTW\", \"version\": \"0.9.0\", \"files\": [{{\"name\": \"otw-kernel-aarch64.efi\", \"size\": {}, \"sha256\": \"{k_sha}\"}}]}},\
             {{\"id\": \"app-center\", \"name\": \"App Center\", \"version\": \"0.9.0\", \"files\": [\
               {{\"name\": \"app-center-aarch64.exe\", \"as\": \"app-center.exe\", \"size\": {}, \"sha256\": \"{a_sha}\"}},\
               {{\"name\": \"libunwind-aarch64.dll\", \"as\": \"libunwind.dll\", \"size\": 12, \"sha256\": \"{u_sha}\"}}\
             ]}}\
             ]}}",
            NEW_KERNEL.len(),
            exe.len()
        );
        let (manifest_url, signature_url) = releases::manifest_urls(releases::base_url());
        {
            let mut served = s.fake.served.borrow_mut();
            served.insert(manifest_url, text.as_bytes().to_vec());
            served.insert(signature_url, sign(text.as_bytes()));
            served.insert(releases::file_url(releases::base_url(), "v0.9.0", "otw-kernel-aarch64.efi"), NEW_KERNEL.to_vec());
            served.insert(releases::file_url(releases::base_url(), "v0.9.0", "app-center-aarch64.exe"), exe);
            served.insert(releases::file_url(releases::base_url(), "v0.9.0", "libunwind-aarch64.dll"), b"unwind-arm64".to_vec());
        }
        s.check_now();
        let events = s.install();
        assert_eq!(titles(&events), ["Restart to finish installing OTW 0.9.0"]);
        let folder = parse_path(APP_CENTER_DIR);
        assert_eq!(s.volume().read(&join(&folder, "libunwind.dll")).unwrap(), b"unwind-arm64");
        assert!(!s.volume().exists(&join(&folder, "libunwind-aarch64.dll")));
        assert!(!s.volume().exists(&join(&folder, "app-center-aarch64.exe")));
        assert_eq!(app_center_version(s.volume()), Some(Some(String::from("0.9.0"))));
        assert!(boot::staged(&s.fake.esp).unwrap().matches(NEW_KERNEL));
    }

    #[test]
    fn a_tampered_file_installs_nothing() {
        let mut s = setup("tampered");
        let exe = app_center_exe("0.9.0");
        s.serve("v0.9.0", &[("kernel", "0.9.0", &[("otw-kernel.efi", NEW_KERNEL)]), ("app-center", "0.9.0", &[("app-center.exe", &exe)])], true);
        s.check_now();
        // The server gives another kernel than the one signed for.
        let url = releases::file_url(releases::base_url(), "v0.9.0", "otw-kernel.efi");
        s.fake.served.borrow_mut().insert(url, b"OTW kernel 0.9.0 with a backdoor".to_vec());
        assert!(s.install().is_empty());
        assert!(s.updates.message.as_deref().unwrap().contains("otw-kernel.efi"));
        assert_eq!(boot::staged(&s.fake.esp), None);
        assert_eq!(app_center_version(s.volume()), Some(Some(String::from("0.1.0"))), "nothing installed, the good files neither");
        assert!(!s.volume().exists(&join(&dir(), "app-center.exe")));
        assert_eq!(s.updates.offers.len(), 2, "still offered");
    }

    #[test]
    fn a_running_app_center_is_replaced_when_it_closes() {
        let mut s = setup("running");
        let exe = app_center_exe("0.9.0");
        s.serve("v0.9.0", &[("app-center", "0.9.0", &[("app-center.exe", &exe)])], true);
        s.check_now();
        s.fake.running.borrow_mut().push(String::from("app-center-gui.exe"));
        assert!(s.install().is_empty());
        assert_eq!(app_center_version(s.volume()), Some(Some(String::from("0.1.0"))));
        assert_eq!(view(&s.updates, true, true).headline, "The App Center is updated when it closes.");
        assert!(s.tick_at(1).is_empty());
        s.fake.running.borrow_mut().clear();
        assert_eq!(titles(&s.tick_at(2)), ["The App Center was updated to 0.9.0"]);
        assert_eq!(app_center_version(s.volume()), Some(Some(String::from("0.9.0"))));
        assert!(s.updates.waiting.is_none());
    }

    #[test]
    fn the_next_desktop_says_what_the_start_did_once() {
        let mut s = setup("notice");
        s.fake.esp.create_dir(boot::DIR).unwrap();
        s.volume().create_dir(&parse_path("C:\\ProgramData")).unwrap();
        s.volume().create_dir(&parse_path("C:\\ProgramData\\OTW")).unwrap();
        s.volume().create_dir(&dir()).unwrap();
        s.volume().write(&join(&dir(), "notes.txt"), b"release=v9\nurl=https://example.test/v9\n\nFaster.").unwrap();
        s.fake.esp.write_file(boot::NOTICE, Notice::Updated(releases::VERSION.into()).text().as_bytes()).unwrap();
        let events = s.tick_at(1);
        assert_eq!(titles(&events), [format!("OTW was updated to {}", releases::VERSION)]);
        let page = view(&s.updates, true, true);
        assert_eq!(page.notes_title, Some(format!("What's new in OTW {}", releases::VERSION)));
        assert_eq!((page.notes.as_str(), page.notes_url.as_str()), ("Faster.", "https://example.test/v9"));
        assert!(titles(&s.tick_at(2)).is_empty());

        let mut s = setup("rolled-back");
        s.fake.esp.create_dir(boot::DIR).unwrap();
        s.fake.esp.write_file(boot::NOTICE, b"rolledback=0.9.0\n").unwrap();
        assert_eq!(titles(&s.tick_at(1)), ["OTW 0.9.0 did not start"]);
        assert!(s.updates.message.as_deref().unwrap().contains("will not be offered again"));
    }

    #[test]
    fn the_page_tells_standard_users_an_administrator_must_approve() {
        let mut s = setup("view");
        s.serve("v0.9.0", &[("kernel", "0.9.0", &[("otw-kernel.efi", NEW_KERNEL)])], true);
        s.check_now();
        let admin = view(&s.updates, true, true);
        assert_eq!(admin.action, Some(Action::Install));
        assert_eq!(admin.admin_note, None);
        assert_eq!(admin.rows, vec![(String::from("OTW 0.9.0"), format!("installed: {}", releases::VERSION), String::from("1 KiB"), String::from("from OTW releases"))]);
        assert_eq!(admin.notes_title.as_deref(), Some("What's new in v0.9.0"));
        let standard = view(&s.updates, false, true);
        assert!(standard.admin_note.unwrap().contains("administrator must approve"));
        // Without the helper nothing can be looked for.
        let without = view(&Updates::new(), true, false);
        assert!(!without.can_check);
        assert!(without.message.unwrap().contains("otw-update.exe"));
        assert_eq!(without.headline, "OTW has not looked for updates yet.");
        assert_eq!(without.last_check, "Last checked: never");
        // Declined: nothing installed, and the page says why.
        s.updates.declined();
        assert!(view(&s.updates, true, true).message.unwrap().contains("administrator's approval"));
    }

    #[test]
    fn the_page_shows_progress_and_its_buttons_are_where_they_are_drawn() {
        let mut updates = Updates::new();
        updates.busy = Some(Busy::Downloading { parts: Vec::new(), done: 3 << 20, total: 6 << 20 });
        let v = view(&updates, true, true);
        assert_eq!(v.progress, Some((3 << 20, 6 << 20)));
        assert_eq!(v.headline, "Downloading updates: 3.0 MiB of 6.0 MiB");
        assert!(!v.can_check && v.action.is_none());
        assert_eq!(updates.attention().as_deref(), Some("Downloading updates (50%)"));
        let mut v = view(&Updates::new(), true, true);
        v.action = Some(Action::Install);
        let mut page = Page::new(Rect::new(200, 100, 840, 600), v);
        let center = |r: Rect| (r.left + r.width() / 2, r.top + r.height() / 2);
        let (x, y) = center(page.check_rect());
        assert_eq!(page.click(x, y), Outcome::Act(Action::CheckNow));
        let (x, y) = center(page.action_rect());
        assert_eq!(page.click(x, y), Outcome::Act(Action::Install));
        assert_eq!(page.click(page.rect.left + 2, page.rect.bottom - 2), Outcome::Nothing);
        assert_eq!(page.key(Key::Enter, Mods::default()), Outcome::Act(Action::Install));
        assert_eq!(page.key(Key::F5, Mods::default()), Outcome::Act(Action::CheckNow));
        // Nothing chosen: Enter is the main button.
        page.focus = None;
        assert_eq!(page.key(Key::Enter, Mods::default()), Outcome::Act(Action::Install));
    }

    #[test]
    fn times_and_sizes_read_well() {
        assert_eq!(when(0), "Thu 1 Jan 1970, 00:00 UTC");
        assert_eq!(when(1_764_419_280), "Sat 29 Nov 2025, 12:28 UTC");
        assert_eq!(size_text(5_533_696), "5.2 MiB");
        assert_eq!(size_text(1000), "1 KiB");
        let notice = Toast::new("a", "b").notice();
        assert_eq!((notice.app.id.as_str(), notice.seconds, notice.choices.len()), (super::super::notice::UPDATES, Some(TOAST_SECONDS), 2));
    }

    /// The helper writes its download and its status file in DIR, where
    /// the logged-on user's token may not (#1698): it runs as one that may.
    #[test]
    fn the_helper_may_write_where_it_downloads_and_the_user_may_not() {
        use crate::win32::security::access::{file, Decision, FileOp};
        use crate::win32::security::{Sid, Token};
        let user = Token::user("tester", Sid::parse("S-1-5-21-1-2-3-1000").unwrap(), true, "C:\\Users\\tester", false);
        let helper = helper_token();
        for name in ["status.txt", "otw-update.json.part", "otw-update.json"] {
            let path = format!("{DIR}\\{name}");
            assert_eq!(file(&helper, FileOp::Write, &path, &|_| false), Decision::Allow, "{path}");
            assert_eq!(file(&user, FileOp::Write, &path, &|_| false), Decision::Deny, "{path}");
        }
        assert_eq!(file(&helper, FileOp::CreateFolder, DIR, &|_| false), Decision::Allow);
    }

    // ── Repositories (#1769) ─────────────────────────────────────────────

    use crate::update::manifest::testing::{public_other, sign_other};

    const LAN: &str = "http://192.168.1.3:8765/releases";
    const DEV_KERNEL: &str = "0.9.0+dev.5.gabc1234";

    #[test]
    fn each_part_comes_from_the_repository_with_its_newest_version() {
        let mut s = setup("repos-newest");
        let exe = app_center_exe("0.9.0");
        s.serve("v0.9.0", &[("kernel", "0.9.0", &[("otw-kernel.efi", NEW_KERNEL)]), ("app-center", "0.9.0", &[("app-center.exe", &exe)])], true);
        s.add_repo("Dev PC", LAN, public_other());
        s.serve_at(LAN, "v0.9.0-dev.5", &[("kernel", DEV_KERNEL, &[("otw-kernel.efi", b"OTW dev kernel")])], sign_other);
        assert!(s.check_now().is_empty());
        // One helper run per repository.
        assert_eq!(s.fake.started.borrow().len(), 2);
        let offered: Vec<(&str, &str, &str)> = s.updates.offers.iter().map(|o| (o.part.id.as_str(), o.part.version.as_str(), s.updates.found[o.source].name.as_str())).collect();
        assert_eq!(offered, [("kernel", DEV_KERNEL, "Dev PC"), ("app-center", "0.9.0", "OTW releases")]);
        assert_eq!(s.looked(repos::BUILTIN).result, "Offered App Center 0.9.0");
        assert_eq!(s.looked(LAN).result, format!("Offered OTW {DEV_KERNEL}"));
        let page = view(&s.updates, true, true);
        assert_eq!(page.rows[0].3, "from Dev PC");
        assert_eq!(page.repos.len(), 2);
        assert!(page.repos[1].last.ends_with(&format!(": Offered OTW {DEV_KERNEL}")), "{}", page.repos[1].last);
        // Installing takes each part's files from where it was found, each
        // checked against its own manifest.
        s.install();
        let download = s.fake.started.borrow().last().unwrap().clone();
        assert!(download.contains(&format!("{LAN}/download/v0.9.0-dev.5/otw-kernel.efi")), "{download}");
        assert!(download.contains(&releases::file_url(releases::base_url(), "v0.9.0", "app-center.exe")), "{download}");
        let marker = boot::staged(&s.fake.esp).unwrap();
        assert_eq!(marker.version, DEV_KERNEL);
        assert!(marker.matches(b"OTW dev kernel"));
        assert_eq!(app_center_version(s.volume()), Some(Some(String::from("0.9.0"))));
    }

    #[test]
    fn a_repository_whose_manifest_another_key_signed_offers_nothing_and_says_why() {
        let mut s = setup("repos-wrong-key");
        s.serve("v0.9.0", &[("app-center", "0.9.0", &[("app-center.exe", &app_center_exe("0.9.0"))])], true);
        s.add_repo("Dev PC", LAN, public_other());
        // Signed with the releases' (test) key, not the one it was added with.
        s.serve_at(LAN, "v0.9.0-dev.5", &[("kernel", DEV_KERNEL, &[("otw-kernel.efi", b"OTW dev kernel")])], sign);
        s.check_now();
        assert_eq!(s.updates.offers.iter().map(|o| o.part.id.as_str()).collect::<Vec<_>>(), ["app-center"]);
        let looked = s.looked(LAN);
        assert!(looked.failed && looked.result.starts_with("Refused: ") && looked.result.contains("signature"), "{looked:?}");
        assert!(!s.updates.last_failed, "the releases answered");
        assert_eq!(s.updates.found.len(), 1);
    }

    #[test]
    fn a_repository_that_does_not_answer_does_not_stop_the_others() {
        let mut s = setup("repos-unreachable");
        // The releases do not answer (nothing served there); the next does.
        s.add_repo("Dev PC", LAN, public_other());
        s.serve_at(LAN, "v0.9.0-dev.5", &[("kernel", DEV_KERNEL, &[("otw-kernel.efi", b"OTW dev kernel")])], sign_other);
        let events = s.tick_at(check::FIRST_DELAY.as_secs());
        let events = [events, s.tick_at(check::FIRST_DELAY.as_secs())].concat();
        assert_eq!(titles(&events), ["Updates are ready"]);
        assert_eq!(s.updates.offers.len(), 1);
        let builtin = s.looked(repos::BUILTIN);
        assert!(builtin.failed && builtin.result.contains("unreachable"), "{builtin:?}");
        assert!(!s.updates.last_failed && s.updates.last_check.is_some());
        // Neither answers: the page says so, of each.
        let mut s = setup("repos-none-answer");
        s.add_repo("Dev PC", LAN, public_other());
        s.check_now();
        assert!(s.updates.last_failed);
        let message = s.updates.message.clone().unwrap();
        assert!(message.starts_with("No update repository could be reached: OTW releases (") && message.contains("; Dev PC ("), "{message}");
    }

    #[test]
    fn with_every_repository_switched_off_nothing_is_looked_for() {
        let mut s = setup("repos-off");
        s.updates.repos.apply(&Change::Switch(repos::BUILTIN.into(), false)).unwrap();
        s.check_now();
        assert!(s.fake.started.borrow().is_empty());
        assert!(s.updates.message.as_deref().unwrap().contains("No update repository is switched on"));
        // Switched off: it is not asked; the one on is.
        s.add_repo("Dev PC", LAN, public_other());
        s.serve_at(LAN, "v0.9.0-dev.5", &[("kernel", DEV_KERNEL, &[("otw-kernel.efi", b"k")])], sign_other);
        s.check_now();
        assert_eq!(s.fake.started.borrow().len(), 1);
        assert!(s.fake.started.borrow()[0].contains(LAN));
    }

    #[test]
    fn the_list_and_each_look_are_kept_and_a_damaged_list_is_the_releases_alone() {
        let mut s = setup("repos-kept");
        let add = Change::Add { name: "Dev PC".into(), base: LAN.into(), key: public_other() };
        s.updates.change_repos(&s.fake.volume, &add).unwrap();
        assert!(s.updates.message.as_deref().unwrap().contains("Dev PC was added"));
        s.serve_at(LAN, "v0.9.0-dev.5", &[("kernel", DEV_KERNEL, &[("otw-kernel.efi", b"k")])], sign_other);
        s.check_now();
        // After a restart: the list, and how each look went.
        let mut again = Updates::new();
        again.logged_on(Some(s.volume()), None, s.start);
        // (The test changed the releases' key in memory only.)
        assert_eq!(again.repos.list[1..], s.updates.repos.list[1..]);
        assert!(again.repos.list[0].builtin && again.repos.list[0].enabled);
        assert_eq!(again.looked, s.updates.looked);
        assert_eq!(again.repos_warning, None);
        // Switched off: what it offered goes.
        s.updates.change_repos(&s.fake.volume, &Change::Switch(LAN.into(), false)).unwrap();
        assert!(s.updates.offers.is_empty());
        // The built-in one cannot be removed; the change is refused, the
        // list kept as it was.
        assert!(s.updates.change_repos(&s.fake.volume, &Change::Remove(repos::BUILTIN.into())).is_err());
        assert_eq!(s.updates.repos.list.len(), 2);
        // A damaged file: the releases alone, and the page says why.
        s.volume().write(&parse_path(repos::FILE), b"repo=on nonsense\n").unwrap();
        let mut damaged = Updates::new();
        damaged.logged_on(Some(s.volume()), None, s.start);
        assert_eq!(damaged.repos, Repositories::new());
        assert!(view(&damaged, true, true).repos_warning.unwrap().contains("only OTW's releases"));
    }

    #[test]
    fn get_key_brings_what_the_repository_says_about_itself() {
        let mut s = setup("repos-probe");
        let info = format!("{{\"name\": \"Dev PC\", \"key\": \"{}\"}}", crate::update::sha256::hex(&public_other()));
        s.fake.served.borrow_mut().insert(repos::info_url(LAN), info.into_bytes());
        s.updates.probe(&s.fake.volume, &s.fake, LAN);
        assert_eq!(view(&s.updates, true, true).headline, format!("Asking {LAN} for its key..."));
        s.tick_at(1);
        assert_eq!(s.updates.probed, Some((LAN.to_string(), Ok(Info { name: "Dev PC".into(), key: public_other() }))));
        assert!(!s.volume().exists(&join(&dir(), repos::REPO_INFO)));
        // Not there: why.
        s.updates.probe(&s.fake.volume, &s.fake, "http://192.168.1.4:8765/releases");
        s.tick_at(2);
        let (_, result) = s.updates.probed.clone().unwrap();
        assert!(result.unwrap_err().contains("unreachable"));
    }

    #[test]
    fn a_part_s_row_keeps_the_offered_version_clear_of_the_installed_one() {
        // #1782: two development versions, in columns, overlapped.
        let row = (String::from("OTW 0.5.0+dev.530.gabc1234"), String::from("installed: 0.5.0+dev.100.gtest12"), String::from("12.9 MiB"), String::from("from Dev PC"));
        let [title, details] = row_lines(&row, 400);
        assert_eq!(title, row.0, "the whole version, on a line of its own");
        assert!(glyphs::width_sized(&title, true, 13) <= 400);
        assert!(details.starts_with("installed: 0.5.0+dev.100.gtest12") && details.ends_with("from Dev PC"), "{details}");
        // Narrow: cut, never wider than the room.
        let [title, details] = row_lines(&row, 120);
        assert!(glyphs::width_sized(&title, true, 13) <= 120 && glyphs::width(&details) <= 120);
    }

    #[test]
    fn a_kernel_with_no_room_on_the_boot_partition_is_explained_not_full() {
        // #1782: the ESP of images before it (40 MiB) took no second
        // kernel of 25 MiB; the page says what is wrong and what to do.
        let mut s = setup("no-room");
        let free = boot::Files::free_bytes(&s.fake.esp).unwrap();
        let big = vec![7u8; free as usize + 4096];
        s.serve("v0.9.0", &[("kernel", "0.9.0", &[("otw-kernel.efi", &big)])], true);
        s.check_now();
        assert!(s.install().is_empty());
        let message = s.updates.message.clone().unwrap_or_default();
        assert!(message.starts_with("OTW 0.9.0 could not be installed: the boot partition"), "{message}");
        assert!(message.contains("write the new release's disk image") && !message.contains("Full"), "{message}");
        assert_eq!(s.fake.esp.read_file(boot::BOOT_FILE).unwrap(), b"the kernel installed");
    }
}

#[cfg(test)]
#[path = "updates_restart_tests.rs"]
mod restart_tests;
