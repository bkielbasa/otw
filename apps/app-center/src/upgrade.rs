//! Keeping installed programs up to date.
//!
//! What is installed comes from the uninstall registry
//! (`...\CurrentVersion\Uninstall`, read by the front end, see
//! [`System`]). Each program is matched to a package as winget does it
//! ([`Matcher`]): first what the App Center itself recorded when it
//! installed it, then the uninstall key's name or Windows Installer
//! product code (the index's `productcodes2`), then the normalized display
//! name and publisher together (`norm_names2`, `norm_publishers2`, see
//! [`crate::normalize`]). A match that is not unique is no match.
//!
//! A program can be updated when the package's newest version is newer
//! than its `DisplayVersion` by winget's ordering ([`crate::version`]);
//! where the package's programs write other versions in the registry than
//! the package's own, the `DisplayVersion` is first mapped to the package
//! version whose registry range holds it, as winget does
//! ([`crate::arp_version`]).
//!
//! Updating ([`install`]) downloads the newest installer (the same kind as
//! the one installed: the one whose product code is the program's key, or
//! a Windows Installer package for a Windows Installer product, and the
//! same architecture), checks its SHA-256, runs it silently
//! ([`Launch::for_installer`]), then reads the registry again to see that
//! the new version is there, and records what was installed in the App
//! Center's [`State`], which also keeps the programs the user pinned and
//! the versions they skipped.

use crate::arp_version::{self, VersionArp};
use crate::download;
use crate::error::{Error, Result};
use crate::index::{Index, Package};
use crate::manifest::{Arch, Installer, Manifest};
use crate::normalize::{normalize_name, normalize_publisher};
use crate::select::{self, Preferences};
use crate::source::{Fetch, Source};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};

/// Who a program is installed for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Scope {
    /// HKEY_LOCAL_MACHINE: every user.
    Machine,
    /// HKEY_CURRENT_USER.
    User,
}

/// A value of an uninstall key.
pub use installed_programs::Value as RegValue;

/// A program as its uninstall key tells of it.
#[derive(Debug, Clone, PartialEq)]
pub struct InstalledApp {
    /// The key's name: a Windows Installer product code, or a name the
    /// installer chose ("Notepad++").
    pub key: String,
    pub name: String,
    pub publisher: String,
    /// DisplayVersion; empty when the program gives none.
    pub version: String,
    pub scope: Scope,
    /// x86 for a key in the 32-bit view (WOW6432Node).
    pub arch: Option<Arch>,
    /// A Windows Installer product (WindowsInstaller = 1).
    pub msi: bool,
    pub uninstall: Option<String>,
    /// DisplayIcon: the file its icon is in, and which icon
    /// (`"C:\\Program Files\\Notepad++\\notepad++.exe,0"`).
    pub icon: Option<(String, i32)>,
    /// InstallLocation: the program's folder, when the key names it.
    pub location: Option<String>,
    /// winget installed it as a portable program
    /// (`WinGetInstallerType = portable`): its files are in winget's
    /// package folder and its key is winget's, updated by replacing the
    /// files ([`crate::portable`]).
    pub portable: bool,
}

/// Splits a `DisplayIcon` value into the file and the icon's index:
/// quotes are dropped, a trailing `,N` (or `,-N`, a resource id) is the
/// index, 0 when there is none.
pub fn icon_location(value: &str) -> Option<(String, i32)> {
    let value = value.trim().trim_end_matches('\0').trim();
    let (path, index) = match value.rsplit_once(',') {
        Some((path, n)) if n.trim().parse::<i32>().is_ok() => {
            (path.trim(), n.trim().parse::<i32>().unwrap_or(0))
        }
        _ => (value, 0),
    };
    let path = path.trim_matches('"').trim();
    (!path.is_empty()).then(|| (path.to_string(), index))
}

impl InstalledApp {
    /// Makes one from an uninstall key's values; None for what Settings'
    /// Apps page does not list either ([`installed_programs::from_values`]:
    /// keys without a DisplayName, system components, updates of other
    /// programs).
    pub fn from_values(
        key: &str,
        values: &[(String, RegValue)],
        scope: Scope,
        arch: Option<Arch>,
    ) -> Option<InstalledApp> {
        let view = crate::uninstall::view_of(scope, arch.as_ref());
        installed_programs::from_values(key, values, view).map(|p| InstalledApp {
            arch,
            ..InstalledApp::from(&p)
        })
    }
}

/// How a program was matched to its package.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum MatchedBy {
    NameAndPublisher,
    ProductCode,
    /// The App Center installed it and noted its key.
    Recorded,
}

impl MatchedBy {
    pub fn label(self) -> &'static str {
        match self {
            MatchedBy::Recorded => "installed by App Center",
            MatchedBy::ProductCode => "product code",
            MatchedBy::NameAndPublisher => "name and publisher",
        }
    }
}

/// Looks programs up in the index.
pub struct Matcher<'a> {
    index: &'a Index,
    codes: HashMap<String, Vec<usize>>,
    names: HashMap<&'a str, Vec<usize>>,
    publishers: HashMap<&'a str, Vec<usize>>,
}

impl<'a> Matcher<'a> {
    pub fn new(index: &'a Index) -> Matcher<'a> {
        let mut codes: HashMap<String, Vec<usize>> = HashMap::new();
        let mut names: HashMap<&str, Vec<usize>> = HashMap::new();
        let mut publishers: HashMap<&str, Vec<usize>> = HashMap::new();
        for (i, p) in index.packages.iter().enumerate() {
            // An added repository's programs update only what was
            // installed from it (recorded), never a program found by its
            // name or product code: a repository could otherwise claim
            // another publisher's program. OTW's catalogue and the
            // community's are matched as winget matches.
            if p.repo_id().is_some_and(|r| r != crate::repos::OTW) {
                continue;
            }
            for c in p.product_codes.iter().chain(&p.upgrade_codes) {
                codes.entry(c.to_lowercase()).or_default().push(i);
            }
            for n in &p.norm_names {
                names.entry(n.as_str()).or_default().push(i);
            }
            for n in &p.norm_publishers {
                publishers.entry(n.as_str()).or_default().push(i);
            }
        }
        Matcher {
            index,
            codes,
            names,
            publishers,
        }
    }

    /// Packages whose normalized names and publishers both have the
    /// program's.
    fn by_name(&self, app: &InstalledApp) -> Vec<usize> {
        let name = normalize_name(&app.name);
        let publisher = normalize_publisher(&app.publisher);
        if name.name.is_empty() || publisher.is_empty() {
            return Vec::new();
        }
        let Some(by_publisher) = self.publishers.get(publisher.as_str()) else {
            return Vec::new();
        };
        let mut out: Vec<usize> = Vec::new();
        for n in name.with_arch().iter().chain(std::iter::once(&name.name)) {
            for i in self.names.get(n.as_str()).into_iter().flatten() {
                if by_publisher.contains(i) && !out.contains(i) {
                    out.push(*i);
                }
            }
            if !out.is_empty() {
                break;
            }
        }
        out
    }

    /// The package of an installed program, if exactly one fits.
    pub fn find(&self, app: &InstalledApp, state: &State) -> Option<(&'a Package, MatchedBy)> {
        if let Some(r) = state
            .records
            .iter()
            .find(|r| r.key.eq_ignore_ascii_case(&app.key))
        {
            if let Some(p) = self.index.get_in(&r.id, Some(&r.repo)) {
                return Some((p, MatchedBy::Recorded));
            }
            if !r.repo.is_empty() {
                // Updates come from the repository it was installed from
                // only; that one is switched off or did not answer.
                return None;
            }
        }
        let by_name = self.by_name(app);
        if let Some(by_code) = self.codes.get(&app.key.to_lowercase()) {
            let mut by_code = by_code.clone();
            by_code.dedup();
            if by_code.len() > 1 {
                // Several packages install this key: the one whose name
                // fits too.
                by_code.retain(|i| by_name.contains(i));
            }
            if let [one] = by_code[..] {
                return Some((&self.index.packages[one], MatchedBy::ProductCode));
            }
        }
        match by_name[..] {
            [one] => Some((&self.index.packages[one], MatchedBy::NameAndPublisher)),
            _ => None,
        }
    }
}

/// The version a package would update an installed `version` to, if it is
/// newer: the newest version, with the program's registry version mapped
/// to a package version by the newest version's registry range where the
/// index gives one ([`crate::arp_version`]).
pub fn newer_version(package: &Package, installed: &str) -> Option<String> {
    newer_version_mapped(package, installed, &[])
}

/// [`newer_version`] with the package's version list, which maps a
/// registry version to the package version whose range holds it.
pub fn newer_version_mapped(
    package: &Package,
    installed: &str,
    versions: &[VersionArp],
) -> Option<String> {
    if installed.trim().is_empty() || package.latest_version.is_empty() {
        // An unknown version is not offered an update (as winget does).
        return None;
    }
    let mapped = arp_version::map_installed(installed, &VersionArp::latest_of(package), versions);
    mapped
        .is_older_than(&package.latest_version)
        .then(|| package.latest_version.clone())
}

/// Why an available update is held back.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Hold {
    Pinned,
    /// The user skipped this version.
    Skipped,
}

