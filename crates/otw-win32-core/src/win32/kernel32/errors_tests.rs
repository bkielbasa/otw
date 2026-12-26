//! Tests of the error a file call fails with when what it was given is
//! the wrong kind of thing or in the wrong state (#2333): each line of
//! `fserr2333.c`'s output on Windows names a step ("OP ARGS = RESULT");
//! a 32-bit and a 64-bit process of the test's own make the step on the
//! probe's tree and must get the result.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use crate::win32::GuestMemory;

/// `scripts/windows-oracle/fserr2333.c`'s output (runs in its notes).
const WINDOWS: &str = include_str!("../testdata/fserr2333-windows.txt");

/// Steps whose Windows answer OTW does not give yet, each with the issue
/// that has it.
const NOT_YET: &[&str] = &[];

const INVALID: u32 = u32::MAX;
const BACKUP: u64 = 0x0200_0000;
/// Where things are in the process's memory.
const PATHS: u32 = 0x1_0000;
const ATTRIBUTES: u32 = 0x2_0000;
const OUT: u32 = 0x3000;
const IO: u32 = 0x3100;
const INFO: u32 = 0x4000;

struct Process {
    ctx: crate::win32::ApiContext,
    m: crate::win32::nt6::testing::Sparse,
    x64: bool,
    /// The tree's folder on C:.
    root: String,
}

impl Process {
    fn new(x64: bool, root: String) -> Self {
        let ctx = crate::win32::ApiContext::default();
        ctx.shared.borrow_mut().x64 = x64;
        Self { ctx, m: crate::win32::nt6::testing::Sparse::new(if x64 { 8 } else { 4 }), x64, root }
    }

    fn full(&self, name: &str) -> String {
        if name == "@root" {
            "C:\\".into()
        } else {
            format!("{}\\{name}", self.root)
        }
    }

    /// `name`'s full path as a C string in slot `slot`.
    fn path(&mut self, slot: u32, name: &str) -> u64 {
        let at = PATHS + 0x400 * slot;
        self.m.write_bytes(at, &[self.full(name).as_bytes(), &[0]].concat()).unwrap();
        u64::from(at)
    }

    /// OBJECT_ATTRIBUTES naming `\??\<full path>`, case-insensitive.
    fn attributes(&mut self, name: &str) -> u64 {
        let ptr = self.m.ptr_size();
        let units: Vec<u8> = format!("\\??\\{}", self.full(name)).encode_utf16().flat_map(u16::to_le_bytes).collect();
        let (string, text) = (ATTRIBUTES + 0x40, ATTRIBUTES + 0x80);
        self.m.write_bytes(text, &[units.as_slice(), &[0, 0]].concat()).unwrap();
        self.m.write_bytes(string, &(units.len() as u16).to_le_bytes()).unwrap();
        self.m.write_bytes(string + 2, &(units.len() as u16 + 2).to_le_bytes()).unwrap();
        self.m.write_ptr(string + ptr, u64::from(text)).unwrap();
        self.m.write_bytes(ATTRIBUTES, &[0; 0x30]).unwrap();
        self.m.write_u32(ATTRIBUTES, 6 * ptr).unwrap();
        self.m.write_ptr(ATTRIBUTES + 2 * ptr, u64::from(string)).unwrap();
        self.m.write_u32(ATTRIBUTES + 3 * ptr, 0x40).unwrap();
        u64::from(ATTRIBUTES)
    }

    fn call(&mut self, dll: &str, name: &str, args: &[u64]) -> u32 {
        use crate::kernel::syscall::{Args, SystemCalls};
        let name_ = crate::win32::ImportName::ByName(name.into());
        SystemCalls::call(&self.ctx, &mut self.m, dll, &name_, &Args::from_wide(args, self.x64), 0).unwrap_or_else(|| panic!("{name}")).value as u32
    }

    /// KERNEL32's `name` after SetLastError(0xdead): its value and the
    /// last error.
    fn k32(&mut self, name: &str, args: &[u64]) -> (u32, u32) {
        self.ctx.shared.borrow_mut().last_error = 0xdead;
        if self.x64 {
            // (A 64-bit thread's is in its TEB.)
            let teb = self.m.current_tib();
            self.m.write_u32(teb + crate::win32::native::TEB_LAST_ERROR, 0xdead).unwrap();
        }
        let value = self.call("KERNEL32.dll", name, args);
        (value, self.ctx.shared.borrow().last_error)
    }

    /// "ok" or "err N", as the probe prints a BOOL.
    fn res(&mut self, name: &str, args: &[u64]) -> String {
        match self.k32(name, args) {
            (0, code) => format!("err {code}"),
            _ => "ok".into(),
        }
    }

    fn nt(&mut self, name: &str, args: &[u64]) -> u32 {
        self.call("ntdll.dll", name, args)
    }

    fn open(&mut self, name: &str, access: u64, share: u64, disposition: u64, flags: u64) -> (u32, u32) {
        let path = self.path(0, name);
        self.k32("CreateFileA", &[path, access, share, 0, disposition, flags, 0])
    }

