//! How fast an x86 CPU runs and how the kernel asks it for its highest
//! speed (#2271). The firmware hands each CPU over at some ratio (the base
//! one at best, the lowest with a "battery" boot setting) and nothing but
//! the operating system raises it: Intel's hardware-managed P-states (HWP),
//! Intel's P-states (Enhanced SpeedStep, IA32_PERF_CTL), AMD's CPPC
//! registers or AMD's hardware P-states, whichever CPUID promises.
//!
//! Pure: CPUID is a closure and the model-specific registers a trait
//! ([`Msrs`]) whose reads and writes can fail (the instruction faulted, or
//! there is no such thing to ask), so every decision and every value
//! written is tested on the host. The kernel's side is
//! `baremetal/src/cpu_speed.rs`.
//!
//! The layouts are those of Intel's Software Developer's Manual: volume 2,
//! "CPUID" (leaves 01H, 06H, 16H); volume 3, "Hardware-Controlled
//! Performance States (HWP)", "Enhanced Intel SpeedStep Technology",
//! "Opportunistic Processor Performance Operation" and "Performance and
//! Energy Bias Hint Support"; volume 4, "IA-32 Architectural MSRs" and the
//! tables of the Nehalem and Sandy Bridge microarchitectures
//! (MSR_PLATFORM_INFO, MSR_TURBO_RATIO_LIMIT, IA32_MISC_ENABLE's bits 20
//! and 38). AMD's are those of its Processor Programming Reference:
//! "CPUID Fn8000_0007_EDX", "CPUID Fn8000_0008_EBX", "MSRC001_0061 [P-state
//! Current Limit]", "MSRC001_0062 [P-state Control]", "MSRC001_0063
//! [P-state Status]", "MSRC001_02B0 [CPPC Capability 1]", "MSRC001_02B1
//! [CPPC Enable]" and "MSRC001_02B3 [CPPC Request]".

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

/// The model-specific registers read and written here.
pub mod msr {
    /// MSR_PLATFORM_INFO: bits 15:8 the highest ratio without turbo, bits
    /// 47:40 the lowest ("maximum efficiency") ratio.
    pub const PLATFORM_INFO: u32 = 0xCE;
    /// IA32_MPERF: counts at the base clock while the CPU runs.
    pub const MPERF: u32 = 0xE7;
    /// IA32_APERF: counts at the clock the CPU really runs at.
    pub const APERF: u32 = 0xE8;
    /// IA32_PERF_STATUS: bits 15:0 the P-state the CPU is in (its ratio in
    /// bits 15:8 since Sandy Bridge).
    pub const PERF_STATUS: u32 = 0x198;
    /// IA32_PERF_CTL: bits 15:0 the P-state asked for, bit 32 set keeps
    /// turbo off.
    pub const PERF_CTL: u32 = 0x199;
    /// IA32_MISC_ENABLE: bit 16 Enhanced SpeedStep on, bit 20 that bit
    /// locked, bit 38 turbo off.
    pub const MISC_ENABLE: u32 = 0x1A0;
    /// MSR_TURBO_RATIO_LIMIT: bits 7:0 the highest ratio with one core
    /// active.
    pub const TURBO_RATIO_LIMIT: u32 = 0x1AD;
    /// IA32_ENERGY_PERF_BIAS: bits 3:0, 0 the highest performance, 15 the
    /// most energy saved.
    pub const ENERGY_PERF_BIAS: u32 = 0x1B0;
    /// IA32_PM_ENABLE: bit 0 turns HWP on, and stays set until a reset.
    pub const PM_ENABLE: u32 = 0x770;
    /// IA32_HWP_CAPABILITIES: bits 7:0 the highest performance, 15:8 the
    /// guaranteed, 23:16 the most efficient, 31:24 the lowest.
    pub const HWP_CAPABILITIES: u32 = 0x771;
    /// IA32_HWP_REQUEST: bits 7:0 the minimum, 15:8 the maximum, 23:16
    /// the desired (0: the CPU chooses), 31:24 the energy-performance
    /// preference (0: performance), 41:32 the activity window (0: the
    /// CPU's), bit 42 the package's request instead of this one.
    pub const HWP_REQUEST: u32 = 0x774;
    /// AMD's P-state Current Limit: bits 2:0 the highest P-state allowed
    /// now (0 the fastest), bits 6:4 the slowest there is.
    pub const AMD_PSTATE_LIMIT: u32 = 0xC001_0061;
    /// AMD's P-state Control: bits 2:0 the P-state asked for.
    pub const AMD_PSTATE_CTL: u32 = 0xC001_0062;
    /// AMD's P-state Status: bits 2:0 the P-state the core is in.
    pub const AMD_PSTATE_STATUS: u32 = 0xC001_0063;
    /// AMD's CPPC Capability 1: bits 7:0 the lowest performance, 15:8 the
    /// lowest non-linear, 23:16 the nominal, 31:24 the highest.
    pub const AMD_CPPC_CAP1: u32 = 0xC001_02B0;
    /// AMD's CPPC Enable: bit 0, set until a reset.
    pub const AMD_CPPC_ENABLE: u32 = 0xC001_02B1;
    /// AMD's CPPC Request: bits 7:0 the maximum, 15:8 the minimum, 23:16
    /// the desired (0: the CPU chooses), 31:24 the energy-performance
    /// preference (0: performance).
    pub const AMD_CPPC_REQ: u32 = 0xC001_02B3;
}

