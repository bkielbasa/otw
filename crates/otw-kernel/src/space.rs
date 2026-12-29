//! A process's address space, shared by the CPUs that run its threads.
//!
//! Each thread of a process that runs on a host thread of its own has a
//! CPU (an emulator instance) of its own, and every CPU maps the same host
//! memory: what one thread writes the others see. Mapping and unmapping
//! go through this record, which keeps the memory alive and a log of the
//! changes; each CPU applies the changes the others made when it next
//! enters the system (an API call, a fault on memory it has not mapped
//! yet).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::{
    collections::BTreeMap,
    sync::{Arc, Mutex, MutexGuard},
};

use unicorn_engine::{Prot, Unicorn};

use super::memory::SharedMemory;

mod trail;
mod usage;
use trail::{Event, Step};
pub use usage::{HostUsage, MappedUsage};

/// A mapped range: its memory and where in it the range starts.
#[derive(Clone)]
pub struct Mapping {
    pub size: u64,
    pub memory: Arc<SharedMemory>,
    pub offset: usize,
}

#[derive(Clone)]
enum Change {
    Map { start: u64, mapping: Mapping },
    /// Unmapped; the memory it held stays alive until every CPU has
    /// unmapped it too.
    Unmap { start: u64, size: u64, _keep: Vec<Arc<SharedMemory>> },
    /// Where code may run changed (DEP): cached translations go.
    Execute,
    /// Code in [start, end) changed (FlushInstructionCache): its cached
    /// translations go.
    Code { start: u64, end: u64 },
    /// What the program may do in [start, end) changed (#1408): Unicorn's
    /// rights there (bits of `Prot`).
    Protect { start: u64, end: u64, prot: u32 },
}

/// No fetch was denied (`install_dep`'s slot).
pub const NO_FETCH: u64 = u64::MAX;

/// What a page may be used for, as the CPUs' translation lookaside buffer
/// says (DEP): data pages cannot run code.
const EXECUTE: Prot = Prot::ALL;
const DATA: Prot = Prot(Prot::READ.0 | Prot::WRITE.0);

#[derive(Default)]
struct Inner {
    /// Mapped ranges by start address.
    mappings: BTreeMap<u64, Mapping>,
    /// The changes some CPU has yet to apply, the first being change
    /// number `base`.
    log: std::collections::VecDeque<Change>,
    base: usize,
    /// Each CPU's position: the number of the next change it applies.
    cpus: std::collections::HashMap<u32, usize>,
    next_cpu: u32,
    /// Each CPU's engine (to stop it) and flags.
    engines: std::collections::HashMap<u32, (usize, Arc<CpuFlags>)>,
    /// One range of host memory every CPU maps whole, once: mapping
    /// fresh memory inside it is bookkeeping (and zeroing), with no change
    /// to any CPU. Parts replaced by other memory (views of sections) are
    /// `holes` in the CPUs' mapping of it.
    pool: Option<Pool>,
    holes: BTreeMap<u64, u64>,
    /// Data must not run as code (DEP): code may run only in these ranges
    /// (start to end). The CPUs learn it from their TLB fill hook
    /// (`install_dep`), memory itself stays mapped for every use.
    dep: bool,
    executable: BTreeMap<u64, u64>,
    /// The CPUs got the TLB fill hook (`install_dep`): DEP can be turned
    /// off and on again while the process runs (SetProcessDEPPolicy).
    dep_hooked: bool,
    /// Ranges the program may only read, or not touch (#1408: views mapped
    /// read-only, pages VirtualProtect made so): start to (end, `Prot`
    /// bits). Every other mapped page has every right.
    restricted: BTreeMap<u64, (u64, u32)>,
    /// What each CPU did to its engine lately (#2416).
    trail: trail::Trail,
}

struct Pool {
    start: u64,
    end: u64,
    memory: Arc<SharedMemory>,
}

/// The pool is mapped into each CPU as regions of at most this many
/// bytes, cut at multiples of it (#491). Unicorn unmaps part of a region
/// by unmapping the whole region and mapping the rest again, flushing its
/// translations and TLB page by page: a view cut out of one 3 GiB region
/// cost about 40 ms on each CPU, so with a CPU per thread CoreCLR's views
/// of its code (mapped and unmapped to write what it compiles) held the
/// process up for minutes. Cut from a 64 MiB region it cost 0.5 ms.
const POOL_REGION: u64 = 64 << 20;

/// The pieces `[start, end)` is mapped as: cut at multiples of
/// [`POOL_REGION`].
fn pool_regions(start: u64, end: u64) -> impl Iterator<Item = (u64, u64)> {
    let mut at = start;
    std::iter::from_fn(move || {
        if at >= end {
            return None;
        }
        let next = ((at / POOL_REGION) + 1).saturating_mul(POOL_REGION).min(end);
        let piece = (at, next - at);
        at = next;
        Some(piece)
    })
}

/// Changes to one CPU's memory map made as a batch (#498): the CPU
/// renders its map once, as the batch ends, however many regions were
/// mapped and unmapped in it.
///
/// Unicorn renders the whole map anew after every region mapped or
/// unmapped (QEMU's memory transactions, which it commits one by one),
/// at a cost that grows with the regions mapped, and cuts a view out of
/// a region as three changes (the region unmapped, what is left of it
/// mapped again on either side). With a thousand regions a view mapped
/// in the pool and unmapped again was six renderings on the CPU doing
/// it, and as many on each CPU catching up.
///
/// The CPU's memory must not be read, written or run inside a batch:
/// it sees the map from before it.
pub struct Batch(*mut std::ffi::c_void);

unsafe extern "C" {
    fn otw_mem_begin(uc: *mut std::ffi::c_void) -> i32;
    fn otw_mem_commit(uc: *mut std::ffi::c_void) -> i32;
    fn otw_mem_counts(uc: *mut std::ffi::c_void, rebuilds: *mut u64, offset_steps: *mut u64);
    fn otw_ram_offset(uc: *mut std::ffi::c_void, address: u64) -> u64;
    fn otw_mem_sections(uc: *mut std::ffi::c_void, peak: *mut u32, limit: *mut u32);
}

impl Batch {
    /// Begin a batch on `uc` (batches nest); it ends when dropped.
    pub fn begin<D>(uc: &mut Unicorn<'_, D>) -> Self {
        let handle = uc.get_handle() as *mut std::ffi::c_void;
        // SAFETY: the engine is open, and outlives the batch (callers keep
        // the batch in a scope the engine's borrow covers).
        if unsafe { otw_mem_begin(handle) } != 0 {
            return Batch(std::ptr::null_mut());
        }
        Batch(handle)
    }
}

impl Drop for Batch {
    fn drop(&mut self) {
        if !self.0.is_null() {
            // SAFETY: as in `begin`.
            unsafe { otw_mem_commit(self.0) };
        }
    }
}

/// How much work a CPU's memory map has cost so far (tests): the times
/// it was rendered in full, and the RAM blocks looked at to place new
/// regions.
pub fn map_work<D>(uc: &Unicorn<'_, D>) -> (u64, u64) {
    let (mut rebuilds, mut steps) = (0u64, 0u64);
    // SAFETY: the engine is open; the counts are plain fields.
    unsafe { otw_mem_counts(uc.get_handle() as *mut std::ffi::c_void, &mut rebuilds, &mut steps) };
    (rebuilds, steps)
}

/// The most physical sections a rendering of the CPU's map has held, and
/// how many it may hold (tests, #1068): Unicorn's `phys_section_add`
/// stops the process at the limit (its target page size).
pub fn map_sections<D>(uc: &Unicorn<'_, D>) -> (u32, u32) {
    let (mut peak, mut limit) = (0u32, 0u32);
    // SAFETY: the engine is open; the counts are plain fields.
    unsafe { otw_mem_sections(uc.get_handle() as *mut std::ffi::c_void, &mut peak, &mut limit) };
    (peak, limit)
}

/// Where the CPU files the translations of the region mapped at
/// `address` (tests): its RAM offset, None where nothing is mapped.
pub fn ram_offset<D>(uc: &Unicorn<'_, D>, address: u64) -> Option<u64> {
    // SAFETY: the engine is open; a lookup in its list of regions.
    let offset = unsafe { otw_ram_offset(uc.get_handle() as *mut std::ffi::c_void, address) };
    (offset != u64::MAX).then_some(offset)
}

impl Pool {
    fn covers(&self, start: u64, size: u64) -> bool {
        start >= self.start && start + size <= self.end
    }

    fn mapping(&self, start: u64, size: u64) -> Mapping {
        Mapping { size, memory: self.memory.clone(), offset: (start - self.start) as usize }
    }

    /// Map `[start, end)` of the pool into `uc`, in [`pool_regions`]:
    /// every piece is tried, the first refusal is the answer.
    fn map_into(&self, uc: &mut Unicorn<'_, ()>, start: u64, end: u64, prot: Prot) -> Option<unicorn_engine::uc_error> {
        let mut refused = None;
        for (at, size) in pool_regions(start, end) {
            let pointer = self.memory.pointer((at - self.start) as usize) as *mut std::ffi::c_void;
            // SAFETY: the record keeps the pool alive while it is mapped.
            let error = unsafe { uc.mem_map_ptr(at, size, prot, pointer) }.err();
            refused = refused.or(error);
        }
        refused
    }
}

/// What another thread needs to know of a CPU to make it apply an unmap
/// before it runs on.
#[derive(Default)]
pub struct CpuFlags {
    /// It runs guest code (without the subsystem lock).
    pub in_guest: std::sync::atomic::AtomicBool,
    /// It was stopped to apply address-space changes; it goes on after.
    pub stop: std::sync::atomic::AtomicBool,
    /// It was interrupted to service an external event for its process.
    pub interrupt: std::sync::atomic::AtomicBool,
    /// Held by another thread from setting `stop` to its `uc_emu_stop`,
    /// and by the CPU while it takes the stops (`take_stops`): the
    /// engine's stop request a CPU forgets with the flag is never one
    /// asked for later (#423).
    stopping: Mutex<()>,
    /// Tests: run between the stop check and the engine's start
    /// (`run_guest`), as a host thread descheduled there would wait.
    #[cfg(test)]
    pub stall: std::sync::Mutex<Option<Box<dyn FnOnce() + Send>>>,
}

impl CpuFlags {
    /// The CPU looks once, before the first code it runs, at what an
    /// interrupt tells of: its process may have been suspended or ended
    /// before the CPU was there to be interrupted ([`AddressSpace::register`]).
    pub fn look_first(&self) {
        use std::sync::atomic::Ordering;
        self.interrupt.store(true, Ordering::SeqCst);
        self.stop.store(true, Ordering::SeqCst);
    }

    /// Run guest code from `begin` (`uc_emu_start`), unless a stop was
    /// asked for already: None, nothing ran (the run loop services the
    /// stop). `in_guest` is set by the caller first.
    pub fn run_guest<D>(
        &self,
        uc: &mut Unicorn<'_, D>,
        begin: u64,
        until: u64,
        timeout: u64,
        count: usize,
    ) -> Option<Result<(), unicorn_engine::uc_error>> {
        use std::sync::atomic::Ordering;
        if self.stop.load(Ordering::SeqCst) {
            return None;
        }
        #[cfg(test)]
        if let Some(stall) = self.stall.lock().unwrap().take() {
            stall();
        }
        // Unicorn clears any stop asked of it as it starts: a stop asked
        // for after the check above (`interrupt` sets `stop` before it
        // calls `uc_emu_stop`) would be lost if this thread were off its
        // CPU until then (#368). The engine looks at `stop` itself once it
        // has cleared its own requests.
        unsafe extern "C" {
            fn otw_watch_stop(uc: *mut std::ffi::c_void, flag: *const u8) -> *const u8;
        }
        let handle = uc.get_handle() as *mut std::ffi::c_void;
        // SAFETY: `self` outlives the run (the flag is watched only until
        // it returns); a nested run puts back the outer one's flag.
        let previous = unsafe { otw_watch_stop(handle, self.stop.as_ptr() as *const u8) };
        let result = uc.emu_start(begin, until, timeout, count);
        unsafe { otw_watch_stop(handle, previous) };
        Some(result)
    }

    /// Stop the CPU from another thread: `stop`, then its engine.
    pub fn request_stop(&self, engine: usize) {
        use std::sync::atomic::Ordering;
        unsafe extern "C" {
            fn uc_emu_stop(uc: *mut std::ffi::c_void) -> i32;
        }
        let _stopping = self.stopping.lock().unwrap_or_else(|p| p.into_inner());
        self.stop.store(true, Ordering::SeqCst);
        // SAFETY: an engine leaves its process's list (detach) before it is
        // closed; uc_emu_stop may be called from another thread.
        unsafe { uc_emu_stop(engine as *mut std::ffi::c_void) };
    }

    /// The CPU's run of guest code ended: take the stops asked of it
    /// (stopped, interrupted), and with them its engine's stop request.
    ///
    /// Unicorn has one stop request per engine and only a new
    /// `uc_emu_start` clears it. A nested level (a window procedure
    /// DispatchMessageW runs) that a stop reached as it ended, or whose
    /// stop's `uc_emu_stop` came only after the level had ended, took the
    /// flag but left the request: back in the hook that ran it, the outer
    /// level stopped too, with no flag to say why, and ended as though
    /// the guest had (32-bit Firefox's main thread: "guest stopped
    /// without calling ExitProcess" right after DispatchMessageW, #423).
    pub fn take_stops<D>(&self, uc: &mut Unicorn<'_, D>) -> (bool, bool) {
        use std::sync::atomic::Ordering;
        unsafe extern "C" {
            fn otw_clear_stop(uc: *mut std::ffi::c_void);
        }
        let _stopping = self.stopping.lock().unwrap_or_else(|p| p.into_inner());
        let stopped = self.stop.swap(false, Ordering::SeqCst);
        let interrupted = self.interrupt.swap(false, Ordering::SeqCst);
        if stopped || interrupted {
            // SAFETY: the CPU's own engine, open, out of `uc_emu_start` at
            // this level; every `uc_emu_stop` that went with the flags
            // came before (`stopping`).
            unsafe { otw_clear_stop(uc.get_handle() as *mut std::ffi::c_void) };
        }
        (stopped, interrupted)
    }

