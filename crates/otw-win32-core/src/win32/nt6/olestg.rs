//! OLE's data in a storage and a stream (#1624): ReadClassStg,
//! WriteClassStg, ReadClassStm, WriteClassStm, ReadFmtUserTypeStg,
//! WriteFmtUserTypeStg, GetConvertStg, SetConvertStg and OleDoAutoConvert,
//! through the storage's and the stream's own methods (the program's or
//! OTW's), as measured on Windows (`scripts/windows-oracle/ole1624.c`, its
//! `readclassstg`, `writefmt`, `stg after-...`, `setconvert` and
//! `autoconvert` lines):
//!
//! - the class: the storage's (IStorage::Stat, SetClass); a stream's 16
//!   bytes where it is (STG_E_READFAULT when fewer are left);
//! - `\1CompObj`: `01 00 FE FF 03 0A 00 00 FF FF FF FF`, the storage's
//!   class, the user type (a DWORD length with its NUL, the ANSI text: best
//!   fit; 0 for none), the clipboard format (0; `FF FF FF FF` and its
//!   number; or a registered one's name as the user type is), the class's
//!   ProgID (`CLSID\{...}\ProgID`, else the one written before, else none)
//!   and `F4 39 B2 71` and 12 zero bytes; no user type given keeps the one
//!   written before;
//! - `\1Ole`: `01 00 00 02`, flags (4: convert), three zero DWORDs; made by
//!   SetConvertStg, its bit kept or cleared; GetConvertStg S_OK with it,
//!   S_FALSE without it, STG_E_FILENOTFOUND with no stream;
//! - OleDoAutoConvert: the class's AutoConvertTo (`olereg`) made the
//!   storage's class, the convert bit set and the CompObj's user type the
//!   new class's name; without one REGDB_E_KEYMISSING (a class that is
//!   not registered REGDB_E_CLASSNOTREG) and the class as it was.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::typeinfo::{call_method, read_ptr, write_ptr};
use crate::win32::{ApiContext, GuestMemory};

const S_OK: u64 = 0;
const S_FALSE: u64 = 1;
const E_INVALIDARG: u64 = 0x8007_0057;
const E_OUTOFMEMORY: u64 = 0x8007_000E;
const E_NOTIMPL: u64 = 0x8000_4001;
pub(super) const STG_E_FILENOTFOUND: u64 = 0x8003_0002;
pub(super) const STG_E_READFAULT: u64 = 0x8003_001E;
/// STGM_READ | STGM_SHARE_EXCLUSIVE.
const READ: u64 = 0x10;
/// STGM_CREATE | STGM_READWRITE | STGM_SHARE_EXCLUSIVE.
const CREATE: u64 = 0x1012;
/// STATFLAG_NONAME.
const NONAME: u64 = 1;
const COMPOBJ: &str = "\u{1}CompObj";
const OLE: &str = "\u{1}Ole";
/// `\1Ole`'s flag of a storage to convert.
const CONVERT: u32 = 4;

pub fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "GetConvertStg" => 1,
        "ReadClassStg" | "WriteClassStg" | "ReadClassStm" | "WriteClassStm" | "SetConvertStg" | "OleDoAutoConvert" => 2,
        "ReadFmtUserTypeStg" | "WriteFmtUserTypeStg" => 3,
        _ => return None,
    })
}

