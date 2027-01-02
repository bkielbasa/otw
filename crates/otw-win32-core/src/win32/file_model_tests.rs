//! A file is one array of bytes (#2968): whatever reads it, by whatever
//! way (ReadFile at an OVERLAPPED's offset or at the position, NtReadFile,
//! a view of any mapping), gets what was written last, by whatever way
//! (WriteFile, NtWriteFile, a view), in whatever order the program's
//! threads took their steps.
//!
//! The threads' orders are chosen, not waited for: a second thread (the
//! same process on a memory of its own, as a thread on its own CPU has)
//! does its whole step at a place another thread's call names
//! (`interleave::point`). A view's store on another CPU is a store into
//! the cache's memory, as the CPU does it.
//!
//! What it was written for: qBittorrent 5.3.2 (libtorrent 2.1) writes each
//! piece with WriteFile at an OVERLAPPED's offset through one handle from
//! several threads. A write took its place from the handle's position,
//! which another thread's write had moved meanwhile: the piece landed
//! where a later one overwrote it, and its own place stayed zeros.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::kernel::memory::{GuestMemory, SharedMemory};
use crate::kernel::pe::ImportName;
use crate::kernel::syscall::{Args, SystemCalls};
use crate::win32::gdi::dib_view_tests::Views;
use crate::win32::interleave;
use crate::win32::ApiContext;
use std::sync::Arc;

const NAME: u32 = 0x3000;
const OUT: u32 = 0x3500;
const HIGH: u32 = 0x3600;
const OVERLAPPED: u32 = 0x3800;
const STATUS: u32 = 0x3900;
const BUF: u32 = 0x10_0000;

const RW: u64 = 0xC000_0000;
const PAGE_READONLY: u64 = 2;
const PAGE_READWRITE: u64 = 4;
const FILE_MAP_WRITE: u64 = 2;
const FILE_MAP_READ: u64 = 4;

/// Two 64 KiB units and a part of a third that ends inside a page.
const SIZE: usize = 0x2_3800;

/// A thread of a process with drive C: of its own, and one file on it.
struct Disk {
    ctx: ApiContext,
    m: Views,
    file: ::std::path::PathBuf,
    name: String,
    _drive: Option<crate::win32::crt::TestDir>,
}

impl Disk {
    /// The file `C:\M2968\NAME.bin` of `size` zeros.
    fn new(name: &str, size: usize) -> Disk {
        let drive = crate::win32::crt::TestDir::drive(&format!("m2968-{name}"));
        ::std::fs::create_dir_all(drive.join("M2968")).unwrap();
        let name = format!("{name}.bin");
        let file = drive.join("M2968").join(&name);
        ::std::fs::write(&file, vec![0u8; size]).unwrap();
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().x64 = true;
        Disk { ctx, m: Views::new(8), file, name, _drive: Some(drive) }
    }

    /// Another thread of the process: its state, a memory of its own for
    /// what it passes to its calls.
    fn thread(&self) -> Disk {
        Disk { ctx: self.ctx.clone(), m: Views::new(8), file: self.file.clone(), name: self.name.clone(), _drive: None }
    }

    /// Another process on the same drive.
    fn process(&self) -> Disk {
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().x64 = true;
        Disk { ctx, m: Views::new(8), file: self.file.clone(), name: self.name.clone(), _drive: None }
    }

    fn call(&mut self, dll: &str, name: &str, args: &[u64]) -> u64 {
        let import = ImportName::ByName(name.into());
        let outcome = SystemCalls::call(&self.ctx, &mut self.m, dll, &import, &Args::from_wide(args, true), 0).unwrap_or_else(|| panic!("{name}"));
        outcome.wide.unwrap_or(u64::from(outcome.value))
    }

    fn k(&mut self, name: &str, args: &[u64]) -> u64 {
        self.call("kernel32.dll", name, args)
    }

    fn open(&mut self) -> u64 {
        let path = format!("C:\\M2968\\{}\0", self.name);
        self.m.write_bytes(NAME, path.as_bytes()).unwrap();
        let handle = self.k("CreateFileA", &[u64::from(NAME), RW, 7, 0, 3, 0, 0]);
        assert_ne!(handle as u32, u32::MAX, "opened: error {}", self.ctx.shared.borrow().last_error);
        handle
    }

