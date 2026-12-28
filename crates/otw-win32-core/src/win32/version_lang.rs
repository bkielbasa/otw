//! Which version block GetFileVersionInfo gives of a file that has one
//! in several languages, or in its `.mui` satellites (#2483).
//!
//! As measured on Windows Server 2025 and 2022, 32- and 64-bit
//! (`scripts/windows-oracle/resuse2483.c`,
//! `testdata/resuse2483-windows.txt`):
//!
//! - The block is found as FindResource finds a resource: the neutral
//!   language's if there is one, else the first of the thread's preferred
//!   UI languages, the user's, the thread's locale, and then the first in
//!   the file.
//! - GetFileVersionInfoEx's flags: FILE_VER_GET_LOCALISED (1) is that
//!   block; without it (0, FILE_VER_GET_NEUTRAL 2) the block is found
//!   without the thread's locale. With both, as GetFileVersionInfo: the
//!   localised block with the other's fixed file information (the two
//!   differ only where the thread's locale decides).
//! - A file whose own resources have a version gives it, whatever its
//!   satellites have. A main file of satellites with no version of its
//!   own gives the version of the satellite of the first of the thread's
//!   languages that has one, with FILE_VER_GET_LOCALISED; without it,
//!   ERROR_RESOURCE_TYPE_NOT_FOUND.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::kernel::pe::PeImage;
use crate::kernel::resources;
use crate::win32::security::FileOp;
use crate::win32::{crt, resfind, ApiContext};

pub const FILE_VER_GET_LOCALISED: u32 = 1;
pub const FILE_VER_GET_NEUTRAL: u32 = 2;
/// GetFileVersionInfo: both.
pub const PLAIN: u32 = FILE_VER_GET_LOCALISED | FILE_VER_GET_NEUTRAL;

const RT_VERSION: u32 = 16;

/// Which of the blocks `list` (each language's) is found for `thread`,
/// with its locale or without.
fn pick<'a>(ctx: &ApiContext, thread: u32, list: &[(u16, &'a [u8])], locale: bool) -> Option<&'a [u8]> {
    let ids: Vec<u16> = list.iter().map(|&(lang, _)| lang).collect();
    resfind::choose(&ids, 0, &resfind::preferred_of(ctx, thread, locale)).map(|at| list[at].1)
}

/// Where a block's VS_FIXEDFILEINFO is: at its signature.
fn fixed_at(block: &[u8]) -> Option<usize> {
    let at = block.windows(4).step_by(4).position(|w| w == 0xFEEF_04BDu32.to_le_bytes())? * 4;
    (at + 52 <= block.len()).then_some(at)
}

/// Whether `image` is the main file of satellites: its "MUI" resource
/// says so (`resfind::is_main`).
fn is_main(image: &PeImage) -> bool {
    let word = |data: &[u8], at: usize| data.get(at..at + 4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]));
    resources::find_named(image, "MUI", Some(1)).is_some_and(|data| word(data, 0) == Some(0xFECD_FECD) && word(data, 16) == Some(0x21))
}

/// The version block of the file `bytes` at `path` for `thread` and the
/// flags of GetFileVersionInfoEx, or the error; None for a file this
/// does not choose in (no PE file, or one with no version and no
/// satellites: the caller's own search and error).
pub fn block(ctx: &ApiContext, thread: u32, path: &[u8], bytes: &std::sync::Arc<Vec<u8>>, flags: u32) -> Option<Result<Vec<u8>, u32>> {
    let image = PeImage::parse(bytes.clone()).ok()?;
    let localised = flags & FILE_VER_GET_LOCALISED != 0;
    let own = resources::languages(&image, RT_VERSION, 1);
    if !own.is_empty() {
        let neutral = pick(ctx, thread, &own, false)?;
        if !localised {
            return Some(Ok(neutral.to_vec()));
        }
        let mut block = pick(ctx, thread, &own, true)?.to_vec();
        if flags & FILE_VER_GET_NEUTRAL != 0 {
            if let (Some(to), Some(from)) = (fixed_at(&block), fixed_at(neutral)) {
                block[to..to + 52].copy_from_slice(&neutral[from..from + 52]);
            }
        }
        return Some(Ok(block));
    }
    if !is_main(&image) {
        return None;
    }
    if localised {
        let path = String::from_utf8_lossy(path);
        for lang in crate::win32::nt6::mui::resource_languages(ctx, thread) {
            let Some(file) = resfind::satellite_file(&path, lang) else { break };
            let Some(bytes) = crt::resolve(ctx, file.as_bytes(), FileOp::Read).ok().filter(|host| host.is_file()).and_then(|host| std::fs::read(host).ok()) else { continue };
            let Ok(satellite) = PeImage::parse(bytes) else { continue };
            let list = resources::languages(&satellite, RT_VERSION, 1);
            return Some(pick(ctx, thread, &list, true).map(<[u8]>::to_vec).ok_or(resfind::ERROR_RESOURCE_TYPE_NOT_FOUND));
        }
    }
    Some(Err(resfind::ERROR_RESOURCE_TYPE_NOT_FOUND))
}
