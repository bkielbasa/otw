//! A write to a pipe end whose reader waits is that reader's at once
//! (#1905). Crashpad's handler answers a client's TransactNamedPipe with
//! WriteFile and then DisconnectNamedPipe, no FlushFileBuffers between;
//! a disconnect drops what was not read (`disconnect`), and OTW's waiting
//! reader, which takes its bytes only when its thread next runs, lost the
//! reply: Audacity 4 logged "failed start crash handler".
//!
//! As measured on Windows (`pipe1905.c`, run 51575479305, Server 2025
//! and 2022, x86 and x64): a client blocked in ReadFile, in
//! TransactNamedPipe (in this process or another) or with an overlapped
//! ReadFile pending, when the server writes its reply and disconnects at
//! once, gets the reply (TRUE, its bytes; the OVERLAPPED's Internal 0);
//! its next read is ERROR_PIPE_NOT_CONNECTED. A client that reads only
//! after the disconnect gets ERROR_PIPE_NOT_CONNECTED. A byte pipe's
//! waiting read of 64 bytes gets the first write's 12 only.
//!
//! So each waiting read is noted on its pipe's side (`Pipe::readers`), and
//! a write into that side does the reads that wait there, in the order
//! they were made, as they would be done were they made now: their bytes
//! leave the pipe with the write and are kept with the read
//! (`Reader::got`) until its process looks. Counted in the pipe but left
//! there, as they were (#1905), they went to whoever read next: with a
//! read of 10 waiting, a write of 30 and a second read of 20 before the
//! first one's process looked, the second had the first ten bytes and the
//! first the next ten (`pipe2495.c`, #2495). A read done so is over: no
//! cancel, close or disconnect takes its bytes from it.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::win32::kobj::{Pipe, Reader};

/// A read by (process, key: thread or OVERLAPPED) wanting `len` bytes
/// waits on `side` of `pipe` from now on (once).
pub(super) fn expect(pipe: u64, side: usize, (pid, key): (u32, u32), len: u32) {
    kobj::with(|k| {
        if let Some(p) = k.pipes.get_mut(&pipe) {
            note(p, side, (pid, key), len);
        }
    });
}

fn note(p: &mut Pipe, side: usize, (pid, key): (u32, u32), len: u32) {
    if !p.readers[side].iter().any(|r| r.pid == pid && r.key == key) {
        p.readers[side].push(Reader { pid, key, len, got: None, known: crate::win32::tid::process_of(key) == Some(pid) });
    }
}

/// The blocking reads of threads that have ended wait no more: what is
/// written from now on is not theirs.
fn drop_dead(p: &mut Pipe, side: usize) {
    p.readers[side].retain(|r| !r.known || crate::win32::tid::alive(r.key));
}

/// That read waits no more (failed, cancelled). False: a write has done it
/// by now, and its bytes are there to be taken ([`take_for`]).
pub(super) fn forget(pipe: u64, side: usize, (pid, key): (u32, u32)) -> bool {
    kobj::with(|k| {
        let Some(p) = k.pipes.get_mut(&pipe) else { return true };
        p.readers[side].retain(|r| (r.pid, r.key) != (pid, key) || r.got.is_some());
        !is_done(p, side, (pid, key))
    })
}

/// Whether the read by (process, key) on `side` of `p` was done by a write
/// and waits for its process to look.
pub(super) fn is_done(p: &Pipe, side: usize, (pid, key): (u32, u32)) -> bool {
    p.readers[side].iter().any(|r| r.pid == pid && r.key == key && r.got.is_some())
}

/// [`is_done`] of the pipe by its id.
pub(super) fn over(pipe: u64, side: usize, reader: (u32, u32)) -> bool {
    kobj::with(|k| k.pipes.get(&pipe).is_some_and(|p| is_done(p, side, reader)))
}

/// `take` for a read by `reader`: what a write gave it while it waited,
/// else what there is; noted as waiting while there is nothing.
pub(super) fn take_for(pipe: u64, side: usize, len: u32, reader: (u32, u32)) -> Option<Result<message::Taken, u32>> {
    let mut wake = Vec::new();
    let taken = kobj::with(|k| take_noted(k, (pipe, side), len, reader, &mut wake));
    kobj::wake_writers(&wake);
    taken
}

