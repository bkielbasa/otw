//! A 64-bit program's DATA_BLOBs, their bytes, the description, the
//! prompt structure, the outs and the memory CryptProtectMemory works on
//! above 4 GiB (#2157): read and written whole. Protected blobs differ
//! each time (a fresh salt), so the runs compare what they open to.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::super::certstore::high_tests::{both, hex, Twin};
use super::tests::alice;
use crate::win32::crt::TestDir;

/// The bytes of the DATA_BLOB at `at`, and where they are.
fn blob_bytes(t: &mut Twin, at: u64) -> (Vec<u8>, String) {
    let (size, data) = (t.u32_at(at), t.ptr_at(at + 8));
    let place = t.place(data);
    (if data == 0 { Vec::new() } else { t.bytes_at(data, size as usize) }, place)
}

#[test]
fn protected_data_and_memory_above_4_gib_are_whole() {
    let _drive = TestDir::drive("dpapi-high2157");
    let lines = both(|t| {
        t.ctx.shared.borrow_mut().token = alice();
        let mut lines = Vec::new();
        let input = t.blob(Some(b"secret 2157"));
        let entropy = t.blob(Some(b"salt"));
        let description = t.wide("high description");
        let out = t.pointers(&[0xEEEE, 0xEEEE]);
        let ok = t.crypt32("CryptProtectData", &[input, description, entropy, 0, 0, 0, out]);
        let (protected, place) = blob_bytes(t, out);
        lines.push(format!("protect {ok} {place} {}", !protected.is_empty()));
        // Opened from a copy above, the description given back whole.
        let copy = t.blob(Some(&protected));
        let (opened, description_out) = (t.pointers(&[0xEEEE, 0xEEEE]), t.put(&[0xEE; 8]));
        let ok = t.crypt32("CryptUnprotectData", &[copy, description_out, entropy, 0, 0, 0, opened]);
        let (data, place) = blob_bytes(t, opened);
        let text = t.ptr_at(description_out);
        lines.push(format!("unprotect {ok} {place} {:?} {} {}", String::from_utf8_lossy(&data), t.place(text), t.text_at(text, true)));
        // Other entropy: the blob does not open, the outs cleared whole.
        let other = t.blob(Some(b"pepper"));
        let ok = t.crypt32("CryptUnprotectData", &[copy, description_out, other, 0, 0, 0, opened]);
        lines.push(format!("wrong-entropy {ok} last={:#x} out={:?} description={:#x}", t.error(), blob_bytes(t, opened), t.ptr_at(description_out)));
        // A prompt above (dwPromptFlags at 4) with the UI forbidden.
        let prompt = t.put(&[24, 0, 0, 0, 2, 0, 0, 0]);
        let ok = t.crypt32("CryptProtectData", &[input, 0, 0, 0, prompt, 1, out]);
        lines.push(format!("prompt {ok} last={:#x}", t.error()));
        // CryptProtectMemory in place above, and back.
        let memory = t.put(b"0123456789abcdef");
        let ok = t.crypt32("CryptProtectMemory", &[memory, 16, 0]);
        let changed = t.bytes_at(memory, 16) != b"0123456789abcdef";
        lines.push(format!("protect-memory {ok} changed={changed}"));
        let ok = t.crypt32("CryptUnprotectMemory", &[memory, 16, 0]);
        lines.push(format!("unprotect-memory {ok} {}", hex(&t.bytes_at(memory, 16))));
        lines
    });
    assert!(lines[1].starts_with("unprotect 1 otw \"secret 2157\" otw high description"), "{lines:?}");
    assert_eq!(lines[3], "prompt 0 last=0x52d");
    assert!(lines[4].ends_with("changed=true"));
    assert_eq!(lines[5], format!("unprotect-memory 1 {}", hex(b"0123456789abcdef")));
}
