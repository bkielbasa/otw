//! The programs Windows lists as installed, and how each is uninstalled.
//!
//! What is installed is what installers registered for uninstalling, under
//! `...\CurrentVersion\Uninstall`: the machine's keys in both registry
//! views (its own, and the 32-bit one under `WOW6432Node`) and the user's
//! ([`VIEWS`]). Each key is one program ([`Program`]), unless Windows'
//! own list leaves it out: no `DisplayName`, a `SystemComponent`, an update
//! of another program (`ParentKeyName`, a `ReleaseType` of "Update",
//! "Hotfix" or "Security Update").
//!
//! A program uninstalls with the command it registered
//! ([`Program::uninstall_command`]): its `QuietUninstallString` when the
//! user wants no questions and it has one, else its `UninstallString`; a
//! Windows Installer product (`WindowsInstaller` = 1) with
//! `msiexec.exe /x {product code}`, as Windows' own Apps page does (its
//! `UninstallString` is often `/I`, which opens the product's maintenance
//! dialog instead). Only a program installed for every user needs an
//! administrator's rights.
//!
//! An uninstaller ending is not the program being gone: an NSIS uninstaller
//! copies itself to a temporary folder, starts the copy and exits at once,
//! and some ask questions the user can cancel. So what happened is decided
//! by its exit code and whether its key is still there afterwards
//! ([`verdict`]).
//!
//! Both of OTW's lists use this: Settings → Apps (the shell, through its own
//! registry) and the App Center's Installed page (through ADVAPI32), each
//! giving it a [`Registry`] to read.

#![cfg_attr(not(test), no_std)]

extern crate alloc;

use alloc::format;
use alloc::string::{String, ToString};
use alloc::vec::Vec;

/// Which registry hive a [`View`] is in.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Hive {
    LocalMachine,
    CurrentUser,
}

/// Who a program is installed for.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Scope {
    /// Everyone (`HKEY_LOCAL_MACHINE`): uninstalling it needs an
    /// administrator.
    Machine,
    /// The user alone (`HKEY_CURRENT_USER`).
    User,
}

/// A key whose subkeys are installed programs.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct View {
    pub hive: Hive,
    /// Below the hive.
    pub path: &'static str,
    pub scope: Scope,
    /// The 32-bit view of a 64-bit machine (`WOW6432Node`).
    pub wow32: bool,
}

impl Default for View {
    /// The machine's own view.
    fn default() -> View {
        VIEWS[0]
    }
}

/// Where Windows lists installed programs, in the order they are read.
pub const VIEWS: [View; 3] = [
    View { hive: Hive::LocalMachine, path: "SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\Uninstall", scope: Scope::Machine, wow32: false },
    View { hive: Hive::LocalMachine, path: "SOFTWARE\\WOW6432Node\\Microsoft\\Windows\\CurrentVersion\\Uninstall", scope: Scope::Machine, wow32: true },
    View { hive: Hive::CurrentUser, path: "Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall", scope: Scope::User, wow32: false },
];

/// A value of an uninstall key (the kinds that matter: strings and
/// DWORDs).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Value {
    Text(String),
    Dword(u32),
}

/// Reads the registry: the shell's own, or ADVAPI32's.
pub trait Registry {
    /// The names of `path`'s subkeys (none when it is not there).
    fn subkeys(&self, hive: Hive, path: &str) -> Vec<String>;
    /// `path`'s values (none when it is not there).
    fn values(&self, hive: Hive, path: &str) -> Vec<(String, Value)>;
}

/// A program as its uninstall key tells of it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Program {
    /// The key's name: a Windows Installer product code, or a name the
    /// installer chose ("Notepad++").
    pub key: String,
    pub view: View,
    pub name: String,
    pub publisher: String,
    /// DisplayVersion; empty when the program gives none.
    pub version: String,
    /// EstimatedSize, in KiB.
    pub size_kb: Option<u32>,
    /// InstallDate as `YYYY-MM-DD` (other spellings as they are).
    pub install_date: Option<String>,
    /// DisplayIcon: a file and an icon index.
    pub icon: Option<(String, i32)>,
    pub uninstall: Option<String>,
    pub quiet: Option<String>,
    /// InstallLocation, without quotes or a trailing backslash.
    pub location: Option<String>,
    /// A Windows Installer product (WindowsInstaller = 1).
    pub msi: bool,
    /// NoRemove = 1: the program says it cannot be uninstalled.
    pub no_remove: bool,
    /// WinGetInstallerType: winget's installer type of a program winget
    /// installed itself without an installer of the program's own
    /// (`portable`: its files in winget's package folder).
    pub winget_type: Option<String>,
}

fn find<'a>(values: &'a [(String, Value)], name: &str) -> Option<&'a Value> {
    values.iter().find(|(n, _)| n.eq_ignore_ascii_case(name)).map(|(_, v)| v)
}

fn text(values: &[(String, Value)], name: &str) -> Option<String> {
    match find(values, name)? {
        Value::Text(t) => Some(t.trim_end_matches('\0').trim().to_string()).filter(|t| !t.is_empty()),
        Value::Dword(d) => Some(d.to_string()),
    }
}

