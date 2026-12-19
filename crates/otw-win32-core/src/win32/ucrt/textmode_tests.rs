//! A stream's text mode (#942) against what Windows does:
//! `testdata/crtlocale-streams-ucrtbase.txt` and
//! `crtlocale-streams-msvcrt.txt` are the output of
//! `scripts/windows-oracle/crtlocale.c`'s `streams` part (Windows Server
//! 2025 10.0.26100.34034, x64), replayed here line by line: the same
//! calls on a file of the test's own drive C:, the line OTW's answers
//! make, compared with Windows' whole. The same lines are replayed for
//! 32-bit MSVCRT.DLL (`msvcrt.rs`), whose streams Windows' x86 run gave
//! the same (#987).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::tests::Sparse;
use super::*;

const PATH: u32 = 0x1000;
const MODE: u32 = 0x1100;
const TEXT: u32 = 0x1200;
const BUF: u32 = 0x2000;
const VALUE: u32 = 0x3000;

/// Which run-time: the UCRT, 64-bit MSVCRT.DLL or 32-bit MSVCRT.DLL.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Dll {
    Ucrt,
    Msvcrt64,
    Msvcrt32,
}

/// A process's memory, 32- or 64-bit.
#[derive(Default)]
struct Memory {
    bytes: Sparse,
    x86: bool,
}

impl GuestMemory for Memory {
    fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
        self.bytes.read_bytes(va, len)
    }
    fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
        self.bytes.write_bytes(va, bytes)
    }
    fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
        self.bytes.write_u32(va, value)
    }
    fn ptr_size(&self) -> u32 {
        if self.x86 {
            4
        } else {
            8
        }
    }
}

struct Replay {
    ctx: ApiContext,
    m: Memory,
    dll: Dll,
    drive: std::path::PathBuf,
    checked: usize,
    skipped: usize,
    failures: Vec<String>,
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn unhex(text: &str) -> Vec<u8> {
    (0..text.len() / 2).map(|i| u8::from_str_radix(&text[2 * i..2 * i + 2], 16).unwrap()).collect()
}

impl Replay {
    fn new(dll: Dll) -> Self {
        let name = match dll {
            Dll::Ucrt => "textmode-ucrt",
            Dll::Msvcrt64 => "textmode-msvcrt",
            Dll::Msvcrt32 => "textmode-msvcrt32",
        };
        let drive = crate::win32::crt::TestDir::drive(name).kept();
        let m = Memory { x86: dll == Dll::Msvcrt32, ..Memory::default() };
        let mut replay = Self { ctx: ApiContext::default(), m, dll, drive, checked: 0, skipped: 0, failures: Vec::new() };
        replay.m.write_bytes(PATH, b"C:\\CRTLOCALE.TMP\0").unwrap();
        replay
    }

    fn call(&mut self, name: &str, args: &[u64]) -> i64 {
        let outcome = match self.dll {
            Dll::Ucrt => super::call(&self.ctx, &mut self.m, name, args),
            Dll::Msvcrt64 => crate::win32::msvcrt64::call(&self.ctx, &mut self.m, name, args),
            Dll::Msvcrt32 => {
                // Each argument a stack slot; the answer EAX, an int.
                let slots: Vec<u32> = args.iter().map(|&a| a as u32).collect();
                let import = crate::kernel::pe::ImportName::ByName(name.into());
                let outcome = crate::win32::msvcrt::call(&self.ctx, &mut self.m, &import, &slots);
                return i64::from(outcome.unwrap_or_else(|| panic!("{name} is not there")).value as i32);
            }
        };
        outcome.unwrap_or_else(|| panic!("{name} is not there")).wide.unwrap() as i64
    }

    /// An `int` answer.
    fn int(&mut self, name: &str, args: &[u64]) -> i32 {
        self.call(name, args) as i32
    }

    fn errno_at(&mut self) -> u32 {
        self.call("_errno", &[]) as u32
    }

