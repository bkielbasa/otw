//! Setup information (INF) files: parsing, string substitution and the
//! registry directives (`AddReg`, `DelReg`), as SETUPAPI and ADVPACK
//! process them for installers and self-registering DLLs.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::collections::HashMap;

use crate::win32::registry;

/// Where a file to copy is (`Inf::file_source`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FileSource {
    /// Under the INF's folder (`a\b`, or empty for the folder itself).
    pub folder: String,
    /// The cabinet in that folder the file is in, when the file itself
    /// is not there.
    pub cabinet: Option<String>,
}

/// A parsed INF file: its sections in order, each a list of lines.
#[derive(Clone, Debug, Default)]
pub struct Inf {
    sections: Vec<(String, Vec<String>)>,
    /// `[Strings]` and strings supplied by the caller, by lower-case name.
    strings: HashMap<String, String>,
    /// Where the INF is (`C:\\...`): files it copies come from here.
    pub dir: String,
}

impl Inf {
    pub fn parse(text: &str) -> Self {
        let mut inf = Self::default();
        let mut pending = String::new();
        for raw in text.lines() {
            let line = strip_comment(raw.trim_end_matches(['\r', '\x1A']));
            // A trailing backslash continues the line.
            if let Some(start) = line.trim_end().strip_suffix('\\') {
                pending.push_str(start);
                continue;
            }
            let line = std::mem::take(&mut pending) + line;
            let line = line.trim();
            if line.is_empty() {
                continue;
            }
            if let Some(name) = line.strip_prefix('[').and_then(|l| l.split_once(']')).map(|(n, _)| n) {
                inf.sections.push((name.trim().to_owned(), Vec::new()));
                continue;
            }
            if let Some((_, lines)) = inf.sections.last_mut() {
                lines.push(line.to_owned());
            }
        }
        for line in inf.section("Strings").unwrap_or_default().to_vec() {
            if let Some((name, value)) = line.split_once('=') {
                let value = unquote(value.trim());
                inf.strings.insert(name.trim().to_ascii_lowercase(), value);
            }
        }
        inf
    }

    /// Add (or replace) a string for `%name%` substitution.
    pub fn define(&mut self, name: &str, value: &str) {
        self.strings.insert(name.to_ascii_lowercase(), value.to_owned());
    }

    pub fn section(&self, name: &str) -> Option<&[String]> {
        self.sections
            .iter()
            .find(|(section, _)| section.eq_ignore_ascii_case(name))
            .map(|(_, lines)| lines.as_slice())
    }

    pub fn has_section(&self, name: &str) -> bool {
        self.section(name).is_some()
    }

    /// The values of `key=` lines in a section, split at commas.
    pub fn directive(&self, section: &str, key: &str) -> Vec<String> {
        let mut values = Vec::new();
        for line in self.section(section).unwrap_or_default() {
            let Some((name, value)) = line.split_once('=') else {
                continue;
            };
            if name.trim().eq_ignore_ascii_case(key) {
                values.extend(self.fields(value).into_iter().filter(|v| !v.is_empty()));
            }
        }
        values
    }

    /// The values of `key=` lines as whole lines (commands: commas kept),
    /// each naming a section whose lines are returned, substituted.
    pub fn directive_lines(&self, section: &str, key: &str) -> Vec<String> {
        let mut lines = Vec::new();
        for name in self.directive(section, key) {
            for line in self.section(&name).unwrap_or_default() {
                let fields = self.fields(line);
                lines.push(fields.join(","));
            }
        }
        lines
    }

    /// The first value of a `key=` line, substituted.
    pub fn value(&self, section: &str, key: &str) -> Option<String> {
        self.section(section)?.iter().find_map(|line| {
            let (name, value) = line.split_once('=')?;
            name.trim()
                .eq_ignore_ascii_case(key)
                .then(|| unquote(&self.substitute(value.trim())))
        })
    }

    /// Replace `%name%` with strings (`%%` is a percent sign). Unknown
    /// names stay as they are.
    pub fn substitute(&self, text: &str) -> String {
        let mut out = String::new();
        let mut rest = text;
        while let Some(start) = rest.find('%') {
            out.push_str(&rest[..start]);
            let after = &rest[start + 1..];
            let Some(end) = after.find('%') else {
                out.push_str(&rest[start..]);
                return out;
            };
            let name = &after[..end];
            if name.is_empty() {
                out.push('%');
            } else if let Some(value) = self.lookup(name) {
                out.push_str(&value);
            } else {
                out.push('%');
                out.push_str(name);
                out.push('%');
            }
            rest = &after[end + 1..];
        }
        out.push_str(rest);
        out
    }

    fn lookup(&self, name: &str) -> Option<String> {
        if let Some(value) = self.strings.get(&name.to_ascii_lowercase()) {
            return Some(value.clone());
        }
        // Directory IDs.
        Some(
            match name.parse::<u32>().ok()? {
                10 | 25 => "C:\\WINDOWS",
                11 => "C:\\WINDOWS\\SYSTEM",
                12 => "C:\\WINDOWS\\SYSTEM\\IOSUBSYS",
                17 => "C:\\WINDOWS\\INF",
                18 => "C:\\WINDOWS\\HELP",
                20 => "C:\\WINDOWS\\FONTS",
                24 | 30 => "C:\\",
                53 => "C:\\WINDOWS",
                _ => return None,
            }
            .to_owned(),
        )
    }

    /// A line's fields, each with its strings substituted.
    pub fn fields(&self, line: &str) -> Vec<String> {
        fields(line).iter().map(|field| self.substitute(field)).collect()
    }

