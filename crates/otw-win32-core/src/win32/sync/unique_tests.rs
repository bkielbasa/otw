//! Every handle value a process is given names one object while it is
//! open (#1464): files and FindFirstFile searches are numbered as the
//! process's other kernel handles are, with no range or'ed in, so a file
//! made after 16,384 handles is never an early search's value; a value
//! closed comes out again only once nothing names it (#1466). A file mapping the program closed is no handle at once,
//! its views going on (#1463).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::refuse_tests::{with_probe, Probe, OUT, SENTINEL};
use std::collections::{HashMap, HashSet};

const ERROR_INVALID_HANDLE: u32 = 6;
const BUF: u32 = 0x6A00;
const COUNT: u32 = 0x6B00;
const PATH: u32 = 0x6C00;
const PATTERN: u32 = 0x6D00;
const FIND_DATA: u32 = 0x7000;
const FILE_MAP_WRITE: u64 = 2;

fn drive(tag: &str) -> crate::win32::crt::TestDir {
    let drive = crate::win32::crt::TestDir::drive(&format!("uniq1464-{tag}"));
    std::fs::create_dir_all(drive.join("Uniq1464Dir")).unwrap();
    drive
}

/// The folder's file `n`, opened (made when missing), read and write,
/// shared.
fn open(p: &mut Probe, n: u32) -> u64 {
    p.m.write_bytes(PATH, format!("C:\\Uniq1464Dir\\f{n}.data\0").as_bytes()).unwrap();
    // OPEN_ALWAYS, FILE_SHARE_READ | FILE_SHARE_WRITE.
    let (f, error) = p.k32("CreateFileA", &[u64::from(PATH), 0xC000_0000, 3, 0, 4, 0, 0]);
    assert_ne!(f as u32, u32::MAX, "CreateFileA f{n}: error {error}");
    f
}

/// A search of the folder.
fn find(p: &mut Probe) -> u64 {
    p.m.write_bytes(PATTERN, b"C:\\Uniq1464Dir\\*\0").unwrap();
    let h = p.k32("FindFirstFileA", &[u64::from(PATTERN), u64::from(FIND_DATA)]).0;
    assert_ne!(h as u32, u32::MAX, "FindFirstFileA");
    h
}

fn information(p: &mut Probe, handle: u64) -> (u64, u32) {
    p.m.write_u32(OUT, 0xAAAA).unwrap();
    p.k32("GetHandleInformation", &[handle, u64::from(OUT)])
}

