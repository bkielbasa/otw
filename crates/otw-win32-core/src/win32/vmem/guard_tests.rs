//! Guard pages and stack growth (#2073), replaying what
//! `scripts/windows-oracle/stack2073.c` printed on Windows Server 2025
//! (`testdata/stack2073-x64-windows.txt`, `stack2073-x86-windows.txt`).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::win32::vmem::{self, query_high, MEM_COMMIT, MEM_RELEASE, MEM_RESERVE};
use crate::kernel::memory::PageAccess;
use std::collections::{BTreeMap, BTreeSet};

const X64: &str = include_str!("../testdata/stack2073-x64-windows.txt");
const X86: &str = include_str!("../testdata/stack2073-x86-windows.txt");
const TIB: u32 = 0x7000;
const STATUS_ACCESS_VIOLATION: u32 = 0xC000_0005;

/// An address space that keeps its bytes (the TEB's), which pages the
/// program may not touch, and which pages above 4 GiB are mapped.
#[derive(Default)]
struct Sparse {
    bytes: BTreeMap<u32, u8>,
    x64: bool,
    no_access: BTreeSet<u64>,
    high: BTreeSet<u64>,
    next: u32,
}

impl GuestMemory for Sparse {
    fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
        Some((0..len as u32).map(|i| self.bytes.get(&(va + i)).copied().unwrap_or(0)).collect())
    }
    fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
        for (i, &b) in bytes.iter().enumerate() {
            self.bytes.insert(va + i as u32, b);
        }
        Some(())
    }
    fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
        self.write_bytes(va, &value.to_le_bytes())
    }
    fn ptr_size(&self) -> u32 {
        if self.x64 { 8 } else { 4 }
    }
    fn current_tib(&self) -> u32 {
        TIB
    }
    fn map_region(&mut self, preferred: u32, size: u32) -> Option<u32> {
        let at = self.next.max(preferred);
        self.next = at + size;
        Some(at)
    }
    fn map_exact(&mut self, _va: u32, _size: u32) -> bool {
        true
    }
    fn map_shared(&mut self, va: u64, size: u64, _alias: Option<u32>) -> bool {
        self.high.extend((va..va + size).step_by(PAGE as usize));
        true
    }
    fn set_page_access(&mut self, va: u64, size: u64, access: PageAccess) -> bool {
        for page in (va & !0xFFF..va + size).step_by(PAGE as usize) {
            match access {
                PageAccess::NoAccess => self.no_access.insert(page),
                _ => self.no_access.remove(&page),
            };
        }
        true
    }
}

/// "base", "base-0x3000", "base+0x10", "0": relative to `base`.
fn rel(text: &str, base: u64) -> u64 {
    let text = text.trim_end_matches([':', ',', ']', ')', ';']);
    let hex = |s: &str| u64::from_str_radix(s.trim_start_matches("0x"), 16).unwrap_or_else(|_| panic!("{text}"));
    match text {
        "0" => 0,
        "base" => base,
        _ if text.starts_with("base-") => base - hex(&text[5..]),
        _ if text.starts_with("base+") => base + hex(&text[5..]),
        _ => hex(text),
    }
}

/// A thread's stack in a reservation of OTW's: above 4 GiB for a 64-bit
/// program (as the MSYS2 runtime's), in the low space for a 32-bit one.
struct Stack {
    ctx: ApiContext,
    memory: Sparse,
    reservation: u64,
    base: u64,
}

impl Stack {
    /// `size` bytes reserved under `base` (the reservation is at `at`),
    /// [limit, base) committed, `guards` pages under it guard pages.
    fn new(x64: bool, at: u64, size: u64, limit: u64, guards: u64) -> Self {
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().x64 = x64;
        let mut memory = Sparse { x64, next: 0x0200_0000, ..Sparse::default() };
        let mut stack = Stack { ctx, memory: Sparse::default(), reservation: at, base: at + size };
        let commit = |ctx: &ApiContext, memory: &mut Sparse, address: u64, size: u64, kind: u32, protect: u32| -> u64 {
            if x64 {
                let a = [address, size, u64::from(kind), u64::from(protect)];
                let outcome = crate::win32::nt::call(ctx, memory, "VirtualAlloc", &a).expect("VirtualAlloc");
                outcome.wide.unwrap_or(u64::from(outcome.value))
            } else {
                let a = [address as u32, size as u32, kind, protect];
                u64::from(crate::win32::xp::dispatch(ctx, memory, "VirtualAlloc", &a).expect("VirtualAlloc").value)
            }
        };
        assert_eq!(commit(&stack.ctx, &mut memory, at, size, MEM_RESERVE, 0x04), at);
        assert_ne!(commit(&stack.ctx, &mut memory, limit, stack.base - limit, MEM_COMMIT, 0x04), 0);
        if guards > 0 {
            let guard = limit - guards * PAGE as u64;
            assert_ne!(commit(&stack.ctx, &mut memory, guard, limit - guard, MEM_COMMIT, 0x104), 0);
        }
        stack.memory = memory;
        stack.set_teb(stack.base, limit, at, 0);
        stack
    }