    fn close(&mut self, h: u64) {
        self.k("CloseHandle", &[h]);
    }

    fn overlapped(&mut self, at: u64) -> u64 {
        self.m.write_bytes(OVERLAPPED, &[0; 32]).unwrap();
        self.m.write_u64(OVERLAPPED + 16, at).unwrap();
        u64::from(OVERLAPPED)
    }

    /// WriteFile at an OVERLAPPED's offset.
    fn write_at(&mut self, h: u64, at: u64, bytes: &[u8]) {
        self.m.write_bytes(BUF, bytes).unwrap();
        let overlapped = self.overlapped(at);
        assert_eq!(self.k("WriteFile", &[h, u64::from(BUF), bytes.len() as u64, u64::from(OUT), overlapped]), 1, "WriteFile at {at:#x}");
        assert_eq!(self.m.read_u32(OUT).unwrap() as usize, bytes.len(), "all written at {at:#x}");
    }

    /// ReadFile at an OVERLAPPED's offset.
    fn read_at(&mut self, h: u64, at: u64, n: usize) -> Vec<u8> {
        let overlapped = self.overlapped(at);
        assert_eq!(self.k("ReadFile", &[h, u64::from(BUF), n as u64, u64::from(OUT), overlapped]), 1, "ReadFile at {at:#x}");
        let read = self.m.read_u32(OUT).unwrap() as usize;
        self.m.read_bytes(BUF, read).unwrap()
    }

    fn seek(&mut self, h: u64, at: u64) {
        self.m.write_u32(HIGH, (at >> 32) as u32).unwrap();
        self.k("SetFilePointer", &[h, at & 0xFFFF_FFFF, u64::from(HIGH), 0]);
    }

    fn position(&mut self, h: u64) -> u64 {
        self.m.write_u32(HIGH, 0).unwrap();
        self.k("SetFilePointer", &[h, 0, u64::from(HIGH), 1]) & 0xFFFF_FFFF
    }

    /// WriteFile at the position.
    fn write_here(&mut self, h: u64, bytes: &[u8]) {
        self.m.write_bytes(BUF, bytes).unwrap();
        assert_eq!(self.k("WriteFile", &[h, u64::from(BUF), bytes.len() as u64, u64::from(OUT), 0]), 1);
    }

    /// NtWriteFile or NtReadFile with a ByteOffset: what was moved.
    fn nt(&mut self, name: &str, h: u64, at: u64, n: usize) -> usize {
        self.m.write_u64(HIGH, at).unwrap();
        self.m.write_bytes(STATUS, &[0; 16]).unwrap();
        let status = self.call("ntdll.dll", name, &[h, 0, 0, 0, u64::from(STATUS), u64::from(BUF), n as u64, u64::from(HIGH), 0]);
        assert_eq!(status as u32, 0, "{name} at {at:#x}");
        self.m.read_u64(STATUS + 8).unwrap() as usize
    }

    fn nt_write(&mut self, h: u64, at: u64, bytes: &[u8]) {
        self.m.write_bytes(BUF, bytes).unwrap();
        assert_eq!(self.nt("NtWriteFile", h, at, bytes.len()), bytes.len());
    }

    fn nt_read(&mut self, h: u64, at: u64, n: usize) -> Vec<u8> {
        let read = self.nt("NtReadFile", h, at, n);
        self.m.read_bytes(BUF, read).unwrap()
    }

    fn mapping(&mut self, h: u64, protect: u64) -> u64 {
        let mapping = self.k("CreateFileMappingW", &[h, 0, protect, 0, 0, 0]);
        assert_ne!(mapping, 0, "mapping: error {}", self.ctx.shared.borrow().last_error);
        mapping
    }

    /// MapViewOfFile of `length` bytes (0: the rest) from `offset`.
    fn view(&mut self, mapping: u64, access: u64, offset: u64, length: u64) -> u64 {
        let view = self.k("MapViewOfFile", &[mapping, access, 0, offset, length]);
        assert_ne!(view, 0, "view at {offset:#x}: error {}", self.ctx.shared.borrow().last_error);
        view
    }

    fn unmap(&mut self, view: u64) {
        assert_eq!(self.k("UnmapViewOfFile", &[view]), 1);
    }

    fn flush(&mut self, at: u64, n: u64) {
        assert_eq!(self.k("FlushViewOfFile", &[at, n]), 1, "flush {n:#x} at {at:#x}");
    }

