//! OTW_TRACE_HIGH's lines (#2375), with handlers that do what
//! FormatMessageA did (#2302) and what it does now.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::watched;
use crate::win32::{GuestMemory, GuestMemoryAt};
use std::collections::BTreeMap;

/// A 64-bit process's memory: bytes by whole address, the accesses above
/// 4 GiB counted when `counts`, and `mirror` (a high address, its length)
/// also seen at its low half as `vmem`'s window is.
#[derive(Default)]
struct Memory {
    bytes: BTreeMap<u64, u8>,
    accesses: u64,
    counts: bool,
    mirror: Option<(u64, u64)>,
}

impl Memory {
    fn counting() -> Self {
        Memory { counts: true, ..Default::default() }
    }

    /// Where `va` is kept: a low address in the mirror is the high one.
    fn place(&self, va: u64) -> u64 {
        match self.mirror {
            Some((base, length)) if va >= u64::from(base as u32) && va < u64::from(base as u32) + length => base + (va - u64::from(base as u32)),
            _ => va,
        }
    }
}

impl GuestMemory for Memory {
    fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
        let at = self.place(u64::from(va));
        (0..len as u64).map(|i| self.bytes.get(&(at + i)).copied()).collect()
    }
    fn ptr_size(&self) -> u32 {
        8
    }
    fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
        let at = self.place(u64::from(va));
        for (i, &b) in bytes.iter().enumerate() {
            self.bytes.insert(at + i as u64, b);
        }
        Some(())
    }
    fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
        self.write_bytes(va, &value.to_le_bytes())
    }
    fn read_bytes_at(&mut self, va: u64, len: usize) -> Option<Vec<u8>> {
        if va > u64::from(u32::MAX) {
            self.accesses += 1;
        }
        let at = self.place(va);
        (0..len as u64).map(|i| self.bytes.get(&at.checked_add(i)?).copied()).collect()
    }
    fn write_bytes_at(&mut self, va: u64, bytes: &[u8]) -> Option<()> {
        if va > u64::from(u32::MAX) {
            self.accesses += 1;
        }
        let at = self.place(va);
        for (i, &b) in bytes.iter().enumerate() {
            self.bytes.insert(at + i as u64, b);
        }
        Some(())
    }
    fn high_accesses(&self) -> Option<u64> {
        self.counts.then_some(self.accesses)
    }
}

/// VS Code's: the errmsg field of a heap block, its low half in
/// Code.exe's `.text`.
const FIELD: u64 = 0x109C_0046_7CC8;
const CODE: u32 = 0x0046_7CC8;

fn program(mut memory: Memory) -> Memory {
    memory.write_bytes_at(FIELD, &[0xAA; 64]).unwrap();
    memory.write_bytes(CODE, &[0x90; 64]).unwrap();
    memory.accesses = 0;
    memory
}

const ARGS: [u64; 7] = [0x1300, 0, 0x7E, 0x409, FIELD, 0, 0];

#[test]
fn a_call_that_writes_at_a_pointers_low_half_is_told() {
    // What FormatMessageA did: the pointer of its text at the low half.
    for memory in [Memory::default(), Memory::counting()] {
        let mut memory = program(memory);
        let (result, lines) = watched(&mut memory, "KERNEL32.dll!FormatMessageA", &ARGS, |m| {
            let _ = m.write_u32(ARGS[4] as u32, 0x0200_0000);
            7
        });
        assert_eq!(result, 7);
        assert_eq!(lines, ["[high] KERNEL32.dll!FormatMessageA wrote at 0x467cc8, the low half of its argument 4 (0x109c00467cc8): a pointer cut to 32 bits"]);
    }
}

#[test]
fn a_call_that_only_reads_a_pointer_cut_is_told_where_accesses_are_counted() {
    let read_cut = |m: &mut dyn GuestMemory| m.read_u32(ARGS[4] as u32);
    let mut memory = program(Memory::counting());
    let (_, lines) = watched(&mut memory, "KERNEL32.dll!GetFileAttributesW", &[FIELD], read_cut);
    assert_eq!(lines, ["[high] KERNEL32.dll!GetFileAttributesW was given 0x109c00467cc8 (argument 0) and read or wrote nothing above 4 GiB: cut, or only kept"]);
    // A memory that does not count them cannot tell.
    let mut memory = program(Memory::default());
    assert!(watched(&mut memory, "KERNEL32.dll!GetFileAttributesW", &[FIELD], read_cut).1.is_empty());
}

#[test]
fn a_call_that_takes_its_pointer_whole_has_no_line() {
    for memory in [Memory::default(), Memory::counting()] {
        let mut memory = program(memory);
        let (_, lines) = watched(&mut memory, "KERNEL32.dll!FormatMessageA", &ARGS, |m| {
            let _ = m.write_ptr_at(ARGS[4], 0x0200_0000);
        });
        assert!(lines.is_empty(), "{lines:?}");
        assert_eq!(memory.read_bytes(CODE, 4), Some(vec![0x90; 4]));
    }
}

#[test]
fn values_that_are_no_addresses_and_mirrored_pointers_have_no_line() {
    // A handle sign-extended, a 64-bit size, a pointer below 4 GiB: none
    // is an address above 4 GiB with memory behind it.
    let mut memory = program(Memory::counting());
    let (_, lines) = watched(&mut memory, "KERNEL32.dll!WriteFile", &[u64::MAX, 0x2_0000_0000, u64::from(CODE)], |m| {
        let _ = m.write_u32(CODE, 1);
    });
    assert!(lines.is_empty(), "{lines:?}");
    // A reservation's window: its low half is the same memory, and a
    // handler writing there writes where the program said.
    let mut memory = Memory { mirror: Some((0x5_0100_0000, 0x1000)), ..Memory::counting() };
    memory.write_bytes_at(0x5_0100_0000, &[0xAA; 64]).unwrap();
    let (_, lines) = watched(&mut memory, "KERNEL32.dll!ReadFile", &[0x5_0100_0010], |m| {
        let _ = m.write_u32(0x0100_0010, 1);
    });
    assert!(lines.is_empty(), "{lines:?}");
    assert_eq!(memory.read_u32_at(0x5_0100_0010), Some(1));
}

#[test]
fn each_pointer_of_a_call_has_its_own_line_once() {
    let mut memory = program(Memory::counting());
    let other = 0x7_0000_1000u64;
    memory.write_bytes_at(other, &[0; 64]).unwrap();
    memory.accesses = 0;
    let (_, lines) = watched(&mut memory, "X.dll!F", &[FIELD, other, FIELD], |m| {
        let _ = m.write_u32(CODE, 1);
    });
    assert_eq!(lines.len(), 2, "{lines:?}");
    assert!(lines[0].contains("wrote at 0x467cc8") && lines[0].contains("argument 0"), "{lines:?}");
    assert!(lines[1].contains("was given 0x700001000 (argument 1)"), "{lines:?}");
}
