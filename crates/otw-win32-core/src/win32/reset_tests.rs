//! VirtualAlloc's MEM_RESET and MEM_RESET_UNDO (#2340), replayed against
//! Windows' answers to `reset2340.c` (testdata/reset2340-windows.txt, the
//! same for x86 and x64) for 32- and 64-bit programs, below 4 GiB and
//! above; and what a reset gives back to the memory under it.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::collections::{BTreeMap, BTreeSet};

/// Offered pages, views, writes and the protection's bits (#2384).
#[path = "reset_more_tests.rs"]
mod more;

use crate::kernel::memory::PageAccess;
use crate::kernel::{pe::ImportName, syscall::{Args, SystemCalls}};
use crate::win32::{ApiContext, GuestMemory};

const WINDOWS: &str = include_str!("testdata/reset2340-windows.txt");
const PAGE: u64 = 0x1000;
const SIZE: u64 = 4 * PAGE;
const MEM_COMMIT: u64 = 0x1000;
const MEM_RESERVE: u64 = 0x2000;
const MEM_DECOMMIT: u64 = 0x4000;
const MEM_RELEASE: u64 = 0x8000;
const MEM_RESET: u64 = 0x8_0000;
const MEM_RESET_UNDO: u64 = 0x100_0000;
const READWRITE: u64 = 4;
/// Where a 64-bit program's blocks above 4 GiB are asked for.
const HIGH: u64 = 0x2_0000_0000;

/// A process's address space: bytes anywhere, regions mapped where asked,
/// and (with `gives`) memory that can be given back.
#[derive(Default)]
struct Space {
    bytes: BTreeMap<u64, u8>,
    x64: bool,
    next: u32,
    /// Whether `discard_at` gives memory back.
    gives: bool,
    /// What was given back by a discard, and by a decommit.
    discarded: Vec<(u64, u64)>,
    decommitted: Vec<(u64, u64)>,
    /// What `map_shared` and `commit_at` were asked for.
    committed: Vec<(u64, u64)>,
    /// Memory mapped that is no reservation (a heap, a stack).
    mapped: Vec<(u64, u64)>,
    /// How many blocks above 4 GiB were made.
    high_blocks: u64,
    /// The pages made (read or written since they were given back), where
    /// the memory knows them, as the kernel's does.
    made: Option<BTreeSet<u64>>,
}

impl Space {
    /// The pages of `[va, va + len)` are read or written.
    fn touch(&mut self, va: u64, len: usize) {
        if let Some(made) = &mut self.made {
            made.extend((va & !(PAGE - 1)..va + len as u64).step_by(PAGE as usize));
        }
    }

    fn give_back(&mut self, va: u64, len: usize) -> bool {
        if self.gives {
            if let Some(made) = &mut self.made {
                made.retain(|&page| page < va || page >= va + len as u64);
            }
            let gone: Vec<u64> = self.bytes.range(va..va + len as u64).map(|(&at, _)| at).collect();
            for at in gone {
                self.bytes.remove(&at);
            }
        }
        self.gives
    }
}

impl GuestMemory for Space {
    fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
        self.read_bytes_at(u64::from(va), len)
    }
    fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
        self.write_bytes_at(u64::from(va), bytes)
    }
    fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
        self.write_bytes(va, &value.to_le_bytes())
    }
    fn page_made(&mut self, va: u64) -> Option<bool> {
        self.made.as_ref().map(|made| made.contains(&va))
    }
    fn read_bytes_at(&mut self, va: u64, len: usize) -> Option<Vec<u8>> {
        self.touch(va, len);
        Some((0..len as u64).map(|i| self.bytes.get(&(va + i)).copied().unwrap_or(0)).collect())
    }
    fn write_bytes_at(&mut self, va: u64, bytes: &[u8]) -> Option<()> {
        self.touch(va, bytes.len());
        for (i, &b) in bytes.iter().enumerate() {
            self.bytes.insert(va + i as u64, b);
        }
        Some(())
    }
    fn ptr_size(&self) -> u32 {
        if self.x64 { 8 } else { 4 }
    }
    fn map_region(&mut self, preferred: u32, size: u32) -> Option<u32> {
        let at = self.next.max(preferred);
        self.next = at + size.div_ceil(0x1_0000) * 0x1_0000;
        Some(at)
    }
    fn map_exact(&mut self, _va: u32, _size: u32) -> bool {
        true
    }
    fn map_shared(&mut self, va: u64, size: u64, _alias: Option<u32>) -> bool {
        self.committed.push((va, size));
        true
    }
    fn unmap(&mut self, _va: u32, _size: u32) -> bool {
        true
    }
    fn set_page_access(&mut self, _va: u64, _size: u64, _access: PageAccess) -> bool {
        true
    }
    fn mapped(&mut self) -> Vec<(u64, u64)> {
        self.mapped.clone()
    }
    fn discard_at(&mut self, va: u64, len: usize) -> bool {
        if self.gives {
            self.discarded.push((va, len as u64));
        }
        self.give_back(va, len)
    }
    fn decommit_at(&mut self, va: u64, len: usize) -> bool {
        if self.gives {
            self.decommitted.push((va, len as u64));
        }
        self.give_back(va, len)
    }
    fn commit_at(&mut self, va: u64, len: u64) -> bool {
        self.committed.push((va, len));
        true
    }
}

