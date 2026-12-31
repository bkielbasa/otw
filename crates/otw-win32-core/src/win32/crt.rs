//! Host file layer shared with KERNEL32's file APIs and the C runtimes.
//!
//! Guest paths on drive C: map to a host directory (`OTW_DRIVE_C`, default
//! `~/.otw/C`). Components are matched case-insensitively, like FAT.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

// (Bare metal reads files through `File::read_from`, `files.rs`.)
#[cfg(feature = "std")]
use std::io::{Read, Write};
use std::{
    io::{Seek, SeekFrom},
    path::PathBuf,
};

use crate::win32::security::{access, Decision, FileOp, Token};
use crate::win32::{read_cstr, ApiContext, GuestMemory};

mod dos_devices;
mod dos_defined;
mod drives;
mod labels;
mod shown;
mod paths;
mod files;
pub mod text;
#[cfg(test)]
mod text_tests;
#[cfg(feature = "std")]
pub(crate) mod positioned;
mod fonts_folder;
#[cfg(test)]
mod fonts_folder_tests;
mod windows_folder;
#[cfg(test)]
mod windows_folder_tests;
#[cfg(test)]
mod sysnative_tests;
#[cfg(test)]
mod program_drive_tests;
pub use self::fonts_folder::add_shown_fonts;
use self::fonts_folder::make_fonts_folder;

pub use self::dos_defined::{define_device, defined_folder_is_there, defined_path, undefine_device};
pub use self::labels::set_drive_label;
pub use self::{dos_devices::*, drives::*, shown::*, paths::*, files::*, windows_folder::*};

#[cfg(test)]
mod tests;
#[cfg(test)]
mod access_tests;
#[cfg(test)]
mod writers_guard_tests;
#[cfg(test)]
mod own_output_tests;
#[cfg(test)]
mod program_files_tests;

/// Paths are Unicode end to end (#706): a W function's whole, an A
/// function's through the code page, OTW's own calls' in UTF-8; for
/// 32- and 64-bit programs, as their imports call the functions.
#[cfg(test)]
mod unicode_paths;

#[cfg(test)]
mod dos_devices_tests;