    fn x64(&self) -> bool {
        self.memory.x64
    }

    fn set_teb(&mut self, base: u64, limit: u64, deallocation: u64, guarantee: u32) {
        let fields = if self.x64() { TEB64_FIELDS } else { TEB32_FIELDS };
        let width = if self.x64() { 8 } else { 4 };
        for (offset, value) in fields[..3].iter().zip([base, limit, deallocation]) {
            self.memory.write_bytes(TIB + offset, &value.to_le_bytes()[..width]);
        }
        self.memory.write_u32(TIB + fields[3], guarantee);
    }

    fn teb(&mut self) -> StackFields {
        stack_fields(&mut self.memory).expect("TEB")
    }

    /// The program reads `address`: Ok if it may (after the stack grew,
    /// perhaps), else the exception it gets.
    fn read(&mut self, address: u64) -> Result<(), u32> {
        let page = address & !0xFFF;
        if self.memory.no_access.contains(&page) {
            return match fault(&self.ctx, &mut self.memory, address) {
                Some(0) => {
                    assert!(!self.memory.no_access.contains(&page), "the access is made again: {page:#x}");
                    Ok(())
                }
                Some(code) => Err(code),
                None => Err(STATUS_ACCESS_VIOLATION),
            };
        }
        // Above 4 GiB a page only reserved is not mapped. (A 32-bit
        // process's reservations are mapped whole: that part is not
        // replayed there.)
        if address > u64::from(u32::MAX) && !self.memory.high.contains(&page) {
            return Err(STATUS_ACCESS_VIOLATION);
        }
        Ok(())
    }

    /// VirtualQuery at `address`: base, size, state, protection,
    /// allocation base.
    fn query(&mut self, address: u64) -> (u64, u64, u32, u32, u64) {
        if self.x64() {
            let v = query_high(&self.ctx, address).expect("in the reservation");
            (v[0], v[3], v[4] as u32, v[5] as u32, v[1])
        } else {
            let v = vmem::query(&self.ctx, &mut self.memory, address as u32);
            (u64::from(v[0]), u64::from(v[3]), v[4], v[5], u64::from(v[1]))
        }
    }

    /// Replay the lines of a round: reads (what the program saw, and
    /// StackLimit after a growth) and regions (what VirtualQuery said).
    fn replay(&mut self, lines: &[&str]) {
        let base = self.base;
        let within = |address: u64, stack: &Stack| (stack.reservation..stack.base).contains(&address);
        for line in lines {
            let words: Vec<&str> = line.split_whitespace().collect();
            if line.starts_with("  read ") {
                let at = words.iter().position(|&w| w == "at").expect("at");
                let address = rel(words[at + 1], base);
                if !within(address, self) {
                    continue;
                }
                let limit = self.teb().limit;
                let got = self.read(address);
                let rest = &words[at + 2..];
                if rest[0] == "no" {
                    assert_eq!(got, Ok(()), "{line}");
                    // (StackLimit of this stack; another's is not.)
                    let after = rel(words[words.len() - 1], base);
                    if self.teb().limit != limit || within(after, self) {
                        assert_eq!(self.teb().limit, after, "StackLimit: {line}");
                    }
                } else {
                    let code = u32::from_str_radix(rest[1].trim_start_matches("0x"), 16).expect("code");
                    if code == STATUS_ACCESS_VIOLATION && !self.x64() {
                        // (Reserved low memory reads in OTW: no guard
                        // page taken, StackLimit as it was.)
                        assert!(matches!(got, Ok(()) | Err(STATUS_ACCESS_VIOLATION)), "{line}: {got:x?}");
                        assert_eq!(self.teb().limit, limit, "{line}");
                        continue;
                    }
                    assert_eq!(got, Err(code), "{line}");
                }
            } else if line.starts_with("    [") {
                let (start, end) = (rel(&words[0][1..], base), rel(words[1], base));
                if !within(start, self) {
                    continue;
                }
                let state = match words[2] {
                    "commit" => MEM_COMMIT,
                    "reserve" => MEM_RESERVE,
                    other => panic!("{other}"),
                };
                let protect = u32::from_str_radix(words[4].trim_start_matches("0x"), 16).expect("protect");
                let allocation = rel(words[6], base);
                assert_eq!(self.query(start), (start, end - start, state, protect, allocation), "{line}");
            }
        }
    }
}

