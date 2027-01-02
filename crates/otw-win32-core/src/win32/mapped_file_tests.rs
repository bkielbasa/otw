//! A writable view of a file's mapping reaches the file (#1369), replayed
//! against what Windows printed for `fmap1369.c`
//! (`testdata/fmap1369-windows.txt`, the same on Server 2025 and 2022,
//! 64-bit and 32-bit), and each behaviour on its own.
//!
//! Where OTW differs, the replay says so line by line (`DIFFERENCES`):
//! Windows' size of a file in its folder lags behind SetEndOfFile while
//! the file is open; the file's last-write time changes when OTW writes a
//! view's pages back, where Windows' lazy writer had not yet.
//!
//! The probe's `crash` and `kill` children are a process of their own here
//! (a state and memory of their own on the same drive), ended as the
//! runner ends one that crashed (`SystemCalls::ended`) or that another
//! process ended (`spawn::ended_pid`); their exit codes are the probe's,
//! not OTW's to tell (#1401).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::kernel::memory::GuestMemory;
use crate::kernel::pe::ImportName;
use crate::kernel::syscall::{Args, SystemCalls};
use crate::win32::gdi::dib_view_tests::Views;
use crate::win32::ApiContext;

const WINDOWS: &str = include_str!("testdata/fmap1369-windows.txt");

/// What OTW prints in place of Windows' (a part of a line, Windows' text,
/// OTW's), each for the reason the module tells.
const DIFFERENCES: &[(&str, &str, &str)] = &[
    // The folder's size lags on Windows.
    ("setend-view ", "grow=ok size=2000", "grow=ok size=3000"),
    ("setend-none ", "shrink=ok size=3000", "shrink=ok size=800"),
    // Written back at once: the time changes then.
    ("time ", "flushed=same unmapped=same mappingclosed=same fileclosed=same", "flushed=changed unmapped=changed mappingclosed=changed fileclosed=changed"),
];

const NAME: u32 = 0x3000;
const BUF: u32 = 0x3400;
const OUT: u32 = 0x3500;
const HIGH: u32 = 0x3600;
const LOCAL: u32 = 0x3700;

const GENERIC_READ: u64 = 0x8000_0000;
const GENERIC_WRITE: u64 = 0x4000_0000;
const RW: u64 = GENERIC_READ | GENERIC_WRITE;
const PAGE_READONLY: u64 = 2;
const PAGE_READWRITE: u64 = 4;
const PAGE_WRITECOPY: u64 = 8;
const FILE_MAP_COPY: u64 = 1;
const FILE_MAP_WRITE: u64 = 2;
const FILE_MAP_READ: u64 = 4;

/// A process with drive C: of its own, and `C:\Fmap1369\f1369.bin` in it.
struct Probe {
    ctx: ApiContext,
    m: Views,
    wide: bool,
    _drive: Option<crate::win32::crt::TestDir>,
    file: ::std::path::PathBuf,
}

impl Probe {
    fn new(name: &str, wide: bool) -> Probe {
        let drive = crate::win32::crt::TestDir::drive(&format!("fmap1369-{name}-{wide}"));
        ::std::fs::create_dir_all(drive.join("Fmap1369")).unwrap();
        let file = drive.join("Fmap1369").join("f1369.bin");
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().x64 = wide;
        Probe { ctx, m: Views::new(if wide { 8 } else { 4 }), wide, _drive: Some(drive), file }
    }

    /// Another process on the same drive: a state and memory of its own.
    fn process(&self) -> Probe {
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().x64 = self.wide;
        Probe { ctx, m: Views::new(if self.wide { 8 } else { 4 }), wide: self.wide, _drive: None, file: self.file.clone() }
    }

    fn pid(&self) -> u32 {
        self.ctx.shared.borrow().pid
    }

    /// The file's byte at `offset` on the host.
    fn host(&self, offset: usize) -> u8 {
        ::std::fs::read(&self.file).unwrap()[offset]
    }

    /// A KERNEL32 call: (its value, the last error, 0 before it).
    fn k(&mut self, name: &str, args: &[u64]) -> (u64, u32) {
        self.ctx.shared.borrow_mut().last_error = 0;
        let import = ImportName::ByName(name.into());
        let outcome = SystemCalls::call(&self.ctx, &mut self.m, "kernel32.dll", &import, &Args::from_wide(args, self.wide), 0).unwrap_or_else(|| panic!("{name}"));
        let value = if self.wide { outcome.wide.unwrap_or(u64::from(outcome.value)) } else { u64::from(outcome.value) };
        (value, self.ctx.shared.borrow().last_error)
    }

    fn v(&mut self, name: &str, args: &[u64]) -> u64 {
        self.k(name, args).0
    }

    /// `ok` or `err N`.
    fn r(&mut self, name: &str, args: &[u64]) -> String {
        match self.k(name, args) {
            (0, error) => format!("err {error}"),
            _ => "ok".into(),
        }
    }

    fn make(&self, size: usize) {
        ::std::fs::write(&self.file, vec![b'.'; size]).unwrap();
    }

    fn open(&mut self, access: u64) -> u64 {
        self.m.write_bytes(NAME, b"C:\\Fmap1369\\f1369.bin\0").unwrap();
        let (handle, error) = self.k("CreateFileA", &[u64::from(NAME), access, 7, 0, 3, 0, 0]);
        assert_ne!(handle as u32, u32::MAX, "opened: error {error}");
        handle
    }

