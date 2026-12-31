//! A file descriptor's translation mode (#942): text, binary, or one of
//! the Unicode modes, as the C run-time's low-level I/O keeps it for each
//! descriptor, and what each does to the bytes written and read.
//!
//! As Windows Server 2025's ucrtbase.dll and MSVCRT.DLL did it
//! (`scripts/windows-oracle/crtlocale.c`'s `streams` part,
//! `testdata/crtlocale-streams-*.txt`, replayed in `textmode_tests.rs`):
//!
//! - text: a line feed written is CR LF ("a\nb\r\n" is `610d0a620d0d0a`,
//!   a CR or Ctrl+Z alone as it is), and `_write` counts the bytes it was
//!   given; read, CR LF is a line feed, a CR before anything else (or at
//!   the end) stays, and Ctrl+Z ends the file;
//! - binary: the bytes as they are;
//! - UTF-16 (`_O_U16TEXT`, `_O_WTEXT`, "ccs=UTF-16LE" and "ccs=UNICODE"):
//!   what is written is UTF-16 units, a line feed unit CR LF units;
//!   `fwrite`'s bytes too are taken as units ("zz" is the unit U+7A7A);
//! - UTF-8 (`_O_U8TEXT`, "ccs=UTF-8"): the units written become UTF-8,
//!   with CR LF for a line feed ("zz" written is U+7A7A's `e7a9ba`).
//!
//! Narrow output (`fputs`, `fputc`, `fprintf`) to a Unicode mode fails
//! with EINVAL; wide output (`fputwc`, `fputws`, `fwprintf`) to any mode
//! but text is UTF-16 units, to text converted in the locale.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

/// `_O_TEXT`, `_O_BINARY` and the Unicode modes, as `_open`, `_setmode`
/// and `_set_fmode` take them.
pub const O_TEXT: u32 = 0x4000;
pub const O_BINARY: u32 = 0x8000;
pub const O_WTEXT: u32 = 0x1_0000;
pub const O_U16TEXT: u32 = 0x2_0000;
pub const O_U8TEXT: u32 = 0x4_0000;

/// A descriptor's translation mode.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Mode {
    #[default]
    Text,
    Binary,
    /// `_O_U16TEXT` or `_O_WTEXT` (`_setmode` answers `_O_WTEXT` for
    /// both).
    Utf16,
    /// `_O_U8TEXT`.
    Utf8,
}

impl Mode {
    /// The mode a flag names (`_setmode`'s, `_open`'s translation bits):
    /// None for no such flag or more than one.
    pub fn of_flag(flag: u32) -> Option<Self> {
        Some(match flag {
            O_TEXT => Mode::Text,
            O_BINARY => Mode::Binary,
            O_WTEXT | O_U16TEXT => Mode::Utf16,
            O_U8TEXT => Mode::Utf8,
            _ => return None,
        })
    }

    /// The mode `_open`'s flags ask for, if any.
    pub fn of_open_flags(flags: u32) -> Option<Self> {
        Self::of_flag(flags & (O_TEXT | O_BINARY | O_WTEXT | O_U16TEXT | O_U8TEXT))
    }

    /// What `_setmode` answers for the mode it changes: MSVCRT.DLL says
    /// `_O_WTEXT` for UTF-8 too.
    pub fn flag(self, msvcrt: bool) -> u32 {
        match self {
            Mode::Text => O_TEXT,
            Mode::Binary => O_BINARY,
            Mode::Utf16 => O_WTEXT,
            Mode::Utf8 if msvcrt => O_WTEXT,
            Mode::Utf8 => O_U8TEXT,
        }
    }

    /// Whether it is one of the Unicode modes (narrow output fails).
    pub fn unicode(self) -> bool {
        matches!(self, Mode::Utf16 | Mode::Utf8)
    }
}

/// What an `fopen` mode string asks for: the translation (None: `_fmode`
/// decides) and the Unicode encoding of a "ccs=" part, with whether that
/// part names one the run-time knows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct OpenMode {
    pub mode: Option<Mode>,
    /// "ccs=UTF-8", "ccs=UTF-16LE" or "ccs=UNICODE" (`Unicode`).
    pub ccs: Option<Ccs>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ccs {
    Utf8,
    Utf16,
    /// "ccs=UNICODE": UTF-16 when written; read, what the file's byte
    /// order mark says, and without one the bytes as narrow text.
    Unicode,
}

