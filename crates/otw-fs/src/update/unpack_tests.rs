//! The boot stub's decoder against what Python's lzma module made
//! (`scripts/pack-kernel.py --test-vectors crates/otw-fs/src/update/testdata`),
//! and against damaged streams.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

const KERNEL: &[u8] = include_bytes!("testdata/kernel-x64.bin");
const KERNEL_SECTION: &[u8] = include_bytes!("testdata/kernel-x64.section");

fn unpacked(section: &[u8]) -> Result<Vec<u8>, Error> {
    let mut out = vec![0u8; Header::parse(section).ok_or(Error::Header)?.size as usize];
    unpack(section, &mut out).map(|()| out)
}

/// Bytes like a program's: runs, repeats near and far, noise (as
/// pack-kernel.py's `sample`).
fn sample(len: usize) -> Vec<u8> {
    let mut state = 0x1234_5678u32;
    let mut out = Vec::with_capacity(len);
    while out.len() < len {
        state = state.wrapping_mul(1_103_515_245).wrapping_add(12345);
        match state >> 29 {
            0 => out.extend(core::iter::repeat_n((state >> 8) as u8, (state >> 16) as usize % 40)),
            1 | 2 if out.len() > 300 => {
                let back = 1 + (state >> 4) as usize % out.len().min(40_000);
                for _ in 0..(3 + (state >> 20) as usize % 200) {
                    out.push(out[out.len() - back]);
                }
            }
            _ => out.extend_from_slice(&state.to_le_bytes()),
        }
    }
    out.truncate(len);
    out
}

#[test]
fn what_python_s_lzma_makes_unpacks_back() {
    for (what, section, data) in [
        ("sample", &include_bytes!("testdata/sample-100000.section")[..], sample(100_000)),
        ("lc 0, lp 4, pb 4", include_bytes!("testdata/sample-5000-lc0-lp4-pb4.section"), sample(5000)),
        ("lc 4, lp 0, pb 0", include_bytes!("testdata/sample-5000-lc4-lp0-pb0.section"), sample(5000)),
        ("zeros", include_bytes!("testdata/zeros-200000.section"), vec![0; 200_000]),
        ("nothing", include_bytes!("testdata/empty.section"), Vec::new()),
        ("an ARM64 kernel", include_bytes!("testdata/kernel-arm64.section"), include_bytes!("testdata/kernel-arm64.bin").to_vec()),
    ] {
        assert!(!Header::parse(section).unwrap().x86, "{what}");
        assert!(unpacked(section).as_deref() == Ok(&data[..]), "{what}");
    }
}

#[test]
fn an_x86_kernel_s_branch_filter_is_undone() {
    assert!(Header::parse(KERNEL_SECTION).unwrap().x86);
    assert!(unpacked(KERNEL_SECTION).as_deref() == Ok(KERNEL));
    // By itself: a call at 0x10 of 0x115 is relative again, one whose
    // operand's top byte is no sign was never changed.
    let mut code = [0x90u8; 0x20];
    code[0x10..0x15].copy_from_slice(&[0xE8, 0x15, 0x01, 0, 0]);
    code[0x18..0x1D].copy_from_slice(&[0xE9, 0x15, 0x01, 0, 0x12]);
    undo_x86(&mut code);
    assert_eq!(code[0x10..0x15], [0xE8, 0x00, 0x01, 0, 0]);
    assert_eq!(code[0x18..0x1D], [0xE9, 0x15, 0x01, 0, 0x12]);
    // Too short for an instruction: left alone.
    let mut short = [0xE8, 1, 0, 0];
    undo_x86(&mut short);
    assert_eq!(short, [0xE8, 1, 0, 0]);
}

#[test]
fn a_section_cut_anywhere_is_refused() {
    for len in 0..KERNEL_SECTION.len() {
        assert_eq!(unpacked(&KERNEL_SECTION[..len]), Err(Error::Header), "{len}");
        // And when its header says it is that long.
        if let Some(stream) = len.checked_sub(HEADER) {
            let mut cut = KERNEL_SECTION[..len].to_vec();
            cut[12..16].copy_from_slice(&(stream as u32).to_le_bytes());
            // (Cut inside its last symbol, the zeros read past the end can
            // make that another symbol, and a wrong one.)
            let error = unpacked(&cut).unwrap_err();
            assert!(error == Error::Truncated || error == Error::Invalid && len + 10 > KERNEL_SECTION.len(), "{len}: {error:?}");
        }
    }
}

