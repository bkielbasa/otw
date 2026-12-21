//! Tests of reads at and past the end of a file: ReadFile with and without
//! an OVERLAPPED, GetOverlappedResult after one and NtReadFile, as
//! `eof1191.c` saw them on Windows Server 2025 and 2022 (#1191); and
//! ReadFile and WriteFile on a FILE_FLAG_OVERLAPPED handle (#1206).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use crate::win32::GuestMemory;

/// `scripts/windows-oracle/eof1191.c`'s output (runs in its notes).
const WINDOWS: &str = include_str!("../testdata/eof1191-windows.txt");

/// What Windows printed after `kind` (sync, async, nt, big) and `label`.
fn windows(kind: &str, label: &str) -> &'static str {
    let prefix = format!("{kind:<5} {label:<44} ");
    WINDOWS.lines().find_map(|line| line.strip_prefix(prefix.as_str())).unwrap_or_else(|| panic!("no line {prefix:?}"))
}

/// C's `%#llx`: 0 without a prefix.
fn hex(value: u64) -> String {
    if value == 0 {
        "0".into()
    } else {
        format!("{value:#x}")
    }
}

const PATH: &str = "C:\\Eof1191Dir\\target.data";
const COUNT: u32 = 0x2800;
const OVERLAPPED: u32 = 0x3000;
const BUFFER: u32 = 0x8000;
const HIGH: u32 = 0x2900;
/// What `eof1191.c` leaves in a count no call writes.
const UNTOUCHED: u32 = 12345;

/// A process of the test's own, with `eof1191.c`'s file of 100 bytes.
struct Me {
    ctx: crate::win32::ApiContext,
    m: crate::win32::nt6::testing::Sparse,
    drive: crate::win32::crt::TestDir,
}

impl Me {
    fn new() -> Self {
        let drive = crate::win32::crt::TestDir::drive("eof1191");
        ::std::fs::create_dir_all(drive.join("Eof1191Dir")).unwrap();
        ::std::fs::write(drive.join("Eof1191Dir").join("target.data"), [b'x'; 100]).unwrap();
        let mut m = crate::win32::nt6::testing::Sparse::new(4);
        m.write_bytes(0x1_0000, &[PATH.as_bytes(), &[0]].concat()).unwrap();
        Self { ctx: crate::win32::ApiContext::default(), m, drive }
    }

    /// `C:\Eof1191Dir\NAME`, `size` bytes of 0.
    fn drive_file(&self, name: &str, size: usize) {
        ::std::fs::write(self.drive.join("Eof1191Dir").join(name), vec![0u8; size]).unwrap();
    }

    /// KERNEL32's `name`: its value.
    fn call(&mut self, name: &str, args: &[u32]) -> u32 {
        use crate::kernel::syscall::{Args, SystemCalls};
        self.ctx.shared.borrow_mut().last_error = 0;
        let name_ = crate::win32::ImportName::ByName(name.into());
        SystemCalls::call(&self.ctx, &mut self.m, "KERNEL32.dll", &name_, &Args::narrow(args), 0).unwrap_or_else(|| panic!("{name}")).value
    }

    /// "ok" or "err N", as `eof1191.c`'s res prints a BOOL.
    fn res(&self, value: u32) -> String {
        if value != 0 {
            "ok".into()
        } else {
            format!("err {}", self.ctx.shared.borrow().last_error)
        }
    }

    /// The file, opened to read (and write), sharing reading and writing.
    fn open(&mut self, write: bool) -> u32 {
        let access = if write { 0xC000_0000 } else { 0x8000_0000 };
        let handle = self.call("CreateFileA", &[0x1_0000, access, 3, 0, 3, 0, 0]);
        assert_ne!(handle, u32::MAX);
        handle
    }

    fn seek(&mut self, h: u32, to: u64) {
        self.m.write_u32(HIGH, (to >> 32) as u32).unwrap();
        self.call("SetFilePointer", &[h, to as u32, HIGH, 0]);
    }

