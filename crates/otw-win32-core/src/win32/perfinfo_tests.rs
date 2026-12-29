//! GetPerformanceInfo and CallNtPowerInformation (#2132), replayed against
//! Windows' answers to `vsc2132.c` (testdata/vsc2132-windows.txt and round
//! b's vsc2132b-windows.txt, Server 2025, x64; the x86 run's are the same
//! but for the structures' sizes) for 32- and 64-bit programs.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::kernel::{pe::ImportName, syscall::{Args, SystemCalls}};
use crate::win32::nt6::testing::{x64, x86, Sparse};
use crate::win32::{ApiContext, GuestMemory};

const WINDOWS: &str = include_str!("testdata/vsc2132-windows.txt");
const WINDOWS_B: &str = include_str!("testdata/vsc2132b-windows.txt");
const BUF: u32 = 0x4000;

fn both() -> [(ApiContext, Sparse); 2] {
    let pair = [x86(), x64()];
    for (ctx, _) in &pair {
        ctx.shared.borrow_mut().processors = 4;
    }
    pair
}

/// `dll!name` as the process's program calls it.
fn api(ctx: &ApiContext, m: &mut Sparse, dll: &str, name: &str, args: &[u32]) -> u32 {
    if m.1 == 8 {
        let wide = Args::new(args.iter().map(|&a| u64::from(a)).collect(), true);
        SystemCalls::call(ctx, m, dll, &ImportName::ByName(name.into()), &wide, 0).unwrap_or_else(|| panic!("{name} (64-bit)")).value
    } else {
        crate::win32::nt6::testing::call32(ctx, m, dll, name, args) as u32
    }
}

fn error(ctx: &ApiContext) -> u32 {
    ctx.shared.borrow().last_error
}

/// Windows' line that starts with `prefix`.
fn line<'a>(text: &'a str, prefix: &str) -> &'a str {
    text.lines().find(|l| l.starts_with(prefix)).unwrap_or_else(|| panic!("no line {prefix:?}"))
}

/// The bytes a call wrote: up to the last that is not `fill`.
fn written(m: &mut Sparse, at: u32, len: usize, fill: u8) -> usize {
    let bytes = m.read_bytes(at, len).unwrap();
    bytes.iter().rposition(|&b| b != fill).map_or(0, |i| i + 1)
}

/// A line of the x64 run as a 32-bit program sees it: its sizes theirs.
fn for_x86(line: &str, x64: bool) -> String {
    if x64 {
        return line.to_string();
    }
    line.replace("cb 104", "cb 56").replace("cb 103", "cb 55").replace("cb 120", "cb 72").replace("written to 100", "written to 56").replace("cb field 104", "cb field 56")
}

#[test]
fn get_performance_info_takes_its_size_and_writes_the_structure_as_on_windows() {
    for (ctx, mut m) in both() {
        let x64 = m.1 == 8;
        let size: u32 = if x64 { 104 } else { 56 };
        for (dll, name, label) in [("KERNEL32.dll", "K32GetPerformanceInfo", "K32"), ("PSAPI.DLL", "GetPerformanceInfo", "psapi")] {
            let cases: &[u32] = if label == "K32" { &[size, size - 1, size + 16, 4, 0] } else { &[size, size - 1] };
            for &cb in cases {
                let _ = m.write_bytes(BUF, &[0xCC; 256]);
                api(&ctx, &mut m, "KERNEL32.dll", "SetLastError", &[0]);
                let ret = api(&ctx, &mut m, dll, name, &[BUF, cb]);
                let field = m.read_u32(BUF).unwrap();
                let ours = format!("perf {label} cb {cb}: ret {ret} err {} written to {} cb field {field}", error(&ctx), written(&mut m, BUF, 256, 0xCC));
                let text = if label == "K32" { WINDOWS } else { WINDOWS_B };
                let theirs = for_x86(line(text, &format!("perf {label} cb {}:", if x64 { cb } else { [104, 103, 120, 4, 0][[size, size - 1, size + 16, 4, 0].iter().position(|&c| c == cb).unwrap()] })), x64);
                assert_eq!(ours, theirs, "{} bit", m.1 * 8);
            }
        }
    }
}

