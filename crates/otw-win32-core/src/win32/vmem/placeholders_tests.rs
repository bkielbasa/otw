//! Placeholders (#2801) against what Windows answered
//! (`testdata/hold2801-windows.txt`, from
//! scripts/windows-oracle/hold2801.c): the probe's calls made again, in a
//! 64-bit process, whose placeholders are above 4 GiB, and a 32-bit one.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::kernel::memory::GuestMemory;
use crate::kernel::pe::ImportName;
use crate::kernel::syscall::{Args, SystemCalls};
use crate::win32::gdi::dib_view_tests::Views;
use crate::win32::nt::va_tests;
use crate::win32::{kobj, ApiContext};

const WINDOWS: &str = include_str!("../testdata/hold2801-windows.txt");

const COMMIT: u64 = 0x1000;
const RESERVE: u64 = 0x2000;
const REPLACE: u64 = 0x4000;
const HOLD: u64 = 0x4_0000;
const DECOMMIT: u64 = 0x4000;
const RELEASE: u64 = 0x8000;
const COALESCE: u64 = 1;
const PRESERVE: u64 = 2;
const NOACCESS: u64 = 1;
const READWRITE: u64 = 4;
/// Where VirtualQuery writes to, and the extended parameters are.
const OUT: u64 = 0x7000;
const PARAMETERS: u64 = 0x7100;

/// The lines of Windows' section `name`.
fn section(name: &str) -> Vec<&'static str> {
    let heading = format!("== {name}");
    WINDOWS.lines().skip_while(|line| *line != heading).skip(1).take_while(|line| !line.starts_with("== ")).collect()
}

/// The probe: a process, the block a case works in, and what it printed.
struct Probe<M: GuestMemory> {
    ctx: ApiContext,
    m: M,
    wide: bool,
    block: u64,
    lines: Vec<String>,
}

fn wide() -> Probe<va_tests::Space> {
    let (ctx, m) = va_tests::x64();
    Probe { ctx, m, wide: true, block: 0, lines: Vec::new() }
}

fn narrow() -> Probe<Views> {
    let ctx = ApiContext::default();
    let pid = kobj::with(|k| k.new_pid(0, false));
    {
        let mut shared = ctx.shared.borrow_mut();
        shared.pid = pid;
        shared.needs_nt = true;
    }
    Probe { ctx, m: Views::new(4), wide: false, block: 0, lines: Vec::new() }
}

impl<M: GuestMemory> Probe<M> {
    fn call(&mut self, name: &str, args: &[u64]) -> u64 {
        self.ctx.set_thread_error(&mut self.m, self.wide, 57005);
        let dll = if matches!(name, "VirtualAlloc2" | "MapViewOfFile3" | "UnmapViewOfFile2") { "kernelbase.dll" } else { "kernel32.dll" };
        let outcome = SystemCalls::call(&self.ctx, &mut self.m, dll, &ImportName::ByName(name.into()), &Args::from_wide(args, self.wide), 0);
        let outcome = outcome.unwrap_or_else(|| panic!("{name}"));
        outcome.wide.unwrap_or(u64::from(outcome.value))
    }

    fn error(&self) -> u32 {
        self.ctx.shared.borrow().last_error
    }

    /// An address given back, as the probe prints it.
    fn at(&mut self, label: &str, at: u64) -> u64 {
        let place = match at {
            0 => "0".to_string(),
            _ if self.block != 0 && (self.block..self.block + 0x100_0000).contains(&at) => format!("+{:X}", at - self.block),
            _ => format!("elsewhere low={:X}", at & 0xFFFF),
        };
        let line = format!("{label}: ok={} err={} at={place}", u8::from(at != 0), self.error());
        self.lines.push(line);
        at
    }

    fn take(&mut self, label: &str, offset: Option<u64>, size: u64, kind: u64, protect: u64) -> u64 {
        let address = offset.map_or(0, |offset| self.block + offset);
        let at = self.call("VirtualAlloc2", &[u64::MAX, address, size, kind, protect, 0, 0]);
        self.at(label, at)
    }

