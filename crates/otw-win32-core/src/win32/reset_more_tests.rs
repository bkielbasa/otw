//! What `reset2384.c` measured (testdata/reset2384-windows.txt), replayed
//! for 32- and 64-bit programs, below 4 GiB and above (#2384): MEM_RESET,
//! its undo, a discard, an offer and a reclaim of offered pages and of
//! views, what ends the reset state, and the arguments.
//!
//! The probe's writes are the memory's here, its reads too, where the
//! memory knows the pages made (`page_made`), as the kernel does.

use super::*;
use crate::win32::gdi::dib_view_tests::Views;

const WINDOWS_2384: &str = include_str!("testdata/reset2384-windows.txt");
/// Below and above 4 GiB, for a 32- and a 64-bit program.
const PROGRAMS: [(bool, bool); 3] = [(false, false), (true, false), (true, true)];
const FILE_MAP_COPY: u64 = 1;
const FILE_MAP_WRITE: u64 = 2;
const FILE_MAP_READ: u64 = 4;

/// A replay of `reset2384.c` on the block at `base`.
fn replay(ctx: &ApiContext, base: u64) -> Replay<'_> {
    Replay { lines: WINDOWS_2384, ..Replay::new(ctx, base) }
}

/// Memory whose pages the system knows, given back at a discard: the
/// kernel's.
fn kernel_space(x64: bool) -> (ApiContext, Space) {
    use crate::kernel::memory::{HEAP64_EXTRA_BASE, HEAP64_EXTRA_SIZE, HEAP_BASE, HEAP_SIZE};
    let (ctx, mut m) = space(x64, true);
    m.mapped.push((u64::from(HEAP_BASE), u64::from(HEAP_BASE + HEAP_SIZE) - 1));
    if x64 {
        ctx.shared.borrow_mut().heap.add_range(HEAP64_EXTRA_BASE, HEAP64_EXTRA_SIZE);
        m.mapped.push((u64::from(HEAP64_EXTRA_BASE), u64::from(HEAP64_EXTRA_BASE + HEAP64_EXTRA_SIZE) - 1));
    }
    m.made = Some(BTreeSet::new());
    (ctx, m)
}

impl Replay<'_> {
    /// `api(at, size)` returns the code Windows' line `name` says.
    fn code(&mut self, m: &mut dyn GuestMemory, name: &str, api_name: &str, at: u64, size: u64) {
        let result = api(self.ctx, m, api_name, &[at, size, 4]);
        assert_eq!(format!("ret {result}"), self.windows(name, "ret"), "{name}");
    }

    fn discard(&mut self, m: &mut dyn GuestMemory, name: &str, at: u64, size: u64) {
        self.code(m, name, "DiscardVirtualMemory", at, size);
    }

    fn offer(&mut self, m: &mut dyn GuestMemory, name: &str, at: u64, size: u64) {
        self.code(m, name, "OfferVirtualMemory", at, size);
    }

    fn reclaim(&mut self, m: &mut dyn GuestMemory, name: &str, at: u64, size: u64) {
        self.code(m, name, "ReclaimVirtualMemory", at, size);
    }
}

fn protect(ctx: &ApiContext, m: &mut dyn GuestMemory, at: u64, new: u64) {
    // (The old protection's DWORD in a page of its own.)
    assert_eq!(api(ctx, m, "VirtualProtect", &[at, SIZE, new, 0x7000_0000]), 1);
}

