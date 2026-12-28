//! Message-type named pipes (#1518): a pipe made with PIPE_TYPE_MESSAGE
//! keeps what each write wrote as one message beside the bytes (the
//! lengths of the messages waiting for each side, `Pipe::messages`). As
//! measured on Windows (`scripts/windows-oracle/pipe1518.c`):
//!
//! - A read in message read mode (PIPE_READMODE_MESSAGE) takes from one
//!   message only; one shorter than the message takes what fits and the
//!   rest stays for the next (the caller says ERROR_MORE_DATA); a read of
//!   0 bytes of a message of 5 takes nothing and the message stays whole.
//! - A write of 0 bytes is a message: a message read of it reads 0 bytes
//!   and is done. In byte read mode, reads run on across messages and
//!   skip the empty ones.
//! - A peek takes from the first message whatever the read mode, and says
//!   what is left of it past what it copied; a byte pipe's "left" is 0
//!   less what it copied (wrapping).
//! - With PIPE_NOWAIT, a write that does not fit in the reader's buffer
//!   (the size the server gave) writes nothing, a byte pipe's too: no
//!   part of it.
//!
//! Byte pipes (the default, and every anonymous pipe) are byte streams as
//! before.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::win32::kobj::Pipe;

pub const PIPE_NOWAIT: u32 = 1;
pub const PIPE_READMODE_MESSAGE: u32 = 2;
pub const PIPE_TYPE_MESSAGE: u32 = 4;

/// What a read or a peek took from a side.
#[derive(Debug, PartialEq, Eq)]
pub struct Taken {
    pub bytes: Vec<u8>,
    /// What is left of the message it took from: more than 0 when the
    /// buffer was too short for it. Always 0 for a byte read.
    pub left: usize,
}

impl Pipe {
    /// What a write wrote, for side `to`: one message of a message pipe
    /// (an empty one too).
    pub fn push(&mut self, to: usize, bytes: &[u8]) {
        self.inbound[to].extend(bytes.iter().copied());
        if self.message {
            self.messages[to].push_back(bytes.len());
        }
        // (A reader waiting for them has them, #1905.)
        super::handed::hand(self, to, bytes.len());
    }

    /// Whether anything waits for `side`: bytes, or an empty message.
    pub fn waiting(&self, side: usize) -> bool {
        !self.inbound[side].is_empty() || !self.messages[side].is_empty()
    }

    /// Whether `len` bytes more fit in what side `to` has waiting: its
    /// buffer is the server's in size for the server's side, its out size
    /// for the client's.
    pub fn fits(&self, to: usize, len: usize) -> bool {
        self.inbound[to].len() + len <= self.sizes[1 - to] as usize
    }

    /// A read (or, with `peek`, a look) of up to `len` bytes waiting for
    /// `side`; None when nothing waits.
    pub fn take_bytes(&mut self, side: usize, len: usize, peek: bool) -> Option<Taken> {
        if !self.waiting(side) {
            return None;
        }
        if self.message && (peek || self.mode[side] & PIPE_READMODE_MESSAGE != 0) {
            let front = *self.messages[side].front()?;
            let n = len.min(front);
            let bytes = self.copy(side, n, peek);
            if !peek {
                match self.messages[side].front_mut() {
                    Some(rest) if *rest > n => *rest -= n,
                    _ => {
                        self.messages[side].pop_front();
                        self.empties[side] += u64::from(front == 0);
                    }
                }
                self.flushed(side, n); // (#2492)
            }
            return Some(Taken { bytes, left: front - n });
        }
        if self.message {
            while self.messages[side].front() == Some(&0) {
                self.messages[side].pop_front();
                self.empties[side] += 1;
            }
            // (Only empty messages: a read of 0 bytes, `pipe2490.c`.)
            if self.inbound[side].is_empty() {
                self.flushed(side, 0);
                return Some(Taken { bytes: Vec::new(), left: 0 });
            }
        }
        let n = len.min(self.inbound[side].len());
        let bytes = self.copy(side, n, peek);
        if self.message && !peek {
            let mut rest = n;
            while rest > 0 {
                let Some(front) = self.messages[side].front_mut() else { break };
                if *front > rest {
                    *front -= rest;
                    break;
                }
                rest -= *front;
                let empty = *front == 0;
                self.messages[side].pop_front();
                self.empties[side] += u64::from(empty);
            }
        }
        if !peek {
            self.flushed(side, n);
        }
        Some(Taken { bytes, left: 0 })
    }

    fn copy(&mut self, side: usize, n: usize, peek: bool) -> Vec<u8> {
        if peek {
            self.inbound[side].iter().take(n).copied().collect()
        } else {
            let bytes = self.inbound[side].drain(..n).collect();
            // (What was handed to waiting reads goes first, #1905, before
            // the waiting writes are looked at: #2436.)
            super::handed::taken(self, side, n);
            // (The writes waiting for room are nearer their end, #1542.)
            self.consumed(side, n);
            bytes
        }
    }
}

