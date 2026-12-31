//! CRT byte-range lock tests extracted from `otw-win32-core::win32::locks`.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::kernel::syscall::{Args, SystemCalls};
use crate::win32::locks::ERROR_LOCK_VIOLATION;
use crate::win32::nt6::testing::{guest_string, Sparse};
use crate::win32::{ucrt, ApiContext, GuestMemory, ImportName};

const DIR: &str = "C:\\Lock1110Dir";
const FILE: &str = "C:\\Lock1110Dir\\LockTargetFile1110.data";
const LOCK1179: &str = include_str!("../../../../otw-win32-core/src/win32/testdata/lock1179-windows.txt");
const FILE1179: &str = "C:\\Lock1179Dir\\target.data";
const LOCK1182: &str = include_str!("../../../../otw-win32-core/src/win32/testdata/lock1182-windows.txt");
const FILE1182: &str = "C:\\Lock1182Dir\\target.data";
const MOVED1182: &str = "C:\\Lock1182Dir\\moved.data";

const BUFFER: u32 = 0x8000;
const BINARY: u64 = 0x8000;
const TEXT: u64 = 0x4000;
const RDWR: u64 = 2;

fn rest_in(output: &'static str, section: &str, prefix: &str) -> &'static str {
    let mut lines = output.lines().skip_while(|l| !l.starts_with(&format!("== {section}"))).skip(1);
    let line = lines
        .by_ref()
        .take_while(|l| !l.starts_with("=="))
        .find(|l| l.starts_with(prefix))
        .unwrap_or_else(|| panic!("no `{prefix}` in `{section}`"));
    &line[prefix.len()..]
}

fn lock1179_one(section: &str, label: &str) -> &'static str {
    let prefix = format!("  {label}: ");
    let lines = LOCK1179.lines().skip_while(|l| !l.starts_with(&format!("== {section}"))).skip(1);
    let found: Vec<_> = lines.take_while(|l| !l.starts_with("==")).filter_map(|l| l.strip_prefix(&prefix)).collect();
    assert!(!found.is_empty(), "no `{label}` in `{section}`");
    found[0]
}

fn lock1182(section: &str) -> String {
    let lines = LOCK1182.lines().skip_while(|l| *l != format!("== {section}")).skip(1);
    let found: String = lines.take_while(|l| !l.is_empty()).map(|l| format!("{l}\n")).collect();
    assert!(!found.is_empty(), "no `{section}`");
    found
}

fn lock1110_drive() -> crate::win32::crt::TestDir {
    let drive = crate::win32::crt::TestDir::drive("lock1110-crt");
    let dir = drive.join("Lock1110Dir");
    ::std::fs::create_dir_all(dir.join("other")).unwrap();
    for file in [dir.join("LockTargetFile1110.data"), dir.join("other").join("LockTargetFile1110.data")] {
        ::std::fs::write(file, [0u8; 4096]).unwrap();
    }
    let _ = DIR;
    drive
}

fn lock1179_drive() -> crate::win32::crt::TestDir {
    let drive = crate::win32::crt::TestDir::drive("lock1179-crt");
    let dir = drive.join("Lock1179Dir");
    ::std::fs::create_dir_all(&dir).unwrap();
    ::std::fs::write(dir.join("target.data"), [0u8; 4096]).unwrap();
    drive
}

fn lock1182_drive() -> (crate::win32::crt::TestDir, ::std::path::PathBuf) {
    let drive = crate::win32::crt::TestDir::drive("lock1182-crt");
    let dir = drive.join("Lock1182Dir");
    ::std::fs::create_dir_all(&dir).unwrap();
    ::std::fs::write(dir.join("target.data"), [0u8; 4096]).unwrap();
    (drive, dir)
}

struct Process {
    ctx: ApiContext,
    m: Sparse,
}

impl Process {
    fn new() -> Self {
        Self { ctx: ApiContext::default(), m: Sparse::new(4) }
    }

