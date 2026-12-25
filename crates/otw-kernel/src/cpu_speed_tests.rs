//! Which way a CPU is asked for its highest speed for which CPUID and
//! registers, the exact values written, and the clock arithmetic (#2271).
//! The CPUs here are made up from the manuals' layouts (cited where each
//! value is built), not read off machines.

use crate::cpu_speed::{about, amd_cppc_request, apply, fault_resume, hwp_request, msr, perf_ctl, running_mhz, sample_due};
use crate::cpu_speed::{Applied, Features, Method, Msrs, Reason, Vendor};

/// CPUID from a table of leaves (a leaf not listed reads zero).
fn cpuid(table: &[(u32, [u32; 4])]) -> impl Fn(u32, u32) -> [u32; 4] + '_ {
    move |leaf, _| table.iter().find(|(l, _)| *l == leaf).map_or([0; 4], |(_, words)| *words)
}

/// Leaf 0: the highest leaf and the vendor's twelve letters (EBX, EDX,
/// ECX).
fn leaf0(highest: u32, vendor: &[u8; 12]) -> (u32, [u32; 4]) {
    let word = |at: usize| u32::from_le_bytes([vendor[at], vendor[at + 1], vendor[at + 2], vendor[at + 3]]);
    (0, [highest, word(0), word(8), word(4)])
}

const HYPERVISOR: u32 = 1 << 31;
const EIST: u32 = 1 << 7;
/// Leaf 6 EAX: turbo, HWP, its notification, activity window, preference
/// and package request.
const TURBO: u32 = 1 << 1;
const HWP: u32 = 1 << 7;
const HWP_ALL: u32 = HWP | 1 << 8 | 1 << 9 | 1 << 10 | 1 << 11;
/// Leaf 6 ECX: APERF/MPERF, the energy bias.
const FEEDBACK: u32 = 1;
const BIAS: u32 = 1 << 3;

/// Registers with values; some fault when read or written. Every access
/// is counted and every write kept.
#[derive(Default)]
struct Fake {
    values: Vec<(u32, u64)>,
    read_faults: Vec<u32>,
    write_faults: Vec<u32>,
    reads: Vec<u32>,
    writes: Vec<(u32, u64)>,
}

impl Fake {
    fn new(values: &[(u32, u64)]) -> Self {
        Fake { values: values.to_vec(), ..Fake::default() }
    }
}

impl Msrs for Fake {
    fn read(&mut self, register: u32) -> Option<u64> {
        self.reads.push(register);
        if self.read_faults.contains(&register) {
            return None;
        }
        self.values.iter().find(|(r, _)| *r == register).map(|&(_, value)| value)
    }

    fn write(&mut self, register: u32, value: u64) -> bool {
        if self.write_faults.contains(&register) {
            return false;
        }
        self.writes.push((register, value));
        match self.values.iter_mut().find(|(r, _)| *r == register) {
            Some(slot) => slot.1 = value,
            None => self.values.push((register, value)),
        }
        true
    }
}

/// MSR_PLATFORM_INFO: the lowest ratio in bits 47:40, the base in 15:8.
const fn platform_info(lowest: u64, base: u64) -> u64 {
    lowest << 40 | base << 8
}

/// IA32_HWP_CAPABILITIES: highest, guaranteed, most efficient, lowest
/// from bit 0 up, a byte each.
const fn hwp_capabilities(highest: u64, guaranteed: u64, efficient: u64, lowest: u64) -> u64 {
    highest | guaranteed << 8 | efficient << 16 | lowest << 24
}

/// A mobile Intel CPU with HWP: ratios 4 to 18, turbo 40, handed over at
/// ratio 8 with an energy bias of 6.
fn hwp_laptop() -> (Vec<(u32, [u32; 4])>, Fake) {
    let table = vec![
        leaf0(0x16, b"GenuineIntel"),
        (1, [0x806EA, 0, EIST, 0]),
        (6, [TURBO | HWP_ALL, 0, FEEDBACK | BIAS, 0]),
        (0x16, [1800, 4000, 100, 0]),
    ];
    let registers = Fake::new(&[
        (msr::PLATFORM_INFO, platform_info(4, 18)),
        (msr::TURBO_RATIO_LIMIT, 0x2525_2828),
        (msr::MISC_ENABLE, 1 << 16),
        (msr::PERF_STATUS, 0x0000_1F40_0000_0800),
        (msr::ENERGY_PERF_BIAS, 6),
        (msr::PM_ENABLE, 0),
        (msr::HWP_CAPABILITIES, hwp_capabilities(40, 18, 8, 1)),
        (msr::HWP_REQUEST, 0x8000_FF01),
    ]);
    (table, registers)
}

