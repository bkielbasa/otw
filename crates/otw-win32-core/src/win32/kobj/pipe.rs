//! A pipe as the processes share it: what waits in it for each side, its
//! ends, the reads and writes waiting on it (`ipc` is the API).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::collections::VecDeque;

use super::{Kernel, Object};

#[derive(Debug, Default)]
pub struct Pipe {
    pub name: String,
    /// Bytes waiting to be read by each side.
    pub inbound: [VecDeque<u8>; 2],
    /// Handles open to each side.
    pub handles: [u32; 2],
    /// A client has opened it.
    pub connected: bool,
    /// Ends that were opened and have since been closed for good.
    pub closed: [bool; 2],
    /// When the oldest bytes waiting for each side were written.
    pub written: [Option<std::time::Instant>; 2],
    /// The completion port each side is tied to: (process, port handle).
    pub ports: [Option<(u32, u32)>; 2],
    /// PIPE_TYPE_MESSAGE: what is written goes as messages (#1518).
    pub message: bool,
    /// A message pipe's messages waiting for each side, what is left of
    /// each (they add up to `inbound`'s; `ipc::message`).
    pub messages: [VecDeque<usize>; 2],
    /// Each side's handle state: PIPE_NOWAIT (1), PIPE_READMODE_MESSAGE (2).
    pub mode: [u32; 2],
    /// The server's out and in buffer sizes (the client's reads and the
    /// server's: a PIPE_NOWAIT write that does not fit writes nothing).
    pub sizes: [u32; 2],
    /// The instances its name may have (GetNamedPipeInfo).
    pub max_instances: u32,
    /// Writes into each side larger than the room its buffer had: in the
    /// pipe, their writers wait (`ipc::quota`, #1542).
    pub stalled: [VecDeque<Stalled>; 2],
    /// The processes whose waiting write a read just ended: the reader
    /// wakes them (`wake_writers`) once it lets go of the objects.
    pub wake: Vec<u32>,
    /// DisconnectNamedPipe: this server end until its next ConnectNamedPipe, or what its client's handles were moved to (`ipc::disconnect`, #1571).
    pub disconnected: bool,
    /// CreateNamedPipe's default timeout, 0 for 50 ms (WaitNamedPipe's NMPWAIT_USE_DEFAULT_WAIT, #1577).
    pub timeout: u32,
    /// Its name as CreateNamedPipe was given it, from the backslash after
    /// `\\.\pipe` (`\crashpad_1_AB`; `name` is lower-case), which
    /// GetFileInformationByHandleEx's FileNameInfo gives (#1869); empty for
    /// an anonymous pipe.
    pub shown: String,
    /// The processes of its ends: the server's (its maker's) and its
    /// client's (0 until one opens it), which GetNamedPipeClientProcessId
    /// and GetNamedPipeServerProcessId give (#1853).
    pub pids: [u32; 2],
    /// The reads waiting for each side, and how many of its bytes in
    /// `inbound` writes handed to them as they came (`ipc::handed`,
    /// #1905): a disconnect leaves those to their readers.
    pub readers: [Vec<Reader>; 2],
    pub handed: [usize; 2],
    /// Its client as the server may impersonate it (#2210).
    pub client: crate::win32::ipc::impersonate::Client,
    /// Each end as a wait finds it (`ipc::file_event`, #2490).
    pub event: [FileEvent; 2],
    /// The flushes that wait for each side to read, and how many empty
    /// messages it has read (`ipc::flush`, #2492).
    pub flushes: [Vec<Flush>; 2],
    pub empties: [u64; 2],
}

/// A FlushFileBuffers that waits for the other end to read (`ipc::flush`,
/// #2492).
#[derive(Debug, Clone, Default)]
pub struct Flush {
    pub id: u64,
    pub pid: u32,
    pub thread: u32,
    pub handle: u32,
    /// The bytes unread that were written before it.
    pub ahead: usize,
    /// How many empty messages (`Pipe::empties`) are read once those
    /// written before it are.
    pub empties: u64,
    pub cancelled: bool,
}

/// A pipe end's own event, its file object's: what a wait on a handle to
/// it looks at (`ipc::file_event`, #2490).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct FileEvent {
    pub set: bool,
    /// FILE_SKIP_SET_EVENT_ON_HANDLE: overlapped I/O leaves it unset.
    pub skipped: bool,
}

/// A read waiting on a pipe end (`ipc::handed`): its process, its thread
/// (or OVERLAPPED), the bytes it asked for, whether a write handed it its
/// data yet.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Reader {
    pub pid: u32,
    pub key: u32,
    pub len: u32,
    pub served: bool,
    /// Ended by an empty message: it reads 0 bytes (#2210).
    pub empty: bool,
    /// Given an empty message it reads as a message: that is still first
    /// in `Pipe::messages`, but its own (#2491).
    pub nothing: bool,
}

/// A write that did not fit in its reader's buffer (`ipc::quota`): its
/// bytes are in the pipe; it is done once no more of them are unread
/// than the buffer holds.
#[derive(Debug, Clone, Default)]
pub struct Stalled {
    pub id: u64,
    /// The process, thread and handle that made it; whether it blocks its
    /// thread (no OVERLAPPED).
    pub pid: u32,
    pub thread: u32,
    pub handle: u32,
    pub blocking: bool,
    /// Its length.
    pub len: usize,
    /// The bytes waiting for the side up to its end (its own unread ones
    /// and all written before), once it is in the pipe.
    pub ahead: usize,
    /// Its bytes while it waits behind another such write to go in.
    pub queued: Option<Vec<u8>>,
    /// Cancelled before it was done: its unread bytes were taken back.
    pub cancelled: bool,
    /// Its writer was woken for its end (`Pipe::wake`).
    pub woken: bool,
}

impl Kernel {
    /// The event of the pipe end behind `pid`'s `handle` (`ipc::file_event`,
    /// #2490); None: no pipe end's handle.
    pub fn pipe_event(&mut self, pid: u32, handle: u32) -> Option<&mut FileEvent> {
        let id = self.handles.get(&(pid, handle))?;
        let Some(&Object::PipeEnd { pipe, side }) = self.objects.get(id) else { return None };
        self.pipes.get_mut(&pipe).map(|p| &mut p.event[side])
    }

    /// Whether a wait on the pipe end behind `pid`'s `handle` is over;
    /// None: no pipe end's handle.
    pub fn pipe_signaled(&self, pid: u32, handle: u32) -> Option<bool> {
        let Some(&Object::PipeEnd { pipe, side }) = self.get(pid, handle) else { return None };
        self.pipes.get(&pipe).map(|p| p.event[side].set)
    }

    /// The event of the pipe end behind `pid`'s `handle` set or unset; the
    /// threads of every process that wait on a handle to it are woken.
    pub fn set_pipe_event(&mut self, pid: u32, handle: u32, set: bool) {
        let Some(event) = self.pipe_event(pid, handle) else { return };
        let was = std::mem::replace(&mut event.set, set);
        if set && !was {
            if let Some(id) = self.object_id(pid, handle) {
                self.wake_waiters(id);
            }
        }
    }
}
