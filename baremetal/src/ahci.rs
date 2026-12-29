//! SATA disks behind an AHCI controller (most PCs of the last fifteen
//! years), read and written: the ports with a disk found, their registers
//! and memory given to the driver proper (`ahci_port`).

use alloc::format;
use alloc::string::String;
use alloc::sync::Arc;
use alloc::vec::Vec;

use crate::ahci_port::{Memory, Port, DISK, MAX_TRANSFER};
use crate::disk::{region, Disk, Registers, STOP_SPINS};
use crate::disk_device::Device;
use crate::sync::{Guard, SpinLock};
use crate::{arch, ata_identify, log, pci};

struct Core(Port<Registers>);

// SAFETY: its memory is its own, and reached with the lock held.
unsafe impl Send for Core {}

pub struct SataDisk {
    port: SpinLock<Core>,
    /// 512, or 4096.
    sector_size: usize,
    sectors: u64,
    name: String,
    serial: String,
}

/// The SATA disks on an AHCI controller.
pub fn probe(device: &pci::Device) -> Vec<Arc<dyn Disk>> {
    let mut disks: Vec<Arc<dyn Disk>> = Vec::new();
    device.enable();
    let (base, size) = device.bar(5);
    if base == 0 {
        return disks;
    }
    let base = arch::map_device(base, size.max(0x1100));
    let controller = Registers(base);
    controller.write32(0x04, controller.read32(0x04) | 1 << 31); // AHCI mode
    let implemented = controller.read32(0x0C);
    for index in 0..32u64 {
        if implemented & (1 << index) == 0 {
            continue;
        }
        let registers = Registers(base + 0x100 + index * 0x80);
        // A device present and talking (DET 3), and a disk (not ATAPI).
        if registers.read32(0x28) & 0xF != 3 || registers.read32(0x24) != DISK {
            continue;
        }
        let memory = Memory { list: region(1024), received: region(256), table: region(256), buffer: region(MAX_TRANSFER) };
        let mut port = match Port::start(registers, memory) {
            Ok(port) => port,
            Err(why) => {
                log!("OTW kernel: SATA port {index}: {why}: not used");
                continue;
            }
        };
        // The size (LBA48 sectors) and model.
        let id = match port.identify() {
            Ok(id) => id,
            Err(why) => {
                log!("OTW kernel: SATA port {index}: the disk does not say what it is: {why}");
                continue;
            }
        };
        let word = |w: usize| u16::from_le_bytes([id[w * 2], id[w * 2 + 1]]) as u64;
        let sectors = word(100) | word(101) << 16 | word(102) << 32 | word(103) << 48;
        let (model, serial) = (ata_identify::text(&id, ata_identify::MODEL), ata_identify::text(&id, ata_identify::SERIAL));
        let sector_size = ata_identify::sector_size(&id);
        if !matches!(sector_size, 512 | 4096) {
            log!("OTW kernel: SATA {model}: sectors of {sector_size} bytes: not used");
            continue;
        }
        port.set_sector_size(sector_size);
        disks.push(Arc::new(SataDisk { port: SpinLock::new(Core(port)), sector_size, sectors, name: format!("SATA {model}"), serial }));
    }
    disks
}

impl SataDisk {
    /// `work` with the port; commands that did not complete are told of
    /// once its lock is let go.
    fn run(&self, mut guard: Guard<'_, Core>, work: impl FnOnce(&mut Port<Registers>) -> Result<(), &'static str>) -> Result<(), &'static str> {
        let port = &mut guard.0;
        let before = (port.timeouts, port.resets, port.given_up());
        let result = work(port);
        let after = (port.timeouts, port.resets, port.given_up());
        drop(guard);
        if after != before {
            log!(
                "OTW kernel: {}: {} commands not completed, {} resets{}: {}",
                self.name,
                after.0 - before.0,
                after.1 - before.1,
                if after.2 { ", given up" } else { "" },
                result.err().unwrap_or("done after all")
            );
        }
        result
    }

    fn whole_sectors(&self, data: &[u8]) -> Result<(), &'static str> {
        if data.len() % self.sector_size != 0 {
            return Err("a write of part of a sector");
        }
        Ok(())
    }

    /// The port, when the kernel stops.
    fn stopped(&self) -> Result<Guard<'_, Core>, &'static str> {
        self.port.lock_within(STOP_SPINS).ok_or("the disk is in use")
    }
}

impl Disk for SataDisk {
    fn name(&self) -> String {
        self.name.clone()
    }

    fn serial(&self) -> String {
        self.serial.clone()
    }

    fn sector_size(&self) -> usize {
        self.sector_size
    }

    fn sectors(&self) -> u64 {
        self.sectors
    }

    fn read(&self, lba: u64, buffer: &mut [u8]) -> Result<(), &'static str> {
        self.run(self.port.lock(), |port| port.read(lba, buffer))
    }

    fn writable(&self) -> bool {
        true
    }

    fn write(&self, lba: u64, data: &[u8]) -> Result<(), &'static str> {
        self.whole_sectors(data)?;
        self.run(self.port.lock(), |port| port.write(lba, data))
    }

    fn flush(&self) -> Result<(), &'static str> {
        self.run(self.port.lock(), |port| port.flush())
    }

    fn write_stopped(&self, lba: u64, data: &[u8]) -> Result<(), &'static str> {
        self.whole_sectors(data)?;
        self.run(self.stopped()?, |port| port.write(lba, data))
    }

    fn flush_stopped(&self) -> Result<(), &'static str> {
        self.run(self.stopped()?, |port| port.flush())
    }
}
