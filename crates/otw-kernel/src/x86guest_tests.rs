//! Tests of the x86 interpreter's memory on the aarch64 kernel (#1337):
//! x86 code run by the interpreter on several host threads at once over
//! the same pages, through the same `Guest` the kernel uses.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use core::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};

use crate::x86emu::{reg, Access, Cpu, Exit, Fault, Memory, Mode};
use crate::x86guest::{abandon_reader, Guest, Pages, Readers, PAGE};

const CODE: u64 = 0x1000;
const DATA: u64 = 0x10000;

#[repr(C, align(4096))]
struct Frame([u8; PAGE as usize]);

/// A process's pages: code at 0x1000, data at 0x10000 and 0x11000
/// (writable), a read-only page at 0x12000; frames to remap them to.
struct TestPages {
    /// (page, the kernel's address of its frame, writable)
    slots: Vec<(u64, AtomicUsize, bool)>,
    frames: Vec<Box<Frame>>,
    generation: AtomicU64,
    split: AtomicBool,
    readers: Readers,
    /// A page another CPU maps to spare frame 0 (moving the generation)
    /// just after the next look at it has found its old frame.
    moved_after_lookup: AtomicU64,
}

impl TestPages {
    fn new() -> TestPages {
        let layout = [(CODE, false), (DATA, true), (DATA + PAGE, true), (DATA + 2 * PAGE, false)];
        let frames: Vec<Box<Frame>> = (0..layout.len() + 2).map(|_| Box::new(Frame([0; PAGE as usize]))).collect();
        let slots = layout.iter().zip(&frames).map(|(&(page, writable), frame)| (page, AtomicUsize::new(frame.0.as_ptr() as usize), writable)).collect();
        TestPages { slots, frames, generation: AtomicU64::new(0), split: AtomicBool::new(false), readers: Readers::new(), moved_after_lookup: AtomicU64::new(u64::MAX) }
    }

    /// Moves the generation as the kernel does when a frame leaves the
    /// map: the new one.
    fn bump(&self) -> u64 {
        self.generation.fetch_add(1, Ordering::SeqCst) + 1
    }

    fn host(&self, address: u64) -> *mut u8 {
        let slot = self.slots.iter().find(|s| s.0 == address & !(PAGE - 1)).expect("mapped");
        (slot.1.load(Ordering::Acquire) + (address & (PAGE - 1)) as usize) as *mut u8
    }

    /// Bytes put there as another CPU would (each page on its own).
    fn poke(&self, address: u64, data: &[u8]) {
        for (i, b) in data.iter().enumerate() {
            // SAFETY: a frame of `frames`.
            unsafe { *self.host(address + i as u64) = *b };
        }
    }

    fn peek<const N: usize>(&self, address: u64) -> [u8; N] {
        // SAFETY: as above.
        core::array::from_fn(|i| unsafe { *self.host(address + i as u64) })
    }

    fn u32_at(&self, address: u64) -> u32 {
        u32::from_le_bytes(self.peek(address))
    }

    /// The page at `page` to spare frame `spare`, the generation moved
    /// or not.
    fn remap(&self, page: u64, spare: usize, moved: bool) {
        let frame = self.frames[self.slots.len() + spare].0.as_ptr() as usize;
        self.slots.iter().find(|s| s.0 == page).unwrap().1.store(frame, Ordering::Release);
        if moved {
            self.bump();
        }
    }

    fn spare(&self, spare: usize) -> *mut u8 {
        self.frames[self.slots.len() + spare].0.as_ptr() as *mut u8
    }
}

impl Pages for TestPages {
    fn user_page(&self, page: u64, write: bool, _execute: bool) -> Option<usize> {
        let slot = self.slots.iter().find(|s| s.0 == page)?;
        let found = (!write || slot.2).then(|| slot.1.load(Ordering::Acquire));
        if self.moved_after_lookup.compare_exchange(page, u64::MAX, Ordering::SeqCst, Ordering::SeqCst).is_ok() {
            self.remap(page, 0, true);
        }
        found
    }

    fn generation(&self) -> u64 {
        self.generation.load(Ordering::Acquire)
    }

    fn split_lock(&self) -> &AtomicBool {
        &self.split
    }

    fn readers(&self) -> &Readers {
        &self.readers
    }
}

