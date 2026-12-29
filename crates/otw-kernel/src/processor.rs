//! The processor as Windows describes it to programs (#1339, #1345, #1346): an ARM64 machine's identity from its system registers and its firmware's SMBIOS table, an x64 machine's from its CPUID, the processor features each kind of program is told of, and how they sit in KUSER_SHARED_DATA.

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
        add(PF_NX_ENABLED, true);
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

/// `PF_NX_ENABLED`: data does not run as code (DEP) in the programs that
/// ask for it. Every machine OTW runs on has it, and every Windows
/// measured says so to every kind of program. A program told otherwise may
/// put code in its plain heap, where DEP stops it: ATL does with its
/// windows' procedures (32-bit foobar2000, #2658). No CPUID leaf 1 bit
/// says it, so [`x86_features`] does not.
pub const PF_NX_ENABLED: u32 = 12;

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

/// An x64 machine's processor as its CPUID names it (#1346), which x64
/// Windows tells programs of: the vendor, the signature (leaf 1's EAX),
/// the brand string and the clock.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct X86Processor {
    vendor: [u8; 12],
    /// CPUID leaf 1's EAX.
    pub signature: u32,
    brand: [u8; 48],
    /// The clock in MHz (the CentralProcessor key's `~MHz`).
    pub mhz: u32,
    /// SYSTEM_PROCESSOR_INFORMATION's ProcessorFeatureBits, from CPUID
    /// as x64 Windows sets them ([`x64_feature_bits`], #1361).
    pub features: u32,
    /// Whether it runs under Microsoft's hypervisor (CPUID leaf 1 ECX bit
    /// 31 and leaf 0x40000000's "Microsoft Hv"), as every x64 machine
    /// measured did: x64 Windows' microcode update values are known there.
    pub hyper_v: bool,
}

impl X86Processor {
    /// The processor `cpuid` (leaf, subleaf) describes: leaf 0's vendor,
    /// leaf 1's signature, leaves 0x80000002-4's brand string (where the
    /// highest extended leaf reaches them) and leaf 0x16's base clock, or
    /// where it has none `tsc_mhz`, the time-stamp counter's rate; the
    /// feature bits x64 Windows derives from it.
    pub fn from_cpuid(cpuid: impl Fn(u32, u32) -> [u32; 4], tsc_mhz: u64) -> Self {
        let leaf0 = cpuid(0, 0);
        let features = x64_feature_bits(&cpuid);
        let hyper_v = leaf0[0] >= 1 && cpuid(1, 0)[2] & 1 << 31 != 0 && cpuid(0x4000_0000, 0)[1..] == HYPER_V;
        let mut processor = X86Processor { vendor: [0; 12], signature: 0, brand: [0; 48], mhz: 0, features, hyper_v };
        for (at, word) in [leaf0[1], leaf0[3], leaf0[2]].into_iter().enumerate() {
            processor.vendor[4 * at..4 * at + 4].copy_from_slice(&word.to_le_bytes());
        }
        if leaf0[0] >= 1 {
            processor.signature = cpuid(1, 0)[0];
        }
        if cpuid(0x8000_0000, 0)[0] >= 0x8000_0004 {
            for leaf in 0..3u32 {
                for (at, word) in cpuid(0x8000_0002 + leaf, 0).into_iter().enumerate() {
                    let at = 16 * leaf as usize + 4 * at;
                    processor.brand[at..at + 4].copy_from_slice(&word.to_le_bytes());
                }
            }
        }
        let base = if leaf0[0] >= 0x16 { cpuid(0x16, 0)[0] & 0xFFFF } else { 0 };
        processor.mhz = if base != 0 { base } else { tsc_mhz.min(u64::from(u32::MAX)) as u32 };
        processor
    }

    /// "GenuineIntel", "AuthenticAMD".
    pub fn vendor(&self) -> &str {
        ascii(&self.vendor)
    }

    /// The brand string up to its NUL, its spaces kept as Windows keeps
    /// them ("AMD EPYC 9V74 80-Core Processor" and 16 spaces).
    pub fn brand(&self) -> &str {
        ascii(&self.brand)
    }

    /// SYSTEM_INFO's wProcessorLevel and PROCESSOR_LEVEL: the family.
    pub fn level(&self) -> u16 {
        x86_identity(self.signature).0 as u16
    }

    /// wProcessorRevision and PROCESSOR_REVISION: model << 8 | stepping.
    pub fn revision(&self) -> u16 {
        let (_, model, stepping) = x86_identity(self.signature);
        (model << 8 | stepping) as u16
    }

