//! sa1609.c round ms1636's hashes replayed line for line
//! (`testdata/sa1609-ms1636-hash-windows.txt`, run 51332636442, Windows
//! Server 2025 32-bit; 2022 and the 64-bit runs alike): `hs str` names,
//! `hs single`/`after-a`/`before-a` every byte, `hs zs` runs of 'z',
//! `hw` UTF-16 names, `hl` every locale's group, `hp` every primary
//! language's.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::{group, hash_bytes, hash_wide};

const KEPT: &str = include_str!("testdata/sa1609-ms1636-hash-windows.txt");

fn hex(s: &str) -> u32 {
    u32::from_str_radix(s, 16).unwrap()
}

/// A quoted name as the probe prints it: `\xHH` bytes, `\uXXXX` units.
fn unquote(text: &str) -> (Vec<u16>, &str) {
    let body = text.strip_prefix('"').unwrap();
    let mut out = Vec::new();
    let mut chars = body.char_indices();
    while let Some((at, c)) = chars.next() {
        match c {
            '"' => return (out, &body[at + 1..]),
            '\\' => {
                let kind = chars.next().unwrap().1;
                let n = if kind == 'x' { 2 } else { 4 };
                let digits: String = (0..n).map(|_| chars.next().unwrap().1).collect();
                out.push(u16::from_str_radix(&digits, 16).unwrap());
            }
            c => out.push(c as u16),
        }
    }
    panic!("unterminated {text}");
}

#[test]
fn every_kept_hash_is_windows() {
    let mut checked = 0;
    for line in KEPT.lines() {
        let words: Vec<&str> = line.split(' ').collect();
        match words[0] {
            "hs" if words[1] == "str" => {
                let (sys, lcid) = (hex(words[2]), hex(words[3]));
                let rest = line.splitn(5, ' ').nth(4).unwrap();
                let (name, want) = if let Some(want) = rest.strip_prefix("NULL -> ") {
                    // A NULL name: 0 (`misc`), not hashed here.
                    assert_eq!(hex(want), 0, "{line}");
                    continue;
                } else {
                    let (units, tail) = unquote(rest);
                    (units.iter().map(|&u| u as u8).collect::<Vec<u8>>(), tail.trim_start().strip_prefix("-> ").unwrap())
                };
                assert_eq!(format!("{:08x}", hash_bytes(sys, lcid, &name)), want, "{line}");
                checked += 1;
            }
            "hs" => {
                let (what, sys, lcid) = (words[1], hex(words[2]), hex(words[3]));
                for (i, want) in words[4..].iter().enumerate() {
                    let name: Vec<u8> = match what {
                        "single" => vec![i as u8 + 1],
                        "after-a" => vec![b'a', i as u8 + 1],
                        "before-a" => vec![i as u8 + 1, b'a'],
                        "zs" => vec![b'z'; i + 1],
                        _ => panic!("{line}"),
                    };
                    assert_eq!(hash_bytes(sys, lcid, &name), hex(want), "{what} {sys} {lcid:x} #{i}");
                    checked += 1;
                }
            }
            "hw" if words[1] == "null" => {}
            "hw" => {
                let (sys, lcid) = (hex(words[1]), hex(words[2]));
                let rest = line.splitn(5, ' ').nth(4).unwrap();
                let (units, tail) = unquote(rest);
                let want = tail.trim_start().strip_prefix("-> ").unwrap().split(' ').next().unwrap();
                assert_eq!(format!("{:08x}", hash_wide(sys, lcid, &units)), want, "{line}");
                checked += 1;
            }
            "hl" | "hp" => {
                for pair in &words[1..] {
                    let (lcid, g) = pair.split_once(':').unwrap();
                    assert_eq!(u32::from(group(hex(lcid))), hex(g), "{pair}");
                    checked += 1;
                }
            }
            _ => panic!("{line}"),
        }
    }
    assert!(checked > 20_000, "{checked}");
}

/// The rule the replay pins, spelled out: the seed's hash is the empty
/// name's, each byte weighs its case-folded value's place, a DBCS lead
/// byte alone at the end counts for nothing.
#[test]
fn the_hash_is_a_seeded_multiply_by_37() {
    assert_eq!(hash_bytes(1, 0x409, b""), 0x0010_7015);
    assert_eq!(0x0DEA_DBEE % 65599, 0x7015);
    assert_eq!(hash_bytes(1, 0x409, b"Hello"), hash_bytes(1, 0x409, b"HELLO"));
    assert_eq!(hash_bytes(2, 0x409, b"a") >> 16, 0x11, "SYS_MAC");
    assert_eq!(hash_bytes(1, 0x411, b"a\x81"), hash_bytes(1, 0x411, b"a"), "a lead byte alone");
    assert_eq!(hash_bytes(3, 0x409, b"IUnknown"), hash_bytes(1, 0x409, b"IUnknown"), "SYS_WIN64 as SYS_WIN32");
}
