//! Initialization files: the KERNEL32 profile functions read and write
//! `.ini` files on the guest drive, in both character sets. A file name
//! without a directory lives in the Windows directory; the plain `Profile`
//! functions use WIN.INI.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::win32::{crt, read_cstr_at, unicode, ApiContext, ApiOutcome, GuestMemory};

pub fn arg_count(name: &str) -> Option<usize> {
    let base = name.strip_suffix('A').or_else(|| name.strip_suffix('W'))?;
    Some(match base {
        "GetProfileInt" | "WriteProfileString" | "GetPrivateProfileSectionNames" => 3,
        "GetPrivateProfileInt" | "GetPrivateProfileSection" | "WritePrivateProfileString" => 4,
        "GetProfileString" | "GetPrivateProfileStruct" | "WritePrivateProfileStruct" => 5,
        "GetPrivateProfileString" => 6,
        "WritePrivateProfileSection" => 3,
        "WriteProfileSection" => 2,
        "GetProfileSection" => 3,
        _ => return None,
    })
}

/// How a file's text is kept on the disk.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Form {
    /// The ANSI code page (no byte-order mark), as Windows makes them.
    Ansi,
    /// UTF-16 with its byte-order mark: Windows' profile functions read
    /// and write such a file in UTF-16, whole.
    Utf16,
    /// UTF-8 with its byte-order mark.
    Utf8,
}

/// One parsed file: its lines (whole, as Unicode text), kept verbatim so
/// writes preserve the rest. A file keeps its form; an ANSI one that is
/// given text its code page lacks (by a W function) becomes UTF-16, as a
/// program makes one to keep such text, so that the text stays whole
/// (#728).
struct Ini {
    lines: Vec<String>,
    form: Form,
}

/// Whitespace around a name or value, as Windows trims it.
fn trim(text: &str) -> &str {
    text.trim_matches(|c: char| c.is_ascii_whitespace())
}

/// Section and key names match in any case of their letters.
fn same(a: &str, b: &str) -> bool {
    a.eq_ignore_ascii_case(b) || (!a.is_ascii() && a.to_lowercase() == b.to_lowercase())
}

fn section_name(line: &str) -> Option<&str> {
    let line = trim(line);
    line.strip_prefix('[').map(|rest| trim(&rest[..rest.find(']').unwrap_or(rest.len())]))
}

/// A line's text, unless it is blank or a comment.
fn content(line: &str) -> Option<&str> {
    let line = trim(line);
    (!line.is_empty() && !line.starts_with(';')).then_some(line)
}

/// A `key=value` line. A line without `=` (an INF file list's entry) is
/// no key: Windows lists it in its section but not among the keys, and
/// reading it as a key gives the default (measured, #431).
fn key_value(line: &str) -> Option<(&str, &str)> {
    let line = content(line)?;
    let eq = line.find('=')?;
    Some((trim(&line[..eq]), trim(&line[eq + 1..])))
}

impl Ini {
    fn parse(raw: &[u8]) -> Self {
        let (text, form) = if let Some(rest) = raw.strip_prefix(&[0xFF, 0xFE]) {
            let units: Vec<u16> = rest.chunks_exact(2).map(|pair| u16::from_le_bytes([pair[0], pair[1]])).collect();
            (String::from_utf16_lossy(&units), Form::Utf16)
        } else if let Some(rest) = raw.strip_prefix(&[0xEF, 0xBB, 0xBF]) {
            (String::from_utf8_lossy(rest).into_owned(), Form::Utf8)
        } else {
            // (A program's bytes: its control characters are its own, #777.)
            (String::from_utf16_lossy(&unicode::cp_to_wide(unicode::ACP, raw)), Form::Ansi)
        };
        let lines = text.split('\n').map(|line| line.strip_suffix('\r').unwrap_or(line).to_string()).collect::<Vec<_>>();
        let mut ini = Self { lines, form };
        while ini.lines.last().is_some_and(|l| l.is_empty()) {
            ini.lines.pop();
        }
        ini
    }

    fn render(&self) -> Vec<u8> {
        let mut text = String::new();
        for line in &self.lines {
            text.push_str(line);
            text.push_str("\r\n");
        }
        // Text the code page lacks: the file becomes UTF-16 (#728).
        let ansi = unicode::string_to_cp_exact(&text);
        let form = match self.form {
            Form::Ansi if ansi.is_none() => Form::Utf16,
            form => form,
        };
        match form {
            Form::Ansi => ansi.unwrap_or_default(),
            Form::Utf16 => [0xFF, 0xFE].into_iter().chain(text.encode_utf16().flat_map(u16::to_le_bytes)).collect(),
            Form::Utf8 => [0xEF, 0xBB, 0xBF].into_iter().chain(text.bytes()).collect(),
        }
    }

