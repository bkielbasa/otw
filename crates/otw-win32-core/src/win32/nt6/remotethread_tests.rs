//! `remotethread` against what Windows answered `vsc2197.c crt`
//! (`testdata/vsc2197-windows.txt`; Server 2025 and 2022, x86 and x64).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::win32::nt6::testing::{call, last_error, x64, x86};

const WINDOWS: &str = include_str!("testdata/vsc2197-windows.txt");

fn windows(version: &str, bits: &str, case: &str) -> String {
    let prefix = format!("{version} {bits} crt {case}: ");
    WINDOWS.lines().find_map(|line| line.strip_prefix(prefix.as_str())).unwrap_or_else(|| panic!("no {prefix}")).to_string()
}

const START: u64 = 0x40_1000;
const ID: u64 = 0x2000;

#[test]
fn no_process_and_unknown_flags_are_refused_as_on_windows() {
    for (bits, (ctx, mut m)) in [("x64", x64()), ("x86", x86())] {
        for version in ["2025", "2022"] {
            let w = |case: &str| windows(version, bits, case);
            ctx.shared.borrow_mut().last_error = 0;
            let handle = call(&ctx, &mut m, "CreateRemoteThreadEx", &[0, 0, 0, START, 7, 0, 0, ID]);
            assert_eq!(format!("handle {} err {}", u32::from(handle != 0), last_error(&ctx)), w("null-process"));
            let own = u64::from(u32::MAX);
            let handle = call(&ctx, &mut m, "CreateRemoteThreadEx", &[own, 0, 0, START, 7, 0x8000_0000, 0, ID]);
            assert_eq!(format!("handle {} err {}", u32::from(handle != 0), last_error(&ctx)), w("bad-flags"));
        }
    }
}

#[test]
fn a_handle_that_is_no_process_is_refused() {
    let (ctx, mut m) = x64();
    // A handle that names no process at all: ERROR_INVALID_HANDLE, as a
    // NULL one.
    let handle = create(&ctx, &mut m, &[0x1234, 0, 0, START, 0, 0, 0, 0], true);
    assert_eq!((handle, last_error(&ctx)), (0, 6));
}