/// An Intel CPU with SpeedStep and no HWP: ratios 8 to 25, turbo 32,
/// handed over at 25 with turbo held off in IA32_PERF_CTL.
fn speedstep_cpu() -> (Vec<(u32, [u32; 4])>, Fake) {
    let table = vec![leaf0(0xD, b"GenuineIntel"), (1, [0x206A7, 0, EIST, 0]), (6, [TURBO, 0, FEEDBACK, 0])];
    let registers = Fake::new(&[
        (msr::PLATFORM_INFO, platform_info(8, 25)),
        (msr::TURBO_RATIO_LIMIT, 0x1D1D_1E20),
        (msr::MISC_ENABLE, 1 << 16),
        (msr::PERF_STATUS, 0x0000_2000_0000_1900),
        (msr::PERF_CTL, 1 << 32 | 0x0800),
    ]);
    (table, registers)
}

fn amd_table(power: u32, cppc: bool) -> Vec<(u32, [u32; 4])> {
    vec![
        leaf0(0x10, b"AuthenticAMD"),
        (1, [0x00A2_0F12, 0, 0, 0]),
        (6, [0, 0, FEEDBACK, 0]),
        (0x8000_0000, [0x8000_0020, 0, 0, 0]),
        (0x8000_0007, [0, 0, 0, power]),
        (0x8000_0008, [0, if cppc { 1 << 27 } else { 0 }, 0, 0]),
    ]
}

fn run(table: &[(u32, [u32; 4])], registers: &mut Fake, tsc_mhz: u32) -> Applied {
    apply(&Features::from_cpuid(cpuid(table)), tsc_mhz, registers)
}

#[test]
fn cpuid_bits_are_the_features() {
    let (table, _) = hwp_laptop();
    let features = Features::from_cpuid(cpuid(&table));
    assert_eq!(
        features,
        Features {
            vendor: Vendor::Intel,
            family: 6,
            eist: true,
            turbo: true,
            hwp: true,
            hwp_notification: true,
            hwp_activity_window: true,
            hwp_preference: true,
            hwp_package: true,
            feedback: true,
            energy_bias: true,
            base_mhz: 1800,
            max_mhz: 4000,
            bus_mhz: 100,
            ..Features::default()
        }
    );
    // Each bit of leaf 6 and leaf 1 alone.
    let one = |eax6: u32, ecx6: u32, ecx1: u32| {
        Features::from_cpuid(cpuid(&[leaf0(6, b"GenuineIntel"), (1, [0x806EA, 0, ecx1, 0]), (6, [eax6, 0, ecx6, 0])]))
    };
    let plain = Features { vendor: Vendor::Intel, family: 6, ..Features::default() };
    let cases: [(u32, u32, u32, Features); 10] = [
        (1 << 1, 0, 0, Features { turbo: true, ..plain }),
        (1 << 7, 0, 0, Features { hwp: true, ..plain }),
        (1 << 8, 0, 0, Features { hwp_notification: true, ..plain }),
        (1 << 9, 0, 0, Features { hwp_activity_window: true, ..plain }),
        (1 << 10, 0, 0, Features { hwp_preference: true, ..plain }),
        (1 << 11, 0, 0, Features { hwp_package: true, ..plain }),
        (0, 1, 0, Features { feedback: true, ..plain }),
        (0, 1 << 3, 0, Features { energy_bias: true, ..plain }),
        (0, 0, EIST, Features { eist: true, ..plain }),
        (0, 0, HYPERVISOR, Features { hypervisor: true, ..plain }),
    ];
    for (eax6, ecx6, ecx1, expected) in cases {
        assert_eq!(one(eax6, ecx6, ecx1), expected, "leaf 6 EAX {eax6:#x} ECX {ecx6:#x}, leaf 1 ECX {ecx1:#x}");
    }
    // A leaf above the highest is not asked: leaf 6's bits with a highest
    // leaf of 5 are another leaf's.
    let short = Features::from_cpuid(cpuid(&[leaf0(5, b"GenuineIntel"), (1, [0x6F2, 0, 0, 0]), (6, [HWP_ALL, 0, FEEDBACK, 0])]));
    assert_eq!(short, plain);
}

