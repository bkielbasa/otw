//! `rename1887.c` replayed (#1887): the probe's cases made through OTW's
//! KERNEL32 calls, each line as the probe prints it, against what Server
//! 2025 printed (`testdata/rename1887-windows.txt` on NTFS,
//! `rename1887-fat-windows.txt` on a FAT32 disk; Server 2022 and the x86
//! build printed the same). The lines of the probe in parentheses are
//! left out (their character is read in an order the compiler picks);
//! what they say is asserted where it matters.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use crate::win32::nt6::testing::Sparse as Memory;
use crate::win32::{ApiContext, GuestMemory};

const NTFS: &str = include_str!("../testdata/rename1887-windows.txt");
const FAT: &str = include_str!("../testdata/rename1887-fat-windows.txt");

// (Above the first 64 KiB, which no pointer of a program's is in.)
const PATH: u32 = 0x1_0000;
const COUNT: u32 = 0x1_0800;
const DATA: u32 = 0x1_0900;
const INFO: u32 = 0x1_1000;

const GENERIC_READ: u32 = 0x8000_0000;
const GENERIC_WRITE: u32 = 0x4000_0000;
const DELETE: u32 = 0x1_0000;
const ALL: u32 = 7;
const READ_WRITE: u32 = 3;
const CREATE_NEW: u32 = 1;
const CREATE_ALWAYS: u32 = 2;
const OPEN_EXISTING: u32 = 3;
const INVALID: u32 = u32::MAX;

/// A process (32- or 64-bit) with the probe's folder on its drive C:.
struct Probe {
    ctx: ApiContext,
    memory: Memory,
    ptr: u32,
    root: String,
    host: std::path::PathBuf,
    _drive: crate::win32::crt::TestDir,
    lines: Vec<String>,
}

impl Probe {
    /// `root` the probe's folder (its argument), `ntfs` its drive's file
    /// system.
    fn new(name: &str, ptr: u32, root: &str, ntfs: bool) -> Self {
        let drive = crate::win32::crt::TestDir::drive(name);
        super::TEST_NTFS.with(|n| n.set(Some(ntfs)));
        let host = drive.join(root.trim_start_matches("C:\\").replace('\\', "/"));
        std::fs::create_dir_all(&host).unwrap();
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().x64 = ptr == 8;
        Self { ctx, memory: Memory::new(ptr), ptr, root: root.into(), host, _drive: drive, lines: Vec::new() }
    }

    fn path(&self, name: &str) -> String {
        format!("{}\\{name}", self.root)
    }

    fn k32(&mut self, name: &str, args: &[u32]) -> u32 {
        use crate::kernel::syscall::{Args, SystemCalls};
        let wide: Vec<u64> = args.iter().map(|&a| u64::from(a)).collect();
        let import = crate::kernel::pe::ImportName::ByName(name.into());
        SystemCalls::call(&self.ctx, &mut self.memory, "KERNEL32.dll", &import, &Args::from_wide(&wide, self.ptr == 8), 0).unwrap_or_else(|| panic!("{name}")).value
    }

    fn error(&self) -> u32 {
        self.ctx.shared.borrow().last_error
    }

    fn at(&mut self, at: u32, text: &str) -> u32 {
        let bytes: Vec<u8> = text.encode_utf16().chain(Some(0)).flat_map(u16::to_le_bytes).collect();
        self.memory.write_bytes(at, &bytes).unwrap();
        at
    }

    fn open(&mut self, path: &str, access: u32, share: u32, disposition: u32) -> u32 {
        let at = self.at(PATH, path);
        self.k32("CreateFileW", &[at, access, share, 0, disposition, 0x80, 0])
    }

    fn write_file(&mut self, name: &str, text: &str) {
        let h = self.open(&self.path(name), GENERIC_WRITE, 0, CREATE_ALWAYS);
        self.memory.write_bytes(DATA, text.as_bytes()).unwrap();
        self.k32("WriteFile", &[h, DATA, text.len() as u32, COUNT, 0]);
        self.k32("CloseHandle", &[h]);
    }