/// Runs `code` on `threads` host threads at once, each from
/// `setup`'s registers, to its `hlt`; the exits (`Exit::Limit` for a
/// thread still running after half a minute: a lock never let go).
fn run_threads(pages: &TestPages, code: &[u8], long: bool, threads: usize, setup: impl Fn(&mut Cpu) + Sync) -> Vec<Exit> {
    pages.poke(CODE, code);
    let deadline = std::time::Instant::now() + core::time::Duration::from_secs(30);
    let setup = &setup;
    std::thread::scope(|scope| {
        let handles: Vec<_> = (0..threads)
            .map(|index| {
                scope.spawn(move || {
                    let mut cpu = Cpu::new();
                    if long {
                        cpu.mode = Mode::Long64;
                    }
                    cpu.rip = CODE;
                    setup(&mut cpu);
                    loop {
                        // A Guest per run, as the kernel makes.
                        match cpu.run(&mut Guest::new(pages, long, index), 10_000) {
                            Exit::Limit if std::time::Instant::now() < deadline => continue,
                            exit => return exit,
                        }
                    }
                })
            })
            .collect();
        handles.into_iter().map(|h| h.join().unwrap()).collect()
    })
}

const THREADS: usize = 4;
const TIMES: u32 = 100_000;

fn le(v: u32) -> [u8; 4] {
    v.to_le_bytes()
}

/// `lock inc` from several threads at once loses no increment, wherever
/// the operand is: aligned, within 8 aligned bytes, within 16 (both a
/// host atomic), across 16 bytes or two pages (the split lock).
#[test]
fn lock_inc_on_several_cpus_loses_no_increment_wherever_the_operand_is() {
    // mov ecx, TIMES; l: lock inc dword [ebx]; dec ecx; jnz l; hlt
    let mut code = vec![0xB9];
    code.extend(le(TIMES));
    code.extend([0xF0, 0xFF, 0x03, 0x49, 0x75, 0xFA, 0xF4]);
    for at in [DATA + 0x100, DATA + 0x102, DATA + 0x106, DATA + 0x10E, DATA + PAGE - 2] {
        let pages = TestPages::new();
        let exits = run_threads(&pages, &code, false, THREADS, |cpu| cpu.gpr[reg::EBX] = at);
        assert!(exits.iter().all(|e| *e == Exit::Halt), "{at:#x}: {exits:?}");
        assert_eq!(pages.u32_at(at), THREADS as u32 * TIMES, "at {at:#x}");
        assert!(!pages.split.load(Ordering::Relaxed), "the split lock is let go");
    }
}

