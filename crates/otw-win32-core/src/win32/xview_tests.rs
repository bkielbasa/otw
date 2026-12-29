//! Views of a section in another process, a system DLL as a file, and
//! ReadProcessMemory of another process where it fails (#2349), against
//! what Windows printed (`testdata/xmap2349-windows.txt`, the probe
//! `scripts/windows-oracle/xmap2349.c`).
//!
//! The other process is a process of its own on a host thread, serving
//! what is asked of its memory (`remote::serve`) as one created suspended
//! does; the test's thread is the asking process.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use ::std::sync::atomic::{AtomicBool, Ordering};
use ::std::sync::Arc;

use crate::kernel::memory::GuestMemory;
use crate::kernel::pe::ImportName;
use crate::kernel::syscall::{Args, SystemCalls};
use crate::win32::gdi::dib_view_tests::Views;
use crate::win32::{kobj, ApiContext};

const WINDOWS: &str = include_str!("testdata/xmap2349-windows.txt");

const BASE: u32 = 0x2000;
const OFFSET: u32 = 0x2008;
const SIZE: u32 = 0x2010;
const OUT: u32 = 0x2020;
const TEXT: u32 = 0x2400;
const BUFFER: u32 = 0x3000;
const ME: u64 = u64::MAX;
const UNTOUCHED: u32 = 57005;

/// What Windows printed for `label`.
fn windows(label: &str) -> &'static str {
    WINDOWS
        .lines()
        .filter(|line| !line.starts_with('#'))
        .find_map(|line| line.strip_prefix(label).and_then(|rest| rest.strip_prefix(": ")))
        .unwrap_or_else(|| panic!("no line {label:?} in xmap2349-windows.txt"))
}

/// The `; `-separated part of a line that starts with `key`, without it.
fn part<'a>(line: &'a str, key: &str) -> Option<&'a str> {
    line.split("; ").find_map(|part| part.strip_prefix(key).and_then(|rest| rest.strip_prefix(' ')))
}

fn number(text: &str) -> u64 {
    let token = text.split(' ').next().unwrap().trim_end_matches(';');
    match token.strip_prefix("0x") {
        Some(hex) => u64::from_str_radix(hex, 16).unwrap(),
        None => token.parse().unwrap(),
    }
}

/// The number after the word `key` in `text`.
fn after(text: &str, key: &str) -> u64 {
    let mut words = text.split(' ');
    words.by_ref().find(|word| *word == key).unwrap_or_else(|| panic!("no {key} in {text:?}"));
    number(words.next().unwrap())
}

/// A process: its state and memory, its one thread.
struct Proc<M: GuestMemory = Views> {
    ctx: ApiContext,
    m: M,
    wide: bool,
}

impl Proc {
    fn new(wide: bool) -> Proc {
        Proc::with(wide, Views::new(if wide { 8 } else { 4 }))
    }
}

impl<M: GuestMemory> Proc<M> {
    fn with(wide: bool, m: M) -> Proc<M> {
        let ctx = ApiContext::default();
        let pid = kobj::with(|k| k.new_pid(0, false));
        {
            let mut shared = ctx.shared.borrow_mut();
            shared.x64 = wide;
            shared.needs_nt = !wide;
            shared.pid = pid;
        }
        crate::win32::remote::open(pid);
        Proc { ctx, m, wide }
    }

    fn pid(&self) -> u32 {
        self.ctx.shared.borrow().pid
    }

    /// `dll`'s `name`: its value and the last error (which was
    /// [`UNTOUCHED`] before).
    fn call(&mut self, dll: &str, name: &str, args: &[u64]) -> (u64, u32) {
        // (It is in the thread's TEB, which a call starts from: with 0
        // there every call that did not fail came back with 0, which was
        // this harness's and no handler's, #2406, #2494.)
        self.ctx.set_thread_error(&mut self.m, self.wide, UNTOUCHED);
        let import = ImportName::ByName(name.into());
        let outcome = SystemCalls::call(&self.ctx, &mut self.m, dll, &import, &Args::from_wide(args, self.wide), 0).unwrap_or_else(|| panic!("{name}"));
        (outcome.wide.unwrap_or(u64::from(outcome.value)), self.ctx.shared.borrow().last_error)
    }