pub fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &[u64]) -> Option<u64> {
    Some(match name {
        "ReadClassStg" => {
            if a[0] == 0 || a[1] == 0 {
                return Some(E_INVALIDARG);
            }
            match class_of(ctx, memory, a[0]) {
                Ok(clsid) => {
                    let _ = memory.write_bytes_at(a[1], &clsid);
                    S_OK
                }
                Err(hr) => hr,
            }
        }
        "WriteClassStg" => {
            if a[0] == 0 || a[1] == 0 {
                return Some(E_INVALIDARG);
            }
            let clsid = super::moniker::guid_at(memory, a[1]);
            set_class(ctx, memory, a[0], &clsid)
        }
        "ReadClassStm" => {
            if a[0] == 0 || a[1] == 0 {
                return Some(E_INVALIDARG);
            }
            match read(ctx, memory, a[0], 16) {
                Ok(bytes) if bytes.len() == 16 => {
                    let _ = memory.write_bytes_at(a[1], &bytes);
                    S_OK
                }
                Ok(_) => STG_E_READFAULT,
                Err(hr) => hr,
            }
        }
        "WriteClassStm" => {
            if a[0] == 0 || a[1] == 0 {
                return Some(E_INVALIDARG);
            }
            let clsid = super::moniker::guid_at(memory, a[1]);
            write(ctx, memory, a[0], &clsid)
        }
        // (storage, clipboard format, user type)
        "WriteFmtUserTypeStg" => {
            if a[0] == 0 {
                return Some(E_INVALIDARG);
            }
            let user = (a[2] != 0).then(|| super::guidstr::read_wide(memory, a[2]));
            write_fmt_user_type(ctx, memory, a[0], a[1] as u16, user)
        }
        // (storage, &clipboard format, &user type)
        "ReadFmtUserTypeStg" => {
            if a[0] == 0 {
                return Some(E_INVALIDARG);
            }
            let (hr, cf, user) = match comp_obj(ctx, memory, a[0]) {
                Ok(Some(found)) => (S_OK, format_number(ctx, &found.format), found.user),
                Ok(None) => (STG_E_FILENOTFOUND, 0, None),
                Err(hr) => (hr, 0, None),
            };
            if a[1] != 0 {
                let _ = memory.write_bytes_at(a[1], &cf.to_le_bytes());
            }
            if a[2] != 0 {
                let text = user.filter(|u| !u.is_empty()).map_or(0, |u| super::moniker::task_string(ctx, memory, &crate::win32::unicode::cp_to_wide(1252, &u)));
                write_ptr(memory, a[2], text);
            }
            hr
        }
        "GetConvertStg" => {
            if a[0] == 0 {
                return Some(E_INVALIDARG);
            }
            match stream_bytes(ctx, memory, a[0], OLE) {
                Ok(Some(bytes)) => {
                    let flags = bytes.get(4..8).map_or(0, |b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]));
                    if flags & CONVERT != 0 {
                        S_OK
                    } else {
                        S_FALSE
                    }
                }
                Ok(None) => STG_E_FILENOTFOUND,
                Err(hr) => hr,
            }
        }
        "SetConvertStg" => {
            if a[0] == 0 {
                return Some(E_INVALIDARG);
            }
            set_convert(ctx, memory, a[0], a[1] as u32 != 0)
        }
        "OleDoAutoConvert" => {
            if a[0] == 0 {
                return Some(E_INVALIDARG);
            }
            let (hr, new) = auto_convert(ctx, memory, a[0]);
            if a[1] != 0 {
                let _ = memory.write_bytes_at(a[1], &new);
            }
            hr
        }
        _ => return None,
    })
}

/// Method `slot` of an object: its HRESULT. One of OTW's own storages or
/// streams (the `com` leaf's) is served by the leaf directly, the
/// program's through its vtable.
fn method(ctx: &ApiContext, memory: &mut dyn GuestMemory, object: u64, slot: u32, args: &[u64]) -> u64 {
    if let Some(hr) = crate::win32::dlls::registry::own_method(ctx, memory, object, slot, args) {
        return hr & 0xFFFF_FFFF;
    }
    call_method(memory, object, slot, args).map_or(E_NOTIMPL, |hr| hr & 0xFFFF_FFFF)
}

/// Guest scratch of `size` bytes, zeroed (freed by the caller), or 0.
fn scratch(ctx: &ApiContext, memory: &mut dyn GuestMemory, size: u32) -> u64 {
    let Some(at) = ctx.shared.borrow_mut().heap.alloc(size) else { return 0 };
    let _ = memory.write_bytes(at, &vec![0; size as usize]);
    u64::from(at)
}

fn free(ctx: &ApiContext, at: u64) {
    super::moniker::free(ctx, at);
}

