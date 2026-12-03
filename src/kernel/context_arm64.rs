//! The ARM64 `CONTEXT` (0x390 bytes) and `EXCEPTION_RECORD` as Windows lays
//! them out, to and from [`FullRegisters`].

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::memory::{FullRegisters, GuestMemory};

pub const CONTEXT_ARM64: u32 = 0x0040_0000;
pub const CONTEXT_SIZE: u32 = 0x390;
pub const RECORD_SIZE: u32 = 0x98;
/// CONTEXT_ARM64 | CONTROL | INTEGER | FLOATING_POINT.
pub const CONTEXT_FULL: u32 = 0x0040_0007;
pub const FP: u32 = 0x0F0;
pub const LR: u32 = 0x0F8;
pub const SP: u32 = 0x100;
pub const PC: u32 = 0x108;

/// The context's bytes for a set of ARM64 registers.
pub fn encode(full: &FullRegisters) -> Vec<u8> {
    let mut bytes = vec![0u8; CONTEXT_SIZE as usize];
    let put = |bytes: &mut Vec<u8>, at: usize, value: &[u8]| {
        bytes[at..at + value.len()].copy_from_slice(value);
    };
    put(&mut bytes, 0x000, &CONTEXT_FULL.to_le_bytes());
    put(&mut bytes, 0x004, &full.cpsr.to_le_bytes());
    for (index, value) in full.arm64_x.iter().enumerate() {
        put(&mut bytes, 0x008 + index * 8, &value.to_le_bytes());
    }
    put(&mut bytes, SP as usize, &full.arm64_sp.to_le_bytes());
    put(&mut bytes, PC as usize, &full.arm64_pc.to_le_bytes());
    for (index, reg) in full.v.iter().enumerate() {
        put(&mut bytes, 0x110 + index * 16, reg);
    }
    put(&mut bytes, 0x310, &full.fpcr.to_le_bytes());
    put(&mut bytes, 0x314, &full.fpsr.to_le_bytes());
    bytes
}

pub fn decode(bytes: &[u8]) -> FullRegisters {
    let u32_at = |at: usize| {
        bytes
            .get(at..at + 4)
            .and_then(|s| s.try_into().ok())
            .map(u32::from_le_bytes)
            .unwrap_or(0)
    };
    let u64_at = |at: usize| {
        bytes
            .get(at..at + 8)
            .and_then(|s| s.try_into().ok())
            .map(u64::from_le_bytes)
            .unwrap_or(0)
    };
    let mut full = FullRegisters::default();
    full.cpsr = u32_at(0x004);
    for (index, value) in full.arm64_x.iter_mut().enumerate() {
        *value = u64_at(0x008 + index * 8);
    }
    full.arm64_sp = u64_at(SP as usize);
    full.arm64_pc = u64_at(PC as usize);
    for (index, reg) in full.v.iter_mut().enumerate() {
        if let Some(slice) = bytes.get(0x110 + index * 16..0x120 + index * 16) {
            reg.copy_from_slice(slice);
        }
    }
    full.fpcr = u32_at(0x310);
    full.fpsr = u32_at(0x314);
    full
}

pub fn read<M: GuestMemory + ?Sized>(memory: &mut M, va: u32) -> FullRegisters {
    decode(&memory.read_bytes(va, CONTEXT_SIZE as usize).unwrap_or_else(|| vec![0; CONTEXT_SIZE as usize]))
}

pub fn write<M: GuestMemory + ?Sized>(memory: &mut M, va: u32, full: &FullRegisters) {
    let _ = memory.write_bytes(va, &encode(full));
}

pub use super::context64::record;

#[cfg(test)]
mod tests {
    use super::*;

    struct FlatMem(Vec<u8>);

