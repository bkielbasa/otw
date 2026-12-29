//! `fib2152.c ntpipe` (#2152) replayed in a 64-bit process, line for line
//! against what Windows Server 2025 printed
//! (`nt6/testdata/fib2152-windows.txt`, Server 2022 the same): the named
//! pipe file system's handle, Rust's std's unnamed pipe and its client end,
//! a named message pipe's instances, and the arguments Windows refuses.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::kernel::syscall::{Args, SystemCalls};
use crate::win32::nt6::testing::Sparse;
use crate::win32::GuestMemoryAt;

const WINDOWS: &str = include_str!("../nt6/testdata/fib2152-windows.txt");

const OA: u64 = 0x1000;
const NAME: u64 = 0x1100;
const TEXT: u64 = 0x1200;
const IOSB: u64 = 0x1300;
const HANDLE: u64 = 0x1400;
const TIMEOUT: u64 = 0x1500;
const OUTS: u64 = 0x1600;
const BUF: u64 = 0x1700;
const O: u64 = 0x1800;
const CLIENT_NAME: u64 = 0x1900;

const SYNCHRONIZE: u64 = 0x10_0000;
const GENERIC_READ: u64 = 0x8000_0000;
const GENERIC_WRITE: u64 = 0x4000_0000;
const FILE_READ_ATTRIBUTES: u64 = 0x80;
const SHARE_READ: u64 = 1;
const SHARE_WRITE: u64 = 2;
const SHARE_DELETE: u64 = 4;
const FILE_SUPERSEDE: u64 = 0;
const FILE_OPEN: u64 = 1;
const FILE_CREATE: u64 = 2;
const FILE_OPEN_IF: u64 = 3;
const FILE_OVERWRITE_IF: u64 = 5;
const FILE_DIRECTORY_FILE: u64 = 1;
const SYNC_NONALERT: u64 = 0x20;
const NON_DIRECTORY: u64 = 0x40;

struct Probe {
    ctx: ApiContext,
    m: Sparse,
    x64: bool,
}

impl Probe {
    fn new(x64: bool) -> Self {
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().x64 = x64;
        let mut m = Sparse::new(if x64 { 8 } else { 4 });
        let oa_len = if x64 { 0x30 } else { 0x18 };
        m.write_bytes(OA as u32, &[0; 0x30]).unwrap();
        m.write_u32(OA as u32, oa_len).unwrap();
        m.write_u64_at(TIMEOUT, (-500_000i64) as u64).unwrap();
        Self { ctx, m, x64 }
    }

    fn ptr(&self) -> u64 {
        if self.x64 { 8 } else { 4 }
    }

    fn call(&mut self, dll: &str, name: &str, args: &[u64]) -> u64 {
        let import = crate::win32::ImportName::ByName(name.into());
        let args = Args::new(args.to_vec(), self.x64);
        let outcome = SystemCalls::call(&self.ctx, &mut self.m, dll, &import, &args, 0).unwrap_or_else(|| panic!("{name}"));
        outcome.wide.unwrap_or(u64::from(outcome.value))
    }

    fn kernel(&mut self, name: &str, args: &[u64]) -> u64 {
        self.call("KERNEL32.dll", name, args)
    }

    fn error(&self) -> u32 {
        self.ctx.shared.borrow().last_error
    }

    /// OBJECT_ATTRIBUTES' root and name (None: no UNICODE_STRING).
    fn attributes(&mut self, root: u64, name: Option<&str>) {
        let ptr = self.ptr();
        self.m.write_ptr_at(OA + ptr, root).unwrap();
        match name {
            Some(text) => {
                let bytes: Vec<u8> = text.encode_utf16().flat_map(u16::to_le_bytes).collect();
                self.m.write_bytes(TEXT as u32, &bytes).unwrap();
                self.m.write_bytes(NAME as u32, &(bytes.len() as u16).to_le_bytes()).unwrap();
                self.m.write_bytes(NAME as u32 + 2, &(bytes.len() as u16).to_le_bytes()).unwrap();
                self.m.write_ptr_at(NAME + ptr, if bytes.is_empty() { 0 } else { TEXT }).unwrap();
                self.m.write_ptr_at(OA + 2 * ptr, NAME).unwrap();
            }
            None => self.m.write_ptr_at(OA + 2 * ptr, 0).unwrap(),
        }
    }