/// The other locked forms programs build their locks and counters of:
/// a `lock cmpxchg` loop, `lock xadd`, a 64-bit counter of `lock
/// cmpxchg8b` (4 bytes off 8-byte alignment: within 16) and one of
/// `lock cmpxchg16b`.
#[test]
fn compare_exchange_loops_and_xadd_on_several_cpus_lose_no_update() {
    let pages = TestPages::new();
    // mov ecx, TIMES; l: mov eax, [ebx]; lea edx, [eax+1];
    // lock cmpxchg [ebx], edx; jnz l; dec ecx; jnz l; hlt
    let mut code = vec![0xB9];
    code.extend(le(TIMES));
    code.extend([0x8B, 0x03, 0x8D, 0x50, 0x01, 0xF0, 0x0F, 0xB1, 0x13, 0x75, 0xF5, 0x49, 0x75, 0xF2, 0xF4]);
    run_threads(&pages, &code, false, THREADS, |cpu| cpu.gpr[reg::EBX] = DATA + 0x200);
    assert_eq!(pages.u32_at(DATA + 0x200), THREADS as u32 * TIMES, "lock cmpxchg");

    // mov ecx, TIMES; l: mov edx, 1; lock xadd [ebx], edx; dec ecx; jnz l; hlt
    let mut code = vec![0xB9];
    code.extend(le(TIMES));
    code.extend([0xBA, 1, 0, 0, 0, 0xF0, 0x0F, 0xC1, 0x13, 0x49, 0x75, 0xF4, 0xF4]);
    run_threads(&pages, &code, false, THREADS, |cpu| cpu.gpr[reg::EBX] = DATA + 0x300);
    assert_eq!(pages.u32_at(DATA + 0x300), THREADS as u32 * TIMES, "lock xadd");

    // mov edi, TIMES; l: mov eax, [esi]; mov edx, [esi+4]; mov ebx, eax;
    // mov ecx, edx; add ebx, 1; adc ecx, 0; lock cmpxchg8b [esi]; jnz l;
    // dec edi; jnz l; hlt
    let mut code = vec![0xBF];
    code.extend(le(TIMES));
    code.extend([0x8B, 0x06, 0x8B, 0x56, 0x04, 0x89, 0xC3, 0x89, 0xD1, 0x83, 0xC3, 0x01, 0x83, 0xD1, 0x00]);
    code.extend([0xF0, 0x0F, 0xC7, 0x0E, 0x75, 0xEB, 0x4F, 0x75, 0xE8, 0xF4]);
    let start = 0xFFFF_F000u64;
    pages.poke(DATA + 0x404, &start.to_le_bytes());
    run_threads(&pages, &code, false, THREADS, |cpu| cpu.gpr[reg::ESI] = DATA + 0x404);
    assert_eq!(u64::from_le_bytes(pages.peek(DATA + 0x404)), start + THREADS as u64 * TIMES as u64, "lock cmpxchg8b");

    // mov edi, TIMES; l: mov rax, [rsi]; mov rdx, [rsi+8]; lea rbx, [rax+1];
    // mov rcx, rdx; lock cmpxchg16b [rsi]; jnz l; dec edi; jnz l; hlt
    let mut code = vec![0xBF];
    code.extend(le(TIMES));
    code.extend([0x48, 0x8B, 0x06, 0x48, 0x8B, 0x56, 0x08, 0x48, 0x8D, 0x58, 0x01, 0x48, 0x89, 0xD1]);
    code.extend([0xF0, 0x48, 0x0F, 0xC7, 0x0E, 0x75, 0xEB, 0xFF, 0xCF, 0x75, 0xE7, 0xF4]);
    pages.poke(DATA + 0x508, &[0x77; 8]);
    let exits = run_threads(&pages, &code, true, THREADS, |cpu| cpu.gpr[reg::ESI] = DATA + 0x500);
    assert!(exits.iter().all(|e| *e == Exit::Halt), "{exits:?}");
    assert_eq!(u64::from_le_bytes(pages.peek(DATA + 0x500)), THREADS as u64 * TIMES as u64, "lock cmpxchg16b");
    assert_eq!(pages.peek::<8>(DATA + 0x508), [0x77; 8], "the high half as it was");
}

/// A spin lock of `xchg`, let go with a plain store, guarding a plain
/// `inc`: the store that lets it go is never lost under another CPU's
/// `xchg` (which would leave it held for ever), and what the holder
/// did is seen by the next one.
#[test]
fn an_xchg_spin_lock_let_go_by_a_plain_store_guards_a_plain_increment() {
    let pages = TestPages::new();
    // mov ecx, TIMES; l: mov eax, 1; xchg [ebx], eax; test eax, eax;
    // jnz l; inc dword [esi]; mov dword [ebx], 0; dec ecx; jnz l; hlt
    let mut code = vec![0xB9];
    code.extend(le(TIMES));
    code.extend([0xB8, 1, 0, 0, 0, 0x87, 0x03, 0x85, 0xC0, 0x75, 0xF5, 0xFF, 0x06]);
    code.extend([0xC7, 0x03, 0, 0, 0, 0, 0x49, 0x75, 0xEA, 0xF4]);
    let exits = run_threads(&pages, &code, false, THREADS, |cpu| {
        cpu.gpr[reg::EBX] = DATA + 0x600;
        cpu.gpr[reg::ESI] = DATA + 0x640;
    });
    assert!(exits.iter().all(|e| *e == Exit::Halt), "the lock was never let go: {exits:?}");
    assert_eq!((pages.u32_at(DATA + 0x600), pages.u32_at(DATA + 0x640)), (0, THREADS as u32 * TIMES));
}

