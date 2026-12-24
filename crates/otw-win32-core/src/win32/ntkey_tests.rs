//! `scripts/windows-oracle/ntkey1955.c`'s calls made again in a 64-bit
//! and a 32-bit process, its lines printed as the probe prints them and
//! compared with what Windows printed (`testdata/ntkey1955-windows.txt`,
//! Server 2025 64-bit; its 32-bit lines and Server 2022's are the same
//! but for KeyHandleTagsInformation, 0x400 for a 32-bit process's handle,
//! and the user's SID in KeyNameInformation, whose lines are left out).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::kernel::pe::ImportName;
use crate::win32::nt6::testing::Sparse;

const WINDOWS: &str = include_str!("testdata/ntkey1955-windows.txt");

/// Where the probe's buffer, its ResultLength, the value names and the
/// Reg* calls' strings and out values go.
const BUF: u32 = 0x1_0000;
const RES: u32 = 0x2_0000;
const USTR: u32 = 0x2_0100;
const TEXT: u32 = 0x2_0200;
const DATA: u32 = 0x2_0400;
const OUT: u32 = 0x2_0800;
const SIZE: usize = 600;

struct Probe {
    ctx: ApiContext,
    m: Sparse,
    _drive: crate::win32::crt::TestDir,
    lines: Vec<String>,
}

impl Probe {
    fn new(wide: bool) -> Self {
        let drive = crate::win32::crt::TestDir::drive(&format!("ntkey1955{}", if wide { "w" } else { "n" }));
        ::std::fs::create_dir_all(drive.join("WINDOWS")).unwrap();
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().needs_nt = true;
        Self { ctx, m: Sparse::new(if wide { 8 } else { 4 }), _drive: drive, lines: Vec::new() }
    }

    fn advapi(&mut self, name: &str, args: &[u32]) -> u32 {
        crate::win32::dispatch_with_memory(&self.ctx, &mut self.m, "ADVAPI32.dll", &ImportName::ByName(name.into()), args, 0).unwrap().value
    }

    fn text(&mut self, at: u32, text: &str) -> u32 {
        let bytes: Vec<u8> = text.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect();
        self.m.write_bytes(at, &bytes).unwrap();
        at
    }

    fn create(&mut self, parent: u32, name: &str) -> u32 {
        let at = self.text(TEXT, name);
        assert_eq!(self.advapi("RegCreateKeyExW", &[parent, at, 0, 0, 0, 0xF003F, 0, OUT, 0]), 0, "{name}");
        self.m.read_u32(OUT).unwrap()
    }

    fn set(&mut self, key: u32, name: &str, kind: u32, data: &[u8]) {
        let at = self.text(TEXT, name);
        self.m.write_bytes(DATA, data).unwrap();
        assert_eq!(self.advapi("RegSetValueExW", &[key, at, 0, kind, DATA, data.len() as u32]), 0, "{name}");
    }

    fn nt(&mut self, name: &str, args: &[u64]) -> u32 {
        call(&self.ctx, &mut self.m, name, args).unwrap().wide.unwrap() as u32
    }

    /// The probe's UNICODE_STRING of `name`.
    fn ustr(&mut self, name: &str) -> u64 {
        let ptr = self.m.ptr_size();
        let units = name.encode_utf16().count() as u16 * 2;
        let at = self.text(USTR + 0x40, name);
        self.m.write_bytes(USTR, &[units.to_le_bytes(), units.to_le_bytes()].concat()).unwrap();
        self.m.write_bytes(USTR + ptr, &u64::from(at).to_le_bytes()[..ptr as usize]).unwrap();
        u64::from(USTR)
    }

    fn reset(&mut self) {
        self.m.write_bytes(BUF, &[0xCC; SIZE]).unwrap();
        self.m.write_u32(RES, 0xDEAD).unwrap();
    }