    fn plain(&mut self, label: &str, offset: Option<u64>, size: u64, kind: u64, protect: u64) -> u64 {
        let address = offset.map_or(0, |offset| self.block + offset);
        let at = self.call("VirtualAlloc", &[address, size, kind, protect]);
        self.at(label, at)
    }

    fn done(&mut self, label: &str, ok: u64) {
        let line = format!("{label}: ok={ok} err={}", self.error());
        self.lines.push(line);
    }

    fn drop(&mut self, label: &str, offset: u64, size: u64, kind: u64) {
        let ok = self.call("VirtualFree", &[self.block + offset, size, kind]);
        self.done(label, ok);
    }

    /// VirtualQuery: base, allocation base, its protection, size, state,
    /// protection, type.
    fn query(&mut self, at: u64) -> [u64; 7] {
        let (width, length) = if self.wide { (8, 48) } else { (4, 28) };
        assert_eq!(self.call("VirtualQuery", &[at, OUT, length]), length);
        let bytes = self.m.read_bytes_at(OUT, length as usize).unwrap();
        let read = |at: usize, size: usize| bytes[at..at + size].iter().rev().fold(0u64, |value, &byte| value << 8 | u64::from(byte));
        let after = if self.wide { 32 } else { 16 };
        [read(0, width), read(width, width), read(2 * width, 4), read(after - width, width), read(after, 4), read(after + 4, 4), read(after + 8, 4)]
    }

    fn map(&mut self, size: u64) {
        let mut line = "  map:".to_string();
        let mut at = self.block;
        while at < self.block + size {
            let [_, base, given, run, state, protect, kind] = self.query(at);
            let offset = at - self.block;
            line += &if state == 0x1_0000 {
                format!(" [{offset:X}+{:X} free]", run.min(size - offset))
            } else {
                format!(" [{offset:X}+{run:X} {state:X} {kind:X} base={:X} ap={given:X} p={protect:X}]", base - self.block)
            };
            at += run;
        }
        self.lines.push(line);
    }

    /// A fresh placeholder of `size` bytes as the block.
    fn hold(&mut self, size: u64) {
        self.block = self.call("VirtualAlloc2", &[u64::MAX, 0, size, RESERVE | HOLD, NOACCESS, 0, 0]);
        assert_ne!(self.block, 0);
    }

    /// Everything in the block freed.
    fn clear(&mut self, size: u64) {
        let mut at = self.block;
        while at < self.block + size {
            let [_, base, _, run, state, _, kind] = self.query(at);
            if state != 0x1_0000 {
                let freed = if kind == 0x4_0000 { self.call("UnmapViewOfFile", &[base]) } else { self.call("VirtualFree", &[base, 0, RELEASE]) };
                assert_eq!(freed, 1);
            }
            at += run;
        }
        self.block = 0;
    }

    fn making(&mut self) {
        let hold = RESERVE | HOLD;
        for (label, size, kind, protect) in [
            ("reserve hold noaccess", 0x2_0000, hold, NOACCESS),
            ("reserve hold readwrite", 0x2_0000, hold, READWRITE),
            ("reserve hold execute-readwrite", 0x2_0000, hold, 0x40),
            ("reserve hold protect 0", 0x2_0000, hold, 0),
            ("hold without reserve", 0x2_0000, HOLD, NOACCESS),
            ("reserve hold commit", 0x2_0000, hold | COMMIT, NOACCESS),
            ("reserve hold replace", 0x2_0000, hold | REPLACE, NOACCESS),
            ("reserve hold top-down", 0x2_0000, hold | 0x10_0000, NOACCESS),
            ("reserve hold write-watch", 0x2_0000, hold | 0x20_0000, NOACCESS),
            ("reserve hold size 0", 0, hold, NOACCESS),
            ("reserve hold size 0x1234", 0x1234, hold, NOACCESS),
            ("reserve replace nowhere", 0x2_0000, RESERVE | REPLACE, NOACCESS),
        ] {
            let at = self.take(label, None, size, kind, protect);
            if at != 0 {
                self.block = at;
                self.map(0x2_0000);
                self.clear(0x2_0000);
            }
        }
        self.plain("VirtualAlloc reserve hold", None, 0x2_0000, hold, NOACCESS);
        self.hold(0x10_0000);
        assert_eq!(self.call("VirtualFree", &[self.block, 0, RELEASE]), 1);
        self.take("reserve hold at a free address", Some(0x1_0000), 0x2_0000, hold, NOACCESS);
        self.take("reserve hold at a free address, not on 64K", Some(0x5_1000), 0x1_0000, hold, NOACCESS);
        self.take("reserve hold where one is", Some(0x1_0000), 0x2_0000, hold, NOACCESS);
        self.map(0x10_0000);
        self.clear(0x10_0000);
    }

