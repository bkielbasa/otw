//! MSCMS's profile handles, as a 32-bit and a 64-bit program use them,
//! against Windows' answers to `mscms2955.c`
//! (testdata/mscms2955-windows.txt).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::super::testing::{api, both, put, Sparse};
use crate::win32::{ApiContext, GuestMemory};

const WINDOWS: &str = include_str!("testdata/mscms2955-windows.txt");
const DLL: &str = "MSCMS.dll";
const PROFILE: u32 = 0x2000;
const NAME: u32 = 0x2100;
const DATA: u32 = 0x3000;
const BUFFER: u32 = 0x3800;
const SIZE: u32 = 0x2800;

/// The probe's own profile: a header and a tag table of no tags.
fn small_profile() -> [u8; 132] {
    let mut data = [0; 132];
    data[..4].copy_from_slice(&132u32.to_be_bytes());
    data[12..16].copy_from_slice(b"mntr");
    data[36..40].copy_from_slice(b"acsp");
    data
}

fn windows(case: &str) -> &'static str {
    WINDOWS.lines().find(|l| l.split(": ").next() == Some(case)).unwrap_or_else(|| panic!("{case}"))
}

/// OpenColorProfileW of a PROFILE of `kind` over `bytes` bytes at `data`,
/// shown as the probe shows it.
fn open(ctx: &ApiContext, m: &mut Sparse, case: &str, kind: u32, data: u32, bytes: u32, access: u32, mode: u32) -> u32 {
    let pointer = m.1 as u32;
    let _ = m.write_bytes(PROFILE, &[0; 24]);
    let _ = m.write_bytes(PROFILE, &kind.to_le_bytes());
    let _ = m.write_bytes(PROFILE + pointer, &data.to_le_bytes());
    let _ = m.write_bytes(PROFILE + 2 * pointer, &bytes.to_le_bytes());
    let x64 = m.1 == 8;
    ctx.set_thread_error(m, x64, 0xDEAD);
    let handle = api(ctx, m, DLL, "OpenColorProfileW", &[PROFILE, access, 1, mode]);
    let shown = format!("open {case}: {} error={}", u32::from(handle != 0), ctx.shared.borrow().last_error);
    assert_eq!(shown, windows(&format!("open {case}")));
    handle
}

/// GetColorProfileFromHandle with `room` in the size (None: no buffer).
fn got(ctx: &ApiContext, m: &mut Sparse, case: &str, handle: u32, room: Option<u32>, size_pointer: bool) {
    let _ = m.write_bytes(BUFFER, &[0xCC; 256]);
    let _ = m.write_bytes(SIZE, &room.unwrap_or(512).to_le_bytes());
    let x64 = m.1 == 8;
    ctx.set_thread_error(m, x64, 0xDEAD);
    let buffer = if room.is_some() { BUFFER } else { 0 };
    let ok = api(ctx, m, DLL, "GetColorProfileFromHandle", &[handle, buffer, if size_pointer { SIZE } else { 0 }]);
    let b = m.read_bytes(SIZE, 4).unwrap();
    let size = if size_pointer { u32::from_le_bytes([b[0], b[1], b[2], b[3]]) } else { 0 };
    let held = m.read_bytes(BUFFER, 132).unwrap();
    let what = if held[0] == 0xCC { "untouched" } else if held == small_profile() { "same" } else { "other" };
    let shown = format!("get {case}: {ok} error={} size={size} {what}", ctx.shared.borrow().last_error);
    assert_eq!(shown, windows(&format!("get {case}")));
}

fn closed(ctx: &ApiContext, m: &mut Sparse, case: &str, handle: u32) {
    let x64 = m.1 == 8;
    ctx.set_thread_error(m, x64, 0xDEAD);
    let ok = api(ctx, m, DLL, "CloseColorProfile", &[handle]);
    let shown = format!("close {case}: {ok} error={}", ctx.shared.borrow().last_error);
    assert_eq!(shown, windows(&format!("close {case}")));
}

