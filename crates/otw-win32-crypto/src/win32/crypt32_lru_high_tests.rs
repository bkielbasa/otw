//! CRYPT32's LRU cache in a 64-bit program with everything it gives above
//! 4 GiB (#2028): the calls of `scripts/windows-oracle/lru2028.c`, which
//! must print what Windows did. The variables that took the handles were
//! written at their low halves, half of each; the configuration was read
//! as a 32-bit program's; the functions got their arguments cut.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::kernel::{
    pe::ImportName,
    syscall::{Args, SystemCalls},
};
use crate::win32::{
    nt6::testing::{Calls, High, Sparse},
    ApiContext, GuestMemory, GuestMemoryAt,
};

/// What Windows printed, 64-bit (runs of lru2028.c on Server 2022 and
/// 2025, alike). The 32-bit program's differs in the sizes only.
const WINDOWS: &str = include_str!("testdata/lru2028-windows.txt");

/// The program's block, a low half of its own; its places in it.
const BLOCK: u64 = 0x8_0000_0000;
const ID: u64 = 0x100;
const BYTES: u64 = 0x140;
const DATA: u64 = 0x200;
const CONTEXT: u64 = 0x300;
const OUT: u64 = 0x400;
/// The program's functions.
const FREE: u64 = 0x7FF6_4000_1000;
const HASH: u64 = 0x7FF6_4000_2000;
const REMOVED: u64 = 0x7FF6_4000_3000;

/// The memory of a 64-bit or a 32-bit program, which keeps the calls made.
trait Process: GuestMemory {
    fn made(&mut self) -> Vec<(u64, Vec<u64>)>;
}

impl Process for High {
    fn made(&mut self) -> Vec<(u64, Vec<u64>)> {
        self.take_calls()
    }
}

impl Process for Calls {
    fn made(&mut self) -> Vec<(u64, Vec<u64>)> {
        std::mem::take(&mut self.calls)
    }
}

/// The probe: its block, its functions, what it printed.
struct Probe<'a> {
    ctx: ApiContext,
    m: &'a mut dyn Process,
    wide: bool,
    block: u64,
    /// The functions' addresses' high half, which a 32-bit program's have
    /// not.
    functions: [u64; 3],
    cache: u64,
    out: String,
}