    /// Whether the run of guest code that just ended was stopped by the
    /// CPU's time slice running out (#1107, `otw_slice_set`); takes that
    /// stop. After [`CpuFlags::take_stops`]: a stop asked for by another
    /// thread meanwhile keeps its flag, which the next run looks at.
    pub fn take_slice<D>(&self, uc: &mut Unicorn<'_, D>) -> bool {
        unsafe extern "C" {
            fn otw_slice_take(uc: *mut std::ffi::c_void) -> bool;
        }
        let _stopping = self.stopping.lock().unwrap_or_else(|p| p.into_inner());
        // SAFETY: the CPU's own engine, open, out of `uc_emu_start` at
        // this level.
        unsafe { otw_slice_take(uc.get_handle() as *mut std::ffi::c_void) }
    }

    /// The CPU leaves a hook (an API call, a system call, a fault) for
    /// guest code again, in the same `uc_emu_start` (#363). A stop asked
    /// for while it was in the hook (`AddressSpace::interrupt`: Ctrl+C, a
    /// worker process ending) found it out of guest code, so nobody
    /// stopped its engine: it is stopped now, or guest code that makes no
    /// more calls (`jmp $`) would run on and never see it.
    ///
    /// `in_guest` is set before `stop` is read, as `interrupt` sets `stop`
    /// before it reads `in_guest`: one of the two sees the other's store
    /// and stops the engine.
    pub fn back_to_guest(&self, engine: usize) {
        use std::sync::atomic::Ordering;
        self.in_guest.store(true, Ordering::SeqCst);
        if self.stop.load(Ordering::SeqCst) {
            unsafe extern "C" {
                fn uc_emu_stop(uc: *mut std::ffi::c_void) -> i32;
            }
            // SAFETY: called from the engine's own thread, inside one of
            // its hooks; the engine is open.
            unsafe { uc_emu_stop(engine as *mut std::ffi::c_void) };
        }
    }
}

static PROCESSES: std::sync::OnceLock<
    Mutex<std::collections::HashMap<u32, std::sync::Weak<AddressSpace>>>,
> = std::sync::OnceLock::new();

fn processes() -> &'static Mutex<std::collections::HashMap<u32, std::sync::Weak<AddressSpace>>> {
    PROCESSES.get_or_init(|| Mutex::new(std::collections::HashMap::new()))
}

pub fn register_process(pid: u32, space: &Arc<AddressSpace>) {
    if pid == 0 {
        return;
    }
    let mut map = processes().lock().unwrap_or_else(|p| p.into_inner());
    map.retain(|_, weak| weak.strong_count() > 0);
    map.insert(pid, Arc::downgrade(space));
}

pub fn interrupt_process(pid: u32) {
    let space = processes()
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .get(&pid)
        .and_then(std::sync::Weak::upgrade);
    if let Some(space) = space {
        space.interrupt();
    }
}

impl Inner {
    fn end(&self) -> usize {
        self.base + self.log.len()
    }

    /// Forget the changes every CPU has applied.
    fn trim(&mut self) {
        let oldest = self.cpus.values().copied().min().unwrap_or(self.end());
        while self.base < oldest && !self.log.is_empty() {
            self.log.pop_front();
            self.base += 1;
        }
    }

    /// Whether `[start, start + size)` is mapped.
    fn taken(&self, start: u64, size: u64) -> bool {
        self.mappings.range(..start + size).next_back().is_some_and(|(&s, m)| s + m.size > start)
    }

    /// How memory is mapped (DEP is the TLB's business).
    fn prot(&self) -> Prot {
        Prot::ALL
    }

    /// DEP off: the whole address space is one executable range (the TLB
    /// hook reads only the ranges); on: none is, until the subsystem lets
    /// code run page by page.
    fn set_dep(&mut self, on: bool) {
        self.dep = on;
        self.executable.clear();
        if !on {
            self.executable.insert(0, u64::MAX);
        }
    }

    /// Take [start, end) out of the executable ranges; the parts that
    /// were in them.
    fn take_executable(&mut self, start: u64, end: u64) -> Vec<(u64, u64)> {
        let cut: Vec<(u64, u64)> = self.executable.range(..end).filter(|(_, &e)| e > start).map(|(&s, &e)| (s, e)).collect();
        let mut taken = Vec::new();
        for (s, e) in cut {
            self.executable.remove(&s);
            if s < start {
                self.executable.insert(s, start);
            }
            if e > end {
                self.executable.insert(end, e);
            }
            taken.push((s.max(start), e.min(end)));
        }
        taken
    }

    /// Give [start, end) the rights `prot` (bits of `Prot`; None: every
    /// right again) in the restricted ranges; the pieces of it that were
    /// restricted before.
    fn restrict(&mut self, start: u64, end: u64, prot: Option<u32>) -> Vec<(u64, u64)> {
        let cut: Vec<(u64, u64, u32)> = self.restricted.range(..end).filter(|(_, &(e, _))| e > start).map(|(&s, &(e, p))| (s, e, p)).collect();
        let mut taken = Vec::new();
        for (s, e, p) in cut {
            self.restricted.remove(&s);
            if s < start {
                self.restricted.insert(s, (start, p));
            }
            if e > end {
                self.restricted.insert(end, (e, p));
            }
            taken.push((s.max(start), e.min(end)));
        }
        if let Some(prot) = prot {
            self.restricted.insert(start, (end, prot));
        }
        taken
    }

    /// The parts of [start, end), in order, each with the rights the
    /// program has there: `rest` where none are kept in `restricted`.
    fn by_rights(&self, start: u64, end: u64, rest: Prot) -> Vec<(u64, u64, Prot)> {
        let mut parts = Vec::new();
        if end <= start {
            return parts;
        }
        let mut at = start;
        // (The ranges lie apart: at most one of those before reaches in.)
        let before = self.restricted.range(..start).next_back().filter(|(_, &(e, _))| e > start);
        for (&s, &(e, prot)) in before.into_iter().chain(self.restricted.range(start..end)) {
            if s > at {
                parts.push((at, s, rest));
            }
            let to = e.min(end);
            parts.push((s.max(start), to, Prot(prot)));
            at = to;
        }
        if at < end {
            parts.push((at, end, rest));
        }
        parts
    }

    /// Take [start, end) out of the pool's holes (a hole it cuts through
    /// keeps its other parts); the parts that were holes.
    fn fill_holes(&mut self, start: u64, end: u64) -> Vec<(u64, u64)> {
        let cut: Vec<(u64, u64)> = self.holes.range(..end).filter(|(&s, &n)| s + n > start).map(|(&s, &n)| (s, s + n)).collect();
        let mut filled = Vec::new();
        for (s, e) in cut {
            self.holes.remove(&s);
            if s < start {
                self.holes.insert(s, start - s);
            }
            if e > end {
                self.holes.insert(end, e - end);
            }
            filled.push((s.max(start), e.min(end)));
        }
        filled
    }

    fn push(&mut self, cpu: u32, change: Change) {
        self.log.push_back(change);
        let end = self.end();
        self.cpus.insert(cpu, end);
        self.trim();
    }
}

#[derive(Default)]
pub struct AddressSpace {
    inner: Mutex<Inner>,
    /// Bumped whenever the executable ranges change (DEP): each CPU's TLB
    /// fill hook keeps a copy, and takes a new one when this moves.
    generation: std::sync::atomic::AtomicU64,
    /// The host thread holding `inner` (0: none), see [`Held`].
    holder: std::sync::atomic::AtomicU64,
    /// How many changes the log has had (`Inner::end`), published as the
    /// record is let go: a CPU that has applied as many is up to date
    /// without taking the lock ([`AddressSpace::changes`]).
    changes: std::sync::atomic::AtomicUsize,
    /// Tests: run in `sync` after the first change is applied.
    #[cfg(test)]
    applying: Mutex<Option<Box<dyn FnOnce() + Send>>>,
}

/// A number for the calling host thread (never 0).
fn thread_number() -> u64 {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    thread_local! {
        static NUMBER: u64 = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    }
    NUMBER.with(|n| *n)
}

/// The record, locked, noting which host thread holds it: Unicorn calls
/// the TLB fill hook from inside `mem_unmap` (it looks up the code pages
/// whose translations it drops), and the hook must not wait for the lock
/// the same thread holds while it unmaps. With threads on CPUs of their
/// own (OTW_PARALLEL_THREADS) Firefox hung so right after it started.
struct Held<'a> {
    guard: MutexGuard<'a, Inner>,
    holder: &'a std::sync::atomic::AtomicU64,
    changes: &'a std::sync::atomic::AtomicUsize,
}

impl std::ops::Deref for Held<'_> {
    type Target = Inner;
    fn deref(&self) -> &Inner {
        &self.guard
    }
}

impl std::ops::DerefMut for Held<'_> {
    fn deref_mut(&mut self) -> &mut Inner {
        &mut self.guard
    }
}

impl Drop for Held<'_> {
    fn drop(&mut self) {
        // Still locked: no change comes between the count and the release.
        self.changes.store(self.guard.end(), std::sync::atomic::Ordering::SeqCst);
        self.holder.store(0, std::sync::atomic::Ordering::SeqCst);
    }
}

/// A CPU attached to the address space.
#[derive(Clone, Copy, Debug)]
pub struct Cursor(u32);

impl AddressSpace {
    pub fn new() -> Arc<Self> {
        Arc::new(Self::default())
    }

