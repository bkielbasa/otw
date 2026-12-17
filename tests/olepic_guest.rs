//! An automation object's float and double results through
//! IDispatch::Invoke (#623) and OLE pictures loaded from streams (#625),
//! in the headless runner: `OLEPIC.EXE` and `OLEPIC32.EXE`
//! (scripts/guests/olepic.c, built by scripts/build-olepic-guest.sh).
//!
//! Each makes a COM object of its own whose methods return a double and a
//! float themselves (on 32-bit in the x87 ST0), describes it with
//! CreateDispTypeInfo and calls it through CreateStdDispatch's Invoke,
//! ten times in a row for one (past the x87 stack's eight registers);
//! then it loads a BMP (also after VB6's "lt" header from a stream of its
//! own without Stat), a GIF, an icon file, a placeable Windows metafile
//! and an enhanced one with OleLoadPicture(Ex), renders them into a DIB
//! section and checks the pixels, and asks IPictureDisp for its type
//! (stdole's Picture). Exit code: the number of failed checks.

const OLEPIC_EXE: &[u8] = include_bytes!("../binaries/guests/OLEPIC.EXE");
const OLEPIC32_EXE: &[u8] = include_bytes!("../binaries/guests/OLEPIC32.EXE");

#[test]
#[ignore = "runs a guest program in the headless runner: `make test-real`"]
fn float_results_and_loaded_pictures_as_on_windows() {
    for (exe, bytes, pointer) in [("OLEPIC.EXE", OLEPIC_EXE, 8), ("OLEPIC32.EXE", OLEPIC32_EXE, 4)] {
        let drive = std::env::temp_dir().join(format!("otw-olepic-{}-{exe}", std::process::id()));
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
        for line in [
            format!("pointer size {pointer}"),
            "Rate: 0, vt 5, 2.5".to_string(),
            "Level: 0, vt 4, 0.75".to_string(),
            "Scale: 10 of 10 calls right, 10 made".to_string(),
            "1/3 after the calls: 0.333333".to_string(),
            "bmp: type 1, 53x53 HIMETRIC, a handle".to_string(),
            "bmp rendered: 0; 0000ff 00ff00 / ff0000 ffffff, outside ffffff; map mode 1".to_string(),
            "IPictureDisp's type: Picture, kind 4, 1 functions, 5 properties, Width 4, IID_IPictureDisp yes".to_string(),
            "bmp from the program's stream: type 1, 53x53 HIMETRIC, a handle".to_string(),
            "gif rendered: 0; e51aff 000000 / ffffff fc6239, outside ffffff; map mode 1".to_string(),
            "ico: type 3, 53x53 HIMETRIC, a handle".to_string(),
            "ico rendered: 0; 0000ff 00ff00 / ff0000 ffffff, outside ffffff; map mode 1".to_string(),
            "wmf: type 2, 176x176 HIMETRIC, a handle".to_string(),
            "wmf rendered: 0; 0000ff ffffff / ffffff ffffff, outside ffffff; map mode 1".to_string(),
            "emf: type 4, 2540x1270 HIMETRIC, a handle".to_string(),
            "OleLoadPictureEx(plain wmf): 0x80004005".to_string(),
            "result: 0 failed".to_string(),
        ] {
            assert!(stdout.contains(&line), "{exe}: {line:?} not in\n{stdout}");
        }
        assert_eq!(output.status.code(), Some(0), "{exe}:\n{stdout}");
    }
}
