//! Tests of NtQueryInformationFile, NtQueryVolumeInformationFile,
//! NtFlushBuffersFile and NtSetInformationFile (#1599): the probe's
//! calls (`scripts/windows-oracle/ntfile1599.c`) made again in a 32-bit
//! and a 64-bit process, their lines printed as the probe prints them and
//! compared with what Windows printed. What depends on the file system
//! (a disk file's allocation, NTFS's volume) is OTW's own: the disk
//! volume's classes are compared through [`super::volume::answer`] with
//! the runner's volume.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use crate::win32::GuestMemory;

/// The probe's output on Windows Server 2025 (runs in its notes), the
/// temporary folder as `<T>`: 64-bit and 32-bit.
const WINDOWS64: &str = include_str!("../testdata/ntfile1599-windows.txt");
const WINDOWS32: &str = include_str!("../testdata/ntfile1599-x86-windows.txt");

/// C's `%#lx`: 0 without a prefix.
pub(super) fn hex(value: u64) -> String {
    if value == 0 { "0".into() } else { format!("{value:#x}") }
}

const NAME: u32 = 0x1_0000;
const IO: u32 = 0x2800;
pub(super) const SCRATCH: u32 = 0x2900;
pub(super) const BUFFER: u32 = 0x8000;
/// `<T>`, the probe's folder, where the runner had it (so that names and
/// their lengths are Windows' own).
pub(super) const FOLDER: &str = "C:\\Users\\runneradmin\\AppData\\Local\\Temp\\ntf1599";

/// Memory of a process whose first page is not there (a bad pointer).
pub(super) struct Guarded(crate::win32::nt6::testing::Sparse);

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

/// A process of the test's own (64-bit if `wide`) with a console.
pub(super) struct Me {
    pub(super) ctx: crate::win32::ApiContext,
    pub(super) m: Guarded,
    pub(super) _drive: crate::win32::crt::TestDir,
    wide: bool,
    pub(super) lines: Vec<String>,
    /// The pipes' names are every process's: one test at a time has them.
    _one: ::std::sync::MutexGuard<'static, ()>,
    /// Handles closed with the process (pipes' ends: their names are every
    /// process's).
    closing: Vec<u64>,
    /// The lines OTW answers its own way.
    pub(super) own: Vec<&'static str>,
}

impl Drop for Me {
    fn drop(&mut self) {
        for handle in std::mem::take(&mut self.closing) {
            self.call("CloseHandle", &[handle]);
        }
    }
}

static ONE: ::std::sync::Mutex<()> = ::std::sync::Mutex::new(());

impl Me {
    pub(super) fn new(name: &str, wide: bool) -> Self {
        let one = ONE.lock().unwrap_or_else(|e| e.into_inner());
        let drive = crate::win32::crt::TestDir::drive(&format!("{name}{}", if wide { "w" } else { "n" }));
        ::std::fs::create_dir_all(drive.join("Users/runneradmin/AppData/Local/Temp/ntf1599")).unwrap();
        let ctx = crate::win32::ApiContext::default();
        let pid = crate::win32::kobj::with(|k| k.new_pid(0, false));
        ctx.shared.borrow_mut().pid = pid;
        crate::win32::console::with(|s| {
            let id = s.create("ntf1599");
            s.attach(pid, id);
        });
        let m = Guarded(crate::win32::nt6::testing::Sparse::new(if wide { 8 } else { 4 }));
        Self { ctx, m, _drive: drive, wide, lines: Vec::new(), _one: one, closing: Vec::new(), own: Vec::new() }
    }

    pub(super) fn ptr(&self) -> u32 {
        if self.wide { 8 } else { 4 }
    }

    /// KERNEL32's `name`: its value.
    pub(super) fn call(&mut self, name: &str, args: &[u64]) -> u64 {
        use crate::kernel::syscall::{Args, SystemCalls};
        let args = if self.wide { Args::new(args.to_vec(), true) } else { Args::narrow(&args.iter().map(|&a| a as u32).collect::<Vec<_>>()) };
        let name_ = crate::win32::ImportName::ByName(name.into());
        let outcome = SystemCalls::call(&self.ctx, &mut self.m, "KERNEL32.dll", &name_, &args, 0).unwrap_or_else(|| panic!("{name}"));
        if self.wide { outcome.wide.unwrap_or(outcome.value as u64) } else { u64::from(outcome.value) }
    }

