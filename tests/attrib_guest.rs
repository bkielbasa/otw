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
//! name opens it. FindFirstFile's patterns match 8.3 names too (#775).
//! SetFileTime's times read back through GetFileTime, FindFirstFile and
//! GetFileAttributesExW (#738), and a time of -1 keeps the handle's own
//! writes from changing it until it closes, -2 lets them again (#752).
//! Times with parts of a second read back to the 100 ns (#778): a host
//! drive keeps them so (on the bare-metal kernel NTFS does; FAT rounds
//! them as Windows' FAT driver does, pinned by otw-fs's FAT tests).
//! Times before 1970 (1965, and 1601-01-01 as far as the host's file
//! system keeps it) and 1979-12-31 read back as set (#784): a host drive
//! keeps them (on the bare-metal kernel NTFS does; FAT refuses one before
//! 1980 with ERROR_INVALID_PARAMETER and sets 1979-12-31 as 1980-01-01,
//! as Windows' FAT driver does, pinned by otw-fs's FAT tests).
//! The C runtime's file times from msvcrt.dll and ucrtbase.dll (#789):
//! `_stat64`, `_wstat64`, `_findfirst64` and their 32-bit-time forms
//! give -1 for a file of 1965, as the Microsoft C runtime does, and
//! `_utime64`/`_utime32` refuse 1965 (EINVAL), the file's time kept
//! (pinned by ucrt::stat's, msvcrt's and msvcrt64's unit tests).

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
    "pattern htm index.htm,page.html",
    "pattern tilde Program Files,Readme first.txt,page.html",
    "pattern readme Readme first.txt",
    "pattern exact Program Files",
    "pattern none 10002",
    "pattern w page.html",
    "times set 1",
    "times get-created 01cbaa29b79ea680",
    "times get-accessed 01cd571c752a0000",
    "times get-written 01cd4af345131800",
    "times find-written 01cd4af345131800",
    "times ex-written 01cd4af345131800",
    "times keep 1",
    "times kept-get 01cd4af345131800",
    "times kept-closed 01cd4af345131800",
    "times resume 1",
    "times resumed-moved 1",
    "times folder-set 1",
    "times folder-written 01cd4af345131800",
    "times sub-set 1",
    "times sub-get-created 01cbaa29b7b17d07",
    "times sub-get-accessed 01cd571c75c0b43f",
    "times sub-get-written 01cd4af3460073e3",
    "times sub-info-created 01cbaa29b7b17d07",
    "times sub-info-accessed 01cd571c75c0b43f",
    "times sub-info-written 01cd4af3460073e3",
    "times sub-find-written 01cd4af3460073e3",
    "times sub-ex-written 01cd4af3460073e3",
    "times sub-ex-created 01cbaa29b7b17d07",
    "times sub-ex-accessed 01cd571c75c0b43f",
    "times y1965-set 1",
    "times y1965-created 0198990b3a637687",
    "times y1965-written 0198990b3a637687",
    "times y1965-find 0198990b3a637687",
    "times y1965-ex 0198990b3a637687",
    "times y1601-set 1",
    "times y1601-written FIRST",
    "times y1601-find FIRST",
    "times y1601-ex FIRST",
    "times y1979-set 1",
    "times y1979-written 01a8e73b4ca0a000",
    "times y1979-find 01a8e73b4ca0a000",
    "times y1979-ex 01a8e73b4ca0a000",
    "msvcrt loaded 1",
    "msvcrt found 1",
    "msvcrt stat64-old 0",
    "msvcrt stat64-old-size 0000000000000004",
    "msvcrt stat64-old-mtime ffffffffffffffff",
    "msvcrt stat64-new-mtime 000000004fdb2bf0",
    "msvcrt stat-old 0",
    "msvcrt stat-old-mtime ffffffffffffffff",
    "msvcrt stat-new-mtime 000000004fdb2bf0",
    "msvcrt wstat64-old-mtime ffffffffffffffff",
    "msvcrt find64-old-write ffffffffffffffff",
    "msvcrt find-old-write ffffffffffffffff",
    "msvcrt find-new-write 000000004fdb2bf0",
    "msvcrt utime64-old ffffffffffffffff",
    "msvcrt utime64-old-errno 16",
    "msvcrt utime64-old-file kept",
    "msvcrt utime-old ffffffffffffffff",
    "msvcrt utime-old-errno 16",
    "msvcrt utime-old-file kept",
    "msvcrt utime64-set 0",
    "msvcrt utime64-set-file 01c138d144ff8000",
    "ucrt loaded 1",
    "ucrt found 1",
    "ucrt stat64-old 0",
    "ucrt stat64-old-size 0000000000000004",
    "ucrt stat64-old-mtime ffffffffffffffff",
    "ucrt stat64-new-mtime 000000004fdb2bf0",
    "ucrt stat-old 0",
    "ucrt stat-old-mtime ffffffffffffffff",
    "ucrt stat-new-mtime 000000004fdb2bf0",
    "ucrt wstat64-old-mtime ffffffffffffffff",
    "ucrt find64-old-write ffffffffffffffff",
    "ucrt find-old-write ffffffffffffffff",
    "ucrt find-new-write 000000004fdb2bf0",
    "ucrt utime64-old ffffffffffffffff",
    "ucrt utime64-old-errno 16",
    "ucrt utime64-old-file kept",
    "ucrt utime-old ffffffffffffffff",
    "ucrt utime-old-errno 16",
    "ucrt utime-old-file kept",
    "ucrt utime64-set 0",
    "ucrt utime64-set-file 01c138d144ff8000",
    "end done 0",
];

