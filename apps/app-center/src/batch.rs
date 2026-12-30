//! Running installers that need an administrator's rights, with one
//! request for those rights.
//!
//! Windows asks the user once per program started with "runas". To update
//! several programs with one question, the App Center starts itself
//! elevated with `--run-batch PLAN RESULTS DOWNLOADS`; that helper runs the
//! installers one after the other (they inherit its rights, so nobody is
//! asked again) and appends a line to the results file as each is checked,
//! starts and ends. The window reads the results file while it waits, to
//! show where each program is.
//!
//! The helper trusts nothing the unelevated App Center wrote, since any
//! program running as the user could have changed it after the user said
//! yes:
//!
//! - The plan names only packages, versions and the uninstall keys of the
//!   programs they update ([`PlanEntry`]): no paths, no command lines. A
//!   line with anything else, or with a character a path needs, is refused
//!   and nothing runs.
//! - The helper downloads the package index itself (HTTPS to the source,
//!   the compiled-in root certificates only), reads the version's manifest
//!   through it (each step checked against the hash the one before gives)
//!   and chooses the installer and its command line from that.
//! - Each installer is copied from the user's download folder (or, when it
//!   is not there, downloaded) into a folder only administrators can
//!   write, and that copy's SHA-256 is checked against the manifest's
//!   before it runs. A copy that does not match is deleted, not run.
//! - A zip installer's installer is unpacked from that checked copy into
//!   a folder beside it, in the same safe folder ([`crate::nested`]).
//!
//! Both files are plain text, one record per line, fields separated by
//! tabs (backslash, tab and newline escaped in the results).

use crate::download;
use crate::error::{Error, Result};
use crate::hash;
use crate::index::Index;
use crate::manifest::Arch;
use crate::select::Preferences;
use crate::source::{Fetch, Source};
use crate::upgrade::{self, Launch, System};
use std::path::{Path, PathBuf};

/// What happened to the installer at a position in the plan.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BatchEvent {
    /// Its installer is being found and checked.
    Checking(usize),
    Started(usize),
    /// It ended with this exit code.
    Exited(usize, u32),
    /// It could not be started.
    Failed(usize, String),
    /// Its installer did not match the manifest's hash: not run.
    Refused(usize, String),
}

impl BatchEvent {
    /// Its line in the results file, with the newline.
    pub fn to_line(&self) -> String {
        match self {
            BatchEvent::Checking(i) => format!("checking\t{i}\n"),
            BatchEvent::Started(i) => format!("started\t{i}\n"),
            BatchEvent::Exited(i, code) => format!("exited\t{i}\t{code}\n"),
            BatchEvent::Failed(i, why) => format!("failed\t{i}\t{}\n", escape(why)),
            BatchEvent::Refused(i, why) => format!("refused\t{i}\t{}\n", escape(why)),
        }
    }

    fn parse(line: &str) -> Option<BatchEvent> {
        let fields: Vec<&str> = line.split('\t').collect();
        match fields[..] {
            ["checking", i] => Some(BatchEvent::Checking(i.parse().ok()?)),
            ["started", i] => Some(BatchEvent::Started(i.parse().ok()?)),
            ["exited", i, code] => Some(BatchEvent::Exited(i.parse().ok()?, code.parse().ok()?)),
            ["failed", i, why] => Some(BatchEvent::Failed(i.parse().ok()?, unescape(why))),
            ["refused", i, why] => Some(BatchEvent::Refused(i.parse().ok()?, unescape(why))),
            _ => None,
        }
    }
}

pub(crate) fn escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '\t' => out.push_str("\\t"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            c => out.push(c),
        }
    }
    out
}

pub(crate) fn unescape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match chars.next() {
            Some('t') => out.push('\t'),
            Some('n') => out.push('\n'),
            Some('r') => out.push('\r'),
            Some(other) => out.push(other),
            None => out.push('\\'),
        }
    }
    out
}

