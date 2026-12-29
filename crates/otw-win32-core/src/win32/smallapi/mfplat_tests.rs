//! Media Foundation's start and stop, as a 32-bit and a 64-bit program
//! call them, against Windows' answers to `mfstart2799.c`
//! (testdata/mfstart2799-windows.txt).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::super::testing::{api, both};

const WINDOWS: &str = include_str!("testdata/mfstart2799-windows.txt");
const DLL: &str = "MFPlat.DLL";

#[test]
fn a_start_answers_every_version_and_flag_as_windows_does() {
    for (ctx, mut m) in both() {
        let mut asked = 0;
        for line in WINDOWS.lines() {
            let Some((case, _)) = line.split_once(": ") else { continue };
            let Some((what, value)) = case.split_once(' ') else { continue };
            let Ok(value) = u32::from_str_radix(value, 16) else { continue };
            let args = if what == "version" { [value, 0] } else { [0x20070, value] };
            let answer = api(&ctx, &mut m, DLL, "MFStartup", &args);
            let mut said = format!("{case}: {answer:08x}");
            if answer == 0 {
                said += &format!(" stop={:08x}", api(&ctx, &mut m, DLL, "MFShutdown", &[]));
            }
            assert_eq!(said, line);
            asked += 1;
        }
        assert_eq!(asked, 24, "15 versions and 9 flags");
    }
}

#[test]
fn a_stop_without_a_start_succeeds() {
    for (ctx, mut m) in both() {
        assert_eq!(api(&ctx, &mut m, DLL, "MFShutdown", &[]), 0);
        assert_eq!(api(&ctx, &mut m, DLL, "MFStartup", &[0x20070, 1]), 0);
        assert_eq!(api(&ctx, &mut m, DLL, "MFShutdown", &[]), 0);
        assert_eq!(api(&ctx, &mut m, DLL, "MFShutdown", &[]), 0);
    }
}