    fn position(&mut self, h: u32) -> u64 {
        self.m.write_u32(HIGH, 0).unwrap();
        let low = self.call("SetFilePointer", &[h, 0, HIGH, 1]);
        u64::from(self.m.read_u32(HIGH).unwrap()) << 32 | u64::from(low)
    }

    /// An OVERLAPPED at `offset`, Internal and InternalHigh 0xAAAA and
    /// 0xBBBB, with `event`.
    fn overlapped(&mut self, offset: u64, event: u32) {
        self.m.write_bytes(OVERLAPPED, &[0; 20]).unwrap();
        self.m.write_u32(OVERLAPPED, 0xAAAA).unwrap();
        self.m.write_u32(OVERLAPPED + 4, 0xBBBB).unwrap();
        self.m.write_u32(OVERLAPPED + 8, offset as u32).unwrap();
        self.m.write_u32(OVERLAPPED + 12, (offset >> 32) as u32).unwrap();
        self.m.write_u32(OVERLAPPED + 16, event).unwrap();
    }

    /// Internal, InternalHigh.
    fn status(&mut self) -> (u32, u32) {
        (self.m.read_u32(OVERLAPPED).unwrap(), self.m.read_u32(OVERLAPPED + 4).unwrap())
    }

    fn event(&mut self, event: u32) -> &'static str {
        if self.call("WaitForSingleObject", &[event, 0]) == 0 { "set" } else { "unset" }
    }

    /// `eof1191.c`'s read_sync: ReadFile of `length` from the position
    /// `from`, or at `offset` with an OVERLAPPED (and its event).
    fn read_sync(&mut self, from: u64, offset: Option<u64>, length: u32, count: bool) -> String {
        let h = self.open(false);
        let event = self.call("CreateEventA", &[0, 1, 0, 0]);
        self.m.write_u32(COUNT, UNTOUCHED).unwrap();
        self.seek(h, from);
        let count_at = if count { COUNT } else { 0 };
        let line = match offset {
            None => {
                let got = self.call("ReadFile", &[h, BUFFER, length, count_at, 0]);
                let (got, moved) = (self.res(got), self.m.read_u32(COUNT).unwrap());
                format!("{got}, moved {moved}, position {}", self.position(h))
            }
            Some(offset) => {
                self.overlapped(offset, event);
                let got = self.call("ReadFile", &[h, BUFFER, length, count_at, OVERLAPPED]);
                let (got, moved) = (self.res(got), self.m.read_u32(COUNT).unwrap());
                let (internal, high) = self.status();
                let set = self.event(event);
                format!("{got}, moved {moved}, Internal {}, InternalHigh {high}, event {set}, position {}", hex(internal.into()), self.position(h))
            }
        };
        self.call("CloseHandle", &[event]);
        self.call("CloseHandle", &[h]);
        line
    }

    /// `eof1191.c`'s read_from: ReadFile of 10 with an OVERLAPPED at
    /// `offset` after a seek to `from`.
    fn read_from(&mut self, write: bool, from: u64, offset: u64) -> String {
        let h = self.open(write);
        self.m.write_u32(COUNT, UNTOUCHED).unwrap();
        self.seek(h, from);
        self.overlapped(offset, 0);
        let got = self.call("ReadFile", &[h, BUFFER, 10, COUNT, OVERLAPPED]);
        let (got, moved) = (self.res(got), self.m.read_u32(COUNT).unwrap());
        let line = format!("{got}, moved {moved}, position {}", self.position(h));
        self.call("CloseHandle", &[h]);
        line
    }
}

