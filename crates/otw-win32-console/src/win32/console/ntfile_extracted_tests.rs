//! `every_kind_of_file_answers_each_class_as_on_windows` moved from
//! `otw-win32-core/src/win32/ntfile/query_tests.rs` (#1599, #2821), testing
//! `NtQueryInformationFile`, `NtQueryVolumeInformationFile` and
//! `NtFlushBuffersFile` across files, directories, pipes, `CONIN$`,
//! `CONOUT$` and `NUL`.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::kernel::pe::ImportName;
use crate::kernel::syscall::{Args, SystemCalls};
use crate::win32::console;
use otw_win32_core::win32::{ApiContext, GuestMemory};

const WINDOWS64: &str = include_str!("../../../../otw-win32-core/src/win32/testdata/ntfile1599-windows.txt");
const WINDOWS32: &str = include_str!("../../../../otw-win32-core/src/win32/testdata/ntfile1599-x86-windows.txt");

fn hex(value: u64) -> String {
    if value == 0 { "0".into() } else { format!("{value:#x}") }
}

const NAME: u32 = 0x1_0000;
const IO: u32 = 0x2800;
const SCRATCH: u32 = 0x2900;
const BUFFER: u32 = 0x8000;
const FOLDER: &str = "C:\\Users\\runneradmin\\AppData\\Local\\Temp\\ntf1599";

struct Guarded(otw_win32_core::win32::nt6::testing::Sparse);

impl GuestMemory for Guarded {
    fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
        (va >= 0x1000).then_some(())?;
        self.0.read_bytes(va, len)
    }
    fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
        (va >= 0x1000).then_some(())?;
        self.0.write_bytes(va, bytes)
    }
    fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
        self.write_bytes(va, &value.to_le_bytes())
    }
    fn ptr_size(&self) -> u32 {
        self.0.ptr_size()
    }
}

struct Me {
    ctx: ApiContext,
    m: Guarded,
    _drive: otw_win32_core::win32::crt::TestDir,
    wide: bool,
    lines: Vec<String>,
    closing: Vec<u64>,
}

impl Drop for Me {
    fn drop(&mut self) {
        for handle in std::mem::take(&mut self.closing) {
            self.call("CloseHandle", &[handle]);
        }
    }
}

impl Me {
    fn new(name: &str, wide: bool) -> Self {
        let drive = otw_win32_core::win32::crt::TestDir::drive(&format!("{name}{}", if wide { "w" } else { "n" }));
        ::std::fs::create_dir_all(drive.join("Users/runneradmin/AppData/Local/Temp/ntf1599")).unwrap();
        let ctx = ApiContext::default();
        let pid = otw_win32_core::win32::kobj::with(|k| k.new_pid(0, false));
        ctx.shared.borrow_mut().pid = pid;
        console::with(|s| {
            let id = s.create("ntf1599");
            s.attach(pid, id);
        });
        let m = Guarded(otw_win32_core::win32::nt6::testing::Sparse::new(if wide { 8 } else { 4 }));
        Self { ctx, m, _drive: drive, wide, lines: Vec::new(), closing: Vec::new() }
    }

    fn ptr(&self) -> u32 {
        if self.wide { 8 } else { 4 }
    }

    fn call(&mut self, name: &str, args: &[u64]) -> u64 {
        let args = if self.wide { Args::new(args.to_vec(), true) } else { Args::narrow(&args.iter().map(|&a| a as u32).collect::<Vec<_>>()) };
        let name_ = ImportName::ByName(name.into());
        let outcome = SystemCalls::call(&self.ctx, &mut self.m, "KERNEL32.dll", &name_, &args, 0).unwrap_or_else(|| panic!("{name}"));
        if self.wide { outcome.wide.unwrap_or(outcome.value as u64) } else { u64::from(outcome.value) }
    }

    fn nt(&mut self, name: &str, args: &[u64]) -> u32 {
        otw_win32_core::win32::nt::call(&self.ctx, &mut self.m, name, args).unwrap_or_else(|| panic!("{name}")).wide.unwrap() as u32
    }

    fn text(&mut self, text: &str) -> u64 {
        let bytes: Vec<u8> = text.encode_utf16().chain([0]).flat_map(|u| u.to_le_bytes()).collect();
        self.m.write_bytes(NAME, &bytes).unwrap();
        u64::from(NAME)
    }

    fn open(&mut self, path: &str, access: u32, share: u32, disposition: u32, flags: u32) -> u64 {
        let at = self.text(path);
        let handle = self.call("CreateFileW", &[at, u64::from(access), u64::from(share), 0, u64::from(disposition), u64::from(flags), 0]);
        assert_ne!(handle as u32, u32::MAX, "{path}");
        handle
    }