#[test]
fn a_profile_in_memory_is_opened_read_and_closed_once() {
    for (ctx, mut m) in both() {
        let mut longer = [0; 200];
        longer[..132].copy_from_slice(&small_profile());
        let _ = m.write_bytes(DATA, &longer);
        let h = open(&ctx, &mut m, "memory good", 2, DATA, 132, 1, 3);
        got(&ctx, &mut m, "memory size-only", h, None, true);
        got(&ctx, &mut m, "memory exact", h, Some(132), true);
        closed(&ctx, &mut m, "memory", h);
        let h = open(&ctx, &mut m, "memory longer", 2, DATA, 200, 1, 3);
        got(&ctx, &mut m, "memory longer", h, Some(200), true);
        open(&ctx, &mut m, "memory mode-0", 2, DATA, 132, 1, 0);
        open(&ctx, &mut m, "memory short", 2, DATA, 100, 1, 3);
        open(&ctx, &mut m, "memory empty", 2, DATA, 0, 1, 3);
        open(&ctx, &mut m, "memory null", 2, 0, 132, 1, 3);
        open(&ctx, &mut m, "type-0", 0, DATA, 132, 1, 3);
        open(&ctx, &mut m, "type-3", 3, DATA, 132, 1, 3);
        let _ = m.write_bytes(DATA, &[0; 132]);
        open(&ctx, &mut m, "memory zeros", 2, DATA, 132, 1, 3);
        let x64 = m.1 == 8;
        ctx.set_thread_error(&mut m, x64, 0xDEAD);
        assert_eq!(api(&ctx, &mut m, DLL, "OpenColorProfileW", &[0, 1, 1, 3]), 0);
        assert_eq!(ctx.shared.borrow().last_error, 87);
    }
}

#[test]
fn a_profile_in_a_file_is_opened_by_its_path_or_from_the_colour_folder() {
    for (ctx, mut m) in both() {
        let drive = crate::win32::crt::TestDir::drive("mscms2955");
        std::fs::write(drive.join("good.icm"), small_profile()).unwrap();
        std::fs::write(drive.join("zeros.icm"), [0; 132]).unwrap();
        std::fs::write(drive.join("empty.icm"), []).unwrap();
        let mut named = |ctx: &ApiContext, m: &mut Sparse, case: &str, name: &str, bytes: Option<u32>, access: u32, mode: u32| {
            put(m, NAME, name, true);
            open(ctx, m, case, 1, NAME, bytes.unwrap_or((name.len() as u32 + 1) * 2), access, mode)
        };
        let good = r"C:\good.icm";
        let h = named(&ctx, &mut m, "file good", good, None, 1, 3);
        got(&ctx, &mut m, "file size-only", h, None, true);
        got(&ctx, &mut m, "file short", h, Some(100), true);
        got(&ctx, &mut m, "file exact", h, Some(132), true);
        got(&ctx, &mut m, "file no-size", h, Some(512), false);
        closed(&ctx, &mut m, "file", h);
        closed(&ctx, &mut m, "file again", h);
        got(&ctx, &mut m, "closed", h, Some(512), true);
        closed(&ctx, &mut m, "null", 0);
        named(&ctx, &mut m, "file zeros", r"C:\zeros.icm", None, 1, 3);
        named(&ctx, &mut m, "file empty", r"C:\empty.icm", None, 1, 3);
        named(&ctx, &mut m, "file missing", r"C:\missing.icm", None, 1, 3);
        named(&ctx, &mut m, "file size-0", good, Some(0), 1, 3);
        named(&ctx, &mut m, "file size-2", good, Some(2), 1, 3);
        named(&ctx, &mut m, "file access-0", good, None, 0, 3);
        named(&ctx, &mut m, "file access-3", good, None, 3, 3);
        named(&ctx, &mut m, "file readwrite", good, None, 2, 3);
        named(&ctx, &mut m, "file mode-0", good, None, 1, 0);
        named(&ctx, &mut m, "file create-new", good, None, 1, 1);
        named(&ctx, &mut m, "file open-always", good, None, 1, 4);
        // A name alone is the colour folder's, where this one is not; with
        // a folder it is the current one's.
        std::fs::write(drive.join("here.icm"), small_profile()).unwrap();
        let mut colour = crate::win32::smallapi::gdi32_icm::srgb_file(&ctx, &mut m);
        colour.truncate(colour.iter().rposition(|&u| u == u16::from(b'\\')).unwrap());
        let colour = String::from_utf16(&colour).unwrap();
        let folder = drive.join(colour[3..].replace('\\', "/"));
        std::fs::create_dir_all(&folder).unwrap();
        named(&ctx, &mut m, "file current-folder-name", "here.icm", None, 1, 3);
        std::fs::write(folder.join("here.icm"), small_profile()).unwrap();
        named(&ctx, &mut m, "file installed-name", "here.icm", None, 1, 3);
    }
}
