//! Tests of file times: conversions, SetFileTime and the times a handle keeps.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::*;

#[test]
fn a_host_files_times_set_are_read_back_to_the_100_ns() {
    // #721: what SetElementTimes gives a root storage's file, as
    // metadata_times (GetFileTime, GetFileAttributesEx, Stat) reads it.
    let dir = ::std::env::temp_dir().join(format!("otw-set-times-{}", ::std::process::id()));
    ::std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("times.doc");
    ::std::fs::write(&file, b"x").unwrap();
    const READ: u64 = 0x01CD_0000_4000_0000; // 2012
    const WRITTEN: u64 = 0x01CC_F5B0_6F0A_4800 + 1_234_567; // 2012, odd 100 ns
    assert!(set_host_times(&file, None, Some(READ), Some(WRITTEN)));
    let (_, accessed, written) = metadata_times(&::std::fs::metadata(&file).unwrap());
    assert_eq!((accessed, written), (READ, WRITTEN));
    // None leaves a time; one before 1970 is set too.
    assert!(set_host_times(&file, None, None, Some(WRITTEN + 10_000_000)));
    assert_eq!(metadata_times(&::std::fs::metadata(&file).unwrap()).1, READ);
    assert!(set_host_times(&file, None, Some(5), None));
    // No such file: false.
    assert!(!set_host_times(&dir.join("none.doc"), None, Some(READ), None));
    let _ = ::std::fs::remove_dir_all(&dir);
}

/// A time before 1970 (#784) turns into a FILETIME and back to the
/// 100 ns, as SetFileTime gives it and GetFileTime reads it, back to
/// 1601; a host file keeps one (1965) and reads it back, where it read
/// back as 1996 before.
#[test]
fn times_before_1970_turn_into_filetimes_and_back() {
    // 1965-06-15 12:00:00.1234567 UTC.
    const Y1965: u64 = 0x0198_990b_3a63_7687;
    const EPOCH: u64 = 116_444_736_000_000_000;
    for filetime in [Y1965, 1, EPOCH - 1, EPOCH, EPOCH + 1] {
        let time = time_of_filetime(filetime).unwrap();
        assert_eq!(filetime_of(time), filetime, "{filetime:#x}");
    }
    let y1965 = time_of_filetime(Y1965).unwrap();
    assert_eq!(::std::time::UNIX_EPOCH.duration_since(y1965).unwrap(), ::std::time::Duration::new(143_467_199, 876_543_300));
    // Below the 100 ns: the 100 ns it is in.
    assert_eq!(filetime_of(::std::time::UNIX_EPOCH - ::std::time::Duration::from_nanos(50)), EPOCH - 1);
    assert_eq!(filetime_of(::std::time::UNIX_EPOCH - ::std::time::Duration::from_nanos(100)), EPOCH - 1);
    let dir = ::std::env::temp_dir().join(format!("otw-old-times-{}", ::std::process::id()));
    ::std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("old.txt");
    ::std::fs::write(&file, b"x").unwrap();
    let opened = ::std::fs::OpenOptions::new().write(true).open(&file).unwrap();
    // Anything on the host that reads the file between the set and the
    // read back (another test walking the temp folder, an indexer) moves
    // its access time to now (#1217, once in 40 runs): the set is tried
    // again then. A set that does not take fails every time.
    let mut times = (0, 0);
    for _ in 0..3 {
        assert_eq!(set_file_times(&opened, None, Some(Y1965), Some(Y1965 + 1)), Ok(()));
        let (_, accessed, written) = metadata_times(&::std::fs::metadata(&file).unwrap());
        times = (accessed, written);
        if times == (Y1965, Y1965 + 1) {
            break;
        }
    }
    assert_eq!(times, (Y1965, Y1965 + 1));
    let _ = ::std::fs::remove_dir_all(&dir);
}