fn space(x64: bool, gives: bool) -> (ApiContext, Space) {
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().x64 = x64;
    (ctx, Space { x64, gives, next: 0x0100_0000, ..Space::default() })
}

fn api(ctx: &ApiContext, m: &mut dyn GuestMemory, name: &str, args: &[u64]) -> u64 {
    let wide = m.ptr_size() == 8;
    let outcome = SystemCalls::call(ctx, m, "KERNEL32.dll", &ImportName::ByName(name.into()), &Args::new(args.to_vec(), wide), 0);
    let outcome = outcome.unwrap_or_else(|| panic!("{name} not handled"));
    outcome.wide.unwrap_or(u64::from(outcome.value))
}

fn valloc(ctx: &ApiContext, m: &mut dyn GuestMemory, at: u64, size: u64, kind: u64, protect: u64) -> u64 {
    api(ctx, m, "VirtualAlloc", &[at, size, kind, protect])
}

fn reset(ctx: &ApiContext, m: &mut dyn GuestMemory, at: u64, size: u64) -> u64 {
    valloc(ctx, m, at, size, MEM_RESET, READWRITE)
}

fn undo(ctx: &ApiContext, m: &mut dyn GuestMemory, at: u64, size: u64) -> u64 {
    valloc(ctx, m, at, size, MEM_RESET_UNDO, READWRITE)
}

fn last_error(ctx: &ApiContext, m: &mut dyn GuestMemory) -> u64 {
    api(ctx, m, "GetLastError", &[])
}

/// The probe's pattern in a block of four pages.
fn fill(m: &mut dyn GuestMemory, at: u64, seed: u8) {
    let bytes: Vec<u8> = (0..SIZE).map(|i| seed.wrapping_add((i / PAGE) as u8).wrapping_add(((i % PAGE) % 251) as u8)).collect();
    m.write_bytes_at(at, &bytes).unwrap();
}

/// The probe's `pages` line of a block.
fn pages(m: &mut dyn GuestMemory, at: u64, seed: u8) -> String {
    let mut line = String::from("pages");
    for index in 0..SIZE / PAGE {
        let page = m.read_bytes_at(at + index * PAGE, PAGE as usize).unwrap();
        let same = page.iter().enumerate().all(|(i, &b)| b == seed.wrapping_add(index as u8).wrapping_add((i % 251) as u8));
        line.push_str(if same { " same" } else if page.iter().all(|&b| b == 0) { " zero" } else { " other" });
    }
    line
}

/// A block of four pages committed read-write with the probe's pattern:
/// below 4 GiB, or (`high`) above.
fn filled(ctx: &ApiContext, m: &mut Space, high: bool, seed: u8) -> u64 {
    // (Each high block 4 GiB after the last.)
    m.high_blocks += u64::from(high);
    let want = if high { HIGH + (m.high_blocks << 32) } else { 0 };
    let at = valloc(ctx, m, want, SIZE, MEM_RESERVE | MEM_COMMIT, READWRITE);
    assert_ne!(at, 0, "no block: error {}", last_error(ctx, m));
    assert_eq!(at > u64::from(u32::MAX), high);
    fill(m, at, seed);
    at
}

/// The probe's lines, as this process answers, checked one by one
/// against Windows'.
struct Replay<'a> {
    ctx: &'a ApiContext,
    base: u64,
    /// Windows' output.
    lines: &'static str,
    /// How many lines of each name were checked (a name may come twice).
    seen: BTreeMap<String, usize>,
}

impl<'a> Replay<'a> {
    fn new(ctx: &'a ApiContext, base: u64) -> Self {
        Self { ctx, base, lines: WINDOWS, seen: BTreeMap::new() }
    }

