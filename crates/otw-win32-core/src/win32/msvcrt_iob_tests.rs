//! 32-bit MSVCRT's `__iob_func` (#2229): programs built against MSVCRT's
//! own headers reach stdout as `&__iob_func()[1]`; without it every such
//! 32-bit program stopped at its first output.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::*;

#[derive(Default)]
struct Sparse(std::collections::BTreeMap<u32, u8>);
impl GuestMemory for Sparse {
    fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
        Some((0..len as u32).map(|i| self.0.get(&(va + i)).copied().unwrap_or(0)).collect())
    }
    fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
        for (i, &b) in bytes.iter().enumerate() {
            self.0.insert(va + i as u32, b);
        }
        Some(())
    }
    fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
        self.write_bytes(va, &value.to_le_bytes())
    }
    fn ptr_size(&self) -> u32 {
        4
    }
}

/// vprintf and its kin, the `va_list` printf functions to a stream: the
/// list's values formatted into the stream, the count written given back.
#[test]
fn vfprintf_writes_a_lists_values_to_the_stream() {
    for name in ["vprintf", "vwprintf"] {
        assert_eq!(arg_count(name), Some(2), "{name}");
    }
    for name in ["vfprintf", "vfwprintf"] {
        assert_eq!(arg_count(name), Some(3), "{name}");
    }
    let drive = crate::win32::crt::TestDir::drive("msvcrt32-vfprintf");
    let ctx = ApiContext::default();
    let mut m = Sparse::default();
    let call = |m: &mut Sparse, name: &str, args: &[u32]| super::call(&ctx, m, &ImportName::ByName(name.into()), args).unwrap();
    m.write_bytes(0x1000, b"C:\\V.TXT\0").unwrap();
    m.write_bytes(0x1100, b"w\0").unwrap();
    m.write_bytes(0x1200, b"%s-%d|\0").unwrap();
    m.write_bytes(0x1300, b"abc\0").unwrap();
    m.write_bytes(0x1400, &[0x25, 0, 0x6C, 0, 0x73, 0, 0x21, 0, 0, 0]).unwrap(); // L"%ls!"
    m.write_bytes(0x1500, &[0x78, 0, 0x79, 0, 0, 0]).unwrap(); // L"xy"
    m.write_u32(0x2000, 0x1300).unwrap();
    m.write_u32(0x2004, 42).unwrap();
    m.write_u32(0x2100, 0x1500).unwrap();
    let file = call(&mut m, "fopen", &[0x1000, 0x1100]).value;
    assert_ne!(file, 0);
    let first = call(&mut m, "vfprintf", &[file, 0x1200, 0x2000]);
    assert_eq!((first.value, first.arg_count), (7, 0), "count, cdecl");
    assert_eq!(call(&mut m, "vfwprintf", &[file, 0x1400, 0x2100]).value, 3);
    assert_eq!(call(&mut m, "fclose", &[file]).value, 0);
    assert_eq!(std::fs::read(drive.join("V.TXT")).unwrap(), b"abc-42|xy!");
}

#[test]
fn iob_func_is_the_array_of_the_three_standard_streams_of_32_bytes() {
    assert_eq!(arg_count("__iob_func"), Some(0));
    let ctx = ApiContext::default();
    let mut m = Sparse::default();
    let call = |m: &mut Sparse, name: &str, args: &[u32]| super::call(&ctx, m, &ImportName::ByName(name.into()), args).unwrap();
    let iob = call(&mut m, "__iob_func", &[]);
    assert_eq!(iob.arg_count, 0, "cdecl");
    assert_ne!(iob.value, 0);
    assert_eq!(call(&mut m, "__iob_func", &[]).value, iob.value, "one array");
    for index in 0..3u32 {
        let file = iob.value + 32 * index;
        assert_eq!(m.read_u32(file + 0x10), Some(index), "_file");
        assert_eq!(call(&mut m, "_fileno", &[file]).value, index);
    }
}
