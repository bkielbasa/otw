//! Shared process and section-view helpers for section/loader/CRT tests.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use ::std::collections::BTreeMap;
use ::std::sync::Arc;

use crate::kernel::memory::{GuestMemory, SharedMemory};
use crate::kernel::pe::testing::pe;
use crate::kernel::pe::ImportName;
use crate::kernel::syscall::{Args, SystemCalls};
use crate::win32::{kobj, ApiContext};

pub const BASE: u32 = 0x2000;
pub const OFFSET: u32 = 0x2008;
pub const SIZE: u32 = 0x2010;
pub const TEXT: u32 = 0x2400;
pub const BUFFER: u32 = 0x3000;
pub const UNTOUCHED: u32 = 57005;

/// Where each test DLL has its value, its DllMain and its TLS callback:
/// offsets into what [`dll`] adds.
pub const VALUE: u32 = 0x70;
pub const MAIN: u32 = 0x80;
pub const TLS: u32 = 0x90;

/// A process's memory where views of sections are real: what one view
/// writes, every view of the same section reads.
pub struct Views {
    plain: crate::win32::nt6::testing::Sparse,
    pub views: BTreeMap<u32, (Arc<SharedMemory>, usize, u32)>,
    regions: u32,
    pub mapped: BTreeMap<u32, u32>,
    rights: BTreeMap<u64, crate::kernel::memory::PageAccess>,
    pub thread: u32,
    pub guest: Option<fn(&mut Views, u64, &[u64]) -> u64>,
    pub seen: Vec<String>,
    pub others: BTreeMap<u32, (u64, Option<crate::kernel::memory::FullRegisters>)>,
    pub here: Option<crate::kernel::memory::Registers>,
}

impl Views {
    pub fn new(ptr_size: u32) -> Views {
        Views {
            plain: crate::win32::nt6::testing::Sparse::new(ptr_size),
            views: BTreeMap::new(),
            regions: 0x6000_0000,
            mapped: BTreeMap::new(),
            rights: BTreeMap::new(),
            thread: 1,
            guest: None,
            seen: Vec::new(),
            others: BTreeMap::new(),
            here: None,
        }
    }

    pub fn access_at(&self, va: u32) -> crate::kernel::memory::PageAccess {
        self.access_at64(u64::from(va))
    }

    pub fn access_at64(&self, va: u64) -> crate::kernel::memory::PageAccess {
        self.rights.get(&(va & !0xFFF)).copied().unwrap_or(crate::kernel::memory::PageAccess::ReadWrite)
    }

    pub fn program_write(&mut self, va: u32, bytes: &[u8]) -> bool {
        self.program_write64(u64::from(va), bytes).is_ok()
    }

