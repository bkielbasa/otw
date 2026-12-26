//! ARMv8-A 4 KiB granule stage-1 paging: split TTBR0_EL1 (boot identity / user
//! processes) and TTBR1_EL1 (kernel higher-half direct map and MMIO/framebuffer).

#![allow(dead_code)]

use core::arch::asm;
use core::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use crate::arch::tables::{
    ADDR_MASK_2M, ADDR_MASK_4K, AF, AP_RW_EL0, AP_RW_EL1, DESC_PAGE, DESC_TABLE, DESC_VALID,
    MAIR_VALUE, PXN, SH_INNER, SOFTWARE_SHARED, UXN, block_2m_desc, copied_cow_desc,
    cow_page_desc, device_page_desc, kernel_page_desc, needs_cow, tcr_el1, user_page_desc,
};
use crate::protection::KernelPage;
use otw_vm::kernel::memory::PageAccess;
use otw_vm::kernel::page_rights::aarch64 as rights;

// A page's rights are worked out in `page_rights`, with these bits.
const _: () = {
    use crate::arch::tables::{AP_RO_EL0, AP_RO_EL1, SOFTWARE_COW, SOFTWARE_RESTRICTED};
    assert!(
        rights::DESC_VALID == DESC_VALID
            && rights::DESC_PAGE == DESC_PAGE
            && rights::AP_RW_EL0 == AP_RW_EL0
            && rights::AP_RW_EL1 == AP_RW_EL1
            && rights::AP_RO_EL0 == AP_RO_EL0
            && rights::AP_RO_EL1 == AP_RO_EL1
            && rights::UXN == UXN
            && rights::SOFTWARE_COW == SOFTWARE_COW
            && rights::SOFTWARE_RESTRICTED == SOFTWARE_RESTRICTED
    );
};
use crate::sync::SpinLock;

pub const DIRECT_BASE: u64 = 0xFFFF_8000_0000_0000;
pub const DEVICE_BASE: u64 = 0xFFFF_C000_0000_0000;

const TWO_MIB: u64 = 2 << 20;
const FOUR_KIB: u64 = 4096;

static DIRECT: AtomicBool = AtomicBool::new(false);
static BOOT_TABLES: AtomicBool = AtomicBool::new(true);
static BOOT_NEXT: AtomicU64 = AtomicU64::new(0);
static BOOT_END: AtomicU64 = AtomicU64::new(0);

static BOOT_TTBR0: AtomicU64 = AtomicU64::new(0);
static DEFAULT_TTBR0: AtomicU64 = AtomicU64::new(0);
static KERNEL_TTBR1: AtomicU64 = AtomicU64::new(0);
static TCR_CACHED: AtomicU64 = AtomicU64::new(0);
static SCTLR_CACHED: AtomicU64 = AtomicU64::new(0);
static NEXT_DEVICE_VA: AtomicU64 = AtomicU64::new(DEVICE_BASE);

struct DeviceCache {
    entries: [(u64, u64, u64); 64],
    count: usize,
}

static DEVICE_CACHE: SpinLock<DeviceCache> = SpinLock::new(DeviceCache {
    entries: [(0, 0, 0); 64],
    count: 0,
});

pub fn nx() -> bool {
    true
}

pub fn to_virtual(physical: u64) -> u64 {
    if DIRECT.load(Ordering::Relaxed) {
        physical + DIRECT_BASE
    } else {
        physical
    }
}

pub fn to_physical(va: u64) -> u64 {
    va.checked_sub(DIRECT_BASE).unwrap_or(va)
}

pub fn set_direct() {
    DIRECT.store(true, Ordering::SeqCst);
}

pub fn end_boot_tables() {
    BOOT_TABLES.store(false, Ordering::SeqCst);
}

pub fn load_page_attributes() {}

/// Each CPU's count of SGI 1 handled (`cpu_acks`).
static FLUSHES: crate::cpu_acks::Acks = crate::cpu_acks::Acks::new();

/// This CPU handled SGI 1 (its translations flushed, `dsb ish` run).
pub fn flush_done() {
    FLUSHES.handled(crate::apic::cpu_index());
}

/// `FlushProcessWriteBuffers`: every other CPU interrupted with SGI 1
/// (its handler's `dsb ish` makes what that CPU wrote before visible),
/// and each has answered (#468). Translations need no interrupt here
/// (`tlbi ...is` reaches every CPU), memory ordering does.
pub fn flush_write_buffers() {
    let count = crate::apic::cpu_count();
    unsafe { core::arch::asm!("dsb ish", options(nostack)) };
    if count < 2 {
        return;
    }
    let deadline = crate::apic::now_us() + 100_000;
    FLUSHES.interrupt_others(crate::apic::cpu_index(), count, |index| crate::apic::send_sgi(index, 1), || crate::apic::now_us() >= deadline);
}

pub fn kernel_ttbr1() -> u64 {
    KERNEL_TTBR1.load(Ordering::SeqCst)
}

pub fn boot_ttbr0() -> u64 {
    BOOT_TTBR0.load(Ordering::SeqCst)
}

