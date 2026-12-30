//! WinSCard.dll's functions as a computer with no smart card reader
//! answers them (#2954, #2651): KeePassXC 2.8 imports them for its
//! hardware keys and calls SCardIsValidContext, SCardEstablishContext and
//! SCardListReadersA as it starts. With no handler the first call ended
//! the program.
//!
//! As measured on Windows (`scripts/windows-oracle/scard2954.c`, run
//! 52650584457; Server 2025 and 2022, x86 and x64 alike, the Smart Card
//! service stopped or running; `testdata/scard2954-windows.txt`):
//!
//! - SCardEstablishContext: SCARD_E_INVALID_VALUE for a scope that is
//!   none, SCARD_E_INVALID_PARAMETER with no place for the context, else
//!   SCARD_E_NO_SERVICE and the context written 0. No context is ever
//!   made, so:
//! - SCardIsValidContext and SCardReleaseContext: ERROR_INVALID_HANDLE
//!   for any context.
//! - SCardListReadersA with the context 0 (every reader the computer
//!   has): success and a list of one character, its end; a buffer given
//!   is left as it was, SCARD_AUTOALLOCATE gets a block of its own.
//!   SCARD_E_INVALID_PARAMETER with no place for the length. With any
//!   other context ERROR_INVALID_HANDLE, nothing written.
//! - SCardConnectA: ERROR_INVALID_HANDLE, the card written 0 and the
//!   protocol left alone.
//! - SCardStatusA, SCardBeginTransaction, SCardEndTransaction,
//!   SCardTransmit, SCardReconnect and SCardDisconnect:
//!   ERROR_INVALID_HANDLE for any card, nothing written.
//!
//! The codes are the functions' values; the last error is not theirs.
//! The data exports (`g_rgSCardT0Pci`, `g_rgSCardT1Pci`), which a
//! program gives SCardTransmit for a card it connected to, are not
//! served (#2651): no card is ever connected here.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::alloc;
use crate::win32::{ApiContext, GuestMemory, GuestMemoryAt};

pub const ERROR_INVALID_HANDLE: u32 = 6;
pub const SCARD_E_INVALID_PARAMETER: u32 = 0x8010_0004;
pub const SCARD_E_INVALID_VALUE: u32 = 0x8010_0011;
pub const SCARD_E_NO_SERVICE: u32 = 0x8010_001D;

/// SCARD_SCOPE_USER, _TERMINAL and _SYSTEM are 0 to 2.
const LAST_SCOPE: u64 = 2;
/// SCARD_AUTOALLOCATE as a length: the function allocates the list.
const SCARD_AUTOALLOCATE: u32 = 0xFFFF_FFFF;

/// The functions, for 32- and 64-bit programs alike.
pub const FUNCTIONS: &[&str] = &[
    "SCardEstablishContext",
    "SCardReleaseContext",
    "SCardIsValidContext",
    "SCardListReadersA",
    "SCardConnectA",
    "SCardReconnect",
    "SCardDisconnect",
    "SCardStatusA",
    "SCardBeginTransaction",
    "SCardEndTransaction",
    "SCardTransmit",
];

pub fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        // (scope, reserved, reserved, &context)
        "SCardEstablishContext" => 4,
        "SCardReleaseContext" | "SCardIsValidContext" | "SCardBeginTransaction" => 1,
        // (context, groups, readers, &length)
        "SCardListReadersA" => 4,
        // (context, reader, share mode, protocols, &card, &protocol)
        "SCardConnectA" => 6,
        // (card, share mode, protocols, initialization, &protocol)
        "SCardReconnect" => 5,
        // (card, disposition)
        "SCardDisconnect" | "SCardEndTransaction" => 2,
        // (card, names, &length, &state, &protocol, ATR, &length)
        "SCardStatusA" => 7,
        // (card, send PCI, send, length, receive PCI, receive, &length)
        "SCardTransmit" => 7,
        _ => return None,
    })
}

pub fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &[u64]) -> Option<u64> {
    arg_count(name)?;
    let arg = |i: usize| a.get(i).copied().unwrap_or(0);
    Some(u64::from(match name {
        "SCardEstablishContext" => {
            let (scope, context) = (arg(0) & 0xFFFF_FFFF, arg(3));
            if scope > LAST_SCOPE {
                SCARD_E_INVALID_VALUE
            } else if context == 0 {
                SCARD_E_INVALID_PARAMETER
            } else {
                let _ = memory.write_ptr_at(context, 0);
                SCARD_E_NO_SERVICE
            }
        }
        "SCardListReadersA" => {
            let (context, readers, length) = (arg(0), arg(2), arg(3));
            if context != 0 {
                ERROR_INVALID_HANDLE
            } else if length == 0 {
                SCARD_E_INVALID_PARAMETER
            } else {
                // No reader: the list is its end alone.
                if readers != 0 && memory.read_u32_at(length) == Some(SCARD_AUTOALLOCATE) {
                    let list = alloc(ctx, 1);
                    let _ = memory.write_bytes_at(list.into(), &[0]);
                    let _ = memory.write_ptr_at(readers, list.into());
                }
                let _ = memory.write_u32_at(length, 1);
                0
            }
        }
        "SCardConnectA" => {
            let card = arg(4);
            if card != 0 {
                let _ = memory.write_ptr_at(card, 0);
            }
            ERROR_INVALID_HANDLE
        }
        _ => ERROR_INVALID_HANDLE,
    }))
}

#[cfg(test)]
#[path = "scard_tests.rs"]
mod tests;