    fn fresh_io(&mut self) {
        self.m.write_bytes(IOSB as u32, &[0x5A; 16]).unwrap();
        self.m.write_ptr_at(HANDLE, 0).unwrap();
    }

    /// NtOpenFile: (status, handle).
    fn open(&mut self, access: u64, share: u64, options: u64) -> (u32, u64) {
        self.fresh_io();
        let status = self.call("ntdll.dll", "NtOpenFile", &[HANDLE, access, OA, IOSB, share, options]) as u32;
        (status, self.m.read_ptr_at(HANDLE).unwrap())
    }

    /// NtCreateNamedPipeFile: (status, handle).
    #[allow(clippy::too_many_arguments)]
    fn create(&mut self, access: u64, share: u64, disposition: u64, options: u64, kind: u64, read_mode: u64, completion: u64, max: u64, quotas: (u64, u64), timeout: bool) -> (u32, u64) {
        self.fresh_io();
        let timeout = if timeout { TIMEOUT } else { 0 };
        let args = [HANDLE, access, OA, IOSB, share, disposition, options, kind, read_mode, completion, max, quotas.0, quotas.1, timeout];
        let status = self.call("ntdll.dll", "NtCreateNamedPipeFile", &args) as u32;
        (status, self.m.read_ptr_at(HANDLE).unwrap())
    }

    /// One of the probe's bad-parameter pipes, named `name`.
    fn bad(&mut self, share: u64, disposition: u64, options: u64, kind: u64, read_mode: u64, completion: u64, max: u64) -> (u32, u64) {
        self.create(SYNCHRONIZE | GENERIC_READ, share, disposition, options, kind, read_mode, completion, max, (0, 0), true)
    }

    /// The probe's `pipe_line`.
    fn line(&mut self, status: u32, handle: u64) -> String {
        let ptr = self.ptr();
        let information = self.m.read_ptr_at(IOSB + ptr).unwrap();
        let mut line = format!("status 0x{status:08x} info {information:#x}");
        if status as i32 >= 0 && handle != 0 {
            self.m.write_bytes(OUTS as u32, &[0; 24]).unwrap();
            let kind = self.kernel("GetFileType", &[handle]);
            let info = self.kernel("GetNamedPipeInfo", &[handle, OUTS, OUTS + 4, OUTS + 8, OUTS + 12]) != 0;
            let state = self.kernel("GetNamedPipeHandleStateW", &[handle, OUTS + 16, OUTS + 20, 0, 0, 0, 0]) != 0;
            let u = |m: &mut Sparse, at: u64| m.read_u32_at(at).unwrap();
            let (flags, out, inn, max, mode, instances) = (u(&mut self.m, OUTS), u(&mut self.m, OUTS + 4), u(&mut self.m, OUTS + 8), u(&mut self.m, OUTS + 12), u(&mut self.m, OUTS + 16), u(&mut self.m, OUTS + 20));
            line += &format!(" type {kind} info {} flags {flags:#x} out {out} in {inn} max {max} state {} {mode:#x} instances {instances}", u8::from(info), u8::from(state));
        }
        line
    }

    fn close(&mut self, handle: u64) {
        assert_eq!(self.kernel("CloseHandle", &[handle]), 1, "CloseHandle {handle:#x}");
    }