    fn k32(&mut self, name: &str, args: &[u64]) -> u64 {
        self.call("kernel32.dll", name, args).0
    }

    fn nt(&mut self, name: &str, args: &[u64]) -> u32 {
        self.call("ntdll.dll", name, args).0 as u32
    }

    fn text(&mut self, text: &str) -> u64 {
        self.m.write_bytes(TEXT, &[text.as_bytes(), &[0]].concat()).unwrap();
        u64::from(TEXT)
    }

    fn word(&mut self, at: u32) -> u64 {
        if self.wide { self.m.read_u64(at).unwrap() } else { u64::from(self.m.read_u32(at).unwrap()) }
    }

    /// NtMapViewOfSection of `section` in `process`: the status, the
    /// base and the size out.
    fn map(&mut self, section: u64, process: u64, wanted: u64, offset: Option<u64>, size: u64, protect: u64) -> (u32, u64, u64) {
        self.m.write_bytes(BASE, &wanted.to_le_bytes()).unwrap();
        self.m.write_bytes(OFFSET, &offset.unwrap_or(0).to_le_bytes()).unwrap();
        self.m.write_bytes(SIZE, &size.to_le_bytes()).unwrap();
        let at = offset.map_or(0, |_| u64::from(OFFSET));
        let status = self.nt("NtMapViewOfSection", &[section, process, u64::from(BASE), 0, 0, at, u64::from(SIZE), 2, 0, protect]);
        (status, self.word(BASE), self.word(SIZE))
    }

    fn unmap(&mut self, process: u64, at: u64) -> u32 {
        self.nt("NtUnmapViewOfSection", &[process, at])
    }

    /// ReadProcessMemory of `len` bytes at `at` in `process`.
    fn read(&mut self, process: u64, at: u64, len: usize) -> Option<Vec<u8>> {
        let done = self.k32("ReadProcessMemory", &[process, at, u64::from(BUFFER), len as u64, 0]);
        (done != 0).then(|| self.m.read_bytes(BUFFER, len).unwrap())
    }

    /// VirtualQueryEx at `at` in `process`: the region's size, state,
    /// protection and type.
    fn query(&mut self, process: u64, at: u64) -> (u64, u32, u32, u32) {
        self.m.write_bytes(BUFFER, &[0; 48]).unwrap();
        assert_eq!(self.k32("VirtualQueryEx", &[process, at, u64::from(BUFFER), 48]), 48);
        (self.m.read_u64(BUFFER + 24).unwrap(), self.m.read_u32(BUFFER + 32).unwrap(), self.m.read_u32(BUFFER + 36).unwrap(), self.m.read_u32(BUFFER + 40).unwrap())
    }

    fn end(&self) {
        let pid = self.pid();
        crate::win32::remote::close(pid);
        kobj::with(|k| k.close_all(pid));
    }
}

/// Another process, on a host thread of its own, answering what is asked
/// of its memory until it is dropped.
struct Target {
    pid: u32,
    stop: Arc<AtomicBool>,
    host: Option<::std::thread::JoinHandle<()>>,
}

impl Target {
    fn new() -> Target {
        Target::with(|| Views::new(8))
    }

    fn with<M: GuestMemory>(memory: impl FnOnce() -> M + Send + 'static) -> Target {
        let stop = Arc::new(AtomicBool::new(false));
        let flag = stop.clone();
        let (said, pid) = ::std::sync::mpsc::channel();
        let host = ::std::thread::spawn(move || {
            let mut p = Proc::with(true, memory());
            said.send(p.pid()).unwrap();
            while !flag.load(Ordering::Relaxed) {
                crate::win32::remote::serve(&p.ctx, &mut p.m);
                ::std::thread::sleep(::std::time::Duration::from_millis(1));
            }
            p.end();
        });
        Target { pid: pid.recv().unwrap(), stop, host: Some(host) }
    }
}

impl Drop for Target {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(host) = self.host.take() {
            let _ = host.join();
        }
    }
}

