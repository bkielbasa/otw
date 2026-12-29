//! A pretend AHCI port with a disk that knows nothing of commands'
//! owners: when it finishes one, its data goes through whatever is in
//! slot 0 then, and whatever is issued then is done.

use super::*;
use alloc::rc::Rc;
use alloc::vec;
use alloc::vec::Vec;
use core::cell::{Cell, RefCell};

const SECTOR: usize = 512;
const SECTORS: usize = 1024;
/// A look at a register or a pause takes this long.
const STEP_US: u64 = 500;
const NEVER: u64 = u64::MAX;

/// What the disk is doing.
#[derive(Clone, Copy)]
struct Work {
    ata: u8,
    lba: u64,
    count: usize,
    due: u64,
}

#[derive(Default)]
struct State {
    now: u64,
    command: u32,
    interrupts: u32,
    issued: u32,
    link_control: u32,
    task_file: u32,
    list: u64,
    work: Option<Work>,
    /// How long each of the coming commands takes (none left: no time).
    fates: Vec<u64>,
    /// What each of the coming commands ends with: PxIS's bits.
    errors: Vec<u32>,
    /// When the disk is ready after a reset.
    ready_at: Option<u64>,
    ready_after: u64,
    disk: Vec<u8>,
    /// The bytes of its sectors.
    sector: usize,
    ran: Vec<(u8, u64)>,
    resets: u32,
    starts: u32,
    /// The port goes on running, whatever is written.
    never_stops: bool,
    /// The link does not come back after a reset.
    unplugged: bool,
    writes: u32,
}

#[derive(Clone, Default)]
struct Pretend(Rc<RefCell<State>>, Rc<Cell<bool>>);

/// The driver's memory (its addresses are the host's here).
fn memory(address: u64, length: usize) -> &'static mut [u8] {
    // SAFETY: a region of the driver's, never freed, in one thread.
    unsafe { core::slice::from_raw_parts_mut(address as *mut u8, length) }
}

fn long(bytes: &[u8]) -> u64 {
    u64::from_le_bytes(bytes[..8].try_into().unwrap())
}

impl State {
    fn running(&self) -> bool {
        self.command & START != 0 || self.never_stops
    }

    fn issue(&mut self) {
        assert!(self.running(), "issued on a stopped port");
        assert!(self.work.is_none(), "issued while the disk works");
        self.issued |= 1;
        let fis = memory(long(&memory(self.list, 32)[8..]), 16);
        assert_eq!((fis[0], fis[1]), (0x27, 0x80));
        let lba = u64::from_le_bytes([fis[4], fis[5], fis[6], fis[8], fis[9], fis[10], 0, 0]);
        let takes = if self.fates.is_empty() { 0 } else { self.fates.remove(0) };
        self.work = Some(Work { ata: fis[2], lba, count: u16::from_le_bytes([fis[12], fis[13]]) as usize, due: self.now.saturating_add(takes) });
        self.task_file = 0x80;
    }

    /// The disk finishes its work: the data through slot 0's table.
    fn finish(&mut self, work: Work) {
        self.task_file = 0x50;
        if !self.running() || self.issued & 1 == 0 {
            return;
        }
        let error = if self.errors.is_empty() { 0 } else { self.errors.remove(0) };
        if error != 0 {
            self.interrupts |= error;
            self.task_file = if error == TASK_FILE_ERROR { 0x41 } else { 0x80 };
            return;
        }
        self.ran.push((work.ata, work.lba));
        let table = long(&memory(self.list, 32)[8..]);
        let entry = memory(table + 0x80, 16);
        let room = (u32::from_le_bytes(entry[12..16].try_into().unwrap()) & 0x3F_FFFF) as usize + 1;
        let at = work.lba as usize * self.sector;
        match work.ata {
            READ_DMA_EXT => {
                let n = (work.count * self.sector).min(room);
                memory(long(entry), n).copy_from_slice(&self.disk[at..at + n]);
            }
            WRITE_DMA_EXT => {
                let n = (work.count * self.sector).min(room);
                self.disk[at..at + n].copy_from_slice(memory(long(entry), n));
            }
            IDENTIFY_DEVICE => memory(long(entry), 512).fill(0x1D),
            FLUSH_CACHE_EXT => {}
            other => panic!("ATA command {other:#x}"),
        }
        self.issued &= !1;
    }

    fn step(&mut self) {
        self.now += STEP_US;
        if self.ready_at.is_some_and(|at| at <= self.now) {
            self.ready_at = None;
            self.task_file = 0x50;
        }
        if let Some(work) = self.work.filter(|work| work.due <= self.now) {
            self.work = None;
            self.finish(work);
        }
    }
}

impl Device for Pretend {
    fn read32(&self, offset: u64) -> u32 {
        let mut state = self.0.borrow_mut();
        state.step();
        match offset {
            COMMAND => {
                let receiving = if state.command & RECEIVE != 0 { RECEIVING } else { 0 };
                state.command | receiving | if state.running() { RUNNING } else { 0 }
            }
            INTERRUPTS => state.interrupts,
            ISSUED => state.issued,
            TASK_FILE => state.task_file,
            SIGNATURE => DISK,
            LINK => if state.unplugged || state.link_control & 0xF == 1 { 0 } else { 0x113 },
            LINK_CONTROL => state.link_control,
            other => panic!("register {other:#x} read"),
        }
    }

