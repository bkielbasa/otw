//! Minimal PE32 and PE32+ reader for the static loader skeleton.
//!
//! Only the pieces needed to map `NOTEPAD.EXE` and build its import table are
//! implemented: DOS/PE headers, section table, and the import directory. The
//! parser never executes the image.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::{collections::HashMap, fmt};

const DOS_HEADER_MIN: usize = 0x40;
const PE_SIGNATURE: &[u8; 4] = b"PE\0\0";
const COFF_HEADER_SIZE: usize = 20;
const SECTION_HEADER_SIZE: usize = 40;
const IMPORT_DESCRIPTOR_SIZE: usize = 20;
/// DLLs a module may import from: Windows sets no limit; this only
/// bounds a table without its closing entry (LibreOffice's mergedlo.dll
/// imports from 81 DLLs, and with a limit of 64 its program was told the
/// DLL "was not found": #482).
const MAX_IMPORT_DESCRIPTORS: usize = 4096;
/// Functions imported from one DLL: as many as 16-bit ordinals number.
const MAX_NAMES_PER_DLL: usize = 0x10000;
/// Exports a DLL may have: as many as 16-bit ordinals number (Qt 6's DLLs
/// export over 10,000 functions each).
const MAX_EXPORTS: usize = 0x10000;
/// The longest name read (C++ names decorated by MSVC reach 4096).
const MAX_STRING_LEN: usize = 4096;

/// Name of one imported function, either by symbol name or by ordinal.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ImportName {
    ByName(String),
    Ordinal(u16),
}

impl ImportName {
    pub fn as_str(&self) -> Option<&str> {
        match self {
            ImportName::ByName(name) => Some(name.as_str()),
            ImportName::Ordinal(_) => None,
        }
    }

    pub fn display(&self) -> String {
        match self {
            ImportName::ByName(name) => name.clone(),
            ImportName::Ordinal(ordinal) => format!("#{ordinal}"),
        }
    }

    /// `ImportName::ByName(name)` for a name in the program's text, made
    /// once and kept: the subsystem calls its own functions by name (a W
    /// function its A function, a wait `WaitForSingleObject`), and a name
    /// copied for each call was a heap allocation, on the bare-metal
    /// kernel a turn at the heap's one lock (#394). Found without a lock:
    /// a table of slots, each set once.
    pub fn named(name: &'static str) -> &'static ImportName {
        use core::sync::atomic::{AtomicPtr, Ordering};
        struct Kept {
            key: &'static str,
            name: ImportName,
        }
        const SLOTS: usize = 4096;
        static TABLE: [AtomicPtr<Kept>; SLOTS] = [const { AtomicPtr::new(core::ptr::null_mut()) }; SLOTS];
        let hash = name.bytes().fold(0xcbf2_9ce4_8422_2325u64, |h, b| (h ^ u64::from(b)).wrapping_mul(0x100_0000_01b3));
        let mut made: *mut Kept = core::ptr::null_mut();
        for probe in 0..SLOTS {
            let slot = &TABLE[(hash as usize).wrapping_add(probe) % SLOTS];
            let mut found = slot.load(Ordering::Acquire);
            if found.is_null() {
                if made.is_null() {
                    made = Box::into_raw(Box::new(Kept { key: name, name: ImportName::ByName(name.to_string()) }));
                }
                match slot.compare_exchange(core::ptr::null_mut(), made, Ordering::AcqRel, Ordering::Acquire) {
                    // Safety: set once, never freed.
                    Ok(_) => return unsafe { &(*made).name },
                    Err(other) => found = other,
                }
            }
            // Safety: a slot's entry, once set, lives for good.
            let kept = unsafe { &*found };
            if kept.key == name {
                if !made.is_null() {
                    // Another thread kept the name first.
                    drop(unsafe { Box::from_raw(made) });
                }
                return &kept.name;
            }
        }
        // Every slot taken (thousands of names): one kept for good anyway.
        if made.is_null() {
            made = Box::into_raw(Box::new(Kept { key: name, name: ImportName::ByName(name.to_string()) }));
        }
        unsafe { &(*made).name }
    }
}

/// Imports from a single DLL.
#[derive(Clone, Debug)]
pub struct DllImport {
    pub dll: String,
    pub names: Vec<ImportName>,
    /// RVA of the IMAGE_IMPORT_BY_NAME lookup table.
    pub original_thunk_rva: u32,
    /// RVA of the IAT slots the loader must patch.
    pub first_thunk_rva: u32,
}

/// A parsed export directory. MFC30.DLL exports by ordinal only, so the
/// address table is the authoritative index even when the name table is empty.
#[derive(Clone, Debug, Default)]
pub struct ExportDirectory {
    pub ordinal_base: u32,
    /// Export address table entries; zero marks an unused ordinal.
    pub addresses: Vec<u32>,
    /// Named exports: name to index into `addresses`.
    pub names: HashMap<String, usize>,
    /// Forwarder strings, keyed by index into `addresses`.
    pub forwarders: HashMap<usize, String>,
    pub rva: u32,
    pub size: u32,
}

impl ExportDirectory {
    pub fn index_for_ordinal(&self, ordinal: u16) -> Option<usize> {
        let index = (ordinal as u32).checked_sub(self.ordinal_base)? as usize;
        (index < self.addresses.len()).then_some(index)
    }

    pub fn rva_for_ordinal(&self, ordinal: u16) -> Option<u32> {
        let rva = self
            .addresses
            .get(self.index_for_ordinal(ordinal)?)?
            .to_owned();
        (rva != 0).then_some(rva)
    }

    pub fn rva_for_name(&self, name: &str) -> Option<u32> {
        let rva = self.addresses.get(*self.names.get(name)?)?.to_owned();
        (rva != 0).then_some(rva)
    }

    pub fn forwarder_for_index(&self, index: usize) -> Option<&str> {
        self.forwarders.get(&index).map(String::as_str)
    }

    pub fn name_for_ordinal(&self, ordinal: u16) -> Option<&str> {
        let index = self.index_for_ordinal(ordinal)?;
        self.names
            .iter()
            .find(|(_, value)| **value == index)
            .map(|(name, _)| name.as_str())
    }
}

/// One mapped PE section.
#[derive(Clone, Debug)]
pub struct Section {
    pub name: [u8; 8],
    pub virtual_size: u32,
    pub virtual_address: u32,
    pub raw_size: u32,
    pub raw_offset: u32,
}

impl Section {
    pub fn name_string(&self) -> String {
        let end = self
            .name
            .iter()
            .position(|b| *b == 0)
            .unwrap_or(self.name.len());
        String::from_utf8_lossy(&self.name[..end]).into_owned()
    }
}

pub const IMAGE_FILE_MACHINE_I386: u16 = 0x014C;
pub const IMAGE_FILE_MACHINE_AMD64: u16 = 0x8664;
pub const IMAGE_FILE_MACHINE_ARM64: u16 = 0xAA64;

/// Architecture of a PE32 or PE32+ image.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PeArch {
    X86,
    X64,
    Arm64,
}

/// IMAGE_DLLCHARACTERISTICS_NX_COMPAT.
pub const NX_COMPAT: u16 = 0x0100;

/// DEP for a process (see [`PeImage::wants_dep`]).
pub fn dep_policy(is64: bool, dll_characteristics: u16) -> bool {
    is64 || dll_characteristics & NX_COMPAT != 0
}

/// DEP for a process under a system policy (`OTW_DEP`, Windows' names):
/// `AlwaysOff`, `AlwaysOn`, `OptOut` (every program), or `OptIn` (the
/// default: [`dep_policy`]).
pub fn dep_for(mode: &str, is64: bool, dll_characteristics: u16) -> bool {
    match mode {
        m if m.eq_ignore_ascii_case("AlwaysOff") => false,
        m if m.eq_ignore_ascii_case("AlwaysOn") || m.eq_ignore_ascii_case("OptOut") => true,
        _ => dep_policy(is64, dll_characteristics),
    }
}