/// The lines of `text` from the one starting with `from` up to (not
/// with) the next starting with `to`.
fn section<'a>(text: &'a str, from: &str, to: &str) -> Vec<&'a str> {
    let lines: Vec<&str> = text.lines().collect();
    let start = lines.iter().position(|l| l.starts_with(from)).unwrap_or_else(|| panic!("{from}"));
    let end = lines[start + 1..].iter().position(|l| l.starts_with(to)).map_or(lines.len(), |n| start + 1 + n);
    lines[start..end].to_vec()
}

/// The value after `name` on a line of fields ("limit base-0x2000").
fn field(line: &str, name: &str, base: u64) -> u64 {
    let words: Vec<&str> = line.split_whitespace().collect();
    let at = words.iter().position(|&w| w == name).unwrap_or_else(|| panic!("{name} in {line}"));
    rel(words[at + 1], base)
}

/// Where the replayed stacks go: above 4 GiB far enough up that a
/// TEB's fields of another stack (printed relative to this one's base)
/// fit; low for a 32-bit process.
fn place(x64: bool) -> u64 {
    if x64 { 0x2000_0000_0000 } else { 0x0400_0000 }
}

/// Replay "growing a thread's own stack": guard pages under StackLimit,
/// read page by page, then past them.
fn growing(text: &str, x64: bool) {
    let lines = section(text, "growing a thread's own stack", "guard pages elsewhere");
    let at = place(x64);
    let base = at + 0x40000;
    let limit = field(lines[1], "limit", base);
    assert_eq!(field(lines[1], "dealloc", base), at);
    let mut stack = Stack::new(x64, at, 0x40000, limit, guard_pages(x64, 0));
    stack.replay(&lines[2..]);
}

#[test]
fn a_64_bit_stack_grows_through_its_guard_pages_as_on_windows() {
    growing(X64, true);
}

#[test]
fn a_32_bit_stack_grows_through_its_guard_pages_as_on_windows() {
    growing(X86, false);
}

/// Replay "guard pages elsewhere in a thread's stack": one above
/// StackLimit and one near the bottom grow the stack there too.
fn elsewhere(text: &str, x64: bool) {
    let lines = section(text, "guard pages elsewhere", "a guard page outside the stack (VirtualProtect)");
    let at = place(x64);
    let base = at + 0x100000;
    let limit = field(lines[1], "limit", base);
    let mut stack = Stack::new(x64, at, 0x100000, limit, guard_pages(x64, 0));
    let above = section(text, "  a guard page above the limit", "  a guard page committed near the bottom");
    vmem_protect(&mut stack, limit + 0x2000, 0x104);
    stack.replay(&above[1..]);
    let bottom = section(text, "  a guard page committed near the bottom", "a guard page outside the stack (VirtualProtect)");
    let page = at + 0x8000;
    commit(&mut stack, page, 0x1000, 0x104);
    stack.replay(&bottom[1..]);
}

fn vmem_protect(stack: &mut Stack, address: u64, protect: u32) {
    if stack.x64() {
        let a = [address, 0x1000, u64::from(protect), 0x100];
        crate::win32::nt::call(&stack.ctx, &mut stack.memory, "VirtualProtect", &a).expect("VirtualProtect");
    } else {
        vmem::protect(&stack.ctx, &mut stack.memory, address as u32, 0x1000, protect);
    }
}

fn commit(stack: &mut Stack, address: u64, size: u64, protect: u32) {
    if stack.x64() {
        let a = [address, size, u64::from(MEM_COMMIT), u64::from(protect)];
        crate::win32::nt::call(&stack.ctx, &mut stack.memory, "VirtualAlloc", &a).expect("VirtualAlloc");
    } else {
        let a = [address as u32, size as u32, MEM_COMMIT, protect];
        crate::win32::xp::dispatch(&stack.ctx, &mut stack.memory, "VirtualAlloc", &a).expect("VirtualAlloc");
    }
}

