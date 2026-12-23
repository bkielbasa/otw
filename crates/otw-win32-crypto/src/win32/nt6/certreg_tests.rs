//! The registry form of a system store's certificates against what Windows
//! wrote for the same certificates (chain1610 round r1718, run
//! 51380707289, `testdata/chain1610-r1718-windows.txt`).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

const KEPT: &str = include_str!("testdata/chain1610-r1718-windows.txt");
const ROOT: &[u8] = include_bytes!("testdata/chain1610/root.der");
const CA: &[u8] = include_bytes!("testdata/chain1610/ca.der");

/// The Blob of the kept `reg WHAT` line.
fn kept_blob(what: &str) -> Vec<u8> {
    let mut lines = KEPT.lines().skip_while(|l| !l.starts_with(&format!("reg {what} ")));
    lines.next().unwrap_or_else(|| panic!("reg {what} kept"));
    let line = lines.next().unwrap();
    assert!(line.starts_with(" value Blob type=3 "), "{line}");
    let text = line.rsplit(' ').next().unwrap();
    (0..text.len()).step_by(2).map(|i| u8::from_str_radix(&text[i..i + 2], 16).unwrap()).collect()
}

#[test]
fn a_certificate_added_is_kept_as_windows_keeps_it() {
    // A CA added to the machine's Disallowed store, and to a store made by
    // name: its SHA-1 hash, then the certificate.
    assert_eq!(blob(CA), kept_blob("disallowed-cert"));
    assert_eq!(blob(CA), kept_blob("named-cert"));
    assert_eq!(certificate_of(&blob(CA)).as_deref(), Some(CA));
}

#[test]
fn a_blob_with_more_properties_still_gives_its_certificate() {
    // The test root after chains were built with it: the hashes Windows
    // caches come first, the friendly name a program set too.
    assert_eq!(certificate_of(&kept_blob("lm-root-cert")).as_deref(), Some(ROOT));
    assert_eq!(certificate_of(&kept_blob("lm-root-cert-friendly")).as_deref(), Some(ROOT));
    assert_eq!(certificate_of(&[]), None);
    assert_eq!(certificate_of(&blob(CA)[..40]), None);
}

#[test]
fn the_stores_are_the_keys_windows_has() {
    assert_eq!(key(2, "ROOT").as_deref(), Some("HKEY_LOCAL_MACHINE\\SOFTWARE\\Microsoft\\SystemCertificates\\ROOT"));
    assert_eq!(key(1, "Root").as_deref(), Some("HKEY_CURRENT_USER\\Software\\Microsoft\\SystemCertificates\\Root"));
    // The service's, the users', group policy's: not kept.
    for location in [0, 4, 6, 7, 8, 9] {
        assert_eq!(key(location, "ROOT"), None);
    }
}

#[test]
fn what_is_added_is_there_until_it_is_removed() {
    let _drive = crate::win32::crt::TestDir::drive("certreg-keep");
    let store = key(2, "OTW1718").unwrap();
    assert!(!exists(&store));
    create(&store);
    assert!(exists(&store));
    // Its key holds the certificates, CRLs and CTLs.
    let mut parts = crate::win32::registry::subkeys(&store);
    parts.sort();
    assert_eq!(parts, ["CRLs", "CTLs", "Certificates"]);
    add(&store, CA);
    add(&store, CA);
    assert_eq!(certificates(&store), [CA.to_vec()]);
    // Its subkey is named by the SHA-1 hash, as Windows names it.
    assert_eq!(crate::win32::registry::subkeys(&format!("{store}\\Certificates")), ["33DA88F16B10B5842AAF62428C89FA703820EB40"]);
    remove(&store, CA);
    assert!(certificates(&store).is_empty());
    delete(&store);
    assert!(!exists(&store));
    // The ROOT stores' additions are roots; the machine's Disallowed
    // store's are distrusted.
    assert!(added_roots().is_empty());
    add(&key(1, "Root").unwrap(), ROOT);
    add(&key(2, "Disallowed").unwrap(), CA);
    assert_eq!(added_roots(), [ROOT.to_vec()]);
    assert_eq!(disallowed(), [CA.to_vec()]);
}
