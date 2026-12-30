//! The components most programs need (#3051): the Visual C++ runtimes,
//! the .NET Desktop Runtime, the WebView2 Runtime and Firefox, offered by
//! the shell's Components page so they can be installed in advance
//! instead of when a program fails to start for lack of one.
//!
//! OTW ships none of them. Each is downloaded on the user's machine, from
//! its publisher's own permanent address ([`COMPONENTS`]), only after the
//! user pressed Install on a page that shows where each comes from and
//! its publisher's terms. Those addresses give a newer file as the
//! publisher updates it, so there is no SHA-256 to pin: what is checked
//! is the file's Authenticode signature, a good chain to a root OTW
//! trusts for code signing and the publisher's name as the signer.
//!
//! The shell has neither HTTPS nor installer logic, so, as for Get
//! started ([`crate::starter`]), it starts the App Center out of sight and
//! reads a status file:
//!
//! ```text
//! app-center-gui --components <status file> <run> look
//! app-center-gui --components <status file> <run> install <id> [<id> ...]
//! ```
//!
//! `look` touches no network: it says which components there are, which
//! are installed already and how much room drive C: has. `install` asks
//! once for an administrator's rights for the whole list (the components
//! install for every account): this program again, elevated, as
//! `--run-components <results> <cancel> <id>...` ([`run_plan`]). As with
//! [`crate::batch`], that helper trusts nothing the user's side wrote: it
//! is told ids only, and takes the address, the signer and the command
//! line from its own table. It downloads each file (the one download loop,
//! [`crate::download::stream`]) into a folder only administrators can
//! write, opens it so that nobody can write, rename or delete it, checks
//! the signature of that held file, runs it with the publisher's
//! documented silent options, and deletes it. A file that fails the check
//! is deleted and never run.
//!
//! Cancelling: the shell writes the run's number into `<status
//! file>.cancel`. A download stops at once; an installer that is running
//! is left to end (stopping one half-way is what breaks things), and the
//! rows after it are not started. Nothing is kept between runs: after a
//! cancel, a failure or a power cut the next `look` shows what is still
//! missing, and Install fetches it again.
//!
//! The status file, written whole each time and ended by `end`:
//!
//! ```text
//! run=<the run the shell gave>
//! state=running|done|failed
//! free=<bytes free on drive C:, when known>
//! component=<id><TAB><name><TAB><site><TAB><download bytes><TAB><bytes needed><TAB><terms address><TAB><1 ticked at first><TAB><1 installed>
//! row=<id><TAB>waiting|downloading|checking|installing|installed|failed|cancelled<TAB><bytes so far><TAB><total, or empty><TAB><why>
//! beat=<a count that goes up while the helper works>
//! error=<why nothing was installed, when failed>
//! end
//! ```

use crate::batch::{escape, unescape};
use crate::download;
use crate::error::{Error, Result};
use crate::source::Fetch;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

/// The argument that starts the App Center as the page's helper.
pub const ARG: &str = "--components";
/// The argument that starts it, elevated, to download, check and run.
pub const HELPER_ARG: &str = "--run-components";
/// No component is larger; a download that is, is not one.
const MOST: u64 = 1 << 30;
/// A download is reported again after this many more bytes.
const REPORT_EVERY: u64 = 512 * 1024;

/// How a component is found installed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Detect {
    /// A text value under `HKEY_LOCAL_MACHINE\<key>` (in either registry
    /// view; with `user`, under `HKEY_CURRENT_USER` too) that is not empty
    /// and not `0.0.0.0`.
    Value {
        key: &'static str,
        value: &'static str,
        user: bool,
    },
    /// A folder under `Program Files\<under>` whose name starts with
    /// `prefix`.
    Folder {
        under: &'static str,
        prefix: &'static str,
    },
}

/// A component: where it comes from, who must have signed it, how it is
/// installed without questions and how it is found installed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Component {
    /// What the shell, the plan and #2969's caller name it by.
    pub id: &'static str,
    pub name: &'static str,
    /// The publisher's site, as the page's "Downloaded from" says it.
    pub site: &'static str,
    /// The publisher's documented permanent address.
    pub url: &'static str,
    /// The name it is saved under (and asked of a test source by).
    pub file: &'static str,
    /// The signer's name, as `CertGetNameString` shows it: one of these.
    pub signers: &'static [&'static str],
    /// The publisher's licence terms.
    pub terms: &'static str,
    /// The publisher's documented options for an install without
    /// questions.
    pub silent: &'static str,
    /// About how many bytes are downloaded, and how many drive C: needs
    /// for the download and what it installs. The publisher's file
    /// changes, so these are round figures.
    pub download: u64,
    pub needs: u64,
    /// Whether its box is ticked when the page opens.
    pub ticked: bool,
    pub detect: Detect,
}