#[test]
fn amd_and_other_vendors_bits() {
    // Hardware P-states (bit 7) and boost (bit 9) of leaf 0x80000007 EDX,
    // CPPC of leaf 0x80000008 EBX bit 27.
    let features = Features::from_cpuid(cpuid(&amd_table(1 << 7 | 1 << 9, true)));
    assert_eq!(
        features,
        Features { vendor: Vendor::Amd, family: 0x19, feedback: true, amd_cppc: true, amd_pstates: true, amd_boost: true, ..Features::default() }
    );
    let legacy = Features::from_cpuid(cpuid(&amd_table(1 << 7, false)));
    assert!(legacy.amd_pstates && !legacy.amd_cppc && !legacy.amd_boost);
    // Intel's bits on an AMD CPU mean nothing here, and AMD's on Intel.
    let mut odd = amd_table(0, false);
    odd[1] = (1, [0x00A2_0F12, 0, EIST, 0]);
    odd[2] = (6, [HWP_ALL | TURBO, 0, BIAS, 0]);
    let odd = Features::from_cpuid(cpuid(&odd));
    assert_eq!(odd, Features { vendor: Vendor::Amd, family: 0x19, ..Features::default() });
    let intel = Features::from_cpuid(cpuid(&[leaf0(6, b"GenuineIntel"), (0x8000_0000, [0x8000_0008, 0, 0, 0]), (0x8000_0007, [0, 0, 0, 1 << 7]), (0x8000_0008, [0, 1 << 27, 0, 0])]));
    assert!(!intel.amd_cppc && !intel.amd_pstates);
    let other = Features::from_cpuid(cpuid(&[leaf0(6, b"CentaurHauls"), (1, [0x6F2, 0, EIST, 0]), (6, [HWP_ALL, 0, FEEDBACK | BIAS, 0])]));
    assert_eq!(other, Features { vendor: Vendor::Other, family: 6, ..Features::default() });
}

#[test]
fn the_requests_are_laid_out_as_the_manuals_say() {
    // IA32_HWP_REQUEST: minimum 7:0, maximum 15:8, desired 23:16,
    // preference 31:24, window 41:32, package bit 42: all zero above 15.
    assert_eq!(hwp_request(1, 40), 0x2801);
    assert_eq!(hwp_request(6, 0xFF), 0xFF06);
    // AMD's CPPC Request: maximum 7:0, minimum 15:8, desired 23:16,
    // preference 31:24.
    assert_eq!(amd_cppc_request(13, 166), 0x0DA6);
    // IA32_PERF_CTL: the ratio in 15:8, bit 32 (turbo held off) cleared,
    // everything else as it was.
    assert_eq!(perf_ctl(0, 32), 0x2000);
    assert_eq!(perf_ctl(1 << 32 | 0x08FF, 32), 0x2000);
    assert_eq!(perf_ctl(0xAB00_0002_0001_1234, 25), 0xAB00_0002_0001_1900);
}

#[test]
fn intel_with_hwp_enables_it_and_asks_for_everything() {
    let (table, mut registers) = hwp_laptop();
    let applied = run(&table, &mut registers, 1800);
    assert_eq!(applied.method, Method::Hwp);
    // The bias to performance, HWP on, then the request: lowest 1 to
    // highest 40, the CPU choosing, for performance.
    assert_eq!(registers.writes, [(msr::ENERGY_PERF_BIAS, 0), (msr::PM_ENABLE, 1), (msr::HWP_REQUEST, 0x2801)]);
    assert_eq!(applied.request, Some((msr::HWP_REQUEST, 0x2801)));
    assert_eq!((applied.lowest_ratio, applied.base_ratio, applied.turbo_ratio), (Some(4), Some(18), Some(40)));
    assert_eq!((applied.start_ratio, applied.levels, applied.was_on), (Some(8), Some((1, 40)), false));
    assert_eq!((applied.bias_before, applied.bias_fault, applied.turbo_off), (Some(6), false, false));
    assert_eq!((applied.base_mhz, applied.highest_mhz, applied.ratio_mhz(8)), (1800, 4000, 800));
    // IA32_PERF_CTL is not written with HWP, nor IA32_MISC_ENABLE.
    assert!(registers.writes.iter().all(|(r, _)| *r != msr::PERF_CTL && *r != msr::MISC_ENABLE));
}

