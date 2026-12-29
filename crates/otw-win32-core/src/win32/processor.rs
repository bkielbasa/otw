//! The processor each kind of program is told of on an ARM64 machine, as Windows on ARM tells it (#1339, #1345), and on an x64 machine, as x64 Windows tells it from the processor's CPUID (#1346): SYSTEM_INFO, IsProcessorFeaturePresent, SystemProcessorInformation, the PROCESSOR_* variables and the CentralProcessor key.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::kernel::processor::{x86_features, x86_identity, ArmRegisters, FirmwareProcessor, X86Processor, PF_NX_ENABLED};
use crate::kernel::x86emu::{default_cpuid, x64_cpuid};
use crate::win32::SharedState;

/// The ARM64 machine's processor: its registers as programs read them and
/// what its firmware names it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ArmMachine {
    pub registers: ArmRegisters,
    pub firmware: FirmwareProcessor,
}

#[cfg(not(test))]
static ARM_MACHINE: std::sync::Mutex<Option<ArmMachine>> = std::sync::Mutex::new(None);

// Unit tests run in parallel: each its own machine.
#[cfg(test)]
thread_local! {
    static ARM_MACHINE: core::cell::Cell<Option<ArmMachine>> = const { core::cell::Cell::new(None) };
}

/// The aarch64 kernel's processor, set once at its start.
pub fn set_arm_machine(machine: ArmMachine) {
    #[cfg(not(test))]
    {
        *ARM_MACHINE.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = Some(machine);
    }
    #[cfg(test)]
    ARM_MACHINE.with(|cell| cell.set(Some(machine)));
}

/// A test's machine forgotten (tests on one thread share it).
#[cfg(test)]
pub(crate) fn forget_arm_machine() {
    ARM_MACHINE.with(|cell| cell.set(None));
}

/// The ARM64 machine's processor, if a kernel said it.
pub fn arm_machine() -> Option<ArmMachine> {
    #[cfg(not(test))]
    {
        *ARM_MACHINE.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }
    #[cfg(test)]
    ARM_MACHINE.with(core::cell::Cell::get)
}

/// ... or, on an ARM64 machine that did not (OTW hosted), one with no
/// registers or name.
fn arm() -> ArmMachine {
    arm_machine().unwrap_or(ArmMachine { registers: ArmRegisters::default(), firmware: FirmwareProcessor::NONE })
}

#[cfg(not(test))]
static X64_MACHINE: std::sync::Mutex<Option<X86Processor>> = std::sync::Mutex::new(None);

#[cfg(test)]
thread_local! {
    static X64_MACHINE: core::cell::Cell<Option<X86Processor>> = const { core::cell::Cell::new(None) };
}

/// The x86_64 kernel's processor, from its CPUID at its start (#1346).
pub fn set_x64_machine(processor: X86Processor) {
    #[cfg(not(test))]
    {
        *X64_MACHINE.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = Some(processor);
    }
    #[cfg(test)]
    X64_MACHINE.with(|cell| cell.set(Some(processor)));
}

/// A test's x64 machine forgotten.
#[cfg(test)]
pub(crate) fn forget_x64_machine() {
    X64_MACHINE.with(|cell| cell.set(None));
}

/// What stands in for an x64 machine's processor where no kernel said it
/// (OTW hosted): windows-2025's Intel Xeon Platinum 8573C of runs
/// 50993517378 and 51055947433 (family 6, model 207, stepping 2; 2300
/// MHz), from its recorded CPUID as the kernel's is (#1361).
pub fn x64_stand_in() -> X86Processor {
    X86Processor::from_cpuid(crate::kernel::processor::xeon_8573c_cpuid, 2300)
}

/// The x64 machine's processor: the kernel's, else [`x64_stand_in`].
pub fn x64_machine() -> X86Processor {
    #[cfg(not(test))]
    let set = *X64_MACHINE.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    #[cfg(test)]
    let set = X64_MACHINE.with(core::cell::Cell::get);
    set.unwrap_or_else(x64_stand_in)
}

/// The kind of program a process runs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Program {
    X86,
    X64,
    Arm64,
}

