//! PCI and PCIe configuration space: memory-mapped ECAM segments from ACPI
//! `MCFG` when present, falling back to PC configuration ports (`0xCF8`/`0xCFC`)
//! on `x86_64`.

#![cfg_attr(test, allow(dead_code))]

/// Byte offset of a 32-bit aligned dword within a mapped PCIe ECAM window
/// covering `start_bus..=end_bus`.
pub fn ecam_offset(start_bus: u8, end_bus: u8, bus: u8, slot: u8, function: u8, offset: u16) -> Option<u64> {
    if bus < start_bus || bus > end_bus || slot >= 32 || function >= 8 || offset >= 4096 {
        return None;
    }
    Some((((bus - start_bus) as u64) << 20) | ((slot as u64) << 15) | ((function as u64) << 12) | ((offset as u64) & 0xFFC))
}

#[cfg(not(test))]
mod imp {
    use alloc::vec::Vec;
    use core::cell::UnsafeCell;
    use core::ptr::{read_volatile, write_volatile};
    use core::sync::atomic::{AtomicUsize, Ordering};

    use super::ecam_offset;

    const MAX_SEGMENTS: usize = 8;

    #[derive(Clone, Copy, Debug)]
    pub struct Device {
        pub bus: u8,
        pub slot: u8,
        pub function: u8,
        pub vendor: u16,
        pub device: u16,
        pub class: u8,
        pub subclass: u8,
        pub interface: u8,
    }

    #[derive(Clone, Copy)]
    struct MappedEcam {
        virt_base: u64,
        segment: u16,
        start_bus: u8,
        end_bus: u8,
    }

    impl MappedEcam {
        const EMPTY: Self = Self { virt_base: 0, segment: 0, start_bus: 0, end_bus: 0 };
    }

    struct EcamTable(UnsafeCell<[MappedEcam; MAX_SEGMENTS]>);
    unsafe impl Sync for EcamTable {}

    static ECAM_INIT: crate::sync::SpinLock<()> = crate::sync::SpinLock::new(());
    static ECAM: EcamTable = EcamTable(UnsafeCell::new([MappedEcam::EMPTY; MAX_SEGMENTS]));
    static ECAM_COUNT: AtomicUsize = AtomicUsize::new(0);

    /// Map PCIe ECAM configuration windows described by ACPI `MCFG`.
    pub fn init(mcfg: &[crate::acpi_tables::EcamSegment]) {
        let _guard = ECAM_INIT.lock();
        ECAM_COUNT.store(0, Ordering::Release);
        let mut count = 0usize;
        for seg in mcfg {
            if seg.start_bus > seg.end_bus || seg.base == 0 || count >= MAX_SEGMENTS {
                continue;
            }
            let window_size = (seg.end_bus as u64 - seg.start_bus as u64 + 1) << 20;
            let virt_base = crate::arch::map_device(seg.base, window_size);
            unsafe {
                (*ECAM.0.get())[count] = MappedEcam {
                    virt_base,
                    segment: seg.segment,
                    start_bus: seg.start_bus,
                    end_bus: seg.end_bus,
                };
            }
            crate::log!(
                "OTW kernel: PCIe ECAM segment {} buses {}..={} at {:#x}",
                seg.segment,
                seg.start_bus,
                seg.end_bus,
                seg.base
            );
            count += 1;
        }
        ECAM_COUNT.store(count, Ordering::Release);
        #[cfg(not(target_arch = "x86_64"))]
        if count == 0 {
            crate::log!("OTW kernel: no MCFG table: PCI unavailable");
        }
    }

    fn ecam_address(bus: u8, slot: u8, function: u8, offset: u16) -> Option<Option<u64>> {
        let count = ECAM_COUNT.load(Ordering::Acquire);
        if count == 0 {
            return None;
        }
        for i in 0..count {
            let seg = unsafe { (*ECAM.0.get())[i] };
            if seg.segment == 0 {
                if let Some(off) = ecam_offset(seg.start_bus, seg.end_bus, bus, slot, function, offset) {
                    return Some(Some(seg.virt_base + off));
                }
            }
        }
        Some(None)
    }

    #[cfg(target_arch = "x86_64")]
    fn outl(port: u16, value: u32) {
        unsafe { core::arch::asm!("out dx, eax", in("dx") port, in("eax") value, options(nomem, nostack)) };
    }

    #[cfg(target_arch = "x86_64")]
    fn inl(port: u16) -> u32 {
        let value: u32;
        unsafe { core::arch::asm!("in eax, dx", out("eax") value, in("dx") port, options(nomem, nostack)) };
        value
    }

