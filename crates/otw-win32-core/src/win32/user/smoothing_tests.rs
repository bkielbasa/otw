//! The font smoothing SystemParametersInfo reports, as Windows Server 2025
//! and 2022 answer it (#1756: scripts/windows-oracle/fontink.c's
//! `smooth1756` round, runs 51390973833 and 51391913716, printed
//! "on 1 type 2 contrast 1200 orientation 1").

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::super::framemetrics_tests::{call, context, DATA};
#[allow(unused_imports)]
use super::*;

/// Smoothing is on, ClearType, contrast 1200, RGB: a program that asks
/// before choosing how to draw its own text smooths it, as OTW does.
#[test]
fn font_smoothing_is_on_and_cleartype() {
    let (ctx, mut memory) = context();
    for (action, want) in [(0x4A, 1), (0x200A, 2), (0x200C, 1200), (0x2012, 1)] {
        memory.write_u32(DATA, 0xDEAD).unwrap();
        assert_eq!(call(&ctx, &mut memory, "SystemParametersInfoW", &[action, 0, DATA, 0]), 1, "{action:#x}");
        assert_eq!(memory.read_u32(DATA).unwrap(), want, "{action:#x}");
    }
}