    /// Line range of a section's body: (header line, end of body).
    fn section(&self, name: &str) -> Option<(usize, usize)> {
        let start = self.lines.iter().position(|line| section_name(line).is_some_and(|s| same(s, name)))?;
        let end = self.lines[start + 1..]
            .iter()
            .position(|line| section_name(line).is_some())
            .map(|i| start + 1 + i)
            .unwrap_or(self.lines.len());
        Some((start, end))
    }

    fn sections(&self) -> Vec<String> {
        self.lines.iter().filter_map(|line| section_name(line).map(str::to_string)).collect()
    }

    fn entries(&self, section: &str) -> Vec<(String, String)> {
        let Some((start, end)) = self.section(section) else {
            return Vec::new();
        };
        self.lines[start + 1..end]
            .iter()
            .filter_map(|line| key_value(line).map(|(k, v)| (k.to_string(), v.to_string())))
            .collect()
    }

    /// A section's lines as written (`key=value`, or a bare line), without
    /// comments and blank lines.
    fn section_lines(&self, section: &str) -> Vec<String> {
        let Some((start, end)) = self.section(section) else {
            return Vec::new();
        };
        self.lines[start + 1..end]
            .iter()
            .filter_map(|line| match key_value(line) {
                Some((key, value)) => Some(format!("{key}={value}")),
                None => content(line).map(str::to_string),
            })
            .collect()
    }

    fn get(&self, section: &str, key: &str) -> Option<String> {
        self.entries(section).into_iter().find(|(k, _)| same(k, key)).map(|(_, v)| v)
    }

    /// Set (`Some`) or delete (`None`) a key; deleting a missing key is a no-op.
    fn set(&mut self, section: &str, key: &str, value: Option<&str>) {
        let (start, end) = match self.section(section) {
            Some(range) => range,
            None if value.is_none() => return,
            None => {
                if self.lines.last().is_some_and(|l| !l.is_empty()) {
                    self.lines.push(String::new());
                }
                self.lines.push(format!("[{section}]"));
                (self.lines.len() - 1, self.lines.len())
            }
        };
        let existing = (start + 1..end).find(|&i| key_value(&self.lines[i]).is_some_and(|(k, _)| same(k, key)));
        match (existing, value) {
            (Some(i), Some(value)) => self.lines[i] = format!("{key}={value}"),
            (Some(i), None) => {
                self.lines.remove(i);
            }
            (None, Some(value)) => {
                // After the section's last non-blank line.
                let mut at = end;
                while at > start + 1 && trim(&self.lines[at - 1]).is_empty() {
                    at -= 1;
                }
                self.lines.insert(at, format!("{key}={value}"));
            }
            (None, None) => {}
        }
    }

    fn remove_section(&mut self, section: &str) {
        if let Some((start, end)) = self.section(section) {
            self.lines.drain(start..end);
        }
    }
}

// ── For OTW's own code: Windows Installer's IniFile tables (#38) ──

/// The value of `key` in `section` of an INI file's bytes, as
/// GetPrivateProfileString reads it.
pub fn value_in(raw: &[u8], section: &str, key: &str) -> Option<String> {
    Ini::parse(raw).get(section, key)
}

/// An INI file's bytes with `key` of `section` set (`Some`) or deleted
/// (`None`), as WritePrivateProfileString edits them; with `drop_empty`, a
/// section left without keys goes too.
pub fn edited(raw: &[u8], section: &str, key: &str, value: Option<&str>, drop_empty: bool) -> Vec<u8> {
    let mut ini = Ini::parse(raw);
    ini.set(section, key, value);
    if drop_empty && ini.section(section).is_some() && ini.entries(section).is_empty() {
        ini.remove_section(section);
    }
    ini.render()
}

/// The guest path of a profile file name.
fn file_path(ctx: &ApiContext, name: &[u8]) -> Vec<u8> {
    let bare = !name.iter().any(|&b| matches!(b, b'\\' | b'/' | b':'));
    if bare {
        [b"C:\\WINDOWS\\".as_slice(), name].concat()
    } else {
        crt::absolute(ctx, name)
    }
}

fn load(ctx: &ApiContext, file: &[u8]) -> Ini {
    let text = crt::host_path_in(ctx, &file_path(ctx, file)).and_then(|p| std::fs::read(p).ok()).unwrap_or_default();
    Ini::parse(&text)
}

fn save(ctx: &ApiContext, file: &[u8], ini: &Ini) -> bool {
    // Writing WIN.INI or a program's INI file in C:\\WINDOWS: an old
    // program's change goes to its virtual store when it may not write
    // there (see `security::access`).
    match crt::resolve(ctx, &file_path(ctx, file), crate::win32::security::FileOp::Write) {
        Ok(path) => std::fs::write(path, ini.render()).is_ok(),
        Err(code) => {
            ctx.shared.borrow_mut().last_error = code;
            false
        }
    }
}