/// An installed program and the newer version of its package.
#[derive(Debug, Clone, PartialEq)]
pub struct Available {
    pub app: InstalledApp,
    pub id: String,
    pub package_name: String,
    pub available: String,
    pub matched_by: MatchedBy,
    pub hold: Option<Hold>,
}

/// An installed program and what it was matched to.
#[derive(Debug, Clone, PartialEq)]
pub struct Listed {
    pub app: InstalledApp,
    /// The package and how it was matched; None if none was.
    pub package: Option<(String, MatchedBy)>,
    /// A newer version, if the package has one.
    pub available: Option<String>,
}

/// Every installed program with its package and newer version, in the
/// order given.
pub fn list(index: &Index, apps: &[InstalledApp], state: &State) -> Vec<Listed> {
    let matcher = Matcher::new(index);
    apps.iter()
        .map(|app| match matcher.find(app, state) {
            Some((p, by)) => Listed {
                app: app.clone(),
                package: Some((p.id.clone(), by)),
                available: newer_version(p, &app.version),
            },
            None => Listed {
                app: app.clone(),
                package: None,
                available: None,
            },
        })
        .collect()
}

/// The installed programs that have a newer version, by name.
pub fn available_updates(index: &Index, apps: &[InstalledApp], state: &State) -> Vec<Available> {
    available_updates_mapped(index, apps, state, &mut |_| Vec::new())
}

/// [`available_updates`], with `versions` giving a package's version list
/// (with each version's registry range) for the packages whose newest
/// version's registry versions differ from its own
/// ([`arp_version::needs_version_list`]); an empty list where it cannot.
pub fn available_updates_mapped(
    index: &Index,
    apps: &[InstalledApp],
    state: &State,
    versions: &mut dyn FnMut(&Package) -> Vec<VersionArp>,
) -> Vec<Available> {
    let matcher = Matcher::new(index);
    let mut lists: HashMap<String, Vec<VersionArp>> = HashMap::new();
    let mut out: Vec<Available> = Vec::new();
    for app in apps {
        let Some((package, matched_by)) = matcher.find(app, state) else {
            continue;
        };
        let list = if arp_version::needs_version_list(package) && !app.version.trim().is_empty() {
            lists
                .entry(package.id.clone())
                .or_insert_with(|| versions(package))
                .as_slice()
        } else {
            &[]
        };
        let Some(available) = newer_version_mapped(package, &app.version, list) else {
            continue;
        };
        // One program in both registry views is offered once.
        if out
            .iter()
            .any(|a| a.id == package.id && a.app.key.eq_ignore_ascii_case(&app.key))
        {
            continue;
        }
        let hold = if state.is_pinned(&package.id) {
            Some(Hold::Pinned)
        } else if state.skipped(&package.id) == Some(available.as_str()) {
            Some(Hold::Skipped)
        } else {
            None
        };
        out.push(Available {
            app: app.clone(),
            id: package.id.clone(),
            package_name: package.name.clone(),
            available,
            matched_by,
            hold,
        });
    }
    out.sort_by(|a, b| a.app.name.to_lowercase().cmp(&b.app.name.to_lowercase()));
    out
}

/// What the App Center installed: the package, its version and the
/// uninstall key it wrote.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Record {
    pub id: String,
    pub version: String,
    pub key: String,
    /// The added repository it was installed from (its address); empty:
    /// the built-in catalogue.
    pub repo: String,
}

/// The App Center's own notes: what it installed, the pinned packages and
/// the skipped versions. Kept as a small tab-separated text file.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct State {
    pub records: Vec<Record>,
    /// Package ids, lower case.
    pub pins: BTreeSet<String>,
    /// Package id (lower case) → the version skipped.
    pub skips: BTreeMap<String, String>,
}

impl State {
    pub fn parse(text: &str) -> State {
        let mut state = State::default();
        for line in text.lines() {
            let fields: Vec<&str> = line.split('\t').collect();
            match fields[..] {
                ["installed", id, version, key] => state.records.push(Record {
                    id: id.into(),
                    version: version.into(),
                    key: key.into(),
                    repo: String::new(),
                }),
                ["installed", id, version, key, repo] => state.records.push(Record {
                    id: id.into(),
                    version: version.into(),
                    key: key.into(),
                    repo: repo.into(),
                }),
                ["pin", id] => {
                    state.pins.insert(id.to_lowercase());
                }
                ["skip", id, version] => {
                    state.skips.insert(id.to_lowercase(), version.into());
                }
                // Comments, blank lines and what a newer App Center wrote.
                _ => {}
            }
        }
        state
    }

    pub fn to_text(&self) -> String {
        let mut out = String::from("# App Center: installed programs, pins and skipped versions\n");
        for r in &self.records {
            // The repository only when it is not the built-in catalogue: an
            // older App Center then still reads the line.
            if r.repo.is_empty() {
                out.push_str(&format!("installed\t{}\t{}\t{}\n", r.id, r.version, r.key));
            } else {
                out.push_str(&format!("installed\t{}\t{}\t{}\t{}\n", r.id, r.version, r.key, r.repo));
            }
        }
        for id in &self.pins {
            out.push_str(&format!("pin\t{id}\n"));
        }
        for (id, v) in &self.skips {
            out.push_str(&format!("skip\t{id}\t{v}\n"));
        }
        out
    }

    /// Reads the state file; a missing one is an empty state.
    pub fn load(path: &Path) -> Result<State> {
        match std::fs::read_to_string(path) {
            Ok(text) => Ok(State::parse(&text)),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(State::default()),
            Err(e) => Err(e.into()),
        }
    }

    /// Writes it whole, through a temporary file.
    pub fn save(&self, path: &Path) -> Result<()> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let tmp = path.with_extension("tmp");
        std::fs::write(&tmp, self.to_text())?;
        std::fs::rename(&tmp, path)?;
        Ok(())
    }

    pub fn is_pinned(&self, id: &str) -> bool {
        self.pins.contains(&id.to_lowercase())
    }

    pub fn pin(&mut self, id: &str, pinned: bool) {
        if pinned {
            self.pins.insert(id.to_lowercase());
        } else {
            self.pins.remove(&id.to_lowercase());
        }
    }

    pub fn skipped(&self, id: &str) -> Option<&str> {
        self.skips.get(&id.to_lowercase()).map(String::as_str)
    }

    pub fn skip(&mut self, id: &str, version: &str) {
        self.skips.insert(id.to_lowercase(), version.to_string());
    }

    /// Notes that `id` `version` was installed under `key` (one record per
    /// key).
    pub fn record(&mut self, id: &str, version: &str, key: &str) {
        self.record_from(id, version, key, None);
    }

    /// [`State::record`], from the added repository `repo` (`None`: the
    /// built-in catalogue).
    pub fn record_from(&mut self, id: &str, version: &str, key: &str, repo: Option<&str>) {
        self.records.retain(|r| !r.key.eq_ignore_ascii_case(key));
        self.records.push(Record {
            id: id.into(),
            version: version.into(),
            key: key.into(),
            repo: repo.unwrap_or("").into(),
        });
        // Installing a version ends skipping it.
        if self.skipped(id) == Some(version) {
            self.skips.remove(&id.to_lowercase());
        }
    }
}

/// Where the state file is: `APP_CENTER_DATA`, else
/// `%LOCALAPPDATA%\AppCenter` (Windows) or `~/.local/share/app-center`.
pub fn default_state_file() -> PathBuf {
    let env = |k: &str| {
        std::env::var_os(k)
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
    };
    let dir = if let Some(dir) = env("APP_CENTER_DATA") {
        dir
    } else if let (true, Some(dir)) = (cfg!(windows), env("LOCALAPPDATA")) {
        dir.join("AppCenter")
    } else if let Some(dir) = env("XDG_DATA_HOME") {
        dir.join("app-center")
    } else if let Some(home) = env("HOME").or_else(|| env("USERPROFILE")) {
        home.join(".local").join("share").join("app-center")
    } else {
        std::env::temp_dir().join("app-center")
    };
    dir.join("state.tsv")
}

/// How to run an installer.
#[derive(Debug, Clone, PartialEq)]
pub struct Launch {
    /// The program: the installer, or `msiexec.exe` for a package.
    pub program: String,
    /// Its command line, without the program.
    pub args: String,
    /// Whether it asks no questions.
    pub silent: bool,
    /// Ask for an administrator's rights up front ("runas"): the manifest
    /// says the installer needs them and does not ask itself.
    pub elevate: bool,
}

fn quote(path: &Path) -> String {
    format!("\"{}\"", path.display())
}

