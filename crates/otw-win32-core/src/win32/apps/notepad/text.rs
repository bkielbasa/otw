//! A text file's bytes and Notepad's text: which encoding a file is in
//! (its byte order mark, else what its bytes look like), which line ending
//! it uses, and the way back, so a file opened and saved unchanged is the
//! same bytes.
//!
//! Inside Notepad the text is UTF-16 with CR LF between lines (what the
//! Edit control shows); the file's own line ending is kept beside it and
//! put back as the file is written. A file that mixes line endings comes
//! back with the one it uses most.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

/// How a file's characters are stored.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Encoding {
    /// The ANSI code page (a byte a character).
    Ansi,
    Utf8,
    Utf16Le,
    Utf16Be,
}

/// What ends a line.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Eol {
    CrLf,
    Lf,
    Cr,
}

impl Eol {
    /// As the status bar and the Format menu name it.
    pub fn label(self) -> &'static str {
        match self {
            Eol::CrLf => "Windows (CRLF)",
            Eol::Lf => "Unix (LF)",
            Eol::Cr => "Classic Mac (CR)",
        }
    }

    fn units(self) -> &'static [u16] {
        match self {
            Eol::CrLf => &[0x0D, 0x0A],
            Eol::Lf => &[0x0A],
            Eol::Cr => &[0x0D],
        }
    }
}

/// A file's form: its encoding, whether it starts with a byte order mark,
/// and its line ending.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Format {
    pub encoding: Encoding,
    pub bom: bool,
    pub eol: Eol,
}

impl Default for Format {
    /// A new document's: UTF-8 without a mark, Windows line endings.
    fn default() -> Self {
        Format { encoding: Encoding::Utf8, bom: false, eol: Eol::CrLf }
    }
}

impl Format {
    /// The encoding as the status bar and the Format menu name it.
    pub fn encoding_label(&self) -> &'static str {
        match (self.encoding, self.bom) {
            (Encoding::Ansi, _) => "ANSI",
            (Encoding::Utf8, false) => "UTF-8",
            (Encoding::Utf8, true) => "UTF-8 with BOM",
            (Encoding::Utf16Le, _) => "UTF-16 LE",
            (Encoding::Utf16Be, _) => "UTF-16 BE",
        }
    }
}

/// A file read: its text for the Edit control and the form it was in.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Loaded {
    pub units: Vec<u16>,
    pub format: Format,
    /// It mixed line endings: saving it makes them all `format.eol`.
    pub mixed: bool,
}

/// Whether `bytes` (without a mark, an even number of them) look like
/// UTF-16 of `little` byte order: text in the Latin alphabets has a zero
/// high byte in most characters, and none in the low byte.
fn looks_utf16(bytes: &[u8], little: bool) -> bool {
    if bytes.len() < 2 || bytes.len() % 2 != 0 {
        return false;
    }
    let pairs = bytes.len() / 2;
    let (high, low) = if little { (1, 0) } else { (0, 1) };
    let zero_high = bytes.chunks_exact(2).filter(|pair| pair[high] == 0).count();
    let zero_low = bytes.chunks_exact(2).filter(|pair| pair[low] == 0).count();
    // (Four in ten high bytes zero, and no NUL characters.)
    zero_high * 10 >= pairs * 4 && zero_low == 0
}

/// The encoding of a file's bytes and whether they start with its mark:
/// the mark's (UTF-8, UTF-16 of either order); else UTF-16 when every
/// other byte is mostly zero; else UTF-8 when the bytes are valid UTF-8
/// (plain ASCII is); else the ANSI code page.
pub fn detect(bytes: &[u8]) -> (Encoding, bool) {
    if bytes.starts_with(&[0xEF, 0xBB, 0xBF]) {
        return (Encoding::Utf8, true);
    }
    if bytes.starts_with(&[0xFF, 0xFE]) {
        return (Encoding::Utf16Le, true);
    }
    if bytes.starts_with(&[0xFE, 0xFF]) {
        return (Encoding::Utf16Be, true);
    }
    if looks_utf16(bytes, true) {
        return (Encoding::Utf16Le, false);
    }
    if looks_utf16(bytes, false) {
        return (Encoding::Utf16Be, false);
    }
    if core::str::from_utf8(bytes).is_ok() {
        return (Encoding::Utf8, false);
    }
    (Encoding::Ansi, false)
}

/// How often each line ending occurs in `units`: CR LF, a lone LF, a
/// lone CR.
fn count_eols(units: &[u16]) -> (usize, usize, usize) {
    let (mut crlf, mut lf, mut cr) = (0, 0, 0);
    let mut index = 0;
    while index < units.len() {
        match units[index] {
            0x0D if units.get(index + 1) == Some(&0x0A) => {
                crlf += 1;
                index += 1;
            }
            0x0D => cr += 1,
            0x0A => lf += 1,
            _ => {}
        }
        index += 1;
    }
    (crlf, lf, cr)
}

/// `units` with every line ending (CR LF, LF or CR) written as `eol`.
pub fn with_eol(units: &[u16], eol: Eol) -> Vec<u16> {
    let mut out = Vec::with_capacity(units.len() + units.len() / 16);
    let mut index = 0;
    while index < units.len() {
        match units[index] {
            0x0D => {
                if units.get(index + 1) == Some(&0x0A) {
                    index += 1;
                }
                out.extend_from_slice(eol.units());
            }
            0x0A => out.extend_from_slice(eol.units()),
            unit => out.push(unit),
        }
        index += 1;
    }
    out
}

