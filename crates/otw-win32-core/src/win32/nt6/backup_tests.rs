//! `backup` against what Windows answered `backup2926.c`
//! (`testdata/backup2926-windows.txt`): the probe's steps in their order, on
//! a 32-bit and a 64-bit process's files.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::win32::crt::TestDir;
use crate::win32::nt6::testing::{x64, x86, Sparse};

const WINDOWS: &str = include_str!("testdata/backup2926-windows.txt");

const PATH: u64 = 0x1_0000;
const CONTEXT: u64 = 0x2000;
const COUNT: u64 = 0x2100;
const LOW: u64 = 0x2200;
const HIGH: u64 = 0x2300;
const BUFFER: u64 = 0x4_0000;

const READ: u64 = 0x8000_0000;
const WRITE: u64 = 0x4000_0000;
const UNTOUCHED: u32 = 0x7777;

struct Probe {
    ctx: ApiContext,
    m: Sparse,
    lines: Vec<String>,
}

fn data(bytes: &[u8]) -> String {
    let more = if bytes.len() > 80 { "..." } else { "" };
    bytes.iter().take(80).map(|b| format!("{b:02x}")).collect::<String>() + more
}

fn stream(kind: u32, name: &str, text: &str) -> Vec<u8> {
    let name: Vec<u8> = name.encode_utf16().flat_map(u16::to_le_bytes).collect();
    let mut bytes = header(kind, 0, text.len() as u64);
    bytes[16..20].copy_from_slice(&(name.len() as u32).to_le_bytes());
    [bytes, name, text.as_bytes().to_vec()].concat()
}

impl Probe {
    fn call(&mut self, name: &str, args: &[u64]) -> u32 {
        self.ctx.shared.borrow_mut().last_error = 0xABCD;
        k32(&self.ctx, &mut self.m, name, args)
    }

    fn backup(&mut self, name: &str, args: &[u64]) -> u64 {
        self.ctx.shared.borrow_mut().last_error = 0xABCD;
        crate::win32::nt6::testing::call(&self.ctx, &mut self.m, name, args)
    }

    fn error(&self) -> u32 {
        self.ctx.shared.borrow().last_error
    }

    /// The file `name`, folders too, opened with `access`.
    fn open(&mut self, name: &str, access: u64, how: u64) -> u64 {
        let path = crate::win32::nt6::testing::wide(&format!("C:\\Backup\\{name}"));
        self.m.write_bytes(PATH as u32, &path).unwrap();
        let file = self.call("CreateFileW", &[PATH, access, 3, 0, how, 0x0200_0000, 0]);
        assert_ne!(file, u32::MAX, "{name}: {}", self.error());
        file.into()
    }

    fn close(&mut self, file: u64) {
        self.call("CloseHandle", &[file]);
    }

    fn to(&mut self, file: u64, at: u64) {
        self.call("SetFilePointer", &[file, at, 0, 0]);
    }

    fn position(&mut self, file: u64) -> i32 {
        self.call("SetFilePointer", &[file, 0, 0, 1]) as i32
    }

