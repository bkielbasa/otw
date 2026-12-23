//! STATSTG: what Stat and an enumerator tell of an element, laid out for the program's pointer size.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

/// What a STATSTG says.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct Stat {
    /// Its name (None: a NULL pointer).
    pub name: Option<String>,
    pub kind: u32,
    pub size: u64,
    pub mtime: u64,
    pub ctime: u64,
    pub atime: u64,
    pub mode: u32,
    pub clsid: [u8; 16],
    pub state_bits: u32,
}

impl Stat {
    /// An element of a storage, as IEnumSTATSTG::Next gives it: a
    /// stream's size; a storage's CLSID, state bits and times.
    pub(super) fn of_element(name: &str, element: &Element) -> Stat {
        match element {
            Element::Stream(data) => Stat { name: Some(name.to_owned()), kind: STGTY_STREAM, size: data.borrow().len() as u64, ..Stat::default() },
            Element::Storage(node) => {
                let node = node.borrow();
                Stat { name: Some(name.to_owned()), kind: STGTY_STORAGE, mtime: node.mtime, ctime: node.ctime, clsid: node.clsid, state_bits: node.state_bits, ..Stat::default() }
            }
        }
    }
}

/// The size of a STATSTG: 72 bytes, 80 in a 64-bit process.
pub(super) fn stat_size(memory: &dyn GuestMemory) -> u32 {
    if memory.ptr_size() == 8 {
        80
    } else {
        72
    }
}

/// Write a STATSTG at the program's whole address (a 64-bit program's may
/// be above 4 GiB, #1689). Names are allocated with the task allocator
/// (none with STATFLAG_NONAME).
pub(super) fn write_stat(ctx: &ApiContext, memory: &mut dyn GuestMemory, out: u64, stat: &Stat, flag: u32) {
    // STATSTG: the name pointer, type, cbSize (8-aligned), mtime, ctime,
    // atime, grfMode, grfLocksSupported, clsid, grfStateBits, reserved.
    let wide_ptr = memory.ptr_size() == 8;
    let at = |offset: usize| if wide_ptr { offset + 8 } else { offset };
    let mut bytes = vec![0u8; stat_size(memory) as usize];
    if let Some(name) = stat.name.as_deref().filter(|_| flag & STATFLAG_NONAME == 0) {
        let wide: Vec<u8> = name
            .encode_utf16()
            .chain(std::iter::once(0))
            .flat_map(|u| u.to_le_bytes())
            .collect();
        let va = ctx
            .shared
            .borrow_mut()
            .heap
            .alloc(wide.len() as u32)
            .unwrap_or(0);
        if va != 0 {
            let _ = memory.write_bytes(va, &wide);
        }
        bytes[0..4].copy_from_slice(&va.to_le_bytes());
    }
    let kind_at = if wide_ptr { 8 } else { 4 };
    bytes[kind_at..kind_at + 4].copy_from_slice(&stat.kind.to_le_bytes());
    bytes[at(8)..at(16)].copy_from_slice(&stat.size.to_le_bytes());
    bytes[at(16)..at(24)].copy_from_slice(&stat.mtime.to_le_bytes());
    bytes[at(24)..at(32)].copy_from_slice(&stat.ctime.to_le_bytes());
    bytes[at(32)..at(40)].copy_from_slice(&stat.atime.to_le_bytes());
    bytes[at(40)..at(44)].copy_from_slice(&stat.mode.to_le_bytes());
    bytes[at(48)..at(64)].copy_from_slice(&stat.clsid);
    bytes[at(64)..at(68)].copy_from_slice(&stat.state_bits.to_le_bytes());
    let _ = memory.write_bytes_at(out, &bytes);
}