    fn touching(&mut self) {
        self.hold(0x4_0000);
        self.plain("VirtualAlloc commit in it", Some(0), 0x1000, COMMIT, READWRITE);
        self.plain("VirtualAlloc reserve in it", Some(0), 0x1_0000, RESERVE, READWRITE);
        self.plain("VirtualAlloc reserve commit replace", Some(0), 0x4_0000, RESERVE | COMMIT | REPLACE, READWRITE);
        self.take("VirtualAlloc2 commit in it", Some(0), 0x1000, COMMIT, READWRITE);
        self.take("VirtualAlloc2 commit replace", Some(0), 0x4_0000, COMMIT | REPLACE, READWRITE);
        self.take("VirtualAlloc2 replace alone", Some(0), 0x4_0000, REPLACE, READWRITE);
        let ok = self.call("VirtualProtect", &[self.block, 0x1000, READWRITE, OUT]);
        self.done("VirtualProtect", ok);
        self.drop("decommit", 0, 0x1000, DECOMMIT);
        self.drop("decommit all", 0, 0, DECOMMIT);
        self.drop("release a part", 0, 0x1_0000, RELEASE);
        self.drop("release from the middle", 0x1_0000, 0, RELEASE);
        self.map(0x4_0000);
        self.drop("release", 0, 0, RELEASE);
        self.map(0x4_0000);
    }

    fn replacing(&mut self) {
        self.hold(0x4_0000);
        self.take("a part at its start", Some(0), 0x1_0000, RESERVE | REPLACE, READWRITE);
        self.take("a part inside", Some(0x1_0000), 0x1_0000, RESERVE | REPLACE, READWRITE);
        self.take("more than it", Some(0), 0x5_0000, RESERVE | REPLACE, READWRITE);
        self.take("not on a page", Some(0x10), 0x4_0000, RESERVE | REPLACE, READWRITE);
        self.take("size not whole pages", Some(0), 0x3_FFF0, RESERVE | REPLACE, READWRITE);
        self.map(0x4_0000);
        self.clear(0x4_0000);
        self.hold(0x4_0000);
        self.take("reserve", Some(0), 0x4_0000, RESERVE | REPLACE, NOACCESS);
        self.map(0x4_0000);
        self.take("again", Some(0), 0x4_0000, RESERVE | REPLACE, READWRITE);
        self.plain("commit in it", Some(0x3000), 0x2000, COMMIT, READWRITE);
        self.map(0x4_0000);
        self.drop("decommit in it", 0x3000, 0x1000, DECOMMIT);
        self.map(0x4_0000);
        self.drop("preserve a part", 0, 0x1_0000, RELEASE | PRESERVE);
        self.map(0x4_0000);
        self.drop("preserve all", 0, 0x4_0000, RELEASE | PRESERVE);
        self.map(0x4_0000);
        self.clear(0x4_0000);
        self.hold(0x4_0000);
        self.take("reserve commit", Some(0), 0x4_0000, RESERVE | COMMIT | REPLACE, READWRITE);
        self.map(0x4_0000);
        self.m.write_bytes_at(self.block + 0x1000, &[0x5A]).unwrap();
        self.drop("preserve all, size 0", 0, 0, RELEASE | PRESERVE);
        self.map(0x4_0000);
        self.drop("preserve without release", 0, 0x4_0000, PRESERVE);
        self.drop("decommit preserve", 0, 0x4_0000, DECOMMIT | PRESERVE);
        self.drop("preserve all, whole", 0, 0x4_0000, RELEASE | PRESERVE);
        self.take("commit again", Some(0), 0x4_0000, RESERVE | COMMIT | REPLACE, READWRITE);
        let byte = self.m.read_bytes_at(self.block + 0x1000, 1).unwrap()[0];
        self.lines.push(format!("reads {byte:02X}"));
        self.drop("release", 0, 0, RELEASE);
        self.map(0x4_0000);
        self.block = self.call("VirtualAlloc", &[0, 0x4_0000, RESERVE | COMMIT, READWRITE]);
        self.drop("a plain allocation: preserve a part", 0, 0x1_0000, RELEASE | PRESERVE);
        self.map(0x4_0000);
        self.drop("a plain allocation: preserve the middle", 0x2_0000, 0x1_0000, RELEASE | PRESERVE);
        self.map(0x4_0000);
        self.drop("a plain allocation: preserve all", 0, 0x4_0000, RELEASE | PRESERVE);
        self.map(0x4_0000);
        self.clear(0x4_0000);
        self.drop("preserve at a free address", 0x7FFD_0000, 0x1_0000, RELEASE | PRESERVE);
    }