    fn seek(&mut self, h: u64, offset: u64) {
        self.m.write_u32(HIGH, 0).unwrap();
        self.v("SetFilePointer", &[h, offset, u64::from(HIGH), 0]);
    }

    /// ReadFile of a byte at `offset`: hex, `--` at the end, `!!` failed.
    fn at(&mut self, h: u64, offset: u64) -> String {
        self.seek(h, offset);
        self.m.write_u32(OUT, 0).unwrap();
        let (read, error) = self.k("ReadFile", &[h, u64::from(BUF), 1, u64::from(OUT), 0]);
        if read == 0 {
            return format!("!!{error} {h:#x}");
        }
        if self.m.read_u32(OUT).unwrap() == 0 {
            return "--".into();
        }
        format!("{:02x}", self.m.read_bytes(BUF, 1).unwrap()[0])
    }

    fn fresh(&mut self, offset: u64) -> String {
        let h = self.open(GENERIC_READ);
        let text = self.at(h, offset);
        self.close(h);
        text
    }

    fn put(&mut self, h: u64, offset: u64, b: u8) {
        self.seek(h, offset);
        self.m.write_bytes(BUF, &[b]).unwrap();
        assert_eq!(self.v("WriteFile", &[h, u64::from(BUF), 1, u64::from(OUT), 0]), 1);
    }

    fn end_at(&mut self, h: u64, size: u64) -> String {
        self.seek(h, size);
        self.r("SetEndOfFile", &[h])
    }

    fn close(&mut self, h: u64) {
        self.v("CloseHandle", &[h]);
    }

    fn mapping(&mut self, h: u64, protect: u64, size: u64) -> (u64, String) {
        match self.k("CreateFileMappingW", &[h, 0, protect, 0, size, 0]) {
            (0, error) => (0, format!("err {error}")),
            (m, _) => (m, "ok".into()),
        }
    }

    fn map(&mut self, m: u64, access: u64) -> (u64, String) {
        match self.k("MapViewOfFile", &[m, access, 0, 0, 0]) {
            (0, error) => (0, format!("err {error}")),
            (v, _) => (v, "ok".into()),
        }
    }

    fn unmap(&mut self, v: u64) -> String {
        self.r("UnmapViewOfFile", &[v])
    }

    fn byte(&mut self, v: u64, offset: u64) -> String {
        format!("{:02x}", self.m.read_bytes((v + offset) as u32, 1).unwrap()[0])
    }

    fn poke(&mut self, v: u64, offset: u64, b: u8) {
        self.m.write_bytes((v + offset) as u32, &[b]).unwrap();
    }

    /// The view's size (the probe's VirtualQuery RegionSize).
    fn region(&self, v: u64) -> u32 {
        self.ctx.shared.borrow().mapped_views.get(&(v as u32)).map_or(0, |&(_, _, length)| length)
    }

    fn size(&self) -> String {
        format!("{:x}", ::std::fs::metadata(&self.file).unwrap().len())
    }

    fn modified(&self) -> ::std::time::SystemTime {
        ::std::fs::metadata(&self.file).unwrap().modified().unwrap()
    }

    fn changed(&self, old: ::std::time::SystemTime) -> &'static str {
        if self.modified() == old { "same" } else { "changed" }
    }

    /// The file's last-write time set back to 2000.
    fn age(&self) -> ::std::time::SystemTime {
        let old = ::std::time::UNIX_EPOCH + ::std::time::Duration::from_secs(946_684_800);
        ::std::fs::File::options().write(true).open(&self.file).unwrap().set_modified(old).unwrap();
        self.modified()
    }
}

