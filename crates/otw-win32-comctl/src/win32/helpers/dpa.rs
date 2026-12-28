//! COMCTL32's dynamic pointer arrays (DPA_*).
//!
//! An HDPA is a structure in the process's heap, which programs read
//! themselves through the documented macros: DPA_GetPtrCount is its first
//! field and DPA_GetPtrPtr its second. Behind them OTW keeps what
//! DPA_GetSize measured (cc2263.c): a structure of four pointers' size
//! (x64: 32 bytes, x86: 20) and room for 8 pointers at first, twice as many
//! each time up to 256, then 256 more.
//!
//! Not as Windows: an array keeps its room when pointers are deleted.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::{int, memory::{block, release, resize}, result};
use crate::win32::{listsort::merge_sort, ApiContext, GuestMemory, GuestMemoryAt};

const DPAS_SORTED: u32 = 0x1;
const DPAS_INSERTBEFORE: u32 = 0x2;
const DPAS_INSERTAFTER: u32 = 0x4;

const DPAM_SORTED: u32 = 0x1;
const DPAM_UNION: u32 = 0x4;
const DPAM_INTERSECT: u32 = 0x8;

const DPAMM_MERGE: u64 = 1;
const DPAMM_DELETE: u64 = 2;
const DPAMM_INSERT: u64 = 3;

/// The room for `wanted` pointers an array with room for `room`, made with
/// `grow`, gets.
pub(super) fn grown(room: u64, grow: u64, wanted: u64) -> u64 {
    let grow = grow.max(8);
    let mut step = grow;
    while step < 256 {
        step *= 2;
    }
    let mut room = room;
    while room < wanted {
        room += match room {
            0 => grow,
            room if room < step => room,
            _ => (wanted - room).div_ceil(step) * step,
        };
    }
    room
}

/// An array of pointers in the process's memory: where its structure is.
#[derive(Clone, Copy)]
pub(super) struct Array(u64);

impl Array {
    /// The structure's size: the count, the pointers, the heap, the room
    /// and what it grows by.
    fn structure(memory: &dyn GuestMemory) -> u64 {
        3 * u64::from(memory.ptr_size()) + 8
    }

    pub(super) fn create(ctx: &ApiContext, memory: &mut dyn GuestMemory, grow: i32) -> Option<Array> {
        let size = Self::structure(memory);
        let at = block(ctx, memory, size);
        if at == 0 {
            return None;
        }
        let _ = memory.write_u32_at(at + size - 4, grow.max(8) as u32);
        Some(Array(at))
    }

    /// The array an HDPA is (none for NULL).
    pub(super) fn at(at: u64) -> Option<Array> {
        (at != 0).then_some(Array(at))
    }

    pub(super) fn address(self) -> u64 {
        self.0
    }

    pub(super) fn count(self, memory: &mut dyn GuestMemory) -> i32 {
        memory.read_u32_at(self.0).map_or(0, |count| (count as i32).max(0))
    }

    fn set_count(self, memory: &mut dyn GuestMemory, count: i32) {
        let _ = memory.write_u32_at(self.0, count as u32);
    }

    fn items(self, memory: &mut dyn GuestMemory) -> u64 {
        memory.read_ptr_at(self.0 + u64::from(memory.ptr_size())).unwrap_or(0)
    }

    fn room(self, memory: &mut dyn GuestMemory) -> u64 {
        let at = self.0 + Self::structure(memory) - 8;
        memory.read_u32_at(at).unwrap_or(0).into()
    }

    fn grow_by(self, memory: &mut dyn GuestMemory) -> u32 {
        let at = self.0 + Self::structure(memory) - 4;
        memory.read_u32_at(at).unwrap_or(0)
    }

    /// Room for `wanted` pointers.
    fn make_room(self, ctx: &ApiContext, memory: &mut dyn GuestMemory, wanted: u64) -> bool {
        let room = self.room(memory);
        if wanted <= room {
            return true;
        }
        let pointer = u64::from(memory.ptr_size());
        let new = grown(room, self.grow_by(memory).into(), wanted);
        let items = self.items(memory);
        let items = resize(ctx, memory, items, new * pointer);
        if items == 0 {
            return false;
        }
        let _ = memory.write_ptr_at(self.0 + pointer, items);
        let room_at = self.0 + Self::structure(memory) - 8;
        let _ = memory.write_u32_at(room_at, new as u32);
        true
    }

