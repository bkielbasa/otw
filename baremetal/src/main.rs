//! OTW on bare metal: the kernel a UEFI machine boots. No other operating
//! system underneath: the kernel takes the framebuffer, the memory map and
//! the ACPI tables from the firmware, ends the firmware's boot services and
//! owns the machine from then on — its own segments, interrupts, page
//! tables and stack, every CPU, and the disks.
//!
//! Running programs (natively: their x86 code on the CPU itself, in user
//! mode, with the Win32 layers in the kernel) comes next.

#![no_std]
#![no_main]

extern crate alloc;

mod acpi;
mod acpi_tables;
mod ahci;
mod ahci_port;
#[cfg_attr(target_arch = "x86_64", path = "arch/x86_64/apic.rs")]
#[cfg_attr(target_arch = "aarch64", path = "arch/aarch64/irq.rs")]
mod apic;
mod ata_identify;
mod boot_disk;
mod bridge;
#[cfg_attr(target_arch = "x86_64", path = "arch/x86_64/mod.rs")]
#[cfg_attr(target_arch = "aarch64", path = "arch/aarch64/mod.rs")]
mod arch;
mod bluetooth;
mod boot_entry;
mod card_snapshot;
#[cfg_attr(target_arch = "aarch64", allow(dead_code))]
mod console;
mod crash;
mod cpu_acks;
mod cpu_speed;
#[cfg_attr(target_arch = "aarch64", allow(dead_code))]
mod desktop;
mod dhcp_hold;
mod disk;
mod disk_device;
mod disk_stats;
mod display_mode;
mod edid;
mod halted_cpus;
mod hda;
#[cfg(target_arch = "x86_64")]
#[path = "arch/x86_64/index_source.rs"]
mod index_source;
mod heap;
mod install;
#[cfg_attr(target_arch = "x86_64", path = "arch/x86_64/io.rs")]
#[cfg_attr(target_arch = "aarch64", path = "arch/aarch64/io.rs")]
mod io;
mod keymap;
mod latency;
mod lazy_flush;
#[cfg_attr(target_arch = "aarch64", allow(dead_code))]
mod load;
mod intel_net;
mod intel_ring;
mod net;
#[cfg_attr(not(target_arch = "x86_64"), allow(dead_code))]
mod msi;
mod net_stats;
mod nic;
mod nic_irq;
mod nvme;
mod nvme_core;
#[cfg_attr(target_arch = "x86_64", path = "arch/x86_64/paging.rs")]
#[cfg_attr(target_arch = "aarch64", path = "arch/aarch64/paging.rs")]
mod paging;
mod pci;
mod power;
#[cfg_attr(target_arch = "x86_64", path = "arch/x86_64/process.rs")]
#[cfg_attr(target_arch = "aarch64", path = "arch/aarch64/process.rs")]
mod process;
#[cfg_attr(target_arch = "aarch64", allow(dead_code))]
mod profile;
mod ps2mouse;
#[cfg_attr(not(target_arch = "x86_64"), allow(dead_code))]
mod protection;
#[cfg_attr(target_arch = "aarch64", allow(dead_code))]
mod pace;
mod ready_queue;
mod realtek_net;
mod realtek_ring;
mod runner;
mod rx_ring;
#[cfg_attr(target_arch = "aarch64", allow(dead_code))]
mod report;
#[cfg_attr(target_arch = "aarch64", allow(dead_code))]
mod sched;
mod screen;
mod sleep_due;
#[cfg_attr(target_arch = "x86_64", path = "arch/x86_64/smp.rs")]
#[cfg_attr(target_arch = "aarch64", path = "arch/aarch64/smp.rs")]
mod smp;
mod sync;
mod system;
mod tcp_window;
mod thread_masks;
mod thread_tasks;
mod tls_threads;
mod uefi;
mod update;
mod vga;
#[cfg(target_arch = "x86_64")]
#[path = "arch/x86_64/umip.rs"]
mod umip;
mod usb;
#[cfg_attr(target_arch = "x86_64", path = "arch/x86_64/user.rs")]
#[cfg_attr(target_arch = "aarch64", path = "arch/aarch64/user.rs")]
mod user;
mod virtio_net;
mod write_errors;

use alloc::string::String;
use alloc::sync::Arc;
use alloc::vec::Vec;
use core::ffi::c_void;
use core::ptr::null_mut;
use core::sync::atomic::{AtomicPtr, Ordering};

#[global_allocator]
static HEAP: heap::Heap = heap::Heap::new();

/// What the kernel learnt from the firmware.
#[derive(Clone, Copy)]
pub struct BootInfo {
    pub framebuffer: *mut u32,
    pub width: usize,
    pub height: usize,
    pub stride: usize,
    pub bgr: bool,
    /// The ACPI root pointer (RSDP), or 0.
    pub rsdp: u64,
    /// A page below 1 MiB for starting other CPUs, or 0.
    pub trampoline: u64,
    /// The end of physical memory (RAM and framebuffer).
    pub memory_end: u64,
    /// The firmware's screen modes with a framebuffer (width, height).
    pub modes: [(u16, u16); 64],
    pub mode_count: usize,
    /// The GPT GUID of the partition the kernel was loaded from (the EFI
    /// system partition where the screen mode is kept), if known.
    pub boot_partition: Option<[u8; 16]>,
    /// Whether the firmware loaded the kernel from a USB device (a stick),
    /// if its device path says.
    pub boot_usb: Option<bool>,
    /// Seconds since 1970 from UEFI RuntimeServices->GetTime before
    /// ExitBootServices, or 0.
    pub boot_unix_time: u64,
    /// The processor the firmware's SMBIOS table names (#1345).
    pub firmware_processor: Option<otw_vm::kernel::processor::FirmwareProcessor>,
    /// The screen's size in millimetres, from the EDID the firmware read
    /// (#23), if it gave one.
    pub panel_mm: Option<(u32, u32)>,
    /// The scale `\EFI\OTW\SCALE.TXT` sets for this machine (#23: "125"),
    /// over the one the panel's size recommends.
    pub scale_override: Option<u32>,
}

