//! WS2_32's and WSOCK32's export ordinals as Windows numbers them
//! (`ord1913.c`, `testdata/ord1913-windows.txt`, the same on x86 and x64,
//! #1913): CPython's _socket.pyd imports WS2_32 by ordinal, and its #10
//! (ioctlsocket) ran inet_addr.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::collections::{BTreeMap, BTreeSet};

use super::*;

const WINDOWS: &str = include_str!("testdata/ord1913-windows.txt");

/// Per DLL: each ordinal's names (htonl and ntohl are one function), and
/// the names it does not export.
fn measured(dll: &str) -> (BTreeMap<u16, BTreeSet<&'static str>>, BTreeSet<&'static str>) {
    let (mut ordinals, mut missing) = (BTreeMap::<u16, BTreeSet<&str>>::new(), BTreeSet::new());
    for line in WINDOWS.lines() {
        let parts: Vec<&'static str> = line.split(' ').collect();
        if parts.len() != 3 || parts[0] != dll {
            continue;
        }
        match parts[1].parse::<u16>() {
            Ok(n) => {
                ordinals.entry(n).or_default().insert(parts[2]);
            }
            Err(_) => {
                missing.insert(parts[2]);
            }
        }
    }
    (ordinals, missing)
}

fn check(dll: &str) {
    let (ordinals, missing) = measured(dll);
    assert!(ordinals.len() >= 48, "{dll}: the measurements are there");
    // WSOCK32's 1140 to 1142 (TransmitFile, AcceptEx, GetAcceptExSockaddrs)
    // are not among the names this probe asked for: `ord1967` measured
    // them, and `ordinals_tests.rs` checks them.
    let otw: BTreeMap<u16, &str> = (1..=1200).filter(|n| !(1140..=1142).contains(n)).filter_map(|n| ordinal_name(dll, n).map(|name| (n, name))).collect();
    // Every ordinal OTW knows is the function Windows exports there.
    for (&n, &name) in &otw {
        assert!(ordinals.get(&n).is_some_and(|names| names.contains(name)), "{dll} #{n}: OTW {name}, Windows {:?}", ordinals.get(&n));
        assert!(!missing.contains(name), "{dll} has no {name}");
    }
    // And every function OTW names is at each of its Windows ordinals.
    let known: BTreeSet<&str> = otw.values().copied().collect();
    for (&n, names) in &ordinals {
        if names.iter().any(|name| known.contains(name)) {
            assert!(otw.get(&n).is_some_and(|name| names.contains(name)), "{dll} #{n}: Windows {names:?}, OTW {:?}", otw.get(&n));
        }
    }
}

#[test]
fn ws2_32_s_ordinals_are_windows_s() {
    check("ws2_32.dll");
    assert_eq!((ordinal_name("ws2_32.dll", 10), ordinal_name("WS2_32.dll", 1107)), (Some("ioctlsocket"), None));
}

#[test]
fn wsock32_s_ordinals_are_windows_s() {
    check("wsock32.dll");
    assert_eq!(ordinal_name("WSOCK32.dll", 10), Some("inet_addr"));
}