/// The asking process and its handle to `target` with `access`.
fn asker_of(target: &Target, access: u64) -> (Proc, u64) {
    let mut asker = Proc::new(true);
    let process = asker.k32("OpenProcess", &[access, 0, u64::from(target.pid)]);
    assert_ne!(process, 0);
    (asker, process)
}

const ALL: u64 = 0x1F_FFFF;

/// A KERNELBASE call's answer as Windows' lines have it: whether it is
/// not 0, and the last error. (That of a call that failed; what a call
/// that did not fail leaves is `extended`'s to check, #2406.)
fn seen(value: u64, error: u32) -> (u64, u64) {
    (u64::from(value != 0), u64::from(if value == 0 { error } else { UNTOUCHED }))
}

/// A view mapped by NtMapViewOfSection (`got`: status, base, size)
/// against Windows' line `label`: the status, and for a view the base on
/// 64 KiB, the size out and what VirtualQueryEx says of it there.
fn same_as_windows(asker: &mut Proc, process: u64, label: &str, got: (u32, u64, u64)) {
    let line = windows(label);
    assert_eq!(got.0, number(part(line, "status").unwrap()) as u32, "{label}: status {:#x}", got.0);
    if got.0 >> 30 == 3 {
        return;
    }
    assert_ne!(got.1, 0, "{label}: the base");
    assert_eq!(got.1 & 0xFFFF, 0, "{label}: on 64 KiB");
    let size = part(line, "size").unwrap();
    if size != "IMAGE" {
        assert_eq!(got.2, number(size), "{label}: the size out");
    }
    let said = part(line, "query").unwrap();
    if said.contains("type 0x1000000") {
        // (An image's regions are its sections': not compared.)
        return;
    }
    let (region, state, protect, _) = asker.query(process, got.1);
    assert_eq!((region, u64::from(state), u64::from(protect)), (after(said, "size"), after(said, "state"), after(said, "prot")), "{label}: {said}");
}

#[test]
fn a_paging_file_sections_views_in_another_process_are_windows() {
    let target = Target::new();
    let (mut asker, process) = asker_of(&target, ALL);
    let section = asker.k32("CreateFileMappingW", &[ME, 0, 4, 0, 0x23000, 0]);
    assert_ne!(section, 0);
    let mine = asker.k32("MapViewOfFile", &[section, 2, 0, 0, 0]);
    let whole = asker.map(section, process, 0, None, 0, 4);
    same_as_windows(&mut asker, process, "paging rw whole", whole);
    // The same memory in both.
    asker.m.write_bytes(mine as u32 + 0x10, b"from the parent\0").unwrap();
    assert_eq!(asker.read(process, whole.1 + 0x10, 16).unwrap(), b"from the parent\0");
    let mut second = 0;
    for (label, offset, size, protect) in [
        ("paging ro 0x800 bytes", Some(0), 0x800, 2),
        ("paging offset 0x1000", Some(0x1000), 0x1000, 4),
        ("paging offset 0x10000 rest", Some(0x1_0000), 0, 4),
        ("paging offset past the end", Some(0x3_0000), 0, 4),
        ("paging size past the end", Some(0), 0x2_4000, 4),
        ("paging execute of rw", None, 0, 0x20),
        ("paging noaccess", None, 0x1000, 1),
        ("paging protection 0", None, 0x1000, 0),
    ] {
        let got = asker.map(section, process, 0, offset, size, protect);
        same_as_windows(&mut asker, process, label, got);
        if label == "paging offset 0x10000 rest" {
            second = got.1;
        }
    }
    // At an address: taken, and not on 64 KiB.
    let got = asker.map(section, process, whole.1, None, 0x1000, 4);
    same_as_windows(&mut asker, process, "paging at a view", got);
    let got = asker.map(section, process, whole.1 + 0x1000, None, 0x1000, 4);
    same_as_windows(&mut asker, process, "paging at base+0x1000", got);
    // Unmapped there: by any address in the view, once.
    for (label, handle, at) in [
        ("unmap inside", process, second + 0x1000),
        ("unmap inside again", process, second + 0x1000),
        ("unmap null", process, 0),
        ("unmap handle 0x12344", 0x12344, whole.1),
        ("unmap handle null", 0, whole.1),
    ] {
        assert_eq!(asker.unmap(handle, at), number(part(windows(label), "status").unwrap()) as u32, "{label}");
    }
    // The view outlives the section's handles.
    assert_eq!(asker.k32("UnmapViewOfFile", &[mine]), 1);
    assert_eq!(asker.k32("CloseHandle", &[section]), 1);
    assert_eq!(asker.read(process, whole.1 + 0x10, 16).unwrap(), b"from the parent\0", "{}", windows("paging section closed"));
    assert_eq!(asker.unmap(process, whole.1), number(part(windows("unmap after close"), "status").unwrap()) as u32);
    asker.end();
}