/// A region of the firmware's memory map.
#[derive(Clone, Copy)]
pub(crate) struct Region {
    pub(crate) kind: u32,
    pub(crate) start: u64,
    pub(crate) size: u64,
    #[cfg_attr(not(target_arch = "aarch64"), allow(dead_code))]
    pub(crate) wb: bool,
}

/// What the machine turned out to have, for the desktop.
pub struct System {
    pub info: BootInfo,
    pub cpus: usize,
    pub disks: Vec<String>,
    /// Drive C: (the GPT partition named OTW-C), if found.
    pub drive_c: Option<disk::fat32::Fat32FileSystem>,
    /// More to show (what reading a file from drive C: took).
    pub notes: Vec<String>,
}

/// The kernel's memory: all of it, and what is free.
pub fn memory() -> (usize, usize) {
    (HEAP.total(), HEAP.free_bytes())
}

/// Whether a task is in the middle of an allocation or a free (#572).
pub fn heap_busy() -> bool {
    HEAP.busy()
}

/// Blocks on the kernel heap's address-ordered free list (OTW_PROFILE).
pub fn heap_blocks() -> usize {
    HEAP.free_blocks()
}

static BOOT_INFO: AtomicPtr<BootInfo> = AtomicPtr::new(null_mut());
/// The time-stamp counter when the firmware started the kernel.
static BOOT_TSC: core::sync::atomic::AtomicU64 = core::sync::atomic::AtomicU64::new(0);

/// Milliseconds since the firmware started the kernel.
pub fn ms_since_start() -> u64 {
    (arch::rdtsc() - BOOT_TSC.load(Ordering::SeqCst)) / apic::tsc_mhz().max(1) / 1000
}

#[cfg_attr(not(target_arch = "aarch64"), allow(dead_code))]
pub fn boot_unix_time() -> u64 {
    let info = BOOT_INFO.load(Ordering::SeqCst);
    if info.is_null() {
        0
    } else {
        unsafe { (*info).boot_unix_time }
    }
}

/// Page tables are made in this much memory before there is a heap.
const BOOT_TABLES: u64 = 16 << 20;

#[no_mangle]
pub extern "efiapi" fn efi_main(image: uefi::Handle, system: *mut uefi::SystemTable) -> uefi::Status {
    BOOT_TSC.store(arch::rdtsc(), Ordering::SeqCst);
    io::serial_init();
    log!("OTW kernel: starting");
    let (info, mut regions, count) = unsafe { take_machine(image, system) };
    #[cfg(target_arch = "aarch64")]
    {
        let info_end = (&info as *const BootInfo as u64) + core::mem::size_of::<BootInfo>() as u64;
        let regs_end = (regions.as_ptr() as u64) + core::mem::size_of_val(&regions) as u64;
        let cnt_end = (&count as *const usize as u64) + core::mem::size_of::<usize>() as u64;
        let mut stack_high = (info_end.max(regs_end).max(cnt_end) + 4095) & !4095;
        let sp_now: u64;
        unsafe { core::arch::asm!("mov {}, sp", out(reg) sp_now, options(nomem, nostack)) };
        if let Some(r) = regions[..count].iter().find(|r| sp_now >= r.start && sp_now < r.start.saturating_add(r.size)) {
            stack_high = stack_high.min(r.start.saturating_add(r.size));
        }
        arch::drop_to_el1(stack_high);
        BOOT_TSC.store(arch::rdtsc(), Ordering::SeqCst);
    }
    // Memory for the first page tables: the start of a big free region.
    #[cfg(target_arch = "x86_64")]
    let tables = regions[..count]
        .iter_mut()
        .find(|r| r.kind == 7 && r.start >= 0x10_0000 && r.size >= 2 * BOOT_TABLES && r.start + BOOT_TABLES < 1 << 32)
        .map(|r| {
            let start = r.start;
            r.start += BOOT_TABLES;
            r.size -= BOOT_TABLES;
            start
        })
        .unwrap_or_else(|| fatal("no memory for page tables"));
    #[cfg(target_arch = "aarch64")]
    let tables = regions[..count]
        .iter_mut()
        .find(|r| r.kind == 7 && r.start >= 0x10_0000 && r.size >= 2 * BOOT_TABLES)
        .map(|r| {
            let start = r.start;
            r.start += BOOT_TABLES;
            r.size -= BOOT_TABLES;
            start
        })
        .unwrap_or_else(|| fatal("no memory for page tables"));
    #[cfg(target_arch = "x86_64")]
    paging::take_over(info.memory_end.max(4 << 30), tables, BOOT_TABLES);
    #[cfg(target_arch = "aarch64")]
    paging::take_over_arm64(
        &regions[..count],
        (info.framebuffer as u64, (info.stride * info.height * 4) as u64),
        tables,
        BOOT_TABLES,
    );
    // Into the direct map: fix the kernel's absolute addresses, then move
    // the stack and continue there.
    unsafe { relocate(paging::DIRECT_BASE) };
    #[cfg(target_arch = "aarch64")]
    arch::flush_icache_all();
    let main = kernel_main as *const () as u64;
    let main = if main < paging::DIRECT_BASE { main + paging::DIRECT_BASE } else { main };
    let regions_high = regions.as_ptr() as u64 + paging::DIRECT_BASE;
    let info_high = &info as *const BootInfo as u64 + paging::DIRECT_BASE;
    #[cfg(target_arch = "x86_64")]
    {
        let rsp: u64;
        unsafe { core::arch::asm!("mov {}, rsp", out(reg) rsp) };
        let stack = ((rsp + paging::DIRECT_BASE - 4096) & !15) - 8;
        unsafe {
            core::arch::asm!(
                "mov rsp, {stack}",
                "jmp {main}",
                stack = in(reg) stack,
                main = in(reg) main,
                in("rdi") regions_high,
                in("rsi") count,
                in("rdx") info_high,
                options(noreturn)
            )
        }
    }
    #[cfg(target_arch = "aarch64")]
    {
        let sp: u64;
        unsafe { core::arch::asm!("mov {}, sp", out(reg) sp) };
        let stack = (sp + paging::DIRECT_BASE - 4096) & !15;
        unsafe {
            core::arch::asm!(
                "mov sp, {stack}",
                "br {main}",
                stack = in(reg) stack,
                main = in(reg) main,
                in("x0") regions_high,
                in("x1") count,
                in("x2") info_high,
                options(noreturn)
            )
        }
    }
}

