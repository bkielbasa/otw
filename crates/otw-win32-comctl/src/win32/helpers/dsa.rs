//! COMCTL32's dynamic structure arrays (DSA_*): items of one size, kept in
//! the array itself.
//!
//! An HDSA is a structure in the process's heap whose first field programs
//! read themselves (DSA_GetItemCount). Behind it OTW keeps what DSA_GetSize
//! measured (cc2263.c "dsa"): x64 32 bytes, x86 20, and room for whole
//! multiples of what the array was made to grow by.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::{dpa::ask, int, memory::{block, release, resize}, result};
use crate::win32::{listsort::merge_sort, ApiContext, GuestMemory, GuestMemoryAt};

/// An array's fields after its count: the items, the room, an item's size
/// and what the room grows by.
#[derive(Clone, Copy)]
struct Array {
    at: u64,
    count: i32,
    items: u64,
    room: u64,
    size: u64,
    grow: u64,
}

impl Array {
    fn structure(memory: &dyn GuestMemory) -> u64 {
        if memory.ptr_size() == 8 { 32 } else { 20 }
    }

    fn create(ctx: &ApiContext, memory: &mut dyn GuestMemory, size: i32, grow: i32) -> Option<Array> {
        if size <= 0 {
            return None;
        }
        let structure = Self::structure(memory);
        let at = block(ctx, memory, structure);
        if at == 0 {
            return None;
        }
        let array = Array { at, count: 0, items: 0, room: 0, size: size as u64, grow: grow.max(1) as u64 };
        array.write(memory);
        Some(array)
    }

    fn read(memory: &mut dyn GuestMemory, at: u64) -> Option<Array> {
        if at == 0 {
            return None;
        }
        let pointer = u64::from(memory.ptr_size());
        let mut field = |n: u64| memory.read_u32_at(at + 2 * pointer + 4 * n).unwrap_or(0);
        let (room, size, grow) = (field(0).into(), field(1).into(), u64::from(field(2)).max(1));
        let count = memory.read_u32_at(at)? as i32;
        let items = memory.read_ptr_at(at + pointer)?;
        Some(Array { at, count: count.max(0), items, room, size, grow })
    }

    fn write(&self, memory: &mut dyn GuestMemory) {
        let pointer = u64::from(memory.ptr_size());
        let _ = memory.write_u32_at(self.at, self.count as u32);
        let _ = memory.write_ptr_at(self.at + pointer, self.items);
        for (n, value) in [self.room, self.size, self.grow].into_iter().enumerate() {
            let _ = memory.write_u32_at(self.at + 2 * pointer + 4 * n as u64, value as u32);
        }
    }

    /// Where item `index` is, None outside the array.
    fn item(&self, index: i32) -> Option<u64> {
        (index >= 0 && index < self.count).then(|| self.place(index))
    }

    fn place(&self, index: i32) -> u64 {
        self.items + index as u64 * self.size
    }

    fn make_room(&mut self, ctx: &ApiContext, memory: &mut dyn GuestMemory, wanted: u64) -> bool {
        if wanted <= self.room {
            return true;
        }
        let room = wanted.div_ceil(self.grow) * self.grow;
        let items = room.checked_mul(self.size).map_or(0, |size| resize(ctx, memory, self.items, size));
        if items != 0 {
            (self.items, self.room) = (items, room);
            self.write(memory);
        }
        items != 0
    }

    /// The items from `from` on moved by one place, up or down.
    fn shift(&self, memory: &mut dyn GuestMemory, from: i32, up: bool) {
        if from < self.count {
            let at = self.place(from);
            let bytes = memory.read_bytes_at(at, ((self.count - from) as u64 * self.size) as usize).unwrap_or_default();
            let _ = memory.write_bytes_at(if up { at + self.size } else { at - self.size }, &bytes);
        }
    }

    /// DSA_InsertItem: at the end for a place past it.
    fn insert(&mut self, ctx: &ApiContext, memory: &mut dyn GuestMemory, index: i32, item: u64) -> i32 {
        if index < 0 || item == 0 || self.count == i32::MAX {
            return -1;
        }
        let bytes = memory.read_bytes_at(item, self.size as usize).unwrap_or_default();
        if !self.make_room(ctx, memory, self.count as u64 + 1) {
            return -1;
        }
        let index = index.min(self.count);
        self.shift(memory, index, true);
        let _ = memory.write_bytes_at(self.place(index), &bytes);
        self.count += 1;
        self.write(memory);
        index
    }

