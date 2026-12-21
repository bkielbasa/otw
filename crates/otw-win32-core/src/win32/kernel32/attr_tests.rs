//! Tests of the attributes CreateFile gives a file it makes or empties,
//! and of what SetFileAttributes keeps: `attr1242.c`'s steps, made by a
//! 32-bit and a 64-bit process of the test's own, print what the program
//! printed on Windows Server 2025 and 2022 (x64 and x86 builds alike,
//! #1242).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use crate::win32::GuestMemory;
use ::std::fmt::Write;

/// `scripts/windows-oracle/attr1242.c`'s output (runs in its notes).
const WINDOWS: &str = include_str!("../testdata/attr1242-windows.txt");

const FILE0: &str = "C:\\Attr1242Dir\\target.data";
const TEMPLATE: &str = "C:\\Attr1242Dir\\template.data";

const GENERIC_READ: u32 = 0x8000_0000;
const GENERIC_WRITE: u32 = 0x4000_0000;
const FILE_READ_ATTRIBUTES: u32 = 0x80;
const RW: u32 = GENERIC_READ | GENERIC_WRITE;
const ALL: u32 = 7;
const CREATE_NEW: u32 = 1;
const CREATE_ALWAYS: u32 = 2;
const OPEN_EXISTING: u32 = 3;
const OPEN_ALWAYS: u32 = 4;
const TRUNCATE_EXISTING: u32 = 5;
const INVALID: u32 = u32::MAX;

/// Where things are in the process's memory.
const OUT: u32 = 0x2C00;
const INFO: u32 = 0x3000;
const DATA: u32 = 0x4000;

/// `attr1242.c`'s tables.
const GIVEN: [u32; 32] = [
    0, 0x1, 0x2, 0x4, 0x20, 0x80, 0x100, 0x2000, 0x3, 0x6, 0x81, 0x82, 0x180, 0x102, 0x2001, 0x127, 0x2127, 0x10, 0x40, 0x200, 0x400, 0x800, 0x1000, 0x4000, 0x8000, 0x10000, 0x20000,
    0x40000, 0x400000, 0x0800_0002, 0x1000_0101, 0x8000_0001,
];
const BEFORE: [u32; 10] = [0x80, 0x20, 0x2, 0x4, 0x6, 0x1, 0x100, 0x2000, 0x23, 0x2106];
const AGAIN: [u32; 9] = [0, 0x80, 0x2, 0x4, 0x6, 0x1, 0x100, 0x2000, 0x27];
const EXISTING: [u32; 4] = [CREATE_ALWAYS, TRUNCATE_EXISTING, OPEN_ALWAYS, OPEN_EXISTING];
const CREATING: [u32; 3] = [CREATE_NEW, CREATE_ALWAYS, OPEN_ALWAYS];

/// A process of the test's own (`x64`: 64-bit).
struct Process {
    ctx: crate::win32::ApiContext,
    m: crate::win32::nt6::testing::Sparse,
    x64: bool,
}

/// `attr1242.c`'s %#lx: 0 bare, else 0x-prefixed.
fn hex(value: u32) -> String {
    if value == 0 {
        "0".into()
    } else {
        format!("{value:#x}")
    }
}

fn disposition(d: u32) -> &'static str {
    match d {
        CREATE_NEW => "CREATE_NEW",
        CREATE_ALWAYS => "CREATE_ALWAYS",
        OPEN_EXISTING => "OPEN_EXISTING",
        OPEN_ALWAYS => "OPEN_ALWAYS",
        TRUNCATE_EXISTING => "TRUNCATE_EXISTING",
        _ => "?",
    }
}

impl Process {
    fn new(x64: bool) -> Self {
        let ctx = crate::win32::ApiContext::default();
        ctx.shared.borrow_mut().x64 = x64;
        Self { ctx, m: crate::win32::nt6::testing::Sparse::new(if x64 { 8 } else { 4 }), x64 }
    }

