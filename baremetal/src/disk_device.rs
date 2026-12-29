//! What the disk controllers' drivers (`nvme_core`, `ahci_port`) see of the
//! machine: the controller's registers, the time, and the memory shared
//! with it. The kernel gives them the real ones, the tests a pretend
//! controller, so that what becomes of a command that timed out (#2872) is
//! tested on the host (tests/baremetal_disk.rs).

use core::ptr::{read_volatile, write_volatile};

/// Why a disk that was given up refuses every request.
pub const GIVEN_UP: &str = "the disk did not come back from a reset: it is no longer used";
/// A request that was tried twice, with a reset or an abort in between.
pub const NO_ANSWER: &str = "the disk did not answer";
/// The disk did what it could with the command and failed it.
pub const REFUSED: &str = "the disk reported an error";

/// How long a read or a write may take: a disk out of a low power state,
/// or one spinning up, takes seconds.
pub const TRANSFER_US: u64 = 10_000_000;
/// How long a flush may take: a full write cache onto a slow medium.
pub const FLUSH_US: u64 = 60_000_000;

/// A controller's registers (by offset), and the time.
pub trait Device {
    fn read32(&self, offset: u64) -> u32;
    fn write32(&self, offset: u64, value: u32);
    fn now_us(&self) -> u64;
    /// A moment passes (between two looks at a register).
    fn pause(&self);
    /// What was written to shared memory is there before the register
    /// written next.
    fn write_barrier(&self);
    /// What the controller wrote is read after the word that said so.
    fn read_barrier(&self);
}

/// Look until `done`, for `limit_us` at most: whether it came.
pub fn wait_for(device: &impl Device, limit_us: u64, mut done: impl FnMut() -> bool) -> bool {
    let start = device.now_us();
    loop {
        if done() {
            return true;
        }
        if device.now_us() - start > limit_us {
            return false;
        }
        device.pause();
    }
}

/// Memory shared with a controller: whole pages, never given back (a
/// controller that does not stop may still write to them), each `size`
/// bytes from `pointer`, at `address` for the controller.
#[derive(Clone, Copy)]
pub struct Region {
    pub pointer: *mut u8,
    pub address: u64,
    pub size: usize,
}

impl Region {
    pub fn word(&self, index: usize) -> u32 {
        assert!(index * 4 + 4 <= self.size);
        // SAFETY: inside the region.
        unsafe { read_volatile((self.pointer as *const u32).add(index)) }
    }

    pub fn set_word(&self, index: usize, value: u32) {
        assert!(index * 4 + 4 <= self.size);
        // SAFETY: inside the region.
        unsafe { write_volatile((self.pointer as *mut u32).add(index), value) }
    }

    /// A 64-bit address in words `index` (the low half) and `index + 1`.
    pub fn set_address(&self, index: usize, address: u64) {
        self.set_word(index, address as u32);
        self.set_word(index + 1, (address >> 32) as u32);
    }

    pub fn zero(&self) {
        for index in 0..self.size / 4 {
            self.set_word(index, 0);
        }
    }

    pub fn copy_in(&self, data: &[u8]) {
        assert!(data.len() <= self.size);
        // SAFETY: inside the region, which nothing else refers to.
        unsafe { core::ptr::copy_nonoverlapping(data.as_ptr(), self.pointer, data.len()) };
    }

    pub fn copy_out(&self, into: &mut [u8]) {
        assert!(into.len() <= self.size);
        // SAFETY: inside the region, which nothing else refers to.
        unsafe { core::ptr::copy_nonoverlapping(self.pointer, into.as_mut_ptr(), into.len()) };
    }
}