    fn call(&mut self, name: &str, strings: &[&str], rest: &[u32]) -> (u32, u32) {
        let mut args = Vec::new();
        for (i, text) in strings.iter().enumerate() {
            let at = 0x0001_0000 + 0x4000 * i as u32;
            self.m.write_bytes(at, &guest_string(name, text)).unwrap();
            args.push(at);
        }
        args.extend_from_slice(rest);
        self.ctx.shared.borrow_mut().last_error = 0;
        let name_ = ImportName::ByName(name.into());
        let value = SystemCalls::call(&self.ctx, &mut self.m, "KERNEL32.dll", &name_, &Args::narrow(&args), 0).unwrap_or_else(|| panic!("{name}")).value;
        (value, self.ctx.shared.borrow().last_error)
    }

    fn res(&mut self, name: &str, args: &[u32]) -> String {
        match self.call(name, &[], args) {
            (0, code) => format!("err {code}"),
            _ => "ok".to_string(),
        }
    }

    fn res_of(&mut self, name: &str, paths: &[&str]) -> String {
        match self.call(name, paths, &[]) {
            (0, code) => format!("err {code}"),
            _ => "ok".to_string(),
        }
    }

    fn open(&mut self, path: &str) -> u32 {
        let handle = self.call("CreateFileA", &[path], &[0xC000_0000, 7, 0, 3, 0, 0]).0;
        assert_ne!(handle, u32::MAX, "{path}");
        handle
    }

    fn try_lock(&mut self, path: &str) -> String {
        let handle = self.open(path);
        let got = match self.call("LockFile", &[], &[handle, 0, 0, 16, 0]) {
            (0, code) => format!("err {code}"),
            _ => {
                assert_eq!(self.call("UnlockFile", &[], &[handle, 0, 0, 16, 0]).0, 1);
                "ok".to_string()
            }
        };
        assert_eq!(self.call("CloseHandle", &[], &[handle]).0, 1);
        got
    }

    fn io(&mut self, name: &str, handle: u32, at: u32) -> String {
        let (buffer, count, overlapped) = (0x2000, 0x2800, 0x3000);
        self.m.write_bytes(buffer, b"WXYZ").unwrap();
        self.m.write_bytes(overlapped, &[0; 32]).unwrap();
        self.m.write_u32(overlapped + 8, at).unwrap();
        self.m.write_u32(count, 0xAAAA).unwrap();
        match self.call(name, &[], &[handle, buffer, 4, count, overlapped]) {
            (0, code) => {
                assert_eq!(self.m.read_u32(count), Some(0), "{name}");
                format!("err {code}")
            }
            _ => "ok".to_string(),
        }
    }

    fn try_io(&mut self, path: &str) -> String {
        let handle = self.open(path);
        let (read, write) = (self.io("ReadFile", handle, 4), self.io("WriteFile", handle, 4));
        let (read_beside, write_beside) = (self.io("ReadFile", handle, 100), self.io("WriteFile", handle, 100));
        assert_eq!(self.call("CloseHandle", &[], &[handle]).0, 1);
        format!("read {read}, write {write}, read-beside {read_beside}, write-beside {write_beside}")
    }

    fn ucrt(&mut self, name: &str, args: &[u64]) -> i64 {
        ucrt::call(&self.ctx, &mut self.m, name, args).unwrap_or_else(|| panic!("{name}")).wide.unwrap() as i64
    }

    fn errno(&mut self) -> (u32, u32) {
        let at = self.ucrt("_errno", &[]) as u32;
        (self.m.read_u32(at).unwrap(), self.m.read_u32(at + 4).unwrap())
    }

    fn clear_errno(&mut self) {
        let at = self.ucrt("_errno", &[]) as u32;
        self.m.write_bytes(at, &[0; 8]).unwrap();
    }

    fn crt_line(&mut self, r: i64) -> String {
        let (errno, doserrno) = if r < 0 { self.errno() } else { (0, 0) };
        format!("{r}, errno {errno}, _doserrno {doserrno}")
    }

    fn strings(&mut self, path: &str, mode: &str) {
        self.m.write_bytes(0x1_0000, &[path.as_bytes(), &[0]].concat()).unwrap();
        self.m.write_bytes(0x1_4000, &[mode.as_bytes(), &[0]].concat()).unwrap();
    }

    fn crt_open(&mut self, flags: u64) -> u64 {
        self.strings(FILE1179, "");
        let fd = self.ucrt("_open", &[0x1_0000, flags, 0]);
        assert!(fd >= 3, "{fd}");
        fd as u64
    }

