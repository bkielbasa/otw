//! Folder change notifications between two processes of their own (pids
//! from `kobj`): one watches a folder of the test's drive C:, the other
//! changes it through the file calls (MoveFile, DeleteFile,
//! CreateDirectory, SetFileAttributes, RemoveDirectory), which reach the
//! file layer's notify hook (`platform::fs_watch`).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::kernel::syscall::{Args, SystemCalls};
use crate::platform::fs_watch::{ATTRIBUTES, DIR_NAME, FILE_NAME, LAST_WRITE, SIZE};
use crate::win32::own_code::testing::Noting;

const PATH: u32 = 0x5000;
const PATH2: u32 = 0x5400;
const OV: u32 = 0x6000;
const N: u32 = 0x6300;
const KEY: u32 = 0x6310;
const GOT: u32 = 0x6320;
const BUF: u32 = 0x7000;
const ROUTINE: u32 = 0x0040_1100;
const WAIT_TIMEOUT: u32 = 258;
const FILE_LIST_DIRECTORY: u32 = 1;
const OPEN_EXISTING: u32 = 3;
const BACKUP_SEMANTICS: u32 = 0x0200_0000;
const OVERLAPPED: u32 = 0x4000_0000;
const STATUS_PENDING: u64 = 0x103;

struct Process {
    ctx: ApiContext,
    m: Noting,
    x64: bool,
}

impl Process {
    fn new(x64: bool) -> Self {
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().x64 = x64;
        ctx.shared.borrow_mut().pid = kobj::with(|k| k.new_pid(0, false));
        Self { ctx, m: Noting::new(x64), x64 }
    }

    fn call(&mut self, name: &str, args: &[u32]) -> u32 {
        let import = crate::win32::ImportName::ByName(name.into());
        let args = if self.x64 {
            Args::new(args.iter().map(|&a| if a >= 0xFFFF_FFF0 { u64::from(a) | 0xFFFF_FFFF_0000_0000 } else { u64::from(a) }).collect(), true)
        } else {
            Args::narrow(args)
        };
        self.ctx.shared.borrow_mut().last_error = 0;
        let outcome = SystemCalls::call(&self.ctx, &mut self.m, "KERNEL32.dll", &import, &args, 0).unwrap_or_else(|| panic!("{name}"));
        outcome.wide.map_or(outcome.value, |wide| wide as u32)
    }

    fn error(&self) -> u32 {
        self.ctx.shared.borrow().last_error
    }

    /// `name` with the path `text` (written at `at`) first.
    fn path_call(&mut self, name: &str, text: &str, rest: &[u32]) -> u32 {
        self.put(PATH, text);
        let mut args = vec![PATH];
        args.extend_from_slice(rest);
        self.call(name, &args)
    }

    fn put(&mut self, at: u32, text: &str) {
        let mut bytes = text.as_bytes().to_vec();
        bytes.push(0);
        self.m.write_bytes(at, &bytes).unwrap();
    }

    fn mkdir(&mut self, text: &str) {
        assert_eq!(self.path_call("CreateDirectoryA", text, &[0]), 1, "CreateDirectoryA {text}");
    }

    fn file(&mut self, text: &str) {
        let host = crate::win32::crt::resolve(&self.ctx, text.as_bytes(), crate::win32::security::FileOp::Write).unwrap();
        // (Made through the file layer by path, as CopyFile makes one.)
        std::fs::write(host, b"x").unwrap();
    }

    fn mv(&mut self, from: &str, to: &str) {
        self.put(PATH2, to);
        assert_eq!(self.path_call("MoveFileA", from, &[PATH2]), 1, "MoveFileA {from}");
    }

    fn open_dir(&mut self, text: &str, flags: u32) -> u32 {
        let h = self.path_call("CreateFileA", text, &[FILE_LIST_DIRECTORY, 7, 0, OPEN_EXISTING, BACKUP_SEMANTICS | flags, 0]);
        assert_ne!(h, u32::MAX, "the folder opens");
        h
    }

    fn ov(&mut self, event: u32) -> u32 {
        self.m.write_bytes(OV, &[0; 32]).unwrap();
        let p = self.m.ptr_size();
        self.m.write_ptr(OV + 2 * p + 8, u64::from(event)).unwrap();
        OV
    }

    fn internal(&mut self) -> (u64, u64) {
        let p = self.m.ptr_size();
        (self.m.read_ptr(OV).unwrap(), self.m.read_ptr(OV + p).unwrap())
    }

