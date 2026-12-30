//! `reg export` and `import`: `.reg` files (version 5, in UTF-16, and
//! REGEDIT4, in the code page); and what is left of the hive commands.
//!
//! The registry's own file (`regedit`) is OTW's form of REGEDIT4: it has
//! no deletions, and its strings are UTF-8.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

const HEADER: &str = "Windows Registry Editor Version 5.00";
const HEADER4: &str = "REGEDIT4";

fn escape(text: &str) -> String {
    text.replace('\\', "\\\\").replace('"', "\\\"")
}

/// A value's line: hexadecimal data goes on over lines of at most 80
/// columns, each but the last ended by `\`.
pub(super) fn value_line(value: &Value) -> String {
    let mut line = if value.name.is_empty() { "@=".to_owned() } else { format!("\"{}\"=", escape(&value.name)) };
    let data = &value.data;
    let string = value.kind == REG_SZ && data.last() == Some(&0) && !data[..data.len() - 1].iter().any(|&b| matches!(b, 0 | b'\r' | b'\n'));
    if string {
        line.push_str(&format!("\"{}\"", escape(&data::text_of(data))));
        return line;
    }
    if value.kind == REG_DWORD && data.len() == 4 {
        line.push_str(&format!("dword:{:08x}", u32::from_le_bytes([data[0], data[1], data[2], data[3]])));
        return line;
    }
    let wide;
    let bytes: &[u8] = if is_string(value.kind) {
        wide = String::from_utf8_lossy(data).encode_utf16().flat_map(u16::to_le_bytes).collect::<Vec<u8>>();
        &wide
    } else {
        data
    };
    line.push_str(&if value.kind == 3 { "hex:".to_owned() } else { format!("hex({:x}):", value.kind) });
    let mut column = line.len();
    for (index, byte) in bytes.iter().enumerate() {
        let comma = if index + 1 < bytes.len() { "," } else { "" };
        line.push_str(&format!("{byte:02x}{comma}"));
        column += 3;
        if column > 76 && !comma.is_empty() {
            line.push_str("\\\r\n  ");
            column = 2;
        }
    }
    line
}

/// A key and everything under it as `export` writes it.
fn write_key(who: &Who, view: u32, key: &Target, depth: u32, text: &mut String) -> Result<(), u32> {
    let (values, subkeys) = key.read(who)?;
    text.push_str(&format!("[{}]\r\n", key.shown));
    for value in &values {
        text.push_str(&value_line(value));
        text.push_str("\r\n");
    }
    text.push_str("\r\n");
    if depth < 512 {
        for name in subkeys {
            // (A key the process may not read is left out.)
            let _ = write_key(who, view, &key.child(who, view, &name), depth + 1, text);
        }
    }
    Ok(())
}

pub(super) fn export(io: &mut dyn Io, who: &Who, words: &[String]) -> Outcome {
    let found = options(words, 2, &["y"], &[])?;
    let key = target(who, found.view, &found.names[0])?;
    let mut text = format!("{HEADER}\r\n\r\n");
    write_key(who, found.view, &key, 0, &mut text).map_err(Failure::Code)?;
    let file = &found.names[1];
    if !found.flag("y") && io.file_exists(file) && ask(io, &format!("The file {file} exists. Overwrite (Yes/No)? "), false) != Answer::Yes {
        io.out(CANCELED);
        return Ok(0);
    }
    let bytes: Vec<u8> = [0xFF, 0xFE].into_iter().chain(text.encode_utf16().flat_map(u16::to_le_bytes)).collect();
    io.write_file(file, &bytes).map_err(Failure::Code)?;
    io.out(DONE);
    Ok(0)
}

/// What a `.reg` file says to do.
#[derive(Debug, PartialEq)]
pub(super) enum Change {
    /// `[key]`.
    Key(String),
    /// `[-key]`.
    DeleteKey(String),
    /// `"name"=data` under a key (strings as the registry keeps them).
    Set(String, String, u32, Vec<u8>),
    /// `"name"=-` under a key.
    DeleteValue(String, String),
}