    fn slot(self, memory: &mut dyn GuestMemory, index: i32) -> u64 {
        self.items(memory) + index as u64 * u64::from(memory.ptr_size())
    }

    /// The pointer at `index`, None outside the array.
    pub(super) fn get(self, memory: &mut dyn GuestMemory, index: i64) -> Option<u64> {
        let index = i32::try_from(index).ok().filter(|&index| index >= 0 && index < self.count(memory))?;
        let slot = self.slot(memory, index);
        memory.read_ptr_at(slot)
    }

    /// The pointers from `from` on moved by one place, up or down.
    fn shift(self, memory: &mut dyn GuestMemory, from: i32, up: bool) {
        let count = self.count(memory);
        if from >= count {
            return;
        }
        let pointer = u64::from(memory.ptr_size());
        let at = self.slot(memory, from);
        let bytes = memory.read_bytes_at(at, (count - from) as usize * pointer as usize).unwrap_or_default();
        let _ = memory.write_bytes_at(if up { at + pointer } else { at - pointer }, &bytes);
    }

    /// DPA_InsertPtr: at the end for a place past it, -1 for one before the
    /// start or without room.
    pub(super) fn insert(self, ctx: &ApiContext, memory: &mut dyn GuestMemory, index: i32, value: u64) -> i32 {
        let count = self.count(memory);
        if index < 0 || count == i32::MAX || !self.make_room(ctx, memory, count as u64 + 1) {
            return -1;
        }
        let index = index.min(count);
        self.shift(memory, index, true);
        let slot = self.slot(memory, index);
        let _ = memory.write_ptr_at(slot, value);
        self.set_count(memory, count + 1);
        index
    }

    /// DPA_SetPtr: past the end the array becomes so long, NULLs between.
    fn set(self, ctx: &ApiContext, memory: &mut dyn GuestMemory, index: i32, value: u64) -> bool {
        let count = self.count(memory);
        if index < 0 || index == i32::MAX || !self.make_room(ctx, memory, index as u64 + 1) {
            return false;
        }
        if index >= count {
            let end = self.slot(memory, count);
            let _ = memory.write_bytes_at(end, &vec![0; (index - count) as usize * memory.ptr_size() as usize]);
            self.set_count(memory, index + 1);
        }
        let slot = self.slot(memory, index);
        let _ = memory.write_ptr_at(slot, value);
        true
    }

    fn delete(self, memory: &mut dyn GuestMemory, index: i32) -> Option<u64> {
        let value = self.get(memory, index.into())?;
        self.shift(memory, index + 1, false);
        let count = self.count(memory);
        self.set_count(memory, count - 1);
        Some(value)
    }

    fn clear(self, ctx: &ApiContext, memory: &mut dyn GuestMemory) {
        let items = self.items(memory);
        release(ctx, items);
        let items_at = self.0 + u64::from(memory.ptr_size());
        let _ = memory.write_ptr_at(items_at, 0);
        let room_at = self.0 + Self::structure(memory) - 8;
        let _ = memory.write_u32_at(room_at, 0);
        self.set_count(memory, 0);
    }

    fn destroy(self, ctx: &ApiContext, memory: &mut dyn GuestMemory) {
        let items = self.items(memory);
        release(ctx, items);
        release(ctx, self.0);
    }

    fn all(self, memory: &mut dyn GuestMemory) -> Vec<u64> {
        let size = memory.ptr_size() as usize;
        let count = (self.count(memory) as u64).min(self.room(memory)) as usize;
        let items = self.items(memory);
        let bytes = memory.read_bytes_at(items, count * size).unwrap_or_default();
        bytes.chunks_exact(size).map(|item| item.iter().rev().fold(0, |value, &byte| value << 8 | u64::from(byte))).collect()
    }

