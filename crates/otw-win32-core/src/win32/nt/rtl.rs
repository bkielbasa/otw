//! The run-time library's counted strings, bitmaps, interlocked lists and upper-casing.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

/// A UNICODE_STRING / ANSI_STRING: Length, MaximumLength, Buffer.
pub(super) fn read_counted(memory: &mut dyn GuestMemory, va: u32) -> (u16, u16, u32) {
    let bytes = memory.read_bytes(va, 4).unwrap_or_else(|| vec![0; 4]);
    let buffer = memory.read_ptr(va + memory.ptr_size()).unwrap_or(0) as u32;
    (u16::from_le_bytes([bytes[0], bytes[1]]), u16::from_le_bytes([bytes[2], bytes[3]]), buffer)
}

pub(super) fn write_counted(memory: &mut dyn GuestMemory, va: u32, length: u16, maximum: u16, buffer: u32) {
    let mut bytes = length.to_le_bytes().to_vec();
    bytes.extend_from_slice(&maximum.to_le_bytes());
    let _ = memory.write_bytes(va, &bytes);
    let size = memory.ptr_size();
    let _ = memory.write_ptr(va + size, buffer as u64);
}

pub(super) fn unicode_string(memory: &mut dyn GuestMemory, va: u32) -> Vec<u16> {
    let (length, _, buffer) = read_counted(memory, va);
    let bytes = memory.read_bytes(buffer, length as usize).unwrap_or_default();
    bytes.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect()
}

/// An RTL_BITMAP: its size in bits and its buffer of ULONGs.
pub(super) struct RtlBitmap {
    pub(super) size: u32,
    buffer: u32,
}

impl RtlBitmap {
    pub(super) fn read(memory: &mut dyn GuestMemory, header: u32) -> Self {
        let size = memory.read_u32(header).unwrap_or(0);
        let buffer = memory.read_ptr(header + memory.ptr_size()).unwrap_or(0) as u32;
        Self { size, buffer }
    }

    pub(super) fn get(&self, memory: &mut dyn GuestMemory, bit: u32) -> bool {
        bit < self.size && memory.read_bytes(self.buffer + bit / 8, 1).is_some_and(|b| b[0] >> (bit % 8) & 1 != 0)
    }

    /// Set or clear `count` bits from `start` (those inside the map).
    pub(super) fn fill(&self, memory: &mut dyn GuestMemory, start: u32, count: u32, set: bool) {
        let end = start.saturating_add(count).min(self.size);
        for bit in start..end {
            let at = self.buffer + bit / 8;
            let byte = memory.read_bytes(at, 1).map_or(0, |b| b[0]);
            let mask = 1u8 << (bit % 8);
            let _ = memory.write_bytes(at, &[if set { byte | mask } else { byte & !mask }]);
        }
    }

    /// The first run of `count` clear bits, looked for from `hint` on and
    /// then from the start.
    pub(super) fn find_clear(&self, memory: &mut dyn GuestMemory, count: u32, hint: u32) -> Option<u32> {
        if count == 0 {
            return Some(if hint < self.size { hint } else { 0 });
        }
        if count > self.size {
            return None;
        }
        let hint = if hint >= self.size { 0 } else { hint };
        let last = self.size - count;
        (hint..=last).chain(0..hint.min(last + 1)).find(|&start| (start..start + count).all(|bit| !self.get(memory, bit)))
    }
}

/// SLIST_HEADER: the first entry and the depth. In a 64-bit process the
/// header is 16 bytes, the entry address (shifted by four) in the second
/// half; in a 32-bit one the entry is the first pointer.
pub(super) fn slist(memory: &mut dyn GuestMemory, head: u32) -> (u32, u16) {
    if memory.ptr_size() == 8 {
        let low = memory.read_u64(head).unwrap_or(0);
        let high = memory.read_u64(head + 8).unwrap_or(0);
        ((high & !0xF) as u32, low as u16)
    } else {
        let first = memory.read_u32(head).unwrap_or(0);
        let depth = memory.read_bytes(head + 4, 2).map(|b| u16::from_le_bytes([b[0], b[1]])).unwrap_or(0);
        (first, depth)
    }
}

pub(super) fn set_slist(memory: &mut dyn GuestMemory, head: u32, first: u32, depth: u16) {
    if memory.ptr_size() == 8 {
        let low = memory.read_u64(head).unwrap_or(0);
        let sequence = ((low >> 16) + 1) & 0xFFFF_FFFF_FFFF;
        let _ = memory.write_u64(head, depth as u64 | sequence << 16);
        let _ = memory.write_u64(head + 8, (first as u64 & !0xF) | 1); // header-8 bit marks the x64 format
    } else {
        let _ = memory.write_u32(head, first);
        let _ = memory.write_bytes(head + 4, &depth.to_le_bytes());
    }
}

pub(super) fn unicode_upper(unit: u16) -> u16 {
    char::from_u32(unit as u32)
        .map(|c| {
            let mut upper = c.to_uppercase();
            if upper.len() == 1 { upper.next().unwrap_or(c) as u32 as u16 } else { unit }
        })
        .unwrap_or(unit)
}
