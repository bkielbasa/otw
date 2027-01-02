//! A stream's buffer (#999), as Windows' C run-time keeps one for a
//! stream on a file (ucrtbase.dll and msvcrt.dll the same, Windows
//! Server 2025 and 2022: scripts/windows-oracle/probe999.c `crt`, run
//! 50509892105, `testdata/probe999-crt-*.txt`).
//!
//! Writes wait in it as the program gave them, untranslated, and go to
//! the descriptor (translated by the mode it has then) when it is full
//! and another byte comes, at fflush, fclose, fseek, setvbuf, _flushall
//! and at the process's end (exit, _exit, ExitProcess: not
//! TerminateProcess). Reads fill it with the descriptor's text, 4096 raw
//! bytes at a time (512 for the first fill after fseek of a stream
//! opened for reading alone), and ftell works out the position from the
//! descriptor's and what is left in it, by the run-time's own rule.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

/// The size of a buffer the run-time makes itself.
pub const INTERNAL_BUFSIZ: usize = 4096;
/// The first fill after fseek of a stream opened for reading alone.
pub const SMALL_BUFSIZ: usize = 512;
/// What an unbuffered stream (`_IONBF`) reads at a time.
pub const UNBUFFERED: usize = 2;

pub const IOFBF: u32 = 0x0000;
pub const IOLBF: u32 = 0x0040;
pub const IONBF: u32 = 0x0004;

/// A stream's buffer and the state of its last fill.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct StreamBuffer {
    /// setvbuf's size (`_IOSETVBUF`); None: the run-time's own.
    pub size: Option<usize>,
    /// `_IONBF` (setvbuf, or setbuf with no buffer).
    pub unbuffered: bool,
    /// Opened for reading alone ("r", no "+").
    pub read_only: bool,
    /// The buffer was made (a first read or write): `_IOMYBUF`.
    pub made: bool,
    /// The next fill is `SMALL_BUFSIZ` (after fseek).
    pub small: bool,
    /// Bytes written and waiting, as the program gave them.
    pub write: Vec<u8>,
    /// The last fill's text, and how much of it was taken.
    pub read: Vec<u8>,
    pub taken: usize,
    /// A fill ended at a Ctrl+Z (`_IOCTRLZ`; never for a stream opened
    /// for update).
    pub ctrlz: bool,
    /// The last fill ended with a CR and read the LF after it.
    pub cr_read: bool,
    /// How many fills it has had.
    pub fills: u32,
}

/// Where a standard stream's descriptor goes (#1019).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StdTarget {
    /// A file or a pipe.
    File,
    /// A character device: the console, NUL (`_isatty`).
    Console,
    /// OTW's log, in place of a console the process has not got: what
    /// is written there goes on as it comes.
    Log,
}

/// Whether standard stream `fd` (0 stdin, 1 stdout, 2 stderr) keeps its
/// bytes in `buffer`, as Windows' run-times do (ucrtbase.dll and
/// msvcrt.dll, Windows Server 2025 and 2022: probe999.c `std1019`, run
/// 50516063300, `testdata/probe1019-std-*.txt`). On a file or a pipe
/// stdin and stdout have the run-time's 4096 bytes (stdin's fills read
/// that much: a file's position 4096 after one fgetc), stderr none in
/// the UCRT but MSVCRT's has them too; on the console each call's text
/// goes at once. setvbuf's buffer holds on any of them (the console's
/// too); `_IONBF` makes a stream for reading fill two bytes at a time.
pub fn standard_buffered(fd: i32, target: StdTarget, msvcrt: bool, buffer: &StreamBuffer) -> bool {
    match target {
        StdTarget::Log => false,
        // (Its reads are the console's lines.)
        StdTarget::Console => fd != 0 && buffer.size.is_some(),
        StdTarget::File => fd != 2 || msvcrt || buffer.size.is_some(),
    }
}

/// What setvbuf makes of its mode and size: (unbuffered, size), or None
/// for EINVAL (a mode that is none of the three; a size under 2 or over
/// INT_MAX). A size is rounded down to an even one; `_IOLBF` is
/// `_IOFBF`.
pub fn setvbuf_mode(mode: u32, size: u64) -> Option<(bool, usize)> {
    match mode {
        IONBF => Some((true, 0)),
        IOFBF | IOLBF if (2..=i32::MAX as u64).contains(&size) => Some((false, (size & !1) as usize)),
        _ => None,
    }
}

impl StreamBuffer {
    /// How many bytes it holds (`_bufsiz`).
    pub fn bufsiz(&self) -> usize {
        if self.unbuffered {
            UNBUFFERED
        } else {
            self.size.unwrap_or(INTERNAL_BUFSIZ)
        }
    }

