//! Reparse points' data (#1680): the REPARSE_DATA_BUFFER of a symbolic
//! link (IO_REPARSE_TAG_SYMLINK) and of a junction
//! (IO_REPARSE_TAG_MOUNT_POINT), as CreateSymbolicLink writes it and as
//! FSCTL_SET_REPARSE_POINT, FSCTL_GET_REPARSE_POINT and
//! FSCTL_DELETE_REPARSE_POINT take and give it, measured on Windows
//! (`scripts/windows-oracle/ntfile1599.c link1680`, Server 2025 and 2022,
//! 64-bit and 32-bit alike):
//!
//! - CreateSymbolicLink writes the print name first, then the substitute
//!   name, neither NUL-terminated; a target `X:\...` is substituted
//!   `\??\X:\...`, `\\?\X:\...` `\??\X:\...`, `\\server\share\...`
//!   `\??\UNC\server\share\...` (flags 0), and the print name is the
//!   target as given; any other target (`name`, `..\name`, `\rooted`,
//!   `t-dir/in.txt`, even `\??\X:\...`) is kept as given in both, flags
//!   SYMLINK_FLAG_RELATIVE; an empty target is ERROR_INVALID_REPARSE_DATA.
//! - FSCTL_SET_REPARSE_POINT keeps what it is given; data whose length is
//!   not the input's, or a header without names, is
//!   ERROR_INVALID_REPARSE_DATA.
//! - FSCTL_GET_REPARSE_POINT into fewer bytes than a GUID header (24) is
//!   ERROR_INSUFFICIENT_BUFFER, nothing written; into fewer than the data
//!   ERROR_MORE_DATA, the bytes that fit written and counted.
//! - FSCTL_DELETE_REPARSE_POINT takes 8 bytes (or 24) naming the tag: 4 is
//!   ERROR_INVALID_REPARSE_DATA, another tag ERROR_REPARSE_TAG_MISMATCH.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

pub const IO_REPARSE_TAG_MOUNT_POINT: u32 = 0xA000_0003;
pub const IO_REPARSE_TAG_SYMLINK: u32 = 0xA000_000C;
const SYMLINK_FLAG_RELATIVE: u32 = 1;

pub const ERROR_INSUFFICIENT_BUFFER: u32 = 122;
pub const ERROR_MORE_DATA: u32 = 234;
pub const ERROR_NOT_A_REPARSE_POINT: u32 = 4390;
pub const ERROR_INVALID_REPARSE_DATA: u32 = 4392;
pub const ERROR_REPARSE_TAG_MISMATCH: u32 = 4394;

/// REPARSE_GUID_DATA_BUFFER's header: the least FSCTL_GET_REPARSE_POINT
/// writes into.
const GUID_HEADER: usize = 24;
/// MAXIMUM_REPARSE_DATA_BUFFER_SIZE.
const MAXIMUM: usize = 16 * 1024;

/// A link's reparse point: what its data says.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Link {
    /// IO_REPARSE_TAG_SYMLINK or IO_REPARSE_TAG_MOUNT_POINT.
    pub tag: u32,
    /// The name the file system follows (`\??\C:\dir`, or a relative one).
    pub substitute: String,
    /// The name shown (`C:\dir`).
    pub print: String,
    /// SYMLINK_FLAG_RELATIVE (a symbolic link's only).
    pub relative: bool,
}

/// Where a link leads, as a Windows path.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Target {
    /// `C:\dir` or `\\server\share\dir`.
    Absolute(String),
    /// From the link's folder, as written.
    Relative(String),
}

/// Whether `text` is a drive's absolute path (`X:\...`, or `X:` alone).
fn drive_absolute(text: &str) -> bool {
    let b = text.as_bytes();
    b.len() >= 2 && b[0].is_ascii_alphabetic() && b[1] == b':' && (b.len() == 2 || b[2] == b'\\')
}

impl Link {
    /// The link CreateSymbolicLink makes to `target`: Err(the Win32
    /// error) for an empty one.
    pub fn symlink_to(target: &str) -> Result<Link, u32> {
        if target.is_empty() {
            return Err(ERROR_INVALID_REPARSE_DATA);
        }
        let substitute = if let Some(rest) = target.strip_prefix("\\\\?\\") {
            Some(format!("\\??\\{rest}"))
        } else if drive_absolute(target) {
            Some(format!("\\??\\{target}"))
        } else if let Some(rest) = target.strip_prefix("\\\\").filter(|rest| !rest.is_empty() && !rest.starts_with(['\\', '.', '?'])) {
            Some(format!("\\??\\UNC\\{rest}"))
        } else {
            None
        };
        Ok(match substitute {
            Some(substitute) => Link { tag: IO_REPARSE_TAG_SYMLINK, substitute, print: target.to_string(), relative: false },
            None => Link { tag: IO_REPARSE_TAG_SYMLINK, substitute: target.to_string(), print: target.to_string(), relative: true },
        })
    }

