//! MSCMS's questions about the display's profile, as a 32-bit and a
//! 64-bit program ask them, against Windows' answers to `mscms2310.c`
//! (testdata/mscms2310-windows.txt).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::super::testing::{api, both, c_hex, get, put, Sparse};
use crate::win32::{ApiContext, GuestMemory};

const WINDOWS: &str = include_str!("testdata/mscms2310-windows.txt");
const DLL: &str = "MSCMS.dll";
const DEVICE: u32 = 0x2000;
const OUT: u32 = 0x2800;
const BUFFER: u32 = 0x3000;
const MONITOR: u32 = 0x6D6E_7472;
const SRGB: u32 = 0x7352_4742;

/// The call with the probe's last error, and what the last error is then.
fn asked(ctx: &ApiContext, m: &mut Sparse, name: &str, args: &[u32]) -> (u32, u32) {
    let x64 = m.1 == 8;
    ctx.set_thread_error(m, x64, 0xDEAD);
    let ok = api(ctx, m, DLL, name, args);
    (ok, ctx.shared.borrow().last_error)
}

fn word(m: &mut Sparse, va: u32) -> u32 {
    let b = m.read_bytes(va, 4).unwrap();
    u32::from_le_bytes([b[0], b[1], b[2], b[3]])
}

/// `line`, what OTW answered as the probe prints it, is one of Windows'.
fn is_windows(line: &str) {
    let case = line.split(": ").next().unwrap();
    let windows = WINDOWS.lines().find(|l| l.split(": ").next() == Some(case)).unwrap_or_else(|| panic!("{case}"));
    // (The folder's letters' case is the system folder's name on OTW.)
    assert_eq!(line.to_ascii_lowercase(), windows.to_ascii_lowercase());
}