/// The kernel log's line when `program` starts with DEP on. It states a
/// setting, not a fault: a line that read like one ("data cannot run as
/// code") was taken for the reason a program died (#434), when every
/// program with DEP logs it as it starts.
pub fn dep_notice(program: &str) -> String {
    format!("{program}: DEP is on (its data pages may not run as code)")
}

/// The kernel log's line when DEP stopped `program` running data at
/// `address`: the access violation that may end it.
pub fn dep_violation(program: &str, address: u64) -> String {
    format!("DEP: {program} tried to run data at {address:#x} (access violation)")
}

/// The low address a 64-bit program linked without relocations at
/// `preferred` (above 4 GiB) is mapped at too, besides `preferred`: that
/// base cut to 32 bits. OTW reads guest memory through 32-bit addresses,
/// so a pointer into the image handed to the system arrives cut to its
/// low half and still finds the image's bytes there (as the low windows
/// of reservations above 4 GiB do, `win32::vmem`). It must lie in the
/// 64-bit layout's free window, between the separate views' start and
/// the DllMain sentinel, clear of the larger heap. None when it cannot
/// (the program does not load), and for DLLs and other machines (x64
/// programs only).
pub fn high_alias(machine: u16, is_dll: bool, preferred: u64, size_of_image: u32) -> Option<u32> {
    use super::{layout::SENTINEL_BASE, memory::{HEAP64_EXTRA_BASE, HEAP64_EXTRA_SIZE, SEPARATE_BASE}};
    if machine != IMAGE_FILE_MACHINE_AMD64 || is_dll || preferred <= u32::MAX as u64 || preferred & 0xFFFF != 0 {
        return None;
    }
    let low = preferred as u32;
    let end = low as u64 + ((size_of_image as u64 + 0xFFFF) & !0xFFFF);
    let heap = (HEAP64_EXTRA_BASE as u64, HEAP64_EXTRA_BASE as u64 + HEAP64_EXTRA_SIZE as u64);
    let fits = low >= SEPARATE_BASE && end <= SENTINEL_BASE as u64 && (end <= heap.0 || low as u64 >= heap.1);
    (fits && size_of_image != 0).then_some(low)
}

/// Parsed PE32 image. The original bytes are retained so the caller can map
/// sections into emulator memory without re-reading the file. They are
/// shared, not copied: every Firefox process loads its 180 MB xul.dll
/// from the one cached copy of the file.
#[derive(Clone, Debug)]
pub struct PeImage {
    pub bytes: std::sync::Arc<Vec<u8>>,
    pub machine: u16,
    pub image_base: u32,
    pub entry_rva: u32,
    pub size_of_image: u32,
    pub size_of_headers: u32,
    pub sections: Vec<Section>,
    pub imports: Vec<DllImport>,
    pub export_directory: Option<ExportDirectory>,
    /// The base relocation directory (RVA, size), if the image has one.
    pub relocations: Option<(u32, u32)>,
    /// A 64-bit (PE32+) image.
    pub is64: bool,
    /// The base the image was linked for. A 64-bit image linked above 4 GiB
    /// is moved below it (`image_base`) and relocated when mapped.
    pub preferred_base: u64,
}

impl PeImage {
    pub fn parse(bytes: impl Into<std::sync::Arc<Vec<u8>>>) -> Result<Self, PeError> {
        let bytes: std::sync::Arc<Vec<u8>> = bytes.into();
        Self::parse_from(&bytes, bytes.clone())
    }

    /// The image of a file read only where its headers and its export and
    /// import tables are (#1952: Firefox's xul.dll is 174 MB, of which a
    /// start touches a part): its `bytes` are the headers alone, so it is
    /// laid out through the file ([`crate::lazy_pages::ImageSource`]), not
    /// from `bytes`.
    pub fn parse_file(file: &dyn ReadAt) -> Result<Self, PeError> {
        let cached = Cached::new(file);
        let mut image = Self::parse_from(&cached, std::sync::Arc::new(Vec::new()))?;
        let headers = (image.size_of_headers as usize).min(cached.len()).min(MOST_HEADERS);
        let mut bytes = vec![0u8; headers];
        if !cached.copy(0, &mut bytes) {
            return Err(PeError::TruncatedHeader("headers"));
        }
        image.bytes = std::sync::Arc::new(bytes);
        Ok(image)
    }

    fn parse_from(bytes: &dyn Bytes, keep: std::sync::Arc<Vec<u8>>) -> Result<Self, PeError> {
        if bytes.len() < DOS_HEADER_MIN {
            return Err(PeError::TooShort(bytes.len()));
        }

        let pe_offset = read_u32(bytes, 0x3c)? as usize;
        let mut signature = [0u8; 4];
        if !bytes.copy(pe_offset, &mut signature) || &signature != PE_SIGNATURE {
            return Err(PeError::BadPeSignature);
        }

        let coff = pe_offset + 4;
        if coff + COFF_HEADER_SIZE > bytes.len() {
            return Err(PeError::TruncatedHeader("COFF"));
        }

        let machine = read_u16(&bytes, coff)?;
        let section_count = read_u16(&bytes, coff + 2)? as usize;
        let optional_size = read_u16(&bytes, coff + 16)? as usize;
        let optional = coff + COFF_HEADER_SIZE;
        if optional + optional_size > bytes.len() || optional_size < 96 {
            return Err(PeError::TruncatedHeader("optional"));
        }
        let magic = read_u16(&bytes, optional)?;
        let is64 = match magic {
            0x10b => false,
            0x20b => true,
            other => return Err(PeError::UnsupportedOptionalHeader(other)),
        };
        if (matches!(machine, IMAGE_FILE_MACHINE_AMD64 | IMAGE_FILE_MACHINE_ARM64) && !is64)
            || (machine == IMAGE_FILE_MACHINE_I386 && is64)
        {
            return Err(PeError::UnsupportedOptionalHeader(magic));
        }
        // PE32+ widens the image base (and the stack/heap sizes), which moves
        // the data directories 16 bytes on.
        let directories = if is64 { optional + 112 } else { optional + 96 };

        let entry_rva = read_u32(&bytes, optional + 16)?;
        let preferred_base = if is64 {
            read_u32(&bytes, optional + 24)? as u64 | (read_u32(&bytes, optional + 28)? as u64) << 32
        } else {
            read_u32(&bytes, optional + 28)? as u64
        };
        let size_of_image = read_u32(&bytes, optional + 56)?;
        let size_of_headers = read_u32(&bytes, optional + 60)?;
        let directory_count = read_u32(&bytes, directories - 4)? as usize;
        let export_rva = if directory_count >= 1 {
            read_u32(&bytes, directories)?
        } else {
            0
        };
        let export_size = if directory_count >= 1 {
            read_u32(&bytes, directories + 4)?
        } else {
            0
        };
        let import_rva = if directory_count >= 2 {
            read_u32(&bytes, directories + 8)?
        } else {
            0
        };

        let relocations = if directory_count >= 6 {
            let rva = read_u32(&bytes, directories + 5 * 8)?;
            let size = read_u32(&bytes, directories + 5 * 8 + 4)?;
            (rva != 0 && size != 0).then_some((rva, size))
        } else {
            None
        };
        // The emulated address space is 32 bits wide: a 64-bit image linked
        // above it is loaded low, where 32-bit programs go.
        let is_dll = read_u16(&bytes, coff + 18)? & 0x2000 != 0;
        let image_base = match u32::try_from(preferred_base) {
            Ok(base) => base,
            // (So can one with no code: a DLL of resources only, such as the
            // .NET runtime's mscorrc.dll, holds RVAs alone.)
            Err(_) if relocations.is_some() || entry_rva == 0 => {
                if is_dll { 0x1000_0000 } else { 0x0040_0000 }
            }
            // A program linked without relocations (MinGW's, such as VLC's
            // vlc-cache-gen.exe at 0x1_4000_0000) can only run where it was
            // linked: it is mapped there and at the low address that base
            // cut to 32 bits gives (#129; see `high_alias`).
            Err(_) => match high_alias(machine, is_dll, preferred_base, size_of_image) {
                Some(low) => low,
                None => return Err(PeError::UnsupportedOptionalHeader(magic)),
            },
        };

        let section_table = optional + optional_size;
        if section_table
            .checked_add(section_count.saturating_mul(SECTION_HEADER_SIZE))
            .map_or(true, |end| end > bytes.len())
        {
            return Err(PeError::TruncatedHeader("section table"));
        }

        let mut sections = Vec::with_capacity(section_count);
        for index in 0..section_count {
            let base = section_table + index * SECTION_HEADER_SIZE;
            let mut name = [0u8; 8];
            if !bytes.copy(base, &mut name) {
                return Err(PeError::TruncatedHeader("section table"));
            }
            sections.push(Section {
                name,
                virtual_size: read_u32(&bytes, base + 8)?,
                virtual_address: read_u32(&bytes, base + 12)?,
                raw_size: read_u32(&bytes, base + 16)?,
                raw_offset: read_u32(&bytes, base + 20)?,
            });
        }

        let mut image = Self {
            bytes: keep,
            machine,
            image_base,
            entry_rva,
            size_of_image,
            size_of_headers,
            sections,
            imports: Vec::new(),
            export_directory: None,
            relocations,
            is64,
            preferred_base,
        };
        if export_rva != 0 {
            image.export_directory = Some(image.parse_exports(bytes, export_rva, export_size)?);
        }
        if import_rva != 0 {
            image.imports = image.parse_imports(bytes, import_rva)?;
        }
        Ok(image)
    }

