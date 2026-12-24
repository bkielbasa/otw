//! What starts when a user logs on, as Explorer starts it (#547).
//!
//! After logon Explorer runs, in this order:
//!
//! 1. `HKLM\...\RunOnce` (the 64-bit view, then the 32-bit one under
//!    WOW6432Node): only for an administrator, whose full rights they get
//!    (a standard user could not delete the value; Windows leaves them for
//!    an administrator's logon). At once, before the desktop's own.
//! 2. `HKLM\...\Policies\Explorer\Run`, `HKLM\...\Run` (both views),
//!    `HKCU\...\Policies\Explorer\Run`, `HKCU\...\Run`, `HKCU\...\RunOnce`,
//!    then the all-users Startup folder and the user's own: unelevated, as
//!    the user, after the startup delay (`Explorer\Serialize\
//!    StartupDelayInMSec`, 10 seconds when not set). A program that would
//!    need elevation is skipped, not prompted for.
//!
//! A RunOnce value is deleted before its command runs; one whose name
//! starts with `!` only once it did (here: once its program was found and
//! started), so a command that could not run is tried at the next logon. A
//! `*` (run in Safe Mode too) changes nothing: OTW has no Safe Mode.
//!
//! What the user switched off in Settings > Apps > Startup (Task Manager's
//! Startup tab on Windows) is kept where Windows keeps it,
//! `...\Explorer\StartupApproved\{Run,Run32,StartupFolder}` (the user's for
//! their own entries, the machine's for everyone's): a 12-byte value whose
//! first byte is even when it starts (02) and odd when it does not (03),
//! followed by when it was switched off (a FILETIME). Switching an entry of
//! everyone's takes an administrator.
//!
//! Everything runs once per logon: unlocking the computer starts nothing
//! again; a new logon (after logging off) runs the Run keys and Startup
//! folders again, as Windows does, and RunOnce values are gone by then.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::win32::registry;

const RUN: &str = "Microsoft\\Windows\\CurrentVersion\\Run";
const RUN_ONCE: &str = "Microsoft\\Windows\\CurrentVersion\\RunOnce";
const POLICY_RUN: &str = "Microsoft\\Windows\\CurrentVersion\\Policies\\Explorer\\Run";
const APPROVED: &str = "Microsoft\\Windows\\CurrentVersion\\Explorer\\StartupApproved";
const SERIALIZE: &str = "Microsoft\\Windows\\CurrentVersion\\Explorer\\Serialize";
const MACHINE: &str = "HKEY_LOCAL_MACHINE\\SOFTWARE";
const MACHINE32: &str = "HKEY_LOCAL_MACHINE\\SOFTWARE\\WOW6432Node";

/// The all-users Startup folder (CSIDL_COMMON_STARTUP).
pub const COMMON_STARTUP: &str = "C:\\ProgramData\\Microsoft\\Windows\\Start Menu\\Programs\\Startup";

/// Explorer's wait after logon before the startup programs, when the
/// registry does not say (milliseconds).
pub const DEFAULT_DELAY_MS: u64 = 10_000;

/// Where an entry comes from, in the order Explorer runs them.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Source {
    MachineRunOnce,
    MachineRunOnce32,
    MachinePolicy,
    MachineRun,
    MachineRun32,
    UserPolicy,
    UserRun,
    UserRunOnce,
    CommonStartup,
    UserStartup,
}

impl Source {
    /// Everyone's (the machine's), not the user's own.
    pub fn machine(self) -> bool {
        matches!(self, Self::MachineRunOnce | Self::MachineRunOnce32 | Self::MachinePolicy | Self::MachineRun | Self::MachineRun32 | Self::CommonStartup)
    }

    pub fn once(self) -> bool {
        matches!(self, Self::MachineRunOnce | Self::MachineRunOnce32 | Self::UserRunOnce)
    }

    pub fn folder(self) -> bool {
        matches!(self, Self::CommonStartup | Self::UserStartup)
    }

