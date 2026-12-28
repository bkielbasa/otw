//! GDI32's colour spaces, ICM profiles, gamma ramp and D3DKMT adapter
//! handles (#2261), as Windows answered `gui2261.c`
//! (testdata/gui2261-windows-x64.txt):
//!
//! - GetColorSpace: every DC starts with the one default colour space
//!   (an object of type 14): sRGB, LCS_GM_IMAGES, gamma 2.2, the sRGB
//!   profile's file. No DC: NULL, ERROR_INVALID_PARAMETER.
//! - GetLogColorSpace: the LOGCOLORSPACE (A 328 bytes, W 588) into a
//!   buffer at least that long; a shorter one: FALSE,
//!   ERROR_INSUFFICIENT_BUFFER; no colour space: FALSE,
//!   ERROR_INVALID_PARAMETER.
//! - CreateColorSpace: its signature 'PSOC', version 0x400 and size must
//!   be the structure's (else NULL, ERROR_INVALID_COLORSPACE); an sRGB or
//!   Windows colour space gets the sRGB profile's file whatever it named;
//!   another one's file must be there (else NULL,
//!   ERROR_PROFILE_NOT_FOUND). NULL: NULL, ERROR_INVALID_PARAMETER.
//! - SetColorSpace: the DC's colour space before; what is no colour
//!   space: NULL, ERROR_INVALID_COLORSPACE; no DC: NULL,
//!   ERROR_INVALID_HANDLE. DeleteColorSpace: FALSE while a DC has it (and
//!   for NULL; ERROR_INVALID_PARAMETER for a 64-bit program, the last
//!   error left for a 32-bit one), TRUE else; the default one stays.
//! - SetICMMode (measured by `conf2229.c`, testdata/
//!   conf2229-windows-x64.txt): ICM_QUERY answers ICM_OFF (1) or ICM_ON
//!   (2), setting either answers 1, an unknown mode 0.
//! - EnumICMProfiles: -1 with no profile named (the display has none of
//!   its own; ERROR_FILE_NOT_FOUND), and for no procedure or DC
//!   (ERROR_INVALID_PARAMETER). SetICMProfile: TRUE for a file that is
//!   there; ERROR_PROFILE_NOT_FOUND, ERROR_INVALID_PARAMETER (no name),
//!   ERROR_INVALID_HANDLE (no DC).
//! - GetDeviceGammaRamp: 3 x 256 words, each colour's from 0 to 0xFFFF
//!   in steps of 0x101, for a screen and a memory DC alike;
//!   SetDeviceGammaRamp: TRUE, and that ramp is what is read back. No
//!   ramp: FALSE, ERROR_INVALID_PARAMETER; no DC: FALSE.
//! - D3DKMTOpenAdapterFromGdiDisplayName: STATUS_SUCCESS with a new
//!   handle each time, the adapter's LUID and source 0 for a display's
//!   name; STATUS_UNSUCCESSFUL for no structure, an empty name or a
//!   display there is not. D3DKMTCloseAdapter: STATUS_SUCCESS once for
//!   each handle, else STATUS_INVALID_PARAMETER.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::win32::{
    gdi::more::{ColorSpace, LCS_SRGB, LCS_WINDOWS},
    unicode, ApiContext, GuestMemory,
};

use super::{api, read_text_at, set_error, whole_all};

const ERROR_FILE_NOT_FOUND: u32 = 2;
const ERROR_INVALID_HANDLE: u32 = 6;
const ERROR_INVALID_PARAMETER: u32 = 87;
const ERROR_INSUFFICIENT_BUFFER: u32 = 122;
const ERROR_PROFILE_NOT_FOUND: u32 = 2016;
const ERROR_INVALID_COLORSPACE: u32 = 2017;
const STATUS_UNSUCCESSFUL: u32 = 0xC000_0001;
const STATUS_INVALID_PARAMETER: u32 = 0xC000_000D;
/// 'PSOC'.
const LCS_SIGNATURE: u32 = 0x5053_4F43;
const LCS_VERSION: u32 = 0x400;
/// LOGCOLORSPACE up to its file name: 5 DWORDs, a CIEXYZTRIPLE, 3 gammas.
const HEADER: usize = 68;
const MAX_PATH: usize = 260;
/// The adapter's LUID: the one display adapter OTW has.
const ADAPTER_LUID: u32 = 0x0001_0000;
const FIRST_ADAPTER: u32 = 0x4000_0000;