    #[cfg(target_arch = "x86_64")]
    fn address(bus: u8, slot: u8, function: u8, offset: u8) -> u32 {
        1 << 31 | (bus as u32) << 16 | (slot as u32) << 11 | (function as u32) << 8 | (offset as u32 & 0xFC)
    }

    /// The address and data ports are one pair for every CPU: one access at a
    /// time (drivers' tasks run on any CPU).
    #[cfg(target_arch = "x86_64")]
    static CONFIG: crate::sync::SpinLock<()> = crate::sync::SpinLock::new(());

    #[cfg(target_arch = "x86_64")]
    fn port_config_read(bus: u8, slot: u8, function: u8, offset: u8) -> u32 {
        if slot >= 32 || function >= 8 {
            return u32::MAX;
        }
        let _held = CONFIG.lock();
        outl(0xCF8, address(bus, slot, function, offset));
        inl(0xCFC)
    }

    #[cfg(target_arch = "x86_64")]
    fn port_config_write(bus: u8, slot: u8, function: u8, offset: u8, value: u32) {
        if slot >= 32 || function >= 8 {
            return;
        }
        let _held = CONFIG.lock();
        outl(0xCF8, address(bus, slot, function, offset));
        outl(0xCFC, value);
    }

    /// A dword of any function's configuration space (ACPI's PCI regions).
    pub fn read_config(bus: u8, slot: u8, function: u8, offset: u8) -> u32 {
        match ecam_address(bus, slot, function, offset as u16) {
            Some(Some(addr)) => unsafe { read_volatile(addr as *const u32) },
            Some(None) => u32::MAX,
            None => {
                #[cfg(target_arch = "x86_64")]
                {
                    port_config_read(bus, slot, function, offset)
                }
                #[cfg(not(target_arch = "x86_64"))]
                {
                    u32::MAX
                }
            }
        }
    }

    pub fn write_config(bus: u8, slot: u8, function: u8, offset: u8, value: u32) {
        match ecam_address(bus, slot, function, offset as u16) {
            Some(Some(addr)) => unsafe { write_volatile(addr as *mut u32, value) },
            Some(None) => {}
            None => {
                #[cfg(target_arch = "x86_64")]
                {
                    port_config_write(bus, slot, function, offset, value);
                }
                #[cfg(not(target_arch = "x86_64"))]
                {
                    let _ = (bus, slot, function, offset, value);
                }
            }
        }
    }

    impl Device {
        pub fn read(&self, offset: u8) -> u32 {
            read_config(self.bus, self.slot, self.function, offset)
        }

        pub fn write(&self, offset: u8, value: u32) {
            write_config(self.bus, self.slot, self.function, offset, value)
        }

        /// The memory address a base address register points at (64-bit BARs
        /// take two), and the size of the region.
        pub fn bar(&self, index: u8) -> (u64, u64) {
            let offset = 0x10 + index * 4;
            let low = self.read(offset);
            if low & 1 != 0 {
                return (0, 0); // I/O ports
            }
            let wide = low & 0x6 == 0x4;
            let high = if wide { self.read(offset + 4) } else { 0 };
            // Size: write all ones, read back the mask, restore.
            self.write(offset, u32::MAX);
            let mask = self.read(offset) & !0xF;
            self.write(offset, low);
            let size = (!mask).wrapping_add(1) as u64;
            ((high as u64) << 32 | (low & !0xF) as u64, size)
        }

        /// The first base address register that points at memory, if any:
        /// (index, address, size).
        pub fn memory_bar(&self) -> Option<(u8, u64, u64)> {
            let mut index = 0;
            while index < 6 {
                let low = self.read(0x10 + index * 4);
                if low & 1 == 0 {
                    let (base, size) = self.bar(index);
                    if base != 0 && size != 0 {
                        return Some((index, base, size));
                    }
                }
                // A 64-bit memory BAR takes two.
                index += if low & 1 == 0 && low & 0x6 == 0x4 { 2 } else { 1 };
            }
            None
        }

        /// Let the device reach memory (bus mastering) and its registers.
        pub fn enable(&self) {
            let command = self.read(0x04);
            // Memory space, bus master; INTx off (the kernel polls, or
            // takes message-signalled interrupts, which this bit leaves).
            self.write(0x04, (command & 0xFFFF) | 0x2 | 0x4 | 0x400);
        }

