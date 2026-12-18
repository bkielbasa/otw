//! The common file dialogs as a program that hooks them sees them (#740),
//! in the headless runner: `FILEDLG.EXE` and `FILEDLG32.EXE`
//! (scripts/guests/filedlg.c, built by scripts/build-filedlg-guest.sh)
//! drive the dialogs from their hooks and write what they got. As
//! Windows: an Explorer-style hook gets WM_INITDIALOG with the
//! OPENFILENAME, then CDN_INITDONE, CDN_FOLDERCHANGE, CDN_SELCHANGE and
//! CDN_FILEOK (lpstrFile already written), and its CDM_* messages are
//! answered; several files come back as the folder and their names
//! (NUL-separated, or space-separated in the old style); a refused
//! CDN_FILEOK keeps the dialog up; too small an lpstrFile is
//! FNERR_BUFFERTOOSMALL with the size needed; a template's controls go
//! below the standard ones; the current directory follows the choice
//! unless OFN_NOCHANGEDIR.

const FILEDLG_EXE: &[u8] = include_bytes!("../binaries/guests/FILEDLG.EXE");
const FILEDLG32_EXE: &[u8] = include_bytes!("../binaries/guests/FILEDLG32.EXE");

#[test]
#[ignore = "runs a guest program in the headless runner: `make test-real`"]
fn a_programs_hooks_drive_the_file_dialogs_as_on_windows() {
    for (exe, bytes) in [("FILEDLG.EXE", FILEDLG_EXE), ("FILEDLG32.EXE", FILEDLG32_EXE)] {
        let drive = std::env::temp_dir().join(format!("otw-filedlg-{}-{exe}", std::process::id()));
        let _ = std::fs::remove_dir_all(&drive);
        std::fs::create_dir_all(drive.join("OTW")).unwrap();
        std::fs::write(drive.join("OTW").join(exe), bytes).unwrap();
        let output = std::process::Command::new(env!("CARGO_BIN_EXE_otw-vm"))
            .arg("--run")
            .arg(drive.join("OTW").join(exe))
            .env("OTW_DRIVE_C", &drive)
            .env("OTW_HOST_CLIPBOARD", "0")
            // (Dialogs come up while there is input to give.)
            .env("OTW_INPUT", "t 60")
            .env_remove("OTW_IDLE_EXIT")
            .output()
            .expect("otw-vm runs");
        let _ = std::fs::remove_dir_all(&drive);
        let stdout = String::from_utf8_lossy(&output.stdout);
        let context = format!("{exe}\nstdout:\n{stdout}\nstderr:\n{}", String::from_utf8_lossy(&output.stderr));
        let cases = ["multi ", "reject ", "small ", "old ", "template ", "end "];
        let lines: Vec<&str> = stdout.lines().map(str::trim).filter(|l| cases.iter().any(|c| l.starts_with(c))).collect();
        let expected = [
            "multi init-lparam-is-ofn 1",
            "multi initdone-from-parent 1",
            "multi folder-size a",
            "multi folder C:\\FDTEST",
            "multi types-visible 0",
            "multi folderchange 1",
            "multi selchange 1",
            "multi fileok-spec \"a.txt\" \"b.txt\"",
            "multi fileok-file C:\\FDTEST|a.txt|b.txt|",
            "multi result 1",
            "multi file C:\\FDTEST|a.txt|b.txt|",
            "multi offset a",
            "multi pathmustexist 1",
            "multi cwd C:\\FDTEST",
            "reject refused 1",
            "reject result 1",
            "reject fileoks 2",
            "reject file C:\\FDTEST\\a.txt",
            "reject offsets a0c",
            "reject cwd C:\\",
            "small result 0",
            "small error 3003",
            "small needed 18",
            "old init-lparam-is-ofn 1",
            "old getfilepath ffffffff",
            "old fileokstring 1",
            "old result 1",
            "old file C:\\FDTEST a.txt c.log",
            "old offset a",
            "template preview 1",
            "template preview-below-ok 1",
            "template result 0",
            "template error 0",
            "end done 0",
        ];
        assert_eq!(lines, expected, "{context}");
        assert!(stdout.contains("guest exited with status 0x00000000"), "{context}");
    }
}
