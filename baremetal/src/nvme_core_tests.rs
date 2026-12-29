//! A pretend NVMe controller that reads and writes the driver's memory
//! when a command of its really runs, however late that is: what it finds
//! there then is what lands on its disk.

use super::*;
use alloc::rc::Rc;
use alloc::vec::Vec;
use core::cell::{Cell, RefCell};

const SECTOR: usize = 512;
const SECTORS: usize = 1024;
/// A look at a register or a pause takes this long.
const STEP_US: u64 = 500;
const NEVER: u64 = u64::MAX;

/// What becomes of the next read, write or flush.
#[derive(Clone, Copy)]
struct Fate {
    /// When it runs, after it was submitted.
    after_us: u64,
    /// Whether an Abort takes it off (its completion says so).
    abortable: bool,
}

const AT_ONCE: Fate = Fate { after_us: 0, abortable: true };

#[derive(Clone)]
struct Command {
    id: u16,
    words: [u32; 16],
    due: u64,
    abortable: bool,
}

#[derive(Default)]
struct State {
    now: u64,
    settings: u32,
    fatal: bool,
    gone: bool,
    /// Admin (0) and I/O (1) queues: submission, completion, how many
    /// commands were taken, how many completions were given.
    queues: [(u64, u64, usize, usize); 2],
    waiting: Vec<Command>,
    /// Fates of the coming I/O commands (none left: at once).
    fates: Vec<Fate>,
    /// Answers of the admin queue due later: (when, id).
    answers: Vec<(u64, u16)>,
    /// How long after an Abort its completion comes, and after the one
    /// it aborts.
    abort_after: u64,
    disk: Vec<u8>,
    /// Commands run on the disk: (opcode, sector).
    ran: Vec<(u32, u64)>,
    aborts: Vec<u16>,
    submitted: Vec<u16>,
    resets: u32,
    never_stops: bool,
    never_starts: bool,
    /// Completions it still gives for commands from before a reset.
    ghosts: Vec<u16>,
    refuse: bool,
    addresses: [u32; 5],
    /// The registers it was written to after it was given up.
    writes: u32,
}

#[derive(Clone, Default)]
struct Pretend(Rc<RefCell<State>>, Rc<Cell<bool>>);

fn word(address: u64, index: usize) -> u32 {
    // SAFETY: the driver's memory (its addresses are the host's here).
    unsafe { ((address as *const u32).add(index)).read_volatile() }
}

impl State {
    /// Put a completion on queue `queue`.
    fn complete(&mut self, queue: usize, id: u16, code: u32) {
        let (_, at, _, given) = &mut self.queues[queue];
        let (slot, phase) = (*given % QUEUE, if *given / QUEUE % 2 == 0 { 1 } else { 0 });
        *given += 1;
        // SAFETY: the driver's completion queue.
        unsafe {
            let entry = (*at as *mut u32).add(slot * 4);
            entry.add(3).write_volatile(code << 17 | phase << 16 | id as u32);
        }
    }

    /// The pages a command's data is in.
    fn pages(command: &Command, bytes: usize) -> Vec<u64> {
        let long = |index: usize| command.words[index] as u64 | (command.words[index + 1] as u64) << 32;
        let (first, second) = (long(6), long(8));
        let pages = bytes.div_ceil(4096);
        let mut all = vec![first];
        match pages {
            0 | 1 => {}
            2 => all.push(second),
            _ => all.extend((0..pages - 1).map(|i| word(second, i * 2) as u64 | (word(second, i * 2 + 1) as u64) << 32)),
        }
        all
    }

    /// A read, a write or a flush really happens: now.
    fn run(&mut self, command: &Command) {
        let opcode = command.words[0] & 0xFF;
        let lba = command.words[10] as u64;
        self.ran.push((opcode, lba));
        if opcode == FLUSH {
            return;
        }
        let bytes = ((command.words[12] & 0xFFFF) as usize + 1) * SECTOR;
        for (index, page) in Self::pages(command, bytes).into_iter().enumerate() {
            let n = (bytes - index * 4096).min(4096);
            let at = lba as usize * SECTOR + index * 4096;
            // SAFETY: the driver's buffer.
            let memory = unsafe { core::slice::from_raw_parts_mut(page as *mut u8, n) };
            match opcode {
                WRITE => self.disk[at..at + n].copy_from_slice(memory),
                _ => memory.copy_from_slice(&self.disk[at..at + n]),
            }
        }
    }

