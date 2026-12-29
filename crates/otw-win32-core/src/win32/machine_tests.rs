//! What a program is told about the machine (#1339), against what
//! Windows told `arch1339.c` (`testdata/arch1339-windows.txt`): an x86
//! program on Windows on ARM (windows-11-arm), which OTW's aarch64 kernel
//! runs under its x86 interpreter, beside an x86 program on x64 Windows
//! and ARM64 and x64 programs on Windows on ARM.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::win32::nt6::testing::{self, call32, Sparse};
use crate::win32::spawn::{builtin_program_on, pe_machine, Cpu};
use crate::win32::{ApiContext, GuestMemory};

const WINDOWS: &str = include_str!("testdata/arch1339-windows.txt");

/// What arch1345.c measured besides (#1345): another Windows on ARM
/// machine (a Cobalt 100) and an x64 one.
const WINDOWS_1345: &str = include_str!("testdata/arch1345-windows.txt");

/// Windows' answer `key` in section `section` ("windows-11-arm x86").
pub(crate) fn windows(section: &str, key: &str) -> String {
    answer(WINDOWS, section, key)
}

/// ... in arch1345's output.
fn windows_1345(section: &str, key: &str) -> String {
    answer(WINDOWS_1345, section, key)
}

fn answer(text: &str, section: &str, key: &str) -> String {
    let header = format!("[{section}]");
    let body = text.split(header.as_str()).nth(1).unwrap_or_else(|| panic!("no section {section}"));
    let body = body.split("\n[").next().unwrap();
    body.lines()
        .find_map(|line| line.split_once('=').filter(|(k, _)| *k == key).map(|(_, v)| v.to_string()))
        .unwrap_or_else(|| panic!("{section}: no {key}"))
}

/// The processor features Windows said present in `section`.
fn windows_features(section: &str) -> Vec<u32> {
    (0..96).filter(|n| windows_has(section, &format!("IsProcessorFeaturePresent({n})"))).collect()
}

fn windows_has(section: &str, key: &str) -> bool {
    let header = format!("[{section}]");
    let body = WINDOWS.split(header.as_str()).nth(1).unwrap().split("\n[").next().unwrap();
    body.lines().any(|line| line.split_once('=').is_some_and(|(k, _)| k == key))
}

fn hex(text: &str) -> u32 {
    u32::from_str_radix(text.trim_start_matches("0x"), 16).unwrap()
}

/// A 32-bit program for Windows NT (under WOW64) on an ARM64 machine or
/// an x64 one.
fn x86_process(arm64: bool) -> (ApiContext, Sparse) {
    let (ctx, m) = testing::x86();
    ctx.shared.borrow_mut().needs_nt = true;
    ctx.shared.borrow_mut().native_arm64 = arm64;
    (ctx, m)
}

/// SYSTEM_INFO as a 32-bit program reads it: architecture, page size,
/// lowest and highest address, processor type, allocation granularity,
/// level, revision.
fn system_info(ctx: &ApiContext, m: &mut Sparse, name: &str) -> [u32; 8] {
    const AT: u32 = 0x400;
    call32(ctx, m, "KERNEL32.dll", name, &[AT]);
    let w = |m: &mut Sparse, at: u32| u32::from(u16::from_le_bytes(m.read_bytes(AT + at, 2).unwrap().try_into().unwrap()));
    let d = |m: &mut Sparse, at: u32| m.read_u32(AT + at).unwrap();
    [w(m, 0), d(m, 4), d(m, 8), d(m, 12), d(m, 24), d(m, 28), w(m, 32), w(m, 34)]
}

fn windows_system_info(section: &str, name: &str) -> [u32; 8] {
    let v = |field: &str| windows(section, &format!("{name}.{field}"));
    [
        v("wProcessorArchitecture").parse().unwrap(),
        v("dwPageSize").parse().unwrap(),
        hex(&v("lpMinimumApplicationAddress")),
        hex(&v("lpMaximumApplicationAddress")),
        v("dwProcessorType").parse().unwrap(),
        v("dwAllocationGranularity").parse().unwrap(),
        v("wProcessorLevel").parse().unwrap(),
        hex(&v("wProcessorRevision")),
    ]
}

/// GetSystemInfo and GetNativeSystemInfo tell an x86 program on ARM64 of
/// the emulated processor: an x86 one (0), and to GetNativeSystemInfo an
/// x64 one (9), not ARM64; type 586, level 15, revision 0x040A, as the
/// interpreter's CPUID says. On x64 the architectures and type stay as
/// they were (the level is the real processor's there).
#[test]
fn system_info_tells_an_x86_program_on_arm64_of_the_emulated_processor() {
    for name in ["GetSystemInfo", "GetNativeSystemInfo"] {
        let (ctx, mut m) = x86_process(true);
        assert_eq!(system_info(&ctx, &mut m, name), windows_system_info("windows-11-arm x86", name), "{name}");
        let (ctx, mut m) = x86_process(false);
        let ours = system_info(&ctx, &mut m, name);
        let theirs = windows_system_info("windows-2025 x86", name);
        // (Not the highest address: x64 Windows' GetNativeSystemInfo
        // gave this x86 program 0xFFFEFFFF, which #1339 leaves alone.)
        for field in [0, 1, 2, 4, 5] {
            assert_eq!(ours[field], theirs[field], "{name} on x64, field {field}");
        }
    }
}

/// IsWow64Process says WOW64 on both machines; IsWow64Process2 names the
/// machine: ARM64 on the aarch64 kernel (it said x64 before #1339).
#[test]
fn is_wow64_process2_names_the_arm64_machine() {
    for (section, arm64) in [("windows-11-arm x86", true), ("windows-2025 x86", false)] {
        let (ctx, mut m) = x86_process(arm64);
        assert_eq!(call32(&ctx, &mut m, "KERNEL32.dll", "IsWow64Process", &[u32::MAX, 0x100]), 1);
        assert_eq!(format!("1 wow64={}", m.read_u32(0x100).unwrap()), windows(section, "IsWow64Process"));
        assert_eq!(call32(&ctx, &mut m, "KERNEL32.dll", "IsWow64Process2", &[u32::MAX, 0x200, 0x204]), 1);
        let half = |m: &mut Sparse, at: u32| u16::from_le_bytes(m.read_bytes(at, 2).unwrap().try_into().unwrap());
        let ours = format!("1 process={:#06x} native={:#06x}", half(&mut m, 0x200), half(&mut m, 0x204));
        assert_eq!(ours, windows(section, "IsWow64Process2"));
    }
    // An x64 program on ARM64 is no WOW64 process; the machine is ARM64.
    let (ctx, mut m) = testing::x64();
    ctx.shared.borrow_mut().native_arm64 = true;
    assert_eq!(testing::call(&ctx, &mut m, "IsWow64Process2", &[u64::MAX, 0x200, 0x204]), 1);
    let half = |m: &mut Sparse, at: u32| u16::from_le_bytes(m.read_bytes(at, 2).unwrap().try_into().unwrap());
    let ours = format!("1 process={:#06x} native={:#06x}", half(&mut m, 0x200), half(&mut m, 0x204));
    assert_eq!(ours, windows("windows-11-arm x64", "IsWow64Process2"));
}