    /// A junction to the absolute Windows path `target` (`C:\dir`), as
    /// `mklink /J` and libuv write one.
    pub fn junction_to(target: &str) -> Link {
        Link { tag: IO_REPARSE_TAG_MOUNT_POINT, substitute: format!("\\??\\{target}"), print: target.to_string(), relative: false }
    }

    /// Its REPARSE_DATA_BUFFER, as Windows lays out the kind: a symbolic
    /// link's print name, then substitute name, without NULs
    /// (CreateSymbolicLink's); a junction's substitute name, then print
    /// name, each NUL-terminated (`mklink /J`'s and libuv's).
    pub fn to_bytes(&self) -> Vec<u8> {
        let units = |text: &str| -> Vec<u8> { text.encode_utf16().flat_map(u16::to_le_bytes).collect() };
        let (substitute, print) = (units(&self.substitute), units(&self.print));
        let (s, p) = (substitute.len() as u16, print.len() as u16);
        let mut names = Vec::new();
        let (mut header, offsets) = (Vec::new(), if self.tag == IO_REPARSE_TAG_SYMLINK { [p, s, 0, p] } else { [0, s, s + 2, p] });
        if self.tag == IO_REPARSE_TAG_SYMLINK {
            names.extend_from_slice(&print);
            names.extend_from_slice(&substitute);
        } else {
            names.extend_from_slice(&substitute);
            names.extend_from_slice(&[0, 0]);
            names.extend_from_slice(&print);
            names.extend_from_slice(&[0, 0]);
        }
        for value in offsets {
            header.extend_from_slice(&value.to_le_bytes());
        }
        if self.tag == IO_REPARSE_TAG_SYMLINK {
            header.extend_from_slice(&u32::from(self.relative).to_le_bytes());
        }
        let length = (header.len() + names.len()) as u16;
        let mut out = self.tag.to_le_bytes().to_vec();
        out.extend_from_slice(&length.to_le_bytes());
        out.extend_from_slice(&[0, 0]);
        out.extend_from_slice(&header);
        out.extend_from_slice(&names);
        out
    }

    /// A symbolic link's or junction's data read back (the 8-byte header
    /// included): Err(ERROR_INVALID_REPARSE_DATA) for data that is not
    /// whole, Err(ERROR_NOT_SUPPORTED) for another tag.
    pub fn parse(data: &[u8]) -> Result<Link, u32> {
        let tag = checked(data)?;
        let u16_at = |at: usize| data.get(at..at + 2).map(|b| usize::from(u16::from_le_bytes([b[0], b[1]]))).ok_or(ERROR_INVALID_REPARSE_DATA);
        let (buffer, relative) = match tag {
            IO_REPARSE_TAG_MOUNT_POINT => (16, false),
            IO_REPARSE_TAG_SYMLINK => {
                let flags = data.get(16..20).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]])).ok_or(ERROR_INVALID_REPARSE_DATA)?;
                (20, flags & SYMLINK_FLAG_RELATIVE != 0)
            }
            _ => return Err(50),
        };
        let name = |offset: usize, length: usize| -> Result<String, u32> {
            let bytes = data.get(buffer + offset..buffer + offset + length).ok_or(ERROR_INVALID_REPARSE_DATA)?;
            let units: Vec<u16> = bytes.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
            Ok(String::from_utf16_lossy(&units))
        };
        let substitute = name(u16_at(8)?, u16_at(10)?)?;
        let print = name(u16_at(12)?, u16_at(14)?)?;
        Ok(Link { tag, substitute, print, relative })
    }

    /// Where it leads: an absolute substitute name (`\??\C:\dir`,
    /// `\??\UNC\server\share`) as the Windows path it names; a relative
    /// one as written. (A relative `\??\...`, which Windows writes for a
    /// target given so, is no path it follows either.)
    pub fn target(&self) -> Target {
        if !self.relative {
            if let Some(rest) = self.substitute.strip_prefix("\\??\\") {
                if let Some(unc) = rest.strip_prefix("UNC\\") {
                    return Target::Absolute(format!("\\\\{unc}"));
                }
                return Target::Absolute(rest.to_string());
            }
        }
        Target::Relative(self.substitute.clone())
    }
}

