//! What a path is on the network (#2646): WNetGetUniversalName, a mapped
//! drive's path as `\\server\share\...`, and WNetGetResourceInformation,
//! which part of a UNC name is the share and which the path below it.
//! LibreOffice asks both of the document it is started with, and reads
//! through what a success should have filled in. The answers are Windows'
//! (measured, `scripts/windows-oracle/lo2712.c`, run 52464487874,
//! `testdata/lo2712-windows.txt`):
//!
//! - WNetGetUniversalName: ERROR_NOT_CONNECTED (2250) for a path of a
//!   drive that is not mapped, a local one or none at all, whatever the
//!   buffer; ERROR_BAD_DEVICE (1200) for a name without a drive, a UNC
//!   path too; ERROR_INVALID_LEVEL (124); ERROR_INVALID_ADDRESS (487) for
//!   no name. Of a mapped drive: the structure and its strings after it,
//!   whether the file is there or not; ERROR_INVALID_PARAMETER (87) for
//!   no buffer, for `Z:name` and for `Z:/name`.
//! - WNetGetResourceInformation: ERROR_BAD_NET_NAME (67) for a drive's
//!   path and any other name that is no server's or share's,
//!   ERROR_INVALID_ADDRESS for no buffer or size, ERROR_BAD_PROVIDER
//!   (1204) for a provider there is none of. The scope and type it fills
//!   in are 0; the rest of the name is the "system" part, NULL for none.
//! - Both: ERROR_MORE_DATA (234) and the size needed for a buffer too
//!   small. The A forms tell the size the W form needs, and succeed in
//!   any buffer their own strings fit in.
//!
//! OTW does not know a share's comment: it is empty.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::wnet_enum::PROVIDER;
use crate::win32::netfs::{errors, Caller};
use crate::win32::nt6::{read_text_at, text_units, write_text_at};
use crate::win32::{ApiContext, GuestMemory, GuestMemoryAt};

const INVALID_LEVEL: u32 = 124;
const INVALID_ADDRESS: u32 = 487;
const BAD_PROVIDER: u32 = 1204;

/// RESOURCEDISPLAYTYPE_SERVER and _SHARE, and the usage each has
/// (container; connectable, no container inside it).
const SERVER: (u32, u32) = (2, 2);
const SHARE: (u32, u32) = (3, 5);

/// Bytes of `texts` with their NULs.
fn bytes(texts: &[&str], wide: bool) -> u32 {
    texts.iter().map(|text| (text_units(text, wide) + 1) * if wide { 2 } else { 1 }).sum()
}

/// Whether a structure of `fixed` bytes with `texts` after it fits the
/// buffer of `room` bytes; if not, the size to ask for.
fn fits(room: u32, fixed: u32, texts: &[&str], wide: bool) -> Result<(), u32> {
    if room >= fixed + bytes(texts, wide) {
        Ok(())
    } else {
        Err(fixed + bytes(texts, true))
    }
}

/// Write `texts` one after another from `at` on: where each is.
fn put(memory: &mut dyn GuestMemory, mut at: u64, texts: &[&str], wide: bool) -> Vec<u64> {
    texts
        .iter()
        .map(|text| {
            let here = at;
            write_text_at(memory, here, text, wide);
            at += u64::from(bytes(&[text], wide));
            here
        })
        .collect()
}

/// WNetGetUniversalName(path, level, buffer, &size): its error, 0 for
/// none.
pub fn universal_name(memory: &mut dyn GuestMemory, a: [u64; 4], wide: bool) -> u32 {
    let [path, level, buffer, size] = a;
    if path == 0 || (size == 0 && !wide) {
        return INVALID_ADDRESS;
    }
    // UNIVERSAL_NAME_INFO, REMOTE_NAME_INFO.
    if !(1..=2).contains(&(level as u32)) {
        return INVALID_LEVEL;
    }
    let path = read_text_at(memory, path, wide);
    let mut chars = path.chars();
    let (Some(letter), Some(':')) = (chars.next().filter(char::is_ascii_alphabetic), chars.next()) else {
        return errors::BAD_DEVICE;
    };
    let share = match super::wnet::connection(&format!("{letter}:")) {
        Ok(share) => share,
        Err(error) => return error,
    };
    let rest = chars.as_str();
    if buffer == 0 || size == 0 || !(rest.is_empty() || rest.starts_with('\\')) {
        return errors::INVALID_PARAMETER;
    }
    let whole = format!("{share}{rest}");
    let texts: &[&str] = if level as u32 == 1 { &[&whole] } else { &[&whole, &share, rest] };
    // (Room for the three pointers of a REMOTE_NAME_INFO, or for one.)
    let fixed = texts.len() as u32 * memory.ptr_size();
    if let Err(need) = fits(memory.read_u32_at(size).unwrap_or(0), fixed, texts, wide) {
        let _ = memory.write_u32_at(size, need);
        return errors::MORE_DATA;
    }
    let ptr = u64::from(memory.ptr_size());
    for (i, at) in put(memory, buffer + u64::from(fixed), texts, wide).into_iter().enumerate() {
        let _ = memory.write_ptr_at(buffer + i as u64 * ptr, at);
    }
    0
}