    /// How many raw bytes the next fill reads.
    pub fn fill_size(&self) -> usize {
        if self.small {
            SMALL_BUFSIZ
        } else {
            self.bufsiz()
        }
    }

    /// The fill's text not yet taken (`_cnt`).
    pub fn left(&self) -> usize {
        self.read.len() - self.taken
    }

    /// Take up to `count` bytes of the fill's text.
    pub fn take(&mut self, count: usize) -> &[u8] {
        let from = self.taken;
        self.taken += count.min(self.left());
        &self.read[from..self.taken]
    }

    /// A fill read `text` (`raw` the bytes it was made of; `ended`: the
    /// descriptor's read stopped at a Ctrl+Z).
    pub fn filled(&mut self, text: Vec<u8>, raw_ends_cr: bool, ended: bool, translated: bool) {
        self.made = true;
        self.small = false;
        self.cr_read = translated && !ended && raw_ends_cr && text.last() == Some(&b'\n');
        if translated && ended && !text.is_empty() && self.read_only {
            self.ctrlz = true;
        }
        self.read = text;
        self.taken = 0;
        self.fills = self.fills.wrapping_add(1).max(1);
    }

    /// Forget the fill (fseek): the next read fills anew.
    pub fn positioned(&mut self) {
        self.read.clear();
        self.taken = 0;
        self.ctrlz = false;
        self.cr_read = false;
        // (A stream for reading alone reads less at first: the run-time
        // takes it for a seek before a few reads.)
        self.small = self.read_only && self.made && self.size.is_none() && !self.unbuffered;
    }

    /// Put `byte` back before `taken` when a fill is there (#3085):
    /// Some(true) when it went in, Some(false) at the fill's start, None
    /// when there is no fill.
    pub fn unget(&mut self, byte: u8) -> Option<bool> {
        if self.unbuffered || !self.write.is_empty() || self.read.is_empty() {
            return None;
        }
        if self.taken == 0 {
            return Some(false);
        }
        self.taken -= 1;
        if self.read[self.taken] != byte {
            self.read[self.taken] = byte;
            self.fills = self.fills.wrapping_add(1).max(1);
        }
        Some(true)
    }

    /// Move to `target` inside the fill when a read-only binary stream
    /// holds it (`at`: the descriptor's position, #3085).
    pub fn seek_within(&mut self, at: u64, target: u64) -> bool {
        if !self.read_only || self.unbuffered || !self.write.is_empty() || self.read.is_empty() || at < self.read.len() as u64 {
            return false;
        }
        let start = at - self.read.len() as u64;
        if !(start..at).contains(&target) {
            return false;
        }
        self.taken = (target - start) as usize;
        true
    }

    /// ftell of a stream in read mode, `at` being the descriptor's
    /// position and `end` its file's size, `text` whether reads translate.
    /// The run-time's rule, as Windows' answers show it: the position
    /// the fill was read from, worked out from where the descriptor is,
    /// plus what was taken of it, each LF counted as two in text mode.
    /// In text mode the fill's raw size is only known at the file's end
    /// (the text and its LFs again, and the Ctrl+Z when one ended a fill
    /// of a stream for reading); elsewhere it is taken to be the buffer's
    /// size, or 512 for a fill of no more than 512 in the run-time's own
    /// buffer: so a fill a Ctrl+Z cut short makes ftell wrong, as on
    /// Windows (a Ctrl+Z at 100 of 10000 bytes: 3585 after one
    /// character).
    pub fn read_position(&self, at: u64, end: u64, text: bool) -> u64 {
        let left = self.left() as u64;
        if left == 0 {
            return at;
        }
        if self.unbuffered {
            return at.saturating_sub(left);
        }
        let lfs = |bytes: &[u8]| bytes.iter().filter(|&&b| b == b'\n').count() as u64;
        let taken = &self.read[..self.taken];
        let mut position = taken.len() as u64;
        let mut read = self.read.len() as u64;
        if text {
            position += lfs(taken);
            if at == end {
                read += lfs(&self.read) + u64::from(self.ctrlz);
            } else {
                read = if read <= SMALL_BUFSIZ as u64 && self.size.is_none() { SMALL_BUFSIZ as u64 } else { self.bufsiz() as u64 };
                read += u64::from(self.cr_read);
            }
        }
        (at + position).saturating_sub(read)
    }

    /// ftell of a stream with writes waiting: the descriptor's position
    /// and them, each LF two in text mode.
    pub fn write_position(&self, at: u64, text: bool) -> u64 {
        let lfs = if text { self.write.iter().filter(|&&b| b == b'\n').count() } else { 0 };
        at + (self.write.len() + lfs) as u64
    }

