//! `loaderlock` against what Windows answered `vsc2197.c ldr`
//! (`testdata/vsc2197-windows.txt`; Server 2025 and 2022, x86 and x64).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::win32::nt6::testing::{call, x64, x86, Sparse};
use crate::win32::GuestMemory;

const WINDOWS: &str = include_str!("testdata/vsc2197-windows.txt");

fn windows(version: &str, bits: &str, case: &str) -> String {
    let prefix = format!("{version} {bits} ldr {case}: ");
    WINDOWS.lines().find_map(|line| line.strip_prefix(prefix.as_str())).unwrap_or_else(|| panic!("no {prefix}")).to_string()
}

const STATE: u64 = 0x1000;
const COOKIE: u64 = 0x1010;

fn lock(ctx: &ApiContext, m: &mut Sparse, flags: u64, state: bool, cookie: bool) -> (u64, u32, u64) {
    m.write_u32(STATE as u32, 77).unwrap();
    m.write_ptr(COOKIE as u32, 0x55).unwrap();
    let status = call(ctx, m, "LdrLockLoaderLock", &[flags, if state { STATE } else { 0 }, if cookie { COOKIE } else { 0 }]);
    (status, m.read_u32(STATE as u32).unwrap(), m.read_ptr(COOKIE as u32).unwrap())
}

fn unlock(ctx: &ApiContext, m: &mut Sparse, flags: u64, cookie: u64) -> String {
    format!("status {:#x}", call(ctx, m, "LdrUnlockLoaderLock", &[flags, cookie])).replace("0x0", "0")
}

#[test]
fn the_loader_lock_is_taken_and_left_with_cookies_as_on_windows() {
    for (bits, (ctx, mut m)) in [("x64", x64()), ("x86", x86())] {
        let thread = m.current_thread();
        for version in ["2025", "2022"] {
            let w = |case: &str| windows(version, bits, case);
            let (status, state, c1) = lock(&ctx, &mut m, 0, true, true);
            let tid_bits = u32::from((c1 >> 16) & 0xFFF == u64::from(thread & 0xFFF));
            assert_eq!(format!("status {status:#x} state {state} cookie-nonzero {} tid-bits {tid_bits} low16 {:#x}", u32::from(c1 != 0), c1 & 0xFFFF).replace("status 0x0", "status 0"), w("lock"));
            let (status, _, c2) = lock(&ctx, &mut m, 0, false, true);
            assert_eq!(format!("status {status:#x} differs {} low16 {:#x}", u32::from(c2 != c1), c2 & 0xFFFF).replace("status 0x0", "status 0"), w("lock-nested-no-state"));
            let (status, state, c3) = lock(&ctx, &mut m, 2, true, true);
            assert_eq!(format!("status {status:#x} state {state} low16 {:#x}", c3 & 0xFFFF).replace("status 0x0", "status 0"), w("lock-try-owned"));
            unlock(&ctx, &mut m, 0, c3);
            // (The probe's other thread then; Server 2022's run printed
            // only the locking lines.)
            if version == "2025" {
                assert_eq!(unlock(&ctx, &mut m, 0, c1 ^ 0x10000), w("unlock-bad-cookie"));
                assert_eq!(unlock(&ctx, &mut m, 0, 0), w("unlock-zero-cookie"));
                assert_eq!(unlock(&ctx, &mut m, 0, c1), w("unlock-out-of-order"));
                assert_eq!(unlock(&ctx, &mut m, 0, c2), w("unlock-inner"));
                assert_eq!(unlock(&ctx, &mut m, 0, c2), w("unlock-again"));
                assert_eq!(unlock(&ctx, &mut m, 4, c2), w("unlock-bad-flags"));
            } else {
                unlock(&ctx, &mut m, 0, c1);
                unlock(&ctx, &mut m, 0, c2);
            }
            let (status, state, _) = lock(&ctx, &mut m, 4, true, true);
            assert_eq!(format!("status {status:#x} state {state}"), w("lock-bad-flags"));
            let (status, _, _) = lock(&ctx, &mut m, 2, false, true);
            assert_eq!(format!("status {status:#x}"), w("lock-try-null-state"));
            let (status, state, _) = lock(&ctx, &mut m, 0, true, false);
            assert_eq!(format!("status {status:#x} state {state}"), w("lock-null-cookie"));
            let (status, state, c) = lock(&ctx, &mut m, 1, true, true);
            assert_eq!(format!("status {status:#x} state {state}").replace("status 0x0", "status 0"), w("lock-raise"));
            unlock(&ctx, &mut m, 1, c);
            if version == "2025" {
                let (_, _, a) = lock(&ctx, &mut m, 0, false, true);
                unlock(&ctx, &mut m, 0, a);
                let (_, _, b) = lock(&ctx, &mut m, 0, false, true);
                unlock(&ctx, &mut m, 0, b);
                assert_eq!(format!("low16-step {}", (b & 0xFFFF) as i64 - (a & 0xFFFF) as i64), w("successive"));
            }
        }
    }
}

#[test]
fn the_pebs_loader_lock_section_is_entered_and_left() {
    let (ctx, mut m) = x64();
    let teb = m.current_tib();
    let peb = 0x7_0000u32;
    m.write_ptr(teb + 0x60, u64::from(peb)).unwrap();
    // The section OTW's kernel gives the PEB (`peb64_loader_lock`):
    // nobody holds it (LockCount -1).
    m.write_ptr(peb + 0x110, u64::from(peb + 0x900)).unwrap();
    m.write_u32(peb + 0x900 + 8, u32::MAX).unwrap();
    let recursion = |m: &mut Sparse| m.read_u32(peb + 0x900 + 12).unwrap();
    let (status, state, outer) = lock(&ctx, &mut m, 0, true, true);
    assert_eq!((status, state, outer), (0, 1, 1));
    assert_eq!(recursion(&mut m), 1, "the PEB's section entered");
    assert_eq!(unlock(&ctx, &mut m, 0, outer), "status 0");
    assert_eq!(recursion(&mut m), 0, "and left");
    // An unlock more than the locks leaves the section alone.
    assert_eq!(unlock(&ctx, &mut m, 0, outer), "status 0");
    assert_eq!(recursion(&mut m), 0);
}

#[test]
fn cookies_carry_a_32_bit_thread_s_id() {
    assert_eq!(make_cookie(0x1ABC, 1, false), 0x0ABC_0001);
    assert_eq!(make_cookie(0x1ABC, 2, false), 0x0ABC_0003);
    assert_eq!(make_cookie(0x1ABC, 5, true), 3);
    assert_eq!(make_cookie(0x1ABC, 1, true), 1);
}
