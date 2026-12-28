//! The measured testdata/shl2264-stream-windows.txt (#2264) replayed by a
//! 32-bit and a 64-bit program, when what is written reaches the file, and
//! the same with everything above 4 GiB.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::super::test_helpers::{call, k32, named, ole, out, programs, BUFFER, COUNT, OUT};
use super::*;
use crate::kernel::syscall::Args;
use crate::win32::crt::TestDir;
use crate::win32::nt6::testing::{read_wide, High, Sparse};
use crate::win32::nt6::typeinfo::read_ptr;

const MEASURED: &str = include_str!("testdata/shl2264-stream-windows.txt");
const FILE: &str = "C:\\f.bin";
const STAT: u64 = 0x400;
// (Above 64 KiB: KERNEL32's W functions take less for no pointer.)
const NAME: u64 = 0x2_0300;
const NAME_A: u64 = 0x2_0480;

/// A drive C: of a test's own, gone after it.
struct Drive(TestDir);

impl Drive {
    fn new(name: &str) -> Self {
        Self(TestDir::drive(name))
    }

    /// f.bin made anew, or not there.
    fn file(&self, bytes: Option<&[u8]>) {
        let path = self.0.join("f.bin");
        let _ = std::fs::remove_file(&path);
        if let Some(bytes) = bytes {
            std::fs::write(path, bytes).unwrap();
        }
    }

    fn bytes(&self) -> Option<Vec<u8>> {
        std::fs::read(self.0.join("f.bin")).ok()
    }

    /// Its size, -1 when it is not there.
    fn size(&self) -> i64 {
        self.bytes().map_or(-1, |bytes| bytes.len() as i64)
    }
}

/// A program, its memory and whether it is 64-bit.
struct Program {
    ctx: ApiContext,
    m: Sparse,
    x64: bool,
}

fn both() -> [Program; 2] {
    programs().map(|(ctx, m, x64)| Program { ctx, m, x64 })
}

impl Program {
    fn shlwapi(&mut self, name: &str, args: &[u64]) -> u32 {
        call(&self.ctx, &mut self.m, self.x64, "SHLWAPI.dll", name, args) as u32
    }

    fn kernel(&mut self, name: &str, args: &[u64]) -> u32 {
        k32(&self.ctx, &mut self.m, self.x64, name, args) as u32
    }

    /// A method of the stream, its 64-bit values by value as this program
    /// passes them.
    fn method(&mut self, name: &str, args: &[u64]) -> u32 {
        let split = match name {
            "Seek" | "SetSize" => 1..2,
            "CopyTo" => 2..3,
            "LockRegion" | "UnlockRegion" => 1..3,
            _ => 0..0,
        };
        let halves = |(index, &arg): (usize, &u64)| if split.contains(&index) && !self.x64 { vec![arg & 0xFFFF_FFFF, arg >> 32] } else { vec![arg] };
        let args: Vec<u64> = args.iter().enumerate().flat_map(halves).collect();
        ole(&self.ctx, &mut self.m, self.x64, &format!("Fst_{name}"), &args) as u32
    }

    fn plain(&mut self, path: &str, mode: u32) -> Result<u64, u32> {
        let file = named(&mut self.m, NAME, path);
        self.made("SHCreateStreamOnFileW", &[file, mode.into(), OUT])
    }

    fn ex(&mut self, mode: u32, attributes: u32, create: u32) -> Result<u64, u32> {
        let file = named(&mut self.m, NAME, FILE);
        self.made("SHCreateStreamOnFileEx", &[file, mode.into(), attributes.into(), create.into(), 0, OUT])
    }

    /// The stream a function made, NULL when it failed.
    fn made(&mut self, name: &str, args: &[u64]) -> Result<u64, u32> {
        self.m.write_ptr(OUT as u32, 0x55).unwrap();
        let hr = self.shlwapi(name, args);
        let stream = out(&mut self.m);
        assert_eq!(hr == 0, stream != 0, "{name}: {hr:x} {stream:x}");
        if hr == 0 { Ok(stream) } else { Err(hr) }
    }

