//! Page tables. All physical memory is mapped at `DIRECT_BASE` (the
//! "direct map", in the upper half of the address space); the kernel runs
//! there, so that the lower half belongs to programs. Each process has a
//! page table root of its own: its lower half, the kernel's upper half.
//!
//! At boot the kernel still runs where the firmware loaded it (identity
//! mapped); `take_over` builds the tables, and `main.rs` moves the kernel
//! into the direct map (`relocate`).

use core::arch::asm;
use core::sync::atomic::{AtomicU64, Ordering};

use core::sync::atomic::AtomicBool;

use crate::protection::{
    copy_on_write_entry, is_user_range, kernel_page_bits, needs_copy, user_page_entry, KernelPage, COPY_ON_WRITE, NO_EXECUTE, PRESENT, RESTRICTED,
    SHARED, USER, WRITABLE,
};
use otw_vm::kernel::memory::PageAccess;
use otw_vm::kernel::page_rights::x86_64 as rights;

// A page's rights are worked out in `page_rights`, with these bits.
const _: () = assert!(
    rights::PRESENT == PRESENT
        && rights::WRITABLE == WRITABLE
        && rights::USER == USER
        && rights::SHARED == SHARED
        && rights::COPY_ON_WRITE == COPY_ON_WRITE
        && rights::RESTRICTED == RESTRICTED
        && rights::NO_EXECUTE == NO_EXECUTE
);

pub const DIRECT_BASE: u64 = 0xFFFF_8000_0000_0000;

const WRITE_THROUGH: u64 = 1 << 3;
const NO_CACHE: u64 = 1 << 4;
const HUGE: u64 = 1 << 7;
const ADDRESS: u64 = 0x000F_FFFF_FFFF_F000;
const TWO_MIB: u64 = 2 << 20;

/// Where physical memory is seen: 0 (identity) until the kernel moves into
/// the direct map, `DIRECT_BASE` after.
static OFFSET: AtomicU64 = AtomicU64::new(0);
/// The kernel's root table (physical).
static ROOT: AtomicU64 = AtomicU64::new(0);
/// Frames for page tables before there is a heap: [next, end) physical.
static BOOT_NEXT: AtomicU64 = AtomicU64::new(0);
static BOOT_END: AtomicU64 = AtomicU64::new(0);
/// The end of what `take_over` mapped (physical, 2 MiB aligned).
static MAPPED_END: AtomicU64 = AtomicU64::new(0);
/// Whether the kernel's pages carry the no-execute bit (EFER.NXE is on
/// on every CPU).
static NX: AtomicBool = AtomicBool::new(false);

/// Whether the CPUs use the no-execute bit (the trampoline turns it on in
/// starting CPUs before they load the kernel's tables).
pub fn nx() -> bool {
    NX.load(Ordering::SeqCst)
}

fn no_execute() -> u64 {
    if nx() {
        NO_EXECUTE
    } else {
        0
    }
}

pub fn to_virtual(physical: u64) -> u64 {
    physical + OFFSET.load(Ordering::Relaxed)
}

/// The physical address of kernel memory (the heap, statics, stacks).
pub fn to_physical(virtual_address: u64) -> u64 {
    if virtual_address >= DIRECT_BASE {
        virtual_address - DIRECT_BASE
    } else {
        virtual_address
    }
}

/// The heap makes page tables from now on.
pub fn end_boot_tables() {
    BOOT_END.store(0, Ordering::SeqCst);
}

pub fn set_direct() {
    OFFSET.store(DIRECT_BASE, Ordering::SeqCst);
}

/// A zeroed 4 KiB frame for a page table; its physical address.
fn new_table() -> u64 {
    let next = BOOT_NEXT.load(Ordering::SeqCst);
    if next != 0 && next + 4096 <= BOOT_END.load(Ordering::SeqCst) {
        BOOT_NEXT.store(next + 4096, Ordering::SeqCst);
        unsafe { core::ptr::write_bytes(to_virtual(next) as *mut u8, 0, 4096) };
        return next;
    }
    let layout = core::alloc::Layout::from_size_align(4096, 4096).unwrap();
    let table = unsafe { alloc::alloc::alloc_zeroed(layout) };
    assert!(!table.is_null(), "out of memory for page tables");
    to_physical(table as u64)
}

