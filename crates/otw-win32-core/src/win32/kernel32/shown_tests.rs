//! Tests that no file call changes a file or host folder OTW only shows on a drive.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::*;

/// #892: no file call changes a file OTW only shows on the drive (a
/// font of its own set in C:\WINDOWS\Fonts: on a host a committed
/// file of `fonts/`, which LibreOffice's installer wrote over, #891).
/// Each call that would write, replace, rename, delete or mark such a
/// file acts on the drive's own file of that name, which is what the
/// program sees there afterwards; OTW's file keeps its bytes, its
/// time and its permissions.
#[test]
fn no_file_call_changes_a_font_otw_only_shows() {
    use crate::win32::{GuestMemory, ImportName};
    let drive = crate::win32::crt::TestDir::drive("fonts-untouched");
    ::std::fs::create_dir_all(drive.join("TEMP")).unwrap();
    ::std::fs::create_dir_all(drive.join("WINDOWS/Fonts")).unwrap();
    let ctx = crate::win32::ApiContext::default();
    let mut m = crate::win32::nt6::testing::Sparse::new(4);
    let api = |m: &mut crate::win32::nt6::testing::Sparse, name: &str, strings: &[&str], rest: &[u32]| -> (u32, u32) {
        let mut args = Vec::new();
        for (i, text) in strings.iter().enumerate() {
            // (Away from where a W function's wrapper keeps its A copies.)
            let at = 0x0001_0000 + 0x4000 * i as u32;
            if name.ends_with('W') {
                m.write_bytes(at, &crate::win32::nt6::testing::wide(text)).unwrap();
            } else {
                m.write_bytes(at, &[text.as_bytes(), &[0]].concat()).unwrap();
            }
            args.push(at);
        }
        args.extend_from_slice(rest);
        ctx.shared.borrow_mut().last_error = 0;
        let value = crate::win32::dispatch_with_memory(&ctx, m, "KERNEL32.dll", &ImportName::ByName(name.into()), &args, 0).unwrap_or_else(|| panic!("{name}")).value;
        (value, ctx.shared.borrow().last_error)
    };
    let call = |m: &mut crate::win32::nt6::testing::Sparse, name: &str, args: &[u32]| -> (u32, u32) {
        ctx.shared.borrow_mut().last_error = 0;
        let value = if name == "SetFileInformationByHandle" {
            let wide: Vec<u64> = args.iter().map(|&a| u64::from(a)).collect();
            crate::win32::nt::call(&ctx, m, name, &wide).unwrap().value
        } else {
            crate::win32::dispatch_with_memory(&ctx, m, "KERNEL32.dll", &ImportName::ByName(name.into()), args, 0).unwrap_or_else(|| panic!("{name}")).value
        };
        (value, ctx.shared.borrow().last_error)
    };
    // OTW's file of a name, and all a call could change of it.
    let otws = |name: &str| crate::win32::fonts::db().host_path(name).unwrap_or_else(|| panic!("{name} is in OTW's set"));
    let state = |name: &str| {
        let path = otws(name);
        let metadata = ::std::fs::metadata(&path).unwrap();
        (::std::fs::read(&path).unwrap(), metadata.modified().unwrap(), metadata.permissions().readonly(), crate::win32::fileattr::of(&path, &metadata))
    };
    let guest = |name: &str| format!("C:\\WINDOWS\\Fonts\\{name}");
    let own = |name: &str| drive.join("WINDOWS/Fonts").join(name);
    let fresh = |tag: &str| -> String {
        ::std::fs::write(drive.join("TEMP").join(tag), format!("an installer's {tag}")).unwrap();
        format!("C:\\TEMP\\{tag}")
    };
    const NAMES: [&str; 12] = [
        "DejaVuSans.ttf", "Carlito-Regular.ttf", "Carlito-Bold.ttf", "Caladea-Regular.ttf", "Caladea-Bold.ttf", "LiberationSans-Regular.ttf",
        "LiberationSans-Bold.ttf", "LiberationSerif-Regular.ttf", "LiberationMono-Regular.ttf", "DejaVuSerif.ttf", "DejaVuSansMono.ttf", "Gelasio-Regular.ttf",
    ];
    let before: Vec<_> = NAMES.iter().map(|name| state(name)).collect();
    for name in NAMES {
        assert_eq!(api(&mut m, "GetFileAttributesA", &[&guest(name)], &[]).1, 0, "{name} shows in the fonts folder");
        assert!(!own(name).exists());
    }

    // Opened to write and written: the drive's copy (#891).
    let file = api(&mut m, "CreateFileA", &[&guest(NAMES[0])], &[0x4000_0000, 3, 0, 3, 0, 0]).0;
    assert_ne!(file, u32::MAX);
    m.write_bytes(0x3000, b"written").unwrap();
    assert_eq!(call(&mut m, "WriteFile", &[file, 0x3000, 7, 0x3100, 0]).0, 1);
    assert_eq!(call(&mut m, "CloseHandle", &[file]).0, 1);
    assert!(::std::fs::read(own(NAMES[0])).unwrap().starts_with(b"written"));
    // Made anew there (CREATE_ALWAYS), as an installer puts its font.
    let file = api(&mut m, "CreateFileA", &[&guest(NAMES[1])], &[0x4000_0000, 0, 0, 2, 0, 0]).0;
    assert_ne!(file, u32::MAX);
    assert_eq!(call(&mut m, "CloseHandle", &[file]).0, 1);
    assert_eq!(::std::fs::read(own(NAMES[1])).unwrap(), b"");
    // Copied over, moved over, moved over with MoveFileEx, replaced.
    let source = fresh("copy.ttf");
    assert_eq!(api(&mut m, "CopyFileA", &[&source, &guest(NAMES[2])], &[0]), (1, 0));
    assert_eq!(::std::fs::read(own(NAMES[2])).unwrap(), b"an installer's copy.ttf");
    let source = fresh("move.ttf");
    // (MoveFile replaces nothing: the name is taken, #1199.)
    assert_eq!(api(&mut m, "MoveFileA", &[&source, &guest(NAMES[3])], &[]), (0, 183));
    assert_eq!(::std::fs::read(own(NAMES[3])).unwrap(), before[3].0, "still what was shown");
    assert_eq!(api(&mut m, "MoveFileExA", &[&source, &guest(NAMES[3])], &[1]).0, 1);
    assert_eq!(::std::fs::read(own(NAMES[3])).unwrap(), b"an installer's move.ttf");
    let source = fresh("moveex.ttf");
    assert_eq!(api(&mut m, "MoveFileExA", &[&source, &guest(NAMES[4])], &[1]).0, 1);
    assert_eq!(::std::fs::read(own(NAMES[4])).unwrap(), b"an installer's moveex.ttf");
    let source = fresh("replace.ttf");
    assert_eq!(api(&mut m, "ReplaceFileW", &[&guest(NAMES[5]), &source], &[0, 0, 0, 0]), (1, 0));
    assert_eq!(::std::fs::read(own(NAMES[5])).unwrap(), b"an installer's replace.ttf");
    // What the program put there is what it reads back.
    let file = api(&mut m, "CreateFileA", &[&guest(NAMES[2])], &[0x8000_0000, 1, 0, 3, 0, 0]).0;
    assert_eq!(call(&mut m, "ReadFile", &[file, 0x3200, 64, 0x3100, 0]).0, 1);
    assert_eq!(m.read_bytes(0x3200, 23).unwrap(), b"an installer's copy.ttf");
    assert_eq!(call(&mut m, "CloseHandle", &[file]).0, 1);
    // Moved away or deleted: OTW's file does not go.
    assert_eq!(api(&mut m, "MoveFileA", &[&guest(NAMES[6]), "C:\\TEMP\\taken.ttf"], &[]).0, 0);
    assert_eq!(api(&mut m, "MoveFileExA", &[&guest(NAMES[6]), "C:\\TEMP\\taken.ttf"], &[1]).0, 0);
    assert!(!drive.join("TEMP/taken.ttf").exists());
    assert_eq!(api(&mut m, "DeleteFileA", &[&guest(NAMES[6])], &[]).0, 0);
    assert_eq!(api(&mut m, "MoveFileExA", &[&guest(NAMES[6])], &[0, 0]).0, 0, "MoveFileEx to nowhere deletes");
    assert_eq!(api(&mut m, "RemoveDirectoryA", &[&guest(NAMES[6])], &[]).0, 0);
    // Its attributes set: the drive's copy is read-only.
    assert_eq!(api(&mut m, "SetFileAttributesA", &[&guest(NAMES[7])], &[1]), (1, 0));
    assert!(crate::win32::fileattr::read_only(&own(NAMES[7])));
    assert_eq!(::std::fs::read(own(NAMES[7])).unwrap(), before[7].0, "a copy of what was shown");
    // Its times set through a handle opened to read: refused, as for
    // a handle without FILE_WRITE_ATTRIBUTES (a host would touch a
    // file through a handle opened to read).
    m.write_bytes(0x3300, &0x01D0_0000_0000_0000u64.to_le_bytes()).unwrap();
    let file = api(&mut m, "CreateFileA", &[&guest(NAMES[8])], &[0x8000_0000, 1, 0, 3, 0, 0]).0;
    assert_ne!(file, u32::MAX);
    assert_eq!(call(&mut m, "SetFileTime", &[file, 0, 0, 0x3300]), (0, 5));
    // (FILE_BASIC_INFO: four times, then the attributes.)
    m.write_bytes(0x3400, &[0u8; 40]).unwrap();
    m.write_bytes(0x3400 + 32, &1u32.to_le_bytes()).unwrap();
    assert_eq!(call(&mut m, "SetFileInformationByHandle", &[file, 0, 0x3400, 40]).0, 0);
    assert_eq!(call(&mut m, "CloseHandle", &[file]).0, 1);
    assert!(!own(NAMES[8]).exists(), "nothing was changed: no copy");
    // Opened with FILE_WRITE_ATTRIBUTES and dated: the drive's copy.
    let file = api(&mut m, "CreateFileA", &[&guest(NAMES[9])], &[0x100, 7, 0, 3, 0, 0]).0;
    assert_ne!(file, u32::MAX);
    assert_eq!(call(&mut m, "SetFileTime", &[file, 0, 0, 0x3300]).0, 1);
    assert_eq!(call(&mut m, "CloseHandle", &[file]).0, 1);
    assert_eq!(metadata_times(&::std::fs::metadata(own(NAMES[9])).unwrap()).2, 0x01D0_0000_0000_0000);
    assert_eq!(::std::fs::read(own(NAMES[9])).unwrap(), before[9].0);
    // A folder made by a font's name: there already.
    assert_eq!(api(&mut m, "CreateDirectoryA", &[&guest(NAMES[10])], &[0]), (0, 183));
    // The host file itself is never opened to write, whoever asks.
    for (write, create, truncate, append) in [(true, false, false, false), (false, true, false, false), (true, false, true, false), (true, false, false, true)] {
        assert_eq!(crt::open_host_with(&otws(NAMES[11]), true, write, create, truncate, false, append).err(), Some(5));
    }
    assert!(crt::open_host(&otws(NAMES[11]), true, false, false, false, false).is_ok(), "it is read");

    for (name, before) in NAMES.iter().zip(&before) {
        assert!(state(name) == *before, "{name}: OTW's own file was changed");
    }
}

