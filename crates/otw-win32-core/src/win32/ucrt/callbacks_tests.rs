//! Tests of `bsearch` and `qsort` against the C run-time's probes,
//! comparisons and exchanges.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::tests::Sparse;
use super::*;

#[test]
fn bsearch_probes_as_microsofts_c_runtime() {
    // Microsoft's bsearch.cpp: of 4 elements it looks at the second
    // (the middle's lower neighbour), then halves; a last element is
    // compared once. 1, 2, 2, 3 searched for 2 finds the first 2.
    let probed = |values: &[i32], key: i32| {
        let mut seen = Vec::new();
        let found = bsearch_probes(100, values.len() as u64, 10, |at| {
            seen.push((at - 100) / 10);
            key.cmp(&values[((at - 100) / 10) as usize]) as i32
        });
        (found.map(|at| (at - 100) / 10), seen)
    };
    assert_eq!(probed(&[1, 2, 2, 3], 2), (Some(1), vec![1]));
    assert_eq!(probed(&[1, 2, 2, 3], 3), (Some(3), vec![1, 2, 3]));
    assert_eq!(probed(&[1, 2, 3], 3), (Some(2), vec![1, 2]));
    assert_eq!(probed(&[1, 2, 3], 0), (None, vec![1, 0]));
    assert_eq!(probed(&[5], 5), (Some(0), vec![0]));
    assert_eq!(probed(&[], 5), (None, vec![]));
    // 2, 2, 2, 2, 2: the middle (odd count: index 2) is found.
    assert_eq!(probed(&[2, 2, 2, 2, 2], 2), (Some(2), vec![2]));
}

#[test]
fn bsearch_refuses_what_the_c_runtime_refuses() {
    // No width, no comparison function, or no base for elements: NULL
    // and errno EINVAL, the comparison function never called (the
    // slow path of the machine code, and 32-bit programs).
    let ctx = ApiContext::default();
    let mut m = Sparse::default();
    for args in [[0x100, 0x200, 3, 0, 0x9000], [0x100, 0x200, 3, 4, 0], [0x100, 0, 3, 4, 0x9000]] {
        assert_eq!(call(&ctx, &mut m, "_set_errno", &[0]).unwrap().wide, Some(0));
        assert_eq!(call(&ctx, &mut m, "bsearch", &args).unwrap().wide, Some(0), "{args:x?}");
        let errno = call(&ctx, &mut m, "_errno", &[]).unwrap().wide.unwrap();
        assert_eq!(m.read_u32(errno as u32), Some(EINVAL), "{args:x?}");
    }
}

/// An element's key: its first u32, or its first byte when narrower.
pub(super) fn element_key(element: &[u8], width: usize) -> u32 {
    if width >= 4 {
        u32::from_le_bytes([element[0], element[1], element[2], element[3]])
    } else {
        u32::from(element[0])
    }
}

/// `qsort_steps` over `bytes` (elements of `width` bytes, ordered by
/// `element_key`): the comparisons made, as element indices, and the
/// elements as it leaves them.
pub(super) fn qsort_model(bytes: &[u8], width: usize) -> (Vec<(u64, u64)>, Vec<u8>) {
    const AT: u64 = 0x1000;
    let mut array = bytes.to_vec();
    let mut seen = Vec::new();
    qsort_steps(AT, (bytes.len() / width) as u64, width as u64, |step| match step {
        QsortStep::Compare(a, b) => {
            let (i, j) = (((a - AT) / width as u64) as usize, ((b - AT) / width as u64) as usize);
            seen.push((i as u64, j as u64));
            element_key(&array[i * width..], width).cmp(&element_key(&array[j * width..], width)) as i32
        }
        QsortStep::Swap(a, b) => {
            let (i, j) = ((a - AT) as usize, (b - AT) as usize);
            for k in 0..width {
                array.swap(i + k, j + k);
            }
            0
        }
    });
    (seen, array)
}

/// `count` elements of `width` bytes: a key (from a fixed pseudo-random
/// sequence, below `keys`; or rising or falling by `order`) then the
/// element's index in the bytes left, which tells equal keys apart.
pub(super) fn qsort_input(seed: &mut u64, count: usize, keys: u32, order: u32, width: usize) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(count * width);
    for i in 0..count {
        *seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        let random = ((*seed >> 33) as u32) % keys;
        let key = match order {
            0 => random,
            1 => i as u32 % keys,
            _ => (count - i) as u32 % keys,
        };
        let mut element = vec![0u8; width];
        let key_width = if width >= 4 { 4 } else { 1 };
        element[..key_width].copy_from_slice(&key.to_le_bytes()[..key_width]);
        for (k, byte) in element[key_width..].iter_mut().enumerate() {
            *byte = (i >> (8 * (k % 8))) as u8;
        }
        bytes.extend_from_slice(&element);
    }
    bytes
}