    fn write32(&self, offset: u64, value: u32) {
        let mut state = self.0.borrow_mut();
        if self.1.get() {
            state.writes += 1;
        }
        match offset {
            LIST => state.list = value as u64 | state.list & !0xFFFF_FFFF,
            0x04 => state.list = (value as u64) << 32 | state.list & 0xFFFF_FFFF,
            RECEIVED | 0x0C | ERRORS => {}
            INTERRUPTS => state.interrupts &= !value,
            COMMAND => {
                let was = state.running();
                state.command = value & !(RECEIVING | RUNNING);
                if was && !state.running() {
                    state.issued = 0;
                }
                if !was && state.running() {
                    assert_eq!(state.task_file & BUSY, 0, "started with the disk busy");
                    state.starts += 1;
                }
            }
            LINK_CONTROL => {
                let was = core::mem::replace(&mut state.link_control, value);
                if was & 0xF == 1 && value & 0xF == 0 {
                    // The disk forgets what it did.
                    state.resets += 1;
                    state.work = None;
                    state.task_file = 0x7F;
                    state.ready_at = Some(state.now.saturating_add(state.ready_after));
                }
            }
            ISSUED if value & 1 != 0 => state.issue(),
            other => panic!("register {other:#x} written"),
        }
    }

    fn now_us(&self) -> u64 {
        self.0.borrow().now
    }

    fn pause(&self) {
        self.0.borrow_mut().step();
    }

    fn write_barrier(&self) {}
    fn read_barrier(&self) {}
}

/// Page-aligned memory, never freed (as the kernel's).
fn region(size: usize) -> Region {
    let layout = core::alloc::Layout::from_size_align(size, 4096).unwrap();
    // SAFETY: the size is not zero.
    let pointer = unsafe { alloc::alloc::alloc_zeroed(layout) };
    Region { pointer, address: pointer as u64, size }
}

fn old(sector: usize) -> Vec<u8> {
    vec![(sector % 199) as u8; SECTOR]
}

fn started() -> (Pretend, Port<Pretend>) {
    let pretend = Pretend::default();
    {
        // As the firmware leaves it: running.
        let mut state = pretend.0.borrow_mut();
        state.disk = (0..SECTORS).flat_map(old).collect();
        state.sector = SECTOR;
        state.command = START | RECEIVE;
        state.task_file = 0x50;
    }
    let memory = Memory { list: region(4096), received: region(4096), table: region(4096), buffer: region(MAX_TRANSFER) };
    let mut port = Port::start(pretend.clone(), memory).ok().unwrap();
    assert_eq!(port.identify(), Ok([0x1D; 512]));
    pretend.0.borrow_mut().ran.clear();
    (pretend, port)
}

fn sector(pretend: &Pretend, sector: usize) -> Vec<u8> {
    pretend.0.borrow().disk[sector * SECTOR..(sector + 1) * SECTOR].to_vec()
}

fn read(port: &mut Port<Pretend>, sector: u64) -> Result<Vec<u8>, &'static str> {
    let mut data = vec![0xEE; SECTOR];
    port.read(sector, &mut data).map(|()| data)
}

fn much_later(pretend: &Pretend) {
    for _ in 0..200_000 {
        pretend.pause();
    }
}

#[test]
fn reads_and_writes_of_every_length_reach_their_sectors() {
    let (pretend, mut port) = started();
    for count in [1, 8, 128, 129, 300] {
        let data: Vec<u8> = (0..count * SECTOR).map(|i| (i / 7 + count) as u8).collect();
        port.write(100, &data).unwrap();
        assert_eq!(pretend.0.borrow().disk[100 * SECTOR..][..data.len()], data);
        let mut back = vec![0; data.len() - 100];
        port.read(100, &mut back).unwrap();
        assert_eq!(back, data[..data.len() - 100]);
    }
    port.flush().unwrap();
    assert_eq!((port.timeouts, port.resets), (0, 0));
}

#[test]
fn a_disk_of_4096_byte_sectors_is_counted_in_them() {
    let (pretend, mut port) = started();
    pretend.0.borrow_mut().sector = 4096;
    port.set_sector_size(4096);
    // More than one command's worth.
    let data: Vec<u8> = (0..MAX_TRANSFER + 3 * 4096).map(|i| (i / 11) as u8).collect();
    port.write(5, &data).unwrap();
    assert_eq!(pretend.0.borrow().disk[5 * 4096..][..data.len()], data);
    let mut back = vec![0; data.len() - 100];
    port.read(5, &mut back).unwrap();
    assert_eq!(back, data[..data.len() - 100]);
}