/// The probe's OFFER section.
fn offered(x64: bool, high: bool) {
    let (ctx, mut space) = space(x64, true);
    let m = &mut space;

    let p = filled(&ctx, m, high, 1);
    let mut r = replay(&ctx, p);
    // (Above 4 GiB pages keep no protection of their own, #522.)
    let query = |r: &mut Replay, m: &mut Space, name: &str, at: u64| {
        if !high {
            r.query(m, name, at);
        }
    };
    r.offer(m, "OFFER one", p, SIZE);
    r.reset(m, "OFFER one, reset", p, SIZE);
    query(&mut r, m, "OFFER one, reset", p);
    r.reclaim(m, "OFFER one, reset, reclaim", p, SIZE);
    query(&mut r, m, "OFFER one, reset, reclaim", p);
    r.pages(m, "OFFER one, reset, reclaim", 1);
    r.undo(m, "OFFER one, reset, reclaim, undo", p, SIZE);

    r.offer(m, "OFFER two", p, SIZE);
    r.undo(m, "OFFER two, undo alone", p, SIZE);
    query(&mut r, m, "OFFER two, undo alone", p);
    r.reclaim(m, "OFFER two, undo alone, reclaim", p, SIZE);
    query(&mut r, m, "OFFER two, undo alone, reclaim", p);
    r.pages(m, "OFFER two, undo alone, reclaim", 1);

    r.offer(m, "OFFER three", p, SIZE);
    r.reset(m, "OFFER three, reset", p, SIZE);
    r.undo(m, "OFFER three, undo", p, SIZE);
    query(&mut r, m, "OFFER three, undo", p);
    r.offer(m, "OFFER three, undo, offer", p, SIZE);
    r.reclaim(m, "OFFER three, undo, reclaim", p, SIZE);
    query(&mut r, m, "OFFER three, undo, reclaim", p);
    r.pages(m, "OFFER three, undo, reclaim", 1);
    r.reclaim(m, "OFFER three, reclaim again", p, SIZE);
    r.offer(m, "OFFER three, offer again", p, SIZE);
    r.reclaim(m, "OFFER three, reclaim of it", p, SIZE);
    r.pages(m, "OFFER three, reclaim of it", 1);

    r.offer(m, "OFFER four", p, SIZE);
    r.reset(m, "OFFER four, reset half", p, 2 * PAGE);
    r.undo(m, "OFFER four, undo half", p, 2 * PAGE);
    query(&mut r, m, "OFFER four, undo half", p);
    query(&mut r, m, "OFFER four, the other half", p + 2 * PAGE);
    r.reclaim(m, "OFFER four, reclaim all", p, SIZE);
    query(&mut r, m, "OFFER four, reclaim all", p);
    r.pages(m, "OFFER four, reclaim all", 1);
    r.reclaim(m, "OFFER four, reclaim the first half", p, 2 * PAGE);
    r.reclaim(m, "OFFER four, reclaim the other half", p + 2 * PAGE, 2 * PAGE);
    r.pages(m, "OFFER four, reclaimed", 1);

    r.offer(m, "OFFER five", p, SIZE);
    r.reset(m, "OFFER five, reset the last half", p + 2 * PAGE, 2 * PAGE);
    r.undo(m, "OFFER five, undo the last half", p + 2 * PAGE, 2 * PAGE);
    r.reclaim(m, "OFFER five, reclaim all", p, SIZE);
    r.pages(m, "OFFER five, reclaim all", 1);
    r.reclaim(m, "OFFER five, reclaim all again", p, SIZE);

    r.offer(m, "OFFER six", p, SIZE);
    r.reset(m, "OFFER six, reset", p, SIZE);
    r.undo(m, "OFFER six, undo", p, SIZE);
    protect(&ctx, m, p, 4);
    r.pages(m, "OFFER six, protect", 1);
    r.reclaim(m, "OFFER six, protect, reclaim", p, SIZE);
    r.pages(m, "OFFER six, protect, reclaim", 1);

    r.offer(m, "OFFER seven", p, SIZE);
    protect(&ctx, m, p, 4);
    r.pages(m, "OFFER seven, protect", 1);
    r.reclaim(m, "OFFER seven, protect, reclaim", p, SIZE);
    r.undo(m, "OFFER seven, protect, reclaim, undo", p, SIZE);
    r.pages(m, "OFFER seven, protect, reclaim", 1);

    r.offer(m, "OFFER eight", p, SIZE);
    r.undo(m, "OFFER eight, undo", p, SIZE);
    r.undo(m, "OFFER eight, undo again", p, SIZE);
    r.reclaim(m, "OFFER eight, reclaim", p, SIZE);
    r.pages(m, "OFFER eight, reclaim", 1);

    r.offer(m, "OFFER nine, the first half", p, 2 * PAGE);
    r.undo(m, "OFFER nine, undo all four", p, SIZE);
    r.reclaim(m, "OFFER nine, reclaim the first half", p, 2 * PAGE);
    r.pages(m, "OFFER nine, reclaim the first half", 1);

    r.offer(m, "OFFER ten", p, SIZE);
    r.undo(m, "OFFER ten, undo", p, SIZE);
    r.reset(m, "OFFER ten, undo, reset", p, SIZE);
    r.reclaim(m, "OFFER ten, undo, reset, reclaim", p, SIZE);
    r.pages(m, "OFFER ten, undo, reset, reclaim", 1);

    r.offer(m, "OFFER eleven", p, SIZE);
    r.discard(m, "OFFER eleven, discard", p, SIZE);
    r.reclaim(m, "OFFER eleven, reclaim", p, SIZE);
    r.pages(m, "OFFER eleven, reclaim", 1);
    // Nothing of an offered page was given back all along.
    assert!(m.discarded.is_empty());
}