    fn splitting(&mut self) {
        const ALL: u64 = 0x10_0000;
        self.hold(ALL);
        self.drop("the middle", 0x4_0000, 0x2_0000, RELEASE | PRESERVE);
        self.map(ALL);
        self.drop("the start", 0, 0x1_0000, RELEASE | PRESERVE);
        self.drop("the end", 0xF_0000, 0x1_0000, RELEASE | PRESERVE);
        self.map(ALL);
        self.drop("all of one", 0, 0x1_0000, RELEASE | PRESERVE);
        self.drop("across two", 0, 0x2_0000, RELEASE | PRESERVE);
        self.drop("past its end", 0x5_0000, 0x2_0000, RELEASE | PRESERVE);
        self.drop("size 0", 0x4_0000, 0, RELEASE | PRESERVE);
        self.drop("one page inside", 0x7_2000, 0x1000, RELEASE | PRESERVE);
        self.map(ALL);
        self.drop("not on a page", 0x8_0010, 0x1000, RELEASE | PRESERVE);
        self.map(ALL);
        self.drop("size not whole pages", 0xA_0000, 0x1010, RELEASE | PRESERVE);
        self.map(ALL);
        self.take("one page replaced", Some(0x7_2000), 0x1000, RESERVE | COMMIT | REPLACE, READWRITE);
        self.take("one replaced", Some(0x4_0000), 0x2_0000, RESERVE | REPLACE, READWRITE);
        self.map(ALL);
        self.drop("release one", 0, 0, RELEASE);
        self.map(ALL);
        self.clear(ALL);
    }

    fn coalescing(&mut self) {
        self.hold(0x4_0000);
        for part in 0..3 {
            assert_eq!(self.call("VirtualFree", &[self.block + part * 0x1_0000, 0x1_0000, RELEASE | PRESERVE]), 1);
        }
        self.map(0x4_0000);
        self.drop("one alone", 0, 0x1_0000, RELEASE | COALESCE);
        self.drop("one and a half", 0, 0x1_8000, RELEASE | COALESCE);
        self.drop("from inside one", 0x8000, 0x1_8000, RELEASE | COALESCE);
        self.drop("size 0", 0, 0, RELEASE | COALESCE);
        self.drop("two", 0, 0x2_0000, RELEASE | COALESCE);
        self.map(0x4_0000);
        self.drop("coalesce and preserve", 0, 0x4_0000, RELEASE | COALESCE | PRESERVE);
        self.drop("coalesce without release", 0, 0x4_0000, COALESCE);
        self.drop("past the end", 0, 0x5_0000, RELEASE | COALESCE);
        self.take("the third replaced", Some(0x2_0000), 0x1_0000, RESERVE | COMMIT | REPLACE, READWRITE);
        self.drop("over an allocation", 0, 0x4_0000, RELEASE | COALESCE);
        self.map(0x4_0000);
        self.drop("the third back", 0x2_0000, 0x1_0000, RELEASE | PRESERVE);
        self.drop("all", 0, 0x4_0000, RELEASE | COALESCE);
        self.map(0x4_0000);
        self.clear(0x4_0000);
        // Two reserved apart, side by side.
        self.hold(0x4_0000);
        assert_eq!(self.call("VirtualFree", &[self.block, 0, RELEASE]), 1);
        self.take("one of its own", Some(0), 0x1_0000, RESERVE | HOLD, NOACCESS);
        self.take("another after it", Some(0x1_0000), 0x1_0000, RESERVE | HOLD, NOACCESS);
        self.drop("both", 0, 0x2_0000, RELEASE | COALESCE);
        self.map(0x4_0000);
        self.clear(0x4_0000);
    }

