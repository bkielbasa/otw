//! Tests of STATSTG's layout.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::*;

#[test]
fn stat_lays_statstg_out_for_the_pointer_size() {
    // A 64-bit program's STATSTG has its type at 8 and cbSize at 16
    // (OLEPIC.EXE read a stream's size as 0 before, #648).
    for (ptr, kind, size, clsid, length) in [(4u32, 4usize, 8usize, 48usize, 72usize), (8, 8, 16, 56, 80)] {
        let ctx = ApiContext::default();
        let mut m = crate::win32::nt6::testing::Sparse::new(ptr);
        m.write_bytes(0x1000, &[0xEE; 96]).unwrap();
        write_stat(&ctx, &mut m, 0x1000, &Stat { kind: 2, size: 0x1234, clsid: [7; 16], ..Stat::default() }, 1);
        let b = m.read_bytes(0x1000, 96).unwrap();
        assert_eq!(u32::from_le_bytes(b[kind..kind + 4].try_into().unwrap()), 2, "{ptr}: type");
        assert_eq!(u64::from_le_bytes(b[size..size + 8].try_into().unwrap()), 0x1234, "{ptr}: cbSize");
        assert_eq!(&b[clsid..clsid + 16], [7; 16], "{ptr}: clsid");
        assert_eq!((b[length - 1], b[length]), (0, 0xEE), "{ptr}: its length");
    }
}