#[test]
fn a_guard_page_anywhere_in_a_64_bit_stack_grows_it_from_there() {
    elsewhere(X64, true);
}

#[test]
fn a_guard_page_anywhere_in_a_32_bit_stack_grows_it_from_there() {
    elsewhere(X86, false);
}

/// Replay a round of a stack the program made: 1 MiB reserved, its top
/// 64 KiB committed, a guard page under it; the TEB's fields as the
/// round's "running at" line says.
fn made(text: &str, x64: bool, round: &str) {
    let lines = section(text, &format!("round {round}"), "exit");
    let at = place(x64);
    let mut stack = Stack::new(x64, at, 0x100000, at + 0x100000 - 0x10000, 1);
    let running = lines.iter().find(|l| l.starts_with("  running at")).expect("running at");
    let base = stack.base;
    let teb = (field(running, "base", base), field(running, "limit", base), field(running, "dealloc", base));
    stack.set_teb(teb.0, teb.1, teb.2, 0);
    stack.replay(&lines[2..]);
}

#[test]
fn a_stack_a_64_bit_program_made_above_4_gib_grows_as_on_windows() {
    // Described whole, run on or not; DeallocationStack still the old
    // stack's (below it: grows; above it: STATUS_GUARD_PAGE_VIOLATION);
    // not described (STATUS_GUARD_PAGE_VIOLATION).
    for round in ["made1", "made2", "made3", "made4", "made5", "made6"] {
        made(X64, true, round);
    }
}

#[test]
fn a_stack_a_32_bit_program_made_grows_as_on_windows() {
    for round in ["made1", "made2", "made3", "made4"] {
        made(X86, false, round);
    }
}

/// Replay reading down to the end of a thread's stack (`guarantee`:
/// after SetThreadStackGuarantee(0x5000)).
fn to_the_end(text: &str, x64: bool, round: &str) {
    let lines = section(text, &format!("round {round}"), "exit");
    let at = place(x64);
    let base = at + 0x40000;
    let limit = field(lines[2], "limit", base);
    let mut stack = Stack::new(x64, at, 0x40000, limit, guard_pages(x64, 0));
    let mut rest = &lines[3..];
    if round == "guarantee" {
        // SetThreadStackGuarantee(0), (0x5000), (0x3000): the previous
        // size each time; TRUE.
        let size = 0x9000u32;
        for (asked, previous) in [(0u32, 0u32), (0x5000, 0), (0x3000, 0x5000)] {
            stack.memory.write_u32(size, asked);
            assert_eq!(set_stack_guarantee(&stack.ctx, &mut stack.memory, u64::from(size)), 1);
            assert_eq!(stack.memory.read_u32(size), Some(previous), "SetThreadStackGuarantee({asked:#x})");
        }
        assert_eq!(stack.teb().guarantee, field(lines[6], "guarantee", 0) as u32, "{}", lines[6]);
        let end = rest.iter().position(|l| l.starts_with("  read below limit:")).expect("the end");
        stack.replay(&rest[4..end]);
        rest = &rest[end..];
    }
    // "read below limit: 0x3a silent growths, then the next read at
    // limit ... (dealloc+0x1000)" and the exception's line.
    let summary: Vec<&str> = rest[0].split_whitespace().collect();
    let growths = u64::from_str_radix(summary[3].trim_start_matches("0x"), 16).expect("growths");
    let exception: Vec<&str> = rest[1].split_whitespace().collect();
    let code = u32::from_str_radix(exception[1].trim_start_matches("0x"), 16).expect("code");
    let offset = |word: &str| u64::from_str_radix(word.trim_end_matches(']').trim_start_matches("dealloc+0x"), 16).expect("offset");
    let dealloc = stack.reservation;
    let mut steps = 0;
    let got = loop {
        let address = stack.teb().limit - 8;
        match stack.read(address) {
            Ok(()) => steps += 1,
            Err(code) => break (code, address),
        }
        assert!(steps < 0x100, "no end");
    };
    assert_eq!(steps, growths, "{}", rest[0]);
    assert_eq!(got, (code, dealloc + offset(exception[3])), "{}", rest[1]);
    assert_eq!(stack.teb().limit, dealloc + offset(exception[6]), "{}", rest[1]);
    stack.replay(&rest[2..]);
}

#[test]
fn a_64_bit_stack_ends_in_a_stack_overflow_as_on_windows() {
    to_the_end(X64, true, "overflow");
    to_the_end(X64, true, "guarantee");
}

