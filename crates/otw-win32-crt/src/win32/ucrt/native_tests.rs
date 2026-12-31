//! Tests of the native x64 leaves, run on the host's CPU.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::callbacks_tests::{element_key, qsort_input, qsort_model};
use super::*;

/// Run a native leaf on this CPU (x64 calling convention).
#[cfg(all(feature = "std", target_arch = "x86_64", target_os = "linux"))]
fn native_call(name: &str, a: u64, b: u64, c: u64) -> u64 {
    let code = native_x64(name).unwrap();
    // SAFETY: a fresh page, written then made executable, called with
    // the x64 Windows convention the code is written for.
    unsafe {
        let page = libc::mmap(core::ptr::null_mut(), 4096, libc::PROT_READ | libc::PROT_WRITE, libc::MAP_PRIVATE | libc::MAP_ANONYMOUS, -1, 0);
        assert_ne!(page, libc::MAP_FAILED);
        core::ptr::copy_nonoverlapping(code.as_ptr(), page as *mut u8, code.len());
        assert_eq!(libc::mprotect(page, 4096, libc::PROT_READ | libc::PROT_EXEC), 0);
        let function: extern "win64" fn(u64, u64, u64) -> u64 = core::mem::transmute(page);
        let result = function(a, b, c);
        libc::munmap(page, 4096);
        result
    }
}

#[test]
#[cfg(all(feature = "std", target_arch = "x86_64", target_os = "linux"))]
fn native_memory_functions() {
    let mut buffer: Vec<u8> = (0..64).collect();
    let base = buffer.as_mut_ptr() as u64;
    // memcpy, no overlap.
    assert_eq!(native_call("memcpy", base + 32, base, 8), base + 32);
    assert_eq!(&buffer[32..40], &[0, 1, 2, 3, 4, 5, 6, 7]);
    // memmove forwards over itself (destination before the source).
    let mut buffer: Vec<u8> = (0..64).collect();
    let base = buffer.as_mut_ptr() as u64;
    native_call("memmove", base, base + 4, 8);
    assert_eq!(&buffer[0..8], &[4, 5, 6, 7, 8, 9, 10, 11]);
    // memmove backwards (destination inside the source).
    let mut buffer: Vec<u8> = (0..64).collect();
    let base = buffer.as_mut_ptr() as u64;
    native_call("memmove", base + 4, base, 8);
    assert_eq!(&buffer[4..12], &[0, 1, 2, 3, 4, 5, 6, 7]);
    assert_eq!(&buffer[0..4], &[0, 1, 2, 3]);
    // memset.
    let mut buffer = vec![0u8; 16];
    let base = buffer.as_mut_ptr() as u64;
    assert_eq!(native_call("memset", base + 2, 0x1AB, 5), base + 2);
    assert_eq!(&buffer[0..8], &[0, 0, 0xAB, 0xAB, 0xAB, 0xAB, 0xAB, 0]);
    // memcmp: the sign of the first difference, 0 for equal or none.
    let a = b"abcdef".to_vec();
    let b = b"abcxef".to_vec();
    let (pa, pb) = (a.as_ptr() as u64, b.as_ptr() as u64);
    assert_eq!(native_call("memcmp", pa, pb, 6) as i32, i32::from(b'd') - i32::from(b'x'));
    assert_eq!(native_call("memcmp", pb, pa, 6) as i32, i32::from(b'x') - i32::from(b'd'));
    assert_eq!(native_call("memcmp", pa, pb, 3) as i32, 0);
    assert_eq!(native_call("memcmp", pa, pb, 0) as i32, 0);
    // Zero bytes: nothing moves.
    assert_eq!(native_call("memcpy", base, base + 8, 0), base);
}

#[test]
#[cfg(all(feature = "std", target_arch = "x86_64", target_os = "linux"))]
fn native_stricmp_folds_ascii_letters_only() {
    // _stricmp runs in the program as machine code, not as a system
    // call that takes the process's lock (VLC: 3,500 calls in 5 s,
    // #220). It compares as strcmp with A-Z read as a-z.
    let cmp = |name: &str, a: &[u8], b: &[u8]| {
        let (a, b) = ([a, b"\0"].concat(), [b, b"\0"].concat());
        (native_call(name, a.as_ptr() as u64, b.as_ptr() as u64, 0) as i32).signum()
    };
    for name in ["_stricmp", "_strcmpi"] {
        assert_eq!(cmp(name, b"Hello", b"hELLO"), 0, "{name}");
        assert_eq!(cmp(name, b"", b""), 0);
        assert_eq!(cmp(name, b"abc", b"ABD"), -1);
        assert_eq!(cmp(name, b"ABD", b"abc"), 1);
        assert_eq!(cmp(name, b"ab", b"ABC"), -1, "a prefix first");
        assert_eq!(cmp(name, b"ABC", b"ab"), 1);
        // '_' (0x5F) sorts after letters, as lower case ones are
        // compared: "a_" > "aZ".
        assert_eq!(cmp(name, b"a_", b"aZ"), -1, "Z is z (0x7A), above _");
        assert_eq!(cmp(name, b"@", b"`"), -1, "the characters next to A-Z are not folded");
        assert_eq!(cmp(name, b"[", b"{"), -1);
        assert_eq!(cmp(name, b"\xC9", b"\xE9"), -1, "only ASCII folds (the C locale)");
    }
    // The difference of the folded bytes, as the C library gives it.
    let (a, b) = (b"vlc\0", b"VLD\0");
    assert_eq!(native_call("_stricmp", a.as_ptr() as u64, b.as_ptr() as u64, 0) as i32, -1);
}