    /// Define the custom directory IDs a section's `CustomDestination` names:
    /// lines `49000,49001=Section,flags` whose section reads each folder
    /// from the registry (`root,key,value,prompt,default`), as ADVPACK does
    /// (measured, scripts/windows-oracle/adv431.c, #1115, #1178):
    ///
    /// * The registry's folder is taken when the value is there, is not
    ///   empty and `exists` says the folder is; with flag 0x10 whenever
    ///   the value is there, empty or not.
    /// * Taken, with flag 1 the folder is the value made whole by
    ///   `full_path` (against the current folder), an empty one failing
    ///   with ERROR_INVALID_NAME; without flag 1 it is the line's key
    ///   made whole by `full_path` (`<current folder>\Software\...`).
    /// * Not taken, the default; with flag 2 a failure (E_FAIL) instead.
    /// * Flags 0x20 and 2 together turn flag 2 round: a folder taken fails
    ///   (E_FAIL, flag 1 or not), one not taken is the default.
    /// * Flags 4, 8, 0x40, 0x80, 0x100 and every bit above change nothing
    ///   (#1200).
    /// * The flags are read by [`custom_flags`]; a number that comes to
    ///   0xffffffff fails every ID with E_FAIL.
    ///
    /// An ID that fails is left undefined and the first failure is the
    /// result.
    pub fn apply_custom_destinations(&mut self, section: &str, exists: &dyn Fn(&str) -> bool, full_path: &dyn Fn(&str) -> String) -> Result<(), u32> {
        const E_FAIL: u32 = 0x8000_4005;
        const INVALID_NAME: u32 = 0x8007_007B;
        let mut result = Ok(());
        for list in self.directive(section, "CustomDestination") {
            for line in self.section(&list).unwrap_or_default().to_vec() {
                let Some((ids, target)) = line.split_once('=') else { continue };
                let target_fields = self.fields(target);
                let target_section = target_fields.first().cloned().unwrap_or_default();
                // No flags field at all reads as an empty one: 1 (#1222).
                let flags = custom_flags(target_fields.get(1).map(String::as_str).unwrap_or(""));
                if flags == u32::MAX {
                    // Windows: "Incorrect INF file syntax in section '...'".
                    for id in ids.split(',').map(str::trim) {
                        self.strings.remove(&id.to_ascii_lowercase());
                    }
                    result = result.and(Err(E_FAIL));
                    continue;
                }
                let entries: Vec<Vec<String>> = self
                    .section(&target_section)
                    .unwrap_or_default()
                    .to_vec()
                    .iter()
                    .map(|l| self.fields(l))
                    .collect();
                for (index, id) in ids.split(',').map(str::trim).enumerate() {
                    let Some(entry) = entries.get(index).or(entries.last()) else { continue };
                    let taken = key_path(entry)
                        .and_then(|path| registry::query(&path, entry.get(2).map(String::as_str).unwrap_or("")))
                        .map(|(_, data)| folder_value(&data.iter().map(|&b| b as char).collect::<String>()))
                        .filter(|v| flags & 0x10 != 0 || (!v.is_empty() && exists(v)));
                    let folder = match taken {
                        Some(_) if flags & 0x22 == 0x22 => Err(E_FAIL),
                        None if flags & 0x22 == 0x22 => Ok(entry.get(4).cloned().unwrap_or_default()),
                        Some(value) if flags & 1 != 0 => {
                            if value.is_empty() { Err(INVALID_NAME) } else { Ok(full_path(&value)) }
                        }
                        Some(_) => Ok(full_path(entry.get(1).map(String::as_str).unwrap_or(""))),
                        None if flags & 2 != 0 => Err(E_FAIL),
                        None => Ok(entry.get(4).cloned().unwrap_or_default()),
                    };
                    match folder {
                        Ok(folder) => self.define(id, &folder),
                        Err(error) => {
                            self.strings.remove(&id.to_ascii_lowercase());
                            result = result.and(Err(error));
                        }
                    }
                }
            }
        }
        result
    }

    /// The folder a copy list goes to (`[DestinationDirs]`: `LDID[,subdir]`).
    pub fn destination(&self, list: &str) -> Option<String> {
        let entry = self.value_fields("DestinationDirs", list).or_else(|| self.value_fields("DestinationDirs", "DefaultDestDir"))?;
        let mut dir = self.substitute(&format!("%{}%", entry.first()?.trim()));
        if let Some(sub) = entry.get(1).filter(|s| !s.is_empty()) {
            dir = format!("{}\\{}", dir.trim_end_matches('\\'), sub);
        }
        Some(dir)
    }

    /// Where a file to copy is, by the INF's own lists: `[SourceDisksFiles]`
    /// gives the file's disk and subfolder (`name=disk[,subdir]`),
    /// `[SourceDisksNames]` the disk's cabinet and folder (`disk =
    /// description,cabinet,unused,path`). Each list is read from its
    /// platform's section first (`.amd64` for a 64-bit process, `.x86`
    /// for a 32-bit one), key by key, then from the plain one. The folder
    /// is the disk's path and then the subfolder, both under the INF's
    /// folder (a leading `\` too). Measured on Windows with
    /// scripts/windows-oracle/adv1129.c (#1129); IE5's DirectX INFs copy
    /// their DLLs out of their cabinet this way (`1 =
    /// %DiskName%,DXMINI.CAB,0`, #1114).
    pub fn file_source(&self, file: &str, x64: bool) -> FileSource {
        let platform = if x64 { "amd64" } else { "x86" };
        let lookup = |section: &str, key: &str| {
            self.value_fields(&format!("{section}.{platform}"), key).or_else(|| self.value_fields(section, key))
        };
        let Some(entry) = lookup("SourceDisksFiles", file) else {
            return FileSource::default();
        };
        let disk = entry.first().map(|d| d.trim().to_owned()).unwrap_or_default();
        let names = lookup("SourceDisksNames", &disk).unwrap_or_default();
        let path = names.get(3).map(String::as_str).unwrap_or("");
        let subdir = entry.get(1).map(String::as_str).unwrap_or("");
        let folder = [path, subdir]
            .iter()
            .map(|part| part.trim().trim_matches('\\'))
            .filter(|part| !part.is_empty())
            .collect::<Vec<_>>()
            .join("\\");
        let cabinet = names.get(1).map(|c| c.trim().to_owned()).filter(|c| !c.is_empty());
        FileSource { folder, cabinet }
    }

