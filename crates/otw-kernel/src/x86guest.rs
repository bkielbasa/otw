//! The memory an x86 or x64 thread's interpreter (`otw-x86emu`) sees on
//! the aarch64 kernel (#1323, #1338), with the process's other threads
//! running at once on other CPUs (#1337).
//!
//! The guest's pages are the kernel's maps of the frames the program's
//! page tables hold ([`Pages`]); every access is let only where code at
//! EL0 could go, anything else is the guest's page fault. Three things
//! make several CPUs run one process's x86 code as x86 CPUs would:
//!
//! * A locked instruction (`lock` and `xchg` with memory) is one atomic
//!   step. Its read with write intent loads the aligned 8 or 16 bytes
//!   around the operand with one host atomic, and its write is a compare
//!   and swap of them: if another CPU changed them meanwhile (a locked
//!   instruction, a plain store, OTW's own interlocked calls, ARM64 code)
//!   nothing is written and the interpreter runs the instruction again
//!   (`Memory::lock_end`). An operand no aligned 16 bytes hold (split
//!   across 16 bytes or two pages) is read and written under the
//!   process's split lock ([`Pages::split_lock`]): atomic against the
//!   other split ones, not against a plain store landing in between, as
//!   rare as x86's own split locks. A write that leaves the operand as it
//!   was (a failed `cmpxchg`) writes nothing: the load was the step.
//!   Either way the instruction is a full barrier, as on x86.
//! * Plain loads and stores keep x86's order (TSO): a load is an acquire
//!   (`ldar`), a store a release (`stlr`), so no two accesses pass each
//!   other but a store a later load, the reordering x86 makes too. An
//!   access that is not aligned to its size (or not 1, 2, 4 or 8 bytes) is
//!   copied with a barrier: after a load (`dmb ishld`), before a store
//!   (`dmb ish`). Aligned accesses of up to 8 bytes are single-copy
//!   atomic, as on x86. `mfence` is a full barrier.
//! * The last page of each kind of access is kept (no page-table walk
//!   per access), and dropped when the address space's generation moves
//!   ([`Pages::generation`]: another CPU unmapped a page, replaced its
//!   frame or took a right away), checked at every access.
//!
//! A frame is never freed while a run may still touch it (#1356). Each
//! run of the interpreter is a reader of its address space ([`Readers`]):
//! it holds a slot with the generation its page cache is of, and moves
//! the slot on only when it has dropped every kernel address it found
//! under the older generations. Whatever takes a frame out of the map
//! (an unmap, a copy-on-write copy) moves the generation and then waits
//! ([`Readers::wait_past`]) until no slot is below the new one before the
//! frame can go. A run sees a moved generation at its next access (an
//! instruction fetch at the latest) or ends, and the kernel never
//! switches away from a run, so the wait is a few instructions of each
//! other CPU running the process's x86 code.

use core::sync::atomic::{fence, AtomicBool, AtomicU16, AtomicU32, AtomicU64, AtomicU8, Ordering};

use crate::memory::FullRegisters;
use crate::x86emu::{Access, Cpu, Fault, Memory, Mode};

/// The guest's page size.
pub const PAGE: u64 = 0x1000;

/// A process's address space as the interpreter needs it.
pub trait Pages {
    /// The kernel's address of the page at `page` (page-aligned) when code
    /// at EL0 may access it: mapped and readable, writable (not shared
    /// copy-on-write) for a `write`, executable for an `execute`.
    fn user_page(&self, page: u64, write: bool, execute: bool) -> Option<usize>;

    /// Moves (with release ordering) whenever a page's map goes or
    /// changes: unmapped, its frame replaced (copy-on-write), a right
    /// taken away. A new map in an empty slot need not move it.
    fn generation(&self) -> u64;

    /// Held by a locked instruction whose operand no host atomic covers.
    fn split_lock(&self) -> &AtomicBool;

    /// The runs of the interpreter in this space: whatever takes a frame
    /// out of the map moves the generation (with `SeqCst`) and calls
    /// [`Readers::wait_past`] with the new one before the frame is freed
    /// or handed on.
    fn readers(&self) -> &Readers;
}

/// How many runs of one process's x86 code may be in its memory at once
/// (more wait for a slot): one per CPU running it.
pub const READERS: usize = 32;

/// A slot no run holds.
const IDLE: u64 = u64::MAX;
/// A slot taken by a run that has not read the generation yet: below any
/// generation [`Readers::wait_past`] waits past (a moved one, at least 1).
const ENTERING: u64 = 0;

