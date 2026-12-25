//! What the three-way comparison of the common controls (#2222,
//! `scripts/windows-oracle/lv2222.c`, run 51827440447, Windows Server
//! 2025, x64 and x86, versions 5 and 6) found a list view tells its parent
//! that OTW's did not: NM_SETFOCUS as it takes the focus and NM_KILLFOCUS
//! as it loses it (a plain NMHDR, the list's id), in both versions.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

pub(super) const NM_SETFOCUS: u32 = -7i32 as u32;
pub(super) const NM_KILLFOCUS: u32 = -8i32 as u32;

/// After WM_SETFOCUS (`gained`) or WM_KILLFOCUS: the parent told.
pub(super) fn tell_focus(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, gained: bool) {
    if user::is_window(ctx, hwnd) {
        notify_hdr(ctx, memory, hwnd, if gained { NM_SETFOCUS } else { NM_KILLFOCUS });
    }
}