extern "C" {
    /// The start of this image in memory (from the linker).
    static __ImageBase: u8;
}

/// Add `delta` to every absolute address in the image (its base relocation
/// table), so that it runs `delta` higher.
unsafe fn relocate(delta: u64) {
    let base = core::ptr::addr_of!(__ImageBase) as u64;
    let u32_at = |a: u64| core::ptr::read_unaligned(a as *const u32);
    let pe = base + u32_at(base + 0x3C) as u64;
    let optional = pe + 24;
    // PE32+: the data directories start at 112; base relocations are 5th.
    let (rva, size) = (u32_at(optional + 112 + 40) as u64, u32_at(optional + 112 + 44) as u64);
    let mut block = base + rva;
    let end = block + size;
    let mut count = 0;
    while block + 8 <= end {
        let page = u32_at(block) as u64;
        let length = u32_at(block + 4) as u64;
        if length < 8 {
            break;
        }
        for i in 0..(length - 8) / 2 {
            let entry = core::ptr::read_unaligned((block + 8 + i * 2) as *const u16);
            if entry >> 12 == 10 {
                let at = (base + page + (entry & 0xFFF) as u64) as *mut u64;
                core::ptr::write_unaligned(at, core::ptr::read_unaligned(at).wrapping_add(delta));
                count += 1;
            }
        }
        block += length;
    }
    log!("OTW kernel: moved into the direct map ({count} addresses fixed)");
}

/// Now in the direct map: make the heap, and leave the firmware's stack.
#[cfg(target_arch = "x86_64")]
extern "sysv64" fn kernel_main(regions: *const Region, count: usize, info: *const BootInfo) -> ! {
    kernel_main_body(regions, count, info)
}

#[cfg(target_arch = "aarch64")]
extern "C" fn kernel_main(regions: *const Region, count: usize, info: *const BootInfo) -> ! {
    kernel_main_body(regions, count, info)
}

fn kernel_main_body(regions: *const Region, count: usize, info: *const BootInfo) -> ! {
    paging::set_direct();
    let regions = unsafe { core::slice::from_raw_parts(regions, count) };
    for r in regions.iter().filter(|r| r.kind == 7 && r.start >= 0x10_0000) {
        unsafe { HEAP.add_region(paging::to_virtual(r.start) as usize, r.size as usize) };
    }
    paging::end_boot_tables();
    let mut info = unsafe { *info };
    info.framebuffer = paging::map_framebuffer(info.framebuffer as u64, (info.stride * info.height * 4) as u64) as *mut u32;
    let info = alloc::boxed::Box::leak(alloc::boxed::Box::new(info));
    BOOT_INFO.store(info, Ordering::SeqCst);
    let regions: Vec<Region> = regions.to_vec();
    let regions = alloc::boxed::Box::leak(alloc::boxed::Box::new(regions));
    let stack = alloc::boxed::Box::leak(alloc::vec![0u8; 1 << 20].into_boxed_slice());
    let top = (stack.as_ptr() as u64 + stack.len() as u64) & !15;
    #[cfg(target_arch = "x86_64")]
    unsafe {
        core::arch::asm!(
            "mov rsp, {top}",
            "call {main}",
            top = in(reg) top,
            main = sym kernel_main2,
            in("rdi") regions as *const Vec<Region>,
            options(noreturn)
        )
    }
    #[cfg(target_arch = "aarch64")]
    unsafe {
        core::arch::asm!(
            "mov sp, {top}",
            "bl {main}",
            "brk #1",
            top = in(reg) top,
            main = sym kernel_main2,
            in("x0") regions as *const Vec<Region>,
            options(noreturn)
        )
    }
}

#[cfg(target_arch = "x86_64")]
extern "sysv64" fn kernel_main2(regions: &Vec<Region>) -> ! {
    kernel_main2_body(regions)
}

#[cfg(target_arch = "aarch64")]
extern "C" fn kernel_main2(regions: &Vec<Region>) -> ! {
    kernel_main2_body(regions)
}