    fn crt_fopen(&mut self, mode: &str) -> u64 {
        self.strings(FILE1179, mode);
        let file = self.ucrt("fopen", &[0x1_0000, 0x1_4000]);
        assert_ne!(file, 0);
        file as u64
    }

    fn crt_io(&mut self, name: &str, fd: u64, at: u64, bytes: &[u8]) -> String {
        self.m.write_bytes(BUFFER, bytes).unwrap();
        self.clear_errno();
        assert_eq!(self.ucrt("_lseek", &[fd, at, 0]), at as i64);
        let r = self.ucrt(name, &[fd, u64::from(BUFFER), bytes.len() as u64]);
        self.crt_line(r)
    }

    fn crt_stream(&mut self, name: &str, file: u64, at: Option<u64>) -> String {
        self.m.write_bytes(BUFFER, b"WXYZ").unwrap();
        self.clear_errno();
        if let Some(at) = at {
            assert_eq!(self.ucrt("fseek", &[file, at, 0]), 0);
        }
        let got = self.ucrt(name, &[u64::from(BUFFER), 1, 4, file]);
        let (errno, doserrno) = self.errno();
        let error = self.ucrt("ferror", &[file]);
        let told = self.ucrt("ftell", &[file]);
        format!("{got}, ferror {error}, errno {errno}, _doserrno {doserrno}, ftell {told}")
    }
}

#[test]
fn the_c_runtimes_rename_takes_the_locks_along() {
    let _drive = lock1110_drive();
    let (mut me, mut other) = (Process::new(), Process::new());
    let renamed = "C:\\Lock1110Dir\\crt-renamed.data";
    let holder = me.open(FILE);
    assert_eq!(me.res("LockFile", &[holder, 0, 0, 16, 0]), "ok");
    for (at, path) in [(0x1_0000, FILE), (0x1_4000, renamed)] {
        me.m.write_bytes(at, &[path.as_bytes(), &[0]].concat()).unwrap();
    }
    assert_eq!(ucrt::call(&me.ctx, &mut me.m, "rename", &[0x1_0000, 0x1_4000]).unwrap().wide, Some(0));
    for process in [&mut me, &mut other] {
        assert_eq!(process.try_lock(renamed), "err 33");
        assert_eq!(process.try_io(renamed), "read err 33, write err 33, read-beside ok, write-beside ok");
    }
    let new = me.call("CreateFileA", &[FILE], &[0x4000_0000, 7, 0, 1, 0, 0]).0;
    assert_ne!(new, u32::MAX);
    assert_eq!(me.res("CloseHandle", &[new]), "ok");
    assert_eq!(me.try_lock(FILE), "ok");
    assert_eq!(me.io("WriteFile", holder, 4), "ok");
    assert_eq!(me.res("UnlockFile", &[holder, 0, 0, 16, 0]), "ok");
    assert_eq!(other.try_lock(renamed), "ok");
    assert_eq!(me.res("CloseHandle", &[holder]), "ok");
}