pub fn empty_ttbr0() -> u64 {
    DEFAULT_TTBR0.load(Ordering::SeqCst)
}

pub fn mair_value() -> u64 {
    MAIR_VALUE
}

pub fn tcr_value() -> u64 {
    TCR_CACHED.load(Ordering::SeqCst)
}

pub fn sctlr_value() -> u64 {
    SCTLR_CACHED.load(Ordering::SeqCst)
}

pub fn page_table_root() -> u64 {
    DEFAULT_TTBR0.load(Ordering::SeqCst)
}

pub fn current_root() -> u64 {
    let v: u64;
    unsafe {
        asm!("mrs {}, ttbr0_el1", out(reg) v, options(nomem, nostack, preserves_flags));
    }
    v & ADDR_MASK_4K
}

pub fn activate_root(wanted: u64) {
    if current_root() != wanted {
        unsafe {
            asm!(
                "dsb ishst",
                "msr ttbr0_el1, {wanted}",
                "isb",
                "tlbi vmalle1is",
                "ic iallu",
                "dsb ish",
                "isb",
                wanted = in(reg) wanted,
                options(nostack, preserves_flags),
            );
        }
    }
}

fn flush_tlb_all() {
    unsafe {
        asm!(
            "dsb ishst",
            "tlbi vmalle1is",
            "dsb ish",
            "isb",
            options(nostack, preserves_flags),
        );
    }
}

fn normal_nc_page_desc(phys: u64) -> u64 {
    (phys & ADDR_MASK_4K) | DESC_VALID | DESC_PAGE | (1 << 2) | SH_INNER | AF | AP_RW_EL1 | PXN | UXN
}

fn table(physical: u64) -> *mut u64 {
    to_virtual(physical) as *mut u64
}

fn new_table() -> u64 {
    let phys = if BOOT_TABLES.load(Ordering::SeqCst) {
        let phys = BOOT_NEXT.fetch_add(FOUR_KIB, Ordering::SeqCst);
        let end = BOOT_END.load(Ordering::SeqCst);
        assert!(phys + FOUR_KIB <= end, "boot page table frames exhausted");
        unsafe {
            core::ptr::write_bytes(to_virtual(phys) as *mut u8, 0, FOUR_KIB as usize);
        }
        phys
    } else {
        let layout = core::alloc::Layout::from_size_align(FOUR_KIB as usize, FOUR_KIB as usize).unwrap();
        let ptr = unsafe { alloc::alloc::alloc_zeroed(layout) };
        assert!(!ptr.is_null(), "out of memory allocating page table");
        to_physical(ptr as u64)
    };
    unsafe { asm!("dsb ishst", options(nostack, preserves_flags)) };
    phys
}

unsafe fn walk_to_l2(root: u64, va: u64, make: bool) -> Option<*mut u64> {
    let mut current = root;
    for shift in [39u64, 30] {
        let slot = table(current).add(((va >> shift) & 0x1FF) as usize);
        if (*slot & DESC_VALID) == 0 {
            if !make {
                return None;
            }
            *slot = new_table() | DESC_VALID | DESC_TABLE;
        } else if (*slot & DESC_TABLE) == 0 {
            return None;
        }
        current = *slot & ADDR_MASK_4K;
    }
    Some(table(current).add(((va >> 21) & 0x1FF) as usize))
}

unsafe fn split_l2_block(l2_slot: *mut u64) -> u64 {
    let old = *l2_slot;
    let block_phys = old & ADDR_MASK_2M;
    let attrs = old & !(ADDR_MASK_4K | 0b11);
    let l3_phys = new_table();
    let l3 = table(l3_phys);
    for i in 0..512usize {
        let page_phys = block_phys + (i as u64) * FOUR_KIB;
        *l3.add(i) = (page_phys & ADDR_MASK_4K) | attrs | DESC_VALID | DESC_PAGE;
    }
    asm!("dsb ishst", options(nostack, preserves_flags));
    *l2_slot = l3_phys | DESC_VALID | DESC_TABLE;
    l3_phys
}

unsafe fn map_2m_in_root(root: u64, va: u64, desc: u64) {
    let l2_slot = walk_to_l2(root, va, true).expect("L2 walk failed");
    *l2_slot = desc;
}

unsafe fn map_4k_in_root(root: u64, va: u64, desc: u64) {
    let l2_slot = walk_to_l2(root, va, true).expect("L2 walk failed");
    let l3_phys = if (*l2_slot & DESC_VALID) == 0 {
        let t = new_table();
        *l2_slot = t | DESC_VALID | DESC_TABLE;
        t
    } else if (*l2_slot & DESC_TABLE) == 0 {
        split_l2_block(l2_slot)
    } else {
        *l2_slot & ADDR_MASK_4K
    };
    *table(l3_phys).add(((va >> 12) & 0x1FF) as usize) = desc;
}

