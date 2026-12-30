//! The machine's power through ACPI (`otw_vm::acpi`): the AML of its DSDT
//! and SSDTs, run over the real ports, memory and PCI configuration space;
//! the SCI interrupt and what it says (the power button, the lid, the
//! battery); turning the machine off (S5) and restarting it (the FADT's
//! reset register, else the keyboard controller, else a triple fault).

use alloc::string::String;
use alloc::vec::Vec;
use core::sync::atomic::{AtomicBool, AtomicU32, Ordering};

use otw_vm::acpi::aml::{AmlError, Host, PciAddress, Space};
use otw_vm::acpi::fadt::Fadt;
use otw_vm::acpi::{Event, Platform, S3, S5};
use otw_vm::platform::sync::Mutex;

use crate::{apic, log};
#[cfg(target_arch = "x86_64")]
use crate::io;

#[cfg_attr(not(target_arch = "x86_64"), allow(dead_code))]
pub const SCI_VECTOR: u8 = 42;

/// The ACPI platform, run by one task at a time.
struct Acpi(Platform);
// Its objects are touched only under the lock.
unsafe impl Send for Acpi {}

static ACPI: Mutex<Option<Acpi>> = Mutex::new(None);
/// The SCI came and is masked until its events are handled.
static SCI_PENDING: AtomicBool = AtomicBool::new(false);
/// Where the SCI's line is: I/O APIC base and index (0: not routed).
#[cfg(target_arch = "x86_64")]
static SCI_LINE: Mutex<Option<(u64, u32)>> = Mutex::new(None);
/// Drive C:, marked clean when the machine goes off.
static DRIVE_C: Mutex<Option<otw_vm::fat32::Fat32FileSystem>> = Mutex::new(None);
/// Events for the desktop.
static EVENTS: Mutex<Vec<Event>> = Mutex::new(Vec::new());
/// The battery's last charge (for the low-battery warnings).
static LAST_PERCENT: AtomicU32 = AtomicU32::new(u32::MAX);

/// The hardware AML reaches.
struct KernelHost;

#[cfg(target_arch = "x86_64")]
fn port_read(port: u16, bits: u8) -> u64 {
    unsafe {
        match bits {
            8 => io::inb(port) as u64,
            16 => {
                let v: u16;
                core::arch::asm!("in ax, dx", out("ax") v, in("dx") port, options(nomem, nostack));
                v as u64
            }
            _ => {
                let v: u32;
                core::arch::asm!("in eax, dx", out("eax") v, in("dx") port, options(nomem, nostack));
                v as u64
            }
        }
    }
}

#[cfg(target_arch = "x86_64")]
fn port_write(port: u16, bits: u8, value: u64) {
    unsafe {
        match bits {
            8 => io::outb(port, value as u8),
            16 => core::arch::asm!("out dx, ax", in("dx") port, in("ax") value as u16, options(nomem, nostack)),
            _ => core::arch::asm!("out dx, eax", in("dx") port, in("eax") value as u32, options(nomem, nostack)),
        }
    }
}

/// Physical memory, uncached (operation regions are device registers or
/// the firmware's own memory).
fn memory_at(address: u64, bytes: u64) -> u64 {
    let page = address & !0xFFF;
    let base = crate::arch::map_device(page, (address + bytes - page).div_ceil(4096) * 4096);
    base + (address - page)
}

impl Host for KernelHost {
    fn read(&mut self, space: Space, address: u64, bits: u8) -> Result<u64, AmlError> {
        match space {
            #[cfg(target_arch = "x86_64")]
            Space::Io => {
                if bits == 64 {
                    return Ok(port_read(address as u16, 32) | port_read(address as u16 + 4, 32) << 32);
                }
                Ok(port_read(address as u16, bits))
            }
            Space::Memory => {
                let at = memory_at(address, (bits / 8) as u64);
                Ok(unsafe {
                    match bits {
                        8 => core::ptr::read_volatile(at as *const u8) as u64,
                        16 => core::ptr::read_volatile(at as *const u16) as u64,
                        32 => core::ptr::read_volatile(at as *const u32) as u64,
                        _ => core::ptr::read_volatile(at as *const u64),
                    }
                })
            }
            #[cfg(target_arch = "x86_64")]
            Space::Cmos => {
                let mut v = 0;
                for i in 0..(bits / 8) as u64 {
                    port_write(0x70, 8, address + i);
                    v |= port_read(0x71, 8) << (8 * i);
                }
                Ok(v)
            }
            other => Err(AmlError(alloc::format!("no access to address space {}", other.number()))),
        }
    }