fn program(shared: &SharedState) -> Program {
    match (shared.x64, shared.arm64) {
        (_, true) => Program::Arm64,
        (true, false) => Program::X64,
        (false, false) => Program::X86,
    }
}

fn on_arm64(shared: &SharedState) -> bool {
    shared.native_machine() == crate::kernel::pe::IMAGE_FILE_MACHINE_ARM64
}

/// SYSTEM_INFO's level and revision from a CPUID signature: the family,
/// and model << 8 | stepping.
const fn level_revision(signature: u32) -> (u32, u32) {
    let (family, model, stepping) = x86_identity(signature);
    (family, model << 8 | stepping)
}

/// An x86 program's processor on an ARM64 machine (15, 0x040A): what the
/// interpreter's CPUID says, as Windows on ARM's emulation's does.
pub const X86_LEVEL_REVISION: (u32, u32) = level_revision(default_cpuid(1, 0)[0]);

/// An x64 program's (21, 0x0001), from its CPUID.
pub const X64_LEVEL_REVISION: (u32, u32) = level_revision(x64_cpuid(1, 0)[0]);

/// SYSTEM_INFO's architecture, processor type, level and revision on an
/// ARM64 machine (`native`: GetNativeSystemInfo's, for a WOW64 program):
/// an x86 program is told of an x86 processor, and of an x64 machine;
/// an x64 one of an x64 processor (21, 1); an ARM64 one of the machine's
/// (12, type 0, MIDR's part number and revision). On an x64 machine
/// every program for Windows NT is told of the machine's processor (its
/// family and model << 8 | stepping), an x86 one as an x86 processor
/// (0, 586) save by GetNativeSystemInfo (9, 8664); a Windows 95 program's
/// answer stays OTW's own (`None`).
pub fn system_info(shared: &SharedState, native: bool) -> Option<[u32; 4]> {
    if !on_arm64(shared) {
        let processor = x64_machine();
        let (level, revision) = (u32::from(processor.level()), u32::from(processor.revision()));
        return match program(shared) {
            Program::X86 if !shared.needs_nt => None,
            Program::X86 if !native => Some([0, 586, level, revision]),
            _ => Some([9, 8664, level, revision]),
        };
    }
    Some(match program(shared) {
        Program::X86 => {
            let (level, revision) = X86_LEVEL_REVISION;
            [if native { 9 } else { 0 }, 586, level, revision]
        }
        Program::X64 => [9, 8664, X64_LEVEL_REVISION.0, X64_LEVEL_REVISION.1],
        Program::Arm64 => {
            let registers = arm().registers;
            [12, 0, u32::from(registers.level()), u32::from(registers.revision())]
        }
    })
}

/// The processor features a program is told of (IsProcessorFeaturePresent),
/// a mask of `PF_*` numbers: as its CPUID says them for x86 and x64
/// programs (the interpreter's; an x64 program's on an ARM64 machine adds
/// CMPXCHG16B), the processor's for an ARM64 one. On an x64 machine the
/// machine's processor's, the same for x86 and x64 programs, as Windows
/// tells them ([`x64_features`](crate::kernel::x64_features), #2704). Every
/// program is told of NX ([`PF_NX_ENABLED`]).
pub fn features(shared: &SharedState) -> u128 {
    if !on_arm64(shared) {
        return crate::kernel::memory::machine_features(None);
    }
    match program(shared) {
        Program::X86 => x86_features(default_cpuid(1, 0)) | 1 << PF_NX_ENABLED,
        Program::X64 => x86_features(x64_cpuid(1, 0)) | 1 << PF_NX_ENABLED,
        Program::Arm64 => arm().registers.features(),
    }
}

/// SYSTEM_PROCESSOR_INFORMATION's ProcessorFeatureBits on an ARM64
/// machine: Windows on ARM gave 0xA0000001 on both machines measured (a
/// Cobalt 100 and a Cobalt 200), to x64 and ARM64 programs alike; to an
/// x86 program 0.
const ARM64_FEATURE_BITS: u32 = 0xA000_0001;