    /// Windows' next line named `name` that starts with `kind`.
    fn windows(&mut self, name: &str, kind: &str) -> &'static str {
        let key = format!("{name}: {kind}");
        let nth = self.seen.entry(key.clone()).or_insert(0);
        let line = self.lines.lines().filter_map(|line| line.strip_prefix(&format!("{name}: "))).filter(|rest| rest.starts_with(kind)).nth(*nth);
        *nth += 1;
        line.unwrap_or_else(|| panic!("no line {key:?} in the Windows output"))
    }

    /// VirtualAlloc(at, size, kind, protect) answers as Windows' line
    /// `name` says.
    fn ret(&mut self, m: &mut dyn GuestMemory, name: &str, at: u64, size: u64, kind: u64, protect: u64) {
        api(self.ctx, m, "SetLastError", &[0]);
        let result = valloc(self.ctx, m, at, size, kind, protect);
        let error = last_error(self.ctx, m);
        let line = match result {
            0 => format!("ret NULL err {error}"),
            at if at == self.base => format!("ret base+0 err {error}"),
            at => format!("ret base+{:#x} err {error}", at.wrapping_sub(self.base)),
        };
        assert_eq!(line, self.windows(name, "ret"), "{name}");
    }

    fn reset(&mut self, m: &mut dyn GuestMemory, name: &str, at: u64, size: u64) {
        self.ret(m, name, at, size, MEM_RESET, READWRITE);
    }

    fn undo(&mut self, m: &mut dyn GuestMemory, name: &str, at: u64, size: u64) {
        self.ret(m, name, at, size, MEM_RESET_UNDO, READWRITE);
    }

    /// The block's contents are as Windows' line `name` says.
    fn pages(&mut self, m: &mut dyn GuestMemory, name: &str, seed: u8) {
        assert_eq!(pages(m, self.base, seed), self.windows(name, "pages"), "{name}");
    }

    /// VirtualQuery of `at` says the state and protection of Windows'
    /// line `name`.
    fn query(&mut self, m: &mut dyn GuestMemory, name: &str, at: u64) {
        let values = crate::win32::discard::values(self.ctx, m, at).unwrap();
        let windows = self.windows(name, "query");
        let field = |key: &str| windows.split(&format!("{key} ")).nth(1).and_then(|rest| rest.split(' ').next()).unwrap();
        let hex = |text: &str| u64::from_str_radix(text.trim_start_matches("0x"), 16).unwrap();
        assert_eq!((values[4], values[5]), (hex(field("state")), hex(field("protect"))), "{name}");
    }
}

/// The probe's ARGS section on a block in memory that keeps its contents
/// (Windows with memory to spare).
fn args_section(x64: bool, high: bool) {
    let (ctx, mut m) = space(x64, false);
    let p = filled(&ctx, &mut m, high, 1);
    let mut r = Replay::new(&ctx, p);
    r.reset(&mut m, "ARGS reset committed", p, SIZE);
    r.query(&mut m, "ARGS reset committed", p);
    r.pages(&mut m, "ARGS reset committed", 1);
    r.undo(&mut m, "ARGS undo committed", p, SIZE);
    r.pages(&mut m, "ARGS undo committed", 1);
    let protects = [(0, "protect 0"), (1, "protect noaccess"), (2, "protect readonly"), (4, "protect readwrite"), (0x40, "protect execute-readwrite"), (0x104, "protect readwrite guard"), (0x12345, "protect 0x12345")];
    for (protect, name) in protects {
        r.ret(&mut m, &format!("ARGS {name}"), p, SIZE, MEM_RESET, protect);
        r.query(&mut m, &format!("ARGS {name}"), p);
    }
    for (protect, name) in protects {
        assert_eq!(reset(&ctx, &mut m, p, SIZE), p);
        r.ret(&mut m, &format!("ARGS undo {name}"), p, SIZE, MEM_RESET_UNDO, protect);
    }
    r.reset(&mut m, "ARGS reset one page", p + PAGE, PAGE);
    r.reset(&mut m, "ARGS reset unaligned address", p + 0x800, PAGE);
    r.reset(&mut m, "ARGS reset inside a page", p + 0x10, 0x10);
    r.reset(&mut m, "ARGS reset unaligned size", p, 100);
    r.reset(&mut m, "ARGS reset a page and a half", p + PAGE, PAGE + 0x800);
    r.reset(&mut m, "ARGS reset size 0", p, 0);
    r.reset(&mut m, "ARGS reset null", 0, SIZE);
    if !high {
        // (Above 4 GiB a reservation is 4 GiB at the least: its end is
        // not the block's.)
        r.reset(&mut m, "ARGS reset past the block", p, SIZE + PAGE);
        r.reset(&mut m, "ARGS reset past the allocation", p, 0x10000 + PAGE);
        r.undo(&mut m, "ARGS undo past the allocation", p, 0x10000 + PAGE);
    }
    r.undo(&mut m, "ARGS undo size 0", p, 0);
    r.undo(&mut m, "ARGS undo null", 0, SIZE);
    r.undo(&mut m, "ARGS undo unaligned address", p + 0x800, PAGE);
    r.ret(&mut m, "ARGS reset with commit", p, SIZE, MEM_RESET | MEM_COMMIT, READWRITE);
    r.ret(&mut m, "ARGS reset with reserve", p, SIZE, MEM_RESET | MEM_RESERVE, READWRITE);
    r.ret(&mut m, "ARGS reset with undo", p, SIZE, MEM_RESET | MEM_RESET_UNDO, READWRITE);
    r.ret(&mut m, "ARGS reset with top down", p, SIZE, MEM_RESET | 0x10_0000, READWRITE);
    r.ret(&mut m, "ARGS reset with write watch", p, SIZE, MEM_RESET | 0x20_0000, READWRITE);
    r.ret(&mut m, "ARGS reset with large pages", p, SIZE, MEM_RESET | 0x2000_0000, READWRITE);
    r.ret(&mut m, "ARGS undo with commit", p, SIZE, MEM_RESET_UNDO | MEM_COMMIT, READWRITE);
    r.ret(&mut m, "ARGS undo with reserve", p, SIZE, MEM_RESET_UNDO | MEM_RESERVE, READWRITE);
    r.ret(&mut m, "ARGS undo with top down", p, SIZE, MEM_RESET_UNDO | 0x10_0000, READWRITE);
    r.pages(&mut m, "ARGS after all", 1);
    r.query(&mut m, "ARGS after all", p);
}

