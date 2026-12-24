//! Updating several programs in one go, as the window's "Update all"
//! does: every installer is chosen and downloaded (and its SHA-256
//! checked) first, then the ones for the user alone run as they are and
//! the ones that need an administrator run together with one request for
//! those rights ([`System::run_elevated`]). Each step is reported, so the
//! window can show where every program is.

use crate::batch::BatchEvent;
use crate::download;
use crate::error::{Error, Result};
use crate::index::Package;
use crate::nested::Unpacked;
use crate::select::Preferences;
use crate::source::{Fetch, Source};
use crate::upgrade::{self, Elevated, Installed, InstalledApp, Launch, Planned, System};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

/// One program to update: `key` is the caller's name for it, given back in
/// every [`Progress`].
#[derive(Debug, Clone, PartialEq)]
pub struct Job {
    pub key: String,
    pub package: Package,
    pub previous: InstalledApp,
}

/// Where an update has got to.
#[derive(Debug)]
pub enum Progress {
    /// Reading its manifest and choosing the installer.
    Preparing {
        key: String,
    },
    Downloading {
        key: String,
        done: u64,
        total: Option<u64>,
    },
    /// Every byte is in; the download is being checked.
    Verifying {
        key: String,
    },
    /// Downloaded and checked; waiting for the other downloads.
    Downloaded {
        key: String,
    },
    /// Waiting for the user to allow the change (one request for all).
    WaitingForPermission {
        key: String,
    },
    Installing {
        key: String,
    },
    /// Its installer ended well; the others in its batch may still run.
    Ran {
        key: String,
    },
    /// Done, or failed (`Error::Cancelled` when it was cancelled before its
    /// installer started).
    Finished {
        key: String,
        result: Result<Installed>,
    },
}

impl Progress {
    pub fn key(&self) -> &str {
        match self {
            Progress::Preparing { key }
            | Progress::Downloading { key, .. }
            | Progress::Verifying { key }
            | Progress::Downloaded { key }
            | Progress::WaitingForPermission { key }
            | Progress::Installing { key }
            | Progress::Ran { key }
            | Progress::Finished { key, .. } => key,
        }
    }
}

struct Ready<'j> {
    job: &'j Job,
    planned: Planned,
    path: PathBuf,
    /// Its SHA-256, checked.
    sha256: String,
    /// How its installer runs; None for a portable program, whose files
    /// are put in place instead ([`crate::portable`]).
    launch: Option<Launch>,
    /// A zip's installer, unpacked beside the download.
    unpacked: Option<Unpacked>,
    code: Option<Result<u32>>,
}

impl Ready<'_> {
    /// Deletes the download and what was unpacked from it.
    fn remove_files(&self) {
        let _ = std::fs::remove_file(&self.path);
        if let Some(u) = &self.unpacked {
            u.remove();
        }
    }
}

