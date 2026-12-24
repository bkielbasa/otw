//! `_time32` (#2003): GIMP's Inno Setup script imports it from
//! ucrtbase.dll, and the installer stopped with "Cannot Import dll:
//! ucrtbase.dll" when GetProcAddress did not find it.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::*;
use super::tests::Sparse;

#[test]
fn a_32_bit_time_is_the_seconds_while_they_fit() {
    assert_eq!(time32(0), 0);
    assert_eq!(time32(1_781_000_000), 1_781_000_000);
    assert_eq!(time32(i64::from(i32::MAX)), i32::MAX, "03:14:07 UTC on 19 January 2038");
    assert_eq!(time32(i64::from(i32::MAX) + 1), -1, "past it");
    assert_eq!(time32(i64::from(i32::MIN) - 1), -1);
}

/// It is a function of one argument, for 32- and 64-bit callers, and the
/// time it gives is the one it writes where its argument points (a 32-bit
/// value, the next bytes untouched).
#[test]
fn time32_returns_what_it_writes() {
    assert_eq!(arg_count("_time32"), Some(1));
    let ctx = ApiContext::default();
    let mut m = Sparse::default();
    m.write_bytes(0x100, &[0xAA; 8]).unwrap();
    let outcome = call(&ctx, &mut m, "_time32", &[0x100]).unwrap();
    let value = outcome.wide.unwrap_or(u64::from(outcome.value)) as u32;
    assert_eq!(m.read_u32(0x100), Some(value));
    assert_eq!(m.read_bytes(0x104, 4).unwrap(), [0xAA; 4]);
    assert!(call(&ctx, &mut m, "_time32", &[0]).is_some(), "a NULL argument: only returned");
}