#[test]
fn the_process_and_section_handles_a_view_in_another_process_needs_are_windows() {
    let target = Target::new();
    let (mut asker, process) = asker_of(&target, ALL);
    let section = asker.k32("CreateFileMappingW", &[ME, 0, 4, 0, 0x23000, 0]);
    let event = asker.k32("CreateEventW", &[0, 1, 0, 0]);
    assert_ne!(event, 0);
    for (label, handle) in [("process handle 0x12344", 0x12344), ("process handle null", 0), ("process handle an event", event)] {
        let got = asker.map(section, handle, 0, None, 0, 4);
        same_as_windows(&mut asker, process, label, got);
    }
    // PROCESS_QUERY_INFORMATION alone, with PROCESS_VM_OPERATION, with
    // PROCESS_VM_READ and PROCESS_VM_WRITE.
    for (label, access) in [("process query only", 0x400), ("process vm_operation", 0x408), ("process vm_read vm_write", 0x430)] {
        let limited = asker.k32("OpenProcess", &[access, 0, u64::from(target.pid)]);
        assert_ne!(limited, 0, "{label}");
        let got = asker.map(section, limited, 0, None, 0x1000, 4);
        same_as_windows(&mut asker, process, label, got);
        if got.0 == 0 {
            assert_eq!(asker.unmap(limited, got.1), number(part(windows("unmap process vm_operation"), "status").unwrap()) as u32);
        }
    }
    for (label, handle) in [("section handle 0x12344", 0x12344), ("section handle an event", event)] {
        let got = asker.map(handle, process, 0, None, 0, 4);
        same_as_windows(&mut asker, process, label, got);
    }
    // A handle with SECTION_MAP_READ alone.
    assert_ne!(asker.k32("DuplicateHandle", &[ME, section, ME, u64::from(OUT), 4, 0, 0]), 0);
    let reader = asker.word(OUT);
    for (label, protect) in [("section map_read rw", 4), ("section map_read ro", 2)] {
        let got = asker.map(reader, process, 0, None, 0x1000, protect);
        same_as_windows(&mut asker, process, label, got);
    }
    asker.end();
}

/// A file of 0x12800 bytes on the test's drive, open to read and write.
fn data_file(asker: &mut Proc) -> u64 {
    let mut bytes = vec![0u8; 0x12800];
    bytes[0x20..0x2B].copy_from_slice(b"in the file");
    bytes[0x1_0020..0x1_002B].copy_from_slice(b"second part");
    std::fs::write(crate::win32::crt::drive_root().join("xview2349.bin"), bytes).unwrap();
    let path = asker.text("C:\\xview2349.bin");
    let file = asker.k32("CreateFileA", &[path, 0xC000_0000, 3, 0, 3, 0, 0]);
    assert_ne!(file as u32, u32::MAX);
    file
}