pub fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "GetColorSpace" | "CreateColorSpaceA" | "CreateColorSpaceW" | "DeleteColorSpace" | "D3DKMTOpenAdapterFromGdiDisplayName" | "D3DKMTCloseAdapter" => 1,
        "SetColorSpace" | "SetICMProfileA" | "SetICMProfileW" | "GetDeviceGammaRamp" | "SetDeviceGammaRamp" | "SetICMMode" => 2,
        "GetLogColorSpaceA" | "GetLogColorSpaceW" | "EnumICMProfilesA" | "EnumICMProfilesW" => 3,
        _ => return None,
    })
}

/// A LOGCOLORSPACE's size.
pub fn log_size(wide: bool) -> usize {
    HEADER + MAX_PATH * if wide { 2 } else { 1 }
}

/// `space` as a LOGCOLORSPACE.
pub fn log_bytes(space: &ColorSpace, wide: bool) -> Vec<u8> {
    let size = log_size(wide);
    let mut out = Vec::with_capacity(size);
    for value in [LCS_SIGNATURE, LCS_VERSION, size as u32, space.kind, space.intent] {
        out.extend_from_slice(&value.to_le_bytes());
    }
    out.extend_from_slice(&space.endpoints[..36.min(space.endpoints.len())]);
    out.resize(20 + 36, 0);
    for gamma in space.gamma {
        out.extend_from_slice(&gamma.to_le_bytes());
    }
    let file: Vec<u16> = space.file.iter().copied().take(MAX_PATH - 1).collect();
    if wide {
        out.extend(file.iter().flat_map(|u| u.to_le_bytes()));
    } else {
        out.extend(unicode::wide_to_cp(unicode::ACP, &file));
    }
    out.resize(size, 0);
    out
}

/// The colour space of a LOGCOLORSPACE's `bytes`, its file not looked
/// for yet; None when its header is not one.
pub fn parse(bytes: &[u8], wide: bool) -> Option<ColorSpace> {
    if bytes.len() < log_size(wide) {
        return None;
    }
    let word = |at: usize| u32::from_le_bytes([bytes[at], bytes[at + 1], bytes[at + 2], bytes[at + 3]]);
    if word(0) != LCS_SIGNATURE || word(4) != LCS_VERSION || word(8) as usize != log_size(wide) {
        return None;
    }
    let name = &bytes[HEADER..];
    let file: Vec<u16> = if wide {
        name.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).take_while(|&u| u != 0).collect()
    } else {
        name.iter().take_while(|&&b| b != 0).map(|&b| unicode::cp_unit(unicode::ACP, b)).collect()
    };
    Some(ColorSpace { kind: word(12), intent: word(16), endpoints: bytes[20..56].to_vec(), gamma: [word(56), word(60), word(64)], file })
}

/// The straight gamma ramp: each colour's 256 steps of 0x101.
pub fn straight_ramp() -> Vec<u16> {
    (0..3).flat_map(|_| (0..256u32).map(|i| (i * 0x101) as u16)).collect()
}

/// The sRGB profile's file, where Windows keeps it.
pub(super) fn srgb_file(ctx: &ApiContext, memory: &mut dyn GuestMemory) -> Vec<u16> {
    let scratch = crate::win32::user::scratch(ctx, 600);
    let length = if scratch == 0 { 0 } else { api(ctx, memory, "KERNEL32.dll", "GetSystemDirectoryW", &[scratch, MAX_PATH as u32]) };
    let mut path = if length == 0 { r"C:\Windows\system32".encode_utf16().collect() } else { unicode::read_wstr(memory, scratch) };
    crate::win32::user::free_scratch(ctx, scratch);
    path.extend(r"\spool\drivers\color\sRGB Color Space Profile.icm".encode_utf16());
    path
}

/// Whether the file named `name` is there.
fn file_there(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &[u16]) -> bool {
    let scratch = crate::win32::user::scratch(ctx, (name.len() as u32 + 1) * 2);
    if scratch == 0 {
        return false;
    }
    unicode::write_wide_at(memory, u64::from(scratch), name, true);
    let attributes = api(ctx, memory, "KERNEL32.dll", "GetFileAttributesW", &[scratch]);
    crate::win32::user::free_scratch(ctx, scratch);
    attributes != u32::MAX && attributes & 0x10 == 0
}