    /// The StartupApproved key that switches it on and off (in the
    /// machine's or the user's software); None for what the user cannot
    /// switch off (RunOnce, policies).
    fn approval(self) -> Option<&'static str> {
        match self {
            Self::MachineRun | Self::UserRun => Some("Run"),
            Self::MachineRun32 => Some("Run32"),
            Self::CommonStartup | Self::UserStartup => Some("StartupFolder"),
            _ => None,
        }
    }

    /// Where it is, as the Startup page tells it.
    pub fn place(self) -> &'static str {
        match self {
            Self::MachineRun | Self::MachineRun32 => "Run key, for everyone",
            Self::UserRun => "Run key",
            Self::CommonStartup => "Startup folder, for everyone",
            Self::UserStartup => "Startup folder",
            Self::MachinePolicy | Self::UserPolicy => "policy",
            Self::MachineRunOnce | Self::MachineRunOnce32 | Self::UserRunOnce => "RunOnce key",
        }
    }
}

/// One program to start at logon.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    pub source: Source,
    /// The registry key (in full) or the folder (`C:\...`) it is in.
    pub key: String,
    /// The value's name, or the file's.
    pub name: String,
    /// The command line (a Run value), or the file's full path.
    pub command: String,
}

/// What happens to a RunOnce value.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Delete {
    /// It stays (Run keys, Startup folders).
    No,
    /// Deleted before the command runs (the default).
    Before,
    /// `!name`: deleted once the command ran.
    After,
}

impl Entry {
    /// A name without its RunOnce marks (`!`, `*`).
    fn bare(&self) -> &str {
        if self.source.once() {
            self.name.trim_start_matches(['!', '*'])
        } else {
            &self.name
        }
    }

    /// The name the Startup page shows: a value's name, a file's without
    /// its extension.
    pub fn display_name(&self) -> String {
        if self.source.folder() {
            return match self.name.rsplit_once('.') {
                Some((stem, _)) if !stem.is_empty() => stem.to_string(),
                _ => self.name.clone(),
            };
        }
        let bare = self.bare();
        if bare.is_empty() { self.name.clone() } else { bare.to_string() }
    }

    pub fn delete(&self) -> Delete {
        if !self.source.once() {
            return Delete::No;
        }
        let marks = &self.name[..self.name.len() - self.name.trim_start_matches(['!', '*']).len()];
        if marks.contains('!') { Delete::After } else { Delete::Before }
    }

    /// Who it is, for the Startup page's switches.
    pub fn id(&self) -> String {
        format!("{:?}\\{}\\{}", self.source, self.key, self.name)
    }

    /// Its StartupApproved key (in full) and value name.
    fn approval_key(&self, hkcu: &str) -> Option<(String, String)> {
        let sub = self.source.approval()?;
        let root = if self.source.machine() { MACHINE.to_string() } else { format!("{hkcu}\\Software") };
        Some((format!("{root}\\{APPROVED}\\{sub}"), self.name.clone()))
    }
}

/// Whether the user (`hkcu`, the key of their `HKEY_CURRENT_USER`) left
/// the entry switched on: no StartupApproved value, or one whose first
/// byte is even.
pub fn approved(entry: &Entry, hkcu: &str) -> bool {
    let Some((key, name)) = entry.approval_key(hkcu) else { return true };
    match registry::query(&key, &name) {
        Some((_, data)) => data.first().is_none_or(|b| b & 1 == 0),
        None => true,
    }
}

/// StartupApproved's value: 02 when on, 03 and when (a FILETIME) when off.
pub fn approval_value(on: bool, filetime: u64) -> Vec<u8> {
    let mut value = vec![if on { 2 } else { 3 }, 0, 0, 0];
    value.extend_from_slice(&if on { 0 } else { filetime }.to_le_bytes());
    value
}

/// Switch the entry on or off (`filetime`: now). Nothing for what cannot
/// be switched.
pub fn set_approved(entry: &Entry, hkcu: &str, on: bool, filetime: u64) -> bool {
    let Some((key, name)) = entry.approval_key(hkcu) else { return false };
    registry::set(&key, &name, 3, &approval_value(on, filetime));
    true
}