    fn lock(&self) -> Held<'_> {
        let guard = self.inner.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        self.holder.store(thread_number(), std::sync::atomic::Ordering::SeqCst);
        Held { guard, holder: &self.holder, changes: &self.changes }
    }

    /// Bring a TLB fill hook's copy of the executable ranges up to date
    /// (`copy`: the generation it was taken at and the ranges). Called
    /// from inside a change this thread is making (the record locked), the
    /// hook keeps its copy: the fill is Unicorn's own bookkeeping.
    fn refresh_executable(&self, copy: &mut (u64, BTreeMap<u64, u64>)) {
        let generation = self.generation.load(std::sync::atomic::Ordering::SeqCst);
        if copy.0 == generation || self.holder.load(std::sync::atomic::Ordering::SeqCst) == thread_number() {
            return;
        }
        *copy = (generation, self.lock().executable.clone());
    }

    /// The mapped ranges, as (first, last) addresses inclusive.
    pub fn ranges(&self) -> Vec<(u64, u64)> {
        let inner = self.lock();
        inner.mappings.iter().map(|(&start, m)| (start, start + m.size - 1)).collect()
    }

    /// Whether any of `[start, start + size)` is mapped.
    pub fn overlaps(&self, start: u64, size: u64) -> bool {
        self.lock().taken(start, size)
    }

    /// Back `[start, end)` with one range of host memory that every CPU
    /// maps now (the first CPU must be attached and nothing mapped there).
    pub fn set_pool(&self, uc: &mut Unicorn<'_, ()>, start: u64, end: u64) -> bool {
        let Some(memory) = SharedMemory::new((end - start) as usize) else {
            return false;
        };
        let pool = Pool { start, end, memory };
        let prot = self.lock().prot();
        let _batch = Batch::begin(uc);
        if pool.map_into(uc, start, end, prot).is_some() {
            let _ = uc.mem_unmap(start, end - start);
            return false;
        }
        self.lock().pool = Some(pool);
        true
    }

    /// Whether `[start, start + size)` lies in the pool.
    pub fn in_pool(&self, start: u64, size: u64) -> bool {
        self.lock().pool.as_ref().is_some_and(|pool| start < pool.end && start + size > pool.start)
    }

    /// Map fresh zeroed memory at `start` in this CPU and the record.
    pub fn map(&self, uc: &mut Unicorn<'_, ()>, cursor: &mut Cursor, start: u64, size: u64) -> bool {
        // A range across the pool's end: the pool part and the rest.
        let pool_end = self.lock().pool.as_ref().map(|pool| pool.end);
        if let Some(end) = pool_end.filter(|&end| start < end && start + size > end) {
            if self.overlaps(start, size) {
                return false;
            }
            return self.map(uc, cursor, start, end - start) && self.map(uc, cursor, end, start + size - end);
        }
        {
            let mut inner = self.lock();
            let in_pool = inner.pool.as_ref().is_some_and(|pool| pool.covers(start, size));
            let in_hole = inner.holes.range(..start + size).next_back().is_some_and(|(&s, &n)| s + n > start);
            if in_pool && !in_hole {
                if inner.taken(start, size) {
                    return false;
                }
                let mapping = inner.pool.as_ref().map(|pool| pool.mapping(start, size));
                if let Some(mapping) = mapping {
                    mapping.memory.zero(mapping.offset, size as usize);
                    inner.mappings.insert(start, mapping);
                    let number = inner.end();
                    inner.trail.note(cursor.0, Event::own(Step::Given, start, size, number, None));
                    return true;
                }
            }
        }
        let Some(memory) = SharedMemory::new(size as usize) else {
            return false;
        };
        self.map_memory(uc, cursor, start, size, memory, 0)
    }

    /// Map `size` bytes of `memory` from `offset` at `start`.
    pub fn map_memory(&self, uc: &mut Unicorn<'_, ()>, cursor: &mut Cursor, start: u64, size: u64, memory: Arc<SharedMemory>, offset: usize) -> bool {
        self.sync(uc, cursor);
        let mut inner = self.lock();
        if inner.taken(start, size) {
            return false;
        }
        // Inside the pool: cut a hole in it first, in every CPU. The cut
        // and the view are one change to this CPU's map.
        let hole = inner.pool.as_ref().is_some_and(|pool| pool.covers(start, size));
        let batch = Batch::begin(uc);
        if hole {
            let error = uc.mem_unmap(start, size).err();
            let number = inner.end();
            inner.trail_note(uc, cursor.0, Event::own(Step::Unmap, start, size, number, error));
            inner.holes.insert(start, size);
            inner.push(cursor.0, Change::Unmap { start, size, _keep: Vec::new() });
        }
        let pointer = memory.pointer(offset) as *mut std::ffi::c_void;
        // SAFETY: the record keeps the memory alive while it is mapped.
        let error = unsafe { uc.mem_map_ptr(start, size, inner.prot(), pointer) }.err();
        let number = inner.end();
        if inner.trail_note(uc, cursor.0, Event::own(Step::Map, start, size, number, error)) {
            return false;
        }
        drop(batch);
        let mapping = Mapping { size, memory, offset };
        inner.mappings.insert(start, mapping.clone());
        inner.push(cursor.0, Change::Map { start, mapping });
        drop(inner);
        if hole {
            self.barrier(cursor.0);
        }
        true
    }

    /// Unmap `[start, start + size)` (whole pages) in this CPU and the
    /// record, splitting mappings it cuts through.
    pub fn unmap(&self, uc: &mut Unicorn<'_, ()>, cursor: &mut Cursor, start: u64, size: u64) -> bool {
        self.sync(uc, cursor);
        let mut inner = self.lock();
        let end = start + size;
        let cut: Vec<(u64, Mapping)> = inner
            .mappings
            .range(..end)
            .filter(|(&s, m)| s + m.size > start)
            .map(|(&s, m)| (s, m.clone()))
            .collect();
        if cut.is_empty() {
            return false;
        }
        // Rights cut there come back (#1408): pool memory stays mapped,
        // and is given out again.
        let freed = inner.restrict(start, end, None);
        for &(s, e) in &freed {
            let error = protect_mapped(uc, s, e, Prot::ALL.0);
            let number = inner.end();
            inner.trail_note(uc, cursor.0, Event::own(Step::Protect, s, e - s, number, error));
            inner.push(cursor.0, Change::Protect { start: s, end: e, prot: Prot::ALL.0 });
        }
        // Pool memory stays mapped in every CPU: giving it back is
        // bookkeeping. Other memory is unmapped, and a hole it filled in
        // the pool gets the pool's memory back.
        let pool_memory = inner.pool.as_ref().map(|pool| pool.memory.clone());
        let in_pool = |m: &Mapping| pool_memory.as_ref().is_some_and(|p| Arc::ptr_eq(p, &m.memory));
        let only_pool = cut.iter().all(|(_, m)| in_pool(m));
        // The pieces of the range that are other memory, each kept alive
        // until every CPU has unmapped it.
        let views: Vec<(u64, u64, Arc<SharedMemory>)> =
            cut.iter().filter(|(_, m)| !in_pool(m)).map(|(s, m)| (start.max(*s), end.min(s + m.size), m.memory.clone())).collect();
        // The pool's memory unmapped goes back to the host now (#2208): it
        // stays mapped in every CPU, and was held until the range was
        // given out again (VS Code's processes release and reserve
        // gigabytes there).
        for (s, m) in cut.iter().filter(|(_, m)| in_pool(m)) {
            let from = start.max(*s);
            let to = end.min(s + m.size);
            m.memory.zero(m.offset + (from - s) as usize, (to - from) as usize);
        }
        for (s, m) in cut {
            inner.mappings.remove(&s);
            if s < start {
                inner.mappings.insert(s, Mapping { size: start - s, memory: m.memory.clone(), offset: m.offset });
            }
            if s + m.size > end {
                let skip = (end - s) as usize;
                inner.mappings.insert(end, Mapping { size: s + m.size - end, memory: m.memory.clone(), offset: m.offset + skip });
            }
        }
        // Code may no longer run there: the memory may be given out again.
        let revoked = inner.take_executable(start, end);
        if !revoked.is_empty() {
            inner.push(cursor.0, Change::Execute);
            // And every CPU's translations of the code there go (#522):
            // pool memory stays mapped, so no unmap drops them, and the
            // code written there once the address is given out again
            // reaches no other CPU's translations; executable again, the
            // range would run the old code there, its translation found by
            // the same host memory.
            for &(start, end) in &revoked {
                inner.push(cursor.0, Change::Code { start, end });
            }
            self.bump();
            let _ = uc.ctl_flush_tlb();
            for &(start, end) in &revoked {
                remove_translations(uc, start, end);
            }
        }
        if only_pool {
            let number = inner.end();
            inner.trail.note(cursor.0, Event::own(Step::Taken, start, size, number, None));
            drop(inner);
            if !revoked.is_empty() || !freed.is_empty() {
                self.barrier(cursor.0);
            }
            return true;
        }
        // The other memory unmapped and its holes filled: one change to
        // this CPU's map. Piece by piece, and only what is not the pool's
        // (#2416): the pool memory in the range, and the pool behind what
        // of the range was not mapped, stays in every CPU. Unmapped as one
        // range (a 64 MiB reservation released whose first megabyte a view
        // had replaced), the engines lost all of it and got back the
        // view's megabyte; the rest, given out again by the record alone,
        // was mapped in no CPU, and the first touch ended the process
        // (Unicorn's MAP error: a fault answered "mapped").
        let batch = Batch::begin(uc);
        for (from, to, memory) in views {
            let error = uc.mem_unmap(from, to - from).err();
            let number = inner.end();
            inner.trail_note(uc, cursor.0, Event::own(Step::Unmap, from, to - from, number, error));
            inner.push(cursor.0, Change::Unmap { start: from, size: to - from, _keep: vec![memory] });
            // What of it was a hole in the pool is the pool's again (the
            // rest of a view unmapped in part stays a hole).
            for (s, e) in inner.fill_holes(from, to) {
                let prot = inner.prot();
                let (error, pieces): (_, Vec<(u64, Mapping)>) = match inner.pool.as_ref() {
                    Some(pool) => (pool.map_into(uc, s, e, prot), pool_regions(s, e).map(|(at, size)| (at, pool.mapping(at, size))).collect()),
                    None => (None, Vec::new()),
                };
                let number = inner.end();
                inner.trail_note(uc, cursor.0, Event::own(Step::Map, s, e - s, number, error));
                for (at, mapping) in pieces {
                    inner.push(cursor.0, Change::Map { start: at, mapping });
                }
            }
        }
        drop(batch);
        drop(inner);
        // No CPU may go on with the old memory there: the range may be
        // given out again at once.
        self.barrier(cursor.0);
        true
    }

    /// How many changes the address space has had so far: a CPU that
    /// applied them (`sync` after reading this) has nothing to catch up
    /// on while the count stays the same.
    pub fn changes(&self) -> usize {
        self.changes.load(std::sync::atomic::Ordering::SeqCst)
    }

    /// Apply to this CPU the changes made since it last did.
    ///
    /// The changes are applied without the record locked (#491): each
    /// costs Unicorn time in proportion to the regions it maps, and a CPU
    /// catching up on many (a thread that waited while another mapped and
    /// unmapped views of its code) held up every other CPU's changes, and
    /// with them the threads making them, for seconds. The changes taken
    /// stay alive meanwhile (the CPU's position, which keeps them in the
    /// log, moves only once they are applied; and they are copies).
    pub fn sync(&self, uc: &mut Unicorn<'_, ()>, cursor: &mut Cursor) {
        let (changes, end, prot) = {
            let inner = self.lock();
            let position = inner.cpus.get(&cursor.0).copied().unwrap_or(inner.end());
            if position >= inner.end() {
                return;
            }
            let first = position - inner.base;
            (inner.log.iter().skip(first).cloned().collect::<Vec<Change>>(), inner.end(), inner.prot())
        };
        let mut flush = false;
        // What the engine answered to each change (#2416): never dropped.
        let mut applied: Vec<Event> = Vec::with_capacity(changes.len());
        let first = end - changes.len();
        // However many changes the CPU is behind by, its map is rendered
        // once (#498).
        let batch = Batch::begin(uc);
        for (index, change) in changes.iter().enumerate() {
            #[cfg(test)]
            if index == 1 {
                if let Some(f) = self.applying.lock().unwrap_or_else(|p| p.into_inner()).take() {
                    f();
                }
            }
            match change {
                Change::Map { start, mapping } => {
                    let pointer = mapping.memory.pointer(mapping.offset) as *mut std::ffi::c_void;
                    // SAFETY: the record keeps the memory alive while mapped.
                    let error = unsafe { uc.mem_map_ptr(*start, mapping.size, prot, pointer) }.err();
                    applied.push(Event::applied(Step::Map, *start, mapping.size, first + index, error));
                }
                Change::Unmap { start, size, .. } => {
                    let error = uc.mem_unmap(*start, *size).err();
                    applied.push(Event::applied(Step::Unmap, *start, *size, first + index, error));
                }
                Change::Execute => flush = true,
                Change::Code { start, end } => remove_translations(uc, *start, *end),
                Change::Protect { start, end, prot } => {
                    let error = protect_mapped(uc, *start, *end, *prot);
                    applied.push(Event::applied(Step::Protect, *start, *end - *start, first + index, error));
                    flush = true;
                }
            }
        }
        drop(batch);
        let mut inner = self.lock();
        for event in applied {
            inner.trail_note(uc, cursor.0, event);
        }
        if inner.cpus.contains_key(&cursor.0) {
            inner.cpus.insert(cursor.0, end);
        }
        inner.trim();
        drop(inner);
        drop(changes);
        if flush {
            // Translations cached with the old rights go.
            let _ = uc.ctl_flush_tlb();
        }
    }

    /// Make every other CPU apply the changes so far: those running guest
    /// code are stopped, apply them and go on (the others apply them
    /// before they run guest code or touch memory again).
    fn barrier(&self, me: u32) {
        use std::sync::atomic::Ordering;
        let (target, others) = {
            let inner = self.lock();
            let others: Vec<(u32, usize, Arc<CpuFlags>)> = inner
                .engines
                .iter()
                .filter(|(&id, _)| id != me)
                .map(|(&id, (handle, flags))| (id, *handle, flags.clone()))
                .collect();
            (inner.end(), others)
        };
        if others.is_empty() {
            return;
        }
        for (_, handle, flags) in &others {
            if flags.in_guest.load(Ordering::SeqCst) {
                flags.request_stop(*handle);
            }
        }
        let started = std::time::Instant::now();
        loop {
            let pending = {
                let inner = self.lock();
                others.iter().any(|(id, _, flags)| {
                    inner.engines.contains_key(id)
                        && flags.in_guest.load(Ordering::SeqCst)
                        && inner.cpus.get(id).is_some_and(|&p| p < target)
                })
            };
            if !pending || started.elapsed() > std::time::Duration::from_secs(5) {
                break;
            }
            std::thread::sleep(std::time::Duration::from_micros(50));
        }
    }

    /// Register a CPU's engine and flags (for `barrier`).
    pub fn register(&self, cursor: Cursor, engine: usize, flags: Arc<CpuFlags>) {
        self.lock().engines.insert(cursor.0, (engine, flags));
    }

    /// Stop every CPU of this process at the next instruction boundary so
    /// an external event (Ctrl+C, worker process exit) can be serviced.
    pub fn interrupt(&self) {
        use std::sync::atomic::Ordering;
        unsafe extern "C" {
            fn uc_emu_stop(uc: *mut std::ffi::c_void) -> i32;
        }
        // A CPU about to start guest code is not lost either: the engine
        // looks at `stop` once Unicorn has cleared its own stop request
        // (`CpuFlags::run_guest`, #368), and one in a hook stops itself on
        // its way back (`back_to_guest`, #363).
        let inner = self.lock();
        for &(handle, ref flags) in inner.engines.values() {
            let _stopping = flags.stopping.lock().unwrap_or_else(|p| p.into_inner());
            flags.interrupt.store(true, Ordering::SeqCst);
            flags.stop.store(true, Ordering::SeqCst);
            if flags.in_guest.load(Ordering::SeqCst) {
                // SAFETY: an engine leaves `engines` (detach) before close;
                // `uc_emu_stop` is safe to call from another host thread.
                unsafe { uc_emu_stop(handle as *mut std::ffi::c_void) };
            }
        }
    }

    /// Attach a CPU: map everything mapped now into it (none for the
    /// first, which maps as it goes).
    pub fn attach(&self, uc: &mut Unicorn<'_, ()>) -> Cursor {
        let mut inner = self.lock();
        let pool_memory = inner.pool.as_ref().map(|pool| pool.memory.clone());
        let prot = inner.prot();
        // Everything mapped in one batch (#498): a map rendered per region
        // made a thread's start cost 0.1 s in a process of a thousand
        // regions. Each part is mapped with the rights the program has
        // there (#1408), not given them afterwards: Unicorn cuts a range
        // out of a region by unmapping all of it, page by page, and with
        // the thousand ranges of 300 DLLs a thread's start took over a
        // second, the record locked and every other CPU waiting for it
        // (#2860, Shotcut).
        let batch = Batch::begin(uc);
        // What the engine refused (#2416).
        let mut refused: Vec<(Step, u64, u64, unicorn_engine::uc_error)> = Vec::new();
        if let Some(pool) = &inner.pool {
            // The pool, around its holes.
            let mut cursor = pool.start;
            for (&s, &n) in inner.holes.iter().chain(std::iter::once((&pool.end, &0))) {
                for (from, to, prot) in inner.by_rights(cursor, s, prot) {
                    if let Some(error) = pool.map_into(uc, from, to, prot) {
                        refused.push((Step::Map, from, to - from, error));
                    }
                }
                cursor = s + n;
            }
        }
        for (&start, mapping) in &inner.mappings {
            if pool_memory.as_ref().is_some_and(|p| Arc::ptr_eq(p, &mapping.memory)) {
                continue;
            }
            for (from, to, prot) in inner.by_rights(start, start + mapping.size, prot) {
                let pointer = mapping.memory.pointer(mapping.offset + (from - start) as usize) as *mut std::ffi::c_void;
                // SAFETY: as in `sync`.
                if let Err(error) = unsafe { uc.mem_map_ptr(from, to - from, prot, pointer) } {
                    refused.push((Step::Map, from, to - from, error));
                }
            }
        }
        drop(batch);
        inner.next_cpu += 1;
        let id = inner.next_cpu;
        let end = inner.end();
        for (step, start, size, error) in refused {
            inner.trail_note(uc, id, Event::own(step, start, size, end, Some(error)));
        }
        inner.cpus.insert(id, end);
        Cursor(id)
    }

    /// A CPU that is gone.
    pub fn detach(&self, cursor: Cursor) {
        let mut inner = self.lock();
        inner.cpus.remove(&cursor.0);
        inner.engines.remove(&cursor.0);
        inner.trail.forget(cursor.0);
        inner.trim();
    }

    /// Keep data from running as code (DEP), before anything is mapped.
    pub fn keep_data_from_running(&self) {
        self.lock().dep = true;
    }

    pub fn keeps_data_from_running(&self) -> bool {
        self.lock().dep
    }

    /// Stop or start keeping data from running while the process runs
    /// (its SetProcessDEPPolicy), from this CPU. Only where the CPUs have
    /// the TLB fill hook, that is where DEP was on when they were made:
    /// false otherwise (`hook_data_from_running` adds it).
    /// Off, every page may run code; on again, code runs where the
    /// subsystem says it may, asked page by page as at the start.
    pub fn set_keep_data_from_running(&self, uc: &mut Unicorn<'_, ()>, cursor: &mut Cursor, on: bool) -> bool {
        self.sync(uc, cursor);
        let mut inner = self.lock();
        if !inner.dep_hooked {
            return false;
        }
        if inner.dep == on {
            return true;
        }
        inner.set_dep(on);
        inner.push(cursor.0, Change::Execute);
        drop(inner);
        self.bump();
        let _ = uc.ctl_flush_tlb();
        self.barrier(cursor.0);
        true
    }

    /// Whether the CPUs have the TLB fill hook (`install_dep`).
    pub fn dep_hooked(&self) -> bool {
        self.lock().dep_hooked
    }

    /// Start keeping data from running in a process whose CPUs have no
    /// TLB fill hook (DEP was off when they were made; an old 32-bit
    /// program's SetProcessDEPPolicy(PROCESS_DEP_ENABLE)), from this CPU:
    /// it gets the hook now, and code runs where the subsystem says it
    /// may, asked page by page as at the start. Only where this CPU is the
    /// process's only one (a hook cannot be added to another CPU from
    /// here): None otherwise. The slot is `install_dep`'s.
    pub fn hook_data_from_running(
        self: &Arc<Self>,
        uc: &mut Unicorn<'_, ()>,
        cursor: &mut Cursor,
    ) -> Result<Option<Arc<std::sync::atomic::AtomicU64>>, unicorn_engine::uc_error> {
        self.sync(uc, cursor);
        {
            let mut inner = self.lock();
            if inner.dep_hooked || inner.cpus.keys().any(|&id| id != cursor.0) {
                return Ok(None);
            }
            inner.set_dep(true);
            inner.push(cursor.0, Change::Execute);
        }
        self.bump();
        let slot = match self.install_dep(uc) {
            Ok(slot) => slot,
            Err(error) => {
                // No hook: data still runs, as the record says again.
                let mut inner = self.lock();
                inner.set_dep(false);
                inner.dep_hooked = false;
                drop(inner);
                self.bump();
                return Err(error);
            }
        };
        // Translations cached before (every page runnable) go.
        uc.ctl_flush_tlb()?;
        Ok(slot)
    }

    /// Whether code may run at `address` (as far as the record knows).
    pub fn may_execute(&self, address: u64) -> bool {
        let inner = self.lock();
        !inner.dep || inner.executable.range(..=address).next_back().is_some_and(|(_, &end)| address < end)
    }

    /// Code in [start, end) was written (FlushInstructionCache): this
    /// CPU's translations of it go at once, the other CPUs' when they next
    /// enter the system, as a thread on another processor sees new code
    /// after its next serializing instruction.
    ///
    /// A CPU notices code its own thread stores, through the address it
    /// runs at or another mapping of the same memory (CoreCLR's W^X double
    /// mapping, #171, #2739, `other_mapping_tests`), but not what another
    /// CPU stores, nor what the system writes for the program (`mem_write`).
    pub fn flush_code(&self, uc: &mut Unicorn<'_, ()>, cursor: &mut Cursor, start: u64, end: u64) {
        self.sync(uc, cursor);
        remove_translations(uc, start, end);
        let mut inner = self.lock();
        if inner.cpus.len() > 1 {
            inner.push(cursor.0, Change::Code { start, end });
        }
    }

    /// Let code run in [start, end), in this CPU at once and in the others
    /// as they next need it.
    pub fn allow_execute(&self, uc: &mut Unicorn<'_, ()>, cursor: &mut Cursor, start: u64, end: u64) -> bool {
        self.sync(uc, cursor);
        let mut inner = self.lock();
        inner.take_executable(start, end);
        inner.executable.insert(start, end);
        inner.push(cursor.0, Change::Execute);
        self.bump();
        drop(inner);
        uc.ctl_flush_tlb().is_ok()
    }

    /// How many times where code may run changed.
    pub fn generation(&self) -> u64 {
        self.generation.load(std::sync::atomic::Ordering::SeqCst)
    }

    fn bump(&self) {
        self.generation.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    }

    /// Make this CPU's TLB say which pages may run code (DEP): its fill
    /// hook maps every page at its own address, readable and writable,
    /// and runnable in the executable ranges only. A fetch from any other
    /// page stops the CPU (UC_ERR_EXCEPTION) with the address in the
    /// returned slot (`NO_FETCH` when there is none).
    pub fn install_dep(self: &Arc<Self>, uc: &mut Unicorn<'_, ()>) -> Result<Option<Arc<std::sync::atomic::AtomicU64>>, unicorn_engine::uc_error> {
        use std::sync::atomic::{AtomicU64, Ordering};
        {
            // A CPU made while DEP is off for a while (SetProcessDEPPolicy)
            // gets the hook too, so that DEP can come back on.
            let mut inner = self.lock();
            if !inner.dep && !inner.dep_hooked {
                return Ok(None);
            }
            inner.dep_hooked = true;
        }
        uc.ctl_set_tlb_type(unicorn_engine::TlbType::VIRTUAL)?;
        let space = self.clone();
        let denied = Arc::new(AtomicU64::new(NO_FETCH));
        let slot = denied.clone();
        let mut copy: (u64, BTreeMap<u64, u64>) = (u64::MAX, BTreeMap::new());
        let trace = std::env::var_os("OTW_TRACE_TLB").is_some();
        uc.add_tlb_hook(0, u64::MAX, move |uc, address, access| {
            space.refresh_executable(&mut copy);
            let page = address & !0xFFF;
            let mut runs = copy.1.range(..=page).next_back().is_some_and(|(_, &end)| page < end);
            if !runs && access == unicorn_engine::MemType::FETCH {
                // Unicorn also looks at the page before a block it ends a
                // run at: only the block's own page (and the next, for an
                // instruction across) is the program's code.
                // The mode's own register: a 32-bit engine has no RIP, and
                // reading it prints Unicorn's deprecation warning (#361).
                let pc = uc.pc_read().unwrap_or(0);
                let block = pc & !0xFFF;
                if page != block && page != block + 0x1000 {
                    runs = true;
                }
            }
            if !runs && access == unicorn_engine::MemType::FETCH {
                slot.store(page, Ordering::SeqCst);
            }
            if trace {
                eprintln!("[dep] tlb {address:#x} {access:?} runs {runs} gen {} ranges {}", copy.0, copy.1.len());
            }
            // Unicorn passes `address` pre-masked with `TARGET_PAGE_MASK`
            // (4 KiB on x86, 1 KiB on ARM64), so `paddr` must keep `address`
            // rather than 4 KiB `page` to preserve 1:1 sub-page identity.
            Some(unicorn_engine::TlbEntry { paddr: address, perms: if runs { EXECUTE } else { DATA } })
        })?;
        Ok(Some(denied))
    }

    /// Code may no longer run in [start, start + size) (its protection
    /// changed): no CPU goes on running it.
    pub fn forbid_execute(&self, uc: &mut Unicorn<'_, ()>, cursor: &mut Cursor, start: u64, size: u64) {
        self.sync(uc, cursor);
        let mut inner = self.lock();
        let revoked = inner.take_executable(start & !0xFFF, (start + size + 0xFFF) & !0xFFF);
        if !revoked.is_empty() {
            inner.push(cursor.0, Change::Execute);
            // The program is changing its code's protection, a JIT about
            // to write it or done writing it: every CPU drops what it
            // translated there (#522). An x86 JIT need not call
            // FlushInstructionCache, and another CPU's write does not
            // reach this CPU's translations; a TLB flush leaves them, and
            // the blocks chained to them, in place.
            for &(start, end) in &revoked {
                inner.push(cursor.0, Change::Code { start, end });
            }
        }
        drop(inner);
        if !revoked.is_empty() {
            self.bump();
            let _ = uc.ctl_flush_tlb();
            for &(start, end) in &revoked {
                remove_translations(uc, start, end);
            }
            self.barrier(cursor.0);
        }
    }

    /// What the program may do in the mapped pages of [start, start +
    /// size) (#1408), in this CPU at once and in the others before they
    /// run on: a read-only page's write, or a no-access page's access, is
    /// Unicorn's protection fault there (the program's access violation),
    /// the interpreter's too (it goes by the regions' rights). OTW's own
    /// writes go on (`uc.mem_write` and the host memory ignore them).
    pub fn set_access(&self, uc: &mut Unicorn<'_, ()>, cursor: &mut Cursor, start: u64, size: u64, access: crate::memory::PageAccess) -> bool {
        use crate::memory::PageAccess;
        let (start, end) = (start & !0xFFF, start.saturating_add(size).saturating_add(0xFFF) & !0xFFF);
        if end <= start {
            return true;
        }
        self.sync(uc, cursor);
        let mut inner = self.lock();
        let prot = match access {
            PageAccess::ReadWrite => None,
            PageAccess::ReadOnly => Some(Prot::READ.0 | Prot::EXEC.0),
            PageAccess::NoAccess => Some(Prot::NONE.0),
        };
        let before = inner.restrict(start, end, prot);
        let pieces = if prot.is_some() { vec![(start, end)] } else { before };
        if pieces.is_empty() {
            return true;
        }
        let bits = prot.unwrap_or(Prot::ALL.0);
        for &(s, e) in &pieces {
            let error = protect_mapped(uc, s, e, bits);
            let number = inner.end();
            inner.trail_note(uc, cursor.0, Event::own(Step::Protect, s, e - s, number, error));
            inner.push(cursor.0, Change::Protect { start: s, end: e, prot: bits });
        }
        drop(inner);
        let _ = uc.ctl_flush_tlb();
        self.barrier(cursor.0);
        true
    }

    /// Whether `address` is mapped in the record (perhaps not yet in a CPU
    /// that has not synced).
    pub fn contains(&self, address: u64) -> bool {
        let inner = self.lock();
        inner.mappings.range(..=address).next_back().is_some_and(|(&s, m)| address < s + m.size)
    }

    /// Compare and exchange the 32-bit value at `va` in the host memory
    /// behind it, as one host atomic (`lock cmpxchg` on another CPU sees it
    /// whole, #395): `Ok` with the old value, `Err` with the value found.
    /// None when `va` is not aligned or not mapped.
    pub fn compare_exchange_u32(&self, va: u64, current: u32, new: u32) -> Option<Result<u32, u32>> {
        if va % 4 != 0 {
            return None;
        }
        let (memory, offset) = {
            let inner = self.lock();
            let (&start, mapping) = inner.mappings.range(..=va).next_back()?;
            if va + 4 > start + mapping.size {
                return None;
            }
            (mapping.memory.clone(), mapping.offset + (va - start) as usize)
        };
        if offset + 4 > memory.len() || (memory.pointer(offset) as usize) % 4 != 0 {
            return None;
        }
        // SAFETY: four aligned bytes inside the mapping's memory, kept
        // alive by `memory`; CPUs change them with host atomics too.
        let value = unsafe { std::sync::atomic::AtomicU32::from_ptr(memory.pointer(offset) as *mut u32) };
        Some(value.compare_exchange(current, new, std::sync::atomic::Ordering::SeqCst, std::sync::atomic::Ordering::SeqCst))
    }
}