    fn parse_exports(&self, bytes: &dyn Bytes, directory_rva: u32, size: u32) -> Result<ExportDirectory, PeError> {
        let len = bytes.len();
        let offset = self
            .offset_within(directory_rva, len)
            .ok_or(PeError::MissingSectionForRva(directory_rva))?;
        let ordinal_base = read_u32(&bytes, offset + 16)?;
        let function_count = read_u32(&bytes, offset + 20)? as usize;
        let name_count = read_u32(&bytes, offset + 24)? as usize;
        let address_table = read_u32(&bytes, offset + 28)?;
        let name_table = read_u32(&bytes, offset + 32)?;
        let ordinal_table = read_u32(&bytes, offset + 36)?;
        if function_count > MAX_EXPORTS || name_count > MAX_EXPORTS {
            return Err(PeError::TooManyExports);
        }

        let address_offset = self
            .offset_within(address_table, len)
            .ok_or(PeError::MissingSectionForRva(address_table))?;
        let mut addresses = Vec::with_capacity(function_count);
        for index in 0..function_count {
            addresses.push(read_u32(&bytes, address_offset + index * 4)?);
        }

        let mut names = HashMap::new();
        if name_count != 0 && name_table != 0 && ordinal_table != 0 {
            let name_offset = self
                .offset_within(name_table, len)
                .ok_or(PeError::MissingSectionForRva(name_table))?;
            let ordinal_offset = self
                .offset_within(ordinal_table, len)
                .ok_or(PeError::MissingSectionForRva(ordinal_table))?;
            for index in 0..name_count {
                let string_rva = read_u32(&bytes, name_offset + index * 4)?;
                let ordinal_index = read_u16(&bytes, ordinal_offset + index * 2)? as usize;
                if ordinal_index >= function_count {
                    return Err(PeError::BadExportOrdinal);
                }
                let string_offset = self
                    .offset_within(string_rva, len)
                    .ok_or(PeError::MissingSectionForRva(string_rva))?;
                names.insert(read_c_string(&bytes, string_offset)?, ordinal_index);
            }
        }

        // An export RVA inside the export directory is a forwarder string,
        // e.g. "NTDLL.RtlAllocateHeap" or "MFC30.#1234".
        let mut forwarders = HashMap::new();
        let directory_end = directory_rva as u64 + size as u64;
        for (index, rva) in addresses.iter().enumerate() {
            if *rva != 0 && (*rva as u64) >= directory_rva as u64 && (*rva as u64) < directory_end {
                let string_offset = self
                    .offset_within(*rva, len)
                    .ok_or(PeError::MissingSectionForRva(*rva))?;
                forwarders.insert(index, read_c_string(&bytes, string_offset)?);
            }
        }

        Ok(ExportDirectory {
            ordinal_base,
            addresses,
            names,
            forwarders,
            rva: directory_rva,
            size,
        })
    }

    pub fn arch(&self) -> Option<PeArch> {
        match (self.machine, self.is64) {
            (IMAGE_FILE_MACHINE_I386, false) => Some(PeArch::X86),
            (IMAGE_FILE_MACHINE_AMD64, true) => Some(PeArch::X64),
            (IMAGE_FILE_MACHINE_ARM64, true) => Some(PeArch::Arm64),
            _ => None,
        }
    }

    pub fn is_arm64(&self) -> bool {
        self.machine == IMAGE_FILE_MACHINE_ARM64 && self.is64
    }

    pub fn entry_va(&self) -> u32 {
        self.image_base.wrapping_add(self.entry_rva)
    }

    /// Where a program linked without relocations above 4 GiB runs: its
    /// preferred base, where it is mapped as well as at `image_base` (the
    /// same memory; see [`high_alias`]). None for every other image, which
    /// is mapped once, at `image_base`.
    pub fn high_base(&self) -> Option<u64> {
        (self.is64
            && self.relocations.is_none()
            && self.entry_rva != 0
            && self.preferred_base > u32::MAX as u64
            && self.image_base as u64 == self.preferred_base & 0xFFFF_FFFF)
            .then_some(self.preferred_base)
    }

    /// Where the image's entry point is: at its preferred base above 4 GiB
    /// for an image mapped there ([`PeImage::high_base`]).
    pub fn start_va(&self) -> u64 {
        self.high_base().unwrap_or(self.image_base as u64) + self.entry_rva as u64
    }

    /// A .NET assembly of IL only (its CLR header has
    /// COMIMAGE_FLAGS_ILONLY): no native code, so a 32-bit one loads in a
    /// 64-bit process too, as Windows' loader allows.
    pub fn is_il_only(&self) -> bool {
        let field = |offset: usize| read_u32(&self.bytes, offset).ok();
        let Some(pe) = field(0x3c) else { return false };
        let optional = pe as usize + 4 + COFF_HEADER_SIZE;
        let directories = optional + if self.is64 { 112 } else { 96 };
        if field(directories - 4).unwrap_or(0) < 15 {
            return false;
        }
        let rva = field(directories + 14 * 8).unwrap_or(0);
        let Some(header) = (rva != 0).then(|| self.rva_to_offset(rva)).flatten() else { return false };
        field(header + 16).is_some_and(|flags| flags & 1 != 0)
    }

    /// Translate an RVA to an offset in the original file bytes.
    pub fn rva_to_offset(&self, rva: u32) -> Option<usize> {
        self.offset_within(rva, self.bytes.len())
    }

    /// `rva_to_offset` in a file `len` bytes long.
    fn offset_within(&self, rva: u32, len: usize) -> Option<usize> {
        if rva < self.size_of_headers {
            return (rva as usize <= len).then_some(rva as usize);
        }
        for section in &self.sections {
            let span = section.virtual_size.max(section.raw_size);
            if rva >= section.virtual_address
                && (rva as u64) < (section.virtual_address as u64) + (span as u64)
            {
                let delta = rva - section.virtual_address;
                if delta >= section.raw_size {
                    return None;
                }
                let offset = (section.raw_offset as u64) + (delta as u64);
                return (offset <= len as u64).then_some(offset as usize);
            }
        }
        None
    }

    /// Whether the image carries an application manifest that names an
    /// execution level (`<requestedExecutionLevel level=... />`): a
    /// program written for User Account Control, which Windows does not
    /// virtualize.
    pub fn requests_execution_level(&self) -> bool {
        self.execution_level().is_some()
    }

    /// The execution level the program's manifest (`RT_MANIFEST` 1) asks for.
    pub fn execution_level(&self) -> Option<super::resources::ExecutionLevel> {
        super::resources::manifest(self).and_then(|text| super::resources::execution_level(&text))
    }