    /// The probe's `show`.
    fn show(&mut self, head: String, status: u32, length: u32, time: Option<usize>) {
        let res = self.m.read_u32(RES).unwrap();
        let n = (length as usize + 4).min(SIZE);
        let bytes = self.m.read_bytes(BUF, n).unwrap();
        let mut out = String::new();
        for (i, b) in bytes.iter().enumerate() {
            // (A time's byte may be 0xCC by chance: with an answer written,
            // success or STATUS_BUFFER_OVERFLOW, every byte of it inside
            // the buffer is the time's.)
            let written = (status == 0 || status == 0x8000_0005) && i < length as usize;
            if time.is_some_and(|t| (t..t + 8).contains(&i)) && (*b != 0xCC || written) {
                out.push('T');
            } else {
                out.push_str(&format!("{b:02X}"));
            }
            if i + 1 == length as usize {
                out.push('|');
            }
        }
        self.lines.push(format!("{head} -> st=0x{status:08X} res={res} out={out}"));
    }

    fn qv(&mut self, key: u32, name: &str, class: u32, length: u32) {
        self.reset();
        let u = self.ustr(name);
        let status = self.nt("NtQueryValueKey", &[u64::from(key), u, u64::from(class), u64::from(BUF), u64::from(length), u64::from(RES)]);
        self.show(format!("qv {class} '{name}' len={length}"), status, length, None);
    }

    fn ev(&mut self, key: u32, index: u32, class: u32, length: u32) {
        self.reset();
        let status = self.nt("NtEnumerateValueKey", &[u64::from(key), u64::from(index), u64::from(class), u64::from(BUF), u64::from(length), u64::from(RES)]);
        self.show(format!("ev {class} #{index} len={length}"), status, length, None);
    }

    fn qk(&mut self, key: u32, class: u32, length: u32) {
        self.reset();
        let status = self.nt("NtQueryKey", &[u64::from(key), u64::from(class), u64::from(BUF), u64::from(length), u64::from(RES)]);
        let time = (!(class == 3 || class >= 5)).then_some(0);
        self.show(format!("qk {class} len={length}"), status, length, time);
    }

    fn ek(&mut self, key: u32, index: u32, class: u32, length: u32) {
        self.reset();
        let status = self.nt("NtEnumerateKey", &[u64::from(key), u64::from(index), u64::from(class), u64::from(BUF), u64::from(length), u64::from(RES)]);
        let time = (class != 3).then_some(0);
        self.show(format!("ek {class} #{index} len={length}"), status, length, time);
    }

    /// The whole answer's size, then every buffer size to two past it.
    fn sizes_qv(&mut self, key: u32, name: &str, class: u32) {
        let u = self.ustr(name);
        self.nt("NtQueryValueKey", &[u64::from(key), u, u64::from(class), u64::from(BUF), SIZE as u64, u64::from(RES)]);
        let all = self.m.read_u32(RES).unwrap();
        for length in 0..=all + 2 {
            if length as usize >= SIZE - 8 {
                break;
            }
            self.qv(key, name, class, length);
        }
    }

    /// One of the probe's calls of its own line (`qv 2 'sz' WHAT`).
    fn odd(&mut self, what: &str, key: u64, buffer: u64, length: u64, result: u64) {
        self.m.write_u32(RES, 0xDEAD).unwrap();
        let u = self.ustr("sz");
        let status = self.nt("NtQueryValueKey", &[key, u, 2, buffer, length, result]);
        let line = if result == 0 {
            format!("qv 2 'sz' {what} -> st=0x{status:08X}")
        } else {
            format!("qv 2 'sz' {what} -> st=0x{status:08X} res={}", self.m.read_u32(RES).unwrap())
        };
        self.lines.push(line);
    }
}