/// A file's text: UTF-16 or UTF-8 by its byte order mark, else the code
/// page.
fn decode(bytes: &[u8]) -> String {
    match bytes {
        [0xFF, 0xFE, rest @ ..] => {
            let units: Vec<u16> = rest.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
            String::from_utf16_lossy(&units)
        }
        [0xEF, 0xBB, 0xBF, rest @ ..] => String::from_utf8_lossy(rest).into_owned(),
        _ => crate::win32::unicode::ansi_to_string(bytes),
    }
}

/// The text of a quoted string after its opening quote, and what follows
/// the closing one; None without one.
fn quoted(text: &str) -> Option<(String, &str)> {
    let mut out = String::new();
    let mut chars = text.char_indices();
    while let Some((index, c)) = chars.next() {
        match c {
            '\\' => out.push(chars.next()?.1),
            '"' => return Some((out, &text[index + 1..])),
            _ => out.push(c),
        }
    }
    None
}

/// The type and data after `name=`; `ansi`: a REGEDIT4 file, whose string
/// types' bytes are in the code page.
fn data_of(text: &str, ansi: bool) -> Option<(u32, Vec<u8>)> {
    if let Some(rest) = text.strip_prefix('"') {
        let (string, _) = quoted(rest)?;
        return Some((REG_SZ, sz(string.as_bytes())));
    }
    if let Some(hex) = text.strip_prefix("dword:") {
        return Some((REG_DWORD, u32::from_str_radix(hex.trim(), 16).ok()?.to_le_bytes().to_vec()));
    }
    let (kind, hex) = match text.strip_prefix("hex:") {
        Some(hex) => (3, hex),
        None => {
            let (kind, hex) = text.strip_prefix("hex(")?.split_once("):")?;
            (u32::from_str_radix(kind, 16).ok()?, hex)
        }
    };
    let bytes = hex
        .split(',')
        .map(str::trim)
        .filter(|b| !b.is_empty())
        .map(|b| u8::from_str_radix(b, 16).ok())
        .collect::<Option<Vec<u8>>>()?;
    let data = if !is_string(kind) {
        bytes
    } else if ansi {
        crate::win32::unicode::ansi_to_string(&bytes).into_bytes()
    } else {
        let units: Vec<u16> = bytes.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
        String::from_utf16_lossy(&units).into_bytes()
    };
    Some((kind, data))
}

/// The changes of a `.reg` file; None when it is not one. Lines that are
/// none of a registry file's are passed over, as are keys whose root is
/// not written out (`HKCU`), as Windows passes over both.
pub(super) fn parse(bytes: &[u8]) -> Option<Vec<Change>> {
    let text = decode(bytes);
    let mut lines = text.lines().map(|l| l.trim_end_matches('\r'));
    let ansi = match lines.next()?.trim() {
        HEADER => false,
        HEADER4 => true,
        _ => return None,
    };
    let mut changes = Vec::new();
    let mut key: Option<String> = None;
    while let Some(line) = lines.next() {
        let line = line.trim_start();
        if line.is_empty() || line.starts_with(';') {
            continue;
        }
        if let Some(path) = line.trim_end().strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
            let (delete, path) = match path.strip_prefix('-') {
                Some(path) => (true, path),
                None => (false, path),
            };
            let root = path.split('\\').next().unwrap_or_default();
            let path = ROOTS.iter().any(|(long, ..)| root.eq_ignore_ascii_case(long)).then(|| path.to_owned());
            key = None;
            match path {
                Some(path) if delete => changes.push(Change::DeleteKey(path)),
                Some(path) => {
                    changes.push(Change::Key(path.clone()));
                    key = Some(path);
                }
                None => {}
            }
            continue;
        }
        let Some(key) = &key else { continue };
        let mut line = line.to_owned();
        // Hexadecimal data goes on after a `\`.
        while line.contains("=hex") && line.trim_end().ends_with('\\') {
            line = line.trim_end().trim_end_matches('\\').to_owned();
            match lines.next() {
                Some(next) => line.push_str(next.trim()),
                None => break,
            }
        }
        let (name, rest) = if let Some(rest) = line.strip_prefix('@') {
            (String::new(), rest.to_owned())
        } else {
            let Some(after) = line.strip_prefix('"') else { continue };
            let Some((name, rest)) = quoted(after) else { continue };
            (name, rest.to_owned())
        };
        let Some(rest) = rest.trim_start().strip_prefix('=') else { continue };
        let mut rest = rest.trim().to_owned();
        // A string with line breaks goes on over lines.
        while rest.starts_with('"') && quoted(&rest[1..]).is_none() {
            let Some(next) = lines.next() else { break };
            rest.push_str("\r\n");
            rest.push_str(next);
        }
        if rest == "-" {
            changes.push(Change::DeleteValue(key.clone(), name));
        } else if let Some((kind, data)) = data_of(&rest, ansi) {
            changes.push(Change::Set(key.clone(), name, kind, data));
        }
    }
    Some(changes)
}

