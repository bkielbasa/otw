//! The processor as Windows describes it to programs (#1339, #1345): an ARM64 machine's identity from its system registers and its firmware's SMBIOS table, the processor features each kind of program is told of, and how they sit in KUSER_SHARED_DATA.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

/// An ARM64 processor's identification registers as a program reads them
/// (the aarch64 kernel's answers to `mrs` at EL0, which leave out what it
/// does not enable, such as SVE), and its cache type register.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ArmRegisters {
    pub midr: u64,
    pub pfr0: u64,
    pub pfr1: u64,
    pub isar0: u64,
    pub isar1: u64,
    pub mmfr0: u64,
    pub mmfr1: u64,
    pub mmfr2: u64,
    pub ctr: u64,
}

impl ArmRegisters {
    /// The part number (MIDR_EL1[15:4]): SYSTEM_INFO's wProcessorLevel
    /// and PROCESSOR_LEVEL (3460 for a Neoverse V3's 0xD84).
    pub fn level(&self) -> u16 {
        (self.midr >> 4 & 0xFFF) as u16
    }

    /// The variant and revision (MIDR_EL1[23:20], [3:0]) as
    /// wProcessorRevision and PROCESSOR_REVISION say them.
    pub fn revision(&self) -> u16 {
        ((self.midr >> 20 & 0xF) << 8 | self.midr & 0xF) as u16
    }

    /// The CentralProcessor key's `Identifier`: "ARMv8 (64-bit) Family 8
    /// Model D84 Revision   1".
    pub fn identifier(&self) -> String {
        format!("ARMv8 (64-bit) Family 8 Model {:X} Revision {:>3}", self.level(), self.midr & 0xF)
    }

    /// The CentralProcessor key's `CP xxxx` values: each register by its
    /// encoding (op0[0], op1, CRn, CRm, op2 as `mrs` names it), in the
    /// order Windows lists them. The debug and auxiliary feature registers
    /// (4028-402D) are 0, as OTW's kernel answers a program's `mrs` of
    /// them (Windows on ARM shows ID_AA64DFR0_EL1's value). Windows adds SCTLR_EL1, ACTLR_EL1,
    /// TTBR0_EL1 and MAIR_EL1 (4080, 4081, 4100, 4510): its own kernel's
    /// settings, which OTW's kernel has no counterpart of for a program.
    pub fn cp_values(&self) -> [(u16, u64); 13] {
        [
            (0x4020, self.pfr0),
            (0x4021, self.pfr1),
            (0x4028, 0),
            (0x4029, 0),
            (0x402C, 0),
            (0x402D, 0),
            (0x4030, self.isar0),
            (0x4031, self.isar1),
            (0x4038, self.mmfr0),
            (0x4039, self.mmfr1),
            (0x403A, self.mmfr2),
            (0x4000, self.midr),
            (0x5801, self.ctr),
        ]
    }

    /// The processor features an ARM64 program is told of
    /// (IsProcessorFeaturePresent), as a mask of `PF_*` numbers, from its
    /// ID registers' fields. SVE's are never there: OTW does not enable
    /// it, and the registers a program reads say so.
    pub fn features(&self) -> u128 {
        let field = |register: u64, at: u32| (register >> at & 0xF) as u8;
        let (pfr0, isar0, isar1) = (self.pfr0, self.isar0, self.isar1);
        let mut set: u128 = 0;
        let mut add = |feature: u32, present: bool| {
            if present {
                set |= 1 << feature;
            }
        };
        // What every ARMv8-A processor has, and `__fastfail`'s brk #0xF003.
        add(PF_COMPARE_EXCHANGE_DOUBLE, true);
        add(23, true); // PF_FASTFAIL_AVAILABLE
        add(24, true); // PF_ARM_DIVIDE_INSTRUCTION_AVAILABLE
        add(25, true); // PF_ARM_64BIT_LOADSTORE_ATOMIC
        add(29, true); // PF_ARM_V8_INSTRUCTIONS_AVAILABLE
        let fp = field(pfr0, 16) != 0xF;
        add(18, fp); // PF_ARM_VFP_32_REGISTERS_AVAILABLE
        add(19, field(pfr0, 20) != 0xF); // PF_ARM_NEON_INSTRUCTIONS_AVAILABLE
        add(27, fp); // PF_ARM_FMAC_INSTRUCTIONS_AVAILABLE
        // AES, SHA1 and SHA2.
        add(30, field(isar0, 4) != 0 && field(isar0, 8) != 0 && field(isar0, 12) != 0);
        add(31, field(isar0, 16) != 0); // CRC32
        add(34, field(isar0, 20) >= 2); // LSE atomics
        add(43, field(isar0, 44) != 0); // DP
        add(44, field(isar1, 12) != 0); // JSCVT
        add(45, field(isar1, 20) != 0); // LRCPC
        add(64, field(isar0, 32) != 0); // SHA3
        add(65, field(isar0, 12) >= 2); // SHA512
        add(66, field(isar1, 52) != 0); // I8MM
        add(67, fp && field(pfr0, 16) == 1); // FP16
        add(68, field(isar1, 44) != 0); // BF16
        set
    }
}