fn table(physical: u64) -> *mut u64 {
    to_virtual(physical) as *mut u64
}

/// Build the kernel's tables in [frames, frames + size) (physical, free):
/// physical memory [0, end) both where it is and in the direct map. Loads
/// them.
pub fn take_over(end: u64, frames: u64, size: u64) {
    BOOT_NEXT.store(frames, Ordering::SeqCst);
    BOOT_END.store(frames + size, Ordering::SeqCst);
    let root = new_table();
    // Other CPUs load it while still in 32-bit code when they start.
    assert!(root < 1 << 32, "page tables above 4 GiB");
    ROOT.store(root, Ordering::SeqCst);
    let end = end.div_ceil(TWO_MIB) * TWO_MIB;
    MAPPED_END.store(end, Ordering::SeqCst);
    let mut address = 0;
    while address < end {
        map_2mib(root, address, address, 0);
        map_2mib(root, DIRECT_BASE + address, address, 0);
        address += TWO_MIB;
    }
    unsafe { asm!("mov cr3, {}", in(reg) root) };
}

/// Once the kernel runs in the direct map (before other CPUs start, with
/// EFER.NXE on if `nx`): nothing runs but the kernel's code, which nothing
/// writes. The direct map's 2 MiB pages become no-execute, but those
/// holding the kernel image, which are split into 4 KiB pages as its
/// sections say (`sections`: offset, size, kind; the rest of the image,
/// its headers and gaps, are constants; the rest of those 2 MiB, data).
/// The identity map stays only for starting CPUs: its first 2 MiB (the
/// trampoline, below 1 MiB) may run, the rest is no-execute.
pub fn protect_kernel_memory(image: u64, image_size: u64, sections: &[(u64, u64, KernelPage)], nx: bool) {
    NX.store(nx, Ordering::SeqCst);
    let root = ROOT.load(Ordering::SeqCst);
    let end = MAPPED_END.load(Ordering::SeqCst);
    let image = to_physical(image);
    let image_end = image + image_size;
    let mut chunk = 0;
    while chunk < end {
        let in_image = chunk < image_end && chunk + TWO_MIB > image;
        let pd = walk(root, DIRECT_BASE + chunk, &[39, 30]);
        unsafe {
            let entry = pd.add((chunk >> 21 & 511) as usize);
            if in_image {
                let pt = new_table();
                for i in 0..512u64 {
                    let page = chunk + i * 4096;
                    let kind = if page >= image && page < image_end {
                        let offset = page - image;
                        sections
                            .iter()
                            .find(|&&(start, size, _)| offset >= start && offset < start + size)
                            .map_or(KernelPage::Constant, |&(_, _, kind)| kind)
                    } else {
                        KernelPage::Data
                    };
                    *table(pt).add(i as usize) = page | kernel_page_bits(kind, nx);
                }
                *entry = pt | PRESENT | WRITABLE;
            } else if *entry & PRESENT != 0 && *entry & HUGE != 0 {
                *entry |= no_execute();
            }
            if chunk != 0 {
                let identity = walk(root, chunk, &[39, 30]).add((chunk >> 21 & 511) as usize);
                if *identity & PRESENT != 0 {
                    *identity |= no_execute();
                }
            }
        }
        chunk += TWO_MIB;
    }
    // No global pages: reloading CR3 forgets every old translation.
    unsafe { asm!("mov {0}, cr3", "mov cr3, {0}", out(reg) _) };
}