#[test]
fn hwp_the_firmware_turned_on_is_not_enabled_again() {
    // IA32_PM_ENABLE is write-once: a second write of it may fault.
    let (table, mut registers) = hwp_laptop();
    registers.write(msr::PM_ENABLE, 1);
    registers.write(msr::ENERGY_PERF_BIAS, 0);
    registers.writes.clear();
    registers.write_faults.push(msr::PM_ENABLE);
    let applied = run(&table, &mut registers, 1800);
    assert_eq!(applied.method, Method::Hwp);
    assert!(applied.was_on);
    // (The bias was performance already: not written either.)
    assert_eq!(registers.writes, [(msr::HWP_REQUEST, 0x2801)]);
}

#[test]
fn intel_with_speedstep_alone_asks_for_the_turbo_ratio() {
    let (table, mut registers) = speedstep_cpu();
    let applied = run(&table, &mut registers, 2494);
    assert_eq!(applied.method, Method::PStates);
    // Ratio 32 (MSR_TURBO_RATIO_LIMIT's first byte), turbo's hold-off
    // bit cleared.
    assert_eq!(registers.writes, [(msr::PERF_CTL, 0x2000)]);
    assert_eq!((applied.start_ratio, applied.turbo_ratio, applied.levels), (Some(25), Some(32), None));
    // 2494 MHz at ratio 25: ratio 32 is 3192 MHz.
    assert_eq!((applied.base_mhz, applied.highest_mhz), (2494, 3192));
    // No HWP register is touched on a CPU without HWP, nor the bias it
    // does not have.
    for register in [msr::PM_ENABLE, msr::HWP_CAPABILITIES, msr::HWP_REQUEST, msr::ENERGY_PERF_BIAS] {
        assert!(!registers.reads.contains(&register), "{register:#x} read");
    }
}

#[test]
fn turbo_the_firmware_turned_off_stays_off() {
    // IA32_MISC_ENABLE bit 38 set: CPUID leaf 6 EAX bit 1 reads clear.
    let (mut table, mut registers) = speedstep_cpu();
    table[2] = (6, [0, 0, FEEDBACK, 0]);
    registers.write(msr::MISC_ENABLE, 1 << 16 | 1 << 38);
    registers.write(msr::PERF_CTL, 0x0800);
    registers.writes.clear();
    let applied = run(&table, &mut registers, 2494);
    assert_eq!(applied.method, Method::PStates);
    // The base ratio, 25; IA32_MISC_ENABLE is left alone.
    assert_eq!(registers.writes, [(msr::PERF_CTL, 0x1900)]);
    assert_eq!((applied.turbo_ratio, applied.turbo_off, applied.highest_mhz), (None, true, 2494));
    assert!(!registers.reads.contains(&msr::TURBO_RATIO_LIMIT));
}

#[test]
fn speedstep_off_is_turned_on_unless_locked() {
    let (table, mut registers) = speedstep_cpu();
    registers.write(msr::MISC_ENABLE, 1 << 22);
    registers.writes.clear();
    let applied = run(&table, &mut registers, 2494);
    assert_eq!(applied.method, Method::PStates);
    assert_eq!(registers.writes, [(msr::MISC_ENABLE, 1 << 22 | 1 << 16), (msr::PERF_CTL, 0x2000)]);

    // Bit 20 locks bit 16: nothing is written.
    let (table, mut registers) = speedstep_cpu();
    registers.write(msr::MISC_ENABLE, 1 << 20);
    registers.writes.clear();
    let applied = run(&table, &mut registers, 2494);
    assert_eq!(applied.method, Method::Firmware(Reason::SpeedStepLocked));
    assert!(registers.writes.is_empty());
    assert_eq!(applied.request, None);
}