#[test]
fn an_undo_of_offered_pages_makes_the_reclaim_busy_and_keeps_their_contents() {
    for (x64, high) in PROGRAMS {
        offered(x64, high);
    }
}

#[test]
fn pages_offered_and_written_after_a_protect_are_reset_no_longer() {
    for (x64, high) in PROGRAMS {
        let (ctx, mut m) = space(x64, true);
        let p = filled(&ctx, &mut m, high, 1);
        assert_eq!(api(&ctx, &mut m, "OfferVirtualMemory", &[p, SIZE, 1]), 0);
        protect(&ctx, &mut m, p, 4);
        m.write_bytes_at(p + PAGE, &[0xEE]).unwrap();
        assert_eq!(undo(&ctx, &mut m, p + PAGE, PAGE), 0);
        assert_eq!(undo(&ctx, &mut m, p, PAGE), p);
    }
}

#[test]
fn offered_memory_released_is_offered_no_longer() {
    let (ctx, mut m) = space(false, true);
    let p = filled(&ctx, &mut m, false, 1);
    assert_eq!(api(&ctx, &mut m, "OfferVirtualMemory", &[p, SIZE, 1]), 0);
    assert_eq!(api(&ctx, &mut m, "VirtualFree", &[p, 0, MEM_RELEASE]), 1);
    m.next = p as u32;
    assert_eq!(filled(&ctx, &mut m, false, 1), p, "the same address again");
    assert_eq!(api(&ctx, &mut m, "ReclaimVirtualMemory", &[p, SIZE]), 87);
    assert_eq!(api(&ctx, &mut m, "OfferVirtualMemory", &[p, SIZE, 1]), 0);
}

