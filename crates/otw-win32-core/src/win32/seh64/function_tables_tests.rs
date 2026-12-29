//! The tables a program adds for generated code (#2707), as Windows looks
//! them up (`scripts/windows-oracle/ftable2707.c`). x64 only: a 32-bit
//! program has none of these functions.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::*;
use super::test_support::*;

const BASE: u64 = 0x10_0000;
const A: u64 = 0x5_0000;
const B: u64 = 0x5_1000;
const HANDLE: u64 = 0x5_2000;

struct Probe {
    ctx: ApiContext,
    memory: Recorded,
    lines: Vec<String>,
}

impl Probe {
    fn new() -> Probe {
        Probe { ctx: ApiContext::default(), memory: Recorded::default(), lines: Vec::new() }
    }

    fn call(&mut self, name: &str, args: &[u64]) -> u32 {
        crate::win32::nt::call(&self.ctx, &mut self.memory, name, args).expect(name).value
    }

    /// `count` entries of 0x80 bytes from `first`, 0x100 apart.
    fn fill(&mut self, table: u64, count: u32, first: u32) {
        for i in 0..count {
            let begin = first + i * 0x100;
            for (field, value) in [begin, begin + 0x80, 0x8000].into_iter().enumerate() {
                self.memory.write_u32(table as u32 + i * 12 + 4 * field as u32, value).unwrap();
            }
        }
    }

    fn add_growable(&mut self, table: u64, count: u64, limit: u64) -> (u32, u64) {
        self.memory.write_bytes(HANDLE as u32, &[0; 8]).unwrap();
        let status = self.call("RtlAddGrowableFunctionTable", &[HANDLE, table, count, 8, BASE, BASE + limit]);
        (status, self.memory.read_u64(HANDLE as u32).unwrap())
    }

    fn find(&mut self, what: &str, rva: u64) {
        let found = match lookup(&self.ctx, &mut self.memory, BASE + rva) {
            None => "none".to_string(),
            Some((base, at)) => format!("A{} base={}", (at - A) / 12, if base == BASE { "base" } else { "other" }),
        };
        self.lines.push(format!("{what}: {rva:05x} {found}"));
    }

    fn say(&mut self, what: &str, value: u32) {
        self.lines.push(format!("{what}: {value}"));
    }
}

#[test]
fn added_tables_are_found_until_deleted_as_on_windows() {
    let mut p = Probe::new();
    let plain = [A, 3, BASE];
    p.fill(A, 3, 0x1000);
    p.find("plain before", 0x1010);
    let added = p.call("RtlAddFunctionTable", &plain);
    p.say("plain add", added);
    p.find("plain", 0x1010);
    p.find("plain", 0x1090);
    p.find("plain", 0x1210);
    let deleted = p.call("RtlDeleteFunctionTable", &[A]);
    p.say("plain delete", deleted);
    p.find("plain deleted", 0x1010);
    let deleted = p.call("RtlDeleteFunctionTable", &[A]);
    p.say("plain delete again", deleted);
    let deleted = p.call("RtlDeleteFunctionTable", &[B]);
    p.say("never added delete", deleted);

    let added = [p.call("RtlAddFunctionTable", &plain), p.call("RtlAddFunctionTable", &plain)];
    p.lines.push(format!("twice add: {} {}", added[0], added[1]));
    let deleted = p.call("RtlDeleteFunctionTable", &[A]);
    p.say("twice delete", deleted);
    p.find("twice deleted once", 0x1010);
    let deleted = p.call("RtlDeleteFunctionTable", &[A]);
    p.say("twice delete again", deleted);
    p.find("twice deleted twice", 0x1010);

    p.fill(A, 5, 0x2000);
    let (status, handle) = p.add_growable(A, 2, 0x2380);
    p.lines.push(format!("growable add: {status:08x} handle={}", if handle != 0 { "set" } else { "null" }));
    p.find("growable of 2", 0x2110);
    p.find("growable of 2", 0x2210);
    p.call("RtlGrowFunctionTable", &[handle, 4]);
    p.find("grown to 4", 0x2210);
    p.find("grown to 4", 0x2310);
    p.call("RtlGrowFunctionTable", &[handle, 5]);
    p.find("entry past the range", 0x2410);
    let deleted = p.call("RtlDeleteFunctionTable", &[A]);
    p.say("growable by RtlDeleteFunctionTable(table)", deleted);
    p.find("after it", 0x2010);

    let (_, handle) = p.add_growable(A, 4, 0x8000);
    p.call("RtlGrowFunctionTable", &[handle, 2]);
    p.find("grown from 4 to 2", 0x2110);
    p.find("grown from 4 to 2", 0x2210);
    p.call("RtlDeleteGrowableFunctionTable", &[handle]);
    p.find("growable deleted", 0x2010);

    // (The two calls Windows answers with an exception change nothing here.)
    let windows: Vec<&str> =
        include_str!("../testdata/ftable2707-windows.txt").lines().filter(|l| !l.starts_with('#') && !l.contains("raised")).collect();
    assert_eq!(p.lines, windows);
}

#[test]
fn a_deleted_tables_memory_used_again_covers_nothing() {
    // .NET 11: a table's replaced by a longer one, its memory freed. What is
    // written there next looked like an entry over KERNELBASE's
    // RaiseException, and no handler of the program's was called.
    let mut p = Probe::new();
    p.fill(A, 3, 0x3000);
    let (_, first) = p.add_growable(A, 3, 0x8000);
    p.fill(B, 1, 0x9000);
    let (_, second) = p.add_growable(B, 1, 0x1_0000);
    p.call("RtlDeleteGrowableFunctionTable", &[first]);
    for (field, value) in [0u32, u32::MAX, 0x8000].into_iter().enumerate() {
        p.memory.write_u32(A as u32 + 4 * field as u32, value).unwrap();
    }
    assert_eq!(lookup(&p.ctx, &mut p.memory, 0xFFF2_7FE0), None);
    assert_eq!(lookup(&p.ctx, &mut p.memory, BASE + 0x3010), None);
    // The other table keeps its handle, and the next one has its own.
    p.fill(B, 2, 0x9000);
    p.call("RtlGrowFunctionTable", &[second, 2]);
    assert_eq!(lookup(&p.ctx, &mut p.memory, BASE + 0x9110), Some((BASE, B + 12)));
    let (_, third) = p.add_growable(A, 1, 0x8000);
    assert!(third != first && third != second);
}

#[test]
fn a_growable_table_covers_no_address_past_its_range() {
    let mut p = Probe::new();
    for (field, value) in [0u32, u32::MAX, 0x8000].into_iter().enumerate() {
        p.memory.write_u32(A as u32 + 4 * field as u32, value).unwrap();
    }
    p.add_growable(A, 1, 0x8_0000);
    assert_eq!(lookup(&p.ctx, &mut p.memory, BASE + 0x7_FFFF), Some((BASE, A)));
    assert_eq!(lookup(&p.ctx, &mut p.memory, BASE + 0x8_0000), None);
    assert_eq!(lookup(&p.ctx, &mut p.memory, 0xFFF2_7FE0), None);
}