#[test]
fn the_arguments_are_taken_as_on_windows_by_a_32_bit_program() {
    args_section(false, false);
}

#[test]
fn the_arguments_are_taken_as_on_windows_by_a_64_bit_program() {
    args_section(true, false);
}

#[test]
fn the_arguments_are_taken_as_on_windows_above_4_gib() {
    args_section(true, true);
}

/// Pages of other protections are reset and undone, and keep theirs.
fn protections(x64: bool) {
    let (ctx, mut m) = space(x64, false);
    let p = filled(&ctx, &mut m, false, 1);
    let old = p + 0x8000;
    let mut r = Replay::new(&ctx, p);
    let protect = |m: &mut Space, at: u64, size: u64, new: u64| assert_eq!(api(&ctx, m, "VirtualProtect", &[at, size, new, old]), 1);
    protect(&mut m, p, SIZE, 2);
    r.reset(&mut m, "ARGS reset readonly pages", p, SIZE);
    r.undo(&mut m, "ARGS undo readonly pages", p, SIZE);
    r.query(&mut m, "ARGS readonly pages", p);
    protect(&mut m, p, SIZE, 1);
    r.reset(&mut m, "ARGS reset noaccess pages", p, SIZE);
    r.undo(&mut m, "ARGS undo noaccess pages", p, SIZE);
    protect(&mut m, p, SIZE, 0x40);
    r.reset(&mut m, "ARGS reset execute-readwrite pages", p, SIZE);
    r.undo(&mut m, "ARGS undo execute-readwrite pages", p, SIZE);
    protect(&mut m, p, SIZE, 0x104);
    r.reset(&mut m, "ARGS reset guard pages", p, SIZE);
    r.query(&mut m, "ARGS guard pages after reset", p);
    r.undo(&mut m, "ARGS undo guard pages", p, SIZE);
    protect(&mut m, p, SIZE, 4);
    protect(&mut m, p + PAGE, PAGE, 2);
    r.reset(&mut m, "ARGS reset pages of two protections", p, SIZE);
    r.undo(&mut m, "ARGS undo pages of two protections", p, SIZE);
    r.pages(&mut m, "ARGS after all", 1);
}

#[test]
fn pages_of_any_protection_are_reset_and_keep_it() {
    protections(false);
    protections(true);
}

/// The probe's KIND section, where OTW has the kind of memory.
fn kinds(x64: bool, high: bool) {
    let (ctx, mut m) = space(x64, false);
    let p = valloc(&ctx, &mut m, if high { HIGH } else { 0 }, SIZE, MEM_RESERVE, READWRITE);
    assert_ne!(p, 0);
    let mut r = Replay::new(&ctx, p);
    r.reset(&mut m, "KIND reset reserved", p, SIZE);
    r.undo(&mut m, "KIND undo reserved", p, SIZE);
    assert_eq!(valloc(&ctx, &mut m, p, PAGE, MEM_COMMIT, READWRITE), p);
    r.reset(&mut m, "KIND reset committed then reserved", p, 2 * PAGE);
    r.undo(&mut m, "KIND undo committed then reserved", p, 2 * PAGE);
    r.reset(&mut m, "KIND reset the committed page of them", p, PAGE);
    // (A reset commits nothing.)
    r.query(&mut m, "KIND reserved after reset", p + PAGE);
    assert_eq!(api(&ctx, &mut m, "VirtualFree", &[p, PAGE, MEM_DECOMMIT]), 1);
    r.reset(&mut m, "KIND reset decommitted", p, PAGE);
    r.undo(&mut m, "KIND undo decommitted", p, PAGE);
    r.query(&mut m, "KIND decommitted after reset", p);
    assert_eq!(api(&ctx, &mut m, "VirtualFree", &[p, 0, MEM_RELEASE]), 1);
    r.reset(&mut m, "KIND reset freed", p, SIZE);
    r.undo(&mut m, "KIND undo freed", p, SIZE);
}