    /// The fields of a `key=` line.
    fn value_fields(&self, section: &str, key: &str) -> Option<Vec<String>> {
        self.section(section)?.iter().find_map(|line| {
            let (name, value) = line.split_once('=')?;
            name.trim().eq_ignore_ascii_case(key).then(|| self.fields(value))
        })
    }

    /// The files of a copy list: (target name, source name).
    pub fn copy_list(&self, list: &str) -> Vec<(String, String)> {
        if let Some(file) = list.strip_prefix('@') {
            return vec![(file.to_owned(), file.to_owned())];
        }
        self.section(list)
            .unwrap_or_default()
            .iter()
            .filter_map(|line| {
                let fields = self.fields(line);
                let target = fields.first().filter(|t| !t.is_empty())?.clone();
                let source = fields.get(1).filter(|s| !s.is_empty()).cloned().unwrap_or_else(|| target.clone());
                Some((target, source))
            })
            .collect()
    }

    /// The text of a `key=` line, substituted and unquoted, commas kept.
    fn value_text(&self, section: &str, key: &str) -> Option<String> {
        self.section(section)?.iter().find_map(|line| {
            let (name, value) = line.split_once('=')?;
            name.trim().eq_ignore_ascii_case(key).then(|| unquote(&self.substitute(value.trim())))
        })
    }

    /// ADVPACK's `PerUserInstall=Section`: the component's Active Setup
    /// entry, `HKLM\Software\Microsoft\Active Setup\Installed
    /// Components\{GUID}`, from the section's `GUID`, `DisplayName` (the
    /// key's default value), `ComponentID`, `Version`, `Locale`,
    /// `IsInstalled` (a DWORD, 1 if not given) and `StubPath`. Internet
    /// Explorer's setup reads the entry back after a component's INF ran:
    /// with none, the component "did not write to InstalledComponent
    /// branch" and counts as failed (#431).
    pub fn install_per_user(&self, section: &str) {
        for list in self.directive(section, "PerUserInstall") {
            let Some(guid) = self.value_text(&list, "GUID").filter(|g| !g.is_empty()) else {
                continue;
            };
            let key = format!("HKEY_LOCAL_MACHINE\\Software\\Microsoft\\Active Setup\\Installed Components\\{guid}");
            registry::create_key(&key);
            for (entry, value) in [("DisplayName", ""), ("ComponentID", "ComponentID"), ("Version", "Version"), ("Locale", "Locale"), ("StubPath", "StubPath")] {
                if let Some(text) = self.value_text(&list, entry) {
                    registry::set_string(&key, value, text.as_bytes());
                }
            }
            let installed = self.value_text(&list, "IsInstalled").map_or(1, |v| number(&v));
            registry::set(&key, "IsInstalled", 4, &installed.to_le_bytes());
        }
    }

    /// Process a section's `DelReg` and then its `AddReg` sections.
    pub fn install_registry(&self, section: &str) {
        for name in self.directive(section, "DelReg") {
            for line in self.section(&name).unwrap_or_default() {
                del_reg(&self.fields(line));
            }
        }
        for name in self.directive(section, "AddReg") {
            for line in self.section(&name).unwrap_or_default() {
                add_reg(&self.fields(line));
            }
        }
    }
}

fn strip_comment(line: &str) -> &str {
    let mut quoted = false;
    for (index, c) in line.char_indices() {
        match c {
            '"' => quoted = !quoted,
            ';' if !quoted => return &line[..index],
            _ => {}
        }
    }
    line
}

fn unquote(text: &str) -> String {
    let text = text.trim();
    if text.len() >= 2 && text.starts_with('"') && text.ends_with('"') {
        text[1..text.len() - 1].replace("\"\"", "\"")
    } else {
        text.to_owned()
    }
}

/// Split a line at commas outside quotes, unquoting each field.
pub fn fields(line: &str) -> Vec<String> {
    let mut list = Vec::new();
    let mut field = String::new();
    let mut quoted = false;
    let mut chars = line.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '"' if quoted && chars.peek() == Some(&'"') => {
                field.push('"');
                chars.next();
            }
            '"' => quoted = !quoted,
            ',' if !quoted => list.push(std::mem::take(&mut field).trim().to_owned()),
            _ => field.push(c),
        }
    }
    list.push(field.trim().to_owned());
    list
}

fn root(name: &str) -> Option<&'static str> {
    Some(match name.to_ascii_uppercase().as_str() {
        "HKCR" | "HKEY_CLASSES_ROOT" => "HKEY_CLASSES_ROOT",
        "HKCU" | "HKEY_CURRENT_USER" => "HKEY_CURRENT_USER",
        "HKLM" | "HKEY_LOCAL_MACHINE" => "HKEY_LOCAL_MACHINE",
        "HKU" | "HKEY_USERS" => "HKEY_USERS",
        _ => return None,
    })
}