    /// NTDLL's `name`: its NTSTATUS.
    pub(super) fn nt(&mut self, name: &str, args: &[u64]) -> u32 {
        crate::win32::nt::call(&self.ctx, &mut self.m, name, args).unwrap_or_else(|| panic!("{name}")).wide.unwrap() as u32
    }

    pub(super) fn text(&mut self, text: &str) -> u64 {
        let bytes: Vec<u8> = text.encode_utf16().chain([0]).flat_map(|u| u.to_le_bytes()).collect();
        self.m.write_bytes(NAME, &bytes).unwrap();
        u64::from(NAME)
    }

    /// CreateFileW of `path`.
    pub(super) fn open(&mut self, path: &str, access: u32, share: u32, disposition: u32, flags: u32) -> u64 {
        let at = self.text(path);
        let handle = self.call("CreateFileW", &[at, u64::from(access), u64::from(share), 0, u64::from(disposition), u64::from(flags), 0]);
        assert_ne!(handle as u32, u32::MAX, "{path}");
        handle
    }

    /// CreateFileW of `<T>\name`.
    pub(super) fn file(&mut self, name: &str, access: u32, share: u32, disposition: u32, flags: u32) -> u64 {
        self.open(&format!("{FOLDER}\\{name}"), access, share, disposition, flags)
    }

    pub(super) fn write(&mut self, handle: u64, bytes: &[u8]) {
        self.m.write_bytes(SCRATCH + 0x100, bytes).unwrap();
        self.call("WriteFile", &[handle, u64::from(SCRATCH + 0x100), bytes.len() as u64, u64::from(SCRATCH), 0]);
    }

    fn io_reset(&mut self) {
        let ptr = self.ptr();
        self.m.write_ptr(IO, 0x1111).unwrap();
        self.m.write_ptr(IO + ptr, 0x2222).unwrap();
    }

    /// The IO_STATUS_BLOCK: (Status, Information).
    fn io(&mut self) -> (u64, u64) {
        let ptr = self.ptr();
        let status = self.m.read_ptr(IO).unwrap();
        // (Status is a LONG in a pointer's union.)
        (status & 0xFFFF_FFFF, self.m.read_ptr(IO + ptr).unwrap())
    }

    pub(super) fn print(&mut self, line: String) {
        self.lines.push(line);
    }

    /// The probe's `query`.
    pub(super) fn query(&mut self, obj: &str, handle: u64, class: u32, length: u32) {
        self.m.write_bytes(BUFFER, &[0xCC; 4096]).unwrap();
        self.io_reset();
        let status = self.nt("NtQueryInformationFile", &[handle, u64::from(IO), u64::from(BUFFER), u64::from(length), u64::from(class)]);
        let (io, info) = self.io();
        let mut line = format!("q {obj} {class} {length}: status {} io {} info {}", hex(status.into()), hex(io), hex(info));
        if status < 0x8000_0000 || status == 0x8000_0005 {
            line += &self.decode(class, (info as u32).min(length));
        }
        self.print(line);
    }

    /// The probe's `volume`.
    pub(super) fn volume(&mut self, obj: &str, handle: u64, class: u32, length: u32) {
        self.m.write_bytes(BUFFER, &[0xCC; 4096]).unwrap();
        self.io_reset();
        let status = self.nt("NtQueryVolumeInformationFile", &[handle, u64::from(IO), u64::from(BUFFER), u64::from(length), u64::from(class)]);
        let (io, info) = self.io();
        let mut line = format!("v {obj} {class} {length}: status {} io {} info {}", hex(status.into()), hex(io), hex(info));
        if status < 0x8000_0000 || status == 0x8000_0005 {
            line += &self.decode(1000 + class, (info as u32).min(length));
        }
        self.print(line);
    }