    /// An overlapped ReadFile of 3 bytes and its GetOverlappedResult:
    /// (read, error, got).
    fn read(&mut self, handle: u64) -> (u64, u32, u32) {
        self.m.write_bytes(O as u32, &[0; 32]).unwrap();
        self.ctx.shared.borrow_mut().last_error = 0;
        let read = self.kernel("ReadFile", &[handle, BUF, 3, 0, O]);
        let error = if read != 0 { 0 } else { self.error() };
        if read != 0 || error == 997 {
            self.kernel("GetOverlappedResult", &[handle, O, OUTS, 1]);
        }
        (read, error, self.m.read_u32_at(OUTS).unwrap())
    }
}

fn windows(x64: bool, label: &str) -> &'static str {
    let arch = if x64 { "x64" } else { "x86" };
    let prefix = format!("{arch} ntpipe {label}: ");
    WINDOWS.lines().find_map(|line| line.strip_prefix(prefix.as_str())).unwrap_or_else(|| panic!("no {prefix}"))
}

#[test]
fn rusts_unnamed_pipe_is_made_in_the_pipe_file_system_as_on_windows() {
    for x64 in [true, false] {
        let mut p = Probe::new(x64);
        p.attributes(0, Some("\\Device\\NamedPipe\\"));
        let (status, fs) = p.open(SYNCHRONIZE | GENERIC_READ, SHARE_READ | SHARE_WRITE, SYNC_NONALERT);
        assert_eq!(format!("{} type {}", p.line(status, 0), p.kernel("GetFileType", &[fs])), windows(x64, "open-fs"), "open-fs");
        p.attributes(0, Some("\\Device\\NamedPipe"));
        let (status, fs2) = p.open(SYNCHRONIZE | GENERIC_READ, SHARE_READ | SHARE_WRITE, SYNC_NONALERT);
        assert_eq!(p.line(status, 0), windows(x64, "open-fs-no-slash"));
        p.close(fs2);

        // Rust's std (child_pipe): an unnamed pipe relative to it, then its
        // client end relative to the server's.
        p.attributes(fs, Some(""));
        let (status, ours) = p.create(SYNCHRONIZE | GENERIC_READ, SHARE_WRITE, FILE_CREATE, 0, 0, 0, 0, 1, (65536, 65536), true);
        assert_eq!(p.line(status, ours), windows(x64, "rust-ours"));
        p.attributes(ours, Some(""));
        let (status, theirs) = p.open(SYNCHRONIZE | GENERIC_WRITE | FILE_READ_ATTRIBUTES, 0, NON_DIRECTORY | SYNC_NONALERT);
        assert_eq!(p.line(status, theirs), windows(x64, "rust-theirs"));

        p.m.write_bytes(BUF as u32 + 0x40, b"abc").unwrap();
        let wrote = p.kernel("WriteFile", &[theirs, BUF + 0x40, 3, OUTS + 0x40, 0]);
        let (read, error, got) = p.read(ours);
        let text = String::from_utf8(p.m.read_bytes(BUF as u32, 3).unwrap()).unwrap();
        assert_eq!(format!("write {wrote} read {read} err {error} got {got} text {text}"), windows(x64, "rust-io"));

        let (status, _) = p.open(SYNCHRONIZE | GENERIC_WRITE, 0, NON_DIRECTORY | SYNC_NONALERT);
        assert_eq!(p.line(status, 0), windows(x64, "rust-third-open"));
        p.close(theirs);
        let (read, error, _) = p.read(ours);
        assert_eq!(format!("read {read} err {error}"), windows(x64, "rust-after-close"));
        p.close(ours);
        p.close(fs);
    }
}