/// #894: the hosted runner shows the folder of a program started from
/// outside drive C: as drive D:. No file call changes that folder (the
/// checkout's `binaries/guests`, a folder of installers): each call
/// that writes, replaces, renames, deletes or marks acts on the
/// drive's own folder, where the program finds what it did; the host
/// folder keeps its names, bytes, times and permissions.
#[cfg(unix)]
#[test]
fn no_file_call_changes_the_host_folder_a_drive_shows() {
    use crate::win32::{GuestMemory, ImportName};
    let drive = crate::win32::crt::TestDir::drive("shown-drive");
    ::std::fs::create_dir_all(drive.join("TEMP")).unwrap();
    // The host folder: files, a folder with a file and a folder in it.
    let host = crate::win32::crt::TestDir::new("shown-folder");
    const FILES: [&str; 12] =
        ["write.txt", "new.txt", "copied.txt", "moved.txt", "movedex.txt", "replaced.txt", "deleted.txt", "away.txt", "marked.txt", "dated.txt", "handle.txt", "Sub/inner.txt"];
    ::std::fs::create_dir_all(host.join("Sub/Deep")).unwrap();
    ::std::fs::create_dir_all(host.join("Empty")).unwrap();
    ::std::fs::write(host.join("Sub/Deep/low.txt"), b"the host's low.txt").unwrap();
    for name in FILES {
        ::std::fs::write(host.join(name), format!("the host's {name}")).unwrap();
    }
    // All a call could change of the folder: every entry's name, kind,
    // bytes, time and permissions.
    fn state(folder: &::std::path::Path, out: &mut Vec<(String, Option<Vec<u8>>, ::std::time::SystemTime, u32)>) {
        use ::std::os::unix::fs::PermissionsExt;
        let mut entries: Vec<_> = ::std::fs::read_dir(folder).unwrap().map(|e| e.unwrap().path()).collect();
        entries.sort();
        for path in entries {
            let metadata = ::std::fs::symlink_metadata(&path).unwrap();
            let bytes = metadata.is_file().then(|| ::std::fs::read(&path).unwrap());
            out.push((path.display().to_string(), bytes, metadata.modified().unwrap(), metadata.permissions().mode()));
            if metadata.is_dir() {
                state(&path, out);
            }
        }
    }
    let host_state = || {
        let mut out = Vec::new();
        state(&host, &mut out);
        out
    };
    // (An old time, so that a touch would show.)
    let old = ::std::time::SystemTime::UNIX_EPOCH + ::std::time::Duration::from_secs(1_000_000_000);
    for name in FILES {
        ::std::fs::File::options().write(true).open(host.join(name)).unwrap().set_modified(old).unwrap();
    }
    let before = host_state();
    assert_eq!(before.len(), 16);
    // Drive D: shows it, as the runner sets it up.
    let view = crate::win32::crt::TestDir::new("shown-view");
    crt::test_show_as_drive(b'D', &view, &host);
    let own = |name: &str| view.join(name);
    let is_own = |name: &str| ::std::fs::symlink_metadata(own(name)).is_ok_and(|m| !m.file_type().is_symlink());

    let ctx = crate::win32::ApiContext::default();
    let mut m = crate::win32::nt6::testing::Sparse::new(4);
    let api = |m: &mut crate::win32::nt6::testing::Sparse, name: &str, strings: &[&str], rest: &[u32]| -> (u32, u32) {
        let mut args = Vec::new();
        for (i, text) in strings.iter().enumerate() {
            let at = 0x0001_0000 + 0x4000 * i as u32;
            if name.ends_with('W') {
                m.write_bytes(at, &crate::win32::nt6::testing::wide(text)).unwrap();
            } else {
                m.write_bytes(at, &[text.as_bytes(), &[0]].concat()).unwrap();
            }
            args.push(at);
        }
        args.extend_from_slice(rest);
        ctx.shared.borrow_mut().last_error = 0;
        let value = crate::win32::dispatch_with_memory(&ctx, m, "KERNEL32.dll", &ImportName::ByName(name.into()), &args, 0).unwrap_or_else(|| panic!("{name}")).value;
        (value, ctx.shared.borrow().last_error)
    };
    let call = |m: &mut crate::win32::nt6::testing::Sparse, name: &str, args: &[u32]| -> (u32, u32) {
        ctx.shared.borrow_mut().last_error = 0;
        let value = if name == "SetFileInformationByHandle" {
            let wide: Vec<u64> = args.iter().map(|&a| u64::from(a)).collect();
            crate::win32::nt::call(&ctx, m, name, &wide).unwrap().value
        } else {
            crate::win32::dispatch_with_memory(&ctx, m, "KERNEL32.dll", &ImportName::ByName(name.into()), args, 0).unwrap_or_else(|| panic!("{name}")).value
        };
        (value, ctx.shared.borrow().last_error)
    };
    let guest = |name: &str| format!("D:\\{}", name.replace('/', "\\"));
    let fresh = |tag: &str| -> String {
        ::std::fs::write(drive.join("TEMP").join(tag), format!("a program's {tag}")).unwrap();
        format!("C:\\TEMP\\{tag}")
    };
    let read = |m: &mut crate::win32::nt6::testing::Sparse, path: &str| -> Vec<u8> {
        let file = api(m, "CreateFileA", &[path], &[0x8000_0000, 1, 0, 3, 0, 0]).0;
        assert_ne!(file, u32::MAX, "{path}");
        assert_eq!(call(m, "ReadFile", &[file, 0x3200, 64, 0x3100, 0]).0, 1);
        let length = m.read_u32(0x3100).unwrap();
        assert_eq!(call(m, "CloseHandle", &[file]).0, 1);
        m.read_bytes(0x3200, length as usize).unwrap()
    };

    // The drive shows the folder: every file is there and reads as the
    // host's, in any case, in the folder below too; the drive lists it.
    for name in FILES {
        assert_eq!(api(&mut m, "GetFileAttributesA", &[&guest(name)], &[]).0 & 0x10, 0, "{name} is a file there");
        assert_eq!(read(&mut m, &guest(name)), format!("the host's {name}").into_bytes());
    }
    assert_eq!(read(&mut m, "d:\\SUB\\deep\\LOW.TXT"), b"the host's low.txt");
    assert_eq!(api(&mut m, "GetFileAttributesA", &["D:\\Sub"], &[]).0 & 0x10, 0x10, "a folder");
    let found = api(&mut m, "FindFirstFileA", &["D:\\*"], &[0x5000]).0;
    assert_ne!(found, u32::MAX);
    let mut listed = Vec::new();
    loop {
        let attributes = m.read_u32(0x5000).unwrap();
        let size = m.read_u32(0x5000 + 32).unwrap();
        let name = String::from_utf8_lossy(m.read_bytes(0x5000 + 44, 260).unwrap().split(|&b| b == 0).next().unwrap()).into_owned();
        if name != "." && name != ".." {
            listed.push((name, attributes & 0x10 != 0, size));
        }
        if call(&mut m, "FindNextFileA", &[found, 0x5000]).0 == 0 {
            break;
        }
    }
    call(&mut m, "FindClose", &[found]);
    listed.sort();
    let folders: Vec<&str> = listed.iter().filter(|(_, folder, _)| *folder).map(|(name, ..)| name.as_str()).collect();
    assert_eq!(folders, ["Empty", "Sub"], "{listed:?}");
    assert!(listed.contains(&("write.txt".to_string(), false, "the host's write.txt".len() as u32)), "a file with its size, not a link: {listed:?}");
    assert_eq!(listed.len(), 13, "{listed:?}");
    assert!(host_state() == before, "reading changed the host folder");

    // Opened to write and written: the drive's own copy, which starts
    // as the host's file.
    let file = api(&mut m, "CreateFileA", &[&guest("write.txt")], &[0xC000_0000, 3, 0, 3, 0, 0]).0;
    assert_ne!(file, u32::MAX);
    m.write_bytes(0x3000, b"WRITTEN").unwrap();
    assert_eq!(call(&mut m, "WriteFile", &[file, 0x3000, 7, 0x3100, 0]).0, 1);
    assert_eq!(call(&mut m, "CloseHandle", &[file]).0, 1);
    assert!(is_own("write.txt"));
    assert_eq!(read(&mut m, &guest("write.txt")), b"WRITTENt's write.txt");
    assert_eq!(::std::fs::metadata(own("marked.txt")).unwrap().modified().unwrap(), old, "(the links show the host's times)");
    // Made anew (CREATE_ALWAYS) over a file, and where there is none.
    let file = api(&mut m, "CreateFileA", &[&guest("new.txt")], &[0x4000_0000, 0, 0, 2, 0, 0]).0;
    assert_ne!(file, u32::MAX);
    assert_eq!(call(&mut m, "CloseHandle", &[file]).0, 1);
    assert_eq!(read(&mut m, &guest("new.txt")), b"");
    let file = api(&mut m, "CreateFileA", &["D:\\made.txt"], &[0x4000_0000, 0, 0, 1, 0, 0]).0;
    assert_ne!(file, u32::MAX);
    assert_eq!(call(&mut m, "CloseHandle", &[file]).0, 1);
    assert!(is_own("made.txt") && !host.join("made.txt").exists());
    // A file made in a folder of the host's: the folder is the drive's
    // own from then on, and still shows what the host's holds.
    let file = api(&mut m, "CreateFileA", &["D:\\Sub\\Deep\\made.txt"], &[0x4000_0000, 0, 0, 1, 0, 0]).0;
    assert_ne!(file, u32::MAX);
    assert_eq!(call(&mut m, "CloseHandle", &[file]).0, 1);
    assert!(is_own("Sub") && is_own("Sub/Deep") && is_own("Sub/Deep/made.txt") && !is_own("Sub/inner.txt"));
    assert!(!host.join("Sub/Deep/made.txt").exists());
    assert_eq!(read(&mut m, "D:\\Sub\\Deep\\low.txt"), b"the host's low.txt");
    assert_eq!(read(&mut m, &guest("Sub/inner.txt")), b"the host's Sub/inner.txt");
    // Copied over, moved over, moved over with MoveFileEx, replaced.
    let source = fresh("copy.txt");
    assert_eq!(api(&mut m, "CopyFileA", &[&source, &guest("copied.txt")], &[0]), (1, 0));
    assert_eq!(read(&mut m, &guest("copied.txt")), b"a program's copy.txt");
    let source = fresh("move.txt");
    assert_eq!(api(&mut m, "MoveFileExA", &[&source, &guest("moved.txt")], &[1]).0, 1);
    assert_eq!(read(&mut m, &guest("moved.txt")), b"a program's move.txt");
    let source = fresh("moveex.txt");
    assert_eq!(api(&mut m, "MoveFileExA", &[&source, &guest("movedex.txt")], &[3]).0, 1);
    assert_eq!(read(&mut m, &guest("movedex.txt")), b"a program's moveex.txt");
    let source = fresh("replace.txt");
    assert_eq!(api(&mut m, "ReplaceFileW", &[&guest("replaced.txt"), &source], &[0, 0, 0, 0]), (1, 0));
    assert_eq!(read(&mut m, &guest("replaced.txt")), b"a program's replace.txt");
    // Deleted: gone from the drive.
    assert_eq!(api(&mut m, "DeleteFileA", &[&guest("deleted.txt")], &[]).0, 1);
    assert_eq!(api(&mut m, "GetFileAttributesA", &[&guest("deleted.txt")], &[]), (u32::MAX, 2));
    // Renamed on the drive, and moved off it to drive C:, where it is
    // a file of its own that a later write changes.
    assert_eq!(api(&mut m, "MoveFileA", &[&guest("away.txt"), "D:\\renamed.txt"], &[]).0, 1);
    assert_eq!(read(&mut m, "D:\\renamed.txt"), b"the host's away.txt");
    assert_eq!(api(&mut m, "GetFileAttributesA", &[&guest("away.txt")], &[]), (u32::MAX, 2));
    assert_eq!(api(&mut m, "MoveFileA", &["D:\\renamed.txt", "C:\\TEMP\\taken.txt"], &[]).0, 1);
    let taken = drive.join("TEMP/taken.txt");
    assert!(::std::fs::symlink_metadata(&taken).unwrap().is_file(), "a file, not a link to the host's");
    assert_eq!(::std::fs::read(&taken).unwrap(), b"the host's away.txt");
    assert_eq!(api(&mut m, "GetFileAttributesA", &["D:\\renamed.txt"], &[]), (u32::MAX, 2));
    // A folder of the host's moved off the drive: copied whole.
    assert_eq!(api(&mut m, "MoveFileA", &["D:\\Sub", "C:\\TEMP\\Sub"], &[]).0, 1);
    for (name, bytes) in [("inner.txt", &b"the host's Sub/inner.txt"[..]), ("Deep/low.txt", b"the host's low.txt"), ("Deep/made.txt", b"")] {
        let moved = drive.join("TEMP/Sub").join(name);
        assert!(::std::fs::symlink_metadata(&moved).unwrap().is_file(), "{name}");
        assert_eq!(::std::fs::read(&moved).unwrap(), bytes, "{name}");
    }
    assert_eq!(api(&mut m, "GetFileAttributesA", &["D:\\Sub"], &[]), (u32::MAX, 2));
    // Its attributes set: the drive's copy is read-only.
    assert_eq!(api(&mut m, "SetFileAttributesA", &[&guest("marked.txt")], &[1]), (1, 0));
    assert!(is_own("marked.txt") && crate::win32::fileattr::read_only(&own("marked.txt")));
    assert_eq!(read(&mut m, &guest("marked.txt")), b"the host's marked.txt");
    // Its times set through a handle opened to read: refused, as for
    // a handle without FILE_WRITE_ATTRIBUTES (a host would touch the
    // file through it).
    m.write_bytes(0x3300, &0x01D0_0000_0000_0000u64.to_le_bytes()).unwrap();
    let file = api(&mut m, "CreateFileA", &[&guest("handle.txt")], &[0x8000_0000, 1, 0, 3, 0, 0]).0;
    assert_ne!(file, u32::MAX);
    assert_eq!(call(&mut m, "SetFileTime", &[file, 0, 0, 0x3300]), (0, 5));
    m.write_bytes(0x3400, &[0u8; 40]).unwrap();
    m.write_bytes(0x3400 + 32, &1u32.to_le_bytes()).unwrap();
    assert_eq!(call(&mut m, "SetFileInformationByHandle", &[file, 0, 0x3400, 40]).0, 0);
    assert_eq!(call(&mut m, "CloseHandle", &[file]).0, 1);
    assert!(!is_own("handle.txt"), "nothing was changed: no copy");
    // Opened with FILE_WRITE_ATTRIBUTES and dated: the drive's copy.
    let file = api(&mut m, "CreateFileA", &[&guest("dated.txt")], &[0x100, 7, 0, 3, 0, 0]).0;
    assert_ne!(file, u32::MAX);
    assert_eq!(call(&mut m, "SetFileTime", &[file, 0, 0, 0x3300]).0, 1);
    assert_eq!(call(&mut m, "CloseHandle", &[file]).0, 1);
    assert!(is_own("dated.txt"));
    assert_eq!(metadata_times(&::std::fs::metadata(own("dated.txt")).unwrap()).2, 0x01D0_0000_0000_0000);
    // Folders: one made, the host's empty one removed, one made in it
    // before that refused as on any drive.
    assert_eq!(api(&mut m, "CreateDirectoryA", &["D:\\Made"], &[0]), (1, 0));
    assert!(is_own("Made") && !host.join("Made").exists());
    assert_eq!(api(&mut m, "CreateDirectoryA", &["D:\\Empty\\In"], &[0]), (1, 0));
    assert!(!host.join("Empty/In").exists());
    assert_eq!(api(&mut m, "RemoveDirectoryA", &["D:\\Empty"], &[]).0, 0, "not empty now");
    assert_eq!(api(&mut m, "RemoveDirectoryA", &["D:\\Empty\\In"], &[]).0, 1);
    assert_eq!(api(&mut m, "RemoveDirectoryA", &["D:\\Empty"], &[]).0, 1);
    assert_eq!(api(&mut m, "GetFileAttributesA", &["D:\\Empty"], &[]), (u32::MAX, 2));
    // The host's file itself is never opened to write, whoever asks
    // and whatever path led to it.
    for (write, create, truncate, append) in [(true, false, false, false), (false, true, false, false), (true, false, true, false), (true, false, false, true)] {
        assert_eq!(crt::open_host_with(&own("handle.txt"), true, write, create, truncate, false, append).err(), Some(5));
        assert_eq!(crt::open_host_with(&host.join("handle.txt"), true, write, create, truncate, false, append).err(), Some(5));
    }
    assert!(crt::open_host(&own("handle.txt"), true, false, false, false, false).is_ok(), "it is read");

    assert!(host_state() == before, "the host folder was changed:\n{:#?}\nwas\n{before:#?}", host_state());
}

