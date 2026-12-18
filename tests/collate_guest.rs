//! How Windows compares and sorts text (#700), in the headless runner:
//! `COLLATE.EXE` and `COLLATE32.EXE` (scripts/guests/collate.c, built by
//! scripts/build-collate-guest.sh). CompareStringW/A/Ex, lstrcmp(i)W/A,
//! CompareStringOrdinal, LCMapStringEx(LCMAP_SORTKEY) and
//! FindNLSString(Ex) with their flags give Windows' results for Wine's
//! tests of them that pass on Windows and Microsoft's documented examples;
//! the C runtime's collation in the "C" locale compares code units.
//! Exit code: the number of wrong results; each prints a FAIL line.

const COLLATE_EXE: &[u8] = include_bytes!("../binaries/guests/COLLATE.EXE");
const COLLATE32_EXE: &[u8] = include_bytes!("../binaries/guests/COLLATE32.EXE");

#[test]
#[ignore = "runs a guest program in the headless runner: `make test-real`"]
fn text_compares_and_sorts_as_on_windows() {
    for (exe, bytes, pointer) in [("COLLATE.EXE", COLLATE_EXE, 8), ("COLLATE32.EXE", COLLATE32_EXE, 4)] {
        let drive = std::env::temp_dir().join(format!("otw-collate-{}-{exe}", std::process::id()));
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
        println!("{exe}:\n{stdout}");
        assert!(stdout.contains(&format!("pointer size {pointer}")), "{exe} ran:\n{stdout}");
        let failed: Vec<&str> = stdout.lines().filter(|l| l.starts_with("FAIL")).collect();
        assert!(failed.is_empty(), "{exe}: {failed:#?}");
        assert!(stdout.contains(" failed") && stdout.contains("checks, 0 failed"), "{exe} finished:\n{stdout}");
        assert_eq!(output.status.code(), Some(0), "{exe}");
    }
}