    fn counted(&mut self, name: &str, stream: u64, bytes: &[u8]) -> (u32, u32) {
        self.m.write_bytes(BUFFER as u32, bytes).unwrap();
        self.m.write_u32(COUNT as u32, 99).unwrap();
        let hr = self.method(name, &[stream, BUFFER, bytes.len() as u64, COUNT]);
        (hr, self.m.read_u32(COUNT as u32).unwrap())
    }

    fn write(&mut self, stream: u64, bytes: &[u8]) {
        assert_eq!(self.counted("Write", stream, bytes), (S_OK, bytes.len() as u32));
    }

    fn read(&mut self, stream: u64, count: usize) -> Vec<u8> {
        let (_, read) = self.counted("Read", stream, &vec![0; count]);
        self.m.read_bytes(BUFFER as u32, read as usize).unwrap()
    }

    /// (Stat's type, size, mode, locks) and its times.
    fn stat(&mut self, stream: u64) -> ([u64; 4], [u64; 3]) {
        self.m.write_bytes(STAT as u32, &[0xEE; 80]).unwrap();
        assert_eq!(self.method("Stat", &[stream, STAT, 1]), S_OK);
        let base = STAT as u32 + if self.x64 { 8 } else { 4 };
        let after = if self.x64 { base + 8 } else { base + 4 };
        let mut long = |at: u32| u64::from_le_bytes(self.m.read_bytes(at, 8).unwrap().try_into().unwrap());
        let (size, times) = (long(after), [long(after + 8), long(after + 16), long(after + 24)]);
        let mut word = |at: u32| u64::from(self.m.read_u32(at).unwrap());
        assert_eq!(word(STAT as u32), 0, "STATFLAG_NONAME");
        ([word(base), size, word(after + 32), word(after + 36)], times)
    }

    /// What another open of f.bin is told now.
    fn others(&mut self) -> String {
        let answers = [(GENERIC_READ, 7), (GENERIC_WRITE, 7), (GENERIC_READ, 1), (GENERIC_READ | GENERIC_WRITE, 0)].map(|(access, share)| {
            let file = named(&mut self.m, NAME, FILE);
            let handle = self.kernel("CreateFileW", &[file, access, share, 0, OPEN_EXISTING, 0, 0]);
            if handle == u32::MAX {
                return self.ctx.shared.borrow().last_error.to_string();
            }
            assert_ne!(self.kernel("CloseHandle", &[handle.into()]), 0);
            "0".into()
        });
        answers.join(" ")
    }
}

fn hex(text: &str) -> u32 {
    u32::from_str_radix(text, 16).unwrap()
}

#[test]
fn every_measured_mode_opens_a_file_as_on_windows() {
    let drive = Drive::new("filestream-modes");
    let lines: Vec<_> = MEASURED.lines().filter(|line| line.starts_with("plain ") || line.starts_with("ex ")).collect();
    assert_eq!(lines.len(), 60);
    for p in &mut both() {
        for line in &lines {
            let (asked, expected) = line.split_once(" | ").unwrap();
            let asked: Vec<&str> = asked.split(' ').collect();
            let mode = hex(asked[1]);
            drive.file((asked[2] == "there").then_some(b"0123456789"));
            let ex = asked[0] == "ex";
            let made = if ex { p.ex(mode, hex(asked[3]), hex(asked[4])) } else { p.plain(FILE, mode) };
            let got = match made {
                Err(hr) => format!("{hr:X}"),
                Ok(stream) => {
                    let ([kind, size, told, locks], _) = p.stat(stream);
                    assert_eq!((kind, told, locks), (2, mode.into(), 0), "{line}");
                    let read = p.counted("Read", stream, &[0; 3]);
                    let write = p.counted("Write", stream, b"xy");
                    let others = p.others();
                    assert_eq!(p.method("Release", &[stream]), 0, "{line}");
                    let mut got = format!("{size} read {:X} {} write {:X} {} others {others} then {}", read.0, read.1, write.0, write.1, drive.size());
                    if ex {
                        let file = named(&mut p.m, NAME, FILE);
                        let attributes = p.kernel("GetFileAttributesW", &[file]);
                        got += &format!(" {attributes:X}");
                        // (A hidden file is not made anew without saying so.)
                        p.kernel("SetFileAttributesW", &[file, 0x80]);
                    }
                    got
                }
            };
            assert_eq!(got, *expected, "{} bits: {line}", if p.x64 { 64 } else { 32 });
        }
    }
}

