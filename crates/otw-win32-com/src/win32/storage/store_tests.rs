//! Tests of a stream's bytes growing.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::*;

#[test]
fn a_stream_grows_as_asked_but_not_past_what_otw_can_give() {
    // IStream::SetSize / a write at a position the program sought to
    // (#348): gigabytes are STG_E_MEDIUMFULL, not the kernel's heap.
    let mut data = vec![1u8, 2];
    assert!(grow(&mut data, Some(5)));
    assert_eq!(data, [1, 2, 0, 0, 0]);
    assert!(grow(&mut data, Some(1)));
    assert_eq!(data, [1]);
    assert!(!grow(&mut data, Some(0xFFFF_FFFF)));
    assert!(!grow(&mut data, None), "a position past usize");
    assert_eq!(data, [1]);
}