    fn file(&mut self, name: &str, access: u32, share: u32, disposition: u32, flags: u32) -> u64 {
        self.open(&format!("{FOLDER}\\{name}"), access, share, disposition, flags)
    }

    fn write(&mut self, handle: u64, bytes: &[u8]) {
        self.m.write_bytes(SCRATCH + 0x100, bytes).unwrap();
        self.call("WriteFile", &[handle, u64::from(SCRATCH + 0x100), bytes.len() as u64, u64::from(SCRATCH), 0]);
    }

    fn io_reset(&mut self) {
        let ptr = self.ptr();
        self.m.write_ptr(IO, 0x1111).unwrap();
        self.m.write_ptr(IO + ptr, 0x2222).unwrap();
    }

    fn io(&mut self) -> (u64, u64) {
        let ptr = self.ptr();
        let status = self.m.read_ptr(IO).unwrap();
        (status & 0xFFFF_FFFF, self.m.read_ptr(IO + ptr).unwrap())
    }

    fn query(&mut self, obj: &str, handle: u64, class: u32, length: u32) {
        self.m.write_bytes(BUFFER, &[0xCC; 4096]).unwrap();
        self.io_reset();
        let status = self.nt("NtQueryInformationFile", &[handle, u64::from(IO), u64::from(BUFFER), u64::from(length), u64::from(class)]);
        let (io, info) = self.io();
        let mut line = format!("q {obj} {class} {length}: status {} io {} info {}", hex(status.into()), hex(io), hex(info));
        if status < 0x8000_0000 || status == 0x8000_0005 {
            line += &self.decode(class, (info as u32).min(length));
        }
        self.lines.push(line);
    }

    fn volume(&mut self, obj: &str, handle: u64, class: u32, length: u32) {
        self.m.write_bytes(BUFFER, &[0xCC; 4096]).unwrap();
        self.io_reset();
        let status = self.nt("NtQueryVolumeInformationFile", &[handle, u64::from(IO), u64::from(BUFFER), u64::from(length), u64::from(class)]);
        let (io, info) = self.io();
        let mut line = format!("v {obj} {class} {length}: status {} io {} info {}", hex(status.into()), hex(io), hex(info));
        if status < 0x8000_0000 || status == 0x8000_0005 {
            line += &self.decode(1000 + class, (info as u32).min(length));
        }
        self.lines.push(line);
    }

    fn flush(&mut self, obj: &str, handle: u64) {
        self.io_reset();
        let status = self.nt("NtFlushBuffersFile", &[handle, u64::from(IO)]);
        let (io, info) = self.io();
        self.lines.push(format!("f {obj}: status {} io {} info {}", hex(status.into()), hex(io), hex(info)));
    }

    fn bytes(&mut self, at: u32, n: usize) -> Vec<u8> {
        self.m.read_bytes(BUFFER + at, n).unwrap()
    }

    fn u32_at(&mut self, at: u32) -> u32 {
        u32::from_le_bytes(self.bytes(at, 4).try_into().unwrap())
    }

    fn u64_at(&mut self, at: u32) -> u64 {
        u64::from_le_bytes(self.bytes(at, 8).try_into().unwrap())
    }