#[test]
fn the_c_runtimes_reads_and_writes_meet_a_lock_as_on_windows() {
    let _drive = lock1179_drive();
    let mut me = Process::new();
    let section = "the C runtime";
    let holder = me.open(FILE1179);
    assert_eq!(me.res("LockFile", &[holder, 0, 0, 16, 0]), "ok");
    assert_eq!(me.res("LockFile", &[holder, 1000, 0, 16, 0]), "ok");

    let fd = me.crt_open(RDWR | BINARY);
    for (label, name, at, bytes) in [
        ("_read 4 at 4", "_read", 4, &b"...."[..]),
        ("_write 4 at 4", "_write", 4, b"WXYZ"),
        ("_read 0 at 4", "_read", 4, b""),
        ("_write 0 at 4", "_write", 4, b""),
        ("_read 4 at 100", "_read", 100, b"...."),
        ("_write 4 at 100", "_write", 100, b"WXYZ"),
        ("_read 8 at 12 (bytes 12-19, partly locked)", "_read", 12, b"........"),
    ] {
        assert_eq!(me.crt_io(name, fd, at, bytes), lock1179_one(section, label), "{label}");
        if at == 4 && !bytes.is_empty() {
            assert_eq!(me.ucrt("_lseek", &[fd, 0, 1]).to_string(), lock1179_one(section, "position after"), "{label}");
            assert_eq!(me.ctx.shared.borrow().last_error, ERROR_LOCK_VIOLATION, "{label}");
        }
    }
    assert_eq!(me.ucrt("_close", &[fd]), 0);
    let fd = me.crt_open(RDWR | TEXT);
    assert_eq!(me.crt_io("_read", fd, 4, b"...."), lock1179_one(section, "text mode: _read 4 at 4"));
    assert_eq!(me.crt_io("_write", fd, 4, b"WX\nZ"), lock1179_one(section, "text mode: _write 4 at 4"));
    assert_eq!(me.ucrt("_close", &[fd]), 0);

    let file = me.crt_fopen("r+b");
    assert_eq!(me.crt_stream("fread", file, Some(4)), lock1179_one(section, "fread 4 at 4"));
    me.ucrt("clearerr", &[file]);
    assert_eq!(me.crt_stream("fread", file, Some(100)), lock1179_one(section, "fread 4 at 100"));
    me.ucrt("clearerr", &[file]);
    assert_eq!(me.crt_stream("fread", file, Some(900)), lock1179_one(section, "fread 4 at 900 (its buffer would reach the lock at 1000)"));
    me.ucrt("clearerr", &[file]);
    let fwrite = me.crt_stream("fwrite", file, Some(4));
    let windows = lock1179_one(section, "fwrite 4 at 4");
    assert!(fwrite.starts_with(windows), "{fwrite} / {windows}");
    let flushed = me.ucrt("fflush", &[file]);
    let ((errno, doserrno), error, told) = (me.errno(), me.ucrt("ferror", &[file]), me.ucrt("ftell", &[file]));
    assert_eq!(format!("{flushed}, ferror {error}, errno {errno}, _doserrno {doserrno}, ftell {told}"), lock1179_one(section, "then fflush"));
    me.ucrt("clearerr", &[file]);
    let fwrite = me.crt_stream("fwrite", file, Some(200));
    let (flushed, error) = (me.ucrt("fflush", &[file]), me.ucrt("ferror", &[file]));
    let written = fwrite.split(',').next().unwrap();
    assert_eq!(format!("{written}, fflush {flushed}, ferror {error}"), lock1179_one(section, "fwrite 4 at 200"));
    me.ucrt("clearerr", &[file]);
    assert_eq!(me.ucrt("setvbuf", &[file, 0, 4, 0]), 0);
    assert_eq!(me.crt_stream("fwrite", file, Some(4)), lock1179_one(section, "unbuffered: fwrite 4 at 4"));
    me.ucrt("clearerr", &[file]);
    assert_eq!(me.crt_stream("fread", file, Some(4)), lock1179_one(section, "unbuffered: fread 4 at 4"));
    me.clear_errno();
    let closed = me.ucrt("fclose", &[file]);
    assert_eq!(format!("{closed}, errno {}", me.errno().0), lock1179_one(section, "fclose"));
    let file = me.crt_fopen("r+b");
    me.crt_stream("fwrite", file, Some(4));
    me.clear_errno();
    let closed = me.ucrt("fclose", &[file]);
    let (errno, doserrno) = me.errno();
    assert_eq!(
        format!("{closed}, errno {errno}, _doserrno {doserrno}"),
        rest_in(LOCK1179, section, "fclose with a buffered write at 4 not flushed: ")
    );
    assert_eq!(me.res("CloseHandle", &[holder]), "ok");
}