#[test]
fn reserved_decommitted_and_freed_memory_answer_as_on_windows() {
    kinds(false, false);
    kinds(true, false);
    kinds(true, true);
}

#[test]
fn a_range_across_two_allocations_is_refused() {
    for x64 in [false, true] {
        let (ctx, mut m) = space(x64, false);
        let p = valloc(&ctx, &mut m, 0, 0x10000, MEM_RESERVE | MEM_COMMIT, READWRITE);
        let q = valloc(&ctx, &mut m, 0, 0x10000, MEM_RESERVE | MEM_COMMIT, READWRITE);
        assert_eq!(q, p + 0x10000, "side by side");
        let mut r = Replay::new(&ctx, p);
        r.reset(&mut m, "KIND reset across two allocations", q - PAGE, 2 * PAGE);
        r.undo(&mut m, "KIND undo across two allocations", q - PAGE, 2 * PAGE);
        // Each alone is taken.
        assert_eq!(reset(&ctx, &mut m, q - PAGE, PAGE), q - PAGE);
        assert_eq!(reset(&ctx, &mut m, q, PAGE), q);
    }
}

#[test]
fn memory_that_is_no_reservation_is_reset_and_keeps_its_contents() {
    // The heap's pages: "KIND reset the heap's pages: ret the address".
    for x64 in [false, true] {
        let (ctx, mut m) = space(x64, true);
        const HEAP: u64 = 0x3000_0000;
        m.mapped.push((HEAP, HEAP + 0x10_0000 - 1));
        fill(&mut m, HEAP + PAGE, 1);
        assert_eq!(reset(&ctx, &mut m, HEAP + PAGE, SIZE), HEAP + PAGE);
        // Not given back, though this memory could be.
        assert!(m.discarded.is_empty());
        assert_eq!(pages(&mut m, HEAP + PAGE, 1), "pages same same same same");
        assert_eq!(undo(&ctx, &mut m, HEAP + PAGE, SIZE), HEAP + PAGE);
        // Outside it: free memory.
        assert_eq!(reset(&ctx, &mut m, HEAP - PAGE, PAGE), 0);
        assert_eq!(last_error(&ctx, &mut m), 487);
    }
}

