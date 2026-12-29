//! Tests of DIB sections on a file mapping (`dib_view`, #1367), against
//! what `scripts/windows-oracle/dib1367.c` measured on Windows.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::*;
use crate::kernel::memory::SharedMemory;
use std::collections::BTreeMap;
use std::sync::Arc;

/// A process's memory where views of sections are real: what one view
/// writes, every view of the same section reads. (Also the memory of
/// `sync::map_access_tests`, #1368.)
pub(crate) struct Views {
    plain: crate::win32::nt6::testing::Sparse,
    views: BTreeMap<u32, (Arc<SharedMemory>, usize, u32)>,
    /// Where [`GuestMemory::map_region`] starts looking for room.
    regions: u32,
    /// The address space mapped by `map_region` and `map_exact`: start to
    /// end, as the CPU back ends keep it (#1409: views are allocations of
    /// their own, given back when unmapped).
    pub(crate) mapped: BTreeMap<u32, u32>,
    /// The program's rights to pages, by page, where it may not write
    /// (#1408: `set_page_access`).
    rights: BTreeMap<u64, crate::kernel::memory::PageAccess>,
    /// The running thread (`sync::xproc_access_tests` names its own).
    pub(crate) thread: u32,
    /// The program's code, for a test that has some: what a call of the
    /// function at an address with these arguments returns (it may read
    /// the memory and keep notes in `seen`). Without one no code runs.
    pub(crate) guest: Option<fn(&mut Views, u64, &[u64]) -> u64>,
    /// A test's notes of the calls `guest` got.
    pub(crate) seen: Vec<String>,
    /// The process's other threads: their TEBs, and the registers they
    /// stopped with (None: on a CPU of its own, #2599).
    pub(crate) others: BTreeMap<u32, (u64, Option<crate::kernel::memory::FullRegisters>)>,
    /// The running thread's registers, for a test that needs them.
    pub(crate) here: Option<crate::kernel::memory::Registers>,
}