fn kernel_main2_body(regions: &Vec<Region>) -> ! {
    let info = unsafe { *BOOT_INFO.load(Ordering::SeqCst) };
    let tss = arch::load_cpu_tables();
    arch::load_idt();
    arch::load_page_attributes();
    arch::enable_vector_state(true);
    #[cfg(all(target_arch = "x86_64", target_feature = "sse2"))]
    if !arch::int_float::conversions_work() {
        log!("OTW kernel: 128-bit integers convert to floating point wrongly in this build (#1698)");
    }
    arch::protect_kernel(true);
    // The firmware's boot services memory is free now (the kernel has its
    // own stack, tables and page tables).
    let mut reclaimed = 0;
    for region in regions.iter().filter(|r| matches!(r.kind, 3 | 4) && r.start >= 0x10_0000) {
        unsafe { HEAP.add_region(paging::to_virtual(region.start) as usize, region.size as usize) };
        reclaimed += region.size;
    }
    unsafe { HEAP.start_checks() };
    log!(
        "OTW kernel: own tables loaded; {} MiB of memory ({} MiB from the firmware)",
        HEAP.total() >> 20,
        reclaimed >> 20
    );

    let machine = acpi::parse(info.rsdp);
    #[cfg(target_arch = "aarch64")]
    {
        io::init_spcr(machine.spcr);
        smp::init_psci(machine.arm_boot);
    }
    pci::init(&machine.mcfg);
    apic::init_boot_cpu(&machine);
    arch::register_tss(tss);
    sched::init_this_cpu(false);
    apic::start_timer(1000);
    arch::enable_interrupts();
    #[cfg(target_arch = "x86_64")]
    {
        log!(
            "OTW kernel: APIC ({}), clock {} MHz",
            if apic::x2apic() { "x2APIC" } else { "xAPIC" },
            apic::tsc_mhz()
        );
        let cr4: u64;
        unsafe { core::arch::asm!("mov {}, cr4", out(reg) cr4) };
        let xcr0 = if cr4 & (1 << 18) != 0 { unsafe { core::arch::x86_64::_xgetbv(0) } } else { 0 };
        log!("OTW kernel: CR4 {cr4:#x}, XCR0 {xcr0:#x}");
        // The first CPU's highest speed asked for (#2271); the others
        // ask as they start.
        cpu_speed::start_this_cpu();
    }
    #[cfg(target_arch = "aarch64")]
    log!("OTW kernel: GIC + Generic Timer, clock {} MHz", apic::tsc_mhz());

    #[cfg(target_arch = "x86_64")]
    let total_cpus = {
        if info.trampoline != 0 && machine.cpus.len() > 1 {
            smp::start_others(&machine.cpus, info.trampoline);
        }
        machine.cpus.len().max(1)
    };
    #[cfg(target_arch = "aarch64")]
    let total_cpus = {
        let enabled = machine.gicc.iter().filter(|c| c.enabled).count().max(1);
        if enabled > 1 {
            smp::start_others(&machine);
        }
        enabled
    };
    log!("OTW kernel: {} of {} CPUs running ({} ms)", apic::cpu_count(), total_cpus, ms_since_start());
    #[cfg(target_arch = "x86_64")]
    cpu_speed::log_all();
    // The keyboard and mouse interrupt (rather than being asked 100 times
    // a second).
    let ps2 = io::ps2_init();
    if ps2 {
        io::ps2_route_interrupts(&machine);
    }

    // A profile of where the CPUs' time goes, in the status report every
    // ten seconds (a kernel built with OTW_PROFILE=1).
    if option_env!("OTW_PROFILE").is_some_and(|v| v != "0") {
        profile::start();
        otw_vm::kernel::lock::PROFILING.store(true, core::sync::atomic::Ordering::Relaxed);
    }
    // USB keyboards and mice (and what else is plugged in), found and
    // driven by tasks of their own; before the disks, since the one the
    // kernel was started from may be a USB stick.
    let usb_controllers = usb::start(&pci::scan());
    let (disks, drive_c) = find_disks(info.boot_partition, info.boot_usb, usb_controllers);
    log!("OTW kernel: disks found ({} ms)", ms_since_start());
    if let Some(drive) = &drive_c {
        power::drive_c_mounted(drive);
    }
    // What the boot path decided about an update, on the boot partition.
    update::after_disks();
    boot_entry::after_disks();
    // Last time's crash report, and the file for the next (#28).
    let crashed_before = crash::after_disks();
    // A kernel built to stop a few seconds after its start (a panic, or
    // with `fault` a CPU exception), to see the crash screen and its
    // report; not again at the start after it, which shows the report.
    if let Some(how) = option_env!("OTW_TEST_PANIC").filter(|v| *v != "0") {
        if !crashed_before {
            sched::spawn(move || {
                sched::sleep_us(8_000_000);
                crash::force(how)
            });
        }
    }
    // A kernel built to fail before its desktop, to test the rollback of
    // an update (never set for releases).
    if option_env!("OTW_TEST_FAIL_BOOT").is_some_and(|v| v != "0") {
        fatal("this kernel was built to stop before its desktop (OTW_TEST_FAIL_BOOT)");
    }
    if !net::init(&pci::scan()) {
        log!("OTW kernel: no network card this kernel drives");
    }
    // With the disk-test feature: read a big file whole at boot, to see the
    // disk work (and how fast).
    let mut notes = Vec::new();
    if cfg!(feature = "disk-test") {
        if let Some(fs) = &drive_c {
            let started = apic::now_us();
            if let Ok(data) = fs.read_file("Program Files/Mozilla Firefox/xul.dll") {
                let us = (apic::now_us() - started).max(1);
                notes.push(alloc::format!("read xul.dll, {} MiB in {} ms", data.len() >> 20, us / 1000));
            }
        }
    }
    // OTW's library gets its clock, files and log from here on.
    let kernel: &'static system::Kernel = alloc::boxed::Box::leak(alloc::boxed::Box::new(system::Kernel::new(drive_c.clone())));
    otw_vm::platform::set_system(kernel);
    // (USB class drivers that keep files on drive C: start now.)
    usb::set_files_ready();
    // A thread of a process ended in the middle of a call stops where it
    // finds the process's lock abandoned (#349).
    otw_vm::kernel::lock::set_on_abandoned(runner::on_abandoned_lock);
    // The processor programs are told of, as Windows on ARM describes it
    // (#1345): its registers and what the firmware names it.
    #[cfg(target_arch = "aarch64")]
    otw_vm::win32::set_arm_machine(otw_vm::win32::ArmMachine {
        registers: process::id_registers(),
        firmware: info.firmware_processor.unwrap_or(otw_vm::kernel::processor::FirmwareProcessor::NONE),
    });
    // ... and as x64 Windows describes it, from its CPUID and the clock
    // the time-stamp counter was measured to run at (#1346); its feature
    // bits XSTATE and XSAVEOPT only where the kernel saves with XSAVE (#1361).
    // The features IsProcessorFeaturePresent tells of follow the same
    // CPUID, and the XCR0 programs read with XGETBV (#2704).
    #[cfg(target_arch = "x86_64")]
    {
        let xsave = unsafe { (&raw const arch::OTW_XSAVE).read() } != 0;
        otw_vm::win32::set_x64_machine(
            otw_vm::kernel::processor::X86Processor::from_cpuid(arch::cpuid, apic::tsc_mhz()).with_vector_state(xsave),
        );
        let xcr0 = if xsave { unsafe { core::arch::x86_64::_xgetbv(0) } } else { 0 };
        let features = otw_vm::kernel::x64_features::x64_windows_features(arch::cpuid, xcr0);
        otw_vm::kernel::x64_features::set_x64_features(features);
        log!("OTW kernel: processor features told to programs {features:#x}");
    }
    // What programs asked to move or delete at this start (MoveFileEx with
    // MOVEFILE_DELAY_UNTIL_REBOOT, WININIT.INI), before any program runs.
    if drive_c.is_some() {
        let report = otw_vm::win32::pending_moves::carry_out();
        if report.done > 0 || !report.failed.is_empty() {
            log!("OTW kernel: {} file(s) moved or deleted as asked at the last run", report.done);
            for failure in &report.failed {
                log!("OTW kernel: a pending move was not carried out: {failure}");
            }
        }
    }
    // The machine's power: its AML, the power button, the battery.
    power::init(&machine);
    // Sound: an HD Audio controller, fed from the mixer by a task of its
    // own (without one, programs' sound plays to the clock).
    if !hda::start(&pci::scan()) {
        log!("OTW kernel: no sound card this kernel drives");
    }
    log!(
        "OTW kernel: {} MiB of memory free; {} CPUs; disks: {}",
        HEAP.free_bytes() >> 20,
        apic::cpu_count(),
        disks.join(", ")
    );
    vga::init(&info, &pci::scan());
    // The scale the screen recommends (#23).
    let pixels = (info.width as u32, info.height as u32);
    let scale = info.scale_override.unwrap_or_else(|| otw_vm::win32::dpi::recommended(pixels, info.panel_mm));
    log!("OTW kernel: screen {}x{}, {:?} mm: scale {scale} %", pixels.0, pixels.1, info.panel_mm);
    otw_vm::win32::dpi::set_recommended(scale);
    let system = System { info, cpus: apic::cpu_count(), disks, drive_c, notes };
    desktop::run(&system)
}