impl Launch {
    /// The command line winget would use: the manifest's silent switch, or
    /// the installer type's own (NSIS `/S`, Inno Setup `/VERYSILENT ...`,
    /// WiX Burn and Windows Installer `/quiet /norestart`), then its custom
    /// switch, and its upgrade switch when updating.
    ///
    /// A zip with an installer inside runs as that installer's type does;
    /// `path` is then the installer unpacked from it
    /// ([`crate::nested::unpack`]). Portable programs run no installer
    /// ([`crate::portable`]).
    pub fn for_installer(installer: &Installer, path: &Path, upgrade: bool) -> Result<Launch> {
        let kind = installer.effective_type();
        let default_silent = match kind {
            "nullsoft" => Some("/S"),
            "inno" => Some("/SP- /VERYSILENT /SUPPRESSMSGBOXES /NORESTART"),
            "burn" | "msi" | "wix" => Some("/quiet /norestart"),
            "exe" | "" => None,
            "portable" => {
                return Err(Error::Unsupported(
                    "a portable program has no installer to run; its files are put in place".into(),
                ))
            }
            other => {
                return Err(Error::Unsupported(format!(
                    "{} installers cannot be run by the App Center yet",
                    if installer.installer_type == "zip" {
                        format!("zip/{other}")
                    } else {
                        other.to_string()
                    }
                )))
            }
        };
        let silent_switch = installer.silent_switch.as_deref().or(default_silent);
        let mut args = Vec::new();
        let program = if matches!(kind, "msi" | "wix") {
            args.push(format!("/i {}", quote(path)));
            "msiexec.exe".to_string()
        } else {
            path.display().to_string()
        };
        if let Some(s) = silent_switch {
            args.push(s.to_string());
        }
        if let Some(c) = &installer.custom_switch {
            args.push(c.clone());
        }
        if upgrade {
            if let Some(u) = &installer.upgrade_switch {
                args.push(u.clone());
            }
        }
        let elevate = installer.elevation.as_deref() == Some("elevationRequired")
            || (matches!(kind, "msi" | "wix") && installer.scope.as_deref() != Some("user"));
        Ok(Launch {
            program,
            args: args.join(" "),
            silent: silent_switch.is_some(),
            elevate,
        })
    }
}

/// Whether an installer's exit code means it installed: 0, and Windows
/// Installer's "restart needed" codes (3010, 1641).
pub fn succeeded(installer: &Installer, code: u32) -> bool {
    code == 0
        || (matches!(installer.effective_type(), "msi" | "wix" | "burn")
            && (code == 3010 || code == 1641))
}

/// What a front end provides: the uninstall registry, and running a
/// program to its end.
pub trait System {
    fn installed_apps(&self) -> Vec<InstalledApp>;
    /// Runs it and waits; its exit code.
    fn run(&mut self, launch: &Launch) -> Result<u32>;

    /// The values of `app`'s uninstall key, read now (none where the
    /// system cannot tell).
    fn uninstall_values(&self, app: &InstalledApp) -> Vec<(String, RegValue)> {
        let _ = app;
        Vec::new()
    }

    /// Sets values of `app`'s uninstall key (a portable program's
    /// `DisplayVersion` after its files were replaced).
    fn set_uninstall_values(
        &mut self,
        app: &InstalledApp,
        values: &[(String, RegValue)],
    ) -> Result<()> {
        let _ = values;
        Err(Error::Unsupported(format!(
            "the uninstall entry of {} cannot be changed here",
            app.name
        )))
    }

    /// Makes the uninstall key `key` of this user (HKEY_CURRENT_USER) with
    /// `values`: a portable program the App Center put in place
    /// ([`crate::portable_install`]).
    fn create_uninstall_key(&mut self, key: &str, values: &[(String, RegValue)]) -> Result<()> {
        let _ = values;
        Err(Error::Unsupported(format!("the uninstall entry {key} cannot be made here")))
    }

    /// Deletes this user's uninstall key `key`.
    fn delete_uninstall_key(&mut self, key: &str) -> Result<()> {
        Err(Error::Unsupported(format!("the uninstall entry {key} cannot be removed here")))
    }

    /// Runs installers that need an administrator's rights one after the
    /// other, asking for those rights once for all of them where the
    /// system can, telling `report` as each is checked, starts and ends.
    /// An error is for the whole batch (the user declined): the ones not
    /// reported did not run.
    ///
    /// Windows runs [`Elevated::entry`] only: an elevated helper finds,
    /// copies and checks each installer itself ([`crate::batch`]), taking
    /// nothing but bytes it checks from `downloads`. This default, for
    /// systems without one, runs each [`Elevated::launch`].
    fn run_elevated(
        &mut self,
        items: &[Elevated],
        downloads: &Path,
        report: &mut dyn FnMut(crate::batch::BatchEvent),
    ) -> Result<()> {
        use crate::batch::BatchEvent;
        let _ = downloads;
        for (i, item) in items.iter().enumerate() {
            report(BatchEvent::Started(i));
            let launch = Launch {
                elevate: true,
                ..item.launch.clone()
            };
            match self.run(&launch) {
                Ok(code) => report(BatchEvent::Exited(i, code)),
                Err(Error::Declined) if i == 0 => return Err(Error::Declined),
                Err(e) => report(BatchEvent::Failed(i, e.to_string())),
            }
        }
        Ok(())
    }
}

/// An installer to run with an administrator's rights: the names the
/// elevated helper is told (package, version, the program it updates),
/// and how the App Center would run its own download.
#[derive(Debug, Clone, PartialEq)]
pub struct Elevated {
    pub entry: crate::batch::PlanEntry,
    pub launch: Launch,
}

impl Elevated {
    pub fn new(planned: &Planned, previous: Option<&InstalledApp>, launch: Launch) -> Elevated {
        Elevated {
            entry: crate::batch::PlanEntry {
                // A repository's program is named by its id and the
                // repository's short id ("Hello@0123456789abcdef"): the
                // helper looks for it there only.
                id: match &planned.repo {
                    Some(repo) => format!("{}@{}", planned.id, crate::repos::short_id(repo)),
                    None => planned.id.clone(),
                },
                version: planned.version.clone(),
                key: previous.map(|p| p.key.clone()),
                arch: planned.installer.architecture.clone(),
            },
            launch,
        }
    }
}

/// The installers to choose among when updating `app`: those that write
/// its key, else those of its kind (Windows Installer or not).
pub fn installers_for(manifest: &Manifest, app: Option<&InstalledApp>) -> Vec<Installer> {
    let Some(app) = app else {
        return manifest.installers.clone();
    };
    // A program winget installed as a portable one is updated by a
    // portable installer (its key is winget's own); any other is not.
    let manifest = Manifest {
        installers: manifest
            .installers
            .iter()
            .filter(|i| i.is_portable() == app.portable)
            .cloned()
            .collect(),
        ..manifest.clone()
    };
    if app.portable {
        return manifest.installers;
    }
    let manifest = &manifest;
    let same_key: Vec<Installer> = manifest
        .installers
        .iter()
        .filter(|i| {
            i.product_code
                .as_deref()
                .is_some_and(|c| c.eq_ignore_ascii_case(&app.key))
        })
        .cloned()
        .collect();
    if !same_key.is_empty() {
        return same_key;
    }
    let is_msi = |i: &Installer| {
        matches!(i.installer_type.as_str(), "msi" | "wix")
            || (i.installer_type == "zip"
                && matches!(i.nested_installer_type.as_deref(), Some("msi" | "wix")))
    };
    let same_kind: Vec<Installer> = manifest
        .installers
        .iter()
        .filter(|i| is_msi(i) == app.msi)
        .cloned()
        .collect();
    if same_kind.is_empty() {
        manifest.installers.clone()
    } else {
        same_kind
    }
}

/// What [`install`] did.
#[derive(Debug, Clone, PartialEq)]
pub struct Installed {
    pub id: String,
    /// The package version installed.
    pub version: String,
    /// The program's uninstall entry afterwards, if one was found.
    pub app: Option<InstalledApp>,
    /// The added repository it came from (`None`: the built-in catalogue).
    pub repo: Option<String>,
}

/// Progress of [`install`], for the front end to show.
#[derive(Debug, Clone, PartialEq)]
pub enum Step {
    Downloading {
        url: String,
    },
    Downloaded {
        done: u64,
        total: Option<u64>,
    },
    Running {
        launch: Launch,
    },
    /// A portable program's files are being replaced in its folder.
    Replacing {
        name: String,
    },
}

/// What [`plan`] chose to install.
#[derive(Debug, Clone, PartialEq)]
pub struct Planned {
    pub id: String,
    pub name: String,
    pub publisher: String,
    /// The repository it is from ([`Package::repo_id`]).
    pub repo: Option<String>,
    pub version: String,
    pub installer: Installer,
}

impl Planned {
    /// The name the installer gets when its URL gives none.
    pub fn fallback_name(&self) -> String {
        format!("{}-{}.exe", self.id, self.version)
    }

    /// How to run it once downloaded to `path` (for a zip, the installer
    /// unpacked from it).
    pub fn launch(&self, path: &Path, upgrade: bool) -> Result<Launch> {
        Launch::for_installer(&self.installer, path, upgrade)
    }

    /// Readies the download at `path` to run: a zip's installer is
    /// unpacked beside it. The launch, and the unpacked folder to delete
    /// after it ran.
    pub fn prepare(
        &self,
        path: &Path,
        upgrade: bool,
    ) -> Result<(Launch, Option<crate::nested::Unpacked>)> {
        // An installer made for a processor OTW here cannot run (an ARM64
        // one in an "x64" entry) is not started.
        let on = crate::select::native_arch();
        if !crate::nested::is_nested_installer(&self.installer) {
            crate::select::check_program(path, &on)?;
            return Ok((self.launch(path, upgrade)?, None));
        }
        let unpacked = crate::nested::unpack(&self.installer, path)?;
        let ready = crate::select::check_program(&unpacked.installer, &on)
            .and_then(|()| self.launch(&unpacked.installer, upgrade));
        match ready {
            Ok(launch) => Ok((launch, Some(unpacked))),
            Err(e) => {
                unpacked.remove();
                Err(e)
            }
        }
    }
}