/// A run's slot, on a cache line of its own.
#[repr(align(64))]
struct Slot(AtomicU64);

/// The runs of the interpreter in an address space, each with the
/// generation whose kernel addresses it may still use (#1356).
///
/// The invariant: a frame taken out of the map when the generation
/// moved to `g` is used by no run once every slot is idle or at `g` or
/// above. A run publishes a generation only after its page-table walks
/// see it (an acquire of the generation the unmapper moved after
/// clearing the entry) and only once it has let go of every kernel
/// address found before (a release store), so a slot at `g` holds no
/// address of a frame unmapped by `g`.
pub struct Readers {
    slots: [Slot; READERS],
}

impl Default for Readers {
    fn default() -> Self {
        Self::new()
    }
}

impl Readers {
    pub const fn new() -> Self {
        Readers { slots: [const { Slot(AtomicU64::new(IDLE)) }; READERS] }
    }

    /// A free slot, taken (looked for from `hint` on).
    fn enter(&self, hint: usize) -> usize {
        loop {
            for i in 0..READERS {
                let index = (hint + i) % READERS;
                let slot = &self.slots[index].0;
                if slot.load(Ordering::Relaxed) == IDLE
                    && slot.compare_exchange(IDLE, ENTERING, Ordering::SeqCst, Ordering::Relaxed).is_ok()
                {
                    return index;
                }
            }
            core::hint::spin_loop();
        }
    }

    /// Waits until no run may use a kernel address found before the
    /// generation became `generation` (as the caller moved it: at least
    /// 1, with `SeqCst`): every run then has seen it, or ended.
    ///
    /// Bounded by one access (or the end) of each run in this space: the
    /// caller must not be one of them.
    pub fn wait_past(&self, generation: u64) {
        debug_assert!(generation > ENTERING);
        // Either a run taking a slot is seen here, or its first look at
        // the generation sees the caller's move (the run's fence in
        // `Guest::new` pairs with this one).
        fence(Ordering::SeqCst);
        for slot in &self.slots {
            while slot.0.load(Ordering::SeqCst) < generation {
                core::hint::spin_loop();
            }
        }
    }

    /// Whether a run holds a slot (for tests and checks).
    pub fn any(&self) -> bool {
        self.slots.iter().any(|slot| slot.0.load(Ordering::SeqCst) != IDLE)
    }
}

/// The slot of a run that never goes on (its thread stopped for good in
/// the middle of it, its `Guest` never dropped) let go.
///
/// # Safety
/// `reader` is what [`Guest::reader`] gave for that run, its address
/// space still alive, and the run never touches the guest's memory again.
pub unsafe fn abandon_reader(reader: *const AtomicU64) {
    unsafe { &*reader }.store(IDLE, Ordering::Release);
}

/// The guest's memory for one run of the interpreter.
///
/// It is a reader of the space ([`Readers`]) from `new` until dropped:
/// a run must not be switched away from (or must end) while it lives.
pub struct Guest<'a, P: Pages + ?Sized> {
    pages: &'a P,
    /// Its slot in `pages.readers()`.
    reader: usize,
    /// An x64 program's (its addresses go past 4 GiB).
    long: bool,
    /// (page, the kernel's address of it) for reads, writes, fetches.
    cache: [(u64, usize); 3],
    /// The address space's generation the cache is of.
    generation: u64,
    /// The locked instruction being run.
    locked: Locked,
}

const NO_PAGE: u64 = u64::MAX;

#[derive(Default)]
struct Locked {
    active: bool,
    /// Its operand's aligned bytes, as loaded.
    window: Option<Window>,
    /// Holding the split lock.
    split: bool,
    /// Its compare and swap failed.
    failed: bool,
}

/// The aligned 8 or 16 bytes around a locked operand, as one atomic load
/// found them.
#[derive(Clone, Copy)]
struct Window {
    address: u64,
    len: usize,
    /// The kernel's address of the first of the aligned bytes.
    host: usize,
    /// The operand's offset in them.
    offset: usize,
    wide: bool,
    seen: [u8; 16],
}

/// Whether 16 aligned bytes can be compared and swapped at once here.
const WIDE: bool = cfg!(any(target_arch = "aarch64", target_arch = "x86_64"));