#[test]
#[cfg(all(feature = "std", target_arch = "x86_64", target_os = "linux"))]
fn native_strchr_finds_the_byte_or_the_terminator() {
    // strchr runs in the program as machine code (VLC: ~7,500 calls in
    // 5 s, each a system call with the process's lock, #256).
    let text = b"a:b/c:\xE9d\0after".to_vec();
    let at = text.as_ptr() as u64;
    let find = |c: u64| native_call("strchr", at, c, 0);
    assert_eq!(find(u64::from(b':')), at + 1, "the first of two");
    assert_eq!(find(u64::from(b'a')), at, "the first byte");
    assert_eq!(find(u64::from(b'd')), at + 7);
    assert_eq!(find(u64::from(b'@')), 0, "none: NULL");
    assert_eq!(find(0), at + 8, "0 finds the terminator");
    assert_eq!(find(u64::from(b'f')), 0, "nothing past the terminator is looked at");
    // c is converted to char: only its low byte counts, and a byte
    // above 0x7F (a negative char) is found too.
    assert_eq!(find(0x100 | u64::from(b'/')), at + 3);
    assert_eq!(find(0xFFFF_FFE9), at + 6, "(char)0xE9 given as -23");
    let empty = b"\0".to_vec();
    assert_eq!(native_call("strchr", empty.as_ptr() as u64, u64::from(b'x'), 0), 0);
    assert_eq!(native_call("strchr", empty.as_ptr() as u64, 0, 0), empty.as_ptr() as u64);
}

/// The elements bsearch's comparison function was shown, in order
/// (`native_bsearch_probes_as_the_c_runtime`).
#[cfg(all(feature = "std", target_arch = "x86_64", target_os = "linux"))]
static PROBES: std::sync::Mutex<Vec<u64>> = std::sync::Mutex::new(Vec::new());

/// A comparison function as a program gives bsearch (compiled code
/// that uses the registers the x64 convention lets it): the key and
/// the element are u32s.
#[cfg(all(feature = "std", target_arch = "x86_64", target_os = "linux"))]
extern "win64" fn compare_u32(key: *const u32, element: *const u32) -> i32 {
    PROBES.lock().unwrap().push(element as u64);
    // SAFETY: the test's key and array.
    let (key, element) = unsafe { (*key, *element) };
    key.cmp(&element) as i32
}

/// Run bsearch's machine code on this CPU, its slow path a stub that
/// returns 0x5105 (the system call it would make).
#[cfg(all(feature = "std", target_arch = "x86_64", target_os = "linux"))]
fn native_bsearch(key: u64, base: u64, count: u64, width: u64, compare: u64) -> u64 {
    let native = crate::kernel::syscall::Native { code: native_x64("bsearch").unwrap(), slow: native_x64_slow("bsearch") };
    // SAFETY: a fresh page, written then made executable, called with
    // the x64 Windows convention the code is written for.
    unsafe {
        let page = libc::mmap(core::ptr::null_mut(), 4096, libc::PROT_READ | libc::PROT_WRITE, libc::MAP_PRIVATE | libc::MAP_ANONYMOUS, -1, 0);
        assert_ne!(page, libc::MAP_FAILED);
        let at = page as u64;
        let slow = [0xB8, 0x05, 0x51, 0x00, 0x00, 0xC3]; // mov eax, 0x5105; ret
        let code = crate::kernel::syscall::placed(native, at, at + 0x800);
        core::ptr::copy_nonoverlapping(code.as_ptr(), page as *mut u8, code.len());
        core::ptr::copy_nonoverlapping(slow.as_ptr(), (page as *mut u8).add(0x800), slow.len());
        assert_eq!(libc::mprotect(page, 4096, libc::PROT_READ | libc::PROT_EXEC), 0);
        let function: extern "win64" fn(u64, u64, u64, u64, u64) -> u64 = core::mem::transmute(page);
        let result = function(key, base, count, width, compare);
        libc::munmap(page, 4096);
        result
    }
}