unsafe fn map_wb_range(boot_ttbr0: u64, kernel_ttbr1: u64, start: u64, size: u64) {
    if size == 0 {
        return;
    }
    let aligned_start = start & !(TWO_MIB - 1);
    let aligned_end = start.saturating_add(size).div_ceil(TWO_MIB) * TWO_MIB;
    let mut chunk = aligned_start;
    while chunk < aligned_end {
        let desc = block_2m_desc(chunk, 0, true);
        map_2m_in_root(boot_ttbr0, chunk, desc);
        map_2m_in_root(kernel_ttbr1, DIRECT_BASE + chunk, desc);
        chunk += TWO_MIB;
    }
}

pub fn take_over_arm64(regions: &[crate::Region], fb: (u64, u64), frames: u64, size: u64) {
    BOOT_NEXT.store(frames, Ordering::SeqCst);
    BOOT_END.store(frames + size, Ordering::SeqCst);
    let boot_ttbr0 = new_table();
    let kernel_ttbr1 = new_table();
    BOOT_TTBR0.store(boot_ttbr0, Ordering::SeqCst);
    DEFAULT_TTBR0.store(boot_ttbr0, Ordering::SeqCst);
    KERNEL_TTBR1.store(kernel_ttbr1, Ordering::SeqCst);

    unsafe {
        map_wb_range(boot_ttbr0, kernel_ttbr1, frames, size);
        for r in regions {
            if ((1..=10).contains(&r.kind) && r.kind != 8) || r.wb {
                map_wb_range(boot_ttbr0, kernel_ttbr1, r.start, r.size);
            }
        }
        if fb.0 != 0 && fb.1 != 0 {
            let fb_start = fb.0 & !0xFFF;
            let fb_end = fb.0.saturating_add(fb.1).div_ceil(FOUR_KIB) * FOUR_KIB;
            let mut p = fb_start;
            while p < fb_end {
                let desc = normal_nc_page_desc(p);
                map_4k_in_root(boot_ttbr0, p, desc);
                map_4k_in_root(kernel_ttbr1, DIRECT_BASE + p, desc);
                p += FOUR_KIB;
            }
        }

        let mmfr0: u64;
        asm!("mrs {}, id_aa64mmfr0_el1", out(reg) mmfr0, options(nomem, nostack, preserves_flags));
        let tcr = tcr_el1(mmfr0 & 0xF);
        TCR_CACHED.store(tcr, Ordering::SeqCst);

        asm!(
            "dsb ishst",
            "msr mair_el1, {mair}",
            "msr tcr_el1, {tcr}",
            "msr ttbr0_el1, {ttbr0}",
            "msr ttbr1_el1, {ttbr1}",
            "isb",
            "tlbi vmalle1",
            "dsb ish",
            "isb",
            mair = in(reg) MAIR_VALUE,
            tcr = in(reg) tcr,
            ttbr0 = in(reg) boot_ttbr0,
            ttbr1 = in(reg) kernel_ttbr1,
            options(nostack, preserves_flags),
        );

        let mut sctlr: u64;
        asm!("mrs {}, sctlr_el1", out(reg) sctlr, options(nomem, nostack, preserves_flags));
        // Enable MMU (M=0), D/I caches (C=2, I=12), SP alignment (SA=3, SA0=4),
        // EL0 DC ZVA (DZE=14), EL0 CTR_EL0 reads (UCT=15), EL0 WFE (nTWE=18),
        // and EL0 cache maintenance (UCI=26); keep alignment trapping (A=1),
        // EL0 DAIF writes (UMA=9), WXN (19), and big-endian (E0E=24, EE=25) off.
        let set_bits = (1u64 << 0)
            | (1u64 << 2)
            | (1u64 << 3)
            | (1u64 << 4)
            | (1u64 << 12)
            | (1u64 << 14)
            | (1u64 << 15)
            | (1u64 << 18)
            | (1u64 << 26);
        let clear_bits = (1u64 << 1) | (1u64 << 9) | (1u64 << 19) | (1u64 << 24) | (1u64 << 25);
        sctlr = (sctlr | set_bits) & !clear_bits;
        SCTLR_CACHED.store(sctlr, Ordering::SeqCst);
        asm!(
            "msr sctlr_el1, {sctlr}",
            "isb",
            sctlr = in(reg) sctlr,
            options(nostack, preserves_flags),
        );
    }
}

pub fn map_device(physical: u64, size: u64) -> u64 {
    if size == 0 {
        return 0;
    }
    let offset = physical & 0xFFF;
    let phys_page = physical & !0xFFF;
    let end = physical.saturating_add(size).div_ceil(FOUR_KIB) * FOUR_KIB;
    let pages = (end - phys_page) / FOUR_KIB;

    let mut cache = DEVICE_CACHE.lock();
    for i in 0..cache.count {
        let (cached_phys, cached_pages, cached_va) = cache.entries[i];
        if cached_va != 0 && cached_phys == phys_page && cached_pages >= pages {
            return cached_va + offset;
        }
    }

    let virt_base = NEXT_DEVICE_VA.fetch_add(pages * FOUR_KIB + FOUR_KIB, Ordering::SeqCst);
    let root = kernel_ttbr1();
    unsafe {
        for i in 0..pages {
            let p = phys_page + i * FOUR_KIB;
            map_4k_in_root(root, virt_base + i * FOUR_KIB, device_page_desc(p));
        }
        asm!("dsb ishst", "isb", options(nostack, preserves_flags));
    }
    if cache.count < cache.entries.len() {
        let idx = cache.count;
        cache.entries[idx] = (phys_page, pages, virt_base);
        cache.count += 1;
    }
    virt_base + offset
}