/// x86's order of plain stores and loads: a thread that stores data,
/// then a flag, and one that loads the flag, then the data, never sees
/// the flag before the data (stores are releases, loads acquires).
#[test]
fn plain_stores_are_seen_in_order_by_another_cpu_s_plain_loads() {
    let pages = TestPages::new();
    const LAST: u32 = 200_000;
    // xor eax, eax; l: inc eax; mov [esi], eax; mov [ebx], eax;
    // cmp eax, ecx; jne l; hlt
    let writer = [0x31, 0xC0, 0x40, 0x89, 0x06, 0x89, 0x03, 0x39, 0xC8, 0x75, 0xF7, 0xF4];
    // l: mov eax, [ebx]; mov edx, [esi]; cmp edx, eax; jb bad;
    // cmp eax, ecx; jne l; hlt; bad: int3
    let reader = [0x8B, 0x03, 0x8B, 0x16, 0x39, 0xC2, 0x72, 0x05, 0x39, 0xC8, 0x75, 0xF4, 0xF4, 0xCC];
    let mut code = writer.to_vec();
    code.resize(0x100, 0x90);
    code.extend(reader);
    pages.poke(CODE, &code);
    let started = AtomicUsize::new(0);
    let exits = run_threads(&pages, &code, false, 2, |cpu| {
        // The first thread writes, the second reads.
        if started.fetch_add(1, Ordering::Relaxed) == 1 {
            cpu.rip = CODE + 0x100;
        }
        cpu.gpr[reg::ECX] = LAST as u64;
        cpu.gpr[reg::EBX] = DATA + 0x700;
        // (The data in another cache line.)
        cpu.gpr[reg::ESI] = DATA + PAGE + 0x80;
    });
    assert_eq!(exits, [Exit::Halt, Exit::Halt], "the flag was seen before the data");
}

/// The page cache is dropped when the address space's generation moves:
/// a page another CPU mapped to a new frame is read and written there.
#[test]
fn the_page_cache_is_dropped_when_the_generation_moves() {
    let pages = TestPages::new();
    pages.poke(DATA + 8, &[1]);
    let mut guest = Guest::new(&pages, false, 0);
    let mut b = [0u8];
    guest.read(DATA + 8, &mut b).unwrap();
    assert_eq!(b, [1]);
    guest.write(DATA + 9, &[5]).unwrap();
    // SAFETY: a spare frame of `pages`.
    unsafe { *pages.spare(0).add(8) = 2 };
    pages.remap(DATA, 0, false);
    guest.read(DATA + 8, &mut b).unwrap();
    assert_eq!(b, [1], "the cache is used while the generation stays");
    pages.generation.fetch_add(1, Ordering::Release);
    guest.read(DATA + 8, &mut b).unwrap();
    assert_eq!(b, [2], "read from the new frame");
    guest.write(DATA + 9, &[6]).unwrap();
    // SAFETY: as above.
    assert_eq!(unsafe { *pages.spare(0).add(9) }, 6, "written to the new frame");
}

/// A locked step whose operand another CPU changed between the read and
/// the write writes nothing and says so; one that leaves the operand as
/// it read it writes nothing and took place.
#[test]
fn a_locked_step_another_cpu_came_between_writes_nothing_and_fails() {
    for at in [DATA + 0x100, DATA + 0x106] {
        let pages = TestPages::new();
        pages.poke(at, &le(5));
        let mut guest = Guest::new(&pages, false, 0);
        let mut b = [0u8; 4];
        guest.lock_begin();
        guest.read_for_write(at, &mut b).unwrap();
        assert_eq!(b, le(5));
        pages.poke(at, &le(9));
        guest.write(at, &le(6)).unwrap();
        assert!(!guest.lock_end(), "{at:#x}");
        assert_eq!(pages.u32_at(at), 9, "{at:#x}: the other CPU's value stays");

        guest.lock_begin();
        guest.read_for_write(at, &mut b).unwrap();
        guest.write(at, &le(10)).unwrap();
        assert!(guest.lock_end());
        assert_eq!(pages.u32_at(at), 10);

        guest.lock_begin();
        guest.read_for_write(at, &mut b).unwrap();
        pages.poke(at, &le(11));
        guest.write(at, &b).unwrap();
        assert!(guest.lock_end(), "the read was the step");
        assert_eq!(pages.u32_at(at), 11);
    }
}