const PLAN_HEADER: &str =
    "# App Center batch: package<TAB>version<TAB>uninstall key<TAB>architecture, one a line";

/// One program for the helper: the package and version to install, the
/// uninstall key of the program it updates (none: a new install) and the
/// architecture of the installer chosen (none: the machine's). Only names:
/// the helper finds the installer, its hash and its command line itself.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlanEntry {
    pub id: String,
    pub version: String,
    pub key: Option<String>,
    pub arch: Option<Arch>,
}

/// Whether `field` is a plain name: no path separators, drive colons,
/// quotes, wildcards or control characters, so nothing in a plan can
/// name a file or change a command line.
fn plain(field: &str) -> bool {
    field.len() <= 255
        && !field
            .chars()
            .any(|c| c.is_control() || "\\/:\"<>|*?%".contains(c))
        && field != "."
        && field != ".."
}

impl PlanEntry {
    fn check(&self) -> Result<()> {
        let arch = self.arch.as_ref().map(Arch::to_string);
        let fields = [
            Some(self.id.as_str()),
            Some(self.version.as_str()),
            self.key.as_deref(),
            arch.as_deref(),
        ];
        if let Some(Arch::Other(other)) = &self.arch {
            return Err(Error::Untrusted(format!("not an architecture: {other:?}")));
        }
        if self.id.is_empty() || self.version.is_empty() {
            return Err(Error::Untrusted(
                "a batch line without a package or version".into(),
            ));
        }
        let bad = fields.into_iter().flatten().find(|f| !plain(f));
        match bad {
            Some(bad) => Err(Error::Untrusted(format!(
                "the batch names something that is not a package, version or program: {bad:?}"
            ))),
            None => Ok(()),
        }
    }
}

/// The plan file for `entries`; an error when one is not a plain name.
pub fn write_plan(entries: &[PlanEntry]) -> Result<String> {
    let mut out = format!("{PLAN_HEADER}\n");
    for e in entries {
        e.check()?;
        out.push_str(&format!(
            "{}\t{}\t{}\t{}\n",
            e.id,
            e.version,
            e.key.as_deref().unwrap_or(""),
            e.arch.as_ref().map(Arch::to_string).unwrap_or_default()
        ));
    }
    Ok(out)
}

/// The entries of a plan file. Any line that is not three plain names
/// (a path, a command line, a quote) refuses the whole plan.
pub fn parse_plan(text: &str) -> Result<Vec<PlanEntry>> {
    let mut out = Vec::new();
    for line in text.lines() {
        let line = line.trim_end_matches('\r');
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let [id, version, key, arch] = line.split('\t').collect::<Vec<_>>()[..] else {
            return Err(Error::Untrusted(format!(
                "a batch line that is not package, version and program: {line:?}"
            )));
        };
        let entry = PlanEntry {
            id: id.to_string(),
            version: version.to_string(),
            key: (!key.is_empty()).then(|| key.to_string()),
            arch: (!arch.is_empty()).then(|| Arch::parse(arch)),
        };
        entry.check()?;
        out.push(entry);
    }
    Ok(out)
}

/// What the helper works with, none of it from the user's files: its own
/// source (the package index it downloaded itself), the installer
/// preferences, and the folder only administrators may write.
pub struct Trusted<'a, F: Fetch> {
    pub src: &'a Source<F>,
    pub index: &'a Index,
    pub prefs: &'a Preferences,
    pub safe_dir: &'a Path,
}