/// Chooses the installer of `version` (or the newest) of `package` that
/// would update `previous` (or install it fresh): its manifest, the same
/// kind and architecture of installer, one that runs silently.
pub fn plan<F: Fetch>(
    src: &Source<F>,
    package: &Package,
    version: Option<&str>,
    previous: Option<&InstalledApp>,
    prefs: &Preferences,
) -> Result<Planned> {
    let (_, manifest) = src.manifest_of(package, version)?;
    let candidates = installers_for(&manifest, previous);
    let mut prefs = prefs.clone();
    if let Some(arch) = previous.and_then(|p| p.arch.clone()) {
        prefs.arch = arch;
    }
    let choice = select::choose(&candidates, &prefs)
        .map_err(|e| Error::NotFound(format!("{} {}: {e}", manifest.id, manifest.version)))?;
    let installer = choice.installer.clone();
    if installer.is_portable() {
        // Its files are put in place by the App Center itself, over the
        // version winget installed; a new one only from a repository in
        // OTW's format, which says which exe to link
        // ([`crate::portable_install`]).
        if previous.is_none() && package.repo.is_some() {
            return Ok(Planned {
                id: manifest.id,
                name: manifest.name,
                publisher: manifest.publisher,
                repo: package.repo_id().map(String::from),
                version: manifest.version,
                installer,
            });
        }
        if !previous.is_some_and(|p| p.portable) {
            return Err(Error::Unsupported(format!(
                "{} {}: a portable program is updated here, not installed",
                manifest.id, manifest.version
            )));
        }
        if let Some(p) = previous.filter(|p| p.scope == Scope::Machine) {
            return Err(Error::Unsupported(format!(
                "{}: a portable program installed for every user cannot be updated here yet",
                p.name
            )));
        }
        return Ok(Planned {
            id: manifest.id,
            name: manifest.name,
            publisher: manifest.publisher,
            repo: package.repo_id().map(String::from),
            version: manifest.version,
            installer,
        });
    }
    if crate::nested::is_nested_installer(&installer) {
        crate::nested::nested_path(&installer)?;
    }
    let launch_check = Launch::for_installer(&installer, Path::new("setup"), previous.is_some())?;
    if !launch_check.silent {
        return Err(Error::Unsupported(format!(
            "{} {}: the installer has no silent switch, so it cannot be installed unattended",
            manifest.id, manifest.version
        )));
    }
    Ok(Planned {
        id: manifest.id,
        name: manifest.name,
        publisher: manifest.publisher,
        repo: package.repo_id().map(String::from),
        version: manifest.version,
        installer,
    })
}

/// The program as the registry has it after its installer ran: under its
/// old key, the key the installer writes, or matched to `package` by name.
pub fn find_after(
    apps: &[InstalledApp],
    package: &Package,
    previous: Option<&InstalledApp>,
    installer: &Installer,
) -> Option<InstalledApp> {
    let keys: Vec<&str> = previous
        .map(|p| p.key.as_str())
        .into_iter()
        .chain(installer.product_code.as_deref())
        .collect();
    let found = apps
        .iter()
        .find(|a| keys.iter().any(|k| a.key.eq_ignore_ascii_case(k)))
        .cloned();
    if found.is_some() {
        return found;
    }
    // Matched as a package of the built-in catalogue would be (the
    // matcher leaves added repositories' programs out).
    let one = Index {
        packages: vec![Package {
            repo: None,
            ..package.clone()
        }],
    };
    let matcher = Matcher::new(&one);
    apps.iter()
        .find(|a| matcher.find(a, &State::default()).is_some())
        .cloned()
}

/// Whether running `launch` over `previous` needs an administrator's
/// rights: the manifest says so, or the program is installed for every
/// user (its files are in Program Files, its key in HKEY_LOCAL_MACHINE).
pub fn needs_admin(launch: &Launch, previous: Option<&InstalledApp>) -> bool {
    launch.elevate || previous.is_none_or(|p| p.scope == Scope::Machine)
}

/// Installs `version` (or the newest) of `package`, over `previous` when
/// updating it: downloads the installer into `dir`, checks it, runs it
/// silently, finds the program in the registry afterwards and records it.
#[allow(clippy::too_many_arguments)]
pub fn install<F: Fetch>(
    src: &Source<F>,
    system: &mut dyn System,
    state: &mut State,
    package: &Package,
    version: Option<&str>,
    previous: Option<&InstalledApp>,
    prefs: &Preferences,
    dir: &Path,
    step: &mut dyn FnMut(Step),
) -> Result<Installed> {
    let planned = plan(src, package, version, previous, prefs)?;
    std::fs::create_dir_all(dir)?;
    step(Step::Downloading {
        url: planned.installer.url.clone(),
    });
    let done = download::download(
        &src.fetch,
        &planned.installer,
        dir,
        &planned.fallback_name(),
        &mut |n, total| step(Step::Downloaded { done: n, total }),
    )?;
    if planned.installer.is_portable() {
        let result = match previous {
            Some(previous) => {
                step(Step::Replacing {
                    name: previous.name.clone(),
                });
                crate::portable::update(
                    system,
                    &mut crate::portable::RealFiles,
                    previous,
                    &crate::portable::NewVersion {
                        installer: &planned.installer,
                        download: &done.path,
                        sha256: &done.sha256,
                        version: &planned.version,
                    },
                )
            }
            None if package.repo.is_some() => crate::portable_install::Places::of_user().and_then(|places| {
                step(Step::Replacing {
                    name: planned.name.clone(),
                });
                crate::portable_install::install(
                    system,
                    &places,
                    &planned,
                    &done.path,
                    package.repo_id().unwrap_or(""),
                )
            }),
            None => Err(Error::Unsupported(
                "a portable program is updated here, not installed".into(),
            )),
        };
        let _ = std::fs::remove_file(&done.path);
        result?;
        return Ok(finish_install(system, state, package, previous, planned));
    }
    let (launch, unpacked) = match planned.prepare(&done.path, previous.is_some()) {
        Ok(ready) => ready,
        Err(e) => {
            let _ = std::fs::remove_file(&done.path);
            return Err(e);
        }
    };
    step(Step::Running {
        launch: launch.clone(),
    });
    // One that needs an administrator's rights (the manifest says so, the
    // program is installed for every user, or a new one will be) runs
    // from the elevated helper's own checked copy, not from the user's
    // download folder.
    let for_everyone = match previous {
        Some(p) => p.scope == Scope::Machine,
        None => planned.installer.scope.as_deref() == Some("machine"),
    };
    let code = if launch.elevate || for_everyone {
        let item = Elevated::new(&planned, previous, launch);
        let mut code = None;
        let outcome = system.run_elevated(std::slice::from_ref(&item), dir, &mut |e| match e {
            crate::batch::BatchEvent::Exited(0, c) => code = Some(Ok(c)),
            crate::batch::BatchEvent::Failed(0, why) => code = Some(Err(Error::Launch(why))),
            crate::batch::BatchEvent::Refused(0, why) => code = Some(Err(Error::Untrusted(why))),
            _ => {}
        });
        match (code, outcome) {
            (Some(c), _) => c,
            (None, Err(e)) => Err(e),
            (None, Ok(())) => Err(Error::Launch("the installer did not run".into())),
        }
    } else {
        system.run(&launch)
    };
    let _ = std::fs::remove_file(&done.path);
    if let Some(unpacked) = unpacked {
        unpacked.remove();
    }
    let code = code?;
    if !succeeded(&planned.installer, code) {
        return Err(Error::Installer {
            name: format!("{} {}", planned.id, planned.version),
            code,
        });
    }
    Ok(finish_install(system, state, package, previous, planned))
}