#[test]
fn a_named_pipes_instances_are_made_and_opened_as_on_windows() {
    for x64 in [true, false] {
        let mut p = Probe::new(x64);
        let tail = if x64 { "otw2152-named-test-64" } else { "otw2152-named-test-32" };
        p.attributes(0, Some(&format!("\\??\\pipe\\{tail}")));
        let access = SYNCHRONIZE | GENERIC_READ | GENERIC_WRITE;
        let both = SHARE_READ | SHARE_WRITE;
        let (status, named) = p.create(access, both, FILE_CREATE, SYNC_NONALERT, 1, 1, 0, 2, (1024, 2048), true);
        assert_eq!(p.line(status, named), windows(x64, "named-message"));
        let (status, second) = p.create(access, both, FILE_CREATE, SYNC_NONALERT, 1, 1, 0, 2, (1024, 2048), true);
        assert_eq!(p.line(status, second), windows(x64, "named-second-create"));
        for label in ["named-second-open-if", "named-third-over-max"] {
            let (status, second) = p.create(access, both, FILE_OPEN_IF, SYNC_NONALERT, 1, 1, 0, 2, (1024, 2048), true);
            assert_eq!(p.line(status, second), windows(x64, label), "{label}");
            p.close(second);
        }
        // A client of it, by its Win32 name.
        let units: Vec<u8> = format!("\\\\.\\pipe\\{tail}\0").encode_utf16().flat_map(u16::to_le_bytes).collect();
        p.m.write_bytes(CLIENT_NAME as u32, &units).unwrap();
        let client = p.kernel("CreateFileW", &[CLIENT_NAME, GENERIC_READ | GENERIC_WRITE, 0, 0, 3, 0, 0]);
        assert_eq!(format!("{} err {}", if client as u32 == u32::MAX { "invalid" } else { "handle" }, p.error()), windows(x64, "named-client"));
        p.close(client);
        p.close(named);
        let (status, gone) = p.create(SYNCHRONIZE | GENERIC_READ, both, FILE_OPEN, 0, 0, 0, 0, 1, (0, 0), true);
        assert_eq!(p.line(status, gone), windows(x64, "named-open-gone"));
    }
}

#[test]
fn nt_create_named_pipe_file_refuses_what_windows_refuses() {
    for x64 in [true, false] {
        let mut p = Probe::new(x64);
        let tail = if x64 { "otw2152-bad-test-64" } else { "otw2152-bad-test-32" };
        p.attributes(0, Some(&format!("\\??\\pipe\\{tail}")));
        let w = SHARE_WRITE;
        let cases: &[(&str, u64, u64, u64, u64, u64, u64, u64)] = &[
            ("bad-type-2", w, FILE_CREATE, 0, 2, 0, 0, 1),
            ("bad-readmode-message-of-bytes", w, FILE_CREATE, 0, 0, 1, 0, 1),
            ("bad-readmode-2", w, FILE_CREATE, 0, 1, 2, 0, 1),
            ("bad-completion-2", w, FILE_CREATE, 0, 0, 0, 2, 1),
            ("max-0", w, FILE_CREATE, 0, 0, 0, 0, 0),
            ("max-unlimited", w, FILE_CREATE, 0, 0, 0, 0, 0xFFFF_FFFF),
            ("disposition-supersede", w, FILE_SUPERSEDE, 0, 0, 0, 0, 1),
            ("disposition-overwrite", w, FILE_OVERWRITE_IF, 0, 0, 0, 0, 1),
            ("disposition-open-missing", w, FILE_OPEN, 0, 0, 0, 0, 1),
            ("share-0", 0, FILE_CREATE, 0, 0, 0, 0, 1),
            ("share-delete", SHARE_DELETE, FILE_CREATE, 0, 0, 0, 0, 1),
            ("share-read-write", SHARE_READ | SHARE_WRITE, FILE_CREATE, 0, 0, 0, 0, 1),
            ("options-directory", w, FILE_CREATE, FILE_DIRECTORY_FILE, 0, 0, 0, 1),
            ("nonblocking", w, FILE_CREATE, 0, 0, 0, 1, 1),
        ];
        for &(label, share, disposition, options, kind, read_mode, completion, max) in cases {
            let (status, handle) = p.bad(share, disposition, options, kind, read_mode, completion, max);
            assert_eq!(p.line(status, handle), windows(x64, label), "{label} (x64 {x64})");
            if status == 0 {
                p.close(handle);
            }
        }
        let (status, handle) = p.create(SYNCHRONIZE | GENERIC_READ, w, FILE_CREATE, 0, 0, 0, 0, 1, (0, 0), false);
        assert_eq!(p.line(status, handle), windows(x64, "timeout-null"));
        p.attributes(0, Some("\\??\\C:\\otw2152pipe"));
        let (status, handle) = p.bad(w, FILE_CREATE, 0, 0, 0, 0, 1);
        assert_eq!(p.line(status, handle), windows(x64, "not-pipe-fs"));
        p.attributes(0, None);
        let (status, handle) = p.bad(w, FILE_CREATE, 0, 0, 0, 0, 1);
        assert_eq!(p.line(status, handle), windows(x64, "no-name-no-root"));
    }
}