    /// The CentralProcessor key's `Identifier`: "Intel64 Family 6 Model
    /// 207 Stepping 2" for an Intel processor, "AMD64 Family 25 Model 17
    /// Stepping 1" for an AMD one (only those two were measured; any
    /// other vendor's is named as AMD's, AMD64 being x64's other name).
    pub fn identifier(&self) -> String {
        let (family, model, stepping) = x86_identity(self.signature);
        let name = if self.vendor() == "GenuineIntel" { "Intel64" } else { "AMD64" };
        format!("{name} Family {family} Model {model} Stepping {stepping}")
    }
}

/// Leaf 0x40000000's EBX, ECX, EDX under Microsoft's hypervisor:
/// "Microsoft Hv".
const HYPER_V: [u32; 3] = [0x7263_694D, 0x666F_736F, 0x7648_2074];

/// x64 Windows' processor feature bits (#1361): the low half of its
/// kernel's `KF_*` flags (their names are those of Microsoft's driver kit
/// headers), which SYSTEM_PROCESSOR_INFORMATION's ProcessorFeatureBits
/// and the CentralProcessor key's `FeatureSet` hold. Measured on ten
/// windows-2022 and windows-2025 runners (testdata/cpu1361-windows.txt:
/// Intel Xeon Platinum 8573C, AMD EPYC 7763, 9V74 and 9V45): every Intel
/// one 0xB19BBDFF, every AMD one 0xB8BBBDFF, whatever their AVX-512.
pub mod kf {
    /// Supervisor mode execution prevention (leaf 7 EBX bit 7), which the
    /// x86_64 kernel turns on where the processor has it.
    pub const SMEP: u32 = 1 << 0;
    /// RDTSC (leaf 1 EDX bit 4).
    pub const RDTSC: u32 = 1 << 1;
    /// CR4 is there: every x86-64 processor.
    pub const CR4: u32 = 1 << 2;
    /// CMOVcc (leaf 1 EDX bit 15).
    pub const CMOV: u32 = 1 << 3;
    /// Global pages (leaf 1 EDX bit 13).
    pub const GLOBAL_PAGE: u32 = 1 << 4;
    /// Large pages (leaf 1 EDX bit 3).
    pub const LARGE_PAGE: u32 = 1 << 5;
    /// Memory type range registers (leaf 1 EDX bit 12).
    pub const MTRR: u32 = 1 << 6;
    /// CMPXCHG8B (leaf 1 EDX bit 8).
    pub const CMPXCHG8B: u32 = 1 << 7;
    /// MMX (leaf 1 EDX bit 23).
    pub const MMX: u32 = 1 << 8;
    /// The page attribute table (leaf 1 EDX bit 16).
    pub const PAT: u32 = 1 << 10;
    /// FXSAVE/FXRSTOR (leaf 1 EDX bit 24).
    pub const FXSR: u32 = 1 << 11;
    /// SYSCALL/SYSRET (leaf 0x80000001 EDX bit 11).
    pub const FAST_SYSCALL: u32 = 1 << 12;
    /// SSE (leaf 1 EDX bit 25).
    pub const XMMI: u32 = 1 << 13;
    /// XSAVEOPT (leaf 0xD subleaf 1 EAX bit 0), where the OS saves with
    /// XSAVE; not yet in `FeatureSet`.
    pub const XSAVEOPT: u32 = 1 << 15;
    /// SSE2 (leaf 1 EDX bit 26).
    pub const XMMI64: u32 = 1 << 16;
    /// Set on every x64 machine measured; which CPUID bit it follows is
    /// not known (none of the measured machines lacked it).
    pub const BRANCH: u32 = 1 << 17;
    /// SSE3 (leaf 1 ECX bit 0).
    pub const SSE3: u32 = 1 << 19;
    /// CMPXCHG16B (leaf 1 ECX bit 13).
    pub const CMPXCHG16B: u32 = 1 << 20;
    /// An "AuthenticAMD" processor.
    pub const AUTHENTIC_AMD: u32 = 1 << 21;
    /// The OS saves the extended state with XSAVE (leaf 1 ECX bit 27,
    /// OSXSAVE); not yet in `FeatureSet`.
    pub const XSTATE: u32 = 1 << 23;
    /// A "GenuineIntel" processor.
    pub const GENUINE_INTEL: u32 = 1 << 24;
    /// Set on every AMD machine measured (four models), on no Intel one;
    /// which CPUID bit it follows is not known: OTW sets it with the vendor.
    pub const AMD_ONLY: u32 = 1 << 27;
    /// RDFSBASE and its siblings (leaf 7 EBX bit 0) are usable: never on
    /// OTW, whose kernel leaves CR4.FSGSBASE off, so that the instructions
    /// fault for a program.
    pub const RDWRFSGSBASE: u32 = 1 << 28;
    /// No-execute pages (leaf 0x80000001 EDX bit 20).
    pub const NX_BIT: u32 = 1 << 29;
    /// ... and on: the x86_64 kernel turns EFER.NXE on where the processor
    /// has it. Not yet in `FeatureSet`.
    pub const NX_ENABLED: u32 = 1 << 31;
}

