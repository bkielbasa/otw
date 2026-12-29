//! The features told are those Windows told on the same processors (#2704).

use super::x64_features::{x64_windows_features, NOT_TOLD};
use std::{format, string::String, vec::Vec};

const PF2704: &str = include_str!("testdata/pf2704-windows.txt");
const CPU1361: &str = include_str!("testdata/cpu1361-windows.txt");

fn hex(text: &str) -> u64 {
    u64::from_str_radix(text.trim_start_matches("0x"), 16).unwrap()
}

/// The runs of a recording: name and lines.
fn runs(text: &str) -> Vec<(&str, Vec<&str>)> {
    let mut runs: Vec<(&str, Vec<&str>)> = Vec::new();
    for line in text.lines().filter(|l| !l.starts_with('#') && !l.is_empty()) {
        if line.starts_with('[') {
            runs.push((line, Vec::new()));
        } else {
            runs.last_mut().unwrap().1.push(line);
        }
    }
    runs
}

fn value<'a>(lines: &[&'a str], key: &str) -> &'a str {
    lines.iter().find_map(|l| l.strip_prefix(key)?.strip_prefix('=')).unwrap_or_else(|| panic!("{key}"))
}

/// CPUID as a run recorded it (0 for a leaf it did not print).
fn recorded(lines: &[&str], leaf: u32, subleaf: u32) -> [u32; 4] {
    let key = format!("cpuid({leaf:#010x}.{subleaf})=");
    let Some(words) = lines.iter().find_map(|l| l.strip_prefix(key.as_str())) else { return [0; 4] };
    let words: Vec<u32> = words.split(' ').map(|w| hex(w) as u32).collect();
    [words[0], words[1], words[2], words[3]]
}

fn numbers(list: &str) -> Vec<u32> {
    list.split(',').filter(|n| !n.is_empty()).map(|n| n.parse().unwrap()).collect()
}

fn told(features: u64) -> Vec<u32> {
    (0..64).filter(|f| features >> f & 1 != 0).collect()
}

/// Every run, both widths: what Windows told of that CPUID and XCR0, but
/// for the numbers OTW leaves out on purpose.
#[test]
fn features_are_windows_from_each_runs_cpuid_and_xcr0() {
    let mut seen = 0;
    for (text, key) in [(PF2704, "features"), (CPU1361, "IsProcessorFeaturePresent")] {
        for (name, lines) in runs(text) {
            let windows: Vec<u32> = numbers(value(&lines, key)).into_iter().filter(|f| !NOT_TOLD.contains(f)).collect();
            let ours = x64_windows_features(|leaf, subleaf| recorded(&lines, leaf, subleaf), hex(value(&lines, "xcr0")));
            assert_eq!(told(ours), windows, "{name}");
            seen += 1;
        }
    }
    assert_eq!(seen, 16);
}

/// The same machine tells an x86 and an x64 program of the same features,
/// and its page holds what the function answers.
#[test]
fn windows_tells_both_widths_the_same_and_so_does_its_page() {
    let runs = runs(PF2704);
    for pair in runs.chunks(2) {
        assert!(pair[0].0.ends_with("x86]") && pair[1].0.ends_with("x64]"));
        assert_eq!(value(&pair[0].1, "features"), value(&pair[1].1, "features"));
        for (_, lines) in pair {
            assert_eq!(value(lines, "features"), value(lines, "kuser"));
        }
    }
}

/// AVX and AVX2 need the processor's bit, CR4.OSXSAVE and XCR0's: a kernel
/// that saves no AVX state tells of neither, as a program's own test
/// (CPUID, then XGETBV) finds. The SSE ones need nothing of the kernel.
#[test]
fn avx_is_told_only_where_its_state_is_kept() {
    let runs = runs(PF2704);
    let lines = &runs[0].1;
    let on = |xcr0: u64, clear_osxsave: bool| {
        told(x64_windows_features(
            |leaf, subleaf| {
                let mut answer = recorded(lines, leaf, subleaf);
                if leaf == 1 && clear_osxsave {
                    answer[2] &= !(1 << 27);
                }
                answer
            },
            xcr0,
        ))
    };
    let has = |features: &[u32], wanted: &[u32]| wanted.iter().map(|f| features.contains(f)).collect::<Vec<_>>();
    assert_eq!(has(&on(7, false), &[17, 39, 40]), [true, true, true]);
    assert_eq!(has(&on(3, false), &[17, 39, 40]), [true, false, false]);
    assert_eq!(has(&on(0, true), &[17, 39, 40]), [false, false, false]);
    assert_eq!(has(&on(0, true), &[2, 10, 12, 13, 14, 36, 37, 38]), [true; 8]);
}

/// Leaves a processor does not have are not read as its features (an Intel
/// one answers a leaf past its last with the last one's).
#[test]
fn leaves_past_the_last_say_nothing() {
    let all = |max: u32, extended: u32| {
        x64_windows_features(
            move |leaf, _| match leaf {
                0 => [max, 0, 0, 0],
                0x8000_0000 => [extended, 0, 0, 0],
                _ => [u32::MAX; 4],
            },
            7,
        )
    };
    assert_eq!(told(all(0, 0)), [12]);
    assert_eq!(told(all(1, 0x8000_0000)), [2, 3, 6, 8, 9, 10, 12, 13, 14, 17, 28, 36, 37, 38, 39]);
    assert_eq!(told(all(7, 0x8000_0001)), [2, 3, 6, 8, 9, 10, 12, 13, 14, 17, 28, 32, 33, 36, 37, 38, 39, 40, 42]);
}

/// What the runner tells is what a program there finds with CPUID, in both
/// widths: SSE4.2 and XSAVE among it, no AVX.
#[cfg(feature = "emulator")]
#[test]
fn the_runner_tells_what_its_emulated_processor_says() {
    use unicorn_engine::{Arch, Mode, Prot, RegisterX86 as Reg, Unicorn};
    let ours = crate::cpu::emulated_features();
    for (mode, name) in [(Mode::MODE_32, "x86"), (Mode::MODE_64, "x64")] {
        let mut uc = Unicorn::new(Arch::X86, mode).unwrap();
        uc.mem_map(0x1000, 0x1000, Prot::ALL).unwrap();
        // cpuid; xgetbv
        uc.mem_write(0x1000, &[0x0F, 0xA2, 0x0F, 0x01, 0xD0]).unwrap();
        uc.reg_write(Reg::ECX, 0).unwrap();
        uc.emu_start(0x1002, 0x1005, 0, 1).unwrap();
        let xcr0 = uc.reg_read(Reg::EAX).unwrap() as u32;
        assert_eq!(xcr0 & 7, 3, "{name}: no AVX state");
        let cpuid = std::cell::RefCell::new(uc);
        let theirs = x64_windows_features(
            |leaf, subleaf| {
                let mut uc = cpuid.borrow_mut();
                uc.reg_write(Reg::EAX, leaf.into()).unwrap();
                uc.reg_write(Reg::ECX, subleaf.into()).unwrap();
                uc.emu_start(0x1000, 0x1002, 0, 1).unwrap();
                [Reg::EAX, Reg::EBX, Reg::ECX, Reg::EDX].map(|r| uc.reg_read(r).unwrap() as u32)
            },
            xcr0.into(),
        );
        assert_eq!(told(theirs), told(ours), "{name}");
    }
    let has: String = [13, 14, 36, 37, 38, 17, 39, 40].iter().map(|f| if ours >> f & 1 != 0 { '1' } else { '0' }).collect();
    assert_eq!(has, "11111100");
}