impl Window {
    /// # Safety
    /// `host..host + len` is in one page the kernel maps, writable.
    unsafe fn load(address: u64, host: usize, len: usize) -> Option<Window> {
        let mut seen = [0u8; 16];
        let base = host & !7;
        if host + len <= base + 8 {
            let value = unsafe { AtomicU64::from_ptr(base as *mut u64) }.load(Ordering::SeqCst);
            seen[..8].copy_from_slice(&value.to_le_bytes());
            return Some(Window { address, len, host: base, offset: host - base, wide: false, seen });
        }
        let base = host & !15;
        if WIDE && host + len <= base + 16 {
            seen = unsafe { cas128(base as *mut u8, 0, 0) }.1.to_le_bytes();
            return Some(Window { address, len, host: base, offset: host - base, wide: true, seen });
        }
        None
    }

    fn operand(&self) -> &[u8] {
        &self.seen[self.offset..self.offset + self.len]
    }

    /// `data` in place of the operand, if the bytes are still as loaded.
    ///
    /// # Safety
    /// As [`Window::load`]'s.
    unsafe fn store(&self, data: &[u8]) -> bool {
        if data == self.operand() {
            return true;
        }
        let mut new = self.seen;
        new[self.offset..self.offset + self.len].copy_from_slice(data);
        if self.wide {
            unsafe { cas128(self.host as *mut u8, u128::from_le_bytes(self.seen), u128::from_le_bytes(new)) }.0
        } else {
            let old = u64::from_le_bytes(self.seen[..8].try_into().unwrap());
            let new = u64::from_le_bytes(new[..8].try_into().unwrap());
            let atomic = unsafe { AtomicU64::from_ptr(self.host as *mut u64) };
            atomic.compare_exchange(old, new, Ordering::SeqCst, Ordering::SeqCst).is_ok()
        }
    }
}

/// 16 aligned bytes at `p` from `old` to `new` at once: whether they were
/// `old`, and what they were (a failed exchange's value may be torn on
/// ARM64; a successful one, or `old` = `new` = 0, is one atomic read).
///
/// # Safety
/// `p` is 16-byte aligned, mapped and writable.
#[cfg(target_arch = "aarch64")]
unsafe fn cas128(p: *mut u8, old: u128, new: u128) -> (bool, u128) {
    let (lo, hi): (u64, u64);
    // ARMv8.0's exclusive pair: the 16 bytes are read atomically only if
    // the store of the pair succeeds, so a plain read stores them back.
    unsafe {
        core::arch::asm!(
            "2:",
            "ldaxp {lo}, {hi}, [{p}]",
            "cmp {lo}, {olo}",
            "ccmp {hi}, {ohi}, #0, eq",
            "b.ne 3f",
            "stlxp {st:w}, {nlo}, {nhi}, [{p}]",
            "cbnz {st:w}, 2b",
            "b 4f",
            "3:",
            "clrex",
            "4:",
            p = in(reg) p,
            olo = in(reg) old as u64,
            ohi = in(reg) (old >> 64) as u64,
            nlo = in(reg) new as u64,
            nhi = in(reg) (new >> 64) as u64,
            lo = out(reg) lo,
            hi = out(reg) hi,
            st = out(reg) _,
            options(nostack),
        );
    }
    let found = (hi as u128) << 64 | lo as u128;
    (found == old, found)
}

/// # Safety
/// As the ARM64 one's.
#[cfg(target_arch = "x86_64")]
unsafe fn cas128(p: *mut u8, old: u128, new: u128) -> (bool, u128) {
    let (mut lo, mut hi) = (old as u64, (old >> 64) as u64);
    let ok: u8;
    // RBX is LLVM's: the new low half goes through it and back.
    unsafe {
        core::arch::asm!(
            "xchg {b}, rbx",
            "lock cmpxchg16b xmmword ptr [{p}]",
            "sete {ok}",
            "mov rbx, {b}",
            p = in(reg) p,
            b = inout(reg) new as u64 => _,
            ok = out(reg_byte) ok,
            in("rcx") (new >> 64) as u64,
            inout("rax") lo,
            inout("rdx") hi,
            options(nostack),
        );
    }
    (ok != 0, (hi as u128) << 64 | lo as u128)
}

/// Never called ([`WIDE`] is false).
#[cfg(not(any(target_arch = "aarch64", target_arch = "x86_64")))]
unsafe fn cas128(_p: *mut u8, _old: u128, _new: u128) -> (bool, u128) {
    unreachable!()
}