const MISC_EIST: u64 = 1 << 16;
const MISC_EIST_LOCK: u64 = 1 << 20;
const MISC_TURBO_OFF: u64 = 1 << 38;
const PERF_CTL_TURBO_OFF: u64 = 1 << 32;

/// Whose CPU it is (CPUID leaf 0's twelve letters).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Vendor {
    Intel,
    Amd,
    #[default]
    Other,
}

/// What CPUID says of the CPU's speed control.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Features {
    pub vendor: Vendor,
    /// The family as it counts (with the extended family).
    pub family: u32,
    /// Leaf 1 ECX bit 31: a hypervisor runs this CPU, and its speed is
    /// the host's business.
    pub hypervisor: bool,
    /// Leaf 1 ECX bit 7: Enhanced Intel SpeedStep.
    pub eist: bool,
    /// Leaf 6 EAX bit 1: turbo is there and not turned off.
    pub turbo: bool,
    /// Leaf 6 EAX bit 7: HWP (IA32_PM_ENABLE, IA32_HWP_CAPABILITIES,
    /// IA32_HWP_REQUEST, IA32_HWP_STATUS).
    pub hwp: bool,
    /// Leaf 6 EAX bit 8: HWP's interrupt (never asked for here).
    pub hwp_notification: bool,
    /// Leaf 6 EAX bit 9: IA32_HWP_REQUEST's activity window.
    pub hwp_activity_window: bool,
    /// Leaf 6 EAX bit 10: its energy-performance preference.
    pub hwp_preference: bool,
    /// Leaf 6 EAX bit 11: IA32_HWP_REQUEST_PKG.
    pub hwp_package: bool,
    /// Leaf 6 ECX bit 0: IA32_MPERF and IA32_APERF (AMD's too).
    pub feedback: bool,
    /// Leaf 6 ECX bit 3: IA32_ENERGY_PERF_BIAS.
    pub energy_bias: bool,
    /// Leaf 0x16: the base, the highest and the bus clock in MHz (0: not
    /// said).
    pub base_mhz: u32,
    pub max_mhz: u32,
    pub bus_mhz: u32,
    /// AMD, leaf 0x80000008 EBX bit 27: the CPPC registers.
    pub amd_cppc: bool,
    /// AMD, leaf 0x80000007 EDX bit 7: the hardware P-state registers.
    pub amd_pstates: bool,
    /// AMD, leaf 0x80000007 EDX bit 9: core performance boost.
    pub amd_boost: bool,
}

