//! LdrFindResource_U and LdrAccessResource (#2255) of a loaded module, as
//! Windows answered `ntdll2255 obj`: the version resource by its
//! language, by any, by one it has not, a name and a type it has not.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::win32::GuestMemoryAt;

#[test]
fn a_resource_is_found_by_type_name_and_language() {
    both("ldr2255", |p| {
        file("C:\\w\\version.dll", &dll(p.wide, &[(K::I(16), K::I(1), 0x409, b"version".to_vec())]));
        let base = module(p, "C:\\w\\version.dll");
        let ptr = u64::from(p.m.ptr_size());
        let (ids, out) = (u64::from(BUFFER), u64::from(BUFFER) + 0x40);
        let mut find = |p: &mut Proc, id: [u64; 3], level: u64| {
            for (index, value) in id.into_iter().enumerate() {
                p.m.write_ptr_at(ids + index as u64 * ptr, value).unwrap();
            }
            p.call("ntdll.dll", "LdrFindResource_U", &[base, ids, level, out]).0 as u32
        };
        for id in [[16, 1, 0x409], [16, 1, 0]] {
            assert_eq!(find(p, id, 3), 0);
            let entry = p.word(out as u32);
            assert_eq!(p.call("ntdll.dll", "LdrAccessResource", &[base, entry, out, out + 8]).0 as u32, 0);
            let (data, size) = (p.word(out as u32), p.m.read_u32_at(out + 8).unwrap());
            assert_eq!(p.m.read_bytes_at(data, size as usize).unwrap(), b"version");
        }
        assert_eq!([[16, 1, 0x415], [16, 99, 0], [99, 1, 0]].map(|id| find(p, id, 3)), [0xC000_0204, 0xC000_008B, 0xC000_008A]);
        assert_eq!([0, 1, 2, 4].map(|level| find(p, [16, 1, 0x409], level)), [0xC000_00F1; 4]);
    });
}