#[test]
fn every_measured_call_of_a_stream_answers_as_on_windows() {
    let drive = Drive::new("filestream-calls");
    let lines: Vec<_> = MEASURED.lines().filter_map(|line| line.strip_prefix("on ")).collect();
    assert_eq!(lines.len(), 27);
    for p in &mut both() {
        drive.file(Some(b"0123456789"));
        let stream = p.plain(FILE, STGM_READWRITE).unwrap();
        for line in &lines {
            let (asked, expected) = line.split_once(" | ").unwrap();
            let (asked, gives) = asked.split_once(" gives ").map_or((asked, None), |(asked, gives)| (asked, Some(gives)));
            let mut words = asked.split(' ');
            let name = words.next().unwrap();
            let amount = words.next().map_or(0, |word| word.parse::<i64>().unwrap());
            p.m.write_bytes(COUNT as u32, &0x55u64.to_le_bytes()).unwrap();
            // (Without a place for the count where the line names none.)
            let told = if gives.is_some() { COUNT } else { 0 };
            p.m.write_bytes(BUFFER as u32, &[b'A'; 16]).unwrap();
            let hr = match name {
                "seek" => {
                    let from = match words.next().unwrap() {
                        "set" => 0,
                        "cur" => 1,
                        "end" => 2,
                        _ => 3,
                    };
                    p.method("Seek", &[stream, amount as u64, from, told])
                }
                "read" => p.method("Read", &[stream, BUFFER, amount as u64, told]),
                "write" => p.method("Write", &[stream, BUFFER, amount as u64, told]),
                "setsize" => p.method("SetSize", &[stream, amount as u64]),
                "commit" => p.method("Commit", &[stream, 0]),
                "revert" => p.method("Revert", &[stream]),
                "lock" => p.method("LockRegion", &[stream, 0, 4, 2]),
                "unlock" => p.method("UnlockRegion", &[stream, 0, 4, 2]),
                "clone" => {
                    let hr = p.method("Clone", &[stream, OUT]);
                    assert_eq!(out(&mut p.m), 0);
                    hr
                }
                "copyto" => {
                    // Into a file of its own.
                    let to = p.plain("C:\\to.bin", 0x1002).unwrap();
                    let hr = copy(p, stream, to, amount as u64, told);
                    assert_eq!(p.method("Release", &[to]), 0);
                    hr
                }
                _ => panic!("{line}"),
            };
            if let Some(gives) = gives {
                assert_eq!(p.m.read_u32(COUNT as u32).unwrap().to_string(), *gives, "{line}");
            }
            assert_eq!(p.method("Seek", &[stream, 0, 1, OUT]), S_OK);
            let at = p.m.read_u32(OUT as u32).unwrap();
            assert_eq!(format!("{hr:X} at {at} size {}", drive.size()), expected, "{line}");
        }
        assert_eq!(p.method("Release", &[stream]), 0);
    }
}

/// CopyTo of `count` bytes into `to`, one of OTW's on a file too, whose
/// Write the test's processor makes (the memory has none that would).
fn copy(p: &mut Program, from: u64, to: u64, count: u64, told: u64) -> u32 {
    struct Calling<'a>(&'a ApiContext, &'a mut Sparse, bool, u64);
    impl GuestMemory for Calling<'_> {
        fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
            self.1.read_bytes(va, len)
        }
        fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
            self.1.write_bytes(va, bytes)
        }
        fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
            self.1.write_u32(va, value)
        }
        fn ptr_size(&self) -> u32 {
            self.1.ptr_size()
        }
        fn call_guest_at(&mut self, _function: u64, args: &[u64]) -> Option<u64> {
            assert_eq!(args[0], self.3, "the other stream's Write");
            Some(ole(self.0, self.1, self.2, "Fst_Write", args))
        }
        fn call_guest_ex(&mut self, function: u32, args: &[u32], _ebp: Option<u32>, _ecx: Option<u32>) -> Option<u32> {
            let args: Vec<u64> = args.iter().map(|&arg| arg.into()).collect();
            self.call_guest_at(function.into(), &args).map(|value| value as u32)
        }
        fn call_guest_wide(&mut self, function: u32, args: &[u64]) -> Option<u64> {
            self.call_guest_at(function.into(), args)
        }
    }
    // (No process gave the methods addresses here: Write gets one.)
    let vtable = p.m.read_ptr(to as u32).unwrap() as u32;
    let slot = vtable + 4 * p.m.ptr_size();
    p.m.write_ptr(slot, 0x7000_0000).unwrap();
    let written = if told == 0 { 0 } else { told + 8 };
    let hr = method(&p.ctx, &mut Calling(&p.ctx, &mut p.m, p.x64, to), "Fst_CopyTo", &[from, to, count, 0, told, written]);
    if told != 0 {
        assert_eq!(p.m.read_bytes(told as u32, 8), p.m.read_bytes(written as u32, 8), "read and written");
    }
    hr
}

