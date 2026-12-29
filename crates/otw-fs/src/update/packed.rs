//! Packing a kernel (#1782): the boot stub (`baremetal/boot`) with the
//! kernel compressed in a section of its own (the layout is
//! [`super::unpack`]'s, the compressing is `scripts/pack-kernel.py`'s,
//! #2605). The packed file is what the ESP holds as
//! `EFI\BOOT\BOOTX64.EFI` and what a release offers as `otw-kernel.efi`:
//! a UEFI program like any other to the firmware and to an OTW that
//! stages and tries it (0.5.0 included), a third the size of the kernel.
//!
//! The packed file has the kernel's COFF TimeDateStamp, so that the
//! kernel's symbol file pairs with it (`boot::pairs`) as it does with the
//! kernel.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::unpack::{self, Header, SECTION};

fn u16_at(bytes: &[u8], at: usize) -> Result<usize, String> {
    bytes.get(at..at + 2).map(|b| u16::from_le_bytes([b[0], b[1]]) as usize).ok_or_else(|| String::from("not a PE image"))
}

fn u32_at(bytes: &[u8], at: usize) -> Result<usize, String> {
    bytes.get(at..at + 4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]) as usize).ok_or_else(|| String::from("not a PE image"))
}

fn put_u16(bytes: &mut [u8], at: usize, value: usize) {
    bytes[at..at + 2].copy_from_slice(&(value as u16).to_le_bytes());
}

fn put_u32(bytes: &mut [u8], at: usize, value: usize) {
    bytes[at..at + 4].copy_from_slice(&(value as u32).to_le_bytes());
}

fn align(value: usize, to: usize) -> usize {
    value.div_ceil(to) * to
}

/// Where a PE image's headers are.
struct Pe {
    /// The COFF header (after "PE\0\0").
    coff: usize,
    optional: usize,
    sections: usize,
    count: usize,
}

fn pe(image: &[u8]) -> Result<Pe, String> {
    let at = u32_at(image, 0x3C)?;
    if image.get(..2) != Some(b"MZ") || image.get(at..at + 4) != Some(b"PE\0\0") {
        return Err(String::from("not a PE image"));
    }
    let coff = at + 4;
    let optional = coff + 20;
    if u16_at(image, optional)? != 0x20B {
        return Err(String::from("not a PE32+ image"));
    }
    Ok(Pe { coff, optional, sections: optional + u16_at(image, coff + 16)?, count: u16_at(image, coff + 2)? })
}

/// Whether `file` is a packed kernel.
pub fn is_packed(file: &[u8]) -> bool {
    unpack::section(file, &SECTION, false).is_some()
}

/// The boot stub `stub` with `payload` (`scripts/pack-kernel.py`'s section
/// of `kernel`) in it, once that is known to unpack to `kernel`.
pub fn pack(stub: &[u8], kernel: &[u8], payload: &[u8]) -> Result<Vec<u8>, String> {
    let kernel_pe = pe(kernel).map_err(|why| format!("the kernel is {why}"))?;
    if is_packed(kernel) {
        return Err(String::from("the kernel is packed already"));
    }
    if unpack_section(payload)? != kernel {
        return Err(String::from("the packed kernel is another kernel than the one given"));
    }
    let stamp = u32_at(kernel, kernel_pe.coff + 4)?;

    let mut out = stub.to_vec();
    let p = pe(&out).map_err(|why| format!("the boot stub is {why}"))?;
    if is_packed(&out) {
        return Err(String::from("the boot stub has a kernel in it already"));
    }
    if u16_at(&out, p.coff)? != u16_at(kernel, kernel_pe.coff)? {
        return Err(String::from("the boot stub is for another machine than the kernel"));
    }
    let section_align = u32_at(&out, p.optional + 32)?;
    let file_align = u32_at(&out, p.optional + 36)?;
    let headers = u32_at(&out, p.optional + 60)?;
    let entry = p.sections + p.count * 40;
    if entry + 40 > headers {
        return Err(String::from("the boot stub's headers have no room for another section"));
    }
    // After the last section, in the image and in the file.
    let mut image_end = 0;
    let mut file_end = headers;
    for i in 0..p.count {
        let at = p.sections + i * 40;
        image_end = image_end.max(u32_at(&out, at + 12)? + u32_at(&out, at + 8)?);
        file_end = file_end.max(u32_at(&out, at + 20)? + u32_at(&out, at + 16)?);
    }
    if file_end < out.len() {
        return Err(String::from("the boot stub has data after its sections"));
    }
    let address = align(image_end, section_align);
    let raw_at = align(out.len(), file_align);
    let raw_size = align(payload.len(), file_align);
    out.resize(raw_at, 0);
    out.extend_from_slice(payload);
    out.resize(raw_at + raw_size, 0);
    let mut table = [0u8; 40];
    table[..8].copy_from_slice(&SECTION);
    put_u32(&mut table, 8, payload.len());
    put_u32(&mut table, 12, address);
    put_u32(&mut table, 16, raw_size);
    put_u32(&mut table, 20, raw_at);
    // Initialized data, read only.
    put_u32(&mut table, 36, 0x4000_0040);
    out[entry..entry + 40].copy_from_slice(&table);
    put_u16(&mut out, p.coff + 2, p.count + 1);
    put_u32(&mut out, p.coff + 4, stamp);
    let initialized = u32_at(&out, p.optional + 8)?;
    put_u32(&mut out, p.optional + 8, initialized + raw_size);
    put_u32(&mut out, p.optional + 56, align(address + payload.len(), section_align));
    // No checksum (UEFI does not check one).
    put_u32(&mut out, p.optional + 64, 0);
    Ok(out)
}

fn unpack_section(section: &[u8]) -> Result<Vec<u8>, String> {
    let header = Header::parse(section).ok_or("the packed kernel's header is broken, or of an OTW that packed kernels another way")?;
    let mut kernel = vec![0u8; header.size as usize];
    unpack::unpack(section, &mut kernel).map_err(|why| match why {
        unpack::Error::Checksum => String::from("the packed kernel is not the one packed (its Adler-32 differs)"),
        why => format!("the packed kernel does not unpack: {why:?}"),
    })?;
    Ok(kernel)
}

/// The kernel in packed file `file`, checked.
pub fn unpack(file: &[u8]) -> Result<Vec<u8>, String> {
    let (at, len) = unpack::section(file, &SECTION, false).ok_or("not a packed kernel")?;
    unpack_section(&file[at..at + len])
}

#[cfg(test)]
#[path = "packed_tests.rs"]
mod tests;
