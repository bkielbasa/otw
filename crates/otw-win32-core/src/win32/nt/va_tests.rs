//! A 64-bit process's address space as V8 reserves in it (#1995), against
//! what Windows answered (`testdata/va1995-windows-x64.txt`, from
//! scripts/windows-oracle/va1995.c): an address asked for above 4 GiB,
//! what is refused in and around a reservation there, VirtualQuery of free
//! and out-of-range addresses, and a reservation at no address when the
//! low 4 GiB has no room for it.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::collections::BTreeMap;

use crate::kernel::{pe::ImportName, syscall::{Args, SystemCalls}};
use crate::win32::{ApiContext, GuestMemory};

const WINDOWS: &str = include_str!("../testdata/va1995-windows-x64.txt");

const MEM_COMMIT: u64 = 0x1000;
const MEM_RESERVE: u64 = 0x2000;
const MEM_DECOMMIT: u64 = 0x4000;
const MEM_RELEASE: u64 = 0x8000;
const GIB: u64 = 0x4000_0000;
/// The free 47-bit address the probe's fixed 8 GiB went to (V8's cage
/// base from the trace in #1995).
pub(super) const CAGE: u64 = 0x3E61_3490_0000;

/// An address space: the low 4 GiB's mappings (start to end), those above
/// it (`map_shared`), and the bytes written.
pub(crate) struct Space {
    low: BTreeMap<u32, u32>,
    high: BTreeMap<u64, u64>,
    bytes: BTreeMap<u64, u8>,
    /// The low space's end for new mappings: below it, room as asked.
    low_end: u64,
    /// Low ranges that are high memory too (`map_shared`'s alias): start
    /// to (length, the high address).
    aliases: BTreeMap<u32, (u64, u64)>,
}

impl Space {
    fn new() -> Self {
        Space { low: BTreeMap::new(), high: BTreeMap::new(), bytes: BTreeMap::new(), low_end: 0xC000_0000, aliases: BTreeMap::new() }
    }
    /// Where the bytes at `va` are kept: a mirrored low address's at the
    /// high one.
    fn mirrored(&self, va: u64) -> u64 {
        let Ok(low) = u32::try_from(va) else { return va };
        match self.aliases.range(..=low).next_back() {
            Some((&start, &(length, high))) if u64::from(low - start) < length => high + u64::from(low - start),
            _ => va,
        }
    }
    fn free(&self, start: u32, size: u32) -> bool {
        let end = start as u64 + size as u64;
        start >= 0x1_0000 && end <= self.low_end && self.low.iter().all(|(&s, &e)| end <= s as u64 || start >= e)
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
    fn read_bytes_at(&mut self, va: u64, len: usize) -> Option<Vec<u8>> {
        Some((0..len as u64).map(|i| self.bytes.get(&self.mirrored(va + i)).copied().unwrap_or(0)).collect())
    }
    fn write_bytes_at(&mut self, va: u64, bytes: &[u8]) -> Option<()> {
        for (i, &b) in bytes.iter().enumerate() {
            let at = self.mirrored(va + i as u64);
            self.bytes.insert(at, b);
        }
        Some(())
    }
    fn ptr_size(&self) -> u32 {
        8
    }
    fn map_region(&mut self, preferred: u32, size: u32) -> Option<u32> {
        let mut at = preferred;
        while !self.free(at, size) {
            at = at.checked_add(0x1000)?;
        }
        self.low.insert(at, at + size);
        Some(at)
    }
    fn map_exact(&mut self, va: u32, size: u32) -> bool {
        if !self.free(va, size) {
            return false;
        }
        self.low.insert(va, va + size);
        true
    }
    fn unmap(&mut self, va: u32, _size: u32) -> bool {
        self.low.remove(&va).is_some()
    }
    fn map_shared(&mut self, va: u64, size: u64, alias: Option<u32>) -> bool {
        self.high.insert(va, va + size);
        if let Some(low) = alias {
            self.aliases.insert(low, (size, va));
        }
        true
    }
    fn unmap_shared(&mut self, va: u64) -> bool {
        if let Some((&low, _)) = self.aliases.iter().find(|(_, &(_, high))| high == va) {
            self.aliases.remove(&low);
            self.low.remove(&low);
        }
        // (Mapped again, it is new memory.)
        let Some(end) = self.high.remove(&va) else { return false };
        self.bytes.retain(|&at, _| at < va || at >= end);
        true
    }
    fn mapped(&mut self) -> Vec<(u64, u64)> {
        let low = self.low.iter().map(|(&s, &e)| (u64::from(s), u64::from(e) - 1));
        low.chain(self.high.iter().map(|(&s, &e)| (s, e - 1))).collect()
    }
}

pub(crate) fn x64() -> (ApiContext, Space) {
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().x64 = true;
    (ctx, Space::new())
}

pub(super) fn call(ctx: &ApiContext, m: &mut Space, name: &str, args: &[u64]) -> u64 {
    let outcome = SystemCalls::call(ctx, m, "KERNEL32.dll", &ImportName::ByName(name.into()), &Args::new(args.to_vec(), true), 0);
    let outcome = outcome.unwrap_or_else(|| panic!("{name} not handled"));
    outcome.wide.unwrap_or(u64::from(outcome.value))
}

fn error(ctx: &ApiContext) -> u32 {
    ctx.shared.borrow().last_error
}

/// What Windows printed after `key: `.
fn windows(key: &str) -> &'static str {
    let prefix = format!("{key}: ");
    WINDOWS.lines().find_map(|line| line.strip_prefix(prefix.as_str())).unwrap_or_else(|| panic!("no line {key:?}"))
}