#[test]
fn reads_at_and_past_the_end_of_a_file_as_on_windows() {
    let mut me = Me::new();
    // (label, the position first, the OVERLAPPED's offset, the length,
    // whether there is a count)
    let steps: [(&str, u64, Option<u64>, u32, bool); 14] = [
        // Without an OVERLAPPED: TRUE, with no bytes past the end.
        ("10 at the position 95 (cut short)", 95, None, 10, true),
        ("10 at the position 100 (the end)", 100, None, 10, true),
        ("10 at the position 150 (past)", 150, None, 10, true),
        ("0 at the position 150 (past)", 150, None, 0, true),
        ("10 at the position 150, no count", 150, None, 10, false),
        // With one: ERROR_HANDLE_EOF at or past the end, STATUS_END_OF_FILE
        // in the OVERLAPPED, its event set, the position at the offset.
        ("10 at 95 (cut short)", 7, Some(95), 10, true),
        ("10 at 100 (the end)", 7, Some(100), 10, true),
        ("10 at 150 (past)", 7, Some(150), 10, true),
        ("10 at 0x1:00000000 (far past)", 7, Some(1 << 32), 10, true),
        ("10 at 150, no count", 7, Some(150), 10, false),
        ("first: 10 at 150 (past)", 7, Some(150), 10, true),
        // No bytes: TRUE, and the position stays.
        ("0 at 100 (the end)", 7, Some(100), 0, true),
        ("0 at 150 (past)", 7, Some(150), 0, true),
        ("10 at 0 (whole)", 7, Some(0), 10, true),
    ];
    for (label, from, offset, length, count) in steps {
        assert_eq!(me.read_sync(from, offset, length, count), windows("sync", label), "{label}");
    }
    // Wherever the position was, and whatever the handle's access: the
    // position at the offset.
    for (label, write, from, offset) in [
        ("from 200: 10 at 150 (past)", false, 200, 150),
        ("from 120: 10 at 150 (past)", false, 120, 150),
        ("from 150: 10 at 120 (past)", false, 150, 120),
        ("from 50: 10 at 150 (past)", false, 50, 150),
        ("from 200: 10 at 100 (the end)", false, 200, 100),
        ("from 200: 10 at 95 (cut short)", false, 200, 95),
        ("read-write, from 7: 10 at 150 (past)", true, 7, 150),
        ("read-write, from 200: 10 at 150 (past)", true, 200, 150),
    ] {
        assert_eq!(me.read_from(write, from, offset), windows("sync", label), "{label}");
    }
}

#[test]
fn another_handle_s_lock_elsewhere_changes_nothing_at_the_end() {
    let mut me = Me::new();
    let holder = me.open(false);
    assert_eq!(me.call("LockFile", &[holder, 1000, 0, 16, 0]), 1);
    for (label, from, offset) in [
        ("locked far: 10 at 150 (past)", 7, Some(150)),
        ("locked far: 10 at 100 (the end)", 7, Some(100)),
        ("locked far: 10 at 95 (cut short)", 7, Some(95)),
        ("locked far: 10 at 0x1:00000000 (far past)", 7, Some(1 << 32)),
        ("locked far: 10 at the position 150 (past)", 150, None),
    ] {
        assert_eq!(me.read_sync(from, offset, 10, true), windows("sync", label), "{label}");
    }
    // A read the lock refuses, then one past the end, on one handle.
    let other = me.open(true);
    for (label, offset) in [("same handle: 4 at 1000 (locked)", 1000), ("same handle, then: 4 at 500 (past)", 500)] {
        me.overlapped(offset, 0);
        let got = me.call("ReadFile", &[other, BUFFER, 4, COUNT, OVERLAPPED]);
        let line = format!("{}, position {}", me.res(got), me.position(other));
        assert_eq!(line, windows("sync", label), "{label}");
    }
    assert_eq!(me.call("UnlockFile", &[holder, 1000, 0, 16, 0]), 1);
    // A shared lock, then none.
    me.overlapped(1000, 0);
    assert_eq!(me.call("LockFileEx", &[holder, 0, 0, 16, 0, OVERLAPPED]), 1);
    assert_eq!(me.read_sync(7, Some(150), 10, true), windows("sync", "shared far: 10 at 150 (past)"));
    assert_eq!(me.call("UnlockFile", &[holder, 1000, 0, 16, 0]), 1);
    assert_eq!(me.read_sync(7, Some(150), 10, true), windows("sync", "unlocked: 10 at 150 (past)"));
    for h in [other, holder] {
        me.call("CloseHandle", &[h]);
    }
}