#[test]
fn file_pipe_reject_remote_clients_shows_in_pipe_info_and_local_info() {
    for x64 in [true, false] {
        let mut p = Probe::new(x64);
        for (idx, kind, expected_server, expected_client) in [(1, 2u64, 0x9u32, 0x8u32), (2, 3u64, 0xDu32, 0xCu32)] {
            let tail = format!("otw2186-nt-{}-{idx}", if x64 { 64 } else { 32 });
            p.attributes(0, Some(&format!("\\??\\pipe\\{tail}")));
            let access = SYNCHRONIZE | GENERIC_READ | GENERIC_WRITE;
            let (status, server) = p.create(access, SHARE_READ | SHARE_WRITE, FILE_CREATE, SYNC_NONALERT, kind, kind & 1, 0, 2, (512, 1024), true);
            assert_eq!(status, 0);
            let units: Vec<u8> = format!("\\\\.\\pipe\\{tail}\0").encode_utf16().flat_map(u16::to_le_bytes).collect();
            p.m.write_bytes(CLIENT_NAME as u32, &units).unwrap();
            let client = p.kernel("CreateFileW", &[CLIENT_NAME, GENERIC_READ | GENERIC_WRITE, 0, 0, 3, 0, 0]);
            assert_ne!(client as u32, u32::MAX);

            for (end, expected_flags, expected_end) in [(server, expected_server, 1u32), (client, expected_client, 0u32)] {
                p.m.write_u32_at(OUTS, 0xAAAA_AAAA).unwrap();
                assert_eq!(p.kernel("GetNamedPipeInfo", &[end, OUTS, 0, 0, 0]), 1);
                assert_eq!(p.m.read_u32_at(OUTS).unwrap(), expected_flags, "kind {kind} end {expected_end} x64 {x64}");

                p.fresh_io();
                p.m.write_bytes(BUF as u32, &[0xCC; 40]).unwrap();
                let q = p.call("ntdll.dll", "NtQueryInformationFile", &[end, IOSB, BUF, 40, 24]) as u32;
                assert_eq!(q, 0);
                assert_eq!(p.m.read_u32_at(BUF).unwrap(), kind as u32, "FilePipeLocalInformation.NamedPipeType");
                assert_eq!(p.m.read_u32_at(BUF + 36).unwrap(), expected_end, "FilePipeLocalInformation.NamedPipeEnd");
            }
            p.close(client);
            p.close(server);
        }
    }
}

#[test]
fn the_requests_modes_are_create_named_pipes() {
    // A synchronous message pipe both ways, its first instance.
    let wanted = request(3, 2, 0x20, 1, 1, 0, 2, 1024, 2048, Some(-500_000)).unwrap();
    assert_eq!(wanted, Request { open_mode: 0x8_0003, pipe_mode: 0x6, instances: 2, out_size: 2048, in_size: 1024, timeout_ms: 50 });
    // Rust's: inbound, overlapped, another instance allowed by FILE_OPEN_IF.
    let wanted = request(2, 3, 0, 0, 0, 1, u32::MAX, 0, 0, Some(-1)).unwrap();
    assert_eq!((wanted.open_mode, wanted.pipe_mode, wanted.instances, wanted.timeout_ms), (0x4000_0001, 0x1, 255, 0));
}
