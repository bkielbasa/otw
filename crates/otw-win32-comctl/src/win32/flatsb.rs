//! COMCTL32's flat scroll bars (#1850), as common controls 6 has them:
//! the Delphi VCL imports them (Inno Setup 6's setup among its programs)
//! and calls InitializeFlatSB and FlatSB_SetScrollProp on every scrolling
//! window it makes.
//!
//! Version 6 draws no flat scroll bars (`scripts/windows-oracle/flatsb1850.c`,
//! kept in `testdata/flatsb1850-windows.txt`): InitializeFlatSB answers
//! TRUE for any window, a destroyed one too, UninitializeFlatSB S_OK, the
//! properties are neither set nor read (FALSE, the value left alone), and
//! the scroll functions are USER32's own on the window's standard scroll
//! bars. Neither sets the last error. (Version 5 kept the properties.)

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::{
    kernel::pe::ImportName,
    win32::{ApiContext, ApiOutcome, GuestMemory},
};

/// The functions served here, with their argument counts.
pub fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "InitializeFlatSB" | "UninitializeFlatSB" => 1,
        "FlatSB_GetScrollPos" => 2,
        "FlatSB_GetScrollProp" | "FlatSB_GetScrollInfo" | "FlatSB_EnableScrollBar" | "FlatSB_ShowScrollBar" => 3,
        "FlatSB_SetScrollProp" | "FlatSB_SetScrollInfo" | "FlatSB_SetScrollPos" | "FlatSB_GetScrollRange" => 4,
        "FlatSB_SetScrollRange" => 5,
        _ => return None,
    })
}

/// USER32's function of the same name and arguments.
fn user32(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u32]) -> u32 {
    crate::win32::dispatch_with_memory(ctx, memory, "USER32.dll", &ImportName::ByName(name.into()), args, 0).map_or(0, |outcome| outcome.value)
}

pub fn dispatch(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u32]) -> Option<ApiOutcome> {
    let count = arg_count(name)?;
    if args.len() < count {
        return None;
    }
    let value = match name {
        "InitializeFlatSB" => 1,
        // S_OK.
        "UninitializeFlatSB" => 0,
        "FlatSB_GetScrollProp" | "FlatSB_SetScrollProp" => 0,
        _ => {
            let standard = name.strip_prefix("FlatSB_")?;
            user32(ctx, memory, standard, &args[..count])
        }
    };
    Some(ApiOutcome::new(value, count))
}

#[cfg(test)]
#[path = "flatsb_tests.rs"]
mod tests;
