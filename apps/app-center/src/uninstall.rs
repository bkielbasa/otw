//! What is installed, and uninstalling it (the Installed page).
//!
//! The list is the one Settings → Apps shows: [`installed_programs`] reads
//! the uninstall keys of both registry views and the user's, the same
//! crate OTW's shell lists them with. Each program is matched to its
//! package where the App Center can tell ([`entries`]: what it installed
//! itself, then winget's product-code and name rules, as for updates).
//!
//! Uninstalling ([`uninstall`]) runs the command the program registered
//! ([`installed_programs::Program::uninstall_command`]: its quiet
//! uninstaller when it has one, Windows Installer products through
//! `msiexec /x`), with an administrator's rights only for a program
//! installed for everyone. The command is read from the registry again just
//! before it runs. The elevation prompt names the uninstaller itself, and
//! the machine's uninstall keys only administrators can write: the App
//! Center elevates nothing it chose. Then it waits for the program's key to
//! go, since an uninstaller ending is not the program being gone
//! ([`installed_programs::verdict`]), and drops what it recorded of it.

use crate::error::{Error, Result};
use crate::index::Index;
use crate::manifest::Arch;
use crate::upgrade::{InstalledApp, Launch, MatchedBy, Matcher, Scope, State};
use installed_programs::{exit_meaning, verdict, Command, Program, Registry, Verdict, View};

impl From<&Program> for InstalledApp {
    fn from(p: &Program) -> InstalledApp {
        InstalledApp {
            key: p.key.clone(),
            name: p.name.clone(),
            publisher: p.publisher.clone(),
            version: p.version.clone(),
            scope: match p.scope() {
                installed_programs::Scope::Machine => Scope::Machine,
                installed_programs::Scope::User => Scope::User,
            },
            arch: p.view.wow32.then_some(Arch::X86),
            msi: p.msi,
            uninstall: p.uninstall.clone(),
            icon: p.icon_file(),
            location: p.location.clone(),
            portable: p.winget_type.as_deref() == Some("portable"),
        }
    }
}

/// The registry view of a program the updater knows by scope and
/// architecture.
pub fn view_of(scope: Scope, arch: Option<&Arch>) -> View {
    let [machine, machine32, user] = installed_programs::VIEWS;
    match (scope, arch) {
        (Scope::User, _) => user,
        (Scope::Machine, Some(Arch::X86)) => machine32,
        (Scope::Machine, _) => machine,
    }
}

/// An installed program and its package, as the Installed page lists it.
#[derive(Debug, Clone, PartialEq)]
pub struct Entry {
    pub program: Program,
    /// The package it was matched to, and how.
    pub package: Option<(String, MatchedBy)>,
}

impl Entry {
    /// The App Center installed it (and noted its key).
    pub fn from_app_center(&self) -> bool {
        matches!(self.package, Some((_, MatchedBy::Recorded)))
    }

    /// What the page and its actions call it: its key and view, which one
    /// program has alone.
    pub fn id(&self) -> String {
        program_id(&self.program)
    }
}

/// A program's name for actions: its view's path and its key.
pub fn program_id(p: &Program) -> String {
    format!("{:?}\\{}", p.view.hive, p.path())
}

/// The installed programs with their packages (when there is an index),
/// sorted by name.
pub fn entries(programs: Vec<Program>, index: Option<&Index>, state: &State) -> Vec<Entry> {
    let matcher = index.map(Matcher::new);
    let mut out: Vec<Entry> = programs
        .into_iter()
        .map(|program| {
            let package = matcher
                .as_ref()
                .and_then(|m| m.find(&InstalledApp::from(&program), state))
                .map(|(p, by)| (p.id.clone(), by));
            Entry { program, package }
        })
        .collect();
    out.sort_by(|a, b| {
        a.program
            .name
            .to_lowercase()
            .cmp(&b.program.name.to_lowercase())
    });
    out
}

/// Forgets what the App Center recorded of the program under `key`; true
/// when there was something.
pub fn forget(state: &mut State, key: &str) -> bool {
    let before = state.records.len();
    state.records.retain(|r| !r.key.eq_ignore_ascii_case(key));
    state.records.len() != before
}

/// Forgets the records of programs no longer installed (uninstalled from
/// Settings, or by their own uninstallers); true when it changed anything.
pub fn forget_gone(state: &mut State, programs: &[Program]) -> bool {
    let before = state.records.len();
    state
        .records
        .retain(|r| programs.iter().any(|p| p.key.eq_ignore_ascii_case(&r.key)));
    state.records.len() != before
}