#[test]
fn a_files_mapping_is_mapped_in_another_process_as_on_windows() {
    let _drive = crate::win32::crt::TestDir::drive("xview2349-file");
    let target = Target::new();
    let (mut asker, process) = asker_of(&target, ALL);
    let file = data_file(&mut asker);
    let read_only = asker.k32("CreateFileMappingW", &[file, 0, 2, 0, 0, 0]);
    assert_ne!(read_only, 0);
    let whole = asker.map(read_only, process, 0, None, 0, 2);
    same_as_windows(&mut asker, process, "file ro whole", whole);
    assert_eq!(asker.read(process, whole.1 + 0x20, 11).unwrap(), b"in the file", "{}", windows("file shared"));
    let got = asker.map(read_only, process, 0, None, 0, 4);
    same_as_windows(&mut asker, process, "file ro mapped rw", got);
    let second = asker.map(read_only, process, 0, Some(0x1_0000), 0, 2);
    same_as_windows(&mut asker, process, "file ro offset 0x10000", second);
    assert_eq!(asker.read(process, second.1 + 0x20, 11).unwrap(), b"second part", "{}", windows("file offset"));
    assert_eq!(asker.unmap(process, whole.1), number(part(windows("unmap file view"), "status").unwrap()) as u32);
    assert_eq!(asker.unmap(process, whole.1), 0xC000_0019, "unmapped once");
    // The process keeps nothing of the mapping it was lent for the view
    // but the view: no handle to it.
    let left = kobj::with(|k| k.handles_of(target.pid).into_iter().filter(|&h| matches!(k.get(target.pid, h), Some(kobj::Object::FileMapping { .. }))).count());
    assert_eq!(left, 0);
    // A writable mapping's view.
    assert_eq!(asker.k32("CloseHandle", &[read_only]), 1);
    let writable = asker.k32("CreateFileMappingW", &[file, 0, 4, 0, 0, 0]);
    let got = asker.map(writable, process, 0, None, 0, 4);
    same_as_windows(&mut asker, process, "file rw whole", got);
    // One this process was given by name (`kobj`'s) is lent the same way.
    let name: Vec<u8> = "xview2349-named\0".encode_utf16().flat_map(u16::to_le_bytes).collect();
    asker.m.write_bytes(TEXT, &name).unwrap();
    let named = asker.k32("CreateFileMappingW", &[file, 0, 2, 0, 0, u64::from(TEXT)]);
    assert_ne!(named, 0);
    let got = asker.map(named, process, 0, None, 0x1000, 2);
    assert_eq!((got.0, got.2), (0, 0x1000));
    assert_eq!(asker.read(process, got.1 + 0x20, 11).unwrap(), b"in the file");
    asker.end();
}