    /// The program's store into a view.
    fn poke(&mut self, at: u64, bytes: &[u8]) {
        self.m.write_bytes(at as u32, bytes).unwrap();
    }

    fn peek(&mut self, at: u64, n: usize) -> Vec<u8> {
        self.m.read_bytes(at as u32, n).unwrap()
    }

    /// The file on the host.
    fn host(&self) -> Vec<u8> {
        ::std::fs::read(&self.file).unwrap()
    }

    /// The memory of the 64 KiB unit `index` of the file's cache: where a
    /// store through a view on another CPU lands.
    fn unit(&self, index: u64) -> Arc<SharedMemory> {
        let name = self.name.to_ascii_lowercase().into_bytes();
        super::mapped_file::unit_of(&name, index).expect("the file has a cache")
    }
}

/// `n` bytes no other tag has, none of them zero, that do not repeat
/// (bytes read from another place of them are other bytes).
fn pattern(tag: usize, n: usize) -> Vec<u8> {
    (0..n).map(|i| (((i as u32 ^ (tag as u32) << 20).wrapping_mul(0x9E37_79B1) >> 17) as u8) | 0x80).collect()
}

/// Where two byte arrays first differ, for a message.
fn differ(got: &[u8], want: &[u8]) -> Option<String> {
    if got.len() != want.len() {
        return Some(format!("{:#x} bytes, not {:#x}", got.len(), want.len()));
    }
    let at = got.iter().zip(want).position(|(a, b)| a != b)?;
    let n = got[at..].iter().zip(&want[at..]).take_while(|(a, b)| a != b).count();
    Some(format!("differs at {at:#x} for {n:#x} bytes: has {:02x}, written {:02x}", got[at], want[at]))
}

fn same(got: &[u8], want: &[u8], what: &str) {
    if let Some(how) = differ(got, want) {
        panic!("{what}: {how}");
    }
}

/// What the other thread does in the middle of a call.
#[derive(Clone, Copy, Debug)]
enum Other {
    Write,
    Read,
    Seek,
    NtWrite,
}

const OTHERS: [Other; 4] = [Other::Write, Other::Read, Other::Seek, Other::NtWrite];

/// The other thread's step on the same handle, at `at`: what it wrote.
fn other_step(mut thread: Disk, h: u64, other: Other, at: u64) -> impl FnOnce() + 'static {
    move || match other {
        Other::Write => thread.write_at(h, at, &pattern(2, 0x8000)),
        Other::Read => {
            thread.read_at(h, at, 0x8000);
        }
        Other::Seek => thread.seek(h, at),
        Other::NtWrite => thread.nt_write(h, at, &pattern(2, 0x8000)),
    }
}

fn writes(other: Other) -> bool {
    matches!(other, Other::Write | Other::NtWrite)
}

/// The places in a write's call another thread's step may fall in.
const IN_A_WRITE: [&str; 3] = ["WriteFile: offset taken", "write: placed", "write: moved"];
/// The places in a read's call.
const IN_A_READ: [&str; 3] = ["ReadFile: offset taken", "read: placed", "read: moved"];

#[test]
fn a_write_at_an_offset_lands_there_whatever_another_thread_does_to_the_handle_meanwhile() {
    for place in IN_A_WRITE {
        for other in OTHERS {
            for native in [false, true] {
                let mut d = Disk::new("write-at", 0x4_0000);
                let h = d.open();
                let mut model = vec![0u8; 0x4_0000];
                interleave::at(place, other_step(d.thread(), h, other, 0x2_0000));
                let bytes = pattern(1, 0x8000);
                if native {
                    d.nt_write(h, 0x1_0000, &bytes);
                } else {
                    d.write_at(h, 0x1_0000, &bytes);
                }
                assert_eq!(interleave::left(), Vec::<&str>::new(), "{place}: the call came there");
                model[0x1_0000..0x1_8000].copy_from_slice(&bytes);
                if writes(other) {
                    model[0x2_0000..0x2_8000].copy_from_slice(&pattern(2, 0x8000));
                }
                let what = format!("{other:?} at `{place}` of a write (native {native})");
                same(&d.host(), &model, &what);
                same(&d.read_at(h, 0, 0x4_0000), &model, &what);
                d.close(h);
            }
        }
    }
}

