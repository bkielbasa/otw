//! .NET Framework programs built for any CPU, run as 64-bit programs, as
//! Windows runs them.
//!
//! A C# program compiled for "Any CPU" is a PE32 file (machine i386) whose
//! CLR header says it holds IL only (`COMIMAGE_FLAGS_ILONLY`) and does not
//! need 32 bits (`COMIMAGE_FLAGS_32BITREQUIRED` clear). Its entry point is
//! an x86 stub, `jmp [mscoree!_CorExeMain]`, that Windows never runs: on a
//! 64-bit Windows the image loader maps such a program into a 64-bit
//! process and rewrites its headers in memory into PE32+ ones
//! (ntdll's `LdrpCorFixupImage`), and calls `mscoree!_CorExeMain` itself.
//! The CLR then reads the program's headers through its module handle and
//! finds PE32+ headers there.
//!
//! [`as_x64_program`] makes that PE32+ image from the file: the same
//! sections at the same RVAs (the IL, metadata and resources are
//! addressed by RVA and do not move), PE32+ headers, no x86 relocations,
//! and one new section with an import of `mscoree.dll!_CorExeMain` and a
//! 64-bit entry point that jumps to it. Every loader of OTW then runs it
//! as any 64-bit program.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

/// `COMIMAGE_FLAGS_ILONLY`.
pub const ILONLY: u32 = 0x1;
/// `COMIMAGE_FLAGS_32BITREQUIRED` (with `_32BITPREFERRED`, 0x20000: built
/// as "Any CPU, prefer 32-bit"): the program runs as a 32-bit one.
pub const BIT32_REQUIRED: u32 = 0x2;

/// The name of the section [`as_x64_program`] adds.
pub const SECTION_NAME: &[u8; 8] = b".otwclr\0";

const DIRECTORY_IMPORT: usize = 1;
const DIRECTORY_SECURITY: usize = 4;
const DIRECTORY_BASERELOC: usize = 5;
const DIRECTORY_DEBUG: usize = 6;
const DIRECTORY_IAT: usize = 12;
const DIRECTORY_CLR: usize = 14;

fn u16_at(bytes: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_le_bytes(bytes.get(at..at + 2)?.try_into().ok()?))
}

fn u32_at(bytes: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(bytes.get(at..at + 4)?.try_into().ok()?))
}

fn put16(bytes: &mut [u8], at: usize, value: u16) {
    bytes[at..at + 2].copy_from_slice(&value.to_le_bytes());
}

fn put32(bytes: &mut [u8], at: usize, value: u32) {
    bytes[at..at + 4].copy_from_slice(&value.to_le_bytes());
}

fn put64(bytes: &mut [u8], at: usize, value: u64) {
    bytes[at..at + 8].copy_from_slice(&value.to_le_bytes());
}

fn align(value: u32, to: u32) -> u32 {
    if to <= 1 {
        value
    } else {
        value.div_ceil(to) * to
    }
}

/// One section header of the file.
#[derive(Clone, Copy)]
struct Section {
    raw: [u8; 40],
}

impl Section {
    fn field(&self, at: usize) -> u32 {
        u32::from_le_bytes(self.raw[at..at + 4].try_into().unwrap())
    }
    fn virtual_size(&self) -> u32 {
        self.field(8)
    }
    fn virtual_address(&self) -> u32 {
        self.field(12)
    }
    fn raw_size(&self) -> u32 {
        self.field(16)
    }
    fn raw_offset(&self) -> u32 {
        self.field(20)
    }
    fn contains(&self, rva: u32) -> bool {
        rva >= self.virtual_address() && rva < self.virtual_address() + self.virtual_size().max(self.raw_size())
    }
}