/// The device names the probe asks about: (what it calls it, the pointer).
fn devices(m: &mut Sparse) -> [(&'static str, u32); 4] {
    put(m, DEVICE, r"\Registry\Machine\System\CurrentControlSet\Control\Class\{4d36e96e-e325-11ce-bfc1-08002be10318}\0000", true);
    put(m, DEVICE + 0x400, r"\\.\NODISPLAY7", true);
    put(m, DEVICE + 0x600, "", true);
    [("monitor-key", DEVICE), ("no-such", DEVICE + 0x400), ("empty", DEVICE + 0x600), ("null", 0)]
}

#[test]
fn no_device_uses_profiles_of_the_users_own() {
    for (ctx, mut m) in both() {
        let named = devices(&mut m);
        let mut cases: Vec<(&str, u32, u32, u32)> = named.iter().map(|&(what, device)| (what, device, MONITOR, OUT)).collect();
        cases.extend([
            ("printer", named[1].1, 0x7072_7472, OUT),
            ("scanner", named[1].1, 0x7363_6E72, OUT),
            ("class0", DEVICE, 0, OUT),
            ("no-out", DEVICE, MONITOR, 0),
        ]);
        for (what, device, class, out) in cases {
            let _ = m.write_bytes(OUT, &[0xCC; 4]);
            let (ok, error) = asked(&ctx, &mut m, "WcsGetUsePerUserProfiles", &[device, class, out]);
            let value = word(&mut m, OUT);
            is_windows(&format!("peruser {what}: {ok} error={error} value={}", if value == 0 { "0x0".into() } else { c_hex(value.into()) }));
        }
    }
}

#[test]
fn a_display_without_a_profile_has_no_default_one() {
    for (ctx, mut m) in both() {
        let [key, none, _, null] = devices(&mut m).map(|(_, device)| device);
        // (what, scope, device, type, subtype, out given)
        for (what, scope, device, kind, sub, out) in [
            ("system monitor-key icc-none", 0, key, 0, 4, true),
            ("system no-such icc-none", 0, none, 0, 4, true),
            ("system null icc-none", 0, null, 0, 4, true),
            ("system null icc-rgb", 0, null, 0, 5, true),
            ("system monitor-key no-out", 0, key, 0, 4, false),
            ("user monitor-key icc-none", 1, key, 0, 4, true),
        ] {
            let _ = m.write_bytes(BUFFER, &[0xCC; 8]);
            let to = if out { BUFFER } else { 0 };
            let (ok, error) = asked(&ctx, &mut m, "WcsGetDefaultColorProfileSize", &[scope, device, kind, sub, 0, to]);
            is_windows(&format!("size {what}: {ok} error={error} value={:#x}", word(&mut m, BUFFER)));
            let (ok, error) = asked(&ctx, &mut m, "WcsGetDefaultColorProfile", &[scope, device, kind, sub, 0, 600, to]);
            assert_eq!(word(&mut m, BUFFER), 0xCCCC_CCCC);
            is_windows(&format!("name {what}: {ok} error={error} untouched"));
        }
        for (what, kind, sub, device) in [("null icc-custom", 0, 6, null), ("monitor-key icc-perceptual", 0, 0, key), ("monitor-key type9", 9, 4, key)] {
            let (ok, error) = asked(&ctx, &mut m, "WcsGetDefaultColorProfileSize", &[0, device, kind, sub, 0, BUFFER]);
            is_windows(&format!("size system {what}: {ok} error={error} value={:#x}", word(&mut m, BUFFER)));
        }
    }
}

/// GetStandardColorSpaceProfile as the probe shows it.
fn standard(ctx: &ApiContext, m: &mut Sparse, wide: bool, machine: u32, space: u32, buffer: bool, size: Option<u32>) -> String {
    let _ = m.write_bytes(BUFFER, &[0xCC; 800]);
    let _ = m.write_bytes(OUT, &size.unwrap_or(u32::MAX).to_le_bytes());
    let name = if wide { "GetStandardColorSpaceProfileW" } else { "GetStandardColorSpaceProfileA" };
    let (ok, error) = asked(ctx, m, name, &[machine, space, if buffer { BUFFER } else { 0 }, if size.is_some() { OUT } else { 0 }]);
    let given = word(m, OUT);
    let start = format!("{ok} error={error} size={given}");
    if word(m, BUFFER) == 0xCCCC_CCCC {
        return format!("{start} untouched");
    }
    let path = get(m, BUFFER, wide);
    let tail = path.rsplit('\\').next().unwrap();
    let folder = if wide { format!(" path={}", u32::from(path.contains('\\'))) } else { String::new() };
    format!("{start} length={}{folder} \"{tail}\"", path.len())
}

/// A 32-bit program of Windows NT's, which is told its system folder is
/// System32, as the probe's was (OTW tells a 64-bit one SYSTEM:
/// `win32::system_directory`).
fn told_system32() -> (ApiContext, Sparse) {
    let [(ctx, m), _] = both();
    ctx.shared.borrow_mut().needs_nt = true;
    (ctx, m)
}

/// GIMP's way to the profile, as a 32-bit and a 64-bit program: the size
/// asked for first, then a buffer just as long.
#[test]
fn the_size_asked_for_first_is_enough_for_the_path() {
    for (ctx, mut m) in both() {
        for (name, before, end) in [
            ("GetStandardColorSpaceProfileW", &[0, SRGB][..], r"\spool\drivers\color\sRGB Color Space Profile.icm"),
            ("GetColorDirectoryW", &[0][..], r"\spool\drivers\color"),
        ] {
            let _ = m.write_bytes(OUT, &[0; 4]);
            assert_eq!(asked(&ctx, &mut m, name, &[before, &[0, OUT]].concat()), (0, 122));
            let needed = word(&mut m, OUT);
            assert_eq!(asked(&ctx, &mut m, name, &[before, &[BUFFER, OUT]].concat()), (1, 0xDEAD));
            let path = get(&mut m, BUFFER, true);
            assert!(path.ends_with(end), "{path}");
            assert_eq!((needed as usize, word(&mut m, OUT)), ((path.len() + 1) * 2, needed));
        }
    }
}

#[test]
fn the_standard_profile_is_the_srgb_ones_path_and_its_size_is_in_bytes() {
    let (ctx, mut m) = told_system32();
    for (what, space, buffer, size) in [
        ("0x73524742 ask", SRGB, false, Some(0)),
        ("0x73524742 get", SRGB, true, Some(780)),
        ("0x57696e20 ask", 0x5769_6E20, false, Some(0)),
        ("0x57696e20 get", 0x5769_6E20, true, Some(780)),
        ("0x0 ask", 0, false, Some(0)),
        ("0x0 get", 0, true, Some(780)),
        ("0x12345678 get", 0x1234_5678, true, Some(780)),
        ("srgb ask-with-size", SRGB, false, Some(780)),
        ("srgb exact", SRGB, true, Some(138)),
        ("srgb exact-minus-1", SRGB, true, Some(137)),
        ("srgb exact-minus-2", SRGB, true, Some(136)),
        ("srgb zero", SRGB, true, Some(0)),
        ("srgb no-size", SRGB, true, None),
    ] {
        let answer = standard(&ctx, &mut m, true, 0, space, buffer, size);
        is_windows(&format!("standardW {what}: {answer}"));
    }
    for (what, space, buffer, size) in [("0x73524742 ask", SRGB, false, 0), ("0x73524742 get", SRGB, true, 390), ("0x0 get", 0, true, 390)] {
        let answer = standard(&ctx, &mut m, false, 0, space, buffer, Some(size));
        is_windows(&format!("standardA {what}: {answer}"));
    }
    put(&mut m, DEVICE, r"\\nomachine", true);
    let answer = standard(&ctx, &mut m, true, DEVICE, SRGB, true, Some(780));
    is_windows(&format!("standardW srgb machine: {answer}"));
}

#[test]
fn the_colour_directory_is_the_spoolers() {
    let (ctx, mut m) = told_system32();
    for (what, buffer, size) in [("ask", false, Some(0u32)), ("get", true, Some(390)), ("short", true, Some(10)), ("no-size", true, None)] {
        for wide in [true, false] {
            if !wide && size.is_none() {
                continue;
            }
            let _ = m.write_bytes(BUFFER, &[0xCC; 800]);
            let _ = m.write_bytes(OUT, &size.unwrap_or(0).to_le_bytes());
            let name = if wide { "GetColorDirectoryW" } else { "GetColorDirectoryA" };
            let (ok, error) = asked(&ctx, &mut m, name, &[0, if buffer { BUFFER } else { 0 }, if size.is_some() { OUT } else { 0 }]);
            let text = if word(&mut m, BUFFER) == 0xCCCC_CCCC { "untouched".into() } else { format!("\"{}\"", get(&mut m, BUFFER, wide)) };
            is_windows(&format!("directory{} {what}: {ok} error={error} size={} {text}", if wide { 'W' } else { 'A' }, word(&mut m, OUT)));
        }
    }
}