/// A Unix time as a FILETIME (100 ns since 1601).
pub fn filetime(unix_secs: i64) -> u64 {
    (unix_secs.max(0) as u64 + 11_644_473_600) * 10_000_000
}

/// How long Explorer waits after logon (`Serialize\StartupDelayInMSec`,
/// the user's, else the machine's; 0: no wait).
pub fn delay_ms(hkcu: &str) -> u64 {
    for root in [format!("{hkcu}\\Software"), MACHINE.to_string()] {
        if let Some((4, data)) = registry::query(&format!("{root}\\{SERIALIZE}"), "StartupDelayInMSec") {
            if let Some(b) = data.get(..4) {
                return u32::from_le_bytes([b[0], b[1], b[2], b[3]]) as u64;
            }
        }
    }
    DEFAULT_DELAY_MS
}

/// Where the user's startup programs are.
#[derive(Clone, Debug, Default)]
pub struct Places {
    /// The key of the user's `HKEY_CURRENT_USER` (`HKEY_USERS\S-1-...`).
    pub hkcu: String,
    /// Their Startup folder (`C:\Users\...\Startup`), and the files in it.
    pub user_folder: String,
    pub user_files: Vec<String>,
    /// The all-users Startup folder's files (none for the legacy user).
    pub common_folder: Option<String>,
    pub common_files: Vec<String>,
}

fn values_of(key: &str, source: Source, out: &mut Vec<Entry>) {
    for (name, kind, data) in registry::values(key) {
        // Strings only; the key's default value is no program.
        if name.is_empty() || !(kind == 1 || kind == 2) {
            continue;
        }
        let command = String::from_utf8_lossy(&data).trim_end_matches('\0').trim().to_string();
        if !command.is_empty() {
            out.push(Entry { source, key: key.to_string(), name, command });
        }
    }
}

fn files_of(folder: &str, files: &[String], source: Source, out: &mut Vec<Entry>) {
    let mut files: Vec<&String> = files.iter().filter(|f| !f.eq_ignore_ascii_case("desktop.ini")).collect();
    crate::win32::collate::sort_by_name(&mut files, |f| f);
    for file in files {
        let path = format!("{}\\{file}", folder.trim_end_matches('\\'));
        out.push(Entry { source, key: folder.to_string(), name: file.clone(), command: path });
    }
}

/// Every entry there is, in Explorer's order (HKLM's RunOnce included,
/// whoever logs on).
pub fn entries(places: &Places) -> Vec<Entry> {
    let mut out = Vec::new();
    let user = format!("{}\\Software", places.hkcu);
    values_of(&format!("{MACHINE}\\{RUN_ONCE}"), Source::MachineRunOnce, &mut out);
    values_of(&format!("{MACHINE32}\\{RUN_ONCE}"), Source::MachineRunOnce32, &mut out);
    values_of(&format!("{MACHINE}\\{POLICY_RUN}"), Source::MachinePolicy, &mut out);
    values_of(&format!("{MACHINE}\\{RUN}"), Source::MachineRun, &mut out);
    values_of(&format!("{MACHINE32}\\{RUN}"), Source::MachineRun32, &mut out);
    values_of(&format!("{user}\\{POLICY_RUN}"), Source::UserPolicy, &mut out);
    values_of(&format!("{user}\\{RUN}"), Source::UserRun, &mut out);
    values_of(&format!("{user}\\{RUN_ONCE}"), Source::UserRunOnce, &mut out);
    if let Some(folder) = &places.common_folder {
        files_of(folder, &places.common_files, Source::CommonStartup, &mut out);
    }
    files_of(&places.user_folder, &places.user_files, Source::UserStartup, &mut out);
    out
}