/// An operand no aligned 16 bytes hold is read and written under the
/// process's split lock, let go at the end (and after a fault); a
/// locked access to a page that may not be written is a write fault.
#[test]
fn a_split_operand_takes_the_split_lock_and_a_read_only_one_is_a_write_fault() {
    let pages = TestPages::new();
    let mut guest = Guest::new(&pages, false, 0);
    let mut b = [0u8; 4];
    for at in [DATA + 0x10E, DATA + PAGE - 2] {
        guest.lock_begin();
        guest.read_for_write(at, &mut b).unwrap();
        assert!(pages.split.load(Ordering::Relaxed), "{at:#x}");
        guest.write(at, &le(0x0102_0304)).unwrap();
        assert!(guest.lock_end());
        assert!(!pages.split.load(Ordering::Relaxed));
        assert_eq!(pages.u32_at(at), 0x0102_0304);
    }
    let read_only = DATA + 2 * PAGE;
    for at in [read_only + 4, read_only - 2] {
        guest.lock_begin();
        let fault = guest.read_for_write(at, &mut b).unwrap_err();
        assert_eq!(fault.access, Access::Write, "{at:#x}");
        assert!(!pages.split.load(Ordering::Relaxed), "not taken before the pages are known writable");
        assert!(guest.lock_end());
    }
    // A plain read of it is fine.
    guest.read(read_only + 4, &mut b).unwrap();
}

/// A split locked instruction waits while another CPU holds the split
/// lock.
#[test]
fn a_split_locked_instruction_waits_for_the_split_lock() {
    let pages = TestPages::new();
    let at = DATA + PAGE - 2;
    pages.split.store(true, Ordering::Release);
    std::thread::scope(|scope| {
        // lock inc dword [ebx]; hlt
        let runner = scope.spawn(|| run_threads(&pages, &[0xF0, 0xFF, 0x03, 0xF4], false, 1, |cpu| cpu.gpr[reg::EBX] = at));
        std::thread::sleep(core::time::Duration::from_millis(100));
        assert_eq!(pages.u32_at(at), 0, "ran while the lock was held");
        pages.split.store(false, Ordering::Release);
        assert_eq!(runner.join().unwrap(), [Exit::Halt]);
    });
    assert_eq!(pages.u32_at(at), 1);
}

/// Whether every byte of the frame at `frame` is `value`.
fn frame_is(frame: usize, value: u8) -> bool {
    // SAFETY: a frame of a `TestPages` (read as another CPU would).
    (0..PAGE as usize).all(|i| unsafe { core::ptr::read_volatile((frame + i) as *const u8) } == value)
}

