//! Controls' labels (#866), in the headless runner: `LABELS.EXE` and
//! `LABELS6.EXE` (scripts/guests/labels.c, built by
//! scripts/build-labels-guest.sh; the second asks for comctl32 version 6)
//! give each control "AVATAR To office" in DejaVu Sans and compare its
//! label's ink with DrawTextW's (Uniscribe's line: kerned, with the ffi
//! ligature) and TextOutW's (a character after another), and the widths
//! controls work out from their labels with DT_CALCRECT's and
//! GetTextExtentPoint32W's. Every check is what Windows does
//! (scripts/windows-oracle/guests.py runs the same programs there, with
//! the same font file beside them). Exit code: the number of failed
//! checks; each prints a FAIL line.

#[path = "common/test_dir.rs"]
mod test_dir;

const LABELS_EXE: &[u8] = include_bytes!("../binaries/guests/LABELS.EXE");
const LABELS6_EXE: &[u8] = include_bytes!("../binaries/guests/LABELS6.EXE");
const FONT: &[u8] = include_bytes!("../fonts/DejaVuSans.ttf");

#[test]
#[ignore = "runs a guest program in the headless runner: `make test-real`"]
fn controls_draw_and_measure_their_labels_as_windows_does() {
    for (exe, bytes, version) in [("LABELS.EXE", LABELS_EXE, 5), ("LABELS6.EXE", LABELS6_EXE, 6)] {
        let drive = test_dir::TestDir::new(&format!("labels-{exe}"));
        std::fs::create_dir_all(drive.join("OTW")).unwrap();
        std::fs::write(drive.join("OTW").join(exe), bytes).unwrap();
        std::fs::write(drive.join("OTW").join("DejaVuSans.ttf"), FONT).unwrap();
        let output = std::process::Command::new(env!("CARGO_BIN_EXE_otw-vm"))
            .arg("--run")
            .arg(drive.join("OTW").join(exe))
            .env("OTW_DRIVE_C", &drive)
            .env("OTW_HOST_CLIPBOARD", "0")
            .env_remove("OTW_STUB_MISSING")
            .env_remove("OTW_IDLE_EXIT")
            .output()
            .expect("otw-vm starts");
        let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
        println!("{exe}:\n{stdout}\n{}", String::from_utf8_lossy(&output.stderr));
        assert!(stdout.contains(&format!("fonts added 1, comctl32 version {version} ")), "{exe} ran:\n{stdout}");
        let failed: Vec<&str> = stdout.lines().filter(|line| line.starts_with("FAIL")).collect();
        assert!(failed.is_empty(), "{exe}: {failed:#?}");
        assert!(stdout.contains("checks, 0 failed"), "{exe} finished:\n{stdout}");
        assert_eq!(output.status.code(), Some(0), "{exe}");
    }
}