/// How long to wait for a program's key to go after its uninstaller said
/// it worked (an NSIS uninstaller's first copy exits at once, and the
/// copy it started does the work), and after it said it did not.
pub const WAIT_GONE_MS: u64 = 120_000;
pub const WAIT_GONE_FAILED_MS: u64 = 3_000;
/// How often to look.
pub const POLL_MS: u64 = 500;

/// Where uninstalling is.
#[derive(Debug, Clone, PartialEq)]
pub enum Step {
    /// The uninstaller is running (`elevate`: Windows asks for an
    /// administrator's permission first).
    Running { elevate: bool, quiet: bool },
    /// It ended; waiting for the program to leave the list.
    Checking,
}

/// What uninstalling needs from the system.
pub trait Host {
    fn registry(&self) -> &dyn Registry;
    /// Runs it (elevated when asked) and waits; its exit code.
    /// [`Error::Declined`] when the user said no to the elevation.
    fn run(&mut self, launch: &Launch) -> Result<u32>;
    fn sleep(&mut self, ms: u64);
}

/// The launch for an uninstall command.
pub fn launch(command: &Command) -> Launch {
    Launch {
        program: command.program.clone(),
        args: command.args.clone(),
        silent: command.quiet,
        elevate: command.elevate,
    }
}

/// Uninstalls `program` (`quiet`: without questions where it can), as its
/// key says now, and tells what came of it.
pub fn uninstall(
    host: &mut dyn Host,
    program: &Program,
    quiet: bool,
    report: &mut dyn FnMut(Step),
) -> Result<Verdict> {
    let Some(now) = installed_programs::read(host.registry(), program.view, &program.key) else {
        return Ok(Verdict::Removed);
    };
    let command = now.uninstall_command(quiet).ok_or_else(|| {
        Error::Unsupported(format!("{} did not register how to uninstall it", now.name))
    })?;
    report(Step::Running {
        elevate: command.elevate,
        quiet: command.quiet,
    });
    let code = host.run(&launch(&command))?;
    let exit = exit_meaning(code, command.msi);
    report(Step::Checking);
    let still = |host: &mut dyn Host| {
        installed_programs::read(host.registry(), program.view, &program.key).is_some()
    };
    let wait = match exit {
        installed_programs::Exit::Success | installed_programs::Exit::RestartNeeded => {
            WAIT_GONE_MS
        }
        _ => WAIT_GONE_FAILED_MS,
    };
    let mut waited = 0;
    let mut listed = still(host);
    while listed && waited < wait {
        host.sleep(POLL_MS);
        waited += POLL_MS;
        listed = still(host);
    }
    Ok(verdict(exit, listed))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::upgrade::Record;
    use installed_programs::{Hive, Value, VIEWS};
    use std::cell::RefCell;
    use std::collections::BTreeMap;

    /// A registry in memory: (hive, path) → values.
    #[derive(Default)]
    pub struct FakeRegistry {
        /// (hive, path in lower case) → (the path as written, values).
        pub keys: RefCell<BTreeMap<(String, String), (String, Vec<(String, Value)>)>>,
    }

    fn hive(h: Hive) -> String {
        format!("{h:?}")
    }

    impl FakeRegistry {
        pub fn add(&self, view: View, key: &str, values: &[(&str, &str)]) {
            let values = values
                .iter()
                .map(|(n, v)| (n.to_string(), Value::Text(v.to_string())))
                .collect();
            let path = format!("{}\\{key}", view.path);
            self.keys
                .borrow_mut()
                .insert((hive(view.hive), path.to_lowercase()), (path, values));
        }

        pub fn remove(&self, view: View, key: &str) {
            self.keys
                .borrow_mut()
                .remove(&(hive(view.hive), format!("{}\\{key}", view.path).to_lowercase()));
        }
    }

    impl Registry for FakeRegistry {
        fn subkeys(&self, h: Hive, path: &str) -> Vec<String> {
            let prefix = format!("{}\\", path.to_lowercase());
            self.keys
                .borrow()
                .iter()
                .filter(|((kh, p), _)| *kh == hive(h) && p.starts_with(&prefix))
                .map(|(_, (full, _))| full[prefix.len()..].to_string())
                .collect()
        }

        fn values(&self, h: Hive, path: &str) -> Vec<(String, Value)> {
            self.keys
                .borrow()
                .get(&(hive(h), path.to_lowercase()))
                .map(|(_, v)| v.clone())
                .unwrap_or_default()
        }
    }

    /// Runs nothing: notes the launches, answers with `codes` and removes
    /// the key after `gone_after` looks.
    struct FakeHost {
        registry: FakeRegistry,
        launches: Vec<Launch>,
        code: Result<u32>,
        /// Looks at the registry until the uninstaller's work shows
        /// (None: never).
        gone_after_sleeps: Option<u32>,
        sleeps: u32,
        remove: Option<(View, String)>,
    }

    impl FakeHost {
        fn new(code: Result<u32>, gone_after_sleeps: Option<u32>) -> FakeHost {
            FakeHost {
                registry: FakeRegistry::default(),
                launches: Vec::new(),
                code,
                gone_after_sleeps,
                sleeps: 0,
                remove: None,
            }
        }

        fn maybe_remove(&mut self) {
            if self.gone_after_sleeps.is_some_and(|n| self.sleeps >= n) {
                if let Some((view, key)) = &self.remove {
                    self.registry.remove(*view, key);
                }
            }
        }
    }

    impl Host for FakeHost {
        fn registry(&self) -> &dyn Registry {
            &self.registry
        }

        fn run(&mut self, launch: &Launch) -> Result<u32> {
            self.launches.push(launch.clone());
            self.maybe_remove();
            self.code.as_ref().map(|c| *c).map_err(|e| e.duplicate())
        }

        fn sleep(&mut self, _ms: u64) {
            self.sleeps += 1;
            self.maybe_remove();
        }
    }

    const NPP: &[(&str, &str)] = &[
        ("DisplayName", "Notepad++ (64-bit x64)"),
        ("Publisher", "Notepad++ Team"),
        ("DisplayVersion", "8.6.9"),
        (
            "UninstallString",
            "\"C:\\Program Files\\Notepad++\\uninstall.exe\"",
        ),
    ];

    fn host_with_npp(code: Result<u32>, gone: Option<u32>) -> (FakeHost, Program) {
        let mut host = FakeHost::new(code, gone);
        host.registry.add(VIEWS[0], "Notepad++", NPP);
        host.remove = Some((VIEWS[0], "Notepad++".into()));
        let program = installed_programs::list(&host.registry).remove(0);
        (host, program)
    }

    #[test]
    fn an_nsis_uninstaller_that_returns_at_once_is_waited_for() {
        // The first copy exits 0 at once; the key goes three looks later.
        let (mut host, program) = host_with_npp(Ok(0), Some(3));
        let mut steps = Vec::new();
        let v = uninstall(&mut host, &program, true, &mut |s| steps.push(s)).unwrap();
        assert_eq!(v, Verdict::Removed);
        assert_eq!(host.sleeps, 3);
        assert_eq!(
            host.launches,
            [Launch {
                program: "C:\\Program Files\\Notepad++\\uninstall.exe".into(),
                args: String::new(),
                silent: false,
                elevate: true,
            }]
        );
        assert_eq!(
            steps,
            [
                Step::Running {
                    elevate: true,
                    quiet: false
                },
                Step::Checking
            ]
        );
    }

    #[test]
    fn a_program_still_listed_is_not_called_uninstalled() {
        let (mut host, program) = host_with_npp(Ok(0), None);
        let v = uninstall(&mut host, &program, false, &mut |_| {}).unwrap();
        assert_eq!(v, Verdict::StillListed);
        assert_eq!(host.sleeps as u64, WAIT_GONE_MS / POLL_MS);
        // A failure is not waited for as long.
        let (mut host, program) = host_with_npp(Ok(2), None);
        assert_eq!(
            uninstall(&mut host, &program, false, &mut |_| {}).unwrap(),
            Verdict::Failed(2)
        );
        assert_eq!(host.sleeps as u64, WAIT_GONE_FAILED_MS / POLL_MS);
    }

    #[test]
    fn declining_the_administrators_permission_changes_nothing() {
        let (mut host, program) = host_with_npp(Err(Error::Declined), Some(0));
        assert!(matches!(
            uninstall(&mut host, &program, false, &mut |_| {}),
            Err(Error::Declined)
        ));
    }

    #[test]
    fn the_command_is_read_again_before_it_runs() {
        let (mut host, program) = host_with_npp(Ok(0), Some(0));
        // Since it was listed, an update registered a quiet uninstaller.
        let mut values = NPP.to_vec();
        values.push((
            "QuietUninstallString",
            "\"C:\\Program Files\\Notepad++\\uninstall.exe\" /S",
        ));
        host.registry.add(VIEWS[0], "Notepad++", &values);
        uninstall(&mut host, &program, true, &mut |_| {}).unwrap();
        assert_eq!(host.launches[0].args, "/S");
        assert!(host.launches[0].silent);
        // Gone already: nothing runs.
        let (mut host, program) = host_with_npp(Ok(0), Some(0));
        host.registry.remove(VIEWS[0], "Notepad++");
        assert_eq!(
            uninstall(&mut host, &program, true, &mut |_| {}).unwrap(),
            Verdict::Removed
        );
        assert!(host.launches.is_empty());
    }

    #[test]
    fn windows_installer_products_and_the_users_programs() {
        let mut host = FakeHost::new(Ok(1602), None);
        let code = "{23170F69-40C1-2702-2301-000001000000}";
        host.registry.add(
            VIEWS[1],
            code,
            &[
                ("DisplayName", "7-Zip 23.01"),
                ("UninstallString", "MsiExec.exe /I{23170F69-40C1-2702-2301-000001000000}"),
                ("WindowsInstaller", "1"),
            ],
        );
        host.registry.add(
            VIEWS[2],
            "NotepadNext",
            &[
                ("DisplayName", "NotepadNext"),
                ("UninstallString", "C:\\Users\\ann\\AppData\\Local\\NotepadNext\\Uninstall.exe"),
            ],
        );
        let list = installed_programs::list(&host.registry);
        let zip = list.iter().find(|p| p.msi).unwrap();
        // Windows Installer's "cancelled": still installed, and said so.
        let v = uninstall(&mut host, zip, true, &mut |_| {}).unwrap();
        assert_eq!(v, Verdict::Cancelled);
        assert_eq!(
            (host.launches[0].program.as_str(), host.launches[0].args.as_str(), host.launches[0].elevate),
            ("msiexec.exe", "/x {23170F69-40C1-2702-2301-000001000000} /quiet /norestart", true)
        );
        let next = list.iter().find(|p| p.name == "NotepadNext").unwrap();
        host.code = Ok(0);
        host.gone_after_sleeps = Some(0);
        host.remove = Some((VIEWS[2], "NotepadNext".into()));
        assert_eq!(uninstall(&mut host, next, true, &mut |_| {}).unwrap(), Verdict::Removed);
        assert!(!host.launches[1].elevate, "the user's own: no administrator");
    }

    #[test]
    fn records_are_dropped_with_the_program() {
        let mut state = State::default();
        state.record("Notepad++.Notepad++", "8.6.9", "Notepad++");
        state.record("VideoLAN.VLC", "3.0.21", "VLC media player");
        assert!(forget(&mut state, "notepad++"));
        assert!(!forget(&mut state, "notepad++"));
        assert_eq!(
            state.records,
            [Record {
                id: "VideoLAN.VLC".into(),
                version: "3.0.21".into(),
                key: "VLC media player".into(),
                repo: String::new(),
            }]
        );
        // Uninstalled elsewhere (Settings → Apps): forgotten when listed.
        assert!(forget_gone(&mut state, &[]));
        assert!(state.records.is_empty());
    }

    #[test]
    fn the_updater_sees_the_same_programs() {
        let host = host_with_npp(Ok(0), None).0;
        host.registry.add(
            VIEWS[1],
            "VLC media player",
            &[("DisplayName", "VLC media player"), ("UninstallString", "u.exe")],
        );
        let apps: Vec<InstalledApp> = installed_programs::list(&host.registry)
            .iter()
            .map(InstalledApp::from)
            .collect();
        assert_eq!(apps[0].key, "Notepad++");
        assert_eq!((apps[0].scope, apps[0].arch.clone()), (Scope::Machine, None));
        assert_eq!((apps[1].scope, apps[1].arch.clone()), (Scope::Machine, Some(Arch::X86)));
        assert_eq!(view_of(apps[1].scope, apps[1].arch.as_ref()), VIEWS[1]);
        assert_eq!(view_of(Scope::User, None), VIEWS[2]);
    }

    #[test]
    fn entries_are_matched_and_sorted() {
        let host = host_with_npp(Ok(0), None).0;
        host.registry.add(
            VIEWS[2],
            "abc",
            &[("DisplayName", "abc tool"), ("UninstallString", "u.exe")],
        );
        let mut state = State::default();
        state.record("Notepad++.Notepad++", "8.6.9", "Notepad++");
        let index = Index::from_sqlite(
            &std::fs::read(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/index.db"))
                .unwrap(),
        )
        .unwrap();
        let list = entries(installed_programs::list(&host.registry), Some(&index), &state);
        assert_eq!(list[0].program.name, "abc tool");
        assert_eq!(list[0].package, None);
        assert_eq!(
            list[1].package,
            Some(("Notepad++.Notepad++".into(), MatchedBy::Recorded))
        );
        assert!(list[1].from_app_center() && !list[0].from_app_center());
        assert_eq!(
            list[1].id(),
            "LocalMachine\\SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\Notepad++"
        );
        // Without an index: listed all the same, without packages.
        let list = entries(installed_programs::list(&host.registry), None, &state);
        assert!(list.iter().all(|e| e.package.is_none()) && list.len() == 2);
    }
}
