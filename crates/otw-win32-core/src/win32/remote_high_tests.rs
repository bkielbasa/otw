//! What another process asks of a 64-bit process's memory above 4 GiB
//! (#1894): the MSYS2 runtime's fork reserves and commits the child's
//! stack at 0x6_0000_0000 and writes the parent's stack and heap
//! (0x8_0000_0000) into it with WriteProcessMemory. The asked process
//! did the work with the addresses cut to 32 bits, and refused any above
//! 4 GiB (ERROR_PARTIAL_COPY), so every fork failed ("child_copy: stack
//! write copy failed ... Win32 error 299").

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::collections::{BTreeMap, BTreeSet};

use crate::kernel::memory::{GuestMemory, PageAccess};
use crate::win32::remote::{perform, Reply, Request};
use crate::win32::ApiContext;

const PAGE: u64 = 0x1000;
const STACK: u64 = 0x6_0000_0000;
const MEM_COMMIT: u32 = 0x1000;
const MEM_RESERVE: u32 = 0x2000;
const MEM_RELEASE: u32 = 0x8000;
const PAGE_READONLY: u32 = 2;
const PAGE_READWRITE: u32 = 4;
const ERROR_PARTIAL_COPY: u32 = 299;

/// An address space whose pages above 4 GiB exist once mapped, with
/// bytes of their own (none of them at the low half's addresses).
#[derive(Default)]
struct Space {
    low: BTreeMap<u32, u8>,
    high: BTreeMap<u64, u8>,
    mapped: BTreeSet<u64>,
    x64: bool,
    next: u32,
}

impl Space {
    fn new(x64: bool) -> Self {
        Self { x64, next: 0x0100_0000, ..Default::default() }
    }
}

impl GuestMemory for Space {
    fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
        Some((0..len as u32).map(|i| self.low.get(&(va + i)).copied().unwrap_or(0)).collect())
    }
    fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
        for (i, &b) in bytes.iter().enumerate() {
            self.low.insert(va + i as u32, b);
        }
        Some(())
    }
    fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
        self.write_bytes(va, &value.to_le_bytes())
    }
    fn read_bytes_at(&mut self, va: u64, len: usize) -> Option<Vec<u8>> {
        if va >> 32 == 0 {
            return self.read_bytes(va as u32, len);
        }
        (0..len as u64).map(|i| self.mapped.contains(&((va + i) & !(PAGE - 1))).then(|| self.high.get(&(va + i)).copied().unwrap_or(0))).collect()
    }
    fn write_bytes_at(&mut self, va: u64, bytes: &[u8]) -> Option<()> {
        if va >> 32 == 0 {
            return self.write_bytes(va as u32, bytes);
        }
        if (0..bytes.len() as u64).any(|i| !self.mapped.contains(&((va + i) & !(PAGE - 1)))) {
            return None;
        }
        for (i, &b) in bytes.iter().enumerate() {
            self.high.insert(va + i as u64, b);
        }
        Some(())
    }
    fn ptr_size(&self) -> u32 {
        if self.x64 { 8 } else { 4 }
    }
    fn current_tib(&self) -> u32 {
        0x7000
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
        self.mapped.extend((va & !(PAGE - 1)..va + size).step_by(PAGE as usize));
        true
    }
    fn unmap_shared(&mut self, va: u64) -> bool {
        self.mapped.retain(|&page| page < va);
        true
    }
    fn set_page_access(&mut self, _va: u64, _size: u64, _access: PageAccess) -> bool {
        true
    }
}

fn x64() -> (ApiContext, Space) {
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().x64 = true;
    (ctx, Space::new(true))
}

#[test]
fn a_64_bit_process_reserves_commits_and_is_written_above_4_gib_for_another() {
    let (ctx, mut space) = x64();
    let reserved = perform(&ctx, &mut space, Request::Alloc { address: STACK, size: 0x20_0000, kind: MEM_RESERVE, protect: PAGE_READWRITE });
    assert_eq!(reserved, Reply::Value(STACK));
    // The top of the stack committed, as the runtime's child does before
    // its parent copies the stack in.
    let top = STACK + 0x1F_0000;
    let committed = perform(&ctx, &mut space, Request::Alloc { address: top, size: 0x1_0000, kind: MEM_COMMIT, protect: PAGE_READWRITE });
    assert_eq!(committed, Reply::Value(top));
    // The parent's stack from its stack pointer to the stack's base.
    let from = STACK + 0x1F_BDF0;
    let bytes: Vec<u8> = (0..0x4210u32).map(|i| (i * 7) as u8).collect();
    assert_eq!(perform(&ctx, &mut space, Request::Write { address: from, bytes: bytes.clone() }), Reply::Value(bytes.len() as u64));
    assert_eq!(space.read_bytes_at(from, bytes.len()).as_deref(), Some(&bytes[..]));
    assert!(space.low.is_empty() || space.low.range(0x1F_BDF0..0x20_0000).next().is_none(), "nothing written at the low half");
    assert_eq!(perform(&ctx, &mut space, Request::Read { address: from, size: 16 }), Reply::Bytes(bytes[..16].to_vec()));
}

#[test]
fn a_64_bit_process_answers_queries_protects_and_frees_above_4_gib() {
    let (ctx, mut space) = x64();
    let base = STACK + 0x100_0000;
    assert_eq!(perform(&ctx, &mut space, Request::Alloc { address: base, size: 0x1_0000, kind: MEM_RESERVE | MEM_COMMIT, protect: PAGE_READWRITE }), Reply::Value(base));
    let Reply::Bytes(info) = perform(&ctx, &mut space, Request::Query { address: base + 0x10 }) else { panic!("no MEMORY_BASIC_INFORMATION") };
    let at = |offset: usize| u64::from_le_bytes(info[offset..offset + 8].try_into().unwrap());
    assert_eq!((at(0), at(8)), (base, base), "BaseAddress and AllocationBase whole");
    assert_eq!(u32::from_le_bytes(info[32..36].try_into().unwrap()), MEM_COMMIT);
    assert_eq!(perform(&ctx, &mut space, Request::Protect { address: base, size: PAGE, protect: PAGE_READONLY }), Reply::Value(u64::from(PAGE_READWRITE)));
    assert_eq!(perform(&ctx, &mut space, Request::Free { address: base, size: 0, kind: MEM_RELEASE }), Reply::Value(1));
    assert!(matches!(perform(&ctx, &mut space, Request::Write { address: base, bytes: vec![1] }), Reply::Failed(ERROR_PARTIAL_COPY)), "released");
}

#[test]
fn a_64_bit_process_refuses_writes_where_nothing_is_mapped() {
    let (ctx, mut space) = x64();
    assert_eq!(perform(&ctx, &mut space, Request::Write { address: STACK, bytes: vec![1, 2] }), Reply::Failed(ERROR_PARTIAL_COPY));
    assert_eq!(perform(&ctx, &mut space, Request::Read { address: STACK, size: 2 }), Reply::Failed(ERROR_PARTIAL_COPY));
}

#[test]
fn a_32_bit_process_has_nothing_above_4_gib() {
    let ctx = ApiContext::default();
    let mut space = Space::new(false);
    space.mapped.insert(STACK);
    assert_eq!(perform(&ctx, &mut space, Request::Write { address: STACK, bytes: vec![1] }), Reply::Failed(ERROR_PARTIAL_COPY));
    assert_eq!(perform(&ctx, &mut space, Request::Read { address: STACK, size: 1 }), Reply::Failed(ERROR_PARTIAL_COPY));
}