/// The probe's DATA and PART sections in memory that keeps its contents:
/// what an undo answers.
fn undo_section(x64: bool, high: bool) {
    let (ctx, mut m) = space(x64, false);
    let block = |m: &mut Space| filled(&ctx, m, high, 1);

    let p = block(&mut m);
    let mut r = Replay::new(&ctx, p);
    r.undo(&mut m, "DATA undo never reset", p, SIZE);
    r.pages(&mut m, "DATA undo never reset", 1);

    let p = block(&mut m);
    let mut r = Replay::new(&ctx, p);
    r.reset(&mut m, "DATA reset then undo", p, SIZE);
    r.undo(&mut m, "DATA reset then undo", p, SIZE);
    r.undo(&mut m, "DATA a second undo", p, SIZE);
    r.pages(&mut m, "DATA reset then undo", 1);

    let p = block(&mut m);
    let mut r = Replay::new(&ctx, p);
    r.reset(&mut m, "DATA reset twice (1)", p, SIZE);
    r.reset(&mut m, "DATA reset twice (2)", p, SIZE);
    r.undo(&mut m, "DATA undo after two resets", p, SIZE);
    r.undo(&mut m, "DATA undo again after two resets", p, SIZE);

    // Parts.
    let p = block(&mut m);
    let mut r = Replay::new(&ctx, p);
    r.reset(&mut m, "DATA reset the middle pages", p + PAGE, 2 * PAGE);
    r.undo(&mut m, "DATA undo all four", p, SIZE);
    r.reset(&mut m, "DATA reset the middle pages again", p + PAGE, 2 * PAGE);
    r.undo(&mut m, "DATA undo the first page (not reset)", p, PAGE);
    r.undo(&mut m, "DATA undo one of the middle pages", p + PAGE, PAGE);
    r.undo(&mut m, "DATA undo the other middle page", p + 2 * PAGE, PAGE);
    r.reset(&mut m, "DATA reset the middle pages a third time", p + PAGE, 2 * PAGE);
    r.pages(&mut m, "DATA middle pages reset, trim", 1);
    r.undo(&mut m, "DATA undo the first page after the trim", p, PAGE);
    r.undo(&mut m, "DATA undo all four after the trim", p, SIZE);
    r.reset(&mut m, "DATA reset from the middle of page 1 for a page", p + PAGE + 0x800, PAGE);
    r.reset(&mut m, "DATA reset 16 bytes in page 1", p + PAGE + 0x10, 0x10);

    // An undo that fails takes the whole range out of the reset state.
    let p = block(&mut m);
    let mut r = Replay::new(&ctx, p);
    r.reset(&mut m, "PART reset the middle pages", p + PAGE, 2 * PAGE);
    r.undo(&mut m, "PART undo all four (the first not reset)", p, SIZE);
    r.undo(&mut m, "PART undo the middle pages after it", p + PAGE, 2 * PAGE);
    r.reset(&mut m, "PART reset the first two pages", p, 2 * PAGE);
    r.undo(&mut m, "PART undo all four (the last two not reset)", p, SIZE);
    r.undo(&mut m, "PART undo the first two after it", p, 2 * PAGE);
    r.pages(&mut m, "PART after them", 1);
    r.reset(&mut m, "PART reset then query", p, SIZE);
    r.query(&mut m, "PART reset then query", p);
    r.undo(&mut m, "PART undo of half", p, 2 * PAGE);
    r.query(&mut m, "PART after the undo of half", p);

    // A reset and the other calls.
    let p = block(&mut m);
    let mut r = Replay::new(&ctx, p);
    if !high {
        // (Above 4 GiB pages keep no protection of their own, #522.)
        r.reset(&mut m, "DATA reset, protect", p, SIZE);
        assert_eq!(api(&ctx, &mut m, "VirtualProtect", &[p, SIZE, 2, p + 0x8000]), 1);
        assert_eq!(api(&ctx, &mut m, "VirtualProtect", &[p, SIZE, 4, p + 0x8000]), 1);
        r.undo(&mut m, "DATA undo after reset, protect", p, SIZE);
    }
    r.reset(&mut m, "DATA reset, recommit", p, SIZE);
    r.ret(&mut m, "DATA recommit of reset pages", p, SIZE, MEM_COMMIT, READWRITE);
    r.undo(&mut m, "DATA undo after reset, recommit", p, SIZE);
    r.pages(&mut m, "DATA after reset, recommit, undo", 1);
    r.reset(&mut m, "DATA reset, decommit, commit", p, SIZE);
    assert_eq!(api(&ctx, &mut m, "VirtualFree", &[p, SIZE, MEM_DECOMMIT]), 1);
    assert_eq!(valloc(&ctx, &mut m, p, SIZE, MEM_COMMIT, READWRITE), p);
    r.undo(&mut m, "DATA undo after reset, decommit, commit", p, SIZE);
    r.pages(&mut m, "DATA after reset, decommit, commit", 1);

    // Offered pages are reset no longer.
    fill(&mut m, p, 1);
    r.reset(&mut m, "DATA reset, offer", p, SIZE);
    assert_eq!(api(&ctx, &mut m, "OfferVirtualMemory", &[p, SIZE, 4]), 0);
    assert_eq!(api(&ctx, &mut m, "ReclaimVirtualMemory", &[p, SIZE]), 0);
    r.pages(&mut m, "DATA after reset, offer, reclaim", 1);
    r.undo(&mut m, "DATA undo after reset, offer, reclaim", p, SIZE);
    // And offered pages are reset and undone.
    assert_eq!(api(&ctx, &mut m, "OfferVirtualMemory", &[p, SIZE, 4]), 0);
    r.reset(&mut m, "DATA reset of offered pages", p, SIZE);
    r.undo(&mut m, "DATA undo of offered pages", p, SIZE);
    assert_eq!(api(&ctx, &mut m, "ReclaimVirtualMemory", &[p, SIZE]), 170, "DATA reclaim after them: ret 170");
    assert_eq!(api(&ctx, &mut m, "ReclaimVirtualMemory", &[p, SIZE]), 87, "DATA reclaim of pages not offered: ret 87");
    r.reset(&mut m, "DATA reset before a reclaim", p, SIZE);
    assert_eq!(api(&ctx, &mut m, "ReclaimVirtualMemory", &[p, SIZE]), 87, "DATA reclaim of reset pages: ret 87");
}