    fn make_file(&mut self, name: &str) {
        let (h, error) = self.open(name, 0x4000_0000, 0, 2, 0);
        assert_ne!(h, INVALID, "{name}: {error}");
        self.m.write_bytes(INFO, b"data").unwrap();
        assert_eq!(self.res("WriteFile", &[h.into(), INFO.into(), 4, OUT.into(), 0]), "ok");
        self.k32("CloseHandle", &[h.into()]);
    }

    fn make_folder(&mut self, name: &str) {
        let path = self.path(0, name);
        assert_eq!(self.res("CreateDirectoryA", &[path, 0]), "ok", "{name}");
    }

    fn set_attributes(&mut self, name: &str, attributes: u64) {
        let path = self.path(0, name);
        self.k32("SetFileAttributesA", &[path, attributes]);
    }

    /// The probe's tree.
    fn tree(&mut self) {
        let at = PATHS;
        self.m.write_bytes(at, &[self.root.as_bytes(), &[0]].concat()).unwrap();
        assert_eq!(self.res("CreateDirectoryA", &[at.into(), 0]), "ok");
        self.make_file("file.txt");
        self.make_file("ro.txt");
        self.set_attributes("ro.txt", 1);
        self.make_folder("empty");
        self.make_folder("full");
        self.make_file("full\\inner.txt");
        self.make_folder("nest");
        self.make_folder("nest\\sub");
        self.make_folder("rodir");
        self.set_attributes("rodir", 0x11);
        self.make_folder("rofull");
        self.make_file("rofull\\inner.txt");
        self.set_attributes("rofull", 0x11);
    }

    /// Nothing read-only is left for the test folder's removal.
    fn writable(&mut self) {
        for name in ["ro.txt", "rodir", "rofull", "moved"] {
            self.set_attributes(name, 0x80);
        }
    }

