//! A 64-bit program's CryptStringToBinaryW and A (#2157): the text, the
//! buffer and the outs above 4 GiB taken whole (they were cut to their
//! low halves). The same answers as below 4 GiB, nothing written in the
//! low 64 KiB.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::win32::nt6::certstore::high_tests::{both, hex};
use crate::win32::GuestMemoryAt;

#[test]
fn texts_buffers_and_outs_above_4_gib_are_whole() {
    let lines = both(|t| {
        let mut lines = Vec::new();
        for (name, text) in [("CryptStringToBinaryW", t.wide("  aGVsbG8gMjE1Nw==\r\n")), ("CryptStringToBinaryA", t.text("68 65 6c 6c 6f"))] {
            let format = if name.ends_with('W') { 1 } else { 4 };
            let (size, skip, flags) = (t.put(&[0; 4]), t.put(&[0xEE; 4]), t.put(&[0xEE; 4]));
            let ok = t.crypt32(name, &[text, 0, format, 0, size, skip, flags]);
            let needed = t.u32_at(size);
            lines.push(format!("{name} size {ok} {needed}"));
            let buffer = t.room(needed as usize);
            let ok = t.crypt32(name, &[text, 0, format, buffer, size, skip, flags]);
            let got = t.u32_at(size);
            lines.push(format!("{name} {ok} {got} {} skip={} flags={}", hex(&t.bytes_at(buffer, got as usize)), t.u32_at(skip), t.u32_at(flags)));
            // Too small: ERROR_MORE_DATA, the size needed.
            t.m().write_u32_at(size, 2).unwrap();
            let ok = t.crypt32(name, &[text, 0, format, buffer, size, 0, 0]);
            lines.push(format!("{name} short {ok} {} last={}", t.u32_at(size), t.error()));
        }
        lines
    });
    assert!(lines[1].starts_with(&format!("CryptStringToBinaryW 1 10 {} ", hex(b"hello 2157"))), "{lines:?}");
    assert!(lines[4].starts_with(&format!("CryptStringToBinaryA 1 5 {}", hex(b"hello"))), "{lines:?}");
}