/// The probe's lines but `crash` and `kill`, as OTW answers them.
fn lines(wide: bool) -> Vec<String> {
    let mut p = Probe::new("replay", wide);
    let mut out = Vec::new();

    // A view's write, ReadFile and other views; WriteFile and the views.
    p.make(0x2000);
    let h = p.open(RW);
    let h2 = p.open(RW);
    let (m, _) = p.mapping(h, PAGE_READWRITE, 0);
    let (v, _) = p.map(m, FILE_MAP_WRITE);
    let (v2, _) = p.map(m, FILE_MAP_READ);
    let (m2, _) = p.mapping(h2, PAGE_READONLY, 0);
    let (v3, _) = p.map(m2, FILE_MAP_READ);
    p.poke(v, 0x10, b'V');
    let same = p.at(h, 0x10);
    let other = p.at(h2, 0x10);
    let fresh = p.fresh(0x10);
    out.push(format!("viewwrite same={same} other={other} fresh={fresh} view2={} mapping2={}", p.byte(v2, 0x10), p.byte(v3, 0x10)));
    p.put(h2, 0x1020, b'W');
    out.push(format!("filewrite view={} view2={} mapping2={}", p.byte(v, 0x1020), p.byte(v2, 0x1020), p.byte(v3, 0x1020)));
    p.put(h, 0x18, b'w');
    let fresh = p.fresh(0x10);
    out.push(format!("filewrite-dirtypage view={} at10={} fresh10={fresh}", p.byte(v, 0x18), p.byte(v, 0x10)));
    let whole = p.r("FlushViewOfFile", &[v, 0]);
    let inside = p.r("FlushViewOfFile", &[v + 0x10, 1]);
    let past = p.r("FlushViewOfFile", &[v + 0x1F00, 0x1000]);
    let read_only = p.r("FlushViewOfFile", &[v2, 0]);
    let not_view = p.r("FlushViewOfFile", &[u64::from(LOCAL), 0]);
    let null = p.r("FlushViewOfFile", &[0, 0]);
    out.push(format!("flush whole={whole} inside={inside} pastview={past} readonly={read_only} notview={not_view} null={null}"));
    let shrink = p.end_at(h, 0x1000);
    let size = p.size();
    let same = p.end_at(h, 0x2000);
    let grow = p.end_at(h, 0x3000);
    out.push(format!("setend-view shrink={shrink} size={size} same={same} grow={grow} size={}", p.size()));
    let first = p.unmap(v);
    out.push(format!("unmap first={first} again={}", p.unmap(v)));
    p.unmap(v2);
    p.unmap(v3);
    let shrink = p.end_at(h, 0x1000);
    out.push(format!("setend-mappings shrink={shrink} size={}", p.size()));
    p.close(m);
    p.close(m2);
    let shrink = p.end_at(h, 0x800);
    out.push(format!("setend-none shrink={shrink} size={}", p.size()));
    p.close(h);
    p.close(h2);

    // A mapping without a view: SetEndOfFile, then a view.
    p.make(0x2000);
    let h = p.open(RW);
    let (m, _) = p.mapping(h, PAGE_READWRITE, 0);
    let shrink = p.end_at(h, 0x1000);
    let mut line = format!("noview shrink={shrink} size={}", p.size());
    let (v, mapped) = p.map(m, FILE_MAP_WRITE);
    line += &format!(" map={mapped}");
    if v != 0 {
        line += &format!(" region={:x}", p.region(v));
        p.unmap(v);
    }
    out.push(line);
    p.close(m);
    p.close(h);

    // Unmapped: in the file. Closed while its view stays.
    p.make(0x2000);
    let h = p.open(RW);
    let (m, _) = p.mapping(h, PAGE_READWRITE, 0);
    let (v, _) = p.map(m, FILE_MAP_WRITE);
    p.poke(v, 0x40, b'U');
    p.unmap(v);
    out.push(format!("unmapped fresh={}", p.fresh(0x40)));
    let (v, _) = p.map(m, FILE_MAP_WRITE);
    p.close(m);
    p.poke(v, 0x50, b'M');
    let mut line = format!("mappingclosed fresh={}", p.fresh(0x50));
    p.close(h);
    p.poke(v, 0x60, b'H');
    line += &format!(" fileclosed fresh={}", p.fresh(0x60));
    p.unmap(v);
    line += &format!(" unmapped={}", p.fresh(0x60));
    out.push(line);

    // The file's handle closed before the view is made.
    p.make(0x2000);
    let h = p.open(RW);
    let (m, _) = p.mapping(h, PAGE_READWRITE, 0);
    p.close(h);
    let (v, _) = p.map(m, FILE_MAP_WRITE);
    let read = p.byte(v, 0x10);
    p.poke(v, 0x10, b'C');
    p.unmap(v);
    p.close(m);
    out.push(format!("closedfirst read={read} fresh={}", p.fresh(0x10)));

    // FILE_MAP_COPY: never the file's; the file's writes after.
    p.make(0x2000);
    let h = p.open(RW);
    let (m, _) = p.mapping(h, PAGE_READWRITE, 0);
    let (v, _) = p.map(m, FILE_MAP_COPY);
    p.poke(v, 0x10, b'K');
    let same = p.at(h, 0x10);
    p.put(h, 0x20, b'L');
    p.put(h, 0x1020, b'M');
    let (written, other) = (p.byte(v, 0x20), p.byte(v, 0x1020));
    let flush = p.r("FlushViewOfFile", &[v, 0]);
    p.unmap(v);
    out.push(format!("copy same={same} writtenpage={written} otherpage={other} flush={flush} fresh={}", p.fresh(0x10)));
    p.close(m);
    let (m, _) = p.mapping(h, PAGE_WRITECOPY, 0);
    let (v, write) = p.map(m, FILE_MAP_WRITE);
    if v != 0 {
        p.unmap(v);
    }
    let (v, _) = p.map(m, FILE_MAP_COPY);
    p.poke(v, 0x30, b'P');
    p.unmap(v);
    p.close(m);
    out.push(format!("writecopy write={write} fresh={}", p.fresh(0x30)));
    p.close(h);

    // Bigger than the file.
    p.make(0x2000);
    let h = p.open(RW);
    let (m, made) = p.mapping(h, PAGE_READWRITE, 0x3000);
    let mut line = format!("grow rw={made} size={}", p.size());
    let (v, _) = p.map(m, FILE_MAP_WRITE);
    line += &format!(" past={}", p.byte(v, 0x2800));
    p.poke(v, 0x2800, b'G');
    p.unmap(v);
    p.close(m);
    p.close(h);
    let (fresh, zero) = (p.fresh(0x2800), p.fresh(0x2400));
    out.push(format!("{line} fresh={fresh} zero={zero} size={}", p.size()));
    p.make(0x2000);
    let h = p.open(RW);
    let (_, read_only) = p.mapping(h, PAGE_READONLY, 0x3000);
    let mut line = format!("grow ro={read_only} size={}", p.size());
    let (_, copy) = p.mapping(h, PAGE_WRITECOPY, 0x3000);
    line += &format!(" wc={copy} size={}", p.size());
    let (m, smaller) = p.mapping(h, PAGE_READWRITE, 0x1000);
    line += &format!(" smaller={smaller} size={}", p.size());
    let (v, _) = p.map(m, FILE_MAP_WRITE);
    line += &format!(" region={:x}", p.region(v));
    p.unmap(v);
    out.push(line);
    p.close(m);
    p.close(h);
    p.make(0);
    let h = p.open(RW);
    let (_, whole) = p.mapping(h, PAGE_READWRITE, 0);
    let (m, sized) = p.mapping(h, PAGE_READWRITE, 0x1000);
    out.push(format!("empty whole={whole} sized={sized} size={}", p.size()));
    p.close(m);
    p.close(h);

    // The file's handle's access.
    p.make(0x2000);
    let h = p.open(GENERIC_READ);
    let (_, rw) = p.mapping(h, PAGE_READWRITE, 0);
    let (m, wc) = p.mapping(h, PAGE_WRITECOPY, 0);
    p.close(m);
    let (_, grow) = p.mapping(h, PAGE_READONLY, 0x3000);
    let mut line = format!("access readhandle-rw={rw} readhandle-wc={wc} readhandle-ro-grow={grow} size={}", p.size());
    p.close(h);
    let h = p.open(GENERIC_WRITE);
    let (m, ro) = p.mapping(h, PAGE_READONLY, 0);
    p.close(m);
    let (m, rw) = p.mapping(h, PAGE_READWRITE, 0);
    p.close(m);
    line += &format!(" writehandle-ro={ro} writehandle-rw={rw}");
    out.push(line);
    p.close(h);

    // The file's last-write time.
    p.make(0x2000);
    let old = p.age();
    let h = p.open(RW);
    let (m, _) = p.mapping(h, PAGE_READWRITE, 0);
    let (v, _) = p.map(m, FILE_MAP_WRITE);
    let mut line = format!("time mapped={}", p.changed(old));
    p.poke(v, 0, b'T');
    line += &format!(" written={}", p.changed(old));
    p.v("FlushViewOfFile", &[v, 0]);
    line += &format!(" flushed={}", p.changed(old));
    p.unmap(v);
    line += &format!(" unmapped={}", p.changed(old));
    p.close(m);
    line += &format!(" mappingclosed={}", p.changed(old));
    p.close(h);
    out.push(format!("{line} fileclosed={}", p.changed(old)));
    // A view only read: the time stays.
    p.make(0x2000);
    let old = p.age();
    let h = p.open(RW);
    let (m, _) = p.mapping(h, PAGE_READWRITE, 0);
    let (v, _) = p.map(m, FILE_MAP_WRITE);
    let read = p.byte(v, 0);
    p.unmap(v);
    p.close(m);
    p.close(h);
    out.push(format!("time-unwritten read={read} fileclosed={}", p.changed(old)));

    // A process that ends without unmapping (ExitProcess: its own).
    p.make(0x2000);
    let h = p.open(RW);
    let (m, _) = p.mapping(h, PAGE_READWRITE, 0);
    let (v, _) = p.map(m, FILE_MAP_WRITE);
    p.poke(v, 0x10, b'E');
    p.k("ExitProcess", &[0]);
    out.push(format!("exit code=0 fresh={}", p.fresh(0x10)));

    // The child crashes, or this process ends it (TerminateProcess(7)),
    // its view never unmapped.
    for (how, byte, code) in [("crash", b'R', 0xC000_0005u32), ("kill", b'K', 7)] {
        p.make(0x2000);
        let mut child = p.process();
        let h = child.open(RW);
        let (m, _) = child.mapping(h, PAGE_READWRITE, 0);
        let (v, _) = child.map(m, FILE_MAP_WRITE);
        child.poke(v, 0x10, byte);
        end(&child, how == "kill", code);
        out.push(format!("{how} code={code:x} fresh={}", p.fresh(0x10)));
    }
    out
}