pub fn map_framebuffer(physical: u64, size: u64) -> u64 {
    if physical == 0 || size == 0 {
        return 0;
    }
    let offset = physical & 0xFFF;
    let phys_page = physical & !0xFFF;
    let end = physical.saturating_add(size).div_ceil(FOUR_KIB) * FOUR_KIB;
    let pages = (end - phys_page) / FOUR_KIB;

    let _guard = DEVICE_CACHE.lock();
    let virt_base = NEXT_DEVICE_VA.fetch_add(pages * FOUR_KIB + FOUR_KIB, Ordering::SeqCst);
    let root = kernel_ttbr1();
    unsafe {
        for i in 0..pages {
            let p = phys_page + i * FOUR_KIB;
            let nc_desc = normal_nc_page_desc(p);
            map_4k_in_root(root, virt_base + i * FOUR_KIB, nc_desc);

            let direct_va = DIRECT_BASE + p;
            if let Some(l2_slot) = walk_to_l2(root, direct_va, false) {
                if (*l2_slot & DESC_VALID) != 0 {
                    let l3_phys = if (*l2_slot & DESC_TABLE) == 0 {
                        split_l2_block(l2_slot)
                    } else {
                        *l2_slot & ADDR_MASK_4K
                    };
                    let l3_slot = table(l3_phys).add(((direct_va >> 12) & 0x1FF) as usize);
                    if (*l3_slot & DESC_VALID) != 0 {
                        let ctr: u64;
                        asm!("mrs {}, ctr_el0", out(reg) ctr, options(nomem, nostack, preserves_flags));
                        let line = (4usize << ((ctr >> 16) & 0xF)).max(16);
                        let mut off = 0usize;
                        while off < FOUR_KIB as usize {
                            let line_va = direct_va + off as u64;
                            asm!("dc civac, {}", in(reg) line_va, options(nostack, preserves_flags));
                            off += line;
                        }
                        *l3_slot = nc_desc;
                    }
                }
            }
        }
        asm!("dsb ish", "tlbi vmalle1is", "dsb ish", "isb", options(nostack, preserves_flags));
    }
    virt_base + offset
}

fn classify_kernel_page(
    page_phys: u64,
    image_phys: u64,
    image_end: u64,
    sections: &[(u64, u64, KernelPage)],
) -> KernelPage {
    if page_phys >= image_phys && page_phys < image_end {
        let offset = page_phys - image_phys;
        sections
            .iter()
            .find(|&&(start, size, _)| offset >= start && offset < start + size)
            .map_or(KernelPage::Constant, |&(_, _, kind)| kind)
    } else {
        KernelPage::Data
    }
}

pub fn protect_kernel_memory(
    image: u64,
    image_size: u64,
    sections: &[(u64, u64, KernelPage)],
    _nx: bool,
) {
    let empty = new_table();
    DEFAULT_TTBR0.store(empty, Ordering::SeqCst);
    unsafe {
        asm!(
            "dsb ishst",
            "msr ttbr0_el1, {empty}",
            "isb",
            empty = in(reg) empty,
            options(nostack, preserves_flags),
        );
    }

    let image_phys = to_physical(image);
    let image_end = image_phys + image_size;
    let l0 = table(kernel_ttbr1());
    unsafe {
        for i0 in 256..384usize {
            let e0 = *l0.add(i0);
            if (e0 & (DESC_VALID | DESC_TABLE)) != (DESC_VALID | DESC_TABLE) {
                continue;
            }
            let l1 = table(e0 & ADDR_MASK_4K);
            for i1 in 0..512usize {
                let e1 = *l1.add(i1);
                if (e1 & (DESC_VALID | DESC_TABLE)) != (DESC_VALID | DESC_TABLE) {
                    continue;
                }
                let l2 = table(e1 & ADDR_MASK_4K);
                for i2 in 0..512usize {
                    let l2_slot = l2.add(i2);
                    let e2 = *l2_slot;
                    if (e2 & DESC_VALID) == 0 {
                        continue;
                    }
                    if (e2 & DESC_TABLE) == 0 {
                        let chunk = e2 & ADDR_MASK_2M;
                        if chunk < image_end && chunk + TWO_MIB > image_phys {
                            let l3_phys = new_table();
                            let l3 = table(l3_phys);
                            for i3 in 0..512usize {
                                let page = chunk + (i3 as u64) * FOUR_KIB;
                                let kind = classify_kernel_page(page, image_phys, image_end, sections);
                                *l3.add(i3) = kernel_page_desc(page, kind);
                            }
                            asm!("dsb ishst", options(nostack, preserves_flags));
                            *l2_slot = l3_phys | DESC_VALID | DESC_TABLE;
                        } else {
                            *l2_slot = e2 | PXN | UXN;
                        }
                    } else {
                        let l3 = table(e2 & ADDR_MASK_4K);
                        for i3 in 0..512usize {
                            let l3_slot = l3.add(i3);
                            let e3 = *l3_slot;
                            if (e3 & DESC_VALID) == 0 {
                                continue;
                            }
                            let phys = e3 & ADDR_MASK_4K;
                            if phys >= image_phys && phys < image_end {
                                let kind = classify_kernel_page(phys, image_phys, image_end, sections);
                                *l3_slot = kernel_page_desc(phys, kind);
                            } else {
                                *l3_slot = e3 | PXN | UXN;
                            }
                        }
                    }
                }
            }
        }
    }
    flush_tlb_all();
}