/// Parse an `fopen` mode: "b" binary, "t" text, a "ccs=" part after a
/// comma. None for a "ccs=" the run-time does not know ("ccs=ANSI":
/// EINVAL and no stream).
pub fn open_mode(mode: &[u8]) -> Option<OpenMode> {
    let text = String::from_utf8_lossy(mode);
    let (flags, rest) = match text.split_once(',') {
        Some((flags, rest)) => (flags, Some(rest)),
        None => (&*text, None),
    };
    let mut mode = if flags.contains('b') {
        Some(Mode::Binary)
    } else if flags.contains('t') {
        Some(Mode::Text)
    } else {
        None
    };
    let mut ccs = None;
    if let Some(rest) = rest {
        let rest = rest.trim();
        if let Some(name) = rest.strip_prefix("ccs=").or_else(|| rest.strip_prefix("ccs =")) {
            ccs = Some(match name.trim().to_ascii_uppercase().as_str() {
                "UTF-8" => Ccs::Utf8,
                "UTF-16LE" => Ccs::Utf16,
                "UNICODE" => Ccs::Unicode,
                _ => return None,
            });
        }
    }
    // A binary stream stays binary whatever "ccs=" says ("wb, ccs=UTF-8"
    // writes as "wb" does).
    if mode == Some(Mode::Binary) {
        ccs = None;
    } else if let Some(ccs) = ccs {
        mode = Some(match ccs {
            Ccs::Utf8 => Mode::Utf8,
            Ccs::Utf16 | Ccs::Unicode => Mode::Utf16,
        });
    }
    Some(OpenMode { mode, ccs })
}

impl Ccs {
    /// The byte order mark a stream opened for writing begins with.
    pub fn mark(self) -> &'static [u8] {
        match self {
            Ccs::Utf8 => &[0xEF, 0xBB, 0xBF],
            Ccs::Utf16 | Ccs::Unicode => &[0xFF, 0xFE],
        }
    }

    /// The mode of a stream opened for reading whose file begins with
    /// `start`, and how many bytes of it are a byte order mark: a mark
    /// wins over the name ("ccs=UTF-8" of a file with FF FE is UTF-16).
    pub fn reading(self, start: &[u8]) -> (Mode, usize) {
        if start.starts_with(&[0xFF, 0xFE]) {
            return (Mode::Utf16, 2);
        }
        if start.starts_with(&[0xEF, 0xBB, 0xBF]) {
            return (Mode::Utf8, 3);
        }
        match self {
            Ccs::Utf8 => (Mode::Utf8, 0),
            Ccs::Utf16 => (Mode::Utf16, 0),
            Ccs::Unicode => (Mode::Text, 0),
        }
    }
}

/// The bytes a descriptor in `mode` writes for `bytes` given to it.
pub fn written(mode: Mode, bytes: &[u8]) -> Vec<u8> {
    match mode {
        Mode::Binary => bytes.to_vec(),
        Mode::Text => {
            let mut out = Vec::with_capacity(bytes.len() + bytes.len() / 8);
            for &b in bytes {
                if b == b'\n' {
                    out.push(b'\r');
                }
                out.push(b);
            }
            out
        }
        Mode::Utf16 | Mode::Utf8 => {
            let units = crlf_units(&units_of(bytes));
            match mode {
                Mode::Utf16 => units.iter().flat_map(|u| u.to_le_bytes()).collect(),
                _ => String::from_utf16_lossy(&units).into_bytes(),
            }
        }
    }
}

/// UTF-16 units of bytes (an odd last byte left out).
fn units_of(bytes: &[u8]) -> Vec<u16> {
    bytes.chunks_exact(2).map(|pair| u16::from_le_bytes([pair[0], pair[1]])).collect()
}

/// A line feed unit as CR LF.
fn crlf_units(units: &[u16]) -> Vec<u16> {
    let mut out = Vec::with_capacity(units.len());
    for &unit in units {
        if unit == 0x0A {
            out.push(0x0D);
        }
        out.push(unit);
    }
    out
}