fn dword(values: &[(String, Value)], name: &str) -> Option<u32> {
    match find(values, name)? {
        Value::Dword(d) => Some(*d),
        Value::Text(t) => t.trim_end_matches('\0').trim().parse().ok(),
    }
}

fn flag(values: &[(String, Value)], name: &str) -> bool {
    dword(values, name).is_some_and(|d| d != 0)
}

/// `20261130` as `2026-11-30` (other spellings as they are).
pub fn install_date(text: &str) -> String {
    let t = text.trim();
    if t.len() == 8 && t.bytes().all(|b| b.is_ascii_digit()) {
        return format!("{}-{}-{}", &t[..4], &t[4..6], &t[6..]);
    }
    t.to_string()
}

/// Splits a `DisplayIcon` value into the file and the icon's index:
/// quotes are dropped, a trailing `,N` (or `,-N`, a resource id) is the
/// index, 0 when there is none.
pub fn icon_location(value: &str) -> Option<(String, i32)> {
    let value = value.trim().trim_end_matches('\0').trim();
    let (path, index) = match value.rsplit_once(',') {
        Some((path, n)) if n.trim().parse::<i32>().is_ok() => (path.trim(), n.trim().parse::<i32>().unwrap_or(0)),
        _ => (value, 0),
    };
    let path = path.trim_matches('"').trim();
    (!path.is_empty()).then(|| (path.to_string(), index))
}

/// One uninstall key's program; None for what Windows does not list.
pub fn from_values(key: &str, values: &[(String, Value)], view: View) -> Option<Program> {
    let name = text(values, "DisplayName")?;
    if flag(values, "SystemComponent") || text(values, "ParentKeyName").is_some() {
        return None;
    }
    if text(values, "ReleaseType").is_some_and(|t| matches!(t.to_ascii_lowercase().as_str(), "update" | "hotfix" | "security update")) {
        return None;
    }
    Some(Program {
        key: key.to_string(),
        view,
        name,
        publisher: text(values, "Publisher").unwrap_or_default(),
        version: text(values, "DisplayVersion").unwrap_or_default(),
        size_kb: dword(values, "EstimatedSize").filter(|&kb| kb > 0),
        install_date: text(values, "InstallDate").map(|d| install_date(&d)),
        icon: text(values, "DisplayIcon").and_then(|v| icon_location(&v)),
        uninstall: text(values, "UninstallString"),
        quiet: text(values, "QuietUninstallString"),
        location: text(values, "InstallLocation").map(|l| l.trim_matches('"').trim_end_matches('\\').to_string()).filter(|l| !l.is_empty()),
        msi: flag(values, "WindowsInstaller"),
        no_remove: flag(values, "NoRemove"),
        winget_type: text(values, "WinGetInstallerType").map(|t| t.to_ascii_lowercase()),
    })
}

/// The program under `key` of `view`, read now (None when it is gone or
/// not listed).
pub fn read(registry: &dyn Registry, view: View, key: &str) -> Option<Program> {
    from_values(key, &registry.values(view.hive, &format!("{}\\{key}", view.path)), view)
}

/// Every installed program, in the order of [`VIEWS`] and of the keys.
/// The same program registered in both of the machine's views (same key,
/// same name) is listed once.
pub fn list(registry: &dyn Registry) -> Vec<Program> {
    let mut out: Vec<Program> = Vec::new();
    for view in VIEWS {
        for key in registry.subkeys(view.hive, view.path) {
            let Some(program) = read(registry, view, &key) else { continue };
            let twin = |p: &Program| p.view.scope == view.scope && p.key.eq_ignore_ascii_case(&key) && p.name == program.name;
            if !out.iter().any(twin) {
                out.push(program);
            }
        }
    }
    out
}

/// Whether `s` is a GUID in braces (`{XXXXXXXX-XXXX-XXXX-XXXX-XXXXXXXXXXXX}`),
/// as Windows Installer's product codes are.
pub fn is_guid(s: &str) -> bool {
    let b = s.as_bytes();
    b.len() == 38
        && b[0] == b'{'
        && b[37] == b'}'
        && b[1..37].iter().enumerate().all(|(i, c)| if matches!(i, 8 | 13 | 18 | 23) { *c == b'-' } else { c.is_ascii_hexdigit() })
}

/// The first product code (`{GUID}`) in `text`.
pub fn product_code_in(text: &str) -> Option<String> {
    let mut from = 0;
    while let Some(at) = text[from..].find('{') {
        let start = from + at;
        if let Some(candidate) = text.get(start..start + 38) {
            if is_guid(candidate) {
                return Some(candidate.to_string());
            }
        }
        from = start + 1;
    }
    None
}

