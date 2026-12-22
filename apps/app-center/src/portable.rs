//! Updating a portable program that winget installed (`InstallerType:
//! portable`, or `zip` with `NestedInstallerType: portable`): no installer
//! runs; the new version's files are put where the old ones are.
//!
//! What winget leaves for one (winget 1.11 on Windows Server 2025,
//! measured for #575 with `scripts/windows-oracle/ac575-winget.ps1`):
//!
//! - The files in a folder of the package's own,
//!   `%LOCALAPPDATA%\Microsoft\WinGet\Packages\<PackageIdentifier>_<SourceIdentifier>`
//!   (`jqlang.jq_Microsoft.Winget.Source_8wekyb3d8bbwe`): a single exe
//!   under the name of its command (`jq.exe`, downloaded as
//!   `jq-windows-amd64.exe`); a zip unpacked whole, its own folders kept
//!   (`ripgrep-15.2.0-x86_64-pc-windows-msvc\rg.exe`), with a hidden
//!   `<folder name>.db` beside them, winget's list of the files.
//! - An uninstall key of that folder's name under the user's
//!   `...\CurrentVersion\Uninstall`: `WinGetInstallerType` = `portable`,
//!   `WinGetPackageIdentifier`, `WinGetSourceIdentifier`, `DisplayName`,
//!   `DisplayVersion`, `Publisher`, `InstallDate`, `InstallLocation` (the
//!   folder), `InstallDirectoryCreated` = 1, `UninstallString` = `winget
//!   uninstall --product-code <key>`; for a single exe also
//!   `TargetFullPath` (the exe), `SymlinkFullPath` (its link) and `SHA256`
//!   (the exe's, lower case).
//! - A symbolic link per command in `%LOCALAPPDATA%\Microsoft\WinGet\Links`
//!   (`jq.exe`, `rg.exe` for `PortableCommandAlias: rg`) to the exe in the
//!   package folder; that folder is on the user's PATH.
//!
//! `winget upgrade` replaces the exe in place (same name, the link
//! unchanged) or unpacks the new archive and deletes the old version's
//! folder (`ripgrep-15.2.0-...` goes, the link is pointed into
//! `ripgrep-16.0.0-...`), and sets `DisplayVersion` (and `SHA256`). While
//! the old version runs it fails ("Access is denied" deleting the exe)
//! and leaves everything as it was.
//!
//! The App Center does the same, all or nothing ([`update`]): the new
//! files are first put in a folder beside the package's (a download or an
//! archive that fails stops there, the program untouched); a file of the
//! old version that is in use stops it before anything moves; then each
//! old file is moved aside and the new one moved in, the old version's
//! folder moved aside, the links pointed at the new exes and the uninstall
//! entry changed, and any failure on the way moves everything back. Only
//! when all of that worked are the old files deleted. Files that are not
//! the new version's (winget's `.db`, settings the program wrote beside
//! itself) stay where they are; winget's `.db` still lists the old
//! version's files, so `winget uninstall` of an updated zip asks for
//! `--force` (measured: "it has been modified").

use crate::error::{Error, Result};
use crate::manifest::{Arch, Installer};
use crate::upgrade::{InstalledApp, RegValue, Scope, System};
use crate::zip::{safe_relative, Archive};
use std::io;
use std::path::{Path, PathBuf};

/// The file operations an update makes, so that a test can make one fail.
/// The defaults are the real ones.
pub trait Files {
    fn rename(&mut self, from: &Path, to: &Path) -> io::Result<()> {
        std::fs::rename(from, to)
    }

    /// Fails when `path` is in use so that it could not be replaced: a
    /// running program's exe cannot be opened for writing (Windows lets
    /// it be renamed, but not deleted).
    fn check_free(&mut self, path: &Path) -> io::Result<()> {
        if std::fs::metadata(path)?.permissions().readonly() {
            return Ok(());
        }
        std::fs::OpenOptions::new().write(true).open(path).map(drop)
    }

    /// Where a link points, if `link` is one.
    fn read_link(&self, link: &Path) -> Option<PathBuf> {
        std::fs::read_link(link).ok()
    }

    /// Points the link `link` at `target` instead.
    fn relink(&mut self, link: &Path, target: &Path) -> io::Result<()> {
        std::fs::remove_file(link)?;
        #[cfg(windows)]
        let made = std::os::windows::fs::symlink_file(target, link);
        #[cfg(unix)]
        let made = std::os::unix::fs::symlink(target, link);
        #[cfg(not(any(windows, unix)))]
        let made: io::Result<()> = Err(io::ErrorKind::Unsupported.into());
        made
    }
}

/// The file system as it is.
pub struct RealFiles;

impl Files for RealFiles {}

/// What a portable program's uninstall entry says of its files.
#[derive(Debug, Clone, PartialEq)]
pub struct Entry {
    /// `InstallLocation`: the package's folder.
    pub location: PathBuf,
    /// `TargetFullPath`: a single exe's path.
    pub target: Option<PathBuf>,
    /// `SymlinkFullPath`: a single exe's link.
    pub link: Option<PathBuf>,
    /// The entry has a `SHA256` (of the single exe) to keep up to date.
    pub has_sha256: bool,
}