/// What a text-mode read makes of `raw`, the bytes read: CR LF is LF,
/// Ctrl+Z ends it. `next` gives the byte after a CR that is the last of
/// `raw` (None at the end of the file); it says whether that byte was
/// used (a LF) or is to be read again. Returns the text and whether a
/// Ctrl+Z ended it.
pub fn read_text(raw: &[u8], mut next: impl FnMut() -> Option<u8>, mut unread: impl FnMut(u8)) -> (Vec<u8>, bool) {
    let mut out = Vec::with_capacity(raw.len());
    let mut i = 0;
    while i < raw.len() {
        let b = raw[i];
        if b == 0x1A {
            return (out, true);
        }
        if b == b'\r' {
            match raw.get(i + 1) {
                Some(b'\n') => {
                    out.push(b'\n');
                    i += 2;
                    continue;
                }
                Some(_) => out.push(b'\r'),
                None => match next() {
                    Some(b'\n') => out.push(b'\n'),
                    Some(other) => {
                        out.push(b'\r');
                        unread(other);
                    }
                    None => out.push(b'\r'),
                },
            }
            i += 1;
            continue;
        }
        out.push(b);
        i += 1;
    }
    (out, false)
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::*;

    #[test]
    fn modes_by_flag_and_by_fopen_mode() {
        assert_eq!(Mode::of_flag(O_U16TEXT), Some(Mode::Utf16));
        assert_eq!(Mode::of_flag(0x1234), None);
        assert_eq!(Mode::of_open_flags(0x0301 | O_BINARY), Some(Mode::Binary));
        assert_eq!(Mode::of_open_flags(0x0301), None);
        assert_eq!(Mode::Utf8.flag(false), O_U8TEXT);
        assert_eq!(Mode::Utf8.flag(true), O_WTEXT);
        assert_eq!(Mode::Utf16.flag(false), O_WTEXT);
        assert_eq!(open_mode(b"w"), Some(OpenMode { mode: None, ccs: None }));
        assert_eq!(open_mode(b"wt"), Some(OpenMode { mode: Some(Mode::Text), ccs: None }));
        assert_eq!(open_mode(b"w+b"), Some(OpenMode { mode: Some(Mode::Binary), ccs: None }));
        assert_eq!(open_mode(b"w, ccs=UTF-8"), Some(OpenMode { mode: Some(Mode::Utf8), ccs: Some(Ccs::Utf8) }));
        assert_eq!(open_mode(b"wt,ccs=UTF-8"), Some(OpenMode { mode: Some(Mode::Utf8), ccs: Some(Ccs::Utf8) }));
        assert_eq!(open_mode(b"w, ccs=UNICODE"), Some(OpenMode { mode: Some(Mode::Utf16), ccs: Some(Ccs::Unicode) }));
        assert_eq!(open_mode(b"wb, ccs=UTF-8"), Some(OpenMode { mode: Some(Mode::Binary), ccs: None }));
        assert_eq!(open_mode(b"w, ccs=ANSI"), None);
    }

    #[test]
    fn what_each_mode_writes_and_reads() {
        assert_eq!(written(Mode::Text, b"a\nb\r\n\x1a"), b"a\r\nb\r\r\n\x1a");
        assert_eq!(written(Mode::Binary, b"a\n"), b"a\n");
        assert_eq!(written(Mode::Utf16, &[0x61, 0, 0x0A, 0, 0x7A, 0x7A]), [0x61, 0, 0x0D, 0, 0x0A, 0, 0x7A, 0x7A]);
        assert_eq!(written(Mode::Utf8, &[0x42, 0x01, 0x0A, 0, 0x7A, 0x7A]), b"\xC5\x82\r\n\xE7\xA9\xBA");
        let none = || None;
        assert_eq!(read_text(b"a\r\nb\rc\r\r\nd\x1ae", none, |_| ()), (b"a\nb\rc\r\nd".to_vec(), true));
        assert_eq!(read_text(b"a\r", none, |_| ()), (b"a\r".to_vec(), false));
        let mut put_back = Vec::new();
        assert_eq!(read_text(b"a\r", || Some(b'x'), |b| put_back.push(b)), (b"a\r".to_vec(), false));
        assert_eq!(put_back, b"x");
        assert_eq!(read_text(b"a\r", || Some(b'\n'), |_| unreachable!()), (b"a\n".to_vec(), false));
        assert_eq!(Ccs::Utf8.reading(&[0xFF, 0xFE, 0x61]), (Mode::Utf16, 2));
        assert_eq!(Ccs::Unicode.reading(&[0xEF, 0xBB, 0xBF]), (Mode::Utf8, 3));
        assert_eq!(Ccs::Unicode.reading(b"a\0"), (Mode::Text, 0));
        assert_eq!(Ccs::Utf16.reading(b"a\0"), (Mode::Utf16, 0));
    }
}
