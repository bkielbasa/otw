//! What AF_UNIX sockets share between the machine's processes (#2175):
//! the listeners by their socket file, and each connection's two
//! directions of bytes. OTW's processes run side by side in one kernel
//! (`kobj`'s objects are shared the same way), so a listener one process
//! bound is found by another's connect through its file's host path, and
//! the bytes pass through memory, never through the host's sockets.
//!
//! How a connection ends, as `afunix2175.c` measured it (round 1 and
//! `st2175`, Windows Server 2025 and 2022, x86 and x64 alike):
//!
//! - A side that shuts its sending side (or closes with nothing unread)
//!   ends its direction: its peer reads what was sent, then 0.
//! - A side closed with bytes unread, or with SO_LINGER {1, 0}, resets the
//!   connection: its peer's receives and sends fail with WSAECONNRESET
//!   (WriteFile: ERROR_NETNAME_DELETED). So does shutting the receiving
//!   side (SD_RECEIVE, SD_BOTH) with bytes unread, at once, the socket
//!   still open (`afunix2290.c`, `read=before`).
//! - Whether the closed side had shut its sending side first makes no
//!   difference (`afunix2290.c`, #2290): with nothing unread the first
//!   send by `send`, WSASend or WriteFile is taken either way.
//! - Bytes sent to a peer that closed are taken (the send succeeds) and
//!   reset the connection for the sender (WSAECONNRESET from then on);
//!   sent to a peer that shut its receiving side, the same, and the peer's
//!   receives fail with WSAECONNABORTED.
//! - A send with MSG_OOB fails with WSAEINVAL and aborts the connection:
//!   the sender's calls fail with WSAECONNABORTED, its peer's with
//!   WSAECONNRESET.
//! - A listener closed with connections not accepted resets them.
//! - A send is taken whole while the bytes its peer has not read are
//!   fewer than the peer's receive buffer (SO_RCVBUF, 128 KiB at first):
//!   two 64 KiB sends then fail with WSAEWOULDBLOCK; with 4096, five
//!   1000-byte ones. A sender refused so is writable again once its peer
//!   has read everything (not after 1000 of 131072 bytes).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::{
    collections::{HashMap, VecDeque},
    sync::{Arc, Mutex, MutexGuard, OnceLock},
};

pub(super) const WSAECONNABORTED: u32 = 10053;
pub(super) const WSAECONNRESET: u32 = 10054;

/// A socket's name (`sun_path`): a path as it was bound, which
/// getsockname gives with its NUL; or all 108 bytes (an unnamed socket's
/// zeros, a name that starts with a NUL), which it gives whole.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Name {
    Path(Vec<u8>),
    Whole(Vec<u8>),
}

/// `sun_path`'s size; a SOCKADDR_UN is the family and it.
pub(super) const PATH_ROOM: usize = 108;
pub(super) const SOCKADDR_UN: usize = 2 + PATH_ROOM;

impl Name {
    /// A socket with no name: a client connected without a bind.
    pub(super) fn unnamed() -> Self {
        Name::Whole(vec![0; PATH_ROOM])
    }

    /// The SOCKADDR_UN getsockname gives: a path's family, path and NUL
    /// (no NUL for a 108-byte path), or the family and all 108 bytes.
    pub(super) fn own(&self) -> Vec<u8> {
        let mut bytes = vec![1, 0];
        match self {
            Name::Path(path) => {
                bytes.extend_from_slice(path);
                bytes.push(0);
                bytes.truncate(SOCKADDR_UN);
            }
            Name::Whole(all) => bytes.extend_from_slice(all),
        }
        bytes
    }

    /// The SOCKADDR_UN a peer's name is given as (getpeername, accept):
    /// always all 110 bytes, a path followed by zeros.
    pub(super) fn whole(&self) -> Vec<u8> {
        let mut bytes = self.own();
        bytes.resize(SOCKADDR_UN, 0);
        bytes
    }
}