    /// DPA_EnumCallback: each pointer until the function answers 0.
    fn each(self, memory: &mut dyn GuestMemory, function: u64, data: u64) {
        let mut index = 0;
        while let Some(value) = self.get(memory, index).filter(|_| function != 0) {
            if ask(memory, function, &[value, data]) == 0 {
                break;
            }
            index += 1;
        }
    }

    /// DPA_Sort: equal pointers keep their order.
    fn sort(self, memory: &mut dyn GuestMemory, compare: u64, data: u64) {
        let pointers = self.all(memory);
        let mut order: Vec<usize> = (0..pointers.len()).collect();
        let _ = merge_sort(&mut order, |a, b| Ok::<i32, ()>(ask(memory, compare, &[pointers[a], pointers[b], data])));
        for (index, &from) in order.iter().enumerate() {
            let slot = self.slot(memory, index as i32);
            let _ = memory.write_ptr_at(slot, pointers[from]);
        }
    }
}

/// A function of the program's that answers an `int`.
pub(super) fn ask(memory: &mut dyn GuestMemory, function: u64, args: &[u64]) -> i32 {
    int(memory.call_guest_at(function, args).unwrap_or(0))
}

/// DPA_Search(array, what, start, compare, data, options): without
/// DPAS_SORTED one after another from the start on; with it the first of
/// the equal ones in the whole array, wherever the start is, and with
/// DPAS_INSERTBEFORE or DPAS_INSERTAFTER the place of one that is not there
/// (cc2263.c "DPA_Search").
fn search(memory: &mut dyn GuestMemory, array: Array, a: &[u64]) -> i32 {
    let (what, start, compare, data, options) = (a[1], int(a[2]), a[3], a[4], a[5] as u32);
    let count = array.count(memory);
    let against =|memory: &mut dyn GuestMemory, index: i32| {
        let item = array.get(memory, index.into()).unwrap_or(0);
        ask(memory, compare, &[what, item, data])
    };
    if options & DPAS_SORTED == 0 {
        return (start.max(0)..count).find(|&index| against(memory, index) == 0).unwrap_or(-1);
    }
    let (mut low, mut high) = (0, count);
    while low < high {
        let mut middle = low + (high - low) / 2;
        match against(memory, middle) {
            0 => {
                while middle > 0 && against(memory, middle - 1) == 0 {
                    middle -= 1;
                }
                return middle;
            }
            less if less < 0 => high = middle,
            _ => low = middle + 1,
        }
    }
    if options & (DPAS_INSERTBEFORE | DPAS_INSERTAFTER) != 0 { low } else { -1 }
}

/// DPA_Merge(into, from, flags, compare, merge, data), from the ends to the
/// starts: DPAMM_MERGE for each pair of equal ones; with DPAM_UNION
/// DPAMM_INSERT for each of `from` that `into` lacks, with DPAM_INTERSECT
/// DPAMM_DELETE for each of `into` greater than what is left of `from`.
/// Without DPAM_SORTED both are sorted first. A NULL for a merge or an
/// insertion ends the comparing and is FALSE, but what is left of `from` is
/// offered for insertion once more (cc2263.c "DPA_Merge").
fn merge(ctx: &ApiContext, memory: &mut dyn GuestMemory, into: Array, from: Array, a: &[u64]) -> bool {
    let (flags, compare, merge, data) = (a[2] as u32, a[3], a[4], a[5]);
    if flags & DPAM_SORTED == 0 {
        into.sort(memory, compare, data);
        from.sort(memory, compare, data);
    }
    let tell =|memory: &mut dyn GuestMemory, message: u64, first: u64, second: u64| memory.call_guest_at(merge, &[message, first, second, data]).unwrap_or(0);
    let (mut i, mut j) = (into.count(memory) - 1, from.count(memory) - 1);
    let mut whole = true;
    while let (Some(ours), Some(theirs)) = (into.get(memory, i.into()), from.get(memory, j.into())) {
        let order = ask(memory, compare, &[ours, theirs, data]);
        if order == 0 {
            let merged = tell(memory, DPAMM_MERGE, ours, theirs);
            if merged == 0 {
                whole = false;
                break;
            }
            let slot = into.slot(memory, i);
            let _ = memory.write_ptr_at(slot, merged);
            i -= 1;
            j -= 1;
        } else if order > 0 {
            if flags & DPAM_INTERSECT != 0 {
                into.delete(memory, i);
                tell(memory, DPAMM_DELETE, ours, 0);
            }
            i -= 1;
        } else {
            if flags & DPAM_UNION != 0 {
                let new = tell(memory, DPAMM_INSERT, theirs, 0);
                if new == 0 || into.insert(ctx, memory, i + 1, new) < 0 {
                    whole = false;
                    break;
                }
            }
            j -= 1;
        }
    }
    if flags & DPAM_UNION != 0 {
        while let Some(theirs) = from.get(memory, j.into()) {
            let new = tell(memory, DPAMM_INSERT, theirs, 0);
            if new == 0 || into.insert(ctx, memory, 0, new) < 0 {
                return false;
            }
            j -= 1;
        }
    }
    whole
}

