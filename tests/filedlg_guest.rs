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
//! unless OFN_NOCHANGEDIR. #748: CDM_GETFOLDERIDLIST gives the folder's
//! item ID list; OFN_NOREADONLYRETURN refuses a read-only file with a
//! message box and the dialog stays up; a file open without sharing is a
//! sharing violation the hook answers (CDN_SHAREVIOLATION), none with
//! OFN_SHAREAWARE; an old-style template is the whole dialog, and several
//! files come back with 8.3 names for names with spaces, which open the
//! files. #749: an IFileOpenDialog's sink hears its folder and type as it
//! comes up, finds its window through IOleWindow, and gets OnFileOk while
//! it is up: S_FALSE keeps it up for another name.

const FILEDLG_EXE: &[u8] = include_bytes!("../binaries/guests/FILEDLG.EXE");
const FILEDLG32_EXE: &[u8] = include_bytes!("../binaries/guests/FILEDLG32.EXE");

#[test]
#[ignore = "runs a guest program in the headless runner: `make test-real`"]
fn a_programs_hooks_drive_the_file_dialogs_as_on_windows() {
    for (exe, bytes) in [("FILEDLG.EXE", FILEDLG_EXE), ("FILEDLG32.EXE", FILEDLG32_EXE)] {
        let drive = std::env::temp_dir().join(format!("otw-filedlg-{}-{exe}", std::process::id()));
        let _ = std::fs::remove_dir_all(&drive);
        std::fs::create_dir_all(drive.join("OTW")).unwrap();
        // A read-only file (OTW keeps no attributes of its own).
        std::fs::create_dir_all(drive.join("FDTEST")).unwrap();
        std::fs::write(drive.join("FDTEST").join("ro.txt"), b"x").unwrap();
        let mut permissions = std::fs::metadata(drive.join("FDTEST").join("ro.txt")).unwrap().permissions();
        permissions.set_readonly(true);
        std::fs::set_permissions(drive.join("FDTEST").join("ro.txt"), permissions).unwrap();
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
        let cases = ["multi ", "idlist ", "reject ", "small ", "old ", "template ", "readonly ", "share ", "shareaware ", "old31 ", "item ", "end "];
        let lines: Vec<&str> = stdout.lines().map(str::trim).filter(|l| cases.iter().any(|c| l.starts_with(c))).collect();
        let expected = [
            "multi init-lparam-is-ofn 1",
            "multi initdone-from-parent 1",
            "multi folder-size a",
            "multi folder C:\\FDTEST",
            "idlist same-size 1",
            "idlist path C:\\FDTEST",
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
            "readonly fileok C:\\FDTEST\\b.txt",
            "readonly result 1",
            "readonly boxes 1",
            "readonly file C:\\FDTEST\\b.txt",
            "share violation-file C:\\FDTEST\\busy.txt",
            "share result 1",
            "share violations 1",
            "share file C:\\FDTEST\\busy.txt",
            "shareaware result 1",
            "shareaware violations 0",
            "shareaware file C:\\FDTEST\\busy.txt",
            "old31 init-lparam-is-ofn 1",
            "old31 own-static 1",
            "old31 folders-list 1",
            "old31 files 6",
            "old31 folder c:\\fdtest",
            "old31 spec *.*",
            "old31 result 1",
            "old31 file C:\\FDTEST MYFILE~1.TXT a.txt",
            "old31 short-opens 1",
            "item created 1",
            "item window 1",
            "item fileok-first C:\\FDTEST\\a.txt",
            "item fileok-second C:\\FDTEST\\b.txt",
            "item show 0",
            "item fileoks 2",
            "item folderchanging 1",
            "item folderchange 1",
            "item typechange 1",
            "item result C:\\FDTEST\\b.txt",
            "end done 0",
        ];
        assert_eq!(lines, expected, "{context}");
        assert!(context.contains("This file is set to read-only."), "{context}");
        assert!(stdout.contains("guest exited with status 0x00000000"), "{context}");
    }
}