#[test]
#[cfg(all(feature = "std", target_arch = "x86_64", target_os = "linux"))]
fn native_bsearch_probes_as_the_c_runtime() {
    // bsearch runs in the program as machine code that calls the
    // program's comparison function itself: before, the subsystem
    // called it back with the process's lock held for the whole search
    // (VLC: ~3,500 searches in 5 s, #256). It shows the comparison
    // function the same elements, in the same order, as Microsoft's C
    // runtime (`bsearch_probes`): which of equal elements is found
    // depends on it.
    let compare = compare_u32 as usize as u64;
    for count in 0..40u64 {
        // Sorted, with runs of equal values (each value twice or thrice).
        let array: Vec<u32> = (0..count as u32).map(|i| i * 2 / 5).collect();
        let base = array.as_ptr() as u64;
        for key in 0..=(count as u32 / 2 + 1) {
            let key_cell = key;
            let key_at = &key_cell as *const u32 as u64;
            let expected_probes = std::cell::RefCell::new(Vec::new());
            let expected = bsearch_probes(base, count, 4, |element| {
                expected_probes.borrow_mut().push(element);
                let value = array[((element - base) / 4) as usize];
                key.cmp(&value) as i32
            });
            PROBES.lock().unwrap().clear();
            let found = native_bsearch(key_at, base, count, 4, compare);
            assert_eq!(found, expected.unwrap_or(0), "count {count}, key {key}");
            assert_eq!(*PROBES.lock().unwrap(), expected_probes.into_inner(), "count {count}, key {key}");
            if let Some(at) = expected {
                assert_eq!(array[((at - base) / 4) as usize], key);
            } else {
                assert!(!array.contains(&key));
            }
        }
    }
    // Wide elements (a struct of 24 bytes keyed by its first u32).
    let array: Vec<[u32; 6]> = (0..9).map(|i| [i * 10, 0xAAAA, 0, 0, 0, 0xBBBB]).collect();
    let base = array.as_ptr() as u64;
    let key = 70u32;
    assert_eq!(native_bsearch(&key as *const u32 as u64, base, 9, 24, compare), base + 7 * 24);
    let key = 71u32;
    assert_eq!(native_bsearch(&key as *const u32 as u64, base, 9, 24, compare), 0);
    // What the C runtime refuses goes to the system call (errno
    // EINVAL there); no element is compared.
    PROBES.lock().unwrap().clear();
    let key_at = &key as *const u32 as u64;
    assert_eq!(native_bsearch(key_at, base, 9, 0, compare), 0x5105, "no width");
    assert_eq!(native_bsearch(key_at, base, 9, 24, 0), 0x5105, "no comparison function");
    assert_eq!(native_bsearch(key_at, 0, 9, 24, compare), 0x5105, "no base for 9 elements");
    assert!(PROBES.lock().unwrap().is_empty());
    // No base and no elements: nothing found, nothing compared.
    assert_eq!(native_bsearch(key_at, 0, 0, 24, compare), 0);
    assert_eq!(native_bsearch(key_at, base, 0, 24, compare), 0);
    assert!(PROBES.lock().unwrap().is_empty());
}

/// The element pairs qsort's comparison function was shown, in order
/// (`native_qsort_compares_and_exchanges_as_the_c_runtime`), each test
/// thread its own (the comparison function runs on the test's thread).
#[cfg(all(feature = "std", target_arch = "x86_64", target_os = "linux"))]
fn qsort_seen<R>(f: impl FnOnce(&mut Vec<(u64, u64)>) -> R) -> R {
    std::thread_local! {
        static SEEN: core::cell::RefCell<Vec<(u64, u64)>> = const { core::cell::RefCell::new(Vec::new()) };
    }
    SEEN.with_borrow_mut(f)
}

/// Comparison functions as a program gives qsort: by the elements'
/// first u32, or their first byte.
#[cfg(all(feature = "std", target_arch = "x86_64", target_os = "linux"))]
extern "win64" fn compare_first_u32(a: *const u32, b: *const u32) -> i32 {
    qsort_seen(|seen| seen.push((a as u64, b as u64)));
    // SAFETY: elements of the test's array (unaligned for odd widths).
    let (a, b) = unsafe { (a.read_unaligned(), b.read_unaligned()) };
    a.cmp(&b) as i32
}

#[cfg(all(feature = "std", target_arch = "x86_64", target_os = "linux"))]
extern "win64" fn compare_first_byte(a: *const u8, b: *const u8) -> i32 {
    qsort_seen(|seen| seen.push((a as u64, b as u64)));
    // SAFETY: elements of the test's array.
    let (a, b) = unsafe { (*a, *b) };
    a.cmp(&b) as i32
}