#[test]
fn a_write_ends_the_reset_state_of_a_page_kept() {
    for (x64, high) in PROGRAMS {
        let (ctx, mut m) = space(x64, false);
        let p = filled(&ctx, &mut m, high, 1);
        let mut r = replay(&ctx, p);
        r.reset(&mut m, "WRITE one byte the same", p, SIZE);
        // (A byte written with the value it had is not seen: here another.)
        m.write_bytes_at(p + 5, &[0xEE]).unwrap();
        r.undo(&mut m, "WRITE one byte the same, undo page 0", p, PAGE);
        r.undo(&mut m, "WRITE one byte the same, undo the others", p + PAGE, 3 * PAGE);

        fill(&mut m, p, 1);
        r.reset(&mut m, "WRITE by the kernel", p, SIZE);
        m.write_bytes_at(p + 2 * PAGE - 1, b"x").unwrap();
        r.undo(&mut m, "WRITE by the kernel, undo page 1", p + PAGE, PAGE);
        r.undo(&mut m, "WRITE by the kernel, undo page 0", p, PAGE);

        // Of a page of zeros too, and a page written to zeros.
        m.write_bytes_at(p, &[0; 2 * PAGE as usize]).unwrap();
        assert_eq!(reset(&ctx, &mut m, p, SIZE), p);
        m.write_bytes_at(p + PAGE - 1, &[1]).unwrap();
        m.write_bytes_at(p + 2 * PAGE, &[0; PAGE as usize]).unwrap();
        assert_eq!([0, 1, 2, 3].map(|i| undo(&ctx, &mut m, p + i * PAGE, PAGE)), [0, p + PAGE, 0, p + 3 * PAGE]);

        // Kept through a protection change.
        fill(&mut m, p, 1);
        r.reset(&mut m, "WRITE none, noaccess and back", p, SIZE);
        protect(&ctx, &mut m, p, 1);
        protect(&ctx, &mut m, p, 4);
        r.undo(&mut m, "WRITE none, noaccess and back, undo", p, SIZE);

        r.reset(&mut m, "WRITE reset, discard half", p, SIZE);
        r.discard(&mut m, "WRITE reset, discard half", p, 2 * PAGE);
        r.undo(&mut m, "WRITE reset, discard half, undo", p, SIZE);
        r.pages(&mut m, "WRITE reset, discard half, undo", 1);
    }
}

#[test]
fn a_page_never_written_since_its_reset_stays_unmade_through_the_undo() {
    let (ctx, mut m) = kernel_space(false);
    // Execute-read-write pages, which a reset keeps; page 0 written.
    let p = valloc(&ctx, &mut m, 0, SIZE, MEM_RESERVE | MEM_COMMIT, 0x40);
    m.write_bytes_at(p, b"code").unwrap();
    assert_eq!(reset(&ctx, &mut m, p, SIZE), p);
    assert_eq!(undo(&ctx, &mut m, p, SIZE), p);
    assert_eq!([0, 1, 2, 3].map(|i| m.page_made(p + i * PAGE)), [Some(true), Some(false), Some(false), Some(false)], "neither made a page");
    assert_eq!(m.read_bytes_at(p, 4).unwrap(), b"code");
}

