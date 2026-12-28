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
//! So each waiting read is noted on its pipe's side (`Pipe::readers`);
//! a write into that side hands its bytes (a message, or what a byte read
//! asked for) to the first reader not served yet (`Pipe::handed`); a
//! disconnect leaves the handed bytes and their readers to the client's
//! handles, which read them and then nothing more.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::collections::VecDeque;

use super::*;
use crate::win32::kobj::{Pipe, Reader};

/// A read by (process, key: thread or OVERLAPPED) wanting `len` bytes
/// waits on `side` of `pipe` from now on (once).
pub(super) fn expect(pipe: u64, side: usize, (pid, key): (u32, u32), len: u32) {
    kobj::with(|k| {
        if let Some(p) = k.pipes.get_mut(&pipe) {
            if !p.readers[side].iter().any(|r| r.pid == pid && r.key == key) {
                p.readers[side].push(Reader { pid, key, len, ..Reader::default() });
            }
        }
    });
}

/// That read waits no more (done, failed, cancelled).
pub(super) fn forget(pipe: u64, side: usize, (pid, key): (u32, u32)) {
    kobj::with(|k| {
        if let Some(p) = k.pipes.get_mut(&pipe) {
            p.readers[side].retain(|r| !(r.pid == pid && r.key == key));
            // (Nothing is handed to a read that is no more: one cancelled
            // before it took its bytes leaves them in the pipe, #2436.)
            if !p.readers[side].iter().any(|r| r.served) {
                p.handed[side] = 0;
            }
        }
    });
}

/// The bytes waiting for `side` that no waiting read has been given: what
/// PeekNamedPipe counts (`pipe2436.c`: nothing left to peek at once a
/// write went to a read that waits, though that read's thread has not
/// taken it yet here).
pub(super) fn unclaimed(p: &Pipe, side: usize) -> u32 {
    (p.inbound[side].len() - p.handed[side].min(p.inbound[side].len())) as u32
}

/// The lengths of the messages waiting for `side`, less what waiting reads
/// have been given of them ([`hand`]): what a peek finds (#2491). None of
/// a byte pipe.
pub(super) fn unclaimed_messages(p: &Pipe, side: usize) -> VecDeque<usize> {
    let mut messages = p.messages[side].clone();
    let mut handed = p.handed[side];
    for reader in p.readers[side].iter().filter(|r| r.served && !r.empty) {
        let Some(front) = messages.front_mut() else { break };
        // (An empty message is its reader's whole.)
        let n = if reader.nothing { 0 } else { (*front).min(reader.len as usize).min(handed) };
        if reader.nothing != (*front == 0) {
            continue;
        }
        handed -= n;
        *front -= n;
        if *front == 0 {
            messages.pop_front();
        }
    }
    messages
}

/// `take` for a read by `reader`: noted as waiting while there is
/// nothing, forgotten once it has its answer.
pub(super) fn take_for(pipe: u64, side: usize, len: u32, reader: (u32, u32)) -> Option<Result<message::Taken, u32>> {
    // (Ended by an empty message, #2210.)
    if kobj::with(|k| k.pipes.get(&pipe).is_some_and(|p| p.readers[side].iter().any(|r| r.empty && (r.pid, r.key) == reader))) {
        forget(pipe, side, reader);
        return Some(Ok(message::Taken { bytes: Vec::new(), left: 0 }));
    }
    let taken = take(pipe, side, len, false);
    match taken {
        None => expect(pipe, side, reader, len),
        Some(_) => forget(pipe, side, reader),
    }
    taken
}

/// A write of `len` bytes just pushed into side `to`: the first waiting
/// reader not served yet has them (a byte read what it asked for).
pub(super) fn hand(p: &mut Pipe, to: usize, len: usize) {
    let message = p.message;
    // An empty message ends the waiting read with 0 bytes when the pipe is
    // read as bytes too, though a read made after it skips it; an empty
    // write to a byte pipe is nothing (`pipezero2210.c`, #2210: the MSYS2
    // runtime ends its pty forwarding thread so).
    let empty = message && len == 0 && p.mode[to] & message::PIPE_READMODE_MESSAGE == 0;
    if len == 0 && !message {
        return;
    }
    if len == 0 {
        if let Some(reader) = p.readers[to].iter_mut().find(|r| !r.served) {
            reader.served = true;
            if empty {
                reader.empty = true;
                p.messages[to].pop_back();
            } else {
                reader.nothing = true;
            }
        }
        return;
    }
    // Each waiting read in turn has what it asked for of the write, a
    // message's too (`pipe2436.c rr4-10`: two reads of 4 have 4 each of a
    // write of 10, in message mode each with ERROR_MORE_DATA).
    let mut left = len;
    for reader in p.readers[to].iter_mut().filter(|r| !r.served) {
        if left == 0 {
            break;
        }
        reader.served = true;
        let n = left.min(reader.len as usize);
        left -= n;
        p.handed[to] += n;
    }
}

/// How many of a write of `len` bytes into side `to` the reads waiting
/// there would have at once ([`hand`]).
pub(super) fn wanted(p: &Pipe, to: usize, len: usize) -> usize {
    let mut left = len;
    for reader in p.readers[to].iter().filter(|r| !r.served) {
        left -= left.min(reader.len as usize);
    }
    len - left
}

/// A read of `n` bytes from side `side`: the handed ones go first.
pub(super) fn taken(p: &mut Pipe, side: usize, n: usize) {
    p.handed[side] = p.handed[side].saturating_sub(n);
}

/// What of side `side`'s unread bytes a disconnect leaves to its readers:
/// the bytes, the message lengths, the readers.
pub(super) fn carried(p: &Pipe, side: usize) -> (VecDeque<u8>, VecDeque<usize>, Vec<Reader>, usize) {
    let n = p.handed[side].min(p.inbound[side].len());
    let bytes: VecDeque<u8> = p.inbound[side].iter().take(n).copied().collect();
    let mut messages = VecDeque::new();
    let mut left = n;
    for &m in &p.messages[side] {
        if left == 0 {
            break;
        }
        messages.push_back(m.min(left));
        left -= m.min(left);
    }
    (bytes, messages, p.readers[side].clone(), n)
}

#[cfg(test)]
#[path = "handed_tests.rs"]
mod tests;
#[cfg(test)]
#[path = "empty_write_tests.rs"]
mod empty_write_tests;