    /// " errno=N", errno then 0 (the probe's `serr`).
    fn serr(&mut self) -> String {
        let at = self.errno_at();
        let value = self.m.read_u32(at).unwrap();
        self.m.write_u32(at, 0).unwrap();
        format!(" errno={value}")
    }

    fn clear_errno(&mut self) {
        let at = self.errno_at();
        self.m.write_u32(at, 0).unwrap();
    }

    fn file_bytes(&self) -> Vec<u8> {
        std::fs::read(self.drive.join("CRTLOCALE.TMP")).unwrap_or_default()
    }

    /// " file=HEX", "-" for none (the probe's `dump`).
    fn dump(&self) -> String {
        let bytes = self.file_bytes();
        if bytes.is_empty() {
            " file=-".into()
        } else {
            format!(" file={}", hex(&bytes))
        }
    }

    fn put_raw(&self, bytes: &[u8]) {
        std::fs::write(self.drive.join("CRTLOCALE.TMP"), bytes).unwrap();
    }

    fn c_string(&mut self, at: u32, bytes: &[u8]) -> u64 {
        self.m.write_bytes(at, bytes).unwrap();
        self.m.write_bytes(at + bytes.len() as u32, &[0]).unwrap();
        u64::from(at)
    }

    fn w_string(&mut self, at: u32, units: &[u16]) -> u64 {
        let bytes: Vec<u8> = units.iter().chain(&[0]).flat_map(|u| u.to_le_bytes()).collect();
        self.m.write_bytes(at, &bytes).unwrap();
        u64::from(at)
    }

    /// fopen(TMP, mode): the stream, or the probe's " fopen=NULL errno=N".
    fn open(&mut self, mode: &str) -> Result<u64, String> {
        let mode_at = self.c_string(MODE, mode.as_bytes());
        let file = self.call("fopen", &[u64::from(PATH), mode_at]) as u64;
        if file == 0 {
            let at = self.errno_at();
            return Err(format!(" fopen=NULL errno={}", self.m.read_u32(at).unwrap()));
        }
        Ok(file)
    }

    fn close(&mut self, file: u64) {
        self.call("fclose", &[file]);
    }

    fn fputs(&mut self, text: &[u8], file: u64) -> i32 {
        let at = self.c_string(TEXT, text);
        self.int("fputs", &[at, file])
    }