/// The probe's run, its lines.
fn run(wide: bool) -> (Vec<String>, Probe, u32) {
    let mut p = Probe::new(wide);
    p.lines.push(format!("ptr={}", p.m.ptr_size()));
    let software = p.create(0x8000_0001, "Software");
    let key = p.create(software, "otw1955");
    p.create(key, "sub");
    p.create(key, "second");
    let sz: Vec<u8> = "abc\0".encode_utf16().flat_map(u16::to_le_bytes).collect();
    p.set(key, "sz", 1, &sz);
    p.set(key, "dw", 4, &0x1234_5678u32.to_le_bytes());
    p.set(key, "bin", 3, &[1, 2, 3, 4, 5]);
    let d: Vec<u8> = "d\0".encode_utf16().flat_map(u16::to_le_bytes).collect();
    p.set(key, "", 1, &d);
    p.set(key, "empty", 3, &[]);
    for class in 0..=4 {
        p.sizes_qv(key, "sz", class);
    }
    for class in 0..=4 {
        for (name, length) in [("dw", 100), ("bin", 100), ("bin", 13), ("", 100), ("empty", 100), ("DW", 100)] {
            p.qv(key, name, class, length);
        }
    }
    p.qv(key, "missing", 2, 100);
    p.qv(key, "missing", 2, 0);
    p.qv(key, "sz", 5, 100);
    p.qv(key, "sz", 9, 100);
    let (k, buf) = (u64::from(key), u64::from(BUF));
    p.odd("noresult", k, buf, 100, 0);
    p.odd("nobuffer", k, 0, 0, u64::from(RES));
    p.odd("nobuffer100", k, 0, 100, u64::from(RES));
    p.odd("badhandle", 0x1234, buf, 100, u64::from(RES));
    p.odd("hkcu", 0x8000_0001, buf, 100, u64::from(RES));
    for class in 0..=4 {
        for index in 0..=5 {
            p.ev(key, index, class, 100);
        }
        for length in [0, 13, 20] {
            p.ev(key, 0, class, length);
        }
    }
    for class in 0..=7 {
        let status = p.nt("NtQueryKey", &[k, u64::from(class), buf, SIZE as u64, u64::from(RES)]);
        if (status as i32) < 0 && status != 0x8000_0005 {
            p.qk(key, class, 100);
            continue;
        }
        let all = p.m.read_u32(RES).unwrap();
        for length in 0..=all + 2 {
            if length as usize >= SIZE - 8 {
                break;
            }
            p.qk(key, class, length);
        }
    }
    for class in 0..=3 {
        for index in 0..=2 {
            p.ek(key, index, class, 200);
        }
        p.ek(key, 0, class, 0);
        p.ek(key, 0, class, 17);
    }
    (std::mem::take(&mut p.lines), p, key)
}

fn compare(wide: bool) {
    let (lines, ..) = run(wide);
    // (KeyNameInformation's lines are the runner's user's: not kept.)
    let lines: Vec<&String> = lines.iter().filter(|l| !l.starts_with("qk 3 ")).collect();
    let windows: Vec<String> = WINDOWS
        .lines()
        .map(|line| match line {
            "ptr=8" if !wide => "ptr=4".to_string(),
            _ if !wide && line.starts_with("qk 7 ") => line.replacen("out=00000000", "out=00040000", 1),
            _ => line.to_string(),
        })
        .collect();
    for (at, (ours, theirs)) in lines.iter().zip(&windows).enumerate() {
        assert_eq!(*ours, theirs, "line {} ({}-bit)", at + 1, if wide { 64 } else { 32 });
    }
    assert_eq!(lines.len(), windows.len());
}

#[test]
fn key_calls_answer_as_on_windows_in_a_64_bit_process() {
    compare(true);
}

#[test]
fn key_calls_answer_as_on_windows_in_a_32_bit_process() {
    compare(false);
}

#[test]
fn key_name_information_is_the_keys_native_name() {
    for wide in [true, false] {
        let (_, mut p, key) = run(wide);
        let user = crate::win32::security::handles::effective(&p.ctx).hkcu()[1].clone();
        let name = format!("\\REGISTRY\\USER\\{user}\\Software\\otw1955");
        let units: Vec<u8> = name.encode_utf16().flat_map(u16::to_le_bytes).collect();
        let total = 4 + units.len() as u32;
        // Too small for its length; its length and part of the name
        // (cut at any byte); whole.
        p.qk(key, 3, 3);
        p.qk(key, 3, 5);
        p.qk(key, 3, total);
        let [small, part, whole] = [&p.lines[0], &p.lines[1], &p.lines[2]];
        assert!(small.starts_with(&format!("qk 3 len=3 -> st=0xC0000023 res={total} out=CCCCCC|")), "{small}");
        let length = format!("{:02X}000000", units.len());
        assert!(part.starts_with(&format!("qk 3 len=5 -> st=0x80000005 res={total} out={length}5C|")), "{part}");
        let hex: String = units.iter().map(|b| format!("{b:02X}")).collect();
        assert_eq!(*whole, format!("qk 3 len={total} -> st=0x00000000 res={total} out={length}{hex}|CCCCCCCC"));
    }
}
