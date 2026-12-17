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

/// The tests save their accounts through OTW_DRIVE_C, the process's: one
/// at a time.
static DRIVE: std::sync::Mutex<()> = std::sync::Mutex::new(());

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
    let _one = DRIVE.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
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

/// The SDDL `ACLTEST.EXE sd PATH` (or `keysd`) printed for `what`.
fn shown<'a>(output: &'a str, command: &str, what: &str) -> &'a str {
    let head = format!("{command} {what}: ");
    output.lines().find_map(|line| line.strip_prefix(head.as_str())).unwrap_or_else(|| panic!("{head}\n{output}"))
}

#[test]
fn an_installers_grant_label_and_descriptors_show_and_hold_as_on_windows() {
    let _one = DRIVE.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    // #452, through the real Win32 calls a program makes: GetNamedSecurity
    // Info gives a folder's real DACL (what C:\Program Files hands down),
    // so an installer's read-modify-write grant (NSIS's AccessControl)
    // keeps it and adds Users, who may then write there; a sandbox's
    // folder labelled Low by name keeps its label; NtCreateFile's
    // descriptor is the new file's; all of it after OTW starts again.
    let drive = std::env::temp_dir().join(format!("otw-acl-452-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&drive);
    for folder in ["OTW", "ProgramData", "Program Files", "Users/bob/AppData/Local"] {
        std::fs::create_dir_all(drive.join(folder)).unwrap();
    }
    std::fs::write(drive.join("OTW/ACLTEST.EXE"), ACLTEST_EXE).unwrap();
    std::env::set_var("OTW_DRIVE_C", &drive);
    let mut accounts = Accounts::new([1, 2, 3]);
    accounts.create("admin", "secret", AccountType::Administrator, b"salt").unwrap();
    accounts.create("bob", "secret", AccountType::Standard, b"salt").unwrap();
    store::save(&accounts).unwrap();
    let bob_sid = accounts.find("bob").map(|a| accounts.sid(a).to_string());

    // The elevated installer makes its folder (inheriting what C:\Program
    // Files hands down), grants Users, and makes a file through NTDLL.
    let app = r#""C:\Program Files\Otw452""#;
    let made = run(&drive, "admin", true, &format!(r"md {app} sd {app} grant {app} sd {app} ntcreate C:\ProgramData\Otw452Nt.txt sd C:\ProgramData\Otw452Nt.txt"));
    let before = shown(&made, "sd", r"C:\Program Files\Otw452").to_string();
    assert!(before.starts_with("O:BAD:AI(") && before.contains("ID;0x1200a9;;;BU)") && !before.contains("NO_ACCESS_CONTROL"), "{made}");
    assert!(made.contains(r"grant C:\Program Files\Otw452: ok"), "{made}");
    let after = made.lines().filter_map(|l| l.strip_prefix(r"sd C:\Program Files\Otw452: ")).nth(1).unwrap().to_string();
    assert!(after.starts_with("O:BAD:AI(A;OICI;0x1301bf;;;BU)"), "{made}");
    assert!(after.ends_with(&before["O:BAD:AI".len()..]), "the inherited entries kept:\n{before}\n{after}");
    assert!(made.contains(r"ntcreate C:\ProgramData\Otw452Nt.txt: ok"), "{made}");
    assert!(shown(&made, "sd", r"C:\ProgramData\Otw452Nt.txt").ends_with("D:P(A;;FA;;;SY)(A;;FA;;;BA)"), "{made}");

    // OTW starts again: Bob's program may write its settings there (not
    // next to it), and sees the same descriptors.
    let tried = run(&drive, "bob", false, &format!(r#"write "C:\Program Files\Otw452\settings.ini" write "C:\Program Files\Otw452.ini" sd {app} write C:\ProgramData\Otw452Nt.txt"#));
    assert!(tried.contains(r"write C:\Program Files\Otw452\settings.ini: ok"), "{tried}");
    assert!(tried.contains(r"write C:\Program Files\Otw452.ini: error 5"), "{tried}");
    assert_eq!(shown(&tried, "sd", r"C:\Program Files\Otw452"), after);
    assert!(tried.contains(r"write C:\ProgramData\Otw452Nt.txt: error 5"), "{tried}");

    // Bob labels a folder of his Low, by name: shown, and handed down.
    let low = r"C:\Users\bob\AppData\Local\Otw452Low";
    let labelled = run(&drive, "bob", false, &format!(r"md {low} lowlabel {low} md {low}\Cache sd {low} sd {low}\Cache"));
    assert!(labelled.contains(&format!("lowlabel {low}: ok")), "{labelled}");
    let sid = bob_sid.expect("bob's SID");
    assert_eq!(shown(&labelled, "sd", low), format!("O:{sid}D:AI(A;OICIID;FA;;;SY)(A;OICIID;FA;;;BA)(A;OICIID;FA;;;{sid})S:AI(ML;OICI;NW;;;LW)"));
    assert!(shown(&labelled, "sd", &format!(r"{low}\Cache")).ends_with("S:AI(ML;OICIID;NW;;;LW)"), "{labelled}");
    let again = run(&drive, "bob", false, &format!("sd {low} keysd Software"));
    assert_eq!(shown(&again, "sd", low), shown(&labelled, "sd", low), "after a restart");
    assert!(shown(&again, "keysd", "Software").contains(&format!("(A;OICI;KA;;;{sid})")), "{again}");
    let _ = std::fs::remove_dir_all(&drive);
}