    fn context(&mut self) -> &'static str {
        if self.m.read_ptr(CONTEXT as u32).unwrap() == 0 { "0" } else { "some" }
    }

    fn forget(&mut self) {
        self.m.write_ptr(CONTEXT as u32, 0).unwrap();
    }

    fn say(&mut self, line: String) {
        self.lines.push(format!("fat32 {line}"));
    }

    fn read(&mut self, what: &str, file: u64, size: u64, abort: u64, security: u64) -> u32 {
        self.m.write_u32(COUNT as u32, UNTOUCHED).unwrap();
        let ret = self.backup("BackupRead", &[file, BUFFER, size, COUNT, abort, security, CONTEXT]);
        let (error, n) = (self.error(), self.m.read_u32(COUNT as u32).unwrap());
        let mut line = format!("{what}: ret {ret} err {error} n {n} ctx {} pos {}", self.context(), self.position(file));
        if ret != 0 && n != 0 && abort == 0 {
            line += &format!(" data {}", data(&self.m.read_bytes(BUFFER as u32, n as usize).unwrap()));
        }
        self.say(line);
        n
    }

    fn done(&mut self, file: u64) {
        self.read("abort", file, 0, 1, 0);
        self.forget();
    }

    fn seek(&mut self, what: &str, file: u64, by: u64) {
        let ret = self.backup("BackupSeek", &[file, by, 0, LOW, HIGH, CONTEXT]);
        let error = self.error();
        let (low, high) = (self.m.read_u32(LOW as u32).unwrap(), self.m.read_u32(HIGH as u32).unwrap());
        let context = self.context();
        self.say(format!("seek {what}: ret {ret} err {error} low {low} high {high} ctx {context}"));
    }

    fn walk(&mut self, what: &str, name: &str, security: u64) {
        let file = self.open(name, READ | 0x2_0000, 3);
        for i in 0..8 {
            let ret = self.backup("BackupRead", &[file, BUFFER, 20, COUNT, 0, security, CONTEXT]);
            let mut line = format!("walk {what} {i}: ret {ret} err {} n {}", self.error(), self.m.read_u32(COUNT as u32).unwrap());
            if self.m.read_u32(COUNT as u32).unwrap() < 20 {
                self.say(line);
                break;
            }
            let word = |m: &mut Sparse, at: u32| m.read_u32(BUFFER as u32 + at).unwrap();
            let (id, attributes, size, named) = (word(&mut self.m, 0), word(&mut self.m, 4), word(&mut self.m, 8), word(&mut self.m, 16));
            let ret = self.backup("BackupSeek", &[file, 0xFFFF_FFFF, 0x7FFF_FFFF, LOW, HIGH, CONTEXT]);
            let whole = self.m.read_u32(LOW as u32) == Some(size) && self.m.read_u32(HIGH as u32) == Some(0);
            assert!(whole && size != 0, "{what} {i}: skipped the stream's {size} bytes");
            let (size, moved) = if id == 3 { ("some".to_string(), "-") } else { (size.to_string(), "size") };
            line += &format!(" id {id} attr {attributes} size {size} name {named} skip ret {ret} err {} moved {moved}", self.error());
            self.say(line);
        }
        self.backup("BackupRead", &[file, 0, 0, 0, 1, 0, CONTEXT]);
        self.forget();
        self.close(file);
    }

    fn write(&mut self, what: &str, file: u64, bytes: &[u8], abort: u64) {
        self.m.write_bytes(BUFFER as u32, bytes).unwrap();
        self.m.write_u32(COUNT as u32, UNTOUCHED).unwrap();
        let ret = self.backup("BackupWrite", &[file, BUFFER, bytes.len() as u64, COUNT, abort, 0, CONTEXT]);
        let (error, n) = (self.error(), self.m.read_u32(COUNT as u32).unwrap());
        let line = format!("write {what}: ret {ret} err {error} n {n} ctx {} pos {}", self.context(), self.position(file));
        self.say(line);
        if abort != 0 {
            self.forget();
        }
    }

    fn holds(&mut self, what: &str, drive: &TestDir, name: &str) {
        let bytes = ::std::fs::read(drive.join("Backup").join(name)).unwrap();
        self.say(format!("{what} holds: {} [{}]", bytes.len(), String::from_utf8_lossy(&bytes)));
    }

    fn reads(&mut self) {
        let file = self.open("plain.txt", READ, 3);
        self.read("whole", file, 1000, 0, 0);
        self.read("whole again", file, 1000, 0, 0);
        self.read("whole thrice", file, 1000, 0, 0);
        self.read("abort kept", file, 0, 1, 0);
        self.read("after the abort", file, 1000, 0, 0);
        self.forget();
        self.done(file);
        self.close(file);

        let file = self.open("plain.txt", READ, 3);
        self.to(file, 6);
        self.read("moved first", file, 1000, 0, 0);
        self.done(file);
        for (what, size) in [("7", 7), ("13", 13), ("0", 0), ("4", 4), ("4 more", 4), ("4 last", 4), ("end", 4)] {
            self.read(&format!("pieces {what}"), file, size, 0, 0);
        }
        self.done(file);
        self.read("across 25", file, 25, 0, 0);
        self.read("across the rest", file, 25, 0, 0);
        self.done(file);
        self.close(file);

        for (what, name) in [("empty", "empty.txt"), ("folder", "folder")] {
            let file = self.open(name, READ, 3);
            self.read(what, file, 1000, 0, 0);
            self.done(file);
            self.close(file);
        }
        self.walk("plain", "plain.txt", 0);
        self.walk("plain security", "plain.txt", 1);
        self.walk("empty security", "empty.txt", 1);
        self.walk("folder", "folder", 0);
        self.walk("folder security", "folder", 1);

        let file = self.open("plain.txt", READ, 3);
        self.seek("without a read", file, 4);
        self.read("seek header", file, 20, 0, 0);
        self.seek("4", file, 4);
        self.read("seek 3 bytes", file, 3, 0, 0);
        self.seek("4 to the end", file, 4);
        self.seek("1 at the end", file, 1);
        self.read("seek end", file, 20, 0, 0);
        self.done(file);
        self.read("seek 7 of the header", file, 7, 0, 0);
        self.seek("in the header", file, 5);
        self.read("seek after it", file, 40, 0, 0);
        self.done(file);
        self.close(file);

        for (what, file) in [("no handle", u64::from(u32::MAX)), ("bad handle", 0x1234)] {
            let ret = self.backup("BackupRead", &[file, BUFFER, 100, COUNT, 0, 0, CONTEXT]);
            let line = format!("{what}: ret {ret} err {} n {} ctx {}", self.error(), self.m.read_u32(COUNT as u32).unwrap(), self.context());
            self.say(line);
        }
        let file = self.open("plain.txt", WRITE, 3);
        self.read("a handle without read", file, 100, 0, 0);
        self.done(file);
        self.close(file);
    }

    fn writes(&mut self, drive: &TestDir) {
        let file = self.open("w1.txt", READ | WRITE, 2);
        self.write("whole", file, &stream(1, "", "written"), 0);
        self.write("abort", file, &[], 1);
        self.close(file);
        self.holds("w1", drive, "w1.txt");
        let file = self.open("w1.txt", READ | WRITE, 3);
        self.write("a shorter one", file, &stream(1, "", "abc"), 0);
        self.write("abort", file, &[], 1);
        self.close(file);
        self.holds("w1 after the shorter one", drive, "w1.txt");

        let file = self.open("w2.txt", READ | WRITE, 2);
        let bytes = stream(1, "", "in pieces");
        self.write("pieces 7", file, &bytes[..7], 0);
        self.write("pieces 16", file, &bytes[7..23], 0);
        self.write("pieces rest", file, &bytes[23..], 0);
        self.write("a named stream", file, &stream(4, ":extra:$DATA", "stream"), 0);
        self.write("abort", file, &[], 1);
        self.close(file);
        self.holds("w2", drive, "w2.txt");

        let file = self.open("w3.txt", READ | WRITE, 2);
        self.write("an unknown stream", file, &stream(77, "", "unknown"), 0);
        self.write("abort", file, &[], 1);
        self.write("an empty stream and data", file, &[stream(6, "", ""), stream(1, "", "after")].concat(), 0);
        self.write("abort", file, &[], 1);
        self.close(file);
        self.holds("w3", drive, "w3.txt");

        let file = self.open("w1.txt", READ, 3);
        self.write("without write", file, &stream(1, "", "no"), 0);
        self.write("abort", file, &[], 1);
        self.close(file);
        self.write("bad handle", 0x1234, &stream(1, "", "no"), 0);
        self.forget();
        self.write("bad handle abort", 0x1234, &[], 1);
    }
}