pub fn kernel_access(address: u64) -> Option<(bool, bool)> {
    if address < 0xFFFF_0000_0000_0000 {
        return None;
    }
    let mut current = kernel_ttbr1();
    if current == 0 {
        return None;
    }
    unsafe {
        for shift in [39u64, 30, 21] {
            let desc = *table(current).add(((address >> shift) & 0x1FF) as usize);
            if (desc & DESC_VALID) == 0 {
                return None;
            }
            if (desc & DESC_TABLE) == 0 {
                return Some(((desc & (1 << 7)) == 0, (desc & PXN) != 0));
            }
            current = desc & ADDR_MASK_4K;
        }
        let desc = *table(current).add(((address >> 12) & 0x1FF) as usize);
        if (desc & (DESC_VALID | DESC_PAGE)) != (DESC_VALID | DESC_PAGE) {
            return None;
        }
        Some(((desc & (1 << 7)) == 0, (desc & PXN) != 0))
    }
}

fn sync_icache_page(phys: u64) {
    let va = to_virtual(phys & ADDR_MASK_4K);
    let ctr: u64;
    unsafe {
        asm!("mrs {}, ctr_el0", out(reg) ctr, options(nomem, nostack, preserves_flags));
    }
    let line = (4usize << ((ctr >> 16) & 0xF)).max(16);
    let mut off = 0usize;
    while off < FOUR_KIB as usize {
        let addr = va + off as u64;
        unsafe {
            asm!("dc cvau, {}", in(reg) addr, options(nostack, preserves_flags));
        }
        off += line;
    }
    unsafe {
        asm!("dsb ish", "ic ialluis", "dsb ish", "isb", options(nostack, preserves_flags));
    }
}

pub struct AddressSpace {
    pub root: u64,
    no_execute: AtomicBool,
    /// Held by an interpreted locked instruction whose operand no host
    /// atomic covers (#1337).
    split_lock: AtomicBool,
    /// The space's generation, which moves when a page's map goes or
    /// changes (unmapped, its frame replaced, a right taken away: the
    /// x86 interpreter's page cache on other CPUs is dropped then,
    /// #1337), and its readers, waited for before a frame that left the
    /// map can go: the x86 interpreter's runs (#1356) and the kernel's
    /// copies made without the process's lock (#2339). The rule is
    /// `otw_kernel::frame_readers`.
    frames: otw_vm::kernel::frame_readers::Frames,
}

impl AddressSpace {
    pub fn new() -> Self {
        Self {
            root: new_table(),
            no_execute: AtomicBool::new(false),
            split_lock: AtomicBool::new(false),
            frames: otw_vm::kernel::frame_readers::Frames::new(),
        }
    }

    /// A page's map went or changed (after the entry's store, before its
    /// frame is freed or handed on): the generation moves, and once this
    /// returns no reader on another CPU (a run of the x86 interpreter, a
    /// copy made without the process's lock) uses the kernel address of
    /// a frame it found before (#1356, #2339). Never called from inside
    /// a reader's step or run (none calls into the kernel).
    fn changed(&self) {
        self.frames.retire();
    }

    /// The space's readers and generation (`otw_kernel::frame_readers`).
    pub fn frames(&self) -> &otw_vm::kernel::frame_readers::Frames {
        &self.frames
    }

    pub fn readers(&self) -> &otw_vm::kernel::x86guest::Readers {
        self.frames.readers()
    }

    pub fn generation(&self) -> u64 {
        self.frames.generation()
    }

    pub fn split_lock(&self) -> &AtomicBool {
        &self.split_lock
    }

    pub fn keep_data_from_running(&self) -> bool {
        let on = nx();
        self.no_execute.store(on, Ordering::SeqCst);
        on
    }

    pub fn keeps_data_from_running(&self) -> bool {
        self.no_execute.load(Ordering::Relaxed)
    }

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

    fn user_entry(&self, physical: u64, shared: bool) -> u64 {
        user_page_desc(physical, shared, !self.keeps_data_from_running())
    }

    pub fn allow_execute(&self, address: u64) -> bool {
        let Some(entry) = self.entry(address, false) else { return false };
        let phys = unsafe {
            let d = *entry;
            if (d & (DESC_VALID | DESC_PAGE)) != (DESC_VALID | DESC_PAGE) {
                return false;
            }
            *entry = d & !UXN;
            d & ADDR_MASK_4K
        };
        sync_icache_page(phys);
        flush_tlb_all();
        true
    }