    fn write(&mut self, space: Space, address: u64, bits: u8, value: u64) -> Result<(), AmlError> {
        match space {
            #[cfg(target_arch = "x86_64")]
            Space::Io => {
                if bits == 64 {
                    port_write(address as u16, 32, value);
                    port_write(address as u16 + 4, 32, value >> 32);
                } else {
                    port_write(address as u16, bits, value);
                }
                Ok(())
            }
            Space::Memory => {
                let at = memory_at(address, (bits / 8) as u64);
                unsafe {
                    match bits {
                        8 => core::ptr::write_volatile(at as *mut u8, value as u8),
                        16 => core::ptr::write_volatile(at as *mut u16, value as u16),
                        32 => core::ptr::write_volatile(at as *mut u32, value as u32),
                        _ => core::ptr::write_volatile(at as *mut u64, value),
                    }
                }
                Ok(())
            }
            #[cfg(target_arch = "x86_64")]
            Space::Cmos => {
                for i in 0..(bits / 8) as u64 {
                    port_write(0x70, 8, address + i);
                    port_write(0x71, 8, value >> (8 * i) & 0xFF);
                }
                Ok(())
            }
            other => Err(AmlError(alloc::format!("no access to address space {}", other.number()))),
        }
    }

    fn read_pci(&mut self, at: PciAddress, offset: u64, bits: u8) -> u64 {
        if at.segment != 0 || offset >= 256 {
            return u64::MAX >> (64 - bits as u32);
        }
        let dword = crate::pci::read_config(at.bus, at.device, at.function, (offset & !3) as u8) as u64;
        let shifted = dword >> ((offset & 3) * 8);
        if bits >= 32 {
            shifted
        } else {
            shifted & ((1u64 << bits) - 1)
        }
    }

    fn write_pci(&mut self, at: PciAddress, offset: u64, bits: u8, value: u64) {
        if at.segment != 0 || offset >= 256 {
            return;
        }
        let aligned = (offset & !3) as u8;
        let new = if bits >= 32 {
            value as u32
        } else {
            let shift = (offset & 3) * 8;
            let mask = (((1u64 << bits) - 1) << shift) as u32;
            let old = crate::pci::read_config(at.bus, at.device, at.function, aligned);
            (old & !mask) | (((value << shift) as u32) & mask)
        };
        crate::pci::write_config(at.bus, at.device, at.function, aligned, new);
    }

    fn sleep_ms(&mut self, ms: u64) {
        crate::sched::sleep_us(ms * 1000);
    }

    fn stall_us(&mut self, us: u64) {
        apic::delay_us(us);
    }

    fn notify(&mut self, path: &str, value: u64) {
        if otw_vm::platform::env::var("OTW_TRACE_ACPI").is_ok() {
            log!("OTW kernel: [acpi] Notify({path}, {value:#x})");
        }
    }

    fn timer(&mut self) -> u64 {
        apic::now_us() * 10
    }

    fn debug(&mut self, text: &str) {
        log!("OTW kernel: [acpi] debug: {text}");
    }
}