    fn set_or_0(&mut self, at: u32) -> &'static str {
        if self.u64_at(at) != 0 { "set" } else { "0" }
    }

    fn times(&mut self, at: u32) -> String {
        ["c", "a", "w", "h"].iter().enumerate().map(|(i, c)| if self.u64_at(at + i as u32 * 8) != 0 { *c } else { "-" }).collect()
    }

    fn name(&mut self, at: u32, bytes: u32) -> String {
        let raw = self.bytes(at, (bytes as usize / 2 * 2).min(2000));
        let units: Vec<u16> = raw.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
        let text = String::from_utf16_lossy(&units);
        let folder = &FOLDER[2..];
        let text = match text.get(..folder.len()) {
            Some(head) if head.eq_ignore_ascii_case(folder) => format!("<T>{}", &text[folder.len()..]),
            _ => text,
        };
        format!(" name \"{text}\"")
    }

    fn decode(&mut self, class: u32, have: u32) -> String {
        let mut out = String::new();
        let h = |n: u32| have >= n;
        match class {
            4 if h(40) => out = format!(" times {} attributes {}", self.times(0), hex(self.u32_at(32).into())),
            5 if h(22) => {
                let b = self.bytes(20, 2);
                out = format!(" alloc {} eof {} links {} delete {} dir {}", self.u64_at(0), self.u64_at(8), self.u32_at(16), b[0], b[1]);
            }
            6 if h(8) => out = format!(" index {}", self.set_or_0(0)),
            7 | 8 | 16 | 17 | 43 | 71 if h(4) => out = format!(" value {}", hex(self.u32_at(0).into())),
            9 | 48 if h(4) => {
                let length = self.u32_at(0);
                out = format!(" length {length}{}", self.name(4, length.min(have - 4)));
            }
            14 if h(8) => out = format!(" offset {}", self.u64_at(0)),
            18 => {
                if h(40) {
                    out += &format!(" attributes {}", hex(self.u32_at(32).into()));
                }
                if h(64) {
                    let b = self.bytes(60, 2);
                    out += &format!(" alloc {} eof {} links {} delete {} dir {}", self.u64_at(40), self.u64_at(48), self.u32_at(56), b[0], b[1]);
                }
                if h(72) {
                    out += &format!(" index {}", self.set_or_0(64));
                }
                if h(80) {
                    out += &format!(" ea {} access {}", hex(self.u32_at(72).into()), hex(self.u32_at(76).into()));
                }
                if h(88) {
                    out += &format!(" offset {}", self.u64_at(80));
                }
                if h(96) {
                    out += &format!(" mode {} align {}", hex(self.u32_at(88).into()), hex(self.u32_at(92).into()));
                }
                if h(100) {
                    let length = self.u32_at(96);
                    out += &format!(" length {length}{}", self.name(100, length.min(have - 100)));
                }
            }
            22 => {
                let mut at = 0;
                while at + 24 <= have {
                    let next = self.u32_at(at);
                    let length = self.u32_at(at + 4);
                    out += &format!(" [next {next} size {} alloc {}{}]", self.u64_at(at + 8), self.u64_at(at + 16), self.name(at + 24, length.min(have - at - 24)));
                    if next == 0 {
                        break;
                    }
                    at += next;
                }
            }
            23 if h(8) => out = format!(" read {} completion {}", self.u32_at(0), self.u32_at(4)),
            24 if h(40) => {
                let v: Vec<u32> = (0..10).map(|i| self.u32_at(i * 4)).collect();
                out = format!(
                    " type {} config {} max {} cur {} inq {} avail {} outq {} wquota {} state {} end {}",
                    v[0], v[1], v[2], v[3], v[4], v[5], v[6], v[7], v[8], v[9]
                );
            }
            34 if h(56) => out = format!(" times {} alloc {} eof {} attributes {}", self.times(0), self.u64_at(32), self.u64_at(40), hex(self.u32_at(48).into())),
            35 if h(8) => out = format!(" attributes {} tag {}", hex(self.u32_at(0).into()), hex(self.u32_at(4).into())),
            47 if h(4) => {
                let count = self.u32_at(0);
                let step = self.ptr();
                let pid = self.ctx.shared.borrow().pid;
                let mut mine = 0;
                let mut i = 0;
                while i < count && step + (i + 1) * step <= have {
                    if self.u32_at(step + i * step) == pid {
                        mine += 1;
                    }
                    i += 1;
                }
                out = format!(" count {count} mine {mine}");
            }
            51 if h(1) => out = format!(" remote {}", self.bytes(0, 1)[0]),
            54 if h(10) => {
                let b = self.bytes(8, 2);
                out = format!(" accessible {} total {} delete {} dir {}", self.u32_at(0), self.u32_at(4), b[0], b[1]);
            }
            59 if h(24) => {
                let id = if self.u64_at(8) | self.u64_at(16) != 0 { "set" } else { "0" };
                out = format!(" serial {} id {id}", self.set_or_0(0));
            }
            68 if h(72) => {
                out = format!(
                    " id {} times {} alloc {} eof {} attributes {} tag {} links {} access {}",
                    self.set_or_0(0),
                    self.times(8),
                    self.u64_at(40),
                    self.u64_at(48),
                    hex(self.u32_at(56).into()),
                    hex(self.u32_at(60).into()),
                    self.u32_at(64),
                    hex(self.u32_at(68).into())
                );
            }
            1001 if h(18) => {
                let serial = if self.u32_at(8) != 0 { "set" } else { "0" };
                out = format!(" time {} serial {serial} labellen {} objects {}", self.set_or_0(0), self.u32_at(12), self.bytes(16, 1)[0]);
            }
            1003 if h(24) => out = format!(" total {} avail {} sectors {} bytes {}", self.set_or_0(0), self.set_or_0(8), self.u32_at(16), self.u32_at(20)),
            1004 if h(8) => out = format!(" type {} characteristics {}", hex(self.u32_at(0).into()), hex(self.u32_at(4).into())),
            1005 if h(12) => {
                let length = self.u32_at(8);
                out = format!(" attributes {} maxname {} length {length}{}", hex(self.u32_at(0).into()), self.u32_at(4), self.name(12, length.min(have - 12)));
            }
            1007 if h(32) => {
                out = format!(" total {} caller {} actual {} sectors {} bytes {}", self.set_or_0(0), self.set_or_0(8), self.set_or_0(16), self.u32_at(24), self.u32_at(28))
            }
            1008 if h(64) => out = format!(" id {}", if self.u64_at(0) | self.u64_at(8) != 0 { "set" } else { "0" }),
            1011 if h(28) => {
                let v: Vec<u32> = (0..7).map(|i| self.u32_at(i * 4)).collect();
                out = format!(" logical {} atomic {} perf {} fsatomic {} flags {} sector {} partition {}", v[0], v[1], v[2], v[3], hex(v[4].into()), v[5], v[6]);
            }
            _ => {}
        }
        out
    }

    fn every(&mut self, obj: &str, handle: u64) {
        for class in [4, 5, 6, 7, 8, 9, 14, 16, 17, 18, 22, 23, 24, 34, 35, 43, 47, 48, 51, 54, 59, 68, 71] {
            self.query(obj, handle, class, 4096);
        }
        for class in 1..=11 {
            self.volume(obj, handle, class, 4096);
        }
        if !matches!(obj, "npcli" | "anonw") {
            self.flush(obj, handle);
        }
    }

    fn objects(&mut self) -> Vec<(&'static str, u64)> {
        let file = self.file("a.txt", 0xC000_0000, 7, 2, 0);
        self.write(file, b"0123456789");
        self.call("SetFilePointer", &[file, 0, 0, 0]);
        self.call("ReadFile", &[file, u64::from(SCRATCH + 0x100), 4, u64::from(SCRATCH), 0]);
        let dir = self.open(FOLDER, 0x8000_0000, 7, 3, 0x0200_0000);
        let pipe = self.text("\\\\.\\pipe\\ntf1599");
        let server = self.call("CreateNamedPipeW", &[pipe, 3, 6, 3, 4096, 2048, 0, 0]);
        let client = self.open("\\\\.\\pipe\\ntf1599", 0xC000_0000, 0, 3, 0);
        self.closing.extend([client, server]);
        self.write(client, b"hello");
        let ends = SCRATCH + 0x200;
        self.call("CreatePipe", &[u64::from(ends), u64::from(ends + 8), 0, 0]);
        let (read, write) = (self.m.read_ptr(ends).unwrap(), self.m.read_ptr(ends + 8).unwrap());
        self.write(write, b"abc");
        let conin = self.open("CONIN$", 0xC000_0000, 3, 3, 0);
        let conout = self.open("CONOUT$", 0xC000_0000, 3, 3, 0);
        let nul = self.open("NUL", 0xC000_0000, 3, 3, 0);
        vec![("file", file), ("dir", dir), ("npsrv", server), ("npcli", client), ("anonr", read), ("anonw", write), ("conin", conin), ("conout", conout), ("nul", nul)]
    }
}