/// How the call's strings are: UTF-16 (a W function), the code page (an
/// A function the program calls) or UTF-8 (an A function OTW's own code
/// calls, `crt::PathText`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Text {
    Wide,
    CodePage,
    Utf8,
}

impl Text {
    fn of(ctx: &ApiContext, memory: &dyn GuestMemory, wide: bool) -> Self {
        if wide {
            Self::Wide
        } else if crt::paths_utf8(ctx, memory) {
            Self::Utf8
        } else {
            Self::CodePage
        }
    }

    /// `text` as the caller's characters (code units for UTF-16, bytes
    /// otherwise).
    fn encode(self, text: &str) -> Vec<u16> {
        match self {
            Self::Wide => text.encode_utf16().collect(),
            Self::CodePage => unicode::string_to_cp(text).into_iter().map(u16::from).collect(),
            Self::Utf8 => text.bytes().map(u16::from).collect(),
        }
    }

    fn unit(self) -> u32 {
        if self == Self::Wide { 2 } else { 1 }
    }
}

/// Read a string argument (NULL stays `None`), whole, at its whole
/// address (a 64-bit program's may be above 4 GiB, #2028).
fn arg(memory: &mut dyn GuestMemory, va: u64, form: Text) -> Option<String> {
    (va != 0).then(|| match form {
        Text::Wide => String::from_utf16_lossy(&unicode::read_wstr_at(memory, va)),
        Text::CodePage => String::from_utf16_lossy(&unicode::cp_to_wide(unicode::ACP, &read_cstr_at(memory, va))),
        Text::Utf8 => String::from_utf8_lossy(&read_cstr_at(memory, va)).into_owned(),
    })
}

/// Copy `text` to a buffer of `capacity` characters with one NUL, truncating
/// like Win32; the result is the number of characters copied.
fn put_string(memory: &mut dyn GuestMemory, va: u64, capacity: u32, text: &str, form: Text) -> u32 {
    if va == 0 || capacity == 0 {
        return 0;
    }
    let units = form.encode(text);
    let count = units.len().min(capacity as usize - 1);
    put_raw(memory, va, &[&units[..count], &[0]].concat(), form);
    count as u32
}

/// GetPrivateProfileStringW's default (at `default`, NULL for none) copied to
/// a buffer of `capacity` characters, unconverted, without trailing spaces
/// (only spaces: NSIS's marker is a line feed), truncated with one NUL;
/// the characters copied.
fn put_default_wide(memory: &mut dyn GuestMemory, va: u64, capacity: u32, default: u64) -> u32 {
    if va == 0 || capacity == 0 {
        return 0;
    }
    let units = if default == 0 { Vec::new() } else { unicode::read_wstr_at(memory, default) };
    let end = units.iter().rposition(|&u| u != 0x20).map_or(0, |i| i + 1);
    let mut text = units[..end].to_vec();
    text.truncate(capacity as usize - 1);
    let count = text.len() as u32;
    text.push(0);
    unicode::write_wide_at(memory, va, &text, false);
    count
}

/// Copy a list of strings as NUL-separated items ending with an extra NUL.
/// A list that does not fit is cut and the result is `capacity - 2`.
fn put_list(memory: &mut dyn GuestMemory, va: u64, capacity: u32, items: &[String], form: Text) -> u32 {
    if va == 0 || capacity < 2 {
        return 0;
    }
    let mut block = Vec::new();
    for item in items {
        block.extend(form.encode(item));
        block.push(0);
    }
    let capacity = capacity as usize;
    if block.len() + 1 > capacity {
        block.truncate(capacity - 2);
        block.extend_from_slice(&[0, 0]);
        put_raw(memory, va, &block, form);
        return capacity as u32 - 2;
    }
    let length = block.len();
    block.push(0);
    if items.is_empty() {
        block.push(0);
    }
    put_raw(memory, va, &block, form);
    length as u32
}

/// Characters as [`Text::encode`] gives them, written in the caller's width.
fn put_raw(memory: &mut dyn GuestMemory, va: u64, units: &[u16], form: Text) {
    if form == Text::Wide {
        unicode::write_wide_at(memory, va, units, false);
    } else {
        let _ = memory.write_bytes_at(va, &units.iter().map(|&u| u as u8).collect::<Vec<u8>>());
    }
}

/// GetPrivateProfileInt's parse: optional sign, decimal or 0x hex digits.
fn parse_int(text: &str) -> Option<u32> {
    let text = trim(text).as_bytes();
    let (negative, digits) = match text.first() {
        Some(b'-') => (true, &text[1..]),
        Some(b'+') => (false, &text[1..]),
        _ => (false, text),
    };
    let (radix, digits) = match digits {
        [b'0', b'x' | b'X', rest @ ..] => (16, rest),
        _ => (10, digits),
    };
    let end = digits.iter().position(|b| !(*b as char).is_digit(radix)).unwrap_or(digits.len());
    if end == 0 {
        return Some(0);
    }
    let value = u32::from_str_radix(std::str::from_utf8(&digits[..end]).ok()?, radix).ok()?;
    Some(if negative { value.wrapping_neg() } else { value })
}

