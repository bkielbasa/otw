//! The library's locks on a host (the `std` feature): the standard
//! library's, counted per thread (#366).
//!
//! The headless runner ends only a nested program whose call cannot have a
//! block it needs by giving up the host thread serving the call where it
//! stands (`kernel::contain::host`). That is safe only if the thread holds
//! no lock another program needs: the process table, the registry, a pipe.
//! So, as the bare-metal kernel counts the holds of its locks per task,
//! every `Mutex` and `RwLock` of the library counts its holds per host
//! thread here ([`locks_held`]). Everything else is the standard
//! library's.

use std::cell::Cell;
use std::fmt;
use std::ops::{Deref, DerefMut};
use std::time::Duration;

pub use std::sync::{LockResult, PoisonError, TryLockError, TryLockResult, WaitTimeoutResult};

thread_local! {
    /// Locks of the library this thread holds now.
    static HELD: Cell<u32> = const { Cell::new(0) };
}

/// How many of the library's locks the calling thread holds now.
pub fn locks_held() -> u32 {
    HELD.with(Cell::get)
}

/// Count (`taken`) or stop counting one hold of the calling thread that
/// is not a `Mutex`'s: what others may still use while it lasts (a job
/// posted to the helpers, `parallel::run`), or std's own lock of standard
/// error, as a line is written (`_print_err`, #372).
pub(crate) fn note_held(taken_now: bool) {
    if taken_now {
        taken();
    } else {
        given_back();
    }
}

fn taken() {
    HELD.with(|held| held.set(held.get().wrapping_add(1)));
}

fn given_back() {
    HELD.with(|held| held.set(held.get().wrapping_sub(1)));
}

/// Wrap what a standard lock gave (`Ok`, or the guard of a poisoned lock).
fn counted<G, W>(result: LockResult<G>, wrap: impl FnOnce(G) -> W) -> LockResult<W> {
    taken();
    match result {
        Ok(guard) => Ok(wrap(guard)),
        Err(poisoned) => Err(PoisonError::new(wrap(poisoned.into_inner()))),
    }
}

fn counted_try<G, W>(result: TryLockResult<G>, wrap: impl FnOnce(G) -> W) -> TryLockResult<W> {
    match result {
        Ok(guard) => {
            taken();
            Ok(wrap(guard))
        }
        Err(TryLockError::Poisoned(poisoned)) => {
            taken();
            Err(TryLockError::Poisoned(PoisonError::new(wrap(poisoned.into_inner()))))
        }
        Err(TryLockError::WouldBlock) => Err(TryLockError::WouldBlock),
    }
}

/// `std::sync::Mutex`, its holds counted.
#[derive(Default)]
pub struct Mutex<T: ?Sized>(std::sync::Mutex<T>);

/// `std::sync::MutexGuard`, its hold counted until it goes.
pub struct MutexGuard<'a, T: ?Sized + 'a>(Option<std::sync::MutexGuard<'a, T>>);

impl<T> Mutex<T> {
    pub const fn new(value: T) -> Self {
        Self(std::sync::Mutex::new(value))
    }

    pub fn into_inner(self) -> LockResult<T> {
        self.0.into_inner()
    }
}

impl<T: ?Sized> Mutex<T> {
    #[track_caller]
    pub fn lock(&self) -> LockResult<MutexGuard<'_, T>> {
        // (Counted when another thread holds it and this one sleeps for
        // it, with `OTW_TRACE_BLOCKS`: #2318.)
        if crate::blocks::on() {
            match self.0.try_lock() {
                Ok(guard) => return counted(Ok(guard), |guard| MutexGuard(Some(guard))),
                Err(TryLockError::Poisoned(poisoned)) => return counted(Err(poisoned), |guard| MutexGuard(Some(guard))),
                Err(TryLockError::WouldBlock) => crate::blocks::count(crate::blocks::Kind::Contended),
            }
        }
        counted(self.0.lock(), |guard| MutexGuard(Some(guard)))
    }

    pub fn try_lock(&self) -> TryLockResult<MutexGuard<'_, T>> {
        counted_try(self.0.try_lock(), |guard| MutexGuard(Some(guard)))
    }

    pub fn get_mut(&mut self) -> LockResult<&mut T> {
        self.0.get_mut()
    }

    pub fn is_poisoned(&self) -> bool {
        self.0.is_poisoned()
    }

    pub fn clear_poison(&self) {
        self.0.clear_poison()
    }
}