/// The installer of `entry`, as the helper finds it: the package in its
/// own index, the program it updates in the registry, the installer from
/// the manifest, a copy of the download (from `downloads`, or downloaded
/// again when it is not there) in the safe folder whose SHA-256 matches
/// the manifest's, and the command line for that copy.
fn prepare<F: Fetch>(
    trusted: &Trusted<F>,
    system: &dyn System,
    entry: &PlanEntry,
    downloads: &Path,
) -> Result<(Launch, std::path::PathBuf, Option<crate::nested::Unpacked>)> {
    let package = match entry.id.split_once('@') {
        // A repository's program ("Hello@<short id>", upgrade::Elevated):
        // in that repository of the helper's own index only.
        Some((id, short)) => trusted.index.packages.iter().find(|p| {
            p.id.eq_ignore_ascii_case(id)
                && p.repo_id().map(crate::repos::short_id).as_deref() == Some(short)
        }),
        None => trusted.index.get_in(&entry.id, None),
    }
    .ok_or_else(|| Error::NotFound(format!("{} is not in the package index", entry.id)))?;
    let previous = match &entry.key {
        None => None,
        Some(key) => Some(
            system
                .installed_apps()
                .into_iter()
                .find(|a| a.key.eq_ignore_ascii_case(key))
                .ok_or_else(|| Error::NotFound(format!("{key} is not installed")))?,
        ),
    };
    let mut prefs = trusted.prefs.clone();
    if let Some(arch) = &entry.arch {
        prefs.arch = arch.clone();
    }
    let planned = upgrade::plan(
        trusted.src,
        package,
        Some(&entry.version),
        previous.as_ref(),
        &prefs,
    )?;
    let expected = hash::normalize(&planned.installer.sha256).ok_or_else(|| {
        Error::format(format!(
            "the manifest of {} {} has no valid InstallerSha256",
            planned.id, planned.version
        ))
    })?;
    let name = planned.installer.file_name(&planned.fallback_name());
    let copy = trusted.safe_dir.join(&name);
    let _ = std::fs::remove_file(&copy);
    let downloaded = downloads.join(&name);
    if downloaded.is_file() {
        copy_new(&downloaded, &copy)?;
    } else {
        download::download(
            &trusted.src.fetch,
            &planned.installer,
            trusted.safe_dir,
            &planned.fallback_name(),
            &mut |_, _| {},
        )?;
    }
    // The copy is what runs: its own bytes are checked.
    let actual = hash::sha256_hex(&std::fs::read(&copy)?);
    if actual != expected {
        let _ = std::fs::remove_file(&copy);
        return Err(Error::Untrusted(format!(
            "the installer of {} {} is not the one its manifest names (SHA-256 {actual}, expected {expected})",
            planned.id, planned.version
        )));
    }
    // A zip's installer is unpacked from the checked copy, in the safe
    // folder too.
    let (launch, unpacked) = match planned.prepare(&copy, previous.is_some()) {
        Ok(ready) => ready,
        Err(e) => {
            let _ = std::fs::remove_file(&copy);
            return Err(e);
        }
    };
    let launch = Launch {
        elevate: false,
        ..launch
    };
    Ok((launch, copy, unpacked))
}

/// Copies `from` to a new file `to` (one already there is an error, so
/// nobody's file is written through).
fn copy_new(from: &Path, to: &Path) -> Result<()> {
    let mut source = std::fs::File::open(from)?;
    let mut target = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(to)?;
    std::io::copy(&mut source, &mut target)?;
    Ok(())
}

/// Runs the plan: each entry's installer is checked ([`BatchEvent::Checking`];
/// refused when its copy does not match the manifest), run and deleted.
pub fn run_plan<F: Fetch>(
    trusted: &Trusted<F>,
    system: &mut dyn System,
    entries: &[PlanEntry],
    downloads: &Path,
    report: &mut dyn FnMut(BatchEvent),
) {
    for (i, entry) in entries.iter().enumerate() {
        report(BatchEvent::Checking(i));
        let (launch, copy, unpacked) = match prepare(trusted, &*system, entry, downloads) {
            Ok(ready) => ready,
            Err(e @ (Error::Untrusted(_) | Error::HashMismatch { .. })) => {
                report(BatchEvent::Refused(i, e.to_string()));
                continue;
            }
            Err(e) => {
                report(BatchEvent::Failed(i, e.to_string()));
                continue;
            }
        };
        report(BatchEvent::Started(i));
        match system.run(&launch) {
            Ok(code) => report(BatchEvent::Exited(i, code)),
            Err(e) => report(BatchEvent::Failed(i, e.to_string())),
        }
        let _ = std::fs::remove_file(&copy);
        if let Some(unpacked) = unpacked {
            unpacked.remove();
        }
    }
}

