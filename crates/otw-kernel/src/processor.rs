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
        // The strings: NUL-terminated, the set ended by another NUL.
        let strings = at + length;
        let mut end = strings;
        while end + 1 < table.len() && (table[end] != 0 || table[end + 1] != 0) {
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

    #[test]
    fn kuser_holds_the_architecture_and_a_byte_per_feature() {
        let mut page = vec![0u8; 0x1000];
        put_in_shared_user_data(&mut page, 12, 1 << 2 | 1 << 63 | 1 << 64);
        assert_eq!(&page[0x26A..0x26C], &[12, 0]);
        assert_eq!((page[0x274 + 2], page[0x274 + 3], page[0x274 + 63], page[0x274 + 64]), (1, 0, 1, 0));
    }
}