    /// The probe's `what`: `-`, `dir`, the bytes, or `?` and the error.
    fn what(&mut self, name: &str) -> String {
        let at = self.at(PATH, &self.path(name));
        let attributes = self.k32("GetFileAttributesW", &[at]);
        if attributes == INVALID {
            return "-".into();
        }
        if attributes & 0x10 != 0 {
            return "dir".into();
        }
        let h = self.open(&self.path(name), GENERIC_READ, ALL, OPEN_EXISTING);
        if h == INVALID {
            return format!("?{}", self.error());
        }
        self.k32("ReadFile", &[h, DATA, 60, COUNT, 0]);
        let n = self.memory.read_u32(COUNT).unwrap() as usize;
        let text = String::from_utf8(self.memory.read_bytes(DATA, n).unwrap()).unwrap();
        self.k32("CloseHandle", &[h]);
        text
    }

    fn clear(&mut self) {
        for name in ["from.ini.Ab1234", "to.ini", "other.ini"] {
            let host = self.host.join(name);
            if let Ok(metadata) = std::fs::metadata(&host) {
                if metadata.is_dir() {
                    std::fs::remove_dir(&host).unwrap();
                } else {
                    let mut permissions = metadata.permissions();
                    #[allow(clippy::permissions_set_readonly_false)]
                    permissions.set_readonly(false);
                    std::fs::set_permissions(&host, permissions).unwrap();
                    std::fs::remove_file(&host).unwrap();
                }
            }
        }
    }

    fn open_from(&mut self, access: u32, share: u32) -> u32 {
        let h = self.open(&self.path("from.ini.Ab1234"), access, share, CREATE_NEW);
        assert_ne!(h, INVALID, "the moved file opened");
        self.memory.write_bytes(DATA, b"S").unwrap();
        self.k32("WriteFile", &[h, DATA, 1, COUNT, 0]);
        self.k32("FlushFileBuffers", &[h]);
        h
    }

    /// The probe's `fill`: a FILE_RENAME_INFO at INFO, its size as Qt
    /// passes it.
    fn fill(&mut self, first: u32, dir: u32, name: &str) -> u32 {
        let ptr = self.ptr;
        self.memory.write_bytes(INFO, &[0; 1024]).unwrap();
        self.memory.write_u32(INFO, first).unwrap();
        self.memory.write_u32(INFO + ptr, dir).unwrap();
        let length = 2 * name.encode_utf16().count() as u32;
        self.memory.write_u32(INFO + 2 * ptr, length).unwrap();
        self.at(INFO + 2 * ptr + 4, name);
        2 * ptr + 4 + length + 2
    }

    fn set(&mut self, h: u32, class: u32, size: u32) -> (bool, u32) {
        let args = [u64::from(h), u64::from(class), u64::from(INFO), u64::from(size)];
        let ok = crate::win32::nt::call(&self.ctx, &mut self.memory, "SetFileInformationByHandle", &args).unwrap().value != 0;
        (ok, self.error())
    }

    fn line(&mut self, label: &str, (ok, error): (bool, u32)) {
        let (from, to) = (self.what("from.ini.Ab1234"), self.what("to.ini"));
        let line = if ok { format!("{label}: ok from={from} to={to}") } else { format!("{label}: err {error} from={from} to={to}") };
        self.lines.push(line);
    }

    fn after_close(&mut self) {
        let line = format!("  after close: from={} to={}", self.what("from.ini.Ab1234"), self.what("to.ini"));
        self.lines.push(line);
    }

    /// `target`: 0 none, 1 a file, 2 a read-only file, 3 a folder;
    /// `target_share` the share mode of a handle open on it, if any.
    fn qt_case(&mut self, label: &str, class: u32, first: u32, target: u32, target_share: Option<u32>) {
        self.clear();
        if target == 1 || target == 2 {
            self.write_file("to.ini", "T");
        }
        if target == 2 {
            let at = self.at(PATH, &self.path("to.ini"));
            self.k32("SetFileAttributesW", &[at, 1]);
        }
        if target == 3 {
            std::fs::create_dir(self.host.join("to.ini")).unwrap();
        }
        let other = target_share.map(|share| self.open(&self.path("to.ini"), GENERIC_READ, share, OPEN_EXISTING));
        let h = self.open_from(GENERIC_READ | GENERIC_WRITE | DELETE, 0);
        let size = self.fill(first, 0, &self.path("to.ini"));
        let result = self.set(h, class, size);
        self.line(label, result);
        if let Some(other) = other {
            // The handle open on the name reads what it had open.
            assert_ne!(other, INVALID);
            self.k32("SetFilePointer", &[other, 0, 0, 0]);
            assert_eq!(self.k32("ReadFile", &[other, DATA, 1, COUNT, 0]), 1, "{label}");
            assert_eq!(self.memory.read_bytes(DATA, 1).unwrap(), b"T", "{label}");
            self.k32("CloseHandle", &[other]);
        }
        self.k32("CloseHandle", &[h]);
        self.after_close();
    }