    /// `text` as a C string in memory: its address (one place per path).
    fn text(&mut self, text: &str) -> u64 {
        let slot = [FILE0, TEMPLATE].iter().position(|p| *p == text).expect("a path of the probe's");
        let at = 0x1_0000 + 0x400 * slot as u32;
        self.m.write_bytes(at, &[text.as_bytes(), &[0]].concat()).unwrap();
        u64::from(at)
    }

    /// KERNEL32's `name`: its value (a handle of -1 as u32::MAX) and last
    /// error.
    fn call(&mut self, name: &str, args: &[u64]) -> (u32, u32) {
        use crate::kernel::syscall::{Args, SystemCalls};
        self.ctx.shared.borrow_mut().last_error = 0;
        let name_ = crate::win32::ImportName::ByName(name.into());
        let value = SystemCalls::call(&self.ctx, &mut self.m, "KERNEL32.dll", &name_, &Args::from_wide(args, self.x64), 0).unwrap_or_else(|| panic!("{name}")).value;
        (value as u32, self.ctx.shared.borrow().last_error)
    }

    /// "ok" or "err N", as `attr1242.c`'s res prints a BOOL.
    fn res(&mut self, name: &str, args: &[u64]) -> String {
        match self.call(name, args) {
            (0, code) => format!("err {code}"),
            _ => "ok".into(),
        }
    }

    /// CreateFileA: the handle and its last error.
    fn open(&mut self, path: &str, access: u32, disposition: u32, flags: u32, template: u32) -> (u32, u32) {
        let path = self.text(path);
        self.call("CreateFileA", &[path, access.into(), ALL.into(), 0, disposition.into(), flags.into(), template.into()])
    }

    fn close(&mut self, handle: u32) {
        self.call("CloseHandle", &[handle.into()]);
    }

    fn attributes(&mut self, path: &str) -> u32 {
        let at = self.text(path);
        self.call("GetFileAttributesA", &[at]).0
    }

    /// `attr1242.c`'s wipe.
    fn wipe(&mut self, path: &str) {
        let at = self.text(path);
        self.call("SetFileAttributesA", &[at, 0x80]);
        self.call("DeleteFileA", &[at]);
    }

    /// `attr1242.c`'s make: 64 bytes of 'x', made anew, given `attributes`.
    fn make(&mut self, path: &str, attributes: u32) {
        self.wipe(path);
        let (h, _) = self.open(path, GENERIC_WRITE, CREATE_NEW, 0, 0);
        self.m.write_bytes(DATA, &[b'x'; 64]).unwrap();
        assert_eq!(self.res("WriteFile", &[h.into(), DATA.into(), 64, u64::from(OUT), 0]), "ok");
        self.close(h);
        let at = self.text(path);
        self.call("SetFileAttributesA", &[at, attributes.into()]);
    }

    /// `attr1242.c`'s name: GetFileAttributesEx of the name.
    fn name(&mut self, label: &str, path: &str) -> String {
        // (GetFileAttributesEx is the W function alone.)
        let at = 0x1_8000;
        let wide: Vec<u8> = path.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect();
        self.m.write_bytes(at, &wide).unwrap();
        match self.call("GetFileAttributesExW", &[at.into(), 0, INFO.into()]) {
            (0, code) => format!(", {label} gone {code}"),
            _ => {
                let attributes = self.m.read_u32(INFO).unwrap();
                let mut text = format!(", {label} {}", hex(attributes));
                if label == "closed" {
                    write!(text, ", size {}", self.m.read_u32(INFO + 32).unwrap()).unwrap();
                }
                text
            }
        }
    }

    /// `attr1242.c`'s report of an open (`opened`: CreateFileA's handle
    /// and error).
    fn report(&mut self, (h, error): (u32, u32), path: &str) -> String {
        let mut out = String::new();
        if h == INVALID {
            write!(out, "err {error}").unwrap();
        } else {
            write!(out, "ok (error {error})").unwrap();
            match self.call("GetFileInformationByHandle", &[h.into(), INFO.into()]) {
                (0, code) => write!(out, ", handle err {code}").unwrap(),
                _ => write!(out, ", handle {}", hex(self.m.read_u32(INFO).unwrap())).unwrap(),
            }
            out += &self.name("name", path);
            self.close(h);
        }
        out += &self.name("closed", path);
        out + "\n"
    }