/// What the Startup page lists: what the user can switch, and whether it
/// is on.
pub fn listed(places: &Places) -> Vec<(Entry, bool)> {
    entries(places)
        .into_iter()
        .filter(|e| e.source.approval().is_some())
        .map(|e| {
            let on = approved(&e, &places.hkcu);
            (e, on)
        })
        .collect()
}

/// One start at logon.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Step {
    pub entry: Entry,
    /// With the user's full rights (HKLM's RunOnce, for an administrator).
    pub elevated: bool,
    /// After the startup delay (all but HKLM's RunOnce).
    pub delayed: bool,
}

/// What starts at logon, in order, for a user who is (`admin`) or is not
/// an administrator: HKLM's RunOnce only for an administrator, nothing the
/// user switched off.
pub fn plan(places: &Places, admin: bool) -> Vec<Step> {
    entries(places)
        .into_iter()
        .filter(|e| !matches!(e.source, Source::MachineRunOnce | Source::MachineRunOnce32) || admin)
        .filter(|e| approved(e, &places.hkcu))
        .map(|entry| {
            let first = matches!(entry.source, Source::MachineRunOnce | Source::MachineRunOnce32);
            Step { entry, elevated: first, delayed: !first }
        })
        .collect()
}

/// A RunOnce value as its command is started: deleted before it runs, or
/// (`!`) only when its program was found (`found`) and started.
pub fn consume(entry: &Entry, found: bool) {
    match entry.delete() {
        Delete::Before => registry::delete_value(&entry.key, &entry.name),
        Delete::After if found => registry::delete_value(&entry.key, &entry.name),
        _ => {}
    }
}

/// `%NAME%` variables of a command: the user's (`env`), then the system's.
pub fn expand(command: &str, env: &[(&str, String)]) -> String {
    let mut out = String::new();
    let mut rest = command;
    while let Some(start) = rest.find('%') {
        let Some(len) = rest[start + 1..].find('%') else { break };
        let name = &rest[start + 1..start + 1 + len];
        out.push_str(&rest[..start]);
        match env.iter().find(|(n, _)| n.eq_ignore_ascii_case(name)) {
            Some((_, value)) => {
                out.push_str(value);
                rest = &rest[start + len + 2..];
            }
            None => {
                // The system's, or left as it is.
                let whole = &rest[start..start + len + 2];
                out.push_str(&crate::win32::taskschd::runner::expand(whole));
                rest = &rest[start + len + 2..];
            }
        }
    }
    out.push_str(rest);
    out
}

/// The session's side: what is still to start for this logon.
#[derive(Debug, Default)]
pub struct Session {
    /// The logon the startup programs were planned for.
    pub ran: Option<u64>,
    /// Waiting for the startup delay: until when, and what.
    pub due: Option<std::time::Instant>,
    pub waiting: Vec<Step>,
}

// ── The shell's side ─────────────────────────────────────────────────────

use super::launch::LaunchRequest;
use super::volume::{extension, parse_path, VolPath};
use crate::win32::security::{self, elevation, Token};

impl super::Shell {
    /// Start what a user's logon starts from now on (the desktop's
    /// session; tests and tools without one leave it alone).
    pub fn enable_startup(&mut self) {
        self.startup = Some(Session::default());
    }

    /// Where `token`'s startup programs are, with the files in the
    /// Startup folders.
    pub(super) fn startup_places(&self, token: &Token) -> Places {
        let folders = security::profile::Folders::of(token);
        let files = |folder: &str| -> Vec<String> {
            let Some(volume) = &self.volume else { return Vec::new() };
            volume.list(&parse_path(folder)).map(|list| list.into_iter().filter(|e| !e.is_dir).map(|e| e.name).collect()).unwrap_or_default()
        };
        let common = (!token.is_legacy()).then(|| COMMON_STARTUP.to_string());
        Places {
            hkcu: token.hkcu().join("\\"),
            user_files: files(&folders.startup),
            user_folder: folders.startup,
            common_files: common.as_deref().map(files).unwrap_or_default(),
            common_folder: common,
        }
    }