    /// What was printed is what Windows printed in section `name`.
    fn same(&mut self, name: &str) {
        let printed = ::core::mem::take(&mut self.lines);
        // (The alignments are `an_alignment_is_kept`'s.)
        let windows: Vec<_> = section(name).into_iter().filter(|line| !line.contains(" aligned to ")).collect();
        for (index, (ours, theirs)) in printed.iter().zip(&windows).enumerate() {
            assert_eq!(ours, theirs, "{name}, line {index}, 64-bit {}", self.wide);
        }
        assert_eq!(printed.len(), windows.len());
    }

    fn all(&mut self) {
        self.making();
        self.same("making");
        self.touching();
        self.same("using a placeholder as memory");
        self.block = 0;
        self.replacing();
        self.same("replacing");
        self.splitting();
        self.same("splitting");
        self.coalescing();
        self.same("coalescing");
        // Nothing is left of any of it.
        let shared = self.ctx.shared.borrow();
        assert!(shared.vmem.holds.0.is_empty(), "{:?}", shared.vmem.holds);
        assert!(shared.vmem.high.is_empty() && shared.vmem.regions.is_empty());
        assert_eq!(shared.vmem.extra_alias, 0);
    }
}

#[test]
fn a_64_bit_process_s_placeholders_answer_as_on_windows() {
    let mut p = wide();
    p.all();
    // They are above 4 GiB, as Windows' are.
    p.hold(0x1_0000);
    assert!(p.block >> 32 != 0, "{:#x}", p.block);
}

#[test]
fn a_32_bit_process_s_placeholders_answer_as_on_windows() {
    narrow().all();
}

/// VirtualAlloc2 of a placeholder of `size` bytes with address
/// requirements.
fn hold_in(p: &mut Probe<va_tests::Space>, size: u64, [lowest, highest, alignment]: [u64; 3]) -> u64 {
    for (index, value) in [1, PARAMETERS + 0x20, 0, 0, lowest, highest, alignment].into_iter().enumerate() {
        p.m.write_bytes_at(PARAMETERS + index as u64 * 8, &value.to_le_bytes()).unwrap();
    }
    p.call("VirtualAlloc2", &[u64::MAX, 0, size, RESERVE | HOLD, NOACCESS, PARAMETERS, 1])
}

#[test]
fn an_alignment_is_kept_and_a_range() {
    // Windows: "reserve hold 1T aligned to 4G: ok=1 err=0 aligned=1".
    let mut p = wide();
    p.hold(0x3_0000);
    for (size, alignment) in [(0x2_0000, 0x100_0000), (1 << 40, 1 << 32)] {
        let at = hold_in(&mut p, size, [0, 0, alignment]);
        assert_ne!(at, 0, "{alignment:#x}");
        assert_eq!(at % alignment, 0, "{at:#x}");
    }
    // One wanted below 4 GiB is there.
    let low = hold_in(&mut p, 0x2_0000, [0x2000_0000, 0x3FFF_FFFF, 0]);
    assert!((0x2000_0000..0x4000_0000).contains(&low), "{low:#x}");
    assert_eq!(p.query(low)[1], low);
}

