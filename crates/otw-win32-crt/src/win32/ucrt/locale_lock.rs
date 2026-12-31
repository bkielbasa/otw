//! The Universal C Runtime's locale lock: `_lock_locales` and
//! `_unlock_locales` (#2981).
//!
//! It counts how often its thread took it, and it keeps other threads out
//! of itself, `setlocale`, `_wsetlocale` and `_get_current_locale`;
//! `_create_locale`, `localeconv`, `strtod`, `tolower`, `isspace`, `fgetc`
//! and `malloc` go on meanwhile (`loclock2981.c`, Windows Server 2025 and
//! 2022). Both did nothing in OTW.
//!
//! Microsoft's C++ library takes it for every locale it looks at:
//! PrusaSlicer 2.9.8 reads its profiles so, 30,000 pairs a second. So it
//! is a critical section where a 64-bit program's own code finds it, in
//! the tail of the PEB, taken and given back by OTW's machine code in the
//! program (KERNEL32's, `native`, with the section's address before it);
//! only a thread that has to wait, or to wake another, makes a system
//! call. Elsewhere (32-bit and ARM64 programs) the section is a block of
//! the runtime's and each call a system call.
//!
//! (Not as Windows: a thread's start and end take the lock there too.)

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::win32::native::{ENTER_CRITICAL_SECTION, LEAVE_CRITICAL_SECTION};

/// Where in a 64-bit PEB's tail the section is: after the clock
/// (`native::PEB_CLOCK`), 40 bytes.
pub(super) const PEB_SECTION: u32 = 0xC40;

/// The lock's critical section.
pub(super) fn section(ctx: &ApiContext, memory: &mut dyn GuestMemory) -> u64 {
    if memory.ptr_size() == 8 && !memory.is_arm64() && !ctx.shared.borrow().arm64 {
        let teb = memory.current_tib();
        if let Some(peb) = memory.read_u64(teb + 0x60).filter(|&peb| peb != 0) {
            return peb + u64::from(PEB_SECTION);
        }
    }
    static_block(ctx, memory, "crt_locale_lock", 40).into()
}

/// Whether the function `name` holds the lock while it runs.
pub(super) fn holds(name: &str) -> bool {
    matches!(name, "setlocale" | "_wsetlocale" | "_get_current_locale")
}

const ADDRESS: [u8; 16] = [
    0x65, 0x48, 0x8B, 0x0C, 0x25, 0x60, 0x00, 0x00, 0x00, // mov rcx, gs:[0x60] (the PEB)
    0x48, 0x81, 0xC1, PEB_SECTION as u8, (PEB_SECTION >> 8) as u8, 0x00, 0x00, // add rcx, PEB_SECTION
];

/// `ADDRESS`, then `code`.
const fn at_the_section<const N: usize>(code: &[u8]) -> [u8; N] {
    assert!(N == ADDRESS.len() + code.len());
    let mut out = [0; N];
    let mut i = 0;
    while i < N {
        out[i] = if i < ADDRESS.len() { ADDRESS[i] } else { code[i - ADDRESS.len()] };
        i += 1;
    }
    out
}

/// `_lock_locales()` and `_unlock_locales()` in a 64-bit program; both end
/// with a jump to their system call.
pub(super) const LOCK_X64: [u8; 16 + ENTER_CRITICAL_SECTION.len()] = at_the_section(ENTER_CRITICAL_SECTION);
pub(super) const UNLOCK_X64: [u8; 16 + LEAVE_CRITICAL_SECTION.len()] = at_the_section(LEAVE_CRITICAL_SECTION);