    pub fn may_execute(&self, address: u64) -> bool {
        self.entry(address, false).is_some_and(|entry| unsafe {
            (*entry & (DESC_VALID | DESC_PAGE)) == (DESC_VALID | DESC_PAGE) && (*entry & UXN) == 0
        })
    }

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
                    if (*entry & (DESC_VALID | DESC_PAGE)) == (DESC_VALID | DESC_PAGE)
                        && (*entry & UXN) == 0
                    {
                        *entry |= UXN;
                        changed = true;
                    }
                }
            }
            page += FOUR_KIB;
        }
        if changed {
            self.changed();
            flush_tlb_all();
        }
    }

    fn entry(&self, address: u64, make: bool) -> Option<*mut u64> {
        if address >= (1u64 << 48) {
            return None;
        }
        unsafe {
            let l2_slot = walk_to_l2(self.root, address, make)?;
            if (*l2_slot & DESC_VALID) == 0 {
                if !make {
                    return None;
                }
                *l2_slot = new_table() | DESC_VALID | DESC_TABLE;
            } else if (*l2_slot & DESC_TABLE) == 0 {
                return None;
            }
            let l3_phys = *l2_slot & ADDR_MASK_4K;
            Some(table(l3_phys).add(((address >> 12) & 0x1FF) as usize))
        }
    }

    pub fn map(&self, address: u64, size: u64) -> bool {
        let start = address & !0xFFF;
        let Some(end_raw) = address.checked_add(size).and_then(|v| v.checked_add(0xFFF)) else {
            return false;
        };
        let end = end_raw & !0xFFF;
        if end > (1u64 << 48) {
            return false;
        }
        let layout = core::alloc::Layout::from_size_align(4096, 4096).unwrap();
        let mut page = start;
        let mut mapped_any = false;
        while page < end {
            let Some(entry) = self.entry(page, true) else { return false };
            unsafe {
                if (*entry & DESC_VALID) == 0 {
                    let frame = alloc::alloc::alloc_zeroed(layout);
                    if frame.is_null() {
                        return false;
                    }
                    asm!("dsb ishst", options(nostack, preserves_flags));
                    *entry = self.user_entry(to_physical(frame as u64), false);
                    mapped_any = true;
                }
            }
            page += FOUR_KIB;
        }
        if mapped_any {
            unsafe { asm!("dsb ishst", "isb", options(nostack, preserves_flags)) };
        }
        true
    }

    pub fn unmap(&self, address: u64, size: u64) {
        self.unmap_runs(&[(address, size)]);
    }

    /// Unmap every (address, size) of `runs`, freeing the frames, after
    /// one flush for all of them (#2284: the pages a decommit gives back
    /// lie apart). Nothing more when no page was mapped: no translation
    /// and no run of the interpreter names a page that is not there (a
    /// page made when first touched is mapped over nothing).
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
        flush_tlb_all();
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
        let end = address.saturating_add(size).saturating_add(0xFFF) & !0xFFF;
        while page < end {
            if let Some(entry) = self.entry(page, false) {
                unsafe {
                    let d = *entry;
                    if (d & DESC_VALID) != 0 {
                        if (d & SOFTWARE_SHARED) == 0 {
                            frames.push(d & ADDR_MASK_4K);
                        }
                        *entry = 0;
                        cleared = true;
                    }
                }
            }
            page += FOUR_KIB;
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
        use crate::arch::tables::{SOFTWARE_COW, SOFTWARE_RESTRICTED};
        let mut frames = alloc::vec::Vec::new();
        let mut page = start;
        while page < end {
            if let Some(entry) = self.entry(page, false) {
                unsafe {
                    let d = *entry;
                    if (d & DESC_VALID) != 0 {
                        if (d & (SOFTWARE_SHARED | SOFTWARE_COW | SOFTWARE_RESTRICTED)) != 0 {
                            kept.push(page);
                        } else {
                            frames.push(d & ADDR_MASK_4K);
                            *entry = 0;
                        }
                    }
                }
            }
            page += FOUR_KIB;
        }
        if frames.is_empty() {
            return 0;
        }
        self.changed();
        flush_tlb_all();
        let layout = core::alloc::Layout::from_size_align(4096, 4096).unwrap();
        for &frame in &frames {
            unsafe { alloc::alloc::dealloc(to_virtual(frame) as *mut u8, layout) };
        }
        frames.len()
    }

    pub fn map_frames(&self, address: u64, physical: u64, size: u64) -> bool {
        self.unmap(address, size);
        let executable = !self.keeps_data_from_running();
        let mut offset = 0;
        while offset < size {
            let Some(entry) = self.entry(address + offset, true) else { return false };
            unsafe { *entry = self.user_entry(physical + offset, true) };
            if executable {
                sync_icache_page(physical + offset);
            }
            offset += FOUR_KIB;
        }
        flush_tlb_all();
        true
    }

    pub fn map_copy_on_write(&self, address: u64, pages: &[u64]) -> bool {
        self.unmap(address, pages.len() as u64 * FOUR_KIB);
        let executable = !self.keeps_data_from_running();
        let mut offset = 0;
        for &page in pages {
            let Some(entry) = self.entry(address + offset, true) else { return false };
            unsafe { *entry = cow_page_desc(page, executable) };
            if executable {
                sync_icache_page(page);
            }
            offset += FOUR_KIB;
        }
        flush_tlb_all();
        true
    }

    /// What EL0 may do with the mapped pages of [address, address + size)
    /// (#1408): a read-only or no-access page faults on the program's
    /// write (or access) as its access violation, the x86 interpreter's
    /// too (`user_access`); the kernel still writes it
    /// (`translate_for_write`).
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
                        changed = true;
                    }
                }
            }
            page += FOUR_KIB;
        }
        if changed {
            self.changed();
            flush_tlb_all();
        }
        true
    }

    /// The program's write fault on the page at `address`: a copy of a
    /// shared copy-on-write frame of its own. False when it is not mapped,
    /// the program may not write it (#1408) or no memory is left.
    pub fn copy_on_write(&self, address: u64) -> bool {
        self.make_own(address, false)
    }

    /// `copy_on_write`, for the program (`kernel` false) or for the
    /// kernel's own write, which a page the program may only read does not
    /// stop (its copy stays as read-only to the program).
    fn make_own(&self, address: u64, kernel: bool) -> bool {
        let Some(entry) = self.entry(address, false) else { return false };
        let old = unsafe { *entry };
        if (old & (DESC_VALID | DESC_PAGE)) != (DESC_VALID | DESC_PAGE) {
            return false;
        }
        if !needs_cow(old) {
            return kernel || (old & (0b11 << 6)) == AP_RW_EL0;
        }
        if !kernel && !rights::program_copies(old) {
            return false;
        }
        let layout = core::alloc::Layout::from_size_align(4096, 4096).unwrap();
        let frame = unsafe { alloc::alloc::alloc(layout) };
        if frame.is_null() {
            return false;
        }
        let new_phys = to_physical(frame as u64);
        unsafe {
            core::ptr::copy_nonoverlapping(to_virtual(old & ADDR_MASK_4K) as *const u8, frame, 4096);
            asm!("dsb ishst", options(nostack, preserves_flags));
            *entry = rights::copied(old, copied_cow_desc(old, new_phys));
        }
        self.changed();
        if (old & UXN) == 0 {
            sync_icache_page(new_phys);
        }
        flush_tlb_all();
        true
    }

    pub fn translate(&self, address: u64) -> Option<*mut u8> {
        let entry = self.entry(address, false)?;
        let value = unsafe { *entry };
        ((value & (DESC_VALID | DESC_PAGE)) == (DESC_VALID | DESC_PAGE))
            .then(|| (to_virtual(value & ADDR_MASK_4K) + (address & 0xFFF)) as *mut u8)
    }

    /// Where the kernel may write the byte at `address` without changing
    /// the page tables: mapped and writable already (not a page shared
    /// copy-on-write). What a call made without the process's lock uses.
    #[allow(dead_code)]
    pub fn translate_writable(&self, address: u64) -> Option<*mut u8> {
        let entry = self.entry(address, false)?;
        let value = unsafe { *entry };
        ((value & (DESC_VALID | DESC_PAGE)) == (DESC_VALID | DESC_PAGE)
            && (value & (0b11 << 6)) == AP_RW_EL0
            && !needs_cow(value))
        .then(|| (to_virtual(value & ADDR_MASK_4K) + (address & 0xFFF)) as *mut u8)
    }

    /// Where the kernel finds the byte at `address` when code at EL0 may
    /// access it as the MMU would decide: the page mapped and readable at
    /// EL0, and writable there (not shared copy-on-write) for a `write`,
    /// not UXN for an `execute`. What the x86 interpreter checks a
    /// translated program's accesses with (#1323): any other access is
    /// the program's page fault, handled as an EL0 one.
    pub fn user_access(&self, address: u64, write: bool, execute: bool) -> Option<*mut u8> {
        let entry = self.entry(address, false)?;
        let value = unsafe { core::ptr::read_volatile(entry) };
        let ap = value & (0b11 << 6);
        let allowed = (value & (DESC_VALID | DESC_PAGE)) == (DESC_VALID | DESC_PAGE)
            && ap & (0b01 << 6) != 0
            && (!write || (ap == AP_RW_EL0 && !needs_cow(value)))
            && (!execute || value & UXN == 0);
        allowed.then(|| (to_virtual(value & ADDR_MASK_4K) + (address & 0xFFF)) as *mut u8)
    }

    pub fn is_mapped(&self, address: u64) -> bool {
        self.translate(address).is_some()
    }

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

    pub fn translate_for_write(&self, address: u64) -> Option<*mut u8> {
        if !self.make_own(address, true) {
            return None;
        }
        self.translate(address)
    }

    pub fn write(&self, address: u64, bytes: &[u8]) -> bool {
        let mut done = 0;
        while done < bytes.len() {
            let at = address + done as u64;
            let Some(pointer) = self.translate_for_write(at) else { return false };
            let n = (bytes.len() - done).min(4096 - (at & 0xFFF) as usize);
            unsafe { core::ptr::copy_nonoverlapping(bytes.as_ptr().add(done), pointer, n) };
            if self.may_execute(at) {
                sync_icache_page(to_physical(pointer as u64));
            }
            done += n;
        }
        true
    }

    pub fn flush_instruction_cache(&self, address: u64, size: u64) {
        let ctr: u64;
        unsafe {
            asm!("mrs {}, ctr_el0", out(reg) ctr, options(nomem, nostack, preserves_flags));
        }
        let line = (4usize << ((ctr >> 16) & 0xF)).max(16);
        let mask = !(line - 1);
        if address != 0 && address < (1u64 << 48) && size != 0 && size <= (64 << 20) {
            if let Some(end) = address.checked_add(size) {
                let mut cur_page = address & !0xFFF;
                let end_page = end.div_ceil(FOUR_KIB) * FOUR_KIB;
                while cur_page < end_page {
                    if let Some(page_ptr) = self.translate(cur_page) {
                        let page_base = (page_ptr as usize) & !0xFFF;
                        let start_off = if cur_page < address { (address - cur_page) as usize } else { 0 };
                        let end_off = (end.saturating_sub(cur_page) as usize).min(FOUR_KIB as usize);
                        let mut addr = (page_base + start_off) & mask;
                        let limit = page_base + end_off;
                        while addr < limit {
                            unsafe {
                                asm!("dc cvau, {}", in(reg) addr, options(nostack, preserves_flags));
                            }
                            addr += line;
                        }
                    }
                    cur_page += FOUR_KIB;
                }
                unsafe {
                    asm!("dsb ish", "ic ialluis", "dsb ish", "isb", options(nostack, preserves_flags));
                }
                return;
            }
        }
        unsafe fn clean_level(physical: u64, level: u32, line: usize) {
            let t = table(physical);
            for i in 0..512 {
                let entry = *t.add(i);
                if (entry & DESC_VALID) == 0 {
                    continue;
                }
                if level > 1 {
                    if (entry & DESC_TABLE) != 0 {
                        clean_level(entry & ADDR_MASK_4K, level - 1, line);
                    }
                } else if (entry & (1 << 7)) == 0 || (entry & UXN) == 0 {
                    let base = to_virtual(entry & ADDR_MASK_4K) as usize;
                    let mut off = 0usize;
                    while off < FOUR_KIB as usize {
                        let addr = base + off;
                        asm!("dc cvau, {}", in(reg) addr, options(nostack, preserves_flags));
                        off += line;
                    }
                }
            }
        }
        unsafe {
            let root = table(self.root);
            for i in 0..512 {
                let entry = *root.add(i);
                if (entry & (DESC_VALID | DESC_TABLE)) == (DESC_VALID | DESC_TABLE) {
                    clean_level(entry & ADDR_MASK_4K, 3, line);
                }
            }
            asm!("dsb ish", "ic ialluis", "dsb ish", "isb", options(nostack, preserves_flags));
        }
    }

    pub fn activate(&self) {
        activate_root(self.root);
    }
}

