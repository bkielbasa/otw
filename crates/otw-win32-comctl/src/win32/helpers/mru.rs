//! COMCTL32's most recently used lists: texts or bytes kept in a registry
//! key, a value named by a letter for each and `MRUList`, the letters from
//! the newest to the oldest.
//!
//! As measured (cc2263.c "mru" and "more"):
//!
//! - MRUINFO's size is not looked at; a list without a key or a subkey is
//!   none.
//! - A new item takes the first free letter, in a full list the oldest's.
//!   One that is there moves to the front, its value as it was. Texts are
//!   compared without case, bytes by their length and all, unless the
//!   program brings a function: it is asked in the letters' order, in an A
//!   list with texts in the code page.
//! - EnumMRUList gives how many items there are for an item below 0 or
//!   without a buffer; a text's whole length even if the buffer is shorter,
//!   but only the bytes copied.
//! - With MRU_CACHEWRITE an order changed by an old item or a deletion is
//!   written by FreeMRUList; a new item writes at once.
//! - Letters of MRUList past the list's room, written twice or without a
//!   value are left out; an MRUList longer than the room is no list.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::collections::HashMap;

use super::{api, dpa::ask, int, memory::{block, release}, result};
use crate::win32::{read_cstr_at, unicode, x64::{Layout, View, F}, ApiContext, GuestMemory, GuestMemoryAt};

const MRU_BINARY: u32 = 1;
const MRU_CACHEWRITE: u32 = 2;

const REG_SZ: u32 = 1;
const REG_BINARY: u32 = 3;
/// KEY_READ and KEY_WRITE.
const ACCESS: u32 = 0x2_001F;

/// MRUINFO: cbSize, uMax, fFlags, hKey, lpszSubKey, lpfnCompare.
const MRUINFO: Layout = Layout::new(&[F::D, F::D, F::D, F::P, F::P, F::P]);

/// The most items a list keeps, 'a' to '}': one with room for 30 had 29
/// (cc2263.c "mru", "28 more, room 30"; no larger room was tried).
const MOST: u32 = 29;

/// An open list.
#[derive(Clone, Debug, Default)]
struct List {
    key: u32,
    flags: u32,
    /// The program's compare function (0: none).
    compare: u64,
    /// CreateMRUListW made it: what the compare function is given.
    wide: bool,
    /// The items by letter, a text as UTF-16 with its NUL. None: free, or
    /// a NULL text.
    items: Vec<Option<Vec<u8>>>,
    /// The letters, the newest first.
    order: Vec<usize>,
    /// The order is not in the registry yet.
    unwritten: bool,
}

/// A process's lists by handle, an address in its heap.
#[derive(Default)]
pub(super) struct Lists(HashMap<u32, List>);

fn letter(slot: usize) -> u16 {
    (usize::from(b'a') + slot) as u16
}

fn wide_bytes(units: &[u16]) -> Vec<u8> {
    units.iter().copied().chain(Some(0)).flat_map(u16::to_le_bytes).collect()
}

fn units(bytes: &[u8]) -> Vec<u16> {
    let units = bytes.chunks_exact(2).map(|unit| u16::from_le_bytes([unit[0], unit[1]]));
    units.take_while(|&unit| unit != 0).collect()
}

/// A text argument as a list keeps it.
fn text(memory: &mut dyn GuestMemory, at: u64, wide: bool) -> Option<Vec<u8>> {
    (at != 0).then(|| wide_bytes(&if wide { unicode::read_wstr_at(memory, at) } else { unicode::cp_to_wide(unicode::ACP, &read_cstr_at(memory, at)) }))
}

/// `bytes` in a block of OTW's own while `f` runs with its address.
fn with_bytes<R>(ctx: &ApiContext, memory: &mut dyn GuestMemory, bytes: &[u8], f: impl FnOnce(&mut dyn GuestMemory, u32) -> R) -> Option<R> {
    let at = block(ctx, memory, bytes.len() as u64);
    let low = u32::try_from(at).ok().filter(|&at| at != 0)?;
    let _ = memory.write_bytes(low, bytes);
    let value = f(memory, low);
    release(ctx, at);
    Some(value)
}

