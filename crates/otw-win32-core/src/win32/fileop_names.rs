//! What SHFileOperation makes of its two lists before it touches a file:
//! wildcards in a source's file name, and a destination folder that is not
//! there (#3004). electron-builder's NSIS installers put their program in
//! place with `7z-out\*` (NSIS's CopyFiles). Windows' answers:
//! `scripts/windows-oracle/shfilewild3004.c`.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::{crt, security::FileOp, ApiContext};

/// What SHFileOperation answers for a folder that is not there, or a
/// wildcard anywhere but in the file name.
const DE_INVALIDFILES: u32 = 0x7C;
/// And for a rename of several files.
const DE_MANYSRC1DEST: u32 = 0x72;
const DE_ACCESSDENIEDSRC: u32 = 0x78;

const FO_COPY: u32 = 2;
const FO_MOVE: u32 = 1;
const FO_RENAME: u32 = 4;

fn is_wild(text: &[u8]) -> bool {
    text.iter().any(|&b| b == b'*' || b == b'?')
}

/// The paths to work on, each with the place in the list of the name it
/// came from. A name with a wildcard stands for all it matches at this
/// moment, folders too unless `files_only` (FOF_FILESONLY); for none is no
/// fault. `*.` matches as `*` does.
pub fn sources(ctx: &ApiContext, function: u32, from: &[Vec<u8>], files_only: bool) -> Result<Vec<(usize, Vec<u8>)>, u32> {
    let mut all = Vec::new();
    for (index, source) in from.iter().enumerate() {
        // (`\\?\` is no wildcard.)
        let start = if source.starts_with(b"\\\\?\\") { 4 } else { 0 };
        if !is_wild(&source[start..]) {
            all.push((index, source.clone()));
            continue;
        }
        if function == FO_RENAME {
            return Err(DE_MANYSRC1DEST);
        }
        let cut = source.iter().rposition(|&b| b == b'\\' || b == b'/').map_or(0, |at| at + 1);
        let (folder, pattern) = source.split_at(cut);
        if is_wild(folder.get(start..).unwrap_or_default()) {
            return Err(DE_INVALIDFILES);
        }
        let asked: &[u8] = if folder.is_empty() { b"." } else { folder };
        let host = crt::resolve(ctx, asked, FileOp::List).map_err(|code| if code == 5 { DE_ACCESSDENIEDSRC } else { DE_INVALIDFILES })?;
        let entries = std::fs::read_dir(&host).map_err(|_| DE_INVALIDFILES)?;
        let dots = pattern.iter().rev().take_while(|&&b| b == b'.').count();
        let pattern = &pattern[..pattern.len() - dots];
        let mut names: Vec<Vec<u8>> = entries
            .flatten()
            .filter(|entry| !(files_only && entry.path().is_dir()))
            .map(|entry| entry.file_name().to_string_lossy().as_bytes().to_vec())
            .filter(|name| super::kernel32::wildcard_match(pattern, name))
            .collect();
        names.sort();
        all.extend(names.into_iter().map(|name| (index, [folder, &name].concat())));
    }
    Ok(all)
}

/// Make the destination folder of a copy or a move of what may be several
/// files (a wildcard, or a list to one destination), and those above it:
/// Windows makes it even when the wildcard matches nothing.
pub fn make_destination(ctx: &ApiContext, function: u32, from: &[Vec<u8>], to: &[Vec<u8>]) -> Result<(), u32> {
    let several = from.iter().any(|source| is_wild(source.strip_prefix(b"\\\\?\\").unwrap_or(source))) || (from.len() > 1 && to.len() == 1);
    if !matches!(function, FO_COPY | FO_MOVE) || !several {
        return Ok(());
    }
    to.iter().try_for_each(|folder| make_folder(ctx, folder))
}

fn make_folder(ctx: &ApiContext, folder: &[u8]) -> Result<(), u32> {
    if crt::host_path_in(ctx, folder).is_some_and(|host| host.exists()) {
        return Ok(());
    }
    if let Some(cut) = folder.iter().rposition(|&b| b == b'\\' || b == b'/').filter(|&at| at > 0 && folder[at - 1] != b':') {
        make_folder(ctx, &folder[..cut])?;
        if cut + 1 == folder.len() {
            return Ok(());
        }
    }
    let host = crt::resolve(ctx, folder, FileOp::CreateFolder).map_err(|code| if code == 5 { DE_ACCESSDENIEDSRC } else { DE_INVALIDFILES })?;
    std::fs::create_dir(&host).map_err(|_| DE_INVALIDFILES)?;
    crt::note_made(&super::security::handles::effective(ctx), &host);
    Ok(())
}
