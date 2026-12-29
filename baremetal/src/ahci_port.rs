//! One port of an AHCI controller with a SATA disk driven: one command
//! slot, one buffer, polled.
//!
//! The rule that keeps a command that timed out from doing harm (#2872):
//! when a request returns, the port has no command and the disk works on
//! none, or the port is given up and its memory never touched again. An
//! ATA command carries no identifier: a disk that finishes an old command
//! after the port took a new one ends the new one, and moves its data
//! through the new one's buffer. So after a command that did not complete
//! (AHCI 1.3.1, 6.2.2.1 and 10.4.2):
//!
//! 1. The port is stopped (PxCMD.ST cleared) and waited for (PxCMD.CR):
//!    it then takes and gives no data; PxCI is empty.
//! 2. The disk is reset over the link (COMRESET: PxSCTL.DET) and forgets
//!    the command. It is waited for until it says it is ready.
//! 3. The errors are cleared and the port is started.
//! 4. If any of it does not come, the port is given up for good. (The
//!    whole controller is not reset: other disks are on it.)
//!
//! After an error the disk itself reports the port is stopped and started
//! too, as it must be before it takes another command; the disk is reset
//! only if it still says it is busy.
//!
//! Pure: tested against a pretend port (tests/baremetal_disk.rs).

use crate::disk_device::{wait_for, Device, Region, FLUSH_US, GIVEN_UP, NO_ANSWER, REFUSED, TRANSFER_US};

/// Most bytes one command moves (one entry in its table).
pub const MAX_TRANSFER: usize = 64 * 1024;

/// How long the port may take to stop.
const STOP_US: u64 = 500_000;
/// How long the disk may be busy before it takes a command.
const BUSY_US: u64 = 2_000_000;
/// How long the reset is held on the link (a millisecond at least).
const RESET_US: u64 = 2_000;
/// How long the link may take to come back, and the disk to be ready (one
/// that spins up).
const LINK_US: u64 = 1_000_000;
const READY_US: u64 = 20_000_000;

// The port's registers.
const LIST: u64 = 0x00;
const RECEIVED: u64 = 0x08;
const INTERRUPTS: u64 = 0x10;
const COMMAND: u64 = 0x18;
const TASK_FILE: u64 = 0x20;
const SIGNATURE: u64 = 0x24;
const LINK: u64 = 0x28;
const LINK_CONTROL: u64 = 0x2C;
const ERRORS: u64 = 0x30;
const ISSUED: u64 = 0x38;
// PxCMD.
const START: u32 = 1 << 0;
const RECEIVE: u32 = 1 << 4;
const RECEIVING: u32 = 1 << 14;
const RUNNING: u32 = 1 << 15;
// PxIS: the errors that stop the port, and which of them is the disk's
// own answer.
const TASK_FILE_ERROR: u32 = 1 << 30;
const FATAL: u32 = 0x7800_0000;
// PxTFD.
const BUSY: u32 = 0x88;
const FAILED: u32 = 0x21;
/// PxSSTS.DET: a disk is there and the link is up.
const UP: u32 = 3;
/// PxSIG of a disk (not a CD drive).
pub const DISK: u32 = 0x0000_0101;

// ATA commands.
const READ_DMA_EXT: u8 = 0x25;
const WRITE_DMA_EXT: u8 = 0x35;
const FLUSH_CACHE_EXT: u8 = 0xEA;
const IDENTIFY_DEVICE: u8 = 0xEC;

/// The memory a port is given: the command list (1024 bytes), the
/// received FISes (256), slot 0's command table (256), the buffer
/// (`MAX_TRANSFER`).
pub struct Memory {
    pub list: Region,
    pub received: Region,
    pub table: Region,
    pub buffer: Region,
}

/// An ATA command, and the bytes it moves (to the disk with `write`).
#[derive(Clone, Copy)]
struct Command {
    ata: u8,
    lba: u64,
    count: u16,
    bytes: usize,
    write: bool,
    limit_us: u64,
}

/// How a command ended. (Either way the port and the disk are done with
/// it, unless the port was given up.)
enum Ended {
    Done,
    /// The disk reported an error.
    Refused,
    /// It did not complete, or the link failed: a reset ended it, done in
    /// part or not at all.
    Dropped,
}