#[test]
fn a_32_bit_stack_ends_in_a_stack_overflow_as_on_windows() {
    to_the_end(X86, false, "overflow");
    to_the_end(X86, false, "guarantee");
}

/// Replay a guard page in memory that is no stack: given by
/// VirtualProtect, then committed with PAGE_GUARD.
fn outside(text: &str, x64: bool) {
    let at = place(x64);
    let lines = section(text, "a guard page outside the stack (VirtualProtect)", "a guard page outside the stack (VirtualAlloc");
    // (The thread's stack is elsewhere.)
    let mut stack = Stack::new(x64, at, 0x10000, at, 0);
    stack.set_teb(0x10_0000, 0xF_0000, 0, 0);
    vmem_protect(&mut stack, at + 0x2000, 0x104);
    stack.replay(&lines[1..]);
    let lines = section(text, "a guard page outside the stack (VirtualAlloc", "done");
    let at = place(x64) + 0x10_0000;
    let mut stack = Stack::new(x64, at, 0x10000, at + 0x8000, 1);
    stack.set_teb(0x10_0000, 0xF_0000, 0, 0);
    stack.replay(&lines[1..]);
}

#[test]
fn a_64_bit_guard_page_outside_the_stack_raises_its_exception_once() {
    outside(X64, true);
}

#[test]
fn a_32_bit_guard_page_outside_the_stack_raises_its_exception_once() {
    outside(X86, false);
}

#[test]
fn guard_pages_under_the_limit_are_three_in_64_bit_and_two_in_32_bit_processes() {
    // "thread (size 0)": [base-0x5000, base-0x2000) PAGE_GUARD under
    // StackLimit base-0x2000 (x64), [base-0x3000, base-0x1000) under
    // base-0x1000 (x86); after SetThreadStackGuarantee(0x5000) six.
    assert_eq!(guard_pages(true, 0), 3);
    assert_eq!(guard_pages(false, 0), 2);
    assert_eq!(guard_pages(true, 0x5000), 6);
    assert_eq!(guard_pages(false, 0x5000), 6);
}

#[test]
fn a_guard_page_counts_as_the_stacks_from_its_deallocation_stack_to_its_base() {
    let teb = StackFields { base: 0x10_0000, limit: 0xF_0000, deallocation: 0, guarantee: 0 };
    assert_eq!(taken(0xE_F000, teb, true), Taken::Grown { limit: 0xE_F000, guard: (0xE_C000, 0xE_F000) });
    // Above StackLimit too.
    assert_eq!(taken(0xF_8000, teb, false), Taken::Grown { limit: 0xF_8000, guard: (0xF_6000, 0xF_8000) });
    // Not at StackBase or above, nor under DeallocationStack.
    assert_eq!(taken(0x10_0000, teb, true), Taken::Violation);
    let teb = StackFields { deallocation: 0x8_0000, ..teb };
    assert_eq!(taken(0x7_F000, teb, true), Taken::Violation);
    // At the end: the page above the bottom one is StackLimit.
    assert_eq!(taken(0x8_3000, teb, true), Taken::Overflow { limit: 0x8_1000, unguard: (0x8_1000, 0x8_3000) });
    assert_eq!(taken(0x8_4000, teb, true), Taken::Grown { limit: 0x8_4000, guard: (0x8_1000, 0x8_4000) });
}

#[test]
fn a_guard_page_is_not_taken_twice() {
    let at = place(true);
    let mut stack = Stack::new(true, at, 0x10000, at + 0x8000, 1);
    stack.set_teb(0, 0, 0, 0);
    assert_eq!(fault(&stack.ctx, &mut stack.memory, at + 0x7010), Some(STATUS_GUARD_PAGE_VIOLATION));
    // Its fault again would be some other thing's (an access violation).
    assert_eq!(fault(&stack.ctx, &mut stack.memory, at + 0x7010), None);
}

#[test]
fn freeing_a_reservation_forgets_its_guard_pages() {
    let at = place(false);
    let mut stack = Stack::new(false, at, 0x10000, at + 0x8000, 2);
    assert_eq!(stack.ctx.shared.borrow().vmem.guards.len(), 2);
    assert_eq!(vmem::free(&stack.ctx, &mut stack.memory, at as u32, 0, MEM_RELEASE), Ok(()));
    assert!(stack.ctx.shared.borrow().vmem.guards.is_empty());
    assert!(stack.memory.no_access.is_empty());
}