/// A storage's class (IStorage::Stat's).
pub fn class_of(ctx: &ApiContext, memory: &mut dyn GuestMemory, storage: u64) -> Result<[u8; 16], u64> {
    let stat = scratch(ctx, memory, 96);
    if stat == 0 {
        return Err(E_OUTOFMEMORY);
    }
    let hr = method(ctx, memory, storage, 17, &[stat, NONAME]);
    // STATSTG's clsid: after the name, type, size, three times, mode and locks.
    let offset = if memory.ptr_size() == 8 { 56 } else { 48 };
    let clsid = super::moniker::guid_at(memory, stat + offset);
    free(ctx, stat);
    if hr == S_OK {
        Ok(clsid)
    } else {
        Err(hr)
    }
}

pub fn set_class(ctx: &ApiContext, memory: &mut dyn GuestMemory, storage: u64, clsid: &[u8; 16]) -> u64 {
    let at = super::moniker::guest_bytes(ctx, memory, clsid);
    let hr = method(ctx, memory, storage, 15, &[at]);
    free(ctx, at);
    hr
}

/// Up to `count` bytes of a stream from where it is.
pub fn read(ctx: &ApiContext, memory: &mut dyn GuestMemory, stream: u64, count: u32) -> Result<Vec<u8>, u64> {
    let buffer = scratch(ctx, memory, count.max(1) + 4);
    if buffer == 0 {
        return Err(E_OUTOFMEMORY);
    }
    let done = buffer + u64::from(count.max(1));
    let hr = method(ctx, memory, stream, 3, &[buffer, u64::from(count), done]);
    let got = memory.read_bytes_at(done, 4).map_or(0, |b| u32::from_le_bytes([b[0], b[1], b[2], b[3]])).min(count);
    let bytes = memory.read_bytes_at(buffer, got as usize).unwrap_or_default();
    free(ctx, buffer);
    if hr == S_OK || hr == S_FALSE {
        Ok(bytes)
    } else {
        Err(hr)
    }
}

/// Write `bytes` to a stream where it is.
pub fn write(ctx: &ApiContext, memory: &mut dyn GuestMemory, stream: u64, bytes: &[u8]) -> u64 {
    let buffer = super::moniker::guest_bytes(ctx, memory, bytes);
    if buffer == 0 {
        return E_OUTOFMEMORY;
    }
    let hr = method(ctx, memory, stream, 4, &[buffer, bytes.len() as u64, 0]);
    free(ctx, buffer);
    hr
}

/// IStorage::OpenStream (`create`: CreateStream) of `name`: the stream, or
/// the failure.
fn open(ctx: &ApiContext, memory: &mut dyn GuestMemory, storage: u64, name: &str, create: bool) -> Result<u64, u64> {
    let text = super::moniker::task_string(ctx, memory, &name.encode_utf16().collect::<Vec<_>>());
    let out = scratch(ctx, memory, 8);
    let hr = if create {
        method(ctx, memory, storage, 3, &[text, CREATE, 0, 0, out])
    } else {
        method(ctx, memory, storage, 4, &[text, 0, READ, 0, out])
    };
    let stream = read_ptr(memory, out);
    free(ctx, text);
    free(ctx, out);
    if hr == S_OK && stream != 0 {
        Ok(stream)
    } else {
        Err(if hr == S_OK { STG_E_FILENOTFOUND } else { hr })
    }
}

/// A whole stream of a storage: None where it has none.
fn stream_bytes(ctx: &ApiContext, memory: &mut dyn GuestMemory, storage: u64, name: &str) -> Result<Option<Vec<u8>>, u64> {
    let stream = match open(ctx, memory, storage, name, false) {
        Ok(stream) => stream,
        Err(STG_E_FILENOTFOUND) => return Ok(None),
        Err(hr) => return Err(hr),
    };
    let bytes = read(ctx, memory, stream, 4096);
    let _ = method(ctx, memory, stream, 2, &[]);
    bytes.map(Some)
}

