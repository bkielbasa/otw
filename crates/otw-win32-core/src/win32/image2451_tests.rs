//! The file of a running program and of a loaded DLL (#2451,
//! `shares::loaded`, `modrefs`) against what Windows printed
//! (`testdata/image2451-windows.txt`, the probe
//! `scripts/windows-oracle/image2451.c`): one process has it loaded,
//! another opens, deletes, renames and replaces it, through the calls a
//! program makes. In 64-bit processes and in 32-bit ones, which Windows
//! answered alike. Then the sequences of real installers and updaters.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::Proc;
use crate::kernel::memory::GuestMemory;
use crate::kernel::pe::testing::pe;
use crate::win32::kobj;
use crate::win32::shares::{self, loaded};

const WINDOWS: &str = include_str!("testdata/image2451-windows.txt");

/// Where the tests keep names, structures and answers.
const NAMES: u32 = 0x11_0000;
const INFO: u32 = 0x12_0000;
const ANSWER: u32 = 0x12_4000;

const TARGET: &str = "C:\\w\\target.dll";
const OTHER: &str = "C:\\w\\other.bin";
const THIRD: &str = "C:\\w\\third.bin";

const GENERIC_READ: u64 = 0x8000_0000;
const GENERIC_WRITE: u64 = 0x4000_0000;
const DELETE: u64 = 0x1_0000;
const OPEN_EXISTING: u64 = 3;
const DELETE_ON_CLOSE: u64 = 0x0400_0000;
const NONE: u32 = u32::MAX;

/// What Server 2025 answered `kind` for `case`.
fn windows(case: &str, kind: &str) -> &'static str {
    let mut lines = WINDOWS.lines().skip_while(|line| *line != case);
    lines.next().unwrap_or_else(|| panic!("no case {case:?} in image2451-windows.txt"));
    lines
        .take_while(|line| line.starts_with("    "))
        .filter(|line| !line.starts_with("    2022 "))
        .find_map(|line| line.trim_start().split_once(" => ").filter(|(kinds, _)| kinds.split(',').any(|k| k == kind)))
        .unwrap_or_else(|| panic!("no {kind} of {case:?}"))
        .1
}

/// How the file is loaded, the probe's names.
const KINDS: [&str; 6] = ["none", "exe", "dll", "image", "data", "exclusive"];

fn host(guest: &str) -> ::std::path::PathBuf {
    crate::win32::crt::drive_root().join(guest[3..].replace('\\', "/"))
}

/// A process with the calls the probe makes.
struct Actor(Proc);

impl Actor {
    fn new(wide: bool) -> Actor {
        Actor(Proc::new(wide))
    }

    /// The `index`th name of a call, in UTF-16.
    fn name(&mut self, index: u32, text: &str) -> u64 {
        let at = NAMES + index * 0x400;
        let units: Vec<u8> = text.encode_utf16().chain([0, 0]).flat_map(u16::to_le_bytes).collect();
        self.0.m.write_bytes(at, &units).unwrap();
        u64::from(at)
    }

    /// `ok` or `err N`, as the probe prints a call that answered `done`.
    fn said(&self, done: bool) -> String {
        if done { "ok".into() } else { format!("err {}", self.0.ctx.shared.borrow().last_error) }
    }

    fn k32(&mut self, name: &str, args: &[u64]) -> String {
        let done = self.0.k32(name, args) as u32 != 0;
        self.said(done)
    }

    fn open(&mut self, path: &str, access: u64, share: u64, how: u64, flags: u64) -> Result<u64, String> {
        let path = self.name(0, path);
        let file = self.0.k32("CreateFileW", &[path, access, share, 0, how, flags, 0]);
        if file as u32 == NONE { Err(self.said(false)) } else { Ok(file) }
    }

    /// An open, closed at once.
    fn tried(&mut self, path: &str, access: u64, share: u64, how: u64, flags: u64) -> String {
        match self.open(path, access, share, how, flags) {
            Ok(file) => {
                assert_eq!(self.0.k32("CloseHandle", &[file]), 1);
                "ok".into()
            }
            Err(said) => said,
        }
    }

    fn delete(&mut self, path: &str) -> String {
        let path = self.name(0, path);
        self.k32("DeleteFileW", &[path])
    }

    fn rename(&mut self, from: &str, to: &str, flags: u64) -> String {
        let (from, to) = (self.name(0, from), self.name(1, to));
        self.k32("MoveFileExW", &[from, to, flags])
    }

    fn copy(&mut self, from: &str, to: &str) -> String {
        let (from, to) = (self.name(0, from), self.name(1, to));
        self.k32("CopyFileW", &[from, to, 0])
    }