#[test]
fn a_read_at_an_offset_reads_there_whatever_another_thread_does_to_the_handle_meanwhile() {
    for place in IN_A_READ {
        for other in OTHERS {
            for native in [false, true] {
                let mut d = Disk::new("read-at", 0x4_0000);
                let h = d.open();
                let mut model = pattern(3, 0x4_0000);
                d.write_at(h, 0, &model);
                interleave::at(place, other_step(d.thread(), h, other, 0x2_0000));
                let read = if native { d.nt_read(h, 0x1_0000, 0x8000) } else { d.read_at(h, 0x1_0000, 0x8000) };
                assert_eq!(interleave::left(), Vec::<&str>::new(), "{place}: the call came there");
                let what = format!("{other:?} at `{place}` of a read (native {native})");
                same(&read, &model[0x1_0000..0x1_8000], &what);
                if writes(other) {
                    model[0x2_0000..0x2_8000].copy_from_slice(&pattern(2, 0x8000));
                }
                same(&d.host(), &model, &what);
                d.close(h);
            }
        }
    }
}

#[test]
fn the_position_after_a_write_at_an_offset_is_past_the_one_that_ended_last() {
    for place in IN_A_WRITE {
        let mut d = Disk::new("position", 0x4_0000);
        let h = d.open();
        interleave::at(place, other_step(d.thread(), h, Other::Write, 0x2_0000));
        d.write_at(h, 0x1_0000, &pattern(1, 0x8000));
        // (The other's whole write was inside this one.)
        assert_eq!(d.position(h), 0x1_8000, "{place}");
        d.close(h);
    }
}

#[test]
fn a_write_to_the_end_of_the_file_is_at_its_end_wherever_another_thread_put_the_position() {
    for place in IN_A_WRITE {
        let mut d = Disk::new("to-the-end", 0x1000);
        let h = d.open();
        interleave::at(place, other_step(d.thread(), h, Other::Seek, 0x10));
        // (FILE_WRITE_TO_END_OF_FILE: an offset of all ones.)
        d.write_at(h, u64::MAX, b"END");
        let host = d.host();
        assert_eq!((host.len(), &host[0x1000..]), (0x1003, &b"END"[..]), "{place}");
        d.close(h);
    }
}

/// The program's own pattern: 92 pieces of 32 KiB (the last one short),
/// each a WriteFile at its offset through one handle that started empty,
/// in no order, two threads' writes one inside the other.
#[test]
fn pieces_written_through_one_handle_by_several_threads_are_all_in_the_file() {
    const PIECE: usize = 32768;
    const TOTAL: usize = 3_000_000;
    let pieces = TOTAL.div_ceil(PIECE);
    let piece = |index: usize| pattern(index, PIECE.min(TOTAL - index * PIECE));
    for (round, place) in IN_A_WRITE.into_iter().enumerate() {
        let mut d = Disk::new("pieces", 0);
        let h = d.open();
        // (Every piece once, in an order of its own each round.)
        let order: Vec<usize> = (0..pieces).map(|i| (i * 37 + 11 * round) % pieces).collect();
        for pair in order.chunks(2) {
            if let [_, inner] = *pair {
                let mut thread = d.thread();
                interleave::at(place, move || thread.write_at(h, (inner * PIECE) as u64, &piece(inner)));
            }
            d.write_at(h, (pair[0] * PIECE) as u64, &piece(pair[0]));
            assert_eq!(interleave::left(), Vec::<&str>::new());
        }
        d.close(h);
        let model: Vec<u8> = (0..pieces).flat_map(piece).collect();
        same(&d.host(), &model, &format!("the other thread's write at `{place}`"));
    }
}

/// A file with a view that may be written, and a second handle:
/// (the mapping's handle of the file, the mapping, the view, the second).
fn with_view(d: &mut Disk) -> (u64, u64, u64, u64) {
    let h = d.open();
    let mapping = d.mapping(h, PAGE_READWRITE);
    let view = d.view(mapping, FILE_MAP_WRITE, 0, 0);
    let h2 = d.open();
    (h, mapping, view, h2)
}

fn close_all(d: &mut Disk, views: &[u64], handles: &[u64]) {
    for &view in views {
        d.unmap(view);
    }
    for &handle in handles {
        d.close(handle);
    }
}