#[test]
fn a_flipped_bit_anywhere_is_refused() {
    for i in 0..KERNEL_SECTION.len() {
        let mut bad = KERNEL_SECTION.to_vec();
        bad[i] ^= 1 << (i % 8);
        let mut out = vec![0u8; KERNEL.len()];
        assert!(unpack(&bad, &mut out).is_err(), "byte {i}");
    }
}

#[test]
fn noise_ends_with_an_error() {
    // Whatever follows a stream's first byte, each symbol writes or ends.
    let noise = sample(20_000);
    let mut out = vec![0u8; 100_000];
    for start in 0..200 {
        let mut stream = noise[start * 50..].to_vec();
        stream[0] = 0;
        for properties in [0, 0x5D, 4 * 45 + 4 * 9] {
            assert!(lzma(&stream, Properties::parse(properties).unwrap(), &mut out).is_err(), "{start}");
        }
    }
}

#[test]
fn each_way_a_stream_is_wrong_has_its_error() {
    let header = Header::parse(KERNEL_SECTION).unwrap();
    let stream = &KERNEL_SECTION[HEADER..];
    let mut small = vec![0u8; KERNEL.len() - 1];
    assert_eq!(lzma(stream, header.properties, &mut small), Err(Error::TooLong));
    assert_eq!(lzma(&[], header.properties, &mut small), Err(Error::Truncated));
    assert_eq!(lzma(&[1, 0, 0, 0, 0, 0], header.properties, &mut small), Err(Error::Invalid), "the first byte is 0");
    let mut longer = stream.to_vec();
    longer.push(0);
    let mut out = vec![0u8; KERNEL.len()];
    assert_eq!(lzma(&longer, header.properties, &mut out), Err(Error::Invalid), "bytes after the end marker");
    // A header that promises a byte more, and a kernel that is another.
    let mut bad = KERNEL_SECTION.to_vec();
    bad[8..12].copy_from_slice(&(header.size + 1).to_le_bytes());
    assert_eq!(unpacked(&bad), Err(Error::TooShort));
    let mut bad = KERNEL_SECTION.to_vec();
    bad[16] ^= 1;
    assert_eq!(unpacked(&bad), Err(Error::Checksum));
    // A buffer that is not the kernel's size.
    assert_eq!(unpack(KERNEL_SECTION, &mut small), Err(Error::Header));
}

#[test]
fn headers_are_read_and_unknown_ones_refused() {
    let header = Header::parse(KERNEL_SECTION).unwrap();
    assert_eq!((header.size as usize, header.packed as usize), (KERNEL.len(), KERNEL_SECTION.len() - HEADER));
    assert_eq!((header.adler32, header.properties), (adler32(KERNEL), Properties { lc: 3, lp: 0, pb: 2 }));
    // A deflated kernel's (before #2605), a filter and flags not known,
    // properties with lc + lp over 4 (lc 4, lp 1) and past the last.
    for (at, value) in [(7, b'1'), (21, 2), (22, 1), (23, 1), (20, 13), (20, 225)] {
        let mut bad = KERNEL_SECTION.to_vec();
        bad[at] = value;
        assert_eq!(Header::parse(&bad), None, "byte {at}");
    }
}

#[test]
fn adler32_is_rfc_1950_s() {
    assert_eq!(adler32(b""), 1);
    assert_eq!(adler32(b"Wikipedia"), 0x11E6_0398);
    assert_eq!(adler32(&[0xFF; 100_000]), {
        let (mut a, mut b) = (1u64, 0u64);
        for _ in 0..100_000 {
            a = (a + 0xFF) % 65521;
            b = (b + a) % 65521;
        }
        (b << 16 | a) as u32
    });
}