/// Bytes at `host` as an x86 load: an acquire.
///
/// # Safety
/// `host..host + buf.len()` is in a page the kernel maps.
unsafe fn load(host: usize, buf: &mut [u8]) {
    let p = host as *mut u8;
    unsafe {
        match buf.len() {
            1 => buf[0] = AtomicU8::from_ptr(p).load(Ordering::Acquire),
            2 if host & 1 == 0 => buf.copy_from_slice(&AtomicU16::from_ptr(p.cast()).load(Ordering::Acquire).to_le_bytes()),
            4 if host & 3 == 0 => buf.copy_from_slice(&AtomicU32::from_ptr(p.cast()).load(Ordering::Acquire).to_le_bytes()),
            8 if host & 7 == 0 => buf.copy_from_slice(&AtomicU64::from_ptr(p.cast()).load(Ordering::Acquire).to_le_bytes()),
            n => {
                core::ptr::copy_nonoverlapping(p, buf.as_mut_ptr(), n);
                fence(Ordering::Acquire);
            }
        }
    }
}

/// `data` at `host` as an x86 store: a release.
///
/// # Safety
/// `host..host + data.len()` is in a page the kernel maps, writable.
unsafe fn store(host: usize, data: &[u8]) {
    let p = host as *mut u8;
    unsafe {
        match data.len() {
            1 => AtomicU8::from_ptr(p).store(data[0], Ordering::Release),
            2 if host & 1 == 0 => AtomicU16::from_ptr(p.cast()).store(u16::from_le_bytes([data[0], data[1]]), Ordering::Release),
            4 if host & 3 == 0 => AtomicU32::from_ptr(p.cast()).store(u32::from_le_bytes(data.try_into().unwrap()), Ordering::Release),
            8 if host & 7 == 0 => AtomicU64::from_ptr(p.cast()).store(u64::from_le_bytes(data.try_into().unwrap()), Ordering::Release),
            n => {
                fence(Ordering::Release);
                core::ptr::copy_nonoverlapping(data.as_ptr(), p, n);
            }
        }
    }
}

/// What a register of `cpu`'s width holds of a value: all 64 bits for an
/// x64 thread, the low 32 for a 32-bit one.
fn width(cpu: &Cpu) -> u64 {
    if cpu.mode == Mode::Long64 {
        u64::MAX
    } else {
        0xFFFF_FFFF
    }
}

/// An x86 or x64 thread's registers as the rest of OTW takes them
/// (GetThreadContext, the crash dump, a thread parked for SuspendThread,
/// #1341): the interpreter's own CPU state, never the ARM64 registers of
/// the kernel task running it, so the `arm64_*` fields stay empty and a
/// dump of the thread is an x86 or AMD64 CONTEXT. A 32-bit thread's are
/// 32 bits wide (its stack pointer an address the dump can read).
pub fn cpu_registers(cpu: &Cpu) -> FullRegisters {
    let mask = width(cpu);
    let mut full = FullRegisters {
        gpr: cpu.gpr.map(|value| value & mask),
        rip: cpu.rip & mask,
        eflags: cpu.eflags as u64,
        mxcsr: cpu.ext.mxcsr,
        xmm: cpu.ext.xmm.map(u128::to_le_bytes),
        ..FullRegisters::default()
    };
    // Its x87 state (#1106).
    full.set_x87_image(&cpu.ext.fpu.legacy_image());
    full
}

/// The thread goes on from `full` (SetThreadContext, a resume after a
/// suspension): its general registers, and with `with_pc` its
/// instruction pointer and the flags an x64 context sets on Windows (the
/// arithmetic flags, DF, TF and ID, #1562; interrupts stay on); MXCSR and
/// the XMM registers. A 32-bit thread's upper halves stay zero.
pub fn set_cpu_registers(cpu: &mut Cpu, full: &FullRegisters, with_pc: bool) {
    let mask = width(cpu);
    cpu.gpr = full.gpr.map(|value| value & mask);
    if with_pc {
        cpu.rip = full.rip & mask;
        cpu.eflags = ((full.eflags as u32) & crate::memory::USER_EFLAGS_64) | 0x202;
    }
    cpu.ext.mxcsr = full.mxcsr & 0xFFFF;
    cpu.ext.xmm = full.xmm.map(u128::from_le_bytes);
    if full.has_x87() {
        cpu.ext.fpu.set_legacy_image(&full.x87_image());
    }
}

/// Whether the program may have an address there at all: below 4 GiB for
/// a 32-bit one, the lower half of a 48-bit space for an x64 one.
pub fn user_address(long: bool, address: u64) -> bool {
    if long {
        address >> 47 == 0
    } else {
        address >> 32 == 0
    }
}