impl Probe<'_> {
    fn call(&mut self, name: &str, args: &[u64]) -> u64 {
        let outcome = SystemCalls::call(&self.ctx, self.m, "CRYPT32.dll", &ImportName::ByName(name.into()), &Args::from_wide(args, self.wide), 0);
        let outcome = outcome.unwrap_or_else(|| panic!("{name}"));
        // The functions the call ran, as they print.
        for (function, args) in self.m.made() {
            let line = match self.functions.iter().position(|&f| f == function) {
                Some(0) => format!("  free({})\n", self.place(args[0])),
                Some(1) => {
                    let pointer = u64::from(self.m.ptr_size());
                    let bytes = self.m.read_ptr_at(args[0] + pointer) == Some(self.block + BYTES);
                    format!("  hash({}) bytes {}\n", self.place(args[0]), u32::from(bytes))
                }
                Some(2) => format!("  removed({}, {})\n", self.place(args[0]), self.place(args[1])),
                _ => panic!("{name} called {function:#x}"),
            };
            self.out += &line;
        }
        if self.wide { outcome.wide.unwrap_or(u64::from(outcome.value)) } else { u64::from(outcome.value) }
    }

    fn say(&mut self, line: &str) {
        self.out += line;
        self.out.push('\n');
    }

    /// A pointer by its place in the block.
    fn place(&self, at: u64) -> String {
        if at == 0 {
            return "NULL".into();
        }
        match at.checked_sub(self.block) {
            Some(ID) => "id".into(),
            Some(o) if (DATA..DATA + 0x40).contains(&o) && o % 16 == 0 => format!("data{}", (o - DATA) / 16),
            Some(o) if (CONTEXT..CONTEXT + 0x30).contains(&o) && o % 16 == 0 => format!("context{}", (o - CONTEXT) / 16),
            _ => format!("other {at:#x}"),
        }
    }

    /// The variable that takes a handle, before.
    fn fresh(&mut self) -> u64 {
        let _ = self.m.write_bytes_at(self.block + OUT, &[0xAA; 16]);
        self.block + OUT
    }

    /// And after: the handle, the bytes written.
    fn written(&mut self) -> (u64, usize) {
        let bytes = self.m.read_bytes_at(self.block + OUT, 16).unwrap();
        let handle = self.m.read_ptr_at(self.block + OUT).unwrap();
        (handle, bytes.iter().rposition(|&b| b != 0xAA).map_or(0, |last| last + 1))
    }

    fn name(&mut self, letter: u8) {
        let _ = self.m.write_bytes_at(self.block + BYTES, &[letter]);
    }

    fn data(&self, i: u64) -> u64 {
        self.block + DATA + 16 * i
    }

    fn context(&self, i: u64) -> u64 {
        self.block + CONTEXT + 16 * i
    }

    fn entry(&mut self, i: u64) -> u64 {
        self.name(b'a' + i as u8);
        self.say(&format!("create entry {i}"));
        let out = self.fresh();
        let ok = self.call("I_CryptCreateLruEntry", &[self.cache, self.block + ID, self.data(i), out]);
        let (handle, written) = self.written();
        self.say(&format!("  result {ok}, handle {}, bytes written {written}", u32::from(handle != 0)));
        handle
    }

    fn release(&mut self, entry: u64) {
        self.call("I_CryptReleaseLruEntry", &[entry]);
    }

    fn insert(&mut self, entry: u64, context: u64) {
        self.call("I_CryptInsertLruEntry", &[entry, context]);
    }

    fn find_with_data(&mut self) -> (String, u64, usize) {
        let out = self.fresh();
        let got = self.call("I_CryptFindLruEntryData", &[self.cache, self.block + ID, out]);
        let (entry, written) = self.written();
        (self.place(got), entry, written)
    }

    /// The program's configuration as its compiler lays it out, and its
    /// identifier.
    fn give(&mut self) {
        let pointer = self.m.ptr_size() as usize;
        let mut config = vec![0u8; 5 * pointer + if self.wide { 0 } else { 4 }];
        config[..4].copy_from_slice(&1u32.to_le_bytes());
        for (i, function) in self.functions.iter().enumerate() {
            config[(i + 1) * pointer..][..pointer].copy_from_slice(&function.to_le_bytes()[..pointer]);
        }
        config[4 * pointer..][..4].copy_from_slice(&3u32.to_le_bytes());
        config[4 * pointer + 4..][..4].copy_from_slice(&2u32.to_le_bytes());
        let (block, size) = (self.block, config.len());
        self.m.write_bytes_at(block, &config).unwrap();
        self.m.write_u32_at(block + ID, 1).unwrap();
        self.m.write_ptr_at(block + ID + pointer as u64, block + BYTES).unwrap();
        self.say(&format!("pointer {pointer}, block above 4 GiB {}", u32::from(block >> 32 != 0)));
        self.say("exports 1111111111");
        let at = |i: usize| i * pointer;
        self.say(&format!("config free {} hash {} removed {} buckets {} max {} size {size}", at(1), at(2), at(3), at(4), at(4) + 4));
    }

    fn run(mut self) -> String {
        self.give();
        let out = self.fresh();
        let ok = self.call("I_CryptCreateLruCache", &[self.block, out]);
        let (cache, written) = self.written();
        self.cache = cache;
        self.say(&format!("create cache: result {ok}, handle {}, bytes written {written}", u32::from(cache != 0)));

        let first = self.entry(0);
        self.insert(first, 0);
        let data = self.call("I_CryptGetLruEntryData", &[first]);
        self.say(&format!("data of 0: {}", self.place(data)));
        self.release(first);
        let second = self.entry(1);
        self.insert(second, 0);
        self.release(second);

        self.say("find 0 with data");
        self.name(b'a');
        let (data, entry, written) = self.find_with_data();
        self.say(&format!("  {data}, its entry {}, bytes written {written}", u32::from(entry == first)));
        self.release(entry);
        self.say("find 1");
        self.name(b'b');
        let entry = self.call("I_CryptFindLruEntry", &[self.cache, self.block + ID]);
        self.say(&format!("  its entry {}", u32::from(entry == second)));
        self.release(entry);
        self.say("find none with data");
        self.name(b'x');
        let (data, entry, written) = self.find_with_data();
        self.say(&format!("  {data}, entry {}, bytes written {written}", if entry != 0 { "set" } else { "NULL" }));

        let third = self.entry(2);
        self.say("insert 2 with context0: full");
        self.insert(third, self.context(0));
        self.say("remove 2 with context1");
        self.call("I_CryptRemoveLruEntry", &[third, 0, self.context(1)]);
        self.say("release 2");
        self.release(third);
        self.say("flush with context2");
        self.call("I_CryptFlushLruCache", &[self.cache, 0, self.context(2)]);
        let fourth = self.entry(3);
        self.insert(fourth, 0);
        self.say("free the cache, flags 1, context2");
        self.call("I_CryptFreeLruCache", &[self.cache, 1, self.context(2)]);
        self.say("release 3");
        self.release(fourth);
        self.say("done");
        self.out
    }
}

fn probe(m: &mut dyn Process, wide: bool) -> String {
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().x64 = wide;
    let block = if wide { BLOCK } else { 0x10_0000 };
    let functions = [FREE, HASH, REMOVED].map(|f| if wide { f } else { u64::from(f as u32) });
    Probe { ctx, m, wide, block, functions, cache: 0, out: String::new() }.run()
}

#[test]
fn a_64_bit_programs_cache_above_4_gib_does_what_windows_did() {
    let mut m = High::new();
    m.low.result = 1; // every hash: the identifiers tell the entries apart
    assert_eq!(probe(&mut m, true), WINDOWS);
    // Nothing at the low halves (the block's is 0).
    let low: Vec<u32> = (0..0x1000u32).filter(|a| m.low.memory.0.contains_key(a)).collect();
    assert!(low.is_empty(), "written at the low halves: {low:x?}");
}

#[test]
fn a_32_bit_programs_differs_in_the_sizes_only() {
    let mut m = Calls::new(Sparse::new(4));
    m.result = 1;
    let windows = WINDOWS
        .replace("pointer 8, block above 4 GiB 1", "pointer 4, block above 4 GiB 0")
        .replace("free 8 hash 16 removed 24 buckets 32 max 36 size 40", "free 4 hash 8 removed 12 buckets 16 max 20 size 24")
        .replace("bytes written 8", "bytes written 4");
    assert_eq!(probe(&mut m, false), windows);
}

#[test]
fn a_refused_cache_leaves_a_whole_null() {
    // No configuration: the handle's variable is cleared, all 8 bytes.
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().x64 = true;
    let mut m = High::new();
    m.write_bytes_at(BLOCK + OUT, &[0xAA; 16]).unwrap();
    let args = Args::new(vec![0, BLOCK + OUT], true);
    let outcome = SystemCalls::call(&ctx, &mut m, "CRYPT32.dll", &ImportName::ByName("I_CryptCreateLruCache".into()), &args, 0).unwrap();
    assert_eq!(outcome.value, 0);
    assert_eq!(m.read_bytes_at(BLOCK + OUT, 16).unwrap(), [[0; 8], [0xAA; 8]].concat());
}
