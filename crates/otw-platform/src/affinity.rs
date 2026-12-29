//! The processors a program's thread may run on (`SetProcessAffinityMask`,
//! `SetThreadAffinityMask`, #2588), by its system-wide thread id.
//!
//! On the bare-metal kernel the scheduler keeps to it (`System`); with
//! `std` a guest thread that has a host thread of its own ([`enter`]) is
//! bound to the host's processors: bit N of a mask is the Nth processor
//! the runner itself may use. A host that cannot bind a thread says so
//! ([`can_restrict`]), and the call is refused.

#[allow(unused_imports)]
use crate as std;
#[allow(unused_imports)]
use crate::prelude::*;

/// Whether a thread can be kept to some of the processors here.
pub fn can_restrict() -> bool {
    cfg!(any(not(feature = "std"), target_os = "linux"))
}

/// Thread `thread` runs on the processors of `mask` from now on (0: on
/// any). The caller itself moves with [`settle`]. Takes no other lock.
pub fn restrict(thread: u32, mask: u64) {
    #[cfg(not(feature = "std"))]
    super::bare::system().restrict_thread(thread, mask);
    #[cfg(feature = "std")]
    host::restrict(thread, mask);
}

/// The calling thread leaves a processor it may not run on. (A host's
/// moved with [`restrict`].)
pub fn settle() {
    #[cfg(not(feature = "std"))]
    super::bare::system().settle_thread();
}

/// The processor the caller runs on, as masks count them.
pub fn processor() -> usize {
    #[cfg(not(feature = "std"))]
    return super::bare::system().current_processor();
    #[cfg(feature = "std")]
    host::processor()
}

#[cfg(feature = "std")]
pub use host::{enter, Entered};

#[cfg(feature = "std")]
mod host {
    use std::collections::BTreeMap;
    use std::sync::{Mutex, MutexGuard};

    #[derive(Default)]
    struct Host {
        /// The host's processors the runner may use, as it started.
        processors: Vec<usize>,
        /// Threads running here: the host's id of each.
        running: BTreeMap<u32, i32>,
        /// The masks of threads kept to some processors.
        masks: BTreeMap<u32, u64>,
        /// A mask was set: a host thread may start with its maker's.
        used: bool,
    }

    static HOST: Mutex<Option<Host>> = Mutex::new(None);