#[test]
fn crt_append_writes_meet_a_lock_at_the_end_of_the_file_as_on_windows() {
    let _drive = lock1179_drive();
    let mut me = Process::new();
    let section = "append-only writes";
    let holder = me.open(FILE1179);
    assert_eq!(me.res("LockFile", &[holder, 0, 0, 16, 0]), "ok");
    assert_eq!(me.res("LockFile", &[holder, 4096, 0, 16, 0]), "ok");
    me.m.write_bytes(BUFFER, &[b'W'; 8]).unwrap();

    let fd = me.crt_open(1 | 8 | BINARY);
    me.clear_errno();
    let r = me.ucrt("_write", &[fd, u64::from(BUFFER), 4]);
    assert_eq!(me.crt_line(r), lock1179_one(section, "_O_APPEND _write 4"));
    assert_eq!(me.call("GetFileSize", &[], &[holder, 0]).0.to_string(), rest_in(LOCK1179, section, "  size "));
    assert_eq!(me.ucrt("_close", &[fd]), 0);

    let file = me.crt_fopen("ab");
    assert_eq!(me.ucrt("fwrite", &[u64::from(BUFFER), 1, 4, file]), 4);
    me.clear_errno();
    let flushed = me.ucrt("fflush", &[file]);
    let ((errno, doserrno), error, size) = (me.errno(), me.ucrt("ferror", &[file]), me.call("GetFileSize", &[], &[holder, 0]).0);
    assert_eq!(
        format!("4, fflush {flushed}, ferror {error}, errno {errno}, _doserrno {doserrno}, size {size}"),
        lock1179_one(section, "fopen ab: fwrite 4")
    );
    me.ucrt("clearerr", &[file]);
    me.ucrt("fclose", &[file]);
    assert_eq!(me.res("CloseHandle", &[holder]), "ok");
}

#[test]
fn the_c_runtimes_rename_of_a_file_open_without_share_delete_fails_as_on_windows() {
    use ::std::fmt::Write;
    let (_drive, dir) = lock1182_drive();
    let mut me = Process::new();
    let line = |me: &mut Process, what: &str| {
        let mut line = format!("{what}: ");
        for (name, from, to) in [("rename", 0x1_0000, 0x1_4000), ("_wrename", 0x1_8000, 0x1_C000)] {
            for (at, path) in [(0x1_0000, FILE1182), (0x1_4000, MOVED1182)] {
                me.m.write_bytes(at, &[path.as_bytes(), &[0]].concat()).unwrap();
                let wide: Vec<u8> = path.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect();
                me.m.write_bytes(at + 0x8000, &wide).unwrap();
            }
            me.clear_errno();
            let r = me.ucrt(name, &[from, to]);
            write!(line, "{}{name} {}", if name == "rename" { "" } else { "; " }, me.crt_line(r)).unwrap();
            if r == 0 {
                write!(line, ", back {}", me.ucrt(name, &[to, from])).unwrap();
            }
        }
        let moved = me.res_of("MoveFileA", &[FILE1182, MOVED1182]);
        write!(line, "; MoveFile {moved}").unwrap();
        if moved == "ok" {
            write!(line, ", back {}", me.res_of("MoveFileA", &[MOVED1182, FILE1182])).unwrap();
        }
        line + "\n"
    };
    let holders = [
        ("read, sharing read and write (not delete)", 0x8000_0000, 3),
        ("read and write, sharing nothing", 0xC000_0000, 0),
        ("read, sharing everything", 0x8000_0000, 7),
        ("attributes only, sharing nothing", 0, 0),
        ("delete, sharing read and write", 0x0001_0000, 3),
    ];
    let mut out = line(&mut me, "not open");
    for (what, access, share) in holders {
        let holder = me.call("CreateFileA", &[FILE1182], &[access, share, 0, 3, 0, 0]).0;
        assert_ne!(holder, u32::MAX, "{what}");
        writeln!(out, "holder ({what}): open ok").unwrap();
        out += &line(&mut me, what);
        assert_eq!(me.res("CloseHandle", &[holder]), "ok");
    }
    ::std::fs::write(dir.join("moved.data"), [0u8; 4096]).unwrap();
    out += &line(&mut me, "the new name is there");
    let holder = me.call("CreateFileA", &[MOVED1182], &[0x8000_0000, 3, 0, 3, 0, 0]).0;
    assert_ne!(holder, u32::MAX);
    writeln!(out, "holder of the new name (read, sharing read and write): open ok").unwrap();
    out += &line(&mut me, "the new name is there and open");
    assert_eq!(me.res("CloseHandle", &[holder]), "ok");
    let holder = me.call("CreateFileA", &[FILE1182], &[0x8000_0000, 3, 0, 3, 0, 0]).0;
    assert_ne!(holder, u32::MAX);
    writeln!(out, "holder of the file (read, sharing read and write): open ok").unwrap();
    out += &line(&mut me, "the new name is there and the file is open");
    assert_eq!(me.res("CloseHandle", &[holder]), "ok");
    assert_eq!(out, lock1182("the C runtime's rename while the file is open"));
}