/// The probe's discards: a discarded page is reset until it is read or
/// written, by the program or by the kernel for it.
#[test]
fn a_discarded_page_is_reset_until_something_touches_it() {
    for (x64, high) in PROGRAMS {
        let (ctx, mut m) = kernel_space(x64);
        let p = filled(&ctx, &mut m, high, 1);
        let mut r = replay(&ctx, p);
        r.discard(&mut m, "WRITE discard", p, SIZE);
        m.read_bytes_at(p + PAGE, 1).unwrap();
        m.write_bytes_at(p + 2 * PAGE, &[0]).unwrap();
        m.read_bytes_at(p + 3 * PAGE, 1).unwrap();
        r.undo(&mut m, "WRITE discard, undo page 0 (left alone)", p, PAGE);
        r.undo(&mut m, "WRITE discard, undo page 1 (read)", p + PAGE, PAGE);
        r.undo(&mut m, "WRITE discard, undo page 2 (a zero written)", p + 2 * PAGE, PAGE);
        r.undo(&mut m, "WRITE discard, undo page 3 (read by the kernel)", p + 3 * PAGE, PAGE);

        r.discard(&mut m, "WRITE discard, reset", p, SIZE);
        r.reset(&mut m, "WRITE discard, reset", p, SIZE);
        r.undo(&mut m, "WRITE discard, reset, undo", p, SIZE);
        r.discard(&mut m, "WRITE discard, protect", p, SIZE);
        protect(&ctx, &mut m, p, 2);
        protect(&ctx, &mut m, p, 4);
        r.undo(&mut m, "WRITE discard, protect, undo", p, SIZE);
        r.discard(&mut m, "WRITE discard, recommit", p, SIZE);
        assert_eq!(valloc(&ctx, &mut m, p, SIZE, MEM_COMMIT, READWRITE), p);
        r.undo(&mut m, "WRITE discard, recommit, undo", p, SIZE);
        r.discard(&mut m, "WRITE discard, decommit", p, SIZE);
        assert_eq!(api(&ctx, &mut m, "VirtualFree", &[p, SIZE, MEM_DECOMMIT]), 1);
        assert_eq!(valloc(&ctx, &mut m, p, SIZE, MEM_COMMIT, READWRITE), p);
        r.undo(&mut m, "WRITE discard, decommit, commit, undo", p, SIZE);
        r.discard(&mut m, "WRITE discard, offer", p, SIZE);
        r.offer(&mut m, "WRITE discard, offer", p, SIZE);
        r.reclaim(&mut m, "WRITE discard, offer, reclaim", p, SIZE);
        r.undo(&mut m, "WRITE discard, offer, reclaim, undo", p, SIZE);

        // Discarded, one page used again, reset: that page's contents go
        // with the reset, the others are as the discard left them.
        fill(&mut m, p, 1);
        assert_eq!(api(&ctx, &mut m, "DiscardVirtualMemory", &[p, SIZE]), 0);
        m.write_bytes_at(p + PAGE, b"used").unwrap();
        assert_eq!(reset(&ctx, &mut m, p, SIZE), p);
        assert_eq!([0, 1, 2, 3].map(|i| undo(&ctx, &mut m, p + i * PAGE, PAGE)), [p, 0, p + 2 * PAGE, p + 3 * PAGE]);

        if !high {
            let heap = api(&ctx, &mut m, "GetProcessHeap", &[]);
            let block = api(&ctx, &mut m, "HeapAlloc", &[heap, 0, 0x10_0000]);
            assert_ne!(block, 0);
            let hp = (block + PAGE - 1) & !(PAGE - 1);
            fill(&mut m, hp, 1);
            let mut hr = replay(&ctx, hp);
            hr.discard(&mut m, "WRITE discard of the heap's pages", hp, SIZE);
            hr.undo(&mut m, "WRITE discard of the heap's pages, undo", hp, SIZE);
            hr.pages(&mut m, "WRITE discard of the heap's pages", 1);
        }
    }
}

/// Every PROTECT line: what the protection given to a reset answers.
#[test]
fn the_protections_bits_are_checked_as_on_windows() {
    let (ctx, mut m) = space(false, false);
    let p = filled(&ctx, &mut m, false, 1);
    let mut r = replay(&ctx, p);
    let mut lines = 0;
    for name in WINDOWS_2384.lines().filter(|line| line.starts_with("PROTECT ")).filter_map(|line| line.split(": ").next()) {
        let protect = u64::from_str_radix(name.rsplit("0x").next().unwrap(), 16).unwrap();
        r.ret(&mut m, name, p, SIZE, MEM_RESET, protect);
        // (An undo checks it alike.)
        let refused = WINDOWS_2384.contains(&format!("\n{name}: ret NULL"));
        assert_eq!(undo(&ctx, &mut m, p, SIZE), if refused { 0 } else { p }, "{name}");
        lines += 1;
    }
    assert!(lines > 70, "{lines} lines");
}