    /// The probe's `flush`.
    pub(super) fn flush(&mut self, obj: &str, handle: u64) {
        self.io_reset();
        let status = self.nt("NtFlushBuffersFile", &[handle, u64::from(IO)]);
        let (io, info) = self.io();
        self.print(format!("f {obj}: status {} io {} info {}", hex(status.into()), hex(io), hex(info)));
    }

    /// The probe's `set`: the start of its line.
    pub(super) fn set(&mut self, what: &str, handle: u64, info: &[u8], length: u32, class: u32) -> String {
        self.m.write_bytes(SCRATCH + 0x400, info).unwrap();
        self.io_reset();
        let status = self.nt("NtSetInformationFile", &[handle, u64::from(IO), u64::from(SCRATCH + 0x400), u64::from(length), u64::from(class)]);
        let (io, information) = self.io();
        format!("s {what}: status {} io {} info {}", hex(status.into()), hex(io), hex(information))
    }

    /// The probe's `after`.
    pub(super) fn after(&mut self, handle: u64, class: u32) -> String {
        self.m.write_bytes(BUFFER, &[0xCC; 4096]).unwrap();
        let status = self.nt("NtQueryInformationFile", &[handle, u64::from(IO), u64::from(BUFFER), 4096, u64::from(class)]);
        let mut line = format!(" | {class}: {}", hex(status.into()));
        if status < 0x8000_0000 {
            let (_, info) = self.io();
            line += &self.decode(class, info as u32);
        }
        line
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

    /// `print_name`: the name, `<T>` for the folder.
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

    /// The probe's `decode`.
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

    /// The probe's `every`.
    fn every(&mut self, obj: &str, handle: u64) {
        for class in [4, 5, 6, 7, 8, 9, 14, 16, 17, 18, 22, 23, 24, 34, 35, 43, 47, 48, 51, 54, 59, 68, 71] {
            self.query(obj, handle, class, 4096);
        }
        for class in 1..=11 {
            self.volume(obj, handle, class, 4096);
        }
        // (What was written to these waits for a reader, and so does their
        // flush, as Windows' line says: `ipc::flush`'s tests, #2492.)
        if !matches!(obj, "npcli" | "anonw") {
            self.flush(obj, handle);
        }
    }

    /// The handles of the probe's `main`: (name, handle).
    fn objects(&mut self) -> Vec<(&'static str, u64)> {
        let file = self.file("a.txt", 0xC000_0000, 7, 2, 0);
        self.write(file, b"0123456789");
        self.call("SetFilePointer", &[file, 0, 0, 0]);
        self.call("ReadFile", &[file, u64::from(SCRATCH + 0x100), 4, u64::from(SCRATCH), 0]);
        let dir = self.open(FOLDER, 0x8000_0000, 7, 3, 0x0200_0000);
        let pipe = self.text("\\\\.\\pipe\\ntf1599");
        // PIPE_ACCESS_DUPLEX, PIPE_TYPE_MESSAGE | PIPE_READMODE_MESSAGE, 3
        // instances, 4096 out, 2048 in.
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

/// What a line says once what depends on the file system is taken out: a
/// disk file's allocation.
pub(super) fn normalized(line: &str) -> String {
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

/// Whether Windows' line is one OTW makes its own way: the disk volume's
/// classes (OTW's drive is not the runner's NTFS volume: see
/// `disk_volume_classes_lay_out_as_windows`), NUL's processes (the
/// runner's), and the flushes that waited for a reader (a test cannot).
fn compared(line: &str) -> bool {
    let disk_volume = ["v file ", "v dir "].iter().any(|start| line.starts_with(start)) && !line.contains(" 2 4096:") && !line.contains(" 4 4096:") && !line.contains(" 9 4096:") && !line.contains(" 10 4096:");
    !disk_volume && !line.ends_with(": waits") && !line.starts_with("q nul 47 ")
}

/// Every line `me` printed that Windows printed differently.
fn differences(me: &Me, windows: &str) -> Vec<String> {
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
        if compared(expected) && !me.own.iter().any(|own| line.starts_with(own)) && normalized(expected) != normalized(line) {
            wrong.push(format!("windows {expected}\n    otw {line}"));
        }
    }
    wrong
}

fn windows_of(wide: bool) -> &'static str {
    if wide { WINDOWS64 } else { WINDOWS32 }
}

#[test]
fn every_kind_of_file_answers_each_class_as_on_windows() {
    for wide in [true, false] {
        let mut me = Me::new("ntf1599every", wide);
        for (obj, handle) in me.objects() {
            me.every(obj, handle);
        }
        let wrong = differences(&me, windows_of(wide));
        assert!(wrong.is_empty(), "{} bits:\n{}", if wide { 64 } else { 32 }, wrong.join("\n"));
    }
}

#[test]
fn bad_handles_classes_buffers_and_lengths_fail_as_on_windows() {
    for wide in [true, false] {
        let mut me = Me::new("ntf1599errors", wide);
        let objects = me.objects();
        let (file, server) = (objects[0].1, objects[2].1);
        let event = me.call("CreateEventW", &[0, 1, 0, 0]);
        me.query("event", event, 5, 24);
        me.query("event", event, 9, 512);
        me.query("event", event, 0, 24);
        me.volume("event", event, 1, 512);
        me.flush("event", event);
        me.query("bad", 0x12_3454, 5, 24);
        me.volume("bad", 0x12_3454, 1, 512);
        me.flush("bad", 0x12_3454);
        me.query("null", 0, 5, 24);
        me.volume("null", 0, 4, 8);
        me.flush("null", 0);
        me.query("pseudo", if wide { u64::MAX } else { 0xFFFF_FFFF }, 5, 24);
        for (class, length) in [(0, 24), (200, 24), (1, 512), (2, 512), (3, 512), (10, 512), (13, 512), (19, 512), (20, 512), (30, 512), (41, 512), (64, 512), (0, 0), (200, 0)] {
            me.query("file", file, class, length);
        }
        let ptr = me.ptr();
        let raw = |me: &mut Me, buffer: u64, io: u64, class: u32, volume: bool| {
            let name = if volume { "NtQueryVolumeInformationFile" } else { "NtQueryInformationFile" };
            hex(me.nt(name, &[file, io, buffer, if buffer == 0 { 0 } else { 24 }, u64::from(class)]).into())
        };
        let line = format!("q file badbuffer: status {}", raw(&mut me, 0x10, u64::from(IO), 5, false));
        me.print(line);
        let line = format!("q file misaligned: status {}", raw(&mut me, u64::from(BUFFER) + 1, u64::from(IO), 5, false));
        me.print(line);
        let line = format!("q file badiosb: status {}", raw(&mut me, u64::from(BUFFER), 0x10, 5, false));
        me.print(line);
        let line = format!("v file badbuffer: status {}", raw(&mut me, 0x10, u64::from(IO), 3, true));
        me.print(line);
        let line = format!("q file null 0: status {}", raw(&mut me, 0, u64::from(IO), 5, false));
        me.print(line);
        let _ = ptr;
        for (class, size) in [(4, 40), (5, 24), (6, 8), (7, 4), (8, 4), (9, 8), (14, 8), (16, 4), (17, 4), (18, 104), (22, 32), (34, 56), (35, 8), (43, 4), (47, 16), (48, 8), (51, 1), (54, 12), (59, 24), (68, 72), (71, 4)] {
            me.query("file", file, class, size - 1);
            me.query("file", file, class, size);
        }
        for (class, length) in [(47, 8), (47, 4), (5, 22), (5, 23), (54, 10), (54, 11), (9, 4), (9, 5), (9, 6), (9, 7), (9, 0), (9, 12), (48, 12), (18, 100), (18, 108), (22, 24), (22, 25), (22, 26), (22, 40)] {
            me.query("file", file, class, length);
        }
        for (class, length) in [(23, 7), (23, 8), (24, 39), (24, 40), (9, 8), (9, 4)] {
            me.query("npsrv", server, class, length);
        }
        for (class, size) in [(1, 24), (3, 24), (4, 8), (5, 16), (7, 32), (8, 64), (11, 28)] {
            me.volume("file", file, class, size - 1);
            me.volume("file", file, class, size);
        }
        for (class, length) in [(1, 18), (1, 20), (5, 12), (5, 14), (0, 64), (12, 64), (13, 64), (200, 64)] {
            me.volume("file", file, class, length);
        }
        let readonly = me.file("a.txt", 0x8000_0000, 7, 3, 0);
        me.flush("readonly", readonly);
        let attributes = me.file("a.txt", 0x80, 7, 3, 0);
        me.flush("readattributes", attributes);
        me.query("readattributes", attributes, 14, 8);
        me.query("readattributes", attributes, 9, 512);
        me.query("readattributes", attributes, 5, 24);
        // (The volume's own lines are the drive's; the sizes and errors
        // are compared.)
        me.lines.retain(|line| !(line.starts_with("v file ") && line.contains(": status 0 ")) && !line.starts_with("v file 5 16:") && !line.starts_with("v file 1 24:"));
        let wrong = differences(&me, windows_of(wide));
        assert!(wrong.is_empty(), "{} bits:\n{}", if wide { 64 } else { 32 }, wrong.join("\n"));
    }
}

#[test]
fn names_without_drive() {
    assert_eq!(super::query::name_without_drive("C:\\a\\b.txt"), "\\a\\b.txt");
    assert_eq!(super::query::name_without_drive("C:\\a\\"), "\\a");
    assert_eq!(super::query::name_without_drive("C:\\"), "\\");
}

/// FILE_RENAME_INFORMATION (or LINK's) naming `\??\<T>\name`: ReplaceIfExists
/// (or Flags), RootDirectory, FileNameLength, FileName.
fn rename_info(name: &str, flags: u32, ex: bool, ptr: u32) -> Vec<u8> {
    let path: Vec<u8> = format!("\\??\\{FOLDER}\\{name}").encode_utf16().flat_map(|u| u.to_le_bytes()).collect();
    let at = 2 * ptr as usize;
    let mut bytes = vec![0u8; at + 4];
    if ex {
        bytes[..4].copy_from_slice(&flags.to_le_bytes());
    } else {
        bytes[0] = flags as u8;
    }
    bytes[at..at + 4].copy_from_slice(&(path.len() as u32).to_le_bytes());
    bytes.extend(path);
    bytes
}

/// FILE_BASIC_INFORMATION with no times and `attributes`.
fn basic(attributes: u32) -> Vec<u8> {
    let mut bytes = vec![0u8; 40];
    bytes[32..36].copy_from_slice(&attributes.to_le_bytes());
    bytes
}

#[test]
fn each_class_sets_as_on_windows() {
    for wide in [true, false] {
        let mut me = Me::new("ntf1599sets", wide);
        let ptr = me.ptr();
        let h = me.file("s.txt", 0xC000_0000 | 0x1_0000, 7, 2, 0);
        me.write(h, b"0123456789");
        let s = |me: &mut Me, what: &str, info: &[u8], length: u32, class: u32, after: &[u32]| {
            let mut line = me.set(what, h, info, length, class);
            for &class in after {
                line += &me.after(h, class);
            }
            me.print(line);
        };
        let v = |value: i64| value.to_le_bytes().to_vec();
        let u = |value: u32| value.to_le_bytes().to_vec();
        let mut line = me.set("position 7", h, &v(7), 8, 14);
        line += &me.after(h, 14);
        me.call("ReadFile", &[h, u64::from(SCRATCH + 0x100), 1, u64::from(SCRATCH), 0]);
        let read = me.m.read_bytes(SCRATCH + 0x100, 1).unwrap()[0] as char;
        line += &format!(" | read {read}");
        line += &me.after(h, 14);
        me.print(line);
        s(&mut me, "position -1", &v(-1), 8, 14, &[14]);
        s(&mut me, "position 2^40", &v(1 << 40), 8, 14, &[14]);
        s(&mut me, "position len 7", &v(3), 7, 14, &[]);
        s(&mut me, "position len 9", &v(3), 9, 14, &[14]);
        for mode in [0x24, 0x22, 0x10, 0x8, 0x1000, 0x20] {
            s(&mut me, &format!("mode {mode:#x}"), &u(mode), 4, 16, &[16]);
        }
        s(&mut me, "eof 5", &v(5), 8, 20, &[5, 14]);
        s(&mut me, "eof 20", &v(20), 8, 20, &[5]);
        s(&mut me, "alloc 8192", &v(8192), 8, 19, &[5]);
        s(&mut me, "alloc 3", &v(3), 8, 19, &[5]);
        s(&mut me, "eof 10", &v(10), 8, 20, &[5]);
        s(&mut me, "basic hidden", &basic(2), 40, 4, &[4]);
        s(&mut me, "basic normal", &basic(0x80), 40, 4, &[4]);
        s(&mut me, "basic directory", &basic(0x10), 40, 4, &[4]);
        s(&mut me, "basic len 36", &basic(0), 36, 4, &[]);
        s(&mut me, "disposition 1", &[1], 1, 13, &[5, 54]);
        s(&mut me, "disposition 0", &[0], 1, 13, &[5]);
        s(&mut me, "dispositionex 1", &u(1), 4, 64, &[5]);
        s(&mut me, "dispositionex 0", &u(0), 4, 64, &[5]);
        let link = rename_info("s-link.txt", 0, false, ptr);
        // (The link is OTW's own, #1657.)
        s(&mut me, "link", &link, link.len() as u32, 11, &[5, 54]);
        s(&mut me, "link again", &link, link.len() as u32, 11, &[]);
        let replace = rename_info("s-link.txt", 1, false, ptr);
        s(&mut me, "link replace", &replace, replace.len() as u32, 11, &[5]);
        let s2 = rename_info("s2.txt", 0, false, ptr);
        s(&mut me, "rename s2", &s2, s2.len() as u32, 10, &[9]);
        s(&mut me, "rename onto link", &link, link.len() as u32, 10, &[9]);
        s(&mut me, "rename onto link replace", &replace, replace.len() as u32, 10, &[9, 5]);
        let s3 = rename_info("s3.txt", 0, true, ptr);
        s(&mut me, "renameex s3", &s3, s3.len() as u32, 65, &[9]);
        s(&mut me, "rename len 4", &s3, 4, 10, &[]);
        s(&mut me, "vdl 4", &v(4), 8, 39, &[]);
        s(&mut me, "standard", &[0; 24], 24, 5, &[]);
        s(&mut me, "class 0", &[0; 24], 24, 0, &[]);
        s(&mut me, "class 200", &[0; 24], 24, 200, &[]);
        // An overlapped file, bound to a port.
        let h2 = me.file("o.txt", 0xC000_0000, 7, 2, 0x4000_0000);
        let port = me.call("CreateIoCompletionPort", &[if wide { u64::MAX } else { 0xFFFF_FFFF }, 0, 0, 0]);
        let mut completion = vec![0u8; 2 * ptr as usize];
        completion[..ptr as usize].copy_from_slice(&port.to_le_bytes()[..ptr as usize]);
        completion[ptr as usize] = 0x99;
        let o = |me: &mut Me, what: &str, info: &[u8], length: u32, class: u32, after: &[u32]| {
            let mut line = me.set(what, h2, info, length, class);
            for &class in after {
                line += &me.after(h2, class);
            }
            me.print(line);
        };
        o(&mut me, "completion", &completion, 2 * ptr, 30, &[]);
        o(&mut me, "completion again", &completion, 2 * ptr, 30, &[]);
        o(&mut me, "completion short", &completion, 2 * ptr - 1, 30, &[]);
        o(&mut me, "iocn 1", &u(1), 4, 41, &[41]);
        o(&mut me, "iocn 3", &u(3), 4, 41, &[41]);
        o(&mut me, "iocn 8", &u(8), 4, 41, &[]);
        o(&mut me, "iocn 16", &u(16), 4, 41, &[]);
        s(&mut me, "completion of none", &vec![0u8; 2 * ptr as usize], 2 * ptr, 30, &[]);
        o(&mut me, "overlapped position 6", &v(6), 8, 14, &[14]);
        // Pipes.
        let name = me.text("\\\\.\\pipe\\ntf1599s");
        // PIPE_TYPE_MESSAGE | PIPE_READMODE_BYTE, 2 instances.
        let server = me.call("CreateNamedPipeW", &[name, 3, 4, 2, 512, 512, 0, 0]);
        let client = me.open("\\\\.\\pipe\\ntf1599s", 0xC000_0000 | 0x100, 0, 3, 0);
        me.closing.extend([client, server]);
        let pair = |a: u32, b: u32| [a.to_le_bytes(), b.to_le_bytes()].concat();
        let p = |me: &mut Me, what: &str, handle: u64, info: &[u8], length: u32, after: bool| {
            let mut line = me.set(what, handle, info, length, 23);
            if after {
                line += &me.after(handle, 23);
            }
            me.print(line);
        };
        p(&mut me, "pipe cli message", client, &pair(1, 0), 8, true);
        p(&mut me, "pipe cli nowait", client, &pair(0, 1), 8, true);
        p(&mut me, "pipe srv message nowait", server, &pair(1, 1), 8, true);
        p(&mut me, "pipe srv mode 2", server, &pair(2, 0), 8, false);
        p(&mut me, "pipe srv len 4", server, &pair(0, 0), 4, false);
        let ends = SCRATCH + 0x200;
        me.call("CreatePipe", &[u64::from(ends), u64::from(ends + 8), 0, 0]);
        let read = me.m.read_ptr(ends).unwrap();
        p(&mut me, "pipe anon read message", read, &pair(1, 0), 8, true);
        p(&mut me, "pipe anon read nowait", read, &pair(0, 1), 8, true);
        p(&mut me, "pipe file", h, &pair(0, 0), 8, false);
        // A read-only handle.
        let ro = me.file("s3.txt", 0x8000_0000, 7, 3, 0);
        for (what, info, length, class) in [("readonly eof", v(1), 8, 20), ("readonly position", v(1), 8, 14), ("readonly disposition", vec![1], 1, 13), ("readonly basic", basic(0), 40, 4)] {
            let line = me.set(what, ro, &info, length, class);
            me.print(line);
        }
        me.call("CloseHandle", &[ro]);
        s(&mut me, "disposition at end", &[1], 1, 13, &[]);
        me.call("CloseHandle", &[h]);
        let path = me.text(&format!("{FOLDER}\\s3.txt"));
        let exists = me.call("GetFileAttributesW", &[path]) as u32 != u32::MAX;
        me.print(format!("s after close: s3 exists {}", u8::from(exists)));
        let wrong = differences(&me, windows_of(wide));
        assert!(wrong.is_empty(), "{} bits:\n{}", if wide { 64 } else { 32 }, wrong.join("\n"));
    }
}

#[test]
fn create_flags_and_options_are_the_mode_and_the_access_as_on_windows() {
    for wide in [true, false] {
        let mut me = Me::new("ntf1599modes", wide);
        for (name, flags) in [
            ("sync", 0),
            ("overlapped", 0x4000_0000),
            ("writethrough", 0x8000_0000),
            ("sequential", 0x0800_0000),
            ("random", 0x1000_0000),
            ("nobuffering", 0x2000_0000),
            ("deleteonclose", 0x0400_0000),
            ("overlapped+writethrough", 0x4000_0000 | 0x8000_0000),
        ] {
            let h = me.file("m.txt", 0xC000_0000, 7, 4, flags);
            let line = format!("mode {name}:{}{}", me.after(h, 16), me.after(h, 8));
            me.print(line);
            me.call("CloseHandle", &[h]);
        }
        for (name, access) in [
            ("0", 0),
            ("generic_read", 0x8000_0000),
            ("generic_write", 0x4000_0000),
            ("read_write", 0xC000_0000),
            ("generic_all", 0x1000_0000),
            ("generic_execute", 0x2000_0000),
            ("read_attributes", 0x80),
            ("read_data", 0x1),
            ("delete_read_data", 0x1_0001),
            ("maximum_allowed", 0x0200_0000),
            ("append_data", 0x4),
            ("synchronize", 0x10_0000),
        ] {
            let h = me.file("m.txt", access, 7, 4, 0);
            let line = format!("access {name}:{}{}", me.after(h, 8), me.after(h, 16));
            me.print(line);
            me.call("CloseHandle", &[h]);
        }
        // NtOpenFile(&handle, GENERIC_READ | SYNCHRONIZE, attributes, &io,
        // share, options).
        let ptr = me.ptr();
        let path: Vec<u8> = format!("\\??\\{FOLDER}\\m.txt").encode_utf16().flat_map(|u| u.to_le_bytes()).collect();
        let (string, attributes, text, out) = (SCRATCH + 0x600, SCRATCH + 0x640, SCRATCH + 0x700, SCRATCH + 0x6F0);
        me.m.write_bytes(text, &path).unwrap();
        me.m.write_bytes(string, &[(path.len() as u16).to_le_bytes(), (path.len() as u16 + 2).to_le_bytes()].concat()).unwrap();
        me.m.write_ptr(string + ptr, u64::from(text)).unwrap();
        me.m.write_bytes(attributes, &[0; 48]).unwrap();
        me.m.write_u32(attributes, if wide { 48 } else { 24 }).unwrap();
        me.m.write_ptr(attributes + 2 * ptr, u64::from(string)).unwrap();
        me.m.write_u32(attributes + 3 * ptr, 0x40).unwrap();
        for options in [0u32, 0x10, 0x20, 0x24, 0x22, 0x18, 0x60] {
            let status = me.nt("NtOpenFile", &[u64::from(out), 0x8010_0000, u64::from(attributes), u64::from(IO), 7, u64::from(options)]);
            let mut line = format!("mode ntopen {}: {}", hex(options.into()), hex(status.into()));
            if status == 0 {
                let h = me.m.read_ptr(out).unwrap();
                line += &me.after(h, 16);
                line += &me.after(h, 8);
                me.call("CloseHandle", &[h]);
            }
            me.print(line);
        }
        let wrong = differences(&me, windows_of(wide));
        assert!(wrong.is_empty(), "{} bits:\n{}", if wide { 64 } else { 32 }, wrong.join("\n"));
    }
}

#[test]
fn disk_volume_classes_lay_out_as_windows() {
    // The runner's C: (Server 2025): NTFS, labelled "Windows".
    let volume = super::volume::Volume { label: "Windows".into(), file_system: "NTFS".into(), serial: 0x1234, flags: 0x3E7_2EFF, max_component: 255, total: 1 << 36, free: 1 << 35, cluster: 4096 };
    for wide in [true, false] {
        let mut me = Me::new("ntf1599volume", wide);
        let lines: Vec<String> = windows_of(wide).lines().filter(|l| l.starts_with("v file ") && !l.contains("bad")).map(String::from).collect();
        for expected in lines {
            let (class, length) = {
                let mut words = expected.split(' ').skip(2);
                (words.next().unwrap().parse::<u32>().unwrap(), words.next().unwrap().trim_end_matches(':').parse::<u32>().unwrap())
            };
            let Some(fixed) = super::volume::fixed_length(class) else {
                assert!(expected.contains("status 0xc0000003"), "{expected}");
                continue;
            };
            if length < fixed as u32 {
                assert!(expected.contains("status 0xc0000004"), "{expected}");
                continue;
            }
            me.m.write_bytes(BUFFER, &[0xCC; 4096]).unwrap();
            let mut line = format!("v file {class} {length}: ");
            match super::volume::answer(class, super::query::Kind::File, &volume, super::query::FILE_ALL_ACCESS) {
                Ok(answer) => {
                    let (status, info) = super::volume::deliver_class(&mut me.m, u64::from(BUFFER), length as usize, class, &answer).unwrap();
                    line += &format!("status {} io {} info {}", hex(status.into()), hex(status.into()), hex(info));
                    line += &me.decode(1000 + class, info as u32);
                }
                Err(status) => line += &format!("status {} io 0x1111 info 0x2222", hex(status.into())),
            }
            assert_eq!(line, expected);
        }
    }
}