fn write(p: &mut Probe, f: u64, bytes: &[u8]) -> (u64, u32) {
    p.m.write_bytes(BUF, bytes).unwrap();
    p.k32("WriteFile", &[f, u64::from(BUF), bytes.len() as u64, u64::from(COUNT), 0])
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Kind {
    File,
    Find,
}

#[test]
fn five_thousand_files_and_searches_never_share_a_value() {
    let _drive = drive("many");
    with_probe(true, |p| {
        open(p, 0);
        let mut live: HashMap<u64, Kind> = HashMap::new();
        let mut ever = HashSet::new();
        let mut again = 0;
        let bound = 0x204 + 4 * (crate::win32::handle_values::QUARANTINE as u64 + 128);
        let mut take = |live: &mut HashMap<u64, Kind>, h: u64, kind: Kind| {
            assert_eq!(h & 3, 0, "{kind:?} {h:#x}");
            assert!(h < bound, "{kind:?} {h:#x}");
            // A value closed comes out again (#1466), never one open.
            if !ever.insert(h) {
                again += 1;
            }
            assert!(live.insert(h, kind).is_none(), "{kind:?} {h:#x} names a live object");
        };
        // 5,000 turns close ~5,075 files and searches, handing ~980
        // values out again past the 4,096-value quarantine (#1466); the
        // 0x10000 boundary (#1464) is checked directly below.
        for i in 0..5_000u32 {
            let f = open(p, 0);
            take(&mut live, f, Kind::File);
            // Every 50th turn a search, kept open for a while; every
            // other turn the file stays open too.
            if i % 50 == 0 {
                let s = find(p);
                take(&mut live, s, Kind::Find);
            }
            if i % 2 == 0 {
                assert_eq!(p.k32("CloseHandle", &[f]), (1, SENTINEL), "{i}");
                live.remove(&f);
            }
            if i % 50 == 49 {
                // Close the oldest half of what is open (every 50 turns:
                // about 50 open at most, each file two host files; every
                // 100, about 100 took 200 of the 256 macOS allows the
                // tests side by side, #1493).
                let mut open_now: Vec<(u64, Kind)> = live.iter().map(|(&h, &k)| (h, k)).collect();
                open_now.sort_by_key(|&(h, _)| h);
                for (h, kind) in open_now.into_iter().take(live.len() / 2) {
                    let call = if kind == Kind::Find { "FindClose" } else { "CloseHandle" };
                    assert_eq!(p.k32(call, &[h]).0, 1, "{call} {h:#x}");
                    live.remove(&h);
                }
            }
        }
        // Values closed came out again, and they stay small (#1466).
        assert!(again > 0, "no value handed out again");
        assert!(u64::from(p.ctx.shared.borrow().kernel_handles.frontier()) < bound);
        // Each still open is what it was made as.
        for (&h, &kind) in &live {
            let shared = p.ctx.shared.borrow();
            assert_eq!(shared.files.contains_key(&(h as u32)), kind == Kind::File, "{h:#x}");
            assert_eq!(shared.finds.contains_key(&(h as u32)), kind == Kind::Find, "{h:#x}");
        }
    });
}

#[test]
fn a_file_made_past_0x10000_is_not_an_early_search_and_closing_one_leaves_the_other() {
    let _drive = drive("past");
    for wide in [true, false] {
        with_probe(wide, |p| {
            open(p, 0);
            open(p, 1);
            let early = find(p);
            assert!(early < 0x1_0000, "{early:#x}");
            // Up to 0x10000 above it: where #1464's or'ed ranges had the
            // file's value equal the search's.
            while u64::from(p.ctx.shared.borrow().kernel_handles.frontier()) < early + 0x1_0000 - 4 {
                p.ctx.shared.borrow_mut().stand_in("test").unwrap();
            }
            let late = open(p, 2);
            assert_eq!(late, early + 0x1_0000);
            // Closing the file leaves the search going.
            assert_eq!(p.k32("CloseHandle", &[late]), (1, SENTINEL));
            assert!(p.ctx.shared.borrow().finds.contains_key(&(early as u32)), "the search after the file's close");
            assert_eq!(p.k32("FindNextFileA", &[early, u64::from(FIND_DATA)]).0, 1, "the search goes on");
            // And closing a search leaves a file open.
            let file = open(p, 3);
            let search = find(p);
            assert_ne!(file, search);
            assert_eq!(p.k32("FindClose", &[search]).0, 1);
            assert_eq!(write(p, file, b"abcd"), (1, SENTINEL), "the file after the search's close");
            assert_eq!(information(p, file), (1, SENTINEL));
            assert_eq!(p.k32("CloseHandle", &[file]), (1, SENTINEL));
            assert_eq!(p.k32("FindClose", &[early]).0, 1);
        });
    }
}

#[test]
fn a_closed_mapping_is_no_handle_and_its_view_goes_on() {
    let _drive = drive("mapping");
    for wide in [true, false] {
        with_probe(wide, |p| {
            let f = open(p, 4);
            assert_eq!(write(p, f, b"abcd").0, 1);
            // PAGE_READWRITE, the file's size.
            let mapping = p.k32("CreateFileMappingA", &[f, 0, 4, 0, 0, 0]).0;
            assert_ne!(mapping, 0);
            let view = p.k32("MapViewOfFile", &[mapping, FILE_MAP_WRITE, 0, 0, 0]).0;
            assert_ne!(view, 0);
            assert_eq!(p.k32("CloseHandle", &[mapping]), (1, SENTINEL));
            // The handle is none from now on.
            assert_eq!(information(p, mapping), (0, ERROR_INVALID_HANDLE));
            assert_eq!(p.k32("DuplicateHandle", &[p.value(-1), mapping, p.value(-1), u64::from(OUT), 0, 0, 2]).0, 0);
            assert_eq!(p.k32("CloseHandle", &[mapping]), (0, ERROR_INVALID_HANDLE));
            assert!(!crate::win32::no_handle::known(p.ctx, mapping as u32));
            assert_eq!(p.k32("MapViewOfFile", &[mapping, FILE_MAP_WRITE, 0, 0, 0]).0, 0, "no new view through it");
            // Its view: what it has, what it writes reaches the file.
            assert_eq!(p.m.read_bytes(view as u32, 4), Some(b"abcd".to_vec()));
            p.m.write_bytes(view as u32, b"X").unwrap();
            assert_eq!(p.k32("UnmapViewOfFile", &[view]).0, 1);
            p.k32("SetFilePointer", &[f, 0, 0, 0]);
            p.m.write_bytes(BUF, &[0; 4]).unwrap();
            assert_eq!(p.k32("ReadFile", &[f, u64::from(BUF), 4, u64::from(COUNT), 0]).0, 1);
            assert_eq!(p.m.read_bytes(BUF, 4), Some(b"Xbcd".to_vec()), "x64 {wide}");
            assert_eq!(p.k32("CloseHandle", &[f]), (1, SENTINEL));
        });
    }
}

#[test]
fn a_paging_file_mappings_copy_closes_with_its_last_value() {
    // A paging-file mapping of the process's own table (the program's go
    // to `kobj` as shared sections; this is `xp`'s, whose bytes are kept
    // by handle): DuplicateHandle gives its value again.
    for wide in [true, false] {
        with_probe(wide, |p| {
            let mapping = {
                let mut shared = p.ctx.shared.borrow_mut();
                let handle = shared.alloc_kernel_handle().unwrap();
                shared.file_mappings.insert(handle, (0, 0x1000));
                u64::from(handle)
            };
            for _ in 0..2 {
                p.m.write_bytes(OUT, &0u64.to_le_bytes()).unwrap();
                assert_eq!(p.k32("DuplicateHandle", &[p.value(-1), mapping, p.value(-1), u64::from(OUT), 0, 0, 2]), (1, SENTINEL));
                assert_eq!(p.out_handle(), mapping, "a paging-file mapping's copy is its value");
            }
            for left in ["two values open", "one value open"] {
                assert_eq!(p.k32("CloseHandle", &[mapping]), (1, SENTINEL));
                assert_eq!(information(p, mapping), (1, SENTINEL), "{left}");
            }
            assert_eq!(p.k32("CloseHandle", &[mapping]), (1, SENTINEL));
            assert_eq!(information(p, mapping), (0, ERROR_INVALID_HANDLE), "the last closed");
            assert_eq!(p.k32("CloseHandle", &[mapping]), (0, ERROR_INVALID_HANDLE));
        });
    }
}
