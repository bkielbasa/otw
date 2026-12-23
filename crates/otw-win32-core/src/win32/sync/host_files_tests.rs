//! Every host file a process takes for a guest's file goes back once the
//! guest let go of it (#1493): closed by CloseHandle, UnmapViewOfFile and
//! FindClose, or with the process. Each open file held two (its handle's
//! and the one published for another process to duplicate out of it,
//! #1429); a unit test's state that went with files open kept the second
//! for the rest of the run, about 220 by the end of the core's tests,
//! where macOS allows 256. An open file holds one now, shared by its
//! handle, the published entry and every DuplicateHandle copy of it, in
//! this process or another (#1500).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::refuse_tests::{with_probe, Probe};
use crate::kernel::memory::GuestMemory;
use crate::win32::ApiContext;

const PATH: u32 = 0x6C00;
const PATTERN: u32 = 0x6D00;
const FIND_DATA: u32 = 0x7000;
const BUF: u32 = 0x6A00;
const COUNT: u32 = 0x6B00;
const FILES: u32 = 20;

pub(super) fn folder(tag: &str) -> crate::win32::crt::TestDir {
    let drive = crate::win32::crt::TestDir::drive(&format!("host1493-{tag}"));
    std::fs::create_dir_all(drive.join("Host1493")).unwrap();
    drive
}

/// The host files of the test's folder open in this process (0 where the
/// host does not say).
pub(super) fn open_in(drive: &crate::win32::crt::TestDir) -> usize {
    crate::host_fds::open_in(&drive.join("Host1493")).unwrap_or(0)
}

/// File `n` of the folder, made when missing, read and write, shared.
fn open(p: &mut Probe, n: u32) -> u64 {
    p.m.write_bytes(PATH, format!("C:\\Host1493\\f{n}.data\0").as_bytes()).unwrap();
    let f = p.k32("CreateFileA", &[u64::from(PATH), 0xC000_0000, 3, 0, 4, 0, 0]).0;
    assert_ne!(f as u32, u32::MAX, "CreateFileA f{n}");
    f
}

/// Files opened, written, mapped (a writable view: the file's shared
/// cache, #1401) and searched for, each let go of: their handles, views
/// and searches.
fn use_and_close(p: &mut Probe) {
    let mut files = Vec::new();
    for n in 0..FILES {
        let f = open(p, n);
        p.m.write_bytes(BUF, b"abcd").unwrap();
        assert_eq!(p.k32("WriteFile", &[f, u64::from(BUF), 4, u64::from(COUNT), 0]).0, 1);
        files.push(f);
    }
    for &f in files.iter().step_by(3) {
        // PAGE_READWRITE, the file's size; FILE_MAP_WRITE.
        let mapping = p.k32("CreateFileMappingA", &[f, 0, 4, 0, 0, 0]).0;
        assert_ne!(mapping, 0);
        let view = p.k32("MapViewOfFile", &[mapping, 2, 0, 0, 0]).0;
        assert_ne!(view, 0);
        assert_eq!(p.k32("CloseHandle", &[mapping]).0, 1);
        assert_eq!(p.k32("UnmapViewOfFile", &[view]).0, 1);
    }
    p.m.write_bytes(PATTERN, b"C:\\Host1493\\*\0").unwrap();
    let search = p.k32("FindFirstFileA", &[u64::from(PATTERN), u64::from(FIND_DATA)]).0;
    assert_ne!(search as u32, u32::MAX);
    assert_eq!(p.k32("FindClose", &[search]).0, 1);
    for f in files {
        assert_eq!(p.k32("CloseHandle", &[f]).0, 1);
    }
}

#[test]
fn a_process_that_closed_its_files_views_and_searches_holds_no_host_file() {
    for wide in [true, false] {
        let drive = folder(&format!("closed-{wide}"));
        with_probe(wide, |p| {
            open(p, 99);
            let one = open_in(&drive);
            assert!(one > 0 || crate::host_fds::open_in(&drive).is_none(), "a file open is seen open");
            for round in 0..3 {
                use_and_close(p);
                // (Only the first file, still open, is.)
                assert_eq!(open_in(&drive), one, "round {round}: host files left of closed ones");
            }
        });
    }
}