/// Run qsort's machine code on this CPU, its slow path a stub that
/// returns 0x5105 (the system call it would make).
#[cfg(all(feature = "std", target_arch = "x86_64", target_os = "linux"))]
fn native_qsort(base: u64, count: u64, width: u64, compare: u64) -> u64 {
    let native = crate::kernel::syscall::Native { code: native_x64("qsort").unwrap(), slow: native_x64_slow("qsort") };
    // SAFETY: a fresh page, written then made executable, called with
    // the x64 Windows convention the code is written for.
    unsafe {
        let page = libc::mmap(core::ptr::null_mut(), 4096, libc::PROT_READ | libc::PROT_WRITE, libc::MAP_PRIVATE | libc::MAP_ANONYMOUS, -1, 0);
        assert_ne!(page, libc::MAP_FAILED);
        let at = page as u64;
        let slow = [0xB8, 0x05, 0x51, 0x00, 0x00, 0xC3]; // mov eax, 0x5105; ret
        let code = crate::kernel::syscall::placed(native, at, at + 0x800);
        assert!(code.len() < 0x800);
        core::ptr::copy_nonoverlapping(code.as_ptr(), page as *mut u8, code.len());
        core::ptr::copy_nonoverlapping(slow.as_ptr(), (page as *mut u8).add(0x800), slow.len());
        assert_eq!(libc::mprotect(page, 4096, libc::PROT_READ | libc::PROT_EXEC), 0);
        let function: extern "win64" fn(u64, u64, u64, u64) -> u64 = core::mem::transmute(page);
        let result = function(base, count, width, compare);
        libc::munmap(page, 4096);
        result
    }
}

#[test]
#[cfg(all(feature = "std", target_arch = "x86_64", target_os = "linux"))]
fn native_qsort_compares_and_exchanges_as_the_c_runtime() {
    // qsort runs in the program as machine code that calls the
    // program's comparison function itself, with pointers to the
    // elements where they are (#261). It makes the same comparisons, in
    // the same order, and leaves equal elements in the same places, as
    // Microsoft's C runtime (`qsort_steps`): elements of each width,
    // keys all equal, few, or all different, at random, rising and
    // falling; the bytes after the key tell equal elements apart.
    let mut seed = 7u64;
    let mut cases = 0;
    for width in [1usize, 3, 4, 8, 12, 24] {
        let compare = if width >= 4 { compare_first_u32 as usize as u64 } else { compare_first_byte as usize as u64 };
        for count in (0..=40).chain([63, 64, 65, 100, 257, 1000]) {
            for keys in [1u32, 2, 3, 10, 200] {
                for order in 0..3 {
                    let input = qsort_input(&mut seed, count, keys, order, width);
                    let (expected_seen, expected) = qsort_model(&input, width);
                    let mut array = input.clone();
                    let base = array.as_mut_ptr() as u64;
                    qsort_seen(Vec::clear);
                    native_qsort(base, count as u64, width as u64, compare);
                    let seen: Vec<(u64, u64)> = qsort_seen(|seen| seen.clone())
                        .into_iter()
                        .map(|(a, b)| {
                            assert!((a - base) % width as u64 == 0 && (b - base) % width as u64 == 0, "elements in place");
                            ((a - base) / width as u64, (b - base) / width as u64)
                        })
                        .collect();
                    let what = format!("width {width}, count {count}, keys {keys}, order {order}");
                    assert_eq!(seen, expected_seen, "{what}");
                    assert_eq!(array, expected, "{what}");
                    let sorted: Vec<u32> = array.chunks(width).map(|e| element_key(e, width)).collect();
                    assert!(sorted.windows(2).all(|w| w[0] <= w[1]), "{what}");
                    cases += 1;
                }
            }
        }
    }
    assert!(cases > 1000);
}

#[test]
#[cfg(all(feature = "std", target_arch = "x86_64", target_os = "linux"))]
fn native_qsort_refuses_what_the_c_runtime_refuses() {
    // No base for elements, no width, no comparison function: the
    // system call (errno EINVAL there), nothing compared. Fewer than two
    // elements: nothing to do, a NULL base included.
    let mut array = [3u32, 1, 2];
    let base = array.as_mut_ptr() as u64;
    let compare = compare_first_u32 as usize as u64;
    qsort_seen(Vec::clear);
    assert_eq!(native_qsort(0, 3, 4, compare), 0x5105, "no base for 3 elements");
    assert_eq!(native_qsort(base, 3, 0, compare), 0x5105, "no width");
    assert_eq!(native_qsort(base, 3, 4, 0), 0x5105, "no comparison function");
    assert_eq!(native_qsort(base, 0, 0, compare), 0x5105, "no width, even for nothing");
    native_qsort(0, 0, 4, compare);
    native_qsort(base, 1, 4, compare);
    assert!(qsort_seen(|seen| seen.is_empty()));
    assert_eq!(array, [3, 1, 2]);
    native_qsort(base, 3, 4, compare);
    assert_eq!(array, [1, 2, 3]);
}
