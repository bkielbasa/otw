//! GDI32's GetBrushOrgEx and GetTextCharacterExtra (#2229): what
//! SetBrushOrgEx and SetTextCharacterExtra keep in the DC, as Windows
//! answered `conf2229.c` (testdata/conf2229-windows-x64.txt, x86 the
//! same): a new DC's origin (0,0) and extra 0, a negative extra as it
//! was set; no DC: GetBrushOrgEx FALSE with ERROR_INVALID_PARAMETER,
//! GetTextCharacterExtra 0x80000000 with the last error left.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::win32::{ApiContext, GuestMemory};

use super::set_error;

const ERROR_INVALID_PARAMETER: u32 = 87;

pub fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "GetTextCharacterExtra" => 1,
        "GetBrushOrgEx" => 2,
        _ => return None,
    })
}

pub fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u32]) -> Option<u32> {
    arg_count(name)?;
    let attrs = ctx.shared.borrow().gdi.dcs.get(&args[0]).map(|dc| (dc.attrs.brush_org, dc.attrs.char_extra));
    Some(match name {
        "GetTextCharacterExtra" => attrs.map_or(0x8000_0000, |(_, extra)| extra as u32),
        // (DC, &point)
        "GetBrushOrgEx" => {
            let Some(((x, y), _)) = attrs else {
                set_error(ctx, ERROR_INVALID_PARAMETER);
                return Some(0);
            };
            // (A NULL point was not measured: nothing is written to it.)
            let at = crate::win32::x64::whole_arg(ctx, args, 1);
            if at == 0 {
                return Some(1);
            }
            let bytes: Vec<u8> = [x, y].iter().flat_map(|v| v.to_le_bytes()).collect();
            let _ = memory.write_bytes_at(at, &bytes);
            1
        }
        _ => return None,
    })
}

#[cfg(test)]
#[path = "gdi32_state_tests.rs"]
mod tests;