/// A connection: side 0 the connecting socket, side 1 the accepted one.
#[derive(Debug, Default)]
pub(super) struct Conn {
    /// The bytes waiting for each side to read.
    pub(super) waiting: [VecDeque<u8>; 2],
    /// Each side sends no more (shut its sending side, or closed).
    pub(super) fin: [bool; 2],
    /// Each side's socket was closed.
    pub(super) closed: [bool; 2],
    /// Each side shut its receiving side.
    pub(super) receive_shut: [bool; 2],
    /// The error each side's receives and sends get from now (0: none):
    /// the connection was reset or aborted.
    pub(super) reset: [u32; 2],
    /// Each side's process (SIO_AF_UNIX_GETPEERPID).
    pub(super) pids: [u32; 2],
    /// Each side's receive buffer: what its peer's sends may fill.
    pub(super) room: [usize; 2],
    /// Each side's sends were refused for room: it is writable again once
    /// its peer has read everything.
    pub(super) filled: [bool; 2],
    /// Each side has something that ends when its peer acts (overlapped
    /// I/O under way, a selection, #2199): its process's waiting threads
    /// are woken by what the peer does, and look again.
    pub(super) watched: [bool; 2],
}

/// Wake process `pid`'s waiting threads: each looks again, and the
/// leaf's poll its look makes ends what the change ended (#2199: no
/// thread comes back on a timer for an AF_UNIX socket). It is socket
/// activity too: a call that waits where it stands, and read the count
/// before it looked, does not sleep past it (#2254).
pub(super) fn wake(pid: u32) {
    crate::win32::kobj::socket_activity();
    if pid != 0 {
        crate::win32::kobj::wake_process(pid);
    }
}

pub(super) type Shared = Arc<Mutex<Conn>>;

pub(super) fn lock(conn: &Shared) -> MutexGuard<'_, Conn> {
    conn.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

impl Conn {
    /// A connection a client in process `client_pid` makes, the receive
    /// buffers `room` (the accepted side's until its socket says).
    pub(super) fn new(client_pid: u32, room: [usize; 2]) -> Shared {
        Arc::new(Mutex::new(Conn { pids: [client_pid, 0], room, ..Conn::default() }))
    }

    /// Side `side`'s process is woken, if it has something that ends
    /// when its peer acts.
    pub(super) fn wake(&self, side: usize) {
        if self.watched[side] {
            wake(self.pids[side]);
        }
    }

    /// Side `side` sends `bytes`: how many were taken, None when there is
    /// no room for them (the bytes the peer has not read fill its buffer).
    pub(super) fn send(&mut self, side: usize, bytes: &[u8]) -> Option<usize> {
        let peer = 1 - side;
        if self.closed[peer] || self.receive_shut[peer] {
            // (Taken, and the connection reset: `send-to-closed`,
            // `send-to-receive-shut`.)
            if self.receive_shut[peer] && self.reset[peer] == 0 {
                self.reset[peer] = WSAECONNABORTED;
                self.wake(peer);
            }
            if self.reset[side] == 0 {
                self.reset[side] = WSAECONNRESET;
            }
            return Some(bytes.len());
        }
        if self.waiting[peer].len() >= self.room[peer] {
            self.filled[side] = true;
            return None;
        }
        self.waiting[peer].extend(bytes);
        self.wake(peer);
        Some(bytes.len())
    }

    /// Side `side` takes (or with `peek` copies) up to `len` bytes.
    pub(super) fn take(&mut self, side: usize, len: usize, peek: bool) -> Vec<u8> {
        let n = len.min(self.waiting[side].len());
        let bytes: Vec<u8> = self.waiting[side].iter().take(n).copied().collect();
        if !peek {
            self.waiting[side].drain(..n);
            if self.waiting[side].is_empty() && std::mem::take(&mut self.filled[1 - side]) {
                // (Its sends under way go on.)
                self.wake(1 - side);
            }
        }
        bytes
    }

    /// Side `side` aborts the connection (MSG_OOB).
    pub(super) fn abort(&mut self, side: usize) {
        self.reset[side] = WSAECONNABORTED;
        self.reset[1 - side] = WSAECONNRESET;
        self.wake(1 - side);
    }