/// Load the machine's AML, switch to ACPI mode, and let the SCI tell of
/// the power button and the rest.
pub fn init(machine: &crate::acpi::Machine) {
    #[cfg(target_arch = "aarch64")]
    if machine.arm_boot.psci_compliant {
        otw_vm::win32::power::set_capabilities(otw_vm::win32::power::Capabilities {
            sleep: false,
            hibernate: false,
            power_off: true,
        });
    }
    let Some(fadt) = machine.table(b"FACP").and_then(|t| Fadt::parse(&t.bytes())) else {
        log!("OTW kernel: no FADT: no ACPI power management");
        return;
    };
    let started = apic::now_us();
    let mut host = KernelHost;
    let mut platform = Platform::new(fadt);
    let mut tables = 0;
    for table in machine.all(b"DSDT").chain(machine.all(b"SSDT")) {
        match platform.load(&table.bytes(), &mut host) {
            Ok(()) => tables += 1,
            Err(e) => log!("OTW kernel: ACPI table at {:#x} not loaded: {e}", table.address),
        }
    }
    platform.start(&mut host);
    let mode = platform.enable_acpi_mode(&mut host);
    if let Err(e) = platform.enable_events(&mut host) {
        log!("OTW kernel: ACPI events cannot be enabled: {e}");
    }
    let s3 = platform.sleep_types(S3, &mut host);
    let s5 = platform.sleep_types(S5, &mut host);
    for warning in platform.aml.warnings.drain(..) {
        log!("OTW kernel: [acpi] {warning}");
    }
    log!(
        "OTW kernel: ACPI: {tables} tables, {} names in {} ms; ACPI mode {:?}; S3 {s3:?}, S5 {s5:?}; power button {}; reset register {}; {}",
        platform.aml.paths().count(),
        (apic::now_us() - started) / 1000,
        mode,
        if platform.fadt.fixed_power_button() { "fixed" } else { "a device" },
        if platform.fadt.reset_supported() { "yes" } else { "no" },
        if let Some(ec) = &platform.ec { alloc::format!("embedded controller {} at {:#x}/{:#x}", ec.path, ec.ports.data, ec.ports.command) } else { String::from("no embedded controller") },
    );
    otw_vm::win32::power::set_capabilities(otw_vm::win32::power::Capabilities {
        // Sleeping needs the kernel to bring every CPU and device back on
        // waking, which it does not yet (issue: S3 resume).
        sleep: false,
        hibernate: false,
        power_off: s5.is_some() || (cfg!(target_arch = "aarch64") && machine.arm_boot.psci_compliant),
    });
    let sci = platform.fadt.sci_interrupt;
    *ACPI.lock().unwrap() = Some(Acpi(platform));
    route_sci(machine, sci);
    read_power_source();
    crate::sched::spawn(events_task);
}

/// Wire the SCI through the I/O APIC to this CPU: level-triggered and
/// active low (as ACPI says), unless the MADT says otherwise for its line.
#[cfg(target_arch = "x86_64")]
fn route_sci(machine: &crate::acpi::Machine, sci: u16) {
    let (line, flags) = machine
        .overrides
        .iter()
        .find(|(source, _, _)| *source as u16 == sci)
        .map(|&(_, line, flags)| (line, flags))
        .unwrap_or((sci as u32, 0));
    let Some(&(base, first)) = machine.io_apics.iter().find(|(base, first)| line >= *first && line < first + io::io_apic_lines(*base)) else {
        log!("OTW kernel: the SCI (line {line}) is on no I/O APIC: no power button");
        return;
    };
    let mut low = SCI_VECTOR as u32;
    // Polarity: 1 high, 3 low, 0 the SCI's own (low).
    if flags & 3 != 1 {
        low |= 1 << 13;
    }
    // Trigger: 1 edge, 3 level, 0 the SCI's own (level).
    if (flags >> 2) & 3 != 1 {
        low |= 1 << 15;
    }
    let index = line - first;
    io::io_apic_write(base, 0x11 + 2 * index, crate::apic::apic_id() << 24);
    io::io_apic_write(base, 0x10 + 2 * index, low);
    *SCI_LINE.lock().unwrap() = Some((base, index));
    log!("OTW kernel: SCI on line {line} ({})", if low & (1 << 15) != 0 { "level" } else { "edge" });
}

#[cfg(not(target_arch = "x86_64"))]
fn route_sci(_machine: &crate::acpi::Machine, _sci: u16) {}