    /// The Windows versions the program's manifest says it supports
    /// (`<supportedOS>`): none without a manifest or a compatibility section.
    pub fn supported_os(&self) -> Vec<super::resources::SupportedOs> {
        super::resources::manifest(self).map(|text| super::resources::supported_os(&text)).unwrap_or_default()
    }

    /// The strings of the program's version resource (name, value).
    pub fn version_strings(&self) -> Vec<(String, String)> {
        super::resources::version_strings(self)
    }

    /// The optional header's Subsystem: 2 a window program, 3 a console
    /// one (0 if unreadable).
    pub fn subsystem(&self) -> u16 {
        let Ok(pe) = read_u32(&self.bytes, 0x3c) else { return 0 };
        let at = pe as usize + 24 + 68;
        self.bytes.get(at..at + 2).map_or(0, |b| u16::from_le_bytes([b[0], b[1]]))
    }

    /// The optional header's SizeOfStackReserve and SizeOfStackCommit
    /// (the linkers' defaults if unreadable).
    pub fn stack_header(&self) -> crate::stack::Header {
        crate::stack::Header::of(&self.bytes).unwrap_or_default()
    }

    /// The optional header's DllCharacteristics (0 if unreadable).
    pub fn dll_characteristics(&self) -> u16 {
        let Ok(pe) = read_u32(&self.bytes, 0x3c) else { return 0 };
        let at = pe as usize + 24 + 70;
        self.bytes.get(at..at + 2).map_or(0, |b| u16::from_le_bytes([b[0], b[1]]))
    }

    /// Whether the file header says IMAGE_FILE_LARGE_ADDRESS_AWARE: a
    /// 32-bit process started from it gets 4 GiB, as under WOW64 (#250).
    pub fn large_address_aware(&self) -> bool {
        let Ok(pe) = read_u32(&self.bytes, 0x3c) else { return false };
        let at = pe as usize + 4 + 18;
        self.bytes.get(at..at + 2).is_some_and(|b| u16::from_le_bytes([b[0], b[1]]) & 0x20 != 0)
    }

    /// Whether data must not run as code in a process started from this
    /// image (DEP), as on Windows with its default policy: always for
    /// 64-bit programs; for 32-bit ones, when the image says it is
    /// compatible (IMAGE_DLLCHARACTERISTICS_NX_COMPAT), since older
    /// programs may run code they made in data (thunks on the stack or
    /// heap).
    pub fn wants_dep(&self) -> bool {
        dep_policy(self.is64, self.dll_characteristics())
    }

    /// Total number of imported functions across all DLLs.
    pub fn import_count(&self) -> usize {
        self.imports.iter().map(|dll| dll.names.len()).sum()
    }

    fn parse_imports(&self, bytes: &dyn Bytes, directory_rva: u32) -> Result<Vec<DllImport>, PeError> {
        let len = bytes.len();
        let mut offset = self
            .offset_within(directory_rva, len)
            .ok_or(PeError::MissingSectionForRva(directory_rva))?;
        let mut result = Vec::new();

        for _ in 0..MAX_IMPORT_DESCRIPTORS {
            if offset + IMPORT_DESCRIPTOR_SIZE > len {
                return Err(PeError::TruncatedImportTable);
            }
            let original_thunk = read_u32(&bytes, offset)?;
            let name_rva = read_u32(&bytes, offset + 12)?;
            let first_thunk = read_u32(&bytes, offset + 16)?;
            if original_thunk == 0 && name_rva == 0 && first_thunk == 0 {
                return Ok(result);
            }

            let name_offset = self
                .offset_within(name_rva, len)
                .ok_or(PeError::MissingSectionForRva(name_rva))?;
            let dll = import_dll_name(read_c_string(&bytes, name_offset)?);
            let thunk_rva = if original_thunk != 0 {
                original_thunk
            } else {
                first_thunk
            };
            let mut thunk_offset = self
                .offset_within(thunk_rva, len)
                .ok_or(PeError::MissingSectionForRva(thunk_rva))?;
            let mut names = Vec::new();

            for _ in 0..MAX_NAMES_PER_DLL {
                // PE32+ lookup entries are 64 bits, the ordinal flag in bit 63.
                let (value, ordinal) = if self.is64 {
                    let high = read_u32(&bytes, thunk_offset + 4)?;
                    let low = read_u32(&bytes, thunk_offset)?;
                    if low == 0 && high == 0 {
                        break;
                    }
                    (low & 0x7FFF_FFFF, high & 0x8000_0000 != 0)
                } else {
                    let value = read_u32(&bytes, thunk_offset)?;
                    (value, value & 0x8000_0000 != 0)
                };
                if value == 0 && !ordinal {
                    break;
                }
                let import = if ordinal {
                    ImportName::Ordinal((value & 0xffff) as u16)
                } else {
                    let hint_name_offset = self
                        .offset_within(value, len)
                        .ok_or(PeError::MissingSectionForRva(value))?;
                    ImportName::ByName(read_c_string(&bytes, hint_name_offset + 2)?)
                };
                names.push(import);
                thunk_offset += if self.is64 { 8 } else { 4 };
            }
            result.push(DllImport {
                dll,
                names,
                original_thunk_rva: thunk_rva,
                first_thunk_rva: first_thunk,
            });
            offset += IMPORT_DESCRIPTOR_SIZE;
        }
        Err(PeError::TooManyImports)
    }
}

/// A file read at offsets, not held whole (#1952): a big DLL or a mapped
/// file on the bare-metal kernel, a list of bytes in the tests.
pub trait ReadAt: Send + Sync {
    /// Its length in bytes.
    fn len(&self) -> u64;
    /// Up to `buffer.len()` bytes from `offset` into `buffer`: how many
    /// (fewer at the end of the file, 0 past it or when it cannot be read).
    fn read_at(&self, offset: u64, buffer: &mut [u8]) -> usize;
}

impl ReadAt for Vec<u8> {
    fn len(&self) -> u64 {
        self.as_slice().len() as u64
    }
    fn read_at(&self, offset: u64, buffer: &mut [u8]) -> usize {
        let start = offset.min(self.as_slice().len() as u64) as usize;
        let n = buffer.len().min(self.as_slice().len() - start);
        buffer[..n].copy_from_slice(&self[start..start + n]);
        n
    }
}

/// The data directory of a .NET assembly's CLR header.
pub const CLR_DIRECTORY: usize = 14;

/// Data directory `index` (RVA, size) as the PE headers at the start of
/// `head` give it: (0, 0) when the image has none there; None when `head`
/// is no PE file's start or too short to tell.
pub fn data_directory(head: &[u8], index: usize) -> Option<(u32, u32)> {
    let pe = read_u32(head, 0x3C).ok()? as usize;
    let mut signature = [0u8; 4];
    if !head.copy(pe, &mut signature) || &signature != PE_SIGNATURE {
        return None;
    }
    let optional = pe + 4 + COFF_HEADER_SIZE;
    let directories = optional + match read_u16(head, optional).ok()? {
        0x10B => 96,
        0x20B => 112,
        _ => return None,
    };
    if read_u32(head, directories - 4).ok()? as usize <= index {
        return Some((0, 0));
    }
    Some((read_u32(head, directories + index * 8).ok()?, read_u32(head, directories + index * 8 + 4).ok()?))
}

/// The most header bytes a file parsed through [`PeImage::parse_file`]
/// keeps (SizeOfHeaders is the file's: a garbage one reads no more).
const MOST_HEADERS: usize = 1 << 20;

/// What the parser reads: a file's bytes held whole, or read in parts.
trait Bytes {
    fn len(&self) -> usize;
    /// `out.len()` bytes from `at`: false if the file has not that many.
    fn copy(&self, at: usize, out: &mut [u8]) -> bool;
    /// The string ending in a zero at `at`, as [`read_c_string`] takes it.
    fn c_string(&self, at: usize) -> Result<String, PeError> {
        let mut text = Vec::new();
        let mut byte = [0u8];
        while text.len() <= MAX_STRING_LEN {
            if !self.copy(at + text.len(), &mut byte) {
                return Err(PeError::MalformedString);
            }
            if byte[0] == 0 {
                if text.is_empty() {
                    return Err(PeError::MalformedString);
                }
                return Ok(String::from_utf8_lossy(&text).into_owned());
            }
            text.push(byte[0]);
        }
        Err(PeError::MalformedString)
    }
}