    /// `attr1242.c`'s templated.
    fn templated(&mut self, label: &str, access: u32, d: u32, attributes: u32, there: bool) -> String {
        let (t, terror) = self.open(TEMPLATE, access, OPEN_EXISTING, 0, 0);
        let mut out = format!("template {label} {} {}{}: ", disposition(d), hex(attributes), if there { " over a file" } else { "" });
        if t == INVALID {
            return out + &format!("template err {terror}\n");
        }
        if there {
            self.make(FILE0, 0x80);
        } else {
            self.wipe(FILE0);
        }
        let opened = self.open(FILE0, RW, d, attributes, t);
        out += &self.report(opened, FILE0);
        self.close(t);
        self.wipe(FILE0);
        out
    }
}

/// All of `attr1242.c`'s steps, as it prints them.
fn attr1242(me: &mut Process) -> String {
    let mut out = String::new();
    me.wipe(FILE0);
    me.wipe(TEMPLATE);

    out += "# a new file\n";
    for given in GIVEN {
        for d in CREATING {
            me.wipe(FILE0);
            write!(out, "new {} {}: ", disposition(d), hex(given)).unwrap();
            let opened = me.open(FILE0, RW, d, given, 0);
            out += &me.report(opened, FILE0);
            me.wipe(FILE0);
        }
    }

    out += "# a file that is there (64 bytes)\n";
    for before in BEFORE {
        for d in EXISTING {
            for again in AGAIN {
                me.make(FILE0, before);
                let now = me.attributes(FILE0);
                write!(out, "there {} {} {}: ", hex(now), disposition(d), hex(again)).unwrap();
                let opened = me.open(FILE0, RW, d, again, 0);
                out += &me.report(opened, FILE0);
                me.wipe(FILE0);
            }
        }
    }

    out += "# the same, opened for reading only\n";
    for before in BEFORE {
        for (d, given) in [(CREATE_ALWAYS, 0x2), (TRUNCATE_EXISTING, 0)] {
            me.make(FILE0, before);
            let now = me.attributes(FILE0);
            write!(out, "there {} read {} {}: ", hex(now), disposition(d), hex(given)).unwrap();
            let opened = me.open(FILE0, GENERIC_READ, d, given, 0);
            out += &me.report(opened, FILE0);
        }
        me.wipe(FILE0);
    }

    out += "# a template handle (template.data: read-only, hidden, temporary, not content indexed)\n";
    me.make(TEMPLATE, 0x2103);
    writeln!(out, "template is {}", hex(me.attributes(TEMPLATE))).unwrap();
    out += &me.templated("read", GENERIC_READ, CREATE_NEW, 0, false);
    out += &me.templated("read", GENERIC_READ, CREATE_NEW, 0x4, false);
    out += &me.templated("read", GENERIC_READ, CREATE_NEW, 0x80, false);
    out += &me.templated("read", GENERIC_READ, CREATE_ALWAYS, 0, false);
    out += &me.templated("read", GENERIC_READ, CREATE_ALWAYS, 0, true);
    out += &me.templated("read", GENERIC_READ, CREATE_ALWAYS, 0x4, true);
    out += &me.templated("read", GENERIC_READ, OPEN_ALWAYS, 0, false);
    out += &me.templated("read", GENERIC_READ, OPEN_ALWAYS, 0, true);
    out += &me.templated("read", GENERIC_READ, OPEN_EXISTING, 0, true);
    out += &me.templated("read", GENERIC_READ, TRUNCATE_EXISTING, 0, true);
    out += &me.templated("attributes", FILE_READ_ATTRIBUTES, CREATE_NEW, 0, false);
    out += &me.templated("none", 0, CREATE_NEW, 0, false);
    out += &me.templated("write", GENERIC_WRITE | FILE_READ_ATTRIBUTES, CREATE_NEW, 0, false);
    me.wipe(FILE0);
    out += "template bad CREATE_NEW 0: ";
    let opened = me.open(FILE0, RW, CREATE_NEW, 0, 0x1234);
    out += &me.report(opened, FILE0);
    me.wipe(FILE0);
    me.wipe(TEMPLATE);

    out += "# a read-only file made for writing\n";
    me.wipe(FILE0);
    let (h, error) = me.open(FILE0, RW, CREATE_NEW, 1, 0);
    out += &if h == INVALID { format!("create err {error}") } else { "create ok".into() };
    me.m.write_bytes(DATA, b"abcd").unwrap();
    write!(out, ", write {}", me.res("WriteFile", &[h.into(), DATA.into(), 4, u64::from(OUT), 0])).unwrap();
    write!(out, ", set end {}", me.res("SetEndOfFile", &[h.into()])).unwrap();
    let (w, error) = me.open(FILE0, GENERIC_WRITE, OPEN_EXISTING, 0, 0);
    write!(out, ", another open for writing {}", if w == INVALID { format!("err {error}") } else { "ok".into() }).unwrap();
    me.close(w);
    let at = me.text(FILE0);
    write!(out, ", DeleteFile {}", me.res("DeleteFileA", &[at])).unwrap();
    me.close(h);
    out += &me.name("closed", FILE0);
    out += "\n";
    me.wipe(FILE0);

    out += "# SetFileAttributes on a file made plainly\n";
    for given in GIVEN {
        me.make(FILE0, 0x80);
        let at = me.text(FILE0);
        write!(out, "set {}: {}", hex(given), me.res("SetFileAttributesA", &[at, given.into()])).unwrap();
        out += &me.name("closed", FILE0);
        out += "\n";
        me.wipe(FILE0);
    }
    out
}

