//! `packages` against what Windows answered `vsc2197.c pkg`
//! (`testdata/vsc2197-windows.txt`; Server 2025 and 2022, x86 and x64).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::win32::nt6::testing::{call, last_error, wide, x64, x86, Sparse};
use crate::win32::GuestMemory;

const WINDOWS: &str = include_str!("testdata/vsc2197-windows.txt");

/// Windows' line `version bits section case: ...`, after the colon.
fn windows(version: &str, bits: &str, case: &str) -> String {
    let prefix = format!("{version} {bits} pkg {case}: ");
    WINDOWS.lines().find_map(|line| line.strip_prefix(prefix.as_str())).unwrap_or_else(|| panic!("no {prefix}")).to_string()
}

const FULL: &str = "Otw.Probe_1.0.0.0_x64__8wekyb3d8bbwe";
const FAMILY: &str = "Otw.Probe_8wekyb3d8bbwe";
const NAME: u64 = 0x1000;
const LEN: u64 = 0x2000;
const COUNT: u64 = 0x2010;
const BUF: u64 = 0x3000;
const NAMES: u64 = 0x4000;

fn put_name(m: &mut Sparse, text: &str) {
    m.write_bytes(NAME as u32, &wide(text)).unwrap();
}

/// GetPackagePathByFullName's answer as the probe prints it.
fn path(m: &mut Sparse, ctx: &crate::win32::ApiContext, name: Option<&str>, len: Option<u32>, buffer: bool) -> String {
    let name_at = name.map_or(0, |n| {
        put_name(m, n);
        NAME
    });
    if let Some(len) = len {
        m.write_u32(LEN as u32, len).unwrap();
    }
    ctx.shared.borrow_mut().last_error = 0;
    let r = call(ctx, m, "GetPackagePathByFullName", &[name_at, if len.is_some() { LEN } else { 0 }, if buffer { BUF } else { 0 }]);
    match len {
        Some(_) => format!("ret {r} len {} err {}", m.read_u32(LEN as u32).unwrap(), last_error(ctx)),
        None => format!("ret {r} err {}", last_error(ctx)),
    }
}

/// GetPackagesByPackageFamily's answer as the probe prints it.
fn family(m: &mut Sparse, ctx: &crate::win32::ApiContext, name: Option<&str>, count: Option<u32>, blen: Option<u32>, buffers: bool) -> String {
    let name_at = name.map_or(0, |n| {
        put_name(m, n);
        NAME
    });
    if let Some(count) = count {
        m.write_u32(COUNT as u32, count).unwrap();
    }
    if let Some(blen) = blen {
        m.write_u32(LEN as u32, blen).unwrap();
    }
    ctx.shared.borrow_mut().last_error = 0;
    let (names, buffer) = if buffers { (NAMES, BUF) } else { (0, 0) };
    let r = call(ctx, m, "GetPackagesByPackageFamily", &[name_at, if count.is_some() { COUNT } else { 0 }, names, if blen.is_some() { LEN } else { 0 }, buffer]);
    let mut text = format!("ret {r}");
    if count.is_some() {
        text += &format!(" count {}", m.read_u32(COUNT as u32).unwrap());
    }
    if count.is_some() && blen.is_some() {
        text += &format!(" blen {}", m.read_u32(LEN as u32).unwrap());
    }
    text + &format!(" err {}", last_error(ctx))
}

#[test]
fn a_package_s_path_is_not_found_and_bad_names_are_refused_as_on_windows() {
    for (bits, (ctx, mut m)) in [("x64", x64()), ("x86", x86())] {
        for version in ["2025", "2022"] {
            let w = |case: &str| windows(version, bits, case);
            assert_eq!(path(&mut m, &ctx, Some(FULL), Some(512), true), w("path-absent"));
            assert_eq!(path(&mut m, &ctx, Some("not a package name"), Some(512), true), w("path-malformed"));
            assert_eq!(path(&mut m, &ctx, None, Some(512), true), w("path-null"));
            assert_eq!(path(&mut m, &ctx, Some(FULL), None, true), w("path-null-len"));
            assert_eq!(path(&mut m, &ctx, Some(FULL), Some(0), false), w("path-len0"));
        }
        // Server 2025 answers an empty name ERROR_MORE_DATA, the last
        // error untouched (Server 2022 leaves 298 there).
        assert_eq!(path(&mut m, &ctx, Some(""), Some(512), true), windows("2025", bits, "path-empty"));
    }
}

#[test]
fn a_family_has_no_packages_and_bad_arguments_are_refused_as_on_windows() {
    for (bits, (ctx, mut m)) in [("x64", x64()), ("x86", x86())] {
        for version in ["2025", "2022"] {
            let w = |case: &str| windows(version, bits, case);
            assert_eq!(family(&mut m, &ctx, Some(FAMILY), Some(99), Some(99), false), w("family-absent-size"));
            assert_eq!(family(&mut m, &ctx, Some(FAMILY), Some(16), Some(4096), true), w("family-absent"));
            assert_eq!(family(&mut m, &ctx, Some("not a family"), Some(16), Some(4096), true), w("family-malformed"));
            assert_eq!(family(&mut m, &ctx, None, Some(16), Some(4096), true), w("family-null"));
            assert_eq!(family(&mut m, &ctx, Some(FAMILY), None, Some(4096), true), w("family-null-count"));
            assert_eq!(family(&mut m, &ctx, Some(FAMILY), Some(16), None, true), w("family-null-blen"));
            assert_eq!(family(&mut m, &ctx, Some(""), Some(16), Some(4096), true), w("family-empty"));
        }
    }
}

#[test]
fn names_are_package_names_by_their_parts() {
    assert!(is_full_name(FULL));
    assert!(is_full_name("Microsoft.DesktopAppInstaller_1.27.460.0_x64__8wekyb3d8bbwe"));
    assert!(!is_full_name("Otw.Probe_1.0.0_x64__8wekyb3d8bbwe"), "three version parts");
    assert!(!is_full_name("Otw.Probe_1.0.0.0_sparc__8wekyb3d8bbwe"));
    assert!(!is_full_name(FAMILY));
    assert!(is_family_name(FAMILY));
    assert!(!is_family_name("Otw.Probe_8wekyb3d8bbwi"), "i is no Crockford base-32 digit");
    assert!(!is_family_name("not a family"));
}