impl Bytes for [u8] {
    fn len(&self) -> usize {
        <[u8]>::len(self)
    }
    fn copy(&self, at: usize, out: &mut [u8]) -> bool {
        let Some(bytes) = at.checked_add(out.len()).and_then(|end| self.get(at..end)) else { return false };
        out.copy_from_slice(bytes);
        true
    }
    fn c_string(&self, offset: usize) -> Result<String, PeError> {
        if offset >= self.len() {
            return Err(PeError::MalformedString);
        }
        let tail = &self[offset..];
        let end = tail
            .iter()
            .position(|b| *b == 0)
            .ok_or(PeError::MalformedString)?;
        if end == 0 || end > MAX_STRING_LEN {
            return Err(PeError::MalformedString);
        }
        Ok(String::from_utf8_lossy(&tail[..end]).into_owned())
    }
}

impl Bytes for std::sync::Arc<Vec<u8>> {
    fn len(&self) -> usize {
        self.as_slice().len()
    }
    fn copy(&self, at: usize, out: &mut [u8]) -> bool {
        self.as_slice().copy(at, out)
    }
    fn c_string(&self, at: usize) -> Result<String, PeError> {
        self.as_slice().c_string(at)
    }
}

impl<T: Bytes + ?Sized> Bytes for &T {
    fn len(&self) -> usize {
        (**self).len()
    }
    fn copy(&self, at: usize, out: &mut [u8]) -> bool {
        (**self).copy(at, out)
    }
    fn c_string(&self, at: usize) -> Result<String, PeError> {
        (**self).c_string(at)
    }
}

/// A file read through [`ReadAt`] a part ([`Cached::PART`]) at a time,
/// each part read once: what parsing a big DLL's headers and its export
/// and import tables reads of it.
struct Cached<'a> {
    file: &'a dyn ReadAt,
    len: usize,
    parts: core::cell::RefCell<std::collections::BTreeMap<usize, Vec<u8>>>,
}

impl<'a> Cached<'a> {
    const PART: usize = 16 * 1024;

    fn new(file: &'a dyn ReadAt) -> Self {
        Self { file, len: usize::try_from(file.len()).unwrap_or(usize::MAX), parts: Default::default() }
    }
}

impl Bytes for Cached<'_> {
    fn len(&self) -> usize {
        self.len
    }
    fn copy(&self, at: usize, out: &mut [u8]) -> bool {
        if at.checked_add(out.len()).is_none_or(|end| end > self.len) {
            return false;
        }
        let mut parts = self.parts.borrow_mut();
        let mut done = 0;
        while done < out.len() {
            let here = at + done;
            let start = here - here % Self::PART;
            let part = parts.entry(start).or_insert_with(|| {
                let mut part = vec![0u8; Self::PART.min(self.len - start)];
                let n = self.file.read_at(start as u64, &mut part);
                part.truncate(n);
                part
            });
            let within = here - start;
            let n = (out.len() - done).min(part.len().saturating_sub(within));
            if n == 0 {
                return false;
            }
            out[done..done + n].copy_from_slice(&part[within..within + n]);
            done += n;
        }
        true
    }
}

fn read_u16<B: Bytes + ?Sized>(bytes: &B, offset: usize) -> Result<u16, PeError> {
    let mut value = [0u8; 2];
    if !bytes.copy(offset, &mut value) {
        return Err(PeError::TruncatedHeader("u16 read"));
    }
    Ok(u16::from_le_bytes(value))
}

fn read_u32<B: Bytes + ?Sized>(bytes: &B, offset: usize) -> Result<u32, PeError> {
    let mut value = [0u8; 4];
    if !bytes.copy(offset, &mut value) {
        return Err(PeError::TruncatedHeader("u32 read"));
    }
    Ok(u32::from_le_bytes(value))
}

/// The DLL an import descriptor names: one named without an extension
/// (`KERNEL32`, as WinSCP's C++Builder shell extension DragExt64.dll
/// imports it, #1956) is that name's `.dll`, as Windows' loader and
/// LoadLibrary append the default extension.
fn import_dll_name(name: String) -> String {
    let file = name.rsplit(['\\', '/']).next().unwrap_or(&name);
    if name.is_empty() || file.contains('.') {
        return name;
    }
    name + ".dll"
}

fn read_c_string<B: Bytes + ?Sized>(bytes: &B, offset: usize) -> Result<String, PeError> {
    bytes.c_string(offset)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PeError {
    TooShort(usize),
    BadPeSignature,
    UnsupportedOptionalHeader(u16),
    TruncatedHeader(&'static str),
    MissingSectionForRva(u32),
    TruncatedImportTable,
    MalformedString,
    TooManyImports,
    TooManyExports,
    BadExportOrdinal,
}

impl fmt::Display for PeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            PeError::TooShort(len) => write!(f, "PE image is only {len} bytes"),
            PeError::BadPeSignature => write!(f, "missing PE\\0\\0 signature"),
            PeError::UnsupportedOptionalHeader(magic) => {
                write!(
                    f,
                    "unsupported optional-header magic 0x{magic:04x} (need PE32 or a relocatable PE32+)"
                )
            }
            PeError::TruncatedHeader(part) => write!(f, "truncated {part} header"),
            PeError::MissingSectionForRva(rva) => write!(f, "RVA 0x{rva:08x} is not mapped"),
            PeError::TruncatedImportTable => write!(f, "truncated import descriptor table"),
            PeError::MalformedString => write!(f, "malformed import name string"),
            PeError::TooManyImports => write!(f, "import descriptor limit exceeded"),
            PeError::TooManyExports => write!(f, "export table limit exceeded"),
            PeError::BadExportOrdinal => write!(f, "export name ordinal is out of range"),
        }
    }
}

impl std::error::Error for PeError {}