/// GetMachineTypeAttributes, IsWow64GuestMachineSupported and
/// GetSystemWow64Directory2W for each machine Windows was asked about.
#[test]
fn machine_type_attributes_and_wow64_folders_are_windows() {
    for (section, arm64) in [("windows-11-arm x86", true), ("windows-2025 x86", false)] {
        for machine in [0x014Cu32, 0x01C4, 0x8664, 0xAA64, 0xA641] {
            let (ctx, mut m) = x86_process(arm64);
            assert_eq!(call32(&ctx, &mut m, "KERNEL32.dll", "GetMachineTypeAttributes", &[machine, 0x100]), 0);
            let ours = format!("0x00000000 attrs={:#x}", m.read_u32(0x100).unwrap());
            assert_eq!(ours, windows(section, &format!("GetMachineTypeAttributes({machine:#06x})")), "{section}");
            assert_eq!(call32(&ctx, &mut m, "KERNEL32.dll", "IsWow64GuestMachineSupported", &[machine, 0x100]), 0);
            let ours = format!("0x00000000 supported={}", m.read_u32(0x100).unwrap());
            assert_eq!(ours, windows(section, &format!("IsWow64GuestMachineSupported({machine:#06x})")), "{section}");
        }
        for machine in [0x014Cu32, 0x01C4, 0x8664, 0xAA64] {
            let (ctx, mut m) = x86_process(arm64);
            let n = call32(&ctx, &mut m, "KERNEL32.dll", "GetSystemWow64Directory2W", &[0x400, 260, machine]) as u32;
            let ours = if n == 0 {
                format!("<0 err={}>", testing::last_error(&ctx))
            } else {
                let path = testing::read_wide(&mut m, 0x400);
                assert_eq!(n as usize, path.len());
                path
            };
            let theirs = windows(section, &format!("GetSystemWow64Directory2({machine:#06x})"));
            assert!(ours.eq_ignore_ascii_case(&theirs), "{section} {machine:#x}: {ours} / {theirs}");
        }
        // Too small: the size needed, with its NUL.
        let (ctx, mut m) = x86_process(arm64);
        assert_eq!(call32(&ctx, &mut m, "KERNEL32.dll", "GetSystemWow64Directory2W", &[0x400, 4, 0x014C]), 20);
    }
}

/// The processor variables and program files folders: an x86 program on
/// ARM64 has x86 with ARM64 in PROCESSOR_ARCHITEW6432 and Windows on
/// ARM's (Arm) folders; an ARM64 program ARM64; an x64 one on ARM64
/// AMD64 with no PROCESSOR_ARCHITEW6432.
#[test]
fn the_environment_names_the_machine() {
    let names = [
        "PROCESSOR_ARCHITECTURE",
        "PROCESSOR_ARCHITEW6432",
        "ProgramFiles",
        "ProgramFiles(x86)",
        "ProgramFiles(Arm)",
        "ProgramW6432",
        "CommonProgramFiles",
        "CommonProgramFiles(x86)",
        "CommonProgramFiles(Arm)",
        "CommonProgramW6432",
        "ComSpec",
    ];
    let cases: [(&str, fn() -> ApiContext); 4] = [
        ("windows-11-arm x86", || x86_process(true).0),
        ("windows-2025 x86", || x86_process(false).0),
        ("windows-11-arm arm64", || {
            let ctx = testing::x64().0;
            ctx.shared.borrow_mut().arm64 = true;
            ctx.shared.borrow_mut().native_arm64 = true;
            ctx
        }),
        ("windows-11-arm x64", || {
            let ctx = testing::x64().0;
            ctx.shared.borrow_mut().native_arm64 = true;
            ctx
        }),
    ];
    for (section, make) in cases {
        let ctx = make();
        for name in names {
            let theirs = windows(section, &format!("env.{name}"));
            let theirs = if theirs.starts_with("<unset") { None } else { Some(theirs) };
            let ours = crate::win32::env::get(&ctx, name);
            assert!(
                ours.as_deref().map(str::to_ascii_lowercase) == theirs.as_deref().map(str::to_ascii_lowercase),
                "{section} {name}: {ours:?} / {theirs:?}"
            );
        }
    }
}

/// SysWOW64 holds x86 programs on Windows on ARM: its cmd.exe is one, and
/// an x86 program's `cmd.exe /c echo %PROCESSOR_ARCHITECTURE%` starts it
/// and prints x86 (UCRT32.EXE's checks 24 and 26). On the aarch64 kernel
/// SysWOW64's built-in programs are x86 ones under WOW64, the others
/// ARM64 ones, as Sysnative's cmd.exe is.
#[test]
fn syswow64s_built_in_programs_are_x86_ones_on_arm64() {
    let section = "windows-11-arm x86";
    assert_eq!(windows(section, "machine.C:\\Windows\\SysWOW64\\cmd.exe"), "0x014c");
    assert_eq!(windows(section, "machine.C:\\Windows\\Sysnative\\cmd.exe"), "0xaa64");
    assert_eq!(windows(section, "child.cmd.image"), "C:\\Windows\\SysWOW64\\cmd.exe");
    assert!(windows(section, "child.cmd.out").starts_with("x86 ARM64 "));
    assert_eq!(windows(section, "child.cmdx86.exit"), "32");

    let start = |path: &str| builtin_program_on(path.as_bytes(), b"cmd.exe /c exit", b"C:\\", true, Some(Cpu::Arm64)).unwrap();
    let wow64 = start("C:\\WINDOWS\\SysWOW64\\cmd.exe");
    assert_eq!(pe_machine(&wow64), Some(0x014C));
    let image = crate::kernel::pe::PeImage::parse(wow64).unwrap();
    assert!(crate::win32::unicode::needs_nt(&image), "a WOW64 process, told Windows NT");
    assert_eq!(pe_machine(&start("C:\\WINDOWS\\SYSTEM\\cmd.exe")), Some(0xAA64));
    assert_eq!(pe_machine(&start("C:\\WINDOWS\\system32\\CMD.EXE")), Some(0xAA64));
    assert_eq!(pe_machine(&start("C:\\WINDOWS\\SysWOW64\\rundll32.exe")), Some(0x014C));
    // On x64 nothing changes: SysWOW64's are the 32-bit kind there too.
    let x64 = builtin_program_on(b"C:\\WINDOWS\\SysWOW64\\cmd.exe", b"cmd.exe", b"C:\\", true, Some(Cpu::X64)).unwrap();
    assert_eq!(pe_machine(&x64), Some(0x014C));
}