/// The feature bits x64 Windows would set for the processor `cpuid`
/// describes, of those OTW honours ([`kf`]; RDWRFSGSBASE never). Bits no
/// measured machine had (bit 9, 14, 18, 22, 25, 26, 30) are never set.
pub fn x64_feature_bits(cpuid: &impl Fn(u32, u32) -> [u32; 4]) -> u32 {
    let leaf0 = cpuid(0, 0);
    let max = leaf0[0];
    let leaf = |n: u32, sub: u32| if max >= n { cpuid(n, sub) } else { [0; 4] };
    let extended = |n: u32| if cpuid(0x8000_0000, 0)[0] >= n { cpuid(n, 0) } else { [0; 4] };
    let (ecx, edx) = (leaf(1, 0)[2], leaf(1, 0)[3]);
    let ext_edx = extended(0x8000_0001)[3];
    let leaf7_ebx = leaf(7, 0)[1];
    let osxsave = ecx & 1 << 27 != 0;
    let vendor = [leaf0[1], leaf0[3], leaf0[2]];
    let mut bits = kf::CR4 | kf::BRANCH;
    for (bit, register, at) in [
        (kf::RDTSC, edx, 4),
        (kf::CMOV, edx, 15),
        (kf::GLOBAL_PAGE, edx, 13),
        (kf::LARGE_PAGE, edx, 3),
        (kf::MTRR, edx, 12),
        (kf::CMPXCHG8B, edx, 8),
        (kf::MMX, edx, 23),
        (kf::PAT, edx, 16),
        (kf::FXSR, edx, 24),
        (kf::XMMI, edx, 25),
        (kf::XMMI64, edx, 26),
        (kf::SSE3, ecx, 0),
        (kf::CMPXCHG16B, ecx, 13),
        (kf::SMEP, leaf7_ebx, 7),
        (kf::FAST_SYSCALL, ext_edx, 11),
        (kf::NX_BIT | kf::NX_ENABLED, ext_edx, 20),
    ] {
        if register & 1 << at != 0 {
            bits |= bit;
        }
    }
    if osxsave {
        bits |= kf::XSTATE;
        if leaf(0xD, 1)[0] & 1 != 0 {
            bits |= kf::XSAVEOPT;
        }
    }
    // "GenuineIntel", "AuthenticAMD" (EBX, EDX, ECX).
    if vendor == [0x756E_6547, 0x4965_6E69, 0x6C65_746E] {
        bits |= kf::GENUINE_INTEL;
    } else if vendor == [0x6874_7541, 0x6974_6E65, 0x444D_4163] {
        bits |= kf::AUTHENTIC_AMD | kf::AMD_ONLY;
    }
    bits
}

/// The CentralProcessor key's `FeatureSet` from the feature bits: all but
/// XSAVEOPT, XSTATE and NX_ENABLED, which x64 Windows sets after it writes
/// the key (0x311B3DFF on every Intel machine measured, 0x383B3DFF on
/// every AMD one).
pub const fn x64_feature_set(bits: u32) -> u32 {
    bits & !(kf::XSAVEOPT | kf::XSTATE | kf::NX_ENABLED)
}

impl X86Processor {
    /// Its feature bits on a kernel that saves the vector registers with
    /// XSAVE (`xsave`) or not: without, no XSTATE or XSAVEOPT, whatever
    /// CPUID's OSXSAVE says.
    pub fn with_vector_state(mut self, xsave: bool) -> Self {
        if !xsave {
            self.features &= !(kf::XSTATE | kf::XSAVEOPT);
        }
        self
    }

    /// The CentralProcessor key's `FeatureSet`.
    pub fn feature_set(&self) -> u32 {
        x64_feature_set(self.features)
    }
}