#[test]
fn get_performance_info_agrees_with_global_memory_status_as_on_windows() {
    for (ctx, mut m) in both() {
        let ptr = m.1 as usize;
        assert_eq!(api(&ctx, &mut m, "KERNEL32.dll", "K32GetPerformanceInfo", &[BUF, 104]), 1);
        let bytes = m.read_bytes(BUF, if ptr == 8 { 100 } else { 56 }).unwrap();
        let field = |i: usize| {
            let at = ptr + i * ptr;
            let mut wide = [0u8; 8];
            wide[..ptr].copy_from_slice(&bytes[at..at + ptr]);
            u64::from_le_bytes(wide)
        };
        let (commit, limit, peak, physical, available, cache, kernel, paged, nonpaged, page) =
            (field(0), field(1), field(2), field(3), field(4), field(5), field(6), field(7), field(8), field(9));
        let counts = ptr + 10 * ptr;
        let count = |i: usize| u32::from_le_bytes(bytes[counts + 4 * i..counts + 4 * i + 4].try_into().unwrap());
        let (handles, processes, threads) = (count(0), count(1), count(2));
        assert_eq!(page, 4096);
        // GlobalMemoryStatusEx's MEMORYSTATUSEX, through the same call.
        let status = 0x6000;
        let _ = m.write_u32(status, 64);
        assert_eq!(api(&ctx, &mut m, "KERNEL32.dll", "GlobalMemoryStatusEx", &[status]), 1);
        let mut q = |i: u32| m.read_u64(status + 8 + 8 * i).unwrap();
        let (total_phys, avail_phys, total_file, avail_file) = (q(0), q(1), q(2), q(3));
        let yes = |b: bool| if b { "yes" } else { "no" };
        let near = |a: u64, b: u64, slack: u64| a.abs_diff(b) <= slack;
        for (prefix, ours) in [
            ("perf commit total <= limit", commit <= limit),
            ("perf commit total <= peak", commit <= peak),
            ("perf peak <= limit", peak <= limit),
            ("perf available < physical", available < physical),
            ("perf cache < physical", cache < physical),
            ("perf kernel = paged + nonpaged", kernel == paged + nonpaged),
            ("perf kernel < physical", kernel < physical),
            ("perf physical pages = GlobalMemoryStatusEx total phys / page", physical == total_phys / page),
            ("perf available ~ avail phys (64 MiB)", near(available * page, avail_phys, 64 << 20)),
            ("perf commit limit = total page file / page", limit == total_file / page),
            ("perf commit total ~ page file used (64 MiB)", near(commit * page, total_file - avail_file, 64 << 20)),
            ("perf commit limit >= physical", limit >= physical),
        ] {
            assert_eq!(format!("{prefix}: {}", yes(ours)), line(WINDOWS, prefix), "{} bit", ptr * 8);
        }
        assert_eq!(
            format!("perf system cache > 0: {}; kernel paged > 0: {}; nonpaged > 0: {}", yes(cache > 0), yes(paged > 0), yes(nonpaged > 0)),
            line(WINDOWS, "perf system cache > 0:"),
            "{} bit",
            ptr * 8,
        );
        let list = crate::win32::procs::api::all(&ctx, &mut m);
        assert_eq!(processes as usize, list.len());
        assert_eq!(threads as usize, list.iter().map(|i| i.threads.len()).sum::<usize>());
        assert_eq!(handles, list.iter().map(|i| i.handles).sum::<u32>());
    }
}