/// The CPUID bit behind each processor feature an x86 program asks
/// IsProcessorFeaturePresent about: (feature, leaf 1 register, bit).
const FEATURE_BITS: [(u32, usize, u32); 9] = [
    (2, 3, 8),   // PF_COMPARE_EXCHANGE_DOUBLE: CX8
    (3, 3, 23),  // PF_MMX_INSTRUCTIONS_AVAILABLE
    (6, 3, 25),  // PF_XMMI_INSTRUCTIONS_AVAILABLE: SSE
    (8, 3, 4),   // PF_RDTSC_INSTRUCTION_AVAILABLE: TSC
    (10, 3, 26), // PF_XMMI64_INSTRUCTIONS_AVAILABLE: SSE2
    (13, 2, 0),  // PF_SSE3_INSTRUCTIONS_AVAILABLE
    (36, 2, 9),  // PF_SSSE3_INSTRUCTIONS_AVAILABLE
    (37, 2, 19), // PF_SSE4_1_INSTRUCTIONS_AVAILABLE
    (38, 2, 20), // PF_SSE4_2_INSTRUCTIONS_AVAILABLE
];

/// Windows on ARM's x86 emulation reports CX8, MMX, SSE, RDTSC, SSE2,
/// NX, SSE3, RDTSCP, SSSE3, SSE4.1 and SSE4.2 to an x86 program, each as
/// its CPUID says. OTW's interpreter runs SSE4.2 and below (#1330): it
/// reports those (no RDTSCP), and its CPUID says the same. NX is no leaf 1
/// bit: IsProcessorFeaturePresent adds it.
#[test]
fn processor_features_follow_the_interpreters_cpuid() {
    let section = "windows-11-arm x86";
    let theirs = windows_features(section);
    assert_eq!(theirs, [2, 3, 6, 8, 10, 12, 13, 32, 36, 37, 38]);
    let words = |text: String| -> Vec<u32> { text.split(' ').map(hex).collect() };
    let windows_leaf1 = words(windows(section, "cpuid(0x00000001)"));
    let ours_leaf1 = crate::kernel::x86emu::default_cpuid(1, 0);
    for (feature, register, bit) in FEATURE_BITS {
        assert_eq!(theirs.contains(&feature), windows_leaf1[register] & 1 << bit != 0, "Windows' feature {feature}");
        let told = crate::kernel::processor::x86_features(ours_leaf1) >> feature & 1 != 0;
        assert_eq!(told, ours_leaf1[register] & 1 << bit != 0, "OTW's feature {feature}");
    }
    let ours: Vec<u32> = (0..96).filter(|&f| crate::kernel::processor::x86_features(ours_leaf1) >> f & 1 != 0).collect();
    assert_eq!(ours, [2, 3, 6, 8, 10, 13, 36, 37, 38]);
    assert!(ours.iter().all(|f| theirs.contains(f)), "nothing Windows' emulation lacks");
}

/// The interpreter's CPUID is Windows on ARM's emulated processor's:
/// vendor, signature (whose family, model and stepping GetSystemInfo
/// gives) and brand string, without the clock.
#[test]
fn the_interpreters_cpuid_is_windows_on_arms_emulated_processor() {
    let section = "windows-11-arm x86";
    let cpuid = crate::kernel::x86emu::default_cpuid;
    let bytes = |words: &[u32]| -> Vec<u8> { words.iter().flat_map(|w| w.to_le_bytes()).collect() };
    let leaf0 = cpuid(0, 0);
    assert_eq!(String::from_utf8(bytes(&[leaf0[1], leaf0[3], leaf0[2]])).unwrap(), windows(section, "cpuid.vendor"));
    let signature = windows(section, "cpuid(0x00000001)");
    assert_eq!(format!("{:08x}", cpuid(1, 0)[0]), signature.split(' ').next().unwrap());
    let level: u32 = windows(section, "GetSystemInfo.wProcessorLevel").parse().unwrap();
    let revision = hex(&windows(section, "GetSystemInfo.wProcessorRevision"));
    assert_eq!(crate::win32::processor::X86_LEVEL_REVISION, (level, revision));
    assert_eq!(cpuid(0x8000_0000, 0)[0], 0x8000_0004, "the brand string's leaves");
    let brand: Vec<u8> = (0x8000_0002..=0x8000_0004).flat_map(|leaf| bytes(&cpuid(leaf, 0))).collect();
    let brand = String::from_utf8(brand).unwrap();
    let theirs = windows(section, "cpuid.brand");
    assert_eq!(brand.trim_end_matches('\0').len(), theirs.len(), "47 characters, right-aligned");
    assert_eq!(brand.trim_end_matches('\0').trim_start(), theirs.trim_start().split(" @ ").next().unwrap());
}

// ── #1345: the rest of what Windows on ARM tells a program of the processor ──

use crate::kernel::processor::{kf, ArmRegisters, FirmwareProcessor, X86Processor};
use crate::win32::processor::{self, ArmMachine};

/// The lines of `section` in `text`.
fn lines<'a>(text: &'a str, section: &str) -> impl Iterator<Item = (&'a str, &'a str)> {
    let header = format!("[{section}]");
    let body = text.split(header.as_str()).nth(1).unwrap_or_else(|| panic!("no section {section}"));
    body.split("\n[").next().unwrap().lines().filter_map(|line| line.split_once('='))
}