#[test]
fn copy_to_hands_on_what_is_left_and_nothing_to_nobody() {
    let drive = Drive::new("filestream-copy");
    for p in &mut both() {
        // (More than one part.)
        let bytes: Vec<u8> = (0..0x1_8001u32).map(|i| (i * 7) as u8).collect();
        drive.file(Some(&bytes));
        let from = p.plain(FILE, 0).unwrap();
        assert_eq!(p.method("CopyTo", &[from, 0, 100, 0, 0]), S_OK, "no stream");
        assert_eq!(p.read(from, 1), bytes[..1], "still at the start");
        let to = p.plain("C:\\to.bin", 0x1002).unwrap();
        assert_eq!(copy(p, from, to, u32::MAX.into(), COUNT), S_OK);
        assert_eq!(p.m.read_u32(COUNT as u32), Some(0x1_8000));
        assert_eq!(p.method("Release", &[to]), 0);
        assert_eq!(p.method("Release", &[from]), 0);
        assert_eq!(std::fs::read(drive.0.join("to.bin")).unwrap(), bytes[1..]);
    }
}

#[test]
fn a_stream_is_iunknown_isequentialstream_and_istream_only() {
    let drive = Drive::new("filestream-query");
    for p in &mut both() {
        drive.file(Some(b"0123456789"));
        let stream = p.plain(FILE, 0).unwrap();
        let mut query = |iid: &[u8; 16], out_at: u64| {
            p.m.write_bytes(BUFFER as u32, iid).unwrap();
            p.m.write_ptr(OUT as u32, 0x55).unwrap();
            (p.method("QueryInterface", &[stream, BUFFER, out_at]), out(&mut p.m))
        };
        for iid in [&IID_IUNKNOWN, &IID_ISEQUENTIALSTREAM, &IID_ISTREAM] {
            assert_eq!(query(iid, OUT), (S_OK, stream));
        }
        // IMarshal.
        let mut other = IID_IUNKNOWN;
        other[0] = 3;
        assert_eq!(query(&other, OUT), (E_NOINTERFACE, 0));
        assert_eq!(query(&IID_ISTREAM, 0), (E_POINTER, 0x55));
        assert_eq!(p.method("AddRef", &[stream]), 5);
        assert_eq!([(); 5].map(|()| p.method("Release", &[stream])), [4, 3, 2, 1, 0]);
        assert_eq!(p.method("Read", &[stream, BUFFER, 1, 0]), STG_E_INVALIDFUNCTION, "gone");
    }
}

/// Its name without the folder, and the file's times.
#[test]
fn stat_tells_the_files_name_and_times() {
    let drive = Drive::new("filestream-stat");
    std::fs::create_dir_all(drive.0.join("sub")).unwrap();
    for p in &mut both() {
        for path in [FILE, "C:\\sub\\f.bin", "C:/f.bin"] {
            let stream = p.plain(path, 0x1002).unwrap();
            assert_eq!(p.method("Stat", &[stream, STAT, 0]), S_OK);
            let name = p.m.read_ptr(STAT as u32).unwrap();
            assert_eq!(read_wide(&mut p.m, name as u32), "f.bin", "{path}");
            let (_, times) = p.stat(stream);
            assert!(times.iter().all(|&time| time > 0x01D0_0000_0000_0000), "{times:x?}");
            assert_eq!(p.method("Stat", &[stream, 0, 1]), STG_E_INVALIDPOINTER);
            assert_eq!(p.method("Release", &[stream]), 0);
        }
    }
}