/// After the installer ran well: the program found in the registry, and
/// recorded.
fn finish_install(
    system: &dyn System,
    state: &mut State,
    package: &Package,
    previous: Option<&InstalledApp>,
    planned: Planned,
) -> Installed {
    let found = find_after(
        &system.installed_apps(),
        package,
        previous,
        &planned.installer,
    );
    if let Some(app) = &found {
        state.record_from(&planned.id, &planned.version, &app.key, package.repo_id());
    }
    Installed {
        id: planned.id,
        version: planned.version,
        app: found,
        repo: package.repo_id().map(String::from),
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::source::tests::{fake_source, temp_dir, FakeFetch, BASE};

    pub(crate) fn app(key: &str, name: &str, publisher: &str, version: &str) -> InstalledApp {
        InstalledApp {
            key: key.into(),
            name: name.into(),
            publisher: publisher.into(),
            version: version.into(),
            scope: Scope::Machine,
            arch: None,
            msi: false,
            uninstall: None,
            icon: None,
            location: None,
            portable: false,
        }
    }

    fn index() -> Index {
        let data = std::fs::read(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/fixtures/index.db"
        ))
        .unwrap();
        Index::from_sqlite(&data).unwrap()
    }

    fn text(s: &str) -> RegValue {
        RegValue::Text(s.into())
    }

    #[test]
    fn uninstall_keys_become_apps() {
        let values = vec![
            ("DisplayName".to_string(), text("Notepad++ (64-bit x64)")),
            ("DisplayVersion".to_string(), text("8.9.8")),
            ("Publisher".to_string(), text("Notepad++ Team")),
            (
                "UninstallString".to_string(),
                text("\"C:\\Program Files\\Notepad++\\uninstall.exe\""),
            ),
        ];
        let a = InstalledApp::from_values("Notepad++", &values, Scope::Machine, None).unwrap();
        assert_eq!(a.name, "Notepad++ (64-bit x64)");
        assert_eq!(a.version, "8.9.8");
        assert!(!a.msi);
        let msi = vec![
            ("DisplayName".to_string(), text("Thing")),
            ("WindowsInstaller".to_string(), RegValue::Dword(1)),
        ];
        assert!(
            InstalledApp::from_values("{X}", &msi, Scope::User, None)
                .unwrap()
                .msi
        );
        // Not listed: no name, system components, updates of others.
        assert!(InstalledApp::from_values("A", &[], Scope::Machine, None).is_none());
        let hidden = vec![
            ("DisplayName".to_string(), text("H")),
            ("SystemComponent".to_string(), RegValue::Dword(1)),
        ];
        assert!(InstalledApp::from_values("H", &hidden, Scope::Machine, None).is_none());
        let update = vec![
            ("DisplayName".to_string(), text("U")),
            ("ParentKeyName".to_string(), text("Office")),
        ];
        assert!(InstalledApp::from_values("U", &update, Scope::Machine, None).is_none());
    }

    #[test]
    fn display_icons_name_a_file_and_an_icon() {
        assert_eq!(
            icon_location("C:\\Program Files\\Notepad++\\notepad++.exe"),
            Some(("C:\\Program Files\\Notepad++\\notepad++.exe".into(), 0))
        );
        assert_eq!(
            icon_location("\"C:\\Program Files\\7-Zip\\7zFM.exe\",0"),
            Some(("C:\\Program Files\\7-Zip\\7zFM.exe".into(), 0))
        );
        assert_eq!(
            icon_location("C:\\Windows\\Installer\\{X}\\app.ico, -101"),
            Some(("C:\\Windows\\Installer\\{X}\\app.ico".into(), -101))
        );
        // A comma that is part of the name stays.
        assert_eq!(
            icon_location("C:\\a,b\\x.exe"),
            Some(("C:\\a,b\\x.exe".into(), 0))
        );
        assert_eq!(icon_location("  \"\" "), None);
        let values = vec![
            ("DisplayName".to_string(), text("Notepad++")),
            (
                "DisplayIcon".to_string(),
                text("C:\\Program Files\\Notepad++\\notepad++.exe"),
            ),
        ];
        let a = InstalledApp::from_values("Notepad++", &values, Scope::Machine, None).unwrap();
        assert_eq!(
            a.icon.unwrap().0,
            "C:\\Program Files\\Notepad++\\notepad++.exe"
        );
    }

    #[test]
    fn programs_for_every_user_need_an_administrator() {
        let mut l = Launch {
            program: "setup.exe".into(),
            args: "/S".into(),
            silent: true,
            elevate: false,
        };
        let mut a = app("K", "N", "P", "1");
        assert!(needs_admin(&l, Some(&a)), "machine scope");
        a.scope = Scope::User;
        assert!(!needs_admin(&l, Some(&a)));
        l.elevate = true;
        assert!(needs_admin(&l, Some(&a)), "the manifest asks for it");
        l.elevate = false;
        assert!(needs_admin(&l, None), "a fresh install may go anywhere");
    }

    #[test]
    fn matched_by_uninstall_key() {
        let idx = index();
        let m = Matcher::new(&idx);
        let state = State::default();
        // Notepad++'s NSIS installer writes the key "Notepad++".
        let (p, by) = m
            .find(
                &app(
                    "Notepad++",
                    "Notepad++ (64-bit x64)",
                    "Notepad++ Team",
                    "8.9.8",
                ),
                &state,
            )
            .unwrap();
        assert_eq!(
            (p.id.as_str(), by),
            ("Notepad++.Notepad++", MatchedBy::ProductCode)
        );
        // Keys compare without case; MSI product codes too.
        let (p, _) = m.find(&app("NOTEPAD++", "x", "y", "1"), &state).unwrap();
        assert_eq!(p.id, "Notepad++.Notepad++");
        let (p, by) = m
            .find(
                &app("{CDB13460-04DF-4708-A7FD-4CB4A0684605}", "x", "y", "1"),
                &state,
            )
            .unwrap();
        assert_eq!(
            (p.id.as_str(), by),
            ("Notepad++.Notepad++", MatchedBy::ProductCode)
        );
        // Firefox's key carries its version and locale.
        let (p, _) = m
            .find(
                &app(
                    "Mozilla Firefox 100.0.1 (x64 en-US)",
                    "Mozilla Firefox (x64 en-US)",
                    "Mozilla",
                    "100.0.1",
                ),
                &state,
            )
            .unwrap();
        assert_eq!(p.id, "Mozilla.Firefox");
    }

    #[test]
    fn matched_by_name_and_publisher() {
        let idx = index();
        let m = Matcher::new(&idx);
        let state = State::default();
        // A Firefox version whose key the index does not list.
        let firefox = app(
            "Mozilla Firefox 161.0 (x64 en-US)",
            "Mozilla Firefox (x64 en-US)",
            "Mozilla",
            "161.0",
        );
        let (p, by) = m.find(&firefox, &state).unwrap();
        assert_eq!(
            (p.id.as_str(), by),
            ("Mozilla.Firefox", MatchedBy::NameAndPublisher)
        );
        let next = app("NotepadNextKey", "NotepadNext", "NotepadNext", "0.14");
        assert_eq!(m.find(&next, &state).unwrap().0.id, "dail8859.NotepadNext");
        // The name alone is not enough.
        assert!(m
            .find(&app("K", "Mozilla Firefox", "Someone Else", "1"), &state)
            .is_none());
        assert!(m
            .find(&app("K", "Unknown Thing", "Mozilla", "1"), &state)
            .is_none());
    }

    #[test]
    fn what_the_app_center_recorded_wins() {
        let idx = index();
        let m = Matcher::new(&idx);
        let mut state = State::default();
        state.record("7zip.7zip", "26.06", "MyKey");
        let (p, by) = m.find(&app("mykey", "Whatever", "", "1"), &state).unwrap();
        assert_eq!((p.id.as_str(), by), ("7zip.7zip", MatchedBy::Recorded));
    }

    #[test]
    fn newer_versions_by_winget_rules() {
        let p = |latest: &str, arp: Option<&str>| Package {
            id: "A.B".into(),
            latest_version: latest.into(),
            arp_max_version: arp.map(Into::into),
            ..Default::default()
        };
        assert_eq!(
            newer_version(&p("8.9.9.1", None), "8.9.8").as_deref(),
            Some("8.9.9.1")
        );
        assert_eq!(newer_version(&p("8.9.9.1", None), "8.9.9.1"), None);
        assert_eq!(newer_version(&p("8.9.9.1", None), "8.9.10"), None);
        assert_eq!(
            newer_version(&p("1.10", None), "1.9").as_deref(),
            Some("1.10")
        );
        assert_eq!(
            newer_version(&p("1.0", None), "1.0-beta").as_deref(),
            Some("1.0")
        );
        // Unknown installed versions are not offered anything.
        assert_eq!(newer_version(&p("2", None), ""), None);
        // The registry's versions, where the package's differ.
        assert_eq!(
            newer_version(&p("2024.1", Some("24.1.0.7")), "24.1.0.7"),
            None
        );
        assert_eq!(
            newer_version(&p("2024.1", Some("24.1.0.7")), "23.9.0.1").as_deref(),
            Some("2024.1")
        );
    }

    #[test]
    fn updates_with_pins_and_skips() {
        let idx = index();
        let apps = vec![
            app(
                "Notepad++",
                "Notepad++ (64-bit x64)",
                "Notepad++ Team",
                "8.9.8",
            ),
            app(
                "Mozilla Firefox 100.0.1 (x64 en-US)",
                "Mozilla Firefox (x64 en-US)",
                "Mozilla",
                "100.0.1",
            ),
            app("Unknown", "Something", "Nobody", "1.0"),
            app("Current", "NotepadNext", "NotepadNext", "99"),
        ];
        let mut state = State::default();
        let ups = available_updates(&idx, &apps, &state);
        let ids: Vec<&str> = ups.iter().map(|u| u.id.as_str()).collect();
        assert_eq!(ids, ["Mozilla.Firefox", "Notepad++.Notepad++"]);
        let npp = &ups[1];
        assert_eq!(
            npp.available,
            idx.get("Notepad++.Notepad++").unwrap().latest_version
        );
        assert_eq!(npp.hold, None);
        state.pin("mozilla.firefox", true);
        state.skip("Notepad++.Notepad++", &npp.available);
        let ups = available_updates(&idx, &apps, &state);
        assert_eq!(ups[0].hold, Some(Hold::Pinned));
        assert_eq!(ups[1].hold, Some(Hold::Skipped));
        // A newer version than the skipped one is offered again.
        state.skip("Notepad++.Notepad++", "8.9.9");
        assert_eq!(available_updates(&idx, &apps, &state)[1].hold, None);
        // Listing shows every program, matched or not.
        let listed = list(&idx, &apps, &State::default());
        assert_eq!(listed.len(), 4);
        assert_eq!(listed[2].package, None);
        assert_eq!(
            listed[3].package.as_ref().unwrap().0,
            "dail8859.NotepadNext"
        );
        assert_eq!(listed[3].available, None);
    }

    #[test]
    fn state_round_trips() {
        let mut s = State::default();
        s.record("A.B", "1.0", "{KEY}");
        s.record("A.B", "1.1", "{key}");
        s.pin("C.D", true);
        s.skip("E.F", "2.0");
        let back = State::parse(&s.to_text());
        assert_eq!(back, s);
        assert_eq!(back.records.len(), 1, "one record per key");
        assert_eq!(back.records[0].version, "1.1");
        assert!(back.is_pinned("c.d"));
        assert_eq!(back.skipped("e.f"), Some("2.0"));
        // Installing the skipped version ends the skip.
        let mut s = back;
        s.record("E.F", "2.0", "EF");
        assert_eq!(s.skipped("E.F"), None);
        s.pin("C.D", false);
        assert!(!s.is_pinned("C.D"));
        // Unknown lines are ignored.
        assert_eq!(State::parse("future\tthing\n\n# c\n"), State::default());
        let dir = temp_dir("state");
        let path = dir.join("sub").join("state.tsv");
        assert_eq!(State::load(&path).unwrap(), State::default());
        s.save(&path).unwrap();
        assert_eq!(State::load(&path).unwrap(), s);
        std::fs::remove_dir_all(dir).unwrap();
    }

    fn inst(kind: &str) -> Installer {
        Installer {
            installer_type: kind.into(),
            url: "https://e.com/setup.exe".into(),
            ..Default::default()
        }
    }

    #[test]
    fn silent_command_lines() {
        let path = Path::new("C:\\dl\\setup.exe");
        let l = Launch::for_installer(&inst("nullsoft"), path, false).unwrap();
        assert_eq!(
            (l.program.as_str(), l.args.as_str(), l.silent, l.elevate),
            ("C:\\dl\\setup.exe", "/S", true, false)
        );
        let l = Launch::for_installer(&inst("inno"), path, false).unwrap();
        assert_eq!(l.args, "/SP- /VERYSILENT /SUPPRESSMSGBOXES /NORESTART");
        let l = Launch::for_installer(&inst("burn"), path, false).unwrap();
        assert_eq!(l.args, "/quiet /norestart");
        let l = Launch::for_installer(&inst("msi"), Path::new("C:\\dl\\x.msi"), false).unwrap();
        assert_eq!(
            (l.program.as_str(), l.args.as_str(), l.elevate),
            (
                "msiexec.exe",
                "/i \"C:\\dl\\x.msi\" /quiet /norestart",
                true
            )
        );
        // A plain exe is silent only if the manifest says how.
        assert!(
            !Launch::for_installer(&inst("exe"), path, false)
                .unwrap()
                .silent
        );
        let mut exe = inst("exe");
        exe.silent_switch = Some("--silent".into());
        exe.custom_switch = Some("--no-desktop-icon".into());
        exe.upgrade_switch = Some("--upgrade".into());
        exe.elevation = Some("elevationRequired".into());
        let l = Launch::for_installer(&exe, path, true).unwrap();
        assert_eq!(
            (l.args.as_str(), l.silent, l.elevate),
            ("--silent --no-desktop-icon --upgrade", true, true)
        );
        assert_eq!(
            Launch::for_installer(&exe, path, false).unwrap().args,
            "--silent --no-desktop-icon"
        );
        assert!(Launch::for_installer(&inst("msix"), path, false).is_err());
        assert!(Launch::for_installer(&inst("portable"), path, false).is_err());
        // A zip runs as the installer inside it does.
        let zip = |nested: &str| Installer {
            nested_installer_type: Some(nested.into()),
            ..inst("zip")
        };
        let unpacked = Path::new("C:\\dl\\setup.zip.unpacked\\setup.exe");
        let l = Launch::for_installer(&zip("inno"), unpacked, false).unwrap();
        assert_eq!(
            (l.program.as_str(), l.args.as_str()),
            (
                "C:\\dl\\setup.zip.unpacked\\setup.exe",
                "/SP- /VERYSILENT /SUPPRESSMSGBOXES /NORESTART"
            )
        );
        let l = Launch::for_installer(&zip("msi"), Path::new("C:\\u\\x.msi"), false).unwrap();
        assert_eq!(
            (l.program.as_str(), l.args.as_str(), l.elevate),
            ("msiexec.exe", "/i \"C:\\u\\x.msi\" /quiet /norestart", true)
        );
        assert_eq!(
            Launch::for_installer(&zip("nullsoft"), path, false)
                .unwrap()
                .args,
            "/S"
        );
        assert_eq!(
            Launch::for_installer(&zip("burn"), path, false)
                .unwrap()
                .args,
            "/quiet /norestart"
        );
        assert_eq!(
            Launch::for_installer(&zip("wix"), path, false)
                .unwrap()
                .program,
            "msiexec.exe"
        );
        assert!(
            !Launch::for_installer(&zip("exe"), path, false)
                .unwrap()
                .silent
        );
        assert!(Launch::for_installer(&zip("portable"), path, false).is_err());
        let err = Launch::for_installer(&zip("msix"), path, false).unwrap_err();
        assert!(err.to_string().contains("zip/msix"), "{err}");
        assert!(succeeded(&zip("msi"), 3010) && !succeeded(&zip("inno"), 3010));
    }

    /// NotepadNext's installer (NSIS with NsisMultiUser) refuses `/S` alone
    /// with exit code 666660 ("invalid command-line parameters": silent
    /// mode needs `/allusers` or `/currentuser`), on Windows as on OTW
    /// (#578). winget's manifest names the switch per scope as `Custom`,
    /// and the App Center passes it after `/S`: the per-user installer, the
    /// first one listed, is the one chosen.
    #[test]
    fn notepadnext_gets_its_install_mode_switch_with_s() {
        const MANIFEST: &str = "PackageIdentifier: dail8859.NotepadNext\nPackageVersion: '0.14'\nInstallerLocale: en-US\nInstallerType: nullsoft\nUpgradeBehavior: install\nProductCode: NotepadNext\nInstallers:\n- Architecture: x86\n  Scope: user\n  InstallerUrl: https://github.com/dail8859/NotepadNext/releases/download/v0.14/NotepadNext-v0.14-Installer.exe\n  InstallerSha256: BD344D08C8CF0F6B6FC1D393B8D28E9F087DF67D6E41527F5C9FB1719773E212\n  InstallerSwitches:\n    Custom: /CURRENTUSER\n- Architecture: x86\n  Scope: machine\n  InstallerUrl: https://github.com/dail8859/NotepadNext/releases/download/v0.14/NotepadNext-v0.14-Installer.exe\n  InstallerSha256: BD344D08C8CF0F6B6FC1D393B8D28E9F087DF67D6E41527F5C9FB1719773E212\n  InstallerSwitches:\n    Custom: /ALLUSERS\nManifestType: installer\nManifestVersion: 1.12.0\n";
        let manifest = crate::manifest::parse_manifest(MANIFEST).unwrap();
        let path = Path::new("C:\\dl\\NotepadNext-v0.14-Installer.exe");
        let chosen =
            crate::select::choose(&manifest.installers, &crate::select::x64_prefs())
                .unwrap();
        let l = Launch::for_installer(chosen.installer, path, false).unwrap();
        assert_eq!(
            (l.args.as_str(), l.silent, l.elevate),
            ("/S /CURRENTUSER", true, false)
        );
        let machine = manifest
            .installers
            .iter()
            .find(|i| i.scope.as_deref() == Some("machine"))
            .unwrap();
        assert_eq!(
            Launch::for_installer(machine, path, false).unwrap().args,
            "/S /ALLUSERS"
        );
    }

    #[test]
    fn exit_codes() {
        assert!(succeeded(&inst("nullsoft"), 0));
        assert!(!succeeded(&inst("nullsoft"), 1));
        assert!(succeeded(&inst("msi"), 3010));
        assert!(!succeeded(&inst("nullsoft"), 3010));
    }

    #[test]
    fn the_same_kind_of_installer_updates() {
        let text = std::fs::read_to_string(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/fixtures/notepadpp-8.9.9.1.yaml"
        ))
        .unwrap();
        let m = crate::manifest::parse_manifest(&text).unwrap();
        // The NSIS installers write "Notepad++".
        let list = installers_for(&m, Some(&app("Notepad++", "n", "p", "1")));
        assert!(list.len() == 3 && list.iter().all(|i| i.installer_type == "nullsoft"));
        // An MSI product: the MSI.
        let mut msi = app("{SOME-OTHER-CODE}", "n", "p", "1");
        msi.msi = true;
        let list = installers_for(&m, Some(&msi));
        assert!(list.iter().all(|i| i.installer_type == "wix"), "{list:?}");
        // Nothing installed: every installer.
        assert_eq!(installers_for(&m, None).len(), m.installers.len());
    }

    /// A machine whose registry the "installer" changes.
    pub(crate) struct FakeSystem {
        pub(crate) apps: Vec<InstalledApp>,
        pub(crate) ran: Vec<Launch>,
        pub(crate) code: u32,
        pub(crate) becomes: Option<InstalledApp>,
    }

    impl System for FakeSystem {
        fn installed_apps(&self) -> Vec<InstalledApp> {
            self.apps.clone()
        }
        fn run(&mut self, launch: &Launch) -> Result<u32> {
            assert!(
                Path::new(&launch.program).is_file(),
                "the installer is there while it runs"
            );
            self.ran.push(launch.clone());
            if let Some(app) = self.becomes.take() {
                self.apps.retain(|a| !a.key.eq_ignore_ascii_case(&app.key));
                self.apps.push(app);
            }
            Ok(self.code)
        }
    }

    /// An MSZIP buffer (one block) of `data`, as the CDN serves version
    /// lists.
    pub(crate) fn mszip(data: &[u8]) -> Vec<u8> {
        let mut out = vec![0x0a, 0x51, 0xe5, 0xc0, 0x18, 0, 0, 2];
        out.extend_from_slice(&(data.len() as u64).to_le_bytes());
        out.extend_from_slice(&(data.len() as u64).to_le_bytes());
        let mut block = b"CK".to_vec();
        block.extend(miniz_oxide::deflate::compress_to_vec(data, 6));
        out.extend_from_slice(&(block.len() as u32).to_le_bytes());
        out.extend(block);
        out
    }

    /// The fake source with a Notepad++ whose newest version's NSIS
    /// installer is `installer`.
    pub(crate) fn npp_source(
        cache: &Path,
        installer: &[u8],
    ) -> (crate::source::Source<FakeFetch>, Package) {
        let mut src = fake_source(cache);
        let package = Package {
            id: "Notepad++.Notepad++".into(),
            name: "Notepad++".into(),
            latest_version: "8.9.9.1".into(),
            hash: "0123456789".into(),
            ..Default::default()
        };
        let versions = "sV: 1.0\nvD:\n- v: 8.9.9.1\n  rP: manifests/n/npp/8.9.9.1\n- v: 8.9.8\n  rP: manifests/n/npp/8.9.8\n";
        src.fetch.files.insert(
            format!("{BASE}/packages/Notepad++.Notepad++/01234567/versionData.mszyml"),
            mszip(versions.as_bytes()),
        );
        let sha = crate::hash::sha256_hex(installer);
        let manifest = format!(
            "PackageIdentifier: Notepad++.Notepad++\nPackageVersion: 8.9.9.1\nPackageName: Notepad++\nPublisher: Notepad++ Team\nInstallers:\n\
- Architecture: x64\n  InstallerType: wix\n  InstallerUrl: https://dl.test/npp.msi\n  InstallerSha256: {sha}\n  ProductCode: '{{A23B}}'\n\
- Architecture: x64\n  InstallerType: nullsoft\n  InstallerUrl: https://dl.test/npp.x64.exe\n  InstallerSha256: {sha}\n  ProductCode: Notepad++\n  Scope: machine\n\
- Architecture: x86\n  InstallerType: nullsoft\n  InstallerUrl: https://dl.test/npp.exe\n  InstallerSha256: {sha}\n  ProductCode: Notepad++\n  Scope: machine\n"
        );
        src.fetch.files.insert(
            format!("{BASE}/manifests/n/npp/8.9.9.1"),
            manifest.into_bytes(),
        );
        for url in [
            "https://dl.test/npp.msi",
            "https://dl.test/npp.x64.exe",
            "https://dl.test/npp.exe",
        ] {
            src.fetch.files.insert(url.into(), installer.to_vec());
        }
        (src, package)
    }

    #[test]
    fn updating_runs_the_same_installer_silently_and_records_it() {
        let dir = temp_dir("upgrade");
        let (src, package) = npp_source(&dir.join("cache"), b"MZ new notepad++");
        let old = app(
            "Notepad++",
            "Notepad++ (64-bit x64)",
            "Notepad++ Team",
            "8.9.8",
        );
        let mut system = FakeSystem {
            apps: vec![old.clone()],
            ran: Vec::new(),
            code: 0,
            becomes: Some(app(
                "Notepad++",
                "Notepad++ (64-bit x64)",
                "Notepad++ Team",
                "8.9.9.1",
            )),
        };
        let mut state = State::default();
        let mut steps = Vec::new();
        let done = install(
            &src,
            &mut system,
            &mut state,
            &package,
            None,
            Some(&old),
            &crate::select::x64_prefs(),
            &dir.join("dl"),
            &mut |s| steps.push(s),
        )
        .unwrap();
        assert_eq!(done.version, "8.9.9.1");
        assert_eq!(done.app.as_ref().unwrap().version, "8.9.9.1");
        // The x64 NSIS installer (the kind that wrote the key), with /S.
        assert_eq!(system.ran.len(), 1);
        assert!(
            system.ran[0].program.ends_with("npp.x64.exe"),
            "{:?}",
            system.ran[0]
        );
        assert_eq!(system.ran[0].args, "/S");
        // A program for every user: run by way of the elevated helper.
        assert!(system.ran[0].elevate);
        assert!(
            matches!(steps[0], Step::Downloading { ref url } if url == "https://dl.test/npp.x64.exe")
        );
        // Recorded, and the installer deleted.
        assert_eq!(
            state.records,
            [Record {
                id: "Notepad++.Notepad++".into(),
                version: "8.9.9.1".into(),
                key: "Notepad++".into(),
                repo: String::new(),
            }]
        );
        assert!(!dir.join("dl").join("npp.x64.exe").exists());

        // A 32-bit installation gets the x86 installer.
        let mut old32 = old.clone();
        old32.arch = Some(Arch::X86);
        system.becomes = Some(old32.clone());
        install(
            &src,
            &mut system,
            &mut state,
            &package,
            None,
            Some(&old32),
            &crate::select::x64_prefs(),
            &dir.join("dl"),
            &mut |_| {},
        )
        .unwrap();
        assert!(
            system.ran[1].program.ends_with("npp.exe"),
            "{:?}",
            system.ran[1]
        );
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_failed_installer_is_an_error() {
        let dir = temp_dir("upgrade-fail");
        let (src, package) = npp_source(&dir.join("cache"), b"MZ");
        let old = app("Notepad++", "Notepad++", "Notepad++ Team", "8.9.8");
        let mut system = FakeSystem {
            apps: vec![old.clone()],
            ran: Vec::new(),
            code: 2,
            becomes: None,
        };
        let mut state = State::default();
        let err = install(
            &src,
            &mut system,
            &mut state,
            &package,
            None,
            Some(&old),
            &crate::select::x64_prefs(),
            &dir.join("dl"),
            &mut |_| {},
        )
        .unwrap_err()
        .to_string();
        assert!(err.contains("exit code 2"), "{err}");
        assert!(state.records.is_empty());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_program_for_the_user_alone_is_updated_without_the_helper() {
        let dir = temp_dir("install-user");
        let (src, package) = npp_source(&dir.join("cache"), b"MZ npp");
        let mut mine = app("Notepad++", "Notepad++", "Notepad++ Team", "8.9.8");
        mine.scope = Scope::User;
        let mut system = FakeSystem {
            apps: vec![mine.clone()],
            ran: Vec::new(),
            code: 0,
            becomes: None,
        };
        install(
            &src,
            &mut system,
            &mut State::default(),
            &package,
            None,
            Some(&mine),
            &crate::select::x64_prefs(),
            &dir.join("dl"),
            &mut |_| {},
        )
        .unwrap();
        assert_eq!(system.ran.len(), 1);
        assert!(!system.ran[0].elevate, "{:?}", system.ran[0]);
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// Adds package `id` `version` to the fake source: its manifest's
    /// `Installers` list as given, and the files its URLs serve.
    pub(crate) fn add_package(
        src: &mut crate::source::Source<FakeFetch>,
        id: &str,
        version: &str,
        installers: &str,
        files: &[(&str, Vec<u8>)],
    ) -> Package {
        let package = Package {
            id: id.into(),
            name: id.into(),
            latest_version: version.into(),
            hash: "fedcba9876".into(),
            ..Default::default()
        };
        src.fetch.files.insert(
            format!("{BASE}/packages/{id}/fedcba98/versionData.mszyml"),
            mszip(
                format!("sV: 1.0\nvD:\n- v: {version}\n  rP: manifests/p/{id}/{version}\n")
                    .as_bytes(),
            ),
        );
        src.fetch.files.insert(
            format!("{BASE}/manifests/p/{id}/{version}"),
            format!("PackageIdentifier: {id}\nPackageVersion: '{version}'\nPackageName: {id}\nPublisher: P\nInstallers:\n{installers}").into_bytes(),
        );
        for (url, data) in files {
            src.fetch.files.insert(url.to_string(), data.clone());
        }
        package
    }

    #[test]
    fn a_zip_with_an_installer_inside_runs_it_unpacked_and_cleans_up() {
        let dir = temp_dir("install-nested");
        let mut src = fake_source(&dir.join("cache"));
        let zip = crate::zip::build(&[
            ("Tool Setup/setup.exe", b"MZ tool setup 2.0"),
            ("Tool Setup/tool.cab", b"cab"),
        ]);
        let sha = crate::hash::sha256_hex(&zip);
        let package = add_package(
            &mut src,
            "Example.Tool",
            "2.0",
            &format!("- Architecture: x64\n  InstallerType: zip\n  NestedInstallerType: inno\n  NestedInstallerFiles:\n  - RelativeFilePath: Tool Setup\\setup.exe\n  InstallerUrl: https://dl.test/tool.zip\n  InstallerSha256: {sha}\n  ProductCode: Tool_is1\n  Scope: user\n"),
            &[("https://dl.test/tool.zip", zip)],
        );
        let mut old = app("Tool_is1", "Tool", "Example", "1.0");
        old.scope = Scope::User;
        let mut system = FakeSystem {
            apps: vec![old.clone()],
            ran: Vec::new(),
            code: 0,
            becomes: Some(InstalledApp {
                version: "2.0".into(),
                ..old.clone()
            }),
        };
        let mut state = State::default();
        let done = install(
            &src,
            &mut system,
            &mut state,
            &package,
            None,
            Some(&old),
            &crate::select::x64_prefs(),
            &dir.join("dl"),
            &mut |_| {},
        )
        .unwrap();
        assert_eq!(done.app.unwrap().version, "2.0");
        // The installer inside, run as Inno Setup runs, from its folder
        // beside the download (FakeSystem saw it there).
        let ran = &system.ran[0];
        assert!(
            Path::new(&ran.program).ends_with(
                Path::new("tool.zip.unpacked")
                    .join("Tool Setup")
                    .join("setup.exe")
            ),
            "{ran:?}"
        );
        assert_eq!(ran.args, "/SP- /VERYSILENT /SUPPRESSMSGBOXES /NORESTART");
        assert!(!ran.elevate);
        // Afterwards neither the zip nor what was unpacked is left.
        assert_eq!(std::fs::read_dir(dir.join("dl")).unwrap().count(), 0);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_zip_without_its_installer_runs_nothing() {
        let dir = temp_dir("install-nested-bad");
        let mut src = fake_source(&dir.join("cache"));
        let zip = crate::zip::build(&[("readme.txt", b"no installer here")]);
        let sha = crate::hash::sha256_hex(&zip);
        let package = add_package(
            &mut src,
            "Example.Tool",
            "2.0",
            &format!("- Architecture: x64\n  InstallerType: zip\n  NestedInstallerType: exe\n  NestedInstallerFiles:\n  - RelativeFilePath: setup.exe\n  InstallerSwitches:\n    Silent: /q\n  InstallerUrl: https://dl.test/tool.zip\n  InstallerSha256: {sha}\n  Scope: user\n"),
            &[("https://dl.test/tool.zip", zip)],
        );
        let mut old = app("Tool", "Tool", "Example", "1.0");
        old.scope = Scope::User;
        let mut system = FakeSystem {
            apps: vec![old.clone()],
            ran: Vec::new(),
            code: 0,
            becomes: None,
        };
        let err = install(
            &src,
            &mut system,
            &mut State::default(),
            &package,
            None,
            Some(&old),
            &crate::select::x64_prefs(),
            &dir.join("dl"),
            &mut |_| {},
        )
        .unwrap_err();
        assert!(err.to_string().contains("setup.exe"), "{err}");
        assert!(system.ran.is_empty());
        assert_eq!(std::fs::read_dir(dir.join("dl")).unwrap().count(), 0);
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// jq as the winget community repository has it: a portable exe, and
    /// (for this test) an NSIS installer of the same package too.
    fn jq_package(
        src: &mut crate::source::Source<FakeFetch>,
        exe: &[u8],
        served: &[u8],
    ) -> Package {
        let sha = crate::hash::sha256_hex(exe);
        add_package(
            src,
            "jqlang.jq",
            "1.8.2",
            &format!("- Architecture: x64\n  InstallerType: nullsoft\n  InstallerUrl: https://dl.test/jq-setup.exe\n  InstallerSha256: {sha}\n  Scope: user\n\
- Architecture: x64\n  InstallerType: portable\n  Commands:\n  - jq\n  InstallerUrl: https://dl.test/jq-windows-amd64.exe\n  InstallerSha256: {sha}\n"),
            &[
                ("https://dl.test/jq-windows-amd64.exe", served.to_vec()),
                ("https://dl.test/jq-setup.exe", served.to_vec()),
            ],
        )
    }

    #[test]
    fn a_portable_program_is_updated_by_replacing_its_files() {
        let dir = temp_dir("install-portable");
        let mut src = fake_source(&dir.join("cache"));
        let package = jq_package(&mut src, b"MZ jq 1.8.2", b"MZ jq 1.8.2");
        let (mut m, location, _) = crate::portable::tests::jq_machine(&dir, b"MZ jq 1.8.1");
        let jq = m.apps[0].clone();
        let mut state = State::default();
        let mut steps = Vec::new();
        let done = install(
            &src,
            &mut m,
            &mut state,
            &package,
            None,
            Some(&jq),
            &crate::select::x64_prefs(),
            &dir.join("dl"),
            &mut |s| steps.push(s),
        )
        .unwrap();
        assert_eq!(
            std::fs::read(location.join("jq.exe")).unwrap(),
            b"MZ jq 1.8.2"
        );
        assert_eq!(done.app.unwrap().version, "1.8.2");
        assert_eq!(state.records[0].key, jq.key);
        assert!(
            steps.contains(&Step::Replacing { name: "jq".into() }),
            "{steps:?}"
        );
        assert_eq!(std::fs::read_dir(dir.join("dl")).unwrap().count(), 0);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_portable_download_that_fails_its_hash_changes_nothing() {
        let dir = temp_dir("install-portable-hash");
        let mut src = fake_source(&dir.join("cache"));
        let package = jq_package(&mut src, b"MZ jq 1.8.2", b"MZ something else");
        let (mut m, location, _) = crate::portable::tests::jq_machine(&dir, b"MZ jq 1.8.1");
        let jq = m.apps[0].clone();
        let err = install(
            &src,
            &mut m,
            &mut State::default(),
            &package,
            None,
            Some(&jq),
            &crate::select::x64_prefs(),
            &dir.join("dl"),
            &mut |_| {},
        )
        .unwrap_err();
        assert!(matches!(err, Error::HashMismatch { .. }), "{err}");
        assert_eq!(
            std::fs::read(location.join("jq.exe")).unwrap(),
            b"MZ jq 1.8.1"
        );
        assert_eq!(m.installed_apps()[0].version, "1.8.1");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn portable_programs_get_portable_installers_and_others_do_not() {
        let mut src = fake_source(&temp_dir("portable-choice").join("cache"));
        let _ = jq_package(&mut src, b"MZ", b"MZ");
        let versions = src.versions(&Package {
            id: "jqlang.jq".into(),
            hash: "fedcba9876".into(),
            ..Default::default()
        });
        let m = src.manifest(&versions.unwrap()[0]).unwrap();
        let mut portable = app(
            "jqlang.jq_Microsoft.Winget.Source_8wekyb3d8bbwe",
            "jq",
            "jqlang",
            "1.8.1",
        );
        portable.portable = true;
        let list = installers_for(&m, Some(&portable));
        assert!(
            list.len() == 1 && list[0].installer_type == "portable",
            "{list:?}"
        );
        let list = installers_for(&m, Some(&app("jq", "jq", "jqlang", "1.8.1")));
        assert!(
            list.len() == 1 && list[0].installer_type == "nullsoft",
            "{list:?}"
        );
        assert_eq!(installers_for(&m, None).len(), 2);
    }

    #[test]
    fn a_fresh_install_is_found_by_its_key() {
        let dir = temp_dir("install");
        let (src, package) = npp_source(&dir.join("cache"), b"MZ npp");
        let mut system = FakeSystem {
            apps: Vec::new(),
            ran: Vec::new(),
            code: 0,
            becomes: Some(app(
                "Notepad++",
                "Notepad++ (64-bit x64)",
                "Notepad++ Team",
                "8.9.8",
            )),
        };
        let mut state = State::default();
        let done = install(
            &src,
            &mut system,
            &mut state,
            &package,
            None,
            None,
            &crate::select::x64_prefs(),
            &dir.join("dl"),
            &mut |_| {},
        )
        .unwrap();
        assert_eq!(done.app.unwrap().key, "Notepad++");
        assert_eq!(state.records[0].key, "Notepad++");
        // A version that does not exist.
        let err = install(
            &src,
            &mut system,
            &mut state,
            &package,
            Some("1.0"),
            None,
            &crate::select::x64_prefs(),
            &dir.join("dl"),
            &mut |_| {},
        );
        assert!(err.is_err());
        std::fs::remove_dir_all(dir).unwrap();
    }
}

/// Programs of repositories (#1803): updates from the one a program came
/// from, installers checked against the signed index.
#[cfg(test)]
#[path = "upgrade_repo_tests.rs"]
mod repo_tests;