/// A folder read from the registry for a custom destination, as ADVPACK
/// takes it: without the string's NUL nor the `;` and spaces at its end (a search path's
/// separator, as in IE5's `App Paths\IEXPLORE.EXE` "Path"
/// `C:\PROGRA~1\INTERN~1\;`) nor then a `\` after a folder's name; a
/// `;` inside stays (measured, scripts/windows-oracle/adv431.c, #431).
fn folder_value(value: &str) -> String {
    let value = value.trim_end_matches(|c: char| c == ';' || c == '\0' || c.is_whitespace());
    match value.strip_suffix('\\') {
        Some(folder) if !folder.ends_with(':') => folder.to_string(),
        _ => value.to_string(),
    }
}

fn key_path(fields: &[String]) -> Option<String> {
    let root = root(fields.first()?)?;
    let sub = fields.get(1).map(String::as_str).unwrap_or("");
    Some(if sub.is_empty() { root.to_owned() } else { format!("{root}\\{sub}") })
}

fn number(text: &str) -> u32 {
    let text = text.trim();
    if let Some(hex) = text.strip_prefix("0x").or_else(|| text.strip_prefix("0X")) {
        u32::from_str_radix(hex, 16).unwrap_or(0)
    } else {
        text.parse::<i64>().map(|v| v as u32).unwrap_or(0)
    }
}

/// A CustomDestination line's flags as ADVPACK reads them (measured,
/// scripts/windows-oracle/adv431.c, #1200): decimal only, spaces around
/// and a sign allowed, read up to the first other character (`18abc` is
/// 18, `abc` and `0x12` are 0), wrapping at 2^32 (`4294967297` is 1, `-3`
/// is 0xfffffffd); an empty field is 1, and so is a line without the
/// field (`49000=Dir`, #1222).
fn custom_flags(text: &str) -> u32 {
    let text = text.trim();
    if text.is_empty() {
        return 1;
    }
    let (negative, digits) = match text.as_bytes()[0] {
        b'-' => (true, &text[1..]),
        b'+' => (false, &text[1..]),
        _ => (false, text),
    };
    let value = digits
        .bytes()
        .take_while(u8::is_ascii_digit)
        .fold(0u32, |value, digit| value.wrapping_mul(10).wrapping_add(u32::from(digit - b'0')));
    if negative { value.wrapping_neg() } else { value }
}

const FLG_BINVALUETYPE: u32 = 0x1;
const FLG_NOCLOBBER: u32 = 0x2;
const FLG_DELVAL: u32 = 0x4;
const FLG_APPEND: u32 = 0x8;
const FLG_KEYONLY: u32 = 0x10;
const FLG_OVERWRITEONLY: u32 = 0x20;
const TYPE_MULTI_SZ: u32 = 0x10000;
const TYPE_EXPAND_SZ: u32 = 0x20000;
const TYPE_DWORD: u32 = 0x10001;
const TYPE_NONE: u32 = 0x20001;

/// `root, subkey, value name, flags, data...`
fn add_reg(fields: &[String]) {
    let Some(path) = key_path(fields) else {
        return;
    };
    let name = fields.get(2).map(String::as_str).unwrap_or("");
    let flags = fields.get(3).map(|f| number(f)).unwrap_or(0);
    let data = fields.get(4..).unwrap_or_default();
    if flags & FLG_DELVAL != 0 {
        registry::delete_value(&path, name);
        return;
    }
    let exists = registry::query(&path, name).is_some();
    if (flags & FLG_NOCLOBBER != 0 && exists) || (flags & FLG_OVERWRITEONLY != 0 && !exists) {
        return;
    }
    if flags & FLG_KEYONLY != 0 || (fields.len() <= 2) {
        registry::create_key(&path);
        return;
    }
    if fields.len() <= 3 && name.is_empty() {
        registry::create_key(&path);
        return;
    }
    let (kind, bytes): (u32, Vec<u8>) = match flags & 0xFFFF_0001 {
        TYPE_DWORD => {
            // A number, or four hex bytes.
            if data.len() >= 4 {
                (4, data.iter().take(4).map(|b| u8::from_str_radix(b.trim(), 16).unwrap_or(0)).collect())
            } else {
                (4, number(data.first().map(String::as_str).unwrap_or("0")).to_le_bytes().to_vec())
            }
        }
        TYPE_NONE => (0, hex_bytes(data)),
        TYPE_MULTI_SZ => {
            let mut bytes = Vec::new();
            if flags & FLG_APPEND != 0 {
                if let Some((_, old)) = registry::query(&path, name) {
                    bytes = old;
                    while bytes.last() == Some(&0) {
                        bytes.pop();
                    }
                    if !bytes.is_empty() {
                        bytes.push(0);
                    }
                }
            }
            for item in data {
                bytes.extend_from_slice(&ansi(item));
                bytes.push(0);
            }
            bytes.push(0);
            (7, bytes)
        }
        TYPE_EXPAND_SZ => (2, ansi(data.first().map(String::as_str).unwrap_or(""))),
        other if other & FLG_BINVALUETYPE != 0 => {
            // REG_BINARY, or the type in the high word.
            let kind = if flags >> 16 != 0 { flags >> 16 } else { 3 };
            (kind, hex_bytes(data))
        }
        _ => (1, ansi(data.first().map(String::as_str).unwrap_or(""))),
    };
    registry::set(&path, name, kind, &bytes);
}

fn hex_bytes(fields: &[String]) -> Vec<u8> {
    fields.iter().filter_map(|b| u8::from_str_radix(b.trim(), 16).ok()).collect()
}

fn ansi(text: &str) -> Vec<u8> {
    text.chars().map(|c| if (c as u32) < 0x100 { c as u32 as u8 } else { b'?' }).collect()
}

