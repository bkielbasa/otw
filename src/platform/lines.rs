//! Programs' standard output and error, as whole lines (#159).
//!
//! On the bare-metal kernel what a program writes to stdout or stderr
//! without a console goes to the kernel's log, one log line a write.
//! msvcrt's stderr is unbuffered: VLC's messages came one `fputc` at a
//! time, each byte its own line on the serial port (`c\r\nh\r\na\r\n...`),
//! and VLC's start-up took 40 s on bare metal against 1.6 s headless.
//! [`Lines`] gathers the bytes and hands out whole lines (or a long piece
//! of one, so nothing waits for ever).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

/// A line longer than this goes out in pieces.
pub const LONGEST: usize = 1024;

/// Bytes written, waiting for the end of their line.
#[derive(Default, Debug)]
pub struct Lines {
    pending: Vec<u8>,
}

impl Lines {
    pub const fn new() -> Self {
        Self { pending: Vec::new() }
    }

    /// Take `bytes`; `line` gets each line they complete (without its
    /// line break) and each [`LONGEST`] bytes of a line that goes on.
    pub fn write(&mut self, bytes: &[u8], line: &mut dyn FnMut(&[u8])) {
        for &b in bytes {
            if b == b'\n' {
                let text = core::mem::take(&mut self.pending);
                line(text.strip_suffix(b"\r").unwrap_or(&text));
                continue;
            }
            self.pending.push(b);
            if self.pending.len() >= LONGEST {
                line(&core::mem::take(&mut self.pending));
            }
        }
    }

    /// Hand out what is waiting (a line not ended yet), if anything.
    pub fn flush(&mut self, line: &mut dyn FnMut(&[u8])) {
        if !self.pending.is_empty() {
            line(&core::mem::take(&mut self.pending));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lines(writes: &[&[u8]]) -> (Vec<String>, Lines) {
        let mut out = Vec::new();
        let mut l = Lines::new();
        for w in writes {
            l.write(w, &mut |line| out.push(String::from_utf8_lossy(line).into_owned()));
        }
        (out, l)
    }

    #[test]
    fn bytes_written_one_at_a_time_make_one_line() {
        // VLC's stderr: fputc after fputc.
        let text = b"chain filter error: Too high level of recursion (3)\r\n";
        let writes: Vec<&[u8]> = text.chunks(1).collect();
        let (out, l) = lines(&writes);
        assert_eq!(out, ["chain filter error: Too high level of recursion (3)"]);
        assert!(l.pending.is_empty());
    }

    #[test]
    fn a_write_of_several_lines_gives_each_and_keeps_the_rest() {
        let (out, mut l) = lines(&[b"one\ntwo\nthr", b"ee"]);
        assert_eq!(out, ["one", "two"]);
        let mut rest = Vec::new();
        l.flush(&mut |line| rest.push(line.to_vec()));
        assert_eq!(rest, [b"three".to_vec()]);
        l.flush(&mut |_| panic!("nothing is left"));
    }

    #[test]
    fn a_line_that_never_ends_goes_out_in_pieces() {
        let long = vec![b'x'; LONGEST * 2 + 5];
        let (out, l) = lines(&[&long]);
        assert_eq!(out.len(), 2);
        assert!(out.iter().all(|line| line.len() == LONGEST));
        assert_eq!(l.pending.len(), 5);
    }
}