#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::*;

    #[test]
    fn a_name_the_subsystem_calls_by_is_made_once() {
        // #394: the subsystem's calls of its own functions by name made
        // the name anew on the heap every time.
        let first = ImportName::named("WaitForSingleObject");
        assert_eq!(first, &ImportName::ByName("WaitForSingleObject".into()));
        let (again, made) = crate::sized::TestHeap::counted(|| ImportName::named("WaitForSingleObject"));
        assert!(core::ptr::eq(first, again));
        assert_eq!(made, 0);
        // Another name is another entry, from many threads at once too.
        let names: Vec<&'static str> = (0..64).map(|i| &*Box::leak(format!("Name{i}").into_boxed_str())).collect();
        let found: Vec<Vec<usize>> = std::thread::scope(|scope| {
            let workers: Vec<_> = (0..4).map(|_| scope.spawn(|| names.iter().map(|&n| ImportName::named(n) as *const ImportName as usize).collect())).collect();
            workers.into_iter().map(|w| w.join().unwrap()).collect()
        });
        assert!(found.windows(2).all(|w| w[0] == w[1]), "every thread finds the same entries");
        for (&name, &at) in names.iter().zip(&found[0]) {
            assert_eq!(unsafe { &*(at as *const ImportName) }.as_str(), Some(name));
        }
    }

    fn image(is64: bool, characteristics: u16) -> PeImage {
        let mut bytes = vec![0u8; 0x200];
        bytes[0x3c..0x40].copy_from_slice(&0x80u32.to_le_bytes());
        bytes[0x80 + 24 + 70..0x80 + 24 + 72].copy_from_slice(&characteristics.to_le_bytes());
        PeImage {
            bytes: bytes.into(),
            machine: if is64 { 0x8664 } else { 0x14c },
            image_base: 0x40_0000,
            entry_rva: 0,
            size_of_image: 0x1000,
            size_of_headers: 0x200,
            sections: Vec::new(),
            imports: Vec::new(),
            export_directory: None,
            relocations: None,
            is64,
            preferred_base: 0x40_0000,
        }
    }

    /// A PE32 DLL whose only section holds an export directory of `count`
    /// functions, each with a name `length` characters long.
    fn dll_with_exports(count: usize, length: usize) -> Vec<u8> {
        let mut file = vec![0u8; 0x200];
        file[0..2].copy_from_slice(b"MZ");
        file[0x3c..0x40].copy_from_slice(&0x40u32.to_le_bytes());
        file[0x40..0x44].copy_from_slice(b"PE\0\0");
        let put16 = |f: &mut Vec<u8>, at: usize, v: u16| f[at..at + 2].copy_from_slice(&v.to_le_bytes());
        let put32 = |f: &mut Vec<u8>, at: usize, v: u32| f[at..at + 4].copy_from_slice(&v.to_le_bytes());
        put16(&mut file, 0x44, 0x14c);
        put16(&mut file, 0x46, 1);
        put16(&mut file, 0x54, 0xE0);
        put16(&mut file, 0x56, 0x2102);
        let optional = 0x58;
        put16(&mut file, optional, 0x10b);
        put32(&mut file, optional + 28, 0x1000_0000);
        put32(&mut file, optional + 60, 0x200);
        put32(&mut file, optional + 92, 16);
        // The export directory at RVA 0x1000: header, addresses, name
        // pointers, ordinals, then the names.
        let (addresses, names, ordinals) = (0x1000 + 40, 0x1000 + 40 + 4 * count, 0x1000 + 40 + 8 * count);
        let strings = ordinals + 2 * count;
        let mut data = vec![0u8; strings - 0x1000];
        let mut text = Vec::new();
        put32(&mut data, 16, 1);
        put32(&mut data, 20, count as u32);
        put32(&mut data, 24, count as u32);
        put32(&mut data, 28, addresses as u32);
        put32(&mut data, 32, names as u32);
        put32(&mut data, 36, ordinals as u32);
        for i in 0..count {
            put32(&mut data, addresses - 0x1000 + 4 * i, 0x0800_0000 + i as u32);
            put32(&mut data, names - 0x1000 + 4 * i, (strings + text.len()) as u32);
            put16(&mut data, ordinals - 0x1000 + 2 * i, i as u16);
            let name = format!("{i:0>length$}");
            text.extend_from_slice(name.as_bytes());
            text.push(0);
        }
        data.extend(text);
        let size = data.len() as u32;
        put32(&mut file, optional + 96, 0x1000);
        put32(&mut file, optional + 100, size);
        put32(&mut file, optional + 56, 0x1000 + size.next_multiple_of(0x1000));
        let section = optional + 0xE0;
        file[section..section + 6].copy_from_slice(b".edata");
        put32(&mut file, section + 8, size);
        put32(&mut file, section + 12, 0x1000);
        put32(&mut file, section + 16, size);
        put32(&mut file, section + 20, 0x200);
        file.extend(data);
        file
    }

    #[test]
    fn a_dll_importing_from_81_dlls_loads() {
        // #482: LibreOffice's mergedlo.dll imports from 81 DLLs.
        let names: Vec<String> = (0..81).map(|i| format!("dll{i}.dll")).collect();
        let imports: Vec<(&str, &[&str])> = names.iter().map(|name| (name.as_str(), &["f"][..])).collect();
        let image = PeImage::parse(testing::pe(true, true, &imports, &[])).expect("parsed");
        assert_eq!(image.imports.len(), 81);
        assert_eq!(image.imports[80].dll, "dll80.dll");
    }

    #[test]
    fn an_import_of_a_dll_named_without_extension_is_of_its_dll() {
        // #1956: WinSCP's DragExt64.dll imports from "KERNEL32"; its
        // HeapAlloc, TlsAlloc and the rest were functions of no DLL OTW
        // knew.
        for is64 in [true, false] {
            let imports: &[(&str, &[&str])] = &[("KERNEL32", &["HeapAlloc"]), ("user32.dll", &["f"]), ("my.lib", &["g"])];
            let image = PeImage::parse(testing::pe(is64, true, imports, &[])).expect("parsed");
            let dlls: Vec<&str> = image.imports.iter().map(|i| i.dll.as_str()).collect();
            assert_eq!(dlls, ["KERNEL32.dll", "user32.dll", "my.lib"]);
        }
        assert_eq!(import_dll_name(String::new()), "");
        assert_eq!(import_dll_name("C:\\v1.0\\Lib".into()), "C:\\v1.0\\Lib.dll");
    }

    #[test]
    fn a_dll_with_qt_sized_export_tables_loads() {
        // Qt6Gui.dll exports 10,168 functions, some with names hundreds of
        // characters long; Qt 6 programs ran with every Qt import missing.
        let dll = PeImage::parse(dll_with_exports(10_168, 600)).expect("parsed");
        let exports = dll.export_directory.as_ref().unwrap();
        assert_eq!(exports.addresses.len(), 10_168);
        assert_eq!(exports.addresses[10_167], 0x0800_0000 + 10_167);
        assert_eq!(exports.names.len(), 10_168);
    }

    #[test]
    fn large_address_awareness_is_read_from_the_file_header() {
        let mut aware = image(false, 0);
        // 32-bit Firefox: EXECUTABLE_IMAGE | LARGE_ADDRESS_AWARE | 32BIT_MACHINE.
        std::sync::Arc::make_mut(&mut aware.bytes)[0x80 + 22..0x80 + 24].copy_from_slice(&0x0122u16.to_le_bytes());
        assert!(aware.large_address_aware());
        let mut plain = image(false, 0);
        std::sync::Arc::make_mut(&mut plain.bytes)[0x80 + 22..0x80 + 24].copy_from_slice(&0x0102u16.to_le_bytes());
        assert!(!plain.large_address_aware());
    }

    #[test]
    fn data_never_runs_in_64_bit_programs_and_in_32_bit_ones_that_say_so() {
        // Firefox, Notepad++ 8: NX_COMPAT | DYNAMIC_BASE | TERMINAL_SERVER_AWARE.
        assert_eq!(image(false, 0x8140).dll_characteristics(), 0x8140);
        assert!(image(false, 0x8140).wants_dep());
        assert!(image(true, 0).wants_dep());
        // Windows 95 programs: no flags.
        assert!(!image(false, 0).wants_dep());
        assert!(!image(false, 0x8000).wants_dep());
        // A header cut short.
        let mut short = image(false, 0x100);
        std::sync::Arc::make_mut(&mut short.bytes).truncate(0x90);
        assert_eq!(short.dll_characteristics(), 0);
    }

    #[test]
    fn a_64_bit_dll_of_resources_only_needs_no_relocations_to_load_low() {
        // The .NET runtime's mscorrc.dll: linked above 4 GiB, no
        // relocations, no code.
        let mut file = testing::pe(true, true, &[], &[]);
        file[0x58 + 28..0x58 + 32].copy_from_slice(&1u32.to_le_bytes());
        let image = PeImage::parse(file.clone()).expect("nothing to relocate");
        assert!(image.preferred_base > u32::MAX as u64);
        assert!(image.image_base < 0x8000_0000);
        // With code to run (an entry point) it would need them.
        file[0x58 + 16..0x58 + 20].copy_from_slice(&0x1000u32.to_le_bytes());
        assert!(PeImage::parse(file).is_err());
    }

    /// A 64-bit program (or DLL) with code, linked at `base`, with no
    /// relocations (MinGW's `IMAGE_FILE_RELOCS_STRIPPED`).
    fn unrelocatable(dll: bool, base: u64) -> Vec<u8> {
        let mut file = testing::pe(true, dll, &[], &[]);
        file[0x58 + 24..0x58 + 32].copy_from_slice(&base.to_le_bytes());
        file[0x58 + 16..0x58 + 20].copy_from_slice(&0x1000u32.to_le_bytes());
        file
    }

    #[test]
    fn a_64_bit_program_without_relocations_runs_at_its_base_above_4_gib() {
        // #129: VLC's vlc-cache-gen.exe (MinGW), ImageBase 0x1_4000_0000
        // and no .reloc: mapped there, and at 0x4000_0000 for the system.
        let image = PeImage::parse(unrelocatable(false, 0x1_4000_0000)).expect("it loads");
        assert_eq!(image.relocations, None);
        assert_eq!(image.image_base, 0x4000_0000, "the low view: the base cut to 32 bits");
        assert_eq!(image.high_base(), Some(0x1_4000_0000));
        assert_eq!(image.start_va(), 0x1_4000_1000, "it starts where it was linked");
        assert_eq!(image.entry_va(), 0x4000_1000);
        // Mapped as linked: nothing moved, the header keeps its base.
        let memory = crate::loader::map_image("vlc-cache-gen.exe", &image).unwrap();
        assert_eq!(&memory[0x58 + 24..0x58 + 32], &0x1_4000_0000u64.to_le_bytes());
        let loaded = crate::loader::load(vec![("vlc-cache-gen.exe".into(), image)], &crate::syscall::GenuineFirst).unwrap();
        assert_eq!(loaded.modules[0].image.image_base, 0x4000_0000, "the loader keeps it there");

        // Relocatable programs and those with nothing to run load low, once.
        let relocatable = PeImage::parse(testing::pe(true, false, &[], &[])).unwrap();
        assert_eq!(relocatable.high_base(), None);
        assert_eq!(relocatable.start_va(), relocatable.entry_va() as u64);

        // A DLL without relocations still does not load (none is known).
        assert!(PeImage::parse(unrelocatable(true, 0x1_8000_0000)).is_err());
    }

    #[test]
    fn the_low_view_of_a_program_mapped_above_4_gib_must_fit_the_64_bit_layout() {
        const X64: u16 = IMAGE_FILE_MACHINE_AMD64;
        assert_eq!(high_alias(X64, false, 0x1_4000_0000, 0x5_C000), Some(0x4000_0000));
        assert_eq!(high_alias(X64, false, 0x1_2000_0000, 0x1000), Some(0x2000_0000));
        // On the larger heap (0x5000_0000), or reaching it.
        assert_eq!(high_alias(X64, false, 0x1_5000_0000, 0x1000), None);
        assert_eq!(high_alias(X64, false, 0x1_4000_0000, 0x1000_0001), None);
        // Low (stack, heap, the DLLs' window), at 0, or up at the
        // sentinel, the thread blocks and NTDLL.
        assert_eq!(high_alias(X64, false, 0x4_0000_0000, 0x1000), None);
        assert_eq!(high_alias(X64, false, 0x1_0040_0000, 0x1000), None);
        assert_eq!(high_alias(X64, false, 0x1_6FFF_0000, 0x1000), None);
        assert_eq!(high_alias(X64, false, 0x1_FFF0_0000, 0x1000), None);
        // Not on a 64 KiB boundary; a DLL; ARM64; below 4 GiB.
        assert_eq!(high_alias(X64, false, 0x1_4000_1000, 0x1000), None);
        assert_eq!(high_alias(X64, true, 0x1_4000_0000, 0x1000), None);
        assert_eq!(high_alias(IMAGE_FILE_MACHINE_ARM64, false, 0x1_4000_0000, 0x1000), None);
        assert_eq!(high_alias(X64, false, 0x4000_0000, 0x1000), None);
    }

    #[test]
    fn il_only_assemblies_are_told_from_mixed_and_native_images() {
        let native = PeImage::parse(testing::pe(false, true, &[], &[])).unwrap();
        assert!(!native.is_il_only());
        let assembly = PeImage::parse(testing::with_clr_header(testing::pe(false, true, &[], &[]), 1)).unwrap();
        assert!(assembly.is_il_only());
        // C++/CLI (mixed): a CLR header without COMIMAGE_FLAGS_ILONLY.
        let mixed = PeImage::parse(testing::with_clr_header(testing::pe(false, true, &[], &[]), 0x10)).unwrap();
        assert!(!mixed.is_il_only());
    }

    #[test]
    fn the_system_policy_can_turn_dep_on_or_off_for_every_program() {
        assert!(!dep_for("", false, 0));
        assert!(dep_for("", false, NX_COMPAT));
        assert!(dep_for("optin", true, 0));
        assert!(dep_for("OptOut", false, 0));
        assert!(dep_for("AlwaysOn", false, 0));
        assert!(!dep_for("AlwaysOff", true, NX_COMPAT));
    }

    /// #434: the line every program with DEP logs as it starts read like a
    /// fault ("data cannot run as code (DEP)") and was blamed for a
    /// NotepadNext that had just handed over to the first copy and exited
    /// 0. It states the setting; a real violation names the address.
    #[test]
    fn the_dep_start_line_states_a_setting_and_a_violation_names_the_address() {
        let notice = dep_notice("C:\\NotepadNext.exe");
        assert!(notice.starts_with("C:\\NotepadNext.exe: DEP is on"), "{notice}");
        for alarming in ["cannot", "tried", "violation", "fault"] {
            assert!(!notice.contains(alarming), "{notice}");
        }
        let violation = dep_violation("NotepadNext.exe", 0x7_0000_1234);
        assert_eq!(violation, "DEP: NotepadNext.exe tried to run data at 0x700001234 (access violation)");
        assert_ne!(dep_notice("a.exe"), dep_violation("a.exe", 0));
    }
}