/// A disk found at the start, and what of OTW's is on it.
struct FoundDisk {
    disk: Arc<dyn disk::Disk>,
    usb: bool,
    /// The EFI system partition the firmware named, and its first sector.
    boot_partition: Option<(disk::fat32::Fat32FileSystem, u64)>,
    drive_c: Option<disk::fat32::Fat32FileSystem>,
}

/// Look at a disk: its partitions, its NTFS volumes (drives D: on), and
/// whether it has the boot partition or a drive C:.
fn look_at(disk: &Arc<dyn disk::Disk>, usb: bool, boot_partition: Option<[u8; 16]>, names: &mut Vec<String>) -> FoundDisk {
    disk::register(disk);
    let size_mib = disk.sectors() * disk.sector_size() as u64 >> 20;
    log!("OTW kernel: disk {} ({} MiB)", disk.name(), size_mib);
    names.push(alloc::format!("{} ({} MiB)", disk.name(), size_mib));
    disk::find_ntfs(disk);
    let mut found = FoundDisk { disk: disk.clone(), usb, boot_partition: None, drive_c: None };
    for partition in disk::partitions(disk) {
        log!("OTW kernel:   partition {:?} at sector {}", partition.name, partition.first_lba);
        // The EFI system partition the kernel was loaded from (not
        // another system's): where the screen mode for the next start
        // is kept, and where the boot path reads it.
        if found.boot_partition.is_none() && partition.type_guid == disk::ESP && Some(partition.unique_guid) == boot_partition {
            let volume = Arc::new(disk::partition_volume(&partition));
            if let Ok(fs) = disk::fat32::Fat32FileSystem::from_volume(volume) {
                found.boot_partition = Some((fs, partition.first_lba));
            }
        }
        if found.drive_c.is_none() && partition.name == "OTW-C" {
            let volume = Arc::new(disk::partition_volume(&partition));
            match disk::fat32::Fat32FileSystem::from_volume(volume) {
                Ok(fs) => found.drive_c = Some(fs),
                Err(error) => log!("OTW kernel: drive C: on {} cannot be read: {error}", disk.name()),
            }
        }
    }
    found
}