    fn link(&mut self, name: &str, of: &str) -> String {
        let (name, of) = (self.name(0, name), self.name(1, of));
        self.k32("CreateHardLinkW", &[name, of, 0])
    }

    /// SetFileInformationByHandle of FileDispositionInfo (`flags` None) or
    /// FileDispositionInfoEx.
    fn dispose(&mut self, file: u64, flags: Option<u32>) -> String {
        self.0.m.write_u32(INFO, flags.unwrap_or(1)).unwrap();
        let (class, size) = if flags.is_some() { (21, 4) } else { (4, 1) };
        self.k32("SetFileInformationByHandle", &[file, class, u64::from(INFO), size])
    }

    fn disposed(&mut self, flags: Option<u32>) -> String {
        match self.open(TARGET, DELETE, 7, OPEN_EXISTING, 0) {
            Ok(file) => {
                let said = self.dispose(file, flags);
                self.0.k32("CloseHandle", &[file]);
                said
            }
            Err(_) => "no handle".into(),
        }
    }

    /// FileRenameInfo (3) or FileRenameInfoEx (22) through a handle.
    fn renamed(&mut self, from: &str, to: &str, class: u64, flags: u32) -> String {
        let Ok(file) = self.open(from, DELETE, 7, OPEN_EXISTING, 0) else { return "no handle".into() };
        let pointer = if self.0.wide { 8 } else { 4 };
        let name: Vec<u8> = to.encode_utf16().flat_map(u16::to_le_bytes).collect();
        let mut info = vec![0u8; 2 * pointer];
        info[..4].copy_from_slice(&flags.to_le_bytes());
        info.extend_from_slice(&(name.len() as u32).to_le_bytes());
        info.extend_from_slice(&name);
        info.extend_from_slice(&[0; 32]);
        self.0.m.write_bytes(INFO, &info).unwrap();
        let said = self.k32("SetFileInformationByHandle", &[file, class, u64::from(INFO), info.len() as u64]);
        self.0.k32("CloseHandle", &[file]);
        said
    }

    fn load(&mut self, path: &str, flags: u64) -> u64 {
        let path = self.name(0, path);
        self.0.k32("LoadLibraryExW", &[path, 0, flags])
    }

    fn free(&mut self, module: u64) {
        assert_eq!(self.0.k32("FreeLibrary", &[module]), 1);
    }

    /// What is at `path`, as the probe says it.
    fn state(&mut self, path: &str) -> String {
        let file = match self.open(path, GENERIC_READ, 7, OPEN_EXISTING, 0) {
            Ok(file) => file,
            Err(said) if said == "err 2" => return "-".into(),
            Err(said) => return said.replace("err ", "?"),
        };
        self.0.m.write_u32(ANSWER, 0).unwrap();
        self.0.k32("ReadFile", &[file, u64::from(INFO), 1, u64::from(ANSWER), 0]);
        self.0.k32("CloseHandle", &[file]);
        match (self.0.m.read_u32(ANSWER).unwrap(), self.0.m.read_bytes(INFO, 1).unwrap()[0]) {
            (0, _) => "empty".into(),
            (_, b'M') => "I".into(),
            _ => "T".into(),
        }
    }

    fn states(&mut self) -> String {
        format!("target {}, other {}, third {}", self.state(TARGET), self.state(OTHER), self.state(THIRD))
    }

    /// Opened for itself alone, then deleted.
    fn try_both(&mut self) -> String {
        let write = self.tried(TARGET, GENERIC_READ | GENERIC_WRITE, 0, OPEN_EXISTING, 0);
        let delete = self.delete(TARGET);
        format!("write {write}, delete {delete}; {}", self.state(TARGET))
    }
}

/// A process that has the target loaded.
struct Holder {
    process: Actor,
    module: u64,
    kind: &'static str,
}

impl Holder {
    /// The target loaded as `kind`, or why not.
    fn new(wide: bool, kind: &'static str) -> Result<Holder, String> {
        let mut process = Actor::new(wide);
        let mut module = 0;
        let flags = match kind {
            "none" => None,
            // (CreateProcess, then the process it made.)
            "exe" => {
                let (pid, token) = (process.0.pid(), process.0.ctx.shared.borrow().token.clone());
                if let Err(code) = loaded::may_run(&token, TARGET.as_bytes()) {
                    process.0.end();
                    return Err(format!("err {code}"));
                }
                loaded::runs(pid, &token, TARGET.as_bytes());
                None
            }
            "dll" => Some(0),
            "image" => Some(0x20),
            "data" => Some(2),
            _ => Some(0x40),
        };
        if let Some(flags) = flags {
            module = process.load(TARGET, flags);
            if module == 0 {
                let said = process.said(false);
                process.0.end();
                return Err(said);
            }
        }
        Ok(Holder { process, module, kind })
    }

