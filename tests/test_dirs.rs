//! The tests' temporary folders (`tests/common/test_dir.rs`, #747): gone
//! when the test ends, passed, panicked or ended by `process::exit` (a
//! timeout, a script's `q`), kept only with `OTW_KEEP_TEST_DIRS=1`, and
//! those of killed processes swept by a later one. h13's /tmp filled with
//! 291 folders of failed and stopped real-program tests (25 GB).

#[path = "common/test_dir.rs"]
mod test_dir;

use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
    time::Duration,
};

use test_dir::TestDir;

/// Set for a child run of this binary: what its test does.
const MODE: &str = "OTW_TEST_DIRS_CHILD";

/// A folder with something in it, as a test leaves its drive.
fn fill(dir: &Path) {
    fs::create_dir_all(dir.join("TEMP")).unwrap();
    fs::write(dir.join("TEMP/left.txt"), b"x").unwrap();
}

#[test]
fn a_test_folder_is_named_after_the_process_and_gone_when_dropped() {
    let dir = TestDir::new("test-dirs-drop");
    assert_eq!(dir.path(), test_dir::path("test-dirs-drop", std::process::id()));
    assert!(dir.file_name().unwrap().to_str().unwrap().ends_with(&format!("-{}", std::process::id())));
    fill(&dir);
    let path = dir.to_path_buf();
    drop(dir);
    assert!(!path.exists(), "{} is left behind", path.display());
}

#[test]
fn a_test_that_panics_leaves_no_folder() {
    let path = std::sync::Mutex::new(PathBuf::new());
    let result = std::panic::catch_unwind(|| {
        let dir = TestDir::new("test-dirs-panic");
        fill(&dir);
        *path.lock().unwrap() = dir.to_path_buf();
        panic!("the test fails");
    });
    assert!(result.is_err());
    let path = path.into_inner().unwrap();
    assert!(!path.as_os_str().is_empty() && !path.exists(), "{} is left behind", path.display());
}

#[test]
fn a_folder_left_from_before_is_emptied() {
    let path = test_dir::path("test-dirs-again", std::process::id());
    fill(&path);
    let dir = TestDir::new("test-dirs-again");
    assert!(!dir.exists(), "a process with the same id left it");
}

#[test]
fn the_users_own_folder_is_kept() {
    let scratch = TestDir::new("test-dirs-users");
    fill(&scratch);
    drop(TestDir::users(scratch.to_path_buf()));
    drop(TestDir::users_or_new(Some(scratch.to_path_buf()), "test-dirs-unused"));
    assert!(scratch.join("TEMP/left.txt").is_file());
}

/// The child's side of the tests below: a test folder, then the end
/// `OTW_TEST_DIRS_CHILD` asks for. Without it, nothing.
#[test]
fn child_makes_a_folder_and_ends() {
    let Ok(mode) = std::env::var(MODE) else {
        return;
    };
    let dir = TestDir::new("test-dirs-child");
    fill(&dir);
    println!("folder={}", dir.display());
    match mode.as_str() {
        // A test's watchdog thread, a script's `q`.
        "exit" => {
            let watchdog = std::thread::spawn(|| std::process::exit(1));
            watchdog.join().unwrap();
        }
        _ => panic!("the test fails"),
    }
}

/// Run `child_makes_a_folder_and_ends` in a process of its own: its
/// folder, whether it passed, and what it printed to stderr.
fn child(mode: &str, keep: bool) -> (PathBuf, bool, String) {
    let mut command = Command::new(std::env::current_exe().unwrap());
    command.args(["--exact", "child_makes_a_folder_and_ends", "--nocapture", "--test-threads=1"]).env(MODE, mode);
    if keep {
        command.env(test_dir::KEEP, "1");
    } else {
        command.env_remove(test_dir::KEEP);
    }
    let output = command.output().unwrap();
    let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
    let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
    // libtest's "test NAME ... " comes first on the line.
    let folder = stdout.lines().find_map(|l| l.split_once("folder=").map(|(_, d)| PathBuf::from(d))).unwrap_or_else(|| panic!("the child's folder: {stdout}{stderr}"));
    (folder, output.status.success(), stderr)
}

#[test]
fn a_test_ended_by_process_exit_leaves_no_folder() {
    let (folder, passed, stderr) = child("exit", false);
    assert!(!passed);
    assert!(!folder.exists(), "{} is left behind", folder.display());
    assert!(stderr.contains(&format!("test folder removed as the process exits (OTW_KEEP_TEST_DIRS=1 keeps it): {}", folder.display())), "{stderr}");
}

