//! Files' attributes (#773) and 8.3 names (#772) as a program sees them,
//! in the headless runner: `ATTRIB.EXE` and `ATTRIB32.EXE`
//! (scripts/guests/attrib.c, built by scripts/build-attrib-guest.sh) set
//! and read them and write what they got. As Windows: SetFileAttributes
//! keeps read-only, hidden and system, GetFileAttributes(Ex) and
//! FindFirstFile give them back; a read-only file does not open for
//! writing and is not deleted, replaced or copied over
//! (ERROR_ACCESS_DENIED), its copy and its moved self keep it, and
//! clearing it undoes that; a read-only folder still takes files.
//! GetShortPathName and FindFirstFile's cAlternateFileName give 8.3 names,
//! GetLongPathName turns them back, and a path naming a file by its 8.3
//! name opens it.

const ATTRIB_EXE: &[u8] = include_bytes!("../binaries/guests/ATTRIB.EXE");
const ATTRIB32_EXE: &[u8] = include_bytes!("../binaries/guests/ATTRIB32.EXE");

/// What the guest writes, a line per check (scripts/guests/attrib.c).
const EXPECTED: &[&str] = &[
    "attr plain 20",
    "attr folder 10",
    "attr set-ro 1",
    "attr ro 1",
    "attr ro-ex 1",
    "attr ro-find 1",
    "attr ro-write 10005",
    "attr ro-read 1",
    "attr ro-delete 10005",
    "attr ro-replace 10005",
    "attr ro-copy-over 10005",
    "attr ro-copy 1",
    "attr copy 1",
    "attr ro-move 1",
    "attr moved 1",
    "attr set-hidden 1",
    "attr hidden 6",
    "attr hidden-find 6",
    "attr set-normal 1",
    "attr normal 80",
    "attr normal-write 1",
    "attr normal-delete 1",
    "attr moved-delete 1",
    "attr set-folder-ro 1",
    "attr folder-ro 11",
    "attr in-ro-folder 1",
    "attr folder-again 10",
    "attr missing 2",
    "short a-length 18",
    "short a C:\\ATTRTEST\\LONGFI~1.TXT",
    "short w-length 1b",
    "short w C:\\ATTRTEST\\SUBFOL~1\\in.txt",
    "short small 19",
    "short plain C:\\ATTRTEST\\plain.txt",
    "short missing 20000",
    "short long-a-length 1e",
    "short long-a C:\\ATTRTEST\\Long File Name.txt",
    "short long-w c:\\ATTRTEST\\Sub Folder\\in.txt",
    "short find-a Long File Name.txt",
    "short find-a-alt LONGFI~1.TXT",
    "short find-w Sub Folder",
    "short find-w-alt SUBFOL~1",
    "short find-plain-alt 0",
    "short open-short 1",
    "short open-short-folder 1",
    "end done 0",
];

#[test]
#[ignore = "runs a guest program in the headless runner: `make test-real`"]
fn a_program_keeps_attributes_and_finds_8_3_names() {
    for (exe, bytes) in [("ATTRIB.EXE", ATTRIB_EXE), ("ATTRIB32.EXE", ATTRIB32_EXE)] {
        let drive = std::env::temp_dir().join(format!("otw-attrib-{}-{exe}", std::process::id()));
        let _ = std::fs::remove_dir_all(&drive);
        std::fs::create_dir_all(drive.join("OTW")).unwrap();
        std::fs::write(drive.join("OTW").join(exe), bytes).unwrap();
        let output = std::process::Command::new(env!("CARGO_BIN_EXE_otw-vm"))
            .arg("--run")
            .arg(drive.join("OTW").join(exe))
            .env("OTW_DRIVE_C", &drive)
            .env("OTW_HOST_CLIPBOARD", "0")
            .output()
            .expect("otw-vm runs");
        // (Read-only files go with their folder: the folder's permission
        // decides on the host.)
        let _ = std::fs::remove_dir_all(&drive);
        let stdout = String::from_utf8_lossy(&output.stdout);
        let context = format!("{exe}\nstdout:\n{stdout}\nstderr:\n{}", String::from_utf8_lossy(&output.stderr));
        let lines: Vec<&str> = stdout.lines().map(str::trim).filter(|l| ["attr ", "short ", "end "].iter().any(|c| l.starts_with(c))).collect();
        assert_eq!(lines, EXPECTED, "{context}");
        assert!(stdout.contains("guest exited with status 0x00000000"), "{context}");
    }
}