impl AddressSpace {
    /// Free the program's pages and tables, leaving an empty space: what
    /// `Drop` does, without dropping (#364: the space of a process given
    /// up lives in its runner, on a task's stack that is never unwound).
    /// Returns how many 4 KiB frames went.
    ///
    /// # Safety
    /// No other CPU may have this space's tables loaded, or run or look at
    /// anything in it, from here on (this one leaves them if it has).
    pub unsafe fn release(&self) -> usize {
        if current_root() == self.root {
            let fallback = page_table_root();
            if fallback != 0 && fallback != self.root {
                activate_root(fallback);
            }
        }
        let layout = core::alloc::Layout::from_size_align(4096, 4096).unwrap();
        unsafe fn free_level(physical: u64, level: u32, layout: core::alloc::Layout, freed: &mut usize) {
            let t = table(physical);
            for i in 0..512 {
                let entry = *t.add(i);
                if (entry & DESC_VALID) == 0 {
                    continue;
                }
                if level > 1 {
                    if (entry & DESC_TABLE) != 0 {
                        free_level(entry & ADDR_MASK_4K, level - 1, layout, freed);
                    }
                } else if (entry & SOFTWARE_SHARED) == 0 {
                    alloc::alloc::dealloc(to_virtual(entry & ADDR_MASK_4K) as *mut u8, layout);
                    *freed += 1;
                }
            }
            alloc::alloc::dealloc(t as *mut u8, layout);
            *freed += 1;
        }
        let mut freed = 0;
        unsafe {
            let root = table(self.root);
            for i in 0..512 {
                let entry = *root.add(i);
                if (entry & (DESC_VALID | DESC_TABLE)) == (DESC_VALID | DESC_TABLE) {
                    *root.add(i) = 0;
                    free_level(entry & ADDR_MASK_4K, 3, layout, &mut freed);
                }
            }
        }
        freed
    }
}

impl Drop for AddressSpace {
    fn drop(&mut self) {
        unsafe {
            self.release();
            alloc::alloc::dealloc(table(self.root) as *mut u8, core::alloc::Layout::from_size_align(4096, 4096).unwrap());
        }
    }
}