/// The default colour space's handle, made when first asked for.
fn default_space(ctx: &ApiContext, memory: &mut dyn GuestMemory) -> u32 {
    let made = ctx.shared.borrow().gdi.more.default_space;
    if made != 0 {
        return made;
    }
    let file = srgb_file(ctx, memory);
    let mut shared = ctx.shared.borrow_mut();
    let handle = shared.gdi.insert_color_space(ColorSpace::standard(file));
    shared.gdi.more.default_space = handle;
    handle
}

fn dc_there(ctx: &ApiContext, hdc: u32) -> bool {
    ctx.shared.borrow().gdi.dcs.contains_key(&hdc)
}

pub fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u32]) -> Option<u32> {
    arg_count(name)?;
    let wide = name.ends_with('W');
    let a = whole_all(ctx, args);
    Some(match name {
        "GetColorSpace" => {
            let selected = ctx.shared.borrow().gdi.dcs.get(&args[0]).map(|dc| dc.attrs.more.color_space);
            match selected {
                None => {
                    set_error(ctx, ERROR_INVALID_PARAMETER);
                    0
                }
                Some(0) => default_space(ctx, memory),
                Some(handle) => handle,
            }
        }
        // (colour space, LOGCOLORSPACE out, its size)
        "GetLogColorSpaceA" | "GetLogColorSpaceW" => {
            let Some(space) = ctx.shared.borrow().gdi.more.color_spaces.get(&args[0]).cloned() else {
                set_error(ctx, ERROR_INVALID_PARAMETER);
                return Some(0);
            };
            if (args[2] as usize) < log_size(wide) {
                set_error(ctx, ERROR_INSUFFICIENT_BUFFER);
                return Some(0);
            }
            u32::from(memory.write_bytes_at(a[1], &log_bytes(&space, wide)).is_some())
        }
        "CreateColorSpaceA" | "CreateColorSpaceW" => {
            if a[0] == 0 {
                set_error(ctx, ERROR_INVALID_PARAMETER);
                return Some(0);
            }
            let Some(mut space) = memory.read_bytes_at(a[0], log_size(wide)).and_then(|bytes| parse(&bytes, wide)) else {
                set_error(ctx, ERROR_INVALID_COLORSPACE);
                return Some(0);
            };
            if matches!(space.kind, LCS_SRGB | LCS_WINDOWS) {
                space.file = srgb_file(ctx, memory);
            } else if !space.file.is_empty() && !file_there(ctx, memory, &space.file) {
                set_error(ctx, ERROR_PROFILE_NOT_FOUND);
                return Some(0);
            }
            ctx.shared.borrow_mut().gdi.insert_color_space(space)
        }
        // (DC, colour space)
        "SetColorSpace" => {
            if !dc_there(ctx, args[0]) {
                set_error(ctx, ERROR_INVALID_HANDLE);
                return Some(0);
            }
            if !ctx.shared.borrow().gdi.more.color_spaces.contains_key(&args[1]) {
                set_error(ctx, ERROR_INVALID_COLORSPACE);
                return Some(0);
            }
            let standard = default_space(ctx, memory);
            let mut shared = ctx.shared.borrow_mut();
            let more = &mut shared.gdi.dcs.get_mut(&args[0])?.attrs.more;
            let before = core::mem::replace(&mut more.color_space, if args[1] == standard { 0 } else { args[1] });
            if before == 0 { standard } else { before }
        }
        "DeleteColorSpace" => {
            let mut shared = ctx.shared.borrow_mut();
            let selected = args[0] != 0 && shared.gdi.dcs.values().any(|dc| dc.attrs.more.color_space == args[0]);
            if selected || !shared.gdi.more.color_spaces.contains_key(&args[0]) {
                if memory.ptr_size() == 8 {
                    shared.last_error = ERROR_INVALID_PARAMETER;
                }
                return Some(0);
            }
            if args[0] != shared.gdi.more.default_space {
                shared.gdi.more.color_spaces.remove(&args[0]);
            }
            1
        }
        // (DC, mode): ICM_OFF 1 and ICM_ON 2 set it, ICM_QUERY 3 says
        // which it is, ICM_DONE_OUTSIDEDC 4 leaves it.
        "SetICMMode" => {
            let mut shared = ctx.shared.borrow_mut();
            let Some(dc) = shared.gdi.dcs.get_mut(&args[0]) else { return Some(0) };
            let more = &mut dc.attrs.more;
            match args[1] {
                1 | 2 => {
                    more.icm_on = args[1] == 2;
                    1
                }
                3 => if more.icm_on { 2 } else { 1 },
                4 => 1,
                _ => 0,
            }
        }
        // (DC, procedure, its data)
        "EnumICMProfilesA" | "EnumICMProfilesW" => {
            if !dc_there(ctx, args[0]) || a[1] == 0 {
                set_error(ctx, ERROR_INVALID_PARAMETER);
            } else {
                set_error(ctx, ERROR_FILE_NOT_FOUND);
            }
            u32::MAX
        }
        // (DC, file name)
        "SetICMProfileA" | "SetICMProfileW" => {
            if !dc_there(ctx, args[0]) {
                set_error(ctx, ERROR_INVALID_HANDLE);
                return Some(0);
            }
            if a[1] == 0 {
                set_error(ctx, ERROR_INVALID_PARAMETER);
                return Some(0);
            }
            let file = read_text_at(memory, a[1], wide);
            if !file_there(ctx, memory, &file) {
                set_error(ctx, ERROR_PROFILE_NOT_FOUND);
                return Some(0);
            }
            1
        }
        // (DC, ramp: 3 x 256 words)
        "GetDeviceGammaRamp" | "SetDeviceGammaRamp" => {
            if !dc_there(ctx, args[0]) {
                return Some(0);
            }
            if a[1] == 0 {
                set_error(ctx, ERROR_INVALID_PARAMETER);
                return Some(0);
            }
            if name == "GetDeviceGammaRamp" {
                let ramp = ctx.shared.borrow().gdi.more.gamma.clone().unwrap_or_else(straight_ramp);
                let bytes: Vec<u8> = ramp.iter().flat_map(|v| v.to_le_bytes()).collect();
                return Some(u32::from(memory.write_bytes_at(a[1], &bytes).is_some()));
            }
            let Some(bytes) = memory.read_bytes_at(a[1], 3 * 256 * 2) else { return Some(0) };
            let ramp: Vec<u16> = bytes.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
            ctx.shared.borrow_mut().gdi.more.gamma = Some(ramp);
            1
        }
        // (D3DKMT_OPENADAPTERFROMGDIDISPLAYNAME: the display's name in 32
        // WCHARs, then out: the handle, the LUID, the source)
        "D3DKMTOpenAdapterFromGdiDisplayName" => {
            let Some(bytes) = (a[0] != 0).then(|| memory.read_bytes_at(a[0], 64)).flatten() else { return Some(STATUS_UNSUCCESSFUL) };
            let display: String = char::decode_utf16(bytes.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).take_while(|&u| u != 0)).map(|c| c.unwrap_or('?')).collect();
            if !display_named(&display) {
                return Some(STATUS_UNSUCCESSFUL);
            }
            let handle = {
                let mut shared = ctx.shared.borrow_mut();
                let more = &mut shared.gdi.more;
                more.adapters_made += 1;
                let handle = FIRST_ADAPTER + more.adapters_made * 0x40;
                more.adapters.push(handle);
                handle
            };
            let mut out = Vec::with_capacity(16);
            for value in [handle, ADAPTER_LUID, 0, 0] {
                out.extend_from_slice(&value.to_le_bytes());
            }
            let _ = memory.write_bytes_at(a[0] + 64, &out);
            0
        }
        // (D3DKMT_CLOSEADAPTER: the handle)
        "D3DKMTCloseAdapter" => {
            let handle = if a[0] == 0 { None } else { memory.read_bytes_at(a[0], 4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]])) };
            let mut shared = ctx.shared.borrow_mut();
            let adapters = &mut shared.gdi.more.adapters;
            match handle.and_then(|handle| adapters.iter().position(|&open| open == handle)) {
                Some(index) => {
                    adapters.swap_remove(index);
                    0
                }
                None => STATUS_INVALID_PARAMETER,
            }
        }
        _ => return None,
    })
}

/// Whether `name` names a display: `\\.\DISPLAY1` (OTW has the one), or
/// "DISPLAY", in any case.
pub fn display_named(name: &str) -> bool {
    name.eq_ignore_ascii_case(r"\\.\DISPLAY1") || name.eq_ignore_ascii_case("DISPLAY")
}

#[cfg(test)]
#[path = "gdi32_icm_tests.rs"]
mod tests;