/// The CLR header's flags of a PE32 file, if it has a CLR header.
pub fn clr_flags(bytes: &[u8]) -> Option<u32> {
    let pe = u32_at(bytes, 0x3C)? as usize;
    if bytes.get(pe..pe + 4)? != b"PE\0\0" {
        return None;
    }
    let coff = pe + 4;
    let optional = coff + 20;
    let magic = u16_at(bytes, optional)?;
    let directories = optional + if magic == 0x20B { 112 } else { 96 };
    if u32_at(bytes, directories - 4)? as usize <= DIRECTORY_CLR {
        return None;
    }
    let rva = u32_at(bytes, directories + DIRECTORY_CLR * 8)?;
    if rva == 0 {
        return None;
    }
    let sections = read_sections(bytes, coff)?;
    let headers = u32_at(bytes, optional + 60)?;
    let offset = if rva < headers { rva as usize } else { rva_to_offset(&sections, rva)? };
    u32_at(bytes, offset + 16)
}

fn read_sections(bytes: &[u8], coff: usize) -> Option<Vec<Section>> {
    let count = u16_at(bytes, coff + 2)? as usize;
    let table = coff + 20 + u16_at(bytes, coff + 16)? as usize;
    (0..count)
        .map(|index| {
            let at = table + index * 40;
            Some(Section { raw: bytes.get(at..at + 40)?.try_into().ok()? })
        })
        .collect()
}

fn rva_to_offset(sections: &[Section], rva: u32) -> Option<usize> {
    let section = sections.iter().find(|s| s.contains(rva))?;
    let delta = rva - section.virtual_address();
    (delta < section.raw_size()).then(|| (section.raw_offset() + delta) as usize)
}

/// Whether Windows runs this file as a .NET program in a 64-bit process
/// on a 64-bit machine: a PE32 program (not a DLL) for i386 with a CLR
/// header of IL only that does not require 32 bits.
pub fn runs_as_x64(bytes: &[u8]) -> bool {
    let Some(pe) = u32_at(bytes, 0x3C).map(|v| v as usize) else { return false };
    if bytes.get(pe..pe + 4) != Some(b"PE\0\0".as_slice()) {
        return false;
    }
    let coff = pe + 4;
    let machine = u16_at(bytes, coff).unwrap_or(0);
    let characteristics = u16_at(bytes, coff + 18).unwrap_or(0);
    let magic = u16_at(bytes, coff + 20).unwrap_or(0);
    machine == super::pe::IMAGE_FILE_MACHINE_I386
        && magic == 0x10B
        && characteristics & 0x2000 == 0
        && clr_flags(bytes).is_some_and(|flags| flags & ILONLY != 0 && flags & BIT32_REQUIRED == 0)
}

/// The added section's characteristics: code, execute, read.
pub const SECTION_CHARACTERISTICS: u32 = 0x6000_0020;

/// The PE32+ image of a .NET program built for any CPU (see the module's
/// documentation), or None when the file is not one ([`runs_as_x64`]) or
/// there is no memory for it ([`x64_program`] tells them apart).
pub fn as_x64_program(bytes: &[u8]) -> Option<Vec<u8>> {
    x64_program(bytes).ok().flatten()
}

/// [`as_x64_program`], or that there is no memory for the image: as large
/// as the file, and as its alignments say (#2853).
pub fn x64_program(bytes: &[u8]) -> Result<Option<Vec<u8>>, crate::sized::NoMemory> {
    let mut short = false;
    let image = made_x64(bytes, &mut |list, len| {
        let more = len.saturating_sub(list.len());
        if crate::sized::reserve(list, more).is_none() {
            short = true;
            return None;
        }
        list.resize(len, 0);
        Some(())
    });
    if short { Err(crate::sized::NoMemory) } else { Ok(image) }
}