/// What PeekNamedPipe says is left of the message: a byte pipe's is 0
/// less what it copied (`pipe1518.c byte-peek`: 4294967292 for 4).
pub fn peek_left(message: bool, taken: &Taken) -> u32 {
    if message {
        taken.left as u32
    } else {
        0u32.wrapping_sub(taken.bytes.len() as u32)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pipe(message: bool, mode: u32) -> Pipe {
        Pipe { message, mode: [mode, 0], sizes: [16, 16], ..Pipe::default() }
    }

    fn read(p: &mut Pipe, len: usize) -> Option<(Vec<u8>, usize)> {
        p.take_bytes(0, len, false).map(|t| (t.bytes, t.left))
    }

    #[test]
    fn a_message_read_takes_one_message_and_leaves_its_rest() {
        let mut p = pipe(true, PIPE_READMODE_MESSAGE);
        p.push(0, b"0123456789");
        p.push(0, b"ab");
        assert_eq!(read(&mut p, 4), Some((b"0123".to_vec(), 6)));
        assert_eq!(read(&mut p, 64), Some((b"456789".to_vec(), 0)));
        assert_eq!(read(&mut p, 64), Some((b"ab".to_vec(), 0)));
        assert_eq!(read(&mut p, 64), None);
    }

    #[test]
    fn an_empty_message_is_read_as_0_bytes_and_a_0_byte_read_leaves_a_message_whole() {
        let mut p = pipe(true, PIPE_READMODE_MESSAGE);
        p.push(0, b"");
        assert!(p.waiting(0));
        p.push(0, b"hello");
        assert_eq!(read(&mut p, 64), Some((Vec::new(), 0)));
        assert_eq!(read(&mut p, 0), Some((Vec::new(), 5)));
        assert_eq!(read(&mut p, 64), Some((b"hello".to_vec(), 0)));
        assert!(!p.waiting(0));
    }

    #[test]
    fn a_byte_read_of_a_message_pipe_runs_across_messages_and_skips_empty_ones() {
        let mut p = pipe(true, 0);
        p.push(0, b"ab");
        p.push(0, b"cd");
        assert_eq!(read(&mut p, 3), Some((b"abc".to_vec(), 0)));
        assert_eq!(read(&mut p, 64), Some((b"d".to_vec(), 0)));
        // Nothing but an empty one: 0 bytes at once (`pipe2490.c`, #2492).
        p.push(0, b"");
        assert_eq!(read(&mut p, 64), Some((Vec::new(), 0)));
        assert_eq!(read(&mut p, 64), None);
        p.push(0, b"");
        p.push(0, b"y");
        assert_eq!(read(&mut p, 64), Some((b"y".to_vec(), 0)));
        // What is left of a message read in part, then the next.
        p.mode[0] = PIPE_READMODE_MESSAGE;
        p.push(0, b"0123");
        assert_eq!(read(&mut p, 2), Some((b"01".to_vec(), 2)));
        p.mode[0] = 0;
        p.push(0, b"zz");
        assert_eq!(read(&mut p, 64), Some((b"23zz".to_vec(), 0)));
        assert!(p.messages[0].is_empty());
    }

    #[test]
    fn a_peek_looks_at_the_first_message_whatever_the_read_mode() {
        for mode in [0, PIPE_READMODE_MESSAGE] {
            let mut p = pipe(true, mode);
            p.push(0, b"ab");
            p.push(0, b"cd");
            let taken = p.take_bytes(0, 64, true).unwrap();
            assert_eq!((taken.bytes.as_slice(), peek_left(true, &taken)), (&b"ab"[..], 0));
            let taken = p.take_bytes(0, 1, true).unwrap();
            assert_eq!((taken.bytes.as_slice(), peek_left(true, &taken)), (&b"a"[..], 1));
            assert_eq!(p.inbound[0].len(), 4);
        }
    }

    #[test]
    fn a_byte_pipe_is_a_stream_and_its_peek_says_0_less_what_it_copied() {
        let mut p = pipe(false, 0);
        p.push(0, b"ab");
        p.push(0, b"");
        p.push(0, b"cd");
        assert!(p.messages[0].is_empty());
        let taken = p.take_bytes(0, 64, true).unwrap();
        assert_eq!((taken.bytes.as_slice(), peek_left(false, &taken)), (&b"abcd"[..], 4294967292));
        assert_eq!(read(&mut p, 3), Some((b"abc".to_vec(), 0)));
        assert_eq!(read(&mut p, 64), Some((b"d".to_vec(), 0)));
        assert_eq!(p.take_bytes(0, 64, true), None);
    }

    #[test]
    fn a_write_fits_while_what_waits_and_it_are_no_more_than_the_readers_buffer() {
        let mut p = pipe(false, 0);
        p.sizes = [100, 16];
        assert!(p.fits(0, 10));
        p.push(0, &[0; 10]);
        assert!(!p.fits(0, 10));
        assert!(p.fits(0, 6));
        assert!(p.fits(1, 100));
        assert!(!p.fits(1, 101));
    }
}