const MIB: u64 = 1024 * 1024;
const MICROSOFT: &[&str] = &["Microsoft Corporation"];

/// The page's rows, in the order shown.
///
/// - Visual C++: the permanent links of "Latest supported Visual C++
///   Redistributable downloads", the options and the registry key of
///   "Redistribute Visual C++ files" (learn.microsoft.com/cpp/windows).
/// - .NET: the long-term version's permanent link (dotnet/core's release
///   notes), the options of "Install .NET on Windows".
/// - WebView2: the Evergreen Bootstrapper's link, its options and the
///   registry key of "Distribute your app and the WebView2 Runtime"; the
///   bootstrapper fetches the runtime itself, from Microsoft.
/// - Firefox: Mozilla's download address for the latest release, the
///   full installer's documented `/S`.
pub const COMPONENTS: &[Component] = &[
    Component {
        id: "vcredist-x64",
        name: "Microsoft Visual C++ Redistributable (x64)",
        site: "aka.ms (Microsoft)",
        url: "https://aka.ms/vc14/vc_redist.x64.exe",
        file: "vc_redist.x64.exe",
        signers: MICROSOFT,
        terms: "https://aka.ms/VCRedistLicense",
        silent: "/install /quiet /norestart",
        download: 25 * MIB,
        needs: 90 * MIB,
        ticked: true,
        detect: Detect::Value {
            key: "SOFTWARE\\Microsoft\\VisualStudio\\14.0\\VC\\Runtimes\\x64",
            value: "Version",
            user: false,
        },
    },
    Component {
        id: "vcredist-x86",
        name: "Microsoft Visual C++ Redistributable (x86)",
        site: "aka.ms (Microsoft)",
        url: "https://aka.ms/vc14/vc_redist.x86.exe",
        file: "vc_redist.x86.exe",
        signers: MICROSOFT,
        terms: "https://aka.ms/VCRedistLicense",
        silent: "/install /quiet /norestart",
        download: 14 * MIB,
        needs: 60 * MIB,
        ticked: true,
        detect: Detect::Value {
            key: "SOFTWARE\\Microsoft\\VisualStudio\\14.0\\VC\\Runtimes\\x86",
            value: "Version",
            user: false,
        },
    },
    Component {
        id: "dotnet-desktop",
        name: "Microsoft .NET Desktop Runtime 10 (x64)",
        site: "aka.ms (Microsoft)",
        url: "https://aka.ms/dotnet/10.0/windowsdesktop-runtime-win-x64.exe",
        file: "windowsdesktop-runtime-win-x64.exe",
        signers: MICROSOFT,
        terms: "https://github.com/dotnet/core/blob/main/license-information.md",
        silent: "/install /quiet /norestart",
        download: 60 * MIB,
        needs: 300 * MIB,
        ticked: false,
        detect: Detect::Folder {
            under: "dotnet\\shared\\Microsoft.WindowsDesktop.App",
            prefix: "10.",
        },
    },
    Component {
        id: "webview2",
        name: "Microsoft Edge WebView2 Runtime",
        site: "go.microsoft.com (Microsoft)",
        url: "https://go.microsoft.com/fwlink/p/?LinkId=2124703",
        file: "MicrosoftEdgeWebview2Setup.exe",
        signers: MICROSOFT,
        terms: "https://www.microsoft.com/servicesagreement",
        silent: "/silent /install",
        download: 190 * MIB,
        needs: 900 * MIB,
        ticked: false,
        detect: Detect::Value {
            key: "SOFTWARE\\Microsoft\\EdgeUpdate\\Clients\\{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}",
            value: "pv",
            user: true,
        },
    },
    Component {
        id: "firefox",
        name: "Mozilla Firefox",
        site: "download.mozilla.org (Mozilla)",
        url: "https://download.mozilla.org/?product=firefox-latest-ssl&os=win64&lang=en-US",
        file: "firefox-setup.exe",
        signers: &["Mozilla Corporation"],
        terms: "https://www.mozilla.org/about/legal/terms/firefox/",
        silent: "/S",
        download: 75 * MIB,
        needs: 350 * MIB,
        ticked: false,
        detect: Detect::Value {
            key: "SOFTWARE\\Mozilla\\Mozilla Firefox",
            value: "CurrentVersion",
            user: true,
        },
    },
];