#[test]
fn an_undo_answers_as_on_windows_for_a_32_bit_program() {
    undo_section(false, false);
}

#[test]
fn an_undo_answers_as_on_windows_for_a_64_bit_program() {
    undo_section(true, false);
}

#[test]
fn an_undo_answers_as_on_windows_above_4_gib() {
    undo_section(true, true);
}

/// Windows' PRESSURE line `name`.
fn pressure(name: &str) -> &'static str {
    WINDOWS.lines().find_map(|line| line.strip_prefix(&format!("PRESSURE {name}: "))).unwrap()
}

/// Memory that can be given back: a reset gives the pages back, they
/// read as zeros and an undo says so, as Windows once it took them.
fn given_back(x64: bool, high: bool) {
    let (ctx, mut m) = space(x64, true);
    let p = filled(&ctx, &mut m, high, 1);
    let plain = filled(&ctx, &mut m, high, 1);
    assert_eq!(pressure("reset"), "ret the address");
    assert_eq!(reset(&ctx, &mut m, p, SIZE), p);
    // The whole pages, as a discard: nothing is decommitted (the pages
    // stay charged, #2341).
    assert_eq!(m.discarded, [(p, SIZE)]);
    assert!(m.decommitted.is_empty());
    // "undo: ret NULL err 170", "reset block: contents zero", "block not
    // reset: contents same", "undo again: ret NULL err 170".
    let line = |m: &mut Space| match undo(&ctx, m, p, SIZE) {
        0 => format!("ret NULL err {}", last_error(&ctx, m)),
        _ => String::from("ret the address"),
    };
    assert_eq!(line(&mut m), pressure("undo"));
    assert_eq!(pressure("reset block"), "contents zero");
    assert_eq!(pages(&mut m, p, 1), "pages zero zero zero zero");
    assert_eq!(pressure("block not reset"), "contents same");
    assert_eq!(pages(&mut m, plain, 1), "pages same same same same");
    assert_eq!(line(&mut m), pressure("undo again"));
    // The pages are still committed and read-write, and can be used.
    let values = crate::win32::discard::values(&ctx, &mut m, p).unwrap();
    assert_eq!((values[4], values[5]), (MEM_COMMIT, READWRITE));
    fill(&mut m, p, 7);
    assert_eq!(pages(&mut m, p, 7), "pages same same same same");
    // Reset again: given back again.
    assert_eq!(reset(&ctx, &mut m, p + PAGE, PAGE), p + PAGE);
    assert_eq!(m.discarded, [(p, SIZE), (p + PAGE, PAGE)]);
}

#[test]
fn a_reset_gives_the_pages_back_and_an_undo_says_they_are_gone() {
    given_back(false, false);
    given_back(true, false);
    given_back(true, true);
}

#[test]
fn only_the_whole_pages_inside_the_range_are_given_back() {
    for (x64, high) in [(false, false), (true, false), (true, true)] {
        let (ctx, mut m) = space(x64, true);
        let p = filled(&ctx, &mut m, high, 1);
        // "ARGS reset a page and a half: ret base+0x1000": page 1 alone.
        assert_eq!(reset(&ctx, &mut m, p + PAGE, PAGE + 0x800), p + PAGE);
        // From the middle of page 1 to the middle of page 3: page 2.
        assert_eq!(reset(&ctx, &mut m, p + PAGE + 0x800, 2 * PAGE), p + 2 * PAGE);
        assert_eq!(m.discarded, [(p + PAGE, PAGE), (p + 2 * PAGE, PAGE)]);
        // No whole page: nothing given back.
        assert_eq!(reset(&ctx, &mut m, p + 0x800, PAGE), 0);
        assert_eq!(last_error(&ctx, &mut m), 487);
        assert_eq!(m.discarded.len(), 2);
        assert_eq!(pages(&mut m, p, 1), "pages same zero zero same");
    }
}