impl Views {
    pub(crate) fn new(ptr_size: u32) -> Views {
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

    /// What the program may do with the page at `va`.
    pub(crate) fn access_at(&self, va: u32) -> crate::kernel::memory::PageAccess {
        self.access_at64(u64::from(va))
    }

    /// What the program may do with the page at `va`, above 4 GiB too.
    pub(crate) fn access_at64(&self, va: u64) -> crate::kernel::memory::PageAccess {
        self.rights.get(&(va & !0xFFF)).copied().unwrap_or(crate::kernel::memory::PageAccess::ReadWrite)
    }

    /// The program's own write, as its page tables let it: false (its
    /// access violation, nothing written) where a page may not be written.
    pub(crate) fn program_write(&mut self, va: u32, bytes: &[u8]) -> bool {
        self.program_write64(u64::from(va), bytes).is_ok()
    }

    /// The program's own write at a 64-bit address: memory above 4 GiB is
    /// the same as at its address cut to 32 bits (the high view of a
    /// program mapped twice, #129), with rights of its own. Err(the
    /// address of the first byte whose page may not be written: the
    /// access violation's) with nothing written.
    pub(crate) fn program_write64(&mut self, va: u64, bytes: &[u8]) -> Result<(), u64> {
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

    /// The end of what overlaps [at, at + size) (neither map overlaps
    /// itself: the last one starting before its end is the one to ask).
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
    // As the bare-metal back end finds room (`Runner::find_free`): at
    // `preferred` when it is free, else the first free page from the
    // next 64 KiB boundary up, so a caller that wants a view on 64 KiB
    // must say where (#1482).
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
    // (Views of files: plain memory of their own. The first room from
    // `regions` on a page, as a back end may find it.)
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
        // What is around the range stays, as in the back ends (a split
        // placeholder is unmapped a part at a time, #2801).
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

const BMI: u32 = 0x1000;
const OUT: u32 = 0x2000;
const NAME: u32 = 0x3000;
const PAGE_READONLY: u32 = 2;
const PAGE_READWRITE: u32 = 4;
const PAGE_WRITECOPY: u32 = 8;
const PAGE_EXECUTE_READWRITE: u32 = 0x40;
const ERROR_INVALID_PARAMETER: u32 = 87;

fn call(ctx: &ApiContext, memory: &mut Views, dll: &str, name: &str, args: &[u32]) -> u32 {
    crate::win32::dispatch_with_memory(ctx, memory, dll, &ImportName::ByName(name.into()), args, 0)
        .unwrap_or_else(|| panic!("{name} not handled"))
        .value
}

fn gdi(ctx: &ApiContext, memory: &mut Views, name: &str, args: &[u32]) -> u32 {
    call(ctx, memory, "GDI32.dll", name, args)
}

/// A KERNEL32 call as a 64-bit program makes it.
fn kernel32(ctx: &ApiContext, memory: &mut Views, name: &str, args: &[u32]) -> u32 {
    use crate::kernel::syscall::{Args, SystemCalls};
    let wide: Vec<u64> = args.iter().map(|&a| if a == u32::MAX { u64::MAX } else { u64::from(a) }).collect();
    let outcome = SystemCalls::call(ctx, memory, "kernel32.dll", &ImportName::ByName(name.into()), &Args::from_wide(&wide, true), 0);
    outcome.map(|o| o.wide.map_or(o.value, |wide| wide as u32)).unwrap_or_else(|| panic!("{name} not handled"))
}

/// A 64-bit process, its memory, a BITMAPINFOHEADER of a top-down 32-bit
/// `w` by `h` DIB at [`BMI`].
fn process(w: i32, h: i32) -> (ApiContext, Views) {
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().x64 = true;
    let mut memory = Views::new(8);
    let header: Vec<u8> = [40u32, w as u32, (-h) as u32].iter().flat_map(|v| v.to_le_bytes()).chain([1u16, 32].iter().flat_map(|v| v.to_le_bytes())).chain([0u8; 24]).collect();
    memory.write_bytes(BMI, &header).unwrap();
    (ctx, memory)
}

/// A paging-file mapping of `size` bytes with `protect`, named `name` if
/// one is given.
fn mapping(ctx: &ApiContext, memory: &mut Views, protect: u32, size: u32, name: Option<&str>) -> u32 {
    let name_at = name.map_or(0, |name| {
        let wide: Vec<u8> = name.encode_utf16().chain([0]).flat_map(|u| u.to_le_bytes()).collect();
        memory.write_bytes(NAME, &wide).unwrap();
        NAME
    });
    let section = kernel32(ctx, memory, "CreateFileMappingW", &[u32::MAX, 0, protect, 0, size, name_at]);
    assert_ne!(section, 0);
    section
}

/// CreateDIBSection(NULL, BMI, DIB_RGB_COLORS, &bits, section, offset):
/// (the HBITMAP, the bits, the last error).
fn section(ctx: &ApiContext, memory: &mut Views, mapping: u32, offset: u32) -> (u32, u32, u32) {
    memory.write_bytes(OUT, &[0xEE; 8]).unwrap();
    ctx.shared.borrow_mut().last_error = 1234;
    let bitmap = gdi(ctx, memory, "CreateDIBSection", &[0, BMI, 0, OUT, mapping, offset]);
    let bits = memory.read_u32(OUT).unwrap();
    (bitmap, bits, ctx.shared.borrow().last_error)
}

/// A [`section`] that failed: its last error.
fn failed((bitmap, _, error): (u32, u32, u32)) -> u32 {
    assert_eq!(bitmap, 0, "no section");
    error
}

/// GetObject's DIBSECTION (104 bytes in a 64-bit process): (dshSection,
/// dsOffset).
fn section_and_offset(ctx: &ApiContext, memory: &mut Views, bitmap: u32) -> (u64, u32) {
    assert_eq!(gdi(ctx, memory, "GetObjectW", &[bitmap, 104, 0x4000]), 104);
    let bytes = memory.read_bytes(0x4000 + 88, 12).unwrap();
    (u64::from_le_bytes(bytes[..8].try_into().unwrap()), u32::from_le_bytes(bytes[8..].try_into().unwrap()))
}

#[test]
fn a_section_on_a_mapping_has_its_bits_in_a_view_of_it_at_the_offset() {
    // Windows: the view starts at dwOffset rounded down to 64 KiB, the
    // bits are the remainder into it; dshSection and dsOffset are what
    // was given; the mapping, the bits and GDI's drawing are one memory.
    let (ctx, mut m) = process(16, 16);
    let mapping = mapping(&ctx, &mut m, PAGE_READWRITE, 0x20000, None);
    let whole = kernel32(&ctx, &mut m, "MapViewOfFile", &[mapping, 6, 0, 0, 0]);
    assert_ne!(whole, 0);
    for offset in [0u32, 4, 0x1000, 0x10004, 0x1FC00] {
        // What the mapping holds is the picture from the start.
        m.write_bytes(whole + offset, &[0x5A, 0xA5, 0, 0]).unwrap();
        let (bitmap, bits, _) = section(&ctx, &mut m, mapping, offset);
        assert_ne!(bitmap, 0, "offset {offset:#x}");
        assert_eq!(bits & 0xFFFF, offset & 0xFFFF, "the bits {offset:#x} into a view on 64 KiB");
        let view = ctx.shared.borrow().gdi.dib_views[&bitmap].view;
        assert_eq!((view & 0xFFFF, bits - view), (0, offset & 0xFFFF));
        assert_eq!(m.read_bytes(bits, 2).unwrap(), [0x5A, 0xA5], "the mapping's bytes through the bits");
        let dc = gdi(&ctx, &mut m, "CreateCompatibleDC", &[0]);
        let old = gdi(&ctx, &mut m, "SelectObject", &[dc, bitmap]);
        assert_eq!(gdi(&ctx, &mut m, "GetPixel", &[dc, 0, 0]), 0x005A_A500, "GDI reads the mapping");
        m.write_bytes(bits + 4, &[0x33]).unwrap();
        assert_eq!(m.read_bytes(whole + offset + 4, 1).unwrap(), [0x33], "the bits are the mapping");
        gdi(&ctx, &mut m, "SetPixel", &[dc, 2, 0, 0x0033_2211]);
        assert_eq!(m.read_bytes(whole + offset + 8, 3).unwrap(), [0x33, 0x22, 0x11], "GDI's drawing reaches the mapping");
        assert_eq!(section_and_offset(&ctx, &mut m, bitmap), (u64::from(mapping), offset));
        gdi(&ctx, &mut m, "SelectObject", &[dc, old]);
        gdi(&ctx, &mut m, "DeleteDC", &[dc]);
        assert_eq!(gdi(&ctx, &mut m, "DeleteObject", &[bitmap]), 1);
        assert!(!m.views.contains_key(&view), "its view is unmapped");
    }
    // The mapping stays the program's.
    let again = kernel32(&ctx, &mut m, "MapViewOfFile", &[mapping, 4, 0, 0, 0]);
    assert_ne!(again, 0);
    assert_eq!(m.read_bytes(again + 0x1000 + 8, 3).unwrap(), [0x33, 0x22, 0x11]);
}

#[test]
fn a_section_without_a_mapping_ignores_the_offset() {
    // Windows: NULL hSection with dwOffset 5 makes heap bits; dsOffset 0.
    let (ctx, mut m) = process(16, 16);
    let (bitmap, bits, _) = section(&ctx, &mut m, 0, 5);
    assert_ne!(bitmap, 0);
    assert_eq!(ctx.shared.borrow().heap.size_of(bits), Some(16 * 16 * 4));
    assert_eq!(section_and_offset(&ctx, &mut m, bitmap), (0, 0));
    assert!(ctx.shared.borrow().gdi.dib_views.is_empty());
}

#[test]
fn a_bad_mapping_offset_or_size_fails_as_on_windows_and_maps_nothing() {
    let (ctx, mut m) = process(16, 16);
    let mapping = mapping(&ctx, &mut m, PAGE_READWRITE, 0x20000, None);
    let views = m.views.len();
    // An offset that is no multiple of 4: NULL, the last error as it was.
    for offset in [1, 2] {
        assert_eq!(failed(section(&ctx, &mut m, mapping, offset)), 1234, "offset {offset}");
    }
    // Bits past the mapping's end: ERROR_INVALID_PARAMETER.
    for offset in [0x1FE00, 0x20000, 0x30000] {
        assert_eq!(failed(section(&ctx, &mut m, mapping, offset)), ERROR_INVALID_PARAMETER, "offset {offset:#x}");
    }
    // A DIB bigger than the mapping too; one exactly its size fits.
    let header = m.read_bytes(BMI, 40).unwrap();
    let mut wide = header.clone();
    wide[4..8].copy_from_slice(&256u32.to_le_bytes());
    wide[8..12].copy_from_slice(&(-256i32 as u32).to_le_bytes());
    m.write_bytes(BMI, &wide).unwrap();
    assert_eq!(failed(section(&ctx, &mut m, mapping, 0)), ERROR_INVALID_PARAMETER);
    wide[4..8].copy_from_slice(&128u32.to_le_bytes());
    m.write_bytes(BMI, &wide).unwrap();
    let (fits, _, _) = section(&ctx, &mut m, mapping, 0);
    assert_ne!(fits, 0, "128 x 256 x 4 bytes: the whole mapping");
    gdi(&ctx, &mut m, "DeleteObject", &[fits]);
    m.write_bytes(BMI, &header).unwrap();
    // A handle that is no mapping: ERROR_INVALID_PARAMETER.
    let event = kernel32(&ctx, &mut m, "CreateEventW", &[0, 1, 0, 0]);
    for handle in [0x1234, event] {
        assert_eq!(failed(section(&ctx, &mut m, handle, 0)), ERROR_INVALID_PARAMETER, "handle {handle:#x}");
    }
    assert_eq!(m.views.len(), views, "no view left behind");
    assert!(ctx.shared.borrow().gdi.dib_views.is_empty());
}

#[test]
fn a_read_only_or_copy_on_write_mapping_is_refused() {
    // Windows: PAGE_READONLY and PAGE_WRITECOPY fail with
    // ERROR_INVALID_PARAMETER; PAGE_EXECUTE_READWRITE works.
    let (ctx, mut m) = process(16, 16);
    for protect in [PAGE_READONLY, PAGE_WRITECOPY] {
        let mapping = mapping(&ctx, &mut m, protect, 0x20000, None);
        assert_eq!(failed(section(&ctx, &mut m, mapping, 0)), ERROR_INVALID_PARAMETER, "protect {protect:#x}");
    }
    let mapping = mapping(&ctx, &mut m, PAGE_EXECUTE_READWRITE, 0x20000, None);
    let (bitmap, _, _) = section(&ctx, &mut m, mapping, 0);
    assert_ne!(bitmap, 0);
    gdi(&ctx, &mut m, "DeleteObject", &[bitmap]);
}

#[test]
fn a_section_deleted_while_selected_keeps_its_view_until_it_is_deselected() {
    // Windows: the view stays committed while a DC holds the deleted
    // section and is free once it is deselected. So too when the DC is
    // deleted or RestoreDC puts its old bitmap back.
    let (ctx, mut m) = process(16, 16);
    let mapping = mapping(&ctx, &mut m, PAGE_READWRITE, 0x20000, None);
    for how in ["SelectObject", "DeleteDC", "RestoreDC"] {
        let dc = gdi(&ctx, &mut m, "CreateCompatibleDC", &[0]);
        let saved = gdi(&ctx, &mut m, "SaveDC", &[dc]);
        let (bitmap, bits, _) = section(&ctx, &mut m, mapping, 0x1000);
        let old = gdi(&ctx, &mut m, "SelectObject", &[dc, bitmap]);
        let view = ctx.shared.borrow().gdi.dib_views[&bitmap].view;
        assert_eq!(gdi(&ctx, &mut m, "DeleteObject", &[bitmap]), 1);
        assert!(m.views.contains_key(&view), "{how}: selected, kept");
        m.write_bytes(bits, &[0xFF]).unwrap();
        assert_eq!(m.read_bytes(bits, 1).unwrap(), [0xFF], "{how}: the bits still mapped");
        match how {
            "SelectObject" => {
                gdi(&ctx, &mut m, "SelectObject", &[dc, old]);
            }
            "DeleteDC" => {
                gdi(&ctx, &mut m, "DeleteDC", &[dc]);
            }
            _ => {
                assert_eq!(gdi(&ctx, &mut m, "RestoreDC", &[dc, saved]), 1);
            }
        }
        assert!(!m.views.contains_key(&view), "{how}: deselected, unmapped");
        assert!(ctx.shared.borrow().gdi.dib_views.is_empty());
        gdi(&ctx, &mut m, "DeleteDC", &[dc]);
    }
}

#[test]
fn hundreds_of_sections_made_and_deleted_leave_no_view_behind() {
    let (ctx, mut m) = process(16, 16);
    let mapping = mapping(&ctx, &mut m, PAGE_READWRITE, 0x20000, None);
    let views = m.views.len();
    for _ in 0..300 {
        let (bitmap, _, _) = section(&ctx, &mut m, mapping, 0x1000);
        assert_ne!(bitmap, 0);
        assert_eq!(gdi(&ctx, &mut m, "DeleteObject", &[bitmap]), 1);
    }
    assert_eq!(m.views.len(), views, "no view of the mapping left");
    assert!(ctx.shared.borrow().gdi.dib_views.is_empty());
}

#[test]
fn another_process_sees_the_pixels_through_its_view_of_a_named_mapping() {
    // A program sharing its picture with another: the section's mapping
    // by name, the other process's view of it.
    let (first, mut fm) = process(16, 16);
    let (second, mut sm) = process(16, 16);
    let name = "otw-test-1367-dib";
    let mine = mapping(&first, &mut fm, PAGE_READWRITE, 0x20000, Some(name));
    let theirs = mapping(&second, &mut sm, PAGE_READWRITE, 0x20000, Some(name));
    let there = kernel32(&second, &mut sm, "MapViewOfFile", &[theirs, 6, 0, 0, 0]);
    assert_ne!(there, 0);
    let (bitmap, bits, _) = section(&first, &mut fm, mine, 0x10000);
    let dc = gdi(&first, &mut fm, "CreateCompatibleDC", &[0]);
    gdi(&first, &mut fm, "SelectObject", &[dc, bitmap]);
    gdi(&first, &mut fm, "SetPixel", &[dc, 1, 0, 0x0011_2233]);
    assert_eq!(sm.read_bytes(there + 0x10004, 3).unwrap(), [0x11, 0x22, 0x33], "drawn by the first, read by the second");
    sm.write_bytes(there + 0x10000, &[0x44, 0x55, 0x66]).unwrap();
    assert_eq!(fm.read_bytes(bits, 3).unwrap(), [0x44, 0x55, 0x66], "written by the second, the first's bits");
    assert_eq!(gdi(&first, &mut fm, "GetPixel", &[dc, 0, 0]), 0x0044_5566, "and the first's picture");
    gdi(&first, &mut fm, "DeleteDC", &[dc]);
    gdi(&first, &mut fm, "DeleteObject", &[bitmap]);
    kernel32(&first, &mut fm, "CloseHandle", &[mine]);
    kernel32(&second, &mut sm, "CloseHandle", &[theirs]);
}

#[test]
fn a_files_mapping_gives_the_section_the_files_bytes_and_its_protection() {
    // A file's mapping (`xp`): the bits are a view of the file at the
    // offset; one made read-only is refused as on Windows.
    let dir = crate::win32::crt::TestDir::new("dib1367-file").kept();
    let path = dir.join("picture.bin");
    let mut contents = vec![0u8; 0x2000];
    contents[0x1000..0x1003].copy_from_slice(&[0x10, 0x20, 0x30]);
    ::std::fs::write(&path, &contents).unwrap();
    let (ctx, mut m) = process(16, 16);
    ctx.shared.borrow_mut().files.insert(0x500, ::std::fs::OpenOptions::new().read(true).write(true).open(&path).unwrap().into());
    let read_only = kernel32(&ctx, &mut m, "CreateFileMappingW", &[0x500, 0, PAGE_READONLY, 0, 0, 0]);
    assert_ne!(read_only, 0);
    assert_eq!(failed(section(&ctx, &mut m, read_only, 0x1000)), ERROR_INVALID_PARAMETER);
    let mapping = kernel32(&ctx, &mut m, "CreateFileMappingW", &[0x500, 0, PAGE_READWRITE, 0, 0, 0]);
    let (bitmap, bits, _) = section(&ctx, &mut m, mapping, 0x1000);
    assert_ne!(bitmap, 0);
    assert_eq!(m.read_bytes(bits, 3).unwrap(), [0x10, 0x20, 0x30], "the file's bytes");
    let dc = gdi(&ctx, &mut m, "CreateCompatibleDC", &[0]);
    gdi(&ctx, &mut m, "SelectObject", &[dc, bitmap]);
    assert_eq!(gdi(&ctx, &mut m, "GetPixel", &[dc, 0, 0]), 0x0010_2030);
    gdi(&ctx, &mut m, "DeleteDC", &[dc]);
    // A byte written through the bits is in the file after DeleteObject
    // and CloseHandle, as on Windows (dib1367.c, #1369).
    m.write_bytes(bits + 4, &[0x77]).unwrap();
    assert_eq!(gdi(&ctx, &mut m, "DeleteObject", &[bitmap]), 1);
    assert!(ctx.shared.borrow().mapped_views.is_empty(), "its view of the file is unmapped");
    kernel32(&ctx, &mut m, "CloseHandle", &[read_only]);
    assert_eq!(::std::fs::read(&path).unwrap()[0x1004], 0x77, "the byte reached the file");
    // Bits past the file's end: ERROR_INVALID_PARAMETER.
    assert_eq!(failed(section(&ctx, &mut m, mapping, 0x1E00)), ERROR_INVALID_PARAMETER);
    assert!(ctx.shared.borrow().mapped_views.is_empty());
}