    fn read(&mut self, h: u32, len: u32, subtree: bool, filter: u32, ov: u32, routine: u32) -> u32 {
        self.m.write_bytes(BUF, &[0xCC; 512]).unwrap();
        self.m.write_u32(N, 0xdead).unwrap();
        self.call("ReadDirectoryChangesW", &[h, BUF, len, u32::from(subtree), filter, N, ov, routine])
    }

    /// The records of `n` bytes in BUF: (NextEntryOffset, Action, name).
    fn records(&mut self, n: u32) -> Vec<(u32, u32, String)> {
        let mut out = Vec::new();
        let mut at = 0;
        while at < n {
            let next = self.m.read_u32(BUF + at).unwrap();
            let action = self.m.read_u32(BUF + at + 4).unwrap();
            let len = self.m.read_u32(BUF + at + 8).unwrap();
            let bytes = self.m.read_bytes(BUF + at + 12, len as usize).unwrap();
            let units: Vec<u16> = bytes.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
            out.push((next, action, String::from_utf16_lossy(&units)));
            if next == 0 {
                break;
            }
            at += next;
        }
        out
    }

    fn event(&mut self) -> u32 {
        self.call("CreateEventA", &[0, 1, 0, 0])
    }

    /// Its waits' round: the calls under way that can end, end.
    fn settle(&mut self) {
        crate::win32::ipc::poll(&self.ctx, &mut self.m);
        crate::win32::io_routines::look(&self.ctx, &mut self.m);
    }
}

fn names(records: &[(u32, u32, String)]) -> Vec<(u32, &str)> {
    records.iter().map(|(_, action, name)| (*action, name.as_str())).collect()
}

/// A drive C: of the test's own, a watcher and a changer.
fn two(name: &str, x64: bool) -> (crate::win32::crt::TestDir, Process, Process) {
    let drive = crate::win32::crt::TestDir::drive(name);
    (drive, Process::new(x64), Process::new(x64))
}

#[test]
fn a_change_notification_is_set_once_per_batch_and_unset_by_find_next() {
    for x64 in [false, true] {
        let (_drive, mut a, mut b) = two(if x64 { "dw-find-w" } else { "dw-find-n" }, x64);
        a.mkdir("C:\\w");
        let h = a.path_call("FindFirstChangeNotificationA", "C:\\w", &[0, FILE_NAME]);
        assert_ne!(h, u32::MAX);
        assert_eq!(a.call("WaitForSingleObject", &[h, 0]), WAIT_TIMEOUT, "nothing changed yet");
        b.file("C:\\w\\one");
        assert_eq!(a.call("WaitForSingleObject", &[h, 0]), 0, "another process's change sets it");
        assert_eq!(a.call("WaitForSingleObject", &[h, 0]), 0, "and it stays set");
        b.file("C:\\w\\two");
        assert_eq!(a.call("FindNextChangeNotification", &[h]), 1);
        assert_eq!(a.call("WaitForSingleObject", &[h, 0]), 0, "a change since it was set: set again at once");
        assert_eq!(a.call("FindNextChangeNotification", &[h]), 1);
        assert_eq!(a.call("WaitForSingleObject", &[h, 0]), WAIT_TIMEOUT, "none since");
        // Not in the filter: attributes; not in the folder: its subfolder.
        b.mkdir("C:\\w\\sub");
        assert_eq!(a.call("WaitForSingleObject", &[h, 0]), WAIT_TIMEOUT, "a folder made is DIR_NAME's");
        b.file("C:\\w\\sub\\deep");
        assert_eq!(a.call("WaitForSingleObject", &[h, 0]), WAIT_TIMEOUT, "no subtree");
        b.path_call("DeleteFileA", "C:\\w\\one", &[]);
        assert_eq!(a.call("WaitForSingleObject", &[h, 0]), 0);
        assert_eq!(a.call("FindCloseChangeNotification", &[h]), 1);
        assert_eq!(a.call("FindNextChangeNotification", &[h]), 0);
        assert_eq!(a.error(), 0, "closed: FALSE, the last error as it was (`w-next-closed`)");
    }
}