/// Another CPU takes the data page's frame out of the map, waits for the
/// runs and hands the frame on (poisoned) again and again, while four
/// threads store to the page (once across into the next) and load from
/// it: no run reads the poison, none writes a frame once it was handed
/// on (#1356). Without the wait both happen within a few hundred rounds.
#[test]
fn a_frame_taken_out_of_the_map_is_not_touched_once_the_runs_were_waited_for() {
    const POISON: u8 = 0xAA;
    // l: mov dword [ebx], 0x11111111; mov dword [ebx+0xFFE], 0x33333333;
    //    mov eax, [ebx+4]; cmp eax, 0xAAAAAAAA; je bad;
    //    mov dword [ebx+4], 0x22222222; jmp l; bad: hlt
    let code = [
        0xC7, 0x03, 0x11, 0x11, 0x11, 0x11, //
        0xC7, 0x83, 0xFE, 0x0F, 0x00, 0x00, 0x33, 0x33, 0x33, 0x33, //
        0x8B, 0x43, 0x04, //
        0x3D, 0xAA, 0xAA, 0xAA, 0xAA, //
        0x74, 0x09, //
        0xC7, 0x43, 0x04, 0x22, 0x22, 0x22, 0x22, //
        0xEB, 0xDD, //
        0xF4,
    ];
    let pages = TestPages::new();
    pages.poke(CODE, &code);
    let data = &pages.slots[1].1;
    let mut free: Vec<usize> = (0..2).map(|spare| pages.spare(spare) as usize).collect();
    for &frame in &free {
        // SAFETY: a spare frame no run has.
        unsafe { core::ptr::write_bytes(frame as *mut u8, POISON, PAGE as usize) };
    }
    let stop = AtomicBool::new(false);
    let (pages, stop) = (&pages, &stop);
    std::thread::scope(|scope| {
        let runs: Vec<_> = (0..THREADS)
            .map(|index| {
                scope.spawn(move || {
                    let mut cpu = Cpu::new();
                    cpu.rip = CODE;
                    cpu.gpr[reg::EBX] = DATA;
                    while !stop.load(Ordering::Relaxed) {
                        match cpu.run(&mut Guest::new(pages, false, index), 1_000) {
                            Exit::Limit => {}
                            // The poison read.
                            Exit::Halt => return true,
                            exit => panic!("{exit:?}"),
                        }
                    }
                    false
                })
            })
            .collect();
        let deadline = std::time::Instant::now() + core::time::Duration::from_secs(2);
        let (mut rounds, mut written_after_free) = (0, 0);
        while rounds < 20_000 && std::time::Instant::now() < deadline {
            let new = free.remove(0);
            written_after_free += usize::from(!frame_is(new, POISON));
            // SAFETY: a frame no run has yet.
            unsafe { core::ptr::write_bytes(new as *mut u8, 0, PAGE as usize) };
            let old = data.swap(new, Ordering::AcqRel);
            let generation = pages.bump();
            pages.readers.wait_past(generation);
            // Handed on: someone else's now.
            // SAFETY: a frame no run may touch any more.
            unsafe { core::ptr::write_bytes(old as *mut u8, POISON, PAGE as usize) };
            free.push(old);
            rounds += 1;
        }
        stop.store(true, Ordering::Relaxed);
        let poison_read = runs.into_iter().map(|run| run.join().unwrap()).filter(|&read| read).count();
        written_after_free += free.iter().filter(|&&frame| !frame_is(frame, POISON)).count();
        assert_eq!((poison_read, written_after_free), (0, 0), "runs that read a freed frame, frames written once freed, in {rounds} rounds");
        assert!(rounds >= 100, "{rounds} rounds");
        assert!(!pages.readers.any(), "every run let go of its slot");
    });
}

/// Waiting past a moved generation waits for a run until its next access
/// (which sees the move) or its end, not for a run that began after the
/// move; the slot of a run that never goes on can be let go.
#[test]
fn waiting_past_a_generation_waits_for_each_run_until_its_next_access_or_end() {
    let pages = TestPages::new();
    let mut b = [0u8; 4];
    // No run: at once.
    pages.readers.wait_past(pages.bump());

    let waits = |guest_step: &mut dyn FnMut()| {
        let generation = pages.bump();
        let done = AtomicBool::new(false);
        std::thread::scope(|scope| {
            let waiter = scope.spawn(|| {
                pages.readers.wait_past(generation);
                done.store(true, Ordering::SeqCst);
            });
            std::thread::sleep(core::time::Duration::from_millis(50));
            let waited = !done.load(Ordering::SeqCst);
            guest_step();
            waiter.join().unwrap();
            waited
        })
    };

    let mut guest = Guest::new(&pages, false, 0);
    guest.read(DATA, &mut b).unwrap();
    assert!(waits(&mut || guest.read(DATA, &mut b).unwrap()), "a run's next access ends the wait");
    assert!(waits(&mut || guest.fetch(CODE, &mut b).map(|_| ()).unwrap()), "an instruction fetch too");
    let mut guest = Some(guest);
    assert!(waits(&mut || drop(guest.take())), "the end of the run too");

    // A run that began after the move is not waited for.
    let generation = pages.bump();
    let guest = Guest::new(&pages, false, 0);
    pages.readers.wait_past(generation);

    // A run that never goes on, let go.
    let reader = guest.reader();
    core::mem::forget(guest);
    assert!(pages.readers.any());
    // SAFETY: the run above never touches the pages again.
    assert!(waits(&mut || unsafe { abandon_reader(reader) }));
    assert!(!pages.readers.any());
}