#[test]
fn qsort_matches_the_ucrts_own_qsort_cpp() {
    // The UCRT's qsort.cpp, compiled as it is (with stand-ins for its
    // headers' macros) and run with a comparison function that logs
    // every pair it is shown, printed one line per case below: the
    // count of comparisons, a hash of the pairs in order, and where
    // each element ended (its index before), over 345 cases of 0 to
    // 1,000 elements of 8 bytes, keys all equal, few or all different,
    // at random, rising and falling (#261). qsort_steps prints the same
    // 103,365 bytes; the hash is of those.
    let mut seed = 12345u64;
    let mut text = String::new();
    for n in [0usize, 1, 2, 3, 5, 7, 8, 9, 10, 11, 13, 16, 17, 20, 25, 31, 32, 33, 40, 64, 100, 257, 1000] {
        for m in [1u32, 2, 3, 10, 1_000_000] {
            for order in 0..3 {
                let bytes = qsort_input(&mut seed, n, m, order, 8);
                let (seen, sorted) = qsort_model(&bytes, 8);
                let mut hash = 1469598103934665603u64;
                for (i, j) in &seen {
                    hash = (hash ^ (i * 1000003 + j)).wrapping_mul(1099511628211);
                }
                let tags: Vec<String> = sorted.chunks(8).map(|e| u32::from_le_bytes([e[4], e[5], e[6], e[7]]).to_string()).collect();
                let tags = if tags.is_empty() { String::new() } else { format!(" {}", tags.join(" ")) };
                text += &format!("n={n} m={m} o={order} c={} h={hash:016x}:{tags}\n", seen.len());
            }
        }
    }
    assert!(text.contains("n=8 m=10 o=0 c=28 h=ba9a776340892a6d: 1 4 6 7 3 0 5 2\n"));
    assert_eq!(text.len(), 103_365);
    let fnv = text.bytes().fold(0xcbf2_9ce4_8422_2325u64, |h, b| (h ^ u64::from(b)).wrapping_mul(0x100_0000_01b3));
    assert_eq!(fnv, 0x73ff_c1ae_b7c7_fa18, "the UCRT's qsort.cpp's output");
}

#[test]
fn qsort_refuses_what_the_c_runtime_refuses() {
    // The machine code's slow path, and 32-bit programs: errno EINVAL,
    // nothing compared, nothing moved.
    let ctx = ApiContext::default();
    let mut m = Sparse::default();
    m.write_bytes(0x200, &[3, 0, 0, 0, 1, 0, 0, 0]).unwrap();
    for args in [[0, 2, 4, 0x9000], [0x200, 2, 0, 0x9000], [0x200, 2, 4, 0]] {
        assert_eq!(call(&ctx, &mut m, "_set_errno", &[0]).unwrap().wide, Some(0));
        call(&ctx, &mut m, "qsort", &args).unwrap();
        let errno = call(&ctx, &mut m, "_errno", &[]).unwrap().wide.unwrap();
        assert_eq!(m.read_u32(errno as u32), Some(EINVAL), "{args:x?}");
    }
    assert_eq!(m.read_bytes(0x200, 8).unwrap(), [3, 0, 0, 0, 1, 0, 0, 0]);
}

/// Memory whose guest calls are a comparison function of u32s: records
/// the elements it is shown.
#[derive(Default)]
struct Comparing {
    pub(super) memory: Sparse,
    pub(super) seen: Vec<(u64, u64)>,
    pub(super) functions: Vec<u64>,
}

impl GuestMemory for Comparing {
    fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
        self.memory.read_bytes(va, len)
    }
    fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
        self.memory.write_bytes(va, bytes)
    }
    fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
        self.memory.write_u32(va, value)
    }
    fn ptr_size(&self) -> u32 {
        4
    }
    fn call_guest_at(&mut self, func: u64, args: &[u64]) -> Option<u64> {
        self.functions.push(func);
        self.seen.push((args[0], args[1]));
        let (a, b) = (self.memory.read_u32(args[0] as u32)?, self.memory.read_u32(args[1] as u32)?);
        Some(a.cmp(&b) as i32 as u32 as u64)
    }
}

#[test]
fn the_subsystems_qsort_shows_the_elements_in_place() {
    // A 32-bit program's qsort (and the machine code's slow path) sorts
    // the array where it is, as Microsoft's does: the comparison
    // function is shown pointers into the array, not copies (a program
    // may compare the pointers, or work out an element's index from
    // one), the comparisons are qsort_steps', and equal elements end
    // where Microsoft's leave them. Before, it merge-sorted copies (#261).
    let ctx = ApiContext::default();
    let mut seed = 3u64;
    for count in [2usize, 7, 9, 33, 100] {
        let input = qsort_input(&mut seed, count, 4, 0, 8);
        let (expected_seen, expected) = qsort_model(&input, 8);
        let mut m = Comparing::default();
        m.write_bytes(0x4000, &input).unwrap();
        call(&ctx, &mut m, "qsort", &[0x4000, count as u64, 8, 0x1_2345_6780]).unwrap();
        assert_eq!(m.read_bytes(0x4000, input.len()).unwrap(), expected, "count {count}");
        let seen: Vec<(u64, u64)> = m.seen.iter().map(|&(a, b)| ((a - 0x4000) / 8, (b - 0x4000) / 8)).collect();
        assert_eq!(seen, expected_seen, "count {count}");
        // The comparison function's whole address (an ARM64 program's
        // may be above 4 GiB).
        assert!(m.functions.iter().all(|&f| f == 0x1_2345_6780));
    }
}
