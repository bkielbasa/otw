//! NtQueryDirectoryObject (#2210) replayed against what `ntdir2210.c`
//! printed on Windows (`testdata/ntdir2210-windows.txt` for 64-bit,
//! `testdata/ntdir2210-x86-windows.txt` for 32-bit programs): the same
//! directory made, the same calls, printed the same way. Its
//! NtOpenDirectoryObject lines are left out: OTW does not offer it.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::win32::nt6::testing::{High, Sparse};

const WINDOWS: &str = include_str!("testdata/ntdir2210-windows.txt");
const WINDOWS_X86: &str = include_str!("testdata/ntdir2210-x86-windows.txt");
const OUT: u32 = 0x1000;
const ATTRIBUTES: u32 = 0x1100;
const NAME: u32 = 0x1200;
const TEXT: u32 = 0x1300;
const SIZE: u32 = 0x1500;
const TARGET: u32 = 0x1600;
const TARGET_TEXT: u32 = 0x1700;
const CONTEXT: u32 = 0x1800;
const RET: u32 = 0x1900;
const BUFFER: u32 = 0x2000;

struct Process {
    ctx: ApiContext,
    memory: Sparse,
    ptr: u32,
}

impl Process {
    fn new(ptr: u32) -> Self {
        let ctx = ApiContext::default();
        {
            let mut shared = ctx.shared.borrow_mut();
            shared.x64 = ptr == 8;
            shared.needs_nt = true;
            shared.pid = crate::win32::tid::next_id();
        }
        Self { ctx, memory: Sparse::new(ptr), ptr }
    }

    fn entry(&self) -> u32 {
        4 * self.ptr
    }

    fn nt(&mut self, name: &str, args: &[u64]) -> u32 {
        crate::win32::nt::call(&self.ctx, &mut self.memory, name, args).unwrap_or_else(|| panic!("{name} not handled")).wide.unwrap() as u32
    }

    fn unicode_string(&mut self, at: u32, text_at: u32, text: &str) {
        let units: Vec<u8> = text.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect();
        self.memory.write_bytes(text_at, &units).unwrap();
        let mut string = vec![0u8; 2 * self.ptr as usize];
        string[..2].copy_from_slice(&(units.len() as u16 - 2).to_le_bytes());
        string[2..4].copy_from_slice(&(units.len() as u16).to_le_bytes());
        string[self.ptr as usize..][..4].copy_from_slice(&text_at.to_le_bytes());
        self.memory.write_bytes(at, &string).unwrap();
    }

    /// `function`(&handle, all access, `name` in `root`, `rest`...).
    fn make(&mut self, function: &str, root: u32, name: &str, rest: &[u64]) -> u32 {
        self.unicode_string(NAME, TEXT, name);
        let ptr = self.ptr as usize;
        let mut attributes = vec![0u8; 6 * ptr];
        attributes[..4].copy_from_slice(&(6 * self.ptr).to_le_bytes());
        attributes[ptr..ptr + 4].copy_from_slice(&root.to_le_bytes());
        attributes[2 * ptr..2 * ptr + 4].copy_from_slice(&NAME.to_le_bytes());
        // (A directory as the runtime makes it, with OBJ_OPENIF: one that
        // is there is a collision without, #2334.)
        let open_if = function == "NtCreateDirectoryObject";
        attributes[3 * ptr..3 * ptr + 4].copy_from_slice(&(if open_if { 0xC0u32 } else { 0x40 }).to_le_bytes());
        self.memory.write_bytes(ATTRIBUTES, &attributes).unwrap();
        let mut args = vec![u64::from(OUT), if open_if { 0xF000F } else { 0x1F_0003 }, u64::from(ATTRIBUTES)];
        args.extend_from_slice(rest);
        let status = self.nt(function, &args);
        assert!(status == 0 || open_if && status == 0x4000_0000, "{function} {name}: {status:#x}");
        self.memory.read_ptr(OUT).unwrap() as u32
    }

    fn close(&mut self, handle: u32) {
        assert_eq!(crate::win32::ntnative::kernel(&self.ctx, &mut self.memory, "CloseHandle", &[handle]), 1);
    }

    fn query(&mut self, directory: u32, length: u32, single: bool, restart: bool, ret: bool) -> u32 {
        self.memory.write_bytes(BUFFER, &[0xAA; 4096]).unwrap();
        self.memory.write_u32(RET, 0xDEAD_BEEF).unwrap();
        let ret = if ret { u64::from(RET) } else { 0 };
        self.nt("NtQueryDirectoryObject", &[u64::from(directory), u64::from(BUFFER), u64::from(length), u64::from(single), u64::from(restart), u64::from(CONTEXT), ret])
    }

    fn u32(&mut self, at: u32) -> u32 {
        self.memory.read_u32(at).unwrap()
    }