/// On a FILE_FLAG_OVERLAPPED handle every read answers ERROR_IO_PENDING,
/// at and past the end too, with the OVERLAPPED already saying what it
/// did (#1206); GetOverlappedResult then gives that.
#[test]
fn a_read_on_an_overlapped_handle_pends_and_get_overlapped_result_gives_it() {
    let mut me = Me::new();
    for (label, offset, length, with_event) in [
        ("10 at 95 (cut short)", 95, 10, true),
        ("10 at 100 (the end)", 100, 10, true),
        ("10 at 150 (past)", 150, 10, true),
        ("0 at 150 (past)", 150, 0, true),
        ("10 at 150 (past), no event", 150, 10, false),
    ] {
        // FILE_FLAG_OVERLAPPED
        let h = me.call("CreateFileA", &[0x1_0000, 0x8000_0000, 3, 0, 3, 0x4000_0000, 0]);
        let event = if with_event { me.call("CreateEventA", &[0, 1, 0, 0]) } else { 0 };
        me.overlapped(offset, event);
        me.m.write_u32(COUNT, UNTOUCHED).unwrap();
        let read = me.call("ReadFile", &[h, BUFFER, length, COUNT, OVERLAPPED]);
        let error = me.ctx.shared.borrow().last_error;
        let (moved, (internal, high)) = (me.m.read_u32(COUNT).unwrap(), me.status());
        let mut line = format!("{}, moved {moved}, Internal {}, InternalHigh {high}", if read != 0 { "ok" } else { "err" }, hex(internal.into()));
        if read == 0 {
            line += &format!(" (err {error})");
        }
        me.m.write_u32(COUNT, 54321).unwrap();
        let done = me.call("GetOverlappedResult", &[h, OVERLAPPED, COUNT, 1]);
        let (done, got) = (me.res(done), me.m.read_u32(COUNT).unwrap());
        let (internal, high) = me.status();
        let set = if with_event { me.event(event) } else { "none" };
        line += &format!("; GetOverlappedResult {done}, bytes {got}, Internal {}, InternalHigh {high}, event {set}", hex(internal.into()));
        assert_eq!(line, windows("async", label), "{label}");
        for handle in [event, h] {
            if handle != 0 {
                me.call("CloseHandle", &[handle]);
            }
        }
    }
}

/// `eof1191.c`'s io_pending (#1206): ReadFile or WriteFile on a
/// FILE_FLAG_OVERLAPPED handle of a file of 100 bytes made again, at
/// `offset` (None: no OVERLAPPED; u64::MAX: FILE_WRITE_TO_END_OF_FILE),
/// then GetOverlappedResult without waiting; its line as the probe prints
/// it.
fn io_pending(me: &mut Me, write: bool, offset: Option<u64>, length: u32, event: Option<bool>, locked: bool) -> String {
    const NAME: u32 = 0x1_1000;
    const GOT: u32 = 0x2804;
    ::std::fs::write(me.drive.join("Eof1191Dir").join("pending.data"), [b'x'; 100]).unwrap();
    me.m.write_bytes(NAME, b"C:\\Eof1191Dir\\pending.data\0").unwrap();
    let h = me.call("CreateFileA", &[NAME, 0xC000_0000, 3, 0, 3, 0x4000_0000, 0]);
    assert_ne!(h, u32::MAX);
    let holder = locked.then(|| me.call("CreateFileA", &[NAME, 0x8000_0000, 3, 0, 3, 0, 0]));
    if let Some(holder) = holder {
        assert_eq!(me.call("LockFile", &[holder, 0, 0, 16, 0]), 1);
    }
    me.seek(h, 7);
    me.m.write_bytes(BUFFER, &[b'y'; 16]).unwrap();
    me.m.write_u32(COUNT, UNTOUCHED).unwrap();
    me.m.write_u32(GOT, 54321).unwrap();
    let event_handle = event.map_or(0, |preset| me.call("CreateEventA", &[0, 1, preset.into(), 0]));
    me.overlapped(offset.unwrap_or(0), event_handle);
    let at = if offset.is_some() { OVERLAPPED } else { 0 };
    let done = me.call(if write { "WriteFile" } else { "ReadFile" }, &[h, BUFFER, length, COUNT, at]);
    let error = if done != 0 { 0 } else { me.ctx.shared.borrow().last_error };
    let mut line = format!("{} {error}, moved {}", if done != 0 { "ok" } else { "err" }, me.m.read_u32(COUNT).unwrap());
    if offset.is_some() {
        let (internal, high) = me.status();
        let set = if event.is_some() { me.event(event_handle) } else { "none" };
        line += &format!(", Internal {}, InternalHigh {high}, event {set}", hex(internal.into()));
        let result = me.call("GetOverlappedResult", &[h, OVERLAPPED, GOT, 0]);
        line += &format!("; GetOverlappedResult {}, bytes {}", me.res(result), me.m.read_u32(GOT).unwrap());
    }
    let size = me.call("GetFileSize", &[h, 0]);
    line += &format!(", position {}, size {size}", me.position(h));
    for handle in [Some(event_handle).filter(|&e| e != 0), holder, Some(h)].into_iter().flatten() {
        me.call("CloseHandle", &[handle]);
    }
    line
}