/// What a UNC name names: the server or share it starts with, its display
/// type and usage, its comment, and what follows a share.
struct Named {
    remote: String,
    kind: (u32, u32),
    comment: String,
    rest: String,
}

fn network_name(ctx: &ApiContext, name: &str) -> Result<Named, u32> {
    let redirector = crate::win32::netfs::redirector().ok_or(errors::BAD_NET_NAME)?;
    let name = name.replace('/', "\\");
    let below = name.strip_prefix(r"\\").ok_or(errors::BAD_NET_NAME)?;
    let (server, share) = below.split_once('\\').unwrap_or((below, ""));
    if server.is_empty() || server == "?" || server == "." {
        return Err(errors::BAD_NET_NAME);
    }
    if share.is_empty() {
        // `\\server` alone: this computer, or one there is a connection to.
        let of = |share: &str| share.trim_start_matches('\\').split('\\').next().is_some_and(|s| s.eq_ignore_ascii_case(server));
        if !server.eq_ignore_ascii_case("localhost") && !redirector.connections().iter().any(|(_, share)| of(share)) {
            return Err(errors::BAD_NET_NAME);
        }
        return Ok(Named { remote: format!(r"\\{server}"), kind: SERVER, comment: String::new(), rest: String::new() });
    }
    // The share is the name up to its fourth backslash.
    let end = name.match_indices('\\').nth(3).map_or(name.len(), |(at, _)| at);
    let (share, rest) = name.split_at(end);
    let rest = if rest == "\\" { "" } else { rest };
    let caller = Caller::of(ctx);
    let asked = share.to_string();
    crate::win32::slow::io(ctx, move || redirector.info(&caller, &asked)).map_err(|_| errors::BAD_NET_NAME)?;
    Ok(Named { remote: share.to_string(), kind: SHARE, comment: String::new(), rest: rest.to_string() })
}

/// Fill in the buffer: the NETRESOURCE and its strings, in the order
/// Windows has them after it, and the "system" part's pointer.
fn tell(memory: &mut dyn GuestMemory, buffer: u64, size: u64, system: u64, named: &Named, wide: bool) -> u32 {
    // Each string, and the pointer field of the NETRESOURCE it is for
    // (None: the "system" part's).
    let (remote, comment, provider) = ((&*named.remote, Some(1)), (&*named.comment, Some(2)), (PROVIDER, Some(3)));
    let rest = (&*named.rest, None);
    let mut parts = if wide { vec![rest, provider, remote, comment] } else { vec![remote, comment, provider, rest] };
    parts.retain(|(text, field)| field.is_some() || !text.is_empty());
    let texts: Vec<&str> = parts.iter().map(|(text, _)| *text).collect();
    let ptr = u64::from(memory.ptr_size());
    let fixed = 16 + 4 * memory.ptr_size();
    if let Err(need) = fits(memory.read_u32_at(size).unwrap_or(0), fixed, &texts, wide) {
        let _ = memory.write_u32_at(size, need);
        return errors::MORE_DATA;
    }
    // (No scope, no type, and no local name.)
    for (i, value) in [0, 0, named.kind.0, named.kind.1].into_iter().enumerate() {
        let _ = memory.write_u32_at(buffer + 4 * i as u64, value);
    }
    let _ = memory.write_ptr_at(buffer + 16, 0);
    for (at, (_, field)) in put(memory, buffer + u64::from(fixed), &texts, wide).into_iter().zip(&parts) {
        let _ = memory.write_ptr_at(field.map_or(system, |field| buffer + 16 + field * ptr), at);
    }
    0
}

/// WNetGetResourceInformation(resource, buffer, &size, &system): its
/// error, 0 for none.
pub fn resource_information(ctx: &ApiContext, memory: &mut dyn GuestMemory, a: [u64; 4], wide: bool) -> u32 {
    let [resource, buffer, size, system] = a;
    if resource == 0 || buffer == 0 || size == 0 || system == 0 {
        return INVALID_ADDRESS;
    }
    let ptr = u64::from(memory.ptr_size());
    let remote = memory.read_ptr_at(resource + 16 + ptr).unwrap_or(0);
    let provider = memory.read_ptr_at(resource + 16 + 3 * ptr).unwrap_or(0);
    if remote == 0 {
        return errors::BAD_NET_NAME;
    }
    let _ = memory.write_ptr_at(system, 0);
    if provider != 0 {
        let provider = read_text_at(memory, provider, wide);
        if !provider.is_empty() && !provider.eq_ignore_ascii_case(PROVIDER) {
            return BAD_PROVIDER;
        }
    }
    let name = read_text_at(memory, remote, wide);
    match network_name(ctx, &name) {
        Ok(named) => tell(memory, buffer, size, system, &named, wide),
        Err(error) => error,
    }
}

#[cfg(test)]
#[path = "wnet_names_tests.rs"]
mod tests;