    fn admin(&mut self, command: Command) {
        match command.words[0] & 0xFF {
            ABORT => {
                let id = (command.words[10] >> 16) as u16;
                assert_eq!(command.words[10] & 0xFFFF, 1, "of the I/O queue");
                self.aborts.push(id);
                if let Some(at) = self.waiting.iter().position(|c| c.id == id && c.abortable) {
                    self.waiting.remove(at);
                    self.complete(1, id, ABORTED);
                }
                if self.abort_after != NEVER {
                    self.answers.push((self.now + self.abort_after, command.id));
                }
            }
            IDENTIFY => {
                let mut page = vec![0u8; 4096];
                if command.words[10] == 1 {
                    page[4..64].fill(b' ');
                    page[4..10].copy_from_slice(b"SERIAL");
                    page[24..29].copy_from_slice(b"Model");
                } else {
                    page[..8].copy_from_slice(&(SECTORS as u64).to_le_bytes());
                    page[130] = 9;
                }
                let at = command.words[6] as u64 | (command.words[7] as u64) << 32;
                // SAFETY: the driver's buffer.
                unsafe { core::ptr::copy_nonoverlapping(page.as_ptr(), at as *mut u8, 4096) };
                self.complete(0, command.id, 0);
            }
            opcode => {
                let at = command.words[6] as u64 | (command.words[7] as u64) << 32;
                match opcode {
                    CREATE_COMPLETION => self.queues[1].1 = at,
                    CREATE_SUBMISSION => {
                        self.queues[1].0 = at;
                        // A broken controller: old commands complete now.
                        for id in core::mem::take(&mut self.ghosts) {
                            self.complete(1, id, 0);
                        }
                    }
                    other => panic!("admin command {other:#x}"),
                }
                self.complete(0, command.id, 0);
            }
        }
    }

    fn doorbell(&mut self, queue: usize, tail: usize) {
        while self.queues[queue].2 % QUEUE != tail {
            let (at, _, taken, _) = self.queues[queue];
            self.queues[queue].2 += 1;
            let mut words = [0u32; 16];
            for (index, value) in words.iter_mut().enumerate() {
                *value = word(at, taken % QUEUE * 16 + index);
            }
            let id = (words[0] >> 16) as u16;
            self.submitted.push(id);
            let mut command = Command { id, words, due: self.now, abortable: true };
            if queue == 0 {
                self.admin(command);
            } else {
                let fate = if self.fates.is_empty() { AT_ONCE } else { self.fates.remove(0) };
                command.due = self.now.saturating_add(fate.after_us);
                command.abortable = fate.abortable;
                self.waiting.push(command);
            }
        }
    }

    /// Time passes: what is due happens.
    fn step(&mut self) {
        self.now += STEP_US;
        if self.settings & ENABLE == 0 && !self.never_stops {
            return;
        }
        while let Some(at) = self.waiting.iter().position(|c| c.due <= self.now) {
            let command = self.waiting.remove(at);
            if self.refuse {
                self.complete(1, command.id, 0x281);
                continue;
            }
            self.run(&command);
            self.complete(1, command.id, 0);
        }
        while let Some(at) = self.answers.iter().position(|a| a.0 <= self.now) {
            let (_, id) = self.answers.remove(at);
            self.complete(0, id, 0);
        }
    }
}

impl Device for Pretend {
    fn read32(&self, offset: u64) -> u32 {
        let mut state = self.0.borrow_mut();
        state.step();
        if state.gone {
            return GONE;
        }
        match offset {
            CAP => 1 << 24,
            CC => state.settings,
            CSTS => {
                let enabled = state.settings & ENABLE != 0;
                let ready = if enabled { !state.never_starts } else { state.never_stops };
                ready as u32 | if state.fatal { FATAL } else { 0 }
            }
            _ => 0,
        }
    }

