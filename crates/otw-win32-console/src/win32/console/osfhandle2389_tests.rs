//! `GetFileType` and `_open_osfhandle` answer and take the handles
//! Windows' do and refuse the rest (#2389, #2594,
//! testdata/crt2388-windows.txt): the handles are made by the calls a
//! program makes them with.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use otw_win32_core::kernel::pe::ImportName;
use otw_win32_core::kernel::syscall::{Args, SystemCalls};
use otw_win32_core::win32::nt6::testing::{guest_string, Sparse};
use otw_win32_core::win32::{ApiContext, GuestMemory, GuestMemoryAt};

const WINDOWS: &str = include_str!("../../../../otw-win32-core/src/win32/testdata/crt2388-windows.txt");
const OUT: u64 = 0x2000;
const TEXT: u64 = 0x3000;

struct Program {
    ctx: ApiContext,
    m: Sparse,
}

impl Program {
    fn new(x64: bool) -> Self {
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().x64 = x64;
        ctx.shared.borrow_mut().pid = otw_win32_core::win32::kobj::with(|k| k.new_pid(0, false));
        Self { ctx, m: Sparse::new(if x64 { 8 } else { 4 }) }
    }

    fn call(&mut self, dll: &str, name: &str, args: &[u64]) -> u64 {
        let x64 = self.m.ptr_size() == 8;
        let import = ImportName::ByName(name.into());
        let outcome = self.ctx.call(&mut self.m, dll, &import, &Args::new(args.to_vec(), x64), 0).unwrap_or_else(|| panic!("{dll} {name}"));
        if x64 { outcome.wide.unwrap_or(u64::from(outcome.value)) } else { u64::from(outcome.value) }
    }

    fn kernel(&mut self, name: &str, args: &[u64]) -> u64 {
        self.call("KERNEL32.dll", name, args)
    }

    fn set_last_error(&mut self, error: u32) {
        self.ctx.shared.borrow_mut().last_error = error;
        let teb = self.m.current_tib();
        self.m.write_u32(teb + otw_win32_core::win32::native::TEB_LAST_ERROR, error).unwrap();
    }

    fn text(&mut self, function: &str, text: &str) -> u64 {
        self.m.write_bytes_at(TEXT, &guest_string(function, text)).unwrap();
        TEXT
    }

    fn open(&mut self, path: &str, access: u64, flags: u64) -> u64 {
        let path = self.text("CreateFileA", path);
        self.kernel("CreateFileA", &[path, access, 3, 0, 3, flags, 0])
    }

    /// What the call left at `OUT`: a handle.
    fn out(&mut self, at: u64) -> u64 {
        self.m.read_ptr_at(OUT + at).unwrap()
    }

    fn duplicate(&mut self, handle: u64) -> u64 {
        let me = self.kernel("GetCurrentProcess", &[]);
        assert_ne!(self.kernel("DuplicateHandle", &[me, handle, me, OUT, 0, 0, 2]), 0);
        self.out(0)
    }

