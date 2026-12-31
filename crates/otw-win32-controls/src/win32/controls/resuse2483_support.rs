//! Shared process and PE resource builders for `resuse2483_tests` (#2483, #2821).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::collections::BTreeMap;
use std::sync::Arc;

use crate::kernel::memory::{GuestMemory, PageAccess, SharedMemory};
use crate::kernel::pe::ImportName;
use crate::kernel::syscall::{Args, SystemCalls};
use crate::win32::nt6::testing::Sparse;
use crate::win32::{kobj, ApiContext};

const TEXT: u32 = 0x2400;
const UNTOUCHED: u32 = 57005;

pub(super) struct Views {
    plain: Sparse,
    views: BTreeMap<u32, (Arc<SharedMemory>, usize, u32)>,
    regions: u32,
    pub(super) mapped: BTreeMap<u32, u32>,
    rights: BTreeMap<u64, PageAccess>,
    pub(super) thread: u32,
    pub(super) guest: Option<fn(&mut Views, u64, &[u64]) -> u64>,
}

impl Views {
    pub(super) fn new(ptr_size: u32) -> Views {
        Views {
            plain: Sparse::new(ptr_size),
            views: BTreeMap::new(),
            regions: 0x6000_0000,
            mapped: BTreeMap::new(),
            rights: BTreeMap::new(),
            thread: 1,
            guest: None,
        }
    }

    fn forget_rights(&mut self, va: u32, size: u32) {
        let (start, end) = (u64::from(va & !0xFFF), u64::from(va) + u64::from(size));
        self.rights.retain(|&page, _| page < start || page >= end);
    }

    fn taken(&self, at: u32, size: u32) -> Option<u64> {
        let end = u64::from(at) + u64::from(size.max(1));
        if end > 1 << 32 {
            return Some(end);
        }
        let below = |base: u32, length: u64| (u64::from(base) + length > u64::from(at)).then_some(u64::from(base) + length);
        let limit = (end - 1) as u32;
        let region = self.mapped.range(..=limit).next_back().and_then(|(&s, &e)| below(s, u64::from(e - s)));
        let view = self.views.range(..=limit).next_back().and_then(|(&s, (_, _, length))| below(s, u64::from((*length).max(1))));
        region.max(view)
    }

    fn free(&self, at: u32, size: u32) -> bool {
        self.taken(at, size).is_none()
    }

    fn view_of(&self, va: u32) -> Option<*mut u8> {
        let (&base, (memory, offset, size)) = self.views.range(..=va).next_back()?;
        (va - base < *size).then(|| memory.pointer(offset + (va - base) as usize))
    }
}

