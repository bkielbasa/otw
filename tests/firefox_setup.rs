//! Firefox's full installer, `Firefox Setup.exe`, installs Firefox and its
//! uninstaller takes it away again.
//!
//! The installer is a 7-Zip self-extractor (packed with UPX: it loads
//! MSVCRT.DLL and looks up its functions, `_acmdln` and `_EH_prolog`
//! among them) that unpacks an NSIS installer to a temporary folder and
//! runs it. That one checks the processor has SSE2, asks SHLWAPI's IsOS
//! whether it runs on a 64-bit system (it writes the 64-bit registry view
//! only then), looks for free keys of its shortcut log with ReadINIStr,
//! grants its folder to sandboxed processes (GetNamedSecurityInfo,
//! SetEntriesInAcl, SetNamedSecurityInfo), tags its shortcuts, runs
//! `firefox.exe --backgroundtask install` and the default browser agent,
//! and tries to send its ping through WinINet.
//!
//! The installer is not distributed with OTW. Put `Firefox Setup.exe` (the
//! full installer, win64, from https://www.mozilla.org/firefox/all/) in the
//! repository root or in `binaries/apps/` to run these tests.

#[path = "common/test_dir.rs"]
mod test_dir;

#[path = "common/stubs.rs"]
mod stubs;

use std::{cell::RefCell, fs, path::{Path, PathBuf}, rc::Rc};

use otw_vm::{vm::{NestedLauncher, Vm}, win32::{spawn::Leftovers, SharedState}};

const NAME: &str = "Firefox Setup.exe";

fn installer() -> Option<PathBuf> {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let found = [root.join(NAME), root.join("binaries/apps").join(NAME)].into_iter().find(|path| path.is_file());
    if found.is_none() {
        eprintln!("skipping: {NAME} is not present");
    }
    found
}

/// Run `program` (a path on drive C:) with `arguments`; its exit code.
fn run(program: &str, arguments: &str) -> u32 {
    run_then(program, arguments, Leftovers::Stop)
}