/// The component of this id.
pub fn component(id: &str) -> Option<&'static Component> {
    COMPONENTS.iter().find(|c| c.id == id)
}

/// The machine, as the helpers see it.
pub trait Host {
    /// The text value `value` of `key` under `HKEY_LOCAL_MACHINE` (either
    /// registry view), or with `user` under `HKEY_CURRENT_USER` too.
    fn value(&self, key: &str, value: &str, user: bool) -> Option<String>;
    /// The names of the folders in `Program Files\<under>`.
    fn folders(&self, under: &str) -> Vec<String>;
    /// The bytes free on drive C:.
    fn free(&self) -> Option<u64>;
    /// An address to fetch `<address>/<file>` from instead of the
    /// publishers' (for trying the page against a local server): a value
    /// only an administrator can set. The signature check is the same.
    fn test_source(&self) -> Option<String>;
    /// `file`, held open so that nobody can write, rename or delete it:
    /// its signature checked ([`accept`], for `component`), then, after
    /// `started` was called, run with `args` and waited for; its exit
    /// code. The hold ends when the installer does.
    /// [`Error::Untrusted`]: the check failed and nothing ran.
    fn run_checked(
        &mut self,
        file: &Path,
        component: &Component,
        started: &mut dyn FnMut(),
    ) -> Result<u32>;
}

/// Whether a file whose signature check gave `signed` (the signer's name,
/// or WinVerifyTrust's error) is `component`'s publisher's.
pub fn accept(signed: std::result::Result<&str, u32>, component: &Component) -> Result<()> {
    let expected = component.signers.join(" or ");
    match signed {
        Ok(name) if component.signers.contains(&name) => Ok(()),
        Ok(name) => Err(Error::Untrusted(format!(
            "the file from {} is signed by \"{name}\", not by {expected}; it was deleted, not run",
            component.site
        ))),
        Err(code) => Err(Error::Untrusted(format!(
            "the file from {} has no good signature of {expected} (error {code:#010X}); it was deleted, not run",
            component.site
        ))),
    }
}

/// Whether `component` is installed.
pub fn installed(host: &dyn Host, component: &Component) -> bool {
    match component.detect {
        Detect::Value { key, value, user } => host
            .value(key, value, user)
            .is_some_and(|text| !text.trim().is_empty() && text.trim() != "0.0.0.0"),
        Detect::Folder { under, prefix } => {
            host.folders(under).iter().any(|name| name.starts_with(prefix))
        }
    }
}

/// Whether an installer's exit code means the component is there: done,
/// done with a restart wanted (3010, 1641), or a newer version of it is
/// installed already (1638).
pub fn succeeded(code: u32) -> bool {
    matches!(code, 0 | 3010 | 1641 | 1638)
}

// ── What the elevated helper says ────────────────────────────────────────

/// What happened to the component at a position in the plan.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Event {
    Downloading(usize, u64, Option<u64>),
    /// Downloaded; its signature is being checked.
    Checking(usize),
    /// The check passed; its installer runs.
    Started(usize),
    Installed(usize),
    Failed(usize, String),
    /// Its file was not its publisher's: deleted, not run.
    Refused(usize, String),
    Cancelled(usize),
    /// The helper is still there (an installer runs for minutes).
    Beat,
}

impl Event {
    /// Its line in the results file, with the newline.
    pub fn to_line(&self) -> String {
        match self {
            Event::Downloading(i, done, total) => format!(
                "downloading\t{i}\t{done}\t{}\n",
                total.map(|t| t.to_string()).unwrap_or_default()
            ),
            Event::Checking(i) => format!("checking\t{i}\n"),
            Event::Started(i) => format!("started\t{i}\n"),
            Event::Installed(i) => format!("installed\t{i}\n"),
            Event::Failed(i, why) => format!("failed\t{i}\t{}\n", escape(why)),
            Event::Refused(i, why) => format!("refused\t{i}\t{}\n", escape(why)),
            Event::Cancelled(i) => format!("cancelled\t{i}\n"),
            Event::Beat => "beat\n".into(),
        }
    }