/// The machine of the windows-11-arm runner of run 50987714019 (a
/// Cobalt 200), from its CentralProcessor key: its registers, maker,
/// name and clock.
pub(crate) fn cobalt_200() -> ArmMachine {
    let section = "windows-11-arm arm64";
    let cp = |r: &str| u64::from_str_radix(windows(section, &format!("reg.CP {r}")).trim_start_matches("REG_QWORD:0x"), 16).unwrap();
    let sz = |name: &str| windows(section, &format!("reg.{name}")).trim_start_matches("REG_SZ:").to_string();
    let mhz = hex(windows(section, "reg.~MHz").trim_start_matches("REG_DWORD:")) as u16;
    ArmMachine {
        registers: ArmRegisters {
            midr: cp("4000"),
            pfr0: cp("4020"),
            pfr1: cp("4021"),
            isar0: cp("4030"),
            isar1: cp("4031"),
            mmfr0: cp("4038"),
            mmfr1: cp("4039"),
            mmfr2: cp("403A"),
            ctr: cp("5801"),
        },
        firmware: FirmwareProcessor::new(&sz("VendorIdentifier"), &sz("ProcessorNameString"), mhz),
    }
}

/// A test's ARM64 machine, forgotten when it ends.
struct Machine;

impl Machine {
    fn arm(machine: ArmMachine) -> Self {
        processor::set_arm_machine(machine);
        Machine
    }

    /// A test's x64 machine (#1346), forgotten when it ends.
    fn x64(processor: X86Processor) -> Self {
        processor::set_x64_machine(processor);
        Machine
    }
}

impl Drop for Machine {
    fn drop(&mut self) {
        processor::forget_arm_machine();
        processor::forget_x64_machine();
    }
}

/// windows-2025's AMD EPYC 9V74 of run 50987714019 (#1346), from what
/// CPUID told its x64 program (leaves 0, 1 and 0x80000000-4) and its
/// clock from the CentralProcessor key; the leaves its feature bits
/// follow as the same model gave them in run 51055947433 (#1361).
pub(crate) fn epyc_9v74() -> X86Processor {
    let section = "windows-2025 x64";
    let cpuid = |leaf: u32, subleaf: u32| -> [u32; 4] {
        match (leaf, subleaf) {
            (7, 0) => return [0x0000_0001, 0xF1BF_07A9, 0x0040_5FC6, 0x0000_0010],
            (0xD, 1) => return [0x0000_000F, 0x0000_0990, 0x0000_1800, 0],
            (0x8000_0001, _) => return [0x00A1_0F11, 0x4000_0000, 0x0040_03F3, 0x2FD3_FBFF],
            (0x4000_0000, _) => return [0x4000_000C, 0x7263_694D, 0x666F_736F, 0x7648_2074],
            _ => {}
        }
        let line = WINDOWS.split(&format!("[{section}]")).nth(1).unwrap().lines().find_map(|l| l.strip_prefix(&format!("cpuid({leaf:#010x})=")).map(str::to_string));
        line.map_or([0; 4], |words| {
            let words: Vec<u32> = words.split(' ').map(hex).collect();
            [words[0], words[1], words[2], words[3]]
        })
    };
    let mhz = hex(windows(section, "reg.~MHz").trim_start_matches("REG_DWORD:"));
    X86Processor::from_cpuid(cpuid, u64::from(mhz))
}

/// windows-2025's Intel Xeon Platinum 8573C of run 50993517378, by the
/// signature its identifier names (family 6, model 207, stepping 2), its
/// name and clock: OTW hosted's stand-in.
fn xeon_8573c() -> X86Processor {
    processor::x64_stand_in()
}

/// The process of a section ("windows-11-arm x64"): its program's kind on
/// the machine named.
fn process(section: &str) -> (ApiContext, Sparse) {
    let arm = section.starts_with("windows-11-arm");
    let (ctx, m) = match section.rsplit(' ').next().unwrap() {
        "x86" => x86_process(arm),
        "x64" => testing::x64(),
        _ => testing::x64(),
    };
    if section.ends_with("arm64") {
        ctx.shared.borrow_mut().arm64 = true;
    }
    ctx.shared.borrow_mut().native_arm64 = arm;
    (ctx, m)
}

/// A 64-bit program's call of `name`.
fn call64(ctx: &ApiContext, m: &mut Sparse, dll: &str, name: &str, args: &[u64]) -> u64 {
    use crate::kernel::{pe::ImportName, syscall::{Args, SystemCalls}};
    let outcome = SystemCalls::call(ctx, m, dll, &ImportName::ByName(name.into()), &Args::from_wide(args, true), 0);
    let outcome = outcome.unwrap_or_else(|| panic!("{name}: not handled for 64-bit programs"));
    outcome.wide.unwrap_or(u64::from(outcome.value))
}

/// A call as the section's program makes it.
fn call_as(section: &str, ctx: &ApiContext, m: &mut Sparse, dll: &str, name: &str, args: &[u32]) -> u64 {
    if section.ends_with("x86") {
        call32(ctx, m, dll, name, args)
    } else {
        call64(ctx, m, dll, name, &args.iter().map(|&a| u64::from(a)).collect::<Vec<_>>())
    }
}

const ARM_PROGRAMS: [&str; 3] = ["windows-11-arm x86", "windows-11-arm x64", "windows-11-arm arm64"];

/// GetSystemInfo and GetNativeSystemInfo tell an x64 program on ARM64 of
/// its emulated processor (x64, 8664, level 21, revision 1) and an ARM64
/// one of the machine's (12, type 0, MIDR's part number 3460 and
/// revision 1). On an x64 machine an x64 program of the machine's
/// processor (#1346: the AMD EPYC's family 25, revision 0x1101).
#[test]
fn system_info_tells_x64_and_arm64_programs_of_their_processors() {
    let _machine = Machine::arm(cobalt_200());
    let _x64 = Machine::x64(epyc_9v74());
    for section in ["windows-11-arm x64", "windows-11-arm arm64", "windows-2025 x64"] {
        for name in ["GetSystemInfo", "GetNativeSystemInfo"] {
            let (ctx, mut m) = process(section);
            call64(&ctx, &mut m, "KERNEL32.dll", name, &[0x400]);
            let w = |m: &mut Sparse, at: u32| u32::from(u16::from_le_bytes(m.read_bytes(0x400 + at, 2).unwrap().try_into().unwrap()));
            let ours = [w(&mut m, 0), m.read_u32(0x400 + 36).unwrap(), w(&mut m, 44), w(&mut m, 46)];
            let v = |field: &str| windows(section, &format!("{name}.{field}"));
            let theirs = [
                v("wProcessorArchitecture").parse().unwrap(),
                v("dwProcessorType").parse().unwrap(),
                v("wProcessorLevel").parse().unwrap(),
                hex(&v("wProcessorRevision")),
            ];
            assert_eq!(ours, theirs, "{section} {name}");
        }
    }
}