/// Process `p` ends without unmapping its views: as the runner ends one
/// that crashed (`SystemCalls::ended`), or one another process ended
/// (`spawn::ended_pid`).
fn end(p: &Probe, from_outside: bool, code: u32) {
    if from_outside {
        crate::win32::spawn::ended_pid(p.pid(), code, None);
    } else {
        SystemCalls::ended(&p.ctx);
    }
}

/// `ours` against Windows' lines, `DIFFERENCES` made in them.
fn replay(ours: &[String]) {
    let windows: Vec<String> = WINDOWS
        .lines()
        .map(|line| {
            DIFFERENCES.iter().filter(|(head, _, _)| line.starts_with(head)).fold(line.to_string(), |line, (_, theirs, ours)| {
                assert!(line.contains(theirs), "{line}: {theirs}");
                line.replace(theirs, ours)
            })
        })
        .collect();
    let differ: Vec<String> = ours.iter().zip(&windows).filter(|(o, w)| o != w).map(|(o, w)| format!("\n ours: {o}\n Windows: {w}")).collect();
    assert!(differ.is_empty(), "{} lines differ:{}", differ.len(), differ.concat());
    assert_eq!(ours.len(), windows.len());
}

#[test]
fn a_64_bit_programs_views_of_a_file_meet_it_as_on_windows() {
    replay(&lines(true));
}

#[test]
fn a_32_bit_programs_views_of_a_file_meet_it_as_on_windows() {
    replay(&lines(false));
}

#[test]
fn a_views_write_is_in_the_file_after_unmapping_and_only_its_pages_written() {
    let mut p = Probe::new("unmap", true);
    p.make(0x3000);
    let h = p.open(RW);
    let (m, _) = p.mapping(h, PAGE_READWRITE, 0);
    let (v, _) = p.map(m, FILE_MAP_WRITE);
    p.poke(v, 0x1234, b'Z');
    // Written on the host meanwhile, a page the view did not write.
    let mut contents = ::std::fs::read(&p.file).unwrap();
    contents[0x2010] = b'H';
    ::std::fs::write(&p.file, &contents).unwrap();
    assert_eq!(p.unmap(v), "ok");
    let contents = ::std::fs::read(&p.file).unwrap();
    assert_eq!((contents[0x1234], contents[0x2010], contents[0x10]), (b'Z', b'H', b'.'), "its page, and no other");
    p.close(m);
    p.close(h);
}