/// What OTW prints where Windows does otherwise, on purpose: a file made
/// with FILE_ATTRIBUTE_ENCRYPTED is encrypted on Windows (and says so);
/// OTW has no encryption, and the file is a plain one.
fn otw_expects(windows: &str) -> String {
    if windows.starts_with("new ") && windows.contains(" 0x4000: ") {
        windows.replace("0x4020", "0x20")
    } else {
        windows.to_string()
    }
}

/// `attr1242.c`'s run in a process of `x64`, against Windows' output,
/// line by line (the first that differs named).
fn replay(x64: bool) {
    let drive = crate::win32::crt::TestDir::drive(if x64 { "attr1242-64" } else { "attr1242-32" });
    ::std::fs::create_dir_all(drive.join("Attr1242Dir")).unwrap();
    let mut me = Process::new(x64);
    let out = attr1242(&mut me);
    for (n, (otw, windows)) in out.lines().zip(WINDOWS.lines()).enumerate() {
        assert_eq!(otw, otw_expects(windows), "line {}", n + 1);
    }
    assert_eq!(out.lines().count(), WINDOWS.lines().count());
}

#[test]
fn created_files_attributes_in_a_32_bit_process_as_on_windows() {
    replay(false);
}

#[test]
fn created_files_attributes_in_a_64_bit_process_as_on_windows() {
    replay(true);
}

/// `fileattr::created`'s rule alone: a new file gets what it is given
/// (less not content indexed and no scrub data) and archive; CREATE_ALWAYS
/// adds to what the file had and needs its hidden and system given;
/// TRUNCATE_EXISTING adds archive; a read-only file is not replaced.
#[test]
fn the_attributes_create_file_leaves() {
    use crate::win32::fileattr::created;
    assert_eq!(created(0, None, true), Ok(0x20));
    assert_eq!(created(0x80, None, false), Ok(0x20));
    assert_eq!(created(0x2_3127 | 0x0800_0000, None, true), Ok(0x1127));
    assert_eq!(created(0x2, Some(0x2106), true), Err(5), "system not given");
    assert_eq!(created(0x6, Some(0x2106), true), Ok(0x2126));
    assert_eq!(created(0x6, Some(0x21), true), Err(5), "read-only");
    assert_eq!(created(0x1, Some(0x2106), false), Ok(0x2126), "truncated: nothing given added");
    assert_eq!(created(0, Some(0x80), false), Ok(0x20));
}