/// A 64-bit program's folder name above 4 GiB (#2246).
#[test]
fn a_folder_named_above_4_gib_is_watched() {
    let (_drive, mut a, mut b) = two("dw-find-high", true);
    a.mkdir("C:\\w");
    let name = 0x8_0000_0000;
    a.m.write_bytes_at(name, b"C:\\w\0").unwrap();
    let args = Args::new(vec![name, 0, u64::from(FILE_NAME)], true);
    let import = crate::win32::ImportName::ByName("FindFirstChangeNotificationA".into());
    let h = SystemCalls::call(&a.ctx, &mut a.m, "KERNEL32.dll", &import, &args, 0).unwrap().value;
    assert_ne!(h, u32::MAX, "error {}", a.error());
    b.file("C:\\w\\one");
    assert_eq!(a.call("WaitForSingleObject", &[h, 0]), 0);
}

#[test]
fn find_first_change_notification_refuses_no_filter_and_no_folder() {
    let (_drive, mut a, _b) = two("dw-refuse", false);
    a.mkdir("C:\\r");
    a.file("C:\\r\\file");
    assert_eq!(a.path_call("FindFirstChangeNotificationA", "C:\\r", &[0, 0]), u32::MAX);
    assert_eq!(a.error(), 87);
    assert_eq!(a.path_call("FindFirstChangeNotificationA", "C:\\r\\nothere", &[0, FILE_NAME]), u32::MAX);
    assert_eq!(a.error(), 2);
    assert_eq!(a.path_call("FindFirstChangeNotificationA", "C:\\r\\file", &[0, FILE_NAME]), u32::MAX);
    assert_eq!(a.error(), 267);
}

#[test]
fn a_subtree_watch_sees_its_subfolders_changes() {
    let (_drive, mut a, mut b) = two("dw-tree", false);
    a.mkdir("C:\\t");
    a.mkdir("C:\\t\\sub");
    let h = a.path_call("FindFirstChangeNotificationA", "C:\\t", &[1, FILE_NAME]);
    b.file("C:\\t\\sub\\deep");
    assert_eq!(a.call("WaitForSingleObject", &[h, 0]), 0);
    a.call("CloseHandle", &[h]);
}

#[test]
fn read_directory_changes_ends_with_the_other_processes_rename_as_one_pair() {
    for x64 in [false, true] {
        let (_drive, mut a, mut b) = two(if x64 { "dw-ren-w" } else { "dw-ren-n" }, x64);
        a.mkdir("C:\\d");
        a.file("C:\\d\\old.txt");
        let dir = a.open_dir("C:\\d", OVERLAPPED);
        let event = a.event();
        let ov = a.ov(event);
        assert_eq!(a.read(dir, 4096, false, FILE_NAME, ov, 0), 1, "TRUE while it waits");
        assert_eq!(a.internal().0, STATUS_PENDING);
        assert_eq!(a.call("WaitForSingleObject", &[event, 0]), WAIT_TIMEOUT);
        b.mv("C:\\d\\old.txt", "C:\\d\\New.TXT");
        assert_eq!(a.call("WaitForSingleObject", &[event, 0]), 0, "its event set");
        let (status, bytes) = a.internal();
        assert_eq!(status, 0);
        assert_eq!(a.call("GetOverlappedResult", &[dir, ov, N, 0]), 1);
        assert_eq!(u64::from(a.m.read_u32(N).unwrap()), bytes);
        let records = a.records(bytes as u32);
        assert_eq!(names(&records), [(4, "old.txt"), (5, "New.TXT")], "the pair, the new name as spelt");
        assert_eq!(records[0].0, 28, "the next record at a DWORD boundary: 12 + 14 bytes, 26, rounded up");
        a.call("CloseHandle", &[dir]);
    }
}

