//! Every host file a process takes for a guest's file goes back once the
//! guest let go of it (#1493): closed by CloseHandle, UnmapViewOfFile and
//! FindClose, or with the process. Each open file holds two (its handle's
//! and the one published for another process to duplicate out of it,
//! #1429); a unit test's state that went with files open kept the second
//! for the rest of the run, about 220 by the end of the core's tests,
//! where macOS allows 256.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::refuse_tests::{with_probe, Probe};
use crate::win32::ApiContext;

const PATH: u32 = 0x6C00;
const PATTERN: u32 = 0x6D00;
const FIND_DATA: u32 = 0x7000;
const BUF: u32 = 0x6A00;
const COUNT: u32 = 0x6B00;
const FILES: u32 = 20;

fn folder(tag: &str) -> crate::win32::crt::TestDir {
    let drive = crate::win32::crt::TestDir::drive(&format!("host1493-{tag}"));
    std::fs::create_dir_all(drive.join("Host1493")).unwrap();
    drive
}

/// The host files of the test's folder open in this process (0 where the
/// host does not say).
fn open_in(drive: &crate::win32::crt::TestDir) -> usize {
    crate::host_fds::open_in(&drive.join("Host1493")).unwrap_or(0)
}

/// File `n` of the folder, made when missing, read and write, shared.
fn open(p: &mut Probe, n: u32) -> u64 {
    p.m.write_bytes(PATH, format!("C:\\Host1493\\f{n}.data\0").as_bytes()).unwrap();
    let f = p.k32("CreateFileA", &[u64::from(PATH), 0xC000_0000, 3, 0, 4, 0, 0]).0;
    assert_ne!(f as u32, u32::MAX, "CreateFileA f{n}");
    f
}

/// Files opened, written, mapped (a writable view: the file's shared
/// cache, #1401) and searched for, each let go of: their handles, views
/// and searches.
fn use_and_close(p: &mut Probe) {
    let mut files = Vec::new();
    for n in 0..FILES {
        let f = open(p, n);
        p.m.write_bytes(BUF, b"abcd").unwrap();
        assert_eq!(p.k32("WriteFile", &[f, u64::from(BUF), 4, u64::from(COUNT), 0]).0, 1);
        files.push(f);
    }
    for &f in files.iter().step_by(3) {
        // PAGE_READWRITE, the file's size; FILE_MAP_WRITE.
        let mapping = p.k32("CreateFileMappingA", &[f, 0, 4, 0, 0, 0]).0;
        assert_ne!(mapping, 0);
        let view = p.k32("MapViewOfFile", &[mapping, 2, 0, 0, 0]).0;
        assert_ne!(view, 0);
        assert_eq!(p.k32("CloseHandle", &[mapping]).0, 1);
        assert_eq!(p.k32("UnmapViewOfFile", &[view]).0, 1);
    }
    p.m.write_bytes(PATTERN, b"C:\\Host1493\\*\0").unwrap();
    let search = p.k32("FindFirstFileA", &[u64::from(PATTERN), u64::from(FIND_DATA)]).0;
    assert_ne!(search as u32, u32::MAX);
    assert_eq!(p.k32("FindClose", &[search]).0, 1);
    for f in files {
        assert_eq!(p.k32("CloseHandle", &[f]).0, 1);
    }
}

#[test]
fn a_process_that_closed_its_files_views_and_searches_holds_no_host_file() {
    for wide in [true, false] {
        let drive = folder(&format!("closed-{wide}"));
        with_probe(wide, |p| {
            open(p, 99);
            let one = open_in(&drive);
            assert!(one > 0 || crate::host_fds::open_in(&drive).is_none(), "a file open is seen open");
            for round in 0..3 {
                use_and_close(p);
                // (Only the first file, still open, is.)
                assert_eq!(open_in(&drive), one, "round {round}: host files left of closed ones");
            }
        });
    }
}

#[test]
fn a_process_gone_with_files_open_gives_their_host_files_back() {
    // A process of its own beside the test's (as the cross-process tests'
    // are), and the test's own (`ApiContext::default`).
    for (tag, own) in [("probe", true), ("state", false)] {
        let drive = folder(tag);
        if own {
            with_probe(false, |p| {
                for n in 0..FILES {
                    open(p, n);
                }
                assert!(open_in(&drive) >= FILES as usize || crate::host_fds::open_in(&drive).is_none());
            });
        } else {
            let ctx = ApiContext::default();
            for n in 0..FILES {
                let path = format!("C:\\Host1493\\f{n}.data");
                let file = crate::win32::crt::open_file(&ctx, path.as_bytes(), true, true, true, false, false).expect("opened");
                // (Published as CreateFile's are, #1429.)
                crate::win32::ipc::export(&ctx, file);
            }
            drop(ctx);
        }
        assert_eq!(open_in(&drive), 0, "{tag}: host files left of a process gone");
    }
}
