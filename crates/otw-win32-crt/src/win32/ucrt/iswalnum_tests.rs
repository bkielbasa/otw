//! `iswalnum` (#2003): Audacity 4 calls it, and OTW's stub answered 0
//! ("not a letter or digit") for every character.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::*;
use super::tests::Sparse;

fn alnum(c: u32) -> bool {
    let ctx = ApiContext::default();
    let mut m = Sparse::default();
    let outcome = call(&ctx, &mut m, "iswalnum", &[u64::from(c)]).unwrap();
    outcome.wide.unwrap_or(u64::from(outcome.value)) != 0
}

#[test]
fn letters_and_digits_are_alphanumeric() {
    assert_eq!(arg_count("iswalnum"), Some(1));
    for c in ['a', 'Z', '0', '9', '\u{e9}', '\u{3b1}'] {
        assert!(alnum(c as u32), "{c:?}");
    }
}

#[test]
fn spaces_and_punctuation_are_not() {
    for c in [' ', '-', '_', '.', '\0', '\u{2014}'] {
        assert!(!alnum(c as u32), "{c:?}");
    }
    assert!(alnum(0x1_0000 | u32::from(b'a')), "a wint_t is 16 bits: the high half is not looked at");
}