    pub fn parse(line: &str) -> Option<Event> {
        let fields: Vec<&str> = line.split('\t').collect();
        match fields[..] {
            ["downloading", i, done, total] => Some(Event::Downloading(
                i.parse().ok()?,
                done.parse().ok()?,
                total.parse().ok(),
            )),
            ["checking", i] => Some(Event::Checking(i.parse().ok()?)),
            ["started", i] => Some(Event::Started(i.parse().ok()?)),
            ["installed", i] => Some(Event::Installed(i.parse().ok()?)),
            ["failed", i, why] => Some(Event::Failed(i.parse().ok()?, unescape(why))),
            ["refused", i, why] => Some(Event::Refused(i.parse().ok()?, unescape(why))),
            ["cancelled", i] => Some(Event::Cancelled(i.parse().ok()?)),
            ["beat"] => Some(Event::Beat),
            _ => None,
        }
    }
}

/// Reads a results file as it grows: the events of the lines completed
/// since the last call (as [`crate::batch::ResultsReader`]).
#[derive(Debug, Default)]
pub struct EventReader {
    consumed: usize,
}

impl EventReader {
    pub fn read(&mut self, text: &str) -> Vec<Event> {
        let Some(fresh) = text.get(self.consumed..) else {
            return Vec::new();
        };
        let Some(end) = fresh.rfind('\n') else {
            return Vec::new();
        };
        self.consumed += end + 1;
        fresh[..end]
            .lines()
            .filter_map(|l| Event::parse(l.trim_end_matches('\r')))
            .collect()
    }
}

/// The components `ids` name, in their order. An id that is not in the
/// table, or named twice, refuses the whole plan: nothing runs.
pub fn plan(ids: &[String]) -> Result<Vec<&'static Component>> {
    let mut out: Vec<&'static Component> = Vec::new();
    for id in ids {
        let found = component(id)
            .ok_or_else(|| Error::Untrusted(format!("not a component: {id:?}")))?;
        if out.iter().any(|c| c.id == found.id) {
            return Err(Error::Untrusted(format!("{id} is named twice")));
        }
        out.push(found);
    }
    if out.is_empty() {
        return Err(Error::Untrusted("no component was named".into()));
    }
    Ok(out)
}

/// Where `component` is fetched from.
fn address(host: &dyn Host, component: &Component) -> String {
    match host.test_source() {
        Some(base) => format!("{}/{}", base.trim_end_matches('/'), component.file),
        None => component.url.to_string(),
    }
}

/// One component: fetched into `safe`, checked, run, deleted.
fn install_one(
    fetch: &dyn Fetch,
    host: &mut dyn Host,
    component: &Component,
    index: usize,
    safe: &Path,
    cancel: &dyn Fn() -> bool,
    report: &mut dyn FnMut(Event),
) -> Result<()> {
    let url = address(&*host, component);
    let file = safe.join(component.file);
    let part = safe.join(format!("{}.part", component.file));
    let _ = std::fs::remove_file(&file);
    let stop = AtomicBool::new(false);
    let mut told = None;
    download::stream(
        fetch,
        &url,
        &part,
        Some((MOST, "a component may have")),
        &mut |done, total| {
            if cancel() {
                stop.store(true, Ordering::Relaxed);
            }
            let due = told.is_none_or(|last| done >= last + REPORT_EVERY) || Some(done) == total;
            if due {
                told = Some(done);
                report(Event::Downloading(index, done, total));
            }
        },
        Some(&stop),
    )?;
    std::fs::rename(&part, &file)?;
    report(Event::Checking(index));
    let ran = host.run_checked(&file, component, &mut || report(Event::Started(index)));
    // Run or refused, the file goes: nothing is kept for a next time.
    let _ = std::fs::remove_file(&file);
    match ran? {
        code if succeeded(code) => Ok(()),
        code => Err(Error::Installer {
            name: component.name.to_string(),
            code,
        }),
    }
}