/// #933, what #894 left. On a drive that shows a host folder:
/// a handle opened to read stays a handle to the host's file when
/// another open makes the path the drive's own copy, so its times are
/// still not set through it, nor through a copy of it
/// (DuplicateHandle); and a call that replaces a file whole makes no
/// copy of the host's file first: one that fails leaves the drive
/// showing the host's file, one that works leaves the new file.
#[cfg(unix)]
#[test]
fn a_read_handle_keeps_off_the_host_file_and_a_replaced_file_is_not_copied() {
    use crate::win32::{GuestMemory, ImportName};
    let drive = crate::win32::crt::TestDir::drive("shown933-drive");
    ::std::fs::create_dir_all(drive.join("TEMP")).unwrap();
    let host = crate::win32::crt::TestDir::new("shown933-folder");
    const FILES: [&str; 7] = ["handle.txt", "renamed.txt", "busy.txt", "kept.txt", "there.txt", "always.txt", "cut.txt"];
    let old = ::std::time::SystemTime::UNIX_EPOCH + ::std::time::Duration::from_secs(1_000_000_000);
    for name in FILES {
        ::std::fs::write(host.join(name), format!("the host's {name}")).unwrap();
        ::std::fs::File::options().write(true).open(host.join(name)).unwrap().set_modified(old).unwrap();
    }
    let host_is_as_it_was = || {
        FILES.iter().all(|name| {
            ::std::fs::read(host.join(name)).unwrap() == format!("the host's {name}").into_bytes() && ::std::fs::metadata(host.join(name)).unwrap().modified().unwrap() == old
        }) && ::std::fs::read_dir(host.join(".")).unwrap().count() == FILES.len()
    };
    let view = crate::win32::crt::TestDir::new("shown933-view");
    crt::test_show_as_drive(b'D', &view, &host);
    let own = |name: &str| view.join(name);
    let is_own = |name: &str| ::std::fs::symlink_metadata(own(name)).is_ok_and(|m| !m.file_type().is_symlink());

    let ctx = crate::win32::ApiContext::default();
    let mut m = crate::win32::nt6::testing::Sparse::new(4);
    let api = |m: &mut crate::win32::nt6::testing::Sparse, name: &str, strings: &[&str], rest: &[u32]| -> (u32, u32) {
        let mut args = Vec::new();
        for (i, text) in strings.iter().enumerate() {
            let at = 0x0001_0000 + 0x4000 * i as u32;
            m.write_bytes(at, &[text.as_bytes(), &[0]].concat()).unwrap();
            args.push(at);
        }
        args.extend_from_slice(rest);
        ctx.shared.borrow_mut().last_error = 0;
        let value = crate::win32::dispatch_with_memory(&ctx, m, "KERNEL32.dll", &ImportName::ByName(name.into()), &args, 0).unwrap_or_else(|| panic!("{name}")).value;
        (value, ctx.shared.borrow().last_error)
    };
    let call = |m: &mut crate::win32::nt6::testing::Sparse, name: &str, args: &[u32]| -> (u32, u32) {
        ctx.shared.borrow_mut().last_error = 0;
        let value = if name == "SetFileInformationByHandle" {
            let wide: Vec<u64> = args.iter().map(|&a| u64::from(a)).collect();
            crate::win32::nt::call(&ctx, m, name, &wide).unwrap().value
        } else {
            crate::win32::dispatch_with_memory(&ctx, m, "KERNEL32.dll", &ImportName::ByName(name.into()), args, 0).unwrap_or_else(|| panic!("{name}")).value
        };
        (value, ctx.shared.borrow().last_error)
    };
    let fresh = |tag: &str| -> String {
        ::std::fs::write(drive.join("TEMP").join(tag), format!("a program's {tag}")).unwrap();
        format!("C:\\TEMP\\{tag}")
    };
    m.write_bytes(0x3300, &0x01D0_0000_0000_0000u64.to_le_bytes()).unwrap();
    m.write_bytes(0x3400, &[0u8; 40]).unwrap();
    m.write_bytes(0x3400 + 16, &0x01D0_0000_0000_0000u64.to_le_bytes()).unwrap();

    // A handle opened to read, sharing everything; then one opened to
    // write: the path is the drive's own copy, the first handle still
    // the host's file.
    let reader = api(&mut m, "CreateFileA", &["D:\\handle.txt"], &[0x8000_0000, 7, 0, 3, 0, 0]).0;
    assert_ne!(reader, u32::MAX);
    let writer = api(&mut m, "CreateFileA", &["D:\\handle.txt"], &[0xC000_0000, 7, 0, 3, 0, 0]).0;
    assert_ne!(writer, u32::MAX);
    assert!(is_own("handle.txt") && !crt::shows_only(b"D:\\handle.txt"));
    assert_eq!(call(&mut m, "SetFileTime", &[reader, 0, 0, 0x3300]), (0, 5), "the first handle is on the host's file");
    assert_eq!(call(&mut m, "SetFileInformationByHandle", &[reader, 0, 0x3400, 40]).0, 0);
    // Its copy as well.
    assert_eq!(call(&mut m, "DuplicateHandle", &[u32::MAX, reader, u32::MAX, 0x3500, 0, 0, 2]).0, 1);
    let copy = m.read_u32(0x3500).unwrap();
    assert_ne!(copy, reader);
    assert_eq!(call(&mut m, "SetFileTime", &[copy, 0, 0, 0x3300]), (0, 5));
    assert_eq!(call(&mut m, "SetFileInformationByHandle", &[copy, 0, 0x3400, 40]).0, 0);
    assert!(host_is_as_it_was());
    // The handle opened to write dates the drive's copy.
    assert_eq!(call(&mut m, "SetFileTime", &[writer, 0, 0, 0x3300]).0, 1);
    for handle in [reader, copy, writer] {
        assert_eq!(call(&mut m, "CloseHandle", &[handle]).0, 1);
    }
    assert_eq!(metadata_times(&::std::fs::metadata(own("handle.txt")).unwrap()).2, 0x01D0_0000_0000_0000);
    // The file renamed under a handle opened to read: the handle's
    // path shows nothing, the handle is the host's file all the same.
    let reader = api(&mut m, "CreateFileA", &["D:\\renamed.txt"], &[0x8000_0000, 7, 0, 3, 0, 0]).0;
    assert_ne!(reader, u32::MAX);
    assert_eq!(api(&mut m, "MoveFileA", &["D:\\renamed.txt", "D:\\elsewhere.txt"], &[]).0, 1);
    assert_eq!(call(&mut m, "SetFileTime", &[reader, 0, 0, 0x3300]), (0, 5));
    assert_eq!(call(&mut m, "CloseHandle", &[reader]).0, 1);
    assert!(host_is_as_it_was());

    // Replaced whole, and refused: nothing was copied, the drive
    // still shows the host's file. CREATE_ALWAYS on a file another
    // handle does not share for writing;
    let holder = api(&mut m, "CreateFileA", &["D:\\busy.txt"], &[0x8000_0000, 1, 0, 3, 0, 0]).0;
    assert_ne!(holder, u32::MAX);
    assert_eq!(api(&mut m, "CreateFileA", &["D:\\busy.txt"], &[0x4000_0000, 7, 0, 2, 0, 0]), (u32::MAX, 32));
    assert!(!is_own("busy.txt"), "no copy for an open that failed");
    assert_eq!(call(&mut m, "ReadFile", &[holder, 0x3200, 64, 0x3100, 0]).0, 1);
    let length = m.read_u32(0x3100).unwrap() as usize;
    assert_eq!(m.read_bytes(0x3200, length).unwrap(), b"the host's busy.txt");
    assert_eq!(call(&mut m, "CloseHandle", &[holder]).0, 1);
    // CopyFile that must not replace; MoveFileEx without
    // MOVEFILE_REPLACE_EXISTING.
    let source = fresh("copy.txt");
    assert_eq!(api(&mut m, "CopyFileA", &[&source, "D:\\kept.txt"], &[1]).0, 0);
    assert!(!is_own("kept.txt"));
    assert_eq!(api(&mut m, "MoveFileExA", &[&source, "D:\\there.txt"], &[0]), (0, 183));
    assert!(!is_own("there.txt"));
    // And done: the new file is the drive's, with what was written
    // and nothing of the host's file (CREATE_ALWAYS,
    // TRUNCATE_EXISTING, CopyFile).
    let file = api(&mut m, "CreateFileA", &["D:\\always.txt"], &[0x4000_0000, 0, 0, 2, 0, 0]).0;
    assert_ne!(file, u32::MAX);
    m.write_bytes(0x3000, b"NEW").unwrap();
    assert_eq!(call(&mut m, "WriteFile", &[file, 0x3000, 3, 0x3100, 0]).0, 1);
    assert_eq!(call(&mut m, "CloseHandle", &[file]).0, 1);
    assert!(is_own("always.txt"));
    assert_eq!(::std::fs::read(own("always.txt")).unwrap(), b"NEW");
    let file = api(&mut m, "CreateFileA", &["D:\\cut.txt"], &[0x4000_0000, 0, 0, 5, 0, 0]).0;
    assert_ne!(file, u32::MAX);
    assert_eq!(call(&mut m, "CloseHandle", &[file]).0, 1);
    assert!(is_own("cut.txt"));
    assert_eq!(::std::fs::read(own("cut.txt")).unwrap(), b"");
    assert_eq!(api(&mut m, "CopyFileA", &[&source, "D:\\kept.txt"], &[0]), (1, 0));
    assert!(is_own("kept.txt"));
    assert_eq!(::std::fs::read(own("kept.txt")).unwrap(), b"a program's copy.txt");
    assert_eq!(api(&mut m, "MoveFileExA", &[&source, "D:\\there.txt"], &[1]).0, 1);
    assert!(is_own("there.txt"));
    assert_eq!(::std::fs::read(own("there.txt")).unwrap(), b"a program's copy.txt");
    assert!(host_is_as_it_was());
}

