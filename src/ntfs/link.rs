//! Links on NTFS: symbolic links (IO_REPARSE_TAG_SYMLINK) and junctions
//! (IO_REPARSE_TAG_MOUNT_POINT), reparse points whose data names another
//! path. Reading follows them within the volume, as ntfs-3g does: an
//! absolute target (`\??\C:\Users`) is taken on this volume whatever
//! letter Windows gave it (on a Windows disk attached to OTW, `D:\Documents
//! and Settings` shows `D:\Users`), a relative one from the link's folder.
//! Targets on other volumes (`\??\Volume{...}`, network paths) are not
//! followed.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use alloc::{string::String, vec::Vec};

use super::{normalize_path, NtfsError, IO_REPARSE_TAG_MOUNT_POINT, IO_REPARSE_TAG_SYMLINK};
/// Links followed for one path, at most (links to links, and loops).
pub const MAX_HOPS: usize = 16;
const SYMLINK_FLAG_RELATIVE: u32 = 1;

/// Whether a reparse tag is a link this volume follows.
pub fn is_link(tag: u32) -> bool {
    tag == IO_REPARSE_TAG_MOUNT_POINT || tag == IO_REPARSE_TAG_SYMLINK
}

/// Where a link leads.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Target {
    /// From the volume's root.
    Volume(Vec<String>),
    /// From the folder the link is in (`..` kept, for the caller).
    Relative(Vec<String>),
}

fn corrupt(what: &str) -> NtfsError {
    NtfsError::Corrupt(alloc::format!("a link's reparse data: {what}"))
}

/// The target of a link from its reparse point's data (the 8-byte header
/// included): the substitute name, `\??\C:\path` or, for a relative
/// symbolic link, `..\path`.
pub fn target(data: &[u8]) -> Result<Target, NtfsError> {
    let u16_at = |at: usize| data.get(at..at + 2).map(|b| u16::from_le_bytes([b[0], b[1]]) as usize).ok_or_else(|| corrupt("cut short"));
    let tag = data.get(0..4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]])).ok_or_else(|| corrupt("cut short"))?;
    let (offset, length) = (u16_at(8)?, u16_at(10)?);
    let (buffer, relative) = match tag {
        IO_REPARSE_TAG_MOUNT_POINT => (16, false),
        IO_REPARSE_TAG_SYMLINK => {
            let flags = data.get(16..20).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]])).ok_or_else(|| corrupt("cut short"))?;
            (20, flags & SYMLINK_FLAG_RELATIVE != 0)
        }
        _ => return Err(NtfsError::Unsupported(alloc::format!("reparse tag {tag:#x}"))),
    };
    let bytes = data.get(buffer + offset..buffer + offset + length).ok_or_else(|| corrupt("a name beyond the data"))?;
    let units: Vec<u16> = bytes.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
    let name = String::from_utf16(&units).map_err(|_| corrupt("a name that is not UTF-16"))?;
    if relative {
        // Kept as written (`..` resolved against the link's folder).
        return Ok(Target::Relative(name.split(['\\', '/']).filter(|p| !p.is_empty() && *p != ".").map(String::from).collect()));
    }
    // `\??\X:\rest` (or `\\?\X:\rest`, or `X:\rest`): the rest, on this volume.
    let local = name.strip_prefix("\\??\\").or_else(|| name.strip_prefix("\\\\?\\")).unwrap_or(&name);
    let bytes = local.as_bytes();
    if bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' && (bytes.len() == 2 || bytes[2] == b'\\') {
        return Ok(Target::Volume(normalize_path(&local[2..])));
    }
    Err(NtfsError::Unsupported(alloc::format!("a link to {name}, not on a lettered volume")))
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::*;

    /// A reparse point's data as Windows writes it: substitute name, then
    /// print name.
    fn reparse(tag: u32, substitute: &str, print: &str, relative: bool) -> Vec<u8> {
        let sub: Vec<u8> = substitute.encode_utf16().flat_map(u16::to_le_bytes).collect();
        let printed: Vec<u8> = print.encode_utf16().flat_map(u16::to_le_bytes).collect();
        let mut body = Vec::new();
        for value in [0u16, sub.len() as u16, sub.len() as u16 + 2, printed.len() as u16] {
            body.extend(value.to_le_bytes());
        }
        if tag == IO_REPARSE_TAG_SYMLINK {
            body.extend(u32::from(relative).to_le_bytes());
        }
        body.extend(&sub);
        body.extend([0, 0]);
        body.extend(&printed);
        body.extend([0, 0]);
        let mut data = tag.to_le_bytes().to_vec();
        data.extend((body.len() as u16).to_le_bytes());
        data.extend([0, 0]);
        data.extend(body);
        data
    }

    #[test]
    fn junctions_and_symbolic_links_name_their_targets() {
        // As on Windows 11: C:\Documents and Settings, C:\Users\All Users.
        let junction = reparse(IO_REPARSE_TAG_MOUNT_POINT, "\\??\\C:\\Users", "C:\\Users", false);
        assert_eq!(target(&junction).unwrap(), Target::Volume(vec!["Users".into()]));
        let link = reparse(IO_REPARSE_TAG_SYMLINK, "\\??\\C:\\ProgramData", "C:\\ProgramData", false);
        assert_eq!(target(&link).unwrap(), Target::Volume(vec!["ProgramData".into()]));
        let relative = reparse(IO_REPARSE_TAG_SYMLINK, "..\\Other\\file.txt", "..\\Other\\file.txt", true);
        assert_eq!(target(&relative).unwrap(), Target::Relative(vec!["..".into(), "Other".into(), "file.txt".into()]));
        let root = reparse(IO_REPARSE_TAG_MOUNT_POINT, "\\??\\D:\\", "D:\\", false);
        assert_eq!(target(&root).unwrap(), Target::Volume(Vec::new()));
    }

    #[test]
    fn links_off_the_volume_are_not_followed() {
        let volume = reparse(IO_REPARSE_TAG_MOUNT_POINT, "\\??\\Volume{12345678-1234-1234-1234-123456789abc}\\", "", false);
        assert!(matches!(target(&volume), Err(NtfsError::Unsupported(_))));
        let network = reparse(IO_REPARSE_TAG_SYMLINK, "\\??\\UNC\\server\\share", "\\\\server\\share", false);
        assert!(matches!(target(&network), Err(NtfsError::Unsupported(_))));
        let mut cut = reparse(IO_REPARSE_TAG_SYMLINK, "\\??\\C:\\x", "C:\\x", false);
        cut.truncate(24);
        assert!(matches!(target(&cut), Err(NtfsError::Corrupt(_))));
        assert!(matches!(target(&0x8000_0017u32.to_le_bytes()), Err(_)));
        assert!(is_link(IO_REPARSE_TAG_SYMLINK) && is_link(IO_REPARSE_TAG_MOUNT_POINT) && !is_link(0x8000_0017));
    }
}