#[test]
fn a_process_gone_with_files_open_gives_their_host_files_back() {
    // A process of its own beside the test's (as the cross-process tests'
    // are), and the test's own (`ApiContext::default`).
    for (tag, own) in [("probe", true), ("state", false)] {
        let drive = folder(tag);
        if own {
            with_probe(false, |p| {
                for n in 0..FILES {
                    open(p, n);
                }
                assert!(open_in(&drive) >= FILES as usize || crate::host_fds::open_in(&drive).is_none());
            });
        } else {
            let ctx = ApiContext::default();
            for n in 0..FILES {
                let path = format!("C:\\Host1493\\f{n}.data");
                let file = crate::win32::crt::open_file(&ctx, path.as_bytes(), true, true, true, false, false).expect("opened");
                // (Published as CreateFile's are, #1429.)
                crate::win32::ipc::export(&ctx, file);
            }
            drop(ctx);
        }
        assert_eq!(open_in(&drive), 0, "{tag}: host files left of a process gone");
    }
}

/// A process of the harness for the cross-process cases (64-bit).
pub(super) struct Proc {
    pub(super) ctx: ApiContext,
    pub(super) m: crate::win32::gdi::dib_view_tests::Views,
}

impl Proc {
    pub(super) fn k32(&mut self, name: &str, args: &[u64]) -> u64 {
        use crate::kernel::syscall::{Args, SystemCalls};
        self.ctx.shared.borrow_mut().last_error = 0;
        let import = crate::kernel::pe::ImportName::ByName(name.into());
        let outcome = SystemCalls::call(&self.ctx, &mut self.m, "kernel32.dll", &import, &Args::from_wide(args, true), 0).unwrap_or_else(|| panic!("{name}"));
        outcome.wide.unwrap_or(u64::from(outcome.value))
    }

    pub(super) fn pid(&self) -> u32 {
        self.ctx.shared.borrow().pid
    }

    /// DuplicateHandle of `from`'s `handle` into `to`, DUPLICATE_SAME_ACCESS.
    pub(super) fn dup(&mut self, from: u64, handle: u64, to: u64) -> u64 {
        assert_eq!(self.k32("DuplicateHandle", &[from, handle, to, u64::from(COUNT), 0, 0, 2]), 1, "DuplicateHandle {handle:#x}");
        self.m.read_u64(COUNT).unwrap()
    }

    fn write(&mut self, file: u64, bytes: &[u8]) {
        self.m.write_bytes(BUF, bytes).unwrap();
        assert_eq!(self.k32("WriteFile", &[file, u64::from(BUF), bytes.len() as u64, u64::from(COUNT + 8), 0]), 1);
    }

    fn read(&mut self, file: u64, n: u32) -> Vec<u8> {
        assert_eq!(self.k32("ReadFile", &[file, u64::from(BUF), u64::from(n), u64::from(COUNT + 8), 0]), 1);
        let got = self.m.read_u32(COUNT + 8).unwrap();
        self.m.read_bytes(BUF, got as usize).unwrap()
    }

    /// SetFilePointer(FILE_CURRENT): where the handle is.
    fn at(&mut self, file: u64) -> u64 {
        self.k32("SetFilePointer", &[file, 0, 0, 1])
    }
}

/// A parent with `files` files of the test's folder open (each written "abcd"),
/// the child it started, and the parent's handle to the child.
pub(super) fn parent_and_child(files: u32) -> (Proc, Proc, Vec<u64>, u64) {
    let ctx = ApiContext::default();
    let pid = crate::win32::kobj::with(|k| k.new_pid(0, false));
    {
        let mut shared = ctx.shared.borrow_mut();
        shared.x64 = true;
        shared.pid = pid;
    }
    let mut parent = Proc { ctx, m: crate::win32::gdi::dib_view_tests::Views::new(8) };
    let mut handles = Vec::new();
    for n in 0..files {
        parent.m.write_bytes(PATH, format!("C:\\Host1493\\x{n}.data\0").as_bytes()).unwrap();
        // GENERIC_READ | GENERIC_WRITE, every sharing, CREATE_ALWAYS.
        let f = parent.k32("CreateFileA", &[u64::from(PATH), 0xC000_0000, 7, 0, 2, 0x80, 0]);
        assert_ne!(f as u32, u32::MAX, "CreateFileA x{n}");
        parent.write(f, b"abcd");
        handles.push(f);
    }
    let mut started = crate::win32::spawn::prepare(&parent.ctx, b"C:\\CHILD.EXE", b"CHILD.EXE", b"", crate::win32::LaunchOptions::default(), true);
    let ctx = ApiContext { shared: started.state(), ..Default::default() };
    ctx.shared.borrow_mut().x64 = true;
    let child = Proc { ctx, m: crate::win32::gdi::dib_view_tests::Views::new(8) };
    // PROCESS_ALL_ACCESS.
    let process = parent.k32("OpenProcess", &[0x001F_FFFF, 0, u64::from(child.pid())]);
    assert_ne!(process, 0);
    (parent, child, handles, process)
}