#[test]
fn the_checks_are_made_in_windows_order() {
    for x64 in [false, true] {
        let (ctx, mut m) = space(x64, false);
        let p = filled(&ctx, &mut m, false, 1);
        let mut r = replay(&ctx, p);
        r.ret(&mut m, "ORDER bad protection, size 0", p, 0, MEM_RESET, 0x12345);
        r.ret(&mut m, "ORDER bad protection, null", 0, SIZE, MEM_RESET, 0x12345);
        r.ret(&mut m, "ORDER bad protection, with commit", p, SIZE, MEM_RESET | MEM_COMMIT, 0x12345);
        r.ret(&mut m, "ORDER protection 0, null", 0, SIZE, MEM_RESET, 0);
        r.ret(&mut m, "ORDER bad protection, no whole page", p + 16, 16, MEM_RESET, 0x12345);
        for name in WINDOWS_2384.lines().filter(|line| line.starts_with("LOW ")).filter_map(|line| line.split(": ").next()) {
            let words: Vec<&str> = name.split(' ').collect();
            let number = |text: &str| u64::from_str_radix(text.trim_start_matches("0x"), 16).unwrap();
            let kind = if words[1] == "undo" { MEM_RESET_UNDO } else { MEM_RESET };
            r.ret(&mut m, name, number(words[2]), number(words[4]), kind, READWRITE);
        }
        let (last, prefix) = if x64 { (u64::MAX - PAGE + 1, "") } else { (u64::from(u32::MAX) - PAGE + 1, "X86 ") };
        r.reset(&mut m, &format!("{prefix}HIGH end of the address space"), last, PAGE);
        r.reset(&mut m, &format!("{prefix}HIGH past the address space"), last, 2 * PAGE);
        r.reset(&mut m, &format!("{prefix}HIGH a size past the address space"), 0x1_0000, last);
        if x64 {
            r.reset(&mut m, "LIMIT the last page", 0x7FFF_FFFE_F000, PAGE);
            r.reset(&mut m, "LIMIT past the last page", 0x7FFF_FFFE_F000, 2 * PAGE);
            r.reset(&mut m, "LIMIT after the last page", 0x7FFF_FFFF_0000, PAGE);
        }
    }
}

/// A process with a file of four pages and the paging file.
struct Sections {
    ctx: ApiContext,
    m: Views,
    file: u64,
    _dir: crate::win32::crt::TestDir,
}

impl Sections {
    fn new(x64: bool) -> Self {
        let ctx = ApiContext::default();
        let pid = crate::win32::kobj::with(|k| k.new_pid(0, false));
        {
            let mut shared = ctx.shared.borrow_mut();
            shared.x64 = x64;
            shared.pid = pid;
        }
        let dir = crate::win32::crt::TestDir::drive(&format!("reset2384-{pid}-{x64}"));
        let mut m = Views::new(if x64 { 8 } else { 4 });
        const NAME: u32 = 0x5000_0000;
        m.write_bytes(NAME, b"C:\\reset2384.bin\0").unwrap();
        // (name, GENERIC_READ | GENERIC_WRITE, .., CREATE_ALWAYS)
        let file = api(&ctx, &mut m, "CreateFileA", &[u64::from(NAME), 0xC000_0000, 0, 0, 2, 0x80, 0]);
        assert_ne!(file as u32, u32::MAX);
        Self { ctx, m, file, _dir: dir }
    }

    /// CreateFileMapping of the file, or of the paging file.
    fn mapping(&mut self, of_file: bool) -> u64 {
        let paging = if self.m.ptr_size() == 8 { u64::MAX } else { u64::from(u32::MAX) };
        let mapping = api(&self.ctx, &mut self.m, "CreateFileMappingA", &[if of_file { self.file } else { paging }, 0, READWRITE, 0, SIZE, 0]);
        assert_ne!(mapping, 0);
        mapping
    }

    fn map(&mut self, mapping: u64, access: u64) -> u64 {
        let view = api(&self.ctx, &mut self.m, "MapViewOfFile", &[mapping, access, 0, 0, SIZE]);
        assert_ne!(view, 0);
        view
    }