impl<T> From<T> for Mutex<T> {
    fn from(value: T) -> Self {
        Self::new(value)
    }
}

impl<T: ?Sized + fmt::Debug> fmt::Debug for Mutex<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(f)
    }
}

impl<T: ?Sized> Deref for MutexGuard<'_, T> {
    type Target = T;
    fn deref(&self) -> &T {
        self.0.as_deref().expect("a guard holds its lock")
    }
}

impl<T: ?Sized> DerefMut for MutexGuard<'_, T> {
    fn deref_mut(&mut self) -> &mut T {
        self.0.as_deref_mut().expect("a guard holds its lock")
    }
}

impl<T: ?Sized + fmt::Debug> fmt::Debug for MutexGuard<'_, T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        (**self).fmt(f)
    }
}

impl<T: ?Sized> Drop for MutexGuard<'_, T> {
    fn drop(&mut self) {
        if self.0.take().is_some() {
            given_back();
        }
    }
}

impl<'a, T: ?Sized> MutexGuard<'a, T> {
    /// The standard guard, no longer counted (a wait gives the lock up).
    fn release(mut self) -> std::sync::MutexGuard<'a, T> {
        given_back();
        self.0.take().expect("a guard holds its lock")
    }
}

/// `std::sync::Condvar`, for [`Mutex`]: the hold is not counted while the
/// thread waits without the lock.
#[derive(Default, Debug)]
pub struct Condvar(std::sync::Condvar);

impl Condvar {
    pub const fn new() -> Self {
        Self(std::sync::Condvar::new())
    }

    #[track_caller]
    pub fn wait<'a, T>(&self, guard: MutexGuard<'a, T>) -> LockResult<MutexGuard<'a, T>> {
        crate::blocks::count(crate::blocks::Kind::Wait);
        counted(self.0.wait(guard.release()), |guard| MutexGuard(Some(guard)))
    }

    #[track_caller]
    pub fn wait_while<'a, T, F: FnMut(&mut T) -> bool>(&self, guard: MutexGuard<'a, T>, condition: F) -> LockResult<MutexGuard<'a, T>> {
        crate::blocks::count(crate::blocks::Kind::Wait);
        counted(self.0.wait_while(guard.release(), condition), |guard| MutexGuard(Some(guard)))
    }

    #[track_caller]
    pub fn wait_timeout<'a, T>(&self, guard: MutexGuard<'a, T>, timeout: Duration) -> LockResult<(MutexGuard<'a, T>, WaitTimeoutResult)> {
        crate::blocks::count(crate::blocks::Kind::TimedWait);
        counted(self.0.wait_timeout(guard.release(), timeout), |(guard, result)| (MutexGuard(Some(guard)), result))
    }

    #[track_caller]
    pub fn wait_timeout_while<'a, T, F: FnMut(&mut T) -> bool>(
        &self,
        guard: MutexGuard<'a, T>,
        timeout: Duration,
        condition: F,
    ) -> LockResult<(MutexGuard<'a, T>, WaitTimeoutResult)> {
        crate::blocks::count(crate::blocks::Kind::TimedWait);
        counted(self.0.wait_timeout_while(guard.release(), timeout, condition), |(guard, result)| (MutexGuard(Some(guard)), result))
    }

    #[track_caller]
    pub fn notify_one(&self) {
        crate::blocks::count(crate::blocks::Kind::NotifyOne);
        self.0.notify_one()
    }

    #[track_caller]
    pub fn notify_all(&self) {
        crate::blocks::count(crate::blocks::Kind::NotifyAll);
        self.0.notify_all()
    }
}

/// `std::sync::RwLock`, its holds counted.
#[derive(Default)]
pub struct RwLock<T: ?Sized>(std::sync::RwLock<T>);