    /// Put `bytes` in the buffer as fwrite does; what goes to the
    /// descriptor on the way, in order: `Flush` the bytes waiting,
    /// `Direct` a part written past the buffer (a whole number of
    /// buffers, when the buffer is empty and as much comes).
    pub fn plan_write(&mut self, mut bytes: &[u8]) -> Vec<Out> {
        let size = self.bufsiz();
        let mut out = Vec::new();
        self.made = true;
        while !bytes.is_empty() {
            let room = size.saturating_sub(self.write.len());
            if !self.write.is_empty() && room > 0 || self.write.is_empty() && bytes.len() < size {
                let n = room.min(bytes.len());
                self.write.extend_from_slice(&bytes[..n]);
                bytes = &bytes[n..];
            } else if self.write.is_empty() {
                let n = bytes.len() - bytes.len() % size;
                out.push(Out::Direct(bytes[..n].to_vec()));
                bytes = &bytes[n..];
            } else {
                out.push(Out::Flush(core::mem::take(&mut self.write)));
            }
        }
        out
    }
}

/// What a write sends to the descriptor (`StreamBuffer::plan_write`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Out {
    Flush(Vec<u8>),
    Direct(Vec<u8>),
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;

    use super::*;

    #[test]
    fn setvbuf_rounds_sizes_down_to_even_and_refuses_what_windows_refuses() {
        assert_eq!(setvbuf_mode(IOFBF, 3), Some((false, 2)));
        assert_eq!(setvbuf_mode(IOLBF, 513), Some((false, 512)));
        assert_eq!(setvbuf_mode(IONBF, 0), Some((true, 0)));
        assert_eq!(setvbuf_mode(IOFBF, 1), None);
        assert_eq!(setvbuf_mode(IOFBF, 0), None);
        assert_eq!(setvbuf_mode(5, 100), None);
    }

    /// The fill case of probe999.c: a byte at a time, the buffer is
    /// written when it is full and one more comes.
    #[test]
    fn a_full_buffer_is_written_when_the_next_byte_comes() {
        let mut buffer = StreamBuffer::default();
        for _ in 0..4096 {
            assert!(buffer.plan_write(b"x").is_empty());
        }
        assert_eq!(buffer.plan_write(b"y"), [Out::Flush(vec![b'x'; 4096])]);
        assert_eq!(buffer.write, b"y");
        // 9000 after it: the buffer filled, written, a buffer's worth
        // past it, the rest kept.
        let mut buffer = StreamBuffer::default();
        buffer.plan_write(b"a");
        let out = buffer.plan_write(&[b'z'; 9000]);
        assert_eq!(out.iter().map(|o| match o { Out::Flush(b) | Out::Direct(b) => b.len() }).collect::<Vec<_>>(), [4096, 4096]);
        assert_eq!(buffer.write.len(), 809);
        assert_eq!(buffer.write_position(8192, false), 9001);
    }

    #[test]
    fn unget_writes_before_taken_and_refuses_at_a_fills_start() {
        let mut buffer = StreamBuffer { read_only: true, ..Default::default() };
        assert_eq!(buffer.unget(b'q'), None);
        buffer.filled(b"ab\ncd\nef".to_vec(), false, false, true);
        assert_eq!(buffer.unget(b'q'), Some(false));
        assert_eq!(buffer.take(3), b"ab\n");
        let fills = buffer.fills;
        assert_eq!(buffer.unget(b'\n'), Some(true));
        assert_eq!((buffer.taken, buffer.fills, buffer.read_position(10, 10, true)), (2, fills, 2));
        assert_eq!(buffer.take(1), b"\n");
        assert_eq!(buffer.unget(b'x'), Some(true));
        assert_eq!((buffer.taken, buffer.fills, buffer.read_position(10, 10, true)), (2, fills + 1, 3));
        assert_eq!(buffer.take(2), b"xc");
    }

    #[test]
    fn seek_within_moves_inside_a_read_only_binary_fill() {
        let mut buffer = StreamBuffer { read_only: true, ..Default::default() };
        buffer.filled(b"ab\r\ncd\r\nef".to_vec(), false, false, false);
        assert_eq!(buffer.take(3), b"ab\r");
        assert_eq!(buffer.unget(b'\n'), Some(true));
        assert!(buffer.seek_within(10, 2));
        assert_eq!(buffer.take(2), b"\n\n");
        assert!(buffer.seek_within(10, 0));
        assert_eq!(buffer.unget(b'q'), Some(false));
        assert!(!buffer.seek_within(10, 10));
        assert!(!buffer.seek_within(12, 1));

        let mut update = StreamBuffer { read_only: false, ..Default::default() };
        update.filled(b"abcd".to_vec(), false, false, false);
        assert!(!update.seek_within(4, 0));
    }
}
