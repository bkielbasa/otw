//! RFC 3492's own samples (section 7.1), and what Windows refuses.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::{decode, encode};

fn units(text: &str) -> Vec<u16> {
    text.encode_utf16().collect()
}

#[test]
fn the_rfcs_samples_both_ways() {
    let samples = [
        // (A) Arabic, (B) Chinese, (L) 3<nen>B<gumi><kinpachi><sensei>.
        ("\u{644}\u{64A}\u{647}\u{645}\u{627}\u{628}\u{62A}\u{643}\u{644}\u{645}\u{648}\u{634}\u{639}\u{631}\u{628}\u{64A}\u{61F}", "egbpdaj6bu4bxfgehfvwxn"),
        ("\u{4ED6}\u{4EEC}\u{4E3A}\u{4EC0}\u{4E48}\u{4E0D}\u{8BF4}\u{4E2D}\u{6587}", "ihqwcrb4cv8a8dqg056pqjye"),
        ("3\u{5E74}B\u{7D44}\u{91D1}\u{516B}\u{5148}\u{751F}", "3B-ww4c5e180e575a65lsy2b"),
    ];
    for (text, encoded) in samples {
        let codes: Vec<u32> = text.chars().map(u32::from).collect();
        assert_eq!(encode(&codes).unwrap(), encoded.as_bytes(), "{text}");
        assert_eq!(decode(&units(encoded), false).unwrap(), codes, "{text}");
    }
}

#[test]
fn what_decodes_to_nothing() {
    for bad in ["a-", "example-", "-", "-a", "zz", "99999999", "kv!"] {
        assert_eq!(decode(&units(bad), true), None, "{bad}");
    }
    assert_eq!(decode(&[], true), Some(vec![]));
    // The ASCII characters' case is kept or not as asked.
    assert_eq!(decode(&units("BCHER-KVA"), true).unwrap(), "b\u{fc}cher".chars().map(u32::from).collect::<Vec<_>>());
    assert_eq!(decode(&units("BCHER-KVA"), false).unwrap(), "B\u{fc}CHER".chars().map(u32::from).collect::<Vec<_>>());
}
