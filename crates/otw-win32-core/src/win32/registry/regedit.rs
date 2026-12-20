//! REGEDIT4 files: the tree written as text and read back.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

// ── REGEDIT4 files ─────────────────────────────────────────────────────────

/// The comment after the header of a file whose text is UTF-8: names and
/// string data whole (#728). A file without it has its string data in the
/// code page, one character per byte (as OTW kept it before).
pub(super) const UTF8_TEXT: &str = ";OTW-Text=UTF-8";

pub(super) fn format(root: &Key) -> String {
    let mut out = format!("REGEDIT4\r\n{UTF8_TEXT}\r\n");
    fn walk(key: &Key, path: &str, out: &mut String) {
        if !path.is_empty() {
            out.push_str(&format!("\r\n[{path}]\r\n"));
            // A comment to other readers of REGEDIT4 files.
            if key.written != 0 {
                out.push_str(&format!("{LAST_WRITE}{:016x}\r\n", key.written));
            }
            for value in &key.values {
                let name = if value.name.is_empty() {
                    "@".to_owned()
                } else {
                    format!("\"{}\"", escape(&value.name))
                };
                out.push_str(&format!("{name}={}\r\n", format_data(value)));
            }
        }
        for child in &key.subkeys {
            let child_path = if path.is_empty() {
                child.name.clone()
            } else {
                format!("{path}\\{}", child.name)
            };
            walk(child, &child_path, out);
        }
    }
    walk(root, "", &mut out);
    out
}

fn escape(text: &str) -> String {
    let mut out = String::new();
    for c in text.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            _ => out.push(c),
        }
    }
    out
}

fn format_data(value: &Value) -> String {
    let data = &value.data;
    let plain = value.kind == REG_SZ
        && data.last() == Some(&0)
        && !data[..data.len() - 1].iter().any(|&b| b == 0 || b == b'\r' || b == b'\n')
        && std::str::from_utf8(&data[..data.len() - 1]).is_ok();
    if plain {
        return format!("\"{}\"", escape(&String::from_utf8_lossy(&data[..data.len() - 1])));
    }
    if value.kind == 4 && data.len() == 4 {
        return format!("dword:{:08x}", u32::from_le_bytes([data[0], data[1], data[2], data[3]]));
    }
    let hex: Vec<String> = data.iter().map(|b| format!("{b:02x}")).collect();
    let hex = hex.join(",");
    if value.kind == 3 {
        format!("hex:{hex}")
    } else {
        format!("hex({:x}):{hex}", value.kind)
    }
}

/// The comment line after a key's name that holds its last write time.
const LAST_WRITE: &str = ";LastWrite=";

pub(super) fn parse(text: &str) -> Key {
    // (A file from before #728: its string data in the code page.)
    let utf8 = text.lines().take(2).any(|line| line.trim_end_matches('\r') == UTF8_TEXT);
    let mut root = Key::default();
    let mut current: Option<Vec<String>> = None;
    let mut lines = text.lines().map(str::to_owned).collect::<Vec<_>>().into_iter();
    while let Some(mut line) = lines.next() {
        // Hex data continues on the next line after a trailing backslash.
        while line.trim_end().ends_with('\\') && line.contains("=hex") {
            line = line.trim_end().trim_end_matches('\\').to_owned();
            match lines.next() {
                Some(next) => line.push_str(next.trim()),
                None => break,
            }
        }
        let line = line.trim_end_matches('\r');
        if let Some(path) = line.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
            let path = split(path);
            root.create(&path);
            current = Some(path);
            continue;
        }
        let Some(path) = &current else {
            continue;
        };
        if let Some(hex) = line.strip_prefix(LAST_WRITE) {
            if let (Some(key), Ok(time)) = (root.find_mut(path), u64::from_str_radix(hex.trim(), 16)) {
                key.written = time;
            }
            continue;
        }
        let Some((name, (kind, data))) = parse_value(line, utf8) else {
            continue;
        };
        let data = if utf8 || !is_string(kind) { data } else { stored_text(&data) };
        if let Some(key) = root.find_mut(path) {
            key.set_value(&name, kind, data);
        }
    }
    root
}

/// String data of a file from before #728 (in the code page, one
/// character per byte) as it is kept now, in UTF-8: what is UTF-8 already
/// (the subsystem's own values) stays.
fn stored_text(data: &[u8]) -> Vec<u8> {
    if data.is_ascii() || std::str::from_utf8(data).is_ok() {
        data.to_vec()
    } else {
        crate::win32::unicode::ansi_to_string(data).into_bytes()
    }
}

/// One `name=data` line (`utf8`: the file's text is UTF-8, #728).
fn parse_value(line: &str, utf8: bool) -> Option<(String, (u32, Vec<u8>))> {
    let (name, rest) = if let Some(rest) = line.strip_prefix('@') {
        (String::new(), rest.strip_prefix('=')?)
    } else {
        let (name, rest) = parse_quoted(line.strip_prefix('"')?, utf8)?;
        (String::from_utf8_lossy(&name).into_owned(), rest.strip_prefix('=')?)
    };
    let data = if let Some(text) = rest.strip_prefix('"') {
        (REG_SZ, sz(&parse_quoted(text, utf8)?.0))
    } else if let Some(hex) = rest.strip_prefix("dword:") {
        (4, u32::from_str_radix(hex.trim(), 16).ok()?.to_le_bytes().to_vec())
    } else if let Some(hex) = rest.strip_prefix("hex:") {
        (3, parse_hex(hex))
    } else if let Some(rest) = rest.strip_prefix("hex(") {
        let (kind, hex) = rest.split_once("):")?;
        (u32::from_str_radix(kind, 16).ok()?, parse_hex(hex))
    } else {
        return None;
    };
    Some((name, data))
}

/// The bytes of a quoted string (after its opening quote) and the rest:
/// its text in UTF-8 (`utf8`), or one byte per character (a file from
/// before #728).
fn parse_quoted(text: &str, utf8: bool) -> Option<(Vec<u8>, &str)> {
    let mut bytes = Vec::new();
    let mut push = |c: char| {
        if utf8 {
            bytes.extend_from_slice(c.encode_utf8(&mut [0; 4]).as_bytes());
        } else {
            bytes.push(c as u32 as u8);
        }
    };
    let mut chars = text.char_indices();
    while let Some((index, c)) = chars.next() {
        match c {
            '\\' => {
                let (_, next) = chars.next()?;
                push(next);
            }
            '"' => return Some((bytes, &text[index + 1..])),
            _ => push(c),
        }
    }
    None
}

fn parse_hex(text: &str) -> Vec<u8> {
    text.split(',')
        .filter_map(|b| u8::from_str_radix(b.trim(), 16).ok())
        .collect()
}