    fn write32(&self, offset: u64, value: u32) {
        let mut state = self.0.borrow_mut();
        if state.gone {
            return;
        }
        if self.1.get() {
            state.writes += 1;
        }
        match offset {
            CC => {
                let was = core::mem::replace(&mut state.settings, value);
                if was & ENABLE != 0 && value & ENABLE == 0 && !state.never_stops {
                    // Every command is dropped.
                    state.resets += 1;
                    state.fatal = false;
                    state.waiting.clear();
                    state.answers.clear();
                }
                if value & ENABLE != 0 {
                    let long = |low: usize| state.addresses[low] as u64 | (state.addresses[low + 1] as u64) << 32;
                    let admin = (long(1), long(3), 0, 0);
                    state.queues = [admin, (0, 0, 0, 0)];
                }
            }
            AQA => state.addresses[0] = value,
            ASQ => state.addresses[1] = value,
            0x2C => state.addresses[2] = value,
            ACQ => state.addresses[3] = value,
            0x34 => state.addresses[4] = value,
            0x1000 => state.doorbell(0, value as usize),
            0x1008 => state.doorbell(1, value as usize),
            0x1004 | 0x100C => {}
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

/// The disk's byte at the start: another for each sector.
fn old(sector: usize) -> Vec<u8> {
    vec![(sector % 199) as u8; SECTOR]
}

fn started() -> (Pretend, Controller<Pretend>) {
    let pretend = Pretend::default();
    pretend.0.borrow_mut().disk = (0..SECTORS).flat_map(old).collect();
    let queues = || [region(QUEUE * 64), region(QUEUE * 16)];
    let memory = Memory { admin: queues(), io: queues(), buffer: region(MAX_TRANSFER), prp_list: region(4096) };
    let mut controller = Controller::start(pretend.clone(), memory).ok().unwrap();
    let identity = controller.identify().unwrap();
    assert_eq!((identity.model.as_str(), identity.serial.as_str(), identity.sectors, identity.sector_size), ("Model", "SERIAL", SECTORS as u64, SECTOR));
    (pretend, controller)
}

fn sector(pretend: &Pretend, sector: usize) -> Vec<u8> {
    pretend.0.borrow().disk[sector * SECTOR..(sector + 1) * SECTOR].to_vec()
}

fn read(controller: &mut Controller<Pretend>, sector: u64) -> Result<Vec<u8>, &'static str> {
    let mut data = vec![0xEE; SECTOR];
    controller.read(sector, &mut data).map(|()| data)
}

/// Long after: whatever was still to happen has.
fn much_later(pretend: &Pretend) {
    for _ in 0..400_000 {
        pretend.pause();
    }
}

#[test]
fn reads_and_writes_of_every_length_reach_their_sectors() {
    let (pretend, mut controller) = started();
    // One page, two, a list, more than one command; queues gone round.
    for count in [1, 8, 9, 16, 17, 256, 300] {
        let data: Vec<u8> = (0..count * SECTOR).map(|i| (i / 7 + count) as u8).collect();
        controller.write(100, &data).unwrap();
        assert_eq!(pretend.0.borrow().disk[100 * SECTOR..][..data.len()], data);
        let mut back = vec![0; data.len() - 100];
        controller.read(100, &mut back).unwrap();
        assert_eq!(back, data[..data.len() - 100]);
    }
    for i in 0..200 {
        assert_eq!(read(&mut controller, i).unwrap().len(), SECTOR);
    }
    controller.flush().unwrap();
    assert_eq!((controller.timeouts, controller.resets), (0, 0));
}

#[test]
fn a_write_answered_after_the_limit_is_done_and_the_next_one_waits_for_it() {
    let (pretend, mut controller) = started();
    // It cannot be aborted any more, and completes a second after the limit.
    pretend.0.borrow_mut().fates = vec![Fate { after_us: TRANSFER_US + 1_000_000, abortable: false }];
    assert_eq!(controller.write(5, &[0xA5; SECTOR]), Ok(()));
    assert_eq!(controller.write(6, &[0x66; SECTOR]), Ok(()));
    much_later(&pretend);
    assert_eq!((sector(&pretend, 5), sector(&pretend, 6)), (vec![0xA5; SECTOR], vec![0x66; SECTOR]));
    assert_eq!(pretend.0.borrow().ran, [(WRITE, 5), (WRITE, 6)], "each once");
    assert_eq!((controller.timeouts, controller.resets), (1, 0));
}

#[test]
fn a_late_read_is_not_the_next_ones_data() {
    let (pretend, mut controller) = started();
    pretend.0.borrow_mut().fates = vec![Fate { after_us: TRANSFER_US + 1_000_000, abortable: false }];
    assert_eq!(read(&mut controller, 7), Ok(old(7)));
    assert_eq!(read(&mut controller, 8), Ok(old(8)));
    assert_eq!(read(&mut controller, 9), Ok(old(9)));
}

#[test]
fn an_aborted_command_is_repeated_once() {
    let (pretend, mut controller) = started();
    pretend.0.borrow_mut().fates = vec![Fate { after_us: NEVER, abortable: true }];
    assert_eq!(controller.write(5, &[0xA5; SECTOR]), Ok(()));
    assert_eq!(sector(&pretend, 5), [0xA5; SECTOR]);
    assert_eq!((pretend.0.borrow().aborts.len(), controller.resets), (1, 0));
    // Twice: the request fails, the disk goes on.
    pretend.0.borrow_mut().fates = vec![Fate { after_us: NEVER, abortable: true }; 2];
    assert_eq!(controller.write(6, &[0x66; SECTOR]), Err(NO_ANSWER));
    assert_eq!(sector(&pretend, 6), old(6));
    assert_eq!(read(&mut controller, 7), Ok(old(7)));
    assert_eq!((controller.given_up(), controller.resets), (false, 0));
}

#[test]
fn a_command_that_outlives_its_abort_is_ended_by_a_reset_before_the_buffer_is_used() {
    let (pretend, mut controller) = started();
    // It would run long after both limits: with whatever is in the buffer.
    let late = TRANSFER_US + ABORT_US + 5_000_000;
    pretend.0.borrow_mut().fates = vec![Fate { after_us: late, abortable: false }];
    assert_eq!(controller.write(5, &[0xA5; SECTOR]), Ok(()), "repeated after the reset");
    assert_eq!(controller.resets, 1);
    assert_eq!(controller.write(6, &[0x66; SECTOR]), Ok(()));
    much_later(&pretend);
    assert_eq!((sector(&pretend, 5), sector(&pretend, 6)), (vec![0xA5; SECTOR], vec![0x66; SECTOR]));
    assert_eq!(pretend.0.borrow().ran, [(WRITE, 5), (WRITE, 6)]);
}

#[test]
fn two_late_ones_in_any_order_are_nobody_elses() {
    // The command completes before the abort does, and after; neither is
    // taken for the read that follows.
    for (command, abort) in [(300_000, 900_000), (900_000, 300_000)] {
        let (pretend, mut controller) = started();
        {
            let mut state = pretend.0.borrow_mut();
            state.fates = vec![Fate { after_us: TRANSFER_US + command, abortable: false }];
            state.abort_after = abort;
        }
        assert_eq!(read(&mut controller, 20), Ok(old(20)));
        assert_eq!(read(&mut controller, 21), Ok(old(21)));
        assert_eq!(controller.resets, 0, "both came: nothing is left");
        let state = pretend.0.borrow();
        assert!(state.waiting.is_empty() && state.answers.is_empty());
    }
}

#[test]
fn an_abort_never_answered_ends_in_a_reset_though_the_command_completed() {
    let (pretend, mut controller) = started();
    {
        let mut state = pretend.0.borrow_mut();
        state.fates = vec![Fate { after_us: TRANSFER_US + 300_000, abortable: false }];
        state.abort_after = NEVER;
    }
    assert_eq!(read(&mut controller, 20), Ok(old(20)));
    assert_eq!(controller.resets, 1);
    assert_eq!(pretend.0.borrow().ran.len(), 1, "its data was there: not read again");
    pretend.0.borrow_mut().abort_after = 0;
    assert_eq!(read(&mut controller, 21), Ok(old(21)));
}

#[test]
fn completions_of_old_commands_after_a_reset_are_dropped() {
    let (pretend, mut controller) = started();
    let next = controller.next_id;
    {
        let mut state = pretend.0.borrow_mut();
        state.fates = vec![Fate { after_us: NEVER, abortable: false }, Fate { after_us: 2_000_000, abortable: true }];
        state.ghosts = vec![next, next.wrapping_sub(1)];
    }
    assert_eq!(read(&mut controller, 30), Ok(old(30)), "not the buffer as it was");
    assert_eq!(controller.resets, 1);
    // No identifier was used twice.
    let mut submitted = pretend.0.borrow().submitted.clone();
    let count = submitted.len();
    submitted.sort_unstable();
    submitted.dedup();
    assert_eq!(submitted.len(), count);
}

#[test]
fn a_controller_that_does_not_stop_is_given_up_and_its_memory_left_alone() {
    let (pretend, mut controller) = started();
    {
        let mut state = pretend.0.borrow_mut();
        state.fates = vec![Fate { after_us: 60_000_000, abortable: false }];
        state.never_stops = true;
    }
    assert_eq!(controller.write(5, &[0xA5; SECTOR]), Err(GIVEN_UP));
    assert!(controller.given_up());
    // From now on nothing is asked of it, at once.
    pretend.1.set(true);
    let before = pretend.now_us();
    assert_eq!(controller.write(6, &[0x66; SECTOR]), Err(GIVEN_UP));
    assert_eq!(read(&mut controller, 7), Err(GIVEN_UP));
    assert_eq!(controller.flush(), Err(GIVEN_UP));
    assert_eq!((pretend.now_us(), pretend.0.borrow().writes), (before, 0));
    // The old write comes at last: its own bytes at its own sector.
    much_later(&pretend);
    assert_eq!(pretend.0.borrow().ran, [(WRITE, 5)]);
    assert_eq!((sector(&pretend, 5), sector(&pretend, 6)), (vec![0xA5; SECTOR], old(6)));
}

#[test]
fn a_controller_that_does_not_start_again_or_is_gone_is_given_up() {
    let (pretend, mut controller) = started();
    pretend.0.borrow_mut().fates = vec![Fate { after_us: NEVER, abortable: false }];
    pretend.0.borrow_mut().never_starts = true;
    assert_eq!(read(&mut controller, 7), Err(GIVEN_UP));
    assert_eq!(read(&mut controller, 7), Err(GIVEN_UP));

    let (pretend, mut controller) = started();
    pretend.0.borrow_mut().gone = true;
    assert_eq!(read(&mut controller, 7), Err(GIVEN_UP));
    assert!(pretend.now_us() < TRANSFER_US, "seen before the limit");
}

#[test]
fn a_controller_that_failed_is_reset_without_waiting_for_the_limit() {
    let (pretend, mut controller) = started();
    pretend.0.borrow_mut().fates = vec![Fate { after_us: NEVER, abortable: true }];
    pretend.0.borrow_mut().fatal = true;
    assert_eq!(read(&mut controller, 7), Ok(old(7)));
    assert_eq!(controller.resets, 1);
    assert!(pretend.now_us() < TRANSFER_US);
    assert!(pretend.0.borrow().aborts.is_empty());
}

#[test]
fn an_error_the_disk_reports_is_the_answer_and_not_repeated() {
    let (pretend, mut controller) = started();
    pretend.0.borrow_mut().refuse = true;
    let before = pretend.0.borrow().submitted.len();
    assert_eq!(controller.write(5, &[1; SECTOR]), Err(REFUSED));
    assert_eq!(controller.flush(), Err(REFUSED));
    assert_eq!(pretend.0.borrow().submitted.len(), before + 2);
}

#[test]
fn a_flush_may_take_longer_than_a_write() {
    let (pretend, mut controller) = started();
    pretend.0.borrow_mut().fates = vec![Fate { after_us: 3 * TRANSFER_US, abortable: true }];
    assert_eq!(controller.flush(), Ok(()));
    assert_eq!(controller.timeouts, 0);
}