impl<'a, P: Pages + ?Sized> Guest<'a, P> {
    /// The memory of `pages`, an x64 program's if `long`, for a run that
    /// takes a reader slot (looked for from `hint` on: the CPU's index).
    pub fn new(pages: &'a P, long: bool, hint: usize) -> Self {
        let readers = pages.readers();
        let reader = readers.enter(hint);
        // The slot taken before the generation is read: an unmapper either
        // sees the slot or this sees its move (its fence in `wait_past`).
        fence(Ordering::SeqCst);
        let generation = pages.generation();
        readers.slots[reader].0.store(generation, Ordering::Release);
        Guest { pages, reader, long, cache: [(NO_PAGE, 0); 3], generation, locked: Locked::default() }
    }

    /// This run's reader slot (for [`abandon_reader`]).
    pub fn reader(&self) -> *const AtomicU64 {
        &self.pages.readers().slots[self.reader].0
    }

    /// The kernel's address of the page at `address` for `access`.
    ///
    /// Every kernel address found before is let go when the generation
    /// has moved (the window of a locked instruction too: it runs again),
    /// so a caller uses one only until its next call.
    #[inline(always)]
    fn page(&mut self, address: u64, access: Access) -> Result<usize, Fault> {
        let generation = self.pages.generation();
        let kind = access as usize;
        if generation == self.generation && self.cache[kind].0 == address & !(PAGE - 1) {
            return Ok(self.cache[kind].1);
        }
        self.page_looked_up(address, access, generation)
    }

    /// [`Guest::page`] past its cache, or with the generation moved.
    #[cold]
    #[inline(never)]
    fn page_looked_up(&mut self, address: u64, access: Access, generation: u64) -> Result<usize, Fault> {
        if generation != self.generation {
            self.cache = [(NO_PAGE, 0); 3];
            if self.locked.window.take().is_some() {
                self.locked.failed = true;
            }
            self.generation = generation;
            // After every access through the older addresses (a release):
            // an unmapper waiting past `generation` may free their frames.
            self.pages.readers().slots[self.reader].0.store(generation, Ordering::Release);
        }
        let page = address & !(PAGE - 1);
        let kind = access as usize;
        if self.cache[kind].0 == page {
            return Ok(self.cache[kind].1);
        }
        let found = user_address(self.long, address)
            .then(|| self.pages.user_page(page, access == Access::Write, access == Access::Execute))
            .flatten();
        match found {
            Some(pointer) => {
                self.cache[kind] = (page, pointer);
                Ok(pointer)
            }
            None => Err(Fault { address, access }),
        }
    }

    /// A store across two pages, the first at `first_page` (writable).
    #[cold]
    #[inline(never)]
    fn write_across(&mut self, address: u64, data: &[u8], mut first_page: usize) -> Result<(), Fault> {
        let offset = (address & (PAGE - 1)) as usize;
        let second_page = loop {
            let seen = self.generation;
            let second_page = self.page((address | (PAGE - 1)) + 1, Access::Write)?;
            if self.generation == seen {
                break second_page;
            }
            // The first page's address was let go with the generation.
            first_page = self.page(address, Access::Write)?;
        };
        let split = PAGE as usize - offset;
        fence(Ordering::Release);
        // SAFETY: the kernel's maps of frames the program may write.
        unsafe {
            core::ptr::copy_nonoverlapping(data.as_ptr(), (first_page + offset) as *mut u8, split);
            core::ptr::copy_nonoverlapping(data[split..].as_ptr(), second_page as *mut u8, data.len() - split);
        }
        Ok(())
    }

    /// Waits for the process's split lock and takes it.
    fn take_split_lock(&mut self) {
        let lock = self.pages.split_lock();
        while lock.compare_exchange_weak(false, true, Ordering::Acquire, Ordering::Relaxed).is_err() {
            core::hint::spin_loop();
        }
        self.locked.split = true;
    }
}

impl<P: Pages + ?Sized> Drop for Guest<'_, P> {
    fn drop(&mut self) {
        // After every access of the run (a release).
        self.pages.readers().slots[self.reader].0.store(IDLE, Ordering::Release);
    }
}