/// What a time of -1 and -2 do to a handle's kept times (#752).
#[test]
fn kept_times_follow_minus_one_and_minus_two() {
    use TimeToSet::*;
    let none = KeptTimes::default();
    let kept = none.after((10, 20), Leave, Keep);
    assert_eq!(kept, KeptTimes { accessed: None, written: Some(20) }, "-1 keeps the time as it is now");
    assert_eq!(kept.after((11, 99), Keep, Leave), KeptTimes { accessed: Some(11), written: Some(20) }, "a second -1 keeps the first");
    assert_eq!(kept.after((10, 20), Leave, Set(30)), KeptTimes { accessed: None, written: Some(30) }, "a time set while kept is kept");
    assert_eq!(kept.after((10, 20), Set(5), Leave), kept, "one not kept is not kept for being set");
    assert_eq!(kept.after((10, 20), Leave, Resume), none, "-2 lets it go");
    assert_eq!(kept.over((1, 2, 3)), (1, 2, 20));
    assert!(!none.any() && kept.any());
}

/// SetFileTime(-1) on a handle (#752): its own writes leave the time
/// as it was, through GetFileTime, GetFileInformationByHandle(Ex) and
/// after it closes; -2 lets them change it again; another handle's
/// writes are not held.
#[test]
fn minus_one_stops_the_handles_own_updates() {
    for x64 in [false, true] {
        let root = crate::win32::crt::TestDir::drive("keep-file-time");
        let (ctx, mut m) = if x64 { crate::win32::nt6::testing::x64() } else { crate::win32::nt6::testing::x86() };
        let k = |m: &mut crate::win32::nt6::testing::Sparse, name: &'static str, args: &[u32]| {
            if name.starts_with("GetFileInformationByHandle") {
                let wide: Vec<u64> = args.iter().map(|&a| u64::from(a)).collect();
                return crate::win32::nt::call(&ctx, m, name, &wide).unwrap().value;
            }
            crate::win32::dispatch_with_memory(&ctx, m, "KERNEL32.dll", crate::win32::ImportName::named(name), args, 0)
                .unwrap_or_else(|| panic!("{name}"))
                .value
        };
        let put = |m: &mut crate::win32::nt6::testing::Sparse, at: u32, value: u64| m.write_bytes(at, &value.to_le_bytes()).unwrap();
        let read = |m: &mut crate::win32::nt6::testing::Sparse, at: u32| u64::from_le_bytes(m.read_bytes(at, 8).unwrap().try_into().unwrap());
        const WRITTEN: u64 = 0x01CD_3F8F_D9A2_0000 + 1_234_567; // 2012
        m.write_bytes(0x2000, b"C:\\log.txt\0").unwrap();
        m.write_bytes(0x2100, b"payload").unwrap();
        let file = k(&mut m, "CreateFileA", &[0x2000, 0x4000_0000, 3, 0, 2, 0, 0]);
        assert_ne!(file, u32::MAX);
        put(&mut m, 0x2208, WRITTEN);
        assert_eq!(k(&mut m, "SetFileTime", &[file, 0, 0, 0x2208]), 1);
        put(&mut m, 0x2228, u64::MAX);
        assert_eq!(k(&mut m, "SetFileTime", &[file, 0, 0, 0x2228]), 1, "-1");
        assert_eq!(k(&mut m, "WriteFile", &[file, 0x2100, 7, 0x2180, 0]), 1);
        assert_eq!(k(&mut m, "SetEndOfFile", &[file]), 1);
        let host = || metadata_times(&::std::fs::metadata(root.join("log.txt")).unwrap()).2;
        assert_eq!(host(), WRITTEN, "x64 {x64}: the write left the time");
        assert_eq!(k(&mut m, "GetFileTime", &[file, 0, 0, 0x2310]), 1);
        assert_eq!(read(&mut m, 0x2310), WRITTEN);
        assert_eq!(k(&mut m, "GetFileInformationByHandle", &[file, 0x2400]), 1);
        assert_eq!(read(&mut m, 0x2400 + 20), WRITTEN, "ftLastWriteTime");
        // FileBasicInfo: the same write (and change) time (#778).
        assert_eq!(k(&mut m, "GetFileInformationByHandleEx", &[file, 0, 0x2500, 40]), 1);
        assert_eq!((read(&mut m, 0x2500 + 16), read(&mut m, 0x2500 + 24)), (WRITTEN, WRITTEN), "LastWriteTime, ChangeTime");
        assert_eq!(k(&mut m, "CloseHandle", &[file]), 1);
        assert_eq!(host(), WRITTEN, "nor did closing");
        assert!(ctx.shared.borrow().kept_times.is_empty(), "gone with the handle");
        // -2: the handle's writes date the file again.
        let file = k(&mut m, "CreateFileA", &[0x2000, 0x4000_0000, 3, 0, 3, 0, 0]);
        assert_eq!(k(&mut m, "SetFileTime", &[file, 0, 0, 0x2228]), 1);
        put(&mut m, 0x2230, u64::MAX - 1);
        assert_eq!(k(&mut m, "SetFileTime", &[file, 0, 0, 0x2230]), 1, "-2");
        assert_eq!(k(&mut m, "WriteFile", &[file, 0x2100, 7, 0x2180, 0]), 1);
        assert_eq!(k(&mut m, "CloseHandle", &[file]), 1);
        assert!(host() > WRITTEN + 10_000_000_000, "written now");
        // A folder opened for writing (FILE_FLAG_BACKUP_SEMANTICS), as
        // installers open one to date it: its times are set.
        ::std::fs::create_dir(root.join("Folder")).unwrap();
        m.write_bytes(0x2040, b"C:\\Folder\0").unwrap();
        let folder = k(&mut m, "CreateFileA", &[0x2040, 0x4000_0000, 3, 0, 3, 0x0200_0000, 0]);
        assert_ne!(folder, u32::MAX, "a folder opens for writing");
        assert_eq!(k(&mut m, "SetFileTime", &[folder, 0, 0, 0x2208]), 1);
        assert_eq!(k(&mut m, "CloseHandle", &[folder]), 1);
        assert_eq!(metadata_times(&::std::fs::metadata(root.join("Folder")).unwrap()).2, WRITTEN);
        crate::win32::crt::TEST_DRIVE.with(|d| *d.borrow_mut() = None);
        drop(root);
    }
}