/// `PF_COMPARE_EXCHANGE_DOUBLE`.
const PF_COMPARE_EXCHANGE_DOUBLE: u32 = 2;

/// The processor features an x86 or x64 program is told of, as a mask of
/// `PF_*` numbers: each as CPUID leaf 1 says it (`leaf1`), so what
/// IsProcessorFeaturePresent says and the instruction agree.
pub fn x86_features(leaf1: [u32; 4]) -> u128 {
    let (ecx, edx) = (leaf1[2], leaf1[3]);
    let mut set: u128 = 0;
    for (feature, register, bit) in X86_FEATURE_BITS {
        if [ecx, edx][register] & 1 << bit != 0 {
            set |= 1 << feature;
        }
    }
    set
}

/// The CPUID leaf 1 bit behind each `PF_*` feature: (feature, 0 for ECX or
/// 1 for EDX, bit).
pub const X86_FEATURE_BITS: [(u32, usize, u32); 10] = [
    (2, 1, 8),   // PF_COMPARE_EXCHANGE_DOUBLE: CX8
    (3, 1, 23),  // PF_MMX_INSTRUCTIONS_AVAILABLE
    (6, 1, 25),  // PF_XMMI_INSTRUCTIONS_AVAILABLE: SSE
    (8, 1, 4),   // PF_RDTSC_INSTRUCTION_AVAILABLE: TSC
    (10, 1, 26), // PF_XMMI64_INSTRUCTIONS_AVAILABLE: SSE2
    (13, 0, 0),  // PF_SSE3_INSTRUCTIONS_AVAILABLE
    (14, 0, 13), // PF_COMPARE_EXCHANGE128: CX16
    (36, 0, 9),  // PF_SSSE3_INSTRUCTIONS_AVAILABLE
    (37, 0, 19), // PF_SSE4_1_INSTRUCTIONS_AVAILABLE
    (38, 0, 20), // PF_SSE4_2_INSTRUCTIONS_AVAILABLE
];

/// A processor signature's (CPUID leaf 1 EAX) family, model and stepping,
/// with the extended family and model as they count: SYSTEM_INFO's level
/// is the family, its revision model << 8 | stepping (15 and 0x040A for
/// Windows on ARM's x86 emulation, 21 and 0x0001 for its x64 one).
pub const fn x86_identity(signature: u32) -> (u32, u32, u32) {
    let base = signature >> 8 & 0xF;
    let family = if base == 0xF { base + (signature >> 20 & 0xFF) } else { base };
    let model = if base == 0xF || base == 6 { (signature >> 4 & 0xF) | (signature >> 16 & 0xF) << 4 } else { signature >> 4 & 0xF };
    (family, model, signature & 0xF)
}

/// Where KUSER_SHARED_DATA keeps NativeProcessorArchitecture.
pub const KUSER_NATIVE_ARCHITECTURE: usize = 0x26A;
/// ... and ProcessorFeatures: a byte per `PF_*` number below 64.
pub const KUSER_PROCESSOR_FEATURES: usize = 0x274;

/// Put the machine's processor in a KUSER_SHARED_DATA page: its
/// architecture (9 for x64, 12 for ARM64) and its features (`features`,
/// a mask of `PF_*` numbers; those from 64 have no byte there).
pub fn put_in_shared_user_data(page: &mut [u8], architecture: u16, features: u128) {
    page[KUSER_NATIVE_ARCHITECTURE..KUSER_NATIVE_ARCHITECTURE + 2].copy_from_slice(&architecture.to_le_bytes());
    for feature in 0..64 {
        page[KUSER_PROCESSOR_FEATURES + feature] = (features >> feature & 1) as u8;
    }
}