/// IsProcessorFeaturePresent: an ARM64 program is told of the features
/// its processor's ID registers name, as Windows on ARM tells them (not
/// SVE's, which OTW does not enable); an x64 one on ARM64 of what
/// its CPUID says (with CMPXCHG16B), all of them Windows' too; an x86
/// one and an x64 one on an x64 machine of what its CPUID says. Each is
/// told of NX (12), as Windows tells all five: ATL puts a window's
/// procedure in the plain heap, where DEP stops it, when it is not (#2658).
#[test]
fn processor_features_are_each_programs_processors() {
    let _machine = Machine::arm(cobalt_200());
    let present = |section: &str| -> Vec<u32> {
        let (ctx, mut m) = process(section);
        (0..96).filter(|&f| call_as(section, &ctx, &mut m, "KERNEL32.dll", "IsProcessorFeaturePresent", &[f]) != 0).collect()
    };
    let arm64 = "windows-11-arm arm64";
    let theirs: Vec<u32> = windows_features(arm64).into_iter().filter(|f| !(46..=59).contains(f)).collect();
    assert_eq!(present(arm64), theirs);
    let x64 = present("windows-11-arm x64");
    assert_eq!(x64, [2, 3, 6, 8, 10, 12, 13, 14, 36, 37, 38]);
    assert!(x64.iter().all(|f| windows_features("windows-11-arm x64").contains(f)));
    assert_eq!(present("windows-11-arm x86"), [2, 3, 6, 8, 10, 12, 13, 36, 37, 38]);
    // On an x64 machine: what the runner's emulated processor has (#2704).
    for section in ["windows-2025 x64", "windows-2025 x86"] {
        let ours = present(section);
        assert_eq!(ours, [2, 3, 6, 8, 9, 10, 12, 13, 14, 17, 28, 32, 36, 37, 38, 42], "{section}");
        assert!(ours.iter().all(|f| windows_features(section).contains(f)), "{section}: Windows' too");
    }
    for section in [arm64, "windows-11-arm x64", "windows-11-arm x86", "windows-2025 x64", "windows-2025 x86"] {
        assert!(windows_features(section).contains(&12), "{section}: Windows says NX");
    }
}

/// An x64 program's CPUID on ARM64 is Windows on ARM's emulated x64
/// processor's: vendor, signature (GetSystemInfo's level and revision),
/// brand; each feature bit it sets Windows' sets too, and
/// IsProcessorFeaturePresent says the same.
#[test]
fn an_x64_programs_cpuid_is_windows_on_arms_emulated_x64_processor() {
    let section = "windows-11-arm x64";
    let cpuid = crate::kernel::x86emu::x64_cpuid;
    let words = |text: String| -> Vec<u32> { text.split(' ').map(hex).collect() };
    let bytes = |words: &[u32]| -> Vec<u8> { words.iter().flat_map(|w| w.to_le_bytes()).collect() };
    let leaf0 = cpuid(0, 0);
    assert_eq!(String::from_utf8(bytes(&[leaf0[1], leaf0[3], leaf0[2]])).unwrap(), windows(section, "cpuid.vendor"));
    for leaf in [1u32, 0x8000_0001] {
        let theirs = words(windows(section, &format!("cpuid({leaf:#010x})")));
        let ours = cpuid(leaf, 0);
        assert_eq!(ours[0], theirs[0], "leaf {leaf:#x}'s signature");
        for register in [2, 3] {
            assert_eq!(ours[register] & !theirs[register], 0, "leaf {leaf:#x} register {register}: nothing Windows' lacks");
        }
    }
    let level: u32 = windows(section, "GetSystemInfo.wProcessorLevel").parse().unwrap();
    let revision = hex(&windows(section, "GetSystemInfo.wProcessorRevision"));
    assert_eq!(processor::X64_LEVEL_REVISION, (level, revision));
    let brand: Vec<u8> = (0x8000_0002..=0x8000_0004).flat_map(|leaf| bytes(&cpuid(leaf, 0))).collect();
    let theirs = windows(section, "cpuid.brand");
    assert_eq!(String::from_utf8(brand).unwrap().trim_end_matches('\0').trim_start(), theirs.trim_start().split(" @ ").next().unwrap());
    let leaf1 = cpuid(1, 0);
    for (feature, register, bit) in FEATURE_BITS.into_iter().chain([(14, 2, 13)]) {
        let told = crate::kernel::processor::x86_features(leaf1) >> feature & 1 != 0;
        assert_eq!(told, leaf1[register] & 1 << bit != 0, "feature {feature}");
    }
}

/// NtQuerySystemInformation(SystemProcessorInformation) on ARM64: the
/// program's processor (x86 15/0x040A with no feature bits, x64 21/1,
/// ARM64 the machine's); RtlGetNativeSystemInformation the machine's for
/// all three. (x64: [`system_processor_information_is_x64_windows`]).
#[test]
fn system_processor_information_is_windows_on_arms() {
    let _machine = Machine::arm(cobalt_200());
    for section in ARM_PROGRAMS {
        for name in ["NtQuerySystemInformation", "RtlGetNativeSystemInformation"] {
            let (ctx, mut m) = process(section);
            let status = call_as(section, &ctx, &mut m, "ntdll.dll", name, &[1, 0x400, 12, 0x500]) as u32;
            let half = |m: &mut Sparse, at: u32| u16::from_le_bytes(m.read_bytes(0x400 + at, 2).unwrap().try_into().unwrap());
            let ours = format!(
                "{status:#010x} len={} arch={} level={} rev={:#06x} features={:#010x}",
                m.read_u32(0x500).unwrap(),
                half(&mut m, 0),
                half(&mut m, 2),
                half(&mut m, 4),
                m.read_u32(0x408).unwrap()
            );
            assert_eq!(ours, windows(section, &format!("{name}(1)")), "{section} {name}");
        }
    }
}

/// ... with arch1345's buffers: a short one gets
/// STATUS_INFO_LENGTH_MISMATCH and the 12 bytes needed, nothing written;
/// MaximumProcessors is the processors (4 there). The machine a Cobalt
/// 100 (part 0xD49, revision 0).
#[test]
fn system_processor_information_takes_buffers_as_windows_does() {
    let cobalt_100 = ArmMachine { registers: ArmRegisters { midr: 0x410F_D490, ..cobalt_200().registers }, ..cobalt_200() };
    let _machine = Machine::arm(cobalt_100);
    for section in ARM_PROGRAMS {
        for size in [0u32, 8, 11, 12, 16] {
            let (ctx, mut m) = process(section);
            ctx.shared.borrow_mut().processors = 4;
            m.write_bytes(0x400, &[0xCC; 16]).unwrap();
            let buffer = if size == 0 { 0 } else { 0x400 };
            let status = call_as(section, &ctx, &mut m, "ntdll.dll", "NtQuerySystemInformation", &[1, buffer, size, 0x500]) as u32;
            let written: String = m.read_bytes(0x400, 16).unwrap().iter().map(|b| format!("{b:02x}")).collect();
            let ours = format!("{status:#010x} len={} bytes={written}", m.read_u32(0x500).unwrap());
            assert_eq!(ours, windows_1345(section, &format!("NtQuerySystemInformation(1,{size})")), "{section} {size}");
        }
    }
}

