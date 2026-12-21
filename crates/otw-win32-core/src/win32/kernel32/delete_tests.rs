//! Tests of CreateFile's FILE_FLAG_DELETE_ON_CLOSE: `delete1241.c`'s
//! steps, made by a 32-bit and a 64-bit process of the test's own, print
//! what the program printed on Windows Server 2025 and 2022 (x64 and x86
//! builds alike, #1241).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use crate::win32::GuestMemory;
use ::std::fmt::Write;

/// `scripts/windows-oracle/delete1241.c`'s output (runs in its notes).
const WINDOWS: &str = include_str!("../testdata/delete1241-windows.txt");

const FILE0: &str = "C:\\Delete1241Dir\\target.data";
const MOVED: &str = "C:\\Delete1241Dir\\moved.data";
const SUB: &str = "C:\\Delete1241Dir\\sub";
const SUBFILE: &str = "C:\\Delete1241Dir\\sub\\inner.data";

const GENERIC_READ: u32 = 0x8000_0000;
const GENERIC_WRITE: u32 = 0x4000_0000;
const GENERIC_ALL: u32 = 0x1000_0000;
const MAXIMUM_ALLOWED: u32 = 0x0200_0000;
const DELETE: u32 = 0x0001_0000;
const FILE_READ_ATTRIBUTES: u32 = 0x80;
const ALL: u32 = 7;
const RW: u32 = 3;
const DOC: u32 = 0x0400_0000;
const BACKUP: u32 = 0x0200_0000;
const CREATE_NEW: u32 = 1;
const CREATE_ALWAYS: u32 = 2;
const OPEN_EXISTING: u32 = 3;
const OPEN_ALWAYS: u32 = 4;
const INVALID: u32 = u32::MAX;

/// Where things are in the process's memory.
const SA: u32 = 0x2E00;
const OUT: u32 = 0x2C00;
const INFO: u32 = 0x3000;
const FIND: u32 = 0x3400;
const DATA: u32 = 0x4000;

/// A process of the test's own (`x64`: 64-bit), and its child.
struct Process {
    ctx: crate::win32::ApiContext,
    m: crate::win32::nt6::testing::Sparse,
    x64: bool,
}

impl Process {
    fn new(x64: bool) -> Self {
        let ctx = crate::win32::ApiContext::default();
        ctx.shared.borrow_mut().x64 = x64;
        Self { ctx, m: crate::win32::nt6::testing::Sparse::new(if x64 { 8 } else { 4 }), x64 }
    }