/// What the firmware's SMBIOS table says of the processor (its first type
/// 4 structure): Windows on ARM's CentralProcessor key takes its
/// `VendorIdentifier` from the manufacturer and its `ProcessorNameString`
/// from the version ("MICROSOFT CORPORATION", "Cobalt 100").
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FirmwareProcessor {
    manufacturer: [u8; 64],
    version: [u8; 64],
    /// The current speed in MHz (0: unknown).
    pub mhz: u16,
}

impl FirmwareProcessor {
    pub const NONE: FirmwareProcessor = FirmwareProcessor { manufacturer: [0; 64], version: [0; 64], mhz: 0 };

    pub fn new(manufacturer: &str, version: &str, mhz: u16) -> Self {
        let mut processor = Self::NONE;
        copy_text(&mut processor.manufacturer, manufacturer.as_bytes());
        copy_text(&mut processor.version, version.as_bytes());
        processor.mhz = mhz;
        processor
    }

    pub fn manufacturer(&self) -> &str {
        text(&self.manufacturer)
    }

    pub fn version(&self) -> &str {
        text(&self.version)
    }
}

fn copy_text(to: &mut [u8; 64], from: &[u8]) {
    let n = from.len().min(to.len());
    to[..n].copy_from_slice(&from[..n]);
}

fn text(bytes: &[u8; 64]) -> &str {
    let end = bytes.iter().position(|&b| b == 0).unwrap_or(bytes.len());
    core::str::from_utf8(&bytes[..end]).unwrap_or("").trim()
}

/// The processor in an SMBIOS structure table (`table`, the structures
/// the entry point's table address points to): the first type 4
/// structure's manufacturer (string at 0x07), version (0x10) and current
/// speed (0x16).
pub fn smbios_processor(table: &[u8]) -> Option<FirmwareProcessor> {
    let mut at = 0;
    while at + 4 <= table.len() {
        let (kind, length) = (table[at], table[at + 1] as usize);
        if kind == 127 || length < 4 || at + length > table.len() {
            return None;
        }
        // The strings: NUL-terminated, the set ended by another NUL (or,
        // when a firmware leaves that out, by the table's end).
        let strings = at + length;
        let mut end = strings;
        while end < table.len() && !(table[end] == 0 && table.get(end + 1) == Some(&0)) {
            end += 1;
        }
        if kind == 4 && length > 0x17 {
            let string = |number: u8| -> &[u8] {
                if number == 0 {
                    return &[];
                }
                table[strings..end].split(|&b| b == 0).nth(number as usize - 1).unwrap_or(&[])
            };
            let mut processor = FirmwareProcessor::NONE;
            copy_text(&mut processor.manufacturer, string(table[at + 0x07]));
            copy_text(&mut processor.version, string(table[at + 0x10]));
            processor.mhz = u16::from_le_bytes([table[at + 0x16], table[at + 0x17]]);
            return Some(processor);
        }
        at = end + 2;
    }
    None
}

/// The most of a structure table that is read (an SMBIOS 3 entry point
/// gives only a maximum size, up to 4 GiB).
pub const SMBIOS_TABLE_MAX: usize = 1 << 16;

/// The bytes of an entry point read to find its table: SMBIOS 3's is
/// 0x18 long, the 32-bit one 0x1F; both say their length, at most 32.
pub const SMBIOS_ENTRY_MAX: usize = 32;

