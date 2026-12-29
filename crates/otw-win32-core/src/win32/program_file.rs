//! A program's file, and a DLL's it starts with, opened to be run (#2853).
//!
//! CreateProcess read the whole file to look at its headers, and the new
//! process read it again and kept it: 240 MiB each time for an Electron
//! program. A big native one is read in parts now
//! ([`crate::kernel::image_file`]), as a DLL LoadLibrary loads is
//! (`module::read_dll`, #1952); a .NET one, a small one and one that runs
//! above 4 GiB are read whole.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::path::Path;

use crate::kernel::image_file;
use crate::kernel::pe::{self, PeError, PeImage, ReadAt};
use crate::win32::module::{FileInParts, CACHE_FROM};

/// Why a program's file gives no image.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Unread {
    /// There is no memory for it.
    NoMemory,
    /// It is not there, or cannot be read.
    File(String),
    /// It is no program that can run.
    Image(PeError),
}

impl From<std::io::Error> for Unread {
    fn from(error: std::io::Error) -> Self {
        match error.kind() {
            std::io::ErrorKind::OutOfMemory => Self::NoMemory,
            _ => Self::File(error.to_string()),
        }
    }
}

impl std::fmt::Display for Unread {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NoMemory => f.write_str("no room for its file"),
            Self::File(error) => f.write_str(error),
            Self::Image(error) => write!(f, "{error}"),
        }
    }
}

/// As much of a file's start as its headers may take.
const HEAD: usize = 0x1_0000;

/// The first bytes of the file at `host`, its headers among them.
pub fn head(host: &Path) -> Result<Vec<u8>, Unread> {
    let len = std::fs::metadata(host)?.len();
    let file = FileInParts::open(host, len).ok_or_else(|| Unread::File("it cannot be opened".into()))?;
    let mut head = vec![0u8; HEAD.min(usize::try_from(len).unwrap_or(HEAD))];
    let read = file.read_at(0, &mut head);
    head.truncate(read);
    Ok(head)
}

/// The image of the DLL at `host`.
pub fn image(host: &Path) -> Result<PeImage, Unread> {
    match in_parts(host) {
        Some(image) => Ok(image),
        None => PeImage::parse(std::fs::read(host)?).map_err(Unread::Image),
    }
}

/// The image of the program at `host`, as it runs: a .NET program for any
/// CPU as a 64-bit one, as on Windows.
pub fn program(host: &Path) -> Result<PeImage, Unread> {
    match in_parts(host) {
        Some(image) => Ok(image),
        None => from_bytes(std::fs::read(host)?),
    }
}

/// [`program`], of a file's bytes.
pub fn from_bytes(bytes: Vec<u8>) -> Result<PeImage, Unread> {
    let made = crate::kernel::clrimage::x64_program(&bytes).map_err(|_| Unread::NoMemory)?;
    PeImage::parse(made.unwrap_or(bytes)).map_err(Unread::Image)
}

/// The image of the file at `host` read in parts. None for one to be read
/// whole, and for one that cannot be (read whole, it says why).
fn in_parts(host: &Path) -> Option<PeImage> {
    let metadata = std::fs::metadata(host).ok()?;
    if metadata.len() < CACHE_FROM {
        return None;
    }
    let file = FileInParts::open(host, metadata.len())?;
    let mut head = vec![0u8; 0x1000];
    let read = file.read_at(0, &mut head);
    head.truncate(read);
    // (A .NET program's image may be made anew, and the runtime reads it.)
    if pe::data_directory(&head, pe::CLR_DIRECTORY) != Some((0, 0)) {
        return None;
    }
    // The file as it is now: its processes share their images by this. A
    // file put in its place under the same name differs in its headers (the
    // linker's time stamp, the checksum) even where a drive's coarse time
    // does not.
    let hash = head.iter().fold(0xCBF2_9CE4_8422_2325u64, |hash, &byte| (hash ^ u64::from(byte)).wrapping_mul(0x100_0000_01B3));
    let identity = format!("{host:?} {} {:?} {hash:x}", metadata.len(), metadata.modified().ok());
    let image = image_file::parse(std::sync::Arc::new(file), &identity).ok()?;
    image.high_base().is_none().then_some(image)
}

#[cfg(all(test, feature = "std"))]
#[path = "program_file_tests.rs"]
mod tests;