fn text(values: &[(String, RegValue)], name: &str) -> Option<String> {
    values
        .iter()
        .find(|(n, _)| n.eq_ignore_ascii_case(name))
        .and_then(|(_, v)| match v {
            RegValue::Text(t) => Some(t.trim_end_matches('\0').trim().to_string()),
            RegValue::Dword(_) => None,
        })
        .filter(|t| !t.is_empty())
}

impl Entry {
    /// Reads `app`'s uninstall key values; `InstallLocation` falls back on
    /// the one listed with the program.
    pub fn from_values(app: &InstalledApp, values: &[(String, RegValue)]) -> Result<Entry> {
        let location = text(values, "InstallLocation")
            .or_else(|| app.location.clone())
            .map(|l| PathBuf::from(l.trim_matches('"').trim_end_matches(['\\', '/'])))
            .filter(|l| !l.as_os_str().is_empty())
            .ok_or_else(|| {
                Error::NotFound(format!(
                    "the uninstall entry of {} does not say where its files are",
                    app.name
                ))
            })?;
        Ok(Entry {
            location,
            target: text(values, "TargetFullPath").map(PathBuf::from),
            link: text(values, "SymlinkFullPath").map(PathBuf::from),
            has_sha256: text(values, "SHA256").is_some(),
        })
    }

    /// The folder of winget's links: the single exe's link's, else
    /// `Links` beside winget's `Packages` folder.
    pub fn links_dir(&self) -> Option<PathBuf> {
        match &self.link {
            Some(link) => link.parent().map(Path::to_path_buf),
            None => self.location.parent()?.parent().map(|w| w.join("Links")),
        }
    }
}

/// `path` relative to `dir` (letters compared without case, as Windows
/// does), if it is inside it.
fn relative_to(dir: &Path, path: &Path) -> Option<PathBuf> {
    let lower = |p: &Path| -> Vec<String> {
        p.components()
            .map(|c| c.as_os_str().to_string_lossy().to_lowercase())
            .collect()
    };
    let (d, p) = (lower(dir), lower(path));
    if p.len() <= d.len() || p[..d.len()] != d[..] {
        return None;
    }
    Some(path.components().skip(d.len()).collect())
}

/// A file name for a single exe that has no `TargetFullPath`: its first
/// command, else the download's name.
fn exe_name(installer: &Installer, download: &Path) -> String {
    match installer.commands.first() {
        Some(c) if c.to_ascii_lowercase().ends_with(".exe") => c.clone(),
        Some(c) => format!("{c}.exe"),
        None => download
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| "program.exe".into()),
    }
}

/// Every file under `dir`, relative to it.
fn files_under(dir: &Path) -> io::Result<Vec<PathBuf>> {
    let mut out = Vec::new();
    let mut stack = vec![PathBuf::new()];
    while let Some(rel) = stack.pop() {
        for entry in std::fs::read_dir(dir.join(&rel))? {
            let entry = entry?;
            let path = rel.join(entry.file_name());
            if entry.file_type()?.is_dir() {
                stack.push(path);
            } else {
                out.push(path);
            }
        }
    }
    out.sort();
    Ok(out)
}

/// The new version, ready beside the old one.
struct Staged {
    /// Where the new files are.
    dir: PathBuf,
    files: Vec<PathBuf>,
    /// Each link to point at a new exe: the link, its new target.
    links: Vec<(PathBuf, PathBuf)>,
    /// Folders of the package folder that hold the old version alone (the
    /// archive's top folder, named after the version), to move aside.
    retire: Vec<PathBuf>,
}

/// Puts the new version's files into `dir`: the exe under the old one's
/// name, or the archive unpacked.
fn stage(
    files: &dyn Files,
    installer: &Installer,
    entry: &Entry,
    download: &Path,
    dir: &Path,
    on: &Arch,
) -> Result<Staged> {
    let _ = std::fs::remove_dir_all(dir);
    if installer.installer_type != "zip" {
        // An exe made for a processor OTW here cannot run is not put in place.
        crate::select::check_program(download, on)?;
    }
    std::fs::create_dir_all(dir)?;
    if installer.installer_type != "zip" {
        let name = match &entry.target {
            Some(target) => relative_to(&entry.location, target).ok_or_else(|| {
                Error::format(format!(
                    "{} is not in the program's folder {}",
                    target.display(),
                    entry.location.display()
                ))
            })?,
            None => PathBuf::from(exe_name(installer, download)),
        };
        if let Some(parent) = dir.join(&name).parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::copy(download, dir.join(&name))?;
        // The exe keeps its path, so its link stays as it is.
        return Ok(Staged {
            dir: dir.to_path_buf(),
            files: vec![name],
            links: Vec::new(),
            retire: Vec::new(),
        });
    }
    let data = std::fs::read(download)?;
    let unpacked = Archive::open(&data)?.extract_to(dir)?;
    let links_dir = entry.links_dir();
    let mut links = Vec::new();
    let mut retire: Vec<PathBuf> = Vec::new();
    let top_level = |p: &Path| p.components().next().map(|c| PathBuf::from(c.as_os_str()));
    let new_tops: Vec<PathBuf> = unpacked.iter().filter_map(|p| top_level(p)).collect();
    for nested in &installer.nested_files {
        let parts = safe_relative(&nested.relative_path).ok_or_else(|| {
            Error::format(format!("{:?} is outside its archive", nested.relative_path))
        })?;
        let rel: PathBuf = parts.iter().collect();
        if !dir.join(&rel).is_file() {
            return Err(Error::format(format!(
                "{} is not in the archive {}",
                nested.relative_path, installer.url
            )));
        }
        // The same for each program the manifest names; the staging folder
        // is removed by the caller, so nothing stays.
        crate::select::check_program(&dir.join(&rel), on)?;
        let Some(links_dir) = &links_dir else {
            continue;
        };
        let stem = rel.file_stem().map(|s| s.to_string_lossy().into_owned());
        let Some(name) = nested.alias.clone().or(stem) else {
            continue;
        };
        let link = links_dir.join(format!("{name}.exe"));
        let new_target = entry.location.join(&rel);
        let Some(old_target) = files.read_link(&link) else {
            continue;
        };
        if old_target == new_target {
            continue;
        }
        // The old exe's folder (in the package folder, a folder of its
        // own that the new archive does not have) is the old version's.
        if let Some(old_rel) = relative_to(&entry.location, &old_target) {
            if let Some(top) = top_level(&old_rel) {
                let is_folder = old_rel.components().count() > 1;
                if is_folder
                    && !new_tops.contains(&top)
                    && !retire.contains(&top)
                    && entry.location.join(&top).is_dir()
                {
                    retire.push(top);
                }
            }
        }
        links.push((link, new_target));
    }
    Ok(Staged {
        dir: dir.to_path_buf(),
        files: unpacked,
        links,
        retire,
    })
}