    /// `text` as a C string in memory: its address (one place per path).
    fn text(&mut self, text: &str) -> u64 {
        let slot = [FILE0, MOVED, SUB, SUBFILE].iter().position(|p| *p == text).expect("a path of the probe's");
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

    /// "ok" or "err N", as `delete1241.c`'s res prints a BOOL.
    fn res(&mut self, name: &str, args: &[u64]) -> String {
        match self.call(name, args) {
            (0, code) => format!("err {code}"),
            _ => "ok".into(),
        }
    }

    /// CreateFileA; `sa`: an inheritable SECURITY_ATTRIBUTES. The handle
    /// and "ok" or "err N".
    fn open(&mut self, path: &str, access: u32, share: u32, disposition: u32, flags: u32, sa: bool) -> (u32, String) {
        let path = self.text(path);
        let sa = if sa {
            let ptr = self.m.ptr_size();
            self.m.write_u32(SA, 3 * ptr).unwrap();
            self.m.write_ptr(SA + ptr, 0).unwrap();
            self.m.write_u32(SA + 2 * ptr, 1).unwrap();
            u64::from(SA)
        } else {
            0
        };
        match self.call("CreateFileA", &[path, access.into(), share.into(), sa, disposition.into(), flags.into(), 0]) {
            (INVALID, code) => (INVALID, format!("err {code}")),
            (handle, _) => (handle, "ok".into()),
        }
    }

    fn close(&mut self, handle: u32) -> String {
        self.res("CloseHandle", &[handle.into()])
    }

    /// `delete1241.c`'s make: 64 bytes of 'x', made anew.
    fn make(&mut self, path: &str) {
        let at = self.text(path);
        self.call("SetFileAttributesA", &[at, 0x80]);
        let (h, _) = self.open(path, GENERIC_WRITE, 0, CREATE_ALWAYS, 0, false);
        self.m.write_bytes(DATA, &[b'x'; 64]).unwrap();
        assert_eq!(self.res("WriteFile", &[h.into(), DATA.into(), 64, u64::from(OUT), 0]), "ok");
        self.close(h);
    }

    fn delete(&mut self, path: &str) -> String {
        let at = self.text(path);
        self.res("DeleteFileA", &[at])
    }

    /// `delete1241.c`'s there.
    fn there(&mut self, when: &str, path: &str) -> String {
        let at = self.text(path);
        match self.call("GetFileAttributesA", &[at]) {
            (INVALID, code) => format!("  {when}: gone {code}\n"),
            _ => format!("  {when}: there\n"),
        }
    }

    /// `delete1241.c`'s pending: FileStandardInfo of `handle`.
    fn pending(&mut self, which: &str, handle: u32) -> String {
        self.m.write_bytes(INFO, &[0xCC; 24]).unwrap();
        match self.call("GetFileInformationByHandleEx", &[handle.into(), 1, INFO.into(), 24]) {
            (0, code) => format!("  {which}: FileStandardInfo err {code}\n"),
            _ => {
                let size = self.m.read_u32(INFO + 8).unwrap();
                let links = self.m.read_u32(INFO + 16).unwrap();
                let pending = self.m.read_bytes(INFO + 20, 1).unwrap()[0];
                format!("  {which}: FileStandardInfo ok, DeletePending {pending}, links {links}, size {size}\n")
            }
        }
    }

    /// `delete1241.c`'s tries: what others may do with FILE0 now.
    fn tries(&mut self, when: &str, mutate: bool) -> String {
        let mut out = format!("  {when}:");
        for (what, access, share) in [("open read sharing all", GENERIC_READ, ALL), ("sharing read+write", GENERIC_READ, RW), ("attributes", FILE_READ_ATTRIBUTES, 0)] {
            let (h, res) = self.open(FILE0, access, share, OPEN_EXISTING, 0, false);
            write!(out, " {what} {res},").unwrap();
            self.close(h);
        }
        let at = self.text(FILE0);
        let found = match self.call("FindFirstFileA", &[at, FIND.into()]) {
            (INVALID, code) => format!("err {code}"),
            (h, _) => {
                self.res("FindClose", &[h.into()]);
                "ok".into()
            }
        };
        write!(out, " FindFirstFile {found},").unwrap();
        let (h, res) = self.open(FILE0, GENERIC_WRITE, ALL, CREATE_NEW, 0, false);
        write!(out, " CREATE_NEW {res},").unwrap();
        self.close(h);
        if !mutate {
            return out + "\n";
        }
        let (from, to) = (self.text(FILE0), self.text(MOVED));
        let moved = self.res("MoveFileA", &[from, to]);
        write!(out, " MoveFile {moved}").unwrap();
        if moved == "ok" {
            let back = self.res("MoveFileA", &[to, from]);
            write!(out, " (back {back})").unwrap();
        }
        let deleted = self.delete(FILE0);
        writeln!(out, ", DeleteFile {deleted}").unwrap();
        out
    }

    /// `delete1241.c`'s recreate: CREATE_ALWAYS sharing all, closed.
    fn recreate(&mut self, when: &str) -> String {
        let (h, res) = self.open(FILE0, GENERIC_WRITE, ALL, CREATE_ALWAYS, 0, false);
        let error = self.ctx.shared.borrow().last_error;
        self.close(h);
        format!("  {when}: CREATE_ALWAYS {res} (error {error})\n")
    }

    /// `delete1241.c`'s access_case.
    fn access_case(&mut self, what: &str, access: u32, share: u32, disposition: u32, exists: bool) -> String {
        self.delete(FILE0);
        if exists {
            self.make(FILE0);
        }
        let (h, res) = self.open(FILE0, access, share, disposition, DOC, false);
        let mut out = format!("open {what:<48} {res}\n");
        if h != INVALID {
            out += &self.pending("open", h);
            out += &self.there("open", FILE0);
            self.close(h);
        }
        out + &self.there("closed", FILE0)
    }

    /// `delete1241.c`'s second_case.
    #[allow(clippy::too_many_arguments)]
    fn second_case(&mut self, what: &str, share1: u32, access2: u32, share2: u32, before: bool, flag2: bool, delete_first: bool) -> String {
        self.delete(FILE0);
        self.make(FILE0);
        let mut out = format!("second {what}\n");
        let flags2 = if flag2 { DOC } else { 0 };
        let mut second = INVALID;
        if before {
            let (h, res) = self.open(FILE0, access2, share2, OPEN_EXISTING, flags2, false);
            second = h;
            writeln!(out, "  second open {res}").unwrap();
        }
        let (first, res) = self.open(FILE0, GENERIC_READ | DELETE, share1, OPEN_EXISTING, DOC, false);
        writeln!(out, "  first open {res}").unwrap();
        if !before {
            let (h, res) = self.open(FILE0, access2, share2, OPEN_EXISTING, flags2, false);
            second = h;
            writeln!(out, "  second open {res}").unwrap();
        }
        if first == INVALID || second == INVALID {
            for h in [first, second].into_iter().filter(|&h| h != INVALID) {
                self.close(h);
            }
            return out + &self.there("closed", FILE0);
        }
        out += &self.pending("first", first);
        out += &self.pending("second", second);
        out += &self.tries("both open", delete_first);
        writeln!(out, "  first close {}", self.close(first)).unwrap();
        out += &self.there("first closed", FILE0);
        out += &self.pending("second", second);
        out += &self.tries("first closed", true);
        out += &self.recreate("first closed");
        writeln!(out, "  second close {}", self.close(second)).unwrap();
        out += &self.there("second closed", FILE0);
        out += &self.recreate("second closed");
        out + &self.there("after", FILE0)
    }

    /// DuplicateHandle of `handle` in this process, the same access.
    fn duplicate(&mut self, handle: u32) -> (u32, String) {
        let me = if self.x64 { u64::MAX } else { u64::from(u32::MAX) };
        let res = self.res("DuplicateHandle", &[me, handle.into(), me, OUT.into(), 0, 0, 2]);
        (self.m.read_ptr(OUT).unwrap() as u32, res)
    }

    /// The child `delete1241 child`, inheriting.
    fn start(&self) -> Process {
        let options = crate::win32::LaunchOptions { inherit: true, ..Default::default() };
        let mut started = crate::win32::spawn::prepare(&self.ctx, b"C:\\DELETE1241.EXE", b"DELETE1241.EXE child", b"", options, true);
        let ctx = crate::win32::ApiContext { shared: started.state(), ..Default::default() };
        ctx.shared.borrow_mut().x64 = self.x64;
        Process { ctx, m: crate::win32::nt6::testing::Sparse::new(if self.x64 { 8 } else { 4 }), x64: self.x64 }
    }

    /// The process ended: its handles are closed.
    fn end(&self) {
        let pid = self.ctx.shared.borrow().pid;
        crate::win32::kobj::with(|k| k.close_all(pid));
    }

    /// SetFileInformationByHandle(FileDispositionInfo) of `handle`.
    fn disposition(&mut self, handle: u32, delete: bool) -> String {
        self.m.write_bytes(INFO, &[u8::from(delete)]).unwrap();
        self.res("SetFileInformationByHandle", &[handle.into(), 4, INFO.into(), 1])
    }
}

/// All of `delete1241.c`'s steps, as it prints them.
fn delete1241(me: &mut Process) -> String {
    let mut out = String::new();
    let access_cases: [(&str, u32, u32, u32, bool); 19] = [
        ("GENERIC_READ|DELETE sharing all", GENERIC_READ | DELETE, ALL, OPEN_EXISTING, true),
        ("GENERIC_READ sharing all", GENERIC_READ, ALL, OPEN_EXISTING, true),
        ("GENERIC_WRITE sharing all", GENERIC_WRITE, ALL, OPEN_EXISTING, true),
        ("GENERIC_READ|GENERIC_WRITE sharing all", GENERIC_READ | GENERIC_WRITE, ALL, OPEN_EXISTING, true),
        ("GENERIC_ALL sharing all", GENERIC_ALL, ALL, OPEN_EXISTING, true),
        ("DELETE sharing nothing", DELETE, 0, OPEN_EXISTING, true),
        ("FILE_READ_ATTRIBUTES sharing all", FILE_READ_ATTRIBUTES, ALL, OPEN_EXISTING, true),
        ("0 sharing all", 0, ALL, OPEN_EXISTING, true),
        ("MAXIMUM_ALLOWED sharing all", MAXIMUM_ALLOWED, ALL, OPEN_EXISTING, true),
        ("GENERIC_READ|DELETE sharing read+write", GENERIC_READ | DELETE, RW, OPEN_EXISTING, true),
        ("GENERIC_READ|DELETE sharing read", GENERIC_READ | DELETE, 1, OPEN_EXISTING, true),
        ("GENERIC_READ|DELETE sharing nothing", GENERIC_READ | DELETE, 0, OPEN_EXISTING, true),
        ("GENERIC_READ|GENERIC_WRITE|DELETE CREATE_NEW (new)", GENERIC_READ | GENERIC_WRITE | DELETE, 5, CREATE_NEW, false),
        ("GENERIC_READ|GENERIC_WRITE|DELETE CREATE_ALWAYS (new)", GENERIC_READ | GENERIC_WRITE | DELETE, 0, CREATE_ALWAYS, false),
        ("GENERIC_READ|GENERIC_WRITE|DELETE CREATE_ALWAYS (there)", GENERIC_READ | GENERIC_WRITE | DELETE, 0, CREATE_ALWAYS, true),
        ("GENERIC_READ|GENERIC_WRITE|DELETE OPEN_ALWAYS (new)", GENERIC_READ | GENERIC_WRITE | DELETE, 0, OPEN_ALWAYS, false),
        ("GENERIC_READ|GENERIC_WRITE|DELETE CREATE_NEW (there)", GENERIC_READ | GENERIC_WRITE | DELETE, 0, CREATE_NEW, true),
        ("GENERIC_READ|GENERIC_WRITE CREATE_ALWAYS (new)", GENERIC_READ | GENERIC_WRITE, 0, CREATE_ALWAYS, false),
        ("GENERIC_READ|DELETE OPEN_EXISTING (not there)", GENERIC_READ | DELETE, ALL, OPEN_EXISTING, false),
    ];
    for (what, access, share, disposition, exists) in access_cases {
        out += &me.access_case(what, access, share, disposition, exists);
    }

    out += &me.second_case("after, GENERIC_READ sharing read+write", ALL, GENERIC_READ, RW, false, false, false);
    out += &me.second_case("after, GENERIC_READ sharing all", ALL, GENERIC_READ, ALL, false, false, false);
    out += &me.second_case("after, attributes sharing nothing", ALL, FILE_READ_ATTRIBUTES, 0, false, false, false);
    out += &me.second_case("after, GENERIC_READ sharing all, first sharing read+write", RW, GENERIC_READ, ALL, false, false, false);
    out += &me.second_case("after, GENERIC_READ|DELETE sharing all, flag too", ALL, GENERIC_READ | DELETE, ALL, false, true, false);
    out += &me.second_case("after, GENERIC_READ sharing all, DeleteFile while both open", ALL, GENERIC_READ, ALL, false, false, true);
    out += &me.second_case("after, GENERIC_READ|DELETE sharing all, flag too, DeleteFile while both open", ALL, GENERIC_READ | DELETE, ALL, false, true, true);
    out += &me.second_case("before, GENERIC_READ sharing read+write", ALL, GENERIC_READ, RW, true, false, false);
    out += &me.second_case("before, GENERIC_READ sharing all", ALL, GENERIC_READ, ALL, true, false, false);
    out += &me.second_case("before, GENERIC_WRITE sharing all, first sharing read", 1, GENERIC_WRITE, ALL, true, false, false);

    // A duplicate of the handle.
    out += "duplicate\n";
    me.make(FILE0);
    let (h, res) = me.open(FILE0, GENERIC_READ | DELETE, ALL, OPEN_EXISTING, DOC, false);
    writeln!(out, "  open {res}").unwrap();
    let (copy, res) = me.duplicate(h);
    writeln!(out, "  DuplicateHandle {res}").unwrap();
    writeln!(out, "  first close {}", me.close(h)).unwrap();
    out += &me.there("first closed", FILE0);
    out += &me.pending("copy", copy);
    out += &me.tries("first closed", false);
    writeln!(out, "  copy close {}", me.close(copy)).unwrap();
    out += &me.there("copy closed", FILE0);

    out += "duplicate closed first\n";
    me.make(FILE0);
    let (h, _) = me.open(FILE0, GENERIC_READ | DELETE, ALL, OPEN_EXISTING, DOC, false);
    let (copy, _) = me.duplicate(h);
    writeln!(out, "  copy close {}", me.close(copy)).unwrap();
    out += &me.there("copy closed", FILE0);
    out += &me.pending("first", h);
    writeln!(out, "  first close {}", me.close(h)).unwrap();
    out += &me.there("first closed", FILE0);

    // A handle a child inherited.
    for ends in [false, true] {
        writeln!(out, "inherited, the child {}", if ends { "ends" } else { "closes it" }).unwrap();
        me.make(FILE0);
        let (h, res) = me.open(FILE0, GENERIC_READ | DELETE, ALL, OPEN_EXISTING, DOC, true);
        writeln!(out, "  open {res}").unwrap();
        let mut child = me.start();
        out += "  child: start ok\n";
        writeln!(out, "  parent close {}", me.close(h)).unwrap();
        out += &me.there("parent closed", FILE0);
        out += &me.tries("parent closed", false);
        if !ends {
            writeln!(out, "  child: close {}", child.close(h)).unwrap();
        }
        child.end();
        out += "  child: ended ok\n";
        out += &me.there("child done", FILE0);
    }

    // A folder: empty, and with a file in it.
    out += "folder\n";
    let sub = me.text(SUB);
    me.call("CreateDirectoryA", &[sub, 0]);
    let (h, res) = me.open(SUB, GENERIC_READ | DELETE, ALL, OPEN_EXISTING, BACKUP | DOC, false);
    writeln!(out, "  empty, backup semantics: open {res}").unwrap();
    if h != INVALID {
        out += &me.pending("open", h);
        let (h2, res) = me.open(SUBFILE, GENERIC_WRITE, 0, CREATE_NEW, 0, false);
        writeln!(out, "  CreateFile in it {res}").unwrap();
        me.close(h2);
        me.delete(SUBFILE);
        me.close(h);
    }
    out += &me.there("closed", SUB);
    me.call("CreateDirectoryA", &[sub, 0]);
    let (h, res) = me.open(SUB, GENERIC_READ | DELETE, ALL, OPEN_EXISTING, DOC, false);
    writeln!(out, "  empty, no backup semantics: open {res}").unwrap();
    me.close(h);
    out += &me.there("closed", SUB);
    me.call("CreateDirectoryA", &[sub, 0]);
    me.make(SUBFILE);
    let (h, res) = me.open(SUB, GENERIC_READ | DELETE, ALL, OPEN_EXISTING, BACKUP | DOC, false);
    writeln!(out, "  not empty: open {res}").unwrap();
    if h != INVALID {
        out += &me.pending("open", h);
        me.close(h);
    }
    out += &me.there("closed", SUB);
    out += &me.there("its file", SUBFILE);
    me.delete(SUBFILE);
    me.call("RemoveDirectoryA", &[sub]);

    // A read-only file.
    out += "read-only\n";
    me.make(FILE0);
    let file0 = me.text(FILE0);
    me.call("SetFileAttributesA", &[file0, 1]);
    for (what, access, disposition) in [("GENERIC_READ|DELETE", GENERIC_READ | DELETE, OPEN_EXISTING), ("GENERIC_READ", GENERIC_READ, OPEN_EXISTING), ("CREATE_ALWAYS over it", GENERIC_READ | DELETE, CREATE_ALWAYS)] {
        let (h, res) = me.open(FILE0, access, ALL, disposition, DOC, false);
        writeln!(out, "  {what}: open {res}").unwrap();
        me.close(h);
        out += &me.there("closed", FILE0);
    }
    me.call("SetFileAttributesA", &[file0, 0x80]);
    me.delete(FILE0);
    let (h, res) = me.open(FILE0, GENERIC_READ | GENERIC_WRITE | DELETE, ALL, CREATE_NEW, 1 | DOC, false);
    writeln!(out, "  CREATE_NEW read-only: open {res}").unwrap();
    if h != INVALID {
        out += &me.pending("open", h);
        me.close(h);
    }
    out += &me.there("closed", FILE0);
    me.call("SetFileAttributesA", &[file0, 0x80]);
    me.delete(FILE0);

    // FileDispositionInfo on the handle.
    out += "disposition\n";
    me.make(FILE0);
    let (h, _) = me.open(FILE0, GENERIC_READ | DELETE, ALL, OPEN_EXISTING, DOC, false);
    writeln!(out, "  DeleteFile FALSE {}", me.disposition(h, false)).unwrap();
    out += &me.pending("open", h);
    me.close(h);
    out += &me.there("closed", FILE0);
    me.make(FILE0);
    let (h, _) = me.open(FILE0, GENERIC_READ | DELETE, ALL, OPEN_EXISTING, 0, false);
    writeln!(out, "  no flag, DeleteFile TRUE {}", me.disposition(h, true)).unwrap();
    out += &me.pending("open", h);
    out += &me.there("set", FILE0);
    let (h2, res) = me.open(FILE0, GENERIC_READ, ALL, OPEN_EXISTING, 0, false);
    writeln!(out, "  open again {res}").unwrap();
    me.close(h2);
    me.close(h);
    out += &me.there("closed", FILE0);
    me.make(FILE0);
    let (h, _) = me.open(FILE0, GENERIC_READ | DELETE, ALL, OPEN_EXISTING, 0, false);
    let (h2, _) = me.open(FILE0, GENERIC_READ, ALL, OPEN_EXISTING, 0, false);
    writeln!(out, "  DeleteFile while open {}", me.delete(FILE0)).unwrap();
    out += &me.there("deleted", FILE0);
    out += &me.pending("open", h);
    me.close(h);
    me.close(h2);
    out += &me.there("closed", FILE0);
    out
}

/// `delete1241.c`'s run in a process of `x64`, against Windows' output,
/// line by line (the first that differs named).
fn replay(x64: bool) {
    let drive = crate::win32::crt::TestDir::drive(if x64 { "delete1241-64" } else { "delete1241-32" });
    ::std::fs::create_dir_all(drive.join("Delete1241Dir")).unwrap();
    let mut me = Process::new(x64);
    let out = delete1241(&mut me);
    for (n, (otw, windows)) in out.lines().zip(WINDOWS.lines()).enumerate() {
        assert_eq!(otw, windows, "line {}", n + 1);
    }
    assert_eq!(out.lines().count(), WINDOWS.lines().count());
}

#[test]
fn delete_on_close_in_a_32_bit_process_as_on_windows() {
    replay(false);
}

#[test]
fn delete_on_close_in_a_64_bit_process_as_on_windows() {
    replay(true);
}