/// Give the regions of `uc` in [start, end) the rights `prot` (bits of
/// `Prot`), the parts not mapped skipped. The map is rendered once,
/// however many regions there are and however they are cut (#2860).
fn protect_mapped(uc: &mut Unicorn<'_, ()>, start: u64, end: u64, prot: u32) -> Option<unicorn_engine::uc_error> {
    let _batch = Batch::begin(uc);
    let regions: Vec<(u64, u64)> = uc.mem_regions().unwrap_or_default().iter().map(|r| (r.begin, r.end)).collect();
    let mut refused = None;
    for (begin, last) in regions {
        let (from, to) = (begin.max(start), last.saturating_add(1).min(end));
        if from < to {
            refused = refused.or(uc.mem_protect(from, to - from, Prot(prot)).err());
        }
    }
    refused
}

/// Drop a CPU's translations of the code in [start, end): all of them
/// for an empty or huge range (FlushInstructionCache(NULL, 0) means the
/// whole process). Unicorn drops them region by region, whatever the
/// CPU's TLB says of the pages (OTW.md, #522).
pub fn remove_translations(uc: &mut Unicorn<'_, ()>, start: u64, end: u64) {
    if end <= start || end - start > 0x100_0000 {
        let _ = uc.ctl_flush_tb();
    } else {
        let _ = uc.ctl_remove_cache(start, end);
    }
}