/// What V8 does at its start (the calls of Electron 45, #2801): the
/// sandbox of 1.3 TiB, split until its first 4 GiB are a placeholder of
/// their own, which become the pointer cage; then a table of 512 MiB, its
/// first 64 KiB used.
#[test]
fn v8_reserves_its_sandbox_its_cage_and_its_tables() {
    const GIB: u64 = 1 << 30;
    let mut p = wide();
    p.hold(1376 * GIB);
    let sandbox = p.block + 64 * GIB;
    for (at, size) in [(p.block, 64 * GIB), (sandbox, 1024 * GIB), (sandbox, 1024 * GIB - 0x1_0000), (sandbox, 4 * GIB)] {
        assert_eq!(p.call("VirtualFree", &[at, size, RELEASE | PRESERVE]), 1, "{at:#x} {size:#x}");
    }
    assert_eq!(p.call("VirtualAlloc2", &[u64::MAX, sandbox, 4 * GIB, RESERVE | REPLACE, NOACCESS, 0, 0]), sandbox);
    assert_eq!(p.call("VirtualAlloc", &[sandbox + 0x4_0000, 0x4_0000, COMMIT, READWRITE]), sandbox + 0x4_0000);
    p.m.write_bytes_at(sandbox + 0x4_0000, &[7]).unwrap();
    p.hold(GIB / 2);
    let table = p.block;
    assert_eq!(p.call("VirtualFree", &[table, 0x1_0000, RELEASE | PRESERVE]), 1);
    assert_eq!(p.call("VirtualAlloc2", &[u64::MAX, table, 0x1_0000, RESERVE | COMMIT | REPLACE, READWRITE, 0, 0]), table);
    p.m.write_bytes_at(table, &[8]).unwrap();
    assert_eq!(p.m.read_bytes_at(sandbox + 0x4_0000, 1).unwrap(), [7]);
    // The cage's pages are used for something else later: back, and joined.
    assert_eq!(p.call("VirtualFree", &[sandbox, 4 * GIB, RELEASE | PRESERVE]), 1);
    assert_eq!(p.call("VirtualFree", &[sandbox, 1024 * GIB - 0x1_0000, RELEASE | COALESCE]), 1);
    assert_eq!(p.query(sandbox)[1..5], [sandbox, NOACCESS, 1024 * GIB - 0x1_0000, RESERVE]);
}

#[test]
fn a_part_of_an_allocation_above_4_gib_given_back_leaves_the_rest_as_it_was() {
    let mut p = wide();
    p.hold(0x4_0000);
    let base = p.block;
    assert_eq!(p.call("VirtualAlloc2", &[u64::MAX, base, 0x4_0000, RESERVE | COMMIT | REPLACE, READWRITE, 0, 0]), base);
    for part in 0..4 {
        p.m.write_bytes_at(base + part * 0x1_0000 + 0x10, &[part as u8 + 1]).unwrap();
    }
    // (A page of the last part is decommitted already.)
    assert_eq!(p.call("VirtualFree", &[base + 0x3_8000, 0x1000, DECOMMIT]), 1);
    assert_eq!(p.call("VirtualFree", &[base + 0x1_0000, 0x1_0000, RELEASE | PRESERVE]), 1);
    p.map(0x4_0000);
    assert_eq!(
        p.lines.pop().unwrap(),
        "  map: [0+10000 1000 20000 base=0 ap=4 p=4] [10000+10000 2000 20000 base=10000 ap=1 p=0] \
         [20000+18000 1000 20000 base=20000 ap=4 p=4] [38000+1000 2000 20000 base=20000 ap=4 p=0] [39000+7000 1000 20000 base=20000 ap=4 p=4]"
    );
    let bytes: Vec<u8> = (0..4).map(|part| p.m.read_bytes_at(base + part * 0x1_0000 + 0x10, 1).unwrap()[0]).collect();
    assert_eq!(bytes, [1, 0, 3, 4]);
    p.clear(0x4_0000);
    assert_eq!(p.ctx.shared.borrow().vmem.extra_alias, 0);
}