/// The disks on NVMe and AHCI controllers and the USB ones there at the
/// start, and the boot partition and drive C: among their partitions:
/// those of the disk the kernel was started from (`boot_disk`). A kernel
/// the firmware loaded from a USB stick waits for it: its controller's
/// task finds it a second or a few after the kernel starts.
fn find_disks(boot_partition: Option<[u8; 16]>, boot_usb: Option<bool>, usb_controllers: usize) -> (Vec<String>, Option<disk::fat32::Fat32FileSystem>) {
    let mut disks: Vec<Arc<dyn disk::Disk>> = Vec::new();
    for device in pci::scan() {
        match (device.class, device.subclass, device.interface) {
            (0x01, 0x08, 0x02) => {
                if let Some(nvme) = nvme::probe(&device) {
                    disks.push(Arc::new(nvme));
                }
            }
            (0x01, 0x06, 0x01) => disks.extend(ahci::probe(&device)),
            _ => {}
        }
    }
    let mut names = Vec::new();
    let mut found: Vec<FoundDisk> = disks.iter().map(|disk| look_at(disk, false, boot_partition, &mut names)).collect();
    let started = apic::now_us();
    let mut said = false;
    let seen = loop {
        for disk in usb::disk::take_found() {
            found.push(look_at(&disk, true, boot_partition, &mut names));
        }
        let seen: Vec<boot_disk::Seen> = found.iter().map(|f| boot_disk::Seen { usb: f.usb, boot_partition: f.boot_partition.is_some(), drive_c: f.drive_c.is_some() }).collect();
        let waited_ms = (apic::now_us() - started) / 1000;
        if !boot_disk::wait_more(boot_usb, boot_partition.is_some(), &seen, usb_controllers, usb::disk::starting(), waited_ms) {
            if said {
                log!("OTW kernel: waited {waited_ms} ms for USB disks");
            }
            break seen;
        }
        if !said {
            said = true;
            log!("OTW kernel: {}: waiting for USB disks", if boot_usb == Some(true) { "started from a USB disk" } else { "no drive C: on the internal disks" });
        }
        sched::sleep_us(10_000);
    };
    let choice = boot_disk::choose(boot_usb, &seen);
    // For installing OTW onto another disk (#15): each disk, and
    // whether the running system is on it, or may be.
    for (index, disk) in found.iter().enumerate() {
        install::found(&disk.disk, disk.usb, boot_disk::may_run_from(boot_usb, &seen, choice, index));
    }
    if let Some(index) = choice.boot_partition {
        if let Some((fs, first_lba)) = found[index].boot_partition.take() {
            log!("OTW kernel: the boot partition is on {}", found[index].disk.name());
            vga::set_esp(fs);
            crash::esp_found(&found[index].disk, first_lba);
        }
    }
    let drive_c = choice.drive_c.and_then(|i| {
        log!("OTW kernel: drive C: is on {}", found[i].disk.name());
        found[i].drive_c.take()
    });
    if let Some(drive_c) = &drive_c {
        install::set_drive_c(drive_c);
    }
    (names, drive_c)
}