/// VirtualQuery at `at`, printed as the probe prints it (the size as `*`
/// where Windows' depends on where it put things).
fn query(ctx: &ApiContext, m: &mut Space, key: &str, at: u64) -> String {
    const OUT: u64 = 0x7000;
    let n = call(ctx, m, "VirtualQuery", &[at, OUT, 48]);
    if n == 0 {
        return format!("0 error={}", error(ctx));
    }
    let b = m.read_bytes_at(OUT, 48).unwrap();
    let wide = |o: usize| u64::from_le_bytes(b[o..o + 8].try_into().unwrap());
    let word = |o: usize| u32::from_le_bytes(b[o..o + 4].try_into().unwrap());
    let size = if windows(&format!("query {key}")).contains("size=* ") { "*".to_string() } else { format!("{:x}", wide(24)) };
    format!(
        "n={n} base-at={} allocbase={} allocprot={:x} size={size} state={:x} prot={:x} type={:x}",
        wide(0) as i64 - at as i64,
        if wide(8) == 0 { "null" } else { "set" },
        word(16),
        word(32),
        word(36),
        word(40)
    )
}

fn check_query(ctx: &ApiContext, m: &mut Space, key: &str, at: u64) {
    assert_eq!(query(ctx, m, key, at), windows(&format!("query {key}")).trim_end(), "query {key}");
}

/// `null=1 error=N` for a call that fails.
fn refused(ctx: &ApiContext, got: u64) -> String {
    format!("null={} error={}", u8::from(got == 0), if got == 0 { error(ctx) } else { 0 })
}

fn freed(ctx: &ApiContext, ok: u64) -> String {
    format!("{} error={}", ok, if ok == 0 { error(ctx) } else { 0 })
}

#[test]
fn a_fixed_8_gib_reservation_above_4_gib_answers_as_on_windows() {
    let (ctx, mut m) = x64();
    let base = call(&ctx, &mut m, "VirtualAlloc", &[CAGE, 8 * GIB, MEM_RESERVE, 1]);
    assert_eq!(format!("same={} error=0", u8::from(base == CAGE)), windows("fixed 8g"));
    check_query(&ctx, &mut m, "inside fixed 8g", CAGE + 0x12_3456);
    check_query(&ctx, &mut m, "at fixed 8g end", CAGE + 8 * GIB);
    let taken = call(&ctx, &mut m, "VirtualAlloc", &[CAGE + 0x1_0000, 0x1_0000, MEM_RESERVE, 1]);
    assert_eq!(refused(&ctx, taken), windows("taken"));
    let over = call(&ctx, &mut m, "VirtualAlloc", &[CAGE + 8 * GIB - 0x1_0000, 0x2_0000, MEM_RESERVE, 1]);
    assert_eq!(refused(&ctx, over), windows("overlapping the end"));
    let commit = call(&ctx, &mut m, "VirtualAlloc", &[CAGE + 0x1_0000, 0x1_0000, MEM_COMMIT, 4]);
    assert_eq!(format!("same={} error=0", u8::from(commit == CAGE + 0x1_0000)), windows("commit inside"));
    check_query(&ctx, &mut m, "committed page", CAGE + 0x1_0000);
    check_query(&ctx, &mut m, "after committed page", CAGE + 0x2_0000);
    let again = call(&ctx, &mut m, "VirtualAlloc", &[CAGE + 0x1_0000, 0x1_0000, MEM_RESERVE, 1]);
    assert_eq!(refused(&ctx, again), windows("reserve over committed"));
    for (key, args) in [
        ("release with size", [CAGE, 0x1_0000, MEM_RELEASE]),
        ("release not at base", [CAGE + 0x1_0000, 0, MEM_RELEASE]),
        ("decommit reserved-only", [CAGE + 0x10_0000, 0x1_0000, MEM_DECOMMIT]),
        ("release", [CAGE, 0, MEM_RELEASE]),
        ("release again", [CAGE, 0, MEM_RELEASE]),
    ] {
        let ok = call(&ctx, &mut m, "VirtualFree", &args);
        assert_eq!(freed(&ctx, ok), windows(&format!("free {key}")), "{key}");
    }
    check_query(&ctx, &mut m, "released fixed 8g", CAGE + 0x12_3456);
}

