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

use core::sync::atomic::{fence, AtomicBool, AtomicU16, AtomicU32, AtomicU64, AtomicU8, Ordering};

use crate::x86emu::{Access, Fault, Memory};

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
}

/// The guest's memory for one run of the interpreter.
pub struct Guest<'a, P: Pages + ?Sized> {
    pages: &'a P,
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
    /// The memory of `pages`, an x64 program's if `long`.
    pub fn new(pages: &'a P, long: bool) -> Self {
        Guest { pages, long, cache: [(NO_PAGE, 0); 3], generation: pages.generation(), locked: Locked::default() }
    }

    /// The kernel's address of the page at `address` for `access`.
    fn page(&mut self, address: u64, access: Access) -> Result<usize, Fault> {
        let generation = self.pages.generation();
        if generation != self.generation {
            self.cache = [(NO_PAGE, 0); 3];
            self.generation = generation;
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

    /// Waits for the process's split lock and takes it.
    fn take_split_lock(&mut self) {
        let lock = self.pages.split_lock();
        while lock.compare_exchange_weak(false, true, Ordering::Acquire, Ordering::Relaxed).is_err() {
            core::hint::spin_loop();
        }
        self.locked.split = true;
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
        let second_page = self.page((address | (PAGE - 1)) + 1, Access::Write)?;
        let split = PAGE as usize - offset;
        fence(Ordering::Release);
        // SAFETY: as above.
        unsafe {
            core::ptr::copy_nonoverlapping(data.as_ptr(), (first_page + offset) as *mut u8, split);
            core::ptr::copy_nonoverlapping(data[split..].as_ptr(), second_page as *mut u8, data.len() - split);
        }
        Ok(())
    }

    fn fetch(&mut self, address: u64, buf: &mut [u8]) -> Result<usize, Fault> {
        let page = self.page(address, Access::Execute)?;
        let n = buf.len().min((PAGE - (address & (PAGE - 1))) as usize);
        // SAFETY: the kernel's map of a frame the program may run.
        unsafe { core::ptr::copy_nonoverlapping((page + (address & (PAGE - 1)) as usize) as *const u8, buf.as_mut_ptr(), n) };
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