#[test]
fn p_states_that_are_not_ratios_are_left_alone() {
    // A CPU whose IA32_PERF_STATUS holds a voltage in its low byte.
    let (table, mut registers) = speedstep_cpu();
    registers.write(msr::PERF_STATUS, 0x0A27);
    registers.writes.clear();
    let applied = run(&table, &mut registers, 2494);
    assert_eq!(applied.method, Method::Firmware(Reason::UnknownPStates));
    assert!(registers.writes.is_empty());

    // A state outside the ratios MSR_PLATFORM_INFO names.
    let (table, mut registers) = speedstep_cpu();
    registers.write(msr::PERF_STATUS, 0x4000);
    registers.writes.clear();
    assert_eq!(run(&table, &mut registers, 2494).method, Method::Firmware(Reason::UnknownPStates));
    assert!(registers.writes.is_empty());

    // A family other than 6: MSR_PLATFORM_INFO is not even read.
    let table = [leaf0(6, b"GenuineIntel"), (1, [0xF41, 0, EIST, 0]), (6, [0, 0, 0, 0])];
    let mut registers = Fake::new(&[(msr::MISC_ENABLE, 1 << 16), (msr::PERF_STATUS, 0x0E2A)]);
    let applied = run(&table, &mut registers, 3000);
    assert_eq!(applied.method, Method::Firmware(Reason::UnknownPStates));
    assert!(!registers.reads.contains(&msr::PLATFORM_INFO) && !registers.reads.contains(&msr::TURBO_RATIO_LIMIT));
    assert!(registers.writes.is_empty());

    // Neither HWP nor SpeedStep: nothing read at all.
    let table = [leaf0(6, b"GenuineIntel"), (1, [0x6F2, 0, 0, 0]), (6, [0, 0, FEEDBACK, 0])];
    let mut registers = Fake::default();
    assert_eq!(run(&table, &mut registers, 2000).method, Method::Firmware(Reason::NoControl));
    assert_eq!((registers.reads.len(), registers.writes.len()), (0, 0));
}

#[test]
fn amd_with_cppc_enables_it_and_asks_for_everything() {
    // CPPC Capability 1: lowest 13, lowest non-linear 40, nominal 120,
    // highest 166, from bit 0 up.
    let mut registers = Fake::new(&[(msr::AMD_CPPC_ENABLE, 0), (msr::AMD_CPPC_CAP1, 0xA678_280D)]);
    let applied = run(&amd_table(1 << 7 | 1 << 9, true), &mut registers, 3394);
    assert_eq!(applied.method, Method::AmdCppc);
    assert_eq!(registers.writes, [(msr::AMD_CPPC_ENABLE, 1), (msr::AMD_CPPC_REQ, 0x0DA6)]);
    assert_eq!((applied.levels, applied.was_on, applied.base_mhz, applied.highest_mhz), (Some((13, 166)), false, 3394, 0));
    // No Intel register on an AMD CPU, and not the P-state ones with CPPC.
    for register in [msr::PM_ENABLE, msr::HWP_REQUEST, msr::PERF_CTL, msr::MISC_ENABLE, msr::PLATFORM_INFO, msr::AMD_PSTATE_CTL, msr::AMD_PSTATE_STATUS] {
        assert!(!registers.reads.contains(&register), "{register:#x} read");
    }
    // On already: only the request.
    let mut registers = Fake::new(&[(msr::AMD_CPPC_ENABLE, 1), (msr::AMD_CPPC_CAP1, 0xA678_280D)]);
    let applied = run(&amd_table(1 << 7, true), &mut registers, 3394);
    assert_eq!((applied.method, applied.was_on), (Method::AmdCppc, true));
    assert_eq!(registers.writes, [(msr::AMD_CPPC_REQ, 0x0DA6)]);
}

#[test]
fn amd_without_cppc_asks_for_p0() {
    let mut registers = Fake::new(&[(msr::AMD_PSTATE_STATUS, 2)]);
    let applied = run(&amd_table(1 << 7, false), &mut registers, 3600);
    assert_eq!(applied.method, Method::AmdPStates);
    assert_eq!(registers.writes, [(msr::AMD_PSTATE_CTL, 0)]);
    // In P0 already: nothing written.
    let mut registers = Fake::new(&[(msr::AMD_PSTATE_STATUS, 0)]);
    let applied = run(&amd_table(1 << 7, false), &mut registers, 3600);
    assert_eq!((applied.method, applied.request), (Method::AmdPStates, None));
    assert!(registers.writes.is_empty());
    // Neither: nothing touched.
    let mut registers = Fake::default();
    assert_eq!(run(&amd_table(0, false), &mut registers, 3600).method, Method::Firmware(Reason::NoControl));
    assert_eq!((registers.reads.len(), registers.writes.len()), (0, 0));
}

