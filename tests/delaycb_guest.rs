//! Clipboard delayed rendering between processes (#519), in the headless
//! runner: `DELAYCB.EXE` and `DELAYCB32.EXE` (scripts/guests/delaycb.c,
//! built by scripts/build-delaycb-guest.sh).
//!
//! The owner promises Unicode text and a format of its own
//! (`SetClipboardData(format, NULL)`) and starts itself again: that
//! second process's GetClipboardData sends the owner WM_RENDERFORMAT and
//! waits while the owner renders it; only what was asked for is rendered.
//! The owner then destroys its window: WM_RENDERALLFORMATS before
//! WM_DESTROY, and a third process finds the rest there, nobody owning
//! the clipboard. Exit code: the number of failed checks.

const DELAYCB_EXE: &[u8] = include_bytes!("../binaries/guests/DELAYCB.EXE");
const DELAYCB32_EXE: &[u8] = include_bytes!("../binaries/guests/DELAYCB32.EXE");

#[test]
#[ignore = "runs a guest program in the headless runner: `make test-real`"]
fn another_process_asks_the_owner_for_a_promised_format() {
    for (exe, bytes, pointer) in [("DELAYCB.EXE", DELAYCB_EXE, 8), ("DELAYCB32.EXE", DELAYCB32_EXE, 4)] {
        let drive = std::env::temp_dir().join(format!("otw-delaycb-{}-{exe}", std::process::id()));
        let _ = std::fs::remove_dir_all(&drive);
        std::fs::create_dir_all(drive.join("OTW")).unwrap();
        std::fs::write(drive.join("OTW").join(exe), bytes).unwrap();
        let output = std::process::Command::new(env!("CARGO_BIN_EXE_otw-vm"))
            .arg("--run")
            .arg(drive.join("OTW").join(exe))
            .env("OTW_DRIVE_C", &drive)
            .env("OTW_HOST_CLIPBOARD", "0")
            .env_remove("OTW_STUB_MISSING")
            .env_remove("OTW_IDLE_EXIT")
            .output()
            .expect("otw-vm starts");
        let _ = std::fs::remove_dir_all(&drive);
        let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
        println!("{exe}:\n{stdout}\n{}", String::from_utf8_lossy(&output.stderr));
        for line in [
            format!("pointer size {pointer}"),
            "promised: 1 1, owner mine: yes, rendered so far: 0".to_string(),
            "paste in another process: 0; asked for the text 1 time(s), the custom format 0, others 0".to_string(),
            "WM_DESTROY: WM_RENDERALLFORMATS came first: yes".to_string(),
            "WM_RENDERALLFORMATS: 1".to_string(),
            "after the owner went: 0".to_string(),
            "result: 0 failed".to_string(),
        ] {
            assert!(stdout.contains(&line), "{exe}: {line:?} not in\n{stdout}");
        }
        assert_eq!(output.status.code(), Some(0), "{exe}:\n{stdout}");
    }
}