pub struct Port<D: Device> {
    device: D,
    memory: Memory,
    sector_size: usize,
    /// It did not come back from a reset: its memory may still be its,
    /// and is never touched again.
    given_up: bool,
    /// Commands that did not complete, and resets of the disk.
    pub timeouts: u32,
    pub resets: u32,
}

impl<D: Device> Port<D> {
    /// Take the port from the firmware, give it its memory and start it.
    pub fn start(device: D, memory: Memory) -> Result<Self, &'static str> {
        let mut port = Self { device, memory, sector_size: 512, given_up: false, timeouts: 0, resets: 0 };
        // Neither its commands nor what it receives may go on while the
        // addresses change.
        if !port.stop() || !port.clear(RECEIVE, RECEIVING) {
            return Err("the port did not stop");
        }
        for (register, region) in [(LIST, port.memory.list), (RECEIVED, port.memory.received)] {
            port.device.write32(register, region.address as u32);
            port.device.write32(register + 4, (region.address >> 32) as u32);
        }
        port.device.write_barrier();
        port.device.write32(COMMAND, port.device.read32(COMMAND) | RECEIVE);
        if !port.restart(false) {
            return Err("the port did not start");
        }
        Ok(port)
    }

    pub fn given_up(&self) -> bool {
        self.given_up
    }

    // ── Starting and stopping ──

    /// Clear `wanted` in PxCMD and wait for the port to follow (`state`
    /// clear): whether it did.
    fn clear(&self, wanted: u32, state: u32) -> bool {
        self.device.write32(COMMAND, self.device.read32(COMMAND) & !wanted);
        wait_for(&self.device, STOP_US, || self.device.read32(COMMAND) & state == 0)
    }

    /// Stop taking commands: whether the port moves no data any more and
    /// has no command left.
    fn stop(&self) -> bool {
        self.clear(START, RUNNING) && self.device.read32(ISSUED) & 1 == 0
    }

    fn busy(&self) -> bool {
        self.device.read32(TASK_FILE) & BUSY != 0
    }

    /// Stop the port, reset the disk (`reset`, or if either still works on
    /// something), clear the errors and start the port: whether all of it
    /// worked.
    fn restart(&mut self, reset: bool) -> bool {
        let stopped = self.stop();
        let reset = reset || !stopped || self.busy();
        if reset {
            self.resets += 1;
            let control = self.device.read32(LINK_CONTROL) & !0xF;
            self.device.write32(LINK_CONTROL, control | 1);
            wait_for(&self.device, RESET_US, || false);
            self.device.write32(LINK_CONTROL, control);
            // (A port that did not stop may do so with the link down.)
            if !self.stop() || !wait_for(&self.device, LINK_US, || self.device.read32(LINK) & 0xF == UP) {
                return false;
            }
        }
        self.device.write32(ERRORS, u32::MAX);
        self.device.write32(INTERRUPTS, u32::MAX);
        if reset && !(wait_for(&self.device, READY_US, || !self.busy()) && self.device.read32(SIGNATURE) == DISK) {
            return false;
        }
        self.device.write32(COMMAND, self.device.read32(COMMAND) | START);
        true
    }

    /// The port after a command that failed or never ended: started anew,
    /// or given up.
    fn recover(&mut self, reset: bool) {
        self.given_up |= !self.restart(reset);
    }

    // ── Commands ──

    /// Put `command` into slot 0.
    fn prepare(&self, command: Command) {
        let Command { ata, lba, count, bytes, write, .. } = command;
        let Memory { list, table, buffer, .. } = &self.memory;
        // The header: FIS length 5 dwords, the direction, one entry (none
        // without data).
        list.set_word(0, 5 | (write as u32) << 6 | ((bytes != 0) as u32) << 16);
        list.set_word(1, 0);
        list.set_address(2, table.address);
        table.zero();
        table.copy_in(&[
            0x27, 0x80, ata, 0,
            lba as u8, (lba >> 8) as u8, (lba >> 16) as u8, 0x40,
            (lba >> 24) as u8, (lba >> 32) as u8, (lba >> 40) as u8, 0,
            count as u8, (count >> 8) as u8, 0, 0,
        ]);
        table.set_address(0x20, buffer.address);
        table.set_word(0x23, (bytes as u32).saturating_sub(1) & 0x3F_FFFF);
    }

    /// Run a command. When this returns neither the port nor the disk has
    /// it any more, or the port is given up.
    fn run(&mut self, command: Command) -> Ended {
        if !wait_for(&self.device, BUSY_US, || !self.busy()) {
            self.timeouts += 1;
            self.recover(true);
            return Ended::Dropped;
        }
        self.prepare(command);
        self.device.write32(INTERRUPTS, u32::MAX);
        self.device.write_barrier();
        self.device.write32(ISSUED, 1);
        let mut errors = 0;
        let ended = wait_for(&self.device, command.limit_us, || {
            let done = self.device.read32(ISSUED) & 1 == 0;
            errors = self.device.read32(INTERRUPTS) & FATAL;
            done || errors != 0
        });
        self.device.read_barrier();
        if ended && errors == 0 && self.device.read32(TASK_FILE) & FAILED == 0 {
            return Ended::Done;
        }
        // (All of the errors set: a controller that is gone.)
        if ended && (errors == 0 || errors == TASK_FILE_ERROR) {
            self.recover(false);
            return Ended::Refused;
        }
        self.timeouts += 1;
        self.recover(true);
        Ended::Dropped
    }

    /// Run a command, once more if the first was dropped.
    ///
    /// Every command used here may be repeated: the first is over by then
    /// and the port's lock was held, so nothing else was written
    /// meanwhile. A read reads the sectors again, a write writes the same
    /// bytes to the same sectors (the buffer was not changed), a flush
    /// flushes what is still in the cache. A command the disk failed is
    /// not repeated.
    fn request(&mut self, command: Command) -> Result<(), &'static str> {
        for _ in 0..2 {
            match self.run(command) {
                Ended::Done => return Ok(()),
                Ended::Refused => return Err(REFUSED),
                Ended::Dropped if self.given_up => return Err(GIVEN_UP),
                Ended::Dropped => {}
            }
        }
        Err(NO_ANSWER)
    }

    fn transfer(&mut self, ata: u8, lba: u64, count: usize, write: bool) -> Result<(), &'static str> {
        self.request(Command { ata, lba, count: count as u16, bytes: count * self.sector_size, write, limit_us: TRANSFER_US })
    }

    // ── What the disk does ──

    /// IDENTIFY DEVICE's 512 bytes.
    pub fn identify(&mut self) -> Result<[u8; 512], &'static str> {
        self.request(Command { ata: IDENTIFY_DEVICE, lba: 0, count: 0, bytes: 512, write: false, limit_us: TRANSFER_US })?;
        let mut data = [0u8; 512];
        self.memory.buffer.copy_out(&mut data);
        Ok(data)
    }

    /// The bytes of a sector (512 until told: 512 or 4096).
    pub fn set_sector_size(&mut self, size: usize) {
        self.sector_size = size;
    }

    /// Read `buffer.len()` bytes from sector `lba` (the last sector may be
    /// wanted in part).
    pub fn read(&mut self, lba: u64, buffer: &mut [u8]) -> Result<(), &'static str> {
        let size = self.sector_size;
        for (index, chunk) in buffer.chunks_mut(MAX_TRANSFER).enumerate() {
            if self.given_up {
                return Err(GIVEN_UP);
            }
            self.transfer(READ_DMA_EXT, lba + (index * MAX_TRANSFER / size) as u64, chunk.len().div_ceil(size), false)?;
            self.memory.buffer.copy_out(chunk);
        }
        Ok(())
    }

    /// Write `data` (whole sectors) from sector `lba`.
    pub fn write(&mut self, lba: u64, data: &[u8]) -> Result<(), &'static str> {
        let size = self.sector_size;
        for (index, chunk) in data.chunks(MAX_TRANSFER).enumerate() {
            // (Before the buffer is written to: it may still be read from.)
            if self.given_up {
                return Err(GIVEN_UP);
            }
            self.memory.buffer.copy_in(chunk);
            self.transfer(WRITE_DMA_EXT, lba + (index * MAX_TRANSFER / size) as u64, chunk.len() / size, true)?;
        }
        Ok(())
    }

    /// Have what was written reach the medium.
    pub fn flush(&mut self) -> Result<(), &'static str> {
        if self.given_up {
            return Err(GIVEN_UP);
        }
        self.request(Command { ata: FLUSH_CACHE_EXT, lba: 0, count: 0, bytes: 0, write: false, limit_us: FLUSH_US })
    }
}

#[cfg(test)]
#[path = "ahci_port_tests.rs"]
mod tests;
