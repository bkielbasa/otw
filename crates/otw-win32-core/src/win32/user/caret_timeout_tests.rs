//! SPI_GETCARETTIMEOUT and SPI_SETCARETTIMEOUT as Windows Server 2025 and
//! 2022 answer them (#2027): `scripts/windows-oracle/caret2027.c`, run
//! 51714148003, printed for x64 and x86 alike (pvParam filled with
//! 0xA5A5A5A5 before each call):
//!
//! ```text
//! W SPI_GETCARETTIMEOUT ui=0 ptr=1 -> 1 value 5000
//! A SPI_GETCARETTIMEOUT ui=0 ptr=1 -> 1 value 5000
//! W SPI_GETCARETTIMEOUT ui=4 ptr=1 -> 0 error 87 value 0xa5a5a5a5
//! W SPI_GETCARETTIMEOUT ui=0 ptr=0 -> 0 error 998
//! W SPI_SETCARETTIMEOUT ui=7000 ptr=0 -> 0 error 87
//! W SPI_SETCARETTIMEOUT ui=0 ptr=0 -> 1, then the GET says 0
//! ```
//!
//! Firefox counts its caret's blinks as that timeout over two
//! GetCaretBlinkTime (530 ms): five, then the caret stays on and its timer
//! stops. OTW said TRUE and wrote nothing, and an idle Firefox's main
//! thread woke for the caret every 530 ms for good.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::super::framemetrics_tests::{call, context, DATA};
#[allow(unused_imports)]
use super::*;

const GET: u32 = 0x2022;
const SET: u32 = 0x2023;
const FILL: u32 = 0xA5A5_A5A5;

/// The GET writes 5000 ms and says TRUE, through either entry point.
#[test]
fn the_caret_stops_blinking_after_five_seconds() {
    let (ctx, mut memory) = context();
    for name in ["SystemParametersInfoW", "SystemParametersInfoA"] {
        memory.write_u32(DATA, FILL).unwrap();
        assert_eq!(call(&ctx, &mut memory, name, &[GET, 0, DATA, 0]), 1, "{name}");
        assert_eq!(memory.read_u32(DATA).unwrap(), 5000, "{name}");
    }
}

/// A uiParam other than 0 is ERROR_INVALID_PARAMETER and no pvParam
/// ERROR_NOACCESS, both FALSE with nothing written.
#[test]
fn a_get_with_a_size_or_without_a_pointer_fails() {
    let (ctx, mut memory) = context();
    memory.write_u32(DATA, FILL).unwrap();
    assert_eq!(call(&ctx, &mut memory, "SystemParametersInfoW", &[GET, 4, DATA, 0]), 0);
    assert_eq!(ctx.shared.borrow().last_error, 87);
    assert_eq!(memory.read_u32(DATA).unwrap(), FILL);
    assert_eq!(call(&ctx, &mut memory, "SystemParametersInfoW", &[GET, 0, 0, 0]), 0);
    assert_eq!(ctx.shared.borrow().last_error, 998);
}

/// The SET's timeout is pvParam itself (uiParam 0); the GETs answer it,
/// 0 included. A uiParam is ERROR_INVALID_PARAMETER and keeps nothing.
#[test]
fn a_set_keeps_the_timeout_in_pvparam() {
    let (ctx, mut memory) = context();
    assert_eq!(call(&ctx, &mut memory, "SystemParametersInfoW", &[SET, 7000, 0, 0]), 0);
    assert_eq!(ctx.shared.borrow().last_error, 87);
    assert_eq!(call(&ctx, &mut memory, "SystemParametersInfoW", &[GET, 0, DATA, 0]), 1);
    assert_eq!(memory.read_u32(DATA).unwrap(), 5000);
    for timeout in [0, 7000] {
        assert_eq!(call(&ctx, &mut memory, "SystemParametersInfoW", &[SET, 0, timeout, 0]), 1);
        memory.write_u32(DATA, FILL).unwrap();
        assert_eq!(call(&ctx, &mut memory, "SystemParametersInfoW", &[GET, 0, DATA, 0]), 1);
        assert_eq!(memory.read_u32(DATA).unwrap(), timeout);
    }
}