#[test]
fn the_pages_follow_the_memory_and_the_peak_stays() {
    let gib = 1u64 << 30;
    let first = crate::win32::perfinfo::pages(8 * gib, 6 * gib, gib / 2);
    assert_eq!(first.physical_total, 8 * gib / 4096);
    assert_eq!(first.physical_available, 6 * gib / 4096);
    assert_eq!(first.commit_total, 2 * gib / 4096);
    assert_eq!(first.commit_limit, 10 * gib / 4096);
    assert!(first.system_cache > 0 && first.kernel_paged > 0 && first.kernel_nonpaged > 0);
    assert_eq!(first.system_cache + first.kernel_paged + first.kernel_nonpaged, (2 * gib - gib / 2) / 4096);
    // Less in use later: the peak is what was.
    let later = crate::win32::perfinfo::pages(8 * gib, 7 * gib, gib / 2);
    assert_eq!(later.commit_total, gib / 4096);
    assert!(later.commit_peak >= first.commit_total);
    // Even when working sets cover all used memory, the cache and both pools stay nonzero and below physical.
    let covered = crate::win32::perfinfo::pages(8 * gib, 7 * gib, 2 * gib);
    assert!(covered.system_cache > 0 && covered.kernel_paged > 0 && covered.kernel_nonpaged > 0);
    assert!(covered.system_cache < covered.physical_total);
    assert!(covered.kernel_paged + covered.kernel_nonpaged < covered.physical_total);
    // More free than there is: none in use.
    let idle = crate::win32::perfinfo::pages(gib, 2 * gib, 0);
    assert_eq!(idle.commit_total, 0);
    assert!(idle.system_cache > 0 && idle.kernel_paged > 0 && idle.kernel_nonpaged > 0);
    assert_eq!(crate::win32::perfinfo::pages(0, 0, 0).system_cache, 0);
}

/// CallNtPowerInformation(level, input, input size, output, size): the
/// status, written twice (into zeros and into 0xFF) as the probe does,
/// and how far either was written.
fn power(ctx: &ApiContext, m: &mut Sparse, level: u32, size: u32) -> (u32, u32, usize) {
    let output = if size == 0 { 0 } else { BUF };
    let _ = m.write_bytes(BUF, &[0; 4096]);
    let s1 = api(ctx, m, "POWRPROF.dll", "CallNtPowerInformation", &[level, 0, 0, output, size]);
    let zeros = written(m, BUF, 4096, 0);
    let _ = m.write_bytes(BUF, &[0xFF; 4096]);
    let s2 = api(ctx, m, "POWRPROF.dll", "CallNtPowerInformation", &[level, 0, 0, output, size]);
    (s1, s2, zeros.max(written(m, BUF, 4096, 0xFF)))
}

#[test]
fn power_information_levels_answer_as_on_windows() {
    for (ctx, mut m) in both() {
        for level in [0, 1, 4, 5, 8, 9, 12, 14, 15, 16, 18, 19, 22, 29, 32, 33, 34, 35, 36, 38, 40, 46, 200, u32::MAX] {
            for (what, size) in [("big", 4096), ("none", 0), ("four", 4)] {
                let (s1, s2, extent) = power(&ctx, &mut m, level, size);
                let ours = format!("power level {} {what} size {size}: status {s1:08x} {s2:08x} written {extent}", level as i32);
                let theirs = line(WINDOWS, &format!("power level {} {what} ", level as i32));
                assert_eq!(ours, theirs, "{} bit", m.1 * 8);
            }
        }
    }
}