    /// Side `side` shuts its sending side (`send`), its receiving side
    /// (`receive`) or both. Shutting the receiving side with bytes unread
    /// resets the peer there and then.
    pub(super) fn shut(&mut self, side: usize, send: bool, receive: bool) {
        if send {
            self.fin[side] = true;
        }
        if receive {
            self.receive_shut[side] = true;
            if !self.waiting[side].is_empty() {
                self.reset_peer(side);
            }
        }
        self.wake(1 - side);
    }

    /// Side `side` resets its peer's connection, unless that one is closed
    /// or reset already.
    fn reset_peer(&mut self, side: usize) {
        let peer = 1 - side;
        if self.reset[peer] == 0 && !self.closed[peer] {
            self.reset[peer] = WSAECONNRESET;
        }
    }

    /// Side `side`'s socket is closed: gracefully, or resetting its peer
    /// (`abortive`: bytes left unread, or SO_LINGER {1, 0}).
    pub(super) fn close(&mut self, side: usize, abortive: bool) {
        let abortive = abortive || !self.waiting[side].is_empty();
        self.closed[side] = true;
        self.fin[side] = true;
        if abortive {
            self.reset_peer(side);
        }
        self.wake(1 - side);
    }
}

/// A connection waiting for its listener's accept: the client's side, its
/// name (unnamed unless it was bound).
pub(super) struct Pending {
    pub(super) conn: Shared,
    pub(super) client: Name,
}

/// A listening socket: its name and the connections not yet accepted.
#[derive(Default)]
pub(super) struct Queue {
    pub(super) open: bool,
    pub(super) pending: VecDeque<Pending>,
    /// Its socket has something a connection ends (an AcceptEx under way,
    /// a selection, #2199): its process is woken by a connect.
    pub(super) watched: bool,
}

pub(super) struct Listener {
    pub(super) name: Name,
    /// The process that listens.
    pub(super) pid: u32,
    pub(super) queue: Mutex<Queue>,
}

impl Listener {
    pub(super) fn queue(&self) -> MutexGuard<'_, Queue> {
        self.queue.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// A connection waits from now: the listener's process is woken, if
    /// its socket has something that ends with one.
    pub(super) fn connected(&self, pending: Pending) -> Result<(), ()> {
        let mut queue = self.queue();
        if !queue.open {
            return Err(());
        }
        queue.pending.push_back(pending);
        if queue.watched {
            wake(self.pid);
        }
        Ok(())
    }
}

/// The machine's listeners, by their socket file's host path (lower case:
/// the drive's names are found whatever their case).
fn listeners() -> MutexGuard<'static, HashMap<String, Arc<Listener>>> {
    static LISTENERS: OnceLock<Mutex<HashMap<String, Arc<Listener>>>> = OnceLock::new();
    LISTENERS.get_or_init(|| Mutex::new(HashMap::new())).lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// A socket listens at `key` from now (one listening there before is
/// replaced: its file was deleted and bound again).
pub(super) fn listen(key: &str, name: Name, pid: u32) -> Arc<Listener> {
    let listener = Arc::new(Listener { name, pid, queue: Mutex::new(Queue { open: true, pending: VecDeque::new(), watched: false }) });
    listeners().insert(key.to_string(), listener.clone());
    listener
}

/// The listener at `key`, if one listens there.
pub(super) fn find(key: &str) -> Option<Arc<Listener>> {
    listeners().get(key).filter(|l| l.queue().open).cloned()
}

/// The listener at `key` is closed: the connections it did not accept are
/// reset (`recv-listener-gone`).
pub(super) fn unlisten(key: &str, listener: &Arc<Listener>) {
    {
        let mut map = listeners();
        if map.get(key).is_some_and(|l| Arc::ptr_eq(l, listener)) {
            map.remove(key);
        }
    }
    let mut queue = listener.queue();
    queue.open = false;
    for pending in queue.pending.drain(..) {
        let mut conn = lock(&pending.conn);
        if conn.reset[0] == 0 {
            conn.reset[0] = WSAECONNRESET;
            conn.wake(0);
        }
    }
}