#[test]
fn pages_decommitted_and_committed_again_read_as_zeros() {
    // Windows: "recommit: same=1 first=00 last=00 before=ab after=ab"
    // (CoreCLR's GC and PartitionAlloc count on it: ILSpy's GC heap and
    // VS Code's allocator above 4 GiB, #1995).
    let (ctx, mut m) = x64();
    assert_eq!(call(&ctx, &mut m, "VirtualAlloc", &[CAGE, 8 * GIB, MEM_RESERVE, 1]), CAGE);
    assert_eq!(call(&ctx, &mut m, "VirtualAlloc", &[CAGE + 0x1_0000, 0x1_0000, MEM_COMMIT, 4]), CAGE + 0x1_0000);
    m.write_bytes_at(CAGE + 0x1_0000, &[0xAB; 0x1_0000]).unwrap();
    assert_eq!(freed(&ctx, call(&ctx, &mut m, "VirtualFree", &[CAGE + 0x1_8000, 0x2000, MEM_DECOMMIT])), windows("free decommit written"));
    let again = call(&ctx, &mut m, "VirtualAlloc", &[CAGE + 0x1_8000, 0x2000, MEM_COMMIT, 4]);
    let byte = |m: &mut Space, at: u64| m.read_bytes_at(at, 1).unwrap()[0];
    let line = format!(
        "same={} first={:02x} last={:02x} before={:02x} after={:02x}",
        u8::from(again == CAGE + 0x1_8000),
        byte(&mut m, CAGE + 0x1_8000),
        byte(&mut m, CAGE + 0x1_9FFF),
        byte(&mut m, CAGE + 0x1_7FFF),
        byte(&mut m, CAGE + 0x1_A000)
    );
    assert_eq!(line, windows("recommit"));
}

#[test]
fn an_address_off_64_kib_is_rounded_down_and_the_region_covers_what_was_asked() {
    let (ctx, mut m) = x64();
    let at = call(&ctx, &mut m, "VirtualAlloc", &[CAGE + 0x1234, 0x1_0000, MEM_RESERVE, 1]);
    assert_eq!(at, CAGE);
    assert!(windows("unaligned reserve").starts_with("rounded-down=1 offset=0"));
    check_query(&ctx, &mut m, "unaligned reserve's region", CAGE);
    assert_eq!(call(&ctx, &mut m, "VirtualFree", &[CAGE, 0, MEM_RELEASE]), 1);
    assert_eq!(call(&ctx, &mut m, "VirtualAlloc", &[CAGE + 0xF000, 0x2000, MEM_RESERVE, 1]), CAGE);
    check_query(&ctx, &mut m, "reserve across 64k's region", CAGE);
    assert_eq!(call(&ctx, &mut m, "VirtualFree", &[CAGE, 0, MEM_RELEASE]), 1);
    // Reserved and committed at once: the 64 KiB base too.
    let both = call(&ctx, &mut m, "VirtualAlloc", &[CAGE + 0x1234, 0x1_0000, MEM_RESERVE | MEM_COMMIT, 4]);
    assert_eq!(format!("same={} error=0", u8::from(both == CAGE)), windows("unaligned reserve+commit"));
    assert_eq!(call(&ctx, &mut m, "VirtualFree", &[CAGE, 0, MEM_RELEASE]), 1);
    // MEM_COMMIT of free memory above 4 GiB.
    let free = call(&ctx, &mut m, "VirtualAlloc", &[CAGE, 0x1_0000, MEM_COMMIT, 4]);
    assert_eq!(refused(&ctx, free), windows("commit of free"));
}