impl Features {
    /// What `cpuid` (leaf, subleaf) says. A leaf above the highest the CPU
    /// has is not asked; the HWP, SpeedStep and turbo bits count on an
    /// Intel CPU only, AMD's on an AMD one.
    pub fn from_cpuid(cpuid: impl Fn(u32, u32) -> [u32; 4]) -> Self {
        let leaf0 = cpuid(0, 0);
        let mut name = [0u8; 12];
        for (at, word) in [leaf0[1], leaf0[3], leaf0[2]].into_iter().enumerate() {
            name[4 * at..4 * at + 4].copy_from_slice(&word.to_le_bytes());
        }
        let vendor = match &name {
            b"GenuineIntel" => Vendor::Intel,
            b"AuthenticAMD" => Vendor::Amd,
            _ => Vendor::Other,
        };
        let mut features = Features { vendor, ..Features::default() };
        if leaf0[0] >= 1 {
            let leaf1 = cpuid(1, 0);
            features.family = crate::processor::x86_identity(leaf1[0]).0;
            features.hypervisor = leaf1[2] & 1 << 31 != 0;
            features.eist = vendor == Vendor::Intel && leaf1[2] & 1 << 7 != 0;
        }
        if leaf0[0] >= 6 {
            let leaf6 = cpuid(6, 0);
            let intel = |bit: u32| vendor == Vendor::Intel && leaf6[0] & 1 << bit != 0;
            features.turbo = intel(1);
            features.hwp = intel(7);
            features.hwp_notification = intel(8);
            features.hwp_activity_window = intel(9);
            features.hwp_preference = intel(10);
            features.hwp_package = intel(11);
            features.feedback = vendor != Vendor::Other && leaf6[2] & 1 != 0;
            features.energy_bias = vendor == Vendor::Intel && leaf6[2] & 1 << 3 != 0;
        }
        if vendor == Vendor::Intel && leaf0[0] >= 0x16 {
            let leaf16 = cpuid(0x16, 0);
            features.base_mhz = leaf16[0] & 0xFFFF;
            features.max_mhz = leaf16[1] & 0xFFFF;
            features.bus_mhz = leaf16[2] & 0xFFFF;
        }
        if vendor == Vendor::Amd {
            let highest = cpuid(0x8000_0000, 0)[0];
            if highest >= 0x8000_0007 {
                let power = cpuid(0x8000_0007, 0)[3];
                features.amd_pstates = power & 1 << 7 != 0;
                features.amd_boost = power & 1 << 9 != 0;
            }
            features.amd_cppc = highest >= 0x8000_0008 && cpuid(0x8000_0008, 0)[1] & 1 << 27 != 0;
        }
        features
    }
}

/// A CPU's model-specific registers. A read answers `None` and a write
/// `false` when the instruction faulted (#GP: no such register, or a
/// value it refuses); nothing else happened then.
pub trait Msrs {
    fn read(&mut self, msr: u32) -> Option<u64>;
    fn write(&mut self, msr: u32, value: u64) -> bool;
}

/// Why a CPU's speed is left as the firmware set it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reason {
    /// A hypervisor runs the CPU: no register is touched.
    Hypervisor,
    /// Neither Intel's nor AMD's: no register is touched.
    UnknownVendor,
    /// CPUID promises no way to ask (no HWP and no SpeedStep; on AMD no
    /// CPPC and no hardware P-states).
    NoControl,
    /// SpeedStep is off and the firmware locked it off.
    SpeedStepLocked,
    /// The CPU's P-state values are not ratios as OTW knows them (the
    /// ratios of MSR_PLATFORM_INFO do not explain IA32_PERF_STATUS): a
    /// value written blind could name a voltage.
    UnknownPStates,
    /// This register faulted when read or written.
    Fault(u32),
}

/// How a CPU's speed is asked for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Method {
    /// Intel's hardware-managed P-states: the CPU chooses, between the
    /// lowest and the highest, for performance.
    Hwp,
    /// Intel's P-states: the highest ratio asked for in IA32_PERF_CTL.
    PStates,
    /// AMD's CPPC registers: as HWP.
    AmdCppc,
    /// AMD's hardware P-states: P0 asked for.
    AmdPStates,
    /// Nothing asked.
    Firmware(Reason),
}