/// GetPrivateProfileInt's answer for a key's value: `default` when the key
/// is missing or empty (Windows reads the value as a string first and
/// parses only a non-empty one; InstallOptions writes "CancelEnabled="
/// and expects its -1 default back).
fn int_value(value: Option<String>, default: u32) -> u32 {
    value
        .filter(|v| !trim(v).is_empty())
        .and_then(|v| parse_int(&v))
        .unwrap_or(default)
}

/// Values are returned without one pair of surrounding quotes.
fn unquote(value: String) -> String {
    for quote in ['"', '\''] {
        if value.len() >= 2 && value.starts_with(quote) && value.ends_with(quote) {
            return value[1..value.len() - 1].to_string();
        }
    }
    value
}

pub fn dispatch(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u32]) -> Option<ApiOutcome> {
    let count = arg_count(name)?;
    if args.len() < count {
        return None;
    }
    let wide = name.ends_with('W');
    // The strings: a W function's whole, an A function's in the code page
    // (UTF-8 for OTW's own call); the file keeps them whole (#728).
    let form = Text::of(ctx, memory, wide);
    let base = &name[..name.len() - 1];
    let ok = |value: u32| Some(ApiOutcome::new(value, count));
    // The strings and buffers at their whole addresses: a 64-bit program's
    // may be above 4 GiB (#2028). (Sizes and numbers are the low halves.)
    let a = crate::win32::x64::whole_args(ctx, args);
    // The file argument's position; the plain Profile functions use WIN.INI.
    // (The file's path in UTF-8, whole from a W caller, from the code page
    // from an A one, #706.)
    let file_arg = |index: usize, memory: &mut dyn GuestMemory| match (a[index], wide) {
        (0, _) => b"WIN.INI".to_vec(),
        (va, true) => crt::wide_path(&unicode::read_wstr_at(memory, va)),
        (va, false) => crt::read_path_at(ctx, memory, va),
    };
    let win_ini = || b"WIN.INI".to_vec();
    match base {
        "GetPrivateProfileString" | "GetProfileString" => {
            let file = if base == "GetProfileString" { win_ini() } else { file_arg(5, memory) };
            let ini = load(ctx, &file);
            let section = arg(memory, a[0], form);
            let key = arg(memory, a[1], form);
            let (buffer, size) = (a[3], args[4]);
            match (section, key) {
                (None, _) => ok(put_list(memory, buffer, size, &ini.sections(), form)),
                (Some(section), None) => {
                    let keys: Vec<_> = ini.entries(&section).into_iter().map(|(k, _)| k).collect();
                    ok(put_list(memory, buffer, size, &keys, form))
                }
                (Some(section), Some(key)) => {
                    // WIN.INI's printer keys: the one printer (#644).
                    let printer = (base == "GetProfileString")
                        .then(|| crate::win32::gdi::printer::win_ini_value(section.as_bytes(), key.as_bytes()))
                        .flatten()
                        .map(|value| String::from_utf8_lossy(&value).into_owned());
                    let value = match ini.get(&section, &key).or(printer) {
                        Some(value) => unquote(value),
                        // The default, character for character, without
                        // trailing spaces: NSIS's ReadINIStr passes "\n"
                        // and checks it came back to see a missing key.
                        None if wide => return ok(put_default_wide(memory, buffer, size, a[2])),
                        None => {
                            let default = arg(memory, a[2], form).unwrap_or_default();
                            default.trim_end_matches(' ').to_string()
                        }
                    };
                    if std::env::var_os("OTW_TRACE_FILES").is_some() {
                        eprintln!("[ini] {} [{section}] {key} = {value}", String::from_utf8_lossy(&file));
                    }
                    ok(put_string(memory, buffer, size, &value, form))
                }
            }
        }
        "GetPrivateProfileInt" | "GetProfileInt" => {
            let file = if base == "GetProfileInt" { win_ini() } else { file_arg(3, memory) };
            let (Some(section), Some(key)) = (arg(memory, a[0], form), arg(memory, a[1], form)) else {
                return ok(args[2]);
            };
            ok(int_value(load(ctx, &file).get(&section, &key), args[2]))
        }
        "GetPrivateProfileSectionNames" => {
            let ini = load(ctx, &file_arg(2, memory));
            ok(put_list(memory, a[0], args[1], &ini.sections(), form))
        }
        "GetPrivateProfileSection" | "GetProfileSection" => {
            let file = if base == "GetProfileSection" { win_ini() } else { file_arg(3, memory) };
            let section = arg(memory, a[0], form).unwrap_or_default();
            let lines = load(ctx, &file).section_lines(&section);
            ok(put_list(memory, a[1], args[2], &lines, form))
        }
        "WritePrivateProfileString" | "WriteProfileString" => {
            let file = if base == "WriteProfileString" { win_ini() } else { file_arg(3, memory) };
            let Some(section) = arg(memory, a[0], form) else {
                return ok(1); // flush the cache: nothing is cached
            };
            let mut ini = load(ctx, &file);
            match arg(memory, a[1], form) {
                None => ini.remove_section(&section),
                Some(key) => {
                    let value = arg(memory, a[2], form);
                    ini.set(&section, &key, value.as_deref());
                }
            }
            ok(u32::from(save(ctx, &file, &ini)))
        }
        "WritePrivateProfileSection" | "WriteProfileSection" => {
            let file = if base == "WriteProfileSection" { win_ini() } else { file_arg(2, memory) };
            let Some(section) = arg(memory, a[0], form) else {
                return ok(0);
            };
            let mut ini = load(ctx, &file);
            ini.remove_section(&section);
            match a[1] {
                0 => {}
                mut va => loop {
                    let Some(line) = arg(memory, va, form) else { break };
                    if line.is_empty() {
                        // An empty section is still written.
                        if ini.section(&section).is_none() {
                            ini.lines.push(format!("[{section}]"));
                        }
                        break;
                    }
                    // (Past the line as the caller wrote it, in its units.)
                    va += u64::from((form.encode(&line).len() as u32 + 1) * form.unit());
                    // Each line as given: a bare file name stays bare
                    // (IE5's setup keeps its bind list so, #431).
                    let at = match ini.section(&section) {
                        Some((_, end)) => end,
                        None => {
                            if ini.lines.last().is_some_and(|l| !l.is_empty()) {
                                ini.lines.push(String::new());
                            }
                            ini.lines.push(format!("[{section}]"));
                            ini.lines.len()
                        }
                    };
                    ini.lines.insert(at, line);
                },
            }
            ok(u32::from(save(ctx, &file, &ini)))
        }
        "GetPrivateProfileStruct" => {
            // Stored as hex digits followed by a checksum byte (sum mod 256).
            let file = file_arg(4, memory);
            let (Some(section), Some(key)) = (arg(memory, a[0], form), arg(memory, a[1], form)) else {
                return ok(0);
            };
            let Some(hex) = load(ctx, &file).get(&section, &key) else {
                return ok(0);
            };
            let bytes: Option<Vec<u8>> = hex
                .as_bytes()
                .chunks(2)
                .map(|pair| u8::from_str_radix(std::str::from_utf8(pair).ok()?, 16).ok())
                .collect();
            match bytes {
                Some(mut bytes) if bytes.len() == args[3] as usize + 1 => {
                    let checksum = bytes.pop().unwrap_or(0);
                    if bytes.iter().fold(0u8, |sum, b| sum.wrapping_add(*b)) != checksum {
                        return ok(0);
                    }
                    let _ = memory.write_bytes_at(a[2], &bytes);
                    ok(1)
                }
                _ => ok(0),
            }
        }
        "WritePrivateProfileStruct" => {
            let file = file_arg(4, memory);
            let Some(section) = arg(memory, a[0], form) else {
                return ok(0);
            };
            let mut ini = load(ctx, &file);
            match (arg(memory, a[1], form), a[2]) {
                (Some(key), 0) => ini.set(&section, &key, None),
                (Some(key), data) => {
                    let bytes = memory.read_bytes_at(data, args[3] as usize).unwrap_or_default();
                    let checksum = bytes.iter().fold(0u8, |sum, b| sum.wrapping_add(*b));
                    let hex: String = bytes.iter().chain([&checksum]).map(|b| format!("{b:02X}")).collect();
                    ini.set(&section, &key, Some(&hex));
                }
                (None, _) => ini.remove_section(&section),
            }
            ok(u32::from(save(ctx, &file, &ini)))
        }
        _ => None,
    }
}