#[test]
fn a_hypervisor_or_an_unknown_vendor_touches_no_register() {
    let (mut table, mut registers) = hwp_laptop();
    table[1] = (1, [0x806EA, 0, EIST | HYPERVISOR, 0]);
    let applied = run(&table, &mut registers, 1800);
    assert_eq!(applied.method, Method::Firmware(Reason::Hypervisor));
    assert_eq!((registers.reads.len(), registers.writes.len()), (0, 0));
    assert_eq!((applied.base_mhz, applied.highest_mhz, applied.request), (1800, 0, None));

    let mut amd = amd_table(1 << 7, true);
    amd[1] = (1, [0x00A2_0F12, 0, HYPERVISOR, 0]);
    let mut registers = Fake::default();
    assert_eq!(run(&amd, &mut registers, 3394).method, Method::Firmware(Reason::Hypervisor));
    assert_eq!((registers.reads.len(), registers.writes.len()), (0, 0));

    let table = [leaf0(6, b"CentaurHauls"), (1, [0x6F2, 0, EIST, 0]), (6, [HWP_ALL, 0, FEEDBACK | BIAS, 0])];
    let mut registers = Fake::default();
    assert_eq!(run(&table, &mut registers, 2000).method, Method::Firmware(Reason::UnknownVendor));
    assert_eq!((registers.reads.len(), registers.writes.len()), (0, 0));
}

#[test]
fn a_register_that_faults_ends_the_attempt_and_is_named() {
    // (register, read or write, on the HWP laptop without SpeedStep) ->
    // the method, and what was written before the fault.
    let cases: [(u32, bool, Method, &[(u32, u64)]); 5] = [
        (msr::PM_ENABLE, true, Method::Firmware(Reason::Fault(msr::PM_ENABLE)), &[(msr::ENERGY_PERF_BIAS, 0)]),
        (msr::PM_ENABLE, false, Method::Firmware(Reason::Fault(msr::PM_ENABLE)), &[(msr::ENERGY_PERF_BIAS, 0)]),
        (msr::HWP_CAPABILITIES, true, Method::Firmware(Reason::Fault(msr::HWP_CAPABILITIES)), &[(msr::ENERGY_PERF_BIAS, 0), (msr::PM_ENABLE, 1)]),
        (msr::HWP_REQUEST, false, Method::Firmware(Reason::Fault(msr::HWP_REQUEST)), &[(msr::ENERGY_PERF_BIAS, 0), (msr::PM_ENABLE, 1)]),
        // The bias refused: said, and HWP all the same.
        (msr::ENERGY_PERF_BIAS, false, Method::Hwp, &[(msr::PM_ENABLE, 1), (msr::HWP_REQUEST, 0x2801)]),
    ];
    for (register, read, method, written) in cases {
        let (mut table, mut registers) = hwp_laptop();
        table[1] = (1, [0x806EA, 0, 0, 0]);
        if read {
            registers.read_faults.push(register);
        } else {
            registers.write_faults.push(register);
        }
        let applied = run(&table, &mut registers, 1800);
        assert_eq!(applied.method, method, "{register:#x} {}", if read { "read" } else { "written" });
        assert_eq!(registers.writes, written, "{register:#x}");
        assert_eq!(applied.bias_fault, register == msr::ENERGY_PERF_BIAS);
        assert_eq!(applied.request.is_some(), method == Method::Hwp);
    }

    // HWP that cannot be turned on leaves SpeedStep to ask.
    let (table, mut registers) = hwp_laptop();
    registers.write(msr::PERF_CTL, 0x0800);
    registers.writes.clear();
    registers.write_faults.push(msr::PM_ENABLE);
    let applied = run(&table, &mut registers, 1800);
    assert_eq!(applied.method, Method::PStates);
    assert_eq!(registers.writes, [(msr::ENERGY_PERF_BIAS, 0), (msr::PERF_CTL, 0x2800)]);

    // SpeedStep's registers faulting.
    for (register, read) in [(msr::MISC_ENABLE, true), (msr::PERF_STATUS, true), (msr::PERF_CTL, true), (msr::PERF_CTL, false)] {
        let (table, mut registers) = speedstep_cpu();
        if read {
            registers.read_faults.push(register);
        } else {
            registers.write_faults.push(register);
        }
        let applied = run(&table, &mut registers, 2494);
        assert_eq!(applied.method, Method::Firmware(Reason::Fault(register)), "{register:#x}");
        assert!(registers.writes.is_empty());
    }
    // MSR_PLATFORM_INFO faulting: the ratios are not known, nothing asked.
    let (table, mut registers) = speedstep_cpu();
    registers.read_faults.push(msr::PLATFORM_INFO);
    assert_eq!(run(&table, &mut registers, 2494).method, Method::Firmware(Reason::UnknownPStates));
    assert!(registers.writes.is_empty());

    // AMD's.
    for (register, read, written) in [(msr::AMD_CPPC_ENABLE, true, 0), (msr::AMD_CPPC_ENABLE, false, 0), (msr::AMD_CPPC_CAP1, true, 1), (msr::AMD_CPPC_REQ, false, 1)] {
        let mut registers = Fake::new(&[(msr::AMD_CPPC_ENABLE, 0), (msr::AMD_CPPC_CAP1, 0xA678_280D)]);
        if read {
            registers.read_faults.push(register);
        } else {
            registers.write_faults.push(register);
        }
        let applied = run(&amd_table(1 << 7, true), &mut registers, 3394);
        assert_eq!(applied.method, Method::Firmware(Reason::Fault(register)), "{register:#x}");
        assert_eq!(registers.writes.len(), written, "{register:#x}");
    }
    for (register, read) in [(msr::AMD_PSTATE_STATUS, true), (msr::AMD_PSTATE_CTL, false)] {
        let mut registers = Fake::new(&[(msr::AMD_PSTATE_STATUS, 3)]);
        if read {
            registers.read_faults.push(register);
        } else {
            registers.write_faults.push(register);
        }
        assert_eq!(run(&amd_table(1 << 7, false), &mut registers, 3600).method, Method::Firmware(Reason::Fault(register)));
        assert!(registers.writes.is_empty());
    }
}