/// What was found on a CPU and what was asked of it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Applied {
    pub method: Method,
    /// The ratio the firmware handed the CPU over at (IA32_PERF_STATUS
    /// bits 15:8), where it could be read as one.
    pub start_ratio: Option<u8>,
    /// The clock it ran at just before anything was asked, MHz, where
    /// the kernel measured it (IA32_APERF over IA32_MPERF; 0: not
    /// measured). Set by the caller of [`apply`].
    pub start_mhz: u32,
    /// MSR_PLATFORM_INFO's lowest and highest ratio without turbo.
    pub lowest_ratio: Option<u8>,
    pub base_ratio: Option<u8>,
    /// MSR_TURBO_RATIO_LIMIT's ratio with one core active, with turbo on.
    pub turbo_ratio: Option<u8>,
    /// The firmware turned turbo off (IA32_MISC_ENABLE bit 38); it is
    /// left off.
    pub turbo_off: bool,
    /// HWP's or CPPC's lowest and highest performance.
    pub levels: Option<(u8, u8)>,
    /// HWP or CPPC was on already when the CPU was handed over.
    pub was_on: bool,
    /// The request written: the register and its value.
    pub request: Option<(u32, u64)>,
    /// IA32_ENERGY_PERF_BIAS as the firmware left it, where the CPU has
    /// it; it is 0 (performance) now unless `bias_fault`.
    pub bias_before: Option<u8>,
    pub bias_fault: bool,
    /// The base clock (the time-stamp counter's) and the highest the CPU
    /// offers, MHz (0: not known).
    pub base_mhz: u32,
    pub highest_mhz: u32,
}

impl Applied {
    fn new(method: Method, base_mhz: u32) -> Self {
        Applied {
            method,
            start_ratio: None,
            start_mhz: 0,
            lowest_ratio: None,
            base_ratio: None,
            turbo_ratio: None,
            turbo_off: false,
            levels: None,
            was_on: false,
            request: None,
            bias_before: None,
            bias_fault: false,
            base_mhz,
            highest_mhz: 0,
        }
    }

    /// A ratio in MHz: the time-stamp counter runs at the base ratio.
    pub fn ratio_mhz(&self, ratio: u8) -> u32 {
        match self.base_ratio {
            Some(base) if base != 0 => (u64::from(self.base_mhz) * u64::from(ratio) / u64::from(base)) as u32,
            _ => 0,
        }
    }
}

/// IA32_HWP_REQUEST for the highest performance: the minimum the lowest
/// level, the maximum the highest, the CPU choosing between them (desired
/// 0) for performance (preference 0) over its own window (0), by this
/// request and not the package's (bit 42 clear).
pub const fn hwp_request(lowest: u8, highest: u8) -> u64 {
    lowest as u64 | (highest as u64) << 8
}

/// AMD's CPPC Request for the highest performance: the maximum the
/// highest level, the minimum the lowest, desired 0 and preference 0 as
/// [`hwp_request`].
pub const fn amd_cppc_request(lowest: u8, highest: u8) -> u64 {
    highest as u64 | (lowest as u64) << 8
}

/// IA32_PERF_CTL asking for `ratio`, turbo allowed, the rest as it was.
pub const fn perf_ctl(before: u64, ratio: u8) -> u64 {
    before & !(0xFFFF | PERF_CTL_TURBO_OFF) | (ratio as u64) << 8
}

/// Ask `msrs`' CPU for its highest performance, as `features` allows;
/// `tsc_mhz` is the time-stamp counter's measured clock. Under a
/// hypervisor or on an unknown vendor's CPU no register is read or
/// written. A register that faults ends the attempt there (HWP's enable
/// failing leaves SpeedStep to try).
pub fn apply(features: &Features, tsc_mhz: u32, msrs: &mut impl Msrs) -> Applied {
    // (The measured clock: IA32_MPERF counts at it, and leaf 0x16's is a
    // round figure.)
    let base_mhz = if tsc_mhz != 0 { tsc_mhz } else { features.base_mhz };
    let left = |reason| Applied::new(Method::Firmware(reason), base_mhz);
    if features.hypervisor {
        return left(Reason::Hypervisor);
    }
    match features.vendor {
        Vendor::Other => left(Reason::UnknownVendor),
        Vendor::Intel => intel(features, base_mhz, msrs),
        Vendor::Amd => amd(features, base_mhz, msrs),
    }
}