/// Where an SMBIOS entry point (`entry`, the bytes at the address the
/// firmware gives, as many as are there up to [`SMBIOS_ENTRY_MAX`]) says
/// its structure table is: the address and the size to read, at most
/// [`SMBIOS_TABLE_MAX`]. None for one that does not hold: a wrong anchor,
/// a length the fields do not fit or past what was read, a checksum that
/// does not add to 0, a table at 0, of size 0 or past the end of the
/// address space. Real machines boot the kernel, and their firmware is
/// not always right.
pub fn smbios_table(entry: &[u8]) -> Option<(u64, usize)> {
    let (length, fields) = if entry.starts_with(b"_SM3_") {
        (*entry.get(6)? as usize, 0x18)
    } else if entry.starts_with(b"_SM_") {
        (*entry.get(5)? as usize, 0x1C)
    } else {
        return None;
    };
    if length < fields || length > SMBIOS_ENTRY_MAX || length > entry.len() {
        return None;
    }
    if entry[..length].iter().fold(0u8, |sum, &b| sum.wrapping_add(b)) != 0 {
        return None;
    }
    let (address, size) = if fields == 0x18 {
        (u64::from_le_bytes(entry[0x10..0x18].try_into().ok()?), u32::from_le_bytes(entry[0x0C..0x10].try_into().ok()?) as u64)
    } else {
        (u32::from_le_bytes(entry[0x18..0x1C].try_into().ok()?) as u64, u16::from_le_bytes([entry[0x16], entry[0x17]]) as u64)
    };
    if address == 0 || size == 0 {
        return None;
    }
    let size = size.min(SMBIOS_TABLE_MAX as u64);
    address.checked_add(size)?;
    Some((address, size as usize))
}

