//! Told when something happens to a socket (#2254), so that a thread
//! waiting for one sleeps until then instead of trying it again every
//! millisecond.
//!
//! On a Unix host every socket a program is given is put under one
//! watcher thread, which sleeps in the system until any of them changes
//! (Linux: `epoll`, edge-triggered; macOS: `kqueue` with `EV_CLEAR`) and
//! then calls the hook: data came, a connection came or was made, room
//! to send came back, the peer closed. It says only that something
//! happened; the waiters look at their own sockets. Edge-triggered, so a
//! socket that stays readable while its program does not read it wakes
//! nobody again until more comes.
//!
//! On bare metal there is nothing to watch: the kernel's network stack
//! calls the same hook itself where its sockets change.
//!
//! [`told`] says whether it works: where it does not (another host, or
//! the watcher failed) the waiters go back to looking every few
//! milliseconds.

/// Put `socket` under the watcher (once per socket, when it is made);
/// `hook` is called from the watcher's thread whenever something happens
/// to a watched socket. The first call starts the watcher with its hook.
#[cfg(all(feature = "std", unix))]
pub fn watch<S: std::os::fd::AsRawFd>(socket: &S, hook: fn()) {
    host::watch(socket.as_raw_fd(), hook);
}

#[cfg(not(all(feature = "std", unix)))]
pub fn watch<S>(_socket: &S, _hook: fn()) {}

/// Whether the hook is called for every socket watched so far: false
/// where the host has no watcher or one could not be set up.
pub fn told() -> bool {
    #[cfg(not(feature = "std"))]
    return true;
    #[cfg(all(feature = "std", unix))]
    return host::told();
    #[cfg(all(feature = "std", not(unix)))]
    return false;
}

#[cfg(all(feature = "std", unix))]
mod host {
    use std::os::fd::RawFd;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::OnceLock;

    /// The watcher's queue (an epoll or kqueue descriptor), once started.
    static QUEUE: OnceLock<Option<RawFd>> = OnceLock::new();
    /// A socket could not be watched, or the watcher ended.
    static FAILED: AtomicBool = AtomicBool::new(false);

    pub(super) fn told() -> bool {
        !FAILED.load(Ordering::Relaxed) && QUEUE.get().is_none_or(|queue| queue.is_some())
    }

    pub(super) fn watch(fd: RawFd, hook: fn()) {
        let added = match *QUEUE.get_or_init(|| start(hook)) {
            Some(queue) => add(queue, fd),
            None => false,
        };
        if !added {
            FAILED.store(true, Ordering::Relaxed);
        }
    }

    fn start(hook: fn()) -> Option<RawFd> {
        let queue = open()?;
        let watcher = std::thread::Builder::new().name("otw-net-watch".into()).spawn(move || {
            while wait(queue) {
                hook();
            }
            FAILED.store(true, Ordering::Relaxed);
            // (Whoever sleeps until told looks again, and from now on
            // every few milliseconds.)
            hook();
        });
        watcher.ok().map(|_| queue)
    }

    fn interrupted() -> bool {
        std::io::Error::last_os_error().kind() == std::io::ErrorKind::Interrupted
    }

    #[cfg(any(target_os = "linux", target_os = "android"))]
    fn open() -> Option<RawFd> {
        // SAFETY: a plain system call.
        let queue = unsafe { libc::epoll_create1(libc::EPOLL_CLOEXEC) };
        (queue >= 0).then_some(queue)
    }

    #[cfg(any(target_os = "linux", target_os = "android"))]
    fn add(queue: RawFd, fd: RawFd) -> bool {
        let events = libc::EPOLLIN | libc::EPOLLOUT | libc::EPOLLRDHUP | libc::EPOLLPRI | libc::EPOLLET;
        let mut event = libc::epoll_event { events: events as u32, u64: fd as u64 };
        // SAFETY: `event` lives through the call.
        let added = unsafe { libc::epoll_ctl(queue, libc::EPOLL_CTL_ADD, fd, &mut event) };
        added == 0
    }

    /// Sleep until something happens to a watched socket; false when the
    /// queue is broken.
    #[cfg(any(target_os = "linux", target_os = "android"))]
    fn wait(queue: RawFd) -> bool {
        let mut events = [libc::epoll_event { events: 0, u64: 0 }; 64];
        loop {
            crate::blocks::count(crate::blocks::Kind::Host);
            // SAFETY: room for 64 events is given.
            let n = unsafe { libc::epoll_wait(queue, events.as_mut_ptr(), events.len() as i32, -1) };
            if n > 0 {
                return true;
            }
            if n < 0 && !interrupted() {
                return false;
            }
        }
    }

    #[cfg(any(target_os = "macos", target_os = "ios", target_os = "freebsd"))]
    fn open() -> Option<RawFd> {
        // SAFETY: a plain system call.
        let queue = unsafe { libc::kqueue() };
        (queue >= 0).then_some(queue)
    }

    #[cfg(any(target_os = "macos", target_os = "ios", target_os = "freebsd"))]
    fn add(queue: RawFd, fd: RawFd) -> bool {
        // SAFETY: all-zero is a valid `kevent`.
        let mut changes: [libc::kevent; 2] = unsafe { std::mem::zeroed() };
        for (change, filter) in changes.iter_mut().zip([libc::EVFILT_READ, libc::EVFILT_WRITE]) {
            change.ident = fd as libc::uintptr_t;
            change.filter = filter;
            change.flags = libc::EV_ADD | libc::EV_CLEAR;
        }
        // SAFETY: two changes are given, no room for events asked.
        let added = unsafe { libc::kevent(queue, changes.as_ptr(), 2, std::ptr::null_mut(), 0, std::ptr::null()) };
        added == 0
    }

    #[cfg(any(target_os = "macos", target_os = "ios", target_os = "freebsd"))]
    fn wait(queue: RawFd) -> bool {
        // SAFETY: all-zero is a valid `kevent`.
        let mut events: [libc::kevent; 64] = unsafe { std::mem::zeroed() };
        loop {
            // SAFETY: room for 64 events is given.
            let n = unsafe { libc::kevent(queue, std::ptr::null(), 0, events.as_mut_ptr(), events.len() as libc::c_int, std::ptr::null()) };
            if n > 0 {
                return true;
            }
            if n < 0 && !interrupted() {
                return false;
            }
        }
    }

    #[cfg(not(any(target_os = "linux", target_os = "android", target_os = "macos", target_os = "ios", target_os = "freebsd")))]
    fn open() -> Option<RawFd> {
        None
    }

    #[cfg(not(any(target_os = "linux", target_os = "android", target_os = "macos", target_os = "ios", target_os = "freebsd")))]
    fn add(_queue: RawFd, _fd: RawFd) -> bool {
        false
    }

    #[cfg(not(any(target_os = "linux", target_os = "android", target_os = "macos", target_os = "ios", target_os = "freebsd")))]
    fn wait(_queue: RawFd) -> bool {
        false
    }
}

#[cfg(all(test, feature = "std", unix))]
#[path = "net_watch_tests.rs"]
mod tests;
