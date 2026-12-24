//! Which output buffer the first InitializeSecurityContext call puts its
//! ClientHello in (#1967), against `isc1967.c` (Server 2022 and 2025,
//! 64-bit and 32-bit, all four the same: `testdata/isc1967-windows.txt`).
//! libcurl in OBS Studio gives one SECBUFFER_EMPTY buffer with no memory
//! and ISC_REQ_ALLOCATE_MEMORY; it got SEC_E_BUFFER_TOO_SMALL.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

const WINDOWS: &str = include_str!("testdata/isc1967-windows.txt");

/// ISC_REQ_SEQUENCE_DETECT | REPLAY_DETECT | CONFIDENTIALITY |
/// ALLOCATE_MEMORY | STREAM: libcurl's.
const CURL_FLAGS: u32 = 0x811C;
const ALLOCATE_MEMORY: u32 = 0x100;
/// SCH_CRED_MANUAL_CRED_VALIDATION | SCH_CRED_NO_DEFAULT_CREDS.
const CRED_FLAGS: u32 = 0x18;

/// The probe's shapes: (name, buffer types, with memory of their own,
/// flags).
fn shapes() -> Vec<(&'static str, Vec<u32>, bool, u32)> {
    use buffer::{ALERT, DATA, EMPTY, TOKEN};
    let own = CURL_FLAGS & !ALLOCATE_MEMORY;
    vec![
        ("empty-alloc", vec![EMPTY], false, CURL_FLAGS),
        ("token-alloc", vec![TOKEN], false, CURL_FLAGS),
        ("empty-empty-alloc", vec![EMPTY, EMPTY], false, CURL_FLAGS),
        ("empty-token-alloc", vec![EMPTY, TOKEN], false, CURL_FLAGS),
        ("alert-empty-alloc", vec![ALERT, EMPTY], false, CURL_FLAGS),
        ("token-alert-empty-alloc", vec![TOKEN, ALERT, EMPTY], false, CURL_FLAGS),
        ("data-alloc", vec![DATA], false, CURL_FLAGS),
        ("none-alloc", vec![], false, CURL_FLAGS),
        ("empty-own", vec![EMPTY], true, own),
        ("token-own", vec![TOKEN], true, own),
        ("empty-null-noalloc", vec![EMPTY], false, own),
    ]
}

/// One shape's first call, printed as the probe prints it.
fn run(p: &mut Probe, name: &str, types: &[u32], sized: bool, flags: u32) -> String {
    let memory: Vec<u32> = types.iter().map(|_| if sized { p.room(8192) } else { 0 }).collect();
    let list: Vec<(u32, u32, u32)> = types.iter().zip(&memory).map(|(&kind, &at)| (kind, if sized { 8192 } else { 0 }, at)).collect();
    let output = if types.is_empty() {
        // cBuffers 0, pBuffers NULL.
        let desc = p.desc(&[]);
        let (f, _) = layout(&[F::D, F::D, F::P], p.wide());
        p.m.write_ptr(desc + f[2] as u32, 0).unwrap();
        desc
    } else {
        p.desc(&list)
    };
    let (status, attributes, _) = p.initialize(true, Some("localhost"), flags, 0, output);
    // (The probe's attributes started at 0, `initialize`'s at 0x5555: a
    // failed call's are not compared.)
    let allocated = status & 0x8000_0000 == 0 && attributes & ALLOCATE_MEMORY != 0;
    let mut line = format!("isc {name} status=0x{status:08x} attrs_alloc={}", u32::from(allocated));
    let buffers = if types.is_empty() { Vec::new() } else { p.read_desc(output) };
    for (i, (kind, size, data)) in buffers.into_iter().enumerate() {
        let first = if data != 0 && size != 0 { p.bytes(data, 1)[0] } else { 0 };
        let mem = if data == 0 {
            "null"
        } else if data == memory[i] {
            "own"
        } else {
            "given"
        };
        line += &format!(" [{i}]type={kind} sized={} mem={mem} first=0x{first:02x}", u32::from(size != 0));
        if mem == "given" {
            assert_eq!(p.call("FreeContextBuffer", &[u64::from(data)]), 0);
        }
    }
    line
}

#[test]
fn the_client_hello_goes_where_windows_puts_it() {
    let windows: Vec<&str> = WINDOWS.lines().collect();
    assert_eq!(windows.len(), shapes().len());
    for wide in [true, false] {
        for ((name, types, sized, flags), expected) in shapes().into_iter().zip(&windows) {
            let mut p = Probe::new(wide);
            assert_eq!(p.acquire(false, CRED_FLAGS, 2).0, 0);
            assert_eq!(run(&mut p, name, &types, sized, flags), *expected, "{} bits", if wide { 64 } else { 32 });
        }
    }
}