    /// A UNICODE_STRING: (text, Length, MaximumLength, Buffer).
    fn string(&mut self, at: u32) -> (String, u32, u32, u32) {
        let sizes = self.u32(at);
        let buffer = self.memory.read_ptr(at + self.ptr).unwrap() as u32;
        let bytes = self.memory.read_bytes(buffer, (sizes & 0xFFFF) as usize).unwrap();
        let units: Vec<u16> = bytes.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
        (String::from_utf16(&units).unwrap(), sizes & 0xFFFF, sizes >> 16, buffer)
    }

    /// The probe's `singles`.
    fn singles(&mut self, label: &str, directory: u32) -> Vec<String> {
        let entry = self.entry();
        let mut lines = Vec::new();
        self.memory.write_u32(CONTEXT, 0xDEAD).unwrap();
        loop {
            let before = self.u32(CONTEXT);
            let status = self.query(directory, 4096, true, lines.is_empty(), true);
            let (context, ret) = (self.u32(CONTEXT), self.u32(RET));
            if status != 0 {
                lines.sort();
                lines.insert(0, format!("{label} end status=0x{status:08x} context={context} ret=0x{ret:x}"));
                return lines;
            }
            assert_eq!(context, if lines.is_empty() { 1 } else { before + 1 });
            let name = self.string(BUFFER);
            let kind = self.string(BUFFER + 2 * self.ptr);
            let mut nul = |s: &(String, u32, u32, u32)| u32::from(self.memory.read_bytes(s.3 + s.1, 2).unwrap() == [0, 0]);
            let nuls = format!("{}{}", nul(&name), nul(&kind));
            let zero = self.memory.read_bytes(BUFFER + entry, entry as usize).unwrap().iter().all(|&b| b == 0);
            lines.push(format!(
                "{label} name=[{}] {}/{} at={:+} type=[{}] {}/{} at={:+} nul={nuls} zero={} ret-over={}",
                name.0, name.1, name.2, name.3 as i32 - BUFFER as i32 - 2 * entry as i32,
                kind.0, kind.1, kind.2, kind.3 as i32 - name.3 as i32 - name.2 as i32,
                u32::from(zero), ret as i32 - (2 * entry + name.2 + kind.2) as i32
            ));
        }
    }

    /// The probe's `many`.
    fn many(&mut self, label: &str, directory: u32, length: u32, single: bool) -> String {
        self.memory.write_u32(CONTEXT, 0).unwrap();
        let status = self.query(directory, length, single, true, true);
        let mut entries = 0;
        if status == 0 || status == STATUS_MORE_ENTRIES {
            // (An untouched buffer has "names" to its end, and the probe
            // walked past it: 4096 bytes of entries and one more.)
            while entries < 4096 / self.entry() && self.u32(BUFFER + entries * self.entry()) & 0xFFFF != 0 {
                entries += 1;
            }
            entries += u32::from(entries == 4096 / self.entry());
        }
        let (context, ret) = (self.u32(CONTEXT), self.u32(RET));
        let ret = match ret {
            0xDEAD_BEEF => "untouched",
            0 => "0",
            ret if ret > length => "over",
            ret if ret == length => "all",
            _ => "some",
        };
        let first = if status != 0 { self.u32(BUFFER) & 0xFF } else { 0 };
        format!("{label} single={} status=0x{status:08x} entries={entries} context={context} ret={ret} first=0x{first:02x}", u32::from(single))
    }
}

/// The probe's lines but the ones that made the objects, those of
/// NtOpenDirectoryObject and the two through its handles.
fn kept(windows: &str) -> Vec<&str> {
    let left_out = ["query-only", "traverse-only", "open"];
    windows.lines().filter(|l| l.contains('=') && !left_out.iter().any(|label| l.starts_with(label))).collect()
}

#[test]
fn a_directory_lists_its_objects_as_on_windows() {
    for (ptr, windows) in [(8, WINDOWS), (4, WINDOWS_X86)] {
        let mut p = Process::new(ptr);
        // (A directory for each width: OTW keeps a link made in one.)
        let path = format!("\\BaseNamedObjects\\otw-ntdir2210-{ptr}");
        let directory = p.make("NtCreateDirectoryObject", 0, &path, &[]);
        let empty = p.make("NtCreateDirectoryObject", 0, &format!("{path}e"), &[]);
        let mut got = p.singles("none", empty);
        got.push(p.many("none", empty, 4096, false));
        let event = p.make("NtCreateEvent", directory, "An.Event", &[0, 0]);
        let mut handles = vec![p.make("NtCreateMutant", directory, "tty_list.mutex", &[0])];
        handles.push(p.make("NtCreateSemaphore", directory, "sem", &[0, 1]));
        p.memory.write_bytes(SIZE, &4096u64.to_le_bytes()).unwrap();
        handles.push(p.make("NtCreateSection", directory, "cygpid.7", &[u64::from(SIZE), 4, 0x0800_0000, 0]));
        handles.push(p.make("NtCreateTimer", directory, "a timer", &[0]));
        p.unicode_string(TARGET, TARGET_TEXT, "cygpid.7");
        handles.push(p.make("NtCreateSymbolicLinkObject", directory, "winpid.44", &[u64::from(TARGET)]));
        let inner = p.make("NtCreateDirectoryObject", directory, "inner", &[]);
        handles.push(p.make("NtCreateEvent", inner, "below", &[0, 0]));
        got.extend(p.singles("own", directory));
        let entry = p.entry();
        for (length, single) in [(4096, false), (0, false), (0, true), (entry, true), (2 * entry, true), (2 * entry, false), (2 * entry + 200, true)] {
            got.push(p.many("own", directory, length, single));
        }
        got.push(p.many("event", event, 4096, true));
        got.push(p.many("closed", 0x7FF8, 4096, true));
        got.push(p.many("null", 0, 4096, true));
        for (label, from, restart) in [("noret", 0, true), ("from 3", 3, false), ("from 7", 7, false), ("from 100", 100, false)] {
            p.memory.write_u32(CONTEXT, from).unwrap();
            let status = p.query(directory, 4096, true, restart, false);
            got.push(format!("{label} 0x{status:08x} context={}", p.u32(CONTEXT)));
        }
        p.close(event);
        got.extend(p.singles("closed-event", directory));
        for handle in handles {
            p.close(handle);
        }
        assert_eq!(got, kept(windows), "ptr {ptr}");
    }
}