    fn sizes(&mut self) {
        let cases: [(&str, i32, u32); 8] = [
            ("size name+0 (no terminator)", 0, 0),
            ("size name-2", -2, 0),
            ("size fixed part only", -1000, 0),
            ("size sizeof(FILE_RENAME_INFO)", -2000, 0),
            ("size fixed-1", -3000, 0),
            ("FileNameLength 0", 2, 1),
            ("FileNameLength odd", 2, 2),
            ("FileNameLength past the buffer", 2, 3),
        ];
        let base = 2 * self.ptr + 4;
        for (label, delta, name_length) in cases {
            self.clear();
            self.write_file("to.ini", "T");
            let h = self.open_from(GENERIC_READ | GENERIC_WRITE | DELETE, 0);
            let mut size = self.fill(1, 0, &self.path("to.ini")) - 2;
            size = match delta {
                -1000 => base,
                -2000 => (base + 2).next_multiple_of(self.ptr),
                -3000 => base - 1,
                delta => size.wrapping_add_signed(delta),
            };
            let length_at = INFO + 2 * self.ptr;
            let length = self.memory.read_u32(length_at).unwrap();
            match name_length {
                1 => self.memory.write_u32(length_at, 0).unwrap(),
                2 => self.memory.write_u32(length_at, length - 1).unwrap(),
                3 => self.memory.write_u32(length_at, length + 64).unwrap(),
                _ => {}
            }
            let result = self.set(h, 3, size);
            self.line(label, result);
            self.k32("CloseHandle", &[h]);
        }
    }

    fn names(&mut self) {
        let cases = [
            ("name \\\\?\\ full path", format!("\\\\?\\{}", self.path("to.ini"))),
            ("name \\??\\ full path", format!("\\??\\{}", self.path("to.ini"))),
            ("name with forward slashes", self.path("to.ini").replace('\\', "/")),
            ("name relative to.ini, cwd elsewhere", "to.ini".into()),
            ("name relative sub\\to.ini", "sub\\to.ini".into()),
            ("name ..\\rename1887\\to.ini", "..\\rename1887\\to.ini".into()),
        ];
        let parent = self.host.parent().unwrap().to_path_buf();
        for (label, name) in cases {
            self.clear();
            self.write_file("to.ini", "T");
            std::fs::create_dir_all(self.host.join("sub")).unwrap();
            let h = self.open_from(GENERIC_READ | GENERIC_WRITE | DELETE, 0);
            let at = self.at(PATH, &format!("{}\\..", self.root));
            assert_eq!(self.k32("SetCurrentDirectoryW", &[at]), 1);
            let size = self.fill(1, 0, &name);
            let result = self.set(h, 3, size);
            self.line(label, result);
            // A relative name is the current folder's.
            assert_eq!(parent.join("to.ini").exists(), label.contains("cwd elsewhere"), "{label}");
            self.k32("CloseHandle", &[h]);
            let _ = std::fs::remove_file(parent.join("to.ini"));
            let _ = std::fs::remove_dir_all(self.host.join("sub"));
            let at = self.at(PATH, "C:\\");
            self.k32("SetCurrentDirectoryW", &[at]);
        }
    }

