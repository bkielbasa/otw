//! Lines that mix scripts (#708), in the headless runner: `MIXTEXT.EXE
//! test` (scripts/guests/mixtext.c, built by
//! scripts/build-mixtext-guest.sh) measures "Żółw ąę 😀 漢字", a line of
//! ASCII, "Żółw ąę.txt" and a line with a character no font has, in the
//! stock System font (a bitmap font), in Segoe UI (TrueType) and in MS
//! Shell Dlg, with GetTextExtentPoint32W, GetTextExtentExPointW,
//! GetCharacterPlacementW (its lpDx, in a 64-bit process's GCP_RESULTS)
//! and DrawTextW's DT_CALCRECT: they must agree, each character measured
//! in the font it is drawn in. A tabbed line's GetTabbedTextExtentW and
//! TabbedTextOutW must be its pieces' GetTextExtentPoint32W widths at
//! its tab stops (#719). Exit code: the number of lines that
//! disagree. (Run without `test`, the guest draws every line with
//! TextOutW, ExtTextOutW and DrawTextW, framed by its measures, to look
//! at.)

const MIXTEXT_EXE: &[u8] = include_bytes!("../binaries/guests/MIXTEXT.EXE");

#[test]
#[ignore = "runs a guest program in the headless runner: `make test-real`"]
fn mixed_script_lines_measure_alike_in_every_text_function() {
    let drive = std::env::temp_dir().join(format!("otw-mixtext-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&drive);
    std::fs::create_dir_all(drive.join("OTW")).unwrap();
    std::fs::write(drive.join("OTW").join("MIXTEXT.EXE"), MIXTEXT_EXE).unwrap();
    let output = std::process::Command::new(env!("CARGO_BIN_EXE_otw-vm"))
        .arg("--run")
        .arg(drive.join("OTW").join("MIXTEXT.EXE"))
        .args(["--args", "test"])
        .env("OTW_DRIVE_C", &drive)
        .env("OTW_HOST_CLIPBOARD", "0")
        .env_remove("OTW_STUB_MISSING")
        .env_remove("OTW_IDLE_EXIT")
        .output()
        .expect("otw-vm starts");
    let _ = std::fs::remove_dir_all(&drive);
    let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
    println!("{stdout}\n{}", String::from_utf8_lossy(&output.stderr));
    for font in ["System", "Segoe UI", "MS Shell Dlg"] {
        for line in 0..4 {
            let prefix = format!("ok: {font} line {line}: ");
            assert!(stdout.lines().any(|l| l.starts_with(&prefix)), "{prefix:?} not in\n{stdout}");
        }
        let prefix = format!("ok: {font} tabbed: ");
        assert!(stdout.lines().any(|l| l.starts_with(&prefix)), "{prefix:?} not in\n{stdout}");
    }
    assert!(stdout.contains("0 failed"), "{stdout}");
    assert_eq!(output.status.code(), Some(0), "{stdout}");
}
