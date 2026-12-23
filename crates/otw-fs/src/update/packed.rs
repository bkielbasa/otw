//! Packing a kernel (#1782): the boot stub (`baremetal/boot`) with the
//! kernel deflated in a section of its own (the layout is
//! [`super::unpack`]'s). The packed file is what the ESP holds as
//! `EFI\BOOT\BOOTX64.EFI` and what a release offers as `otw-kernel.efi`:
//! a UEFI program like any other to the firmware and to an OTW that
//! stages and tries it (0.5.0 included), half the size of the kernel.
//!
//! The packed file has the kernel's COFF TimeDateStamp, so that the
//! kernel's symbol file pairs with it (`boot::pairs`) as it does with the
//! kernel.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::unpack::{self, Header, HEADER, SECTION};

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

/// The boot stub `stub` with `kernel` deflated in its section.
pub fn pack(stub: &[u8], kernel: &[u8]) -> Result<Vec<u8>, String> {
    let kernel_pe = pe(kernel).map_err(|why| format!("the kernel is {why}"))?;
    if is_packed(kernel) {
        return Err(String::from("the kernel is packed already"));
    }
    let stamp = u32_at(kernel, kernel_pe.coff + 4)?;
    let size = u32::try_from(kernel.len()).map_err(|_| String::from("the kernel is over 4 GiB"))?;
    let stream = crate::archive::deflate::deflate(kernel, 9);
    let header = Header { size, packed: stream.len() as u32, adler32: unpack::adler32(kernel) };
    let mut payload = header.bytes().to_vec();
    payload.extend_from_slice(&stream);

    let mut out = stub.to_vec();
    let p = pe(&out).map_err(|why| format!("the boot stub is {why}"))?;
    if is_packed(&out) {
        return Err(String::from("the boot stub has a kernel in it already"));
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
    out.extend_from_slice(&payload);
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

/// The kernel in packed file `file`, checked.
pub fn unpack(file: &[u8]) -> Result<Vec<u8>, String> {
    let (at, len) = unpack::section(file, &SECTION, false).ok_or("not a packed kernel")?;
    let section = &file[at..at + len];
    let header = Header::parse(section).ok_or("the packed kernel's header is broken")?;
    let mut kernel = vec![0u8; header.size as usize];
    let made = unpack::inflate(&section[HEADER..HEADER + header.packed as usize], &mut kernel).map_err(|why| format!("the packed kernel does not inflate: {why:?}"))?;
    if made != kernel.len() || unpack::adler32(&kernel) != header.adler32 {
        return Err(String::from("the packed kernel is not the one packed (its Adler-32 differs)"));
    }
    Ok(kernel)
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;

    use super::*;

    /// A PE32+ image with `sections` (name, bytes), laid out as lld lays
    /// out a UEFI program: headers in 0x400, sections 0x1000 apart in the
    /// image and 0x200 in the file.
    pub(crate) fn image(stamp: u32, sections: &[(&[u8; 8], &[u8])]) -> Vec<u8> {
        let mut out = vec![0u8; 0x400];
        out[..2].copy_from_slice(b"MZ");
        put_u32(&mut out, 0x3C, 0x80);
        out[0x80..0x84].copy_from_slice(b"PE\0\0");
        put_u16(&mut out, 0x84, 0x8664);
        put_u16(&mut out, 0x86, sections.len());
        put_u32(&mut out, 0x88, stamp as usize);
        put_u16(&mut out, 0x94, 240);
        let optional = 0x98;
        put_u16(&mut out, optional, 0x20B);
        put_u32(&mut out, optional + 32, 0x1000);
        put_u32(&mut out, optional + 36, 0x200);
        put_u32(&mut out, optional + 60, 0x400);
        put_u16(&mut out, optional + 68, 10);
        let mut address = 0x1000;
        for (i, (name, bytes)) in sections.iter().enumerate() {
            let at = optional + 240 + i * 40;
            let raw_at = out.len();
            out[at..at + 8].copy_from_slice(*name);
            put_u32(&mut out, at + 8, bytes.len());
            put_u32(&mut out, at + 12, address);
            put_u32(&mut out, at + 16, align(bytes.len(), 0x200));
            put_u32(&mut out, at + 20, raw_at);
            out.extend_from_slice(bytes);
            out.resize(align(out.len(), 0x200), 0);
            address += align(bytes.len(), 0x1000);
        }
        put_u32(&mut out, optional + 56, address);
        out
    }

    fn kernel() -> Vec<u8> {
        let code: Vec<u8> = (0..300_000u32).map(|i| (i % 251) as u8 ^ (i / 4096) as u8).collect();
        image(0x6B27_996E, &[(b".text\0\0\0", &code), (b".data\0\0\0", &[7; 5000])])
    }

    #[test]
    fn a_packed_kernel_unpacks_to_the_kernel_and_has_its_timestamp() {
        let stub = image(1, &[(b".text\0\0\0", &[0xC3; 3000]), (b".reloc\0\0", &[0; 12])]);
        let kernel = kernel();
        let packed = pack(&stub, &kernel).unwrap();
        assert!(is_packed(&packed) && !is_packed(&kernel) && !is_packed(&stub));
        assert!(packed.len() < kernel.len() / 2, "{} of {}", packed.len(), kernel.len());
        assert_eq!(unpack(&packed).unwrap(), kernel);
        // The symbol file of the kernel pairs with the packed file.
        assert_eq!(super::super::boot::pe_timestamp(&packed), Some(0x6B27_996E));
        // The stub is untouched before its new section; the image's size
        // covers the section, which the loader maps where the stub finds
        // it.
        assert_eq!(&packed[0x400..0x400 + 3000], &stub[0x400..0x400 + 3000]);
        assert_eq!(u16_at(&packed, 0x86).unwrap(), 3);
        let entry = 0x98 + 240 + 2 * 40;
        assert_eq!(packed[entry..entry + 8], SECTION);
        let (address, len) = (u32_at(&packed, entry + 12).unwrap(), u32_at(&packed, entry + 8).unwrap());
        assert_eq!(address, 0x3000, "after the stub's sections, aligned");
        assert!(u32_at(&packed, 0x98 + 56).unwrap() >= address + len);
        // Mapped as a loader maps it, the stub finds its section there.
        let mut mapped = vec![0u8; u32_at(&packed, 0x98 + 56).unwrap()];
        mapped[..0x400].copy_from_slice(&packed[..0x400]);
        let (raw_at, _) = unpack::section(&packed, &SECTION, false).unwrap();
        mapped[address..address + len].copy_from_slice(&packed[raw_at..raw_at + len]);
        assert_eq!(unpack::section(&mapped, &SECTION, true), Some((address, len)));
    }

    #[test]
    fn what_is_not_a_kernel_or_a_stub_is_refused() {
        let stub = image(1, &[(b".text\0\0\0", &[0xC3; 100])]);
        let kernel = kernel();
        assert!(pack(&stub, b"not a kernel").is_err());
        assert!(pack(b"MZ", &kernel).is_err());
        let packed = pack(&stub, &kernel).unwrap();
        assert!(pack(&stub, &packed).is_err(), "packed twice");
        assert!(pack(&packed, &kernel).is_err(), "a stub with a kernel in it");
        // Changed: its Adler-32 tells.
        let (at, _) = unpack::section(&packed, &SECTION, false).unwrap();
        let mut bad = packed.clone();
        bad[at + 16] ^= 1;
        assert!(unpack(&bad).unwrap_err().contains("Adler-32"));
        // A stub whose headers are full has no room for the section.
        let mut full = image(1, &[(b".text\0\0\0", &[0xC3; 100])]);
        put_u32(&mut full, 0x98 + 60, 0x98 + 240 + 40);
        assert!(pack(&full, &kernel).unwrap_err().contains("no room"));
    }
}