    /// FreeLibrary, or the program's end; the process ends too.
    fn let_go(mut self) {
        if self.module != 0 {
            self.process.free(self.module);
        }
        self.process.0.end();
    }
}

fn small_file(path: &str) {
    ::std::fs::write(host(path), b"TTTT").unwrap();
}

/// The folder as it is before a case: the image alone.
fn fresh(wide: bool) {
    let folder = host("C:\\w");
    let _ = ::std::fs::remove_dir_all(&folder);
    ::std::fs::create_dir_all(&folder).unwrap();
    ::std::fs::write(host(TARGET), pe(wide, true, &[], &["otw_probe_2451"])).unwrap();
}

/// Both kinds of process, each with a drive of its own.
fn both(name: &str, mut test: impl FnMut(&mut Actor, bool)) {
    for wide in [true, false] {
        let _drive = crate::win32::crt::TestDir::drive(&format!("{name}-{}", if wide { 64 } else { 32 }));
        crate::win32::ntfile::rename::test_ntfs(true);
        let mut actor = Actor::new(wide);
        test(&mut actor, wide);
        actor.0.end();
    }
}

/// What differs from Windows, all of it at once.
#[derive(Default)]
struct Compared(Vec<String>);

impl Compared {
    fn case(&mut self, case: &str, kind: &str, got: &str) {
        let want = windows(case, kind);
        if got != want {
            self.0.push(format!("{kind} | {case}: {got} (Windows: {want})"));
        }
    }
}

impl Drop for Compared {
    fn drop(&mut self) {
        if !::std::thread::panicking() {
            assert!(self.0.is_empty(), "{} differ:\n{}", self.0.len(), self.0.join("\n"));
        }
    }
}

