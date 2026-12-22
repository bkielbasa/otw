//! The processor each kind of program is told of on an ARM64 machine, as Windows on ARM tells it (#1339, #1345): SYSTEM_INFO, IsProcessorFeaturePresent, SystemProcessorInformation, the PROCESSOR_* variables and the CentralProcessor key. On an x64 machine OTW's answers stay its own (the functions here say `None`).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::kernel::processor::{x86_features, x86_identity, ArmRegisters, FirmwareProcessor};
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
/// (12, type 0, MIDR's part number and revision).
pub fn system_info(shared: &SharedState, native: bool) -> Option<[u32; 4]> {
    if !on_arm64(shared) {
        return None;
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
/// CMPXCHG16B), the processor's for an ARM64 one.
pub fn features(shared: &SharedState) -> u128 {
    if !on_arm64(shared) {
        return x86_features(default_cpuid(1, 0));
    }
    match program(shared) {
        Program::X86 => x86_features(default_cpuid(1, 0)),
        Program::X64 => x86_features(x64_cpuid(1, 0)),
        Program::Arm64 => arm().registers.features(),
    }
}

/// SYSTEM_PROCESSOR_INFORMATION's ProcessorFeatureBits on an ARM64
/// machine: Windows on ARM gave 0xA0000001 on both machines measured (a
/// Cobalt 100 and a Cobalt 200), to x64 and ARM64 programs alike; to an
/// x86 program 0.
const ARM64_FEATURE_BITS: u32 = 0xA000_0001;

/// NtQuerySystemInformation(SystemProcessorInformation) on an ARM64
/// machine (`native`: RtlGetNativeSystemInformation's, the machine's
/// whatever the program): architecture, level, revision, the processors
/// (MaximumProcessors) and the feature bits, 12 bytes.
pub fn processor_information(shared: &SharedState, native: bool) -> Option<[u8; 12]> {
    if !on_arm64(shared) {
        return None;
    }
    let registers = arm().registers;
    let (architecture, level, revision, bits) = match program(shared) {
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

/// PROCESSOR_IDENTIFIER, PROCESSOR_LEVEL and PROCESSOR_REVISION on an
/// ARM64 machine (`None` on an x64 one): the machine's processor, for
/// every program ("ARMv8 (64-bit) Family 8 Model D84 Revision   1,
/// MICROSOFT CORPORATION", "3460", "0001").
pub fn variables(arm64: bool) -> Option<[(&'static str, String); 3]> {
    if !arm64 {
        return None;
    }
    let ArmMachine { registers, firmware } = arm();
    let mut identifier = registers.identifier();
    if !firmware.manufacturer().is_empty() {
        identifier = format!("{identifier}, {}", firmware.manufacturer());
    }
    Some([
        ("PROCESSOR_IDENTIFIER", identifier),
        ("PROCESSOR_LEVEL", registers.level().to_string()),
        ("PROCESSOR_REVISION", format!("{:04x}", registers.revision())),
    ])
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
/// (testdata/arch1339-windows.txt, arch1345-windows.txt).
pub fn central_processor_values() -> Vec<(String, Value)> {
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

/// `HARDWARE\DESCRIPTION\System`'s `Identifier` on an ARM64 machine.
pub const SYSTEM_IDENTIFIER: &str = "ARM processor family";