#[test]
fn a_read_only_or_copy_view_never_writes_the_file() {
    for (access, protect) in [(FILE_MAP_READ, PAGE_READWRITE), (FILE_MAP_COPY, PAGE_READWRITE), (FILE_MAP_COPY, PAGE_WRITECOPY), (FILE_MAP_READ, PAGE_READONLY)] {
        let mut p = Probe::new(&format!("ro-{access}-{protect}"), true);
        p.make(0x2000);
        let h = p.open(RW);
        let (m, _) = p.mapping(h, protect, 0);
        let (v, _) = p.map(m, access);
        // (A read-only view's write faults, #1408.)
        assert_eq!(p.m.program_write((v + 0x10) as u32, b"X"), access == FILE_MAP_COPY, "access {access} of a mapping {protect}");
        assert_eq!(p.at(h, 0x10), "2e");
        p.k("FlushViewOfFile", &[v, 0]);
        p.unmap(v);
        p.close(m);
        p.close(h);
        assert_eq!(::std::fs::read(&p.file).unwrap()[0x10], b'.', "access {access} of a mapping {protect}");
    }
}

#[test]
fn closing_the_mapping_writes_what_its_views_wrote_and_they_go_on() {
    let mut p = Probe::new("close", false);
    p.make(0x2000);
    let h = p.open(RW);
    let (m, _) = p.mapping(h, PAGE_READWRITE, 0);
    let (v, _) = p.map(m, FILE_MAP_WRITE);
    p.poke(v, 0x100, b'A');
    p.close(m);
    assert_eq!(::std::fs::read(&p.file).unwrap()[0x100], b'A', "on the mapping's close");
    p.poke(v, 0x101, b'B');
    p.close(h);
    assert_eq!(p.unmap(v), "ok");
    assert_eq!(&::std::fs::read(&p.file).unwrap()[0x100..0x102], b"AB", "through the mapping's own handle");
}

#[test]
fn a_duplicated_mapping_handle_keeps_the_file_open_for_its_views() {
    let mut p = Probe::new("dup", true);
    p.make(0x2000);
    let h = p.open(RW);
    let (m, _) = p.mapping(h, PAGE_READWRITE, 0);
    p.m.write_u64(OUT, 0).unwrap();
    assert_eq!(p.v("DuplicateHandle", &[u64::MAX, m, u64::MAX, u64::from(OUT), 0, 0, 2]), 1);
    let copy = p.m.read_u64(OUT).unwrap();
    p.close(m);
    p.close(h);
    let (v, made) = p.map(copy, FILE_MAP_WRITE);
    assert_eq!(made, "ok");
    p.poke(v, 0x20, b'D');
    p.unmap(v);
    p.close(copy);
    assert_eq!(::std::fs::read(&p.file).unwrap()[0x20], b'D');
}

#[test]
fn a_new_view_reads_what_another_view_wrote() {
    let mut p = Probe::new("new-view", false);
    p.make(0x2000);
    let h = p.open(RW);
    let (m, _) = p.mapping(h, PAGE_READWRITE, 0);
    let (v, _) = p.map(m, FILE_MAP_WRITE);
    p.poke(v, 0x1800, b'N');
    let (other, _) = p.mapping(h, PAGE_READONLY, 0);
    let (seen, _) = p.map(other, FILE_MAP_READ);
    assert_eq!(p.byte(seen, 0x1800), "4e");
    p.unmap(seen);
    p.unmap(v);
    p.close(other);
    p.close(m);
    p.close(h);
}

#[test]
fn a_view_of_a_part_of_the_file_meets_reads_and_writes_at_its_offset() {
    let mut p = Probe::new("offset", true);
    p.make(0x3_0000);
    let h = p.open(RW);
    let (m, _) = p.mapping(h, PAGE_READWRITE, 0);
    let view = p.v("MapViewOfFile", &[m, FILE_MAP_WRITE, 0, 0x1_0000, 0x1_0000]);
    assert_ne!(view, 0);
    p.poke(view, 0x5, b'O');
    assert_eq!(p.at(h, 0x1_0005), "4f", "ReadFile at the view's offset");
    assert_eq!(p.at(h, 0x5), "2e");
    p.put(h, 0x1_0010, b'Q');
    assert_eq!(p.byte(view, 0x10), "51", "WriteFile there is in the view");
    p.put(h, 0x2_0010, b'R');
    p.unmap(view);
    p.close(m);
    p.close(h);
    let contents = ::std::fs::read(&p.file).unwrap();
    assert_eq!((contents[0x1_0005], contents[0x1_0010], contents[0x2_0010]), (b'O', b'Q', b'R'));
}

#[test]
fn a_mapping_needs_a_file_handle_that_can_read() {
    for wide in [true, false] {
        let mut p = Probe::new("write-only-file", wide);
        p.make(0x2000);
        let h = p.open(GENERIC_WRITE);
        assert_eq!(p.mapping(h, PAGE_READONLY, 0).1, "err 5");
        assert_eq!(p.mapping(h, PAGE_READWRITE, 0).1, "err 5");
        p.close(h);
        let h = p.open(RW);
        assert_eq!(p.mapping(h, PAGE_READONLY, 0).1, "ok");
        assert_eq!(p.mapping(h, PAGE_READWRITE, 0).1, "ok");
        p.close(h);
        let h = p.open(GENERIC_READ);
        assert_eq!(p.mapping(h, PAGE_READONLY, 0).1, "ok");
        assert_eq!(p.mapping(h, PAGE_READWRITE, 0).1, "err 5");
    }
}