    fn the_rest(&mut self) {
        // A root directory.
        self.clear();
        self.write_file("to.ini", "T");
        let at = self.at(PATH, &self.root.clone());
        let dir = self.k32("CreateFileW", &[at, 1 | 0x20, ALL, 0, OPEN_EXISTING, 0x0200_0000, 0]);
        assert_ne!(dir, INVALID);
        let h = self.open_from(GENERIC_READ | GENERIC_WRITE | DELETE, 0);
        let size = self.fill(1, dir, "to.ini");
        let result = self.set(h, 3, size);
        self.line("root directory + relative name", result);
        self.k32("CloseHandle", &[h]);
        self.clear();
        self.write_file("to.ini", "T");
        let h = self.open_from(GENERIC_READ | GENERIC_WRITE | DELETE, 0);
        let size = self.fill(1, dir, &self.path("to.ini"));
        let result = self.set(h, 3, size);
        self.line("root directory + full path", result);
        self.k32("CloseHandle", &[h]);
        self.k32("CloseHandle", &[dir]);

        // No DELETE.
        self.clear();
        self.write_file("to.ini", "T");
        let h = self.open_from(GENERIC_READ | GENERIC_WRITE, 0);
        let size = self.fill(1, 0, &self.path("to.ini"));
        let result = self.set(h, 3, size);
        self.line("handle without DELETE", result);
        self.k32("CloseHandle", &[h]);

        // A second handle of the moved file, sharing everything: it reads on.
        self.clear();
        self.write_file("to.ini", "T");
        let h = self.open_from(GENERIC_READ | GENERIC_WRITE | DELETE, ALL);
        let second = self.open(&self.path("from.ini.Ab1234"), GENERIC_READ, ALL, OPEN_EXISTING);
        assert_ne!(second, INVALID);
        let size = self.fill(1, 0, &self.path("to.ini"));
        let result = self.set(h, 3, size);
        self.line("second handle open sharing all", result);
        assert_eq!(self.k32("ReadFile", &[second, DATA, 1, COUNT, 0]), 1);
        assert_eq!(self.memory.read_bytes(DATA, 1).unwrap(), b"S");
        self.k32("CloseHandle", &[second]);
        self.k32("CloseHandle", &[h]);
        // One sharing no delete is not opened at all.
        self.clear();
        self.write_file("to.ini", "T");
        let h = self.open_from(GENERIC_READ | GENERIC_WRITE | DELETE, ALL);
        assert_eq!(self.open(&self.path("from.ini.Ab1234"), GENERIC_READ, READ_WRITE, OPEN_EXISTING), INVALID);
        assert_eq!(self.error(), 32);
        let size = self.fill(1, 0, &self.path("to.ini"));
        let result = self.set(h, 3, size);
        self.line("second handle sharing read+write", result);
        self.k32("CloseHandle", &[h]);

        // After the rename: the handle names the new path.
        self.clear();
        self.write_file("to.ini", "T");
        let h = self.open_from(GENERIC_READ | GENERIC_WRITE | DELETE, 0);
        let size = self.fill(1, 0, &self.path("to.ini"));
        let result = self.set(h, 3, size);
        self.line("rename then use", result);
        self.memory.write_bytes(DATA, b"2").unwrap();
        assert_eq!(self.k32("WriteFile", &[h, DATA, 1, COUNT, 0]), 1, "a write after");
        let size = self.fill(1, 0, &self.path("other.ini"));
        let (ok, error) = self.set(h, 3, size);
        let line = format!("  second rename: {} {} to={} other={}", if ok { "ok" } else { "err" }, if ok { 0 } else { error }, self.what("to.ini"), self.what("other.ini"));
        self.lines.push(line);
        self.memory.write_bytes(INFO, &[1]).unwrap();
        let (ok, _) = self.set(h, 4, 1);
        self.lines.push(format!("  disposition: {}", if ok { "ok" } else { "err" }));
        self.k32("CloseHandle", &[h]);
        let line = format!("  after close: from={} to={} other={}", self.what("from.ini.Ab1234"), self.what("to.ini"), self.what("other.ini"));
        self.lines.push(line);

        // MoveFileExW of the file its program has open without sharing.
        self.clear();
        self.write_file("to.ini", "T");
        let h = self.open_from(GENERIC_READ | GENERIC_WRITE | DELETE, 0);
        let (from, to) = (self.at(PATH, &self.path("from.ini.Ab1234")), self.at(PATH + 0x400, &self.path("to.ini")));
        let moved = self.k32("MoveFileExW", &[from, to, 1]) != 0;
        let error = self.error();
        self.line("MoveFileExW REPLACE_EXISTING of the open file", (moved, error));
        self.k32("CloseHandle", &[h]);
        let (from, to) = (self.at(PATH, &self.path("from.ini.Ab1234")), self.at(PATH + 0x400, &self.path("to.ini")));
        let moved = self.k32("MoveFileExW", &[from, to, 1]) != 0;
        let error = self.error();
        self.line("MoveFileExW REPLACE_EXISTING after close", (moved, error));
        self.clear();
    }

