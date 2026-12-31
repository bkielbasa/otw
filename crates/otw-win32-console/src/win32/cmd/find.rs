//! `find`: the lines of files (or of the standard input) that have a
//! string, or that do not, or how many.
//!
//! A file is read a part at a time and its lines looked at as they come
//! (#1842): read whole, a 96 MB installer kept the command prompt's
//! process (and its window) for seconds, the work between its reads done
//! with the process's lock. Each read gives the lock up (ReadFile's disk
//! part, `slow::io`); what is done between two is one part's lines.
//!
//! What a line is, as measured on Windows (`pipe1621.cmd` round 7, run
//! 51498632188 and 51499001512, Server 2025 and 2022): a line ends at an
//! LF or at a NUL; a CR right before an LF is not part of it (a CR alone
//! is a character, as a Ctrl+Z is: neither ends the file); what follows
//! the last end is a line if it is not empty. A file that starts with the
//! UTF-16 mark (FF FE) is UTF-16 text, its lines ending at U+000A or
//! U+0000. "" is in no line: `find /c /v ""` counts every line, `find /c
//! ""` none. A program is lines too: Server 2025's 360,448-byte
//! notepad.exe is 83,038 of them, its 82,317 NULs and 722 LFs but one (the
//! one less is not explained). (Windows also reads a file without the mark as
//! UTF-16 when it looks like it, as IsTextUnicode guesses: `a\nb\nc\nd\n`
//! is one line of four Gurmukhi letters there; not done here.)

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::files::Args;
use super::host::{Handle, OpenMode};
use super::{Cmd, Io};

#[cfg(test)]
mod tests;

/// How much of a file is read at once.
const PART: usize = 64 * 1024;

/// What the lines found are printed as, gathered up to this much.
const OUT: usize = 64 * 1024;

/// A file's (or the standard input's) lines, given a part at a time.
#[derive(Default)]
pub(super) struct Lines {
    /// UTF-16 (the file started with its mark), once its first two bytes
    /// were seen.
    wide: Option<bool>,
    /// Bytes read before the kind was known, or a UTF-16 unit's first
    /// byte.
    held: Vec<u8>,
    /// The line so far: bytes, or UTF-16 units as pairs of bytes.
    line: Vec<u8>,
}