#[test]
fn a_mapping_of_a_file_opened_only_to_read_writes_nothing() {
    let mut p = Probe::new("read-only-file", true);
    p.make(0x2000);
    let h = p.open(GENERIC_READ);
    assert_eq!(p.mapping(h, PAGE_READWRITE, 0).1, "err 5");
    let (m, _) = p.mapping(h, PAGE_READONLY, 0);
    let (v, _) = p.map(m, FILE_MAP_READ);
    p.poke(v, 0, b'X');
    p.unmap(v);
    p.close(m);
    p.close(h);
    assert_eq!(::std::fs::read(&p.file).unwrap()[0], b'.');
}

#[test]
fn a_process_without_views_of_files_pays_nothing_on_its_reads_and_writes() {
    let mut p = Probe::new("no-views", true);
    p.make(0x2000);
    let h = p.open(RW);
    let (m, _) = p.mapping(h, PAGE_READONLY, 0);
    let (v, _) = p.map(m, FILE_MAP_READ);
    let pages_kept = |p: &Probe| p.ctx.shared.borrow().mapped_files.views.values().any(|view| view.pages.is_some());
    assert!(!pages_kept(&p), "a read-only view keeps no hashes");
    p.unmap(v);
    p.close(m);
    assert!(!crate::win32::mapped_file::has_views(&p.ctx));
    p.close(h);
}

#[test]
fn a_page_hash_changes_with_any_word() {
    use super::hash;
    let page = vec![0u8; 4096];
    let base = hash(&page);
    for at in (0..4096).step_by(97) {
        let mut changed = page.clone();
        changed[at] = 1;
        assert_ne!(hash(&changed), base, "byte {at}");
    }
}


// #1401: a file's views share its pages; ReadFile, WriteFile and the end
// of a process meet them in any process.

/// A file of 0x2000 dots, a mapping of it that may be written and a
/// FILE_MAP_WRITE view: (the file's handle, the mapping, the view).
fn written_view(p: &mut Probe) -> (u64, u64, u64) {
    let h = p.open(RW);
    let (m, _) = p.mapping(h, PAGE_READWRITE, 0);
    let (v, _) = p.map(m, FILE_MAP_WRITE);
    assert_ne!(v, 0);
    (h, m, v)
}

#[test]
fn a_views_write_is_in_the_files_other_views_at_once() {
    for wide in [true, false] {
        let mut p = Probe::new("at-once", wide);
        p.make(0x2000);
        let (h, m, v) = written_view(&mut p);
        let (v2, _) = p.map(m, FILE_MAP_READ);
        let h2 = p.open(RW);
        let (m2, _) = p.mapping(h2, PAGE_READONLY, 0);
        let (v3, _) = p.map(m2, FILE_MAP_READ);
        p.poke(v, 0x10, b'V');
        p.poke(v, 0x1800, b'W');
        // No ReadFile, flush or new view between.
        assert_eq!((p.byte(v2, 0x10), p.byte(v3, 0x10), p.byte(v3, 0x1800)), ("56".into(), "56".into(), "57".into()), "wide {wide}");
        assert!(!p.m.program_write((v3 + 0x10) as u32, b"X"), "a read-only view's write faults");
        for view in [v, v2, v3] {
            p.unmap(view);
        }
        for handle in [m, m2, h, h2] {
            p.close(handle);
        }
        assert_eq!((p.host(0x10), p.host(0x1800)), (b'V', b'W'));
    }
}

#[test]
fn two_views_writing_two_bytes_of_one_page_both_reach_the_file() {
    let mut p = Probe::new("one-page", true);
    p.make(0x2000);
    let (h, m, v) = written_view(&mut p);
    let h2 = p.open(RW);
    let (m2, _) = p.mapping(h2, PAGE_READWRITE, 0);
    let (v2, _) = p.map(m2, FILE_MAP_WRITE);
    p.poke(v, 0x10, b'A');
    p.poke(v2, 0x20, b'B');
    p.unmap(v);
    p.unmap(v2);
    for handle in [m, m2, h, h2] {
        p.close(handle);
    }
    assert_eq!((p.host(0x10), p.host(0x20)), (b'A', b'B'), "the one written back last kept the other's byte");
}

#[test]
fn another_processs_views_and_reads_and_writes_meet_a_view_at_once() {
    let mut p = Probe::new("two-processes", true);
    p.make(0x2000);
    let (h, m, v) = written_view(&mut p);
    let mut other = p.process();
    let oh = other.open(RW);
    let (om, _) = other.mapping(oh, PAGE_READONLY, 0);
    let (ov, _) = other.map(om, FILE_MAP_READ);
    p.poke(v, 0x10, b'P');
    assert_eq!(other.byte(ov, 0x10), "50", "its view");
    assert_eq!(other.at(oh, 0x10), "50", "its ReadFile");
    other.put(oh, 0x1020, b'Q');
    assert_eq!((p.byte(v, 0x1020), other.byte(ov, 0x1020)), ("51".into(), "51".into()), "its WriteFile");
    p.unmap(v);
    p.close(m);
    p.close(h);
    other.unmap(ov);
    other.close(om);
    other.close(oh);
    assert_eq!((p.host(0x10), p.host(0x1020)), (b'P', b'Q'));
}