    /// Time passed: at a logon its startup programs are planned (HKLM's
    /// RunOnce started at once), and once the startup delay is over the
    /// rest are queued for the host to start. Never changes the screen.
    pub(super) fn tick_startup(&mut self) -> bool {
        let Some(token) = self.task_user() else { return false };
        let logon = self.logons;
        let Some(ran) = self.startup.as_ref().map(|s| s.ran) else { return false };
        if ran != Some(logon) {
            let places = self.startup_places(&token);
            let admin = token.user.admin || token.is_legacy();
            let (delayed, now): (Vec<Step>, Vec<Step>) = plan(&places, admin).into_iter().partition(|s| s.delayed);
            let wait = std::time::Duration::from_millis(delay_ms(&places.hkcu));
            eprintln!("[startup] {} logs on: {} to start now, {} in {} ms", token.user.name, now.len(), delayed.len(), wait.as_millis());
            let any = !now.is_empty();
            for step in now {
                self.start_step(&step, &token);
            }
            if any {
                // RunOnce values deleted stay deleted, whatever happens next.
                registry::flush();
            }
            let session = self.startup.as_mut().expect("enabled");
            session.ran = Some(logon);
            session.due = Some(crate::shell::now() + wait);
            session.waiting = delayed;
        }
        let due = self.startup.as_ref().and_then(|s| s.due).is_some_and(|at| crate::shell::now() >= at);
        if due {
            let session = self.startup.as_mut().expect("enabled");
            session.due = None;
            let steps = std::mem::take(&mut session.waiting);
            let any = !steps.is_empty();
            for step in steps {
                self.start_step(&step, &token);
            }
            if any {
                registry::flush();
            }
        }
        false
    }

    /// The user logged off: what their logon had still to start does not.
    pub(super) fn startup_logged_off(&mut self) {
        if let Some(session) = &mut self.startup {
            session.due = None;
            session.waiting.clear();
        }
    }

    /// The program an entry starts and its arguments: a Run value's
    /// command (its variables expanded, a bare name found in Windows'
    /// folders); a Startup folder's shortcut's target, or a program there;
    /// a document by the program that opens it.
    pub(super) fn startup_command(&self, entry: &Entry, token: &Token) -> Option<(VolPath, String)> {
        let volume = self.volume.as_ref()?;
        if entry.source.folder() {
            let path = parse_path(&entry.command);
            let (target, arguments) = if extension(&entry.name) == "LNK" { self.resolve_link(&path)? } else { (path, String::new()) };
            let file = target.last().cloned().unwrap_or_default();
            if matches!(extension(&file).as_str(), "EXE" | "COM") {
                return volume.exists(&target).then(|| (volume.canonical(&target), arguments));
            }
            // A batch file (or a shortcut to one, with its arguments): the
            // command interpreter runs it, `%ComSpec% /c` (#604).
            if matches!(extension(&file).as_str(), "BAT" | "CMD") {
                if !volume.exists(&target) {
                    return None;
                }
                let (program, arguments) = crate::win32::assoc::batch_command(&volume.guest_path(&volume.canonical(&target)), &arguments);
                return Some((self.program_on_drive(&program)?, arguments));
            }
            return self.association(&target);
        }
        let env = security::profile::environment(token).unwrap_or_default();
        let command = expand(&entry.command, &env);
        let (program, arguments) = crate::win32::assoc::split_command(&command);
        Some((self.program_on_drive(&program)?, arguments))
    }