/// Another process's objects are there too: the MSYS2 runtime looks for
/// the other processes' `cygpid.N`.
#[test]
fn a_directory_holds_the_objects_of_every_process() {
    let path = "\\BaseNamedObjects\\otw-ntdir2210-two";
    let (mut one, mut two) = (Process::new(8), Process::new(8));
    let mut held = Vec::new();
    for (p, name) in [(&mut one, "cygpid.1"), (&mut two, "cygpid.2")] {
        let directory = p.make("NtCreateDirectoryObject", 0, path, &[]);
        p.memory.write_bytes(SIZE, &4096u64.to_le_bytes()).unwrap();
        held.push((directory, p.make("NtCreateSection", directory, name, &[u64::from(SIZE), 4, 0x0800_0000, 0])));
    }
    let lines = one.singles("x", held[0].0);
    assert_eq!(lines.len(), 3, "{lines:?}");
    assert!(lines[1].contains("[cygpid.1]") && lines[2].contains("[cygpid.2]"), "{lines:?}");
    one.close(held[0].1);
    two.close(held[1].1);
    assert_eq!(one.singles("x", held[0].0).len(), 1, "gone with their handles");
}

#[test]
fn the_named_objects_directories_hold_the_win32_names() {
    let keys = [("Global\\G", "Event"), ("plain", "Mutant"), ("\\BaseNamedObjects\\dir\\In", "Section"), ("AppContainerNamedObjects\\S-1-15-2-1\\p", "Event")];
    let list = |path: &str| crate::win32::kobj::directory::list(path, keys.iter().copied(), &[]);
    assert_eq!(list("\\basenamedobjects"), vec![("G".to_string(), "Event"), ("dir".to_string(), "Directory")]);
    assert_eq!(list("\\BaseNamedObjects\\DIR"), vec![("In".to_string(), "Section")]);
    assert_eq!(list("\\BaseNamedObjects\\di"), vec![]);
    assert_eq!(list("\\Sessions\\1\\BaseNamedObjects"), vec![("plain".to_string(), "Mutant")]);
    assert_eq!(list("\\Sessions\\1\\AppContainerNamedObjects\\S-1-15-2-1"), vec![("p".to_string(), "Event")]);
}

/// A 64-bit program's buffer, context and length above 4 GiB with no low
/// mirror: written, and pointed to, whole.
#[test]
fn nt_query_directory_object_writes_above_4_gib() {
    const HEAP: u64 = 0x8_0000_0000;
    let mut p = Process::new(8);
    let directory = p.make("NtCreateDirectoryObject", 0, "\\BaseNamedObjects\\otw-ntdir2210-high", &[]);
    let event = p.make("NtCreateEvent", directory, "e", &[0, 0]);
    let mut m = High::new();
    let args = [u64::from(directory), HEAP + 0x100, 0x200, 1, 1, HEAP, HEAP + 8];
    let status = crate::win32::nt::call(&p.ctx, &mut m, "NtQueryDirectoryObject", &args).unwrap().wide.unwrap();
    assert_eq!(status, 0);
    assert_eq!((m.read_u32_at(HEAP), m.read_u32_at(HEAP + 8)), (Some(1), Some(64 + 4 + 12)));
    assert_eq!(m.read_u64_at(HEAP + 0x108), Some(HEAP + 0x140), "the name's buffer");
    assert_eq!(m.read_u64_at(HEAP + 0x118), Some(HEAP + 0x144), "the type's buffer");
    assert_eq!(m.read_bytes_at(HEAP + 0x140, 4), Some(vec![b'e', 0, 0, 0]));
    p.close(event);
}

/// The debug buffer: none, which the runtime takes as "no heaps".
#[test]
fn there_is_no_query_debug_buffer() {
    let mut p = Process::new(8);
    assert_eq!(p.nt("RtlCreateQueryDebugBuffer", &[0x10_0000, 0]), 0);
}
