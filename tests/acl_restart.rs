//! A folder an elevated program makes for administrators only stays
//! theirs after OTW restarts and after it is renamed (#536), on the
//! headless runner: each `otw-vm --run` starts OTW afresh, so what it
//! keeps of the folder's DACL comes from drive C:. `ACLTEST.EXE`
//! (scripts/guests/acl.c, built by scripts/build-acl-guest.sh) makes the
//! folder with `D:P(A;OICI;FA;;;SY)(A;OICI;FA;;;BA)` as an installer's or
//! an updater's elevated helper does, and tries what a standard user's
//! program may do with it.

use std::path::Path;

use otw_vm::win32::security::{store, AccountType, Accounts};

const ACLTEST_EXE: &[u8] = include_bytes!("../binaries/guests/ACLTEST.EXE");

/// Run ACLTEST.EXE with `args` as `user` (elevated or not): what it
/// printed.
fn run(drive: &Path, user: &str, elevated: bool, args: &str) -> String {
    let mut command = std::process::Command::new(env!("CARGO_BIN_EXE_otw-vm"));
    command
        .arg("--run")
        .arg(drive.join("OTW/ACLTEST.EXE"))
        .args(["--args", args])
        .env("OTW_DRIVE_C", drive)
        .env("OTW_USER", user)
        .env("OTW_HOST_CLIPBOARD", "0")
        .env_remove("OTW_IDLE_EXIT")
        .env_remove("OTW_INPUT");
    if elevated {
        command.env_remove("OTW_UNELEVATED");
    } else {
        command.env("OTW_UNELEVATED", "1");
    }
    let output = command.output().expect("otw-vm runs");
    let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
    assert!(stdout.contains("guest exited with status"), "{user}: {args}\nstdout:\n{stdout}\nstderr:\n{}", String::from_utf8_lossy(&output.stderr));
    stdout
}

#[test]
fn a_folder_for_administrators_stays_theirs_after_a_restart_and_a_rename() {
    let drive = std::env::temp_dir().join(format!("otw-acl-restart-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&drive);
    std::fs::create_dir_all(drive.join("OTW")).unwrap();
    std::fs::create_dir_all(drive.join("ProgramData")).unwrap();
    std::fs::write(drive.join("OTW/ACLTEST.EXE"), ACLTEST_EXE).unwrap();
    // An administrator and a standard user, as the "Welcome to OTW"
    // screen and the Users settings make them.
    std::env::set_var("OTW_DRIVE_C", &drive);
    let mut accounts = Accounts::new([1, 2, 3]);
    accounts.create("admin", "secret", AccountType::Administrator, b"salt").unwrap();
    accounts.create("bob", "secret", AccountType::Standard, b"salt").unwrap();
    store::save(&accounts).unwrap();

    // The elevated helper makes its folder and puts a program there.
    let made = run(&drive, "admin", true, r"mkdir C:\ProgramData\Otw536 write C:\ProgramData\Otw536\setup.exe");
    assert!(made.contains(r"mkdir C:\ProgramData\Otw536: ok"), "{made}");
    assert!(made.contains(r"write C:\ProgramData\Otw536\setup.exe: ok"), "{made}");
    assert!(drive.join("WINDOWS/system32/config/DESCRIPTORS").is_file(), "kept on drive C:");

    // OTW starts again: a standard user's program may not put a program
    // there, replace or read the one there; nor may the administrator's
    // unelevated one, nor anyone read what OTW keeps.
    let tried = run(&drive, "bob", false, r"write C:\ProgramData\Otw536\evil.exe write C:\ProgramData\Otw536\setup.exe read C:\ProgramData\Otw536\setup.exe read C:\WINDOWS\system32\config\DESCRIPTORS");
    for line in [r"write C:\ProgramData\Otw536\evil.exe: error 5", r"write C:\ProgramData\Otw536\setup.exe: error 5", r"read C:\ProgramData\Otw536\setup.exe: error 5", r"read C:\WINDOWS\system32\config\DESCRIPTORS: error 5"] {
        assert!(tried.contains(line), "{line}\n{tried}");
    }
    let tried = run(&drive, "admin", false, r"write C:\ProgramData\Otw536\evil.exe");
    assert!(tried.contains(r"write C:\ProgramData\Otw536\evil.exe: error 5"), "{tried}");
    assert!(!drive.join("ProgramData/Otw536/evil.exe").exists());

    // Renamed by the elevated helper: the DACL goes with the folder.
    let moved = run(&drive, "admin", true, r"move C:\ProgramData\Otw536 C:\ProgramData\Otw536Checked");
    assert!(moved.contains(r"move C:\ProgramData\Otw536: ok"), "{moved}");
    let tried = run(&drive, "bob", false, r"write C:\ProgramData\Otw536Checked\evil.exe read C:\ProgramData\Otw536Checked\setup.exe");
    assert!(tried.contains(r"write C:\ProgramData\Otw536Checked\evil.exe: error 5"), "{tried}");
    assert!(tried.contains(r"read C:\ProgramData\Otw536Checked\setup.exe: error 5"), "{tried}");
    let ok = run(&drive, "admin", true, r"read C:\ProgramData\Otw536Checked\setup.exe");
    assert!(ok.contains(r"read C:\ProgramData\Otw536Checked\setup.exe: ok"), "{ok}");
    let _ = std::fs::remove_dir_all(&drive);
}