    /// The probe's `view_case`.
    fn case(&mut self, name: &str, access: u64, of_file: bool) {
        let mapping = self.mapping(of_file);
        let w = self.map(mapping, FILE_MAP_WRITE);
        fill(&mut self.m, w, 3);
        let p = self.map(mapping, access);
        let (ctx, m) = (&self.ctx, &mut self.m);
        let mut r = replay(ctx, p);
        let mut other = Replay { lines: WINDOWS_2384, ..Replay::new(ctx, w) };
        let line = |text: &str| format!("VIEW {name}, {text}");
        r.reset(m, &line("reset"), p, SIZE);
        r.undo(m, &line("undo"), p, SIZE);
        r.ret(m, &line("reset protect 0"), p, SIZE, MEM_RESET, 0);
        r.reset(m, &line("reset inside a page"), p + 0x10, 0x10);
        r.reset(m, &line("reset size 0"), p, 0);
        r.ret(m, &line("reset with commit"), p, SIZE, MEM_RESET | MEM_COMMIT, READWRITE);
        r.reset(m, &line("reset past the end"), p, SIZE + PAGE);
        r.pages(m, &line("resets"), 3);
        r.discard(m, &line("discard"), p, SIZE);
        r.undo(m, &line("undo after the discard"), p, SIZE);
        r.pages(m, &line("discard"), 3);
        other.pages(m, &line("discard, the other view"), 3);
        if access == FILE_MAP_WRITE {
            fill(m, p, 3);
            r.offer(m, &line("offer"), p, SIZE);
            r.query(m, &line("offer"), p);
            r.reclaim(m, &line("reclaim"), p, SIZE);
            r.pages(m, &line("reclaim"), 3);
            r.reset(m, &line("reset, written through the other view"), p, SIZE);
            fill(m, w, 3);
            r.undo(m, &line("undo of it"), p, SIZE);
            r.reset(m, &line("reset for the other view"), p, SIZE);
            other.undo(m, &line("undo through the other view"), w, SIZE);
            // (What OTW keeps of a view of the paging file is the view's
            // own: this undo succeeds there, Windows' does not.)
            if of_file {
                r.undo(m, &line("undo after it"), p, SIZE);
            }
        }
        for view in [p, w] {
            assert_eq!(api(ctx, m, "UnmapViewOfFile", &[view]), 1);
        }
        assert_eq!(api(ctx, m, "CloseHandle", &[mapping]), 1);
    }
}

#[test]
fn views_of_the_paging_file_and_of_files_answer_as_on_windows() {
    for x64 in [false, true] {
        let mut sections = Sections::new(x64);
        sections.case("paging file", FILE_MAP_WRITE, false);
        sections.case("paging file read", FILE_MAP_READ, false);
        sections.case("paging file copy", FILE_MAP_COPY, false);
        sections.case("file", FILE_MAP_WRITE, true);
        sections.case("file read", FILE_MAP_READ, true);
        sections.case("file copy", FILE_MAP_COPY, true);
    }
}

#[test]
fn a_file_whose_path_is_not_known_is_a_file_all_the_same() {
    for x64 in [false, true] {
        let mut s = Sections::new(x64);
        let mapping = s.mapping(true);
        s.ctx.shared.borrow_mut().file_paths.clear();
        let p = s.map(mapping, FILE_MAP_WRITE);
        assert_eq!(reset(&s.ctx, &mut s.m, p, SIZE), 0);
        assert_eq!(last_error(&s.ctx, &mut s.m), 1224);
    }
}

