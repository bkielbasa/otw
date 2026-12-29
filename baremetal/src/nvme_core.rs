//! An NVMe controller driven: one admin queue pair, one I/O queue pair,
//! one command at a time through one buffer, polled for completions.
//!
//! The rule that keeps a command that timed out from doing harm (#2872):
//! when a request returns, no command is outstanding, or the controller is
//! given up and its memory never touched again. A command that does not
//! complete in time is still the controller's, which may read or write the
//! buffer until its completion comes. So:
//!
//! 1. A completion is taken by its command identifier. One of another
//!    command is dropped. Identifiers count on, over resets too.
//! 2. After the limit the command is aborted (NVM Express Base
//!    Specification, Abort). It ends when its own completion comes, in
//!    whatever order with the abort's: aborted, or done after all, which
//!    is then the answer.
//! 3. If either does not come, the controller is reset (CC.EN cleared) and
//!    waited for: with CSTS.RDY clear it has no command and no access to
//!    memory any more. Its queues then start empty.
//! 4. If it does not stop or start again it is given up for good.
//!
//! Pure: tested against a pretend controller (tests/baremetal_disk.rs).

use alloc::string::String;
use alloc::vec;

use crate::disk_device::{wait_for, Device, Region, FLUSH_US, GIVEN_UP, NO_ANSWER, REFUSED, TRANSFER_US};

/// Entries in each queue.
pub const QUEUE: usize = 64;
/// Most bytes one command moves (a list of page addresses, PRP list,
/// covers it).
pub const MAX_TRANSFER: usize = 128 * 1024;

/// How long an abort, and what it aborts, may take to complete.
const ABORT_US: u64 = 2_000_000;
/// How long an admin command may take at the start.
const ADMIN_US: u64 = 10_000_000;
/// How often the controller's status is looked at while a command runs.
const STATUS_US: u64 = 1_000;

// Registers.
const CAP: u64 = 0x00;
const CC: u64 = 0x14;
const CSTS: u64 = 0x1C;
const AQA: u64 = 0x24;
const ASQ: u64 = 0x28;
const ACQ: u64 = 0x30;
const DOORBELLS: u64 = 0x1000;
const ENABLE: u32 = 1;
/// 64-byte commands, 16-byte completions.
const ENTRY_SIZES: u32 = 6 << 16 | 4 << 20;
const READY: u32 = 1;
const FATAL: u32 = 1 << 1;
/// What every register of a controller that is gone reads as.
const GONE: u32 = u32::MAX;

// Commands.
const FLUSH: u32 = 0x00;
const WRITE: u32 = 0x01;
const READ: u32 = 0x02;
const CREATE_SUBMISSION: u32 = 0x01;
const CREATE_COMPLETION: u32 = 0x05;
const IDENTIFY: u32 = 0x06;
const ABORT: u32 = 0x08;
/// The status of a command an Abort ended.
const ABORTED: u32 = 0x07;

struct Queue {
    id: u16,
    submission: Region,
    completion: Region,
    tail: usize,
    head: usize,
    phase: u32,
}

impl Queue {
    fn new(id: u16, [submission, completion]: [Region; 2]) -> Self {
        Self { id, submission, completion, tail: 0, head: 0, phase: 1 }
    }

    /// Empty, as a controller just reset takes it.
    fn restart(&mut self) {
        self.submission.zero();
        self.completion.zero();
        (self.tail, self.head, self.phase) = (0, 0, 1);
    }
}

/// The memory a controller is given: a submission and a completion queue
/// each (`QUEUE` entries of 64 and 16 bytes), the buffer (`MAX_TRANSFER`),
/// a page for the PRP list.
pub struct Memory {
    pub admin: [Region; 2],
    pub io: [Region; 2],
    pub buffer: Region,
    pub prp_list: Region,
}

/// What came on a completion queue.
struct Completion {
    id: u16,
    code: u32,
}

/// How a command on the I/O queue ended. (Either way the buffer is the
/// driver's again, unless the controller was given up.)
enum Ended {
    /// It completed, with this status code (0: done).
    Completed(u32),
    /// It was aborted, or a reset ended it: done in part, or not at all.
    Dropped,
}

/// What a controller and its first namespace say they are.
pub struct Identity {
    pub model: String,
    pub serial: String,
    pub sectors: u64,
    pub sector_size: usize,
}