#[test]
fn a_views_store_while_writefile_brings_its_bytes_into_the_page_still_reaches_the_file() {
    for place in ["cache: before take in", "cache: taken in"] {
        let mut d = Disk::new("take-in", SIZE);
        let (h, mapping, view, h2) = with_view(&mut d);
        let unit = d.unit(0);
        // (Another CPU's store into the same page, beside the write.)
        interleave::at(place, move || unit.write_at(0x900, b"V"));
        d.write_at(h2, 0x100, b"W");
        assert_eq!(interleave::left(), Vec::<&str>::new());
        assert_eq!((d.peek(view + 0x100, 1), d.peek(view + 0x900, 1)), (b"W".to_vec(), b"V".to_vec()), "{place}: the view");
        assert_eq!(d.read_at(h2, 0x900, 1), b"V", "{place}: ReadFile");
        close_all(&mut d, &[view], &[mapping, h, h2]);
        let host = d.host();
        assert_eq!((host[0x100], host[0x900]), (b'W', b'V'), "{place}: the file");
    }
}

#[test]
fn a_views_store_while_its_page_is_written_back_reaches_the_file_the_next_time() {
    let mut d = Disk::new("write-back", SIZE);
    let (h, mapping, view, h2) = with_view(&mut d);
    let unit = d.unit(0);
    d.poke(view + 0x900, b"V");
    interleave::at("cache: page copied", move || unit.write_at(0x901, b"X"));
    d.flush(view, 0);
    assert_eq!(interleave::left(), Vec::<&str>::new());
    assert_eq!(d.host()[0x900], b'V');
    assert_eq!(d.read_at(h2, 0x900, 2), b"VX", "ReadFile");
    close_all(&mut d, &[view], &[mapping, h, h2]);
    assert_eq!(&d.host()[0x900..0x902], b"VX");
}

#[test]
fn a_view_that_ends_inside_a_page_meets_reads_and_writes_to_the_files_last_byte() {
    let mut d = Disk::new("last-byte", SIZE);
    let (h, mapping, view, h2) = with_view(&mut d);
    let last = SIZE as u64 - 1;
    d.poke(view + last, b"L");
    assert_eq!(d.read_at(h2, last, 4), b"L", "the view's last byte, and no more than the file has");
    d.write_at(h2, last - 1, b"MN");
    assert_eq!(d.peek(view + last - 1, 2), b"MN");
    // Past the file's end in the view's last page: the page's, never the file's.
    d.poke(view + last + 1, b"Z");
    d.flush(view, 0);
    assert_eq!(d.host().len(), SIZE);
    close_all(&mut d, &[view], &[mapping, h, h2]);
    let host = d.host();
    assert_eq!((host.len(), &host[SIZE - 2..]), (SIZE, &b"MN"[..]));
}

#[test]
fn views_of_two_units_made_while_the_other_is_written_are_one_file() {
    let mut d = Disk::new("two-units", SIZE);
    let h = d.open();
    let mapping = d.mapping(h, PAGE_READWRITE);
    let first = d.view(mapping, FILE_MAP_WRITE, 0, 0x1_0000);
    d.poke(first + 0xFFFF, b"A");
    // (Made while the first holds a byte the file does not have yet.)
    let second = d.view(mapping, FILE_MAP_WRITE, 0x1_0000, 0);
    d.poke(second, b"B");
    let h2 = d.open();
    let other = d.mapping(h2, PAGE_READONLY);
    let whole = d.view(other, FILE_MAP_READ, 0, 0);
    assert_eq!(d.peek(whole + 0xFFFF, 2), b"AB", "a view of another mapping");
    assert_eq!(d.read_at(h2, 0xFFFF, 2), b"AB", "ReadFile");
    d.write_at(h2, 0xFFFE, b"wxyz");
    assert_eq!((d.peek(first + 0xFFFE, 2), d.peek(second, 2)), (b"wx".to_vec(), b"yz".to_vec()), "a write across the two");
    close_all(&mut d, &[first, second, whole], &[mapping, other, h, h2]);
    assert_eq!(&d.host()[0xFFFE..0x1_0002], b"wxyz");
}