    /// Start one step of the logon: as the user, unelevated (a program
    /// that would need elevation is skipped), or with their full rights
    /// (HKLM's RunOnce, an administrator's); a RunOnce value is deleted.
    fn start_step(&mut self, step: &Step, token: &Token) {
        let entry = &step.entry;
        let Some((program, arguments)) = self.startup_command(entry, token) else {
            eprintln!("[startup] {}: cannot find {}", entry.name, entry.command);
            return consume(entry, false);
        };
        if !step.elevated && self.needs_elevation_as(&program, token) {
            eprintln!("[startup] {}: needs an administrator, not started", entry.name);
            return consume(entry, false);
        }
        consume(entry, true);
        let elevated = (step.elevated && !token.is_legacy()).then(|| {
            let mut full = token.clone();
            full.elevated = true;
            full
        });
        let name = program.last().cloned().unwrap_or_default();
        let path = super::volume::path_text(&program);
        eprintln!("[startup] {} ({:?}) runs {path} {arguments}", entry.display_name(), entry.source);
        self.task_launches.push_back(LaunchRequest { name, path, arguments, token: elevated, start: Default::default() });
    }

    /// Whether `program`, started by `token`, would need elevation.
    fn needs_elevation_as(&self, program: &VolPath, token: &Token) -> bool {
        if token.elevated || token.is_legacy() {
            return false;
        }
        let Some(volume) = &self.volume else { return false };
        let Some(image) = volume.read(program).ok().and_then(|bytes| crate::kernel::pe::PeImage::parse(bytes).ok()) else { return false };
        elevation::needs_elevation(&elevation::Program::of(&volume.guest_path(program), &image), token)
    }

    /// What the Startup page lists for the user.
    pub(super) fn startup_listed(&self) -> Vec<(Entry, bool)> {
        let token = self.user.clone().unwrap_or_else(Token::legacy);
        listed(&self.startup_places(&token))
    }

    /// The Startup page switched entry `id` on or off: the user's own at
    /// once, everyone's with an administrator's rights (asked for first).
    pub(super) fn switch_startup(&mut self, id: &str, on: bool) {
        let Some((entry, _)) = self.startup_listed().into_iter().find(|(e, _)| e.id() == id) else { return };
        let token = self.acting_token();
        if entry.source.machine() && !token.elevated && !token.is_legacy() {
            return self.elevate_then(super::Pending::Startup(id.to_string(), on), "Startup apps", "OTW Settings");
        }
        self.switch_startup_now(id, on);
    }