/// The effective entry bits for a kernel address (in the kernel's tables):
/// writable and no-execute as the walk down to its page says, or None if
/// unmapped.
pub fn kernel_access(address: u64) -> Option<(bool, bool)> {
    let mut current = ROOT.load(Ordering::SeqCst);
    let (mut writable, mut no_execute) = (true, false);
    for shift in [39u64, 30, 21, 12] {
        let entry = unsafe { *table(current).add((address >> shift & 511) as usize) };
        if entry & PRESENT == 0 {
            return None;
        }
        writable &= entry & WRITABLE != 0;
        no_execute |= entry & NO_EXECUTE != 0;
        if shift == 12 || (shift == 21 && entry & HUGE != 0) {
            break;
        }
        current = entry & ADDRESS;
    }
    Some((writable, no_execute))
}

/// The kernel's root table (physical).
pub fn page_table_root() -> u64 {
    ROOT.load(Ordering::SeqCst)
}

/// The physical address of the root page table currently loaded on this CPU.
pub fn current_root() -> u64 {
    let current: u64;
    unsafe { asm!("mov {}, cr3", out(reg) current, options(nomem, nostack, preserves_flags)) };
    current & !0xFFF
}

/// Load `wanted` as this CPU's active page table root if it is not already loaded.
pub fn activate_root(wanted: u64) {
    if current_root() != wanted {
        unsafe { asm!("mov cr3, {}", in(reg) wanted) };
    }
}

/// The kernel's own tables down to `levels`, made where missing. They are
/// for the kernel alone (no user bit at any level: programs cannot reach
/// the direct map, the heap, stacks, the framebuffer or devices' registers,
/// not even to read).
fn walk(root: u64, address: u64, levels: &[u64]) -> *mut u64 {
    let mut current = root;
    for &shift in levels {
        let entry = unsafe { table(current).add((address >> shift & 511) as usize) };
        unsafe {
            if *entry & PRESENT == 0 {
                *entry = new_table() | PRESENT | WRITABLE;
            }
            current = *entry & ADDRESS;
        }
    }
    table(current)
}

fn map_2mib(root: u64, virtual_address: u64, physical: u64, flags: u64) {
    let pd = walk(root, virtual_address, &[39, 30]);
    unsafe { *pd.add((virtual_address >> 21 & 511) as usize) = physical | PRESENT | WRITABLE | HUGE | flags };
}

/// Map device memory or the framebuffer: never code.
fn map_2mib_data(root: u64, virtual_address: u64, physical: u64, flags: u64) {
    map_2mib(root, virtual_address, physical, flags | no_execute());
}

/// The page attribute table: entry 1 (page tables' write-through bit
/// alone) becomes write-combining, for the framebuffer; the rest keep
/// their power-on meaning. Every CPU loads the same table.
pub fn load_page_attributes() {
    // WB, WC, UC-, UC, WB, WT, UC-, UC
    crate::arch::write_msr(0x277, 0x0007_0406_0007_0106);
}

fn remap(physical: u64, size: u64, flags: u64) -> u64 {
    let root = ROOT.load(Ordering::SeqCst);
    let start = physical / TWO_MIB * TWO_MIB;
    let end = (physical + size).div_ceil(TWO_MIB) * TWO_MIB;
    let mut page = start;
    while page < end {
        let virtual_address = to_virtual(page);
        map_2mib_data(root, virtual_address, page, flags);
        unsafe { asm!("invlpg [{}]", in(reg) virtual_address) };
        page += TWO_MIB;
    }
    to_virtual(physical)
}

/// Map the framebuffer write-combining: writes to it are batched rather
/// than sent one at a time, which is what makes drawing fast on real
/// hardware. Returns where it is mapped.
pub fn map_framebuffer(physical: u64, size: u64) -> u64 {
    let address = remap(physical, size, WRITE_THROUGH);
    unsafe { asm!("wbinvd") };
    address
}

