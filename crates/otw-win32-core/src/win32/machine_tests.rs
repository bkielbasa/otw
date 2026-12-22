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

/// Windows' answer `key` in section `section` ("windows-11-arm x86").
fn windows(section: &str, key: &str) -> String {
    let header = format!("[{section}]");
    let body = WINDOWS.split(header.as_str()).nth(1).unwrap_or_else(|| panic!("no section {section}"));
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
/// its CPUID says. OTW's interpreter runs SSE2 and below: it reports
/// those (no NX, as on x64), and its CPUID says the same.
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
        assert_eq!(crate::win32::xp::processor_feature(feature), ours_leaf1[register] & 1 << bit != 0, "OTW's feature {feature}");
    }
    let ours: Vec<u32> = (0..96).filter(|&f| crate::win32::xp::processor_feature(f)).collect();
    assert_eq!(ours, [2, 3, 6, 8, 10]);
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
    assert_eq!((crate::win32::misc::X86_ON_ARM64_LEVEL, crate::win32::misc::X86_ON_ARM64_REVISION), (level, revision));
    assert_eq!(cpuid(0x8000_0000, 0)[0], 0x8000_0004, "the brand string's leaves");
    let brand: Vec<u8> = (0x8000_0002..=0x8000_0004).flat_map(|leaf| bytes(&cpuid(leaf, 0))).collect();
    let brand = String::from_utf8(brand).unwrap();
    let theirs = windows(section, "cpuid.brand");
    assert_eq!(brand.trim_end_matches('\0').len(), theirs.len(), "47 characters, right-aligned");
    assert_eq!(brand.trim_end_matches('\0').trim_start(), theirs.trim_start().split(" @ ").next().unwrap());
}
