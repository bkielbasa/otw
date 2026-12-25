//! REBARBANDINFO into a band and back (RB_INSERTBAND, RB_SETBANDINFO, RB_GETBANDINFO).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

/// Wine's round_child_height: cyChild at least cyMinChild, cyMinChild
/// and whole steps of cyIntegral, at most cyMaxChild.
pub(super) fn round_child_height(band: &Band, height: i32) -> i32 {
    if band.cy_integral == 0 {
        return height.max(band.min_cy).min(band.cy_max);
    }
    let over = (height - band.min_cy).max(0);
    (band.min_cy + over / band.cy_integral * band.cy_integral).min(band.cy_max)
}

/// Read a REBARBANDINFO's fields its mask names into `band`. The
/// structure, its lpText and lParam whole: a 64-bit program's may be
/// above 4 GiB (#2082; lpText at 24, hwndChild at 40, hbmBack at 64,
/// lParam at 96 on x64).
pub(super) fn apply(memory: &mut dyn GuestMemory, band: &mut Band, info: u64, wide: bool) {
    let v = View::new_at(memory, &REBARBANDINFO, info);
    let size = v.get32(memory, 0);
    let mask = v.get32(memory, 1);
    band.mask |= mask;
    if mask & RBBIM_TEXT != 0 {
        let at = v.get(memory, 5);
        band.text = if at < 0x10000 || at == u64::MAX {
            Vec::new()
        } else if wide {
            crate::win32::unicode::read_wstr_at(memory, at)
        } else {
            crate::win32::unicode::ansi_to_wide(&crate::win32::read_cstr_at(memory, at))
        };
    }
    if mask & RBBIM_STYLE != 0 {
        band.style = (band.style & RBBS_FIXEDHEADER) | (v.get32(memory, 2) & !RBBS_FIXEDHEADER);
    }
    if mask & RBBIM_IMAGE != 0 {
        band.image = v.get32(memory, 7) as i32;
    }
    if mask & RBBIM_COLORS != 0 {
        band.fore = v.get32(memory, 3);
        band.back = v.get32(memory, 4);
    }
    if mask & RBBIM_BACKGROUND != 0 {
        band.bitmap = v.get32(memory, 12);
    }
    if mask & RBBIM_HEADERSIZE != 0 {
        band.header = v.get32(memory, 19) as i32;
        band.style |= RBBS_FIXEDHEADER;
    }
    if mask & RBBIM_CHILD != 0 {
        band.child = v.get32(memory, 8);
    }
    if mask & RBBIM_CHILDSIZE != 0 {
        band.min_cx = v.get32(memory, 9) as i32;
        band.min_cy = v.get32(memory, 10) as i32;
        // cyChild, cyMaxChild and cyIntegral (IE 4's fields) for an
        // RBBS_VARIABLEHEIGHT band (Wine's REBAR_CommonSetupBand).
        if size >= REBARBANDINFO.size(memory.ptr_size() == 8) && band.style & RBBS_VARIABLEHEIGHT != 0 {
            band.cy_max = v.get32(memory, 15) as i32;
            band.cy_integral = v.get32(memory, 16) as i32;
            band.cy_child = round_child_height(band, v.get32(memory, 14) as i32);
        } else {
            band.cy_child = band.min_cy;
            band.cy_max = i32::MAX;
            band.cy_integral = 0;
        }
    }
    if mask & RBBIM_SIZE != 0 {
        band.cx = v.get32(memory, 11) as i32;
    }
    if mask & RBBIM_ID != 0 {
        band.id = v.get32(memory, 13);
    }
    if mask & RBBIM_IDEALSIZE != 0 {
        band.ideal = v.get32(memory, 17) as i32;
    }
    if mask & RBBIM_LPARAM != 0 {
        band.lparam = v.get(memory, 18);
    }
}

/// Fill a REBARBANDINFO from `band`, as its mask asks (the structure,
/// its lpText and lParam whole, #2082).
pub(super) fn fill(memory: &mut dyn GuestMemory, band: &Band, info: u64, wide: bool) {
    let v = View::new_at(memory, &REBARBANDINFO, info);
    let size = v.get32(memory, 0);
    let mask = v.get32(memory, 1);
    // The label into lpText's cch characters: UTF-16 for W, the code
    // page's for A.
    let (at, capacity) = (v.get(memory, 5), v.get32(memory, 6) as usize);
    if mask & RBBIM_TEXT != 0 && at != 0 && capacity > 0 {
        if wide {
            let count = band.text.len().min(capacity - 1);
            crate::win32::unicode::write_wide_at(memory, at, &band.text[..count], true);
        } else {
            let mut bytes = crate::win32::unicode::wide_to_ansi(&band.text);
            bytes.truncate(capacity - 1);
            bytes.push(0);
            let _ = memory.write_bytes_at(at, &bytes);
        }
    }
    // clrBack's CLR_DEFAULT reads back as the face (Wine's
    // REBAR_GetBandInfoT).
    let back = if band.back == CLR_DEFAULT { rgb_to_colorref(sys_color(COLOR_BTNFACE)) } else { band.back };
    let v6 = size >= REBARBANDINFO.size(memory.ptr_size() == 8);
    for (bit, index, value) in [
        (RBBIM_STYLE, 2, band.style),
        (RBBIM_COLORS, 3, band.fore),
        (RBBIM_COLORS, 4, back),
        (RBBIM_BACKGROUND, 12, band.bitmap),
        (RBBIM_IMAGE, 7, band.image as u32),
        (RBBIM_CHILD, 8, band.child),
        (RBBIM_CHILDSIZE, 9, band.min_cx as u32),
        (RBBIM_CHILDSIZE, 10, band.min_cy as u32),
        (RBBIM_SIZE, 11, band.cx as u32),
        (RBBIM_ID, 13, band.id),
        (RBBIM_IDEALSIZE, 17, band.ideal as u32),
        (RBBIM_HEADERSIZE, 19, band.header as u32),
    ] {
        if mask & bit != 0 {
            v.set(memory, index, value);
        }
    }
    if mask & RBBIM_LPARAM != 0 {
        v.set_wide(memory, 18, band.lparam);
    }
    if mask & RBBIM_CHILDSIZE != 0 && v6 {
        v.set(memory, 14, band.cy_child as u32);
        v.set(memory, 15, band.cy_max as u32);
        v.set(memory, 16, band.cy_integral as u32);
    }
}

/// The bar's height in a bar `width` wide: its rows' and the space
/// between them.
#[cfg(test)]
pub(super) fn height(rebar: &Rebar, width: i32) -> i32 {
    relayout(&mut rebar.clone(), width)
}