/// The kernel's page entry for `address` and whether it is a large page
/// (what decides its memory type with IA32_PAT: the About page, #1770).
pub fn kernel_entry(address: u64) -> Option<(u64, bool)> {
    let mut current = ROOT.load(Ordering::SeqCst);
    for shift in [39u64, 30, 21, 12] {
        let entry = unsafe { *table(current).add((address >> shift & 511) as usize) };
        if entry & PRESENT == 0 {
            return None;
        }
        if shift == 12 || (shift != 39 && entry & HUGE != 0) {
            return Some((entry, shift != 12));
        }
        current = entry & ADDRESS;
    }
    None
}

/// Make device registers at physical [address, address + size) reachable,
/// uncached; returns where.
pub fn map_device(physical: u64, size: u64) -> u64 {
    remap(physical, size, NO_CACHE | WRITE_THROUGH)
}

// ── Processes' address spaces ──

/// Each CPU's count of flush interrupts handled (`cpu_acks`).
static FLUSHES: crate::cpu_acks::Acks = crate::cpu_acks::Acks::new();

/// This CPU emptied its translation cache (its flush interrupt's handler).
pub fn flush_done() {
    FLUSHES.handled(crate::apic::cpu_index());
}

/// Make every other CPU forget cached translations, and wait until they
/// have (before freed pages are given out again). Being interrupted also
/// drains each CPU's store buffer: this is the memory barrier across CPUs
/// too (`flush_write_buffers`).
fn shootdown() {
    let count = crate::apic::cpu_count();
    if count < 2 {
        core::sync::atomic::fence(Ordering::SeqCst);
        return;
    }
    let deadline = crate::apic::now_us() + 100_000;
    FLUSHES.interrupt_others(
        crate::apic::cpu_index(),
        count,
        |index| {
            if let Some(id) = crate::apic::apic_id_of(index) {
                crate::apic::send_ipi(id, crate::arch::FLUSH_VECTOR as u32);
            }
        },
        || crate::apic::now_us() >= deadline,
    );
}

/// `FlushProcessWriteBuffers`: every other CPU interrupted (which drains
/// its store buffer), and each has answered (#468).
pub fn flush_write_buffers() {
    shootdown();
}

/// A process's page tables: its lower half (4 KiB pages), the kernel's
/// upper half.
pub struct AddressSpace {
    pub root: u64,
    /// Data must not run as code (DEP): program pages are made no-execute,
    /// and code may run in a page once the process says it may
    /// (`allow_execute`).
    no_execute: AtomicBool,
    /// The kernel's copies made without the process's lock, waited for
    /// before a frame that left the map can go (#2339): the rule is
    /// `otw_kernel::frame_readers`.
    frames: otw_vm::kernel::frame_readers::Frames,
}

impl AddressSpace {
    /// The space's readers and generation (`otw_kernel::frame_readers`).
    pub fn frames(&self) -> &otw_vm::kernel::frame_readers::Frames {
        &self.frames
    }

    /// Pages left the map (their entries cleared, or a frame replaced):
    /// off every other CPU's translation cache, and past every copy the
    /// kernel is making without the process's lock (#2339), before a
    /// frame is freed or handed on. The flush interrupt alone does not
    /// stop such a copy (it is answered in the middle of one), and its
    /// wait gives up on a CPU that keeps interrupts off; the readers'
    /// wait does not.
    fn changed(&self) {
        shootdown();
        self.frames.retire();
    }

    pub fn new() -> Self {
        let root = new_table();
        // The upper half is the kernel's own tables, shared: its entries
        // have no user bit (so program code cannot reach the kernel), and
        // the tables under them never hold a program's pages (`entry`), so
        // no process sees another's memory through them.
        let kernel = table(ROOT.load(Ordering::SeqCst));
        unsafe {
            for i in 256..512 {
                *table(root).add(i) = *kernel.add(i);
            }
        }
        Self { root, no_execute: AtomicBool::new(false), frames: otw_vm::kernel::frame_readers::Frames::new() }
    }

    /// Keep data from running as code in this process (if the CPUs have
    /// the no-execute bit), before its pages are made.
    pub fn keep_data_from_running(&self) -> bool {
        let on = nx();
        self.no_execute.store(on, Ordering::SeqCst);
        on
    }