#[cfg(test)]
mod high_tests;

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::*;

    #[test]
    fn edits_keep_the_rest_of_the_file() {
        let mut ini = Ini::parse(b"; comment\r\n[One]\r\na=1\r\n\r\n[Two]\r\nb = 2\r\n");
        assert_eq!(ini.get("two", "B"), Some("2".to_string()));
        ini.set("One", "c", Some("3"));
        ini.set("Two", "b", None);
        ini.set("Three", "d", Some("4"));
        assert_eq!(
            ini.render(),
            b"; comment\r\n[One]\r\na=1\r\nc=3\r\n\r\n[Two]\r\n\r\n[Three]\r\nd=4\r\n".to_vec()
        );
        assert_eq!(ini.sections(), vec!["One".to_string(), "Two".to_string(), "Three".to_string()]);
        ini.remove_section("two");
        assert_eq!(ini.sections().len(), 2);
    }

    /// What Windows Installer's IniFile tables use (#38): a key set in a
    /// new file and section, read back, deleted with its section.
    #[test]
    fn edits_for_otws_own_code() {
        let raw = edited(b"", "Paths", "Home", Some("C:\\App"), false);
        assert_eq!(raw, b"[Paths]\r\nHome=C:\\App\r\n".to_vec());
        assert_eq!(value_in(&raw, "paths", "HOME").as_deref(), Some("C:\\App"));
        let two = edited(&raw, "Other", "k", Some("v"), false);
        assert_eq!(edited(&two, "Paths", "Home", None, true), b"[Other]\r\nk=v\r\n".to_vec());
        // Without `drop_empty` the section stays.
        assert_eq!(edited(&raw, "Paths", "Home", None, false), b"[Paths]\r\n".to_vec());
        assert_eq!(value_in(&raw, "Paths", "Missing"), None);
    }

    #[test]
    fn utf16_files_stay_utf16() {
        let text: Vec<u8> = [0xFF, 0xFE].into_iter().chain("[A]\r\nk=v\r\n".encode_utf16().flat_map(|u| u.to_le_bytes())).collect();
        let mut ini = Ini::parse(&text);
        assert_eq!(ini.get("a", "k"), Some("v".to_string()));
        ini.set("A", "n", Some("1"));
        let expected: Vec<u8> = [0xFF, 0xFE].into_iter().chain("[A]\r\nk=v\r\nn=1\r\n".encode_utf16().flat_map(|u| u.to_le_bytes())).collect();
        assert_eq!(ini.render(), expected);
    }

    #[test]
    fn integers_parse_like_windows() {
        assert_eq!(parse_int(" 42abc"), Some(42));
        assert_eq!(parse_int("0x1F"), Some(31));
        assert_eq!(parse_int("-3"), Some(-3i32 as u32));
        assert_eq!(parse_int("x"), Some(0));
    }

    #[test]
    fn empty_integers_take_the_default() {
        assert_eq!(int_value(Some(String::new()), u32::MAX), u32::MAX);
        assert_eq!(int_value(Some("  ".into()), 7), 7);
        assert_eq!(int_value(None, 7), 7);
        assert_eq!(int_value(Some("0".into()), 7), 0);
        assert_eq!(int_value(Some("abc".into()), 7), 0);
    }

    #[derive(Default)]
    struct Sparse(std::collections::BTreeMap<u32, u8>);
    impl GuestMemory for Sparse {
        fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
            Some((0..len as u32).map(|i| self.0.get(&(va + i)).copied().unwrap_or(0)).collect())
        }
        fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
            for (i, &b) in bytes.iter().enumerate() {
                self.0.insert(va + i as u32, b);
            }
            Some(())
        }
        fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
            self.write_bytes(va, &value.to_le_bytes())
        }
    }

    #[test]
    fn a_wide_default_comes_back_unconverted() {
        // NSIS's ReadINIStr passes "\n" and sees a missing key when that
        // comes back (Firefox's installer looks for a free "ShortcutN"
        // key until it does: an empty answer kept it looking for good).
        let mut m = Sparse::default();
        let wide = |text: &str| -> Vec<u8> { text.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect() };
        m.write_bytes(0x100, &wide("\n")).unwrap();
        assert_eq!(put_default_wide(&mut m, 0x200, 1024, 0x100), 1);
        assert_eq!(unicode::read_wstr(&mut m, 0x200), vec![0x0A]);
        // Not converted to ANSI and back; trailing spaces go, not leading
        // ones; a short buffer cuts it; no default is "".
        m.write_bytes(0x300, &wide(" 丁été  ")).unwrap();
        assert_eq!(put_default_wide(&mut m, 0x400, 1024, 0x300), 5);
        assert_eq!(unicode::read_wstr(&mut m, 0x400), " 丁été".encode_utf16().collect::<Vec<_>>());
        assert_eq!(put_default_wide(&mut m, 0x400, 3, 0x300), 2);
        assert_eq!(unicode::read_wstr(&mut m, 0x400), " 丁".encode_utf16().collect::<Vec<_>>());
        assert_eq!(put_default_wide(&mut m, 0x400, 10, 0), 0);
        assert_eq!(m.read_bytes(0x400, 2).unwrap(), vec![0, 0]);
    }

    /// INI text is Unicode end to end (#728): what the W functions write
    /// comes back whole from them and in the code page from the A ones
    /// (the file turns UTF-16 when the code page lacks some of it); an
    /// ANSI file keeps reading as it did; for 32- and 64-bit programs.
    mod unicode_text {
        #[allow(unused_imports)]
        use crate::platform as std;
        #[allow(unused_imports)]
        use crate::platform::prelude::*;
        use crate::kernel::{pe::ImportName, syscall::{Args, SystemCalls}};
        use crate::win32::{nt6::testing::Sparse, unicode, ApiContext, GuestMemory};

        const SECTION: u32 = 0x0001_0000;
        const KEY: u32 = 0x0001_1000;
        const VALUE: u32 = 0x0001_2000;
        const FILE: u32 = 0x0001_3000;
        const OUT: u32 = 0x0002_0000;
        const PATH: &str = "C:\\Programy\\Zażółć 漢字 🐢";

        struct Program {
            ctx: ApiContext,
            memory: Sparse,
            x64: bool,
            root: std::path::PathBuf,
        }

        impl Program {
            fn new(tag: &str, x64: bool) -> Self {
                let root = crate::win32::crt::TestDir::drive(&format!("initext-{tag}-{}", if x64 { 64 } else { 32 })).kept();
                std::fs::create_dir_all(root.join("WINDOWS")).unwrap();
                std::fs::create_dir_all(root.join("Dane")).unwrap();
                let ctx = ApiContext::default();
                ctx.shared.borrow_mut().x64 = x64;
                Self { ctx, memory: Sparse::new(if x64 { 8 } else { 4 }), x64, root }
            }

            fn kernel32(&mut self, name: &str, args: &[u32]) -> u32 {
                let import = ImportName::ByName(name.into());
                let args = if self.x64 { Args::new(args.iter().map(|&a| u64::from(a)).collect(), true) } else { Args::narrow(args) };
                SystemCalls::call(&self.ctx, &mut self.memory, "KERNEL32.dll", &import, &args, 0).unwrap_or_else(|| panic!("{name} not handled")).value
            }

            fn wide(&mut self, va: u32, text: &str) -> u32 {
                unicode::write_wide(&mut self.memory, va, &text.encode_utf16().collect::<Vec<_>>(), true);
                va
            }

            fn narrow(&mut self, va: u32, bytes: &[u8]) -> u32 {
                let _ = self.memory.write_bytes(va, &[bytes, &[0]].concat());
                va
            }

            fn units_at(&mut self, va: u32, count: u32) -> Vec<u16> {
                let bytes = self.memory.read_bytes(va, count as usize * 2).unwrap();
                bytes.chunks(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect()
            }

            fn get_w(&mut self, file: &str, section: &str, key: &str) -> String {
                let (s, k, f) = (self.wide(SECTION, section), self.wide(KEY, key), self.wide(FILE, file));
                let n = self.kernel32("GetPrivateProfileStringW", &[s, k, 0, OUT, 260, f]);
                let text = String::from_utf16_lossy(&unicode::read_wstr(&mut self.memory, OUT));
                assert_eq!(n as usize, text.encode_utf16().count(), "its length in UTF-16 units");
                text
            }

            fn set_w(&mut self, file: &str, section: &str, key: &str, value: &str) {
                let (s, k, v, f) = (self.wide(SECTION, section), self.wide(KEY, key), self.wide(VALUE, value), self.wide(FILE, file));
                assert_eq!(self.kernel32("WritePrivateProfileStringW", &[s, k, v, f]), 1);
            }
        }

        fn both(test: impl Fn(Program)) {
            for x64 in [false, true] {
                test(Program::new("t", x64));
            }
        }

        #[test]
        fn strings_written_with_the_w_functions_come_back_whole() {
            both(|mut p| {
                let file = "C:\\Dane\\żółw.ini";
                p.set_w(file, "Ostatnie 漢字", "Plik1", PATH);
                p.set_w(file, "Ostatnie 漢字", "Ścieżka", "🐢");
                assert_eq!(p.get_w(file, "Ostatnie 漢字", "Plik1"), PATH);
                assert_eq!(p.get_w(file, "OSTATNIE 漢字", "ŚCIEŻKA"), "🐢", "names in any case");
                // The file is UTF-16 now (the code page lacks some of it).
                let raw = std::fs::read(p.root.join("Dane/żółw.ini")).unwrap();
                assert_eq!(&raw[..2], &[0xFF, 0xFE]);
                // The A function: the code page's form, best fits and '?'
                // for what it lacks (#777).
                p.set_w("C:\\Dane\\uni.ini", "Ostatnie", "Plik1", PATH);
                let (s, k, f) = (p.narrow(SECTION, b"Ostatnie"), p.narrow(KEY, b"Plik1"), p.narrow(FILE, b"C:\\Dane\\uni.ini"));
                let n = p.kernel32("GetPrivateProfileStringA", &[s, k, 0, OUT, 260, f]);
                let ansi = unicode::string_to_cp(PATH);
                assert_eq!(ansi, b"C:\\Programy\\Zaz\xF3lc ?? ??");
                assert_eq!(crate::win32::read_cstr(&mut p.memory, OUT), ansi);
                assert_eq!(n as usize, ansi.len());
                // The section's names and lines, whole.
                let fw = p.wide(FILE, file);
                let n = p.kernel32("GetPrivateProfileSectionNamesW", &[OUT, 260, fw]);
                let names = p.units_at(OUT, n);
                assert_eq!(String::from_utf16_lossy(&names), "Ostatnie 漢字\0");
                let (s, fw) = (p.wide(SECTION, "Ostatnie 漢字"), p.wide(FILE, file));
                let n = p.kernel32("GetPrivateProfileSectionW", &[s, OUT, 0x400, fw]);
                let lines = p.units_at(OUT, n);
                assert_eq!(String::from_utf16_lossy(&lines), format!("Plik1={PATH}\0Ścieżka=🐢\0"));
            });
        }

        #[test]
        fn a_written_section_keeps_its_lines_as_given() {
            // As measured on Windows (#431): the lines are written as they
            // are, the section reads back trimmed, and a line without `=`
            // (an INF file list's entry) is no key.
            both(|mut p| {
                std::fs::write(p.root.join("WINDOWS/bind.inf"), b"[Other]\r\nx=1\r\n").unwrap();
                let (s, f) = (p.narrow(SECTION, b"Files"), p.narrow(FILE, b"bind.inf"));
                let lines = p.narrow(VALUE, b"C:\\A\\ONE.DLL\0key=value\0 spaced = x \0bare only\0");
                assert_eq!(p.kernel32("WritePrivateProfileSectionA", &[s, lines, f]), 1);
                assert_eq!(
                    std::fs::read(p.root.join("WINDOWS/bind.inf")).unwrap(),
                    b"[Other]\r\nx=1\r\n\r\n[Files]\r\nC:\\A\\ONE.DLL\r\nkey=value\r\n spaced = x \r\nbare only\r\n"
                );
                let n = p.kernel32("GetPrivateProfileSectionA", &[s, OUT, 0x400, f]);
                assert_eq!(p.memory.read_bytes(OUT, n as usize).unwrap(), b"C:\\A\\ONE.DLL\0key=value\0spaced=x\0bare only\0");
                let n = p.kernel32("GetPrivateProfileStringA", &[s, 0, 0, OUT, 0x400, f]);
                assert_eq!(p.memory.read_bytes(OUT, n as usize).unwrap(), b"key\0spaced\0");
                let (k, d) = (p.narrow(KEY, b"C:\\A\\ONE.DLL"), p.narrow(VALUE, b"dflt"));
                assert_eq!(p.kernel32("GetPrivateProfileStringA", &[s, k, d, OUT, 0x400, f]), 4);
                assert_eq!(crate::win32::read_cstr(&mut p.memory, OUT), b"dflt");
            });
        }

        #[test]
        fn the_a_functions_read_and_write_the_code_page() {
            both(|mut p| {
                // An ANSI file (é is 0xE9) stays ANSI when what is written fits.
                std::fs::write(p.root.join("WINDOWS/app.ini"), b"[Caf\xe9]\r\nNazwa=na\xefve\r\n").unwrap();
                assert_eq!(p.get_w("app.ini", "Café", "Nazwa"), "naïve");
                let (s, k, f) = (p.narrow(SECTION, b"Caf\xe9"), p.narrow(KEY, b"Nazwa"), p.narrow(FILE, b"app.ini"));
                assert_eq!(p.kernel32("GetPrivateProfileStringA", &[s, k, 0, OUT, 260, f]), 5);
                assert_eq!(crate::win32::read_cstr(&mut p.memory, OUT), b"na\xefve");
                let (s, k, v, f) = (p.narrow(SECTION, b"Caf\xe9"), p.narrow(KEY, b"Inna"), p.narrow(VALUE, b"\xe9t\xe9"), p.narrow(FILE, b"app.ini"));
                assert_eq!(p.kernel32("WritePrivateProfileStringA", &[s, k, v, f]), 1);
                assert_eq!(std::fs::read(p.root.join("WINDOWS/app.ini")).unwrap(), b"[Caf\xe9]\r\nNazwa=na\xefve\r\nInna=\xe9t\xe9\r\n");
                // A W write of text the code page lacks: read by the A
                // function with its best fits, '?' for the rest (#777).
                p.set_w("app.ini", "Café", "Żółw", PATH);
                let (s, f) = (p.narrow(SECTION, b"Caf\xe9"), p.narrow(FILE, b"app.ini"));
                let all = p.kernel32("GetPrivateProfileSectionA", &[s, OUT, 0x400, f]);
                let block = p.memory.read_bytes(OUT, all as usize).unwrap();
                let expected = [b"Nazwa=na\xefve\0Inna=\xe9t\xe9\0".as_slice(), &unicode::string_to_cp(&format!("Żółw={PATH}")), b"\0"].concat();
                assert_eq!(block, expected);
                assert_eq!(p.get_w("app.ini", "Café", "Żółw"), PATH);
            });
        }
    }
}