/// NtQuerySystemInformation(SystemProcessorInformation) (`native`:
/// RtlGetNativeSystemInformation's, the machine's whatever the program):
/// architecture, level, revision, the processors (MaximumProcessors) and
/// the feature bits, 12 bytes. On an x64 machine the machine's processor,
/// an x86 program's architecture 0 save by RtlGetNativeSystemInformation.
pub fn processor_information(shared: &SharedState, native: bool) -> Option<[u8; 12]> {
    let registers = arm().registers;
    let x64 = x64_machine();
    let (architecture, level, revision, bits) = match program(shared) {
        Program::X86 if !on_arm64(shared) && !native => (0, x64.level(), x64.revision(), x64.features),
        _ if !on_arm64(shared) => (9, x64.level(), x64.revision(), x64.features),
        _ if native => (12, registers.level(), registers.revision(), ARM64_FEATURE_BITS),
        Program::Arm64 => (12, registers.level(), registers.revision(), ARM64_FEATURE_BITS),
        Program::X86 => (0, X86_LEVEL_REVISION.0 as u16, X86_LEVEL_REVISION.1 as u16, 0),
        Program::X64 => (9, X64_LEVEL_REVISION.0 as u16, X64_LEVEL_REVISION.1 as u16, ARM64_FEATURE_BITS),
    };
    let processors = shared.processors.clamp(1, 64) as u16;
    let mut out = [0u8; 12];
    for (at, half) in [architecture, level, revision, processors].into_iter().enumerate() {
        out[2 * at..2 * at + 2].copy_from_slice(&half.to_le_bytes());
    }
    out[8..12].copy_from_slice(&bits.to_le_bytes());
    Some(out)
}

/// PROCESSOR_IDENTIFIER, PROCESSOR_LEVEL and PROCESSOR_REVISION: the
/// machine's processor, for every program; on ARM64 "ARMv8 (64-bit)
/// Family 8 Model D84 Revision   1, MICROSOFT CORPORATION", "3460",
/// "0001", on x64 "Intel64 Family 6 Model 207 Stepping 2, GenuineIntel",
/// "6", "cf02".
pub fn variables(arm64: bool) -> [(&'static str, String); 3] {
    if !arm64 {
        let processor = x64_machine();
        return [
            ("PROCESSOR_IDENTIFIER", format!("{}, {}", processor.identifier(), processor.vendor())),
            ("PROCESSOR_LEVEL", processor.level().to_string()),
            ("PROCESSOR_REVISION", format!("{:04x}", processor.revision())),
        ];
    }
    let ArmMachine { registers, firmware } = arm();
    let mut identifier = registers.identifier();
    if !firmware.manufacturer().is_empty() {
        identifier = format!("{identifier}, {}", firmware.manufacturer());
    }
    [
        ("PROCESSOR_IDENTIFIER", identifier),
        ("PROCESSOR_LEVEL", registers.level().to_string()),
        ("PROCESSOR_REVISION", format!("{:04x}", registers.revision())),
    ]
}

/// A registry value the processor's keys hold.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Value {
    Sz(String),
    Dword(u32),
    Qword(u64),
    /// (type, bytes): REG_BINARY and REG_FULL_RESOURCE_DESCRIPTOR.
    Raw(u32, Vec<u8>),
}

/// Where Windows describes the machine.
pub const SYSTEM_KEY: &str = "HKEY_LOCAL_MACHINE\\HARDWARE\\DESCRIPTION\\System";

