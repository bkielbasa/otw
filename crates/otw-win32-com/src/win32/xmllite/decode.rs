//! The reader's bytes as UTF-16: by the encoding the program named with the
//! input, else by a byte order mark, else by the first characters and the
//! XML declaration. Measured by `scripts/windows-oracle/xmlkey2901.cpp`.

use alloc::string::String;
use alloc::vec::Vec;

use super::parse::{self, Fail, Parser, Limits};

/// What the program said of the encoding (`CreateXmlReaderInputWith...`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Named {
    #[default]
    No,
    /// A code page, and whether a wrong one may be passed over (the hint).
    CodePage(u32, bool),
    Name(String, bool),
}

#[derive(Clone, Copy)]
enum Encoding {
    Utf8,
    Utf16 { big: bool },
    Ascii,
    Latin1,
    CodePage(u32),
}

pub struct Decoded {
    pub text: Vec<u16>,
    /// The error the text ends in: its code, and where in `text`.
    pub error: Option<(u32, usize)>,
}

fn known(name: &str) -> Option<Encoding> {
    Some(match name.to_ascii_lowercase().as_str() {
        "utf-8" => Encoding::Utf8,
        "utf-16" | "utf-16le" | "ucs-2" => Encoding::Utf16 { big: false },
        "utf-16be" => Encoding::Utf16 { big: true },
        "us-ascii" => Encoding::Ascii,
        "iso-8859-1" => Encoding::Latin1,
        other => {
            let page = other.strip_prefix("windows-")?.parse().ok()?;
            (page == 874 || (1250..=1258).contains(&page)).then_some(Encoding::CodePage(page))?
        }
    })
}

fn of_code_page(page: u32) -> Option<Encoding> {
    Some(match page {
        65001 => Encoding::Utf8,
        1200 => Encoding::Utf16 { big: false },
        1201 => Encoding::Utf16 { big: true },
        20127 => Encoding::Ascii,
        28591 => Encoding::Latin1,
        874 | 932 | 936 | 949 | 950 | 1250..=1258 | 437 | 850 | 852 | 866 => Encoding::CodePage(page),
        _ => return None,
    })
}

fn convert(bytes: &[u8], encoding: Encoding) -> Decoded {
    let text = match encoding {
        Encoding::Utf8 => {
            let (good, error) = match core::str::from_utf8(bytes) {
                Ok(text) => (text, None),
                Err(bad) => (core::str::from_utf8(&bytes[..bad.valid_up_to()]).unwrap_or_default(), Some(parse::CHARACTER)),
            };
            let text: Vec<u16> = good.encode_utf16().collect();
            let error = error.map(|code| (code, text.len()));
            return Decoded { text, error };
        }
        Encoding::Utf16 { big } => bytes
            .chunks_exact(2)
            .map(|pair| if big { u16::from_be_bytes([pair[0], pair[1]]) } else { u16::from_le_bytes([pair[0], pair[1]]) })
            .collect(),
        // (The high bit is dropped, as Windows does.)
        Encoding::Ascii => bytes.iter().map(|&b| u16::from(b & 0x7F)).collect(),
        Encoding::Latin1 => bytes.iter().map(|&b| u16::from(b)).collect(),
        Encoding::CodePage(page) => crate::win32::unicode::cp_to_wide(page, bytes),
    };
    Decoded { text, error: None }
}

/// The encoding a byte order mark says, and the mark's length.
fn mark(bytes: &[u8]) -> Option<(Encoding, usize)> {
    match bytes {
        [0xEF, 0xBB, 0xBF, ..] => Some((Encoding::Utf8, 3)),
        [0xFF, 0xFE, ..] => Some((Encoding::Utf16 { big: false }, 2)),
        [0xFE, 0xFF, ..] => Some((Encoding::Utf16 { big: true }, 2)),
        _ => None,
    }
}

/// The encoding the declaration of an 8-bit document names, and the length
/// of the declaration.
fn declared(bytes: &[u8]) -> Option<(String, usize)> {
    if !bytes.starts_with(b"<?xml") {
        return None;
    }
    let head = &bytes[..bytes.len().min(512)];
    let end = head.windows(2).position(|pair| pair == b"?>")? + 2;
    let text = core::str::from_utf8(&head[..end]).ok()?;
    let rest = text.split_once("encoding")?.1.trim_start().strip_prefix('=')?.trim_start();
    let quote = rest.chars().next().filter(|&c| c == '"' || c == '\'')?;
    let name = rest[1..].split_once(quote)?.0;
    Some((name.into(), end))
}

/// The parser of `bytes`.
pub fn parser(bytes: &[u8], named: &Named, limits: Limits) -> Parser {
    let marked = mark(bytes);
    let (given, hint) = match named {
        Named::No => (None, true),
        Named::CodePage(page, hint) => (Some(of_code_page(*page)), *hint),
        Named::Name(name, hint) => (Some(known(name)), *hint),
    };
    match given {
        Some(Some(encoding)) => {
            // Its own byte order mark is not text.
            let skip = match (marked, encoding) {
                (Some((Encoding::Utf8, n)), Encoding::Utf8) => n,
                (Some((Encoding::Utf16 { big }, n)), Encoding::Utf16 { big: wanted }) if big == wanted => n,
                _ => 0,
            };
            return Parser::new(convert(&bytes[skip..], encoding), limits);
        }
        Some(None) if !hint => return Parser::failed(Fail { code: parse::ENCODING_UNKNOWN, line: 0, position: 1 }),
        _ => {}
    }
    if let Some((encoding, skip)) = marked {
        return Parser::new(convert(&bytes[skip..], encoding), limits);
    }
    match bytes {
        [b'<', 0, ..] => return Parser::new(convert(bytes, Encoding::Utf16 { big: false }), limits),
        [0, b'<', ..] => return Parser::new(convert(bytes, Encoding::Utf16 { big: true }), limits),
        _ => {}
    }
    let Some((name, end)) = declared(bytes) else { return Parser::new(convert(bytes, Encoding::Utf8), limits) };
    let code = match known(&name) {
        Some(Encoding::Utf16 { .. }) => parse::ENCODING_SWITCH,
        Some(encoding) => return Parser::new(convert(bytes, encoding), limits),
        None => parse::ENCODING_UNKNOWN,
    };
    // The error stands after the declaration.
    Parser::failed(Fail { code, line: 1, position: end as u32 + 1 })
}