    /// The handle the probe calls `what`, made here.
    fn handle(&mut self, what: &str) -> u64 {
        const READ: u64 = 0x8000_0000;
        const BOTH: u64 = 0xC000_0000;
        let all_ones = if self.m.ptr_size() == 8 { u64::MAX } else { u64::from(u32::MAX) };
        match what {
            "file" | "a handle the first time" | "the same handle again" => self.open(r"C:\a.txt", READ, 0),
            "folder" => self.open(r"C:\dir", READ, 0x0200_0000),
            "pipe read end" | "pipe write end" => {
                assert_ne!(self.kernel("CreatePipe", &[OUT, OUT + 8, 0, 0]), 0);
                self.out(if what == "pipe read end" { 0 } else { 8 })
            }
            "NUL" => self.open("NUL", BOTH, 0),
            "CONIN$" | "CONOUT$" => {
                self.kernel("AllocConsole", &[]);
                self.open(what, BOTH, 0)
            }
            // (On the runner standard output was redirected to a file.)
            "standard output" => {
                let file = self.open(r"C:\a.txt", BOTH, 0);
                assert_ne!(self.kernel("SetStdHandle", &[all_ones - 10, file]), 0);
                self.kernel("GetStdHandle", &[all_ones - 10])
            }
            // (A socket is a stand-in of the sockets' crate, noted so.)
            "socket" => {
                self.ctx.shared.borrow_mut().stand_ins.insert(0x5550, "socket");
                0x5550
            }
            "event" => self.kernel("CreateEventA", &[0, 1, 0, 0]),
            "mutex" => self.kernel("CreateMutexA", &[0, 0, 0]),
            "semaphore" => self.kernel("CreateSemaphoreA", &[0, 0, 1, 0]),
            "file mapping" => self.kernel("CreateFileMappingA", &[all_ones, 0, 4, 0, 4096, 0]),
            "current thread pseudo handle" => self.kernel("GetCurrentThread", &[]),
            "process" => {
                let me = self.kernel("GetCurrentProcess", &[]);
                self.duplicate(me)
            }
            "thread" => {
                let me = self.kernel("GetCurrentThread", &[]);
                self.duplicate(me)
            }
            "registry key" => {
                let name = self.text("RegCreateKeyExA", "Software");
                assert_eq!(self.call("ADVAPI32.dll", "RegCreateKeyExA", &[0x8000_0001, name, 0, 0, 0, 0x2_0019, 0, OUT, 0]), 0);
                self.out(0)
            }
            "HKEY_CURRENT_USER" => 0x8000_0001,
            "closed handle" => {
                let gone = self.open(r"C:\a.txt", READ, 0);
                assert_ne!(self.kernel("CloseHandle", &[gone]), 0);
                gone
            }
            "a number that is no handle" => 0x1234_5678,
            "0" => 0,
            "INVALID_HANDLE_VALUE" => all_ones,
            "-2" => all_ones - 1,
            _ => panic!("no handle for {what}"),
        }
    }
}

/// The probe's cases: the handle's name, and Windows' whole answer after
/// `msvcrt.dll <what>: `.
fn cases() -> Vec<(&'static str, &'static str)> {
    let cases: Vec<_> = WINDOWS
        .lines()
        .filter_map(|line| {
            let rest = line.strip_prefix("msvcrt.dll ")?;
            let (what, answer) = rest.split_once(": ")?;
            answer.starts_with("GetFileType ").then_some((what, answer))
        })
        .collect();
    assert_eq!(cases.len(), 25);
    cases
}

#[test]
fn open_osfhandle_takes_and_refuses_the_handles_windows_does() {
    let drive = otw_win32_core::win32::crt::TestDir::drive("osfhandle2389");
    std::fs::create_dir_all(drive.join("dir")).unwrap();
    std::fs::write(drive.join("a.txt"), b"a").unwrap();
    let mut wrong = Vec::new();
    for x64 in [false, true] {
        for dll in ["msvcrt.dll", "ucrtbase.dll"] {
            for (what, want) in cases() {
                let taken = want.ends_with("_open_osfhandle fd errno 0 doserrno 0 last 0");
                let mut p = Program::new(x64);
                let handle = p.handle(what);
                if taken {
                    assert!(handle != 0 && handle as u32 != u32::MAX, "no {what} to give (x64 {x64})");
                }
                p.set_last_error(0);
                let kind = p.kernel("GetFileType", &[handle]);
                let kind_err = p.kernel("GetLastError", &[]);

                let errno_at = p.call(dll, "_errno", &[]);
                let dos_at = p.call(dll, "__doserrno", &[]);
                p.m.write_u32_at(errno_at, 0).unwrap();
                p.m.write_u32_at(dos_at, 0).unwrap();
                p.set_last_error(0);
                let fd = p.call(dll, "_open_osfhandle", &[handle, 0]) as u32 as i32;
                let errno = p.m.read_u32_at(errno_at).unwrap();
                let dos = p.m.read_u32_at(dos_at).unwrap();
                let last = p.kernel("GetLastError", &[]);
                let got = format!(
                    "GetFileType {kind} error {kind_err}; _open_osfhandle {} errno {} doserrno {} last {}",
                    if fd < 0 { "-1" } else { "fd" },
                    if fd < 0 { errno } else { 0 },
                    if fd < 0 { dos } else { 0 },
                    if fd < 0 { last } else { 0 },
                );
                if got != want {
                    wrong.push(format!("x64 {x64} {dll} {what} ({handle:#x}): {got}, Windows {want}"));
                }
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}