/// Small PE files for tests: a DLL (or program) with the imports and
/// exports a test needs, and nothing else.
#[cfg(any(test, feature = "testing"))]
pub mod testing {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;

    /// A 32-bit `pe` file made a .NET assembly: a CLR header (in the
    /// headers' spare room) with these COMIMAGE_FLAGS, and an entry point.
    pub fn with_clr_header(mut file: Vec<u8>, flags: u32) -> Vec<u8> {
        const HEADER: usize = 0x180;
        let directory = 0x58 + 96 + 14 * 8;
        file[directory..directory + 4].copy_from_slice(&(HEADER as u32).to_le_bytes());
        file[directory + 4..directory + 8].copy_from_slice(&72u32.to_le_bytes());
        file[HEADER..HEADER + 4].copy_from_slice(&72u32.to_le_bytes());
        file[HEADER + 16..HEADER + 20].copy_from_slice(&flags.to_le_bytes());
        file[0x58 + 16..0x58 + 20].copy_from_slice(&0x1000u32.to_le_bytes());
        file
    }

    /// A PE file (64-bit or 32-bit) importing `imports` (DLL, functions)
    /// and exporting `exports` by name. `dll`: a DLL, else a program. An
    /// export `NAME=DLL.TARGET` is a forwarder to `DLL.TARGET`. Ordinals
    /// count from 1 in the names' sorted order.
    pub fn pe(is64: bool, dll: bool, imports: &[(&str, &[&str])], exports: &[&str]) -> Vec<u8> {
        pe_for_machine(
            if is64 { super::IMAGE_FILE_MACHINE_AMD64 } else { super::IMAGE_FILE_MACHINE_I386 },
            is64,
            dll,
            imports,
            exports,
        )
    }