#[test]
fn the_running_clock_is_aperf_over_mperf_times_the_base() {
    // (base MHz, APERF before and after, MPERF before and after) -> MHz.
    let cases: [(u32, (u64, u64), (u64, u64), Option<u32>); 8] = [
        (1800, (0, 1_000_000), (0, 1_000_000), Some(1800)),
        (1800, (0, 4_000_000), (0, 1_800_000), Some(4000)),
        (1800, (500, 800_500), (700, 1_800_700), Some(800)),
        (1992, (0, 40), (0, 20), Some(3984)),
        // Rounded to the nearest.
        (1000, (0, 2), (0, 3), Some(667)),
        // The counters wrapped.
        (2000, (u64::MAX - 99, 100), (u64::MAX - 49, 50), Some(4000)),
        // It did not run, or the counters stand still.
        (1800, (7, 7), (9, 9), None),
        (1800, (7, 8), (9, 9), None),
    ];
    for (base, aperf, mperf, expected) in cases {
        assert_eq!(running_mhz(base, aperf, mperf), expected, "{base} {aperf:?} {mperf:?}");
    }
    // Once a second of a CPU's 1000 timer interrupts.
    assert_eq!((1..=3000u64).filter(|&tick| sample_due(tick)).count(), 3);
    assert!(!sample_due(999) && sample_due(1000) && !sample_due(1001));
}

#[test]
fn only_a_guarded_register_access_recovers_from_its_fault() {
    let guards = [(0x1000, 0x1010), (0x1020, 0x1030)];
    // (vector, from a program, where) -> where it resumes.
    let cases: [(u64, bool, u64, Option<u64>); 8] = [
        (13, false, 0x1000, Some(0x1010)),
        (13, false, 0x1020, Some(0x1030)),
        // Another instruction, even one next to it.
        (13, false, 0x1002, None),
        (13, false, 0x1010, None),
        // Another fault at a guarded instruction.
        (14, false, 0x1000, None),
        (6, false, 0x1020, None),
        (8, false, 0x1000, None),
        // A program's code at the same address.
        (13, true, 0x1000, None),
    ];
    for (vector, program, rip, expected) in cases {
        assert_eq!(fault_resume(vector, program, rip, &guards), expected, "vector {vector} at {rip:#x}");
    }
    assert_eq!(fault_resume(13, false, 0x1000, &[]), None);
}