/// Splits a command line into the program and its arguments: a quoted
/// program, else the shortest start that ends in `.exe` (or `.com`, `.bat`,
/// `.cmd`) before a space (so `C:\Program Files\X\uninst.exe /S` is one
/// program), else the first word.
pub fn split_command(command: &str) -> (String, String) {
    let command = command.trim();
    if let Some(rest) = command.strip_prefix('"') {
        let end = rest.find('"').unwrap_or(rest.len());
        let tail = rest.get(end + 1..).unwrap_or("").trim_start().to_string();
        return (rest[..end].to_string(), tail);
    }
    let lower = command.to_ascii_lowercase();
    let mut best: Option<usize> = None;
    for ending in [".exe", ".com", ".bat", ".cmd"] {
        let mut from = 0;
        while let Some(at) = lower[from..].find(ending) {
            let end = from + at + ending.len();
            if end == command.len() || command[end..].starts_with(' ') {
                best = Some(best.map_or(end, |b| b.min(end)));
                break;
            }
            from = end;
        }
    }
    if let Some(end) = best {
        return (command[..end].to_string(), command[end..].trim_start().to_string());
    }
    match command.split_once(' ') {
        Some((program, rest)) => (program.to_string(), rest.trim_start().to_string()),
        None => (command.to_string(), String::new()),
    }
}

/// How to run an uninstaller.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Command {
    /// A full path, or a bare name (`msiexec.exe`) found in the Windows
    /// folders.
    pub program: String,
    pub args: String,
    /// Run with an administrator's rights: the program is everyone's.
    pub elevate: bool,
    /// It asks no questions (a quiet uninstaller, or `msiexec /quiet`).
    pub quiet: bool,
    /// Windows Installer's: its exit codes are msiexec's.
    pub msi: bool,
}

impl Command {
    /// The whole command line, the program quoted when it has spaces.
    pub fn line(&self) -> String {
        let program = if self.program.contains(' ') { format!("\"{}\"", self.program) } else { self.program.clone() };
        if self.args.is_empty() {
            program
        } else {
            format!("{program} {}", self.args)
        }
    }
}

impl Program {
    pub fn scope(&self) -> Scope {
        self.view.scope
    }

    /// Installed for everyone: uninstalling it needs an administrator.
    pub fn machine(&self) -> bool {
        self.view.scope == Scope::Machine
    }

    /// Its key below the hive (`SOFTWARE\...\Uninstall\Notepad++`).
    pub fn path(&self) -> String {
        format!("{}\\{}", self.view.path, self.key)
    }

    /// The Windows Installer product code: the key's name, else the one in
    /// its uninstall command. Only for a Windows Installer product.
    pub fn product_code(&self) -> Option<String> {
        if !self.msi {
            return None;
        }
        if is_guid(&self.key) {
            return Some(self.key.to_ascii_uppercase());
        }
        let command = self.uninstall.as_deref().or(self.quiet.as_deref())?;
        let (program, _) = split_command(command);
        let file = program.rsplit(['\\', '/']).next().unwrap_or(&program).to_ascii_lowercase();
        if file != "msiexec" && file != "msiexec.exe" {
            return None;
        }
        product_code_in(command).map(|c| c.to_ascii_uppercase())
    }

    /// Where its icon is: its `DisplayIcon`, else its uninstaller's own
    /// icon (the program of its `UninstallString`, a full path to an
    /// `.exe`; not `msiexec`, whose icon is Windows Installer's). None
    /// when it has neither: a list draws its default for it.
    pub fn icon_file(&self) -> Option<(String, i32)> {
        if let Some(icon) = &self.icon {
            return Some(icon.clone());
        }
        let (program, _) = split_command(self.uninstall.as_deref().or(self.quiet.as_deref())?);
        let file = program.rsplit(['\\', '/']).next().unwrap_or(&program).to_ascii_lowercase();
        let full = (program.len() > 2 && program.as_bytes()[1] == b':') || program.starts_with("\\\\");
        (full && file.ends_with(".exe") && file != "msiexec.exe").then_some((program, 0))
    }

    /// Whether it can be uninstalled from a list (it registered how, and
    /// did not say it cannot be).
    pub fn can_uninstall(&self) -> bool {
        !self.no_remove && (self.product_code().is_some() || self.uninstall.is_some() || self.quiet.is_some())
    }

    /// Whether uninstalling it asks no questions when `quiet` is wanted.
    pub fn has_quiet(&self) -> bool {
        self.product_code().is_some() || self.quiet.is_some()
    }

    /// How to uninstall it; `quiet`: without questions where it can.
    pub fn uninstall_command(&self, quiet: bool) -> Option<Command> {
        if self.no_remove {
            return None;
        }
        let elevate = self.machine();
        if let Some(code) = self.product_code() {
            let args = if quiet { format!("/x {code} /quiet /norestart") } else { format!("/x {code}") };
            return Some(Command { program: "msiexec.exe".into(), args, elevate, quiet, msi: true });
        }
        let (command, quiet) = match (&self.quiet, &self.uninstall) {
            (Some(q), _) if quiet => (q, true),
            (_, Some(u)) => (u, false),
            (Some(q), None) => (q, true),
            (None, None) => return None,
        };
        let (program, args) = split_command(command);
        if program.is_empty() {
            return None;
        }
        Some(Command { program, args, elevate, quiet, msi: false })
    }
}

/// What an uninstaller's exit code says.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Exit {
    Success,
    /// It worked; Windows must restart to finish (3010, 1641).
    RestartNeeded,
    /// The user cancelled (Windows Installer's 1602).
    Cancelled,
    /// Windows Installer does not know the product (1605): it was not
    /// installed.
    NotInstalled,
    /// Another installation is running (1618).
    Busy,
    Failed(u32),
}