/// The elevated helper's work: each of `components` that is not installed
/// yet is downloaded into `safe`, checked and run, in turn. Once `cancel`
/// says so, a download stops and the rest are not started.
pub fn run_plan(
    fetch: &dyn Fetch,
    host: &mut dyn Host,
    components: &[&Component],
    safe: &Path,
    cancel: &dyn Fn() -> bool,
    report: &mut dyn FnMut(Event),
) {
    for (index, component) in components.iter().enumerate() {
        if cancel() {
            report(Event::Cancelled(index));
            continue;
        }
        if installed(&*host, component) {
            report(Event::Installed(index));
            continue;
        }
        let ended = match install_one(fetch, host, component, index, safe, cancel, report) {
            Ok(()) => Event::Installed(index),
            Err(Error::Cancelled) => Event::Cancelled(index),
            Err(Error::Untrusted(why)) => Event::Refused(index, why),
            Err(e) => Event::Failed(index, e.to_string()),
        };
        report(ended);
    }
}

/// What the elevated helper is started with.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HelperArgs {
    /// Where it reports, for the user's side to read: a new file.
    pub results: PathBuf,
    /// A file whose existence asks it to stop. It is only looked for: a
    /// program of the user's can stop the work, nothing more.
    pub cancel: PathBuf,
    pub ids: Vec<String>,
}

/// The `--run-components RESULTS CANCEL ID...` arguments (after the
/// program's name), when the program was started as the elevated helper.
pub fn helper_args(args: &[String]) -> Option<HelperArgs> {
    match args {
        [flag, results, cancel, ids @ ..] if flag == HELPER_ARG => Some(HelperArgs {
            results: results.into(),
            cancel: cancel.into(),
            ids: ids.to_vec(),
        }),
        _ => None,
    }
}

/// The elevated helper: the plan checked against the table, then
/// [`run_plan`], each event appended to the results file as it happens.
/// How many components were not installed.
pub fn run_helper(
    args: &HelperArgs,
    fetch: &dyn Fetch,
    host: &mut dyn Host,
    safe: &Path,
) -> Result<usize> {
    use std::io::Write;
    let components = plan(&args.ids)?;
    // A new file: nothing there already is written through.
    let mut out = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&args.results)?;
    let mut failed = 0;
    let mut report = |event: Event| {
        if matches!(event, Event::Failed(..) | Event::Refused(..) | Event::Cancelled(..)) {
            failed += 1;
        }
        let _ = out.write_all(event.to_line().as_bytes()).and_then(|_| out.flush());
    };
    let cancel = || args.cancel.exists();
    run_plan(fetch, host, &components, safe, &cancel, &mut report);
    Ok(failed)
}

// ── The page's helper ────────────────────────────────────────────────────

/// What the shell asked for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Job {
    /// Which components there are and which are installed.
    Look,
    /// Install these.
    Install(Vec<String>),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Args {
    pub status: PathBuf,
    pub run: String,
    pub job: Job,
}

/// The command line after the program's name: `None` when the program was
/// not started as the page's helper.
pub fn parse_args(args: &[String]) -> Option<Result<Args>> {
    if args.first().map(String::as_str) != Some(ARG) {
        return None;
    }
    let usage = || Error::Usage(format!("{ARG} <status file> <run> look | install <id>..."));
    let parsed = (|| {
        let [_, status, run, job, ids @ ..] = args else {
            return Err(usage());
        };
        let job = match (job.as_str(), ids) {
            ("look", []) => Job::Look,
            ("install", ids) if !ids.is_empty() => Job::Install(ids.to_vec()),
            _ => return Err(usage()),
        };
        Ok(Args {
            status: PathBuf::from(status),
            run: run.clone(),
            job,
        })
    })();
    Some(parsed)
}

/// A component as the page lists it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Listed {
    pub component: &'static Component,
    pub installed: bool,
}

/// How a component asked for is doing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Row {
    pub id: String,
    /// "waiting", "downloading", "checking", "installing", "installed",
    /// "failed" or "cancelled".
    pub state: &'static str,
    pub done: u64,
    pub total: Option<u64>,
    pub why: String,
}

impl Row {
    /// Whether nothing more will happen to it.
    fn ended(&self) -> bool {
        matches!(self.state, "installed" | "failed" | "cancelled")
    }
}