fn intel(features: &Features, base_mhz: u32, msrs: &mut impl Msrs) -> Applied {
    let mut applied = Applied::new(Method::Firmware(Reason::NoControl), base_mhz);
    if !features.hwp && !features.eist {
        return applied;
    }
    // The ratios (model-specific registers of family 6 since Nehalem; a
    // fault only leaves them unknown).
    let family6 = features.family == 6;
    let misc = msrs.read(msr::MISC_ENABLE);
    if let Some(info) = family6.then(|| msrs.read(msr::PLATFORM_INFO)).flatten() {
        applied.base_ratio = Some((info >> 8) as u8).filter(|&r| r != 0);
        applied.lowest_ratio = Some((info >> 40) as u8).filter(|&r| r != 0);
    }
    applied.turbo_off = misc.is_some_and(|m| m & MISC_TURBO_OFF != 0);
    if features.turbo && !applied.turbo_off && applied.base_ratio.is_some() {
        applied.turbo_ratio = msrs.read(msr::TURBO_RATIO_LIMIT).map(|limit| limit as u8).filter(|&r| Some(r) > applied.base_ratio);
    }
    let status = msrs.read(msr::PERF_STATUS);
    // (A ratio only where the low byte is none: older CPUs keep a voltage
    // there.)
    let highest_ratio = applied.turbo_ratio.or(applied.base_ratio);
    applied.start_ratio = status
        .filter(|s| s & 0xFF == 0)
        .map(|s| (s >> 8) as u8)
        .filter(|&r| r != 0 && applied.lowest_ratio.is_some_and(|low| r >= low) && highest_ratio.is_some_and(|high| r <= high));
    applied.highest_mhz = match highest_ratio {
        Some(ratio) => applied.ratio_mhz(ratio),
        None => features.max_mhz,
    };
    if features.energy_bias {
        if let Some(bias) = msrs.read(msr::ENERGY_PERF_BIAS) {
            applied.bias_before = Some(bias as u8 & 0xF);
            applied.bias_fault = bias & 0xF != 0 && !msrs.write(msr::ENERGY_PERF_BIAS, bias & !0xF);
        }
    }
    if features.hwp {
        match hwp(&mut applied, msrs) {
            Ok(()) => return applied,
            // (HWP could not be turned on: SpeedStep still rules.)
            Err(fault) if fault == msr::PM_ENABLE && features.eist => {}
            Err(fault) => {
                applied.method = Method::Firmware(Reason::Fault(fault));
                return applied;
            }
        }
    }
    applied.method = Method::Firmware(match speedstep(&mut applied, misc, status, msrs) {
        Ok(()) => return applied,
        Err(reason) => reason,
    });
    applied
}

/// HWP on, and the request written: `Err` the register that faulted.
fn hwp(applied: &mut Applied, msrs: &mut impl Msrs) -> Result<(), u32> {
    let enabled = msrs.read(msr::PM_ENABLE).ok_or(msr::PM_ENABLE)?;
    applied.was_on = enabled & 1 != 0;
    if !applied.was_on && !msrs.write(msr::PM_ENABLE, enabled | 1) {
        return Err(msr::PM_ENABLE);
    }
    let capabilities = msrs.read(msr::HWP_CAPABILITIES).ok_or(msr::HWP_CAPABILITIES)?;
    let (highest, lowest) = (capabilities as u8, (capabilities >> 24) as u8);
    applied.levels = Some((lowest, highest));
    let request = hwp_request(lowest.min(highest), highest);
    if !msrs.write(msr::HWP_REQUEST, request) {
        return Err(msr::HWP_REQUEST);
    }
    applied.request = Some((msr::HWP_REQUEST, request));
    applied.method = Method::Hwp;
    Ok(())
}

/// SpeedStep on (unless locked off) and the highest ratio asked for.
fn speedstep(applied: &mut Applied, misc: Option<u64>, status: Option<u64>, msrs: &mut impl Msrs) -> Result<(), Reason> {
    let misc = misc.ok_or(Reason::Fault(msr::MISC_ENABLE))?;
    // The values must be ratios: the CPU's own state reads as one.
    status.ok_or(Reason::Fault(msr::PERF_STATUS))?;
    let (Some(_), Some(ratio)) = (applied.start_ratio, applied.turbo_ratio.or(applied.base_ratio)) else {
        return Err(Reason::UnknownPStates);
    };
    if misc & MISC_EIST == 0 {
        if misc & MISC_EIST_LOCK != 0 {
            return Err(Reason::SpeedStepLocked);
        }
        if !msrs.write(msr::MISC_ENABLE, misc | MISC_EIST) {
            return Err(Reason::Fault(msr::MISC_ENABLE));
        }
    }
    let before = msrs.read(msr::PERF_CTL).ok_or(Reason::Fault(msr::PERF_CTL))?;
    let request = perf_ctl(before, ratio);
    if !msrs.write(msr::PERF_CTL, request) {
        return Err(Reason::Fault(msr::PERF_CTL));
    }
    applied.request = Some((msr::PERF_CTL, request));
    applied.method = Method::PStates;
    Ok(())
}

