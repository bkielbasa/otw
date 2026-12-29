//! The processor features an x64 machine's programs are told of
//! (IsProcessorFeaturePresent, KUSER_SHARED_DATA's ProcessorFeatures), from
//! the CPUID and the XCR0 the same programs read (#2704).
//!
//! Windows tells x86 and x64 programs of the same ones (measured,
//! testdata/pf2704-windows.txt and cpu1361-windows.txt: Intel and AMD, with
//! AVX-512 and without). A program that is told less than its CPUID says
//! does not start (Paint.NET asks for SSE4.2 here); one told more would run
//! what faults.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::processor::{x86_features, PF_NX_ENABLED};
use core::sync::atomic::{AtomicU64, Ordering};

/// The features Windows tells that OTW does not, though the processor may
/// have what they name: 22 (RDFSBASE and its siblings: OTW leaves
/// CR4.FSGSBASE off, so they fault), 23 (`int 29h`, which is no feature of
/// the processor: every Windows since 8 has it; without it a C runtime ends
/// the program in its older way), and 41 (AVX-512F: Windows tells it where
/// XCR0 has its state, which the kernel does not keep). Nor 21 and 60, which
/// some Windows versions tell on the same processor and others do not.
#[cfg(test)]
pub(crate) const NOT_TOLD: [u32; 5] = [21, 22, 23, 41, 60];

/// The features (a mask of `PF_*` numbers) of the x64 processor `cpuid`
/// (leaf, subleaf) describes, whose XCR0 is `xcr0` (0 without
/// CR4.OSXSAVE), and NX.
pub fn x64_windows_features(cpuid: impl Fn(u32, u32) -> [u32; 4], xcr0: u64) -> u64 {
    const AVX_STATE: u64 = 0b110;
    let max = cpuid(0, 0)[0];
    let leaf1 = if max >= 1 { cpuid(1, 0) } else { [0; 4] };
    let leaf7 = if max >= 7 { cpuid(7, 0) } else { [0; 4] };
    let extended = if cpuid(0x8000_0000, 0)[0] >= 0x8000_0001 { cpuid(0x8000_0001, 0) } else { [0; 4] };
    let bit = |register: u32, at: u32| register & 1 << at != 0;
    let osxsave = bit(leaf1[2], 27);
    let avx = osxsave && xcr0 & AVX_STATE == AVX_STATE && bit(leaf1[2], 28);
    let mut told = x86_features(leaf1) as u64 | 1 << PF_NX_ENABLED;
    for (feature, present) in [
        (9, bit(leaf1[3], 6)),         // PF_PAE_ENABLED
        (17, osxsave),                 // PF_XSAVE_ENABLED
        (28, bit(leaf1[2], 30)),       // PF_RDRAND_INSTRUCTION_AVAILABLE
        (32, bit(extended[3], 27)),    // PF_RDTSCP_INSTRUCTION_AVAILABLE
        (33, bit(leaf7[2], 22)),       // PF_RDPID_INSTRUCTION_AVAILABLE
        (39, avx),                     // PF_AVX_INSTRUCTIONS_AVAILABLE
        (40, avx && bit(leaf7[1], 5)), // PF_AVX2_INSTRUCTIONS_AVAILABLE
        (42, bit(leaf7[1], 9)),        // PF_ERMS_AVAILABLE
    ] {
        told |= u64::from(present) << feature;
    }
    told
}

/// The x86_64 kernel's processor's features; 0 where no kernel said them.
static TOLD: AtomicU64 = AtomicU64::new(0);

/// The x86_64 kernel says its processor's features, once, at its start.
pub fn set_x64_features(features: u64) {
    TOLD.store(features, Ordering::Release);
}

/// The features this x64 machine's programs are told of: its kernel's
/// processor's, else those of the processor the runner emulates.
pub fn x64_features() -> u64 {
    match TOLD.load(Ordering::Acquire) {
        0 => hosted(),
        told => told,
    }
}

#[cfg(feature = "emulator")]
fn hosted() -> u64 {
    crate::cpu::emulated_features()
}

/// No kernel's processor and no emulated one: what every x86-64 one has.
#[cfg(not(feature = "emulator"))]
fn hosted() -> u64 {
    1 << 2 | 1 << 3 | 1 << 6 | 1 << 8 | 1 << 10 | 1 << PF_NX_ENABLED
}
