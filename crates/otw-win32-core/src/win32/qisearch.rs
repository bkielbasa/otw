//! SHLWAPI's QISearch (its ordinal 219 and its name): a QueryInterface
//! from a table of interface ids and the offsets of their pointers in the
//! object. Windows 11's comctl32 v6 answers its objects' QueryInterface
//! through it (#2198).
//!
//! As measured on Windows (windows-oracle `nat2198.c`'s `qisearch`
//! section, run 51809518242, Server 2025 and 2022, x86 and x64 alike;
//! replayed by `qisearch_tests`):
//!
//! - Ordinal 219 and the name `QISearch` are one function.
//! - An id in the table: S_OK, `*ppv` the object plus that entry's offset,
//!   AddRef called once on that interface (not on the object's first).
//! - IID_IUnknown, when not in the table: the first entry's offset, as if
//!   listed there; with an empty table (the terminator's offset, 0) the
//!   object itself, AddRef'd.
//! - Any other id: E_NOINTERFACE, `*ppv` NULL, nothing AddRef'd.
//! - No `ppv`: E_POINTER, nothing AddRef'd.
//!
//! A QITAB entry is an IID pointer and a DWORD offset: 16 bytes in a
//! 64-bit process (the pointer, the offset, padding), 8 in a 32-bit one.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::win32::{GuestMemory, GuestMemoryAt};

pub const S_OK: u32 = 0;
pub const E_NOINTERFACE: u32 = 0x8000_4002;
pub const E_POINTER: u32 = 0x8000_4003;
const IID_IUNKNOWN: [u8; 16] = [0, 0, 0, 0, 0, 0, 0, 0, 0xC0, 0, 0, 0, 0, 0, 0, 0x46];

fn read_ptr(memory: &mut dyn GuestMemory, va: u64) -> u64 {
    let size = memory.ptr_size() as usize;
    let bytes = memory.read_bytes_at(va, size).unwrap_or_default();
    let mut whole = [0u8; 8];
    whole[..bytes.len().min(8)].copy_from_slice(&bytes[..bytes.len().min(8)]);
    u64::from_le_bytes(whole)
}

/// QISearch(that, table, riid, ppv), each whole: the HRESULT.
pub fn qi_search(memory: &mut dyn GuestMemory, that: u64, table: u64, riid: u64, ppv: u64) -> u32 {
    if ppv == 0 {
        return E_POINTER;
    }
    let wanted = memory.read_bytes_at(riid, 16).unwrap_or_default();
    let ptr = u64::from(memory.ptr_size());
    let entry_size = ptr * 2;
    let offset_of = |memory: &mut dyn GuestMemory, entry: u64| memory.read_u32_at(table + entry * entry_size + ptr).unwrap_or(0);
    let mut found = None;
    let mut entry = 0u64;
    // (A table with no end is not read past a few thousand entries.)
    while entry < 4096 {
        let iid = read_ptr(memory, table + entry * entry_size);
        if iid == 0 {
            break;
        }
        if memory.read_bytes_at(iid, 16).unwrap_or_default() == wanted {
            found = Some(offset_of(memory, entry));
            break;
        }
        entry += 1;
    }
    if found.is_none() && wanted == IID_IUNKNOWN {
        found = Some(offset_of(memory, 0));
    }
    let Some(offset) = found else {
        let _ = write_ptr(memory, ppv, 0);
        return E_NOINTERFACE;
    };
    let interface = that.wrapping_add(u64::from(offset));
    let _ = write_ptr(memory, ppv, interface);
    // AddRef: the interface's vtable's second method.
    let _ = crate::win32::nt6::typeinfo::call_method(memory, interface, 1, &[]);
    S_OK
}

fn write_ptr(memory: &mut dyn GuestMemory, va: u64, value: u64) -> Option<()> {
    let size = memory.ptr_size() as usize;
    memory.write_bytes_at(va, &value.to_le_bytes()[..size])
}