/// PROCESSOR_IDENTIFIER, PROCESSOR_LEVEL and PROCESSOR_REVISION are the
/// machine's for every program on ARM64: MIDR's part and revision, the
/// firmware's maker. On x64 its CPUID's (#1346).
#[test]
fn processor_variables_are_the_machines() {
    let _machine = Machine::arm(cobalt_200());
    for section in ARM_PROGRAMS {
        let (ctx, _) = process(section);
        for name in ["PROCESSOR_IDENTIFIER", "PROCESSOR_LEVEL", "PROCESSOR_REVISION"] {
            assert_eq!(crate::win32::env::get(&ctx, name), Some(windows(section, &format!("env.{name}"))), "{section} {name}");
        }
    }
    let cobalt_100 = ArmRegisters { midr: 0x410F_D490, ..ArmRegisters::default() };
    let _machine = Machine::arm(ArmMachine { registers: cobalt_100, firmware: FirmwareProcessor::new("MICROSOFT CORPORATION", "Cobalt 100", 3400) });
    let (ctx, _) = process("windows-11-arm x86");
    let theirs = windows_1345("windows-11-arm x86", "sm.PROCESSOR_IDENTIFIER");
    assert_eq!(crate::win32::env::get(&ctx, "PROCESSOR_IDENTIFIER").map(|v| format!("REG_SZ:{v}")), Some(theirs));
    processor::forget_arm_machine();
    // An x64 machine's (#1346): its CPUID's, for x86 and x64 programs.
    let _x64 = Machine::x64(epyc_9v74());
    for section in X64_PROGRAMS {
        let (ctx, _) = process(section);
        for name in ["PROCESSOR_IDENTIFIER", "PROCESSOR_LEVEL", "PROCESSOR_REVISION"] {
            assert_eq!(crate::win32::env::get(&ctx, name), Some(windows(section, &format!("env.{name}"))), "{section} {name}");
        }
    }
    // The Intel Xeon's, as its session manager's values say them.
    let _x64 = Machine::x64(xeon_8573c());
    for section in X64_PROGRAMS {
        let (ctx, _) = process(section);
        for name in ["PROCESSOR_IDENTIFIER", "PROCESSOR_LEVEL", "PROCESSOR_REVISION"] {
            let ours = crate::win32::env::get(&ctx, name).map(|v| format!("REG_SZ:{v}"));
            assert_eq!(ours, Some(windows_1345(section, &format!("sm.{name}"))), "{section} {name}");
        }
    }
}

const X64_PROGRAMS: [&str; 2] = ["windows-2025 x86", "windows-2025 x64"];

/// On an x64 machine (#1346) GetSystemInfo tells an x86 program for
/// Windows NT of the machine's processor as an x86 one (0, 586) and
/// GetNativeSystemInfo as x64 (9, 8664), level and revision the CPUID's
/// family and model << 8 | stepping, as x64 Windows did on an AMD EPYC.
/// A Windows 95 program's answer stays OTW's own.
#[test]
fn system_info_tells_an_x86_program_on_x64_of_the_machines_processor() {
    let _x64 = Machine::x64(epyc_9v74());
    for name in ["GetSystemInfo", "GetNativeSystemInfo"] {
        let (ctx, mut m) = x86_process(false);
        let ours = system_info(&ctx, &mut m, name);
        let theirs = windows_system_info("windows-2025 x86", name);
        // (Not the highest address: x64 Windows' GetNativeSystemInfo
        // gave this x86 program 0xFFFEFFFF, which #1339 leaves alone.)
        for field in [0, 1, 2, 4, 5, 6, 7] {
            assert_eq!(ours[field], theirs[field], "{name}, field {field}");
        }
    }
    let (ctx, mut m) = testing::x86();
    assert_eq!(system_info(&ctx, &mut m, "GetSystemInfo")[4..], [586, 0x1_0000, 5, 0], "Windows 95's");
}

/// SystemProcessorInformation on an x64 machine (#1346): architecture 0
/// for an x86 program save by RtlGetNativeSystemInformation (9), the
/// machine's level and revision, its processors; the feature bits those
/// both machines measured had (each of them Windows' on either).
#[test]
fn system_processor_information_is_x64_windows() {
    let features = |line: &str| hex(line.rsplit("features=").next().unwrap());
    let _x64 = Machine::x64(epyc_9v74());
    for section in X64_PROGRAMS {
        for name in ["NtQuerySystemInformation", "RtlGetNativeSystemInformation"] {
            let (ctx, mut m) = process(section);
            let status = call_as(section, &ctx, &mut m, "ntdll.dll", name, &[1, 0x400, 12, 0x500]) as u32;
            let half = |m: &mut Sparse, at: u32| u16::from_le_bytes(m.read_bytes(0x400 + at, 2).unwrap().try_into().unwrap());
            let ours = format!(
                "{status:#010x} len={} arch={} level={} rev={:#06x} features={:#010x}",
                m.read_u32(0x500).unwrap(),
                half(&mut m, 0),
                half(&mut m, 2),
                half(&mut m, 4),
                m.read_u32(0x408).unwrap()
            );
            let theirs = windows(section, &format!("{name}(1)"));
            assert_eq!(ours.split(" features=").next(), theirs.split(" features=").next(), "{section} {name}");
            // Windows' bits from its CPUID, but RDFSBASE's (#1361).
            assert_eq!(features(&ours), features(&theirs) & !kf::RDWRFSGSBASE, "{section} {name}");
        }
    }
    // The Intel Xeon, 4 processors, arch1345's buffers.
    let _x64 = Machine::x64(xeon_8573c());
    for section in X64_PROGRAMS {
        for size in [0u32, 8, 11, 12, 16] {
            let (ctx, mut m) = process(section);
            ctx.shared.borrow_mut().processors = 4;
            m.write_bytes(0x400, &[0xCC; 16]).unwrap();
            let buffer = if size == 0 { 0 } else { 0x400 };
            let status = call_as(section, &ctx, &mut m, "ntdll.dll", "NtQuerySystemInformation", &[1, buffer, size, 0x500]) as u32;
            let mut written = m.read_bytes(0x400, 16).unwrap();
            let theirs = windows_1345(section, &format!("NtQuerySystemInformation(1,{size})"));
            if size >= 12 {
                let bits = u32::from_le_bytes(written[8..12].try_into().unwrap());
                let windows_bits = u32::from_str_radix(&theirs[theirs.len() - 16..theirs.len() - 8], 16).unwrap().swap_bytes();
                assert_eq!(bits & !windows_bits, 0, "{section}: only Windows' bits");
                written[8..12].copy_from_slice(&windows_bits.to_le_bytes());
            }
            let written: String = written.iter().map(|b| format!("{b:02x}")).collect();
            let ours = format!("{status:#010x} len={} bytes={written}", m.read_u32(0x500).unwrap());
            assert_eq!(ours, theirs, "{section} {size}");
        }
    }
}