#[test]
fn each_filter_takes_its_own_changes_in_one_buffer() {
    let (_drive, mut a, mut b) = two("dw-filters", false);
    a.mkdir("C:\\f");
    a.file("C:\\f\\a");
    let cases: [(u32, &[(u32, &str)]); 4] = [
        (FILE_NAME, &[(2, "a"), (1, "b")]),
        (DIR_NAME, &[(1, "sub")]),
        (ATTRIBUTES, &[(3, "b")]),
        (FILE_NAME | DIR_NAME | ATTRIBUTES, &[(2, "a"), (1, "b"), (1, "sub"), (3, "b")]),
    ];
    for (i, (filter, want)) in cases.into_iter().enumerate() {
        let folder = format!("C:\\f{i}");
        a.mkdir(&folder);
        a.file(&format!("{folder}\\a"));
        let dir = a.open_dir(&folder, OVERLAPPED);
        let event = a.event();
        let ov = a.ov(event);
        a.read(dir, 4096, false, filter, ov, 0);
        // A move between folders: REMOVED there, ADDED here.
        b.mv(&format!("{folder}\\a"), "C:\\f\\moved");
        b.mv("C:\\f\\moved", &format!("{folder}\\b"));
        b.mkdir(&format!("{folder}\\sub"));
        assert_eq!(b.path_call("SetFileAttributesA", &format!("{folder}\\b"), &[1]), 1);
        a.settle();
        let bytes = a.internal().1 as u32;
        let records = a.records(bytes);
        assert_eq!(names(&records), want, "filter {filter:#x}");
        a.call("CloseHandle", &[dir]);
    }
    let _ = (SIZE, LAST_WRITE);
}

#[test]
fn changes_between_two_calls_are_kept_for_the_next_and_a_full_buffer_says_look_again() {
    let (_drive, mut a, mut b) = two("dw-kept", false);
    a.mkdir("C:\\k");
    let dir = a.open_dir("C:\\k", OVERLAPPED);
    let event = a.event();
    let ov = a.ov(event);
    a.read(dir, 64, false, FILE_NAME, ov, 0);
    b.mkdir("C:\\k\\ignored");
    b.file("C:\\k\\f1");
    a.settle();
    let n = a.internal().1 as u32;
    assert_eq!(names(&a.records(n)), [(1, "f1")]);
    // No call under way: kept.
    b.file("C:\\k\\f2");
    b.file("C:\\k\\f3");
    a.ov(event);
    assert_eq!(a.read(dir, 64, false, FILE_NAME, ov, 0), 1);
    assert_eq!(a.internal().0, 0, "ended in the call");
    let n = a.internal().1 as u32;
    assert_eq!(names(&a.records(n)), [(1, "f2"), (1, "f3")]);
    // More than 64 bytes kept: TRUE with 0 bytes, STATUS_NOTIFY_ENUM_DIR.
    for i in 0..5 {
        b.file(&format!("C:\\k\\many-{i}"));
    }
    a.ov(event);
    a.read(dir, 64, false, FILE_NAME, ov, 0);
    assert_eq!(a.internal(), (STATUS_NOTIFY_ENUM_DIR, 0));
    assert_eq!(a.call("GetOverlappedResult", &[dir, ov, N, 0]), 1);
    assert_eq!(a.m.read_u32(N).unwrap(), 0);
    // A record larger than this call's buffer: the same.
    b.file("C:\\k\\a-long-name");
    a.ov(event);
    a.read(dir, 8, false, FILE_NAME, ov, 0);
    assert_eq!(a.internal(), (STATUS_NOTIFY_ENUM_DIR, 0));
    a.call("CloseHandle", &[dir]);
}

#[test]
fn a_completion_port_gets_the_call_and_a_routine_is_queued() {
    let (_drive, mut a, mut b) = two("dw-port", true);
    a.mkdir("C:\\p");
    let dir = a.open_dir("C:\\p", OVERLAPPED);
    let port = a.call("CreateIoCompletionPort", &[dir, 0, 0x55, 0]);
    assert_ne!(port, 0);
    let ov = a.ov(0);
    a.read(dir, 4096, false, FILE_NAME, ov, 0);
    b.file("C:\\p\\one");
    a.settle();
    a.m.write_u32(N, 0xdead).unwrap();
    assert_eq!(a.call("GetQueuedCompletionStatus", &[port, N, KEY, GOT, 0]), 1);
    assert_eq!(a.m.read_u32(N).unwrap(), 18, "12 + 6: the last record unpadded (`c-create`: 22 for a.txt)");
    assert_eq!(a.m.read_u32(KEY).unwrap(), 0x55);
    assert_eq!(a.m.read_u32(GOT).unwrap(), ov);
    a.call("CloseHandle", &[dir]);
    a.call("CloseHandle", &[port]);
    // A routine: queued to the thread, called in its alertable wait.
    let dir = a.open_dir("C:\\p", OVERLAPPED);
    let event = a.event();
    let ov = a.ov(event);
    assert_eq!(a.read(dir, 4096, false, FILE_NAME, ov, ROUTINE), 1);
    b.file("C:\\p\\two");
    a.settle();
    assert_eq!(a.call("SleepEx", &[0, 1]), 0xC0, "WAIT_IO_COMPLETION");
    let calls = std::mem::take(&mut a.m.calls);
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0].0, ROUTINE);
    assert_eq!(&calls[0].1[..2], &[0, 18]);
    assert_eq!(a.call("WaitForSingleObject", &[event, 0]), WAIT_TIMEOUT, "its hEvent is the program's");
    a.call("CloseHandle", &[dir]);
}