#[test]
fn the_c_runtimes_own_reads_and_writes_meet_the_views() {
    let mut p = Probe::new("crt", false);
    p.make(0x2000);
    let (h, m, v) = written_view(&mut p);
    p.poke(v, 0x10, b'C');
    p.seek(h, 0x10);
    // `_read` and `_write` go to these, not to ReadFile and WriteFile.
    assert_eq!(crate::win32::crt::read_file(&p.ctx, &mut p.m, h as u32, 1), Some(b"C".to_vec()));
    p.seek(h, 0x30);
    assert_eq!(crate::win32::crt::write_file(&p.ctx, &mut crate::win32::heap::NoGuestMemory, h as u32, b"D"), Some(1));
    assert_eq!(p.byte(v, 0x30), "44");
    p.unmap(v);
    p.close(m);
    p.close(h);
}

#[test]
fn nt_read_file_and_nt_write_file_meet_the_views() {
    let mut p = Probe::new("nt-io", true);
    p.make(0x2000);
    let (h, m, v) = written_view(&mut p);
    p.poke(v, 0x10, b'N');
    let nt = |p: &mut Probe, name: &str, offset: u64| {
        p.m.write_u64(HIGH, offset).unwrap();
        let import = ImportName::ByName(name.into());
        let args = [h, 0, 0, 0, u64::from(OUT), u64::from(BUF), 1, u64::from(HIGH), 0];
        let outcome = SystemCalls::call(&p.ctx, &mut p.m, "ntdll.dll", &import, &Args::from_wide(&args, p.wide), 0).unwrap();
        assert_eq!(outcome.wide.unwrap_or(u64::from(outcome.value)) as u32, 0, "{name}");
    };
    nt(&mut p, "NtReadFile", 0x10);
    assert_eq!(p.m.read_bytes(BUF, 1).unwrap(), b"N");
    p.m.write_bytes(BUF, b"O").unwrap();
    nt(&mut p, "NtWriteFile", 0x40);
    assert_eq!(p.byte(v, 0x40), "4f");
    p.unmap(v);
    p.close(m);
    p.close(h);
}

#[test]
fn what_a_view_wrote_is_in_the_file_however_its_process_ends() {
    for (how, from_outside) in [("crash", false), ("kill", true)] {
        let p = Probe::new(how, true);
        p.make(0x2000);
        let mut child = p.process();
        let (_, _, v) = written_view(&mut child);
        child.poke(v, 0x10, b'E');
        child.poke(v, 0x1010, b'F');
        assert_eq!(p.host(0x10), b'.', "{how}: not yet");
        end(&child, from_outside, 7);
        // On the host, read by no one in OTW first.
        assert_eq!((p.host(0x10), p.host(0x1010)), (b'E', b'F'), "{how}");
    }
}

#[test]
fn the_files_pages_go_with_its_last_view_and_are_read_again() {
    let mut p = Probe::new("last-view", true);
    p.make(0x2000);
    let (h, m, v) = written_view(&mut p);
    p.poke(v, 0x10, b'L');
    p.unmap(v);
    let mut contents = ::std::fs::read(&p.file).unwrap();
    assert_eq!(contents[0x10], b'L');
    contents[0x20] = b'H';
    ::std::fs::write(&p.file, &contents).unwrap();
    let (v, _) = p.map(m, FILE_MAP_WRITE);
    assert_eq!(p.byte(v, 0x20), "48", "what the host wrote meanwhile");
    p.unmap(v);
    p.close(m);
    p.close(h);
}

#[test]
fn a_copy_view_still_has_its_own_pages_beside_shared_ones() {
    let mut p = Probe::new("copy-beside", true);
    p.make(0x2000);
    let (h, m, v) = written_view(&mut p);
    let (c, _) = p.map(m, FILE_MAP_COPY);
    p.poke(c, 0x10, b'K');
    p.poke(v, 0x10, b'S');
    assert_eq!(p.byte(c, 0x10), "4b", "its own page");
    p.unmap(c);
    p.unmap(v);
    p.close(m);
    p.close(h);
    assert_eq!(p.host(0x10), b'S');
}