fn normalized(line: &str) -> String {
    let pipe = ["npsrv", "npcli", "anonr", "anonw"].iter().any(|obj| line.starts_with(&format!("q {obj} ")));
    if pipe {
        return line.to_string();
    }
    let mut out = Vec::new();
    let mut words = line.split(' ').peekable();
    while let Some(word) = words.next() {
        out.push(word.to_string());
        if word == "alloc" && words.peek().is_some_and(|w| w.chars().all(|c| c.is_ascii_digit())) {
            words.next();
            out.push("_".into());
        }
    }
    out.join(" ")
}

fn compared(line: &str) -> bool {
    let disk_volume = ["v file ", "v dir "].iter().any(|start| line.starts_with(start))
        && !line.contains(" 2 4096:")
        && !line.contains(" 4 4096:")
        && !line.contains(" 9 4096:")
        && !line.contains(" 10 4096:");
    !disk_volume && !line.ends_with(": waits") && !line.starts_with("q nul 47 ")
}

#[test]
fn every_kind_of_file_answers_each_class_as_on_windows() {
    for wide in [true, false] {
        let mut me = Me::new("ntf1599every", wide);
        for (obj, handle) in me.objects() {
            me.every(obj, handle);
        }
        let windows = if wide { WINDOWS64 } else { WINDOWS32 };
        let mut wrong = Vec::new();
        for line in &me.lines {
            let key = &line[..line.find(':').map_or(line.len(), |at| at + 1)];
            let Some(expected) = windows.lines().find(|w| w.starts_with(key)) else {
                if line.starts_with("q nul 47 ") {
                    continue;
                }
                wrong.push(format!("no Windows line for {line}"));
                continue;
            };
            if compared(expected) && normalized(expected) != normalized(line) {
                wrong.push(format!("windows {expected}\n    otw {line}"));
            }
        }
        assert!(wrong.is_empty(), "{} bits:\n{}", if wide { 64 } else { 32 }, wrong.join("\n"));
    }
}