#[test]
fn a_system_dll_otw_provides_is_a_file_and_maps_as_an_image_in_another_process() {
    let _drive = crate::win32::crt::TestDir::drive("xview2349-dll");
    let target = Target::new();
    let (mut asker, process) = asker_of(&target, ALL);
    let said = windows("version.dll file");
    let path = asker.text("C:\\Windows\\System32\\version.dll");
    // GetFileAttributes, FindFirstFile, CreateFile, GetFileVersionInfoSize.
    assert_eq!(asker.k32("GetFileAttributesA", &[path]), number(part(said, "attributes").unwrap()));
    let find = asker.k32("FindFirstFileA", &[path, u64::from(BUFFER)]);
    assert_ne!(find as u32, u32::MAX, "{said}");
    let name = asker.m.read_bytes(BUFFER + 44, 11).unwrap();
    assert!(name.eq_ignore_ascii_case(b"version.dll"), "found {:?}", String::from_utf8_lossy(&name));
    assert_ne!(asker.m.read_u32(BUFFER + 32).unwrap(), 0, "not empty");
    assert_eq!(asker.k32("FindClose", &[find]), 1);
    let file = asker.k32("CreateFileA", &[path, 0x8000_0000, 1, 0, 3, 0, 0]);
    assert_ne!(file as u32, u32::MAX, "{said}");
    assert_eq!(asker.k32("ReadFile", &[file, u64::from(BUFFER), 0x100, u64::from(OUT), 0]), 1);
    let head = asker.m.read_bytes(BUFFER, 0x100).unwrap();
    assert_eq!(&head[..2], b"MZ");
    assert!(crate::win32::system_files::is_own(&head));
    // (A 64-bit program's System32: an x86-64 image.)
    assert_eq!(&head[0x84..0x86], &[0x64, 0x86]);
    assert_ne!(asker.call("version.dll", "GetFileVersionInfoSizeA", &[path, 0]).0, 0, "{said}");
    // The loader does not take OTW's file for a DLL to load.
    assert!(crate::win32::module::find_data_file(&asker.ctx, "version.dll").is_none());
    // Mapped as an image here and there: the first view there is at the
    // image's base (#2406: `image_base`), the next ones not; its whole
    // image, its headers first.
    assert!(windows("version.dll image section").starts_with('1'));
    let image = asker.k32("CreateFileMappingW", &[file, 0, 0x0100_0002, 0, 0, 0]);
    assert_ne!(image, 0);
    let there = asker.map(image, process, 0, None, 0, 2);
    same_as_windows(&mut asker, process, "version.dll image ro", there);
    assert_eq!(there.2, 0x4000, "the size of OTW's image");
    assert_eq!(asker.read(process, there.1, 2).unwrap(), b"MZ", "{}", windows("version.dll image there"));
    let again = asker.map(image, process, 0, None, 0, 2);
    same_as_windows(&mut asker, process, "version.dll image ro again", again);
    // (A view that may write or execute: the handle has not the right.)
    for label in ["version.dll image rw", "version.dll image execute_read"] {
        let refused = asker.map(image, process, 0, None, 0, if label.ends_with("rw") { 4 } else { 0x20 });
        same_as_windows(&mut asker, process, label, refused);
    }
    let part_of = asker.map(image, process, 0, None, 0x1000, 2);
    same_as_windows(&mut asker, process, "version.dll image 0x1000 bytes", part_of);
    // (In the probe's own process the DLL was loaded where its base is:
    // the base is taken here too.)
    assert_eq!(asker.k32("VirtualAlloc", &[there.1, 0x1000, 0x2000, 1]), there.1);
    let here = asker.map(image, ME, 0, None, 0, 2);
    same_as_windows(&mut asker, process, "version.dll image here", here);
    assert_eq!(asker.m.read_bytes(here.1 as u32, 2).unwrap(), b"MZ");
    assert_eq!(asker.unmap(process, there.1), number(part(windows("unmap version.dll image"), "status").unwrap()) as u32);
    // The same file as data.
    let data = asker.k32("CreateFileMappingW", &[file, 0, 2, 0, 0, 0]);
    let got = asker.map(data, process, 0, None, 0x1000, 2);
    same_as_windows(&mut asker, process, "version.dll data ro", got);
    // A DLL OTW does not provide has no file.
    let path = asker.text("C:\\Windows\\System32\\nosuch2349.dll");
    let (file, error) = asker.call("kernel32.dll", "CreateFileA", &[path, 0x8000_0000, 1, 0, 3, 0, 0]);
    assert_eq!((file as u32, error), (u32::MAX, 2));
    asker.end();
}

#[test]
fn a_32_bit_program_finds_the_32_bit_file_and_a_windows_95_program_none() {
    let _drive = crate::win32::crt::TestDir::drive("xview2349-wow64");
    let mut narrow = Proc::new(false);
    let path = narrow.text("C:\\Windows\\System32\\ntdll.dll");
    let file = narrow.k32("CreateFileA", &[path, 0x8000_0000, 1, 0, 3, 0, 0]);
    assert_ne!(file as u32, u32::MAX);
    assert_eq!(narrow.k32("ReadFile", &[file, u64::from(BUFFER), 0x100, u64::from(OUT), 0]), 1);
    let head = narrow.m.read_bytes(BUFFER, 0x100).unwrap();
    // (An x86 image, in SysWOW64 behind the redirector.)
    assert_eq!(&head[0x84..0x86], &[0x4C, 0x01]);
    assert!(crate::win32::crt::host_path(b"C:\\WINDOWS\\SysWOW64\\ntdll.dll").is_some_and(|host| host.is_file()));
    narrow.end();
    let mut old = Proc::new(false);
    old.ctx.shared.borrow_mut().needs_nt = false;
    let path = old.text("C:\\WINDOWS\\SYSTEM\\gdi32.dll");
    assert_eq!(old.k32("GetFileAttributesA", &[path]) as u32, u32::MAX);
    old.end();
}

