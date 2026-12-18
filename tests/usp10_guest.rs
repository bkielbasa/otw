//! Uniscribe (#718), in the headless runner: `USP.EXE` and `USP32.EXE`
//! (scripts/guests/usp10.c, built by scripts/build-usp10-guest.sh) draw
//! Polish, Japanese and emoji through ScriptStringAnalyse(SSA_GLYPHS |
//! SSA_FALLBACK) and ScriptStringOut, and through ScriptItemize,
//! ScriptShape, ScriptPlace and ScriptTextOut. A string's width must be
//! GetTextExtentPoint32W's, its logical widths and CPtoX edges must add
//! up to it, XtoCP past its end must be its length, and ScriptStringOut
//! (ScriptTextOut for text the font has) must draw TextOutW's very
//! pixels. Exit code: the number of failed checks; each prints a FAIL
//! line.

#[path = "common/test_dir.rs"]
mod test_dir;

const USP_EXE: &[u8] = include_bytes!("../binaries/guests/USP.EXE");
const USP32_EXE: &[u8] = include_bytes!("../binaries/guests/USP32.EXE");

#[test]
#[ignore = "runs a guest program in the headless runner: `make test-real`"]
fn uniscribe_measures_and_draws_text_as_gdi_does() {
    for (exe, bytes, pointer) in [("USP.EXE", USP_EXE, 8), ("USP32.EXE", USP32_EXE, 4)] {
        let drive = test_dir::TestDir::new(&format!("usp10-{exe}"));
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
        let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
        println!("{exe}:\n{stdout}\n{}", String::from_utf8_lossy(&output.stderr));
        assert!(stdout.contains(&format!("pointer size {pointer}")), "{exe} ran:\n{stdout}");
        // Every line drawn through both paths.
        for line in 0..4 {
            assert!(stdout.contains(&format!("line {line}: ScriptStringOut draws as TextOutW")), "{exe} line {line}:\n{stdout}");
            assert!(stdout.contains(&format!("line {line}: chain glyphs")), "{exe} line {line}:\n{stdout}");
        }
        let failed: Vec<&str> = stdout.lines().filter(|l| l.starts_with("FAIL")).collect();
        assert!(failed.is_empty(), "{exe}: {failed:#?}");
        assert!(stdout.contains("checks, 0 failed"), "{exe} finished:\n{stdout}");
        assert_eq!(output.status.code(), Some(0), "{exe}");
    }
}