/// `std::sync::RwLockReadGuard`, counted.
pub struct RwLockReadGuard<'a, T: ?Sized + 'a>(std::sync::RwLockReadGuard<'a, T>);

/// `std::sync::RwLockWriteGuard`, counted.
pub struct RwLockWriteGuard<'a, T: ?Sized + 'a>(std::sync::RwLockWriteGuard<'a, T>);

impl<T> RwLock<T> {
    pub const fn new(value: T) -> Self {
        Self(std::sync::RwLock::new(value))
    }

    pub fn into_inner(self) -> LockResult<T> {
        self.0.into_inner()
    }
}

impl<T: ?Sized> RwLock<T> {
    pub fn read(&self) -> LockResult<RwLockReadGuard<'_, T>> {
        counted(self.0.read(), RwLockReadGuard)
    }

    pub fn write(&self) -> LockResult<RwLockWriteGuard<'_, T>> {
        counted(self.0.write(), RwLockWriteGuard)
    }

    pub fn try_read(&self) -> TryLockResult<RwLockReadGuard<'_, T>> {
        counted_try(self.0.try_read(), RwLockReadGuard)
    }

    pub fn try_write(&self) -> TryLockResult<RwLockWriteGuard<'_, T>> {
        counted_try(self.0.try_write(), RwLockWriteGuard)
    }

    pub fn get_mut(&mut self) -> LockResult<&mut T> {
        self.0.get_mut()
    }

    pub fn is_poisoned(&self) -> bool {
        self.0.is_poisoned()
    }
}

impl<T: ?Sized + fmt::Debug> fmt::Debug for RwLock<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(f)
    }
}

impl<T: ?Sized> Deref for RwLockReadGuard<'_, T> {
    type Target = T;
    fn deref(&self) -> &T {
        &self.0
    }
}

impl<T: ?Sized> Drop for RwLockReadGuard<'_, T> {
    fn drop(&mut self) {
        given_back();
    }
}

impl<T: ?Sized> Deref for RwLockWriteGuard<'_, T> {
    type Target = T;
    fn deref(&self) -> &T {
        &self.0
    }
}

impl<T: ?Sized> DerefMut for RwLockWriteGuard<'_, T> {
    fn deref_mut(&mut self) -> &mut T {
        &mut self.0
    }
}

impl<T: ?Sized> Drop for RwLockWriteGuard<'_, T> {
    fn drop(&mut self) {
        given_back();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_hold_of_a_lock_is_counted_until_it_goes() {
        let before = locks_held();
        let a = Mutex::new(1);
        let b = RwLock::new(2);
        {
            let _one = a.lock().unwrap();
            assert_eq!(locks_held(), before + 1);
            let _two = b.read().unwrap();
            assert_eq!(locks_held(), before + 2);
            assert!(a.try_lock().is_err(), "held: not taken twice");
            assert_eq!(locks_held(), before + 2, "a try that failed holds nothing");
        }
        assert_eq!(locks_held(), before);
        drop(b.write().unwrap());
        drop(b.try_write().unwrap());
        assert_eq!(locks_held(), before);
    }

    #[test]
    fn a_thread_waiting_on_a_condition_does_not_hold_the_lock() {
        let pair = std::sync::Arc::new((Mutex::new(false), Condvar::new()));
        let other = pair.clone();
        let waiter = std::thread::spawn(move || {
            let (lock, ready) = &*other;
            let guard = lock.lock().unwrap();
            let guard = ready.wait_while(guard, |done| !*done).unwrap();
            let held_after = locks_held();
            drop(guard);
            (held_after, locks_held())
        });
        // The waiter gave the lock up: this thread takes it.
        {
            let mut done = pair.0.lock().unwrap();
            *done = true;
            pair.1.notify_all();
        }
        assert_eq!(waiter.join().unwrap(), (1, 0));
        let (guard, timed_out) = pair.1.wait_timeout(pair.0.lock().unwrap(), Duration::from_millis(1)).unwrap();
        assert!(timed_out.timed_out());
        assert_eq!(locks_held(), 1);
        drop(guard);
        assert_eq!(locks_held(), 0);
    }

    #[test]
    fn a_poisoned_lock_still_counts_its_hold() {
        let lock = std::sync::Arc::new(Mutex::new(0));
        let other = lock.clone();
        let _ = std::thread::spawn(move || {
            let _guard = other.lock().unwrap();
            panic!("poison it");
        })
        .join();
        let guard = lock.lock().unwrap_or_else(PoisonError::into_inner);
        assert_eq!(locks_held(), 1);
        drop(guard);
        assert_eq!(locks_held(), 0);
    }
}