    fn there(&mut self, name: &str) -> &'static str {
        let path = self.path(0, name);
        if self.k32("GetFileAttributesA", &[path]).0 == INVALID {
            "gone"
        } else {
            "there"
        }
    }

    /// NtOpenFile or NtCreateFile sharing everything: the status and the
    /// handle.
    fn nt_open(&mut self, name: &str, access: u64, disposition: Option<u64>, options: u64) -> (u32, u32) {
        let attributes = self.attributes(name);
        self.m.write_ptr(OUT, 0).unwrap();
        let status = match disposition {
            None => self.nt("NtOpenFile", &[OUT.into(), access, attributes, IO.into(), 7, options]),
            Some(disposition) => self.nt("NtCreateFile", &[OUT.into(), access, attributes, IO.into(), 0, 0x80, 7, disposition, options, 0, 0]),
        };
        (status, self.m.read_ptr(OUT).unwrap() as u32)
    }

    /// FILE_RENAME_INFORMATION at INFO naming `to` (as `native`: with
    /// `\??\`); its size.
    fn rename_info(&mut self, to: &str, replace: bool, native: bool) -> u64 {
        let ptr = self.m.ptr_size();
        let full = if native { format!("\\??\\{}", self.full(to)) } else { self.full(to) };
        let units: Vec<u8> = full.encode_utf16().flat_map(u16::to_le_bytes).collect();
        self.m.write_bytes(INFO, &[0; 0x300]).unwrap();
        self.m.write_bytes(INFO, &[u8::from(replace)]).unwrap();
        self.m.write_u32(INFO + 2 * ptr, units.len() as u32).unwrap();
        self.m.write_bytes(INFO + 2 * ptr + 4, &units).unwrap();
        u64::from(2 * ptr + 8 + 2 * 260)
    }

    /// One step (the probe's `step`): its words after the prefixes.
    fn step(&mut self, a: &[&str]) -> String {
        let hex = |text: &str| u64::from_str_radix(text, 16).unwrap();
        let number = |text: &str| text.parse::<u64>().unwrap();
        match a[0] {
            "rmdir" | "del" | "mkdir" => {
                let path = self.path(0, a[1]);
                match a[0] {
                    "rmdir" => self.res("RemoveDirectoryA", &[path]),
                    "del" => self.res("DeleteFileA", &[path]),
                    _ => self.res("CreateDirectoryA", &[path, 0]),
                }
            }
            "move" | "movex" | "copy" => {
                let (from, to) = (self.path(0, a[1]), self.path(1, a[2]));
                match a[0] {
                    "move" => self.res("MoveFileA", &[from, to]),
                    "movex" => self.res("MoveFileExA", &[from, to, hex(a[3])]),
                    _ => self.res("CopyFileA", &[from, to, number(a[3])]),
                }
            }
            "attr" => {
                let path = self.path(0, a[1]);
                match self.k32("GetFileAttributesA", &[path]) {
                    (INVALID, code) => format!("err {code}"),
                    (attributes, _) => format!("{:#x}", attributes & 0x17),
                }
            }
            "open" => match self.open(a[1], hex(a[2]), 7, number(a[3]), hex(a[4])) {
                (INVALID, code) => format!("err {code}"),
                (handle, _) => {
                    self.k32("CloseHandle", &[handle.into()]);
                    "ok".into()
                }
            },
            "dispose" | "rename" => match self.open(a[1], 0x1_0000, 7, 3, BACKUP) {
                (INVALID, code) => format!("open err {code}"),
                (handle, _) => {
                    let answer = if a[0] == "dispose" {
                        self.m.write_bytes(INFO, &[1]).unwrap();
                        self.res("SetFileInformationByHandle", &[handle.into(), 4, INFO.into(), 1])
                    } else {
                        let size = self.rename_info(a[2], a[3] == "1", false);
                        self.res("SetFileInformationByHandle", &[handle.into(), 3, INFO.into(), size])
                    };
                    self.k32("CloseHandle", &[handle.into()]);
                    format!("{answer}, {}", self.there(a[1]))
                }
            },
            "ntopen" => {
                let (status, handle) = self.nt_open(a[1], hex(a[2]), None, hex(a[3]));
                if status == 0 {
                    self.nt("NtClose", &[handle.into()]);
                }
                format!("{status:#010x}")
            }
            "ntcreate" => {
                let (status, handle) = self.nt_open(a[1], hex(a[2]), Some(number(a[3])), hex(a[4]));
                if status & 0x8000_0000 != 0 {
                    return format!("{status:#010x}");
                }
                self.nt("NtClose", &[handle.into()]);
                format!("{status:#010x}, {}", self.there(a[1]))
            }
            "ntdel" => {
                let attributes = self.attributes(a[1]);
                format!("{:#010x}", self.nt("NtDeleteFile", &[attributes]))
            }
            "ntdispose" | "ntrename" => {
                let (status, handle) = self.nt_open(a[1], 0x11_0000, None, 0x20);
                if status & 0x8000_0000 != 0 {
                    return format!("open {status:#010x}");
                }
                let status = if a[0] == "ntdispose" {
                    self.m.write_bytes(INFO, &[1]).unwrap();
                    self.nt("NtSetInformationFile", &[handle.into(), IO.into(), INFO.into(), 1, 13])
                } else {
                    let size = self.rename_info(a[2], a[3] == "1", true);
                    self.nt("NtSetInformationFile", &[handle.into(), IO.into(), INFO.into(), size, 10])
                };
                self.nt("NtClose", &[handle.into()]);
                format!("{status:#010x}, {}", self.there(a[1]))
            }
            other => panic!("no step {other}"),
        }
    }

    /// A line's step with its prefixes ("hold P SHARE;", "cwd P;").
    fn line(&mut self, line: &str) -> String {
        let words: Vec<&str> = line.split(' ').collect();
        let mut at = 0;
        let mut held = None;
        loop {
            match words[at] {
                "hold" => {
                    let share = u64::from_str_radix(words[at + 2].trim_end_matches(';'), 16).unwrap();
                    let (handle, error) = self.open(words[at + 1], 0x80, share, 3, BACKUP);
                    assert_ne!(handle, INVALID, "{line}: {error}");
                    held = Some(handle);
                    at += 3;
                }
                "cwd" => {
                    let path = self.path(0, words[at + 1].trim_end_matches(';'));
                    assert_eq!(self.res("SetCurrentDirectoryA", &[path]), "ok", "{line}");
                    at += 2;
                }
                _ => break,
            }
        }
        let answer = self.step(&words[at..]);
        if let Some(handle) = held {
            self.k32("CloseHandle", &[handle.into()]);
        }
        answer
    }
}

fn replay(x64: bool) {
    let _drive = crate::win32::crt::TestDir::drive(if x64 { "fserr2333-64" } else { "fserr2333-32" });
    // (The probe's drive is NTFS: a rename by handle answers by it.)
    crate::win32::ntfile::rename::test_ntfs(true);
    let mut wrong = Vec::new();
    let mut held_back = 0;
    for (n, line) in WINDOWS.lines().filter(|line| !line.starts_with('#')).enumerate() {
        let (step, windows) = line.split_once(" = ").unwrap();
        let mut me = Process::new(x64, format!("C:\\Fs2333-{n}"));
        me.tree();
        let otw = me.line(step);
        me.writable();
        if NOT_YET.contains(&step) {
            held_back += 1;
            assert_ne!(otw, windows, "{step}: as on Windows now, take it off NOT_YET");
        } else if otw != windows {
            wrong.push(format!("{step} = {otw} (Windows: {windows})"));
        }
    }
    assert!(wrong.is_empty(), "{} steps differ:\n{}", wrong.len(), wrong.join("\n"));
    assert_eq!(held_back, NOT_YET.len());
}

#[test]
fn file_errors_in_a_32_bit_process_as_on_windows() {
    replay(false);
}

#[test]
fn file_errors_in_a_64_bit_process_as_on_windows() {
    replay(true);
}