#[test]
fn power_information_contents_are_the_machines() {
    for (ctx, mut m) in both() {
        let hex = |m: &mut Sparse, n: usize| m.read_bytes(BUF, n).unwrap().iter().map(|b| format!(" {b:02x}")).collect::<String>();
        // The policies as the runners had them.
        for (level, n) in [(8, 232), (9, 24)] {
            power(&ctx, &mut m, level, 512);
            let ours = format!("power b level {level}: status 00000000 bytes{}", hex(&mut m, n));
            assert_eq!(ours, line(WINDOWS_B, &format!("power b level {level}:")));
        }
        // The capabilities are GetPwrCapabilities'.
        power(&ctx, &mut m, 4, 512);
        let level = m.read_bytes(BUF, 76).unwrap();
        let caps = 0x7000;
        assert_eq!(api(&ctx, &mut m, "POWRPROF.dll", "GetPwrCapabilities", &[caps]), 1);
        assert_eq!(level, m.read_bytes(caps, 76).unwrap());
        // On AC, no battery: as the runners.
        power(&ctx, &mut m, 5, 512);
        let b = m.read_bytes(BUF, 4).unwrap();
        let ours = format!("power battery: status 00000000 ac {} present {} charging {} discharging {}", b[0], b[1], b[2], b[3]);
        assert_eq!(ours, line(WINDOWS, "power battery:"));
        power(&ctx, &mut m, 12, 512);
        assert_eq!(format!("power information: status 00000000 cooling mode {}", m.read_u32(BUF + 12).unwrap()), line(WINDOWS, "power information:"));
        power(&ctx, &mut m, 16, 512);
        assert_eq!(format!("power execution state: status 00000000 value {:08x}", m.read_u32(BUF).unwrap()), line(WINDOWS, "power execution state:"));
        for (level, what) in [(14, "wake"), (15, "sleep")] {
            power(&ctx, &mut m, level, 512);
            let nonzero = if m.read_u64(BUF).unwrap() != 0 { "yes" } else { "no" };
            assert_eq!(format!("power last {what}: status 00000000 nonzero {nonzero}"), line(WINDOWS, &format!("power last {what}:")));
        }
        // An input is a setting.
        for level in [8u32, 9, 4, 5, 12] {
            let _ = m.write_u32(0x7800, 0);
            let status = api(&ctx, &mut m, "POWRPROF.dll", "CallNtPowerInformation", &[level, 0x7800, 4, BUF, 512]);
            assert_eq!(format!("power b level {level} with input: status {status:08x}"), line(WINDOWS_B, &format!("power b level {level} with input:")));
        }
    }
}

#[test]
fn processor_information_is_an_entry_per_processor_at_the_machines_clock() {
    let arm64 = crate::win32::SharedState::KERNEL_ARM64 || crate::win32::arm_machine().is_some();
    let mhz = crate::win32::processor::central_processor_values(arm64)
        .into_iter()
        .find_map(|(n, v)| match (n.as_str(), v) {
            ("~MHz", crate::win32::processor::Value::Dword(mhz)) => Some(mhz),
            _ => None,
        })
        .unwrap();
    for (ctx, mut m) in both() {
        let n = crate::win32::processor_count(&ctx, m.1 == 8);
        assert_eq!(n, 4);
        let call = |m: &mut Sparse, input: u32, input_size: u32, output: u32, size: u32| {
            let _ = m.write_bytes(BUF, &[0xCC; 512]);
            api(&ctx, m, "POWRPROF.dll", "CallNtPowerInformation", &[11, input, input_size, output, size])
        };
        let status = call(&mut m, 0, 0, BUF, n * 24);
        assert_eq!(format!("power processors: status {status:08x} sizeof 24"), line(WINDOWS, "power processors: status"));
        let entry = |m: &mut Sparse, i: u32| (0..6).map(|f| m.read_u32(BUF + i * 24 + f * 4).unwrap()).collect::<Vec<u32>>();
        let yes = |b: bool| if b { "yes" } else { "no" };
        let all = |m: &mut Sparse, f: &dyn Fn(u32, &[u32]) -> bool| (0..n).all(|i| f(i, &entry(m, i)));
        let ours = format!(
            "power processors: numbers in order {}, limit = max {}, current = max {}, current <= max {}, max = ~MHz {}, all max the same {}",
            yes(all(&mut m, &|i, e| e[0] == i)),
            yes(all(&mut m, &|_, e| e[3] == e[1])),
            yes(all(&mut m, &|_, e| e[2] == e[1])),
            yes(all(&mut m, &|_, e| e[2] <= e[1])),
            yes(all(&mut m, &|_, e| e[1] == mhz)),
            yes(all(&mut m, &|_, e| e[1] == mhz)),
        );
        assert_eq!(ours, line(WINDOWS, "power processors: numbers"));
        let first = entry(&mut m, 0);
        let past = m.read_u32(BUF + n * 24).unwrap() == 0xCCCC_CCCC;
        assert_eq!(
            format!("power processors: idle states max {} current {}; past the last untouched {}", first[4], first[5], yes(past)),
            line(WINDOWS, "power processors: idle states")
        );
        let untouched = |m: &mut Sparse| yes(m.read_u32(BUF).unwrap() == 0xCCCC_CCCC);
        let status = call(&mut m, 0, 0, BUF, n * 24 - 1);
        assert_eq!(format!("power processors size - 1: status {status:08x} first untouched {}", untouched(&mut m)), line(WINDOWS, "power processors size - 1:"));
        let status = call(&mut m, 0, 0, BUF, 24);
        assert_eq!(format!("power processors one entry (of several): status {status:08x} first untouched {}", untouched(&mut m)), line(WINDOWS, "power processors one entry"));
        let status = call(&mut m, 0, 0, BUF, (n + 2) * 24);
        let extra = yes(m.read_u32(BUF + n * 24).unwrap() == 0xCCCC_CCCC);
        assert_eq!(format!("power processors size + 2 entries: status {status:08x} extra untouched {extra}"), line(WINDOWS, "power processors size + 2"));
        for (prefix, input, input_size, output, size) in [
            ("power processors null out:", 0, 0, 0, n * 24),
            ("power processors null out size 0:", 0, 0, 0, 0),
            ("power processors with input:", 0x7800, 4, BUF, n * 24),
        ] {
            let status = call(&mut m, input, input_size, output, size);
            assert_eq!(format!("{prefix} status {status:08x}"), line(WINDOWS, prefix));
        }
        let status = call(&mut m, 0, 0, BUF, n * 24 + 23);
        assert_eq!(format!("power b processors size + 23: status {status:08x}"), line(WINDOWS_B, "power b processors size + 23:"));
        let status = call(&mut m, 0, 4, BUF, n * 24);
        assert_eq!(format!("power b processors null input size 4: status {status:08x}"), line(WINDOWS_B, "power b processors null input"));
    }
}

