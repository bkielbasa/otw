//! SATA disks behind an AHCI controller (most PCs of the last fifteen
//! years), one command slot per port, polled; read and written.

use alloc::format;
use alloc::string::String;
use alloc::sync::Arc;
use alloc::vec::Vec;
use core::ptr::{read_volatile, write_volatile};

use crate::disk::{Disk, DmaBuffer};
use crate::sync::SpinLock;
use crate::{apic, arch, ata_identify, pci};

const MAX_READ: usize = 64 * 1024;

struct Port {
    registers: u64,
    command_list: DmaBuffer,
    received: DmaBuffer,
    table: DmaBuffer,
    buffer: DmaBuffer,
}

unsafe impl Send for Port {}

pub struct SataDisk {
    port: SpinLock<Port>,
    /// 512, or 4096.
    sector_size: usize,
    sectors: u64,
    name: String,
    serial: String,
}

fn get(address: u64) -> u32 {
    unsafe { read_volatile(address as *const u32) }
}

fn set(address: u64, value: u32) {
    unsafe { write_volatile(address as *mut u32, value) }
}

impl Port {
    /// Run an ATA command moving `bytes` between the disk and the buffer
    /// (to the disk with `write`; none for 0).
    fn command(&mut self, ata: u8, lba: u64, count: u16, bytes: usize, write: bool) -> Result<(), &'static str> {
        let r = self.registers;
        // Command header 0: FIS length 5 dwords, the direction, one PRD
        // entry (none without data).
        let header = self.command_list.pointer as *mut u32;
        let prds = if bytes == 0 { 0 } else { 1 << 16 };
        unsafe {
            write_volatile(header, 5 | if write { 1 << 6 } else { 0 } | prds);
            write_volatile(header.add(1), 0);
            write_volatile(header.add(2), self.table.address() as u32);
            write_volatile(header.add(3), (self.table.address() >> 32) as u32);
            let table = self.table.pointer;
            core::ptr::write_bytes(table, 0, 256);
            let fis = [
                0x27u8, 0x80, ata, 0,
                lba as u8, (lba >> 8) as u8, (lba >> 16) as u8, 0x40,
                (lba >> 24) as u8, (lba >> 32) as u8, (lba >> 40) as u8, 0,
                count as u8, (count >> 8) as u8, 0, 0,
            ];
            core::ptr::copy_nonoverlapping(fis.as_ptr(), table, fis.len());
            let prd = table.add(0x80) as *mut u32;
            write_volatile(prd, self.buffer.address() as u32);
            write_volatile(prd.add(1), (self.buffer.address() >> 32) as u32);
            write_volatile(prd.add(3), (bytes as u32).saturating_sub(1) & 0x3F_FFFF);
        }
        set(r + 0x10, u32::MAX); // clear interrupt status
        let deadline = apic::now_us() + 2_000_000;
        while get(r + 0x20) & 0x88 != 0 {
            if apic::now_us() > deadline {
                return Err("the disk stayed busy");
            }
        }
        arch::dma_wmb();
        set(r + 0x38, 1); // issue slot 0
        let deadline = apic::now_us() + 5_000_000;
        loop {
            if get(r + 0x38) & 1 == 0 {
                break;
            }
            if get(r + 0x10) & (1 << 30) != 0 {
                return Err("the disk reported an error");
            }
            if apic::now_us() > deadline {
                return Err("the disk did not answer");
            }
            core::hint::spin_loop();
        }
        if get(r + 0x20) & 1 != 0 {
            return Err("the disk reported an error");
        }
        arch::dma_rmb();
        Ok(())
    }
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
    set(base + 0x04, get(base + 0x04) | 1 << 31); // AHCI mode
    let implemented = get(base + 0x0C);
    for index in 0..32u64 {
        if implemented & (1 << index) == 0 {
            continue;
        }
        let r = base + 0x100 + index * 0x80;
        // A device present and talking (DET 3), and a disk (not ATAPI).
        if get(r + 0x28) & 0xF != 3 || get(r + 0x24) != 0x0000_0101 {
            continue;
        }
        // Stop the port, give it our memory, start it again.
        set(r + 0x18, get(r + 0x18) & !0x11);
        let deadline = apic::now_us() + 500_000;
        while get(r + 0x18) & 0xC000 != 0 && apic::now_us() < deadline {}
        let mut port = Port {
            registers: r,
            command_list: DmaBuffer::new(1024),
            received: DmaBuffer::new(256),
            table: DmaBuffer::new(256),
            buffer: DmaBuffer::new(MAX_READ),
        };
        set(r, port.command_list.address() as u32);
        set(r + 0x04, (port.command_list.address() >> 32) as u32);
        set(r + 0x08, port.received.address() as u32);
        set(r + 0x0C, (port.received.address() >> 32) as u32);
        set(r + 0x30, u32::MAX); // clear errors
        arch::dma_wmb();
        set(r + 0x18, get(r + 0x18) | 0x10); // receive FISes
        set(r + 0x18, get(r + 0x18) | 0x01); // start
        // IDENTIFY DEVICE: the size (LBA48 sectors) and model.
        if port.command(0xEC, 0, 0, 512, false).is_err() {
            continue;
        }
        let id = port.buffer.slice();
        let word = |w: usize| u16::from_le_bytes([id[w * 2], id[w * 2 + 1]]) as u64;
        let sectors = word(100) | word(101) << 16 | word(102) << 32 | word(103) << 48;
        let (model, serial) = (ata_identify::text(id, ata_identify::MODEL), ata_identify::text(id, ata_identify::SERIAL));
        let sector_size = ata_identify::sector_size(id);
        if !matches!(sector_size, 512 | 4096) {
            crate::log!("OTW kernel: SATA {model}: sectors of {sector_size} bytes: not used");
            continue;
        }
        disks.push(Arc::new(SataDisk { port: SpinLock::new(port), sector_size, sectors, name: format!("SATA {model}"), serial }));
    }
    disks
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
        let mut port = self.port.lock();
        let mut done = 0;
        while done < buffer.len() {
            let n = (buffer.len() - done).min(MAX_READ);
            let count = n.div_ceil(self.sector_size);
            port.command(0x25, lba + (done / self.sector_size) as u64, count as u16, count * self.sector_size, false)?; // READ DMA EXT
            buffer[done..done + n].copy_from_slice(&port.buffer.slice()[..n]);
            done += n;
        }
        Ok(())
    }

    fn writable(&self) -> bool {
        true
    }

    fn write(&self, lba: u64, data: &[u8]) -> Result<(), &'static str> {
        if data.len() % self.sector_size != 0 {
            return Err("a write of part of a sector");
        }
        write_on(&mut self.port.lock(), self.sector_size, lba, data)
    }

    fn flush(&self) -> Result<(), &'static str> {
        self.port.lock().command(0xEA, 0, 0, 0, false) // FLUSH CACHE EXT
    }

    fn write_stopped(&self, lba: u64, data: &[u8]) -> Result<(), &'static str> {
        if data.len() % self.sector_size != 0 {
            return Err("a write of part of a sector");
        }
        let mut port = self.port.lock_within(crate::disk::STOP_SPINS).ok_or("the disk is in use")?;
        write_on(&mut port, self.sector_size, lba, data)
    }

    fn flush_stopped(&self) -> Result<(), &'static str> {
        self.port.lock_within(crate::disk::STOP_SPINS).ok_or("the disk is in use")?.command(0xEA, 0, 0, 0, false)
    }
}

/// Write whole sectors from `lba`, the port's lock held.
fn write_on(port: &mut Port, sector_size: usize, lba: u64, data: &[u8]) -> Result<(), &'static str> {
    let mut done = 0;
    while done < data.len() {
        let n = (data.len() - done).min(MAX_READ);
        unsafe { core::ptr::copy_nonoverlapping(data[done..].as_ptr(), port.buffer.pointer, n) };
        port.command(0x35, lba + (done / sector_size) as u64, (n / sector_size) as u16, n, true)?; // WRITE DMA EXT
        done += n;
    }
    Ok(())
}