#[cfg(target_arch = "x86_64")]
fn set_sci_masked(masked: bool) {
    if let Ok(line) = SCI_LINE.try_lock() {
        if let Some((base, index)) = *line {
            let low = io::io_apic_read(base, 0x10 + 2 * index);
            let low = if masked { low | 1 << 16 } else { low & !(1 << 16) };
            io::io_apic_write(base, 0x10 + 2 * index, low);
        }
    }
}

#[cfg(not(target_arch = "x86_64"))]
fn set_sci_masked(_masked: bool) {}

/// The SCI interrupted: mask it (it is level-triggered and stays up until
/// its events are cleared) and let the events task handle it.
#[cfg_attr(not(target_arch = "x86_64"), allow(dead_code))]
pub fn sci_interrupt() {
    set_sci_masked(true);
    SCI_PENDING.store(true, Ordering::Release);
}

/// Handle the SCI's events as they come, and look at the battery now and
/// then.
fn events_task() {
    let mut last_battery = apic::now_us();
    loop {
        crate::sched::sleep_us(20_000);
        if SCI_PENDING.swap(false, Ordering::AcqRel) {
            let events = {
                let mut acpi = ACPI.lock().unwrap();
                match acpi.as_mut() {
                    Some(Acpi(platform)) => platform.handle_sci(&mut KernelHost),
                    None => Vec::new(),
                }
            };
            set_sci_masked(false);
            for event in &events {
                log!("OTW kernel: ACPI event: {event:?}");
            }
            if events.iter().any(|e| matches!(e, Event::Battery | Event::Ac)) {
                read_power_source();
                otw_vm::win32::power::broadcast(otw_vm::win32::power::PBT_APMPOWERSTATUSCHANGE);
            }
            EVENTS.lock().unwrap().extend(events);
        }
        if apic::now_us() - last_battery > 30_000_000 {
            last_battery = apic::now_us();
            read_power_source();
        }
    }
}

/// What the platform told since the last look (the desktop acts on the
/// buttons and the lid).
pub fn take_events() -> Vec<Event> {
    core::mem::take(&mut *EVENTS.lock().unwrap())
}

/// Read the AC adapter and batteries into what GetSystemPowerStatus
/// says, and warn when the battery runs low.
fn read_power_source() {
    let source = {
        let mut acpi = ACPI.lock().unwrap();
        let Some(Acpi(platform)) = acpi.as_mut() else { return };
        platform.power_source(&mut KernelHost)
    };
    let status = otw_vm::win32::power::Status::of(&source);
    otw_vm::win32::power::set_status(status);
    if !source.has_battery() {
        return;
    }
    let percent = status.battery_percent as u32;
    let before = LAST_PERCENT.swap(percent, Ordering::Relaxed);
    if before == u32::MAX {
        log!("OTW kernel: battery {}%, {}", percent, if source.on_ac() { "on AC" } else { "on battery" });
    }
    if !source.on_ac() && percent <= 100 {
        for (threshold, text) in [(5u32, "The battery is nearly empty: save your work and plug the computer in."), (10, "The battery is low: plug the computer in soon.")] {
            if percent <= threshold && (before == u32::MAX || before > threshold) {
                crate::desktop::notify(String::from("Battery"), alloc::format!("{percent}% left. {text}"));
                break;
            }
        }
    }
}

/// Set the screen's brightness one step up or down (the brightness keys
/// of a laptop's keyboard, which ACPI reports).
pub fn step_brightness(up: bool) {
    let mut acpi = ACPI.lock().unwrap();
    let Some(Acpi(platform)) = acpi.as_mut() else { return };
    let mut host = KernelHost;
    for light in platform.backlights(&mut host) {
        let now = platform.brightness(&mut host, &light).unwrap_or(light.on_ac.unwrap_or(100));
        let next = light.step(now, up);
        match platform.set_brightness(&mut host, &light, next) {
            Ok(level) => log!("OTW kernel: brightness {level}%"),
            Err(e) => log!("OTW kernel: brightness cannot be set: {e}"),
        }
    }
}