/// What the status file says.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Status {
    pub run: String,
    /// "running", "done" or "failed".
    pub state: &'static str,
    pub free: Option<u64>,
    pub components: Vec<Listed>,
    pub rows: Vec<Row>,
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
    if let Some(free) = status.free {
        text.push_str(&format!("free={free}\n"));
    }
    for listed in &status.components {
        let c = listed.component;
        text.push_str(&format!(
            "component={}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\n",
            c.id,
            c.name,
            c.site,
            c.download,
            c.needs,
            c.terms,
            u8::from(c.ticked),
            u8::from(listed.installed)
        ));
    }
    for row in &status.rows {
        text.push_str(&format!(
            "row={}\t{}\t{}\t{}\t{}\n",
            plain(&row.id),
            row.state,
            row.done,
            row.total.map(|t| t.to_string()).unwrap_or_default(),
            plain(&row.why)
        ));
    }
    if !status.rows.is_empty() {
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

/// Every component, and whether it is installed.
pub fn look(host: &dyn Host) -> Vec<Listed> {
    COMPONENTS
        .iter()
        .map(|component| Listed {
            component,
            installed: installed(host, component),
        })
        .collect()
}

impl Status {
    /// What `event` of the elevated helper changes.
    pub fn heard(&mut self, event: Event) {
        let (index, state, done, total, why) = match event {
            Event::Beat => {
                self.beat += 1;
                return;
            }
            Event::Downloading(i, done, total) => (i, "downloading", done, total, String::new()),
            Event::Checking(i) => (i, "checking", 0, None, String::new()),
            Event::Started(i) => (i, "installing", 0, None, String::new()),
            Event::Installed(i) => (i, "installed", 0, None, String::new()),
            Event::Failed(i, why) | Event::Refused(i, why) => (i, "failed", 0, None, why),
            Event::Cancelled(i) => (i, "cancelled", 0, None, String::new()),
        };
        if let Some(row) = self.rows.get_mut(index) {
            (row.state, row.done, row.total, row.why) = (state, done, total, why);
        }
    }
}

/// The file whose text, when it is `run`, asks that run to stop.
pub fn cancel_file(status: &Path) -> PathBuf {
    let mut name = status.as_os_str().to_os_string();
    name.push(".cancel");
    PathBuf::from(name)
}

/// Whether the shell asked run `run` to stop.
pub fn cancel_asked(status: &Path, run: &str) -> bool {
    std::fs::read_to_string(cancel_file(status)).is_ok_and(|text| text.trim() == run)
}

/// Starting the elevated helper for `ids` and hearing what it says, until
/// it ends. [`Error::Declined`]: the user did not give an administrator's
/// rights, and nothing ran.
pub trait Elevate {
    fn run(
        &mut self,
        ids: &[String],
        cancel: &dyn Fn() -> bool,
        report: &mut dyn FnMut(Event),
    ) -> Result<()>;
}

/// Do what `args` ask, keeping the status file up to date; the exit code.
pub fn run(host: &dyn Host, elevate: &mut dyn Elevate, args: &Args) -> i32 {
    let mut status = Status {
        run: args.run.clone(),
        state: "running",
        ..Status::default()
    };
    let result = match &args.job {
        Job::Look => Ok(()),
        Job::Install(ids) => plan(ids).and_then(|components| {
            status.rows = components
                .iter()
                .map(|c| Row {
                    id: c.id.to_string(),
                    state: "waiting",
                    done: 0,
                    total: None,
                    why: String::new(),
                })
                .collect();
            write_status(&args.status, &status);
            let cancel = || cancel_asked(&args.status, &args.run);
            let ran = elevate.run(ids, &cancel, &mut |event| {
                status.heard(event);
                write_status(&args.status, &status);
            });
            // A helper that ended without a word of a row did not do it.
            for row in status.rows.iter_mut().filter(|r| !r.ended()) {
                row.state = if ran.is_ok() { "failed" } else { "cancelled" };
                if ran.is_ok() {
                    row.why = "the installing helper stopped before it".into();
                }
            }
            ran
        }),
    };
    let _ = std::fs::remove_file(cancel_file(&args.status));
    status.components = look(host);
    status.free = host.free();
    let code = match result {
        Ok(()) => {
            status.state = "done";
            0
        }
        Err(error) => {
            status.state = "failed";
            status.error = Some(match error {
                Error::Declined => "You did not allow the changes, so nothing was installed.".into(),
                other => other.to_string(),
            });
            1
        }
    };
    write_status(&args.status, &status);
    code
}

#[cfg(test)]
#[path = "components_tests.rs"]
mod tests;
