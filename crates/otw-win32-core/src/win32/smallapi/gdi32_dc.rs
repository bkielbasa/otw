//! GDI32's SetMetaRgn, GetMetaRgn, GetBoundsRect, SetBoundsRect,
//! FixBrushOrgEx, ResetDCA and ExtEscape (#2261), as Windows answered
//! `gui2261.c` (testdata/gui2261-windows-x64.txt):
//!
//! - SetMetaRgn: the DC's clip region becomes (the meta region
//!   intersected with) its meta region and the DC has no clip region
//!   left; SIMPLEREGION (2) every time, also with no clip region, which
//!   changes nothing. No DC: 0, ERROR_INVALID_HANDLE. GetMetaRgn: 1 with
//!   the region copied, 0 while there is none, -1 for no DC (the last
//!   error ERROR_INVALID_HANDLE for a 64-bit program, left as it was for
//!   a 32-bit one) or no region to copy into.
//! - GetBoundsRect: DCB_RESET (1) and an empty rectangle while no bounds
//!   are set, DCB_SET (3) with them; with DCB_RESET they are cleared
//!   after. SetBoundsRect: the state before (DCB_ENABLE 4 or DCB_DISABLE
//!   8, with DCB_RESET or DCB_SET); DCB_RESET clears, DCB_ACCUMULATE adds
//!   the rectangle (an empty or turned one adds nothing), DCB_ENABLE
//!   turns accumulating on unless DCB_DISABLE is there too. No DC or (in
//!   GetBoundsRect) no rectangle: 0, the last error left.
//! - FixBrushOrgEx: FALSE, nothing changed.
//! - ResetDCA of a memory or screen DC: NULL (the last error left; no
//!   DC: ERROR_INVALID_HANDLE).
//! - ExtEscape on a memory or screen DC: 0 for every escape asked about
//!   or sent, the output's first byte cleared; no DC: 0 with
//!   ERROR_INVALID_HANDLE.
//!
//! What a DC draws is not added to its bounds yet, and a clip region
//! selected after SetMetaRgn clips alone (the issue lists both).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::win32::{
    gdi::{read_rect_at, write_rect_at, GdiObject},
    gfx::Rect,
    ApiContext, GuestMemory,
};

use super::{set_error, whole};

const ERROR_INVALID_HANDLE: u32 = 6;
const SIMPLEREGION: u32 = 2;
const DCB_RESET: u32 = 1;
const DCB_ACCUMULATE: u32 = 2;
const DCB_SET: u32 = DCB_RESET | DCB_ACCUMULATE;
const DCB_ENABLE: u32 = 4;
const DCB_DISABLE: u32 = 8;
/// The most output bytes cleared for an escape no driver takes.
const MOST_OUTPUT: u32 = 1 << 16;

pub fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "SetMetaRgn" => 1,
        "GetMetaRgn" | "ResetDCA" => 2,
        "GetBoundsRect" | "SetBoundsRect" => 3,
        "FixBrushOrgEx" => 4,
        "ExtEscape" => 6,
        _ => return None,
    })
}

pub fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u32]) -> Option<u32> {
    arg_count(name)?;
    let hdc = args[0];
    let known = ctx.shared.borrow().gdi.dcs.contains_key(&hdc);
    Some(match name {
        "SetMetaRgn" => {
            let mut shared = ctx.shared.borrow_mut();
            let Some(dc) = shared.gdi.dcs.get_mut(&hdc) else {
                shared.last_error = ERROR_INVALID_HANDLE;
                return Some(0);
            };
            let attrs = &mut dc.attrs;
            if let Some(clip) = attrs.own_clip() {
                let meta = match &attrs.more.meta {
                    Some(meta) => meta.intersect(&clip),
                    None => clip,
                };
                attrs.clip = Some(meta.clone());
                attrs.more.meta = Some(meta);
            }
            SIMPLEREGION
        }
        // (DC, region to copy into)
        "GetMetaRgn" => {
            let mut shared = ctx.shared.borrow_mut();
            let Some(dc) = shared.gdi.dcs.get(&hdc) else {
                if memory.ptr_size() == 8 {
                    shared.last_error = ERROR_INVALID_HANDLE;
                }
                return Some(u32::MAX);
            };
            let meta = dc.attrs.more.meta.clone();
            let Some(GdiObject::Region(target)) = shared.gdi.objects.get_mut(&args[1]) else { return Some(u32::MAX) };
            match meta {
                Some(meta) => {
                    *target = meta;
                    1
                }
                None => 0,
            }
        }
        // (DC, rectangle out, flags)
        "GetBoundsRect" => {
            let at = whole(ctx, args, 1);
            if !known || at == 0 {
                return Some(0);
            }
            let mut shared = ctx.shared.borrow_mut();
            let more = &mut shared.gdi.dcs.get_mut(&hdc)?.attrs.more;
            let bounds = more.bounds;
            if args[2] & DCB_RESET != 0 {
                more.bounds = None;
            }
            drop(shared);
            let _ = write_rect_at(memory, at, bounds.unwrap_or_default());
            if bounds.is_some() { DCB_SET } else { DCB_RESET }
        }
        // (DC, rectangle, flags)
        "SetBoundsRect" => {
            if !known {
                return Some(0);
            }
            let (at, flags) = (whole(ctx, args, 1), args[2]);
            let added = if flags & DCB_ACCUMULATE != 0 { read_rect_at(memory, at).filter(|r| !r.is_empty()) } else { None };
            let mut shared = ctx.shared.borrow_mut();
            let more = &mut shared.gdi.dcs.get_mut(&hdc)?.attrs.more;
            let before = if more.bounds_on { DCB_ENABLE } else { DCB_DISABLE } | if more.bounds.is_some() { DCB_SET } else { DCB_RESET };
            if flags & DCB_RESET != 0 {
                more.bounds = None;
            }
            if let Some(rect) = added {
                more.bounds = Some(more.bounds.map_or(rect, |bounds: Rect| bounds.union(&rect)));
            }
            if flags & DCB_DISABLE != 0 {
                more.bounds_on = false;
            } else if flags & DCB_ENABLE != 0 {
                more.bounds_on = true;
            }
            before
        }
        "FixBrushOrgEx" => 0,
        // (DC, DEVMODE): a printer's DC takes new settings and stays.
        "ResetDCA" => {
            if !known {
                set_error(ctx, ERROR_INVALID_HANDLE);
                return Some(0);
            }
            if ctx.shared.borrow().gdi.printers.contains_key(&hdc) { hdc } else { 0 }
        }
        // (DC, escape, input size, input, output size, output)
        "ExtEscape" => {
            if !known {
                set_error(ctx, ERROR_INVALID_HANDLE);
                return Some(0);
            }
            let (size, at) = (args[4].min(MOST_OUTPUT), whole(ctx, args, 5));
            if size != 0 && at != 0 {
                let _ = memory.fill_bytes_at(at, 0, size as usize);
            }
            0
        }
        _ => return None,
    })
}

#[cfg(test)]
#[path = "gdi32_dc_tests.rs"]
mod tests;