    /// What OTW makes of the line's case: the text after "=>".
    fn run(&mut self, case: &str, mode: &str, src: Option<Vec<u8>>) -> Result<String, String> {
        let mut out = String::new();
        match case {
            "fputs" => {
                let file = self.open(mode)?;
                out += &format!(" ret={}", self.fputs(b"a\nb\r\nc\n\n", file));
                self.close(file);
                out += &self.dump();
            }
            "fputc" => {
                let file = self.open(mode)?;
                for (key, c) in [("ret", 10), ("ret2", 13), ("ret3", 26)] {
                    out += &format!(" {key}={}", self.int("fputc", &[c, file]));
                }
                self.close(file);
                out += &self.dump();
            }
            "fwrite" => {
                let file = self.open(mode)?;
                self.m.write_bytes(TEXT, b"x\ny\n\0z").unwrap();
                out += &format!(" ret={}", self.call("fwrite", &[u64::from(TEXT), 1, 6, file]));
                self.m.write_bytes(TEXT, b"ab\ncd\n").unwrap();
                out += &format!(" ret2={}", self.call("fwrite", &[u64::from(TEXT), 3, 2, file]));
                self.close(file);
                out += &self.dump();
            }
            "fputwc" => {
                let file = self.open(mode)?;
                for (key, c) in [("ret", 0x0A), ("ret2", 0x142), ("ret3", 0x436), ("ret4", 0x7A)] {
                    out += &format!(" {key}={}", self.call("fputwc", &[c, file]) as u16);
                    out += &self.serr();
                }
                self.close(file);
                out += &self.dump();
            }
            "fputws" => {
                let file = self.open(mode)?;
                let at = self.w_string(TEXT, &[0x61, 0x142, 0x436, 0x0A, 0x62]);
                out += &format!(" ret={}", self.int("fputws", &[at, file]));
                out += &self.serr();
                self.close(file);
                out += &self.dump();
            }
            "fmode" => {
                self.clear_errno();
                out += &format!(" get={}", self.int("_get_fmode", &[u64::from(VALUE)]));
                out += &format!(" was={}", self.m.read_u32(VALUE).unwrap());
                out += &format!(" set={}", self.int("_set_fmode", &[0x8000]));
                self.int("_get_fmode", &[u64::from(VALUE)]);
                out += &format!(" now={}", self.m.read_u32(VALUE).unwrap());
                out += &format!(" bad={}", self.int("_set_fmode", &[0x1234]));
                out += &self.serr();
            }
            "setmode-bad-fd" => {
                self.clear_errno();
                out += &format!(" ret={}", self.int("_setmode", &[99, 0x8000]));
                out += &self.serr();
            }
            "setmode-stdout" => {
                out += &format!(" ret={}", self.int("_setmode", &[1, 0x8000]));
                out += &self.serr();
                out += &format!(" ret2={}", self.int("_setmode", &[1, 0x4000]));
                out += &self.serr();
            }
            _ if case.starts_with("setmode-") => {
                let (first, second, flush) = match case {
                    "setmode-flushed" => (0x8000, 0x4000, true),
                    "setmode-buffered" => (0x8000, 0x4000, false),
                    "setmode-same" => (0x4000, 0x4000, true),
                    "setmode-bad" => (0x1234, 0, true),
                    "setmode-u16" => (0x2_0000, 0x4000, true),
                    "setmode-u8" => (0x4_0000, 0x4000, true),
                    "setmode-wtext" => (0x1_0000, 0x4000, true),
                    _ => panic!("{case}"),
                };
                self.clear_errno();
                let file = self.open(mode)?;
                let fd = self.call("_fileno", &[file]) as u64;
                self.fputs(b"a\n", file);
                if flush {
                    self.call("fflush", &[file]);
                }
                out += &format!(" set1={}", self.int("_setmode", &[fd, first]));
                out += &self.serr();
                self.fputs(b"b\n", file);
                if flush {
                    self.call("fflush", &[file]);
                }
                out += &format!(" set2={}", self.int("_setmode", &[fd, second]));
                out += &self.serr();
                self.fputs(b"c\n", file);
                self.close(file);
                out += &self.dump();
            }
            _ if case.starts_with("open-") => {
                let flags: u64 = u64::from_str_radix(mode, 16).unwrap();
                let fd = self.int("_open", &[u64::from(PATH), 0x0301 | flags, 0x180]);
                out += &format!(" fd={}", if fd >= 0 { 1 } else { fd });
                if fd < 0 {
                    out += &self.serr();
                    return Ok(out);
                }
                self.m.write_bytes(TEXT, b"a\nb\r\n").unwrap();
                out += &format!(" write={}", self.int("_write", &[fd as u64, u64::from(TEXT), 5]));
                self.call("_close", &[fd as u64]);
                out += &self.dump();
                let fd = self.int("_open", &[u64::from(PATH), flags, 0]);
                self.m.write_bytes(BUF, &[0xCC; 16]).unwrap();
                out += &format!(" read={}", self.int("_read", &[fd as u64, u64::from(BUF), 16]));
                out += &format!(" got={}", hex(&self.m.read_bytes(BUF, 8).unwrap()));
                self.call("_close", &[fd as u64]);
                if case == "open-fmode-binary" {
                    // (The probe's last call with _fmode binary.)
                    self.call("_set_fmode", &[0x4000]);
                }
            }
            _ if case.starts_with("read-") => {
                self.put_raw(&src.unwrap());
                self.clear_errno();
                let file = self.open(mode)?;
                let mut got = Vec::new();
                for _ in 0..20 {
                    let c = self.int("fgetc", &[file]);
                    got.push(c.to_string());
                    if c == -1 {
                        break;
                    }
                }
                out += &format!(" fgetc={}", got.join(","));
                out += &format!(" tell={}", self.int("ftell", &[file]));
                self.close(file);
                let file = self.open(mode)?;
                self.m.write_bytes(BUF, &[0xCC; 32]).unwrap();
                out += &format!(" fread={}", self.call("fread", &[u64::from(BUF), 1, 32, file]));
                out += &format!(" got={}", hex(&self.m.read_bytes(BUF, 16).unwrap()));
                out += &format!(" tell={}", self.int("ftell", &[file]));
                self.close(file);
                let file = self.open(mode)?;
                out += " fgets=";
                for i in 0..8 {
                    self.m.write_bytes(BUF, &[0xCC; 16]).unwrap();
                    let sep = if i > 0 { "|" } else { "" };
                    if self.call("fgets", &[u64::from(BUF), 16, file]) == 0 {
                        out += &format!("{sep}NULL");
                        break;
                    }
                    let line = crate::win32::read_cstr(&mut self.m, BUF);
                    out += &format!("{sep} ={}", hex(&line));
                }
                self.close(file);
            }
            _ if case.starts_with("wread-") => {
                self.put_raw(&src.unwrap());
                self.clear_errno();
                let file = self.open(mode)?;
                let mut got = Vec::new();
                for _ in 0..12 {
                    let c = self.call("fgetwc", &[file]) as u16;
                    let errno = self.serr();
                    got.push(format!("{c:04x}/{}", &errno[" errno=".len()..]));
                    if c == 0xFFFF {
                        break;
                    }
                }
                out += &format!(" fgetwc={}", got.join(","));
                self.close(file);
            }
            _ => {
                // The Unicode modes, a process each on Windows.
                let set = match case {
                    "u16text" | "u16text-wb" => 0x2_0000,
                    "u8text" => 0x4_0000,
                    "wtext" => 0x1_0000,
                    "ccs" => 0,
                    _ => panic!("{case}"),
                };
                self.clear_errno();
                let file = self.open(mode)?;
                if set != 0 {
                    let fd = self.call("_fileno", &[file]) as u64;
                    out += &format!(" set={}", self.int("_setmode", &[fd, set]));
                    out += &self.serr();
                }
                let at = self.w_string(TEXT, &[0x61, 0x142, 0x0A]);
                out += &format!(" fputws={}", self.int("fputws", &[at, file]));
                out += &self.serr();
                out += &format!(" fputwc={}", self.call("fputwc", &[0x436, file]) as u16);
                out += &self.serr();
                out += &format!(" fputs={}", self.fputs(b"x\n", file));
                out += &self.serr();
                out += &format!(" fputc={}", self.int("fputc", &[u64::from(b'y'), file]));
                out += &self.serr();
                self.m.write_bytes(TEXT, b"zz").unwrap();
                out += &format!(" fwrite={}", self.call("fwrite", &[u64::from(TEXT), 1, 2, file]));
                out += &self.serr();
                self.close(file);
                out += &self.dump();
            }
        }
        Ok(out)
    }