fn read_value(ctx: &ApiContext, memory: &mut dyn GuestMemory, key: u32, name: &[u16]) -> Option<Vec<u8>> {
    let mut start = vec![0; 8];
    start.extend(wide_bytes(name));
    with_bytes(ctx, memory, &start, |memory, at| {
        let query = |memory: &mut dyn GuestMemory, data: u32| api(ctx, memory, "ADVAPI32.dll", "RegQueryValueExW", &[key, at + 8, 0, 0, data, at]) == 0;
        if !query(memory, 0) {
            return None;
        }
        let size = memory.read_u32(at)?;
        with_bytes(ctx, memory, &vec![0; size as usize], |memory, data| if query(memory, data) { memory.read_bytes(data, size as usize) } else { None })?
    })?
}

fn write_value(ctx: &ApiContext, memory: &mut dyn GuestMemory, key: u32, name: &[u16], kind: u32, data: &[u8]) {
    let name = wide_bytes(name);
    let size = data.len() as u32;
    let both = [&name[..], data].concat();
    with_bytes(ctx, memory, &both, |memory, at| api(ctx, memory, "ADVAPI32.dll", "RegSetValueExW", &[key, at, 0, kind, at + name.len() as u32, size]));
}

const ORDER: [u16; 7] = [b'M' as u16, b'R' as u16, b'U' as u16, b'L' as u16, b'i' as u16, b's' as u16, b't' as u16];

impl List {
    fn binary(&self) -> bool {
        self.flags & MRU_BINARY != 0
    }

    /// What the key holds of a list with `room` items' room.
    fn read(&mut self, ctx: &ApiContext, memory: &mut dyn GuestMemory, room: usize) {
        self.items = vec![None; room];
        let letters = read_value(ctx, memory, self.key, &ORDER).map(|bytes| units(&bytes)).unwrap_or_default();
        if letters.len() > room {
            return;
        }
        for unit in letters {
            let lower = unicode::case_map(unit, false);
            let slot = usize::from(lower).wrapping_sub(usize::from(b'a'));
            if slot >= room || self.order.contains(&slot) {
                continue;
            }
            if let Some(mut data) = read_value(ctx, memory, self.key, &[letter(slot)]) {
                if !self.binary() {
                    data = wide_bytes(&units(&data));
                }
                self.items[slot] = Some(data);
                self.order.push(slot);
            }
        }
    }

    fn write_order(&mut self, ctx: &ApiContext, memory: &mut dyn GuestMemory) {
        let letters: Vec<u16> = self.order.iter().map(|&slot| letter(slot)).collect();
        write_value(ctx, memory, self.key, &ORDER, REG_SZ, &wide_bytes(&letters));
        self.unwritten = false;
    }

    /// An order changed, no new item with it.
    fn reordered(&mut self, ctx: &ApiContext, memory: &mut dyn GuestMemory) {
        if self.flags & MRU_CACHEWRITE != 0 {
            self.unwritten = true;
        } else {
            self.write_order(ctx, memory);
        }
    }

    /// Whether `new` is the item `kept`.
    fn same(&self, ctx: &ApiContext, memory: &mut dyn GuestMemory, new: &[u8], kept: &[u8]) -> bool {
        if self.compare == 0 {
            if self.binary() {
                return new == kept;
            }
            let (new, kept) = (units(new), units(kept));
            let fold = |&unit: &u16| unicode::case_map(unit, false);
            return new.iter().map(fold).eq(kept.iter().map(fold));
        }
        let given = |bytes: &[u8]| {
            if self.binary() || self.wide {
                return bytes.to_vec();
            }
            let mut text = unicode::wide_to_cp(unicode::ACP, &units(bytes));
            text.push(0);
            text
        };
        let answer = with_bytes(ctx, memory, &given(new), |memory, a| {
            with_bytes(ctx, memory, &given(kept), |memory, b| {
                let mut args = vec![u64::from(a), u64::from(b)];
                if self.binary() {
                    args.push(new.len().min(kept.len()) as u64);
                }
                ask(memory, self.compare, &args)
            })
        });
        answer.flatten() == Some(0)
    }

    /// The letter of `new`, None when the list has no such item.
    fn find(&self, ctx: &ApiContext, memory: &mut dyn GuestMemory, new: &[u8]) -> Option<usize> {
        (0..self.items.len()).find(|slot| self.order.contains(slot) && self.items[*slot].as_ref().is_some_and(|kept| self.same(ctx, memory, new, kept)))
    }

