//! The MS-DOS device names programs define (DefineDosDevice, #2260): what
//! each stands for, the newest definition first, for every process of the
//! session. A drive letter defined as a folder (`subst`) is that folder:
//! [`through`] puts the folder in a path before anything looks at it, so
//! that the file, the name it is kept by and who may touch it are the
//! folder's own.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::borrow::Cow;

const ERROR_FILE_NOT_FOUND: u32 = 2;

struct Device {
    /// As it was first defined.
    name: String,
    /// What it stands for, newest first.
    targets: Vec<String>,
    /// It had more than one: QueryDosDevice's list keeps one NUL more
    /// from then on, also when one is left.
    had_more: bool,
}

type Names = Vec<Device>;

static DEFINED: std::sync::Mutex<Names> = std::sync::Mutex::new(Vec::new());

#[cfg(any(test, feature = "testing"))]
thread_local! {
    /// A unit test's own (this thread only).
    static TEST_DEFINED: std::cell::RefCell<Names> = const { std::cell::RefCell::new(Vec::new()) };
}

fn with<R>(f: impl FnOnce(&mut Names) -> R) -> R {
    #[cfg(any(test, feature = "testing"))]
    if crate::unit_tests() {
        return TEST_DEFINED.with(|names| f(&mut names.borrow_mut()));
    }
    f(&mut DEFINED.lock().unwrap_or_else(std::sync::PoisonError::into_inner))
}

/// `name` stands for `target` (an NT path) from now on.
pub fn define_device(name: &str, target: String) {
    with(|names| match names.iter_mut().find(|device| device.name.eq_ignore_ascii_case(name)) {
        Some(device) => {
            device.targets.insert(0, target);
            device.had_more = true;
        }
        None => names.push(Device { name: name.to_string(), targets: vec![target], had_more: false }),
    });
}

/// Take back the newest definition of `name` that begins with `target`
/// (or, `exact`, is it), in any case; without one the newest of all. What
/// is not there is taken back too, but for an `exact` one
/// (ERROR_FILE_NOT_FOUND).
pub fn undefine_device(name: &str, target: Option<&str>, exact: bool) -> Result<(), u32> {
    let is = |of: &String| match target {
        None => true,
        Some(target) if exact => of.eq_ignore_ascii_case(target),
        Some(target) => of.get(..target.len()).is_some_and(|start| start.eq_ignore_ascii_case(target)),
    };
    let gone = with(|names| {
        let index = names.iter().position(|device| device.name.eq_ignore_ascii_case(name))?;
        let targets = &mut names[index].targets;
        targets.remove(targets.iter().position(is)?);
        if targets.is_empty() {
            names.remove(index);
        }
        Some(())
    });
    if gone.is_none() && exact { Err(ERROR_FILE_NOT_FOUND) } else { Ok(()) }
}

/// What `name` stands for as QueryDosDevice lists it but for the last two
/// NULs: newest first, a NUL between; None for one nobody defined.
pub(super) fn device_list(name: &str) -> Option<String> {
    with(|names| names.iter().find(|device| device.name.eq_ignore_ascii_case(name)).map(|device| device.targets.join("\0") + if device.had_more { "\0" } else { "" }))
}

/// The names that are defined and are no drive letters.
pub(super) fn defined_names() -> Vec<String> {
    with(|names| names.iter().map(|device| device.name.clone()).filter(|name| letter_of(name).is_none()).collect())
}

fn letter_of(name: &str) -> Option<u8> {
    match name.as_bytes() {
        [letter, b':'] if letter.is_ascii_alphabetic() => Some(letter.to_ascii_uppercase()),
        _ => None,
    }
}

/// The drive letters that are defined, as GetLogicalDrives' bits.
pub fn defined_letters() -> u32 {
    with(|names| names.iter().filter_map(|device| letter_of(&device.name)).fold(0, |mask, letter| mask | 1 << (letter - b'A')))
}