/// `resize`: makes a list so long (zeros, or cut), None without memory.
fn made_x64(bytes: &[u8], resize: &mut dyn FnMut(&mut Vec<u8>, usize) -> Option<()>) -> Option<Vec<u8>> {
    if !runs_as_x64(bytes) {
        return None;
    }
    let pe = u32_at(bytes, 0x3C)? as usize;
    let coff = pe + 4;
    let optional = coff + 20;
    let old_optional_size = u16_at(bytes, coff + 16)? as usize;
    let directory_count = (u32_at(bytes, optional + 92)? as usize).min(16);
    let sections = read_sections(bytes, coff)?;
    let section_alignment = u32_at(bytes, optional + 32)?;
    let file_alignment = u32_at(bytes, optional + 36)?.max(0x200);
    let old_headers = u32_at(bytes, optional + 60)?;

    // The added section: imports, the entry stub.
    const IMPORT_DESCRIPTORS: u32 = 0x00; // mscoree's and the closing one
    const LOOKUP: u32 = 0x28;
    const ADDRESSES: u32 = 0x38;
    const HINT_NAME: u32 = 0x48;
    const DLL_NAME: u32 = 0x58;
    const STUB: u32 = 0x70;
    const SIZE: u32 = 0x80;
    let end = sections.iter().map(|s| s.virtual_address() + s.virtual_size().max(s.raw_size())).max()?;
    let new_rva = align(end, section_alignment);

    // The headers: DOS header and stub, signature, file header, PE32+
    // optional header, the sections and the new one.
    let new_optional_size = 112 + 16 * 8;
    let table = optional + new_optional_size;
    let needed = (table + (sections.len() + 1) * 40) as u32;
    let first_section_rva = sections.iter().map(Section::virtual_address).min().unwrap_or(section_alignment);
    if needed > first_section_rva {
        return None;
    }
    let first_raw = sections.iter().filter(|s| s.raw_size() != 0).map(Section::raw_offset).min().unwrap_or(old_headers);
    let headers = align(needed.max(old_headers), file_alignment);
    let shift = headers.saturating_sub(first_raw);

    let mut out = Vec::new();
    resize(&mut out, headers as usize)?;
    out[..pe].copy_from_slice(bytes.get(..pe)?);
    out[pe..pe + 4].copy_from_slice(b"PE\0\0");
    out[coff..coff + 20].copy_from_slice(bytes.get(coff..coff + 20)?);
    put16(&mut out, coff, super::pe::IMAGE_FILE_MACHINE_AMD64);
    put16(&mut out, coff + 2, sections.len() as u16 + 1);
    put16(&mut out, coff + 16, new_optional_size as u16);
    // Not IMAGE_FILE_32BIT_MACHINE; relocations stripped.
    let characteristics = (u16_at(bytes, coff + 18)? & !0x0100) | 0x0001 | 0x0020;
    put16(&mut out, coff + 18, characteristics);

    // Optional header: the fields up to BaseOfCode are the same; the image
    // base and the stack and heap sizes widen; BaseOfData goes.
    let old = |at: usize| u32_at(bytes, optional + at).unwrap_or(0);
    put16(&mut out, optional, 0x20B);
    out[optional + 2..optional + 24].copy_from_slice(bytes.get(optional + 2..optional + 24)?);
    put32(&mut out, optional + 16, new_rva + STUB);
    put64(&mut out, optional + 24, old(28) as u64);
    out[optional + 32..optional + 68].copy_from_slice(bytes.get(optional + 32..optional + 68)?);
    put32(&mut out, optional + 56, new_rva + align(SIZE, section_alignment));
    put32(&mut out, optional + 60, headers);
    put32(&mut out, optional + 64, 0); // checksum
    // Subsystem; DLL characteristics without DYNAMIC_BASE (nothing to
    // relocate now).
    put16(&mut out, optional + 68, u16_at(bytes, optional + 68)?);
    put16(&mut out, optional + 70, u16_at(bytes, optional + 70)? & !0x0040);
    put64(&mut out, optional + 72, old(72) as u64);
    put64(&mut out, optional + 80, old(76) as u64);
    put64(&mut out, optional + 88, old(80) as u64);
    put64(&mut out, optional + 96, old(84) as u64);
    put32(&mut out, optional + 104, old(88));
    put32(&mut out, optional + 108, 16);
    let directories = optional + 112;
    let old_directories = optional + 96;
    for index in 0..directory_count {
        let at = old_directories + index * 8;
        out[directories + index * 8..directories + index * 8 + 8].copy_from_slice(bytes.get(at..at + 8)?);
    }
    let mut directory = |index: usize, rva: u32, size: u32| {
        put32(&mut out, directories + index * 8, rva);
        put32(&mut out, directories + index * 8 + 4, size);
    };
    directory(DIRECTORY_IMPORT, new_rva + IMPORT_DESCRIPTORS, 40);
    directory(DIRECTORY_IAT, new_rva + ADDRESSES, 16);
    directory(DIRECTORY_BASERELOC, 0, 0);
    // A signature (a file offset, of the file as it was) no longer fits.
    directory(DIRECTORY_SECURITY, 0, 0);
    let _ = old_optional_size;

    // The sections, moved on in the file by `shift`, and the new one.
    for (index, section) in sections.iter().enumerate() {
        let mut raw = section.raw;
        if section.raw_size() != 0 {
            raw[20..24].copy_from_slice(&(section.raw_offset() + shift).to_le_bytes());
        }
        // Nothing points into an x86 stub's relocations any more; they
        // stay, unused, as Windows leaves them.
        out[table + index * 40..table + index * 40 + 40].copy_from_slice(&raw);
    }
    let mut body: Vec<u8> = Vec::new();
    let mut data_end = headers as usize;
    for section in &sections {
        if section.raw_size() == 0 {
            continue;
        }
        let from = section.raw_offset() as usize;
        let to = from + section.raw_size() as usize;
        let at = from + shift as usize;
        if out.len() + body.len() < at {
            resize(&mut body, at - out.len())?;
        }
        let start = at - out.len();
        if body.len() < start + (to - from) {
            resize(&mut body, start + (to - from))?;
        }
        body[start..start + (to - from)].copy_from_slice(bytes.get(from..to)?);
        data_end = data_end.max(at + (to - from));
    }
    let data_from = out.len();
    resize(&mut out, data_from + body.len())?;
    out[data_from..].copy_from_slice(&body);
    drop(body);
    resize(&mut out, align(data_end as u32, file_alignment) as usize)?;
    let new_raw = out.len() as u32;

    let mut section = [0u8; 40];
    section[..8].copy_from_slice(SECTION_NAME);
    put32(&mut section, 8, SIZE);
    put32(&mut section, 12, new_rva);
    put32(&mut section, 16, align(SIZE, file_alignment));
    put32(&mut section, 20, new_raw);
    // Code; execute, read: not writable. The runtime refuses an IL-only
    // image whose import directory is in a writable section (its
    // PEDecoder::CheckILOnlyImportDlls); the loader fills the address
    // table all the same.
    put32(&mut section, 36, SECTION_CHARACTERISTICS);
    let at = table + sections.len() * 40;
    out[at..at + 40].copy_from_slice(&section);

    let mut added = Vec::new();
    resize(&mut added, align(SIZE, file_alignment) as usize)?;
    // mscoree.dll's descriptor: lookup table, name, address table.
    put32(&mut added, IMPORT_DESCRIPTORS as usize, new_rva + LOOKUP);
    put32(&mut added, IMPORT_DESCRIPTORS as usize + 12, new_rva + DLL_NAME);
    put32(&mut added, IMPORT_DESCRIPTORS as usize + 16, new_rva + ADDRESSES);
    put64(&mut added, LOOKUP as usize, (new_rva + HINT_NAME) as u64);
    put64(&mut added, ADDRESSES as usize, (new_rva + HINT_NAME) as u64);
    added[HINT_NAME as usize + 2..HINT_NAME as usize + 2 + 12].copy_from_slice(b"_CorExeMain\0");
    added[DLL_NAME as usize..DLL_NAME as usize + 12].copy_from_slice(b"mscoree.dll\0");
    // jmp qword ptr [rip + (ADDRESSES - end of the instruction)]
    let displacement = ADDRESSES as i32 - (STUB as i32 + 6);
    added[STUB as usize..STUB as usize + 2].copy_from_slice(&[0xFF, 0x25]);
    added[STUB as usize + 2..STUB as usize + 6].copy_from_slice(&displacement.to_le_bytes());
    resize(&mut out, new_raw as usize + added.len())?;
    out[new_raw as usize..].copy_from_slice(&added);

    // The debug directory's entries give their data's file offsets.
    let debug_rva = u32_at(&out, directories + DIRECTORY_DEBUG * 8).unwrap_or(0);
    let debug_size = u32_at(&out, directories + DIRECTORY_DEBUG * 8 + 4).unwrap_or(0);
    if debug_rva != 0 && shift != 0 {
        if let Some(offset) = rva_to_offset(&sections, debug_rva) {
            let offset = offset + shift as usize;
            for entry in 0..(debug_size as usize / 28) {
                let field = offset + entry * 28 + 24;
                if let Some(pointer) = u32_at(&out, field).filter(|&p| p != 0) {
                    put32(&mut out, field, pointer + shift);
                }
            }
        }
    }
    Some(out)
}