/// The tag of whole reparse data (its length field the data's, at most
/// MAXIMUM_REPARSE_DATA_BUFFER_SIZE): FSCTL_SET_REPARSE_POINT's input
/// checked. Err(ERROR_INVALID_REPARSE_DATA) otherwise, a header alone
/// too (for the tags with names: a junction's or link's).
pub fn checked(data: &[u8]) -> Result<u32, u32> {
    if data.len() < 8 || data.len() > MAXIMUM {
        return Err(ERROR_INVALID_REPARSE_DATA);
    }
    let tag = u32::from_le_bytes([data[0], data[1], data[2], data[3]]);
    let length = usize::from(u16::from_le_bytes([data[4], data[5]]));
    if length + 8 != data.len() {
        return Err(ERROR_INVALID_REPARSE_DATA);
    }
    let names = match tag {
        IO_REPARSE_TAG_MOUNT_POINT => 16,
        IO_REPARSE_TAG_SYMLINK => 20,
        _ => return Ok(tag),
    };
    if data.len() < names {
        return Err(ERROR_INVALID_REPARSE_DATA);
    }
    let u16_at = |at: usize| usize::from(u16::from_le_bytes([data[at], data[at + 1]]));
    for (offset, length) in [(u16_at(8), u16_at(10)), (u16_at(12), u16_at(14))] {
        if names + offset + length > data.len() || length % 2 != 0 {
            return Err(ERROR_INVALID_REPARSE_DATA);
        }
    }
    Ok(tag)
}

/// What FSCTL_GET_REPARSE_POINT gives of `data` for an output buffer of
/// `size` bytes: the bytes written and whether more did not fit
/// (ERROR_MORE_DATA); Err(ERROR_INSUFFICIENT_BUFFER) below a GUID header.
pub fn got(data: &[u8], size: usize) -> Result<(&[u8], bool), u32> {
    if size >= data.len() {
        return Ok((data, false));
    }
    if size < GUID_HEADER {
        return Err(ERROR_INSUFFICIENT_BUFFER);
    }
    Ok((&data[..size], true))
}

/// FSCTL_DELETE_REPARSE_POINT's input checked against the tag there
/// (`tag`, None: no reparse point): Ok, or the Win32 error.
pub fn deleting(input: &[u8], tag: Option<u32>) -> Result<(), u32> {
    if input.len() < 8 {
        return Err(ERROR_INVALID_REPARSE_DATA);
    }
    let Some(tag) = tag else { return Err(ERROR_NOT_A_REPARSE_POINT) };
    if u32::from_le_bytes([input[0], input[1], input[2], input[3]]) != tag {
        return Err(ERROR_REPARSE_TAG_MISMATCH);
    }
    Ok(())
}

/// The NTSTATUS NtFsControlFile gives for a Win32 error these functions
/// give (RtlNtStatusToDosError's inverse, for them).
pub fn status_of(error: u32) -> u32 {
    match error {
        0 => 0,
        1 => 0xC000_0010,                          // STATUS_INVALID_DEVICE_REQUEST
        5 => 0xC000_0022,                          // STATUS_ACCESS_DENIED
        6 => 0xC000_0008,                          // STATUS_INVALID_HANDLE
        50 => 0xC000_00BB,                         // STATUS_NOT_SUPPORTED
        ERROR_INSUFFICIENT_BUFFER => 0xC000_0023,  // STATUS_BUFFER_TOO_SMALL
        145 => 0xC000_0101,                        // STATUS_DIRECTORY_NOT_EMPTY
        ERROR_MORE_DATA => 0x8000_0005,            // STATUS_BUFFER_OVERFLOW
        267 => 0xC000_0103,                        // STATUS_NOT_A_DIRECTORY
        1314 => 0xC000_0061,                       // STATUS_PRIVILEGE_NOT_HELD
        ERROR_NOT_A_REPARSE_POINT => 0xC000_0275,  // STATUS_NOT_A_REPARSE_POINT
        ERROR_REPARSE_TAG_MISMATCH => 0xC000_0277, // STATUS_IO_REPARSE_TAG_MISMATCH
        ERROR_INVALID_REPARSE_DATA => 0xC000_0278, // STATUS_IO_REPARSE_DATA_INVALID
        _ => 0xC000_000D,                          // STATUS_INVALID_PARAMETER
    }
}

#[cfg(test)]
#[path = "reparse_tests.rs"]
pub(super) mod tests;