#[test]
fn a_read_only_mapping_made_from_a_read_only_handle_shares_pages_with_later_writers_and_leaves_nothing() {
    let mut p = Probe::new("ro-first-2991", true);
    p.make(0x2000);
    let old = p.age();

    // A read-only view alone neither writes the file on unmap/flush nor
    // keeps its shared piece after the last view goes.
    let h_ro = p.open(GENERIC_READ);
    let (m_ro, _) = p.mapping(h_ro, PAGE_READONLY, 0);
    let (v_ro, _) = p.map(m_ro, FILE_MAP_READ);
    let piece = p.m.views.get(&(v_ro as u32)).map(|(m, _, _)| ::std::sync::Arc::downgrade(m));
    assert!(piece.is_some(), "backed by the file's shared piece");
    assert_eq!(p.r("FlushViewOfFile", &[v_ro, 0]), "ok");
    p.unmap(v_ro);
    assert_eq!(piece.unwrap().strong_count(), 0, "the piece goes with its last view");
    assert_eq!(p.changed(old), "same", "unmapping a read-only view leaves the file's time alone");

    // Mapped again, then both the file handle and the mapping closed while
    // the read-only view stays.
    let (v_ro, _) = p.map(m_ro, FILE_MAP_READ);
    let piece = ::std::sync::Arc::downgrade(&p.m.views[&(v_ro as u32)].0);
    p.close(h_ro);
    p.close(m_ro);

    // Another process writes through the C runtime's `write_file` (`_write`)
    // and then through a writable mapping made after the read-only one:
    // the read-only view sees each at once, and the writable view's store
    // reaches the file even though the cache started from a read-only handle.
    let mut writer = p.process();
    let h_rw = writer.open(RW);
    writer.seek(h_rw, 0x30);
    assert_eq!(crate::win32::crt::write_file(&writer.ctx, &mut crate::win32::heap::NoGuestMemory, h_rw as u32, b"C"), Some(1));
    assert_eq!(p.byte(v_ro, 0x30), "43", "the C runtime's write in the read-only view");

    let (m_wc, _) = writer.mapping(h_rw, PAGE_WRITECOPY, 0);
    let (v_copy, _) = writer.map(m_wc, FILE_MAP_COPY);
    assert!(writer.m.program_write((v_copy + 0x20) as u32, b"K"), "copy-on-write allows a guest write");
    assert_eq!(p.byte(v_ro, 0x20), "2e", "copy-on-write stays private");

    let (m_rw, _) = writer.mapping(h_rw, PAGE_READWRITE, 0);
    let (v_rw, _) = writer.map(m_rw, FILE_MAP_WRITE);
    writer.poke(v_rw, 0x20, b'L');
    assert_eq!(p.byte(v_ro, 0x20), "4c", "the later writable view's store in the read-only view");
    assert_eq!(writer.byte(v_copy, 0x20), "4b", "the copy view keeps its written page");
    assert!(!p.m.program_write((v_ro + 0x20) as u32, b"X"), "the read-only view still faults on a guest write");
    assert_eq!(p.byte(v_ro, 0x20), "4c");

    writer.unmap(v_rw);
    writer.unmap(v_copy);
    writer.close(m_rw);
    writer.close(m_wc);
    writer.close(h_rw);
    assert_eq!(p.host(0x20), b'L', "written back to disk despite starting from a read-only file handle");
    assert_eq!(p.host(0x30), b'C');
    assert!(piece.strong_count() > 0, "the read-only view still holds the piece");
    p.unmap(v_ro);
    assert_eq!(piece.strong_count(), 0, "all views gone: the piece is freed");
}

#[cfg(feature = "emulator")]
#[test]
fn a_guest_cpu_reads_what_is_written_to_a_read_only_views_file_and_faults_on_its_own_store() {
    use crate::kernel::memory::PageAccess;
    use crate::kernel::space::AddressSpace;
    use unicorn_engine::{unicorn_const::{uc_error, Arch, Mode}, RegisterX86 as Reg, Unicorn};

    let mut p = Probe::new("cpu-ro-2991", true);
    p.make(0x2000);
    let h = p.open(GENERIC_READ);
    let (m_ro, _) = p.mapping(h, PAGE_READONLY, 0);
    let (v_ro, _) = p.map(m_ro, FILE_MAP_READ);
    let (piece, offset, size) = p.m.views[&(v_ro as u32)].clone();
    assert_eq!(p.m.access_at(v_ro as u32), PageAccess::ReadOnly);

    let space = AddressSpace::new();
    let mut uc = Unicorn::new(Arch::X86, Mode::MODE_64).unwrap();
    let mut cursor = space.attach(&mut uc);
    const CODE: u64 = 0x1_0000;
    assert!(space.map(&mut uc, &mut cursor, CODE, 0x1000));
    assert!(space.map_memory(&mut uc, &mut cursor, v_ro, u64::from(size), piece, offset));
    assert!(space.set_access(&mut uc, &mut cursor, v_ro, u64::from(size), PageAccess::ReadOnly));
    // `movzx eax, byte ptr [rcx]; hlt` at CODE, `mov byte ptr [rcx], 'Z'; hlt` at CODE + 0x10.
    uc.mem_write(CODE, &[0x0F, 0xB6, 0x01, 0xF4]).unwrap();
    uc.mem_write(CODE + 0x10, &[0xC6, 0x01, b'Z', 0xF4]).unwrap();
    uc.reg_write(Reg::RCX, v_ro + 0x1234).unwrap();

    let cpu_read = |uc: &mut Unicorn<'_, ()>| {
        uc.emu_start(CODE, CODE + 3, 0, 10).unwrap();
        uc.reg_read(Reg::RAX).unwrap() as u8
    };
    assert_eq!(cpu_read(&mut uc), b'.');

    let mut other = p.process();
    let oh = other.open(RW);
    other.put(oh, 0x1234, b'W');
    assert_eq!(cpu_read(&mut uc), b'W', "guest CPU sees another process's WriteFile at once");

    let (om, _) = other.mapping(oh, PAGE_READWRITE, 0);
    let (ov, _) = other.map(om, FILE_MAP_WRITE);
    other.poke(ov, 0x1234, b'V');
    assert_eq!(cpu_read(&mut uc), b'V', "guest CPU sees a later writable view's store at once");

    assert_eq!(uc.emu_start(CODE + 0x10, CODE + 0x13, 0, 10), Err(uc_error::WRITE_PROT), "guest store to FILE_MAP_READ faults");
    assert_eq!(cpu_read(&mut uc), b'V', "the shared piece is untouched by the faulting store");

    space.detach(cursor);
    other.unmap(ov);
    other.close(om);
    other.close(oh);
    p.unmap(v_ro);
    p.close(m_ro);
    p.close(h);
}