#[test]
fn kernelbases_views_in_another_process_are_windows() {
    let target = Target::new();
    let (mut asker, process) = asker_of(&target, ALL);
    for name in ["MapViewOfFile3", "MapViewOfFile3FromApp", "MapViewOfFileNuma2"] {
        assert!(crate::win32::kernel32::exports("KERNELBASE.dll", name), "{}", windows("kernelbase"));
        assert!(!crate::win32::kernel32::exports("KERNEL32.dll", name));
    }
    let section = asker.k32("CreateFileMappingW", &[ME, 0, 4, 0, 0x23000, 0]);
    let none = u64::from(u32::MAX);
    let said = windows("numa2 whole");
    let (view, error) = asker.call("kernelbase.dll", "MapViewOfFileNuma2", &[section, process, 0, 0, 0, 0, 4, none]);
    assert_eq!(seen(view, error), (number(said), after(said, "err")), "{said}");
    assert_eq!(view & 0xFFFF, 0);
    assert_eq!(asker.query(process, view).0, 0x23000);
    let said = windows("map3 offset 0x10000 0x800 bytes ro");
    let (third, error) = asker.call("kernelbase.dll", "MapViewOfFile3", &[section, process, 0, 0x1_0000, 0x800, 0, 2, 0, 0]);
    assert_eq!(seen(third, error), (number(said), after(said, "err")), "{said}");
    let (region, state, protect, _) = asker.query(process, third);
    assert_eq!((region, state, protect), (0x1000, 0x1000, 2), "{said}");
    // (label, offset, size, protection, process, section, address)
    for (label, offset, size, protect, to, of, at) in [
        ("numa2 offset 0x1000", 0x1000, 0x1000, 4, process, section, 0),
        ("numa2 size past the end", 0, 0x2_4000, 4, process, section, 0),
        ("numa2 execute of rw", 0, 0, 0x20, process, section, 0),
        ("numa2 process 0x12344", 0, 0, 4, 0x12344, section, 0),
        ("numa2 process null", 0, 0, 4, 0, section, 0),
        ("numa2 section 0x12344", 0, 0, 4, process, 0x12344, 0),
        ("numa2 at a view", 0, 0x1000, 4, process, section, view),
        ("numa2 at base+0x1000", 0, 0x1000, 4, process, section, view + 0x1000),
    ] {
        let said = windows(label);
        let (a, error) = asker.call("kernelbase.dll", "MapViewOfFileNuma2", &[of, to, offset, at, size, 0, protect, none]);
        assert_eq!(seen(a, error), (number(said), after(said, "err")), "{label}: {said}");
        let said = part(said, "map3").unwrap();
        let (b, error) = asker.call("kernelbase.dll", "MapViewOfFile3", &[of, to, at, offset, size, 0, protect, 0, 0]);
        assert_eq!(seen(b, error), (number(said), after(said, "err")), "{label}: map3 {said}");
        if b != 0 {
            // (A NULL process is the caller's own.)
            assert_eq!(asker.k32("UnmapViewOfFile", &[b]), 1, "{label}");
        }
    }
    let said = windows("unmap2 inside");
    let (done, error) = asker.call("kernelbase.dll", "UnmapViewOfFile2", &[process, third + 0x400, 0]);
    assert_eq!(seen(done, error), (number(said),after(said, "err")), "{said}");
    let again = part(said, "again").unwrap();
    let (done, error) = asker.call("kernelbase.dll", "UnmapViewOfFile2", &[process, third + 0x400, 0]);
    assert_eq!(seen(done, error), (number(again),after(again, "err")), "{said}");
    asker.end();
}

/// A process's memory with one page: reads and writes outside it fail,
/// as those of memory that is not committed do.
struct OnePage(Vec<u8>);

const PAGE: u32 = 0x7_0000;

impl OnePage {
    fn range(va: u32, len: usize) -> Option<::std::ops::Range<usize>> {
        let from = va.checked_sub(PAGE)? as usize;
        (from + len <= 0x1000).then_some(from..from + len)
    }
}

