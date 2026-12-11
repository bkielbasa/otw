//! Firefox's default browser agent registers its daily task with the
//! Task Scheduler, and takes it away when Firefox is uninstalled (#73).
//!
//! Firefox's installer runs `default-browser-agent.exe register-task
//! <AUMID>` (which runs `firefox.exe --backgroundtask defaultagent
//! register-task <AUMID>`), its uninstaller `default-browser-agent.exe
//! uninstall <AUMID>`. Both drive `CLSID_TaskScheduler`'s ITaskService:
//! the task `\Mozilla\Firefox Default Browser Agent <AUMID>` must be
//! written where Windows keeps tasks, `C:\Windows\System32\Tasks`, and
//! be gone again afterwards, with its folder.
//!
//! Firefox is not distributed with OTW. The first test needs its program
//! folder (`binaries/apps/Mozilla Firefox`, or `OTW_FIREFOX_DIR`), the
//! second its full installer (`Firefox Setup.exe` in the repository root,
//! `binaries/apps/`, or named in `OTW_FIREFOX_SETUP`).

use std::{
    cell::RefCell,
    fs,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    rc::Rc,
    time::{Duration, Instant},
};

use otw_vm::{
    vm::{NestedLauncher, Vm},
    win32::SharedState,
};

#[path = "common/drive.rs"]
mod drive;

/// The token Firefox's installer passes for `C:\Program Files\Mozilla
/// Firefox` (a hash of the folder; any token will do).
const AUMID: &str = "308046B0AF4A39CB";

fn firefox() -> Option<PathBuf> {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let found = std::env::var_os("OTW_FIREFOX_DIR")
        .map(PathBuf::from)
        .into_iter()
        .chain([root.join("binaries/apps/Mozilla Firefox"), root.join("Mozilla Firefox")])
        .find(|dir| dir.join("default-browser-agent.exe").is_file());
    if found.is_none() {
        eprintln!("skipping: Firefox's program folder (with default-browser-agent.exe) is not present");
    }
    found
}

fn installer() -> Option<PathBuf> {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let found = std::env::var_os("OTW_FIREFOX_SETUP")
        .map(PathBuf::from)
        .into_iter()
        .chain([root.join("Firefox Setup.exe"), root.join("binaries/apps/Firefox Setup.exe")])
        .find(|path| path.is_file());
    if found.is_none() {
        eprintln!("skipping: Firefox Setup.exe is not present");
    }
    found
}

fn copy_dir(from: &Path, to: &Path) {
    fs::create_dir_all(to).unwrap();
    for entry in fs::read_dir(from).unwrap().flatten() {
        let target = to.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            copy_dir(&entry.path(), &target);
        } else {
            fs::copy(entry.path(), target).unwrap();
        }
    }
}

/// A folder's entry on the host, its name in any case (drive C: matches
/// names as Windows does).
fn entry(dir: &Path, name: &str) -> PathBuf {
    fs::read_dir(dir)
        .ok()
        .and_then(|d| d.flatten().find(|e| e.file_name().to_string_lossy().eq_ignore_ascii_case(name)))
        .map_or_else(|| dir.join(name), |e| e.path())
}

/// Where tasks are kept on `drive`: `C:\Windows\System32\Tasks\Mozilla`.
fn mozilla_tasks(drive: &Path) -> PathBuf {
    ["Windows", "System32", "Tasks", "Mozilla"].iter().fold(drive.to_path_buf(), |dir, name| entry(&dir, name))
}

/// The task's file on `drive`.
fn task_file(drive: &Path) -> PathBuf {
    mozilla_tasks(drive).join(format!("Firefox Default Browser Agent {AUMID}"))
}

fn task_xml(drive: &Path) -> Option<String> {
    let bytes = fs::read(task_file(drive)).ok()?;
    Some(otw_vm::win32::xml::decode(&bytes))
}

/// A folder of the test's own, removed when the test ends (passed or
/// failed).
struct Folder(PathBuf);

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// Run the agent with `arguments` in the headless runner on `drive`,
/// until `done` or four minutes; whether `done` came.
///
/// The agent's environment is the test's own, not what the other test of
/// this file set for its in-process run: `OTW_IDLE_EXIT` there would end
/// the agent's Firefox whenever its message loop sat idle for a few
/// rounds (#191). It runs as it would on Windows, until it ends.
fn agent(drive: &Path, arguments: &str, log: &str, done: impl Fn() -> bool) -> bool {
    let log = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(log);
    let mut child = Command::new(env!("CARGO_BIN_EXE_otw-vm"))
        .arg("--run")
        .arg(drive.join("Program Files/Mozilla Firefox/default-browser-agent.exe"))
        .args(["--args", arguments])
        .env_remove("OTW_IDLE_EXIT")
        .env("OTW_DRIVE_C", drive)
        .env("OTW_HOST_CLIPBOARD", "0")
        .env("OTW_STUB_MISSING", "1")
        .env("OTW_TRACE_COM", "1")
        .stdout(Stdio::null())
        .stderr(fs::File::create(&log).unwrap())
        .spawn()
        .expect("otw-vm starts");
    let started = Instant::now();
    let mut ok = false;
    while started.elapsed() < Duration::from_secs(240) {
        if done() {
            ok = true;
            break;
        }
        if child.try_wait().unwrap().is_some() {
            ok = done();
            break;
        }
        std::thread::sleep(Duration::from_millis(500));
    }
    let ended = child.try_wait().ok().flatten();
    let _ = child.kill();
    let _ = child.wait();
    if !ok {
        // Where the agent stopped: a run that ended, or one still going
        // after four minutes (hung: #191).
        let text = fs::read_to_string(&log).unwrap_or_default();
        let tail: Vec<&str> = text.lines().filter(|l| !l.starts_with("WARNING: Your register")).collect();
        eprintln!(
            "the agent {} after {:?}; the end of {}:\n{}",
            ended.map_or("was still running".to_string(), |s| format!("ended ({s})")),
            started.elapsed(),
            log.display(),
            tail[tail.len().saturating_sub(15)..].join("\n")
        );
    }
    ok
}

