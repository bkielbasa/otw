//! PackDDElParam, UnpackDDElParam, ReuseDDElParam and FreeDDElParam
//! (#2261), as Windows answered `gui2261.c` (smallapi/testdata/
//! gui2261-windows-x64.txt, and the x86 run for the sizes):
//!
//! - WM_DDE_ACK, WM_DDE_ADVISE, WM_DDE_DATA and WM_DDE_POKE carry two
//!   pointer-sized values, which do not fit an lParam: PackDDElParam
//!   puts them in a block of global memory (two pointers long) and the
//!   lParam is its handle. UnpackDDElParam reads them from it (FALSE
//!   and both 0 for an lParam of 0), ReuseDDElParam writes new ones
//!   into the same block, FreeDDElParam frees it.
//! - WM_DDE_EXECUTE's lParam is its high value alone (the low one
//!   unpacks as 0).
//! - Every other message's lParam is the two as words: the low and the
//!   high word.
//! - FreeDDElParam is TRUE for every message, also for an lParam of 0.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::win32::{ApiContext, GuestMemory};

const WM_DDE_ADVISE: u32 = 0x03E2;
const WM_DDE_ACK: u32 = 0x03E4;
const WM_DDE_DATA: u32 = 0x03E5;
const WM_DDE_POKE: u32 = 0x03E7;
const WM_DDE_EXECUTE: u32 = 0x03E8;

/// How a DDE message's lParam holds its two values.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Form {
    /// In a block of global memory, whose handle the lParam is.
    Memory,
    /// The high value alone.
    High,
    /// The low and the high word.
    Words,
}

pub fn form(message: u32) -> Form {
    match message {
        WM_DDE_ACK | WM_DDE_ADVISE | WM_DDE_DATA | WM_DDE_POKE => Form::Memory,
        WM_DDE_EXECUTE => Form::High,
        _ => Form::Words,
    }
}

fn kernel(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u32]) -> u32 {
    let import = crate::kernel::pe::ImportName::ByName(name.into());
    crate::win32::dispatch_with_memory(ctx, memory, "KERNEL32.dll", &import, args, 0).map_or(0, |o| o.value)
}

fn write_pair(memory: &mut dyn GuestMemory, at: u64, low: u64, high: u64) {
    let size = memory.ptr_size() as usize;
    let mut bytes = low.to_le_bytes()[..size].to_vec();
    bytes.extend_from_slice(&high.to_le_bytes()[..size]);
    let _ = memory.write_bytes_at(at, &bytes);
}

/// PackDDElParam(message, low, high): the lParam.
pub fn pack(ctx: &ApiContext, memory: &mut dyn GuestMemory, message: u32, low: u64, high: u64) -> u64 {
    match form(message) {
        Form::Memory => {
            // (GMEM_FIXED: the handle is the block.)
            let size = 2 * memory.ptr_size();
            let block = kernel(ctx, memory, "GlobalAlloc", &[0, size]);
            if block != 0 {
                write_pair(memory, u64::from(block), low, high);
            }
            u64::from(block)
        }
        Form::High => high,
        // (An lParam is a LONG widened.)
        Form::Words => ((low & 0xFFFF) | (high & 0xFFFF) << 16) as u32 as i32 as i64 as u64,
    }
}

/// UnpackDDElParam(message, lParam): the low and the high value; None
/// for a packed message without its block.
pub fn unpack(memory: &mut dyn GuestMemory, message: u32, lparam: u64) -> Option<(u64, u64)> {
    match form(message) {
        Form::Memory => {
            if lparam == 0 {
                return None;
            }
            let size = memory.ptr_size() as usize;
            let bytes = memory.read_bytes_at(lparam, 2 * size)?;
            let value = |part: &[u8]| part.iter().rev().fold(0u64, |v, &b| v << 8 | u64::from(b));
            Some((value(&bytes[..size]), value(&bytes[size..])))
        }
        Form::High => Some((0, lparam)),
        Form::Words => Some((lparam & 0xFFFF, (lparam >> 16) & 0xFFFF)),
    }
}

/// FreeDDElParam(message, lParam).
pub fn free(ctx: &ApiContext, memory: &mut dyn GuestMemory, message: u32, lparam: u64) {
    if form(message) == Form::Memory && lparam != 0 {
        if let Ok(block) = u32::try_from(lparam) {
            kernel(ctx, memory, "GlobalFree", &[block]);
        }
    }
}

/// ReuseDDElParam(lParam, message it came with, message it goes with,
/// low, high): the lParam to send.
pub fn reuse(ctx: &ApiContext, memory: &mut dyn GuestMemory, lparam: u64, came: u32, goes: u32, low: u64, high: u64) -> u64 {
    if form(came) == Form::Memory && form(goes) == Form::Memory && lparam != 0 {
        write_pair(memory, lparam, low, high);
        return lparam;
    }
    free(ctx, memory, came, lparam);
    pack(ctx, memory, goes, low, high)
}
