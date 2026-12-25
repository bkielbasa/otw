//! The run-time library's counted strings, bitmaps, interlocked lists and upper-casing.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

/// A UNICODE_STRING / ANSI_STRING: Length, MaximumLength, Buffer.
/// The structure and its buffer at whole addresses: the MSYS2 runtime's
/// are above 4 GiB (#1919).
pub(super) fn read_counted(memory: &mut dyn GuestMemory, va: u64) -> (u16, u16, u64) {
    let bytes = memory.read_bytes_at(va, 4).unwrap_or_else(|| vec![0; 4]);
    let buffer = memory.read_ptr_at(va + u64::from(memory.ptr_size())).unwrap_or(0);
    (u16::from_le_bytes([bytes[0], bytes[1]]), u16::from_le_bytes([bytes[2], bytes[3]]), buffer)
}

pub(super) fn write_counted(memory: &mut dyn GuestMemory, va: u64, length: u16, maximum: u16, buffer: u64) {
    let mut bytes = length.to_le_bytes().to_vec();
    bytes.extend_from_slice(&maximum.to_le_bytes());
    let _ = memory.write_bytes_at(va, &bytes);
    let size = u64::from(memory.ptr_size());
    let _ = memory.write_ptr_at(va + size, buffer);
}

pub(super) fn unicode_string(memory: &mut dyn GuestMemory, va: u64) -> Vec<u16> {
    let (length, _, buffer) = read_counted(memory, va);
    let bytes = memory.read_bytes_at(buffer, length as usize).unwrap_or_default();
    bytes.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect()
}

/// An RTL_BITMAP: its size in bits and its buffer of ULONGs. The header
/// and the buffer whole: a 64-bit program's may be above 4 GiB (#2007).
pub(super) struct RtlBitmap {
    pub(super) size: u32,
    buffer: u64,
}

impl RtlBitmap {
    pub(super) fn read(memory: &mut dyn GuestMemory, header: u64) -> Self {
        let size = memory.read_u32_at(header).unwrap_or(0);
        let buffer = memory.read_ptr_at(header + u64::from(memory.ptr_size())).unwrap_or(0);
        Self { size, buffer }
    }

    pub(super) fn get(&self, memory: &mut dyn GuestMemory, bit: u32) -> bool {
        bit < self.size && memory.read_bytes_at(self.buffer + u64::from(bit / 8), 1).is_some_and(|b| b[0] >> (bit % 8) & 1 != 0)
    }

    /// Set or clear `count` bits from `start` (those inside the map).
    pub(super) fn fill(&self, memory: &mut dyn GuestMemory, start: u32, count: u32, set: bool) {
        let end = start.saturating_add(count).min(self.size);
        for bit in start..end {
            let at = self.buffer + u64::from(bit / 8);
            let byte = memory.read_bytes_at(at, 1).map_or(0, |b| b[0]);
            let mask = 1u8 << (bit % 8);
            let _ = memory.write_bytes_at(at, &[if set { byte | mask } else { byte & !mask }]);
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
/// half; in a 32-bit one the entry is the first pointer. The header and
/// its entries whole: a 64-bit program's may be above 4 GiB (#1963).
pub(super) fn slist(memory: &mut dyn GuestMemory, head: u64) -> (u64, u16) {
    if memory.ptr_size() == 8 {
        let low = memory.read_u64_at(head).unwrap_or(0);
        let high = memory.read_u64_at(head + 8).unwrap_or(0);
        (high & !0xF, low as u16)
    } else {
        let first = memory.read_u32_at(head).unwrap_or(0);
        let depth = memory.read_u16_at(head + 4).unwrap_or(0);
        (u64::from(first), depth)
    }
}

pub(super) fn set_slist(memory: &mut dyn GuestMemory, head: u64, first: u64, depth: u16) {
    if memory.ptr_size() == 8 {
        let low = memory.read_u64_at(head).unwrap_or(0);
        let sequence = ((low >> 16) + 1) & 0xFFFF_FFFF_FFFF;
        let _ = memory.write_u64_at(head, depth as u64 | sequence << 16);
        let _ = memory.write_u64_at(head + 8, (first & !0xF) | 1); // header-8 bit marks the x64 format
    } else {
        let _ = memory.write_u32_at(head, first as u32);
        let _ = memory.write_bytes_at(head + 4, &depth.to_le_bytes());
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

/// RtlNtStatusToDosError's Win32 error of every status Windows maps
/// (#2131): Windows Server 2025's answers for 0x0..=0x400,
/// 0x40000000..=0x40000100, 0x80000000..=0x80000100 and
/// 0xC0000000..=0xC0000800, those that are not ERROR_MR_MID_NOT_FOUND
/// (`scripts/windows-oracle/pipe2131.c status`), one `status XXXXXXXX -> N`
/// line each, in order.
const STATUS_DOS_ERRORS: &str = include_str!("status-dos-windows.txt");

/// RtlNtStatusToDosError's (and LsaNtStatusToWinError's) Win32 error of
/// an NTSTATUS, as measured (`pipe2131.c status`, #2131): a status with
/// the customer bit, itself; FACILITY_NTWIN32 (0x8007xxxx, 0xC007xxxx)
/// and 0xC001xxxx statuses, the Win32 error in their low word (libuv
/// keeps a ReadFile that failed at once as 0xC0070000 | error and turns
/// it back so); the rest from Windows' table; a status with none,
/// ERROR_MR_MID_NOT_FOUND (317).
pub fn dos_error(status: u32) -> u32 {
    if status & 0x2000_0000 != 0 {
        return status;
    }
    if matches!(status >> 16, 0x8007 | 0xC007 | 0xC001) {
        return status & 0xFFFF;
    }
    STATUS_DOS_ERRORS
        .lines()
        .find_map(|line| {
            let (from, to) = line.strip_prefix("status ")?.split_once(" -> ")?;
            (u32::from_str_radix(from, 16).ok()? == status).then(|| to.parse().ok()).flatten()
        })
        .unwrap_or(317)
}
