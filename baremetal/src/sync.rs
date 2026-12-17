//! A spin lock: the kernel's only lock until it schedules threads.
//!
//! Each task counts the locks it holds (`sched::note_lock`): one that
//! holds a lock other programs need cannot be given up in the middle of a
//! program's call (#349). The heap's lock is not counted (taken for every
//! block, and never held where a block is refused).

use core::cell::UnsafeCell;
use core::ops::{Deref, DerefMut};
use core::sync::atomic::{AtomicBool, Ordering};

pub struct SpinLock<T> {
    locked: AtomicBool,
    /// Whether holding it counts (`sched::note_lock`).
    counted: bool,
    value: UnsafeCell<T>,
}

unsafe impl<T: Send> Sync for SpinLock<T> {}
unsafe impl<T: Send> Send for SpinLock<T> {}

impl<T> SpinLock<T> {
    pub const fn new(value: T) -> Self {
        Self { locked: AtomicBool::new(false), counted: true, value: UnsafeCell::new(value) }
    }

    /// A lock whose holds are not counted (the heap's).
    pub const fn uncounted(value: T) -> Self {
        Self { locked: AtomicBool::new(false), counted: false, value: UnsafeCell::new(value) }
    }

    fn taken(&self) -> Guard<'_, T> {
        if self.counted {
            crate::sched::note_lock(true);
        }
        Guard { lock: self }
    }

    /// The lock if it is free now (where waiting could hang: with
    /// interrupts off, on the way to a stop).
    pub fn try_lock(&self) -> Option<Guard<'_, T>> {
        self.locked.compare_exchange(false, true, Ordering::Acquire, Ordering::Relaxed).ok().map(|_| self.taken())
    }

    /// The lock if it comes free within `spins` tries (the way to a
    /// stop: the CPU stopping may be the one holding it).
    pub fn lock_within(&self, spins: u32) -> Option<Guard<'_, T>> {
        for _ in 0..spins {
            if let Some(guard) = self.try_lock() {
                return Some(guard);
            }
            core::hint::spin_loop();
        }
        None
    }

    /// Whether some task holds it now (an interrupt looking: #572).
    pub fn is_locked(&self) -> bool {
        self.locked.load(Ordering::Relaxed)
    }

    pub fn lock(&self) -> Guard<'_, T> {
        while self.locked.compare_exchange_weak(false, true, Ordering::Acquire, Ordering::Relaxed).is_err() {
            core::hint::spin_loop();
        }
        self.taken()
    }
}

pub struct Guard<'a, T> {
    lock: &'a SpinLock<T>,
}

impl<T> Deref for Guard<'_, T> {
    type Target = T;
    fn deref(&self) -> &T {
        unsafe { &*self.lock.value.get() }
    }
}

impl<T> DerefMut for Guard<'_, T> {
    fn deref_mut(&mut self) -> &mut T {
        unsafe { &mut *self.lock.value.get() }
    }
}

impl<T> Drop for Guard<'_, T> {
    fn drop(&mut self) {
        self.lock.locked.store(false, Ordering::Release);
        if self.lock.counted {
            crate::sched::note_lock(false);
        }
    }
}