/// A storage's stream made anew with `bytes`.
fn put_stream(ctx: &ApiContext, memory: &mut dyn GuestMemory, storage: u64, name: &str, bytes: &[u8]) -> u64 {
    let stream = match open(ctx, memory, storage, name, true) {
        Ok(stream) => stream,
        Err(hr) => return hr,
    };
    let hr = write(ctx, memory, stream, bytes);
    let _ = method(ctx, memory, stream, 2, &[]);
    hr
}

/// A CompObj stream's clipboard format.
#[derive(Clone, Debug, PartialEq)]
pub enum Clip {
    None,
    Standard(u32),
    Named(Vec<u8>),
}

/// What a `\1CompObj` stream holds (its texts ANSI, without their NUL).
#[derive(Clone, Debug, PartialEq)]
pub struct CompObj {
    pub clsid: [u8; 16],
    pub user: Option<Vec<u8>>,
    pub format: Clip,
    pub progid: Option<Vec<u8>>,
}

const HEADER: [u8; 12] = [0x01, 0x00, 0xFE, 0xFF, 0x03, 0x0A, 0x00, 0x00, 0xFF, 0xFF, 0xFF, 0xFF];
const TRAILER: [u8; 16] = [0xF4, 0x39, 0xB2, 0x71, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];

fn put_text(out: &mut Vec<u8>, text: &Option<Vec<u8>>) {
    match text {
        Some(text) if !text.is_empty() => {
            out.extend_from_slice(&(text.len() as u32 + 1).to_le_bytes());
            out.extend_from_slice(text);
            out.push(0);
        }
        _ => out.extend_from_slice(&0u32.to_le_bytes()),
    }
}

impl CompObj {
    pub fn bytes(&self) -> Vec<u8> {
        let mut out = HEADER.to_vec();
        out.extend_from_slice(&self.clsid);
        put_text(&mut out, &self.user);
        match &self.format {
            Clip::None => out.extend_from_slice(&0u32.to_le_bytes()),
            Clip::Standard(cf) => {
                out.extend_from_slice(&u32::MAX.to_le_bytes());
                out.extend_from_slice(&cf.to_le_bytes());
            }
            Clip::Named(name) => put_text(&mut out, &Some(name.clone())),
        }
        put_text(&mut out, &self.progid);
        out.extend_from_slice(&TRAILER);
        out
    }

    pub fn parse(bytes: &[u8]) -> Option<CompObj> {
        let dword = |at: usize| bytes.get(at..at + 4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]));
        let clsid: [u8; 16] = bytes.get(12..28)?.try_into().ok()?;
        let mut at = 28;
        let text = |at: &mut usize| -> Option<Option<Vec<u8>>> {
            let length = dword(*at)? as usize;
            *at += 4;
            if length == 0 {
                return Some(None);
            }
            let raw = bytes.get(*at..*at + length)?;
            *at += length;
            Some(Some(raw.iter().copied().take_while(|&b| b != 0).collect()))
        };
        let user = text(&mut at)?;
        let format = match dword(at)? {
            0 => {
                at += 4;
                Clip::None
            }
            u32::MAX => {
                let cf = dword(at + 4)?;
                at += 8;
                Clip::Standard(cf)
            }
            _ => Clip::Named(text(&mut at)?.unwrap_or_default()),
        };
        let progid = text(&mut at).unwrap_or(None);
        Some(CompObj { clsid, user, format, progid })
    }
}

/// The storage's `\1CompObj`, if it has one.
fn comp_obj(ctx: &ApiContext, memory: &mut dyn GuestMemory, storage: u64) -> Result<Option<CompObj>, u64> {
    Ok(stream_bytes(ctx, memory, storage, COMPOBJ)?.and_then(|bytes| CompObj::parse(&bytes)))
}

/// A clipboard format as CompObj keeps it: a registered one by its name.
fn clip_of(ctx: &ApiContext, cf: u16) -> Clip {
    match cf {
        0 => Clip::None,
        0xC000.. => match ctx.shared.borrow().gui.atoms.get(usize::from(cf - 0xC000)) {
            Some(name) => Clip::Named(crate::win32::unicode::wide_to_cp(1252, &name.encode_utf16().collect::<Vec<_>>())),
            None => Clip::Standard(u32::from(cf)),
        },
        _ => Clip::Standard(u32::from(cf)),
    }
}