/// Pick the screen mode, find the ACPI tables, read the memory map, end
/// boot services, and hand conventional memory to the heap.
unsafe fn take_machine(image: uefi::Handle, system: *mut uefi::SystemTable) -> (BootInfo, [Region; 512], usize) {
    let boot = (*system).boot_services;
    // No watchdog: the firmware would reset the machine after 5 minutes.
    ((*boot).set_watchdog_timer)(0, 0, 0, core::ptr::null());
    uefi::print(system, "OTW\n");
    // A kernel update waiting: try it (this returns only to boot this
    // kernel).
    update::at_boot(image, system);
    uefi::connect_pci_controllers(system);
    // An install's request for a boot entry (#2274): the firmware's
    // variables are written here, while it still runs the machine, and
    // after its drivers are on the disks (the partition asked for is
    // looked for among them).
    boot_entry::at_boot(image, system);

    let mut gop_ptr: *mut c_void = null_mut();
    let status = ((*boot).locate_protocol)(&uefi::GRAPHICS_OUTPUT_GUID, null_mut(), &mut gop_ptr);
    // No firmware graphics (QEMU's bochs-display on ARM64 has no GOP
    // driver). Boot anyway: vga::init drives that card itself.
    let gop = (status == uefi::SUCCESS && !gop_ptr.is_null()).then_some(gop_ptr as *mut uefi::GraphicsOutput);
    if gop.is_none() {
        uefi::print(system, "OTW: no firmware graphics\n");
    }
    // The mode chosen in Settings, kept on this partition.
    let mut saved = [0u8; 32];
    let wanted = uefi::read_boot_file(image, system, "\\EFI\\OTW\\DISPLAY.TXT", &mut saved)
        .and_then(|n| core::str::from_utf8(&saved[..n]).ok())
        .and_then(otw_vm::win32::adapter::Mode::parse);
    // The display's own idea of its mode (#1764).
    let mut raw_edid = [0u8; 256];
    let edid_len = gop.map_or(0, |gop| uefi::gop_edid(system, gop as *mut c_void, &mut raw_edid));
    let edid = edid::parse(&raw_edid[..edid_len]);
    if let Some(edid) = edid {
        log!("OTW kernel: display EDID: preferred mode {:?}, size {:?} mm", edid.preferred, edid.size_mm);
    }
    let (modes, mode_count) = match gop {
        Some(gop) => choose_mode(gop, wanted, edid.and_then(|e| e.preferred)),
        None => ([(0u16, 0u16); 64], 0),
    };
    // The screen's scale (#23): the panel's size, or the one kept here.
    let panel_mm = edid.and_then(|e| e.size_mm);
    let mut scale_text = [0u8; 16];
    let scale_override = uefi::read_boot_file(image, system, "\\EFI\\OTW\\SCALE.TXT", &mut scale_text)
        .and_then(|n| core::str::from_utf8(&scale_text[..n]).ok())
        .and_then(otw_vm::win32::dpi::parse_scale);
    // The test bridge's secret (#1787): on only with it on this partition.
    let mut bridge_text = [0u8; 512];
    let bridge_length = uefi::read_boot_file(image, system, "\\EFI\\OTW\\BRIDGE.TXT", &mut bridge_text);
    bridge::found(bridge_length.map(|n| &bridge_text[..n]));
    bridge_text.fill(0);
    let (boot_partition, boot_usb) = uefi::boot_partition(image, system);
    let (framebuffer, width, height, stride, bgr, framebuffer_end) = match gop {
        Some(gop) => {
            let mode = &*(*gop).mode;
            let mode_info = &*mode.info;
            (
                mode.frame_buffer_base as *mut u32,
                mode_info.horizontal_resolution as usize,
                mode_info.vertical_resolution as usize,
                mode_info.pixels_per_scan_line as usize,
                mode_info.pixel_format == 1,
                mode.frame_buffer_base + mode.frame_buffer_size as u64,
            )
        }
        None => (core::ptr::null_mut(), 0, 0, 0, true, 0),
    };
    let rsdp = uefi::find_acpi(system);
    let boot_unix_time = uefi::boot_unix_time(system);

    // The memory map, in a buffer on the stack; ExitBootServices needs the
    // key of the latest map, so read it again right before.
    let mut buffer = [0u8; 48 * 1024];
    let mut map_size;
    let mut key = 0usize;
    let mut descriptor_size = 0usize;
    let mut version = 0u32;
    let mut tries = 0;
    let mut firmware_processor = None;
    loop {
        map_size = buffer.len();
        let status = ((*boot).get_memory_map)(&mut map_size, buffer.as_mut_ptr(), &mut key, &mut descriptor_size, &mut version);
        if status != uefi::SUCCESS {
            log!("OTW kernel: cannot read the memory map ({status:#x}, {map_size} bytes)");
            uefi::print(system, "OTW: cannot read the memory map\n");
            halt();
        }
        // The SMBIOS table, read only where the map says memory is (this
        // reads memory and calls nothing: the map's key stays).
        if tries == 0 {
            firmware_processor = uefi::find_smbios_processor(system, &buffer[..map_size.min(buffer.len())], descriptor_size);
        }
        if ((*boot).exit_boot_services)(image, key) == uefi::SUCCESS {
            break;
        }
        tries += 1;
        if tries > 4 {
            halt();
        }
    }
    // The firmware is gone: no more boot services, and no interrupts until
    // the kernel has its own handlers.
    arch::disable_interrupts();

    let mut regions = [Region { kind: 0, start: 0, size: 0, wb: false }; 512];
    let mut count = 0;
    let mut memory_end = framebuffer_end;
    let mut trampoline = 0;
    let mut offset = 0;
    while offset + descriptor_size <= map_size && count < regions.len() {
        let d = &*(buffer.as_ptr().add(offset) as *const uefi::MemoryDescriptor);
        let size = d.number_of_pages * 4096;
        regions[count] = Region { kind: d.kind, start: d.physical_start, size, wb: d.attribute & 0x8 != 0 };
        count += 1;
        // RAM (not device ranges, which are mapped when a driver asks).
        if (1..=10).contains(&d.kind) && d.kind != 8 {
            memory_end = memory_end.max(d.physical_start + size);
        }
        // A free page below 1 MiB (not page 0) to start other CPUs from.
        if trampoline == 0 && d.kind == 7 && d.physical_start < 0x9F000 {
            let page = d.physical_start.max(0x1000);
            if page + 4096 <= (d.physical_start + size).min(0x9F000) {
                trampoline = page;
            }
        }
        offset += descriptor_size;
    }

    let info = BootInfo { framebuffer, width, height, stride, bgr,
        rsdp,
        trampoline,
        memory_end,
        modes,
        mode_count,
        boot_partition,
        boot_usb,
        boot_unix_time,
        firmware_processor,
        panel_mm,
        scale_override,
    };
    (info, regions, count)
}