/// Make one change: the status.
fn apply(who: &Who, view: u32, change: Change) -> u32 {
    let path = |key: &str| target(who, view, key).ok().map(|t| t.path);
    let status = match change {
        Change::Key(key) => path(&key).map(|p| make_key(&who.token, &p).err().unwrap_or(SUCCESS)),
        Change::Set(key, name, kind, data) => path(&key).map(|p| set_value(&who.token, &p, &name, kind, data).err().unwrap_or(SUCCESS)),
        // (What is not there is deleted already.)
        Change::DeleteKey(key) => target(who, view, &key).ok().map(|t| if t.is_root() { ACCESS_DENIED } else { delete_tree(who, &t.path) }),
        Change::DeleteValue(key, name) => path(&key).map(|p| delete_value_at(&who.token, &p, &name)),
    };
    match status {
        Some(NOT_FOUND) => SUCCESS,
        Some(status) => status,
        None => INVALID_PARAMETER,
    }
}

pub(super) fn import(io: &mut dyn Io, who: &Who, words: &[String]) -> Outcome {
    let found = options(words, 1, &[], &[])?;
    let bytes = io.read_file(&found.names[0]).map_err(|_| Failure::Message("The file could not be opened."))?;
    let changes = parse(&bytes).ok_or(Failure::Message("The file is not a registry file."))?;
    let mut failed = None;
    for change in changes {
        let status = apply(who, found.view, change);
        if status != SUCCESS {
            failed = Some(status);
        }
    }
    if let Some(status) = failed {
        return Err(Failure::Code(status));
    }
    // (On the standard error, as Windows has it.)
    io.err(DONE);
    Ok(0)
}

/// `save`, `restore`, `load`, `unload`: the arguments checked, then the
/// privilege OTW gives no process is missing (as RegSaveKey, RegLoadKey
/// and RegUnLoadKey answer, `connect`).
pub(super) fn hive(who: &Who, command: &str, words: &[String]) -> Outcome {
    let names = if command == "unload" { 1 } else { 2 };
    let flags: &[&str] = if command == "save" { &["y"] } else { &[] };
    let found = options(words, names, flags, &[])?;
    let key = target(who, found.view, &found.names[0])?;
    if matches!(command, "load" | "unload") {
        if !matches!(key.root, "HKEY_LOCAL_MACHINE" | "HKEY_USERS") {
            return Err(Failure::Usage("The key of LOAD and UNLOAD is under HKLM or HKU."));
        }
    } else {
        key.read(who).map_err(Failure::Code)?;
    }
    Err(Failure::Code(1314))
}