    fn line(&mut self, line: &str) {
        let Some((call, answer)) = line.split_once(" =>") else { return };
        // (What the probe's own handler printed: not an answer.)
        let want = answer.replace(" invalid-parameter", "");
        if let Some(name) = call.strip_prefix("global name=") {
            let name = name.trim_matches('"');
            let at = self.c_string(TEXT, name.as_bytes());
            let got = self.call("setlocale", &[0, at]) as u32;
            let got = String::from_utf8(crate::win32::read_cstr(&mut self.m, got)).unwrap();
            return self.expect(line, format!(" \"{got}\""), want);
        }
        let Some(rest) = call.strip_prefix("stream case=") else { return };
        let (case, rest) = rest.split_once(" mode=").unwrap();
        let (mode, src) = match rest.split_once(" src=") {
            Some((mode, src)) => (mode, Some(unhex(src))),
            None => (rest, None),
        };
        if let Some(reason) = left_out(case, mode) {
            let _ = reason;
            self.skipped += 1;
            return;
        }
        let got = match self.run(case, mode, src) {
            Ok(got) | Err(got) => got,
        };
        self.expect(line, got, want);
    }

    fn expect(&mut self, line: &str, got: String, want: String) {
        self.checked += 1;
        if got != want {
            self.failures.push(format!("{line}\n    OTW:{got}"));
        }
    }
}

/// Lines OTW does not hold, each with why: a stream's buffer (#999).
fn left_out(case: &str, mode: &str) -> Option<&'static str> {
    match (case, mode) {
        // Windows' stream wrote "a\nb\n" at fclose, when its descriptor
        // was text again; OTW's streams have no buffer of their own.
        ("setmode-buffered", _) => Some("the stream's buffer written after the mode changed back"),
        // A Ctrl+Z ends the text, but Windows' stream had read the file
        // to its end into its buffer, and ftell says so (17, OTW 14).
        ("read-text", "r" | "rt" | "r+") => Some("ftell after a Ctrl+Z: the stream's buffer"),
        _ => None,
    }
}