    pub fn keeps_data_from_running(&self) -> bool {
        self.no_execute.load(Ordering::Relaxed)
    }

    /// Start or stop keeping data from running while the program runs
    /// (its SetProcessDEPPolicy; a 32-bit program, so its pages are below
    /// 4 GiB). On: every page it has loses the right to run code, to get
    /// it back page by page as at the start (the fault asks the
    /// subsystem). Off: pages keep their no-execute bit until code runs
    /// there, then lose it (`may_run`). False without the no-execute bit.
    pub fn set_keep_data_from_running(&self, on: bool) -> bool {
        if on && !nx() {
            return false;
        }
        let was = self.no_execute.swap(on, Ordering::SeqCst);
        if on && !was {
            self.forbid_execute(0, 1 << 32);
        }
        true
    }

    /// A new program page's entry.
    fn user_entry(&self, physical: u64, shared: bool) -> u64 {
        user_page_entry(physical, shared) | if self.keeps_data_from_running() { NO_EXECUTE } else { 0 }
    }

    /// Let code run in the page at `address` (true), if it is mapped.
    pub fn allow_execute(&self, address: u64) -> bool {
        let Some(entry) = self.entry(address, false) else { return false };
        unsafe {
            if *entry & PRESENT == 0 {
                return false;
            }
            // From no-execute to execute: a CPU with the old translation
            // faults again and finds this one.
            *entry &= !NO_EXECUTE;
        }
        true
    }

    /// Whether code may run in the mapped page at `address`.
    pub fn may_execute(&self, address: u64) -> bool {
        self.entry(address, false).is_some_and(|entry| unsafe { *entry & PRESENT != 0 && *entry & NO_EXECUTE == 0 })
    }

    /// Code may no longer run in [address, address + size) until allowed
    /// again (its protection changed).
    pub fn forbid_execute(&self, address: u64, size: u64) {
        if !self.keeps_data_from_running() {
            return;
        }
        let mut page = address & !0xFFF;
        let end = address.saturating_add(size).saturating_add(0xFFF) & !0xFFF;
        let mut changed = false;
        while page < end {
            if let Some(entry) = self.entry(page, false) {
                unsafe {
                    if *entry & PRESENT != 0 && *entry & NO_EXECUTE == 0 {
                        *entry |= NO_EXECUTE;
                        asm!("invlpg [{}]", in(reg) page);
                        changed = true;
                    }
                }
            }
            page += 4096;
        }
        if changed {
            // Other CPUs running the program may still let code run there.
            shootdown();
        }
    }

    /// The entry for the 4 KiB page at `address`, made if `make`. Only in
    /// the program's half: the upper half's tables are the kernel's, shared
    /// by every process (and map 2 MiB pages, which are no tables to walk),
    /// so an address there, which a program can hand to a system call, has
    /// no entry here.
    fn entry(&self, address: u64, make: bool) -> Option<*mut u64> {
        if !is_user_range(address, 1) {
            return None;
        }
        let mut current = self.root;
        for shift in [39u64, 30, 21] {
            let entry = unsafe { table(current).add((address >> shift & 511) as usize) };
            unsafe {
                if *entry & PRESENT == 0 {
                    if !make {
                        return None;
                    }
                    *entry = new_table() | PRESENT | WRITABLE | USER;
                }
                current = *entry & ADDRESS;
            }
        }
        Some(unsafe { table(current).add((address >> 12 & 511) as usize) })
    }

    /// Map fresh zeroed pages over [address, address + size) (pages
    /// already mapped are kept).
    pub fn map(&self, address: u64, size: u64) -> bool {
        let start = address & !0xFFF;
        let end = (address + size + 0xFFF) & !0xFFF;
        let layout = core::alloc::Layout::from_size_align(4096, 4096).unwrap();
        let mut page = start;
        while page < end {
            let Some(entry) = self.entry(page, true) else { return false };
            unsafe {
                if *entry & PRESENT == 0 {
                    let frame = alloc::alloc::alloc_zeroed(layout);
                    if frame.is_null() {
                        return false;
                    }
                    *entry = self.user_entry(to_physical(frame as u64), false);
                }
            }
            page += 4096;
        }
        true
    }