/// `root, subkey[, value name]`
fn del_reg(fields: &[String]) {
    let Some(path) = key_path(fields) else {
        return;
    };
    match fields.get(2) {
        Some(name) if fields.len() > 2 => registry::delete_value(&path, name),
        _ => registry::delete_key(&path),
    }
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::*;

    /// GetFullPathName against `cwd`, as ADVPACK's caller makes a custom
    /// folder whole.
    fn in_folder(cwd: &str) -> impl Fn(&str) -> String + '_ {
        move |path| String::from_utf8_lossy(&crate::win32::crt::full_path_name(cwd.as_bytes(), path.as_bytes())).into_owned()
    }

    #[test]
    fn sections_strings_and_fields() {
        let inf = Inf::parse(
            "[Version]\r\nSignature=\"$CHICAGO$\" ; comment\r\n[Install]\r\nAddReg=A, B\r\n[A]\r\n\
             HKCR,\"CLSID\\%CLSID%\",,,\"%DESC%\"\r\n[Strings]\r\nCLSID=\"{1}\"\r\nDESC=\"Say \"\"hi\"\"\"\r\n",
        );
        assert_eq!(inf.value("Version", "Signature").as_deref(), Some("$CHICAGO$"));
        assert_eq!(inf.directive("Install", "AddReg"), ["A", "B"]);
        assert_eq!(inf.fields(&inf.section("A").unwrap()[0]), ["HKCR", "CLSID\\{1}", "", "", "Say \"hi\""]);
        assert_eq!(inf.substitute("%11%\\X.DLL %% %UNKNOWN%"), "C:\\WINDOWS\\SYSTEM\\X.DLL % %UNKNOWN%");
    }

    /// A file's cabinet: its disk in `[SourceDisksFiles]`, that disk's
    /// second field in `[SourceDisksNames]`, strings substituted and quotes
    /// gone (IE5's msdxmini.inf and swflash.inf, #1114).
    #[test]
    fn a_files_cabinet_is_its_disks_second_field() {
        let inf = Inf::parse(
            "[SourceDisksNames]\r\n1 = %DiskName%,DX.CAB,0\r\n2=\"Files\",\"Other.cab\",1\r\n3=\"No cabinet\"\r\n\
             [SourceDisksFiles]\r\nddraw.dll=1\r\nflash.ocx = 2\r\nloose.dll=3\r\nlost.dll=9\r\n\
             [Strings]\r\nDiskName=\"Disk\"\r\n",
        );
        let cabinet = |file: &str| inf.file_source(file, false).cabinet;
        assert_eq!(cabinet("DDRAW.DLL").as_deref(), Some("DX.CAB"), "names compared without case");
        assert_eq!(cabinet("flash.ocx").as_deref(), Some("Other.cab"));
        assert_eq!(cabinet("loose.dll"), None, "a disk without a cabinet");
        assert_eq!(cabinet("lost.dll"), None, "a disk not listed");
        assert_eq!(cabinet("unlisted.dll"), None, "a file not listed");
        assert_eq!(Inf::parse("[Version]\r\n").file_source("ddraw.dll", false), FileSource::default());
    }

    /// The folder a file comes from, as Windows' ADVPACK took it
    /// (scripts/windows-oracle/adv1129.c, runs 50797328317 on Server 2022
    /// and 2025, 32- and 64-bit, the same answers): the disk's path, then
    /// the file's subfolder, both under the INF's folder, a leading `\`
    /// too; the platform's sections (`.x86` in a 32-bit process, `.amd64`
    /// in a 64-bit one) before the plain ones, key by key (#1129).
    #[test]
    fn a_files_folder_is_its_disks_path_then_its_subfolder_by_platform() {
        let inf = Inf::parse(
            "[SourceDisksNames]\r\n1=\"Disk1\",,,sub1\r\n2=\"Disk2\",,,\r\n3=\"Disk3\",,,plain\r\n\
             5=\"Disk5\",cab5.cab,0,cabdir\r\n6=\"Disk6\",,,d6\r\n7=\"Disk7\",,,d7\r\n8=\"Disk8\",,,d8\r\n\
             9=\"Disk9\",,,only9\r\n10=\"Disk10\",,,\\abs10\r\n\
             [SourceDisksNames.x86]\r\n3=\"Disk3\",,,x86dir\r\n\
             [SourceDisksNames.amd64]\r\n3=\"Disk3\",,,amd64dir\r\n\
             [SourceDisksFiles]\r\na.txt=1\r\nb.txt=2,subb\r\nc.txt=3\r\nc2.txt=6\r\ni.txt=9\r\nh.txt=1,subh\r\n\
             e.txt=5\r\nf.txt=5,fsub\r\nk.txt=10\r\n\
             [SourceDisksFiles.x86]\r\nc2.txt=7\r\n\
             [SourceDisksFiles.amd64]\r\nc2.txt=8\r\n",
        );
        let folder = |file: &str, x64: bool| inf.file_source(file, x64).folder;
        for x64 in [false, true] {
            assert_eq!(folder("a.txt", x64), "sub1");
            assert_eq!(folder("b.txt", x64), "subb");
            assert_eq!(folder("h.txt", x64), "sub1\\subh");
            assert_eq!(folder("i.txt", x64), "only9", "a disk only in the plain section");
            assert_eq!(folder("k.txt", x64), "abs10", "still under the INF's folder");
            assert_eq!(folder("j.txt", x64), "", "not listed: the INF's folder");
            assert_eq!(inf.file_source("e.txt", x64), FileSource { folder: "cabdir".into(), cabinet: Some("cab5.cab".into()) });
            assert_eq!(inf.file_source("f.txt", x64), FileSource { folder: "cabdir\\fsub".into(), cabinet: Some("cab5.cab".into()) });
        }
        assert_eq!(folder("c.txt", false), "x86dir");
        assert_eq!(folder("c.txt", true), "amd64dir");
        assert_eq!(folder("c2.txt", false), "d7");
        assert_eq!(folder("c2.txt", true), "d8");
    }

    /// A component's INF names its Active Setup entry with
    /// `PerUserInstall`; Internet Explorer 5's setup counts a component
    /// whose entry is missing as failed ("Installation Incomplete", #431).
    #[test]
    fn per_user_install_writes_the_components_installed_components_entry() {
        let _drive = crate::win32::crt::TestDir::drive("inf-per-user");
        let inf = Inf::parse(
            "[DefaultInstall]\r\nPerUserInstall=Entry\r\n\
             [Entry]\r\nDisplayName=%Name%\r\nComponentID=Widget\r\nGUID={12345678-1234-1234-1234-123456789abc} \r\n\
             Version=1,02,300,4000\r\nLocale=%Lang%\r\nStubPath=\"rundll32 x.dll,Run\"\r\nRollbackUninstall=1\r\n\
             [NoGuid]\r\nPerUserInstall=Nameless\r\n[Nameless]\r\nDisplayName=x\r\n\
             [Strings]\r\nName=\"A Widget\"\r\nLang=EN\r\n",
        );
        inf.install_per_user("DefaultInstall");
        let key = "HKEY_LOCAL_MACHINE\\Software\\Microsoft\\Active Setup\\Installed Components\\{12345678-1234-1234-1234-123456789abc}";
        let text = |value: &str| registry::query(key, value).map(|(kind, data)| (kind, String::from_utf8_lossy(&data).trim_end_matches('\0').to_string()));
        assert_eq!(text(""), Some((1, "A Widget".into())), "the display name is the key's own value");
        assert_eq!(text("ComponentID"), Some((1, "Widget".into())));
        assert_eq!(text("Version"), Some((1, "1,02,300,4000".into())), "commas kept");
        assert_eq!(text("Locale"), Some((1, "EN".into())));
        assert_eq!(text("StubPath"), Some((1, "rundll32 x.dll,Run".into())));
        assert_eq!(registry::query(key, "IsInstalled"), Some((4, 1u32.to_le_bytes().to_vec())));
        assert_eq!(registry::query(key, "RollbackUninstall"), None, "ADVPACK's own, not the entry's");
        // No GUID: nothing to write.
        inf.install_per_user("NoGuid");
        assert_eq!(registry::subkeys("HKEY_LOCAL_MACHINE\\Software\\Microsoft\\Active Setup\\Installed Components").len(), 1);
    }

    /// What Internet Explorer 5's setup needed of a section's registry
    /// lists (its DLLs register from the INF in their REGINST resource,
    /// MSHTML's document class among them): DelReg first, then AddReg,
    /// with setupapi's flags.
    #[test]
    fn a_sections_delreg_then_addreg_write_the_registry_with_setupapis_flags() {
        let _drive = crate::win32::crt::TestDir::drive("inf-registry");
        const T: &str = "HKEY_LOCAL_MACHINE\\Software\\T";
        registry::set("HKEY_CLASSES_ROOT\\CLSID\\{1}\\Old", "", 1, b"x");
        registry::set(T, "Stale", 1, b"x");
        registry::set(T, "Keep", 1, b"kept");
        registry::set(T, "Del", 1, b"x");
        let mut inf = Inf::parse(
            "[Reg]\r\nDelReg=Gone\r\nAddReg=Classes, Values\r\n\
             [Gone]\r\nHKCR,\"CLSID\\{1}\\Old\"\r\nHKLM,\"Software\\T\",\"Stale\"\r\n\
             [Classes]\r\n\
             HKCR,\"CLSID\\%CLSID%\\InprocServer32\",,,\"%_SYS_MOD_PATH%\"\r\n\
             HKCR,\"CLSID\\%CLSID%\\InprocServer32\",\"ThreadingModel\",,\"Apartment\"\r\n\
             [Values]\r\n\
             HKLM,\"Software\\T\",\"Count\",0x10001,5\r\n\
             HKLM,\"Software\\T\",\"Four\",0x10001,01,00,00,80\r\n\
             HKLM,\"Software\\T\",\"Bytes\",1,01,02,ff\r\n\
             HKLM,\"Software\\T\",\"List\",0x10000,\"a\",\"b\"\r\n\
             HKLM,\"Software\\T\",\"List\",0x10008,\"c\"\r\n\
             HKLM,\"Software\\T\",\"Path\",0x20000,\"%%SystemRoot%%\\x\"\r\n\
             HKLM,\"Software\\T\",\"Keep\",2,\"new\"\r\n\
             HKLM,\"Software\\T\",\"Absent\",0x20,\"x\"\r\n\
             HKLM,\"Software\\T\",\"Del\",4\r\n\
             HKLM,\"Software\\T\\Sub\"\r\n\
             [Strings]\r\nCLSID=\"{25336920-03F9-11CF-8FD0-00AA00686F13}\"\r\n",
        );
        // RegInstall's own strings: where the DLL is.
        inf.define("_SYS_MOD_PATH", "C:\\WINDOWS\\SYSTEM\\MSHTML.DLL");
        inf.install_registry("Reg");
        let server = "HKEY_CLASSES_ROOT\\CLSID\\{25336920-03F9-11CF-8FD0-00AA00686F13}\\InprocServer32";
        assert_eq!(registry::query(server, ""), Some((1, b"C:\\WINDOWS\\SYSTEM\\MSHTML.DLL".to_vec())));
        assert_eq!(registry::query(server, "ThreadingModel"), Some((1, b"Apartment".to_vec())));
        assert!(!registry::key_exists("HKEY_CLASSES_ROOT\\CLSID\\{1}\\Old"), "DelReg without a value name: the key");
        assert_eq!(registry::query(T, "Stale"), None, "DelReg with one: the value");
        assert_eq!(registry::query(T, "Count"), Some((4, 5u32.to_le_bytes().to_vec())));
        assert_eq!(registry::query(T, "Four"), Some((4, vec![1, 0, 0, 0x80])), "a DWORD as four hex bytes");
        assert_eq!(registry::query(T, "Bytes"), Some((3, vec![1, 2, 0xFF])));
        assert_eq!(registry::query(T, "List"), Some((7, b"a\0b\0c\0".to_vec())), "FLG_ADDREG_APPEND adds to the list (read back without its last terminator)");
        assert_eq!(registry::query(T, "Path"), Some((2, b"%SystemRoot%\\x".to_vec())));
        assert_eq!(registry::query(T, "Keep"), Some((1, b"kept".to_vec())), "FLG_ADDREG_NOCLOBBER");
        assert_eq!(registry::query(T, "Absent"), None, "FLG_ADDREG_OVERWRITEONLY");
        assert_eq!(registry::query(T, "Del"), None, "FLG_ADDREG_DELVAL");
        assert!(registry::key_exists("HKEY_LOCAL_MACHINE\\Software\\T\\Sub"), "a line with no value: the key alone");
    }

    /// The copy lists of IE5's component INFs: a list's files with the
    /// names they have in the source, `@file`, where a list goes
    /// (`[DestinationDirs]`, with a custom folder read from the registry
    /// or its default), and the command sections.
    #[test]
    fn copy_lists_their_destinations_and_command_sections() {
        let _drive = crate::win32::crt::TestDir::drive("inf-copy");
        let mut inf = Inf::parse(
            "[Install]\r\nCopyFiles=Sys.Files, @readme.txt\r\nCustomDestination=Dirs\r\nRunPostSetupCommands=Cmds\r\n\
             [Dirs]\r\n49000=IE.Dir,5\r\n\
             [IE.Dir]\r\nHKLM,\"Software\\T\\Setup\",\"Path\",,\"C:\\Program Files\\Internet Explorer\"\r\n\
             [DestinationDirs]\r\nSys.Files=11\r\nApp.Files=49000,Plugins\r\nDefaultDestDir=10\r\n\
             [Sys.Files]\r\nshdocvw.dll\r\niexplore.exe,iexplore.ex_\r\n,skipped\r\n\
             [Cmds]\r\nrundll32.exe advpack.dll,DelNodeRunDLL32 \"%10%\\TEMP\\x\",1\r\n",
        );
        assert_eq!(inf.directive("Install", "CopyFiles"), ["Sys.Files", "@readme.txt"]);
        assert_eq!(
            inf.copy_list("Sys.Files"),
            [("shdocvw.dll".to_string(), "shdocvw.dll".to_string()), ("iexplore.exe".into(), "iexplore.ex_".into())]
        );
        assert_eq!(inf.copy_list("@readme.txt"), [("readme.txt".to_string(), "readme.txt".to_string())]);
        assert_eq!(inf.destination("Sys.Files").as_deref(), Some("C:\\WINDOWS\\SYSTEM"));
        assert_eq!(inf.destination("@readme.txt").as_deref(), Some("C:\\WINDOWS"), "DefaultDestDir");
        // The custom folder: its default while the registry does not say.
        let every = |_: &str| true;
        inf.apply_custom_destinations("Install", &every, &in_folder("C:\\cwd")).unwrap();
        assert_eq!(inf.destination("App.Files").as_deref(), Some("C:\\Program Files\\Internet Explorer\\Plugins"));
        registry::set("HKEY_LOCAL_MACHINE\\Software\\T\\Setup", "Path", 1, b"D:\\IE");
        inf.apply_custom_destinations("Install", &every, &in_folder("C:\\cwd")).unwrap();
        assert_eq!(inf.destination("App.Files").as_deref(), Some("D:\\IE\\Plugins"));
        // A search path's `;` at the end is no part of the folder (IE5's
        // App Paths "Path"); one inside is.
        for (value, folder) in [("C:\\PROGRA~1\\INTERN~1\\;", "C:\\PROGRA~1\\INTERN~1\\Plugins"), ("D:\\sp ;", "D:\\sp\\Plugins"), ("D:\\A;D:\\B", "D:\\A;D:\\B\\Plugins")] {
            registry::set("HKEY_LOCAL_MACHINE\\Software\\T\\Setup", "Path", 1, value.as_bytes());
            inf.apply_custom_destinations("Install", &every, &in_folder("C:\\cwd")).unwrap();
            assert_eq!(inf.destination("App.Files").as_deref(), Some(folder), "{value}");
        }
        assert_eq!(folder_value("C:\\"), "C:\\");
        // A command keeps its commas.
        assert_eq!(inf.directive_lines("Install", "RunPostSetupCommands"), ["rundll32.exe advpack.dll,DelNodeRunDLL32 C:\\WINDOWS\\TEMP\\x,1"]);
    }

    /// The registry's folder for a custom destination, as Windows takes it
    /// (scripts/windows-oracle/adv431.c, #1115): under flags 1 or 5 only
    /// when the folder is there, else the default; under 0x15 (flag 0x10)
    /// whether it is there or not.
    #[test]
    fn a_custom_folder_that_is_not_there_takes_its_default_without_flag_0x10() {
        let key = "HKEY_CURRENT_USER\\Software\\Otw1115";
        let there = |path: &str| path.eq_ignore_ascii_case("C:\\Windows");
        for (flags, value, folder) in [
            ("1", "C:\\Windows", "C:\\Windows"),
            ("5", "C:\\Windows\\;", "C:\\Windows"),
            ("21", "C:\\Windows", "C:\\Windows"),
            ("1", "C:\\otw1115\\plain", "C:\\default"),
            ("5", "C:\\otw1115\\IE\\;", "C:\\default"),
            ("21", "C:\\otw1115\\IE\\;", "C:\\otw1115\\IE"),
            ("21", "C:\\otw1115\\plain", "C:\\otw1115\\plain"),
            // A relative folder is made whole against the current folder.
            ("21", ";C:\\x", "C:\\cwd\\;C:\\x"),
        ] {
            let mut inf = Inf::parse(&format!(
                "[Install]\r\nCustomDestination=Dirs\r\n[Dirs]\r\n49000=Dir,{flags}\r\n\
                 [Dir]\r\nHKCU,\"Software\\Otw1115\",\"Path\",,\"C:\\default\"\r\n[T]\r\nWhere=\"%49000%\"\r\n"
            ));
            registry::set(key, "Path", 1, value.as_bytes());
            inf.apply_custom_destinations("Install", &there, &in_folder("C:\\cwd")).unwrap();
            assert_eq!(inf.value("T", "Where").as_deref(), Some(folder), "flags {flags}, {value}");
        }
    }

    /// CustomDestination's flags for a registry folder that is there, one
    /// that is not, an empty value and no value, as TranslateInfString
    /// answered on Windows Server 2022 and 2025
    /// (scripts/windows-oracle/adv431.c), replayed line by line: each bit
    /// alone and in pairs (run 50810846128, #1178); each bit from 0x200 up
    /// alone, with 1 and with 0x10, every combination of the bits up to
    /// 0x100, a few masks and the same numbers spelt differently (run
    /// 50832756647, #1200); a line with no flags field and other empty
    /// fields (run 50841204789, #1222). One test: the cases share a
    /// registry key.
    #[test]
    fn custom_destination_flags_replay_windows() {
        let key = "HKEY_CURRENT_USER\\Software\\Otw1178";
        let there = |path: &str| path.eq_ignore_ascii_case("C:\\Windows");
        let mut replayed = 0;
        for (kept, round) in [
            (include_str!("testdata/adv1178-windows.txt"), "#1178"),
            (include_str!("testdata/adv1200-windows.txt"), "#1200"),
            (include_str!("testdata/adv1222-windows.txt"), "#1222"),
        ] {
            let mut lines = kept.lines();
            let cwd = lines.next().unwrap().strip_prefix(round).unwrap().strip_prefix(" cwd=[").unwrap().trim_end_matches(']').to_string();
            for line in lines {
                // The probe wrote the flags in decimal, or as spelt.
                let (flags, rest) = if let Some(rest) = line.strip_prefix("flags 0x") {
                    let (flags, rest) = rest.split_once(' ').unwrap();
                    (u32::from_str_radix(flags, 16).unwrap().to_string(), rest)
                } else if let Some(rest) = line.strip_prefix("spelling [") {
                    let (flags, rest) = rest.split_once("] ").unwrap();
                    (flags.to_string(), rest)
                } else {
                    continue; // a part's heading, or an install line
                };
                let (value, answer) = rest.split_once(": ").unwrap();
                let (hr, folder) = answer.strip_prefix("hr=").unwrap().split_once(" where=[").unwrap();
                let (hr, folder) = (u32::from_str_radix(hr.trim_start_matches("0x"), 16).unwrap(), folder.trim_end().trim_end_matches(']'));
                match value {
                    "there" => registry::set(key, "Path", 1, b"C:\\Windows\0"),
                    "missing" => registry::set(key, "Path", 1, b"C:\\otw1178\\none\0"),
                    "empty" => registry::set(key, "Path", 1, b"\0"),
                    _ => registry::delete_value(key, "Path"),
                }
                // NONE: a line with no flags field at all (#1222).
                let field = if flags == "NONE" { String::new() } else { format!(",{flags}") };
                let mut inf = Inf::parse(&format!(
                    "[Install]\r\nCustomDestination=Dirs\r\n[Dirs]\r\n49000=Dir{field}\r\n\
                     [Dir]\r\nHKCU,\"Software\\Otw1178\",\"Path\",\"Prompt1178\",\"C:\\default1178\"\r\n\
                     [Names]\r\nWhere=\"%49000%\\sub\"\r\n"
                ));
                let result = inf.apply_custom_destinations("Install", &there, &in_folder(&cwd));
                if hr == 0 {
                    assert_eq!(result, Ok(()), "{line}");
                    assert_eq!(inf.value("Names", "Where").as_deref(), Some(folder), "{line}");
                } else {
                    assert_eq!(result, Err(hr), "{line}");
                    assert_eq!(inf.value("Names", "Where").as_deref(), Some("%49000%\\sub"), "{line}");
                }
                replayed += 1;
            }
        }
        assert_eq!(replayed, 92 + 23 * 3 * 4 + 8 * 4 + 512 * 4 + 26 * 4 + 6 * 4);
    }

    /// How ADVPACK reads a CustomDestination line's flags (#1200).
    #[test]
    fn custom_destination_flags_are_read_as_wrapping_decimal() {
        for (text, flags) in [
            ("18", 18),
            (" 18", 18),
            ("+18", 18),
            ("18abc", 18),
            ("0x12", 0),
            ("abc", 0),
            ("", 1),
            ("-1", u32::MAX),
            ("-3", 0xffff_fffd),
            ("4294967295", u32::MAX),
            ("4294967297", 1),
            ("99999999999", 0x4876_e7ff),
        ] {
            assert_eq!(custom_flags(text), flags, "{text:?}");
        }
    }
}