/// How many of the `want` bytes from `address` lie, without a gap, in
/// the firmware memory map's `ranges` (start, size in bytes): what of a
/// table the firmware names can be read while its boot services map that
/// memory (UEFI maps everything in its memory map, nothing else).
pub fn covered_length(ranges: impl Iterator<Item = (u64, u64)> + Clone, address: u64, want: usize) -> usize {
    let end = address.saturating_add(want as u64);
    let mut at = address;
    // Each step leaves a range behind for good: at most one per range.
    for _ in 0..=ranges.clone().count() {
        if at >= end {
            break;
        }
        let Some(next) = ranges.clone().filter(|&(start, size)| start <= at && at < start.saturating_add(size)).map(|(start, size)| start.saturating_add(size)).max() else {
            break;
        };
        at = next.min(end);
    }
    (at - address) as usize
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Windows on ARM's Cobalt 200 (run 50987714019): MIDR_EL1 0x410FD841
    /// and its feature registers as the CentralProcessor key gave them.
    const COBALT_200: ArmRegisters = ArmRegisters {
        midr: 0x0000_0000_410F_D841,
        pfr0: 0x1100_0001_0111_1111,
        pfr1: 0x0000_0000_0000_0020,
        isar0: 0x1221_1111_1021_2120,
        isar1: 0x0010_1111_0021_1002,
        mmfr0: 0x2000_0111_0010_1025,
        mmfr1: 0x0000_1010_0020_1002,
        mmfr2: 0x1000_0011_0010_1011,
        ctr: 0x0000_0000_B444_C004,
    };

    #[test]
    fn an_arm_processors_level_revision_and_identifier_are_its_midrs() {
        assert_eq!((COBALT_200.level(), COBALT_200.revision()), (3460, 0x0001));
        assert_eq!(COBALT_200.identifier(), "ARMv8 (64-bit) Family 8 Model D84 Revision   1");
        // Cobalt 100 (run 50993517378): 3401, 0000, "Model D49 Revision   0".
        let cobalt_100 = ArmRegisters { midr: 0x410F_D490, ..ArmRegisters::default() };
        assert_eq!((cobalt_100.level(), cobalt_100.revision()), (3401, 0));
        assert_eq!(cobalt_100.identifier(), "ARMv8 (64-bit) Family 8 Model D49 Revision   0");
        let variant = ArmRegisters { midr: 0x413F_D0C2, ..ArmRegisters::default() };
        assert_eq!(variant.revision(), 0x0302);
    }

    #[test]
    fn x86_identities_count_the_extended_family_and_model() {
        assert_eq!(x86_identity(0x0F4A), (15, 4, 10));
        assert_eq!(x86_identity(0x0060_0F01), (21, 0, 1));
        assert_eq!(x86_identity(0x00A1_0F11), (25, 17, 1));
        assert_eq!(x86_identity(0x000C_06F2), (6, 207, 2));
    }

    #[test]
    fn smbios_type_4_gives_the_manufacturer_version_and_speed() {
        // A type 0 structure, then a type 4 one as Windows on ARM's
        // firmware had it (manufacturer "MICROSOFT CORPORATION", version
        // "Cobalt 100", 3400 MHz), then the end.
        let mut table = vec![0u8, 4, 0, 0];
        table.extend_from_slice(b"\0\0");
        let mut processor = vec![0u8; 0x33];
        processor[0] = 4;
        processor[1] = 0x33;
        processor[0x04] = 1;
        processor[0x07] = 2;
        processor[0x10] = 3;
        processor[0x16..0x18].copy_from_slice(&3400u16.to_le_bytes());
        table.extend_from_slice(&processor);
        table.extend_from_slice(b"None\0MICROSOFT CORPORATION\0Cobalt 100\0\0");
        table.extend_from_slice(&[127, 4, 0, 0, 0, 0]);
        let found = smbios_processor(&table).unwrap();
        assert_eq!((found.manufacturer(), found.version(), found.mhz), ("MICROSOFT CORPORATION", "Cobalt 100", 3400));
        assert_eq!(smbios_processor(&[127, 4, 0, 0, 0, 0]), None);
        assert_eq!(smbios_processor(&[]), None);
    }

    /// A type 4 structure `length` long naming manufacturer string 1 and
    /// version string 2, at 2000 MHz.
    fn type_4(length: u8) -> Vec<u8> {
        let mut processor = vec![0u8; length as usize];
        processor[0] = 4;
        processor[1] = length;
        if length > 0x17 {
            processor[0x07] = 1;
            processor[0x10] = 2;
            processor[0x16..0x18].copy_from_slice(&2000u16.to_le_bytes());
        }
        processor
    }

    #[test]
    fn a_firmwares_wrong_structure_table_gives_none_or_what_is_there() {
        // A type 4 structure shorter than the fields read: skipped, and
        // with nothing after it, None.
        let mut table = type_4(0x10);
        table.extend_from_slice(b"Maker\0Chip\0\0");
        assert_eq!(smbios_processor(&table), None);
        // A length byte under the header's 4, or past the table's end.
        assert_eq!(smbios_processor(&[4, 2, 0, 0, 0, 0]), None);
        assert_eq!(smbios_processor(&[4, 0x30, 0, 0, 0, 0]), None);
        // String numbers past the string set: empty strings.
        let mut table = type_4(0x1A);
        table[0x07] = 5;
        table[0x10] = 255;
        table.extend_from_slice(b"Maker\0\0");
        let found = smbios_processor(&table).unwrap();
        assert_eq!((found.manufacturer(), found.version(), found.mhz), ("", "", 2000));
        // No type 127 at the end, and the structure before the type 4 one
        // never ends its strings: the table's end is the end.
        let mut table = vec![1u8, 4, 0, 0];
        table.extend_from_slice(b"no end");
        assert_eq!(smbios_processor(&table), None);
        table.push(0);
        assert_eq!(smbios_processor(&table), None);
        // The type 4 structure's strings without their terminator inside
        // the size: what is there, no further.
        let mut table = type_4(0x1A);
        table.extend_from_slice(b"Maker\0Chip");
        let found = smbios_processor(&table).unwrap();
        assert_eq!((found.manufacturer(), found.version()), ("Maker", "Chip"));
        let mut table = type_4(0x1A);
        table.extend_from_slice(b"Mak");
        assert_eq!(smbios_processor(&table).unwrap().manufacturer(), "Mak");
        // A string set longer than FirmwareProcessor keeps: cut at 64.
        let mut table = type_4(0x1A);
        table.extend_from_slice(&[b'x'; 100]);
        table.extend_from_slice(b"\0\0");
        assert_eq!(smbios_processor(&table).unwrap().manufacturer().len(), 64);
    }

    /// An entry point with its checksum byte (at `sum`) set.
    fn summed(mut entry: Vec<u8>, sum: usize) -> Vec<u8> {
        let length = entry.len();
        entry[sum] = 0;
        entry[sum] = 0u8.wrapping_sub(entry[..length].iter().fold(0u8, |s, &b| s.wrapping_add(b)));
        entry
    }

    fn entry_3(length: u8, size: u32, address: u64) -> Vec<u8> {
        let mut entry = vec![0u8; length as usize];
        entry[..5].copy_from_slice(b"_SM3_");
        entry[6] = length;
        if length >= 0x18 {
            entry[0x0C..0x10].copy_from_slice(&size.to_le_bytes());
            entry[0x10..0x18].copy_from_slice(&address.to_le_bytes());
        }
        summed(entry, 5)
    }

    fn entry_2(size: u16, address: u32) -> Vec<u8> {
        let mut entry = vec![0u8; 0x1F];
        entry[..4].copy_from_slice(b"_SM_");
        entry[5] = 0x1F;
        entry[0x10..0x15].copy_from_slice(b"_DMI_");
        entry[0x16..0x18].copy_from_slice(&size.to_le_bytes());
        entry[0x18..0x1C].copy_from_slice(&address.to_le_bytes());
        summed(entry, 4)
    }

    #[test]
    fn an_smbios_entry_point_gives_its_table_only_when_it_holds() {
        assert_eq!(smbios_table(&entry_3(0x18, 0x1234, 0x7FFF_0000)), Some((0x7FFF_0000, 0x1234)));
        assert_eq!(smbios_table(&entry_2(0x300, 0xF_0000)), Some((0xF_0000, 0x300)));
        // Size 0, or a table at 0.
        assert_eq!(smbios_table(&entry_3(0x18, 0, 0x7FFF_0000)), None);
        assert_eq!(smbios_table(&entry_2(0, 0xF_0000)), None);
        assert_eq!(smbios_table(&entry_2(0x300, 0)), None);
        // A huge 3.0 size: read at most SMBIOS_TABLE_MAX.
        assert_eq!(smbios_table(&entry_3(0x18, u32::MAX, 0x1000)), Some((0x1000, SMBIOS_TABLE_MAX)));
        // A table that would run past the end of the address space.
        assert_eq!(smbios_table(&entry_3(0x18, 0x100, u64::MAX - 0x10)), None);
        // A length the fields do not fit, one past what was read, or past
        // what an entry point can be.
        assert_eq!(smbios_table(&entry_3(0x10, 0x100, 0x1000)), None);
        assert_eq!(smbios_table(&entry_3(0x18, 0x100, 0x1000)[..0x14]), None);
        let mut long = entry_3(0x18, 0x100, 0x1000);
        long[6] = 0x40;
        assert_eq!(smbios_table(&summed(long, 5)), None);
        assert_eq!(smbios_table(&entry_2(0x300, 0xF_0000)[..0x1C]), None);
        // A checksum that does not add to 0, the wrong anchor, nothing.
        let mut wrong = entry_2(0x300, 0xF_0000);
        wrong[0x18] ^= 1;
        assert_eq!(smbios_table(&wrong), None);
        let mut anchor = entry_3(0x18, 0x100, 0x1000);
        anchor[3] = b'X';
        assert_eq!(smbios_table(&summed(anchor, 5)), None);
        assert_eq!(smbios_table(b"_SM3"), None);
        assert_eq!(smbios_table(&[]), None);
    }

    #[test]
    fn only_what_the_memory_map_covers_is_read() {
        let map = [(0x1000u64, 0x1000u64), (0x2000, 0x2000), (0x8000, 0x1000)];
        let covered = |address, want| covered_length(map.iter().copied(), address, want);
        // Inside one range, across adjacent ones, cut at a gap.
        assert_eq!(covered(0x1800, 0x100), 0x100);
        assert_eq!(covered(0x1800, 0x2000), 0x2000);
        assert_eq!(covered(0x3000, 0x4000), 0x1000);
        // Not in the map at all, or nothing wanted.
        assert_eq!(covered(0x5000, 0x10), 0);
        assert_eq!(covered(0x0, 0x10), 0);
        assert_eq!(covered(0x1000, 0), 0);
        // No map; a range at the top of the address space.
        assert_eq!(covered_length(core::iter::empty(), 0x1000, 0x10), 0);
        assert_eq!(covered_length([(u64::MAX - 0xFFF, u64::MAX)].into_iter(), u64::MAX - 0x10, 0x100), 0x10);
    }

    #[test]
    fn kuser_holds_the_architecture_and_a_byte_per_feature() {
        let mut page = vec![0u8; 0x1000];
        put_in_shared_user_data(&mut page, 12, 1 << 2 | 1 << 63 | 1 << 64);
        assert_eq!(&page[0x26A..0x26C], &[12, 0]);
        assert_eq!((page[0x274 + 2], page[0x274 + 3], page[0x274 + 63], page[0x274 + 64]), (1, 0, 1, 0));
    }
}