    /// Every case of the probe, in its order.
    fn run(mut self) -> Vec<String> {
        let none = None;
        let cases: [(&str, u32, u32, u32, Option<u32>); 29] = [
            ("qt replace=1 onto a file", 3, 1, 1, none),
            ("replace=1 onto a free name", 3, 1, 0, none),
            ("replace=0 onto a file", 3, 0, 1, none),
            ("replace=0 onto a free name", 3, 0, 0, none),
            ("replace=2 onto a file", 3, 2, 1, none),
            ("first dword 0x100 onto a file", 3, 0x100, 1, none),
            ("replace=1 onto a read-only file", 3, 1, 2, none),
            ("replace=1 onto a directory", 3, 1, 3, none),
            ("replace=1 onto a file open sharing all", 3, 1, 1, Some(ALL)),
            ("replace=1 onto a file open sharing read+write", 3, 1, 1, Some(READ_WRITE)),
            ("ex 0 onto a file", 22, 0, 1, none),
            ("ex REPLACE onto a file", 22, 1, 1, none),
            ("ex REPLACE|POSIX onto a file", 22, 3, 1, none),
            ("ex POSIX onto a file", 22, 2, 1, none),
            ("ex POSIX onto a free name", 22, 2, 0, none),
            ("ex REPLACE|POSIX onto a file open sharing all", 22, 3, 1, Some(ALL)),
            ("ex REPLACE|POSIX onto a file open sharing read+write", 22, 3, 1, Some(READ_WRITE)),
            ("ex REPLACE onto a file open sharing all", 22, 1, 1, Some(ALL)),
            ("ex REPLACE onto a read-only file", 22, 1, 2, none),
            ("ex REPLACE|IGNORE_READONLY onto a read-only file", 22, 0x41, 2, none),
            ("ex REPLACE|POSIX onto a directory", 22, 3, 3, none),
            ("ex REPLACE|0x4", 22, 0x5, 1, none),
            ("ex REPLACE|0x8", 22, 0x9, 1, none),
            ("ex REPLACE|0x10", 22, 0x11, 1, none),
            ("ex REPLACE|0x20", 22, 0x21, 1, none),
            ("ex REPLACE|0x80", 22, 0x81, 1, none),
            ("ex REPLACE|0x100", 22, 0x101, 1, none),
            ("ex REPLACE|0x200", 22, 0x201, 1, none),
            ("ex REPLACE|0x80000000", 22, 0x8000_0001, 1, none),
        ];
        for (label, class, first, target, share) in cases {
            self.qt_case(label, class, first, target, share);
        }
        self.sizes();
        self.names();
        self.the_rest();
        self.lines
    }
}

/// The lines of a run of the probe that the replay makes.
fn expected(output: &str) -> Vec<String> {
    output.lines().filter(|l| !l.starts_with("ptr=") && !l.starts_with("exit=") && !l.starts_with("  (")).map(str::to_string).collect()
}

fn assert_replayed(made: &[String], windows: &str) {
    let expected = expected(windows);
    for (i, (made, windows)) in made.iter().zip(&expected).enumerate() {
        assert_eq!(made, windows, "line {i}");
    }
    assert_eq!(made.len(), expected.len());
}

#[test]
fn a_rename_through_an_open_handle_answers_as_windows_on_ntfs_64_bit() {
    // (Under a folder of its own, as %TEMP%\rename1887: its parent's
    // parent has no rename1887.)
    let made = Probe::new("rename1887-ntfs64", 8, "C:\\TEMP\\rename1887", true).run();
    assert_replayed(&made, NTFS);
}

#[test]
fn a_rename_through_an_open_handle_answers_as_windows_on_ntfs_32_bit() {
    let made = Probe::new("rename1887-ntfs32", 4, "C:\\TEMP\\rename1887", true).run();
    assert_replayed(&made, NTFS);
}

#[test]
fn a_rename_through_an_open_handle_answers_as_windows_on_fat() {
    // (R:\rename1887 on Windows: its parent is the drive's root.)
    let made = Probe::new("rename1887-fat", 8, "C:\\rename1887", false).run();
    assert_replayed(&made, FAT);
}