    fn position(&self, slot: usize) -> Option<usize> {
        self.order.iter().position(|&other| other == slot)
    }

    /// `new` put at the front: its letter.
    fn add(&mut self, ctx: &ApiContext, memory: &mut dyn GuestMemory, new: Option<Vec<u8>>) -> i32 {
        let found = new.as_ref().and_then(|new| self.find(ctx, memory, new));
        if let Some(slot) = found {
            self.order.retain(|&other| other != slot);
            self.order.insert(0, slot);
            self.reordered(ctx, memory);
            return slot as i32;
        }
        let free = (0..self.items.len()).find(|slot| !self.order.contains(slot));
        let Some(slot) = free.or_else(|| self.order.pop()) else { return -1 };
        if let Some(data) = &new {
            write_value(ctx, memory, self.key, &[letter(slot)], if self.binary() { REG_BINARY } else { REG_SZ }, data);
        }
        self.items[slot] = new;
        self.order.insert(0, slot);
        self.write_order(ctx, memory);
        slot as i32
    }

    /// EnumMRUList(list, item, buffer, its characters or bytes).
    fn give(&self, memory: &mut dyn GuestMemory, index: i32, buffer: u64, room: u32, wide: bool) -> i32 {
        if index < 0 || buffer == 0 {
            return self.order.len() as i32;
        }
        let Some(item) = self.order.get(index as usize).and_then(|&slot| self.items[slot].as_ref()) else { return -1 };
        let room = room as usize;
        if self.binary() {
            let copied = item.len().min(room);
            let _ = memory.write_bytes_at(buffer, &item[..copied]);
            return copied as i32;
        }
        let mut bytes = units(item);
        let unit = if wide { 2 } else { 1 };
        let mut text: Vec<u8> = if wide { bytes.drain(..).flat_map(u16::to_le_bytes).collect() } else { unicode::wide_to_cp(unicode::ACP, &bytes) };
        let length = text.len() / unit;
        if room > 0 {
            text.truncate((room - 1).min(length) * unit);
            text.extend(&[0, 0][..unit]);
            let _ = memory.write_bytes_at(buffer, &text);
        }
        length as i32
    }
}

fn create(ctx: &ApiContext, memory: &mut dyn GuestMemory, info: u64, wide: bool) -> u32 {
    if info == 0 {
        return 0;
    }
    let info = View::new_at(memory, &MRUINFO, info);
    let room = info.get32(memory, 1).min(MOST) as usize;
    let (flags, root, compare) = (info.get32(memory, 2), info.get32(memory, 3), info.get(memory, 5));
    let subkey_at = info.get(memory, 4);
    let Some(subkey) = text(memory, subkey_at, wide).filter(|_| root != 0) else { return 0 };
    let both = [&[0; 8][..], &subkey].concat();
    let key = with_bytes(ctx, memory, &both, |memory, at| {
        let status = api(ctx, memory, "ADVAPI32.dll", "RegCreateKeyExW", &[root, at + 8, 0, 0, 0, ACCESS, 0, at, 0]);
        if status == 0 { memory.read_u32(at) } else { None }
    });
    let Some(key) = key.flatten() else { return 0 };
    let handle = block(ctx, memory, 16) as u32;
    if handle == 0 {
        api(ctx, memory, "ADVAPI32.dll", "RegCloseKey", &[key]);
        return 0;
    }
    let mut list = List { key, flags, compare, wide, ..List::default() };
    list.read(ctx, memory, room);
    ctx.shared.borrow_mut().ext.get_mut::<Lists>().0.insert(handle, list);
    handle
}

/// The list of a handle changed (or asked) by `f`; None for no list. The
/// program's functions run meanwhile, so nothing is borrowed.
fn with_list<R>(ctx: &ApiContext, handle: u64, f: impl FnOnce(&mut List) -> R) -> Option<R> {
    let handle = u32::try_from(handle).ok()?;
    let mut list = ctx.shared.borrow().ext.get::<Lists>().0.get(&handle).cloned()?;
    let value = f(&mut list);
    if let Some(kept) = ctx.shared.borrow_mut().ext.get_mut::<Lists>().0.get_mut(&handle) {
        *kept = list;
    }
    Some(value)
}