/// `refused` of the probe: folders, no name, no pointers.
#[test]
fn what_is_no_file_makes_no_stream() {
    let drive = Drive::new("filestream-refused");
    std::fs::create_dir_all(drive.0.join("sub")).unwrap();
    for p in &mut both() {
        assert_eq!(p.plain("C:\\sub", 0), Err(0x8007_0005));
        assert_eq!(p.plain("C:\\sub", 2), Err(0x8007_0005));
        assert_eq!(p.plain("C:\\none\\f.bin", 0), Err(0x8007_0003));
        assert_eq!(p.plain("", 0), Err(0x8007_0003));
        assert_eq!(p.made("SHCreateStreamOnFileW", &[0, 0, OUT]), Err(E_INVALIDARG));
        assert_eq!(p.made("SHCreateStreamOnFileA", &[0, 0, OUT]), Err(0x8007_0003));
        let file = named(&mut p.m, NAME, FILE);
        assert_eq!(p.shlwapi("SHCreateStreamOnFileW", &[file, 0x1002, 0]), E_INVALIDARG);
        assert_eq!(p.shlwapi("SHCreateStreamOnFileEx", &[file, 0x1002, 0, 0, 0, 0]), E_INVALIDARG);
        assert_eq!(drive.size(), -1, "none made");
        p.m.write_ptr(OUT as u32, 0x55).unwrap();
        assert_eq!(p.shlwapi("SHCreateStreamOnFileEx", &[0, 0, 0, 0, 0, OUT]), E_INVALIDARG);
        assert_eq!(out(&mut p.m), 0x55, "Ex leaves the pointer");
    }
}

#[test]
fn the_a_function_takes_the_code_pages_name() {
    let drive = Drive::new("filestream-ansi");
    for p in &mut both() {
        let _ = std::fs::remove_file(drive.0.join("\u{E9}.bin"));
        p.m.write_bytes(NAME_A as u32, b"C:\\\xE9.bin\0").unwrap();
        let stream = p.made("SHCreateStreamOnFileA", &[NAME_A, 0x1001, OUT]).unwrap();
        p.write(stream, b"abc");
        assert_eq!(p.method("Release", &[stream]), 0);
        assert_eq!(std::fs::read(drive.0.join("\u{E9}.bin")).unwrap(), b"abc");
    }
}

/// STGM_TRANSACTED (`buffered 10002`): the file is as it was until Commit.
#[test]
fn a_transacted_stream_reaches_its_file_with_commit() {
    let drive = Drive::new("filestream-transacted");
    const MODE: u32 = STGM_READWRITE | STGM_TRANSACTED;
    for p in &mut both() {
        drive.file(None);
        let stream = p.ex(MODE, 0, 1).unwrap();
        p.write(stream, b"abcd");
        assert_eq!((p.stat(stream).0[1], drive.size()), (4, 0));
        assert_eq!(p.method("Seek", &[stream, 0, 0, 0]), S_OK);
        assert_eq!(p.read(stream, 4), b"abcd");
        assert_eq!(p.method("Commit", &[stream, 0]), S_OK);
        assert_eq!(drive.size(), 4);
        p.write(stream, b"ef");
        assert_eq!(p.method("Release", &[stream]), 0);
        assert_eq!(drive.bytes().unwrap(), b"abcd", "not committed");
        // On a file there, what is not written stays.
        let stream = p.ex(MODE, 0, 0).unwrap();
        assert_eq!(p.read(stream, 1), b"a");
        p.write(stream, b"XY");
        assert_eq!(p.read(stream, 8), b"d");
        assert_eq!(p.method("SetSize", &[stream, 3]), S_OK);
        assert_eq!(drive.bytes().unwrap(), b"abcd");
        assert_eq!(p.method("Commit", &[stream, 0]), S_OK);
        assert_eq!(p.method("Release", &[stream]), 0);
        assert_eq!(drive.bytes().unwrap(), b"aXY");
    }
}