    pub(super) fn switch_startup_now(&mut self, id: &str, on: bool) {
        let Some((entry, _)) = self.startup_listed().into_iter().find(|(e, _)| e.id() == id) else { return };
        let hkcu = self.user_hkcu();
        set_approved(&entry, &hkcu, on, filetime(crate::win32::clock::now_secs()));
        registry::flush();
        if self.settings.as_ref().is_some_and(|w| w.apps.is_some()) {
            self.show_apps();
            let name = entry.display_name();
            let text = if on { format!("{name} starts when you log on.") } else { format!("{name} no longer starts when you log on.") };
            if let Some(page) = self.apps_page() {
                page.message = Some((text, false));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::*;

    const HKCU: &str = "HKEY_USERS\\S-1-5-21-547-1-2-1001";

    fn drive(tag: &str) -> crate::win32::crt::TestDir {
        let dir = crate::win32::crt::TestDir::drive(&format!("startup-{tag}"));
        std::fs::create_dir_all(dir.join("WINDOWS")).unwrap();
        dir
    }

    fn places() -> Places {
        Places {
            hkcu: HKCU.into(),
            user_folder: "C:\\Users\\bob\\AppData\\Roaming\\Microsoft\\Windows\\Start Menu\\Programs\\Startup".into(),
            user_files: vec!["Zed.lnk".into(), "desktop.ini".into(), "alpha.lnk".into()],
            common_folder: Some(COMMON_STARTUP.into()),
            common_files: vec!["Tray.lnk".into()],
        }
    }

    fn set(key: &str, name: &str, command: &str) {
        registry::set_string(key, name, command.as_bytes());
    }

    fn everything() {
        set(&format!("{MACHINE}\\{RUN_ONCE}"), "Finish", "C:\\setup\\finish.exe");
        set(&format!("{MACHINE32}\\{RUN_ONCE}"), "Finish32", "C:\\setup\\finish32.exe");
        set(&format!("{MACHINE}\\{RUN}"), "Agent", "\"C:\\Program Files\\Agent\\agent.exe\" /tray");
        set(&format!("{MACHINE32}\\{RUN}"), "Old", "C:\\Program Files (x86)\\Old\\old.exe");
        set(&format!("{MACHINE}\\{POLICY_RUN}"), "1", "C:\\corp\\policy.exe");
        set(&format!("{HKCU}\\Software\\{RUN}"), "Sync", "%LOCALAPPDATA%\\Sync\\sync.exe -min");
        set(&format!("{HKCU}\\Software\\{RUN_ONCE}"), "Welcome", "C:\\welcome.exe");
    }

    fn order(steps: &[Step]) -> Vec<(Source, String)> {
        steps.iter().map(|s| (s.entry.source, s.entry.display_name())).collect()
    }

    #[test]
    fn explorers_order_hklm_runonce_then_run_keys_then_the_startup_folders() {
        let _d = drive("order");
        everything();
        let admin = plan(&places(), true);
        assert_eq!(
            order(&admin),
            [
                (Source::MachineRunOnce, "Finish".to_string()),
                (Source::MachineRunOnce32, "Finish32".into()),
                (Source::MachinePolicy, "1".into()),
                (Source::MachineRun, "Agent".into()),
                (Source::MachineRun32, "Old".into()),
                (Source::UserRun, "Sync".into()),
                (Source::UserRunOnce, "Welcome".into()),
                (Source::CommonStartup, "Tray".into()),
                // Sorted by name; desktop.ini is no program.
                (Source::UserStartup, "alpha".into()),
                (Source::UserStartup, "Zed".into()),
            ]
        );
        // HKLM's RunOnce: at once and elevated; the rest after the delay, as the user.
        assert!(admin[0].elevated && !admin[0].delayed && admin[1].elevated);
        assert!(admin[2..].iter().all(|s| !s.elevated && s.delayed));
        assert_eq!(admin[9].entry.command, format!("{}\\Zed.lnk", places().user_folder));
        assert_eq!(admin[3].entry.command, "\"C:\\Program Files\\Agent\\agent.exe\" /tray");
    }

    #[test]
    fn a_standard_user_gets_no_hklm_runonce_and_it_stays_for_an_administrator() {
        let _d = drive("standard");
        everything();
        let steps = plan(&places(), false);
        assert!(steps.iter().all(|s| !s.elevated && !matches!(s.entry.source, Source::MachineRunOnce | Source::MachineRunOnce32)));
        // HKLM's Run still runs for them, unelevated.
        assert!(steps.iter().any(|s| s.entry.source == Source::MachineRun && !s.elevated));
        assert!(registry::query(&format!("{MACHINE}\\{RUN_ONCE}"), "Finish").is_some());
    }

    #[test]
    fn runonce_is_deleted_before_it_runs_and_a_bang_only_once_it_ran() {
        let _d = drive("runonce");
        let key = format!("{HKCU}\\Software\\{RUN_ONCE}");
        set(&key, "Plain", "a.exe");
        set(&key, "!Later", "b.exe");
        set(&key, "*Safe", "c.exe");
        set(&key, "*!Both", "d.exe");
        let entries = entries(&places());
        let of = |n: &str| entries.iter().find(|e| e.name == n).unwrap().clone();
        assert_eq!(of("Plain").delete(), Delete::Before);
        assert_eq!(of("!Later").delete(), Delete::After);
        assert_eq!(of("*Safe").delete(), Delete::Before);
        assert_eq!(of("*!Both").delete(), Delete::After);
        assert_eq!((of("!Later").display_name(), of("*!Both").display_name()), ("Later".to_string(), "Both".to_string()));
        // Not found: deleted anyway; a `!` one stays for the next logon.
        consume(&of("Plain"), false);
        consume(&of("!Later"), false);
        assert!(registry::query(&key, "Plain").is_none());
        assert!(registry::query(&key, "!Later").is_some());
        consume(&of("!Later"), true);
        assert!(registry::query(&key, "!Later").is_none());
        // Run values and files are never deleted.
        set(&format!("{HKCU}\\Software\\{RUN}"), "!Keep", "k.exe");
        let run = super::entries(&places()).into_iter().find(|e| e.name == "!Keep").unwrap();
        assert_eq!((run.delete(), run.display_name()), (Delete::No, "!Keep".to_string()));
    }

    #[test]
    fn what_the_user_switched_off_does_not_start_and_is_kept_where_windows_keeps_it() {
        let _d = drive("approved");
        everything();
        let listed = listed(&places());
        // RunOnce and policies are not the user's to switch.
        assert!(listed.iter().all(|(e, on)| *on && !e.source.once() && e.source != Source::MachinePolicy));
        assert_eq!(listed.len(), 6);
        let of = |n: &str| listed.iter().find(|(e, _)| e.display_name() == n).unwrap().0.clone();
        let at = filetime(1_766_000_000);
        assert!(set_approved(&of("Sync"), HKCU, false, at));
        assert!(set_approved(&of("Old"), HKCU, false, at));
        assert!(set_approved(&of("Tray"), HKCU, false, at));
        assert!(set_approved(&of("Zed"), HKCU, false, at));
        let user = format!("{HKCU}\\Software\\{APPROVED}");
        let machine = format!("{MACHINE}\\{APPROVED}");
        let value = registry::query(&format!("{user}\\Run"), "Sync").unwrap();
        assert_eq!(value.0, 3, "REG_BINARY");
        assert_eq!(value.1[..4], [3, 0, 0, 0]);
        assert_eq!(u64::from_le_bytes(value.1[4..12].try_into().unwrap()), at);
        assert!(registry::query(&format!("{machine}\\Run32"), "Old").is_some());
        assert!(registry::query(&format!("{machine}\\StartupFolder"), "Tray.lnk").is_some());
        assert!(registry::query(&format!("{user}\\StartupFolder"), "Zed.lnk").is_some());
        let names: Vec<String> = plan(&places(), false).iter().map(|s| s.entry.display_name()).collect();
        assert_eq!(names, ["1", "Agent", "Welcome", "alpha"]);
        // On again: 02 and no time.
        set_approved(&of("Sync"), HKCU, true, at);
        assert_eq!(registry::query(&format!("{user}\\Run"), "Sync").unwrap().1, [2, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
        // Windows' other marks: 06 on, 07 off.
        registry::set(&format!("{user}\\Run"), "Sync", 3, &[7, 0, 0, 0, 1, 2, 3, 4, 5, 6, 7, 8]);
        assert!(!approved(&of("Sync"), HKCU));
        registry::set(&format!("{user}\\Run"), "Sync", 3, &[6, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
        assert!(approved(&of("Sync"), HKCU));
    }

    #[test]
    fn the_delay_comes_from_serialize_and_commands_expand_the_users_variables() {
        let _d = drive("delay");
        assert_eq!(delay_ms(HKCU), DEFAULT_DELAY_MS);
        registry::set(&format!("{MACHINE}\\{SERIALIZE}"), "StartupDelayInMSec", 4, &2500u32.to_le_bytes());
        assert_eq!(delay_ms(HKCU), 2500);
        registry::set(&format!("{HKCU}\\Software\\{SERIALIZE}"), "StartupDelayInMSec", 4, &0u32.to_le_bytes());
        assert_eq!(delay_ms(HKCU), 0);
        let env = [("LOCALAPPDATA", "C:\\Users\\bob\\AppData\\Local".to_string())];
        assert_eq!(expand("%LocalAppData%\\Sync\\sync.exe -min", &env), "C:\\Users\\bob\\AppData\\Local\\Sync\\sync.exe -min");
        assert_eq!(expand("%ProgramFiles%\\A\\a.exe %NOPE%", &env), "C:\\Program Files\\A\\a.exe %NOPE%");
        assert_eq!(approval_value(false, 1)[..5], [3, 0, 0, 0, 1]);
    }
}