#[test]
#[ignore = "runs Firefox's default browser agent; `make test-real`"]
fn firefox_default_browser_agent_registers_and_removes_its_task() {
    let Some(folder) = firefox() else {
        return;
    };
    let drive = Folder(std::env::temp_dir().join(format!("otw-firefox-tasks-{}", std::process::id())));
    let drive = &drive.0;
    let _ = fs::remove_dir_all(drive);
    copy_dir(&folder, &drive.join("Program Files/Mozilla Firefox"));

    assert!(agent(drive, &format!("register-task {AUMID}"), "firefox_tasks_register.log", || task_xml(drive).is_some()), "no task was registered");
    let xml = task_xml(drive).unwrap();
    eprintln!("{xml}");
    assert!(xml.contains("<CalendarTrigger>") && xml.contains("<DaysInterval>1</DaysInterval>"), "a daily trigger");
    assert!(xml.contains("default-browser-agent.exe</Command>"), "it runs the agent");
    assert!(xml.contains(&format!("<Arguments>do-task &quot;{AUMID}&quot;</Arguments>")));
    assert!(xml.contains("<Author>Mozilla</Author>"));
    assert!(xml.contains("<StartWhenAvailable>true</StartWhenAvailable>"));

    let gone = || !task_file(drive).exists() && !mozilla_tasks(drive).exists();
    assert!(agent(drive, &format!("uninstall {AUMID}"), "firefox_tasks_uninstall.log", gone), "the task (or its folder) is still there");
}

/// Run `program` (a path on drive C:) with `arguments` in this process;
/// its exit code.
fn run(program: &str, arguments: &str) -> u32 {
    let shared = Rc::new(RefCell::new(SharedState::default()));
    NestedLauncher::new().install(&shared);
    let command = format!("\"{program}\" {arguments}");
    let vm = Vm::from_drive(program.as_bytes(), command.as_bytes(), shared).unwrap();
    vm.run().expect("exits cleanly").exit_code
}

#[test]
#[ignore = "runs a real installer; `make test-real`"]
fn firefox_installer_registers_its_task_and_uninstaller_removes_it() {
    let Some(setup) = installer() else {
        return;
    };
    std::thread::spawn(|| {
        std::thread::sleep(Duration::from_secs(2400));
        eprintln!("the installer did not finish in 40 minutes");
        std::process::exit(1);
    });
    // The process's own drive C: (OTW_DRIVE_C), removed as it exits.
    let drive = drive::own("firefox-setup-tasks").to_path_buf();
    std::env::set_var("OTW_IDLE_EXIT", "30");
    std::env::set_var("OTW_HOST_CLIPBOARD", "0");
    fs::copy(&setup, drive.join("Firefox Setup.exe")).unwrap();
    assert_eq!(run("C:\\Firefox Setup.exe", "/S /MaintenanceService=false"), 0);
    // The installer registers the task through the agent, which may
    // still be going when the installer ends.
    let registered = || fs::read_dir(mozilla_tasks(&drive)).map(|d| d.flatten().any(|e| e.file_name().to_string_lossy().starts_with("Firefox Default Browser Agent "))).unwrap_or(false);
    for _ in 0..600 {
        if registered() {
            break;
        }
        std::thread::sleep(Duration::from_millis(500));
    }
    assert!(registered(), "no task under {}", mozilla_tasks(&drive).display());

    assert_eq!(run("C:\\Program Files\\Mozilla Firefox\\uninstall\\helper.exe", "/S"), 0);
    // NSIS's uninstaller goes on from a copy of itself after helper.exe
    // ended; it runs the agent's uninstall early on.
    for _ in 0..1800 {
        if !mozilla_tasks(&drive).exists() {
            break;
        }
        std::thread::sleep(Duration::from_millis(500));
    }
    assert!(!mozilla_tasks(&drive).exists(), "the task's folder is still there");
}

/// The bare-metal kernel's heap refuses a block too large to give, where
/// Linux would promise it: the runner here does too (#348).
#[global_allocator]
static HEAP: otw_vm::kernel::sized::TestHeap = otw_vm::kernel::sized::TestHeap;