    /// DSA_SetItem: past the end the array becomes so long, zeroes between.
    fn set(&mut self, ctx: &ApiContext, memory: &mut dyn GuestMemory, index: i32, item: u64) -> bool {
        if index < 0 || item == 0 || index == i32::MAX {
            return false;
        }
        let bytes = memory.read_bytes_at(item, self.size as usize).unwrap_or_default();
        if !self.make_room(ctx, memory, index as u64 + 1) {
            return false;
        }
        if index >= self.count {
            let between = (index - self.count) as u64 * self.size;
            let _ = memory.write_bytes_at(self.place(self.count), &vec![0; between as usize]);
            self.count = index + 1;
            self.write(memory);
        }
        let _ = memory.write_bytes_at(self.place(index), &bytes);
        true
    }

    fn clear(&mut self, ctx: &ApiContext, memory: &mut dyn GuestMemory) {
        release(ctx, self.items);
        (self.items, self.room, self.count) = (0, 0, 0);
        self.write(memory);
    }

    fn destroy(&self, ctx: &ApiContext) {
        release(ctx, self.items);
        release(ctx, self.at);
    }

    fn sort(&self, memory: &mut dyn GuestMemory, compare: u64, data: u64) {
        let mut order: Vec<usize> = (0..self.count as usize).collect();
        let _ = merge_sort(&mut order, |a, b| Ok::<i32, ()>(ask(memory, compare, &[self.place(a as i32), self.place(b as i32), data])));
        let items: Vec<Vec<u8>> = order.iter().map(|&from| memory.read_bytes_at(self.place(from as i32), self.size as usize).unwrap_or_default()).collect();
        let _ = memory.write_bytes_at(self.items, &items.concat());
    }
}

pub(super) fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &[u64]) -> Option<u64> {
    if !name.starts_with("DSA_") {
        return None;
    }
    let array = if name == "DSA_Create" { None } else { Array::read(memory, a[0]) };
    Some(match name {
        "DSA_Create" => Array::create(ctx, memory, int(a[0]), int(a[1])).map_or(0, |array| array.at),
        "DSA_Destroy" => {
            if let Some(array) = array {
                array.destroy(ctx);
            }
            1
        }
        "DSA_GetItem" => {
            // (Outside the array the program's item is left alone.)
            let found = array.and_then(|array| Some((array.item(int(a[1]))?, array.size)));
            if let Some((at, size)) = found.filter(|_| a[2] != 0) {
                let bytes = memory.read_bytes_at(at, size as usize).unwrap_or_default();
                let _ = memory.write_bytes_at(a[2], &bytes);
            }
            u64::from(found.is_some())
        }
        "DSA_GetItemPtr" => array.and_then(|array| array.item(int(a[1]))).unwrap_or(0),
        "DSA_InsertItem" => result(array.map_or(-1, |mut array| array.insert(ctx, memory, int(a[1]), a[2]))),
        "DSA_SetItem" => u64::from(array.is_some_and(|mut array| array.set(ctx, memory, int(a[1]), a[2]))),
        "DSA_DeleteItem" => {
            let Some(mut array) = array.filter(|array| array.item(int(a[1])).is_some()) else { return Some(0) };
            array.shift(memory, int(a[1]) + 1, false);
            array.count -= 1;
            array.write(memory);
            1
        }
        "DSA_DeleteAllItems" => {
            let Some(mut array) = array else { return Some(0) };
            array.clear(ctx, memory);
            1
        }
        "DSA_EnumCallback" | "DSA_DestroyCallback" => {
            // (The function may change the array: it is read again.)
            let mut index = 0;
            while let Some(item) = Array::read(memory, a[0]).and_then(|array| array.item(index)).filter(|_| a[1] != 0) {
                if ask(memory, a[1], &[item, a[2]]) == 0 {
                    break;
                }
                index += 1;
            }
            if name == "DSA_DestroyCallback" {
                if let Some(array) = Array::read(memory, a[0]) {
                    array.destroy(ctx);
                }
            }
            0
        }
        "DSA_Clone" => {
            let Some(array) = array else { return Some(0) };
            let Some(mut copy) = Array::create(ctx, memory, array.size as i32, array.grow as i32) else { return Some(0) };
            if !copy.make_room(ctx, memory, array.count as u64) {
                copy.destroy(ctx);
                return Some(0);
            }
            let bytes = memory.read_bytes_at(array.items, (array.count as u64 * array.size) as usize).unwrap_or_default();
            let _ = memory.write_bytes_at(copy.items, &bytes);
            copy.count = array.count;
            copy.write(memory);
            copy.at
        }
        "DSA_Sort" => {
            let array = array.filter(|_| a[1] != 0);
            if let Some(array) = array {
                array.sort(memory, a[1], a[2]);
            }
            u64::from(array.is_some())
        }
        "DSA_GetSize" => array.map_or(0, |array| Array::structure(memory) + array.room * array.size),
        _ => return None,
    })
}