/// On a FILE_FLAG_OVERLAPPED handle a read always pends, even one a lock
/// refuses (its OVERLAPPED says STATUS_FILE_LOCK_CONFLICT); a write is
/// done in the call, and one a lock refuses fails at once, its OVERLAPPED
/// left at STATUS_PENDING; neither moves the handle's position, and
/// without an OVERLAPPED both are ERROR_INVALID_PARAMETER (#1206).
#[test]
fn reads_and_writes_on_an_overlapped_handle_as_on_windows() {
    let mut me = Me::new();
    let all_ones = u64::MAX;
    for (label, write, offset, length, event, locked) in [
        ("read 10 at 0 (whole)", false, Some(0), 10, Some(false), false),
        ("read 10 at 0, event set before", false, Some(0), 10, Some(true), false),
        ("read 10 at 0, no event", false, Some(0), 10, None, false),
        ("read 10 at 95 (cut short)", false, Some(95), 10, Some(false), false),
        ("read 10 at 150 (past)", false, Some(150), 10, Some(false), false),
        ("read 0 at 50", false, Some(50), 0, Some(false), false),
        ("read 10, no OVERLAPPED", false, None, 10, Some(false), false),
        ("read 4 at 0 (locked)", false, Some(0), 4, Some(false), true),
        ("write 10 at 0 (inside)", true, Some(0), 10, Some(false), false),
        ("write 10 at 0, event set before", true, Some(0), 10, Some(true), false),
        ("write 10 at 95 (extends)", true, Some(95), 10, Some(false), false),
        ("write 10 at 100 (the end)", true, Some(100), 10, Some(false), false),
        ("write 10 at 150 (past)", true, Some(150), 10, Some(false), false),
        ("write 10 at 0xFFFFFFFF:FFFFFFFF (to the end)", true, Some(all_ones), 10, Some(false), false),
        ("write 0 at 50", true, Some(50), 0, Some(false), false),
        ("write 10, no OVERLAPPED", true, None, 10, Some(false), false),
        ("write 4 at 0 (locked)", true, Some(0), 4, Some(false), true),
    ] {
        assert_eq!(io_pending(&mut me, write, offset, length, event, locked), windows("pend", label), "{label}");
    }
    assert_eq!(WINDOWS.lines().filter(|line| line.starts_with("pend ")).count(), 17);
}