#[cfg(test)]
#[path = "space/render_tests.rs"]
mod render_tests;

#[cfg(test)]
#[path = "space/other_mapping_tests.rs"]
mod other_mapping_tests;

#[cfg(test)]
mod tests {
    use super::*;

    /// Run the code at `at` up to the next page (where Unicorn's stop
    /// address does not touch its translation); what it put in EAX.
    fn run_eax(uc: &mut Unicorn<'_, ()>, at: u64) -> u64 {
        uc.emu_start(at, at + 0x1000, 0, 0).unwrap();
        uc.reg_read(unicorn_engine::RegisterX86::RAX).unwrap()
    }

    /// `mov eax, value; jmp` to the next page.
    fn mov_eax(value: u8) -> [u8; 10] {
        [0xB8, value, 0, 0, 0, 0xE9, 0xF6, 0x0F, 0, 0]
    }

    /// Memory mapped twice, read-write at one address and run at another
    /// (CoreCLR's W^X double mapping): code written through the first runs
    /// through the second once the program flushes the instruction cache.
    #[test]
    fn code_written_through_another_mapping_runs_after_flush_code() {
        use unicorn_engine::{Arch, Mode};
        const RX: u64 = 0x40_0000;
        const RW: u64 = 0x80_0000;
        let space = AddressSpace::new();
        let mut uc = Unicorn::new(Arch::X86, Mode::MODE_64).unwrap();
        let mut cursor = space.attach(&mut uc);
        let memory = SharedMemory::new(0x2000).unwrap();
        assert!(space.map_memory(&mut uc, &mut cursor, RX, 0x2000, memory.clone(), 0));
        assert!(space.map_memory(&mut uc, &mut cursor, RW, 0x2000, memory, 0));
        uc.mem_write(RW, &mov_eax(1)).unwrap(); // mov eax, 1
        assert_eq!(run_eax(&mut uc, RX), 1);
        uc.mem_write(RW, &mov_eax(2)).unwrap(); // mov eax, 2
        assert_eq!(run_eax(&mut uc, RX), 1, "the old translation: the system wrote it, not the program");
        space.flush_code(&mut uc, &mut cursor, RX, RX + 10);
        assert_eq!(run_eax(&mut uc, RX), 2, "FlushInstructionCache: the new code runs");
        uc.mem_write(RW, &mov_eax(3)).unwrap();
        space.flush_code(&mut uc, &mut cursor, 0, 0);
        assert_eq!(run_eax(&mut uc, RX), 3, "the whole process's code (NULL, 0)");
    }

    /// #522: the same memory mapped at two addresses (a 64-bit program's
    /// reservation above 4 GiB and its window below, where SpiderMonkey's
    /// JIT code lives), in either order: code a store changes where it runs
    /// runs anew, as any self-modifying code does. Unicorn filed the
    /// translation under whichever mapping it found the host memory in
    /// first, and the store reached the other's: nothing dropped it.
    #[test]
    fn code_rewritten_where_it_runs_runs_anew_with_the_memory_mapped_twice() {
        use unicorn_engine::{Arch, Mode};
        const HIGH: u64 = 0x2_4000_0000;
        const LOW: u64 = 0x4000_0000;
        for high_first in [true, false] {
            let space = AddressSpace::new();
            let mut uc = Unicorn::new(Arch::X86, Mode::MODE_64).unwrap();
            let mut cursor = space.attach(&mut uc);
            let memory = SharedMemory::new(0x2000).unwrap();
            let order = if high_first { [HIGH, LOW] } else { [LOW, HIGH] };
            for at in order {
                assert!(space.map_memory(&mut uc, &mut cursor, at, 0x2000, memory.clone(), 0));
            }
            // `mov eax, 2; mov byte [rip-11], 3` (the immediate of the
            // `mov eax` before it), as a JIT patches its code.
            uc.mem_write(HIGH, &[0xB8, 2, 0, 0, 0, 0xC6, 0x05, 0xF5, 0xFF, 0xFF, 0xFF, 3, 0xE9, 0xEF, 0x0F, 0, 0]).unwrap();
            assert_eq!(run_eax(&mut uc, HIGH), 2);
            assert_eq!(run_eax(&mut uc, HIGH), 3, "the code its own store changed runs (mapped {} first)", if high_first { "there" } else { "below" });
        }
    }

    /// #522: as above, on a CPU that joins once the memory is mapped twice
    /// (a thread the program starts later): it maps the mappings in the
    /// order of their addresses, the window below first.
    #[test]
    fn code_rewritten_where_it_runs_runs_anew_on_a_cpu_that_joined_later() {
        use unicorn_engine::{Arch, Mode};
        const HIGH: u64 = 0x2_4000_0000;
        const LOW: u64 = 0x4000_0000;
        for size in [0x1000u64, 0x2000] {
            let space = AddressSpace::new();
            let mut first = Unicorn::new(Arch::X86, Mode::MODE_64).unwrap();
            let mut cursor = space.attach(&mut first);
            let memory = SharedMemory::new(size as usize).unwrap();
            for at in [HIGH, LOW] {
                assert!(space.map_memory(&mut first, &mut cursor, at, size, memory.clone(), 0));
            }
            let mut later = Unicorn::new(Arch::X86, Mode::MODE_64).unwrap();
            let _theirs = space.attach(&mut later);
            later.mem_write(HIGH, &[0xB8, 2, 0, 0, 0, 0xC6, 0x05, 0xF5, 0xFF, 0xFF, 0xFF, 3, 0xC3]).unwrap();
            // A `ret` ends it: the run stops at the return address it pops.
            later.reg_write(unicorn_engine::RegisterX86::RSP, HIGH + 0x800).unwrap();
            later.mem_write(HIGH + 0x800, &0x1234u64.to_le_bytes()).unwrap();
            later.emu_start(HIGH, 0x1234, 0, 0).unwrap();
            assert_eq!(later.reg_read(unicorn_engine::RegisterX86::RAX).unwrap(), 2);
            later.reg_write(unicorn_engine::RegisterX86::RSP, HIGH + 0x800).unwrap();
            later.emu_start(HIGH, 0x1234, 0, 0).unwrap();
            assert_eq!(later.reg_read(unicorn_engine::RegisterX86::RAX).unwrap(), 3, "the code its own store changed runs ({size:#x} mapped twice)");
        }
    }

    #[test]
    fn another_cpu_drops_its_translations_of_flushed_code_when_it_syncs() {
        use unicorn_engine::{Arch, Mode};
        const RX: u64 = 0x40_0000;
        const RW: u64 = 0x80_0000;
        let space = AddressSpace::new();
        let mut first = Unicorn::new(Arch::X86, Mode::MODE_64).unwrap();
        let mut second = Unicorn::new(Arch::X86, Mode::MODE_64).unwrap();
        let mut cursor = space.attach(&mut first);
        let mut other = space.attach(&mut second);
        let memory = SharedMemory::new(0x2000).unwrap();
        assert!(space.map_memory(&mut first, &mut cursor, RX, 0x2000, memory.clone(), 0));
        assert!(space.map_memory(&mut first, &mut cursor, RW, 0x2000, memory, 0));
        space.sync(&mut second, &mut other);
        first.mem_write(RW, &mov_eax(1)).unwrap();
        assert_eq!(run_eax(&mut second, RX), 1);
        first.mem_write(RW, &mov_eax(2)).unwrap();
        space.flush_code(&mut first, &mut cursor, RX, RX + 10);
        assert_eq!(run_eax(&mut second, RX), 1, "not yet: the other CPU has not entered the system");
        space.sync(&mut second, &mut other);
        assert_eq!(run_eax(&mut second, RX), 2);
    }

    /// #522: code flushed across two regions next to each other, whose
    /// memory Unicorn keeps apart (another region's in between): the
    /// second region's rewritten code runs, not its old translation.
    #[test]
    fn flushed_code_across_two_regions_runs_anew_in_both() {
        use unicorn_engine::{Arch, Mode};
        const RX: u64 = 0x40_0000;
        const RW: u64 = 0x80_0000;
        let space = AddressSpace::new();
        let mut uc = Unicorn::new(Arch::X86, Mode::MODE_64).unwrap();
        let mut cursor = space.attach(&mut uc);
        let first = SharedMemory::new(0x1000).unwrap();
        let between = SharedMemory::new(0x1000).unwrap();
        let second = SharedMemory::new(0x1000).unwrap();
        assert!(space.map_memory(&mut uc, &mut cursor, RX, 0x1000, first, 0));
        assert!(space.map_memory(&mut uc, &mut cursor, 0x100_0000, 0x1000, between, 0));
        assert!(space.map_memory(&mut uc, &mut cursor, RX + 0x1000, 0x1000, second.clone(), 0));
        assert!(space.map_memory(&mut uc, &mut cursor, RW, 0x1000, second, 0));
        uc.mem_write(RW, &mov_eax(1)).unwrap();
        assert_eq!(run_eax(&mut uc, RX + 0x1000), 1);
        uc.mem_write(RW, &mov_eax(2)).unwrap();
        space.flush_code(&mut uc, &mut cursor, RX + 0x800, RX + 0x1010);
        assert_eq!(run_eax(&mut uc, RX + 0x1000), 2, "the second region's new code runs");
    }

    /// #522: a JIT rewrites its code while the pages are not executable
    /// (W^X) and flushes then, the CPU stopped in that code: the flush
    /// reaches the translations though the TLB would not let the page be
    /// fetched, and the new code runs once it is executable again.
    #[test]
    fn code_flushed_while_not_executable_runs_anew() {
        use unicorn_engine::{Arch, Mode};
        const RX: u64 = 0x40_0000;
        const RW: u64 = 0x80_0000;
        let space = Arc::new(AddressSpace::new());
        space.keep_data_from_running();
        let mut uc = Unicorn::new(Arch::X86, Mode::MODE_64).unwrap();
        assert!(space.install_dep(&mut uc).unwrap().is_some());
        let mut cursor = space.attach(&mut uc);
        let memory = SharedMemory::new(0x2000).unwrap();
        assert!(space.map_memory(&mut uc, &mut cursor, RX, 0x2000, memory.clone(), 0));
        assert!(space.map_memory(&mut uc, &mut cursor, RW, 0x2000, memory, 0));
        assert!(space.allow_execute(&mut uc, &mut cursor, RX, RX + 0x2000));
        uc.mem_write(RW, &mov_eax(1)).unwrap();
        assert_eq!(run_eax(&mut uc, RX), 1);
        space.forbid_execute(&mut uc, &mut cursor, RX, 0x2000);
        // Stopped in that code: the TLB hook lets no probe of its page by.
        uc.reg_write(unicorn_engine::RegisterX86::RIP, RX).unwrap();
        uc.mem_write(RW, &mov_eax(2)).unwrap();
        space.flush_code(&mut uc, &mut cursor, RX, RX + 10);
        assert!(space.allow_execute(&mut uc, &mut cursor, RX, RX + 0x2000));
        assert_eq!(run_eax(&mut uc, RX), 2, "the code written meanwhile runs");
    }

    /// #522: a JIT on one CPU makes its code writable, rewrites it and
    /// makes it executable again, without FlushInstructionCache (x86 does
    /// not need it): another CPU that ran the old code runs the new.
    #[test]
    fn code_another_cpu_rewrote_behind_a_protection_change_runs_anew() {
        use unicorn_engine::{Arch, Mode};
        const RX: u64 = 0x40_0000;
        let space = Arc::new(AddressSpace::new());
        space.keep_data_from_running();
        let mut jit = Unicorn::new(Arch::X86, Mode::MODE_64).unwrap();
        let mut other = Unicorn::new(Arch::X86, Mode::MODE_64).unwrap();
        assert!(space.install_dep(&mut jit).unwrap().is_some());
        assert!(space.install_dep(&mut other).unwrap().is_some());
        let mut cursor = space.attach(&mut jit);
        let mut theirs = space.attach(&mut other);
        assert!(space.map(&mut jit, &mut cursor, RX, 0x2000));
        assert!(space.allow_execute(&mut jit, &mut cursor, RX, RX + 0x2000));
        jit.mem_write(RX, &mov_eax(1)).unwrap();
        space.sync(&mut other, &mut theirs);
        assert_eq!(run_eax(&mut other, RX), 1);
        // VirtualProtect(RW), the write, VirtualProtect(RX).
        space.forbid_execute(&mut jit, &mut cursor, RX, 0x2000);
        jit.mem_write(RX, &mov_eax(2)).unwrap();
        space.forbid_execute(&mut jit, &mut cursor, RX, 0x2000);
        assert!(space.allow_execute(&mut jit, &mut cursor, RX, RX + 0x2000));
        space.sync(&mut other, &mut theirs);
        assert_eq!(run_eax(&mut other, RX), 2, "the other CPU runs the rewritten code");
    }