impl GuestMemory for Views {
    fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
        let mut bytes = self.plain.read_bytes(va, len)?;
        for (i, byte) in bytes.iter_mut().enumerate() {
            if let Some(pointer) = self.view_of(va + i as u32) {
                *byte = unsafe { *pointer };
            }
        }
        Some(bytes)
    }
    fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
        for (i, &b) in bytes.iter().enumerate() {
            match self.view_of(va + i as u32) {
                Some(pointer) => unsafe { *pointer = b },
                None => self.plain.write_bytes(va + i as u32, &[b])?,
            }
        }
        Some(())
    }
    fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
        self.write_bytes(va, &value.to_le_bytes())
    }
    fn ptr_size(&self) -> u32 {
        self.plain.ptr_size()
    }
    fn map_section(&mut self, memory: Arc<SharedMemory>, offset: usize, size: u32, preferred: u32) -> Option<u32> {
        let mut at = preferred & !0xFFF;
        if !self.free(at, size) {
            at = (preferred & !0xFFFF).checked_add(0x1_0000)?;
            while let Some(end) = self.taken(at, size) {
                at = u32::try_from(end.next_multiple_of(0x1000)).ok()?;
            }
        }
        self.views.insert(at, (memory, offset, size));
        Some(at)
    }
    fn unmap_section(&mut self, va: u32) -> bool {
        let removed = self.views.remove(&va);
        if let Some((_, _, size)) = &removed {
            self.forget_rights(va, *size);
        }
        removed.is_some()
    }
    fn set_page_access(&mut self, va: u64, size: u64, access: PageAccess) -> bool {
        let (start, end) = (va & !0xFFF, (va + size + 0xFFF) & !0xFFF);
        for page in (start..end).step_by(0x1000) {
            if access == PageAccess::ReadWrite {
                self.rights.remove(&page);
            } else {
                self.rights.insert(page, access);
            }
        }
        true
    }
    fn map_region(&mut self, _preferred: u32, size: u32) -> Option<u32> {
        let size = size.max(1).checked_next_multiple_of(0x1000)?;
        let mut at = self.regions;
        while let Some(end) = self.taken(at, size) {
            at = u32::try_from(end.next_multiple_of(0x1000)).ok()?;
        }
        self.mapped.insert(at, at + size);
        Some(at)
    }
    fn map_exact(&mut self, va: u32, size: u32) -> bool {
        let Some(size) = size.max(1).checked_next_multiple_of(0x1000) else { return false };
        if !self.free(va, size) {
            return false;
        }
        self.mapped.insert(va, va + size);
        true
    }
    fn unmap(&mut self, va: u32, size: u32) -> bool {
        self.forget_rights(va, size);
        let end = va + size.max(1).next_multiple_of(0x1000);
        let cut: Vec<(u32, u32)> = self.mapped.range(..end).filter(|&(_, &stop)| stop > va).map(|(&start, &stop)| (start, stop)).collect();
        for &(start, stop) in &cut {
            self.mapped.remove(&start);
            if start < va {
                self.mapped.insert(start, va);
            }
            if end < stop {
                self.mapped.insert(end, stop);
            }
        }
        !cut.is_empty()
    }
    fn mapped(&mut self) -> Vec<(u64, u64)> {
        let regions = self.mapped.iter().map(|(&s, &e)| (u64::from(s), u64::from(e) - 1));
        let views = self.views.iter().map(|(&s, (_, _, length))| (u64::from(s), u64::from(s) + u64::from((*length).max(1)) - 1));
        regions.chain(views).collect()
    }
    fn call_guest_at(&mut self, func: u64, args: &[u64]) -> Option<u64> {
        let guest = self.guest?;
        Some(guest(self, func, args))
    }
    fn call_guest_wide(&mut self, func: u32, args: &[u64]) -> Option<u64> {
        self.call_guest_at(u64::from(func), args)
    }
    fn call_guest_ex(&mut self, func: u32, args: &[u32], _ebp: Option<u32>, _esp: Option<u32>) -> Option<u32> {
        let wide: Vec<u64> = args.iter().map(|&arg| u64::from(arg)).collect();
        self.call_guest_at(u64::from(func), &wide).map(|value| value as u32)
    }
    fn current_thread(&self) -> u32 {
        self.thread
    }
}

pub(super) struct Proc<M: GuestMemory = Views> {
    pub(super) ctx: ApiContext,
    pub(super) m: M,
    pub(super) wide: bool,
}

impl Proc {
    pub(super) fn new(wide: bool) -> Proc {
        let ctx = ApiContext::default();
        let pid = kobj::with(|k| k.new_pid(0, false));
        {
            let mut shared = ctx.shared.borrow_mut();
            shared.x64 = wide;
            shared.needs_nt = !wide;
            shared.pid = pid;
        }
        crate::win32::remote::open(pid);
        Proc { ctx, m: Views::new(if wide { 8 } else { 4 }), wide }
    }
}

impl<M: GuestMemory> Proc<M> {
    pub(super) fn pid(&self) -> u32 {
        self.ctx.shared.borrow().pid
    }

    pub(super) fn call(&mut self, dll: &str, name: &str, args: &[u64]) -> (u64, u32) {
        self.ctx.set_thread_error(&mut self.m, self.wide, UNTOUCHED);
        let import = ImportName::ByName(name.into());
        let outcome = SystemCalls::call(&self.ctx, &mut self.m, dll, &import, &Args::from_wide(args, self.wide), 0).unwrap_or_else(|| panic!("{name}"));
        (outcome.wide.unwrap_or(u64::from(outcome.value)), self.ctx.shared.borrow().last_error)
    }