/// Whether the lid is open (None: no lid).
pub fn lid_open() -> Option<bool> {
    let mut acpi = ACPI.lock().unwrap();
    let Acpi(platform) = acpi.as_mut()?;
    platform.lid_open(&mut KernelHost)
}

/// Drive C: was found: it is in use from now (marked so on the disk)
/// until it is shut down cleanly.
pub fn drive_c_mounted(drive: &otw_vm::fat32::Fat32FileSystem) {
    if !drive.writable() {
        return;
    }
    match drive.cleanly_shut_down() {
        Ok(false) => {
            log!("OTW kernel: drive C: was not shut down cleanly last time: checking it");
            check_drive(drive);
        }
        Ok(true) => {}
        Err(e) => log!("OTW kernel: drive C:'s state cannot be read: {e}"),
    }
    if let Err(e) = drive.mark_clean(false) {
        log!("OTW kernel: drive C: cannot be marked in use: {e}");
    }
    *DRIVE_C.lock().unwrap() = Some(drive.clone());
}

/// Check drive C: after an unclean shutdown (as Windows' autochk does at
/// the start), and tell the user what is wrong (#28).
fn check_drive(drive: &otw_vm::fat32::Fat32FileSystem) {
    let started = crate::apic::now_us();
    match drive.check() {
        Ok(report) => {
            log!("OTW kernel: checked {} in {} ms", report.summary("drive C:"), (crate::apic::now_us() - started) / 1000);
            for problem in &report.problems {
                log!("OTW kernel:   {problem}");
            }
            if let Some(text) = report.notice("Drive C:") {
                crate::desktop::notify(String::from("Disk Check"), text);
            }
        }
        Err(e) => log!("OTW kernel: drive C: cannot be checked: {e}"),
    }
}

/// Put the file systems away and flush the disks: what open files' handles
/// changed and still hold written back first (#1826).
fn put_disks_away() {
    // The access lists' changes still waiting for their journal (#3047);
    // not once the kernel has stopped for a fault (what is in memory may
    // be half changed then: the drive keeps what was written before).
    if !crate::crash::STOPPED.load(Ordering::SeqCst) {
        otw_vm::win32::security::kept_writer::flush();
    }
    let written = otw_vm::platform::fs::write_back_held(true);
    if written > 0 {
        log!("OTW kernel: {written} open files' changes written back");
    }
    if let Some(drive) = DRIVE_C.lock().unwrap().as_ref() {
        match drive.mark_clean(true) {
            Ok(()) => log!("OTW kernel: drive C: marked clean"),
            Err(e) => log!("OTW kernel: drive C: cannot be marked clean: {e}"),
        }
    }
    crate::disk::flush_all();
}

/// Turn the machine off: the disks put away, `_PTS(5)`, then S5 through
/// the PM1 control registers. If the machine stays on, say it may be
/// turned off.
pub fn power_off() -> ! {
    log!("OTW kernel: shutting down");
    put_disks_away();
    if let Ok(mut acpi) = ACPI.try_lock() {
        if let Some(Acpi(platform)) = acpi.as_mut() {
            if let Err(e) = platform.enter_sleep_state(S5, &mut KernelHost) {
                log!("OTW kernel: S5 failed: {e}");
            }
        }
    }
    #[cfg(target_arch = "aarch64")]
    crate::smp::psci_system_off();
    // Still here: the firmware did not turn it off.
    apic::delay_us(2_000_000);
    crate::arch::disable_interrupts();
    log!("OTW kernel: the machine did not turn itself off");
    crate::screen_message("It is now safe to turn off your computer.");
    crate::halt()
}

/// Restart: the disks put away, then the FADT's reset register (and the
/// keyboard controller, then a triple fault, if that does nothing).
pub fn restart() -> ! {
    log!("OTW kernel: restarting");
    put_disks_away();
    if let Ok(acpi) = ACPI.try_lock() {
        if let Some(Acpi(platform)) = acpi.as_ref() {
            crate::arch::disable_interrupts();
            if platform.reset(&mut KernelHost) {
                apic::delay_us(500_000);
                log!("OTW kernel: the reset register did not restart the machine");
            }
        }
    }
    crate::arch::reset()
}