#[test]
fn qsave_file_s_commit_replaces_the_settings_file() {
    // Qt 6's QSaveFile (QSettings' every save): the temporary written
    // through a handle with DELETE and no sharing, renamed onto the
    // target with ReplaceIfExists, then closed; the target holds the new
    // settings and no temporary is left (Audacity 4 kept a
    // Audacity4.ini.XXXXXX per save and no Audacity4.ini, #1887). On the
    // drive C: as it is by default (FAT32).
    let drive = crate::win32::crt::TestDir::drive("rename1887-qsavefile");
    std::fs::create_dir_all(drive.join("Settings")).unwrap();
    std::fs::write(drive.join("Settings/App.ini"), b"[old]").unwrap();
    let mut probe = Probe { ctx: ApiContext::default(), memory: Memory::new(8), ptr: 8, root: "C:\\Settings".into(), host: drive.join("Settings"), _drive: drive, lines: Vec::new() };
    probe.ctx.shared.borrow_mut().x64 = true;
    let h = probe.open("C:\\Settings\\App.ini.Xy12ab", GENERIC_READ | GENERIC_WRITE | DELETE, 0, CREATE_NEW);
    assert_ne!(h, INVALID);
    probe.memory.write_bytes(DATA, b"[General]\ntheme=dark\n").unwrap();
    assert_eq!(probe.k32("WriteFile", &[h, DATA, 21, COUNT, 0]), 1);
    let size = probe.fill(1, 0, "C:\\Settings\\App.ini");
    assert!(probe.set(h, 3, size).0, "renamed");
    probe.k32("CloseHandle", &[h]);
    let left: Vec<String> = std::fs::read_dir(&probe.host).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
    assert_eq!(left, ["App.ini"]);
    assert_eq!(std::fs::read(probe.host.join("App.ini")).unwrap(), b"[General]\ntheme=dark\n");
}

#[test]
fn nt_set_information_file_renames_through_a_handle_that_shares_nothing() {
    // FileRenameInformation by NtSetInformationFile, on such a handle: it
    // went through MoveFileEx, which the handle's own lack of sharing
    // stopped (ERROR_SHARING_VIOLATION).
    let mut probe = Probe::new("rename1887-nt", 8, "C:\\Nt", true);
    probe.write_file("to.ini", "T");
    let h = probe.open_from(GENERIC_READ | GENERIC_WRITE | DELETE, 0);
    let size = probe.fill(1, 0, "\\??\\C:\\Nt\\to.ini");
    let args = [u64::from(h), u64::from(COUNT), u64::from(INFO), u64::from(size), 10];
    let status = crate::win32::nt::call(&probe.ctx, &mut probe.memory, "NtSetInformationFile", &args).unwrap().wide.unwrap() as u32;
    assert_eq!(status, 0);
    probe.k32("CloseHandle", &[h]);
    assert_eq!(probe.what("to.ini"), "S");
    assert_eq!(probe.what("from.ini.Ab1234"), "-");
}

#[cfg(unix)]
#[test]
fn nt_rename_onto_a_hard_link_under_a_symlinked_folder_tracks_the_handle_s_path() {
    // On macOS TMPDIR is /var/folders/..., a symbolic link into
    // /private/var/folders/.... Renaming an open handle onto another hard
    // link of the same file (NtSetInformationFile's FileRenameInformation)
    // must take `shares::File::of` before removing the old link so later
    // renames and delete-on-close still find the handle's open entry.
    let mut probe = Probe::new("rename1887-symlink-own", 8, "C:\\Real", true);
    ::std::os::unix::fs::symlink(probe._drive.join("Real"), probe._drive.join("Sym")).unwrap();
    probe.root = "C:\\Sym".into();
    let h = probe.open("C:\\Sym\\s.txt", GENERIC_READ | GENERIC_WRITE | DELETE, ALL, CREATE_ALWAYS);
    assert_ne!(h, INVALID);
    let nt_set = |probe: &mut Probe, class: u32, size: u32| {
        let args = [u64::from(h), u64::from(COUNT), u64::from(INFO), u64::from(size), u64::from(class)];
        crate::win32::nt::call(&probe.ctx, &mut probe.memory, "NtSetInformationFile", &args).unwrap().wide.unwrap() as u32
    };
    let size = probe.fill(0, 0, "\\??\\C:\\Sym\\s-link.txt");
    assert_eq!(nt_set(&mut probe, 11, size), 0, "FileLinkInformation");
    let size = probe.fill(0, 0, "\\??\\C:\\Sym\\s2.txt");
    assert_eq!(nt_set(&mut probe, 10, size), 0, "rename s.txt -> s2.txt");
    let size = probe.fill(1, 0, "\\??\\C:\\Sym\\s-link.txt");
    assert_eq!(nt_set(&mut probe, 10, size), 0, "rename s2.txt onto s-link.txt");
    let size = probe.fill(0, 0, "\\??\\C:\\Sym\\s3.txt");
    assert_eq!(nt_set(&mut probe, 65, size), 0, "FileRenameInformationEx s-link.txt -> s3.txt");
    probe.memory.write_bytes(INFO, &[1]).unwrap();
    assert_eq!(nt_set(&mut probe, 13, 1), 0, "FileDispositionInformation delete-on-close");
    probe.k32("CloseHandle", &[h]);
    assert_eq!(probe.what("s3.txt"), "-");
}