pub struct Controller<D: Device> {
    device: D,
    /// Bytes between two doorbells.
    stride: u64,
    /// How long it may take to start or stop.
    ready_us: u64,
    admin: Queue,
    io: Queue,
    buffer: Region,
    prp_list: Region,
    next_id: u16,
    sector_size: usize,
    /// It did not come back from a reset: the queues and the buffer may
    /// still be its, and are never touched again.
    given_up: bool,
    /// Commands that did not complete in time, and resets made for them.
    pub timeouts: u32,
    pub resets: u32,
}

impl<D: Device> Controller<D> {
    /// Reset the controller, give it its queues and start it.
    pub fn start(device: D, memory: Memory) -> Result<Self, &'static str> {
        let capabilities = device.read32(CAP) as u64 | (device.read32(CAP + 4) as u64) << 32;
        let half_seconds = (capabilities >> 24) & 0xFF;
        let mut controller = Self {
            device,
            stride: 4 << ((capabilities >> 32) & 0xF),
            ready_us: ((half_seconds + 1) * 500_000).max(2_000_000),
            admin: Queue::new(0, memory.admin),
            io: Queue::new(1, memory.io),
            buffer: memory.buffer,
            prp_list: memory.prp_list,
            next_id: 0,
            sector_size: 512,
            given_up: false,
            timeouts: 0,
            resets: 0,
        };
        if !controller.disable() {
            return Err("the controller did not stop");
        }
        if !controller.enable() {
            return Err("the controller did not start");
        }
        if !controller.create_io_queues() {
            return Err("the controller did not take its queues");
        }
        Ok(controller)
    }

    pub fn given_up(&self) -> bool {
        self.given_up
    }

    // ── Starting and stopping ──

    /// Whether it has failed for good or is not there: no command of its
    /// completes any more.
    fn failed(&self) -> bool {
        let status = self.device.read32(CSTS);
        status == GONE || status & FATAL != 0
    }

    /// Stop the controller, and wait until it has: whether it did. Then it
    /// has dropped every command and touches no memory.
    fn disable(&mut self) -> bool {
        let settings = self.device.read32(CC);
        // (One still starting must not be stopped before it is ready.)
        if settings != GONE && settings & ENABLE != 0 && !self.failed() {
            wait_for(&self.device, self.ready_us, || self.device.read32(CSTS) & READY != 0);
        }
        self.device.write32(CC, settings & !ENABLE);
        wait_for(&self.device, self.ready_us, || self.device.read32(CSTS) & READY == 0)
    }

    /// Start the controller with its admin queues empty. (Only once it has
    /// stopped: the queues are written.)
    fn enable(&mut self) -> bool {
        self.admin.restart();
        self.io.restart();
        self.device.write32(AQA, (QUEUE as u32 - 1) << 16 | (QUEUE as u32 - 1));
        for (register, address) in [(ASQ, self.admin.submission.address), (ACQ, self.admin.completion.address)] {
            self.device.write32(register, address as u32);
            self.device.write32(register + 4, (address >> 32) as u32);
        }
        self.device.write_barrier();
        self.device.write32(CC, ENABLE | ENTRY_SIZES);
        wait_for(&self.device, self.ready_us, || self.device.read32(CSTS) & READY != 0) && !self.failed()
    }

    /// The I/O queues: completions first (contiguous, no interrupts).
    fn create_io_queues(&mut self) -> bool {
        let id = self.io.id as u32;
        [(CREATE_COMPLETION, self.io.completion.address, 1), (CREATE_SUBMISSION, self.io.submission.address, id << 16 | 1)].into_iter().all(|(opcode, address, flags)| {
            let mut command = [0u32; 16];
            command[0] = opcode;
            command[6] = address as u32;
            command[7] = (address >> 32) as u32;
            command[10] = (QUEUE as u32 - 1) << 16 | id;
            command[11] = flags;
            self.run_admin(command)
        })
    }

    /// Reset the controller and start it again: every command it had is
    /// gone. Given up if it does not come back.
    fn reset(&mut self) {
        self.resets += 1;
        if !(self.disable() && self.enable() && self.create_io_queues()) {
            self.given_up = true;
            // (Told to stop, not relied on.)
            self.device.write32(CC, 0);
        }
    }

    // ── Commands ──

    fn queue(&mut self, io: bool) -> &mut Queue {
        if io {
            &mut self.io
        } else {
            &mut self.admin
        }
    }

    /// Hand `command` to the controller: its identifier.
    fn submit(&mut self, io: bool, mut command: [u32; 16]) -> u16 {
        let id = self.next_id;
        // (0xFFFF names no command.)
        self.next_id = if id >= 0xFFFE { 0 } else { id + 1 };
        command[0] |= (id as u32) << 16;
        let queue = self.queue(io);
        for (index, word) in command.iter().enumerate() {
            queue.submission.set_word(queue.tail * 16 + index, *word);
        }
        queue.tail = (queue.tail + 1) % QUEUE;
        let (tail, number) = (queue.tail as u32, queue.id as u64);
        self.device.write_barrier();
        self.device.write32(DOORBELLS + 2 * number * self.stride, tail);
        id
    }

    /// The next completion, if one came.
    fn take(&mut self, io: bool) -> Option<Completion> {
        let queue = if io { &self.io } else { &self.admin };
        let at = queue.head * 4;
        let status = queue.completion.word(at + 3);
        if (status >> 16) & 1 != queue.phase {
            return None;
        }
        self.device.read_barrier();
        let queue = self.queue(io);
        queue.head = (queue.head + 1) % QUEUE;
        if queue.head == 0 {
            queue.phase ^= 1;
        }
        let (head, number) = (queue.head as u32, queue.id as u64);
        self.device.write32(DOORBELLS + (2 * number + 1) * self.stride, head);
        Some(Completion { id: status as u16, code: (status >> 17) & 0x7FFF })
    }

    /// Wait for the completion of command `id`: its status code. None when
    /// it did not come within `limit_us`, or cannot any more.
    fn wait(&mut self, io: bool, id: u16, limit_us: u64) -> Option<u32> {
        let start = self.device.now_us();
        let mut looked = start;
        loop {
            while let Some(completion) = self.take(io) {
                if completion.id == id {
                    return Some(completion.code);
                }
                // Another command's, given up long ago: not this one's.
            }
            let now = self.device.now_us();
            if now - start > limit_us {
                return None;
            }
            if now - looked > STATUS_US {
                looked = now;
                if self.failed() {
                    return None;
                }
            }
            self.device.pause();
        }
    }

    /// Run an admin command (at a start: one that fails ends it).
    fn run_admin(&mut self, command: [u32; 16]) -> bool {
        let id = self.submit(false, command);
        self.wait(false, id, ADMIN_US) == Some(0)
    }

    /// Run a command on the I/O queue. When this returns it is no longer
    /// outstanding, or the controller is given up.
    fn run(&mut self, command: [u32; 16], limit_us: u64) -> Ended {
        let id = self.submit(true, command);
        if let Some(code) = self.wait(true, id, limit_us) {
            return Ended::Completed(code);
        }
        self.timeouts += 1;
        let (code, settled) = self.abort(id);
        if !settled {
            self.reset();
        }
        match code {
            None | Some(ABORTED) => Ended::Dropped,
            Some(code) => Ended::Completed(code),
        }
    }

    /// Abort command `id` of the I/O queue: the status code it completed
    /// with, if it did, and whether both it and the abort completed (in
    /// any order): nothing is outstanding then.
    fn abort(&mut self, id: u16) -> (Option<u32>, bool) {
        if self.failed() {
            return (None, false);
        }
        let mut command = [0u32; 16];
        command[0] = ABORT;
        command[10] = (id as u32) << 16 | self.io.id as u32;
        let abort = self.submit(false, command);
        let (mut code, mut answered) = (None, false);
        let start = self.device.now_us();
        loop {
            while let Some(completion) = self.take(false) {
                answered |= completion.id == abort;
            }
            while let Some(completion) = self.take(true) {
                if completion.id == id {
                    code = Some(completion.code);
                }
            }
            if answered && code.is_some() {
                return (code, true);
            }
            if self.device.now_us() - start > ABORT_US {
                return (code, false);
            }
            self.device.pause();
        }
    }

    /// Run a read, a write or a flush, once more if the first was dropped.
    ///
    /// All three may be repeated: the first is over by then (aborted, or
    /// ended by a reset) and the controller's lock was held, so nothing
    /// else was written meanwhile. A read reads the sectors again, a write
    /// writes the same bytes to the same sectors (the buffer was not
    /// changed), a flush flushes what is still in the cache. A command the
    /// disk completed with an error is not repeated.
    fn request(&mut self, command: [u32; 16], limit_us: u64) -> Result<(), &'static str> {
        for _ in 0..2 {
            match self.run(command, limit_us) {
                Ended::Completed(0) => return Ok(()),
                Ended::Completed(_) => return Err(REFUSED),
                Ended::Dropped if self.given_up => return Err(GIVEN_UP),
                Ended::Dropped => {}
            }
        }
        Err(NO_ANSWER)
    }

    /// READ or WRITE `count` sectors at `lba` through the buffer.
    fn transfer(&mut self, opcode: u32, lba: u64, count: usize) -> Result<(), &'static str> {
        let address = self.buffer.address;
        let mut command = [0u32; 16];
        command[0] = opcode;
        command[1] = 1;
        command[6] = address as u32;
        command[7] = (address >> 32) as u32;
        // More than two pages: the second pointer is a list of the rest.
        let pages = (count * self.sector_size).div_ceil(4096);
        let second = match pages {
            0 | 1 => 0,
            2 => address + 4096,
            _ => {
                for page in 1..pages {
                    self.prp_list.set_address((page - 1) * 2, address + page as u64 * 4096);
                }
                self.prp_list.address
            }
        };
        command[8] = second as u32;
        command[9] = (second >> 32) as u32;
        command[10] = lba as u32;
        command[11] = (lba >> 32) as u32;
        command[12] = count as u32 - 1;
        self.request(command, TRANSFER_US)
    }

    // ── What the disk does ──

    /// Read `buffer.len()` bytes from sector `lba` (the last sector may be
    /// wanted in part).
    pub fn read(&mut self, lba: u64, buffer: &mut [u8]) -> Result<(), &'static str> {
        let size = self.sector_size;
        for (index, chunk) in buffer.chunks_mut(MAX_TRANSFER).enumerate() {
            if self.given_up {
                return Err(GIVEN_UP);
            }
            self.transfer(READ, lba + (index * MAX_TRANSFER / size) as u64, chunk.len().div_ceil(size))?;
            self.buffer.copy_out(chunk);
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
            self.buffer.copy_in(chunk);
            self.transfer(WRITE, lba + (index * MAX_TRANSFER / size) as u64, chunk.len() / size)?;
        }
        Ok(())
    }

    /// Have what was written reach the medium.
    pub fn flush(&mut self) -> Result<(), &'static str> {
        if self.given_up {
            return Err(GIVEN_UP);
        }
        let mut command = [0u32; 16];
        command[0] = FLUSH;
        command[1] = 1;
        self.request(command, FLUSH_US)
    }

    /// What the controller and namespace 1 are (its sectors' size is used
    /// from then on).
    pub fn identify(&mut self) -> Option<Identity> {
        let mut data = vec![0u8; 4096];
        let mut page = |controller: &mut Self, structure: u32, namespace: u32| {
            let mut command = [0u32; 16];
            command[0] = IDENTIFY;
            command[1] = namespace;
            command[6] = controller.buffer.address as u32;
            command[7] = (controller.buffer.address >> 32) as u32;
            command[10] = structure;
            let done = controller.run_admin(command);
            if done {
                controller.buffer.copy_out(&mut data);
            }
            done.then(|| data.clone())
        };
        let about = page(self, 1, 0)?;
        let namespace = page(self, 0, 1)?;
        let sectors = u64::from_le_bytes(namespace[0..8].try_into().ok()?);
        let format = (namespace[26] & 0xF) as usize;
        let shift = namespace[128 + format * 4 + 2];
        if !(9..=12).contains(&shift) {
            return None;
        }
        self.sector_size = 1 << shift;
        Some(Identity {
            model: String::from_utf8_lossy(&about[24..64]).trim().into(),
            serial: String::from_utf8_lossy(&about[4..24]).trim_matches(['\0', ' ']).into(),
            sectors,
            sector_size: self.sector_size,
        })
    }
}

#[cfg(test)]
#[path = "nvme_core_tests.rs"]
mod tests;