fn amd(features: &Features, base_mhz: u32, msrs: &mut impl Msrs) -> Applied {
    let mut applied = Applied::new(Method::Firmware(Reason::NoControl), base_mhz);
    let fault = |applied: &mut Applied, register| applied.method = Method::Firmware(Reason::Fault(register));
    if features.amd_cppc {
        let Some(enabled) = msrs.read(msr::AMD_CPPC_ENABLE) else {
            fault(&mut applied, msr::AMD_CPPC_ENABLE);
            return applied;
        };
        applied.was_on = enabled & 1 != 0;
        if !applied.was_on && !msrs.write(msr::AMD_CPPC_ENABLE, enabled | 1) {
            fault(&mut applied, msr::AMD_CPPC_ENABLE);
            return applied;
        }
        let Some(capabilities) = msrs.read(msr::AMD_CPPC_CAP1) else {
            fault(&mut applied, msr::AMD_CPPC_CAP1);
            return applied;
        };
        let (lowest, highest) = (capabilities as u8, (capabilities >> 24) as u8);
        applied.levels = Some((lowest, highest));
        let request = amd_cppc_request(lowest.min(highest), highest);
        if !msrs.write(msr::AMD_CPPC_REQ, request) {
            fault(&mut applied, msr::AMD_CPPC_REQ);
            return applied;
        }
        applied.request = Some((msr::AMD_CPPC_REQ, request));
        applied.method = Method::AmdCppc;
    } else if features.amd_pstates {
        let Some(status) = msrs.read(msr::AMD_PSTATE_STATUS) else {
            fault(&mut applied, msr::AMD_PSTATE_STATUS);
            return applied;
        };
        // (Already in P0: nothing to write.)
        if status & 7 != 0 {
            if !msrs.write(msr::AMD_PSTATE_CTL, 0) {
                fault(&mut applied, msr::AMD_PSTATE_CTL);
                return applied;
            }
            applied.request = Some((msr::AMD_PSTATE_CTL, 0));
        }
        applied.method = Method::AmdPStates;
    }
    applied
}

/// The clock a CPU ran at while it ran, in MHz: IA32_APERF's count over
/// IA32_MPERF's between two looks, times the base clock. `None` when it
/// did not run (or the counters do not count).
pub fn running_mhz(base_mhz: u32, aperf: (u64, u64), mperf: (u64, u64)) -> Option<u32> {
    let actual = aperf.1.wrapping_sub(aperf.0);
    let reference = mperf.1.wrapping_sub(mperf.0);
    if actual == 0 || reference == 0 {
        return None;
    }
    let mhz = (u128::from(base_mhz) * u128::from(actual) + u128::from(reference) / 2) / u128::from(reference);
    Some(mhz.min(u128::from(u32::MAX)) as u32)
}

impl Reason {
    fn text(&self) -> String {
        match self {
            Reason::Hypervisor => String::from("a hypervisor runs this CPU"),
            Reason::UnknownVendor => String::from("not an Intel or AMD CPU"),
            Reason::NoControl => String::from("the CPU offers no speed control"),
            Reason::SpeedStepLocked => String::from("SpeedStep is locked off by the firmware"),
            Reason::UnknownPStates => String::from("this CPU's P-states are not ones OTW knows"),
            Reason::Fault(register) => format!("register {register:#x} refused"),
        }
    }
}

impl Method {
    /// "HWP", "P-states", ..., "left as the firmware set it: why".
    pub fn text(&self) -> String {
        match self {
            Method::Hwp => String::from("HWP"),
            Method::PStates => String::from("P-states"),
            Method::AmdCppc => String::from("AMD CPPC"),
            Method::AmdPStates => String::from("AMD P-states"),
            Method::Firmware(reason) => format!("left as the firmware set it: {}", reason.text()),
        }
    }
}

fn mhz_text(mhz: u32) -> String {
    if mhz == 0 {
        String::from("not known")
    } else {
        format!("{mhz} MHz")
    }
}