#[test]
fn a_failed_test_says_where_its_folder_was() {
    let (folder, passed, stderr) = child("panic", false);
    assert!(!passed);
    assert!(!folder.exists(), "{} is left behind", folder.display());
    assert!(stderr.contains(&format!("test folder removed (OTW_KEEP_TEST_DIRS=1 keeps it): {}", folder.display())), "{stderr}");
}

#[test]
fn keep_test_dirs_keeps_a_failed_tests_folder() {
    for mode in ["panic", "exit"] {
        let (folder, passed, stderr) = child(mode, true);
        let kept = folder.join("TEMP/left.txt").is_file();
        let _ = fs::remove_dir_all(&folder);
        assert!(!passed && kept, "{mode}: {} not kept\n{stderr}", folder.display());
        assert!(stderr.contains(&format!("test folder kept (OTW_KEEP_TEST_DIRS): {}", folder.display())), "{mode}: {stderr}");
    }
}

#[test]
fn a_folder_name_ends_in_its_process_id() {
    assert_eq!(test_dir::pid_of("otw-dotnet-ilspy-1234"), Some(1234));
    assert_eq!(test_dir::pid_of("otw-charmsg-CHARA.EXE-77"), Some(77));
    assert_eq!(test_dir::pid_of("otw-firefox-update-2-4242"), Some(4242));
    for other in ["otw-1234", "otw-x-12a", "otw-x-", "otw-x-0", "otw-leftovers.123456", "otw-x-1234.ppm", "tmp-x-1234", "otw-charmsg-77-CHARA.EXE", "otw-x-99999999999"] {
        assert_eq!(test_dir::pid_of(other), None, "{other}");
    }
}

/// Folders in `dir`: the names there, sorted.
fn names(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(dir).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
    names.sort();
    names
}

#[test]
fn a_sweep_removes_the_folders_of_processes_that_are_gone() {
    const DEAD: u32 = 4_000_001;
    const LIVE: u32 = 4_000_002;
    let alive = |pid: u32| pid == LIVE;
    let scratch = TestDir::new("test-dirs-sweep");
    fs::create_dir_all(&*scratch).unwrap();
    let own = std::process::id();
    for name in [format!("otw-ilspy-{DEAD}"), format!("otw-vlc-{LIVE}"), format!("otw-mine-{own}"), format!("other-{DEAD}"), format!("otw-{DEAD}")] {
        fill(&scratch.join(name));
    }
    // A file of that name, and a link to a folder elsewhere.
    fs::write(scratch.join(format!("otw-file-{DEAD}")), b"x").unwrap();
    let elsewhere = scratch.join("elsewhere");
    fill(&elsewhere);
    #[cfg(unix)]
    std::os::unix::fs::symlink(&elsewhere, scratch.join(format!("otw-link-{DEAD}"))).unwrap();
    let before = names(&scratch);

    // Another user's folders are theirs; folders that changed lately are
    // left for a while (a number at the end may be no process at all).
    let uid = test_dir::uid();
    assert!(test_dir::sweep(&scratch, alive, uid.map(|u| u.wrapping_add(1)), Duration::ZERO).is_empty());
    assert!(test_dir::sweep(&scratch, alive, uid, Duration::from_secs(3600)).is_empty());
    assert_eq!(names(&scratch), before);

    let removed = test_dir::sweep(&scratch, alive, uid, Duration::ZERO);
    if uid.is_none() {
        assert!(removed.is_empty(), "no user: nothing is swept");
        return;
    }
    assert_eq!(removed, [scratch.join(format!("otw-ilspy-{DEAD}"))]);
    let left: Vec<String> = before.into_iter().filter(|n| *n != format!("otw-ilspy-{DEAD}")).collect();
    assert_eq!(names(&scratch), left);
    assert!(elsewhere.join("TEMP/left.txt").is_file(), "a link's folder is not followed");
}

#[cfg(unix)]
#[test]
fn a_process_is_alive_until_it_has_ended() {
    assert!(test_dir::alive(std::process::id()));
    assert!(test_dir::alive(1), "another user's process (init) counts");
    let mut done = Command::new("true").spawn().unwrap();
    let pid = done.id();
    done.wait().unwrap();
    assert!(!test_dir::alive(pid));
}