#[test]
fn a_file_made_longer_under_a_view_keeps_what_the_view_and_the_handles_wrote() {
    let mut d = Disk::new("longer", SIZE);
    let (h, mapping, view, h2) = with_view(&mut d);
    d.poke(view + SIZE as u64 - 1, b"E");
    d.seek(h2, SIZE as u64 + 0x5000);
    assert_eq!(d.k("SetEndOfFile", &[h2]), 1);
    d.write_at(h2, SIZE as u64 + 0x1000, b"past");
    assert_eq!(d.read_at(h2, SIZE as u64 - 1, 2), b"E\0", "the view's last byte, then the new zeros");
    // A view of the longer file, of a mapping of its own.
    let longer = d.mapping(h2, PAGE_READWRITE);
    let wide = d.view(longer, FILE_MAP_WRITE, 0, 0);
    assert_eq!(d.peek(wide + SIZE as u64 + 0x1000, 4), b"past");
    d.poke(wide + SIZE as u64 + 0x4FFF, b"F");
    d.poke(view + 0x10, b"G");
    assert_eq!(d.peek(wide + 0x10, 1), b"G");
    close_all(&mut d, &[view, wide], &[mapping, longer, h, h2]);
    let host = d.host();
    assert_eq!(host.len(), SIZE + 0x5000);
    assert_eq!((host[0x10], host[SIZE - 1], &host[SIZE + 0x1000..SIZE + 0x1004], host[SIZE + 0x4FFF]), (b'G', b'E', &b"past"[..], b'F'));
}

/// A view of the model's run: where it is, the part of the file it shows,
/// whether it may be written.
#[derive(Clone, Copy)]
struct Shown {
    at: u64,
    offset: usize,
    length: usize,
    writes: bool,
}

/// Every reader of the bytes from `at`: ReadFile at an offset through both
/// handles, and each view that shows them.
fn readers_agree(d: &mut Disk, model: &[u8], handles: &[u64], views: &[Shown], at: usize, n: usize, what: &str) {
    let n = n.min(model.len() - at);
    for &h in handles {
        same(&d.read_at(h, at as u64, n), &model[at..at + n], &format!("{what}: ReadFile {at:#x}+{n:#x}"));
    }
    for (index, view) in views.iter().enumerate() {
        let (from, to) = (at.max(view.offset), (at + n).min(view.offset + view.length));
        if from < to {
            let shown = d.peek(view.at + (from - view.offset) as u64, to - from);
            same(&shown, &model[from..to], &format!("{what}: view {index} (of {:#x}+{:#x}, writes {}) at {from:#x}", view.offset, view.length, view.writes));
        }
    }
}