#[test]
fn addresses_outside_user_space_are_refused_with_invalid_parameter() {
    let (ctx, mut m) = x64();
    for (key, address, size) in [("past the top", 0x7FFF_FFF0_0000u64, 0x20_0000u64), ("at 2^47", 1 << 47, 0x1_0000), ("below 64k", 0x8000, 0x1_0000)] {
        let got = call(&ctx, &mut m, "VirtualAlloc", &[address, size, MEM_RESERVE, 1]);
        assert_eq!(refused(&ctx, got), windows(key), "{key}");
    }
    for (key, size) in [("null 128t", 1u64 << 47), ("null 0", 0)] {
        let got = call(&ctx, &mut m, "VirtualAlloc", &[0, size, MEM_RESERVE, 1]);
        assert_eq!(got, 0, "{key}");
        assert!(windows(key).starts_with(&format!("ok=0 error={}", error(&ctx))), "{key}");
    }
    check_query(&ctx, &mut m, "free high", CAGE);
    check_query(&ctx, &mut m, "top page", 0x7FFF_FFFE_0000);
    check_query(&ctx, &mut m, "past the top", 0x7FFF_FFFF_0000);
    check_query(&ctx, &mut m, "2^47", 1 << 47);
}

#[test]
fn a_free_run_above_4_gib_ends_at_the_next_reservation() {
    let (ctx, mut m) = x64();
    assert_eq!(call(&ctx, &mut m, "VirtualAlloc", &[CAGE, 0x10_0000, MEM_RESERVE, 1]), CAGE);
    let from = CAGE - 0x30_0000;
    assert_eq!(query(&ctx, &mut m, "free high", from), windows("query free high").trim_end());
    assert_eq!(call(&ctx, &mut m, "VirtualQuery", &[from + 0x10, 0x7000, 48]), 48);
    assert_eq!(m.read_bytes_at(0x7000 + 24, 8).unwrap(), 0x30_0000u64.to_le_bytes(), "RegionSize up to the reservation");
    // Past the last one: up to the end of user space.
    assert_eq!(call(&ctx, &mut m, "VirtualQuery", &[CAGE + 0x10_0000, 0x7000, 48]), 48);
    assert_eq!(m.read_bytes_at(0x7000 + 24, 8).unwrap(), (0x7FFF_FFFF_0000 - CAGE - 0x10_0000).to_le_bytes());
}

/// A walk of the whole address space from 0, each region's end the next
/// one's address (the MSYS2 runtime's /proc/self/maps, #2210), goes on to
/// the end of user space: the free run under 4 GiB, with a reservation
/// far above it, reaches that reservation.
#[test]
fn a_walk_of_the_address_space_goes_past_4_gib_and_ends() {
    let (ctx, mut m) = x64();
    assert!(m.map_exact(0x40_0000, 0x1_0000));
    m.low.insert(0xFFF4_0000, 0xFFF5_0000);
    assert_eq!(call(&ctx, &mut m, "VirtualAlloc", &[0x8_0000_0000, 0x10_0000, MEM_RESERVE, 1]), 0x8_0000_0000);
    let mut regions = Vec::new();
    let mut at = 0u64;
    while call(&ctx, &mut m, "VirtualQueryEx", &[u64::MAX, at, 0x7000, 48]) != 0 {
        let b = m.read_bytes_at(0x7000, 48).unwrap();
        let wide = |o: usize| u64::from_le_bytes(b[o..o + 8].try_into().unwrap());
        assert_eq!(wide(0), at, "BaseAddress");
        regions.push((at, wide(24)));
        assert!(regions.len() < 50, "{regions:x?}");
        at += wide(24);
    }
    assert_eq!(at, 0x7FFF_FFFF_0000);
    assert!(regions.contains(&(0xFFF5_0000, 0x8_0000_0000 - 0xFFF5_0000)), "{regions:x?}");
    // A run of 2 GiB and more under 4 GiB is no negative size either.
    assert!(regions.contains(&(0x41_0000, 0xFFF4_0000 - 0x41_0000)), "{regions:x?}");
}

