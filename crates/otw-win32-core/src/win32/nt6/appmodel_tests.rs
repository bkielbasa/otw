//! `appmodel` against what Windows answered `appdata2738.cpp flat`
//! (`testdata/appdata2738-windows.txt`; Server 2025 and 2022, x86 and x64).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::win32::nt6::testing::{call, call32, last_error, x64, x86, High, Sparse};

const WINDOWS: &str = include_str!("testdata/appdata2738-windows.txt");

const LENGTH: u64 = 0x2000;
const COUNT: u64 = 0x2010;
const BUFFER: u64 = 0x3000;
const PSEUDO_TOKEN: u64 = 0xFFFF_FFFC;

/// The arguments of the probe's call `case` of `name`.
fn arguments(name: &str, case: &str) -> Vec<u64> {
    let length = if case == "no-length" { 0 } else { LENGTH };
    let buffer = if case == "buffer" || case == "no-length" { BUFFER } else { 0 };
    let count = if case == "no-count" { 0 } else { COUNT };
    let flags = match case {
        "flags-0" => 0,
        "flags-ffffffff" => 0xFFFF_FFFF,
        _ => 0x10,
    };
    let kind = case.strip_prefix("type-").map_or(0, |n| n.parse().unwrap());
    // (The probe's own token is the pseudo one here.)
    let token = match case {
        "no-token" => 0,
        "bad-token" => 0x7770,
        _ => PSEUDO_TOKEN,
    };
    match name {
        "GetCurrentPackagePath2" => vec![kind, length, buffer],
        "GetCurrentPackageInfo" => vec![flags, length, buffer, count],
        "GetCurrentPackageInfo2" | "GetCurrentPackageInfo3" => vec![flags, kind, length, buffer, count],
        _ if name.ends_with("FromToken") => vec![token, length, buffer],
        _ => vec![length, buffer],
    }
}

/// The probe's line for `case` of `name`, asked through `ask`.
fn line(ctx: &ApiContext, m: &mut Sparse, name: &str, case: &str, ask: impl FnOnce(&ApiContext, &mut Sparse, &[u64]) -> u64) -> String {
    m.write_u32(LENGTH as u32, if case == "buffer" || case == "length-no-buffer" { 64 } else { 0 }).unwrap();
    m.write_u32(COUNT as u32, 0x77).unwrap();
    m.write_bytes(BUFFER as u32, &[0xCC; 64]).unwrap();
    ctx.shared.borrow_mut().last_error = 0x1234;
    let result = ask(ctx, m, &arguments(name, case)) as u32 as i32;
    let kept = m.read_bytes(BUFFER as u32, 64).unwrap() == [0xCC; 64];
    format!(
        "{name} {case} = {result} length {:x} count {:x} buffer {} last {:x}",
        m.read_u32(LENGTH as u32).unwrap(),
        m.read_u32(COUNT as u32).unwrap(),
        if kept { "as it was" } else { "written" },
        last_error(ctx)
    )
}

#[test]
fn a_program_with_no_package_is_told_so_as_windows_tells_it() {
    let mut checked = 0;
    for want in WINDOWS.lines().filter(|l| !l.starts_with('#')) {
        let mut words = want.split(' ');
        let (name, case) = (words.next().unwrap(), words.next().unwrap());
        let (ctx, mut m) = x64();
        assert_eq!(line(&ctx, &mut m, name, case, |ctx, m, a| call(ctx, m, name, a)), want, "64-bit");
        let (ctx, mut m) = x86();
        let narrow = |ctx: &ApiContext, m: &mut Sparse, a: &[u64]| {
            let a: Vec<u32> = a.iter().map(|&a| a as u32).collect();
            call32(ctx, m, "kernelbase.dll", name, &a)
        };
        assert_eq!(line(&ctx, &mut m, name, case, narrow), want, "32-bit");
        checked += 1;
    }
    assert_eq!(checked, 68);
}

#[test]
fn a_length_whose_low_half_is_0_is_no_null() {
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().x64 = true;
    let mut m = High::new();
    let at = 0x8_0000_0000;
    m.write_u32_at(at, 64).unwrap();
    assert_eq!(super::call(&ctx, &mut m, "GetCurrentPackageFullName", &[at, 0x9_0000_0000]), Some(APPMODEL_ERROR_NO_PACKAGE));
    assert_eq!(super::call(&ctx, &mut m, "GetCurrentPackagePath2", &[0, at, 0]), Some(ERROR_INVALID_PARAMETER));
}