/// .NET programs for tests.
#[cfg(any(test, feature = "testing"))]
pub mod testing {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;

    use super::*;

    /// A program as the C# compiler writes one for any CPU: PE32 for
    /// i386, `.text` (import address table, CLR header, debug directory,
    /// imports, the x86 stub `jmp [_CorExeMain]`) and `.reloc` (the stub's
    /// one relocation), and with `resources` a `.rsrc` as well (then the
    /// headers no longer fit in the file's first 0x200 bytes once widened).
    pub fn csc(flags: u32, dll: bool, resources: bool) -> Vec<u8> {
        let sections: u16 = if resources { 3 } else { 2 };
        let mut f = vec![0u8; 0x200 * (1 + sections as usize)];
        f[0..2].copy_from_slice(b"MZ");
        put32(&mut f, 0x3C, 0x80);
        f[0x80..0x84].copy_from_slice(b"PE\0\0");
        let (coff, opt) = (0x84, 0x98);
        put16(&mut f, coff, 0x14C);
        put16(&mut f, coff + 2, sections);
        put16(&mut f, coff + 16, 0xE0);
        put16(&mut f, coff + 18, if dll { 0x2102 } else { 0x0102 });
        put16(&mut f, opt, 0x10B);
        put32(&mut f, opt + 16, 0x2100);
        put32(&mut f, opt + 20, 0x2000);
        put32(&mut f, opt + 28, 0x40_0000);
        put32(&mut f, opt + 32, 0x2000);
        put32(&mut f, opt + 36, 0x200);
        put32(&mut f, opt + 56, if resources { 0x8000 } else { 0x6000 });
        put32(&mut f, opt + 60, 0x200);
        put16(&mut f, opt + 68, 3);
        put16(&mut f, opt + 70, 0x8540);
        put32(&mut f, opt + 72, 0x10_0000);
        put32(&mut f, opt + 76, 0x1000);
        put32(&mut f, opt + 92, 16);
        let dir = |f: &mut Vec<u8>, index: usize, rva: u32, size: u32| {
            put32(f, opt + 96 + index * 8, rva);
            put32(f, opt + 96 + index * 8 + 4, size);
        };
        dir(&mut f, DIRECTORY_IMPORT, 0x2080, 40);
        dir(&mut f, DIRECTORY_BASERELOC, 0x4000, 12);
        dir(&mut f, DIRECTORY_DEBUG, 0x2050, 28);
        dir(&mut f, DIRECTORY_IAT, 0x2000, 8);
        dir(&mut f, DIRECTORY_CLR, 0x2008, 72);
        let section = |f: &mut Vec<u8>, index: usize, name: &[u8], rva: u32, raw: u32, characteristics: u32| {
            let at = 0x178 + index * 40;
            f[at..at + name.len()].copy_from_slice(name);
            put32(f, at + 8, 0x180);
            put32(f, at + 12, rva);
            put32(f, at + 16, 0x200);
            put32(f, at + 20, raw);
            put32(f, at + 36, characteristics);
        };
        section(&mut f, 0, b".text", 0x2000, 0x200, 0x6000_0020);
        if resources {
            section(&mut f, 1, b".rsrc", 0x4000, 0x400, 0x4000_0040);
            section(&mut f, 2, b".reloc", 0x6000, 0x600, 0x4200_0040);
            dir(&mut f, DIRECTORY_BASERELOC, 0x6000, 12);
            dir(&mut f, 2, 0x4000, 0x100);
            f[0x400..0x404].copy_from_slice(b"RSRC");
        } else {
            section(&mut f, 1, b".reloc", 0x4000, 0x400, 0x4200_0040);
        }
        let text = 0x200;
        put32(&mut f, text, 0x20C0); // the IAT
        put32(&mut f, text + 8, 72); // the CLR header
        put32(&mut f, text + 8 + 16, flags);
        put32(&mut f, text + 0x50 + 12, 2); // CodeView, at file offset 0x380
        put32(&mut f, text + 0x50 + 16, 0x20);
        put32(&mut f, text + 0x50 + 20, 0x2180);
        put32(&mut f, text + 0x50 + 24, 0x380);
        f[0x380..0x384].copy_from_slice(b"RSDS");
        // mscoree.dll's descriptor and the closing one, its lookup table,
        // the hint and name, the DLL's name.
        put32(&mut f, text + 0x80, 0x20A8);
        put32(&mut f, text + 0x80 + 12, 0x20D0);
        put32(&mut f, text + 0x80 + 16, 0x2000);
        put32(&mut f, text + 0xA8, 0x20C0);
        f[text + 0xC2..text + 0xC2 + 11].copy_from_slice(b"_CorExeMain");
        f[text + 0xD0..text + 0xD0 + 11].copy_from_slice(b"mscoree.dll");
        f[text + 0x100..text + 0x106].copy_from_slice(&[0xFF, 0x25, 0x00, 0x20, 0x40, 0x00]);
        f[text + 0x180..text + 0x184].copy_from_slice(b"RSDS");
        // The metadata root, built against the 4.0 runtime.
        put32(&mut f, text + 8 + 8, 0x2110);
        put32(&mut f, text + 8 + 12, 0x40);
        f[text + 0x110..text + 0x114].copy_from_slice(b"BSJB");
        put32(&mut f, text + 0x110 + 12, 12);
        f[text + 0x110 + 16..text + 0x110 + 26].copy_from_slice(b"v4.0.30319");
        f
    }

}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;

    use super::{testing::csc, *};
    use crate::pe::{ImportName, PeImage};

    fn assembly(flags: u32) -> Vec<u8> {
        csc(flags, false, false)
    }

    #[test]
    fn a_program_of_il_only_for_any_cpu_runs_as_a_64_bit_one() {
        assert!(runs_as_x64(&assembly(ILONLY)));
        // Built "prefer 32-bit" or x86: a 32-bit process.
        assert!(!runs_as_x64(&assembly(ILONLY | BIT32_REQUIRED)));
        assert!(!runs_as_x64(&assembly(ILONLY | BIT32_REQUIRED | 0x2_0000)));
        // Mixed mode (C++/CLI) has x86 code.
        assert!(!runs_as_x64(&assembly(0x10)));
        // A DLL is loaded by the runtime, never started.
        assert!(!runs_as_x64(&csc(ILONLY, true, false)));
        // A native program.
        assert!(!runs_as_x64(&crate::pe::testing::pe(false, false, &[("kernel32.dll", &["ExitProcess"])], &[])));
        assert!(as_x64_program(&crate::pe::testing::pe(true, false, &[], &[])).is_none());
    }

    #[test]
    fn its_image_is_pe32_plus_with_the_same_sections_and_mscoree_as_its_entry() {
        let file = assembly(ILONLY);
        let before = PeImage::parse(file.clone()).unwrap();
        assert_eq!(before.imports[0].names, vec![ImportName::ByName("_CorExeMain".into())]);
        let image = PeImage::parse(as_x64_program(&file).unwrap()).expect("a valid PE32+ image");
        assert!(image.is64);
        assert_eq!(image.machine, crate::pe::IMAGE_FILE_MACHINE_AMD64);
        assert_eq!(image.image_base, before.image_base);
        // Every section where it was, with the same bytes, and one more.
        assert_eq!(image.sections.len(), before.sections.len() + 1);
        for (old, new) in before.sections.iter().zip(&image.sections) {
            assert_eq!(new.virtual_address, old.virtual_address);
            let rva = old.virtual_address;
            let at = |image: &PeImage| image.rva_to_offset(rva).unwrap();
            let len = old.raw_size as usize;
            assert_eq!(image.bytes[at(&image)..at(&image) + len], before.bytes[at(&before)..at(&before) + len]);
        }
        // The CLR header (and so the metadata) is still found by RVA, still IL only.
        assert!(image.is_il_only());
        assert_eq!(clr_flags(&image.bytes), Some(ILONLY));
        // One import, mscoree.dll's _CorExeMain, in 8-byte slots.
        assert_eq!(image.imports.len(), 1);
        assert_eq!(image.imports[0].dll, "mscoree.dll");
        assert_eq!(image.imports[0].names, vec![ImportName::ByName("_CorExeMain".into())]);
        let added = image.sections.last().unwrap();
        assert_eq!(&added.name, SECTION_NAME);
        assert_eq!(image.imports[0].first_thunk_rva, added.virtual_address + 0x38);
        // In a section the program cannot write: the runtime refuses an
        // IL-only image whose imports are in a writable one ("The module
        // was expected to contain an assembly manifest").
        let header = u32::from_le_bytes(image.bytes[0x3C..0x40].try_into().unwrap()) as usize;
        let table = header + 24 + 240;
        let characteristics_at = table + (image.sections.len() - 1) * 40 + 36;
        let characteristics = u32::from_le_bytes(image.bytes[characteristics_at..characteristics_at + 4].try_into().unwrap());
        assert_eq!(characteristics, SECTION_CHARACTERISTICS);
        assert_eq!(characteristics & 0x8000_0000, 0, "IMAGE_SCN_MEM_WRITE");
        // The entry point jumps through that slot.
        let entry = image.rva_to_offset(image.entry_rva).unwrap();
        assert_eq!(image.bytes[entry..entry + 2], [0xFF, 0x25]);
        let displacement = i32::from_le_bytes(image.bytes[entry + 2..entry + 6].try_into().unwrap());
        assert_eq!((image.entry_rva as i64 + 6 + displacement as i64) as u32, image.imports[0].first_thunk_rva);
        // Nothing to relocate: the x86 stub never runs.
        assert_eq!(image.relocations, None);
        assert!(image.size_of_image >= added.virtual_address + added.virtual_size);
    }

    #[test]
    fn headers_that_no_longer_fit_move_the_sections_on_in_the_file() {
        // Three sections: the PE32+ headers and a fourth section header
        // pass the first 0x200 bytes, so the file's sections move on (by
        // RVA they stay), and so does the debug data's file offset.
        let file = csc(ILONLY, false, true);
        let image = PeImage::parse(as_x64_program(&file).unwrap()).unwrap();
        assert_eq!(image.size_of_headers, 0x400);
        assert_eq!(image.sections[0].raw_offset, 0x400);
        let at = |rva: u32| image.rva_to_offset(rva).unwrap();
        assert_eq!(&image.bytes[at(0x4000)..at(0x4000) + 4], b"RSRC");
        assert_eq!(clr_flags(&image.bytes), Some(ILONLY));
        let pointer = u32::from_le_bytes(image.bytes[at(0x2050) + 24..at(0x2050) + 28].try_into().unwrap()) as usize;
        assert_eq!(&image.bytes[pointer..pointer + 4], b"RSDS");
        assert_eq!(image.imports[0].dll, "mscoree.dll");
    }
}