/// What was done, to be undone in reverse on a failure.
enum Done {
    /// A folder made in the package folder.
    MadeDir(PathBuf),
    /// An old file (or the old version's folder) moved into the backup.
    MovedAside(PathBuf),
    /// A new file moved in from the staging folder.
    MovedIn(PathBuf),
    /// A link pointed elsewhere; where it pointed.
    Relinked(PathBuf, PathBuf),
}

struct Swap {
    location: PathBuf,
    staging: PathBuf,
    backup: PathBuf,
    done: Vec<Done>,
}

impl Swap {
    fn make_dirs(&mut self, root: &Path, rel: Option<&Path>, journal: bool) -> io::Result<()> {
        let Some(rel) = rel else { return Ok(()) };
        let mut path = root.to_path_buf();
        for c in rel.components() {
            path.push(c);
            if !path.is_dir() {
                std::fs::create_dir(&path)?;
                if journal {
                    self.done.push(Done::MadeDir(path.clone()));
                }
            }
        }
        Ok(())
    }

    fn move_aside(&mut self, files: &mut dyn Files, rel: &Path) -> io::Result<()> {
        let backup = self.backup.clone();
        std::fs::create_dir_all(&backup)?;
        self.make_dirs(&backup, rel.parent(), false)?;
        files.rename(&self.location.join(rel), &self.backup.join(rel))?;
        self.done.push(Done::MovedAside(rel.to_path_buf()));
        Ok(())
    }

    fn run(&mut self, files: &mut dyn Files, staged: &Staged) -> io::Result<()> {
        for rel in &staged.files {
            let location = self.location.clone();
            self.make_dirs(&location, rel.parent(), true)?;
            let old = self.location.join(rel);
            if old.exists() {
                self.move_aside(files, rel)?;
            }
            files.rename(&staged.dir.join(rel), &old)?;
            self.done.push(Done::MovedIn(rel.clone()));
        }
        for top in &staged.retire {
            self.move_aside(files, top)?;
        }
        for (link, target) in &staged.links {
            let old = files.read_link(link).unwrap_or_default();
            files.relink(link, target)?;
            self.done.push(Done::Relinked(link.clone(), old));
        }
        Ok(())
    }

    /// Undoes everything done, last first; what cannot be undone stays.
    fn roll_back(&mut self, files: &mut dyn Files) {
        while let Some(step) = self.done.pop() {
            let _ = match step {
                Done::MadeDir(dir) => std::fs::remove_dir(dir),
                Done::MovedAside(rel) => {
                    files.rename(&self.backup.join(&rel), &self.location.join(&rel))
                }
                Done::MovedIn(rel) => {
                    files.rename(&self.location.join(&rel), &self.staging.join(&rel))
                }
                Done::Relinked(link, old) => files.relink(&link, &old),
            };
        }
    }

    fn clean_up(&self) {
        let _ = std::fs::remove_dir_all(&self.staging);
        let _ = std::fs::remove_dir_all(&self.backup);
    }
}

/// A folder beside `location` named after it with `tag` after.
fn sibling(location: &Path, tag: &str) -> PathBuf {
    let mut name = location.file_name().unwrap_or_default().to_os_string();
    name.push(format!(".app-center-{tag}"));
    location.with_file_name(name)
}

/// The new version of a portable program, downloaded and checked.
#[derive(Debug, Clone, Copy)]
pub struct NewVersion<'a> {
    pub installer: &'a Installer,
    /// The download: the exe, or the zip.
    pub download: &'a Path,
    /// Its SHA-256, lower case hex.
    pub sha256: &'a str,
    /// The package version, the uninstall entry's new `DisplayVersion`.
    pub version: &'a str,
}