/// The CentralProcessor key on an x64 machine (#1346): the identifier,
/// brand string, vendor, clock and signature from CPUID, as x64 Windows
/// keeps them, with its feature set and, under Microsoft's hypervisor,
/// the microcode update values (#1361); `System`'s identifier
/// "AT/AT COMPATIBLE".
#[test]
fn the_central_processor_key_is_x64_windows() {
    let shown = |value: &processor::Value| match value {
        processor::Value::Sz(text) => format!("REG_SZ:{text}"),
        processor::Value::Dword(n) => format!("REG_DWORD:{n:#010x}"),
        processor::Value::Qword(n) => format!("REG_QWORD:{n:#018x}"),
        processor::Value::Raw(kind, bytes) => format!("type{kind}:{}", bytes.iter().map(|b| format!("{b:02x}")).collect::<String>()),
    };
    let _x64 = Machine::x64(epyc_9v74());
    let ours: Vec<(String, String)> = processor::central_processor_values(false).iter().map(|(n, v)| (format!("reg.{n}"), shown(v))).collect();
    for section in X64_PROGRAMS {
        // Windows' FeatureSet but RDFSBASE's bit (#1361).
        let theirs: Vec<(String, String)> = lines(WINDOWS, section)
            .filter(|(k, _)| k.starts_with("reg.") && ours.iter().any(|(name, _)| name == k))
            .map(|(k, v)| match k {
                "reg.FeatureSet" => (k.to_string(), format!("REG_DWORD:{:#010x}", hex(v.trim_start_matches("REG_DWORD:")) & !kf::RDWRFSGSBASE)),
                _ => (k.to_string(), v.to_string()),
            })
            .collect();
        assert_eq!(ours, theirs, "{section}");
    }
    let _x64 = Machine::x64(xeon_8573c());
    let values = processor::central_processor_values(false);
    let value = |name: &str| values.iter().find(|(n, _)| n == name).map(|(_, v)| shown(v)).unwrap();
    for section in X64_PROGRAMS {
        assert_eq!(value("Identifier"), windows_1345(section, "cp1.Identifier"));
        assert_eq!(value("VendorIdentifier"), windows_1345(section, "cp.VendorIdentifier"));
        assert_eq!(value("ProcessorNameString"), windows_1345(section, "cp.ProcessorNameString"));
        assert_eq!(value("~MHz"), windows_1345(section, "cp.~MHz"));
        assert_eq!(windows_1345(section, "system.Identifier"), format!("REG_SZ:{}", processor::X64_SYSTEM_IDENTIFIER));
    }
    // ... and as the same Xeon's key was in run 51055947433 (#1361;
    // otw-kernel's testdata/cpu1361-windows.txt), its FeatureSet without
    // RDFSBASE's bit.
    let names: Vec<&str> = values.iter().map(|(n, _)| n.as_str()).collect();
    assert_eq!(
        names,
        [
            "Component Information", "Identifier", "Configuration Data", "ProcessorNameString", "VendorIdentifier", "FeatureSet", "~MHz",
            "Update Revision", "Patch Source", "Record Type", "CPU Family Model Stepping", "CPU Meta Data", "Firmware Record Version",
            "Previous Record Version", "Current Record Version", "Preferred Record Version", "Patch Configuration Used", "Update Status",
            "Update Environment", "Previous Update Revision", "Platform Specific Field 1",
        ]
    );
    assert_eq!(value("FeatureSet"), format!("REG_DWORD:{:#010x}", 0x311B_3DFF & !kf::RDWRFSGSBASE));
    for (name, theirs) in [
        ("Update Revision", "type3:ffffffff"),
        ("Patch Source", "REG_DWORD:0x00000001"),
        ("Record Type", "REG_DWORD:0x00000002"),
        ("CPU Family Model Stepping", "REG_DWORD:0x000c06f2"),
        ("CPU Meta Data", "REG_DWORD:0x00000001"),
        ("Firmware Record Version", "REG_DWORD:0xffffffff"),
        ("Previous Record Version", "REG_DWORD:0xffffffff"),
        ("Current Record Version", "REG_DWORD:0xffffffff"),
        ("Preferred Record Version", "REG_DWORD:0x00000000"),
        ("Patch Configuration Used", "REG_DWORD:0x00000000"),
        ("Update Status", "REG_DWORD:0x00000006"),
        ("Update Environment", "REG_DWORD:0x00000001"),
        ("Previous Update Revision", "type3:ffffffff"),
        ("Platform Specific Field 1", "REG_DWORD:0x00000001"),
    ] {
        assert_eq!(value(name), theirs, "{name}");
    }
}

/// Off Microsoft's hypervisor (a kernel on bare metal, KVM, ...) the key
/// has no microcode update values: OTW does not read the revision (#1361).
#[test]
fn the_central_processor_key_has_no_update_values_off_hyper_v() {
    let bare = |leaf: u32, subleaf: u32| {
        let mut words = crate::kernel::processor::xeon_8573c_cpuid(leaf, subleaf);
        if leaf == 1 {
            words[2] &= !(1 << 31);
        }
        words
    };
    let _x64 = Machine::x64(X86Processor::from_cpuid(bare, 2300));
    let names: Vec<String> = processor::central_processor_values(false).into_iter().map(|(n, _)| n).collect();
    assert_eq!(
        names,
        ["Component Information", "Identifier", "Configuration Data", "ProcessorNameString", "VendorIdentifier", "FeatureSet", "~MHz", "CPU Family Model Stepping"]
    );
}