/// A pending read has its bytes in the buffer by the time GetOverlappedResult
/// says it is done, and a copy of the handle pends as the handle does.
#[test]
fn a_pending_read_has_its_bytes_and_a_duplicate_pends_too() {
    let mut me = Me::new();
    let h = me.call("CreateFileA", &[0x1_0000, 0x8000_0000, 3, 0, 3, 0x4000_0000, 0]);
    me.m.write_u32(0x2A00, 0).unwrap();
    assert_eq!(me.call("DuplicateHandle", &[u32::MAX, h, u32::MAX, 0x2A00, 0, 0, 2]), 1);
    let copy = me.m.read_u32(0x2A00).unwrap();
    assert_ne!(copy, h);
    for handle in [h, copy] {
        me.m.write_bytes(BUFFER, &[0; 4]).unwrap();
        me.overlapped(96, 0);
        assert_eq!(me.call("ReadFile", &[handle, BUFFER, 8, COUNT, OVERLAPPED]), 0);
        assert_eq!(me.ctx.shared.borrow().last_error, 997);
        assert_eq!(me.m.read_bytes(BUFFER, 4).unwrap(), b"xxxx");
        assert_eq!(me.status(), (0, 4));
    }
    // Closed, the handle's number is no overlapped file any more.
    me.call("CloseHandle", &[h]);
    assert!(!super::is_overlapped_file(&me.ctx, h));
    assert!(super::is_overlapped_file(&me.ctx, copy));
}

#[test]
fn nt_read_file_at_and_past_the_end_as_on_windows() {
    let mut me = Me::new();
    let (status_block, offset_at) = (0x2A00, 0x2B00);
    for (label, from, offset, length) in [
        ("10 at the position 95 (cut short)", 95, None, 10),
        ("10 at the position 100 (the end)", 100, None, 10),
        ("10 at the position 150 (past)", 150, None, 10),
        ("0 at the position 150 (past)", 150, None, 0),
        ("0 at the position 100 (the end)", 100, None, 0),
        ("10 at 95 (cut short)", 7, Some(95u64), 10),
        ("10 at 100 (the end)", 7, Some(100), 10),
        ("10 at 150 (past)", 7, Some(150), 10),
        // No bytes leave the position, whatever the offset.
        ("0 at 150 (past)", 7, Some(150), 0),
    ] {
        let h = me.open(false);
        me.seek(h, from);
        me.m.write_u32(status_block, 0x1111).unwrap();
        me.m.write_u32(status_block + 4, 0x2222).unwrap();
        let at = match offset {
            Some(offset) => {
                me.m.write_bytes(offset_at, &offset.to_le_bytes()).unwrap();
                offset_at
            }
            None => 0,
        };
        let args = [h, 0, 0, 0, status_block, BUFFER, length, at, 0].map(u64::from);
        let status = crate::win32::nt::call(&me.ctx, &mut me.m, "NtReadFile", &args).unwrap().wide.unwrap();
        let (io, information) = (me.m.read_u32(status_block).unwrap(), me.m.read_u32(status_block + 4).unwrap());
        let line = format!("status {}, io {}, information {information}, position {}", hex(status), hex(io.into()), me.position(h));
        assert_eq!(line, windows("nt", label), "{label}");
        me.call("CloseHandle", &[h]);
    }
}

/// What the first call on a handle does to a later read past the end:
/// once the handle has moved bytes (read or written some), the read
/// leaves its position where it was; before, it moves it to the offset.
#[test]
fn a_handle_that_has_moved_bytes_stays_where_it_was_at_the_end() {
    let mut me = Me::new();
    let kept: Vec<&str> = WINDOWS.lines().filter_map(|line| line.strip_prefix("first ")).collect();
    assert_eq!(kept.len(), 14);
    for (index, pair) in kept.chunks(2).enumerate() {
        let h = me.open(true);
        me.m.write_bytes(BUFFER, &[b'x'; 16]).unwrap();
        let got = match index {
            // (each as eof1191.c's first_round)
            0 => {
                me.overlapped(150, 0);
                me.call("ReadFile", &[h, BUFFER, 10, COUNT, OVERLAPPED])
            }
            1 => {
                me.overlapped(20, 0);
                me.call("ReadFile", &[h, BUFFER, 0, COUNT, OVERLAPPED])
            }
            2 => {
                me.overlapped(95, 0);
                me.call("ReadFile", &[h, BUFFER, 10, COUNT, OVERLAPPED])
            }
            3 => {
                me.overlapped(0, 0);
                me.call("WriteFile", &[h, BUFFER, 1, COUNT, OVERLAPPED])
            }
            4 => {
                me.seek(h, 150);
                me.call("ReadFile", &[h, BUFFER, 10, COUNT, 0])
            }
            5 => me.call("ReadFile", &[h, BUFFER, 10, COUNT, 0]),
            _ => 1,
        };
        let first = format!("{}, position {}", me.res(got), me.position(h));
        let (label, want) = pair[0].split_at(45);
        assert_eq!(first, want, "{label}");
        me.seek(h, 7);
        me.overlapped(120, 0);
        let got = me.call("ReadFile", &[h, BUFFER, 10, COUNT, OVERLAPPED]);
        let then = format!("{}, position {}", me.res(got), me.position(h));
        assert_eq!(then, &pair[1][45..], "then, after {label}");
        me.call("CloseHandle", &[h]);
    }
}

