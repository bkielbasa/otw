//! A shell link's properties (#2868): what its IPropertyStore was given (an
//! AppUserModelID, a toast activator's CLSID, the Start menu's pinning
//! flags), kept in the file's PropertyStoreDataBlock. The layout is what
//! Windows wrote (scripts/windows-oracle/lnk2868.c, testdata
//! lnk2868-windows-x64.txt; [MS-PROPSTORE]):
//!
//! block:   size, 0xA0000009, the storages, 0
//! storage: size, "1SPS", the format id, the values, 0
//! value:   size, pid, a zero byte, the type and two zero bytes, the payload
//!          padded to four bytes

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

/// PropertyStoreDataBlock's signature.
pub const BLOCK_SIGNATURE: u32 = 0xA000_0009;
/// "1SPS".
const STORAGE_VERSION: u32 = 0x5350_5331;

pub const VT_EMPTY: u16 = 0;
pub const VT_BSTR: u16 = 8;
pub const VT_BOOL: u16 = 11;
pub const VT_UI4: u16 = 19;
pub const VT_LPSTR: u16 = 30;
pub const VT_LPWSTR: u16 = 31;
pub const VT_CLSID: u16 = 72;

/// `{9F4C2855-9F79-4B39-A8D0-E1D42DE1D5F3}`, System.AppUserModel's.
pub const APP_USER_MODEL: [u8; 16] = [0x55, 0x28, 0x4C, 0x9F, 0x79, 0x9F, 0x39, 0x4B, 0xA8, 0xD0, 0xE1, 0xD4, 0x2D, 0xE1, 0xD5, 0xF3];
/// System.AppUserModel.ID's property id.
pub const APP_USER_MODEL_ID: u32 = 5;

/// A property: its key and its value as the file holds it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Property {
    pub fmtid: [u8; 16],
    pub pid: u32,
    pub vt: u16,
    /// The serialized value after its type, without the padding's meaning:
    /// a scalar's bytes, a CLSID's sixteen, or a string's count and
    /// characters ([`string_payload`]).
    pub payload: Vec<u8>,
}

/// The bytes of a type of a fixed size; None for the others.
pub fn scalar_size(vt: u16) -> Option<usize> {
    Some(match vt {
        VT_EMPTY | 1 => 0,
        16 | 17 => 1,
        2 | VT_BOOL | 18 => 2,
        3 | 4 | 10 | VT_UI4 | 22 | 23 => 4,
        5 | 6 | 7 | 20 | 21 | 64 => 8,
        VT_CLSID => 16,
        _ => return None,
    })
}

/// A string's payload from its characters' bytes, the NUL included: the
/// count (VT_LPWSTR's in characters, VT_BSTR's and VT_LPSTR's in bytes).
pub fn string_payload(vt: u16, bytes: &[u8]) -> Vec<u8> {
    let count = if vt == VT_LPWSTR { bytes.len() / 2 } else { bytes.len() };
    [&(count as u32).to_le_bytes()[..], bytes].concat()
}

/// A string payload's characters' bytes, the NUL included.
pub fn string_bytes(vt: u16, payload: &[u8]) -> Option<&[u8]> {
    let count = u32::from_le_bytes(payload.get(..4)?.try_into().ok()?) as usize;
    let length = if vt == VT_LPWSTR { count.checked_mul(2)? } else { count };
    payload.get(4..4usize.checked_add(length)?)
}

impl Property {
    /// A string property's text, without its NUL; None for another type.
    pub fn text(&self) -> Option<String> {
        let bytes = string_bytes(self.vt, &self.payload)?;
        let text = match self.vt {
            VT_LPWSTR | VT_BSTR => {
                let units: Vec<u16> = bytes.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
                String::from_utf16_lossy(&units)
            }
            VT_LPSTR => String::from_utf8_lossy(bytes).into_owned(),
            _ => return None,
        };
        Some(text.trim_end_matches('\0').to_string())
    }
}

/// The link's System.AppUserModel.ID, if it has one.
pub fn app_user_model_id(properties: &[Property]) -> Option<String> {
    properties.iter().find(|p| p.fmtid == APP_USER_MODEL && p.pid == APP_USER_MODEL_ID).and_then(Property::text).filter(|id| !id.is_empty())
}