/// Reads a results file as it grows: each call gives the events of the
/// lines completed since the last one.
#[derive(Debug, Default)]
pub struct ResultsReader {
    consumed: usize,
}

impl ResultsReader {
    pub fn new() -> ResultsReader {
        ResultsReader::default()
    }

    /// The events in `text` (the whole file so far) not given before.
    /// A line still being written (no newline yet) waits for the next call.
    pub fn read(&mut self, text: &str) -> Vec<BatchEvent> {
        let Some(fresh) = text.get(self.consumed..) else {
            return Vec::new();
        };
        let Some(end) = fresh.rfind('\n') else {
            return Vec::new();
        };
        self.consumed += end + 1;
        fresh[..end]
            .lines()
            .filter_map(|l| BatchEvent::parse(l.trim_end_matches('\r')))
            .collect()
    }
}

/// What the helper is started with.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HelperArgs {
    /// The plan: package names only ([`PlanEntry`]).
    pub plan: PathBuf,
    /// Where it reports, for the window to read.
    pub results: PathBuf,
    /// Where the App Center downloaded the installers: only copied from,
    /// and each copy checked.
    pub downloads: PathBuf,
}

/// The `--run-batch PLAN RESULTS DOWNLOADS` arguments, when the program
/// was started as the batch helper.
pub fn helper_args(args: &[String]) -> Option<HelperArgs> {
    match args {
        [_, flag, plan, results, downloads, ..] if flag == "--run-batch" => Some(HelperArgs {
            plan: plan.into(),
            results: results.into(),
            downloads: downloads.into(),
        }),
        _ => None,
    }
}