        /// Have the function signal its interrupts as `message` (address,
        /// data; `msi::message`), with its MSI capability, else its MSI-X
        /// one's first entry (#1768). Ok(true) for MSI-X; Err: why not.
        #[cfg_attr(not(target_arch = "x86_64"), allow(dead_code))]
        pub fn enable_msi(&self, message: (u64, u32)) -> Result<bool, &'static str> {
            use crate::msi;
            let (found_msi, found_msix) = msi::find(|at| self.read(at));
            if let Some(cap) = found_msi {
                let header = self.read(cap.at);
                for (at, value) in msi::msi_writes(&cap, header, message) {
                    self.write(at, value);
                }
                return if self.read(cap.at) >> 16 & 1 != 0 { Ok(false) } else { Err("MSI would not turn on") };
            }
            let Some(cap) = found_msix else { return Err("no MSI or MSI-X capability") };
            let (base, size) = self.bar(cap.bar);
            if base == 0 || cap.offset as u64 + 16 > size {
                return Err("MSI-X table not in a memory BAR");
            }
            let header = self.read(cap.at);
            // On, every vector masked while the entry is written.
            self.write(cap.at, msi::msix_control(header, true));
            let table = crate::arch::map_device(base + cap.offset as u64, cap.entries as u64 * 16);
            for (i, value) in msi::msix_entry(message).iter().enumerate() {
                unsafe { write_volatile((table + 4 * i as u64) as *mut u32, *value) };
            }
            self.write(cap.at, msi::msix_control(header, false));
            if self.read(cap.at) >> 31 & 1 != 0 {
                Ok(true)
            } else {
                Err("MSI-X would not turn on")
            }
        }
    }

    /// Every PCI function on every bus.
    pub fn scan() -> Vec<Device> {
        let mut devices = Vec::new();
        for bus in 0..=255u8 {
            for slot in 0..32u8 {
                for function in 0..8u8 {
                    let id = read_config(bus, slot, function, 0);
                    if id & 0xFFFF == 0xFFFF {
                        if function == 0 {
                            break;
                        }
                        continue;
                    }
                    let device = Device {
                        bus,
                        slot,
                        function,
                        vendor: id as u16,
                        device: (id >> 16) as u16,
                        class: 0,
                        subclass: 0,
                        interface: 0,
                    };
                    let class = device.read(0x08);
                    let device = Device {
                        class: (class >> 24) as u8,
                        subclass: (class >> 16) as u8,
                        interface: (class >> 8) as u8,
                        ..device
                    };
                    devices.push(device);
                    // A single-function device answers on every function.
                    if function == 0 && device.read(0x0C) >> 16 & 0x80 == 0 {
                        break;
                    }
                }
            }
        }
        devices
    }
}

#[cfg(not(test))]
pub use imp::*;

#[cfg(test)]
mod tests {
    use super::ecam_offset;

    #[test]
    fn ecam_offset_encodes_bus_slot_function_and_dword_aligned_register() {
        assert_eq!(ecam_offset(0, 255, 0, 0, 0, 0), Some(0));
        assert_eq!(
            ecam_offset(0, 255, 3, 17, 5, 0x124),
            Some((3u64 << 20) | (17u64 << 15) | (5u64 << 12) | 0x124)
        );
        // Unaligned byte offsets within a dword mask to 0xFFC.
        assert_eq!(
            ecam_offset(0, 255, 1, 2, 3, 0x103),
            Some((1u64 << 20) | (2u64 << 15) | (3u64 << 12) | 0x100)
        );
        // Extended PCIe configuration space up to 0xFFF.
        assert_eq!(
            ecam_offset(0, 255, 0, 31, 7, 0xFFF),
            Some((31u64 << 15) | (7u64 << 12) | 0xFFC)
        );
    }

    #[test]
    fn ecam_offset_relativizes_to_segment_start_bus() {
        assert_eq!(ecam_offset(0x10, 0x7F, 0x10, 0, 0, 0), Some(0));
        assert_eq!(
            ecam_offset(0x10, 0x7F, 0x12, 4, 2, 0xFFC),
            Some((2u64 << 20) | (4u64 << 15) | (2u64 << 12) | 0xFFC)
        );
        assert_eq!(
            ecam_offset(0x10, 0x7F, 0x7F, 0, 0, 0x04),
            Some(((0x7Fu64 - 0x10u64) << 20) | 0x04)
        );
    }

    #[test]
    fn ecam_offset_rejects_out_of_range_coordinates() {
        assert_eq!(ecam_offset(0x10, 0x7F, 0x0F, 0, 0, 0), None);
        assert_eq!(ecam_offset(0x10, 0x7F, 0x80, 0, 0, 0), None);
        assert_eq!(ecam_offset(0, 255, 0, 32, 0, 0), None);
        assert_eq!(ecam_offset(0, 255, 0, 0, 8, 0), None);
        assert_eq!(ecam_offset(0, 255, 0, 0, 0, 4096), None);
    }
}
