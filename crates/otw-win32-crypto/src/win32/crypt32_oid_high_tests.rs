//! A 64-bit program's OID information (#2157): the keys, OIDs, callback
//! and its argument above 4 GiB taken whole, and the CRYPT_OID_INFO
//! structures laid out as a 64-bit program reads them (8-byte pointers on
//! their alignment, 48 bytes; they were the 32-bit layout's 28 for every
//! program). The same answers as below 4 GiB, nothing written in the low
//! 64 KiB.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::{info_layout, ENCRYPT, INFO_SIZE_64};
use crate::win32::nt6::certstore::high_tests::{both, Twin};

/// The program's callback: above 4 GiB.
const CALLBACK: u64 = 0x9_0000_4310;

/// A CRYPT_OID_INFO of a 64-bit process, as its fields.
fn shown(t: &mut Twin, info: u64) -> String {
    if info == 0 {
        return "null".into();
    }
    let (offsets, _) = info_layout(true);
    let at = |i: usize| info + u64::from(offsets[i]);
    let (oid, name) = (t.ptr_at(at(1)), t.ptr_at(at(2)));
    let (oid, name) = (t.text_at(oid, false), t.text_at(name, true));
    let (extra_size, extra) = (t.u32_at(at(5)), t.ptr_at(at(6)));
    let values: Vec<u32> = (0..u64::from(extra_size / 4)).map(|i| t.u32_at(extra + 4 * i)).collect();
    format!("{} size={} {oid} {name} group={} value={:#x} extra={values:x?}", t.place(info), t.u32_at(at(0)), t.u32_at(at(3)), t.u32_at(at(4)))
}

#[test]
fn oid_information_for_a_64_bit_program_is_its_layout_and_read_whole() {
    let lines = both(|t| {
        let mut lines = Vec::new();
        let oid = t.text("1.2.840.10040.4.3");
        let info = t.crypt32("CryptFindOIDInfo", &[1, oid, 0]);
        lines.push(format!("by-oid {}", shown(t, info)));
        let name = t.wide("SHA1");
        let info = t.crypt32("CryptFindOIDInfo", &[2, name, 0]);
        lines.push(format!("by-name {}", shown(t, info)));
        let algid = t.put(&0x6603u32.to_le_bytes());
        let info = t.crypt32("CryptFindOIDInfo", &[3, algid, 0]);
        lines.push(format!("by-algid {}", shown(t, info)));
        let sign = t.put(&[0x03, 0x80, 0, 0, 0x00, 0x24, 0, 0]);
        let info = t.crypt32("CryptFindOIDInfo", &[4, sign, 4]);
        lines.push(format!("by-sign {}", shown(t, info)));
        let unknown = t.text("1.2.3.4.5");
        t.dead();
        let info = t.crypt32("CryptFindOIDInfo", &[1, unknown, 0]);
        lines.push(format!("unknown {} last={}", shown(t, info), t.error()));
        let oid = t.text("1.2.840.113549.1.1.5");
        lines.push(format!("to-algid {:#x} {:#x}", t.crypt32("CertOIDToAlgId", &[oid]), t.crypt32("CertOIDToAlgId", &[unknown])));
        let text = t.crypt32("CertAlgIdToOID", &[0x2200]);
        lines.push(format!("to-oid {} {}", t.place(text), t.text_at(text, false)));
        // Each cipher to the program's callback with its argument, whole.
        let argument = t.put(&[0x77; 4]);
        t.answer(1);
        let ok = t.crypt32("CryptEnumOIDInfo", &[u64::from(ENCRYPT), 0, argument, CALLBACK]);
        let calls = t.take_calls();
        let mut names = Vec::new();
        for (function, args) in calls {
            assert_eq!(function, CALLBACK);
            let name = t.ptr_at(args[0] + 16);
            names.push(format!("{}:{}", t.text_at(name, true), t.place(args[1])));
        }
        lines.push(format!("enum {ok} {names:?}"));
        t.answer(0);
        let ok = t.crypt32("CryptEnumOIDInfo", &[0, 0, 0, CALLBACK]);
        lines.push(format!("stopped {ok} calls={}", t.take_calls().len()));
        lines
    });
    assert_eq!(lines[0], format!("by-oid otw size={INFO_SIZE_64} 1.2.840.10040.4.3 sha1DSA group=4 value=0x8004 extra=[2200, 4]"));
    assert!(lines[7].starts_with("enum 1 [\"des:+"), "{lines:?}");
}