/// A 64-bit program's structures above 4 GiB are written there whole,
/// nothing at their low halves.
#[test]
fn the_structures_are_written_above_4_gib_whole() {
    use crate::win32::GuestMemoryAt;
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().x64 = true;
    ctx.shared.borrow_mut().processors = 2;
    let mut m = crate::win32::nt6::testing::High::new();
    let h = 0x8_0000_0000u64;
    let call = |m: &mut crate::win32::nt6::testing::High, dll: &str, name: &str, args: &[u64]| {
        SystemCalls::call(&ctx, m, dll, &ImportName::ByName(name.into()), &Args::new(args.to_vec(), true), 0).unwrap().value
    };
    assert_eq!(call(&mut m, "KERNEL32.dll", "K32GetPerformanceInfo", &[h, 104]), 1);
    assert_eq!(m.read_u32_at(h), Some(104));
    assert_ne!(m.read_u64_at(h + 32), Some(0), "the physical pages");
    assert_ne!(m.read_u64_at(h + 48), Some(0), "the system cache");
    assert_ne!(m.read_u64_at(h + 64), Some(0), "the paged pool");
    assert_ne!(m.read_u64_at(h + 72), Some(0), "the non-paged pool");
    assert_eq!(m.read_u64_at(h + 56), Some(m.read_u64_at(h + 64).unwrap() + m.read_u64_at(h + 72).unwrap()));
    assert_eq!(call(&mut m, "POWRPROF.dll", "CallNtPowerInformation", &[11, 0, 0, h + 0x100, 48]), 0);
    assert_eq!((m.read_u32_at(h + 0x100), m.read_u32_at(h + 0x118)), (Some(0), Some(1)), "an entry per processor");
    let written: Vec<u32> = (0..0x1_0000u32).filter(|a| m.low.memory.0.contains_key(a)).take(4).collect();
    assert!(written.is_empty(), "written at the low halves: {written:x?}");
}