impl GuestMemory for OnePage {
    fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
        Some(self.0[Self::range(va, len)?].to_vec())
    }
    fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
        self.0[Self::range(va, bytes.len())?].copy_from_slice(bytes);
        Some(())
    }
    fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
        self.write_bytes(va, &value.to_le_bytes())
    }
    fn ptr_size(&self) -> u32 {
        8
    }
}

#[test]
fn reads_and_writes_of_another_process_that_fail_count_and_answer_as_windows() {
    let target = Target::with(|| OnePage(vec![0; 0x1000]));
    let (mut asker, process) = asker_of(&target, ALL);
    let page = u64::from(PAGE);
    for (label, from, size) in [
        ("read committed", 0, 0x1000),
        ("read across the end", 0x800, 0x1000),
        ("read reserved", 0x1000, 0x10),
        ("read no bytes", 0, 0),
        ("read null buffer no bytes", 0, 0),
    ] {
        let said = windows(label);
        let parts: Vec<&str> = said.split("; ").collect();
        let buffer = if label.contains("null buffer") { 0 } else { u64::from(BUFFER) };
        let mut asked = |name: &str, dll: &str| {
            asker.m.write_bytes(OUT, &0xDEADu64.to_le_bytes()).unwrap();
            let (value, error) = asker.call(dll, name, &[process, page + from, buffer, size, u64::from(OUT)]);
            // (The last error of a call that failed: one that did not
            // sets 0 here, where Windows leaves it as it was.)
            let error = if value == 0 { u64::from(error) } else { u64::from(UNTOUCHED) };
            (value, error, asker.m.read_u64(OUT).unwrap())
        };
        let (value, error, count) = asked("ReadProcessMemory", "kernel32.dll");
        assert_eq!((value, error, count), (number(parts[0]), after(parts[0], "err"), after(parts[0], "count")), "{label}: {}", parts[0]);
        let (status, _, count) = asked("NtReadVirtualMemory", "ntdll.dll");
        assert_eq!((status, count), (after(parts[1], "nt"), after(parts[1], "count")), "{label}: {}", parts[1]);
        let (value, error, count) = asked("WriteProcessMemory", "kernel32.dll");
        assert_eq!((value, error, count), (after(parts[2], "write"), after(parts[2], "err"), after(parts[2], "count")), "{label}: {}", parts[2]);
        let (status, _, count) = asked("NtWriteVirtualMemory", "ntdll.dll");
        assert_eq!((status, count), (after(parts[3], "nt"), after(parts[3], "count")), "{label}: {}", parts[3]);
    }
    asker.end();
}

// The leftovers (#2406), with this file's processes.
#[path = "xmap2406_tests.rs"]
mod leftovers;
#[path = "xmap2406_image_tests.rs"]
mod images;
#[path = "xmap2406_ex_tests.rs"]
mod extended;
// LoadLibraryEx as a data file (#2420), with this file's processes.
#[path = "datafile2420_tests.rs"]
mod datafile;
// A loaded image's file (#2451), with this file's processes.
#[path = "image2451_tests.rs"]
mod image_files;
// The last FreeLibrary of a DLL (#2599), with this file's processes.
#[path = "unload2599_tests.rs"]
mod unloaded;
// FreeLibrary as the process ends (#2879), with that file's DLLs.
#[path = "detach2879_tests.rs"]
mod ending2879;
// The other extended parameters, NtUnmapViewOfSectionEx and the system
// DLLs' files per machine (#2421).
#[path = "xviewex2421_tests.rs"]
mod leftovers2421;
// A 32-bit caller's 64-bit offset (#2452).
#[path = "xview32_2452_tests.rs"]
mod narrow2452;
// FindResourceEx's language, the EnumResource calls, LoadString and a
// `.mui` satellite (#2450).
#[path = "resenum2450_tests.rs"]
mod resources2450;
// Which language's resource the loaders, FormatMessage and the version
// calls give, and SetThreadLocale (#2483, #2482).
#[path = "resuse2483_tests.rs"]
mod resources2483;
// FormatMessage's system messages: their languages and numbers (#2501).
#[path = "fmtsys2501_tests.rs"]
mod sysmsg2501;