/// The values of `HARDWARE\DESCRIPTION\System\CentralProcessor\N` on an
/// ARM64 machine, the same in every program's view: the processor's
/// identifier, the firmware's maker and name for it and its clock, and
/// the registers programs read (`CP xxxx`), as Windows on ARM keeps them
/// (testdata/arch1339-windows.txt, arch1345-windows.txt). On an x64
/// machine (`arm64` false) x64 Windows' from CPUID: the identifier, the
/// brand string, the vendor, the feature set, the clock and the
/// signature; under Microsoft's hypervisor also the microcode update
/// values as Windows Server 2025 has them there ([`x64_update_values`]).
pub fn central_processor_values(arm64: bool) -> Vec<(String, Value)> {
    if !arm64 {
        let processor = x64_machine();
        let mut values = vec![
            ("Component Information".to_string(), Value::Raw(3, vec![0; 16])),
            ("Identifier".to_string(), Value::Sz(processor.identifier())),
            ("Configuration Data".to_string(), Value::Raw(9, [[0xFF; 8], [0; 8]].concat())),
            ("ProcessorNameString".to_string(), Value::Sz(processor.brand().to_string())),
            ("VendorIdentifier".to_string(), Value::Sz(processor.vendor().to_string())),
            ("FeatureSet".to_string(), Value::Dword(processor.feature_set())),
            ("~MHz".to_string(), Value::Dword(processor.mhz)),
        ];
        let update = if processor.hyper_v { x64_update_values(processor.vendor() == "GenuineIntel") } else { Vec::new() };
        let (before, after) = update.split_at(update.len().min(3));
        values.extend(before.iter().cloned());
        values.push(("CPU Family Model Stepping".to_string(), Value::Dword(processor.signature)));
        values.extend(after.iter().cloned());
        return values;
    }
    let ArmMachine { registers, firmware } = arm();
    let mut values = vec![
        ("Component Information".to_string(), Value::Raw(3, vec![0; 16])),
        ("Identifier".to_string(), Value::Sz(registers.identifier())),
        ("Configuration Data".to_string(), Value::Raw(9, [[0xFF; 8], [0; 8]].concat())),
        ("VendorIdentifier".to_string(), Value::Sz(firmware.manufacturer().to_string())),
        // (Its meaning is not documented: what both machines measured said.)
        ("FeatureSet".to_string(), Value::Dword(0x2000_0000)),
        ("~MHz".to_string(), Value::Dword(u32::from(firmware.mhz))),
    ];
    for (register, value) in registers.cp_values() {
        values.push((format!("CP {register:04X}"), Value::Qword(value)));
    }
    values.push(("ProcessorNameString".to_string(), Value::Sz(firmware.version().to_string())));
    values
}

/// The microcode update values of the CentralProcessor key, as Windows
/// Server 2025 has them under Microsoft's hypervisor on every runner
/// measured (testdata/cpu1361-windows.txt; the hypervisor does not tell
/// the revision: 0xFFFFFFFF): an Intel processor (`intel`) differs from an
/// AMD one in `Record Type`, `CPU Meta Data` and `Platform Specific Field
/// 1`. The first three come before `CPU Family Model Stepping`. Elsewhere
/// OTW leaves them out: the revision is MSR 0x8B's, which only the kernel
/// could read and which it does not (#1361).
pub fn x64_update_values(intel: bool) -> Vec<(String, Value)> {
    let unknown = Value::Raw(3, vec![0xFF; 4]);
    let intel = u32::from(intel);
    [
        ("Update Revision", unknown.clone()),
        ("Patch Source", Value::Dword(1)),
        ("Record Type", Value::Dword(1 + intel)),
        ("CPU Meta Data", Value::Dword(intel)),
        ("Firmware Record Version", Value::Dword(u32::MAX)),
        ("Previous Record Version", Value::Dword(u32::MAX)),
        ("Current Record Version", Value::Dword(u32::MAX)),
        ("Preferred Record Version", Value::Dword(0)),
        ("Patch Configuration Used", Value::Dword(0)),
        ("Update Status", Value::Dword(6)),
        ("Update Environment", Value::Dword(1)),
        ("Previous Update Revision", unknown),
        ("Platform Specific Field 1", Value::Dword(intel)),
    ]
    .into_iter()
    .map(|(name, value)| (name.to_string(), value))
    .collect()
}

/// `HARDWARE\DESCRIPTION\System`'s `Identifier` on an ARM64 machine.
pub const SYSTEM_IDENTIFIER: &str = "ARM processor family";

/// ... on an x64 one.
pub const X64_SYSTEM_IDENTIFIER: &str = "AT/AT COMPATIBLE";