/// Reads and writes by every way, views made, flushed and unmapped in
/// between, in orders a seed picks: after each step every reader of the
/// bytes it touched has the model's, and at the end so has the file.
#[test]
fn any_order_of_reads_writes_and_views_reads_what_was_written_last() {
    for seed in 1..=8u64 {
        let mut d = Disk::new("model", SIZE);
        let mut model = vec![0u8; SIZE];
        let mut state = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1;
        let mut next = move |below: usize| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            (state % below as u64) as usize
        };
        let handles = [d.open(), d.open()];
        let writing = d.mapping(handles[0], PAGE_READWRITE);
        let reading = d.mapping(handles[1], PAGE_READONLY);
        let mut views: Vec<Shown> = Vec::new();
        for step in 0..300 {
            let at = next(SIZE);
            let n = (1 + next(0x2800)).min(SIZE - at);
            let bytes = pattern(step, n);
            let what = format!("seed {seed} step {step}");
            match next(10) {
                0 | 1 => {
                    d.write_at(handles[next(2)], at as u64, &bytes);
                    model[at..at + n].copy_from_slice(&bytes);
                }
                2 => {
                    let h = handles[next(2)];
                    d.seek(h, at as u64);
                    d.write_here(h, &bytes);
                    model[at..at + n].copy_from_slice(&bytes);
                }
                3 => {
                    d.nt_write(handles[next(2)], at as u64, &bytes);
                    model[at..at + n].copy_from_slice(&bytes);
                }
                4..=6 => {
                    // A store through a view that may be written (one made if none shows the place).
                    let view = match views.iter().find(|v| v.writes && v.offset <= at && at < v.offset + v.length) {
                        Some(view) => *view,
                        None => {
                            let offset = at & !0xFFFF;
                            let view = Shown { at: d.view(writing, FILE_MAP_WRITE, offset as u64, 0), offset, length: SIZE - offset, writes: true };
                            views.push(view);
                            view
                        }
                    };
                    let n = n.min(view.offset + view.length - at);
                    d.poke(view.at + (at - view.offset) as u64, &bytes[..n]);
                    model[at..at + n].copy_from_slice(&bytes[..n]);
                }
                7 if !views.is_empty() => {
                    let view = views[next(views.len())];
                    let from = next(view.length);
                    let n = if next(2) == 0 { 0 } else { 1 + next(view.length - from) };
                    d.flush(view.at + from as u64, n as u64);
                }
                8 if !views.is_empty() => {
                    let view = views.remove(next(views.len()));
                    d.unmap(view.at);
                }
                _ => {
                    // A new view: of either mapping, from any 64 KiB unit, whole or a part.
                    let offset = next(3) * 0x1_0000;
                    let length = if next(2) == 0 { SIZE - offset } else { 1 + next(SIZE - offset) };
                    let writes = next(2) == 0;
                    let (mapping, access) = if writes { (writing, FILE_MAP_WRITE) } else if next(2) == 0 { (writing, FILE_MAP_READ) } else { (reading, FILE_MAP_READ) };
                    views.push(Shown { at: d.view(mapping, access, offset as u64, length as u64), offset, length, writes });
                    if views.len() > 6 {
                        d.unmap(views.remove(0).at);
                    }
                }
            }
            readers_agree(&mut d, &model, &handles, &views, at, n, &what);
        }
        readers_agree(&mut d, &model, &handles, &views, 0, SIZE, &format!("seed {seed} at the end"));
        let views: Vec<u64> = views.iter().map(|v| v.at).collect();
        close_all(&mut d, &views, &[writing, reading, handles[0], handles[1]]);
        same(&d.host(), &model, &format!("seed {seed}: the file"));
    }
}

#[test]
fn a_read_only_view_made_first_shows_what_is_written_to_the_file_afterwards() {
    let mut d = Disk::new("readonly-first", SIZE);
    let h = d.open();
    let reading = d.mapping(h, PAGE_READONLY);
    let view = d.view(reading, FILE_MAP_READ, 0, 0);
    assert!(!d.m.program_write((view + 0x3456) as u32, b"X"), "a read-only view's write faults");

    // Another process writes with WriteFile and NtWriteFile afterwards.
    let mut other = d.process();
    let oh = other.open();
    other.write_at(oh, 0x3456, b"A");
    assert_eq!(d.peek(view + 0x3456, 1), b"A", "another process's WriteFile");
    other.write_at(oh, 0xFFFE, b"bcde");
    assert_eq!(d.peek(view + 0xFFFE, 4), b"bcde", "across two 64 KiB units");
    other.nt_write(oh, 0x2_1000, b"nt");
    assert_eq!(d.peek(view + 0x2_1000, 2), b"nt", "another process's NtWriteFile");

    // Another thread of the same process writes with WriteFile and NtWriteFile.
    let mut thread = d.thread();
    thread.write_at(h, 0x400, b"same-write");
    assert_eq!(d.peek(view + 0x400, 10), b"same-write", "the same process's WriteFile on another CPU");
    thread.nt_write(h, 0x500, b"same-nt");
    assert_eq!(d.peek(view + 0x500, 7), b"same-nt", "the same process's NtWriteFile on another CPU");

    // A writable mapping and view made afterwards: stores into it are in the
    // earlier read-only view at once, in the other process and in this one.
    let om = other.mapping(oh, PAGE_READWRITE);
    let ov = other.view(om, FILE_MAP_WRITE, 0, 0);
    other.poke(ov + 0x1_2345, b"later-other");
    assert_eq!(d.peek(view + 0x1_2345, 11), b"later-other", "a store into another process's later writable view");

    let wm = d.mapping(h, PAGE_READWRITE);
    let wv = d.view(wm, FILE_MAP_WRITE, 0, 0);
    d.poke(wv + 0x2_37F0, b"later-own");
    assert_eq!(d.peek(view + 0x2_37F0, 9), b"later-own", "a store into the same process's later writable view");
    assert!(!d.m.program_write((view + 0x2_37F0) as u32, b"!"), "still read-only");
    assert_eq!(d.peek(view + 0x2_37F0, 9), b"later-own");

    close_all(&mut other, &[ov], &[om, oh]);
    close_all(&mut d, &[wv, view], &[wm, reading, h]);
    let host = d.host();
    assert_eq!(host[0x3456], b'A');
    assert_eq!(&host[0xFFFE..0x1_0002], b"bcde");
    assert_eq!(&host[0x2_1000..0x2_1002], b"nt");
    assert_eq!(&host[0x400..0x40A], b"same-write");
    assert_eq!(&host[0x500..0x507], b"same-nt");
    assert_eq!(&host[0x1_2345..0x1_2350], b"later-other");
    assert_eq!(&host[0x2_37F0..0x2_37F9], b"later-own");
}

