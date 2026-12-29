//! Tests of the host file layer: a test's drives, shown folders, the token's access checks, the redirector, searches.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::*;
use crate::win32::security::Sid;

struct Drive(PathBuf);

impl Drop for Drive {
    fn drop(&mut self) {
        TEST_DRIVE.with(|d| *d.borrow_mut() = None);
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn drive(tag: &str) -> Drive {
    let root = std::env::temp_dir().join(format!("otw-access-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    for dir in ["WINDOWS/system32/config", "Program Files/Game", "Users/Alice/Documents", "Users/Bob/Documents", "Users/Public", "ProgramData"] {
        std::fs::create_dir_all(root.join(dir)).unwrap();
    }
    std::fs::write(root.join("WINDOWS/WIN.INI"), b"[windows]\r\n").unwrap();
    std::fs::write(root.join("WINDOWS/system32/config/SAM"), b"secret").unwrap();
    std::fs::write(root.join("Users/Bob/Documents/diary.txt"), b"bob's").unwrap();
    TEST_DRIVE.with(|d| *d.borrow_mut() = Some(root.clone()));
    Drive(root)
}

#[test]
fn a_test_without_a_drive_gets_the_processs_own_not_the_users() {
    TEST_DRIVE.with(|d| *d.borrow_mut() = None);
    if std::env::var_os("OTW_DRIVE_C").is_some() {
        return;
    }
    let drive = drive_root();
    assert_eq!(drive, std::env::temp_dir().join(format!("otw-lib-tests-{}", std::process::id())));
    assert!(drive.is_dir());
    assert_eq!(drive_root(), drive, "one per process");
    if let Some(home) = std::env::var_os("HOME") {
        assert!(!drive.starts_with(PathBuf::from(home).join(".otw")));
    }
}

/// #891: the fonts folder shows OTW's set of fonts, on a host the
/// files of `fonts/` beside the sources. A program that writes a file
/// of one of their names there (LibreOffice's installer: its own
/// Carlito, Caladea, DejaVu and Liberation) or deletes one changes
/// the drive's file, never OTW's: it wrote over the committed fonts,
/// and a unit test that read the set afterwards found the installer's
/// Carlito ("Carlito", not "Carlito Regular").
#[test]
fn a_program_writing_into_the_fonts_folder_leaves_otws_own_fonts_alone() {
    let drive = TestDir::drive("fonts-folder");
    let ctx = ApiContext::default();
    let guest = b"C:\\WINDOWS\\Fonts\\DejaVuSans.ttf";
    let own = crate::win32::fonts::db().host_path("DejaVuSans.ttf").expect("in OTW's set");
    let before = std::fs::read(&own).unwrap();
    assert_eq!(resolve(&ctx, guest, FileOp::Read).unwrap(), own, "shown in the fonts folder");
    // Opened to write: the program's own copy, on the drive.
    let mine = resolve(&ctx, guest, FileOp::Write).unwrap();
    assert!(mine != own && mine.starts_with(&*drive), "{}", mine.display());
    assert_eq!(std::fs::read(&mine).unwrap(), before, "a copy of what was there");
    std::fs::write(&mine, b"an installer's font").unwrap();
    // What it wrote is what it reads back; OTW's file is as it was.
    let read = resolve(&ctx, guest, FileOp::Read).unwrap();
    assert_eq!(std::fs::read(read).unwrap(), b"an installer's font");
    assert_eq!(std::fs::read(&own).unwrap(), before);
    // Deleting takes the drive's file, if any; never OTW's.
    assert_ne!(resolve(&ctx, guest, FileOp::Delete).ok(), Some(own.clone()));
    assert_ne!(resolve(&ctx, b"C:\\WINDOWS\\Fonts\\Carlito-Regular.ttf", FileOp::Delete).ok(), crate::win32::fonts::db().host_path("Carlito-Regular.ttf"));
    assert!(own.is_file());
}

/// #892: `host_path` is the drive's own file for every path, a font
/// of OTW's set in the fonts folder too: its callers rename, delete
/// and mark what they get (moves put off until restart, a broker's
/// delete, attributes set through a handle). The file OTW shows there
/// is `shown_path`'s, to read; `shown_only` knows it, and a path that
/// shows one, until the drive has a file of the name.
#[test]
fn host_path_is_the_drives_own_file_never_one_otw_only_shows() {
    let drive = TestDir::drive("fonts-host-path");
    let ctx = ApiContext::default();
    let guest = b"C:\\WINDOWS\\Fonts\\Carlito-Bold.ttf";
    let own = crate::win32::fonts::db().host_path("Carlito-Bold.ttf").expect("in OTW's set");
    let on_drive = host_path(guest).unwrap();
    assert!(on_drive != own && on_drive.starts_with(&*drive), "{}", on_drive.display());
    assert!(!on_drive.exists());
    assert_eq!(shown_path(guest).unwrap(), own);
    assert!(shown_only(&own) && !shown_only(&on_drive));
    assert!(shows_only(guest) && shows_only(b"c:/windows/fonts/carlito-bold.ttf") && shows_only(b"\\\\?\\C:\\WINDOWS\\Fonts\\Carlito-Bold.ttf"));
    assert!(!shows_only(b"C:\\WINDOWS\\Fonts\\not-a-font.ttf") && !shows_only(b"C:\\WINDOWS\\Fonts") && !shows_only(b"C:\\WINDOWS\\WIN.INI"));
    // Reading and listing are of the file shown; every other kind of
    // access is the drive's.
    for op in [FileOp::Read, FileOp::List] {
        assert_eq!(resolve(&ctx, guest, op).unwrap(), own, "{op:?}");
    }
    for op in [FileOp::Delete, FileOp::CreateFolder, FileOp::Write] {
        assert_ne!(resolve(&ctx, guest, op).ok(), Some(own.clone()), "{op:?}");
    }
    // The drive has its own now (the write copied it): shown.
    assert!(on_drive.is_file());
    assert_eq!(shown_path(guest).unwrap(), on_drive);
    assert!(!shows_only(guest));
}

/// #933: when the run ends, a drive that showed a host folder says
/// what it held of its own (the files the program made or changed
/// there, which go with it) and how to keep such files; nothing when
/// the program wrote nothing there.
#[cfg(unix)]
#[test]
fn a_drive_that_shows_a_folder_says_what_is_dropped_with_it() {
    let temp = TestDir::new("parting-temp");
    let host = TestDir::new("parting-host");
    ::std::fs::create_dir_all(host.join("Data")).unwrap();
    ::std::fs::write(host.join("SETUP.EXE"), b"MZ").unwrap();
    ::std::fs::write(host.join("Data/a.cab"), b"cab").unwrap();
    ::std::fs::write(host.join("Data/b.cab"), b"cab").unwrap();
    let drive = make_shown_drive(&temp, 'D', &host).unwrap();
    // Read and listed only: links, nothing of its own.
    assert_eq!((drive.own_files(), drive.parting_words()), (0, None));
    // A folder that became the drive's own to hold a new file still
    // holds links to the host's files: one file is the drive's.
    ::std::fs::remove_file(drive.view.join("Data")).unwrap();
    show_folder(&drive.view.join("Data"), &host.join("Data")).unwrap();
    ::std::fs::write(drive.view.join("Data/new.txt"), b"made").unwrap();
    assert_eq!(drive.own_files(), 1);
    let words = drive.parting_words().unwrap();
    assert!(words.contains("held 1 file the program wrote") && words.contains("it is dropped"), "{words}");
    // A copy made to write, and a file in a new folder.
    ::std::fs::remove_file(drive.view.join("SETUP.EXE")).unwrap();
    copy_with_time(&host.join("SETUP.EXE"), &drive.view.join("SETUP.EXE")).unwrap();
    ::std::fs::create_dir_all(drive.view.join("Out/Deep")).unwrap();
    ::std::fs::write(drive.view.join("Out/Deep/log.txt"), b"log").unwrap();
    assert_eq!(drive.own_files(), 3);
    let words = drive.parting_words().unwrap();
    assert!(words.starts_with(&format!("drive D: showed {} and held 3 files the program wrote or changed there; they are dropped", host.display())), "{words}");
    assert!(words.ends_with(&format!("OTW_DRIVE_D={}", host.display())), "{words}");
    let view = drive.view.clone();
    drop(drive);
    assert!(!view.exists());
    assert_eq!(::std::fs::read_dir(host.join("Data")).unwrap().count(), 2, "the folder is as it was");
    assert_eq!(::std::fs::read(host.join("SETUP.EXE")).unwrap(), b"MZ");
}

/// #933: what a handle is on is asked of the handle. One opened to
/// read on a file a drive shows is on the host's file whatever its
/// path shows later: the drive's own copy (another open wrote), or
/// nothing (the link was renamed). One opened on the drive's own file
/// is not.
#[cfg(unix)]
#[test]
fn a_handle_on_a_shown_file_stays_one_when_its_path_becomes_the_drives_own() {
    let _drive = TestDir::drive("onshown-drive");
    let host = TestDir::new("onshown-host");
    ::std::fs::write(host.join("a.txt"), b"host a").unwrap();
    ::std::fs::write(host.join("b.txt"), b"host b").unwrap();
    // (No drive shows a folder yet: nothing is asked of the host.)
    let plain = ::std::fs::File::open(host.join("a.txt")).unwrap();
    assert!(!open_on_shown(&plain));
    let view = TestDir::new("onshown-view");
    test_show_as_drive(b'D', &view, &host);
    let ctx = ApiContext::default();
    let through_link = open_host(&resolve(&ctx, b"D:\\a.txt", FileOp::Read).unwrap(), true, false, false, false, false).unwrap();
    assert!(open_on_shown(&through_link) && open_on_shown(&through_link.try_clone().unwrap()) && shows_only(b"D:\\a.txt"));
    // Another open, to write: the path is the drive's own copy now.
    let mine = resolve(&ctx, b"D:\\a.txt", FileOp::Write).unwrap();
    let own = open_host(&mine, true, true, false, false, false).unwrap();
    assert!(!shows_only(b"D:\\a.txt"), "the path no longer says");
    assert!(open_on_shown(&through_link) && open_on_shown(&through_link.try_clone().unwrap()), "the handle does");
    assert!(!open_on_shown(&own));
    // The link renamed while a handle is on the file it led to.
    let other = open_host(&resolve(&ctx, b"D:\\b.txt", FileOp::Read).unwrap(), true, false, false, false, false).unwrap();
    move_host(&view.join("b.txt"), &view.join("c.txt")).unwrap();
    assert!(!shows_only(b"D:\\b.txt") && open_on_shown(&other));
    TEST_DRIVES.with(|d| d.borrow_mut().clear());
}

/// #933: a file that is replaced whole is not copied first. Resolved
/// in `replacing_whole`, a file a drive shows stays a link (the
/// folders on the way are the drive's own, as for any change);
/// `replace_shown` puts an empty file of the drive's own in its place
/// when the caller is about to write; a read-only one is left and
/// reported, and nothing is ever written through the link. A caller
/// that writes what `host_path` gives asks `host_path_to_write`.
#[cfg(unix)]
#[test]
fn a_shown_file_replaced_whole_is_not_copied_first() {
    use ::std::os::unix::fs::PermissionsExt;
    let _drive = TestDir::drive("replacing-drive");
    let host = TestDir::new("replacing-host");
    ::std::fs::create_dir_all(host.join("Data")).unwrap();
    for name in ["Data/big.bin", "Data/locked.bin", "Data/other.bin", "dump.dmp"] {
        ::std::fs::write(host.join(name), format!("the host's {name}")).unwrap();
    }
    ::std::fs::set_permissions(host.join("Data/locked.bin"), ::std::fs::Permissions::from_mode(0o444)).unwrap();
    let view = TestDir::new("replacing-view");
    test_show_as_drive(b'D', &view, &host);
    let ctx = ApiContext::default();
    let is_link = |name: &str| ::std::fs::symlink_metadata(view.join(name)).unwrap().file_type().is_symlink();
    // Resolved to be replaced: the folder is the drive's, the file
    // still the link; outside `replacing_whole` a copy, as before.
    let big = replacing_whole(|| resolve(&ctx, b"D:\\Data\\big.bin", FileOp::Write)).unwrap();
    assert!(!is_link("Data") && is_link("Data/big.bin") && shown_only(&big));
    resolve(&ctx, b"D:\\Data\\other.bin", FileOp::Write).unwrap();
    assert!(!is_link("Data/other.bin"));
    assert_eq!(::std::fs::read(view.join("Data/other.bin")).unwrap(), b"the host's Data/other.bin");
    // Not written while it is the link; then an empty file of the
    // drive's own, which is.
    assert_eq!(open_host(&big, true, true, false, true, false).err(), Some(5));
    assert!(replace_shown(&big));
    assert!(!is_link("Data/big.bin") && !shown_only(&big));
    assert_eq!(::std::fs::read(&big).unwrap(), b"");
    assert_eq!(::std::fs::read_dir(view.join("Data")).unwrap().count(), 3, "nothing left beside it");
    assert!(replace_shown(&big), "the drive's own already");
    assert!(replace_shown(&view.join("Data/none.bin")), "one that is not there is made by the caller");
    // A read-only file is not replaced: left a link, and said so.
    let locked = replacing_whole(|| resolve(&ctx, b"D:\\Data\\locked.bin", FileOp::Write)).unwrap();
    assert!(!replace_shown(&locked) && is_link("Data/locked.bin"));
    // Opened to be emptied (the C runtimes' "w", _lcreat): no copy,
    // the new file is the drive's.
    ::std::fs::write(host.join("Data/w.txt"), b"the host's w").unwrap();
    ::std::os::unix::fs::symlink(host.join("Data/w.txt"), view.join("Data/w.txt")).unwrap();
    let handle = open_file(&ctx, b"D:\\Data\\w.txt", true, true, true, true, false).unwrap();
    assert!(!is_link("Data/w.txt"));
    close_file(&ctx, handle);
    assert_eq!(::std::fs::read(view.join("Data/w.txt")).unwrap(), b"");
    // A writer of its own: the drive's copy, not the host's file.
    let dump = host_path_to_write(b"D:\\dump.dmp").unwrap();
    assert!(!is_link("dump.dmp") && !shown_only(&dump));
    ::std::fs::write(&dump, b"written").unwrap();
    for name in ["Data/big.bin", "Data/locked.bin", "Data/other.bin", "dump.dmp"] {
        assert_eq!(::std::fs::read(host.join(name)).unwrap(), format!("the host's {name}").into_bytes());
    }
    assert_eq!(::std::fs::read(host.join("Data/w.txt")).unwrap(), b"the host's w");
    ::std::fs::set_permissions(host.join("Data/locked.bin"), ::std::fs::Permissions::from_mode(0o644)).unwrap();
    TEST_DRIVES.with(|d| d.borrow_mut().clear());
}

/// #894: the folder of a program started from outside drive C: is
/// shown as drive D: through a folder of the run's own, which holds
/// links to its entries and is gone after the run, with what the
/// program wrote; the folder shown is as it was. One a killed run
/// left is removed by the next.
#[cfg(unix)]
#[test]
fn a_drive_that_shows_a_folder_is_made_for_the_run_and_gone_after_it() {
    let temp = TestDir::new("shown-temp");
    let host = TestDir::new("shown-host");
    ::std::fs::create_dir_all(host.join("Data")).unwrap();
    ::std::fs::write(host.join("SETUP.EXE"), b"MZ").unwrap();
    ::std::fs::write(host.join("Data/a.cab"), b"cab").unwrap();
    // What two runs left: one whose process is gone (no process has
    // the largest id there is), one whose process is there (this
    // test's parent, or the first process).
    let gone = temp.join(format!("otw-drive-D-{}", i32::MAX));
    let parent = ::std::os::unix::process::parent_id();
    let live = temp.join(format!("otw-drive-D-{parent}"));
    for left in [&gone, &live] {
        ::std::fs::create_dir_all(left).unwrap();
        ::std::os::unix::fs::symlink(host.join("SETUP.EXE"), left.join("SETUP.EXE")).unwrap();
    }
    ::std::fs::create_dir_all(temp.join("otw-drive-E-1x")).unwrap();
    let drive = make_shown_drive(&temp, 'D', &host).unwrap();
    assert_eq!(drive.view, temp.join(format!("otw-drive-D-{}", ::std::process::id())));
    assert!(!gone.exists() && live.is_dir() && temp.join("otw-drive-E-1x").is_dir(), "only a run's that is over is removed");
    // The drive's folder: a link to each entry, which reads as it.
    let mut names: Vec<String> = ::std::fs::read_dir(&drive.view).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
    names.sort();
    assert_eq!(names, ["Data", "SETUP.EXE"]);
    for name in &names {
        assert!(::std::fs::symlink_metadata(drive.view.join(name)).unwrap().file_type().is_symlink(), "{name}");
    }
    assert_eq!(::std::fs::read(drive.view.join("Data/a.cab")).unwrap(), b"cab");
    // A program wrote a file of its own there; the run ends.
    ::std::fs::write(drive.view.join("made.txt"), b"x").unwrap();
    let view = drive.view.clone();
    drop(drive);
    assert!(!view.exists(), "gone with the run");
    assert_eq!(::std::fs::read(host.join("SETUP.EXE")).unwrap(), b"MZ");
    assert_eq!(::std::fs::read(host.join("Data/a.cab")).unwrap(), b"cab");
    assert_eq!(::std::fs::read_dir(&*host).unwrap().count(), 2, "nothing was put there");
    // A folder shown from inside itself (a program in the temporary
    // folder) holds no link to itself.
    let inside = host.join("view");
    show_folder(&inside, &host).unwrap();
    assert!(!inside.join("view").exists());
    assert!(inside.join("SETUP.EXE").is_file());
}

/// #894: a file of the folder a drive shows is on that drive, by any
/// way of asking: the program's own path (`guest_path_of`), reading,
/// listing. Changing it gives the drive's own: a folder on the way
/// becomes a real folder of links, a file opened to write a copy with
/// the file's time; a file deleted or renamed is not copied first.
/// `shown_only` and `shows_only` know the host's file until then.
#[cfg(unix)]
#[test]
fn what_a_program_changes_on_a_drive_that_shows_a_folder_is_the_drives_own() {
    let _drive = TestDir::drive("shown-c");
    let host = TestDir::new("shown-own-host");
    let view = TestDir::new("shown-own-view");
    ::std::fs::create_dir_all(host.join("Data/More")).unwrap();
    for name in ["APP.EXE", "Data/a.txt", "Data/b.txt", "Data/More/c.txt"] {
        ::std::fs::write(host.join(name), name).unwrap();
    }
    let old = ::std::time::SystemTime::UNIX_EPOCH + ::std::time::Duration::from_secs(1_000_000_000);
    ::std::fs::File::options().write(true).open(host.join("Data/a.txt")).unwrap().set_modified(old).unwrap();
    assert_eq!(drive_shows(b'D'), None);
    assert!(!shows_only(b"D:\\APP.EXE"));
    test_show_as_drive(b'D', &view, &host);
    let link = |name: &str| ::std::fs::symlink_metadata(view.join(name)).unwrap().file_type().is_symlink();
    assert_eq!(drive_shows(b'd').as_deref(), Some(&*host));
    assert_eq!(drive_letter_root(b'D').as_deref(), Some(&*view));
    assert_ne!(drive_letters() & 1 << 3, 0);
    assert_eq!(drive_shows(b'C'), None);
    // The program's own path, from the host file it was started from
    // and from the drive's link to it.
    assert_eq!(guest_path_of(&host.join("APP.EXE")).unwrap(), b"D:\\APP.EXE");
    assert_eq!(guest_path_of(&view.join("APP.EXE")).unwrap(), b"D:\\APP.EXE");
    assert_eq!(guest_path_of(&host.join("Data/More/c.txt")).unwrap(), b"D:\\Data\\More\\c.txt");
    // Reading and listing change nothing: links all the way.
    let ctx = ApiContext::default();
    for op in [FileOp::Read, FileOp::List] {
        let read = resolve(&ctx, b"d:\\data\\MORE\\C.TXT", op).unwrap();
        assert_eq!(read, view.join("Data/More/c.txt"));
        assert_eq!(::std::fs::read(read).unwrap(), b"Data/More/c.txt");
    }
    assert!(link("Data") && link("APP.EXE"));
    assert!(shows_only(b"D:\\Data\\a.txt") && shows_only(b"\\\\?\\D:\\APP.EXE") && shown_only(&view.join("APP.EXE")) && shown_only(&host.join("Data/a.txt")));
    assert!(!shows_only(b"D:\\Data\\none.txt") && !shows_only(b"C:\\TEMP\\x"));
    // Deleting a file: its folder is the drive's own now, the file's
    // link goes, and nothing was copied.
    let gone = resolve(&ctx, b"D:\\Data\\b.txt", FileOp::Delete).unwrap();
    assert!(!link("Data") && link("Data/b.txt") && link("Data/a.txt") && link("Data/More"));
    ::std::fs::remove_file(gone).unwrap();
    assert!(host.join("Data/b.txt").is_file());
    // Writing: a copy, with the file's bytes and time.
    let mine = resolve(&ctx, b"D:\\Data\\a.txt", FileOp::Write).unwrap();
    assert_eq!(mine, view.join("Data/a.txt"));
    assert!(!link("Data/a.txt"));
    assert_eq!(::std::fs::read(&mine).unwrap(), b"Data/a.txt");
    assert_eq!(::std::fs::metadata(&mine).unwrap().modified().unwrap(), old);
    assert!(!shows_only(b"D:\\Data\\a.txt") && !shown_only(&mine));
    ::std::fs::write(&mine, b"changed").unwrap();
    assert_eq!(::std::fs::read(host.join("Data/a.txt")).unwrap(), b"Data/a.txt");
    // A new file in a folder of the host's, and a new folder.
    let new = resolve(&ctx, b"D:\\Data\\More\\new.txt", FileOp::Write).unwrap();
    assert!(!link("Data/More") && link("Data/More/c.txt"));
    assert!(!shown_only(&new), "{} is the drive's", new.display());
    let folder = resolve(&ctx, b"D:\\Made", FileOp::CreateFolder).unwrap();
    assert_eq!(folder, view.join("Made"));
    // A folder of the host's about to be removed or renamed: the
    // drive's own, with links to what the host's holds.
    resolve(&ctx, b"D:\\Data\\More", FileOp::Delete).unwrap();
    assert!(view.join("Data/More/c.txt").is_file());
    // Moved within the drive: the link moves. Moved off it: a copy,
    // and the drive's entry goes; the host's stays.
    move_host(&view.join("APP.EXE"), &view.join("Data/APP2.EXE")).unwrap();
    assert!(link("Data/APP2.EXE") && !view.join("APP.EXE").exists());
    let out = TestDir::new("shown-own-out");
    move_host(&view.join("Data"), &out.join("Data")).unwrap();
    assert!(!view.join("Data").exists());
    for (name, bytes) in [("a.txt", &b"changed"[..]), ("APP2.EXE", b"APP.EXE"), ("More/c.txt", b"Data/More/c.txt")] {
        assert!(::std::fs::symlink_metadata(out.join("Data").join(name)).unwrap().is_file(), "{name}");
        assert_eq!(::std::fs::read(out.join("Data").join(name)).unwrap(), bytes);
    }
    // The host folder: every file as it was, nothing more.
    for name in ["APP.EXE", "Data/a.txt", "Data/b.txt", "Data/More/c.txt"] {
        assert_eq!(::std::fs::read(host.join(name)).unwrap(), name.as_bytes(), "{name}");
    }
    assert_eq!(::std::fs::metadata(host.join("Data/a.txt")).unwrap().modified().unwrap(), old);
    assert_eq!(::std::fs::read_dir(host.join("Data")).unwrap().count(), 3);
    assert_eq!(::std::fs::read_dir(host.join("Data/More")).unwrap().count(), 1);
}

#[test]
fn a_folder_opens_for_listing_on_every_host() {
    // #398: a sandbox's broker opens the folder FindFirstFile lists
    // (NtOpenFile, FILE_DIRECTORY_FILE) as a host file; a Windows host
    // refused it without FILE_FLAG_BACKUP_SEMANTICS.
    let dir = TestDir::new("open-folder");
    std::fs::create_dir_all(dir.join("fonts")).unwrap();
    assert!(open_host(&dir.join("fonts"), true, false, false, false, false).is_ok());
    assert!(open_host(&dir.join("fonts"), false, false, false, false, false).is_ok());
    assert_eq!(open_host(&dir.join("none"), true, false, false, false, false).err(), Some(2));
}

#[test]
fn a_tests_folder_goes_when_the_test_ends_passed_or_failed() {
    // #190: passed.
    let dir = TestDir::drive("testdir-passed");
    let path = dir.to_path_buf();
    assert!(path.is_dir());
    assert_eq!(drive_root(), path);
    drop(dir);
    assert!(!path.exists());
    assert_ne!(drive_root(), path, "no longer drive C:");
    // Failed: the panic unwinds through the guard.
    let made = ::std::cell::RefCell::new(None);
    let failed = ::std::panic::catch_unwind(::std::panic::AssertUnwindSafe(|| {
        let dir = TestDir::new("testdir-failed");
        *made.borrow_mut() = Some(dir.to_path_buf());
        std::fs::write(dir.join("file"), b"x").unwrap();
        panic!("a failing assertion");
    }));
    assert!(failed.is_err());
    assert!(!made.into_inner().expect("made").exists());
}

#[test]
fn two_tests_folders_of_the_same_name_are_their_own() {
    // #600: two shell tests both named their fixture "tasks"; with one
    // folder for the name, the second emptied the first's drive C:
    // (its task file gone, the logon task never ran).
    let first = TestDir::new("testdir-same");
    std::fs::write(first.join("task"), b"x").unwrap();
    let second = TestDir::new("testdir-same");
    assert_ne!(first.to_path_buf(), second.to_path_buf());
    assert!(first.join("task").is_file(), "the second did not empty the first");
    drop(second);
    assert!(first.join("task").is_file(), "nor did it remove the first as it went");
}

#[test]
fn a_kept_folder_goes_with_the_tests_thread() {
    // #190: a helper's folder lives as long as the test's thread
    // (libtest runs each test on one of its own), pass or fail.
    let passed = ::std::thread::spawn(|| TestDir::drive("testdir-kept").kept()).join().unwrap();
    assert!(!passed.exists());
    let (tx, rx) = ::std::sync::mpsc::channel();
    let failed = ::std::thread::spawn(move || {
        let path = TestDir::new("testdir-kept-failed").kept();
        tx.send(path.clone()).unwrap();
        assert!(path.is_dir());
        panic!("a failing assertion");
    })
    .join();
    assert!(failed.is_err());
    assert!(!rx.recv().unwrap().exists());
}

fn alice() -> Token {
    Token::user("Alice", Sid::new(5, &[21, 1, 2, 3, 1000]), true, "C:\\Users\\Alice", false)
}

fn context(token: Token) -> ApiContext {
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().token = token;
    ctx
}

/// 64-bit Windows' file system redirector for a 32-bit program
/// (#37): `System32` is `SysWOW64` (but for a few folders) and
/// `Sysnative` the 64-bit system folder.
#[test]
fn a_32_bit_programs_system32_is_syswow64() {
    let path = |p: &str| wow64_path(p.as_bytes()).map(|p| String::from_utf8(p).unwrap());
    assert_eq!(path("C:\\WINDOWS\\System32\\msvcp140.dll").as_deref(), Some("C:\\WINDOWS\\SysWOW64\\msvcp140.dll"));
    assert_eq!(path("c:\\windows\\SYSTEM32").as_deref(), Some("C:\\WINDOWS\\SysWOW64"));
    assert_eq!(path("C:\\WINDOWS\\system32\\drivers\\etc\\hosts"), None);
    assert_eq!(path("C:\\WINDOWS\\system32\\spool\\x"), None);
    assert_eq!(path("C:\\WINDOWS\\system32\\drivers\\x.sys").as_deref(), Some("C:\\WINDOWS\\SysWOW64\\drivers\\x.sys"));
    assert_eq!(path("C:\\WINDOWS\\Sysnative\\cmd.exe").as_deref(), Some("C:\\WINDOWS\\SYSTEM32\\cmd.exe"));
    assert_eq!(path("C:\\WINDOWS\\System32x\\a"), None);
    assert_eq!(path("C:\\WINDOWS\\SYSTEM\\a.dll"), None);
    let other = |p: &str| other_system_folder(p.as_bytes()).map(|p| String::from_utf8(p).unwrap());
    assert_eq!(other("C:\\WINDOWS\\SysWOW64\\a.dll").as_deref(), Some("C:\\WINDOWS\\SYSTEM\\a.dll"));
    assert_eq!(other("c:\\windows\\system\\a.dll").as_deref(), Some("C:\\WINDOWS\\SysWOW64\\a.dll"));
    assert_eq!(other("C:\\WINDOWS\\SysWOW64\\sub\\a.dll"), None);
    assert_eq!(other("C:\\WINDOWS\\SYSTEM32\\a.dll"), None);
}

/// A 32-bit program under WOW64 opens SysWOW64's file by its System32
/// path, and a 32-bit system file a drive kept in `SYSTEM` from before
/// SysWOW64 (or a Windows 95 program's look in `SYSTEM` for one in
/// SysWOW64) is still found; a 64-bit file there is not taken for it.
#[test]
fn a_32_bit_program_finds_its_system_files_in_either_folder() {
    let drive = drive("wow64-files");
    for dir in ["WINDOWS/SYSTEM", "WINDOWS/SysWOW64", "WINDOWS/system32"] {
        std::fs::create_dir_all(drive.0.join(dir)).unwrap();
    }
    std::fs::write(drive.0.join("WINDOWS/SysWOW64/new32.dll"), b"MZ").unwrap();
    std::fs::write(drive.0.join("WINDOWS/SYSTEM/old32.dll"), b"MZ").unwrap();
    std::fs::write(drive.0.join("WINDOWS/system32/real.dll"), b"MZ").unwrap();
    // A PE32+ image (PE header at 0x40, optional header magic 0x20B).
    let mut x64 = vec![0u8; 0x60];
    x64[..2].copy_from_slice(b"MZ");
    x64[0x3C] = 0x40;
    x64[0x40..0x44].copy_from_slice(b"PE\0\0");
    x64[0x58..0x5A].copy_from_slice(&0x20Bu16.to_le_bytes());
    std::fs::write(drive.0.join("WINDOWS/SYSTEM/only64.dll"), &x64).unwrap();
    let ctx = context(Token::legacy());
    ctx.shared.borrow_mut().needs_nt = true;
    // The drive's system folder is `system32`, as drive() makes it: a
    // second `System32` beside it was a different folder on Linux (which
    // one a lookup took depended on the order the folder listed) and the
    // same one on the Mac. Paths are compared without case: on a
    // case-insensitive host file system a path in the guest's case
    // already names the file, and the lookup keeps that spelling. And
    // with one separator: a Windows host's path joins its parts with
    // `\` where the test's own uses `/`.
    let fold = |p: std::path::PathBuf| p.to_string_lossy().to_lowercase().replace('\\', "/");
    let found = |ctx: &ApiContext, p: &str| resolve(ctx, p.as_bytes(), FileOp::Read).ok().filter(|h| h.exists()).map(fold);
    assert_eq!(found(&ctx, "C:\\WINDOWS\\System32\\new32.dll"), Some(fold(drive.0.join("WINDOWS/SysWOW64/new32.dll"))));
    assert_eq!(found(&ctx, "C:\\WINDOWS\\SysWOW64\\old32.dll"), Some(fold(drive.0.join("WINDOWS/SYSTEM/old32.dll"))));
    assert_eq!(found(&ctx, "C:\\WINDOWS\\System32\\old32.dll"), Some(fold(drive.0.join("WINDOWS/SYSTEM/old32.dll"))));
    assert_eq!(found(&ctx, "C:\\WINDOWS\\SysWOW64\\only64.dll"), None);
    assert_eq!(found(&ctx, "C:\\WINDOWS\\System32\\real.dll"), None);
    assert_eq!(found(&ctx, "C:\\WINDOWS\\Sysnative\\real.dll"), Some(fold(drive.0.join("WINDOWS/system32/real.dll"))));
    assert_eq!(found(&ctx, "C:\\WINDOWS\\Sysnative\\only64.dll"), Some(fold(drive.0.join("WINDOWS/SYSTEM/only64.dll"))));
    assert_eq!(found(&ctx, "C:\\WINDOWS\\Sysnative\\new32.dll"), None);
    assert_eq!(found(&ctx, "C:\\WINDOWS\\SYSTEM\\new32.dll"), None);
    // Writing is not redirected to the other folder.
    assert_eq!(resolve(&ctx, b"C:\\WINDOWS\\SysWOW64\\old32.dll", FileOp::Write).map(fold).unwrap(), fold(drive.0.join("WINDOWS/SysWOW64/old32.dll")));
    // Past the redirector (Windows Installer's writes): the path itself.
    assert_eq!(resolve_unredirected(&ctx, b"C:\\WINDOWS\\System32\\real.dll", FileOp::Read).map(fold).unwrap(), fold(drive.0.join("WINDOWS/system32/real.dll")));
    // A Windows 95 program: no System32 redirection; its SYSTEM shows
    // SysWOW64's 32-bit files.
    let old = context(Token::legacy());
    assert_eq!(found(&old, "C:\\WINDOWS\\System32\\real.dll"), Some(fold(drive.0.join("WINDOWS/system32/real.dll"))));
    assert_eq!(found(&old, "C:\\WINDOWS\\SYSTEM\\new32.dll"), Some(fold(drive.0.join("WINDOWS/SysWOW64/new32.dll"))));
    // A 64-bit program: neither.
    let x64 = context(Token::legacy());
    x64.shared.borrow_mut().x64 = true;
    assert_eq!(found(&x64, "C:\\WINDOWS\\SYSTEM\\new32.dll"), None);
    assert_eq!(found(&x64, "C:\\WINDOWS\\System32\\real.dll"), Some(fold(drive.0.join("WINDOWS/system32/real.dll"))));
}

/// #2230: a 64-bit program finds OTW's built-in programs, whose files are
/// in `SYSTEM`, where Windows has them. node-pty asks GetFileAttributes
/// for `C:\WINDOWS\system32\cmd.exe` before it starts it ("File not found"
/// left VS Code's terminal empty).
#[test]
fn a_64_bit_program_finds_a_built_in_program_in_system32() {
    let drive = drive("system32-builtin");
    for dir in ["WINDOWS/SYSTEM/sub", "WINDOWS/system32"] {
        std::fs::create_dir_all(drive.0.join(dir)).unwrap();
    }
    std::fs::write(drive.0.join("WINDOWS/SYSTEM/CMD.EXE"), b"MZ built in").unwrap();
    std::fs::write(drive.0.join("WINDOWS/SYSTEM/both.exe"), b"MZ system").unwrap();
    std::fs::write(drive.0.join("WINDOWS/system32/both.exe"), b"MZ system32").unwrap();
    let ctx = context(Token::legacy());
    ctx.shared.borrow_mut().x64 = true;
    let read = |p: &str| resolve(&ctx, p.as_bytes(), FileOp::Read).ok().and_then(|h| std::fs::read(h).ok());
    assert_eq!(read("C:\\WINDOWS\\system32\\cmd.exe").as_deref(), Some(b"MZ built in".as_slice()));
    assert_eq!(read("C:\\WINDOWS\\system32\\both.exe").as_deref(), Some(b"MZ system32".as_slice()), "System32's own file comes first");
    // A folder there is found too (#2548), and a file nobody has stays missing.
    assert!(resolve(&ctx, b"C:\\WINDOWS\\system32\\sub", FileOp::Read).is_ok_and(|h| h.is_dir()));
    assert_eq!(read("C:\\WINDOWS\\system32\\absent.exe"), None);
    // What is written to System32 goes to System32, but for a file only
    // SYSTEM has: a second copy would never be loaded (#2548).
    let written = |p: &str| resolve(&ctx, p.as_bytes(), FileOp::Write).unwrap().to_string_lossy().to_lowercase().contains("system32");
    assert!(written("C:\\WINDOWS\\system32\\new.exe") && written("C:\\WINDOWS\\system32\\both.exe"));
    let host = resolve(&ctx, b"C:\\WINDOWS\\system32\\cmd.exe", FileOp::Write).unwrap();
    assert_eq!(std::fs::read(host).unwrap(), b"MZ built in");
}

#[test]
fn a_search_of_a_folder_finds_its_dots_first() {
    // #482: as on Windows, "." and ".." come first in a folder (not a
    // drive's root), so an empty folder is found: LibreOffice took
    // ERROR_FILE_NOT_FOUND from FindFirstFile(empty\*.*) for a folder
    // it could not open, and did not start.
    let drive = drive("dots");
    std::fs::create_dir_all(drive.0.join("ProgramData/empty")).unwrap();
    std::fs::write(drive.0.join("ProgramData/a.txt"), b"x").unwrap();
    let ctx = context(alice());
    let mut memory = crate::win32::nt6::testing::Sparse::new(4);
    let call = |memory: &mut crate::win32::nt6::testing::Sparse, name: &str, args: &[u32]| crate::win32::kernel32::dispatch(&ctx, memory, name, args).unwrap().value;
    let list = |memory: &mut crate::win32::nt6::testing::Sparse, pattern: &str| {
        memory.write_bytes(0x1000, format!("{pattern}\0").as_bytes());
        let handle = call(memory, "FindFirstFileA", &[0x1000, 0x2000]);
        let mut names = Vec::new();
        if handle != u32::MAX {
            loop {
                let name = String::from_utf8(crate::win32::read_cstr(memory, 0x2000 + 44)).unwrap();
                let directory = memory.read_u32(0x2000).unwrap() & 0x10 != 0;
                names.push(format!("{name}{}", if directory { "\\" } else { "" }));
                if call(memory, "FindNextFileA", &[handle, 0x2000]) == 0 {
                    break;
                }
            }
            call(memory, "FindClose", &[handle]);
        }
        names
    };
    assert_eq!(list(&mut memory, "C:\\ProgramData\\empty\\*.*"), [".\\", "..\\"]);
    assert_eq!(list(&mut memory, "C:\\ProgramData\\*"), [".\\", "..\\", "a.txt", "empty\\"]);
    assert_eq!(list(&mut memory, "C:\\ProgramData\\*.txt"), ["a.txt"], "a pattern the dots do not match");
    assert!(list(&mut memory, "C:\\ProgramData\\empty\\*.txt").is_empty());
    assert_eq!(ctx.shared.borrow().last_error, 2);
    assert!(!list(&mut memory, "C:\\*").contains(&".\\".to_string()), "none in a drive's root");
    // A file is no folder: no dots in it, and the search fails with
    // ERROR_DIRECTORY. NSIS's IfFileExists "file\*.*" (its test for a
    // folder) found them, and Firefox's installer copied nothing.
    assert!(list(&mut memory, "C:\\ProgramData\\a.txt\\*.*").is_empty());
    assert_eq!(ctx.shared.borrow().last_error, 267);
    assert_eq!(crate::win32::kernel32::dot_entries(b"C:\\"), Vec::<&[u8]>::new());
    assert_eq!(crate::win32::kernel32::dot_entries(b"C:\\x"), [b".".as_slice(), b"..".as_slice()]);
}

#[test]
fn a_search_lists_its_folder_once() {
    // FindNextFile listed the whole folder again on each call: 4,600
    // entries of a Windows disk's System32 took minutes.
    let drive = drive("find");
    for i in 0..5 {
        std::fs::write(drive.0.join(format!("ProgramData/f{i}.txt")), b"x").unwrap();
    }
    std::fs::write(drive.0.join("ProgramData/other.dat"), b"x").unwrap();
    let ctx = context(alice());
    let mut memory = crate::win32::nt6::testing::Sparse::new(4);
    memory.write_bytes(0x1000, b"C:\\ProgramData\\f*.txt\0");
    let call = |memory: &mut crate::win32::nt6::testing::Sparse, name: &str, args: &[u32]| crate::win32::kernel32::dispatch(&ctx, memory, name, args).unwrap().value;
    let found = |memory: &mut crate::win32::nt6::testing::Sparse| String::from_utf8(crate::win32::read_cstr(memory, 0x2000 + 44)).unwrap();
    let handle = call(&mut memory, "FindFirstFileA", &[0x1000, 0x2000]);
    assert_ne!(handle, u32::MAX);
    let mut names = vec![found(&mut memory)];
    // What the search found stays found (no listing again): the files
    // going away now does not change it.
    for i in 0..5 {
        std::fs::remove_file(drive.0.join(format!("ProgramData/f{i}.txt"))).unwrap();
    }
    while call(&mut memory, "FindNextFileA", &[handle, 0x2000]) == 1 {
        names.push(found(&mut memory));
    }
    assert_eq!(names, ["f0.txt", "f1.txt", "f2.txt", "f3.txt", "f4.txt"]);
    assert_eq!(ctx.shared.borrow().last_error, 18, "ERROR_NO_MORE_FILES");
    assert_eq!(call(&mut memory, "FindClose", &[handle]), 1);
    assert_eq!(call(&mut memory, "FindNextFileA", &[handle, 0x2000]), 0);
    assert_eq!(ctx.shared.borrow().last_error, 6, "ERROR_INVALID_HANDLE");
}

#[test]
fn every_open_goes_through_the_token() {
    let drive = drive("open");
    let ctx = context(alice());
    // Reading the system is fine; changing it, and anything of Bob's, is not.
    assert!(open_file(&ctx, b"C:\\WINDOWS\\WIN.INI", true, false, false, false, false).is_ok());
    assert_eq!(open_file(&ctx, b"C:\\WINDOWS\\WIN.INI", true, true, false, false, false), Err(5));
    assert_eq!(open_file(&ctx, b"c:\\users\\bob\\documents\\DIARY.TXT", true, false, false, false, false), Err(5));
    assert_eq!(open_file(&ctx, b"C:\\WINDOWS\\system32\\config\\SAM", true, false, false, false, false), Err(5));
    // Relative paths and `..` do not get around it.
    ctx.shared.borrow_mut().current_dir = b"C:\\Users\\Alice".to_vec();
    assert_eq!(open_file(&ctx, b"..\\Bob\\Documents\\diary.txt", true, false, false, false, false), Err(5));
    assert!(open_file(&ctx, b"Documents\\mine.txt", true, true, true, true, false).is_ok());
    assert!(drive.0.join("Users/Alice/Documents/mine.txt").exists());
    // Shared places are everyone's.
    assert!(open_file(&ctx, b"C:\\ProgramData\\app.ini", true, true, true, true, false).is_ok());
    assert!(open_file(&ctx, b"C:\\Users\\Public\\note.txt", true, true, true, true, false).is_ok());
    // The legacy user (the Linux runner) may change the system, but
    // not open the account store.
    let legacy = context(Token::legacy());
    assert!(open_file(&legacy, b"C:\\WINDOWS\\WIN.INI", true, true, false, false, false).is_ok());
    assert_eq!(open_file(&legacy, b"C:\\WINDOWS\\SYSTEM32\\CONFIG\\SAM", true, false, false, false, false), Err(5));
    assert_eq!(host_path_in(&legacy, b"C:\\WINDOWS\\system32\\config\\SAM"), None);
    assert_eq!(legacy.shared.borrow().last_error, 5);
}

#[test]
fn old_programs_write_their_own_copy_of_win_ini() {
    let drive = drive("virtual");
    let mut token = alice();
    token.virtualized = true;
    let ctx = context(token);
    let handle = open_file(&ctx, b"C:\\WINDOWS\\WIN.INI", true, true, false, false, false).unwrap();
    // The original's contents were copied before the program wrote.
    assert_eq!(read_file(&ctx, &mut crate::win32::heap::NoGuestMemory, handle, 100).unwrap(), b"[windows]\r\n");
    write_file(&ctx, &mut crate::win32::heap::NoGuestMemory, handle, b"[mine]\r\n").unwrap();
    close_file(&ctx, handle);
    let store = drive.0.join("Users/Alice/AppData/Local/VirtualStore/WINDOWS/WIN.INI");
    assert!(std::fs::read(&store).unwrap().starts_with(b"[windows]"));
    assert_eq!(std::fs::read(drive.0.join("WINDOWS/WIN.INI")).unwrap(), b"[windows]\r\n", "the real file is untouched");
    // Reads now see the copy; a new file there is the program's too.
    assert_eq!(resolve(&ctx, b"C:\\WINDOWS\\WIN.INI", FileOp::Read).unwrap(), store);
    assert!(open_file(&ctx, b"C:\\Program Files\\Game\\scores.dat", true, true, true, true, false).is_ok());
    assert!(drive.0.join("Users/Alice/AppData/Local/VirtualStore/Program Files/Game/scores.dat").exists());
    assert!(virtual_dir(&ctx, b"C:\\Program Files\\Game").is_some());
    // Executables are refused, not redirected.
    assert_eq!(open_file(&ctx, b"C:\\Program Files\\Game\\GAME.EXE", true, true, true, true, false), Err(5));
}

#[test]
fn paths_are_spelled_as_stored() {
    let _drive = drive("spell");
    let (_, stored) = translate(b"c:\\program files\\GAME\\..\\game\\x.dat").unwrap();
    assert_eq!(stored, "C:\\Program Files\\Game\\x.dat");
}

#[test]
fn a_name_is_looked_up_before_the_callers_rights_are_checked() {
    // #162: Windows finds the file first; one that is not there is
    // "not found" also where the caller could not touch it.
    let drive = drive("lookup");
    std::fs::write(drive.0.join("Program Files/Game/GAME.EXE"), b"MZ").unwrap();
    let ctx = context(alice());
    let missing = b"C:\\Program Files\\Game\\stale.lock".as_slice();
    assert_eq!(resolve(&ctx, missing, FileOp::Delete), Err(2), "ERROR_FILE_NOT_FOUND");
    assert_eq!(resolve(&ctx, b"C:\\Program Files\\Gone\\stale.lock", FileOp::Delete), Err(3), "ERROR_PATH_NOT_FOUND");
    assert_eq!(resolve(&ctx, b"C:\\Program Files\\Game\\GAME.EXE", FileOp::Delete), Err(5), "there: denied");
    // Reading another user's file.
    assert_eq!(resolve(&ctx, b"c:\\users\\bob\\documents\\none.txt", FileOp::Read), Err(2));
    assert_eq!(resolve(&ctx, b"c:\\users\\bob\\documents\\diary.txt", FileOp::Read), Err(5));
    // Making a file there is denied; a folder that is there is "already
    // there", one that is not is denied.
    assert_eq!(resolve(&ctx, missing, FileOp::Write), Err(5));
    assert_eq!(resolve(&ctx, b"C:\\Program Files\\Gone\\new.txt", FileOp::Write), Err(3));
    assert_eq!(resolve(&ctx, b"C:\\Program Files\\Game", FileOp::CreateFolder), Err(183));
    assert_eq!(resolve(&ctx, b"C:\\Program Files\\New", FileOp::CreateFolder), Err(5));
    // Writing one that must be there (opening it, not making it).
    assert_eq!(resolve_existing(&ctx, missing, FileOp::Write), Err(2));
    assert_eq!(resolve_existing(&ctx, b"C:\\Program Files\\Game\\GAME.EXE", FileOp::Write), Err(5));
    assert_eq!(open_file(&ctx, missing, true, true, false, false, false), Err(2));
    assert_eq!(open_file(&ctx, missing, true, true, true, false, false), Err(5));
    assert_eq!(open_file(&ctx, missing, true, false, false, false, false), Err(2));
    // What may be done still finds the file (or not) as before.
    assert!(resolve(&ctx, b"C:\\Users\\Alice\\Documents\\none.txt", FileOp::Delete).is_ok());
}

#[test]
fn lookup_errors_by_operation() {
    let drive = drive("lookup-ops");
    let file = drive.0.join("WINDOWS/WIN.INI");
    let folder = drive.0.join("WINDOWS");
    let missing = drive.0.join("WINDOWS/none.ini");
    let deep = drive.0.join("WINDOWS/none/none.ini");
    for op in [FileOp::Read, FileOp::List, FileOp::Delete] {
        assert_eq!(lookup_error(&missing, op, false), Some(2), "{op:?}");
        assert_eq!(lookup_error(&deep, op, false), Some(3), "{op:?}");
        assert_eq!(lookup_error(&file, op, false), None, "{op:?}");
    }
    assert_eq!(lookup_error(&missing, FileOp::Write, false), None, "making it: the denial stands");
    assert_eq!(lookup_error(&missing, FileOp::Write, true), Some(2));
    assert_eq!(lookup_error(&deep, FileOp::Write, false), Some(3));
    assert_eq!(lookup_error(&file, FileOp::Write, true), None);
    assert_eq!(lookup_error(&folder, FileOp::CreateFolder, false), Some(183));
    assert_eq!(lookup_error(&missing, FileOp::CreateFolder, false), None);
    assert_eq!(lookup_error(&deep, FileOp::CreateFolder, false), Some(3));
}

#[test]
fn fopen_to_append_writes_at_the_end_whatever_fseek_did() {
    // #580: "a" and "a+" write every time at the end of the file.
    let drive = drive("append");
    std::fs::write(drive.0.join("log.txt"), b"x").unwrap();
    let ctx = ApiContext::default();
    let mut memory = crate::win32::nt6::testing::Sparse::new(4);
    let _ = memory.write_bytes(0x1000, b"C:\\log.txt\0");
    let call = |memory: &mut crate::win32::nt6::testing::Sparse, name: &str, args: &[u32]| dispatch(&ctx, memory, name, args).unwrap().value;
    for (mode, line) in [(&b"a\0"[..], b"1\0"), (b"a+\0", b"2\0")] {
        let _ = memory.write_bytes(0x1100, mode);
        let stream = call(&mut memory, "fopen", &[0x1000, 0x1100]);
        assert_ne!(stream, 0);
        assert_eq!(call(&mut memory, "fseek", &[stream, 0, 0]), 0);
        let _ = memory.write_bytes(0x1200, line);
        call(&mut memory, "fputs", &[0x1200, stream]);
        call(&mut memory, "fclose", &[stream]);
    }
    assert_eq!(std::fs::read(drive.0.join("log.txt")).unwrap(), b"x12");
}