impl<P: Pages + ?Sized> Memory for Guest<'_, P> {
    fn read(&mut self, address: u64, buf: &mut [u8]) -> Result<(), Fault> {
        let offset = (address & (PAGE - 1)) as usize;
        if offset + buf.len() <= PAGE as usize {
            let page = self.page(address, Access::Read)?;
            // SAFETY: the kernel's map of a frame the program may read.
            unsafe { load(page + offset, buf) };
            return Ok(());
        }
        let mut done = 0;
        while done < buf.len() {
            let at = address + done as u64;
            let page = self.page(at, Access::Read)?;
            let n = (buf.len() - done).min((PAGE - (at & (PAGE - 1))) as usize);
            // SAFETY: as above.
            unsafe { core::ptr::copy_nonoverlapping((page + (at & (PAGE - 1)) as usize) as *const u8, buf[done..].as_mut_ptr(), n) };
            done += n;
        }
        fence(Ordering::Acquire);
        Ok(())
    }

    fn write(&mut self, address: u64, data: &[u8]) -> Result<(), Fault> {
        if self.locked.active {
            if self.locked.failed {
                // The step runs again (its window went with a moved
                // generation, or its compare and swap failed).
                return Ok(());
            }
            if let Some(window) = self.locked.window.take() {
                if window.address == address && window.len == data.len() {
                    // SAFETY: the page `read_for_write` found writable.
                    if !unsafe { window.store(data) } {
                        self.locked.failed = true;
                    }
                    return Ok(());
                }
            }
        }
        // All of it or nothing: both pages first.
        let offset = (address & (PAGE - 1)) as usize;
        let first_page = self.page(address, Access::Write)?;
        if offset + data.len() <= PAGE as usize {
            // SAFETY: the kernel's map of a frame the program may write.
            unsafe { store(first_page + offset, data) };
            return Ok(());
        }
        self.write_across(address, data, first_page)
    }

    fn fetch(&mut self, address: u64, buf: &mut [u8]) -> Result<usize, Fault> {
        let page = self.page(address, Access::Execute)?;
        let n = buf.len().min((PAGE - (address & (PAGE - 1))) as usize);
        // SAFETY: the kernel's map of a frame the program may run.
        unsafe { core::ptr::copy_nonoverlapping((page + (address & (PAGE - 1)) as usize) as *const u8, buf.as_mut_ptr(), n) };
        Ok(n)
    }

    fn fetch_window(&mut self, address: u64, buf: &mut [u8; 16]) -> Result<usize, Fault> {
        let page = self.page(address, Access::Execute)?;
        let offset = (address & (PAGE - 1)) as usize;
        let from = (page + offset) as *const u8;
        if offset <= PAGE as usize - 16 {
            // 16 bytes of the page in one or two loads, not a call of
            // memcpy (#1340): every instruction starts with this.
            // SAFETY: the kernel's map of a frame the program may run,
            // the 16 bytes within it.
            *buf = unsafe { core::ptr::read_unaligned(from as *const [u8; 16]) };
            return Ok(15);
        }
        let n = PAGE as usize - offset;
        // SAFETY: as above, the `n` bytes to the page's end.
        unsafe { core::ptr::copy_nonoverlapping(from, buf.as_mut_ptr(), n) };
        Ok(n)
    }

    fn read_for_write(&mut self, address: u64, buf: &mut [u8]) -> Result<(), Fault> {
        let as_write = |fault: Fault| Fault { access: Access::Write, ..fault };
        if !self.locked.active || self.locked.window.is_some() || self.locked.split {
            return self.read(address, buf).map_err(as_write);
        }
        // The CPU's locked access is a write's: the pages must be writable.
        let offset = (address & (PAGE - 1)) as usize;
        if offset + buf.len() <= PAGE as usize {
            let host = self.page(address, Access::Write)? + offset;
            // SAFETY: a page the program may write, the operand within it.
            if let Some(window) = unsafe { Window::load(address, host, buf.len()) } {
                buf.copy_from_slice(window.operand());
                self.locked.window = Some(window);
                return Ok(());
            }
        } else {
            self.page(address, Access::Write)?;
            self.page((address | (PAGE - 1)) + 1, Access::Write)?;
        }
        self.take_split_lock();
        self.read(address, buf).map_err(as_write)
    }

    fn lock_begin(&mut self) {
        // A full barrier, as x86's locked instructions are.
        fence(Ordering::SeqCst);
        self.locked = Locked { active: true, ..Locked::default() };
    }

    fn lock_end(&mut self) -> bool {
        if self.locked.split {
            self.pages.split_lock().store(false, Ordering::Release);
        }
        let done = !self.locked.failed;
        self.locked = Locked::default();
        fence(Ordering::SeqCst);
        done
    }

    fn fence(&mut self) {
        fence(Ordering::SeqCst);
    }
}