/// `lock1179.c`'s reads on a file of 4096 (or 4000) bytes, with locks
/// at 0-15 and 5000-5015 or none: after a read of bytes at 16, reads
/// past the end leave the position where it was (where a refused read at
/// 5000 put it, when there is one): lock1179.c's "ReadFile 4 at 4500 (free,
/// past the end): err 38, moved 0, size 4096, position 5000" (#1191).
#[test]
fn reads_past_the_end_after_a_read_of_bytes_leave_the_position_as_on_windows() {
    let mut me = Me::new();
    me.m.write_bytes(0x1_4000, b"C:\\Eof1191Dir\\big.data\0").unwrap();
    let lines: Vec<&str> = WINDOWS.lines().filter_map(|line| line.strip_prefix("big   ")).collect();
    let mut kept = lines.iter();
    for (name, locks, refused_first, size) in [
        ("as lock1179.c", true, true, 4096u32),
        ("no refused read first", true, false, 4096),
        ("no locks", false, false, 4096),
        ("no locks, 4000 bytes", false, false, 4000),
        ("locks, 4000 bytes", true, true, 4000),
    ] {
        assert_eq!(*kept.next().unwrap(), format!("round: {name} (size {size})"));
        me.drive_file("big.data", size as usize);
        let holder = me.call("CreateFileA", &[0x1_4000, 0xC000_0000, 7, 0, 3, 0, 0]);
        let other = me.call("CreateFileA", &[0x1_4000, 0xC000_0000, 7, 0, 3, 0, 0]);
        if locks {
            assert_eq!(me.call("LockFile", &[holder, 0, 0, 16, 0]), 1);
            assert_eq!(me.call("LockFile", &[holder, 5000, 0, 16, 0]), 1);
        }
        let mut reads = vec![("4 at 16", 16)];
        if refused_first {
            reads.push(("4 at 5000", 5000));
        }
        reads.extend([("4 at 4500", 4500), ("4 at 9000", 9000), ("4 at 4500 again", 4500)]);
        for (label, at) in reads {
            me.m.write_u32(COUNT, UNTOUCHED).unwrap();
            me.overlapped(at, 0);
            let got = me.call("ReadFile", &[other, BUFFER, 4, COUNT, OVERLAPPED]);
            let line = format!("{}, moved {}, position {}", me.res(got), me.m.read_u32(COUNT).unwrap(), me.position(other));
            assert_eq!(format!("{label:<44} {line}"), *kept.next().unwrap(), "{name}");
            if name == "as lock1179.c" && label == "4 at 4500" {
                let lock1179 = include_str!("../testdata/lock1179-windows.txt");
                assert!(lock1179.contains(&format!("ReadFile 4 at 4500 (free, past the end): {}, size 4096, {}", &line[..line.find(", position").unwrap()], &line[line.find("position").unwrap()..])));
            }
        }
        if locks {
            assert_eq!(me.call("UnlockFile", &[holder, 0, 0, 16, 0]), 1);
            assert_eq!(me.call("UnlockFile", &[holder, 5000, 0, 16, 0]), 1);
        }
        for h in [other, holder] {
            me.call("CloseHandle", &[h]);
        }
    }
    assert!(kept.next().is_none());
}