#[test]
fn only_committed_read_write_pages_of_a_reservation_are_given_back() {
    for x64 in [false, true] {
        let (ctx, mut m) = space(x64, true);
        // Eight pages reserved: 0 and 1 read-write, 2 read-only, 3 a
        // guard page, 4 offered, 5 read-write, 6 and 7 reserved only.
        let p = valloc(&ctx, &mut m, 0, 8 * PAGE, MEM_RESERVE, READWRITE);
        assert_eq!(valloc(&ctx, &mut m, p, 6 * PAGE, MEM_COMMIT, READWRITE), p);
        let old = p + 0x10000;
        assert_eq!(api(&ctx, &mut m, "VirtualProtect", &[p + 2 * PAGE, PAGE, 2, old]), 1);
        assert_eq!(api(&ctx, &mut m, "VirtualProtect", &[p + 3 * PAGE, PAGE, 0x104, old]), 1);
        assert_eq!(api(&ctx, &mut m, "OfferVirtualMemory", &[p + 4 * PAGE, PAGE, 1]), 0);
        m.discarded.clear();
        assert_eq!(reset(&ctx, &mut m, p, 8 * PAGE), p);
        assert_eq!(m.discarded, [(p, 2 * PAGE), (p + 5 * PAGE, PAGE)]);
        // The pages kept are reset for an undo; those given back are not.
        assert_eq!(undo(&ctx, &mut m, p + 2 * PAGE, 3 * PAGE), p + 2 * PAGE);
        assert_eq!(undo(&ctx, &mut m, p, PAGE), 0);
        assert_eq!(last_error(&ctx, &mut m), 170);
        assert_eq!(undo(&ctx, &mut m, p + 5 * PAGE, PAGE), 0);
        assert_eq!(last_error(&ctx, &mut m), 170);
    }
}

#[test]
fn a_reset_above_4_gib_commits_nothing_and_gives_back_the_committed_pieces() {
    let (ctx, mut m) = space(true, true);
    let p = valloc(&ctx, &mut m, HIGH, 0x10_0000, MEM_RESERVE, READWRITE);
    assert_eq!(p, HIGH);
    assert_eq!(valloc(&ctx, &mut m, p + 0x1_0000, 0x2_0000, MEM_COMMIT, READWRITE), p + 0x1_0000);
    assert_eq!(valloc(&ctx, &mut m, p + 0x8_0000, 0x1_0000, MEM_COMMIT, READWRITE), p + 0x8_0000);
    assert_eq!(api(&ctx, &mut m, "VirtualFree", &[p + 0x2_0000, 0x1_0000, MEM_DECOMMIT]), 1);
    let committed = m.committed.clone();
    m.discarded.clear();
    // The whole megabyte: only what is committed goes.
    assert_eq!(reset(&ctx, &mut m, p, 0x10_0000), p);
    assert_eq!(m.discarded, [(p + 0x1_0000, 0x1_0000), (p + 0x8_0000, 0x1_0000)]);
    // (It committed the range before.)
    assert_eq!(m.committed, committed, "a reset commits nothing");
    let state = |m: &mut Space, at: u64| crate::win32::discard::values(&ctx, m, at).unwrap()[4];
    assert_eq!(state(&mut m, p), MEM_RESERVE);
    assert_eq!(state(&mut m, p + 0x1_0000), MEM_COMMIT);
    assert_eq!(state(&mut m, p + 0x2_0000), MEM_RESERVE);
    // In no reservation: ERROR_INVALID_ADDRESS, and past the reservation.
    assert_eq!(reset(&ctx, &mut m, HIGH - 0x10_0000, PAGE), 0);
    assert_eq!(last_error(&ctx, &mut m), 487);
}

#[test]
fn a_discard_leaves_the_pages_reset_and_stays_a_discard() {
    for (x64, high) in [(false, false), (true, false), (true, true)] {
        let (ctx, mut m) = space(x64, true);
        let p = filled(&ctx, &mut m, high, 1);
        let mut r = Replay::new(&ctx, p);
        assert_eq!(api(&ctx, &mut m, "DiscardVirtualMemory", &[p, SIZE]), 0);
        assert_eq!(m.discarded, [(p, SIZE)]);
        assert!(m.decommitted.is_empty(), "a discard keeps the commit charge");
        r.undo(&mut m, "PART undo after a discard", p, SIZE);
        r.undo(&mut m, "PART undo again after a discard", p, SIZE);
        r.pages(&mut m, "DATA after a discard and the undo", 1);
        // A decommit is one.
        assert_eq!(api(&ctx, &mut m, "VirtualFree", &[p, SIZE, MEM_DECOMMIT]), 1);
        assert_eq!(m.decommitted, [(p, SIZE)]);
    }
}

#[test]
fn memory_released_is_reset_no_longer() {
    let (ctx, mut m) = space(false, false);
    let p = filled(&ctx, &mut m, false, 1);
    assert_eq!(reset(&ctx, &mut m, p, SIZE), p);
    assert_eq!(api(&ctx, &mut m, "VirtualFree", &[p, 0, MEM_RELEASE]), 1);
    m.next = p as u32;
    let again = filled(&ctx, &mut m, false, 1);
    assert_eq!(again, p, "the same address again");
    assert_eq!(undo(&ctx, &mut m, p, SIZE), 0);
    assert_eq!(last_error(&ctx, &mut m), 170);
}