    /// #522: a JIT's code in the pool (a 64-bit process's memory below
    /// 4 GiB) given back and the address given out again: code another CPU
    /// writes there runs anew on a CPU that ran the old code. Giving pool
    /// memory back is bookkeeping (the memory stays mapped in every CPU),
    /// so nothing else drops that CPU's translations of it.
    #[test]
    fn code_at_pool_memory_given_back_and_out_again_runs_anew_on_another_cpu() {
        use unicorn_engine::{Arch, Mode};
        const POOL: u64 = 0x1000_0000;
        const RX: u64 = POOL + 0x10_0000;
        let space = Arc::new(AddressSpace::new());
        space.keep_data_from_running();
        let mut jit = Unicorn::new(Arch::X86, Mode::MODE_64).unwrap();
        let mut other = Unicorn::new(Arch::X86, Mode::MODE_64).unwrap();
        assert!(space.install_dep(&mut jit).unwrap().is_some());
        assert!(space.install_dep(&mut other).unwrap().is_some());
        let mut cursor = space.attach(&mut jit);
        assert!(space.set_pool(&mut jit, POOL, POOL + (64 << 20)));
        let mut theirs = space.attach(&mut other);
        assert!(space.map(&mut jit, &mut cursor, RX, 0x2000));
        jit.mem_write(RX, &mov_eax(1)).unwrap();
        assert!(space.allow_execute(&mut jit, &mut cursor, RX, RX + 0x2000));
        space.sync(&mut other, &mut theirs);
        assert_eq!(run_eax(&mut other, RX), 1);
        // VirtualFree(MEM_RELEASE), VirtualAlloc of the same address
        // (read-write), the new code, VirtualProtect(RX).
        assert!(space.unmap(&mut jit, &mut cursor, RX, 0x2000));
        assert!(space.map(&mut jit, &mut cursor, RX, 0x2000));
        space.forbid_execute(&mut jit, &mut cursor, RX, 0x2000);
        jit.mem_write(RX, &mov_eax(2)).unwrap();
        space.forbid_execute(&mut jit, &mut cursor, RX, 0x2000);
        assert!(space.allow_execute(&mut jit, &mut cursor, RX, RX + 0x2000));
        space.sync(&mut other, &mut theirs);
        assert_eq!(run_eax(&mut other, RX), 2, "the other CPU runs the new code");
    }

    #[test]
    fn executable_ranges_are_cut_where_code_may_no_longer_run() {
        let mut inner = Inner::default();
        inner.dep = true;
        inner.executable.insert(0x1000, 0x5000);
        inner.executable.insert(0x8000, 0x9000);
        // VirtualProtect(RW) of a page inside the first range.
        assert_eq!(inner.take_executable(0x2000, 0x3000), vec![(0x2000, 0x3000)]);
        assert_eq!(inner.executable, BTreeMap::from([(0x1000, 0x2000), (0x3000, 0x5000), (0x8000, 0x9000)]));
        // Freed memory across ranges and a gap.
        assert_eq!(inner.take_executable(0x4000, 0x8800), vec![(0x4000, 0x5000), (0x8000, 0x8800)]);
        assert_eq!(inner.executable, BTreeMap::from([(0x1000, 0x2000), (0x3000, 0x4000), (0x8800, 0x9000)]));
        // Nothing there.
        assert!(inner.take_executable(0xA000, 0xB000).is_empty());
    }

    #[test]
    fn a_tlb_fill_inside_a_change_keeps_its_copy_rather_than_wait() {
        // Unicorn fills the TLB from inside mem_unmap, while this thread
        // holds the record: waiting for it there never ended.
        let space = AddressSpace::new();
        space.keep_data_from_running();
        let mut copy = (u64::MAX, BTreeMap::new());
        {
            let mut held = space.lock();
            held.executable.insert(0x1000, 0x2000);
            space.bump();
            space.refresh_executable(&mut copy);
            assert_eq!(copy.0, u64::MAX, "kept while this thread holds the record");
        }
        space.refresh_executable(&mut copy);
        assert_eq!(copy, (space.generation(), BTreeMap::from([(0x1000, 0x2000)])));
        // Another thread holding it is waited for.
        let other = space.clone();
        let held = std::sync::Arc::new(std::sync::Barrier::new(2));
        let barrier = held.clone();
        let thread = std::thread::spawn(move || {
            let mut inner = other.lock();
            barrier.wait();
            std::thread::sleep(std::time::Duration::from_millis(50));
            inner.executable.insert(0x3000, 0x4000);
            other.bump();
        });
        held.wait();
        space.bump();
        let mut copy = (0, BTreeMap::new());
        space.refresh_executable(&mut copy);
        thread.join().unwrap();
        assert!(copy.1.contains_key(&0x3000), "taken after the other thread let go");
    }

    #[test]
    fn without_dep_code_runs_everywhere() {
        let space = AddressSpace::new();
        assert!(space.may_execute(0x1234));
        space.keep_data_from_running();
        assert!(space.keeps_data_from_running());
        assert!(!space.may_execute(0x1234));
        space.lock().executable.insert(0x1000, 0x2000);
        assert!(space.may_execute(0x1234));
        assert!(!space.may_execute(0x2000));
    }

    #[test]
    fn dep_turned_off_lets_every_page_run_and_on_again_none_until_asked() {
        // SetProcessDEPPolicy(0) under OptOut, then (PROCESS_DEP_ENABLE).
        let mut inner = Inner::default();
        inner.dep = true;
        inner.executable.insert(0x1000, 0x2000);
        inner.set_dep(false);
        assert!(!inner.dep);
        // The TLB hook reads the ranges only: everything is in one.
        assert_eq!(inner.executable, BTreeMap::from([(0, u64::MAX)]));
        inner.set_dep(true);
        assert!(inner.dep && inner.executable.is_empty(), "code runs where the subsystem lets it, page by page");
    }

    #[test]
    fn dep_turned_on_mid_run_hooks_the_only_cpu_and_stops_data() {
        // An old 32-bit program, DEP off at the start: its CPU has no TLB
        // hook, then SetProcessDEPPolicy(PROCESS_DEP_ENABLE) (#132).
        use unicorn_engine::{Arch, Mode};
        let space = AddressSpace::new();
        let mut uc = Unicorn::new(Arch::X86, Mode::MODE_32).unwrap();
        assert!(space.install_dep(&mut uc).unwrap().is_none(), "no hook while DEP is off");
        let mut cursor = space.attach(&mut uc);
        assert!(space.map(&mut uc, &mut cursor, 0x10000, 0x1000));
        uc.mem_write(0x10000, &[0x90, 0x90]).unwrap();
        uc.emu_start(0x10000, 0x10002, 0, 0).expect("data runs while DEP is off");
        assert!(!space.set_keep_data_from_running(&mut uc, &mut cursor, true), "no hook to turn it on with");
        let slot = space.hook_data_from_running(&mut uc, &mut cursor).unwrap().expect("the only CPU gets the hook");
        assert!(space.dep_hooked() && space.keeps_data_from_running());
        assert_eq!(uc.emu_start(0x10000, 0x10002, 0, 0), Err(unicorn_engine::uc_error::EXCEPTION), "the data page is stopped");
        assert_eq!(slot.load(std::sync::atomic::Ordering::SeqCst), 0x10000);
        // Code runs where the subsystem lets it, as at the start.
        assert!(space.allow_execute(&mut uc, &mut cursor, 0x10000, 0x11000));
        uc.emu_start(0x10000, 0x10002, 0, 0).expect("allowed page runs");
        // Off and on again goes through the hook it now has.
        assert!(space.set_keep_data_from_running(&mut uc, &mut cursor, false));
        assert!(space.set_keep_data_from_running(&mut uc, &mut cursor, true));
        assert!(space.hook_data_from_running(&mut uc, &mut cursor).unwrap().is_none(), "hooked once");
    }

    #[test]
    fn dep_is_not_hooked_mid_run_with_another_cpu_attached() {
        use unicorn_engine::{Arch, Mode};
        let space = AddressSpace::new();
        let mut first = Unicorn::new(Arch::X86, Mode::MODE_32).unwrap();
        let mut second = Unicorn::new(Arch::X86, Mode::MODE_32).unwrap();
        let mut cursor = space.attach(&mut first);
        let _other = space.attach(&mut second);
        assert!(space.hook_data_from_running(&mut first, &mut cursor).unwrap().is_none());
        assert!(!space.keeps_data_from_running() && !space.dep_hooked(), "the record still says data runs");
    }

    #[test]
    fn a_compare_exchange_changes_the_memory_every_cpu_maps() {
        // #395: the subsystem's InterlockedIncrement and critical sections
        // (compare_exchange_u32) change a 32-bit program's memory while its
        // other threads run on CPUs of their own: one host atomic on the
        // memory both CPUs map, which a guest's `lock` instruction sees.
        use unicorn_engine::{Arch, Mode};
        let space = AddressSpace::new();
        let mut first = Unicorn::new(Arch::X86, Mode::MODE_32).unwrap();
        let mut second = Unicorn::new(Arch::X86, Mode::MODE_32).unwrap();
        let mut cursor = space.attach(&mut first);
        let mut other = space.attach(&mut second);
        assert!(space.map(&mut first, &mut cursor, 0x40_0000, 0x2000));
        space.sync(&mut second, &mut other);
        second.mem_write(0x40_1004, &5u32.to_le_bytes()).unwrap();
        assert_eq!(space.compare_exchange_u32(0x40_1004, 5, 6), Some(Ok(5)));
        assert_eq!(space.compare_exchange_u32(0x40_1004, 5, 7), Some(Err(6)), "the value found");
        let mut seen = [0u8; 4];
        second.mem_read(0x40_1004, &mut seen).unwrap();
        assert_eq!(u32::from_le_bytes(seen), 6, "the other CPU sees the change");
        assert_eq!(space.compare_exchange_u32(0x40_1006, 0, 1), None, "not aligned");
        assert_eq!(space.compare_exchange_u32(0x40_2000, 0, 1), None, "not mapped");
        assert_eq!(space.compare_exchange_u32(0x40_1ffc, 0, 1), Some(Ok(0)), "the last word of the mapping");
    }

    /// Regions of `uc` inside `[start, end)`: their sizes, and the bytes
    /// they cover.
    fn regions_in(uc: &Unicorn<'_, ()>, start: u64, end: u64) -> (u64, u64) {
        let regions = uc.mem_regions().unwrap();
        let inside: Vec<_> = regions.iter().filter(|r| r.begin >= start && r.end < end).collect();
        (inside.iter().map(|r| r.end + 1 - r.begin).max().unwrap_or(0), inside.iter().map(|r| r.end + 1 - r.begin).sum())
    }

    /// #491: a 64-bit process's pool (3 GiB) is mapped into every CPU as
    /// 64 MiB regions. Unicorn cuts a view out of a region by unmapping
    /// all of it and flushing it page by page: one 3 GiB region made each
    /// cut cost about 40 ms on every CPU, and with a CPU per thread
    /// (OTW_PARALLEL_THREADS=1) ILSpy's start, CoreCLR mapping views of
    /// its code, held the process's lock for minutes.
    #[test]
    fn the_pool_is_mapped_in_small_regions_so_a_view_cut_from_it_is_cheap() {
        use unicorn_engine::{Arch, Mode};
        assert_eq!(pool_regions(0x4000_0000, 0x4000_0000).count(), 0);
        assert_eq!(
            pool_regions(0x43FF_0000, 0x4800_8000).collect::<Vec<_>>(),
            [(0x43FF_0000, 0x1_0000), (0x4400_0000, POOL_REGION), (0x4800_0000, 0x8000)]
        );
        // Six pieces (the runner's pool is 3 GiB: a Windows host, where the
        // pool is a zeroed allocation and not reserved lazily, refused that
        // much beside the other tests running at once, #601).
        const START: u64 = 0x4000_0000;
        const END: u64 = 0x5800_0000;
        let space = AddressSpace::new();
        let mut first = Unicorn::new(Arch::X86, Mode::MODE_64).unwrap();
        let mut second = Unicorn::new(Arch::X86, Mode::MODE_64).unwrap();
        let mut cursor = space.attach(&mut first);
        assert!(space.set_pool(&mut first, START, END));
        let mut other = space.attach(&mut second);
        for uc in [&first, &second] {
            assert_eq!(regions_in(uc, START, END), (POOL_REGION, END - START), "the whole pool, in pieces");
        }
        // A view across a piece's end, cut out of the pool in both CPUs.
        const VIEW: u64 = 0x53FF_8000;
        let memory = SharedMemory::new(0x1_0000).unwrap();
        assert!(space.map_memory(&mut first, &mut cursor, VIEW, 0x1_0000, memory, 0));
        first.mem_write(VIEW + 0x7FFC, b"view").unwrap();
        space.sync(&mut second, &mut other);
        let mut seen = [0u8; 4];
        second.mem_read(VIEW + 0x7FFC, &mut seen).unwrap();
        assert_eq!(&seen, b"view", "the other CPU sees the view");
        for uc in [&first, &second] {
            assert!(regions_in(uc, START, END).0 <= POOL_REGION);
        }
        // Unmapped again: the pool fills the hole, in pieces as well.
        assert!(space.unmap(&mut first, &mut cursor, VIEW, 0x1_0000));
        space.sync(&mut second, &mut other);
        for uc in [&first, &second] {
            assert_eq!(regions_in(uc, START, END), (POOL_REGION, END - START));
            uc.mem_read(VIEW + 0x7FFC, &mut seen).unwrap();
            assert_eq!(seen, [0; 4], "the pool's own memory");
        }
    }