/// CPUID of windows-2025's Intel Xeon Platinum 8573C under Microsoft's
/// hypervisor (run 51055947433, testdata/cpu1361-windows.txt), the leaves
/// OTW reads (the brand string from its name, no leaf 0x16): OTW hosted's
/// x64 machine.
pub fn xeon_8573c_cpuid(leaf: u32, subleaf: u32) -> [u32; 4] {
    let name = |at: usize| -> [u32; 4] {
        let mut bytes = [0u8; 48];
        bytes[..31].copy_from_slice(b"INTEL(R) XEON(R) PLATINUM 8573C");
        let word = |i: usize| u32::from_le_bytes([bytes[at + 4 * i], bytes[at + 4 * i + 1], bytes[at + 4 * i + 2], bytes[at + 4 * i + 3]]);
        [word(0), word(1), word(2), word(3)]
    };
    match (leaf, subleaf) {
        (0, _) => [0x0000_001C, 0x756E_6547, 0x6C65_746E, 0x4965_6E69],
        (1, _) => [0x000C_06F2, 0x0104_0800, 0xFEFA_3203, 0x1F8B_FBFF],
        (6, _) => [0, 0, 1, 0],
        (7, 0) => [0, 0xF1BF_2FB9, 0x0041_5F46, 0x2000_0010],
        (0xD, 0) => [0xE7, 0xA80, 0xA80, 0],
        (0xD, 1) => [0xF, 0x980, 0, 0],
        (0x4000_0000, _) => [0x4000_000C, HYPER_V[0], HYPER_V[1], HYPER_V[2]],
        (0x8000_0000, _) => [0x8000_0008, 0, 0, 0],
        (0x8000_0001, _) => [0, 0, 0x121, 0x2C10_0800],
        (0x8000_0002..=0x8000_0004, _) => name(16 * (leaf - 0x8000_0002) as usize),
        (0x8000_0007, _) => [0, 0, 0, 0x100],
        (0x8000_0008, _) => [0x3930, 0, 0, 0],
        _ => [0; 4],
    }
}