/// [`run`], with what it left running stopped or waited for
/// (`leftovers`, #762).
fn run_then(program: &str, arguments: &str, leftovers: Leftovers) -> u32 {
    let shared = Rc::new(RefCell::new(SharedState::default()));
    NestedLauncher::new().install(&shared);
    let command = format!("\"{program}\" {arguments}");
    let vm = Vm::from_drive(program.as_bytes(), command.as_bytes(), shared).unwrap();
    vm.run_then(leftovers).expect("exits cleanly").exit_code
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

fn string(path: &str, value: &str) -> Option<String> {
    let (_, data) = otw_vm::win32::registry::query(path, value)?;
    Some(String::from_utf8_lossy(data.strip_suffix(&[0]).unwrap_or(&data)).into_owned())
}

const MACHINE: &str = "HKEY_LOCAL_MACHINE\\SOFTWARE";

/// What an installation in `C:\Firefox` leaves: its files, and the keys
/// Windows and Firefox read.
fn assert_installed(drive: &Path) {
    let install = drive.join("Firefox");
    for file in ["firefox.exe", "xul.dll", "omni.ja", "browser/omni.ja", "uninstall/helper.exe"] {
        assert!(install.join(file).is_file(), "{file} was not installed");
    }
    // The shortcuts, where a drive without accounts keeps them.
    for shortcut in ["WINDOWS/Desktop/Firefox.lnk", "WINDOWS/Start Menu/Programs/Firefox.lnk"] {
        assert!(drive.join(shortcut).is_file(), "no shortcut {shortcut}");
    }
    // For the whole machine (it may write there): App Paths, the
    // Mozilla keys Firefox reads back.
    let app_paths = format!("{MACHINE}\\Microsoft\\Windows\\CurrentVersion\\App Paths\\firefox.exe");
    assert_eq!(string(&app_paths, "").as_deref(), Some("C:\\Firefox\\firefox.exe"));
    let version = string(&format!("{MACHINE}\\Mozilla\\Mozilla Firefox"), "CurrentVersion").expect("Mozilla's CurrentVersion");
    let main = format!("{MACHINE}\\Mozilla\\Mozilla Firefox\\{version}\\Main");
    assert_eq!(string(&main, "PathToExe").as_deref(), Some("C:\\Firefox\\firefox.exe"));
    // Settings' Apps page lists it, with its uninstaller.
    let apps = otw_vm::shell::apps::installed("HKEY_USERS\\.DEFAULT");
    let app = apps.iter().find(|a| a.name.starts_with("Mozilla Firefox")).expect("listed in Apps");
    assert!(app.machine && app.publisher == "Mozilla", "{app:?}");
    assert_eq!(app.program.uninstall.as_deref(), Some("\"C:\\Firefox\\uninstall\\helper.exe\""));
    // It can open web pages.
    let programs = otw_vm::win32::assoc::candidates(".html", "HKEY_USERS\\.DEFAULT");
    assert!(programs.iter().any(|h| h.name.contains("Firefox")), "{programs:?}");
}

#[test]
#[ignore = "runs a real installer; `make test-real`"]
fn firefox_installs_silently_and_uninstalls() {
    let Some(setup) = installer() else {
        return;
    };
    // Functions OTW lacks: stubbed, as on bare metal, and checked (#88).
    let _stubs = stubs::Watch::start();
    std::thread::spawn(|| {
        std::thread::sleep(std::time::Duration::from_secs(1800));
        eprintln!("the installer did not finish in 30 minutes");
        std::process::exit(1);
    });
    let drive = test_dir::TestDir::new("firefox");
    fs::create_dir_all(&drive).unwrap();
    std::env::set_var("OTW_DRIVE_C", &drive);
    std::env::set_var("OTW_IDLE_EXIT", "30");
    std::env::set_var("OTW_HOST_CLIPBOARD", "0");
    // Silent, into a folder of its own, without the maintenance service
    // (declined: nothing of it is installed).
    let arguments = "/S /InstallDirectoryPath=C:\\Firefox /MaintenanceService=false";
    let code = match std::env::var_os("FIREFOX_EXTRACTED") {
        // The installer's own unpacked files (`7z x "Firefox Setup.exe"`),
        // to skip the minutes the self-extractor takes on the emulated CPU.
        Some(unpacked) => {
            copy_dir(Path::new(&unpacked), &drive.join("TEMP/7zS"));
            run("C:\\TEMP\\7zS\\setup.exe", arguments)
        }
        None => {
            fs::copy(&setup, drive.join(NAME)).unwrap();
            run(&format!("C:\\{NAME}"), arguments)
        }
    };
    assert_eq!(code, 0);
    assert_installed(&drive);
    assert!(!drive.join("Program Files/Mozilla Maintenance Service").exists());
    assert!(!drive.join("Program Files (x86)/Mozilla Maintenance Service").exists());
    let apps = otw_vm::shell::apps::installed("HKEY_USERS\\.DEFAULT");
    assert!(!apps.iter().any(|a| a.name.contains("Maintenance Service")), "{apps:?}");

    // Its uninstaller, silently, as Settings' Apps page would run it.
    // NSIS's uninstaller goes on from a copy of itself in TEMP, after
    // helper.exe has ended: the run waits for it (#762).
    assert_eq!(run_then("C:\\Firefox\\uninstall\\helper.exe", "/S", Leftovers::Wait), 0);
    // Wait for it. It removes the files first and its
    // Uninstall key a while later, so wait for both. Before it deletes
    // anything it runs firefox.exe twice (its uninstall background tasks),
    // which on the emulated CPU of a busy machine can take minutes.
    let listed = || otw_vm::shell::apps::installed("HKEY_USERS\\.DEFAULT").iter().any(|a| a.name.starts_with("Mozilla Firefox"));
    for _ in 0..1800 {
        if !drive.join("Firefox/firefox.exe").exists() && !listed() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(500));
    }
    assert!(!drive.join("Firefox/firefox.exe").exists(), "firefox.exe is still there");
    assert!(!drive.join("WINDOWS/Desktop/Firefox.lnk").exists(), "the desktop shortcut is still there");
    let apps = otw_vm::shell::apps::installed("HKEY_USERS\\.DEFAULT");
    assert!(!apps.iter().any(|a| a.name.starts_with("Mozilla Firefox")), "{apps:?}");
    // NSIS's uninstaller runs from a copy of itself in TEMP and asks for
    // that copy and its folder to go at the next start (MoveFileEx with
    // MOVEFILE_DELAY_UNTIL_REBOOT, recorded in PendingFileRenameOperations
    // rather than in WININIT.INI). The next start carries them out (the
    // kernel does so before its desktop).
    let pending = || otw_vm::win32::pending_moves::pending().iter().map(|o| String::from_utf8_lossy(&o.from).into_owned()).collect::<Vec<_>>();
    for _ in 0..120 {
        if pending().iter().any(|p| p.ends_with("Un_A.exe")) {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(500));
    }
    assert!(pending().iter().any(|p| p.ends_with("Un_A.exe")), "{:?}", pending());
    assert!(!drive.join("WINDOWS/WININIT.INI").exists(), "NSIS fell back to WININIT.INI");
    let report = otw_vm::win32::pending_moves::carry_out();
    assert!(report.failed.is_empty(), "{report:?}");
    assert!(pending().is_empty());
    assert!(!drive.join("TEMP/~nsuA.tmp").exists(), "the uninstaller's copy is still there");
    assert!(!drive.join("Firefox/firefox.exe.moz-delete").exists());
    assert!(!drive.join("WINDOWS/WININIT.INI").exists());
    let _ = fs::remove_dir_all(&drive);
}

/// The bare-metal kernel's heap refuses a block too large to give, where
/// Linux would promise it: the runner here does too (#348).
#[global_allocator]
static HEAP: otw_vm::kernel::sized::TestHeap = otw_vm::kernel::sized::TestHeap;