/// `case` of a fresh folder with the target loaded as each of `kinds`.
fn each(actor: &mut Actor, wide: bool, compared: &mut Compared, kinds: &[&'static str], case: &str, before: fn(&mut Actor), run: fn(&mut Actor) -> String) {
    for kind in kinds {
        fresh(wide);
        before(actor);
        let holder = Holder::new(wide, kind).unwrap();
        let got = run(actor);
        compared.case(case, kind, &got);
        holder.let_go();
    }
}

#[test]
fn a_loaded_files_opens_answer_as_on_windows_for_every_access_and_share_mode() {
    let accesses: [(&str, u64); 15] = [
        ("0", 0),
        ("READ_ATTRIBUTES", 0x80),
        ("WRITE_ATTRIBUTES", 0x100),
        ("WRITE_EA", 0x10),
        ("WRITE_DAC", 0x4_0000),
        ("GENERIC_READ", GENERIC_READ),
        ("GENERIC_EXECUTE", 0x2000_0000),
        ("WRITE_DATA", 2),
        ("APPEND_DATA", 4),
        ("GENERIC_WRITE", GENERIC_WRITE),
        ("READ|WRITE", GENERIC_READ | GENERIC_WRITE),
        ("DELETE", DELETE),
        ("READ|DELETE", GENERIC_READ | DELETE),
        ("GENERIC_ALL", 0x1000_0000),
        ("MAXIMUM_ALLOWED", 0x0200_0000),
    ];
    both("image2451-opens", |actor, wide| {
        let mut compared = Compared::default();
        for kind in KINDS {
            fresh(wide);
            let holder = Holder::new(wide, kind).unwrap();
            for (name, access) in accesses {
                let said: Vec<String> = [0, 1, 3, 5, 7].iter().map(|&share| actor.tried(TARGET, access, share, OPEN_EXISTING, 0)).collect();
                compared.case(&format!("open {name} share 0,R,RW,RD,RWD"), kind, &said.join(", "));
            }
            holder.let_go();
        }
    });
}

#[test]
fn a_loaded_file_is_not_emptied_or_made_anew() {
    both("image2451-makes", |actor, wide| {
        let mut compared = Compared::default();
        for (name, how) in [("CREATE_NEW", 1), ("CREATE_ALWAYS", 2), ("OPEN_ALWAYS", 4), ("TRUNCATE_EXISTING", 5)] {
            for (access_name, access) in [("GENERIC_WRITE", GENERIC_WRITE), ("GENERIC_READ", GENERIC_READ), ("0", 0)] {
                for kind in KINDS {
                    fresh(wide);
                    let holder = Holder::new(wide, kind).unwrap();
                    let said = actor.tried(TARGET, access, 7, how, 0);
                    compared.case(&format!("{name} {access_name}"), kind, &format!("{said}; {}", actor.state(TARGET)));
                    holder.let_go();
                }
            }
        }
    });
}

#[test]
fn a_loaded_file_is_deleted_renamed_and_replaced_only_as_on_windows() {
    type Case = (&'static str, fn(&mut Actor), fn(&mut Actor) -> String);
    fn nothing(_: &mut Actor) {}
    fn linked(actor: &mut Actor) {
        assert_eq!(actor.link(THIRD, TARGET), "ok");
    }
    fn other(_: &mut Actor) {
        small_file(OTHER);
    }
    let cases: [Case; 23] = [
        ("DeleteFile", nothing, |a| a.delete(TARGET)),
        ("DELETE_ON_CLOSE READ", nothing, |a| a.tried(TARGET, GENERIC_READ, 7, OPEN_EXISTING, DELETE_ON_CLOSE)),
        ("FileDispositionInfo", nothing, |a| a.disposed(None)),
        ("FileDispositionInfoEx 1 (delete)", nothing, |a| a.disposed(Some(1))),
        ("FileDispositionInfoEx 3 (posix)", nothing, |a| a.disposed(Some(3))),
        ("FileDispositionInfoEx 5 (image check)", nothing, |a| a.disposed(Some(5))),
        ("FileDispositionInfoEx 7 (posix, image check)", nothing, |a| a.disposed(Some(7))),
        ("MoveFile away", nothing, |a| a.rename(TARGET, THIRD, 0)),
        ("FileRenameInfo away", nothing, |a| a.renamed(TARGET, THIRD, 3, 0)),
        ("MoveFileEx REPLACE over it", other, |a| a.rename(OTHER, TARGET, 1)),
        ("MoveFileEx REPLACE|COPY_ALLOWED over it", other, |a| a.rename(OTHER, TARGET, 3)),
        ("FileRenameInfo over it", other, |a| a.renamed(OTHER, TARGET, 3, 1)),
        ("FileRenameInfoEx 3 (posix) over it", other, |a| a.renamed(OTHER, TARGET, 22, 3)),
        ("CopyFile over it", other, |a| a.copy(OTHER, TARGET)),
        ("CopyFile of it", nothing, |a| a.copy(TARGET, THIRD)),
        ("ReplaceFile it, backup", other, |a| {
            let names = [a.name(0, TARGET), a.name(1, OTHER), a.name(2, THIRD)];
            a.k32("ReplaceFileW", &[names[0], names[1], names[2], 0, 0, 0])
        }),
        ("ReplaceFile it, no backup", other, |a| {
            let names = [a.name(0, TARGET), a.name(1, OTHER)];
            a.k32("ReplaceFileW", &[names[0], names[1], 0, 0, 0, 0])
        }),
        ("MoveFileEx it over a file", |_| small_file(THIRD), |a| a.rename(TARGET, THIRD, 1)),
        ("SetFileAttributes READONLY", nothing, |a| {
            let name = a.name(0, TARGET);
            a.k32("SetFileAttributesW", &[name, 1])
        }),
        ("CreateHardLink", nothing, |a| a.link(THIRD, TARGET)),
        ("a hard link made before deleted", linked, |a| a.delete(THIRD)),
        ("its name deleted, a hard link left", linked, |a| a.delete(TARGET)),
        ("a hard link of it opened to write", linked, |a| a.tried(THIRD, GENERIC_WRITE, 7, OPEN_EXISTING, 0)),
    ];
    both("image2451-changes", |actor, wide| {
        let mut compared = Compared::default();
        for (case, before, run) in cases {
            for kind in KINDS {
                fresh(wide);
                before(actor);
                let holder = Holder::new(wide, kind).unwrap();
                let said = run(actor);
                let states = actor.states();
                compared.case(case, kind, &format!("{said}; {states}"));
                holder.let_go();
                // (The table keeps nothing of it.)
                assert_eq!(shares::with(|s| s.loaded_as(&host(TARGET).to_string_lossy())), None, "{kind}: {case}");
            }
        }
        // (But for "exclusive": OTW renames a folder a file in it is open
        // in by a handle, loaded or not.)
        let kinds = &KINDS[..5];
        each(actor, wide, &mut compared, kinds, "its folder renamed", nothing, |a| {
            let said = a.rename("C:\\w", "C:\\w2", 0);
            if said == "ok" {
                assert_eq!(a.rename("C:\\w2", "C:\\w", 0), "ok");
            }
            format!("{said}; {}", a.states())
        });
    });
}

#[test]
fn one_of_two_names_of_a_loaded_file_goes_where_windows_lets_it() {
    type Case = (&'static str, fn(&mut Actor) -> String);
    let cases: [Case; 7] = [
        ("DELETE_ON_CLOSE READ", |a| a.tried(TARGET, GENERIC_READ, 7, OPEN_EXISTING, DELETE_ON_CLOSE)),
        ("FileDispositionInfo", |a| a.disposed(None)),
        ("FileDispositionInfoEx 1", |a| a.disposed(Some(1))),
        ("FileDispositionInfoEx 5", |a| a.disposed(Some(5))),
        ("FileDispositionInfoEx 7", |a| a.disposed(Some(7))),
        ("MoveFileEx REPLACE over it", |a| a.rename(OTHER, TARGET, 1)),
        ("FileRenameInfoEx 3 over it", |a| a.renamed(OTHER, TARGET, 22, 3)),
    ];
    both("image2451-names", |actor, wide| {
        let mut compared = Compared::default();
        for (case, run) in cases {
            for kind in &KINDS[..5] {
                fresh(wide);
                assert_eq!(actor.link(THIRD, TARGET), "ok");
                let holder = Holder::new(wide, kind).unwrap();
                small_file(OTHER);
                let said = run(actor);
                let states = format!("target {}, third {}", actor.state(TARGET), actor.state(THIRD));
                compared.case(&format!("two names, {case}"), kind, &format!("{said}; {states}"));
                // The name that is left is the loaded file's.
                if ["exe", "dll", "image"].contains(kind) {
                    assert_eq!(actor.tried(THIRD, GENERIC_WRITE, 7, OPEN_EXISTING, 0), "err 32", "{kind}: {case}, by the other name");
                }
                holder.let_go();
                assert_eq!(actor.tried(THIRD, GENERIC_WRITE, 7, OPEN_EXISTING, 0), "ok", "{kind}: {case}, let go");
            }
        }
    });
}

#[test]
fn the_refusal_ends_with_the_last_free_library_and_with_the_process_however_it_ends() {
    both("image2451-ends", |actor, wide| {
        let mut compared = Compared::default();
        for kind in &KINDS[1..] {
            fresh(wide);
            Holder::new(wide, kind).unwrap().let_go();
            compared.case("let go", kind, &actor.try_both());
        }
        // Loaded twice, freed once; and by two processes.
        fresh(wide);
        let mut holder = Holder::new(wide, "dll").unwrap();
        assert_eq!(holder.process.load(TARGET, 0), holder.module, "the same module");
        holder.process.free(holder.module);
        compared.case("loaded twice, freed once", "dll", &actor.try_both());
        let second = Holder::new(wide, "dll").unwrap();
        holder.let_go();
        assert_eq!(actor.try_both(), "write err 32, delete err 5; I", "the other process has it still");
        second.let_go();
        assert_eq!(actor.try_both(), "write ok, delete ok; -");
        // A process that ends without freeing anything: ExitProcess, then
        // TerminateProcess and a crash, which end it from outside. Its
        // handle is kept.
        for how in ["ended", "terminated", "crashed"] {
            for kind in ["exe", "dll"] {
                fresh(wide);
                let holder = Holder::new(wide, kind).unwrap();
                compared.case(&format!("in a child before it {how}"), kind, &actor.try_both());
                let pid = holder.process.0.pid();
                let kept = actor.0.k32("OpenProcess", &[0x1F_FFFF, 0, u64::from(pid)]);
                assert_ne!(kept, 0);
                match how {
                    "terminated" => assert_eq!(actor.k32("TerminateProcess", &[kept, 7]), "ok"),
                    "crashed" => assert!(kobj::end(pid, 0xC000_0005)),
                    _ => assert!(kobj::end(pid, 0)),
                }
                compared.case(&format!("the child {how}, its handle kept"), kind, &actor.try_both());
                actor.0.k32("CloseHandle", &[kept]);
                holder.process.0.end();
            }
        }
    });
}

#[test]
fn a_file_a_handle_writes_or_does_not_share_reading_is_not_loaded() {
    both("image2451-before", |actor, wide| {
        for (name, access) in [("READ", GENERIC_READ), ("READ|WRITE", GENERIC_READ | GENERIC_WRITE), ("DELETE", DELETE)] {
            for kind in &KINDS[1..] {
                let want = windows(&format!("held after an open {name} share 0,R,RW,RWD"), kind);
                let (want, then) = want.split_once(", then ").unwrap_or((want, ""));
                let mut said = Vec::new();
                for share in [0, 1, 3, 7] {
                    fresh(wide);
                    let file = actor.open(TARGET, access, share, OPEN_EXISTING, 0).unwrap();
                    let held = Holder::new(wide, kind);
                    said.push(held.as_ref().map_or_else(String::clone, |_| "ok".into()));
                    if let (Ok(_), Some(want)) = (&held, then.strip_prefix("FileDispositionInfo ").filter(|_| share == 7)) {
                        assert_eq!(actor.dispose(file, None), want, "{kind}: a handle opened before may not delete it");
                    }
                    actor.0.k32("CloseHandle", &[file]);
                    if let Ok(holder) = held {
                        holder.let_go();
                    }
                }
                assert_eq!(said.join(", "), want, "{kind} after an open {name}");
            }
        }
    });
}

#[test]
fn the_c_library_and_the_shell_say_a_loaded_file_is_in_use() {
    both("image2451-crt", |actor, wide| {
        let mut compared = Compared::default();
        for kind in &KINDS[..5] {
            for mode in ["rb", "r+b", "ab", "wb", "w+b"] {
                fresh(wide);
                let holder = Holder::new(wide, kind).unwrap();
                let (path, how) = (actor.name(0, TARGET), actor.name(1, mode));
                let file = actor.0.call("msvcrt.dll", "_wfopen", &[path, how]).0;
                let said = if file != 0 {
                    actor.0.call("msvcrt.dll", "fclose", &[file]);
                    "ok errno 0 dos 0".into()
                } else {
                    format!("NULL errno {} dos {}", errno(actor, "_errno"), errno(actor, "__doserrno"))
                };
                compared.case(&format!("_wfopen {mode}"), kind, &said);
                holder.let_go();
            }
            fresh(wide);
            let holder = Holder::new(wide, kind).unwrap();
            let path = actor.name(0, TARGET);
            let removed = actor.0.call("msvcrt.dll", "_wremove", &[path]).0 as i32;
            let said = if removed == 0 { "0 errno 0 dos 0".into() } else { format!("{removed} errno {} dos {}", errno(actor, "_errno"), errno(actor, "__doserrno")) };
            compared.case("_wremove", kind, &said);
            holder.let_go();
            for (what, function) in [("delete", 3), ("copy over it", 2), ("move over it", 1), ("rename", 4)] {
                fresh(wide);
                small_file(OTHER);
                let holder = Holder::new(wide, kind).unwrap();
                let from = actor.name(0, if function == 1 || function == 2 { OTHER } else { TARGET });
                let to = actor.name(1, if function == 4 { THIRD } else { TARGET });
                let to = if function == 3 { 0 } else { to };
                // SHFILEOPSTRUCTW: FOF_SILENT, _NOCONFIRMATION, _NOERRORUI,
                // _NOCONFIRMMKDIR.
                let (pointer, mut info) = (if wide { 8 } else { 4 }, vec![0u8; 64]);
                info[pointer..pointer + 4].copy_from_slice(&(function as u32).to_le_bytes());
                info[2 * pointer..2 * pointer + 4].copy_from_slice(&(from as u32).to_le_bytes());
                info[3 * pointer..3 * pointer + 4].copy_from_slice(&(to as u32).to_le_bytes());
                info[4 * pointer..4 * pointer + 2].copy_from_slice(&0x614u16.to_le_bytes());
                actor.0.m.write_bytes(INFO, &info).unwrap();
                let code = actor.0.call("shell32.dll", "SHFileOperationW", &[u64::from(INFO)]).0 as u32;
                let code = if code == 0 { "0".into() } else { format!("{code:#x}") };
                let states = actor.states();
                compared.case(&format!("SHFileOperation {what}"), kind, &format!("{code} aborted 0; {states}"));
                holder.let_go();
            }
        }
    });
}

/// The C library's `errno` (`_errno`) or `_doserrno`.
fn errno(actor: &mut Actor, name: &str) -> u32 {
    let at = actor.0.call("msvcrt.dll", name, &[]).0 as u32;
    actor.0.m.read_u32(at).unwrap()
}

#[test]
fn replace_file_puts_a_new_file_in_the_place_of_a_loaded_one_as_on_windows() {
    const MISSING: &str = "C:\\w\\missing.bin";
    // (The case, what is replaced, by what, whether with a backup and the
    // backup's name, what is open and what it shares.)
    type Case = (&'static str, &'static str, &'static str, Option<&'static str>, Option<(&'static str, u64)>);
    let cases: [Case; 15] = [
        ("no backup", TARGET, OTHER, None, None),
        ("no backup, twice", TARGET, OTHER, None, None),
        ("a backup there already", TARGET, OTHER, Some(THIRD), None),
        ("a loaded file as the backup", THIRD, OTHER, Some(TARGET), None),
        ("with a loaded file", OTHER, TARGET, None, None),
        ("of a file not there, with it", MISSING, TARGET, None, None),
        ("by a file not there", TARGET, MISSING, None, None),
        ("by a file not there, backup", TARGET, MISSING, Some(THIRD), None),
        ("read-only", TARGET, OTHER, None, None),
        ("read by a handle sharing R", TARGET, OTHER, None, Some((TARGET, 1))),
        ("read by a handle sharing RD", TARGET, OTHER, None, Some((TARGET, 5))),
        ("read by a handle sharing RWD", TARGET, OTHER, None, Some((TARGET, 7))),
        ("read by a handle sharing RWD, backup", TARGET, OTHER, Some(THIRD), Some((TARGET, 7))),
        ("the new one read by a handle sharing R", TARGET, OTHER, None, Some((OTHER, 1))),
        ("the new one read by a handle sharing RWD", TARGET, OTHER, None, Some((OTHER, 7))),
    ];
    both("image2451-replace", |actor, wide| {
        let mut compared = Compared::default();
        for (case, old, new, backup, opened) in cases {
            for kind in KINDS {
                if opened.is_some() && !["none", "dll"].contains(&kind) {
                    continue;
                }
                fresh(wide);
                let holder = Holder::new(wide, kind).unwrap();
                small_file(OTHER);
                if case == "a backup there already" || case == "a loaded file as the backup" {
                    small_file(THIRD);
                }
                if case == "read-only" {
                    let name = actor.name(0, TARGET);
                    actor.k32("SetFileAttributesW", &[name, 1]);
                }
                let file = opened.map(|(path, share)| actor.open(path, GENERIC_READ, share, OPEN_EXISTING, 0).unwrap());
                let names = [actor.name(0, old), actor.name(1, new), actor.name(2, backup.unwrap_or(""))];
                let args = [names[0], names[1], if backup.is_some() { names[2] } else { 0 }, 0, 0, 0];
                let mut said = actor.k32("ReplaceFileW", &args);
                if case == "no backup, twice" {
                    small_file(OTHER);
                    said = actor.k32("ReplaceFileW", &args);
                }
                if let Some(file) = file {
                    actor.0.k32("CloseHandle", &[file]);
                }
                let mut besides: Vec<String> = ::std::fs::read_dir(host("C:\\w")).unwrap().map(|entry| entry.unwrap().file_name().into_string().unwrap()).collect();
                besides.retain(|name| !["target.dll", "other.bin", "third.bin"].contains(&name.as_str()));
                let besides = match besides.as_slice() {
                    [] => "nothing".into(),
                    [name] => {
                        let state = actor.state(&format!("C:\\w\\{name}"));
                        let (stem, rest) = name.split_once("~RF").unwrap();
                        // (The probe's exe has another name than its DLL.)
                        let stem = if kind == "exe" { stem.replace(".dll", ".exe") } else { stem.into() };
                        assert!(rest.len() == 9 && u32::from_str_radix(&rest[..5], 16).is_ok(), "{name}");
                        format!("{state} attributes 0x20 {stem}~RFxxxxx{}", &rest[5..])
                    }
                    more => panic!("{more:?}"),
                };
                let states = actor.states();
                compared.case(&format!("ReplaceFile {case}"), kind, &format!("{said}; {states}, besides: {besides}"));
                holder.let_go();
            }
        }
    });
}

#[test]
fn an_updater_renames_what_runs_puts_the_new_file_there_and_deletes_the_old_one_later() {
    both("image2451-update", |actor, wide| {
        for kind in ["exe", "dll", "image"] {
            fresh(wide);
            let holder = Holder::new(wide, kind).unwrap();
            let image = ::std::fs::read(host(TARGET)).unwrap();
            let mut said = format!("rename {}", actor.rename(TARGET, THIRD, 0));
            said += &format!(", write by the new name {}", actor.tried(THIRD, GENERIC_WRITE, 7, OPEN_EXISTING, 0));
            said += &format!(", delete by the new name {}", actor.delete(THIRD));
            ::std::fs::write(host("C:\\new.dll"), &image).unwrap();
            said += &format!(", the old name made anew {}", actor.copy("C:\\new.dll", TARGET));
            said += &format!(", written {}", actor.tried(TARGET, GENERIC_WRITE, 0, OPEN_EXISTING, 0));
            said += &format!(", the new file deleted {}", actor.delete(TARGET));
            said += &format!(", moved back {}", actor.rename(THIRD, TARGET, 0));
            said += &format!(", delete {}", actor.delete(TARGET));
            assert_eq!(holder.kind, kind);
            holder.let_go();
            said += &format!(", let go, delete {}", actor.delete(TARGET));
            // (Which module the DLL's names load is not the file's matter.)
            let want: Vec<&str> = windows("update", kind).split(", ").filter(|part| !part.contains("module")).collect();
            assert_eq!(said, want.join(", "), "{kind}");
        }
    });
}

#[test]
fn an_nsis_uninstaller_runs_from_a_copy_and_deletes_the_original_once_it_ended() {
    both("image2451-nsis", |actor, wide| {
        fresh(wide);
        // The uninstaller copies itself to Temp and starts the copy.
        ::std::fs::create_dir_all(host("C:\\Temp")).unwrap();
        let uninstaller = Holder::new(wide, "exe").unwrap();
        let mut copy = Actor::new(wide);
        assert_eq!(copy.copy(TARGET, "C:\\Temp\\Un_A.exe"), "ok");
        let (pid, token) = (copy.0.pid(), copy.0.ctx.shared.borrow().token.clone());
        assert_eq!(loaded::may_run(&token, b"C:\\Temp\\Un_A.exe"), Ok(()));
        loaded::runs(pid, &token, b"C:\\Temp\\Un_A.exe");
        // It waits for the original by trying to delete it.
        assert_eq!(copy.delete(TARGET), "err 5");
        uninstaller.let_go();
        assert_eq!(copy.delete(TARGET), "ok", "the original has ended");
        // A plug-in: unpacked, loaded, freed, deleted.
        ::std::fs::write(host("C:\\Temp\\System.dll"), pe(wide, true, &[], &["Call"])).unwrap();
        let plug_in = copy.load("C:\\Temp\\System.dll", 0);
        assert_ne!(plug_in, 0);
        assert_eq!(copy.delete("C:\\Temp\\System.dll"), "err 5");
        copy.free(plug_in);
        assert_eq!(copy.delete("C:\\Temp\\System.dll"), "ok");
        // Its own file is not deleted while it runs, but by whoever comes
        // after.
        assert_eq!(copy.delete("C:\\Temp\\Un_A.exe"), "err 5");
        copy.0.end();
        assert_eq!(actor.delete("C:\\Temp\\Un_A.exe"), "ok");
    });
}

#[test]
fn a_dll_another_loaded_one_needs_is_let_go_with_it() {
    both("image2451-needs", |actor, wide| {
        fresh(wide);
        ::std::fs::write(host("C:\\w\\low.dll"), pe(wide, true, &[], &["low"])).unwrap();
        ::std::fs::write(host("C:\\w\\top.dll"), pe(wide, true, &[("low.dll", &["low"])], &["top"])).unwrap();
        let mut user = Actor::new(wide);
        user.0.ctx.shared.borrow_mut().program_path = b"C:\\w\\app.exe".to_vec();
        let top = user.load("C:\\w\\top.dll", 0);
        assert_ne!(top, 0, "{}", user.said(false));
        let low = user.load("C:\\w\\low.dll", 0);
        user.free(low);
        assert_eq!(actor.delete("C:\\w\\low.dll"), "err 5", "top.dll needs it");
        user.free(top);
        assert_eq!(actor.delete("C:\\w\\low.dll"), "ok");
        assert_eq!(actor.delete("C:\\w\\top.dll"), "ok");
        user.0.end();
    });
}

#[test]
fn a_loaded_file_is_the_same_by_a_redirected_path_and_in_any_case() {
    // A 32-bit process's System32 is SysWOW64.
    let _drive = crate::win32::crt::TestDir::drive("image2451-paths");
    ::std::fs::create_dir_all(host("C:\\Windows\\SysWOW64")).unwrap();
    ::std::fs::write(host("C:\\Windows\\SysWOW64\\mine.dll"), pe(false, true, &[], &["mine"])).unwrap();
    let mut narrow = Actor::new(false);
    let mut wide = Actor::new(true);
    let module = narrow.load("C:\\Windows\\System32\\mine.dll", 0);
    assert_ne!(module, 0, "{}", narrow.said(false));
    assert_eq!(wide.delete("C:\\Windows\\SysWOW64\\mine.dll"), "err 5");
    assert_eq!(wide.tried("C:\\Windows\\SysWOW64\\MINE.DLL", GENERIC_WRITE, 7, OPEN_EXISTING, 0), "err 32");
    assert_eq!(narrow.delete("C:\\Windows\\System32\\mine.dll"), "err 5");
    narrow.free(module);
    assert_eq!(wide.delete("C:\\Windows\\SysWOW64\\mine.dll"), "ok");
    narrow.0.end();
    wide.0.end();
}

#[test]
fn nothing_on_the_disk_says_a_file_is_loaded() {
    both("image2451-disk", |_, wide| {
        fresh(wide);
        let listed = || {
            let mut names: Vec<_> = ::std::fs::read_dir(host("C:\\w")).unwrap().map(|entry| entry.unwrap().file_name()).collect();
            names.sort();
            let metadata = ::std::fs::metadata(host(TARGET)).unwrap();
            (names, metadata.len(), metadata.modified().unwrap(), metadata.permissions())
        };
        let before = listed();
        let holder = Holder::new(wide, "dll").unwrap();
        assert_eq!(listed(), before);
        assert!(shares::with(|s| s.loaded_as(&host(TARGET).to_string_lossy())).is_some());
        holder.let_go();
        assert_eq!(listed(), before);
        assert_eq!(shares::with(|s| s.loaded_as(&host(TARGET).to_string_lossy())), None);
    });
}