    /// #491: a CPU catching up on changes applies them without the record
    /// locked. Thirteen threads of ILSpy, waking from their waits, each
    /// applied a backlog of views under it while the thread mapping the
    /// next view waited for it.
    #[test]
    fn a_cpu_catching_up_leaves_the_record_to_the_others() {
        use unicorn_engine::{Arch, Mode};
        let space = AddressSpace::new();
        let mut first = Unicorn::new(Arch::X86, Mode::MODE_64).unwrap();
        let mut second = Unicorn::new(Arch::X86, Mode::MODE_64).unwrap();
        let mut cursor = space.attach(&mut first);
        let mut other = space.attach(&mut second);
        for i in 0..3u64 {
            assert!(space.map(&mut first, &mut cursor, 0x40_0000 + i * 0x1_0000, 0x1000));
        }
        let (told, heard) = std::sync::mpsc::channel();
        let looker = space.clone();
        *space.applying.lock().unwrap() = Some(Box::new(move || {
            // Another thread looks at the record in the middle of it, and
            // this one waits for the answer.
            let (answer, got) = std::sync::mpsc::channel();
            std::thread::spawn(move || {
                let _ = answer.send(looker.overlaps(0x40_0000, 0x1000));
            });
            let _ = told.send(got.recv_timeout(std::time::Duration::from_secs(5)).ok());
        }));
        space.sync(&mut second, &mut other);
        assert_eq!(heard.recv_timeout(std::time::Duration::from_secs(10)), Ok(Some(true)), "the record was free while the CPU caught up");
        let mut seen = [0u8; 1];
        second.mem_read(0x42_0000, &mut seen).unwrap();
        assert!(!space.overlaps(0x50_0000, 0x1000));
    }
    /// #498: what a view mapped in the pool and unmapped again costs each
    /// CPU does not grow with the regions mapped: one rendering of its
    /// memory map for the view mapped and one for it unmapped on the CPU
    /// doing it, one for a CPU catching up, however far behind it is, and
    /// one for a CPU joining, whatever is mapped. Unicorn rendered its map
    /// after every region added or removed (six times for such a view),
    /// and looked for a free RAM offset in the square of the regions: with
    /// the 950 regions of ILSpy that was 10 ms a view on each CPU and
    /// 0.1 s for each thread started, and with a CPU per thread
    /// (OTW_PARALLEL_THREADS=1) ILSpy ran five times slower than with its
    /// threads taking turns. The times are printed (`--nocapture`); what
    /// is pinned is the work counted.
    #[test]
    fn a_view_costs_each_cpu_the_same_work_however_many_regions_are_mapped() {
        use unicorn_engine::{Arch, Mode};
        const START: u64 = 0x4000_0000;
        const END: u64 = 0x5000_0000;
        const VIEWS: u64 = 20;
        let view = |i: u64| START + 0x100_0000 + (i % 8) * 0x4_0000;
        let mut counted = Vec::new();
        for regions in [50u64, 950] {
            let space = AddressSpace::new();
            let mut first = Unicorn::new(Arch::X86, Mode::MODE_64).unwrap();
            let mut second = Unicorn::new(Arch::X86, Mode::MODE_64).unwrap();
            let mut cursor = space.attach(&mut first);
            assert!(space.set_pool(&mut first, START, END));
            for i in 0..regions {
                let memory = SharedMemory::new(0x1_0000).unwrap();
                assert!(space.map_memory(&mut first, &mut cursor, 0x1_0000_0000 + i * 0x2_0000, 0x1_0000, memory, 0));
            }
            let before = map_work(&second).0;
            let started = std::time::Instant::now();
            let mut other = space.attach(&mut second);
            let attach = started.elapsed();
            let joining = map_work(&second).0 - before;
            let mapped = second.mem_regions().unwrap().len() as u64;
            // One view at a time, the other CPU catching up after each.
            let (mine, theirs) = (map_work(&first), map_work(&second));
            let (mut own_time, mut other_time) = (std::time::Duration::ZERO, std::time::Duration::ZERO);
            for i in 0..VIEWS {
                let memory = SharedMemory::new(0x1_0000).unwrap();
                let started = std::time::Instant::now();
                assert!(space.map_memory(&mut first, &mut cursor, view(i), 0x1_0000, memory, 0));
                assert!(space.unmap(&mut first, &mut cursor, view(i), 0x1_0000));
                own_time += started.elapsed();
                let started = std::time::Instant::now();
                space.sync(&mut second, &mut other);
                other_time += started.elapsed();
            }
            let own = ((map_work(&first).0 - mine.0) / VIEWS, (map_work(&first).1 - mine.1) / VIEWS);
            let each = ((map_work(&second).0 - theirs.0) / VIEWS, (map_work(&second).1 - theirs.1) / VIEWS);
            // And the other CPU behind by all of them.
            for i in 0..VIEWS {
                let memory = SharedMemory::new(0x1_0000).unwrap();
                assert!(space.map_memory(&mut first, &mut cursor, view(i), 0x1_0000, memory, 0));
                assert!(space.unmap(&mut first, &mut cursor, view(i), 0x1_0000));
            }
            let theirs = map_work(&second).0;
            let started = std::time::Instant::now();
            space.sync(&mut second, &mut other);
            let backlog_time = started.elapsed();
            let backlog = map_work(&second).0 - theirs;
            eprintln!(
                "{regions} regions ({mapped} in a CPU): a CPU joining {attach:?}; a view on its own CPU {:?}, on another one at a time {:?}, {VIEWS} at once {:?} each",
                own_time / VIEWS as u32,
                other_time / VIEWS as u32,
                backlog_time / VIEWS as u32
            );
            assert_eq!(joining, 1, "a CPU joining renders its map once ({regions} regions)");
            assert_eq!(own.0, 2, "the view mapped, the view unmapped ({regions} regions)");
            assert_eq!(each.0, 1, "a CPU catching up on a view renders once ({regions} regions)");
            assert_eq!(backlog, 1, "and once for {VIEWS} views ({regions} regions)");
            // Placing a region looks at each RAM block once: four regions a
            // view (the pool on either side of it, the view, the pool again).
            for steps in [own.1, each.1] {
                assert!(steps <= 4 * (mapped + 32), "{steps} RAM blocks looked at for a view with {mapped} regions");
            }
            counted.push((own.0, each.0, backlog));
            // The pool is whole again in both.
            for uc in [&first, &second] {
                let (largest, covered) = regions_in(uc, START, END);
                assert!(largest <= POOL_REGION);
                assert_eq!(covered, END - START);
            }
        }
        assert_eq!(counted[0], counted[1], "the same renderings with 50 regions as with 950");
    }

    /// #1068: each region mapped is a physical section of the engine's
    /// map (1000 regions: 1001 sections), and Unicorn's `phys_section_add`
    /// asserts fewer sections than its target page has bytes. An ARM64
    /// engine's pages were QEMU's 1 KiB: 1024 regions passed the limit
    /// (an assert compiled out in OTW's builds, guarding section numbers
    /// only non-RAM regions use; see vendor/unicorn-engine-sys/OTW.md).
    /// They are AArch64's and Windows' 4 KiB now, as x86's: 2000 regions
    /// stay well inside it.
    #[test]
    fn an_arm64_engine_holds_as_many_regions_as_an_x86_one() {
        use unicorn_engine::{Arch, Mode};
        const REGIONS: u64 = 2000;
        for (arch, mode) in [(Arch::ARM64, Mode::LITTLE_ENDIAN), (Arch::X86, Mode::MODE_64)] {
            let mut uc = Unicorn::new(arch, mode).unwrap();
            for i in 0..REGIONS {
                // (Apart, so that no two are one range of the view.)
                uc.mem_map(0x100_0000 + i * 0x2000, 0x1000, Prot::ALL).unwrap();
            }
            let (peak, limit) = map_sections(&uc);
            assert_eq!(limit, 4096, "{arch:?}");
            // The regions, and QEMU's one fixed section (unassigned).
            assert_eq!(peak as u64, REGIONS + 1, "{arch:?}");
            // The last regions still work through the CPU's TLB: code in
            // the last one loads from the one before.
            let (code, data) = (0x100_0000 + (REGIONS - 1) * 0x2000, 0x100_0000 + (REGIONS - 2) * 0x2000);
            uc.mem_write(data, &0x1122_3344_5566_7788u64.to_le_bytes()).unwrap();
            if arch == Arch::ARM64 {
                use unicorn_engine::RegisterARM64 as R;
                // ldr x1, [x2]
                uc.mem_write(code, &0xF940_0041u32.to_le_bytes()).unwrap();
                uc.reg_write(R::X2, data).unwrap();
                uc.emu_start(code, code + 4, 0, 1).unwrap();
                assert_eq!(uc.reg_read(R::X1).unwrap(), 0x1122_3344_5566_7788);
            } else {
                use unicorn_engine::RegisterX86 as R;
                // mov rax, [rdx]
                uc.mem_write(code, &[0x48, 0x8B, 0x02]).unwrap();
                uc.reg_write(R::RDX, data).unwrap();
                uc.emu_start(code, code + 3, 0, 1).unwrap();
                assert_eq!(uc.reg_read(R::RAX).unwrap(), 0x1122_3344_5566_7788);
            }
        }
    }