    pub fn pe_for_machine(machine: u16, is64: bool, dll: bool, imports: &[(&str, &[&str])], exports: &[&str]) -> Vec<u8> {
        const SECTION_RVA: u32 = 0x1000;
        const RAW: usize = 0x200;
        let mut data: Vec<u8> = vec![0xC3; 16]; // the exported functions: `ret`
        let rva = |data: &Vec<u8>| SECTION_RVA + data.len() as u32;
        let align = |data: &mut Vec<u8>| data.resize((data.len() + 7) & !7, 0);
        let put32 = |data: &mut Vec<u8>, at: usize, value: u32| data[at..at + 4].copy_from_slice(&value.to_le_bytes());

        // Exports: the directory, its tables, the names.
        let mut export = (0, 0);
        if !exports.is_empty() {
            let mut sorted: Vec<&str> = exports.to_vec();
            sorted.sort_unstable_by_key(|export| export.split('=').next());
            align(&mut data);
            let directory = data.len();
            data.resize(directory + 40, 0);
            let functions = rva(&data);
            let functions_at = data.len();
            for _ in &sorted {
                data.extend_from_slice(&SECTION_RVA.to_le_bytes());
            }
            let names = rva(&data);
            let names_at = data.len();
            data.resize(names_at + sorted.len() * 4, 0);
            let ordinals = rva(&data);
            for index in 0..sorted.len() {
                data.extend_from_slice(&(index as u16).to_le_bytes());
            }
            let module_name = rva(&data);
            data.extend_from_slice(b"TEST.dll\0");
            for (index, export) in sorted.iter().enumerate() {
                let (name, forward) = export.split_once('=').map_or((*export, None), |(name, to)| (name, Some(to)));
                let at = rva(&data);
                put32(&mut data, names_at + index * 4, at);
                data.extend_from_slice(name.as_bytes());
                data.push(0);
                // A forwarder's function is its text, inside the directory.
                if let Some(forward) = forward {
                    let text = rva(&data);
                    put32(&mut data, functions_at + index * 4, text);
                    data.extend_from_slice(forward.as_bytes());
                    data.push(0);
                }
            }
            put32(&mut data, directory + 12, module_name);
            put32(&mut data, directory + 16, 1);
            put32(&mut data, directory + 20, sorted.len() as u32);
            put32(&mut data, directory + 24, sorted.len() as u32);
            put32(&mut data, directory + 28, functions);
            put32(&mut data, directory + 32, names);
            put32(&mut data, directory + 36, ordinals);
            // The functions themselves lie before the directory: not
            // forwarders.
            export = (SECTION_RVA + directory as u32, rva(&data) - (SECTION_RVA + directory as u32));
        }

        // Imports: the descriptors, then each DLL's lookup table, address
        // table, hint/name entries and name.
        let mut import_rva = 0;
        if !imports.is_empty() {
            align(&mut data);
            let descriptors = data.len();
            import_rva = rva(&data);
            data.resize(descriptors + (imports.len() + 1) * 20, 0);
            let slot = if is64 { 8 } else { 4 };
            for (index, (dll, names)) in imports.iter().enumerate() {
                let mut hints = Vec::new();
                for name in names.iter() {
                    align(&mut data);
                    hints.push(rva(&data));
                    data.extend_from_slice(&[0, 0]);
                    data.extend_from_slice(name.as_bytes());
                    data.push(0);
                }
                align(&mut data);
                let dll_name = rva(&data);
                data.extend_from_slice(dll.as_bytes());
                data.push(0);
                let mut tables = [0u32; 2];
                for table in &mut tables {
                    align(&mut data);
                    *table = rva(&data);
                    for hint in &hints {
                        data.extend_from_slice(&(*hint as u64).to_le_bytes()[..slot]);
                    }
                    data.extend_from_slice(&vec![0; slot]);
                }
                let at = descriptors + index * 20;
                put32(&mut data, at, tables[0]);
                put32(&mut data, at + 12, dll_name);
                put32(&mut data, at + 16, tables[1]);
            }
        }

        let raw_size = (data.len() + 0x1FF) & !0x1FF;
        data.resize(raw_size, 0);
        let mut file = vec![0u8; RAW];
        let put16 = |file: &mut Vec<u8>, at: usize, value: u16| file[at..at + 2].copy_from_slice(&value.to_le_bytes());
        file[0..2].copy_from_slice(b"MZ");
        put32(&mut file, 0x3C, 0x40);
        file[0x40..0x44].copy_from_slice(b"PE\0\0");
        let optional_size = if is64 { 0xF0 } else { 0xE0 };
        put16(&mut file, 0x44, machine);
        put16(&mut file, 0x46, 1);
        put16(&mut file, 0x54, optional_size);
        put16(&mut file, 0x56, if dll { 0x2022 } else { 0x0022 });
        let o = 0x58;
        put16(&mut file, o, if is64 { 0x20B } else { 0x10B });
        if is64 {
            put32(&mut file, o + 24, if dll { 0x1800_0000 } else { 0x40_0000 });
        } else {
            put32(&mut file, o + 28, if dll { 0x1000_0000 } else { 0x40_0000 });
        }
        put32(&mut file, o + 32, 0x1000);
        put32(&mut file, o + 36, 0x200);
        put16(&mut file, o + 40, 6);
        put16(&mut file, o + 48, 6);
        put32(&mut file, o + 56, SECTION_RVA + ((raw_size as u32 + 0xFFF) & !0xFFF));
        put32(&mut file, o + 60, RAW as u32);
        put16(&mut file, o + 68, 2);
        let directories = if is64 { o + 112 } else { o + 96 };
        put32(&mut file, directories - 4, 16);
        put32(&mut file, directories, export.0);
        put32(&mut file, directories + 4, export.1);
        put32(&mut file, directories + 8, import_rva);
        put32(&mut file, directories + 12, if import_rva != 0 { (imports.len() as u32 + 1) * 20 } else { 0 });
        let section = o + optional_size as usize;
        file[section..section + 8].copy_from_slice(b".data\0\0\0");
        put32(&mut file, section + 8, raw_size as u32);
        put32(&mut file, section + 12, SECTION_RVA);
        put32(&mut file, section + 16, raw_size as u32);
        put32(&mut file, section + 20, RAW as u32);
        put32(&mut file, section + 36, 0xE000_0060);
        file.extend_from_slice(&data);
        file
    }

    #[test]
    fn test_files_parse_with_their_imports_and_exports() {
        for is64 in [false, true] {
            let bytes = pe(is64, true, &[("MSVCP140.dll", &["?a@@YAXXZ", "b"]), ("KERNEL32.dll", &["Sleep"])], &["one", "two"]);
            let image = super::PeImage::parse(bytes).unwrap();
            assert_eq!(image.is64, is64);
            assert_eq!(image.imports.len(), 2);
            assert_eq!(image.imports[0].dll, "MSVCP140.dll");
            assert_eq!(image.imports[0].names, [super::ImportName::ByName("?a@@YAXXZ".into()), super::ImportName::ByName("b".into())]);
            let exports = image.export_directory.as_ref().unwrap();
            assert!(exports.rva_for_name("one").is_some() && exports.rva_for_name("two").is_some());
            assert!(exports.forwarder_for_index(0).is_none());
            // `NAME=DLL.TARGET`: a forwarder, in the names' sorted order.
            let image = super::PeImage::parse(pe(is64, true, &[], &["zed", "Alloc=NTDLL.RtlAllocateHeap"])).unwrap();
            let exports = image.export_directory.as_ref().unwrap();
            assert_eq!(exports.forwarder_for_index(0).as_deref(), Some("NTDLL.RtlAllocateHeap"));
            assert!(exports.forwarder_for_index(1).is_none() && exports.rva_for_name("zed").is_some());
        }
    }

    #[test]
    fn arm64_pe32_plus_parses_and_rejects_pe32_optional_header() {
        let arm64 = pe_for_machine(
            super::IMAGE_FILE_MACHINE_ARM64,
            true,
            false,
            &[("KERNEL32.dll", &["ExitProcess"])],
            &[],
        );
        let parsed = super::PeImage::parse(arm64).unwrap();
        assert_eq!(parsed.machine, super::IMAGE_FILE_MACHINE_ARM64);
        assert!(parsed.is64);
        assert!(parsed.is_arm64());
        assert_eq!(parsed.arch(), Some(super::PeArch::Arm64));

        let x64 = pe(true, false, &[], &[]);
        let parsed_x64 = super::PeImage::parse(x64).unwrap();
        assert!(!parsed_x64.is_arm64());
        assert_eq!(parsed_x64.arch(), Some(super::PeArch::X64));

        let x86 = pe(false, false, &[], &[]);
        let parsed_x86 = super::PeImage::parse(x86).unwrap();
        assert!(!parsed_x86.is_arm64());
        assert_eq!(parsed_x86.arch(), Some(super::PeArch::X86));

        let bad_arm64_pe32 = pe_for_machine(
            super::IMAGE_FILE_MACHINE_ARM64,
            false,
            false,
            &[],
            &[],
        );
        assert_eq!(
            super::PeImage::parse(bad_arm64_pe32).unwrap_err(),
            super::PeError::UnsupportedOptionalHeader(0x10B)
        );
    }
}
