//! XPRESS both ways, and what Windows' Compress made (nana2588.cpp's
//! `compress1` with COMPRESS_RAW, run 52407262925).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

const TEXT: &[u8] = b"The quick brown fox jumps over the lazy dog. The quick brown dog jumps over the lazy fox. ";

fn hex(text: &str) -> Vec<u8> {
    let digits: Vec<u32> = text.chars().filter_map(|c| c.to_digit(16)).collect();
    digits.chunks(2).map(|pair| (pair[0] << 4 | pair[1]) as u8).collect()
}

/// Bytes with matches of every kind: short and long, near and far.
fn mixed(size: usize) -> Vec<u8> {
    let mut seed = 2588u32;
    let mut out: Vec<u8> = Vec::new();
    while out.len() < size {
        seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12345);
        let (kind, some) = (seed >> 28, (seed >> 12 & 0xFFF) as usize);
        match kind {
            0 => out.extend(core::iter::repeat_n(b'-', some * 8)),
            1..=6 if out.len() > some => {
                let from = out.len() - some - 1;
                for i in from..from + some / 8 + 3 {
                    out.push(out[i.min(out.len() - 1)]);
                }
            }
            7..=9 => out.extend(&TEXT[some % 40..some % 40 + 20]),
            _ => out.push(some as u8),
        }
    }
    out.truncate(size);
    out
}

#[test]
fn what_is_packed_unpacks_to_the_same() {
    let runs = [0usize, 1, 2, 3, 24, 1000, 70_000, 200_000];
    let mut inputs: Vec<Vec<u8>> = runs.iter().map(|&n| vec![b'x'; n]).collect();
    inputs.extend([1, 31, 32, 33, 90, 5000, 65_535, 65_536, 65_537, 300_000].map(mixed));
    inputs.push(TEXT.to_vec());
    for data in inputs {
        let n = data.len();
        assert!(unpack(&pack(&data), n) == Ok(data.clone()), "plain, {n} bytes");
        assert!(unpack_huffman(&pack_huffman(&data), n) == Ok(data), "Huffman, {n} bytes");
    }
}

#[test]
fn what_repeats_packs_small() {
    // Words in no order (long runs take next to nothing in either).
    let words: Vec<&[u8]> = TEXT.split_inclusive(|&byte| byte == b' ').collect();
    let mut seed = 2588u32;
    let mut data: Vec<u8> = Vec::new();
    while data.len() < 60_000 {
        seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12345);
        data.extend(words[(seed >> 16) as usize % words.len()]);
    }
    let (plain, huffman) = (pack(&data).len(), pack_huffman(&data).len());
    assert!(plain < data.len() / 2 && huffman < plain, "{} bytes in {plain} and {huffman}", data.len());
    // (As Windows', byte for byte.)
    assert_eq!(pack(&[0; 1000]), hex("ffffff7f0007000fffe403"));
}

#[test]
fn what_windows_packed_unpacks() {
    let text = hex(
        "0000000054686520717569636b2062726f776e20666f78206a756d7073206f76\
         6572207400001080f0006c617a7920646f672e20670106646f67206a756d7073\
         206f76657220746865206cffff7f00617a7920666f782e20",
    );
    assert_eq!(unpack(&text, TEXT.len()).as_deref(), Ok(TEXT));
    assert_eq!(unpack(&hex("ffffff7f0007000fffe403"), 1000), Ok(vec![0; 1000]));
    assert_eq!(unpack(&hex("ffffff7f7807000fff00006c110100"), 70_000), Ok(vec![b'x'; 70_000]));
}

#[test]
fn damaged_data_is_an_error_and_no_more() {
    let data = mixed(3000);
    for (packed, unpack) in [(pack(&data), unpack as fn(&[u8], usize) -> _), (pack_huffman(&data), unpack_huffman)] {
        assert_eq!(unpack(&packed[..packed.len() / 2], data.len()), Err(Corrupt), "cut");
        assert_eq!(unpack(&[], 1), Err(Corrupt));
        // (Any answer but a panic, or more than was asked for.)
        for at in 0..packed.len() {
            let mut packed = packed.clone();
            packed[at] ^= 0xFF;
            if let Ok(out) = unpack(&packed, data.len()) {
                assert_eq!(out.len(), data.len());
            }
        }
    }
    // A match before the first byte.
    assert_eq!(unpack(&hex("ffffffff0000"), 3), Err(Corrupt));
}