    fn host() -> MutexGuard<'static, Option<Host>> {
        let mut host = HOST.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        host.get_or_insert_with(|| Host { processors: own_processors(), ..Host::default() });
        host
    }

    /// The guest thread the host thread that made it runs ([`enter`]).
    pub struct Entered(u32);

    /// The calling host thread runs guest thread `thread` and no other,
    /// until the answer is dropped.
    pub fn enter(thread: u32) -> Entered {
        let mut host = host();
        let host = host.as_mut().expect("made by host()");
        let id = own_id();
        host.running.insert(thread, id);
        if host.used {
            bind(id, &chosen(&host.processors, host.masks.get(&thread).copied().unwrap_or(0)));
        }
        Entered(thread)
    }

    impl Drop for Entered {
        fn drop(&mut self) {
            let mut host = host();
            let host = host.as_mut().expect("made by host()");
            host.running.remove(&self.0);
            // (Its mask stays: a process that yields comes back.)
            if host.masks.contains_key(&self.0) {
                bind(own_id(), &host.processors);
            }
        }
    }

    pub fn restrict(thread: u32, mask: u64) {
        let mut host = host();
        let host = host.as_mut().expect("made by host()");
        let before = if mask == 0 { host.masks.remove(&thread) } else { host.masks.insert(thread, mask) };
        host.used |= mask != 0;
        if before.unwrap_or(0) != mask {
            if let Some(&id) = host.running.get(&thread) {
                bind(id, &chosen(&host.processors, mask));
            }
        }
    }

    pub fn processor() -> usize {
        let on = own_processor();
        host().as_ref().and_then(|host| host.processors.iter().position(|&p| Some(p) == on)).unwrap_or(0)
    }

    /// The host's processors a mask names: all for 0, and for one that
    /// names none of them.
    pub(super) fn chosen(processors: &[usize], mask: u64) -> Vec<usize> {
        let named: Vec<usize> = processors.iter().enumerate().filter(|&(i, _)| i < 64 && mask >> i & 1 != 0).map(|(_, &p)| p).collect();
        if named.is_empty() { processors.to_vec() } else { named }
    }

    #[cfg(target_os = "linux")]
    fn own_id() -> i32 {
        // SAFETY: takes nothing and cannot fail.
        unsafe { libc::gettid() }
    }

    #[cfg(target_os = "linux")]
    fn own_processor() -> Option<usize> {
        // SAFETY: takes nothing.
        usize::try_from(unsafe { libc::sched_getcpu() }).ok()
    }

    #[cfg(target_os = "linux")]
    pub(super) fn own_processors() -> Vec<usize> {
        // SAFETY: `set` is a plain bit set of the size told.
        unsafe {
            let mut set: libc::cpu_set_t = core::mem::zeroed();
            if libc::sched_getaffinity(0, size_of::<libc::cpu_set_t>(), &mut set) != 0 {
                return Vec::new();
            }
            (0..libc::CPU_SETSIZE as usize).filter(|&i| libc::CPU_ISSET(i, &set)).collect()
        }
    }

    #[cfg(target_os = "linux")]
    fn bind(id: i32, processors: &[usize]) {
        // SAFETY: as above; the processors come from such a set.
        unsafe {
            let mut set: libc::cpu_set_t = core::mem::zeroed();
            for &processor in processors {
                libc::CPU_SET(processor, &mut set);
            }
            libc::sched_setaffinity(id, size_of::<libc::cpu_set_t>(), &set);
        }
    }

    #[cfg(not(target_os = "linux"))]
    fn own_id() -> i32 {
        0
    }
    #[cfg(not(target_os = "linux"))]
    fn own_processor() -> Option<usize> {
        None
    }
    #[cfg(not(target_os = "linux"))]
    pub(super) fn own_processors() -> Vec<usize> {
        Vec::new()
    }
    #[cfg(not(target_os = "linux"))]
    fn bind(_id: i32, _processors: &[usize]) {}
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_mask_counts_the_processors_the_runner_may_use() {
        let processors = [2, 3, 8, 9];
        assert_eq!(host::chosen(&processors, 0b0101), [2, 8]);
        assert_eq!(host::chosen(&processors, 0), processors);
        assert_eq!(host::chosen(&processors, 1 << 40), processors, "none of them");
    }

    /// A thread's mask binds the host thread that runs it, whether it was
    /// set before the thread began or while it runs, and that thread alone.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_thread_kept_to_a_processor_runs_there() {
        // (Ids no other test uses.)
        const EARLY: u32 = 0xF000_0001;
        const LATE: u32 = 0xF000_0002;
        let all = host::own_processors();
        let last = all.len().min(64) - 1;
        restrict(EARLY, 1 << last);
        let expected = all.clone();
        ::std::thread::spawn(move || {
            let entered = enter(EARLY);
            assert_eq!(host::own_processors(), [expected[last]]);
            assert_eq!(processor(), last);
            drop(entered);
            assert_eq!(host::own_processors(), expected, "the host thread is free again");
            let entered = enter(EARLY);
            assert_eq!(host::own_processors(), [expected[last]], "and the thread still kept, going on");
            restrict(EARLY, 0);
            drop(entered);
            let _entered = enter(LATE);
            restrict(LATE, 1);
            assert_eq!(host::own_processors(), [expected[0]]);
            restrict(LATE, 0);
            assert_eq!(host::own_processors(), expected);
        })
        .join()
        .unwrap();
        assert_eq!(host::own_processors(), all);
    }
}