#[test]
fn the_log_line_and_the_about_row_say_what_was_found() {
    let (table, mut registers) = hwp_laptop();
    let hwp = run(&table, &mut registers, 1800);
    assert_eq!(
        hwp.log_line(3),
        "CPU 3 speed: HWP; highest 4000 MHz, base 1800 MHz; ratios 4 to 18, turbo 40; levels 1 to 40; wrote 0x2801 to 0x774; the firmware left: 800 MHz, energy bias 6"
    );
    assert_eq!(
        about(&[Some(hwp); 2], &[3990, 0], &[4000, 812]),
        "HWP; highest 4000 MHz, base 1800 MHz\n\
         now, MHz of each CPU while it ran in the last second:\n3990 -\n\
         fastest since the start, MHz:\n4000 812\n\
         the firmware left: 800 MHz, energy bias 6"
    );
    // What the kernel measured before asking comes before the ratio read.
    let measured = Applied { start_mhz: 795, ..hwp };
    assert!(measured.log_line(0).ends_with("; the firmware left: 795 MHz measured, energy bias 6"));
    // Without a measured clock, leaf 0x16's base.
    let (table, mut registers) = hwp_laptop();
    assert_eq!(run(&table, &mut registers, 0).base_mhz, 1800);
    let (table, mut registers) = hwp_laptop();
    assert_eq!(run(&table, &mut registers, 1992).highest_mhz, 4426);
    // Ten CPUs: eight to a line.
    let row = about(&[Some(hwp); 10], &[800; 10], &[900; 10]);
    assert!(row.contains("\n800 800 800 800 800 800 800 800\n800 800\n"), "{row}");

    let (mut table, mut registers) = hwp_laptop();
    table[1] = (1, [0x806EA, 0, HYPERVISOR, 0]);
    let left = run(&table, &mut registers, 1800);
    assert_eq!(left.log_line(0), "CPU 0 speed: left as the firmware set it: a hypervisor runs this CPU; highest not known, base 1800 MHz; the firmware left: speed not known");
    assert_eq!(
        about(&[Some(left)], &[0], &[0]),
        "left as the firmware set it: a hypervisor runs this CPU; highest not known, base 1800 MHz\n\
         the running speed cannot be read on this CPU\n\
         the firmware left: speed not known"
    );
    // A CPU that differs from the first, and one that never reported.
    let row = about(&[Some(hwp), Some(left), None], &[3990, 0, 0], &[3990, 0, 0]);
    assert!(row.contains("\nCPU 1: left as the firmware set it: a hypervisor runs this CPU\nCPU 2: not looked at\n"), "{row}");
    assert_eq!(about(&[None], &[0], &[0]), "not looked at");

    // Every method and reason has its words.
    let texts: [(Method, &str); 10] = [
        (Method::Hwp, "HWP"),
        (Method::PStates, "P-states"),
        (Method::AmdCppc, "AMD CPPC"),
        (Method::AmdPStates, "AMD P-states"),
        (Method::Firmware(Reason::Hypervisor), "left as the firmware set it: a hypervisor runs this CPU"),
        (Method::Firmware(Reason::UnknownVendor), "left as the firmware set it: not an Intel or AMD CPU"),
        (Method::Firmware(Reason::NoControl), "left as the firmware set it: the CPU offers no speed control"),
        (Method::Firmware(Reason::SpeedStepLocked), "left as the firmware set it: SpeedStep is locked off by the firmware"),
        (Method::Firmware(Reason::UnknownPStates), "left as the firmware set it: this CPU's P-states are not ones OTW knows"),
        (Method::Firmware(Reason::Fault(0x774)), "left as the firmware set it: register 0x774 refused"),
    ];
    for (method, text) in texts {
        assert_eq!(method.text(), text);
    }

    let (mut table, mut registers) = speedstep_cpu();
    table[2] = (6, [0, 0, FEEDBACK, 0]);
    registers.write(msr::MISC_ENABLE, 1 << 16 | 1 << 38);
    let off = run(&table, &mut registers, 2494);
    assert_eq!(
        off.log_line(1),
        "CPU 1 speed: P-states; highest 2494 MHz, base 2494 MHz; ratios 8 to 25, turbo off in the firmware; wrote 0x1900 to 0x199; the firmware left: 2494 MHz"
    );
    assert!(about(&[Some(off)], &[2494], &[2494]).starts_with("P-states; highest 2494 MHz, base 2494 MHz, turbo off in the firmware\n"));
}