fn free(ctx: &ApiContext, memory: &mut dyn GuestMemory, handle: u64) {
    let list = u32::try_from(handle).ok().and_then(|handle| ctx.shared.borrow_mut().ext.get_mut::<Lists>().0.remove(&handle));
    if let Some(mut list) = list {
        if list.unwritten {
            list.write_order(ctx, memory);
        }
        api(ctx, memory, "ADVAPI32.dll", "RegCloseKey", &[list.key]);
        release(ctx, handle);
    }
}

/// An item's place from the newest on, its letter in `out`; -1, `out` left
/// alone, when there is none.
fn look_up(ctx: &ApiContext, memory: &mut dyn GuestMemory, handle: u64, item: Option<Vec<u8>>, out: u64) -> i32 {
    let found = item.and_then(|item| with_list(ctx, handle, |list| list.find(ctx, memory, &item).and_then(|slot| Some((slot, list.position(slot)?))))).flatten();
    let Some((slot, position)) = found else { return -1 };
    if out != 0 {
        let _ = memory.write_u32_at(out, slot as u32);
    }
    position as i32
}

/// Bytes the program gives as an item: in a list of texts, a text.
fn data(memory: &mut dyn GuestMemory, handle: u64, ctx: &ApiContext, at: u64, size: u64) -> Option<Vec<u8>> {
    let binary = with_list(ctx, handle, |list| list.binary())?;
    if !binary {
        return text(memory, at, true);
    }
    (at != 0).then(|| memory.read_bytes_at(at, size as u32 as usize).unwrap_or_default())
}

pub(super) fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &[u64]) -> Option<u64> {
    let wide = name.ends_with('W');
    Some(match name {
        "CreateMRUListA" | "CreateMRUListW" => create(ctx, memory, a[0], wide).into(),
        // (MRUINFO, data, its bytes, &found): the place of the data in a
        // list of bytes, counted from 1, or -1; always -1 in a list of
        // texts.
        "CreateMRUListLazyA" | "CreateMRUListLazyW" => {
            let handle = create(ctx, memory, a[0], wide);
            if handle != 0 && a[1] != 0 && a[3] != 0 {
                let binary = with_list(ctx, handle.into(), |list| list.binary()) == Some(true);
                let item = if binary { data(memory, handle.into(), ctx, a[1], a[2]) } else { None };
                let place = look_up(ctx, memory, handle.into(), item, 0);
                let _ = memory.write_u32_at(a[3], if place < 0 { place } else { place + 1 } as u32);
            }
            handle.into()
        }
        "FreeMRUList" => {
            free(ctx, memory, a[0]);
            1
        }
        "AddMRUStringA" | "AddMRUStringW" => {
            let item = text(memory, a[1], wide);
            result(with_list(ctx, a[0], |list| list.add(ctx, memory, item)).unwrap_or(-1))
        }
        "AddMRUData" => {
            let item = data(memory, a[0], ctx, a[1], a[2]);
            result(with_list(ctx, a[0], |list| list.add(ctx, memory, item)).unwrap_or(-1))
        }
        "FindMRUStringA" | "FindMRUStringW" => {
            let item = text(memory, a[1], wide);
            result(look_up(ctx, memory, a[0], item, a[2]))
        }
        "FindMRUData" => {
            let item = data(memory, a[0], ctx, a[1], a[2]);
            result(look_up(ctx, memory, a[0], item, a[3]))
        }
        "DelMRUString" => {
            let index = usize::try_from(int(a[1])).ok();
            let deleted = with_list(ctx, a[0], |list| match index.filter(|&index| index < list.order.len()) {
                Some(index) => {
                    let slot = list.order.remove(index);
                    list.items[slot] = None;
                    list.reordered(ctx, memory);
                    true
                }
                None => false,
            });
            u64::from(deleted == Some(true))
        }
        "EnumMRUListA" | "EnumMRUListW" => result(with_list(ctx, a[0], |list| list.give(memory, int(a[1]), a[2], a[3] as u32, wide)).unwrap_or(-1)),
        _ => return None,
    })
}