/// Set the mode `display_mode::choose` picks of those the firmware lists
/// with a framebuffer the desktop can draw: the one chosen in Settings
/// (`wanted`), the display's native one (`native`, from its EDID), the
/// one the firmware booted in when it is the largest, ... (#1764).
/// Returns the modes with a framebuffer.
unsafe fn choose_mode(
    gop: *mut uefi::GraphicsOutput,
    wanted: Option<otw_vm::win32::adapter::Mode>,
    native: Option<(u32, u32)>,
) -> ([(u16, u16); 64], usize) {
    let mode = &*(*gop).mode;
    let mut listed = [display_mode::Listed { number: 0, width: 0, height: 0 }; 256];
    let mut listed_count = 0;
    let mut modes = [(0u16, 0u16); 64];
    let mut count = 0;
    for number in 0..mode.max_mode {
        let mut size = 0usize;
        let mut info: *const uefi::ModeInformation = core::ptr::null();
        if ((*gop).query_mode)(gop, number, &mut size, &mut info) != uefi::SUCCESS || info.is_null() {
            continue;
        }
        let info = &*info;
        let (width, height) = (info.horizontal_resolution, info.vertical_resolution);
        if !display_mode::usable(info.pixel_format, width, height) {
            continue;
        }
        if count < modes.len() && !modes[..count].contains(&(width as u16, height as u16)) {
            modes[count] = (width as u16, height as u16);
            count += 1;
        }
        if listed_count < listed.len() {
            listed[listed_count] = display_mode::Listed { number, width, height };
            listed_count += 1;
        }
    }
    let wanted = wanted.map(|m| (m.width, m.height));
    if let Some(number) = display_mode::choose(&listed[..listed_count], wanted, native, mode.mode) {
        if number != mode.mode {
            ((*gop).set_mode)(gop, number);
        }
    }
    (modes, count)
}

/// A line alone on a black screen, over whatever was there.
pub fn screen_message(text: &str) {
    let info = BOOT_INFO.load(Ordering::SeqCst);
    if info.is_null() {
        return;
    }
    let mut now = unsafe { *info };
    if let Some(screen) = vga::try_screen() {
        now.framebuffer = screen.framebuffer;
        now.width = screen.width;
        now.height = screen.height;
        now.stride = screen.stride;
        now.bgr = screen.bgr;
    }
    unsafe { screen::black_screen(&now, text) };
}

pub fn halt() -> ! {
    arch::halt_forever()
}

/// Stop the machine with `message` on the screen (and in the log).
pub fn fatal(message: &str) -> ! {
    fatal_at(message, crash::Where::Here)
}

/// Stop the machine: the crash screen with `message`, the registers at
/// `at` and the stack from there (#28), the report saved for the next
/// start.
pub fn fatal_at(message: &str, at: crash::Where) -> ! {
    arch::disable_interrupts();
    log!("OTW kernel: stopped: {message}");
    let last_line = if update::on_trial() {
        "This is an update on trial: OTW restarts in 10 seconds with the version it had."
    } else {
        "Restart the machine to continue."
    };
    let reported = crash::stop(message, at, last_line);
    let info = BOOT_INFO.load(Ordering::SeqCst);
    if !reported && !info.is_null() {
        // The screen as it is now (the mode may have changed since the
        // start), else as the firmware left it.
        let mut now = unsafe { *info };
        if let Some(screen) = vga::try_screen() {
            now.framebuffer = screen.framebuffer;
            now.width = screen.width;
            now.height = screen.height;
            now.stride = screen.stride;
            now.bgr = screen.bgr;
        }
        unsafe { screen::blue_screen(&now, message, last_line) };
    }
    // An update on trial that stops: restart, and the kernel installed
    // counts the attempt (and goes back after the last).
    if update::on_trial() {
        arch::spin_ms(10_000);
        arch::reset();
    }
    halt()
}

#[panic_handler]
fn panic(info: &core::panic::PanicInfo) -> ! {
    // A program's call that cannot go on (a block it needed that the heap
    // could not give, #349; any other panic in OTW's code serving it, a
    // bug, #365) ends only that program, when that is safe.
    if let Some((call, runner_at, pid, locks_held, containing)) = sched::stopped_task() {
        use otw_vm::kernel::contain;
        let mut said = String::new();
        let _ = core::fmt::write(&mut said, format_args!("{}", info.message()));
        let serving_call = call != 0 && runner_at != 0;
        // Or a program's start, before anyone looks into it (#2853).
        let loading = !serving_call && sched::current().loading;
        let stopped = contain::Stopped {
            failed_block: contain::allocation_failed(&said),
            serving_call,
            loading,
            pid,
            locks_held,
            // (Asked only with no kernel-wide lock held: each process
            // lock's owner is behind one.)
            others_locks: if locks_held != 0 || containing {
                0
            } else if serving_call {
                runner::others_locks_held(runner_at)
            } else if loading {
                otw_vm::kernel::lock::others_held(core::ptr::null())
            } else {
                0
            },
            interrupts_on: arch::interrupts_enabled(),
            containing,
        };
        match contain::verdict(&stopped) {
            contain::Verdict::EndProgram(cause) => {
                let at = info.location().map(|l| (l.file(), l.line(), l.column()));
                let panic = contain::panic_text(&said, at);
                if loading {
                    runner::contain_loading(cause, &panic)
                }
                runner::contain(runner_at, call, cause, &panic)
            }
            contain::Verdict::StopKernel(why) if (serving_call || loading) && pid != 0 => {
                log!("OTW kernel: a program's call cannot go on; the kernel stops: {why}");
            }
            contain::Verdict::StopKernel(_) => {}
        }
    }
    let mut message = String::new();
    let _ = core::fmt::write(&mut message, format_args!("{info}"));
    // Stopped while serving a program's call (an allocation sized by it
    // that the heap could not give, #348): say which call.
    let call = sched::current_call();
    // SAFETY: an `IatEntry` of the running program's runner, which lives
    // while the call is served (`sched::calling`).
    let entry = (call != 0).then(|| unsafe { &*(call as *const otw_vm::kernel::iat::IatEntry) });
    fatal(&otw_vm::kernel::iat::stopped_during(&message, entry))
}