/// Updates `jobs`, downloading into `dir`. `cancel` stops what has not
/// started installing yet.
pub fn update_all<F: Fetch>(
    src: &Source<F>,
    system: &mut dyn System,
    jobs: &[Job],
    prefs: &Preferences,
    dir: &Path,
    cancel: Option<&AtomicBool>,
    report: &mut dyn FnMut(Progress),
) {
    let cancelled = || cancel.is_some_and(|c| c.load(Ordering::Relaxed));
    let finish = |report: &mut dyn FnMut(Progress), job: &Job, result: Result<Installed>| {
        report(Progress::Finished {
            key: job.key.clone(),
            result,
        })
    };

    // 1. Choose and download every installer.
    let mut ready: Vec<Ready> = Vec::new();
    for job in jobs {
        if cancelled() {
            finish(report, job, Err(Error::Cancelled));
            continue;
        }
        let key = job.key.clone();
        report(Progress::Preparing { key: key.clone() });
        let planned = match upgrade::plan(src, &job.package, None, Some(&job.previous), prefs) {
            Ok(p) => p,
            Err(e) => {
                finish(report, job, Err(e));
                continue;
            }
        };
        if let Err(e) = std::fs::create_dir_all(dir) {
            finish(report, job, Err(e.into()));
            continue;
        }
        report(Progress::Downloading {
            key: key.clone(),
            done: 0,
            total: None,
        });
        let mut verifying = false;
        let done = download::download_cancellable(
            &src.fetch,
            &planned.installer,
            dir,
            &planned.fallback_name(),
            &mut |done, total| {
                if verifying {
                    return;
                }
                if total.is_some_and(|t| done >= t) {
                    verifying = true;
                    report(Progress::Verifying { key: key.clone() });
                } else {
                    report(Progress::Downloading {
                        key: key.clone(),
                        done,
                        total,
                    });
                }
            },
            cancel,
        );
        let done = match done {
            Ok(d) => d,
            Err(e) => {
                finish(report, job, Err(e));
                continue;
            }
        };
        let prepared = if planned.installer.is_portable() {
            Ok((None, None))
        } else {
            planned
                .prepare(&done.path, true)
                .map(|(launch, unpacked)| (Some(launch), unpacked))
        };
        match prepared {
            Ok((launch, unpacked)) => {
                report(Progress::Downloaded { key: key.clone() });
                ready.push(Ready {
                    job,
                    planned,
                    path: done.path,
                    sha256: done.sha256,
                    launch,
                    unpacked,
                    code: None,
                })
            }
            Err(e) => {
                let _ = std::fs::remove_file(&done.path);
                finish(report, job, Err(e));
            }
        }
    }

    // 2. Cancelled while downloading: nothing is installed.
    if cancelled() {
        for r in ready {
            r.remove_files();
            finish(report, r.job, Err(Error::Cancelled));
        }
        return;
    }

    // 3. Run them: the user's own first, each as it is; then the rest with
    // one request for an administrator's rights.
    // A portable program is the user's own (the App Center updates no
    // other) and has no installer: its files are replaced here.
    let (admin, own): (Vec<usize>, Vec<usize>) = (0..ready.len()).partition(|&i| {
        ready[i]
            .launch
            .as_ref()
            .is_some_and(|l| upgrade::needs_admin(l, Some(&ready[i].job.previous)))
    });
    for &i in &own {
        let r = &mut ready[i];
        report(Progress::Installing {
            key: r.job.key.clone(),
        });
        r.code = Some(match &r.launch {
            Some(launch) => system.run(launch),
            None => crate::portable::update(
                system,
                &mut crate::portable::RealFiles,
                &r.job.previous,
                &crate::portable::NewVersion {
                    installer: &r.planned.installer,
                    download: &r.path,
                    sha256: &r.sha256,
                    version: &r.planned.version,
                },
            )
            .map(|()| 0),
        });
    }
    if !admin.is_empty() {
        let items: Vec<Elevated> = admin
            .iter()
            .map(|&i| {
                let r = &ready[i];
                let launch = r
                    .launch
                    .clone()
                    .expect("only installers need an administrator");
                Elevated::new(&r.planned, Some(&r.job.previous), launch)
            })
            .collect();
        let mut codes: Vec<Option<Result<u32>>> = (0..admin.len()).map(|_| None).collect();
        let keys: Vec<String> = admin.iter().map(|&i| ready[i].job.key.clone()).collect();
        for key in &keys {
            report(Progress::WaitingForPermission { key: key.clone() });
        }
        let outcome = system.run_elevated(&items, dir, &mut |event| match event {
            // The helper checks its own copy of the installer.
            BatchEvent::Checking(n) if n < keys.len() => report(Progress::Verifying {
                key: keys[n].clone(),
            }),
            BatchEvent::Started(n) if n < keys.len() => report(Progress::Installing {
                key: keys[n].clone(),
            }),
            BatchEvent::Exited(n, code) if n < keys.len() => {
                codes[n] = Some(Ok(code));
                report(Progress::Ran {
                    key: keys[n].clone(),
                });
            }
            BatchEvent::Failed(n, why) if n < keys.len() => {
                codes[n] = Some(Err(Error::Launch(why)))
            }
            BatchEvent::Refused(n, why) if n < keys.len() => {
                codes[n] = Some(Err(Error::Untrusted(why)))
            }
            _ => {}
        });
        for (n, code) in codes.into_iter().enumerate() {
            ready[admin[n]].code = Some(match (code, &outcome) {
                (Some(c), _) => c,
                (None, Err(e)) => Err(e.duplicate()),
                (None, Ok(())) => Err(Error::Launch("the installer did not run".into())),
            });
        }
    }

    // 4. See what the registry says now.
    let apps = if ready.iter().any(|r| matches!(r.code, Some(Ok(_)))) {
        system.installed_apps()
    } else {
        Vec::new()
    };
    for r in ready {
        r.remove_files();
        let result = match r
            .code
            .unwrap_or_else(|| Err(Error::Launch("not run".into())))
        {
            Err(e) => Err(e),
            Ok(code) if !upgrade::succeeded(&r.planned.installer, code) => Err(Error::Installer {
                name: format!("{} {}", r.planned.id, r.planned.version),
                code,
            }),
            Ok(_) => Ok(Installed {
                id: r.planned.id.clone(),
                version: r.planned.version.clone(),
                app: upgrade::find_after(
                    &apps,
                    &r.job.package,
                    Some(&r.job.previous),
                    &r.planned.installer,
                ),
                repo: r.job.package.repo_id().map(String::from),
            }),
        };
        finish(report, r.job, result);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::source::tests::{temp_dir, FakeFetch, BASE};
    use crate::upgrade::tests::{app, mszip, npp_source};
    use crate::upgrade::Scope;
    use std::collections::HashMap;

    /// A machine whose installers change its registry, and that records
    /// how they were run.
    #[derive(Default)]
    struct Machine {
        apps: Vec<InstalledApp>,
        /// Installer file name → exit code and the program it leaves.
        installers: HashMap<String, (u32, Option<InstalledApp>)>,
        /// Run one by one (the user's own).
        direct: Vec<String>,
        /// Each request for an administrator's rights and what it ran.
        elevated: Vec<Vec<String>>,
        decline: bool,
        /// What the helper was told, and where the downloads were.
        plans: Vec<(Vec<crate::batch::PlanEntry>, PathBuf)>,
        /// Installers (file names) whose checked copy would not match.
        tampered: Vec<String>,
    }

    fn file_name(l: &Launch) -> String {
        Path::new(&l.program)
            .file_name()
            .unwrap()
            .to_string_lossy()
            .into_owned()
    }

    impl Machine {
        fn install(&mut self, l: &Launch) -> u32 {
            assert!(Path::new(&l.program).is_file(), "downloaded before it runs");
            let (code, becomes) = self.installers.get(&file_name(l)).cloned().unwrap();
            if let Some(a) = becomes {
                self.apps.retain(|x| !x.key.eq_ignore_ascii_case(&a.key));
                self.apps.push(a);
            }
            code
        }
    }

    impl System for Machine {
        fn installed_apps(&self) -> Vec<InstalledApp> {
            self.apps.clone()
        }
        fn run(&mut self, l: &Launch) -> Result<u32> {
            self.direct.push(file_name(l));
            Ok(self.install(l))
        }
        fn run_elevated(
            &mut self,
            items: &[Elevated],
            downloads: &Path,
            report: &mut dyn FnMut(BatchEvent),
        ) -> Result<()> {
            self.elevated
                .push(items.iter().map(|i| file_name(&i.launch)).collect());
            self.plans.push((
                items.iter().map(|i| i.entry.clone()).collect(),
                downloads.to_path_buf(),
            ));
            if self.decline {
                return Err(Error::Declined);
            }
            for (i, l) in items.iter().map(|i| &i.launch).enumerate() {
                report(BatchEvent::Checking(i));
                if self.tampered.contains(&file_name(l)) {
                    report(BatchEvent::Refused(i, "SHA-256 does not match".into()));
                    continue;
                }
                report(BatchEvent::Started(i));
                let code = self.install(l);
                report(BatchEvent::Exited(i, code));
            }
            Ok(())
        }
    }

    /// Adds "Example.Tool" 2.0, installed for the user alone.
    fn add_tool(src: &mut Source<FakeFetch>, installer: &[u8]) -> Package {
        let package = Package {
            id: "Example.Tool".into(),
            name: "Tool".into(),
            latest_version: "2.0".into(),
            hash: "abcdef0123".into(),
            ..Default::default()
        };
        src.fetch.files.insert(
            format!("{BASE}/packages/Example.Tool/abcdef01/versionData.mszyml"),
            mszip(b"sV: 1.0\nvD:\n- v: 2.0\n  rP: manifests/e/tool/2.0\n"),
        );
        let sha = crate::hash::sha256_hex(installer);
        src.fetch.files.insert(
            format!("{BASE}/manifests/e/tool/2.0"),
            format!(
                "PackageIdentifier: Example.Tool\nPackageVersion: '2.0'\nPackageName: Tool\nPublisher: Example\nInstallers:\n\
- Architecture: x64\n  InstallerType: inno\n  InstallerUrl: https://dl.test/tool-setup.exe\n  InstallerSha256: {sha}\n  ProductCode: Tool_is1\n  Scope: user\n"
            )
            .into_bytes(),
        );
        src.fetch
            .files
            .insert("https://dl.test/tool-setup.exe".into(), installer.to_vec());
        package
    }

    fn user_app(key: &str, version: &str) -> InstalledApp {
        InstalledApp {
            scope: Scope::User,
            ..app(key, "Tool", "Example", version)
        }
    }

    fn npp(version: &str) -> InstalledApp {
        app(
            "Notepad++",
            "Notepad++ (64-bit x64)",
            "Notepad++ Team",
            version,
        )
    }

    struct Run {
        events: Vec<String>,
        finished: Vec<(String, std::result::Result<Installed, String>)>,
    }

    fn run(
        src: &Source<FakeFetch>,
        m: &mut Machine,
        jobs: &[Job],
        dir: &Path,
        cancel: Option<&AtomicBool>,
    ) -> Run {
        let mut out = Run {
            events: Vec::new(),
            finished: Vec::new(),
        };
        update_all(
            src,
            m,
            jobs,
            &crate::select::x64_prefs(),
            dir,
            cancel,
            &mut |p| {
                let name = match &p {
                    Progress::Preparing { .. } => "preparing",
                    Progress::Downloading { .. } => "downloading",
                    Progress::Verifying { .. } => "verifying",
                    Progress::Downloaded { .. } => "downloaded",
                    Progress::WaitingForPermission { .. } => "waiting",
                    Progress::Installing { .. } => "installing",
                    Progress::Ran { .. } => "ran",
                    Progress::Finished { .. } => "finished",
                };
                let line = format!("{} {name}", p.key());
                if out.events.last() != Some(&line) {
                    out.events.push(line);
                }
                if let Progress::Finished { key, result } = p {
                    out.finished.push((key, result.map_err(|e| e.to_string())));
                }
            },
        );
        out
    }

    fn setup(tag: &str) -> (PathBuf, Source<FakeFetch>, Package, Package) {
        let dir = temp_dir(tag);
        let (mut src, npp_package) = npp_source(&dir.join("cache"), b"MZ npp 8.9.9.1");
        let tool = add_tool(&mut src, b"MZ tool 2.0");
        (dir, src, npp_package, tool)
    }

    fn jobs(npp_package: &Package, tool: &Package) -> Vec<Job> {
        vec![
            Job {
                key: "npp".into(),
                package: npp_package.clone(),
                previous: npp("8.9.8"),
            },
            Job {
                key: "tool".into(),
                package: tool.clone(),
                previous: user_app("Tool_is1", "1.0"),
            },
        ]
    }

    #[test]
    fn everything_downloads_first_then_admin_ones_share_one_request() {
        let (dir, src, npp_package, tool) = setup("update-all");
        let mut m = Machine {
            apps: vec![npp("8.9.8"), user_app("Tool_is1", "1.0")],
            ..Default::default()
        };
        m.installers
            .insert("npp.x64.exe".into(), (0, Some(npp("8.9.9.1"))));
        m.installers.insert(
            "tool-setup.exe".into(),
            (0, Some(user_app("Tool_is1", "2.0"))),
        );
        let r = run(
            &src,
            &mut m,
            &jobs(&npp_package, &tool),
            &dir.join("dl"),
            None,
        );
        assert_eq!(
            r.events,
            [
                "npp preparing",
                "npp downloading",
                "npp verifying",
                "npp downloaded",
                "tool preparing",
                "tool downloading",
                "tool verifying",
                "tool downloaded",
                // The user's own program needs nobody's permission.
                "tool installing",
                "npp waiting",
                // The elevated helper checks its own copy first.
                "npp verifying",
                "npp installing",
                "npp ran",
                "npp finished",
                "tool finished",
            ]
        );
        assert_eq!(m.direct, ["tool-setup.exe"]);
        // Notepad++ is for every user: it goes in the one elevated batch.
        assert_eq!(m.elevated, [vec!["npp.x64.exe".to_string()]]);
        for (_, result) in &r.finished {
            let done = result.as_ref().unwrap();
            assert!(done.app.is_some());
        }
        assert_eq!(r.finished[0].1.as_ref().unwrap().version, "8.9.9.1");
        assert_eq!(
            r.finished[1]
                .1
                .as_ref()
                .unwrap()
                .app
                .as_ref()
                .unwrap()
                .version,
            "2.0"
        );
        // The installers are deleted afterwards.
        assert_eq!(std::fs::read_dir(dir.join("dl")).unwrap().count(), 0);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn several_admin_updates_ask_once() {
        let (dir, src, npp_package, _) = setup("update-admin");
        let mut m = Machine::default();
        m.installers.insert("npp.x64.exe".into(), (0, None));
        m.installers.insert("npp.exe".into(), (0, None));
        let mut x86 = npp("8.9.8");
        x86.arch = Some(crate::manifest::Arch::X86);
        x86.key = "Notepad++ (x86)".into();
        let jobs = vec![
            Job {
                key: "a".into(),
                package: npp_package.clone(),
                previous: npp("8.9.8"),
            },
            Job {
                key: "b".into(),
                package: npp_package.clone(),
                previous: x86,
            },
        ];
        let r = run(&src, &mut m, &jobs, &dir.join("dl"), None);
        assert_eq!(m.elevated.len(), 1, "one request: {:?}", m.elevated);
        assert_eq!(m.elevated[0].len(), 2);
        assert!(m.direct.is_empty());
        assert!(
            r.finished.iter().all(|(_, res)| res.is_ok()),
            "{:?}",
            r.finished
        );
        // The helper is told packages, versions, programs and
        // architectures, and where the downloads are; nothing else.
        let entry = |key: &str, arch| crate::batch::PlanEntry {
            id: "Notepad++.Notepad++".into(),
            version: "8.9.9.1".into(),
            key: Some(key.into()),
            arch: Some(arch),
        };
        use crate::manifest::Arch;
        assert_eq!(
            m.plans,
            [(
                vec![
                    entry("Notepad++", Arch::X64),
                    entry("Notepad++ (x86)", Arch::X86)
                ],
                dir.join("dl")
            )]
        );
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn an_installer_changed_after_its_download_is_refused_alone() {
        let (dir, src, npp_package, _) = setup("update-tampered");
        let mut m = Machine::default();
        m.installers.insert("npp.x64.exe".into(), (0, None));
        m.installers.insert("npp.exe".into(), (0, None));
        m.tampered.push("npp.x64.exe".into());
        let mut x86 = npp("8.9.8");
        x86.arch = Some(crate::manifest::Arch::X86);
        x86.key = "Notepad++ (x86)".into();
        let jobs = vec![
            Job {
                key: "a".into(),
                package: npp_package.clone(),
                previous: npp("8.9.8"),
            },
            Job {
                key: "b".into(),
                package: npp_package.clone(),
                previous: x86,
            },
        ];
        let r = run(&src, &mut m, &jobs, &dir.join("dl"), None);
        assert!(
            matches!(&r.finished[0], (k, Err(e)) if k == "a" && e.starts_with("SHA-256")),
            "{:?}",
            r.finished
        );
        assert!(
            matches!(&r.finished[1], (k, Ok(_)) if k == "b"),
            "{:?}",
            r.finished
        );
        // Its copy is checked in the helper, after the request: the row
        // says so meanwhile.
        let at = |e: &str| r.events.iter().rposition(|x| x == e).unwrap();
        assert!(at("a verifying") > at("a waiting"), "{:?}", r.events);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn declining_fails_only_the_admin_ones_and_changes_nothing() {
        let (dir, src, npp_package, tool) = setup("update-decline");
        let mut m = Machine {
            apps: vec![npp("8.9.8"), user_app("Tool_is1", "1.0")],
            decline: true,
            ..Default::default()
        };
        m.installers
            .insert("npp.x64.exe".into(), (0, Some(npp("8.9.9.1"))));
        m.installers.insert(
            "tool-setup.exe".into(),
            (0, Some(user_app("Tool_is1", "2.0"))),
        );
        let r = run(
            &src,
            &mut m,
            &jobs(&npp_package, &tool),
            &dir.join("dl"),
            None,
        );
        let npp_result = &r.finished.iter().find(|(k, _)| k == "npp").unwrap().1;
        assert_eq!(
            npp_result.as_ref().unwrap_err(),
            &Error::Declined.to_string()
        );
        assert!(r
            .finished
            .iter()
            .find(|(k, _)| k == "tool")
            .unwrap()
            .1
            .is_ok());
        assert!(m.apps.iter().any(|a| a.version == "8.9.8"));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_failing_installer_and_a_bad_download_fail_alone() {
        let (dir, mut src, npp_package, tool) = setup("update-fail");
        // Tool's download is damaged on the way.
        src.fetch.files.insert(
            "https://dl.test/tool-setup.exe".into(),
            b"tampered".to_vec(),
        );
        let mut m = Machine::default();
        m.installers.insert("npp.x64.exe".into(), (2, None));
        let r = run(
            &src,
            &mut m,
            &jobs(&npp_package, &tool),
            &dir.join("dl"),
            None,
        );
        let get = |k: &str| {
            r.finished
                .iter()
                .find(|(key, _)| key == k)
                .unwrap()
                .1
                .clone()
        };
        assert!(get("npp").unwrap_err().contains("exit code 2"));
        assert!(get("tool").unwrap_err().contains("SHA-256"));
        // Only Notepad++ ran.
        assert!(m.direct.is_empty());
        assert_eq!(m.elevated, [vec!["npp.x64.exe".to_string()]]);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn cancelling_before_installing_installs_nothing() {
        let (dir, src, npp_package, tool) = setup("update-cancel");
        let mut m = Machine::default();
        let cancel = AtomicBool::new(true);
        let r = run(
            &src,
            &mut m,
            &jobs(&npp_package, &tool),
            &dir.join("dl"),
            Some(&cancel),
        );
        assert_eq!(r.finished.len(), 2);
        assert!(r
            .finished
            .iter()
            .all(|(_, res)| res.as_ref().unwrap_err() == "cancelled"));
        assert!(m.direct.is_empty() && m.elevated.is_empty());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn the_default_batch_runs_each_and_stops_when_declined() {
        struct Plain {
            ran: Vec<String>,
            answer: Vec<Result<u32>>,
        }
        impl System for Plain {
            fn installed_apps(&self) -> Vec<InstalledApp> {
                Vec::new()
            }
            fn run(&mut self, l: &Launch) -> Result<u32> {
                self.ran.push(l.program.clone());
                self.answer.remove(0)
            }
        }
        let l = |p: &str| Elevated {
            entry: crate::batch::PlanEntry {
                id: p.into(),
                version: "1".into(),
                key: None,
                arch: None,
            },
            launch: Launch {
                program: p.into(),
                args: String::new(),
                silent: true,
                elevate: false,
            },
        };
        let mut s = Plain {
            ran: Vec::new(),
            answer: vec![Ok(0), Err(Error::Launch("gone".into()))],
        };
        let mut events = Vec::new();
        s.run_elevated(&[l("a"), l("b")], Path::new("dl"), &mut |e| events.push(e))
            .unwrap();
        assert_eq!(
            events,
            [
                BatchEvent::Started(0),
                BatchEvent::Exited(0, 0),
                BatchEvent::Started(1),
                BatchEvent::Failed(1, "gone".into())
            ]
        );
        let mut s = Plain {
            ran: Vec::new(),
            answer: vec![Err(Error::Declined)],
        };
        assert!(matches!(
            s.run_elevated(&[l("a"), l("b")], Path::new("dl"), &mut |_| {}),
            Err(Error::Declined)
        ));
        assert_eq!(s.ran, ["a"], "not asked again for the second");
    }

    #[test]
    fn a_portable_program_is_updated_with_the_others() {
        let dir = temp_dir("update-all-portable");
        let mut src = crate::source::tests::fake_source(&dir.join("cache"));
        let sha = crate::hash::sha256_hex(b"MZ jq 1.8.2");
        let package = crate::upgrade::tests::add_package(
            &mut src,
            "jqlang.jq",
            "1.8.2",
            &format!("- Architecture: x64\n  InstallerType: portable\n  Commands:\n  - jq\n  InstallerUrl: https://dl.test/jq.exe\n  InstallerSha256: {sha}\n"),
            &[("https://dl.test/jq.exe", b"MZ jq 1.8.2".to_vec())],
        );
        let (mut m, location, _) = crate::portable::tests::jq_machine(&dir, b"MZ jq 1.8.1");
        let job = Job {
            key: "jq".into(),
            package,
            previous: m.apps[0].clone(),
        };
        let mut finished = Vec::new();
        update_all(
            &src,
            &mut m,
            &[job],
            &crate::select::x64_prefs(),
            &dir.join("dl"),
            None,
            &mut |p| {
                if let Progress::Finished { result, .. } = p {
                    finished.push(result.map(|i| i.version).map_err(|e| e.to_string()));
                }
            },
        );
        assert_eq!(finished, [Ok("1.8.2".to_string())]);
        assert_eq!(
            std::fs::read(location.join("jq.exe")).unwrap(),
            b"MZ jq 1.8.2"
        );
        assert_eq!(m.installed_apps()[0].version, "1.8.2");
        assert_eq!(std::fs::read_dir(dir.join("dl")).unwrap().count(), 0);
        std::fs::remove_dir_all(dir).unwrap();
    }
}