#[test]
fn a_reservation_at_no_address_goes_above_4_gib_when_the_low_space_is_full() {
    // Windows puts every one above 4 GiB ("null 512m: ok=1 ... above4g=1");
    // OTW keeps the small ones low while there is room, and takes the high
    // space once there is none.
    assert!(windows("null 512m").starts_with("ok=1 error=0 above4g=1"));
    let (ctx, mut m) = x64();
    m.low_end = 0x6000_0000;
    let at = call(&ctx, &mut m, "VirtualAlloc", &[0, 0x2000_0000, MEM_RESERVE, 1]);
    assert!(at > u64::from(u32::MAX), "{at:#x}");
    assert_eq!(at % 0x1_0000, 0, "{at:#x}");
    // It is a reservation like the others: committed in, queried, released.
    assert_eq!(call(&ctx, &mut m, "VirtualAlloc", &[at + 0x4_0000, 0x4_0000, MEM_COMMIT, 4]), at + 0x4_0000);
    assert_eq!(call(&ctx, &mut m, "VirtualQuery", &[at + 0x4_0000, 0x7000, 48]), 48);
    assert_eq!(m.read_bytes_at(0x7000 + 32, 4).unwrap(), (MEM_COMMIT as u32).to_le_bytes());
    assert_eq!(call(&ctx, &mut m, "VirtualFree", &[at, 0, MEM_RELEASE]), 1);
}

#[test]
fn the_dotnet_gc_reserves_its_regions_and_their_bookkeeping() {
    // CoreCLR's GC, told the 64-bit address space (#1983): 256 GiB of
    // regions, then 0x94B31000 bytes (2.3 GiB) of card tables and mark
    // arrays for them, more than the low 4 GiB had room for (the
    // WinForms and ILSpy programs failed with "GC heap initialization
    // failed with error 0x8007000E"); then commits in both.
    let (ctx, mut m) = x64();
    let regions = call(&ctx, &mut m, "VirtualAlloc", &[0, 0x40_0000_0000, MEM_RESERVE, 4]);
    assert!(regions > u64::from(u32::MAX), "{regions:#x}");
    let tables = call(&ctx, &mut m, "VirtualAlloc", &[0, 0x94B_3100, MEM_RESERVE, 4]);
    assert_ne!(tables, 0);
    let book = call(&ctx, &mut m, "VirtualAlloc", &[0, 0x94B3_1000, MEM_RESERVE, 4]);
    assert_ne!(book, 0, "error {}", error(&ctx));
    assert_eq!(book % 0x1_0000, 0);
    let overlap = |a: u64, n: u64, b: u64, k: u64| a < b + k && b < a + n;
    assert!(!overlap(book, 0x94B3_1000, regions, 0x40_0000_0000) && !overlap(book, 0x94B3_1000, tables, 0x94B_3100));
    for (at, size) in [(book, 0xA000), (book + 0x800_0000, 0xA000), (regions + 0x40_0000, 0x40_0000)] {
        assert_eq!(call(&ctx, &mut m, "VirtualAlloc", &[at, size, MEM_COMMIT, 4]), at);
    }
    assert_eq!(call(&ctx, &mut m, "VirtualQuery", &[book + 0x1_0000, 0x7000, 48]), 48);
    assert_eq!(m.read_bytes_at(0x7000 + 32, 4).unwrap(), (MEM_RESERVE as u32).to_le_bytes());
    assert_eq!(m.read_bytes_at(0x7000 + 8, 8).unwrap(), book.to_le_bytes(), "AllocationBase");
    // A piece far into the regions (where the GC puts its large objects)
    // is found at its low half too where that is free: a string there
    // handed to a function that still cuts its pointer is read right.
    let far = regions + 0x3F_F000_0000;
    assert_eq!(call(&ctx, &mut m, "VirtualAlloc", &[far, 0x1_0000, MEM_COMMIT, 4]), far);
    m.write_bytes_at(far + 0x10, b"ILSpy").unwrap();
    assert_eq!(m.read_bytes_at(u64::from(far as u32) + 0x10, 5).unwrap(), b"ILSpy");
    // Released, the low half is free again.
    let small = call(&ctx, &mut m, "VirtualAlloc", &[0, 0x10_0000_0000, MEM_RESERVE, 4]);
    assert_eq!(call(&ctx, &mut m, "VirtualAlloc", &[small + 0x8000_0000, 0x1_0000, MEM_COMMIT, 4]), small + 0x8000_0000);
    let low_half = (small + 0x8000_0000) as u32;
    assert_eq!(call(&ctx, &mut m, "VirtualFree", &[small, 0, MEM_RELEASE]), 1);
    assert!(m.map_exact(low_half, 0x1_0000), "{low_half:#x} free again");
    // Decommitted and committed again.
    assert_eq!(call(&ctx, &mut m, "VirtualFree", &[regions + 0x40_0000, 0x40_0000, MEM_DECOMMIT]), 1);
    assert_eq!(call(&ctx, &mut m, "VirtualAlloc", &[regions + 0x40_0000, 0x1_0000, MEM_COMMIT, 4]), regions + 0x40_0000);
}