/// A locked step whose page left the map between its read and its write
/// (another access of it saw the generation move) writes nothing, to
/// neither frame, and runs again on the new frame.
#[test]
fn a_locked_step_whose_page_left_the_map_meanwhile_writes_nothing_and_runs_again() {
    let pages = TestPages::new();
    let at = DATA + 0x100;
    pages.poke(at, &le(5));
    let old = pages.host(at) as usize;
    let mut guest = Guest::new(&pages, false, 0);
    let mut b = [0u8; 4];
    guest.lock_begin();
    guest.read_for_write(at, &mut b).unwrap();
    assert_eq!(b, le(5));
    pages.remap(DATA, 0, true);
    // (The rest of the instruction fetched.)
    guest.fetch(CODE, &mut b).unwrap();
    guest.write(at, &le(6)).unwrap();
    assert!(!guest.lock_end(), "runs again");
    // SAFETY: the old frame, still a frame of `pages`.
    assert_eq!(unsafe { *(old as *const [u8; 4]) }, le(5), "the old frame untouched");
    assert_eq!(pages.u32_at(at), 0, "nor the new one written");

    guest.lock_begin();
    guest.read_for_write(at, &mut b).unwrap();
    guest.write(at, &le(1)).unwrap();
    assert!(guest.lock_end());
    assert_eq!(pages.u32_at(at), 1);
}

/// A store across two pages whose first page left the map just after it
/// was looked up (the second's lookup saw the generation move, and the
/// first page's frame may be freed then) lands in the first page's new
/// frame, not its old one.
#[test]
fn a_store_across_two_pages_never_lands_in_a_frame_let_go_while_looking_up_the_second() {
    let pages = TestPages::new();
    let old = pages.host(DATA) as usize;
    let mut guest = Guest::new(&pages, false, 0);
    pages.moved_after_lookup.store(DATA, Ordering::SeqCst);
    guest.write(DATA + PAGE - 2, &[1, 2, 3, 4]).unwrap();
    assert_eq!(pages.generation(), 1, "the page moved during the store");
    pages.readers.wait_past(1);
    assert!(frame_is(old, 0), "the old frame untouched");
    assert_eq!(pages.peek::<4>(DATA + PAGE - 2), [1, 2, 3, 4]);
    // SAFETY: a spare frame of `pages`.
    assert_eq!(unsafe { *pages.spare(0).add(PAGE as usize - 1) }, 2, "the new frame has it");
}

/// What GetThreadContext, a suspension and the crash dump take of an x86
/// or x64 thread on the aarch64 kernel (#1341): the interpreter's own
/// registers, no ARM64 ones; a 32-bit thread's 32 bits wide.
#[test]
fn a_thread_s_registers_are_the_interpreter_s_own_x86_or_x64_ones() {
    for long in [false, true] {
        let mut cpu = Cpu::new();
        if long {
            cpu.mode = Mode::Long64;
        }
        for (index, value) in cpu.gpr.iter_mut().enumerate() {
            *value = 0xAAAA_0000_0000_0000 | (index as u64 + 1) << 8;
        }
        cpu.rip = 0xAAAA_0000_0040_12F9;
        cpu.eflags = 0x246;
        cpu.ext.mxcsr = 0x1FA0;
        cpu.ext.xmm[3] = 0x1122_3344_5566_7788_99AA_BBCC_DDEE_FF00;
        let full = crate::x86guest::cpu_registers(&cpu);
        let mask = if long { u64::MAX } else { 0xFFFF_FFFF };
        assert_eq!(full.gpr[reg::ESP], (0xAAAA_0000_0000_0000 | 5 << 8) & mask, "long {long}");
        assert_eq!(full.gpr[reg::EAX], 0x100 | (0xAAAA_0000_0000_0000 & mask));
        assert_eq!((full.rip, full.eflags, full.mxcsr), (0xAAAA_0000_0040_12F9 & mask, 0x246, 0x1FA0));
        assert_eq!(full.xmm[3], 0x1122_3344_5566_7788_99AA_BBCC_DDEE_FF00u128.to_le_bytes());
        // Nothing of an ARM64 thread: a dump of it is an x86 or AMD64 CONTEXT.
        assert_eq!((full.arm64_x, full.arm64_sp, full.arm64_pc, full.cpsr), ([0; 31], 0, 0, 0));

        // Back (SetThreadContext, a resume): the flags it may change,
        // interrupts on; a 32-bit thread's upper halves zero.
        let mut again = Cpu::new();
        again.mode = cpu.mode;
        let mut given = full.clone();
        given.gpr[reg::EBX] = 0xFFFF_FFFF_1234_5678;
        given.eflags = 0xFFFF_FFFF;
        crate::x86guest::set_cpu_registers(&mut again, &given, true);
        assert_eq!(again.gpr[reg::EBX], 0xFFFF_FFFF_1234_5678 & mask);
        // (The arithmetic flags, TF, DF and ID, #1562.)
        assert_eq!((again.rip, again.eflags), (full.rip, 0x20_0DD5 | 0x202));
        assert_eq!((again.ext.mxcsr, again.ext.xmm[3]), (0x1FA0, cpu.ext.xmm[3]));
        let mut kept = Cpu::new();
        kept.rip = 0x40_1000;
        crate::x86guest::set_cpu_registers(&mut kept, &given, false);
        assert_eq!(kept.rip, 0x40_1000, "the instruction pointer only with_pc");
    }
}