    /// #498: inside a batch the CPU's map is not rendered, and the changes
    /// take effect together as it ends: regions unmapped are gone, regions
    /// mapped hold their own memory, also where one took another's place,
    /// where a region was cut more than once, and in a batch inside another.
    #[test]
    fn a_batch_of_changes_renders_the_map_once_and_leaves_what_each_change_alone_would() {
        use unicorn_engine::{Arch, Mode};
        let mut uc = Unicorn::new(Arch::X86, Mode::MODE_64).unwrap();
        let memory = |fill: u8| {
            let memory = SharedMemory::new(0x10_0000).unwrap();
            // SAFETY: the memory's own bytes, nobody else has it yet.
            unsafe { std::ptr::write_bytes(memory.pointer(0), fill, 0x10_0000) };
            memory
        };
        let map = |uc: &mut Unicorn<'_, ()>, at: u64, size: u64, memory: &Arc<SharedMemory>, offset: usize| {
            // SAFETY: the memory outlives the engine (dropped after it below).
            unsafe { uc.mem_map_ptr(at, size, Prot::ALL, memory.pointer(offset) as *mut std::ffi::c_void) }.unwrap();
        };
        let byte = |uc: &Unicorn<'_, ()>, at: u64| {
            let mut seen = [0u8; 1];
            uc.mem_read(at, &mut seen).ok().map(|()| seen[0])
        };
        let (a, b, c, d) = (memory(0xA1), memory(0xB2), memory(0xC3), memory(0xD4));
        map(&mut uc, 0x10_0000, 0x10_0000, &a, 0);
        map(&mut uc, 0x30_0000, 0x10_0000, &b, 0);
        assert_eq!(byte(&uc, 0x10_0000), Some(0xA1));
        let before = map_work(&uc).0;
        {
            let _batch = Batch::begin(&mut uc);
            // A region cut twice (each cut unmaps what is left and maps
            // the parts again), a view put in one of the cuts...
            uc.mem_unmap(0x14_0000, 0x1_0000).unwrap();
            uc.mem_unmap(0x18_0000, 0x2_0000).unwrap();
            map(&mut uc, 0x18_0000, 0x1_0000, &c, 0);
            {
                // ...a region replaced by another, in a batch of its own...
                let _inner = Batch::begin(&mut uc);
                uc.mem_unmap(0x30_0000, 0x10_0000).unwrap();
                map(&mut uc, 0x30_0000, 0x8_0000, &d, 0);
            }
            assert_eq!(map_work(&uc).0, before, "the batch inside ends without a rendering");
            // ...and a region mapped and unmapped again within the batch.
            map(&mut uc, 0x50_0000, 0x1_0000, &c, 0);
            uc.mem_unmap(0x50_0000, 0x1_0000).unwrap();
            assert_eq!(map_work(&uc).0, before, "nothing is rendered inside a batch");
        }
        assert_eq!(map_work(&uc).0, before + 1, "one rendering for all of it");
        for (at, expected) in [
            (0x10_0000, Some(0xA1)),
            (0x13_FFFF, Some(0xA1)),
            (0x14_0000, None),
            (0x14_FFFF, None),
            (0x15_0000, Some(0xA1)),
            (0x17_FFFF, Some(0xA1)),
            (0x18_0000, Some(0xC3)),
            (0x18_FFFF, Some(0xC3)),
            (0x19_0000, None),
            (0x1A_0000, Some(0xA1)),
            (0x1F_FFFF, Some(0xA1)),
            (0x30_0000, Some(0xD4)),
            (0x37_FFFF, Some(0xD4)),
            (0x38_0000, None),
            (0x50_0000, None),
        ] {
            assert_eq!(byte(&uc, at), expected, "at {at:#x}");
        }
        // What the engine writes goes to the memory mapped there now.
        uc.mem_write(0x18_0000, &[7]).unwrap();
        uc.mem_write(0x1A_0000, &[8]).unwrap();
        // SAFETY: the memories' own bytes.
        unsafe {
            assert_eq!(*c.pointer(0), 7);
            assert_eq!(*a.pointer(0xA_0000), 8);
        }
        // Outside a batch each change renders as before.
        uc.mem_unmap(0x30_0000, 0x8_0000).unwrap();
        assert_eq!(map_work(&uc).0, before + 2);
        assert_eq!(byte(&uc, 0x30_0000), None);
        drop(uc);
    }

    /// #498: regions mapped once others were unmapped get RAM offsets of
    /// their own (Unicorn files a region's translations under its offset):
    /// each runs its own code, also where it took the offset of a region
    /// unmapped before, in the same batch or not.
    #[test]
    fn regions_mapped_after_others_were_unmapped_run_their_own_code() {
        use unicorn_engine::{Arch, Mode};
        const BASE: u64 = 0x100_0000;
        const STEP: u64 = 0x4_0000;
        let mut uc = Unicorn::new(Arch::X86, Mode::MODE_64).unwrap();
        // Regions of three sizes, each `mov eax, n` and a jump to its end.
        let size = |i: u64| [0x2000u64, 0x3000, 0x4000][(i % 3) as usize];
        let mut memories = Vec::new();
        let place = |uc: &mut Unicorn<'_, ()>, i: u64, value: u8, memories: &mut Vec<Arc<SharedMemory>>| {
            let memory = SharedMemory::new(size(i) as usize).unwrap();
            // SAFETY: the memory is kept until the engine is gone.
            unsafe { uc.mem_map_ptr(BASE + i * STEP, size(i), Prot::ALL, memory.pointer(0) as *mut std::ffi::c_void) }.unwrap();
            uc.mem_write(BASE + i * STEP, &mov_eax(value)).unwrap();
            memories.push(memory);
        };
        for i in 0..40 {
            place(&mut uc, i, i as u8, &mut memories);
        }
        for i in 0..40 {
            assert_eq!(run_eax(&mut uc, BASE + i * STEP), i);
        }
        // Every third goes, one by one and then in a batch; new regions of
        // other sizes take their places and more are added.
        for i in (0..20).step_by(3) {
            uc.mem_unmap(BASE + i * STEP, size(i)).unwrap();
        }
        {
            let _batch = Batch::begin(&mut uc);
            for i in (21..40).step_by(3) {
                uc.mem_unmap(BASE + i * STEP, size(i)).unwrap();
            }
            for i in (0..40).step_by(3).chain(40..50) {
                let memory = SharedMemory::new(size(i + 1) as usize).unwrap();
                // SAFETY: as above.
                unsafe { uc.mem_map_ptr(BASE + i * STEP, size(i + 1), Prot::ALL, memory.pointer(0) as *mut std::ffi::c_void) }.unwrap();
                memories.push(memory);
            }
        }
        for i in (0..40).step_by(3).chain(40..50) {
            uc.mem_write(BASE + i * STEP, &mov_eax(100 + i as u8)).unwrap();
        }
        for i in 0..50 {
            let expected = if i % 3 == 0 || i >= 40 { 100 + i } else { i };
            assert_eq!(run_eax(&mut uc, BASE + i * STEP), expected, "region {i}");
        }
        drop(uc);
        drop(memories);
    }

    /// #498: no two regions of a CPU share RAM offsets. Unicorn files a
    /// region's translations under its offsets, and a store drops the
    /// translations filed where it lands: two regions at the same offsets
    /// drop each other's translated code with every store. Unicorn packs
    /// the regions mapped before the first unmap end to end, and its
    /// search for a free offset afterwards took the space from an offset
    /// rounded up to 256 KiB to the next region starting at or after it
    /// for free, also where a region that started before it reached past
    /// it. ILSpy's views of the code it compiles got the offsets of DLLs
    /// so, and each method written had the DLL's code translated anew.
    #[test]
    fn no_two_regions_share_ram_offsets() {
        use unicorn_engine::{Arch, Mode};
        const BASE: u64 = 0x100_0000;
        const STEP: u64 = 0x20_0000;
        let mut uc = Unicorn::new(Arch::X86, Mode::MODE_64).unwrap();
        let mut memories = Vec::new();
        let place = |uc: &mut Unicorn<'_, ()>, slot: u64, size: u64, memories: &mut Vec<Arc<SharedMemory>>| {
            let memory = SharedMemory::new(size as usize).unwrap();
            // SAFETY: the memory is kept until the engine is gone.
            unsafe { uc.mem_map_ptr(BASE + slot * STEP, size, Prot::ALL, memory.pointer(0) as *mut std::ffi::c_void) }.unwrap();
            memories.push(memory);
        };
        let disjoint = |uc: &Unicorn<'_, ()>, when: &str| {
            let mut blocks: Vec<(u64, u64, u64)> = uc
                .mem_regions()
                .unwrap()
                .iter()
                .map(|r| (ram_offset(uc, r.begin).expect("a mapped region has an offset"), r.end + 1 - r.begin, r.begin))
                .collect();
            blocks.sort();
            for pair in blocks.windows(2) {
                let ((offset, size, at), (next, _, other)) = (pair[0], pair[1]);
                assert!(offset + size <= next, "{when}: the region at {at:#x} has RAM offsets {offset:#x}..{:#x}, the one at {other:#x} starts at {next:#x}", offset + size);
            }
            blocks.len()
        };
        // Packed end to end: 256 KiB boundaries fall inside the second,
        // the fourth and the sixth.
        let sizes = [0x5000u64, 0x8_B000, 0x3000, 0x7_D000, 0x1000, 0x10_0000, 0x2000];
        for (slot, &size) in sizes.iter().enumerate() {
            place(&mut uc, slot as u64, size, &mut memories);
        }
        assert_eq!(ram_offset(&uc, BASE + STEP), Some(0x5000), "packed after the first");
        assert_eq!(ram_offset(&uc, BASE + 0x7000_0000), None);
        disjoint(&uc, "at first");
        // One goes: from now on offsets are searched for.
        uc.mem_unmap(BASE + 4 * STEP, 0x1000).unwrap();
        for (slot, size) in (10..22).zip([0x1000u64, 0x4000, 0x1_0000, 0x4_0000, 0x5_0000].into_iter().cycle()) {
            place(&mut uc, slot, size, &mut memories);
            disjoint(&uc, "one more mapped");
        }
        // In a batch, where the regions unmapped keep their offsets until
        // it ends.
        {
            let _batch = Batch::begin(&mut uc);
            uc.mem_unmap(BASE + 2 * STEP, 0x3000).unwrap();
            uc.mem_unmap(BASE + 11 * STEP, 0x4000).unwrap();
            for (slot, size) in (30..36).zip([0x3000u64, 0x4000, 0x1000].into_iter().cycle()) {
                place(&mut uc, slot, size, &mut memories);
            }
        }
        assert_eq!(disjoint(&uc, "after a batch"), 6 + 12 - 2 + 6);
        // The offsets freed are given out again (no end to them otherwise).
        let highest = |uc: &Unicorn<'_, ()>| uc.mem_regions().unwrap().iter().map(|r| ram_offset(uc, r.begin).unwrap() + r.end + 1 - r.begin).max().unwrap();
        let before = highest(&uc);
        for round in 0..40u64 {
            place(&mut uc, 40, 0x3000 + (round % 2) * 0x1000, &mut memories);
            uc.mem_unmap(BASE + 40 * STEP, 0x3000 + (round % 2) * 0x1000).unwrap();
        }
        place(&mut uc, 40, 0x3000, &mut memories);
        disjoint(&uc, "after many");
        assert!(highest(&uc) <= before + 0x8_0000, "offsets freed are used again: {:#x} from {before:#x}", highest(&uc));
        drop(uc);
        drop(memories);
    }

    /// Run `code` at 0x40_0000 with RBX `at`: Unicorn's error, if any.
    fn access(uc: &mut Unicorn<'_, ()>, code: &[u8], at: u64) -> Result<(), unicorn_engine::uc_error> {
        const CODE: u64 = 0x40_0000;
        uc.mem_write(CODE, code).unwrap();
        uc.reg_write(unicorn_engine::RegisterX86::RBX, at).unwrap();
        uc.emu_start(CODE, CODE + code.len() as u64, 0, 0)
    }

    const WRITE: [u8; 2] = [0x89, 0x03]; // mov [rbx], eax
    const READ: [u8; 2] = [0x8B, 0x03]; // mov eax, [rbx]

    /// #1408, with DEP's TLB fill hook or without: a page made read-only
    /// is a protection fault on the program's write (its access
    /// violation), not on its read nor on OTW's own write; no-access, on
    /// its read too; every right again, neither. A CPU attached later
    /// starts with the same rights, and unmapping gives them back.
    #[test]
    fn a_read_only_page_faults_on_the_programs_write_alone() {
        use crate::memory::PageAccess;
        use unicorn_engine::{uc_error, Arch, Mode};
        const DATA: u64 = 0x80_0000;
        for dep in [false, true] {
            let space = Arc::new(AddressSpace::new());
            if dep {
                space.keep_data_from_running();
            }
            let mut uc = Unicorn::new(Arch::X86, Mode::MODE_64).unwrap();
            if dep {
                assert!(space.install_dep(&mut uc).unwrap().is_some());
            }
            let mut cursor = space.attach(&mut uc);
            assert!(space.map(&mut uc, &mut cursor, 0x40_0000, 0x1000));
            assert!(space.map(&mut uc, &mut cursor, DATA, 0x3000));
            if dep {
                assert!(space.allow_execute(&mut uc, &mut cursor, 0x40_0000, 0x40_1000));
            }
            assert!(space.set_access(&mut uc, &mut cursor, DATA + 0x1000, 0x1000, PageAccess::ReadOnly));
            assert_eq!(access(&mut uc, &WRITE, DATA + 0x1004), Err(uc_error::WRITE_PROT), "dep {dep}");
            assert_eq!(access(&mut uc, &READ, DATA + 0x1004), Ok(()), "dep {dep}");
            assert_eq!(access(&mut uc, &WRITE, DATA + 0x0FFC), Ok(()), "the page before: dep {dep}");
            assert_eq!(access(&mut uc, &WRITE, DATA + 0x2000), Ok(()), "the page after: dep {dep}");
            uc.mem_write(DATA + 0x1008, &[7]).unwrap();
            let mut byte = [0];
            uc.mem_read(DATA + 0x1008, &mut byte).unwrap();
            assert_eq!(byte, [7], "OTW's own write goes on");
            // Another CPU of the process, made now.
            let mut other = Unicorn::new(Arch::X86, Mode::MODE_64).unwrap();
            if dep {
                assert!(space.install_dep(&mut other).unwrap().is_some());
            }
            let mut other_cursor = space.attach(&mut other);
            assert_eq!(access(&mut other, &WRITE, DATA + 0x1004), Err(uc_error::WRITE_PROT), "a CPU made later: dep {dep}");
            assert!(space.set_access(&mut uc, &mut cursor, DATA + 0x1000, 0x1000, PageAccess::NoAccess));
            assert_eq!(access(&mut uc, &READ, DATA + 0x1004), Err(uc_error::READ_PROT), "dep {dep}");
            space.sync(&mut other, &mut other_cursor);
            assert_eq!(access(&mut other, &READ, DATA + 0x1004), Err(uc_error::READ_PROT), "the other CPU, synced: dep {dep}");
            assert!(space.set_access(&mut uc, &mut cursor, DATA, 0x3000, PageAccess::ReadWrite));
            assert_eq!(access(&mut uc, &WRITE, DATA + 0x1004), Ok(()), "dep {dep}");
            space.sync(&mut other, &mut other_cursor);
            assert_eq!(access(&mut other, &WRITE, DATA + 0x1004), Ok(()), "dep {dep}");
            // Unmapped and mapped again: every right.
            assert!(space.set_access(&mut uc, &mut cursor, DATA + 0x1000, 0x1000, PageAccess::ReadOnly));
            assert!(space.unmap(&mut uc, &mut cursor, DATA, 0x3000));
            assert!(space.map(&mut uc, &mut cursor, DATA, 0x3000));
            assert_eq!(access(&mut uc, &WRITE, DATA + 0x1004), Ok(()), "dep {dep}");
            space.detach(other_cursor);
        }
    }

    /// #1433: an image's code page is read-only to the program; once
    /// VirtualProtect makes it writable, code that patches itself there
    /// (a hook, hot patching) runs as patched, not as Unicorn translated
    /// it before; read-only again, its store faults.
    #[test]
    fn code_made_writable_after_being_read_only_runs_as_the_program_patches_it() {
        use crate::memory::PageAccess;
        use unicorn_engine::{uc_error, Arch, Mode};
        const CODE: u64 = 0x40_0000;
        let space = AddressSpace::new();
        let mut uc = Unicorn::new(Arch::X86, Mode::MODE_64).unwrap();
        let mut cursor = space.attach(&mut uc);
        assert!(space.map(&mut uc, &mut cursor, CODE, 0x2000));
        // `mov eax, 2; mov byte [rip-11], 3` (the immediate of the `mov
        // eax` before it); `jmp` to the next page. OTW lays it out.
        uc.mem_write(CODE, &[0xB8, 2, 0, 0, 0, 0xC6, 0x05, 0xF5, 0xFF, 0xFF, 0xFF, 3, 0xE9, 0xEF, 0x0F, 0, 0]).unwrap();
        assert!(space.set_access(&mut uc, &mut cursor, CODE, 0x1000, PageAccess::ReadOnly));
        assert_eq!(uc.emu_start(CODE, CODE + 0x1000, 0, 0), Err(uc_error::WRITE_PROT), "the program's store into its code");
        assert_eq!(uc.reg_read(unicorn_engine::RegisterX86::RAX).unwrap(), 2, "the code ran up to it");
        assert!(space.set_access(&mut uc, &mut cursor, CODE, 0x1000, PageAccess::ReadWrite));
        assert_eq!(run_eax(&mut uc, CODE), 2);
        assert_eq!(run_eax(&mut uc, CODE), 3, "the code its own store changed runs");
        assert!(space.set_access(&mut uc, &mut cursor, CODE, 0x1000, PageAccess::ReadOnly));
        uc.mem_write(CODE + 1, &[4]).unwrap();
        assert_eq!(uc.emu_start(CODE, CODE + 0x1000, 0, 0), Err(uc_error::WRITE_PROT));
        assert_eq!(uc.reg_read(unicorn_engine::RegisterX86::RAX).unwrap(), 4, "OTW's own write to read-only code runs too");
    }
}