/// The folder drive `letter` is defined as (`C:\one`); None for a drive
/// that is not defined, or as no folder of a drive.
fn folder_of(letter: u8) -> Option<String> {
    let target = with(|names| names.iter().find(|device| letter_of(&device.name) == Some(letter.to_ascii_uppercase())).and_then(|device| device.targets.first().cloned()))?;
    if let Some(path) = target.strip_prefix("\\??\\").or_else(|| target.strip_prefix("\\DosDevices\\")) {
        return (path.as_bytes().get(1) == Some(&b':')).then(|| path.to_string());
    }
    (b'C'..=b'Z').find_map(|letter| {
        let rest = target.strip_prefix(super::volume_device(letter).as_str()).filter(|rest| rest.is_empty() || rest.starts_with('\\'))?;
        Some(format!("{}:{rest}", letter as char))
    })
}

/// Whether drive `letter` is defined and the folder it stands for is
/// there; None for a drive that is not defined.
pub fn defined_folder_is_there(letter: u8) -> Option<bool> {
    if !letter.is_ascii_alphabetic() || defined_letters() & 1 << (letter.to_ascii_uppercase() - b'A') == 0 {
        return None;
    }
    Some(super::host_path(&[letter, b':', b'\\']).is_some_and(|folder| folder.is_dir()))
}

/// The drive the files of `letter` are on.
pub(super) fn drive_behind(letter: u8) -> u8 {
    let mut letter = letter;
    for _ in 0..MOST_DEEP {
        match folder_of(letter) {
            Some(folder) => letter = folder.as_bytes()[0],
            None => break,
        }
    }
    letter
}

/// How many defined drives may stand for one another's folders (two that
/// stand for each other are no folder).
const MOST_DEEP: usize = 8;

/// `path` as CreateFile opens it: `\\.\NAME`, a name a program defined, is
/// what it stands for (the device `\Device\Null` as `\\.\NUL`, a file or
/// a folder as its path). A device OTW has no path for stays the name,
/// which is no file.
pub fn defined_path(path: Vec<u8>) -> Vec<u8> {
    let Some(name) = path.strip_prefix(b"\\\\.\\").and_then(|name| std::str::from_utf8(name).ok()) else { return path };
    let target = with(|names| names.iter().find(|device| letter_of(&device.name).is_none() && device.name.eq_ignore_ascii_case(name)).and_then(|device| device.targets.first().cloned()));
    match target {
        None => path,
        Some(target) => match target.strip_prefix("\\??\\") {
            Some(plain) => plain.as_bytes().to_vec(),
            None => super::dos_devices::standard_name(&target).map_or(path, |name| format!("\\\\.\\{name}").into_bytes()),
        },
    }
}

/// `path` with the folder a defined drive stands for in the drive's place
/// (`Q:\x` as `C:\one\x`); as it is on any other. A defined drive that is
/// no folder keeps its letter, which no file is on.
pub(super) fn through(path: &[u8]) -> Cow<'_, [u8]> {
    if defined_letters() == 0 {
        return Cow::Borrowed(path);
    }
    let text = String::from_utf8_lossy(path).replace('/', "\\");
    let plain = text.strip_prefix("\\\\?\\").or_else(|| text.strip_prefix("\\\\.\\")).unwrap_or(&text);
    let mut now = plain.to_string();
    for _ in 0..MOST_DEEP {
        let bytes = now.as_bytes();
        if bytes.get(1) != Some(&b':') || !bytes[0].is_ascii_alphabetic() {
            break;
        }
        let Some(folder) = folder_of(bytes[0]) else { break };
        // (`..` does not lead out of the drive.)
        let mut parts: Vec<&str> = Vec::new();
        for part in now[2..].split('\\').filter(|part| !part.is_empty() && *part != ".") {
            if part == ".." {
                parts.pop();
            } else {
                parts.push(part);
            }
        }
        let mut next = folder.trim_end_matches('\\').to_string();
        for part in &parts {
            next.push('\\');
            next.push_str(part);
        }
        if parts.is_empty() && next.len() == 2 {
            next.push('\\');
        }
        now = next;
    }
    if now == plain { Cow::Borrowed(path) } else { Cow::Owned(now.into_bytes()) }
}

#[cfg(test)]
#[path = "dos_defined_tests.rs"]
mod tests;
