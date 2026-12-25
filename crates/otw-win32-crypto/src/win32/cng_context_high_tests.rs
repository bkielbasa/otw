//! A 64-bit program's BCryptEnumContextFunctions and BCryptFreeBuffer
//! (#2157): the context's name, the size, the buffer's pointer and the
//! buffer above 4 GiB taken whole, the list laid out in the program's
//! buffer with whole pointers into it; a block above freed as none of
//! BCRYPT's. The same answers as below 4 GiB, nothing written in the low
//! 64 KiB.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::{list_size, SCHANNEL};
use crate::win32::nt6::certstore::high_tests::{both, Twin};
use crate::win32::GuestMemoryAt;

fn bcrypt(t: &mut Twin, name: &str, args: &[u64]) -> u64 {
    t.call("bcrypt.dll", name, args)
}

/// CRYPT_CONTEXT_FUNCTIONS at `at`: its count, where its list is and the
/// names, each where it is.
fn shown(t: &mut Twin, at: u64) -> String {
    let (count, list) = (t.u32_at(at), t.ptr_at(at + 8));
    let names: Vec<String> = (0..u64::from(count)).map(|i| { let name = t.ptr_at(list + 8 * i); format!("{}={}", t.place(name), t.text_at(name, true)) }).collect();
    format!("{count} list={} {:?}", t.place(list), &names[..2])
}

#[test]
fn context_functions_listed_above_4_gib_are_whole() {
    let lines = both(|t| {
        let mut lines = Vec::new();
        let name = t.wide("SSL");
        let (size, out) = (t.put(&[0; 4]), t.put(&[0; 8]));
        // The size asked, then a list BCRYPT allocates, then one in the
        // program's buffer above.
        let status = bcrypt(t, "BCryptEnumContextFunctions", &[1, name, 0x1_0002, size, 0]);
        lines.push(format!("size {status:#x} {}", t.u32_at(size)));
        let status = bcrypt(t, "BCryptEnumContextFunctions", &[1, name, 0x1_0002, size, out]);
        let block = t.ptr_at(out);
        let listed = shown(t, block);
        lines.push(format!("allocated {status:#x} {} {listed}", t.place(block)));
        assert_eq!(bcrypt(t, "BCryptFreeBuffer", &[block]), 0);
        let needed = t.u32_at(size);
        let buffer = t.room(needed as usize);
        t.m().write_u64_at(out, buffer).unwrap();
        let status = bcrypt(t, "BCryptEnumContextFunctions", &[1, name, 0x1_0002, size, out]);
        let listed = shown(t, buffer);
        lines.push(format!("given {status:#x} {listed}"));
        // Too small a buffer of the program's.
        t.m().write_u32_at(size, 16).unwrap();
        let status = bcrypt(t, "BCryptEnumContextFunctions", &[1, name, 0x1_0002, size, out]);
        lines.push(format!("short {status:#x} {}", t.u32_at(size)));
        // An unknown context: the size Windows says.
        let other = t.wide("nope");
        let status = bcrypt(t, "BCryptEnumContextFunctions", &[1, other, 0x1_0002, size, 0]);
        lines.push(format!("unknown {status:#x} {}", t.u32_at(size)));
        // The program's own block above: no BCRYPT block, nothing freed.
        lines.push(format!("free-mine {:#x}", bcrypt(t, "BCryptFreeBuffer", &[buffer])));
        lines
    });
    assert_eq!(lines[0], format!("size 0x0 {}", list_size(SCHANNEL)));
    assert!(lines[2].starts_with(&format!("given 0x0 {} list=+", SCHANNEL.len())), "{lines:?}");
}