/// A CompObj's clipboard format as this process numbers it.
fn format_number(ctx: &ApiContext, clip: &Clip) -> u16 {
    match clip {
        Clip::None => 0,
        Clip::Standard(cf) => *cf as u16,
        Clip::Named(name) => {
            let name = String::from_utf16_lossy(&crate::win32::unicode::cp_to_wide(1252, name));
            crate::win32::xmsg::format_number(&mut ctx.shared.borrow_mut().gui.atoms, &name) as u16
        }
    }
}

/// The class's ProgID (`CLSID\{...}\ProgID`), ANSI.
fn progid_of(clsid: &[u8; 16]) -> Option<Vec<u8>> {
    let key = format!("{}\\ProgID", super::olereg::class_key(clsid));
    crate::win32::registry::query(&key, "").map(|(_, bytes)| bytes).filter(|b| !b.is_empty())
}

pub fn write_fmt_user_type(ctx: &ApiContext, memory: &mut dyn GuestMemory, storage: u64, cf: u16, user: Option<Vec<u16>>) -> u64 {
    let clsid = class_of(ctx, memory, storage).unwrap_or([0; 16]);
    let before = comp_obj(ctx, memory, storage).ok().flatten();
    let user = match user {
        Some(user) => Some(crate::win32::unicode::wide_to_cp(1252, &user)),
        None => before.as_ref().and_then(|b| b.user.clone()),
    };
    let progid = progid_of(&clsid).or_else(|| before.and_then(|b| b.progid));
    let data = CompObj { clsid, user, format: clip_of(ctx, cf), progid };
    put_stream(ctx, memory, storage, COMPOBJ, &data.bytes())
}

/// `\1Ole` as SetConvertStg leaves it.
pub fn ole_stream(flags: u32) -> Vec<u8> {
    let mut out = vec![0x01, 0x00, 0x00, 0x02];
    out.extend_from_slice(&flags.to_le_bytes());
    out.extend_from_slice(&[0; 12]);
    out
}

fn set_convert(ctx: &ApiContext, memory: &mut dyn GuestMemory, storage: u64, convert: bool) -> u64 {
    let mut bytes = match stream_bytes(ctx, memory, storage, OLE) {
        Ok(Some(bytes)) if bytes.len() >= 8 => bytes,
        Ok(_) => ole_stream(0),
        Err(hr) => return hr,
    };
    let flags = u32::from_le_bytes([bytes[4], bytes[5], bytes[6], bytes[7]]);
    let flags = if convert { flags | CONVERT } else { flags & !CONVERT };
    bytes[4..8].copy_from_slice(&flags.to_le_bytes());
    put_stream(ctx, memory, storage, OLE, &bytes)
}

/// OleDoAutoConvert: (hr, the class now).
fn auto_convert(ctx: &ApiContext, memory: &mut dyn GuestMemory, storage: u64) -> (u64, [u8; 16]) {
    let clsid = match class_of(ctx, memory, storage) {
        Ok(clsid) => clsid,
        Err(hr) => return (hr, [0; 16]),
    };
    let new = match super::olereg::auto_convert(&clsid) {
        Ok(new) => new,
        Err(hr) => return (hr, clsid),
    };
    let hr = set_class(ctx, memory, storage, &new);
    if hr != S_OK {
        return (hr, clsid);
    }
    let hr = set_convert(ctx, memory, storage, true);
    if hr != S_OK {
        return (hr, new);
    }
    let cf = comp_obj(ctx, memory, storage).ok().flatten().map_or(0, |found| format_number(ctx, &found.format));
    let user = super::olereg::user_type(&new, 1).ok();
    let hr = write_fmt_user_type(ctx, memory, storage, cf, user);
    (hr, new)
}

#[cfg(test)]
#[path = "olestg_tests.rs"]
mod tests;