/// N files open cost N host files (#1500), not 2N: the published entry
/// another process could duplicate a file out of shares the handle's
/// host file. A DuplicateHandle copy, in the process, pushed into another
/// one, pulled out by it and pushed back, is the same file object (its
/// position too, as on Windows) and costs none; all closed, or the
/// processes gone, none is left.
#[test]
fn an_open_file_and_its_copies_in_any_process_hold_one_host_file() {
    const N: u32 = 6;
    for end in [false, true] {
        let drive = folder(&format!("one-{end}"));
        let measured = crate::host_fds::open_in(&drive.join("Host1493")).is_some();
        let (mut parent, mut child, files, process) = parent_and_child(N);
        if measured {
            assert_eq!(open_in(&drive), N as usize, "one host file a file");
        }
        let me = u64::MAX;
        // In the process: the same position.
        let here = parent.dup(me, files[0], me);
        parent.k32("SetFilePointer", &[files[0], 1, 0, 0]);
        assert_eq!(parent.read(here, 2), b"bc", "the copy reads at the handle's position");
        assert_eq!(parent.at(files[0]), 3);
        // Pushed into the child: one each still.
        let theirs: Vec<u64> = files.iter().map(|&f| parent.dup(me, f, process)).collect();
        // Pulled out of the parent by the child.
        let parent_process = child.k32("OpenProcess", &[0x0040, 0, u64::from(parent.pid())]); // PROCESS_DUP_HANDLE
        assert_ne!(parent_process, 0);
        let pulled = child.dup(parent_process, files[1], me);
        if measured {
            assert_eq!(open_in(&drive), N as usize, "copies in either process cost no host file");
        }
        // The child's copy reads and writes the same file, at the same
        // position as the parent's handle.
        assert_eq!(child.read(theirs[0], 1), b"d", "where the parent's handle was (3)");
        assert_eq!(parent.at(files[0]), 4, "moved by the child's read");
        child.write(theirs[0], b"xy");
        assert_eq!(parent.at(here), 6);
        parent.k32("SetFilePointer", &[files[0], 0, 0, 0]);
        assert_eq!(parent.read(files[0], 16), b"abcdxy");
        assert_eq!(child.read(pulled, 4), b"", "the pulled copy is at the parent's handle's end");
        child.k32("SetFilePointer", &[pulled, 0, 0, 0]);
        child.write(pulled, b"Z");
        // Pushed back into the parent.
        let back_process = child.k32("OpenProcess", &[0x0040, 0, u64::from(parent.pid())]);
        let back = child.dup(me, theirs[1], back_process);
        assert_eq!(parent.read(back, 4), b"bcd", "after the child's Z: the same position");
        parent.k32("SetFilePointer", &[back, 0, 0, 0]);
        assert_eq!(parent.read(back, 4), b"Zbcd");
        if measured {
            assert_eq!(open_in(&drive), N as usize, "and back: no more");
        }
        if end {
            // The processes go with every handle open.
            // (Each as a process's end does, `ended_pid`.)
            let (child_pid, parent_pid) = (child.pid(), parent.pid());
            drop(child);
            crate::win32::kobj::with(|k| k.close_all(child_pid));
            drop(parent);
            crate::win32::kobj::with(|k| k.close_all(parent_pid));
        } else {
            for f in theirs.into_iter().chain([pulled, parent_process, back_process]) {
                assert_eq!(child.k32("CloseHandle", &[f]), 1);
            }
            for f in files.iter().copied().chain([here, back, process]) {
                assert_eq!(parent.k32("CloseHandle", &[f]), 1);
            }
            if measured {
                assert_eq!(open_in(&drive), 0, "all closed");
            }
            let (child_pid, parent_pid) = (child.pid(), parent.pid());
            drop(child);
            crate::win32::kobj::with(|k| k.close_all(child_pid));
            drop(parent);
            crate::win32::kobj::with(|k| k.close_all(parent_pid));
        }
        if measured {
            assert_eq!(open_in(&drive), 0, "end {end}: host files left");
        }
    }
}