/// The line without the last error of a call that succeeded: Windows leaves
/// what its own calls set there.
fn told(line: &str) -> String {
    match (line.find(": ret 1 err "), line.find(" n ").or_else(|| line.find(" low "))) {
        (Some(from), Some(to)) if from < to => format!("{}: ret 1{}", &line[..from], &line[to..]),
        _ => line.to_string(),
    }
}

#[test]
fn a_file_s_streams_are_read_sought_and_written_as_on_windows() {
    for (bits, (ctx, m)) in [("x64", x64()), ("x86", x86())] {
        let drive = TestDir::drive(&format!("backup2926-{bits}"));
        let folder = drive.join("Backup");
        ::std::fs::create_dir_all(folder.join("folder")).unwrap();
        ::std::fs::write(folder.join("plain.txt"), "hello 12345").unwrap();
        ::std::fs::write(folder.join("empty.txt"), "").unwrap();
        let mut probe = Probe { ctx, m, lines: Vec::new() };
        probe.reads();
        probe.writes(&drive);
        let windows: Vec<String> = WINDOWS.lines().filter(|line| !line.starts_with('#')).map(told).collect();
        let lines: Vec<String> = probe.lines.iter().map(|line| told(line)).collect();
        for (ours, windows) in lines.iter().zip(&windows) {
            assert_eq!(ours, windows, "{bits}");
        }
        assert_eq!(lines.len(), windows.len());
        // Every context ended is let go (the one a program forgot, whose
        // file was no file, is the only one left).
        assert_eq!(probe.ctx.shared.borrow().ext.get::<Backups>().open.len(), 1 + 1);
    }
}

/// A buffer, a count and a context above 4 GiB (gVim is 64-bit too): none
/// is cut to its low half.
#[test]
fn pointers_above_4_gib_are_taken_whole() {
    use crate::win32::nt6::testing::High;
    let drive = TestDir::drive("backup2926-high");
    ::std::fs::write(drive.join("a.txt"), "hello").unwrap();
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().x64 = true;
    let mut m = High::new();
    let base = 0x8_0000_0000u64;
    m.write_bytes_at(base, &crate::win32::nt6::testing::wide("C:\\a.txt")).unwrap();
    let file = k32(&ctx, &mut m, "CreateFileW", &[base, READ, 3, 0, 3, 0, 0]);
    assert_ne!(file, u32::MAX);
    let (buffer, count, context) = (base + 0x100, base + 0x200, base + 0x300);
    m.write_u64_at(context, 0).unwrap();
    assert_eq!(call(&ctx, &mut m, "BackupRead", &[file.into(), buffer, 22, count, 0, 0, context]), Some(1));
    assert_eq!(m.read_u32_at(count), Some(22));
    assert_eq!(m.read_bytes_at(buffer + 20, 2).unwrap(), b"he");
    assert_eq!(call(&ctx, &mut m, "BackupSeek", &[file.into(), 2, 0, count, count + 8, context]), Some(1));
    assert_eq!((m.read_u32_at(count), m.read_u32_at(count + 8)), (Some(2), Some(0)));
    assert_eq!(call(&ctx, &mut m, "BackupRead", &[file.into(), buffer, 22, count, 0, 0, context]), Some(1));
    assert_eq!((m.read_u32_at(count), m.read_bytes_at(buffer, 1).unwrap()), (Some(1), b"o".to_vec()));
}