/// One of the lines: its bytes (in its file's code page) or UTF-16 units.
pub(super) enum Line<'a> {
    Bytes(&'a [u8]),
    Wide(&'a [u16]),
}

impl Lines {
    /// The lines `bytes` ends, after what came before, each to `each`.
    pub fn feed(&mut self, bytes: &[u8], each: &mut dyn FnMut(Line<'_>)) {
        let wide = match self.wide {
            Some(wide) => wide,
            None => {
                self.held.extend_from_slice(bytes);
                if self.held.len() < 2 {
                    return;
                }
                let wide = self.held.starts_with(&[0xFF, 0xFE]);
                self.wide = Some(wide);
                let mut held = core::mem::take(&mut self.held);
                if wide {
                    held.drain(..2);
                }
                return self.feed(&held, each);
            }
        };
        if !wide {
            let mut start = 0;
            for (i, &byte) in bytes.iter().enumerate() {
                if byte == b'\n' || byte == 0 {
                    self.line.extend_from_slice(&bytes[start..i]);
                    if byte == b'\n' && self.line.last() == Some(&b'\r') {
                        self.line.pop();
                    }
                    each(Line::Bytes(&self.line));
                    self.line.clear();
                    start = i + 1;
                }
            }
            self.line.extend_from_slice(&bytes[start..]);
            return;
        }
        let mut units: Vec<u8> = core::mem::take(&mut self.held);
        units.extend_from_slice(bytes);
        let whole = units.len() / 2 * 2;
        for pair in units[..whole].chunks_exact(2) {
            let unit = u16::from_le_bytes([pair[0], pair[1]]);
            if unit == 0x0A || unit == 0 {
                let mut line: Vec<u16> = self.line.chunks_exact(2).map(|p| u16::from_le_bytes([p[0], p[1]])).collect();
                if unit == 0x0A && line.last() == Some(&0x0D) {
                    line.pop();
                }
                each(Line::Wide(&line));
                self.line.clear();
            } else {
                self.line.extend_from_slice(pair);
            }
        }
        self.held = units[whole..].to_vec();
    }

    /// The end: what follows the last line's end, if anything.
    pub fn finish(&mut self, each: &mut dyn FnMut(Line<'_>)) {
        if self.wide.is_none() {
            // (Fewer than two bytes: not UTF-16.)
            self.wide = Some(false);
            let held = core::mem::take(&mut self.held);
            self.feed(&held, each);
        }
        if self.line.is_empty() {
            return;
        }
        if self.wide == Some(true) {
            let line: Vec<u16> = self.line.chunks_exact(2).map(|p| u16::from_le_bytes([p[0], p[1]])).collect();
            each(Line::Wide(&line));
        } else {
            each(Line::Bytes(&self.line));
        }
        self.line.clear();
    }
}

/// What `find` looks for.
struct Query {
    needle: String,
    invert: bool,
    count: bool,
    number: bool,
    ignore_case: bool,
}

impl Query {
    /// Whether `line` is printed (counted): it has the string, or with
    /// `/v` it has not. "" is in no line.
    fn takes(&self, line: &str) -> bool {
        let found = !self.needle.is_empty()
            && if self.ignore_case { line.to_lowercase().contains(&self.needle.to_lowercase()) } else { line.contains(&self.needle) };
        found != self.invert
    }
}

impl Cmd<'_> {
    /// `find [/v] [/c] [/n] [/i] "string" [files]`.
    pub(super) fn find(&mut self, args: &str, io: Io) -> i32 {
        let args = Args::parse(args);
        let Some(first) = args.words.first().filter(|w| w.starts_with('"') && w.len() >= 2 && w.ends_with('"')) else {
            self.errln(io, "FIND: Parameter format not correct");
            return 2;
        };
        let query = Query {
            needle: first[1..first.len() - 1].replace("\"\"", "\""),
            invert: args.has("v"),
            count: args.has("c"),
            number: args.has("n"),
            ignore_case: args.has("i"),
        };
        let files = args.words[1..].to_vec();
        let mut found_any = false;
        let mut ok = true;
        if files.is_empty() {
            let hits = self.find_in(io.stdin, &query, io);
            if query.count {
                self.out(io, &format!("{hits}\r\n"));
            }
            found_any = hits > 0;
        }
        let missing = |name: &str| format!("File not found - {}", name.to_uppercase());
        for name in &files {
            let found = self.input_names(name, io, &missing);
            ok &= !found.is_empty();
            for file in found {
                let full = self.full_path(&file);
                let handle = if self.is_dir(&full) { None } else { self.host.open(&full, OpenMode::Read).ok() };
                let Some(handle) = handle else {
                    self.errln(io, &missing(&file));
                    ok = false;
                    continue;
                };
                if !query.count {
                    self.out(io, &format!("\r\n---------- {}\r\n", file.to_uppercase()));
                }
                let hits = self.find_in(handle, &query, io);
                self.host.close(handle);
                if query.count {
                    self.out(io, &format!("\r\n---------- {}: {hits}\r\n", file.to_uppercase()));
                }
                found_any |= hits > 0;
            }
        }
        if !ok {
            2
        } else if found_any {
            0
        } else {
            1
        }
    }

    /// The lines of `input` that `query` takes, printed (unless it counts
    /// them) as they are found: how many.
    fn find_in(&mut self, input: Handle, query: &Query, io: Io) -> u64 {
        let mut lines = Lines::default();
        let mut buffer = vec![0u8; PART];
        let mut out = String::new();
        let mut hits = 0u64;
        let mut number = 0u64;
        let mut done = false;
        while !done {
            let n = match self.host.read(input, &mut buffer) {
                Ok(n) => n,
                Err(_) => 0,
            };
            let mut texts: Vec<String> = Vec::new();
            {
                let host = &mut self.host;
                let mut each = |line: Line<'_>| {
                    texts.push(match line {
                        Line::Bytes(bytes) => host.decode(bytes),
                        Line::Wide(units) => String::from_utf16_lossy(units),
                    })
                };
                if n == 0 {
                    lines.finish(&mut each);
                    done = true;
                } else {
                    lines.feed(&buffer[..n], &mut each);
                }
            }
            for text in texts {
                number += 1;
                if !query.takes(&text) {
                    continue;
                }
                hits += 1;
                if !query.count {
                    if query.number {
                        out.push_str(&format!("[{number}]"));
                    }
                    out.push_str(&text);
                    out.push_str("\r\n");
                }
            }
            if out.len() >= OUT || (done && !out.is_empty()) {
                self.out(io, &core::mem::take(&mut out));
            }
        }
        hits
    }
}
