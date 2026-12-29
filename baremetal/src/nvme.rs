//! NVMe disks (most new PCs), read and written: the controller found on
//! the PCI bus, its registers and memory given to the driver proper
//! (`nvme_core`).

use alloc::format;
use alloc::string::String;

use crate::disk::{region, Disk, Registers, STOP_SPINS};
use crate::nvme_core::{Controller, Memory, MAX_TRANSFER, QUEUE};
use crate::sync::{Guard, SpinLock};
use crate::{arch, log, pci};

pub struct Nvme {
    controller: SpinLock<Core>,
    sector_size: usize,
    sectors: u64,
    name: String,
    serial: String,
}

struct Core(Controller<Registers>);

// SAFETY: its memory is its own, and reached with the lock held.
unsafe impl Send for Core {}

pub fn probe(device: &pci::Device) -> Option<Nvme> {
    device.enable();
    let (base, size) = device.bar(0);
    if base == 0 {
        return None;
    }
    let registers = Registers(arch::map_device(base, size.max(0x4000)));
    let queues = || [region(QUEUE * 64), region(QUEUE * 16)];
    let memory = Memory { admin: queues(), io: queues(), buffer: region(MAX_TRANSFER), prp_list: region(4096) };
    let mut controller = match Controller::start(registers, memory) {
        Ok(controller) => controller,
        Err(why) => {
            log!("OTW kernel: NVMe: {why}");
            return None;
        }
    };
    let Some(identity) = controller.identify() else {
        log!("OTW kernel: NVMe: the controller does not say what its disk is");
        return None;
    };
    Some(Nvme {
        controller: SpinLock::new(Core(controller)),
        sector_size: identity.sector_size,
        sectors: identity.sectors,
        name: format!("NVMe {}", identity.model),
        serial: identity.serial,
    })
}

impl Nvme {
    /// `work` with the controller; commands that did not complete in time
    /// are told of once its lock is let go.
    fn run(&self, mut guard: Guard<'_, Core>, work: impl FnOnce(&mut Controller<Registers>) -> Result<(), &'static str>) -> Result<(), &'static str> {
        let controller = &mut guard.0;
        let before = (controller.timeouts, controller.resets, controller.given_up());
        let result = work(controller);
        let after = (controller.timeouts, controller.resets, controller.given_up());
        drop(guard);
        if after != before {
            log!(
                "OTW kernel: {}: {} commands not answered in time, {} resets{}: {}",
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

    /// The controller, when the kernel stops.
    fn stopped(&self) -> Result<Guard<'_, Core>, &'static str> {
        self.controller.lock_within(STOP_SPINS).ok_or("the disk is in use")
    }
}

impl Disk for Nvme {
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
        self.run(self.controller.lock(), |controller| controller.read(lba, buffer))
    }

    fn writable(&self) -> bool {
        true
    }

    fn write(&self, lba: u64, data: &[u8]) -> Result<(), &'static str> {
        self.whole_sectors(data)?;
        self.run(self.controller.lock(), |controller| controller.write(lba, data))
    }

    fn write_stopped(&self, lba: u64, data: &[u8]) -> Result<(), &'static str> {
        self.whole_sectors(data)?;
        self.run(self.stopped()?, |controller| controller.write(lba, data))
    }

    fn flush_stopped(&self) -> Result<(), &'static str> {
        self.run(self.stopped()?, |controller| controller.flush())
    }

    fn flush(&self) -> Result<(), &'static str> {
        self.run(self.controller.lock(), |controller| controller.flush())
    }
}
