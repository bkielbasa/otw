//! The tests' own drive C: (`tests/common/drive.rs`, #182): made empty,
//! set as `OTW_DRIVE_C`, one per process, and gone when the process ends.

#[path = "common/drive.rs"]
mod drive;

use std::process::Command;

const MARK: &str = "OTW_OWN_DRIVE_CHILD";

#[test]
fn a_process_gets_one_empty_drive_set_as_drive_c() {
    let drive = drive::own("own-drive");
    assert_eq!(drive, drive::path("own-drive", std::process::id()));
    assert!(drive.is_dir());
    assert_eq!(std::env::var_os("OTW_DRIVE_C").as_deref(), Some(drive.as_os_str()));
    // Every test of the process gets the same one.
    assert_eq!(drive::own("own-drive"), drive);
    if std::env::var_os(MARK).is_some() {
        // Run by the test below: leave something in it to be removed.
        std::fs::create_dir_all(drive.join("TEMP")).unwrap();
        std::fs::write(drive.join("TEMP/left.txt"), b"x").unwrap();
        println!("drive={}", drive.display());
    } else {
        assert_eq!(std::fs::read_dir(drive).unwrap().count(), 0, "a new drive is empty");
    }
}

#[test]
fn the_drive_is_removed_when_the_process_ends() {
    let output = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "a_process_gets_one_empty_drive_set_as_drive_c", "--nocapture", "--test-threads=1"])
        .env(MARK, "1")
        .env_remove("OTW_DRIVE_C")
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(output.status.success(), "{stdout}{}", String::from_utf8_lossy(&output.stderr));
    // libtest's "test NAME ... " comes first on the line.
    let drive = stdout.lines().find_map(|l| l.split_once("drive=").map(|(_, d)| d)).expect("the child's drive");
    assert!(!std::path::Path::new(drive).exists(), "{drive} is left behind");
}