pub(super) fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &[u64]) -> Option<u64> {
    let array = Array::at(a.first().copied().unwrap_or(0));
    Some(match name {
        // (DPA_CreateEx's heap is not used on Windows either: the array is
        // on the process's.)
        "DPA_Create" | "DPA_CreateEx" => Array::create(ctx, memory, int(a[0])).map_or(0, Array::address),
        "DPA_Destroy" => {
            if let Some(array) = array {
                array.destroy(ctx, memory);
            }
            1
        }
        "DPA_Grow" => array.map_or(0, |array| u64::from(array.make_room(ctx, memory, int(a[1]).max(0) as u64))),
        "DPA_Clone" => {
            let Some(array) = array else { return Some(0) };
            let pointers = array.all(memory);
            let grow = array.grow_by(memory) as i32;
            let Some(copy) = Array::at(a[1]).or_else(|| Array::create(ctx, memory, grow)) else { return Some(0) };
            if !copy.make_room(ctx, memory, pointers.len() as u64) {
                if a[1] == 0 {
                    copy.destroy(ctx, memory);
                }
                return Some(0);
            }
            for (index, &value) in pointers.iter().enumerate() {
                let slot = copy.slot(memory, index as i32);
                let _ = memory.write_ptr_at(slot, value);
            }
            copy.set_count(memory, pointers.len() as i32);
            copy.address()
        }
        "DPA_GetPtr" => {
            // (An INT_PTR index.)
            let index = if memory.ptr_size() == 8 { a[1] as i64 } else { int(a[1]).into() };
            array.and_then(|array| array.get(memory, index)).unwrap_or(0)
        }
        "DPA_GetPtrIndex" => result(array.and_then(|array| array.all(memory).iter().position(|&value| value == a[1])).map_or(-1, |index| index as i32)),
        "DPA_InsertPtr" => result(array.map_or(-1, |array| array.insert(ctx, memory, int(a[1]), a[2]))),
        "DPA_SetPtr" => u64::from(array.is_some_and(|array| array.set(ctx, memory, int(a[1]), a[2]))),
        "DPA_DeletePtr" => array.and_then(|array| array.delete(memory, int(a[1]))).unwrap_or(0),
        "DPA_DeleteAllPtrs" => {
            if let Some(array) = array {
                array.clear(ctx, memory);
            }
            u64::from(array.is_some())
        }
        "DPA_Sort" => {
            let array = array.filter(|_| a[1] != 0);
            if let Some(array) = array {
                array.sort(memory, a[1], a[2]);
            }
            u64::from(array.is_some())
        }
        "DPA_Search" => result(array.filter(|_| a[3] != 0).map_or(-1, |array| search(memory, array, a))),
        "DPA_Merge" => match (array, Array::at(a[1])) {
            (Some(into), Some(from)) if a[3] != 0 && a[4] != 0 => u64::from(merge(ctx, memory, into, from, a)),
            _ => 0,
        },
        "DPA_EnumCallback" | "DPA_DestroyCallback" => {
            if let Some(array) = array {
                array.each(memory, a[1], a[2]);
                if name == "DPA_DestroyCallback" {
                    array.destroy(ctx, memory);
                }
            }
            0
        }
        "DPA_GetSize" => array.map_or(0, |array| Array::structure(memory) + array.room(memory) * u64::from(memory.ptr_size())),
        _ => return None,
    })
}
