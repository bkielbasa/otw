//! What the tests of the 64-bit exception handling share: recorded guest memory and a module with a handler.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::*;

/// Memory anywhere, and the guest calls made.
#[derive(Default)]
pub(super) struct Recorded {
    pub(super) bytes: std::collections::BTreeMap<u32, u8>,
    pub(super) calls: Vec<(u64, Vec<u64>)>,
    pub(super) verdict: u64,
    /// Functions that return EXCEPTION_CONTINUE_EXECUTION instead.
    pub(super) continuing: Vec<u64>,
}

impl GuestMemory for Recorded {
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
        8
    }
    fn call_guest_at(&mut self, func: u64, args: &[u64]) -> Option<u64> {
        self.calls.push((func, args.to_vec()));
        Some(if self.continuing.contains(&func) { 0xFFFF_FFFF } else { self.verdict })
    }
}

pub(super) const BASE: u64 = 0x40_0000;
/// Code above 4 GiB: JIT code, a DLL placed high in a 64-bit process
/// (#271). Its low half is code of its own (0x2345_6780), so a call
/// cut to it goes somewhere else.
pub(super) const HIGH: u64 = 0x1_2345_6780;
pub(super) const RECORD: u32 = 0x1000;
pub(super) const DC: u32 = 0x2000;
const TABLE: u32 = 0x3000;

/// A dispatcher context at `pc` (an RVA) over one scope.
pub(super) fn setup<M: GuestMemory>(memory: &mut M, pc: u32, scope: CScope, flags: u32) {
    memory.write_u32(RECORD + 4, flags).unwrap();
    memory.write_u64(DC, BASE + pc as u64).unwrap();
    memory.write_u64(DC + 8, BASE).unwrap();
    memory.write_u64(DC + 0x38, TABLE as u64).unwrap();
    memory.write_u32(DC + 0x48, 0).unwrap();
    memory.write_u32(TABLE, 1).unwrap();
    for (i, value) in [scope.begin, scope.end, scope.handler, scope.jump].into_iter().enumerate() {
        memory.write_u32(TABLE + 4 + i as u32 * 4, value).unwrap();
    }
}

/// An x64 module at `BASE` with one function (0x1000..0x1100) that
/// reserves 0x28 bytes and has a language handler at 0x1800.
pub(super) fn module_with_a_handler(memory: &mut dyn GuestMemory) {
    let base = BASE as u32;
    memory.write_bytes(base, b"MZ").unwrap();
    memory.write_u32(base + 0x3C, 0x80).unwrap();
    let pe = base + 0x80;
    memory.write_bytes(pe, b"PE\0\0").unwrap();
    memory.write_bytes(pe + 4, &0x8664u16.to_le_bytes()).unwrap();
    let optional = pe + 24;
    memory.write_bytes(optional, &0x020Bu16.to_le_bytes()).unwrap();
    memory.write_u32(optional + 56, 0x1_0000).unwrap();
    memory.write_u32(optional + 112 + 3 * 8, 0x3000).unwrap();
    memory.write_u32(optional + 112 + 3 * 8 + 4, 12).unwrap();
    for (i, value) in [0x1000u32, 0x1100, 0x2000].into_iter().enumerate() {
        memory.write_u32(base + 0x3000 + 4 * i as u32, value).unwrap();
    }
    // UNWIND_INFO: version 1 with UNW_FLAG_EHANDLER, a prologue of 4
    // bytes, one slot (sub rsp, 0x28: UWOP_ALLOC_SMALL 4), padded to
    // two; the handler's RVA.
    memory.write_bytes(base + 0x2000, &[0x09, 0x04, 0x01, 0x00, 0x04, 0x42, 0x00, 0x00]).unwrap();
    memory.write_u32(base + 0x2008, 0x1800).unwrap();
}

std::thread_local! {
    pub(super) static SHARED_TEST_CTX: core::cell::RefCell<Option<ApiContext>> = const { core::cell::RefCell::new(None) };
}