#[test]
fn cancel_close_and_the_folder_deleted_end_a_call_under_way() {
    let (_drive, mut a, mut b) = two("dw-end", false);
    a.mkdir("C:\\e");
    a.mkdir("C:\\e\\gone");
    let dir = a.open_dir("C:\\e", OVERLAPPED);
    let event = a.event();
    let ov = a.ov(event);
    a.read(dir, 4096, false, FILE_NAME, ov, 0);
    assert_eq!(a.call("CancelIo", &[dir]), 1);
    assert_eq!(a.internal(), (STATUS_CANCELLED, 0));
    assert_eq!(a.call("WaitForSingleObject", &[event, 0]), 0);
    assert_eq!(a.call("GetOverlappedResult", &[dir, ov, N, 0]), 0);
    assert_eq!(a.error(), 995);
    a.ov(event);
    a.read(dir, 4096, false, FILE_NAME, ov, 0);
    assert_eq!(a.call("CloseHandle", &[dir]), 1);
    assert_eq!(a.internal(), (STATUS_NOTIFY_CLEANUP, 0));
    assert_eq!(a.call("WaitForSingleObject", &[event, 0]), 0);
    // The folder watched deleted by the other process.
    let dir = a.open_dir("C:\\e\\gone", OVERLAPPED);
    a.ov(event);
    a.read(dir, 4096, false, FILE_NAME, ov, 0);
    assert_eq!(b.path_call("RemoveDirectoryA", "C:\\e\\gone", &[]), 1);
    a.settle();
    assert_eq!(a.internal(), (STATUS_DELETE_PENDING, 0));
    assert_eq!(a.call("GetOverlappedResult", &[dir, ov, N, 0]), 0);
    assert_eq!(a.error(), 5, "`c-gone`: ERROR_ACCESS_DENIED");
    assert_eq!(a.read(dir, 4096, false, FILE_NAME, ov, 0), 0, "`c-gone-again`: refused at once");
    assert_eq!(a.error(), 5);
    a.call("CloseHandle", &[dir]);
}

#[test]
fn a_synchronous_call_waits_off_the_cpu_for_the_change() {
    let (_drive, mut a, mut b) = two("dw-sync", false);
    a.mkdir("C:\\s");
    let dir = a.open_dir("C:\\s", 0);
    a.m.suspends = true;
    assert_eq!(a.read(dir, 4096, false, FILE_NAME, 0, 0), 0);
    assert!(a.m.suspended, "off the CPU");
    let thread = a.m.thread;
    assert!(!crate::win32::ipc::wait_over(&a.ctx, thread));
    b.file("C:\\s\\later");
    assert!(crate::win32::ipc::wait_over(&a.ctx, thread), "the change lets it go on");
    // Made again as it runs.
    assert_eq!(a.read(dir, 4096, false, FILE_NAME, 0, 0), 1);
    let n = a.m.read_u32(N).unwrap();
    assert_eq!(names(&a.records(n)), [(1, "later")]);
    a.call("CloseHandle", &[dir]);
}

#[test]
fn records_are_dword_aligned_and_the_last_ends_the_count() {
    let taken = fs_watch::Taken {
        records: vec![fs_watch::Record { action: 1, name: "abc".into() }, fs_watch::Record { action: 2, name: "d".into() }],
        ..Default::default()
    };
    let (status, bytes) = encode(&taken, 4096);
    assert_eq!(status, 0);
    assert_eq!(u32::from_le_bytes(bytes[0..4].try_into().unwrap()), 20);
    assert_eq!(u32::from_le_bytes(bytes[8..12].try_into().unwrap()), 6);
    assert_eq!(bytes.len(), 20 + 14);
    assert_eq!(encode(&taken, 30).0, STATUS_NOTIFY_ENUM_DIR);
    assert_eq!(encode(&fs_watch::Taken { gone: true, ..Default::default() }, 4096).0, STATUS_DELETE_PENDING);
}