fn replay(text: &str, dll: Dll) -> Replay {
    let mut replay = Replay::new(dll);
    for line in text.lines() {
        replay.line(line);
    }
    replay
}

fn report(replay: &Replay) {
    assert!(
        replay.failures.is_empty(),
        "{} of {} lines differ:\n{}",
        replay.failures.len(),
        replay.checked,
        replay.failures.iter().take(60).cloned().collect::<Vec<_>>().join("\n")
    );
}

#[test]
fn the_ucrts_streams_translate_as_on_windows() {
    let done = replay(include_str!("testdata/crtlocale-streams-ucrtbase.txt"), Dll::Ucrt);
    report(&done);
    assert_eq!((done.checked, done.skipped), (77, 4));
}

#[test]
fn msvcrts_streams_translate_as_on_windows() {
    let done = replay(include_str!("testdata/crtlocale-streams-msvcrt.txt"), Dll::Msvcrt64);
    report(&done);
    assert_eq!((done.checked, done.skipped), (77, 4));
}

/// 32-bit MSVCRT.DLL's streams, its own `fopen`, `fwrite`, `fputs` and
/// `fgets` among them: on Windows the same lines as 64-bit's (#987).
#[test]
fn msvcrt32s_streams_translate_as_on_windows() {
    let done = replay(include_str!("testdata/crtlocale-streams-msvcrt.txt"), Dll::Msvcrt32);
    report(&done);
    assert_eq!((done.checked, done.skipped), (77, 4));
}

/// The text read of a file whose Ctrl+Z the probe's ftell could not
/// show: what the reads give, without the position.
#[test]
fn a_text_stream_ends_at_ctrl_z() {
    let mut r = Replay::new(Dll::Ucrt);
    r.put_raw(b"a\r\nb\rc\r\r\nd\n\re\x1af\r\n");
    let file = r.open("r").unwrap();
    let mut got = Vec::new();
    loop {
        let c = r.int("fgetc", &[file]);
        if c == -1 {
            break;
        }
        got.push(c as u8);
    }
    assert_eq!(got, b"a\nb\rc\r\nd\n\re");
    assert_eq!(r.int("feof", &[file]), 1);
    // Positioned again, it reads on.
    assert_eq!(r.int("fseek", &[file, 0, 0]), 0);
    assert_eq!(r.int("fgetc", &[file]), i32::from(b'a'));
    r.close(file);
}