    impl GuestMemory for FlatMem {
        fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
            let start = va as usize;
            self.0.get(start..start + len).map(<[u8]>::to_vec)
        }
        fn write_bytes(&mut self, va: u32, data: &[u8]) -> Option<()> {
            let start = va as usize;
            self.0.get_mut(start..start + data.len())?.copy_from_slice(data);
            Some(())
        }
        fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
            self.write_bytes(va, &value.to_le_bytes())
        }
    }

    #[test]
    fn arm64_context_layout_and_roundtrip_match_windows_abi() {
        assert_eq!(CONTEXT_SIZE, 0x390);
        assert_eq!(RECORD_SIZE, 0x98);
        assert_eq!(CONTEXT_FULL, 0x0040_0007);
        assert_eq!(FP, 0x0F0);
        assert_eq!(LR, 0x0F8);
        assert_eq!(SP, 0x100);
        assert_eq!(PC, 0x108);

        let mut full = FullRegisters::default();
        full.cpsr = 0x6000_0000;
        for i in 0..31 {
            full.arm64_x[i] = 0x1000_0000_0000_0000 + (i as u64) * 0x101;
        }
        full.arm64_sp = 0x0000_0000_07FF_E000;
        full.arm64_pc = 0x0000_0000_0040_1234;
        for i in 0..32 {
            for b in 0..16 {
                full.v[i][b] = ((i * 17 + b * 3) & 0xFF) as u8;
            }
        }
        full.fpcr = 0x0100_0000;
        full.fpsr = 0x0000_001F;

        let bytes = encode(&full);
        assert_eq!(bytes.len(), 0x390);

        let u32_at = |at: usize| u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap());
        let u64_at = |at: usize| u64::from_le_bytes(bytes[at..at + 8].try_into().unwrap());

        assert_eq!(u32_at(0x000), CONTEXT_FULL);
        assert_eq!(u32_at(0x004), full.cpsr);
        for i in 0..29 {
            assert_eq!(u64_at(0x008 + i * 8), full.arm64_x[i], "X{i}");
        }
        assert_eq!(u64_at(0x0F0), full.arm64_x[29], "Fp (X29)");
        assert_eq!(u64_at(0x0F8), full.arm64_x[30], "Lr (X30)");
        assert_eq!(u64_at(0x100), full.arm64_sp, "Sp");
        assert_eq!(u64_at(0x108), full.arm64_pc, "Pc");
        for i in 0..32 {
            assert_eq!(&bytes[0x110 + i * 16..0x120 + i * 16], &full.v[i], "V{i}");
        }
        assert_eq!(u32_at(0x310), full.fpcr, "Fpcr");
        assert_eq!(u32_at(0x314), full.fpsr, "Fpsr");
        assert!(bytes[0x318..0x390].iter().all(|&b| b == 0), "debug registers zeroed");

        let decoded = decode(&bytes);
        assert_eq!(decoded, full);
    }

    #[test]
    fn guest_memory_read_write_and_record_roundtrip() {
        let mut mem = FlatMem(vec![0u8; 0x1000]);
        let mut full = FullRegisters::default();
        full.arm64_x[0] = 0xDEAD_BEEF_CAFE_BABE;
        full.arm64_x[29] = 0x0070_FF00;
        full.arm64_x[30] = 0x0040_2000;
        full.arm64_sp = 0x0070_FE00;
        full.arm64_pc = 0x0040_1004;
        write(&mut mem, 0x100, &full);
        assert_eq!(read(&mut mem, 0x100), full);

        let rec = record(0xC000_0005, 0, 0x0040_1004, &[1, 0x1234]);
        assert_eq!(rec.len(), RECORD_SIZE as usize);
        assert_eq!(u32::from_le_bytes(rec[0..4].try_into().unwrap()), 0xC000_0005);
        assert_eq!(u64::from_le_bytes(rec[0x10..0x18].try_into().unwrap()), 0x0040_1004);
        assert_eq!(u32::from_le_bytes(rec[0x18..0x1C].try_into().unwrap()), 2);
        assert_eq!(u64::from_le_bytes(rec[0x20..0x28].try_into().unwrap()), 1);
        assert_eq!(u64::from_le_bytes(rec[0x28..0x30].try_into().unwrap()), 0x1234);
    }
}