/// Reads an exit code: Windows Installer's (`msi`), else a program's own,
/// where only 0 (and the restart codes) are known to mean anything.
pub fn exit_meaning(code: u32, msi: bool) -> Exit {
    match code {
        0 => Exit::Success,
        3010 | 1641 => Exit::RestartNeeded,
        1602 if msi => Exit::Cancelled,
        1605 if msi => Exit::NotInstalled,
        1618 if msi => Exit::Busy,
        c => Exit::Failed(c),
    }
}

/// What uninstalling came to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Verdict {
    /// Gone from the list.
    Removed,
    /// Gone; Windows must restart to finish removing it.
    RemovedRestart,
    /// The user cancelled; it is still installed.
    Cancelled,
    /// Another installation was running; nothing was done.
    Busy,
    /// The uninstaller said it worked, but the program is still listed.
    StillListed,
    /// It failed (its exit code); the program is still listed.
    Failed(u32),
}

/// What happened, from the uninstaller's exit and whether the program's
/// key was still there after waiting for it to go. A program whose key is
/// gone is removed whatever its uninstaller said (NSIS's first copy exits
/// before the uninstalling is done; some exit with a code nobody
/// documents).
pub fn verdict(exit: Exit, still_listed: bool) -> Verdict {
    match (exit, still_listed) {
        (Exit::RestartNeeded, false) => Verdict::RemovedRestart,
        (_, false) => Verdict::Removed,
        (Exit::Success | Exit::RestartNeeded | Exit::NotInstalled, true) => Verdict::StillListed,
        (Exit::Cancelled, true) => Verdict::Cancelled,
        (Exit::Busy, true) => Verdict::Busy,
        (Exit::Failed(code), true) => Verdict::Failed(code),
    }
}

impl Verdict {
    /// It is gone.
    pub fn removed(&self) -> bool {
        matches!(self, Verdict::Removed | Verdict::RemovedRestart)
    }