#[test]
fn a_write_that_would_finish_after_the_limit_takes_nothing_of_the_next_one() {
    let (pretend, mut port) = started();
    pretend.0.borrow_mut().fates = vec![TRANSFER_US + 3_000_000];
    assert_eq!(port.write(5, &[0xA5; SECTOR]), Ok(()), "repeated after the reset");
    // The next one is under way when the first would have finished.
    pretend.0.borrow_mut().fates = vec![6_000_000];
    assert_eq!(port.write(6, &[0x66; SECTOR]), Ok(()));
    much_later(&pretend);
    assert_eq!((sector(&pretend, 5), sector(&pretend, 6)), (vec![0xA5; SECTOR], vec![0x66; SECTOR]));
    assert_eq!(pretend.0.borrow().ran, [(WRITE_DMA_EXT, 5), (WRITE_DMA_EXT, 6)]);
    assert_eq!((port.timeouts, port.resets), (1, 1));
}

#[test]
fn a_late_read_is_not_the_next_ones_data() {
    let (pretend, mut port) = started();
    pretend.0.borrow_mut().fates = vec![TRANSFER_US + 1_000_000, 5_000_000, 0];
    assert_eq!(read(&mut port, 7), Ok(old(7)));
    assert_eq!(read(&mut port, 8), Ok(old(8)));
}

#[test]
fn two_that_never_finish_fail_the_request_and_the_disk_goes_on() {
    let (pretend, mut port) = started();
    pretend.0.borrow_mut().fates = vec![NEVER, NEVER];
    assert_eq!(port.write(5, &[0xA5; SECTOR]), Err(NO_ANSWER));
    assert_eq!(port.resets, 2);
    assert_eq!(sector(&pretend, 5), old(5));
    assert_eq!(port.write(6, &[0x66; SECTOR]), Ok(()));
    much_later(&pretend);
    assert_eq!((sector(&pretend, 5), sector(&pretend, 6)), (old(5), vec![0x66; SECTOR]));
}

#[test]
fn a_disk_slow_to_come_back_from_the_reset_is_waited_for() {
    let (pretend, mut port) = started();
    pretend.0.borrow_mut().fates = vec![NEVER];
    pretend.0.borrow_mut().ready_after = 12_000_000;
    assert_eq!(read(&mut port, 7), Ok(old(7)));
    assert_eq!(port.resets, 1);
}

/// Nothing more is asked of a port given up, at once.
fn left_alone(pretend: &Pretend, port: &mut Port<Pretend>) {
    assert!(port.given_up());
    pretend.1.set(true);
    let before = pretend.now_us();
    assert_eq!(port.write(6, &[0x66; SECTOR]), Err(GIVEN_UP));
    assert_eq!(read(port, 7), Err(GIVEN_UP));
    assert_eq!(port.flush(), Err(GIVEN_UP));
    assert_eq!((pretend.now_us(), pretend.0.borrow().writes), (before, 0));
}

#[test]
fn a_port_that_does_not_stop_is_given_up_and_its_memory_left_alone() {
    let (pretend, mut port) = started();
    pretend.0.borrow_mut().fates = vec![NEVER];
    pretend.0.borrow_mut().never_stops = true;
    assert_eq!(port.write(5, &[0xA5; SECTOR]), Err(GIVEN_UP));
    left_alone(&pretend, &mut port);
    // The buffer still holds the write it may yet read.
    let mut buffer = [0; SECTOR];
    port.memory.buffer.copy_out(&mut buffer);
    assert_eq!(buffer, [0xA5; SECTOR]);
}

#[test]
fn a_disk_that_does_not_come_back_from_the_reset_is_given_up() {
    for unplugged in [true, false] {
        let (pretend, mut port) = started();
        {
            let mut state = pretend.0.borrow_mut();
            state.fates = vec![NEVER];
            state.unplugged = unplugged;
            state.ready_after = NEVER;
        }
        assert_eq!(read(&mut port, 7), Err(GIVEN_UP));
        left_alone(&pretend, &mut port);
    }
}

#[test]
fn an_error_the_disk_reports_is_the_answer_and_the_port_starts_anew() {
    let (pretend, mut port) = started();
    let starts = pretend.0.borrow().starts;
    pretend.0.borrow_mut().errors = vec![TASK_FILE_ERROR];
    assert_eq!(port.write(5, &[1; SECTOR]), Err(REFUSED));
    // (Its slot was still issued: the port was stopped and started.)
    assert_eq!((pretend.0.borrow().starts, port.resets, port.timeouts), (starts + 1, 0, 0));
    assert_eq!(read(&mut port, 7), Ok(old(7)));
    assert_eq!(sector(&pretend, 5), old(5));
}

#[test]
fn an_error_of_the_link_resets_the_disk_and_repeats_the_command() {
    let (pretend, mut port) = started();
    pretend.0.borrow_mut().errors = vec![1 << 27];
    assert_eq!(port.write(5, &[0xA5; SECTOR]), Ok(()));
    assert_eq!(sector(&pretend, 5), [0xA5; SECTOR]);
    assert_eq!(port.resets, 1);
}

#[test]
fn a_flush_may_take_longer_than_a_write() {
    let (pretend, mut port) = started();
    pretend.0.borrow_mut().fates = vec![3 * TRANSFER_US];
    assert_eq!(port.flush(), Ok(()));
    assert_eq!(port.timeouts, 0);
}