    /// Unmap [address, address + size), freeing the frames (after every
    /// other CPU running this program has forgotten them).
    pub fn unmap(&self, address: u64, size: u64) {
        self.unmap_runs(&[(address, size)]);
    }

    /// Unmap every (address, size) of `runs`, freeing the frames, after
    /// one round of the other CPUs for all of them (#2284: the pages a
    /// decommit gives back lie apart). None when no page was mapped:
    /// no CPU caches a translation of a page that is not there (a page
    /// made when first touched is mapped over nothing).
    pub fn unmap_runs(&self, runs: &[(u64, u64)]) {
        let mut frames = alloc::vec::Vec::new();
        let mut cleared = false;
        for &(address, size) in runs {
            cleared |= self.unmap_pages(address, size, &mut frames);
        }
        if !cleared {
            return;
        }
        // Also when no frame is the space's own: a shared one goes with
        // its section, or back to the committed memory it is of, once
        // this returns (`unmap_shared`, `discard_at`).
        self.changed();
        let layout = core::alloc::Layout::from_size_align(4096, 4096).unwrap();
        for frame in frames {
            unsafe { alloc::alloc::dealloc(to_virtual(frame) as *mut u8, layout) };
        }
    }

    /// Clear the entries, adding the frames this space owned to `frames`;
    /// whether any page was mapped.
    fn unmap_pages(&self, address: u64, size: u64, frames: &mut alloc::vec::Vec<u64>) -> bool {
        let mut cleared = false;
        let mut page = address & !0xFFF;
        let end = (address + size + 0xFFF) & !0xFFF;
        while page < end {
            if let Some(entry) = self.entry(page, false) {
                unsafe {
                    if *entry & PRESENT != 0 {
                        if *entry & SHARED == 0 {
                            frames.push(*entry & ADDRESS);
                        }
                        *entry = 0;
                        asm!("invlpg [{}]", in(reg) page);
                        cleared = true;
                    }
                }
            }
            page += 4096;
        }
        cleared
    }

    /// Give back the program's own pages in the whole pages [start, end)
    /// (memory it decommitted or discarded, #2284): unmapped and freed,
    /// to be made again, zeroed, when next touched (`map`). A page whose
    /// frame is another's (a section, an image's page shared
    /// copy-on-write) or whose rights are cut (a guard page) stays, and is
    /// added to `kept`: zeros are written there. How many frames went.
    pub fn drop_private(&self, start: u64, end: u64, kept: &mut alloc::vec::Vec<u64>) -> usize {
        let mut frames = alloc::vec::Vec::new();
        let mut page = start;
        while page < end {
            if let Some(entry) = self.entry(page, false) {
                unsafe {
                    if *entry & PRESENT != 0 {
                        if *entry & (SHARED | COPY_ON_WRITE | RESTRICTED) != 0 {
                            kept.push(page);
                        } else {
                            frames.push(*entry & ADDRESS);
                            *entry = 0;
                            asm!("invlpg [{}]", in(reg) page);
                        }
                    }
                }
            }
            page += 4096;
        }
        if frames.is_empty() {
            return 0;
        }
        // Before a frame is given out again: other CPUs running the
        // program may still reach it, and so may a copy of the kernel's.
        self.changed();
        let layout = core::alloc::Layout::from_size_align(4096, 4096).unwrap();
        for &frame in &frames {
            unsafe { alloc::alloc::dealloc(to_virtual(frame) as *mut u8, layout) };
        }
        frames.len()
    }