    pub(super) fn k32(&mut self, name: &str, args: &[u64]) -> u64 {
        self.call("kernel32.dll", name, args).0
    }

    pub(super) fn text(&mut self, text: &str) -> u64 {
        self.m.write_bytes(TEXT, &[text.as_bytes(), &[0]].concat()).unwrap();
        u64::from(TEXT)
    }

    pub(super) fn word(&mut self, at: u32) -> u64 {
        if self.wide { self.m.read_u64(at).unwrap() } else { u64::from(self.m.read_u32(at).unwrap()) }
    }

    pub(super) fn end(&self) {
        let pid = self.pid();
        crate::win32::remote::close(pid);
        kobj::with(|k| k.close_all(pid));
    }
}

#[derive(Clone, Debug, PartialEq)]
pub(super) enum K {
    N(&'static str),
    I(u32),
}

pub(super) type Res = (K, K, u16, Vec<u8>);

fn section(rva: u32, list: &[Res]) -> Vec<u8> {
    let mut types: Vec<(K, Vec<(K, Vec<(u16, &[u8])>)>)> = Vec::new();
    for (kind, name, lang, data) in list {
        let at = types.iter().position(|(key, _)| key == kind).unwrap_or_else(|| {
            types.push((kind.clone(), Vec::new()));
            types.len() - 1
        });
        let names = &mut types[at].1;
        let at = names.iter().position(|(key, _)| key == name).unwrap_or_else(|| {
            names.push((name.clone(), Vec::new()));
            names.len() - 1
        });
        names[at].1.push((*lang, data));
    }
    let type_dirs = 16 + 8 * types.len();
    let lang_dirs = type_dirs + types.iter().map(|(_, names)| 16 + 8 * names.len()).sum::<usize>();
    let entries = lang_dirs + types.iter().flat_map(|(_, names)| names).map(|(_, langs)| 16 + 8 * langs.len()).sum::<usize>();
    let strings = entries + list.len() * 16;
    let mut out = vec![0u8; strings];
    let mut tail: Vec<u8> = Vec::new();
    fn put(out: &mut [u8], at: usize, value: u32) {
        out[at..at + 4].copy_from_slice(&value.to_le_bytes());
    }
    fn header(out: &mut [u8], at: usize, keys: &[&K]) {
        let named = keys.iter().filter(|key| matches!(key, K::N(_))).count() as u16;
        out[at + 12..at + 14].copy_from_slice(&named.to_le_bytes());
        out[at + 14..at + 16].copy_from_slice(&(keys.len() as u16 - named).to_le_bytes());
    }
    let key = |tail: &mut Vec<u8>, key: &K| match key {
        K::I(id) => *id,
        K::N(name) => {
            let at = strings + tail.len();
            tail.extend_from_slice(&(name.encode_utf16().count() as u16).to_le_bytes());
            tail.extend(name.encode_utf16().flat_map(u16::to_le_bytes));
            tail.resize(tail.len().next_multiple_of(2), 0);
            0x8000_0000 | at as u32
        }
    };
    header(&mut out, 0, &types.iter().map(|(key, _)| key).collect::<Vec<_>>());
    let (mut type_at, mut lang_at, mut entry_at) = (type_dirs, lang_dirs, entries);
    for (index, (kind, names)) in types.iter().enumerate() {
        let id = key(&mut tail, kind);
        put(&mut out, 16 + index * 8, id);
        put(&mut out, 20 + index * 8, 0x8000_0000 | type_at as u32);
        header(&mut out, type_at, &names.iter().map(|(key, _)| key).collect::<Vec<_>>());
        for (index, (name, langs)) in names.iter().enumerate() {
            let id = key(&mut tail, name);
            put(&mut out, type_at + 16 + index * 8, id);
            put(&mut out, type_at + 20 + index * 8, 0x8000_0000 | lang_at as u32);
            out[lang_at + 14..lang_at + 16].copy_from_slice(&(langs.len() as u16).to_le_bytes());
            for (index, (lang, data)) in langs.iter().enumerate() {
                put(&mut out, lang_at + 16 + index * 8, u32::from(*lang));
                put(&mut out, lang_at + 20 + index * 8, entry_at as u32);
                tail.resize(tail.len().next_multiple_of(4), 0);
                put(&mut out, entry_at, rva + (strings + tail.len()) as u32);
                put(&mut out, entry_at + 4, data.len() as u32);
                tail.extend_from_slice(data);
                entry_at += 16;
            }
            lang_at += 16 + 8 * langs.len();
        }
        type_at += 16 + 8 * names.len();
    }
    out.extend_from_slice(&tail);
    out
}

pub(super) fn dll(wide: bool, list: &[Res]) -> Vec<u8> {
    let exports = [crate::win32::system_exports::Export { ordinal: 1, name: Some("resenum2450_answer"), forward: None }];
    let mut bytes = crate::win32::system_files::image("probe2450.dll", if wide { 0x8664 } else { 0x014C }, &[0; 0x5C], &exports, &[]);
    bytes[0x40..0x54].fill(0);
    let u32_at = |bytes: &[u8], at: usize| u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap());
    let u16_at = |bytes: &[u8], at: usize| u16::from_le_bytes(bytes[at..at + 2].try_into().unwrap());
    let pe = u32_at(&bytes, 0x3C) as usize;
    let optional = pe + 24;
    let directories = optional + if u16_at(&bytes, optional) == 0x20B { 112 } else { 96 };
    let header = optional + u16_at(&bytes, pe + 20) as usize + (u16_at(&bytes, pe + 6) as usize - 1) * 40;
    let (rva, raw) = (u32_at(&bytes, header + 12), u32_at(&bytes, header + 20) as usize);
    let put = |bytes: &mut [u8], at: usize, value: u32| bytes[at..at + 4].copy_from_slice(&value.to_le_bytes());
    if list.is_empty() {
        put(&mut bytes, directories + 16, 0);
        put(&mut bytes, directories + 20, 0);
        return bytes;
    }
    let resources = section(rva, list);
    bytes.truncate(raw);
    bytes.extend_from_slice(&resources);
    bytes.resize(bytes.len().next_multiple_of(0x200), 0);
    let length = resources.len() as u32;
    put(&mut bytes, header + 8, length);
    put(&mut bytes, header + 16, length.next_multiple_of(0x200));
    put(&mut bytes, directories + 20, length);
    put(&mut bytes, optional + 56, rva + length.next_multiple_of(0x1000));
    bytes
}

pub(super) fn strings(one: &str, three: &str) -> Vec<u8> {
    let mut block = Vec::new();
    for index in 0..16 {
        let text = [(1, one), (3, three)].into_iter().find(|(at, _)| *at == index).map_or("", |(_, text)| text);
        block.extend_from_slice(&(text.len() as u16).to_le_bytes());
        block.extend(text.encode_utf16().flat_map(u16::to_le_bytes));
    }
    block
}

pub(super) fn file(guest: &str, bytes: &[u8]) {
    let host = crate::win32::crt::drive_root().join(guest[3..].replace('\\', "/"));
    ::std::fs::create_dir_all(host.parent().unwrap()).unwrap();
    ::std::fs::write(host, bytes).unwrap();
}

pub(super) fn mui_resource(main: bool) -> Vec<u8> {
    let size: u32 = if main { 208 } else { 184 };
    let mut bytes: Vec<u8> = [0xFECD_FECD, size, 0x1_0000, 0, if main { 0x21 } else { 0x22 }, 0, if main { 2 } else { 0 }, 0xD2A2_6F7A].into_iter().flat_map(u32::to_le_bytes).collect();
    bytes.resize(size as usize, 0);
    bytes
}