/// The text of `bytes` up to the first NUL (nothing if it is not ASCII).
fn ascii(bytes: &[u8]) -> &str {
    let end = bytes.iter().position(|&b| b == 0).unwrap_or(bytes.len());
    match core::str::from_utf8(&bytes[..end]) {
        Ok(text) if text.is_ascii() => text,
        _ => "",
    }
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

    /// CPUID of windows-2025's AMD EPYC 9V74 (run 50987714019): leaves 0,
    /// 1 and 0x80000000-4 as Windows' x64 program read them.
    fn epyc_9v74(leaf: u32, _subleaf: u32) -> [u32; 4] {
        match leaf {
            0 => [0x0000_000D, 0x6874_7541, 0x444D_4163, 0x6974_6E65],
            1 => [0x00A1_0F11, 0x0010_0800, 0xFEDA_3203, 0x178B_FBFF],
            0x8000_0000 => [0x8000_0021, 0x6874_7541, 0x444D_4163, 0x6974_6E65],
            0x8000_0002 => [0x2044_4D41, 0x4359_5045, 0x3756_3920, 0x3038_2034],
            0x8000_0003 => [0x726F_432D, 0x7250_2065, 0x7365_636F, 0x2072_6F73],
            0x8000_0004 => [0x2020_2020, 0x2020_2020, 0x2020_2020, 0x0020_2020],
            _ => [0; 4],
        }
    }

    /// An Intel processor with leaf 0x16 (the base clock): windows-2025's
    /// Xeon Platinum 8573C of run 50993517378 by its signature (family 6,
    /// model 207, stepping 2), name and clock.
    fn xeon_8573c(leaf: u32, _subleaf: u32) -> [u32; 4] {
        let name = |at: usize| -> [u32; 4] {
            let mut bytes = [0u8; 48];
            bytes[..31].copy_from_slice(b"INTEL(R) XEON(R) PLATINUM 8573C");
            let word = |i: usize| u32::from_le_bytes(bytes[at + 4 * i..at + 4 * i + 4].try_into().unwrap());
            [word(0), word(1), word(2), word(3)]
        };
        match leaf {
            // "GenuineIntel": EBX, EDX, ECX.
            0 => [0x0000_0020, 0x756E_6547, 0x6C65_746E, 0x4965_6E69],
            1 => [0x000C_06F2, 0, 0, 0],
            0x16 => [2300, 4200, 100, 0],
            0x8000_0000 => [0x8000_0008, 0, 0, 0],
            0x8000_0002..=0x8000_0004 => name(16 * (leaf - 0x8000_0002) as usize),
            _ => [0; 4],
        }
    }

    #[test]
    fn an_x64_processors_identity_is_its_cpuids() {
        let amd = X86Processor::from_cpuid(epyc_9v74, 2596);
        assert_eq!(amd.vendor(), "AuthenticAMD");
        assert_eq!((amd.level(), amd.revision(), amd.signature), (25, 0x1101, 0x00A1_0F11));
        assert_eq!(amd.identifier(), "AMD64 Family 25 Model 17 Stepping 1");
        assert_eq!(amd.brand(), "AMD EPYC 9V74 80-Core Processor                ");
        // No leaf 0x16 (its highest is 0xD): the time-stamp counter's rate.
        assert_eq!(amd.mhz, 2596);
        let intel = X86Processor::from_cpuid(xeon_8573c, 1999);
        assert_eq!(intel.vendor(), "GenuineIntel");
        assert_eq!((intel.level(), intel.revision()), (6, 0xCF02));
        assert_eq!(intel.identifier(), "Intel64 Family 6 Model 207 Stepping 2");
        assert_eq!(intel.brand(), "INTEL(R) XEON(R) PLATINUM 8573C");
        assert_eq!(intel.mhz, 2300, "leaf 0x16's base clock");
        let recorded = X86Processor::from_cpuid(xeon_8573c_cpuid, 2300);
        assert_eq!((recorded.vendor(), recorded.brand(), recorded.signature, recorded.mhz), (intel.vendor(), intel.brand(), intel.signature, 2300));
        // Family 6 Model 158 Stepping 10 (a Core i7-8700), revision 9e0a.
        let coffee_lake = X86Processor::from_cpuid(|leaf, _| [[0x16, 0x756E_6547, 0x6C65_746E, 0x4965_6E69], [0x0009_06EA, 0, 0, 0]].get(leaf as usize).copied().unwrap_or_default(), 3200);
        assert_eq!((coffee_lake.identifier().as_str(), coffee_lake.level(), coffee_lake.revision()), ("Intel64 Family 6 Model 158 Stepping 10", 6, 0x9E0A));
        // Without the brand leaves: no name.
        let old = X86Processor::from_cpuid(|leaf, _| if leaf == 0 { [1, 0x756E_6547, 0x6C65_746E, 0x4965_6E69] } else if leaf == 1 { [0x0000_0F29, 0, 0, 0] } else { [0; 4] }, 0);
        assert_eq!((old.brand(), old.level(), old.revision()), ("", 15, 0x0209));
    }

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

    /// cpu1361.exe on ten x64 runners (run 51055947433).
    const CPU1361: &str = include_str!("testdata/cpu1361-windows.txt");

    /// Each runner's section: its lines.
    fn runners() -> Vec<(String, Vec<String>)> {
        CPU1361
            .split("\n[")
            .skip(1)
            .map(|section| {
                let (name, rest) = section.split_once("]\n").unwrap();
                (name.to_string(), rest.lines().map(str::to_string).collect())
            })
            .collect()
    }

    fn value<'a>(lines: &'a [String], key: &str) -> &'a str {
        lines.iter().find_map(|l| l.strip_prefix(key)).unwrap_or_else(|| panic!("{key}"))
    }

    fn hex(text: &str) -> u32 {
        u32::from_str_radix(text.trim_start_matches("0x"), 16).unwrap()
    }

    /// A runner's CPUID, from the leaves it printed (0 for the others).
    fn recorded(lines: &[String]) -> impl Fn(u32, u32) -> [u32; 4] + '_ {
        move |leaf, subleaf| {
            let key = format!("cpuid({leaf:#010x}.{subleaf})=");
            lines.iter().find_map(|l| l.strip_prefix(&key)).map_or([0; 4], |words| {
                let words: Vec<u32> = words.split(' ').map(hex).collect();
                [words[0], words[1], words[2], words[3]]
            })
        }
    }

    #[test]
    fn x64_feature_bits_are_windows_from_each_runners_cpuid() {
        let runners = runners();
        assert_eq!(runners.len(), 10);
        let (mut intel, mut amd) = (0, 0);
        for (name, lines) in &runners {
            let theirs = hex(value(lines, "SystemProcessorInformation=").rsplit("features=").next().unwrap());
            let cpuid = recorded(lines);
            let ours = x64_feature_bits(&cpuid);
            // Every runner could use RDFSBASE; OTW never lets a program.
            assert!(cpuid(7, 0)[1] & 1 != 0 && theirs & kf::RDWRFSGSBASE != 0, "{name}");
            assert_eq!(ours, theirs & !kf::RDWRFSGSBASE, "{name}: {ours:#010x} against {theirs:#010x}");
            // The 64-bit bits' low half are the same.
            let wide = value(lines, "SystemProcessorFeaturesInformation=").split("bits=0x").nth(1).unwrap();
            assert_eq!(hex(&wide[8..16]), theirs, "{name}");
            assert_eq!(x64_feature_set(theirs), hex(value(lines, "reg.FeatureSet=REG_DWORD:")), "{name}");
            let processor = X86Processor::from_cpuid(&cpuid, 0);
            assert_eq!((processor.features, processor.feature_set()), (ours, x64_feature_set(ours)), "{name}");
            assert!(processor.hyper_v, "{name}: Microsoft's hypervisor");
            match value(lines, "cpuid.vendor=") {
                "GenuineIntel" => intel += 1,
                _ => amd += 1,
            }
        }
        assert!(intel >= 3 && amd >= 3);
    }

    #[test]
    fn hosted_xeon_is_the_measured_one_without_fsgsbase() {
        let xeon = X86Processor::from_cpuid(xeon_8573c_cpuid, 2300);
        assert_eq!((xeon.features, xeon.feature_set(), xeon.hyper_v), (0xA19B_BDFF, 0x211B_3DFF, true));
        assert_eq!((xeon.level(), xeon.revision(), xeon.mhz), (6, 0xCF02, 2300));
        let lines = &runners()[0].1;
        assert_eq!(value(lines, "cpuid.brand="), xeon.brand());
        for leaf in [0, 1, 6, 0xD, 0x8000_0000, 0x8000_0001, 0x8000_0007, 0x8000_0008, 0x4000_0000] {
            assert_eq!(xeon_8573c_cpuid(leaf, 0), recorded(lines)(leaf, 0), "{leaf:#x}");
        }
        assert_eq!(xeon_8573c_cpuid(7, 0), recorded(lines)(7, 0));
        assert_eq!(xeon_8573c_cpuid(0xD, 1), recorded(lines)(0xD, 1));
        // A kernel that saves the vector registers with FXSAVE.
        let fxsave = xeon.with_vector_state(false);
        assert_eq!(fxsave.features, 0xA19B_BDFF & !(kf::XSTATE | kf::XSAVEOPT));
        assert_eq!(fxsave.feature_set(), xeon.feature_set());
        assert_eq!(xeon.with_vector_state(true), xeon);
    }

    #[test]
    fn an_older_processor_of_another_vendor_gets_only_what_its_cpuid_says() {
        // "CentaurHauls", leaf 1 the highest: SSE2 and SSE3, no CMPXCHG16B,
        // no extended leaves (no SYSCALL, no NX), no OSXSAVE, no SMEP.
        let via = |leaf: u32, _: u32| match leaf {
            0 => [1, 0x746E_6543, 0x736C_7561, 0x4872_7561],
            1 => [0x0000_06F2, 0, 0x0000_0001, 0x078B_FBFF],
            0x8000_0000 => [0x8000_0000, 0, 0, 0],
            7 => [0, u32::MAX, 0, 0],
            _ => [0; 4],
        };
        let bits = x64_feature_bits(&via);
        assert_eq!(bits, 0x000B_2DFE);
        assert_eq!(x64_feature_set(bits), bits);
        assert!(!X86Processor::from_cpuid(via, 1000).hyper_v);
        // The same with NX and SYSCALL, OSXSAVE but no XSAVEOPT.
        let later = |leaf: u32, sub: u32| match leaf {
            0 => [0xD, 0x746E_6543, 0x736C_7561, 0x4872_7561],
            1 => [0x0000_06F2, 0, 0x0800_0001, 0x078B_FBFF],
            0x8000_0000 => [0x8000_0001, 0, 0, 0],
            0x8000_0001 => [0, 0, 0, 1 << 20 | 1 << 11],
            7 => [0; 4],
            _ => via(leaf, sub),
        };
        assert_eq!(x64_feature_bits(&later), 0x000B_2DFE | kf::FAST_SYSCALL | kf::NX_BIT | kf::NX_ENABLED | kf::XSTATE);
        assert_eq!(x64_feature_set(x64_feature_bits(&later)), 0x000B_2DFE | kf::FAST_SYSCALL | kf::NX_BIT);
    }
}