/// [`take_for`] of a blocking read (`reader`: its process and thread). As
/// it has its answer it is over for a cancel, in the same hold of the
/// objects: a cancel after it finds no read done here ([`done_threads`])
/// any more (`cancel::read_done`, #2640).
pub(super) fn take_blocking(pipe: u64, side: usize, len: u32, reader: (u32, u32)) -> Option<Result<message::Taken, u32>> {
    let mut wake = Vec::new();
    let taken = kobj::with(|k| {
        let taken = take_noted(k, (pipe, side), len, reader, &mut wake);
        if taken.is_some() {
            cancel::read_done(reader);
        }
        taken
    });
    kobj::wake_writers(&wake);
    taken
}

/// (What a write gave it, what there is and the note in one hold of the
/// objects. A write between the first two gave the read its bytes, and
/// it took others and dropped those; one between the last two would
/// find no read waiting, and go into the pipe.)
fn take_noted(k: &mut kobj::Kernel, (pipe, side): (u64, usize), len: u32, reader: (u32, u32), wake: &mut Vec<u32>) -> Option<Result<message::Taken, u32>> {
    if let Some(p) = k.pipes.get_mut(&pipe) {
        let readers = &mut p.readers[side];
        if let Some(at) = readers.iter().position(|r| (r.pid, r.key) == reader && r.got.is_some()) {
            return readers.remove(at).got.map(|(bytes, left)| Ok(message::Taken { bytes, left }));
        }
    }
    let taken = take_locked(k, pipe, side, len, false, wake);
    if let Some(p) = k.pipes.get_mut(&pipe) {
        match taken {
            None => note(p, side, reader, len),
            Some(_) => p.readers[side].retain(|r| (r.pid, r.key) != reader),
        }
    }
    taken
}

/// Something was written into side `to`: the reads that wait there are
/// done with it, in their order, as long as there is something for them.
/// (Each has what it asked for of a write, a message's too: `pipe2436.c
/// rr4-10`, two reads of 4 have 4 each of a write of 10, in message mode
/// each with ERROR_MORE_DATA. An empty message ends a waiting read with 0
/// bytes when the pipe is read as bytes too, though a read made after it
/// skips it; an empty write to a byte pipe is nothing: `pipezero2210.c`,
/// #2210: the MSYS2 runtime ends its pty forwarding thread so.)
pub(super) fn hand(p: &mut Pipe, to: usize) {
    drop_dead(p, to);
    for at in 0..p.readers[to].len() {
        if p.readers[to][at].got.is_some() {
            continue;
        }
        let Some(taken) = p.take_bytes(to, p.readers[to][at].len as usize, false) else { return };
        p.readers[to][at].got = Some((taken.bytes, taken.left));
        impersonate::read(p, to); // (#2210)
    }
}

/// A PIPE_NOWAIT write into side `to` of a byte pipe had no room: the
/// reads of no bytes that wait there are done, though nothing was written
/// (`pipe2495.c nowait`).
pub(super) fn hand_none(p: &mut Pipe, to: usize) {
    for reader in p.readers[to].iter_mut().filter(|r| r.got.is_none() && r.len == 0) {
        reader.got = Some((Vec::new(), 0));
    }
}

/// How many of a write of `len` bytes into side `to` the reads waiting
/// there would have at once ([`hand`]).
pub(super) fn wanted(p: &mut Pipe, to: usize, len: usize) -> usize {
    drop_dead(p, to);
    let mut left = len;
    for reader in p.readers[to].iter().filter(|r| r.got.is_none()) {
        left -= left.min(reader.len as usize);
    }
    len - left
}

/// The reads of side `side` a disconnect leaves with their bytes: those
/// that were done.
pub(super) fn done(p: &mut Pipe, side: usize) -> Vec<Reader> {
    std::mem::take(&mut p.readers[side]).into_iter().filter(|r| r.got.is_some()).collect()
}

/// The blocking reads of `pid`'s threads that a write has done: a cancel
/// finds none of them (`cancel::cancel`).
pub(super) fn done_threads(pid: u32) -> Vec<u32> {
    kobj::with(|k| k.pipes.values().flat_map(|p| p.readers.iter().flatten()).filter(|r| r.pid == pid && r.got.is_some()).map(|r| r.key).collect())
}

/// The blocking reads of `pid`'s `threads`, cancelled, wait no more.
pub(super) fn forget_threads(pid: u32, threads: &[u32]) {
    if threads.is_empty() {
        return;
    }
    kobj::with(|k| {
        for readers in k.pipes.values_mut().flat_map(|p| p.readers.iter_mut()) {
            readers.retain(|r| r.pid != pid || r.got.is_some() || !threads.contains(&r.key));
        }
    });
}

#[cfg(test)]
#[path = "handed_tests.rs"]
mod tests;
#[cfg(test)]
#[path = "empty_write_tests.rs"]
mod empty_write_tests;