#[test]
fn set_file_time_sets_what_get_file_time_and_find_first_file_read_back() {
    // #738: SetFileTime returned TRUE and did nothing, so an installer's
    // extracted files (7-Zip, NSIS set each one's times) were all dated
    // when they were written. 32- and 64-bit programs alike.
    for x64 in [false, true] {
        let root = crate::win32::crt::TestDir::drive("set-file-time");
        let (ctx, mut m) = if x64 { crate::win32::nt6::testing::x64() } else { crate::win32::nt6::testing::x86() };
        let k = |m: &mut crate::win32::nt6::testing::Sparse, name: &'static str, args: &[u32]| {
            if name == "SetFileInformationByHandle" {
                let wide: Vec<u64> = args.iter().map(|&a| u64::from(a)).collect();
                return crate::win32::nt::call(&ctx, m, name, &wide).unwrap().value;
            }
            crate::win32::dispatch_with_memory(&ctx, m, "KERNEL32.dll", crate::win32::ImportName::named(name), args, 0)
                .unwrap_or_else(|| panic!("{name}"))
                .value
        };
        m.write_bytes(0x2000, b"C:\\setup.dat\0").unwrap();
        // CreateFileA(name, GENERIC_WRITE, 0, NULL, CREATE_ALWAYS, 0, NULL), a write.
        let file = k(&mut m, "CreateFileA", &[0x2000, 0x4000_0000, 0, 0, 2, 0, 0]);
        assert_ne!(file, u32::MAX);
        m.write_bytes(0x2100, b"payload").unwrap();
        assert_eq!(k(&mut m, "WriteFile", &[file, 0x2100, 7, 0x2180, 0]), 1);
        // 2012, to the 100 ns (read after written: Linux's relatime
        // leaves such an access time).
        const ACCESSED: u64 = 0x01CD_4059_0423_8000 + 7_654_321;
        const WRITTEN: u64 = 0x01CD_3F8F_D9A2_0000 + 1_234_567;
        let put = |m: &mut crate::win32::nt6::testing::Sparse, at: u32, value: u64| m.write_bytes(at, &value.to_le_bytes()).unwrap();
        put(&mut m, 0x2200, ACCESSED);
        put(&mut m, 0x2208, WRITTEN);
        assert_eq!(k(&mut m, "SetFileTime", &[file, 0, 0x2200, 0x2208]), 1, "x64 {x64}");
        let times = |m: &mut crate::win32::nt6::testing::Sparse| {
            assert_eq!(k(m, "GetFileTime", &[file, 0x2300, 0x2308, 0x2310]), 1);
            let read = |m: &mut crate::win32::nt6::testing::Sparse, at: u32| u64::from_le_bytes(m.read_bytes(at, 8).unwrap().try_into().unwrap());
            (read(m, 0x2308), read(m, 0x2310))
        };
        assert_eq!(times(&mut m), (ACCESSED, WRITTEN));
        // NULL, 0 and -1 (0xFFFFFFFF'FFFFFFFF) leave a time as it is.
        put(&mut m, 0x2220, 0);
        put(&mut m, 0x2228, u64::MAX);
        assert_eq!(k(&mut m, "SetFileTime", &[file, 0, 0x2220, 0x2228]), 1);
        assert_eq!(k(&mut m, "SetFileTime", &[file, 0, 0, 0]), 1);
        assert_eq!(times(&mut m), (ACCESSED, WRITTEN));
        // Another negative time: ERROR_INVALID_PARAMETER.
        put(&mut m, 0x2228, 0x8000_0000_0000_0000);
        assert_eq!(k(&mut m, "SetFileTime", &[file, 0, 0, 0x2228]), 0);
        assert_eq!(crate::win32::nt6::testing::last_error(&ctx), 87);
        assert_eq!(times(&mut m), (ACCESSED, WRITTEN));
        // SetFileInformationByHandle(FileBasicInfo): the same times.
        let mut basic = [0u8; 40];
        basic[16..24].copy_from_slice(&(WRITTEN + 10_000_000).to_le_bytes());
        m.write_bytes(0x2400, &basic).unwrap();
        assert_eq!(k(&mut m, "SetFileInformationByHandle", &[file, 0, 0x2400, 40]), 1);
        assert_eq!(times(&mut m), (ACCESSED, WRITTEN + 10_000_000));
        assert_eq!(k(&mut m, "SetFileInformationByHandle", &[file, 0, 0x2400, 36]), 0, "too short");
        assert_eq!(k(&mut m, "CloseHandle", &[file]), 1);
        // Closed: the times stay, and a search lists them.
        assert_eq!(metadata_times(&::std::fs::metadata(root.join("setup.dat")).unwrap()).2, WRITTEN + 10_000_000);
        assert_ne!(k(&mut m, "FindFirstFileA", &[0x2000, 0x3000]), u32::MAX);
        let found = m.read_bytes(0x3000, 28).unwrap();
        assert_eq!(u64::from_le_bytes(found[12..20].try_into().unwrap()), ACCESSED);
        assert_eq!(u64::from_le_bytes(found[20..28].try_into().unwrap()), WRITTEN + 10_000_000);
        // A handle that is none: ERROR_INVALID_HANDLE.
        assert_eq!(k(&mut m, "SetFileTime", &[0x7777, 0, 0, 0x2208]), 0);
        assert_eq!(crate::win32::nt6::testing::last_error(&ctx), 6);
        crate::win32::crt::TEST_DRIVE.with(|d| *d.borrow_mut() = None);
        drop(root);
    }
}

#[test]
fn basic_information_times_are_left_or_refused_as_windows_does() {
    assert_eq!(time_to_set(0), Ok(TimeToSet::Leave));
    assert_eq!(time_to_set(u64::MAX), Ok(TimeToSet::Keep), "-1");
    assert_eq!(time_to_set(u64::MAX - 1), Ok(TimeToSet::Resume), "-2");
    assert_eq!(time_to_set(0x8000_0000_0000_0000), Err(()));
    assert_eq!(time_to_set(1), Ok(TimeToSet::Set(1)));
}