/// What the host's file system makes of 1601-01-01 00:00:00.0000001 as
/// a file's write time, as a FILETIME (ext4 keeps nothing before 1901
/// and sets its first second; tmpfs keeps it); None if it refuses it.
fn host_first_time(folder: &std::path::Path) -> Option<u64> {
    const EPOCH: u64 = 116_444_736_000_000_000;
    let probe = folder.join("first-time.probe");
    std::fs::write(&probe, b"x").unwrap();
    let file = std::fs::OpenOptions::new().write(true).open(&probe).unwrap();
    let first = std::time::UNIX_EPOCH.checked_sub(std::time::Duration::new((EPOCH - 1) / 10_000_000, ((EPOCH - 1) % 10_000_000) as u32 * 100))?;
    let set = file.set_times(std::fs::FileTimes::new().set_modified(first));
    let got = std::fs::metadata(&probe).unwrap().modified().unwrap();
    let _ = std::fs::remove_file(&probe);
    set.ok()?;
    Some(match got.duration_since(std::time::UNIX_EPOCH) {
        Ok(after) => EPOCH + (after.as_nanos() / 100) as u64,
        Err(before) => EPOCH - before.duration().as_nanos().div_ceil(100) as u64,
    })
}

#[test]
#[ignore = "runs a guest program in the headless runner: `make test-real`"]
fn a_program_keeps_attributes_and_finds_8_3_names() {
    for (exe, bytes) in [("ATTRIB.EXE", ATTRIB_EXE), ("ATTRIB32.EXE", ATTRIB32_EXE)] {
        let drive = std::env::temp_dir().join(format!("otw-attrib-{}-{exe}", std::process::id()));
        let _ = std::fs::remove_dir_all(&drive);
        std::fs::create_dir_all(drive.join("OTW")).unwrap();
        std::fs::write(drive.join("OTW").join(exe), bytes).unwrap();
        let first = host_first_time(&drive);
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
        let lines: Vec<&str> = stdout.lines().map(str::trim).filter(|l| ["attr ", "short ", "pattern ", "times ", "msvcrt ", "ucrt ", "end "].iter().any(|c| l.starts_with(c))).collect();
        // (Linux keeps a birth time no call sets: macOS and Windows set it.)
        let settable = |l: &&str| cfg!(target_os = "macos") || !(l.starts_with("times ") && l.contains("-created "));
        // (1601 as the host keeps it; not looked at if it keeps none.)
        let in_1601 = |l: &&str| first.is_some() || !l.starts_with("times y1601-");
        let first = format!("{:016x}", first.unwrap_or(0));
        let expected: Vec<String> = EXPECTED.iter().copied().filter(settable).filter(in_1601).map(|l| l.replace("FIRST", &first)).collect();
        let lines: Vec<&str> = lines.into_iter().filter(settable).filter(in_1601).collect();
        assert_eq!(lines, expected, "{context}");
        assert!(stdout.contains("guest exited with status 0x00000000"), "{context}");
    }
}