#[test]
fn a_reader_process_with_read_only_views_sees_every_write_of_another_process_in_any_order() {
    for seed in 1..=4u64 {
        let mut writer = Disk::new("reader-writer", SIZE);
        let mut reader = writer.process();
        let mut model = vec![0u8; SIZE];
        let mut state = seed.wrapping_mul(0xD1B5_4A32_D192_ED03) | 1;
        let mut next = move |below: usize| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            (state % below as u64) as usize
        };
        let rh = reader.open();
        let reading = reader.mapping(rh, PAGE_READONLY);
        // Mapped read-only before any writable mapping of the file exists.
        let mut read_views = vec![Shown { at: reader.view(reading, FILE_MAP_READ, 0, 0), offset: 0, length: SIZE, writes: false }];
        let wh = writer.open();
        let mut writing: Option<u64> = None;
        let mut write_views: Vec<Shown> = Vec::new();
        for step in 0..150 {
            let at = next(SIZE);
            let n = (1 + next(0x2800)).min(SIZE - at);
            let bytes = pattern(step + 1, n);
            let what = format!("seed {seed} step {step}");
            match next(8) {
                0..=2 => {
                    writer.write_at(wh, at as u64, &bytes);
                    model[at..at + n].copy_from_slice(&bytes);
                }
                3 => {
                    writer.nt_write(wh, at as u64, &bytes);
                    model[at..at + n].copy_from_slice(&bytes);
                }
                4 | 5 => {
                    let wm = *writing.get_or_insert_with(|| writer.mapping(wh, PAGE_READWRITE));
                    let view = match write_views.iter().find(|v| v.offset <= at && at < v.offset + v.length) {
                        Some(view) => *view,
                        None => {
                            let offset = at & !0xFFFF;
                            let view = Shown { at: writer.view(wm, FILE_MAP_WRITE, offset as u64, 0), offset, length: SIZE - offset, writes: true };
                            write_views.push(view);
                            view
                        }
                    };
                    let n = n.min(view.offset + view.length - at);
                    writer.poke(view.at + (at - view.offset) as u64, &bytes[..n]);
                    model[at..at + n].copy_from_slice(&bytes[..n]);
                }
                6 if !write_views.is_empty() => {
                    let view = write_views.remove(next(write_views.len()));
                    writer.unmap(view.at);
                }
                _ => {
                    let offset = next(3) * 0x1_0000;
                    let length = if next(2) == 0 { SIZE - offset } else { 1 + next(SIZE - offset) };
                    read_views.push(Shown { at: reader.view(reading, FILE_MAP_READ, offset as u64, length as u64), offset, length, writes: false });
                    if read_views.len() > 4 {
                        reader.unmap(read_views.remove(0).at);
                    }
                }
            }
            readers_agree(&mut reader, &model, &[rh], &read_views, at, n, &format!("{what} (reader)"));
            readers_agree(&mut writer, &model, &[wh], &write_views, at, n, &format!("{what} (writer)"));
        }
        readers_agree(&mut reader, &model, &[rh], &read_views, 0, SIZE, &format!("seed {seed} end (reader)"));
        let rv: Vec<u64> = read_views.iter().map(|v| v.at).collect();
        let wv: Vec<u64> = write_views.iter().map(|v| v.at).collect();
        close_all(&mut reader, &rv, &[reading, rh]);
        let mut wh_all = vec![wh];
        if let Some(wm) = writing {
            wh_all.insert(0, wm);
        }
        close_all(&mut writer, &wv, &wh_all);
        same(&writer.host(), &model, &format!("seed {seed}: the file"));
    }
}