/// The CentralProcessor key's values are Windows on ARM's, in the 32- and
/// 64-bit views alike (Windows' four control registers left out).
#[test]
fn the_central_processor_key_is_windows_on_arms() {
    let _machine = Machine::arm(cobalt_200());
    let shown = |value: &processor::Value| match value {
        processor::Value::Sz(text) => format!("REG_SZ:{text}"),
        processor::Value::Dword(n) => format!("REG_DWORD:{n:#010x}"),
        processor::Value::Qword(n) => format!("REG_QWORD:{n:#018x}"),
        processor::Value::Raw(kind, bytes) => format!("type{kind}:{}", bytes.iter().map(|b| format!("{b:02x}")).collect::<String>()),
    };
    let ours: Vec<(String, String)> = processor::central_processor_values(true).iter().map(|(n, v)| (format!("reg.{n}"), shown(v))).collect();
    let left_out = ["reg.CP 4080", "reg.CP 4081", "reg.CP 4100", "reg.CP 4510"];
    for section in ARM_PROGRAMS {
        let theirs: Vec<(String, String)> = lines(WINDOWS, section)
            .filter(|(k, _)| k.starts_with("reg.") && !left_out.contains(k))
            // ID_AA64DFR0_EL1: OTW's kernel answers a program's `mrs` of
            // the debug features with 0, and the key says the same.
            .map(|(k, v)| (k.to_string(), if k == "reg.CP 4028" { "REG_QWORD:0x0000000000000000".to_string() } else { v.to_string() }))
            .collect();
        assert_eq!(ours, theirs, "{section}");
    }
    assert_eq!(windows_1345("windows-11-arm x86", "system.Identifier"), format!("REG_SZ:{}", processor::SYSTEM_IDENTIFIER));
}

/// KUSER_SHARED_DATA: NativeProcessorArchitecture and ProcessorFeatures
/// are the machine's. On ARM64 12 and the ARM64 processor's features with
/// the x86 ones the interpreter offers, all of them Windows on ARM's
/// (which adds its emulation's SSE3 and later, and SVE); on x64 9 and
/// what IsProcessorFeaturePresent says, as on x64 Windows, whose page and
/// answers agree. ImageNumberLow and High: the machine's for every
/// program.
#[test]
fn kuser_shared_data_holds_the_machines_processor() {
    use crate::kernel::memory::{machine_features, shared_user_data, shared_user_data_for};
    let shown = |page: &[u8]| -> String { page[0x274..0x2B4].iter().map(|&b| if b != 0 { '1' } else { '0' }).collect() };
    let architecture = |page: &[u8]| u16::from_le_bytes([page[0x26A], page[0x26B]]);
    let arm = cobalt_200();
    let mut page = shared_user_data_for(0xAA64, 10, 0, 26200);
    crate::kernel::processor::put_in_shared_user_data(&mut page, 12, machine_features(Some(&arm.registers)));
    let section = "windows-11-arm arm64";
    assert_eq!(architecture(&page).to_string(), windows(section, "KUSER.NativeProcessorArchitecture"));
    let theirs: Vec<char> = windows(section, "KUSER.ProcessorFeatures").chars().collect();
    let emulation_and_sve = |f: usize| [13, 14, 32, 36, 37, 38].contains(&f) || (46..=59).contains(&f);
    for (feature, ours) in shown(&page).chars().enumerate() {
        match (ours, theirs[feature]) {
            ('1', theirs) => assert_eq!(theirs, '1', "feature {feature}: Windows on ARM's too"),
            (_, '1') => assert!(emulation_and_sve(feature), "feature {feature} missing"),
            _ => {}
        }
    }
    let x64 = shared_user_data(10, 0, 19045);
    assert_eq!(architecture(&x64).to_string(), windows("windows-2025 x64", "KUSER.NativeProcessorArchitecture"));
    let told: String = (0..64).map(|f| if crate::win32::xp::processor_feature(f) { '1' } else { '0' }).collect();
    assert_eq!(shown(&x64), told);
    let windows_told: String = (0..64).map(|f| if windows_has("windows-2025 x64", &format!("IsProcessorFeaturePresent({f})")) { '1' } else { '0' }).collect();
    assert_eq!(windows("windows-2025 x64", "KUSER.ProcessorFeatures"), windows_told, "x64 Windows' page says what it answers");
    for (section, machine) in [("windows-11-arm x86", 0xAA64u16), ("windows-11-arm x64", 0xAA64), ("windows-2025 x86", 0x8664)] {
        let page = shared_user_data_for(machine, 10, 0, 26200);
        for (name, at) in [("ImageNumberLow", 0x2C), ("ImageNumberHigh", 0x2E)] {
            let ours = format!("{:#06x}", u16::from_le_bytes([page[at], page[at + 1]]));
            assert_eq!(ours, windows_1345(section, &format!("KUSER.{name}")), "{section} {name}");
        }
    }
}

/// Windows on ARM's CentralProcessor key names the processor and its
/// maker as the firmware's SMBIOS type 4 structure does (arch1345: the
/// manufacturer and version strings); the clock is Windows' own
/// measurement (3399 against the firmware's 3400), which OTW takes from
/// the firmware.
#[test]
fn the_firmware_names_the_arm_processor() {
    let section = "windows-11-arm arm64";
    assert_eq!(windows_1345(section, "cp.VendorIdentifier"), format!("REG_SZ:{}", windows_1345(section, "smbios.4.0.manufacturer")));
    assert_eq!(windows_1345(section, "cp.ProcessorNameString"), format!("REG_SZ:{}", windows_1345(section, "smbios.4.0.version")));
    let firmware = FirmwareProcessor::new(&windows_1345(section, "smbios.4.0.manufacturer"), &windows_1345(section, "smbios.4.0.version"), 3400);
    let _machine = Machine::arm(ArmMachine { registers: ArmRegisters { midr: 0x410F_D490, ..ArmRegisters::default() }, firmware });
    let values = processor::central_processor_values(true);
    let value = |name: &str| values.iter().find(|(n, _)| n == name).map(|(_, v)| v.clone()).unwrap();
    assert_eq!(value("VendorIdentifier"), processor::Value::Sz("MICROSOFT CORPORATION".into()));
    assert_eq!(value("ProcessorNameString"), processor::Value::Sz("Cobalt 100".into()));
    assert_eq!(value("~MHz"), processor::Value::Dword(3400));
    assert_eq!(value("Identifier"), processor::Value::Sz(windows_1345(section, "cp1.Identifier").trim_start_matches("REG_SZ:").into()));
}