    /// Map [address, address + size) onto the physical frames from
    /// `physical` (memory owned by someone else: a shared section). Pages
    /// already there are given back.
    pub fn map_frames(&self, address: u64, physical: u64, size: u64) -> bool {
        self.unmap(address, size);
        let mut offset = 0;
        while offset < size {
            let Some(entry) = self.entry(address + offset, true) else { return false };
            unsafe {
                *entry = self.user_entry(physical + offset, true);
                asm!("invlpg [{}]", in(reg) address + offset);
            }
            offset += 4096;
        }
        true
    }

    /// Map the pages at `pages` (frames others map too: a shared image)
    /// from `address` copy-on-write: read-only until written. Pages already
    /// there are given back.
    pub fn map_copy_on_write(&self, address: u64, pages: &[u64]) -> bool {
        self.unmap(address, pages.len() as u64 * 4096);
        let mut offset = 0;
        for &page in pages {
            let Some(entry) = self.entry(address + offset, true) else { return false };
            unsafe {
                *entry = copy_on_write_entry(page) | if self.keeps_data_from_running() { NO_EXECUTE } else { 0 };
                asm!("invlpg [{}]", in(reg) address + offset);
            }
            offset += 4096;
        }
        true
    }

    /// What the program may do with the pages of [address, address +
    /// size) that are mapped (#1408): a read-only or no-access page faults
    /// on the program's write (or access) as its access violation; the
    /// kernel still writes it (`translate_for_write`).
    pub fn set_access(&self, address: u64, size: u64, access: PageAccess) -> bool {
        let mut page = address & !0xFFF;
        let end = address.saturating_add(size).saturating_add(0xFFF) & !0xFFF;
        let mut changed = false;
        while page < end {
            if let Some(entry) = self.entry(page, false) {
                unsafe {
                    let new = rights::with_access(*entry, access);
                    if new != *entry {
                        *entry = new;
                        asm!("invlpg [{}]", in(reg) page);
                        changed = true;
                    }
                }
            }
            page += 4096;
        }
        if changed {
            // Other CPUs running the program may still have the old rights.
            shootdown();
        }
        true
    }

    /// Make the page at `address` writable for the program's write fault
    /// if it is a copy-on-write page: a copy of the shared frame of this
    /// process's own. False when it is not mapped, the program may not
    /// write it (#1408) or no memory is left for the copy.
    pub fn copy_on_write(&self, address: u64) -> bool {
        self.make_own(address, false)
    }

    /// `copy_on_write`, for the program (`kernel` false) or for the
    /// kernel's own write, which a page the program may only read does not
    /// stop (its copy stays as read-only to the program).
    fn make_own(&self, address: u64, kernel: bool) -> bool {
        let Some(entry) = self.entry(address, false) else { return false };
        let old = unsafe { *entry };
        if old & PRESENT == 0 {
            return false;
        }
        if !needs_copy(old) {
            // Writable already (another CPU copied it meanwhile), or not.
            return if kernel { rights::kernel_writes(old) } else { old & WRITABLE != 0 };
        }
        if !kernel && !rights::program_copies(old) {
            return false;
        }
        let layout = core::alloc::Layout::from_size_align(4096, 4096).unwrap();
        let frame = unsafe { alloc::alloc::alloc(layout) };
        if frame.is_null() {
            return false;
        }
        unsafe {
            core::ptr::copy_nonoverlapping(to_virtual(old & ADDRESS) as *const u8, frame, 4096);
            *entry = rights::copied(old, to_physical(frame as u64));
            asm!("invlpg [{}]", in(reg) address & !0xFFF);
        }
        // Other CPUs running the program still see the shared frame (and
        // a copy of the kernel's may: the frame's owner frees it only
        // after this).
        self.changed();
        true
    }

    /// Where the kernel reaches the byte at `address`, if mapped.
    pub fn translate(&self, address: u64) -> Option<*mut u8> {
        let entry = self.entry(address, false)?;
        let value = unsafe { *entry };
        (value & PRESENT != 0).then(|| (to_virtual(value & ADDRESS) + (address & 0xFFF)) as *mut u8)
    }