    /// One sentence for the user about `name`.
    pub fn message(&self, name: &str) -> String {
        match self {
            Verdict::Removed => format!("{name} was uninstalled."),
            Verdict::RemovedRestart => format!("{name} was uninstalled. Restart the computer to finish removing it."),
            Verdict::Cancelled => format!("Uninstalling {name} was cancelled; it is still installed."),
            Verdict::Busy => format!("Another installation is running. Try uninstalling {name} again when it has finished."),
            Verdict::StillListed => format!("The uninstaller of {name} ended, but {name} is still installed. It may have been cancelled, or need a restart."),
            Verdict::Failed(code) => format!("The uninstaller of {name} failed (exit code {code}); {name} is still installed."),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    /// A registry in memory: (hive, path in lower case) → values; subkeys
    /// follow from the paths.
    #[derive(Default)]
    struct Fake {
        keys: BTreeMap<(u8, String), (String, Vec<(String, Value)>)>,
    }

    fn hive_id(h: Hive) -> u8 {
        match h {
            Hive::LocalMachine => 0,
            Hive::CurrentUser => 1,
        }
    }

    impl Fake {
        fn add(&mut self, view: View, key: &str, values: &[(&str, &str)]) {
            let values = values.iter().map(|(n, v)| (n.to_string(), Value::Text(v.to_string()))).collect();
            let path = format!("{}\\{key}", view.path);
            self.keys.insert((hive_id(view.hive), path.to_ascii_lowercase()), (path, values));
        }

        fn dword(&mut self, view: View, key: &str, name: &str, value: u32) {
            let path = format!("{}\\{key}", view.path).to_ascii_lowercase();
            self.keys.get_mut(&(hive_id(view.hive), path)).unwrap().1.push((name.to_string(), Value::Dword(value)));
        }
    }

    impl Registry for Fake {
        fn subkeys(&self, hive: Hive, path: &str) -> Vec<String> {
            let prefix = format!("{}\\", path.to_ascii_lowercase());
            self.keys
                .iter()
                .filter(|((h, p), _)| *h == hive_id(hive) && p.starts_with(&prefix) && !p[prefix.len()..].contains('\\'))
                .map(|(_, (full, _))| full[prefix.len()..].to_string())
                .collect()
        }

        fn values(&self, hive: Hive, path: &str) -> Vec<(String, Value)> {
            self.keys.get(&(hive_id(hive), path.to_ascii_lowercase())).map(|(_, v)| v.clone()).unwrap_or_default()
        }
    }

    const MACHINE: View = VIEWS[0];
    const MACHINE32: View = VIEWS[1];
    const USER: View = VIEWS[2];

    fn sample() -> Fake {
        let mut r = Fake::default();
        r.add(MACHINE, "Notepad++", &[("DisplayName", "Notepad++ (64-bit x64)"), ("Publisher", "Notepad++ Team"), ("DisplayVersion", "8.6.9"), ("UninstallString", "\"C:\\Program Files\\Notepad++\\uninstall.exe\""), ("DisplayIcon", "C:\\Program Files\\Notepad++\\notepad++.exe,0"), ("InstallDate", "20261130"), ("InstallLocation", "\"C:\\Program Files\\Notepad++\\\"")]);
        r.dword(MACHINE, "Notepad++", "EstimatedSize", 12_000);
        // Not listed: a system component, an update, a key without a name.
        r.add(MACHINE, "Runtime", &[("DisplayName", "Runtime"), ("UninstallString", "x.exe")]);
        r.dword(MACHINE, "Runtime", "SystemComponent", 1);
        r.add(MACHINE, "KB1", &[("DisplayName", "Update for Runtime"), ("ParentKeyName", "Runtime")]);
        r.add(MACHINE, "KB2", &[("DisplayName", "Security Update"), ("ReleaseType", "Security Update")]);
        r.add(MACHINE, "Nameless", &[("UninstallString", "y.exe")]);
        // The 32-bit view: an MSI product whose UninstallString is /I.
        r.add(MACHINE32, "{23170F69-40C1-2702-2301-000001000000}", &[("DisplayName", "7-Zip 23.01"), ("UninstallString", "MsiExec.exe /I{23170F69-40C1-2702-2301-000001000000}")]);
        r.dword(MACHINE32, "{23170F69-40C1-2702-2301-000001000000}", "WindowsInstaller", 1);
        // The same program in both views (an installer that writes both).
        r.add(MACHINE32, "notepad++", &[("DisplayName", "Notepad++ (64-bit x64)"), ("UninstallString", "u.exe")]);
        // A 32-bit build beside the 64-bit one: another program.
        r.add(MACHINE32, "VLC media player", &[("DisplayName", "VLC media player (32-bit)"), ("UninstallString", "C:\\Program Files (x86)\\VideoLAN\\VLC\\uninstall.exe")]);
        r.add(MACHINE, "VLC media player", &[("DisplayName", "VLC media player"), ("UninstallString", "\"C:\\Program Files\\VideoLAN\\VLC\\uninstall.exe\"")]);
        // The user's own.
        r.add(USER, "NotepadNext", &[("DisplayName", "NotepadNext"), ("UninstallString", "C:\\Users\\ann\\AppData\\Local\\NotepadNext\\Uninstall.exe"), ("QuietUninstallString", "\"C:\\Users\\ann\\AppData\\Local\\NotepadNext\\Uninstall.exe\" /S")]);
        r
    }

    #[test]
    fn programs_come_from_both_views_of_the_machine_and_the_user() {
        let apps = list(&sample());
        let names: Vec<&str> = apps.iter().map(|a| a.name.as_str()).collect();
        assert_eq!(names, ["Notepad++ (64-bit x64)", "VLC media player", "VLC media player (32-bit)", "7-Zip 23.01", "NotepadNext"]);
        let npp = &apps[0];
        assert_eq!((npp.publisher.as_str(), npp.version.as_str(), npp.size_kb, npp.install_date.as_deref()), ("Notepad++ Team", "8.6.9", Some(12_000), Some("2026-11-30")));
        assert_eq!(npp.icon, Some(("C:\\Program Files\\Notepad++\\notepad++.exe".into(), 0)));
        assert_eq!(npp.location.as_deref(), Some("C:\\Program Files\\Notepad++"));
        assert!(npp.machine() && apps[3].msi && apps[3].view.wow32 && !apps[4].machine());
        assert_eq!(apps[4].path(), "Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\NotepadNext");
    }

    #[test]
    fn a_winget_portable_entry_tells_its_folder_and_kind() {
        // What winget 1.11 writes for a portable package (measured on
        // Windows Server 2025, #575): its own key under the user's
        // Uninstall, WinGetInstallerType "portable", InstallLocation.
        let mut r = Fake::default();
        let key = "jqlang.jq_Microsoft.Winget.Source_8wekyb3d8bbwe";
        r.add(USER, key, &[("WinGetPackageIdentifier", "jqlang.jq"), ("WinGetInstallerType", "portable"), ("DisplayName", "jq"), ("DisplayVersion", "1.8.1"), ("Publisher", "jqlang"), ("InstallLocation", "C:\\Users\\ann\\AppData\\Local\\Microsoft\\WinGet\\Packages\\jqlang.jq_Microsoft.Winget.Source_8wekyb3d8bbwe")]);
        let p = read(&r, USER, key).unwrap();
        assert_eq!(p.winget_type.as_deref(), Some("portable"));
        assert_eq!(p.location.as_deref(), Some("C:\\Users\\ann\\AppData\\Local\\Microsoft\\WinGet\\Packages\\jqlang.jq_Microsoft.Winget.Source_8wekyb3d8bbwe"));
        assert_eq!(list(&sample())[0].winget_type, None);
    }

    #[test]
    fn a_key_read_again_is_gone_when_the_uninstaller_removed_it() {
        let mut r = sample();
        assert!(read(&r, MACHINE, "Notepad++").is_some());
        r.keys.retain(|_, (p, _)| !p.ends_with("\\Notepad++"));
        assert!(read(&r, MACHINE, "Notepad++").is_none());
    }

    #[test]
    fn a_programs_icon_is_its_display_icon_else_its_uninstallers() {
        // The App Center's rows (#613): DisplayIcon as a path, as a path
        // with an index; none, so the uninstaller's icon; an MSI product
        // or a bare command: none, the list's default.
        let icon = |values: &[(&str, &str)]| {
            let values: Vec<(String, Value)> = values.iter().map(|(n, v)| (n.to_string(), Value::Text(v.to_string()))).collect();
            from_values("Key", &values, MACHINE).unwrap().icon_file()
        };
        let name = ("DisplayName", "App");
        assert_eq!(icon(&[name, ("DisplayIcon", "C:\\Program Files\\App\\app.exe"), ("UninstallString", "C:\\Program Files\\App\\uninst.exe")]), Some(("C:\\Program Files\\App\\app.exe".into(), 0)));
        assert_eq!(icon(&[name, ("DisplayIcon", "\"C:\\Program Files\\App\\app.exe\",-7")]), Some(("C:\\Program Files\\App\\app.exe".into(), -7)));
        assert_eq!(icon(&[name, ("DisplayIcon", "C:\\Program Files\\App\\app.exe,1")]), Some(("C:\\Program Files\\App\\app.exe".into(), 1)));
        assert_eq!(icon(&[name, ("UninstallString", "\"C:\\Program Files\\App\\uninst.exe\" /allusers")]), Some(("C:\\Program Files\\App\\uninst.exe".into(), 0)));
        assert_eq!(icon(&[name, ("UninstallString", "C:\\Program Files\\App\\Uninstall App.exe /S")]), Some(("C:\\Program Files\\App\\Uninstall App.exe".into(), 0)));
        assert_eq!(icon(&[name, ("QuietUninstallString", "\"C:\\Users\\ann\\App\\Uninstall.exe\" /S")]), Some(("C:\\Users\\ann\\App\\Uninstall.exe".into(), 0)), "only a quiet one");
        assert_eq!(icon(&[name, ("UninstallString", "MsiExec.exe /I{23170F69-40C1-2702-2301-000001000000}")]), None);
        assert_eq!(icon(&[name, ("UninstallString", "C:\\Windows\\System32\\msiexec.exe /x {X}")]), None);
        assert_eq!(icon(&[name, ("UninstallString", "uninst.exe")]), None, "not a full path");
        assert_eq!(icon(&[name, ("UninstallString", "rundll32.exe x.dll,Uninstall")]), None);
        assert_eq!(icon(&[name]), None);
    }

    #[test]
    fn commands_split_into_program_and_arguments() {
        assert_eq!(split_command("\"C:\\Program Files\\Notepad++\\uninstall.exe\""), ("C:\\Program Files\\Notepad++\\uninstall.exe".into(), String::new()));
        assert_eq!(split_command("\"C:\\A B\\u.exe\" /S _?=C:\\A B"), ("C:\\A B\\u.exe".into(), "/S _?=C:\\A B".into()));
        assert_eq!(split_command("C:\\Program Files (x86)\\VideoLAN\\VLC\\uninstall.exe /S"), ("C:\\Program Files (x86)\\VideoLAN\\VLC\\uninstall.exe".into(), "/S".into()));
        assert_eq!(split_command("MsiExec.exe /X{1}"), ("MsiExec.exe".into(), "/X{1}".into()));
        assert_eq!(split_command("C:\\x\\setup.exe.bak\\u.exe /x"), ("C:\\x\\setup.exe.bak\\u.exe".into(), "/x".into()));
        assert_eq!(split_command("rundll32 shell32,Foo"), ("rundll32".into(), "shell32,Foo".into()));
    }

    #[test]
    fn product_codes_are_found_in_keys_and_commands() {
        assert!(is_guid("{23170F69-40C1-2702-2301-000001000000}"));
        assert!(!is_guid("{23170F69-40C1-2702-2301-00000100000}") && !is_guid("Notepad++"));
        assert_eq!(product_code_in("MsiExec.exe /I{a}{23170f69-40c1-2702-2301-000001000000}").as_deref(), Some("{23170f69-40c1-2702-2301-000001000000}"));
        let mut p = from_values("Some Tool", &[("DisplayName".into(), Value::Text("Tool".into())), ("UninstallString".into(), Value::Text("MsiExec.exe /I{23170F69-40C1-2702-2301-000001000000}".into())), ("WindowsInstaller".into(), Value::Dword(1))], MACHINE).unwrap();
        assert_eq!(p.product_code().as_deref(), Some("{23170F69-40C1-2702-2301-000001000000}"));
        // Not a Windows Installer product: no product code, whatever is in its command.
        p.msi = false;
        assert_eq!(p.product_code(), None);
    }

    #[test]
    fn windows_installer_products_uninstall_with_msiexec_x() {
        let apps = list(&sample());
        let zip = apps.iter().find(|a| a.name.starts_with("7-Zip")).unwrap();
        let c = zip.uninstall_command(false).unwrap();
        assert_eq!(c.line(), "msiexec.exe /x {23170F69-40C1-2702-2301-000001000000}");
        assert!(c.elevate && c.msi && !c.quiet);
        let c = zip.uninstall_command(true).unwrap();
        assert_eq!(c.args, "/x {23170F69-40C1-2702-2301-000001000000} /quiet /norestart");
        assert!(c.quiet && zip.has_quiet());
    }

    #[test]
    fn programs_uninstall_with_their_registered_commands() {
        let apps = list(&sample());
        let npp = &apps[0];
        let c = npp.uninstall_command(true).unwrap();
        assert_eq!((c.program.as_str(), c.args.as_str(), c.elevate, c.quiet), ("C:\\Program Files\\Notepad++\\uninstall.exe", "", true, false), "no quiet uninstaller: the plain one");
        let next = &apps[4];
        let c = next.uninstall_command(true).unwrap();
        assert_eq!((c.program.as_str(), c.args.as_str(), c.elevate, c.quiet), ("C:\\Users\\ann\\AppData\\Local\\NotepadNext\\Uninstall.exe", "/S", false, true), "the user's own: no administrator");
        let c = next.uninstall_command(false).unwrap();
        assert_eq!((c.args.as_str(), c.quiet), ("", false));
        assert_eq!(c.line(), "C:\\Users\\ann\\AppData\\Local\\NotepadNext\\Uninstall.exe");
        let vlc32 = &apps[2];
        assert_eq!(vlc32.uninstall_command(false).unwrap().line(), "\"C:\\Program Files (x86)\\VideoLAN\\VLC\\uninstall.exe\"");
    }

    /// The kind of entries the real installers left in OTW in #514's VM run,
    /// both then uninstalled from the App Center with UAC: Notepad++ 8.9.9.1
    /// (32-bit, NSIS) and the Visual C++ 2015-2022 x64 runtime, a WiX Burn
    /// bundle whose uninstaller lives in C:\ProgramData\Package Cache\{GUID}
    /// and whose GUID-named key is not an MSI product.
    #[test]
    fn real_installers_entries_uninstall_quietly_with_an_administrator() {
        let mut r = Fake::default();
        r.add(MACHINE32, "Notepad++", &[("DisplayName", "Notepad++ (32-bit x86)"), ("Publisher", "Notepad++ Team"), ("DisplayVersion", "8.9.9.1"), ("UninstallString", "\"C:\\Program Files (x86)\\Notepad++\\uninstall.exe\""), ("QuietUninstallString", "\"C:\\Program Files (x86)\\Notepad++\\uninstall.exe\" /S")]);
        let bundle = "{d8bbe9f9-7c5b-42c6-b715-9ee898a2e515}";
        r.add(MACHINE32, bundle, &[("DisplayName", "Microsoft Visual C++ 2015-2022 Redistributable (x64) - 14.44.35211"), ("Publisher", "Microsoft Corporation"), ("DisplayVersion", "14.44.35211.0"), ("BundleCachePath", "C:\\ProgramData\\Package Cache\\{d8bbe9f9-7c5b-42c6-b715-9ee898a2e515}\\VC_redist.x64.exe"), ("UninstallString", "\"C:\\ProgramData\\Package Cache\\{d8bbe9f9-7c5b-42c6-b715-9ee898a2e515}\\VC_redist.x64.exe\"  /uninstall"), ("QuietUninstallString", "\"C:\\ProgramData\\Package Cache\\{d8bbe9f9-7c5b-42c6-b715-9ee898a2e515}\\VC_redist.x64.exe\" /uninstall /quiet")]);
        // The bundle's MSI packages hide themselves.
        r.add(MACHINE, "{0D3E9E15-DE7A-300B-96F1-B4AF12B96488}", &[("DisplayName", "Microsoft Visual C++ 2022 X64 Minimum Runtime - 14.44.35211"), ("UninstallString", "MsiExec.exe /I{0D3E9E15-DE7A-300B-96F1-B4AF12B96488}")]);
        r.dword(MACHINE, "{0D3E9E15-DE7A-300B-96F1-B4AF12B96488}", "SystemComponent", 1);
        let apps = list(&r);
        assert_eq!(apps.len(), 2);
        let npp = apps.iter().find(|a| a.key == "Notepad++").unwrap();
        let c = npp.uninstall_command(true).unwrap();
        assert_eq!((c.program.as_str(), c.args.as_str(), c.elevate, c.quiet, c.msi), ("C:\\Program Files (x86)\\Notepad++\\uninstall.exe", "/S", true, true, false));
        let vc = apps.iter().find(|a| a.key == bundle).unwrap();
        // A bundle's key is a GUID, but it is no Windows Installer product.
        assert_eq!(vc.product_code(), None);
        let c = vc.uninstall_command(true).unwrap();
        assert_eq!(c.program, "C:\\ProgramData\\Package Cache\\{d8bbe9f9-7c5b-42c6-b715-9ee898a2e515}\\VC_redist.x64.exe");
        assert_eq!((c.args.as_str(), c.elevate, c.quiet, c.msi), ("/uninstall /quiet", true, true, false));
        assert_eq!(c.line(), "\"C:\\ProgramData\\Package Cache\\{d8bbe9f9-7c5b-42c6-b715-9ee898a2e515}\\VC_redist.x64.exe\" /uninstall /quiet");
    }

    /// The entries NotepadNext 0.14's installer (NSIS with the MultiUser
    /// plug-in) leaves: for all users in the machine's 64-bit view, with
    /// `/allusers`; "For me" under the user's own key, in the user's
    /// folder, with `/currentuser` (#54). Settings' Apps page uninstalls
    /// each quietly with its command, the machine's with an administrator,
    /// the user's own without.
    #[test]
    fn notepadnexts_entries_for_everyone_and_for_one_user_uninstall_quietly_each_its_way() {
        let mut r = Fake::default();
        r.add(MACHINE, "NotepadNext", &[("DisplayName", "Notepad Next v0.14"), ("InstallLocation", "C:\\Program Files\\Notepad Next"), ("UninstallString", "\"C:\\Program Files\\Notepad Next\\uninstall.exe\" /allusers"), ("QuietUninstallString", "\"C:\\Program Files\\Notepad Next\\uninstall.exe\" /allusers /S")]);
        let everyone = list(&r);
        assert_eq!(everyone.len(), 1);
        let app = &everyone[0];
        assert!(app.machine() && !app.view.wow32 && app.name.starts_with("Notepad Next"));
        assert_eq!(app.location.as_deref(), Some("C:\\Program Files\\Notepad Next"));
        assert!(app.uninstall.as_deref().is_some_and(|u| u.contains("uninstall.exe")));
        assert!(app.quiet.as_deref().is_some_and(|q| q.ends_with("/allusers /S")));
        let c = app.uninstall_command(true).unwrap();
        assert_eq!((c.program.as_str(), c.args.as_str(), c.elevate, c.quiet, c.msi), ("C:\\Program Files\\Notepad Next\\uninstall.exe", "/allusers /S", true, true, false));
        assert_eq!(c.line(), "\"C:\\Program Files\\Notepad Next\\uninstall.exe\" /allusers /S");

        let mut r = Fake::default();
        r.add(USER, "NotepadNext", &[("DisplayName", "Notepad Next v0.14"), ("InstallLocation", "C:\\Users\\admin\\AppData\\Local\\Programs\\Notepad Next"), ("UninstallString", "\"C:\\Users\\admin\\AppData\\Local\\Programs\\Notepad Next\\uninstall.exe\" /currentuser"), ("QuietUninstallString", "\"C:\\Users\\admin\\AppData\\Local\\Programs\\Notepad Next\\uninstall.exe\" /currentuser /S")]);
        let mine = list(&r);
        assert_eq!(mine.len(), 1, "the user's alone: nothing of the machine's");
        let app = &mine[0];
        assert!(!app.machine());
        assert!(app.location.as_deref().is_some_and(|l| l.starts_with("C:\\Users\\admin\\")));
        let c = app.uninstall_command(true).unwrap();
        assert_eq!((c.program.as_str(), c.args.as_str(), c.elevate, c.quiet), ("C:\\Users\\admin\\AppData\\Local\\Programs\\Notepad Next\\uninstall.exe", "/currentuser /S", false, true));
    }

    #[test]
    fn programs_that_cannot_be_uninstalled_say_so() {
        let mut p = list(&sample()).remove(0);
        assert!(p.can_uninstall());
        p.no_remove = true;
        assert!(!p.can_uninstall() && p.uninstall_command(false).is_none());
        p.no_remove = false;
        p.uninstall = None;
        assert!(!p.can_uninstall() && p.uninstall_command(true).is_none());
        // Only a quiet one: that is what runs.
        p.quiet = Some("u.exe /S".into());
        assert_eq!(p.uninstall_command(false).unwrap().line(), "u.exe /S");
    }

    #[test]
    fn exit_codes_and_the_registry_decide_what_happened() {
        assert_eq!(exit_meaning(0, false), Exit::Success);
        assert_eq!(exit_meaning(3010, true), Exit::RestartNeeded);
        assert_eq!(exit_meaning(1602, true), Exit::Cancelled);
        assert_eq!(exit_meaning(1602, false), Exit::Failed(1602));
        assert_eq!(exit_meaning(1605, true), Exit::NotInstalled);
        assert_eq!(exit_meaning(1618, true), Exit::Busy);
        // Gone: removed, whatever the code (NSIS's first copy exits early).
        assert_eq!(verdict(Exit::Success, false), Verdict::Removed);
        assert_eq!(verdict(Exit::Failed(2), false), Verdict::Removed);
        assert_eq!(verdict(Exit::RestartNeeded, false), Verdict::RemovedRestart);
        // Still there: never "uninstalled".
        assert_eq!(verdict(Exit::Success, true), Verdict::StillListed);
        assert_eq!(verdict(Exit::Cancelled, true), Verdict::Cancelled);
        assert_eq!(verdict(Exit::Failed(1), true), Verdict::Failed(1));
        assert_eq!(verdict(Exit::Busy, true), Verdict::Busy);
        assert!(Verdict::RemovedRestart.removed() && !Verdict::StillListed.removed());
        assert_eq!(Verdict::Failed(5).message("VLC"), "The uninstaller of VLC failed (exit code 5); VLC is still installed.");
        assert!(Verdict::StillListed.message("VLC").contains("still installed"));
    }
}