impl Applied {
    /// What the firmware handed over, for the log and the About page:
    /// "800 MHz", with "HWP on" or "energy bias 6" where that was so.
    fn start_text(&self) -> String {
        let mut text = match self.start_ratio {
            _ if self.start_mhz != 0 => format!("{} MHz measured", self.start_mhz),
            Some(ratio) => mhz_text(self.ratio_mhz(ratio)),
            None => String::from("speed not known"),
        };
        if self.was_on {
            text += match self.method {
                Method::AmdCppc => ", CPPC on",
                _ => ", HWP on",
            };
        }
        if let Some(bias) = self.bias_before {
            text += &format!(", energy bias {bias}");
        }
        text
    }

    /// The CPU's line in the boot log.
    pub fn log_line(&self, cpu: usize) -> String {
        let mut line = format!("CPU {cpu} speed: {}; highest {}, base {}", self.method.text(), mhz_text(self.highest_mhz), mhz_text(self.base_mhz));
        if let (Some(low), Some(base)) = (self.lowest_ratio, self.base_ratio) {
            line += &format!("; ratios {low} to {base}");
            match self.turbo_ratio {
                Some(turbo) => line += &format!(", turbo {turbo}"),
                None if self.turbo_off => line += ", turbo off in the firmware",
                None => line += ", no turbo",
            }
        }
        if let Some((lowest, highest)) = self.levels {
            line += &format!("; levels {lowest} to {highest}");
        }
        if let Some((register, value)) = self.request {
            line += &format!("; wrote {value:#x} to {register:#x}");
        }
        if self.bias_fault {
            line += "; energy bias refused";
        }
        line + &format!("; the firmware left: {}", self.start_text())
    }
}

/// Settings' About page's "Processor speed" row for the CPUs in order
/// (`None`: one that never reported), with the clock each ran at in the
/// last second and the fastest seen since the start (MHz; 0: not known,
/// shown as "-"). The first line is what the owner of a slow computer
/// reads: the method, or why there is none.
pub fn about(cpus: &[Option<Applied>], now: &[u32], fastest: &[u32]) -> String {
    let Some(first) = cpus.iter().flatten().next() else {
        return String::from("not looked at");
    };
    let mut lines = vec![format!("{}; highest {}, base {}", first.method.text(), mhz_text(first.highest_mhz), mhz_text(first.base_mhz))];
    if first.turbo_off {
        lines[0] += ", turbo off in the firmware";
    }
    // CPUs that differ from the first (another method, or none).
    for (cpu, applied) in cpus.iter().enumerate() {
        match applied {
            Some(applied) if applied.method != first.method => lines.push(format!("CPU {cpu}: {}", applied.method.text())),
            None => lines.push(format!("CPU {cpu}: not looked at")),
            _ => {}
        }
    }
    let list = |values: &[u32]| {
        let rows: Vec<String> = values
            .chunks(8)
            .map(|row| row.iter().map(|&mhz| if mhz == 0 { String::from("-") } else { format!("{mhz}") }).collect::<Vec<_>>().join(" "))
            .collect();
        rows.join("\n")
    };
    if now.iter().any(|&mhz| mhz != 0) {
        lines.push(format!("now, MHz of each CPU while it ran in the last second:\n{}", list(now)));
        lines.push(format!("fastest since the start, MHz:\n{}", list(fastest)));
    } else {
        lines.push(String::from("the running speed cannot be read on this CPU"));
    }
    lines.push(format!("the firmware left: {}", first.start_text()));
    lines.join("\n")
}

/// Where a guarded register access resumes after a fault: `guards` are
/// the addresses of the kernel's guarded `rdmsr` and `wrmsr` instructions,
/// each with where its function answers "faulted". Only a general
/// protection fault (vector 13) in kernel code at exactly one of them is
/// recovered; any other fault is the kernel's end as before.
pub fn fault_resume(vector: u64, from_program: bool, rip: u64, guards: &[(u64, u64)]) -> Option<u64> {
    if vector != 13 || from_program {
        return None;
    }
    guards.iter().find(|&&(at, _)| at == rip).map(|&(_, resume)| resume)
}

/// Whether a CPU's timer interrupt number `tick` (1000 a second, counted
/// from 1) is one at which it looks at its clock: once a second.
pub const fn sample_due(tick: u64) -> bool {
    tick % 1000 == 0
}