    pub fn program_write64(&mut self, va: u64, bytes: &[u8]) -> Result<(), u64> {
        let last = va + bytes.len().max(1) as u64 - 1;
        if let Some(page) = (va & !0xFFF..=last).step_by(0x1000).find(|&page| self.access_at64(page) != crate::kernel::memory::PageAccess::ReadWrite) {
            return Err(page.max(va));
        }
        self.write_bytes(va as u32, bytes).ok_or(va)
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
                // SAFETY: inside the view's memory.
                *byte = unsafe { *pointer };
            }
        }
        Some(bytes)
    }
    fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
        for (i, &b) in bytes.iter().enumerate() {
            match self.view_of(va + i as u32) {
                // SAFETY: inside the view's memory.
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
    fn set_page_access(&mut self, va: u64, size: u64, access: crate::kernel::memory::PageAccess) -> bool {
        let (start, end) = (va & !0xFFF, (va + size + 0xFFF) & !0xFFF);
        for page in (start..end).step_by(0x1000) {
            if access == crate::kernel::memory::PageAccess::ReadWrite {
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
    fn registers(&mut self) -> Option<crate::kernel::memory::Registers> {
        self.here
    }
    fn thread_registers(&mut self, id: u32) -> Option<crate::kernel::memory::FullRegisters> {
        self.others.get(&id).and_then(|(_, registers)| registers.clone())
    }
    fn thread_teb(&self, id: u32) -> Option<u64> {
        self.others.get(&id).map(|&(teb, _)| teb)
    }
}

/// A process: its state and memory, its one thread.
pub struct Proc<M: GuestMemory = Views> {
    pub ctx: ApiContext,
    pub m: M,
    pub wide: bool,
}

impl Proc {
    pub fn new(wide: bool) -> Proc {
        Proc::with(wide, Views::new(if wide { 8 } else { 4 }))
    }
}

impl<M: GuestMemory> Proc<M> {
    pub fn with(wide: bool, m: M) -> Proc<M> {
        let ctx = ApiContext::default();
        let pid = kobj::with(|k| k.new_pid(0, false));
        {
            let mut shared = ctx.shared.borrow_mut();
            shared.x64 = wide;
            shared.needs_nt = !wide;
            shared.pid = pid;
        }
        crate::win32::remote::open(pid);
        Proc { ctx, m, wide }
    }

    pub fn pid(&self) -> u32 {
        self.ctx.shared.borrow().pid
    }

    pub fn call(&mut self, dll: &str, name: &str, args: &[u64]) -> (u64, u32) {
        self.ctx.set_thread_error(&mut self.m, self.wide, UNTOUCHED);
        let import = ImportName::ByName(name.into());
        let outcome = SystemCalls::call(&self.ctx, &mut self.m, dll, &import, &Args::from_wide(args, self.wide), 0).unwrap_or_else(|| panic!("{name}"));
        (outcome.wide.unwrap_or(u64::from(outcome.value)), self.ctx.shared.borrow().last_error)
    }

    pub fn k32(&mut self, name: &str, args: &[u64]) -> u64 {
        self.call("kernel32.dll", name, args).0
    }

    pub fn nt(&mut self, name: &str, args: &[u64]) -> u32 {
        self.call("ntdll.dll", name, args).0 as u32
    }

    pub fn text(&mut self, text: &str) -> u64 {
        self.m.write_bytes(TEXT, &[text.as_bytes(), &[0]].concat()).unwrap();
        u64::from(TEXT)
    }

    pub fn word(&mut self, at: u32) -> u64 {
        if self.wide { self.m.read_u64(at).unwrap() } else { u64::from(self.m.read_u32(at).unwrap()) }
    }

    pub fn map(&mut self, section: u64, process: u64, wanted: u64, offset: Option<u64>, size: u64, protect: u64) -> (u32, u64, u64) {
        self.m.write_bytes(BASE, &wanted.to_le_bytes()).unwrap();
        self.m.write_bytes(OFFSET, &offset.unwrap_or(0).to_le_bytes()).unwrap();
        self.m.write_bytes(SIZE, &size.to_le_bytes()).unwrap();
        let at = offset.map_or(0, |_| u64::from(OFFSET));
        let status = self.nt("NtMapViewOfSection", &[section, process, u64::from(BASE), 0, 0, at, u64::from(SIZE), 2, 0, protect]);
        (status, self.word(BASE), self.word(SIZE))
    }

    pub fn unmap(&mut self, process: u64, at: u64) -> u32 {
        self.nt("NtUnmapViewOfSection", &[process, at])
    }

    pub fn read(&mut self, process: u64, at: u64, len: usize) -> Option<Vec<u8>> {
        let done = self.k32("ReadProcessMemory", &[process, at, u64::from(BUFFER), len as u64, 0]);
        (done != 0).then(|| self.m.read_bytes(BUFFER, len).unwrap())
    }

    pub fn query(&mut self, process: u64, at: u64) -> (u64, u32, u32, u32) {
        self.m.write_bytes(BUFFER, &[0; 48]).unwrap();
        assert_eq!(self.k32("VirtualQueryEx", &[process, at, u64::from(BUFFER), 48]), 48);
        (self.m.read_u64(BUFFER + 24).unwrap(), self.m.read_u32(BUFFER + 32).unwrap(), self.m.read_u32(BUFFER + 36).unwrap(), self.m.read_u32(BUFFER + 40).unwrap())
    }

    pub fn end(&self) {
        let pid = self.pid();
        crate::win32::remote::close(pid);
        kobj::with(|k| k.close_all(pid));
    }
}

fn put32(file: &mut [u8], at: usize, value: u32) {
    file[at..at + 4].copy_from_slice(&value.to_le_bytes());
}

fn get32(file: &[u8], at: usize) -> u32 {
    u32::from_le_bytes(file[at..at + 4].try_into().unwrap())
}

/// A DLL with a DllMain, `value` at [`VALUE`], and if `tls` a TLS
/// directory with one callback; and where all that is in its image.
pub fn dll(wide: bool, imports: &[(&str, &[&str])], exports: &[&str], tls: bool, value: u8) -> (Vec<u8>, u32) {
    let mut file = pe(wide, true, imports, exports);
    let optional = 0x58;
    let directories = optional + if wide { 112 } else { 96 };
    let section = optional + if wide { 0xF0 } else { 0xE0 };
    let (at, blob) = (file.len(), get32(&file, section + 12) + file.len() as u32 - get32(&file, section + 20));
    file.resize(at + 0x200, 0);
    let size = get32(&file, section + 16) + 0x200;
    put32(&mut file, section + 8, size);
    put32(&mut file, section + 16, size);
    let image = (get32(&file, section + 12) + size).next_multiple_of(0x1000);
    put32(&mut file, optional + 56, image);
    put32(&mut file, optional + 16, blob + MAIN);
    file[at + VALUE as usize] = value;
    if tls {
        let width = if wide { 8 } else { 4 };
        let base = get32(&file, optional + if wide { 24 } else { 28 });
        let fields = [(0, VALUE), (width, VALUE + 1), (2 * width, 0x60), (3 * width, 0x40), (0x40, TLS)];
        for (index, &(field, target)) in fields.iter().enumerate() {
            put32(&mut file, at + field, base + blob + target);
            let kind = if wide { 10u16 } else { 3 };
            let entry = kind << 12 | ((blob as usize + field) & 0xFFF) as u16;
            file[at + 0x108 + index * 2..at + 0x10A + index * 2].copy_from_slice(&entry.to_le_bytes());
        }
        put32(&mut file, at + 0x100, blob & !0xFFF);
        put32(&mut file, at + 0x104, 8 + 6 * 2);
        put32(&mut file, directories + 5 * 8, blob + 0x100);
        put32(&mut file, directories + 5 * 8 + 4, 8 + 6 * 2);
        put32(&mut file, directories + 9 * 8, blob);
        put32(&mut file, directories + 9 * 8 + 4, 6 * width as u32);
    }
    (file, blob)
}