/// Replaces the files of `app`, a portable program winget installed for
/// this user, with `new`'s, points its links at the new exes and sets its
/// uninstall entry's `DisplayVersion` (and `SHA256`). All or nothing: on
/// any error the old version is as it was.
pub fn update(
    system: &mut dyn System,
    files: &mut dyn Files,
    app: &InstalledApp,
    new: &NewVersion,
) -> Result<()> {
    update_on(system, files, app, new, &crate::select::native_arch())
}

/// [`update`] on a computer with the processor `on`: a program made for
/// another one that cannot run here is refused before any file moves.
pub fn update_on(
    system: &mut dyn System,
    files: &mut dyn Files,
    app: &InstalledApp,
    new: &NewVersion,
    on: &Arch,
) -> Result<()> {
    if !app.portable {
        return Err(Error::Unsupported(format!(
            "{} was not installed as a portable program",
            app.name
        )));
    }
    if app.scope == Scope::Machine {
        return Err(Error::Unsupported(format!(
            "{} is a portable program installed for every user; the App Center \
             updates only the user's own portable programs",
            app.name
        )));
    }
    let entry = Entry::from_values(app, &system.uninstall_values(app))?;
    if !entry.location.is_dir() {
        return Err(Error::NotFound(format!(
            "the folder of {} ({}) is not there",
            app.name,
            entry.location.display()
        )));
    }
    let mut swap = Swap {
        location: entry.location.clone(),
        staging: sibling(&entry.location, "new"),
        backup: sibling(&entry.location, "old"),
        done: Vec::new(),
    };
    let _ = std::fs::remove_dir_all(&swap.backup);
    let staged = match stage(&*files, new.installer, &entry, new.download, &swap.staging, on) {
        Ok(s) => s,
        Err(e) => {
            swap.clean_up();
            return Err(e);
        }
    };

    // A file of the old version in use stops it before anything moves.
    let mut in_use = Vec::new();
    for rel in &staged.files {
        let old = entry.location.join(rel);
        if old.is_file() {
            in_use.push(old);
        }
    }
    for top in &staged.retire {
        if let Ok(list) = files_under(&entry.location.join(top)) {
            in_use.extend(
                list.into_iter()
                    .map(|rel| entry.location.join(top).join(rel)),
            );
        }
    }
    for path in &in_use {
        if files.check_free(path).is_err() {
            swap.clean_up();
            return Err(Error::InUse(path.display().to_string()));
        }
    }

    if let Err(e) = swap.run(files, &staged) {
        swap.roll_back(files);
        swap.clean_up();
        return Err(if e.raw_os_error() == Some(32) {
            Error::InUse(format!("{} ({e})", app.name))
        } else {
            e.into()
        });
    }
    let mut values = vec![(
        "DisplayVersion".to_string(),
        RegValue::Text(new.version.to_string()),
    )];
    if entry.has_sha256 && entry.target.is_some() {
        values.push((
            "SHA256".to_string(),
            RegValue::Text(new.sha256.to_ascii_lowercase()),
        ));
    }
    if let Err(e) = system.set_uninstall_values(app, &values) {
        swap.roll_back(files);
        swap.clean_up();
        return Err(e);
    }
    swap.clean_up();
    Ok(())
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::manifest::NestedFile;
    use crate::source::tests::temp_dir;
    use crate::upgrade::tests::app;
    use crate::upgrade::{Launch, Scope};

    /// A user's machine with one uninstall entry whose values can change.
    pub(crate) struct Machine {
        pub(crate) apps: Vec<InstalledApp>,
        pub(crate) values: Vec<(String, RegValue)>,
        pub(crate) refuse_writes: bool,
    }

    impl System for Machine {
        fn installed_apps(&self) -> Vec<InstalledApp> {
            let mut apps = self.apps.clone();
            if let Some((_, RegValue::Text(v))) =
                self.values.iter().find(|(n, _)| n == "DisplayVersion")
            {
                apps[0].version = v.clone();
            }
            apps
        }
        fn run(&mut self, launch: &Launch) -> Result<u32> {
            panic!("a portable program runs no installer: {launch:?}")
        }
        fn uninstall_values(&self, _: &InstalledApp) -> Vec<(String, RegValue)> {
            self.values.clone()
        }
        fn set_uninstall_values(
            &mut self,
            _: &InstalledApp,
            values: &[(String, RegValue)],
        ) -> Result<()> {
            if self.refuse_writes {
                return Err(Error::Io(io::Error::from(io::ErrorKind::PermissionDenied)));
            }
            for (name, value) in values {
                self.values.retain(|(n, _)| n != name);
                self.values.push((name.clone(), value.clone()));
            }
            Ok(())
        }
    }

    /// Real files, but some fail: those in use, and one rename.
    #[derive(Default)]
    struct Flaky {
        in_use: Vec<PathBuf>,
        /// Renaming this path away fails (a sharing violation).
        fail_rename_of: Option<PathBuf>,
        renames: usize,
    }

    impl Files for Flaky {
        fn rename(&mut self, from: &Path, to: &Path) -> io::Result<()> {
            if self.fail_rename_of.as_deref() == Some(from) {
                return Err(io::Error::from_raw_os_error(32));
            }
            self.renames += 1;
            std::fs::rename(from, to)
        }
        fn check_free(&mut self, path: &Path) -> io::Result<()> {
            if self.in_use.iter().any(|p| p == path) {
                return Err(io::Error::from_raw_os_error(32));
            }
            Ok(())
        }
    }

    pub(crate) fn text(n: &str, v: &str) -> (String, RegValue) {
        (n.to_string(), RegValue::Text(v.to_string()))
    }

    /// A winget-like layout under `root`: `WinGet\Packages\<key>` with
    /// the program, `WinGet\Links`; the program's entry and its values as
    /// winget writes them for a single exe.
    pub(crate) fn jq_machine(root: &Path, old: &[u8]) -> (Machine, PathBuf, PathBuf) {
        let key = "jqlang.jq_Microsoft.Winget.Source_8wekyb3d8bbwe";
        let location = root.join("WinGet").join("Packages").join(key);
        let links = root.join("WinGet").join("Links");
        std::fs::create_dir_all(&location).unwrap();
        std::fs::create_dir_all(&links).unwrap();
        let exe = location.join("jq.exe");
        std::fs::write(&exe, old).unwrap();
        let link = links.join("jq.exe");
        #[cfg(unix)]
        std::os::unix::fs::symlink(&exe, &link).unwrap();
        let mut jq = app(key, "jq", "jqlang", "1.8.1");
        jq.scope = Scope::User;
        jq.portable = true;
        jq.location = Some(location.display().to_string());
        let values = vec![
            text("WinGetPackageIdentifier", "jqlang.jq"),
            text("WinGetInstallerType", "portable"),
            text("DisplayName", "jq"),
            text("DisplayVersion", "1.8.1"),
            text("InstallLocation", &location.display().to_string()),
            text("TargetFullPath", &exe.display().to_string()),
            text("SHA256", &crate::hash::sha256_hex(old)),
            text("SymlinkFullPath", &link.display().to_string()),
        ];
        (
            Machine {
                apps: vec![jq],
                values,
                refuse_writes: false,
            },
            location,
            link,
        )
    }

    fn portable_exe() -> Installer {
        Installer {
            installer_type: "portable".into(),
            url: "https://dl.test/jq-windows-amd64.exe".into(),
            commands: vec!["jq".into()],
            ..Default::default()
        }
    }

    fn value(m: &Machine, name: &str) -> String {
        match m.values.iter().find(|(n, _)| n == name) {
            Some((_, RegValue::Text(t))) => t.clone(),
            other => panic!("{name}: {other:?}"),
        }
    }

    #[test]
    fn a_single_exe_is_replaced_in_place_and_its_entry_updated() {
        let dir = temp_dir("portable-exe");
        let (mut m, location, link) = jq_machine(&dir, b"MZ jq 1.8.1");
        let download = dir.join("jq-windows-amd64.exe");
        std::fs::write(&download, b"MZ jq 1.8.2").unwrap();
        let sha = crate::hash::sha256_hex(b"MZ jq 1.8.2");
        let jq = m.apps[0].clone();
        let new = NewVersion {
            installer: &portable_exe(),
            download: &download,
            sha256: &sha.to_ascii_uppercase(),
            version: "1.8.2",
        };
        update(&mut m, &mut RealFiles, &jq, &new).unwrap();
        assert_eq!(
            std::fs::read(location.join("jq.exe")).unwrap(),
            b"MZ jq 1.8.2"
        );
        assert_eq!(value(&m, "DisplayVersion"), "1.8.2");
        assert_eq!(value(&m, "SHA256"), sha, "lower case, as winget writes it");
        #[cfg(unix)]
        assert_eq!(
            std::fs::read(&link).unwrap(),
            b"MZ jq 1.8.2",
            "the link still works"
        );
        let _ = link;
        // Nothing left beside the package folder.
        let packages: Vec<_> = std::fs::read_dir(location.parent().unwrap())
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        assert_eq!(packages.len(), 1, "{packages:?}");
        assert!(download.is_file(), "the download is the caller's");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_running_program_is_left_as_it_was() {
        let dir = temp_dir("portable-in-use");
        let (mut m, location, _) = jq_machine(&dir, b"MZ old");
        let download = dir.join("new.exe");
        std::fs::write(&download, b"MZ new").unwrap();
        let jq = m.apps[0].clone();
        let mut files = Flaky {
            in_use: vec![location.join("jq.exe")],
            ..Default::default()
        };
        let new = NewVersion {
            installer: &portable_exe(),
            download: &download,
            sha256: "ab",
            version: "1.8.2",
        };
        let err = update(&mut m, &mut files, &jq, &new).unwrap_err();
        assert!(matches!(err, Error::InUse(_)), "{err}");
        assert_eq!(files.renames, 0, "nothing moved");
        assert_eq!(std::fs::read(location.join("jq.exe")).unwrap(), b"MZ old");
        assert_eq!(value(&m, "DisplayVersion"), "1.8.1");
        assert_eq!(
            std::fs::read_dir(location.parent().unwrap())
                .unwrap()
                .count(),
            1
        );
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_failed_entry_change_puts_the_old_exe_back() {
        let dir = temp_dir("portable-reg");
        let (mut m, location, _) = jq_machine(&dir, b"MZ old");
        m.refuse_writes = true;
        let download = dir.join("new.exe");
        std::fs::write(&download, b"MZ new").unwrap();
        let jq = m.apps[0].clone();
        let new = NewVersion {
            installer: &portable_exe(),
            download: &download,
            sha256: "ab",
            version: "1.8.2",
        };
        assert!(update(&mut m, &mut RealFiles, &jq, &new).is_err());
        assert_eq!(std::fs::read(location.join("jq.exe")).unwrap(), b"MZ old");
        assert_eq!(value(&m, "DisplayVersion"), "1.8.1");
        assert_eq!(
            std::fs::read_dir(location.parent().unwrap())
                .unwrap()
                .count(),
            1
        );
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// ripgrep as winget leaves it: the archive's folder named after the
    /// version, winget's hidden list beside it, a settings file the user
    /// made, and a link to the exe.
    fn rg_machine(root: &Path) -> (Machine, PathBuf, PathBuf) {
        let key = "BurntSushi.ripgrep.MSVC_Microsoft.Winget.Source_8wekyb3d8bbwe";
        let location = root.join("WinGet").join("Packages").join(key);
        let old = location.join("ripgrep-15.2.0-x86_64-pc-windows-msvc");
        std::fs::create_dir_all(old.join("doc")).unwrap();
        std::fs::write(old.join("rg.exe"), b"MZ rg 15").unwrap();
        std::fs::write(old.join("doc").join("FAQ.md"), b"faq 15").unwrap();
        std::fs::write(location.join(format!("{key}.db")), b"winget's list").unwrap();
        std::fs::write(location.join("settings.ini"), b"mine").unwrap();
        let links = root.join("WinGet").join("Links");
        std::fs::create_dir_all(&links).unwrap();
        let link = links.join("rg.exe");
        #[cfg(unix)]
        std::os::unix::fs::symlink(old.join("rg.exe"), &link).unwrap();
        let mut rg = app(key, "RipGrep MSVC", "BurntSushi", "15.2.0");
        rg.scope = Scope::User;
        rg.portable = true;
        let values = vec![
            text("WinGetInstallerType", "portable"),
            text("DisplayVersion", "15.2.0"),
            text("InstallLocation", &location.display().to_string()),
        ];
        (
            Machine {
                apps: vec![rg],
                values,
                refuse_writes: false,
            },
            location,
            link,
        )
    }

    fn rg_zip(dir: &Path) -> (Installer, PathBuf) {
        let download = dir.join("ripgrep-16.0.0-x86_64-pc-windows-msvc.zip");
        std::fs::write(
            &download,
            crate::zip::build(&[
                ("ripgrep-16.0.0-x86_64-pc-windows-msvc/rg.exe", b"MZ rg 16"),
                (
                    "ripgrep-16.0.0-x86_64-pc-windows-msvc/doc/FAQ.md",
                    b"faq 16",
                ),
            ]),
        )
        .unwrap();
        let installer = Installer {
            installer_type: "zip".into(),
            nested_installer_type: Some("portable".into()),
            nested_files: vec![NestedFile {
                relative_path: "ripgrep-16.0.0-x86_64-pc-windows-msvc\\rg.exe".into(),
                alias: Some("rg".into()),
            }],
            url: "https://dl.test/rg.zip".into(),
            ..Default::default()
        };
        (installer, download)
    }

    #[test]
    fn a_zip_is_unpacked_over_the_old_version_whose_folder_goes() {
        let dir = temp_dir("portable-zip");
        let (mut m, location, link) = rg_machine(&dir);
        let (installer, download) = rg_zip(&dir);
        let rg = m.apps[0].clone();
        let new = NewVersion {
            installer: &installer,
            download: &download,
            sha256: "ab",
            version: "16.0.0",
        };
        update(&mut m, &mut RealFiles, &rg, &new).unwrap();
        let new_dir = location.join("ripgrep-16.0.0-x86_64-pc-windows-msvc");
        assert_eq!(std::fs::read(new_dir.join("rg.exe")).unwrap(), b"MZ rg 16");
        assert_eq!(
            std::fs::read(new_dir.join("doc").join("FAQ.md")).unwrap(),
            b"faq 16"
        );
        assert!(!location
            .join("ripgrep-15.2.0-x86_64-pc-windows-msvc")
            .exists());
        // What is not the program's stays.
        assert_eq!(
            std::fs::read(location.join("settings.ini")).unwrap(),
            b"mine"
        );
        assert!(location
            .join("BurntSushi.ripgrep.MSVC_Microsoft.Winget.Source_8wekyb3d8bbwe.db")
            .is_file());
        #[cfg(unix)]
        assert_eq!(std::fs::read_link(&link).unwrap(), new_dir.join("rg.exe"));
        let _ = link;
        assert_eq!(value(&m, "DisplayVersion"), "16.0.0");
        assert!(
            m.values.iter().all(|(n, _)| n != "SHA256"),
            "a zip has none"
        );
        assert_eq!(
            std::fs::read_dir(location.parent().unwrap())
                .unwrap()
                .count(),
            1
        );
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_failure_midway_through_a_zip_moves_everything_back() {
        let dir = temp_dir("portable-zip-fail");
        let (mut m, location, link) = rg_machine(&dir);
        let (installer, download) = rg_zip(&dir);
        let rg = m.apps[0].clone();
        let new = NewVersion {
            installer: &installer,
            download: &download,
            sha256: "ab",
            version: "16.0.0",
        };
        // The new files are in; moving the old version's folder fails.
        let mut files = Flaky {
            fail_rename_of: Some(location.join("ripgrep-15.2.0-x86_64-pc-windows-msvc")),
            ..Default::default()
        };
        let err = update(&mut m, &mut files, &rg, &new).unwrap_err();
        assert!(matches!(err, Error::InUse(_)), "{err}");
        assert!(files.renames >= 2, "it got midway");
        let old = location.join("ripgrep-15.2.0-x86_64-pc-windows-msvc");
        assert_eq!(std::fs::read(old.join("rg.exe")).unwrap(), b"MZ rg 15");
        assert!(!location
            .join("ripgrep-16.0.0-x86_64-pc-windows-msvc")
            .exists());
        #[cfg(unix)]
        assert_eq!(std::fs::read_link(&link).unwrap(), old.join("rg.exe"));
        let _ = link;
        assert_eq!(value(&m, "DisplayVersion"), "15.2.0");
        assert_eq!(
            std::fs::read_dir(location.parent().unwrap())
                .unwrap()
                .count(),
            1
        );
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_bad_archive_leaves_the_program_untouched() {
        let dir = temp_dir("portable-zip-bad");
        let (mut m, location, _) = rg_machine(&dir);
        let (installer, download) = rg_zip(&dir);
        let whole = std::fs::read(&download).unwrap();
        std::fs::write(&download, &whole[..whole.len() - 25]).unwrap();
        let rg = m.apps[0].clone();
        let new = NewVersion {
            installer: &installer,
            download: &download,
            sha256: "ab",
            version: "16.0.0",
        };
        assert!(update(&mut m, &mut RealFiles, &rg, &new).is_err());
        // An archive without the program the manifest names.
        std::fs::write(&download, crate::zip::build(&[("other/x.exe", b"MZ")])).unwrap();
        let err = update(&mut m, &mut RealFiles, &rg, &new).unwrap_err();
        assert!(err.to_string().contains("rg.exe"), "{err}");
        let old = location.join("ripgrep-15.2.0-x86_64-pc-windows-msvc");
        assert_eq!(std::fs::read(old.join("rg.exe")).unwrap(), b"MZ rg 15");
        assert_eq!(value(&m, "DisplayVersion"), "15.2.0");
        assert_eq!(
            std::fs::read_dir(location.parent().unwrap())
                .unwrap()
                .count(),
            1
        );
        std::fs::remove_dir_all(dir).unwrap();
    }

    fn pe(machine: u16, tag: &[u8]) -> Vec<u8> {
        let mut head = vec![0u8; 0x200];
        head[..2].copy_from_slice(b"MZ");
        head[0x3C..0x40].copy_from_slice(&0x80u32.to_le_bytes());
        head[0x80..0x84].copy_from_slice(b"PE\0\0");
        head[0x84..0x86].copy_from_slice(&machine.to_le_bytes());
        head[0x100..0x100 + tag.len()].copy_from_slice(tag);
        head
    }

    fn untouched(location: &Path, old: &[u8]) {
        assert_eq!(std::fs::read(location.join("jq.exe")).unwrap(), old);
        let parent = location.parent().unwrap();
        assert_eq!(std::fs::read_dir(parent).unwrap().count(), 1, "no staging left");
    }

    #[test]
    fn a_portable_exe_for_another_processor_is_refused_and_leaves_nothing() {
        let dir = temp_dir("portable-exe-arch");
        let old = pe(0xAA64, b"old");
        let (mut m, location, _) = jq_machine(&dir, &old);
        let download = dir.join("jq-windows-amd64.exe");
        std::fs::write(&download, pe(0x1C4, b"new")).unwrap();
        let jq = m.apps[0].clone();
        let new = NewVersion {
            installer: &portable_exe(),
            download: &download,
            sha256: "ab",
            version: "1.8.2",
        };
        let err = update_on(&mut m, &mut RealFiles, &jq, &new, &Arch::Arm64).unwrap_err();
        assert!(
            matches!(&err, Error::OtherProcessor { made_for, on, .. } if made_for == "arm" && on == "arm64"),
            "{err:?}"
        );
        untouched(&location, &old);
        assert_eq!(value(&m, "DisplayVersion"), "1.8.1");
        // An x86 portable still installs on x64; an arm64 one on ARM64,
        // and an x64 one there too (the interpreter, #1338).
        std::fs::write(&download, pe(0x8664, b"x64")).unwrap();
        update_on(&mut m, &mut RealFiles, &jq, &new, &Arch::Arm64).unwrap();
        assert_eq!(std::fs::read(location.join("jq.exe")).unwrap(), pe(0x8664, b"x64"));
        std::fs::write(&download, pe(0x14C, b"x86")).unwrap();
        update_on(&mut m, &mut RealFiles, &jq, &new, &Arch::X64).unwrap();
        assert_eq!(std::fs::read(location.join("jq.exe")).unwrap(), pe(0x14C, b"x86"));
        std::fs::write(&download, pe(0xAA64, b"arm")).unwrap();
        update_on(&mut m, &mut RealFiles, &jq, &new, &Arch::Arm64).unwrap();
        assert_eq!(std::fs::read(location.join("jq.exe")).unwrap(), pe(0xAA64, b"arm"));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_zip_whose_named_exe_is_for_another_processor_is_refused_and_leaves_nothing() {
        let dir = temp_dir("portable-zip-arch");
        let (mut m, location, _) = rg_machine(&dir);
        let (installer, download) = rg_zip(&dir);
        let x64 = pe(0x8664, b"rg");
        // A 32-bit ARM program runs nowhere (an x64 one runs on ARM64 too,
        // under the interpreter, #1338).
        let zip_of = |rg: &[u8]| {
            crate::zip::build(&[
                ("ripgrep-16.0.0-x86_64-pc-windows-msvc/rg.exe", rg),
                ("ripgrep-16.0.0-x86_64-pc-windows-msvc/other.exe", &pe(0x1C4, b"o")),
            ])
        };
        std::fs::write(&download, zip_of(&pe(0x1C4, b"rg"))).unwrap();
        let rg = m.apps[0].clone();
        let new = NewVersion {
            installer: &installer,
            download: &download,
            sha256: "ab",
            version: "16.0.0",
        };
        let err = update_on(&mut m, &mut RealFiles, &rg, &new, &Arch::Arm64).unwrap_err();
        assert!(err.to_string().contains("rg.exe is made for arm processors"), "{err}");
        let old = location.join("ripgrep-15.2.0-x86_64-pc-windows-msvc");
        assert_eq!(std::fs::read(old.join("rg.exe")).unwrap(), b"MZ rg 15");
        assert!(!location.join("ripgrep-16.0.0-x86_64-pc-windows-msvc").exists());
        assert_eq!(std::fs::read_dir(location.parent().unwrap()).unwrap().count(), 1);
        assert_eq!(value(&m, "DisplayVersion"), "15.2.0");
        // With an x64 rg.exe it is put in place, on x64 as on ARM64; a
        // program the manifest does not name is not looked at (other.exe
        // is for the wrong processor on both).
        std::fs::write(&download, zip_of(&x64)).unwrap();
        update_on(&mut m, &mut RealFiles, &rg, &new, &Arch::X64).unwrap();
        // An arm64 exe on ARM64 passes beside an unnamed x64 one.
        let (mut m2, _, _) = rg_machine(&temp_dir("portable-zip-arch2"));
        std::fs::write(
            &download,
            crate::zip::build(&[
                ("ripgrep-16.0.0-x86_64-pc-windows-msvc/rg.exe", &pe(0xAA64, b"rg")),
                ("ripgrep-16.0.0-x86_64-pc-windows-msvc/other.exe", &x64),
            ]),
        )
        .unwrap();
        let rg2 = m2.apps[0].clone();
        update_on(&mut m2, &mut RealFiles, &rg2, &new, &Arch::Arm64).unwrap();
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn only_the_users_own_winget_portables_are_updated() {
        let dir = temp_dir("portable-scope");
        let (mut m, _, _) = jq_machine(&dir, b"MZ");
        let download = dir.join("new.exe");
        std::fs::write(&download, b"MZ new").unwrap();
        let new = NewVersion {
            installer: &portable_exe(),
            download: &download,
            sha256: "ab",
            version: "2",
        };
        let mut everyone = m.apps[0].clone();
        everyone.scope = Scope::Machine;
        assert!(matches!(
            update(&mut m, &mut RealFiles, &everyone, &new),
            Err(Error::Unsupported(_))
        ));
        let mut other = m.apps[0].clone();
        other.portable = false;
        assert!(update(&mut m, &mut RealFiles, &other, &new).is_err());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn entries_and_paths() {
        let a = app("K", "N", "P", "1");
        let e = Entry::from_values(
            &a,
            &[
                text(
                    "InstallLocation",
                    "C:\\Users\\ann\\AppData\\Local\\Microsoft\\WinGet\\Packages\\K\\",
                ),
                text("SHA256", "ab"),
            ],
        )
        .unwrap();
        assert!(e.has_sha256 && e.target.is_none());
        assert!(Entry::from_values(&a, &[]).is_err(), "no folder");
        let mut b = a.clone();
        b.location = Some("/opt/k".into());
        assert_eq!(
            Entry::from_values(&b, &[]).unwrap().location,
            PathBuf::from("/opt/k")
        );
        assert_eq!(
            relative_to(Path::new("/a/B"), Path::new("/a/b/c/d.exe")),
            Some(PathBuf::from("c/d.exe"))
        );
        assert_eq!(
            relative_to(Path::new("/a/b"), Path::new("/a/bc/d.exe")),
            None
        );
        assert_eq!(relative_to(Path::new("/a/b"), Path::new("/a/b")), None);
        let mut i = portable_exe();
        assert_eq!(exe_name(&i, Path::new("/d/jq-windows-amd64.exe")), "jq.exe");
        i.commands.clear();
        assert_eq!(
            exe_name(&i, Path::new("/d/jq-windows-amd64.exe")),
            "jq-windows-amd64.exe"
        );
        let links = Entry {
            location: PathBuf::from("/u/WinGet/Packages/K"),
            target: None,
            link: None,
            has_sha256: false,
        }
        .links_dir();
        assert_eq!(links, Some(PathBuf::from("/u/WinGet/Links")));
    }
}
