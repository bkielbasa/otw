//! Tests of the x86 interpreter's memory on the aarch64 kernel (#1337):
//! x86 code run by the interpreter on several host threads at once over
//! the same pages, through the same `Guest` the kernel uses.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use core::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};

use crate::x86emu::{reg, Access, Cpu, Exit, Memory, Mode};
use crate::x86guest::{Guest, Pages, PAGE};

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
}

impl TestPages {
    fn new() -> TestPages {
        let layout = [(CODE, false), (DATA, true), (DATA + PAGE, true), (DATA + 2 * PAGE, false)];
        let frames: Vec<Box<Frame>> = (0..layout.len() + 2).map(|_| Box::new(Frame([0; PAGE as usize]))).collect();
        let slots = layout.iter().zip(&frames).map(|(&(page, writable), frame)| (page, AtomicUsize::new(frame.0.as_ptr() as usize), writable)).collect();
        TestPages { slots, frames, generation: AtomicU64::new(0), split: AtomicBool::new(false) }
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
            self.generation.fetch_add(1, Ordering::Release);
        }
    }

    fn spare(&self, spare: usize) -> *mut u8 {
        self.frames[self.slots.len() + spare].0.as_ptr() as *mut u8
    }
}

impl Pages for TestPages {
    fn user_page(&self, page: u64, write: bool, _execute: bool) -> Option<usize> {
        let slot = self.slots.iter().find(|s| s.0 == page)?;
        (!write || slot.2).then(|| slot.1.load(Ordering::Acquire))
    }

    fn generation(&self) -> u64 {
        self.generation.load(Ordering::Acquire)
    }

    fn split_lock(&self) -> &AtomicBool {
        &self.split
    }
}

/// Runs `code` on `threads` host threads at once, each from
/// `setup`'s registers, to its `hlt`; the exits (`Exit::Limit` for a
/// thread still running after half a minute: a lock never let go).
fn run_threads(pages: &TestPages, code: &[u8], long: bool, threads: usize, setup: impl Fn(&mut Cpu) + Sync) -> Vec<Exit> {
    pages.poke(CODE, code);
    let deadline = std::time::Instant::now() + core::time::Duration::from_secs(30);
    std::thread::scope(|scope| {
        let handles: Vec<_> = (0..threads)
            .map(|_| {
                scope.spawn(|| {
                    let mut cpu = Cpu::new();
                    if long {
                        cpu.mode = Mode::Long64;
                    }
                    cpu.rip = CODE;
                    setup(&mut cpu);
                    loop {
                        // A Guest per run, as the kernel makes.
                        match cpu.run(&mut Guest::new(pages, long), 10_000) {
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
    let mut guest = Guest::new(&pages, false);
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
        let mut guest = Guest::new(&pages, false);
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
    let mut guest = Guest::new(&pages, false);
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