/// The helper's work: reads the plan, loads its own package index with
/// `load`, then runs [`run_plan`] with the safe folder `safe_dir`,
/// appending each event to the results file as it happens. Returns how
/// many installers were refused, failed to start or exited with a
/// non-zero code. A plan that is not only package names runs nothing.
pub fn run_helper<F: Fetch>(
    args: &HelperArgs,
    load: impl FnOnce() -> Result<(Source<F>, Index)>,
    prefs: &Preferences,
    safe_dir: &Path,
    system: &mut dyn System,
) -> Result<usize> {
    use std::io::Write;
    let entries = parse_plan(&std::fs::read_to_string(&args.plan)?)?;
    // A new file: nothing there already (a link to a system file, say) is
    // written through.
    let mut out = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&args.results)?;
    let mut failed = 0;
    let mut write_error = None;
    let mut report = |event: BatchEvent| {
        if matches!(
            event,
            BatchEvent::Failed(..) | BatchEvent::Refused(..) | BatchEvent::Exited(_, 1..)
        ) {
            failed += 1;
        }
        if let Err(e) = out
            .write_all(event.to_line().as_bytes())
            .and_then(|_| out.flush())
        {
            write_error.get_or_insert(e);
        }
    };
    for i in 0..entries.len() {
        report(BatchEvent::Checking(i));
    }
    match load() {
        Ok((src, index)) => {
            let trusted = Trusted {
                src: &src,
                index: &index,
                prefs,
                safe_dir,
            };
            run_plan(&trusted, system, &entries, &args.downloads, &mut report);
        }
        Err(e) => {
            for i in 0..entries.len() {
                report(BatchEvent::Failed(
                    i,
                    format!("the package index could not be read: {e}"),
                ));
            }
        }
    }
    match write_error {
        Some(e) => Err(e.into()),
        None => Ok(failed),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::source::tests::{temp_dir, FakeFetch};
    use crate::upgrade::tests::{app, npp_source, FakeSystem};

    const GOOD: &[u8] = b"MZ notepad++ 8.9.9.1, as published";

    fn npp_entry() -> PlanEntry {
        PlanEntry {
            id: "Notepad++.Notepad++".into(),
            version: "8.9.9.1".into(),
            key: Some("Notepad++".into()),
            arch: Some(Arch::X64),
        }
    }

    fn machine() -> FakeSystem {
        FakeSystem {
            apps: vec![app(
                "Notepad++",
                "Notepad++ (64-bit x64)",
                "Notepad++ Team",
                "8.9.8",
            )],
            ran: Vec::new(),
            code: 0,
            becomes: None,
        }
    }

    /// A helper's world: its source and index (Notepad++ 8.9.9.1, whose
    /// manifest names `GOOD`), the user's download folder and the safe one.
    struct World {
        src: Source<FakeFetch>,
        index: Index,
        downloads: PathBuf,
        safe: PathBuf,
        dir: PathBuf,
    }

    fn world(tag: &str) -> World {
        let dir = temp_dir(tag);
        let (src, package) = npp_source(&dir.join("cache"), GOOD);
        let downloads = dir.join("downloads");
        let safe = dir.join("safe");
        std::fs::create_dir_all(&downloads).unwrap();
        std::fs::create_dir_all(&safe).unwrap();
        World {
            src,
            index: Index {
                packages: vec![package],
            },
            downloads,
            safe,
            dir,
        }
    }

    impl World {
        fn run(&self, system: &mut FakeSystem, entries: &[PlanEntry]) -> Vec<BatchEvent> {
            let prefs = Preferences::default();
            let trusted = Trusted {
                src: &self.src,
                index: &self.index,
                prefs: &prefs,
                safe_dir: &self.safe,
            };
            let mut events = Vec::new();
            run_plan(&trusted, system, entries, &self.downloads, &mut |e| {
                events.push(e)
            });
            events
        }

        /// What the App Center downloaded (the file name the manifest's
        /// URL gives), with these bytes.
        fn downloaded(&self, data: &[u8]) -> Vec<PathBuf> {
            ["npp.x64.exe", "npp.exe"]
                .iter()
                .map(|name| {
                    let path = self.downloads.join(name);
                    std::fs::write(&path, data).unwrap();
                    path
                })
                .collect()
        }
    }

    #[test]
    fn plans_name_packages_and_nothing_else() {
        let entries = vec![
            npp_entry(),
            PlanEntry {
                id: "7zip.7zip".into(),
                version: "26.06".into(),
                key: None,
                arch: None,
            },
        ];
        let text = write_plan(&entries).unwrap();
        assert!(text.starts_with('#'));
        assert_eq!(parse_plan(&text).unwrap(), entries);
        assert!(parse_plan("# only a comment\n\n").unwrap().is_empty());
        // A path in any field, an installer and its command line (the old
        // plan), a quote or a line of another shape: the whole plan is
        // refused.
        for bad in [
            "Notepad++.Notepad++\t8.9.9.1\tC:\\Users\\me\\evil.exe\t\n",
            "Notepad++.Notepad++\t..\\..\\evil\tNotepad++\tx64\n",
            "C:/evil.exe\t1.0\t\t\n",
            "Notepad++.Notepad++\t8.9.9.1\tNotepad++\" /D=C:\\x\tx64\n",
            "Notepad++.Notepad++\t8.9.9.1\tNotepad++\tx64 /D=C:\\x\n",
            "C:\\Temp\\npp.exe\t/S\n",
            "msiexec.exe\t/i x.msi\n",
            "Notepad++.Notepad++\t8.9.9.1\tNotepad++\tx64\textra\n",
            "Notepad++.Notepad++\t\tNotepad++\tx64\n",
            "Notepad++.Notepad++\t8.9.9.1\tNotepad++\tsparc\n",
            &format!(
                "{}\n7zip.7zip\t1\t\\\\server\\share\t\n",
                "Notepad++.Notepad++\t8.9.9.1\tNotepad++\tx64"
            ),
        ] {
            assert!(
                matches!(parse_plan(bad), Err(Error::Untrusted(_))),
                "refused: {bad:?}"
            );
        }
        // Nor does the App Center write one.
        assert!(write_plan(&[PlanEntry {
            key: Some("..\\x".into()),
            ..npp_entry()
        }])
        .is_err());
    }

    #[test]
    fn the_helper_runs_a_checked_copy_in_its_own_folder() {
        let w = world("batch-copy");
        let downloads = w.downloaded(GOOD);
        let mut system = machine();
        let events = w.run(&mut system, &[npp_entry()]);
        assert_eq!(
            events,
            [
                BatchEvent::Checking(0),
                BatchEvent::Started(0),
                BatchEvent::Exited(0, 0)
            ]
        );
        let [launch] = &system.ran[..] else {
            panic!("one run: {:?}", system.ran)
        };
        // The copy in the safe folder runs, never the user's file, with
        // the command line the manifest gives and no new request.
        assert!(
            Path::new(&launch.program).starts_with(&w.safe),
            "{launch:?}"
        );
        assert_eq!(launch.args, "/S");
        assert!(!launch.elevate);
        assert!(
            std::fs::read_dir(&w.safe).unwrap().next().is_none(),
            "the copy is deleted"
        );
        assert!(
            downloads.iter().all(|d| d.is_file()),
            "the user's files are left alone"
        );
        // The source was read by the helper itself.
        assert!(w
            .src
            .fetch
            .requests
            .borrow()
            .iter()
            .any(|r| r.ends_with("manifests/n/npp/8.9.9.1")));
        std::fs::remove_dir_all(&w.dir).unwrap();
    }

    #[test]
    fn a_tampered_installer_is_not_run() {
        let w = world("batch-tampered");
        w.downloaded(b"MZ something else entirely");
        let mut system = machine();
        let events = w.run(&mut system, &[npp_entry()]);
        assert!(system.ran.is_empty(), "nothing ran: {:?}", system.ran);
        let [BatchEvent::Checking(0), BatchEvent::Refused(0, why)] = &events[..] else {
            panic!("{events:?}")
        };
        assert!(why.contains("not the one its manifest names"), "{why}");
        assert!(
            std::fs::read_dir(&w.safe).unwrap().next().is_none(),
            "the bad copy is deleted"
        );
        std::fs::remove_dir_all(&w.dir).unwrap();
    }

    #[test]
    fn a_missing_download_is_fetched_again_and_checked() {
        let w = world("batch-missing");
        let mut system = machine();
        let events = w.run(&mut system, &[npp_entry()]);
        assert_eq!(events.last(), Some(&BatchEvent::Exited(0, 0)), "{events:?}");
        assert!(Path::new(&system.ran[0].program).starts_with(&w.safe));
        std::fs::remove_dir_all(&w.dir).unwrap();
    }

    #[test]
    fn a_tampered_plan_runs_nothing_it_does_not_name() {
        let w = world("batch-plan");
        w.downloaded(GOOD);
        // A package the index does not have, a program that is not
        // installed, a version the source does not list: each fails alone.
        let mut system = machine();
        let events = w.run(
            &mut system,
            &[
                PlanEntry {
                    id: "Evil.Tool".into(),
                    ..npp_entry()
                },
                PlanEntry {
                    key: Some("SomethingElse".into()),
                    ..npp_entry()
                },
                PlanEntry {
                    version: "6.6.6".into(),
                    ..npp_entry()
                },
            ],
        );
        assert!(system.ran.is_empty(), "{:?}", system.ran);
        assert_eq!(
            events
                .iter()
                .filter(|e| matches!(e, BatchEvent::Failed(..)))
                .count(),
            3,
            "{events:?}"
        );
        // A plan rewritten to name a path runs nothing at all.
        let plan = w.dir.join("plan.tsv");
        let results = w.dir.join("results.tsv");
        std::fs::write(
            &plan,
            "Notepad++.Notepad++\t8.9.9.1\tNotepad++\tx64\nC:\\Users\\me\\evil.exe\t/S\n",
        )
        .unwrap();
        let args = HelperArgs {
            plan: plan.clone(),
            results: results.clone(),
            downloads: w.downloads.clone(),
        };
        let mut loaded = false;
        let outcome = run_helper(
            &args,
            || -> Result<(Source<FakeFetch>, Index)> {
                loaded = true;
                Err(Error::Cancelled)
            },
            &Preferences::default(),
            &w.safe,
            &mut system,
        );
        assert!(matches!(outcome, Err(Error::Untrusted(_))), "{outcome:?}");
        assert!(!loaded && system.ran.is_empty() && !results.exists());
        std::fs::remove_dir_all(&w.dir).unwrap();
    }

    #[test]
    fn the_helper_reports_as_it_goes_into_a_new_file() {
        let w = world("batch-helper");
        w.downloaded(GOOD);
        let plan = w.dir.join("plan.tsv");
        let results = w.dir.join("results.tsv");
        std::fs::write(
            &plan,
            write_plan(&[
                npp_entry(),
                PlanEntry {
                    id: "Evil.Tool".into(),
                    ..npp_entry()
                },
            ])
            .unwrap(),
        )
        .unwrap();
        let args = HelperArgs {
            plan,
            results: results.clone(),
            downloads: w.downloads.clone(),
        };
        let mut system = machine();
        let World {
            src,
            index,
            safe,
            dir,
            ..
        } = w;
        let failed = run_helper(
            &args,
            || Ok((src, index)),
            &Preferences::default(),
            &safe,
            &mut system,
        )
        .unwrap();
        assert_eq!(failed, 1);
        let events = ResultsReader::new().read(&std::fs::read_to_string(&results).unwrap());
        assert_eq!(
            events,
            [
                BatchEvent::Checking(0),
                BatchEvent::Checking(1),
                BatchEvent::Checking(0),
                BatchEvent::Started(0),
                BatchEvent::Exited(0, 0),
                BatchEvent::Checking(1),
                BatchEvent::Failed(1, "Evil.Tool is not in the package index".into()),
            ]
        );
        // A results file that is there already (a link put in its place)
        // is not written through.
        let again = run_helper(
            &args,
            || -> Result<(Source<FakeFetch>, Index)> { Err(Error::Cancelled) },
            &Preferences::default(),
            &safe,
            &mut system,
        );
        assert!(again.is_err());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn results_are_read_as_the_file_grows() {
        let mut r = ResultsReader::new();
        let mut file = String::new();
        assert!(r.read(&file).is_empty());
        file.push_str(&BatchEvent::Checking(0).to_line());
        file.push_str(&BatchEvent::Started(0).to_line());
        file.push_str("exited\t0");
        // Only the finished lines.
        assert_eq!(
            r.read(&file),
            vec![BatchEvent::Checking(0), BatchEvent::Started(0)]
        );
        file.push_str("\t0\n");
        assert_eq!(r.read(&file), vec![BatchEvent::Exited(0, 0)]);
        assert!(r.read(&file).is_empty());
        file.push_str(&BatchEvent::Failed(1, "not\tfound\n".into()).to_line());
        file.push_str(&BatchEvent::Refused(2, "changed".into()).to_line());
        file.push_str("rubbish\n");
        assert_eq!(
            r.read(&file),
            vec![
                BatchEvent::Failed(1, "not\tfound\n".into()),
                BatchEvent::Refused(2, "changed".into())
            ]
        );
    }

    #[test]
    fn helper_arguments() {
        let args = |a: &[&str]| a.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(
            helper_args(&args(&["gui.exe", "--run-batch", "p", "r", "d"])),
            Some(HelperArgs {
                plan: "p".into(),
                results: "r".into(),
                downloads: "d".into()
            })
        );
        assert_eq!(helper_args(&args(&["gui.exe"])), None);
        assert_eq!(
            helper_args(&args(&["gui.exe", "--run-batch", "p", "r"])),
            None
        );
    }
}
