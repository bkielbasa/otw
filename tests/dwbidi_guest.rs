//! DirectWrite's AnalyzeBidi (#808, #813), in the headless runner:
//! `DWBIDI.EXE` and `DWBIDI32.EXE` (scripts/guests/dwbidi.c, built by
//! scripts/build-dwbidi-guest.sh) analyse Hebrew, Arabic and Latin with
//! the directional marks LRM, RLM and ALM, embeddings and overrides
//! (RLE, LRE, RLO ... PDF), isolates (neutrals in DirectWrite) and paired
//! brackets (rule N0), check every code unit's explicit and resolved
//! level, order each line by them and check that GDI's TextOutW of the
//! logical text draws the same pixels. Exit code: the number of failed
//! checks; each prints a FAIL line. The levels it expects for the
//! strings Windows was asked (#818, windows-oracle run 50305170450) are
//! the ones Windows answered; the analyzer's unit tests hold those lines.

#[path = "common/test_dir.rs"]
mod test_dir;

const DWBIDI_EXE: &[u8] = include_bytes!("../binaries/guests/DWBIDI.EXE");
const DWBIDI32_EXE: &[u8] = include_bytes!("../binaries/guests/DWBIDI32.EXE");

#[test]
#[ignore = "runs a guest program in the headless runner: `make test-real`"]
fn analyze_bidi_follows_marks_embeddings_and_brackets() {
    for (exe, bytes, pointer) in [("DWBIDI.EXE", DWBIDI_EXE, 8), ("DWBIDI32.EXE", DWBIDI32_EXE, 4)] {
        let drive = test_dir::TestDir::new(&format!("dwbidi-{exe}"));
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
        if let Ok(dir) = std::env::var("OTW_DWBIDI_SHOTS") {
            let _ = std::fs::copy(drive.join("OTW").join("DWBIDI.BMP"), std::path::Path::new(&dir).join(format!("{exe}.bmp")));
        }
        assert!(stdout.contains(&format!("DWBIDI pointer size {pointer}")), "{exe} ran:\n{stdout}");
        for want in [
            // #808: the marks are strong.
            "levels Hebrew ! RLM ltr: explicit 00000 resolved 11111",
            "levels abc ! LRM rtl: explicit 11111 resolved 22222",
            "levels ALM 12 ltr: explicit 000 resolved 122",
            // Embeddings and overrides, with their explicit levels.
            "levels a RLE b c PDF d ltr: explicit 0111110 resolved 0022220",
            "levels x RLO abc PDF y ltr: explicit 0111110 resolved 0011110",
            "levels LRE a b PDF ltr: explicit 2222 resolved 0222",
            "bidi a RLE PDF b rtl: [0 1 1 2] [1 2 3 2] [3 1 1 2] hr=00000000",
            // Isolates are neutrals in DirectWrite.
            "levels a RLI b PDI c ltr: explicit 0000000 resolved 0000000",
            // #813: rule N0.
            "levels a (b Hebrew) Hebrew ltr: explicit 000000000 resolved 000001001",
            "levels Arabic book(s) rtl: explicit 1111111111 resolved 1112222222",
            // Drawn in AnalyzeBidi's order as TextOutW draws the text.
            "line x RLO abc PDF y ltr: AnalyzeBidi's order draws as TextOutW",
            "line AB(CD[&ef]!)gh rtl: AnalyzeBidi's order draws as TextOutW",
        ] {
            assert!(stdout.contains(want), "{exe}: no {want:?}:\n{stdout}");
        }
        let failed: Vec<&str> = stdout.lines().filter(|l| l.starts_with("FAIL")).collect();
        assert!(failed.is_empty(), "{exe}: {failed:#?}");
        assert!(stdout.contains("DWBIDI done, 0 failed"), "{exe} finished:\n{stdout}");
        assert_eq!(output.status.code(), Some(0), "{exe}");
    }
}