    /// Where the kernel may write the byte at `address` without changing
    /// the page tables: mapped and writable already (not a page shared
    /// copy-on-write). What a call made without the process's lock uses.
    pub fn translate_writable(&self, address: u64) -> Option<*mut u8> {
        let entry = self.entry(address, false)?;
        let value = unsafe { *entry };
        (value & PRESENT != 0 && value & WRITABLE != 0 && !needs_copy(value)).then(|| (to_virtual(value & ADDRESS) + (address & 0xFFF)) as *mut u8)
    }

    pub fn is_mapped(&self, address: u64) -> bool {
        self.translate(address).is_some()
    }

    /// Copy out of the process's memory.
    pub fn read(&self, address: u64, buffer: &mut [u8]) -> bool {
        let mut done = 0;
        while done < buffer.len() {
            let at = address + done as u64;
            let Some(pointer) = self.translate(at) else { return false };
            let n = (buffer.len() - done).min(4096 - (at & 0xFFF) as usize);
            unsafe { core::ptr::copy_nonoverlapping(pointer, buffer.as_mut_ptr().add(done), n) };
            done += n;
        }
        true
    }

    /// Where the kernel writes the byte at `address` for the program: a
    /// copy-on-write page is copied first.
    pub fn translate_for_write(&self, address: u64) -> Option<*mut u8> {
        if !self.make_own(address, true) {
            return None;
        }
        self.translate(address)
    }

    /// Copy into the process's memory.
    pub fn write(&self, address: u64, bytes: &[u8]) -> bool {
        let mut done = 0;
        while done < bytes.len() {
            let at = address + done as u64;
            let Some(pointer) = self.translate_for_write(at) else { return false };
            let n = (bytes.len() - done).min(4096 - (at & 0xFFF) as usize);
            unsafe { core::ptr::copy_nonoverlapping(bytes.as_ptr().add(done), pointer, n) };
            done += n;
        }
        true
    }

    pub fn flush_instruction_cache(&self, _address: u64, _size: u64) {}

    pub fn activate(&self) {
        activate_root(self.root);
    }
}

impl AddressSpace {
    /// Free the program's pages and tables (the lower half), leaving an
    /// empty space: what `Drop` does, without dropping (#364: the space of
    /// a process given up lives in its runner, on a task's stack that is
    /// never unwound). Returns how many 4 KiB frames went.
    ///
    /// # Safety
    /// No CPU may have this space's tables loaded, or run or look at
    /// anything in it, from here on.
    pub unsafe fn release(&self) -> usize {
        let layout = core::alloc::Layout::from_size_align(4096, 4096).unwrap();
        unsafe fn free_level(physical: u64, level: u32, layout: core::alloc::Layout, freed: &mut usize) {
            let t = table(physical);
            for i in 0..512 {
                let entry = *t.add(i);
                if entry & PRESENT == 0 {
                    continue;
                }
                if level > 1 {
                    free_level(entry & ADDRESS, level - 1, layout, freed);
                } else if entry & SHARED == 0 {
                    alloc::alloc::dealloc(to_virtual(entry & ADDRESS) as *mut u8, layout);
                    *freed += 1;
                }
            }
            alloc::alloc::dealloc(t as *mut u8, layout);
            *freed += 1;
        }
        let mut freed = 0;
        unsafe {
            let root = table(self.root);
            for i in 0..256 {
                let entry = *root.add(i);
                if entry & PRESENT != 0 {
                    *root.add(i) = 0;
                    free_level(entry & ADDRESS, 3, layout, &mut freed);
                }
            }
        }
        freed
    }
}

impl Drop for AddressSpace {
    fn drop(&mut self) {
        // The kernel's tables become current again before this.
        unsafe {
            self.release();
            alloc::alloc::dealloc(table(self.root) as *mut u8, core::alloc::Layout::from_size_align(4096, 4096).unwrap());
        }
    }
}