/// ole32's own functions reach it as they reach every stream of OTW's.
#[test]
fn a_class_is_written_to_a_file_and_read_back() {
    let drive = Drive::new("filestream-class");
    for p in &mut both() {
        let stream = p.plain(FILE, 0x1002).unwrap();
        p.m.write_bytes(BUFFER as u32, &[5; 16]).unwrap();
        assert_eq!(ole(&p.ctx, &mut p.m, p.x64, "WriteClassStm", &[stream, BUFFER]), 0);
        assert_eq!(p.method("Seek", &[stream, 0, 0, 0]), S_OK);
        assert_eq!(ole(&p.ctx, &mut p.m, p.x64, "ReadClassStm", &[stream, BUFFER + 0x20]), 0);
        assert_eq!(p.m.read_bytes(BUFFER as u32 + 0x20, 16), Some(vec![5; 16]));
        assert_eq!(p.method("Release", &[stream]), 0);
        assert_eq!(drive.bytes(), Some(vec![5; 16]));
    }
}

/// SHBindToObject of a file as an IStream (`bind file IStream`).
#[test]
fn a_file_of_the_shells_is_bound_to_as_a_stream() {
    let drive = Drive::new("filestream-bind");
    drive.file(Some(b"0123456789"));
    for p in &mut both() {
        let shell = |p: &mut Program, name: &str, args: &[u64]| call(&p.ctx, &mut p.m, p.x64, "SHELL32.dll", name, args);
        let file = named(&mut p.m, NAME, FILE);
        let list = shell(p, "ILCreateFromPathW", &[file]);
        p.m.write_bytes(BUFFER as u32, &IID_ISTREAM).unwrap();
        assert_eq!(shell(p, "SHBindToObject", &[0, list, 0, BUFFER, OUT]) as u32, S_OK);
        let stream = out(&mut p.m);
        assert_eq!(p.read(stream, 4), b"0123");
        assert_eq!(p.method("Release", &[stream]), 0);
    }
}

/// Paths, buffers, counts and pointers above 4 GiB; an offset above it too.
#[test]
fn everything_may_be_above_4_gib() {
    use crate::win32::GuestMemoryAt;
    const H: u64 = 0x2_F000_0000;
    let drive = Drive::new("filestream-high");
    drive.file(Some(b"0123456789"));
    let (ctx, mut m) = (ApiContext::default(), High::new());
    ctx.shared.borrow_mut().x64 = true;
    let call = |m: &mut High, dll: &str, name: &str, args: &[u64]| {
        let outcome = crate::win32::x64::call(&ctx, m, dll, &ImportName::ByName(name.into()), &Args::new(args.to_vec(), true), 0);
        outcome.unwrap_or_else(|| panic!("{name}: not handled")).value
    };
    let [name, made, buffer, count] = [H + 0x100, H + 0x200, H + 0x300, H + 0x400];
    m.write_bytes_at(name, &crate::win32::nt6::testing::wide(FILE)).unwrap();
    m.write_bytes_at(name + 0x80, b"C:\\f.bin\0").unwrap();
    for (function, args) in [("SHCreateStreamOnFileW", vec![name, 2, made]), ("SHCreateStreamOnFileA", vec![name + 0x80, 2, made]), ("SHCreateStreamOnFileEx", vec![name, 2, 0, 0, 0, made])] {
        assert_eq!(call(&mut m, "SHLWAPI.dll", function, &args), 0, "{function}");
        let stream = read_ptr(&mut m, made);
        assert_eq!(call(&mut m, "ole32.dll", "Fst_Read", &[stream, buffer, 3, count]), 0);
        assert_eq!((m.read_bytes_at(buffer, 3), m.read_u32_at(count)), (Some(b"012".to_vec()), Some(3)));
        assert_eq!(call(&mut m, "ole32.dll", "Fst_Write", &[stream, buffer, 3, count]), 0);
        assert_eq!(call(&mut m, "ole32.dll", "Fst_Seek", &[stream, 0x1_0000_0005, 0, count]), 0);
        assert_eq!(read_ptr(&mut m, count), 0x1_0000_0005);
        assert_eq!(call(&mut m, "ole32.dll", "Fst_Stat", &[stream, buffer, 1]), 0);
        assert_eq!(read_ptr(&mut m, buffer + 16), 10);
        assert_eq!(call(&mut m, "ole32.dll", "Fst_Release", &[stream]), 0);
    }
    assert_eq!(drive.bytes().unwrap(), b"0120126789");
    for at in [name, made, buffer, count] {
        assert!((0..0x40).all(|i| !m.low.memory.0.contains_key(&(at as u32 + i))), "{at:x}: nothing at the low half");
    }
}