/// A file's bytes as Notepad's text, in the form [`detect`] finds
/// (`code_page`: the ANSI code page). The line ending is the one used
/// most (CR LF when there is none); every line ends with CR LF in the
/// text.
pub fn decode(bytes: &[u8], code_page: u32) -> Loaded {
    let (encoding, bom) = detect(bytes);
    let body = match (encoding, bom) {
        (Encoding::Utf8, true) => &bytes[3..],
        (Encoding::Utf16Le | Encoding::Utf16Be, true) => &bytes[2..],
        _ => bytes,
    };
    let raw: Vec<u16> = match encoding {
        Encoding::Ansi => crate::win32::unicode::cp_to_wide(code_page, body),
        Encoding::Utf8 => String::from_utf8_lossy(body).encode_utf16().collect(),
        Encoding::Utf16Le => body.chunks_exact(2).map(|pair| u16::from_le_bytes([pair[0], pair[1]])).collect(),
        Encoding::Utf16Be => body.chunks_exact(2).map(|pair| u16::from_be_bytes([pair[0], pair[1]])).collect(),
    };
    let (crlf, lf, cr) = count_eols(&raw);
    let eol = if crlf >= lf && crlf >= cr {
        Eol::CrLf
    } else if lf >= cr {
        Eol::Lf
    } else {
        Eol::Cr
    };
    let mixed = [crlf, lf, cr].iter().filter(|&&count| count > 0).count() > 1;
    let units = if lf == 0 && cr == 0 { raw } else { with_eol(&raw, Eol::CrLf) };
    Loaded { units, format: Format { encoding, bom, eol }, mixed }
}

/// Notepad's text as a file's bytes in `format`. A character the ANSI code
/// page lacks is written `?` ([`fits`] tells beforehand).
pub fn encode(units: &[u16], format: Format, code_page: u32) -> Vec<u8> {
    let converted;
    let (_, lone_lf, lone_cr) = count_eols(units);
    let units = if format.eol == Eol::CrLf && lone_lf == 0 && lone_cr == 0 {
        units
    } else {
        converted = with_eol(units, format.eol);
        &converted
    };
    let mut out = Vec::with_capacity(units.len() * 2 + 3);
    match format.encoding {
        Encoding::Ansi => out.extend(units.iter().map(|&unit| crate::win32::unicode::cp_byte(code_page, unit).unwrap_or(b'?'))),
        Encoding::Utf8 => {
            if format.bom {
                out.extend_from_slice(&[0xEF, 0xBB, 0xBF]);
            }
            out.extend_from_slice(String::from_utf16_lossy(units).as_bytes());
        }
        Encoding::Utf16Le => {
            if format.bom {
                out.extend_from_slice(&[0xFF, 0xFE]);
            }
            out.extend(units.iter().flat_map(|unit| unit.to_le_bytes()));
        }
        Encoding::Utf16Be => {
            if format.bom {
                out.extend_from_slice(&[0xFE, 0xFF]);
            }
            out.extend(units.iter().flat_map(|unit| unit.to_be_bytes()));
        }
    }
    out
}

/// Whether `units` can be written in `encoding` without losing a
/// character: always, but for the ANSI code page.
pub fn fits(units: &[u16], encoding: Encoding, code_page: u32) -> bool {
    encoding != Encoding::Ansi || units.iter().all(|&unit| crate::win32::unicode::cp_byte(code_page, unit).is_some())
}

/// Where the caret is, as the status bar says it: the line and the column,
/// both from 1, counting lines by their CR LF (a wrapped line is one) and
/// a surrogate pair as one column.
pub fn line_column(units: &[u16], caret: usize) -> (usize, usize) {
    let caret = caret.min(units.len());
    let (mut line, mut start) = (1, 0);
    for (index, &unit) in units[..caret].iter().enumerate() {
        if unit == 0x0A {
            line += 1;
            start = index + 1;
        }
    }
    let column = units[start..caret].iter().filter(|unit| !(0xDC00..0xE000).contains(*unit)).count() + 1;
    (line, column)
}

/// How many lines the text has (one more than its line breaks).
pub fn line_count(units: &[u16]) -> usize {
    units.iter().filter(|&&unit| unit == 0x0A).count() + 1
}

/// Where line `line` (from 1) starts; None when the text has fewer.
pub fn line_start(units: &[u16], line: usize) -> Option<usize> {
    if line == 0 {
        return None;
    }
    if line == 1 {
        return Some(0);
    }
    let mut seen = 1;
    for (index, &unit) in units.iter().enumerate() {
        if unit == 0x0A {
            seen += 1;
            if seen == line {
                return Some(index + 1);
            }
        }
    }
    None
}

/// The time and date F5 puts in the text, from the clock's local time
/// (year, month, day, hour, minute): `14:05 2026-12-26`.
pub fn time_date(year: u16, month: u16, day: u16, hour: u16, minute: u16) -> String {
    format!("{hour:02}:{minute:02} {year:04}-{month:02}-{day:02}")
}