#[test]
fn a_view_of_the_paging_file_is_reset_until_written() {
    for x64 in [false, true] {
        let mut s = Sections::new(x64);
        let mapping = s.mapping(false);
        let p = s.map(mapping, FILE_MAP_WRITE);
        let w = s.map(mapping, FILE_MAP_WRITE);
        fill(&mut s.m, p, 9);
        let (ctx, m) = (&s.ctx, &mut s.m);
        let mut r = replay(ctx, p);
        r.reset(m, "SHARED reset, written", p, SIZE);
        fill(m, p, 3);
        r.undo(m, "SHARED reset, written, undo", p, SIZE);
        r.discard(m, "SHARED discard", p, SIZE);
        m.read_bytes(p as u32, 1).unwrap();
        // (The probe writes a zero, which OTW does not see.)
        m.write_bytes(p as u32 + PAGE as u32, &[1]).unwrap();
        m.read_bytes(w as u32 + 2 * PAGE as u32, 1).unwrap();
        r.undo(m, "SHARED discard, undo page 0 (read)", p, PAGE);
        r.undo(m, "SHARED discard, undo page 1 (written)", p + PAGE, PAGE);
        r.undo(m, "SHARED discard, undo page 2 (read through the other view)", p + 2 * PAGE, PAGE);
        r.undo(m, "SHARED discard, undo page 3 (left alone)", p + 3 * PAGE, PAGE);
        // The view's own protection decides, not its pages'.
        fill(m, p, 3);
        protect(ctx, m, p, 2);
        r.reset(m, "SHARED made read-only, reset", p, SIZE);
        r.undo(m, "SHARED made read-only, undo", p, SIZE);
        protect(ctx, m, p, 1);
        r.reset(m, "SHARED made no access, reset", p, SIZE);
        // Unmapped, its pages are reset no longer: another view there.
        assert_eq!(api(ctx, m, "UnmapViewOfFile", &[p]), 1);
        let again = api(ctx, m, "MapViewOfFile", &[mapping, FILE_MAP_WRITE, 0, 0, SIZE]);
        assert_eq!(again, p, "the same address again");
        assert_eq!(undo(ctx, m, p, SIZE), 0);
        assert_eq!(last_error(ctx, m), 170);
        assert_eq!(api(ctx, m, "UnmapViewOfFile", &[p]), 1);
        // One mapped read-only is not taken, whatever its pages became.
        let read = api(ctx, m, "MapViewOfFile", &[mapping, FILE_MAP_READ, 0, 0, SIZE]);
        protect(ctx, m, read, 8);
        r.reset(m, "SHARED a read view made copy-on-write, reset", read, SIZE);
    }
}

#[test]
fn a_view_of_a_file_discarded_is_zeros_in_the_file_and_one_offered_is_whole() {
    for x64 in [false, true] {
        let mut s = Sections::new(x64);
        let mapping = s.mapping(true);
        let p = s.map(mapping, FILE_MAP_WRITE);
        let (ctx, m, file) = (&s.ctx, &mut s.m, s.file);
        let mut r = replay(ctx, p);
        fill(m, p, 3);
        assert_eq!(api(ctx, m, "FlushViewOfFile", &[p, 0]), 1);
        r.pages(m, "FILE mapped", 3);
        // The file's bytes, read at a buffer of the program's.
        const BUFFER: u64 = 0x5010_0000;
        let read = |m: &mut Views| {
            api(ctx, m, "SetFilePointer", &[file, 0, 0, 0]);
            assert_eq!(api(ctx, m, "ReadFile", &[file, BUFFER, SIZE, BUFFER - 0x10, 0]), 1);
            pages(m, BUFFER, 3)
        };
        assert_eq!(read(m), "pages same same same same");
        r.discard(m, "FILE discard", p, SIZE);
        r.pages(m, "FILE discard", 3);
        assert_eq!(api(ctx, m, "FlushViewOfFile", &[p, 0]), 1);
        assert_eq!(read(m), r.windows("FILE flush, read from the file", "pages"));
        fill(m, p, 3);
        assert_eq!(api(ctx, m, "FlushViewOfFile", &[p, 0]), 1);
        r.offer(m, "FILE offer", p, SIZE);
        r.pages(m, "FILE offer", 3);
        assert_eq!(read(m), r.windows("FILE offer, read from the file", "pages"));
    }
}