/// An instruction's first fetch (#1340): 16 bytes of the page at once,
/// 15 of them counted, the page's own bytes; at a page's end only what is
/// left of it, the next page (unmapped here) not touched; a page the
/// program may not run, an execute fault.
#[test]
fn the_fetch_window_is_the_page_s_bytes_up_to_its_end() {
    let pages = TestPages::new();
    let bytes: Vec<u8> = (1..=32).collect();
    pages.poke(CODE + 0x10, &bytes);
    pages.poke(CODE + PAGE - 3, &[0xA1, 0xA2, 0xA3]);
    let mut guest = Guest::new(&pages, false, 0);
    let mut buf = [0u8; 16];
    assert_eq!(guest.fetch_window(CODE + 0x10, &mut buf), Ok(15));
    assert_eq!(buf[..15], bytes[..15]);
    let mut buf = [0xEEu8; 16];
    assert_eq!(guest.fetch_window(CODE + PAGE - 3, &mut buf), Ok(3));
    assert_eq!(buf[..3], [0xA1, 0xA2, 0xA3]);
    assert_eq!(guest.fetch_window(CODE + PAGE, &mut buf), Err(Fault { address: CODE + PAGE, access: Access::Execute }));
    // (The test's pages are all executable; one outside them is not.)
    assert_eq!(guest.fetch_window(0x50_0000, &mut buf), Err(Fault { address: 0x50_0000, access: Access::Execute }));
}

/// Code written while a thread runs it is run as written: by the program
/// between two runs, and by another CPU while the thread spins in it (its
/// `nop` becomes a `hlt`). Nothing of an instruction outlives its bytes.
#[test]
fn code_rewritten_between_runs_or_by_another_cpu_runs_as_written() {
    let pages = TestPages::new();
    // mov eax, 1; hlt
    pages.poke(CODE, &[0xB8, 1, 0, 0, 0, 0xF4]);
    let mut cpu = Cpu::new();
    cpu.rip = CODE;
    assert_eq!(cpu.run(&mut Guest::new(&pages, false, 0), 10), Exit::Halt);
    assert_eq!(cpu.gpr[reg::EAX], 1);
    pages.poke(CODE + 1, &[2]);
    cpu.rip = CODE;
    assert_eq!(cpu.run(&mut Guest::new(&pages, false, 0), 10), Exit::Halt);
    assert_eq!(cpu.gpr[reg::EAX], 2, "the new immediate");

    // l: nop; jmp l  (then hlt where the nop was)
    pages.poke(CODE, &[0x90, 0xEB, 0xFD]);
    let ran = AtomicU64::new(0);
    std::thread::scope(|scope| {
        let spinner = scope.spawn(|| {
            let mut cpu = Cpu::new();
            cpu.rip = CODE;
            let deadline = std::time::Instant::now() + core::time::Duration::from_secs(30);
            loop {
                match cpu.run(&mut Guest::new(&pages, false, 1), 1000) {
                    Exit::Limit if std::time::Instant::now() < deadline => ran.store(cpu.retired, Ordering::Relaxed),
                    exit => return (exit, cpu.rip),
                }
            }
        });
        while ran.load(Ordering::Relaxed) < 10_000 {
            std::thread::yield_now();
        }
        pages.poke(CODE, &[0xF4]);
        assert_eq!(spinner.join().unwrap(), (Exit::Halt, CODE));
    });
}