#[test]
fn a_view_replaces_a_placeholder_and_leaves_it() {
    let mut p = narrow();
    let windows = section("views");
    let same = |p: &mut Probe<Views>, label: &str| {
        let printed = p.lines.pop().unwrap();
        assert_eq!(Some(&printed.as_str()), windows.iter().find(|line| line.starts_with(&format!("{label}: "))));
    };
    let section = p.call("CreateFileMappingW", &[u64::MAX, 0, READWRITE, 0, 0x4_0000, 0]);
    assert_ne!(section, 0);
    let view = |p: &mut Probe<Views>, label: &str, offset: u64, from: u64, size: u64, protect: u64| {
        // (The offset is 64 bits, two of a 32-bit call's words.)
        let at = p.call("MapViewOfFile3", &[section, u64::MAX, p.block + offset, from, 0, size, REPLACE, protect, 0, 0]);
        p.at(label, at)
    };
    let unview = |p: &mut Probe<Views>, label: &str, offset: u64, flags: u64| {
        let ok = p.call("UnmapViewOfFile2", &[u64::MAX, p.block + offset, flags]);
        p.done(label, ok);
    };
    p.hold(0x4_0000);
    view(&mut p, "a part of the placeholder", 0, 0, 0x1_0000, READWRITE);
    same(&mut p, "a part of the placeholder");
    p.drop("split off 64K", 0x2_0000, 0x1_0000, RELEASE | PRESERVE);
    same(&mut p, "split off 64K");
    let at = view(&mut p, "64K at offset 64K", 0x2_0000, 0x1_0000, 0x1_0000, READWRITE);
    same(&mut p, "64K at offset 64K");
    p.m.write_bytes_at(at, &[0x77]).unwrap();
    p.map(0x4_0000);
    assert_eq!(
        p.lines.pop().unwrap(),
        "  map: [0+20000 2000 20000 base=0 ap=1 p=0] [20000+10000 1000 40000 base=20000 ap=4 p=4] [30000+10000 2000 20000 base=30000 ap=1 p=0]"
    );
    p.drop("VirtualFree release of a view", 0x2_0000, 0, RELEASE);
    same(&mut p, "VirtualFree release of a view");
    p.drop("VirtualFree preserve of a view", 0x2_0000, 0x1_0000, RELEASE | PRESERVE);
    same(&mut p, "VirtualFree preserve of a view");
    p.drop("coalesce over views", 0, 0x4_0000, RELEASE | COALESCE);
    same(&mut p, "coalesce over views");
    unview(&mut p, "unmap preserve from inside", 0x2_1000, PRESERVE);
    same(&mut p, "unmap preserve from inside");
    unview(&mut p, "unmap preserve", 0x2_0000, PRESERVE);
    same(&mut p, "unmap preserve");
    unview(&mut p, "unmap preserve a placeholder", 0x2_0000, PRESERVE);
    same(&mut p, "unmap preserve a placeholder");
    // All placeholders again: one, for a view of the whole section, which
    // has what was written through the first view.
    assert_eq!(p.call("VirtualFree", &[p.block, 0x4_0000, RELEASE | COALESCE]), 1);
    let whole = view(&mut p, "all", 0, 0, 0x4_0000, 2);
    assert_eq!(whole, p.block);
    assert_eq!(p.m.read_bytes_at(whole + 0x1_0000, 1).unwrap(), [0x77]);
    unview(&mut p, "unmap flags 4", 0, 4);
    same(&mut p, "unmap flags 4");
    unview(&mut p, "unmap a placeholder", 0, 0);
    same(&mut p, "unmap a placeholder");
    assert_eq!(p.query(p.block)[4], 0x1_0000, "free, and no placeholder");
    // A view that replaced none has none to leave.
    p.block = p.call("MapViewOfFile", &[section, 2, 0, 0, 0]);
    unview(&mut p, "a plain view, preserving", 0, PRESERVE);
    same(&mut p, "a plain view, preserving");
    p.hold(0x4_0000);
    view(&mut p, "size 0", 0, 0, 0, READWRITE);
    same(&mut p, "size 0");
    view(&mut p, "copy on write", 0, 0, 0x4_0000, 8);
    same(&mut p, "copy on write");
}