/// The data block of `properties`, those without a value left out; empty
/// when there is none. A storage per format id, in the order of their first
/// property.
pub fn write_block(properties: &[Property]) -> Vec<u8> {
    let kept: Vec<&Property> = properties.iter().filter(|p| p.vt != VT_EMPTY).collect();
    if kept.is_empty() {
        return Vec::new();
    }
    let mut formats: Vec<[u8; 16]> = Vec::new();
    for property in &kept {
        if !formats.contains(&property.fmtid) {
            formats.push(property.fmtid);
        }
    }
    let mut storages = Vec::new();
    for fmtid in formats {
        let mut values = Vec::new();
        for property in kept.iter().filter(|p| p.fmtid == fmtid) {
            let padded = property.payload.len().next_multiple_of(4);
            values.extend_from_slice(&(9 + 4 + padded as u32).to_le_bytes());
            values.extend_from_slice(&property.pid.to_le_bytes());
            values.push(0);
            values.extend_from_slice(&u32::from(property.vt).to_le_bytes());
            values.extend_from_slice(&property.payload);
            values.resize(values.len() + padded - property.payload.len(), 0);
        }
        values.extend_from_slice(&0u32.to_le_bytes());
        storages.extend_from_slice(&(24 + values.len() as u32).to_le_bytes());
        storages.extend_from_slice(&STORAGE_VERSION.to_le_bytes());
        storages.extend_from_slice(&fmtid);
        storages.extend_from_slice(&values);
    }
    storages.extend_from_slice(&0u32.to_le_bytes());
    let mut block = (8 + storages.len() as u32).to_le_bytes().to_vec();
    block.extend_from_slice(&BLOCK_SIGNATURE.to_le_bytes());
    block.extend_from_slice(&storages);
    block
}

fn dword(bytes: &[u8], at: usize) -> Option<usize> {
    Some(u32::from_le_bytes(bytes.get(at..at.checked_add(4)?)?.try_into().ok()?) as usize)
}

/// The properties of a block's storages (the block without its size and
/// signature). What is cut short or malformed ends the reading; a storage
/// of named properties (no property ids) is passed over.
fn read_storages(mut storages: &[u8], properties: &mut Vec<Property>) {
    // Names, not ids, key this format's values.
    const NAMED: [u8; 16] = [0x05, 0xD5, 0xCD, 0xD5, 0x9C, 0x2E, 0x1B, 0x10, 0x93, 0x97, 0x08, 0x00, 0x2B, 0x2C, 0xF9, 0xAE];
    while let Some(size) = dword(storages, 0).filter(|&size| size >= 24 && size <= storages.len()) {
        let (storage, rest) = storages.split_at(size);
        storages = rest;
        let fmtid: [u8; 16] = storage[8..24].try_into().unwrap_or_default();
        if dword(storage, 4) != Some(STORAGE_VERSION as usize) || fmtid == NAMED {
            continue;
        }
        let mut values = &storage[24..];
        while let Some(size) = dword(values, 0).filter(|&size| size >= 13 && size <= values.len()) {
            let (value, rest) = values.split_at(size);
            values = rest;
            let pid = dword(value, 4).unwrap_or(0) as u32;
            let vt = u16::from_le_bytes([value[9], value[10]]);
            let mut payload = value[13..].to_vec();
            // The padding off what has a length of its own.
            if let Some(length) = scalar_size(vt) {
                payload.truncate(length);
            } else if let Some(length) = string_bytes(vt, &payload).filter(|_| matches!(vt, VT_BSTR | VT_LPSTR | VT_LPWSTR)).map(<[u8]>::len) {
                payload.truncate(4 + length);
            }
            properties.push(Property { fmtid, pid, vt, payload });
        }
    }
}

/// The properties among a link file's extra data blocks (`extra`: what
/// follows the string data).
pub fn read_extra(mut extra: &[u8]) -> Vec<Property> {
    let mut properties = Vec::new();
    while let Some(size) = dword(extra, 0).filter(|&size| size >= 8 && size <= extra.len()) {
        let (block, rest) = extra.split_at(size);
        extra = rest;
        if dword(block, 4) == Some(BLOCK_SIGNATURE as usize) {
            read_storages(&block[8..], &mut properties);
        }
    }
    properties
}

#[cfg(test)]
#[path = "props_tests.rs"]
mod tests;