/// #2119: a program started from a host folder that holds drive C:'s
/// folder (the installer beside the drive it installs to). Drive D:
/// shows the folder, but what is on drive C: is C:'s own, read and
/// written: an NSIS installer's temporary file in C:\TEMP (GetTempFileName,
/// then opened CREATE_ALWAYS to write, deleted on close; refused, it
/// stopped with status 2)
/// and a Burn bundle's log (CREATE_NEW; refused, it ended with
/// 0x80070005). D:'s own files of the folder stay the host's.
#[cfg(unix)]
#[test]
fn drive_c_inside_the_folder_drive_d_shows_is_written_as_drive_c() {
    use crate::win32::{GuestMemory, ImportName};
    let host = crate::win32::crt::TestDir::new("shown2119-folder");
    ::std::fs::write(host.join("setup.exe"), b"MZ the host's installer").unwrap();
    let drive = host.join("drive");
    ::std::fs::create_dir_all(drive.join("TEMP")).unwrap();
    crate::win32::crt::TEST_DRIVE.with(|d| *d.borrow_mut() = Some(drive.clone()));
    let view = crate::win32::crt::TestDir::new("shown2119-view");
    crt::test_show_as_drive(b'D', &view, &host);

    let ctx = crate::win32::ApiContext::default();
    let mut m = crate::win32::nt6::testing::Sparse::new(4);
    let mut api = |name: &str, strings: &[&str], rest: &[u32]| -> (u32, u32) {
        let mut args = Vec::new();
        for (i, text) in strings.iter().enumerate() {
            let at = 0x0001_0000 + 0x4000 * i as u32;
            m.write_bytes(at, &[text.as_bytes(), &[0]].concat()).unwrap();
            args.push(at);
        }
        args.extend_from_slice(rest);
        ctx.shared.borrow_mut().last_error = 0;
        let value = crate::win32::dispatch_with_memory(&ctx, &mut m, "KERNEL32.dll", &ImportName::ByName(name.into()), &args, 0).unwrap_or_else(|| panic!("{name}")).value;
        (value, ctx.shared.borrow().last_error)
    };
    // NSIS: a temporary file's name, made; then opened to write.
    assert_ne!(api("GetTempFileNameA", &["C:\\TEMP", "nsp"], &[0, 0x3000]).0, 0);
    let made: Vec<_> = ::std::fs::read_dir(drive.join("TEMP")).unwrap().flatten().map(|e| e.path()).collect();
    assert_eq!(made.len(), 1);
    let name = format!("C:\\TEMP\\{}", made[0].file_name().unwrap().to_string_lossy());
    let (file, error) = api("CreateFileA", &[&name], &[0xC000_0000, 0, 0, 2, 0x0400_0100, 0]);
    assert_ne!(file, u32::MAX, "C:\\TEMP's file, opened to write: error {error}");
    assert_eq!(api("CloseHandle", &[], &[file]).0, 1);
    // Burn: its log, made new.
    let (file, error) = api("CreateFileA", &["C:\\TEMP\\Setup_Failed.txt"], &[0x4000_0000, 1, 0, 1, 0x80, 0]);
    assert_ne!(file, u32::MAX, "a new file in C:\\TEMP: error {error}");
    assert_eq!(api("CloseHandle", &[], &[file]).0, 1);
    assert!(drive.join("TEMP/Setup_Failed.txt").is_file());
    assert!(!crt::shows_only(b"C:\\TEMP\\Setup_Failed.txt"));
    // And it is C:'s by its host path too; the folder's own file is D:'s.
    assert_eq!(crt::guest_path_of(&drive.join("TEMP").join("Setup_Failed.txt")).as_deref(), Some(&b"C:\\TEMP\\Setup_Failed.txt"[..]));
    assert_eq!(crt::guest_path_of(&host.join("setup.exe")).as_deref(), Some(&b"D:\\setup.exe"[..]));
    // D:'s file of the folder is still only shown; written, it becomes the
    // drive's own copy and the host's file stays.
    assert!(crt::shows_only(b"D:\\setup.exe"));
    let (file, _) = api("CreateFileA", &["D:\\setup.exe"], &[0x4000_0000, 0, 0, 3, 0, 0]);
    assert_ne!(file, u32::MAX);
    assert_eq!(api("CloseHandle", &[], &[file]).0, 1);
    assert_eq!(::std::fs::read(host.join("setup.exe")).unwrap(), b"MZ the host's installer");
    crate::win32::crt::TEST_DRIVE.with(|d| *d.borrow_mut() = None);
}
